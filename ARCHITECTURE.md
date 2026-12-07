# ORBIT Architecture

## 1. Purpose and scope

This document describes the architecture implemented by the current ORBIT
desktop application. It is intended for contributors changing the frontend,
Rust backend, persistence model, indexing pipeline, local AI integration, or
packaging.

ORBIT is a single-user, local-first desktop application. Its UI is a React
application hosted in a Tauri 2 webview; native file operations, document
extraction, file watching, Ollama HTTP calls, and selected SQLite operations
run in Rust. Indexed file metadata, extracted text, knowledge-base membership,
retrieval caches, and graph data are stored in one local SQLite database.
Original source files remain at their existing paths.

The architecture below reflects current behavior, not a future-state design.
In particular, chat transcripts are held in frontend memory for the active
application session and are not persisted.

## 2. System context

```mermaid
flowchart LR
    User --> UI["React UI in Tauri webview"]
    UI -->|Tauri invoke / events| Native["Rust Tauri backend"]
    UI -->|Tauri SQL plugin| DB[("orbit.db")]
    Native -->|shared SQLite pool| DB
    Native --> FS["User-selected folders and files"]
    Native -->|HTTP over loopback| Ollama["Ollama at 127.0.0.1:11434"]
    Native -->|OS open handler| DefaultApp["System-default file application"]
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
| Document parsing | Rust parsers for PDF, OOXML Office documents, RTF, plain text, and source files |
| OCR | External Tesseract; scanned-PDF rasterization also needs Poppler |
| Filesystem watching | Rust `notify` crate |
| Graph rendering | Custom force simulation and canvas renderer in React |

Important source areas:

```text
src/
  main.tsx                    React root
  App.tsx                     Navigation, file index/search, settings, watcher coordination
  ChatPage.tsx                Ollama model selection, KB chat, streamed transcript UI
  KnowledgeBasePage.tsx       Collection management and embedded graph
  GraphPage.tsx               Graph explorer, filtering, enrichment, node inspection
  components/GraphCanvas.tsx  Canvas rendering, force layout, pan/zoom, selection
  lib/database.ts             SQLite schema, migrations, queries, serialized write API
  lib/searchQuery.ts          Safe bounded FTS5 query builder
  lib/chatIntent.ts           Knowledge-base overview intent detection
  lib/fileTree.ts             Indexed paths to a display tree
src-tauri/
  src/main.rs                 Native executable entry point
  src/lib.rs                  Tauri commands, scanner, watcher, Ollama tool loop, storage
  src/extraction.rs           Local document text extraction and OCR
  src/rag.rs                  Chunking, lexical/semantic retrieval, context assembly
  src/graph.rs                Concept graph generation and graph-assisted retrieval
  src/tools.rs                Local tool definitions, exact rational/scientific math, unit/time/KB tools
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
| `get_storage_stats` | Return database and cache metrics |
| `compact_storage` | Checkpoint/compact SQLite and return updated metrics |

The filesystem watcher emits `index-changed` and `index-watch-error` Tauri
events. Chat output uses a Tauri `Channel` with tagged `content`, `thinking`,
`toolCall`, and `toolResult` events. Command arguments/results are serialized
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
- Tesseract and Poppler are optional system dependencies for OCR. If absent,
  supported non-OCR document text extraction can still work.
- Ollama is optional for indexing/search and required only for chat, optional
  semantic retrieval, and AI graph enrichment.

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
- **Local AI networking:** keep requests scoped to the local Ollama service;
  no cloud inference path is part of the current design.

## 13. Current architectural non-goals

- No account, server-side API, cloud model provider, or telemetry pipeline.
- No external database service or Docker dependency.
- No persistent conversation history or cross-device synchronization.
- No in-app model download/installation.
- No in-app source-file preview; opening is delegated to the operating system.
- No vector-based File Search; optional semantic retrieval is currently part
  of knowledge-base chat only.
