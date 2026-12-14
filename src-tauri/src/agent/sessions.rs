//! Persistence for agent sessions and their transcripts.
//!
//! Sessions are stored in the same SQLite database as the rest of ORBIT's local
//! state. Writes go through the audited `execute_index_transaction` command, so
//! every statement issued here must appear in the allowlist in `lib.rs`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Row, SqlitePool};

/// A stored agent session.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSession {
    pub id: String,
    pub title: String,
    pub workspace: String,
    pub model: String,
    /// Which mode the session belongs to: `"chat"` or `"code"`.
    ///
    /// A chat can hold a workspace too, so the workspace on its own does not
    /// say which list the session belongs in. The mode does.
    pub mode: String,
    /// True when the session has been filed away from the active list.
    pub archived: bool,
    /// When the session was archived, if it was.
    pub archived_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// A stored message in an agent session.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredAgentMessage {
    pub id: i64,
    pub session_id: String,
    pub role: String,
    pub content: String,
    pub tool_calls: Option<Value>,
    #[serde(default)]
    pub images: Option<Vec<String>>,
    /// The model that produced this message, for assistant turns.
    ///
    /// The transcript is re-read from disk after every turn, so an answer has
    /// to carry its model in the database — an in-memory stamp would not
    /// survive a reload.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub duration_ms: Option<i64>,
    pub created_at: String,
}

/// Derive a session title from its first user message.
pub fn derive_title(message: &str) -> String {
    let trimmed = message.trim().replace(['\n', '\r'], " ");
    if trimmed.is_empty() {
        return "New session".into();
    }
    let mut title: String = trimmed.chars().take(60).collect();
    if trimmed.chars().count() > 60 {
        title.push('…');
    }
    title
}

/// Generate an id for a new session.
pub fn new_session_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    // The clock alone is not enough: two sessions created in the same clock
    // tick would share an id, and the second would overwrite the first.
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("agent_{nanos:x}_{sequence:x}")
}

/// List the sessions for a workspace, most recently updated first.
///
/// Archived sessions are hidden unless `include_archived` is set, so the
/// active list stays focused on the sessions the user is working in.
///
/// The mode and the folder narrow the list down. Chat and Code each keep
/// their own list, and the folder decides which list a session is in — so
/// loading one mode's chats must not drag in the other mode's sessions, or
/// the sessions of every other folder the user has ever opened.
pub async fn list_sessions(
    pool: &SqlitePool,
    workspace: Option<&str>,
    include_archived: bool,
) -> Result<Vec<AgentSession>, String> {
    list_sessions_for_mode(pool, workspace, include_archived, None).await
}

/// List the sessions of one mode, most recently updated first.
///
/// A `mode` of `None` returns the sessions of every mode, which is what the
/// caller wants when it needs the whole set — the folder listing, or a
/// lookup by id.
pub async fn list_sessions_for_mode(
    pool: &SqlitePool,
    workspace: Option<&str>,
    include_archived: bool,
    mode: Option<&str>,
) -> Result<Vec<AgentSession>, String> {
    let rows = match (workspace, include_archived, mode) {
        (Some(workspace), false, Some(mode)) => {
            sqlx::query(
                "SELECT id, title, workspace, model, mode, archived, archived_at, created_at, updated_at \
                 FROM agent_sessions WHERE workspace = $1 AND mode = $2 AND archived = 0 \
                 ORDER BY updated_at DESC, rowid DESC LIMIT 100",
            )
            .bind(workspace)
            .bind(mode)
            .fetch_all(pool)
            .await
            .map_err(|error| error.to_string())?
        }
        (Some(workspace), true, Some(mode)) => {
            sqlx::query(
                "SELECT id, title, workspace, model, mode, archived, archived_at, created_at, updated_at \
                 FROM agent_sessions WHERE workspace = $1 AND mode = $2 \
                 ORDER BY updated_at DESC, rowid DESC LIMIT 100",
            )
            .bind(workspace)
            .bind(mode)
            .fetch_all(pool)
            .await
            .map_err(|error| error.to_string())?
        }
        (Some(workspace), false, None) => {
            sqlx::query(
                "SELECT id, title, workspace, model, mode, archived, archived_at, created_at, updated_at \
                 FROM agent_sessions WHERE workspace = $1 AND archived = 0 \
                 ORDER BY updated_at DESC, rowid DESC LIMIT 100",
            )
            .bind(workspace)
            .fetch_all(pool)
            .await
            .map_err(|error| error.to_string())?
        }
        (Some(workspace), true, None) => {
            sqlx::query(
                "SELECT id, title, workspace, model, mode, archived, archived_at, created_at, updated_at \
                 FROM agent_sessions WHERE workspace = $1 \
                 ORDER BY updated_at DESC, rowid DESC LIMIT 100",
            )
            .bind(workspace)
            .fetch_all(pool)
            .await
            .map_err(|error| error.to_string())?
        }
        (None, false, Some(mode)) => {
            sqlx::query(
                "SELECT id, title, workspace, model, mode, archived, archived_at, created_at, updated_at \
                 FROM agent_sessions WHERE mode = $1 AND archived = 0 \
                 ORDER BY updated_at DESC, rowid DESC LIMIT 100",
            )
            .bind(mode)
            .fetch_all(pool)
            .await
            .map_err(|error| error.to_string())?
        }
        (None, true, Some(mode)) => {
            sqlx::query(
                "SELECT id, title, workspace, model, mode, archived, archived_at, created_at, updated_at \
                 FROM agent_sessions WHERE mode = $1 \
                 ORDER BY updated_at DESC, rowid DESC LIMIT 100",
            )
            .bind(mode)
            .fetch_all(pool)
            .await
            .map_err(|error| error.to_string())?
        }
        (None, false, None) => {
            sqlx::query(
                "SELECT id, title, workspace, model, mode, archived, archived_at, created_at, updated_at \
                 FROM agent_sessions WHERE archived = 0 \
                 ORDER BY updated_at DESC, rowid DESC LIMIT 100",
            )
            .fetch_all(pool)
            .await
            .map_err(|error| error.to_string())?
        }
        (None, true, None) => {
            sqlx::query(
                "SELECT id, title, workspace, model, mode, archived, archived_at, created_at, updated_at \
                 FROM agent_sessions ORDER BY updated_at DESC, rowid DESC LIMIT 100",
            )
            .fetch_all(pool)
            .await
            .map_err(|error| error.to_string())?
        }
    };

    Ok(rows.iter().map(session_from_row).collect())
}

/// Read a session out of a result row.
fn session_from_row(row: &sqlx::sqlite::SqliteRow) -> AgentSession {
    let archived_at: Option<String> = row.get("archived_at");
    AgentSession {
        id: row.get::<String, _>("id"),
        title: row.get::<String, _>("title"),
        workspace: row.get::<String, _>("workspace"),
        model: row.get::<String, _>("model"),
        // A row without a mode predates the column, and every session back
        // then was a code session.
        mode: row
            .try_get::<Option<String>, _>("mode")
            .ok()
            .flatten()
            .filter(|mode| !mode.trim().is_empty())
            .unwrap_or_else(|| "code".to_string()),
        archived: row.get::<i64, _>("archived") != 0,
        archived_at,
        created_at: row.get::<String, _>("created_at"),
        updated_at: row.get::<String, _>("updated_at"),
    }
}

/// Load every message in a session, oldest first.
pub async fn list_messages(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Vec<StoredAgentMessage>, String> {
    let rows = sqlx::query(
        "SELECT id, session_id, role, content, tool_calls, images, model, duration_ms, created_at \
         FROM agent_messages WHERE session_id = $1 ORDER BY id ASC LIMIT 500",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(rows
        .iter()
        .map(|row| {
            let tool_calls: Option<String> = row.get("tool_calls");
            let images: Option<String> = row.get("images");
            StoredAgentMessage {
                id: row.get::<i64, _>("id"),
                session_id: row.get::<String, _>("session_id"),
                role: row.get::<String, _>("role"),
                content: row.get::<String, _>("content"),
                tool_calls: tool_calls
                    .filter(|text| !text.is_empty())
                    .and_then(|text| serde_json::from_str(&text).ok()),
                images: images
                    .filter(|text| !text.is_empty())
                    .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
                    .filter(|list| !list.is_empty()),
                model: row
                    .get::<Option<String>, _>("model")
                    .filter(|model| !model.trim().is_empty()),
                duration_ms: row.get::<Option<i64>, _>("duration_ms"),
                created_at: row.get::<String, _>("created_at"),
            }
        })
        .collect())
}

/// Insert a message into a session.
///
/// `model` records which model produced the message, so an assistant answer
/// can say so even after the transcript is reloaded from disk.
pub async fn insert_message(
    pool: &SqlitePool,
    session_id: &str,
    role: &str,
    content: &str,
    tool_calls: Option<&Value>,
    images: Option<&[String]>,
    model: Option<&str>,
    duration_ms: Option<i64>,
) -> Result<i64, String> {
    let serialized = tool_calls
        .map(|value| value.to_string())
        .unwrap_or_default();
    let serialized_images = images
        .filter(|list| !list.is_empty())
        .and_then(|list| serde_json::to_string(list).ok());

    let result = sqlx::query(
        "INSERT INTO agent_messages (session_id, role, content, tool_calls, images, model, duration_ms) \
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(session_id)
    .bind(role)
    .bind(content)
    .bind(serialized)
    .bind(serialized_images)
    .bind(model.map(str::trim).filter(|value| !value.is_empty()))
    .bind(duration_ms)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    sqlx::query("UPDATE agent_sessions SET updated_at = CURRENT_TIMESTAMP WHERE id = $1")
        .bind(session_id)
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;

    Ok(result.last_insert_rowid())
}

/// Delete every message in a session from `from_id` onwards.
///
/// A turn is retried by dropping it from the transcript and sending it again,
/// so the messages of the failed turn have to go — otherwise the next reload
/// would show the turn twice, and the agent would see the old attempt in its
/// conversation.
pub async fn delete_messages_from(
    pool: &SqlitePool,
    session_id: &str,
    from_id: i64,
) -> Result<(), String> {
    sqlx::query("DELETE FROM agent_messages WHERE session_id = $1 AND id >= $2")
        .bind(session_id)
        .bind(from_id)
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;

    Ok(())
}

/// Insert a session.
///
/// `mode` records which list the session belongs in — `"chat"` or `"code"`.
pub async fn insert_session(
    pool: &SqlitePool,
    id: &str,
    title: &str,
    workspace: &str,
    model: &str,
    mode: &str,
) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO agent_sessions (id, title, workspace, model, mode) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(title)
    .bind(workspace)
    .bind(model)
    .bind(mode)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// Rename a session.
pub async fn rename_session(pool: &SqlitePool, id: &str, title: &str) -> Result<(), String> {
    sqlx::query(
        "UPDATE agent_sessions SET title = $1, updated_at = CURRENT_TIMESTAMP WHERE id = $2",
    )
    .bind(title)
    .bind(id)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// Update the workspace or model for a session.
pub async fn update_session(
    pool: &SqlitePool,
    id: &str,
    workspace: Option<&str>,
    model: Option<&str>,
) -> Result<(), String> {
    if let Some(workspace) = workspace {
        sqlx::query("UPDATE agent_sessions SET workspace = $1 WHERE id = $2")
            .bind(workspace)
            .bind(id)
            .execute(pool)
            .await
            .map_err(|error| error.to_string())?;
    }
    if let Some(model) = model {
        sqlx::query("UPDATE agent_sessions SET model = $1 WHERE id = $2")
            .bind(model)
            .bind(id)
            .execute(pool)
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Delete a session and its messages.
pub async fn delete_session(pool: &SqlitePool, id: &str) -> Result<(), String> {
    sqlx::query("DELETE FROM agent_messages WHERE session_id = $1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;
    sqlx::query("DELETE FROM agent_sessions WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Fork a session by creating a new session with a copy of its message history.
pub async fn fork_session(pool: &SqlitePool, source_id: &str) -> Result<AgentSession, String> {
    let row = sqlx::query(
        "SELECT id, title, workspace, model, mode, archived, archived_at, created_at, updated_at \
         FROM agent_sessions WHERE id = $1 LIMIT 1",
    )
    .bind(source_id)
    .fetch_optional(pool)
    .await
    .map_err(|error| error.to_string())?
    .ok_or_else(|| format!("Session '{source_id}' not found."))?;

    let source_title: String = row.get("title");
    let source_workspace: String = row.get("workspace");
    let source_model: String = row.get("model");
    // A fork stays in the mode of its source — otherwise forking a chat would
    // file the copy under the wrong list.
    let source_mode: String = row
        .try_get::<Option<String>, _>("mode")
        .ok()
        .flatten()
        .filter(|mode| !mode.trim().is_empty())
        .unwrap_or_else(|| "code".to_string());

    let new_id = new_session_id();
    let new_title = format!("{source_title} (fork)");
    insert_session(
        pool,
        &new_id,
        &new_title,
        &source_workspace,
        &source_model,
        &source_mode,
    )
    .await?;

    let messages = list_messages(pool, source_id).await?;
    for msg in messages {
        insert_message(
            pool,
            &new_id,
            &msg.role,
            &msg.content,
            msg.tool_calls.as_ref(),
            msg.images.as_deref(),
            msg.model.as_deref(),
            msg.duration_ms,
        )
        .await?;
    }

    let created_row = sqlx::query(
        "SELECT id, title, workspace, model, mode, archived, archived_at, created_at, updated_at \
         FROM agent_sessions WHERE id = $1 LIMIT 1",
    )
    .bind(&new_id)
    .fetch_one(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(session_from_row(&created_row))
}

/// File a session away from the active list, or bring it back.
///
/// Archiving keeps the transcript on disk — it only hides the session from the
/// active list, so it can be restored later. `updated_at` is left alone: the
/// session's place in the active list is not what archiving changes.
pub async fn set_session_archived(
    pool: &SqlitePool,
    id: &str,
    archived: bool,
) -> Result<(), String> {
    let archived_flag = if archived { 1 } else { 0 };

    if archived {
        sqlx::query(
            "UPDATE agent_sessions \
             SET archived = $1, archived_at = CURRENT_TIMESTAMP WHERE id = $2",
        )
        .bind(archived_flag)
        .bind(id)
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;
    } else {
        sqlx::query("UPDATE agent_sessions SET archived = $1, archived_at = NULL WHERE id = $2")
            .bind(archived_flag)
            .bind(id)
            .execute(pool)
            .await
            .map_err(|error| error.to_string())?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pool with the real schema, for the archive tests.
    async fn test_pool() -> (tempfile::TempDir, SqlitePool) {
        let temp = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(&temp.path().join("orbit.db"))
            .await
            .unwrap();
        (temp, pool)
    }

    #[tokio::test]
    async fn an_archived_session_leaves_the_active_list() {
        let (_temp, pool) = test_pool().await;
        insert_session(&pool, "s1", "First", "/ws", "model", "code")
            .await
            .unwrap();

        let active = list_sessions(&pool, None, false).await.unwrap();
        assert_eq!(active.len(), 1);
        assert!(!active[0].archived);

        set_session_archived(&pool, "s1", true).await.unwrap();

        let active = list_sessions(&pool, None, false).await.unwrap();
        assert!(
            active.is_empty(),
            "an archived session is hidden from the active list"
        );

        let all = list_sessions(&pool, None, true).await.unwrap();
        assert_eq!(all.len(), 1);
        assert!(all[0].archived);
        assert!(all[0].archived_at.is_some());
    }

    #[tokio::test]
    async fn an_archived_session_comes_back_when_unarchived() {
        let (_temp, pool) = test_pool().await;
        insert_session(&pool, "s1", "First", "/ws", "model", "code")
            .await
            .unwrap();
        set_session_archived(&pool, "s1", true).await.unwrap();

        set_session_archived(&pool, "s1", false).await.unwrap();

        let active = list_sessions(&pool, None, false).await.unwrap();
        assert_eq!(active.len(), 1);
        assert!(!active[0].archived);
        assert!(
            active[0].archived_at.is_none(),
            "unarchiving clears the archive timestamp"
        );
    }

    #[tokio::test]
    async fn archiving_one_session_leaves_the_others_alone() {
        let (_temp, pool) = test_pool().await;
        insert_session(&pool, "s1", "First", "/ws", "model", "code")
            .await
            .unwrap();
        insert_session(&pool, "s2", "Second", "/ws", "model", "code")
            .await
            .unwrap();

        set_session_archived(&pool, "s1", true).await.unwrap();

        let active = list_sessions(&pool, None, false).await.unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].id, "s2");
    }

    #[tokio::test]
    async fn a_fork_of_an_archived_session_starts_active() {
        let (_temp, pool) = test_pool().await;
        insert_session(&pool, "s1", "First", "/ws", "model", "code")
            .await
            .unwrap();
        set_session_archived(&pool, "s1", true).await.unwrap();

        let forked = fork_session(&pool, "s1").await.unwrap();

        assert!(!forked.archived);
        assert_eq!(forked.title, "First (fork)");
    }

    #[tokio::test]
    async fn a_session_keeps_the_mode_it_was_created_in() {
        let (_temp, pool) = test_pool().await;
        insert_session(&pool, "s1", "Chat", "/ws", "model", "chat")
            .await
            .unwrap();

        let list = list_sessions(&pool, None, true).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].mode, "chat");
    }

    #[tokio::test]
    async fn a_fork_stays_in_the_mode_of_its_source() {
        let (_temp, pool) = test_pool().await;
        insert_session(&pool, "s1", "Chat", "/ws", "model", "chat")
            .await
            .unwrap();

        let forked = fork_session(&pool, "s1").await.unwrap();

        assert_eq!(forked.mode, "chat");
    }

    #[tokio::test]
    async fn a_mode_only_lists_the_sessions_of_that_mode() {
        let (_temp, pool) = test_pool().await;
        insert_session(&pool, "chat_1", "Chat", "/ws", "model", "chat")
            .await
            .unwrap();
        insert_session(&pool, "code_1", "Code", "/ws", "model", "code")
            .await
            .unwrap();

        let chats = list_sessions_for_mode(&pool, Some("/ws"), false, Some("chat"))
            .await
            .unwrap();
        let codes = list_sessions_for_mode(&pool, Some("/ws"), false, Some("code"))
            .await
            .unwrap();

        // The same folder in both modes must not cross the lists.
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0].id, "chat_1");
        assert_eq!(codes.len(), 1);
        assert_eq!(codes[0].id, "code_1");
    }

    #[tokio::test]
    async fn a_mode_only_lists_the_sessions_of_its_folder() {
        let (_temp, pool) = test_pool().await;
        insert_session(&pool, "in_ws", "Here", "/ws", "model", "chat")
            .await
            .unwrap();
        insert_session(&pool, "in_other", "Elsewhere", "/other", "model", "chat")
            .await
            .unwrap();

        let list = list_sessions_for_mode(&pool, Some("/ws"), false, Some("chat"))
            .await
            .unwrap();

        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "in_ws");
    }

    #[tokio::test]
    async fn a_chat_with_no_folder_is_listed_under_the_empty_folder() {
        // The chat that is not about a folder has its own scope, and it is
        // reached by asking for the empty workspace.
        let (_temp, pool) = test_pool().await;
        insert_session(&pool, "loose", "Hello", "", "model", "chat")
            .await
            .unwrap();
        insert_session(&pool, "filed", "In a folder", "/ws", "model", "chat")
            .await
            .unwrap();

        let loose = list_sessions_for_mode(&pool, Some(""), false, Some("chat"))
            .await
            .unwrap();
        let filed = list_sessions_for_mode(&pool, Some("/ws"), false, Some("chat"))
            .await
            .unwrap();

        assert_eq!(loose.len(), 1);
        assert_eq!(loose[0].id, "loose");
        assert_eq!(filed.len(), 1);
        assert_eq!(filed[0].id, "filed");
    }

    #[test]
    fn derives_a_readable_title() {
        assert_eq!(
            derive_title("How does the tool loop work?"),
            "How does the tool loop work?"
        );
    }

    #[test]
    fn title_is_truncated_with_an_ellipsis() {
        let title = derive_title(&"x".repeat(200));
        assert!(title.chars().count() <= 61);
        assert!(title.ends_with('…'));
    }

    #[test]
    fn empty_message_gets_a_default_title() {
        assert_eq!(derive_title("   "), "New session");
    }

    #[test]
    fn session_ids_are_unique() {
        let first = new_session_id();
        let second = new_session_id();
        assert_ne!(first, second);
        assert!(first.starts_with("agent_"));
    }

    #[test]
    fn session_ids_do_not_collide_when_made_in_a_burst() {
        // The clock alone can return the same nanosecond twice, which would
        // give two sessions the same id and let one overwrite the other.
        let ids: std::collections::HashSet<String> = (0..1000).map(|_| new_session_id()).collect();
        assert_eq!(ids.len(), 1000);
    }
}
