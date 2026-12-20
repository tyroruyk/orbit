//! Live resource meter for the coding agent (inspired by FreeHand).
//!
//! Tracks round budget, estimated context usage, tool call count, and elapsed
//! wall-clock time so both the model and the UI can see how much headroom
//! remains on every turn.

use std::time::Instant;

use serde::Serialize;
use serde_json::Value;

/// The context usage, as a percentage, at which a turn is considered tight.
pub const LOW_BUDGET_CONTEXT_PERCENT: u8 = 80;

/// The number of rounds left at which a turn is considered nearly over.
pub const LOW_BUDGET_ROUNDS_LEFT: usize = 2;

/// A point-in-time snapshot of resource usage for an active agent turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeterSnapshot {
    /// 1-based round number currently executing.
    pub round: usize,
    /// Maximum tool rounds permitted for this turn.
    pub max_rounds: usize,
    /// Estimated prompt tokens currently in the conversation.
    pub estimated_tokens: usize,
    /// Estimated tokens used by the tool schemas attached to the request.
    pub tool_schema_tokens: usize,
    /// Reported or explicitly selected context window limit in tokens.
    pub context_limit: usize,
    /// Estimated percentage of the context window currently occupied (0..=100).
    pub context_percent: u8,
    /// Total tool calls completed so far in this turn.
    pub tool_calls: usize,
    /// Elapsed wall-clock time since the turn started, in milliseconds.
    pub elapsed_ms: u64,
    /// True when the turn is close to one of its limits.
    ///
    /// The frontend shows a warning when this is set, so it has to be
    /// computed here: the frontend cannot derive it, because only the
    /// backend knows the context window the model was actually given.
    pub low_budget: bool,
}

impl MeterSnapshot {
    /// Format a compact single-line meter tag for the model.
    ///
    /// Appended to the last tool result of each round so the model can budget
    /// its remaining rounds and context window without silent cutoffs.
    pub fn format_for_model(&self) -> String {
        let elapsed_secs = (self.elapsed_ms as f64) / 1000.0;
        let mut line = format!(
            "[METER] round={}/{} | ctx={}/{} ({}%) | tools={} | elapsed={:.1}s",
            self.round,
            self.max_rounds,
            format_tokens(self.estimated_tokens),
            format_tokens(self.context_limit),
            self.context_percent,
            self.tool_calls,
            elapsed_secs,
        );

        let rounds_left = self.max_rounds.saturating_sub(self.round);
        if self.context_percent >= LOW_BUDGET_CONTEXT_PERCENT
            && rounds_left <= LOW_BUDGET_ROUNDS_LEFT
        {
            line.push_str(" | LOW_BUDGET: wrap up and summarize now");
        } else if self.context_percent >= LOW_BUDGET_CONTEXT_PERCENT {
            line.push_str(" | HIGH_CONTEXT: avoid large file reads");
        } else if rounds_left <= LOW_BUDGET_ROUNDS_LEFT {
            line.push_str(" | LOW_ROUNDS: finish remaining steps and report");
        }

        line
    }
}

/// Tracks resource consumption across a single `run_loop` execution.
pub struct TurnMeter {
    started_at: Instant,
    max_rounds: usize,
    context_limit: usize,
}

impl TurnMeter {
    /// Create a new meter starting now.
    pub fn new(max_rounds: usize, context_limit: usize) -> Self {
        Self {
            started_at: Instant::now(),
            max_rounds,
            context_limit,
        }
    }

    /// Capture a snapshot for the given 0-based `round_index`.
    pub fn snapshot(
        &self,
        round_index: usize,
        conversation: &[Value],
        tool_calls: usize,
        tool_schemas: &[Value],
    ) -> MeterSnapshot {
        let tool_schema_tokens = estimate_conversation_tokens(tool_schemas);
        let estimated_tokens =
            estimate_conversation_tokens(conversation).saturating_add(tool_schema_tokens);
        let context_percent = if self.context_limit == 0 {
            0
        } else {
            ((estimated_tokens.saturating_mul(100)) / self.context_limit).min(100) as u8
        };

        let rounds_left = self
            .max_rounds
            .saturating_sub(round_index.saturating_add(1));
        let low_budget =
            context_percent >= LOW_BUDGET_CONTEXT_PERCENT || rounds_left <= LOW_BUDGET_ROUNDS_LEFT;

        MeterSnapshot {
            round: round_index.saturating_add(1),
            max_rounds: self.max_rounds,
            estimated_tokens,
            tool_schema_tokens,
            context_limit: self.context_limit,
            context_percent,
            tool_calls,
            elapsed_ms: self.started_at.elapsed().as_millis() as u64,
            low_budget,
        }
    }
}

/// Fast, allocation-free token estimate (~4 chars per token plus per-message overhead).
pub fn estimate_conversation_tokens(conversation: &[Value]) -> usize {
    conversation
        .iter()
        .map(|message| {
            let chars = json_len(message);
            // ~4 bytes per token + 4 tokens of framing overhead per message.
            (chars / 4).saturating_add(4)
        })
        .sum()
}

/// Exact compact JSON byte length matching `serde_json::Value::to_string().len()`
/// without allocating a serialized `String`.
fn json_len(value: &Value) -> usize {
    match value {
        Value::Null => 4,
        Value::Bool(true) => 4,
        Value::Bool(false) => 5,
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                u64_decimal_len(u)
            } else if let Some(i) = n.as_i64() {
                i64_decimal_len(i)
            } else {
                n.to_string().len()
            }
        }
        Value::String(s) => json_str_len(s),
        Value::Array(arr) => {
            let mut len = 2; // '[' and ']'
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    len += 1; // ','
                }
                len += json_len(item);
            }
            len
        }
        Value::Object(map) => {
            let mut len = 2; // '{' and '}'
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    len += 1; // ','
                }
                len += json_str_len(k) + 1 + json_len(v); // key + ':' + value
            }
            len
        }
    }
}

fn json_str_len(s: &str) -> usize {
    let mut len = 2; // opening and closing '"'
    for &b in s.as_bytes() {
        len += match b {
            b'"' | b'\\' | 0x08 | 0x0C | b'\n' | b'\r' | b'\t' => 2,
            0x00..=0x1F => 6, // \u00XX
            _ => 1,
        };
    }
    len
}

fn u64_decimal_len(mut n: u64) -> usize {
    let mut digits = 1;
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits
}

fn i64_decimal_len(n: i64) -> usize {
    if n < 0 {
        1 + u64_decimal_len(n.unsigned_abs())
    } else {
        u64_decimal_len(n as u64)
    }
}

fn format_tokens(tokens: usize) -> String {
    if tokens >= 1_000 {
        format!("{:.1}k", (tokens as f64) / 1_000.0)
    } else {
        tokens.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn json_len_matches_serde_json_to_string_len() {
        let cases = vec![
            json!(null),
            json!(true),
            json!(false),
            json!(0),
            json!(42),
            json!(-1),
            json!(i64::MIN),
            json!(u64::MAX),
            json!(3.14159),
            json!(-0.001),
            json!(""),
            json!("hello world"),
            json!("quotes \" and backslash \\"),
            json!("lines\n\r\tand\x08\x0c"),
            json!("control\u{0000}\u{0001}\u{001f}chars"),
            json!("utf8: café 日本語 🚀"),
            json!([]),
            json!({}),
            json!([1, "two", null, true, false, {"nested": [1, 2, 3]}]),
            json!({
                "role": "assistant",
                "content": "Line 1\n\"quoted\" \\ path\t🚀",
                "tool_calls": [
                    {
                        "id": "call_1",
                        "function": {
                            "name": "edit_file",
                            "arguments": "{\"path\":\"a.rs\",\"old\":\"\\n\"}"
                        }
                    }
                ]
            }),
        ];

        for value in cases {
            assert_eq!(
                json_len(&value),
                value.to_string().len(),
                "mismatch for value: {value}"
            );
        }
    }

    #[test]
    fn estimates_tokens_and_clamps_percent() {
        let meter = TurnMeter::new(25, 100);
        let conversation = vec![
            json!({ "role": "system", "content": "a".repeat(200) }),
            json!({ "role": "user", "content": "b".repeat(400) }),
        ];

        let snap = meter.snapshot(0, &conversation, 0, &[]);
        assert_eq!(snap.round, 1);
        assert_eq!(snap.max_rounds, 25);
        assert!(snap.estimated_tokens > 100);
        assert_eq!(snap.context_percent, 100);
    }

    #[test]
    fn includes_tool_schemas_in_the_prompt_estimate() {
        let meter = TurnMeter::new(25, 16_384);
        let conversation = vec![json!({ "role": "user", "content": "hello" })];
        let schemas = vec![json!({
            "type": "function",
            "function": {
                "name": "search_workspace",
                "description": "Search indexed workspace files",
                "parameters": { "type": "object" }
            }
        })];

        let snapshot = meter.snapshot(0, &conversation, 0, &schemas);
        assert!(snapshot.tool_schema_tokens > 0);
        assert_eq!(
            snapshot.estimated_tokens,
            estimate_conversation_tokens(&conversation) + snapshot.tool_schema_tokens
        );
    }

    #[test]
    fn formats_normal_and_low_budget_warnings() {
        let normal = MeterSnapshot {
            round: 3,
            max_rounds: 25,
            estimated_tokens: 4_200,
            tool_schema_tokens: 0,
            context_limit: 16_384,
            context_percent: 26,
            tool_calls: 4,
            elapsed_ms: 12_400,
            low_budget: false,
        };
        assert_eq!(
            normal.format_for_model(),
            "[METER] round=3/25 | ctx=4.2k/16.4k (26%) | tools=4 | elapsed=12.4s"
        );

        let low_rounds = MeterSnapshot {
            round: 23,
            ..normal.clone()
        };
        assert!(low_rounds.format_for_model().contains("LOW_ROUNDS"));

        let high_ctx = MeterSnapshot {
            context_percent: 85,
            ..normal.clone()
        };
        assert!(high_ctx.format_for_model().contains("HIGH_CONTEXT"));

        let both = MeterSnapshot {
            round: 24,
            context_percent: 90,
            ..normal
        };
        assert!(both.format_for_model().contains("LOW_BUDGET"));
    }

    #[test]
    fn reports_low_budget_when_the_context_or_the_rounds_run_out() {
        let meter = TurnMeter::new(25, 16_384);

        // Plenty of context and plenty of rounds left.
        let roomy = meter.snapshot(
            0,
            &[json!({ "role": "system", "content": "short" })],
            0,
            &[],
        );
        assert!(!roomy.low_budget);

        // The context is nearly full.
        let heavy = meter.snapshot(
            0,
            &[json!({ "role": "system", "content": "x".repeat(60_000) })],
            0,
            &[],
        );
        assert!(heavy.low_budget);

        // The rounds are nearly spent.
        let late = meter.snapshot(
            23,
            &[json!({ "role": "system", "content": "short" })],
            0,
            &[],
        );
        assert!(late.low_budget);
    }

    #[test]
    fn serializes_low_budget_as_camel_case() {
        let snapshot = MeterSnapshot {
            round: 1,
            max_rounds: 25,
            estimated_tokens: 100,
            tool_schema_tokens: 0,
            context_limit: 16_384,
            context_percent: 10,
            tool_calls: 0,
            elapsed_ms: 5,
            low_budget: true,
        };

        let value = serde_json::to_value(&snapshot).expect("snapshot should serialize");
        assert_eq!(value.get("lowBudget"), Some(&serde_json::json!(true)));
        assert!(value.get("low_budget").is_none());
        assert_eq!(value.get("contextLimit"), Some(&serde_json::json!(16_384)));
    }
}
