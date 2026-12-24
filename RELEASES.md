# Releases

All notable changes and features in **ORBIT** are documented in this file.

> **Note:** Earlier preview versions (`v0.0.1` – `v0.1.4`) did not have dedicated release notes. `v0.1.5` serves as the first documented baseline and summarizes all features shipped in ORBIT to date.

---

## v0.4.1

### Highlights
- **Human-Like Codebase Orientation (`orientation.rs`)**: Added a zero-LLM Turn-1 **Workspace Mental Map** injected into the system prompt before the first tool call — detecting stack & routing conventions (Next.js App/Pages Router, SvelteKit, Nuxt, Astro, Vite, Tauri, Cargo, Python, Go), package manager & scripts, a compact depth-2 layout, and key routes/entrypoints.
- **`Cmd+P`-Style File Finder & `/tmp` Probe Guardrail (`tools.rs`)**: Added `find_files` (with aliases `glob`, `file_search`, `find_file`) using `rg --files` with a pure-Rust fallback and IDE-style ranking that prioritizes route folders (`app/<route>/page.tsx`), plus a soft guardrail in structured modes (`Guided`/`Hybrid`) that blocks throwaway `/tmp` probe scripts and redirects to structured file/graph tools.
- **Future-Proof Frontier Auto-Detection & 3-Tier `Auto` Profile Routing (`mod.rs`, `thinking.rs`, `openai.rs`)**: Upgraded `HarnessProfile::Auto` (`resolve_auto`) so local Ollama models use `Guided`, everyday page/feature edits use `Hybrid` (with the full IDE + Code Graph toolset), and `FreeHand` activates automatically only for complex, large-scope tasks (`is_complex_big_task`) on detected frontier models (`is_frontier_model`, combining version-agnostic family matching with live `/v1/models` reasoning & context-window metadata).
- **Inline Commit Message Generator (`VersionPanel.tsx`)**: Added a compact `Sparkles` button tucked inside the right edge of the commit message input to generate conventional commit messages from staged (or working tree) changes.
- **External Provider Refresh Controls (`ExternalApiSettings.tsx`)**: Added an aligned **Refresh all** button in the provider header bar and per-provider model refresh buttons in each provider row.
- **Per-Session Message Queue & Concurrent Sessions (`HarnessConsole.tsx`, `Composer.tsx`)**: Queue follow-up messages while a session is still generating (with a live queue list and one-click removal above the composer, auto-sending once the current reply finishes), and send messages freely on other sessions with isolated per-session streaming buffers so concurrent sessions never interrupt or leak into each other.
- **Code Mode Web Search (Default On) (`Composer.tsx`, `HarnessConsole.tsx`, `tools.rs`, `mod.rs`)**: Added the Web toggle (`web_search` + `fetch_url`) to Code mode, enabled by default in Code mode and independent of Chat mode's toggle.
- **Upgraded Web Search & Markdown URL Reader (`web.rs`, `mod.rs`, `commands.rs`)**: Replaced the single DuckDuckGo scraper with a shared connection-pooled client, redirect-safe SSRF validation, DuckDuckGo HTML → Lite fallback, `recency` (`day | week | month | year`) and `domains` (`site:`) filters, parallel top-2 excerpt pre-fetching (`include_excerpts`), live UTC date injection (`YYYY-MM-DD`), and structure-preserving HTML-to-Markdown extraction (headings, lists, fenced `<pre><code>` blocks, JSON pretty-printing, and `offset` pagination). Fixed Chat mode so both `web_search` and `fetch_url` stay enabled whenever the Web toggle is ON.
- **Settings & Chat UX Polish (`McpSection.tsx`, `HarnessConsole.tsx`, `mod.rs`)**: Collapsed the added MCP servers list by default behind a `Show/Hide added servers` toggle, fixed auto-scrolling to the bottom of the transcript on Enter when scrolled up, and tightened Chat-mode MCP tool matching to stop unrelated MCP servers from firing on casual chat messages.

---

## v0.4.0

### Highlights
- **Managed Local Colibri MoE Runtime**: Integrated Colibri as a first-class managed local provider (`colibri`) alongside Ollama, with singleton SQLite configuration (`colibri_settings`), background auto-start, graceful shutdown on window close/exit, and OpenAI-compatible local endpoint probing (`src-tauri/src/colibri.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/db.rs`).
- **Colibri Settings, Installer & Diagnostics**: Added **Settings → Colibri** (`ColibriSection.tsx`) for one-click runtime installation (with safe tar.gz/zip extraction and progress events), model container scanning, port/context/cache configuration, server start/stop controls, and doctor diagnostics.
- **Per-Turn Local Model Options & Tool-Schema Meter**: Added `LocalModelOptions` (`temperature`, `contextLength` for Ollama overrides, `maxOutputTokens`, `keepAlive`) wired into the composer and backend `ChatRequest`, and extended `MeterSnapshot` with `toolSchemaTokens` so the `ResourceMeter` surfaces tool-schema context overhead.
- **Workspace Rail & Model Grouping**: Updated the `WorkspaceRail` runtime pill to include Colibri readiness status, grouped Colibri models under `"Colibri (Local MoE)"`, and tagged Colibri models with `· Local` on the empty-console readiness badge.
- **Cross-Platform CLI-First Core (Freehand)**: Added `src-tauri/src/agent/freehand.rs` with zero-overhead `PATH` probing (`probe_host_cli_env()`) for macOS, Linux, and Windows (`bash`/`sh`/`powershell`, `rg`, `fd`, `grep`, `find`, `git`, `python3`, `python`, `node`, `cargo`, `pdftotext`), model-controlled `timeout_s` clamping, editable `transcript.json` sync (`TranscriptStore`), and factual resource meter formatting. Appended the 1-line environment capability summary directly into `run_loop` system prompts when tools are enabled.
- **Harness² Core Validator & Experience Reflector**: Added `src-tauri/src/agent/harness2.rs` implementing the pre-rollout 8-component tree validator gate (skill trigger lines, template brace rejection, missing script checks) and the `Experience Reflector` attribution parser (`helped | hurt | no observed effect | confounded`). Connected `record_reflector_output()` to `playbook.rs` so only non-confounded transferable lessons are proposed into `agent_playbook_entries`.
- **Automatic Evolution Primitives (AlphaEvolve Core)**: Added `evolve_runs`, `evolve_candidates`, and `evolve_meta_prompts` tables in `db.rs` and `src-tauri/src/agent/evolve.rs` with `EVOLVE-BLOCK` marker extraction, `SEARCH/REPLACE` diff application, JSON scalar metric parsing, island-based parent/inspiration sampling, auto-detected project evaluators (`detect_project_eval_command()`), and `should_trigger_auto_evolve()`. Kept evolution integrated in the core with no manual Evolve tab.
- **Large PDF Crash Prevention**: Hardened `extract_pdf()` in `extraction.rs` to prefer out-of-process Poppler `pdftotext` when available, cap in-process `pdf_extract` fallback at `32 MiB` (`MAX_IN_PROCESS_PDF_BYTES`), and wrap it in `std::panic::catch_unwind` so large or malformed PDFs return clean errors instead of crashing in Chat or Code mode.
- **Smarter Large Codebase Handling**: Raised `MAX_GRAPH_FILE_BYTES` in `code_graph/mod.rs` from `2 MiB` to `8 MiB` for real source files, adding a fast `4 KiB` header sniff (`is_likely_minified_or_generated()`) above `2 MiB` to skip minified bundles (`.min.js`, `.bundle.js`, long average lines) and generated files (`@generated`, `DO NOT EDIT`).
- **Lean Tool-Schema Overhead & MCP Filtering**: Added session-static tool pruning in `agent/mod.rs` (`generate_document` gated by doc/export keywords, 6 Code Graph tools skipped when `graph.is_none()`, `read_skill` skipped when no skills exist), trimmed `HarnessProfile::Hybrid` from 21 tools to 11 core tools, and filtered MCP tools by query (capped at 4) in Code mode as well as Chat mode—dramatically cutting per-turn prompt/schema tokens while preserving prompt caching.
- **Refined Auto Think & Auto Mode Choosing**: Added a trivial-confirmation fast path (`"go"`, `"ok"`, `"yes"`, `"continue"`, etc. → `Off`) and lowered the `has_tools` + code-intent bump from `+2` to `+1` in `thinking.rs`. Added `HarnessProfile::resolve_for_model()` so `Auto` routes `ollama` → `Guided`, frontier reasoning models (`opus`, `gpt-5`, `gpt-6`, `o3`, `o4`, `gemini-2.5-pro`, `gemini-3`, `deepseek-r1`) → `FreeHand`, and other providers → `Hybrid`.

---

## v0.3.4

### Highlights
- **PDF Word/Character Spacing Fix**: Coalesced adjacent same-style text runs in `draw_nodes_pdf` and replaced coarse character-width buckets with exact Standard 14 Type1 AFM advance widths for Helvetica and Helvetica-Bold in `math_render.rs`, eliminating colliding words and uneven spacing in generated PDFs.
- **Multi-Window & Native Menu Bar**: Added a native application menu bar (`File → New Window` / `Cmd+N`, `File → Open Folder...` / `Cmd+O`, `Close Window`, plus standard `Edit` and macOS app menus) backed by `open_new_window` and the `menu:open-folder` event listener.
- **Live Memory Availability on `ResourceMeter`**: Added `get_system_memory` to report Unified memory (Apple Silicon), VRAM (`nvidia-smi`), or RAM (Intel Mac / Linux) and display live free memory on the resource meter every 5 seconds.
- **Context-Aware Right-Click Menu**: Replaced the default browser context menu (removing *Inspect Element* and *Reload*) with a custom Orbit `ContextMenu` supporting context-specific actions for editable inputs, selected text, dialogs, and sidebar sessions (*Open*, *Rename*/*Restore*, *Archive*, *Delete*), with macOS WKWebView right-click word-selection suppression.
- **Document Artifact Support**: Extended `src/lib/artifacts.ts` with `"document"` artifact kind, optional `filePath`, and `extractDocumentArtifacts` for generated PDF/DOCX/PPTX/XLSX tool calls.

---

## v0.3.3

### Highlights
- **Pure-Rust Designer Document Generation (`generate_document`)**: Added native offline generation for **PDF (`.pdf`), Word (`.docx`), PowerPoint (`.pptx`), and Excel (`.xlsx`)** with zero external runtime dependencies (no Python, Pandoc, or LibreOffice). Includes 6 curated visual themes (`modern`, `executive`, `editorial`, `dark`, `forest`, `minimal`) plus custom hex `accent_color` overrides:
  - **PDF & DOCX**: Optional full-bleed cover pages (`cover_page`), 2–4 column KPI metric summary cards (`metrics`), Markdown callout boxes (`> [!NOTE]`, `> [!TIP]`, `> [!IMPORTANT]`, `> [!WARNING]`, quotes), native vector LaTeX math (`$...$` inline & `$$...$$` display equation cards with stacked `\frac`, `\sqrt`, `\ce{...}` chemistry, true superscripts/subscripts, Greek `/Symbol` glyphs, and vector arrows/equilibrium harpoons `⇌`), theme-colored zebra-striped tables, fenced code blocks, running headers/footers, and `letter`/`a4` + `portrait`/`landscape` page setup.
  - **PowerPoint (`.pptx`)**: 16:9 widescreen decks with 6 layouts (`cover`, `section`, `content`, `two_column`, `metrics`, `quote`), speaker notes, and automatic Markdown-to-slides fallback.
  - **Excel (`.xlsx`)**: Multi-sheet workbooks with merged title/subtitle banners, theme-colored headers, frozen header panes, auto-filters, zebra striping, automatic currency (`$#,##0.00`) & percentage (`0.0%`) formatting, formulas (`=SUM(...)`), styled Total/Summary rows, and Markdown table/CSV fallback.
- **Direct Document Reading via `read_file` & Enhanced Extraction**: Upgraded `read_file` to natively extract and paginate **`.pdf`, `.docx`, `.pptx`, `.xlsx`, and `.rtf`** files (up to `MAX_DOCUMENT_BYTES`) with line numbers and format metadata in both **Code** and workspace-attached **Chat** modes, offloaded to `spawn_blocking`. Enhanced `extraction.rs` to also extract PowerPoint speaker notes (`ppt/notesSlides/notesSlide*.xml`) and real Excel worksheet tab names (`xl/workbook.xml`).
- **Chat & Code Mode Tooling & Permission Parity**: Exposed `read_file`, `generate_document` (with `create_document`/`export_document` aliases), and `doc_toc`/`doc_search`/`doc_read_range` cleanly in Chat mode allowlists when a workspace is attached, wired `generate_document` into `HarnessProfile::Hybrid`, workspace symlink/containment guards, approval gating, permission rules, and console UI mutation refresh.

---

## v0.3.2

### Highlights
- **Reliable MCP STDIO Spawning & Schema Compatibility**: Enriched MCP stdio subprocess `PATH` resolution using the user's login shell plus common user/Homebrew/runtime binary directories (`~/.local/bin`, `~/.cargo/bin`, `/opt/homebrew/bin`, `~/.nvm`, etc.), resolving commands like `uv`, `uvx`, and `npx` when launched from a bundled GUI app and expanding `~/` paths. Added `sanitize_tool_schema` (inlining `$ref`/`$defs`, flattening Pydantic `anyOf`/`oneOf`/`allOf` nullables, stripping unsupported keywords, and ensuring valid `properties`/`items`) and capped exposed `mcp__<server>__<tool>` names at 64 characters to prevent `400 Bad Request` rejections from strict OpenAI-compatible providers.
- **Multi-Skill Composer & `/` Anywhere in Chat**: Upgraded the composer to support attaching multiple skills per message as wrapping chips (with individual remove buttons, Backspace-to-remove, and multi-skill copy/paste/undo restoration) and enabled `/` autocomplete anywhere in the prompt (at start or after whitespace, based on caret position, ignoring paths/URLs) in both **Code** and **Chat** modes. Updated backend skill matching (`match_slash_skills`) to detect and inject all enabled `/<skill>` tokens anywhere in the user's message.
- **OpenAI-Compatible System Message Normalization & Session Checkpoints**: Updated `to_openai_messages` to fold mid-conversation and trailing `role: "system"` messages (invoked skills, todos, retry/repeat nudges) into a single leading `system` message for strict OpenAI-compatible APIs. Cleared in-memory turn checkpoints on session delete, archive, and undo/retry, tagged local Ollama models with `· Local` on the empty-console readiness badge, and added a release-workflow step (`finalize-updater-json`) to rewrite `latest.json` updater URLs to direct download links.

---

## v0.3.1

### Highlights
- **Faster Agent Loop & Hybrid File Tools**: Restored dedicated `read_file`, `edit_file`, `write_file`, `list_dir`, `search_code`, `search_workspace`, and `find_path` tools in `HarnessProfile::Hybrid` so external frontier models get diff-first editing and undo instead of shell workarounds. Raised per-round tool limits (`16` calls/round), executed contiguous read-only tool calls concurrently, captured `initial_git_diff` lazily (syncing once per round), upgraded `search_code` to use `rg` (`.gitignore`-aware with `regex` and `case_insensitive` options, plus a 10,000-file fallback walker), raised `read_file` caps (`800` lines / `40,000` chars), and added batch `items` support to `todo_add`.
- **Live Multi-Agent & Parallel Probe Visibility**: Upgraded `probe_approaches` to execute 2–3 read-only strategy probes concurrently in parallel and replaced discarded child channels in both `delegate` and `probe_approaches` with live `AgentEvent::SubagentProgress` forwarding. Added side-by-side **Parallel Strategy Probe** and **Specialist** lane cards (`MultiAgentLaneCard`) that stream live tool steps and persist lane snapshots across reloads, plus a unified readiness status strip on empty Chat and Code consoles.
- **Adaptive Error Recovery & Persistent Turn Errors**: Added structured recovery hints on non-rejected tool errors and a strategy-switch nudge after 2 consecutive error rounds so the agent finds working alternatives instead of repeating broken calls. Persisted turn-level errors to SQLite (`role = "error"`) so error banners remain visible after closing and reopening ORBIT while being excluded from future LLM prompts.
- **Agent Skills Hardening**: Added support for multiline YAML block scalars (`|`, `>`) and indented YAML lists in `SKILL.md` frontmatter, pasted GitHub browser URLs (`/tree/<branch>/...` and `/blob/<branch>/...`), underscore skill names, YAML-safe description quoting on creation, symlink/build-dir skipping during folder imports, and enabled-skill hints on unknown `read_skill` lookups.

---

## v0.3.0

### Highlights
- **Model Context Protocol (MCP) & `.mcpb` Bundle Support**: Built a native Rust MCP client & connection manager supporting both local **stdio** subprocesses (JSON-RPC 2.0 over stdin/stdout with working directory & `stderr` diagnostics) and remote **Streamable HTTP / SSE** servers. Automatically discovers `~/.orbit/mcp.json` (global), `<ws>/.mcp.json` (Claude Code compatibility), and `<ws>/.orbit/mcp.json`, exposes enabled server tools as `mcp__<server>__<tool>` in both **Code** and tool-enabled **Chat** turns, and adds **Settings → MCP** with one-click `.mcpb` / `.dxt` bundle unpacking & variable resolution (`${__dirname}`, `${user_config.<key>}`).
- **Built-In Git & Split `Version` Inspector Tab**: Renamed the Inspector's **Changes** tab to **Version** with a dedicated **60% / 40%** dual-scroll split layout. The top pane provides full Git working-tree management (clickable branch switcher & `+` new branch creation, ahead/behind indicators, Pull/Push/Refresh, stage/unstage/discard, click-to-preview inline file diffs, Commit box, and one-click `Initialize Git` for non-repo folders). The bottom pane toggles cleanly between recent **Commits** (`git log`) and pending **Approvals** (auto-focusing Approvals whenever an approval arrives).

---

## v0.2.10

### Highlights
- **Live Split-Screen Artifacts**: Assistant messages containing HTML, SVG, Mermaid diagrams, substantial Markdown, or substantial code blocks now render inline clickable Artifact cards that open a dedicated split-screen **Artifact** canvas with live interactive preview / line-numbered code toggle, copy, and file download. Opening an artifact automatically collapses the right-hand Inspector drawer (and vice versa) to keep the workspace uncluttered.
- **Resilient Autopilot & OpenAI-Compatible Streaming**: Fixed premature `error decoding response body` stream drops by stopping SSE reads immediately on `[DONE]`, switching to line-by-line CRLF-safe SSE parsing, adding `Accept: text/event-stream` / `Cache-Control: no-cache` headers and TCP keep-alive, and surfacing full underlying error causes. Expanded the agent loop's transient-error classifier and added mid-stream drop recovery (up to 4 retries with cancellable exponential backoff, preserving partial text so Autopilot continues seamlessly instead of aborting).
- **Skill Badges, Undo & Copy/Paste Ergonomics**: Undoing a user message now restores invoked skills and file/image attachments as composer badges instead of plain text or empty state. Installing, importing, creating, toggling, or removing a skill in Settings automatically refreshes the composer's `/` skill picker in real time, and copying/pasting `/<skill-name> <task>` preserves the skill badge identity.
- **Minimal Update Banner & Release Tag Links**: Replaced inline full release notes in both the update banner and the Settings **Updates** section with a compact layout and a direct `Release notes ↗` link to the corresponding GitHub release tag.

---

## v0.2.9

### Highlights
- **Low-End Device Performance Pass**: Eliminated 60fps streaming lag and end-of-turn freezes by stabilizing `MessageItem` callbacks and `toolCalls` references, splitting streaming Markdown into a fence-aware stable prefix + growing tail, reconciling reloaded transcripts by message identity, coalescing scroll reads/writes into a single animation frame, batching Rust stream events every 16ms, and replacing JSON string-allocating token estimates with a byte-exact allocation-free walker. Offloaded workspace indexing, text extraction, git diff capture, and blocking filesystem/command tools to `spawn_blocking`, batched indexing writes into 64-file transactions, capped `run_command` capture buffers, cached external provider clients by config fingerprint, and split KaTeX into its own bundle chunk.
- **Chat Mode Web Access (`Web` Toggle)**: Added an opt-in **Web** toggle button in Chat mode (next to **Strict folder**) that enables `web_search` (DuckDuckGo search) and `fetch_url` (public HTTP/HTTPS page text extraction with SSRF protection) so Chat sessions can look up live information when needed while staying offline by default.
- **Skills Autocomplete Badge & Collapsible Settings**: Enabled skills now appear in `/` autocomplete and convert into a removable skill badge above the composer, and installed skills in **Settings** sit inside a full-row expandable disclosure.
- **Vision-Aware `read_file` for Images**: Reading an image file with `read_file` now automatically routes through `read_image` (up to 8 MiB, downscaled to max 1568px JPEG q82) and passes it to vision-capable models.
- **Code-Mode Todos & Console Polish**: Enabled persistent session todo tools (`todo_list`, `todo_add`, `todo_update`) in Code mode alongside Chat mode, collapsed the **Edited files** box by default, added a smooth neutral shining tool-activity status next to `Working for …`, and kept the ORBIT sidebar header undimmed on the Settings page.

---

## v0.2.8

### Highlights
- **Claude-Compatible Agent Skills**: Discover skills from user and workspace skill folders, manage their enabled state, install/import or create skills, and expose instructions progressively through `read_skill` or `/<skill-name>` invocation.
- **Tool Alias Compatibility & Reliable Undo**: Normalize common tool aliases to canonical tool names while preserving Chat's tool allowlist; record canonical names so aliased file writes and edits remain available to undo and diff rendering.
- **Ollama Model Memory Controls**: Settings now reports which installed local models are loaded and lets users load or unload them. Ollama is managed separately from external API providers.
- **Settings & Sidebar Polish**: Added Agent Skills settings, improved Settings navigation behavior, and refined composer popup scrolling and provider/model management layouts.

---

## v0.2.7

### Highlights
- **Session File & Image Attachments**: Added a native multi-file attachment picker (paperclip button in both **Code** and **Chat** modes) and clipboard image paste to attach PDF, DOCX, PPTX, XLSX, RTF, Markdown, code, text, and image files directly to any session. Powered by ORBIT's built-in document extractor with SQLite persistence (`agent_messages.images`), compact filename chips on user bubbles (with preserved extensions), inline composer notices, and clean **Copy** / **Undo** behavior.
- **Reliable Shell Command Execution & Cancellation**: Fixed a bug where commands spawning backgrounded child processes (e.g. `cmd &`) could hang indefinitely waiting for stdout/stderr EOF and leave **Stop** stuck on `Stopping...`. Commands now run in their own Unix process group (`process_group(0)`), kill the full process tree on cancel/timeout, and use a bounded pipe-drain window.
- **Improved Vision Capability Detection**: OpenAI-compatible providers now read modality metadata (`architecture.input_modalities`, `architecture.modality`, `capabilities.vision`) directly from `/v1/models` alongside an expanded fallback list (`deepseek-v4`, `llama-4`, `kimi`, `glm-4v`, etc.).
- **Updater & Settings Polish**: Rendered release notes as Markdown on the Settings page (`react-markdown` + `remark-gfm`) and removed the sparkle icon from the updater banner.

---

## v0.2.6

### Highlights
- **Large-Document, Small-Model Reading (3B–4B Ready)**: Lifted extraction ceilings (`256 MiB` document limit, `16 MiB` text content, `100` OCR PDF pages), tightened RAG chunks (`600`/`850` chars), and added hierarchical navigation tools (`doc_toc`, `doc_search`, `doc_read_range`) so even 3B–4B models can read huge documents without overflowing context.
- **Metadata-First Indexing & Live Progress Bar**: Split workspace indexing into a fast metadata pass followed by non-blocking per-file content extraction (eliminating `database is locked` errors alongside a pool-wide 30s SQLite `busy_timeout`). Added a minimal live progress bar in the Summary tab, disabled the chatbox during metadata indexing, and added an **Index now / Later** prompt for files `>= 10 MB`.
- **Expanded Tree-Sitter Code Graph**: Added **Java**, **C**, **C++**, and **C#** grammars and AST symbol/call extraction alongside Rust, TypeScript/TSX, JavaScript, and Python.
- **Crash-Safe Generation & Mid-Stream Recovery**: Live in-flight draft checkpointing every 2s + on app close (`localStorage` → SQLite auto-recovery on reopen), partial-answer preservation on mid-stream errors with one-click **Retry / Continue**, and persistent `<HarnessConsole />` state across Settings and chat switches.
- **Workspace & Provider Ergonomics**: Independent **Code** and **Chat** workspace lists, OS folder drag-and-drop with full-window drop guide, automatic pruning of deleted OS folders, **General Chat** mode, and provider/model visibility checkboxes + drag-and-drop reordering in **Settings → Providers**.
- **UI Polish**: Integrated collapsible agent Todos into the **ResourceMeter** bar (expanding upward), softly pulsing filled message icon for active sessions, pill duration badge (`Working for` / `Worked for`), pinned **Add workspace folder…** button, and rounded dropdown scrollbars.

---

## v0.2.5

### Highlights
- **Sustained Long-Running Autopilot**: Raised the Autopilot tool-round budget (`MAX_AUTOPILOT_TOOL_ROUNDS = 500`) so autonomous sessions can sustain for hours, backed by automatic transient-error and rate-limit retries with exponential backoff (2s, 4s, 8s) and stuck-loop detection that nudges the agent to change strategy or mark a task `blocked` after 3 identical consecutive tool calls.
- **Persistent Session Todo Feature**: Added SQLite-backed session todos (`agent_todos`) with Tauri IPC commands (`list_todos`, `create_todo`, `update_todo`, `delete_todo`, `clear_completed_todos`), agent tools (`todo_list`, `todo_add`, `todo_update`), and a live `TodoPanel` UI. Active todos are automatically re-injected after context auto-compaction so the agent never loses track of remaining work during multi-hour runs.
- **Live Turn Duration Badge (`Working for` / `Worked for`)**: Added a pill badge directly to the right of the assistant **Copy** button showing live elapsed time (`Working for Xs`, formatted with hours, minutes, and seconds) while streaming and `Worked for ...` once finished. Turn durations (`duration_ms`) are persisted in SQLite (`agent_messages`) and backfilled from message timestamps for existing conversations.

---

## v0.2.4

### Highlights
- **Collapsible Edited Files Box in Code Mode**: Assistant turns that modify files now display a boxed **Edited files** summary directly above the **Copy** button, listing each edited file with `+added` / `-removed` line counts. Expanding any file reveals the color-coded edited lines with line numbers and clean line wrapping. Captures edits from `edit_file`, `write_file`, and shell-based `run_command` changes (via live `git diff HEAD` + untracked file tracking).
- **Dynamic Model Context Windows (No Hardcoding)**: Removed the hardcoded `16384` token context limit (`AGENT_NUM_CTX`). ORBIT now reads each model's actual context window from Ollama (`/api/show` `num_ctx` / `*.context_length`) and OpenAI-compatible `/models` endpoints, eliminating false "Low budget" warnings at the start of turns and showing accurate context percentages (or estimated tokens when a server doesn't report a limit).
- **One-Click Continue Button**: When a turn hits the per-round tool limit, a **Continue** button now appears directly beneath the message so you can resume with a single click.
- **Auto-Compact Enabled by Default**: Context auto-compaction now defaults to **On** for workspaces without an explicit saved policy.
- **Auto-Approved Evolving Playbook Lessons**: Newly extracted verified build/test lessons are now automatically activated so they take effect immediately, while still allowing you to **Dismiss** (reject) or delete any lesson later in **Inspector → Harness** (rejected lessons stay rejected on future turns).
- **Multi-Round Stream Spacing & UI Polish**: Automatically inserts a space when a new agent round's text would otherwise run directly into the previous round's punctuation (e.g. `.Let's do`), and adds breathing room below the assistant **Copy** button and model badge.

---

## v0.2.3

### Highlights
- **Hybrid RAG in Chat Mode (Embeddings + FTS5)**: Restored hybrid semantic + lexical retrieval for attached folders in Chat mode. ORBIT now auto-detects installed local Ollama embedding models (`nomic-embed`, `qwen3-embedding`, `bge-m3`, `mxbai-embed`, `snowflake-arctic-embed`, `embeddinggemma`, `all-minilm`, `granite-embedding`), caches L2-normalized chunk vectors in SQLite (`chat_chunk_embeddings`), and fuses vector cosine similarity with FTS5 BM25 via Reciprocal Rank Fusion (`RRF_K = 60`).
- **Heading-Aware Chunking & Incremental Sync**: Folder files are split into ~1,000-character overlapping chunks that preserve Markdown section headings (`chat_file_chunks` / `chat_file_chunks_fts`), tracked by a 64-bit FNV-1a content signature so unchanged files are never re-chunked or re-embedded.
- **Adjacent-Chunk Merging & Full-Context Mode**: Adjacent retrieved chunks from the same file are merged into continuous passages, and small folders (`<= 8` readable files and `<= 16,000` characters) automatically switch to `full-context` mode for complete recall. Gracefully falls back to lexical FTS5 when Ollama is offline or no embedding model is installed.

---

## v0.2.2

### Highlights
- **Folder-Backed RAG in Chat Mode**: When a folder is attached in Chat mode, ORBIT automatically ensures the folder's FTS5 index is built and retrieves relevant file excerpts before calling the model, injecting grounded context into the prompt.
- **Strict Folder Mode**: Added a **Strict folder** toggle in the Chat composer when a folder is attached, instructing the model to answer only from retrieved folder files and `search_workspace` results rather than outside knowledge.
- **Folder Overview Intent Detection**: High-level summary questions (e.g. *"summarize this folder"*, *"what's in these files"*) automatically trigger overview retrieval with a folder file manifest and representative excerpts.
- **Collapsible Source Citations**: Assistant answers in Chat mode now include a collapsed-by-default **Sources** disclosure (`N sources`) that expands into clickable file chips to open cited files directly.
- **Read-Only Chat Utility Tools**: Chat mode now exposes `calculate_math`, `convert_units`, and `get_current_datetime` (plus `search_workspace` when a folder is attached), keeping Chat mode safe and read-only.
- **LaTeX Math & HTML Disclosure Rendering**: Added `remark-math`, `rehype-katex`, and `rehype-raw` support in message Markdown — with centered `$$...$$` display math, `\[...\]` / `\(...\)` delimiter normalization, KaTeX fraction layout fixes, and styled `<details>` / `<summary>` blocks.
- **Full-Width Generated Text**: Removed the `78ch` cap on assistant prose so generated answers span the full width of the console column cleanly.

---

## v0.2.1

### Highlights
- **Chat and Code Keep Their Own Workspace**: The two modes are no longer sharing one folder. Chat can hold a folder of research notes while Code holds a codebase, and switching between them restores each one's folder — along with its file list, its `@` mentions, and its index/graph badge.
- **Picking a Folder Stays in Your Mode**: Choosing a folder in the sidebar used to kick you out of Chat and into Code. It now sets the folder for the mode you are in, and nothing else changes.
- **Sessions Remember the Mode They Were Created In**: A chat that lives in your code folder still opens in Chat. The rail's two lists are disjoint — the same folder under **CHATS** and under **SESSIONS** shows two different sets of conversations.
- **Chat Mode as a Research Workspace**: Chat is no longer a separate, tool-less world. Attach a folder in the sidebar and Chat gains the same tools, workspace memory, and document search as Code — under the same permission rules and the same diff approval. The Inspector's tabs follow the mode: Code keeps **Changes**, **Files**, and **Harness**; Chat gets **Summary**, **Files**, and **Search**.
- **Full-Text Workspace Search (FTS5)**: The Inspector's Search tab reads *inside* your documents, not just their names. SQLite FTS5 with `bm25()` relevance ranking, prefix matching, and accent folding — `cafe` finds `Café`, `doc` finds `document`. PDF, DOCX, XLSX, PPTX, and RTF are all indexed, with OCR for scanned pages.
- **`search_workspace` Agent Tool**: The model can now search the workspace itself instead of reading files one at a time. Ask it "what is in this folder about X?" and it goes and finds out.
- **Model Badge on Every Answer**: Each assistant answer carries a quiet badge on the right naming the model that produced it. The badge is persisted, so it is still there after a restart.
- **Self-Deciding Thinking Policy**: The Harness now decides for itself whether to ask a model to reason, and how hard — **Auto** classifies each turn's request and picks a reasoning level (`Off` / `Low` / `Medium` / `High`) from signals like explicit "think through", hard subjects (architecture, race conditions, migrations), multi-step plans, and code intent. The decision is made once per turn and holds for every round, so a turn never changes depth halfway through. A model that cannot reason is never asked to.
- **Reasoning Effort on the Wire**: Ollama now receives a `think` **level** (`low` / `medium` / `high`) instead of a boolean, and OpenAI-compatible providers send `reasoning_effort` for models that support reasoning (o-series, GPT-5, DeepSeek-R1, QwQ, Qwen3, Magistral, Phi-4-reasoning). Previously the flag was hardcoded `true` and OpenAI providers never requested reasoning at all. Each backend gets its own spelling — Ollama takes `think: false` for off, since it rejects the OpenAI-compatible `"none"` with a 400.
- **Auto-Compact (Optional, Per Workspace)**: Context compaction is no longer entirely model-driven. When enabled, the Harness measures the conversation against the context window and compacts **before** the request is built — no extra model round trip, so it works on slow or weak local models. Turn on/off and a 50–95% threshold live in **Inspector → Harness**.
- **Copy Answer Button**: Assistant answers now carry a quiet copy control under the prose, with a "Copied" confirmation.
- **Faster Folder Picker**: Adding a workspace no longer lags — the native macOS panel is presented from the main thread with the window focused and the panel opened at the current folder.
- **ORBIT Branding & Settings Polish**: Unified ORBIT naming across the app, fixed the Settings back-button and page subtitle, and set the version to `v0.2.1` throughout.

---

### Features in Detail

#### Per-Mode Scopes
- **One Folder, One Conversation, Each**: Chat and Code each keep their own workspace folder and their own active conversation. Switching modes restores both. The state is a single object keyed by mode, so a mode switch cannot disturb what the other mode was showing.
- **Persisted per Mode**: Each mode's folder and conversation are remembered separately. The previous single-folder setting seeds both modes on first launch, so nothing you had set up is lost — and it is left on disk, so an older build still finds it.
- **A Remembered Conversation Is Checked, Not Assumed**: A conversation id is only meaningful while the session still exists and still belongs to that mode's folder. If it was deleted, moved, or belongs to the other mode, it is dropped rather than opening the wrong transcript.
- **Approvals Do Not Cross Modes**: A command approval raised by a Code turn no longer lingers on screen after switching to Chat.

#### Sessions Record Their Mode
- **An Explicit `mode` Column**: `agent_sessions` gained a `mode` column. This is not redundant with the workspace column, because a chat can hold a workspace too — a chat started in a code folder is still a chat, and the folder alone would file it under the wrong list.
- **A One-Off Migration**: Older databases gain the column through the existing migration path, together with a backfill that reproduces the old rule exactly — a session with no workspace was a chat, one with a workspace was a code session. Every existing session stays where you expect to find it.
- **Forks Inherit the Mode**: Forking a chat produces a chat.

#### Correctness Fixes
- **The File List Is Per Mode**: Chat's `@` mentions now only ever offer Chat's files. The list is stored per mode and guarded by a request sequence counter, so a request for the folder you just left can no longer land on top of the one for the folder you moved to.
- **A Stale Index/Graph Build Cannot Overwrite the Current One**: The top-bar index and code-graph statistics carry the same guard, so a slow build for an old folder no longer reports over the folder you are actually in.

#### Chat Mode Workspaces
- **The Capability Split**: What separates a plain Chat from an agent turn is no longer *which mode you picked* — it is *whether a workspace is attached*. Chat with no workspace is still a plain conversation: no tools, no memory, no index. Chat with a workspace gets tools, workspace memory, document search, and the workspace search index badge in the top bar.
- **Sidebar Workspace Picker**: The workspace dropdown and the top-bar workspace pill are visible in Chat mode, and the rail scopes your chats to the selected folder.
- **File Mentions in Chat**: `@` mentions list the workspace's files in Chat mode too — they are file-generic, not code-specific.

#### Workspace Search
- **Relevance-Ranked Full Text**: Results are ordered by FTS5's `bm25()` score, so the best match is first rather than merely the first match. Each hit reports whether the term landed in the filename, the body, or both.
- **Forgiving Matching**: Accents are folded at index time, every term is matched as a prefix, and non-Latin scripts are handled by the same tokenizer.
- **Document Extraction**: Text is extracted from Markdown, source code, plain text, PDF, DOCX, XLSX, PPTX, and RTF. Files over 10 MiB are skipped rather than truncated; hidden files, symlinks, and unreadable directories are passed over without aborting the scan; the scan is bounded at 10,000 files.
- **Query Sanitising**: FTS operators in what you type (`"`, `*`, `NEAR`, `AND`, `-`) are treated as literals, not as query syntax.
- **Live Results**: The panel debounces at 120 ms, so a burst of typing is one query. Click a result to open the file.
- **Availability**: ORBIT links the *system* SQLite library rather than bundling its own, so search needs an FTS5-enabled build — which macOS and most Linux distributions ship. If yours does not, the Search tab says so plainly instead of failing with a raw SQL error.

#### Model Provenance
- **Persisted, Not Cosmetic**: The transcript is re-read from SQLite after every turn, so the badge needed a real column. `agent_messages.model` records the model behind each assistant turn, and older databases gain the column through the existing migration path.

#### Thinking Policy
- **`ThinkingPolicy` (Auto / Fixed)**: A workspace-visible policy with two shapes — `Auto` lets the classifier decide, `Fixed` pins a level and is never second-guessed.
- **Deterministic Classifier**: Scores each request from independent signals (explicit reasoning request, hard subject, multi-step markers, code intent with tools available, length, short-question penalty) and maps the score to a level. No extra model call, so it costs nothing and behaves identically on a local model and a frontier API.
- **User Override**: A five-option control in the composer (`Auto` / `Off` / `Low` / `Medium` / `High`), a `/think` slash command, and a persisted choice.
- **Per-Turn Consistency**: The level is decided once, before the first round, and held for the whole turn.
- **Subagents Inherit the Policy**: Delegates run under the same policy; probes explicitly run without reasoning, since a probe is a parallel exploration rather than a synthesis.

#### Auto-Compact
- **Harness-Side Compaction**: The turn loop measures the conversation against the context window and compacts before the request is built — deterministic, no LLM call, and it preserves user requests, assistant notes, tool names, and pinned notes.
- **Pairing-Safe Split**: The conversation is split into atomic units so an assistant's `tool_calls` are never separated from their tool results — fixing a latent bug where model-driven compaction could orphan a tool result and get the turn rejected by OpenAI-compatible servers.
- **Guard Rails**: At most 3 compactions per turn, a minimum freed-token floor, and an exhausted flag so the Harness never gutts the recent conversation to chase a threshold it cannot reach.
- **Visible in the Transcript**: Compaction surfaces as a regular **Context: compact_history** tool card with the removed-message and freed-token counts.

#### UI & Experience
- **Copy Answer**: A borderless, icon-plus-label copy control under each assistant answer, revealed on hover or focus.
- **Folder Picker Latency**: The native panel is focused, presented on the main runloop, and opened at the active workspace instead of the OS last-used location.
- **Branding & Version**: ORBIT naming applied consistently; version `v0.2.1` across `package.json`, `Cargo.toml`, `tauri.conf.json`, both lockfiles, the in-app UI, and the landing site.

---

## v0.1.7

### Highlights
- **Adaptive Harness Profiles (`Auto` / `Hybrid` / `FreeHand` / `Guided`)**: Choose how much scaffolding wraps the model directly from the Agent toolbar dropdown. `Auto` selects `Guided` for local Ollama models and `Hybrid` (lean FreeHand-style prompt + Code Knowledge Graph) for external frontier models, while `FreeHand` uncages frontier models with minimal scaffolding.
- **Live Resource Meter & Self-Managed Context (`manage_context`)**: Displays live round budget, context usage, tool calls, and elapsed time aligned above the composer, injects a compact `[METER]` tag into the agent loop, and lets the model explicitly drop bulky outputs, compact history, or pin notes.
- **Evolving Workspace Playbook**: Automatically mines verified build and test commands from completed turns into SQLite (`agent_playbook_entries`) with 1-click Approve / Dismiss / Delete review in **Agent Settings → Evolving Playbook**.
- **Propose–Probe–Compose (`probe_approaches`)**: Lets the agent run 2–3 isolated read-only subagent probes to contrast candidate engineering strategies before composing the final patch.
- **Responsive Toolbar & Thinking Dropdown**: Replaced the Thinking toggle with a `Thinking: Auto | On | Off` dropdown (default `Auto`) and made the Agent top bar, meter bar, and Playbook cards responsive on narrower windows.

---

## v0.1.6

### Highlights
- **Workspace-Confined Coding Agent**: Ask questions, edit files, and run commands inside a chosen project folder with streaming tool calls, diff approval before writes, and persistent local sessions.
- **Tree-Sitter Code Knowledge Graph**: Automatically parses your codebase into symbols and relationships (`extracted` and `inferred` edges) with zero model cost, powering accurate code navigation and citations.
- **External OpenAI-Compatible API Providers (Coding Agent only)**: Optionally connect the Coding Agent to external OpenAI-compatible endpoints (in addition to local Ollama) with provider management in Settings.
- **Permission Rules, Project Instructions & Subagents**: Fine-grained `deny`/`ask`/`allow` rules (compatible with Claude Code syntax), automatic `CLAUDE.md`/`AGENTS.md` project instructions, and isolated subagents (`explore`, `plan`, plus custom `.orbit/agents/`).
- **UI & Experience Refinements**: Custom themed select dropdowns across Chat, Agent, Graph, and Settings, plus improved top-bar Ollama readiness indicator and coding agent UI polish.

---

### Features in Detail

#### Coding Agent & Code Knowledge Graph
- **Tree-Sitter Code Graph**: Parses source files locally into symbols, definitions, callers, callees, and cross-file references, distinguishing directly `extracted` edges from `inferred` edges.
- **Workspace-Confined Tools**: Read files, list directories, search text, query the code graph, edit files, and run shell commands—strictly confined to the selected workspace root with symlink-escape protection.
- **Diff Approval**: Displays unified line-by-line diffs before any file modification is written to disk, re-verifying the path chain immediately prior to writing.
- **Permission System**: Evaluates `deny` → `ask` → `allow` rules with `.gitignore`-style path matching and shell wrapper/substitution inspection (`sudo`, `env`, `timeout`, command substitutions).
- **Project Instructions & Memory**: Automatically loads `CLAUDE.md` or `AGENTS.md` from the workspace root and supports persistent per-project memory stored locally in SQLite.
- **Subagents**: Delegates broad searches and multi-file investigations to isolated subagents (`explore`, `plan`, and custom `.orbit/agents/` definitions) under the same permission rules.
- **Persistent Agent Sessions**: Saves agent conversations, messages, and tool traces locally in SQLite so sessions survive app restarts.

#### External OpenAI-Compatible Providers (Coding Agent Only)
- **Provider Management**: Add, edit, test, and remove custom OpenAI-compatible API providers (base URL, API key, model selection) from Settings—used exclusively by the Coding Agent.
- **Unified Provider Abstraction**: Seamlessly switch the Coding Agent between local Ollama models and configured external providers while keeping local AI Chat on Ollama.

#### UI & Quality of Life
- **Custom Select Component**: Replaced native OS dropdowns with a consistent, themed `CustomSelect` across Chat, Coding Agent, Knowledge Graph, and Settings.
- **Live Ollama Readiness Indicator**: Refined top-bar model readiness status and Chat page integration.

---

## v0.1.5

### Highlights
- **In-App Auto-Updater**: Checks for new ORBIT releases automatically with an in-app update banner, download progress, and one-click restart & install (powered by Tauri updater and process plugins).
- **Local AI Chat (Ollama)**: Full offline chat interface connected to local Ollama (`127.0.0.1:11434`) with streaming responses, model switching, pre-warming, adaptive context sizing, stop/continue/regenerate controls, and response telemetry (tokens/sec, retrieval time, source count).
- **Knowledge Bases & Hybrid RAG**: Curate collections of local files and chat with them using a Rust hybrid retrieval pipeline (FTS5 BM25 + optional local Ollama semantic embeddings + RRF merging) with inline citations.
- **Local Tool Calling**: Built-in deterministic tools for exact math, unit conversion, local date/time, and follow-up Knowledge Base search, with collapsible execution traces.
- **Knowledge Graph**: Interactive local knowledge graph visualizing entities and relationships across your indexed Knowledge Bases, with "Ask in Chat" deep-linking.
- **Persistent File Indexing & FTS5 Search**: Fast, resilient folder indexing and full-text search with automatic file-system watching and on-demand document/OCR text extraction.

---

### Features in Detail

#### AI Chat & Local Models
- **Ollama Integration**: Auto-discovers installed local chat and embedding models, pre-warms the active model with `keep_alive`, and adapts `num_ctx` to prompt size.
- **Response Depth Modes**: Switch between **Fast**, **Balanced**, and **Deep** response modes.
- **Reasoning / Thinking Support**: Auto-detects reasoning-capable models (e.g., `qwen3`, `deepseek-r1`) and provides a **Think** toggle with a collapsible thought-process trace.
- **Rich Markdown & Math Rendering**: Renders GitHub-flavored Markdown (tables, fenced code blocks, lists, blockquotes) and LaTeX math via KaTeX.
- **Message Actions**: Copy responses, regenerate answers, stop active streaming, and continue stopped generations.
- **Top-Bar Connection Indicator**: Live Ollama readiness indicator in the top bar (`Ollama · local`).

#### Local Tool Calling
- **Exact Math (`calculate_math`)**: Evaluates arithmetic, fractions, decimals, percentages, powers, factorials, variables, trigonometry, logarithms, combinatorics, and statistics using exact 128-bit rational arithmetic where possible.
- **Unit Conversion (`convert_units`)**: Converts length, mass, temperature, time, area, volume, speed, data storage (decimal & binary), and angles.
- **Date & Time (`get_current_datetime`)**: Reads local date, time, timezone, UTC offset, and Unix timestamp.
- **Follow-up KB Search (`search_knowledge_base`)**: Runs targeted follow-up searches against the active Knowledge Base and merges newly found sources into citations.
- **Automatic Fallback**: Uses Ollama's native tool-calling API when supported, and falls back to prompt-assisted tool calling on other models.
- **Tool Execution Traces**: Collapsible cards showing tool inputs, exact outputs, errors, and execution duration.

#### Knowledge Bases & Hybrid RAG
- **Curated Collections**: Group specific files from indexed folders into named Knowledge Bases; text extraction and OCR run on-demand for selected files.
- **KB-First & Strict KB Modes**: Ground answers in your Knowledge Base first, or enable **Strict KB** to restrict answers strictly to your local sources.
- **Hybrid Retrieval Pipeline**:
  - Small-KB fast path (passes full text for compact collections without lossy slicing).
  - Structure-aware chunking (~1,000-character overlapping passages with section headings cached in SQLite).
  - Combines FTS5 BM25 lexical search, filename matching, and optional local Ollama `/api/embed` semantic vectors via Reciprocal Rank Fusion (RRF).
- **Source Inspection**: Inline `[1]`, `[2]` citations with match-type badges, section headings, excerpts, and one-click file opening.

#### Knowledge Graph
- **Interactive Graph Canvas**: Explore extracted entities and relationships scoped to a Knowledge Base or across your workspace.
- **Chat Integration**: Jump directly from graph nodes into AI Chat with pre-filled context, and view mini-map graph connections used in chat responses.

#### File Indexing, Extraction & Search
- **Persistent SQLite Index**: Stores indexed folders and file metadata locally across restarts.
- **Resilient Folder Scanner**: Skips hidden files and symlinks, skips unreadable directories without aborting, deduplicates overlapping folder roots, and enforces bounded per-scan limits (up to 10,000 files).
- **Automatic File Watching**: Watches indexed folders for changes and refreshes the index automatically.
- **Document & OCR Extraction**: Extracts text from plain text/source files, PDF, DOCX, XLSX, PPTX, and RTF; supports OCR for scanned PDFs and images via system Tesseract and Poppler (`pdftoppm`).
- **FTS5 Full-Text Search**: Prefix matching, accent-insensitive search, non-Latin script support, query sanitization, BM25 relevance ranking, and 120 ms debounced live search.

#### Desktop Experience & Settings
- **Window State Persistence**: Remembers window size, position, and maximized state across launches.
- **UI Font Scaling**: Adjustable interface zoom (`Small`, `Default`, `Large`, `Extra Large`) persisted in local storage.
- **Local Storage Management**: Inspect SQLite database and cache sizes, clear embedding/RAG chunk/graph caches independently, compact/vacuum the database, or reset all local index data without touching files on disk.
- **Privacy by Design**: No accounts, no cloud AI, and no telemetry—all index data, caches, and prompts stay on-device.
