import { useEffect, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  ArrowLeft,
  Download,
  ExternalLink,
  RefreshCw,
  Trash2,
} from "lucide-react";
import ExternalApiSettings from "../../components/ExternalApiSettings";
import type { UpdaterState } from "../../components/UpdateBanner";
import type {
  AgentModel,
  ExternalProviderConfig,
} from "../../lib/externalProvider";
import type { ModelPreferences } from "../../lib/modelPreferences";
import type {
  AppMode,
  CommandMode,
  HarnessProfile,
  HarnessStorageStats,
} from "../../lib/types";

type SettingsPageProps = {
  fontScale: number;
  ollamaReady: boolean;
  harnessProfile: HarnessProfile;
  commandMode: CommandMode;
  externalProviders: ExternalProviderConfig[];
  allModels: AgentModel[];
  modelPrefs: ModelPreferences;
  onModelPrefsChange: (prefs: ModelPreferences) => void;
  /**
   * The mode the app returns to when the user leaves Settings.
   *
   * The back button names its destination, so it has to follow the mode the
   * user came from rather than a fixed label.
   */
  mode: AppMode;
  updater: UpdaterState;
  onFontScaleChange: (scale: number) => void;
  onHarnessProfileChange: (profile: HarnessProfile) => void;
  onCommandModeChange: (mode: CommandMode) => void;
  onProvidersChanged: () => void;
  onBack: () => void;
};

const FONT_SCALES = [
  { label: "Small", value: 0.9 },
  { label: "Default", value: 1 },
  { label: "Large", value: 1.1 },
  { label: "XL", value: 1.2 },
];

const PROFILES: Array<{ value: HarnessProfile; label: string; detail: string }> = [
  {
    value: "auto",
    label: "Auto",
    detail: "Uses Guided for local Ollama models and Hybrid for frontier APIs.",
  },
  {
    value: "hybrid",
    label: "Hybrid",
    detail: "Lean prompt paired with the deterministic Tree-Sitter code graph.",
  },
  {
    value: "freeHand",
    label: "FreeHand",
    detail: "Minimalist prompt with shell execution and self-managed context.",
  },
  {
    value: "guided",
    label: "Guided",
    detail: "Full structured tool suite and explicit step-by-step guidance.",
  },
];

const COMMAND_MODES: Array<{ value: CommandMode; label: string }> = [
  { value: "autopilot", label: "Autopilot" },
  { value: "approve", label: "Approve each" },
  { value: "rules", label: "Permission rules" },
];

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

// Module-level cache so reopening Settings paints storage metrics in 0ms with zero layout shift.
let cachedStorageStats: HarnessStorageStats | null = null;

export default function SettingsPage({
  fontScale,
  ollamaReady,
  harnessProfile,
  commandMode,
  externalProviders,
  allModels,
  modelPrefs,
  onModelPrefsChange,
  mode,
  updater,
  onFontScaleChange,
  onHarnessProfileChange,
  onCommandModeChange,
  onProvidersChanged,
  onBack,
}: SettingsPageProps) {
  const [stats, setStats] = useState<HarnessStorageStats | null>(
    () => cachedStorageStats
  );
  const [busy, setBusy] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    invoke<HarnessStorageStats>("get_storage_stats")
      .then((s) => {
        cachedStorageStats = s;
        if (!cancelled) setStats(s);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, []);

  async function handleCompact() {
    setBusy("compact");
    setNotice(null);
    try {
      const next = await invoke<HarnessStorageStats>("compact_storage");
      cachedStorageStats = next;
      setStats(next);
      setNotice(`Compacted database to ${formatBytes(next.dbFileBytes)}.`);
    } catch (error) {
      setNotice(`Compact failed: ${String(error)}`);
    } finally {
      setBusy(null);
    }
  }

  async function handleClearCodeGraph() {
    setBusy("graph");
    setNotice(null);
    try {
      const next = await invoke<HarnessStorageStats>("clear_code_graph_cache");
      cachedStorageStats = next;
      setStats(next);
      setNotice(
        "Cleared cached code graph data. It rebuilds automatically when a workspace opens."
      );
    } catch (error) {
      setNotice(`Clear failed: ${String(error)}`);
    } finally {
      setBusy(null);
    }
  }

  return (
    <section className="settings-page" aria-label="Settings">
      <header className="settings-topbar">
        <button type="button" className="settings-back-btn" onClick={onBack}>
          <ArrowLeft size={14} />
          <span>Back to {mode === "chat" ? "Chat" : "Code"}</span>
        </button>

        <nav className="settings-anchor-nav" aria-label="Settings sections">
          <a href="#settings-runtime">Runtime</a>
          <a href="#settings-harness">Harness</a>
          <a href="#settings-providers">Providers</a>
          <a href="#settings-storage">Storage</a>
          <a href="#settings-updates">Updates</a>
        </nav>
      </header>

      <div className="settings-scroll">
        <div className="settings-container">
          <div className="settings-page-header">
            <h1>Settings</h1>
            <p className="settings-wordmark">
              ORBIT — Open Recursive Base for Intelligent Tooling
            </p>
            <p>
              Configure local execution, Harness defaults, external model APIs, and
              on-device SQLite storage.
            </p>
          </div>

          {/* 1. Local Runtime & Display */}
          <section id="settings-runtime" className="settings-section">
            <div className="settings-section-head">
              <h2>Runtime and display</h2>
              <p>
                Workspaces, transcripts, and playbooks remain local on this machine
                unless you explicitly select an external API model.
              </p>
            </div>

            <div className="settings-row">
              <div className="settings-row-label">
                <strong>Local Ollama server</strong>
                <span>
                  {ollamaReady
                    ? "Connected at 127.0.0.1:11434"
                    : "Offline. Start Ollama to run local models."}
                </span>
              </div>
              <div className="settings-row-control">
                <span
                  className="settings-status-indicator"
                  data-ready={ollamaReady}
                >
                  <span className="settings-status-dot" />
                  {ollamaReady ? "Connected" : "Offline"}
                </span>
                <button
                  type="button"
                  className="secondary-button"
                  onClick={onProvidersChanged}
                >
                  <RefreshCw size={13} />
                  Refresh
                </button>
              </div>
            </div>

            <div className="settings-row">
              <div className="settings-row-label">
                <strong>Interface scale</strong>
                <span>Adjust text and control density across the workspace.</span>
              </div>
              <div className="settings-row-control">
                <div className="segmented-control" role="radiogroup" aria-label="Interface scale">
                  {FONT_SCALES.map((opt) => (
                    <button
                      key={opt.value}
                      type="button"
                      role="radio"
                      aria-checked={fontScale === opt.value}
                      className={`segmented-btn ${
                        fontScale === opt.value ? "active" : ""
                      }`}
                      onClick={() => onFontScaleChange(opt.value)}
                    >
                      {opt.label}
                    </button>
                  ))}
                </div>
              </div>
            </div>
          </section>

          {/* 2. Harness Defaults */}
          <section id="settings-harness" className="settings-section">
            <div className="settings-section-head">
              <h2>Harness defaults</h2>
              <p>
                Default behavior for new sessions. Per-workspace playbook entries,
                permission rules, and instructions live in the right Inspector panel
                (<code>⌘\</code>).
              </p>
            </div>

            <div className="settings-row settings-row-stack">
              <div className="settings-row-label">
                <strong>Execution profile</strong>
                <span>Controls prompt scaffolding and available tool surface.</span>
              </div>
              <div className="profile-list" role="radiogroup" aria-label="Execution profile">
                {PROFILES.map((p) => {
                  const selected = harnessProfile === p.value;
                  return (
                    <button
                      key={p.value}
                      type="button"
                      role="radio"
                      aria-checked={selected}
                      className={`profile-list-row ${selected ? "active" : ""}`}
                      onClick={() => onHarnessProfileChange(p.value)}
                    >
                      <span className="profile-radio" aria-hidden="true" />
                      <span className="profile-list-name">{p.label}</span>
                      <span className="profile-list-detail">{p.detail}</span>
                    </button>
                  );
                })}
              </div>
            </div>

            <div className="settings-row">
              <div className="settings-row-label">
                <strong>Command execution policy</strong>
                <span>How shell commands are gated before running in a workspace.</span>
              </div>
              <div className="settings-row-control">
                <div
                  className="segmented-control"
                  role="radiogroup"
                  aria-label="Command execution policy"
                >
                  {COMMAND_MODES.map((m) => (
                    <button
                      key={m.value}
                      type="button"
                      role="radio"
                      aria-checked={commandMode === m.value}
                      className={`segmented-btn ${
                        commandMode === m.value ? "active" : ""
                      }`}
                      onClick={() => onCommandModeChange(m.value)}
                    >
                      {m.label}
                    </button>
                  ))}
                </div>
              </div>
            </div>
          </section>

          {/* 3. External API Providers */}
          <section id="settings-providers" className="settings-section">
            <div className="settings-section-head">
              <h2>External providers</h2>
              <p>
                Connect OpenAI-compatible endpoints (OpenAI, OpenRouter, Groq,
                vLLM, LM Studio) alongside local Ollama models.
              </p>
            </div>
            <ExternalApiSettings
              initialProviders={externalProviders}
              allModels={allModels}
              modelPrefs={modelPrefs}
              onModelPrefsChange={onModelPrefsChange}
              onChanged={() => onProvidersChanged()}
            />
          </section>

          {/* 4. Local Storage (Semantic Evidence Table) */}
          <section id="settings-storage" className="settings-section">
            <div className="settings-section-head">
              <h2>Local storage</h2>
              <p>
                Single WAL-mode SQLite database owned by the Rust core. Original
                workspace files on disk are never deleted by storage actions.
              </p>
            </div>

            <div className="settings-table-wrap">
              <table className="settings-table">
                <thead>
                  <tr>
                    <th scope="col">Store</th>
                    <th scope="col">Scope</th>
                    <th scope="col" className="num">
                      Records
                    </th>
                  </tr>
                </thead>
                <tbody>
                  <tr>
                    <td>Workspaces</td>
                    <td>Saved project workspace folders</td>
                    <td className="num">
                      {stats ? stats.workspaceCount.toLocaleString() : "—"}
                    </td>
                  </tr>
                  <tr>
                    <td>Sessions</td>
                    <td>Saved Harness conversation threads</td>
                    <td className="num">
                      {stats ? stats.sessionCount.toLocaleString() : "—"}
                    </td>
                  </tr>
                  <tr>
                    <td>Messages</td>
                    <td>Persisted prompts, responses, and tool traces</td>
                    <td className="num">
                      {stats ? stats.messageCount.toLocaleString() : "—"}
                    </td>
                  </tr>
                  <tr>
                    <td>Playbook</td>
                    <td>Evolving workspace lessons and verified commands</td>
                    <td className="num">
                      {stats ? stats.playbookCount.toLocaleString() : "—"}
                    </td>
                  </tr>
                  <tr>
                    <td>Code graph</td>
                    <td>Deterministic Tree-Sitter symbols and call edges</td>
                    <td className="num">
                      {stats
                        ? `${stats.codeNodeCount.toLocaleString()} / ${stats.codeEdgeCount.toLocaleString()}`
                        : "—"}
                    </td>
                  </tr>
                </tbody>
                <tfoot>
                  <tr>
                    <td colSpan={2}>
                      Database file{" "}
                      {stats && (
                        <code className="settings-db-path" title={stats.dbPath}>
                          {stats.dbPath}
                        </code>
                      )}
                    </td>
                    <td className="num">
                      {stats ? formatBytes(stats.dbFileBytes) : "—"}
                    </td>
                  </tr>
                </tfoot>
              </table>
            </div>

            <div className="storage-actions">
              <button
                type="button"
                className="secondary-button"
                disabled={busy !== null}
                onClick={() => void handleCompact()}
              >
                <RefreshCw
                  size={13}
                  className={busy === "compact" ? "spin" : ""}
                />
                Compact database
              </button>
              <button
                type="button"
                className="secondary-button"
                disabled={busy !== null}
                onClick={() => void handleClearCodeGraph()}
              >
                <Trash2 size={13} />
                Clear code graph cache
              </button>
            </div>

            {notice && (
              <p className="settings-notice" role="status">
                {notice}
              </p>
            )}
          </section>

          {/* 5. Software Updates */}
          <section id="settings-updates" className="settings-section">
            <div className="settings-section-head">
              <h2>Updates</h2>
              <p>
                Signed updates are published via GitHub Releases and checked
                automatically on startup.
              </p>
            </div>

            <div className="settings-row">
              <div className="settings-row-label">
                <strong>
                  ORBIT v{updater.currentVersion ?? "0.2.7"}
                </strong>
                <span>
                  {updater.status === "checking"
                    ? "Checking for updates…"
                    : updater.status === "up-to-date"
                      ? "You're on the latest version."
                      : updater.status === "available"
                        ? `Version v${updater.version ?? ""} is available.`
                        : updater.status === "downloading"
                          ? updater.progress !== null
                            ? `Downloading v${updater.version ?? ""}… ${updater.progress}%`
                            : `Downloading v${updater.version ?? ""}…`
                          : updater.status === "ready"
                            ? `Version v${updater.version ?? ""} is ready to install.`
                            : updater.status === "error"
                              ? updater.error || "Could not check for updates."
                              : "Automatic update checks run on startup."}
                </span>
              </div>

              <div className="settings-row-control">
                {updater.status === "available" && (
                  <button
                    type="button"
                    className="primary-button"
                    onClick={() => void updater.installUpdate()}
                  >
                    <Download size={13} />
                    Update now
                  </button>
                )}

                {updater.status === "ready" && (
                  <button
                    type="button"
                    className="primary-button"
                    onClick={() => void updater.restartApp()}
                  >
                    <RefreshCw size={13} />
                    Restart to update
                  </button>
                )}

                {updater.status !== "ready" && (
                  <button
                    type="button"
                    className="secondary-button"
                    disabled={
                      updater.status === "checking" ||
                      updater.status === "downloading"
                    }
                    onClick={() => void updater.checkForUpdate(true)}
                  >
                    <RefreshCw
                      size={13}
                      className={updater.status === "checking" ? "spin" : ""}
                    />
                    {updater.status === "checking"
                      ? "Checking…"
                      : updater.status === "downloading"
                        ? "Downloading…"
                        : "Check for updates"}
                  </button>
                )}
              </div>
            </div>

            {updater.status === "downloading" && (
              <div className="settings-update-progress">
                <div className="update-banner-progress-track">
                  <div
                    className="update-banner-progress-fill"
                    style={{ width: `${updater.progress ?? 100}%` }}
                  />
                </div>
                <span className="update-banner-progress-label">
                  {updater.progress !== null
                    ? `${updater.progress}%`
                    : "Downloading…"}
                </span>
              </div>
            )}

            {updater.notes &&
              (updater.status === "available" ||
                updater.status === "ready") && (
                <div className="settings-update-notes">
                  <div className="settings-update-notes-label">
                    Release notes · v{updater.version}
                  </div>
                  <div className="settings-update-notes-md">
                    <ReactMarkdown remarkPlugins={[remarkGfm]}>
                      {updater.notes}
                    </ReactMarkdown>
                  </div>
                </div>
              )}
          </section>

          {/* Quiet Footer */}
          <footer className="settings-footer">
            <span>
              ORBIT Harness · v{updater.currentVersion ?? "0.2.7"} · Local-first
              private workspace
            </span>
            <button
              type="button"
              className="settings-link-btn"
              onClick={() => void openUrl("https://github.com/tyroruyk/orbit")}
            >
              <span>github.com/tyroruyk/orbit</span>
              <ExternalLink size={12} />
            </button>
          </footer>
        </div>
      </div>
    </section>
  );
}
