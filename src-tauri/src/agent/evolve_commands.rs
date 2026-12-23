use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{Row, SqlitePool};
use tauri::State;

use crate::db::DbState;
use crate::providers::{CallbackSink, ChatRequest, StreamChunk};

use super::AgentState;
use super::evolve::{
    CandidateSummary, apply_search_replace_blocks, extract_evolve_blocks, parse_eval_metrics,
    sample_parent_and_inspirations,
};
use super::harness2::{HarnessTree, ValidationError, validate_harness_tree};
use super::workspace::Workspace;

const EVAL_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_SNAPSHOT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_SNAPSHOT_ENTRIES: usize = 100_000;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[tauri::command]
pub fn validate_agent_harness(tree: HarnessTree) -> Result<(), Vec<ValidationError>> {
    validate_harness_tree(&tree)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvolveCandidate {
    pub id: String,
    pub generation: usize,
    pub island_id: usize,
    pub model_used: String,
    pub primary_score: Option<f64>,
    pub status: String,
    pub diff_text: String,
}

fn new_id(prefix: &str) -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!(
        "{prefix}-{millis}-{}",
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    )
}

fn parse_model(value: &str) -> Result<(String, String), String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("Choose a model for evolution.".into());
    }
    match value.split_once('/') {
        Some((provider, model)) if !provider.is_empty() && !model.is_empty() => {
            Ok((provider.to_string(), model.to_string()))
        }
        Some(_) => Err("Model must use provider/model format.".into()),
        None => Ok(("ollama".into(), value.into())),
    }
}

#[tauri::command]
pub async fn start_evolve_run(
    db: State<'_, DbState>,
    workspace: String,
    target_file: String,
    eval_command: String,
    primary_metric: String,
    fast_model: String,
    strong_model: Option<String>,
    max_iterations: usize,
) -> Result<String, String> {
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    let target = resolved.resolve_readable(&target_file)?;
    let source = fs::read_to_string(&target)
        .map_err(|error| format!("Could not read target file: {error}"))?;
    if extract_evolve_blocks(&source).is_empty() {
        return Err("The target file must contain an EVOLVE-BLOCK-START/END region.".into());
    }
    if eval_command.trim().is_empty() {
        return Err("Enter an evaluation command.".into());
    }
    if primary_metric.trim().is_empty() {
        return Err("Enter the primary metric name.".into());
    }
    parse_model(&fast_model)?;
    if let Some(model) = strong_model
        .as_deref()
        .filter(|model| !model.trim().is_empty())
    {
        parse_model(model)?;
    }
    if !(1..=500).contains(&max_iterations) {
        return Err("Max iterations must be between 1 and 500.".into());
    }

    let id = new_id("evolve");
    let target_files =
        serde_json::to_string(&vec![target_file.trim()]).map_err(|error| error.to_string())?;
    let eval_stages = serde_json::to_string(&vec![json!({"command": eval_command.trim()})])
        .map_err(|error| error.to_string())?;
    sqlx::query(
        "INSERT INTO evolve_runs \
         (id, workspace_id, title, target_files_json, eval_stages_json, primary_metric, \
          fast_model, strong_model, max_iterations, status) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'running')",
    )
    .bind(&id)
    .bind(resolved.root().to_string_lossy().as_ref())
    .bind(format!("Evolve {}", target_file.trim()))
    .bind(target_files)
    .bind(eval_stages)
    .bind(primary_metric.trim())
    .bind(fast_model.trim())
    .bind(strong_model.filter(|model| !model.trim().is_empty()))
    .bind(max_iterations as i64)
    .execute(&db.pool)
    .await
    .map_err(|error| format!("Could not create evolution run: {error}"))?;
    Ok(id)
}

#[tauri::command]
pub async fn list_evolve_candidates(
    db: State<'_, DbState>,
    run_id: String,
) -> Result<Vec<EvolveCandidate>, String> {
    let rows = sqlx::query(
        "SELECT id, generation, island_id, model_used, primary_score, status, diff_text \
         FROM evolve_candidates WHERE run_id = ? ORDER BY generation DESC",
    )
    .bind(run_id.trim())
    .fetch_all(&db.pool)
    .await
    .map_err(|error| format!("Could not load evolution candidates: {error}"))?;
    Ok(rows
        .iter()
        .map(|row| EvolveCandidate {
            id: row.get("id"),
            generation: row.get::<i64, _>("generation") as usize,
            island_id: row.get::<i64, _>("island_id") as usize,
            model_used: row.get("model_used"),
            primary_score: row.get("primary_score"),
            status: row.get("status"),
            diff_text: row.get("diff_text"),
        })
        .collect())
}

#[tauri::command]
pub async fn run_evolve_iteration(
    state: State<'_, AgentState>,
    db: State<'_, DbState>,
    workspace: String,
    run_id: String,
) -> Result<EvolveCandidate, String> {
    let pool: SqlitePool = db.pool.clone();
    let row = sqlx::query(
        "SELECT workspace_id, target_files_json, eval_stages_json, primary_metric, fast_model, \
         strong_model, max_iterations, status FROM evolve_runs WHERE id = ?",
    )
    .bind(run_id.trim())
    .fetch_optional(&pool)
    .await
    .map_err(|error| format!("Could not load evolution run: {error}"))?
    .ok_or_else(|| "Evolution run was not found.".to_string())?;
    if row.get::<String, _>("status") != "running" {
        return Err("Evolution run is not running.".into());
    }

    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    if resolved.root().to_string_lossy() != row.get::<String, _>("workspace_id") {
        return Err("Evolution run belongs to a different workspace.".into());
    }
    let targets: Vec<String> = serde_json::from_str(&row.get::<String, _>("target_files_json"))
        .map_err(|error| format!("Invalid target file configuration: {error}"))?;
    let target_file = targets
        .first()
        .ok_or_else(|| "Evolution run has no target file.".to_string())?;
    let target_path = resolved.resolve_readable(target_file)?;
    let eval_stages: Vec<Value> =
        serde_json::from_str(&row.get::<String, _>("eval_stages_json"))
            .map_err(|error| format!("Invalid evaluation configuration: {error}"))?;
    let eval_command = eval_stages
        .first()
        .and_then(|stage| stage.get("command"))
        .and_then(Value::as_str)
        .ok_or_else(|| "Evolution run has no evaluation command.".to_string())?
        .to_string();
    let metric = row.get::<String, _>("primary_metric");
    let fast_model = row.get::<String, _>("fast_model");
    let strong_model: Option<String> = row.get("strong_model");
    let max_iterations = row.get::<i64, _>("max_iterations") as usize;

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM evolve_candidates WHERE run_id = ?")
        .bind(run_id.trim())
        .fetch_one(&pool)
        .await
        .map_err(|error| error.to_string())?;
    let generation = count as usize + 1;
    if generation > max_iterations {
        sqlx::query("UPDATE evolve_runs SET status = 'completed', updated_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(run_id.trim()).execute(&pool).await.map_err(|error| error.to_string())?;
        return Err("Evolution run reached its iteration limit.".into());
    }

    let candidates = sqlx::query(
        "SELECT id, island_id, primary_score, generation FROM evolve_candidates \
         WHERE run_id = ? AND primary_score IS NOT NULL",
    )
    .bind(run_id.trim())
    .fetch_all(&pool)
    .await
    .map_err(|error| error.to_string())?;
    let summaries: Vec<CandidateSummary> = candidates
        .iter()
        .map(|candidate| CandidateSummary {
            id: candidate.get("id"),
            island_id: candidate.get::<i64, _>("island_id") as usize,
            primary_score: candidate.get("primary_score"),
            generation: candidate.get::<i64, _>("generation") as usize,
        })
        .collect();
    let sampled = sample_parent_and_inspirations(&summaries, generation % 3, 2);
    let parent_id = sampled.map(|(parent, _)| parent.id.clone());
    let mut source = fs::read_to_string(&target_path)
        .map_err(|error| format!("Could not read target file: {error}"))?;
    if let Some(parent_id) = parent_id {
        if let Some(snapshot) = sqlx::query_scalar::<_, String>(
            "SELECT code_snapshot FROM evolve_candidates WHERE id = ?",
        )
        .bind(parent_id)
        .fetch_optional(&pool)
        .await
        .map_err(|error| error.to_string())?
        {
            source = snapshot;
        }
    }

    if source.len() > 200_000 {
        return Err("Target file is too large for an evolution prompt (maximum 200 KB).".into());
    }
    if extract_evolve_blocks(&source).is_empty() {
        return Err("Candidate source no longer contains an EVOLVE-BLOCK region.".into());
    }
    let selected_model = if generation % 7 == 0 {
        strong_model.as_deref().unwrap_or(&fast_model)
    } else {
        &fast_model
    };
    let (provider_id, model_name) = parse_model(selected_model)?;
    super::commands::refresh_external_provider(&pool, &state).await;
    let provider = state.provider_for_id(&provider_id);
    let prompt = format!(
        "Improve the code inside the EVOLVE-BLOCK region to maximize the numeric metric \
         `{metric}`. Preserve all code outside the marked region. Return only one or more \
         SEARCH/REPLACE blocks in this exact format, with no prose:\n\
         <<<<<<< SEARCH\nexact existing text\n=======\nreplacement text\n>>>>>>> REPLACE\n\n\
         Current candidate source:\n```text\n{source}\n```",
        metric = metric,
    );
    let request = ChatRequest {
        model: model_name,
        messages: vec![
            json!({"role": "system", "content": "You generate precise, minimal code edits as SEARCH/REPLACE blocks."}),
            json!({"role": "user", "content": prompt}),
        ],
        temperature: 0.7,
        max_output_tokens: Some(8192),
        ..ChatRequest::default()
    };
    let mut diff_text = String::new();
    let mut sink = CallbackSink(|chunk| {
        if let StreamChunk::Content(text) = chunk {
            diff_text.push_str(&text);
        }
    });
    provider
        .chat_stream(request, &mut sink)
        .await
        .map_err(|error| format!("Candidate generation failed: {error}"))?;
    let id = new_id("candidate");
    let model_used = selected_model.to_string();
    let (code_snapshot, status, scores, stdout, stderr) =
        match apply_search_replace_blocks(&source, &diff_text) {
            Err(error) => (source, "diff_error".to_string(), None, String::new(), error),
            Ok(candidate_source) => {
                let snapshot = create_snapshot(resolved.root())?;
                let candidate_target = snapshot.path().join(target_file);
                if let Some(parent) = candidate_target.parent() {
                    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                fs::write(&candidate_target, &candidate_source)
                    .map_err(|error| format!("Could not write candidate snapshot: {error}"))?;
                let result = run_evaluator(&eval_command, snapshot.path()).await;
                match result {
                    Ok((stdout, stderr)) => match parse_eval_metrics(&stdout) {
                        Ok(scores) => (
                            candidate_source,
                            "ok".to_string(),
                            Some(scores),
                            stdout,
                            stderr,
                        ),
                        Err(error) => (
                            candidate_source,
                            "eval_failed".to_string(),
                            None,
                            stdout,
                            format!("{stderr}\n{error}"),
                        ),
                    },
                    Err(error) => (
                        candidate_source,
                        "eval_failed".to_string(),
                        None,
                        String::new(),
                        error,
                    ),
                }
            }
        };
    let primary_score = scores
        .as_ref()
        .and_then(|scores| scores.get(&metric).copied());
    let scores_json = scores
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|error| error.to_string())?;
    let island_id = generation % 3;
    let current_status: String = sqlx::query_scalar("SELECT status FROM evolve_runs WHERE id = ?")
        .bind(run_id.trim())
        .fetch_one(&pool)
        .await
        .map_err(|error| error.to_string())?;
    if current_status != "running" {
        return Err("Evolution run was stopped before the candidate could be saved.".into());
    }
    sqlx::query(
        "INSERT INTO evolve_candidates \
         (id, run_id, parent_id, island_id, generation, model_used, diff_text, code_snapshot, \
          scores_json, primary_score, eval_stdout, eval_stderr, status) \
         VALUES (?, ?, NULL, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(run_id.trim())
    .bind(island_id as i64)
    .bind(generation as i64)
    .bind(&model_used)
    .bind(&diff_text)
    .bind(&code_snapshot)
    .bind(scores_json)
    .bind(primary_score)
    .bind(stdout)
    .bind(stderr)
    .bind(&status)
    .execute(&pool)
    .await
    .map_err(|error| format!("Could not save evolution candidate: {error}"))?;
    if generation == max_iterations {
        sqlx::query("UPDATE evolve_runs SET status = 'completed', updated_at = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(run_id.trim()).execute(&pool).await.map_err(|error| error.to_string())?;
    }
    Ok(EvolveCandidate {
        id,
        generation,
        island_id,
        model_used,
        primary_score,
        status,
        diff_text,
    })
}

#[tauri::command]
pub async fn stop_evolve_run(db: State<'_, DbState>, run_id: String) -> Result<(), String> {
    sqlx::query(
        "UPDATE evolve_runs SET status = 'stopped', updated_at = CURRENT_TIMESTAMP \
         WHERE id = ? AND status = 'running'",
    )
    .bind(run_id.trim())
    .execute(&db.pool)
    .await
    .map_err(|error| format!("Could not stop evolution run: {error}"))?;
    Ok(())
}

#[tauri::command]
pub async fn promote_evolve_candidate(
    db: State<'_, DbState>,
    workspace: String,
    run_id: String,
    candidate_id: String,
) -> Result<(), String> {
    let root = Workspace::new(&PathBuf::from(workspace.trim()))?;
    let target: String = sqlx::query_scalar(
        "SELECT target_files_json FROM evolve_runs WHERE id = ? AND workspace_id = ?",
    )
    .bind(run_id.trim())
    .bind(root.root().to_string_lossy().as_ref())
    .fetch_optional(&db.pool)
    .await
    .map_err(|error| error.to_string())?
    .ok_or_else(|| "Evolution run was not found in this workspace.".to_string())?;
    let target: Vec<String> = serde_json::from_str(&target).map_err(|error| error.to_string())?;
    let target = target
        .first()
        .ok_or_else(|| "Evolution run has no target file.".to_string())?;
    let candidate =
        sqlx::query("SELECT code_snapshot FROM evolve_candidates WHERE id = ? AND run_id = ?")
            .bind(candidate_id.trim())
            .bind(run_id.trim())
            .fetch_optional(&db.pool)
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Candidate was not found.".to_string())?;
    let path = root.resolve_writable(target)?;
    fs::write(path, candidate.get::<String, _>("code_snapshot"))
        .map_err(|error| format!("Could not promote candidate: {error}"))
}

fn create_snapshot(workspace: &Path) -> Result<tempfile::TempDir, String> {
    let snapshot =
        tempfile::tempdir().map_err(|error| format!("Could not create snapshot: {error}"))?;
    let mut budget = SnapshotBudget {
        bytes: 0,
        entries: 0,
    };
    copy_snapshot_entry(workspace, snapshot.path(), &mut budget)?;
    Ok(snapshot)
}

struct SnapshotBudget {
    bytes: u64,
    entries: usize,
}

fn copy_snapshot_entry(
    source: &Path,
    destination: &Path,
    budget: &mut SnapshotBudget,
) -> Result<(), String> {
    const SKIP: &[&str] = &[
        ".git",
        "node_modules",
        "target",
        "dist",
        "build",
        ".venv",
        "venv",
        "__pycache__",
        ".cache",
        "coverage",
    ];
    let entries = fs::read_dir(source)
        .map_err(|error| format!("Could not read workspace for snapshot: {error}"))?;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        let name = entry.file_name();
        if kind.is_symlink() {
            return Err(format!(
                "Workspace snapshot cannot include symbolic links: {}",
                entry.path().display()
            ));
        }
        if kind.is_dir() {
            if SKIP.contains(&name.to_string_lossy().as_ref()) {
                continue;
            }
            let target = destination.join(&name);
            fs::create_dir(&target).map_err(|error| error.to_string())?;
            copy_snapshot_entry(&entry.path(), &target, budget)?;
        } else if kind.is_file() {
            budget.entries += 1;
            budget.bytes = budget
                .bytes
                .saturating_add(entry.metadata().map_err(|error| error.to_string())?.len());
            if budget.entries > MAX_SNAPSHOT_ENTRIES || budget.bytes > MAX_SNAPSHOT_BYTES {
                return Err("Workspace snapshot exceeds the 2 GB / 100,000-file limit.".into());
            }
            fs::copy(entry.path(), destination.join(name)).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

async fn run_evaluator(command: &str, cwd: &Path) -> Result<(String, String), String> {
    #[cfg(windows)]
    let mut child = tokio::process::Command::new("cmd");
    #[cfg(not(windows))]
    let mut child = tokio::process::Command::new("sh");
    #[cfg(windows)]
    child.args(["/C", command]);
    #[cfg(not(windows))]
    child.args(["-lc", command]);
    crate::tokio_command_no_window(&mut child);
    let output = tokio::time::timeout(
        EVAL_TIMEOUT,
        child.current_dir(cwd).kill_on_drop(true).output(),
    )
    .await
    .map_err(|_| "Evaluation command timed out after 120 seconds.".to_string())?
    .map_err(|error| format!("Could not launch evaluation command: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if !output.status.success() {
        return Err(format!(
            "Evaluation command exited with {}.\n{stderr}",
            output.status
        ));
    }
    Ok((stdout, stderr))
}
