<p align="center">
  <img src="public/orbit-lockup.png" alt="ORBIT" width="420" />
</p>

<p align="center">
  <strong>Open Recursive Base for Intelligent Tooling</strong><br />
  <em>Your private, offline-first AI workspace &amp; agent harness.</em>
</p>

<p align="center">
  <a href="RELEASES.md"><img alt="Version" src="https://img.shields.io/badge/version-v0.4.1-8B7CF6?style=for-the-badge&labelColor=0B0B0C"></a>
  <a href="https://github.com/tyroruyk/orbit"><img alt="Tauri + Rust" src="https://img.shields.io/badge/Tauri_2-Rust_+_React-FF8A2A?style=for-the-badge&labelColor=0B0B0C"></a>
  <a href="https://ollama.com"><img alt="Local Ollama" src="https://img.shields.io/badge/Ollama-Local_First-0E9FD8?style=for-the-badge&labelColor=0B0B0C"></a>
  <a href="LICENSE"><img alt="License: Apache 2.0" src="https://img.shields.io/badge/license-Apache_2.0-3A78FF?style=for-the-badge&labelColor=0B0B0C"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#the-idea">The idea</a> ·
  <a href="#capabilities">Capabilities</a> ·
  <a href="#models-and-providers">Providers</a> ·
  <a href="ARCHITECTURE.md">Architecture</a> ·
  <a href="RELEASES.md">Releases</a>
</p>

> **Local-first by default.** Everything runs on your machine in a single WAL-mode SQLite database, with no account and no telemetry. Works offline with **Ollama** or with any **OpenAI-compatible** endpoint.

<p align="center">
  <img src="public/screenshot.png" alt="ORBIT desktop workspace" width="880" />
</p>

---

## Install

Supported platforms: **macOS** (Apple Silicon & Intel), **Linux**, and **Windows** via Tauri 2.

Download the latest preview from [GitHub Releases](https://github.com/tyroruyk/orbit/releases), or build from source:

```bash
git clone https://github.com/tyroruyk/orbit.git && cd orbit
npm install
npm run tauri dev      # run in development
npm run tauri build    # build native desktop app
```

> **macOS unsigned builds:** if macOS blocks the preview app, clear the quarantine flag once:
> ```bash
> xattr -cr /Applications/orbit.app
> ```

---

## Quick start

1. **Launch ORBIT** — start immediately in **General Chat** or the pinned **Default Workspace** (`~/.orbit/workspace`).
2. **Add any folder** — click **Add workspace folder…** or **drag & drop** a folder onto the window.
3. **Pick a mode** — **Chat** (private Q&A + folder RAG) or **Code** (autonomous agent harness with tools, diff-first edits, and Tree-Sitter Code Graph).
4. **Choose a model** — local **Ollama** models appear automatically; load or unload them in **Settings → Runtime**. Configure external APIs, model visibility, and ordering in **Settings → Providers**.

---

## The idea

Most AI tools force a choice between a cloud coding agent and a local chat app. ORBIT combines both in one fast native desktop workspace:

| Layer | What ORBIT does |
|---|---|
| **Sustained Autopilot** | Up to 500 tool rounds per turn, exponential-backoff retries on rate limits, stuck-loop detection, and crash-safe draft recovery. |
| **CLI-First Cross-Platform Core (Freehand)** | Auto-probes host OS, shell (`bash`/`powershell`), and fast CLI tools (`rg`, `fd`, `git`, `pdftotext`, `cargo`, `node`, `python`) on startup, exposing a factual resource meter, model-set timeouts, and editable `transcript.json`. |
| **Persistent Todos** | Agent-managed SQLite task list integrated into the live round meter bar — survives context auto-compaction and app restarts. |
| **Large-Doc Small-Model RAG** | Metadata-first indexing with `pdftotext`-first safe PDF extraction (32 MiB in-process cap + panic guard), hybrid FTS5 + embedding search, and `doc_toc` / `doc_search` / `doc_read_range` tools so even 3B–4B models can read huge PDFs & docs without crashing. |
| **Tree-Sitter Code Graph** | Incremental AST symbol & call graph for **Rust, TypeScript/TSX, JavaScript, Python, Java, C, C++, and C#** (up to 8 MiB per handwritten source file with automatic minified/generated sniffing). |
| **Evolving Playbook & Auto-Evolution** | Combines **Harness²** (8-component tree validator + Experience Reflector filtering non-confounded lessons into SQLite) with **AlphaEvolve** core primitives (`evolve_runs` / `evolve_candidates` / `evolve_meta_prompts`, `SEARCH/REPLACE` diffs, island sampling, auto-detected `cargo test` / `npm test` / `pytest` / `go test`). |

---

## Capabilities

- **Two Independent Modes**: **Chat** and **Code** each keep their own workspace list, active folder, and conversation history.
- **Native Designer Document Generation & Reading**: Generate styled **PDF, Word (`.docx`), PowerPoint (`.pptx`), and Excel (`.xlsx`)** files locally in pure Rust with zero external dependencies (`modern`, `executive`, `editorial`, `dark`, `forest`, and `minimal` themes, custom brand accent colors, cover pages, KPI metric cards, callout boxes, 6 PowerPoint slide layouts, and formatted Excel sheets with banners, zebra striping, frozen headers, auto-filters, currency/percent formats, and formulas). Directly read PDF, DOCX, PPTX (including speaker notes), XLSX (with tab names), and RTF files via `read_file` in both Chat and Code modes.
- **Session File & Image Attachments**: Attach PDF, DOCX, PPTX, XLSX, RTF, Markdown, source code, plain text, and images directly to any Chat or Code session (native picker or clipboard paste), persisted in SQLite across restarts.
- **Diff-First Editing & Undo**: Collapsible **Edited files** summary (`+added` / `-removed` lines) and per-turn file restore.
- **Agent Skills**: Discover and manage compatible `SKILL.md` skills, install or create them, and invoke their instructions progressively from the agent.
- **MCP & `.mcpb` Bundles**: Connect local `stdio` or remote `HTTP/SSE` Model Context Protocol servers (`~/.orbit/mcp.json`, `.orbit/mcp.json`, `.mcp.json`) or import `.mcpb` bundles directly in **Settings → MCP**.
- **Built-In Git (`Version` Tab)**: Split-pane Git working tree (branch switcher & creation, stage/unstage/discard, inline file diffs, commit, pull, push, `git init`) paired with commit history and pending approvals.
- **Model Memory Controls**: See which local Ollama models are resident, then load one or unload it to free memory from Settings.
- **Tool Alias Compatibility**: Common model-generated tool aliases resolve to ORBIT's canonical tools, keeping undo and diff history consistent.
- **Live Telemetry**: Dynamic model context windows, live `Working for` / `Worked for` turn duration badge, and clickable round meter bar.
- **Zero-Loss Reliability**: Periodic draft checkpointing (`localStorage` + SQLite), partial-answer preservation on mid-stream errors with one-click **Retry / Continue**, and pool-wide SQLite `busy_timeout`.

---

## Models and providers

| Provider | Setup |
|---|---|
| **Ollama (Local)** | Auto-detected at `http://127.0.0.1:11434` — zero config. |
| **OpenAI-Compatible APIs** | Add OpenAI, OpenRouter, Groq, LM Studio, vLLM, or Together in **Settings → Providers**. |
| **Visibility & Order** | Tick/untick models and drag-and-drop to reorder providers and models. |

---

## Development

```bash
npm run build                                    # TypeScript + Vite production build
cargo test --manifest-path src-tauri/Cargo.toml  # Rust unit & integration tests
```

See [ARCHITECTURE.md](ARCHITECTURE.md) for the full system design and [RELEASES.md](RELEASES.md) for version history.

---

## Inspirations

- **Claude Code** — slash commands, permission rules, diff-first editing, `CLAUDE.md`, and session ergonomics.
- **FreeHand** — minimalist model-driven execution, live resource metering, and self-managed context.
- **Harness²** — recursive self-improvement via propose–probe–compose and evolving workspace playbooks.
- **AlphaEvolve** — `EVOLVE-BLOCK` evolutionary code discovery, `SEARCH/REPLACE` diffs, island sampling, and automatic evaluator detection.
- **Tree-sitter & Ollama** — deterministic local AST code graphs and private offline inference.

---

## License

Apache License 2.0. See [LICENSE](LICENSE). Created by [Avishek Dutta](https://tyroruyk.github.io/) at [Ashen Arc Labs](https://ashenarc.com/labs).
