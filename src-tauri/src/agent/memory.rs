//! Project memory: persistent instructions the agent follows for a workspace.
//!
//! Two sources feed the agent's system prompt:
//!
//! * **Stored memory** — instructions the user writes in the app, kept in SQLite
//!   and keyed by workspace. These are authoritative: the agent is told to follow
//!   them.
//! * **Discovered memory** — a `CLAUDE.md` or `AGENTS.md` file sitting in the
//!   workspace. These are read-only context, and the app never writes them.
//!
//! Stored memory wins when both are present, because it is the more specific and
//! more recent expression of the user's intent. The discovered file is still
//! surfaced in the UI so the user knows what is in play.
//!
//! This mirrors Claude Code's `CLAUDE.md`: conventions, build commands, and layout
//! notes that the agent would otherwise re-derive on every session.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use crate::agent::permissions::PermissionSet;

/// Maximum bytes of project memory stored per workspace.
///
/// Memory is prompt material, not a document store. A cap keeps a pasted file from
/// crowding out the conversation.
pub const MAX_MEMORY_BYTES: usize = 64 * 1024;

/// Where the project memory for a workspace came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MemorySource {
    /// The user wrote it in the app.
    Stored,
    /// It was discovered in the workspace as `CLAUDE.md` or `AGENTS.md`.
    Discovered,
    /// There is no project memory.
    None,
}

/// The project memory for a workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectMemory {
    /// The instruction text, empty when there is none.
    pub content: String,
    /// Where the text came from.
    pub source: MemorySource,
    /// The file the memory was discovered in, when it was discovered.
    pub path: Option<String>,
    /// True when the stored memory can be edited in the app.
    pub editable: bool,
}

/// Create the tables that back project memory.
///
/// This runs from Rust rather than the frontend's SQL allowlist, following the same
/// pattern as `code_graph::ensure_code_graph_schema`.
pub async fn ensure_memory_schema(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS agent_project_memory ( \
         workspace TEXT PRIMARY KEY, \
         content TEXT NOT NULL DEFAULT '', \
         updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP )",
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS agent_permissions ( \
         workspace TEXT PRIMARY KEY, \
         allow TEXT NOT NULL DEFAULT '', \
         ask TEXT NOT NULL DEFAULT '', \
         deny TEXT NOT NULL DEFAULT '', \
         updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP )",
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// Load the permission rules for a workspace.
///
/// An unknown workspace has no rules, which means every action is asked about.
pub async fn load_permissions(pool: &SqlitePool, workspace: &str) -> Result<PermissionSet, String> {
    ensure_memory_schema(pool).await?;

    let row =
        sqlx::query("SELECT allow, ask, deny FROM agent_permissions WHERE workspace = $1 LIMIT 1")
            .bind(workspace.trim())
            .fetch_optional(pool)
            .await
            .map_err(|error| error.to_string())?;

    Ok(match row {
        Some(row) => PermissionSet::parse(
            &row.get::<String, _>("allow"),
            &row.get::<String, _>("ask"),
            &row.get::<String, _>("deny"),
        ),
        None => PermissionSet::default(),
    })
}

/// Save the permission rules for a workspace.
pub async fn save_permissions(
    pool: &SqlitePool,
    workspace: &str,
    permissions: &PermissionSet,
) -> Result<(), String> {
    ensure_memory_schema(pool).await?;

    let trimmed_workspace = workspace.trim();
    if trimmed_workspace.is_empty() {
        return Err("A workspace is required.".into());
    }

    let allow = permissions.allow.join("\n");
    let ask = permissions.ask.join("\n");
    let deny = permissions.deny.join("\n");

    if allow.trim().is_empty() && ask.trim().is_empty() && deny.trim().is_empty() {
        sqlx::query("DELETE FROM agent_permissions WHERE workspace = $1")
            .bind(trimmed_workspace)
            .execute(pool)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO agent_permissions (workspace, allow, ask, deny) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT(workspace) DO UPDATE SET \
         allow = excluded.allow, \
         ask = excluded.ask, \
         deny = excluded.deny, \
         updated_at = CURRENT_TIMESTAMP",
    )
    .bind(trimmed_workspace)
    .bind(allow)
    .bind(ask)
    .bind(deny)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// Load the stored project memory for a workspace.
///
/// Returns an empty string when the workspace has no stored memory.
pub async fn load(pool: &SqlitePool, workspace: &str) -> Result<String, String> {
    ensure_memory_schema(pool).await?;

    let row = sqlx::query("SELECT content FROM agent_project_memory WHERE workspace = $1 LIMIT 1")
        .bind(workspace.trim())
        .fetch_optional(pool)
        .await
        .map_err(|error| error.to_string())?;

    Ok(row
        .map(|row| row.get::<String, _>("content"))
        .unwrap_or_default())
}

/// Save the stored project memory for a workspace.
///
/// An empty string removes the entry rather than storing an empty row, so
/// "no memory" and "empty memory" stay the same state.
pub async fn save(pool: &SqlitePool, workspace: &str, content: &str) -> Result<(), String> {
    ensure_memory_schema(pool).await?;

    let trimmed_workspace = workspace.trim();
    if trimmed_workspace.is_empty() {
        return Err("A workspace is required.".into());
    }

    if content.trim().is_empty() {
        sqlx::query("DELETE FROM agent_project_memory WHERE workspace = $1")
            .bind(trimmed_workspace)
            .execute(pool)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(());
    }

    if content.len() > MAX_MEMORY_BYTES {
        return Err(format!(
            "Project instructions are too long. Keep them under {} KB.",
            MAX_MEMORY_BYTES / 1024
        ));
    }

    sqlx::query(
        "INSERT INTO agent_project_memory (workspace, content) \
         VALUES ($1, $2) \
         ON CONFLICT(workspace) DO UPDATE SET \
         content = excluded.content, \
         updated_at = CURRENT_TIMESTAMP",
    )
    .bind(trimmed_workspace)
    .bind(content)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// Find a `CLAUDE.md`-style file in the workspace root.
///
/// The candidates are tried in order, and the first one found wins. `CLAUDE.md` is
/// Claude Code's convention and `AGENTS.md` is the cross-tool convention, so both
/// are honoured.
pub fn discover(workspace_root: &Path) -> Option<(String, String)> {
    const CANDIDATES: [&str; 4] = ["ORBIT.md", "CLAUDE.md", "AGENTS.md", ".orbit/CLAUDE.md"];

    for candidate in CANDIDATES {
        let path = workspace_root.join(candidate);
        // A symlinked instructions file is skipped rather than followed: the
        // workspace confinement rules treat links as untrusted, and a link here
        // could pull in a file from outside the project.
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        if content.trim().is_empty() {
            continue;
        }
        return Some((candidate.to_string(), content));
    }

    None
}

/// Resolve the project memory for a workspace.
///
/// Stored memory takes precedence over a discovered file. The discovered file is
/// still reported so the UI can show where the instructions live.
pub async fn resolve(
    pool: &SqlitePool,
    workspace_root: &Path,
    workspace: &str,
) -> Result<ProjectMemory, String> {
    let stored = load(pool, workspace).await?;
    if !stored.trim().is_empty() {
        return Ok(ProjectMemory {
            content: stored,
            source: MemorySource::Stored,
            path: None,
            editable: true,
        });
    }

    if let Some((name, content)) = discover(workspace_root) {
        return Ok(ProjectMemory {
            content,
            source: MemorySource::Discovered,
            path: Some(name),
            editable: false,
        });
    }

    Ok(ProjectMemory {
        content: String::new(),
        source: MemorySource::None,
        path: None,
        editable: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.expect("pool");
        ensure_memory_schema(&pool).await.expect("schema");
        pool
    }

    #[tokio::test]
    async fn stores_and_loads_memory_per_workspace() {
        let pool = test_pool().await;

        save(&pool, "/tmp/one", "Use tabs.").await.expect("save");
        save(&pool, "/tmp/two", "Use spaces.").await.expect("save");

        assert_eq!(load(&pool, "/tmp/one").await.unwrap(), "Use tabs.");
        assert_eq!(load(&pool, "/tmp/two").await.unwrap(), "Use spaces.");
    }

    #[tokio::test]
    async fn saving_overwrites_previous_memory() {
        let pool = test_pool().await;
        save(&pool, "/tmp/one", "first").await.unwrap();
        save(&pool, "/tmp/one", "second").await.unwrap();
        assert_eq!(load(&pool, "/tmp/one").await.unwrap(), "second");
    }

    #[tokio::test]
    async fn saving_blank_memory_removes_it() {
        let pool = test_pool().await;
        save(&pool, "/tmp/one", "something").await.unwrap();
        save(&pool, "/tmp/one", "   ").await.unwrap();
        assert_eq!(load(&pool, "/tmp/one").await.unwrap(), "");
    }

    #[tokio::test]
    async fn loading_an_unknown_workspace_returns_nothing() {
        let pool = test_pool().await;
        assert_eq!(load(&pool, "/tmp/unknown").await.unwrap(), "");
    }

    #[tokio::test]
    async fn refuses_oversized_memory() {
        let pool = test_pool().await;
        let huge = "a".repeat(MAX_MEMORY_BYTES + 1);
        assert!(save(&pool, "/tmp/one", &huge).await.is_err());
    }

    #[test]
    fn discovers_a_claude_md_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("CLAUDE.md"), "Be concise.").unwrap();

        let found = discover(dir.path()).expect("discovered");
        assert_eq!(found.0, "CLAUDE.md");
        assert_eq!(found.1, "Be concise.");
    }

    #[test]
    fn discovers_an_agents_md_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("AGENTS.md"), "Be thorough.").unwrap();

        let found = discover(dir.path()).expect("discovered");
        assert_eq!(found.0, "AGENTS.md");
    }

    #[test]
    fn prefers_claude_md_over_agents_md() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("CLAUDE.md"), "claude").unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "agents").unwrap();

        let found = discover(dir.path()).expect("discovered");
        assert_eq!(found.0, "CLAUDE.md");
    }

    #[test]
    fn ignores_an_empty_instructions_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("CLAUDE.md"), "   \n  ").unwrap();
        assert!(discover(dir.path()).is_none());
    }

    #[test]
    fn ignores_a_symlinked_instructions_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let outside = tempfile::tempdir().expect("outside");
        let target = outside.path().join("secret.md");
        std::fs::write(&target, "secret").unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, dir.path().join("CLAUDE.md")).unwrap();

        #[cfg(unix)]
        assert!(
            discover(dir.path()).is_none(),
            "a symlinked instructions file must not be followed"
        );
    }

    #[tokio::test]
    async fn stored_memory_wins_over_a_discovered_file() {
        let pool = test_pool().await;
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("CLAUDE.md"), "discovered").unwrap();
        save(&pool, "/tmp/one", "stored").await.unwrap();

        let resolved = resolve(&pool, dir.path(), "/tmp/one").await.unwrap();
        assert_eq!(resolved.source, MemorySource::Stored);
        assert_eq!(resolved.content, "stored");
        assert!(resolved.editable);
    }

    #[tokio::test]
    async fn discovered_memory_is_used_when_nothing_is_stored() {
        let pool = test_pool().await;
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("CLAUDE.md"), "discovered").unwrap();

        let resolved = resolve(&pool, dir.path(), "/tmp/one").await.unwrap();
        assert_eq!(resolved.source, MemorySource::Discovered);
        assert_eq!(resolved.content, "discovered");
        assert_eq!(resolved.path.as_deref(), Some("CLAUDE.md"));
        assert!(!resolved.editable);
    }

    #[tokio::test]
    async fn no_memory_at_all_reports_none() {
        let pool = test_pool().await;
        let dir = tempfile::tempdir().expect("temp dir");

        let resolved = resolve(&pool, dir.path(), "/tmp/one").await.unwrap();
        assert_eq!(resolved.source, MemorySource::None);
        assert!(resolved.content.is_empty());
    }

    #[tokio::test]
    async fn stores_and_loads_permission_rules() {
        let pool = test_pool().await;
        let set = PermissionSet::parse("Bash(git *)", "Bash(npm *)", "Bash(rm *)");

        save_permissions(&pool, "/tmp/one", &set)
            .await
            .expect("save");

        let loaded = load_permissions(&pool, "/tmp/one").await.expect("load");
        assert_eq!(loaded.allow, vec!["Bash(git *)"]);
        assert_eq!(loaded.ask, vec!["Bash(npm *)"]);
        assert_eq!(loaded.deny, vec!["Bash(rm *)"]);
    }

    #[tokio::test]
    async fn loading_permissions_for_an_unknown_workspace_gives_no_rules() {
        let pool = test_pool().await;
        let loaded = load_permissions(&pool, "/tmp/unknown").await.expect("load");
        assert!(loaded.is_empty());
    }

    #[tokio::test]
    async fn saving_empty_permissions_removes_the_entry() {
        let pool = test_pool().await;
        save_permissions(&pool, "/tmp/one", &PermissionSet::parse("Bash", "", ""))
            .await
            .unwrap();

        save_permissions(&pool, "/tmp/one", &PermissionSet::default())
            .await
            .unwrap();

        assert!(
            load_permissions(&pool, "/tmp/one")
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn permissions_are_stored_per_workspace() {
        let pool = test_pool().await;
        save_permissions(
            &pool,
            "/tmp/one",
            &PermissionSet::parse("Bash(git *)", "", ""),
        )
        .await
        .unwrap();
        save_permissions(
            &pool,
            "/tmp/two",
            &PermissionSet::parse("Bash(npm *)", "", ""),
        )
        .await
        .unwrap();

        assert_eq!(
            load_permissions(&pool, "/tmp/one").await.unwrap().allow,
            vec!["Bash(git *)"]
        );
        assert_eq!(
            load_permissions(&pool, "/tmp/two").await.unwrap().allow,
            vec!["Bash(npm *)"]
        );
    }
}
