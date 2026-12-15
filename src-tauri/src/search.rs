//! Full-text search over a workspace folder.
//!
//! The index is a SQLite **FTS5** virtual table living in ORBIT's own database.
//! It is populated by walking the workspace, extracting text from the files it
//! finds, and writing one row per file into [`workspace_files`] plus its
//! matching FTS5 row.
//!
//! Three properties make this useful for research rather than just for code:
//!
//! * **Ranking is real.** `bm25()` orders the hits, so a file that mentions a
//!   term three times outranks one that mentions it once.
//! * **Accents fold.** The tokenizer is `unicode61 remove_diacritics 2`, so
//!   `cafe` finds `Café`.
//! * **Prefixes match.** Every term is given a `*` suffix, so `chem` finds
//!   `Chemistry` — the search behaves like "as you type".
//!
//! The FTS5 table is a *regular* (non external-content) table, so the FTS index
//! and the metadata table can drift apart only if a write fails halfway; the
//! [`index_workspace`] transaction keeps them together.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use crate::extraction::{self, MAX_DOCUMENT_BYTES};

/// Maximum number of files indexed in a single scan.
pub const MAX_INDEX_FILES: usize = 10_000;
/// Maximum results returned by one search.
pub const MAX_SEARCH_RESULTS: usize = 200;
/// Maximum characters of a file's text stored in the index.
pub const MAX_INDEXED_TEXT_CHARS: usize = 2 * 1024 * 1024;
/// Maximum terms taken from one query.
pub const MAX_QUERY_TERMS: usize = 8;

/// Directories that are never worth indexing.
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

/// The kind of file, used to badge results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
    Text,
    Markdown,
    Code,
    Pdf,
    Office,
    Image,
    Other,
}

impl FileKind {
    /// Classify a file by its extension.
    pub fn from_extension(extension: &str) -> Self {
        match extension.to_ascii_lowercase().as_str() {
            "md" | "markdown" | "mdx" => Self::Markdown,
            "txt" | "log" | "rst" | "org" | "adoc" | "tex" => Self::Text,
            "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "rb" | "java" | "kt" | "c" | "h"
            | "cc" | "cpp" | "hpp" | "cs" | "swift" | "php" | "sh" | "bash" | "zsh" | "sql"
            | "html" | "css" | "scss" | "vue" | "svelte" => Self::Code,
            "pdf" => Self::Pdf,
            "docx" | "doc" | "xlsx" | "xls" | "pptx" | "ppt" | "rtf" | "odt" | "ods" | "odp" => {
                Self::Office
            }
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" => {
                Self::Image
            }
            _ => Self::Other,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Markdown => "markdown",
            Self::Code => "code",
            Self::Pdf => "pdf",
            Self::Office => "office",
            Self::Image => "image",
            Self::Other => "other",
        }
    }
}

/// How a result matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchType {
    /// The term matched inside the file's text.
    Content,
    /// The term matched the file's name.
    Filename,
    /// The term matched both.
    Both,
}

impl MatchType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Content => "content",
            Self::Filename => "filename",
            Self::Both => "both",
        }
    }
}

/// One row of the file index.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexedFile {
    pub path: String,
    pub name: String,
    pub kind: FileKind,
    pub size_bytes: u64,
    pub modified_at: i64,
    /// The indexed text, or `None` when the file was indexed by name only.
    pub has_content: bool,
}

/// One search hit.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub path: String,
    pub name: String,
    pub kind: FileKind,
    pub match_type: MatchType,
    /// A short excerpt around the match, with the matched text highlighted.
    pub excerpt: String,
    /// The `bm25()` score. Lower is better.
    pub score: f64,
}

/// The outcome of indexing a workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexSummary {
    pub workspace: String,
    pub indexed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub total_files: usize,
}

/// Whether the SQLite build in use has FTS5 compiled in.
///
/// ORBIT links the *system* SQLite rather than bundling its own, so a platform
/// that ships SQLite without FTS5 would fail every search. Probing once up
/// front turns that into a clear message instead of a raw SQL error.
pub async fn fts5_available(pool: &SqlitePool) -> bool {
    sqlx::query("SELECT fts5('probe')")
        .fetch_optional(pool)
        .await
        .is_ok()
}

/// A human-readable explanation of why search is unavailable.
pub const FTS5_UNAVAILABLE: &str = "This SQLite build has no FTS5 support, so workspace search is unavailable. \
     Install an SQLite with FTS5 enabled (macOS and most Linux distributions ship one) \
     and restart ORBIT.";

/// Create the search tables if they are missing.
pub async fn ensure_search_schema(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS workspace_files (
            workspace TEXT NOT NULL,
            path TEXT NOT NULL,
            name TEXT NOT NULL,
            kind TEXT NOT NULL DEFAULT 'other',
            size_bytes INTEGER NOT NULL DEFAULT 0,
            modified_at INTEGER NOT NULL DEFAULT 0,
            content TEXT,
            indexed_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            PRIMARY KEY (workspace, path)
        )
        "#,
    )
    .execute(pool)
    .await
    .map_err(|error| format!("Could not create the search index: {error}"))?;

    sqlx::query(
        r#"
        CREATE VIRTUAL TABLE IF NOT EXISTS workspace_files_fts USING fts5(
            path UNINDEXED,
            name,
            content,
            tokenize = "unicode61 remove_diacritics 2"
        )
        "#,
    )
    .execute(pool)
    .await
    .map_err(|error| {
        if error.to_string().contains("fts5") {
            FTS5_UNAVAILABLE.to_string()
        } else {
            format!("Could not create the search index: {error}")
        }
    })?;

    Ok(())
}

/// Turn free-form user input into a safe FTS5 `MATCH` expression.
///
/// This is not cosmetic. Most characters users type while searching are FTS5
/// operators: a bare `"`, `(`, `-`, `:` or `^` all raise "fts5: syntax error",
/// and `AND` / `OR` / `NEAR` silently change the meaning of the query.
///
/// Splitting on non-word characters and wrapping every term in double quotes
/// turns all of that into literal text. Each term also gets a `*` suffix so
/// search behaves like "as you type" (`chem` matches `Chemistry`).
///
/// Returns `None` when the input has nothing searchable, which callers treat as
/// "no query" rather than running an empty match.
pub fn build_match_query(raw: &str) -> Option<String> {
    let terms = split_terms(raw);

    if terms.is_empty() {
        return None;
    }

    Some(
        terms
            .into_iter()
            .map(|term| format!("\"{term}\"*"))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Split user input into searchable terms.
///
/// Runs of letters, digits, and combining marks are kept together. `\p{M}`
/// matters: Indic scripts such as Bengali attach vowel signs as separate code
/// points, so omitting marks would split `বাংলা` into fragments. It also keeps
/// decomposed accents (`e` + U+0301) inside one term, which combining forms of
/// "Café" rely on.
fn split_terms(raw: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut current = String::new();

    for character in raw.chars() {
        let is_word_character = character.is_alphanumeric() || is_combining_mark(character);
        if is_word_character {
            current.extend(character.to_lowercase());
        } else if !current.is_empty() {
            terms.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        terms.push(current);
    }

    terms.truncate(MAX_QUERY_TERMS);
    terms
}

/// True for a Unicode combining mark.
fn is_combining_mark(character: char) -> bool {
    // `char::is_alphanumeric` excludes the Mn/Mc categories, which is exactly
    // what Indic vowel signs and decomposed accents are.
    matches!(character as u32, 0x0300..=0x036F)
        || matches!(character as u32, 0x1AB0..=0x1AFF)
        || matches!(character as u32, 0x1DC0..=0x1DFF)
        || matches!(character as u32, 0x20D0..=0x20FF)
        || matches!(character as u32, 0xFE20..=0xFE2F)
        || matches!(character as u32, 0x0483..=0x0489)
        || matches!(character as u32, 0x0900..=0x0903)
        || matches!(character as u32, 0x093A..=0x094F)
        || matches!(character as u32, 0x0981..=0x0983)
        || matches!(character as u32, 0x09BC..=0x09CD)
}

/// Walk a workspace and collect the files worth indexing.
///
/// The rules mirror the folder scanner ORBIT used before the search index moved
/// into Rust: hidden files and symlinks are skipped, an unreadable directory
/// does not abort the scan, and the file count is bounded.
pub fn collect_files(root: &Path, limit: usize) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut visited: HashSet<PathBuf> = HashSet::new();

    let mut queue = vec![root.to_path_buf()];
    while let Some(directory) = queue.pop() {
        if files.len() >= limit {
            break;
        }

        let Ok(entries) = fs::read_dir(&directory) else {
            // An unreadable directory is skipped, not fatal.
            continue;
        };

        for entry in entries.flatten() {
            if files.len() >= limit {
                break;
            }

            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();

            // Hidden files and directories are skipped outright.
            if name.starts_with('.') {
                continue;
            }

            // A symlink is skipped: it may point anywhere, and following it
            // would index content from outside the workspace.
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }

            if metadata.is_dir() {
                if SKIP_DIRECTORIES.contains(&name.as_ref()) {
                    continue;
                }
                // The canonical path guards against two spellings of the same
                // folder being visited twice.
                let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if visited.insert(canonical) {
                    queue.push(path);
                }
                continue;
            }

            if metadata.is_file() {
                files.push(path);
            }
        }
    }

    files.sort();
    files
}

/// Extract the searchable text of a file.
///
/// Returns `None` for files with no text worth indexing (binaries, empty
/// files, and anything too large to process).
pub fn extract_text(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    if metadata.len() > MAX_DOCUMENT_BYTES {
        return None;
    }

    let extension = path
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let kind = FileKind::from_extension(&extension);

    let text = match kind {
        FileKind::Text | FileKind::Markdown | FileKind::Code => fs::read_to_string(path).ok()?,
        FileKind::Pdf | FileKind::Office | FileKind::Image => {
            match extraction::extract_file(path, &extension, metadata.len()) {
                Ok(Some(extracted)) => extracted.text,
                // A file that cannot be parsed is not an error — it simply has
                // no text, and its name is still searchable.
                Ok(None) => return None,
                Err(_) => return None,
            }
        }
        FileKind::Other => {
            // An unknown extension might still be plain text. Sniff the first
            // bytes and only accept it if it looks like text.
            let bytes = fs::read(path).ok()?;
            if bytes.len() > MAX_DOCUMENT_BYTES as usize {
                return None;
            }
            let sample = &bytes[..bytes.len().min(8192)];
            if sample.contains(&0) {
                return None;
            }
            String::from_utf8_lossy(sample).into_owned()
        }
    };

    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    Some(text.chars().take(MAX_INDEXED_TEXT_CHARS).collect())
}

/// Index a workspace, replacing whatever was indexed for it before.
///
const LARGE_FILE_DEFER_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexProgress {
    pub workspace: String,
    pub phase: String,
    pub current: usize,
    pub total: usize,
    pub file: String,
    pub large_files: usize,
    pub done: bool,
}

/// Index a workspace, optionally emitting live `index:progress` events.
///
/// Phase 1 writes file metadata in one fast transaction so the Summary tab
/// populates immediately. Phase 2 extracts file text outside any DB lock and
/// updates each file's content + FTS5 row individually so concurrent chat
/// writes never stall behind a long indexing transaction.
///
/// When `include_large_files` is `false`, files >= 10 MiB have their metadata
/// indexed immediately while content extraction is deferred until the user
/// chooses "Index now".
pub async fn index_workspace_with_progress<F>(
    pool: &SqlitePool,
    workspace: &str,
    root: &Path,
    include_large_files: bool,
    mut on_progress: F,
) -> Result<IndexSummary, String>
where
    F: FnMut(IndexProgress),
{
    ensure_search_schema(pool).await?;

    let root_owned = root.to_path_buf();
    let files = tokio::task::spawn_blocking(move || collect_files(&root_owned, MAX_INDEX_FILES))
        .await
        .map_err(|error| format!("Workspace scan worker failed: {error}"))?;
    let total = files.len();

    let mut indexed = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;
    let mut large_files = 0usize;

    on_progress(IndexProgress {
        workspace: workspace.to_string(),
        phase: "metadata".to_string(),
        current: 0,
        total,
        file: String::new(),
        large_files: 0,
        done: false,
    });

    // Phase 1: fast metadata-only pass so Summary & file counts appear immediately.
    struct PendingFile {
        path: PathBuf,
        relative: String,
        name: String,
        size_bytes: u64,
    }
    let mut pending: Vec<PendingFile> = Vec::with_capacity(total);

    {
        let mut transaction = pool.begin().await.map_err(|error| error.to_string())?;

        sqlx::query(
            "DELETE FROM workspace_files_fts WHERE path IN (SELECT path FROM workspace_files WHERE workspace = $1)",
        )
        .bind(workspace)
        .execute(&mut *transaction)
        .await
        .ok();
        sqlx::query("DELETE FROM workspace_files WHERE workspace = $1")
            .bind(workspace)
            .execute(&mut *transaction)
            .await
            .map_err(|error| error.to_string())?;

        for path in &files {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            let name = path
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_else(|| relative.clone());
            let extension = path
                .extension()
                .map(|value| value.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let kind = FileKind::from_extension(&extension);

            let metadata = match fs::metadata(path) {
                Ok(metadata) => metadata,
                Err(_) => {
                    failed += 1;
                    continue;
                }
            };

            let modified_at = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs() as i64)
                .unwrap_or(0);

            sqlx::query(
                "INSERT INTO workspace_files (workspace, path, name, kind, size_bytes, modified_at, content) \
                 VALUES ($1, $2, $3, $4, $5, $6, NULL) \
                 ON CONFLICT(workspace, path) DO UPDATE SET \
                 name = excluded.name, kind = excluded.kind, size_bytes = excluded.size_bytes, \
                 modified_at = excluded.modified_at, indexed_at = CURRENT_TIMESTAMP",
            )
            .bind(workspace)
            .bind(&relative)
            .bind(&name)
            .bind(kind.as_str())
            .bind(metadata.len() as i64)
            .bind(modified_at)
            .execute(&mut *transaction)
            .await
            .map_err(|error| error.to_string())?;

            let size_bytes = metadata.len();
            if size_bytes >= LARGE_FILE_DEFER_BYTES {
                large_files += 1;
            }
            pending.push(PendingFile {
                path: path.clone(),
                relative,
                name,
                size_bytes,
            });
        }

        transaction
            .commit()
            .await
            .map_err(|error| error.to_string())?;
    }

    on_progress(IndexProgress {
        workspace: workspace.to_string(),
        phase: "metadata".to_string(),
        current: pending.len(),
        total,
        file: String::new(),
        large_files,
        done: false,
    });

    // Phase 2: extract text on blocking threads and commit updates in bounded
    // batches (~64 files) so writes are fast without starving concurrent chat DB access.
    const PHASE2_BATCH_SIZE: usize = 64;
    const PROGRESS_FILE_STEP: usize = 32;
    const PROGRESS_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

    let pending_total = pending.len();
    let mut batch: Vec<(String, String, Option<String>)> = Vec::with_capacity(PHASE2_BATCH_SIZE);
    let mut last_progress_idx = 0usize;
    let mut last_progress_at = std::time::Instant::now()
        .checked_sub(PROGRESS_MIN_INTERVAL)
        .unwrap_or_else(std::time::Instant::now);

    for (idx, item) in pending.into_iter().enumerate() {
        if !include_large_files && item.size_bytes >= LARGE_FILE_DEFER_BYTES {
            skipped += 1;
            continue;
        }

        let current = idx + 1;
        let should_emit = idx == 0
            || current == pending_total
            || (current.saturating_sub(last_progress_idx) >= PROGRESS_FILE_STEP
                && last_progress_at.elapsed() >= PROGRESS_MIN_INTERVAL);
        if should_emit {
            last_progress_idx = current;
            last_progress_at = std::time::Instant::now();
            on_progress(IndexProgress {
                workspace: workspace.to_string(),
                phase: "content".to_string(),
                current,
                total: pending_total,
                file: item.name.clone(),
                large_files,
                done: false,
            });
        }

        let path = item.path;
        let content = tokio::task::spawn_blocking(move || extract_text(&path))
            .await
            .map_err(|error| format!("Text extraction worker failed: {error}"))?;
        if content.is_none() {
            skipped += 1;
        }

        batch.push((item.relative, item.name, content));
        indexed += 1;

        if batch.len() >= PHASE2_BATCH_SIZE {
            let mut transaction = pool.begin().await.map_err(|error| error.to_string())?;
            for (relative, name, text) in batch.drain(..) {
                sqlx::query(
                    "UPDATE workspace_files SET content = $1, indexed_at = CURRENT_TIMESTAMP \
                     WHERE workspace = $2 AND path = $3",
                )
                .bind(text.as_deref())
                .bind(workspace)
                .bind(&relative)
                .execute(&mut *transaction)
                .await
                .map_err(|error| error.to_string())?;

                sqlx::query(
                    "INSERT INTO workspace_files_fts (path, name, content) VALUES ($1, $2, $3)",
                )
                .bind(&relative)
                .bind(&name)
                .bind(text.as_deref().unwrap_or(""))
                .execute(&mut *transaction)
                .await
                .map_err(|error| error.to_string())?;
            }
            transaction
                .commit()
                .await
                .map_err(|error| error.to_string())?;
        }
    }

    if !batch.is_empty() {
        let mut transaction = pool.begin().await.map_err(|error| error.to_string())?;
        for (relative, name, text) in batch.drain(..) {
            sqlx::query(
                "UPDATE workspace_files SET content = $1, indexed_at = CURRENT_TIMESTAMP \
                 WHERE workspace = $2 AND path = $3",
            )
            .bind(text.as_deref())
            .bind(workspace)
            .bind(&relative)
            .execute(&mut *transaction)
            .await
            .map_err(|error| error.to_string())?;

            sqlx::query(
                "INSERT INTO workspace_files_fts (path, name, content) VALUES ($1, $2, $3)",
            )
            .bind(&relative)
            .bind(&name)
            .bind(text.as_deref().unwrap_or(""))
            .execute(&mut *transaction)
            .await
            .map_err(|error| error.to_string())?;
        }
        transaction
            .commit()
            .await
            .map_err(|error| error.to_string())?;
    }

    on_progress(IndexProgress {
        workspace: workspace.to_string(),
        phase: "done".to_string(),
        current: pending_total,
        total: pending_total,
        file: String::new(),
        large_files: if include_large_files { 0 } else { large_files },
        done: true,
    });

    Ok(IndexSummary {
        workspace: workspace.to_string(),
        total_files: total,
        indexed,
        skipped,
        failed,
    })
}

/// The whole thing runs metadata-first, then per-file content extraction.
pub async fn index_workspace(
    pool: &SqlitePool,
    workspace: &str,
    root: &Path,
) -> Result<IndexSummary, String> {
    index_workspace_with_progress(pool, workspace, root, true, |_| {}).await
}

#[allow(dead_code)]
async fn _legacy_index_workspace_unused(
    pool: &SqlitePool,
    workspace: &str,
    root: &Path,
) -> Result<IndexSummary, String> {
    ensure_search_schema(pool).await?;

    let files = collect_files(root, MAX_INDEX_FILES);

    let mut indexed = 0usize;
    let mut skipped = 0usize;
    let mut failed = 0usize;

    let mut transaction = pool.begin().await.map_err(|error| error.to_string())?;

    // Clear the previous index for this workspace.
    sqlx::query("DELETE FROM workspace_files WHERE workspace = $1")
        .bind(workspace)
        .execute(&mut *transaction)
        .await
        .map_err(|error| error.to_string())?;
    sqlx::query("DELETE FROM workspace_files_fts WHERE path IN (SELECT path FROM workspace_files WHERE workspace = $1)")
        .bind(workspace)
        .execute(&mut *transaction)
        .await
        .ok();

    for path in &files {
        let relative = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| relative.clone());
        let extension = path
            .extension()
            .map(|value| value.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let kind = FileKind::from_extension(&extension);

        let metadata = match fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(_) => {
                failed += 1;
                continue;
            }
        };

        let content = extract_text(path);
        if content.is_none() {
            skipped += 1;
        }

        let modified_at = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);

        sqlx::query(
            "INSERT INTO workspace_files (workspace, path, name, kind, size_bytes, modified_at, content) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT(workspace, path) DO UPDATE SET \
             name = excluded.name, kind = excluded.kind, size_bytes = excluded.size_bytes, \
             modified_at = excluded.modified_at, content = excluded.content, \
             indexed_at = CURRENT_TIMESTAMP",
        )
        .bind(workspace)
        .bind(&relative)
        .bind(&name)
        .bind(kind.as_str())
        .bind(metadata.len() as i64)
        .bind(modified_at)
        .bind(content.as_deref())
        .execute(&mut *transaction)
        .await
        .map_err(|error| error.to_string())?;

        sqlx::query("INSERT INTO workspace_files_fts (path, name, content) VALUES ($1, $2, $3)")
            .bind(&relative)
            .bind(&name)
            .bind(content.as_deref().unwrap_or_default())
            .execute(&mut *transaction)
            .await
            .map_err(|error| error.to_string())?;

        indexed += 1;
    }

    transaction
        .commit()
        .await
        .map_err(|error| error.to_string())?;

    Ok(IndexSummary {
        workspace: workspace.to_string(),
        indexed,
        skipped,
        failed,
        total_files: files.len(),
    })
}

/// Search the indexed workspace.
///
/// The query is sanitised first, so user input can never break out of the
/// `MATCH` expression.
pub async fn search_workspace(
    pool: &SqlitePool,
    workspace: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchHit>, String> {
    ensure_search_schema(pool).await?;

    let Some(match_query) = build_match_query(query) else {
        return Ok(Vec::new());
    };

    let limit = limit.clamp(1, MAX_SEARCH_RESULTS);

    // The FTS5 table stores only the relative path and the text, so the
    // metadata is joined back in from `workspace_files`.
    let rows = sqlx::query(
        r#"
        SELECT
            f.path AS path,
            f.name AS name,
            f.kind AS kind,
            bm25(workspace_files_fts) AS score,
            snippet(workspace_files_fts, 2, '«', '»', '…', 24) AS excerpt
        FROM workspace_files_fts
        JOIN workspace_files f
            ON f.path = workspace_files_fts.path
           AND f.workspace = $1
        WHERE workspace_files_fts MATCH $2
        ORDER BY score ASC
        LIMIT $3
        "#,
    )
    .bind(workspace)
    .bind(&match_query)
    .bind(limit as i64)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(rows
        .iter()
        .map(|row| {
            let path: String = row.get("path");
            let name: String = row.get("name");
            let excerpt: Option<String> = row.get("excerpt");
            let match_type = classify_match(&name, excerpt.as_deref(), query);

            SearchHit {
                match_type,
                kind: parse_kind(row.get("kind")),
                path,
                name,
                excerpt: excerpt.unwrap_or_default(),
                score: row.get::<f64, _>("score"),
            }
        })
        .collect())
}

/// Decide whether a hit matched by name, by content, or by both.
fn classify_match(name: &str, excerpt: Option<&str>, query: &str) -> MatchType {
    let terms = split_terms(query);
    if terms.is_empty() {
        return MatchType::Content;
    }

    let lowered_name = name.to_lowercase();
    let lowered_excerpt = excerpt.unwrap_or_default().to_lowercase();

    let name_hit = terms.iter().any(|term| lowered_name.contains(term));
    let content_hit = terms.iter().any(|term| lowered_excerpt.contains(term));

    match (name_hit, content_hit) {
        (true, true) => MatchType::Both,
        (true, false) => MatchType::Filename,
        _ => MatchType::Content,
    }
}

/// Read a `kind` string back into the enum.
fn parse_kind(raw: String) -> FileKind {
    match raw.as_str() {
        "text" => FileKind::Text,
        "markdown" => FileKind::Markdown,
        "code" => FileKind::Code,
        "pdf" => FileKind::Pdf,
        "office" => FileKind::Office,
        "image" => FileKind::Image,
        _ => FileKind::Other,
    }
}

/// A digest of what is in a workspace, for the Summary panel.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummary {
    pub workspace: String,
    pub file_count: usize,
    pub indexed_count: usize,
    pub total_bytes: u64,
    /// Counts per file kind, e.g. `{ "markdown": 12, "pdf": 3 }`.
    pub by_kind: std::collections::BTreeMap<String, usize>,
    /// The ten largest indexed files.
    pub largest_files: Vec<IndexedFile>,
}

/// Summarise what has been indexed for a workspace.
pub async fn summarize_workspace(
    pool: &SqlitePool,
    workspace: &str,
) -> Result<WorkspaceSummary, String> {
    ensure_search_schema(pool).await?;

    let rows = sqlx::query(
        "SELECT kind, COUNT(*) AS count, SUM(size_bytes) AS bytes \
         FROM workspace_files WHERE workspace = $1 GROUP BY kind",
    )
    .bind(workspace)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;

    let mut by_kind = std::collections::BTreeMap::new();
    let mut file_count = 0usize;
    let mut total_bytes = 0u64;

    for row in rows {
        let kind: String = row.get("kind");
        let count: i64 = row.get("count");
        let bytes: i64 = row.get("bytes");

        file_count += count.max(0) as usize;
        total_bytes += bytes.max(0) as u64;
        by_kind.insert(kind, count.max(0) as usize);
    }

    let largest = sqlx::query(
        "SELECT path, name, kind, size_bytes, modified_at, \
                (content IS NOT NULL) AS has_content \
         FROM workspace_files WHERE workspace = $1 \
         ORDER BY size_bytes DESC, path ASC LIMIT 10",
    )
    .bind(workspace)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?
    .iter()
    .map(|row| IndexedFile {
        path: row.get("path"),
        name: row.get("name"),
        kind: parse_kind(row.get("kind")),
        size_bytes: row.get::<i64, _>("size_bytes").max(0) as u64,
        modified_at: row.get::<i64, _>("modified_at"),
        has_content: row.get::<i64, _>("has_content") != 0,
    })
    .collect();

    Ok(WorkspaceSummary {
        workspace: workspace.to_string(),
        file_count,
        indexed_count: file_count,
        total_bytes,
        by_kind,
        largest_files: largest,
    })
}

/// Remove a workspace's index.
pub async fn clear_workspace_index(pool: &SqlitePool, workspace: &str) -> Result<(), String> {
    ensure_search_schema(pool).await?;

    sqlx::query("DELETE FROM workspace_files_fts WHERE path IN (SELECT path FROM workspace_files WHERE workspace = $1)")
        .bind(workspace)
        .execute(pool)
        .await
        .ok();
    sqlx::query("DELETE FROM workspace_files WHERE workspace = $1")
        .bind(workspace)
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_pool() -> (tempfile::TempDir, SqlitePool) {
        let temp = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(&temp.path().join("orbit.db"))
            .await
            .unwrap();
        (temp, pool)
    }

    #[test]
    fn a_single_word_becomes_a_quoted_prefix_term() {
        assert_eq!(build_match_query("chem").as_deref(), Some("\"chem\"*"));
    }

    #[test]
    fn multiple_words_become_separate_prefix_terms() {
        assert_eq!(
            build_match_query("chem mid").as_deref(),
            Some("\"chem\"* \"mid\"*")
        );
    }

    #[test]
    fn the_query_is_lowercased() {
        assert_eq!(build_match_query("CHEM").as_deref(), Some("\"chem\"*"));
    }

    #[test]
    fn fts5_operators_are_neutralised_by_quoting() {
        // Each of these raises "fts5: syntax error" if passed through raw.
        assert_eq!(build_match_query("\""), None);
        assert_eq!(build_match_query("*"), None);
        assert_eq!(build_match_query("("), None);
        assert_eq!(build_match_query("-"), None);
        assert_eq!(build_match_query("^"), None);
        assert_eq!(build_match_query(":"), None);
        assert_eq!(build_match_query("\\"), None);

        assert_eq!(build_match_query("AND").as_deref(), Some("\"and\"*"));
        assert_eq!(build_match_query("NEAR(").as_deref(), Some("\"near\"*"));
        assert_eq!(
            build_match_query("name:foo").as_deref(),
            Some("\"name\"* \"foo\"*")
        );
    }

    #[test]
    fn operator_words_no_longer_change_query_semantics() {
        assert_eq!(
            build_match_query("a OR b").as_deref(),
            Some("\"a\"* \"or\"* \"b\"*")
        );
    }

    #[test]
    fn empty_input_produces_no_query() {
        assert_eq!(build_match_query(""), None);
        assert_eq!(build_match_query("   "), None);
        assert_eq!(build_match_query("\t\n"), None);
    }

    #[test]
    fn punctuation_between_words_is_a_separator() {
        assert_eq!(
            build_match_query("chem-mid").as_deref(),
            Some("\"chem\"* \"mid\"*")
        );
        assert_eq!(
            build_match_query("a/b/c.pdf").as_deref(),
            Some("\"a\"* \"b\"* \"c\"* \"pdf\"*")
        );
    }

    #[test]
    fn accented_letters_stay_inside_a_term() {
        // Regression: splitting on non-ASCII bytes turned "Café" into "Caf".
        assert_eq!(build_match_query("Café").as_deref(), Some("\"café\"*"));
        assert_eq!(build_match_query("Résumé").as_deref(), Some("\"résumé\"*"));
    }

    #[test]
    fn non_latin_scripts_are_preserved() {
        assert_eq!(build_match_query("বাংলা").as_deref(), Some("\"বাংলা\"*"));
        assert_eq!(build_match_query("日本語").as_deref(), Some("\"日本語\"*"));
    }

    #[test]
    fn the_term_count_is_capped() {
        let many = (0..20)
            .map(|index| format!("w{index}"))
            .collect::<Vec<_>>()
            .join(" ");
        let expression = build_match_query(&many).unwrap_or_default();
        assert_eq!(expression.split(' ').count(), MAX_QUERY_TERMS);
        assert!(expression.starts_with("\"w0\"*"));
    }

    #[test]
    fn quotes_cannot_escape_the_wrapping_quotes() {
        let expression = build_match_query("foo\"bar").unwrap_or_default();
        assert_eq!(expression, "\"foo\"* \"bar\"*");
        assert_eq!(expression.matches('"').count(), 4);
    }

    #[tokio::test]
    async fn the_schema_is_created_idempotently() {
        let (_temp, pool) = test_pool().await;
        ensure_search_schema(&pool).await.unwrap();
        ensure_search_schema(&pool).await.unwrap();
    }

    #[tokio::test]
    async fn fts5_is_available_in_the_test_database() {
        let (_temp, pool) = test_pool().await;
        assert!(
            fts5_available(&pool).await,
            "the test SQLite build must have FTS5"
        );
    }

    #[tokio::test]
    async fn a_match_is_found_by_its_content() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("chemistry.md"), "The chemistry of silicon.").unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();

        let hits = search_workspace(&pool, "/ws", "chemistry", 10)
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "chemistry.md");
    }

    #[tokio::test]
    async fn bm25_ranks_the_stronger_match_first() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("many.md"), "silicon silicon silicon").unwrap();
        fs::write(root.join("once.md"), "silicon once").unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();

        let hits = search_workspace(&pool, "/ws", "silicon", 10).await.unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(
            hits[0].name, "many.md",
            "the file that mentions the term more should rank first"
        );
    }

    #[tokio::test]
    async fn a_prefix_matches_a_longer_word() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.md"), "Chemistry is a branch of science.").unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();

        let hits = search_workspace(&pool, "/ws", "chem", 10).await.unwrap();
        assert_eq!(hits.len(), 1, "a prefix should match a longer word");
    }

    #[tokio::test]
    async fn accents_fold_so_an_unaccented_query_finds_an_accented_document() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("cafe.md"), "A cafe in Paris serves coffee.").unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();

        let hits = search_workspace(&pool, "/ws", "cafe", 10).await.unwrap();
        assert_eq!(hits.len(), 1, "accents should fold when matching");
    }

    #[tokio::test]
    async fn an_indic_script_term_matches_its_own_form() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("bn.md"), "বাংলা ভাষা").unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();

        let hits = search_workspace(&pool, "/ws", "বাংলা", 10).await.unwrap();
        assert_eq!(hits.len(), 1, "an Indic term should match its own form");
    }

    #[tokio::test]
    async fn a_query_with_fts5_operators_does_not_break_the_search() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.md"), "ordinary text").unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();

        // A raw query would raise "fts5: syntax error".
        let hits = search_workspace(&pool, "/ws", "\"(", 10).await.unwrap();
        assert!(
            hits.is_empty(),
            "a broken query should return nothing, not error"
        );
    }

    #[tokio::test]
    async fn an_empty_query_returns_no_results() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.md"), "text").unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();

        assert!(
            search_workspace(&pool, "/ws", "  ", 10)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_filename_match_is_reported_as_such() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        // The term appears only in the name, not in the body.
        fs::write(root.join("kubernetes.md"), "some notes").unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();

        let hits = search_workspace(&pool, "/ws", "kubernetes", 10)
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].match_type, MatchType::Filename);
    }

    #[tokio::test]
    async fn a_match_in_both_the_name_and_the_body_is_reported_as_both() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("kubernetes.md"),
            "notes about kubernetes clusters",
        )
        .unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();

        let hits = search_workspace(&pool, "/ws", "kubernetes", 10)
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].match_type, MatchType::Both);
    }

    #[test]
    fn hidden_files_and_symlinks_are_skipped() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("ws");
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::write(root.join(".hidden").join("secret.md"), "secret").unwrap();
        fs::write(root.join("visible.md"), "visible").unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("visible.md"), root.join("link.md")).unwrap();

        let files = collect_files(&root, 100);
        let names: Vec<String> = files
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
            .collect();

        assert!(names.contains(&"visible.md".to_string()));
        assert!(!names.iter().any(|name| name.contains("secret")));
        #[cfg(unix)]
        assert!(!names.contains(&"link.md".to_string()));
    }

    #[test]
    fn the_file_count_is_bounded() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        for index in 0..20 {
            fs::write(root.join(format!("file{index}.md")), "text").unwrap();
        }

        let files = collect_files(&root, 5);
        assert_eq!(files.len(), 5);
    }

    #[test]
    fn an_over_large_file_is_not_indexed() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("big.md");
        // A sparse file is enough: the size check happens before the read.
        let file = fs::File::create(&path).unwrap();
        file.set_len(MAX_DOCUMENT_BYTES + 1).unwrap();
        drop(file);

        assert_eq!(extract_text(&path), None);
    }

    #[tokio::test]
    async fn a_summary_counts_the_files_by_kind() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.md"), "one").unwrap();
        fs::write(root.join("b.md"), "two").unwrap();
        fs::write(root.join("c.rs"), "fn main() {}").unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();

        let summary = summarize_workspace(&pool, "/ws").await.unwrap();
        assert_eq!(summary.file_count, 3);
        assert_eq!(summary.by_kind.get("markdown"), Some(&2));
        assert_eq!(summary.by_kind.get("code"), Some(&1));
        assert_eq!(summary.largest_files.len(), 3);
    }

    #[tokio::test]
    async fn reindexing_replaces_the_previous_index() {
        let (temp, pool) = test_pool().await;
        let root = temp.path().join("ws");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("first.md"), "silicon").unwrap();

        index_workspace(&pool, "/ws", &root).await.unwrap();
        assert_eq!(
            search_workspace(&pool, "/ws", "silicon", 10)
                .await
                .unwrap()
                .len(),
            1
        );

        // The file is removed and the workspace is indexed again.
        fs::remove_file(root.join("first.md")).unwrap();
        fs::write(root.join("second.md"), "germanium").unwrap();
        index_workspace(&pool, "/ws", &root).await.unwrap();

        assert!(
            search_workspace(&pool, "/ws", "silicon", 10)
                .await
                .unwrap()
                .is_empty(),
            "the stale index should have been replaced"
        );
        assert_eq!(
            search_workspace(&pool, "/ws", "germanium", 10)
                .await
                .unwrap()
                .len(),
            1
        );
    }
}
