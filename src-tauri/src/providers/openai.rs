//! The OpenAI-compatible provider.
//!
//! Talks to any server that speaks the OpenAI chat-completions API: OpenAI
//! itself, but also the many local and hosted servers that copy its shape —
//! LM Studio, vLLM, llama.cpp's server, Together, Groq, and others.
//!
//! Two endpoints matter: `POST /v1/chat/completions` for streaming chat
//! completions and `GET /v1/models` for listing what the server offers.
//!
//! The stream is SSE, not the NDJSON Ollama uses, so the reader here splits on
//! blank lines and keeps the `data:` prefix. Tool calls arrive as *deltas*:
//! each chunk carries a fragment of the call, and the fragments only form a
//! complete call once the stream ends. So the fragments are accumulated here
//! and emitted as one [`StreamChunk::ToolCall`] at the end of the stream.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    BoxFuture, ChatRequest, ChunkSink, ModelCapabilities, Provider, ReasoningEffort, StreamChunk,
    ToolCall,
};

/// The default OpenAI endpoint.
pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";

/// An OpenAI-compatible provider.
pub struct OpenAiProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    is_local_colibri: bool,
    capabilities_cache: Mutex<HashMap<String, ModelCapabilities>>,
}

impl OpenAiProvider {
    /// Create a provider pointed at a custom endpoint.
    pub fn with_base_url(base_url: &str, api_key: &str) -> Self {
        let client = reqwest::Client::builder()
            // A proxy may be legitimate here — an external API is often
            // reached through one — so the proxy is left alone, unlike the
            // loopback Ollama client.
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(300))
            .tcp_keepalive(Some(Duration::from_secs(30)))
            .pool_idle_timeout(Duration::from_secs(30))
            .pool_max_idle_per_host(4)
            .build()
            .expect("valid reqwest client configuration");

        Self {
            client,
            base_url: normalize_base_url(base_url),
            api_key: api_key.trim().to_string(),
            is_local_colibri: false,
            capabilities_cache: Mutex::new(HashMap::new()),
        }
    }

    /// Create a loopback-tuned provider (e.g. for local Colibri MoE servers)
    /// that bypasses system HTTP proxies and allows extended NVMe prefill windows.
    pub fn loopback(base_url: &str) -> Self {
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .read_timeout(Duration::from_secs(600))
            .tcp_keepalive(Some(Duration::from_secs(30)))
            .pool_idle_timeout(Duration::from_secs(30))
            .pool_max_idle_per_host(4)
            .build()
            .expect("valid loopback reqwest client configuration");

        Self {
            client,
            base_url: normalize_base_url(base_url),
            api_key: String::new(),
            is_local_colibri: true,
            capabilities_cache: Mutex::new(HashMap::new()),
        }
    }

    /// Non-blocking 1-token warmup request for local Colibri engines so Metal
    /// shaders compile, dense weights page into RAM, and the base system prompt
    /// enters `[PREFIX] store` before the user sends their first message.
    pub async fn warm_prefix(&self, model: &str, system_prompt: &str) -> Result<(), String> {
        let payload = json!({
            "model": model,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": "ok" }
            ],
            "max_tokens": 1,
            "temperature": 0.0,
            "stream": false,
            "enable_thinking": false,
            "chat_template_kwargs": { "enable_thinking": false }
        });
        let response = self
            .request(reqwest::Method::POST, "/chat/completions")
            .json(&payload)
            .send()
            .await
            .map_err(|error| {
                format!(
                    "Could not warm up Colibri at {}: {}",
                    self.base_url,
                    format_error_chain(&error)
                )
            })?;
        let status = response.status();
        if !status.is_success() {
            let body = response
                .text()
                .await
                .map_err(|error| format!("Could not read Colibri warmup error: {error}"))?;
            return Err(describe_http_error(status, &body));
        }
        Ok(())
    }

    /// A request builder with the authorization header already set.
    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let request = self
            .client
            .request(method, format!("{}{path}", self.base_url));
        if self.api_key.is_empty() {
            request
        } else {
            request.bearer_auth(&self.api_key)
        }
    }

    /// List the models the server offers.
    ///
    /// Returns the model ids, in the order the server gave them.
    pub async fn list_models(&self) -> Result<Vec<String>, String> {
        let response = self
            .request(reqwest::Method::GET, "/models")
            .send()
            .await
            .map_err(|error| format!("Could not reach {url}: {error}", url = self.base_url))?;

        let status = response.status();
        let body = response.text().await.unwrap_or_default();

        if !status.is_success() {
            return Err(describe_http_error(status, &body));
        }

        let parsed: Value = serde_json::from_str(&body)
            .map_err(|error| format!("The server returned an unexpected response: {error}"))?;

        Ok(parse_model_ids(&parsed))
    }

    /// Query `/models` for the model's context window, vision, and reasoning metadata.
    ///
    /// Many OpenAI-compatible servers (OpenRouter, vLLM, LiteLLM, LM Studio,
    /// Together, etc.) attach `context_length`, `architecture.input_modalities`,
    /// and `supported_parameters` to each model entry.
    async fn fetch_model_metadata(
        &self,
        model: &str,
    ) -> (Option<usize>, Option<bool>, Option<bool>) {
        let response = match self.request(reqwest::Method::GET, "/models").send().await {
            Ok(resp) if resp.status().is_success() => resp,
            _ => return (None, None, None),
        };
        let payload: Value = match response.json().await {
            Ok(v) => v,
            Err(_) => return (None, None, None),
        };
        (
            extract_openai_context_window(&payload, model),
            extract_openai_supports_vision(&payload, model),
            extract_openai_supports_thinking(&payload, model),
        )
    }
}

/// Extract whether a model supports reasoning/thinking from a `/v1/models` payload.
fn extract_openai_supports_thinking(payload: &Value, model: &str) -> Option<bool> {
    let entries = payload.get("data").and_then(Value::as_array)?;
    let entry = entries
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(model))?;

    for key in ["supported_parameters", "supported_generation_methods"] {
        if let Some(params) = entry.get(key).and_then(Value::as_array) {
            let has_reasoning = params.iter().filter_map(Value::as_str).any(|p| {
                matches!(
                    p.to_ascii_lowercase().as_str(),
                    "reasoning" | "reasoning_effort" | "include_reasoning" | "thinking"
                )
            });
            if has_reasoning {
                return Some(true);
            }
        }
    }

    if let Some(flag) = entry
        .get("capabilities")
        .and_then(|c| c.get("reasoning").or_else(|| c.get("thinking")))
        .and_then(Value::as_bool)
        .or_else(|| entry.get("supports_reasoning").and_then(Value::as_bool))
        .or_else(|| entry.get("thinking").and_then(Value::as_bool))
    {
        return Some(flag);
    }

    None
}

/// Extract whether a model supports image input from a `/v1/models` payload,
/// if the provider reports modality metadata (e.g. OpenRouter's
/// `architecture.input_modalities` or `architecture.modality`).
fn extract_openai_supports_vision(payload: &Value, model: &str) -> Option<bool> {
    let entries = payload.get("data").and_then(Value::as_array)?;
    let entry = entries
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(model))?;

    if let Some(modalities) = entry
        .get("architecture")
        .and_then(|arch| arch.get("input_modalities"))
        .and_then(Value::as_array)
        .or_else(|| entry.get("input_modalities").and_then(Value::as_array))
    {
        return Some(
            modalities
                .iter()
                .filter_map(Value::as_str)
                .any(|m| m.eq_ignore_ascii_case("image")),
        );
    }

    if let Some(modality) = entry
        .get("architecture")
        .and_then(|arch| arch.get("modality"))
        .and_then(Value::as_str)
    {
        let input_side = modality.split("->").next().unwrap_or(modality);
        return Some(input_side.to_ascii_lowercase().contains("image"));
    }

    if let Some(flag) = entry
        .get("capabilities")
        .and_then(|c| c.get("vision"))
        .and_then(Value::as_bool)
        .or_else(|| entry.get("supports_vision").and_then(Value::as_bool))
    {
        return Some(flag);
    }

    None
}

/// Extract a model's context window from a `/v1/models` payload, if reported.
fn extract_openai_context_window(payload: &Value, model: &str) -> Option<usize> {
    let entries = payload.get("data").and_then(Value::as_array)?;
    let entry = entries
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(model))?;

    for key in [
        "context_length",
        "context_window",
        "max_context_length",
        "max_model_len",
        "input_token_limit",
    ] {
        if let Some(n) = entry.get(key).and_then(Value::as_u64)
            && n > 0
        {
            return usize::try_from(n).ok();
        }
    }

    if let Some(n) = entry
        .get("top_provider")
        .and_then(|tp| tp.get("context_length"))
        .and_then(Value::as_u64)
        && n > 0
    {
        return usize::try_from(n).ok();
    }

    None
}

/// Pull the model ids out of a `/v1/models` response.
pub fn parse_model_ids(payload: &Value) -> Vec<String> {
    let Some(entries) = payload.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut models = Vec::new();
    for entry in entries {
        let Some(id) = entry.get("id").and_then(Value::as_str) else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() || models.iter().any(|seen| seen == id) {
            continue;
        }
        models.push(id.to_string());
    }

    models
}

/// Normalize a base URL: trim whitespace and any trailing slashes.
///
/// A user typing `https://api.openai.com/v1/` and one typing
/// `https://api.openai.com/v1` mean the same thing, and the request paths
/// already start with a slash, so a trailing slash would double up.
pub fn normalize_base_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        DEFAULT_BASE_URL.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Turn a non-success HTTP response into a readable message.
fn describe_http_error(status: reqwest::StatusCode, body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return format!("The server returned {status}.");
    }

    // OpenAI-compatible servers report errors as `{"error": {"message": "..."}}`.
    // Prefer that message over the raw body, which is often a wall of JSON.
    if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
        if let Some(message) = parsed
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
        {
            return format!("The server returned {status}: {message}");
        }
        if let Some(message) = parsed.get("message").and_then(Value::as_str) {
            return format!("The server returned {status}: {message}");
        }
    }

    format!("The server returned {status}: {trimmed}")
}

#[derive(Debug, Default, Deserialize, Clone)]
struct OpenAiFunctionCall {
    #[serde(default)]
    name: String,
    #[serde(default)]
    arguments: Option<Value>,
}

#[derive(Debug, Default, Deserialize, Clone)]
struct OpenAiToolCallDelta {
    #[serde(default)]
    id: Option<String>,
    /// The call type, always `function` in practice.
    ///
    /// It is read only so the field is not dead: the shape of the payload is
    /// documented by having it present.
    #[serde(default)]
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    index: Option<usize>,
    #[serde(default)]
    function: Option<OpenAiFunctionCall>,
}

#[derive(Debug, Default, Deserialize, Clone)]
struct OpenAiDelta {
    #[serde(default)]
    content: Option<String>,
    /// Reasoning content, as exposed by the servers that support it.
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(default)]
    reasoning: Option<String>,
    #[serde(default)]
    tool_calls: Vec<OpenAiToolCallDelta>,
}

/// One choice in a streamed chunk.
///
/// The OpenAI wire format nests the delta under `choices[0]`, and a stream can
/// carry more than one choice, but ORBIT asks for one — so only the first is
/// read.
#[derive(Debug, Default, Deserialize)]
struct OpenAiChoice {
    #[serde(default)]
    delta: Option<OpenAiDelta>,
}

#[derive(Debug, Default, Deserialize)]
struct OpenAiStreamChunk {
    #[serde(default)]
    choices: Vec<OpenAiChoice>,
    #[serde(default)]
    error: Option<Value>,
}

impl OpenAiStreamChunk {
    /// The delta of the first choice.
    ///
    /// A chunk with no choices carries nothing to act on, so it is skipped.
    fn delta(&self) -> Option<&OpenAiDelta> {
        self.choices
            .first()
            .and_then(|choice| choice.delta.as_ref())
    }
}

/// The tool calls accumulated so far in a stream.
#[derive(Debug, Default)]
struct ToolCallAccumulator {
    /// The id of each call, by its index in the stream.
    ids: HashMap<usize, String>,
    /// The function name of each call, by index.
    names: HashMap<usize, String>,
    /// The argument fragments of each call, by index.
    arguments: HashMap<usize, String>,
    /// The index of each call, in the order it first appeared.
    order: Vec<usize>,
}

impl ToolCallAccumulator {
    /// Record one delta.
    fn push(&mut self, delta: OpenAiToolCallDelta) {
        let index = delta.index.unwrap_or(0);

        if !self.order.contains(&index) {
            self.order.push(index);
        }

        // The call type is always `function` for the tools ORBIT exposes, so
        // it is only read to keep the field from being dead.
        let _kind = delta.kind.as_deref();

        if let Some(id) = delta.id
            && !id.trim().is_empty()
        {
            self.ids.insert(index, id);
        }

        if let Some(function) = delta.function {
            if !function.name.trim().is_empty() {
                self.names.insert(index, function.name);
            }
            if let Some(arguments) = function.arguments {
                let fragment = match arguments {
                    Value::String(text) => text,
                    other => other.to_string(),
                };
                self.arguments.entry(index).or_default().push_str(&fragment);
            }
        }
    }

    /// The finished calls, in the order they appeared.
    fn into_calls(self) -> Vec<ToolCall> {
        self.order
            .into_iter()
            .filter_map(|index| {
                let name = self.names.get(&index)?.trim().to_string();
                if name.is_empty() {
                    return None;
                }
                let raw = self.arguments.get(&index).cloned().unwrap_or_default();
                Some(ToolCall {
                    id: self.ids.get(&index).cloned(),
                    name,
                    arguments: super::ollama::normalize_arguments(Value::String(raw)),
                })
            })
            .collect()
    }
}

impl Provider for OpenAiProvider {
    fn capabilities<'a>(&'a self, model: &'a str) -> BoxFuture<'a, ModelCapabilities> {
        Box::pin(async move {
            if let Ok(cache) = self.capabilities_cache.lock()
                && let Some(capabilities) = cache.get(model)
            {
                return *capabilities;
            }

            // An OpenAI-compatible server has no capability endpoint, so this is
            // assumed rather than probed: the model is given the tools, and if it
            // does not support them the agent's own dispatch gate still applies.
            let lower = model.to_lowercase();
            let bare = lower.rsplit('/').next().unwrap_or(&lower);
            let is_o_series =
                bare.starts_with('o') && bare.as_bytes().get(1).is_some_and(|b| b.is_ascii_digit());
            let heuristic_vision = is_o_series
                || [
                    "gpt-4o",
                    "gpt-4.",
                    "gpt-5",
                    "gpt-6",
                    "gpt-7",
                    "gpt-8",
                    "claude-3",
                    "claude-4",
                    "claude-5",
                    "claude-6",
                    "claude-sonnet",
                    "claude-opus",
                    "claude-haiku",
                    "gemini",
                    "deepseek-v4",
                    "deepseek-v5",
                    "deepseek-4",
                    "llama-4",
                    "llama-5",
                    "kimi",
                    "glm-4v",
                    "glm-4.5v",
                    "glm-4.6v",
                    "glm-5v",
                    "internvl",
                    "molmo",
                    "vision",
                    "-vl",
                    "vl-",
                    "llava",
                    "pixtral",
                    "gemma-3",
                    "gemma3",
                    "gemma-4",
                    "grok-2",
                    "grok-3",
                    "grok-4",
                    "grok-5",
                    "minicpm-v",
                ]
                .iter()
                .any(|needle| lower.contains(needle));

            // Reasoning-capable models are recognised by family/generation or
            // live `/models` metadata. On local Colibri (`openai_server.py`),
            // `enable_thinking` is accepted on every family and controlled explicitly.
            let heuristic_thinking = self.is_local_colibri
                || is_o_series
                || [
                    "gpt-5",
                    "gpt-6",
                    "gpt-7",
                    "gpt-8",
                    "codex",
                    "claude-3-7",
                    "claude-3.7",
                    "claude-4",
                    "claude-5",
                    "claude-6",
                    "claude-opus",
                    "claude-sonnet-4",
                    "claude-sonnet-5",
                    "claude-sonnet-6",
                    "gemini-2.5",
                    "gemini-3",
                    "gemini-4",
                    "gemini-5",
                    "grok-3",
                    "grok-4",
                    "grok-5",
                    "deepseek-r",
                    "deepseek-v3.2",
                    "deepseek-v4",
                    "deepseek-v5",
                    "qwq",
                    "qwen3",
                    "qwen4",
                    "glm-4.7",
                    "glm-5",
                    "glm-6",
                    "kimi-k",
                    "magistral",
                    "phi-4-reasoning",
                    "reasoner",
                    "thinking",
                ]
                .iter()
                .any(|needle| lower.contains(needle));

            let (context_window, api_vision, api_thinking) = self.fetch_model_metadata(model).await;
            let supports_vision = api_vision.unwrap_or(heuristic_vision);
            let supports_thinking = api_thinking.unwrap_or(heuristic_thinking);

            let capabilities = ModelCapabilities {
                supports_thinking,
                supports_tools: true,
                supports_vision,
                context_window,
            };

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
            let mut payload = json!({
                "model": request.model,
                // The conversation is rendered into this API's own shape: the tool
                // arguments go out as JSON text, an assistant turn that asks for
                // tools has a null content, and a tool result is addressed by its
                // call id.
                "messages": super::to_openai_messages(&request.messages),
                "stream": true,
                "temperature": request.temperature,
            });
            if let Some(max_output_tokens) = request.max_output_tokens
                && let Some(object) = payload.as_object_mut()
            {
                object.insert("max_tokens".into(), json!(max_output_tokens));
            }

            let mut tools = request.tools;
            if self.is_local_colibri {
                compact_tool_descriptions(&mut tools);
            }
            if !tools.is_empty()
                && let Some(object) = payload.as_object_mut()
            {
                object.insert("tools".into(), Value::Array(tools));
            }

            apply_thinking_fields(&mut payload, request.think, self.is_local_colibri);

            let mut response = self
                .request(reqwest::Method::POST, "/chat/completions")
                .header(reqwest::header::ACCEPT, "text/event-stream")
                .header(reqwest::header::CACHE_CONTROL, "no-cache")
                .json(&payload)
                .send()
                .await
                .map_err(|error| {
                    format!(
                        "Could not reach {url}: {detail}",
                        url = self.base_url,
                        detail = format_error_chain(&error)
                    )
                })?;

            let status = response.status();
            if !status.is_success() {
                let body = response.text().await.unwrap_or_default();
                return Err(describe_http_error(status, &body));
            }

            let mut pending = String::new();
            let mut tool_calls = ToolCallAccumulator::default();
            let mut done = false;

            while !done {
                let Some(bytes) = response.chunk().await.map_err(|error| {
                    format!(
                        "Could not read the streaming response: {}",
                        format_error_chain(&error)
                    )
                })?
                else {
                    break;
                };

                pending.push_str(&String::from_utf8_lossy(&bytes));

                // Process complete lines as they arrive (handles both `\n` and `\r\n`).
                while let Some(newline) = pending.find('\n') {
                    let line: String = pending.drain(..=newline).collect();
                    let trimmed = line.trim();
                    let Some(payload) = trimmed.strip_prefix("data:") else {
                        continue;
                    };
                    let payload = payload.trim();
                    if payload.is_empty() {
                        continue;
                    }
                    if payload == "[DONE]" {
                        done = true;
                        break;
                    }

                    let Ok(parsed) = serde_json::from_str::<OpenAiStreamChunk>(payload) else {
                        continue;
                    };

                    if let Some(error) = parsed.error {
                        return Err(format!("The server reported an error: {error}"));
                    }

                    let Some(delta) = parsed.delta() else {
                        continue;
                    };

                    if let Some(thinking) = delta
                        .reasoning_content
                        .as_ref()
                        .or(delta.reasoning.as_ref())
                        && !thinking.is_empty()
                    {
                        on_chunk.push(StreamChunk::Thinking(thinking.clone()));
                    }

                    if let Some(content) = delta.content.as_ref()
                        && !content.is_empty()
                    {
                        on_chunk.push(StreamChunk::Content(content.clone()));
                    }

                    for call in &delta.tool_calls {
                        tool_calls.push(call.clone());
                    }
                }
            }

            // The tool calls are only complete once the stream ends, so they are
            // emitted here rather than as they arrive.
            for call in tool_calls.into_calls() {
                on_chunk.push(StreamChunk::ToolCall(call));
            }

            Ok(())
        })
    }
}

fn apply_thinking_fields(
    payload: &mut Value,
    think: Option<ReasoningEffort>,
    is_local_colibri: bool,
) {
    let Some(object) = payload.as_object_mut() else {
        return;
    };

    if is_local_colibri {
        // Colibri's `openai_server.py` and Jinja templates (`qwen3_coder`, `glm53`,
        // `kimi`) default `enable_thinking = True` when omitted, burning thousands
        // of `<think>` tokens on simple questions. Always send an explicit flag.
        match think {
            Some(effort) if effort.is_enabled() => {
                object.insert("enable_thinking".into(), Value::Bool(true));
                object.insert(
                    "chat_template_kwargs".into(),
                    json!({ "enable_thinking": true }),
                );
                object.insert(
                    "reasoning_effort".into(),
                    Value::String(effort.as_str().to_string()),
                );
            }
            _ => {
                object.insert("enable_thinking".into(), Value::Bool(false));
                object.insert(
                    "chat_template_kwargs".into(),
                    json!({ "enable_thinking": false }),
                );
            }
        }
        return;
    }

    // Standard OpenAI-compatible servers reject unknown `enable_thinking`, so
    // only send `reasoning_effort` when reasoning was explicitly enabled.
    if let Some(effort) = think
        && effort.is_enabled()
    {
        object.insert(
            "reasoning_effort".into(),
            Value::String(effort.as_str().to_string()),
        );
    }
}

fn compact_tool_descriptions(tools: &mut [Value]) {
    for tool in tools {
        let Some(description) = tool
            .pointer_mut("/function/description")
            .and_then(|value| value.as_str())
            .map(str::to_string)
        else {
            continue;
        };

        let boundary = description.char_indices().find_map(|(index, ch)| {
            if ch != '.' {
                return None;
            }
            let rest = &description[index + 1..];
            let next = rest.trim_start().chars().next()?;
            next.is_ascii_uppercase().then_some(index + 1)
        });
        if let Some(end) = boundary {
            tool["function"]["description"] =
                Value::String(description[..end].trim_end().to_string());
        }
    }
}

/// Format a `reqwest` (or any) error together with its underlying cause chain,
/// since `reqwest::Error`'s `Display` output omits the inner hyper/IO reason
/// (e.g. `error decoding response body` without `unexpected EOF`).
fn format_error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut out = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        out.push_str(": ");
        out.push_str(&cause.to_string());
        source = cause.source();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_a_base_url() {
        assert_eq!(
            normalize_base_url("https://api.openai.com/v1/"),
            "https://api.openai.com/v1"
        );
        assert_eq!(
            normalize_base_url("  https://api.openai.com/v1//  "),
            "https://api.openai.com/v1"
        );
    }

    #[test]
    fn an_empty_base_url_falls_back_to_the_default() {
        assert_eq!(normalize_base_url("   "), DEFAULT_BASE_URL);
    }

    #[test]
    fn reads_the_delta_from_the_first_choice() {
        // The OpenAI wire format nests the delta under `choices`, and getting
        // this wrong silently drops every chunk of a stream.
        let chunk: OpenAiStreamChunk =
            serde_json::from_str(r#"{"choices":[{"delta":{"content":"Hello"}}]}"#).expect("chunk");

        let delta = chunk.delta().expect("delta");
        assert_eq!(delta.content.as_deref(), Some("Hello"));
    }

    #[test]
    fn a_chunk_without_choices_carries_no_delta() {
        let chunk: OpenAiStreamChunk = serde_json::from_str(r#"{"choices":[]}"#).expect("chunk");
        assert!(chunk.delta().is_none());
    }

    #[test]
    fn parses_model_ids_from_a_models_response() {
        let payload = json!({
            "data": [
                { "id": "gpt-4o" },
                { "id": "gpt-4o-mini" },
                { "id": "gpt-4o" },
                { "object": "model" },
            ]
        });
        assert_eq!(
            parse_model_ids(&payload),
            vec!["gpt-4o".to_string(), "gpt-4o-mini".to_string()]
        );
    }

    #[test]
    fn a_response_without_data_yields_no_models() {
        assert!(parse_model_ids(&json!({ "object": "list" })).is_empty());
    }

    #[test]
    fn colibri_thinking_flag_is_explicit_but_external_payloads_stay_compatible() {
        let mut local_payload = json!({});
        apply_thinking_fields(&mut local_payload, Some(ReasoningEffort::Off), true);
        assert_eq!(local_payload["enable_thinking"], false);
        assert_eq!(
            local_payload["chat_template_kwargs"]["enable_thinking"],
            false
        );

        let mut external_payload = json!({});
        apply_thinking_fields(&mut external_payload, Some(ReasoningEffort::Off), false);
        assert!(external_payload.get("enable_thinking").is_none());
        assert!(external_payload.get("reasoning_effort").is_none());
    }

    #[test]
    fn compacts_multisentence_tool_descriptions_without_touching_parameters() {
        let mut tools = vec![json!({
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Read a file from the workspace. Use offset and limit to page through large files.",
                "parameters": {
                    "properties": {
                        "path": { "description": "Path relative to the workspace root." }
                    }
                }
            }
        })];

        compact_tool_descriptions(&mut tools);

        assert_eq!(
            tools[0]["function"]["description"],
            "Read a file from the workspace."
        );
        assert_eq!(
            tools[0]["function"]["parameters"]["properties"]["path"]["description"],
            "Path relative to the workspace root."
        );
    }

    #[test]
    fn accumulates_a_tool_call_from_its_deltas() {
        let mut accumulator = ToolCallAccumulator::default();

        accumulator.push(OpenAiToolCallDelta {
            id: Some("call_1".into()),
            index: Some(0),
            function: Some(OpenAiFunctionCall {
                name: "read_file".into(),
                arguments: None,
            }),
            ..Default::default()
        });

        accumulator.push(OpenAiToolCallDelta {
            id: None,
            index: Some(0),
            function: Some(OpenAiFunctionCall {
                name: String::new(),
                arguments: Some(Value::String("{\"path\"".into())),
            }),
            ..Default::default()
        });

        accumulator.push(OpenAiToolCallDelta {
            id: None,
            index: Some(0),
            function: Some(OpenAiFunctionCall {
                name: String::new(),
                arguments: Some(Value::String(":\"a.txt\"}".into())),
            }),
            ..Default::default()
        });

        let calls = accumulator.into_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[0].id.as_deref(), Some("call_1"));
        assert_eq!(calls[0].arguments["path"], json!("a.txt"));
    }

    #[test]
    fn keeps_several_tool_calls_apart() {
        let mut accumulator = ToolCallAccumulator::default();

        accumulator.push(OpenAiToolCallDelta {
            index: Some(0),
            function: Some(OpenAiFunctionCall {
                name: "first".into(),
                arguments: Some(Value::String("{}".into())),
            }),
            ..Default::default()
        });

        accumulator.push(OpenAiToolCallDelta {
            index: Some(1),
            function: Some(OpenAiFunctionCall {
                name: "second".into(),
                arguments: Some(Value::String("{}".into())),
            }),
            ..Default::default()
        });

        let calls = accumulator.into_calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "first");
        assert_eq!(calls[1].name, "second");
    }

    #[test]
    fn a_tool_call_without_a_name_is_dropped() {
        let mut accumulator = ToolCallAccumulator::default();
        accumulator.push(OpenAiToolCallDelta {
            index: Some(0),
            function: Some(OpenAiFunctionCall {
                name: "   ".into(),
                arguments: Some(Value::String("{}".into())),
            }),
            ..Default::default()
        });
        assert!(accumulator.into_calls().is_empty());
    }

    #[test]
    fn prefers_the_error_message_from_a_json_body() {
        let body = r#"{"error":{"message":"Invalid API key"}}"#;
        let message = describe_http_error(reqwest::StatusCode::UNAUTHORIZED, body);
        assert!(message.contains("Invalid API key"), "{message}");
    }

    #[test]
    fn falls_back_to_the_raw_body() {
        let message = describe_http_error(reqwest::StatusCode::BAD_REQUEST, "something went wrong");
        assert!(message.contains("something went wrong"), "{message}");
    }
}
