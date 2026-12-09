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
/// So the translation lives here, at the boundary, rather than in the agent
/// loop: the loop stays provider-agnostic and each server only ever sees the
/// fields it documents.
pub fn to_openai_messages(messages: &[Value]) -> Vec<Value> {
    messages.iter().map(to_openai_message).collect()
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelCapabilities {
    pub supports_thinking: bool,
    pub supports_tools: bool,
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

/// A request to a chat model.
#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    /// Conversation messages as JSON objects with `role` and `content`.
    pub messages: Vec<Value>,
    /// Tool schemas, in the OpenAI function-calling shape.
    pub tools: Vec<Value>,
    /// Whether to request reasoning output.
    pub think: Option<bool>,
    pub num_ctx: u64,
    pub temperature: f64,
    pub keep_alive: &'static str,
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
}
