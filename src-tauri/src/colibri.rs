//! Managed local runtime for `JustVugg/colibri` (hierarchical MoE inference engine).
//!
//! Handles:
//! 1. Detecting or installing prebuilt Colibri releases (`coli` + `openai_server.py` + C engines)
//!    into `~/.orbit/colibri/`.
//! 2. Scanning local NVMe/SSD directories for Colibri model containers.
//! 3. Spawning, monitoring, and cleanly shutting down `coli serve` via process-group `SIGTERM`
//!    so neither the Python gateway nor the underlying C engine process leaks VRAM/RAM.

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Row, SqlitePool};
use tauri::Emitter;

use crate::agent::AgentState;
use crate::db::DbState;
use crate::providers::openai::OpenAiProvider;

pub const COLIBRI_PROVIDER_ID: &str = "colibri";
pub const DEFAULT_COLIBRI_PORT: u16 = 11435;
const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/JustVugg/colibri/releases/latest";
const VERSION_MARKER_FILE: &str = ".orbit-colibri-version";
const MAX_LOG_LINES: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ColibriSettings {
    pub install_dir: String,
    pub models_dir: String,
    pub active_model_path: String,
    pub port: u16,
    pub context_length: Option<u32>,
    pub cache_cap: String,
    pub auto_start: bool,
    pub extra_args: String,
}

impl Default for ColibriSettings {
    fn default() -> Self {
        Self {
            install_dir: String::new(),
            models_dir: String::new(),
            active_model_path: String::new(),
            port: DEFAULT_COLIBRI_PORT,
            context_length: None,
            cache_cap: String::new(),
            auto_start: false,
            extra_args: String::new(),
        }
    }
}

impl ColibriSettings {
    pub fn normalized(mut self) -> Self {
        self.install_dir = self.install_dir.trim().to_string();
        self.models_dir = self.models_dir.trim().to_string();
        self.active_model_path = self.active_model_path.trim().to_string();
        if self.port < 1024 {
            self.port = DEFAULT_COLIBRI_PORT;
        }
        if matches!(self.context_length, Some(v) if v < 512) {
            self.context_length = None;
        }
        self.cache_cap = self.cache_cap.trim().to_string();
        self.extra_args = self.extra_args.trim().to_string();
        self
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColibriDeviceHints {
    pub platform: String,
    pub total_memory_gb: Option<u64>,
    pub recommended_ctx: u32,
    pub recommended_cap: String,
    pub python_install_cmd: String,
    pub libomp_available: bool,
    pub libomp_install_cmd: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColibriStatus {
    /// `"not_installed"` | `"stopped"` | `"starting"` | `"running"` | `"error"`.
    pub phase: String,
    pub installed: bool,
    pub coli_path: Option<String>,
    pub installed_version: Option<String>,
    pub default_install_dir: String,
    pub default_models_dir: String,
    pub python_available: bool,
    pub python_version: Option<String>,
    pub device_hints: ColibriDeviceHints,
    pub managed_process: bool,
    pub pid: Option<u32>,
    pub base_url: String,
    pub loaded_models: Vec<String>,
    pub last_error: Option<String>,
    pub logs: Vec<String>,
    pub settings: ColibriSettings,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColibriModelEntry {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub shard_count: usize,
    pub architecture: Option<String>,
    pub looks_remote_or_removable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColibriInstallProgress {
    pub phase: String,
    pub version: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub assets: Vec<GitHubReleaseAsset>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct GitHubReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeCommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub working_dir: PathBuf,
    pub envs: Vec<(String, String)>,
}

struct ManagedProcess {
    child: Option<Child>,
    starting: bool,
    port: u16,
    last_error: Option<String>,
    logs: VecDeque<String>,
}

impl Default for ManagedProcess {
    fn default() -> Self {
        Self {
            child: None,
            starting: false,
            port: DEFAULT_COLIBRI_PORT,
            last_error: None,
            logs: VecDeque::with_capacity(MAX_LOG_LINES),
        }
    }
}

/// Shared Tauri state for the managed Colibri server.
#[derive(Clone)]
pub struct ColibriState {
    inner: Arc<Mutex<ManagedProcess>>,
    op_lock: Arc<tokio::sync::Mutex<()>>,
    shutting_down: Arc<AtomicBool>,
    start_generation: Arc<AtomicU64>,
}

impl Default for ColibriState {
    fn default() -> Self {
        Self::new()
    }
}

fn humanize_colibri_error(raw: &str, port: u16) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("address already in use")
        || lower.contains("errno 48")
        || lower.contains("errno 98")
        || lower.contains("10048")
    {
        return format!(
            "Port {port} is already in use by another process or an earlier Colibri instance. Stop the other server or pick a different port in Runtime tuning."
        );
    }
    if lower.contains("libomp") {
        return "Missing OpenMP runtime (libomp). Run `brew install libomp` in Terminal, then click Start again.".to_string();
    }
    if lower.contains("unexpected keyword argument 'slots'") {
        return "Colibri requires Python 3.10+. Install Python 3.12 (e.g. `brew install python@3.12`), then click Start again.".to_string();
    }
    if lower.contains("sigabrt") || lower.contains("signal 6") {
        return "Colibri stopped unexpectedly during startup. Check Server logs below for details (usually a missing library or insufficient memory).".to_string();
    }
    if lower.contains("no such file or directory") || lower.contains("does not exist") {
        return "A required file or model folder could not be found. Re-select the model container and try again.".to_string();
    }
    "Colibri could not start. Expand Server logs below for technical details.".to_string()
}

impl ColibriState {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(ManagedProcess::default())),
            op_lock: Arc::new(tokio::sync::Mutex::new(())),
            shutting_down: Arc::new(AtomicBool::new(false)),
            start_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    fn prepare_for_start(&self) {
        self.start_generation.fetch_add(1, Ordering::AcqRel);
        self.shutting_down.store(false, Ordering::Release);
    }

    fn start_was_cancelled(&self, generation: u64) -> bool {
        self.shutting_down.load(Ordering::Acquire)
            || self.start_generation.load(Ordering::Acquire) != generation
    }

    fn push_log(logs: &Arc<Mutex<ManagedProcess>>, line: String) {
        let trimmed = line.trim_end().to_string();
        if trimmed.is_empty() {
            return;
        }
        if let Ok(mut guard) = logs.lock() {
            if guard.logs.len() >= MAX_LOG_LINES {
                guard.logs.pop_front();
            }
            guard.logs.push_back(trimmed);
        }
    }

    /// Reap the managed child if it has already exited on its own.
    fn sync_child_liveness(&self) -> (Option<u32>, bool, Option<String>, Vec<String>, u16) {
        let Ok(mut guard) = self.inner.lock() else {
            return (None, false, None, Vec::new(), DEFAULT_COLIBRI_PORT);
        };

        if let Some(ref mut child) = guard.child {
            match child.try_wait() {
                Ok(Some(status)) => {
                    guard.child = None;
                    if !status.success() && guard.last_error.is_none() {
                        let tail = guard
                            .logs
                            .iter()
                            .rev()
                            .take(6)
                            .cloned()
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<Vec<_>>()
                            .join(" | ");
                        guard.last_error = Some(humanize_colibri_error(&tail, guard.port));
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    guard.child = None;
                    guard.last_error = Some(format!("Failed checking Colibri process: {err}"));
                }
            }
        }

        let pid = guard.child.as_ref().map(Child::id);
        let starting = guard.starting;
        let last_error = guard.last_error.clone();
        let logs = guard.logs.iter().cloned().collect();
        let port = guard.port;
        (pid, starting, last_error, logs, port)
    }

    /// Synchronously terminate the managed `coli serve` process group on app exit.
    pub fn shutdown_blocking(&self) {
        self.shutting_down.store(true, Ordering::Release);
        self.start_generation.fetch_add(1, Ordering::AcqRel);
        let child_opt = match self.inner.lock() {
            Ok(mut guard) => {
                guard.starting = false;
                guard.child.take()
            }
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                guard.starting = false;
                guard.child.take()
            }
        };
        if let Some(child) = child_opt {
            terminate_child_gracefully(child);
        }
    }
}

// ---------------------------------------------------------------------------
// Persistence (`colibri_settings`)
// ---------------------------------------------------------------------------

pub async fn load_settings(pool: &SqlitePool) -> Result<ColibriSettings, String> {
    let row = sqlx::query(
        "SELECT install_dir, models_dir, active_model_path, port, context_length,
                cache_cap, auto_start, extra_args
         FROM colibri_settings WHERE id = 1",
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| format!("Failed to read Colibri settings: {e}"))?;

    let Some(row) = row else {
        return Ok(ColibriSettings::default());
    };

    let port_raw: i64 = row.try_get("port").unwrap_or(DEFAULT_COLIBRI_PORT as i64);
    let ctx_raw: Option<i64> = row.try_get("context_length").ok().flatten();
    let auto_raw: i64 = row.try_get("auto_start").unwrap_or(0);

    Ok(ColibriSettings {
        install_dir: row.try_get("install_dir").unwrap_or_default(),
        models_dir: row.try_get("models_dir").unwrap_or_default(),
        active_model_path: row.try_get("active_model_path").unwrap_or_default(),
        port: u16::try_from(port_raw).unwrap_or(DEFAULT_COLIBRI_PORT),
        context_length: ctx_raw.and_then(|v| u32::try_from(v).ok()),
        cache_cap: row.try_get("cache_cap").unwrap_or_default(),
        auto_start: auto_raw != 0,
        extra_args: row.try_get("extra_args").unwrap_or_default(),
    }
    .normalized())
}

pub async fn save_settings(
    pool: &SqlitePool,
    input: ColibriSettings,
) -> Result<ColibriSettings, String> {
    let clean = input.normalized();
    sqlx::query(
        "INSERT INTO colibri_settings (
            id, install_dir, models_dir, active_model_path, port,
            context_length, cache_cap, auto_start, extra_args, updated_at
        ) VALUES (1, $1, $2, $3, $4, $5, $6, $7, $8, CURRENT_TIMESTAMP)
        ON CONFLICT(id) DO UPDATE SET
            install_dir = excluded.install_dir,
            models_dir = excluded.models_dir,
            active_model_path = excluded.active_model_path,
            port = excluded.port,
            context_length = excluded.context_length,
            cache_cap = excluded.cache_cap,
            auto_start = excluded.auto_start,
            extra_args = excluded.extra_args,
            updated_at = CURRENT_TIMESTAMP",
    )
    .bind(&clean.install_dir)
    .bind(&clean.models_dir)
    .bind(&clean.active_model_path)
    .bind(i64::from(clean.port))
    .bind(clean.context_length.map(i64::from))
    .bind(&clean.cache_cap)
    .bind(if clean.auto_start { 1_i64 } else { 0_i64 })
    .bind(&clean.extra_args)
    .execute(pool)
    .await
    .map_err(|e| format!("Failed to save Colibri settings: {e}"))?;

    Ok(clean)
}

// ---------------------------------------------------------------------------
// Paths, Python & Binary Discovery
// ---------------------------------------------------------------------------

fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
}

pub fn default_colibri_install_dir() -> PathBuf {
    user_home_dir()
        .map(|h| h.join(".orbit").join("colibri"))
        .unwrap_or_else(|| std::env::temp_dir().join("orbit-colibri"))
}

pub fn default_colibri_models_dir() -> PathBuf {
    user_home_dir()
        .map(|h| h.join(".orbit").join("colibri-models"))
        .unwrap_or_else(|| std::env::temp_dir().join("orbit-colibri-models"))
}

fn augmented_path_env() -> String {
    let existing = std::env::var("PATH").unwrap_or_default();
    #[cfg(unix)]
    {
        let mut parts: Vec<&str> = existing.split(':').filter(|s| !s.is_empty()).collect();
        for extra in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
            if !parts.contains(&extra) {
                parts.push(extra);
            }
        }
        parts.join(":")
    }
    #[cfg(windows)]
    {
        existing
    }
}

fn parse_python_version(output: &str) -> Option<(u32, u32)> {
    let ver = output.trim().strip_prefix("Python ")?;
    let mut parts = ver.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    Some((major, minor))
}

/// Detect Python 3.10+ needed by Colibri's `coli` / `openai_server.py`
/// (which uses `@dataclass(slots=True)`).
pub fn detect_python3() -> Option<(String, String)> {
    let path_env = augmented_path_env();
    let candidates: &[&str] = if cfg!(windows) {
        &["python", "python3", "py"]
    } else {
        &[
            "/opt/homebrew/bin/python3.13",
            "/opt/homebrew/bin/python3.12",
            "/opt/homebrew/bin/python3.11",
            "/opt/homebrew/bin/python3.10",
            "/opt/homebrew/bin/python3",
            "/usr/local/bin/python3.13",
            "/usr/local/bin/python3.12",
            "/usr/local/bin/python3.11",
            "/usr/local/bin/python3.10",
            "/usr/local/bin/python3",
            "python3.13",
            "python3.12",
            "python3.11",
            "python3.10",
            "python3",
            "python",
        ]
    };

    for bin in candidates {
        let mut cmd = Command::new(bin);
        cmd.env("PATH", &path_env).arg("--version");
        crate::command_no_window(&mut cmd);
        if let Ok(out) = cmd.output()
            && out.status.success()
        {
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let ver = combined.trim().to_string();
            if let Some((major, minor)) = parse_python_version(&ver)
                && (major > 3 || (major == 3 && minor >= 10))
            {
                return Some(((*bin).to_string(), ver));
            }
        }
    }
    None
}

fn find_coli_in_dir(dir: &Path) -> Option<PathBuf> {
    if dir.is_file() {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if matches!(name, "coli" | "coli.cmd" | "coli.bat" | "coli.py") {
            return Some(dir.to_path_buf());
        }
        return None;
    }
    if !dir.is_dir() {
        return None;
    }

    let names: &[&str] = if cfg!(windows) {
        &["coli.cmd", "coli.bat", "coli.exe", "coli"]
    } else {
        &["coli"]
    };

    for rel_parent in ["", "c", "bin"] {
        let base = if rel_parent.is_empty() {
            dir.to_path_buf()
        } else {
            dir.join(rel_parent)
        };
        for name in names {
            let candidate = base.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    // Check one directory deeper in case an archive nested a versioned subfolder.
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let sub = entry.path();
            if sub.is_dir() {
                for rel_parent in ["", "c"] {
                    let base = if rel_parent.is_empty() {
                        sub.clone()
                    } else {
                        sub.join(rel_parent)
                    };
                    for name in names {
                        let candidate = base.join(name);
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }

    None
}

/// Locate the `coli` launcher from `settings.install_dir`, `~/.orbit/colibri`, or `$PATH`.
pub fn locate_coli_executable(settings: &ColibriSettings) -> Option<(PathBuf, Option<String>)> {
    if !settings.install_dir.trim().is_empty() {
        let custom = PathBuf::from(settings.install_dir.trim());
        if let Some(found) = find_coli_in_dir(&custom) {
            let ver = read_version_marker(&custom)
                .or_else(|| found.parent().and_then(read_version_marker));
            return Some((found, ver));
        }
    }

    let managed = default_colibri_install_dir();
    if let Some(found) = find_coli_in_dir(&managed) {
        let ver = read_version_marker(&managed);
        return Some((found, ver));
    }

    let sep = if cfg!(windows) { ';' } else { ':' };
    for seg in augmented_path_env().split(sep).filter(|s| !s.is_empty()) {
        let dir = Path::new(seg);
        let names: &[&str] = if cfg!(windows) {
            &["coli.cmd", "coli.bat", "coli.exe", "coli"]
        } else {
            &["coli"]
        };
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some((candidate, None));
            }
        }
    }

    None
}

fn read_version_marker(dir: &Path) -> Option<String> {
    fs::read_to_string(dir.join(VERSION_MARKER_FILE))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------
// Release Asset Selection & Safe Extraction
// ---------------------------------------------------------------------------

pub fn select_release_asset<'a>(
    os: &str,
    arch: &str,
    has_nvidia_gpu: bool,
    assets: &'a [GitHubReleaseAsset],
) -> Result<&'a GitHubReleaseAsset, String> {
    if assets.is_empty() {
        return Err("Latest Colibri GitHub release contains no binary assets.".to_string());
    }

    let lower_assets: Vec<(String, &GitHubReleaseAsset)> = assets
        .iter()
        .map(|a| (a.name.to_ascii_lowercase(), a))
        .collect();

    match (os, arch) {
        ("macos", "aarch64") => lower_assets
            .iter()
            .find(|(n, _)| {
                (n.contains("macos") || n.contains("darwin"))
                    && (n.contains("arm64") || n.contains("aarch64"))
                    && n.ends_with(".tar.gz")
            })
            .map(|(_, a)| *a)
            .ok_or_else(|| {
                "No macOS arm64 (.tar.gz) asset found in the latest Colibri release.".to_string()
            }),
        ("macos", "x86_64") => lower_assets
            .iter()
            .find(|(n, _)| {
                (n.contains("macos") || n.contains("darwin"))
                    && (n.contains("x86_64") || n.contains("amd64"))
                    && n.ends_with(".tar.gz")
            })
            .map(|(_, a)| *a)
            .ok_or_else(|| {
                "Colibri prebuilt macOS releases currently require Apple Silicon (arm64 / Metal)."
                    .to_string()
            }),
        ("linux", "x86_64") => lower_assets
            .iter()
            .find(|(n, _)| {
                n.contains("linux")
                    && (n.contains("x86_64") || n.contains("amd64"))
                    && n.ends_with(".tar.gz")
            })
            .map(|(_, a)| *a)
            .ok_or_else(|| {
                "No Linux x86_64 (.tar.gz) asset found in the latest Colibri release.".to_string()
            }),
        ("linux", "aarch64") => lower_assets
            .iter()
            .find(|(n, _)| {
                n.contains("linux")
                    && (n.contains("arm64") || n.contains("aarch64"))
                    && n.ends_with(".tar.gz")
            })
            .map(|(_, a)| *a)
            .ok_or_else(|| {
                "No Linux arm64 (.tar.gz) asset found in the latest Colibri release.".to_string()
            }),
        ("windows", "x86_64") => {
            if has_nvidia_gpu
                && let Some((_, cuda_asset)) = lower_assets.iter().find(|(n, _)| {
                    n.contains("windows") && n.contains("cuda") && n.ends_with(".zip")
                })
            {
                return Ok(*cuda_asset);
            }
            lower_assets
                .iter()
                .find(|(n, _)| n.contains("windows") && !n.contains("cuda") && n.ends_with(".zip"))
                .or_else(|| {
                    lower_assets
                        .iter()
                        .find(|(n, _)| n.contains("windows") && n.ends_with(".zip"))
                })
                .map(|(_, a)| *a)
                .ok_or_else(|| {
                    "No Windows (.zip) asset found in the latest Colibri release.".to_string()
                })
        }
        (other_os, other_arch) => Err(format!(
            "Unsupported platform `{other_os}/{other_arch}` for prebuilt Colibri binaries."
        )),
    }
}

fn sanitize_archive_rel_path(raw: &Path) -> Result<PathBuf, String> {
    let mut clean = PathBuf::new();
    for comp in raw.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "Refusing unsafe archive entry path: {}",
                    raw.display()
                ));
            }
        }
    }
    Ok(clean)
}

/// Strip a redundant single root directory from extracted archive contents when
/// the tarball/zip wrapped everything inside `colibri-vX.Y.Z-.../`.
fn flatten_single_top_dir(dest: &Path) -> Result<(), String> {
    let entries: Vec<PathBuf> = fs::read_dir(dest)
        .map_err(|e| format!("Could not read extracted folder: {e}"))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();

    if entries.len() == 1 && entries[0].is_dir() && find_coli_in_dir(&entries[0]).is_some() {
        // If `dest/coli` does not exist directly, hoist children up one level.
        if !dest.join("coli").exists() && !dest.join("coli.cmd").exists() {
            let inner = &entries[0];
            let sub_entries: Vec<PathBuf> = fs::read_dir(inner)
                .map_err(|e| format!("Could not read nested archive directory: {e}"))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .collect();
            for sub in sub_entries {
                if let Some(name) = sub.file_name() {
                    let target = dest.join(name);
                    fs::rename(&sub, &target).map_err(|e| {
                        format!("Could not move extracted file {}: {e}", sub.display())
                    })?;
                }
            }
            let _ = fs::remove_dir(inner);
        }
    }
    Ok(())
}

pub fn extract_tar_gz_safely(bytes: &[u8], dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| {
        format!(
            "Could not create extraction directory {}: {e}",
            dest.display()
        )
    })?;
    let decoder = GzDecoder::new(bytes);
    let mut archive = tar::Archive::new(decoder);

    for entry_res in archive
        .entries()
        .map_err(|e| format!("Invalid tar.gz archive: {e}"))?
    {
        let mut entry = entry_res.map_err(|e| format!("Corrupt tar entry: {e}"))?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            continue;
        }
        let raw_path = entry
            .path()
            .map_err(|e| format!("Invalid path in tar archive: {e}"))?
            .into_owned();
        let rel = sanitize_archive_rel_path(&raw_path)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out_path = dest.join(&rel);
        if entry_type.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("Could not create directory {}: {e}", out_path.display()))?;
            continue;
        }
        if !entry_type.is_file() {
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create directory {}: {e}", parent.display()))?;
        }
        let mode = entry.header().mode().unwrap_or(0o644);
        let mut out_file = fs::File::create(&out_path)
            .map_err(|e| format!("Could not write {}: {e}", out_path.display()))?;
        std::io::copy(&mut entry, &mut out_file)
            .map_err(|e| format!("Failed extracting {}: {e}", out_path.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_name = out_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            let should_exec = (mode & 0o111 != 0)
                || file_name == "coli"
                || file_name == "colibri"
                || file_name.ends_with(".sh");
            let perm_mode = if should_exec { 0o755 } else { 0o644 };
            let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(perm_mode));
        }
    }

    flatten_single_top_dir(dest)?;
    Ok(())
}

pub fn extract_zip_safely(bytes: &[u8], dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| {
        format!(
            "Could not create extraction directory {}: {e}",
            dest.display()
        )
    })?;
    let cursor = std::io::Cursor::new(bytes);
    let mut archive =
        zip::ZipArchive::new(cursor).map_err(|e| format!("Invalid zip archive: {e}"))?;

    for idx in 0..archive.len() {
        let mut file = archive
            .by_index(idx)
            .map_err(|e| format!("Corrupt zip entry #{idx}: {e}"))?;
        if file.is_symlink() {
            continue;
        }
        let raw_path = PathBuf::from(file.name());
        let rel = sanitize_archive_rel_path(&raw_path)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out_path = dest.join(&rel);
        if file.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("Could not create directory {}: {e}", out_path.display()))?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Could not create directory {}: {e}", parent.display()))?;
        }
        let mut out_file = fs::File::create(&out_path)
            .map_err(|e| format!("Could not write {}: {e}", out_path.display()))?;
        std::io::copy(&mut file, &mut out_file)
            .map_err(|e| format!("Failed extracting {}: {e}", out_path.display()))?;

        #[cfg(unix)]
        if let Some(mode) = file.unix_mode()
            && (mode & 0o111 != 0)
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(0o755));
        }
    }

    flatten_single_top_dir(dest)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Model Container Scanner
// ---------------------------------------------------------------------------

fn is_weight_shard_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".safetensors")
        || lower.ends_with(".coli")
        || (lower.ends_with(".bin") && (lower.contains("model") || lower.contains("expert")))
}

fn inspect_model_container_dir(dir: &Path) -> Option<ColibriModelEntry> {
    let entries = fs::read_dir(dir).ok()?;
    let mut has_config_json = false;
    let mut top_level_shards = 0usize;
    let mut nested_shards = 0usize;
    let mut top_level_bytes = 0u64;
    let mut nested_bytes = 0u64;
    let mut subdirs: Vec<PathBuf> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_file() {
            top_level_bytes = top_level_bytes.saturating_add(meta.len());
            let fname = entry.file_name();
            let fname_str = fname.to_string_lossy();
            if fname_str.eq_ignore_ascii_case("config.json") {
                has_config_json = true;
            } else if is_weight_shard_file(&fname_str) {
                top_level_shards += 1;
            }
        } else if meta.is_dir() {
            subdirs.push(path);
        }
    }

    // Require top-level `config.json` or top-level weight shards so parent/org
    // directories (like `~/colibri-models` or `Colibri-Engine/`) are not mistaken
    // for model containers themselves.
    if !has_config_json && top_level_shards == 0 {
        return None;
    }

    let mut stack = subdirs;
    while let Some(sub_dir) = stack.pop() {
        let dir_name = sub_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        // Skip Hugging Face download cache and VCS metadata directories.
        if dir_name.starts_with('.') {
            continue;
        }
        if let Ok(sub_entries) = fs::read_dir(&sub_dir) {
            for sub in sub_entries.flatten() {
                let sub_path = sub.path();
                let Ok(sub_meta) = sub.metadata() else {
                    continue;
                };
                if sub_meta.is_file() {
                    nested_bytes = nested_bytes.saturating_add(sub_meta.len());
                    if is_weight_shard_file(&sub.file_name().to_string_lossy()) {
                        nested_shards += 1;
                    }
                } else if sub_meta.is_dir() {
                    stack.push(sub_path);
                }
            }
        }
    }

    let shard_count = top_level_shards + nested_shards;
    let total_bytes = top_level_bytes.saturating_add(nested_bytes);
    if shard_count == 0 && !(has_config_json && total_bytes > 1024 * 1024) {
        return None;
    }

    let architecture = if has_config_json {
        fs::read_to_string(dir.join("config.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|val| {
                val.get("architectures")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(Value::as_str)
                    .map(String::from)
                    .or_else(|| {
                        val.get("model_type")
                            .and_then(Value::as_str)
                            .map(String::from)
                    })
            })
    } else {
        None
    };

    let display_path = dir.to_string_lossy().to_string();
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&display_path)
        .to_string();

    let looks_remote_or_removable = display_path.starts_with("/Network/")
        || display_path.starts_with("\\\\")
        || display_path.contains("/CloudStorage/");

    Some(ColibriModelEntry {
        name,
        path: display_path,
        size_bytes: total_bytes,
        shard_count,
        architecture,
        looks_remote_or_removable,
    })
}

pub fn scan_model_containers(
    models_root: &Path,
    extra_active_model: Option<&Path>,
) -> Vec<ColibriModelEntry> {
    let mut out: Vec<ColibriModelEntry> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let mut consider = |dir: &Path| -> bool {
        if !dir.is_dir() {
            return false;
        }
        let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !seen.insert(canonical) {
            return false;
        }
        if let Some(entry) = inspect_model_container_dir(dir) {
            out.push(entry);
            return true;
        }
        false
    };

    if models_root.is_dir() {
        // Check root itself in case the user pointed directly at one model container.
        consider(models_root);
        if let Ok(level1) = fs::read_dir(models_root) {
            for e1 in level1.flatten() {
                let p1 = e1.path();
                if !p1.is_dir() {
                    continue;
                }
                let matched_level1 = consider(&p1);
                // If `p1` is an org folder (e.g. `Colibri-Engine/`), scan one level deeper.
                if !matched_level1 && let Ok(level2) = fs::read_dir(&p1) {
                    for e2 in level2.flatten() {
                        let p2 = e2.path();
                        if p2.is_dir() {
                            consider(&p2);
                        }
                    }
                }
            }
        }
    }

    if let Some(extra) = extra_active_model {
        consider(extra);
    }

    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

// ---------------------------------------------------------------------------
// Command Builder & Process Lifecycle
// ---------------------------------------------------------------------------

pub fn build_serve_command_spec(
    coli_path: &Path,
    settings: &ColibriSettings,
    python_bin: Option<&str>,
) -> Result<ServeCommandSpec, String> {
    let model_trimmed = settings.active_model_path.trim();
    if model_trimmed.is_empty() {
        return Err("Select a Colibri model container folder before starting the server.".into());
    }
    let model_path = Path::new(model_trimmed);
    if !model_path.exists() {
        return Err(format!(
            "Configured model directory does not exist: {}",
            model_path.display()
        ));
    }

    let working_dir = coli_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(default_colibri_install_dir);

    let mut serve_args = vec![
        "serve".to_string(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        settings.port.to_string(),
        "--model".to_string(),
        model_trimmed.to_string(),
    ];

    let context_length = settings.context_length.unwrap_or(0);
    serve_args.extend([
        "--ram".to_string(),
        "0".to_string(),
        "--ctx".to_string(),
        context_length.to_string(),
    ]);
    if let Some(cache_cap) = explicit_cache_cap(&settings.cache_cap)? {
        serve_args.push("--cap".to_string());
        serve_args.push(cache_cap);
    }
    for tok in settings.extra_args.split_whitespace() {
        serve_args.push(tok.to_string());
    }

    let ext = coli_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    let is_python_script = ext == "py"
        || fs::read(coli_path)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes.into_iter().take(64).collect()).ok())
            .is_some_and(|head| head.starts_with("#!") && head.contains("python"));

    let (program, args) = if cfg!(windows) && matches!(ext.as_str(), "cmd" | "bat") {
        let mut cmd_args = vec!["/C".to_string(), coli_path.to_string_lossy().to_string()];
        cmd_args.extend(serve_args);
        (PathBuf::from("cmd"), cmd_args)
    } else if is_python_script || (cfg!(windows) && ext.is_empty()) {
        let py = python_bin.unwrap_or(if cfg!(windows) { "python" } else { "python3" });
        let mut py_args = vec![coli_path.to_string_lossy().to_string()];
        py_args.extend(serve_args);
        (PathBuf::from(py), py_args)
    } else {
        (coli_path.to_path_buf(), serve_args)
    };

    let mut envs = vec![
        ("PATH".to_string(), augmented_path_env()),
        ("COLI_TOOL_SALVAGE".to_string(), "1".to_string()),
        ("COLI_KV_PREFIX".to_string(), "1".to_string()),
        ("COLI_PREFIX_STORE".to_string(), "1".to_string()),
        ("PYTHONUNBUFFERED".to_string(), "1".to_string()),
    ];
    if is_qwen36_model(model_trimmed)
        && let Some(context_length) = settings.context_length
    {
        envs.push(("Q36_MAXT".to_string(), context_length.to_string()));
    }
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        envs.push(("COLI_METAL".to_string(), "1".to_string()));
    }

    Ok(ServeCommandSpec {
        program,
        args,
        working_dir,
        envs,
    })
}

fn is_qwen36_model(model_path: &str) -> bool {
    let model_name = Path::new(model_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(model_path);
    let normalized = model_name.to_ascii_lowercase();
    normalized.contains("qwen36")
        || normalized.contains("qwen3.6")
        || normalized.contains("qwen3_6")
}

fn explicit_cache_cap(cache_cap: &str) -> Result<Option<String>, String> {
    let cache_cap = cache_cap.trim();
    if cache_cap.is_empty() || cache_cap == "0" {
        return Ok(None);
    }
    cache_cap
        .parse::<u32>()
        .map(|cap| (cap > 0).then(|| cap.to_string()))
        .map_err(|_| {
            "Expert cache cap must be an integer number of slots per layer; use 0 for automatic sizing."
                .to_string()
        })
}

fn terminate_child_gracefully(child: Child) {
    terminate_child_gracefully_with_timeout(child, Duration::from_millis(2500));
}

fn terminate_child_gracefully_with_timeout(mut child: Child, grace_period: Duration) {
    #[cfg(unix)]
    let process_group_id = child.id() as i32;

    #[cfg(unix)]
    {
        if process_group_id > 0 {
            // Signal the entire process group (-pid) so both `openai_server.py`
            // and the spawned C engine binary flush state and exit cleanly.
            unsafe {
                if libc::kill(-process_group_id, libc::SIGTERM) != 0 {
                    let _ = libc::kill(process_group_id, libc::SIGTERM);
                }
            }

            let deadline = Instant::now() + grace_period;
            loop {
                let child_exited = matches!(child.try_wait(), Ok(Some(_)));
                if child_exited && !process_group_exists(process_group_id) {
                    return;
                }
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(60));
            }
            if process_group_exists(process_group_id) {
                unsafe {
                    let _ = libc::kill(-process_group_id, libc::SIGKILL);
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();

    #[cfg(unix)]
    if process_group_id > 0 {
        let reap_deadline = Instant::now() + Duration::from_secs(1);
        while process_group_exists(process_group_id) && Instant::now() < reap_deadline {
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

#[cfg(unix)]
fn process_group_exists(process_group_id: i32) -> bool {
    unsafe {
        libc::kill(-process_group_id, 0) == 0
            || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
}

/// Probe whether a Colibri / OpenAI-compatible server is responding on `base_url`.
pub async fn probe_running_models(base_url: &str, timeout: Duration) -> Option<Vec<String>> {
    let provider = OpenAiProvider::loopback(base_url);
    match tokio::time::timeout(timeout, provider.list_models()).await {
        Ok(Ok(models)) => Some(models),
        _ => None,
    }
}

fn schedule_warmup(agent_state: &AgentState, colibri: &ColibriState, models: Vec<String>) {
    let Some(model) = models.into_iter().next() else {
        return;
    };
    let Some(provider) = agent_state.colibri_provider_snapshot() else {
        return;
    };
    let logs = Arc::clone(&colibri.inner);
    tokio::spawn(async move {
        if let Err(error) = provider
            .warm_prefix(
                &model,
                "You are ORBIT, a helpful, concise, private AI assistant.",
            )
            .await
        {
            ColibriState::push_log(&logs, format!("Background warmup failed: {error}"));
        }
    });
}

fn has_nvidia_gpu() -> bool {
    let mut cmd = Command::new("nvidia-smi");
    cmd.arg("-L").stdout(Stdio::null()).stderr(Stdio::null());
    crate::command_no_window(&mut cmd);
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

fn detect_libomp_available() -> bool {
    #[cfg(target_os = "macos")]
    {
        Path::new("/opt/homebrew/opt/libomp/lib/libomp.dylib").exists()
            || Path::new("/usr/local/opt/libomp/lib/libomp.dylib").exists()
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

fn detect_total_memory_gb() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let out = Command::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?;
        let bytes: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
        Some(bytes / (1024 * 1024 * 1024))
    }
    #[cfg(target_os = "linux")]
    {
        let meminfo = fs::read_to_string("/proc/meminfo").ok()?;
        let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
        let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb / (1024 * 1024))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

pub fn build_device_hints(
    os: &str,
    total_memory_gb: Option<u64>,
    libomp_available: bool,
) -> ColibriDeviceHints {
    let mem = total_memory_gb.unwrap_or(16);
    let recommended_ctx = if mem >= 64 {
        32768
    } else if mem >= 32 {
        16384
    } else if mem >= 16 {
        8192
    } else {
        4096
    };

    let python_install_cmd = match os {
        "macos" => "brew install python@3.12".to_string(),
        "windows" => "winget install Python.Python.3.12".to_string(),
        _ => "sudo apt install -y python3".to_string(),
    };

    let libomp_install_cmd = if os == "macos" && !libomp_available {
        Some("brew install libomp".to_string())
    } else {
        None
    };

    ColibriDeviceHints {
        platform: os.to_string(),
        total_memory_gb,
        recommended_ctx,
        recommended_cap: "0".to_string(),
        python_install_cmd,
        libomp_available,
        libomp_install_cmd,
    }
}

fn detect_device_hints() -> ColibriDeviceHints {
    let total_gb = detect_total_memory_gb();
    let libomp_ok = detect_libomp_available();
    build_device_hints(std::env::consts::OS, total_gb, libomp_ok)
}

async fn compute_status(
    pool: &SqlitePool,
    colibri: &ColibriState,
) -> Result<ColibriStatus, String> {
    let settings = load_settings(pool).await?;
    let (pid, starting, last_error, logs, _active_port) = colibri.sync_child_liveness();
    let base_url = settings.base_url();

    let found_coli = locate_coli_executable(&settings);
    let (installed, coli_path, installed_version) = match found_coli {
        Some((p, ver)) => (true, Some(p.to_string_lossy().to_string()), ver),
        None => (false, None, None),
    };

    let py = tokio::task::spawn_blocking(detect_python3)
        .await
        .ok()
        .flatten();
    let (python_available, python_version) = match py {
        Some((_bin, ver)) => (true, Some(ver)),
        None => (false, None),
    };

    let loaded_models = probe_running_models(&base_url, Duration::from_millis(900))
        .await
        .unwrap_or_default();
    let server_reachable = !loaded_models.is_empty()
        || probe_running_models(&base_url, Duration::from_millis(300))
            .await
            .is_some();

    let phase = if starting {
        "starting"
    } else if server_reachable {
        "running"
    } else if !installed {
        "not_installed"
    } else if last_error.is_some() && pid.is_none() {
        "error"
    } else {
        "stopped"
    }
    .to_string();

    let default_models = default_colibri_models_dir();
    let _ = fs::create_dir_all(&default_models);
    let device_hints = tokio::task::spawn_blocking(detect_device_hints)
        .await
        .unwrap_or_else(|_| build_device_hints(std::env::consts::OS, None, true));

    Ok(ColibriStatus {
        phase,
        installed,
        coli_path,
        installed_version,
        default_install_dir: default_colibri_install_dir().to_string_lossy().to_string(),
        default_models_dir: default_models.to_string_lossy().to_string(),
        python_available,
        python_version,
        device_hints,
        managed_process: pid.is_some(),
        pid,
        base_url,
        loaded_models,
        last_error,
        logs,
        settings,
    })
}

pub async fn start_managed_server(
    pool: &SqlitePool,
    colibri: &ColibriState,
    agent_state: &AgentState,
) -> Result<ColibriStatus, String> {
    let _guard = colibri.op_lock.lock().await;
    if colibri.shutting_down.load(Ordering::Acquire) {
        return Err("Colibri startup was cancelled because ORBIT is shutting down.".into());
    }
    let start_generation = colibri.start_generation.load(Ordering::Acquire);
    let settings = load_settings(pool).await?;
    let base_url = settings.base_url();

    // If a server is already responding on this port, adopt/refresh it cleanly.
    if let Some(models) = probe_running_models(&base_url, Duration::from_millis(600)).await {
        if colibri.start_was_cancelled(start_generation) {
            return Err("Colibri startup was cancelled because ORBIT is shutting down.".into());
        }
        agent_state.set_colibri_base_url(Some(base_url));
        schedule_warmup(agent_state, colibri, models);
        return compute_status(pool, colibri).await;
    }

    let (coli_path, _) = locate_coli_executable(&settings).ok_or_else(|| {
        "Colibri is not installed yet. Click 'Install Colibri' or choose an existing install directory."
            .to_string()
    })?;

    let py = tokio::task::spawn_blocking(detect_python3)
        .await
        .ok()
        .flatten();
    let Some((python_bin, _)) = py else {
        return Err(
            "Python 3 is required to run Colibri's `coli serve` OpenAI gateway (`python3` not found in PATH)."
                .to_string(),
        );
    };

    if colibri.start_was_cancelled(start_generation) {
        return Err("Colibri startup was cancelled because ORBIT is shutting down.".into());
    }
    let spec = build_serve_command_spec(&coli_path, &settings, Some(&python_bin))?;

    // Stop any stale managed child before launching a fresh one.
    let prev_child = colibri.inner.lock().ok().and_then(|mut g| g.child.take());
    if let Some(prev) = prev_child {
        tokio::task::spawn_blocking(move || terminate_child_gracefully(prev))
            .await
            .ok();
    }

    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .current_dir(&spec.working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in &spec.envs {
        cmd.env(k, v);
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "Could not launch Colibri (`{}`): {e}",
            spec.program.display()
        )
    })?;

    if let Some(stdout) = child.stdout.take() {
        let logs_ref = Arc::clone(&colibri.inner);
        std::thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                ColibriState::push_log(&logs_ref, line);
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let logs_ref = Arc::clone(&colibri.inner);
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                ColibriState::push_log(&logs_ref, line);
            }
        });
    }

    let child_to_stop = match colibri.inner.lock() {
        Ok(mut guard) if !colibri.start_was_cancelled(start_generation) => {
            guard.logs.clear();
            guard.last_error = None;
            guard.starting = true;
            guard.port = settings.port;
            guard.child = Some(child);
            None
        }
        Ok(_) => Some((
            child,
            "Colibri startup was cancelled because ORBIT is shutting down.",
        )),
        Err(_) => Some((
            child,
            "Colibri state is unavailable; the server was stopped.",
        )),
    };
    if let Some((child, reason)) = child_to_stop {
        tokio::task::spawn_blocking(move || terminate_child_gracefully(child))
            .await
            .map_err(|error| {
                format!("Failed stopping Colibri after startup cancellation: {error}")
            })?;
        return Err(reason.into());
    }

    // Poll `/v1/models` until ready (up to 45s for initial model metadata mapping).
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut ready = false;
    let mut loaded_models = Vec::new();
    while Instant::now() < deadline {
        let (pid, _, last_err, _, _) = colibri.sync_child_liveness();
        if pid.is_none() {
            if let Ok(mut guard) = colibri.inner.lock() {
                guard.starting = false;
            }
            return Err(last_err.unwrap_or_else(|| {
                "Colibri server exited unexpectedly during startup.".to_string()
            }));
        }

        if let Some(models) = probe_running_models(&base_url, Duration::from_millis(800)).await {
            loaded_models = models;
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(350)).await;
    }

    if let Ok(mut guard) = colibri.inner.lock() {
        guard.starting = false;
        if !ready {
            guard.last_error = Some(
                "Timed out waiting for Colibri `/v1/models` readiness. Check server logs below."
                    .to_string(),
            );
        }
    }

    if ready {
        agent_state.set_colibri_base_url(Some(base_url));
        schedule_warmup(agent_state, colibri, loaded_models);
    } else {
        let stale = colibri.inner.lock().ok().and_then(|mut g| g.child.take());
        if let Some(c) = stale {
            tokio::task::spawn_blocking(move || terminate_child_gracefully(c))
                .await
                .ok();
        }
        return Err(
            "Colibri did not become ready within 45 seconds. Check the model path and server logs."
                .to_string(),
        );
    }

    compute_status(pool, colibri).await
}

pub async fn stop_managed_server(
    pool: &SqlitePool,
    colibri: &ColibriState,
    agent_state: &AgentState,
) -> Result<ColibriStatus, String> {
    let _guard = colibri.op_lock.lock().await;
    let child_opt = colibri.inner.lock().ok().and_then(|mut g| {
        g.starting = false;
        g.last_error = None;
        g.child.take()
    });
    if let Some(child) = child_opt {
        tokio::task::spawn_blocking(move || terminate_child_gracefully(child))
            .await
            .map_err(|e| format!("Failed stopping Colibri server: {e}"))?;
    }
    agent_state.set_colibri_base_url(None);
    compute_status(pool, colibri).await
}

// ---------------------------------------------------------------------------
// Tauri IPC Commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn get_colibri_status(
    db: tauri::State<'_, DbState>,
    colibri: tauri::State<'_, ColibriState>,
    agent_state: tauri::State<'_, AgentState>,
) -> Result<ColibriStatus, String> {
    let status = compute_status(&db.pool, &colibri).await?;
    if status.phase == "running" {
        agent_state.set_colibri_base_url(Some(status.base_url.clone()));
    }
    Ok(status)
}

#[tauri::command]
pub async fn save_colibri_settings(
    db: tauri::State<'_, DbState>,
    colibri: tauri::State<'_, ColibriState>,
    agent_state: tauri::State<'_, AgentState>,
    settings: ColibriSettings,
) -> Result<ColibriStatus, String> {
    let prev = load_settings(&db.pool).await?;
    let saved = save_settings(&db.pool, settings).await?;

    let was_managed_running = colibri.inner.lock().ok().is_some_and(|g| g.child.is_some());

    let needs_restart = was_managed_running
        && (prev.port != saved.port
            || prev.active_model_path != saved.active_model_path
            || prev.context_length != saved.context_length
            || prev.cache_cap != saved.cache_cap
            || prev.extra_args != saved.extra_args);

    if needs_restart && !saved.active_model_path.is_empty() {
        let _ = stop_managed_server(&db.pool, &colibri, &agent_state).await;
        return start_managed_server(&db.pool, &colibri, &agent_state).await;
    }

    compute_status(&db.pool, &colibri).await
}

#[tauri::command]
pub async fn scan_colibri_models(
    db: tauri::State<'_, DbState>,
    models_dir: Option<String>,
) -> Result<Vec<ColibriModelEntry>, String> {
    let settings = load_settings(&db.pool).await?;
    let root_str = models_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| settings.models_dir.trim());
    let root = if root_str.is_empty() {
        default_colibri_models_dir()
    } else {
        PathBuf::from(root_str)
    };
    let active_extra = (!settings.active_model_path.is_empty())
        .then(|| PathBuf::from(&settings.active_model_path));

    tokio::task::spawn_blocking(move || scan_model_containers(&root, active_extra.as_deref()))
        .await
        .map_err(|e| format!("Model scan worker failed: {e}"))
}

#[tauri::command]
pub async fn start_colibri_server(
    db: tauri::State<'_, DbState>,
    colibri: tauri::State<'_, ColibriState>,
    agent_state: tauri::State<'_, AgentState>,
) -> Result<ColibriStatus, String> {
    colibri.prepare_for_start();
    start_managed_server(&db.pool, &colibri, &agent_state).await
}

#[tauri::command]
pub async fn stop_colibri_server(
    db: tauri::State<'_, DbState>,
    colibri: tauri::State<'_, ColibriState>,
    agent_state: tauri::State<'_, AgentState>,
) -> Result<ColibriStatus, String> {
    stop_managed_server(&db.pool, &colibri, &agent_state).await
}

#[tauri::command]
pub async fn run_colibri_doctor(db: tauri::State<'_, DbState>) -> Result<String, String> {
    let settings = load_settings(&db.pool).await?;
    let (coli_path, _) = locate_coli_executable(&settings)
        .ok_or_else(|| "Colibri is not installed yet.".to_string())?;

    let active_model = settings.active_model_path.clone();
    tokio::task::spawn_blocking(move || {
        let py = detect_python3();
        let ext = coli_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        let mut cmd = if cfg!(windows) && matches!(ext.as_str(), "cmd" | "bat") {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(&coli_path);
            c
        } else if ext == "py" || (cfg!(windows) && ext.is_empty()) {
            let py_bin = py
                .as_ref()
                .map(|(b, _)| b.as_str())
                .unwrap_or(if cfg!(windows) { "python" } else { "python3" });
            let mut c = Command::new(py_bin);
            c.arg(&coli_path);
            c
        } else {
            Command::new(&coli_path)
        };

        cmd.arg("doctor")
            .env("PATH", augmented_path_env())
            .current_dir(coli_path.parent().unwrap_or_else(|| Path::new(".")));
        crate::command_no_window(&mut cmd);
        if !active_model.is_empty() {
            cmd.env("COLI_MODEL", &active_model);
        }

        let output = cmd
            .output()
            .map_err(|e| format!("Failed running `coli doctor`: {e}"))?;
        let mut text = String::from_utf8_lossy(&output.stdout).to_string();
        let err_text = String::from_utf8_lossy(&output.stderr);
        if !err_text.trim().is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(err_text.trim());
        }
        let trimmed = text.trim().to_string();
        Ok(if trimmed.is_empty() {
            format!("`coli doctor` exited with {}", output.status)
        } else {
            trimmed
        })
    })
    .await
    .map_err(|e| format!("Doctor task failed: {e}"))?
}

#[tauri::command]
pub async fn install_colibri_runtime(
    app: tauri::AppHandle,
    db: tauri::State<'_, DbState>,
    colibri: tauri::State<'_, ColibriState>,
    agent_state: tauri::State<'_, AgentState>,
) -> Result<ColibriStatus, String> {
    let _guard = colibri.op_lock.lock().await;
    let settings = load_settings(&db.pool).await?;
    let target_dir = if settings.install_dir.trim().is_empty() {
        default_colibri_install_dir()
    } else {
        PathBuf::from(settings.install_dir.trim())
    };

    let emit_progress = |phase: &str, version: &str, dl: u64, total: Option<u64>, msg: String| {
        let _ = app.emit(
            "colibri:install-progress",
            ColibriInstallProgress {
                phase: phase.to_string(),
                version: version.to_string(),
                downloaded_bytes: dl,
                total_bytes: total,
                message: msg,
            },
        );
    };

    emit_progress(
        "checking",
        "",
        0,
        None,
        "Checking latest Colibri release on GitHub…".into(),
    );

    let client = reqwest::Client::builder()
        .user_agent("ORBIT-Harness")
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| format!("Could not initialize HTTP client: {e}"))?;

    let release: GitHubRelease = client
        .get(GITHUB_LATEST_RELEASE_URL)
        .send()
        .await
        .map_err(|e| format!("Could not reach GitHub Releases: {e}"))?
        .error_for_status()
        .map_err(|e| format!("GitHub Releases returned an error: {e}"))?
        .json()
        .await
        .map_err(|e| format!("Unexpected GitHub release metadata: {e}"))?;

    let nvidia = tokio::task::spawn_blocking(has_nvidia_gpu)
        .await
        .unwrap_or(false);
    let asset = select_release_asset(
        std::env::consts::OS,
        std::env::consts::ARCH,
        nvidia,
        &release.assets,
    )?;

    let asset_name = asset.name.clone();
    let asset_url = asset.browser_download_url.clone();
    let version = release.tag_name.clone();

    // Stop any running managed server before replacing binaries on disk.
    let prev_child = colibri.inner.lock().ok().and_then(|mut g| {
        g.starting = false;
        g.child.take()
    });
    if let Some(child) = prev_child {
        agent_state.set_colibri_base_url(None);
        tokio::task::spawn_blocking(move || terminate_child_gracefully(child))
            .await
            .ok();
    }

    let mut resp = client
        .get(&asset_url)
        .send()
        .await
        .map_err(|e| format!("Download failed for {asset_name}: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Download HTTP error for {asset_name}: {e}"))?;

    let total_bytes = resp
        .content_length()
        .or_else(|| (asset.size > 0).then_some(asset.size));
    let mut buffer = Vec::with_capacity(total_bytes.unwrap_or(8 * 1024 * 1024) as usize);
    let mut last_emit = Instant::now();

    emit_progress(
        "downloading",
        &version,
        0,
        total_bytes,
        format!("Downloading {asset_name}…"),
    );

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Stream interrupted while downloading {asset_name}: {e}"))?
    {
        buffer.extend_from_slice(&chunk);
        if last_emit.elapsed() >= Duration::from_millis(120) {
            emit_progress(
                "downloading",
                &version,
                buffer.len() as u64,
                total_bytes,
                format!("Downloading {asset_name}…"),
            );
            last_emit = Instant::now();
        }
    }

    emit_progress(
        "extracting",
        &version,
        buffer.len() as u64,
        total_bytes,
        format!("Extracting {asset_name}…"),
    );

    let target_clone = target_dir.clone();
    let version_clone = version.clone();
    let is_zip = asset_name.to_ascii_lowercase().ends_with(".zip");

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let parent = target_clone
            .parent()
            .ok_or_else(|| "Invalid install directory".to_string())?;
        fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;

        let staging = parent.join(format!(
            ".colibri-staging-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        ));
        if staging.exists() {
            let _ = fs::remove_dir_all(&staging);
        }

        let extract_res = if is_zip {
            extract_zip_safely(&buffer, &staging)
        } else {
            extract_tar_gz_safely(&buffer, &staging)
        };
        if let Err(err) = extract_res {
            let _ = fs::remove_dir_all(&staging);
            return Err(err);
        }

        if find_coli_in_dir(&staging).is_none() {
            let _ = fs::remove_dir_all(&staging);
            return Err(
                "Downloaded archive did not contain the `coli` launcher executable.".to_string(),
            );
        }

        let _ = fs::write(staging.join(VERSION_MARKER_FILE), &version_clone);

        if target_clone.exists() {
            fs::remove_dir_all(&target_clone).map_err(|e| {
                format!(
                    "Could not replace existing Colibri directory {}: {e}",
                    target_clone.display()
                )
            })?;
        }
        fs::rename(&staging, &target_clone).map_err(|e| {
            format!(
                "Could not finalize Colibri install into {}: {e}",
                target_clone.display()
            )
        })?;
        Ok(())
    })
    .await
    .map_err(|e| format!("Extraction worker failed: {e}"))??;

    emit_progress(
        "done",
        &version,
        total_bytes.unwrap_or(0),
        total_bytes,
        format!("Installed Colibri {version}"),
    );

    compute_status(&db.pool, &colibri).await
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;

    fn sample_assets() -> Vec<GitHubReleaseAsset> {
        vec![
            GitHubReleaseAsset {
                name: "colibri-v2.4.0-macos-arm64.tar.gz".into(),
                browser_download_url: "https://example.com/macos.tar.gz".into(),
                size: 100,
            },
            GitHubReleaseAsset {
                name: "colibri-v2.4.0-linux-x86_64.tar.gz".into(),
                browser_download_url: "https://example.com/linux.tar.gz".into(),
                size: 100,
            },
            GitHubReleaseAsset {
                name: "colibri-v2.4.0-windows-x86_64.zip".into(),
                browser_download_url: "https://example.com/win.zip".into(),
                size: 100,
            },
            GitHubReleaseAsset {
                name: "colibri-v2.4.0-windows-x86_64-cuda.zip".into(),
                browser_download_url: "https://example.com/win-cuda.zip".into(),
                size: 200,
            },
        ]
    }

    #[test]
    fn selects_correct_release_asset_per_platform_and_gpu() {
        let assets = sample_assets();

        let mac = select_release_asset("macos", "aarch64", false, &assets).unwrap();
        assert_eq!(mac.name, "colibri-v2.4.0-macos-arm64.tar.gz");

        assert!(select_release_asset("macos", "x86_64", false, &assets).is_err());

        let linux = select_release_asset("linux", "x86_64", false, &assets).unwrap();
        assert_eq!(linux.name, "colibri-v2.4.0-linux-x86_64.tar.gz");

        let win_cpu = select_release_asset("windows", "x86_64", false, &assets).unwrap();
        assert_eq!(win_cpu.name, "colibri-v2.4.0-windows-x86_64.zip");

        let win_cuda = select_release_asset("windows", "x86_64", true, &assets).unwrap();
        assert_eq!(win_cuda.name, "colibri-v2.4.0-windows-x86_64-cuda.zip");
    }

    #[test]
    fn tar_gz_extraction_flattens_nested_root_and_preserves_exec_bits() {
        let mut tar_buf = Vec::new();
        {
            let enc = GzEncoder::new(&mut tar_buf, Compression::fast());
            let mut builder = tar::Builder::new(enc);

            let script = b"#!/usr/bin/env python3\nprint('ok')\n";
            let mut header = tar::Header::new_gnu();
            header.set_size(script.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "colibri-v2.4.0-macos-arm64/coli", &script[..])
                .unwrap();

            let srv = b"# openai_server.py\n";
            let mut h2 = tar::Header::new_gnu();
            h2.set_size(srv.len() as u64);
            h2.set_mode(0o644);
            h2.set_cksum();
            builder
                .append_data(
                    &mut h2,
                    "colibri-v2.4.0-macos-arm64/openai_server.py",
                    &srv[..],
                )
                .unwrap();

            builder.into_inner().unwrap().finish().unwrap();
        }

        let tmp = tempfile::tempdir().unwrap();
        extract_tar_gz_safely(&tar_buf, tmp.path()).unwrap();

        let coli = tmp.path().join("coli");
        assert!(coli.is_file());
        assert!(tmp.path().join("openai_server.py").is_file());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&coli).unwrap().permissions().mode();
            assert_ne!(mode & 0o111, 0);
        }
    }

    #[test]
    fn rejects_archive_path_traversal() {
        assert!(sanitize_archive_rel_path(Path::new("../etc/passwd")).is_err());
        assert!(sanitize_archive_rel_path(Path::new("a/../../b")).is_err());
        assert_eq!(
            sanitize_archive_rel_path(Path::new("./c/coli")).unwrap(),
            PathBuf::from("c/coli")
        );
    }

    #[test]
    fn scans_colibri_model_containers_and_extracts_architecture() {
        let tmp = tempfile::tempdir().unwrap();
        let org_dir = tmp.path().join("Colibri-Engine");
        let model_dir = org_dir.join("Qwen3-Coder-30B-A3B-colibri-int4");
        fs::create_dir_all(&model_dir).unwrap();

        fs::write(
            model_dir.join("config.json"),
            r#"{"architectures":["Qwen3MoeForCausalLM"]}"#,
        )
        .unwrap();
        fs::write(model_dir.join("model-00001.safetensors"), vec![0u8; 4096]).unwrap();
        fs::write(model_dir.join("model-00002.safetensors"), vec![0u8; 2048]).unwrap();

        // Non-model folder should be ignored
        let junk = tmp.path().join("notes");
        fs::create_dir_all(&junk).unwrap();
        fs::write(junk.join("readme.txt"), "hello").unwrap();

        let found = scan_model_containers(tmp.path(), None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Qwen3-Coder-30B-A3B-colibri-int4");
        assert_eq!(found[0].shard_count, 2);
        assert!(found[0].size_bytes >= 6144);
        assert_eq!(
            found[0].architecture.as_deref(),
            Some("Qwen3MoeForCausalLM")
        );
    }

    #[test]
    fn builds_serve_command_with_tool_salvage_and_optional_flags() {
        let tmp = tempfile::tempdir().unwrap();
        let coli = tmp.path().join("coli");
        fs::write(&coli, "#!/usr/bin/env python3\n").unwrap();
        let model_dir = tmp.path().join("glm53_i4");
        fs::create_dir_all(&model_dir).unwrap();

        let settings = ColibriSettings {
            install_dir: String::new(),
            models_dir: String::new(),
            active_model_path: model_dir.to_string_lossy().to_string(),
            port: 11435,
            context_length: Some(32768),
            cache_cap: "12".into(),
            auto_start: false,
            extra_args: "--temp 0.2".into(),
        };

        let spec = build_serve_command_spec(&coli, &settings, Some("python3")).unwrap();
        assert!(spec.args.contains(&"serve".to_string()));
        assert!(spec.args.contains(&"11435".to_string()));
        assert!(spec.args.contains(&"32768".to_string()));
        assert!(spec.args.contains(&"12".to_string()));
        assert!(spec.args.contains(&"--ram".to_string()));
        assert!(spec.args.contains(&"--temp".to_string()));
        assert!(
            spec.envs
                .contains(&("COLI_TOOL_SALVAGE".to_string(), "1".to_string()))
        );
        assert!(
            !spec
                .envs
                .iter()
                .any(|(key, _)| key == "QWEN_EXPERT_CACHE_BYTES" || key == "Q36_MAXT")
        );
    }

    #[test]
    fn expert_cache_cap_defaults_to_auto_and_rejects_non_slot_values() {
        assert_eq!(explicit_cache_cap("").unwrap(), None);
        assert_eq!(explicit_cache_cap("0").unwrap(), None);
        assert_eq!(explicit_cache_cap(" 12 ").unwrap(), Some("12".to_string()));
        assert!(explicit_cache_cap("12G").is_err());
        assert!(is_qwen36_model("/models/Qwen3.6-30B"));
        assert!(!is_qwen36_model("/models/Qwen3-Coder-30B"));
    }

    #[cfg(unix)]
    #[test]
    fn shutdown_waits_for_or_kills_remaining_process_group_members() {
        use std::os::unix::process::CommandExt;

        let tmp = tempfile::tempdir().unwrap();
        let child_pid_path = tmp.path().join("child.pid");
        let script = format!(
            "trap 'exit 0' TERM; (trap '' TERM; exec sleep 30) & echo $! > '{}'; wait",
            child_pid_path.display()
        );
        let mut command = Command::new("sh");
        command.args(["-c", &script]).process_group(0);
        let child = command.spawn().expect("spawn process group");
        let state = ColibriState::new();
        state.inner.lock().unwrap().child = Some(child);

        let deadline = Instant::now() + Duration::from_secs(2);
        let descendant_pid = loop {
            if let Ok(pid) = fs::read_to_string(&child_pid_path)
                && let Ok(pid) = pid.trim().parse::<i32>()
            {
                break pid;
            }
            assert!(Instant::now() < deadline, "shell did not start descendant");
            std::thread::sleep(Duration::from_millis(10));
        };

        state.shutdown_blocking();

        let descendant_running = unsafe {
            libc::kill(descendant_pid, 0) == 0
                || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
        };
        assert!(
            !descendant_running,
            "orphaned Colibri child is still running"
        );
        assert!(state.shutting_down.load(Ordering::Acquire));
    }

    #[cfg(unix)]
    #[test]
    fn shutdown_cancels_pending_start_and_explicit_start_reenables_it() {
        let state = ColibriState::new();
        let generation = state.start_generation.load(Ordering::Acquire);

        state.shutdown_blocking();
        assert!(state.start_was_cancelled(generation));

        state.prepare_for_start();
        let next_generation = state.start_generation.load(Ordering::Acquire);
        assert!(!state.start_was_cancelled(next_generation));
    }

    #[test]
    fn uses_auto_resource_planning_and_only_overrides_explicit_qwen36_context() {
        let tmp = tempfile::tempdir().unwrap();
        let coli = tmp.path().join("coli");
        fs::write(&coli, "#!/usr/bin/env python3\n").unwrap();
        let model_dir = tmp.path().join("Qwen3.6-30B");
        fs::create_dir_all(&model_dir).unwrap();
        let settings = ColibriSettings {
            active_model_path: model_dir.to_string_lossy().to_string(),
            context_length: Some(24576),
            ..ColibriSettings::default()
        };

        let spec = build_serve_command_spec(&coli, &settings, Some("python3")).unwrap();
        assert!(spec.args.windows(2).any(|pair| pair == ["--ram", "0"]));
        assert!(spec.args.windows(2).any(|pair| pair == ["--ctx", "24576"]));
        assert!(!spec.args.iter().any(|arg| arg == "--cap"));
        assert!(
            spec.envs
                .contains(&("Q36_MAXT".to_string(), "24576".to_string()))
        );
        assert!(
            !spec
                .envs
                .iter()
                .any(|(key, _)| key == "QWEN_EXPERT_CACHE_BYTES")
        );

        let auto_settings = ColibriSettings {
            active_model_path: model_dir.to_string_lossy().to_string(),
            ..ColibriSettings::default()
        };
        let auto_spec = build_serve_command_spec(&coli, &auto_settings, Some("python3")).unwrap();
        assert!(auto_spec.args.windows(2).any(|pair| pair == ["--ctx", "0"]));
        assert!(!auto_spec.args.iter().any(|arg| arg == "--cap"));
        assert!(!auto_spec.envs.iter().any(|(key, _)| key == "Q36_MAXT"));
    }

    #[tokio::test]
    async fn settings_persist_and_normalize_in_sqlite() {
        let pool = crate::db::init_pool(&tempfile::tempdir().unwrap().path().join("test.db"))
            .await
            .unwrap();

        let def = load_settings(&pool).await.unwrap();
        assert_eq!(def.port, DEFAULT_COLIBRI_PORT);
        assert!(!def.auto_start);

        let updated = save_settings(
            &pool,
            ColibriSettings {
                install_dir: " /opt/colibri ".into(),
                models_dir: " /nvme/models ".into(),
                active_model_path: "/nvme/models/qwen3".into(),
                port: 80, // < 1024 -> normalized back to 11435
                context_length: Some(16384),
                cache_cap: " 8 ".into(),
                auto_start: true,
                extra_args: String::new(),
            },
        )
        .await
        .unwrap();

        assert_eq!(updated.port, DEFAULT_COLIBRI_PORT);
        assert_eq!(updated.install_dir, "/opt/colibri");
        assert_eq!(updated.cache_cap, "8");
        assert!(updated.auto_start);

        let reloaded = load_settings(&pool).await.unwrap();
        assert_eq!(reloaded, updated);
    }
}
