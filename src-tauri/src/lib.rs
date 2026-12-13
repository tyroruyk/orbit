//! ORBIT — A local-first, offline-capable Agent Harness & Private Workspace.

pub mod agent;
pub mod chat_rag;
pub mod code_graph;
pub mod db;
pub mod extraction;
pub mod providers;
pub mod search;
mod window_state;

use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use tauri::{Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_opener::OpenerExt;

use db::{DbState, HarnessStorageStats, TodoItem, WorkspaceEntry};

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

const OLLAMA_TAGS_URL: &str = "http://127.0.0.1:11434/api/tags";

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
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let db_state = tauri::async_runtime::block_on(db::init_for_app(app.handle()))
                .map_err(|error| std::io::Error::other(error))?;
            app.manage(db_state);

            let store = window_state::WindowStateStore::new(app.handle());
            if let Some(window) = app.get_webview_window("main") {
                store.restore(&window);
                let _ = window.show();
            }
            app.manage(store);
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            let app = window.app_handle();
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
            list_workspaces,
            get_default_workspace,
            add_workspace,
            focus_main_window,
            touch_workspace,
            remove_workspace,
            open_workspace_file,
            get_storage_stats,
            compact_storage,
            clear_code_graph_cache,
            list_todos,
            create_todo,
            update_todo,
            delete_todo,
            clear_completed_todos,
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
            agent::commands::agent_message_to_json
        ])
        .build(tauri::tauri_build_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| {
        if matches!(event, RunEvent::ExitRequested { .. } | RunEvent::Exit)
            && let Some(store) = app_handle.try_state::<window_state::WindowStateStore>()
        {
            if let Some(webview) = app_handle.get_webview_window("main") {
                store.capture_from_window(&webview);
            }
            store.flush_to_disk();
        }
    });
}
