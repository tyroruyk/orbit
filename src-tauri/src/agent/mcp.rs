//! Model Context Protocol (MCP) client & server manager.
//!
//! Supports both **stdio** (local subprocesses over JSON-RPC 2.0 stdin/stdout)
//! and **Streamable HTTP / SSE** remote MCP servers.
//!
//! Discovery roots (lowest to highest priority; later entries with the same
//! server `name` override earlier ones):
//! 1. `~/.orbit/mcp.json`       (ORBIT global)
//! 2. `<ws>/.mcp.json`          (Claude Code workspace compatibility)
//! 3. `<ws>/.orbit/mcp.json`    (ORBIT workspace)

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::SqlitePool;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Mutex, OnceCell};

use super::tools::ToolOutcome;

const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
const INIT_TIMEOUT: Duration = Duration::from_secs(20);
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_TOOL_OUTPUT_CHARS: usize = 32_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum McpScope {
    Global,
    Workspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum McpSource {
    Orbit,
    Claude,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum McpTransport {
    Stdio,
    Http,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum McpConnectionStatus {
    Disconnected,
    Connected,
    Error,
}

/// Raw server entry inside `mcp.json` under `"mcpServers": { "<name>": { ... } }`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct McpServerFileEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpConfigFile {
    #[serde(default)]
    mcp_servers: BTreeMap<String, McpServerFileEntry>,
}

/// Summary of a single tool exposed by an MCP server.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolSummary {
    /// Original tool name on the MCP server.
    pub name: String,
    /// Namespaced tool name exposed to the model (`mcp__<server>__<tool>`).
    pub exposed_name: String,
    pub description: String,
    pub input_schema: Value,
}

/// Full server info returned to the Settings UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerInfo {
    /// Stable key for enable/disable toggles (e.g. `global:orbit:filesystem`).
    pub key: String,
    pub name: String,
    pub scope: McpScope,
    pub source: McpSource,
    pub transport: McpTransport,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub url: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub config_path: String,
    pub enabled: bool,
    pub removable: bool,
    pub status: McpConnectionStatus,
    pub error: Option<String>,
    pub tools: Vec<McpToolSummary>,
}

/// Input payload when adding or editing an MCP server from Settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertMcpServerInput {
    pub name: String,
    pub scope: McpScope,
    pub transport: McpTransport,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

/// Validate a server name (letters, digits, `-`, `_`, 1–64 chars).
pub fn validate_server_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("Server name must be 1–64 characters.".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(
            "Server name may only contain letters, digits, hyphens (-), and underscores (_)."
                .to_string(),
        );
    }
    Ok(trimmed.to_string())
}

fn sanitize_tool_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "tool".to_string()
    } else {
        out
    }
}

const MAX_EXPOSED_TOOL_NAME_LEN: usize = 64;

fn fnv1a_32(input: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for b in input.as_bytes() {
        hash ^= u32::from(*b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

pub fn format_mcp_tool_name(server_name: &str, tool_name: &str) -> String {
    let raw = format!(
        "mcp__{}__{}",
        sanitize_tool_segment(server_name),
        sanitize_tool_segment(tool_name)
    );
    if raw.len() <= MAX_EXPOSED_TOOL_NAME_LEN {
        return raw;
    }
    // OpenAI-compatible APIs reject function names longer than 64 characters.
    // Truncate to 55 chars + "_" + 8-char deterministic hash = 64 chars total.
    let prefix: String = raw.chars().take(55).collect();
    format!("{prefix}_{:08x}", fnv1a_32(&raw))
}

pub fn is_mcp_tool_name(name: &str) -> bool {
    name.starts_with("mcp__")
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

pub fn global_orbit_mcp_path() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".orbit").join("mcp.json"))
}

pub fn workspace_claude_mcp_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join(".mcp.json")
}

pub fn workspace_orbit_mcp_path(workspace_root: &Path) -> PathBuf {
    workspace_root.join(".orbit").join("mcp.json")
}

fn server_key(scope: McpScope, source: McpSource, name: &str) -> String {
    let scope_str = match scope {
        McpScope::Global => "global",
        McpScope::Workspace => "workspace",
    };
    let source_str = match source {
        McpSource::Orbit => "orbit",
        McpSource::Claude => "claude",
    };
    format!("{scope_str}:{source_str}:{name}")
}

fn read_config_file(path: &Path) -> McpConfigFile {
    let Ok(text) = fs::read_to_string(path) else {
        return McpConfigFile::default();
    };
    serde_json::from_str::<McpConfigFile>(&text).unwrap_or_default()
}

fn write_config_file(path: &Path, cfg: &McpConfigFile) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("Failed to serialize MCP config: {e}"))?;
    fs::write(path, format!("{json}\n"))
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))
}

fn entry_transport(entry: &McpServerFileEntry) -> Option<McpTransport> {
    if entry
        .url
        .as_deref()
        .map(|u| !u.trim().is_empty())
        .unwrap_or(false)
    {
        Some(McpTransport::Http)
    } else if entry
        .command
        .as_deref()
        .map(|c| !c.trim().is_empty())
        .unwrap_or(false)
    {
        Some(McpTransport::Stdio)
    } else {
        None
    }
}

#[derive(Debug, Clone)]
struct DiscoveredServer {
    key: String,
    name: String,
    scope: McpScope,
    source: McpSource,
    transport: McpTransport,
    entry: McpServerFileEntry,
    config_path: PathBuf,
    enabled: bool,
    removable: bool,
}

fn discover_servers(
    workspace_root: Option<&Path>,
    disabled_keys: &HashSet<String>,
) -> Vec<DiscoveredServer> {
    let mut by_name: BTreeMap<String, DiscoveredServer> = BTreeMap::new();

    let mut roots: Vec<(PathBuf, McpScope, McpSource, bool)> = Vec::new();
    if let Some(global) = global_orbit_mcp_path() {
        roots.push((global, McpScope::Global, McpSource::Orbit, true));
    }
    if let Some(ws) = workspace_root {
        roots.push((
            workspace_claude_mcp_path(ws),
            McpScope::Workspace,
            McpSource::Claude,
            false,
        ));
        roots.push((
            workspace_orbit_mcp_path(ws),
            McpScope::Workspace,
            McpSource::Orbit,
            true,
        ));
    }

    for (path, scope, source, removable) in roots {
        let cfg = read_config_file(&path);
        for (name, entry) in cfg.mcp_servers {
            let Some(transport) = entry_transport(&entry) else {
                continue;
            };
            let key = server_key(scope, source, &name);
            let enabled = !disabled_keys.contains(&key);
            by_name.insert(
                name.clone(),
                DiscoveredServer {
                    key,
                    name,
                    scope,
                    source,
                    transport,
                    entry,
                    config_path: path.clone(),
                    enabled,
                    removable,
                },
            );
        }
    }

    by_name.into_values().collect()
}

/* -------------------------------------------------------------------------- */
/* SQLite persistence for disabled MCP servers                                */
/* -------------------------------------------------------------------------- */

async fn ensure_disabled_table(pool: &SqlitePool) -> Result<(), String> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS agent_disabled_mcp_servers ( \
             server_key TEXT PRIMARY KEY, \
             disabled_at INTEGER NOT NULL \
         )",
    )
    .execute(pool)
    .await
    .map_err(|e| format!("Failed to initialise agent_disabled_mcp_servers: {e}"))?;
    Ok(())
}

pub async fn load_disabled_servers(pool: &SqlitePool) -> HashSet<String> {
    if ensure_disabled_table(pool).await.is_err() {
        return HashSet::new();
    }
    let rows: Vec<(String,)> = sqlx::query_as("SELECT server_key FROM agent_disabled_mcp_servers")
        .fetch_all(pool)
        .await
        .unwrap_or_default();
    rows.into_iter().map(|(k,)| k).collect()
}

pub async fn set_server_enabled(
    pool: &SqlitePool,
    server_key: &str,
    enabled: bool,
) -> Result<(), String> {
    ensure_disabled_table(pool).await?;
    if enabled {
        sqlx::query("DELETE FROM agent_disabled_mcp_servers WHERE server_key = ?")
            .bind(server_key)
            .execute(pool)
            .await
            .map_err(|e| format!("Failed to enable MCP server: {e}"))?;
    } else {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        sqlx::query(
            "INSERT OR REPLACE INTO agent_disabled_mcp_servers (server_key, disabled_at) VALUES (?, ?)",
        )
        .bind(server_key)
        .bind(now)
        .execute(pool)
        .await
        .map_err(|e| format!("Failed to disable MCP server: {e}"))?;
    }
    Ok(())
}

/* -------------------------------------------------------------------------- */
/* Executable & PATH Resolution for GUI-spawned Stdio MCP Servers             */
/* -------------------------------------------------------------------------- */

static ENRICHED_PATH: OnceCell<OsString> = OnceCell::const_new();

fn expand_tilde(raw: &str) -> PathBuf {
    if raw == "~"
        && let Some(home) = home_dir()
    {
        return home;
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home_dir()
    {
        return home.join(rest);
    }
    #[cfg(windows)]
    if let Some(rest) = raw.strip_prefix("~\\")
        && let Some(home) = home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

#[cfg(unix)]
async fn read_login_shell_path() -> Option<OsString> {
    let shell = std::env::var("SHELL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                "/bin/zsh".to_string()
            } else {
                "/bin/sh".to_string()
            }
        });

    let mut cmd = Command::new(&shell);
    crate::tokio_command_no_window(&mut cmd);
    cmd.args(["-lc", r#"printf "%s" "$PATH""#])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let output = tokio::time::timeout(Duration::from_secs(3), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if raw.is_empty() {
        None
    } else {
        Some(OsString::from(raw))
    }
}

fn push_unique_paths(dest: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, raw: &OsStr) {
    for dir in std::env::split_paths(raw) {
        if !dir.as_os_str().is_empty() && seen.insert(dir.clone()) {
            dest.push(dir);
        }
    }
}

fn push_existing_dir(dest: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, dir: PathBuf) {
    if dir.is_dir() && seen.insert(dir.clone()) {
        dest.push(dir);
    }
}

async fn build_enriched_path() -> OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    #[cfg(unix)]
    if let Some(shell_path) = read_login_shell_path().await {
        push_unique_paths(&mut dirs, &mut seen, &shell_path);
    }

    if let Some(current_path) = std::env::var_os("PATH") {
        push_unique_paths(&mut dirs, &mut seen, &current_path);
    }

    #[cfg(unix)]
    {
        if let Some(home) = home_dir() {
            for rel in [
                ".local/bin",
                ".cargo/bin",
                ".volta/bin",
                ".bun/bin",
                ".deno/bin",
                ".fnm/current/bin",
                ".asdf/shims",
                ".mise/shims",
                ".local/share/mise/shims",
                ".pyenv/shims",
                "go/bin",
            ] {
                push_existing_dir(&mut dirs, &mut seen, home.join(rel));
            }
            let nvm_nodes = home.join(".nvm/versions/node");
            if let Ok(entries) = fs::read_dir(&nvm_nodes) {
                let mut versions: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                versions.sort();
                if let Some(latest) = versions.pop() {
                    push_existing_dir(&mut dirs, &mut seen, latest.join("bin"));
                }
            }
        }
        for sys in [
            "/opt/homebrew/bin",
            "/opt/homebrew/sbin",
            "/usr/local/bin",
            "/usr/local/sbin",
            "/usr/bin",
            "/bin",
            "/usr/sbin",
            "/sbin",
        ] {
            push_existing_dir(&mut dirs, &mut seen, PathBuf::from(sys));
        }
    }

    #[cfg(windows)]
    {
        if let Some(home) = home_dir() {
            for rel in [
                r".local\bin",
                r".cargo\bin",
                r"AppData\Local\Programs\uv",
                r"AppData\Roaming\npm",
            ] {
                push_existing_dir(&mut dirs, &mut seen, home.join(rel));
            }
        }
    }

    std::env::join_paths(&dirs).unwrap_or_else(|_| std::env::var_os("PATH").unwrap_or_default())
}

async fn resolve_enriched_path() -> &'static OsString {
    ENRICHED_PATH.get_or_init(build_enriched_path).await
}

fn merge_env_path(entry_env: &BTreeMap<String, String>, base_path: &OsStr) -> OsString {
    let custom = entry_env.iter().find_map(|(k, v)| {
        let is_path = if cfg!(windows) {
            k.eq_ignore_ascii_case("PATH")
        } else {
            k == "PATH"
        };
        if is_path && !v.trim().is_empty() {
            Some(OsStr::new(v.as_str()))
        } else {
            None
        }
    });
    let Some(custom_path) = custom else {
        return base_path.to_os_string();
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    push_unique_paths(&mut dirs, &mut seen, custom_path);
    push_unique_paths(&mut dirs, &mut seen, base_path);
    std::env::join_paths(&dirs).unwrap_or_else(|_| custom_path.to_os_string())
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn resolve_command_path(command: &str, search_path: &OsStr) -> PathBuf {
    let expanded = expand_tilde(command);
    if expanded.is_absolute() || expanded.components().count() > 1 {
        return expanded;
    }

    #[cfg(windows)]
    let exts: Vec<String> = if expanded.extension().is_some() {
        vec![String::new()]
    } else {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_string())
            .split(';')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    };

    for dir in std::env::split_paths(search_path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        #[cfg(windows)]
        {
            for ext in &exts {
                let candidate = if ext.is_empty() {
                    dir.join(&expanded)
                } else {
                    dir.join(format!("{}{}", expanded.to_string_lossy(), ext))
                };
                if is_executable_file(&candidate) {
                    return candidate;
                }
            }
        }
        #[cfg(not(windows))]
        {
            let candidate = dir.join(&expanded);
            if is_executable_file(&candidate) {
                return candidate;
            }
        }
    }

    expanded
}

/* -------------------------------------------------------------------------- */
/* Stdio & HTTP JSON-RPC 2.0 Transports                                       */
/* -------------------------------------------------------------------------- */

struct StdioConnection {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr_buf: Arc<Mutex<String>>,
    next_id: u64,
}

impl StdioConnection {
    async fn spawn(entry: &McpServerFileEntry, cwd: Option<&Path>) -> Result<Self, String> {
        let command = entry
            .command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "MCP stdio server is missing a command.".to_string())?;

        let base_path = resolve_enriched_path().await;
        let effective_path = merge_env_path(&entry.env, base_path);
        let resolved_command = resolve_command_path(command, &effective_path);

        let mut cmd = Command::new(&resolved_command);
        crate::tokio_command_no_window(&mut cmd);
        cmd.args(&entry.args)
            .envs(&entry.env)
            .env("PATH", &effective_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(entry_cwd) = entry
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            cmd.current_dir(expand_tilde(entry_cwd));
        } else if let Some(dir) = cwd {
            cmd.current_dir(dir);
        }

        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                format!(
                    "Failed to spawn MCP command '{command}': {e}. \
                     Ensure '{command}' is installed or specify its full path in MCP settings."
                )
            } else {
                format!("Failed to spawn MCP command '{command}': {e}")
            }
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Failed to open MCP process stdin.".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to open MCP process stdout.".to_string())?;
        let stderr = child.stderr.take();
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        if let Some(err_stream) = stderr {
            let buf_clone = Arc::clone(&stderr_buf);
            tokio::spawn(async move {
                let mut reader = BufReader::new(err_stream);
                let mut line = String::new();
                while let Ok(n) = reader.read_line(&mut line).await {
                    if n == 0 {
                        break;
                    }
                    let mut guard = buf_clone.lock().await;
                    if guard.len() < 2048 {
                        guard.push_str(&line);
                    }
                    line.clear();
                }
            });
        }

        let mut conn = Self {
            _child: child,
            stdin,
            stdout: BufReader::new(stdout),
            stderr_buf,
            next_id: 1,
        };
        conn.initialize().await?;
        Ok(conn)
    }

    async fn send_line(&mut self, payload: &Value) -> Result<(), String> {
        let mut line = serde_json::to_string(payload)
            .map_err(|e| format!("Failed to serialize JSON-RPC message: {e}"))?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("Failed to write to MCP server stdin: {e}"))?;
        self.stdin
            .flush()
            .await
            .map_err(|e| format!("Failed to flush MCP server stdin: {e}"))?;
        Ok(())
    }

    async fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;

        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.send_line(&req).await?;

        let read_fut = async {
            let mut line = String::new();
            loop {
                line.clear();
                let bytes = self
                    .stdout
                    .read_line(&mut line)
                    .await
                    .map_err(|e| format!("Failed reading MCP server stdout: {e}"))?;
                if bytes == 0 {
                    let stderr_text = self.stderr_buf.lock().await.trim().to_string();
                    if stderr_text.is_empty() {
                        return Err("MCP server closed stdout unexpectedly.".to_string());
                    }
                    return Err(format!(
                        "MCP server closed stdout unexpectedly: {}",
                        stderr_text.chars().take(400).collect::<String>()
                    ));
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                    // Ignore non-JSON log lines that some servers print to stdout.
                    continue;
                };
                if msg.get("id").and_then(|v| v.as_u64()) == Some(id) {
                    if let Some(err) = msg.get("error") {
                        let msg_str = err
                            .get("message")
                            .and_then(|v| v.as_str())
                            .unwrap_or("MCP server returned an error");
                        return Err(format!("MCP error ({method}): {msg_str}"));
                    }
                    return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                }
            }
        };

        tokio::time::timeout(timeout, read_fut).await.map_err(|_| {
            format!(
                "MCP request '{method}' timed out after {}s.",
                timeout.as_secs()
            )
        })?
    }

    async fn initialize(&mut self) -> Result<(), String> {
        let _ = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {
                        "name": "orbit",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
                INIT_TIMEOUT,
            )
            .await?;

        let notif = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
        });
        self.send_line(&notif).await?;
        Ok(())
    }
}

struct HttpConnection {
    client: reqwest::Client,
    url: String,
    headers: BTreeMap<String, String>,
    session_id: Option<String>,
    next_id: u64,
}

impl HttpConnection {
    async fn connect(entry: &McpServerFileEntry) -> Result<Self, String> {
        let url = entry
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "MCP HTTP server is missing a URL.".to_string())?
            .to_string();

        let client = reqwest::Client::builder()
            .timeout(CALL_TIMEOUT)
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

        let mut conn = Self {
            client,
            url,
            headers: entry.headers.clone(),
            session_id: None,
            next_id: 1,
        };
        conn.initialize().await?;
        Ok(conn)
    }

    async fn post_json_rpc(
        &mut self,
        payload: &Value,
        timeout: Duration,
    ) -> Result<Option<Value>, String> {
        let mut req = self
            .client
            .post(&self.url)
            .timeout(timeout)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream");

        if let Some(ref sid) = self.session_id {
            req = req.header("Mcp-Session-Id", sid);
        }
        for (k, v) in &self.headers {
            req = req.header(k, v);
        }

        let resp = req
            .json(payload)
            .send()
            .await
            .map_err(|e| format!("MCP HTTP request failed: {e}"))?;

        if let Some(sid) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            self.session_id = Some(sid.to_string());
        }

        let status = resp.status();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_lowercase();

        let body = resp
            .text()
            .await
            .map_err(|e| format!("Failed to read MCP HTTP response: {e}"))?;

        if !status.is_success() {
            return Err(format!(
                "MCP HTTP server returned {}: {}",
                status,
                body.chars().take(300).collect::<String>()
            ));
        }

        if body.trim().is_empty() {
            return Ok(None);
        }

        if content_type.contains("text/event-stream") {
            let parsed = parse_sse_json_rpc(&body)?;
            Ok(Some(parsed))
        } else {
            let parsed: Value = serde_json::from_str(&body)
                .map_err(|e| format!("Invalid JSON from MCP HTTP server: {e}"))?;
            Ok(Some(parsed))
        }
    }

    async fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;

        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        let msg = self
            .post_json_rpc(&req, timeout)
            .await?
            .ok_or_else(|| format!("MCP HTTP server returned empty response for '{method}'."))?;

        if let Some(err) = msg.get("error") {
            let msg_str = err
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("MCP server returned an error");
            return Err(format!("MCP error ({method}): {msg_str}"));
        }
        Ok(msg.get("result").cloned().unwrap_or(Value::Null))
    }

    async fn initialize(&mut self) -> Result<(), String> {
        let _ = self
            .request(
                "initialize",
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": {
                        "name": "orbit",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }),
                INIT_TIMEOUT,
            )
            .await?;

        let notif = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
        });
        let _ = self.post_json_rpc(&notif, INIT_TIMEOUT).await;
        Ok(())
    }
}

fn parse_sse_json_rpc(body: &str) -> Result<Value, String> {
    let mut last_valid: Option<Value> = None;
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(data) = trimmed.strip_prefix("data:") {
            let data = data.trim();
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(data) {
                last_valid = Some(val);
            }
        }
    }
    last_valid.ok_or_else(|| "No JSON-RPC payload found in MCP SSE stream.".to_string())
}

enum ActiveTransport {
    Stdio(StdioConnection),
    Http(HttpConnection),
}

impl ActiveTransport {
    async fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        match self {
            Self::Stdio(conn) => conn.request(method, params, timeout).await,
            Self::Http(conn) => conn.request(method, params, timeout).await,
        }
    }
}

struct CachedServer {
    fingerprint: String,
    transport: Option<Arc<Mutex<ActiveTransport>>>,
    status: McpConnectionStatus,
    error: Option<String>,
    tools: Vec<McpToolSummary>,
}

fn entry_fingerprint(entry: &McpServerFileEntry) -> String {
    serde_json::to_string(entry).unwrap_or_default()
}

/// Runtime manager for MCP server connections and tool routing.
#[derive(Default)]
pub struct McpManager {
    servers: Mutex<HashMap<String, CachedServer>>,
    /// Maps `mcp__<server>__<tool>` -> `(server_key, original_tool_name)`.
    tool_routes: Mutex<HashMap<String, (String, String)>>,
}

impl McpManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Disconnect a server by key (if currently cached).
    pub async fn disconnect(&self, server_key: &str) {
        let mut guard = self.servers.lock().await;
        guard.remove(server_key);
    }

    /// Connect (or reuse an existing connection) to a discovered server and fetch its tools.
    async fn ensure_connected(
        &self,
        server: &DiscoveredServer,
        workspace_root: Option<&Path>,
        force_reconnect: bool,
    ) -> (McpConnectionStatus, Option<String>, Vec<McpToolSummary>) {
        let fp = entry_fingerprint(&server.entry);
        if !force_reconnect {
            let guard = self.servers.lock().await;
            if let Some(cached) = guard.get(&server.key)
                && cached.fingerprint == fp
                && cached.status == McpConnectionStatus::Connected
                && cached.transport.is_some()
            {
                return (cached.status, cached.error.clone(), cached.tools.clone());
            }
        }

        let transport_res = match server.transport {
            McpTransport::Stdio => StdioConnection::spawn(&server.entry, workspace_root)
                .await
                .map(ActiveTransport::Stdio),
            McpTransport::Http => HttpConnection::connect(&server.entry)
                .await
                .map(ActiveTransport::Http),
        };

        let mut transport = match transport_res {
            Ok(t) => t,
            Err(err) => {
                let mut guard = self.servers.lock().await;
                guard.insert(
                    server.key.clone(),
                    CachedServer {
                        fingerprint: fp,
                        transport: None,
                        status: McpConnectionStatus::Error,
                        error: Some(err.clone()),
                        tools: Vec::new(),
                    },
                );
                return (McpConnectionStatus::Error, Some(err), Vec::new());
            }
        };

        let tools_res = transport
            .request("tools/list", json!({}), INIT_TIMEOUT)
            .await;

        let tools = match tools_res {
            Ok(val) => parse_tools_list(&server.name, &val),
            Err(err) => {
                let mut guard = self.servers.lock().await;
                guard.insert(
                    server.key.clone(),
                    CachedServer {
                        fingerprint: fp,
                        transport: None,
                        status: McpConnectionStatus::Error,
                        error: Some(err.clone()),
                        tools: Vec::new(),
                    },
                );
                return (McpConnectionStatus::Error, Some(err), Vec::new());
            }
        };

        {
            let mut routes = self.tool_routes.lock().await;
            for tool in &tools {
                routes.insert(
                    tool.exposed_name.clone(),
                    (server.key.clone(), tool.name.clone()),
                );
            }
        }

        {
            let mut guard = self.servers.lock().await;
            guard.insert(
                server.key.clone(),
                CachedServer {
                    fingerprint: fp,
                    transport: Some(Arc::new(Mutex::new(transport))),
                    status: McpConnectionStatus::Connected,
                    error: None,
                    tools: tools.clone(),
                },
            );
        }

        (McpConnectionStatus::Connected, None, tools)
    }

    /// List all discovered MCP servers with their current connection status.
    pub async fn list_servers(
        &self,
        pool: &SqlitePool,
        workspace_root: Option<&Path>,
    ) -> Vec<McpServerInfo> {
        let disabled = load_disabled_servers(pool).await;
        let discovered = discover_servers(workspace_root, &disabled);
        let guard = self.servers.lock().await;

        discovered
            .into_iter()
            .map(|s| {
                let (status, error, tools) = if !s.enabled {
                    (McpConnectionStatus::Disconnected, None, Vec::new())
                } else if let Some(cached) = guard.get(&s.key)
                    && cached.fingerprint == entry_fingerprint(&s.entry)
                {
                    (cached.status, cached.error.clone(), cached.tools.clone())
                } else {
                    (McpConnectionStatus::Disconnected, None, Vec::new())
                };

                McpServerInfo {
                    key: s.key,
                    name: s.name,
                    scope: s.scope,
                    source: s.source,
                    transport: s.transport,
                    command: s.entry.command,
                    args: s.entry.args,
                    env: s.entry.env,
                    url: s.entry.url,
                    headers: s.entry.headers,
                    config_path: s.config_path.display().to_string(),
                    enabled: s.enabled,
                    removable: s.removable,
                    status,
                    error,
                    tools,
                }
            })
            .collect()
    }

    /// Connect (or reconnect) a specific server by key and return its updated info.
    pub async fn test_server(
        &self,
        pool: &SqlitePool,
        workspace_root: Option<&Path>,
        server_key: &str,
    ) -> Result<McpServerInfo, String> {
        let disabled = load_disabled_servers(pool).await;
        let discovered = discover_servers(workspace_root, &disabled);
        let server = discovered
            .into_iter()
            .find(|s| s.key == server_key)
            .ok_or_else(|| format!("MCP server '{server_key}' not found."))?;

        let (status, error, tools) = self.ensure_connected(&server, workspace_root, true).await;

        Ok(McpServerInfo {
            key: server.key,
            name: server.name,
            scope: server.scope,
            source: server.source,
            transport: server.transport,
            command: server.entry.command,
            args: server.entry.args,
            env: server.entry.env,
            url: server.entry.url,
            headers: server.entry.headers,
            config_path: server.config_path.display().to_string(),
            enabled: server.enabled,
            removable: server.removable,
            status,
            error,
            tools,
        })
    }

    /// Collect OpenAI-format tool definitions from all enabled MCP servers.
    ///
    /// Best-effort: if an individual server fails to connect, its error is
    /// recorded in `McpManager` and the remaining servers still load.
    pub async fn tool_definitions_for_workspace(
        &self,
        pool: &SqlitePool,
        workspace_root: Option<&Path>,
    ) -> Vec<Value> {
        let disabled = load_disabled_servers(pool).await;
        let discovered = discover_servers(workspace_root, &disabled);
        let mut defs = Vec::new();

        for server in discovered {
            if !server.enabled {
                continue;
            }
            let (status, _err, tools) = self.ensure_connected(&server, workspace_root, false).await;
            if status != McpConnectionStatus::Connected {
                continue;
            }
            for tool in tools {
                defs.push(json!({
                    "type": "function",
                    "function": {
                        "name": tool.exposed_name,
                        "description": if tool.description.is_empty() {
                            format!("MCP tool '{}' from server '{}'", tool.name, server.name)
                        } else {
                            format!("[MCP: {}] {}", server.name, tool.description)
                        },
                        "parameters": sanitize_tool_schema(&tool.input_schema),
                    }
                }));
            }
        }

        defs
    }

    /// Execute a namespaced MCP tool call (`mcp__<server>__<tool>`).
    pub async fn call_tool(
        &self,
        exposed_name: &str,
        arguments: &Value,
    ) -> Result<ToolOutcome, String> {
        let (server_key, original_name) = {
            let routes = self.tool_routes.lock().await;
            routes
                .get(exposed_name)
                .cloned()
                .ok_or_else(|| format!("Unknown or disconnected MCP tool '{exposed_name}'."))?
        };

        let transport_arc = {
            let guard = self.servers.lock().await;
            guard
                .get(&server_key)
                .and_then(|c| c.transport.clone())
                .ok_or_else(|| format!("MCP server for '{exposed_name}' is not connected."))?
        };

        let result = {
            let mut transport = transport_arc.lock().await;
            transport
                .request(
                    "tools/call",
                    json!({
                        "name": original_name,
                        "arguments": if arguments.is_object() { arguments.clone() } else { json!({}) },
                    }),
                    CALL_TIMEOUT,
                )
                .await
        }?;

        let is_error = result
            .get("isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let text = format_mcp_call_result(&result);
        if is_error {
            return Err(if text.is_empty() {
                format!("MCP tool '{original_name}' returned an error.")
            } else {
                text
            });
        }

        let truncated = if text.chars().count() > MAX_TOOL_OUTPUT_CHARS {
            let head: String = text.chars().take(MAX_TOOL_OUTPUT_CHARS).collect();
            format!("{head}\n… [truncated]")
        } else {
            text
        };

        let ui_summary = truncated
            .lines()
            .next()
            .unwrap_or("Completed")
            .chars()
            .take(140)
            .collect::<String>();

        Ok(ToolOutcome {
            ui_result: if ui_summary.is_empty() {
                format!("MCP {original_name} completed")
            } else {
                ui_summary
            },
            content_for_model: truncated,
        })
    }
}

/// Normalize an MCP tool's JSON Schema into the strict subset accepted by
/// OpenAI-compatible chat-completions APIs (OpenAI, Gemini, Anthropic proxies,
/// DeepSeek, Qwen, Groq, vLLM, etc.).
///
/// Python/FastMCP servers (like `blender-mcp`) emit Pydantic schemas with
/// `anyOf` nullables, `$defs`/`$ref`, `title`, `default`, and `object` nodes
/// missing `properties`, which strict providers reject with `400 Bad Request`.
fn sanitize_tool_schema(schema: &Value) -> Value {
    let defs = schema
        .get("$defs")
        .or_else(|| schema.get("definitions"))
        .and_then(Value::as_object);

    let mut sanitized = sanitize_schema_node(schema, defs, 0);
    let Some(obj) = sanitized.as_object_mut() else {
        return json!({ "type": "object", "properties": {} });
    };
    obj.insert("type".to_string(), Value::String("object".to_string()));
    if !obj.get("properties").is_some_and(Value::is_object) {
        obj.insert("properties".to_string(), json!({}));
    }
    sanitized
}

fn resolve_local_ref<'a>(
    ref_str: &str,
    defs: Option<&'a serde_json::Map<String, Value>>,
) -> Option<&'a Value> {
    let defs = defs?;
    let key = ref_str
        .strip_prefix("#/$defs/")
        .or_else(|| ref_str.strip_prefix("#/definitions/"))?;
    defs.get(key)
}

fn is_null_branch(node: &Value) -> bool {
    node.get("type").and_then(Value::as_str) == Some("null")
}

fn sanitize_schema_node(
    node: &Value,
    defs: Option<&serde_json::Map<String, Value>>,
    depth: usize,
) -> Value {
    if depth > 12 {
        return json!({ "type": "string" });
    }
    let Some(obj) = node.as_object() else {
        return json!({ "type": "string" });
    };

    // Resolve local `$ref` pointers (e.g. `#/$defs/Vector3`).
    if let Some(ref_str) = obj.get("$ref").and_then(Value::as_str)
        && let Some(target) = resolve_local_ref(ref_str, defs)
    {
        let mut resolved = sanitize_schema_node(target, defs, depth + 1);
        if let Some(desc) = obj.get("description").and_then(Value::as_str)
            && !desc.is_empty()
            && let Some(res_obj) = resolved.as_object_mut()
        {
            res_obj
                .entry("description".to_string())
                .or_insert_with(|| Value::String(desc.to_string()));
        }
        return resolved;
    }

    // Flatten `anyOf` / `oneOf` (e.g. Pydantic's `Optional[T]` ->
    // `{"anyOf": [{"type": "string"}, {"type": "null"}]}`).
    if let Some(branches) = obj
        .get("anyOf")
        .or_else(|| obj.get("oneOf"))
        .and_then(Value::as_array)
    {
        let non_null: Vec<&Value> = branches.iter().filter(|b| !is_null_branch(b)).collect();
        let chosen = non_null.first().copied();
        let mut resolved = match chosen {
            Some(branch) => sanitize_schema_node(branch, defs, depth + 1),
            None => json!({ "type": "string" }),
        };
        if let Some(desc) = obj.get("description").and_then(Value::as_str)
            && !desc.is_empty()
            && let Some(res_obj) = resolved.as_object_mut()
        {
            res_obj.insert("description".to_string(), Value::String(desc.to_string()));
        }
        return resolved;
    }

    // Flatten `allOf` by merging sanitized branches into one object schema.
    if let Some(branches) = obj.get("allOf").and_then(Value::as_array)
        && !branches.is_empty()
    {
        if branches.len() == 1 {
            let mut resolved = sanitize_schema_node(&branches[0], defs, depth + 1);
            if let Some(desc) = obj.get("description").and_then(Value::as_str)
                && !desc.is_empty()
                && let Some(res_obj) = resolved.as_object_mut()
            {
                res_obj.insert("description".to_string(), Value::String(desc.to_string()));
            }
            return resolved;
        }
        let mut merged_props = serde_json::Map::new();
        let mut merged_req: Vec<String> = Vec::new();
        for branch in branches {
            let clean = sanitize_schema_node(branch, defs, depth + 1);
            if let Some(props) = clean.get("properties").and_then(Value::as_object) {
                for (k, v) in props {
                    merged_props.insert(k.clone(), v.clone());
                }
            }
            if let Some(req) = clean.get("required").and_then(Value::as_array) {
                for r in req.iter().filter_map(Value::as_str) {
                    if !merged_req.iter().any(|existing| existing == r) {
                        merged_req.push(r.to_string());
                    }
                }
            }
        }
        let mut out = serde_json::Map::new();
        out.insert("type".to_string(), Value::String("object".to_string()));
        if let Some(desc) = obj.get("description").and_then(Value::as_str)
            && !desc.is_empty()
        {
            out.insert("description".to_string(), Value::String(desc.to_string()));
        }
        out.insert("properties".to_string(), Value::Object(merged_props));
        if !merged_req.is_empty() {
            out.insert(
                "required".to_string(),
                Value::Array(merged_req.into_iter().map(Value::String).collect()),
            );
        }
        return Value::Object(out);
    }

    let mut out = serde_json::Map::new();

    // Normalize `type` (handles string, JSON Schema type array `["string","null"]`,
    // or missing `type` inferred from `properties` / `items` / `enum`).
    let resolved_type = match obj.get("type") {
        Some(Value::String(t)) if t != "null" => t.clone(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(Value::as_str)
            .find(|t| *t != "null")
            .unwrap_or("string")
            .to_string(),
        _ => {
            if obj.contains_key("properties") {
                "object".to_string()
            } else if obj.contains_key("items") {
                "array".to_string()
            } else if let Some(first_enum) = obj
                .get("enum")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
            {
                if first_enum.is_boolean() {
                    "boolean".to_string()
                } else if first_enum.is_i64() || first_enum.is_u64() {
                    "integer".to_string()
                } else if first_enum.is_number() {
                    "number".to_string()
                } else {
                    "string".to_string()
                }
            } else {
                "string".to_string()
            }
        }
    };
    out.insert("type".to_string(), Value::String(resolved_type.clone()));

    if let Some(desc) = obj.get("description").and_then(Value::as_str)
        && !desc.is_empty()
    {
        out.insert("description".to_string(), Value::String(desc.to_string()));
    }

    if let Some(enum_vals) = obj.get("enum").and_then(Value::as_array) {
        let non_null: Vec<Value> = enum_vals.iter().filter(|v| !v.is_null()).cloned().collect();
        if !non_null.is_empty() {
            out.insert("enum".to_string(), Value::Array(non_null));
        }
    } else if let Some(const_val) = obj.get("const")
        && !const_val.is_null()
    {
        out.insert("enum".to_string(), Value::Array(vec![const_val.clone()]));
    }

    if resolved_type == "object" {
        let mut clean_props = serde_json::Map::new();
        if let Some(props) = obj.get("properties").and_then(Value::as_object) {
            for (k, v) in props {
                clean_props.insert(k.clone(), sanitize_schema_node(v, defs, depth + 1));
            }
        }
        if let Some(req) = obj.get("required").and_then(Value::as_array) {
            let mut clean_req = Vec::new();
            for r in req.iter().filter_map(Value::as_str) {
                if clean_props.contains_key(r)
                    && !clean_req
                        .iter()
                        .any(|existing: &Value| existing.as_str() == Some(r))
                {
                    clean_req.push(Value::String(r.to_string()));
                }
            }
            if !clean_req.is_empty() {
                out.insert("required".to_string(), Value::Array(clean_req));
            }
        }
        out.insert("properties".to_string(), Value::Object(clean_props));
    } else if resolved_type == "array" {
        let items = match obj.get("items") {
            Some(Value::Object(_)) => sanitize_schema_node(&obj["items"], defs, depth + 1),
            Some(Value::Array(tuple)) if !tuple.is_empty() => {
                sanitize_schema_node(&tuple[0], defs, depth + 1)
            }
            _ => json!({ "type": "string" }),
        };
        out.insert("items".to_string(), items);
    }

    Value::Object(out)
}

fn parse_tools_list(server_name: &str, val: &Value) -> Vec<McpToolSummary> {
    let Some(arr) = val.get("tools").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(name) = item.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let description = item
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let input_schema = item
            .get("inputSchema")
            .cloned()
            .filter(|v| v.is_object())
            .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
        out.push(McpToolSummary {
            name: name.to_string(),
            exposed_name: format_mcp_tool_name(server_name, name),
            description,
            input_schema,
        });
    }
    out
}

fn format_mcp_call_result(result: &Value) -> String {
    if let Some(content) = result.get("content").and_then(|v| v.as_array()) {
        let mut parts = Vec::new();
        for block in content {
            match block.get("type").and_then(|v| v.as_str()) {
                Some("text") => {
                    if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                        parts.push(t.to_string());
                    }
                }
                Some("resource") => {
                    if let Some(res) = block.get("resource") {
                        if let Some(t) = res.get("text").and_then(|v| v.as_str()) {
                            parts.push(t.to_string());
                        } else if let Some(uri) = res.get("uri").and_then(|v| v.as_str()) {
                            parts.push(format!("[resource: {uri}]"));
                        }
                    }
                }
                Some("image") => {
                    let mime = block
                        .get("mimeType")
                        .and_then(|v| v.as_str())
                        .unwrap_or("image");
                    parts.push(format!("[image attachment: {mime}]"));
                }
                _ => {
                    parts.push(block.to_string());
                }
            }
        }
        return parts.join("\n");
    }
    result.to_string()
}

/* -------------------------------------------------------------------------- */
/* Config CRUD helpers                                                        */
/* -------------------------------------------------------------------------- */

pub fn upsert_server_config(
    workspace_root: Option<&Path>,
    input: UpsertMcpServerInput,
) -> Result<String, String> {
    let name = validate_server_name(&input.name)?;
    let path = match input.scope {
        McpScope::Global => global_orbit_mcp_path()
            .ok_or_else(|| "Could not resolve home directory for global MCP config.".to_string())?,
        McpScope::Workspace => {
            let ws = workspace_root.ok_or_else(|| {
                "No active workspace selected for workspace MCP server.".to_string()
            })?;
            workspace_orbit_mcp_path(ws)
        }
    };

    let entry = match input.transport {
        McpTransport::Stdio => {
            let command = input
                .command
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Command is required for stdio MCP servers.".to_string())?
                .to_string();
            McpServerFileEntry {
                command: Some(command),
                args: input.args,
                env: input.env,
                cwd: input.cwd,
                url: None,
                headers: BTreeMap::new(),
            }
        }
        McpTransport::Http => {
            let url = input
                .url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "URL is required for HTTP MCP servers.".to_string())?
                .to_string();
            McpServerFileEntry {
                command: None,
                args: Vec::new(),
                env: BTreeMap::new(),
                cwd: None,
                url: Some(url),
                headers: input.headers,
            }
        }
    };

    let mut cfg = read_config_file(&path);
    cfg.mcp_servers.insert(name.clone(), entry);
    write_config_file(&path, &cfg)?;
    Ok(server_key(input.scope, McpSource::Orbit, &name))
}

pub fn remove_server_config(
    workspace_root: Option<&Path>,
    scope: McpScope,
    name: &str,
) -> Result<String, String> {
    let path = match scope {
        McpScope::Global => global_orbit_mcp_path()
            .ok_or_else(|| "Could not resolve home directory for global MCP config.".to_string())?,
        McpScope::Workspace => {
            let ws = workspace_root.ok_or_else(|| "No active workspace selected.".to_string())?;
            workspace_orbit_mcp_path(ws)
        }
    };

    let mut cfg = read_config_file(&path);
    if cfg.mcp_servers.remove(name).is_none() {
        return Err(format!(
            "MCP server '{name}' not found in {}.",
            path.display()
        ));
    }
    write_config_file(&path, &cfg)?;
    Ok(server_key(scope, McpSource::Orbit, name))
}

/* -------------------------------------------------------------------------- */
/* .mcpb (MCP Bundle) installation                                            */
/* -------------------------------------------------------------------------- */

#[derive(Debug, Deserialize)]
struct McpbManifest {
    name: String,
    #[serde(default)]
    server: Option<McpbServerBlock>,
    #[serde(default)]
    user_config: BTreeMap<String, Value>,
}

#[derive(Debug, Deserialize)]
struct McpbServerBlock {
    #[serde(default)]
    mcp_config: Option<McpbMcpConfig>,
}

#[derive(Debug, Deserialize)]
struct McpbMcpConfig {
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

fn substitute_mcpb_vars(
    raw: &str,
    bundle_dir: &str,
    user_config: &BTreeMap<String, Value>,
) -> String {
    let mut out = raw.replace("${__dirname}", bundle_dir);
    for (key, spec) in user_config {
        let placeholder = format!("${{user_config.{key}}}");
        if out.contains(&placeholder) {
            let default_val = spec
                .get("default")
                .and_then(|v| {
                    v.as_str()
                        .map(|s| s.to_string())
                        .or_else(|| v.as_i64().map(|n| n.to_string()))
                        .or_else(|| v.as_bool().map(|b| b.to_string()))
                })
                .unwrap_or_default();
            out = out.replace(&placeholder, &default_val);
        }
    }
    out
}

fn bundles_root_dir(workspace_root: Option<&Path>, scope: McpScope) -> Result<PathBuf, String> {
    match scope {
        McpScope::Global => home_dir()
            .map(|h| h.join(".orbit").join("mcp-bundles"))
            .ok_or_else(|| "Could not resolve home directory for MCP bundles.".to_string()),
        McpScope::Workspace => {
            let ws = workspace_root.ok_or_else(|| {
                "No active workspace selected for workspace MCP bundle.".to_string()
            })?;
            Ok(ws.join(".orbit").join("mcp-bundles"))
        }
    }
}

/// Unpack a `.mcpb` (or `.dxt`) ZIP bundle, parse `manifest.json`, and register
/// its `server.mcp_config` in ORBIT's `mcp.json`.
pub fn install_mcpb_bundle(
    bundle_path: &Path,
    workspace_root: Option<&Path>,
    scope: McpScope,
) -> Result<(String, String), String> {
    let file = fs::File::open(bundle_path)
        .map_err(|e| format!("Failed to open MCP bundle {}: {e}", bundle_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| format!("Invalid .mcpb archive {}: {e}", bundle_path.display()))?;

    // Locate and parse manifest.json first so we know the validated bundle name.
    let manifest: McpbManifest = {
        let mut manifest_entry = archive
            .by_name("manifest.json")
            .map_err(|_| "MCP bundle is missing a top-level manifest.json.".to_string())?;
        let mut text = String::new();
        std::io::Read::read_to_string(&mut manifest_entry, &mut text)
            .map_err(|e| format!("Failed to read manifest.json: {e}"))?;
        serde_json::from_str(&text)
            .map_err(|e| format!("Invalid manifest.json in MCP bundle: {e}"))?
    };

    let server_name = validate_server_name(&manifest.name)
        .unwrap_or_else(|_| sanitize_tool_segment(&manifest.name));
    let mcp_cfg = manifest
        .server
        .and_then(|s| s.mcp_config)
        .ok_or_else(|| "manifest.json is missing server.mcp_config.".to_string())?;

    let dest_dir = bundles_root_dir(workspace_root, scope)?.join(&server_name);
    if dest_dir.exists() {
        fs::remove_dir_all(&dest_dir)
            .map_err(|e| format!("Failed to replace existing bundle directory: {e}"))?;
    }
    fs::create_dir_all(&dest_dir).map_err(|e| {
        format!(
            "Failed to create bundle directory {}: {e}",
            dest_dir.display()
        )
    })?;

    // Safely extract all archive entries (preventing zip-slip path traversal).
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Failed to read zip entry #{i}: {e}"))?;
        let Some(rel_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = dest_dir.join(&rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("Failed to create dir {}: {e}", out_path.display()))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create dir {}: {e}", parent.display()))?;
            }
            let mut out_file = fs::File::create(&out_path)
                .map_err(|e| format!("Failed to create file {}: {e}", out_path.display()))?;
            std::io::copy(&mut entry, &mut out_file)
                .map_err(|e| format!("Failed to extract {}: {e}", out_path.display()))?;

            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(mode));
            }
        }
    }

    let bundle_dir_str = dest_dir.display().to_string();
    let command = substitute_mcpb_vars(&mcp_cfg.command, &bundle_dir_str, &manifest.user_config);
    let args: Vec<String> = mcp_cfg
        .args
        .iter()
        .map(|a| substitute_mcpb_vars(a, &bundle_dir_str, &manifest.user_config))
        .collect();
    let env: BTreeMap<String, String> = mcp_cfg
        .env
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                substitute_mcpb_vars(v, &bundle_dir_str, &manifest.user_config),
            )
        })
        .collect();

    let key = upsert_server_config(
        workspace_root,
        UpsertMcpServerInput {
            name: server_name.clone(),
            scope,
            transport: McpTransport::Stdio,
            command: Some(command),
            args,
            env,
            cwd: Some(bundle_dir_str),
            url: None,
            headers: BTreeMap::new(),
        },
    )?;

    Ok((key, server_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_server_names() {
        assert!(validate_server_name("filesystem").is_ok());
        assert!(validate_server_name("my_server-1").is_ok());
        assert!(validate_server_name("").is_err());
        assert!(validate_server_name("bad name!").is_err());
    }

    #[test]
    fn formats_exposed_tool_names() {
        assert_eq!(
            format_mcp_tool_name("github", "create_issue"),
            "mcp__github__create_issue"
        );
        assert_eq!(
            format_mcp_tool_name("my.server", "list/items"),
            "mcp__my_server__list_items"
        );
        assert!(is_mcp_tool_name("mcp__github__create_issue"));
        assert!(!is_mcp_tool_name("read_file"));
    }

    #[test]
    fn parses_sse_json_rpc_payload() {
        let sse =
            "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"tools\":[]}}\n\n";
        let val = parse_sse_json_rpc(sse).expect("should parse SSE");
        assert_eq!(val["id"], 1);
    }

    #[test]
    fn parses_tools_list_and_formats_result() {
        let raw = json!({
            "tools": [
                {
                    "name": "ping",
                    "description": "Ping server",
                    "inputSchema": { "type": "object", "properties": {} }
                }
            ]
        });
        let tools = parse_tools_list("demo", &raw);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].exposed_name, "mcp__demo__ping");

        let call_res = json!({
            "content": [
                { "type": "text", "text": "pong" }
            ]
        });
        assert_eq!(format_mcp_call_result(&call_res), "pong");
    }

    #[test]
    fn resolves_executable_from_search_path_and_merges_env_path() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let fake_uv = bin_dir.join(if cfg!(windows) { "uv.exe" } else { "uv" });
        fs::write(&fake_uv, "#!/bin/sh\necho ok\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&fake_uv, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let search_path = std::env::join_paths([&bin_dir]).unwrap();
        let resolved = resolve_command_path("uv", &search_path);
        assert_eq!(resolved, fake_uv);

        let mut env = BTreeMap::new();
        env.insert("PATH".to_string(), "/custom/first".to_string());
        let merged = merge_env_path(&env, &search_path);
        let parts: Vec<PathBuf> = std::env::split_paths(&merged).collect();
        assert_eq!(parts[0], PathBuf::from("/custom/first"));
        assert_eq!(parts[1], bin_dir);
    }

    #[test]
    fn sanitizes_pydantic_mcp_tool_schemas_and_caps_long_names() {
        let pydantic_schema = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "$defs": {
                "Color": {
                    "type": "object",
                    "title": "Color",
                    "properties": {
                        "r": { "type": "number", "default": 1.0 }
                    },
                    "required": ["r"]
                }
            },
            "type": "object",
            "title": "create_objectArguments",
            "additionalProperties": false,
            "properties": {
                "name": {
                    "anyOf": [{ "type": "string" }, { "type": "null" }],
                    "default": null,
                    "title": "Name",
                    "description": "Object name"
                },
                "tags": {
                    "type": "array"
                },
                "color": {
                    "$ref": "#/$defs/Color",
                    "description": "RGB color"
                }
            },
            "required": ["name", "nonexistent_field"]
        });

        let clean = sanitize_tool_schema(&pydantic_schema);
        assert_eq!(clean["type"], "object");
        assert!(clean.get("$schema").is_none());
        assert!(clean.get("$defs").is_none());
        assert!(clean.get("title").is_none());
        assert!(clean.get("additionalProperties").is_none());
        assert_eq!(clean["properties"]["name"]["type"], "string");
        assert_eq!(clean["properties"]["name"]["description"], "Object name");
        assert!(clean["properties"]["name"].get("anyOf").is_none());
        assert!(clean["properties"]["name"].get("default").is_none());
        assert_eq!(clean["properties"]["tags"]["items"]["type"], "string");
        assert_eq!(clean["properties"]["color"]["type"], "object");
        assert_eq!(
            clean["properties"]["color"]["properties"]["r"]["type"],
            "number"
        );
        assert_eq!(clean["required"], json!(["name"]));

        let long_name = format_mcp_tool_name(
            "very_long_mcp_server_name",
            "extremely_verbose_tool_name_that_exceeds_sixty_four_characters_total",
        );
        assert!(long_name.len() <= 64);
        assert!(is_mcp_tool_name(&long_name));
    }
}
