//! A deterministic code knowledge graph for a workspace folder.
//!
//! Inspired by graphify, but implemented natively so it stays local, dependency-light,
//! and consistent with ORBIT's existing graph module.
//!
//! The pipeline is:
//!   1. [`symbols`] parses each source file with tree-sitter and emits symbols plus
//!      syntactic relations (imports, calls, inheritance).
//!   2. This module resolves those relations into graph edges, tagging each edge with
//!      its provenance: `extracted` when the relationship was read directly from the
//!      source, `inferred` when it was derived by cross-file name resolution.
//!   3. The result is queryable: scoped subgraph retrieval, shortest paths between
//!      symbols, and per-node explanations.
//!
//! Nothing here uses an LLM. Building the graph costs no tokens and never leaves the
//! machine.

pub mod symbols;

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Row, SqlitePool};

use symbols::{FileSymbols, Language, Relation};

/// Maximum number of files parsed in a single graph build.
pub const MAX_GRAPH_FILES: usize = 5_000;
/// Maximum bytes read from a single normal source file.
pub const MAX_GRAPH_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Threshold above which a file is sniffed for minified/generated patterns before parsing.
const LARGE_FILE_SNIFF_THRESHOLD_BYTES: u64 = 2 * 1024 * 1024;
/// Maximum total symbols retained for a workspace.
pub const MAX_GRAPH_SYMBOLS: usize = 20_000;
/// Maximum total edges retained for a workspace.
pub const MAX_GRAPH_EDGES: usize = 60_000;
/// Maximum number of hops considered when searching for a shortest path.
pub const MAX_PATH_HOPS: usize = 6;

const SKIP_DIRECTORIES: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".gradle",
    ".idea",
    ".vscode",
    "vendor",
    "Pods",
    "DerivedData",
    ".terraform",
    ".cache",
    "coverage",
];

/// Where an edge came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provenance {
    /// Read directly out of the source text.
    Extracted,
    /// Derived by resolving names across files.
    Inferred,
}

impl Provenance {
    pub fn as_str(self) -> &'static str {
        match self {
            Provenance::Extracted => "extracted",
            Provenance::Inferred => "inferred",
        }
    }
}

/// A node in the code graph. Serializes in the same shape as the document graph's
/// node so the existing canvas component can render both.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphNode {
    pub node_key: String,
    /// `file`, `module`, `function`, `method`, `class`, `struct`, `enum`, ...
    pub kind: String,
    pub label: String,
    pub file_path: Option<String>,
    pub weight: f64,
    pub degree: usize,
    pub ai_enriched: bool,
    /// The defining line, when the node is a symbol.
    pub line: Option<usize>,
    /// The last line of the definition, when the node is a symbol.
    pub end_line: Option<usize>,
    /// The lexical owner of a symbol, e.g. the type a method belongs to.
    pub parent: Option<String>,
    /// The rendered signature, when the node is a symbol.
    pub signature: Option<String>,
    /// The language the symbol was defined in.
    pub language: Option<String>,
}

/// An edge in the code graph.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphEdge {
    pub source_key: String,
    pub target_key: String,
    /// `imports`, `calls`, `inherits`, `defines`, `contains`.
    pub relation: String,
    pub weight: f64,
    pub evidence_path: Option<String>,
    pub ai_generated: bool,
    pub provenance: Provenance,
}

/// The full graph payload for a workspace.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeGraphData {
    pub scope_id: String,
    pub nodes: Vec<CodeGraphNode>,
    pub edges: Vec<CodeGraphEdge>,
    pub file_count: usize,
    pub symbol_count: usize,
    pub extracted_edge_count: usize,
    pub inferred_edge_count: usize,
    pub languages: Vec<String>,
}

/// Create the code graph tables if they are missing.
pub async fn ensure_code_graph_schema(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS code_nodes (
            node_key TEXT PRIMARY KEY,
            scope_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            label TEXT NOT NULL,
            file_path TEXT,
            line INTEGER,
            end_line INTEGER,
            parent TEXT,
            signature TEXT,
            language TEXT,
            weight REAL NOT NULL DEFAULT 1.0,
            degree INTEGER NOT NULL DEFAULT 0
        )
        "#,
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS code_edges (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            scope_id TEXT NOT NULL,
            source_key TEXT NOT NULL,
            target_key TEXT NOT NULL,
            relation TEXT NOT NULL,
            weight REAL NOT NULL DEFAULT 1.0,
            evidence_path TEXT,
            provenance TEXT NOT NULL DEFAULT 'extracted',
            UNIQUE(scope_id, source_key, target_key, relation)
        )
        "#,
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS code_file_state (
            scope_id TEXT NOT NULL,
            file_path TEXT NOT NULL,
            fingerprint TEXT NOT NULL,
            PRIMARY KEY (scope_id, file_path)
        )
        "#,
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS code_scope_state (
            scope_id TEXT PRIMARY KEY,
            fingerprint TEXT NOT NULL,
            file_count INTEGER NOT NULL DEFAULT 0,
            symbol_count INTEGER NOT NULL DEFAULT 0,
            built_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )
        "#,
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    sqlx::query("CREATE INDEX IF NOT EXISTS idx_code_nodes_scope ON code_nodes (scope_id)")
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;

    sqlx::query("CREATE INDEX IF NOT EXISTS idx_code_edges_scope ON code_edges (scope_id)")
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;

    Ok(())
}

/// Stable identity for a workspace scope.
pub fn scope_id_for(workspace: &Path) -> String {
    format!("workspace:{}", workspace.to_string_lossy())
}

/// List the source files under a workspace that the extractor understands.
pub fn collect_source_files(workspace: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![workspace.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if SKIP_DIRECTORIES.contains(&name.as_ref()) || name.starts_with('.') {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
                continue;
            };
            if Language::from_extension(extension).is_some() {
                files.push(path);
                if files.len() >= MAX_GRAPH_FILES {
                    return files;
                }
            }
        }
    }

    files.sort();
    files
}

/// Heuristic check on the first 4 KiB of a large file to skip minified bundles
/// and generated code without dropping important large handwritten source files.
fn is_likely_minified_or_generated(path: &Path) -> bool {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".min.js")
            || lower.ends_with(".min.mjs")
            || lower.ends_with(".min.cjs")
            || lower.ends_with(".bundle.js")
        {
            return true;
        }
    }

    use std::io::Read;
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 4096];
    let Ok(n) = file.read(&mut buf) else {
        return false;
    };
    if n == 0 {
        return false;
    }
    let sample = String::from_utf8_lossy(&buf[..n]);
    if sample.contains("@generated") || sample.contains("DO NOT EDIT") {
        return true;
    }
    let lines = sample.lines().count().max(1);
    (n / lines) > 500
}

/// Parse a single source file into symbols, returning `None` if unreadable, minified/generated, or oversized.
fn parse_single_file(workspace: &Path, path: &Path) -> Option<(String, FileSymbols)> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_GRAPH_FILE_BYTES {
        return None;
    }
    if metadata.len() > LARGE_FILE_SNIFF_THRESHOLD_BYTES && is_likely_minified_or_generated(path) {
        return None;
    }
    let extension = path.extension().and_then(|ext| ext.to_str())?;
    let language = Language::from_extension(extension)?;
    let source = fs::read_to_string(path).ok()?;
    let relative = relative_path(workspace, path);
    Some((relative, symbols::extract_from_source(language, &source)))
}

/// Parse every source file in the workspace, parallelizing across CPU cores
/// for non-trivial repositories using `std::thread::scope` (zero extra crates).
pub fn parse_workspace(workspace: &Path) -> HashMap<String, FileSymbols> {
    let files = collect_source_files(workspace);
    parse_files(workspace, &files)
}

/// Parse the given files, parallelizing across CPU cores for non-trivial
/// batches using `std::thread::scope` (zero extra crates).
fn parse_files(workspace: &Path, files: &[PathBuf]) -> HashMap<String, FileSymbols> {
    if files.len() < 16 {
        let mut parsed = HashMap::with_capacity(files.len());
        for path in files {
            if let Some((rel, syms)) = parse_single_file(workspace, path) {
                parsed.insert(rel, syms);
            }
        }
        return parsed;
    }

    let workers = std::thread::available_parallelism()
        .map(|n| n.get().clamp(2, 8))
        .unwrap_or(4);
    let chunk_size = files.len().div_ceil(workers);

    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for chunk in files.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut local = Vec::with_capacity(chunk.len());
                for path in chunk {
                    if let Some(entry) = parse_single_file(workspace, path) {
                        local.push(entry);
                    }
                }
                local
            }));
        }

        let mut parsed = HashMap::with_capacity(files.len());
        for handle in handles {
            if let Ok(local) = handle.join() {
                for (rel, syms) in local {
                    parsed.insert(rel, syms);
                }
            }
        }
        parsed
    })
}

/// Fingerprint a single file by its size and modification time.
///
/// Two files with the same size *and* mtime are assumed unchanged, so an
/// incremental rebuild can skip re-parsing them. This is the same signal
/// build systems use, and it costs a single `stat` per file.
fn file_fingerprint(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(format!("{}:{modified}", metadata.len()))
}

fn relative_path(workspace: &Path, path: &Path) -> String {
    path.strip_prefix(workspace)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Ensure the workspace code graph is up-to-date in SQLite without loading or
/// serializing all nodes/edges into memory when unchanged, and without blocking
/// Tokio async IPC worker threads during filesystem/Tree-Sitter work.
///
/// Returns `(file_count, symbol_count)`.
pub async fn ensure_code_graph_stats(
    pool: &SqlitePool,
    workspace: &Path,
    force: bool,
) -> Result<(usize, usize), String> {
    ensure_code_graph_schema(pool).await?;

    let scope_id = scope_id_for(workspace);
    let ws_buf = workspace.to_path_buf();
    let fingerprint = tokio::task::spawn_blocking(move || workspace_fingerprint(&ws_buf))
        .await
        .map_err(|error| format!("Fingerprint task failed: {error}"))?;

    if !force {
        let existing: Option<String> =
            sqlx::query_scalar("SELECT fingerprint FROM code_scope_state WHERE scope_id = $1")
                .bind(&scope_id)
                .fetch_optional(pool)
                .await
                .map_err(|error| error.to_string())?;

        if existing.as_deref() == Some(fingerprint.as_str()) {
            let total_nodes: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM code_nodes WHERE scope_id = $1")
                    .bind(&scope_id)
                    .fetch_one(pool)
                    .await
                    .unwrap_or(0);
            if total_nodes > 0 {
                let file_nodes: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM code_nodes WHERE scope_id = $1 AND kind = 'file'",
                )
                .bind(&scope_id)
                .fetch_one(pool)
                .await
                .unwrap_or(0);
                let files = file_nodes.max(0) as usize;
                let symbols = (total_nodes - file_nodes).max(0) as usize;
                return Ok((files, symbols));
            }
        }
    }

    // Incremental path: only re-parse the files whose size or mtime changed.
    // This is the common case — a single edited file in a large repo.
    if !force {
        let (changed, removed) = detect_changed_files(pool, &scope_id, workspace).await?;
        if changed.is_empty() && removed.is_empty() {
            // Nothing moved on disk; the stored graph is already current.
            let total_nodes: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM code_nodes WHERE scope_id = $1")
                    .bind(&scope_id)
                    .fetch_one(pool)
                    .await
                    .unwrap_or(0);
            if total_nodes > 0 {
                let file_nodes: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM code_nodes WHERE scope_id = $1 AND kind = 'file'",
                )
                .bind(&scope_id)
                .fetch_one(pool)
                .await
                .unwrap_or(0);
                let files = file_nodes.max(0) as usize;
                let symbols = (total_nodes - file_nodes).max(0) as usize;
                return Ok((files, symbols));
            }
        } else {
            // Parse the changed files off the async runtime; the database work
            // stays on it because sqlx needs the async pool.
            let ws_clone = workspace.to_path_buf();
            let changed_for_parse = changed.clone();
            let parsed =
                tokio::task::spawn_blocking(move || parse_files(&ws_clone, &changed_for_parse))
                    .await
                    .map_err(|error| format!("Code graph parse task failed: {error}"))?;

            let scope_clone = scope_id.clone();
            let reparsed =
                tokio::task::spawn_blocking(move || assemble_graph(&scope_clone, &parsed))
                    .await
                    .map_err(|error| format!("Code graph assemble task failed: {error}"))?;

            persist_graph_incremental(
                pool,
                &scope_id,
                workspace,
                &changed,
                &removed,
                &fingerprint,
                reparsed,
            )
            .await?;

            let _ = reparsed;
            let file_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM code_nodes WHERE scope_id = $1 AND kind = 'file'",
            )
            .bind(&scope_id)
            .fetch_one(pool)
            .await
            .unwrap_or(0);
            let symbol_count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM code_nodes WHERE scope_id = $1 AND kind != 'file'",
            )
            .bind(&scope_id)
            .fetch_one(pool)
            .await
            .unwrap_or(0);
            return Ok((file_count.max(0) as usize, symbol_count.max(0) as usize));
        }
    }

    let ws_parse = workspace.to_path_buf();
    let scope_clone = scope_id.clone();
    let assembled = tokio::task::spawn_blocking(move || {
        let parsed = parse_workspace(&ws_parse);
        assemble_graph(&scope_clone, &parsed)
    })
    .await
    .map_err(|error| format!("Code graph parse task failed: {error}"))?;

    let file_count = assembled
        .nodes
        .iter()
        .filter(|node| node.kind == "file")
        .count();
    let symbol_count = assembled.nodes.len().saturating_sub(file_count);

    persist_graph(pool, &scope_id, &assembled, &fingerprint).await?;
    write_file_state(pool, &scope_id, workspace).await?;
    Ok((file_count, symbol_count))
}

/// Record the per-file fingerprint of every source file in the workspace.
///
/// This is the baseline an incremental rebuild compares against, so it is
/// written after every full build.
async fn write_file_state(
    pool: &SqlitePool,
    scope_id: &str,
    workspace: &Path,
) -> Result<(), String> {
    let files = collect_source_files(workspace);
    let mut tx = pool.begin().await.map_err(|error| error.to_string())?;

    sqlx::query("DELETE FROM code_file_state WHERE scope_id = $1")
        .bind(scope_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;

    for path in &files {
        let relative = relative_path(workspace, path);
        let Some(fingerprint) = file_fingerprint(path) else {
            continue;
        };
        sqlx::query(
            "INSERT INTO code_file_state (scope_id, file_path, fingerprint) VALUES ($1, $2, $3)",
        )
        .bind(scope_id)
        .bind(&relative)
        .bind(fingerprint)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    }

    tx.commit().await.map_err(|error| error.to_string())?;
    Ok(())
}

/// Build the code graph for a workspace and persist it.
///
/// Returns the graph payload. The build is deterministic and requires no LLM.
pub async fn build_code_graph(
    pool: &SqlitePool,
    workspace: &Path,
    force: bool,
) -> Result<CodeGraphData, String> {
    ensure_code_graph_schema(pool).await?;

    let scope_id = scope_id_for(workspace);
    let fingerprint = workspace_fingerprint(workspace);

    if !force {
        let existing: Option<String> =
            sqlx::query_scalar("SELECT fingerprint FROM code_scope_state WHERE scope_id = $1")
                .bind(&scope_id)
                .fetch_optional(pool)
                .await
                .map_err(|error| error.to_string())?;
        if existing.as_deref() == Some(fingerprint.as_str())
            && let Some(data) = load_code_graph(pool, &scope_id).await?
            && !data.nodes.is_empty()
        {
            return Ok(data);
        }
    }

    let parsed = parse_workspace(workspace);
    let assembled = assemble_graph(&scope_id, &parsed);

    persist_graph(pool, &scope_id, &assembled, &fingerprint).await?;
    write_file_state(pool, &scope_id, workspace).await?;

    Ok(assembled.into_data(&scope_id))
}

/// The in-memory graph before persistence.
#[derive(Debug, Default)]
pub struct AssembledGraph {
    pub nodes: Vec<CodeGraphNode>,
    pub edges: Vec<CodeGraphEdge>,
    pub file_count: usize,
    pub languages: Vec<String>,
}

impl AssembledGraph {
    /// Convert into the payload shape returned to the frontend.
    pub fn into_data(self, scope_id: &str) -> CodeGraphData {
        let file_count = self.nodes.iter().filter(|node| node.kind == "file").count();
        let symbol_count = self.nodes.len() - file_count;
        let extracted_edge_count = self
            .edges
            .iter()
            .filter(|edge| edge.provenance == Provenance::Extracted)
            .count();
        let inferred_edge_count = self.edges.len() - extracted_edge_count;

        CodeGraphData {
            scope_id: scope_id.to_string(),
            nodes: self.nodes,
            edges: self.edges,
            file_count,
            symbol_count,
            extracted_edge_count,
            inferred_edge_count,
            languages: self.languages,
        }
    }
}

/// Resolve parsed files into a graph with edges.
pub fn assemble_graph(scope_id: &str, parsed: &HashMap<String, FileSymbols>) -> AssembledGraph {
    let mut graph = AssembledGraph {
        file_count: parsed.len(),
        ..Default::default()
    };

    let mut languages = HashSet::new();
    let mut nodes: Vec<CodeGraphNode> = Vec::new();
    let mut node_index: HashMap<String, usize> = HashMap::new();

    // ---- Nodes -------------------------------------------------------------
    // File nodes are the hubs; every symbol hangs off its file.
    for file_path in parsed.keys() {
        let key = format!("file:{file_path}");
        node_index.insert(key.clone(), nodes.len());
        nodes.push(CodeGraphNode {
            node_key: key,
            kind: "file".into(),
            label: file_path
                .rsplit('/')
                .next()
                .unwrap_or(file_path.as_str())
                .to_string(),
            file_path: Some(file_path.clone()),
            weight: 1.5,
            degree: 0,
            ai_enriched: false,
            line: None,
            end_line: None,
            parent: None,
            signature: None,
            language: None,
        });
    }

    let mut symbol_keys: HashMap<String, String> = HashMap::new();

    for (file_path, file_symbols) in parsed {
        let file_key = format!("file:{file_path}");
        let mut file_weight = 1.5_f64;

        for symbol in &file_symbols.symbols {
            if nodes.len() >= MAX_GRAPH_SYMBOLS {
                break;
            }
            let key = symbol.key(file_path);
            if node_index.contains_key(&key) {
                continue;
            }
            languages.insert(
                Language::from_extension(
                    Path::new(file_path)
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .unwrap_or(""),
                )
                .map(|l| l.as_str().to_string())
                .unwrap_or_else(|| "other".into()),
            );
            node_index.insert(key.clone(), nodes.len());
            // Register the symbol under both its qualified and simple name so
            // cross-file resolution can find it by either.
            symbol_keys
                .entry(symbol.qualified_name.clone())
                .or_insert_with(|| key.clone());
            symbol_keys
                .entry(symbol.name.clone())
                .or_insert_with(|| key.clone());

            nodes.push(CodeGraphNode {
                node_key: key,
                kind: symbol.kind.as_str().to_string(),
                label: symbol.qualified_name.clone(),
                file_path: Some(file_path.clone()),
                weight: 1.0,
                degree: 0,
                ai_enriched: false,
                line: Some(symbol.line),
                end_line: Some(symbol.end_line),
                parent: symbol.parent.clone(),
                signature: Some(symbol.signature.clone()),
                language: Some(
                    Language::from_extension(
                        Path::new(file_path)
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .unwrap_or(""),
                    )
                    .map(|l| l.as_str().to_string())
                    .unwrap_or_else(|| "other".into()),
                ),
            });
            file_weight += 0.25;
        }

        if let Some(index) = node_index.get(&file_key) {
            nodes[*index].weight = file_weight;
        }
    }

    // ---- Edges -------------------------------------------------------------
    let mut edges: Vec<CodeGraphEdge> = Vec::new();
    let mut seen_edges: HashSet<(String, String, String)> = HashSet::new();

    for (file_path, file_symbols) in parsed {
        let file_key = format!("file:{file_path}");

        // `contains`: file -> each symbol it defines. This is the structural edge
        // that makes the graph navigable from a file to its contents.
        for symbol in &file_symbols.symbols {
            let symbol_key = symbol.key(file_path);
            if node_index.contains_key(&symbol_key) {
                push_edge(
                    &mut edges,
                    &mut seen_edges,
                    CodeGraphEdge {
                        source_key: file_key.clone(),
                        target_key: symbol_key,
                        relation: "contains".into(),
                        weight: 1.0,
                        evidence_path: Some(file_path.clone()),
                        ai_generated: false,
                        provenance: Provenance::Extracted,
                    },
                );
            }
        }

        for relation in &file_symbols.relations {
            match relation {
                Relation::Import { module } => {
                    // Resolve the import to a file in the workspace when possible.
                    let target = resolve_import(parsed, module);
                    if let Some(target_file) = target {
                        push_edge(
                            &mut edges,
                            &mut seen_edges,
                            CodeGraphEdge {
                                source_key: file_key.clone(),
                                target_key: format!("file:{target_file}"),
                                relation: "imports".into(),
                                weight: 1.2,
                                evidence_path: Some(file_path.clone()),
                                ai_generated: false,
                                provenance: Provenance::Inferred,
                            },
                        );
                    } else {
                        // Keep unresolved imports visible as a node so the model can
                        // see that a dependency exists outside the workspace.
                        let external_key = format!("ext:{module}");
                        push_edge(
                            &mut edges,
                            &mut seen_edges,
                            CodeGraphEdge {
                                source_key: file_key.clone(),
                                target_key: external_key.clone(),
                                relation: "imports".into(),
                                weight: 0.8,
                                evidence_path: Some(file_path.clone()),
                                ai_generated: false,
                                provenance: Provenance::Extracted,
                            },
                        );
                        if !node_index.contains_key(&external_key) {
                            node_index.insert(external_key.clone(), nodes.len());
                            nodes.push(CodeGraphNode {
                                node_key: external_key,
                                kind: "external".into(),
                                label: module.clone(),
                                file_path: None,
                                weight: 0.6,
                                degree: 0,
                                ai_enriched: false,
                                line: None,
                                end_line: None,
                                parent: None,
                                signature: None,
                                language: None,
                            });
                        }
                    }
                }
                Relation::Call { target, caller } => {
                    // Resolve the call to a symbol defined in this file first, then
                    // anywhere in the workspace.
                    let local = file_symbols
                        .symbols
                        .iter()
                        .find(|s| s.name == *target || s.qualified_name == *target);
                    let resolved = local
                        .map(|s| s.key(file_path))
                        .or_else(|| symbol_keys.get(target).cloned());
                    let Some(target_key) = resolved else {
                        continue;
                    };
                    if !node_index.contains_key(&target_key) {
                        continue;
                    }

                    // When the call sits inside a known symbol, edge the symbols
                    // directly: that is what makes "who calls this?" answerable.
                    // Otherwise fall back to attributing the call to the file.
                    let caller_key = caller.as_ref().and_then(|name| {
                        file_symbols
                            .symbols
                            .iter()
                            .find(|s| s.qualified_name == *name)
                            .map(|s| s.key(file_path))
                            .or_else(|| {
                                symbol_keys
                                    .get(name)
                                    .cloned()
                                    .filter(|key| node_index.contains_key(key))
                            })
                    });

                    let source_key = match caller_key {
                        Some(key) => key,
                        None => file_key.clone(),
                    };

                    push_edge(
                        &mut edges,
                        &mut seen_edges,
                        CodeGraphEdge {
                            source_key,
                            target_key,
                            relation: "calls".into(),
                            weight: 1.0,
                            evidence_path: Some(file_path.clone()),
                            ai_generated: false,
                            provenance: Provenance::Inferred,
                        },
                    );
                }
                Relation::Inherits { target } => {
                    let base = target.rsplit("::").next().unwrap_or(target).trim();
                    if let Some(target_key) = symbol_keys.get(base).cloned()
                        && node_index.contains_key(&target_key)
                    {
                        push_edge(
                            &mut edges,
                            &mut seen_edges,
                            CodeGraphEdge {
                                source_key: file_key.clone(),
                                target_key,
                                relation: "inherits".into(),
                                weight: 1.1,
                                evidence_path: Some(file_path.clone()),
                                ai_generated: false,
                                provenance: Provenance::Inferred,
                            },
                        );
                    }
                }
            }
        }
    }

    // ---- Degree ------------------------------------------------------------
    let mut degrees: HashMap<String, usize> = HashMap::new();
    for edge in &edges {
        *degrees.entry(edge.source_key.clone()).or_insert(0) += 1;
        *degrees.entry(edge.target_key.clone()).or_insert(0) += 1;
    }
    for node in &mut nodes {
        node.degree = degrees.get(&node.node_key).copied().unwrap_or(0);
        // Well-connected symbols are the useful entry points.
        node.weight = 1.0 + (node.degree as f64).ln_1p() * 0.8;
    }

    edges.truncate(MAX_GRAPH_EDGES);
    graph.nodes = nodes;
    graph.edges = edges;
    graph.languages = {
        let mut list: Vec<String> = languages.into_iter().collect();
        list.sort();
        list
    };
    let _ = scope_id;
    graph
}

fn push_edge(
    edges: &mut Vec<CodeGraphEdge>,
    seen: &mut HashSet<(String, String, String)>,
    edge: CodeGraphEdge,
) {
    let key = (
        edge.source_key.clone(),
        edge.target_key.clone(),
        edge.relation.clone(),
    );
    if !seen.insert(key) {
        return;
    }
    edges.push(edge);
}

/// Try to match an import statement to a file inside the workspace.
fn resolve_import(parsed: &HashMap<String, FileSymbols>, module: &str) -> Option<String> {
    let cleaned = module
        .trim()
        .trim_start_matches('.')
        .trim_start_matches('/')
        .trim_end_matches("::*")
        .trim_end_matches("::*")
        .to_string();
    if cleaned.is_empty() {
        return None;
    }

    // Rust: `crate::graph::thing` or `self::x` -> path suffix match.
    let segments: Vec<&str> = cleaned.split("::").filter(|s| !s.is_empty()).collect();
    if let Some(last) = segments.last() {
        let last = last.trim();
        // A file named after the module, or a directory containing it.
        for candidate in [
            format!("{last}.rs"),
            format!("{last}.ts"),
            format!("{last}.tsx"),
            format!("{last}.js"),
            format!("{last}.py"),
            format!("{last}/mod.rs"),
            format!("{last}/index.ts"),
            format!("{last}/index.tsx"),
            format!("{last}/__init__.py"),
        ] {
            if parsed.contains_key(&candidate) {
                return Some(candidate);
            }
        }
        // Any file whose stem matches the imported name.
        for file_path in parsed.keys() {
            let stem = Path::new(file_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            if stem == last {
                return Some(file_path.clone());
            }
        }
    }

    // ECMAScript/Python: relative path or package path.
    let normalized = cleaned.replace('.', "/").replace("::", "/");
    for candidate in [
        format!("{normalized}.ts"),
        format!("{normalized}.tsx"),
        format!("{normalized}.js"),
        format!("{normalized}.py"),
        format!("{normalized}/index.ts"),
        format!("{normalized}/index.tsx"),
        format!("{normalized}/__init__.py"),
    ] {
        if parsed.contains_key(&candidate) {
            return Some(candidate);
        }
    }
    for file_path in parsed.keys() {
        if file_path.ends_with(&normalized) {
            return Some(file_path.clone());
        }
    }

    None
}

/// A fingerprint of the workspace's source files, used to skip redundant rebuilds.
pub fn workspace_fingerprint(workspace: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut count = 0usize;

    for path in collect_source_files(workspace) {
        let Ok(metadata) = fs::metadata(&path) else {
            continue;
        };
        let relative = relative_path(workspace, &path);
        for byte in relative.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x1000_0000_01b3);
        }
        hash ^= metadata.len();
        hash = hash.wrapping_mul(0x1000_0000_01b3);
        hash ^= metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
        count += 1;
    }

    format!("{hash:016x}:{count}")
}

async fn persist_graph(
    pool: &SqlitePool,
    scope_id: &str,
    graph: &AssembledGraph,
    fingerprint: &str,
) -> Result<(), String> {
    let mut tx = pool.begin().await.map_err(|error| error.to_string())?;

    sqlx::query("DELETE FROM code_nodes WHERE scope_id = $1")
        .bind(scope_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    sqlx::query("DELETE FROM code_edges WHERE scope_id = $1")
        .bind(scope_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;

    insert_graph_rows(&mut tx, scope_id, graph).await?;

    sqlx::query("DELETE FROM code_file_state WHERE scope_id = $1")
        .bind(scope_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;

    write_scope_state(&mut tx, scope_id, fingerprint, graph).await?;

    tx.commit().await.map_err(|error| error.to_string())?;
    Ok(())
}

/// Insert the nodes and edges of a graph.
async fn insert_graph_rows(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    scope_id: &str,
    graph: &AssembledGraph,
) -> Result<(), String> {
    for node in &graph.nodes {
        sqlx::query(
            r#"
            INSERT INTO code_nodes
                (node_key, scope_id, kind, label, file_path, line, end_line, parent, signature, language, weight, degree)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
            ON CONFLICT(node_key) DO UPDATE SET
                kind = EXCLUDED.kind,
                label = EXCLUDED.label,
                file_path = EXCLUDED.file_path,
                line = EXCLUDED.line,
                end_line = EXCLUDED.end_line,
                parent = EXCLUDED.parent,
                signature = EXCLUDED.signature,
                language = EXCLUDED.language,
                weight = EXCLUDED.weight,
                degree = EXCLUDED.degree
            "#,
        )
        .bind(&node.node_key)
        .bind(scope_id)
        .bind(&node.kind)
        .bind(&node.label)
        .bind(&node.file_path)
        .bind(node.line.map(|l| l as i64))
        .bind(node.end_line.map(|l| l as i64))
        .bind(&node.parent)
        .bind(&node.signature)
        .bind(&node.language)
        .bind(node.weight)
        .bind(node.degree as i64)
        .execute(&mut **tx)
        .await
        .map_err(|error| error.to_string())?;
    }

    for edge in &graph.edges {
        sqlx::query(
            r#"
            INSERT INTO code_edges
                (scope_id, source_key, target_key, relation, weight, evidence_path, provenance)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            ON CONFLICT(scope_id, source_key, target_key, relation) DO UPDATE SET
                weight = EXCLUDED.weight,
                evidence_path = EXCLUDED.evidence_path,
                provenance = EXCLUDED.provenance
            "#,
        )
        .bind(scope_id)
        .bind(&edge.source_key)
        .bind(&edge.target_key)
        .bind(&edge.relation)
        .bind(edge.weight)
        .bind(&edge.evidence_path)
        .bind(edge.provenance.as_str())
        .execute(&mut **tx)
        .await
        .map_err(|error| error.to_string())?;
    }

    Ok(())
}

/// Record the workspace-level fingerprint and counts.
async fn write_scope_state(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    scope_id: &str,
    fingerprint: &str,
    graph: &AssembledGraph,
) -> Result<(), String> {
    sqlx::query(
        r#"
        INSERT INTO code_scope_state (scope_id, fingerprint, file_count, symbol_count)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT(scope_id) DO UPDATE SET
            fingerprint = EXCLUDED.fingerprint,
            file_count = EXCLUDED.file_count,
            symbol_count = EXCLUDED.symbol_count,
            built_at = CURRENT_TIMESTAMP
        "#,
    )
    .bind(scope_id)
    .bind(fingerprint)
    .bind(graph.file_count as i64)
    .bind(graph.nodes.len() as i64)
    .execute(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    Ok(())
}

/// Rebuild only the files that changed since the last build.
///
/// The stored per-file fingerprint (`code_file_state`) is compared against the
/// current size+mtime of every source file. Unchanged files keep their existing
/// nodes and edges; changed, added, and removed files are re-parsed and their
/// rows replaced.
///
/// Returns the number of files that were actually re-parsed.
async fn persist_graph_incremental(
    pool: &SqlitePool,
    scope_id: &str,
    workspace: &Path,
    changed_files: &[PathBuf],
    removed_files: &[String],
    fingerprint: &str,
    graph: AssembledGraph,
) -> Result<usize, String> {
    let mut tx = pool.begin().await.map_err(|error| error.to_string())?;

    // Drop the nodes and edges of every file we are about to re-parse. Edges
    // are keyed by node key, so an edge disappears with its endpoint.
    for path in changed_files {
        let relative = relative_path(workspace, path);
        sqlx::query("DELETE FROM code_nodes WHERE scope_id = $1 AND file_path = $2")
            .bind(scope_id)
            .bind(&relative)
            .execute(&mut *tx)
            .await
            .map_err(|error| error.to_string())?;

        sqlx::query(
            "DELETE FROM code_edges
             WHERE scope_id = $1
               AND (source_key LIKE $2 OR target_key LIKE $2)",
        )
        .bind(scope_id)
        .bind(format!("%::{relative}::%"))
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    }

    // Files that no longer exist on disk lose their nodes entirely.
    for relative in removed_files {
        sqlx::query("DELETE FROM code_nodes WHERE scope_id = $1 AND file_path = $2")
            .bind(scope_id)
            .bind(relative)
            .execute(&mut *tx)
            .await
            .map_err(|error| error.to_string())?;

        sqlx::query(
            "DELETE FROM code_edges
             WHERE scope_id = $1
               AND (source_key LIKE $2 OR target_key LIKE $2)",
        )
        .bind(scope_id)
        .bind(format!("%::{relative}::%"))
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    }

    // Parse just the changed files and merge their nodes and edges in.
    let changed_rels: HashSet<String> = graph
        .nodes
        .iter()
        .filter_map(|node| node.file_path.clone())
        .collect();
    let mut graph = graph;

    // Edges can point at symbols in files that were not re-parsed. Keep the
    // edges whose endpoints we know about, and let the ones that reference an
    // unchanged file be re-derived from the stored nodes on the next full build.
    graph.edges.retain(|edge| {
        changed_rels.contains(&file_of_node_key(&edge.source_key))
            || changed_rels.contains(&file_of_node_key(&edge.target_key))
    });

    insert_graph_rows(&mut tx, scope_id, &graph).await?;

    // Record the new fingerprints for the files we just parsed.
    for path in changed_files {
        let relative = relative_path(workspace, path);
        let Some(fingerprint) = file_fingerprint(path) else {
            continue;
        };
        sqlx::query(
            r#"
            INSERT INTO code_file_state (scope_id, file_path, fingerprint)
            VALUES ($1, $2, $3)
            ON CONFLICT(scope_id, file_path) DO UPDATE SET
                fingerprint = EXCLUDED.fingerprint
            "#,
        )
        .bind(scope_id)
        .bind(&relative)
        .bind(fingerprint)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    }

    // Forget the state of files that are gone.
    for relative in removed_files {
        sqlx::query("DELETE FROM code_file_state WHERE scope_id = $1 AND file_path = $2")
            .bind(scope_id)
            .bind(relative)
            .execute(&mut *tx)
            .await
            .map_err(|error| error.to_string())?;
    }

    // Recount from the stored rows so the totals stay correct.
    let file_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM code_nodes WHERE scope_id = $1 AND kind = 'file'")
            .bind(scope_id)
            .fetch_one(&mut *tx)
            .await
            .unwrap_or(0);
    let symbol_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM code_nodes WHERE scope_id = $1 AND kind != 'file'",
    )
    .bind(scope_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap_or(0);

    sqlx::query(
        r#"
        INSERT INTO code_scope_state (scope_id, fingerprint, file_count, symbol_count)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT(scope_id) DO UPDATE SET
            fingerprint = EXCLUDED.fingerprint,
            file_count = EXCLUDED.file_count,
            symbol_count = EXCLUDED.symbol_count,
            built_at = CURRENT_TIMESTAMP
        "#,
    )
    .bind(scope_id)
    .bind(fingerprint)
    .bind(file_count)
    .bind(symbol_count)
    .execute(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;

    tx.commit().await.map_err(|error| error.to_string())?;
    Ok(changed_files.len())
}

/// Extract the file path encoded in a node key.
///
/// Symbol keys are built as `sym:<file_path>::<qualified_name>` and file keys as
/// `file:<file_path>`, so the file is the segment between the first colon and
/// the `::` separator.
fn file_of_node_key(node_key: &str) -> String {
    let Some((_, rest)) = node_key.split_once(':') else {
        return node_key.to_string();
    };
    match rest.split_once("::") {
        Some((file, _)) => file.to_string(),
        None => rest.to_string(),
    }
}

/// Determine which files changed since the last build.
///
/// Returns the paths to re-parse and the relative paths of files that were
/// deleted since the last build.
async fn detect_changed_files(
    pool: &SqlitePool,
    scope_id: &str,
    workspace: &Path,
) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    let files = collect_source_files(workspace);

    let rows =
        sqlx::query("SELECT file_path, fingerprint FROM code_file_state WHERE scope_id = $1")
            .bind(scope_id)
            .fetch_all(pool)
            .await
            .map_err(|error| error.to_string())?;

    let mut known: HashMap<String, String> = HashMap::with_capacity(rows.len());
    for row in rows {
        let path: String = row.try_get("file_path").unwrap_or_default();
        let fingerprint: String = row.try_get("fingerprint").unwrap_or_default();
        known.insert(path, fingerprint);
    }

    let mut changed = Vec::new();
    let mut current: HashSet<String> = HashSet::with_capacity(files.len());

    for path in &files {
        let relative = relative_path(workspace, path);
        current.insert(relative.clone());
        let Some(fingerprint) = file_fingerprint(path) else {
            changed.push(path.clone());
            continue;
        };
        match known.get(&relative) {
            Some(previous) if previous == &fingerprint => {}
            _ => changed.push(path.clone()),
        }
    }

    let removed: Vec<String> = known
        .keys()
        .filter(|path| !current.contains(*path))
        .cloned()
        .collect();

    Ok((changed, removed))
}

/// Load a previously built graph.
pub async fn load_code_graph(
    pool: &SqlitePool,
    scope_id: &str,
) -> Result<Option<CodeGraphData>, String> {
    let node_rows = sqlx::query(
        "SELECT node_key, kind, label, file_path, line, end_line, parent, signature, language, weight, degree \
         FROM code_nodes WHERE scope_id = $1 ORDER BY weight DESC, label ASC",
    )
    .bind(scope_id)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;

    if node_rows.is_empty() {
        return Ok(None);
    }

    let nodes: Vec<CodeGraphNode> = node_rows
        .iter()
        .map(|row| CodeGraphNode {
            node_key: row.get::<String, _>("node_key"),
            kind: row.get::<String, _>("kind"),
            label: row.get::<String, _>("label"),
            file_path: row.get::<Option<String>, _>("file_path"),
            weight: row.get::<f64, _>("weight"),
            degree: row.get::<i64, _>("degree") as usize,
            ai_enriched: false,
            line: row.get::<Option<i64>, _>("line").map(|l| l as usize),
            end_line: row.get::<Option<i64>, _>("end_line").map(|l| l as usize),
            parent: row.get::<Option<String>, _>("parent"),
            signature: row.get::<Option<String>, _>("signature"),
            language: row.get::<Option<String>, _>("language"),
        })
        .collect();

    let edge_rows = sqlx::query(
        "SELECT source_key, target_key, relation, weight, evidence_path, provenance \
         FROM code_edges WHERE scope_id = $1 ORDER BY weight DESC",
    )
    .bind(scope_id)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;

    let mut extracted_edge_count = 0usize;
    let mut inferred_edge_count = 0usize;
    let edges: Vec<CodeGraphEdge> = edge_rows
        .iter()
        .map(|row| {
            let provenance = match row.get::<String, _>("provenance").as_str() {
                "inferred" => Provenance::Inferred,
                _ => Provenance::Extracted,
            };
            match provenance {
                Provenance::Inferred => inferred_edge_count += 1,
                Provenance::Extracted => extracted_edge_count += 1,
            }
            CodeGraphEdge {
                source_key: row.get::<String, _>("source_key"),
                target_key: row.get::<String, _>("target_key"),
                relation: row.get::<String, _>("relation"),
                weight: row.get::<f64, _>("weight"),
                evidence_path: row.get::<Option<String>, _>("evidence_path"),
                ai_generated: false,
                provenance,
            }
        })
        .collect();

    let file_count = nodes.iter().filter(|node| node.kind == "file").count();
    let symbol_count = nodes.len() - file_count;

    let mut languages: Vec<String> = nodes
        .iter()
        .filter_map(|node| node.language.clone())
        .collect();
    languages.sort();
    languages.dedup();

    Ok(Some(CodeGraphData {
        scope_id: scope_id.to_string(),
        nodes,
        edges,
        file_count,
        symbol_count,
        extracted_edge_count,
        inferred_edge_count,
        languages,
    }))
}

/// The result of a scoped graph query.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphQueryResult {
    pub query: String,
    pub matched_nodes: Vec<CodeGraphNode>,
    pub matched_edges: Vec<CodeGraphEdge>,
    /// Human-readable paths such as `A --[calls]--> B`.
    pub paths: Vec<String>,
    /// The neighborhood that was expanded around the matches.
    pub neighborhood: Vec<CodeGraphNode>,
}

/// Query the graph for nodes matching a natural-language question.
///
/// Matching is deterministic and lexical: the query is tokenized, each token is
/// matched against symbol names and file paths, and the best-matching nodes seed a
/// one-hop neighborhood expansion.
pub fn query_graph(graph: &CodeGraphData, question: &str) -> GraphQueryResult {
    let tokens = tokenize(question);
    if tokens.is_empty() {
        return GraphQueryResult {
            query: question.to_string(),
            matched_nodes: Vec::new(),
            matched_edges: Vec::new(),
            paths: Vec::new(),
            neighborhood: Vec::new(),
        };
    }

    // Score every node by how well it matches the query tokens.
    let mut scored: Vec<(f64, &CodeGraphNode)> = Vec::new();
    for node in &graph.nodes {
        let label_lower = node.label.to_lowercase();
        let file_lower = node.file_path.as_deref().unwrap_or("").to_lowercase();
        let mut score = 0.0_f64;
        for token in &tokens {
            if label_lower == *token {
                score += 6.0;
            } else if label_lower.contains(token.as_str()) {
                score += 3.0;
            }
            if file_lower.contains(token.as_str()) {
                score += 1.0;
            }
            if let Some(signature) = &node.signature
                && signature.to_lowercase().contains(token.as_str())
            {
                score += 1.2;
            }
        }
        if score > 0.0 {
            // Prefer well-connected nodes when scores tie.
            scored.push((score + (node.degree as f64).ln_1p() * 0.35, node));
        }
    }

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(12);

    let matched_nodes: Vec<CodeGraphNode> =
        scored.iter().map(|(_, node)| (*node).clone()).collect();
    let matched_keys: HashSet<String> = matched_nodes
        .iter()
        .map(|node| node.node_key.clone())
        .collect();

    // Expand one hop out from the matched nodes to surface neighbours.
    let mut neighborhood_keys: HashSet<String> = matched_keys.clone();
    let mut matched_edges: Vec<CodeGraphEdge> = Vec::new();
    let mut paths: Vec<String> = Vec::new();

    for edge in &graph.edges {
        let touches_match =
            matched_keys.contains(&edge.source_key) || matched_keys.contains(&edge.target_key);
        if !touches_match {
            continue;
        }
        matched_edges.push(edge.clone());
        let other = if matched_keys.contains(&edge.source_key) {
            &edge.target_key
        } else {
            &edge.source_key
        };
        neighborhood_keys.insert(other.clone());
        if paths.len() < 20 {
            let label = graph
                .nodes
                .iter()
                .find(|node| &node.node_key == other)
                .map(|node| node.label.clone())
                .unwrap_or_else(|| other.clone());
            paths.push(format!(
                "{} --[{}]--> {}",
                matched_nodes
                    .iter()
                    .find(|node| matched_keys.contains(&node.node_key)
                        && (node.node_key == edge.source_key || node.node_key == edge.target_key))
                    .map(|node| node.label.clone())
                    .unwrap_or_default(),
                edge.relation,
                label
            ));
        }
    }

    let neighborhood: Vec<CodeGraphNode> = graph
        .nodes
        .iter()
        .filter(|node| neighborhood_keys.contains(&node.node_key))
        .cloned()
        .collect();

    GraphQueryResult {
        query: question.to_string(),
        matched_nodes,
        matched_edges,
        paths,
        neighborhood,
    }
}

/// Find the shortest path between two symbols, mirroring graphify's `path` command.
///
/// The confidence of a path is its weakest edge, matching graphify's rule.
pub fn shortest_path(graph: &CodeGraphData, from: &str, to: &str) -> Option<PathResult> {
    let from_key = resolve_node_key(graph, from)?;
    let to_key = resolve_node_key(graph, to)?;
    if from_key == to_key {
        return Some(PathResult {
            nodes: vec![from_key.clone()],
            edges: Vec::new(),
            confidence: 1.0,
        });
    }

    let mut adjacency: HashMap<String, Vec<(String, &CodeGraphEdge)>> = HashMap::new();
    for edge in &graph.edges {
        adjacency
            .entry(edge.source_key.clone())
            .or_default()
            .push((edge.target_key.clone(), edge));
        adjacency
            .entry(edge.target_key.clone())
            .or_default()
            .push((edge.source_key.clone(), edge));
    }

    // Breadth-first search keeps the path minimal in hops.
    let mut queue: VecDeque<String> = VecDeque::from([from_key.clone()]);
    let mut visited: HashSet<String> = HashSet::from([from_key.clone()]);
    let mut came_from: HashMap<String, (String, &CodeGraphEdge)> = HashMap::new();

    while let Some(current) = queue.pop_front() {
        if current == to_key {
            break;
        }
        let Some(neighbours) = adjacency.get(&current) else {
            continue;
        };
        for (neighbour, edge) in neighbours {
            if visited.insert(neighbour.clone()) {
                came_from.insert(neighbour.clone(), (current.clone(), edge));
                queue.push_back(neighbour.clone());
            }
        }
    }

    if !came_from.contains_key(&to_key) && from_key != to_key {
        return None;
    }

    let mut nodes = vec![to_key.clone()];
    let mut edges: Vec<&CodeGraphEdge> = Vec::new();
    let mut cursor = to_key.clone();
    while cursor != from_key {
        let Some((previous, edge)) = came_from.get(&cursor) else {
            break;
        };
        edges.push(*edge);
        nodes.push(previous.clone());
        cursor = previous.clone();
        if nodes.len() > MAX_PATH_HOPS * 2 {
            break;
        }
    }
    nodes.reverse();
    edges.reverse();

    let confidence = edges
        .iter()
        .map(|edge| edge.weight)
        .fold(1.0_f64, |acc, weight| acc.min(weight));

    Some(PathResult {
        nodes,
        edges: edges.into_iter().cloned().collect(),
        confidence,
    })
}

/// The result of a shortest-path query.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathResult {
    pub nodes: Vec<String>,
    pub edges: Vec<CodeGraphEdge>,
    pub confidence: f64,
}

/// Find the node key matching a name or label.
pub fn resolve_node_key(graph: &CodeGraphData, name: &str) -> Option<String> {
    let needle = name.trim();
    if needle.is_empty() {
        return None;
    }
    if let Some(node) = graph.nodes.iter().find(|node| node.node_key == needle) {
        return Some(node.node_key.clone());
    }
    // Exact label match.
    if let Some(node) = graph.nodes.iter().find(|node| node.label == needle) {
        return Some(node.node_key.clone());
    }
    // Case-insensitive match on the last path segment of a qualified name.
    let lower = needle.to_lowercase();
    let tail = lower.rsplit("::").next().unwrap_or(&lower).to_string();
    if let Some(node) = graph
        .nodes
        .iter()
        .find(|node| node.label.to_lowercase() == tail)
    {
        return Some(node.node_key.clone());
    }
    // Substring match, preferring the most connected node.
    let mut candidates: Vec<&CodeGraphNode> = graph
        .nodes
        .iter()
        .filter(|node| node.label.to_lowercase().contains(&tail))
        .collect();
    candidates.sort_by_key(|node| std::cmp::Reverse(node.degree));
    candidates.first().map(|node| node.node_key.clone())
}

/// Explanation of a single node, mirroring graphify's `explain` command.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeExplanation {
    pub node: CodeGraphNode,
    pub neighbors: Vec<CodeGraphEdge>,
    pub callers: Vec<CodeGraphNode>,
    pub callees: Vec<CodeGraphNode>,
}

/// Explain a node: what it is, who calls it, and what it calls.
pub fn explain_node(graph: &CodeGraphData, node_key: &str) -> Option<NodeExplanation> {
    let node = graph.nodes.iter().find(|node| node.node_key == node_key)?;

    let mut neighbors = Vec::new();
    let mut callers = Vec::new();
    let mut callees = Vec::new();

    for edge in &graph.edges {
        if edge.source_key == node.node_key {
            neighbors.push(edge.clone());
            if let Some(target) = graph
                .nodes
                .iter()
                .find(|candidate| candidate.node_key == edge.target_key)
            {
                callees.push(target.clone());
            }
        } else if edge.target_key == node.node_key {
            neighbors.push(edge.clone());
            if let Some(source) = graph
                .nodes
                .iter()
                .find(|candidate| candidate.node_key == edge.source_key)
            {
                callers.push(source.clone());
            }
        }
    }

    Some(NodeExplanation {
        node: node.clone(),
        neighbors,
        callers,
        callees,
    })
}

/// Split a question into lowercase identifier-ish tokens.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();

    for ch in text.chars() {
        if ch == '_' || ch == '-' || ch == '.' || ch == ':' || ch == '/' {
            // Separators end the current token: `read_file` -> `read`, `file`.
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }
        if !ch.is_alphanumeric() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }

        if ch.is_uppercase() && !current.is_empty() {
            // A boundary between a lowercase/digit run and an uppercase letter
            // starts a new word: `parseOllama` -> `parse`, `Ollama`.
            let previous = current.chars().last().unwrap_or(' ');
            if previous.is_lowercase() || previous.is_ascii_digit() {
                tokens.push(std::mem::take(&mut current));
            }
        }
        current.push(ch.to_ascii_lowercase());
    }
    if !current.is_empty() {
        tokens.push(current);
    }

    tokens.retain(|token| token.len() >= 2 && token.len() <= 48);
    tokens.dedup();
    tokens.truncate(24);
    tokens
}

/// A JSON-friendly view of a node for tool results.
pub fn node_to_json(node: &CodeGraphNode) -> Value {
    json!({
        "key": node.node_key,
        "kind": node.kind,
        "label": node.label,
        "file": node.file_path,
        "line": node.line,
        "endLine": node.end_line,
        "parent": node.parent,
        "signature": node.signature,
        "language": node.language,
        "degree": node.degree,
        "weight": node.weight,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_graph() -> CodeGraphData {
        let nodes = vec![
            CodeGraphNode {
                node_key: "file:src/app.rs".into(),
                kind: "file".into(),
                label: "app.rs".into(),
                file_path: Some("src/app.rs".into()),
                weight: 1.5,
                degree: 2,
                ai_enriched: false,
                line: None,
                end_line: None,
                parent: None,
                signature: None,
                language: None,
            },
            CodeGraphNode {
                node_key: "sym:src/app.rs::main".into(),
                kind: "function".into(),
                label: "main".into(),
                file_path: Some("src/app.rs".into()),
                weight: 1.2,
                degree: 1,
                ai_enriched: false,
                line: Some(10),
                end_line: Some(12),
                parent: None,
                signature: Some("fn main()".into()),
                language: Some("rust".into()),
            },
            CodeGraphNode {
                node_key: "sym:src/app.rs::helper".into(),
                kind: "function".into(),
                label: "helper".into(),
                file_path: Some("src/app.rs".into()),
                weight: 1.1,
                degree: 1,
                ai_enriched: false,
                line: Some(20),
                end_line: Some(22),
                parent: None,
                signature: Some("fn helper()".into()),
                language: Some("rust".into()),
            },
        ];
        let edges = vec![
            CodeGraphEdge {
                source_key: "sym:src/app.rs::main".into(),
                target_key: "sym:src/app.rs::helper".into(),
                relation: "calls".into(),
                weight: 1.0,
                evidence_path: Some("src/app.rs".into()),
                ai_generated: false,
                provenance: Provenance::Inferred,
            },
            CodeGraphEdge {
                source_key: "file:src/app.rs".into(),
                target_key: "sym:src/app.rs::main".into(),
                relation: "contains".into(),
                weight: 1.0,
                evidence_path: Some("src/app.rs".into()),
                ai_generated: false,
                provenance: Provenance::Extracted,
            },
        ];
        CodeGraphData {
            scope_id: "workspace:test".into(),
            nodes,
            edges,
            file_count: 1,
            symbol_count: 2,
            extracted_edge_count: 1,
            inferred_edge_count: 1,
            languages: vec!["rust".into()],
        }
    }

    #[test]
    fn tokenize_splits_camel_and_snake_case() {
        let tokens = tokenize("How does parseOllamaStreamLine work in read_file?");
        assert!(tokens.contains(&"parse".to_string()));
        assert!(tokens.contains(&"ollama".to_string()));
        assert!(tokens.contains(&"stream".to_string()));
        assert!(tokens.contains(&"line".to_string()));
        assert!(tokens.contains(&"read".to_string()));
        assert!(tokens.contains(&"file".to_string()));
    }

    #[test]
    fn query_graph_finds_symbol_and_neighbourhood() {
        let graph = sample_graph();
        let result = query_graph(&graph, "what does helper do");
        assert!(result.matched_nodes.iter().any(|n| n.label == "helper"));
        assert!(!result.paths.is_empty());
    }

    #[test]
    fn shortest_path_connects_symbols() {
        let graph = sample_graph();
        let path = shortest_path(&graph, "main", "helper").expect("path exists");
        assert_eq!(path.nodes.len(), 2);
        assert_eq!(path.edges.len(), 1);
        assert_eq!(path.edges[0].relation, "calls");
    }

    #[test]
    fn explain_node_reports_callers_and_callees() {
        let graph = sample_graph();
        let explanation = explain_node(&graph, "sym:src/app.rs::helper").expect("explanation");
        assert_eq!(explanation.callers.len(), 1);
        assert_eq!(explanation.callers[0].label, "main");
    }

    #[test]
    fn resolve_node_key_matches_qualified_tail() {
        let graph = sample_graph();
        assert_eq!(
            resolve_node_key(&graph, "app::helper"),
            Some("sym:src/app.rs::helper".to_string())
        );
    }

    #[test]
    fn file_of_node_key_reads_the_file_out_of_a_symbol_key() {
        assert_eq!(
            file_of_node_key("sym:src/app.rs::app::helper"),
            "src/app.rs"
        );
        assert_eq!(file_of_node_key("file:src/app.rs"), "src/app.rs");
    }

    #[tokio::test]
    async fn an_unchanged_workspace_reuses_the_stored_graph() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        std::fs::create_dir_all(workspace.join("src")).unwrap();
        std::fs::write(
            workspace.join("src/app.rs"),
            "fn main() { helper(); }\nfn helper() {}\n",
        )
        .unwrap();

        let pool = crate::db::init_pool(&temp.path().join("orbit.db"))
            .await
            .unwrap();
        ensure_code_graph_schema(&pool).await.unwrap();

        let first = ensure_code_graph_stats(&pool, workspace, false)
            .await
            .unwrap();
        assert!(first.0 >= 1, "the workspace has at least one file");
        assert!(first.1 >= 1, "the workspace has at least one symbol");

        // Every file was recorded, so a rebuild has nothing to re-parse.
        let scope_id = scope_id_for(workspace);
        let (changed, removed) = detect_changed_files(&pool, &scope_id, workspace)
            .await
            .unwrap();
        assert!(changed.is_empty(), "no file changed");
        assert!(removed.is_empty(), "no file was removed");
    }

    #[tokio::test]
    async fn only_the_changed_file_is_reparsed() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        std::fs::create_dir_all(workspace.join("src")).unwrap();
        std::fs::write(
            workspace.join("src/app.rs"),
            "fn main() { helper(); }\nfn helper() {}\n",
        )
        .unwrap();
        std::fs::write(workspace.join("src/other.rs"), "fn other() {}\n").unwrap();

        let pool = crate::db::init_pool(&temp.path().join("orbit.db"))
            .await
            .unwrap();
        ensure_code_graph_schema(&pool).await.unwrap();
        ensure_code_graph_stats(&pool, workspace, false)
            .await
            .unwrap();

        let scope_id = scope_id_for(workspace);

        // Touch one file so it counts as modified.
        std::fs::write(
            workspace.join("src/app.rs"),
            "fn main() { helper(); }\nfn helper() { let x = 1; }\n",
        )
        .unwrap();

        let (changed, removed) = detect_changed_files(&pool, &scope_id, workspace)
            .await
            .unwrap();
        assert_eq!(changed.len(), 1, "exactly one file changed");
        assert!(
            changed[0].ends_with("app.rs"),
            "the changed file is app.rs, got {:?}",
            changed[0]
        );
        assert!(removed.is_empty(), "no file was removed");
    }

    #[tokio::test]
    async fn a_deleted_file_is_detected_as_removed() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path();
        std::fs::create_dir_all(workspace.join("src")).unwrap();
        std::fs::write(workspace.join("src/app.rs"), "fn main() {}\n").unwrap();
        std::fs::write(workspace.join("src/gone.rs"), "fn gone() {}\n").unwrap();

        let pool = crate::db::init_pool(&temp.path().join("orbit.db"))
            .await
            .unwrap();
        ensure_code_graph_schema(&pool).await.unwrap();
        ensure_code_graph_stats(&pool, workspace, false)
            .await
            .unwrap();

        std::fs::remove_file(workspace.join("src/gone.rs")).unwrap();

        let scope_id = scope_id_for(workspace);
        let (changed, removed) = detect_changed_files(&pool, &scope_id, workspace)
            .await
            .unwrap();
        assert!(changed.is_empty(), "nothing was modified, only removed");
        assert_eq!(removed, vec!["src/gone.rs".to_string()]);
    }
}
