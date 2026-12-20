//! Folder-backed Hybrid RAG retrieval and chat utility tools for Chat mode.
//!
//! When Chat mode is pointed at a local folder, ORBIT:
//! 1. Ensures the folder's FTS5 file index (`workspace_files`) is populated.
//! 2. Incrementally splits readable files into heading-aware overlapping chunks
//!    indexed in SQLite FTS5 (`chat_file_chunks` / `chat_file_chunks_fts`).
//! 3. Auto-detects an installed Ollama embedding model (e.g. `nomic-embed-text`,
//!    `qwen3-embedding`, `bge-m3`, `mxbai-embed-large`) and caches L2-normalized
//!    chunk embeddings in `chat_chunk_embeddings`.
//! 4. Retrieves grounded context using:
//!    - `full-context` mode for small folders (<= 8 files and <= 16k chars),
//!    - `overview` mode for folder summary requests, or
//!    - `hybrid` Reciprocal Rank Fusion (FTS5 BM25 + vector cosine similarity)
//!      with adjacent-chunk merging (gracefully falling back to `lexical` FTS5
//!      when no embedding model is available).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use crate::search;

const OLLAMA_BASE_URL: &str = "http://127.0.0.1:11434";
const CHUNK_TARGET_CHARS: usize = 600;
const CHUNK_MAX_CHARS: usize = 850;
const CHUNK_OVERLAP_CHARS: usize = 100;
const RRF_K: f64 = 60.0;
const SMALL_FOLDER_MAX_FILES: usize = 8;
const SMALL_FOLDER_MAX_CHARS: usize = 16_000;
const EMBED_BATCH_SIZE: usize = 32;
const MAX_RETRIEVED_SOURCES: usize = 8;
const MAX_OVERVIEW_SOURCES: usize = 10;
const MAX_CONTEXT_CHARS: usize = 14_000;
const MAX_MANIFEST_ENTRIES: usize = 60;
const MAX_INLINE_MANIFEST_HINT: usize = 20;
const MAX_EXCERPT_CHARS: usize = 1_200;
const MIN_HYBRID_SEMANTIC_SIM: f64 = 0.38;
const MIN_PURE_SEMANTIC_SIM: f64 = 0.55;

/// A single retrieved file excerpt cited in a Chat mode answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSource {
    pub path: String,
    pub name: String,
    pub excerpt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub heading: String,
    pub match_type: String,
}

/// The result of retrieving folder context for a Chat mode turn.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRetrievalResult {
    pub sources: Vec<ChatSource>,
    pub manifest: Vec<String>,
    pub total_files: usize,
    pub overview_requested: bool,
    pub retrieval_mode: String,
    pub embedding_model: Option<String>,
    pub retrieval_ms: u64,
}

#[derive(Debug, Clone)]
pub struct DocumentChunk {
    pub chunk_index: usize,
    pub heading: String,
    pub content: String,
}

struct WorkspaceFileRow {
    path: String,
    name: String,
    content: String,
}

#[derive(Clone)]
struct ChunkCandidate {
    file_name: String,
    file_path: String,
    chunk_index: usize,
    heading: String,
    content: String,
    rrf_score: f64,
    has_lexical: bool,
    has_semantic: bool,
}

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    #[serde(default)]
    models: Vec<OllamaTagModel>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagModel {
    name: String,
}

#[derive(Debug, Deserialize)]
struct OllamaEmbedResponse {
    #[serde(default)]
    embeddings: Vec<Vec<f32>>,
}

/// Ensure the hybrid RAG chunk and embedding tables exist. Idempotent.
pub async fn ensure_chat_rag_schema(pool: &SqlitePool) -> Result<(), String> {
    let statements = [
        "CREATE TABLE IF NOT EXISTS chat_file_chunks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            workspace TEXT NOT NULL,
            file_path TEXT NOT NULL,
            chunk_index INTEGER NOT NULL,
            heading TEXT NOT NULL DEFAULT '',
            content TEXT NOT NULL,
            char_count INTEGER NOT NULL DEFAULT 0,
            UNIQUE(workspace, file_path, chunk_index)
        )",
        "CREATE INDEX IF NOT EXISTS idx_chat_file_chunks_ws_path
            ON chat_file_chunks (workspace, file_path)",
        "CREATE VIRTUAL TABLE IF NOT EXISTS chat_file_chunks_fts USING fts5(
            file_path,
            heading,
            content,
            content='chat_file_chunks',
            content_rowid='id',
            tokenize=\"unicode61 remove_diacritics 2\"
        )",
        "CREATE TABLE IF NOT EXISTS chat_file_chunk_state (
            workspace TEXT NOT NULL,
            file_path TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            PRIMARY KEY (workspace, file_path)
        )",
        "CREATE TABLE IF NOT EXISTS chat_chunk_embeddings (
            chunk_id INTEGER NOT NULL,
            model TEXT NOT NULL,
            dims INTEGER NOT NULL,
            vector BLOB NOT NULL,
            PRIMARY KEY (chunk_id, model)
        )",
        "CREATE INDEX IF NOT EXISTS idx_chat_chunk_embeddings_model
            ON chat_chunk_embeddings (model)",
    ];

    for sql in statements {
        sqlx::query(sql)
            .execute(pool)
            .await
            .map_err(|error| format!("Could not prepare chat RAG schema: {error}"))?;
    }

    Ok(())
}

/// Level 0 Table of Contents for a document (or all indexed documents in a workspace).
///
/// Designed for 3B-4B models: returns a compact structural map (sections + chunk
/// ranges + total chunk count) so small models can navigate arbitrarily large
/// documents without loading them into context.
pub async fn doc_toc(
    pool: &SqlitePool,
    workspace: &str,
    file_path: Option<&str>,
) -> Result<String, String> {
    ensure_chat_rag_schema(pool).await?;

    let target = file_path.map(str::trim).filter(|s| !s.is_empty());
    let rows = if let Some(path) = target {
        sqlx::query(
            "SELECT file_path, heading, MIN(chunk_index) AS start_chunk, MAX(chunk_index) AS end_chunk, COUNT(*) AS chunks
             FROM chat_file_chunks
             WHERE workspace = $1 AND (file_path = $2 OR file_path LIKE '%' || $2)
             GROUP BY file_path, heading
             ORDER BY file_path ASC, start_chunk ASC
             LIMIT 120",
        )
        .bind(workspace)
        .bind(path)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("doc_toc query failed: {e}"))?
    } else {
        sqlx::query(
            "SELECT file_path, '' AS heading, MIN(chunk_index) AS start_chunk, MAX(chunk_index) AS end_chunk, COUNT(*) AS chunks
             FROM chat_file_chunks
             WHERE workspace = $1
             GROUP BY file_path
             ORDER BY file_path ASC
             LIMIT 120",
        )
        .bind(workspace)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("doc_toc query failed: {e}"))?
    };

    if rows.is_empty() {
        return Ok(
            "No indexed document sections found. Ensure the folder is indexed first.".to_string(),
        );
    }

    let mut lines = Vec::with_capacity(rows.len() + 2);
    lines.push(
        "Document Table of Contents (use doc_read_range with start_chunk..end_chunk to inspect):"
            .to_string(),
    );
    for row in rows {
        let fp: String = row.get("file_path");
        let heading: String = row.get("heading");
        let start: i64 = row.get("start_chunk");
        let end: i64 = row.get("end_chunk");
        let count: i64 = row.get("chunks");
        if heading.is_empty() {
            lines.push(format!("- {fp} [chunks {start}..{end}, {count} total]"));
        } else {
            lines.push(format!("- {fp} | {heading} [chunks {start}..{end}]"));
        }
    }
    Ok(lines.join("\n"))
}

/// Pinpoint lexical search within a single document (or workspace) returning
/// compact, provenance-labeled snippets optimized for 3B-4B models.
pub async fn doc_search(
    pool: &SqlitePool,
    workspace: &str,
    file_path: Option<&str>,
    query: &str,
    limit: usize,
) -> Result<String, String> {
    ensure_chat_rag_schema(pool).await?;
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("Missing 'query' for doc_search.".to_string());
    }

    let fts_terms: Vec<String> = trimmed
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '_'))
        .filter(|w| w.len() >= 2)
        .map(|w| format!("\"{w}\""))
        .collect();
    if fts_terms.is_empty() {
        return Ok("No searchable terms in query.".to_string());
    }
    let fts_query = fts_terms.join(" OR ");
    let cap = limit.clamp(1, 10) as i64;
    let target = file_path.map(str::trim).filter(|s| !s.is_empty());

    let rows = if let Some(path) = target {
        sqlx::query(
            "SELECT c.file_path, c.chunk_index, c.heading, c.content
             FROM chat_file_chunks_fts f
             JOIN chat_file_chunks c ON c.id = f.rowid
             WHERE f.chat_file_chunks_fts MATCH $1
               AND c.workspace = $2
               AND (c.file_path = $3 OR c.file_path LIKE '%' || $3)
             ORDER BY bm25(chat_file_chunks_fts) ASC
             LIMIT $4",
        )
        .bind(&fts_query)
        .bind(workspace)
        .bind(path)
        .bind(cap)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("doc_search failed: {e}"))?
    } else {
        sqlx::query(
            "SELECT c.file_path, c.chunk_index, c.heading, c.content
             FROM chat_file_chunks_fts f
             JOIN chat_file_chunks c ON c.id = f.rowid
             WHERE f.chat_file_chunks_fts MATCH $1
               AND c.workspace = $2
             ORDER BY bm25(chat_file_chunks_fts) ASC
             LIMIT $3",
        )
        .bind(&fts_query)
        .bind(workspace)
        .bind(cap)
        .fetch_all(pool)
        .await
        .map_err(|e| format!("doc_search failed: {e}"))?
    };

    if rows.is_empty() {
        return Ok(format!("No matches found for \"{trimmed}\"."));
    }

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let fp: String = row.get("file_path");
        let idx: i64 = row.get("chunk_index");
        let heading: String = row.get("heading");
        let content: String = row.get("content");
        let snippet: String = content.chars().take(420).collect();
        let header = if heading.is_empty() {
            format!("[File: {fp} | Chunk {idx}]")
        } else {
            format!("[File: {fp} | Section: {heading} | Chunk {idx}]")
        };
        out.push(format!("{header}\n{snippet}"));
    }
    Ok(out.join("\n\n"))
}

/// Read an exact range of chunks from an indexed document (capped at 6 chunks
/// per call so even 3B/4B models never overflow their context window).
pub async fn doc_read_range(
    pool: &SqlitePool,
    workspace: &str,
    file_path: &str,
    start_chunk: i64,
    end_chunk: i64,
) -> Result<String, String> {
    ensure_chat_rag_schema(pool).await?;
    let path = file_path.trim();
    if path.is_empty() {
        return Err("Missing 'file_path' for doc_read_range.".to_string());
    }
    let start = start_chunk.max(0);
    let end = end_chunk.max(start).min(start + 5); // max 6 chunks (~3.6k chars)

    let rows = sqlx::query(
        "SELECT file_path, chunk_index, heading, content
         FROM chat_file_chunks
         WHERE workspace = $1
           AND (file_path = $2 OR file_path LIKE '%' || $2)
           AND chunk_index BETWEEN $3 AND $4
         ORDER BY chunk_index ASC",
    )
    .bind(workspace)
    .bind(path)
    .bind(start)
    .bind(end)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("doc_read_range failed: {e}"))?;

    if rows.is_empty() {
        return Ok(format!(
            "No chunks found for '{path}' in range {start}..{end}."
        ));
    }

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let fp: String = row.get("file_path");
        let idx: i64 = row.get("chunk_index");
        let heading: String = row.get("heading");
        let content: String = row.get("content");
        let header = if heading.is_empty() {
            format!("[File: {fp} | Chunk {idx}]")
        } else {
            format!("[File: {fp} | Section: {heading} | Chunk {idx}]")
        };
        out.push(format!("{header}\n{content}"));
    }
    Ok(out.join("\n\n"))
}

fn clean_excerpt(raw: &str, max_chars: usize) -> String {
    let cleaned = raw.replace(['«', '»'], "");
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn content_signature(content: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in content.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}:{}", content.len())
}

fn detect_heading_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.len() > 120 {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('#') {
        let heading = rest.trim_start_matches('#').trim();
        if !heading.is_empty() {
            return Some(heading.chars().take(100).collect());
        }
    }
    if (trimmed.starts_with("===") && trimmed.ends_with("==="))
        || (trimmed.starts_with("---") && trimmed.ends_with("---"))
    {
        let cleaned = trimmed.trim_matches(|ch| ch == '=' || ch == '-' || ch == ' ');
        if !cleaned.is_empty() {
            return Some(cleaned.chars().take(100).collect());
        }
    }
    None
}

fn split_oversized_block(block: &str, max_chars: usize) -> Vec<String> {
    if block.chars().count() <= max_chars {
        return vec![block.to_string()];
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    for word in block.split_whitespace() {
        if !current.is_empty() && current.chars().count() + word.chars().count() + 1 > max_chars {
            parts.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

fn trailing_overlap(text: &str, overlap_chars: usize) -> String {
    let total = text.chars().count();
    if total <= overlap_chars {
        return text.trim().to_string();
    }
    let tail: String = text.chars().skip(total - overlap_chars).collect();
    if let Some(idx) = tail.find(char::is_whitespace) {
        tail[idx..].trim().to_string()
    } else {
        tail.trim().to_string()
    }
}

/// Split document text into heading-aware, overlapping chunks.
pub fn chunk_document(text: &str) -> Vec<DocumentChunk> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut chunks = Vec::new();
    let mut current_heading = String::new();
    let mut buffer = String::new();

    let flush = |chunks: &mut Vec<DocumentChunk>, heading: &str, buffer: &mut String| {
        let content = buffer.trim().to_string();
        if content.is_empty() {
            buffer.clear();
            return;
        }
        let chunk_index = chunks.len();
        chunks.push(DocumentChunk {
            chunk_index,
            heading: heading.to_string(),
            content: content.clone(),
        });
        let overlap = trailing_overlap(&content, CHUNK_OVERLAP_CHARS);
        buffer.clear();
        if !overlap.is_empty() {
            buffer.push_str(&overlap);
        }
    };

    for raw_para in trimmed.split("\n\n") {
        let para = raw_para.trim();
        if para.is_empty() {
            continue;
        }
        let first_line = para.lines().next().unwrap_or("");
        if let Some(heading) = detect_heading_line(first_line) {
            if buffer.chars().count() >= CHUNK_TARGET_CHARS / 2 {
                flush(&mut chunks, &current_heading, &mut buffer);
                buffer.clear();
            }
            current_heading = heading;
        }

        for piece in split_oversized_block(para, CHUNK_MAX_CHARS) {
            let candidate_len = buffer.chars().count() + piece.chars().count() + 2;
            if !buffer.is_empty() && candidate_len > CHUNK_TARGET_CHARS {
                flush(&mut chunks, &current_heading, &mut buffer);
            }
            if !buffer.is_empty() {
                buffer.push_str("\n\n");
            }
            buffer.push_str(&piece);
        }
    }

    let final_content = buffer.trim().to_string();
    if !final_content.is_empty() {
        let is_duplicate_overlap = chunks
            .last()
            .map(|prev| prev.content.ends_with(&final_content))
            .unwrap_or(false);
        if !is_duplicate_overlap {
            chunks.push(DocumentChunk {
                chunk_index: chunks.len(),
                heading: current_heading,
                content: final_content,
            });
        }
    }

    chunks
}

fn is_stopword(word: &str) -> bool {
    matches!(
        word,
        "a" | "an"
            | "and"
            | "are"
            | "as"
            | "at"
            | "be"
            | "by"
            | "can"
            | "could"
            | "did"
            | "do"
            | "does"
            | "for"
            | "from"
            | "how"
            | "i"
            | "in"
            | "is"
            | "it"
            | "me"
            | "my"
            | "of"
            | "on"
            | "or"
            | "please"
            | "show"
            | "tell"
            | "that"
            | "the"
            | "their"
            | "them"
            | "these"
            | "this"
            | "those"
            | "to"
            | "was"
            | "we"
            | "were"
            | "what"
            | "when"
            | "where"
            | "which"
            | "who"
            | "why"
            | "with"
            | "would"
            | "you"
            | "your"
    )
}

fn tokenize_search_words(text: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    for raw in text.split(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '-') {
        let cleaned = raw
            .trim_matches(|ch: char| ch == '_' || ch == '-')
            .to_lowercase();
        if cleaned.chars().count() < 2 || is_stopword(&cleaned) {
            continue;
        }
        if seen.insert(cleaned.clone()) {
            terms.push(cleaned);
        }
    }
    terms
}

fn is_followup_cue(word: &str) -> bool {
    matches!(
        word,
        "it" | "its"
            | "this"
            | "that"
            | "these"
            | "those"
            | "they"
            | "them"
            | "their"
            | "there"
            | "more"
            | "else"
            | "also"
            | "too"
            | "instead"
            | "about"
            | "elaborate"
            | "detail"
            | "details"
            | "example"
            | "examples"
            | "why"
            | "how"
            | "same"
            | "other"
            | "another"
            | "next"
            | "previous"
            | "above"
            | "earlier"
    )
}

fn is_followup_question(question: &str, question_terms: &[String]) -> bool {
    if question_terms.is_empty() {
        return true;
    }
    if question_terms.len() >= 3 {
        return false;
    }
    question
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .any(|w| is_followup_cue(&w.to_lowercase()))
}

fn extract_rag_terms(question: &str, prior_user_messages: &[String]) -> Vec<String> {
    let mut terms = tokenize_search_words(question);
    if is_followup_question(question, &terms) {
        let mut seen: HashSet<String> = terms.iter().cloned().collect();
        for msg in prior_user_messages.iter().rev().take(2) {
            for t in tokenize_search_words(msg) {
                if seen.insert(t.clone()) {
                    terms.push(t);
                    if terms.len() >= 10 {
                        return terms;
                    }
                }
            }
        }
    }
    terms.truncate(10);
    terms
}

fn is_chitchat_word(word: &str) -> bool {
    matches!(
        word,
        "hi" | "hello"
            | "hey"
            | "yo"
            | "good"
            | "morning"
            | "afternoon"
            | "evening"
            | "night"
            | "there"
            | "orbit"
            | "assistant"
            | "how"
            | "are"
            | "you"
            | "doing"
            | "today"
            | "whats"
            | "up"
            | "thanks"
            | "thank"
            | "thx"
            | "ty"
            | "much"
            | "so"
            | "very"
            | "for"
            | "that"
            | "it"
            | "this"
            | "the"
            | "your"
            | "help"
            | "helping"
            | "answer"
            | "ok"
            | "okay"
            | "k"
            | "kk"
            | "got"
            | "gotcha"
            | "understood"
            | "makes"
            | "sense"
            | "cool"
            | "great"
            | "awesome"
            | "nice"
            | "perfect"
            | "neat"
            | "sweet"
            | "alright"
            | "sure"
            | "yep"
            | "yeah"
            | "yes"
            | "no"
            | "nope"
            | "bye"
            | "goodbye"
            | "cya"
            | "see"
            | "ya"
            | "later"
            | "ping"
            | "pong"
            | "test"
            | "testing"
    )
}

/// Returns `true` for short casual greetings/acknowledgements like "hi",
/// "hello there", "thanks", or "ok got it" that do not need tool schemas.
pub fn is_pure_chitchat(question: &str) -> bool {
    let trimmed = question.trim();
    if trimmed.is_empty() || trimmed.contains('@') || trimmed.contains('/') {
        return false;
    }
    let words: Vec<String> = trimmed
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    !words.is_empty() && words.len() <= 6 && words.iter().all(|w| is_chitchat_word(w))
}

/// Returns `false` for casual greetings, acknowledgements, pure arithmetic, or
/// clock/date questions that clearly do not need folder indexing or RAG reads.
pub fn should_retrieve_folder_context(
    question: &str,
    overview_requested: bool,
    strict_folder: bool,
) -> bool {
    if strict_folder || overview_requested {
        return true;
    }
    let trimmed = question.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Explicit `@file` mentions always retrieve from the folder.
    if trimmed.contains('@') {
        return true;
    }

    let words: Vec<String> = trimmed
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    if words.is_empty() {
        return false;
    }
    if words.len() <= 6 && words.iter().all(|w| is_chitchat_word(w)) {
        return false;
    }

    let normalized_phrase = words.join(" ");
    if matches!(
        normalized_phrase.as_str(),
        "what time is it"
            | "current time"
            | "whats the time"
            | "what is the time"
            | "what date is it"
            | "what is todays date"
            | "whats todays date"
            | "what day is it"
            | "what day is today"
            | "todays date"
    ) {
        return false;
    }

    // Pure arithmetic expression (e.g. "25 * 48", "what is sqrt(144) + 10?").
    let lower = trimmed.to_lowercase();
    let mut math_candidate = lower.as_str();
    for prefix in [
        "calculate ",
        "compute ",
        "evaluate ",
        "what is ",
        "what's ",
        "whats ",
    ] {
        if let Some(rest) = math_candidate.strip_prefix(prefix) {
            math_candidate = rest;
            break;
        }
    }
    let math_candidate =
        math_candidate.trim_matches(|c: char| c.is_whitespace() || c == '?' || c == '=');
    let has_math_op = math_candidate
        .chars()
        .any(|c| matches!(c, '+' | '-' | '*' | '/' | '^'));
    if has_math_op && evaluate_math(math_candidate).is_ok() {
        return false;
    }

    true
}

fn build_strict_fts_query(terms: &[String]) -> Option<String> {
    if terms.is_empty() {
        return None;
    }
    let parts: Vec<String> = terms
        .iter()
        .take(6)
        .map(|t| format!("\"{}\"*", t.replace('"', "")))
        .collect();
    Some(parts.join(" AND "))
}

fn build_relaxed_fts_query(terms: &[String]) -> Option<String> {
    if terms.is_empty() {
        return None;
    }
    let parts: Vec<String> = terms
        .iter()
        .take(8)
        .map(|t| format!("\"{}\"*", t.replace('"', "")))
        .collect();
    Some(parts.join(" OR "))
}

fn normalize_l2(vec: &[f32]) -> Vec<f32> {
    let norm: f32 = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm <= f32::EPSILON {
        return vec.to_vec();
    }
    vec.iter().map(|v| v / norm).collect()
}

fn encode_f32_le(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for &v in vec {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

fn dot_product_le(query_norm: &[f32], blob: &[u8]) -> Option<f64> {
    if blob.len() != query_norm.len() * 4 {
        return None;
    }
    let mut sum = 0.0f64;
    for (q, chunk) in query_norm.iter().zip(blob.chunks_exact(4)) {
        let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        sum += f64::from(*q) * f64::from(v);
    }
    Some(sum)
}

fn merge_adjacent_content(left: &str, right: &str) -> String {
    let l = left.trim_end();
    let r = right.trim_start();
    if l.is_empty() {
        return r.to_string();
    }
    if r.is_empty() {
        return l.to_string();
    }
    // Trim duplicated overlap if the start of `right` appears near the end of `left`.
    let probe: String = r.chars().take(80).collect();
    if probe.len() >= 24 {
        if let Some(pos) = l.rfind(&probe) {
            return format!("{}{}", &l[..pos], r);
        }
    }
    format!("{l}\n\n{r}")
}

/// Detects an installed Ollama embedding model, preferring dedicated high-quality embedders.
pub fn pick_best_embedding_model(models: &[String]) -> Option<String> {
    const PRIORITY_FAMILIES: [&str; 8] = [
        "nomic-embed",
        "qwen3-embedding",
        "bge-m3",
        "mxbai-embed",
        "snowflake-arctic-embed",
        "embeddinggemma",
        "all-minilm",
        "granite-embedding",
    ];

    for family in PRIORITY_FAMILIES {
        if let Some(found) = models
            .iter()
            .find(|model| model.to_lowercase().contains(family))
        {
            return Some(found.clone());
        }
    }

    models
        .iter()
        .find(|model| model.to_lowercase().contains("embed"))
        .cloned()
}

async fn detect_ollama_embedding_model(client: &reqwest::Client) -> Option<String> {
    let resp = client
        .get(format!("{OLLAMA_BASE_URL}/api/tags"))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let parsed: OllamaTagsResponse = resp.json().await.ok()?;
    let names: Vec<String> = parsed.models.into_iter().map(|m| m.name).collect();
    pick_best_embedding_model(&names)
}

async fn fetch_ollama_embeddings(
    client: &reqwest::Client,
    model: &str,
    inputs: &[String],
) -> Result<Vec<Vec<f32>>, String> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let resp = client
        .post(format!("{OLLAMA_BASE_URL}/api/embed"))
        .timeout(Duration::from_secs(30))
        .json(&serde_json::json!({
            "model": model,
            "input": inputs,
        }))
        .send()
        .await
        .map_err(|e| format!("Ollama embed request failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Ollama embed returned HTTP {}", resp.status()));
    }

    let parsed: OllamaEmbedResponse = resp
        .json()
        .await
        .map_err(|e| format!("Could not parse Ollama embed response: {e}"))?;

    if parsed.embeddings.len() != inputs.len() {
        return Err(format!(
            "Ollama embed returned {} vectors for {} inputs",
            parsed.embeddings.len(),
            inputs.len()
        ));
    }

    Ok(parsed
        .embeddings
        .into_iter()
        .map(|v| normalize_l2(&v))
        .collect())
}

async fn sync_workspace_chunks(
    pool: &SqlitePool,
    workspace_key: &str,
    files: &[WorkspaceFileRow],
) -> Result<(), String> {
    let existing_rows = sqlx::query(
        "SELECT file_path, content_hash FROM chat_file_chunk_state WHERE workspace = $1",
    )
    .bind(workspace_key)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Could not read chunk state: {e}"))?;

    let mut existing: HashMap<String, String> = HashMap::with_capacity(existing_rows.len());
    for row in existing_rows {
        let path: String = row.try_get("file_path").unwrap_or_default();
        let hash: String = row.try_get("content_hash").unwrap_or_default();
        existing.insert(path, hash);
    }

    let current_paths: HashSet<&str> = files.iter().map(|f| f.path.as_str()).collect();

    // Prune chunks for files no longer in the workspace.
    for old_path in existing.keys() {
        if !current_paths.contains(old_path.as_str()) {
            delete_file_chunks(pool, workspace_key, old_path).await?;
        }
    }

    // Re-chunk only new or modified files.
    for file in files {
        let sig = content_signature(&file.content);
        if existing.get(&file.path).map(String::as_str) == Some(sig.as_str()) {
            continue;
        }
        delete_file_chunks(pool, workspace_key, &file.path).await?;
        let chunks = chunk_document(&file.content);
        for chunk in chunks {
            let res = sqlx::query(
                "INSERT INTO chat_file_chunks (workspace, file_path, chunk_index, heading, content, char_count)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(workspace_key)
            .bind(&file.path)
            .bind(chunk.chunk_index as i64)
            .bind(&chunk.heading)
            .bind(&chunk.content)
            .bind(chunk.content.chars().count() as i64)
            .execute(pool)
            .await
            .map_err(|e| format!("Could not insert chunk: {e}"))?;

            let row_id = res.last_insert_rowid();
            let _ = sqlx::query(
                "INSERT INTO chat_file_chunks_fts (rowid, file_path, heading, content)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(row_id)
            .bind(&file.path)
            .bind(&chunk.heading)
            .bind(&chunk.content)
            .execute(pool)
            .await;
        }

        sqlx::query(
            "INSERT INTO chat_file_chunk_state (workspace, file_path, content_hash)
             VALUES ($1, $2, $3)
             ON CONFLICT(workspace, file_path) DO UPDATE SET content_hash = excluded.content_hash",
        )
        .bind(workspace_key)
        .bind(&file.path)
        .bind(&sig)
        .execute(pool)
        .await
        .map_err(|e| format!("Could not update chunk state: {e}"))?;
    }

    Ok(())
}

async fn delete_file_chunks(
    pool: &SqlitePool,
    workspace_key: &str,
    file_path: &str,
) -> Result<(), String> {
    let old_rows = sqlx::query(
        "SELECT id, file_path, heading, content FROM chat_file_chunks
         WHERE workspace = $1 AND file_path = $2",
    )
    .bind(workspace_key)
    .bind(file_path)
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    for row in old_rows {
        let id: i64 = row.try_get("id").unwrap_or_default();
        let fp: String = row.try_get("file_path").unwrap_or_default();
        let heading: String = row.try_get("heading").unwrap_or_default();
        let content: String = row.try_get("content").unwrap_or_default();
        let _ = sqlx::query(
            "INSERT INTO chat_file_chunks_fts (chat_file_chunks_fts, rowid, file_path, heading, content)
             VALUES ('delete', $1, $2, $3, $4)",
        )
        .bind(id)
        .bind(&fp)
        .bind(&heading)
        .bind(&content)
        .execute(pool)
        .await;
        let _ = sqlx::query("DELETE FROM chat_chunk_embeddings WHERE chunk_id = $1")
            .bind(id)
            .execute(pool)
            .await;
    }

    let _ = sqlx::query("DELETE FROM chat_file_chunks WHERE workspace = $1 AND file_path = $2")
        .bind(workspace_key)
        .bind(file_path)
        .execute(pool)
        .await;
    let _ =
        sqlx::query("DELETE FROM chat_file_chunk_state WHERE workspace = $1 AND file_path = $2")
            .bind(workspace_key)
            .bind(file_path)
            .execute(pool)
            .await;

    Ok(())
}

async fn ensure_workspace_embeddings(
    pool: &SqlitePool,
    client: &reqwest::Client,
    workspace_key: &str,
    model: &str,
) -> Result<(), String> {
    let missing = sqlx::query(
        "SELECT c.id, c.file_path, c.heading, c.content
         FROM chat_file_chunks c
         LEFT JOIN chat_chunk_embeddings e
           ON e.chunk_id = c.id AND e.model = $2
         WHERE c.workspace = $1 AND e.chunk_id IS NULL
         ORDER BY c.id ASC",
    )
    .bind(workspace_key)
    .bind(model)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("Could not query missing embeddings: {e}"))?;

    if missing.is_empty() {
        return Ok(());
    }

    for batch in missing.chunks(EMBED_BATCH_SIZE) {
        let mut ids = Vec::with_capacity(batch.len());
        let mut inputs = Vec::with_capacity(batch.len());
        for row in batch {
            let id: i64 = row.try_get("id").unwrap_or_default();
            let fp: String = row.try_get("file_path").unwrap_or_default();
            let heading: String = row.try_get("heading").unwrap_or_default();
            let content: String = row.try_get("content").unwrap_or_default();
            ids.push(id);
            let text = if heading.is_empty() {
                format!("{fp}\n{content}")
            } else {
                format!("{fp} — {heading}\n{content}")
            };
            inputs.push(text);
        }

        let vectors = fetch_ollama_embeddings(client, model, &inputs).await?;
        for (id, vec) in ids.into_iter().zip(vectors.into_iter()) {
            let dims = vec.len() as i64;
            let blob = encode_f32_le(&vec);
            let _ = sqlx::query(
                "INSERT INTO chat_chunk_embeddings (chunk_id, model, dims, vector)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT(chunk_id, model) DO UPDATE SET dims = excluded.dims, vector = excluded.vector",
            )
            .bind(id)
            .bind(model)
            .bind(dims)
            .bind(blob)
            .execute(pool)
            .await;
        }
    }

    Ok(())
}

fn select_and_merge_candidates(
    mut candidates: Vec<ChunkCandidate>,
    max_sources: usize,
    max_context_chars: usize,
) -> Vec<ChatSource> {
    candidates.sort_by(|a, b| {
        b.rrf_score
            .partial_cmp(&a.rrf_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let distinct_files: HashSet<&str> = candidates.iter().map(|c| c.file_path.as_str()).collect();
    let max_per_file = if distinct_files.len() <= 2 { 5 } else { 3 };

    let mut per_file_counts: HashMap<String, usize> = HashMap::new();
    let mut chosen: Vec<ChunkCandidate> = Vec::new();
    let mut total_chars = 0usize;

    for candidate in candidates {
        let file_count = per_file_counts
            .get(&candidate.file_path)
            .copied()
            .unwrap_or(0);

        // Merge with an already-selected adjacent chunk from the same file.
        if let Some(existing) = chosen.iter_mut().find(|item| {
            item.file_path == candidate.file_path
                && item.chunk_index.abs_diff(candidate.chunk_index) == 1
        }) {
            let merged = if candidate.chunk_index > existing.chunk_index {
                merge_adjacent_content(&existing.content, &candidate.content)
            } else {
                merge_adjacent_content(&candidate.content, &existing.content)
            };
            let delta = merged.len().saturating_sub(existing.content.len());
            if total_chars + delta <= max_context_chars {
                existing.content = merged;
                existing.chunk_index = existing.chunk_index.min(candidate.chunk_index);
                existing.has_lexical |= candidate.has_lexical;
                existing.has_semantic |= candidate.has_semantic;
                existing.rrf_score = existing.rrf_score.max(candidate.rrf_score);
                total_chars += delta;
                continue;
            }
        }

        if chosen.len() >= max_sources || file_count >= max_per_file {
            continue;
        }
        if !chosen.is_empty() && total_chars + candidate.content.len() > max_context_chars {
            continue;
        }

        total_chars += candidate.content.len();
        *per_file_counts
            .entry(candidate.file_path.clone())
            .or_insert(0) += 1;
        chosen.push(candidate);
    }

    chosen
        .into_iter()
        .map(|item| {
            let match_type = match (item.has_lexical, item.has_semantic) {
                (true, true) => "hybrid",
                (false, true) => "semantic",
                _ => "lexical",
            };
            ChatSource {
                path: item.file_path,
                name: item.file_name,
                excerpt: item.content,
                heading: item.heading,
                match_type: match_type.to_string(),
            }
        })
        .collect()
}

/// Retrieve relevant file excerpts from the attached folder for a Chat turn.
///
/// Automatically indexes the folder if its FTS5 index is empty, syncs
/// heading-aware chunks, and uses hybrid (vector + FTS5) retrieval whenever an
/// Ollama embedding model is installed.
pub async fn retrieve_folder_context(
    pool: &SqlitePool,
    workspace_root: &Path,
    workspace_key: &str,
    question: &str,
    prior_user_messages: &[String],
    overview_requested: bool,
    strict_folder: bool,
) -> ChatRetrievalResult {
    let started = Instant::now();

    // Ensure the workspace has been indexed at least once.
    let summary = match search::summarize_workspace(pool, workspace_key).await {
        Ok(s) if s.file_count > 0 => Some(s),
        _ => {
            let _ = search::index_workspace(pool, workspace_key, workspace_root).await;
            search::summarize_workspace(pool, workspace_key).await.ok()
        }
    };

    let total_files = summary.as_ref().map(|s| s.file_count).unwrap_or(0);

    // Collect a compact manifest of files in the folder.
    let manifest: Vec<String> = sqlx::query(
        "SELECT path FROM workspace_files WHERE workspace = $1 ORDER BY path ASC LIMIT $2",
    )
    .bind(workspace_key)
    .bind(MAX_MANIFEST_ENTRIES as i64)
    .fetch_all(pool)
    .await
    .map(|rows| {
        rows.into_iter()
            .filter_map(|r| r.try_get::<String, _>("path").ok())
            .collect()
    })
    .unwrap_or_default();

    // Load readable files for chunking / full-context evaluation.
    let readable_files: Vec<WorkspaceFileRow> = sqlx::query(
        "SELECT path, name, content FROM workspace_files
         WHERE workspace = $1 AND content IS NOT NULL AND length(trim(content)) > 0
         ORDER BY path ASC",
    )
    .bind(workspace_key)
    .fetch_all(pool)
    .await
    .map(|rows| {
        rows.into_iter()
            .filter_map(|row| {
                let path: String = row.try_get("path").ok()?;
                let name: String = row.try_get("name").ok()?;
                let content: String = row.try_get("content").ok()?;
                if path.is_empty() || content.trim().is_empty() {
                    return None;
                }
                Some(WorkspaceFileRow {
                    path,
                    name,
                    content,
                })
            })
            .collect()
    })
    .unwrap_or_default();

    if readable_files.is_empty() {
        return ChatRetrievalResult {
            sources: Vec::new(),
            manifest,
            total_files,
            overview_requested,
            retrieval_mode: "empty".to_string(),
            embedding_model: None,
            retrieval_ms: started.elapsed().as_millis() as u64,
        };
    }

    // Keep chunk tables synced even for small folders so `doc_toc`, `doc_search`,
    // and `doc_read_range` always work if the model explicitly needs them.
    let _ = ensure_chat_rag_schema(pool).await;
    let _ = sync_workspace_chunks(pool, workspace_key, &readable_files).await;

    let total_readable_chars: usize = readable_files.iter().map(|f| f.content.len()).sum();
    let is_small_folder = readable_files.len() <= SMALL_FOLDER_MAX_FILES
        && total_readable_chars <= SMALL_FOLDER_MAX_CHARS;

    // 1. Overview mode: use full context when the whole folder fits cleanly,
    //    or sample the largest content-bearing files for larger folders.
    if overview_requested {
        if is_small_folder {
            let sources = readable_files
                .into_iter()
                .map(|f| ChatSource {
                    path: f.path,
                    name: f.name,
                    excerpt: f.content.trim().to_string(),
                    heading: String::new(),
                    match_type: "full-context".to_string(),
                })
                .collect();

            return ChatRetrievalResult {
                sources,
                manifest,
                total_files,
                overview_requested,
                retrieval_mode: "full-context".to_string(),
                embedding_model: None,
                retrieval_ms: started.elapsed().as_millis() as u64,
            };
        }

        let mut by_size: Vec<&WorkspaceFileRow> = readable_files.iter().collect();
        by_size.sort_by(|a, b| b.content.len().cmp(&a.content.len()));
        let sources = by_size
            .into_iter()
            .take(MAX_OVERVIEW_SOURCES)
            .map(|f| ChatSource {
                path: f.path.clone(),
                name: f.name.clone(),
                excerpt: clean_excerpt(&f.content, MAX_EXCERPT_CHARS),
                heading: String::new(),
                match_type: "overview".to_string(),
            })
            .collect();

        return ChatRetrievalResult {
            sources,
            manifest,
            total_files,
            overview_requested,
            retrieval_mode: "overview".to_string(),
            embedding_model: None,
            retrieval_ms: started.elapsed().as_millis() as u64,
        };
    }

    // 2. Hybrid (FTS5 + Ollama embeddings) chunk retrieval.
    //    Unlike the old unconditional small-folder dump, normal turns only
    //    inject files that actually match lexically or semantically, avoiding
    //    unnecessary document reads on general non-folder questions.
    let name_by_path: HashMap<&str, &str> = readable_files
        .iter()
        .map(|f| (f.path.as_str(), f.name.as_str()))
        .collect();

    let mut candidate_map: HashMap<i64, ChunkCandidate> = HashMap::new();

    // 2a. Lexical FTS5 retrieval on chunks (strict AND first, then relaxed OR).
    let question_terms = tokenize_search_words(question);
    let terms = extract_rag_terms(question, prior_user_messages);
    let mut lexical_ids: Vec<i64> = Vec::new();
    for query_opt in [
        build_strict_fts_query(&terms),
        build_relaxed_fts_query(&terms),
    ] {
        if !lexical_ids.is_empty() {
            break;
        }
        let Some(fts_query) = query_opt else {
            continue;
        };
        if let Ok(rows) = sqlx::query(
            "SELECT c.id, c.file_path, c.chunk_index, c.heading, c.content
             FROM chat_file_chunks_fts f
             JOIN chat_file_chunks c ON c.id = f.rowid
             WHERE c.workspace = $1 AND chat_file_chunks_fts MATCH $2
             ORDER BY bm25(chat_file_chunks_fts) ASC
             LIMIT 24",
        )
        .bind(workspace_key)
        .bind(&fts_query)
        .fetch_all(pool)
        .await
        {
            for (rank, row) in rows.into_iter().enumerate() {
                let id: i64 = row.try_get("id").unwrap_or_default();
                let file_path: String = row.try_get("file_path").unwrap_or_default();
                let chunk_index: i64 = row.try_get("chunk_index").unwrap_or_default();
                let heading: String = row.try_get("heading").unwrap_or_default();
                let content: String = row.try_get("content").unwrap_or_default();
                let file_name = name_by_path
                    .get(file_path.as_str())
                    .copied()
                    .unwrap_or(&file_path)
                    .to_string();
                let rrf = 1.0 / (RRF_K + (rank as f64) + 1.0);
                lexical_ids.push(id);
                candidate_map
                    .entry(id)
                    .and_modify(|c| {
                        c.rrf_score += rrf;
                        c.has_lexical = true;
                    })
                    .or_insert(ChunkCandidate {
                        file_name,
                        file_path,
                        chunk_index: chunk_index.max(0) as usize,
                        heading,
                        content,
                        rrf_score: rrf,
                        has_lexical: true,
                        has_semantic: false,
                    });
            }
        }
    }

    // 2b. Semantic vector retrieval via local Ollama embeddings (if available).
    let client = reqwest::Client::new();
    let embedding_model = detect_ollama_embedding_model(&client).await;
    let mut used_semantic = false;
    let min_semantic_sim = if !lexical_ids.is_empty() || strict_folder {
        MIN_HYBRID_SEMANTIC_SIM
    } else {
        MIN_PURE_SEMANTIC_SIM
    };

    if let Some(ref model) = embedding_model {
        if ensure_workspace_embeddings(pool, &client, workspace_key, model)
            .await
            .is_ok()
        {
            let query_text = if is_followup_question(question, &question_terms)
                && !prior_user_messages.is_empty()
            {
                format!("{} {}", prior_user_messages.join(" "), question)
            } else {
                question.to_string()
            };

            if let Ok(q_vecs) = fetch_ollama_embeddings(&client, model, &[query_text]).await {
                if let Some(q_norm) = q_vecs.first() {
                    if let Ok(rows) = sqlx::query(
                        "SELECT c.id, c.file_path, c.chunk_index, c.heading, c.content, e.vector
                         FROM chat_file_chunks c
                         JOIN chat_chunk_embeddings e ON e.chunk_id = c.id AND e.model = $2
                         WHERE c.workspace = $1",
                    )
                    .bind(workspace_key)
                    .bind(model)
                    .fetch_all(pool)
                    .await
                    {
                        let mut scored: Vec<(f64, i64, String, usize, String, String)> = Vec::new();
                        for row in rows {
                            let blob: Vec<u8> = row.try_get("vector").unwrap_or_default();
                            if let Some(sim) = dot_product_le(q_norm, &blob) {
                                if sim >= min_semantic_sim {
                                    let id: i64 = row.try_get("id").unwrap_or_default();
                                    let file_path: String =
                                        row.try_get("file_path").unwrap_or_default();
                                    let chunk_index: i64 =
                                        row.try_get("chunk_index").unwrap_or_default();
                                    let heading: String =
                                        row.try_get("heading").unwrap_or_default();
                                    let content: String =
                                        row.try_get("content").unwrap_or_default();
                                    scored.push((
                                        sim,
                                        id,
                                        file_path,
                                        chunk_index.max(0) as usize,
                                        heading,
                                        content,
                                    ));
                                }
                            }
                        }

                        scored.sort_by(|a, b| {
                            b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal)
                        });
                        scored.truncate(24);

                        if !scored.is_empty() {
                            used_semantic = true;
                        }

                        for (rank, (_sim, id, file_path, chunk_index, heading, content)) in
                            scored.into_iter().enumerate()
                        {
                            let file_name = name_by_path
                                .get(file_path.as_str())
                                .copied()
                                .unwrap_or(&file_path)
                                .to_string();
                            let rrf = 1.0 / (RRF_K + (rank as f64) + 1.0);
                            candidate_map
                                .entry(id)
                                .and_modify(|c| {
                                    c.rrf_score += rrf;
                                    c.has_semantic = true;
                                })
                                .or_insert(ChunkCandidate {
                                    file_name,
                                    file_path,
                                    chunk_index,
                                    heading,
                                    content,
                                    rrf_score: rrf,
                                    has_lexical: false,
                                    has_semantic: true,
                                });
                        }
                    }
                }
            }
        }
    }

    let mut sources = select_and_merge_candidates(
        candidate_map.into_values().collect(),
        MAX_RETRIEVED_SOURCES,
        MAX_CONTEXT_CHARS,
    );

    // Fallback to filename/file-level FTS search if chunk retrieval returned nothing.
    if sources.is_empty() {
        let hits = search::search_workspace(pool, workspace_key, question, MAX_RETRIEVED_SOURCES)
            .await
            .unwrap_or_default();
        for hit in hits {
            let match_type = match hit.match_type {
                search::MatchType::Content => "lexical",
                search::MatchType::Filename => "filename",
                search::MatchType::Both => "lexical",
            }
            .to_string();
            sources.push(ChatSource {
                path: hit.path,
                name: hit.name,
                excerpt: clean_excerpt(&hit.excerpt, MAX_EXCERPT_CHARS),
                heading: String::new(),
                match_type,
            });
        }
    }

    // In Strict Folder mode on a small folder, provide full-context fallback
    // when lexical/semantic search found no direct keyword hit.
    let mut used_full_context_fallback = false;
    if sources.is_empty() && strict_folder && is_small_folder {
        sources = readable_files
            .into_iter()
            .map(|f| ChatSource {
                path: f.path,
                name: f.name,
                excerpt: f.content.trim().to_string(),
                heading: String::new(),
                match_type: "full-context".to_string(),
            })
            .collect();
        used_full_context_fallback = !sources.is_empty();
    }

    let retrieval_mode = if sources.is_empty() {
        "empty"
    } else if used_full_context_fallback {
        "full-context"
    } else if used_semantic {
        "hybrid"
    } else {
        "lexical"
    }
    .to_string();

    ChatRetrievalResult {
        sources,
        manifest,
        total_files,
        overview_requested,
        retrieval_mode,
        embedding_model,
        retrieval_ms: started.elapsed().as_millis() as u64,
    }
}

/// Build the system prompt for a Chat mode turn with optional folder RAG context.
pub fn build_chat_system_prompt(
    workspace_name: Option<&str>,
    retrieval: Option<&ChatRetrievalResult>,
    strict_folder: bool,
) -> String {
    let mut prompt = String::from(
        "You are ORBIT, a helpful, concise, local-first AI assistant.\n\
         Respond clearly in Markdown.\n",
    );

    let Some(folder_name) = workspace_name else {
        return prompt;
    };

    let Some(ret) = retrieval else {
        prompt.push_str(&format!(
            "\nFolder `{folder_name}` is attached, but this message does not require reading folder documents. \
             Answer directly and do NOT call `search_workspace`, `read_file`, `doc_toc`, `doc_search`, or `doc_read_range`.\n"
        ));
        return prompt;
    };

    prompt.push_str("When you use facts from retrieved folder files, cite the file path naturally in your answer.\n");

    let mode_label = match ret.embedding_model.as_deref() {
        Some(m) if ret.retrieval_mode == "hybrid" => format!("hybrid via {m}"),
        _ => ret.retrieval_mode.clone(),
    };
    prompt.push_str(&format!(
        "\n## Attached Folder Context: `{folder_name}` ({} indexed files, retrieval: {mode_label})\n",
        ret.total_files
    ));

    if strict_folder {
        prompt.push_str(
            "\n**STRICT FOLDER MODE IS ON**:\n\
             - Answer ONLY using the retrieved excerpts from this folder below (or results from `search_workspace` / `read_file` if needed).\n\
             - Do NOT rely on outside general knowledge to fill in missing facts.\n\
             - If the retrieved excerpts below already answer the question, answer directly without extra tool calls.\n\
             - If the folder does not contain enough information to answer the question, state that clearly.\n",
        );
    } else if ret.sources.is_empty() {
        prompt.push_str(&format!(
            "\n- No matching file excerpts were retrieved from `{folder_name}` for this message.\n\
             - If the user's message is general knowledge, coding, writing, math, or conversation that does not depend on `{folder_name}`, answer directly and do NOT call `search_workspace`, `read_file`, `doc_toc`, `doc_search`, or `doc_read_range`.\n\
             - Only call a folder/document tool if the user is clearly asking about specific files or personal/project information stored in `{folder_name}` that automatic retrieval missed.\n"
        ));
    } else {
        prompt.push_str(&format!(
            "\n- Prefer the `Retrieved File Excerpts` below when they are relevant to the user's question.\n\
             - Avoid unnecessary folder or document reads: if the retrieved excerpts already answer the question (or if the user's question is general and unrelated to these excerpts), answer directly WITHOUT calling `read_file`, `doc_toc`, `doc_search`, `doc_read_range`, or `search_workspace`.\n\
             - Only call a folder/document tool if you genuinely need additional sections or another file from `{folder_name}` to complete a folder-specific answer.\n"
        ));
    }

    if ret.overview_requested && !ret.manifest.is_empty() {
        prompt.push_str("\n### Folder File Manifest\n");
        for path in &ret.manifest {
            prompt.push_str(&format!("- `{path}`\n"));
        }
    } else if ret.sources.is_empty() && !ret.manifest.is_empty() {
        let preview: Vec<String> = ret
            .manifest
            .iter()
            .take(MAX_INLINE_MANIFEST_HINT)
            .map(|p| format!("`{p}`"))
            .collect();
        let suffix = if ret.manifest.len() > MAX_INLINE_MANIFEST_HINT {
            format!(" (+{} more)", ret.manifest.len() - MAX_INLINE_MANIFEST_HINT)
        } else {
            String::new()
        };
        prompt.push_str(&format!(
            "\nFiles in `{folder_name}`: {}{suffix}\n",
            preview.join(", ")
        ));
    }

    if !ret.sources.is_empty() {
        prompt.push_str("\n### Retrieved File Excerpts\n");
        for (idx, src) in ret.sources.iter().enumerate() {
            if src.heading.is_empty() {
                prompt.push_str(&format!(
                    "\n[Source {}: `{}` ({})]\n{}\n",
                    idx + 1,
                    src.path,
                    src.match_type,
                    src.excerpt
                ));
            } else {
                prompt.push_str(&format!(
                    "\n[Source {}: `{}` — {} ({})]\n{}\n",
                    idx + 1,
                    src.path,
                    src.heading,
                    src.match_type,
                    src.excerpt
                ));
            }
        }
    }

    prompt
}

// ---------------------------------------------------------------------------
// Chat Utility Tools: calculate_math, convert_units, get_current_datetime
// ---------------------------------------------------------------------------

/// Evaluate a basic arithmetic expression safely (no shell, no arbitrary code).
/// Supports `+`, `-`, `*`, `/`, `^`, parentheses, and constants `pi`, `e`.
pub fn evaluate_math(expression: &str) -> Result<f64, String> {
    let tokens = tokenize_math(expression)?;
    let mut pos = 0;
    let val = parse_add_sub(&tokens, &mut pos)?;
    if pos != tokens.len() {
        return Err(format!("Unexpected token at position {pos}"));
    }
    if !val.is_finite() {
        return Err("Result is not a finite number".to_string());
    }
    Ok(val)
}

#[derive(Debug, Clone, PartialEq)]
enum MathToken {
    Num(f64),
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    LParen,
    RParen,
    Ident(String),
}

fn tokenize_math(input: &str) -> Result<Vec<MathToken>, String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            c if c.is_whitespace() => i += 1,
            '+' => {
                tokens.push(MathToken::Plus);
                i += 1;
            }
            '-' => {
                tokens.push(MathToken::Minus);
                i += 1;
            }
            '*' => {
                tokens.push(MathToken::Star);
                i += 1;
            }
            '/' => {
                tokens.push(MathToken::Slash);
                i += 1;
            }
            '^' => {
                tokens.push(MathToken::Caret);
                i += 1;
            }
            '(' => {
                tokens.push(MathToken::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(MathToken::RParen);
                i += 1;
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                let n: f64 = s.parse().map_err(|_| format!("Invalid number: {s}"))?;
                tokens.push(MathToken::Num(n));
            }
            c if c.is_ascii_alphabetic() => {
                let start = i;
                while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                tokens.push(MathToken::Ident(s.to_lowercase()));
            }
            other => return Err(format!("Unsupported character '{other}' in expression")),
        }
    }
    Ok(tokens)
}

fn parse_add_sub(tokens: &[MathToken], pos: &mut usize) -> Result<f64, String> {
    let mut left = parse_mul_div(tokens, pos)?;
    while *pos < tokens.len() {
        match tokens[*pos] {
            MathToken::Plus => {
                *pos += 1;
                left += parse_mul_div(tokens, pos)?;
            }
            MathToken::Minus => {
                *pos += 1;
                left -= parse_mul_div(tokens, pos)?;
            }
            _ => break,
        }
    }
    Ok(left)
}

fn parse_mul_div(tokens: &[MathToken], pos: &mut usize) -> Result<f64, String> {
    let mut left = parse_pow(tokens, pos)?;
    while *pos < tokens.len() {
        match tokens[*pos] {
            MathToken::Star => {
                *pos += 1;
                left *= parse_pow(tokens, pos)?;
            }
            MathToken::Slash => {
                *pos += 1;
                let right = parse_pow(tokens, pos)?;
                if right == 0.0 {
                    return Err("Division by zero".to_string());
                }
                left /= right;
            }
            _ => break,
        }
    }
    Ok(left)
}

fn parse_pow(tokens: &[MathToken], pos: &mut usize) -> Result<f64, String> {
    let base = parse_unary(tokens, pos)?;
    if *pos < tokens.len() && tokens[*pos] == MathToken::Caret {
        *pos += 1;
        let exp = parse_pow(tokens, pos)?;
        return Ok(base.powf(exp));
    }
    Ok(base)
}

fn parse_unary(tokens: &[MathToken], pos: &mut usize) -> Result<f64, String> {
    if *pos < tokens.len() {
        match tokens[*pos] {
            MathToken::Plus => {
                *pos += 1;
                return parse_unary(tokens, pos);
            }
            MathToken::Minus => {
                *pos += 1;
                return Ok(-parse_unary(tokens, pos)?);
            }
            _ => {}
        }
    }
    parse_primary(tokens, pos)
}

fn parse_primary(tokens: &[MathToken], pos: &mut usize) -> Result<f64, String> {
    if *pos >= tokens.len() {
        return Err("Unexpected end of expression".to_string());
    }
    match &tokens[*pos] {
        MathToken::Num(n) => {
            *pos += 1;
            Ok(*n)
        }
        MathToken::LParen => {
            *pos += 1;
            let val = parse_add_sub(tokens, pos)?;
            if *pos >= tokens.len() || tokens[*pos] != MathToken::RParen {
                return Err("Missing closing parenthesis".to_string());
            }
            *pos += 1;
            Ok(val)
        }
        MathToken::Ident(name) => {
            let name = name.clone();
            *pos += 1;
            match name.as_str() {
                "pi" => Ok(std::f64::consts::PI),
                "e" => Ok(std::f64::consts::E),
                "sqrt" | "abs" | "sin" | "cos" | "tan" | "ln" | "log" => {
                    if *pos >= tokens.len() || tokens[*pos] != MathToken::LParen {
                        return Err(format!("Expected '(' after function {name}"));
                    }
                    *pos += 1;
                    let arg = parse_add_sub(tokens, pos)?;
                    if *pos >= tokens.len() || tokens[*pos] != MathToken::RParen {
                        return Err(format!("Missing ')' after {name}(...)"));
                    }
                    *pos += 1;
                    Ok(match name.as_str() {
                        "sqrt" => arg.sqrt(),
                        "abs" => arg.abs(),
                        "sin" => arg.sin(),
                        "cos" => arg.cos(),
                        "tan" => arg.tan(),
                        "ln" => arg.ln(),
                        "log" => arg.log10(),
                        _ => unreachable!(),
                    })
                }
                _ => Err(format!("Unknown identifier '{name}'")),
            }
        }
        other => Err(format!("Unexpected token: {other:?}")),
    }
}

/// Convert common length, mass, temperature, data, and time units.
pub fn convert_units(value: f64, from: &str, to: &str) -> Result<f64, String> {
    let f = from.trim().to_lowercase();
    let t = to.trim().to_lowercase();
    if f == t {
        return Ok(value);
    }

    // Temperature
    let temp = |u: &str| matches!(u, "c" | "celsius" | "f" | "fahrenheit" | "k" | "kelvin");
    if temp(&f) && temp(&t) {
        let c = match f.as_str() {
            "c" | "celsius" => value,
            "f" | "fahrenheit" => (value - 32.0) * 5.0 / 9.0,
            "k" | "kelvin" => value - 273.15,
            _ => unreachable!(),
        };
        return Ok(match t.as_str() {
            "c" | "celsius" => c,
            "f" | "fahrenheit" => c * 9.0 / 5.0 + 32.0,
            "k" | "kelvin" => c + 273.15,
            _ => unreachable!(),
        });
    }

    // Linear factor tables (to base unit)
    let length = |u: &str| -> Option<f64> {
        match u {
            "mm" => Some(0.001),
            "cm" => Some(0.01),
            "m" | "meter" | "meters" => Some(1.0),
            "km" | "kilometer" | "kilometers" => Some(1000.0),
            "in" | "inch" | "inches" => Some(0.0254),
            "ft" | "foot" | "feet" => Some(0.3048),
            "yd" | "yard" | "yards" => Some(0.9144),
            "mi" | "mile" | "miles" => Some(1609.344),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (length(&f), length(&t)) {
        return Ok(value * a / b);
    }

    let mass = |u: &str| -> Option<f64> {
        match u {
            "mg" => Some(0.000001),
            "g" | "gram" | "grams" => Some(0.001),
            "kg" | "kilogram" | "kilograms" => Some(1.0),
            "oz" | "ounce" | "ounces" => Some(0.028349523125),
            "lb" | "lbs" | "pound" | "pounds" => Some(0.45359237),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (mass(&f), mass(&t)) {
        return Ok(value * a / b);
    }

    let data = |u: &str| -> Option<f64> {
        match u {
            "b" | "byte" | "bytes" => Some(1.0),
            "kb" => Some(1024.0),
            "mb" => Some(1024.0 * 1024.0),
            "gb" => Some(1024.0 * 1024.0 * 1024.0),
            "tb" => Some(1024.0 * 1024.0 * 1024.0 * 1024.0),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (data(&f), data(&t)) {
        return Ok(value * a / b);
    }

    let time = |u: &str| -> Option<f64> {
        match u {
            "ms" => Some(0.001),
            "s" | "sec" | "second" | "seconds" => Some(1.0),
            "min" | "minute" | "minutes" => Some(60.0),
            "h" | "hr" | "hour" | "hours" => Some(3600.0),
            "d" | "day" | "days" => Some(86400.0),
            _ => None,
        }
    };
    if let (Some(a), Some(b)) = (time(&f), time(&t)) {
        return Ok(value * a / b);
    }

    Err(format!(
        "Unsupported unit conversion from '{from}' to '{to}'"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_evaluator_handles_precedence_and_functions() {
        assert!((evaluate_math("2 + 3 * 4").unwrap() - 14.0).abs() < 1e-9);
        assert!((evaluate_math("(2 + 3) * 4").unwrap() - 20.0).abs() < 1e-9);
        assert!((evaluate_math("sqrt(81) + 2^3").unwrap() - 17.0).abs() < 1e-9);
    }

    #[test]
    fn unit_converter_handles_temperature_and_length() {
        assert!((convert_units(100.0, "c", "f").unwrap() - 212.0).abs() < 1e-9);
        assert!((convert_units(1.0, "km", "m").unwrap() - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn chunk_document_preserves_headings_and_splits_long_text() {
        let long_para = "word ".repeat(300);
        let doc = format!("# Intro\n\n{long_para}\n\n## Architecture\n\n{long_para}");
        let chunks = chunk_document(&doc);
        assert!(chunks.len() >= 2);
        assert_eq!(chunks[0].heading, "Intro");
        assert!(chunks.iter().any(|c| c.heading == "Architecture"));
    }

    #[test]
    fn pick_best_embedding_model_prefers_dedicated_embedders() {
        let models = vec![
            "llama3.2:latest".to_string(),
            "all-minilm:latest".to_string(),
            "nomic-embed-text:latest".to_string(),
        ];
        assert_eq!(
            pick_best_embedding_model(&models).as_deref(),
            Some("nomic-embed-text:latest")
        );
        assert_eq!(
            pick_best_embedding_model(&["llama3.2:latest".to_string()]),
            None
        );
    }

    #[test]
    fn select_and_merge_candidates_merges_adjacent_chunks_and_marks_hybrid() {
        let candidates = vec![
            ChunkCandidate {
                file_name: "notes.md".into(),
                file_path: "notes.md".into(),
                chunk_index: 0,
                heading: "Overview".into(),
                content: "First chunk of notes.".into(),
                rrf_score: 0.03,
                has_lexical: true,
                has_semantic: false,
            },
            ChunkCandidate {
                file_name: "notes.md".into(),
                file_path: "notes.md".into(),
                chunk_index: 1,
                heading: "Overview".into(),
                content: "Second chunk of notes.".into(),
                rrf_score: 0.02,
                has_lexical: false,
                has_semantic: true,
            },
        ];
        let sources = select_and_merge_candidates(candidates, 8, 14_000);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].match_type, "hybrid");
        assert!(sources[0].excerpt.contains("First chunk"));
        assert!(sources[0].excerpt.contains("Second chunk"));
    }

    #[test]
    fn should_retrieve_skips_greetings_math_and_time_unless_strict_or_overview() {
        assert!(!should_retrieve_folder_context("hi", false, false));
        assert!(!should_retrieve_folder_context(
            "Hello there!",
            false,
            false
        ));
        assert!(!should_retrieve_folder_context(
            "thanks so much for your help",
            false,
            false
        ));
        assert!(!should_retrieve_folder_context("ok got it", false, false));
        assert!(!should_retrieve_folder_context(
            "what is 25 * 48?",
            false,
            false
        ));
        assert!(!should_retrieve_folder_context(
            "what time is it?",
            false,
            false
        ));

        // Substantive questions, @mentions, strict folder, and overview requests retrieve.
        assert!(should_retrieve_folder_context(
            "what is our refund policy?",
            false,
            false
        ));
        assert!(should_retrieve_folder_context("hi @notes.md", false, false));
        assert!(should_retrieve_folder_context("hi", false, true));
        assert!(should_retrieve_folder_context("overview", true, false));
    }

    #[test]
    fn extract_rag_terms_only_blends_prior_messages_on_followups() {
        let prior = vec!["What is our enterprise vacation policy?".to_string()];

        // Standalone new topic ("What is Rust?") must NOT drag "vacation"/"policy" in.
        let standalone = extract_rag_terms("What is Rust?", &prior);
        assert_eq!(standalone, vec!["rust".to_string()]);

        // Follow-up ("What about contractors?") SHOULD blend prior context.
        let followup = extract_rag_terms("What about contractors?", &prior);
        assert!(followup.contains(&"contractors".to_string()));
        assert!(followup.contains(&"vacation".to_string()));
    }

    #[tokio::test]
    async fn small_folder_does_not_dump_unrelated_files_on_general_questions() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("grocery.md"),
            "# Monday Grocery List\nBuy avocados, oats, and espresso beans.",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("taxes.md"),
            "# Tax Notes\nQuarterly estimated filing deadline is April 15.",
        )
        .unwrap();

        let ws_key = dir.path().to_string_lossy().to_string();

        // 1. Unrelated general question -> 0 sources dumped!
        let unrelated = retrieve_folder_context(
            &pool,
            dir.path(),
            &ws_key,
            "Explain binary search complexity",
            &[],
            false,
            false,
        )
        .await;
        assert!(unrelated.sources.is_empty());
        assert_eq!(unrelated.retrieval_mode, "empty");

        // 2. Targeted question -> retrieves ONLY grocery.md, NOT taxes.md!
        let targeted = retrieve_folder_context(
            &pool,
            dir.path(),
            &ws_key,
            "What is on my Monday grocery list?",
            &[],
            false,
            false,
        )
        .await;
        assert_eq!(targeted.sources.len(), 1);
        assert_eq!(targeted.sources[0].path, "grocery.md");

        // 3. Explicit folder overview -> returns full context of the small folder.
        let overview = retrieve_folder_context(
            &pool,
            dir.path(),
            &ws_key,
            "Summarize this folder",
            &[],
            true,
            false,
        )
        .await;
        assert_eq!(overview.sources.len(), 2);
        assert_eq!(overview.retrieval_mode, "full-context");
    }
}
