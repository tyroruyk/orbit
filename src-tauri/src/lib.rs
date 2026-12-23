//! ORBIT — A local-first, offline-capable Agent Harness & Private Workspace.

pub mod agent;
pub mod chat_rag;
pub mod code_graph;
pub mod colibri;
pub mod db;
pub mod docgen;
pub mod extraction;
pub mod git;
pub mod math_render;
pub mod providers;
pub mod search;
mod window_state;

/// Hide console window popups when spawning subprocesses on Windows (`CREATE_NO_WINDOW`).
pub(crate) fn command_no_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Hide console window popups when spawning async subprocesses on Windows (`CREATE_NO_WINDOW`).
pub(crate) fn tokio_command_no_window(
    cmd: &mut tokio::process::Command,
) -> &mut tokio::process::Command {
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use tauri::{Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_opener::OpenerExt;

use db::{DbState, HarnessStorageStats, TodoItem, WorkspaceEntry};

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct SystemMemoryInfo {
    /// `"unified"` (Apple Silicon), `"vram"` (discrete GPU), or `"ram"`.
    kind: String,
    label: String,
    total_mb: u64,
    available_mb: u64,
    used_mb: u64,
    used_percent: u8,
}

#[cfg(target_os = "macos")]
fn read_system_memory() -> Option<SystemMemoryInfo> {
    use std::process::Command;

    let memsize_out = Command::new("sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()?;
    let total_bytes: u64 = String::from_utf8_lossy(&memsize_out.stdout)
        .trim()
        .parse()
        .ok()?;
    let total_mb = total_bytes / (1024 * 1024);

    let vm_out = Command::new("vm_stat").output().ok()?;
    let vm_text = String::from_utf8_lossy(&vm_out.stdout);
    let mut page_size: u64 = 16384;
    let mut free_pages: u64 = 0;
    let mut inactive_pages: u64 = 0;
    let mut speculative_pages: u64 = 0;

    for line in vm_text.lines() {
        if let Some(rest) = line.split("page size of ").nth(1) {
            if let Some(num) = rest.split_whitespace().next() {
                if let Ok(ps) = num.parse::<u64>() {
                    page_size = ps;
                }
            }
        } else if let Some((k, v)) = line.split_once(':') {
            let pages = v.trim().trim_end_matches('.').parse::<u64>().unwrap_or(0);
            match k.trim() {
                "Pages free" => free_pages = pages,
                "Pages inactive" => inactive_pages = pages,
                "Pages speculative" => speculative_pages = pages,
                _ => {}
            }
        }
    }

    let available_mb =
        (free_pages + inactive_pages + speculative_pages).saturating_mul(page_size) / (1024 * 1024);
    let used_mb = total_mb.saturating_sub(available_mb);
    let used_percent = if total_mb == 0 {
        0
    } else {
        ((used_mb.saturating_mul(100)) / total_mb).min(100) as u8
    };

    let arch_out = Command::new("uname").arg("-m").output().ok();
    let is_arm64 = arch_out
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "arm64")
        .unwrap_or(false);

    Some(SystemMemoryInfo {
        kind: if is_arm64 { "unified" } else { "ram" }.to_string(),
        label: if is_arm64 { "Unified" } else { "RAM" }.to_string(),
        total_mb,
        available_mb,
        used_mb,
        used_percent,
    })
}

#[cfg(not(target_os = "macos"))]
fn read_system_memory() -> Option<SystemMemoryInfo> {
    use std::process::Command;

    // Prefer discrete GPU VRAM via nvidia-smi when available
    let mut cmd = Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=memory.total,memory.free,memory.used",
        "--format=csv,noheader,nounits",
    ]);
    crate::command_no_window(&mut cmd);
    if let Ok(out) = cmd.output() {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(first_line) = text.lines().next() {
                let parts: Vec<u64> = first_line
                    .split(',')
                    .filter_map(|p| p.trim().parse::<u64>().ok())
                    .collect();
                if parts.len() == 3 && parts[0] > 0 {
                    let (total_mb, available_mb, used_mb) = (parts[0], parts[1], parts[2]);
                    let used_percent = ((used_mb.saturating_mul(100)) / total_mb).min(100) as u8;
                    return Some(SystemMemoryInfo {
                        kind: "vram".to_string(),
                        label: "VRAM".to_string(),
                        total_mb,
                        available_mb,
                        used_mb,
                        used_percent,
                    });
                }
            }
        }
    }

    // Fallback to Linux /proc/meminfo
    #[cfg(target_os = "linux")]
    if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
        let mut total_kb: u64 = 0;
        let mut avail_kb: u64 = 0;
        for line in meminfo.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                total_kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
            } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                avail_kb = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
            }
        }
        if total_kb > 0 {
            let total_mb = total_kb / 1024;
            let available_mb = avail_kb / 1024;
            let used_mb = total_mb.saturating_sub(available_mb);
            let used_percent = ((used_mb.saturating_mul(100)) / total_mb).min(100) as u8;
            return Some(SystemMemoryInfo {
                kind: "ram".to_string(),
                label: "RAM".to_string(),
                total_mb,
                available_mb,
                used_mb,
                used_percent,
            });
        }
    }

    None
}

#[tauri::command]
async fn get_system_memory() -> Result<Option<SystemMemoryInfo>, String> {
    tokio::task::spawn_blocking(read_system_memory)
        .await
        .map_err(|e| format!("Failed to read system memory: {e}"))
}

#[tauri::command]
async fn open_new_window(app: tauri::AppHandle) -> Result<String, String> {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let label = format!("orbit-{ts}");
    tauri::WebviewWindowBuilder::new(&app, &label, tauri::WebviewUrl::App("index.html".into()))
        .title("orbit")
        .inner_size(1200.0, 800.0)
        .build()
        .map_err(|e| format!("Failed to open new window: {e}"))?;
    Ok(label)
}

#[tauri::command]
async fn list_todos(db: State<'_, DbState>, session_id: String) -> Result<Vec<TodoItem>, String> {
    db::list_todos(&db.pool, &session_id).await
}

#[tauri::command]
async fn create_todo(
    app: tauri::AppHandle,
    db: State<'_, DbState>,
    session_id: String,
    workspace: String,
    title: String,
    description: Option<String>,
    priority: Option<i64>,
) -> Result<TodoItem, String> {
    let item = db::create_todo(
        &db.pool,
        &session_id,
        &workspace,
        &title,
        description.as_deref(),
        priority,
    )
    .await?;
    let _ = app.emit("todos:updated", &session_id);
    Ok(item)
}

#[tauri::command]
async fn update_todo(
    app: tauri::AppHandle,
    db: State<'_, DbState>,
    id: String,
    title: Option<String>,
    description: Option<String>,
    status: Option<String>,
    priority: Option<i64>,
) -> Result<TodoItem, String> {
    let item = db::update_todo(
        &db.pool,
        &id,
        title.as_deref(),
        description.as_deref(),
        status.as_deref(),
        priority,
    )
    .await?;
    let _ = app.emit("todos:updated", &item.session_id);
    Ok(item)
}

#[tauri::command]
async fn delete_todo(
    app: tauri::AppHandle,
    db: State<'_, DbState>,
    session_id: String,
    id: String,
) -> Result<(), String> {
    db::delete_todo(&db.pool, &id).await?;
    let _ = app.emit("todos:updated", &session_id);
    Ok(())
}

#[tauri::command]
async fn clear_completed_todos(
    app: tauri::AppHandle,
    db: State<'_, DbState>,
    session_id: String,
) -> Result<u64, String> {
    let count = db::clear_completed_todos(&db.pool, &session_id).await?;
    let _ = app.emit("todos:updated", &session_id);
    Ok(count)
}

#[tauri::command]
async fn git_status(workspace: String) -> Result<git::GitStatus, String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::status(&ws))
        .await
        .map_err(|e| format!("git status task failed: {e}"))?
}

#[tauri::command]
async fn git_diff(workspace: String, path: String, staged: bool) -> Result<String, String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::diff_file(&ws, &path, staged))
        .await
        .map_err(|e| format!("git diff task failed: {e}"))?
}

#[tauri::command]
async fn git_stage(workspace: String, paths: Vec<String>) -> Result<(), String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::stage_paths(&ws, &paths))
        .await
        .map_err(|e| format!("git stage task failed: {e}"))?
}

#[tauri::command]
async fn git_unstage(workspace: String, paths: Vec<String>) -> Result<(), String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::unstage_paths(&ws, &paths))
        .await
        .map_err(|e| format!("git unstage task failed: {e}"))?
}

#[tauri::command]
async fn git_discard(workspace: String, path: String, untracked: bool) -> Result<(), String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::discard_file(&ws, &path, untracked))
        .await
        .map_err(|e| format!("git discard task failed: {e}"))?
}

#[tauri::command]
async fn git_commit(workspace: String, message: String) -> Result<String, String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::commit(&ws, &message))
        .await
        .map_err(|e| format!("git commit task failed: {e}"))?
}

#[tauri::command]
async fn git_log(
    workspace: String,
    limit: Option<usize>,
) -> Result<Vec<git::GitCommitEntry>, String> {
    let ws = PathBuf::from(workspace);
    let cap = limit.unwrap_or(20);
    tokio::task::spawn_blocking(move || git::log(&ws, cap))
        .await
        .map_err(|e| format!("git log task failed: {e}"))?
}

#[tauri::command]
async fn git_init(workspace: String) -> Result<String, String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::init_repo(&ws))
        .await
        .map_err(|e| format!("git init task failed: {e}"))?
}

#[tauri::command]
async fn git_pull(workspace: String) -> Result<String, String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::pull(&ws))
        .await
        .map_err(|e| format!("git pull task failed: {e}"))?
}

#[tauri::command]
async fn git_push(workspace: String) -> Result<String, String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::push(&ws))
        .await
        .map_err(|e| format!("git push task failed: {e}"))?
}

#[tauri::command]
async fn git_branches(workspace: String) -> Result<Vec<String>, String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::list_branches(&ws))
        .await
        .map_err(|e| format!("git branches task failed: {e}"))?
}

#[tauri::command]
async fn git_checkout(workspace: String, branch: String, create: bool) -> Result<String, String> {
    let ws = PathBuf::from(workspace);
    tokio::task::spawn_blocking(move || git::checkout_branch(&ws, &branch, create))
        .await
        .map_err(|e| format!("git checkout task failed: {e}"))?
}

const OLLAMA_TAGS_URL: &str = "http://127.0.0.1:11434/api/tags";
const OLLAMA_RUNNING_URL: &str = "http://127.0.0.1:11434/api/ps";
const OLLAMA_GENERATE_URL: &str = "http://127.0.0.1:11434/api/generate";

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    #[serde(default)]
    models: Vec<OllamaTagModel>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagModel {
    name: String,
}

/// List locally available Ollama models (returns an error if Ollama is offline).
#[tauri::command]
async fn list_ollama_models() -> Result<Vec<String>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .build()
        .map_err(|error| error.to_string())?;

    let response = client
        .get(OLLAMA_TAGS_URL)
        .send()
        .await
        .map_err(|_| "Ollama is not running on http://127.0.0.1:11434.".to_string())?;

    if !response.status().is_success() {
        return Err(format!("Ollama returned HTTP {}", response.status()));
    }

    let parsed: OllamaTagsResponse = response
        .json()
        .await
        .map_err(|error| format!("Could not parse Ollama model list: {error}"))?;

    let mut names: Vec<String> = parsed
        .models
        .into_iter()
        .map(|m| m.name)
        .filter(|name| {
            let lower = name.to_lowercase();
            !lower.contains("embed") && !lower.contains("bge-") && !lower.contains("minilm")
        })
        .collect();
    names.sort();
    Ok(names)
}

#[derive(Debug, Deserialize)]
struct OllamaRunningModelsResponse {
    #[serde(default)]
    models: Vec<OllamaRunningModel>,
}

#[derive(Debug, Deserialize)]
struct OllamaRunningModel {
    name: String,
}

/// List models currently resident in Ollama memory.
#[tauri::command]
async fn list_running_ollama_models() -> Result<Vec<String>, String> {
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|error| error.to_string())?
        .get(OLLAMA_RUNNING_URL)
        .send()
        .await
        .map_err(|error| format!("Could not list running Ollama models: {error}"))?;

    if !response.status().is_success() {
        return Err(format!("Ollama returned HTTP {}", response.status()));
    }

    let parsed: OllamaRunningModelsResponse = response
        .json()
        .await
        .map_err(|error| format!("Could not parse Ollama running model list: {error}"))?;

    Ok(parsed.models.into_iter().map(|model| model.name).collect())
}

/// Load an installed Ollama model into memory, or unload it when `loaded` is false.
#[tauri::command]
async fn set_ollama_model_loaded(model: String, loaded: bool) -> Result<(), String> {
    let model = model.trim();
    if model.is_empty() {
        return Err("Model name cannot be empty.".to_string());
    }

    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|error| error.to_string())?
        .post(OLLAMA_GENERATE_URL)
        .json(&serde_json::json!({
            "model": model,
            "prompt": "",
            "stream": false,
            "keep_alive": if loaded { -1 } else { 0 }
        }))
        .send()
        .await
        .map_err(|error| format!("Could not change Ollama model state: {error}"))?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.map_err(|error| {
            format!("Ollama returned HTTP {status}; could not read error: {error}")
        })?;
        return Err(if body.trim().is_empty() {
            format!("Ollama returned HTTP {status}")
        } else {
            format!("Ollama returned HTTP {status}: {}", body.trim())
        });
    }

    Ok(())
}

/// List registered workspaces with the Default Workspace pinned first.
#[tauri::command]
async fn list_workspaces(db: State<'_, DbState>) -> Result<Vec<WorkspaceEntry>, String> {
    db::list_workspaces(&db.pool, &db.default_workspace).await
}

/// Return the canonical path of ORBIT's pinned Default Workspace.
#[tauri::command]
async fn get_default_workspace(db: State<'_, DbState>) -> Result<String, String> {
    Ok(db.default_workspace.to_string_lossy().to_string())
}

/// Bring the main window to the front and give it keyboard focus.
///
/// The native folder picker is presented as a sheet attached to this window.
/// macOS defers a sheet whose parent is not key, so the panel would appear
/// late — or not at all — if the app was in the background when it was
/// requested.
#[tauri::command]
async fn focus_main_window(app: tauri::AppHandle) -> Result<(), String> {
    let Some(window) = app.get_webview_window("main") else {
        return Ok(());
    };
    if window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
    }
    let _ = window.show();
    let _ = window.set_focus();
    Ok(())
}

/// Add (or touch) a local folder as a workspace.
#[tauri::command]
async fn add_workspace(db: State<'_, DbState>, path: String) -> Result<WorkspaceEntry, String> {
    db::add_workspace(&db.pool, &path).await
}

/// Touch a workspace's `last_opened_at` timestamp when selected from Recents.
#[tauri::command]
async fn touch_workspace(db: State<'_, DbState>, path: String) -> Result<(), String> {
    db::touch_workspace(&db.pool, &path).await
}

/// Remove a workspace from the recents list (never touches files on disk).
#[tauri::command]
async fn remove_workspace(db: State<'_, DbState>, path: String) -> Result<(), String> {
    db::remove_workspace(&db.pool, &path, &db.default_workspace).await
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AttachedFilePayload {
    kind: String,
    name: String,
    mime_type: String,
    size_bytes: u64,
    data_url: Option<String>,
    text_content: Option<String>,
    truncated: bool,
}

pub(crate) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Read an arbitrary local file selected by the user for attachment to a session.
/// Images are returned as base64 data URLs; documents/code/text use ORBIT's
/// built-in extractor (PDF, DOCX, PPTX, XLSX, RTF, Markdown, source code, etc.).
#[tauri::command]
async fn read_attached_file(path: String) -> Result<AttachedFilePayload, String> {
    tauri::async_runtime::spawn_blocking(move || {
        const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
        const MAX_ATTACHED_TEXT_BYTES: usize = 120_000;

        let file_path = PathBuf::from(path.trim());
        let meta = std::fs::metadata(&file_path)
            .map_err(|error| format!("Could not read file metadata: {error}"))?;
        if !meta.is_file() {
            return Err("Selected path is not a file.".to_string());
        }
        let size_bytes = meta.len();
        let name = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        let ext = file_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let image_mime = match ext.as_str() {
            "png" => Some("image/png"),
            "jpg" | "jpeg" => Some("image/jpeg"),
            "webp" => Some("image/webp"),
            "gif" => Some("image/gif"),
            _ => None,
        };

        if let Some(mime) = image_mime {
            if size_bytes > MAX_IMAGE_BYTES {
                return Err(format!("{name} exceeds the 8 MiB image attachment limit."));
            }
            let bytes = std::fs::read(&file_path)
                .map_err(|error| format!("Could not read image {name}: {error}"))?;
            let data_url = format!("data:{mime};base64,{}", encode_base64(&bytes));
            return Ok(AttachedFilePayload {
                kind: "image".to_string(),
                name,
                mime_type: mime.to_string(),
                size_bytes,
                data_url: Some(data_url),
                text_content: None,
                truncated: false,
            });
        }

        let extracted = extraction::extract_file(&file_path, &ext, size_bytes)?
            .ok_or_else(|| format!("Unsupported or binary file type: {name}"))?;
        let (text, cap_truncated) =
            extraction::truncate_to_utf8_boundary(extracted.text, MAX_ATTACHED_TEXT_BYTES);

        Ok(AttachedFilePayload {
            kind: "file".to_string(),
            name,
            mime_type: "text/plain".to_string(),
            size_bytes,
            data_url: None,
            text_content: Some(text),
            truncated: extracted.truncated || cap_truncated,
        })
    })
    .await
    .map_err(|error| format!("Attachment reader failed: {error}"))?
}

/// Open a file inside a workspace using the OS default handler.
#[tauri::command]
async fn open_workspace_file(
    app: tauri::AppHandle,
    workspace: String,
    relative_path: String,
) -> Result<(), String> {
    let resolved = agent::workspace::Workspace::new(&PathBuf::from(workspace.trim()))?;
    let target = resolved.resolve(&relative_path)?;
    app.opener()
        .open_path(target.to_string_lossy().to_string(), None::<&str>)
        .map_err(|error| format!("Could not open file: {error}"))
}

/// Inspect local SQLite storage stats.
#[tauri::command]
async fn get_storage_stats(db: State<'_, DbState>) -> Result<HarnessStorageStats, String> {
    db::get_storage_stats(&db.pool, &db.db_path).await
}

/// Checkpoint WAL and vacuum SQLite to reclaim disk space.
#[tauri::command]
async fn compact_storage(db: State<'_, DbState>) -> Result<HarnessStorageStats, String> {
    db::compact_storage(&db.pool, &db.db_path).await
}

/// Clear cached Tree-Sitter code graph tables and compact the database.
#[tauri::command]
async fn clear_code_graph_cache(db: State<'_, DbState>) -> Result<HarnessStorageStats, String> {
    db::clear_code_graph_cache(&db.pool).await?;
    db::compact_storage(&db.pool, &db.db_path).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .manage(agent::AgentState::default())
        .manage(colibri::ColibriState::new())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let db_init_started = std::time::Instant::now();
            let db_state = tauri::async_runtime::block_on(db::init_for_app(app.handle()))
                .map_err(|error| std::io::Error::other(error))?;
            eprintln!(
                "[orbit] db::init_for_app completed in {}ms",
                db_init_started.elapsed().as_millis()
            );
            let startup_pool = db_state.pool.clone();
            app.manage(db_state);

            // Auto-start managed Colibri server in the background if configured.
            let app_for_colibri = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Ok(cfg) = colibri::load_settings(&startup_pool).await
                    && cfg.auto_start
                    && !cfg.active_model_path.trim().is_empty()
                    && let (Some(colibri_state), Some(agent_state)) = (
                        app_for_colibri.try_state::<colibri::ColibriState>(),
                        app_for_colibri.try_state::<agent::AgentState>(),
                    )
                {
                    let _ =
                        colibri::start_managed_server(&startup_pool, &colibri_state, &agent_state)
                            .await;
                }
            });

            let store = window_state::WindowStateStore::new(app.handle());
            if let Some(window) = app.get_webview_window("main") {
                store.restore(&window);
                let _ = window.show();
            }
            app.manage(store);

            // Native application menu bar with File -> New Window / Open Folder
            let new_window_item = tauri::menu::MenuItem::with_id(
                app,
                "file:new-window",
                "New Window",
                true,
                Some("CmdOrCtrl+N"),
            )?;
            let open_folder_item = tauri::menu::MenuItem::with_id(
                app,
                "file:open-folder",
                "Open Folder...",
                true,
                Some("CmdOrCtrl+O"),
            )?;
            let file_menu = tauri::menu::Submenu::with_items(
                app,
                "File",
                true,
                &[
                    &new_window_item,
                    &open_folder_item,
                    &tauri::menu::PredefinedMenuItem::separator(app)?,
                    &tauri::menu::PredefinedMenuItem::close_window(app, None)?,
                ],
            )?;
            let edit_menu = tauri::menu::Submenu::with_items(
                app,
                "Edit",
                true,
                &[
                    &tauri::menu::PredefinedMenuItem::undo(app, None)?,
                    &tauri::menu::PredefinedMenuItem::redo(app, None)?,
                    &tauri::menu::PredefinedMenuItem::separator(app)?,
                    &tauri::menu::PredefinedMenuItem::cut(app, None)?,
                    &tauri::menu::PredefinedMenuItem::copy(app, None)?,
                    &tauri::menu::PredefinedMenuItem::paste(app, None)?,
                    &tauri::menu::PredefinedMenuItem::select_all(app, None)?,
                ],
            )?;
            #[cfg(target_os = "macos")]
            let menu = {
                let app_menu = tauri::menu::Submenu::with_items(
                    app,
                    "orbit",
                    true,
                    &[
                        &tauri::menu::PredefinedMenuItem::about(app, None, None)?,
                        &tauri::menu::PredefinedMenuItem::separator(app)?,
                        &tauri::menu::PredefinedMenuItem::hide(app, None)?,
                        &tauri::menu::PredefinedMenuItem::hide_others(app, None)?,
                        &tauri::menu::PredefinedMenuItem::show_all(app, None)?,
                        &tauri::menu::PredefinedMenuItem::separator(app)?,
                        &tauri::menu::PredefinedMenuItem::quit(app, None)?,
                    ],
                )?;
                tauri::menu::Menu::with_items(app, &[&app_menu, &file_menu, &edit_menu])?
            };
            #[cfg(not(target_os = "macos"))]
            let menu = tauri::menu::Menu::with_items(app, &[&file_menu, &edit_menu])?;
            app.set_menu(menu)?;

            app.on_menu_event(|app_handle, event| match event.id().as_ref() {
                "file:new-window" => {
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis();
                    let label = format!("orbit-{ts}");
                    let _ = tauri::WebviewWindowBuilder::new(
                        app_handle,
                        &label,
                        tauri::WebviewUrl::App("index.html".into()),
                    )
                    .title("orbit")
                    .inner_size(1200.0, 800.0)
                    .build();
                }
                "file:open-folder" => {
                    let _ = app_handle.emit("menu:open-folder", ());
                }
                _ => {}
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            let app = window.app_handle();
            if matches!(event, WindowEvent::CloseRequested { .. })
                && app.webview_windows().len() <= 1
                && let Some(colibri_state) = app.try_state::<colibri::ColibriState>()
            {
                colibri_state.shutdown_blocking();
            }
            if window.label() != "main" {
                return;
            }
            let Some(store) = app.try_state::<window_state::WindowStateStore>() else {
                return;
            };
            match event {
                WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
                    if let Some(webview) = app.get_webview_window("main") {
                        store.capture_from_window(&webview);
                        store.schedule_debounced_save(app);
                    }
                }
                WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed => {
                    if let Some(webview) = app.get_webview_window("main") {
                        store.capture_from_window(&webview);
                    }
                    store.flush_to_disk();
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_ollama_models,
            list_running_ollama_models,
            set_ollama_model_loaded,
            list_workspaces,
            get_default_workspace,
            add_workspace,
            focus_main_window,
            touch_workspace,
            remove_workspace,
            open_workspace_file,
            read_attached_file,
            get_storage_stats,
            compact_storage,
            clear_code_graph_cache,
            get_system_memory,
            open_new_window,
            list_todos,
            create_todo,
            update_todo,
            delete_todo,
            clear_completed_todos,
            git_status,
            git_diff,
            git_stage,
            git_unstage,
            git_discard,
            git_commit,
            git_log,
            git_init,
            git_pull,
            git_push,
            git_branches,
            git_checkout,
            agent::commands::build_agent_graph,
            agent::commands::agent_chat,
            agent::commands::resolve_agent_approval,
            agent::commands::resolve_agent_command_approval,
            agent::commands::cancel_agent_chat,
            agent::commands::list_agent_sessions,
            agent::commands::get_agent_session,
            agent::commands::create_agent_session,
            agent::commands::fork_agent_session,
            agent::commands::rename_agent_session,
            agent::commands::generate_agent_session_title,
            agent::commands::update_agent_session,
            agent::commands::delete_agent_session,
            agent::commands::archive_agent_session,
            agent::commands::unarchive_agent_session,
            agent::commands::delete_agent_messages_from,
            agent::commands::restore_agent_files,
            agent::commands::append_agent_message,
            agent::commands::summarize_agent_workspace,
            agent::commands::index_agent_workspace,
            agent::commands::search_agent_workspace,
            agent::commands::summarize_agent_index,
            agent::commands::get_agent_search_capability,
            agent::commands::list_workspace_files,
            agent::commands::get_agent_project_memory,
            agent::commands::set_agent_project_memory,
            agent::commands::list_agent_playbook,
            agent::commands::set_agent_playbook_status,
            agent::commands::delete_agent_playbook_entry,
            agent::commands::get_agent_permissions,
            agent::commands::list_agent_subagents,
            agent::commands::list_agent_skills,
            agent::commands::toggle_agent_skill,
            agent::commands::install_skill_from_git,
            agent::commands::install_skill_from_folder,
            agent::commands::create_agent_skill,
            agent::commands::remove_agent_skill,
            agent::commands::list_mcp_servers,
            agent::commands::upsert_mcp_server,
            agent::commands::remove_mcp_server,
            agent::commands::toggle_mcp_server,
            agent::commands::test_mcp_server,
            agent::commands::install_mcpb_bundle,
            agent::commands::set_agent_permissions,
            agent::commands::get_agent_auto_compact,
            agent::commands::set_agent_auto_compact,
            agent::commands::get_external_provider,
            agent::commands::set_external_provider,
            agent::commands::clear_external_provider,
            agent::commands::list_external_providers,
            agent::commands::upsert_external_provider,
            agent::commands::delete_external_provider,
            agent::commands::test_external_provider,
            agent::commands::list_external_provider_models,
            agent::commands::list_agent_models,
            agent::commands::get_model_capabilities,
            agent::commands::agent_message_to_json,
            agent::evolve_commands::start_evolve_run,
            agent::evolve_commands::list_evolve_candidates,
            agent::evolve_commands::run_evolve_iteration,
            agent::evolve_commands::stop_evolve_run,
            agent::evolve_commands::promote_evolve_candidate,
            agent::evolve_commands::validate_agent_harness,
            colibri::get_colibri_status,
            colibri::save_colibri_settings,
            colibri::install_colibri_runtime,
            colibri::scan_colibri_models,
            colibri::start_colibri_server,
            colibri::stop_colibri_server,
            colibri::run_colibri_doctor
        ])
        .build(tauri::tauri_build_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| {
        if matches!(event, RunEvent::ExitRequested { .. } | RunEvent::Exit) {
            if let Some(colibri_state) = app_handle.try_state::<colibri::ColibriState>() {
                colibri_state.shutdown_blocking();
            }
            if let Some(store) = app_handle.try_state::<window_state::WindowStateStore>() {
                if let Some(webview) = app_handle.get_webview_window("main") {
                    store.capture_from_window(&webview);
                }
                store.flush_to_disk();
            }
        }
    });
}
