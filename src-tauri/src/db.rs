//! Unified, WAL-tuned SQLite persistence layer for ORBIT Harness.
//!
//! Owns the single `SqlitePool` for the application (replacing the previous
//! dual JS/Rust `tauri-plugin-sql` bridge) and manages Workspaces, including
//! ORBIT's pinned Default Workspace (`~/.orbit/workspace`).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, SqlitePool};
use tauri::Manager;

/// Shared database state managed by Tauri.
pub struct DbState {
    pub pool: SqlitePool,
    pub db_path: PathBuf,
    pub default_workspace: PathBuf,
}

/// A registered workspace shown in the left rail.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEntry {
    pub path: String,
    pub name: String,
    pub is_default: bool,
    pub created_at: String,
    pub last_opened_at: String,
}

/// Compact storage diagnostics for Settings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessStorageStats {
    pub db_path: String,
    pub db_file_bytes: u64,
    pub workspace_count: i64,
    pub session_count: i64,
    pub message_count: i64,
    pub playbook_count: i64,
    pub code_node_count: i64,
    pub code_edge_count: i64,
}

/// Resolve the default workspace path: `~/.orbit/workspace` if a home directory
/// is available, otherwise `<app_data_dir>/workspace`.
pub fn resolve_default_workspace_dir(app_data_dir: &Path) -> PathBuf {
    if let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
    {
        return home.join(".orbit").join("workspace");
    }
    app_data_dir.join("workspace")
}

/// Ensure the default workspace directory exists on disk and return its canonical path.
pub fn ensure_default_workspace_dir(path: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(path).map_err(|error| {
        format!(
            "Could not create default workspace directory {}: {error}",
            path.display()
        )
    })?;
    Ok(fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()))
}

/// Open (or create) the WAL-tuned SQLite pool and run schema migrations.
pub async fn init_pool(db_path: &Path) -> Result<SqlitePool, String> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            format!(
                "Could not create database directory {}: {error}",
                parent.display()
            )
        })?;
    }

    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(std::time::Duration::from_secs(30))
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(options)
        .await
        .map_err(|error| format!("Could not open SQLite database: {error}"))?;

    // Tune SQLite for fast local reads and minimal disk fsync overhead.
    let _ = sqlx::query("PRAGMA temp_store = MEMORY;")
        .execute(&pool)
        .await;
    let _ = sqlx::query("PRAGMA mmap_size = 67108864;")
        .execute(&pool)
        .await;
    let _ = sqlx::query("PRAGMA busy_timeout = 5000;")
        .execute(&pool)
        .await;

    ensure_schema(&pool).await?;
    Ok(pool)
}

/// Initialize the Tauri-managed `DbState` during app setup.
pub async fn init_for_app(app: &tauri::AppHandle) -> Result<DbState, String> {
    let app_data_dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Could not resolve app data directory: {error}"))?;
    let db_path = app_data_dir.join("orbit.db");
    let pool = init_pool(&db_path).await?;

    let default_dir_raw = resolve_default_workspace_dir(&app_data_dir);
    let default_workspace = ensure_default_workspace_dir(&default_dir_raw)?;
    remove_legacy_default_workspace_rows(&pool).await?;

    Ok(DbState {
        pool,
        db_path,
        default_workspace,
    })
}

/// Create all core Harness tables idempotently.
pub async fn ensure_schema(pool: &SqlitePool) -> Result<(), String> {
    let tables = [
        "CREATE TABLE IF NOT EXISTS workspaces (
            path TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            is_default INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            last_opened_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
        "CREATE TABLE IF NOT EXISTS agent_sessions (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            workspace TEXT NOT NULL DEFAULT '',
            model TEXT NOT NULL DEFAULT '',
            mode TEXT NOT NULL DEFAULT 'code',
            archived INTEGER NOT NULL DEFAULT 0,
            archived_at TEXT,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
        "CREATE TABLE IF NOT EXISTS agent_messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id TEXT NOT NULL,
            role TEXT NOT NULL,
            content TEXT NOT NULL DEFAULT '',
            tool_calls TEXT,
            images TEXT,
            model TEXT,
            duration_ms INTEGER,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
        "CREATE TABLE IF NOT EXISTS agent_project_memory (
            workspace TEXT PRIMARY KEY,
            content TEXT NOT NULL,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
        "CREATE TABLE IF NOT EXISTS agent_permissions (
            workspace TEXT PRIMARY KEY,
            allow TEXT NOT NULL DEFAULT '[]',
            ask TEXT NOT NULL DEFAULT '[]',
            deny TEXT NOT NULL DEFAULT '[]',
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
        "CREATE TABLE IF NOT EXISTS agent_playbook_entries (
            id TEXT PRIMARY KEY,
            workspace TEXT NOT NULL,
            category TEXT NOT NULL DEFAULT 'convention',
            lesson TEXT NOT NULL,
            evidence TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'proposed',
            hit_count INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            UNIQUE(workspace, lesson)
        )",
        "CREATE TABLE IF NOT EXISTS agent_todos (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            workspace TEXT NOT NULL DEFAULT '',
            title TEXT NOT NULL,
            description TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'pending',
            priority INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
        "CREATE TABLE IF NOT EXISTS colibri_settings (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            install_dir TEXT NOT NULL DEFAULT '',
            models_dir TEXT NOT NULL DEFAULT '',
            active_model_path TEXT NOT NULL DEFAULT '',
            port INTEGER NOT NULL DEFAULT 11435,
            context_length INTEGER,
            cache_cap TEXT NOT NULL DEFAULT '',
            auto_start INTEGER NOT NULL DEFAULT 0,
            extra_args TEXT NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
        "CREATE TABLE IF NOT EXISTS evolve_runs (
            id TEXT PRIMARY KEY,
            workspace_id TEXT NOT NULL,
            title TEXT NOT NULL,
            target_files_json TEXT NOT NULL,
            eval_stages_json TEXT NOT NULL,
            primary_metric TEXT NOT NULL,
            fast_model TEXT NOT NULL,
            strong_model TEXT,
            strong_ratio REAL NOT NULL DEFAULT 0.15,
            num_islands INTEGER NOT NULL DEFAULT 3,
            max_iterations INTEGER NOT NULL DEFAULT 50,
            status TEXT NOT NULL DEFAULT 'idle',
            best_candidate_id TEXT,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
        "CREATE TABLE IF NOT EXISTS evolve_candidates (
            id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL REFERENCES evolve_runs(id) ON DELETE CASCADE,
            parent_id TEXT,
            island_id INTEGER NOT NULL DEFAULT 0,
            map_elites_cell TEXT,
            generation INTEGER NOT NULL DEFAULT 0,
            model_used TEXT NOT NULL,
            diff_text TEXT NOT NULL,
            code_snapshot TEXT NOT NULL,
            scores_json TEXT,
            primary_score REAL,
            eval_stage_reached INTEGER NOT NULL DEFAULT 0,
            eval_stdout TEXT,
            eval_stderr TEXT,
            status TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
        "CREATE TABLE IF NOT EXISTS evolve_meta_prompts (
            id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL REFERENCES evolve_runs(id) ON DELETE CASCADE,
            prompt_text TEXT NOT NULL,
            avg_delta REAL NOT NULL DEFAULT 0.0,
            uses INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        )",
    ];

    for sql in tables {
        sqlx::query(sql)
            .execute(pool)
            .await
            .map_err(|error| format!("Schema migration failed: {error}"))?;
    }

    // The columns have to be in place before the indexes that use them.
    add_missing_columns(pool).await?;

    let indexes = [
        "CREATE INDEX IF NOT EXISTS idx_agent_sessions_workspace
            ON agent_sessions (workspace, updated_at DESC)",
        "CREATE INDEX IF NOT EXISTS idx_agent_sessions_archived
            ON agent_sessions (archived, updated_at DESC)",
        "CREATE INDEX IF NOT EXISTS idx_agent_sessions_mode
            ON agent_sessions (mode, workspace, updated_at DESC)",
        "CREATE INDEX IF NOT EXISTS idx_agent_messages_session
            ON agent_messages (session_id, id ASC)",
        "CREATE INDEX IF NOT EXISTS idx_agent_playbook_workspace
            ON agent_playbook_entries (workspace, status, updated_at DESC)",
    ];

    for sql in indexes {
        sqlx::query(sql)
            .execute(pool)
            .await
            .map_err(|error| format!("Schema migration failed: {error}"))?;
    }

    Ok(())
}

/// Add columns that older databases predate.
///
/// `CREATE TABLE IF NOT EXISTS` leaves an existing table alone, so a database
/// created before a column existed would never pick it up. Each column is
/// added only when it is missing, which keeps this safe to run on every start.
async fn add_missing_columns(pool: &SqlitePool) -> Result<(), String> {
    if !agent_sessions_has_archived(pool).await? {
        sqlx::query("ALTER TABLE agent_sessions ADD COLUMN archived INTEGER NOT NULL DEFAULT 0")
            .execute(pool)
            .await
            .map_err(|error| format!("Could not add agent_sessions.archived: {error}"))?;
    }

    if !agent_sessions_has_archived_at(pool).await? {
        sqlx::query("ALTER TABLE agent_sessions ADD COLUMN archived_at TEXT")
            .execute(pool)
            .await
            .map_err(|error| format!("Could not add agent_sessions.archived_at: {error}"))?;
    }

    // The model that produced an assistant message, so the answer can say
    // which model wrote it after the transcript is reloaded from disk.
    if !agent_messages_has_model(pool).await? {
        sqlx::query("ALTER TABLE agent_messages ADD COLUMN model TEXT")
            .execute(pool)
            .await
            .map_err(|error| format!("Could not add agent_messages.model: {error}"))?;
    }

    if !agent_messages_has_duration_ms(pool).await? {
        sqlx::query("ALTER TABLE agent_messages ADD COLUMN duration_ms INTEGER")
            .execute(pool)
            .await
            .map_err(|error| format!("Could not add agent_messages.duration_ms: {error}"))?;
    }

    if !agent_messages_has_images(pool).await? {
        sqlx::query("ALTER TABLE agent_messages ADD COLUMN images TEXT")
            .execute(pool)
            .await
            .map_err(|error| format!("Could not add agent_messages.images: {error}"))?;
    }

    // Which mode a session belongs to. Chat and Code each remember their own
    // folder and their own conversation, so a session has to say which list it
    // belongs in — a chat can hold a workspace too, so the workspace alone
    // cannot say it.
    if !agent_sessions_has_mode(pool).await? {
        sqlx::query("ALTER TABLE agent_sessions ADD COLUMN mode TEXT NOT NULL DEFAULT 'code'")
            .execute(pool)
            .await
            .map_err(|error| format!("Could not add agent_sessions.mode: {error}"))?;

        // Backfill the sessions that predate the column. Before it existed, a
        // session with no workspace was a chat and one with a workspace was a
        // code session — that is exactly how the frontend read them, so
        // reproducing the rule keeps every existing session where the user
        // expects to find it.
        //
        // This runs inside the "column missing" branch, so it happens exactly
        // once per database and never touches a session written afterwards.
        sqlx::query(
            "UPDATE agent_sessions SET mode = 'chat' WHERE mode = 'code' AND TRIM(workspace) = ''",
        )
        .execute(pool)
        .await
        .map_err(|error| format!("Could not backfill agent_sessions.mode: {error}"))?;
    }

    Ok(())
}

/// The columns of the `agent_messages` table, as they exist right now.
async fn agent_messages_columns(pool: &SqlitePool) -> Result<Vec<String>, String> {
    let rows = sqlx::query("PRAGMA table_info(agent_messages)")
        .fetch_all(pool)
        .await
        .map_err(|error| error.to_string())?;

    Ok(rows
        .iter()
        .map(|row| row.get::<String, _>("name").to_lowercase())
        .collect())
}

/// True when `agent_messages` already has the `model` column.
async fn agent_messages_has_model(pool: &SqlitePool) -> Result<bool, String> {
    Ok(agent_messages_columns(pool)
        .await?
        .iter()
        .any(|column| column == "model"))
}

async fn agent_messages_has_duration_ms(pool: &SqlitePool) -> Result<bool, String> {
    Ok(agent_messages_columns(pool)
        .await?
        .iter()
        .any(|column| column == "duration_ms"))
}

async fn agent_messages_has_images(pool: &SqlitePool) -> Result<bool, String> {
    Ok(agent_messages_columns(pool)
        .await?
        .iter()
        .any(|column| column == "images"))
}

/// The columns of the `agent_sessions` table, as they exist right now.
async fn agent_sessions_columns(pool: &SqlitePool) -> Result<Vec<String>, String> {
    let rows = sqlx::query("PRAGMA table_info(agent_sessions)")
        .fetch_all(pool)
        .await
        .map_err(|error| error.to_string())?;

    Ok(rows
        .iter()
        .map(|row| row.get::<String, _>("name").to_lowercase())
        .collect())
}

/// True when `agent_sessions` already has the `archived` column.
async fn agent_sessions_has_archived(pool: &SqlitePool) -> Result<bool, String> {
    Ok(agent_sessions_columns(pool)
        .await?
        .iter()
        .any(|c| c == "archived"))
}

/// True when `agent_sessions` already has the `archived_at` column.
async fn agent_sessions_has_archived_at(pool: &SqlitePool) -> Result<bool, String> {
    Ok(agent_sessions_columns(pool)
        .await?
        .iter()
        .any(|c| c == "archived_at"))
}

/// True when `agent_sessions` already has the `mode` column.
async fn agent_sessions_has_mode(pool: &SqlitePool) -> Result<bool, String> {
    Ok(agent_sessions_columns(pool)
        .await?
        .iter()
        .any(|c| c == "mode"))
}

/// Remove any legacy pinned `Default Workspace` rows so only user-added folders appear.
pub async fn remove_legacy_default_workspace_rows(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query("DELETE FROM workspaces WHERE is_default = 1")
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Update `last_opened_at` when switching to an existing workspace so Recents stay ordered.
pub async fn touch_workspace(pool: &SqlitePool, path: &str) -> Result<(), String> {
    sqlx::query("UPDATE workspaces SET last_opened_at = CURRENT_TIMESTAMP WHERE path = $1")
        .bind(path.trim())
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// List all workspaces with the Default Workspace pinned first.
///
/// The Default Workspace is a filesystem path (`~/.orbit/workspace`) rather than
/// a database row, so it is synthesized here and prepended to the user's own
/// folders. It is never removable.
pub async fn list_workspaces(
    pool: &SqlitePool,
    default_workspace: &Path,
) -> Result<Vec<WorkspaceEntry>, String> {
    let rows = sqlx::query(
        "SELECT path, name, is_default, created_at, last_opened_at
         FROM workspaces
         WHERE is_default = 0
         ORDER BY last_opened_at DESC, rowid DESC",
    )
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;

    // Canonicalize so the pinned path matches the spelling stored for any
    // workspace the user added explicitly (macOS `/var` vs `/private/var`).
    let default_path = fs::canonicalize(default_workspace)
        .unwrap_or_else(|_| default_workspace.to_path_buf())
        .to_string_lossy()
        .to_string();
    let default_entry = WorkspaceEntry {
        path: default_path.clone(),
        name: default_workspace
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or("Default Workspace")
            .to_string(),
        is_default: true,
        created_at: String::new(),
        last_opened_at: String::new(),
    };

    let mut entries = vec![default_entry];
    let mut missing_paths: Vec<String> = Vec::new();
    for row in &rows {
        let path: String = row.try_get("path").unwrap_or_default();
        if path == default_path {
            continue;
        }
        if !Path::new(&path).is_dir() {
            missing_paths.push(path);
            continue;
        }
        entries.push(WorkspaceEntry {
            path,
            name: row.try_get("name").unwrap_or_default(),
            is_default: row.try_get::<i64, _>("is_default").unwrap_or(0) != 0,
            created_at: row.try_get("created_at").unwrap_or_default(),
            last_opened_at: row.try_get("last_opened_at").unwrap_or_default(),
        });
    }

    // Prune workspaces whose folders were deleted from the OS.
    for missing in missing_paths {
        let _ = sqlx::query("DELETE FROM workspaces WHERE path = $1 AND is_default = 0")
            .bind(&missing)
            .execute(pool)
            .await;
    }

    Ok(entries)
}

/// Register (or touch) a workspace directory.
pub async fn add_workspace(pool: &SqlitePool, raw_path: &str) -> Result<WorkspaceEntry, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("Workspace path cannot be empty.".into());
    }
    let path = PathBuf::from(trimmed);
    if !path.is_dir() {
        return Err(format!("Folder does not exist: {}", path.display()));
    }
    let canonical = fs::canonicalize(&path).unwrap_or(path);
    let path_str = canonical.to_string_lossy().to_string();
    let name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(&path_str)
        .to_string();

    sqlx::query(
        "INSERT INTO workspaces (path, name, is_default, last_opened_at)
         VALUES ($1, $2, 0, CURRENT_TIMESTAMP)
         ON CONFLICT(path) DO UPDATE SET last_opened_at = CURRENT_TIMESTAMP",
    )
    .bind(&path_str)
    .bind(&name)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    let row = sqlx::query(
        "SELECT path, name, is_default, created_at, last_opened_at
         FROM workspaces WHERE path = $1 LIMIT 1",
    )
    .bind(&path_str)
    .fetch_one(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(WorkspaceEntry {
        path: row.try_get("path").unwrap_or_default(),
        name: row.try_get("name").unwrap_or_default(),
        is_default: row.try_get::<i64, _>("is_default").unwrap_or(0) != 0,
        created_at: row.try_get("created_at").unwrap_or_default(),
        last_opened_at: row.try_get("last_opened_at").unwrap_or_default(),
    })
}

/// Remove a non-default workspace from the sidebar (leaves files on disk untouched).
pub async fn remove_workspace(
    pool: &SqlitePool,
    path: &str,
    default_workspace: &Path,
) -> Result<(), String> {
    if paths_match(path, default_workspace) {
        return Err("The Default Workspace cannot be removed.".into());
    }

    let row = sqlx::query("SELECT is_default FROM workspaces WHERE path = $1 LIMIT 1")
        .bind(path)
        .fetch_optional(pool)
        .await
        .map_err(|error| error.to_string())?;

    if let Some(row) = row {
        if row.try_get::<i64, _>("is_default").unwrap_or(0) != 0 {
            return Err("The Default Workspace cannot be removed.".into());
        }
    }

    sqlx::query("DELETE FROM workspaces WHERE path = $1 AND is_default = 0")
        .bind(path)
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Compare two paths for equality, tolerating trailing separators and symlinked
/// spellings of the same directory.
fn paths_match(a: &str, b: &Path) -> bool {
    let a_path = PathBuf::from(a.trim());
    let a_canonical = fs::canonicalize(&a_path).unwrap_or(a_path);
    let b_canonical = fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    a_canonical == b_canonical
}

/// Collect storage statistics for the Settings view in a single SQLite round-trip.
pub async fn get_storage_stats(
    pool: &SqlitePool,
    db_path: &Path,
) -> Result<HarnessStorageStats, String> {
    let db_file_bytes = fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);

    // Ensure code_nodes / code_edges exist so the single scalar query never errors on a fresh DB.
    let _ = crate::code_graph::ensure_code_graph_schema(pool).await;

    let row = sqlx::query(
        "SELECT
            (SELECT COUNT(*) FROM workspaces WHERE is_default = 0) AS workspace_count,
            (SELECT COUNT(*) FROM agent_sessions) AS session_count,
            (SELECT COUNT(*) FROM agent_messages) AS message_count,
            (SELECT COUNT(*) FROM agent_playbook_entries) AS playbook_count,
            (SELECT COUNT(*) FROM code_nodes) AS code_node_count,
            (SELECT COUNT(*) FROM code_edges) AS code_edge_count",
    )
    .fetch_one(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(HarnessStorageStats {
        db_path: db_path.to_string_lossy().to_string(),
        db_file_bytes,
        workspace_count: row.try_get("workspace_count").unwrap_or(0),
        session_count: row.try_get("session_count").unwrap_or(0),
        message_count: row.try_get("message_count").unwrap_or(0),
        playbook_count: row.try_get("playbook_count").unwrap_or(0),
        code_node_count: row.try_get("code_node_count").unwrap_or(0),
        code_edge_count: row.try_get("code_edge_count").unwrap_or(0),
    })
}

/// Vacuum and checkpoint the SQLite database to reclaim free pages.
pub async fn compact_storage(
    pool: &SqlitePool,
    db_path: &Path,
) -> Result<HarnessStorageStats, String> {
    let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE);")
        .execute(pool)
        .await;
    sqlx::query("VACUUM;")
        .execute(pool)
        .await
        .map_err(|error| format!("Could not compact database: {error}"))?;
    get_storage_stats(pool, db_path).await
}

/// Clear code graph caches across all workspaces.
pub async fn clear_code_graph_cache(pool: &SqlitePool) -> Result<(), String> {
    for sql in [
        "DELETE FROM code_nodes",
        "DELETE FROM code_edges",
        "DELETE FROM code_file_state",
        "DELETE FROM code_scope_state",
    ] {
        let _ = sqlx::query(sql).execute(pool).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_older_database_gains_the_archive_columns() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("orbit.db");

        // Build a database in the shape it had before sessions could be
        // archived: the same table, without the archive columns.
        let pool = init_pool(&db_path).await.unwrap();
        sqlx::query("DROP TABLE agent_sessions")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE agent_sessions (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                workspace TEXT NOT NULL DEFAULT '',
                model TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;

        // Opening it again has to add the columns the old shape was missing.
        let pool = init_pool(&db_path).await.unwrap();
        assert!(agent_sessions_has_archived(&pool).await.unwrap());
        assert!(agent_sessions_has_archived_at(&pool).await.unwrap());

        // And the existing row survives the migration.
        let rows = sqlx::query("SELECT COUNT(*) AS count FROM agent_sessions")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(rows.get::<i64, _>("count"), 0);
    }

    #[tokio::test]
    async fn an_older_database_gains_the_message_model_column() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("orbit.db");

        // Build a database in the shape it had before messages carried a model.
        let pool = init_pool(&db_path).await.unwrap();
        sqlx::query("DROP TABLE agent_messages")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE agent_messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL DEFAULT '',
                tool_calls TEXT,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;

        // Opening it again has to add the column the old shape was missing.
        let pool = init_pool(&db_path).await.unwrap();
        assert!(agent_messages_has_model(&pool).await.unwrap());
    }

    #[tokio::test]
    async fn an_older_database_gains_the_session_mode_column() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("orbit.db");

        // Build a database in the shape it had before sessions carried a mode.
        let pool = init_pool(&db_path).await.unwrap();
        sqlx::query("DROP TABLE agent_sessions")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE agent_sessions (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                workspace TEXT NOT NULL DEFAULT '',
                model TEXT NOT NULL DEFAULT '',
                archived INTEGER NOT NULL DEFAULT 0,
                archived_at TEXT,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;

        // Opening it again has to add the column the old shape was missing.
        let pool = init_pool(&db_path).await.unwrap();
        assert!(agent_sessions_has_mode(&pool).await.unwrap());
    }

    #[tokio::test]
    async fn a_session_with_no_workspace_becomes_a_chat_session() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("orbit.db");

        // Build a legacy-shaped database holding one chat and one code session.
        let pool = init_pool(&db_path).await.unwrap();
        sqlx::query("DROP TABLE agent_sessions")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE agent_sessions (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                workspace TEXT NOT NULL DEFAULT '',
                model TEXT NOT NULL DEFAULT '',
                archived INTEGER NOT NULL DEFAULT 0,
                archived_at TEXT,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO agent_sessions (id, title, workspace, model) VALUES ($1, $2, $3, $4)",
        )
        .bind("chat-1")
        .bind("A chat")
        .bind("")
        .bind("model")
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO agent_sessions (id, title, workspace, model) VALUES ($1, $2, $3, $4)",
        )
        .bind("code-1")
        .bind("A coding session")
        .bind("/ws")
        .bind("model")
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;

        // Before the column existed, a session with no workspace was a chat
        // and one with a workspace was a code session. The migration has to
        // reproduce that, or the user's chats vanish from the Chat list.
        let pool = init_pool(&db_path).await.unwrap();
        let rows = sqlx::query("SELECT id, mode FROM agent_sessions ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        let modes: Vec<(String, String)> = rows
            .iter()
            .map(|row| (row.get::<String, _>("id"), row.get::<String, _>("mode")))
            .collect();
        assert_eq!(
            modes,
            vec![
                ("chat-1".to_string(), "chat".to_string()),
                ("code-1".to_string(), "code".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn a_new_session_defaults_to_code_mode() {
        let temp = tempfile::tempdir().unwrap();
        let pool = init_pool(&temp.path().join("orbit.db")).await.unwrap();

        sqlx::query(
            "INSERT INTO agent_sessions (id, title, workspace, model) VALUES ($1, $2, $3, $4)",
        )
        .bind("s1")
        .bind("First")
        .bind("/ws")
        .bind("model")
        .execute(&pool)
        .await
        .unwrap();

        let row = sqlx::query("SELECT mode FROM agent_sessions WHERE id = $1")
            .bind("s1")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(row.get::<String, _>("mode"), "code");
    }

    #[tokio::test]
    async fn workspaces_order_by_recency_and_exclude_legacy_defaults() {
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("orbit.db");
        let pool = init_pool(&db_path).await.unwrap();

        let dir_a = temp.path().join("alpha");
        let dir_b = temp.path().join("beta");
        let default_dir = temp.path().join("default-ws");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();
        fs::create_dir_all(&default_dir).unwrap();

        let a = add_workspace(&pool, dir_a.to_str().unwrap()).await.unwrap();
        let b = add_workspace(&pool, dir_b.to_str().unwrap()).await.unwrap();

        let list = list_workspaces(&pool, &default_dir).await.unwrap();
        // The Default Workspace is pinned first, then the user's folders.
        assert_eq!(list.len(), 3);
        assert!(list[0].is_default);
        // The pinned path is canonicalized, so it matches how any workspace
        // the user added explicitly is stored.
        let canonical_default = fs::canonicalize(&default_dir)
            .unwrap()
            .to_string_lossy()
            .to_string();
        assert_eq!(list[0].path, canonical_default);
        assert_eq!(list[1].name, "beta");
        assert_eq!(list[2].name, "alpha");

        touch_workspace(&pool, &a.path).await.unwrap();
        remove_workspace(&pool, &b.path, &default_dir)
            .await
            .unwrap();
        let list = list_workspaces(&pool, &default_dir).await.unwrap();
        assert_eq!(list.len(), 2);
        assert!(list[0].is_default);
        assert_eq!(list[1].name, "alpha");
    }

    #[tokio::test]
    async fn the_default_workspace_cannot_be_removed() {
        let temp = tempfile::tempdir().unwrap();
        let pool = init_pool(&temp.path().join("orbit.db")).await.unwrap();
        let default_dir = temp.path().join("default-ws");
        fs::create_dir_all(&default_dir).unwrap();

        let result = remove_workspace(&pool, default_dir.to_str().unwrap(), &default_dir).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn the_default_workspace_appears_only_once() {
        let temp = tempfile::tempdir().unwrap();
        let pool = init_pool(&temp.path().join("orbit.db")).await.unwrap();
        let default_dir = temp.path().join("default-ws");
        fs::create_dir_all(&default_dir).unwrap();

        // The user explicitly adds the default folder as a workspace.
        add_workspace(&pool, default_dir.to_str().unwrap())
            .await
            .unwrap();

        let list = list_workspaces(&pool, &default_dir).await.unwrap();
        assert_eq!(list.len(), 1);
        assert!(list[0].is_default);
    }

    #[tokio::test]
    async fn todos_crud_and_clear_completed_work() {
        let temp = tempfile::tempdir().unwrap();
        let pool = init_pool(&temp.path().join("orbit.db")).await.unwrap();

        let t1 = create_todo(
            &pool,
            "sess-1",
            "/tmp/ws",
            "First task",
            Some("Details"),
            Some(1),
        )
        .await
        .unwrap();
        let t2 = create_todo(&pool, "sess-1", "/tmp/ws", "Second task", None, Some(2))
            .await
            .unwrap();

        let list = list_todos(&pool, "sess-1").await.unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].title, "Second task"); // higher priority first

        let updated = update_todo(&pool, &t1.id, None, None, Some("done"), None)
            .await
            .unwrap();
        assert_eq!(updated.status, "done");

        let cleared = clear_completed_todos(&pool, "sess-1").await.unwrap();
        assert_eq!(cleared, 1);

        let remaining = list_todos(&pool, "sess-1").await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, t2.id);

        delete_todo(&pool, &t2.id).await.unwrap();
        assert!(list_todos(&pool, "sess-1").await.unwrap().is_empty());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoItem {
    pub id: String,
    pub session_id: String,
    pub workspace: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: i64,
    pub created_at: String,
    pub updated_at: String,
}

fn todo_from_row(row: &sqlx::sqlite::SqliteRow) -> TodoItem {
    use sqlx::Row;
    TodoItem {
        id: row.get("id"),
        session_id: row.get("session_id"),
        workspace: row.get("workspace"),
        title: row.get("title"),
        description: row.get("description"),
        status: row.get("status"),
        priority: row.get("priority"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

fn next_todo_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("todo-{nanos}-{seq}")
}

const VALID_TODO_STATUSES: &[&str] = &["pending", "in_progress", "done", "blocked", "skipped"];

fn normalize_todo_status(status: &str) -> Result<&'static str, String> {
    let trimmed = status.trim().to_ascii_lowercase();
    VALID_TODO_STATUSES
        .iter()
        .copied()
        .find(|allowed| *allowed == trimmed)
        .ok_or_else(|| {
            format!(
                "Invalid todo status '{}'. Expected one of: {}",
                status,
                VALID_TODO_STATUSES.join(", ")
            )
        })
}

pub async fn list_todos(pool: &SqlitePool, session_id: &str) -> Result<Vec<TodoItem>, String> {
    let rows = sqlx::query(
        "SELECT id, session_id, workspace, title, description, status, priority, created_at, updated_at
         FROM agent_todos
         WHERE session_id = ?
         ORDER BY
           CASE status
             WHEN 'in_progress' THEN 0
             WHEN 'pending' THEN 1
             WHEN 'blocked' THEN 2
             WHEN 'done' THEN 3
             ELSE 4
           END,
           priority DESC,
           created_at ASC",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await
    .map_err(|error| format!("Failed to list todos: {error}"))?;
    Ok(rows.iter().map(todo_from_row).collect())
}

pub async fn create_todo(
    pool: &SqlitePool,
    session_id: &str,
    workspace: &str,
    title: &str,
    description: Option<&str>,
    priority: Option<i64>,
) -> Result<TodoItem, String> {
    let clean_title = title.trim();
    if clean_title.is_empty() {
        return Err("Todo title cannot be empty".to_string());
    }
    let id = next_todo_id();
    let desc = description.unwrap_or("").trim();
    let prio = priority.unwrap_or(0);

    sqlx::query(
        "INSERT INTO agent_todos (id, session_id, workspace, title, description, status, priority)
         VALUES (?, ?, ?, ?, ?, 'pending', ?)",
    )
    .bind(&id)
    .bind(session_id)
    .bind(workspace)
    .bind(clean_title)
    .bind(desc)
    .bind(prio)
    .execute(pool)
    .await
    .map_err(|error| format!("Failed to create todo: {error}"))?;

    let row = sqlx::query(
        "SELECT id, session_id, workspace, title, description, status, priority, created_at, updated_at
         FROM agent_todos WHERE id = ?",
    )
    .bind(&id)
    .fetch_one(pool)
    .await
    .map_err(|error| format!("Failed to fetch created todo: {error}"))?;
    Ok(todo_from_row(&row))
}

pub async fn update_todo(
    pool: &SqlitePool,
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
    status: Option<&str>,
    priority: Option<i64>,
) -> Result<TodoItem, String> {
    let existing_row = sqlx::query(
        "SELECT id, session_id, workspace, title, description, status, priority, created_at, updated_at
         FROM agent_todos WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|error| format!("Failed to load todo: {error}"))?
    .ok_or_else(|| format!("Todo '{id}' not found"))?;
    let existing = todo_from_row(&existing_row);

    let next_title = title
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or(existing.title);
    let next_desc = description
        .map(|value| value.trim().to_string())
        .unwrap_or(existing.description);
    let next_status = match status {
        Some(value) => normalize_todo_status(value)?.to_string(),
        None => existing.status,
    };
    let next_priority = priority.unwrap_or(existing.priority);

    sqlx::query(
        "UPDATE agent_todos
         SET title = ?, description = ?, status = ?, priority = ?, updated_at = CURRENT_TIMESTAMP
         WHERE id = ?",
    )
    .bind(&next_title)
    .bind(&next_desc)
    .bind(&next_status)
    .bind(next_priority)
    .bind(id)
    .execute(pool)
    .await
    .map_err(|error| format!("Failed to update todo: {error}"))?;

    let row = sqlx::query(
        "SELECT id, session_id, workspace, title, description, status, priority, created_at, updated_at
         FROM agent_todos WHERE id = ?",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(|error| format!("Failed to fetch updated todo: {error}"))?;
    Ok(todo_from_row(&row))
}

pub async fn delete_todo(pool: &SqlitePool, id: &str) -> Result<(), String> {
    sqlx::query("DELETE FROM agent_todos WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|error| format!("Failed to delete todo: {error}"))?;
    Ok(())
}

pub async fn clear_completed_todos(pool: &SqlitePool, session_id: &str) -> Result<u64, String> {
    let result = sqlx::query(
        "DELETE FROM agent_todos WHERE session_id = ? AND status IN ('done', 'skipped')",
    )
    .bind(session_id)
    .execute(pool)
    .await
    .map_err(|error| format!("Failed to clear completed todos: {error}"))?;
    Ok(result.rows_affected())
}

pub async fn format_todos_for_prompt(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<String, String> {
    let todos = list_todos(pool, session_id).await?;
    if todos.is_empty() {
        return Ok(String::new());
    }
    let mut lines = vec!["Current session todos:".to_string()];
    for todo in todos {
        let marker = match todo.status.as_str() {
            "in_progress" => "[IN_PROGRESS]",
            "done" => "[DONE]",
            "blocked" => "[BLOCKED]",
            "skipped" => "[SKIPPED]",
            _ => "[PENDING]",
        };
        if todo.description.is_empty() {
            lines.push(format!("- {marker} ({}) {}", todo.id, todo.title));
        } else {
            lines.push(format!(
                "- {marker} ({}) {} — {}",
                todo.id, todo.title, todo.description
            ));
        }
    }
    Ok(lines.join("\n"))
}
