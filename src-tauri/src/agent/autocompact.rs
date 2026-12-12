//! Harness-driven context compaction (auto-compact).
//!
//! The model can compact its own context through `manage_context`, but that
//! only works when the model is strong enough to notice it is running out of
//! room. Weaker local models — the `ollama` default, for instance — never
//! call it, and by the time the model would have noticed, the request that
//! overflows the context window has already gone out.
//!
//! Auto-compact moves the decision to the harness. Before a request is built,
//! the harness measures the conversation against the context window and, if
//! it is over the threshold, compacts it itself:
//!
//! * no extra model call, so it works with a slow or weak model;
//! * the summary is written deterministically, so it reads the same every
//!   time and costs nothing;
//! * the cut point is chosen so the conversation stays valid for an
//!   OpenAI-compatible server (see [`plan_compaction`]).
//!
//! The policy is per workspace and lives in SQLite, so it applies to every
//! turn — including subagent turns and `/compact` turns — without the
//! frontend having to ask for it.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Row, SqlitePool};

use crate::agent::context::ContextPins;
use crate::agent::meter;

/// The lowest threshold a workspace may set, as a percentage of the context
/// window.
///
/// Below half the window there is no point compacting: the summary itself
/// costs tokens, and the tail the model needs is more valuable than the
/// history it would drop.
pub const MIN_THRESHOLD_PERCENT: u8 = 50;

/// The highest threshold a workspace may set, as a percentage of the context
/// window.
///
/// A higher threshold gives the model more room, but risks a request that
/// cannot be served at all.
pub const MAX_THRESHOLD_PERCENT: u8 = 95;

/// The threshold used when a workspace has no stored policy.
pub const DEFAULT_THRESHOLD_PERCENT: u8 = 75;

/// How many compactions one turn may perform.
///
/// Each compaction rewrites the conversation, so an unbounded loop could
/// compact the same turn over and over. Three is enough to get out of a bad
/// round, and low enough that a misconfigured threshold cannot eat the turn.
pub const MAX_AUTO_COMPACTIONS_PER_TURN: usize = 3;

/// The fewest tokens a compaction must free to be worth applying.
///
/// A compaction that frees less than this cannot move the context percent
/// enough to matter, and applying it would leave the harness right back at the
/// threshold — an infinite loop.
pub const MIN_FREED_TOKENS: usize = 256;

/// How many user turns the tail keeps.
///
/// Two is enough for the model to see what it was asked and what it did
/// about it, which is the minimum it needs to continue sensibly.
pub const KEPT_USER_TURNS: usize = 2;

/// The maximum size of a generated summary, in characters.
///
/// The summary replaces the history it describes, so an unbounded summary
/// would defeat the point of compacting.
pub const MAX_SUMMARY_CHARS: usize = 4_000;

/// How much of a dropped message is quoted in the summary.
const QUOTE_CHARS: usize = 240;

/// The auto-compact settings for a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoCompactPolicy {
    /// Whether the harness compacts the conversation on its own.
    pub enabled: bool,
    /// The context usage, as a percentage, at which compaction starts.
    pub threshold_percent: u8,
}

impl Default for AutoCompactPolicy {
    fn default() -> Self {
        Self {
            // Off by default: silently changing what the model sees is
            // surprising, and the setting is opt-in.
            enabled: false,
            threshold_percent: DEFAULT_THRESHOLD_PERCENT,
        }
    }
}

impl AutoCompactPolicy {
    /// The policy with its threshold clamped into the allowed range.
    ///
    /// Applied on both load and save, so a hand-edited row or a bad IPC call
    /// cannot push the threshold out of range.
    pub fn normalized(&self) -> AutoCompactPolicy {
        AutoCompactPolicy {
            enabled: self.enabled,
            threshold_percent: self
                .threshold_percent
                .clamp(MIN_THRESHOLD_PERCENT, MAX_THRESHOLD_PERCENT),
        }
    }

    /// Whether a conversation using `used_tokens` of `limit_tokens` is over
    /// the threshold.
    pub fn should_compact(&self, used_tokens: usize, limit_tokens: usize) -> bool {
        if !self.enabled || limit_tokens == 0 {
            return false;
        }
        let percent = ((used_tokens.saturating_mul(100)) / limit_tokens).min(100);
        percent >= self.threshold_percent as usize
    }
}

/// Create the table that backs the auto-compact policy.
///
/// This runs from Rust rather than the frontend's SQL allowlist, following the
/// same pattern as `code_graph::ensure_code_graph_schema` and
/// `memory::ensure_memory_schema`. The table is owned by this module, so
/// `db.rs` needs no migration for it.
pub async fn ensure_auto_compact_schema(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS agent_auto_compact ( \
         workspace TEXT PRIMARY KEY, \
         enabled INTEGER NOT NULL DEFAULT 0, \
         threshold_percent INTEGER NOT NULL DEFAULT 75, \
         updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP )",
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// Load the auto-compact policy for a workspace.
///
/// An unknown workspace gets the default policy: auto-compact off.
pub async fn load_auto_compact(
    pool: &SqlitePool,
    workspace: &str,
) -> Result<AutoCompactPolicy, String> {
    ensure_auto_compact_schema(pool).await?;

    let row = sqlx::query(
        "SELECT enabled, threshold_percent FROM agent_auto_compact WHERE workspace = $1 LIMIT 1",
    )
    .bind(workspace.trim())
    .fetch_optional(pool)
    .await
    .map_err(|error| error.to_string())?;

    let policy = match row {
        Some(row) => AutoCompactPolicy {
            enabled: row.get::<i64, _>("enabled") != 0,
            threshold_percent: row.get::<i64, _>("threshold_percent").clamp(0, 255) as u8,
        },
        None => AutoCompactPolicy::default(),
    };

    Ok(policy.normalized())
}

/// Save the auto-compact policy for a workspace.
pub async fn save_auto_compact(
    pool: &SqlitePool,
    workspace: &str,
    policy: &AutoCompactPolicy,
) -> Result<AutoCompactPolicy, String> {
    ensure_auto_compact_schema(pool).await?;

    let trimmed_workspace = workspace.trim();
    if trimmed_workspace.is_empty() {
        return Err("A workspace is required.".into());
    }

    let normalized = policy.normalized();

    sqlx::query(
        "INSERT INTO agent_auto_compact (workspace, enabled, threshold_percent) \
         VALUES ($1, $2, $3) \
         ON CONFLICT(workspace) DO UPDATE SET \
         enabled = excluded.enabled, \
         threshold_percent = excluded.threshold_percent, \
         updated_at = CURRENT_TIMESTAMP",
    )
    .bind(trimmed_workspace)
    .bind(if normalized.enabled { 1i64 } else { 0i64 })
    .bind(i64::from(normalized.threshold_percent))
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(normalized)
}

/// What a compaction would do, before it is applied.
#[derive(Debug, Clone)]
pub struct CompactionPlan {
    /// The conversation after the compaction.
    pub conversation: Vec<Value>,
    /// How many messages the summary replaced.
    pub removed_messages: usize,
    /// How many tokens the compaction is expected to free.
    pub freed_tokens: usize,
    /// The summary text, placed in the conversation as a user message.
    pub summary: String,
}

/// A group of messages that must not be split apart.
///
/// The conversation is a flat list, but an assistant message and the tool
/// results that answer it are one thing: an OpenAI-compatible server matches
/// the two by id and rejects the turn when one is present without the other.
#[derive(Debug, Clone)]
struct Unit {
    /// The messages this unit covers, in order.
    messages: Vec<Value>,
    /// Whether the unit contains a user message.
    has_user: bool,
}

/// Group the conversation into units that cannot be split.
///
/// The system prompt at index 0 is not a unit: it is never dropped.
fn build_units(conversation: &[Value]) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let mut pending: Vec<Value> = Vec::new();
    let mut pending_ids: Vec<String> = Vec::new();

    let flush = |pending: &mut Vec<Value>, pending_ids: &mut Vec<String>, units: &mut Vec<Unit>| {
        if pending.is_empty() {
            return;
        }
        let has_user = pending
            .iter()
            .any(|message| message.get("role").and_then(Value::as_str) == Some("user"));
        units.push(Unit {
            messages: std::mem::take(pending),
            has_user,
        });
        pending_ids.clear();
    };

    for message in conversation.iter().skip(1) {
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();

        match role {
            "tool" => {
                // A tool result belongs to the assistant message that asked
                // for it. If that assistant message has not been seen yet, the
                // result is an orphan and gets a unit of its own.
                let call_id = message
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let answered = pending_ids.iter().any(|id| id == &call_id);
                if answered {
                    pending.push(message.clone());
                } else {
                    flush(&mut pending, &mut pending_ids, &mut units);
                    units.push(Unit {
                        messages: vec![message.clone()],
                        has_user: false,
                    });
                }
            }
            "assistant" => {
                let ids: Vec<String> = message
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .map(|calls| {
                        calls
                            .iter()
                            .filter_map(|call| {
                                call.get("id").and_then(Value::as_str).map(str::to_string)
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                // An assistant message that answers nothing but is followed by
                // tool results joins the pending group; one that starts a new
                // group closes the previous one.
                if !pending.is_empty() {
                    flush(&mut pending, &mut pending_ids, &mut units);
                }

                pending.push(message.clone());
                pending_ids.extend(ids);
            }
            _ => {
                flush(&mut pending, &mut pending_ids, &mut units);
                units.push(Unit {
                    messages: vec![message.clone()],
                    has_user: role == "user",
                });
            }
        }
    }

    flush(&mut pending, &mut pending_ids, &mut units);
    units
}

/// The index of the first unit to keep, or `None` when nothing can be dropped.
///
/// The tail keeps the last [`KEPT_USER_TURNS`] user turns. Units are walked
/// backwards so the cut lands on a unit boundary, never inside an assistant
/// message and its tool results.
///
/// The oldest dropped request goes as a whole: the user turn *and* the
/// assistant's answer to it. Cutting between them would leave the model with
/// a question it never saw the answer to.
fn cut_index(units: &[Unit]) -> Option<usize> {
    let mut user_turns = 0usize;
    // The index of the oldest user turn that is dropped.
    let mut oldest_dropped: Option<usize> = None;

    for (index, unit) in units.iter().enumerate().rev() {
        if unit.has_user {
            if user_turns == KEPT_USER_TURNS {
                oldest_dropped = Some(index);
                break;
            }
            user_turns += 1;
        }
    }

    let oldest_dropped = oldest_dropped?;

    // The units that follow the dropped request belong to it: the assistant's
    // answer and the tool results that produced it.
    let mut cut = oldest_dropped + 1;
    while cut < units.len() && !units[cut].has_user {
        cut += 1;
    }

    if cut >= units.len() {
        // Fewer than `KEPT_USER_TURNS` + 1 user turns: nothing is droppable
        // without taking the request the model is working on.
        return None;
    }

    Some(cut)
}

/// Plan a compaction of the conversation.
///
/// Returns `None` when there is nothing to drop. The result keeps the system
/// prompt, a summary in its place, and the tail of the conversation — with the
/// tail's messages untouched, which is what keeps the tool pairing valid.
pub fn plan_compaction(conversation: &[Value], pins: &ContextPins) -> Option<CompactionPlan> {
    if conversation.len() <= 2 {
        // Only a system prompt and the request: nothing to drop.
        return None;
    }

    let units = build_units(conversation);
    let cut = cut_index(&units)?;

    let dropped: Vec<&Value> = units[..cut]
        .iter()
        .flat_map(|unit| unit.messages.iter())
        .collect();

    let kept: Vec<Value> = units[cut..]
        .iter()
        .flat_map(|unit| unit.messages.iter().cloned())
        .collect();

    if dropped.is_empty() || kept.is_empty() {
        return None;
    }

    let summary = render_compact_summary(&dropped, pins);

    let mut next = Vec::with_capacity(kept.len() + 2);
    next.push(conversation[0].clone());
    next.push(json!({
        "role": "user",
        "content": summary.clone(),
    }));
    next.extend(kept);

    let before = meter::estimate_conversation_tokens(conversation);
    let after = meter::estimate_conversation_tokens(&next);
    let freed_tokens = before.saturating_sub(after);

    Some(CompactionPlan {
        conversation: next,
        removed_messages: dropped.len(),
        freed_tokens,
        summary,
    })
}

/// Write the summary that replaces the dropped messages.
///
/// The summary keeps the user's requests and the assistant's own words, and
/// replaces tool outputs with a note of what was called. Tool *outputs* are
/// never quoted: they are the bulky part, and their content is usually
/// recoverable by calling the tool again.
fn render_compact_summary(dropped: &[&Value], pins: &ContextPins) -> String {
    let mut user_requests: Vec<String> = Vec::new();
    let mut assistant_notes: Vec<String> = Vec::new();
    let mut tool_calls: Vec<String> = Vec::new();

    for message in dropped {
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let content = message
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();

        match role {
            "user" => {
                if !content.is_empty() {
                    user_requests.push(quote(content));
                }
            }
            "assistant" => {
                if !content.is_empty() {
                    assistant_notes.push(quote(content));
                }
                if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
                    for call in calls {
                        let name = call
                            .get("function")
                            .and_then(|function| function.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("tool");
                        let argument = call
                            .get("function")
                            .and_then(|function| function.get("arguments"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        let detail = first_argument_hint(argument);
                        let line = if detail.is_empty() {
                            format!("- {name} (output replaced by a placeholder)")
                        } else {
                            format!("- {name} {detail} (output replaced by a placeholder)")
                        };
                        tool_calls.push(line);
                    }
                }
            }
            "tool" => {
                // The tool's own output is dropped, but its name is worth
                // recording so the model knows what it already did.
                let name = message
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool");
                tool_calls.push(format!("- {name} (output replaced by a placeholder)"));
            }
            _ => {}
        }
    }

    let mut out = String::from("[COMPACTED CONTEXT]\n");
    out.push_str(&format!(
        "The harness compacted {} earlier messages to stay inside the context window.\n",
        dropped.len()
    ));

    // The lists are dropped in reverse order of importance when the cap is
    // reached: tool calls first, then the assistant's notes, and the user's
    // own requests last, because those are the ones the model must not lose.
    let mut sections: Vec<(&str, &Vec<String>)> = Vec::new();
    if !user_requests.is_empty() {
        sections.push(("### User requests", &user_requests));
    }
    if !assistant_notes.is_empty() {
        sections.push(("### Assistant notes", &assistant_notes));
    }
    if !tool_calls.is_empty() {
        sections.push(("### Tool calls", &tool_calls));
    }

    // Sections are added most-least important first, then trimmed from the
    // least important end when the cap bites.
    let trim_order: Vec<&str> = vec!["### Tool calls", "### Assistant notes", "### User requests"];

    let mut body = String::new();
    for (title, entries) in &sections {
        let mut block = format!("\n{title}\n");
        for entry in entries.iter() {
            block.push_str(entry);
            block.push('\n');
        }
        body.push_str(&block);
    }

    let pin_block = pins.render_block();

    // Trim the least important sections first until the whole thing fits.
    let mut trimmed = body.clone();
    for title in &trim_order {
        if trimmed.len() + pin_block.len() <= MAX_SUMMARY_CHARS {
            break;
        }
        if let Some(position) = trimmed.find(title) {
            let end = trimmed[position..]
                .find("\n### ")
                .map(|offset| position + offset)
                .unwrap_or(trimmed.len());
            trimmed.replace_range(position..end, "");
        }
    }
    if trimmed.len() + pin_block.len() > MAX_SUMMARY_CHARS {
        // Even the sections that matter do not fit: cut the text down.
        let keep = MAX_SUMMARY_CHARS.saturating_sub(pin_block.len());
        trimmed.truncate(keep);
    }

    out.push_str(&trimmed);
    out.push_str(&pin_block);
    out
}

/// The first argument of a tool call, as a short hint.
///
/// The arguments are a JSON string; only the first key is interesting, and
/// only as a reminder of what was touched.
fn first_argument_hint(arguments: &str) -> String {
    if arguments.is_empty() {
        return String::new();
    }
    let parsed: Value = match serde_json::from_str(arguments) {
        Ok(value) => value,
        Err(_) => return String::new(),
    };
    let object = match parsed.as_object() {
        Some(object) => object,
        None => return String::new(),
    };
    let mut keys: Vec<&String> = object.keys().collect();
    keys.sort();
    let key = match keys.first() {
        Some(key) => key,
        None => return String::new(),
    };
    let value = match object.get(*key).and_then(Value::as_str) {
        Some(value) => value,
        None => return String::new(),
    };
    quote(value)
}

/// Shorten a message to the part worth keeping.
fn quote(text: &str) -> String {
    let flattened = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flattened.chars().count() <= QUOTE_CHARS {
        return format!("- {flattened}");
    }
    let truncated: String = flattened.chars().take(QUOTE_CHARS).collect();
    format!("- {truncated}…")
}

/// The outcome of an auto-compaction attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompactionOutcome {
    /// The conversation was compacted.
    Compacted {
        /// The conversation to use from here on.
        conversation: Vec<Value>,
        /// How many messages were replaced by the summary.
        removed_messages: usize,
        /// How many tokens the compaction freed.
        freed_tokens: usize,
    },
    /// The conversation was left alone.
    Skipped {
        /// Why it was left alone.
        reason: SkipReason,
    },
}

/// Why an auto-compaction did not happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// The policy is off.
    Disabled,
    /// The conversation is under the threshold.
    UnderThreshold,
    /// There was nothing droppable.
    NothingToDrop,
    /// The compaction would not have freed enough to matter.
    FreedTooLittle,
    /// The turn already compacted as many times as it is allowed to.
    BudgetExhausted,
    /// The conversation is still over the threshold and cannot be cut further.
    Exhausted,
}

impl SkipReason {
    /// A short description for the UI and for the model.
    pub fn describe(&self) -> &'static str {
        match self {
            SkipReason::Disabled => "auto-compact is off",
            SkipReason::UnderThreshold => "the conversation is under the threshold",
            SkipReason::NothingToDrop => "there is nothing droppable",
            SkipReason::FreedTooLittle => "the compaction would not free enough",
            SkipReason::BudgetExhausted => "this turn has already compacted enough",
            SkipReason::Exhausted => "the conversation cannot be cut further",
        }
    }
}

/// The state of the auto-compaction within one turn.
#[derive(Debug, Default)]
pub struct AutoCompactState {
    /// How many compactions this turn has performed.
    pub compactions: usize,
    /// Whether compaction has given up for this turn.
    ///
    /// Set when the conversation is still over the threshold but there is
    /// nothing left to drop. The only thing left to give up is the tail the
    /// model needs to continue, and the provider's context-length error is more
    /// actionable than a silently gutted conversation.
    pub exhausted: bool,
}

impl AutoCompactState {
    /// Whether another compaction may be attempted.
    pub fn can_compact(&self) -> bool {
        !self.exhausted && self.compactions < MAX_AUTO_COMPACTIONS_PER_TURN
    }
}

/// Try to compact the conversation.
///
/// Returns the new conversation when a compaction was applied, and the reason
/// it was not otherwise.
pub fn try_auto_compact(
    conversation: &mut Vec<Value>,
    pins: &ContextPins,
    policy: &AutoCompactPolicy,
    state: &mut AutoCompactState,
    context_limit: usize,
) -> CompactionOutcome {
    if !policy.enabled {
        return CompactionOutcome::Skipped {
            reason: SkipReason::Disabled,
        };
    }

    let used = meter::estimate_conversation_tokens(conversation);
    if !policy.should_compact(used, context_limit) {
        return CompactionOutcome::Skipped {
            reason: SkipReason::UnderThreshold,
        };
    }

    if !state.can_compact() {
        return CompactionOutcome::Skipped {
            reason: if state.exhausted {
                SkipReason::Exhausted
            } else {
                SkipReason::BudgetExhausted
            },
        };
    }

    let plan = match plan_compaction(conversation, pins) {
        Some(plan) => plan,
        None => {
            state.exhausted = true;
            return CompactionOutcome::Skipped {
                reason: SkipReason::NothingToDrop,
            };
        }
    };

    if plan.freed_tokens < MIN_FREED_TOKENS {
        // Applying this would leave the conversation right back at the
        // threshold, and the next round would compact it again.
        return CompactionOutcome::Skipped {
            reason: SkipReason::FreedTooLittle,
        };
    }

    *conversation = plan.conversation.clone();
    state.compactions += 1;

    // If the conversation is still over the threshold, there is nothing left
    // to give up but the tail. Stop trying.
    let remaining = meter::estimate_conversation_tokens(conversation);
    if policy.should_compact(remaining, context_limit) {
        state.exhausted = true;
    }

    CompactionOutcome::Compacted {
        conversation: plan.conversation,
        removed_messages: plan.removed_messages,
        freed_tokens: plan.freed_tokens,
    }
}

/// The id used for the synthetic trace of an auto-compaction.
///
/// It has to be unique within the turn and cannot collide with a real tool
/// call id: real ids always contain `/r<digits>i<digits>`.
pub fn auto_compact_trace_id(scope: &str, round: usize) -> String {
    format!("{scope}/auto-compact/{round}")
}

/// Whether an id is one of the synthetic auto-compact ids.
///
/// Used by the tests to prove the synthetic ids cannot collide with the real
/// ones.
pub fn is_auto_compact_trace_id(id: &str) -> bool {
    id.contains("/auto-compact/")
}

/// The tool trace shown for an auto-compaction.
///
/// It is built like any other trace so the frontend renders it through the
/// same card.
pub fn auto_compact_trace(
    scope: &str,
    round: usize,
    threshold_percent: u8,
    removed_messages: usize,
    freed_tokens: usize,
) -> crate::agent::ToolExecutionTrace {
    use crate::agent::ToolExecutionTrace;

    let arguments = json!({
        "action": "compact_history",
        "auto": true,
        "threshold_percent": threshold_percent,
        "removed_messages": removed_messages,
        "freed_tokens": freed_tokens,
    });

    let summary = crate::agent::tools::summarize_tool_call("manage_context", &arguments);
    let result =
        format!("Compacted {removed_messages} earlier messages, freeing ~{freed_tokens} tokens.");

    ToolExecutionTrace {
        id: auto_compact_trace_id(scope, round),
        name: "manage_context".to_string(),
        arguments,
        summary,
        status: "completed".to_string(),
        result: Some(result),
        error: None,
        duration_ms: Some(0),
    }
}

/// Group the pins for the summary, kept as a helper for the tests.
#[cfg(test)]
fn pin_map(pins: &ContextPins) -> std::collections::BTreeMap<String, String> {
    let value = pins.as_json();
    let mut map = std::collections::BTreeMap::new();
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            if let Some(value) = value.as_str() {
                map.insert(key.clone(), value.to_string());
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A conversation with three user turns.
    ///
    /// The first turn is the one that gets dropped: the tail keeps the last
    /// two, so a third is needed for there to be anything droppable at all.
    fn conversation_with_two_rounds() -> Vec<Value> {
        vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "first request" }),
            json!({
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": "c1",
                    "type": "function",
                    "function": { "name": "read_file", "arguments": "{\"path\":\"a.rs\"}" }
                }]
            }),
            json!({ "role": "tool", "tool_call_id": "c1", "name": "read_file", "content": "x".repeat(4_000) }),
            json!({ "role": "user", "content": "second request" }),
            json!({
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": "c2",
                    "type": "function",
                    "function": { "name": "search_code", "arguments": "{\"pattern\":\"foo\"}" }
                }]
            }),
            json!({ "role": "tool", "tool_call_id": "c2", "name": "search_code", "content": "y".repeat(4_000) }),
            json!({ "role": "user", "content": "third request" }),
        ]
    }

    /// Assert that the conversation is valid for an OpenAI-compatible server.
    ///
    /// Every tool result must answer an assistant call that came before it,
    /// and every assistant call must be answered by a result that came after.
    fn assert_pairing_safe(conversation: &[Value]) {
        // The ids of the assistant tool calls seen so far.
        let mut requested: Vec<String> = Vec::new();
        // The ids of the tool results seen so far.
        let mut answered: Vec<String> = Vec::new();

        for message in conversation {
            match message
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or_default()
            {
                "assistant" => {
                    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
                        for call in calls {
                            if let Some(id) = call.get("id").and_then(Value::as_str) {
                                requested.push(id.to_string());
                            }
                        }
                    }
                }
                "tool" => {
                    let id = message
                        .get("tool_call_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    assert!(
                        requested.iter().any(|existing| existing == id),
                        "tool result {id} has no matching assistant tool call"
                    );
                    answered.push(id.to_string());
                }
                _ => {}
            }
        }

        for id in &requested {
            assert!(
                answered.iter().any(|existing| existing == id),
                "assistant tool call {id} has no matching tool result"
            );
        }
    }

    #[test]
    fn policy_defaults_to_off_with_a_clamped_threshold() {
        let policy = AutoCompactPolicy::default();
        assert!(!policy.enabled);
        assert_eq!(policy.threshold_percent, DEFAULT_THRESHOLD_PERCENT);
        assert_eq!(
            policy.normalized().threshold_percent,
            DEFAULT_THRESHOLD_PERCENT
        );
    }

    #[test]
    fn normalized_clamps_the_threshold_into_range() {
        for (input, expected) in [
            (0u8, 50u8),
            (49, 50),
            (50, 50),
            (75, 75),
            (95, 95),
            (96, 95),
            (200, 95),
        ] {
            let policy = AutoCompactPolicy {
                enabled: true,
                threshold_percent: input,
            };
            assert_eq!(
                policy.normalized().threshold_percent,
                expected,
                "threshold {input} should clamp to {expected}"
            );
        }
    }

    #[test]
    fn should_compact_respects_the_switch_and_the_threshold() {
        let off = AutoCompactPolicy {
            enabled: false,
            threshold_percent: 50,
        };
        assert!(!off.should_compact(9_000, 16_384));

        let on = AutoCompactPolicy {
            enabled: true,
            threshold_percent: 75,
        };
        assert!(!on.should_compact(12_000, 16_384));
        assert!(on.should_compact(12_500, 16_384));
        assert!(!on.should_compact(1_000, 0));
    }

    #[test]
    fn plan_keeps_the_system_prompt_and_the_last_two_user_turns() {
        let conversation = conversation_with_two_rounds();
        let pins = ContextPins::default();

        let plan = plan_compaction(&conversation, &pins).expect("a plan should exist");

        assert_eq!(plan.conversation[0]["role"], "system");
        assert_eq!(plan.conversation[0]["content"], "sys");
        assert_eq!(plan.conversation[1]["role"], "user");
        assert!(
            plan.conversation[1]["content"]
                .as_str()
                .unwrap()
                .starts_with("[COMPACTED CONTEXT]")
        );

        let user_turns: Vec<String> = plan
            .conversation
            .iter()
            .filter(|message| message.get("role").and_then(Value::as_str) == Some("user"))
            .filter_map(|message| message.get("content").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        // The last two user turns survive; the third-from-last is summarized.
        assert!(user_turns.iter().any(|turn| turn == "second request"));
        assert!(user_turns.iter().any(|turn| turn == "third request"));
        assert!(!user_turns.iter().any(|turn| turn == "first request"));
    }

    #[test]
    fn plan_never_orphans_a_tool_result() {
        // The naive "keep the last two messages" cut orphans the tool result
        // of the assistant call before it.
        let conversation = conversation_with_two_rounds();
        let pins = ContextPins::default();

        let plan = plan_compaction(&conversation, &pins).expect("a plan should exist");
        assert_pairing_safe(&plan.conversation);
    }

    #[test]
    fn plan_keeps_an_assistant_call_with_its_tool_result() {
        let conversation = conversation_with_two_rounds();
        let pins = ContextPins::default();

        let plan = plan_compaction(&conversation, &pins).expect("a plan should exist");

        // The first round (user "first request" + its assistant call + its
        // tool result) is one unit and is dropped together.
        let ids: Vec<String> = plan
            .conversation
            .iter()
            .filter_map(|message| message.get("tool_call_id").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        assert!(!ids.contains(&"c1".to_string()));
    }

    #[test]
    fn summary_keeps_requests_and_tool_names_but_not_tool_output() {
        let conversation = conversation_with_two_rounds();
        let pins = ContextPins::default();

        let plan = plan_compaction(&conversation, &pins).expect("a plan should exist");
        let summary = &plan.summary;

        // The dropped turn's request is quoted in the summary.
        assert!(summary.contains("first request"));
        assert!(summary.contains("read_file"));
        assert!(summary.contains("output replaced by a placeholder"));
        // The bulky tool output is not quoted.
        assert!(!summary.contains(&"x".repeat(40)));
        assert!(!summary.contains(&"y".repeat(40)));
    }

    #[test]
    fn summary_preserves_pinned_notes() {
        let conversation = conversation_with_two_rounds();
        let mut pins = ContextPins::default();
        pins.pin("test_cmd".to_string(), "cargo test".to_string());

        let plan = plan_compaction(&conversation, &pins).expect("a plan should exist");
        assert!(plan.summary.contains("test_cmd"));
        assert!(plan.summary.contains("cargo test"));
        assert_eq!(
            pin_map(&pins).get("test_cmd").map(String::as_str),
            Some("cargo test")
        );
    }

    #[test]
    fn summary_respects_the_character_cap() {
        let mut conversation = vec![json!({ "role": "system", "content": "sys" })];
        for index in 0..40 {
            conversation.push(json!({
                "role": "user",
                "content": format!("request {index} {}", "filler ".repeat(200)),
            }));
        }
        let pins = ContextPins::default();

        let plan = plan_compaction(&conversation, &pins).expect("a plan should exist");
        assert!(
            plan.summary.len() <= MAX_SUMMARY_CHARS,
            "summary was {} chars",
            plan.summary.len()
        );
    }

    #[test]
    fn freed_tokens_is_the_difference_between_the_two_estimates() {
        let conversation = conversation_with_two_rounds();
        let pins = ContextPins::default();

        let plan = plan_compaction(&conversation, &pins).expect("a plan should exist");
        let before = meter::estimate_conversation_tokens(&conversation);
        let after = meter::estimate_conversation_tokens(&plan.conversation);
        assert_eq!(plan.freed_tokens, before.saturating_sub(after));
    }

    #[test]
    fn a_fresh_turn_has_nothing_to_compact() {
        let conversation = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "hello" }),
        ];
        let pins = ContextPins::default();
        assert!(plan_compaction(&conversation, &pins).is_none());
    }

    #[test]
    fn try_auto_compact_does_nothing_when_the_policy_is_off() {
        let mut conversation = conversation_with_two_rounds();
        let pins = ContextPins::default();
        let mut state = AutoCompactState::default();
        let policy = AutoCompactPolicy::default();

        let outcome = try_auto_compact(&mut conversation, &pins, &policy, &mut state, 1_000);
        assert_eq!(
            outcome,
            CompactionOutcome::Skipped {
                reason: SkipReason::Disabled
            }
        );
        assert_eq!(conversation.len(), 8);
    }

    #[test]
    fn try_auto_compact_does_nothing_under_the_threshold() {
        let mut conversation = conversation_with_two_rounds();
        let pins = ContextPins::default();
        let mut state = AutoCompactState::default();
        let policy = AutoCompactPolicy {
            enabled: true,
            threshold_percent: 75,
        };

        let outcome = try_auto_compact(&mut conversation, &pins, &policy, &mut state, 1_000_000);
        assert_eq!(
            outcome,
            CompactionOutcome::Skipped {
                reason: SkipReason::UnderThreshold
            }
        );
        assert_eq!(conversation.len(), 8);
    }

    #[test]
    fn try_auto_compact_compacts_over_the_threshold() {
        let mut conversation = conversation_with_two_rounds();
        let pins = ContextPins::default();
        let mut state = AutoCompactState::default();
        let policy = AutoCompactPolicy {
            enabled: true,
            threshold_percent: 50,
        };

        let outcome = try_auto_compact(&mut conversation, &pins, &policy, &mut state, 400);
        match outcome {
            CompactionOutcome::Compacted {
                removed_messages,
                freed_tokens,
                ..
            } => {
                assert!(removed_messages > 0);
                assert!(freed_tokens > 0);
            }
            other => panic!("expected a compaction, got {other:?}"),
        }
        assert_eq!(state.compactions, 1);
        assert_pairing_safe(&conversation);
    }

    #[test]
    fn a_compaction_that_frees_too_little_is_not_applied() {
        // Three short user turns: dropping the oldest one frees only a few
        // tokens, which is below the minimum a compaction has to free.
        let mut conversation = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "old" }),
            json!({ "role": "user", "content": "new" }),
            json!({ "role": "user", "content": "newest" }),
        ];
        let pins = ContextPins::default();
        let mut state = AutoCompactState::default();
        let policy = AutoCompactPolicy {
            enabled: true,
            threshold_percent: 50,
        };

        let outcome = try_auto_compact(&mut conversation, &pins, &policy, &mut state, 1);
        assert_eq!(
            outcome,
            CompactionOutcome::Skipped {
                reason: SkipReason::FreedTooLittle
            }
        );
        assert_eq!(conversation.len(), 4);
        assert_eq!(state.compactions, 0);
    }

    #[test]
    fn the_turn_budget_stops_repeated_compactions() {
        // The tail always keeps the last two user turns, so a turn normally
        // has exactly one droppable region. The budget is the guard for the
        // case where a turn does manage to compact more than once.
        let mut conversation = vec![json!({ "role": "system", "content": "sys" })];
        for index in 0..8 {
            conversation.push(json!({
                "role": "user",
                "content": format!("request {index} {}", "filler ".repeat(400)),
            }));
        }
        let pins = ContextPins::default();
        let mut state = AutoCompactState::default();
        let policy = AutoCompactPolicy {
            enabled: true,
            threshold_percent: 50,
        };

        // The context limit is tiny, so every attempt is over the threshold.
        let _ = try_auto_compact(&mut conversation, &pins, &policy, &mut state, 1);
        assert_eq!(state.compactions, 1);

        // Force the budget to its limit and check that it is respected.
        state.compactions = MAX_AUTO_COMPACTIONS_PER_TURN;
        state.exhausted = false;
        let outcome = try_auto_compact(&mut conversation, &pins, &policy, &mut state, 1);
        assert_eq!(
            outcome,
            CompactionOutcome::Skipped {
                reason: SkipReason::BudgetExhausted
            }
        );
        assert_eq!(state.compactions, MAX_AUTO_COMPACTIONS_PER_TURN);
    }

    #[test]
    fn a_turn_stops_compacting_once_the_history_runs_out() {
        let mut conversation = conversation_with_two_rounds();
        let pins = ContextPins::default();
        let mut state = AutoCompactState::default();
        let policy = AutoCompactPolicy {
            enabled: true,
            threshold_percent: 50,
        };

        // The conversation has exactly one droppable round, so the first
        // compaction takes it and the second has nothing left to give up.
        let first = try_auto_compact(&mut conversation, &pins, &policy, &mut state, 1);
        assert!(matches!(first, CompactionOutcome::Compacted { .. }));
        assert_eq!(state.compactions, 1);

        let second = try_auto_compact(&mut conversation, &pins, &policy, &mut state, 1);
        assert!(matches!(
            second,
            CompactionOutcome::Skipped {
                reason: SkipReason::NothingToDrop | SkipReason::Exhausted
            }
        ));
        assert!(state.exhausted);
    }

    #[test]
    fn nothing_to_drop_exhausts_the_turn() {
        let mut conversation = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "hello" }),
        ];
        let pins = ContextPins::default();
        let mut state = AutoCompactState::default();
        let policy = AutoCompactPolicy {
            enabled: true,
            threshold_percent: 50,
        };

        let outcome = try_auto_compact(&mut conversation, &pins, &policy, &mut state, 1);
        assert_eq!(
            outcome,
            CompactionOutcome::Skipped {
                reason: SkipReason::NothingToDrop
            }
        );
        assert!(state.exhausted);
        assert!(!state.can_compact());
    }

    #[test]
    fn the_synthetic_trace_id_cannot_collide_with_a_real_one() {
        for scope in ["main", "main/worker"] {
            for round in 0..32 {
                for index in 0..8 {
                    for model_id in [None, Some("call_abc"), Some("call_1")] {
                        let real = match model_id {
                            Some(id) => namespaced_call_id(scope, Some(id), round, index),
                            None => format!("{scope}/r{round}i{index}"),
                        };
                        let synthetic = auto_compact_trace_id(scope, round);
                        assert_ne!(real, synthetic, "{real} collided with {synthetic}");
                        assert!(is_auto_compact_trace_id(&synthetic));
                        assert!(!is_auto_compact_trace_id(&real));
                    }
                }
            }
        }
    }

    #[test]
    fn the_synthetic_trace_id_is_distinct_across_rounds() {
        assert_ne!(
            auto_compact_trace_id("main", 1),
            auto_compact_trace_id("main", 2)
        );
        assert_ne!(
            auto_compact_trace_id("main", 1),
            auto_compact_trace_id("main/worker", 1)
        );
    }

    #[test]
    fn the_synthetic_trace_looks_like_a_model_driven_compaction() {
        let trace = auto_compact_trace("main", 3, 75, 6, 1200);
        assert_eq!(trace.name, "manage_context");
        assert_eq!(trace.summary, "Context: compact_history");
        assert_eq!(trace.status, "completed");
        assert_eq!(trace.arguments["action"], "compact_history");
        assert_eq!(trace.arguments["auto"], true);
        assert_eq!(trace.arguments["threshold_percent"], 75);
        assert_eq!(trace.arguments["removed_messages"], 6);
        assert_eq!(trace.arguments["freed_tokens"], 1200);
    }

    /// The id shape the real loop generates, mirrored here so the collision
    /// test does not depend on the loop module.
    fn namespaced_call_id(
        scope: &str,
        model_id: Option<&str>,
        round: usize,
        index: usize,
    ) -> String {
        match model_id.map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => format!("{scope}/r{round}i{index}/{id}"),
            None => format!("{scope}/r{round}i{index}"),
        }
    }

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.expect("pool");
        ensure_auto_compact_schema(&pool).await.expect("schema");
        pool
    }

    #[tokio::test]
    async fn stores_and_loads_the_policy_per_workspace() {
        let pool = test_pool().await;

        let policy = AutoCompactPolicy {
            enabled: true,
            threshold_percent: 60,
        };
        save_auto_compact(&pool, "/tmp/one", &policy)
            .await
            .expect("save");
        save_auto_compact(
            &pool,
            "/tmp/two",
            &AutoCompactPolicy {
                enabled: false,
                threshold_percent: 80,
            },
        )
        .await
        .expect("save");

        assert_eq!(
            load_auto_compact(&pool, "/tmp/one").await.expect("load"),
            policy
        );
        assert_eq!(
            load_auto_compact(&pool, "/tmp/two").await.expect("load"),
            AutoCompactPolicy {
                enabled: false,
                threshold_percent: 80,
            }
        );
    }

    #[tokio::test]
    async fn an_unknown_workspace_gets_the_default_policy() {
        let pool = test_pool().await;
        let loaded = load_auto_compact(&pool, "/tmp/unknown")
            .await
            .expect("load");
        assert_eq!(loaded, AutoCompactPolicy::default());
        assert!(!loaded.enabled);
    }

    #[tokio::test]
    async fn saving_overwrites_the_previous_policy() {
        let pool = test_pool().await;

        save_auto_compact(
            &pool,
            "/tmp/one",
            &AutoCompactPolicy {
                enabled: true,
                threshold_percent: 60,
            },
        )
        .await
        .expect("save");
        save_auto_compact(
            &pool,
            "/tmp/one",
            &AutoCompactPolicy {
                enabled: false,
                threshold_percent: 90,
            },
        )
        .await
        .expect("save");

        assert_eq!(
            load_auto_compact(&pool, "/tmp/one").await.expect("load"),
            AutoCompactPolicy {
                enabled: false,
                threshold_percent: 90,
            }
        );
    }

    #[tokio::test]
    async fn saving_clamps_the_threshold() {
        let pool = test_pool().await;

        let saved = save_auto_compact(
            &pool,
            "/tmp/one",
            &AutoCompactPolicy {
                enabled: true,
                threshold_percent: 200,
            },
        )
        .await
        .expect("save");

        assert_eq!(saved.threshold_percent, MAX_THRESHOLD_PERCENT);
        assert_eq!(
            load_auto_compact(&pool, "/tmp/one")
                .await
                .expect("load")
                .threshold_percent,
            MAX_THRESHOLD_PERCENT
        );
    }

    #[tokio::test]
    async fn a_blank_workspace_is_rejected() {
        let pool = test_pool().await;
        let result = save_auto_compact(&pool, "   ", &AutoCompactPolicy::default()).await;
        assert!(result.is_err());
    }
}
