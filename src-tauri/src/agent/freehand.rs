//! Freehand minimal execution profile (arXiv:2612.02442v2).
//!
//! Designed for frontier models: exposes a ~200-word non-prescriptive system
//! prompt, a single `bash(command, timeout_s?)` primitive, an editable native-
//! format `transcript.json` for model-side context self-management, and a
//! purely factual one-line resource meter footer.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// Default per-command timeout in seconds when the model omits `timeout_s`.
pub const DEFAULT_TIMEOUT_S: u64 = 120;
/// Minimum allowed per-command timeout in seconds.
pub const MIN_TIMEOUT_S: u64 = 1;
/// Maximum allowed per-command timeout in seconds (24 hours).
pub const MAX_TIMEOUT_S: u64 = 86_400;

/// Detected shell and fast CLI tools available on the host OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCliEnv {
    pub os_name: &'static str,
    pub shell: &'static str,
    pub tools: Vec<&'static str>,
}

impl HostCliEnv {
    /// Format a compact one-line capability summary for the Freehand prompt.
    pub fn format_summary(&self) -> String {
        let tools = if self.tools.is_empty() {
            "none detected".to_string()
        } else {
            self.tools.join(", ")
        };
        format!("Env: {} ({}) | Tools: {}", self.os_name, self.shell, tools)
    }
}

/// Candidate CLI tools probed on `PATH` (cross-platform, zero subprocess overhead).
const PROBED_CLI_TOOLS: &[&str] = &[
    "rg",
    "fd",
    "grep",
    "find",
    "git",
    "python3",
    "python",
    "node",
    "cargo",
    "pdftotext",
];

fn command_exists_on_path(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return true;
        }
        #[cfg(windows)]
        {
            if dir.join(format!("{name}.exe")).is_file()
                || dir.join(format!("{name}.cmd")).is_file()
                || dir.join(format!("{name}.bat")).is_file()
            {
                return true;
            }
        }
    }
    false
}

/// Detect the host OS, preferred shell, and available CLI tools.
pub fn probe_host_cli_env() -> HostCliEnv {
    let os_name = if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else {
        "Linux"
    };

    let shell = if cfg!(windows) {
        if command_exists_on_path("bash") {
            "bash"
        } else {
            "powershell"
        }
    } else if command_exists_on_path("bash") {
        "bash"
    } else {
        "sh"
    };

    let tools = PROBED_CLI_TOOLS
        .iter()
        .copied()
        .filter(|tool| command_exists_on_path(tool))
        .collect();

    HostCliEnv {
        os_name,
        shell,
        tools,
    }
}

/// Build the Freehand ~200-word runtime system prompt with a 1-line OS/CLI summary.
pub fn build_system_prompt_with_env(
    transcript_path: &Path,
    image_part_hint: &str,
    env: &HostCliEnv,
) -> String {
    format!(
        "{base}\n\n{summary}",
        base = build_system_prompt(transcript_path, image_part_hint),
        summary = env.format_summary(),
    )
}

/// Build the Freehand ~200-word runtime system prompt.
///
/// Leaves strategy, execution, and memory management entirely to the model.
pub fn build_system_prompt(transcript_path: &Path, image_part_hint: &str) -> String {
    format!(
        "You are a coding agent. You run inside a minimal framework: one loop that sends this \
conversation to you, executes the tools you call, and appends their results. Nothing else is \
decided for you. How you approach the task, how you use your context, and so on are all yours \
to manage. We do not restrict how you complete the task; your goal is to complete it as \
efficiently and accurately as possible, giving it your best effort.\n\n\
Tool: bash.\n\n\
Your editable context is stored in {path}. The framework writes it after every turn. You can \
edit it to remove, shorten or reorganize anything; if the file changes, your version is what \
gets sent next. Good context management should reduce overhead and remove irrelevant \
information from the context so you can stay more focused and do better work. To view an \
image, add it as {img} to {path}; you will see it on the next turn.\n\n\
After each turn the framework appends one line with the turn number, the current context size, \
tokens and cost so far, and elapsed time. When the task is done, reply without calling a tool: \
that reply ends the task, so say what was produced and where.",
        path = transcript_path.display(),
        img = image_part_hint,
    )
}

/// Return the single Freehand `bash(command, timeout_s?)` OpenAI-style tool schema.
pub fn bash_tool_schema() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": "bash",
            "description": "Execute a shell command via bash -lc inside the task working directory and return combined stdout/stderr and exit code.",
            "parameters": {
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": "The bash command string to execute."
                    },
                    "timeout_s": {
                        "type": "integer",
                        "description": "Optional timeout in seconds (1 to 86400). Defaults to 120."
                    }
                },
                "required": ["command"]
            }
        }
    })
}

/// Clamp a model-supplied `timeout_s` into `[MIN_TIMEOUT_S, MAX_TIMEOUT_S]`.
pub fn resolve_timeout_s(requested: Option<u64>) -> u64 {
    requested
        .unwrap_or(DEFAULT_TIMEOUT_S)
        .clamp(MIN_TIMEOUT_S, MAX_TIMEOUT_S)
}

/// Format the purely factual Freehand one-line status footer (no rules/nudges).
pub fn format_meter_line(
    turn: usize,
    context_tokens: usize,
    total_input_tokens: usize,
    cached_input_tokens: usize,
    total_output_tokens: usize,
    cost_usd: f64,
    elapsed_ms: u64,
) -> String {
    let elapsed_min = (elapsed_ms as f64) / 60_000.0;
    format!(
        "[harness] turn {turn} | context {context_tokens} tokens | total in {total_input_tokens} (cached {cached_input_tokens}) out {total_output_tokens} | ${cost_usd:.4} | {elapsed_min:.2} min elapsed"
    )
}

/// Outcome of checking whether the model edited `transcript.json`.
#[derive(Debug, Clone, PartialEq)]
pub enum TranscriptSyncResult {
    /// File was unchanged since last write.
    Unchanged,
    /// Model edited the file to a valid JSON array of message objects.
    Updated(Vec<Value>),
    /// Model edit was malformed; caller should revert and report the error.
    Invalid { error: String },
}

/// Persists the active conversation array as an editable `transcript.json` file.
pub struct TranscriptStore {
    path: PathBuf,
    last_written_raw: Option<String>,
}

impl TranscriptStore {
    /// Create a store writing to `<session_dir>/transcript.json`.
    pub fn new(session_dir: impl AsRef<Path>) -> Self {
        Self {
            path: session_dir.as_ref().join("transcript.json"),
            last_written_raw: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Serialize `messages` to `transcript.json` and remember the exact text written.
    pub fn write(&mut self, messages: &[Value]) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized = serde_json::to_string_pretty(messages)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(&self.path, &serialized)?;
        self.last_written_raw = Some(serialized);
        Ok(())
    }

    /// Check whether the model modified `transcript.json` since the last `write`.
    pub fn sync_from_disk(&mut self) -> TranscriptSyncResult {
        let current = match fs::read_to_string(&self.path) {
            Ok(s) => s,
            Err(e) => {
                return TranscriptSyncResult::Invalid {
                    error: format!("failed to read transcript.json: {e}"),
                };
            }
        };

        if self.last_written_raw.as_deref() == Some(current.as_str()) {
            return TranscriptSyncResult::Unchanged;
        }

        match serde_json::from_str::<Value>(&current) {
            Ok(Value::Array(items)) => {
                self.last_written_raw = Some(current);
                TranscriptSyncResult::Updated(items)
            }
            Ok(_) => TranscriptSyncResult::Invalid {
                error: "transcript.json must remain a JSON array of message objects".to_string(),
            },
            Err(e) => TranscriptSyncResult::Invalid {
                error: format!("transcript.json is not valid JSON: {e}"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_session_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("orbit_freehand_{name}_{nanos}"))
    }

    #[test]
    fn timeout_clamping() {
        assert_eq!(resolve_timeout_s(None), DEFAULT_TIMEOUT_S);
        assert_eq!(resolve_timeout_s(Some(0)), MIN_TIMEOUT_S);
        assert_eq!(resolve_timeout_s(Some(300)), 300);
        assert_eq!(resolve_timeout_s(Some(999_999)), MAX_TIMEOUT_S);
    }

    #[test]
    fn prompt_contains_path_and_image_hint() {
        let p = build_system_prompt(Path::new("/tmp/t.json"), "an `image_url` part");
        assert!(p.contains("/tmp/t.json"));
        assert!(p.contains("an `image_url` part"));
        assert!(p.contains("Nothing else is decided for you."));
    }

    #[test]
    fn host_cli_env_formats_summary() {
        let env = HostCliEnv {
            os_name: "macOS",
            shell: "bash",
            tools: vec!["rg", "git", "cargo"],
        };
        assert_eq!(
            env.format_summary(),
            "Env: macOS (bash) | Tools: rg, git, cargo"
        );

        let empty = HostCliEnv {
            os_name: "Windows",
            shell: "powershell",
            tools: vec![],
        };
        assert_eq!(
            empty.format_summary(),
            "Env: Windows (powershell) | Tools: none detected"
        );

        let probed = probe_host_cli_env();
        assert!(!probed.os_name.is_empty());
        assert!(!probed.shell.is_empty());
    }

    #[test]
    fn meter_line_is_factual() {
        let line = format_meter_line(4, 1234, 5000, 3200, 600, 0.0425, 90_000);
        assert_eq!(
            line,
            "[harness] turn 4 | context 1234 tokens | total in 5000 (cached 3200) out 600 | $0.0425 | 1.50 min elapsed"
        );
    }

    #[test]
    fn transcript_sync_detects_edit_and_rejects_bad_json() {
        let dir = temp_session_dir("sync");
        let mut store = TranscriptStore::new(&dir);
        let initial = vec![json!({"role": "user", "content": "hi"})];
        store.write(&initial).unwrap();

        assert_eq!(store.sync_from_disk(), TranscriptSyncResult::Unchanged);

        let edited = vec![json!({"role": "user", "content": "pruned"})];
        fs::write(store.path(), serde_json::to_string(&edited).unwrap()).unwrap();
        assert_eq!(
            store.sync_from_disk(),
            TranscriptSyncResult::Updated(edited)
        );

        fs::write(store.path(), "{not valid json").unwrap();
        assert!(matches!(
            store.sync_from_disk(),
            TranscriptSyncResult::Invalid { .. }
        ));

        let _ = fs::remove_dir_all(&dir);
    }
}
