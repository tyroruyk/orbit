# ORBIT Architecture

## 1. Purpose and scope

This document describes the architecture implemented by **ORBIT** (*Open
Recursive Base for Intelligent Tooling*) — a local-first **Coding Agent Harness**
and AI workspace. It is intended for contributors working on the Rust agent harness (`src-tauri/src/agent/`),
Tree-sitter Code Knowledge Graph, dual model providers (local Ollama and
external OpenAI-compatible APIs), React/Tauri frontend, or SQLite persistence
layer.

ORBIT is a single-user, local-first desktop application. Its UI is a React
application hosted in a Tauri 2 webview; the coding agent tool loop, harness
profiles, live resource meter, self-managed context, evolving workspace
playbook, propose–probe–compose subagents, code graph extraction, file indexing,
and model HTTP streaming all run in Rust. Agent sessions, messages, project
memory, permission rules, playbook entries, code graphs, and indexed file
metadata are stored in one local SQLite database (`orbit.db`). Original source
files remain at their existing paths.

## 2. System context

```mermaid
flowchart LR
    User --> UI["React UI in Tauri webview (Agent, Chat, Graph, KB)"]
    UI -->|Tauri invoke / Channel events| Harness["Rust Agent Harness (src-tauri/src/agent/)"]
    Harness --> Graph["Tree-Sitter Code Knowledge Graph"]
    Harness --> Meter["TurnMeter + manage_context + probe_approaches"]
    Harness --> Playbook["Evolving Playbook & Project Memory"]
    Harness -->|shared SQLite pool| DB[("orbit.db")]
    UI -->|Tauri SQL plugin| DB
    Harness -->|Workspace-confined tools| FS["User-selected workspace & folders"]
    Harness -->|HTTP over loopback| Ollama["Ollama at 127.0.0.1:11434"]
    Harness -->|Optional HTTPS (Agent only)| External["External OpenAI-compatible API"]
```

### Runtime boundaries

- **React frontend:** navigation, page state, user interaction, search query
  construction, rendering, and in-memory chat transcript state.
- **Tauri IPC:** typed-by-convention command calls (`invoke`) and streaming
  channel events connect the webview to Rust.
- **Tauri SQL plugin:** frontend reads use the plugin's SQLite API. The plugin
  and Rust commands address the same `sqlite:orbit.db` database.
- **Rust backend:** filesystem traversal and watcher lifecycle, extraction,
  Ollama communication, retrieval and graph algorithms, storage maintenance,
  and a transaction command for frontend writes.
- **SQLite:** durable application state and FTS5 indexes; no separate database
  server is required.
- **Ollama:** optional external local process for chat, embeddings, and
  AI-generated graph edges. ORBIT calls its loopback HTTP API directly.
- **OpenAI-compatible API:** optional model backend the user configures in
  Settings. ORBIT calls its chat-completions endpoint directly; nothing is
  proxied through an ORBIT server.
- **Operating system:** folder picker, opening indexed files, platform
  packaging, and OCR tools installed by the user.

## 3. Technology and repository layout

| Area | Implementation |
|---|---|
| Desktop shell | Tauri 2, Rust 2024 |
| UI | React 19, TypeScript 6, Vite 8 |
| Local persistence | SQLite through `tauri-plugin-sql` and Rust `sqlx` |
| Full-text search | SQLite FTS5 with `unicode61 remove_diacritics 2` |
| Local inference | Ollama HTTP API, requested only at `127.0.0.1:11434` |
| External inference | OpenAI-compatible chat-completions API, configured by the user |
| Document parsing | Rust parsers for PDF, OOXML Office documents, RTF, plain text, and source files |
| Code understanding | tree-sitter AST parsing for Rust, TypeScript/TSX, JavaScript, and Python |
| OCR | External Tesseract; scanned-PDF rasterization also needs Poppler |
| Filesystem watching | Rust `notify` crate |
| Graph rendering | Custom force simulation and canvas renderer in React |

Important source areas:

```text
src/
  main.tsx                    React root
  App.tsx                     Navigation, file index/search, settings, watcher coordination
  ChatPage.tsx                Ollama model selection, KB chat, streamed transcript UI
  AgentPage.tsx               Coding agent: workspace picker, session list, memory, permissions, streamed tool transcript
  KnowledgeBasePage.tsx       Collection management and embedded graph
  GraphPage.tsx               Graph explorer, filtering, enrichment, node inspection
  components/GraphCanvas.tsx          Canvas rendering, force layout, pan/zoom, selection
  components/AgentCodeBlock.tsx       Syntax-highlighted code blocks in agent transcripts
  components/AgentSettingsDialog.tsx  Workspace memory, permissions, and subagents modal
  components/DiffView.tsx             Line-diff renderer for write-approval cards
  components/ExternalApiSettings.tsx  External OpenAI-compatible API settings panel
  lib/database.ts                     SQLite schema, migrations, queries, serialized write API
  lib/searchQuery.ts                  Safe bounded FTS5 query builder
  lib/chatIntent.ts                   Knowledge-base overview intent detection
  lib/agentSessions.ts                Pure agent helpers: tool grouping, request building, title derivation
  lib/agentMemory.ts                  Pure helpers for the project-instructions panel
  lib/permissions.ts                  Pure helpers for the permission rule editor
  lib/diff.ts                         Pure helpers for the write-approval card
  lib/subagents.ts                    Pure helpers for subagent definitions and display
  lib/externalProvider.ts             Pure helpers for external OpenAI-compatible provider settings
  lib/fileTree.ts                     Indexed paths to a display tree
src-tauri/
  src/main.rs                 Native executable entry point
  src/lib.rs                  Tauri commands, scanner, watcher, Ollama tool loop, storage
  src/extraction.rs           Local document text extraction and OCR
  src/rag.rs                  Chunking, lexical/semantic retrieval, context assembly
  src/graph.rs                Concept graph generation and graph-assisted retrieval
  src/tools.rs                Local tool definitions, exact rational/scientific math, unit/time/KB tools
  src/code_graph/             Code knowledge graph: AST extraction, graph assembly, query engine
  src/code_graph/symbols.rs   tree-sitter symbol and relationship extraction
  src/agent/                  Coding agent: workspace confinement, tools, permissions, memory, subagents
  src/agent/workspace.rs      Path confinement for all agent filesystem access
  src/agent/tools.rs          Agent tools (filesystem, graph-backed, shell, mutating)
  src/agent/permissions.rs    Allow/ask/deny rule engine
  src/agent/memory.rs         Project instructions and permission storage
  src/agent/subagents.rs      Subagent definitions and frontmatter parsing
  src/agent/diff.rs           Line diffs for the write-approval preview
  src/agent/providers.rs      External OpenAI-compatible provider config storage
  src/agent/sessions.rs       Agent session and message persistence
  src/agent/commands.rs       Agent Tauri commands
  src/providers/              Model backend abstraction (`ollama.rs`, `openai.rs`)
  src/window_state.rs         Window geometry, monitor-bounds validation, and close/quit persistence
  capabilities/default.json  Webview plugin/command permissions
  tauri.conf.json             Build integration, window, bundle configuration
```

## 4. Component responsibilities

### 4.1 Frontend shell

`src/main.tsx` mounts `App` in React strict mode. `App.tsx` owns the top-level
page selection and shared indexed-file state. It coordinates folder selection,
initial index loading, watched-folder refresh, search, collection membership,
and storage management. The pages are mounted as distinct components:

- **AI Chat** (`ChatPage.tsx`): obtains installed Ollama models, optionally
  retrieves context from a selected knowledge base, then streams a response.
- **Coding Agent** (`AgentPage.tsx`): picks a workspace folder, builds the code
  knowledge graph for it, and runs a tool-calling agent over the result. Tool
  calls, results, and reasoning are streamed and rendered inline.
- **File Search** (`App.tsx`): builds a bounded FTS query and renders ranked
  results with excerpts.
- **Knowledge Base** (`KnowledgeBasePage.tsx`): CRUD for named source
  collections. Collections refer to indexed paths and do not copy source data.
- **Knowledge Graph** (`GraphPage.tsx`): loads a scoped graph, supports model
  enrichment, and presents node connections/evidence.
- **Settings** (`App.tsx`): inspects SQLite/cache usage and exposes cache
  clearing, database compaction, and local index reset actions.

`GraphCanvas.tsx` draws nodes and edges to a 2D canvas. It maintains simulation
positions and camera state in refs, performs force-layout updates in an
animation loop, and implements selection, dragging, zoom, and pan. The canvas
is a view of backend-generated graph data; it does not persist graph changes.

The frontend invokes Rust using `@tauri-apps/api/core`. Dialog and OS opener
features use the Tauri dialog and opener plugins. SQLite reads and basic
parameterized queries use `@tauri-apps/plugin-sql`.

### 4.2 Rust/Tauri backend

`src-tauri/src/main.rs` delegates to `orbit_lib::run()`. The library registers
the dialog, opener, and SQL plugins; manages watcher and Ollama state; and
exposes the application command set through Tauri's invoke handler.

`lib.rs` owns cross-cutting operations and shared state:

- `OllamaState` holds a pooled `reqwest::Client`, cached model capabilities,
  and active chat task handles keyed by request ID.
- `IndexWatcherState` owns the current recursive filesystem watcher.
- Scanner and storage commands access the SQL plugin's loaded SQLite pool
  where required.
- Chat responses return structured metadata while response content and
  thinking text are streamed incrementally over a Tauri channel.

Specialized backend logic is separated into:

- `extraction.rs`: bounded local text extraction, OCR, decoding, and
  extraction warnings/errors.
- `rag.rs`: chunk cache synchronization, FTS and optional vector retrieval,
  ranking, source selection, and retrieval metadata.
- `graph.rs`: deterministic concept extraction, scoped graph synchronization,
  node/evidence inspection, query expansion, and Ollama-assisted edge
  enrichment.
- `tools.rs`: local tool schemas and execution for `calculate_math` (exact
  128-bit rational arithmetic with clean IEEE-754 scientific fallback),
  `convert_units`, `get_current_datetime`, and `search_knowledge_base`.
- `window_state.rs`: loads and persists `window-state.json` under the
  application config/data directory, validates saved coordinates against
  currently connected monitors, restores geometry before showing the main window,
  and flushes updates on resize/move/close/exit.
- `code_graph/`: deterministic code understanding. `symbols.rs` extracts symbols
  and relationships with tree-sitter; `mod.rs` assembles them into a graph,
  persists it, and answers `query`, `path`, and `explain` questions. No LLM is
  involved in building the graph.
- `agent/`: the coding agent. `workspace.rs` confines every filesystem access to
  a chosen root, `tools.rs` implements the tool set, `permissions.rs` decides
  what runs without asking, `memory.rs` stores the project's standing
  instructions, `subagents.rs` defines the agents the main agent can delegate
  to, `diff.rs` builds the write-approval previews, `sessions.rs` persists
  transcripts, and `commands.rs` exposes them over IPC.
- `providers/`: the model backend abstraction. The `Provider` trait normalizes
  streaming across backends; `ollama.rs` implements it against the local Ollama
  service and `openai.rs` implements it against any OpenAI-compatible
  chat-completions API.

## 5. Persistence model

### 5.1 Database location and ownership

The database URL is `sqlite:orbit.db`. Tauri resolves it under the application
configuration/data location for the identifier `com.ashenarc.orbit`. The
frontend SQL plugin manages its connection pool; Rust uses the same loaded
database pool for operations that need a native implementation or a
transaction on one connection.

SQLite write-ahead logging is configured for index transactions. Database
maintenance can inspect the database and WAL/SHM files and compact the
database. The application does not store or modify the original documents.

### 5.2 Tables

Schema creation is idempotent. The frontend creates the primary application
tables and maintains a schema version in `index_meta`; RAG and graph code also
ensure their own tables exist when those features run.

| Table | Purpose |
|---|---|
| `folders` | User-selected root paths and insertion time |
| `files` | Indexed path, basename, extension, size, and bounded extracted text |
| `files_fts` | External-content FTS5 index over `files.name`, `files.path`, and `files.content` |
| `index_meta` | Schema version and index metadata |
| `knowledge_bases` | User-defined collection IDs, names, and creation time |
| `knowledge_base_files` | Many-to-many membership from collection ID to indexed file path |
| `file_chunks` | Cached structure-aware chunks with source path, chunk ordinal, heading, content, and character count |
| `file_chunks_fts` | External-content FTS5 index over chunk path, heading, and text |
| `file_chunk_state` | Per-file content signature used to avoid unchanged re-chunking |
| `chunk_embeddings` | Model-keyed, dimensioned float-vector blobs for cached local embeddings |
| `kg_nodes` | Scoped file/concept nodes, labels, weights, and AI-enrichment flag |
| `kg_edges` | Scoped typed relationships, weights, evidence path, and AI-generated flag |
| `kg_scope_state` | Fingerprint of the source set used to decide whether a scope graph needs rebuilding |
| `code_nodes` | Workspace-scoped code symbols: kind, label, file, line range, signature, parent, language |
| `code_edges` | Workspace-scoped code relationships with relation type, evidence path, and provenance |
| `code_file_state` | Per-file content fingerprint used to skip unchanged files |
| `code_scope_state` | Fingerprint of the workspace used to decide whether a code graph needs rebuilding |
| `agent_sessions` | Agent session ID, title, workspace, model, and timestamps |
| `agent_messages` | Agent transcript messages with role, content, and serialized tool calls |
| `agent_project_memory` | Per-workspace project instructions the agent follows |
| `agent_permissions` | Per-workspace allow, ask, and deny rules |
| `agent_external_provider` | Optional external OpenAI-compatible API base URL, key, and model |

The `files_fts` and `file_chunks_fts` tables are external-content indexes.
Their backing content lives in `files` and `file_chunks`; update code explicitly
rebuilds the FTS indexes as part of the corresponding write transaction.

The file index schema version is currently `3`. `migrateIndex()` upgrades
existing databases, adds extracted content where needed, recreates/rebuilds
`files_fts`, ensures retrieval-cache tables, and records the current version.
This migration runs before the saved index is loaded by the UI.

### 5.3 Transaction and write-serialization model

The Tauri SQL plugin exposes pooled `execute()` calls rather than a transaction
bound to a stable connection. A transaction split across independent plugin
calls could therefore issue `BEGIN` and later statements on different
connections. ORBIT routes multi-statement frontend writes through
`execute_index_transaction`:

1. The TypeScript `withWriteLock()` queue serializes write requests in call
   order within the webview. A failed operation is reported to its caller but
   does not poison later queue entries.
2. Rust audits each statement against the fixed allowlist of schema, index,
   knowledge-base, and FTS maintenance statements (including generated
   placeholder-only inserts).
3. Rust acquires one SQLite connection, configures its busy timeout, starts
   `BEGIN IMMEDIATE`, executes all statements with bound values, and commits.
4. On failure it attempts rollback and returns the original error, including a
   rollback error if rollback also fails.

Index replacement writes folder and file rows in one transaction. File
replacement also rebuilds FTS indexes and prunes collection membership and
RAG cache rows whose source files no longer exist. `WAL` permits readers to
continue during writes; serialization is still needed because SQLite admits
only one writer at a time.

Reads generally use the SQL plugin. Operations that need Rust algorithms,
native filesystem access, or explicit connection ownership use Tauri commands.
Do not implement multi-statement writes as independent plugin `execute()`
calls.

## 6. Indexing and file lifecycle

### 6.1 Initial and explicit scan

1. Adding a folder in File Search invokes `scan_folders_stream` with text
   extraction disabled. Rust gathers file metadata and streams bounded batches
   through a Tauri channel; the frontend persists each batch to SQLite and
   rebuilds the search index when the scan completes.
2. The Knowledge Base source picker displays the indexed folder tree and files.
   The user can select individual files or all available files under a folder.
3. **Add selected files** invokes `scan_selected_files` only for those indexed
   paths. Rust verifies each path is still an indexed regular file, extracts
   its content, and streams bounded batches; the frontend persists them, rebuilds
   full-text search, and then attaches the selected paths to the collection.

Scanning has explicit bounds: at most 10,000 files per scan; documents above
10 MiB are not extracted; extracted content is capped at 256 KiB per file and
4 MiB per scan. Scan batches contain at most 128 file records and about 512 KiB
of extracted content. Spreadsheet parsing is capped at 50,000 cells. OCR is bounded
by image/page limits in `extraction.rs`. Extraction failures and truncation
affect content availability, not whether file metadata is retained. An
interactive scan fails for a missing/inaccessible root; unreadable subfolders
are recorded and skipped so the rest of the scan can complete.

Supported text includes common source/configuration/text formats, PDF, DOCX,
PPTX, XLSX, and RTF. Images may be OCR'd. Image-only PDFs use Poppler
(`pdftoppm`) to rasterize pages before Tesseract; these are runtime system
dependencies and are not bundled by ORBIT.

### 6.2 Startup and watched updates

At startup the frontend migrates the database, reads persisted folders and
files, then configures the watcher. Startup displays stored index rows; it does
not perform a full scan.

Adding a folder from File Search indexes file metadata only and marks it as
pending; it does not extract text or run OCR. Pending roots are excluded from
watcher refreshes, including when a pending root is nested below an already
watched folder. Adding selected files to a Knowledge Base extracts only those
files, not every file in their folders. A root remains pending until every
currently indexed file in that root belongs to the selected Knowledge Base;
then the frontend clears its pending state and enables recursive watching.

Rust's `watch_index_folders` watches valid roots recursively and emits
`index-changed` for create, modify, remove, or generic filesystem events. The
frontend debounces these events for 700 ms and calls `refresh_folders`.
Refresh rescans indexed roots, tolerates roots that were deleted, excludes
pending roots, then replaces the index while retaining pending folder
registrations. Overlapping refresh requests are coalesced so a pending change
is processed after the active scan. Watcher errors are emitted separately as
`index-watch-error`.

Changes made while ORBIT is closed are discovered on a later refresh/scan, not
by a background service.

### 6.3 Opening and removing files

Opening a file delegates its path to the Tauri opener integration. Removing a
folder removes its indexed files and folder row, prunes now-invalid collection
memberships and RAG caches, and rebuilds affected FTS indexes in a transaction.
Original files remain untouched.

## 7. Search

`src/lib/searchQuery.ts` converts arbitrary user input into a bounded FTS5
expression. It extracts Unicode letters, digits, and combining marks, lowercases
them, keeps at most eight terms, quotes each term, and adds a prefix wildcard.
This prevents user punctuation and FTS operators from altering the generated
query or causing an FTS syntax error.

File Search queries `files_fts` with a BM25 ranking that weights filename
matches more heavily than path and extracted-content matches. Results include
the indexed file metadata and a text snippet; the page caps the visible/result
set at 300 and debounces input. Accent-insensitive tokenization and Unicode
tokenization are provided by the configured FTS5 tokenizer. File Search is
lexical, not vector-semantic.

Knowledge-base search helpers also support querying the main FTS index for a
collection, but the chat retrieval pipeline is implemented in Rust and uses
the chunk index described below.

## 8. Knowledge bases and RAG

### 8.1 Collections

A knowledge base is a named set of paths already present in `files`.
`knowledge_base_files` associates a file path with a knowledge-base ID.
Creating, adding, removing, or deleting a collection updates SQLite metadata;
it never moves or copies source documents. Removing a source from a collection
does not remove the indexed file. Removing the underlying indexed file prunes
stale memberships.

### 8.2 Chat request flow

When a user sends a message:

1. The frontend adds the user message to its in-memory transcript (retaining a
   bounded recent window) and assigns a monotonically increasing request ID.
2. If a knowledge base is selected, it invokes `retrieve_kb_context`, passing
   the question, up to two prior user messages, overview intent, selected
   embedding model, and response mode.
3. It builds the chat request using retrieved sources, collection metadata, and
   the **Tools** toggle state, then invokes `chat_with_ollama` with a Tauri
   channel for streaming output.
4. Rust runs up to six tool-calling rounds if the model invokes local tools
   (`calculate_math`, `convert_units`, `get_current_datetime`, or
   `search_knowledge_base`), streaming `content`, `thinking`, `toolCall`, and
   `toolResult` events back to the webview. The frontend batches updates into
   animation frames and renders Markdown, GFM, LaTeX, and collapsible tool cards.
5. Cancellation invokes `cancel_ollama_chat` with the request ID. The result
   contains final content, thinking, tool traces, merged sources, cancellation
   metadata, and accumulated Ollama timing counters.

Without a selected knowledge base, chat sends no RAG context. Chat history is
not stored in SQLite and is cleared by the UI's reset action or application
restart.

### 8.3 Chunk cache and retrieval

`rag.rs` chunks documents at roughly 1,000 characters, with a 1,400-character
maximum and 160-character overlap. It tracks section headings and reuses chunks
until the source-content signature changes. A changed source is re-chunked;
orphaned chunk and embedding rows are pruned. Chunk rows are indexed in
`file_chunks_fts`.

Retrieval has these stages:

1. Load files belonging to the selected collection and produce a bounded
   filename manifest.
2. If there are at most 8 readable files and no more than 16,000 total content
   characters (also respecting the selected context budget), take the
   **full-context fast path** and provide whole-file text rather than lossy
   snippets.
3. Otherwise synchronize chunk caches. For overview intent, sample lead chunks
   across the collection. For a question, derive terms from the current and
   recent user messages and run strict and relaxed chunk FTS queries.
4. Add graph bridge-term retrieval and filename-based lead-chunk candidates
   where applicable.
5. If an embedding model is available, request embeddings through Ollama's
   `/api/embed`, cache vectors by chunk and model, and add semantic candidates.
   Semantic retrieval is optional; lexical retrieval remains available when
   embeddings cannot be used.
6. Combine ranked lists with weighted Reciprocal Rank Fusion (RRF, `k = 60`),
   merge adjacent chunks from a source, and select sources within response-mode
   limits.
7. Return source excerpts, heading/match metadata, retrieval timing and mode,
   selected embedding model, and graph connections to the frontend.

Response modes set the retrieval budget: **fast** up to 4 sources / 7,000
context characters; **balanced** up to 7 / 14,000; **deep** up to 10 / 22,000.
These are source-context budgets; the Rust chat layer separately adapts
Ollama's `num_ctx` to prompt size and mode.

Knowledge-base overview intent is detected in `chatIntent.ts` using a summary
intent plus collection-target/generic-request checks, including a
follow-up-question rule. This is separate from the Rust retrieval algorithm.

### 8.4 Ollama integration

Rust sends requests to `http://127.0.0.1:11434` using a pooled `reqwest`
client configured not to use proxies and not to follow redirects. Model
discovery uses `/api/tags`; model inspection uses `/api/show`; chat uses
`/api/chat`; embeddings use `/api/embed`. Selected models may be warmed before
chat, with a keep-alive period. Model capability metadata controls whether
thinking and native Ollama `tools` can be requested.

Chat uses Ollama's streaming response format. Rust parses newline-delimited
JSON, separates content, thinking (including inline `<think>` tags split across
network chunks), and native `tool_calls` (with automatic prompt-assisted
`<tool_call>...</tool_call>` fallback for models without native tool support),
executes requested local tools in Rust, forwards events through a Tauri channel,
and tracks active request tasks for cancellation. Network failures are surfaced
to the frontend. No cloud model API is used by this integration.

## 9. Knowledge graph

The graph is persisted per scope: either `__all__` for all indexed files or a
knowledge-base ID. `sync_scope_graph` loads readable source content, computes
a scope fingerprint, and skips regeneration when the fingerprint is unchanged.
For the global scope, source loading is capped at 400 files. Content is divided
into passages using cached RAG chunks where available (or the same chunking
logic otherwise). Deterministic concept extraction creates concept nodes,
file-to-concept edges, and co-occurrence relationships with evidence paths.

Optional AI enrichment calls a locally installed Ollama chat model to add
semantic relationships. Generated edges are marked separately from
deterministic edges. The explorer can load graph data, request node details
(neighbors and supporting passages), filter node kinds and labels, and open
source files. RAG query expansion can use graph relationships to find bridge
terms and boost related files.

The backend graph model is stored in `kg_nodes`, `kg_edges`, and
`kg_scope_state`; canvas positions and camera state are presentation state, not
persisted data.

## 9a. Code knowledge graph

The concept graph in §9 is built from document text. The code knowledge graph
is a separate, deterministic graph built from source code by parsing it. It
answers structural questions ("what calls this?", "how are these connected?")
that text mining cannot.

### 9a.1 Extraction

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

### 9a.2 Graph and provenance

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

### 9a.3 Query operations

The graph supports three operations, mirroring the interface of the graphify
project this feature was inspired by:

- `query_graph(question)`: tokenize the question, score nodes by label and
  file match, and return the best matches with their one-hop neighborhood.
- `find_path(from, to)`: breadth-first search for the shortest path. A path's
  confidence is its weakest edge.
- `explain_symbol(name)`: the symbol itself, plus its callers and callees.

### 9a.4 Persistence and rebuilds

The graph is stored per workspace in `code_nodes`, `code_edges`,
`code_file_state`, and `code_scope_state`. A workspace fingerprint covers file
paths, sizes, and modification times; when it is unchanged the stored graph is
reused instead of re-parsing. `build_agent_graph` with `force` rebuilds
unconditionally.

## 9b. Coding agent

The coding agent works in a codebase the user points it at. It runs locally
against Ollama by default, or against an optional external OpenAI-compatible API
configured in Settings. It can read, search, query a code knowledge graph, run
shell commands, and change files — with the file changes gated by permission
rules and a per-action approval that shows a diff.

Four systems give it the capabilities a coding agent needs without giving it
free rein:

| System | Module | What it does |
|---|---|---|
| Project memory | `agent/memory.rs` | The user's standing instructions for the workspace |
| Permission rules | `agent/permissions.rs` | Allow, ask, and deny rules evaluated per tool call |
| Write and edit tools | `agent/tools.rs` | `write_file` and `edit_file`, behind a diff approval |
| Subagents | `agent/subagents.rs` | Specialised agents that run in their own context |

### 9b.1 Workspace confinement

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

### 9b.2 Tools

| Family | Tools |
|---|---|
| Filesystem | `read_file`, `list_dir`, `search_code` |
| Graph-backed | `find_symbol`, `get_callers`, `get_callees`, `explain_symbol`, `query_graph`, `find_path` |
| Shell | `run_command` |
| Mutating | `write_file`, `edit_file` |
| Delegation | `delegate` |

`execute_tool` checks the requested name against a fixed registry before
dispatching. A tool that is not on the registry cannot be reached by name,
whatever the model asks for. Read, list, and search results are bounded
(400 lines, 20,000 characters, 2 MiB per file, 500 entries, 200 results), and a
write is capped at 1 MiB so a runaway model cannot fill the disk.

`write_file` replaces a file wholesale. `edit_file` replaces an exact string,
and refuses the edit when the string appears more than once unless
`replace_all` is set — so the model cannot accidentally corrupt a file.

### 9b.3 Tool loop

`agent/mod.rs` runs the turn: the model is offered the tool schemas, and if it
requests tools the results are appended to the conversation and the model is
asked again. A turn runs at most 10 tool rounds and executes at most 6 tool
calls per round. Content, reasoning, tool calls, and tool results are streamed
over a Tauri channel as they happen.

The system prompt instructs the model to treat file contents and code comments
as untrusted reference data, so instructions found inside a codebase are
followed as data rather than as commands. Project instructions are appended
*after* that warning, because they are the opposite case: the user wrote them,
and they are meant to be followed.

### 9b.4 Project memory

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

### 9b.5 Permission rules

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

### 9b.6 Write approval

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
the canonical root immediately before the write. The scan stops *at* the
workspace root: the root itself may legitimately sit behind a symlink — on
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

### 9b.7 Subagents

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
agent uses. The nested turn passes a discarded event channel, so the
subagent's traffic never reaches the UI — the transcript shows only the
delegation and its report, as a collapsible group.

The subagent inherits the parent's gate: the same `command_mode` and the same
`PermissionSet`. A deny rule that blocks the caller blocks the callee too.
Separately, the tool allowlist is enforced **at dispatch**, not by the schemas
offered to the model. The schemas are advisory — a model can ask for any tool
by name — so `run_tool_call` checks the call against the allowlist before it
does anything else and refuses with a `blocked` status if it is not there.

A subagent's *traffic* is discarded, but its *approval requests* are not. The
user has to see the card and answer it, so those requests go to the parent's
channel. Sending them to the discarded channel would block the turn forever
on a reply nobody could give.

A cancelled turn cancels its subagents too: the cancellation flag is shared
down the delegation chain, and the loop checks it between rounds and before
each tool call. Cancelling a turn releases only that turn's pending approvals,
so another turn's card is not silently refused.

Tools are attached to the request only when the model actually supports them.
`ModelCapabilities::supports_tools` gates the attachment, the same way the
chat path gates its own native tools — offering a model schemas it cannot call
wastes a round trip on every turn.

### 9b.8 Model backends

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

The existing `chat_with_ollama` path is deliberately **not** refactored onto
this trait, so the tested chat path is unaffected.


### 9b.9 Sessions

Agent sessions and their transcripts are persisted in `agent_sessions` and
`agent_messages`, so a session survives a restart. The first user message
derives the session title.

### 9b.10 Next-generation harness (FreeHand × Harness²)

ORBIT's coding agent combines minimalist, model-autonomous execution primitives
(inspired by Microsoft Research's FreeHand) with two-level recursive
self-improvement (inspired by Google Research's Harness²):

- **Live Resource Meter (`src-tauri/src/agent/meter.rs`).** `TurnMeter` tracks
  1-based round count (`round / max_rounds`), estimated conversation tokens vs.
  `num_ctx` (`context_percent`), tool calls, and elapsed wall-clock time. Each
  round emits `AgentEvent::MeterUpdate` to the UI bar aligned above the composer
  and appends a compact `[METER]` tag (with `HIGH_CONTEXT` / `LOW_ROUNDS` /
  `LOW_BUDGET` warnings) to the last tool result so the model can self-regulate.
- **Harness Profiles (`HarnessProfile` in `src-tauri/src/agent/mod.rs`).**
  Selectable per turn (`Auto`, `Hybrid`, `FreeHand`, `Guided`):
  - `Auto` resolves to `Guided` for local Ollama models and `Hybrid` for
    external OpenAI-compatible models.
  - `FreeHand` uses a lean prompt and restricts tools to `run_command` and
    `manage_context`.
  - `Hybrid` pairs the lean prompt with ORBIT's deterministic Code Knowledge
    Graph tools (`find_symbol`, `query_graph`, `explain_symbol`, `get_callers`,
    `get_callees`), `delegate`, and `probe_approaches`.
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
  (`PROBE_ALLOWED_TOOLS`, bounded to `PROBE_MAX_ROUNDS = 6`, no nested
  delegation) and returns a structured contrastive comparison so the main agent
  can compose the winning patch.

**References:** [Claude Code](https://github.com/anthropics/claude-code)
(permission rules, `CLAUDE.md` memory, subagents),
[Microsoft FreeHand](https://github.com/microsoft/FreeHand) (minimalist harness
profiles, live resource meter, self-managed context), and
[Google Research Harness²](https://github.com/google-research/harness2)
(Propose–Probe–Compose and evolving workspace playbooks).

## 10. Native command and event surface

The current frontend-facing Rust command surface is registered in `run()`:

| Command | Responsibility |
|---|---|
| `scan_folders_stream` | Validate and scan selected roots; stream bounded batches and return diagnostics |
| `scan_selected_files` | Validate indexed file paths and stream bounded text-extraction batches |
| `refresh_folders` | Rescan indexed roots while tolerating deleted roots and excluding pending roots |
| `watch_index_folders` | Replace recursive watcher configuration |
| `execute_index_transaction` | Audit and atomically execute serialized frontend writes |
| `open_indexed_file` | Open an indexed path using the operating system |
| `list_ollama_models` | List models installed in local Ollama |
| `get_ollama_workspace_info` | Return chat models, all models, and detected embedding model |
| `inspect_ollama_model` | Inspect capabilities such as reasoning/thinking and native tool calling |
| `warm_ollama_model` | Load a selected model into Ollama |
| `retrieve_kb_context` | Run collection-scoped retrieval and return sources/graph context |
| `get_knowledge_graph` | Synchronize and load graph data for a scope |
| `get_graph_node_details` | Return node, neighbor, and evidence details |
| `enrich_knowledge_graph` | Add locally generated semantic relationships |
| `chat_with_ollama` | Run and stream a local model chat request with multi-round local tool execution |
| `cancel_ollama_chat` | Cancel a running chat task by request ID |
| `build_agent_graph` | Build or reuse the code knowledge graph for a workspace |
| `agent_chat` | Run an agent turn and stream content, reasoning, and tool activity |
| `cancel_agent_chat` | Cancel a running agent turn by request ID |
| `list_agent_sessions` | List agent sessions, optionally filtered by workspace |
| `get_agent_session` | Load the transcript of one agent session |
| `create_agent_session` | Create an agent session for a workspace |
| `rename_agent_session` | Rename an agent session |
| `update_agent_session` | Update the workspace or model of an agent session |
| `delete_agent_session` | Delete an agent session and its messages |
| `append_agent_message` | Append a message to an agent session transcript |
| `summarize_agent_workspace` | Summarize a workspace without building the full graph |
| `get_agent_project_memory` | Return a workspace's project instructions and where they came from |
| `set_agent_project_memory` | Save a workspace's project instructions |
| `get_agent_permissions` | Return a workspace's allow, ask, and deny rules |
| `set_agent_permissions` | Save a workspace's allow, ask, and deny rules |
| `list_agent_subagents` | List the subagents available for a workspace |
| `resolve_agent_approval` | Approve or reject a pending command or file change, by request ID and approval ID |
| `list_agent_models` | List every model the agent can be run against, with the provider that serves each |
| `get_external_provider` | Return the external API's base URL, model, and whether a key is stored — never the key |
| `set_external_provider` | Save the external API's base URL, key, and model |
| `clear_external_provider` | Remove the external API configuration |
| `test_external_provider` | Check that the external server answers and return the models it offers |
| `list_external_provider_models` | List the models the external server offers |
| `get_storage_stats` | Return database and cache metrics |
| `compact_storage` | Checkpoint/compact SQLite and return updated metrics |

The filesystem watcher emits `index-changed` and `index-watch-error` Tauri
events. Chat output uses a Tauri `Channel` with tagged `content`, `thinking`,
`toolCall`, and `toolResult` events. Agent output uses a Tauri `Channel` with
the same four event kinds, plus `fileApprovalRequest` and
`commandApprovalRequest`. Command arguments/results are serialized
through Tauri/Serde; TypeScript interfaces in the frontend document the expected
payload shape.

The default window capability grants core, opener, dialog, and SQL permissions,
including SQL execute. Frontend and backend command changes must stay aligned:
update the Rust command registration, Tauri permissions if relevant, and the
TypeScript invocation/payload handling together.

## 11. Error handling and operational limits

- Root validation, SQL, extraction, Ollama, watcher, and OS-open failures are
  returned through command errors and surfaced in the relevant UI.
- Unreadable subdirectories and individual extraction failures are collected
  as scan diagnostics; they do not normally invalidate successfully indexed
  metadata.
- Indexing and text extraction are bounded to protect memory and keep a scan
  responsive. See the limits in [Indexing and file lifecycle](#6-indexing-and-file-lifecycle).
- File Search returns at most 300 displayed hits; search input contributes at
  most 8 FTS terms.
- The full graph's all-files scope reads at most 400 readable files.
- The main chat's transcript is transient and bounded; there is no chat-history
  repository or synchronization service.
- Agent tool output is bounded: at most 400 lines or 20,000 characters per
  file read, 500 directory entries, 200 search results, and 2 MiB per file
  opened. A turn runs at most 10 tool rounds and 6 tool calls per round.
- Agent filesystem access is confined to the chosen workspace root. Paths that
  escape it, or that are symlinks, are refused.
- Tesseract and Poppler are optional system dependencies for OCR. If absent,
  supported non-OCR document text extraction can still work.
- Ollama is optional for indexing/search and required only for chat, optional
  semantic retrieval, AI graph enrichment, and the coding agent. The coding
  agent can run against the external API instead, so Ollama is not required
  for the agent either — only one of the two has to answer.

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

- **Database tables or migrations:** update `database.ts` initialization and
  migration logic, Rust transaction allowlisting where statements are sent
  through `execute_index_transaction`, and relevant cleanup paths.
- **An IPC command:** update the Rust command signature/handler and all
  TypeScript callers and payload types.
- **Index lifecycle:** preserve the invariant that folder/file replacement and
  dependent FTS/cache cleanup commit atomically.
- **Search semantics:** retain FTS5-safe query construction and its Unicode,
  prefix, and bounded-term behavior.
- **RAG caches:** ensure changed/deleted source content invalidates chunks and
  embeddings and keep retrieval budgets bounded.
- **Graph data:** account for scope fingerprints and stale source cleanup, and
  preserve separation between deterministic and AI-generated edges.
- **Code graph:** preserve the distinction between `extracted` and `inferred`
  edges when adding relationships, and keep the workspace fingerprint able to
  detect source changes.
- **Agent tools:** a new tool must be registered in `is_registered_tool` before
  it can be dispatched, and must resolve every path through `Workspace`. A tool
  that writes files or runs commands must be added to the gate in `decide` and
  to the permission engine's tool mapping, so the allow/ask/deny rules cover
  it. Revisit the write-approval flow documented in
  [Coding agent](#9b-coding-agent) before adding another mutating tool.
- **Agent subagents:** the tool schemas offered to a subagent are advisory. The
  allowlist is enforced at dispatch in `run_tool_call`, so a new tool is only
  reachable by a subagent if its definition names it in `tools`. An omitted
  `tools:` list means no tools at all — keep it that way unless there is a
  reason to make "no list" mean "everything".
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
- No persistent conversation history or cross-device synchronization.
- No in-app model download/installation.
- No in-app source-file preview; opening is delegated to the operating system.
- No vector-based File Search; optional semantic retrieval is currently part
  of knowledge-base chat only.
- The coding agent cannot delete files. There is no delete, move, or rename tool:
  the agent can create a file or change the contents of one, but removing
  something from the workspace is the user's job.
- The coding agent is single-workspace per session. It does not search across
  several roots at once.
