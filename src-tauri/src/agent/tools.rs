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
use std::io::Cursor;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::agent::workspace::Workspace;
use crate::code_graph::{
    self, CodeGraphData, explain_node, node_to_json, query_graph, resolve_node_key, shortest_path,
};

/// Maximum lines returned by a single `read_file` call.
pub const MAX_READ_LINES: usize = 800;
/// Maximum characters returned by a single `read_file` call.
pub const MAX_READ_CHARS: usize = 40_000;
/// Maximum bytes read from a single file.
pub const MAX_TOOL_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Maximum bytes read from an image by `read_image`.
///
/// Deliberately larger than [`MAX_TOOL_FILE_BYTES`]: the text cap is about how
/// much source a model can usefully read, while an image is downscaled before
/// it is sent, so the on-disk size is not what reaches the context. This
/// matches the cap on user attachments.
pub const MAX_IMAGE_READ_BYTES: u64 = 8 * 1024 * 1024;
/// Longest edge, in pixels, an image is scaled down to before being sent.
///
/// Past this the model's own vision encoder downsamples anyway, so the extra
/// bytes buy nothing and cost context.
pub const IMAGE_MAX_EDGE: u32 = 1568;
/// JPEG quality used when re-encoding a downscaled image.
pub const IMAGE_JPEG_QUALITY: u8 = 82;
/// Maximum entries returned by `list_dir`.
pub const MAX_LIST_ENTRIES: usize = 500;
/// Maximum depth for `list_dir`.
pub const MAX_LIST_DEPTH: usize = 3;
/// Maximum matches returned by `search_code`.
pub const MAX_SEARCH_RESULTS: usize = 200;
/// Maximum files scanned by `search_code` when falling back to the built-in walker.
pub const MAX_SEARCH_FILES: usize = 10_000;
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
                "description": "Read a file from the workspace (source code, text, images, or documents: PDF, DOCX, PPTX, XLSX, RTF). Returns lines with line numbers so you can cite exact locations. Use offset and limit to page through large files.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Path to the file, relative to the workspace root." },
                        "offset": { "type": "integer", "description": "Zero-based line to start reading from. Defaults to 0." },
                        "limit": { "type": "integer", "description": "Number of lines to read. Defaults to 800." }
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
                "name": "find_files",
                "description": "Find files in the workspace by filename, route slug, or glob-like pattern (like Cmd+P in an IDE). Respects .gitignore and skips node_modules/build outputs. Use this first when looking for a page, component, route, or config file by name.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Substring, path fragment, or glob (e.g. 'dashboard', 'app/**/page.tsx', '*.config.*'). Omit to list source files." },
                        "path": { "type": "string", "description": "Optional subfolder relative to the workspace root to scope the search." },
                        "max_results": { "type": "integer", "description": "Maximum number of files to return. Defaults to 40, maximum 200." }
                    },
                    "required": []
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "search_code",
                "description": "Search the workspace for text or a regex pattern. Uses ripgrep (respecting .gitignore) when available, returning matching file paths, line numbers, and lines.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "pattern": { "type": "string", "description": "The text or regular expression to search for." },
                        "path": { "type": "string", "description": "Restrict the search to this folder. Defaults to the whole workspace." },
                        "regex": { "type": "boolean", "description": "Treat pattern as a regular expression. Defaults to false (literal text)." },
                        "case_insensitive": { "type": "boolean", "description": "Ignore case when matching. Defaults to false." },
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
        generate_document_tool_definition(),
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
    .into_iter()
    .chain(todo_tool_definitions())
    .collect()
}

/// The session todo tools, offered in both modes.
///
/// A long task needs a plan the user can see and the model can come back to
/// after a compaction, so these are not Chat-only utilities — Code mode is
/// where multi-step work happens.
fn todo_tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "todo_list",
                "description": "List all todos for the current session so you can track progress across long-running tasks.",
                "parameters": {
                    "type": "object",
                    "properties": {}
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "todo_add",
                "description": "Add one or more todo items to the current session's persistent task list. Pass `items` to create multiple steps in a single call, or `title` for a single item.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string", "description": "Short imperative title for a single todo." },
                        "description": { "type": "string", "description": "Optional details or acceptance criteria." },
                        "priority": { "type": "integer", "description": "Optional priority (higher numbers appear first, default 0)." },
                        "items": {
                            "type": "array",
                            "description": "Batch of todo items to create in a single call.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "title": { "type": "string", "description": "Short imperative title for the todo." },
                                    "description": { "type": "string", "description": "Optional details or acceptance criteria." },
                                    "priority": { "type": "integer", "description": "Optional priority (higher numbers appear first, default 0)." }
                                },
                                "required": ["title"]
                            }
                        }
                    }
                }
            }
        }),
        json!({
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
        }),
    ]
}

/// Tool schema for `generate_document`, shared by Code and Chat modes.
fn generate_document_tool_definition() -> Value {
    let metric_item_schema = json!({
        "type": "object",
        "properties": {
            "label": { "type": "string" },
            "value": { "type": "string" },
            "delta": { "type": "string", "description": "Optional trend or sub-label, e.g. '+18% QoQ'." }
        },
        "required": ["label", "value"]
    });

    let slides_schema = json!({
        "type": "array",
        "description": "Structured designer slides for PPTX presentations.",
        "items": {
            "type": "object",
            "properties": {
                "title": { "type": "string" },
                "subtitle": { "type": "string" },
                "layout": {
                    "type": "string",
                    "enum": ["cover", "section", "content", "two_column", "metrics", "quote"],
                    "description": "Slide visual layout (auto-inferred if omitted)."
                },
                "bullets": { "type": "array", "items": { "type": "string" } },
                "body": { "type": "string" },
                "left_title": { "type": "string" },
                "left_bullets": { "type": "array", "items": { "type": "string" } },
                "left_body": { "type": "string" },
                "right_title": { "type": "string" },
                "right_bullets": { "type": "array", "items": { "type": "string" } },
                "right_body": { "type": "string" },
                "metrics": { "type": "array", "items": metric_item_schema },
                "quote": { "type": "string" },
                "attribution": { "type": "string" },
                "table": {
                    "type": "object",
                    "properties": {
                        "headers": { "type": "array", "items": { "type": "string" } },
                        "rows": { "type": "array", "items": { "type": "array", "items": { "type": "string" } } }
                    }
                },
                "notes": { "type": "string", "description": "Optional speaker notes." }
            },
            "required": ["title"]
        }
    });

    let sheets_schema = json!({
        "type": "array",
        "description": "Structured worksheets for XLSX workbooks.",
        "items": {
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "Worksheet tab name." },
                "title": { "type": "string", "description": "Optional merged title banner above the table." },
                "subtitle": { "type": "string", "description": "Optional subtitle under the banner." },
                "headers": { "type": "array", "items": { "type": "string" } },
                "rows": {
                    "type": "array",
                    "description": "Rows of cell values (strings, numbers, booleans, currency like '$1,250.50', percent like '42.5%', or Excel formulas starting with '='). Rows starting with 'Total' get summary styling.",
                    "items": { "type": "array" }
                }
            },
            "required": ["name"]
        }
    });

    json!({
        "type": "function",
        "function": {
            "name": "generate_document",
            "description": "Generate a designer-grade native PDF (.pdf), Word document (.docx), PowerPoint presentation (.pptx), or Excel workbook (.xlsx) inside the workspace. Choose a fitting 'theme' and layout components based on the user's need (e.g. 'executive' + cover_page + metrics for board reports/proposals, 'editorial' for essays/briefs, 'dark' + multi-layout slides for tech pitch decks, 'forest' for financial/sustainability sheets). Supports LaTeX math ($...$ inline and $$...$$ display equation blocks with \\frac, \\sqrt, \\ce{...} chemistry, subscripts/superscripts, Greek letters, \\rightarrow, \\rightleftharpoons), Markdown callouts (> [!NOTE], > [!TIP], > [!IMPORTANT], > [!WARNING]), KPI metric cards, multi-layout slides (cover, section, content, two_column, metrics, quote), and styled Excel sheets with banners, zebra striping, frozen headers, auto-filters, currency ('$1,250.00'), percentage ('42.5%'), and formulas ('=SUM(...)').",
            "parameters": {
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Output file path relative to the workspace root, ending in .pdf, .docx, .pptx, or .xlsx."
                    },
                    "format": {
                        "type": "string",
                        "enum": ["pdf", "docx", "pptx", "xlsx"],
                        "description": "Optional format override; normally inferred from the file extension."
                    },
                    "theme": {
                        "type": "string",
                        "enum": ["modern", "executive", "editorial", "dark", "forest", "minimal"],
                        "description": "Visual design theme matched to the document purpose. Defaults to 'modern'."
                    },
                    "accent_color": {
                        "type": "string",
                        "description": "Optional custom brand accent hex color (e.g. '#2563EB')."
                    },
                    "cover_page": {
                        "type": "boolean",
                        "description": "Include a full-bleed designer cover page for PDF/DOCX reports and proposals."
                    },
                    "page_size": {
                        "type": "string",
                        "enum": ["letter", "a4"],
                        "description": "Paper size for PDF/DOCX (defaults to 'letter')."
                    },
                    "orientation": {
                        "type": "string",
                        "enum": ["portrait", "landscape"],
                        "description": "Page orientation for PDF/DOCX (defaults to 'portrait')."
                    },
                    "title": {
                        "type": "string",
                        "description": "Document, presentation, or workbook title."
                    },
                    "subtitle": {
                        "type": "string",
                        "description": "Optional subtitle, date, or metadata line."
                    },
                    "author": {
                        "type": "string",
                        "description": "Optional author or organization name."
                    },
                    "metrics": {
                        "type": "array",
                        "description": "Optional KPI / metric summary cards displayed at the top of PDF/DOCX documents.",
                        "items": metric_item_schema
                    },
                    "content": {
                        "type": "string",
                        "description": "Markdown body supporting headings (#, ##, ###), paragraphs, bold/italic/code, callouts (> [!NOTE]/[TIP]/[IMPORTANT]/[WARNING]), bullet/numbered lists, fenced code blocks, and pipe tables. For PPTX, slides can be separated by '---' or headings; for XLSX, pipe tables or CSV."
                    },
                    "slides": slides_schema,
                    "sheets": sheets_schema
                },
                "required": ["path"]
            }
        }
    })
}

/// Tool definitions exposed in Chat mode (utility tools + workspace reading & document generation).
pub fn chat_tool_definitions(has_workspace: bool, web_search: bool) -> Vec<Value> {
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
                "description": "Search the attached folder's indexed files (including Markdown, PDFs, DOCX, PPTX, XLSX, code, and text) for additional relevant excerpts. Do not call for general questions unrelated to the folder or when retrieved excerpts already answer.",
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
        defs.push(json!({
            "type": "function",
            "function": {
                "name": "read_file",
                "description": "Read a file from the attached folder (text, Markdown, code, images, PDF, DOCX, PPTX, XLSX, or RTF). Use offset and limit to page through large documents. Do not call if retrieved excerpts already contain the needed content or for general questions unrelated to the folder.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string", "description": "Path to the file, relative to the workspace root." },
                        "offset": { "type": "integer", "description": "Zero-based line to start reading from. Defaults to 0." },
                        "limit": { "type": "integer", "description": "Number of lines to read. Defaults to 800." }
                    },
                    "required": ["path"]
                }
            }
        }));
        defs.push(generate_document_tool_definition());
        defs.push(json!({
            "type": "function",
            "function": {
                "name": "doc_toc",
                "description": "Get a compact Table of Contents (headings and chunk ranges) for an indexed document in the attached folder so you can navigate large documents without overflowing context. Only call when needed for a folder-specific question not already answered by retrieved excerpts.",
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
                "description": "Search inside an indexed document (or all attached-folder documents) for pinpoint snippets with section headings and chunk numbers. Only call when retrieved excerpts do not already answer a folder-specific question.",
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
    }

    defs.extend(todo_tool_definitions());

    if web_search {
        defs.extend(web_tool_definitions());
    }

    defs
}

/// Web lookup tools (`web_search` and `fetch_url`) shared by Chat and Code modes.
pub fn web_tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "web_search",
                "description": "Search the public web for up-to-date information, news, documentation, or package releases. Returns titles, URLs, snippets, and optional page excerpts.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "The search query." },
                        "recency": { "type": "string", "enum": ["day", "week", "month", "year"], "description": "Optional time filter for recent news or releases." },
                        "domains": { "type": "array", "items": { "type": "string" }, "description": "Optional domain allowlist to scope results (e.g. [\"nextjs.org\", \"react.dev\"])." },
                        "include_excerpts": { "type": "boolean", "description": "Pre-fetch top 2 results concurrently and include Markdown excerpts (defaults to true)." },
                        "max_results": { "type": "integer", "description": "Maximum number of results to return (1-10, default 6)." }
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "fetch_url",
                "description": "Fetch and read a public http:// or https:// web page as clean Markdown (preserving headings, lists, and fenced code blocks). Supports offset pagination for long pages.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "url": { "type": "string", "description": "The full http:// or https:// URL to fetch." },
                        "offset": { "type": "integer", "description": "Character offset to start reading from (for paging long docs). Defaults to 0." }
                    },
                    "required": ["url"]
                }
            }
        }),
    ]
}

/// The names of every tool, used to validate model-proposed calls.
pub fn is_registered_tool(name: &str) -> bool {
    matches!(
        name,
        "read_file"
            | "read_skill"
            | "list_dir"
            | "find_files"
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
            | "generate_document"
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
            | "web_search"
            | "fetch_url"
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
        "glob" | "file_search" | "find_file" => "find_files",
        "create_document" | "export_document" => "generate_document",
        _ => name,
    }
}

/// A one-line description of a tool call, shown in the UI.
pub fn summarize_tool_call(name: &str, arguments: &Value) -> String {
    let text = |key: &str| -> String {
        arguments
            .get(key)
            .and_then(|value| value.as_str())
            .map(|value| {
                value
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(240)
                    .collect::<String>()
            })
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
        "find_files" => {
            let query = text("query");
            if query.is_empty() {
                "Find workspace files".into()
            } else {
                format!("Find files matching \"{query}\"")
            }
        }
        "search_code" => format!("Search for \"{}\"", text("pattern")),
        "search_workspace" => format!("Search workspace for \"{}\"", text("query")),
        "web_search" => format!("Search web for \"{}\"", text("query")),
        "fetch_url" => format!("Fetch {}", text("url")),
        "find_symbol" => format!("Find symbol {}", text("name")),
        "get_callers" => format!("Callers of {}", text("name")),
        "get_callees" => format!("Callees of {}", text("name")),
        "explain_symbol" => format!("Explain {}", text("name")),
        "query_graph" => format!("Graph query: {}", text("question")),
        "find_path" => format!("Path {} to {}", text("from"), text("to")),
        "run_command" => format!("Run `{}`", text("command")),
        "write_file" => format!("Write {}", text("path")),
        "edit_file" => format!("Edit {}", text("path")),
        "generate_document" => format!("Generate {}", text("path")),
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

const MAX_WEB_RESPONSE_BYTES: usize = 512 * 1024;
const WEB_USER_AGENT: &str = "Mozilla/5.0 (compatible; ORBIT/0.2; +https://github.com/orbit)";

fn is_disallowed_web_host(url: &str) -> bool {
    let without_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or("");
    let authority = without_scheme.split('/').next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port
            .trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    }
    .to_ascii_lowercase();

    host.is_empty()
        || host == "localhost"
        || host == "0.0.0.0"
        || host == "::1"
        || host.ends_with(".local")
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host.starts_with("169.254.")
        || (host.starts_with("172.")
            && host
                .split('.')
                .nth(1)
                .and_then(|s| s.parse::<u8>().ok())
                .is_some_and(|octet| (16..=31).contains(&octet)))
}

fn decode_html_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

fn strip_html_to_text(html: &str) -> String {
    // Drop <script>, <style>, and <noscript> blocks first.
    let mut cleaned = String::with_capacity(html.len());
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest_lower = &lower[i..];
        let skip_tag = if rest_lower.starts_with("<script") {
            Some("</script>")
        } else if rest_lower.starts_with("<style") {
            Some("</style>")
        } else if rest_lower.starts_with("<noscript") {
            Some("</noscript>")
        } else {
            None
        };
        if let Some(end_tag) = skip_tag {
            if let Some(rel_end) = rest_lower.find(end_tag) {
                i += rel_end + end_tag.len();
                continue;
            } else {
                break;
            }
        }
        let ch = html[i..].chars().next().unwrap();
        cleaned.push(ch);
        i += ch.len_utf8();
    }

    // Strip remaining HTML tags, inserting newlines around block tags.
    let mut out = String::with_capacity(cleaned.len() / 2);
    let mut in_tag = false;
    let mut last_was_space = false;
    for ch in cleaned.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !last_was_space {
                    out.push(' ');
                    last_was_space = true;
                }
            }
            '>' => {
                in_tag = false;
            }
            _ if !in_tag => {
                if ch.is_whitespace() {
                    if !last_was_space {
                        out.push(if ch == '\n' { '\n' } else { ' ' });
                        last_was_space = true;
                    }
                } else {
                    out.push(ch);
                    last_was_space = false;
                }
            }
            _ => {}
        }
    }
    decode_html_entities(&out).trim().to_string()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        } else if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn extract_ddg_target_url(href: &str) -> String {
    let decoded_href = decode_html_entities(href);
    if let Some(pos) = decoded_href.find("uddg=") {
        let rest = &decoded_href[pos + 5..];
        let encoded = rest.split('&').next().unwrap_or(rest);
        return percent_decode(encoded);
    }
    if decoded_href.starts_with("//") {
        format!("https:{decoded_href}")
    } else {
        decoded_href
    }
}

fn parse_ddg_html_results(html: &str, max_results: usize) -> Vec<(String, String, String)> {
    let mut results = Vec::new();
    let mut cursor = html;
    while results.len() < max_results {
        let Some(anchor_idx) = cursor.find("result__a") else {
            break;
        };
        let tag_start = cursor[..anchor_idx].rfind('<').unwrap_or(anchor_idx);
        let segment = &cursor[tag_start..];
        let Some(tag_end) = segment.find('>') else {
            break;
        };
        let open_tag = &segment[..tag_end];
        let href = open_tag
            .find("href=\"")
            .and_then(|h| {
                let after = &open_tag[h + 6..];
                after.find('"').map(|end| &after[..end])
            })
            .unwrap_or("");
        let url = extract_ddg_target_url(href);

        let after_open = &segment[tag_end + 1..];
        let Some(close_a) = after_open.find("</a>") else {
            break;
        };
        let title = strip_html_to_text(&after_open[..close_a]);

        // Look ahead for the nearest result__snippet before the next result__a.
        let after_title = &after_open[close_a + 4..];
        let next_anchor = after_title.find("result__a").unwrap_or(after_title.len());
        let chunk = &after_title[..next_anchor];
        let snippet = chunk
            .find("result__snippet")
            .and_then(|s_idx| {
                let s_rest = &chunk[s_idx..];
                let s_open = s_rest.find('>')?;
                let body = &s_rest[s_open + 1..];
                let s_close = body.find("</a>").or_else(|| body.find("</div>"))?;
                Some(strip_html_to_text(&body[..s_close]))
            })
            .unwrap_or_default();

        if !title.is_empty() && !url.is_empty() {
            results.push((title, url, snippet));
        }

        cursor = &after_title[next_anchor..];
    }
    results
}

fn percent_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => {
                use std::fmt::Write;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

/// Search the public web via DuckDuckGo HTML lite.
pub async fn web_search(arguments: &Value) -> Result<ToolOutcome, String> {
    let query = arguments
        .get("query")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing 'query' argument.".to_string())?;
    let max_results = arguments
        .get("max_results")
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).clamp(1, 8))
        .unwrap_or(5);

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(WEB_USER_AGENT)
        .build()
        .map_err(|err| format!("Failed to initialize HTTP client: {err}"))?;

    let search_url = format!(
        "https://html.duckduckgo.com/html/?q={}",
        percent_encode_query(query)
    );
    let response = client
        .get(&search_url)
        .send()
        .await
        .map_err(|err| format!("Web search request failed: {err}"))?;

    if !response.status().is_success() {
        return Err(format!("Web search returned HTTP {}", response.status()));
    }

    let html = response
        .text()
        .await
        .map_err(|err| format!("Failed to read search response: {err}"))?;

    let results = parse_ddg_html_results(&html, max_results);
    if results.is_empty() {
        let msg = format!("No web results found for \"{query}\".");
        return Ok(ToolOutcome {
            content_for_model: msg.clone(),
            ui_result: msg,
        });
    }

    let mut lines = Vec::with_capacity(results.len() * 3);
    for (idx, (title, url, snippet)) in results.iter().enumerate() {
        lines.push(format!("{}. {title}", idx + 1));
        lines.push(format!("   URL: {url}"));
        if !snippet.is_empty() {
            lines.push(format!("   {snippet}"));
        }
    }
    let body = lines.join("\n");
    Ok(ToolOutcome {
        content_for_model: body,
        ui_result: format!("Found {} web result(s) for \"{query}\".", results.len()),
    })
}

/// Fetch and extract readable text from a public HTTP(S) URL.
pub async fn fetch_url(arguments: &Value) -> Result<ToolOutcome, String> {
    let url = arguments
        .get("url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing 'url' argument.".to_string())?;

    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only http:// and https:// URLs are supported.".to_string());
    }
    if is_disallowed_web_host(url) {
        return Err("Refusing to fetch localhost or private network addresses.".to_string());
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(WEB_USER_AGENT)
        .build()
        .map_err(|err| format!("Failed to initialize HTTP client: {err}"))?;

    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|err| format!("Failed to fetch {url}: {err}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Fetching {url} returned HTTP {}",
            response.status()
        ));
    }

    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| format!("Failed reading response body: {err}"))?
    {
        if bytes.len() >= MAX_WEB_RESPONSE_BYTES {
            break;
        }
        let remaining = MAX_WEB_RESPONSE_BYTES - bytes.len();
        bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
    }

    let raw = String::from_utf8_lossy(&bytes);
    let extracted = if content_type.contains("html") || raw.trim_start().starts_with('<') {
        strip_html_to_text(&raw)
    } else {
        raw.trim().to_string()
    };

    let (text, truncated) = truncate_output(&extracted, MAX_COMMAND_OUTPUT_CHARS);
    let suffix = if truncated {
        "\n\n[Truncated to fit context window.]"
    } else {
        ""
    };
    let content_for_model = format!("URL: {url}\n\n{text}{suffix}");
    let ui_result = format!("Fetched {} chars from {url}.", text.len());

    Ok(ToolOutcome {
        content_for_model,
        ui_result,
    })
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
        "find_files" => find_files(workspace, arguments),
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
        "generate_document" => generate_document(workspace, arguments),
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

fn is_extractable_document_extension(ext: &str) -> bool {
    matches!(ext, "pdf" | "docx" | "pptx" | "xlsx" | "rtf")
}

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

    let extension = resolved
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase())
        .unwrap_or_default();

    let (source, document_format, extraction_warnings) =
        if is_extractable_document_extension(&extension) {
            if metadata.len() > crate::extraction::MAX_DOCUMENT_BYTES {
                return Err("That document is too large to read.".into());
            }
            let extracted = crate::extraction::extract_file(&resolved, &extension, metadata.len())?
                .ok_or_else(|| "Could not extract text from that document.".to_string())?;
            (extracted.text, Some(extension), extracted.warnings)
        } else {
            if metadata.len() > MAX_TOOL_FILE_BYTES {
                return Err("That file is too large to read.".into());
            }
            let text = fs::read_to_string(&resolved).map_err(|error| error.to_string())?;
            (text, None, Vec::new())
        };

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
    let mut payload = json!({
        "path": relative,
        "totalLines": total_lines,
        "lines": body,
        "truncated": truncated,
    });
    if let Some(fmt) = &document_format {
        payload["format"] = json!(fmt);
    }
    if !extraction_warnings.is_empty() {
        payload["warnings"] = json!(extraction_warnings);
    }
    let model_content = payload.to_string();

    let ui_result = if let Some(fmt) = &document_format {
        format!(
            "{} ({}, {total_lines} lines{})",
            relative,
            fmt.to_ascii_uppercase(),
            if truncated { ", partial" } else { "" }
        )
    } else {
        format!(
            "{} ({total_lines} lines{})",
            relative,
            if truncated { ", partial" } else { "" }
        )
    };

    Ok(ToolOutcome {
        ui_result,
        content_for_model: model_content,
    })
}

/// Read an image file so the model can actually look at it.
///
/// `read_file` reads text, so an image makes it fail with an unhelpful
/// "stream did not contain valid UTF-8". This is the fallback the agent calls
/// first: it returns `Ok(None)` when the path is not an image, which tells the
/// caller to carry on down the text path.
///
/// The image is downscaled and re-encoded as JPEG before it is returned. A
/// 4000×3000 PNG is several megabytes of base64 for no benefit — the model's
/// vision encoder downsamples past [`IMAGE_MAX_EDGE`] regardless, and the
/// context meter charges for every character of it.
///
/// The second value in the tuple is the data URL, which the caller has to put
/// on a *user* message: neither provider accepts an image on a tool result.
pub fn read_image(
    workspace: &Workspace,
    arguments: &Value,
) -> Result<Option<(ToolOutcome, String)>, String> {
    let raw_path = arguments
        .get("path")
        .or_else(|| arguments.get("file_path"))
        .and_then(|value| value.as_str())
        .ok_or_else(|| "Missing string argument 'path'.".to_string())?;

    let resolved = workspace.resolve_readable(raw_path)?;
    let extension = resolved
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !crate::extraction::is_supported_image_extension(&extension) {
        return Ok(None);
    }

    let metadata = fs::metadata(&resolved).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("That path is not a file.".into());
    }
    if metadata.len() > MAX_IMAGE_READ_BYTES {
        return Err(format!(
            "That image is too large to read ({} MiB maximum).",
            MAX_IMAGE_READ_BYTES / (1024 * 1024)
        ));
    }

    let bytes = fs::read(&resolved).map_err(|error| error.to_string())?;
    let original = image::load_from_memory(&bytes)
        .map_err(|error| format!("Could not decode that image: {error}"))?;
    let (original_width, original_height) = (original.width(), original.height());

    // `thumbnail` is a fast box-filter resize: it preserves the aspect ratio
    // but rounds, so a small image can come back a pixel smaller than it went
    // in. Only resize when the image is actually over the limit.
    let scaled = if original_width.max(original_height) > IMAGE_MAX_EDGE {
        original.thumbnail(IMAGE_MAX_EDGE, IMAGE_MAX_EDGE)
    } else {
        original
    };
    let (width, height) = (scaled.width(), scaled.height());

    // JPEG has no alpha channel. Flattening onto white keeps a transparent PNG
    // from turning into black pixels, which is what a naive encode would do.
    let flattened = image::DynamicImage::ImageRgb8(scaled.to_rgb8());

    let mut encoded = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(
        &mut Cursor::new(&mut encoded),
        IMAGE_JPEG_QUALITY,
    )
    .encode_image(&flattened)
    .map_err(|error| format!("Could not re-encode that image: {error}"))?;

    let relative = workspace.display_path(&resolved);
    let data_url = format!("data:image/jpeg;base64,{}", crate::encode_base64(&encoded));

    let outcome = ToolOutcome {
        content_for_model: json!({
            "path": relative,
            "kind": "image",
            "width": width,
            "height": height,
            "originalWidth": original_width,
            "originalHeight": original_height,
            "sentBytes": encoded.len(),
        })
        .to_string(),
        ui_result: format!(
            "{relative} (image, {width}×{height}, {} KB)",
            encoded.len() / 1024
        ),
    };

    Ok(Some((outcome, data_url)))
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

/// Simple glob matcher supporting `*`, `**`, and `?` (case-insensitive).
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            while pi + 1 < p.len() && p[pi + 1] == '*' {
                pi += 1;
            }
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(s) = star_idx {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Score a relative path against a query (higher = better IDE-style match).
fn score_file_match(relative: &str, query: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(1);
    }
    let rel_lower = relative.to_ascii_lowercase();
    let q_lower = query.to_ascii_lowercase();
    let file_name = Path::new(relative)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(relative)
        .to_ascii_lowercase();

    if q_lower.contains('*') || q_lower.contains('?') {
        if glob_match(&q_lower, &rel_lower) || glob_match(&q_lower, &file_name) {
            return Some(80 - (rel_lower.len().min(40) as i32));
        }
        return None;
    }

    if file_name == q_lower {
        return Some(100);
    }
    if file_name.starts_with(&q_lower) {
        return Some(90);
    }
    let stem = Path::new(&file_name)
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or(&file_name);
    if stem == q_lower {
        return Some(95);
    }
    if rel_lower.split('/').any(|seg| seg == q_lower) {
        // Strong match for route folders like `src/app/dashboard/page.tsx`
        let route_bonus = if matches!(
            file_name.as_str(),
            "page.tsx"
                | "page.ts"
                | "page.jsx"
                | "page.js"
                | "route.ts"
                | "layout.tsx"
                | "+page.svelte"
        ) {
            8
        } else {
            0
        };
        return Some(80 + route_bonus);
    }
    if file_name.contains(&q_lower) {
        return Some(70);
    }
    if rel_lower.contains(&q_lower) {
        return Some(50 - (rel_lower.matches('/').count().min(10) as i32));
    }
    None
}

fn find_files(workspace: &Workspace, arguments: &Value) -> Result<ToolOutcome, String> {
    let query = arguments
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let max_results = arguments
        .get("max_results")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(1, MAX_SEARCH_RESULTS))
        .unwrap_or(40);
    let root = match arguments
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(p) => workspace.resolve(p)?,
        None => workspace.root().to_path_buf(),
    };
    if !root.is_dir() {
        return Err("That path is not a folder.".into());
    }

    let mut rel_paths: Vec<String> = Vec::new();
    let mut engine = "builtin";

    let mut rg_cmd = std::process::Command::new("rg");
    crate::command_no_window(&mut rg_cmd);
    rg_cmd.arg("--files").arg(&root);
    if let Ok(output) = rg_cmd.output()
        && output.status.success()
    {
        engine = "ripgrep";
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let rel = workspace.display_path(Path::new(trimmed));
            rel_paths.push(rel);
            if rel_paths.len() >= MAX_SEARCH_FILES {
                break;
            }
        }
    } else {
        let mut stack = vec![root];
        let mut seen = 0usize;
        while let Some(dir) = stack.pop() {
            if seen >= MAX_SEARCH_FILES {
                break;
            }
            let Ok(read_dir) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in read_dir.flatten() {
                if seen >= MAX_SEARCH_FILES {
                    break;
                }
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if meta.is_dir() {
                    if name_str.starts_with('.')
                        || matches!(
                            name_str.as_ref(),
                            "node_modules"
                                | "target"
                                | "dist"
                                | "build"
                                | ".next"
                                | "venv"
                                | "__pycache__"
                        )
                    {
                        continue;
                    }
                    stack.push(path);
                } else if meta.is_file() {
                    seen += 1;
                    rel_paths.push(workspace.display_path(&path));
                }
            }
        }
    }

    let mut scored: Vec<(i32, String)> = rel_paths
        .into_iter()
        .filter_map(|rel| score_file_match(&rel, query).map(|score| (score, rel)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let files: Vec<String> = scored
        .into_iter()
        .take(max_results)
        .map(|(_, rel)| rel)
        .collect();

    let model_content = json!({
        "query": query,
        "engine": engine,
        "matchCount": files.len(),
        "files": files,
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!("{} files", files.len()),
        content_for_model: model_content,
    })
}

/// Detect commands that write or execute throwaway probe scripts in `/tmp` or `$TMPDIR`.
pub fn detect_throwaway_tmp_probe(command: &str) -> Option<&'static str> {
    let lower = command.to_ascii_lowercase();
    let mentions_tmp =
        lower.contains("/tmp/") || lower.contains("$tmpdir/") || lower.contains("${tmpdir}/");
    if !mentions_tmp {
        return None;
    }
    let has_script_ext = [".js", ".mjs", ".cjs", ".ts", ".py", ".sh", ".rb"]
        .iter()
        .any(|ext| lower.contains(ext));
    if !has_script_ext {
        return None;
    }
    Some(
        "Creating throwaway probe scripts in /tmp is disabled in structured workspace mode. Use find_files, list_dir, search_code, read_file, or query_graph to inspect the codebase directly, and edit_file/write_file to modify files.",
    )
}

fn search_code_with_ripgrep(
    workspace: &Workspace,
    root: &Path,
    pattern: &str,
    use_regex: bool,
    case_insensitive: bool,
    max_results: usize,
) -> Option<Result<Vec<Value>, String>> {
    let mut cmd = std::process::Command::new("rg");
    crate::command_no_window(&mut cmd);
    cmd.args([
        "--line-number",
        "--no-heading",
        "--color",
        "never",
        "--with-filename",
        "--max-filesize",
        "2M",
    ]);
    if !use_regex {
        cmd.arg("--fixed-strings");
    }
    if case_insensitive {
        cmd.arg("--ignore-case");
    }
    cmd.arg("-e").arg(pattern).arg(root);

    let output = match cmd.output() {
        Ok(out) => out,
        Err(_) => return None,
    };

    if output.status.code() == Some(2) {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Some(Err(if stderr.is_empty() {
            "Invalid search pattern.".to_string()
        } else {
            stderr
        }));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut matches = Vec::new();
    for line in stdout.lines() {
        if matches.len() >= max_results {
            break;
        }
        let bytes = line.as_bytes();
        let search_start = if bytes.len() >= 2 && bytes[1] == b':' {
            2
        } else {
            0
        };
        let Some(first_colon_rel) = line[search_start..].find(':') else {
            continue;
        };
        let first_colon = search_start + first_colon_rel;
        let rest = &line[first_colon + 1..];
        let Some(second_colon) = rest.find(':') else {
            continue;
        };
        let Ok(line_no) = rest[..second_colon].parse::<usize>() else {
            continue;
        };
        let text = &rest[second_colon + 1..];
        let matched_path = Path::new(&line[..first_colon]);
        let relative = workspace.display_path(matched_path);
        matches.push(json!({
            "path": relative,
            "line": line_no,
            "text": text.trim().chars().take(240).collect::<String>(),
        }));
    }

    Some(Ok(matches))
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

    let use_regex = arguments
        .get("regex")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);

    let case_insensitive = arguments
        .get("case_insensitive")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);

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

    if let Some(rg_result) = search_code_with_ripgrep(
        workspace,
        &root,
        pattern,
        use_regex,
        case_insensitive,
        max_results,
    ) {
        let matches = rg_result?;
        let model_content = json!({
            "pattern": pattern,
            "engine": "ripgrep",
            "matchCount": matches.len(),
            "matches": matches,
        })
        .to_string();

        return Ok(ToolOutcome {
            ui_result: format!("{} matches", matches.len()),
            content_for_model: model_content,
        });
    }

    let pattern_lower = if case_insensitive {
        Some(pattern.to_lowercase())
    } else {
        None
    };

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
                if name.starts_with('.')
                    || matches!(
                        name.as_ref(),
                        "node_modules" | "target" | "dist" | "build" | "venv" | "__pycache__"
                    )
                {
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
                let matched = match &pattern_lower {
                    Some(needle) => line.to_lowercase().contains(needle),
                    None => line.contains(pattern),
                };
                if !matched {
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
        "engine": "builtin",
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
        crate::command_no_window(&mut c);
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

    // Cap captured bytes per stream to avoid unbounded RAM growth on huge
    // outputs while still draining the pipe to EOF so the child never blocks.
    const MAX_CAPTURE_BYTES: usize = MAX_COMMAND_OUTPUT_CHARS * 4;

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
                    if guard.len() < MAX_CAPTURE_BYTES {
                        let remaining = MAX_CAPTURE_BYTES - guard.len();
                        guard.extend_from_slice(&chunk[..n.min(remaining)]);
                    }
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
                    if guard.len() < MAX_CAPTURE_BYTES {
                        let remaining = MAX_CAPTURE_BYTES - guard.len();
                        guard.extend_from_slice(&chunk[..n.min(remaining)]);
                    }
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

    let stdout_bytes = stdout_buf
        .lock()
        .map(|mut g| std::mem::take(&mut *g))
        .unwrap_or_default();
    let stderr_bytes = stderr_buf
        .lock()
        .map(|mut g| std::mem::take(&mut *g))
        .unwrap_or_default();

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

fn generate_document(workspace: &Workspace, arguments: &Value) -> Result<ToolOutcome, String> {
    let raw_path = arguments
        .get("path")
        .or_else(|| arguments.get("file_path"))
        .and_then(|value| value.as_str())
        .ok_or_else(|| "Missing string argument 'path'.".to_string())?;

    let resolved = workspace.resolve_writable(raw_path)?;
    let format_arg = arguments.get("format").and_then(|v| v.as_str());
    let format = crate::docgen::DocumentFormat::from_str_or_path(format_arg, &resolved)?;
    let spec: crate::docgen::DocumentSpec = serde_json::from_value(arguments.clone())
        .map_err(|error| format!("Invalid document specification: {error}"))?;

    let generated = crate::docgen::generate(format, &spec)?;

    if let Some(parent) = resolved.parent()
        && !parent.exists()
    {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    reject_symlink_in_chain(workspace.root(), &resolved)?;
    assert_still_inside(workspace, &resolved)?;

    fs::write(&resolved, &generated.bytes).map_err(|error| error.to_string())?;

    let relative = workspace.display_path(&resolved);
    let model_content = json!({
        "path": relative,
        "format": format.extension(),
        "bytes": generated.bytes.len(),
        "written": true,
        "summary": generated.summary,
    })
    .to_string();

    Ok(ToolOutcome {
        ui_result: format!("{} · {}", relative, generated.summary),
        content_for_model: model_content,
    })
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

    /// A PNG far larger than `IMAGE_MAX_EDGE`, so the downscale is exercised.
    fn workspace_with_image(name: &str, width: u32, height: u32) -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut bytes = Vec::new();
        image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        })
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("encode png");
        fs::write(dir.path().join(name), bytes).expect("write png");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        (dir, workspace)
    }

    #[test]
    fn read_image_downscales_a_large_png_and_returns_a_data_url() {
        let (_dir, workspace) = workspace_with_image("big.png", 2400, 1800);
        let (outcome, data_url) = read_image(&workspace, &json!({ "path": "big.png" }))
            .expect("read image")
            .expect("a .png is an image");

        assert!(data_url.starts_with("data:image/jpeg;base64,"));
        // The aspect ratio survives: 2400×1800 is 4:3, so 1568 wide gives 1176.
        assert!(outcome.content_for_model.contains("\"width\":1568"));
        assert!(outcome.content_for_model.contains("\"height\":1176"));
        assert!(outcome.content_for_model.contains("\"originalWidth\":2400"));
        assert!(outcome.ui_result.contains("big.png"));
    }

    #[test]
    fn read_image_leaves_a_small_image_at_its_own_size() {
        let (_dir, workspace) = workspace_with_image("small.png", 64, 48);
        let (outcome, _) = read_image(&workspace, &json!({ "path": "small.png" }))
            .expect("read image")
            .expect("a .png is an image");
        // `thumbnail` never upscales, so a small image is passed through as-is.
        assert!(outcome.content_for_model.contains("\"width\":64"));
        assert!(outcome.content_for_model.contains("\"height\":48"));
    }

    #[test]
    fn read_image_declines_a_text_file_so_the_text_path_runs() {
        let (_dir, workspace) = workspace_with_file("a.txt", "one\n");
        assert!(
            read_image(&workspace, &json!({ "path": "a.txt" }))
                .expect("not an error")
                .is_none()
        );
    }

    #[test]
    fn read_image_reads_past_the_text_file_cap() {
        // Incompressible noise, so the PNG is genuinely past `read_file`'s
        // 2 MiB text cap and only the separate image budget allows it.
        let dir = tempfile::tempdir().expect("temp dir");
        let mut bytes = Vec::new();
        let mut noise = 0x2545_f491_4f6c_dd1du64;
        let pixels = image::RgbImage::from_fn(1200, 900, |_, _| {
            // xorshift: cheap, and random enough that PNG cannot compress it.
            noise ^= noise << 13;
            noise ^= noise >> 7;
            noise ^= noise << 17;
            image::Rgb([noise as u8, (noise >> 8) as u8, (noise >> 16) as u8])
        });
        pixels
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .expect("encode png");
        fs::write(dir.path().join("noise.png"), &bytes).expect("write png");
        let workspace = Workspace::new(dir.path()).expect("workspace");

        assert!(
            bytes.len() as u64 > MAX_TOOL_FILE_BYTES,
            "fixture must exceed the text cap, was {} bytes",
            bytes.len()
        );
        assert!(
            read_image(&workspace, &json!({ "path": "noise.png" }))
                .expect("read image")
                .is_some()
        );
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
    fn search_code_supports_case_insensitive_search() {
        let (_dir, workspace) = workspace_with_file("a.txt", "Hello World\nsecond line\n");
        let outcome = execute_tool(
            &workspace,
            None,
            "search_code",
            &json!({ "pattern": "hello world", "case_insensitive": true }),
        )
        .expect("search");
        assert!(outcome.content_for_model.contains("Hello World"));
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

    #[test]
    fn generate_document_and_read_file_roundtrip_all_formats() {
        let (_temp, workspace) = temp_workspace();

        // 1. PDF
        let pdf_out = execute_tool(
            &workspace,
            None,
            "generate_document",
            &json!({
                "path": "docs/report.pdf",
                "title": "Orbit Report",
                "content": "# Summary\n\nGenerated inside workspace."
            }),
        )
        .expect("generate pdf");
        assert!(pdf_out.ui_result.contains("docs/report.pdf"));
        let pdf_read = execute_tool(
            &workspace,
            None,
            "read_file",
            &json!({ "path": "docs/report.pdf" }),
        )
        .expect("read pdf");
        assert!(pdf_read.content_for_model.contains("Orbit Report"));
        assert!(pdf_read.ui_result.contains("PDF"));

        // 2. DOCX
        execute_tool(
            &workspace,
            None,
            "generate_document",
            &json!({
                "path": "docs/memo.docx",
                "title": "Design Memo",
                "content": "## Decisions\n- Keep it local"
            }),
        )
        .expect("generate docx");
        let docx_read = execute_tool(
            &workspace,
            None,
            "read_file",
            &json!({ "path": "docs/memo.docx" }),
        )
        .expect("read docx");
        assert!(docx_read.content_for_model.contains("Design Memo"));
        assert!(docx_read.content_for_model.contains("Keep it local"));

        // 3. PPTX
        execute_tool(
            &workspace,
            None,
            "generate_document",
            &json!({
                "path": "docs/deck.pptx",
                "slides": [
                    { "title": "Launch Deck", "subtitle": "Q4" },
                    { "title": "Highlights", "bullets": ["Fast", "Private"], "notes": "Speak slowly." }
                ]
            }),
        )
        .expect("generate pptx");
        let pptx_read = execute_tool(
            &workspace,
            None,
            "read_file",
            &json!({ "path": "docs/deck.pptx" }),
        )
        .expect("read pptx");
        assert!(pptx_read.content_for_model.contains("Launch Deck"));
        assert!(pptx_read.content_for_model.contains("Speak slowly."));

        // 4. XLSX
        execute_tool(
            &workspace,
            None,
            "generate_document",
            &json!({
                "path": "docs/metrics.xlsx",
                "sheets": [{
                    "name": "KPIs",
                    "headers": ["Metric", "Value"],
                    "rows": [["Users", 1200], ["NPS", 72]]
                }]
            }),
        )
        .expect("generate xlsx");
        let xlsx_read = execute_tool(
            &workspace,
            None,
            "read_file",
            &json!({ "path": "docs/metrics.xlsx" }),
        )
        .expect("read xlsx");
        assert!(xlsx_read.content_for_model.contains("KPIs"));
        assert!(xlsx_read.content_for_model.contains("1200"));
    }

    #[test]
    fn general_chat_without_workspace_excludes_all_folder_and_document_tools() {
        let general_defs = chat_tool_definitions(false, false);
        let names: Vec<&str> = general_defs
            .iter()
            .filter_map(|d| d.get("function")?.get("name")?.as_str())
            .collect();

        for forbidden in [
            "search_workspace",
            "read_file",
            "generate_document",
            "doc_toc",
            "doc_search",
            "doc_read_range",
            "web_search",
            "fetch_url",
        ] {
            assert!(
                !names.contains(&forbidden),
                "General Chat without a folder must not expose `{forbidden}`"
            );
        }

        assert!(names.contains(&"calculate_math"));
        assert!(names.contains(&"convert_units"));
        assert!(names.contains(&"get_current_datetime"));

        let folder_defs = chat_tool_definitions(true, false);
        let folder_names: Vec<&str> = folder_defs
            .iter()
            .filter_map(|d| d.get("function")?.get("name")?.as_str())
            .collect();
        for expected in [
            "search_workspace",
            "read_file",
            "generate_document",
            "doc_toc",
            "doc_search",
            "doc_read_range",
        ] {
            assert!(
                folder_names.contains(&expected),
                "Folder-attached Chat should expose `{expected}`"
            );
        }
    }
}
