//! Evolving workspace playbook (Harness² harnessing-level recursion).
//!
//! Captures evidence-backed lessons from completed agent turns (verified build
//! and test commands, recovery patterns, and user-approved conventions) in
//! SQLite so ORBIT gets measurably sharper on a workspace over time.

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

use crate::agent::ToolExecutionTrace;
use crate::agent::harness2;

/// Maximum number of active playbook entries injected into a system prompt.
pub const MAX_ACTIVE_PLAYBOOK_ENTRIES: usize = 20;

/// One learned entry in a workspace's evolving playbook.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookEntry {
    pub id: String,
    pub workspace: String,
    pub category: String,
    pub lesson: String,
    pub evidence: String,
    pub status: String,
    pub hit_count: i64,
    pub updated_at: String,
}

/// Create the `agent_playbook_entries` table if it does not exist.
pub async fn ensure_playbook_schema(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS agent_playbook_entries ( \
         id TEXT PRIMARY KEY, \
         workspace TEXT NOT NULL, \
         category TEXT NOT NULL DEFAULT 'convention', \
         lesson TEXT NOT NULL, \
         evidence TEXT NOT NULL DEFAULT '', \
         status TEXT NOT NULL DEFAULT 'proposed', \
         hit_count INTEGER NOT NULL DEFAULT 1, \
         updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, \
         UNIQUE(workspace, lesson) )",
    )
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// List all playbook entries for a workspace (proposed first, then active, then rejected).
pub async fn list_entries(
    pool: &SqlitePool,
    workspace: &str,
) -> Result<Vec<PlaybookEntry>, String> {
    ensure_playbook_schema(pool).await?;

    let rows = sqlx::query(
        "SELECT id, workspace, category, lesson, evidence, status, hit_count, updated_at \
         FROM agent_playbook_entries \
         WHERE workspace = ? \
         ORDER BY CASE status WHEN 'proposed' THEN 0 WHEN 'active' THEN 1 ELSE 2 END, \
                  hit_count DESC, updated_at DESC",
    )
    .bind(workspace)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(rows
        .into_iter()
        .map(|row| PlaybookEntry {
            id: row.get("id"),
            workspace: row.get("workspace"),
            category: row.get("category"),
            lesson: row.get("lesson"),
            evidence: row.get("evidence"),
            status: row.get("status"),
            hit_count: row.get("hit_count"),
            updated_at: row.get("updated_at"),
        })
        .collect())
}

/// List only active playbook entries for prompt injection.
pub async fn list_active_entries(
    pool: &SqlitePool,
    workspace: &str,
) -> Result<Vec<PlaybookEntry>, String> {
    ensure_playbook_schema(pool).await?;

    let rows = sqlx::query(
        "SELECT id, workspace, category, lesson, evidence, status, hit_count, updated_at \
         FROM agent_playbook_entries \
         WHERE workspace = ? AND status = 'active' \
         ORDER BY hit_count DESC, updated_at DESC \
         LIMIT ?",
    )
    .bind(workspace)
    .bind(MAX_ACTIVE_PLAYBOOK_ENTRIES as i64)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(rows
        .into_iter()
        .map(|row| PlaybookEntry {
            id: row.get("id"),
            workspace: row.get("workspace"),
            category: row.get("category"),
            lesson: row.get("lesson"),
            evidence: row.get("evidence"),
            status: row.get("status"),
            hit_count: row.get("hit_count"),
            updated_at: row.get("updated_at"),
        })
        .collect())
}

/// Propose a new lesson for a workspace, or increment `hit_count` if it already exists.
pub async fn propose_entry(
    pool: &SqlitePool,
    workspace: &str,
    category: &str,
    lesson: &str,
    evidence: &str,
) -> Result<(), String> {
    let lesson = lesson.trim();
    if lesson.is_empty() {
        return Ok(());
    }
    ensure_playbook_schema(pool).await?;

    let id = format!(
        "pb-{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );

    sqlx::query(
        "INSERT INTO agent_playbook_entries (id, workspace, category, lesson, evidence, status, hit_count) \
         VALUES (?, ?, ?, ?, ?, 'active', 1) \
         ON CONFLICT(workspace, lesson) DO UPDATE SET \
           hit_count = hit_count + 1, \
           evidence = CASE WHEN excluded.evidence != '' THEN excluded.evidence ELSE evidence END, \
           updated_at = CURRENT_TIMESTAMP",
    )
    .bind(id)
    .bind(workspace)
    .bind(category)
    .bind(lesson)
    .bind(evidence)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// Update an entry's status (`proposed` | `active` | `rejected`).
pub async fn set_entry_status(pool: &SqlitePool, id: &str, status: &str) -> Result<(), String> {
    if !matches!(status, "proposed" | "active" | "rejected") {
        return Err(format!("Invalid playbook status `{status}`."));
    }
    ensure_playbook_schema(pool).await?;

    sqlx::query(
        "UPDATE agent_playbook_entries \
         SET status = ?, updated_at = CURRENT_TIMESTAMP \
         WHERE id = ?",
    )
    .bind(status)
    .bind(id)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;

    Ok(())
}

/// Delete a playbook entry permanently.
pub async fn delete_entry(pool: &SqlitePool, id: &str) -> Result<(), String> {
    ensure_playbook_schema(pool).await?;

    sqlx::query("DELETE FROM agent_playbook_entries WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|error| error.to_string())?;

    Ok(())
}

/// Format active playbook entries as a concise prompt section.
pub fn format_active_playbook(entries: &[PlaybookEntry]) -> Option<String> {
    if entries.is_empty() {
        return None;
    }
    let mut out = String::from(
        "## Workspace Playbook (verified lessons)\n\
         Apply these verified patterns from prior sessions in this workspace:\n",
    );
    for entry in entries {
        out.push_str(&format!("- [{}] {}\n", entry.category, entry.lesson));
    }
    Some(out)
}

/// Extract deterministic, evidence-backed lessons from a completed turn's tool traces.
///
/// Returns `(category, lesson, evidence)` tuples.
pub fn extract_verified_lessons(
    tool_calls: &[ToolExecutionTrace],
) -> Vec<(String, String, String)> {
    let mut lessons = Vec::new();

    for trace in tool_calls {
        if trace.name != "run_command" || trace.status != "completed" {
            continue;
        }
        let Some(cmd) = trace
            .arguments
            .get("command")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 160)
        else {
            continue;
        };

        let lower = cmd.to_ascii_lowercase();
        let category =
            if lower.contains("test") || lower.contains("pytest") || lower.contains("vitest") {
                Some("test_cmd")
            } else if lower.contains("build")
                || lower.contains("check")
                || lower.contains("lint")
                || lower.contains("clippy")
            {
                Some("build_cmd")
            } else {
                None
            };

        if let Some(category) = category {
            let lesson = format!("Verified `{category}` command: `{cmd}`");
            let evidence = format!("Succeeded in {}ms", trace.duration_ms.unwrap_or(0));
            if !lessons.iter().any(|(_, existing, _)| existing == &lesson) {
                lessons.push((category.to_string(), lesson, evidence));
            }
        }
    }

    lessons
}

/// Parse a Harness² Experience Reflector response and propose at most one
/// transferable lesson into the workspace playbook when backed by non-confounded
/// edit evidence.
pub async fn record_reflector_output(
    pool: &SqlitePool,
    workspace: &str,
    raw_output: &str,
) -> Result<Option<String>, String> {
    let parsed = harness2::parse_reflector_output(raw_output);
    let Some(exp) = parsed.experience else {
        return Ok(None);
    };

    let has_non_confounded = parsed.edits.iter().any(|e| {
        matches!(
            e.verdict,
            harness2::EditVerdict::Helped | harness2::EditVerdict::Hurt
        )
    });
    if !has_non_confounded {
        return Ok(None);
    }

    let lesson = format!("When {}: {}", exp.cue, exp.lesson);
    let evidence = format!("{} (confidence: {})", exp.evidence, exp.confidence);
    propose_entry(pool, workspace, "harness2", &lesson, &evidence).await?;
    Ok(Some(lesson))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn memory_pool() -> SqlitePool {
        SqlitePool::connect("sqlite::memory:")
            .await
            .expect("in-memory sqlite")
    }

    #[tokio::test]
    async fn proposes_deduplicates_and_activates_playbook_entries() {
        let pool = memory_pool().await;

        propose_entry(
            &pool,
            "/repo",
            "test_cmd",
            "Verified `test_cmd` command: `cargo test`",
            "Succeeded in 1200ms",
        )
        .await
        .unwrap();

        // Proposing the same lesson again increments hit_count instead of duplicating.
        propose_entry(
            &pool,
            "/repo",
            "test_cmd",
            "Verified `test_cmd` command: `cargo test`",
            "Succeeded in 900ms",
        )
        .await
        .unwrap();

        let all = list_entries(&pool, "/repo").await.unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].status, "active");
        assert_eq!(all[0].hit_count, 2);

        // Automatically active on creation.
        let active = list_active_entries(&pool, "/repo").await.unwrap();
        assert_eq!(active.len(), 1);
        let rendered = format_active_playbook(&active).unwrap();
        assert!(rendered.contains("cargo test"));

        // User can reject it later, and re-proposing does not re-activate it.
        set_entry_status(&pool, &all[0].id, "rejected")
            .await
            .unwrap();
        propose_entry(
            &pool,
            "/repo",
            "test_cmd",
            "Verified `test_cmd` command: `cargo test`",
            "Succeeded in 800ms",
        )
        .await
        .unwrap();
        assert!(
            list_active_entries(&pool, "/repo")
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn extracts_verified_build_and_test_commands_from_traces() {
        let traces = vec![
            ToolExecutionTrace {
                id: "1".into(),
                name: "run_command".into(),
                arguments: json!({ "command": "npm run build" }),
                summary: "Run `npm run build`".into(),
                status: "completed".into(),
                result: Some("ok".into()),
                error: None,
                duration_ms: Some(420),
            },
            ToolExecutionTrace {
                id: "2".into(),
                name: "run_command".into(),
                arguments: json!({ "command": "cargo test" }),
                summary: "Run `cargo test`".into(),
                status: "failed".into(),
                result: None,
                error: Some("failed".into()),
                duration_ms: Some(100),
            },
        ];

        let extracted = extract_verified_lessons(&traces);
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].0, "build_cmd");
        assert!(extracted[0].1.contains("npm run build"));
    }
}
