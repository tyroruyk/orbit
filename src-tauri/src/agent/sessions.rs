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
pub async fn list_sessions(
    pool: &SqlitePool,
    workspace: Option<&str>,
) -> Result<Vec<AgentSession>, String> {
    let rows = match workspace {
        Some(workspace) => sqlx::query(
            "SELECT id, title, workspace, model, created_at, updated_at \
                 FROM agent_sessions WHERE workspace = $1 \
                 ORDER BY updated_at DESC, rowid DESC LIMIT 100",
        )
        .bind(workspace)
        .fetch_all(pool)
        .await
        .map_err(|error| error.to_string())?,
        None => sqlx::query(
            "SELECT id, title, workspace, model, created_at, updated_at \
                 FROM agent_sessions ORDER BY updated_at DESC, rowid DESC LIMIT 100",
        )
        .fetch_all(pool)
        .await
        .map_err(|error| error.to_string())?,
    };

    Ok(rows
        .iter()
        .map(|row| AgentSession {
            id: row.get::<String, _>("id"),
            title: row.get::<String, _>("title"),
            workspace: row.get::<String, _>("workspace"),
            model: row.get::<String, _>("model"),
            created_at: row.get::<String, _>("created_at"),
            updated_at: row.get::<String, _>("updated_at"),
        })
        .collect())
}

/// Load every message in a session, oldest first.
pub async fn list_messages(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Vec<StoredAgentMessage>, String> {
    let rows = sqlx::query(
        "SELECT id, session_id, role, content, tool_calls, created_at \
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
            StoredAgentMessage {
                id: row.get::<i64, _>("id"),
                session_id: row.get::<String, _>("session_id"),
                role: row.get::<String, _>("role"),
                content: row.get::<String, _>("content"),
                tool_calls: tool_calls
                    .filter(|text| !text.is_empty())
                    .and_then(|text| serde_json::from_str(&text).ok()),
                created_at: row.get::<String, _>("created_at"),
            }
        })
        .collect())
}

/// Insert a message into a session.
pub async fn insert_message(
    pool: &SqlitePool,
    session_id: &str,
    role: &str,
    content: &str,
    tool_calls: Option<&Value>,
) -> Result<i64, String> {
    let serialized = tool_calls
        .map(|value| value.to_string())
        .unwrap_or_default();

    let result = sqlx::query(
        "INSERT INTO agent_messages (session_id, role, content, tool_calls) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(session_id)
    .bind(role)
    .bind(content)
    .bind(serialized)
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
pub async fn insert_session(
    pool: &SqlitePool,
    id: &str,
    title: &str,
    workspace: &str,
    model: &str,
) -> Result<(), String> {
    sqlx::query("INSERT INTO agent_sessions (id, title, workspace, model) VALUES ($1, $2, $3, $4)")
        .bind(id)
        .bind(title)
        .bind(workspace)
        .bind(model)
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

#[cfg(test)]
mod tests {
    use super::*;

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
