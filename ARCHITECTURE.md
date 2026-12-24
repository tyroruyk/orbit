# ORBIT Architecture

## 1. Purpose and scope

This document describes the architecture implemented by **ORBIT** (*Open
Recursive Base for Intelligent Tooling*) — a local-first **AI workspace and
Agent Harness**. It is intended for contributors working on the Rust agent
harness (`src-tauri/src/agent/`), the Tree-sitter Code Knowledge Graph, the dual
model providers (local Ollama and external OpenAI-compatible APIs), the
React/Tauri frontend, or the SQLite persistence layer.

ORBIT is a single-user, local-first desktop application. Its UI is a React
application hosted in a Tauri 2 webview; the agent tool loop, harness
profiles, live resource meter, self-managed context, thinking policy,
auto-compaction, evolving workspace playbook, propose–probe–compose subagents,
code graph extraction, and model HTTP streaming all run in Rust. Agent sessions,
messages, project memory, permission rules, playbook entries, code graphs, and
workspace registrations are stored in one local SQLite database (`orbit.db`).
Original source files remain at their existing paths.

**Scope note.** ORBIT is a *workspace*, not a vertical product. The agent's
tools act on whatever files exist in the folder the user selects — source code,
notes, research material, or scratch files. The Code Knowledge Graph is an
*addition* that applies when the workspace contains source code; it is not a
precondition for using the agent. Two modes share one console and one session
store:

- **Chat** — a plain conversation with the model. No tools, no workspace, no
  graph. This is the mode for thinking, drafting, and quick questions.
- **Code** — the agent mode. Tools are enabled, the selected workspace is
  attached, the code graph is loaded for that workspace, project instructions
  and playbook lessons are injected, and every mutating action is subject to
  permission rules and diff approval.

The mode is a frontend concern that maps to `enable_tools` and the workspace
argument on the `agent_chat` command. Nothing in the Rust agent core assumes
the workspace contains code; the graph is simply `None` for a workspace with
nothing parseable in it.

## 2. System context

```mermaid
flowchart LR
    User --> UI["React UI in Tauri webview (Console, Rail, Inspector)"]
    UI -->|Tauri invoke / Channel events| Harness["Rust Agent Harness (src-tauri/src/agent/)"]
    Harness --> Graph["Tree-Sitter Code Knowledge Graph (8 MiB + sniff)"]
    Harness --> Meter["TurnMeter + Freehand CLI Env Probe + manage_context"]
    Harness --> Playbook["Harness² (Validator + Reflector + Playbook)"]
    Harness --> Evolve["AlphaEvolve Core (evolve.rs + auto eval)"]
    Harness --> Policy["Auto Think (thinking.rs) + Profile Router (resolve_auto) + Orientation (orientation.rs)"]
    Harness -->|shared SqlitePool| DB[("orbit.db")]
    Harness -->|Workspace-confined tools| FS["User-selected workspace & folders"]
    Harness -->|HTTP over loopback| Ollama["Ollama at 127.0.0.1:11434"]
    Harness -->|Optional HTTPS (Agent only)| External["External OpenAI-compatible API"]
```

### Runtime boundaries

- **React frontend:** navigation, page state, user interaction, rendering, and
  in-memory chat transcript state. It reaches the backend only through Tauri
  commands — there is no second database bridge.
- **Tauri IPC:** typed-by-convention command calls (`invoke`) and streaming
  channel events connect the webview to Rust.
- **Rust backend:** filesystem traversal, code graph extraction, Ollama and
  external-provider communication, the agent tool loop, permission decisions,
  and all storage writes.
- **SQLite:** durable application state; no separate database server is
  required. A single `SqlitePool` is owned by the Rust side and shared by every
  command.
- **Ollama:** optional local process for chat and inference. ORBIT calls its
  loopback HTTP API directly.
- **OpenAI-compatible API:** optional model backend the user configures in
  Settings. ORBIT calls its chat-completions endpoint directly; nothing is
  proxied through an ORBIT server.
- **Operating system:** folder picker, opening indexed files, and platform
  packaging.

## 3. Technology and repository layout

| Area | Implementation |
|---|---|
| Desktop shell | Tauri 2, Rust 2024 |
| UI | React 19, TypeScript 6, Vite 8 (rolldown) |
| Local persistence | SQLite through Rust `sqlx` — one pool, no JS-side bridge |
| Local inference | Ollama HTTP API, requested only at `127.0.0.1:11434` |
| External inference | OpenAI-compatible chat-completions API, configured by the user |
| Code understanding | tree-sitter AST parsing for Rust, TypeScript/TSX, JavaScript, and Python |
| Document search | SQLite FTS5 with `bm25()` ranking, prefix matching, and accent folding |
| Graph rendering | No canvas graph view — the code graph is queried through agent tools |

Important source areas:

```text
src/
  main.tsx                    React root
  App.tsx                     Navigation, workspaces, sessions, settings coordination
  components/                  Shared UI: code blocks, diffs, custom select, provider settings
  features/console/            Harness console: composer, transcript, streaming, approvals
    HarnessConsole.tsx           The console shell and its turn lifecycle
    useAgentStream.ts            The streaming engine (rAF-batched publishing)
    Composer.tsx                 The message composer and its slash/mention popups
    MessageItem.tsx              Transcript message rendering
    ApprovalCard.tsx             Write/command approval card
    ConsoleTopbar.tsx            Title, workspace switcher, and mode-aware index/graph badge
    ResourceMeter.tsx            Live context/round/time meter
  features/workspaces/        Workspace rail: folders, sessions, archive
    WorkspaceRail.tsx            The left rail
  features/inspector/        Inspector drawer: changes, files, harness, summary, search
    InspectorDrawer.tsx          The drawer shell and its mode-dependent tabs
    SummaryPanel.tsx             Workspace digest (Chat mode)
    SearchPanel.tsx              Debounced FTS5 workspace search (Chat mode)
  features/settings/         Settings page
    SettingsPage.tsx             Provider, storage, and app settings
  features/palette/          Command palette
    CommandPalette.tsx           The ⌘K palette
  lib/                         Pure helpers, unit tested with `node --test`
    agentSessions.ts              Session helpers, transcript helpers, date grouping
    agentMemory.ts                Project-instructions helpers
    modeScope.ts                  Per-mode scope rules: session routing and filtering
    permissions.ts                Permission-rule helpers
    diff.ts                       Diff helpers
    subagents.ts                  Subagent helpers
    externalProvider.ts           External-provider helpers
    transcript.ts                 Transcript merge helpers
    thinking.ts                   Thinking-policy helpers, labels, normalisation
    autoCompact.ts                Auto-compact clamping and labels
    modelLabel.ts                 Model badge label helpers
    searchQuery.ts                FTS5 query sanitising
    workspaceSearch.ts            Search panel helpers
    slashCommands.ts              Slash-command definitions
src-tauri/
  src/main.rs                 Native executable entry point
  src/lib.rs                  Tauri command registration and shared state
  src/db.rs                   The SQLite pool, schema, and migrations
  src/search.rs               FTS5 index: schema, bm25 queries, folder scanning, summaries
  src/extraction.rs           Text extraction for PDF, DOCX, XLSX, PPTX, RTF, and OCR
  src/window_state.rs         Window geometry, monitor-bounds validation, and close/quit persistence
  src/code_graph/             Code knowledge graph: AST extraction, graph assembly, query engine
    symbols.rs                  tree-sitter symbol and relationship extraction
  src/agent/                  Agent harness: workspace confinement, tools, permissions, memory, subagents
    workspace.rs                Path confinement for all agent filesystem access
    tools.rs                    Agent tools (filesystem, graph-backed, shell, mutating)
    permissions.rs              Allow/ask/deny rule engine
    memory.rs                   Project instructions and permission storage
    playbook.rs                 Evolving workspace playbook
    context.rs                  Self-managed context (pins, compaction)
    autocompact.rs              Harness-side compaction: policy, storage, pairing-safe split
    thinking.rs                 Thinking policy: classifier, complex-task detection, and per-turn level decision
    orientation.rs              Zero-LLM Turn-1 workspace mental map (stack, depth-2 layout, routes/entrypoints)
    web.rs                      Zero-config web search (DDG HTML/Lite, recency, domains, parallel excerpts) & Markdown URL reader
    meter.rs                    Turn resource meter
    probe.rs                    Propose–probe–compose subagent probes
    subagents.rs                Subagent definitions and frontmatter parsing
    diff.rs                     Line diffs for the write-approval preview
    providers.rs                External OpenAI-compatible provider config storage
    sessions.rs                 Agent session and message persistence
    commands.rs                 Agent Tauri commands
  src/providers/              Model backend abstraction (`ollama.rs`, `openai.rs`)
  capabilities/default.json  Webview plugin/command permissions
  tauri.conf.json             Build integration, window, bundle configuration
```

## 4. Component responsibilities

### 4.1 Frontend shell

`src/main.tsx` mounts `App` in React strict mode. `App.tsx` owns the top-level
view selection (console, inspector, settings), the workspace list, the session
list, and the model selection. It coordinates folder selection, the initial
load of workspaces and sessions, and the global keyboard shortcuts.

The views are mounted as distinct components:

- **Console** (`features/console/HarnessConsole.tsx`): runs the agent
  turn over the selected workspace. Tool calls, results, and reasoning are
  streamed and rendered inline.
- **Rail** (`features/workspaces/WorkspaceRail.tsx`): workspace picker,
  session list grouped by date, and the archive.
- **Inspector** (`features/inspector/InspectorDrawer.tsx`): mode-dependent tabs.
  Code mode gets project memory, permission rules, and the workspace playbook;
  Chat mode gets a workspace summary and full-text search.
- **Settings** (`features/settings/SettingsPage.tsx`): external provider
  configuration, storage statistics, and app preferences.
- **Command palette** (`features/palette/CommandPalette.tsx`): the ⌘K palette.

The Inspector and the Settings page are loaded lazily, so neither is in the
initial bundle.

The frontend invokes Rust using `@tauri-apps/api/core`. Dialog and OS opener
features use the Tauri dialog and opener plugins. **All persistence goes
through Rust commands** — there is no `@tauri-apps/plugin-sql` and no
JavaScript-side SQL.

### 4.2 Per-mode scopes

Chat and Code each remember their own folder and their own conversation. The
state is one object keyed by mode, held in `App.tsx`:

```ts
type ModeScope = { workspacePath: string; sessionId: string | null };
type ModeScopes = Record<AppMode, ModeScope>;
```

One object rather than four separate pieces of state, because the writes are
always "the current mode's slot". It makes cross-mode clobbering structurally
impossible: `handleModeChange` never writes to the scopes at all, so switching
modes cannot disturb what the other mode was showing.

`activeWorkspacePath` and `activeSessionId` are plain reads of the current
mode's slot, so every consumer keeps the same shape it had before the split.
The `activeWorkspace` memo — the single derived value the console and the
Inspector consume — does not change either: making its *input* mode-scoped
makes it mode-scoped.

Two consequences worth spelling out:

- **The file list is per mode.** Chat's `@` mentions must never offer Code's
  files, so the listing is stored per mode with a per-mode request-sequence
  guard: listing files walks a directory tree, and a request for the folder
  the user just left can land after the one for the folder they moved to.
- **Approvals do not cross modes.** An approval belongs to the turn that
  raised it, so switching modes clears the pending ones.

The per-mode folder and conversation are persisted under separate localStorage
keys (`orbit.workspace.chat` / `.code`, `orbit.session.chat` / `.code`). The
legacy single-folder key `orbit.lastWorkspace` is read once at startup and
seeds both modes, so no mode is left without somewhere to work. It is left on
disk deliberately: an older build run against the same profile still finds it.

The routing rules — which sessions belong to which list, and which mode a
session opens in — live in `src/lib/modeScope.ts`, free of React and Tauri, so
they are unit tested with `node --test`.

### 4.3 Rust/Tauri backend

`src-tauri/src/main.rs` delegates to `orbit_lib::run()`. The library registers
the dialog, opener, and updater plugins, manages the agent and database
state, and exposes the application command set through Tauri's invoke handler.

`lib.rs` owns cross-cutting operations and shared state:

- `DbState` holds the single `SqlitePool` and the Default Workspace path.
- `AgentState` holds the Ollama provider, the external provider map, the
  running turns keyed by request ID, the pending approvals, and the
  per-session tool allowlist.
- `WindowState` persists window geometry across launches.

Specialized backend logic is separated into:

- `db.rs`: the WAL-tuned SQLite pool, the idempotent schema, and the column
  migrations that bring an older database up to date.
- `window_state.rs`: loads and persists `window-state.json` under the
  application config/data directory, validates saved coordinates against
  currently connected monitors, restores geometry before showing the main window,
  and flushes updates on resize/move/close/exit.
- `code_graph/`: deterministic code understanding. `symbols.rs` extracts symbols
  and relationships with tree-sitter; `mod.rs` assembles them into a graph,
  persists it incrementally, and answers `query`, `path`, and `explain`
  questions. No LLM is involved in building the graph.
- `agent/`: the agent harness. `workspace.rs` confines every filesystem access to
  a chosen root, `tools.rs` implements the tool set, `permissions.rs` decides
  what runs without asking, `memory.rs` stores the project's standing
  instructions, `playbook.rs` holds the evolving workspace playbook,
  `subagents.rs` defines the agents the main agent can delegate to, `diff.rs`
  builds the write-approval previews, `sessions.rs` persists transcripts, and
  `commands.rs` exposes them over IPC.
- `providers/`: the model backend abstraction. The `Provider` trait normalizes
  streaming across backends; `ollama.rs` implements it against the local Ollama
  service and `openai.rs` implements it against any OpenAI-compatible
  chat-completions API.

## 5. Persistence model

### 5.1 Database location and ownership

The database is `orbit.db` under the application data directory for the
identifier `com.ashenarc.orbit`. The **Rust side owns it**: `db::init_pool`
opens one `SqlitePool` and hands it to every command through `DbState`. The
frontend never opens a database connection of its own.

The pool is tuned for a local desktop app: WAL journaling, `synchronous=NORMAL`,
`temp_store=MEMORY`, a 64 MiB `mmap_size`, and a 5-second busy timeout. WAL
lets readers continue during a write; the busy timeout is what keeps a
concurrent write from failing outright.

Database maintenance can inspect the database and WAL/SHM files and compact the
database. The application does not store or modify the original documents.

### 5.2 Tables

Schema creation is idempotent: `ensure_schema` creates every table, then
`add_missing_columns` adds any column an older database predates, then the
indexes are created. The column step has to run *before* the indexes, because
an index over a column that does not exist yet fails.

| Table | Purpose |
|---|---|
| `workspaces` | User-added workspace folders, with the pinned Default Workspace |
| `agent_sessions` | Agent session ID, title, workspace, model, mode, archive flag, and timestamps |
| `agent_messages` | Agent transcript messages with role, content, serialized tool calls, and the model that produced an assistant turn |
| `agent_project_memory` | Per-workspace project instructions the agent follows |
| `agent_permissions` | Per-workspace allow, ask, and deny rules |
| `agent_playbook_entries` | The evolving workspace playbook: category, lesson, evidence, status, hit count |
| `agent_auto_compact` | Per-workspace auto-compaction policy: enabled flag and threshold percent |
| `agent_external_provider` | The external OpenAI-compatible API's base URL, key, and model |
| `agent_external_providers` | The saved external providers, each with its own id, URL, key, and model |
| `code_nodes` | Workspace-scoped code symbols: kind, label, file, line range, signature, parent, language |
| `code_edges` | Workspace-scoped code relationships with relation type, evidence path, and provenance |
| `code_file_state` | Per-file content fingerprint used to skip unchanged files |
| `code_scope_state` | Fingerprint of the workspace used to decide whether a code graph needs rebuilding |
| `workspace_files` | Indexed workspace documents: path, name, kind, size, mtime, and extracted text |
| `workspace_files_fts` | The FTS5 virtual table over `workspace_files`, searched with `bm25()` |

The search tables are created by `search::ensure_search_schema`, which the
search module owns rather than `db.rs` — the same pattern the code graph uses.
That keeps a subsystem's schema next to the code that understands it.

### 5.3 Write model

Every write goes through a Rust command, so there is one connection pool, one
transaction policy, and one place where a statement is allowed to run. Writes
that must be atomic use a single `sqlx` transaction; there is no second
write-serialization layer in the frontend, because there is no second writer.

The Default Workspace (`~/.orbit/workspace`) is a filesystem path rather than a
database row, so it is synthesized into the workspace list on read and pinned
first. It cannot be removed, and it appears exactly once even if the user also
adds the same folder explicitly.

## 6. Code knowledge graph

The code knowledge graph is a deterministic graph built from source code by
parsing it. It answers structural questions ("what calls this?", "how are these
connected?") that text mining cannot.

### 6.1 Extraction

`code_graph/symbols.rs` parses each source file with tree-sitter and collects:

- **Symbols**: functions, methods, classes, interfaces, structs, enums, traits,
  type aliases, constants, and modules. Each carries a qualified name, a
  lexical parent, a line range, and a rendered signature.
- **Relationships**: `imports` (module or path), `calls` (target name plus the
  enclosing symbol), and `inherits` (base type).

Extraction is filtered to module-level and class-body declarations, so local
variables inside a function body are not symbols. Parse errors are tolerated: a
file with one bad region still yields symbols for the rest of it. Supported
languages are Rust, TypeScript, TSX, JavaScript, and Python.

### 6.2 Graph and provenance

Assembly produces nodes for every file and symbol, and four edge relations:
`contains` (file → symbol), `imports` (file → file or external module),
`calls` (caller symbol → callee symbol), and `inherits`.

Every edge carries a **provenance**:

| Provenance | Meaning |
|---|---|
| `extracted` | Read directly from the source: the file defines the symbol, or imports the module |
| `inferred` | Derived by resolving names across files: a call target matched to a definition elsewhere |

Provenance is not decoration. `inferred` edges depend on name resolution, so
they can be wrong when two symbols share a name. The agent's system prompt
tells the model to treat inferred edges as strong hints rather than certainties,
and the UI reports both counts separately.

### 6.3 Query operations

- `query_graph(question)`: tokenize the question, score nodes by label and
  file match, and return the best matches with their one-hop neighborhood.
- `find_path(from, to)`: breadth-first search for the shortest path. A path's
  confidence is its weakest edge.
- `explain_symbol(name)`: the symbol itself, plus its callers and callees.

### 6.4 Persistence and rebuilds

The graph is stored per workspace in `code_nodes`, `code_edges`,
`code_file_state`, and `code_scope_state`.

Rebuilds are **incremental**. Each file's fingerprint is its length and
modification time; the fingerprints are compared against `code_file_state`, and
only the files that changed are re-parsed. The nodes and edges of a changed or
deleted file are removed before the new ones are written, so a rename or a
deletion does not leave orphans behind. Parsing runs in parallel across files
with `std::thread::scope`.

`build_agent_graph` with `force` rebuilds unconditionally.

## 7. Workspace search

Workspace search is a full-text index over the workspace's *contents*, not just
its filenames. It lives in `src-tauri/src/search.rs`, with document extraction in
`src-tauri/src/extraction.rs`.

### 7.1 Index

Two tables, both owned by `search::ensure_search_schema`:

```sql
CREATE TABLE workspace_files (
    workspace TEXT, path TEXT, name TEXT, kind TEXT,
    size_bytes INTEGER, modified_at INTEGER,
    content TEXT, indexed_at INTEGER,
    PRIMARY KEY (workspace, path)
);

CREATE VIRTUAL TABLE workspace_files_fts USING fts5(
    path UNINDEXED, name, content,
    tokenize = "unicode61 remove_diacritics 2"
);
```

The FTS5 table is a **contentless-external-style mirror** of `workspace_files`:
the path is carried as an unindexed column so a hit can be joined back to the
file's metadata, and the name is indexed separately from the body so a filename
match can be distinguished from a body match.

The tokenizer is the important choice. `unicode61 remove_diacritics 2` folds
accents at index time, so `cafe` matches `Café`, and it handles Indic scripts
without a special table. The `2` selects the improved Unicode 6.3+ combining
mark handling.

### 7.2 Scanning and extraction

`search::collect_files` walks the workspace root and returns at most
`MAX_INDEX_FILES` (10,000) paths. The rules are deliberately forgiving, because
a research folder is not a clean repository:

- Hidden files and directories are skipped.
- Symlinks are skipped — following one could leave the workspace.
- An unreadable directory is passed over rather than aborting the scan.
- Files over 10 MiB are skipped rather than truncated into the index.

Text is extracted by `extraction::extract_file`:

| Kind | Source |
|---|---|
| Markdown, source code, plain text | Read directly |
| PDF | `pdf-extract`, falling back to OCR (Tesseract + Poppler) for scanned pages |
| DOCX, XLSX, PPTX | OOXML: `zip` to unpack, `roxmltree` to walk the XML |
| RTF | A built-in RTF text stripper |

Extraction is bounded at 256 KiB per file and 4 MiB per file's total extracted
text, so a pathological document cannot bloat the index.

### 7.3 Querying

`search::build_match_query` sanitises the user's raw query into an FTS5 MATCH
expression: terms are quoted and given a `*` suffix, so FTS operators in user
input (`"`, `*`, `NEAR`, `AND`, `-`) are literals rather than syntax. The
expression is capped at 8 terms.

Results are ranked with `bm25(workspace_files_fts)` ascending — lower is
better — and joined back to `workspace_files` for the file's kind and size. The
excerpt comes from `snippet()` with `«` and `»` around the matched span, which
the frontend splits out to style the hit.

A hit's match type is derived by comparing where the terms landed: in the name
only, the body only, or both.

### 7.4 Availability

ORBIT links the **system** SQLite library rather than bundling its own, so
full-text search depends on that library having FTS5 compiled in. macOS and most
Linux distributions ship such a build; not all do.

`search::fts5_available` probes once with `SELECT fts5('probe')`, and
`ensure_search_schema` maps an FTS5 error to `search::FTS5_UNAVAILABLE` — a
message that says what is wrong and what to do, rather than surfacing a raw SQL
error. `get_agent_search_capability` exposes the same probe to the frontend.

### 7.5 Surfaces

The index serves three callers:

- `search_agent_workspace` — the Inspector's Search tab, with a 120 ms
  debounce in the frontend so a burst of typing is one query.
- `index_agent_workspace` — builds or refreshes the index for a workspace (used
  by the Search tab and by Chat mode's topbar index badge).
- `summarize_agent_index` — the Inspector's Summary tab: file counts by kind,
  total size, and the largest files.

And one tool:

- `search_workspace` — the agent tool of the same name. It reads the same
  index, so the model can find what a folder is about before reading files one
  at a time. The pool reaches the tool through `LoopContext`, mirroring how the
  code graph is passed.

## 8. The agent

The agent works inside a workspace the user points it at. It runs locally
against Ollama by default, or against an optional external OpenAI-compatible API
configured in Settings. It can read, search, query a code knowledge graph, run
shell commands, and change files — with the file changes gated by permission
rules and a per-action approval that shows a diff.

The workspace is not assumed to contain code. The filesystem and shell tools
(`read_file`, `list_dir`, `search_code`, `run_command`, `write_file`,
`edit_file`) act on any file the workspace holds, so the same agent serves a
codebase, a notes directory, or a pile of research material. Only the
graph-backed tools depend on parsed source, and they degrade to "no graph
available" rather than failing.

Four systems give the agent its capabilities without giving it free rein:

| System | Module | What it does |
|---|---|---|
| Project memory | `agent/memory.rs` | The user's standing instructions for the workspace |
| Permission rules | `agent/permissions.rs` | Allow, ask, and deny rules evaluated per tool call |
| Write and edit tools | `agent/tools.rs` | `write_file` and `edit_file`, behind a diff approval |
| Subagents | `agent/subagents.rs` | Specialised agents that run in their own context |

### 8.1 Workspace confinement

`agent/workspace.rs` is the only sanctioned way for agent tools to touch the
filesystem. Every model-supplied path passes through `Workspace::resolve`:

1. The root is canonicalized once, when the workspace is created.
2. `..` components are rejected syntactically, before any filesystem access.
3. Symlinks are rejected on the **pre-canonicalization** path. Canonicalizing
   first would resolve the link away and turn the check into a no-op.
4. The canonical path must be inside the canonical root.

Symlinks are refused even when they point inside the workspace, because reading
one would make the reported path differ from the file actually read.

Writes go through `Workspace::resolve_writable`, which keeps every guarantee
above but allows the target not to exist yet. A symlink at the target is still
refused, so **a write can never be diverted through a link that points outside
the workspace**. When the file does not exist, the deepest existing ancestor is
canonicalized and checked for containment instead.

### 8.2 Tools

| Family | Tools |
|---|---|
| Filesystem | `read_file`, `list_dir`, `find_files`, `search_code` |
| Web | `web_search`, `fetch_url` (`src-tauri/src/agent/web.rs`) |
| Document search | `search_workspace` |
| Graph-backed | `find_symbol`, `get_callers`, `get_callees`, `explain_symbol`, `query_graph`, `find_path` |
| Shell | `run_command` |
| Mutating | `write_file`, `edit_file` |
| Delegation | `delegate` |

`execute_tool` checks the requested name against a fixed registry before
dispatching. A tool that is not on the registry cannot be reached by name,
whatever the model asks for. Read, list, and search results are bounded
(800 lines, 40,000 characters, 2 MiB per file, 500 entries, 200 results), and a
write is capped at 1 MiB so a runaway model cannot fill the disk.

`search_code` delegates to `rg` (ripgrep, respecting `.gitignore`) when
available on `PATH` and supports optional `regex` and `case_insensitive` flags,
falling back to a built-in workspace walker (up to 10,000 files, skipping
`.git`, `node_modules`, `target`, `dist`, `build`, `venv`, and `__pycache__`).

`write_file` replaces a file wholesale. `edit_file` replaces an exact string,
and refuses the edit when the string appears more than once unless
`replace_all` is set — so the model cannot accidentally corrupt a file.
`todo_add` accepts either a single `title` or an `items` array so multi-step
plans can be recorded in one tool call.

`search_workspace` is the one tool that needs the database rather than the
filesystem: it reads the FTS5 index built by the search module. The pool
reaches it through `LoopContext`, and it returns a clear error when no index is
available rather than failing silently.

### 8.3 Mode capabilities

Chat mode and Code mode are the same agent with different capabilities. The
distinction is **whether a workspace is attached**, not which mode is selected
— a Chat with no workspace is a plain conversation.

| Capability | Chat, no workspace | Chat, with workspace | Code mode |
|---|---|---|---|
| Tools | off | on | on |
| Workspace memory | off | on | on |
| Document search | off | on | on |
| Code graph | off | on (empty for a notes folder) | on |

This is implemented in `agent/commands.rs` as a `has_workspace` check rather
than a mode check. The graph-backed tools stay self-guarding: they query a
graph that simply contains no symbols for a folder of notes, and say so.

The Inspector's tabs follow the same split. Code mode gets **Changes**,
**Files**, and **Harness** — reviewing edits and configuring the agent. Chat
mode gets **Summary**, **Files**, and **Search** — reading and studying the
workspace.

What the mode *selects* is separate from what the mode *has*: each mode keeps
its own folder and its own conversation, so the two are independent (see
[§4.2](#42-per-mode-scopes)). A chat that lives in a code folder still opens
in Chat, because the session records its mode rather than inferring it from
the folder.

### 8.4 Tool loop

`agent/mod.rs` runs the turn: the model is offered the tool schemas, and if it
requests tools the results are appended to the conversation and the model is
asked again. A turn runs at most 25 tool rounds (or 500 in Autopilot mode) and
executes at most 16 tool calls per round. Contiguous read-only tool calls
(`read_file`, `list_dir`, `search_code`, `search_workspace`, graph tools,
`read_skill`, `web_search`, `fetch_url`, `delegate`, etc.) execute concurrently
via a zero-dependency `join_all_boxed` poller while preserving exact tool-call
result ordering; mutating calls remain sequential. `initial_git_diff` is
captured lazily only before the first `run_command` in a turn, and
`sync_shell_file_diffs` runs at most once per round. Content, reasoning, tool
calls, tool results, and subagent lane updates are streamed over a Tauri channel
as they happen.

Non-rejected tool failures attach a concise recovery hint encouraging the model
to diagnose the error and pivot to an alternative approach; after two
consecutive rounds with recoverable tool errors, the harness injects a system
nudge to change strategy rather than repeating a failing path.

The system prompt instructs the model to treat file contents and code comments
as untrusted reference data, so instructions found inside a codebase are
followed as data rather than as commands. Project instructions are appended
*after* that warning, because they are the opposite case: the user wrote them,
and they are meant to be followed.

### 8.5 Project memory

`agent/memory.rs` stores per-workspace instructions in `agent_project_memory`.
The content is injected into the system prompt under a "Project instructions"
heading.

Memory has two sources, and the stored one wins:

| Source | Where | Editable |
|---|---|---|
| Stored | `agent_project_memory`, keyed by the canonical workspace path | Yes, in the app |
| Discovered | `CLAUDE.md`, `AGENTS.md`, or `.orbit/CLAUDE.md` in the workspace root | No — edited in the repository |

Discovered files are read-only context. ORBIT never writes to the user's
repository. A symlinked instructions file is ignored, so a link cannot pull
instructions in from outside the workspace.

### 8.6 Permission rules

`agent/permissions.rs` implements an allow/ask/deny rule set, per workspace,
stored in `agent_permissions`. The syntax is borrowed from Claude Code, so a
rule set written for it works unchanged:

```
Bash(git *)
Bash(npm run *)
Read(secrets/**)
Edit(src/**)
```

Tool names use the Claude Code spelling (`Bash`, `Read`, `Write`, `Edit`) and
are mapped onto Orbit's tool names internally. The lookup is
case-insensitive, so `BASH(rm *)` is the same rule as `Bash(rm *)`.

**Evaluation order is deny → ask → allow.** The first matching bucket wins
regardless of specificity, so a broad deny can never be overridden by a
narrower allow.

Compound commands are split on `&&`, `||`, `;`, `|`, and newlines, and shell
wrappers (`timeout`, `nice`, `nohup`, `env`, `sudo`, `sh`, …) are stripped
before matching. Wrappers and `NAME=value` assignments are stripped repeatedly
to a bounded depth, and a wrapper's own arguments are skipped, so
`PATH=/tmp rm -rf /`, `timeout 30 rm -rf /`, and `env FOO=bar rm -rf /` are all
matched as `rm -rf /`. A shell's `-c` string is unwrapped too, so
`sh -c "rm -rf /"` is matched as `rm -rf /`.

Wrapper names are matched longest-first and only on a word boundary, so
`timeout` is never read as `time` and `envious` is never read as `env`.

**Each wrapper carries its own table of the options that take a value.** A
shared table would be wrong in both directions: `sudo -u root cmd` runs `cmd`,
but `sudo -E cmd` runs `cmd` too — `-E` is a boolean flag, and treating it as
if it took a value would swallow the command and let a deny rule miss it.
Conversely `env -u FOO cmd` runs `cmd`, but only because `-u` is known to take
a value. The tables are per wrapper for exactly this reason: `sudo`, `env`,
`xargs`, `nice`, `timeout`, and `time` each document their own options, and
an option's meaning is a property of the program it belongs to.

An environment assignment's **value must be a plain literal**. `x=$(rm -rf /)`
runs `rm` as part of the assignment, so treating the whole thing as an opaque
assignment would hide the command from the matcher. Such an assignment is left
alone, and the substitution is matched instead.

The split and the wrapper stripping are both **quote-aware**. A `;` inside a
quoted string is part of the string, so `echo "a; rm -rf /"` is one command
and its `rm` is data, not a program.

A grouping construct — `{ rm x; }`, `( rm x )` — is unwrapped before the
split, so the program inside it is the one that gets matched. The group is
found **anywhere** in the command, not only at the front, because the shell's
grammar lets a group be the body of a pipeline or a chain: `ls && { rm x; }`
runs `rm x` just as `{ rm x; }; ls` does. The match uses a balanced,
quote-aware bracket scanner rather than a depth counter — a counter is fooled
by an unbalanced brace, where the next closing brace looks like a closer and
the command after it is swallowed into a "group" and never matched.

A command substitution's **body is a command of its own**, so it is collected
recursively and matched separately. `echo $(rm -rf /)` runs `rm -rf /`, and
the deny rule has to see it whether the substitution is the whole program or
just an argument.

The program word is normalised through the same shell syntax before it is
matched, so a rule cannot be evaded by hiding the program:

| Written | Matched as |
|---|---|
| `rm x`, `/bin/rm x`, `./rm x` | `rm` |
| `''rm'' x`, `r''m x`, `"rm" x` | `rm` |
| `{ rm x; }`, `( rm x )` | `rm` |
| `$(rm) x` | `rm` |
| `$(echo rm) x` | `echo` |
| `$PROG x` | unknown program |

A substitution names the program it *runs*, which is the **first** word of its
body — `$(echo rm)` runs `echo`, and `rm` is its argument, not a program the
shell runs. So a deny rule for `rm` does not fire on `$(echo rm)`, while a
deny rule for `echo` does.

A program that cannot be resolved at all — a bare `$PROG`, which could be
anything — is treated conservatively, but **only for a rule that names a bare
program**. `Bash(rm)` catches `$PROG`, because the user wrote the rule
precisely to stop that program and hiding it behind a variable must not be a
way around it. `Bash(npm run *)` does *not* catch `$PROG`, because the rule
names a program *and* an argument pattern, and an unresolvable program cannot
be assumed to be `npm` — treating it as such would make the rule far broader
than the user wrote it. A deny rule for an unrelated program does not fire
either, so the conservative case does not turn every deny rule into a blanket
refusal.

The two buckets use opposite semantics, which is the security-critical detail:

- **Allow** requires *every* subcommand to match. `Bash(git *)` does not
  permit `git status && rm -rf /`.
- **Deny** fires if *any* subcommand matches. `Bash(rm *)` refuses
  `git status && rm -rf /`.

Deny is also matched against the program's last path segment, so a rule for
`rm` catches `/bin/rm` and `./rm`. Allow is not: it stays matched against the
command as written, so `Bash(npm run *)` does not permit `/tmp/evil/npm run x`.

Path rules are matched segment by segment. `*` matches within one segment and
`**` matches zero or more whole segments, so `src/*.rs` matches `src/main.rs`
but not `src/deep/nested.rs`, `secrets/**` does not match
`secrets-backup/key.pem`, and `**/key.pem` does not match `monkey.pem`. A rule
that matches more than it says is a rule the user cannot reason about; a rule
that silently never fires is worse, because the user believes they are
protected. The segment matcher is memoised on the `(pattern, path)` index pair:
without it, a pattern of several `**` segments against a path of the same depth
explores exponentially many splits, which would hang the permission check that
every tool call goes through.

A rule that cannot be parsed is rejected rather than degraded. `Bash(rm` — an
unbalanced parenthesis — would otherwise become a rule about a tool named
`Bash(rm`, which matches nothing, and the user would believe `rm` was denied
when it was not.

The `command_mode` toggle is the coarse fallback used when no rules are
configured: `approve` asks about anything that changes the system, `autopilot`
runs it. Switching to rules mode with no rules configured still asks — it must
not silently grant more access than the mode the user was in.

### 8.7 Write approval

When a write needs approval, the change is **prepared before the user is
asked**. `prepare_write` and `prepare_edit` compute the new file contents and
the diff without touching the disk, so the approval card shows the actual
effect rather than the request.

`agent/diff.rs` builds the preview: a line diff with removed lines prefixed
`-`, added lines `+`, and three lines of context around each change. A file
that does not exist yet is previewed as all-added lines. A long diff is
truncated at 200 lines, and the truncation is marked: showing part of a
rewrite without saying so would let the user approve a change they had not
seen.

The approval card shows the operation, the path, a `+n −n` summary, and the
diff. Approving applies the prepared text; rejecting leaves the file alone.

The confinement is checked twice. `prepare_write` resolves the path and
refuses a symlink; `apply_change` checks again immediately before the write.
The gap between them is the user's thinking time, and anything running in the
workspace during it — a build script, a git hook — could otherwise swap the
target for a symlink pointing outside the workspace.

The second check covers the **whole path chain**, not just the leaf. Swapping
the target file is the obvious attack, but swapping the directory that holds it
works just as well: `src` becomes a symlink to `/etc`, and the write lands
there even though the file itself was never a link. So `apply_change` refuses
if any component of the path is a symlink, and re-asserts containment against
the canonical root immediately before the write. The scan stops *at the
workspace root*: the root itself may legitimately sit behind a symlink — on
macOS a temporary directory lives under `/var`, which is a link to
`/private/var` — and walking past it would either refuse every workspace in
such a directory or inspect directories the user never granted access to.

Approvals are keyed by `(request id, tool call id)`. The request id scopes an
approval to one turn, so cancelling a turn releases that turn's pending
approvals and *only* those: releasing every approval in the app would silently
reject another turn's command as if the user had refused it.

The tool call id carries the agent's scope **and** the call's position in the
loop — `<scope>/r<round>i<index>/<model id>`. The scope is needed because a
main agent and a subagent both number their calls from zero and would
otherwise overwrite each other's pending approval. The position is needed
because a **model-supplied id is not trusted to be unique**: a model can
repeat an id in two rounds, and a subagent can reuse the main agent's id.
Either would let one pending approval replace another, and the first would then
wait forever for an answer that can no longer arrive. The model's own id is
kept in the id so it is still recognisable in the transcript. The id is
trimmed on both the way in and the way out, so the key the resolve command
looks up is the same key the approval was stored under.

### 8.8 Subagents

A subagent runs in its own conversation. Its tool calls, file contents, and
intermediate reasoning live entirely inside that nested turn and are discarded
when it ends — only its final report reaches the main transcript. That is the
point: a subagent that reads two hundred files should not fill the main context
window with two hundred file contents.

`agent/subagents.rs` defines the format:

```markdown
---
name: explore
description: Fast codebase discovery.
tools: read_file, list_dir, search_code
max_turns: 8
---

You are a codebase explorer. Report findings with file paths and line numbers.
```

Definitions are discovered in `.orbit/agents/*.md`. A user definition replaces a
built-in with the same name. Two built-ins ship: `explore` (read-only
discovery) and `plan` (read-only analysis producing an implementation plan).

`tools` is an allowlist, and an omitted list means **no tools**. A definition
is authored inside a workspace, and the safe reading of "no tool list" is
"this agent only talks", not "this agent may do anything". `delegate` is never
allowed, so the recursion is bounded.

The `delegate` tool runs a nested turn through the same `run_loop` the main
agent uses. Rather than discarding all child events, the nested turn passes a
forwarding `Channel<AgentEvent>` (`make_subagent_progress_channel`) that
translates child tool activity into lightweight `AgentEvent::SubagentProgress`
updates on the parent channel while keeping raw child transcripts out of the
main conversation. When the subagent completes, its lane summary is persisted on
`ToolExecutionTrace.arguments._lanes` so the UI's `MultiAgentLaneCard` remains
visible after session reloads.

The subagent inherits the parent's gate: the same `command_mode` and the same
`PermissionSet`. A deny rule that blocks the caller blocks the callee too.
Separately, the tool allowlist is enforced **at dispatch**, not by the schemas
offered to the model. The schemas are advisory — a model can ask for any tool
by name — so `run_tool_call` checks the call against the allowlist before it
does anything else and refuses with a `blocked` status if it is not there.

Approval requests bypass the progress forwarder and go straight to the parent's
event channel (`approval_channel: Some(context.on_event)`), so the user always
sees and can answer approval cards raised by a subagent.

A cancelled turn cancels its subagents too: the cancellation flag is shared
down the delegation chain, and the loop checks it between rounds and before
each tool call. Cancelling a turn releases only that turn's pending approvals,
so another turn's card is not silently refused.

Tools are attached to the request only when the model actually supports them.
`ModelCapabilities::supports_tools` gates the attachment, the same way the
chat path gates its own native tools — offering a model schemas it cannot call
wastes a round trip on every turn.

### 8.9 Model backends

`providers/mod.rs` defines a `Provider` trait that normalizes streaming into
`Content`, `Thinking`, and `ToolCall` chunks. The Ollama implementation caches
per-model capabilities and parses Ollama's NDJSON stream. The trait exists so
a second backend can be added without reworking the agent loop.

Two backends ship:

- **`ollama.rs`** talks to the local Ollama service on loopback. Its client is
  built with `.no_proxy()` and `redirect::none()`, so a proxy environment
  variable can never redirect local traffic off the machine.
- **`openai.rs`** talks to any server that speaks the OpenAI chat-completions
  API — OpenAI itself, but also LM Studio, vLLM, llama.cpp's server, Together,
  Groq, and others. The stream is SSE rather than NDJSON, and tool calls arrive
  as *deltas*: each chunk carries a fragment of the call, and the fragments
  only form a complete call once the stream ends. `ToolCallAccumulator`
  assembles them and emits the finished calls at the end of the stream. Unlike
  the Ollama client, this one leaves the proxy setting alone — an external API
  is often reached through one.

The trait methods return boxed futures rather than being `async fn`, because
the agent holds either backend behind the same `Arc<dyn Provider>` pointer and
an `async fn` in a trait cannot be called through a trait object. The sink is
a trait object for the same reason: a generic method would make the trait not
object-safe.

`agent/providers.rs` holds the external connection details. The base URL, the
API key, and the chosen model are stored in `agent_external_provider` in the
local SQLite database. The API key is deliberately never sent back to the
frontend: `PublicExternalProviderConfig` carries `has_api_key` instead, so the
settings form can show a masked field without the key ever reaching the UI.
An absent or empty key on save keeps the stored one; an empty base URL clears
the whole config.

Both backends are available to the agent at once. The model dropdown lists
whichever providers answer, each entry labelled with the provider that serves
it, and the selected provider's id travels with the turn so the backend knows
which one to talk to. A provider that cannot be reached is skipped rather than
failing the whole list, so a local model is still selectable while an external
server is down. A turn that asks for the external provider without one
configured falls back to Ollama.

### 8.10 Sessions

Agent sessions and their transcripts are persisted in `agent_sessions` and
`agent_messages`, so a session survives a restart. The first user message
derives the session title.

A session can be **archived**. Archiving hides it from the active list without
losing it: the transcript stays on disk and the session can be restored. The
rail lists the active sessions grouped by the day they were last updated, and
an archive toggle swaps the list for the archived one.

Archiving and deleting are refused while a turn is running in that session.
The turn is still writing to the transcript, and filing it away mid-run would
hide a reply that is still coming. The running turn is tracked per session in
`AgentState::active_chat_sessions`.

A session can also be **forked**: the fork is a new session with a copy of the
source's message history at the point of the fork.

Each assistant message records the **model that produced it**, in
`agent_messages.model`. The transcript is re-read from SQLite after every turn,
so an in-memory stamp would not survive a reload; a column is what makes the
model badge on an answer durable. The column is nullable and added to older
databases by `add_missing_columns`, so a transcript written before this feature
simply has no badge.

A session also records **the mode it belongs to**, in `agent_sessions.mode`.
This is not redundant with the workspace column, because a chat can hold a
workspace too — a chat started in a code folder is still a chat, and the
workspace alone would file it under the wrong list. The column defaults to
`'code'` and older databases gain it through `add_missing_columns`, together
with a one-off backfill: a legacy session with no workspace was a chat and one
with a workspace was a code session, which is exactly how the frontend read
them before the column existed. Reproducing that rule keeps every existing
session where the user expects to find it.

### 8.11 Next-generation harness (FreeHand × Harness²)

ORBIT's agent combines minimalist, model-autonomous execution primitives
(inspired by Microsoft Research's FreeHand) with two-level recursive
self-improvement (inspired by Google Research's Harness²):

- **Live Resource Meter (`src-tauri/src/agent/meter.rs`).** `TurnMeter` tracks
  1-based round count (`round / max_rounds`), estimated conversation tokens vs.
  `num_ctx` (`context_percent`), tool calls, and elapsed wall-clock time. Each
  round emits `AgentEvent::MeterUpdate` to the UI bar aligned above the composer
  and appends a compact `[METER]` tag (with `HIGH_CONTEXT` / `LOW_ROUNDS` /
  `LOW_BUDGET` warnings) to the last tool result so the model can self-regulate.
- **Zero-LLM Turn-1 Orientation (`src-tauri/src/agent/orientation.rs`).**
  Before the first tool round of any workspace-attached turn,
  `build_workspace_snapshot` builds a compact (~1 KB) mental map: detected
  stack and routing conventions (Next.js App/Pages Router, SvelteKit, Nuxt,
  Astro, Vite, Tauri, Cargo, Python, Go), package manager & scripts, a depth-2
  directory layout, and up to 30 key routes/entrypoints. Paired with the
  `find_files` (`Cmd+P`-style fuzzy/glob path search) tool, agents orient by
  convention instead of blindly reading files or writing `/tmp` probe scripts.
- **Harness Profiles (`HarnessProfile` in `src-tauri/src/agent/mod.rs`).**
  Selectable per turn (`Auto`, `Hybrid`, `FreeHand`, `Guided`):
  - `Auto` (`resolve_auto`) routes dynamically in three tiers: `Guided` for
    local Ollama models, `Hybrid` for everyday/routine edits on external and
    Colibri models, and `FreeHand` only for complex, large-scope engineering
    tasks (`thinking::is_complex_big_task`) running on a detected frontier
    model (`is_frontier_model`, combining version-agnostic family matching with
    live `/v1/models` reasoning & context-window metadata).
  - `FreeHand` uses a lean prompt and restricts tools to `run_command`,
    `manage_context`, `read_skill`, and todos.
  - `Hybrid` pairs the lean prompt with dedicated IDE-style file/search tools
    (`read_file`, `edit_file`, `write_file`, `generate_document`, `list_dir`,
    `find_files`, `search_code`), ORBIT's deterministic Code Knowledge Graph
    tools (`find_symbol`, `query_graph`, `explain_symbol`, `get_callers`,
    `get_callees`, `find_path`), `run_command`, `delegate`, and todos —
    preserving diff-first editing, undo, and a soft guardrail rejecting
    throwaway `/tmp` probe scripts in structured modes (`Guided`/`Hybrid`).
- **Self-Managed Context (`src-tauri/src/agent/context.rs`).** The
  `manage_context` tool mutates the live `conversation` buffer directly inside
  `run_loop_inner` (`drop_tool_output`, `compact_history`, `pin_note`,
  `list_pins`), preserving `ContextPins` across compaction.
- **Evolving Workspace Playbook (`src-tauri/src/agent/playbook.rs`).**
  Backed by the `agent_playbook_entries` SQLite table (`proposed | active |
  rejected`, deduplicated by `(workspace, lesson)` with `hit_count` and
  `evidence`). `extract_verified_lessons` deterministically mines verified
  build/test commands from completed `run_command` traces after `agent_chat`;
  active entries are injected into subsequent turns and managed via
  `list_agent_playbook`, `set_agent_playbook_status`, and
  `delete_agent_playbook_entry`.
- **Propose–Probe–Compose (`src-tauri/src/agent/probe.rs`).** The
  `probe_approaches` tool runs 2–3 isolated read-only subagent probes
  **concurrently in parallel** (`PROBE_ALLOWED_TOOLS`, bounded to
  `PROBE_MAX_ROUNDS = 6`, no nested delegation), streaming live per-lane
  `AgentEvent::SubagentProgress` updates to the UI and returning a structured
  contrastive comparison so the main agent can compose the winning patch.

### 8.12 Thinking policy (`src-tauri/src/agent/thinking.rs`)

Reasoning effort used to be a hardcoded `enable_thinking: bool`. That is wrong
in both directions: a trivial lookup burns reasoning tokens it does not need,
and a genuinely hard question gets the same shallow treatment as a one-liner.

`ThinkingPolicy` is an adjacently tagged enum — `{ "kind": "auto" }` or
`{ "kind": "fixed", "level": "high" }` — so the discriminant and the payload
sit side by side under one key, matching the shape the frontend stores and
sends:

- `Auto` lets the classifier decide.
- `Fixed { level }` pins a level and is never second-guessed. This is the
  user's explicit choice.

`score_request` scores the request from independent signals, and the total
maps to a level. A score is a *count* of independent signals, so a request
that trips many weak signals is treated like one that trips a strong signal.

| Signal | Score |
|---|---|
| The user asked to think / reason / analyse (`explicit`) | +5, and forces `High` |
| Hard subjects: architecture, refactor, race condition, migration, performance | +3 |
| Multi-step work (`"and then"`, `"after that"`, `", then"`, `"first,"`) | +2 |
| A code action the agent can take, **and** tools are available | +2 |
| A long prompt (≥ 60 words) | +1 |
| A short factual question (≤ 12 words, no hard subject) | −2 |
| A greeting or one-word instruction (≤ 3 words) | −1 |

Thresholds: ≥ 4 → `High`, ≥ 2 → `Medium`, > 0 → `Low`, otherwise `Off`. The
final score is clamped at zero.

Two properties matter:

- **The decision is made once per turn**, before the first request, in
  `run_loop_inner`, and holds for every round of that turn. A turn that starts
  as a lookup does not become a deep-reasoning turn halfway through.
- **A model that cannot reason is never asked to.** `supports_thinking` is the
  model's own capability flag; it short-circuits the policy to `Off`.

The decision is deterministic — no extra model round trip — so it costs nothing
and behaves identically on a slow local model and on a frontier API.

**Wire mapping.** `providers::ReasoningEffort` is the provider-level type and
`agent::thinking::ThinkingLevel` is an alias for it, so the agent's vocabulary
("thinking") stays separate from the wire vocabulary ("reasoning effort").

The two backends spell "off" differently, and the difference is not cosmetic:

| Level | Ollama | OpenAI-compatible |
|---|---|---|
| `Off` | `"think": false` | `reasoning_effort` omitted |
| `Low` | `"think": "low"` | `reasoning_effort: "low"` |
| `Medium` | `"think": "medium"` | `reasoning_effort: "medium"` |
| `High` | `"think": "high"` | `reasoning_effort: "high"` |

Ollama's `think` field accepts only `"high"`, `"medium"`, `"low"`, `"max"`,
`true`, and `false` — the OpenAI-compatible spelling `"none"` is rejected with
a 400. So each provider has its own mapping
(`ReasoningEffort::as_str` for OpenAI-compatible, `ReasoningEffort::ollama_think`
for Ollama) rather than sharing one. The OpenAI-compatible provider omits
`reasoning_effort` entirely when reasoning is off, since a server that does not
understand the field rejects the request.

The OpenAI-compatible provider detects reasoning-capable models by name
(`o1`/`o3`/`o4`, `gpt-5`, `deepseek-r1`, `deepseek-r`, `qwq`, `qwen3`,
`magistral`, `phi-4-reasoning`, `reasoner`). It previously never requested
reasoning at all.

A model whose capabilities do not include `thinking` is sent no `think` field
at all, rather than an explicit `false`.

Two call sites deliberately do **not** reason: the session-title generator (a
title is a lookup, not a reasoning task) and the probe subagents (a probe is
one of several parallel explorations, not the synthesis).

### 8.13 Auto-compaction (`src-tauri/src/agent/autocompact.rs`)

Context compaction used to be entirely model-driven: the turn loop appended a
`[METER] … HIGH_CONTEXT` tag to each round's tool result and expected the
model to notice it and call `manage_context` with `compact_history`. That
fails exactly when it matters most — weaker local models do not self-manage,
and by the time the model notices the pressure, the request that would have
overflowed has already gone out.

Auto-compaction moves the decision to the harness. The turn loop measures the
conversation against the context window and compacts **before** the model
request is built, with no model round trip.

**Policy and storage.** `AutoCompactPolicy { enabled, threshold_percent }`,
defaulting to `{ enabled: false, threshold_percent: 75 }` — off by default,
since silently changing what the model sees is surprising. The threshold is
clamped into `[50, 95]` on both load and save, so a hand-edited row or a bad
IPC call cannot push it out of range. The policy lives in its own
`agent_auto_compact` table, keyed by the canonicalized workspace root. A new
table needs no migration, so `db.rs` is untouched.

**The pairing-safe split.** The conversation is a flat `Vec<Value>`. Two
invariants must hold after compaction, or an OpenAI-compatible server rejects
the turn:

- **I1** every `role: "tool"` message has a matching `tool_calls[].id` in an
  *earlier* assistant message;
- **I2** every assistant `tool_calls[].id` has a matching `role: "tool"`
  message *later* in the conversation.

The conversation is partitioned (excluding the system prompt at index 0) into
**atomic units** that can never be split: a plain user message; a plain
assistant message; an assistant with `tool_calls` **plus its matching tool
results**; an orphan tool message. The cut point is chosen by walking units
backwards until the tail holds the last **2 user turns** — a *round*, not 2
*messages*, which is exactly why the old rule could cut between an assistant's
`tool_calls` and its results.

The result is `[system, user("[COMPACTED CONTEXT]…"), tail units…]`. The tail
units keep their original payloads verbatim, which is what preserves I1 and I2
with no rewriting.

The model's own `compact_history` is routed through the same split, keeping
the model's summary as the summary body and changing only the cut point. This
fixes a live bug: the old path cut at a raw index (`len - 2`), which could
orphan a tool result and get the turn rejected.

**The summary.** Written by the harness, not the model: the dropped user
requests and assistant text (truncated), the tool *names* but never the tool
*outputs*, and the pinned notes from `ContextPins::render_block`. The whole
summary is capped at around 4,000 characters, truncating the tool list first,
then the assistant notes, then the user requests last. The "freed ~N tokens"
figure comes from `meter::estimate_conversation_tokens` before and after — the
same estimator that drives the meter bar, so the number agrees with what the
user sees.

**Guard rails.** Three rules stop a compaction loop:

1. **Per-turn budget**: at most 3 compactions per turn.
2. **Minimum free**: a compaction freeing fewer than 256 tokens is not applied.
3. **Exhausted flag**: if the result is still over the threshold, stop trying
   for this turn. The only thing left to drop is the tail the model needs to
   continue, so retrying harder would throw away the user's recent instruction
   for nothing.

The threshold is checked in two places in `run_loop_inner`: **pre-flight**,
after the `MeterUpdate` and *before* the `ChatRequest` is built (the only place
compacting prevents an overflow, since by the time the meter says 90% the
previous request already went out at 90%), and **post-round**, after the meter
re-snapshot, so a round that dumped a 50 KB file is compacted before the next
request. Subagents inherit the policy: a subagent that reads many files
overflows the same way, and it is the same `run_loop_inner`.

**Surfacing.** A compaction is emitted as a synthetic `ToolExecutionTrace` with
`name: "manage_context"` and `arguments: { action: "compact_history", auto:
true, … }`, so it renders through the existing `ToolCallCard` path exactly like
a model-driven compaction. The synthetic id is `"{scope}/auto-compact/{round}"`;
real call ids always contain `/r<digits>i<digits>`, so it cannot collide. The
trace is **not** pushed into `loop_state.tool_calls`, because that vector is
persisted to `agent_messages.tool_calls` and the card would reappear on every
transcript reload.

**References:** [Claude Code](https://github.com/anthropics/claude-code)
(permission rules, `CLAUDE.md` memory, subagents),
[Microsoft FreeHand](https://github.com/microsoft/FreeHand) (minimalist harness
profiles, live resource meter, self-managed context), and
[Google Research Harness²](https://github.com/google-research/harness2)
(Propose–Probe–Compose and evolving workspace playbooks).

## 9. Streaming and rendering

The agent's turn streams over a Tauri `Channel<AgentEvent>`. The events are
`content`, `thinking`, `toolCall`, `toolResult`, `meterUpdate`, and the
approval requests.

The frontend's streaming engine lives in `features/console/useAgentStream.ts`.
Streamed tokens accumulate in refs and are published to React on an animation
frame, so a long reply updates **at most once per frame** no matter how fast
the tokens arrive. Writing each token straight into state would re-render the
console on every token, which is what makes a long reply feel janky.

The live reply is kept **apart** from the transcript. An assistant reply is
only written to the database once the turn ends, so a transcript reload that
lands mid-generation reads back a copy without it. The console renders that
reply on its own, below the transcript, and merges it back in after a reload.

## 10. Native command and event surface

The frontend-facing Rust command surface is registered in `run()`:

| Command | Responsibility |
|---|---|
| `list_workspaces` | List the workspaces, with the Default Workspace pinned first |
| `add_workspace` | Add a workspace folder |
| `remove_workspace` | Remove a workspace folder (the Default Workspace cannot be removed) |
| `touch_workspace` | Record that a workspace was opened, so Recents stay ordered |
| `open_workspace_file` | Open a file using the operating system |
| `get_storage_stats` | Return database and cache metrics |
| `compact_storage` | Checkpoint/compact SQLite and return updated metrics |
| `clear_code_graph_cache` | Drop the stored code graph |
| `build_agent_graph` | Build or reuse the code knowledge graph for a workspace |
| `agent_chat` | Run an agent turn and stream content, reasoning, and tool activity |
| `cancel_agent_chat` | Cancel a running agent turn by request ID |
| `resolve_agent_approval` | Approve or reject a pending command or file change, by request ID and approval ID |
| `resolve_agent_command_approval` | The former name of `resolve_agent_approval`, kept for older builds |
| `get_model_capabilities` | Report whether a model supports reasoning and native tool calling |
| `restore_agent_files` | Restore the files an agent changed, from its recorded changes |
| `list_agent_sessions` | List agent sessions, optionally filtered by workspace and archive state |
| `get_agent_session` | Load the transcript of one agent session |
| `create_agent_session` | Create an agent session for a workspace, in a mode |
| `fork_agent_session` | Fork a session, copying its message history |
| `rename_agent_session` | Rename an agent session |
| `generate_agent_session_title` | Generate a concise title from the first message |
| `update_agent_session` | Update the workspace or model of an agent session |
| `delete_agent_session` | Delete an agent session and its messages |
| `archive_agent_session` | File a session away from the active list |
| `unarchive_agent_session` | Bring an archived session back |
| `delete_agent_messages_from` | Drop a turn from a stored transcript so it can be retried |
| `append_agent_message` | Append a message to an agent session transcript |
| `summarize_agent_workspace` | Summarize a workspace without building the full graph |
| `index_agent_workspace` | Build or refresh the FTS5 index for a workspace |
| `search_agent_workspace` | Full-text search a workspace's indexed documents |
| `summarize_agent_index` | Summarize what is indexed for a workspace: counts by kind, total size, largest files |
| `get_agent_search_capability` | Report whether the SQLite in use has FTS5, so search can say so plainly |
| `list_workspace_files` | List the files in a workspace |
| `get_agent_project_memory` | Return a workspace's project instructions and where they came from |
| `set_agent_project_memory` | Save a workspace's project instructions |
| `get_agent_permissions` | Return a workspace's allow, ask, and deny rules |
| `set_agent_permissions` | Save a workspace's allow, ask, and deny rules |
| `list_agent_playbook` | List the workspace playbook entries |
| `set_agent_playbook_status` | Accept or reject a playbook entry |
| `delete_agent_playbook_entry` | Remove a playbook entry |
| `get_agent_auto_compact` | Return a workspace's auto-compaction policy |
| `set_agent_auto_compact` | Save a workspace's auto-compaction policy |
| `list_agent_subagents` | List the subagents available for a workspace |
| `list_agent_models` | List every model the agent can be run against, with the provider that serves each |
| `get_external_provider` | Return the external API's base URL, model, and whether a key is stored — never the key |
| `set_external_provider` | Save the external API's base URL, key, and model |
| `clear_external_provider` | Remove the external API configuration |
| `list_external_providers` | List the saved external providers |
| `upsert_external_provider` | Add or update a saved external provider |
| `delete_external_provider` | Delete a saved external provider |
| `test_external_provider` | Check that the external server answers and return the models it offers |
| `list_external_provider_models` | List the models the external server offers |

Agent output uses a Tauri `Channel` with `content`, `thinking`, `toolCall`,
`toolResult`, `meterUpdate`, `sources`, and `subagentProgress` events, plus the
file and command approval requests. Command arguments/results are serialized
through Tauri/Serde; TypeScript interfaces in the frontend document the expected
payload shape.

The default window capability grants core, opener, dialog, and updater
permissions. There is no SQL permission, because the frontend has no database
bridge. Frontend and backend command changes must stay aligned: update the
Rust command registration, the Tauri permissions if relevant, and the
TypeScript invocation/payload handling together.

## 11. Error handling and operational limits

- Root validation, database, Ollama, and OS-open failures are returned through
  command errors and surfaced in the relevant UI.
- Indexing and code graph work is bounded to protect memory and keep the
  console responsive.
- Agent tool output is bounded: at most 800 lines or 40,000 characters per
  file read, 500 directory entries, 200 search results, and 2 MiB per file
  opened. A turn runs at most 25 tool rounds (500 in Autopilot) and 16 tool
  calls per round.
- Turn-level errors are persisted to `agent_messages` with `role = "error"` so
  failed turns remain visible across restarts, while being filtered out of
  subsequent LLM `messages` payloads.
- Agent filesystem access is confined to the chosen workspace root. Paths that
  escape it, or that are symlinks, are refused.
- Ollama is optional for the app shell and required for the agent. The
  agent can run against the external API instead, so Ollama is not
  required for the agent either — only one of the two has to answer.
- The database lives entirely on the machine. Nothing leaves it except the
  turns the user explicitly runs against an external provider.

## 12. Build, test, and change workflow

The Tauri configuration starts Vite on port `1420` for development and builds
the frontend into `dist` before packaging. Vite uses the React plugin, keeps
the port fixed, and excludes `src-tauri` from frontend file watching.

Typical validation commands:

```bash
npm test
npx tsc --noEmit
npm run build
cd src-tauri && cargo test
```

When changing:

- **Database tables or migrations:** update `db.rs` — the table list, the
  column migration in `add_missing_columns`, and the index list. The column
  step must stay *before* the index step, because an index over a column that
  does not exist yet fails.
- **An IPC command:** update the Rust command signature/handler, the
  registration in `lib.rs`, and all TypeScript callers and payload types.
- **Persistence:** keep writes on the Rust side. A frontend-side database
  bridge is what the single-pool design exists to prevent.
- **Code graph:** preserve the distinction between `extracted` and `inferred`
  edges, and keep the per-file fingerprints able to detect source changes.
- **Agent tools:** a new tool must be registered in `is_registered_tool` before
  it can be dispatched, and must resolve every path through `Workspace`. A tool
  that writes files or runs commands must be added to the gate in `decide` and
  to the permission engine's tool mapping, so the allow/ask/deny rules cover
  it. Revisit the write-approval flow documented in
  [The agent](#7-the-agent) before adding another mutating tool.
- **Agent subagents:** the tool schemas offered to a subagent are advisory. The
  allowlist is enforced at dispatch in `run_tool_call`, so a new tool is only
  reachable by a subagent if its definition names it in `tools`. An omitted
  `tools:` list means no tools at all — keep it that way unless there is a
  reason to make "no list" mean "everything".
- **Streaming:** the streaming engine batches on an animation frame. Adding a
  second throttle on top of it would defeat the point.
- **Reasoning effort:** the thinking level is decided once per turn and held for
  every round. Do not re-classify mid-turn — a turn that starts as a lookup
  must not silently become a deep-reasoning turn halfway through. A new
  reasoning level needs a matching `ReasoningEffort::as_str` value *and* a
  provider mapping on both the Ollama and OpenAI-compatible sides.
- **Compaction:** the conversation split must stay pairing-safe. Any change to
  how the cut point is chosen has to preserve I1 and I2 — an orphaned tool
  result is a rejected turn, not a cosmetic bug.
- **Local AI networking:** the Ollama client is scoped to the local service;
  a proxy environment variable can never redirect local traffic off the
  machine.
- **External API credentials:** the API key is stored in the local SQLite
  database and is never returned to the frontend. The settings surface only
  learns whether a key is set, so it can mask the field and replace or clear
  the key without ever holding the value.
- **External API scope:** the external provider is opt-in and configured
  explicitly by the user. Nothing is sent to it until a base URL is set and a
  turn is run against one of its models. The Privacy badge in Settings
  reflects whether an external API is connected, so the state is never
  ambiguous.

## 13. Current architectural non-goals

- No account, server-side API, or telemetry pipeline. The app has no backend
  of its own; an external model provider is something the user points ORBIT at
  directly, and it stays optional.
- No external database service or Docker dependency.
- No cross-device synchronization. A session archive is local to the machine.
- No in-app model download/installation.
- No in-app source-file preview; opening is delegated to the operating system.
- The agent cannot delete files. There is no delete, move, or rename tool:
  the agent can create a file or change the contents of one, but removing
  something from the workspace is the user's job.
- The agent is single-workspace per session. It does not search across
  several roots at once.


---

## 14. v0.2.5–v0.2.7 Architecture Updates

### 14.1 Sustained Autopilot & Persistent Session Todos
- **Autopilot Budgets & Resilience (`src-tauri/src/agent/mod.rs`)**: `CommandMode::Autopilot` runs with `MAX_AUTOPILOT_TOOL_ROUNDS = 500`, exponential-backoff retries (2s / 4s / 8s) on transient provider/rate-limit errors, and stuck-loop detection (injecting a strategy-change nudge after 3 consecutive identical tool calls).
- **SQLite Todos (`src-tauri/src/db.rs`, `src-tauri/src/agent/tools.rs`)**: Stored in `agent_todos` and exposed via `todo_list`, `todo_add`, and `todo_update`. Active todos are re-injected after `compact_if_over_threshold` auto-compaction so long runs never lose task state. Rendered in the clickable, upward-expanding **ResourceMeter** bar (`src/features/console/ResourceMeter.tsx`).

### 14.2 Large-Document Small-Model Reading & Metadata-First Indexing
- **Raised Extraction Ceilings (`src-tauri/src/extraction.rs`)**: `MAX_DOCUMENT_BYTES = 256 MiB`, `MAX_FILE_CONTENT_BYTES = 16 MiB`, `MAX_OCR_PDF_PAGES = 100`.
- **Hierarchical Document Tools (`src-tauri/src/chat_rag.rs`)**: Tighter 600-char chunks plus `doc_toc`, `doc_search`, and `doc_read_range` (capped at 6 chunks per call with `[File | Section | Chunk]` headers) allow 3B–4B models to navigate arbitrarily large documents within small context windows.
- **Two-Phase Non-Blocking Indexing (`src-tauri/src/search.rs`, `src-tauri/src/db.rs`)**: Phase 1 writes file metadata in one fast transaction (locking the chatbox briefly via `index:progress` events); Phase 2 extracts text outside any DB transaction and writes per-file content + FTS5 rows, deferring `>= 10 MiB` files until the user chooses **Index now**. Pool-wide `SqliteConnectOptions::busy_timeout(30s)` eliminates concurrent `database is locked` errors.

### 14.3 Multi-Language Tree-Sitter Code Graph
- **`src-tauri/src/code_graph/symbols.rs`**: Expanded beyond Rust, TypeScript/TSX, JavaScript, and Python to include **Java**, **C**, **C++**, and **C#** (`tree-sitter-java`, `tree-sitter-c`, `tree-sitter-cpp`, `tree-sitter-c-sharp`) via `extract_c_family`.

### 14.4 Zero-Loss Frontend State & Workspace Isolation
- **Crash-Safe Drafts & Mid-Stream Recovery (`src/features/console/HarnessConsole.tsx`)**: Checkpoints in-flight streaming replies every 2s and on `beforeunload`/`pagehide` to `localStorage`, auto-recovering them into SQLite on reopen; preserves partial output on mid-stream errors with a **Retry / Continue** action.
- **Turn Duration Persistence**: `agent_messages.duration_ms` stores exact turn durations in SQLite, rendered as a live `Working for` / `Worked for` pill badge next to **Copy**.
- **Per-Mode Workspaces & Model Preferences (`src/App.tsx`, `src/lib/modelPreferences.ts`)**: Code and Chat maintain independent workspace lists, auto-prune deleted OS folders in `db::list_workspaces`, support OS folder drag-and-drop with a drop guide overlay, and persist provider/model visibility and drag-and-drop ordering.

### 14.5 Session Attachments, Process-Group Command Cleanup & Vision Metadata (v0.2.7)
- **Session File & Image Attachments (`src-tauri/src/lib.rs`, `src-tauri/src/db.rs`, `src/features/console/Composer.tsx`, `src/features/console/HarnessConsole.tsx`, `src/features/console/MessageItem.tsx`)**: Added `read_attached_file` Tauri command (`spawn_blocking`) returning base64 data URLs for images (up to 8 MiB, persisted in `agent_messages.images`) and extracted text via `extraction::extract_file` (capped at 120 KB per file) for PDF, DOCX, PPTX, XLSX, RTF, Markdown, code, and text files. Available in both Code and Chat modes via the native multi-file dialog and clipboard paste, rendered as persistent filename chips in user bubbles with clean **Copy** and **Undo** tag stripping.
- **Process-Group Command Execution (`src-tauri/src/agent/tools.rs`)**: `run_command_cancellable` now spawns Unix shells in their own process group (`process_group(0)`) with `stdin(Stdio::null())`, kills the full process tree (`kill -9 -<pid>`) on cancel/timeout, and uses a bounded 500ms pipe-drain window so backgrounded grandchildren holding stdout/stderr open can never hang a turn or block **Stop**.
- **Provider Vision Metadata (`src-tauri/src/providers/openai.rs`)**: `OpenAiProvider::fetch_model_metadata` reads `architecture.input_modalities`, `architecture.modality`, and `capabilities.vision` from `/v1/models` alongside an expanded model-name fallback list.

## 15. v0.2.8 Architecture Updates

### 15.1 Agent Skills
- **Discovery and state (`src-tauri/src/agent/skills.rs`)**: Skills are discovered from user-level `~/.claude/skills` and `~/.orbit/skills` directories and workspace-level `.claude/skills` and `.orbit/skills` directories. Parsed `SKILL.md` metadata is combined with SQLite enable/disable state.
- **Progressive instructions (`src-tauri/src/agent/mod.rs`, `src-tauri/src/agent/tools.rs`)**: Enabled skill names and summaries are listed in the agent context; full instructions and relative references are read through `read_skill`, or injected when the user invokes `/<skill-name>`.
- **Management (`src-tauri/src/agent/commands.rs`, `src/features/settings/SkillsSection.tsx`)**: Tauri commands support listing, enabling/disabling, installing, creating, and removing skills. Settings exposes these operations without mixing workspace skills with global skills.

### 15.2 Canonical Tool Aliases and Undo
- **Alias normalization (`src-tauri/src/agent/tools.rs`)**: Common aliases such as `read`, `write`, `edit`, `multiedit`, `notebookedit`, and `bash` resolve to ORBIT's canonical tool names. `read_file` also accepts `file_path` as a compatibility alias for `path`.
- **Canonical traces (`src-tauri/src/agent/mod.rs`)**: Tool execution traces retain the canonical name. This keeps file undo collection and diff rendering consistent even when a model called a tool through an alias; Chat's allowlist is still applied to canonical names.

### 15.3 Local Model Lifecycle and Settings
- **Ollama memory controls (`src-tauri/src/lib.rs`, `src/features/settings/SettingsPage.tsx`)**: Settings lists installed Ollama models separately from external providers, queries `/api/ps` for resident models, and uses `/api/generate` with `keep_alive` to load indefinitely or unload immediately. This controls model residency, not model download or installation.
- **Provider preferences (`src/components/ExternalApiSettings.tsx`)**: The external-provider settings list excludes Ollama while local models remain available to the agent and have their own load/unload controls. Provider and model visibility, ordering, and editing remain in the external-provider panel.
- **Skills and interaction polish**: Agent Skills has a dedicated Settings section; Settings keeps the selected mode and dims inactive sidebar items, and the composer popup scrollbar is inset to respect rounded corners.


## 16. v0.2.9 Architecture Updates

### 16.1 Low-End Device Performance Pass (Tier 1)
- **Streaming render stability (`src/features/console/HarnessConsole.tsx`, `src/features/console/MessageItem.tsx`, `src/features/console/useAgentStream.ts`)**: Hoisted `onRequestUndo`, `onOpenSource`, and `onContinue` to stable `useCallback`s; split streaming Markdown into a fence-aware stable prefix + growing tail so settled paragraphs skip re-parsing; version-gated `toolCalls` array publishing in `useAgentStream`; reconciled reloaded transcripts by message identity to eliminate end-of-turn freezes; coalesced scroll reads/writes into a single `requestAnimationFrame` guard; throttled in-flight draft checkpointing to 10s; and reduced timer/polling overhead in `MessageItem` (1s) and `SummaryPanel` (polls only while indexing).
- **Bundle and compositing (`vite.config.ts`, `src/App.css`)**: Split `katex`, `rehype-katex`, and `remark-math` into a parallel `katex-vendor` chunk (halving the main entry bundle), and promoted sheen animations to GPU-composited `transform` layers with `will-change: transform`.
- **Rust runtime offloading & metering (`src-tauri/src/agent/mod.rs`, `src-tauri/src/agent/meter.rs`, `src-tauri/src/search.rs`, `src-tauri/src/agent/tools.rs`, `src-tauri/src/agent/commands.rs`, `src-tauri/src/window_state.rs`)**: Added a 16ms `StreamBatcher` with `Drop` drain for IPC stream events; replaced `Value::to_string().len()` with an allocation-free byte-exact `json_len` walker; offloaded workspace scanning, text extraction, git diff capture, and blocking filesystem/command tools to `tokio::task::spawn_blocking`; batched Phase 2 SQLite/FTS indexing writes into 64-file transactions with throttled progress emits; capped `run_command` capture buffers while draining pipes to EOF; cached external `OpenAiProvider` clients by `(provider_id, base_url, api_key)` fingerprint; and replaced blocking `std::thread::sleep` in `window_state.rs` with `tokio::time::sleep`.

### 16.2 Chat Mode Web Access
- **Opt-in internet tools (`src-tauri/src/agent/tools.rs`, `src-tauri/src/agent/mod.rs`, `src-tauri/src/agent/commands.rs`)**: Added `web_search` (DuckDuckGo HTML search) and `fetch_url` (public HTTP/HTTPS text extraction with 512 KB cap and localhost/private-network SSRF blocking), enabled in Chat mode only when the `Web` toggle is active.
- **Composer toggle (`src/features/console/Composer.tsx`, `src/features/console/HarnessConsole.tsx`)**: Added a `Web` toggle button alongside `Strict folder` in Chat mode.

### 16.3 Skills, Image Reads, Todos, and UI Polish
- **Skills UX (`src/features/console/Composer.tsx`, `src/features/settings/SkillsSection.tsx`, `src/lib/skills.ts`)**: Enabled skills appear in `/` autocomplete and convert into a skill badge above the composer; installed skills in Settings live in a full-row expandable disclosure.
- **Image reads (`src-tauri/src/agent/tools.rs`, `src-tauri/src/agent/mod.rs`)**: `read_file` automatically routes image files through `read_image` (up to 8 MiB, downscaled to max 1568px JPEG q82) for vision-capable models.
- **Todos & live status (`src-tauri/src/agent/mod.rs`, `src/features/console/MessageItem.tsx`, `src/App.css`)**: Exposed todo tools in Code mode alongside Chat mode; collapsed the Edited Files box by default; added a neutral shining tool-activity status next to `Working for …`; and kept the sidebar brand header undimmed on the Settings page.

---

## 17. v0.2.10 Architecture Updates

### 17.1 Live Split-Screen Artifacts
- **Artifact extraction (`src/lib/artifacts.ts`)**: Parses assistant message Markdown fences for `html`, `svg`, `mermaid`, substantial `markdown` (6+ lines or 240+ chars), and substantial code blocks (10+ lines), inferring a title and file extension per artifact.
- **Inline cards & split-screen canvas (`src/features/console/MessageItem.tsx`, `src/features/artifacts/ArtifactPanel.tsx`, `src/App.tsx`)**: Assistant messages render clickable inline Artifact cards below the message body. Clicking a card lazy-loads `ArtifactPanel` in a split-screen pane next to `HarnessConsole` and automatically collapses `InspectorDrawer` (and vice versa). `ArtifactPanel` provides a **Preview / Code** toggle (sandboxed `<iframe>` for HTML, SVG, and Mermaid; `MarkdownBody` for Markdown; line-numbered source for Code), plus **Copy** and **Download**.

### 17.2 Resilient OpenAI-Compatible Streaming & Autopilot Recovery
- **SSE reader & client hardening (`src-tauri/src/providers/openai.rs`)**: Stops reading immediately upon receiving `data: [DONE]` so servers that drop connections without a clean chunk terminator do not trigger `error decoding response body`; switches to line-by-line CRLF-safe parsing; sends `Accept: text/event-stream` and `Cache-Control: no-cache`; enables 30s TCP keep-alive and 30s idle pool timeout; and formats the full `std::error::Error` source chain via `format_error_chain`.
- **Mid-stream drop recovery (`src-tauri/src/agent/mod.rs`)**: Expands `is_transient_provider_error` to cover stream decode/EOF/HTTP2/connection drops and transient 5xx/52x errors, increases retries to 4 with cancellable exponential backoff (2s–16s), and preserves partial `round_content` with a continuation prompt so Autopilot recovers seamlessly from mid-stream drops.

### 17.3 Skill Badge Undo, Live Reload & Clipboard Identity
- **Controlled skill badge & undo restoration (`src/lib/skills.ts`, `src/features/console/Composer.tsx`, `src/features/console/HarnessConsole.tsx`)**: Added `parseSkillInvocation` and lifted `selectedSkillName` to `HarnessConsole`. Undoing a user message reconstructs invoked skills as the composer's skill badge and restores `<attached_file>` / `<attached_image>` entries as composer attachment chips.
- **Live skill sync (`src/features/settings/SkillsSection.tsx`, `src/features/console/HarnessConsole.tsx`)**: Mutating skills in Settings dispatches `orbit:skills-changed`, prompting `HarnessConsole` to re-run `list_agent_skills` so the `/` skill picker updates immediately.
- **Copy/paste skill identity (`src/features/console/Composer.tsx`)**: Copying from the composer with an active skill badge writes `/<skill-name> <task>`, and pasting `/<skill-name> <task>` into an empty or fully-selected composer promotes `/<skill-name>` back into a skill badge.

### 17.4 Minimal Updater & Release Tag Links
- **Release tag links (`src/components/UpdateBanner.tsx`, `src/features/settings/SettingsPage.tsx`)**: Replaced inline Markdown release notes with a compact banner/section layout and a direct `releaseTagUrl` (`https://github.com/tyroruyk/orbit/releases/tag/v<version>`) opened via `@tauri-apps/plugin-opener`.

---

## 18. v0.3.0 Architecture Updates

### 18.1 Model Context Protocol (MCP) & `.mcpb` Bundles
- **Rust MCP runtime (`src-tauri/src/agent/mcp.rs`, `src-tauri/src/agent/mod.rs`)**: `McpManager` lives on `AgentState` and manages persistent JSON-RPC 2.0 connections over **stdio** (`tokio::process::Command` with per-entry `cwd` and buffered `stderr` diagnostics) and **Streamable HTTP / SSE** (`reqwest`, supporting `Mcp-Session-Id` and SSE `data:` frames). Discovers `~/.orbit/mcp.json`, `<ws>/.mcp.json`, and `<ws>/.orbit/mcp.json`, persists per-server enable/disable state in SQLite (`agent_disabled_mcp_servers`), exposes tools as `mcp__<server>__<tool>`, and routes `tools/call` back into `ToolOutcome`.
- **`.mcpb` bundle installer (`install_mcpb_bundle`)**: Safely extracts `.mcpb` / `.dxt` ZIP archives (with zip-slip path validation and Unix executable mode preservation) into `~/.orbit/mcp-bundles/<name>/` or `<ws>/.orbit/mcp-bundles/<name>/`, resolves `${__dirname}` and `${user_config.<key>}` defaults from `manifest.json`, and registers the server with `cwd` pointing to the unpacked bundle directory.
- **Settings UI (`src/features/settings/McpSection.tsx`, `src/lib/mcp.ts`)**: Provides Global/Workspace & stdio/HTTP switchers, `.mcpb` file import, live connection testing with discovered tool counts, enable/disable toggles, and removal.

### 18.2 Built-In Git & Split `Version` Inspector Tab
- **Git command module (`src-tauri/src/git.rs`, `src-tauri/src/lib.rs`)**: Wraps the system `git` binary via `spawn_blocking` commands (`git_status`, `git_diff`, `git_stage`, `git_unstage`, `git_discard`, `git_commit`, `git_log`, `git_init`, `git_pull`, `git_push`, `git_branches`, `git_checkout`) and parses `git status --porcelain=v1 -b` into structured branch, ahead/behind, staged, unstaged, and untracked state.
- **Split `Version` tab (`src/features/inspector/VersionPanel.tsx`, `src/features/inspector/InspectorDrawer.tsx`, `src/App.css`)**: Renames **Changes** to **Version** (retaining internal tab key `"changes"`) and applies `.inspector-body-split` so the top Git working-tree pane (60%) and bottom Commits / Approvals pane (40%) maintain independent scrollbars.

---

## 19. v0.3.1 Architecture Updates

### 19.1 Faster Tool Loop, Hybrid File Tools & Adaptive Error Recovery
- **Hybrid profile & parallel tool dispatch (`src-tauri/src/agent/mod.rs`)**: Restored `read_file`, `edit_file`, `write_file`, `list_dir`, `search_code`, `search_workspace`, and `find_path` in `HarnessProfile::Hybrid` so external models use diff-tracked file tools instead of shell workarounds; raised `MAX_AGENT_TOOL_CALLS_PER_ROUND` to `16`; executed contiguous read-only tool calls concurrently via `join_all_boxed`; lazily captured `initial_git_diff` only when `run_command` runs; and added batch `items` support to `todo_add`.
- **Ripgrep-backed `search_code` & larger read windows (`src-tauri/src/agent/tools.rs`)**: Upgraded `search_code` to use `rg` (`.gitignore`-aware, optional `regex` and `case_insensitive` flags) with a 10,000-file built-in fallback walker, and raised `MAX_READ_LINES` (`800`) and `MAX_READ_CHARS` (`40,000`) to cut file-paging round-trips.
- **Adaptive error recovery & persistent turn errors (`src-tauri/src/agent/mod.rs`, `src-tauri/src/agent/commands.rs`, `src/features/console/HarnessConsole.tsx`)**: Added recovery guidance on non-rejected tool errors plus a strategy-switch nudge after 2 consecutive error rounds; persisted turn-level failures to SQLite with `role = "error"` so error banners survive app restarts while being excluded from future LLM prompts.

### 19.2 Live Multi-Agent & Parallel Probe Visibility
- **Parallel probes & live progress forwarding (`src-tauri/src/agent/mod.rs`, `src/lib/types.ts`, `src/features/console/useAgentStream.ts`)**: Upgraded `run_probe_approaches` to run candidate probes concurrently and wired `make_subagent_progress_channel` for both `delegate` and `probe_approaches`, emitting `AgentEvent::SubagentProgress` updates and persisting lane snapshots under `ToolExecutionTrace.arguments._lanes`.
- **Multi-agent lane cards & readiness strip (`src/features/console/MessageItem.tsx`, `src/features/console/HarnessConsole.tsx`, `src/App.css`)**: Added `MultiAgentLaneCard` for live side-by-side probe lanes and specialist runs (with expandable full reports) and a unified readiness status strip on empty Chat and Code consoles.

### 19.3 Agent Skills Hardening
- **Frontmatter, URLs & discovery (`src-tauri/src/agent/skills.rs`)**: Added support for multiline YAML block scalars (`|`, `>`) and indented YAML lists in `parse_skill_frontmatter`, GitHub browser `/tree/` and `/blob/` URLs in `parse_git_source`, underscore skill names in `validate_skill_name`, YAML-safe quoting in `create_skill`, symlink/build-dir skipping in `find_skill_dirs`, and enabled-skill hints on unknown `read_skill` lookups.

---

## 20. v0.3.2 Architecture Updates

### 20.1 MCP STDIO PATH Resolution & Tool Schema Sanitization
- **GUI-safe executable & `PATH` resolution (`src-tauri/src/agent/mcp.rs`)**: Added a cached `resolve_enriched_path()` (`tokio::sync::OnceCell`) that merges the user's login-shell `PATH` (3s timeout), current process `PATH`, and common user/Homebrew/runtime directories (`~/.local/bin`, `~/.cargo/bin`, `/opt/homebrew/bin`, `~/.volta/bin`, `~/.bun/bin`, `~/.nvm/versions/node/*/bin`, etc.). `StdioConnection::spawn` merges any server-specific `env.PATH` ahead of the enriched `PATH`, expands `~/` in `command` and `cwd`, and resolves executables via `resolve_command_path` so tools such as `uv` and `npx` work reliably from bundled desktop apps.
- **OpenAI-compatible MCP schema & name normalization (`src-tauri/src/agent/mcp.rs`)**: Added `sanitize_tool_schema` to inline local `$ref`/`$defs`, flatten Pydantic-style `anyOf`/`oneOf`/`allOf` and nullable type arrays, strip unsupported keywords (`$schema`, `title`, `default`, `additionalProperties`, etc.), guarantee `properties` on `object` nodes and `items` on `array` nodes, and filter `required` to declared keys. Capped `format_mcp_tool_name` at 64 characters (deterministic FNV-1a hash suffix when truncated).

### 20.2 Multi-Skill Invocation & Anywhere `/` Autocomplete
- **Multi-skill backend matching (`src-tauri/src/agent/skills.rs`, `src-tauri/src/agent/mod.rs`)**: Replaced single-prefix `match_slash_skill` with `match_slash_skills`, scanning all whitespace-delimited `/<skill>` tokens anywhere in the user message (ignoring path-like tokens such as `/foo/bar`), deduplicating in order, and injecting each matched skill's `SKILL.md` body in both Code and Chat modes.
- **Composer multi-skill chips & caret-aware `/` trigger (`src/lib/slashCommands.ts`, `src/lib/skills.ts`, `src/features/console/Composer.tsx`, `src/features/console/HarnessConsole.tsx`, `src/App.css`)**: Added `findSlashTrigger`, `removeSlashTrigger`, `CHAT_SLASH_COMMANDS`, and `parseSkillInvocations`. Replaced single `selectedSkillName` state with `selectedSkillNames: string[]` rendered in a wrapping `.composer-skills` container, enabled `/` autocomplete anywhere in the textarea (at start or after whitespace) in both Code and Chat modes, and preserved multi-skill chips across copy, paste, and undo.

### 20.3 OpenAI Boundary Normalization, Checkpoints & Release Pipeline
- **Single leading `system` message (`src-tauri/src/providers/mod.rs`)**: Updated `to_openai_messages` to fold all mid-conversation and trailing `role: "system"` messages into a single leading `system` message at index `0`, preventing `400 Bad Request` rejections on strict OpenAI-compatible servers.
- **Turn checkpoint cleanup & readiness badge (`src-tauri/src/agent/commands.rs`, `src/lib/modelLabel.ts`, `src/features/console/HarnessConsole.tsx`)**: Cleared `turn_checkpoint` on session delete, archive, and `delete_agent_messages_from`; added `formatReadinessModelLabel` to tag Ollama models with `· Local` on the empty-console readiness badge.
- **Direct updater download links (`.github/workflows/release.yml`)**: Added the `finalize-updater-json` job after `bundle` to rewrite GitHub API asset URLs in `latest.json` to direct `browser_download_url` links.

---

## 21. v0.3.3 Architecture Updates

### 21.1 Pure-Rust Designer Document Generation (`src-tauri/src/docgen.rs`)
- **Zero-dependency native generators (`src-tauri/src/docgen.rs`)**: Added a dedicated `docgen` module producing valid `.pdf`, `.docx`, `.pptx`, and `.xlsx` binaries directly in Rust using the existing `zip` crate and a pure-Rust PDF 1.4 writer (zero external Python, Node, Pandoc, or LibreOffice dependencies).
- **Theme & palette engine (`ThemePalette`)**: Added 6 curated palettes (`modern`, `executive`, `editorial` with serif font pairing, `dark`, `forest`, `minimal`) plus optional `#RRGGBB` `accent_color` override, driving consistent color, typography, and surface hierarchy across all four output formats.
- **Format-specific designer features**:
  - **PDF (`.pdf`) & Word (`.docx`)**: Optional full-bleed cover pages (`cover_page`), KPI metric card grids (`metrics`), Markdown callout boxes (`> [!NOTE]`, `> [!TIP]`, `> [!IMPORTANT]`, `> [!WARNING]`, and pull-quotes), pure-Rust vector LaTeX math & Unicode chemistry typesetting (`src-tauri/src/math_render.rs` — `$...$` / `$$...$$`, stacked `\frac`, `\sqrt`, `\ce{...}`, true superscripts/subscripts, PDF `/Symbol` Greek & math glyphs, and vector arrows/equilibrium harpoons `⇌`), zebra-striped tables with theme-colored headers, fenced code blocks, running headers/footers, and `page_size` (`letter`/`a4`) + `orientation` (`portrait`/`landscape`).
  - **PowerPoint (`.pptx`)**: 16:9 PresentationML packages with 6 layouts (`cover`, `section`, `content`, `two_column`, `metrics`, `quote`), speaker notes (`ppt/notesSlides/notesSlide*.xml`), and Markdown-to-slides fallback.
  - **Excel (`.xlsx`)**: SpreadsheetML workbooks with deduplicated `xl/sharedStrings.xml`, merged title/subtitle banners, frozen header panes (`<sheetViews><sheetView><pane state="frozen"/>`), `<autoFilter>`, zebra-striped rows, automatic currency (`$#,##0.00`) and percentage (`0.0%`) number formatting, formula cells (`<f>`), styled `Total`/`Summary` rows, and auto-computed column widths.

### 21.2 Document-Aware `read_file` & Extraction Enhancements
- **Binary document reading in `read_file` (`src-tauri/src/agent/tools.rs`, `src-tauri/src/agent/mod.rs`)**: Upgraded `read_file` so `.pdf`, `.docx`, `.pptx`, `.xlsx`, and `.rtf` files automatically delegate to `extraction::extract_file` (supporting up to `MAX_DOCUMENT_BYTES`), returning numbered lines with `offset`/`limit` pagination, `format`, and extraction warnings. Offloaded non-image `read_file` execution to `tokio::task::spawn_blocking` alongside `generate_document`.
- **Richer OOXML extraction (`src-tauri/src/extraction.rs`)**: Extended `extract_ooxml` for PowerPoint to include `ppt/notesSlides/notesSlide*.xml` (ordered immediately after each corresponding slide) and extended `extract_spreadsheet` to parse real worksheet tab names from `xl/workbook.xml`.

### 21.3 Agent Harness, Permissions & Console Integration
- **Tool registration & mode availability (`src-tauri/src/agent/tools.rs`, `src-tauri/src/agent/mod.rs`, `src-tauri/src/agent/permissions.rs`)**: Registered `generate_document` (aliases `create_document`, `export_document`) in `tool_definitions()`, `HarnessProfile::Hybrid`, and workspace-attached `chat_tool_definitions()` alongside `read_file` and `doc_toc`/`doc_search`/`doc_read_range`. Enforced workspace writable containment (`resolve_writable`, `reject_symlink_in_chain`, `assert_still_inside`), path-based permission rules (`rule_target`), approval gating in `decide()`, and sequential execution (`!is_parallel_safe_tool`).
- **Frontend activity & workspace sync (`src/features/console/MessageItem.tsx`, `src/features/console/HarnessConsole.tsx`)**: Added `"Generating document..."` to `toolActivityLabel` and included `generate_document` in `hadWorkspaceMutation` so workspace file trees and indexes refresh automatically after document creation.

---

## 22. v0.4.0 Architecture Updates

### 22.1 Managed Local Colibri MoE Runtime (`src-tauri/src/colibri.rs`)
- **Runtime lifecycle & state (`ColibriState`, `src-tauri/src/lib.rs`)**: Added `colibri::ColibriState` as Tauri-managed state alongside `AgentState`. Supports background auto-start during app setup when `auto_start` is enabled and `active_model_path` is set, plus graceful shutdown (`shutdown_blocking()`) on last-window close and `RunEvent::ExitRequested` / `RunEvent::Exit`.
- **SQLite persistence (`src-tauri/src/db.rs`)**: Added the singleton `colibri_settings` table (`id = 1`) storing `install_dir`, `models_dir`, `active_model_path`, `port` (default `11435`), `context_length`, `cache_cap`, `auto_start`, `extra_args`, and `updated_at`.
- **Reserved provider & OpenAI-compatible bridge (`src-tauri/src/agent/providers.rs`, `src-tauri/src/providers/openai.rs`)**: Reserved `colibri` (`COLIBRI_PROVIDER_ID`) alongside `ollama` in both Rust and TypeScript provider validation. Exposed local Colibri models through the existing OpenAI-compatible provider layer and probed running endpoints via `probe_running_models`.
- **Installation, discovery & diagnostics (`src-tauri/src/colibri.rs`)**: Added Tauri commands `get_colibri_status`, `save_colibri_settings`, `install_colibri_runtime` (with `select_release_asset`, `extract_tar_gz_safely`, and `extract_zip_safely` plus `ColibriInstallProgress` events), `scan_colibri_models` (`scan_model_containers`), `start_colibri_server`, `stop_colibri_server`, and `run_colibri_doctor`. Includes `detect_python3`, `locate_coli_executable`, `build_serve_command_spec`, and `build_device_hints`.

### 22.2 Local Model Options & Resource Meter Updates
- **Per-turn local controls (`src-tauri/src/providers/mod.rs`, `src/lib/localModelOptions.ts`, `src/lib/types.ts`)**: Added `LocalModelOptions` (`temperature`, `contextLength` for Ollama overrides, `maxOutputTokens` mapped to `num_predict`/`max_tokens` via `ChatRequest.max_output_tokens`, and `keepAlive` with `"0" | "5m" | "15m" | "1h" | "24h"` mapped by `ollama_keep_alive()`).
- **Tool schema token accounting (`src-tauri/src/agent/meter.rs`, `src/features/console/ResourceMeter.tsx`, `src/lib/types.ts`)**: Extended `MeterSnapshot` with `toolSchemaTokens` to surface tool-schema context overhead alongside estimated tokens and clarified `contextLimit` as reported model capacity or per-turn override.

### 22.3 Settings, Rail & Composer Integration
- **Colibri settings UI (`src/features/settings/ColibriSection.tsx`, `src/features/settings/SettingsPage.tsx`, `src/lib/colibri.ts`)**: Added `ColibriSection` for runtime installation, directory/port/context/cache configuration, model scanning, server start/stop, and doctor diagnostics.
- **Workspace rail & model labels (`src/features/workspaces/WorkspaceRail.tsx`, `src/lib/externalProvider.ts`, `src/lib/modelLabel.ts`, `src/lib/modelPreferences.ts`)**: Updated the runtime pill in `WorkspaceRail` to reflect Colibri readiness, tagged Colibri models with `· Local` in `formatReadinessModelLabel`, grouped them under `"Colibri (Local MoE)"` in `groupAndOrderModels`, and labeled them `· Colibri` in `describeAgentModel`.
- **Console controls (`src/features/console/Composer.tsx`, `src/features/console/HarnessConsole.tsx`)**: Wired local model option controls into the composer and console turn lifecycle, backed by unit tests in `src/lib/colibri.test.ts` and `src/lib/localModelOptions.test.ts`.
