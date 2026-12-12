//! Self-managed context for the coding agent (inspired by FreeHand).
//!
//! Instead of relying on opaque, hard-coded compaction heuristics, the model
//! can explicitly drop bulky tool outputs, compact older rounds into its own
//! summary, or pin critical facts so they survive compaction.

use std::collections::BTreeMap;

use serde_json::{Value, json};

/// Pinned key-value notes that survive context compaction within a turn.
#[derive(Debug, Default, Clone)]
pub struct ContextPins {
    entries: BTreeMap<String, String>,
}

impl ContextPins {
    pub fn pin(&mut self, key: String, value: String) {
        self.entries.insert(key, value);
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn render_block(&self) -> String {
        if self.entries.is_empty() {
            return String::new();
        }
        let mut out = String::from("\n\n## Pinned notes\n");
        for (key, value) in &self.entries {
            out.push_str(&format!("- **{key}**: {value}\n"));
        }
        out
    }

    pub fn as_json(&self) -> Value {
        json!(self.entries)
    }
}

/// Tool schema for `manage_context`.
pub fn manage_context_tool_definition() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "manage_context",
            "description": "Manage your own conversation context window. Use when [METER] shows high context usage: drop a bulky tool output by call_id, compact older tool rounds into a concise summary, or pin a critical fact so it survives compaction.",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["drop_tool_output", "compact_history", "pin_note", "list_pins"],
                        "description": "The context management operation to perform."
                    },
                    "call_id": {
                        "type": "string",
                        "description": "For drop_tool_output: the tool_call_id whose output should be evicted."
                    },
                    "summary": {
                        "type": "string",
                        "description": "For compact_history: your concise summary of earlier findings and completed steps."
                    },
                    "key": {
                        "type": "string",
                        "description": "For pin_note: short identifier for the pinned fact."
                    },
                    "value": {
                        "type": "string",
                        "description": "For pin_note: the fact to preserve across compaction."
                    }
                },
                "required": ["action"]
            }
        }
    })
}

/// Apply a `manage_context` tool call directly to the live conversation buffer.
///
/// Returns `(content_for_model, ui_summary)` on success.
pub fn apply_manage_context(
    arguments: &Value,
    conversation: &mut Vec<Value>,
    pins: &mut ContextPins,
) -> Result<(String, String), String> {
    let action = arguments
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| "manage_context requires an `action` string.".to_string())?;

    match action {
        "drop_tool_output" => {
            let call_id = arguments
                .get("call_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "drop_tool_output requires a non-empty `call_id`.".to_string())?;

            let mut dropped_bytes = 0usize;
            for message in conversation.iter_mut() {
                let is_match = message.get("role").and_then(Value::as_str) == Some("tool")
                    && message.get("tool_call_id").and_then(Value::as_str) == Some(call_id);
                if is_match {
                    if let Some(prev) = message.get("content").and_then(Value::as_str) {
                        dropped_bytes = prev.len();
                    }
                    message["content"] = json!("[Tool output dropped by model to save context]");
                    let msg = format!(
                        "Dropped tool output for `{call_id}` (freed ~{} bytes).",
                        dropped_bytes
                    );
                    return Ok((msg.clone(), msg));
                }
            }
            Err(format!("No tool output found with call_id `{call_id}`."))
        }
        "compact_history" => {
            let summary = arguments
                .get("summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "compact_history requires a non-empty `summary`.".to_string())?;

            // The cut point is chosen by the shared planner rather than by a
            // raw index, because a raw index can land between an assistant's
            // tool call and the tool result that answers it. An
            // OpenAI-compatible server rejects that turn.
            let plan = match crate::agent::autocompact::plan_compaction(conversation, pins) {
                Some(plan) => plan,
                None => {
                    let msg = "Conversation is already compact; nothing to remove.".to_string();
                    return Ok((msg.clone(), msg));
                }
            };

            // The model's own summary replaces the generated one: it knows what
            // it found, which is worth more than a mechanical listing.
            let mut compacted_text = format!("[COMPACTED CONTEXT]\n{summary}");
            if !pins.is_empty() {
                compacted_text.push_str(&pins.render_block());
            }

            let mut next = Vec::with_capacity(plan.conversation.len());
            next.push(plan.conversation[0].clone());
            next.push(json!({
                "role": "user",
                "content": compacted_text,
            }));
            next.extend(plan.conversation[2..].iter().cloned());

            let removed_count = plan.removed_messages;
            *conversation = next;

            let msg = format!("Compacted {removed_count} earlier messages into summary.");
            Ok((msg.clone(), msg))
        }
        "pin_note" => {
            let key = arguments
                .get("key")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "pin_note requires a non-empty `key`.".to_string())?;
            let value = arguments
                .get("value")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "pin_note requires a non-empty `value`.".to_string())?;

            pins.pin(key.to_string(), value.to_string());
            let msg = format!("Pinned note `{key}`.");
            Ok((msg.clone(), msg))
        }
        "list_pins" => {
            let rendered = pins.as_json().to_string();
            Ok((rendered.clone(), rendered))
        }
        other => Err(format!("Unknown manage_context action `{other}`.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_specific_tool_output_by_call_id() {
        let mut conversation = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "hi" }),
            json!({ "role": "tool", "tool_call_id": "main:0:0", "content": "x".repeat(500) }),
        ];
        let mut pins = ContextPins::default();

        let (res, _) = apply_manage_context(
            &json!({ "action": "drop_tool_output", "call_id": "main:0:0" }),
            &mut conversation,
            &mut pins,
        )
        .expect("drop should succeed");

        assert!(res.contains("freed ~500 bytes"));
        assert!(
            conversation[2]["content"]
                .as_str()
                .unwrap()
                .contains("dropped by model")
        );
    }

    #[test]
    fn compacts_history_and_preserves_pins() {
        let mut conversation = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "step 1" }),
            json!({ "role": "assistant", "content": "did 1" }),
            json!({ "role": "tool", "tool_call_id": "c1", "content": "big output" }),
            json!({ "role": "user", "content": "step 2" }),
            json!({ "role": "user", "content": "step 3" }),
        ];
        let mut pins = ContextPins::default();

        apply_manage_context(
            &json!({ "action": "pin_note", "key": "test_cmd", "value": "cargo test" }),
            &mut conversation,
            &mut pins,
        )
        .unwrap();

        let (res, _) = apply_manage_context(
            &json!({ "action": "compact_history", "summary": "Completed step 1." }),
            &mut conversation,
            &mut pins,
        )
        .expect("compact should succeed");

        // The oldest request and its answer go together: three messages.
        assert!(res.contains("Compacted 3 earlier messages"));
        assert_eq!(conversation[0]["role"], "system");
        let summary_content = conversation[1]["content"].as_str().unwrap();
        assert!(summary_content.contains("Completed step 1."));
        assert!(summary_content.contains("test_cmd"));
        assert!(summary_content.contains("cargo test"));

        // The last two user turns survive.
        let turns: Vec<&str> = conversation
            .iter()
            .filter(|message| message.get("role").and_then(Value::as_str) == Some("user"))
            .filter_map(|message| message.get("content").and_then(Value::as_str))
            .collect();
        assert!(turns.contains(&"step 2"));
        assert!(turns.contains(&"step 3"));
        assert!(!turns.contains(&"step 1"));
    }

    #[test]
    fn compacting_never_orphans_a_tool_result() {
        // The old implementation cut at a raw index, which could land between
        // an assistant's tool call and the tool result that answers it. An
        // OpenAI-compatible server rejects that turn.
        let mut conversation = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "step 1" }),
            json!({
                "role": "assistant",
                "content": "",
                "tool_calls": [{
                    "id": "c1",
                    "type": "function",
                    "function": { "name": "read_file", "arguments": "{}" }
                }]
            }),
            json!({ "role": "tool", "tool_call_id": "c1", "content": "big output" }),
            json!({ "role": "user", "content": "step 2" }),
            json!({ "role": "user", "content": "step 3" }),
        ];
        let mut pins = ContextPins::default();

        apply_manage_context(
            &json!({ "action": "compact_history", "summary": "Read a file." }),
            &mut conversation,
            &mut pins,
        )
        .expect("compact should succeed");

        // Every tool result answers an assistant call that came before it.
        let mut requested: Vec<String> = Vec::new();
        let mut answered: Vec<String> = Vec::new();
        for message in &conversation {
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
    fn compacting_a_short_conversation_does_nothing() {
        let mut conversation = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "hello" }),
        ];
        let mut pins = ContextPins::default();

        let (res, _) = apply_manage_context(
            &json!({ "action": "compact_history", "summary": "Nothing to say." }),
            &mut conversation,
            &mut pins,
        )
        .expect("compact should not error");

        assert!(res.contains("already compact"));
        assert_eq!(conversation.len(), 2);
    }
}
