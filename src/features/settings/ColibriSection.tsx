import { useCallback, useEffect, useMemo, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  AlertTriangle,
  Check,
  ChevronRight,
  Copy,
  Download,
  ExternalLink,
  FolderOpen,
  Loader2,
  Play,
  RefreshCw,
  Square,
  Stethoscope,
  Terminal,
} from "lucide-react";
import {
  buildHfDownloadCommand,
  COLIBRI_SIZE_FILTERS,
  COLIBRI_SPECIALIZATION_TABS,
  colibriStatusBadgeLabel,
  colibriSubtitle,
  CURATED_COLIBRI_MODELS,
  filterCuratedColibriModels,
  formatColibriBytes,
  getColibriStatus,
  installColibriRuntime,
  runColibriDoctor,
  saveColibriSettings,
  scanColibriModels,
  startColibriServer,
  stopColibriServer,
  type ColibriInstallProgress,
  type ColibriModelEntry,
  type ColibriSettings,
  type ColibriSizeTier,
  type ColibriSpecialization,
  type ColibriStatus,
} from "../../lib/colibri";

type ColibriSectionProps = {
  onRuntimeChanged: () => void;
};

let cachedStatus: ColibriStatus | null = null;
let cachedModels: ColibriModelEntry[] = [];

export default function ColibriSection({
  onRuntimeChanged,
}: ColibriSectionProps) {
  const [status, setStatus] = useState<ColibriStatus | null>(() => cachedStatus);
  const [models, setModels] = useState<ColibriModelEntry[]>(() => cachedModels);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [installProgress, setInstallProgress] =
    useState<ColibriInstallProgress | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [doctorOutput, setDoctorOutput] = useState<string | null>(null);
  const [copiedRepo, setCopiedRepo] = useState<string | null>(null);
  const [activeSpecTab, setActiveSpecTab] = useState<
    "all" | ColibriSpecialization
  >("all");
  const [activeSizeFilter, setActiveSizeFilter] = useState<
    "all" | ColibriSizeTier
  >("all");
  const [customRepoText, setCustomRepoText] = useState<string>("");

  // Editable tuning draft synced from loaded settings.
  const [portText, setPortText] = useState<string>("11435");
  const [ctxText, setCtxText] = useState<string>("");
  const [capText, setCapText] = useState<string>("");
  const [extraArgsText, setExtraArgsText] = useState<string>("");
  const [installDirText, setInstallDirText] = useState<string>("");
  const [autoStart, setAutoStart] = useState<boolean>(false);

  const syncDraftFromSettings = useCallback(
    (cfg: ColibriSettings, _hints?: ColibriStatus["deviceHints"]) => {
      setPortText(String(cfg.port || 11435));
      setCtxText(cfg.contextLength ? String(cfg.contextLength) : "");
      setCapText(cfg.cacheCap || "");
      setExtraArgsText(cfg.extraArgs || "");
      setInstallDirText(cfg.installDir || "");
      setAutoStart(cfg.autoStart);
    },
    []
  );

  const refreshAll = useCallback(
    async (syncDraft = false) => {
      try {
        const [nextStatus, nextModels] = await Promise.all([
          getColibriStatus(),
          scanColibriModels(),
        ]);
        cachedStatus = nextStatus;
        cachedModels = nextModels;
        setStatus(nextStatus);
        setModels(nextModels);
        if (syncDraft) {
          syncDraftFromSettings(nextStatus.settings, nextStatus.deviceHints);
        }
      } catch (e) {
        setError(String(e));
      }
    },
    [syncDraftFromSettings]
  );

  useEffect(() => {
    if (cachedStatus) {
      syncDraftFromSettings(cachedStatus.settings);
    }
    void refreshAll(!cachedStatus);
  }, [refreshAll, syncDraftFromSettings]);

  useEffect(() => {
    const unlistenPromise = listen<ColibriInstallProgress>(
      "colibri:install-progress",
      (event) => {
        setInstallProgress(event.payload);
      }
    );
    return () => {
      void unlistenPromise.then((fn) => fn());
    };
  }, []);

  async function handleInstallOrUpdate() {
    setBusyAction("install");
    setError(null);
    setNotice(null);
    try {
      const next = await installColibriRuntime();
      cachedStatus = next;
      setStatus(next);
      syncDraftFromSettings(next.settings);
      setNotice(
        `Installed Colibri${next.installedVersion ? ` ${next.installedVersion}` : ""}.`
      );
      onRuntimeChanged();
    } catch (e) {
      setError(`Install failed: ${String(e)}`);
    } finally {
      setBusyAction(null);
      setInstallProgress(null);
    }
  }

  async function handleLocateInstallDir() {
    try {
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "Select existing Colibri directory (containing `coli`)",
        defaultPath:
          status?.settings.installDir || status?.defaultInstallDir || undefined,
      });
      if (!picked || Array.isArray(picked)) return;
      const base = status?.settings;
      if (!base) return;
      setBusyAction("save");
      setError(null);
      const next = await saveColibriSettings({
        ...base,
        installDir: picked,
      });
      cachedStatus = next;
      setStatus(next);
      syncDraftFromSettings(next.settings);
      setNotice(
        next.installed
          ? `Linked Colibri executable at ${next.coliPath ?? picked}.`
          : `No 'coli' executable found inside ${picked}.`
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleChooseModelsDir() {
    try {
      const targetModelsDir =
        status?.settings.modelsDir || status?.defaultModelsDir || undefined;
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "Select Colibri models folder (local NVMe SSD recommended)",
        defaultPath: targetModelsDir,
      });
      if (!picked || Array.isArray(picked)) return;
      const base = status?.settings;
      if (!base) return;
      setBusyAction("scan");
      setError(null);
      const next = await saveColibriSettings({
        ...base,
        modelsDir: picked,
      });
      const scanned = await scanColibriModels(picked);
      cachedStatus = next;
      cachedModels = scanned;
      setStatus(next);
      setModels(scanned);
      setNotice(
        `Scanned ${picked} (${scanned.length} model container${
          scanned.length === 1 ? "" : "s"
        } found).`
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyAction(null);
    }
  }

  async function handlePickSingleModelContainer() {
    try {
      const targetModelsDir =
        status?.settings.modelsDir || status?.defaultModelsDir || undefined;
      const picked = await openDialog({
        directory: true,
        multiple: false,
        title: "Select a Colibri model container folder",
        defaultPath: targetModelsDir,
      });
      if (!picked || Array.isArray(picked)) return;
      await handleSelectModel(picked);
    } catch (e) {
      setError(String(e));
    }
  }

  async function handleSelectModel(modelPath: string) {
    const base = status?.settings;
    if (!base) return;
    setBusyAction(`model:${modelPath}`);
    setError(null);
    setNotice(null);
    try {
      const next = await saveColibriSettings({
        ...base,
        activeModelPath: modelPath,
      });
      const scanned = await scanColibriModels();
      cachedStatus = next;
      cachedModels = scanned;
      setStatus(next);
      setModels(scanned);
      onRuntimeChanged();
      setNotice(
        next.phase === "running"
          ? `Loaded model container: ${modelPath.split(/[\\/]/).pop()}`
          : `Selected model container: ${modelPath.split(/[\\/]/).pop()}`
      );
    } catch (e) {
      setError(String(e));
      await refreshAll();
    } finally {
      setBusyAction(null);
    }
  }

  async function handleStartStop() {
    if (!status) return;
    const isRunning = status.phase === "running" || status.phase === "starting";
    setBusyAction(isRunning ? "stop" : "start");
    setError(null);
    setNotice(null);
    try {
      const next = isRunning
        ? await stopColibriServer()
        : await startColibriServer();
      cachedStatus = next;
      setStatus(next);
      onRuntimeChanged();
      setNotice(
        next.phase === "running"
          ? `Colibri server running at ${next.baseUrl}`
          : "Colibri server stopped."
      );
    } catch (e) {
      setError(String(e));
      await refreshAll();
    } finally {
      setBusyAction(null);
    }
  }

  async function handleSaveTuning() {
    if (!status) return;
    setBusyAction("save");
    setError(null);
    setNotice(null);
    try {
      const parsedPort = Number.parseInt(portText, 10);
      const parsedCtx = ctxText.trim()
        ? Number.parseInt(ctxText.trim(), 10)
        : null;
      const next = await saveColibriSettings({
        ...status.settings,
        installDir: installDirText.trim(),
        port: Number.isFinite(parsedPort) ? parsedPort : 11435,
        contextLength:
          parsedCtx !== null && Number.isFinite(parsedCtx) ? parsedCtx : null,
        cacheCap: capText.trim(),
        autoStart,
        extraArgs: extraArgsText.trim(),
      });
      cachedStatus = next;
      setStatus(next);
      syncDraftFromSettings(next.settings);
      onRuntimeChanged();
      setNotice("Saved Colibri runtime settings.");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleDoctor() {
    setBusyAction("doctor");
    setError(null);
    try {
      const out = await runColibriDoctor();
      setDoctorOutput(out);
    } catch (e) {
      setError(`Doctor check failed: ${String(e)}`);
    } finally {
      setBusyAction(null);
    }
  }

  async function handleCopyHfCommand(repo: string) {
    const modelsRoot =
      status?.settings.modelsDir ||
      status?.defaultModelsDir ||
      "~/.orbit/colibri-models";
    const cmd = buildHfDownloadCommand(repo, modelsRoot);
    try {
      await navigator.clipboard.writeText(cmd);
      setCopiedRepo(repo);
      window.setTimeout(() => {
        setCopiedRepo((curr) => (curr === repo ? null : curr));
      }, 1800);
    } catch {
      setNotice(cmd);
    }
  }

  const isRunning = status?.phase === "running";
  const isInstalled = status?.installed ?? false;
  const activeModelPath = status?.settings.activeModelPath ?? "";
  const effectiveModelsDir =
    status?.settings.modelsDir ||
    status?.defaultModelsDir ||
    "~/.orbit/colibri-models";

  const filteredCatalog = useMemo(
    () =>
      filterCuratedColibriModels(
        CURATED_COLIBRI_MODELS,
        activeSpecTab,
        activeSizeFilter
      ),
    [activeSpecTab, activeSizeFilter]
  );

  const progressPct =
    installProgress?.totalBytes && installProgress.totalBytes > 0
      ? Math.min(
          100,
          Math.round(
            (installProgress.downloadedBytes * 100) / installProgress.totalBytes
          )
        )
      : null;

  return (
    <>
      <div className="settings-row">
        <div className="settings-row-label">
          <strong>Local Colibri MoE server</strong>
          <span>{colibriSubtitle(status)}</span>
        </div>
        <div className="settings-row-control">
          <span
            className="settings-status-indicator"
            data-ready={isRunning}
          >
            <span className="settings-status-dot" />
            {colibriStatusBadgeLabel(status)}
          </span>

          {!isInstalled ? (
            <>
              <button
                type="button"
                className="primary-button"
                disabled={busyAction !== null}
                onClick={() => void handleInstallOrUpdate()}
              >
                {busyAction === "install" ? (
                  <Loader2 size={13} className="spin" />
                ) : (
                  <Download size={13} />
                )}
                {busyAction === "install" ? "Installing…" : "Install Colibri"}
              </button>
              <button
                type="button"
                className="secondary-button"
                disabled={busyAction !== null}
                onClick={() => void handleLocateInstallDir()}
                title="Point ORBIT at an existing local Colibri checkout or release folder"
              >
                <FolderOpen size={13} />
                Locate…
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                className={isRunning ? "secondary-button" : "primary-button"}
                disabled={
                  busyAction !== null ||
                  (!isRunning && !activeModelPath) ||
                  (!isRunning && status !== null && !status.pythonAvailable)
                }
                title={
                  !isRunning && !activeModelPath
                    ? "Select a Colibri model container below first"
                    : undefined
                }
                onClick={() => void handleStartStop()}
              >
                {busyAction === "start" || busyAction === "stop" ? (
                  <Loader2 size={13} className="spin" />
                ) : isRunning ? (
                  <Square size={13} />
                ) : (
                  <Play size={13} />
                )}
                {busyAction === "start"
                  ? "Starting…"
                  : busyAction === "stop"
                    ? "Stopping…"
                    : isRunning
                      ? "Stop"
                      : "Start"}
              </button>
              <button
                type="button"
                className="secondary-button"
                disabled={busyAction !== null}
                onClick={() => {
                  void refreshAll();
                  onRuntimeChanged();
                }}
              >
                <RefreshCw size={13} />
                Refresh
              </button>
            </>
          )}
        </div>
      </div>

      {installProgress && (
        <div className="colibri-progress-banner" role="status">
          <div className="colibri-progress-top">
            <Loader2 size={13} className="spin" />
            <span>{installProgress.message}</span>
            {progressPct !== null && (
              <span className="colibri-progress-pct">
                {formatColibriBytes(installProgress.downloadedBytes)} /{" "}
                {formatColibriBytes(installProgress.totalBytes ?? 0)} ({progressPct}%)
              </span>
            )}
          </div>
          {progressPct !== null && (
            <div className="colibri-progress-track">
              <div
                className="colibri-progress-fill"
                style={{ width: `${progressPct}%` }}
              />
            </div>
          )}
        </div>
      )}

      <details className="settings-ollama-disclosure">
        <summary className="settings-ollama-summary">
          <ChevronRight size={14} />
          <strong>Colibri models & runtime tuning</strong>
          <span>
            {models.length > 0
              ? `${models.length} container${models.length === 1 ? "" : "s"}`
              : activeModelPath
                ? "1 selected"
                : "Configure models & NVMe streaming"}
          </span>
        </summary>

        <div className="settings-ollama-content">
          {status && !status.pythonAvailable && (
            <p className="colibri-warning-note">
              <AlertTriangle size={13} />
              <span>
                Python 3.10+ was not detected in <code>PATH</code>. Install it
                with <code>{status.deviceHints.pythonInstallCmd}</code>.
              </span>
            </p>
          )}

          {status &&
            !status.deviceHints.libompAvailable &&
            status.deviceHints.libompInstallCmd && (
              <p className="colibri-warning-note">
                <AlertTriangle size={13} />
                <span>
                  Missing OpenMP runtime (<code>libomp</code>) required by
                  prebuilt macOS Colibri engines. Install it with{" "}
                  <code>{status.deviceHints.libompInstallCmd}</code>.
                </span>
              </p>
            )}

          {/* Models root directory */}
          <div className="colibri-folder-bar">
            <div className="colibri-folder-meta">
              <strong>Models folder (fast local NVMe SSD)</strong>
              <code>{effectiveModelsDir}</code>
            </div>
            <div className="colibri-folder-actions">
              <button
                type="button"
                className="secondary-button"
                disabled={busyAction !== null}
                onClick={() => void handleChooseModelsDir()}
              >
                <FolderOpen size={13} />
                Models dir…
              </button>
              <button
                type="button"
                className="secondary-button"
                disabled={busyAction !== null}
                onClick={() => void handlePickSingleModelContainer()}
              >
                Select model…
              </button>
            </div>
          </div>

          {/* Discovered model containers */}
          {models.length === 0 ? (
            <p className="settings-models-empty">
              No Colibri model containers found in <code>{effectiveModelsDir}</code>.
              Download a pre-converted Colibri container to your local SSD using one
              of the commands below, or click <strong>Select model…</strong> to pick an
              existing container directory.
            </p>
          ) : (
            <div className="settings-ollama-model-list">
              {models.map((m) => {
                const isSelected = activeModelPath === m.path;
                const isLoaded = isSelected && isRunning;
                const modelBusy = busyAction === `model:${m.path}`;
                return (
                  <div
                    className="settings-ollama-model"
                    data-loaded={isSelected}
                    key={m.path}
                  >
                    <div className="settings-ollama-model-info">
                      <strong>{m.name}</strong>
                      <span
                        className="settings-ollama-model-state"
                        data-loaded={isLoaded}
                      >
                        <span className="settings-ollama-model-dot" />
                        {isLoaded
                          ? "Serving"
                          : isSelected
                            ? "Selected"
                            : "Available"}
                        {" · "}
                        {formatColibriBytes(m.sizeBytes)}
                        {m.shardCount > 0 ? ` · ${m.shardCount} shards` : ""}
                        {m.architecture ? ` · ${m.architecture}` : ""}
                      </span>
                      {m.looksRemoteOrRemovable && (
                        <span className="colibri-slow-disk-warn">
                          <AlertTriangle size={11} /> Network/cloud path — move to
                          local NVMe SSD for fast expert streaming.
                        </span>
                      )}
                    </div>
                    <button
                      type="button"
                      className="secondary-button settings-ollama-action"
                      disabled={busyAction !== null || isSelected}
                      onClick={() => void handleSelectModel(m.path)}
                    >
                      {modelBusy ? (
                        <Loader2 size={12} className="spin" />
                      ) : isSelected ? (
                        <Check size={12} />
                      ) : (
                        <Play size={12} />
                      )}
                      {isSelected ? "Active" : "Use"}
                    </button>
                  </div>
                );
              })}
            </div>
          )}

          {/* Curated Hugging Face Colibri container catalog (collapsed by default) */}
          <details className="colibri-curated-box">
            <summary className="colibri-curated-top" style={{ cursor: "pointer" }}>
              <div className="colibri-curated-head">
                <ChevronRight size={13} />
                <Terminal size={12} />
                <strong>Download pre-converted Colibri containers (Hugging Face)</strong>
              </div>
              <button
                type="button"
                className="colibri-hf-browse-link"
                onClick={(e) => {
                  e.preventDefault();
                  void openUrl("https://huggingface.co/models?search=colibri-int4");
                }}
              >
                <span>Browse all on HF</span>
                <ExternalLink size={11} />
              </button>
            </summary>

            <div className="settings-models-empty">
              <span>Requires the Hugging Face CLI:</span>
              <ul style={{ margin: "4px 0 0 18px", padding: 0 }}>
                <li>
                  Linux / general: <code>pip install -U huggingface_hub</code>
                </li>
                <li>
                  Windows: <code>py -m pip install -U huggingface_hub</code>
                </li>
                <li>
                  macOS: <code>brew install huggingface-cli</code>
                </li>
              </ul>
            </div>

            <div className="colibri-catalog-controls">
              <div
                className="colibri-spec-tabs"
                role="tablist"
                aria-label="Model specialization"
              >
                {COLIBRI_SPECIALIZATION_TABS.map((tab) => {
                  const selected = activeSpecTab === tab.id;
                  return (
                    <button
                      key={tab.id}
                      type="button"
                      role="tab"
                      aria-selected={selected}
                      className={`colibri-spec-tab ${selected ? "active" : ""}`}
                      onClick={() => setActiveSpecTab(tab.id)}
                    >
                      {tab.label}
                    </button>
                  );
                })}
              </div>

              <div
                className="colibri-size-pills"
                role="group"
                aria-label="Model disk size filter"
              >
                {COLIBRI_SIZE_FILTERS.map((f) => {
                  const active = activeSizeFilter === f.id;
                  return (
                    <button
                      key={f.id}
                      type="button"
                      className={`colibri-size-pill ${active ? "active" : ""}`}
                      onClick={() => setActiveSizeFilter(f.id)}
                    >
                      {f.label}
                    </button>
                  );
                })}
              </div>
            </div>

            {filteredCatalog.length === 0 ? (
              <p className="settings-models-empty">
                No curated containers match this specialization and size filter.
                Switch to <strong>All sizes</strong> to see matching models.
              </p>
            ) : (
              <div className="colibri-curated-list">
                {filteredCatalog.map((preset) => {
                  const copied = copiedRepo === preset.repo;
                  return (
                    <div className="colibri-curated-item" key={preset.repo}>
                      <div className="colibri-curated-info">
                        <div className="colibri-curated-title-row">
                          <strong>{preset.label}</strong>
                          <span className="colibri-badge">{preset.params}</span>
                          <span className="colibri-badge colibri-badge-accent">
                            {preset.approxSize}
                          </span>
                          <span className="colibri-badge">{preset.ramHint}</span>
                        </div>
                        <span>{preset.note}</span>
                        <button
                          type="button"
                          className="colibri-repo-link"
                          onClick={() =>
                            void openUrl(`https://huggingface.co/${preset.repo}`)
                          }
                          title={`Open ${preset.repo} on Hugging Face`}
                        >
                          <code>{preset.repo}</code>
                          <ExternalLink size={10} />
                        </button>
                      </div>
                      <button
                        type="button"
                        className="secondary-button settings-ollama-action"
                        onClick={() => void handleCopyHfCommand(preset.repo)}
                        title={buildHfDownloadCommand(
                          preset.repo,
                          effectiveModelsDir
                        )}
                      >
                        {copied ? <Check size={12} /> : <Copy size={12} />}
                        {copied ? "Copied" : "Copy CLI"}
                      </button>
                    </div>
                  );
                })}
              </div>
            )}

            <div className="colibri-custom-repo-row">
              <input
                type="text"
                value={customRepoText}
                onChange={(e) => setCustomRepoText(e.target.value)}
                placeholder="Custom Hugging Face repo (e.g. Colibri-Engine/MyModel-colibri-int4)"
              />
              <button
                type="button"
                className="secondary-button settings-ollama-action"
                disabled={!customRepoText.trim().includes("/")}
                onClick={() => void handleCopyHfCommand(customRepoText.trim())}
                title={
                  customRepoText.trim()
                    ? buildHfDownloadCommand(
                        customRepoText.trim(),
                        effectiveModelsDir
                      )
                    : "Enter an org/repo ID to copy its download command"
                }
              >
                {copiedRepo === customRepoText.trim() &&
                customRepoText.trim() !== "" ? (
                  <Check size={12} />
                ) : (
                  <Copy size={12} />
                )}
                {copiedRepo === customRepoText.trim() &&
                customRepoText.trim() !== ""
                  ? "Copied"
                  : "Copy CLI"}
              </button>
            </div>
          </details>

          {/* Runtime tuning parameters */}
          <div className="colibri-tuning-grid">
            <label className="colibri-field">
              <span>Port</span>
              <input
                type="number"
                min={1024}
                max={65535}
                value={portText}
                onChange={(e) => setPortText(e.target.value)}
                placeholder="11435"
              />
            </label>
            <label className="colibri-field">
              <span>Context (--ctx; 0 = auto)</span>
              <input
                type="number"
                min={0}
                step={1024}
                value={ctxText}
                onChange={(e) => setCtxText(e.target.value)}
                placeholder="Auto (RAM-aware)"
              />
            </label>
            <label className="colibri-field">
              <span>Expert cache (--cap slots/layer)</span>
              <input
                type="text"
                inputMode="numeric"
                value={capText}
                onChange={(e) => setCapText(e.target.value)}
                placeholder="0 = Auto"
              />
            </label>
            <label className="colibri-field">
              <span>Extra CLI flags</span>
              <input
                type="text"
                value={extraArgsText}
                onChange={(e) => setExtraArgsText(e.target.value)}
                placeholder="Optional flags"
              />
            </label>
          </div>
          <p className="colibri-tuning-note">
            Automatic mode budgets available RAM and tunes CPU threads. A cache
            cap is a number of slots per layer, not a memory size.
          </p>

          <label className="colibri-field">
            <span>Custom Colibri install folder (leave blank for managed ~/.orbit/colibri)</span>
            <input
              type="text"
              value={installDirText}
              onChange={(e) => setInstallDirText(e.target.value)}
              placeholder={status?.defaultInstallDir || "~/.orbit/colibri"}
            />
          </label>

          <div className="colibri-tuning-footer">
            <label className="colibri-checkbox">
              <input
                type="checkbox"
                checked={autoStart}
                onChange={(e) => setAutoStart(e.target.checked)}
              />
              <span>Auto-start Colibri when ORBIT launches</span>
            </label>

            <div className="colibri-footer-btns">
              {isInstalled && (
                <>
                  <button
                    type="button"
                    className="secondary-button"
                    disabled={busyAction !== null}
                    onClick={() => void handleDoctor()}
                  >
                    {busyAction === "doctor" ? (
                      <Loader2 size={13} className="spin" />
                    ) : (
                      <Stethoscope size={13} />
                    )}
                    Doctor
                  </button>
                  <button
                    type="button"
                    className="secondary-button"
                    disabled={busyAction !== null}
                    onClick={() => void handleInstallOrUpdate()}
                  >
                    <Download size={13} />
                    Update binary
                  </button>
                </>
              )}
              <button
                type="button"
                className="primary-button"
                disabled={busyAction !== null}
                onClick={() => void handleSaveTuning()}
              >
                Save settings
              </button>
            </div>
          </div>

          {doctorOutput && (
            <pre className="colibri-log-box" aria-label="Colibri doctor output">
              {doctorOutput}
            </pre>
          )}

          {status && status.logs.length > 0 && (
            <details className="colibri-logs-details">
              <summary>Server logs ({status.logs.length} lines)</summary>
              <pre className="colibri-log-box">{status.logs.join("\n")}</pre>
            </details>
          )}

          {error && (
            <p className="settings-notice colibri-error-text" role="alert">
              {error}
            </p>
          )}
          {notice && (
            <p className="settings-notice" role="status">
              {notice}
            </p>
          )}
        </div>
      </details>
    </>
  );
}
