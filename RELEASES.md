# Releases

All notable changes and features in **ORBIT** are documented in this file.

> **Note:** Earlier preview versions (`v0.0.1` – `v0.1.4`) did not have dedicated release notes. `v0.1.5` serves as the first documented baseline and summarizes all features shipped in ORBIT to date.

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
