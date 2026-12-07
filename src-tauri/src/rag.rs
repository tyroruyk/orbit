use std::collections::{HashMap, HashSet};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

const CHUNK_TARGET_CHARS: usize = 1_000;
const CHUNK_MAX_CHARS: usize = 1_400;
const CHUNK_OVERLAP_CHARS: usize = 160;
const RRF_K: f64 = 60.0;
const SMALL_KB_MAX_FILES: usize = 8;
const SMALL_KB_MAX_CHARS: usize = 16_000;
const EMBED_BATCH_SIZE: usize = 32;
const MAX_MANIFEST_FILES: usize = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RagSource {
    pub name: String,
    pub path: String,
    pub excerpt: String,
    pub heading: String,
    pub score: f64,
    pub match_type: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RagRetrievalResult {
    pub sources: Vec<RagSource>,
    pub manifest: Vec<String>,
    pub graph_connections: Vec<String>,
    pub total_kb_files: usize,
    pub readable_kb_files: usize,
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

#[derive(Debug, Clone)]
pub struct RetrievalBudget {
    pub max_sources: usize,
    pub max_context_chars: usize,
}

impl RetrievalBudget {
    pub fn for_mode(mode: &str) -> Self {
        match mode {
            "fast" => Self {
                max_sources: 4,
                max_context_chars: 7_000,
            },
            "deep" => Self {
                max_sources: 10,
                max_context_chars: 22_000,
            },
            _ => Self {
                max_sources: 7,
                max_context_chars: 14_000,
            },
        }
    }
}

#[derive(Debug, Deserialize)]
struct OllamaEmbedResponse {
    #[serde(default)]
    embeddings: Vec<Vec<f32>>,
}

struct KbFileRow {
    name: String,
    path: String,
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

/// Ensures the RAG tables and FTS5 index exist. Safe to run idempotently both
/// in production and in isolated unit tests.
pub async fn ensure_rag_schema(pool: &SqlitePool) -> Result<(), String> {
    let statements = [
        "CREATE TABLE IF NOT EXISTS file_chunks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_path TEXT NOT NULL,
            chunk_index INTEGER NOT NULL,
            heading TEXT NOT NULL DEFAULT '',
            content TEXT NOT NULL,
            char_count INTEGER NOT NULL DEFAULT 0,
            UNIQUE(file_path, chunk_index)
        )",
        "CREATE INDEX IF NOT EXISTS idx_file_chunks_path ON file_chunks (file_path)",
        "CREATE VIRTUAL TABLE IF NOT EXISTS file_chunks_fts USING fts5(
            file_path,
            heading,
            content,
            content='file_chunks',
            content_rowid='id',
            tokenize=\"unicode61 remove_diacritics 2\"
        )",
        "CREATE TABLE IF NOT EXISTS file_chunk_state (
            file_path TEXT PRIMARY KEY,
            content_hash TEXT NOT NULL
        )",
        "CREATE TABLE IF NOT EXISTS chunk_embeddings (
            chunk_id INTEGER NOT NULL,
            model TEXT NOT NULL,
            dims INTEGER NOT NULL,
            vector BLOB NOT NULL,
            PRIMARY KEY (chunk_id, model)
        )",
        "CREATE INDEX IF NOT EXISTS idx_chunk_embeddings_model ON chunk_embeddings (model)",
    ];

    for sql in statements {
        sqlx::query(sql)
            .execute(pool)
            .await
            .map_err(|error| format!("Could not prepare RAG schema: {error}"))?;
    }

    Ok(())
}

fn content_signature(content: &str) -> String {
    // 64-bit FNV-1a combined with byte length avoids re-chunking unchanged files.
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

    let mut pieces = Vec::new();
    let mut current = String::new();

    for line in block.lines() {
        let line_trimmed = line.trim_end();
        if line_trimmed.chars().count() > max_chars {
            if !current.trim().is_empty() {
                pieces.push(current.trim().to_string());
                current.clear();
            }
            // Split very long lines by sentences or word boundaries.
            let mut slice_start = 0;
            let bytes = line_trimmed.as_bytes();
            while slice_start < line_trimmed.len() {
                let mut char_count = 0;
                let mut end = slice_start;
                let mut last_break = None;
                for (offset, ch) in line_trimmed[slice_start..].char_indices() {
                    if ch.is_whitespace() || matches!(ch, '.' | '!' | '?' | ';') {
                        last_break = Some(slice_start + offset + ch.len_utf8());
                    }
                    char_count += 1;
                    end = slice_start + offset + ch.len_utf8();
                    if char_count >= max_chars {
                        break;
                    }
                }
                let split_at = if end < bytes.len() {
                    last_break.filter(|pos| *pos > slice_start).unwrap_or(end)
                } else {
                    end
                };
                let part = line_trimmed[slice_start..split_at].trim();
                if !part.is_empty() {
                    pieces.push(part.to_string());
                }
                slice_start = split_at;
            }
            continue;
        }

        let current_chars = current.chars().count();
        let next_chars = line_trimmed.chars().count();
        if !current.is_empty() && current_chars + 1 + next_chars > max_chars {
            pieces.push(current.trim().to_string());
            current.clear();
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(line_trimmed);
    }

    if !current.trim().is_empty() {
        pieces.push(current.trim().to_string());
    }

    pieces
}

fn trailing_overlap(text: &str, overlap_chars: usize) -> String {
    let total_chars = text.chars().count();
    if total_chars <= overlap_chars {
        return text.trim().to_string();
    }

    let skip = total_chars - overlap_chars;
    let start_byte = text
        .char_indices()
        .nth(skip)
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    let slice = &text[start_byte..];
    // Snap forward to the next whitespace boundary so we don't chop a word in half.
    if let Some(ws_idx) = slice.find(char::is_whitespace) {
        slice[ws_idx..].trim().to_string()
    } else {
        slice.trim().to_string()
    }
}

/// Splits a document into structure-aware overlapping passages while tracking section headings.
pub fn chunk_document(text: &str) -> Vec<DocumentChunk> {
    let normalized = text.replace("\r\n", "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_heading = String::new();
    let mut chunk_heading = String::new();

    let flush_chunk = |chunks: &mut Vec<DocumentChunk>,
                       current: &mut String,
                       heading: &str,
                       next_heading: &str| {
        let body = current.trim().to_string();
        if body.is_empty() {
            current.clear();
            return;
        }
        let overlap = if heading == next_heading {
            trailing_overlap(&body, CHUNK_OVERLAP_CHARS)
        } else {
            String::new()
        };
        let body_len = body.len();
        chunks.push(DocumentChunk {
            chunk_index: chunks.len(),
            heading: heading.to_string(),
            content: body,
        });
        current.clear();
        if !overlap.is_empty() && overlap.len() < body_len {
            current.push_str(&overlap);
        }
    };

    for raw_block in trimmed.split("\n\n") {
        let block = raw_block.trim();
        if block.is_empty() {
            continue;
        }

        if let Some(first_line) = block.lines().next()
            && let Some(detected) = detect_heading_line(first_line)
        {
            if !current.trim().is_empty() && current.chars().count() >= 250 {
                flush_chunk(&mut chunks, &mut current, &chunk_heading, &detected);
            }
            current_heading = detected;
            if current.trim().is_empty() {
                chunk_heading = current_heading.clone();
            }
        }

        for piece in split_oversized_block(block, CHUNK_MAX_CHARS) {
            if current.trim().is_empty() {
                chunk_heading = current_heading.clone();
            }
            let current_chars = current.chars().count();
            let piece_chars = piece.chars().count();
            if !current.trim().is_empty()
                && current_chars + 2 + piece_chars > CHUNK_TARGET_CHARS
                && (current_chars >= 260 || current_chars + 2 + piece_chars > CHUNK_MAX_CHARS)
            {
                flush_chunk(&mut chunks, &mut current, &chunk_heading, &current_heading);
                chunk_heading = current_heading.clone();
            }

            if !current.trim().is_empty() {
                current.push_str("\n\n");
            }
            current.push_str(&piece);
        }
    }

    if !current.trim().is_empty() {
        chunks.push(DocumentChunk {
            chunk_index: chunks.len(),
            heading: chunk_heading,
            content: current.trim().to_string(),
        });
    }

    chunks
}

fn is_stopword(word: &str) -> bool {
    matches!(
        word,
        "a" | "about"
            | "above"
            | "according"
            | "after"
            | "again"
            | "all"
            | "also"
            | "an"
            | "and"
            | "any"
            | "are"
            | "as"
            | "at"
            | "base"
            | "based"
            | "be"
            | "been"
            | "before"
            | "being"
            | "below"
            | "between"
            | "both"
            | "but"
            | "by"
            | "can"
            | "could"
            | "describe"
            | "did"
            | "do"
            | "does"
            | "document"
            | "documents"
            | "during"
            | "each"
            | "else"
            | "explain"
            | "few"
            | "file"
            | "files"
            | "find"
            | "for"
            | "from"
            | "further"
            | "give"
            | "had"
            | "has"
            | "have"
            | "help"
            | "here"
            | "how"
            | "i"
            | "if"
            | "in"
            | "into"
            | "is"
            | "it"
            | "its"
            | "just"
            | "kb"
            | "know"
            | "knowledge"
            | "list"
            | "may"
            | "me"
            | "might"
            | "more"
            | "most"
            | "must"
            | "my"
            | "need"
            | "no"
            | "nor"
            | "not"
            | "now"
            | "of"
            | "on"
            | "once"
            | "only"
            | "or"
            | "other"
            | "our"
            | "own"
            | "please"
            | "same"
            | "shall"
            | "should"
            | "show"
            | "so"
            | "some"
            | "source"
            | "sources"
            | "such"
            | "summarise"
            | "summarize"
            | "summary"
            | "tell"
            | "than"
            | "that"
            | "the"
            | "their"
            | "them"
            | "then"
            | "there"
            | "these"
            | "they"
            | "this"
            | "those"
            | "through"
            | "to"
            | "too"
            | "under"
            | "use"
            | "using"
            | "very"
            | "want"
            | "was"
            | "we"
            | "were"
            | "what"
            | "whats"
            | "when"
            | "where"
            | "which"
            | "while"
            | "who"
            | "whom"
            | "whose"
            | "why"
            | "will"
            | "with"
            | "would"
            | "you"
            | "your"
    )
}

fn is_combining_mark(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F
            | 0x0900..=0x097F
            | 0x0980..=0x09FF
            | 0x0A00..=0x0A7F
            | 0x0A80..=0x0AFF
            | 0x0B00..=0x0B7F
            | 0x0B80..=0x0BFF
            | 0x0C00..=0x0C7F
            | 0x0C80..=0x0CFF
            | 0x0D00..=0x0D7F
    )
}

pub fn tokenize_search_words(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();

    for ch in text.to_lowercase().chars() {
        if ch.is_alphanumeric() || is_combining_mark(ch) {
            current.push(ch);
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }

    tokens
}

pub fn extract_rag_terms(question: &str, prior_user_messages: &[String]) -> Vec<String> {
    let raw_tokens = tokenize_search_words(question);
    let mut terms = Vec::new();
    let mut seen = HashSet::new();

    for token in &raw_tokens {
        if !is_stopword(token) && seen.insert(token.clone()) {
            terms.push(token.clone());
        }
    }

    let has_anaphora = raw_tokens.iter().any(|token| {
        matches!(
            token.as_str(),
            "it" | "its" | "that" | "those" | "this" | "they" | "them" | "their" | "more" | "above"
        )
    });

    // Enrich short or follow-up questions with meaningful terms from recent user turns.
    if (terms.len() <= 2 || has_anaphora) && !prior_user_messages.is_empty() {
        for prior in prior_user_messages.iter().rev().take(2) {
            for token in tokenize_search_words(prior) {
                if !is_stopword(&token) && seen.insert(token.clone()) {
                    terms.push(token);
                    if terms.len() >= 12 {
                        return terms;
                    }
                }
            }
        }
    }

    if terms.is_empty() {
        for token in raw_tokens {
            if seen.insert(token.clone()) {
                terms.push(token);
                if terms.len() >= 8 {
                    break;
                }
            }
        }
    }

    terms.truncate(12);
    terms
}

pub fn build_strict_fts_query(terms: &[String]) -> Option<String> {
    if terms.is_empty() {
        return None;
    }
    Some(
        terms
            .iter()
            .take(5)
            .map(|term| format!("\"{term}\"*"))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

pub fn build_relaxed_fts_query(terms: &[String]) -> Option<String> {
    if terms.is_empty() {
        return None;
    }
    Some(
        terms
            .iter()
            .take(12)
            .map(|term| format!("\"{term}\"*"))
            .collect::<Vec<_>>()
            .join(" OR "),
    )
}

fn normalize_l2(vec: &[f32]) -> Vec<f32> {
    let norm_sq: f32 = vec.iter().map(|v| v * v).sum();
    let norm = norm_sq.sqrt();
    if norm <= 1e-12 {
        return vec.to_vec();
    }
    vec.iter().map(|v| v / norm).collect()
}

fn encode_f32_le(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for value in vec {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn dot_product_le(query_norm: &[f32], blob: &[u8]) -> Option<f64> {
    if blob.len() != query_norm.len() * 4 {
        return None;
    }
    let mut sum = 0.0f64;
    for (q, chunk) in query_norm.iter().zip(blob.chunks_exact(4)) {
        let val = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        sum += f64::from(*q) * f64::from(val);
    }
    Some(sum)
}

async fn sync_kb_chunks(pool: &SqlitePool, kb_files: &[KbFileRow]) -> Result<bool, String> {
    ensure_rag_schema(pool).await?;

    let state_rows = sqlx::query("SELECT file_path, content_hash FROM file_chunk_state")
        .fetch_all(pool)
        .await
        .map_err(|error| format!("Could not read chunk state: {error}"))?;

    let mut existing_hashes: HashMap<String, String> = HashMap::with_capacity(state_rows.len());
    for row in state_rows {
        let path: String = row.try_get("file_path").map_err(|e| e.to_string())?;
        let hash: String = row.try_get("content_hash").map_err(|e| e.to_string())?;
        existing_hashes.insert(path, hash);
    }

    let mut dirty_files = Vec::new();
    for file in kb_files {
        if file.content.trim().is_empty() {
            continue;
        }
        let signature = content_signature(&file.content);
        if existing_hashes.get(&file.path) != Some(&signature) {
            dirty_files.push((file, signature));
        }
    }

    if dirty_files.is_empty() {
        return Ok(false);
    }

    let mut tx = pool
        .begin()
        .await
        .map_err(|error| format!("Could not start chunk sync transaction: {error}"))?;

    sqlx::query("DELETE FROM file_chunks WHERE file_path NOT IN (SELECT path FROM files)")
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    sqlx::query("DELETE FROM file_chunk_state WHERE file_path NOT IN (SELECT path FROM files)")
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;

    for (file, signature) in dirty_files {
        sqlx::query("DELETE FROM file_chunks WHERE file_path = $1")
            .bind(&file.path)
            .execute(&mut *tx)
            .await
            .map_err(|error| error.to_string())?;

        let chunks = chunk_document(&file.content);
        for chunk in chunks {
            sqlx::query(
                "INSERT INTO file_chunks (file_path, chunk_index, heading, content, char_count)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(&file.path)
            .bind(chunk.chunk_index as i64)
            .bind(&chunk.heading)
            .bind(&chunk.content)
            .bind(chunk.content.chars().count() as i64)
            .execute(&mut *tx)
            .await
            .map_err(|error| error.to_string())?;
        }

        sqlx::query(
            "INSERT INTO file_chunk_state (file_path, content_hash) VALUES ($1, $2)
             ON CONFLICT(file_path) DO UPDATE SET content_hash = excluded.content_hash",
        )
        .bind(&file.path)
        .bind(&signature)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    }

    sqlx::query("DELETE FROM chunk_embeddings WHERE chunk_id NOT IN (SELECT id FROM file_chunks)")
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;

    sqlx::query("INSERT INTO file_chunks_fts (file_chunks_fts) VALUES ('rebuild')")
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;

    tx.commit()
        .await
        .map_err(|error| format!("Could not commit chunk sync: {error}"))?;

    Ok(true)
}

async fn request_ollama_embeddings(
    client: &reqwest::Client,
    embedding_model: &str,
    inputs: &[String],
) -> Result<Vec<Vec<f32>>, String> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }

    let response = client
        .post("http://127.0.0.1:11434/api/embed")
        .json(&serde_json::json!({
            "model": embedding_model,
            "input": inputs,
            "keep_alive": "15m",
        }))
        .send()
        .await
        .map_err(|error| format!("Embedding request failed: {error}"))?;

    if !response.status().is_success() {
        return Err(format!("Ollama embed returned HTTP {}", response.status()));
    }

    let parsed = response
        .json::<OllamaEmbedResponse>()
        .await
        .map_err(|error| format!("Could not parse embedding response: {error}"))?;

    if parsed.embeddings.len() != inputs.len() {
        return Err("Embedding count mismatch from Ollama.".into());
    }

    Ok(parsed
        .embeddings
        .into_iter()
        .map(|vec| normalize_l2(&vec))
        .collect())
}

async fn ensure_kb_embeddings(
    pool: &SqlitePool,
    client: &reqwest::Client,
    knowledge_base_id: &str,
    embedding_model: &str,
) -> Result<(), String> {
    let missing_rows = sqlx::query(
        "SELECT fc.id, fc.file_path, fc.heading, fc.content
           FROM file_chunks fc
           JOIN knowledge_base_files kbf ON kbf.file_path = fc.file_path
           LEFT JOIN chunk_embeddings ce
             ON ce.chunk_id = fc.id AND ce.model = $2
          WHERE kbf.knowledge_base_id = $1
            AND ce.chunk_id IS NULL
          ORDER BY fc.id
          LIMIT 256",
    )
    .bind(knowledge_base_id)
    .bind(embedding_model)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;

    if missing_rows.is_empty() {
        return Ok(());
    }

    let mut chunk_ids = Vec::with_capacity(missing_rows.len());
    let mut texts = Vec::with_capacity(missing_rows.len());
    for row in missing_rows {
        let id: i64 = row.try_get("id").map_err(|e| e.to_string())?;
        let path: String = row.try_get("file_path").map_err(|e| e.to_string())?;
        let heading: String = row.try_get("heading").map_err(|e| e.to_string())?;
        let content: String = row.try_get("content").map_err(|e| e.to_string())?;
        let file_name = std::path::Path::new(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&path);
        let formatted = if heading.is_empty() {
            format!("File: {file_name}\n{content}")
        } else {
            format!("File: {file_name} | Section: {heading}\n{content}")
        };
        chunk_ids.push(id);
        texts.push(formatted);
    }

    for (id_batch, text_batch) in chunk_ids
        .chunks(EMBED_BATCH_SIZE)
        .zip(texts.chunks(EMBED_BATCH_SIZE))
    {
        let vectors = request_ollama_embeddings(client, embedding_model, text_batch).await?;
        let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
        for (chunk_id, vector) in id_batch.iter().zip(vectors.iter()) {
            let dims = vector.len() as i64;
            let blob = encode_f32_le(vector);
            sqlx::query(
                "INSERT INTO chunk_embeddings (chunk_id, model, dims, vector)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT(chunk_id, model) DO UPDATE SET dims = excluded.dims, vector = excluded.vector",
            )
            .bind(chunk_id)
            .bind(embedding_model)
            .bind(dims)
            .bind(blob)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        }
        tx.commit().await.map_err(|e| e.to_string())?;
    }

    Ok(())
}

async fn run_fts_chunk_query(
    pool: &SqlitePool,
    knowledge_base_id: &str,
    fts_query: &str,
    limit: i64,
) -> Result<Vec<(i64, String, String, usize, String, String)>, String> {
    let rows = sqlx::query(
        "SELECT fc.id,
                f.name AS file_name,
                fc.file_path,
                fc.chunk_index,
                fc.heading,
                fc.content
           FROM file_chunks_fts
           JOIN file_chunks fc ON fc.id = file_chunks_fts.rowid
           JOIN files f ON f.path = fc.file_path
           JOIN knowledge_base_files kbf ON kbf.file_path = fc.file_path
          WHERE file_chunks_fts MATCH $1
            AND kbf.knowledge_base_id = $2
          ORDER BY bm25(file_chunks_fts, 1.5, 3.0, 1.0)
          LIMIT $3",
    )
    .bind(fts_query)
    .bind(knowledge_base_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|error| format!("FTS chunk search failed: {error}"))?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push((
            row.try_get("id").map_err(|e| e.to_string())?,
            row.try_get("file_name").map_err(|e| e.to_string())?,
            row.try_get("file_path").map_err(|e| e.to_string())?,
            row.try_get::<i64, _>("chunk_index")
                .map_err(|e| e.to_string())? as usize,
            row.try_get("heading").map_err(|e| e.to_string())?,
            row.try_get("content").map_err(|e| e.to_string())?,
        ));
    }
    Ok(out)
}

fn merge_adjacent_content(left: &str, right: &str) -> String {
    let left_trimmed = left.trim_end();
    let right_trimmed = right.trim_start();
    if left_trimmed.is_empty() {
        return right_trimmed.to_string();
    }
    if right_trimmed.is_empty() {
        return left_trimmed.to_string();
    }

    // Deduplicate chunk overlap if the tail of `left` matches the head of `right`.
    let max_overlap = left_trimmed.len().min(right_trimmed.len()).min(240);
    for len in (24..=max_overlap).rev() {
        let start = left_trimmed.len() - len;
        if left_trimmed.is_char_boundary(start) && right_trimmed.is_char_boundary(len) {
            let suffix = &left_trimmed[start..];
            if right_trimmed.starts_with(suffix) {
                let tail = right_trimmed[len..].trim_start();
                if tail.is_empty() {
                    return left_trimmed.to_string();
                }
                return format!("{left_trimmed}\n\n{tail}");
            }
        }
    }

    format!("{left_trimmed}\n\n{right_trimmed}")
}

fn select_and_merge_candidates(
    mut candidates: Vec<ChunkCandidate>,
    budget: &RetrievalBudget,
    use_semantic: bool,
) -> Vec<RagSource> {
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

        // Try merging with an already-selected adjacent chunk from the same file.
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
            if total_chars + delta <= budget.max_context_chars {
                existing.content = merged;
                existing.chunk_index = existing.chunk_index.min(candidate.chunk_index);
                existing.has_lexical |= candidate.has_lexical;
                existing.has_semantic |= candidate.has_semantic;
                existing.rrf_score = existing.rrf_score.max(candidate.rrf_score);
                total_chars += delta;
                continue;
            }
        }

        if chosen.len() >= budget.max_sources || file_count >= max_per_file {
            continue;
        }
        if !chosen.is_empty() && total_chars + candidate.content.len() > budget.max_context_chars {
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
                _ if use_semantic => "lexical",
                _ => "lexical",
            };
            RagSource {
                name: item.file_name,
                path: item.file_path,
                excerpt: item.content,
                heading: item.heading,
                score: item.rrf_score,
                match_type: match_type.to_string(),
            }
        })
        .collect()
}

pub async fn retrieve_knowledge_base_context(
    pool: &SqlitePool,
    client: &reqwest::Client,
    knowledge_base_id: &str,
    question: &str,
    prior_user_messages: &[String],
    overview_requested: bool,
    embedding_model: Option<&str>,
    response_mode: &str,
) -> Result<RagRetrievalResult, String> {
    let started = Instant::now();
    let budget = RetrievalBudget::for_mode(response_mode);

    let rows = sqlx::query(
        "SELECT f.name, f.path, f.content
           FROM knowledge_base_files kbf
           JOIN files f ON f.path = kbf.file_path
          WHERE kbf.knowledge_base_id = $1
          ORDER BY f.name COLLATE NOCASE, f.path",
    )
    .bind(knowledge_base_id)
    .fetch_all(pool)
    .await
    .map_err(|error| format!("Could not load knowledge base files: {error}"))?;

    let mut kb_files = Vec::with_capacity(rows.len());
    for row in rows {
        kb_files.push(KbFileRow {
            name: row.try_get("name").map_err(|e| e.to_string())?,
            path: row.try_get("path").map_err(|e| e.to_string())?,
            content: row.try_get("content").map_err(|e| e.to_string())?,
        });
    }

    let total_kb_files = kb_files.len();
    let manifest: Vec<String> = kb_files
        .iter()
        .take(MAX_MANIFEST_FILES)
        .map(|f| f.name.clone())
        .collect();
    let readable_files: Vec<&KbFileRow> = kb_files
        .iter()
        .filter(|f| !f.content.trim().is_empty())
        .collect();
    let readable_kb_files = readable_files.len();

    if readable_kb_files == 0 {
        return Ok(RagRetrievalResult {
            sources: Vec::new(),
            manifest,
            graph_connections: Vec::new(),
            total_kb_files,
            readable_kb_files: 0,
            retrieval_mode: "empty".into(),
            embedding_model: None,
            retrieval_ms: started.elapsed().as_millis() as u64,
        });
    }

    // Small-KB Full-Context Fast Path: skip lossy chunk retrieval when everything fits cleanly.
    let total_readable_chars: usize = readable_files.iter().map(|f| f.content.len()).sum();
    if readable_kb_files <= SMALL_KB_MAX_FILES
        && total_readable_chars <= SMALL_KB_MAX_CHARS.min(budget.max_context_chars)
    {
        let terms = extract_rag_terms(question, prior_user_messages);
        let graph_connections =
            crate::graph::expand_query_via_graph(pool, knowledge_base_id, &terms)
                .await
                .map(|exp| exp.bridge_paths)
                .unwrap_or_default();

        let sources = readable_files
            .into_iter()
            .map(|f| RagSource {
                name: f.name.clone(),
                path: f.path.clone(),
                excerpt: f.content.trim().to_string(),
                heading: String::new(),
                score: 1.0,
                match_type: "full-file".into(),
            })
            .collect();
        return Ok(RagRetrievalResult {
            sources,
            manifest,
            graph_connections,
            total_kb_files,
            readable_kb_files,
            retrieval_mode: "full-context".into(),
            embedding_model: None,
            retrieval_ms: started.elapsed().as_millis() as u64,
        });
    }

    sync_kb_chunks(pool, &kb_files).await?;

    // Overview path: evenly sample lead chunks across the KB's files.
    if overview_requested {
        let sampled_rows = sqlx::query(
            "WITH lead_chunks AS (
                SELECT f.name AS file_name,
                       fc.file_path,
                       fc.heading,
                       fc.content,
                       ROW_NUMBER() OVER (ORDER BY f.name COLLATE NOCASE, fc.file_path) AS ordinal,
                       COUNT(*) OVER () AS source_count
                  FROM file_chunks fc
                  JOIN files f ON f.path = fc.file_path
                  JOIN knowledge_base_files kbf ON kbf.file_path = fc.file_path
                 WHERE kbf.knowledge_base_id = $1
                   AND fc.chunk_index = 0
             ),
             bucketed AS (
                SELECT *,
                       CAST(((ordinal - 1) * $2) / source_count AS INTEGER) AS bucket
                  FROM lead_chunks
             ),
             picked AS (
                SELECT *,
                       ROW_NUMBER() OVER (PARTITION BY bucket ORDER BY ordinal) AS bucket_rank
                  FROM bucketed
             )
             SELECT file_name, file_path, heading, content
               FROM picked
              WHERE bucket_rank = 1
              ORDER BY ordinal
              LIMIT $2",
        )
        .bind(knowledge_base_id)
        .bind(budget.max_sources as i64)
        .fetch_all(pool)
        .await
        .map_err(|error| error.to_string())?;

        let mut sources = Vec::new();
        let mut used_chars = 0usize;
        for row in sampled_rows {
            let content: String = row.try_get("content").map_err(|e| e.to_string())?;
            if !sources.is_empty() && used_chars + content.len() > budget.max_context_chars {
                break;
            }
            used_chars += content.len();
            sources.push(RagSource {
                name: row.try_get("file_name").map_err(|e| e.to_string())?,
                path: row.try_get("file_path").map_err(|e| e.to_string())?,
                excerpt: content,
                heading: row.try_get("heading").map_err(|e| e.to_string())?,
                score: 1.0,
                match_type: "overview".into(),
            });
        }

        return Ok(RagRetrievalResult {
            sources,
            manifest,
            graph_connections: Vec::new(),
            total_kb_files,
            readable_kb_files,
            retrieval_mode: "overview".into(),
            embedding_model: None,
            retrieval_ms: started.elapsed().as_millis() as u64,
        });
    }

    let terms = extract_rag_terms(question, prior_user_messages);
    let graph_expansion = crate::graph::expand_query_via_graph(pool, knowledge_base_id, &terms)
        .await
        .unwrap_or_default();
    let mut candidate_map: HashMap<i64, ChunkCandidate> = HashMap::new();

    let mut add_lexical_hits = |hits: Vec<(i64, String, String, usize, String, String)>,
                                weight: f64| {
        for (rank, (id, file_name, file_path, chunk_index, heading, content)) in
            hits.into_iter().enumerate()
        {
            let rrf = weight / (RRF_K + (rank + 1) as f64);
            let name_lower = file_name.to_lowercase();
            let filename_bonus = terms
                .iter()
                .filter(|term| term.len() >= 3 && name_lower.contains(term.as_str()))
                .count() as f64
                * 0.015;

            candidate_map
                .entry(id)
                .and_modify(|entry| {
                    entry.rrf_score += rrf;
                    entry.has_lexical = true;
                })
                .or_insert(ChunkCandidate {
                    file_name,
                    file_path,
                    chunk_index,
                    heading,
                    content,
                    rrf_score: rrf + filename_bonus,
                    has_lexical: true,
                    has_semantic: false,
                });
        }
    };

    if let Some(strict_query) = build_strict_fts_query(&terms) {
        let hits = run_fts_chunk_query(pool, knowledge_base_id, &strict_query, 24).await?;
        add_lexical_hits(hits, 1.0);
    }

    if terms.len() > 1
        && let Some(relaxed_query) = build_relaxed_fts_query(&terms)
    {
        let hits = run_fts_chunk_query(pool, knowledge_base_id, &relaxed_query, 36).await?;
        add_lexical_hits(hits, 0.85);
    }

    // GraphRAG multi-hop bridge search: pull chunks connected through 1-hop graph neighbors.
    if !graph_expansion.bridge_terms.is_empty() {
        let mut bridge_tokens = Vec::new();
        for concept in &graph_expansion.bridge_terms {
            bridge_tokens.extend(tokenize_search_words(concept));
        }
        if let Some(bridge_query) = build_relaxed_fts_query(&bridge_tokens) {
            let hits = run_fts_chunk_query(pool, knowledge_base_id, &bridge_query, 18).await?;
            add_lexical_hits(hits, 0.65);
        }
    }

    for candidate in candidate_map.values_mut() {
        if let Some(graph_weight) = graph_expansion.boost_file_paths.get(&candidate.file_path) {
            candidate.rrf_score += 0.012 * graph_weight.min(3.0);
        }
    }

    // Filename match fallback: if user references a filename explicitly, surface its lead chunk.
    for file in &readable_files {
        let lower_name = file.name.to_lowercase();
        let name_hits = terms
            .iter()
            .filter(|term| term.len() >= 3 && lower_name.contains(term.as_str()))
            .count();
        if name_hits > 0 {
            let lead_rows = sqlx::query(
                "SELECT id, chunk_index, heading, content
                   FROM file_chunks
                  WHERE file_path = $1
                  ORDER BY chunk_index
                  LIMIT 2",
            )
            .bind(&file.path)
            .fetch_all(pool)
            .await
            .map_err(|e| e.to_string())?;
            for row in lead_rows {
                let id: i64 = row.try_get("id").map_err(|e| e.to_string())?;
                let chunk_index: i64 = row.try_get("chunk_index").map_err(|e| e.to_string())?;
                let heading: String = row.try_get("heading").map_err(|e| e.to_string())?;
                let content: String = row.try_get("content").map_err(|e| e.to_string())?;
                let bonus = 0.02 * name_hits as f64;
                candidate_map
                    .entry(id)
                    .and_modify(|entry| {
                        entry.rrf_score += bonus;
                        entry.has_lexical = true;
                    })
                    .or_insert(ChunkCandidate {
                        file_name: file.name.clone(),
                        file_path: file.path.clone(),
                        chunk_index: chunk_index as usize,
                        heading,
                        content,
                        rrf_score: bonus,
                        has_lexical: true,
                        has_semantic: false,
                    });
            }
        }
    }

    // Optional Semantic Vector Retrieval via Ollama /api/embed (gracefully skipped if unavailable).
    let mut active_embedding_model: Option<String> = None;
    if let Some(model_name) = embedding_model.filter(|m| !m.trim().is_empty()) {
        let embed_query = if let Some(prev) = prior_user_messages.last()
            && question.split_whitespace().count() <= 8
        {
            format!("{prev}\n{question}")
        } else {
            question.to_string()
        };

        if ensure_kb_embeddings(pool, client, knowledge_base_id, model_name)
            .await
            .is_ok()
            && let Ok(mut query_vecs) =
                request_ollama_embeddings(client, model_name, &[embed_query]).await
            && let Some(query_vec) = query_vecs.pop()
        {
            active_embedding_model = Some(model_name.to_string());
            let vec_rows = sqlx::query(
                "SELECT fc.id,
                        f.name AS file_name,
                        fc.file_path,
                        fc.chunk_index,
                        fc.heading,
                        fc.content,
                        ce.vector
                   FROM chunk_embeddings ce
                   JOIN file_chunks fc ON fc.id = ce.chunk_id
                   JOIN files f ON f.path = fc.file_path
                   JOIN knowledge_base_files kbf ON kbf.file_path = fc.file_path
                  WHERE kbf.knowledge_base_id = $1
                    AND ce.model = $2",
            )
            .bind(knowledge_base_id)
            .bind(model_name)
            .fetch_all(pool)
            .await
            .map_err(|e| e.to_string())?;

            let mut scored = Vec::new();
            for row in vec_rows {
                let blob: Vec<u8> = row.try_get("vector").map_err(|e| e.to_string())?;
                if let Some(sim) = dot_product_le(&query_vec, &blob)
                    && sim > 0.22
                {
                    scored.push((
                        sim,
                        row.try_get::<i64, _>("id").map_err(|e| e.to_string())?,
                        row.try_get::<String, _>("file_name")
                            .map_err(|e| e.to_string())?,
                        row.try_get::<String, _>("file_path")
                            .map_err(|e| e.to_string())?,
                        row.try_get::<i64, _>("chunk_index")
                            .map_err(|e| e.to_string())? as usize,
                        row.try_get::<String, _>("heading")
                            .map_err(|e| e.to_string())?,
                        row.try_get::<String, _>("content")
                            .map_err(|e| e.to_string())?,
                    ));
                }
            }
            scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            for (rank, (_sim, id, file_name, file_path, chunk_index, heading, content)) in
                scored.into_iter().take(36).enumerate()
            {
                let rrf = 1.35 / (RRF_K + (rank + 1) as f64);
                candidate_map
                    .entry(id)
                    .and_modify(|entry| {
                        entry.rrf_score += rrf;
                        entry.has_semantic = true;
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

    let mut sources = select_and_merge_candidates(
        candidate_map.into_values().collect(),
        &budget,
        active_embedding_model.is_some(),
    );

    let retrieval_mode = if sources.is_empty() {
        // Fallback: supply lead passages so the model knows what is actually in the KB.
        let lead_rows = sqlx::query(
            "SELECT f.name AS file_name, fc.file_path, fc.heading, fc.content
               FROM file_chunks fc
               JOIN files f ON f.path = fc.file_path
               JOIN knowledge_base_files kbf ON kbf.file_path = fc.file_path
              WHERE kbf.knowledge_base_id = $1
                AND fc.chunk_index = 0
              ORDER BY f.name COLLATE NOCASE, fc.file_path
              LIMIT 4",
        )
        .bind(knowledge_base_id)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?;

        for row in lead_rows {
            sources.push(RagSource {
                name: row.try_get("file_name").map_err(|e| e.to_string())?,
                path: row.try_get("file_path").map_err(|e| e.to_string())?,
                excerpt: row.try_get("content").map_err(|e| e.to_string())?,
                heading: row.try_get("heading").map_err(|e| e.to_string())?,
                score: 0.0,
                match_type: "manifest-lead".into(),
            });
        }
        "fallback-lead"
    } else if active_embedding_model.is_some() {
        "hybrid"
    } else {
        "lexical"
    };

    Ok(RagRetrievalResult {
        sources,
        manifest,
        graph_connections: graph_expansion.bridge_paths,
        total_kb_files,
        readable_kb_files,
        retrieval_mode: retrieval_mode.to_string(),
        embedding_model: active_embedding_model,
        retrieval_ms: started.elapsed().as_millis() as u64,
    })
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

pub fn is_embedding_only_model(model: &str) -> bool {
    let lower = model.to_lowercase();
    lower.contains("embed")
        || lower.starts_with("all-minilm")
        || lower.starts_with("bge-")
        || lower.starts_with("snowflake-arctic-embed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for stmt in [
            "CREATE TABLE files (path TEXT PRIMARY KEY, name TEXT NOT NULL, extension TEXT NOT NULL, size INTEGER NOT NULL, content TEXT NOT NULL DEFAULT '')",
            "CREATE TABLE knowledge_bases (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE)",
            "CREATE TABLE knowledge_base_files (knowledge_base_id TEXT NOT NULL, file_path TEXT NOT NULL, PRIMARY KEY (knowledge_base_id, file_path))",
        ] {
            sqlx::query(stmt).execute(&pool).await.unwrap();
        }
        ensure_rag_schema(&pool).await.unwrap();
        pool
    }

    #[test]
    fn chunks_preserve_headings_and_overlap() {
        let doc = format!(
            "# Photosynthesis\n\n{}\n\n## Light Reactions\n\n{}",
            "Chloroplasts capture photons to split water molecules. ".repeat(24),
            "ATP synthase produces ATP across the thylakoid membrane. ".repeat(24),
        );
        let chunks = chunk_document(&doc);
        assert!(chunks.len() >= 2);
        assert_eq!(chunks[0].heading, "Photosynthesis");
        assert!(chunks.iter().any(|c| c.heading == "Light Reactions"));
    }

    #[test]
    fn extracts_meaningful_terms_and_expands_followups() {
        let terms = extract_rag_terms(
            "Could you please explain what the deadline for Project Alpha is?",
            &[],
        );
        assert_eq!(terms, vec!["deadline", "project", "alpha"]);

        let expanded = extract_rag_terms(
            "What about its budget?",
            &["Tell me about Project Alpha timeline".into()],
        );
        assert!(expanded.contains(&"budget".to_string()));
        assert!(expanded.contains(&"project".to_string()));
        assert!(expanded.contains(&"alpha".to_string()));
    }

    #[test]
    fn merges_adjacent_chunks_without_duplicating_overlap() {
        let left = "First paragraph here.\n\nShared overlap sentence that spans across the boundary cleanly.";
        let right = "Shared overlap sentence that spans across the boundary cleanly.\n\nSecond paragraph continues.";
        let merged = merge_adjacent_content(left, right);
        assert_eq!(
            merged,
            "First paragraph here.\n\nShared overlap sentence that spans across the boundary cleanly.\n\nSecond paragraph continues."
        );
    }

    #[test]
    fn picks_best_embedding_model_and_classifies_embedders() {
        let models = vec![
            "llama3.2:latest".to_string(),
            "mxbai-embed-large:latest".to_string(),
            "nomic-embed-text:latest".to_string(),
        ];
        assert_eq!(
            pick_best_embedding_model(&models).as_deref(),
            Some("nomic-embed-text:latest")
        );
        assert!(is_embedding_only_model("nomic-embed-text:latest"));
        assert!(!is_embedding_only_model("qwen3:8b"));
    }

    #[test]
    fn retrieves_relevant_chunks_even_with_conversational_questions() {
        tauri::async_runtime::block_on(async {
            let pool = test_pool().await;
            sqlx::query("INSERT INTO knowledge_bases (id, name) VALUES ('kb1', 'Course Notes')")
                .execute(&pool)
                .await
                .unwrap();

            // Make total text > 16KB so chunk retrieval path is exercised instead of full-context fast path.
            let filler = "General background prose about unrelated history topics. ".repeat(350);
            let target_doc = format!(
                "# Exam Policy\n\nThe midterm exam is scheduled for October 18 in Hall B.\n\n{filler}"
            );
            sqlx::query(
                "INSERT INTO files (path, name, extension, size, content) VALUES
                 ('/docs/syllabus.md', 'syllabus.md', 'md', 20000, $1),
                 ('/docs/lab1.txt', 'lab1.txt', 'txt', 1000, 'Lab 1 covers titration curves and pH meters.')",
            )
            .bind(&target_doc)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO knowledge_base_files (knowledge_base_id, file_path) VALUES
                 ('kb1', '/docs/syllabus.md'),
                 ('kb1', '/docs/lab1.txt')",
            )
            .execute(&pool)
            .await
            .unwrap();

            let client = reqwest::Client::new();
            let result = retrieve_knowledge_base_context(
                &pool,
                &client,
                "kb1",
                "Could you tell me when the midterm exam is?",
                &[],
                false,
                None,
                "balanced",
            )
            .await
            .unwrap();

            assert_eq!(result.retrieval_mode, "lexical");
            assert!(!result.sources.is_empty());
            assert_eq!(result.sources[0].name, "syllabus.md");
            assert!(result.sources[0].excerpt.contains("October 18"));
        });
    }

    #[test]
    fn small_kb_uses_full_context_fast_path() {
        tauri::async_runtime::block_on(async {
            let pool = test_pool().await;
            sqlx::query("INSERT INTO knowledge_bases (id, name) VALUES ('kb2', 'Quick Brief')")
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO files (path, name, extension, size, content) VALUES
                 ('/docs/a.md', 'a.md', 'md', 100, 'Alpha protocol uses port 9090.')",
            )
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO knowledge_base_files (knowledge_base_id, file_path) VALUES ('kb2', '/docs/a.md')",
            )
            .execute(&pool)
            .await
            .unwrap();

            let client = reqwest::Client::new();
            let result = retrieve_knowledge_base_context(
                &pool,
                &client,
                "kb2",
                "Which port?",
                &[],
                false,
                None,
                "balanced",
            )
            .await
            .unwrap();

            assert_eq!(result.retrieval_mode, "full-context");
            assert_eq!(result.sources.len(), 1);
            assert_eq!(result.sources[0].match_type, "full-file");
            assert!(result.sources[0].excerpt.contains("9090"));
        });
    }
}
