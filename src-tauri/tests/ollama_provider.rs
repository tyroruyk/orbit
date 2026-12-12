//! End-to-end tests for the Ollama provider.
//!
//! These run against a small server that speaks Ollama's NDJSON chat API, so
//! they cover the request that goes out — including the `think` field, whose
//! spelling Ollama is strict about.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;

use orbit_lib::providers::ollama::OllamaProvider;
use orbit_lib::providers::{ChatRequest, ChunkSink, Provider, ReasoningEffort, StreamChunk};
use serde_json::{Value, json};

/// A server that answers one request and then stops.
struct MockServer {
    port: u16,
    /// The request the server saw, as JSON.
    received: mpsc::Receiver<Value>,
}

/// Start the mock server, answering with the given NDJSON body.
fn start_server(body: String) -> MockServer {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();

    let (request_tx, request_rx) = mpsc::channel();

    thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        handle(stream, &body, &request_tx);
    });

    MockServer {
        port,
        received: request_rx,
    }
}

/// Read the request, answer it, and record what arrived.
fn handle(mut stream: TcpStream, body: &str, request_tx: &mpsc::Sender<Value>) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));

    let mut request_line = String::new();
    reader.read_line(&mut request_line).expect("request line");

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

    let mut payload = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut payload).expect("body");
    }
    let parsed: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
    let _ = request_tx.send(parsed);

    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}",
        length = body.len()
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

/// A single NDJSON line the server answers with.
fn ndjson_line() -> String {
    let chunk = json!({
        "model": "qwen3:8b",
        "message": { "role": "assistant", "content": "Hello" },
        "done": true
    });
    format!("{chunk}\n")
}

/// Send one request with the given thinking effort and return the JSON the
/// server saw.
async fn request_with_think(think: Option<ReasoningEffort>) -> Value {
    let server = start_server(ndjson_line());
    let provider = OllamaProvider::with_base_url(&format!("http://127.0.0.1:{}", server.port));

    let request = ChatRequest {
        model: "qwen3:8b".into(),
        messages: vec![json!({ "role": "user", "content": "hello" })],
        think,
        ..Default::default()
    };

    let mut sink = CollectingSink { chunks: Vec::new() };
    provider
        .chat_stream(request, &mut sink)
        .await
        .expect("stream");

    server.received.recv().expect("request")
}

#[tokio::test]
async fn sends_the_thinking_level_ollama_understands() {
    // Ollama's `think` field accepts only "high", "medium", "low", "max",
    // true, and false. The OpenAI-compatible spelling "none" is rejected with
    // a 400, so each level needs its own Ollama spelling.
    let received = request_with_think(Some(ReasoningEffort::High)).await;
    assert_eq!(received["think"], json!("high"));

    let received = request_with_think(Some(ReasoningEffort::Medium)).await;
    assert_eq!(received["think"], json!("medium"));

    let received = request_with_think(Some(ReasoningEffort::Low)).await;
    assert_eq!(received["think"], json!("low"));
}

#[tokio::test]
async fn turns_thinking_off_with_the_boolean_not_the_word_none() {
    // "none" is the OpenAI-compatible spelling. Ollama rejects it, so off
    // travels as the boolean `false`.
    let received = request_with_think(Some(ReasoningEffort::Off)).await;
    assert_eq!(received["think"], json!(false));
    assert!(
        received["think"] != json!("none"),
        "Ollama rejects think = \"none\""
    );
}

#[tokio::test]
async fn sends_no_think_field_when_thinking_was_not_decided() {
    // A model without the thinking capability is sent no `think` field at all,
    // rather than an explicit `false`.
    let received = request_with_think(None).await;
    assert!(
        received.get("think").is_none(),
        "expected no think field, got {received}"
    );
}

#[tokio::test]
async fn every_effort_produces_a_value_ollama_accepts() {
    // The exhaustive guard: whatever ORBIT can decide, the value that reaches
    // Ollama is one the server will not reject.
    for effort in [
        ReasoningEffort::Off,
        ReasoningEffort::Low,
        ReasoningEffort::Medium,
        ReasoningEffort::High,
    ] {
        let received = request_with_think(Some(effort)).await;
        let think = &received["think"];
        let acceptable = match think {
            Value::Bool(_) => true,
            Value::String(text) => {
                matches!(text.as_str(), "high" | "medium" | "low" | "max")
            }
            _ => false,
        };
        assert!(
            acceptable,
            "Ollama would reject think = {think} for {effort:?}"
        );
    }
}
