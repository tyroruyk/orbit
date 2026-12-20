//! The local Ollama provider.
//!
//! Talks to the Ollama service on loopback. Two endpoints matter:
//! `POST /api/show` for capability detection and `POST /api/chat` for streaming
//! chat completions.
//!
//! The client is built with `.no_proxy()` and `redirect::none()` so a proxy
//! environment variable can never redirect local traffic off the machine — the
//! same posture ORBIT already uses for the normal chat path.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    BoxFuture, ChatRequest, ChunkSink, ModelCapabilities, Provider, StreamChunk, ToolCall,
};

/// The default local Ollama endpoint.
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11434";

/// The Ollama provider.
pub struct OllamaProvider {
    client: reqwest::Client,
    base_url: String,
    capabilities_cache: Mutex<HashMap<String, ModelCapabilities>>,
}

impl OllamaProvider {
    /// Create a provider pointed at the default loopback endpoint.
    pub fn new() -> Self {
        Self::with_base_url(DEFAULT_BASE_URL)
    }

    /// Create a provider pointed at a custom endpoint.
    pub fn with_base_url(base_url: &str) -> Self {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .read_timeout(Duration::from_secs(180))
            .pool_max_idle_per_host(4)
            .build()
            .expect("valid reqwest client configuration");

        Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            capabilities_cache: Mutex::new(HashMap::new()),
        }
    }

    /// List the models the local service has pulled.
    ///
    /// An empty list comes back when the service is not running, so the
    /// caller can carry on with whatever else it has.
    pub async fn list_models(&self) -> Result<Vec<String>, String> {
        let response = self
            .client
            .get(format!("{}/api/tags", self.base_url))
            .send()
            .await
            .map_err(|error| format!("Could not reach Ollama: {error}"))?;

        let status = response.status();
        if !status.is_success() {
            return Err(format!("Ollama returned {status}."));
        }

        let payload: Value = response
            .json()
            .await
            .map_err(|error| format!("Ollama returned an unexpected response: {error}"))?;

        Ok(parse_model_ids(&payload))
    }
}

/// Pull the model names out of an `/api/tags` response.
///
/// Ollama nests the name under `name` inside each entry of `models`.
pub fn parse_model_ids(payload: &Value) -> Vec<String> {
    let Some(entries) = payload.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut models = Vec::new();
    for entry in entries {
        let Some(name) = entry.get("name").and_then(Value::as_str) else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || models.iter().any(|seen| seen == name) {
            continue;
        }
        models.push(name.to_string());
    }

    models
}

impl Default for OllamaProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Deserialize)]
struct OllamaShowResponse {
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default)]
    parameters: String,
    #[serde(default)]
    model_info: serde_json::Map<String, Value>,
}

#[derive(Debug, Default, Deserialize)]
struct OllamaToolCallFunction {
    #[serde(default)]
    name: String,
    #[serde(default)]
    arguments: Value,
}

#[derive(Debug, Default, Deserialize)]
struct OllamaToolCall {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: OllamaToolCallFunction,
}

#[derive(Debug, Deserialize)]
struct OllamaStreamMessage {
    #[serde(default)]
    content: String,
    #[serde(default)]
    thinking: String,
    #[serde(default)]
    tool_calls: Vec<OllamaToolCall>,
}

#[derive(Debug, Deserialize)]
struct OllamaStreamChunk {
    #[serde(default)]
    message: Option<OllamaStreamMessage>,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    error: Option<String>,
}

impl Provider for OllamaProvider {
    fn capabilities<'a>(&'a self, model: &'a str) -> BoxFuture<'a, ModelCapabilities> {
        Box::pin(async move {
            if let Ok(cache) = self.capabilities_cache.lock()
                && let Some(capabilities) = cache.get(model)
            {
                return *capabilities;
            }

            let capabilities = self.fetch_capabilities(model).await.unwrap_or_default();

            if let Ok(mut cache) = self.capabilities_cache.lock() {
                cache.insert(model.to_string(), capabilities);
            }
            capabilities
        })
    }

    fn chat_stream<'a>(
        &'a self,
        request: ChatRequest,
        on_chunk: &'a mut dyn ChunkSink,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let mut options = serde_json::Map::new();
            options.insert("temperature".into(), json!(request.temperature));
            if request.num_ctx > 0 {
                options.insert("num_ctx".into(), json!(request.num_ctx));
            }
            if let Some(max_output_tokens) = request.max_output_tokens {
                options.insert("num_predict".into(), json!(max_output_tokens));
            }

            let mut payload = json!({
                "model": request.model,
                // The conversation is rendered into this API's own shape: the tool
                // arguments stay an object and a tool result is addressed by the
                // name of the tool that produced it.
                "messages": super::to_ollama_messages(&request.messages),
                "stream": true,
                "keep_alive": request.keep_alive,
                "options": Value::Object(options),
            });

            if !request.tools.is_empty()
                && let Some(object) = payload.as_object_mut()
            {
                object.insert("tools".into(), Value::Array(request.tools));
            }

            if let Some(think) = request.think
                && let Some(object) = payload.as_object_mut()
            {
                // Ollama accepts a boolean or an effort level. The level is
                // what lets the harness ask for *how much* reasoning rather
                // than only whether to reason at all.
                //
                // The level strings are Ollama's own: it rejects the
                // OpenAI-compatible spelling "none" outright, so "off" is sent
                // as the boolean `false`.
                object.insert("think".into(), think.ollama_think());
            }

            let mut response = self
                .client
                .post(format!("{}/api/chat", self.base_url))
                .json(&payload)
                .send()
                .await
                .map_err(|error| format!("Could not reach Ollama: {error}"))?;

            if !response.status().is_success() {
                let status = response.status();
                let body = response.text().await.unwrap_or_default();
                let trimmed = body.trim();
                return Err(if trimmed.is_empty() {
                    format!("Ollama returned {status}.")
                } else {
                    format!("Ollama returned {status}: {trimmed}")
                });
            }

            let mut pending: Vec<u8> = Vec::new();

            while let Some(bytes) = response
                .chunk()
                .await
                .map_err(|error| format!("Could not read Ollama's streaming response: {error}"))?
            {
                pending.extend_from_slice(&bytes);

                while let Some(newline) = pending.iter().position(|byte| *byte == b'\n') {
                    let line = pending[..newline].to_vec();
                    pending.drain(..=newline);
                    let trimmed = String::from_utf8_lossy(&line).trim().to_string();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let Ok(parsed) = serde_json::from_str::<OllamaStreamChunk>(trimmed.as_str())
                    else {
                        continue;
                    };
                    if let Some(error) = parsed.error {
                        return Err(format!("Ollama reported an error: {error}"));
                    }
                    if let Some(message) = parsed.message {
                        if !message.thinking.is_empty() {
                            on_chunk.push(StreamChunk::Thinking(message.thinking));
                        }
                        if !message.content.is_empty() {
                            on_chunk.push(StreamChunk::Content(message.content));
                        }
                        for call in message.tool_calls {
                            on_chunk.push(StreamChunk::ToolCall(ToolCall {
                                id: call.id,
                                name: call.function.name,
                                arguments: normalize_arguments(call.function.arguments),
                            }));
                        }
                    }
                    if parsed.done {
                        return Ok(());
                    }
                }
            }

            // A final chunk without a trailing newline.
            let tail = String::from_utf8_lossy(&pending).trim().to_string();
            if !tail.is_empty()
                && let Ok(parsed) = serde_json::from_str::<OllamaStreamChunk>(&tail)
                && let Some(message) = parsed.message
            {
                if !message.thinking.is_empty() {
                    on_chunk.push(StreamChunk::Thinking(message.thinking));
                }
                if !message.content.is_empty() {
                    on_chunk.push(StreamChunk::Content(message.content));
                }
            }

            Ok(())
        })
    }
}

impl OllamaProvider {
    async fn fetch_capabilities(&self, model: &str) -> Option<ModelCapabilities> {
        let response = self
            .client
            .post(format!("{}/api/show", self.base_url))
            .json(&json!({ "model": model }))
            .send()
            .await
            .ok()?;

        if !response.status().is_success() {
            return None;
        }

        let parsed = response.json::<OllamaShowResponse>().await.ok()?;
        let context_window = extract_ollama_context_window(&parsed.parameters, &parsed.model_info);
        Some(ModelCapabilities {
            supports_thinking: parsed
                .capabilities
                .iter()
                .any(|capability| capability == "thinking"),
            supports_tools: parsed
                .capabilities
                .iter()
                .any(|capability| capability == "tools"),
            supports_vision: parsed
                .capabilities
                .iter()
                .any(|capability| capability == "vision"),
            context_window,
        })
    }
}

/// Extract the model's context window from Ollama's `/api/show` payload.
///
/// Prefers an explicit `num_ctx` directive in `parameters` (Modelfile override),
/// falling back to any `*.context_length` key in `model_info`.
fn extract_ollama_context_window(
    parameters: &str,
    model_info: &serde_json::Map<String, Value>,
) -> Option<usize> {
    for line in parameters.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() == Some("num_ctx")
            && let Some(raw) = parts.next()
            && let Ok(value) = raw.parse::<usize>()
            && value > 0
        {
            return Some(value);
        }
    }

    for (key, value) in model_info {
        if (key == "context_length" || key.ends_with(".context_length"))
            && let Some(n) = value.as_u64()
            && n > 0
        {
            return usize::try_from(n).ok();
        }
    }

    None
}

/// Ollama sometimes sends tool arguments as a JSON string rather than an object.
pub fn normalize_arguments(arguments: Value) -> Value {
    match arguments {
        Value::String(text) => {
            serde_json::from_str(&text).unwrap_or(Value::Object(Default::default()))
        }
        Value::Object(map) => Value::Object(map),
        _ => Value::Object(Default::default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_string_arguments() {
        let normalized = normalize_arguments(Value::String("{\"a\":1}".into()));
        assert_eq!(normalized["a"], json!(1));
    }

    #[test]
    fn normalizes_object_arguments_unchanged() {
        let normalized = normalize_arguments(json!({ "a": 1 }));
        assert_eq!(normalized["a"], json!(1));
    }

    #[test]
    fn normalizes_invalid_arguments_to_empty_object() {
        let normalized = normalize_arguments(Value::String("not json".into()));
        assert!(normalized.is_object());
        assert_eq!(normalized.as_object().unwrap().len(), 0);
    }
}
