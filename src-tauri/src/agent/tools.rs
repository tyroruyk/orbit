//! The tools the coding agent can call.
//!
//! Most tools here are **read-only**. Two of them — `write_file` and
//! `edit_file` — change files, and both are gated by the permission rules and
//! the per-action approval flow in [`crate::agent`]. Files are reached through
//! [`Workspace`], which confines access to the folder the user chose.
//!
//! The set combines three kinds of tool:
//!
//! * **Textual** — `read_file`, `list_dir`, `search_code` for looking at source.
//! * **Structural** — `find_symbol`, `get_callers`, `get_callees`, `explain_symbol`,
//!   and `query_graph`, which read the code knowledge graph built by
//!   [`crate::code_graph`]. These answer "who calls this?" and "what does this
//!   touch?" without the agent having to grep the whole tree.
//! * **Mutating** — `write_file` and `edit_file`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::agent::workspace::Workspace;
use crate::code_graph::{
    self, CodeGraphData, explain_node, node_to_json, query_graph, resolve_node_key, shortest_path,
};

/// Maximum lines returned by a single `read_file` call.
pub const MAX_READ_LINES: usize = 400;
/// Maximum characters returned by a single `read_file` call.
pub const MAX_READ_CHARS: usize = 20_000;
/// Maximum bytes read from a single file.
pub const MAX_TOOL_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Maximum entries returned by `list_dir`.
pub const MAX_LIST_ENTRIES: usize = 500;
/// Maximum depth for `list_dir`.
pub const MAX_LIST_DEPTH: usize = 3;
/// Maximum matches returned by `search_code`.
pub const MAX_SEARCH_RESULTS: usize = 200;
/// Maximum files scanned by `search_code`.
pub const MAX_SEARCH_FILES: usize = 2_000;
/// Maximum characters of stdout/stderr returned by `run_command`.
pub const MAX_COMMAND_OUTPUT_CHARS: usize = 20_000;
/// Maximum bytes a single `write_file` or `edit_file` call may produce.
///
/// A runaway model must not be able to fill the user's disk. A megabyte is far
/// more than a source file needs.
pub const MAX_WRITE_BYTES: usize = 1024 * 1024;

/// The full set of tool schemas offered to the model.
pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "read_skill",
                "description": "Read the full SKILL.md instructions (or a relative reference file such as references/guide.md) for an enabled Agent Skill listed in Available skills.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "The skill name from the Available skills list." },
                        "path": { "type": "string", "description": "Optional relative path inside the skill directory. Defaults to SKILL.md." }
                    },
                    "required": ["name"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Read a source file from the workspace. Returns the lines with their line numbers so you can cite exact locations. Use offset and limit to page through a large file.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Path to the file, relative to the workspace root." },
                        "offset": { "type": "integer", "description": "Zero-based line to start reading from. Defaults to 0." },
                        "limit": { "type": "integer", "description": "Number of lines to read. Defaults to 400." }
                    },
                    "required": ["path"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "list_dir",
                "description": "List the contents of a folder in the workspace as a tree. Use this to orient yourself before reading files.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Folder path relative to the workspace root. Defaults to the root." },
                        "depth": { "type": "integer", "description": "How many levels deep to list. Defaults to 1, maximum 3." }
                    },
                    "required": []
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "search_code",
                "description": "Search the workspace for a literal text string. Returns matching file paths, line numbers, and the matching line. This is a plain substring search, not a regular expression.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "pattern": { "type": "string", "description": "The exact text to search for." },
                        "path": { "type": "string", "description": "Restrict the search to this folder. Defaults to the whole workspace." },
                        "max_results": { "type": "integer", "description": "Maximum number of matches to return. Defaults to 40." }
                    },
                    "required": ["pattern"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "search_workspace",
                "description": "Full-text search across the workspace's indexed documents. Ranks by relevance, matches on prefixes, and ignores accents, so 'cafe' finds 'Café'. Unlike search_code this reads the *contents* of PDFs, Word documents, and spreadsheets. Use this to find what a folder is about before reading files one by one.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "The words to search for. Accents and case are ignored." },
                        "max_results": { "type": "integer", "description": "Maximum number of hits to return. Defaults to 20." }
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "find_symbol",
                "description": "Look up a function, method, class, struct, or other symbol by name using the code knowledge graph. Prefer this over grepping: it returns the definition site, signature, and file directly.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Symbol name, or a qualified name such as Foo::bar." },
                        "kind": { "type": "string", "description": "Optional kind filter: function, method, class, struct, enum, trait, interface, type, constant, module." }
                    },
                    "required": ["name"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "get_callers",
                "description": "List the symbols that call a given symbol, using the code knowledge graph. Use this to understand what would be affected by changing something.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Symbol name, or a qualified name such as Foo::bar." }
                    },
                    "required": ["name"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "get_callees",
                "description": "List the symbols that a given symbol calls, using the code knowledge graph.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Symbol name, or a qualified name such as Foo::bar." }
                    },
                    "required": ["name"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "explain_symbol",
                "description": "Explain a symbol: its definition site, signature, its callers, and the symbols it calls. This is the best single tool for understanding what something does.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Symbol name, or a qualified name such as Foo::bar." }
                    },
                    "required": ["name"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "query_graph",
                "description": "Query the code knowledge graph with a natural-language question and get back the matching symbols plus the relationships around them. Use this for 'how does X work' questions before resorting to reading many files.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "question": { "type": "string", "description": "A natural-language question about the codebase." }
                    },
                    "required": ["question"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "find_path",
                "description": "Find how two symbols are connected in the code knowledge graph. Returns the shortest chain of relationships between them.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "from": { "type": "string", "description": "The symbol the path starts at." },
                        "to": { "type": "string", "description": "The symbol the path ends at." }
                    },
                    "required": ["from", "to"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "run_command",
                "description": "Run a shell command inside the workspace directory and return its exit code, stdout, and stderr. Use this to run tests, builds, linters, git status/diff, or inspect project state.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": { "type": "string", "description": "The shell command to execute." },
                        "cwd": { "type": "string", "description": "Optional directory relative to the workspace root. Defaults to the workspace root." }
                    },
                    "required": ["command"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "write_file",
                "description": "Create a file or replace its entire contents. The user reviews a preview of the change before it is applied. Use this for new files and for whole-file rewrites.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Path to the file, relative to the workspace root." },
                        "content": { "type": "string", "description": "The full new contents of the file." }
                    },
                    "required": ["path", "content"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "edit_file",
                "description": "Replace an exact string in a file. The old_string must appear exactly once, unless replace_all is true. The user reviews a preview of the change before it is applied. Prefer this over write_file for changing part of a file.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Path to the file, relative to the workspace root." },
                        "old_string": { "type": "string", "description": "The exact text to replace." },
                        "new_string": { "type": "string", "description": "The text to put in its place." },
                        "replace_all": { "type": "boolean", "description": "Replace every occurrence instead of requiring a unique match. Defaults to false." }
                    },
                    "required": ["path", "old_string", "new_string"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "delegate",
                "description": "Delegate a self-contained task to a subagent. The subagent works in its own context and returns only its final report, so broad searches and multi-file investigations do not fill your context. Use this for open-ended questions like 'where is X handled' or 'how does this feature work'.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "agent": { "type": "string", "description": "The name of the subagent to use." },
                        "task": { "type": "string", "description": "The complete task for the subagent, including what to report back." }
                    },
                    "required": ["agent", "task"]
                }
            }
        }),
        super::context::manage_context_tool_definition(),
        super::probe::probe_approaches_tool_definition(),
    ]
}

/// Tool definitions exposed in Chat mode (read-only utility tools + optional folder search).
pub fn chat_tool_definitions(has_workspace: bool) -> Vec<Value> {
    let mut defs = vec![
        json!({
            "type": "function",
            "function": {
                "name": "calculate_math",
                "description": "Evaluate an arithmetic expression accurately (+, -, *, /, ^, parentheses, sqrt, abs, sin, cos, tan, ln, log, pi, e).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "expression": { "type": "string", "description": "The math expression to evaluate, e.g. '(12.5 * 4) + sqrt(81)'." }
                    },
                    "required": ["expression"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "convert_units",
                "description": "Convert a numeric value between common units of length, mass/weight, temperature, data size, or time.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "value": { "type": "number", "description": "The numeric value to convert." },
                        "from": { "type": "string", "description": "Source unit (e.g. 'km', 'mi', 'c', 'f', 'kg', 'lb', 'mb', 'gb', 'h', 'min')." },
                        "to": { "type": "string", "description": "Target unit." }
                    },
                    "required": ["value", "from", "to"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "get_current_datetime",
                "description": "Return the current local and UTC date and time.",
                "parameters": {
                    "type": "object",
                    "properties": {}
                }
            }
        }),
    ];

    if has_workspace {
        defs.push(json!({
            "type": "function",
            "function": {
                "name": "search_workspace",
                "description": "Search the attached folder's indexed files (including Markdown, PDFs, DOCX, code, and text) for additional relevant excerpts.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Keywords or phrase to search for." },
                        "limit": { "type": "integer", "description": "Maximum number of hits to return (default 8)." }
                    },
                    "required": ["query"]
                }
            }
        }));
    }

    defs.push(json!({
        "type": "function",
        "function": {
            "name": "todo_list",
            "description": "List all todos for the current session so you can track progress across long-running tasks.",
            "parameters": {
                "type": "object",
                "properties": {}
            }
        }
    }));
    defs.push(json!({
        "type": "function",
        "function": {
            "name": "todo_add",
            "description": "Add a new todo item to the current session's persistent task list.",
            "parameters": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short imperative title for the todo." },
                    "description": { "type": "string", "description": "Optional details or acceptance criteria." },
                    "priority": { "type": "integer", "description": "Optional priority (higher numbers appear first, default 0)." }
                },
                "required": ["title"]
            }
        }
    }));
    defs.push(json!({
        "type": "function",
        "function": {
            "name": "todo_update",
            "description": "Update an existing todo's status (pending, in_progress, done, blocked, skipped), title, description, or priority.",
            "parameters": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "The todo ID returned by todo_list or todo_add." },
                    "status": {
                        "type": "string",
                        "enum": ["pending", "in_progress", "done", "blocked", "skipped"],
                        "description": "New status for the todo."
                    },
                    "title": { "type": "string", "description": "Optional updated title." },
                    "description": { "type": "string", "description": "Optional updated description." },
                    "priority": { "type": "integer", "description": "Optional updated priority." }
                },
                "required": ["id"]
            }
        }
    }));

    defs.push(json!({
        "type": "function",
        "function": {
            "name": "doc_toc",
            "description": "Get a compact Table of Contents (headings and chunk ranges) for an indexed document or the whole workspace so you can navigate large documents without overflowing context.",
            "parameters": {
                "type": "object",
                "properties": {
                    "file_path": { "type": "string", "description": "Optional relative file path or filename to inspect. Omit to list all indexed documents." }
                }
            }
        }
    }));
    defs.push(json!({
        "type": "function",
        "function": {
            "name": "doc_search",
            "description": "Search inside an indexed document (or all workspace documents) for pinpoint snippets with section headings and chunk numbers.",
            "parameters": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Keywords or phrase to find." },
                    "file_path": { "type": "string", "description": "Optional file path or filename to restrict the search." },
                    "limit": { "type": "integer", "description": "Maximum results (default 5, max 10)." }
                },
                "required": ["query"]
            }
        }
    }));
    defs.push(json!({
        "type": "function",
        "function": {
            "name": "doc_read_range",
            "description": "Read an exact range of indexed chunks from a document (max 6 chunks per call) after locating them via doc_toc or doc_search.",
            "parameters": {
                "type": "object",
                "properties": {
                    "file_path": { "type": "string", "description": "Relative file path or filename." },
                    "start_chunk": { "type": "integer", "description": "Starting chunk index (0-based)." },
                    "end_chunk": { "type": "integer", "description": "Ending chunk index (inclusive, capped at start_chunk + 5)." }
                },
                "required": ["file_path", "start_chunk", "end_chunk"]
            }
        }
    }));

    defs
}

/// The names of every tool, used to validate model-proposed calls.
pub fn is_registered_tool(name: &str) -> bool {
    matches!(
        name,
        "read_file"
            | "read_skill"
            | "list_dir"
            | "search_code"
            | "search_workspace"
            | "find_symbol"
            | "get_callers"
            | "get_callees"
            | "explain_symbol"
            | "query_graph"
            | "find_path"
            | "run_command"
            | "write_file"
            | "edit_file"
            | "delegate"
            | "manage_context"
            | "probe_approaches"
            | "calculate_math"
            | "convert_units"
            | "get_current_datetime"
            | "todo_list"
            | "todo_add"
            | "todo_update"
            | "doc_toc"
            | "doc_search"
            | "doc_read_range"
    )
}

/// Resolve common tool-name aliases (e.g. Claude Code / OpenCode style
/// `read`, `write`, `edit`, `bash`) to ORBIT's canonical tool names.
pub fn canonical_tool_name(name: &str) -> &str {
    match name.to_ascii_lowercase().as_str() {
        "read" => "read_file",
        "write" => "write_file",
        "edit" | "multiedit" | "notebookedit" => "edit_file",
        "bash" => "run_command",
        _ => name,
    }
}

/// A one-line description of a tool call, shown in the UI.
pub fn summarize_tool_call(name: &str, arguments: &Value) -> String {
    let text = |key: &str| -> String {
        arguments
            .get(key)
            .and_then(|value| value.as_str())
            .map(|value| value.trim().chars().take(80).collect::<String>())
            .unwrap_or_default()
    };
    match canonical_tool_name(name) {
        "read_file" => {
            let p = text("path");
            let p = if p.is_empty() { text("file_path") } else { p };
            format!("Read {p}")
        }
        "read_skill" => {
            let n = text("name");
            let p = text("path");
            if p.is_empty() || p == "SKILL.md" {
                format!("Read skill: {n}")
            } else {
                format!("Read skill {n}/{p}")
            }
        }
        "list_dir" => {
            let path = text("path");
            if path.is_empty() {
                "List workspace root".into()
            } else {
                format!("List {path}")
            }
        }
        "search_code" => format!("Search for \"{}\"", text("pattern")),
        "search_workspace" => format!("Search workspace for \"{}\"", text("query")),
        "find_symbol" => format!("Find symbol {}", text("name")),
        "get_callers" => format!("Callers of {}", text("name")),
        "get_callees" => format!("Callees of {}", text("name")),
        "explain_symbol" => format!("Explain {}", text("name")),
        "query_graph" => format!("Graph query: {}", text("question")),
        "find_path" => format!("Path {} to {}", text("from"), text("to")),
        "run_command" => format!("Run `{}`", text("command")),
        "write_file" => format!("Write {}", text("path")),
        "edit_file" => format!("Edit {}", text("path")),
        "delegate" => format!("Delegate to {}", text("agent")),
        "manage_context" => format!("Context: {}", text("action")),
        "probe_approaches" => format!("Probe: {}", text("task")),
        "calculate_math" => format!("Calculate {}", text("expression")),
        "convert_units" => format!("Convert {} -> {}", text("from"), text("to")),
        "get_current_datetime" => "Get current date & time".into(),
        "todo_list" => "List session todos".into(),
        "todo_add" => format!("Add todo: {}", text("title")),
        "todo_update" => format!("Update todo {}", text("id")),
        "doc_toc" => {
            let fp = text("file_path");
            if fp.is_empty() {
                "Document TOC".into()
            } else {
                format!("TOC: {fp}")
            }
        }
        "doc_search" => format!("Doc search: \"{}\"", text("query")),
        "doc_read_range" => format!("Read chunks of {}", text("file_path")),
        _ => name.to_string(),
    }
}

/// The outcome of running one agent tool.
#[derive(Debug)]
pub struct ToolOutcome {
    /// Text handed back to the model.
    pub content_for_model: String,
    /// Short human-readable result for the UI.
    pub ui_result: String,
}

/// Execute an agent tool.
pub fn execute_tool(
    workspace: &Workspace,
    graph: Option<&CodeGraphData>,
    name: &str,
    arguments: &Value,
) -> Result<ToolOutcome, String> {
    // Only tools on the registry are reachable. This is the gate that keeps a
    // model from reaching anything else by name.
    let name = canonical_tool_name(name);
    if !is_registered_tool(name) {
        return Err(format!("Unknown tool '{name}'."));
    }
    match name {
        "read_file" => read_file(workspace, arguments),
        "list_dir" => list_dir(workspace, arguments),
        "search_code" => search_code(workspace, arguments),
        "find_symbol" => find_symbol(graph, arguments),
        "get_callers" => get_callers(graph, arguments),
        "get_callees" => get_callees(graph, arguments),
        "explain_symbol" => explain_symbol(graph, arguments),
        "query_graph" => query_graph_tool(graph, arguments),
        "find_path" => find_path(graph, arguments),
        "run_command" => run_command(workspace, arguments),
        "write_file" => write_file(workspace, arguments),
        "edit_file" => edit_file(workspace, arguments),
        "calculate_math" => execute_calculate_math(arguments),
        "convert_units" => execute_convert_units(arguments),
        "get_current_datetime" => execute_get_current_datetime(),
        _ => Err(format!("Unknown tool '{name}'.")),
    }
}

fn execute_calculate_math(arguments: &Value) -> Result<ToolOutcome, String> {
    let expr = arguments
        .get("expression")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing 'expression' argument.".to_string())?;

    let result = crate::chat_rag::evaluate_math(expr)?;
    let formatted = if (result - result.round()).abs() < 1e-12 && result.abs() < 1e15 {
        format!("{}", result.round() as i64)
    } else {
        format!("{result:.10}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    };

    Ok(ToolOutcome {
        content_for_model: format!("{expr} = {formatted}"),
        ui_result: formatted,
    })
}

fn execute_convert_units(arguments: &Value) -> Result<ToolOutcome, String> {
    let value = arguments
        .get("value")
        .and_then(|v| v.as_f64())
        .ok_or_else(|| "Missing numeric 'value' argument.".to_string())?;
    let from = arguments
        .get("from")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing 'from' unit.".to_string())?;
    let to = arguments
        .get("to")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing 'to' unit.".to_string())?;

    let result = crate::chat_rag::convert_units(value, from, to)?;
    let formatted = format!("{result:.6}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string();
    let text = format!("{value} {from} = {formatted} {to}");

    Ok(ToolOutcome {
        content_for_model: text.clone(),
        ui_result: text,
    })
}

fn execute_get_current_datetime() -> Result<ToolOutcome, String> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs() as i64;

    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };

    let iso = format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z");
    Ok(ToolOutcome {
        content_for_model: format!("Current UTC date/time: {iso}"),
        ui_result: iso,
    })
}

/* -------------------------------------------------------------------------- */
/* Textual tools                                                              */
/* -------------------------------------------------------------------------- */

fn read_file(workspace: &Workspace, arguments: &Value) -> Result<ToolOutcome, String> {
    let raw_path = arguments
        .get("path")
        .or_else(|| arguments.get("file_path"))
        .and_then(|value| value.as_str())
        .ok_or_else(|| "Missing string argument 'path'.".to_string())?;

    let resolved = workspace.resolve_readable(raw_path)?;
    let metadata = fs::metadata(&resolved).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("That path is not a file.".into());
    }
    if metadata.len() > MAX_TOOL_FILE_BYTES {
        return Err("That file is too large to read.".into());
    }

    let source = fs::read_to_string(&resolved).map_err(|error| error.to_string())?;
    let lines: Vec<&str> = source.lines().collect();
    let total_lines = lines.len();

    let offset = arguments
        .get("offset")
        .and_then(|value| value.as_u64())
        .unwrap_or(0) as usize;
    let limit = arguments
        .get("limit")
        .and_then(|value| value.as_u64())
        .map(|value| (value as usize).clamp(1, MAX_READ_LINES))
        .unwrap_or(MAX_READ_LINES);

    if offset >= total_lines && total_lines > 0 {
        return Err(format!(
            "That file has {total_lines} lines; offset {offset} is past the end."
        ));
    }

    let end = (offset + limit).min(total_lines);
    let mut body = String::new();
    let mut chars = 0usize;
    for (index, line) in lines.iter().enumerate().take(end).skip(offset) {
        let numbered = format!("{}: {}\n", index + 1, line);
        if chars + numbered.len() > MAX_READ_CHARS {
            body.push_str("... (output truncated)\n");
            break;
        }
        chars += numbered.len();
        body.push_str(&numbered);
    }

    let relative = workspace.display_path(&resolved);
    let truncated = end < total_lines;
    let model_content = json!({
        "path": relative,
        "totalLines": total_lines,
        "lines": body,
        "truncated": truncated,
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!(
            "{} ({total_lines} lines{})",
            relative,
            if truncated { ", partial" } else { "" }
        ),
        content_for_model: model_content,
    })
}

fn list_dir(workspace: &Workspace, arguments: &Value) -> Result<ToolOutcome, String> {
    let raw_path = arguments
        .get("path")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty());

    let resolved = match raw_path {
        Some(path) => workspace.resolve(path)?,
        None => workspace.root().to_path_buf(),
    };
    if !resolved.is_dir() {
        return Err("That path is not a folder.".into());
    }

    let depth = arguments
        .get("depth")
        .and_then(|value| value.as_u64())
        .map(|value| (value as usize).clamp(1, MAX_LIST_DEPTH))
        .unwrap_or(1);

    let mut entries = Vec::new();
    let mut body = String::new();
    collect_entries(workspace, &resolved, depth, 0, &mut entries, &mut body);

    let model_content = json!({
        "path": workspace.display_path(&resolved),
        "entries": entries,
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!("{} entries", entries.len()),
        content_for_model: model_content,
    })
}

fn collect_entries(
    workspace: &Workspace,
    directory: &Path,
    depth: usize,
    level: usize,
    entries: &mut Vec<Value>,
    body: &mut String,
) {
    if level >= depth || entries.len() >= MAX_LIST_ENTRIES {
        return;
    }
    let Ok(read_dir) = fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<_> = read_dir.flatten().map(|entry| entry.path()).collect();
    paths.sort();

    for path in paths {
        if entries.len() >= MAX_LIST_ENTRIES {
            break;
        }
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }

        let relative = workspace.display_path(&path);
        let is_dir = metadata.is_dir();
        entries.push(json!({
            "name": name,
            "path": relative,
            "kind": if is_dir { "dir" } else { "file" },
            "size": if is_dir { Value::Null } else { json!(metadata.len()) },
        }));

        let indent = "  ".repeat(level);
        body.push_str(&format!(
            "{indent}{}{}\n",
            name,
            if is_dir { "/" } else { "" }
        ));

        if is_dir {
            collect_entries(workspace, &path, depth, level + 1, entries, body);
        }
    }
}

fn search_code(workspace: &Workspace, arguments: &Value) -> Result<ToolOutcome, String> {
    let pattern = arguments
        .get("pattern")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'pattern'.".to_string())?;

    let max_results = arguments
        .get("max_results")
        .and_then(|value| value.as_u64())
        .map(|value| (value as usize).clamp(1, MAX_SEARCH_RESULTS))
        .unwrap_or(40);

    let root = match arguments
        .get("path")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        Some(path) => workspace.resolve(path)?,
        None => workspace.root().to_path_buf(),
    };
    if !root.is_dir() {
        return Err("That path is not a folder.".into());
    }

    let mut matches: Vec<Value> = Vec::new();
    let mut files_scanned = 0usize;
    let mut stack = vec![root.clone()];

    while let Some(directory) = stack.pop() {
        if files_scanned >= MAX_SEARCH_FILES || matches.len() >= max_results {
            break;
        }
        let Ok(read_dir) = fs::read_dir(&directory) else {
            continue;
        };
        for entry in read_dir.flatten() {
            if matches.len() >= max_results || files_scanned >= MAX_SEARCH_FILES {
                break;
            }
            let path = entry.path();
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            if metadata.is_dir() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') || name == "node_modules" || name == "target" {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if !metadata.is_file() || metadata.len() > MAX_TOOL_FILE_BYTES {
                continue;
            }
            files_scanned += 1;

            let Ok(source) = fs::read_to_string(&path) else {
                continue;
            };
            if source.contains('\0') {
                continue;
            }
            let relative = workspace.display_path(&path);
            for (index, line) in source.lines().enumerate() {
                if !line.contains(pattern) {
                    continue;
                }
                matches.push(json!({
                    "path": relative,
                    "line": index + 1,
                    "text": line.trim().chars().take(240).collect::<String>(),
                }));
                if matches.len() >= max_results {
                    break;
                }
            }
        }
    }

    let model_content = json!({
        "pattern": pattern,
        "matchCount": matches.len(),
        "filesScanned": files_scanned,
        "matches": matches,
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!("{} matches", matches.len()),
        content_for_model: model_content,
    })
}

/* -------------------------------------------------------------------------- */
/* Full-text search                                                           */
/* -------------------------------------------------------------------------- */

/// Run a full-text search over the workspace's indexed documents.
///
/// The index is built by [`crate::search::index_workspace`], so this returns
/// nothing until the workspace has been indexed. It is exposed as a tool
/// because it is the fastest way for a model to find out what a folder of
/// notes is about.
pub async fn search_workspace(
    pool: &sqlx::SqlitePool,
    workspace_key: &str,
    arguments: &Value,
) -> Result<ToolOutcome, String> {
    let query = arguments
        .get("query")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'query'.".to_string())?;

    let max_results = arguments
        .get("max_results")
        .and_then(|value| value.as_u64())
        .map(|value| (value as usize).clamp(1, crate::search::MAX_SEARCH_RESULTS))
        .unwrap_or(20);

    let hits = crate::search::search_workspace(pool, workspace_key, query, max_results).await?;

    if hits.is_empty() {
        return Ok(ToolOutcome {
            ui_result: format!("No matches for \"{query}\""),
            content_for_model: json!({
                "query": query,
                "matchCount": 0,
                "hits": [],
                "note": "No indexed document matched. The workspace may not be indexed yet, or the terms may not appear in any file.",
            })
            .to_string(),
        });
    }

    let model_content = json!({
        "query": query,
        "matchCount": hits.len(),
        "hits": hits.iter().map(|hit| json!({
            "path": hit.path,
            "name": hit.name,
            "kind": hit.kind.as_str(),
            "matchType": hit.match_type.as_str(),
            "excerpt": hit.excerpt,
        })).collect::<Vec<_>>(),
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!("{} matches", hits.len()),
        content_for_model: model_content,
    })
}

/* -------------------------------------------------------------------------- */
/* Structural tools                                                           */
/* -------------------------------------------------------------------------- */

fn require_graph(graph: Option<&CodeGraphData>) -> Result<&CodeGraphData, String> {
    graph.ok_or_else(|| {
        "The code knowledge graph has not been built for this workspace yet.".to_string()
    })
}

fn find_symbol(graph: Option<&CodeGraphData>, arguments: &Value) -> Result<ToolOutcome, String> {
    let graph = require_graph(graph)?;
    let name = arguments
        .get("name")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'name'.".to_string())?;

    let kind_filter = arguments
        .get("kind")
        .and_then(|value| value.as_str())
        .map(|value| value.trim().to_lowercase())
        .filter(|value| !value.is_empty());

    let needle = name.to_lowercase();
    let tail = needle.rsplit("::").next().unwrap_or(&needle).to_string();

    let mut candidates: Vec<&code_graph::CodeGraphNode> = graph
        .nodes
        .iter()
        .filter(|node| node.kind != "file" && node.kind != "external")
        .filter(|node| {
            if let Some(kind) = &kind_filter
                && &node.kind != kind
            {
                return false;
            }
            let label = node.label.to_lowercase();
            label == needle || label == tail || label.contains(&tail)
        })
        .collect();
    candidates.sort_by_key(|node| std::cmp::Reverse(node.degree));
    candidates.truncate(20);

    let matches: Vec<Value> = candidates.iter().map(|node| node_to_json(node)).collect();
    let model_content = json!({ "query": name, "matches": matches }).to_string();

    Ok(ToolOutcome {
        ui_result: format!("{} symbols", candidates.len()),
        content_for_model: model_content,
    })
}

fn get_callers(graph: Option<&CodeGraphData>, arguments: &Value) -> Result<ToolOutcome, String> {
    let graph = require_graph(graph)?;
    let name = arguments
        .get("name")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'name'.".to_string())?;

    let Some(key) = resolve_node_key(graph, name) else {
        return Ok(ToolOutcome {
            ui_result: format!("No symbol named {name}"),
            content_for_model: json!({ "query": name, "callers": [] }).to_string(),
        });
    };

    let Some(explanation) = explain_node(graph, &key) else {
        return Ok(ToolOutcome {
            ui_result: format!("No symbol named {name}"),
            content_for_model: json!({ "query": name, "callers": [] }).to_string(),
        });
    };

    let callers: Vec<Value> = explanation.callers.iter().map(node_to_json).collect();
    let model_content = json!({
        "symbol": explanation.node.label,
        "key": explanation.node.node_key,
        "callers": callers,
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!("{} callers", explanation.callers.len()),
        content_for_model: model_content,
    })
}

fn get_callees(graph: Option<&CodeGraphData>, arguments: &Value) -> Result<ToolOutcome, String> {
    let graph = require_graph(graph)?;
    let name = arguments
        .get("name")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'name'.".to_string())?;

    let Some(key) = resolve_node_key(graph, name) else {
        return Ok(ToolOutcome {
            ui_result: format!("No symbol named {name}"),
            content_for_model: json!({ "query": name, "callees": [] }).to_string(),
        });
    };

    let Some(explanation) = explain_node(graph, &key) else {
        return Ok(ToolOutcome {
            ui_result: format!("No symbol named {name}"),
            content_for_model: json!({ "query": name, "callees": [] }).to_string(),
        });
    };

    let callees: Vec<Value> = explanation.callees.iter().map(node_to_json).collect();
    let model_content = json!({
        "symbol": explanation.node.label,
        "key": explanation.node.node_key,
        "callees": callees,
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!("{} callees", explanation.callees.len()),
        content_for_model: model_content,
    })
}

fn explain_symbol(graph: Option<&CodeGraphData>, arguments: &Value) -> Result<ToolOutcome, String> {
    let graph = require_graph(graph)?;
    let name = arguments
        .get("name")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'name'.".to_string())?;

    let Some(key) = resolve_node_key(graph, name) else {
        return Err(format!("No symbol named '{name}' was found in the graph."));
    };
    let Some(explanation) = explain_node(graph, &key) else {
        return Err(format!("No symbol named '{name}' was found in the graph."));
    };

    let node = &explanation.node;
    let model_content = json!({
        "symbol": node_to_json(node),
        "callers": explanation.callers.iter().map(node_to_json).collect::<Vec<Value>>(),
        "callees": explanation.callees.iter().map(node_to_json).collect::<Vec<Value>>(),
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!(
            "{} {} · {} callers · {} callees",
            node.kind,
            node.label,
            explanation.callers.len(),
            explanation.callees.len()
        ),
        content_for_model: model_content,
    })
}

fn query_graph_tool(
    graph: Option<&CodeGraphData>,
    arguments: &Value,
) -> Result<ToolOutcome, String> {
    let graph = require_graph(graph)?;
    let question = arguments
        .get("question")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'question'.".to_string())?;

    let result = query_graph(graph, question);
    let model_content = json!({
        "question": question,
        "matches": result.matched_nodes.iter().map(node_to_json).collect::<Vec<Value>>(),
        "relationships": result.paths,
        "neighborhood": result.neighborhood.iter().map(node_to_json).collect::<Vec<Value>>(),
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!("{} symbols", result.matched_nodes.len()),
        content_for_model: model_content,
    })
}

fn find_path(graph: Option<&CodeGraphData>, arguments: &Value) -> Result<ToolOutcome, String> {
    let graph = require_graph(graph)?;
    let from = arguments
        .get("from")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'from'.".to_string())?;
    let to = arguments
        .get("to")
        .and_then(|value| value.as_str())
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'to'.".to_string())?;

    let Some(path) = shortest_path(graph, from, to) else {
        return Ok(ToolOutcome {
            ui_result: format!("No path from {from} to {to}"),
            content_for_model: json!({ "from": from, "to": to, "path": [] }).to_string(),
        });
    };

    let steps: Vec<Value> = path
        .edges
        .iter()
        .map(|edge| {
            json!({
                "from": edge.source_key,
                "to": edge.target_key,
                "relation": edge.relation,
                "provenance": edge.provenance.as_str(),
            })
        })
        .collect();

    let model_content = json!({
        "from": from,
        "to": to,
        "hops": path.nodes.len(),
        "confidence": path.confidence,
        "path": steps,
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!("{} hops", path.edges.len()),
        content_for_model: model_content,
    })
}

/* -------------------------------------------------------------------------- */
/* Shell command tool                                                         */
/* -------------------------------------------------------------------------- */

fn truncate_output(text: &str, max_chars: usize) -> (String, bool) {
    if text.chars().count() <= max_chars {
        return (text.to_string(), false);
    }
    let truncated: String = text.chars().take(max_chars).collect();
    (truncated, true)
}

/// Resolve the working directory for `run_command`, confining it to the workspace.
pub fn resolve_command_cwd(
    workspace: &Workspace,
    arguments: &Value,
) -> Result<std::path::PathBuf, String> {
    let raw_cwd = arguments
        .get("cwd")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty());

    match raw_cwd {
        Some(relative) => {
            let resolved = workspace.resolve(relative)?;
            if !resolved.is_dir() {
                return Err("The requested working directory is not a folder.".into());
            }
            Ok(resolved)
        }
        None => Ok(workspace.root().to_path_buf()),
    }
}

fn run_command(workspace: &Workspace, arguments: &Value) -> Result<ToolOutcome, String> {
    run_command_cancellable(workspace, arguments, None)
}

/// Kill a spawned shell process and (on Unix) its entire process group so
/// backgrounded grandchildren cannot outlive a cancelled or timed-out command.
fn kill_process_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let pid = child.id();
        let _ = std::process::Command::new("kill")
            .args(["-9", &format!("-{pid}")])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// Run a shell command with live cancellation polling and a 180s safety timeout.
pub fn run_command_cancellable(
    workspace: &Workspace,
    arguments: &Value,
    cancelled: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ToolOutcome, String> {
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let command = arguments
        .get("command")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing string argument 'command'.".to_string())?;

    let cwd = resolve_command_cwd(workspace, arguments)?;

    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", command]);
        c
    };
    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        use std::os::unix::process::CommandExt;
        let mut c = std::process::Command::new("sh");
        c.args(["-c", command]);
        // Place the shell in its own process group so cancel/timeout can kill
        // the entire process tree instead of leaving orphaned children behind.
        c.process_group(0);
        c
    };

    let mut child = cmd
        .current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not execute command: {error}"))?;

    let mut child_stdout = child.stdout.take();
    let mut child_stderr = child.stderr.take();

    let stdout_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let stdout_done = Arc::new(AtomicBool::new(false));
    let stderr_done = Arc::new(AtomicBool::new(false));

    let out_buf_clone = Arc::clone(&stdout_buf);
    let out_done_clone = Arc::clone(&stdout_done);
    std::thread::spawn(move || {
        if let Some(ref mut s) = child_stdout {
            let mut chunk = [0u8; 4096];
            while let Ok(n) = s.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if let Ok(mut guard) = out_buf_clone.lock() {
                    guard.extend_from_slice(&chunk[..n]);
                }
            }
        }
        out_done_clone.store(true, Ordering::Release);
    });

    let err_buf_clone = Arc::clone(&stderr_buf);
    let err_done_clone = Arc::clone(&stderr_done);
    std::thread::spawn(move || {
        if let Some(ref mut s) = child_stderr {
            let mut chunk = [0u8; 4096];
            while let Ok(n) = s.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if let Ok(mut guard) = err_buf_clone.lock() {
                    guard.extend_from_slice(&chunk[..n]);
                }
            }
        }
        err_done_clone.store(true, Ordering::Release);
    });

    let started = Instant::now();
    let timeout = Duration::from_secs(180);

    let status = loop {
        if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            kill_process_tree(&mut child);
            let _ = child.wait();
            return Err("Command cancelled by user.".to_string());
        }
        if started.elapsed() > timeout {
            kill_process_tree(&mut child);
            let _ = child.wait();
            return Err("Command timed out after 180 seconds.".to_string());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(error) => {
                kill_process_tree(&mut child);
                return Err(format!("Failed while waiting for command: {error}"));
            }
        }
    };

    // Wait briefly for stdout/stderr readers to reach EOF. If a backgrounded
    // grandchild (e.g. `cmd &`) inherited the pipe FDs, do not block forever.
    let drain_deadline = Instant::now() + Duration::from_millis(500);
    while !(stdout_done.load(Ordering::Acquire) && stderr_done.load(Ordering::Acquire)) {
        if cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            kill_process_tree(&mut child);
            return Err("Command cancelled by user.".to_string());
        }
        if Instant::now() >= drain_deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    let stdout_bytes = stdout_buf.lock().map(|g| g.clone()).unwrap_or_default();
    let stderr_bytes = stderr_buf.lock().map(|g| g.clone()).unwrap_or_default();

    let exit_code = status.code().unwrap_or(-1);
    let raw_stdout = String::from_utf8_lossy(&stdout_bytes);
    let raw_stderr = String::from_utf8_lossy(&stderr_bytes);

    let (stdout, stdout_truncated) = truncate_output(&raw_stdout, MAX_COMMAND_OUTPUT_CHARS);
    let (stderr, stderr_truncated) = truncate_output(&raw_stderr, MAX_COMMAND_OUTPUT_CHARS);
    let truncated = stdout_truncated || stderr_truncated;

    let mut ui_lines = vec![format!("Exit code: {exit_code}")];
    if !stdout.trim().is_empty() {
        ui_lines.push(stdout.trim_end().to_string());
    }
    if !stderr.trim().is_empty() {
        ui_lines.push(format!("stderr:\n{}", stderr.trim_end()));
    }
    if truncated {
        ui_lines.push("[output truncated]".into());
    }

    let content_for_model = json!({
        "command": command,
        "cwd": workspace.display_path(&cwd),
        "exit_code": exit_code,
        "stdout": stdout,
        "stderr": stderr,
        "truncated": truncated,
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: ui_lines.join("\n\n"),
        content_for_model,
    })
}

/* -------------------------------------------------------------------------- */
/* Mutating tools                                                             */
/* -------------------------------------------------------------------------- */

/// A file change the agent wants to make, prepared for review.
///
/// The change is prepared *before* the user is asked, so the approval card can
/// show the actual effect rather than just the request.
#[derive(Debug, Clone)]
pub struct FileChange {
    /// The path, relative to the workspace root.
    pub path: String,
    /// What the agent wants to do: `write` or `edit`.
    pub operation: String,
    /// The file's current contents, empty for a file that does not exist yet.
    pub old_text: String,
    /// The file's contents after the change.
    pub new_text: String,
    /// Whether the file exists on disk yet.
    ///
    /// This is tracked separately from `old_text` because an existing but
    /// *empty* file is not a new file: it must render as an edit to an empty
    /// file, not as the creation of a file with content.
    pub is_new_file: bool,
}

impl FileChange {
    /// The diff shown on the approval card.
    pub fn diff(&self) -> String {
        if self.is_new_file {
            crate::agent::diff::render_new_file(&self.new_text)
        } else {
            crate::agent::diff::render_diff(&self.old_text, &self.new_text)
        }
    }
}

/// Prepare a file write without applying it.
///
/// Returns the change and the absolute path to write to. The caller decides
/// whether to apply it — the approval flow applies it only after the user
/// says yes.
pub fn prepare_write(
    workspace: &Workspace,
    arguments: &Value,
) -> Result<(FileChange, PathBuf), String> {
    let raw_path = arguments
        .get("path")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'path'.".to_string())?;

    let content = arguments
        .get("content")
        .and_then(|value| value.as_str())
        .ok_or_else(|| "Missing string argument 'content'.".to_string())?;

    if content.len() > MAX_WRITE_BYTES {
        return Err(format!(
            "That content is {} bytes, over the {} byte limit.",
            content.len(),
            MAX_WRITE_BYTES
        ));
    }

    let resolved = workspace.resolve_writable(raw_path)?;
    let relative = workspace.display_path(&resolved);

    // A directory in the way is an error rather than something to clobber.
    if resolved.is_dir() {
        return Err("That path is a folder, not a file.".into());
    }

    let is_new_file = !resolved.exists();
    let old_text = read_existing_text(&resolved)?;

    Ok((
        FileChange {
            path: relative,
            operation: "write".into(),
            old_text,
            new_text: content.to_string(),
            is_new_file,
        },
        resolved,
    ))
}

/// Prepare a file edit without applying it.
pub fn prepare_edit(
    workspace: &Workspace,
    arguments: &Value,
) -> Result<(FileChange, PathBuf), String> {
    let raw_path = arguments
        .get("path")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "Missing non-empty string argument 'path'.".to_string())?;

    let old_string = arguments
        .get("old_string")
        .and_then(|value| value.as_str())
        .ok_or_else(|| "Missing string argument 'old_string'.".to_string())?;

    let new_string = arguments
        .get("new_string")
        .and_then(|value| value.as_str())
        .ok_or_else(|| "Missing string argument 'new_string'.".to_string())?;

    let replace_all = arguments
        .get("replace_all")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);

    if old_string == new_string {
        return Err("The old and new text are the same.".into());
    }

    // An empty needle matches between every character, so `replace_all` would
    // scatter the new text through the whole file. Refuse it outright rather
    // than letting a model corrupt a file by accident.
    if old_string.is_empty() {
        return Err("The text to replace must not be empty.".into());
    }

    let resolved = workspace.resolve_writable(raw_path)?;
    if !resolved.exists() {
        return Err("That file does not exist in the workspace.".into());
    }
    if resolved.is_dir() {
        return Err("That path is a folder, not a file.".into());
    }

    let old_text = read_existing_text(&resolved)?;
    let occurrences = old_text.matches(old_string).count();

    if occurrences == 0 {
        return Err("The text to replace was not found in that file.".into());
    }
    if occurrences > 1 && !replace_all {
        return Err(format!(
            "The text to replace appears {occurrences} times in that file. \
             Include more surrounding context to make it unique, or set replace_all."
        ));
    }

    let new_text = if replace_all {
        old_text.replace(old_string, new_string)
    } else {
        old_text.replacen(old_string, new_string, 1)
    };

    if new_text.len() > MAX_WRITE_BYTES {
        return Err(format!(
            "The edited file would be {} bytes, over the {} byte limit.",
            new_text.len(),
            MAX_WRITE_BYTES
        ));
    }

    Ok((
        FileChange {
            path: workspace.display_path(&resolved),
            operation: "edit".into(),
            old_text,
            new_text,
            is_new_file: false,
        },
        resolved,
    ))
}

/// Read a file's current contents, treating a missing file as empty.
fn read_existing_text(path: &Path) -> Result<String, String> {
    if !path.exists() {
        return Ok(String::new());
    }
    let metadata = fs::metadata(path).map_err(|error| error.to_string())?;
    if metadata.len() > MAX_TOOL_FILE_BYTES {
        return Err("That file is too large to edit.".into());
    }
    fs::read_to_string(path).map_err(|error| error.to_string())
}

/// Apply a prepared change to disk.
///
/// The path must have come from `prepare_write` or `prepare_edit`, so it has
/// already been confined to the workspace.
///
/// The confinement is re-checked here, immediately before the write. Between
/// preparing a change and applying it, the user has been looking at an
/// approval card — an unbounded amount of time in which anything running in
/// the workspace could swap the target for a symlink pointing outside it. A
/// write that followed that link would land outside the workspace, so the
/// whole path is checked again here.
///
/// The check covers the *whole* chain, not just the leaf. Swapping the target
/// file is the obvious attack, but swapping the directory that holds it works
/// just as well: `src` becomes a symlink to `/etc`, and the write lands there
/// even though the file itself was never a link.
pub fn apply_change(workspace: &Workspace, path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.exists()
    {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }

    // Refuse to write through a symlink that appeared after the change was
    // prepared — at the target, or at any directory above it.
    reject_symlink_in_chain(workspace.root(), path)?;
    assert_still_inside(workspace, path)?;

    fs::write(path, content).map_err(|error| error.to_string())
}

/// Refuse a path whose target, or any directory above it, is a symlink.
///
/// Only the part of the chain *below* the workspace root is examined: the
/// root itself may legitimately sit behind a symlink — on macOS a temporary
/// directory lives under `/var`, which is a link to `/private/var`. Walking
/// past the root would either reject every workspace in such a directory, or
/// inspect directories the user never granted access to.
fn reject_symlink_in_chain(root: &Path, path: &Path) -> Result<(), String> {
    let mut current = Some(path);

    while let Some(candidate) = current {
        match fs::symlink_metadata(candidate) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err("That path is a symbolic link and cannot be written.".to_string());
            }
            Ok(_) => {}
            Err(_) => {
                // The path does not exist yet, so there is nothing above it
                // that exists either.
                return Ok(());
            }
        }

        // Stop at the root: the root itself is allowed to be behind a
        // symlink, and nothing above it is this tool's business.
        if candidate == root {
            return Ok(());
        }

        current = candidate.parent();
    }

    Ok(())
}

/// Assert that a path is still inside the workspace, right before a write.
///
/// The path was resolved when the change was prepared. Canonicalizing it again
/// here compares the *real* location against the root, so a directory that was
/// swapped for a symlink pointing outside the workspace is caught.
fn assert_still_inside(workspace: &Workspace, path: &Path) -> Result<(), String> {
    let Ok(canonical) = fs::canonicalize(path) else {
        // The file does not exist yet. Its parent directory does (it was just
        // created if needed), so the parent is what has to be contained.
        let Some(parent) = path.parent() else {
            return Err("That path escapes the workspace folder.".into());
        };
        let canonical = fs::canonicalize(parent)
            .map_err(|_| "That path escapes the workspace folder.".to_string())?;
        return workspace.assert_contained_path(&canonical);
    };

    workspace.assert_contained_path(&canonical)
}

fn write_file(workspace: &Workspace, arguments: &Value) -> Result<ToolOutcome, String> {
    let (change, path) = prepare_write(workspace, arguments)?;
    apply_change(workspace, &path, &change.new_text)?;
    Ok(write_outcome(&change))
}

fn edit_file(workspace: &Workspace, arguments: &Value) -> Result<ToolOutcome, String> {
    let (change, path) = prepare_edit(workspace, arguments)?;
    apply_change(workspace, &path, &change.new_text)?;
    Ok(write_outcome(&change))
}

/// The result of a successful write, shared by both mutating tools.
pub fn write_outcome(change: &FileChange) -> ToolOutcome {
    let added = change.new_text.lines().count();
    let removed = change.old_text.lines().count();
    let model_content = json!({
        "path": change.path,
        "operation": change.operation,
        "written": true,
        "lines": added,
        "previousLines": removed,
    })
    .to_string();

    ToolOutcome {
        ui_result: format!("{} · {added} lines", change.path),
        content_for_model: model_content,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_with_file(name: &str, contents: &str) -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join(name), contents).expect("write");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        (dir, workspace)
    }

    fn temp_workspace() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().expect("temp dir");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        (dir, workspace)
    }

    #[test]
    fn read_file_returns_numbered_lines() {
        let (_dir, workspace) = workspace_with_file("a.txt", "one\ntwo\nthree\n");
        let outcome =
            execute_tool(&workspace, None, "read_file", &json!({ "path": "a.txt" })).expect("read");
        assert!(outcome.content_for_model.contains("1: one"));
        assert!(outcome.content_for_model.contains("3: three"));
    }

    #[test]
    fn read_alias_resolves_to_read_file_and_accepts_file_path() {
        let (_dir, workspace) = workspace_with_file("a.txt", "hello\nworld\n");
        let outcome =
            execute_tool(&workspace, None, "read", &json!({ "path": "a.txt" })).expect("read");
        assert!(outcome.content_for_model.contains("1: hello"));

        let outcome = execute_tool(&workspace, None, "Read", &json!({ "file_path": "a.txt" }))
            .expect("Read with file_path");
        assert!(outcome.content_for_model.contains("2: world"));
    }

    #[test]
    fn read_file_honours_offset_and_limit() {
        let (_dir, workspace) = workspace_with_file("a.txt", "l1\nl2\nl3\nl4\nl5\n");
        let outcome = execute_tool(
            &workspace,
            None,
            "read_file",
            &json!({ "path": "a.txt", "offset": 1, "limit": 2 }),
        )
        .expect("read");
        assert!(outcome.content_for_model.contains("2: l2"));
        assert!(outcome.content_for_model.contains("3: l3"));
        assert!(!outcome.content_for_model.contains("4: l4"));
    }

    #[test]
    fn read_file_rejects_paths_outside_the_workspace() {
        let (_dir, workspace) = workspace_with_file("a.txt", "x");
        let outcome = execute_tool(
            &workspace,
            None,
            "read_file",
            &json!({ "path": "../outside.txt" }),
        );
        assert!(outcome.is_err());
    }

    #[test]
    fn search_code_finds_matches() {
        let (_dir, workspace) = workspace_with_file("a.txt", "hello world\nsecond line\n");
        let outcome = execute_tool(
            &workspace,
            None,
            "search_code",
            &json!({ "pattern": "world" }),
        )
        .expect("search");
        assert!(outcome.content_for_model.contains("hello world"));
        assert!(outcome.ui_result.contains("1 matches"));
    }

    #[test]
    fn list_dir_lists_entries() {
        let (_dir, workspace) = workspace_with_file("a.txt", "x");
        let outcome = execute_tool(&workspace, None, "list_dir", &json!({})).expect("list");
        assert!(outcome.content_for_model.contains("a.txt"));
    }

    #[test]
    fn unknown_tool_is_rejected() {
        let (_dir, workspace) = workspace_with_file("a.txt", "x");
        assert!(execute_tool(&workspace, None, "rm_rf", &json!({})).is_err());
    }

    #[test]
    fn every_tool_is_registered() {
        for definition in tool_definitions() {
            let name = definition["function"]["name"].as_str().unwrap();
            assert!(is_registered_tool(name), "{name} is not registered");
        }
    }

    #[test]
    fn run_command_executes_in_workspace() {
        let (_dir, workspace) = workspace_with_file("hello.txt", "world");
        let outcome = execute_tool(
            &workspace,
            None,
            "run_command",
            &json!({ "command": "echo orbit-ok" }),
        )
        .expect("run_command");
        assert!(outcome.content_for_model.contains("orbit-ok"));
        assert!(outcome.ui_result.contains("Exit code: 0"));
    }

    #[test]
    fn run_command_rejects_cwd_outside_workspace() {
        let (_dir, workspace) = workspace_with_file("hello.txt", "world");
        let outcome = execute_tool(
            &workspace,
            None,
            "run_command",
            &json!({ "command": "echo hi", "cwd": "../" }),
        );
        assert!(outcome.is_err());
    }

    /* ------------------------------------------------------------------ */
    /* Writes                                                              */
    /* ------------------------------------------------------------------ */

    #[test]
    fn write_file_creates_a_file() {
        let (dir, workspace) = temp_workspace();
        execute_tool(
            &workspace,
            None,
            "write_file",
            &json!({ "path": "new.txt", "content": "hello\n" }),
        )
        .expect("write");
        assert_eq!(
            fs::read_to_string(dir.path().join("new.txt")).unwrap(),
            "hello\n"
        );
    }

    #[test]
    fn write_file_creates_missing_parent_folders() {
        let (dir, workspace) = temp_workspace();
        execute_tool(
            &workspace,
            None,
            "write_file",
            &json!({ "path": "a/b/c.txt", "content": "deep\n" }),
        )
        .expect("write");
        assert_eq!(
            fs::read_to_string(dir.path().join("a/b/c.txt")).unwrap(),
            "deep\n"
        );
    }

    #[test]
    fn write_file_replaces_existing_content() {
        let (dir, workspace) = workspace_with_file("a.txt", "old\n");
        execute_tool(
            &workspace,
            None,
            "write_file",
            &json!({ "path": "a.txt", "content": "new\n" }),
        )
        .expect("write");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "new\n"
        );
    }

    #[test]
    fn write_file_rejects_paths_outside_the_workspace() {
        let (_dir, workspace) = temp_workspace();
        let outcome = execute_tool(
            &workspace,
            None,
            "write_file",
            &json!({ "path": "../outside.txt", "content": "x" }),
        );
        assert!(outcome.is_err());
    }

    #[test]
    fn write_file_rejects_content_over_the_size_limit() {
        let (_dir, workspace) = temp_workspace();
        let big = "x".repeat(MAX_WRITE_BYTES + 1);
        let outcome = execute_tool(
            &workspace,
            None,
            "write_file",
            &json!({ "path": "big.txt", "content": big }),
        );
        assert!(outcome.is_err());
    }

    #[test]
    fn write_file_refuses_to_follow_a_symlink_out_of_the_workspace() {
        let (dir, workspace) = temp_workspace();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.txt");
        fs::write(&secret, "top secret").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, dir.path().join("link.txt")).unwrap();
            let outcome = execute_tool(
                &workspace,
                None,
                "write_file",
                &json!({ "path": "link.txt", "content": "overwritten" }),
            );
            assert!(
                outcome.is_err(),
                "a write through a symlink must be refused"
            );
            // The file outside the workspace must be untouched.
            assert_eq!(fs::read_to_string(&secret).unwrap(), "top secret");
        }
    }

    #[test]
    fn edit_file_replaces_a_unique_occurrence() {
        let (dir, workspace) = workspace_with_file("a.txt", "one\ntwo\nthree\n");
        execute_tool(
            &workspace,
            None,
            "edit_file",
            &json!({ "path": "a.txt", "old_string": "two", "new_string": "TWO" }),
        )
        .expect("edit");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "one\nTWO\nthree\n"
        );
    }

    #[test]
    fn edit_file_errors_on_an_ambiguous_match() {
        let (_dir, workspace) = workspace_with_file("a.txt", "x\nx\n");
        let outcome = execute_tool(
            &workspace,
            None,
            "edit_file",
            &json!({ "path": "a.txt", "old_string": "x", "new_string": "y" }),
        );
        let error = outcome.unwrap_err();
        assert!(error.contains("2 times"), "unexpected error: {error}");
    }

    #[test]
    fn edit_file_replaces_every_occurrence_when_asked() {
        let (dir, workspace) = workspace_with_file("a.txt", "x\nx\n");
        execute_tool(
            &workspace,
            None,
            "edit_file",
            &json!({ "path": "a.txt", "old_string": "x", "new_string": "y", "replace_all": true }),
        )
        .expect("edit");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "y\ny\n"
        );
    }

    #[test]
    fn edit_file_errors_when_the_text_is_absent() {
        let (_dir, workspace) = workspace_with_file("a.txt", "hello\n");
        let outcome = execute_tool(
            &workspace,
            None,
            "edit_file",
            &json!({ "path": "a.txt", "old_string": "missing", "new_string": "y" }),
        );
        assert!(outcome.is_err());
    }

    #[test]
    fn edit_file_errors_on_a_missing_file() {
        let (_dir, workspace) = temp_workspace();
        let outcome = execute_tool(
            &workspace,
            None,
            "edit_file",
            &json!({ "path": "missing.txt", "old_string": "a", "new_string": "b" }),
        );
        assert!(outcome.is_err());
    }

    #[test]
    fn a_prepared_write_reports_the_change_without_applying_it() {
        let (dir, workspace) = workspace_with_file("a.txt", "old\n");
        let (change, _) =
            prepare_write(&workspace, &json!({ "path": "a.txt", "content": "new\n" }))
                .expect("prepare");
        assert_eq!(change.operation, "write");
        assert_eq!(change.old_text, "old\n");
        assert_eq!(change.new_text, "new\n");
        // Nothing has been written yet.
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "old\n"
        );
    }

    #[test]
    fn a_prepared_edit_reports_the_change_without_applying_it() {
        let (dir, workspace) = workspace_with_file("a.txt", "one\ntwo\n");
        let (change, _) = prepare_edit(
            &workspace,
            &json!({ "path": "a.txt", "old_string": "two", "new_string": "TWO" }),
        )
        .expect("prepare");
        assert_eq!(change.operation, "edit");
        assert!(change.diff().contains("-two"));
        assert!(change.diff().contains("+TWO"));
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "one\ntwo\n"
        );
    }

    #[test]
    fn a_new_file_previews_every_line_as_added() {
        let (_dir, workspace) = temp_workspace();
        let (change, _) = prepare_write(
            &workspace,
            &json!({ "path": "new.txt", "content": "a\nb\n" }),
        )
        .expect("prepare");
        assert!(change.diff().contains("+a"));
        assert!(!change.diff().contains("-a"));
    }

    #[test]
    fn edit_file_refuses_an_empty_old_string() {
        // An empty needle matches between every character, so `replace_all`
        // would scatter the new text through the whole file.
        let (dir, workspace) = workspace_with_file("a.txt", "one\ntwo\n");
        let outcome = execute_tool(
            &workspace,
            None,
            "edit_file",
            &json!({ "path": "a.txt", "old_string": "", "new_string": "X", "replace_all": true }),
        );
        assert!(outcome.is_err());
        // The file must be untouched.
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "one\ntwo\n"
        );
    }

    #[test]
    fn an_existing_empty_file_is_not_previewed_as_a_new_file() {
        // An empty file that already exists is an edit to an empty file, not
        // the creation of a file with content.
        let (_dir, workspace) = workspace_with_file("a.txt", "");
        let (change, _) = prepare_write(&workspace, &json!({ "path": "a.txt", "content": "x\n" }))
            .expect("prepare");
        assert!(!change.is_new_file);
        assert!(change.diff().contains("+x"));
    }

    #[test]
    fn a_missing_file_is_previewed_as_a_new_file() {
        let (_dir, workspace) = temp_workspace();
        let (change, _) =
            prepare_write(&workspace, &json!({ "path": "new.txt", "content": "a\n" }))
                .expect("prepare");
        assert!(change.is_new_file);
    }

    #[test]
    fn applying_a_change_refuses_to_follow_a_symlink_that_appeared() {
        // The change is prepared and shown to the user, and only then applied.
        // In between, anything running in the workspace could swap the target
        // for a symlink pointing outside it.
        let (dir, workspace) = temp_workspace();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.txt");
        fs::write(&secret, "top secret").unwrap();

        let (change, path) = prepare_write(
            &workspace,
            &json!({ "path": "target.txt", "content": "new\n" }),
        )
        .expect("prepare");
        assert_eq!(change.operation, "write");

        // Now the target is replaced by a link pointing outside the workspace.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&secret, dir.path().join("target.txt")).unwrap();
            let outcome = apply_change(&workspace, &path, &change.new_text);
            assert!(
                outcome.is_err(),
                "a write through a symlink must be refused"
            );
            // The file outside the workspace must be untouched.
            assert_eq!(fs::read_to_string(&secret).unwrap(), "top secret");
        }
    }

    #[test]
    fn applying_a_change_refuses_to_follow_a_swapped_parent_directory() {
        // Swapping the target file is the obvious attack, but swapping the
        // directory that holds it works just as well: `src` becomes a symlink
        // to `/etc`, and the write lands there even though the file itself
        // was never a link.
        let (dir, workspace) = temp_workspace();
        let outside = tempfile::tempdir().unwrap();

        fs::create_dir(dir.path().join("src")).unwrap();

        let (change, path) = prepare_write(
            &workspace,
            &json!({ "path": "src/target.txt", "content": "PWNED\n" }),
        )
        .expect("prepare");

        // Now the directory is replaced by a link pointing outside the
        // workspace.
        #[cfg(unix)]
        {
            fs::remove_dir(dir.path().join("src")).unwrap();
            std::os::unix::fs::symlink(outside.path(), dir.path().join("src")).unwrap();

            let outcome = apply_change(&workspace, &path, &change.new_text);
            assert!(
                outcome.is_err(),
                "a write through a swapped parent directory must be refused"
            );
            // Nothing may have landed outside the workspace.
            assert!(
                !outside.path().join("target.txt").exists(),
                "the write escaped the workspace"
            );
        }
    }

    #[test]
    fn a_workspace_whose_root_is_behind_a_symlink_can_still_be_written_to() {
        // On macOS a temporary directory lives under `/var`, which is a link
        // to `/private/var`. The symlink check has to stop at the workspace
        // root: walking past it would refuse every workspace in such a
        // directory, or inspect directories the user never granted access to.
        #[cfg(unix)]
        {
            let real = tempfile::tempdir().unwrap();
            let outer = tempfile::tempdir().unwrap();
            let link = outer.path().join("link");
            std::os::unix::fs::symlink(real.path(), &link).unwrap();

            let workspace = Workspace::new(&link).expect("workspace");
            let (change, path) = prepare_write(
                &workspace,
                &json!({ "path": "note.txt", "content": "hello\n" }),
            )
            .expect("prepare");

            apply_change(&workspace, &path, &change.new_text)
                .expect("a write into a workspace behind a symlink must succeed");
            assert_eq!(
                fs::read_to_string(real.path().join("note.txt")).unwrap(),
                "hello\n"
            );
        }
    }

    #[test]
    fn run_command_cancellable_kills_running_process_when_cancelled() {
        #[cfg(unix)]
        {
            use std::sync::Arc;
            use std::sync::atomic::{AtomicBool, Ordering};

            let temp = tempfile::tempdir().unwrap();
            let workspace = Workspace::new(temp.path()).unwrap();
            let flag = Arc::new(AtomicBool::new(false));
            let trigger = Arc::clone(&flag);

            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(40));
                trigger.store(true, Ordering::Relaxed);
            });

            let started = std::time::Instant::now();
            let result =
                run_command_cancellable(&workspace, &json!({ "command": "sleep 10" }), Some(&flag));

            assert!(result.is_err());
            assert!(result.unwrap_err().contains("cancelled"));
            assert!(started.elapsed() < std::time::Duration::from_secs(2));
        }
    }

    #[test]
    fn run_command_cancellable_does_not_hang_on_background_child_holding_pipes() {
        #[cfg(unix)]
        {
            let temp = tempfile::tempdir().unwrap();
            let workspace = Workspace::new(temp.path()).unwrap();

            let started = std::time::Instant::now();
            // Background child inherits stdout/stderr; shell exits immediately.
            let result = run_command_cancellable(
                &workspace,
                &json!({ "command": "sleep 30 & echo done" }),
                None,
            );

            let outcome = result.expect("command should finish without hanging on pipe EOF");
            assert!(outcome.ui_result.contains("done"));
            assert!(started.elapsed() < std::time::Duration::from_secs(3));
        }
    }
}
