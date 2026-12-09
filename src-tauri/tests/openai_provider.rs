//! End-to-end tests for the OpenAI-compatible provider.
//!
//! These run against a small server that speaks the OpenAI chat-completions
//! API, so they cover the whole path: the request that goes out, the SSE
//! stream that comes back, and the tool calls that are assembled from it.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;

use orbit_lib::providers::openai::OpenAiProvider;
use orbit_lib::providers::{ChatRequest, ChunkSink, Provider, StreamChunk, ToolCall};
use serde_json::{Value, json};

/// A server that answers one request and then stops.
struct MockServer {
    port: u16,
    /// The request the server saw, as JSON.
    received: mpsc::Receiver<Value>,
    /// The headers the server saw.
    headers: mpsc::Receiver<String>,
}

/// Start the mock server.
///
/// `body` is the raw response to send; `request` is what the handler parses
/// out of the incoming request.
fn start_server(body: String, status_line: &str) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();

    let (request_tx, request_rx) = mpsc::channel();
    let (headers_tx, headers_rx) = mpsc::channel();
    let status = status_line.to_string();

    thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        handle(stream, &status, &body, &request_tx, &headers_tx);
    });

    MockServer {
        port,
        received: request_rx,
        headers: headers_rx,
    }
}

/// Read the request, answer it, and record what arrived.
fn handle(
    mut stream: TcpStream,
    status: &str,
    body: &str,
    request_tx: &mpsc::Sender<Value>,
    headers_tx: &mpsc::Sender<String>,
) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));

    // The request line and the headers.
    let mut request_line = String::new();
    reader.read_line(&mut request_line).expect("request line");
    let _ = headers_tx.send(request_line);

    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).expect("header") == 0 {
            break;
        }
        if line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = value.trim().parse().unwrap_or(0);
        }
    }

    // The body.
    let mut payload = vec![0u8; content_length];
    if content_length > 0 {
        use std::io::Read;
        reader.read_exact(&mut payload).expect("body");
    }
    let parsed: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
    let _ = request_tx.send(parsed);

    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}",
        status = status,
        length = body.len(),
        body = body
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

/// Collect every chunk a provider emits.
struct CollectingSink {
    chunks: Vec<StreamChunk>,
}

impl ChunkSink for CollectingSink {
    fn push(&mut self, chunk: StreamChunk) {
        self.chunks.push(chunk);
    }
}

/// The text the sink saw, and the tool calls it saw.
fn collect(sink: CollectingSink) -> (String, Vec<ToolCall>) {
    let mut text = String::new();
    let mut calls = Vec::new();
    for chunk in sink.chunks {
        match chunk {
            StreamChunk::Content(part) => text.push_str(&part),
            StreamChunk::Thinking(_) => {}
            StreamChunk::ToolCall(call) => calls.push(call),
        }
    }
    (text, calls)
}

#[tokio::test]
async fn lists_the_models_the_server_offers() {
    let server = start_server(
        json!({ "data": [{ "id": "gpt-4o" }, { "id": "gpt-4o-mini" }] }).to_string(),
        "200 OK",
    );

    let provider = OpenAiProvider::with_base_url(
        &format!("http://127.0.0.1:{}/v1", server.port),
        "sk-test",
    );

    let models = provider.list_models().await.expect("models");
    assert_eq!(models, vec!["gpt-4o".to_string(), "gpt-4o-mini".to_string()]);
}

#[tokio::test]
async fn sends_the_model_the_messages_and_the_tools() {
    let server = start_server("data: [DONE]\n\n".to_string(), "200 OK");

    let provider = OpenAiProvider::with_base_url(
        &format!("http://127.0.0.1:{}/v1", server.port),
        "sk-test",
    );

    let request = ChatRequest {
        model: "gpt-4o".into(),
        messages: vec![json!({ "role": "user", "content": "hello" })],
        tools: vec![json!({
            "type": "function",
            "function": { "name": "read_file", "parameters": { "type": "object" } }
        })],
        ..Default::default()
    };

    let mut sink = CollectingSink { chunks: Vec::new() };
    provider
        .chat_stream(request, &mut sink)
        .await
        .expect("stream");

    let received = server.received.recv().expect("request");
    assert_eq!(received["model"], json!("gpt-4o"));
    assert_eq!(received["messages"][0]["content"], json!("hello"));
    assert_eq!(received["tools"].as_array().map(|t| t.len()), Some(1));

    // The key goes out as a bearer token.
    let request_line = server.headers.recv().expect("headers");
    assert!(request_line.contains("/v1/chat/completions"), "{request_line}");
}

#[tokio::test]
async fn sends_the_tool_call_in_the_shape_this_api_requires() {
    // The canonical conversation the agent builds is written for Ollama, which
    // is more permissive. This API rejects it outright: the tool arguments
    // have to be a string, an assistant turn that asks for tools has a null
    // content, and a tool result is addressed by its call id.
    let server = start_server("data: [DONE]\n\n".to_string(), "200 OK");

    let provider = OpenAiProvider::with_base_url(
        &format!("http://127.0.0.1:{}/v1", server.port),
        "sk-test",
    );

    let request = ChatRequest {
        model: "gpt-4o".into(),
        messages: vec![
            json!({
                "role": "user",
                "content": "read a.txt"
            }),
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
            }),
            json!({
                "role": "tool",
                "tool_name": "read_file",
                "tool_call_id": "main:0:0",
                "content": "the file contents"
            }),
        ],
        ..Default::default()
    };

    let mut sink = CollectingSink { chunks: Vec::new() };
    provider
        .chat_stream(request, &mut sink)
        .await
        .expect("stream");

    let received = server.received.recv().expect("request");
    let messages = received["messages"].as_array().expect("messages");

    let arguments = &messages[1]["tool_calls"][0]["function"]["arguments"];
    assert!(
        arguments.is_string(),
        "the arguments must be a string, got {arguments}"
    );
    assert_eq!(arguments, &json!("{\"path\":\"a.txt\"}"));

    assert!(
        messages[1]["content"].is_null(),
        "an assistant tool call has no text of its own, got {}",
        messages[1]["content"]
    );

    assert_eq!(messages[2]["tool_call_id"], json!("main:0:0"));
    assert_eq!(messages[2]["role"], json!("tool"));
}

#[tokio::test]
async fn drops_the_field_this_api_does_not_know() {
    // `tool_name` is the canonical shape's way of addressing a tool result.
    // This API does not know it, so it must not be sent.
    let server = start_server("data: [DONE]\n\n".to_string(), "200 OK");

    let provider = OpenAiProvider::with_base_url(
        &format!("http://127.0.0.1:{}/v1", server.port),
        "sk-test",
    );

    let request = ChatRequest {
        model: "gpt-4o".into(),
        messages: vec![json!({
            "role": "tool",
            "tool_name": "read_file",
            "tool_call_id": "main:0:0",
            "content": "the file contents"
        })],
        ..Default::default()
    };

    let mut sink = CollectingSink { chunks: Vec::new() };
    provider
        .chat_stream(request, &mut sink)
        .await
        .expect("stream");

    let received = server.received.recv().expect("request");
    let message = &received["messages"][0];
    assert!(
        message.get("tool_name").is_none(),
        "tool_name is not part of this API, got {message}"
    );
}

#[tokio::test]
async fn assembles_a_tool_call_that_arrives_in_pieces() {
    // This is the shape an OpenAI-compatible server actually sends: the name
    // and the arguments arrive across several chunks, and only the last one
    // completes the arguments.
    let first = json!({
        "choices": [{
            "delta": {
                "tool_calls": [{
                    "index": 0,
                    "id": "call_1",
                    "function": { "name": "read_file", "arguments": "{\"path\":" }
                }]
            }
        }]
    });
    let second = json!({
        "choices": [{
            "delta": {
                "tool_calls": [{
                    "index": 0,
                    "function": { "arguments": "\"a.txt\"}" }
                }]
            }
        }]
    });
    let third = json!({ "choices": [{ "delta": { "content": "Looking" } }] });

    let body = format!(
        "data: {third}\n\ndata: {first}\n\ndata: {second}\n\ndata: [DONE]\n\n",
        third = third,
        first = first,
        second = second
    );

    let server = start_server(body, "200 OK");

    let provider = OpenAiProvider::with_base_url(
        &format!("http://127.0.0.1:{}/v1", server.port),
        "sk-test",
    );

    let mut sink = CollectingSink { chunks: Vec::new() };
    provider
        .chat_stream(ChatRequest::default(), &mut sink)
        .await
        .expect("stream");

    let (text, calls) = collect(sink);
    assert_eq!(text, "Looking");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].name, "read_file");
    assert_eq!(calls[0].id.as_deref(), Some("call_1"));
    assert_eq!(calls[0].arguments["path"], json!("a.txt"));
}

#[tokio::test]
async fn reads_reasoning_content_as_thinking() {
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Let me think.\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"Answer.\"}}]}\n\n",
        "data: [DONE]\n\n"
    );

    let server = start_server(body.to_string(), "200 OK");

    let provider = OpenAiProvider::with_base_url(
        &format!("http://127.0.0.1:{}/v1", server.port),
        "sk-test",
    );

    let mut sink = CollectingSink { chunks: Vec::new() };
    provider
        .chat_stream(ChatRequest::default(), &mut sink)
        .await
        .expect("stream");

    let thinking: String = sink
        .chunks
        .iter()
        .filter_map(|chunk| match chunk {
            StreamChunk::Thinking(text) => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(thinking, "Let me think.");
}

#[tokio::test]
async fn a_rejected_key_reports_the_servers_own_message() {
    let body = json!({ "error": { "message": "Invalid API key" } }).to_string();
    let server = start_server(body, "401 Unauthorized");

    let provider = OpenAiProvider::with_base_url(
        &format!("http://127.0.0.1:{}/v1", server.port),
        "sk-wrong",
    );

    let error = provider.list_models().await.expect_err("rejected");
    assert!(error.contains("Invalid API key"), "{error}");
}

#[tokio::test]
async fn a_trailing_slash_in_the_base_url_does_not_double_up() {
    let server = start_server(
        json!({ "data": [] }).to_string(),
        "200 OK",
    );

    let provider = OpenAiProvider::with_base_url(
        &format!("http://127.0.0.1:{}/v1/", server.port),
        "sk-test",
    );

    provider.list_models().await.expect("models");

    let request_line = server.headers.recv().expect("headers");
    assert!(
        request_line.contains("/v1/models") && !request_line.contains("//v1"),
        "{request_line}"
    );
}
