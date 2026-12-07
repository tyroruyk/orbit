use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

const MAX_CONCEPTS_PER_SCOPE: usize = 72;
const MAX_CONCEPT_EDGES: usize = 160;
const MAX_ENRICH_CHUNKS: usize = 10;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNode {
    pub node_key: String,
    pub kind: String,
    pub label: String,
    pub file_path: Option<String>,
    pub weight: f64,
    pub degree: usize,
    pub ai_enriched: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdge {
    pub source_key: String,
    pub target_key: String,
    pub relation: String,
    pub weight: f64,
    pub evidence_path: Option<String>,
    pub ai_generated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphData {
    pub scope_id: String,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub file_count: usize,
    pub concept_count: usize,
    pub ai_edge_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNeighbor {
    pub node_key: String,
    pub kind: String,
    pub label: String,
    pub relation: String,
    pub weight: f64,
    pub ai_generated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEvidence {
    pub file_name: String,
    pub file_path: String,
    pub heading: String,
    pub excerpt: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNodeDetails {
    pub node: GraphNode,
    pub neighbors: Vec<GraphNeighbor>,
    pub evidence: Vec<GraphEvidence>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEnrichResult {
    pub added_triples: usize,
    pub graph: GraphData,
}

#[derive(Debug, Default)]
pub struct GraphExpansion {
    pub bridge_terms: Vec<String>,
    pub bridge_paths: Vec<String>,
    pub boost_file_paths: HashMap<String, f64>,
}

#[derive(Debug, Deserialize)]
struct TriplePayload {
    #[serde(default)]
    triples: Vec<RawTriple>,
}

#[derive(Debug, Deserialize)]
struct RawTriple {
    #[serde(default)]
    source: String,
    #[serde(default)]
    relation: String,
    #[serde(default)]
    target: String,
}

#[derive(Debug, Deserialize)]
struct OllamaChatJsonResponse {
    #[serde(default)]
    message: Option<OllamaChatJsonMessage>,
}

#[derive(Debug, Deserialize)]
struct OllamaChatJsonMessage {
    #[serde(default)]
    content: String,
}

pub async fn ensure_graph_schema(pool: &SqlitePool) -> Result<(), String> {
    let statements = [
        "CREATE TABLE IF NOT EXISTS kg_nodes (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            scope_id TEXT NOT NULL,
            node_key TEXT NOT NULL,
            kind TEXT NOT NULL,
            label TEXT NOT NULL,
            file_path TEXT,
            weight REAL NOT NULL DEFAULT 1.0,
            ai_enriched INTEGER NOT NULL DEFAULT 0,
            UNIQUE(scope_id, node_key)
        )",
        "CREATE INDEX IF NOT EXISTS idx_kg_nodes_scope ON kg_nodes (scope_id)",
        "CREATE TABLE IF NOT EXISTS kg_edges (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            scope_id TEXT NOT NULL,
            source_key TEXT NOT NULL,
            target_key TEXT NOT NULL,
            relation TEXT NOT NULL,
            weight REAL NOT NULL DEFAULT 1.0,
            evidence_path TEXT,
            ai_generated INTEGER NOT NULL DEFAULT 0,
            UNIQUE(scope_id, source_key, target_key, relation)
        )",
        "CREATE INDEX IF NOT EXISTS idx_kg_edges_scope ON kg_edges (scope_id)",
        "CREATE TABLE IF NOT EXISTS kg_scope_state (
            scope_id TEXT PRIMARY KEY,
            fingerprint TEXT NOT NULL
        )",
    ];

    for sql in statements {
        sqlx::query(sql)
            .execute(pool)
            .await
            .map_err(|error| format!("Could not prepare Knowledge Graph schema: {error}"))?;
    }
    Ok(())
}

fn is_generic_sentence_word(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "a" | "an"
            | "the"
            | "this"
            | "that"
            | "these"
            | "those"
            | "it"
            | "its"
            | "they"
            | "their"
            | "we"
            | "our"
            | "you"
            | "your"
            | "he"
            | "she"
            | "his"
            | "her"
            | "in"
            | "on"
            | "at"
            | "to"
            | "for"
            | "of"
            | "by"
            | "with"
            | "from"
            | "into"
            | "about"
            | "as"
            | "is"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "being"
            | "have"
            | "has"
            | "had"
            | "do"
            | "does"
            | "did"
            | "can"
            | "could"
            | "will"
            | "would"
            | "should"
            | "may"
            | "might"
            | "must"
            | "if"
            | "when"
            | "where"
            | "while"
            | "what"
            | "which"
            | "who"
            | "why"
            | "how"
            | "and"
            | "or"
            | "but"
            | "not"
            | "no"
            | "yes"
            | "all"
            | "any"
            | "each"
            | "every"
            | "some"
            | "many"
            | "more"
            | "most"
            | "other"
            | "such"
            | "only"
            | "also"
            | "then"
            | "than"
            | "here"
            | "there"
            | "however"
            | "therefore"
            | "moreover"
            | "furthermore"
            | "meanwhile"
            | "additionally"
            | "note"
            | "notes"
            | "example"
            | "examples"
            | "section"
            | "chapter"
            | "page"
            | "slide"
            | "table"
            | "figure"
            | "summary"
            | "overview"
            | "introduction"
            | "conclusion"
            | "appendix"
            | "true"
            | "false"
            | "null"
            | "none"
            | "january"
            | "february"
            | "march"
            | "april"
            | "june"
            | "july"
            | "august"
            | "september"
            | "october"
            | "november"
            | "december"
            | "monday"
            | "tuesday"
            | "wednesday"
            | "thursday"
            | "friday"
            | "saturday"
            | "sunday"
    )
}

fn clean_phrase_token(token: &str) -> &str {
    token.trim_matches(|ch: char| !ch.is_alphanumeric() && ch != '-' && ch != '_' && ch != '+')
}

fn is_acronym_token(token: &str) -> bool {
    token.len() >= 2
        && token.len() <= 10
        && token.chars().any(|c| c.is_ascii_uppercase())
        && token
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
}

fn is_title_word(token: &str) -> bool {
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_uppercase()
        && token.chars().count() >= 2
        && chars.any(|c| c.is_lowercase() || c.is_ascii_digit())
}

fn is_code_identifier(token: &str) -> bool {
    if token.len() < 4 || token.len() > 36 {
        return false;
    }
    let has_underscore = token.contains('_') && token.chars().any(|c| c.is_alphabetic());
    let has_inner_upper = token.chars().skip(1).any(|c| c.is_ascii_uppercase())
        && token.chars().any(|c| c.is_ascii_lowercase());
    (has_underscore || has_inner_upper)
        && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Extracts salient domain concepts, named phrases, headings, and acronyms from a passage.
pub fn extract_concepts_from_text(text: &str, heading: &str) -> Vec<(String, String, f64)> {
    let mut counts: HashMap<String, (String, f64)> = HashMap::new();

    let mut record = |label: &str, boost: f64| {
        let trimmed = label.trim();
        if trimmed.chars().count() < 2 || trimmed.chars().count() > 48 {
            return;
        }
        let lower = trimmed.to_lowercase();
        if is_generic_sentence_word(&lower) {
            return;
        }
        if lower
            .chars()
            .all(|c| c.is_ascii_digit() || c == '-' || c == '.')
        {
            return;
        }
        counts
            .entry(lower)
            .and_modify(|entry| {
                entry.1 += boost;
                // Prefer mixed-case / TitleCase display label over all-lowercase.
                if entry.0 == entry.0.to_lowercase() && trimmed != trimmed.to_lowercase() {
                    entry.0 = trimmed.to_string();
                }
            })
            .or_insert_with(|| (trimmed.to_string(), boost));
    };

    if !heading.trim().is_empty() {
        let h_clean = heading.trim();
        if h_clean.split_whitespace().count() <= 5 && !is_generic_sentence_word(h_clean) {
            record(h_clean, 2.4);
        }
    }

    let raw_words: Vec<&str> = text.split_whitespace().collect();
    let mut i = 0;
    while i < raw_words.len() {
        let w = clean_phrase_token(raw_words[i]);
        if w.is_empty() {
            i += 1;
            continue;
        }

        if is_acronym_token(w) && !is_generic_sentence_word(w) {
            record(w, 1.3);
        } else if is_code_identifier(w) {
            record(w, 1.2);
        }

        // Extract 1..3 word TitleCase named phrases (e.g. "Project Orion", "ATP Synthase").
        if (is_title_word(w) || is_acronym_token(w)) && !is_generic_sentence_word(w) {
            let mut phrase_parts = vec![w];
            let mut j = i + 1;
            while j < raw_words.len() && phrase_parts.len() < 3 {
                // Stop phrase across sentence punctuation.
                if raw_words[j - 1].ends_with(['.', '!', '?', ';', ':']) {
                    break;
                }
                let next = clean_phrase_token(raw_words[j]);
                if (is_title_word(next) || is_acronym_token(next))
                    && !is_generic_sentence_word(next)
                {
                    phrase_parts.push(next);
                    j += 1;
                } else {
                    break;
                }
            }
            let phrase = phrase_parts.join(" ");
            if phrase_parts.len() >= 2 {
                record(&phrase, 1.8);
                i = j;
                continue;
            } else if w.chars().count() >= 3 {
                record(&phrase, 0.9);
            }
        }

        i += 1;
    }

    // Fallback keyword extraction for lowercase technical/plain documents.
    let mut freq: HashMap<String, usize> = HashMap::new();
    for raw in &raw_words {
        let w = clean_phrase_token(raw).to_lowercase();
        if w.chars().count() >= 5
            && !is_generic_sentence_word(&w)
            && w.chars().all(|c| c.is_alphabetic() || c == '-')
        {
            *freq.entry(w).or_insert(0) += 1;
        }
    }
    for (word, count) in freq {
        if count >= 2 {
            record(&word, (count as f64).min(4.0) * 0.45);
        }
    }

    counts
        .into_iter()
        .map(|(key, (label, score))| (key, label, score))
        .collect()
}

fn scope_fingerprint(files: &[(String, String, String)]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for (name, path, content) in files {
        for byte in name
            .as_bytes()
            .iter()
            .chain(path.as_bytes())
            .chain(content.len().to_le_bytes().iter())
        {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    format!("{hash:016x}:{}", files.len())
}

pub async fn sync_scope_graph(pool: &SqlitePool, scope_id: &str) -> Result<bool, String> {
    ensure_graph_schema(pool).await?;

    let file_rows = if scope_id == "__all__" {
        sqlx::query(
            "SELECT name, path, content
               FROM files
              WHERE content != ''
              ORDER BY name COLLATE NOCASE, path
              LIMIT 400",
        )
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?
    } else {
        sqlx::query(
            "SELECT f.name, f.path, f.content
               FROM knowledge_base_files kbf
               JOIN files f ON f.path = kbf.file_path
              WHERE kbf.knowledge_base_id = $1
                AND f.content != ''
              ORDER BY f.name COLLATE NOCASE, f.path",
        )
        .bind(scope_id)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?
    };

    let mut files = Vec::with_capacity(file_rows.len());
    for row in file_rows {
        files.push((
            row.try_get::<String, _>("name")
                .map_err(|e| e.to_string())?,
            row.try_get::<String, _>("path")
                .map_err(|e| e.to_string())?,
            row.try_get::<String, _>("content")
                .map_err(|e| e.to_string())?,
        ));
    }

    let fingerprint = scope_fingerprint(&files);
    let existing_fp = sqlx::query_scalar::<_, String>(
        "SELECT fingerprint FROM kg_scope_state WHERE scope_id = $1",
    )
    .bind(scope_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;

    if existing_fp.as_deref() == Some(fingerprint.as_str()) {
        return Ok(false);
    }

    // Extract concepts per file and per chunk-sized block (using file_chunks if present, else chunk_document).
    struct ConceptStats {
        label: String,
        total_score: f64,
        file_scores: HashMap<String, f64>,
    }

    let mut concepts: HashMap<String, ConceptStats> = HashMap::new();
    let mut co_occurrence: HashMap<(String, String), (f64, String)> = HashMap::new();

    for (_name, path, content) in &files {
        let chunk_rows = sqlx::query(
            "SELECT heading, content FROM file_chunks WHERE file_path = $1 ORDER BY chunk_index",
        )
        .bind(path)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?;

        let passages: Vec<(String, String)> = if chunk_rows.is_empty() {
            crate::rag::chunk_document(content)
                .into_iter()
                .map(|c| (c.heading, c.content))
                .collect()
        } else {
            chunk_rows
                .into_iter()
                .map(|r| {
                    (
                        r.try_get::<String, _>("heading").unwrap_or_default(),
                        r.try_get::<String, _>("content").unwrap_or_default(),
                    )
                })
                .collect()
        };

        for (heading, passage) in passages {
            let extracted = extract_concepts_from_text(&passage, &heading);
            let mut passage_keys = Vec::new();
            for (key, label, score) in extracted {
                let entry = concepts.entry(key.clone()).or_insert_with(|| ConceptStats {
                    label: label.clone(),
                    total_score: 0.0,
                    file_scores: HashMap::new(),
                });
                entry.total_score += score;
                if entry.label == entry.label.to_lowercase() && label != label.to_lowercase() {
                    entry.label = label;
                }
                *entry.file_scores.entry(path.clone()).or_insert(0.0) += score;
                passage_keys.push((key, score));
            }

            // Limit pairwise edges within one chunk to top 10 concepts in that chunk.
            passage_keys.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            passage_keys.truncate(10);
            for a_idx in 0..passage_keys.len() {
                for b_idx in (a_idx + 1)..passage_keys.len() {
                    let (k1, k2) = if passage_keys[a_idx].0 <= passage_keys[b_idx].0 {
                        (passage_keys[a_idx].0.clone(), passage_keys[b_idx].0.clone())
                    } else {
                        (passage_keys[b_idx].0.clone(), passage_keys[a_idx].0.clone())
                    };
                    if k1 != k2 {
                        co_occurrence
                            .entry((k1, k2))
                            .and_modify(|e| e.0 += 1.0)
                            .or_insert_with(|| (1.0, path.clone()));
                    }
                }
            }
        }
    }

    // Rank concepts by cross-file reach and salience.
    let mut ranked_concepts: Vec<(String, ConceptStats, f64)> = concepts
        .into_iter()
        .map(|(key, stats)| {
            let file_spread = stats.file_scores.len() as f64;
            let salience = stats.total_score.ln_1p() * (1.0 + 0.75 * file_spread);
            (key, stats, salience)
        })
        .collect();
    ranked_concepts.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    ranked_concepts.truncate(MAX_CONCEPTS_PER_SCOPE);

    let kept_concept_keys: HashSet<String> =
        ranked_concepts.iter().map(|(k, _, _)| k.clone()).collect();

    let mut tx = pool
        .begin()
        .await
        .map_err(|error| format!("Could not start graph transaction: {error}"))?;

    // Preserve AI-generated nodes/edges whose files/concepts still make sense; clear structural edges.
    sqlx::query("DELETE FROM kg_edges WHERE scope_id = $1 AND ai_generated = 0")
        .bind(scope_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM kg_nodes WHERE scope_id = $1 AND ai_enriched = 0")
        .bind(scope_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    // Insert file nodes.
    for (name, path, _content) in &files {
        let file_key = format!("file:{path}");
        sqlx::query(
            "INSERT INTO kg_nodes (scope_id, node_key, kind, label, file_path, weight, ai_enriched)
             VALUES ($1, $2, 'file', $3, $4, 1.5, 0)
             ON CONFLICT(scope_id, node_key) DO UPDATE SET label = excluded.label, file_path = excluded.file_path",
        )
        .bind(scope_id)
        .bind(&file_key)
        .bind(name)
        .bind(path)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }

    // Insert concept nodes and file -> concept edges.
    let mut file_concept_sets: HashMap<String, Vec<(String, f64)>> = HashMap::new();
    for (key, stats, salience) in &ranked_concepts {
        let concept_key = format!("concept:{key}");
        sqlx::query(
            "INSERT INTO kg_nodes (scope_id, node_key, kind, label, file_path, weight, ai_enriched)
             VALUES ($1, $2, 'concept', $3, NULL, $4, 0)
             ON CONFLICT(scope_id, node_key) DO UPDATE SET weight = MAX(kg_nodes.weight, excluded.weight)",
        )
        .bind(scope_id)
        .bind(&concept_key)
        .bind(&stats.label)
        .bind(salience)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

        for (file_path, f_score) in &stats.file_scores {
            let file_key = format!("file:{file_path}");
            sqlx::query(
                "INSERT INTO kg_edges (scope_id, source_key, target_key, relation, weight, evidence_path, ai_generated)
                 VALUES ($1, $2, $3, 'mentions', $4, $5, 0)
                 ON CONFLICT(scope_id, source_key, target_key, relation) DO UPDATE SET weight = excluded.weight",
            )
            .bind(scope_id)
            .bind(&file_key)
            .bind(&concept_key)
            .bind(f_score.ln_1p())
            .bind(file_path)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;

            file_concept_sets
                .entry(file_path.clone())
                .or_default()
                .push((key.clone(), *f_score));
        }
    }

    // Insert concept <-> concept co-occurrence edges.
    let mut concept_edges: Vec<((String, String), f64, String)> = co_occurrence
        .into_iter()
        .filter(|((k1, k2), (w, _))| {
            *w >= 1.0 && kept_concept_keys.contains(k1) && kept_concept_keys.contains(k2)
        })
        .map(|(pair, (w, evidence))| (pair, w, evidence))
        .collect();
    concept_edges.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    concept_edges.truncate(MAX_CONCEPT_EDGES);

    for ((k1, k2), weight, evidence) in concept_edges {
        let s_key = format!("concept:{k1}");
        let t_key = format!("concept:{k2}");
        sqlx::query(
            "INSERT INTO kg_edges (scope_id, source_key, target_key, relation, weight, evidence_path, ai_generated)
             VALUES ($1, $2, $3, 'related_to', $4, $5, 0)
             ON CONFLICT(scope_id, source_key, target_key, relation) DO UPDATE SET weight = excluded.weight",
        )
        .bind(scope_id)
        .bind(&s_key)
        .bind(&t_key)
        .bind(weight.ln_1p())
        .bind(&evidence)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    }

    // Connect files that share multiple salient concepts.
    let file_paths: Vec<String> = files.iter().map(|(_, p, _)| p.clone()).collect();
    for i in 0..file_paths.len() {
        for j in (i + 1)..file_paths.len() {
            let p1 = &file_paths[i];
            let p2 = &file_paths[j];
            let Some(c1) = file_concept_sets.get(p1) else {
                continue;
            };
            let Some(c2) = file_concept_sets.get(p2) else {
                continue;
            };
            let set2: HashSet<&str> = c2.iter().map(|(k, _)| k.as_str()).collect();
            let shared = c1.iter().filter(|(k, _)| set2.contains(k.as_str())).count();
            if shared >= 2 {
                let s_key = format!("file:{p1}");
                let t_key = format!("file:{p2}");
                sqlx::query(
                    "INSERT INTO kg_edges (scope_id, source_key, target_key, relation, weight, evidence_path, ai_generated)
                     VALUES ($1, $2, $3, 'shared_topic', $4, $5, 0)
                     ON CONFLICT(scope_id, source_key, target_key, relation) DO UPDATE SET weight = excluded.weight",
                )
                .bind(scope_id)
                .bind(&s_key)
                .bind(&t_key)
                .bind((shared as f64).ln_1p())
                .bind(p1)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            }
        }
    }

    sqlx::query(
        "INSERT INTO kg_scope_state (scope_id, fingerprint) VALUES ($1, $2)
         ON CONFLICT(scope_id) DO UPDATE SET fingerprint = excluded.fingerprint",
    )
    .bind(scope_id)
    .bind(&fingerprint)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    tx.commit()
        .await
        .map_err(|error| format!("Could not commit graph update: {error}"))?;

    Ok(true)
}

pub async fn load_scope_graph(pool: &SqlitePool, scope_id: &str) -> Result<GraphData, String> {
    sync_scope_graph(pool, scope_id).await?;

    let edge_rows = sqlx::query(
        "SELECT source_key, target_key, relation, weight, evidence_path, ai_generated
           FROM kg_edges
          WHERE scope_id = $1
          ORDER BY ai_generated DESC, weight DESC",
    )
    .bind(scope_id)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    let mut edges = Vec::with_capacity(edge_rows.len());
    let mut degrees: HashMap<String, usize> = HashMap::new();
    let mut ai_edge_count = 0usize;

    for row in edge_rows {
        let source_key: String = row.try_get("source_key").map_err(|e| e.to_string())?;
        let target_key: String = row.try_get("target_key").map_err(|e| e.to_string())?;
        let ai_generated = row.try_get::<i64, _>("ai_generated").unwrap_or(0) != 0;
        if ai_generated {
            ai_edge_count += 1;
        }
        *degrees.entry(source_key.clone()).or_insert(0) += 1;
        *degrees.entry(target_key.clone()).or_insert(0) += 1;

        edges.push(GraphEdge {
            source_key,
            target_key,
            relation: row.try_get("relation").map_err(|e| e.to_string())?,
            weight: row.try_get("weight").map_err(|e| e.to_string())?,
            evidence_path: row.try_get("evidence_path").ok(),
            ai_generated,
        });
    }

    let node_rows = sqlx::query(
        "SELECT node_key, kind, label, file_path, weight, ai_enriched
           FROM kg_nodes
          WHERE scope_id = $1
          ORDER BY CASE WHEN kind = 'file' THEN 0 ELSE 1 END, weight DESC",
    )
    .bind(scope_id)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    let mut nodes = Vec::with_capacity(node_rows.len());
    let mut file_count = 0usize;
    let mut concept_count = 0usize;

    for row in node_rows {
        let node_key: String = row.try_get("node_key").map_err(|e| e.to_string())?;
        let kind: String = row.try_get("kind").map_err(|e| e.to_string())?;
        if kind == "file" {
            file_count += 1;
        } else {
            concept_count += 1;
        }
        let degree = degrees.get(&node_key).copied().unwrap_or(0);
        nodes.push(GraphNode {
            node_key,
            kind,
            label: row.try_get("label").map_err(|e| e.to_string())?,
            file_path: row.try_get("file_path").ok(),
            weight: row.try_get("weight").map_err(|e| e.to_string())?,
            degree,
            ai_enriched: row.try_get::<i64, _>("ai_enriched").unwrap_or(0) != 0,
        });
    }

    Ok(GraphData {
        scope_id: scope_id.to_string(),
        nodes,
        edges,
        file_count,
        concept_count,
        ai_edge_count,
    })
}

pub async fn get_graph_node_details(
    pool: &SqlitePool,
    scope_id: &str,
    node_key: &str,
) -> Result<GraphNodeDetails, String> {
    let graph = load_scope_graph(pool, scope_id).await?;
    let node_map: HashMap<&str, &GraphNode> = graph
        .nodes
        .iter()
        .map(|n| (n.node_key.as_str(), n))
        .collect();
    let node = node_map
        .get(node_key)
        .copied()
        .cloned()
        .ok_or_else(|| "Selected graph node was not found.".to_string())?;

    let mut neighbors = Vec::new();
    for edge in &graph.edges {
        let other_key = if edge.source_key == node_key {
            &edge.target_key
        } else if edge.target_key == node_key {
            &edge.source_key
        } else {
            continue;
        };
        if let Some(other) = node_map.get(other_key.as_str()) {
            neighbors.push(GraphNeighbor {
                node_key: other.node_key.clone(),
                kind: other.kind.clone(),
                label: other.label.clone(),
                relation: edge.relation.clone(),
                weight: edge.weight,
                ai_generated: edge.ai_generated,
            });
        }
    }
    neighbors.sort_by(|a, b| {
        b.ai_generated.cmp(&a.ai_generated).then_with(|| {
            b.weight
                .partial_cmp(&a.weight)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    neighbors.truncate(24);

    let mut evidence = Vec::new();
    if let Some(file_path) = &node.file_path {
        let rows = sqlx::query(
            "SELECT f.name AS file_name, fc.file_path, fc.heading, fc.content
               FROM file_chunks fc
               JOIN files f ON f.path = fc.file_path
              WHERE fc.file_path = $1
              ORDER BY fc.chunk_index
              LIMIT 4",
        )
        .bind(file_path)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?;
        for row in rows {
            evidence.push(GraphEvidence {
                file_name: row.try_get("file_name").map_err(|e| e.to_string())?,
                file_path: row.try_get("file_path").map_err(|e| e.to_string())?,
                heading: row.try_get("heading").map_err(|e| e.to_string())?,
                excerpt: row.try_get("content").map_err(|e| e.to_string())?,
            });
        }
        if evidence.is_empty()
            && let Some(row) = sqlx::query("SELECT name, path, content FROM files WHERE path = $1")
                .bind(file_path)
                .fetch_optional(pool)
                .await
                .map_err(|e| e.to_string())?
        {
            let content: String = row.try_get("content").map_err(|e| e.to_string())?;
            if !content.trim().is_empty() {
                evidence.push(GraphEvidence {
                    file_name: row.try_get("name").map_err(|e| e.to_string())?,
                    file_path: row.try_get("path").map_err(|e| e.to_string())?,
                    heading: String::new(),
                    excerpt: content.chars().take(1_200).collect(),
                });
            }
        }
    } else {
        // Concept node: pull chunks mentioning this concept inside the scope.
        let safe_phrase = node
            .label
            .split_whitespace()
            .filter_map(|w| {
                let cleaned: String = w
                    .to_lowercase()
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .collect();
                (!cleaned.is_empty()).then(|| format!("\"{cleaned}\"*"))
            })
            .collect::<Vec<_>>()
            .join(" ");

        if !safe_phrase.is_empty() {
            let rows = if scope_id == "__all__" {
                sqlx::query(
                    "SELECT f.name AS file_name, fc.file_path, fc.heading, fc.content
                       FROM file_chunks_fts
                       JOIN file_chunks fc ON fc.id = file_chunks_fts.rowid
                       JOIN files f ON f.path = fc.file_path
                      WHERE file_chunks_fts MATCH $1
                      ORDER BY bm25(file_chunks_fts)
                      LIMIT 4",
                )
                .bind(&safe_phrase)
                .fetch_all(pool)
                .await
                .unwrap_or_default()
            } else {
                sqlx::query(
                    "SELECT f.name AS file_name, fc.file_path, fc.heading, fc.content
                       FROM file_chunks_fts
                       JOIN file_chunks fc ON fc.id = file_chunks_fts.rowid
                       JOIN files f ON f.path = fc.file_path
                       JOIN knowledge_base_files kbf ON kbf.file_path = fc.file_path
                      WHERE file_chunks_fts MATCH $1
                        AND kbf.knowledge_base_id = $2
                      ORDER BY bm25(file_chunks_fts)
                      LIMIT 4",
                )
                .bind(&safe_phrase)
                .bind(scope_id)
                .fetch_all(pool)
                .await
                .unwrap_or_default()
            };

            for row in rows {
                evidence.push(GraphEvidence {
                    file_name: row.try_get("file_name").map_err(|e| e.to_string())?,
                    file_path: row.try_get("file_path").map_err(|e| e.to_string())?,
                    heading: row.try_get("heading").map_err(|e| e.to_string())?,
                    excerpt: row.try_get("content").map_err(|e| e.to_string())?,
                });
            }
        }
    }

    Ok(GraphNodeDetails {
        node,
        neighbors,
        evidence,
    })
}

/// Traverses 1-hop graph neighbors for GraphRAG multi-hop query expansion & prompt context.
pub async fn expand_query_via_graph(
    pool: &SqlitePool,
    knowledge_base_id: &str,
    query_terms: &[String],
) -> Result<GraphExpansion, String> {
    if query_terms.is_empty() {
        return Ok(GraphExpansion::default());
    }

    sync_scope_graph(pool, knowledge_base_id).await?;

    let node_rows = sqlx::query(
        "SELECT node_key, kind, label, file_path, weight
           FROM kg_nodes
          WHERE scope_id = $1",
    )
    .bind(knowledge_base_id)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    if node_rows.is_empty() {
        return Ok(GraphExpansion::default());
    }

    let mut nodes_by_key: HashMap<String, (String, String, Option<String>, f64)> = HashMap::new();
    let mut seed_keys: HashSet<String> = HashSet::new();

    for row in node_rows {
        let key: String = row.try_get("node_key").map_err(|e| e.to_string())?;
        let kind: String = row.try_get("kind").map_err(|e| e.to_string())?;
        let label: String = row.try_get("label").map_err(|e| e.to_string())?;
        let file_path: Option<String> = row.try_get("file_path").ok();
        let weight: f64 = row.try_get("weight").map_err(|e| e.to_string())?;

        let label_lower = label.to_lowercase();
        if query_terms
            .iter()
            .any(|term| term.len() >= 3 && label_lower.contains(term.as_str()))
        {
            seed_keys.insert(key.clone());
        }

        nodes_by_key.insert(key, (kind, label, file_path, weight));
    }

    if seed_keys.is_empty() {
        return Ok(GraphExpansion::default());
    }

    let edge_rows = sqlx::query(
        "SELECT source_key, target_key, relation, weight, ai_generated
           FROM kg_edges
          WHERE scope_id = $1
          ORDER BY ai_generated DESC, weight DESC",
    )
    .bind(knowledge_base_id)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;

    let query_term_set: HashSet<&str> = query_terms.iter().map(|s| s.as_str()).collect();
    let mut expansion = GraphExpansion::default();
    let mut seen_bridge_terms: HashSet<String> = HashSet::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    for row in edge_rows {
        let source_key: String = row.try_get("source_key").map_err(|e| e.to_string())?;
        let target_key: String = row.try_get("target_key").map_err(|e| e.to_string())?;
        let relation: String = row.try_get("relation").map_err(|e| e.to_string())?;
        let weight: f64 = row.try_get("weight").map_err(|e| e.to_string())?;

        let (seed_hit, other_key) = if seed_keys.contains(&source_key) {
            (&source_key, &target_key)
        } else if seed_keys.contains(&target_key) {
            (&target_key, &source_key)
        } else {
            continue;
        };

        let Some((_, seed_label, _, _)) = nodes_by_key.get(seed_hit) else {
            continue;
        };
        let Some((other_kind, other_label, other_path, _)) = nodes_by_key.get(other_key) else {
            continue;
        };

        if other_kind == "file"
            && let Some(path) = other_path
        {
            let entry = expansion
                .boost_file_paths
                .entry(path.clone())
                .or_insert(0.0);
            *entry = entry.max(weight);
        } else if other_kind == "concept" {
            let lower = other_label.to_lowercase();
            if !query_term_set.contains(lower.as_str())
                && seen_bridge_terms.insert(lower)
                && expansion.bridge_terms.len() < 6
            {
                expansion.bridge_terms.push(other_label.clone());
            }
        }

        let relation_str = if seed_hit == &source_key {
            format!("{seed_label} --[{relation}]--> {other_label}")
        } else {
            format!("{other_label} --[{relation}]--> {seed_label}")
        };
        if seen_paths.insert(relation_str.clone()) && expansion.bridge_paths.len() < 10 {
            expansion.bridge_paths.push(relation_str);
        }
    }

    Ok(expansion)
}

/// Uses the local Ollama chat model to extract semantic `(source)-[relation]->(target)` triples
/// across representative passages and merges them into the Knowledge Graph.
pub async fn enrich_scope_graph_with_ollama(
    pool: &SqlitePool,
    client: &reqwest::Client,
    scope_id: &str,
    model: &str,
) -> Result<GraphEnrichResult, String> {
    sync_scope_graph(pool, scope_id).await?;

    let passages = if scope_id == "__all__" {
        sqlx::query(
            "SELECT f.name AS file_name, fc.file_path, fc.heading, fc.content
               FROM file_chunks fc
               JOIN files f ON f.path = fc.file_path
              ORDER BY fc.chunk_index, fc.id
              LIMIT $1",
        )
        .bind(MAX_ENRICH_CHUNKS as i64)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?
    } else {
        sqlx::query(
            "SELECT f.name AS file_name, fc.file_path, fc.heading, fc.content
               FROM file_chunks fc
               JOIN files f ON f.path = fc.file_path
               JOIN knowledge_base_files kbf ON kbf.file_path = fc.file_path
              WHERE kbf.knowledge_base_id = $1
              ORDER BY fc.chunk_index, fc.id
              LIMIT $2",
        )
        .bind(scope_id)
        .bind(MAX_ENRICH_CHUNKS as i64)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?
    };

    if passages.is_empty() {
        let graph = load_scope_graph(pool, scope_id).await?;
        return Ok(GraphEnrichResult {
            added_triples: 0,
            graph,
        });
    }

    let mut chunks_data = Vec::with_capacity(passages.len());
    for row in passages {
        chunks_data.push((
            row.try_get::<String, _>("file_name")
                .map_err(|e| e.to_string())?,
            row.try_get::<String, _>("file_path")
                .map_err(|e| e.to_string())?,
            row.try_get::<String, _>("content")
                .map_err(|e| e.to_string())?,
        ));
    }

    let mut extracted_triples: Vec<(String, String, String, String)> = Vec::new();
    for batch in chunks_data.chunks(2) {
        let mut combined_prompt = String::from(
            "Extract up to 8 key factual relationships between concepts, components, people, or topics from the text below.\n\
             Return ONLY valid JSON matching: {\"triples\":[{\"source\":\"...\",\"relation\":\"...\",\"target\":\"...\"}]}\n\
             Rules: source and target must be concise entity/concept names (1-4 words). relation must be a short snake_case verb (e.g. uses, part_of, causes, requires, defines, created_by).\n\n",
        );
        for (name, _path, content) in batch {
            combined_prompt.push_str(&format!("File: {name}\n"));
            combined_prompt.push_str(&content.chars().take(1_100).collect::<String>());
            combined_prompt.push_str("\n---\n");
        }
        let evidence_path = batch[0].1.clone();

        let response = client
            .post("http://127.0.0.1:11434/api/chat")
            .json(&serde_json::json!({
                "model": model,
                "messages": [
                    {
                        "role": "system",
                        "content": "You are a precise knowledge-graph extractor. Output valid JSON only."
                    },
                    {
                        "role": "user",
                        "content": combined_prompt
                    }
                ],
                "stream": false,
                "format": "json",
                "keep_alive": "15m",
                "options": {
                    "temperature": 0.1,
                    "num_ctx": 4096
                }
            }))
            .send()
            .await
            .map_err(|error| format!("Could not reach Ollama for AI graph enrichment: {error}"))?;

        if !response.status().is_success() {
            return Err(format!(
                "Ollama returned HTTP {} during graph enrichment.",
                response.status()
            ));
        }

        let parsed = response
            .json::<OllamaChatJsonResponse>()
            .await
            .map_err(|error| {
                format!("Could not parse Ollama graph enrichment response: {error}")
            })?;
        let raw_json = parsed.message.map(|m| m.content).unwrap_or_default();

        if let Ok(triple_list) = serde_json::from_str::<TriplePayload>(&raw_json) {
            for t in triple_list.triples {
                let s = t.source.trim().to_string();
                let r = t
                    .relation
                    .trim()
                    .to_lowercase()
                    .replace(' ', "_")
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .take(32)
                    .collect::<String>();
                let o = t.target.trim().to_string();

                if s.chars().count() >= 2
                    && s.chars().count() <= 48
                    && o.chars().count() >= 2
                    && o.chars().count() <= 48
                    && !r.is_empty()
                    && !s.eq_ignore_ascii_case(&o)
                {
                    extracted_triples.push((s, r, o, evidence_path.clone()));
                }
            }
        }
    }

    let mut added_triples = 0usize;
    if !extracted_triples.is_empty() {
        let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
        for (source_label, relation, target_label, evidence_path) in extracted_triples {
            let s_key = format!("concept:{}", source_label.to_lowercase());
            let t_key = format!("concept:{}", target_label.to_lowercase());

            for (key, label) in [(&s_key, &source_label), (&t_key, &target_label)] {
                sqlx::query(
                    "INSERT INTO kg_nodes (scope_id, node_key, kind, label, file_path, weight, ai_enriched)
                     VALUES ($1, $2, 'concept', $3, NULL, 2.2, 1)
                     ON CONFLICT(scope_id, node_key) DO UPDATE SET ai_enriched = 1, weight = MAX(kg_nodes.weight, 2.2)",
                )
                .bind(scope_id)
                .bind(key)
                .bind(label)
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
            }

            let res = sqlx::query(
                "INSERT INTO kg_edges (scope_id, source_key, target_key, relation, weight, evidence_path, ai_generated)
                 VALUES ($1, $2, $3, $4, 2.6, $5, 1)
                 ON CONFLICT(scope_id, source_key, target_key, relation) DO UPDATE SET weight = MAX(kg_edges.weight, 2.6), ai_generated = 1",
            )
            .bind(scope_id)
            .bind(&s_key)
            .bind(&t_key)
            .bind(&relation)
            .bind(&evidence_path)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;

            if res.rows_affected() > 0 {
                added_triples += 1;
            }
        }
        tx.commit().await.map_err(|e| e.to_string())?;
    }

    let graph = load_scope_graph(pool, scope_id).await?;
    Ok(GraphEnrichResult {
        added_triples,
        graph,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn test_graph_pool() -> SqlitePool {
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
        crate::rag::ensure_rag_schema(&pool).await.unwrap();
        ensure_graph_schema(&pool).await.unwrap();
        pool
    }

    #[test]
    fn extracts_named_entities_headings_and_acronyms() {
        let text = "Project Orion relies on TLS and Helios Protocol. Helios Protocol handles key rotation.";
        let concepts = extract_concepts_from_text(text, "Security Architecture");
        let keys: Vec<&str> = concepts.iter().map(|(k, _, _)| k.as_str()).collect();
        assert!(keys.contains(&"project orion"));
        assert!(keys.contains(&"helios protocol"));
        assert!(keys.contains(&"tls"));
        assert!(keys.contains(&"security architecture"));
    }

    #[test]
    fn builds_cross_file_graph_and_expands_multihop_queries() {
        tauri::async_runtime::block_on(async {
            let pool = test_graph_pool().await;
            sqlx::query("INSERT INTO knowledge_bases (id, name) VALUES ('kb1', 'Architecture')")
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO files (path, name, extension, size, content) VALUES
                 ('/docs/orion.md', 'orion.md', 'md', 200, 'Project Orion uses Helios Protocol for service mesh.'),
                 ('/docs/helios.md', 'helios.md', 'md', 200, 'Helios Protocol enforces Zero Trust and TLS encryption.')",
            )
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO knowledge_base_files (knowledge_base_id, file_path) VALUES
                 ('kb1', '/docs/orion.md'),
                 ('kb1', '/docs/helios.md')",
            )
            .execute(&pool)
            .await
            .unwrap();

            let graph = load_scope_graph(&pool, "kb1").await.unwrap();
            assert_eq!(graph.file_count, 2);
            assert!(graph.concept_count >= 2);
            assert!(!graph.edges.is_empty());

            let expansion = expand_query_via_graph(&pool, "kb1", &["orion".to_string()])
                .await
                .unwrap();
            assert!(!expansion.bridge_paths.is_empty());
            assert!(
                expansion
                    .bridge_terms
                    .iter()
                    .any(|t| t.to_lowercase().contains("helios"))
            );
        });
    }
}
