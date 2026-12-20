//! Provider abstraction for local model backends.
//!
//! ORBIT ships two providers — the local Ollama service and an external
//! OpenAI-compatible API — and the agent talks to models through this trait so
//! a backend can be swapped without reworking the agent loop.
//!
//! The trait exposes a *normalized* stream: providers differ in wire format
//! (Ollama streams NDJSON, OpenAI-compatible servers stream SSE) and in how they
//! report tool calls, so each provider is responsible for translating into the
//! shapes below.

pub mod ollama;
pub mod openai;

use std::future::Future;
use std::pin::Pin;

use serde::Deserialize;
use serde_json::{Value, json};

/// A boxed future, so the trait stays object-safe.
///
/// The trait has to be usable as `dyn Provider` — the agent holds either the
/// Ollama provider or the external one behind the same pointer — and an
/// `async fn` in a trait cannot be called through a trait object. Returning
/// a boxed future is the usual way around that.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Render the agent's conversation for an OpenAI-compatible server.
///
/// The agent keeps the conversation in one canonical shape, because it has to
/// serve every backend at once. The two APIs disagree about the details, and
/// the differences are not cosmetic — an OpenAI-compatible server rejects the
/// conversation outright:
///
/// - `function.arguments` must be a **string** holding the serialized JSON.
///   The canonical shape keeps it an object, which is what Ollama wants.
/// - An assistant message that carries tool calls must have a `null`
///   `content`. An empty string is rejected.
/// - A tool result is matched to its call by `tool_call_id`. The canonical
///   shape also carries `tool_name`, which this API does not know.
///
/// - Strict OpenAI-compatible servers (Gemini, Anthropic proxies, Mistral,
///   Qwen, DeepSeek, llama.cpp templates) reject `role: "system"` messages
///   after the first message or multiple consecutive `system` messages, so all
///   system messages are folded into a single leading `system` message.
///
/// So the translation lives here, at the boundary, rather than in the agent
/// loop: the loop stays provider-agnostic and each server only ever sees the
/// fields it documents.
pub fn to_openai_messages(messages: &[Value]) -> Vec<Value> {
    let mut system_parts: Vec<String> = Vec::new();
    let mut non_system: Vec<Value> = Vec::with_capacity(messages.len());

    for message in messages {
        if message.get("role").and_then(Value::as_str) == Some("system") {
            if let Some(text) = message.get("content").and_then(Value::as_str) {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    system_parts.push(trimmed.to_string());
                }
            }
            continue;
        }
        non_system.push(to_openai_message(message));
    }

    if system_parts.is_empty() {
        return non_system;
    }

    let mut out = Vec::with_capacity(non_system.len() + 1);
    out.push(json!({
        "role": "system",
        "content": system_parts.join("\n\n"),
    }));
    out.extend(non_system);
    out
}

/// Render one message for an OpenAI-compatible server.
fn to_openai_message(message: &Value) -> Value {
    let Some(object) = message.as_object() else {
        return message.clone();
    };

    let mut rendered = object.clone();

    // A tool result is addressed by the id of the call it answers.
    if object.get("role").and_then(Value::as_str) == Some("tool") {
        rendered.remove("tool_name");
        return Value::Object(rendered);
    }

    // An assistant turn that asks for tools has no text of its own, and this
    // API wants that said as `null` rather than an empty string.
    if let Some(calls) = object.get("tool_calls").and_then(Value::as_array) {
        rendered.insert("content".to_string(), Value::Null);
        rendered.insert(
            "tool_calls".to_string(),
            Value::Array(calls.iter().map(to_openai_tool_call).collect()),
        );
    }

    // Translate attached images into OpenAI's multimodal content array.
    if let Some(images) = rendered
        .remove("images")
        .and_then(|v| v.as_array().cloned())
        .filter(|arr| !arr.is_empty())
    {
        let text = rendered
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut parts = Vec::with_capacity(images.len() + 1);
        if !text.is_empty() {
            parts.push(json!({ "type": "text", "text": text }));
        }
        for img in images {
            if let Some(raw) = img.as_str() {
                let url = if raw.starts_with("data:")
                    || raw.starts_with("http://")
                    || raw.starts_with("https://")
                {
                    raw.to_string()
                } else {
                    format!("data:image/png;base64,{raw}")
                };
                parts.push(json!({
                    "type": "image_url",
                    "image_url": { "url": url }
                }));
            }
        }
        rendered.insert("content".to_string(), Value::Array(parts));
    }

    Value::Object(rendered)
}

/// Render one tool call for an OpenAI-compatible server.
fn to_openai_tool_call(call: &Value) -> Value {
    let Some(object) = call.as_object() else {
        return call.clone();
    };

    let mut rendered = object.clone();

    if let Some(function) = object.get("function").and_then(Value::as_object) {
        let mut function = function.clone();

        // The arguments go out as the JSON text the model produced. A call
        // whose arguments are already a string is left alone rather than
        // encoded a second time.
        if let Some(arguments) = function.get("arguments") {
            let encoded = match arguments {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            function.insert("arguments".to_string(), Value::String(encoded));
        }

        rendered.insert("function".to_string(), Value::Object(function));
    }

    Value::Object(rendered)
}

/// Render the agent's conversation for the local Ollama service.
///
/// Ollama's `/api/chat` is more permissive than the OpenAI API: it takes the
/// tool arguments as an object rather than as JSON text, and it addresses a
/// tool result by `tool_name` rather than by the call id.
///
/// The canonical shape already matches most of this, so the translation is
/// mostly about dropping the field Ollama does not read.
pub fn to_ollama_messages(messages: &[Value]) -> Vec<Value> {
    messages.iter().map(to_ollama_message).collect()
}

/// Render one message for the local Ollama service.
fn to_ollama_message(message: &Value) -> Value {
    let Some(object) = message.as_object() else {
        return message.clone();
    };

    // A tool result is addressed by the name of the tool that produced it.
    if object.get("role").and_then(Value::as_str) == Some("tool") {
        let mut rendered = object.clone();
        rendered.remove("tool_call_id");
        return Value::Object(rendered);
    }

    // Ollama expects raw base64 strings in `images`, without the data URL prefix.
    if let Some(images) = object.get("images").and_then(Value::as_array) {
        let mut rendered = object.clone();
        let cleaned: Vec<Value> = images
            .iter()
            .filter_map(|v| v.as_str())
            .map(|raw| {
                let b64 = match raw.split_once(";base64,") {
                    Some((_, rest)) => rest,
                    None => raw,
                };
                Value::String(b64.to_string())
            })
            .collect();
        rendered.insert("images".to_string(), Value::Array(cleaned));
        return Value::Object(rendered);
    }

    message.clone()
}

/// The canonical tool-result message the agent builds.
///
/// Both providers read one of the two fields, so the agent emits both and
/// each one drops what it does not need.
pub fn tool_result_message(call_id: &str, tool_name: &str, content: &str) -> Value {
    json!({
        "role": "tool",
        "tool_name": tool_name,
        "tool_call_id": call_id,
        "content": content,
    })
}

/// What a model is capable of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCapabilities {
    pub supports_thinking: bool,
    pub supports_tools: bool,
    pub supports_vision: bool,
    /// Context window in tokens reported by the provider, if known.
    pub context_window: Option<usize>,
}

/// A tool call requested by the model.
#[derive(Debug, Clone)]
pub struct ToolCall {
    pub id: Option<String>,
    pub name: String,
    pub arguments: Value,
}

/// One chunk of a provider stream.
#[derive(Debug, Clone)]
pub enum StreamChunk {
    /// Visible assistant text.
    Content(String),
    /// Reasoning text, when the model exposes it.
    Thinking(String),
    /// A tool the model wants to call.
    ToolCall(ToolCall),
}

/// How much reasoning effort to ask a model for.
///
/// This lives in the provider layer rather than the agent layer because it is
/// part of the wire format: Ollama and OpenAI-compatible servers spell it
/// differently, and the mapping belongs next to the code that sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReasoningEffort {
    /// No reasoning output at all.
    Off,
    /// A little reasoning.
    Low,
    /// The default for a request that needs real work.
    #[default]
    Medium,
    /// Deep reasoning.
    High,
}

impl ReasoningEffort {
    /// The effort as an OpenAI-compatible `reasoning_effort` value.
    ///
    /// This spelling is **not** shared with Ollama. OpenAI-compatible servers
    /// accept `"none"`, `"low"`, `"medium"`, and `"high"`; Ollama's `think`
    /// field accepts only `"high"`, `"medium"`, `"low"`, `"max"`, `true`, and
    /// `false`. Sending `"none"` to Ollama is a 400, so each provider uses its
    /// own mapping — see [`ReasoningEffort::ollama_think`].
    pub fn as_str(self) -> &'static str {
        match self {
            ReasoningEffort::Off => "none",
            ReasoningEffort::Low => "low",
            ReasoningEffort::Medium => "medium",
            ReasoningEffort::High => "high",
        }
    }

    /// The effort as an Ollama `think` value.
    ///
    /// Ollama rejects the string `"none"`, so "off" has to be spelled as the
    /// boolean `false` and the rest as a level string.
    pub fn ollama_think(self) -> Value {
        match self {
            ReasoningEffort::Off => Value::Bool(false),
            ReasoningEffort::Low => Value::String("low".to_string()),
            ReasoningEffort::Medium => Value::String("medium".to_string()),
            ReasoningEffort::High => Value::String("high".to_string()),
        }
    }

    /// Whether any reasoning output is being requested.
    pub fn is_enabled(self) -> bool {
        !matches!(self, ReasoningEffort::Off)
    }
}

/// A request to a chat model.
#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    /// Conversation messages as JSON objects with `role` and `content`.
    pub messages: Vec<Value>,
    /// Tool schemas, in the OpenAI function-calling shape.
    pub tools: Vec<Value>,
    /// How much reasoning to request.
    ///
    /// `None` means "do not mention it": the provider's own default applies.
    /// `Some(Off)` means "explicitly do not think", which is a different
    /// instruction to a thinking-capable model.
    pub think: Option<ReasoningEffort>,
    pub num_ctx: u64,
    pub temperature: f64,
    pub keep_alive: &'static str,
    /// Optional output limit, mapped to `num_predict` by Ollama and `max_tokens`
    /// by OpenAI-compatible providers.
    pub max_output_tokens: Option<u32>,
}

impl Default for ChatRequest {
    fn default() -> Self {
        Self {
            model: String::new(),
            messages: Vec::new(),
            tools: Vec::new(),
            think: None,
            num_ctx: 8192,
            temperature: 0.2,
            keep_alive: "15m",
            max_output_tokens: None,
        }
    }
}

/// Per-turn controls exposed for local models.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelOptions {
    pub temperature: Option<f64>,
    /// Ollama-only context override. Colibri context is configured at runtime.
    pub context_length: Option<usize>,
    pub max_output_tokens: Option<u32>,
    pub keep_alive: Option<String>,
}

impl LocalModelOptions {
    pub fn ollama_keep_alive(&self) -> &'static str {
        match self.keep_alive.as_deref() {
            Some("0") => "0",
            Some("5m") => "5m",
            Some("1h") => "1h",
            Some("24h") => "24h",
            _ => "15m",
        }
    }
}

/// A sink for the chunks of a stream.
///
/// This is a trait object rather than a generic callback because the
/// [`Provider`] trait itself has to be usable as `dyn Provider` — the agent
/// holds either the Ollama provider or the external one behind the same
/// pointer. A generic method would make the trait not object-safe.
pub trait ChunkSink: Send {
    /// Take one chunk of the stream.
    fn push(&mut self, chunk: StreamChunk);
}

/// A sink that forwards every chunk to a closure.
pub struct CallbackSink<F>(pub F);

impl<F> ChunkSink for CallbackSink<F>
where
    F: FnMut(StreamChunk) + Send,
{
    fn push(&mut self, chunk: StreamChunk) {
        (self.0)(chunk);
    }
}

/// A model backend.
pub trait Provider: Send + Sync {
    /// Detect what a given model supports.
    fn capabilities<'a>(&'a self, model: &'a str) -> BoxFuture<'a, ModelCapabilities>;

    /// Stream a chat completion, invoking `on_chunk` as each chunk arrives.
    ///
    /// Implementations must surface tool calls as [`StreamChunk::ToolCall`] and
    /// must not swallow upstream errors.
    fn chat_stream<'a>(
        &'a self,
        request: ChatRequest,
        on_chunk: &'a mut dyn ChunkSink,
    ) -> BoxFuture<'a, Result<(), String>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The assistant turn the agent builds when the model asks for a tool.
    fn assistant_tool_call_message() -> Value {
        json!({
            "role": "assistant",
            "content": "",
            "tool_calls": [{
                "id": "main:0:0",
                "type": "function",
                "function": {
                    "name": "read_file",
                    "arguments": { "path": "a.txt" }
                }
            }]
        })
    }

    /// The tool result the agent builds.
    fn a_tool_result_message() -> Value {
        tool_result_message("main:0:0", "read_file", "the file contents")
    }

    #[test]
    fn openai_sends_the_tool_arguments_as_a_string() {
        // This is what an OpenAI-compatible server rejects outright: the
        // arguments have to be the JSON text the model produced.
        let rendered = to_openai_messages(&[assistant_tool_call_message()]);

        let arguments = &rendered[0]["tool_calls"][0]["function"]["arguments"];
        assert!(
            arguments.is_string(),
            "arguments must be a string, got {arguments}"
        );
        assert_eq!(arguments, &json!("{\"path\":\"a.txt\"}"));
    }

    #[test]
    fn openai_gives_an_assistant_tool_call_a_null_content() {
        let rendered = to_openai_messages(&[assistant_tool_call_message()]);
        assert!(rendered[0]["content"].is_null());
    }

    #[test]
    fn openai_addresses_a_tool_result_by_its_call_id() {
        let rendered = to_openai_messages(&[a_tool_result_message()]);
        assert_eq!(rendered[0]["tool_call_id"], json!("main:0:0"));
        assert_eq!(rendered[0]["role"], json!("tool"));
    }

    #[test]
    fn openai_drops_the_field_it_does_not_know() {
        let rendered = to_openai_messages(&[a_tool_result_message()]);
        assert!(
            rendered[0].get("tool_name").is_none(),
            "tool_name is not part of this API"
        );
    }

    #[test]
    fn openai_does_not_encode_arguments_that_are_already_a_string() {
        // A model that sends its arguments as text must not have that text
        // encoded a second time.
        let message = json!({
            "role": "assistant",
            "content": "",
            "tool_calls": [{
                "id": "call_1",
                "type": "function",
                "function": {
                    "name": "read_file",
                    "arguments": "{\"path\":\"a.txt\"}"
                }
            }]
        });

        let rendered = to_openai_messages(&[message]);
        assert_eq!(
            rendered[0]["tool_calls"][0]["function"]["arguments"],
            json!("{\"path\":\"a.txt\"}")
        );
    }

    #[test]
    fn ollama_keeps_the_tool_arguments_as_an_object() {
        // The local service wants the object form, and sending it the string
        // form would break the tool call.
        let rendered = to_ollama_messages(&[assistant_tool_call_message()]);

        let arguments = &rendered[0]["tool_calls"][0]["function"]["arguments"];
        assert!(
            arguments.is_object(),
            "arguments must be an object, got {arguments}"
        );
        assert_eq!(arguments["path"], json!("a.txt"));
    }

    #[test]
    fn ollama_addresses_a_tool_result_by_its_tool_name() {
        let rendered = to_ollama_messages(&[a_tool_result_message()]);
        assert_eq!(rendered[0]["tool_name"], json!("read_file"));
    }

    #[test]
    fn ollama_drops_the_field_it_does_not_read() {
        let rendered = to_ollama_messages(&[a_tool_result_message()]);
        assert!(
            rendered[0].get("tool_call_id").is_none(),
            "tool_call_id is not part of this API"
        );
    }

    #[test]
    fn ollama_keeps_an_assistant_turn_as_it_is() {
        // The local service takes the content as a string, so an empty one
        // stays empty rather than becoming null.
        let rendered = to_ollama_messages(&[assistant_tool_call_message()]);
        assert_eq!(rendered[0]["content"], json!(""));
    }

    #[test]
    fn an_ordinary_message_passes_through_unchanged() {
        let message = json!({ "role": "user", "content": "hello" });
        assert_eq!(
            to_openai_messages(std::slice::from_ref(&message)),
            vec![message.clone()]
        );
        assert_eq!(
            to_ollama_messages(&[message]),
            vec![json!({ "role": "user", "content": "hello" })]
        );
    }

    #[test]
    fn openai_folds_mid_and_trailing_system_messages_into_leading_system() {
        let messages = vec![
            json!({ "role": "system", "content": "Base prompt" }),
            json!({ "role": "user", "content": "/seo /copy fix meta tags" }),
            json!({ "role": "system", "content": "Skill 1 instructions" }),
            json!({ "role": "system", "content": "Skill 2 instructions" }),
            json!({ "role": "assistant", "content": "Working on it." }),
            json!({ "role": "system", "content": "Active todos" }),
        ];

        let rendered = to_openai_messages(&messages);
        assert_eq!(rendered.len(), 3);
        assert_eq!(rendered[0]["role"], "system");
        assert_eq!(
            rendered[0]["content"],
            "Base prompt\n\nSkill 1 instructions\n\nSkill 2 instructions\n\nActive todos"
        );
        assert_eq!(rendered[1]["role"], "user");
        assert_eq!(rendered[2]["role"], "assistant");
    }
}
