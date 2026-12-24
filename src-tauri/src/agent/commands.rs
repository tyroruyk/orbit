//! Tauri commands for the coding agent.

use std::path::PathBuf;

use crate::db::DbState;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tauri::ipc::Channel;

use crate::agent::autocompact::{self, AutoCompactPolicy};
use crate::agent::memory::{self, ProjectMemory};
use crate::agent::permissions::PermissionSet;
use crate::agent::providers::{self, ExternalProviderConfig, PublicExternalProviderConfig};
use crate::agent::sessions::{self, AgentSession, StoredAgentMessage};
use crate::agent::subagents::{self, AgentDefinition};
use crate::agent::workspace::Workspace;
use crate::agent::{self, AgentEvent, AgentMessage, AgentState, CommandMode};
use crate::code_graph;
use crate::providers::LocalModelOptions;
use crate::providers::openai::OpenAiProvider;

/// Resolve the shared SQLite pool.
fn pool_for(db: &DbState) -> SqlitePool {
    db.pool.clone()
}

fn validate_local_model_options(
    provider: &str,
    options: Option<LocalModelOptions>,
) -> Result<Option<LocalModelOptions>, String> {
    if !matches!(provider, "ollama" | "colibri") {
        return Ok(None);
    }

    let options = options.unwrap_or_default();
    if let Some(temperature) = options.temperature
        && (!temperature.is_finite() || !(0.0..=2.0).contains(&temperature))
    {
        return Err("Local model temperature must be between 0 and 2.".into());
    }
    if provider == "ollama"
        && let Some(context_length) = options.context_length
        && context_length != 0
        && !(512..=131_072).contains(&context_length)
    {
        return Err("Ollama context length must be 0 (model default) or 512–131072.".into());
    }
    if provider == "colibri"
        && options
            .context_length
            .is_some_and(|context_length| context_length > 0)
    {
        return Err("Colibri context length is configured in its runtime settings.".into());
    }
    if let Some(max_output_tokens) = options.max_output_tokens
        && max_output_tokens > 131_072
    {
        return Err("Maximum output tokens cannot exceed 131072.".into());
    }
    if let Some(keep_alive) = options.keep_alive.as_deref()
        && !matches!(keep_alive, "0" | "5m" | "15m" | "1h" | "24h")
    {
        return Err("Unsupported Ollama keep-alive duration.".into());
    }

    Ok(Some(options))
}

/// Lightweight workspace graph counts returned to the frontend topbar.
///
/// The full graph stays in Rust/SQLite so megabytes of node/edge JSON are never
/// serialized across IPC into the WebView UI thread.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentWorkspaceInfo {
    pub workspace: String,
    pub symbols: usize,
    pub files: usize,
}

/// Build (or reuse) the code knowledge graph for a workspace.
#[tauri::command]
pub async fn build_agent_graph(
    db: tauri::State<'_, DbState>,
    workspace: String,
    force: Option<bool>,
) -> Result<AgentWorkspaceInfo, String> {
    let pool = pool_for(&db);
    let root = PathBuf::from(workspace.trim());
    let resolved = Workspace::new(&root)?;
    let (files, symbols) =
        code_graph::ensure_code_graph_stats(&pool, resolved.root(), force.unwrap_or(false)).await?;

    Ok(AgentWorkspaceInfo {
        workspace: resolved.display_root(),
        files,
        symbols,
    })
}

/// Run one agent turn, streaming events as they happen.
///
/// The parameter list is dictated by the IPC contract: each field is a
/// separate argument the frontend passes to `invoke`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn agent_chat(
    state: tauri::State<'_, AgentState>,
    db: tauri::State<'_, DbState>,
    request_id: u64,
    session_id: String,
    model: String,
    provider: Option<String>,
    messages: Vec<AgentMessage>,
    workspace: String,
    enable_tools: Option<bool>,
    thinking_policy: Option<agent::thinking::ThinkingPolicy>,
    command_mode: Option<CommandMode>,
    harness_profile: Option<agent::HarnessProfile>,
    mode: Option<String>,
    strict_folder: Option<bool>,
    web_search: Option<bool>,
    overview_requested: Option<bool>,
    local_model_options: Option<LocalModelOptions>,
    on_event: Channel<AgentEvent>,
) -> Result<agent::AgentChatResponse, String> {
    let pool = pool_for(&db);

    // A chat may or may not be attached to a folder. "No workspace" is a
    // legitimate state — a plain question with nothing to read — so the
    // capabilities are graded rather than switched on and off together.
    //
    //   * no workspace → no tools, no memory: there is nothing to act on.
    //   * a workspace   → tools, workspace memory, and the code graph.
    //
    // The graph is safe to load for a folder of notes: it simply finds no
    // source files, and its tools return empty.
    let has_workspace = !workspace.trim().is_empty();
    let resolved = if has_workspace {
        Workspace::new(&PathBuf::from(workspace.trim()))?
    } else {
        Workspace::new(&db.default_workspace)?
    };

    let is_chat_mode = mode.as_deref() == Some("chat");
    let strict_folder = strict_folder.unwrap_or(false);
    let web_search = web_search.unwrap_or(false);
    let overview_requested = overview_requested.unwrap_or(false);

    // Load the graph so the agent can query it (Code mode only).
    let graph = if has_workspace && !is_chat_mode {
        code_graph::load_code_graph(&pool, &code_graph::scope_id_for(resolved.root()))
            .await
            .unwrap_or(None)
    } else {
        None
    };

    let enable_tools = if is_chat_mode {
        enable_tools.unwrap_or(true)
    } else if has_workspace {
        enable_tools.unwrap_or(true)
    } else {
        false
    };
    let thinking_policy = thinking_policy.unwrap_or_default();
    let command_mode = command_mode.unwrap_or_default();
    let harness_profile = harness_profile.unwrap_or_default();
    let provider = provider.unwrap_or_else(|| "ollama".to_string());
    let local_model_options = validate_local_model_options(&provider, local_model_options)?;

    // Load the project's standing instructions + active playbook lessons.
    let workspace_key = resolved.display_root();
    let mut project_memory = if has_workspace {
        memory::resolve(&pool, resolved.root(), &workspace_key)
            .await
            .ok()
            .filter(|resolved| !resolved.content.trim().is_empty())
            .map(|resolved| resolved.content)
    } else {
        None
    };

    if has_workspace
        && let Ok(active_entries) =
            agent::playbook::list_active_entries(&pool, &workspace_key).await
        && let Some(playbook_block) = agent::playbook::format_active_playbook(&active_entries)
    {
        match &mut project_memory {
            Some(existing) => {
                existing.push_str("\n\n");
                existing.push_str(&playbook_block);
            }
            None => {
                project_memory = Some(playbook_block);
            }
        }
    }

    // The permission rules decide what the agent may do without asking.
    let permissions = memory::load_permissions(&pool, &workspace_key)
        .await
        .unwrap_or_default();

    // The auto-compact policy is a stored workspace setting, so it is loaded
    // here rather than passed in from the frontend: it has to apply to every
    // turn, including subagent turns and `/compact` turns, and the frontend is
    // not a trusted source for it.
    let auto_compact = agent::autocompact::load_auto_compact(&pool, &workspace_key)
        .await
        .unwrap_or_default();

    // Make sure the external provider is loaded before the turn starts. The
    // settings may have changed since the app launched, and a turn that asked
    // for the external provider would otherwise fall back to Ollama.
    refresh_external_provider(&pool, &state).await;

    // Run the turn in a tracked task so it can be cancelled.
    //
    // The state is cloned rather than borrowed: the turn outlives this
    // command, and it still has to be able to register an approval the user
    // can answer. The clone shares the same maps.
    let inner_state = state.inner().clone();
    let inner_workspace = resolved.clone();
    let inner_graph = graph.clone();
    let inner_model = model.clone();
    let inner_messages = messages.clone();
    let inner_on_event = on_event.clone();
    let inner_session_id = session_id.clone();
    let inner_auto_compact = auto_compact.clone();
    let inner_pool = pool.clone();
    let inner_local_model_options = local_model_options;

    // The cancellation token is registered under the request id the frontend
    // sent, so `cancel_agent_chat` can immediately wake and abort the turn.
    let cancelled = agent::CancelToken::default();
    if let Ok(mut active) = state.active_chats.lock() {
        active.insert(request_id, cancelled.clone());
    }
    // The session is registered too, so archiving or deleting it can be
    // refused while this turn is still writing to its transcript.
    if !session_id.trim().is_empty()
        && let Ok(mut running) = state.active_chat_sessions.lock()
    {
        running.insert(request_id, session_id.trim().to_string());
    }

    // In Chat mode with an attached folder, retrieve relevant file excerpts
    // from the FTS5 index before calling the model and stream the citations.
    let mut retrieved_sources: Option<Vec<crate::chat_rag::ChatSource>> = None;
    let chat_mode_ctx = if is_chat_mode {
        let retrieval = if has_workspace {
            let user_msgs: Vec<String> = messages
                .iter()
                .filter(|m| m.role == "user")
                .map(|m| m.content.clone())
                .collect();
            let question = user_msgs.last().cloned().unwrap_or_default();
            if crate::chat_rag::should_retrieve_folder_context(
                &question,
                overview_requested,
                strict_folder,
            ) {
                let prior: Vec<String> = if user_msgs.len() > 1 {
                    let start = user_msgs.len().saturating_sub(3);
                    user_msgs[start..user_msgs.len() - 1].to_vec()
                } else {
                    Vec::new()
                };
                let ret = crate::chat_rag::retrieve_folder_context(
                    &pool,
                    resolved.root(),
                    &workspace_key,
                    &question,
                    &prior,
                    overview_requested,
                    strict_folder,
                )
                .await;
                if !ret.sources.is_empty() {
                    let _ = on_event.send(AgentEvent::Sources {
                        sources: ret.sources.clone(),
                    });
                    retrieved_sources = Some(ret.sources.clone());
                }
                Some(ret)
            } else {
                None
            }
        } else {
            None
        };

        let folder_name = if has_workspace {
            resolved
                .root()
                .file_name()
                .and_then(|n| n.to_str())
                .or(Some(workspace_key.as_str()))
        } else {
            None
        };

        let mut system_prompt = crate::chat_rag::build_chat_system_prompt(
            folder_name,
            retrieval.as_ref(),
            strict_folder && has_workspace,
        );
        if web_search {
            let today = agent::web::current_utc_date();
            system_prompt.push_str(&format!(
                "\n\nCurrent date: {today}. Internet access is enabled for this turn (`web_search`, `fetch_url`). \
                 Proactively search the web whenever the user asks about current events, recent releases, prices, \
                 people, live facts, or anything that may have changed after your training cutoff. Include the \
                 current year when searching for recent topics, read primary sources with `fetch_url` when snippets \
                 are brief, and cite source URLs as `[Title](URL)`."
            ));
        }
        Some(agent::ChatModeContext {
            system_prompt,
            has_workspace,
            web_search,
        })
    } else {
        None
    };

    let turn_started = std::time::Instant::now();
    let turn_cancelled = cancelled.clone();
    let handle = tauri::async_runtime::spawn(async move {
        agent::run_agent_turn(
            &inner_state,
            &inner_workspace,
            inner_graph.as_ref(),
            &inner_model,
            &provider,
            &inner_messages,
            enable_tools,
            thinking_policy,
            command_mode,
            harness_profile,
            project_memory.as_deref(),
            &permissions,
            &inner_auto_compact,
            Some(&inner_pool),
            &inner_on_event,
            Some(&turn_cancelled),
            request_id,
            &inner_session_id,
            chat_mode_ctx,
            web_search,
            inner_local_model_options,
        )
        .await
    });

    // The turn is over — or failed to even start — so the flag is no longer
    // needed. This happens before the join is unwrapped, because a failed
    // join would otherwise leave the entry in the map forever and the turn
    // could never be cancelled.
    let joined = handle.await;
    if let Ok(mut active) = state.active_chats.lock() {
        active.remove(&request_id);
    }

    if let Ok(mut running) = state.active_chat_sessions.lock() {
        running.remove(&request_id);
    }

    let mut result =
        joined.map_err(|error| format!("The agent turn ended unexpectedly: {error}"))?;
    if let Ok(ref mut response) = result
        && retrieved_sources.is_some()
    {
        response.sources = retrieved_sources;
    }

    // Persist the turn so the session survives a restart. Skip persisting an
    // empty cancelled assistant message so stopping early does not leave ghost
    // entries in the stored transcript.
    if let Ok(response) = &result
        && !session_id.trim().is_empty()
        && (!response.cancelled
            || !response.content.trim().is_empty()
            || !response.tool_calls.is_empty())
    {
        let tool_calls = if response.tool_calls.is_empty() {
            None
        } else {
            serde_json::to_value(&response.tool_calls).ok()
        };
        let turn_duration_ms = turn_started.elapsed().as_millis() as i64;
        let _ = sessions::insert_message(
            &pool,
            session_id.trim(),
            "assistant",
            &response.content,
            tool_calls.as_ref(),
            None,
            Some(&model),
            Some(turn_duration_ms),
        )
        .await;
    }

    // Harness² harnessing-level recursion: extract verified build/test lessons
    // from completed tool traces and propose them to the workspace playbook.
    if let Ok(response) = &result {
        let lessons = agent::playbook::extract_verified_lessons(&response.tool_calls);
        for (category, lesson, evidence) in lessons {
            let _ = agent::playbook::propose_entry(
                &pool,
                &workspace_key,
                &category,
                &lesson,
                &evidence,
            )
            .await;
        }
    }

    result
}

/// List all evolving playbook entries for a workspace.
#[tauri::command]
pub async fn list_agent_playbook(
    db: tauri::State<'_, DbState>,
    workspace: String,
) -> Result<Vec<agent::playbook::PlaybookEntry>, String> {
    let pool = pool_for(&db);
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    agent::playbook::list_entries(&pool, &resolved.display_root()).await
}

/// Update the status (`proposed` | `active` | `rejected`) of a playbook entry.
#[tauri::command]
pub async fn set_agent_playbook_status(
    db: tauri::State<'_, DbState>,
    id: String,
    status: String,
) -> Result<(), String> {
    let pool = pool_for(&db);
    agent::playbook::set_entry_status(&pool, &id, &status).await
}

/// Delete a playbook entry permanently.
#[tauri::command]
pub async fn delete_agent_playbook_entry(
    db: tauri::State<'_, DbState>,
    id: String,
) -> Result<(), String> {
    let pool = pool_for(&db);
    agent::playbook::delete_entry(&pool, &id).await
}

/// Approve or reject a pending agent call.
///
/// This covers both kinds of approval: a shell command and a file change. The
/// approval id is the tool call id, and the map holds the sender the agent
/// loop is waiting on.
///
/// `request_id` scopes the lookup to one turn. The frontend knows the request
/// id of the turn that produced the card, so an approval for one turn cannot
/// accidentally answer another's.
#[tauri::command]
pub fn resolve_agent_approval(
    state: tauri::State<'_, AgentState>,
    request_id: u64,
    approval_id: String,
    approved: bool,
    allow_for_session: Option<bool>,
    session_id: Option<String>,
    tool_name: Option<String>,
) -> Result<(), String> {
    if approved
        && allow_for_session == Some(true)
        && let (Some(sid), Some(tool)) = (session_id.as_deref(), tool_name.as_deref())
    {
        state.allow_tool_for_session(sid, tool);
    }
    if let Ok(mut pending) = state.pending_approvals.lock()
        && let Some(sender) = pending.remove(&(request_id, approval_id.trim().to_string()))
    {
        let _ = sender.send(approved);
    }
    Ok(())
}

/// The former name of [`resolve_agent_approval`].
///
/// Kept so an older frontend build does not break mid-update.
#[tauri::command]
pub fn resolve_agent_command_approval(
    state: tauri::State<'_, AgentState>,
    request_id: u64,
    approval_id: String,
    approved: bool,
) -> Result<(), String> {
    resolve_agent_approval(state, request_id, approval_id, approved, None, None, None)
}

/// Cancel a running agent turn.
///
/// The turn's cancellation flag is set, and any approval *that turn* is
/// waiting on is released, so the loop unblocks and returns instead of sitting
/// on a reply nobody will give.
///
/// Only the cancelled turn's approvals are released. Releasing every pending
/// approval in the app would silently reject another turn's command as if the
/// user had refused it — which is a different thing entirely.
#[tauri::command]
pub fn cancel_agent_chat(
    state: tauri::State<'_, AgentState>,
    request_id: u64,
) -> Result<(), String> {
    if let Ok(mut active) = state.active_chats.lock()
        && let Some(token) = active.remove(&request_id)
    {
        token.cancel();
    }

    release_approvals_for(&state, request_id);

    Ok(())
}

/// Release the approvals belonging to one turn, rejecting them.
///
/// The turn that is being cancelled will never be answered, so its pending
/// approvals are rejected to let the loop unblock. The approvals of any *other*
/// turn are left alone: the user did not refuse them.
fn release_approvals_for(state: &AgentState, request_id: u64) {
    if let Ok(mut pending) = state.pending_approvals.lock() {
        let senders: Vec<_> = pending
            .extract_if(|(owner, _), _| *owner == request_id)
            .map(|(_, sender)| sender)
            .collect();
        for sender in senders {
            let _ = sender.send(false);
        }
    }
}

/// List the sessions for a workspace.
///
/// Archived sessions are left out unless `include_archived` is set, so the
/// active list holds only the sessions the user is working in.
///
/// A `mode` narrows the list to one mode's sessions. Chat and Code keep
/// separate lists, and the caller asks for the mode it is showing.
#[tauri::command]
pub async fn list_agent_sessions(
    db: tauri::State<'_, DbState>,
    workspace: Option<String>,
    include_archived: Option<bool>,
    mode: Option<String>,
) -> Result<Vec<AgentSession>, String> {
    let pool = pool_for(&db);
    // A mode of "code" is the mode a session gets when it does not say
    // otherwise, so the normalisation matches how the rows were written.
    let mode = mode.as_deref().map(normalize_session_mode);
    sessions::list_sessions_for_mode(
        &pool,
        workspace.as_deref(),
        include_archived.unwrap_or(false),
        mode,
    )
    .await
}

/// Load the messages in a session.
#[tauri::command]
pub async fn get_agent_session(
    db: tauri::State<'_, DbState>,
    session_id: String,
) -> Result<Vec<StoredAgentMessage>, String> {
    let pool = pool_for(&db);
    sessions::list_messages(&pool, session_id.trim()).await
}

/// Normalise a session mode to one of the two the app knows.
///
/// Anything unrecognised is a code session, which is what every session was
/// before the mode was recorded.
pub fn normalize_session_mode(mode: &str) -> &str {
    match mode.trim().to_ascii_lowercase().as_str() {
        "chat" => "chat",
        _ => "code",
    }
}

/// Create a new session.
#[tauri::command]
pub async fn create_agent_session(
    db: tauri::State<'_, DbState>,
    title: Option<String>,
    workspace: String,
    model: Option<String>,
    mode: Option<String>,
) -> Result<AgentSession, String> {
    let pool = pool_for(&db);
    let id = sessions::new_session_id();
    let title = title
        .map(|value| sessions::derive_title(&value))
        .unwrap_or_else(|| "New session".into());
    let model = model.unwrap_or_default();
    // A chat can hold a workspace too, so the session records which mode it
    // belongs to. Absent the mode, it is a code session.
    let mode = normalize_session_mode(mode.as_deref().unwrap_or("code")).to_string();

    sessions::insert_session(&pool, &id, &title, workspace.trim(), &model, &mode).await?;

    Ok(AgentSession {
        id,
        title,
        workspace: workspace.trim().to_string(),
        model,
        mode,
        archived: false,
        archived_at: None,
        created_at: String::new(),
        updated_at: String::new(),
    })
}

/// Rename a session.
#[tauri::command]
pub async fn rename_agent_session(
    db: tauri::State<'_, DbState>,
    session_id: String,
    title: String,
) -> Result<(), String> {
    let pool = pool_for(&db);
    sessions::rename_session(&pool, session_id.trim(), &sessions::derive_title(&title)).await
}

/// Generate a concise session title from the first user message using the
/// active model/provider, persist it, and return the generated title.
#[tauri::command]
pub async fn generate_agent_session_title(
    state: tauri::State<'_, AgentState>,
    db: tauri::State<'_, DbState>,
    session_id: String,
    model: String,
    provider: Option<String>,
    prompt: String,
) -> Result<String, String> {
    let session_id = session_id.trim().to_string();
    let model = model.trim().to_string();
    let prompt = prompt.trim().to_string();
    if session_id.is_empty() || model.is_empty() || prompt.is_empty() {
        return Err("Missing session_id, model, or prompt.".into());
    }

    let pool = pool_for(&db);
    refresh_external_provider(&pool, &state).await;

    let provider_id = provider.unwrap_or_else(|| "ollama".to_string());
    let backend = state.provider_for_id(&provider_id);

    let clipped_prompt: String = prompt.chars().take(500).collect();
    let request = crate::providers::ChatRequest {
        model,
        messages: vec![
            serde_json::json!({
                "role": "system",
                "content": "Generate a concise 3 to 6 word title for this coding session based on the user's first message. Reply with ONLY the title — no quotes, no markdown, no trailing period."
            }),
            serde_json::json!({
                "role": "user",
                "content": clipped_prompt
            }),
        ],
        tools: Vec::new(),
        // A title is a lookup, not a reasoning task: it must not think.
        think: Some(crate::providers::ReasoningEffort::Off),
        num_ctx: 2048,
        temperature: 0.3,
        keep_alive: "15m",
        max_output_tokens: None,
    };

    let mut raw = String::new();
    let mut sink = crate::providers::CallbackSink(|chunk: crate::providers::StreamChunk| {
        if let crate::providers::StreamChunk::Content(text) = chunk {
            raw.push_str(&text);
        }
    });

    backend.chat_stream(request, &mut sink).await?;

    // Strip any <think>...</think> block if a model emitted one inline.
    let mut raw = raw.trim().to_string();
    if let (Some(start), Some(end)) = (raw.find("<think>"), raw.find("</think>"))
        && end > start
    {
        raw.replace_range(start..end + "</think>".len(), "");
    }

    let cleaned = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .trim_matches(|c: char| c == '"' || c == '\'' || c == '`' || c == '*')
        .trim_end_matches('.')
        .trim();

    let title = if cleaned.is_empty() {
        sessions::derive_title(&prompt)
    } else {
        sessions::derive_title(cleaned)
    };

    sessions::rename_session(&pool, &session_id, &title).await?;
    Ok(title)
}

/// Update the workspace or model for a session.
#[tauri::command]
pub async fn update_agent_session(
    db: tauri::State<'_, DbState>,
    session_id: String,
    workspace: Option<String>,
    model: Option<String>,
) -> Result<(), String> {
    let pool = pool_for(&db);
    sessions::update_session(
        &pool,
        session_id.trim(),
        workspace.as_deref().map(str::trim),
        model.as_deref(),
    )
    .await
}

/// Delete a session and its messages.
///
/// A session with a turn in flight is not deleted: the turn is still writing
/// to it, and deleting it underneath would lose the reply the user is waiting
/// for.
#[tauri::command]
pub async fn delete_agent_session(
    state: tauri::State<'_, AgentState>,
    db: tauri::State<'_, DbState>,
    session_id: String,
) -> Result<(), String> {
    let session_id = session_id.trim().to_string();
    if state.is_session_running(&session_id) {
        return Err("This session is still running. Stop it before deleting.".into());
    }

    state.clear_turn_checkpoint(&session_id);
    let pool = pool_for(&db);
    sessions::delete_session(&pool, &session_id).await
}

/// Archive a session, hiding it from the active list without losing it.
///
/// A session with a turn in flight is not archived: the turn is still writing
/// to it, and filing it away mid-run would hide a reply that is still coming.
#[tauri::command]
pub async fn archive_agent_session(
    state: tauri::State<'_, AgentState>,
    db: tauri::State<'_, DbState>,
    session_id: String,
) -> Result<(), String> {
    let session_id = session_id.trim().to_string();
    if state.is_session_running(&session_id) {
        return Err("This session is still running. Stop it before archiving.".into());
    }

    state.clear_turn_checkpoint(&session_id);
    let pool = pool_for(&db);
    sessions::set_session_archived(&pool, &session_id, true).await
}

/// Bring an archived session back into the active list.
#[tauri::command]
pub async fn unarchive_agent_session(
    db: tauri::State<'_, DbState>,
    session_id: String,
) -> Result<(), String> {
    let pool = pool_for(&db);
    sessions::set_session_archived(&pool, session_id.trim(), false).await
}

/// Append a user message to a session, so the transcript is complete even if
/// the turn is interrupted.
#[tauri::command]
pub async fn append_agent_message(
    db: tauri::State<'_, DbState>,
    session_id: String,
    role: String,
    content: String,
    tool_calls: Option<Value>,
    images: Option<Vec<String>>,
) -> Result<i64, String> {
    let pool = pool_for(&db);
    if !matches!(role.as_str(), "user" | "assistant" | "system" | "error") {
        return Err("Unsupported message role.".into());
    }
    sessions::insert_message(
        &pool,
        session_id.trim(),
        &role,
        &content,
        tool_calls.as_ref(),
        images.as_deref(),
        None,
        None,
    )
    .await
}

/// Drop a turn from a stored transcript, so it can be run again.
///
/// The messages from `from_id` onwards are removed: that is the turn being
/// retried, from the user's question to the assistant's answer.
#[tauri::command]
pub async fn delete_agent_messages_from(
    state: tauri::State<'_, AgentState>,
    db: tauri::State<'_, DbState>,
    session_id: String,
    from_id: i64,
) -> Result<(), String> {
    state.clear_turn_checkpoint(session_id.trim());
    let pool = pool_for(&db);
    sessions::delete_messages_from(&pool, session_id.trim(), from_id).await
}

/// A single file edit to revert when rewinding a conversation.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRestoreEntry {
    pub path: String,
    pub existed: Option<bool>,
    pub old_text: Option<String>,
    pub old_string: Option<String>,
    pub new_string: Option<String>,
}

/// Summary of how many files were restored or removed during a rewind.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreFilesResult {
    pub restored: usize,
    pub removed: usize,
}

/// Revert file edits and newly created files from undone agent turns.
///
/// Entries must be passed in reverse chronological order (newest edit first)
/// so multiple edits to the same file unwind cleanly back to its earlier state.
#[tauri::command]
pub async fn restore_agent_files(
    workspace: String,
    edits: Vec<FileRestoreEntry>,
) -> Result<RestoreFilesResult, String> {
    let resolved_ws = Workspace::new(&PathBuf::from(workspace.trim()))?;
    let mut restored_paths = std::collections::HashSet::new();
    let mut removed_paths = std::collections::HashSet::new();

    for entry in edits {
        let target = resolved_ws.resolve_writable(&entry.path)?;

        match (entry.existed, entry.old_text) {
            (Some(false), _) => {
                if target.exists() {
                    std::fs::remove_file(&target)
                        .map_err(|error| format!("Could not remove {}: {error}", entry.path))?;
                    removed_paths.insert(entry.path);
                }
            }
            (Some(true), Some(old_text)) => {
                super::tools::apply_change(&resolved_ws, &target, &old_text)?;
                restored_paths.insert(entry.path);
            }
            _ => {
                // Best-effort fallback for older turns recorded before snapshots.
                if let (Some(old_str), Some(new_str)) = (entry.old_string, entry.new_string) {
                    if target.is_file() && !new_str.is_empty() {
                        let current = std::fs::read_to_string(&target)
                            .map_err(|error| format!("Could not read {}: {error}", entry.path))?;
                        if current.contains(&new_str) {
                            let reverted = current.replacen(&new_str, &old_str, 1);
                            super::tools::apply_change(&resolved_ws, &target, &reverted)?;
                            restored_paths.insert(entry.path);
                        }
                    }
                }
            }
        }
    }

    Ok(RestoreFilesResult {
        restored: restored_paths.len(),
        removed: removed_paths.len(),
    })
}

/// A lightweight summary of a workspace, used before a session is created.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummary {
    pub workspace: String,
    pub file_count: usize,
    pub symbol_count: usize,
    pub languages: Vec<String>,
}

/// Summarise a workspace without building the full graph.
#[tauri::command]
pub async fn summarize_agent_workspace(workspace: String) -> Result<WorkspaceSummary, String> {
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    let files = code_graph::collect_source_files(resolved.root());

    let mut languages: Vec<String> = files
        .iter()
        .filter_map(|path| path.extension().and_then(|ext| ext.to_str()))
        .filter_map(|extension| {
            code_graph::symbols::Language::from_extension(extension)
                .map(|lang| lang.as_str().to_string())
        })
        .collect();
    languages.sort();
    languages.dedup();

    Ok(WorkspaceSummary {
        workspace: resolved.display_root(),
        file_count: files.len(),
        symbol_count: 0,
        languages,
    })
}

/// Convert a stored message into the shape the agent loop expects.
#[tauri::command]
pub fn agent_message_to_json(message: StoredAgentMessage) -> Value {
    json!({ "role": message.role, "content": message.content })
}

/// Index a workspace so its documents become searchable.
///
/// The index is a SQLite FTS5 table in ORBIT's own database. Indexing walks
/// the folder, extracts text from the documents it finds, and stores one row
/// per file.
#[tauri::command]
pub async fn index_agent_workspace(
    app: tauri::AppHandle,
    db: tauri::State<'_, DbState>,
    workspace: String,
    include_large_files: Option<bool>,
) -> Result<crate::search::IndexSummary, String> {
    use tauri::Emitter;
    let pool = pool_for(&db);
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    crate::search::index_workspace_with_progress(
        &pool,
        &resolved.display_root(),
        resolved.root(),
        include_large_files.unwrap_or(false),
        |progress| {
            let _ = app.emit("index:progress", &progress);
        },
    )
    .await
}

/// Full-text search across a workspace's indexed documents.
#[tauri::command]
pub async fn search_agent_workspace(
    db: tauri::State<'_, DbState>,
    workspace: String,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<crate::search::SearchHit>, String> {
    let pool = pool_for(&db);
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    crate::search::search_workspace(&pool, &resolved.display_root(), &query, limit.unwrap_or(50))
        .await
}

/// A digest of what is in an indexed workspace, for the Summary panel.
#[tauri::command]
pub async fn summarize_agent_index(
    db: tauri::State<'_, DbState>,
    workspace: String,
) -> Result<crate::search::WorkspaceSummary, String> {
    let pool = pool_for(&db);
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    crate::search::summarize_workspace(&pool, &resolved.display_root()).await
}

/// Whether this SQLite build can do full-text search at all.
///
/// ORBIT links the system SQLite rather than bundling its own, so a platform
/// without FTS5 would otherwise fail every search with a raw SQL error.
#[tauri::command]
pub async fn get_agent_search_capability(db: tauri::State<'_, DbState>) -> Result<bool, String> {
    let pool = pool_for(&db);
    Ok(crate::search::fts5_available(&pool).await)
}

/// Get the project memory for a workspace.
///
/// The workspace is resolved and canonicalised first, so the memory is keyed by the
/// same path the agent sees rather than by whatever string the frontend passed.
#[tauri::command]
pub async fn get_agent_project_memory(
    db: tauri::State<'_, DbState>,
    workspace: String,
) -> Result<ProjectMemory, String> {
    let pool = pool_for(&db);
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    memory::resolve(&pool, resolved.root(), &resolved.display_root()).await
}

/// Save the project memory for a workspace and return the resolved state.
#[tauri::command]
pub async fn set_agent_project_memory(
    db: tauri::State<'_, DbState>,
    workspace: String,
    content: String,
) -> Result<ProjectMemory, String> {
    let pool = pool_for(&db);
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    let key = resolved.display_root();
    memory::save(&pool, &key, &content).await?;
    memory::resolve(&pool, resolved.root(), &key).await
}

/// Get the permission rules for a workspace.
#[tauri::command]
pub async fn get_agent_permissions(
    db: tauri::State<'_, DbState>,
    workspace: String,
) -> Result<PermissionSet, String> {
    let pool = pool_for(&db);
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    memory::load_permissions(&pool, &resolved.display_root()).await
}

/// Save the permission rules for a workspace.
#[tauri::command]
pub async fn set_agent_permissions(
    db: tauri::State<'_, DbState>,
    workspace: String,
    permissions: PermissionSet,
) -> Result<(), String> {
    let pool = pool_for(&db);
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    memory::save_permissions(&pool, &resolved.display_root(), &permissions).await
}

/// Get the auto-compact policy for a workspace.
#[tauri::command]
pub async fn get_agent_auto_compact(
    db: tauri::State<'_, DbState>,
    workspace: String,
) -> Result<AutoCompactPolicy, String> {
    let pool = pool_for(&db);
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    autocompact::load_auto_compact(&pool, &resolved.display_root()).await
}

/// Save the auto-compact policy for a workspace.
///
/// The policy is normalized before it is stored, so a value outside the
/// allowed range cannot be written even if it arrives from an untrusted
/// caller.
#[tauri::command]
pub async fn set_agent_auto_compact(
    db: tauri::State<'_, DbState>,
    workspace: String,
    policy: AutoCompactPolicy,
) -> Result<AutoCompactPolicy, String> {
    let pool = pool_for(&db);
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    autocompact::save_auto_compact(&pool, &resolved.display_root(), &policy).await
}

/// List the subagents available for a workspace.
///
/// The built-ins are always present; a workspace may add more in
/// `.orbit/agents/*.md`.
#[tauri::command]
pub async fn list_agent_subagents(workspace: String) -> Result<Vec<AgentDefinition>, String> {
    let resolved = Workspace::new(&PathBuf::from(workspace.trim()))?;
    Ok(subagents::load_agents(resolved.root()))
}

fn resolve_skill_target_root(
    scope: agent::skills::SkillScope,
    workspace: Option<&str>,
) -> Result<PathBuf, String> {
    match scope {
        agent::skills::SkillScope::Global => agent::skills::global_orbit_skills_dir()
            .ok_or_else(|| "Could not determine home directory for global skills.".to_string()),
        agent::skills::SkillScope::Workspace => {
            let ws = workspace
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    "Select a workspace first to install a workspace skill.".to_string()
                })?;
            let resolved = Workspace::new(&PathBuf::from(ws))?;
            Ok(agent::skills::workspace_orbit_skills_dir(resolved.root()))
        }
    }
}

/// List all discovered skills (global + optional workspace) with enabled state.
#[tauri::command]
pub async fn list_agent_skills(
    db: tauri::State<'_, DbState>,
    workspace: Option<String>,
) -> Result<Vec<agent::skills::SkillInfo>, String> {
    let disabled = agent::skills::load_disabled_skills(&db.pool).await;
    let ws_root = workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|p| Workspace::new(&PathBuf::from(p)).ok())
        .map(|w| w.root().to_path_buf());
    Ok(agent::skills::load_skills(ws_root.as_deref(), &disabled))
}

/// Enable or disable a discovered skill by its key.
#[tauri::command]
pub async fn toggle_agent_skill(
    db: tauri::State<'_, DbState>,
    skill_key: String,
    enabled: bool,
) -> Result<(), String> {
    agent::skills::set_skill_enabled(&db.pool, skill_key.trim(), enabled).await
}

/// Install one or more skills from a GitHub shorthand (`owner/repo`) or Git URL.
#[tauri::command]
pub async fn install_skill_from_git(
    source: String,
    scope: agent::skills::SkillScope,
    workspace: Option<String>,
) -> Result<Vec<agent::skills::SkillInfo>, String> {
    let target_root = resolve_skill_target_root(scope, workspace.as_deref())?;
    tauri::async_runtime::spawn_blocking(move || {
        agent::skills::install_from_git(&source, &target_root, scope)
    })
    .await
    .map_err(|e| format!("Skill install task failed: {e}"))?
}

/// Install one or more skills from a local directory containing `SKILL.md`.
#[tauri::command]
pub async fn install_skill_from_folder(
    folder_path: String,
    scope: agent::skills::SkillScope,
    workspace: Option<String>,
) -> Result<Vec<agent::skills::SkillInfo>, String> {
    let target_root = resolve_skill_target_root(scope, workspace.as_deref())?;
    let folder = PathBuf::from(folder_path.trim());
    tauri::async_runtime::spawn_blocking(move || {
        agent::skills::install_from_folder(&folder, &target_root, scope)
    })
    .await
    .map_err(|e| format!("Skill import task failed: {e}"))?
}

/// Create a new ORBIT-managed skill (`SKILL.md`).
#[tauri::command]
pub async fn create_agent_skill(
    name: String,
    description: String,
    body: String,
    scope: agent::skills::SkillScope,
    workspace: Option<String>,
) -> Result<agent::skills::SkillInfo, String> {
    let target_root = resolve_skill_target_root(scope, workspace.as_deref())?;
    agent::skills::create_skill(&name, &description, &body, &target_root, scope)
}

/// Remove an ORBIT-managed skill directory.
#[tauri::command]
pub async fn remove_agent_skill(dir_path: String, workspace: Option<String>) -> Result<(), String> {
    let ws_root = workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|p| Workspace::new(&PathBuf::from(p)).ok())
        .map(|w| w.root().to_path_buf());
    agent::skills::remove_skill(&PathBuf::from(dir_path.trim()), ws_root.as_deref())
}

/// List all discovered MCP servers (global + workspace) with live connection status.
#[tauri::command]
pub async fn list_mcp_servers(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
    workspace: Option<String>,
) -> Result<Vec<agent::mcp::McpServerInfo>, String> {
    let ws_root = workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|p| Workspace::new(&PathBuf::from(p)).ok())
        .map(|w| w.root().to_path_buf());
    Ok(state.mcp.list_servers(&db.pool, ws_root.as_deref()).await)
}

/// Add or update an MCP server entry in `~/.orbit/mcp.json` or `<ws>/.orbit/mcp.json`.
#[tauri::command]
pub async fn upsert_mcp_server(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
    workspace: Option<String>,
    input: agent::mcp::UpsertMcpServerInput,
) -> Result<Vec<agent::mcp::McpServerInfo>, String> {
    let ws_root = workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|p| Workspace::new(&PathBuf::from(p)).ok())
        .map(|w| w.root().to_path_buf());
    let key = agent::mcp::upsert_server_config(ws_root.as_deref(), input)?;
    state.mcp.disconnect(&key).await;
    Ok(state.mcp.list_servers(&db.pool, ws_root.as_deref()).await)
}

/// Remove an ORBIT-managed MCP server entry.
#[tauri::command]
pub async fn remove_mcp_server(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
    workspace: Option<String>,
    scope: agent::mcp::McpScope,
    name: String,
) -> Result<Vec<agent::mcp::McpServerInfo>, String> {
    let ws_root = workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|p| Workspace::new(&PathBuf::from(p)).ok())
        .map(|w| w.root().to_path_buf());
    let key = agent::mcp::remove_server_config(ws_root.as_deref(), scope, name.trim())?;
    state.mcp.disconnect(&key).await;
    Ok(state.mcp.list_servers(&db.pool, ws_root.as_deref()).await)
}

/// Enable or disable an MCP server by its stable key.
#[tauri::command]
pub async fn toggle_mcp_server(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
    server_key: String,
    enabled: bool,
) -> Result<(), String> {
    agent::mcp::set_server_enabled(&db.pool, &server_key, enabled).await?;
    if !enabled {
        state.mcp.disconnect(&server_key).await;
    }
    Ok(())
}

/// Connect (or reconnect) an MCP server and discover its tools.
#[tauri::command]
pub async fn test_mcp_server(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
    workspace: Option<String>,
    server_key: String,
) -> Result<agent::mcp::McpServerInfo, String> {
    let ws_root = workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|p| Workspace::new(&PathBuf::from(p)).ok())
        .map(|w| w.root().to_path_buf());
    state
        .mcp
        .test_server(&db.pool, ws_root.as_deref(), &server_key)
        .await
}

/// Unpack and install a `.mcpb` (or `.dxt`) MCP bundle.
#[tauri::command]
pub async fn install_mcpb_bundle(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
    workspace: Option<String>,
    bundle_path: String,
    scope: agent::mcp::McpScope,
) -> Result<Vec<agent::mcp::McpServerInfo>, String> {
    let ws_root = workspace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|p| Workspace::new(&PathBuf::from(p)).ok())
        .map(|w| w.root().to_path_buf());
    let (key, _name) = agent::mcp::install_mcpb_bundle(
        &PathBuf::from(bundle_path.trim()),
        ws_root.as_deref(),
        scope,
    )?;
    state.mcp.disconnect(&key).await;
    Ok(state.mcp.list_servers(&db.pool, ws_root.as_deref()).await)
}

/// Rebuild the external provider from the stored config.
///
/// The settings may have changed since the app launched, so the provider is
/// refreshed before a turn starts. When there is no config the external
/// provider is cleared, and the agent falls back to Ollama.
pub(super) async fn refresh_external_provider(pool: &SqlitePool, state: &AgentState) {
    if let Ok(colibri_cfg) = crate::colibri::load_settings(pool).await {
        state.set_colibri_base_url(Some(colibri_cfg.base_url()));
    }

    let configs = providers::list_external_providers(pool)
        .await
        .unwrap_or_default();
    let configured: Vec<_> = configs.into_iter().filter(|c| c.is_configured()).collect();
    let fingerprint: Vec<(String, String, String)> = configured
        .iter()
        .map(|c| (c.provider_id.clone(), c.base_url.clone(), c.api_key.clone()))
        .collect();
    if state.external_providers_fingerprint_matches(&fingerprint) {
        return;
    }
    let mut map = std::collections::BTreeMap::new();
    for config in configured {
        map.insert(
            config.provider_id,
            OpenAiProvider::with_base_url(&config.base_url, &config.api_key),
        );
    }
    state.set_external_providers_with_fingerprint(map, fingerprint);
}

/// List all configured external OpenAI-compatible providers (without API keys).
#[tauri::command]
pub async fn list_external_providers(
    db: tauri::State<'_, DbState>,
) -> Result<Vec<providers::PublicExternalProviderConfig>, String> {
    let pool = pool_for(&db);
    let configs = providers::list_external_providers(&pool).await?;
    Ok(configs
        .iter()
        .map(providers::PublicExternalProviderConfig::from)
        .collect())
}

/// Create or update a named external OpenAI-compatible provider.
#[tauri::command]
pub async fn upsert_external_provider(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
    provider_id: String,
    base_url: String,
    api_key: Option<String>,
    model: Option<String>,
) -> Result<providers::PublicExternalProviderConfig, String> {
    let pool = pool_for(&db);
    let validated_id = providers::validate_provider_name(&provider_id)?;
    let existing = providers::load_external_provider_by_id(&pool, &validated_id)
        .await
        .unwrap_or(None)
        .unwrap_or_default();

    let resolved_key = match api_key {
        Some(key) => key,
        None => existing.api_key,
    };

    let config = providers::ExternalProviderConfig {
        provider_id: validated_id,
        base_url,
        api_key: resolved_key,
        model: model.unwrap_or(existing.model),
    };

    let saved = providers::upsert_external_provider(&pool, &config).await?;
    state.invalidate_external_providers_fingerprint();
    refresh_external_provider(&pool, &state).await;

    Ok(providers::PublicExternalProviderConfig::from(&saved))
}

/// Remove a named external OpenAI-compatible provider.
#[tauri::command]
pub async fn delete_external_provider(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
    provider_id: String,
) -> Result<(), String> {
    let pool = pool_for(&db);
    providers::delete_external_provider(&pool, &provider_id).await?;
    state.invalidate_external_providers_fingerprint();
    refresh_external_provider(&pool, &state).await;
    Ok(())
}

/// Get the external provider config, without the API key.
#[tauri::command]
pub async fn get_external_provider(
    db: tauri::State<'_, DbState>,
) -> Result<PublicExternalProviderConfig, String> {
    let pool = pool_for(&db);
    let config = providers::load_external_provider(&pool).await?;
    Ok(PublicExternalProviderConfig::from(&config))
}

/// Save the external provider config.
///
/// An absent or empty API key keeps the one already stored, so the settings
/// form can show a masked field without the user having to retype the key.
/// Passing an empty key explicitly — as the "clear" button does — removes it.
#[tauri::command]
pub async fn set_external_provider(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
    base_url: String,
    api_key: Option<String>,
    model: Option<String>,
) -> Result<PublicExternalProviderConfig, String> {
    let pool = pool_for(&db);
    let existing = providers::load_external_provider(&pool)
        .await
        .unwrap_or_default();

    let key = match api_key {
        Some(value) if value.trim().is_empty() => String::new(),
        Some(value) => value.trim().to_string(),
        None => existing.api_key.clone(),
    };

    let config = ExternalProviderConfig {
        provider_id: providers::EXTERNAL_PROVIDER_ID.to_string(),
        base_url: base_url.trim().to_string(),
        api_key: key,
        model: model.unwrap_or_default(),
    };

    providers::save_external_provider(&pool, &config).await?;
    refresh_external_provider(&pool, &state).await;

    Ok(PublicExternalProviderConfig::from(&config))
}

/// Remove the external provider config.
#[tauri::command]
pub async fn clear_external_provider(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
) -> Result<(), String> {
    let pool = pool_for(&db);
    providers::clear_external_provider(&pool).await?;
    refresh_external_provider(&pool, &state).await;
    Ok(())
}

/// A model the agent can be run against.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModel {
    /// The id of the model, as the provider names it.
    pub id: String,
    /// The provider that serves it.
    pub provider: String,
    /// The label shown in the model dropdown.
    pub label: String,
}

/// Sort the models for the dropdown: the local ones first, then alphabetical.
///
/// The local group leads because the local service is the one that is always
/// there: a user who has pulled a model expects to find it at the top of the
/// list rather than somewhere in the middle. The order within a group is
/// alphabetical so the list does not shuffle every time the models are
/// refreshed.
pub fn sort_agent_models(models: &mut [AgentModel]) {
    let provider_tier = |provider: &str| -> u8 {
        if provider == "ollama" {
            0
        } else if provider == crate::colibri::COLIBRI_PROVIDER_ID {
            1
        } else {
            2
        }
    };

    models.sort_by(|left, right| {
        provider_tier(&left.provider)
            .cmp(&provider_tier(&right.provider))
            .then_with(|| left.provider.cmp(&right.provider))
            .then_with(|| left.label.to_lowercase().cmp(&right.label.to_lowercase()))
    });
}

/// List the models the agent can be run against.
///
/// Both providers are listed when both are available: the local Ollama
/// service and the external API the user configured. A provider that cannot
/// be reached is skipped rather than failing the whole list — the user
/// should still be able to pick a local model while the external server is
/// down.
#[tauri::command]
pub async fn list_agent_models(
    db: tauri::State<'_, DbState>,
    state: tauri::State<'_, AgentState>,
) -> Result<Vec<AgentModel>, String> {
    let pool = pool_for(&db);
    refresh_external_provider(&pool, &state).await;

    let timeout_dur = std::time::Duration::from_millis(3200);
    let mut tasks = Vec::new();

    // Probe local Ollama and all external providers concurrently so one slow
    // remote endpoint never blocks app startup or local model listing.
    let local_provider = std::sync::Arc::clone(&state.provider);
    tasks.push(tokio::spawn(async move {
        let mut out = Vec::new();
        if let Ok(Ok(local)) = tokio::time::timeout(timeout_dur, local_provider.list_models()).await
        {
            for id in local {
                out.push(AgentModel {
                    label: id.clone(),
                    id,
                    provider: "ollama".to_string(),
                });
            }
        }
        out
    }));

    if let Some(colibri_provider) = state.colibri_provider_snapshot() {
        let colibri_timeout = std::time::Duration::from_millis(900);
        tasks.push(tokio::spawn(async move {
            let mut out = Vec::new();
            if let Ok(Ok(local_moe)) =
                tokio::time::timeout(colibri_timeout, colibri_provider.list_models()).await
            {
                for id in local_moe {
                    out.push(AgentModel {
                        label: id.clone(),
                        id,
                        provider: crate::colibri::COLIBRI_PROVIDER_ID.to_string(),
                    });
                }
            }
            out
        }));
    }

    for (provider_id, external) in state.external_providers_snapshot() {
        tasks.push(tokio::spawn(async move {
            let mut out = Vec::new();
            if let Ok(Ok(remote)) = tokio::time::timeout(timeout_dur, external.list_models()).await
            {
                for id in remote {
                    out.push(AgentModel {
                        label: id.clone(),
                        id,
                        provider: provider_id.clone(),
                    });
                }
            }
            out
        }));
    }

    let mut models = Vec::new();
    for task in tasks {
        if let Ok(mut batch) = task.await {
            models.append(&mut batch);
        }
    }

    sort_agent_models(&mut models);
    Ok(models)
}

/// List the models the external server offers.
///
/// An unconfigured provider has nothing to ask, so an empty list is returned
/// rather than an error — the model dropdown simply stays as it was.
#[tauri::command]
pub async fn list_external_provider_models(
    db: tauri::State<'_, DbState>,
) -> Result<Vec<String>, String> {
    let pool = pool_for(&db);
    let config = providers::load_external_provider(&pool).await?;
    if !config.is_configured() {
        return Ok(Vec::new());
    }

    let provider = OpenAiProvider::with_base_url(&config.base_url, &config.api_key);
    match provider.list_models().await {
        Ok(models) => Ok(models),
        // A failure here must not empty the model list the user already has,
        // so the error is swallowed and an empty list returned.
        Err(_) => Ok(Vec::new()),
    }
}

/// Test the connection to the external server.
///
/// Returns the models the server offers when the connection works. The error
/// is the server's own message where there is one, so the user can tell a bad
/// key from an unreachable host.
#[tauri::command]
pub async fn test_external_provider(
    db: tauri::State<'_, DbState>,
    provider_id: Option<String>,
    base_url: Option<String>,
    api_key: Option<String>,
) -> Result<Vec<String>, String> {
    let pool = pool_for(&db);
    let stored = match provider_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(id) => providers::load_external_provider_by_id(&pool, id)
            .await
            .unwrap_or(None)
            .unwrap_or_default(),
        None => providers::load_external_provider(&pool)
            .await
            .unwrap_or_default(),
    };

    let base_url = base_url
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or(stored.base_url);

    if base_url.trim().is_empty() {
        return Err("Enter the address of your API first.".into());
    }

    let key = match api_key {
        Some(value) if value.trim().is_empty() => stored.api_key.clone(),
        Some(value) => value.trim().to_string(),
        None => stored.api_key.clone(),
    };

    let provider = OpenAiProvider::with_base_url(&base_url, &key);
    provider.list_models().await
}

/// Fork an existing agent session with a copy of its message history.
#[tauri::command]
pub async fn fork_agent_session(
    db: tauri::State<'_, DbState>,
    session_id: String,
) -> Result<AgentSession, String> {
    let pool = pool_for(&db);
    sessions::fork_session(&pool, session_id.trim()).await
}

/// Probe a model's capabilities using `AgentState`'s in-memory cache.
#[tauri::command]
pub async fn get_model_capabilities(
    state: tauri::State<'_, AgentState>,
    provider: String,
    model: String,
) -> Result<crate::providers::ModelCapabilities, String> {
    let backend = state.provider_for_id(&provider);
    Ok(backend.capabilities(&model).await)
}

/// Lightweight workspace file entry for the Inspector Files tab and `@file` mentions.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileEntry {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

/// List files in a workspace (bounded, skips heavy build/VCS directories).
#[tauri::command]
pub async fn list_workspace_files(
    workspace: String,
    limit: Option<usize>,
) -> Result<Vec<WorkspaceFileEntry>, String> {
    let root = PathBuf::from(workspace.trim());
    let resolved = Workspace::new(&root)?;
    let max_entries = limit.unwrap_or(500).min(2000);
    let root_path = resolved.root().to_path_buf();

    tauri::async_runtime::spawn_blocking(move || {
        const SKIP_DIRS: &[&str] = &[
            ".git",
            "node_modules",
            "target",
            "dist",
            "build",
            ".next",
            ".venv",
            "venv",
            "__pycache__",
            ".cache",
            "coverage",
        ];
        let mut results = Vec::new();
        let mut stack = vec![root_path.clone()];

        while let Some(dir) = stack.pop() {
            if results.len() >= max_entries {
                break;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut children: Vec<_> = entries.flatten().collect();
            children.sort_by_key(|e| e.file_name());

            for entry in children {
                if results.len() >= max_entries {
                    break;
                }
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_symlink() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                let path = entry.path();
                let rel = path
                    .strip_prefix(&root_path)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");

                if file_type.is_dir() {
                    if SKIP_DIRS.contains(&name.as_str()) {
                        continue;
                    }
                    stack.push(path);
                } else if file_type.is_file() {
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    results.push(WorkspaceFileEntry {
                        path: rel,
                        name,
                        is_dir: false,
                        size,
                    });
                }
            }
        }
        results.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(results)
    })
    .await
    .map_err(|error| format!("File listing failed: {error}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn validates_local_model_options_and_provider_specific_context() {
        let valid = LocalModelOptions {
            temperature: Some(0.7),
            context_length: Some(16_384),
            max_output_tokens: Some(2_048),
            keep_alive: Some("1h".into()),
        };
        assert!(validate_local_model_options("ollama", Some(valid.clone())).is_ok());
        assert!(
            validate_local_model_options("colibri", Some(valid))
                .expect_err("Colibri context must remain runtime-managed")
                .contains("runtime settings")
        );
        assert!(
            validate_local_model_options(
                "ollama",
                Some(LocalModelOptions {
                    temperature: Some(2.1),
                    ..LocalModelOptions::default()
                })
            )
            .expect_err("out-of-range temperature must be rejected")
            .contains("temperature")
        );
    }

    #[test]
    fn an_unknown_session_mode_falls_back_to_code() {
        assert_eq!(normalize_session_mode("chat"), "chat");
        assert_eq!(normalize_session_mode("CHAT"), "chat");
        assert_eq!(normalize_session_mode(" code "), "code");
        assert_eq!(normalize_session_mode("nonsense"), "code");
        assert_eq!(normalize_session_mode(""), "code");
    }

    #[test]
    fn cancelling_a_turn_releases_only_that_turn_s_approvals() {
        // Releasing every pending approval would silently refuse another
        // turn's command, as if the user had rejected it. The user did not.
        let state = AgentState::default();

        let (tx_cancelled, rx_cancelled) = mpsc::channel::<bool>();
        let (tx_other, rx_other) = mpsc::channel::<bool>();
        {
            let mut pending = state.pending_approvals.lock().unwrap();
            pending.insert((1, "call_a".to_string()), tx_cancelled);
            pending.insert((2, "call_b".to_string()), tx_other);
        }

        release_approvals_for(&state, 1);

        // The cancelled turn's approval was rejected, so its loop unblocks.
        assert!(!rx_cancelled.recv().unwrap());
        // The other turn's approval is untouched, and still waiting for the
        // user.
        assert!(rx_other.try_recv().is_err());
        assert_eq!(state.pending_approvals.lock().unwrap().len(), 1);
    }

    #[test]
    fn an_approval_is_answered_by_its_own_request_id() {
        // The map is keyed by the turn that asked, so an answer for one turn
        // cannot accidentally resolve another's card.
        let state = AgentState::default();

        let (tx_first, rx_first) = mpsc::channel::<bool>();
        let (tx_second, rx_second) = mpsc::channel::<bool>();
        {
            let mut pending = state.pending_approvals.lock().unwrap();
            pending.insert((1, "call".to_string()), tx_first);
            pending.insert((2, "call".to_string()), tx_second);
        }

        let sender = {
            let mut pending = state.pending_approvals.lock().unwrap();
            pending
                .remove(&(1, "call".to_string()))
                .expect("the approval")
        };

        sender.send(true).unwrap();
        assert!(rx_first.recv().unwrap());
        assert!(rx_second.try_recv().is_err());
    }

    #[test]
    fn cancelling_a_turn_that_is_not_running_is_harmless() {
        // The stop button can be pressed after the turn has already ended.
        let state = AgentState::default();
        release_approvals_for(&state, 42);
        assert!(state.pending_approvals.lock().unwrap().is_empty());
    }

    /// A model in the dropdown, for the sorting tests.
    fn model(id: &str, provider: &str) -> AgentModel {
        AgentModel {
            label: id.to_string(),
            id: id.to_string(),
            provider: provider.to_string(),
        }
    }

    #[test]
    fn the_local_models_come_before_the_external_ones() {
        // The local service is the one that is always there, so a model the
        // user pulled belongs at the top of the list.
        let mut models = vec![
            model("gpt-4o", "external"),
            model("glm-5.3", "colibri"),
            model("llama3", "ollama"),
            model("qwen2.5", "external"),
            model("mistral", "ollama"),
        ];

        sort_agent_models(&mut models);

        let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["llama3", "mistral", "glm-5.3", "gpt-4o", "qwen2.5"]
        );
    }

    #[test]
    fn the_models_within_a_provider_are_alphabetical() {
        // The list is refreshed often, and an unsorted list would shuffle
        // every time.
        let mut models = vec![
            model("qwen2.5", "ollama"),
            model("llama3", "ollama"),
            model("gemma3", "ollama"),
        ];

        sort_agent_models(&mut models);

        let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, vec!["gemma3", "llama3", "qwen2.5"]);
    }

    #[test]
    fn the_sorting_ignores_the_case_of_the_model_names() {
        // A model named `Zebra` and one named `apple` are ordered by their
        // names as a person would read them, not by their bytes.
        let mut models = vec![model("apple", "ollama"), model("Zebra", "ollama")];

        sort_agent_models(&mut models);

        let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(labels, vec!["apple", "Zebra"]);
    }
}
