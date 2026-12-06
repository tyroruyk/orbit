# ORBIT

**A private, local AI workspace that connects language models with your own files.**

ORBIT is an offline-first desktop application. Your files, index, and chat stay
on your machine. There is no telemetry, account, or cloud API; chat connects
only to the local Ollama service.

Created by Avishek Dutta · [Website](https://tyroruyk.github.io/) ·
[GitHub](https://github.com/tyroruyk/orbit)

> **Status: early development (v0.1.0).** ORBIT provides local file indexing,
> full-text search, curated knowledge bases, and offline chat through Ollama.
> See [What it can do today](#what-it-can-do-today) for current limits.

---

## What it can do today

### Index your folders, persistently

Point ORBIT at one or more folders and it walks them recursively in Rust, recording
every file's name, path, extension, and size, plus bounded extracted text for
searchable documents. The index is written to a local SQLite database, so **it
survives closing and reopening the app** — no rescan on startup.

The scanner is built to be resilient rather than brittle:

- Skips hidden files and directories (`.git`, `.DS_Store`, …)
- Never follows symbolic links
- **Skips unreadable directories instead of failing** — a single `Permission denied`
  subfolder is reported in the UI and everything else is still indexed
- Deduplicates overlapping roots (indexing `~/docs` and `~/docs/notes` won't double-count)
- Caps a scan at **10,000 files** and tells you when it truncated
- Fails only when a root folder itself doesn't exist

### Search filenames and document text with FTS5

Search is backed by SQLite's **FTS5** full-text engine with **bm25 relevance
ranking**, not a linear string scan. Search covers filenames, paths, and locally
extracted text from common documents:

- Matches as you type — prefix search means `chem` finds `Chemistry_Midterm_Guide.pdf`
- Accent-insensitive — `cafe` finds `Café`
- Works with non-Latin scripts, including Indic scripts like `বাংলা`
- Results ranked by relevance, not alphabetically
- Debounced (120 ms) so typing doesn't fire a query per keystroke

Plain-text and source files are indexed when they contain readable text. ORBIT
also extracts text from PDF, DOCX, XLSX, PPTX, and RTF files. Image-only PDFs
are OCR'd with the system's Tesseract and Poppler (`pdftoppm`) installations.
Common image files are OCR'd too, including pictures embedded in DOCX and PPTX.
OCR uses English by default. Install Tesseract with English language data; install
Poppler as well to OCR scanned PDFs. If either tool is missing, regular document
text is still indexed and OCR limitations are reported during scanning.
On macOS, install both with `brew install tesseract poppler`; on Debian or Ubuntu,
install `tesseract-ocr tesseract-ocr-eng poppler-utils`. On Windows, install
Tesseract and Poppler and make their command-line tools available on `PATH`.
Individual documents are limited to 10 MiB for extraction and 256 KiB of indexed
text; each scan stores at most 24 MiB of extracted text. Extraction errors and
content limits are reported without dropping file metadata.

Search input is **sanitised, not passed through**. Nearly every character a user
naturally types is an FTS5 operator: `"`, `(`, `-`, `:`, `^`, `*`, and bare
`AND` / `OR` / `NEAR` either raise a syntax error or silently change the query's
meaning. ORBIT splits input into terms, quotes each one, and appends `*`. See
[`src/lib/searchQuery.ts`](src/lib/searchQuery.ts).

### Chat with local Ollama models

ORBIT connects only to Ollama at `127.0.0.1:11434`; prompts are not sent to a
cloud provider. Install Ollama and download a model once (for example,
`ollama pull <model-name>`). After the model is installed, inference works
offline while Ollama is running. Select any installed model in the chat view.

Optionally select a Knowledge Base to retrieve relevant indexed excerpts for
each question. ORBIT uses local FTS5 search, sends only those excerpts to the
local model, and shows which files were used. This is lexical retrieval, not
embedding-based semantic search. Assistant responses stream as the local model
generates them and render Markdown such as headings, lists, tables, and code.
Conversations are currently kept for the current app session only.

### Manage your index

Indexed folders appear as a collapsed directory tree. Expand folders to browse
their subfolders and files; each folder shows its file count and can be removed,
which also deletes its files and rebuilds the search index in one transaction.
Open any indexed file from the tree or search results with its system-default app.
While ORBIT is running, indexed folders are watched recursively. Added, edited,
renamed, and deleted files trigger a debounced re-index; changes are not watched
while the app is closed.

### Build knowledge bases from your files

Create local collections for a course, project, client, or other area of work.
Add files from the file browser or collection manager without moving or copying
them, then remove sources or delete a collection whenever it is no longer
useful. Collections are curated source sets for collection-aware chat; they do
not move or copy the original files.

### What it can **not** do yet

These are planned, not present. Please don't file them as bugs:

| Feature | Status |
|---|---|
| In-app Ollama model download/management | ❌ Models are installed through Ollama |
| Persistent chat history | ❌ Chats last for the current app session |
| In-app file preview | ❌ Not started |
| Semantic search / embeddings | ❌ Not started; current retrieval uses FTS5 |
| Settings that persist | ❌ The Settings page is currently informational |

---

## Tech stack

| Layer | Choice |
|---|---|
| Shell | Tauri 2 |
| Frontend | React 19, TypeScript 6, Vite 8 |
| Icons | Lucide React |
| Backend | Rust (edition 2024) |
| Local AI | Ollama through a loopback-only Rust HTTP client |
| Storage | SQLite **3.54.1**, bundled and statically linked |
| Search | SQLite FTS5 (built into the bundled SQLite) |
| PDF/Office parsers and OCR | pdf-extract, zip, roxmltree, system Tesseract + Poppler |

No database server or Docker; the app makes no cloud AI requests.

---

## Getting started

### Prerequisites

- **Node.js** 20+ (developed against v24) and npm
- **Rust** stable with `cargo` (developed against 1.99)
- Platform toolchain:
  - macOS: Xcode Command Line Tools
  - Windows: MSVC Build Tools + WebView2
  - Linux: `webkit2gtk4.1`, `libappindicator3`, `librsvg2`, and standard build tools

Full per-platform instructions: <https://tauri.app/start/prerequisites/>

### Run it

```bash
npm install
npm run tauri dev
```

The first Rust build takes a few minutes; later builds are incremental.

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

These installers are currently unsigned. Configure platform signing and
notarization before presenting macOS or Windows builds as trusted public
installers; otherwise users may see operating-system security warnings. OCR
also relies on system-installed Tesseract, and scanned-PDF OCR additionally
requires Poppler. Those runtime tools are not bundled by the workflows.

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

Alongside it you'll see `orbit.db-wal` and `orbit.db-shm` — normal SQLite
write-ahead-log files. Everything is local and readable with any SQLite tool:

```bash
sqlite3 "$HOME/Library/Application Support/com.ashenarc.orbit/orbit.db" \
  "SELECT COUNT(*) FROM files;"
```

To reset ORBIT completely, quit the app and delete that directory.

### Schema

```sql
folders    (path TEXT PRIMARY KEY, added_at TEXT NOT NULL)
files      (path TEXT PRIMARY KEY, name TEXT, extension TEXT, size INTEGER, content TEXT)
files_fts  -- FTS5 virtual table over files(name, path, content)
index_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)
knowledge_bases (id TEXT PRIMARY KEY, name TEXT UNIQUE, created_at TEXT)
knowledge_base_files (knowledge_base_id TEXT, file_path TEXT, PRIMARY KEY (...))
```

`files_fts` is an **external-content** FTS5 table (`content='files'`): it stores only
the inverted index and reads indexed text from `files`. The cost is that it must
be rebuilt after `files` changes.

### Three deliberate engineering decisions

These each fix a real bug that was reproduced, not a hypothetical:

**1. Scans degrade, they don't abort.** The original scanner returned an error on the
first unreadable directory, which — because the index is only written after a
successful scan — destroyed the user's entire existing index. It now collects
`skipped` paths and continues.

**2. Writes are serialised through a queue.** The Tauri SQL plugin wraps sqlx's
connection pool (10 connections) and exposes no transaction API. Each `execute()`
borrows *whichever* connection is free, so a naive `BEGIN` … `COMMIT` can land on two
different connections — the `BEGIN` locks one while the next statement fails with
`SQLITE_BUSY` on another. Concurrent writes also collide directly, because SQLite
allows exactly one writer. Both were reproduced: **2 of 8 concurrent writes succeeded
without a queue, 8 of 8 with it.** All multi-statement writes now run through
`withWriteLock` in [`src/lib/database.ts`](src/lib/database.ts).

**3. WAL mode, but not `busy_timeout`.** WAL is a persistent property of the database
file and lets reads proceed during a write — verified to survive across pooled
connections. `busy_timeout` is **per-connection** and therefore cannot be relied on
through a connection pool, which is why the write queue above is the real fix.

---

## Project structure

```
orbit/
├── src/                      # React frontend
│   ├── App.tsx               # UI shell, navigation, index/search state
│   ├── ChatPage.tsx          # Local Ollama chat and knowledge-base context
│   ├── KnowledgeBasePage.tsx # Local knowledge-base collections and sources
│   ├── App.css               # dark theme
│   └── lib/
│       ├── database.ts       # SQLite data layer, schema, write queue
│       ├── searchQuery.ts    # pure FTS5 query builder
│       └── searchQuery.test.ts
└── src-tauri/                # Rust backend
    ├── src/lib.rs            # scan_folders command + scanner tests
    ├── src/extraction.rs     # local document text extraction + tests
    ├── capabilities/         # Tauri 2 permissions
    └── tauri.conf.json
```

The `database.ts` module exposes a few helpers (`saveFolders`, `saveFiles`,
`clearIndex`, `rebuildSearchIndex`) that are implemented and tested but not yet wired
to UI controls — available for the settings/index-management work ahead.

**Limits to be aware of:** the scan caps at 10,000 files; extraction is limited to
10 MiB per source file, 256 KiB of text per file, and 24 MiB per scan; spreadsheets
are limited to 50,000 cells; search terms are capped at 8 per query; the folder tree
renders up to 300 expanded file rows and search shows up to 300 ranked results.

---

## Roadmap

| Phase | Scope | Status |
|---|---|---|
| **1 · Desktop foundation** | Tauri app, dark UI, settings, local database | ✅ Complete |
| **2 · Local AI** | Ollama chat, model selection, streaming; saved history remains | 🔵 Core chat available |
| **3 · File intelligence** | Folder selection, indexing, full-text search, document extraction/OCR, file watching, **previews** | 🔵 Previews pending |
| **4 · AI knowledge base** | Knowledge-base Q&A with lexical retrieval; embeddings and semantic search remain | 🔵 Lexical retrieval available |
| **5 · Productivity** | Summarisation, writing/code assistant | ⬜ Not started |
| **6 · Public release** | Packaging for macOS/Windows/Linux, docs, releases | ⬜ Not started |

Next up: persistent chat history and semantic retrieval.

---

## Design principles

1. **Local by default.** ORBIT makes no cloud requests; chat connects only to
   the local Ollama service at loopback.
2. **Your files stay yours.** File contents are never uploaded; the index is a local
   SQLite file you can inspect or delete.
3. **Boring, dependable technology.** SQLite and Rust rather than a stack of services.
4. **Degrade gracefully.** A locked folder, a corrupt file, a huge directory — the app
   skips it and tells you, rather than failing wholesale.

---

## License

Not yet chosen. A license will be added before the first public release.
