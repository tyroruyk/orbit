<div align="center">
 
<h1>ORBIT</h1>
 
<p><strong>Open Recursive Base for Intelligent Tooling</strong></p>
<p><em>Your private AI workspace. Fully offline.</em></p>
 
<p>
ORBIT is a private, offline-first desktop AI workspace: one light, fast place for<br>
<strong>code, notes, research, or whatever you're working on</strong>.<br>
An <strong>agent harness</strong> with <strong>Claude Code</strong> ergonomics<br>
(slash commands, permission rules, diff-first editing, <code>CLAUDE.md</code>, session forking and archiving),<br>
<strong>FreeHand</strong> minimalist execution (live resource meter, self-managed context, adaptive profiles),<br>
<strong>Harness²</strong> recursive self-improvement (propose–probe–compose and evolving workspace playbook),<br>
<strong>full-text workspace search</strong> that reads inside your PDFs and documents,<br>
and a silent, parallel <strong>Tree-Sitter Code Knowledge Graph</strong> for when your work happens to be code.<br>
Everything stays local: no account, no telemetry. Start immediately in the pinned<br>
<strong>Default Workspace</strong> with local Ollama or add any folder and optional OpenAI-compatible APIs.
</p>
 
<p>
Created by Avishek Dutta ·
<a href="https://tyroruyk.github.io/">Website</a> ·
<a href="https://github.com/tyroruyk/orbit">GitHub</a>
</p>
 
</div>
 
> **Status: v0.2.1.** ORBIT is streamlined around a single, fast
> **Agent Harness & Private Workspace** — a unified WAL-tuned Rust core, a pinned
> **Default Workspace** (`~/.orbit/workspace`), a decomposed 60fps UI, an incremental
> Tree-Sitter Code Graph, and full-text **workspace search** that reads inside your
> documents. Chat and the agent live in one console, as two modes of the same session:
> both can hold a workspace, and both can read, search, and write in it. Each mode
> keeps its own folder and its own conversation.

---

## Contents

- [Why ORBIT](#why-orbit)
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

## Why ORBIT

Most agent apps either drown frontier models in rigid scaffolding or leave smaller local models without enough structure. ORBIT adapts to both — and stays out of your way about what the work *is*:

| Capability | What it does in ORBIT |
| :--- | :--- |
| **A workspace, not a use case** | Point it at any folder. The tools read, search, write, and run against whatever is there — a codebase, a notes directory, a research pile, a scratchpad. The code graph is an *addition* for code, not the premise. |
| **Adaptive Harness Profiles** | Switch between `Auto`, `Hybrid`, `FreeHand`, and `Guided` right in the toolbar. `Auto` gives local Ollama models full `Guided` structure and uncages external frontier models in `Hybrid` (lean prompt + Code Knowledge Graph). |
| **Self-Deciding Thinking** | The harness decides for itself whether a request needs reasoning and how hard — `Off`, `Low`, `Medium`, or `High` — and holds that for the whole turn. A lookup costs nothing; an architecture question gets the depth it needs. |
| **Live Resource Meter** | Tracks round budget, estimated context usage (`%`), tool calls, and elapsed time — rendered live above the composer and injected as `[METER]` so the model self-regulates. |
| **Self-Managed Context (`manage_context`)** | Lets the agent drop bulky tool outputs, compact older rounds into its own summary, and pin critical facts instead of hitting silent truncation. |
| **Auto-Compact** | Optional per-workspace. When enabled, the harness compacts the conversation *before* the request is built — no extra model call, so it works on slow or weak local models. |
| **Evolving Workspace Playbook** | Mines verified build and test commands from completed turns into SQLite (`agent_playbook_entries`) with 1-click Approve / Dismiss review in the Inspector. |
| **Full-text workspace search** | SQLite FTS5 with `bm25()` ranking, prefix matching, and accent folding — so `cafe` finds `Café`. Reads *inside* PDFs, Word documents, and spreadsheets, not just filenames. The model gets the same search through the `search_workspace` tool. |
| **Propose–Probe–Compose (`probe_approaches`)** | Runs 2–3 isolated read-only subagent probes to contrast candidate strategies before composing the final answer. |
| **Deterministic Code Knowledge Graph** | Tree-sitter parses symbols, callers, callees, and paths with zero LLM cost — giving both local and frontier models instant structural navigation. Rebuilt **incrementally**: only the files that changed are re-parsed. |
| **Workspace Confinement & Diff Approval** | Symlink-safe path confinement, Claude-Code-compatible `deny`/`ask`/`allow` permission rules, and line-by-line diff review before any disk write. |

---

## Features

### Start in a workspace, immediately

ORBIT ships with a **Default Workspace** at `~/.orbit/workspace`, pinned at the
top of the rail. It always exists, cannot be removed, and is where a first
turn goes without any setup. Add any folder alongside it — a project, a notes
directory, a research folder — and the rail keeps your folders in
recently-opened order.

### Chat, or point it at a folder

**Chat** is a fast conversation with your local model. **Code** turns the same
model into an agent that works inside a folder you choose.

Both modes can hold a workspace, and both modes use it the same way. Pick a
folder in the sidebar and the rail scopes your chats to it; the Inspector
follows suit — **Changes**, **Files**, and **Harness** in Code mode, and
**Summary**, **Files**, and **Search** in Chat mode. A Chat with no workspace
is still a plain conversation: no tools, no memory, no index.

With a workspace attached, Chat mode gets the same read, search, and write
tools as Code mode, under the same permission rules and the same diff
approval. The difference is the *tabs*: Code mode is set up to review and
apply changes, Chat mode is set up to read and study.

### Two modes, two folders, two conversations

Chat and Code each remember **their own** folder and **their own**
conversation. Keep a research folder of notes open in Chat while a codebase
sits in Code, and switching between them restores both — the folder chip, the
transcript, the file list, the `@` mentions.

Picking a folder in the sidebar sets it for the mode you are in. It never
kicks you out of Chat and into Code.

The two lists in the rail never overlap. A chat filed under a folder appears
under **CHATS**; a coding session under the same folder appears under
**SESSIONS**. A session records the mode it was created in, so a chat that
happens to live in your code folder still opens in Chat.

The tools are deliberately file-generic: `read_file`, `list_dir`,
`search_code`, `search_workspace`, `write_file`, `edit_file`, and `run_command`
all act on whatever is in the workspace. That means the same agent that
refactors a Rust crate will summarise a folder of PDFs-as-text, turn meeting
notes into a cleaned-up markdown file, or run a script over a dataset — with the
same diff approval and the same permission rules.

When the workspace contains source code, ORBIT additionally builds a **code
knowledge graph** by parsing it with tree-sitter. No model is involved in
building the graph, so it costs nothing and its facts come from your code
rather than from guesswork.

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

Five systems give the agent its capabilities:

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
  Choose how much scaffolding wraps the model from the toolbar. `Auto`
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
  lessons in the Inspector's Playbook tab; approved entries are injected
  automatically into future sessions for that workspace.
- **Propose–Probe–Compose (`probe_approaches`).** For ambiguous or high-risk
  tasks, the agent can launch 2–3 isolated read-only subagent probes to evaluate
  candidate strategies, then compare them side-by-side before composing the
  final answer.

### Search what is inside, not just what is named

The Inspector's **Search** tab runs full-text search over the whole workspace
using SQLite FTS5. It is not a filename filter — it reads the *contents* of
your files, so a phrase buried in a PDF, a Word document, or a spreadsheet is
just as findable as a folder name.

Results are ranked by relevance (`bm25()`), and the ranking is the reason the
first hit is usually the one you wanted. The matching is deliberately forgiving:

| You type | It finds |
| :--- | :--- |
| `cafe` | `Café` — accents are folded, so you don't have to remember them |
| `doc` | `document` — the last word is matched as a prefix |
| `kubernetes clus` | `Kubernetes Cluster` — every term is a prefix match |

Text is extracted from Markdown, source code, plain text, PDF, DOCX, XLSX,
PPTX, and RTF. Files over 10 MiB are skipped rather than truncated, and
hidden files, symlinks, and unreadable directories are passed over without
aborting the scan. The scan is bounded at 10,000 files.

The same index backs the `search_workspace` tool, so the model can search the
workspace itself rather than reading files one at a time — ask it "what is in
this folder about X?" and it goes and finds out.

> **One dependency worth knowing about.** ORBIT links the *system* SQLite
> library rather than bundling its own, and full-text search needs SQLite
> compiled with FTS5. macOS and most Linux distributions ship such a build; if
> yours does not, the Search tab says so plainly instead of failing with a SQL
> error.

### Thinking that decides for itself

Reasoning effort used to be a hardcoded on/off flag, which is wrong in both
directions: "what does this function do" burns reasoning it does not need, and a
genuinely hard question gets the same shallow treatment as a one-liner.

In **Auto** (the default), ORBIT classifies each request and picks a level:

| Signal | Effect |
| :--- | :--- |
| You asked it to think through / analyse something | Forces **High** |
| Hard subjects — architecture, race conditions, migrations, performance | Raises the level |
| Multi-step requests ("…and then…", "first, …") | Raises the level |
| A request it will have to *act* on, with tools available | Raises the level |
| A short factual question | Lowers the level |

The decision is made **once per turn**, before the first request, and holds for
every round of that turn — a turn never changes depth halfway through. A model
that cannot reason is never asked to.

You can override it any time: a **Thinking** control in the composer
(`Auto` / `Off` / `Low` / `Medium` / `High`), the `/think` slash command, and
the choice persists across sessions.

Each backend spells the level its own way — Ollama takes `think: "low"` (and
`think: false` for off), while an OpenAI-compatible server takes
`reasoning_effort: "low"` — so the two never exchange a value the other would
reject.

### Keep, fork, and archive sessions

Sessions are saved locally, so a conversation survives closing the app. The
rail lists them grouped by the day they were last updated. A session can be
**forked** — the fork starts as a copy of the transcript at that point — or
**archived**, which files it away without losing it. An archived session can be
restored from the rail's archive toggle. Archiving or deleting a session with a
turn still running is refused, so a reply that is still coming is never hidden
mid-flight.

### Connect an external OpenAI-compatible API

Point ORBIT at any server that speaks the OpenAI chat-completions API —
OpenAI itself, but also LM Studio, vLLM, llama.cpp's server, Together, Groq,
and others. Several providers can be saved side by side and each is listed
with the model it serves. The API key is stored in the local SQLite database
and is **never sent back to the frontend**: the settings form only learns
whether a key is set, so it can mask the field without ever holding the value.

### Manage your storage

**Settings → Storage Management** reports the database and index sizes and
offers a checkpoint/compact action. The code graph cache can be cleared from
the same place.

---

## Using ORBIT

1. **Pick a workspace.** The pinned **Default Workspace** (`~/.orbit/workspace`)
   is always there; add any folder from the workspace dropdown. Selecting a
   folder builds its code knowledge graph in the background, when it has code
   to index.
2. **Choose a model and a harness profile.** Pick a model — local Ollama or an
   external provider — and a **Harness** profile (`Auto`, `Hybrid`, `FreeHand`,
   or `Guided`) in the top bar. Watch the live resource meter above the composer.
3. **Ask.** Type in the composer. Slash commands (`/help`, `/clear`,
   `/compact`, `/think`, `/profile`, `/probe`, `/playbook`, `/permissions`,
   `/diff`) and `@file` mentions work in the input.
4. **Review every change.** A file change shows a diff and waits for your
   approval before it touches the disk. A command that is not covered by an
   allow rule asks first.
5. **Keep what worked.** Approve the lessons ORBIT mines from your completed
   turns, and they are injected into future sessions for that workspace.

Assistant math supports standard LaTeX delimiters: `$a^2+b^2=c^2$` for inline
expressions and `$$\sum_{i=1}^{n} i$$` for display equations. Every assistant
answer carries a copy button.

---

## Current limitations

These features are either not available yet or have the constraints noted:

| Feature | Status |
|---|---|
| In-app Ollama model download/management | ❌ Models are installed through Ollama |
| External API key storage | 🔵 The key is kept in the local SQLite database, not the OS keychain |
| In-app file preview | ❌ Not started |
| Settings & window state that persist | 🔵 Window size, position, and maximized state persist across restarts (`window-state.json`); chat/UI toggles reset per session |
| Agent file editing | 🔵 The agent can write and edit files with a diff approval per action, and run commands under allow/ask/deny rules; it cannot delete, move, or rename files |
| Agent subagents | 🔵 `explore` and `plan` ship built in; custom agents live in `.orbit/agents/*.md` |
| Code graph languages | 🔵 Rust, TypeScript/TSX, JavaScript, and Python are parsed; other files are ignored |
| Workspace search | 🔵 Needs an FTS5-enabled SQLite (the system library — macOS and most Linux distros ship one); scanned PDFs and images need Tesseract and Poppler installed |
| Session archive | 🔵 Local to the machine; there is no cross-device sync |

---

## Tech stack

| Layer | Choice |
|---|---|
| Shell | Tauri 2 |
| Frontend | React 19, TypeScript 6, Vite 8, React Markdown, remark-gfm, remark-math, rehype-katex, KaTeX |
| Icons | Lucide React |
| Backend | Rust (edition 2024) |
| Local AI | Ollama through a loopback-only Rust HTTP client |
| Storage | SQLite via Rust `sqlx` — one pool, WAL-tuned. Links the **system** SQLite library, so it must be an **FTS5-enabled** build (macOS and most Linux distributions ship one) |
| Code parsing | tree-sitter (Rust, TypeScript/TSX, JavaScript, Python) |

No database server or Docker; the app makes no cloud AI requests.

---

## Getting started

### Prerequisites

- **Node.js** 20+ (developed against v24) and npm
- **Rust** stable with `cargo` (developed against 1.99)
- **Ollama** to use local models; install it from <https://ollama.com/>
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

Ollama must be running while you chat. Then install the app dependencies and
launch ORBIT:

```bash
npm install
npm run tauri dev
```

### Build a release

```bash
npm run tauri build
```

The installers land in `src-tauri/target/release/bundle/`.

### Tests

```bash
npm test                # frontend, with the plain node --test runner
npx tsc --noEmit        # type check
cd src-tauri && cargo test
```

---

## How it works

### Where your data lives

A single SQLite database in the OS application-data directory, under the
identifier `com.ashenarc.orbit`:

| OS | Path |
|---|---|
| macOS | `~/Library/Application Support/com.ashenarc.orbit/orbit.db` |
| Linux | `~/.local/share/com.ashenarc.orbit/orbit.db` |
| Windows | `%APPDATA%\com.ashenarc.orbit\orbit.db` |

Alongside it you'll see `orbit.db-wal` and `orbit.db-shm`, which are normal SQLite
write-ahead-log files, as well as `window-state.json`, which remembers the
window's size, position, and maximized state between sessions. Everything is
local and readable with any SQLite tool:

```bash
sqlite3 "$HOME/Library/Application Support/com.ashenarc.orbit/orbit.db" \
  "SELECT COUNT(*) FROM agent_sessions;"
```

To reset ORBIT completely, quit the app and delete that directory.

### Schema

```sql
workspaces             (path TEXT PRIMARY KEY, name TEXT, is_default INTEGER, created_at TEXT, last_opened_at TEXT)
agent_sessions         (id TEXT PRIMARY KEY, title TEXT, workspace TEXT, model TEXT,
                        mode TEXT NOT NULL DEFAULT 'code',
                        archived INTEGER NOT NULL DEFAULT 0, archived_at TEXT,
                        created_at TEXT, updated_at TEXT)
agent_messages         (id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT, tool_calls TEXT,
                        model TEXT)
agent_project_memory   (workspace TEXT PRIMARY KEY, content TEXT, updated_at TEXT)
agent_permissions      (workspace TEXT PRIMARY KEY, allow TEXT, ask TEXT, deny TEXT, updated_at TEXT)
agent_playbook_entries (id TEXT PRIMARY KEY, workspace TEXT, category TEXT, lesson TEXT,
                        evidence TEXT, status TEXT, hit_count INTEGER, created_at TEXT, updated_at TEXT)
agent_auto_compact     (workspace TEXT PRIMARY KEY, enabled INTEGER, threshold_percent INTEGER, updated_at TEXT)
agent_external_provider   (id INTEGER PRIMARY KEY, base_url TEXT, api_key TEXT, model TEXT, updated_at TEXT)
agent_external_providers  (provider_id TEXT PRIMARY KEY, base_url TEXT, api_key TEXT, model TEXT)
code_nodes             (node_key TEXT PRIMARY KEY, scope_id TEXT, kind TEXT, label TEXT, file_path TEXT, ...)
code_edges             (scope_id TEXT, source_key TEXT, target_key TEXT, relation TEXT, provenance TEXT, ...)
code_file_state        (scope_id TEXT, file_path TEXT, fingerprint TEXT, PRIMARY KEY (...))
code_scope_state       (scope_id TEXT PRIMARY KEY, fingerprint TEXT)
workspace_files        (workspace TEXT, path TEXT, name TEXT, kind TEXT, size_bytes INTEGER,
                        modified_at INTEGER, content TEXT, indexed_at INTEGER,
                        PRIMARY KEY (workspace, path))
workspace_files_fts    (FTS5: path UNINDEXED, name, content — unicode61 remove_diacritics 2)
```

### Six deliberate engineering decisions

These each fix a real bug that was reproduced, not a hypothetical:

**1. One database, one owner.** The app used to have a dual bridge: a
JavaScript-side SQL plugin *and* Rust commands, both pointing at the same
database file. Two writers meant two connection pools, and a `BEGIN` issued by
one could land on a different connection than the statements that followed it.
The JavaScript bridge is gone. Every write now goes through a Rust command and
a single `sqlx` pool, so a transaction is always on one connection.

**2. WAL mode, and a busy timeout that actually applies.** WAL is a persistent
property of the database file and lets reads proceed during a write. The pool
also sets `busy_timeout` per connection, so a concurrent writer waits instead
of failing outright.

**3. The code graph is rebuilt incrementally.** A workspace fingerprint alone
meant every rebuild re-parsed every file. Each file now carries its own
fingerprint (length and modification time) in `code_file_state`, so a rebuild
re-parses only the files that changed, and the nodes and edges of a changed or
deleted file are removed before the new ones are written. Parsing runs in
parallel across files.

**4. The agent's blast radius is bounded by construction.** The agent
never receives a path it can act on directly: every path a model supplies is
resolved by `Workspace`, which canonicalizes it, rejects `..` syntactically,
refuses symlinks *before* canonicalizing (canonicalizing first would resolve
the link away and make the check a no-op), and verifies containment in the
workspace root. Tools are dispatched only if their name is on a fixed registry,
so an unknown tool cannot be reached by name. File writes and shell commands are
gated by allow/ask/deny permission rules and per-action diff approval, and there
is no delete, move, or rename tool.

**5. Compaction never orphans a tool result.** A tool message whose assistant
message was dropped is a rejected turn on an OpenAI-compatible server. The
conversation is split into *atomic units* — an assistant's tool calls and their
results are one unit that cannot be cut in half — so both pairing invariants
hold after a compaction. The same split now backs the model's own
`compact_history`, which previously cut at a raw message index.

**6. The harness decides, deterministically.** Reasoning effort and
auto-compaction are decided in Rust, from the request itself, before the model
call. No extra round trip, so both behave identically on a slow local model
and a frontier API, and neither depends on the model noticing it should
manage its own budget.

---

## Project structure

```
orbit/
├── src/                      # React frontend
│   ├── App.tsx               # UI shell, navigation, workspaces, sessions, settings
│   ├── App.css               # dark theme
│   ├── components/
│   │   ├── AgentCodeBlock.tsx       # Syntax-highlighted code blocks in agent transcripts
│   │   ├── CustomSelect.tsx         # Themed dropdown selector (Harness, Thinking, models, modes)
│   │   ├── DiffView.tsx             # Line-diff renderer for write-approval cards
│   │   ├── ExternalApiSettings.tsx  # External OpenAI-compatible API settings panel
│   │   └── UpdateBanner.tsx         # App update notice
│   ├── features/
│   │   ├── console/
│   │   │   ├── HarnessConsole.tsx   # Console shell and turn lifecycle
│   │   │   ├── useAgentStream.ts    # Streaming engine (rAF-batched publishing)
│   │   │   ├── Composer.tsx         # Message composer, slash commands, file mentions
│   │   │   ├── MessageItem.tsx      # Transcript message rendering
│   │   │   ├── ApprovalCard.tsx     # Write/command approval card
│   │   │   ├── ConsoleTopbar.tsx    # Title, workspace switcher, and mode-aware index/graph badge
│   │   │   └── ResourceMeter.tsx    # Live context/round/time meter
│   │   ├── workspaces/
│   │   │   └── WorkspaceRail.tsx    # Workspace picker, session list, archive
│   │   ├── inspector/
│   │   │   ├── InspectorDrawer.tsx  # Mode-dependent tabs: changes/files/harness, summary/search
│   │   │   ├── SummaryPanel.tsx     # Workspace digest for Chat mode
│   │   │   └── SearchPanel.tsx      # Debounced FTS5 workspace search
│   │   ├── settings/
│   │   │   └── SettingsPage.tsx     # Provider, storage, and app settings
│   │   └── palette/
│   │       └── CommandPalette.tsx   # The ⌘K palette
│   └── lib/
│       ├── agentSessions.ts         # session/transcript helpers, date grouping (+ tests)
│       ├── agentMemory.ts           # project-instructions panel helpers (+ tests)
│       ├── permissions.ts           # permission rule editor helpers (+ tests)
│       ├── diff.ts                  # write-approval diff helpers (+ tests)
│       ├── subagents.ts             # subagent definition and display helpers (+ tests)
│       ├── externalProvider.ts      # external OpenAI-compatible provider helpers (+ tests)
│       ├── transcript.ts            # transcript merge helpers (+ tests)
│       ├── thinking.ts              # thinking-policy helpers and labels (+ tests)
│       ├── autoCompact.ts           # auto-compact clamping and labels (+ tests)
│       ├── modelLabel.ts            # model badge label helpers (+ tests)
│       ├── searchQuery.ts           # FTS5 query sanitising (+ tests)
│       ├── workspaceSearch.ts       # search panel helpers (+ tests)
│       └── slashCommands.ts         # slash-command definitions (+ tests)
├── public/
│   └── orbit-explainer-with-audio.mp4   # demo video
└── src-tauri/                # Rust backend
    ├── src/lib.rs            # Tauri command registration and shared state
    ├── src/db.rs             # SQLite pool, schema, and column migrations
    ├── src/search.rs         # FTS5 index: schema, bm25 queries, folder scanning, summaries
    ├── src/extraction.rs     # text extraction for PDF, DOCX, XLSX, PPTX, RTF, and OCR
    ├── src/window_state.rs   # persistent window size, position, and maximized state
    ├── src/code_graph/       # tree-sitter code knowledge graph: extraction, assembly, incremental rebuilds, queries
    ├── src/agent/            # agent harness: profiles, meter, context, thinking, autocompact, playbook, probe, tools, permissions, memory, subagents, sessions
    ├── src/providers/        # Provider trait and Ollama + OpenAI-compatible implementations
    ├── capabilities/         # Tauri 2 permissions
    └── tauri.conf.json
```

**Limits to be aware of:** the agent reads at most 400 lines or 20,000 characters
per file, runs at most 25 tool rounds and 8 tool calls per round per turn, and
is confined to the workspace folder you chose. A write is capped at 1 MiB.

---

## Roadmap

| Phase | Scope | Status |
|---|---|---|
| **1 · Desktop foundation** | Tauri 2 app, dark UI, settings, local SQLite database | ✅ Complete |
| **2 · Local AI & Knowledge Base** | Ollama chat, streaming, thinking traces, hybrid BM25 + vector RAG, Strict KB mode | 🗄️ Removed in v0.2 (harness-first pruning) |
| **3 · File intelligence & Graph** | Persistent folder indexing, FTS5 search, document extraction/OCR, file watching, interactive Knowledge Graph | 🔄 FTS5 search and document extraction restored in v0.2.1; the interactive Knowledge Graph remains pruned |
| **4 · Agent & Code Graph** | Workspace-confined agent, Tree-Sitter Code Knowledge Graph, diff-approved edits, permission rules, project memory, subagents, external OpenAI-compatible APIs | ✅ Complete |
| **5 · Next-Gen Harness (FreeHand × Harness²)** | Adaptive Harness Profiles (`Auto`/`Hybrid`/`FreeHand`/`Guided`), live resource meter, self-managed context (`manage_context`), Evolving Workspace Playbook, Propose–Probe–Compose (`probe_approaches`) | ✅ Shipped |
| **6 · Harness-first consolidation** | One Rust core and one SQLite pool, incremental code graph, session archive and date grouping, lazy-loaded panels, rAF-batched streaming | ✅ Shipped (v0.2) |
| **7 · Self-deciding reasoning** | Harness-side thinking policy that classifies each turn and picks an effort level, provider-level reasoning support, optional auto-compaction | ✅ Shipped (v0.2.1) |
| **8 · Public releases** | Signed cross-platform installers for macOS (`aarch64`/`x86_64`), Windows, and Linux via GitHub Actions | ✅ Automated |
| **9 · Research workspace** | Chat mode with workspaces, FTS5 full-text search, document extraction/OCR, `search_workspace` tool, per-answer model badge | ✅ Shipped (v0.2.1) |
| **10 · Split workspace** | Chat and Code each keep their own folder and their own conversation; sessions record their mode | ✅ Shipped (v0.2.1) |
| **11 · Next up** | In-app file previews, OS keychain API key storage, isolated git-worktree write probes | 🔵 Planned |

---

## Design principles

1. **Local by default.** ORBIT makes no cloud requests of its own; chat connects
   only to the local Ollama service at loopback. An external API is something
   you point ORBIT at explicitly, and it stays optional.
2. **Your files stay yours.** File contents are never uploaded by ORBIT; the
   database is a local SQLite file you can inspect or delete.
3. **Boring, dependable technology.** SQLite and Rust rather than a stack of services.
4. **One owner per concern.** One database, one pool, one write path. A second
   writer is a second set of bugs.
5. **Degrade gracefully.** A locked folder, a corrupt file, a huge directory: the app
   skips it and tells you, rather than failing wholesale.
6. **A workspace, not a use case.** The agent's tools act on whatever files are
   in the folder you chose. Code is what the code graph adds; it is not what the
   product is limited to.

---

## Inspiration & References

ORBIT's agent harness builds on ideas from open research and engineering in the agent ecosystem:

- **[Claude Code](https://github.com/anthropics/claude-code)** (Anthropic) — inspired ORBIT's `allow`/`ask`/`deny` permission rule syntax, `CLAUDE.md` / `AGENTS.md` workspace instructions, and isolated subagent delegation.
- **[FreeHand](https://github.com/microsoft/FreeHand)** (Microsoft Research) — inspired ORBIT's minimalist `FreeHand` / `Hybrid` harness profiles, live resource meter (`[METER]`), and self-managed context (`manage_context`).
- **[Harness²](https://github.com/google-research/harness2)** (Google Research) — inspired ORBIT's two-level recursive self-improvement: task-level *Propose–Probe–Compose* (`probe_approaches`) and harnessing-level *Evolving Workspace Playbooks*.

---

## License

ORBIT is licensed under the MIT License. See the [LICENSE](LICENSE) file for details.
