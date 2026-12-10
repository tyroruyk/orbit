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

            // Keep index 0 (system prompt) and the last 2 messages (the current
            // assistant tool_call turn, if present, and any trailing user prompt).
            if conversation.len() <= 3 {
                let msg = "Conversation is already compact; nothing to remove.".to_string();
                return Ok((msg.clone(), msg));
            }

            let system_msg = conversation[0].clone();
            let tail_start = conversation.len().saturating_sub(2);
            let removed_count = tail_start.saturating_sub(1);
            let tail: Vec<Value> = conversation[tail_start..].to_vec();

            let mut compacted_text = format!("[COMPACTED CONTEXT]\n{summary}");
            if !pins.is_empty() {
                compacted_text.push_str(&pins.render_block());
            }

            conversation.clear();
            conversation.push(system_msg);
            conversation.push(json!({
                "role": "user",
                "content": compacted_text,
            }));
            conversation.extend(tail);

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
            json!({ "role": "assistant", "content": "calling manage_context" }),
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

        assert!(res.contains("Compacted 2 earlier messages"));
        assert_eq!(conversation[0]["role"], "system");
        let summary_content = conversation[1]["content"].as_str().unwrap();
        assert!(summary_content.contains("Completed step 1."));
        assert!(summary_content.contains("test_cmd"));
        assert!(summary_content.contains("cargo test"));
    }
}
