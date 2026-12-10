<div align="center">
 
<h1>ORBIT</h1>
 
<p><strong>Open Recursive Base for Intelligent Tooling</strong></p>
<p><em>A local-first Coding Agent &amp; Next-Gen Agent Harness.</em></p>
 
<p>
ORBIT is a private, offline-first desktop coding agent and AI workspace that<br>
combines a deterministic <strong>Code Knowledge Graph</strong>, <strong>FreeHand-inspired</strong><br>
minimalist execution (live resource meter, self-managed context, adaptive harness<br>
profiles), and <strong>Harness²-inspired</strong> recursive self-improvement (propose–probe–compose<br>
and an evolving workspace playbook) — alongside local file search and knowledge bases.<br>
Everything stays local: no account, no telemetry. Run locally with Ollama or connect<br>
your own OpenAI-compatible frontier API for the Coding Agent.
</p>
 
<p>
Created by Avishek Dutta ·
<a href="https://tyroruyk.github.io/">Website</a> ·
<a href="https://github.com/tyroruyk/orbit">GitHub</a>
</p>
 
</div>
 
> **Status: v0.1.7.** ORBIT's centerpiece is its workspace-confined **Coding Agent &
> Harness** (FreeHand × Harness² + Tree-Sitter Code Knowledge Graph), backed by
> local SQLite file indexing, curated knowledge bases, and Ollama/OpenAI-compatible
> model support. See [Current limitations](#current-limitations) for what is not
> available yet.

---

## Contents

- [Why ORBIT as a Harness](#why-orbit-as-a-harness)
- [Features](#features)
- [Using ORBIT](#using-orbit)
- [Current limitations](#current-limitations)
- [Tech stack](#tech-stack)
- [Getting started](#getting-started)
- [How it works](#how-it-works)
- [Project structure](#project-structure)
- [Roadmap](#roadmap)
- [Design principles](#design-principles)
- [License](#license)

---

## Why ORBIT as a Harness

Most coding agents either drown frontier models in rigid scaffolding or leave smaller local models without enough structure. ORBIT adapts to both:

| Capability | What it does in ORBIT |
| :--- | :--- |
| **Adaptive Harness Profiles** | Switch between `Auto`, `Hybrid`, `FreeHand`, and `Guided` right in the toolbar. `Auto` gives local Ollama models full `Guided` structure and uncages external frontier models in `Hybrid` (lean prompt + Code Knowledge Graph). |
| **Live Resource Meter** | Tracks round budget, estimated context usage (`%`), tool calls, and elapsed time — rendered live above the composer and injected as `[METER]` so the model self-regulates. |
| **Self-Managed Context (`manage_context`)** | Lets the agent drop bulky tool outputs, compact older rounds into its own summary, and pin critical facts instead of hitting silent truncation. |
| **Evolving Workspace Playbook** | Mines verified build and test commands from completed turns into SQLite (`agent_playbook_entries`) with 1-click Approve / Dismiss review in Agent Settings. |
| **Propose–Probe–Compose (`probe_approaches`)** | Runs 2–3 isolated read-only subagent probes to contrast candidate strategies against the codebase before composing the final patch. |
| **Deterministic Code Knowledge Graph** | Tree-sitter parses symbols, callers, callees, and paths with zero LLM cost — giving both local and frontier models instant structural navigation. |
| **Workspace Confinement & Diff Approval** | Symlink-safe path confinement, Claude-Code-compatible `deny`/`ask`/`allow` permission rules, and line-by-line diff review before any disk write. |

---

## Features

### Index your folders, persistently

Add one or more folders in File Search and ORBIT indexes each file's name, path,
extension, and size. This metadata scan does not extract text or run OCR. To
add files to a Knowledge Base, browse the indexed folder tree and select files.
ORBIT then extracts bounded text and OCRs only those selected files.
The index is stored in a local SQLite database, so it **survives closing and
reopening the app**.

The scanner is built to be resilient rather than brittle:

- Skips hidden files and directories (`.git`, `.DS_Store`, …)
- Never follows symbolic links
- **Skips unreadable directories instead of failing**: a single `Permission denied`
  subfolder is reported in the UI and everything else is still indexed
- Deduplicates overlapping roots (indexing `~/docs` and `~/docs/notes` won't double-count)
- Caps a scan at **10,000 files** and tells you when it truncated
- Fails only when a root folder itself doesn't exist

### Search filenames and document text with FTS5

Search is backed by SQLite's **FTS5** full-text engine with **bm25 relevance
ranking**, not a linear string scan. Search covers filenames, paths, and locally
extracted text from common documents:

- Matches as you type: prefix search means `chem` finds `Chemistry_Midterm_Guide.pdf`
- Accent-insensitive: `cafe` finds `Café`
- Works with non-Latin scripts, including Indic scripts like `বাংলা`
- Results ranked by relevance, not alphabetically
- Debounced (120 ms) so typing doesn't fire a query per keystroke

Plain-text and source files are indexed when they contain readable text. ORBIT
also extracts text from PDF, DOCX, XLSX, PPTX, and RTF files. Image-only PDFs
are OCR'd with the system's Tesseract and Poppler (`pdftoppm`) installations.
Common image files are OCR'd too, including pictures embedded in DOCX and PPTX.

#### OCR setup

OCR uses English by default. Install Tesseract with English language data; install
Poppler as well to OCR scanned PDFs. If either tool is missing, regular document
text is still indexed and OCR limitations are reported during scanning.

| OS | Install |
|---|---|
| macOS | `brew install tesseract poppler` |
| Debian / Ubuntu | `sudo apt install tesseract-ocr tesseract-ocr-eng poppler-utils` |
| Windows | Install Tesseract and Poppler and make their command-line tools available on `PATH` |

Individual documents are limited to 10 MiB for extraction and 256 KiB of indexed
text; each scan stores at most 4 MiB of extracted text. Scan results are persisted
in bounded batches to keep large folders from creating a large in-memory payload.
Extraction errors and
content limits are reported without dropping file metadata.

#### Query sanitising

Search input is **sanitised, not passed through**. Nearly every character a user
naturally types is an FTS5 operator: `"`, `(`, `-`, `:`, `^`, `*`, and bare
`AND` / `OR` / `NEAR` either raise a syntax error or silently change the query's
meaning. ORBIT splits input into terms, quotes each one, and appends `*`. See
[`src/lib/searchQuery.ts`](src/lib/searchQuery.ts).

### Chat with local Ollama models

ORBIT connects only to Ollama at `127.0.0.1:11434`; prompts are not sent to a
cloud provider. Install Ollama and download a model once (for example,
`ollama pull <model-name>`). After the model is installed, inference works
offline while Ollama is running. Select any installed model in the chat view;
ORBIT reuses a pooled local HTTP client, pre-warms the selected model with
`keep_alive`, adapts `num_ctx` to the prompt budget, and lets you stop active
generation at any time.

Choose **Fast**, **Balanced**, or **Deep** response depth, and toggle **Think**
when using reasoning-capable models (such as `qwen3` or `deepseek-r1`) to view
a collapsible thought-process trace or skip hidden reasoning for lower latency.

Local **Tools** are enabled by default in chat ([`src-tauri/src/tools.rs`](src-tauri/src/tools.rs))
so models can delegate exact computations instead of guessing:

- **Direct math calculations (`calculate_math`)**: evaluates arithmetic,
  decimals, fractions, percentages, powers, factorials, multi-step variables,
  trigonometry, logarithms, combinatorics, and statistics using exact 128-bit
  rational arithmetic where exact (avoiding floating-point drift like `0.1 + 0.2`)
  and clean IEEE-754 precision for transcendental functions
- **Unit conversion (`convert_units`)**: converts length, mass, temperature,
  time, area, volume, speed, data storage (decimal & binary), and angles
- **Current date & time (`get_current_datetime`)**: reads local date, time,
  timezone, UTC offset, and Unix timestamp from the machine
- **Follow-up KB search (`search_knowledge_base`)**: runs targeted follow-up
  queries against the active Knowledge Base and merges discovered sources into citations

ORBIT automatically uses Ollama's native tool-calling API on models that
advertise the `tools` capability and falls back to prompt-assisted
`<tool_call>` parsing on other models. Tool inputs, exact outputs, and timings
appear as collapsible cards above the assistant response.

Optionally select a Knowledge Base for **Knowledge-Base-First** Q&A (or toggle
**Strict KB** to restrict answers exclusively to your sources). ORBIT runs a
Rust hybrid RAG pipeline ([`src-tauri/src/rag.rs`](src-tauri/src/rag.rs)):

- **Small-KB fast path**: collections up to 8 files and 16 KiB of text are passed in full without lossy snippet slicing
- **Structure-aware chunking**: larger documents are split into ~1,000-character overlapping passages with section headings tracked and cached incrementally in SQLite
- **Query extraction & follow-up expansion**: strips conversational stopwords and carries context from recent turns for follow-up questions
- **Hybrid BM25 + semantic retrieval**: combines strict/relaxed FTS5 BM25, filename matching, and optional local Ollama `/api/embed` vectors (auto-detected when an embedding model like `nomic-embed-text` is installed) using Reciprocal Rank Fusion (RRF) and adjacent-chunk merging
- **Inline citations & source inspection**: cites `[1]`, `[2]`, shows match type and section headings, and opens cited files directly

Assistant responses stream as the model generates them. Markdown, GitHub
Flavored Markdown, and inline (`$...$`) and display (`$$...$$`) LaTeX math are
rendered in assistant messages. Retrieved source files and graph connections
appear as compact, expandable details alongside each response. Responses also
show throughput and retrieval timing. Conversations are kept for the current
app session only.

### Connect an external OpenAI-compatible API

The coding agent can run against any server that speaks the OpenAI
chat-completions API — OpenAI itself, but also LM Studio, vLLM, llama.cpp's
server, Together, Groq, and others. Open **Settings → External AI ·
OpenAI-compatible**, enter the base URL (include the `/v1` path if your server
serves it there) and an API key if it needs one, then use **Test connection** to
check it before saving.

Once saved, both providers appear together in the agent's model dropdown, each
entry labelled with the provider that serves it, so a turn can run against
either one. A provider that cannot be reached is skipped rather than breaking
the list, so a local model stays selectable while an external server is down.

The API key is stored in the local SQLite database and is never sent back to
the frontend — the settings form only learns whether a key is set, so it can
show a masked field and replace or clear the key without ever holding the
value. Nothing is sent to an external API until you set a base URL and run a
turn against one of its models; the Privacy badge in Settings shows which
state you are in.

### Manage your index and storage

Indexed folders appear as a collapsed directory tree. Expand folders to browse
their subfolders and files; each folder shows its file count and can be removed,
which also deletes its files and rebuilds the search index in one transaction.
Open any indexed file from the tree or search results with its system-default app.
While ORBIT is running, indexed folders are watched recursively. Added, edited,
renamed, and deleted files trigger a debounced re-index; changes are not watched
while the app is closed.

The **Settings** page includes **Storage Management** to inspect on-disk SQLite
usage (`orbit.db` + WAL/SHM), extracted text size, RAG chunk cache, and vector
embeddings, and to clear embedding/chunk caches, compact (`VACUUM`) the
database, or reset the local index without touching original files on disk.

### Build knowledge bases from your files

Create local collections for a course, project, client, or other area of work.
Add files from the file browser or collection manager without moving or copying
them, then remove sources or delete a collection whenever it is no longer
useful. Collections are curated source sets for collection-aware chat; they do
not move or copy the original files.

### Explore your knowledge graph

Open **Knowledge Graph** to explore how indexed files connect through shared
topics and concepts. Filter by knowledge base, search and select nodes to inspect
their relationships and supporting passages, or optionally use a local Ollama
model to enrich the graph with semantic relationships. Scroll to zoom, drag the
canvas to pan, and drag nodes to arrange the view.

### Ask a coding agent about your codebase

Open **Coding Agent**, pick a workspace folder, and ORBIT builds a **code
knowledge graph** from your source by parsing it with tree-sitter. No model is
involved in building the graph, so it costs nothing and its facts come from
your code rather than from guesswork.

The agent then answers questions with tools, streaming each step as it happens:

- **Read files** inside your workspace, list directories, and search for text
- **Query the graph** for definitions, callers, callees, and how two symbols
  connect
- **Cite paths and line numbers** so you can verify what it says

Every relationship in the graph is labelled with where it came from:
**extracted** edges were read directly from your source, **inferred** edges were
derived by resolving names across files. The agent is told to treat inferred
edges as strong hints rather than certainties, and the UI shows both counts.

The agent can also **change files and run commands**, but never without your say-so.
Before a change is written, ORBIT shows you a diff of exactly what will change
and waits for approval. Filesystem access is confined to the workspace folder
you chose: paths that try to escape it, or that are symlinks, are refused — a
write can never be diverted through a link pointing outside the workspace.

Four systems give the agent its capabilities:

- **Project instructions.** Write the conventions your project follows once, and
  the agent works to them every session. ORBIT reads `CLAUDE.md` or `AGENTS.md`
  from your project root automatically, and never writes to your repository.
- **Permission rules.** Allow, ask, and deny rules decide what runs without
  interrupting you. They are checked **deny, then ask, then allow**, so a broad
  deny can never be overridden by a narrower allow. The syntax is the same as
  Claude Code's, so a rule set works unchanged:

  ```
  Bash(git *)
  Bash(npm run *)
  Read(secrets/**)
  Edit(src/**)
  ```

  Path patterns are matched segment by segment, the way `.gitignore` does:
  `src/*.rs` matches `src/main.rs` but not `src/deep/nested.rs`. A deny rule
  also catches the program behind a wrapper — `sudo rm x`, `timeout 30 rm x`,
  `env FOO=bar rm x`, and `env -u FOO rm x` are all matched as `rm x` — and
  behind shell syntax: `''rm'' x`, `{ rm x; }`, and `$(rm) x` are matched
  as `rm x` too. Each wrapper knows its own options, so `sudo -E` (a flag)
  does not hide the command, and neither does `env -u FOO` (an option with a
  value). A command inside a substitution is matched as a command of its own,
  so `echo $(rm -rf /)` is caught.

- **Diff approval.** Every file change shows the removed and added lines
  before anything touches the disk. The path is checked again immediately
  before the write, all the way up the directory chain, so a file or folder
  swapped for a link during your review cannot redirect the write outside the
  workspace.
- **Subagents.** Broad searches and multi-file investigations run in a
  subagent's own context. Only its final report comes back, so a two-hundred
  file investigation does not fill your conversation. `explore` and `plan` ship
  built in; add your own in `.orbit/agents/`. A subagent's `tools:` list is an
  allowlist — omit it and the agent gets no tools at all — and it runs under
  the same permission rules as the agent that called it.
- **Adaptive Harness Profiles (`Auto` / `Hybrid` / `FreeHand` / `Guided`).**
  Choose how much scaffolding wraps the model from the Agent toolbar. `Auto`
  selects `Guided` (full structured tools + graph workflow guidance) for local
  Ollama models and `Hybrid` (lean FreeHand-style prompt + deterministic Code
  Knowledge Graph) for external frontier models. `FreeHand` strips the tool
  surface down to `run_command` and `manage_context` for uncaged frontier
  execution.
- **Live Resource Meter & Self-Managed Context.** Every turn tracks round
  budget, estimated context usage, tool calls, and elapsed time — displayed live
  above the composer and injected as a compact `[METER]` line so the model can
  budget itself. With `manage_context`, the agent can explicitly drop bulky tool
  outputs, compact earlier rounds into its own summary, or pin critical facts
  instead of hitting silent truncation.
- **Evolving Workspace Playbook.** After completed turns, ORBIT mines verified
  build and test commands from successful `run_command` traces into SQLite
  (`agent_playbook_entries`). Review, approve, dismiss, or delete learned
  lessons in **Agent Settings → Evolving Playbook**; approved entries are
  injected automatically into future sessions for that workspace.
- **Propose–Probe–Compose (`probe_approaches`).** For ambiguous or high-risk
  tasks, the agent can launch 2–3 isolated read-only subagent probes to evaluate
  candidate strategies against the codebase and code graph, then compare them
  side-by-side before composing the final implementation.

Sessions are saved locally, so a conversation survives closing the app.

---

## Using ORBIT

1. **Launch the Coding Agent & Harness.** Open **Coding Agent**, select a
   workspace folder, and ORBIT builds its local Tree-Sitter Code Knowledge
   Graph. Pick a **Harness** profile (`Auto`, `Hybrid`, `FreeHand`, or `Guided`)
   and **Thinking** mode (`Auto`, `On`, or `Off`) in the top bar. Watch the
   live resource meter above the composer, review diffs before any disk write,
   and approve learned build/test lessons in **Agent Settings → Evolving Playbook**.
2. **Choose files to index.** Add a folder from File Search to index file
   metadata. In a Knowledge Base, browse that folder tree, select individual
   files or all files in a folder, and choose **Add selected files** to extract
   text and attach them. ORBIT indexes locally; original files are not moved or
   modified.
3. **Search or curate sources.** Use File Search for ranked matches across
   filenames, paths, and extracted text. Create a Knowledge Base to choose a
   focused set of indexed files for a project or subject.
4. **Ask questions in Local Chat.** Open Chat, select an installed Ollama model,
   and optionally select a Knowledge Base. Enable **Strict KB** when answers must
   rely only on that collection. Expand tool cards, source citations, and
   graph-connection labels to inspect exact calculations and local passages.
5. **Explore relationships and manage storage.** Use Knowledge Graph to search
   and inspect file/concept connections, and **Settings → Storage Management**
   for cache cleanup and database maintenance.

Assistant math supports standard LaTeX delimiters: `$a^2+b^2=c^2$` for inline
expressions and `$$\sum_{i=1}^{n} i$$` for display equations.

---

## Current limitations

These features are either not available yet or have the constraints noted:

| Feature | Status |
|---|---|
| In-app Ollama model download/management | ❌ Models are installed through Ollama |
| External API key storage | 🔵 The key is kept in the local SQLite database, not the OS keychain |
| Persistent chat history | ❌ Chats last for the current app session (agent sessions are persisted separately) |
| In-app file preview | ❌ Not started |
| Semantic search in File Search | 🔵 Hybrid semantic search works in KB Chat when an Ollama embedding model is installed; File Search uses FTS5 |
| Settings & window state that persist | 🔵 Window size, position, and maximized state persist across restarts (`window-state.json`), and Settings includes Storage Management; chat/UI toggles reset per session |
| Agent file editing | 🔵 The agent can write and edit files with a diff approval per action, and run commands under allow/ask/deny rules; it cannot delete, move, or rename files |
| Agent subagents | 🔵 `explore` and `plan` ship built in; custom agents live in `.orbit/agents/*.md` |
| Agent languages | 🔵 Rust, TypeScript/TSX, JavaScript, and Python are parsed; other files are ignored |

---

## Tech stack

| Layer | Choice |
|---|---|
| Shell | Tauri 2 |
| Frontend | React 19, TypeScript 6, Vite 8, React Markdown, remark-gfm, remark-math, rehype-katex, KaTeX |
| Icons | Lucide React |
| Backend | Rust (edition 2024) |
| Local AI | Ollama through a loopback-only Rust HTTP client |
| Storage | SQLite **3.54.1**, bundled and statically linked |
| Search | SQLite FTS5 (built into the bundled SQLite) |
| Code parsing | tree-sitter (Rust, TypeScript/TSX, JavaScript, Python) |
| PDF/Office parsers and OCR | pdf-extract, zip, roxmltree, system Tesseract + Poppler |

No database server or Docker; the app makes no cloud AI requests.

---

## Getting started

### Prerequisites

- **Node.js** 20+ (developed against v24) and npm
- **Rust** stable with `cargo` (developed against 1.99)
- **Ollama** to use local model chat; install it from <https://ollama.com/>
- Platform toolchain:
  - macOS: Xcode Command Line Tools
  - Windows: MSVC Build Tools + WebView2
  - Linux: `webkit2gtk4.1`, `libappindicator3`, `librsvg2`, and standard build tools

Full per-platform instructions: <https://tauri.app/start/prerequisites/>

### Run it

Start Ollama and download at least one chat model. For example:

```bash
ollama pull qwen3
```

Ollama must be running while using chat. Knowledge Base chat can also use an
installed embedding model for semantic retrieval; `nomic-embed-text` is one
option:

```bash
ollama pull nomic-embed-text
```

Then install the app dependencies and launch ORBIT:

```bash
npm install
npm run tauri dev
```

The first Rust build takes a few minutes; later builds are incremental.
Indexing and File Search do not require Ollama. Without an embedding model,
Knowledge Base retrieval still uses lexical search.

### Build a release

```bash
npm run tauri build
```

Installers are written to `src-tauri/target/release/bundle/`.

### Tests

```bash
npm test                        # frontend unit tests
cd src-tauri && cargo test      # Rust tests
npx tsc --noEmit                # typecheck
npm run build                   # production frontend build
```

### GitHub Actions and releases

The `CI` workflow runs on pushes, pull requests, and manual dispatch. It installs
the Linux Tauri prerequisites, then runs the frontend tests and build, Rust
formatting check, and Rust tests.

To block merges when CI fails, add a branch protection rule or ruleset for the
default branch and require the `CI / verify` status check.

To create a preview release:

1. Make sure CI passes on the commit you intend to release.
2. Keep the version synchronized in `package.json`, `package-lock.json`,
   `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, and `src-tauri/tauri.conf.json`.
3. Push a version tag, for example:

   ```bash
   git tag v0.1.0
   git push origin v0.1.0
   ```

The tag starts the multi-platform release workflow (Linux, Windows, and
Apple Silicon and Intel macOS). It reruns checks, builds the installers, and
creates a **draft prerelease** with the files attached. Review the draft and
publish it from GitHub Releases when ready. The workflow uses the repository's
automatically provided `GITHUB_TOKEN`; no token secret needs to be added.

You can also run it from **GitHub → Actions → Draft Release → Run workflow**.
Enter an existing version tag; the workflow checks out that tag before building.
The workflow file must first be present on the repository's default branch for
the manual-run button to appear.

> **Note:** These installers are currently unsigned. Configure platform signing
> and notarization before presenting macOS or Windows builds as trusted public
> installers; otherwise users may see operating-system security warnings. OCR
> also relies on system-installed Tesseract, and scanned-PDF OCR additionally
> requires Poppler. Those runtime tools are not bundled by the workflows.

The workflows are CI and packaging automation, not proof of release readiness:
run them successfully on GitHub and test the resulting installers on each
target OS before announcing a release.

---

## How it works

### Where your data lives

A single SQLite database in the OS application-config directory, under the
identifier `com.ashenarc.orbit`:

| OS | Path |
|---|---|
| macOS | `~/Library/Application Support/com.ashenarc.orbit/orbit.db` |
| Linux | `~/.config/com.ashenarc.orbit/orbit.db` |
| Windows | `%APPDATA%\com.ashenarc.orbit\orbit.db` |

Alongside it you'll see `orbit.db-wal` and `orbit.db-shm`, which are normal SQLite
write-ahead-log files, as well as `window-state.json`, which remembers the
window's size, position, and maximized state between sessions. Everything is
local and readable with any SQLite tool:

```bash
sqlite3 "$HOME/Library/Application Support/com.ashenarc.orbit/orbit.db" \
  "SELECT COUNT(*) FROM files;"
```

To reset ORBIT completely, quit the app and delete that directory.

### Schema

```sql
folders              (path TEXT PRIMARY KEY, added_at TEXT NOT NULL)
files                (path TEXT PRIMARY KEY, name TEXT, extension TEXT, size INTEGER, content TEXT)
files_fts            -- FTS5 virtual table over files(name, path, content)
file_chunks          (id INTEGER PRIMARY KEY, file_path TEXT, chunk_index INTEGER, heading TEXT, content TEXT, char_count INTEGER)
file_chunks_fts      -- FTS5 virtual table over file_chunks(file_path, heading, content)
file_chunk_state     (file_path TEXT PRIMARY KEY, content_hash TEXT NOT NULL)
chunk_embeddings     (chunk_id INTEGER, model TEXT, dims INTEGER, vector BLOB)
index_meta           (key TEXT PRIMARY KEY, value TEXT NOT NULL)
knowledge_bases      (id TEXT PRIMARY KEY, name TEXT UNIQUE, created_at TEXT)
knowledge_base_files (knowledge_base_id TEXT, file_path TEXT, PRIMARY KEY (...))
code_nodes           (node_key TEXT PRIMARY KEY, scope_id TEXT, kind TEXT, label TEXT, file_path TEXT, ...)
code_edges           (scope_id TEXT, source_key TEXT, target_key TEXT, relation TEXT, provenance TEXT, ...)
code_file_state      (scope_id TEXT, file_path TEXT, fingerprint TEXT, PRIMARY KEY (...))
code_scope_state     (scope_id TEXT PRIMARY KEY, fingerprint TEXT)
agent_sessions          (id TEXT PRIMARY KEY, title TEXT, workspace TEXT, model TEXT, created_at TEXT, updated_at TEXT)
agent_messages          (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT, tool_calls TEXT)
agent_project_memory    (workspace TEXT PRIMARY KEY, content TEXT, updated_at TEXT)
agent_permissions       (workspace TEXT PRIMARY KEY, rules_json TEXT, updated_at TEXT)
agent_external_provider (id INTEGER PRIMARY KEY, base_url TEXT, api_key TEXT, model TEXT, updated_at TEXT)
```

`files_fts` and `file_chunks_fts` are **external-content** FTS5 tables
(`content='files'` and `content='file_chunks'`): they store only the inverted
index and read indexed text from their backing tables, so they are rebuilt when
those tables change.

### Four deliberate engineering decisions

These each fix a real bug that was reproduced, not a hypothetical:

**1. Scans degrade, they don't abort.** The original scanner returned an error on the
first unreadable directory, which, because the index is only written after a
successful scan, destroyed the user's entire existing index. It now collects
`skipped` paths and continues.

**2. Writes are serialised through a queue.** The Tauri SQL plugin wraps sqlx's
connection pool (10 connections) and exposes no transaction API. Each `execute()`
borrows *whichever* connection is free, so a naive `BEGIN` … `COMMIT` can land on two
different connections: the `BEGIN` locks one while the next statement fails with
`SQLITE_BUSY` on another. Concurrent writes also collide directly, because SQLite
allows exactly one writer. Both were reproduced: **2 of 8 concurrent writes succeeded
without a queue, 8 of 8 with it.** All multi-statement writes now run through
`withWriteLock` in [`src/lib/database.ts`](src/lib/database.ts).

**3. WAL mode, but not `busy_timeout`.** WAL is a persistent property of the database
file and lets reads proceed during a write, verified to survive across pooled
connections. `busy_timeout` is **per-connection** and therefore cannot be relied on
through a connection pool, which is why the write queue above is the real fix.

**4. The agent's blast radius is bounded by construction.** The coding agent
never receives a path it can act on directly: every path a model supplies is
resolved by `Workspace`, which canonicalizes it, rejects `..` syntactically,
refuses symlinks *before* canonicalizing (canonicalizing first would resolve
the link away and make the check a no-op), and verifies containment in the
workspace root. Tools are dispatched only if their name is on a fixed registry,
so an unknown tool cannot be reached by name. File writes and shell commands are
gated by allow/ask/deny permission rules and per-action diff approval, and there
is no delete, move, or rename tool.

---

## Project structure

```
orbit/
├── src/                      # React frontend
│   ├── App.tsx               # UI shell, navigation, index/search, Storage Management
│   ├── ChatPage.tsx          # Local Ollama chat, KB RAG, Markdown/LaTeX, streaming & thinking
│   ├── AgentPage.tsx         # Coding agent: workspace, sessions, streamed tool transcript
│   ├── KnowledgeBasePage.tsx # Local knowledge-base collections and sources
│   ├── GraphPage.tsx         # Interactive knowledge graph and node inspector
│   ├── App.css               # dark theme
│   ├── components/
│   │   ├── GraphCanvas.tsx          # Canvas-based force graph, zoom and pan
│   │   ├── AgentCodeBlock.tsx       # Syntax-highlighted code blocks in agent transcripts
│   │   ├── AgentSettingsDialog.tsx  # Workspace memory, permissions, subagents, and Evolving Playbook modal
│   │   ├── CustomSelect.tsx         # Themed dropdown selector (Harness, Thinking, models, modes)
│   │   ├── DiffView.tsx             # Line-diff renderer for write-approval cards
│   │   └── ExternalApiSettings.tsx  # External OpenAI-compatible API settings panel
│   └── lib/
│       ├── agentSessions.ts         # agent tool grouping, request building, title derivation (+ tests)
│       ├── agentMemory.ts           # project-instructions panel helpers (+ tests)
│       ├── permissions.ts           # permission rule editor helpers (+ tests)
│       ├── diff.ts                  # write-approval diff helpers (+ tests)
│       ├── subagents.ts             # subagent definition and display helpers (+ tests)
│       ├── externalProvider.ts      # external OpenAI-compatible provider helpers (+ tests)
│       ├── chatIntent.ts            # overview/summary intent detection (+ tests)
│       ├── database.ts              # SQLite data layer, schema v3, write queue, storage cleanup
│       ├── fileTree.ts              # nested folder tree builder (+ tests)
│       └── searchQuery.ts           # pure FTS5 query builder (+ tests)
├── public/
│   └── orbit-explainer-with-audio.mp4   # demo video
└── src-tauri/                # Rust backend
    ├── src/lib.rs            # scanner, Ollama client/tool loop, SQL audit, storage commands
    ├── src/tools.rs          # exact rational/scientific math, unit converter, time, KB search tools
    ├── src/window_state.rs   # persistent window size, position, and maximized state
    ├── src/rag.rs            # structure-aware chunking, BM25 + vector RRF hybrid RAG
    ├── src/extraction.rs     # local document text extraction + OCR + tests
    ├── src/graph.rs          # local concept graph + optional Ollama enrichment
    ├── src/code_graph/       # tree-sitter code knowledge graph: extraction, assembly, queries
    ├── src/agent/            # coding agent harness: profiles, meter, context, playbook, probe, tools, permissions, memory, subagents
    ├── src/providers/        # Provider trait and Ollama + OpenAI-compatible implementations
    ├── capabilities/         # Tauri 2 permissions
    └── tauri.conf.json
```

The `database.ts` module also retains `saveFolders`, `saveFiles`, and
`rebuildSearchIndex` helpers for direct index updates, while `resetAllLocalData`,
`clearEmbeddingCache`, `clearChunkCache`, and `compactStorage` are wired into
**Settings → Storage Management**.

**Limits to be aware of:** the scan caps at 10,000 files; extraction is limited to
10 MiB per source file, 256 KiB of text per file, and 4 MiB per scan; spreadsheets
are limited to 50,000 cells; search terms are capped at 8 per query; the folder tree
renders up to 300 expanded file rows and search shows up to 300 ranked results.
The agent reads at most 400 lines or 20,000 characters per file, runs at most 25
tool rounds per turn, and is confined to the workspace folder you chose.

---

## Roadmap

| Phase | Scope | Status |
|---|---|---|
| **1 · Desktop foundation** | Tauri 2 app, dark UI, settings, local SQLite database | ✅ Complete |
| **2 · Local AI & Knowledge Base** | Ollama chat, streaming, thinking traces, hybrid BM25 + vector RAG, Strict KB mode | ✅ Complete |
| **3 · File intelligence & Graph** | Persistent folder indexing, FTS5 search, document extraction/OCR, file watching, interactive Knowledge Graph | ✅ Complete |
| **4 · Coding Agent & Code Graph** | Workspace-confined coding agent, Tree-Sitter Code Knowledge Graph, diff-approved edits, permission rules, project memory, subagents, external OpenAI-compatible APIs | ✅ Complete |
| **5 · Next-Gen Harness (FreeHand × Harness²)** | Adaptive Harness Profiles (`Auto`/`Hybrid`/`FreeHand`/`Guided`), live resource meter, self-managed context (`manage_context`), Evolving Workspace Playbook, Propose–Probe–Compose (`probe_approaches`) | ✅ Shipped (v0.1.7) |
| **6 · Public releases** | Signed cross-platform installers for macOS (`aarch64`/`x86_64`), Windows, and Linux via GitHub Actions | ✅ Automated |
| **7 · Next up** | In-app file previews, semantic search in File Search, isolated git-worktree write probes, OS keychain API key storage | 🔵 Planned |

---

## Design principles

1. **Local by default.** ORBIT makes no cloud requests of its own; chat connects
   only to the local Ollama service at loopback. An external API is something
   you point ORBIT at explicitly, and it stays optional.
2. **Your files stay yours.** File contents are never uploaded by ORBIT; the
   index is a local SQLite file you can inspect or delete.
3. **Boring, dependable technology.** SQLite and Rust rather than a stack of services.
4. **Degrade gracefully.** A locked folder, a corrupt file, a huge directory: the app
   skips it and tells you, rather than failing wholesale.

---

## Inspiration & References

ORBIT's coding agent harness builds on ideas from open research and engineering in the agent ecosystem:

- **[Claude Code](https://github.com/anthropics/claude-code)** (Anthropic) — inspired ORBIT's `allow`/`ask`/`deny` permission rule syntax, `CLAUDE.md` / `AGENTS.md` workspace instructions, and isolated subagent delegation.
- **[FreeHand](https://github.com/microsoft/FreeHand)** (Microsoft Research) — inspired ORBIT's minimalist `FreeHand` / `Hybrid` harness profiles, live resource meter (`[METER]`), and self-managed context (`manage_context`).
- **[Harness²](https://github.com/google-research/harness2)** (Google Research) — inspired ORBIT's two-level recursive self-improvement: task-level *Propose–Probe–Compose* (`probe_approaches`) and harnessing-level *Evolving Workspace Playbooks*.

---

## License

ORBIT is licensed under the MIT License. See the [LICENSE](LICENSE) file for details.
