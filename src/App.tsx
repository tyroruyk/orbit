import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import { ContextMenu } from "./components/ContextMenu";
import { FolderPlus } from "lucide-react";
import "./App.css";
import { UpdateBanner, useUpdater } from "./components/UpdateBanner";
import HarnessConsole from "./features/console/HarnessConsole";
import CommandPalette from "./features/palette/CommandPalette";
import WorkspaceRail from "./features/workspaces/WorkspaceRail";
import type { ArtifactItem } from "./lib/artifacts";

// The Settings view, Inspector drawer, and Artifact panel are only needed on
// demand, so they are split out of the initial bundle and fetched when opened.
const ArtifactPanel = lazy(
  () => import("./features/artifacts/ArtifactPanel")
);
const InspectorDrawer = lazy(
  () => import("./features/inspector/InspectorDrawer")
);
const SettingsPage = lazy(() => import("./features/settings/SettingsPage"));
import {
  listAgentModels,
  listExternalProviders,
  type AgentModel,
  type ExternalProviderConfig,
} from "./lib/externalProvider";
import {
  applyModelPreferences,
  loadModelPreferences,
  saveModelPreferences,
  type ModelPreferences,
} from "./lib/modelPreferences";
import {
  isWorkspaceVisibleInMode,
  reconcileModeWorkspaceScope,
  resolveInitialChatScope,
  sessionBelongsToScope,
  sessionTargetMode,
} from "./lib/modeScope";
import type {
  AgentSession,
  AppMode,
  CommandMode,
  HarnessProfile,
  IndexSummary,
  InspectorTab,
  ModeScope,
  ModeScopes,
  PendingApproval,
  TopbarIndexStats,
  WorkspaceEntry,
  WorkspaceFileEntry,
} from "./lib/types";
import {
  defaultThinkingPolicy,
  normalizeThinkingPolicy,
  type ThinkingPolicy,
} from "./lib/thinking";

const FONT_SCALE_KEY = "orbit.fontScale";
const PROFILE_KEY = "orbit.harnessProfile";
const COMMAND_MODE_KEY = "orbit.commandMode";
const APP_MODE_KEY = "orbit.appMode";
const LAST_WORKSPACE_KEY = "orbit.lastWorkspace";
const CHAT_WORKSPACE_KEY = "orbit.workspace.chat";
const CODE_WORKSPACE_KEY = "orbit.workspace.code";
const CHAT_SESSION_KEY = "orbit.session.chat";
const CODE_SESSION_KEY = "orbit.session.code";
/** Records that Chat was pointed at the "no folder" scope on purpose. */
const NO_FOLDER_KEY = "orbit.workspace.chat.noFolder";
const CACHED_MODELS_KEY = "orbit.cachedModels";
const MODE_WORKSPACES_KEY = "orbit.modeWorkspaces";

function loadModeWorkspaces(): Record<AppMode, string[]> {
  try {
    const raw = window.localStorage.getItem(MODE_WORKSPACES_KEY);
    if (!raw) return { code: [], chat: [] };
    const parsed = JSON.parse(raw) as Partial<Record<AppMode, string[]>>;
    return {
      code: Array.isArray(parsed.code) ? parsed.code : [],
      chat: Array.isArray(parsed.chat) ? parsed.chat : [],
    };
  } catch {
    return { code: [], chat: [] };
  }
}

function saveModeWorkspaces(map: Record<AppMode, string[]>): void {
  try {
    window.localStorage.setItem(MODE_WORKSPACES_KEY, JSON.stringify(map));
  } catch {}
}
const LAST_MODEL_KEY = "orbit.lastModelKey";
const THINKING_POLICY_KEY = "orbit.thinkingPolicy";

function readCachedModels(): AgentModel[] {
  try {
    const raw = window.localStorage.getItem(CACHED_MODELS_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

function readStoredNumber(key: string, fallback: number): number {
  try {
    const raw = window.localStorage.getItem(key);
    const parsed = raw ? Number(raw) : NaN;
    return Number.isFinite(parsed) ? parsed : fallback;
  } catch {
    return fallback;
  }
}

function readStoredString<T extends string>(key: string, fallback: T): T {
  try {
    const raw = window.localStorage.getItem(key);
    return (raw as T) || fallback;
  } catch {
    return fallback;
  }
}

/** The saved thinking policy, or the default when there is none to read. */
function readStoredThinkingPolicy(): ThinkingPolicy {
  try {
    const raw = window.localStorage.getItem(THINKING_POLICY_KEY);
    if (!raw) return defaultThinkingPolicy();
    return normalizeThinkingPolicy(JSON.parse(raw));
  } catch {
    return defaultThinkingPolicy();
  }
}

/** The localStorage key a mode's folder is remembered under. */
function workspaceKeyFor(mode: AppMode): string {
  return mode === "chat" ? CHAT_WORKSPACE_KEY : CODE_WORKSPACE_KEY;
}

/** The localStorage key a mode's conversation is remembered under. */
function sessionKeyFor(mode: AppMode): string {
  return mode === "chat" ? CHAT_SESSION_KEY : CODE_SESSION_KEY;
}

/** A remembered conversation id, or null when there is none. */
function readStoredSessionId(key: string): string | null {
  const raw = readStoredString<string>(key, "");
  return raw.trim().length > 0 ? raw : null;
}

/**
 * Seed the per-mode scopes from what was stored.
 *
 * Before the split there was one folder for the whole app. That folder seeds
 * both modes, so neither is left without somewhere to work. The legacy key is
 * left on disk on purpose: a user can run an older build against the same
 * profile, and removing it would break that.
 */
function readInitialScopes(): ModeScopes {
  const legacy = readStoredString<string>(LAST_WORKSPACE_KEY, "");
  const chatPath = readStoredString<string>(CHAT_WORKSPACE_KEY, "");
  const codePath = readStoredString<string>(CODE_WORKSPACE_KEY, "");
  const modeWorkspaces = loadModeWorkspaces();

  // Chat starts in General Chat ("no folder") unless a valid Chat folder was
  // explicitly chosen. It never inherits Code's legacy workspace.
  const initialChat = resolveInitialChatScope(
    chatPath,
    chatScopeChosen(),
    modeWorkspaces.chat
  );

  return {
    chat: {
      ...initialChat,
      sessionId: readStoredSessionId(CHAT_SESSION_KEY),
    },
    code: {
      workspacePath: codePath || legacy,
      sessionId: readStoredSessionId(CODE_SESSION_KEY),
    },
  };
}

/**
 * Whether the user has ever pointed Chat at the "no folder" scope.
 *
 * The choice is recorded under its own key rather than by writing an empty
 * folder, because an empty folder is also what a mode that was never set
 * looks like.
 */
function chatScopeChosen(): boolean {
  try {
    return window.localStorage.getItem(NO_FOLDER_KEY) === "1";
  } catch {
    return false;
  }
}

/** Remember a mode's folder and conversation. */
function persistScope(mode: AppMode, scope: ModeScope): void {
  try {
    window.localStorage.setItem(workspaceKeyFor(mode), scope.workspacePath);
    window.localStorage.setItem(sessionKeyFor(mode), scope.sessionId ?? "");
    if (mode === "chat") {
      if (scope.noFolderChosen) {
        window.localStorage.setItem(NO_FOLDER_KEY, "1");
      } else {
        window.localStorage.removeItem(NO_FOLDER_KEY);
      }
    }
  } catch {
    // Ignore storage errors.
  }
}

/** Placeholder shown while a lazily-loaded panel is still being fetched. */
function ViewFallback({ label }: { label: string }) {
  return (
    <div className="view-fallback" role="status">
      <span className="view-fallback-dot" />
      <span>{label}</span>
    </div>
  );
}

/** Keeps the inspector's width while its chunk is loading. */
function InspectorFallback() {
  return (
    <aside className="inspector-drawer inspector-loading" aria-busy="true">
      <div className="view-fallback">
        <span className="view-fallback-dot" />
        <span>Loading inspector…</span>
      </div>
    </aside>
  );
}

export default function App() {
  const updater = useUpdater();
  const [fontScale, setFontScale] = useState<number>(() =>
    readStoredNumber(FONT_SCALE_KEY, 1)
  );
  const [mode, setMode] = useState<AppMode>(() =>
    readStoredString<AppMode>(APP_MODE_KEY, "code")
  );
  const [railCollapsed, setRailCollapsed] = useState(false);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [inspectorTab, setInspectorTab] = useState<InspectorTab>(() =>
    readStoredString<AppMode>(APP_MODE_KEY, "code") === "chat"
      ? "summary"
      : "changes"
  );
  const [activeView, setActiveView] = useState<"console" | "settings">(
    "console"
  );
  const [paletteOpen, setPaletteOpen] = useState(false);

  const [workspaces, setWorkspaces] = useState<WorkspaceEntry[]>([]);
  const [modeWorkspacePaths, setModeWorkspacePaths] = useState<
    Record<AppMode, string[]>
  >(loadModeWorkspaces);
  const modeWorkspacePathsRef = useRef(modeWorkspacePaths);
  modeWorkspacePathsRef.current = modeWorkspacePaths;
  const visibleWorkspaces = useMemo(
    () =>
      workspaces.filter((w) =>
        isWorkspaceVisibleInMode(w, mode, modeWorkspacePaths)
      ),
    [workspaces, modeWorkspacePaths, mode]
  );
  // Chat and Code each remember their own folder and their own conversation,
  // so a research folder can stay open in Chat while a codebase is open in
  // Code. One object keyed by mode makes cross-mode clobbering impossible:
  // changing the mode never writes to the scopes.
  const [scopes, setScopes] = useState<ModeScopes>(readInitialScopes);
  const [sessions, setSessions] = useState<AgentSession[]>([]);
  const [sessionsLoaded, setSessionsLoaded] = useState(false);
  const [runningSessionId, setRunningSessionId] = useState<string | null>(null);

  const [models, setModels] = useState<AgentModel[]>(readCachedModels);
  const [modelPrefs, setModelPrefs] = useState<ModelPreferences>(
    loadModelPreferences
  );
  const visibleModels = useMemo(
    () => applyModelPreferences(models, modelPrefs),
    [models, modelPrefs]
  );
  const handleModelPrefsChange = useCallback((next: ModelPreferences) => {
    setModelPrefs(next);
    saveModelPreferences(next);
  }, []);
  const [selectedModelKey, setSelectedModelKey] = useState<string>(() =>
    readStoredString<string>(LAST_MODEL_KEY, "")
  );
  const [supportsVision, setSupportsVision] = useState(false);
  const [externalProviders, setExternalProviders] = useState<
    ExternalProviderConfig[]
  >([]);
  const [ollamaReady, setOllamaReady] = useState(false);
  const [colibriReady, setColibriReady] = useState(false);

  const [harnessProfile, setHarnessProfile] = useState<HarnessProfile>(() =>
    readStoredString<HarnessProfile>(PROFILE_KEY, "auto")
  );
  const [commandMode, setCommandMode] = useState<CommandMode>(() =>
    readStoredString<CommandMode>(COMMAND_MODE_KEY, "autopilot")
  );
  const [thinkingPolicy, setThinkingPolicy] = useState<ThinkingPolicy>(
    readStoredThinkingPolicy
  );

  // The file list is per mode: Chat's mentions must never offer Code's files.
  const [workspaceFilesByMode, setWorkspaceFilesByMode] = useState<
    Record<AppMode, WorkspaceFileEntry[]>
  >({ chat: [], code: [] });
  // Code mode indexes the tree-sitter code graph; Chat mode indexes the
  // workspace full-text search index. Each mode keeps its own stats and
  // in-flight flag so switching modes never blanks the badge.
  const [graphStatsByMode, setGraphStatsByMode] = useState<
    Record<AppMode, TopbarIndexStats | null>
  >({ chat: null, code: null });
  const [isBuildingGraphByMode, setIsBuildingGraphByMode] = useState<
    Record<AppMode, boolean>
  >({ chat: false, code: false });
  const graphStats = graphStatsByMode[mode];
  const isBuildingGraph = isBuildingGraphByMode[mode];
  const [pendingApprovals, setPendingApprovals] = useState<PendingApproval[]>(
    []
  );
  const [playbookNonce, setPlaybookNonce] = useState(0);
  const [composerInsertText, setComposerInsertText] = useState<string | null>(
    null
  );

  // A mirror of the scopes, so a handler can read the current value without
  // taking it as a dependency.
  const scopesRef = useRef(scopes);
  scopesRef.current = scopes;

  // The folder and conversation of the mode the user is in. Both are plain
  // reads, so every existing consumer keeps working unchanged.
  const activeWorkspacePath = scopes[mode].workspacePath;
  const activeSessionId = scopes[mode].sessionId;
  const workspaceFiles = workspaceFilesByMode[mode];

  // A request counter per mode: only the newest request for a mode may write.
  // Listing files walks a directory tree, so a request for the folder the
  // user just left can land after the one for the folder they moved to.
  const fileRequestSeq = useRef<Record<AppMode, number>>({ chat: 0, code: 0 });
  const graphRequestSeq = useRef<Record<AppMode, number>>({ chat: 0, code: 0 });

  /**
   * Update one mode's scope and remember it.
   *
   * The state updater has to stay pure, so the persistence happens here
   * rather than inside it.
   */
  const updateScope = useCallback(
    (targetMode: AppMode, patch: Partial<ModeScope>) => {
      const next = { ...scopesRef.current[targetMode], ...patch };
      const updated = { ...scopesRef.current, [targetMode]: next };
      scopesRef.current = updated;
      persistScope(targetMode, next);
      setScopes(updated);
    },
    []
  );

  useEffect(() => {
    document.documentElement.style.setProperty("--ui-zoom", String(fontScale));
    try {
      window.localStorage.setItem(FONT_SCALE_KEY, String(fontScale));
    } catch {
      // Ignore storage errors.
    }
  }, [fontScale]);

  const handleModeChange = useCallback((nextMode: AppMode) => {
    setMode(nextMode);
    setActiveView("console");
    // The Inspector's tabs differ per mode, so the remembered tab may not
    // exist in the new one. Land on that mode's default instead.
    setInspectorTab(nextMode === "chat" ? "summary" : "changes");
    // An approval belongs to the turn that raised it, and to the mode it was
    // raised in. Carrying it across would show a Code command request in Chat.
    setPendingApprovals([]);
    try {
      window.localStorage.setItem(APP_MODE_KEY, nextMode);
    } catch {}
  }, []);

  const handleSelectProfile = useCallback((profile: HarnessProfile) => {
    setHarnessProfile(profile);
    try {
      window.localStorage.setItem(PROFILE_KEY, profile);
    } catch {}
  }, []);

  const handleCommandModeChange = useCallback((modeVal: CommandMode) => {
    setCommandMode(modeVal);
    try {
      window.localStorage.setItem(COMMAND_MODE_KEY, modeVal);
    } catch {}
  }, []);

  const handleThinkingPolicyChange = useCallback((policy: ThinkingPolicy) => {
    setThinkingPolicy(policy);
    try {
      window.localStorage.setItem(
        THINKING_POLICY_KEY,
        JSON.stringify(policy)
      );
    } catch {}
  }, []);

  const handleSelectModel = useCallback((key: string) => {
    setSelectedModelKey(key);
    try {
      window.localStorage.setItem(LAST_MODEL_KEY, key);
    } catch {}
  }, []);

  const refreshModels = useCallback(async () => {
    try {
      const [agentModels, providers] = await Promise.all([
        listAgentModels().catch(() => [] as AgentModel[]),
        listExternalProviders().catch(() => [] as ExternalProviderConfig[]),
      ]);
      setModels(agentModels);
      setExternalProviders(providers);
      setOllamaReady(agentModels.some((m) => m.provider === "ollama"));
      setColibriReady(agentModels.some((m) => m.provider === "colibri"));
      try {
        window.localStorage.setItem(
          CACHED_MODELS_KEY,
          JSON.stringify(agentModels)
        );
      } catch {}
      setSelectedModelKey((current) => {
        if (
          current &&
          agentModels.some((m) => `${m.provider}::${m.id}` === current)
        ) {
          return current;
        }
        const fallback =
          agentModels.length > 0
            ? `${agentModels[0].provider}::${agentModels[0].id}`
            : "";
        try {
          if (fallback) window.localStorage.setItem(LAST_MODEL_KEY, fallback);
        } catch {}
        return fallback;
      });
    } catch {
      setOllamaReady(false);
      setColibriReady(false);
    }
  }, []);

  const refreshSessions = useCallback(async () => {
    try {
      // Each mode's list is loaded for the folder that mode is pointed at, so
      // the rail only ever holds the sessions of the folder it is showing.
      // The archived sessions come along too, so the archive view can be
      // opened without a second round trip.
      const scopes = scopesRef.current;
      const [chat, code] = await Promise.all([
        invoke<AgentSession[]>("list_agent_sessions", {
          workspace: scopes.chat.workspacePath,
          includeArchived: true,
          mode: "chat",
        }),
        invoke<AgentSession[]>("list_agent_sessions", {
          workspace: scopes.code.workspacePath,
          includeArchived: true,
          mode: "code",
        }),
      ]);
      setSessions([...chat, ...code]);
    } catch {
      setSessions([]);
    } finally {
      setSessionsLoaded(true);
    }
  }, []);

  const refreshWorkspaces = useCallback(async () => {
    try {
      const list = await invoke<WorkspaceEntry[]>("list_workspaces");
      setWorkspaces(list);
      // Each mode reconciles on its own: Chat falls back to General Chat
      // ("no folder"), whereas Code falls back to the Default Workspace.
      let scopeWorkspaceChanged = false;
      for (const targetMode of ["chat", "code"] as AppMode[]) {
        const scope = scopesRef.current[targetMode];
        const patch = reconcileModeWorkspaceScope(
          targetMode,
          scope,
          list,
          modeWorkspacePathsRef.current
        );
        if (!patch) continue;
        if (patch.workspacePath !== scope.workspacePath) {
          scopeWorkspaceChanged = true;
        }
        updateScope(targetMode, patch);
      }
      if (scopeWorkspaceChanged) {
        void refreshSessions();
      }
    } catch {
      setWorkspaces([]);
    }
  }, [updateScope, refreshSessions]);

  // Fast initial boot: load workspaces, sessions, and models in parallel.
  useEffect(() => {
    void Promise.all([refreshWorkspaces(), refreshSessions(), refreshModels()]);
  }, [refreshWorkspaces, refreshSessions, refreshModels]);

  // Drop a remembered conversation that no longer fits its mode.
  //
  // A conversation id is only meaningful while the session still belongs to
  // the mode's folder: a session filed under a different folder belongs to
  // the other mode. The check waits for the first load, so a legitimate
  // remembered conversation is not dropped on every launch.
  //
  // A session that is simply *absent* from the list is left alone. The list
  // holds only the two folders currently in view, so it is briefly missing
  // any session of a folder that is being loaded — and dropping the id
  // during that window wiped the conversation the user had just clicked,
  // which is what left the console empty instead of showing the chat.
  // A session deleted while it is open is cleared by the delete handler
  // itself, so absence does not have to mean "gone".
  useEffect(() => {
    if (!sessionsLoaded) return;
    for (const targetMode of ["chat", "code"] as AppMode[]) {
      const scope = scopesRef.current[targetMode];
      if (!scope.sessionId) continue;
      const session = sessions.find((s) => s.id === scope.sessionId);
      if (!session) continue;
      // The same rule the rail uses decides this, so a remembered
      // conversation is never dropped by a rule the list itself does not
      // apply.
      if (sessionBelongsToScope(session, targetMode, scope.workspacePath)) {
        continue;
      }
      updateScope(targetMode, { sessionId: null });
    }
  }, [sessions, sessionsLoaded, updateScope]);

  // Probe vision/attachment capability whenever the active model changes.
  useEffect(() => {
    const [providerId, ...modelParts] = selectedModelKey.split("::");
    const modelId = modelParts.join("::");
    if (!providerId || !modelId) {
      setSupportsVision(false);
      return;
    }
    let cancelled = false;
    invoke<{ supportsVision?: boolean }>("get_model_capabilities", {
      provider: providerId,
      model: modelId,
    })
      .then((caps) => {
        if (!cancelled) setSupportsVision(Boolean(caps.supportsVision));
      })
      .catch(() => {
        if (!cancelled) setSupportsVision(false);
      });
    return () => {
      cancelled = true;
    };
  }, [selectedModelKey]);

  // Resolve against `visibleWorkspaces` so the active workspace always matches
  // what `WorkspaceRail` displays — when Chat shows "General Chat", no hidden
  // Default or Code workspace can remain attached behind the scenes.
  const activeWorkspace = useMemo(
    () => visibleWorkspaces.find((w) => w.path === activeWorkspacePath) ?? null,
    [visibleWorkspaces, activeWorkspacePath]
  );

  const activeSession = useMemo(
    () => sessions.find((s) => s.id === activeSessionId) ?? null,
    [sessions, activeSessionId]
  );

  const refreshWorkspaceFiles = useCallback(
    async (targetMode: AppMode, workspacePath: string) => {
      const seq = ++fileRequestSeq.current[targetMode];
      try {
        const files = await invoke<WorkspaceFileEntry[]>("list_workspace_files", {
          workspace: workspacePath,
          limit: 600,
        });
        // A newer request for this mode has already been issued, so this
        // response is stale and must not overwrite the newer list.
        if (seq !== fileRequestSeq.current[targetMode]) return;
        setWorkspaceFilesByMode((prev) => ({ ...prev, [targetMode]: files }));
      } catch {
        if (seq !== fileRequestSeq.current[targetMode]) return;
        setWorkspaceFilesByMode((prev) => ({ ...prev, [targetMode]: [] }));
      }
    },
    []
  );

  const buildGraphForWorkspace = useCallback(
    async (targetMode: AppMode, workspacePath: string, force = false) => {
      if (!workspacePath) return;
      const seq = ++graphRequestSeq.current[targetMode];
      setIsBuildingGraphByMode((prev) => ({ ...prev, [targetMode]: true }));
      const startedAt = Date.now();
      try {
        let nextStats: TopbarIndexStats;
        if (targetMode === "chat") {
          const summary = await invoke<IndexSummary>("index_agent_workspace", {
            workspace: workspacePath,
          });
          nextStats = {
            kind: "search",
            indexed: summary.indexed,
            totalFiles: summary.totalFiles,
          };
        } else {
          const info = await invoke<{ files: number; symbols: number }>(
            "build_agent_graph",
            { workspace: workspacePath, force }
          );
          nextStats = {
            kind: "graph",
            files: info.files,
            symbols: info.symbols,
          };
        }
        // A manual rebuild of a small folder finishes in milliseconds; hold
        // the spinner briefly so the click visibly registers.
        if (force) {
          const remaining = 600 - (Date.now() - startedAt);
          if (remaining > 0) {
            await new Promise((r) => window.setTimeout(r, remaining));
          }
        }
        if (seq !== graphRequestSeq.current[targetMode]) return;
        setGraphStatsByMode((prev) => ({
          ...prev,
          [targetMode]: nextStats,
        }));
      } catch (error) {
        if (seq !== graphRequestSeq.current[targetMode]) return;
        console.error(
          targetMode === "chat"
            ? "Workspace search index build failed:"
            : "Code graph build failed:",
          error
        );
        // A failed manual rebuild keeps the last good stats so the pill
        // doesn't vanish; only an initial build failure clears them.
        if (!force) {
          setGraphStatsByMode((prev) => ({ ...prev, [targetMode]: null }));
        }
      } finally {
        if (seq === graphRequestSeq.current[targetMode]) {
          setIsBuildingGraphByMode((prev) => ({ ...prev, [targetMode]: false }));
        }
      }
    },
    []
  );

  // Load lightweight file list immediately, and defer Code Graph stats check by 150ms
  // so initial UI paint and sidebar responsiveness never contend with indexing.
  //
  // The file list is needed in both modes — Chat mode uses it for file
  // mentions. The code graph is also built in both modes now: the top bar
  // shows the same files/symbols badge in either mode, and each mode keeps
  // its own stats so switching modes never blanks the badge.
  useEffect(() => {
    if (!activeWorkspace) {
      setWorkspaceFilesByMode((prev) => ({ ...prev, [mode]: [] }));
      setGraphStatsByMode((prev) => ({ ...prev, [mode]: null }));
      return;
    }
    void refreshWorkspaceFiles(mode, activeWorkspace.path);
    const wsPath = activeWorkspace.path;
    const timer = window.setTimeout(() => {
      void buildGraphForWorkspace(mode, wsPath, false);
    }, 150);
    return () => window.clearTimeout(timer);
  }, [mode, activeWorkspace, refreshWorkspaceFiles, buildGraphForWorkspace]);

  const handleTurnCompleted = useCallback(
    (hadWorkspaceMutation: boolean) => {
      void refreshSessions();
      setPlaybookNonce((n) => n + 1);
      if (hadWorkspaceMutation && activeWorkspace) {
        void refreshWorkspaceFiles(mode, activeWorkspace.path);
        void buildGraphForWorkspace(mode, activeWorkspace.path, false);
      }
    },
    [
      refreshSessions,
      activeWorkspace,
      mode,
      refreshWorkspaceFiles,
      buildGraphForWorkspace,
    ]
  );

  const openWorkspacePath = useCallback(
    async (path: string) => {
      const entry = await invoke<WorkspaceEntry>("add_workspace", { path });
      if (!modeWorkspacePathsRef.current[mode].includes(entry.path)) {
        const next = {
          ...modeWorkspacePathsRef.current,
          [mode]: [entry.path, ...modeWorkspacePathsRef.current[mode]],
        };
        modeWorkspacePathsRef.current = next;
        saveModeWorkspaces(next);
        setModeWorkspacePaths(next);
      }
      await refreshWorkspaces();
      updateScope(mode, {
        workspacePath: entry.path,
        sessionId: null,
        noFolderChosen: false,
      });
      setActiveView("console");
      void refreshSessions();
    },
    [refreshWorkspaces, mode, updateScope, refreshSessions]
  );

  const [isDraggingFolder, setIsDraggingFolder] = useState(false);

  // Allow opening a folder as a workspace by dragging and dropping it onto the window.
  useEffect(() => {
    let unlisten: (() => void) | null = null;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === "enter" || event.payload.type === "over") {
          setIsDraggingFolder(true);
          return;
        }
        if (event.payload.type === "leave") {
          setIsDraggingFolder(false);
          return;
        }
        if (event.payload.type === "drop") {
          setIsDraggingFolder(false);
          const droppedPaths = event.payload.paths;
          if (!droppedPaths || droppedPaths.length === 0) return;
          if (droppedPaths.length === 1) {
            void openWorkspacePath(droppedPaths[0]).catch(() => {
              // Not a folder — attach as a chat file instead.
              window.dispatchEvent(
                new CustomEvent("orbit:attach-dropped-files", {
                  detail: droppedPaths,
                })
              );
            });
          } else {
            window.dispatchEvent(
              new CustomEvent("orbit:attach-dropped-files", {
                detail: droppedPaths,
              })
            );
          }
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      unlisten?.();
    };
  }, [openWorkspacePath]);

  const handleAddWorkspace = useCallback(async () => {
    try {
      // The native panel opens as a sheet on the main window, so it has to be
      // presented from a main-thread runloop turn. Yielding a frame first
      // lets the dropdown close and paint before the sheet slides in, which
      // is what the visible "lag" was.
      await new Promise<void>((resolve) =>
        window.requestAnimationFrame(() => resolve())
      );

      // macOS defers a sheet whose parent window is not key, so the panel
      // would appear late if the app was in the background.
      await invoke("focus_main_window").catch(() => {});

      const picked = await open({
        directory: true,
        multiple: false,
        title: "Add project folder as workspace",
        // Start at the folder the user is already working in. Without this the
        // panel reopens at the OS last-used location, which is often a slow
        // cloud or network mount and has to be enumerated before it appears.
        defaultPath: activeWorkspace?.path ?? undefined,
      });
      if (!picked || Array.isArray(picked)) return;
      await openWorkspacePath(picked);
    } catch (error) {
      console.error("Failed to add workspace:", error);
    }
  }, [activeWorkspace, openWorkspacePath]);

  useEffect(() => {
    const unlistenPromise = listen("menu:open-folder", () => {
      void handleAddWorkspace();
    });
    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [handleAddWorkspace]);

  const handleRemoveWorkspace = useCallback(
    async (path: string) => {
      try {
        const otherMode: AppMode = mode === "chat" ? "code" : "chat";
        const otherList = modeWorkspacePaths[otherMode];
        const stillUsedInOtherMode =
          otherList.includes(path) ||
          (otherMode === "code" && !modeWorkspacePaths.chat.includes(path));

        const nextPaths = {
          ...modeWorkspacePathsRef.current,
          [mode]: modeWorkspacePathsRef.current[mode].filter((p) => p !== path),
        };
        modeWorkspacePathsRef.current = nextPaths;
        saveModeWorkspaces(nextPaths);
        setModeWorkspacePaths(nextPaths);

        let list = workspaces;
        if (!stillUsedInOtherMode) {
          await invoke("remove_workspace", { path });
          list = await invoke<WorkspaceEntry[]>("list_workspaces");
          setWorkspaces(list);
        }

        if (scopesRef.current[mode].workspacePath === path) {
          if (mode === "chat") {
            updateScope("chat", {
              workspacePath: "",
              sessionId: null,
              noFolderChosen: true,
            });
          } else {
            updateScope("code", {
              workspacePath: list[0]?.path ?? "",
              sessionId: null,
              noFolderChosen: false,
            });
          }
        }
        void refreshSessions();
      } catch (error) {
        console.error("Failed to remove workspace:", error);
      }
    },
    [mode, modeWorkspacePaths, workspaces, updateScope, refreshSessions]
  );

  const handleSelectWorkspace = useCallback(
    async (path: string) => {
      const entry = workspaces.find((w) => w.path === path);
      if (mode === "chat" && entry?.isDefault) {
        return;
      }
      if (path && !entry?.isDefault) {
        setModeWorkspacePaths((prev) => {
          if (prev[mode].includes(path)) return prev;
          const next = { ...prev, [mode]: [path, ...prev[mode]] };
          modeWorkspacePathsRef.current = next;
          saveModeWorkspaces(next);
          return next;
        });
      }
      // Picking a folder sets it for the mode the user is in. It never moves
      // them to another mode. It also leaves the "no folder" scope, since the
      // user is now pointed at a folder.
      updateScope(mode, {
        workspacePath: path,
        sessionId: null,
        noFolderChosen: false,
      });
      setActiveView("console");
      await invoke("touch_workspace", { path }).catch(() => {});
      void refreshWorkspaces();
      // The sessions of the new folder have to be loaded — the list holds
      // only the sessions of the folder on screen.
      void refreshSessions();
    },
    [mode, workspaces, updateScope, refreshWorkspaces, refreshSessions]
  );

  const handleNewSession = useCallback(() => {
    // A new chat/session clears the conversation of the mode the user is in.
    // The other mode keeps its own.
    updateScope(mode, { sessionId: null });
    setActiveView("console");
  }, [mode, updateScope]);

  /**
   * Point Chat at the "no folder" scope.
   *
   * A chat that is not filed under any folder belongs to this scope and
   * nowhere else, so it has to be reachable. Code always needs a folder to
   * work in, so it has no such scope.
   */
  const handleSelectNoFolder = useCallback(() => {
    if (mode !== "chat") return;
    updateScope("chat", {
      workspacePath: "",
      sessionId: null,
      noFolderChosen: true,
    });
    // The chats of the "no folder" scope have to be loaded — the list holds
    // only the sessions of the scope on screen.
    void refreshSessions();
  }, [mode, updateScope, refreshSessions]);

  const handleSelectSession = useCallback(
    (session: AgentSession) => {
      // The session's own mode decides where it opens. A chat can hold a
      // workspace, so the workspace alone does not say which mode it belongs
      // to.
      const targetMode = sessionTargetMode(session);
      setMode(targetMode);
      // Opening a session also points its mode at the folder the session was
      // created in, so the folder chip and the transcript agree. A session
      // with no folder moves the mode to the "no folder" scope, which is
      // where such sessions live.
      const sessionWorkspace = session.workspace.trim();
      const wsEntry = workspaces.find((w) => w.path === sessionWorkspace);
      const effectiveWorkspace =
        targetMode === "chat" && wsEntry?.isDefault ? "" : sessionWorkspace;
      if (effectiveWorkspace && !wsEntry?.isDefault) {
        setModeWorkspacePaths((prev) => {
          if (prev[targetMode].includes(effectiveWorkspace)) return prev;
          const next = {
            ...prev,
            [targetMode]: [effectiveWorkspace, ...prev[targetMode]],
          };
          modeWorkspacePathsRef.current = next;
          saveModeWorkspaces(next);
          return next;
        });
      }
      updateScope(targetMode, {
        workspacePath: effectiveWorkspace,
        sessionId: session.id,
        noFolderChosen: targetMode === "chat" && effectiveWorkspace === "",
      });
      setActiveView("console");
      // The rail lists the sessions of the folder it is showing, so it has to
      // be reloaded for the folder this session was opened from. Without it
      // the rail keeps the previous folder's chats while the console shows
      // this one.
      void refreshSessions();
      try {
        window.localStorage.setItem(APP_MODE_KEY, targetMode);
      } catch {}
    },
    [workspaces, updateScope, refreshSessions]
  );

  const handleEnsureSession = useCallback(
    async (firstPrompt: string): Promise<AgentSession | null> => {
      // A session records the workspace it belongs to. Chat mode records it
      // too now, so a chat started in a folder of notes opens in that folder.
      const wsPath = activeWorkspace?.path ?? "";
      if (mode === "code" && !wsPath) return null;
      const modelId = selectedModelKey.split("::").slice(1).join("::");
      const created = await invoke<AgentSession>("create_agent_session", {
        title: firstPrompt,
        workspace: wsPath,
        model: modelId,
        // The session records which mode it belongs to, so it opens in the
        // right place later — a chat can hold a workspace too.
        mode,
      });
      setSessions((prev) => [created, ...prev]);
      updateScope(mode, { sessionId: created.id });
      return created;
    },
    [mode, activeWorkspace, selectedModelKey, updateScope]
  );

  const handleRenameSession = useCallback(async (id: string, title: string) => {
    await invoke("rename_agent_session", { sessionId: id, title });
    setSessions((prev) =>
      prev.map((s) => (s.id === id ? { ...s, title } : s))
    );
  }, []);

  const handleDeleteSession = useCallback(
    async (id: string) => {
      if (runningSessionId === id) {
        return;
      }
      await invoke("delete_agent_session", { sessionId: id });
      setSessions((prev) => prev.filter((s) => s.id !== id));
      // Clear the session id of whichever mode was showing it. A session
      // belongs to exactly one mode, so at most one slot matches.
      for (const targetMode of ["chat", "code"] as AppMode[]) {
        if (scopesRef.current[targetMode].sessionId !== id) continue;
        updateScope(targetMode, { sessionId: null });
      }
    },
    [runningSessionId, updateScope]
  );

  // File a session away from the active list. The transcript stays on disk,
  // so it can be restored later.
  const handleArchiveSession = useCallback(
    async (id: string) => {
      if (runningSessionId === id) {
        return;
      }
      try {
        await invoke("archive_agent_session", { sessionId: id });
      } catch (error) {
        console.error("Failed to archive session:", error);
        return;
      }
      setSessions((prev) =>
        prev.map((s) => (s.id === id ? { ...s, archived: true } : s))
      );
      for (const targetMode of ["chat", "code"] as AppMode[]) {
        if (scopesRef.current[targetMode].sessionId !== id) continue;
        updateScope(targetMode, { sessionId: null });
      }
    },
    [runningSessionId, updateScope]
  );

  const handleUnarchiveSession = useCallback(async (id: string) => {
    try {
      await invoke("unarchive_agent_session", { sessionId: id });
    } catch (error) {
      console.error("Failed to restore session:", error);
      return;
    }
    setSessions((prev) =>
      prev.map((s) =>
        s.id === id ? { ...s, archived: false, archivedAt: null } : s
      )
    );
  }, []);

  const handleAppendApproval = useCallback((approval: PendingApproval) => {
    setPendingApprovals((prev) => [...prev, approval]);
  }, []);

  const handleClearApprovals = useCallback(() => {
    setPendingApprovals([]);
  }, []);

  const handleResolveApproval = useCallback(
    async (
      approval: PendingApproval,
      approved: boolean,
      allowForSession = false
    ) => {
      const toolName =
        approval.kind === "command"
          ? "run_command"
          : approval.operation === "write"
          ? "write_file"
          : "edit_file";
      try {
        await invoke("resolve_agent_approval", {
          requestId: approval.requestId,
          approvalId: approval.id,
          approved,
          allowForSession,
          sessionId: approval.sessionId,
          toolName,
        });
      } finally {
        setPendingApprovals((prev) => prev.filter((a) => a.id !== approval.id));
      }
    },
    []
  );

  const [activeArtifact, setActiveArtifact] = useState<ArtifactItem | null>(
    null
  );

  // Close the artifact panel when switching chats so stale artifacts aren't shown.
  useEffect(() => {
    setActiveArtifact(null);
  }, [activeSession?.id]);

  const handleOpenArtifact = useCallback((artifact: ArtifactItem) => {
    setActiveArtifact(artifact);
    setInspectorOpen(false);
  }, []);

  const handleToggleInspector = useCallback((tab?: InspectorTab) => {
    if (tab) {
      setInspectorTab(tab);
      setInspectorOpen(true);
      setActiveArtifact(null);
    } else {
      setInspectorOpen((v) => {
        const next = !v;
        if (next) setActiveArtifact(null);
        return next;
      });
    }
  }, []);

  // Global keyboard shortcuts (Cmd+K, Cmd+N, Cmd+B, Cmd+\).
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      if (!mod) return;
      const key = e.key.toLowerCase();
      if (key === "k") {
        e.preventDefault();
        setPaletteOpen((v) => !v);
      } else if (key === "n") {
        e.preventDefault();
        handleNewSession();
      } else if (key === "b") {
        e.preventDefault();
        setRailCollapsed((v) => !v);
      } else if (e.key === "\\") {
        e.preventDefault();
        setInspectorOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [handleNewSession]);

  return (
    <div className="app-frame">
      <WorkspaceRail
        mode={mode}
        collapsed={railCollapsed}
        workspaces={visibleWorkspaces}
        activeWorkspace={activeWorkspacePath}
        sessions={sessions}
        activeSessionId={activeSessionId}
        runningSessionId={runningSessionId}
        settingsActive={activeView === "settings"}
        ollamaReady={ollamaReady}
        colibriReady={colibriReady}
        externalProviderCount={externalProviders.length}
        onModeChange={handleModeChange}
        onToggleCollapse={() => setRailCollapsed((v) => !v)}
        onSelectWorkspace={(p) => void handleSelectWorkspace(p)}
        onSelectNoFolder={handleSelectNoFolder}
        onAddWorkspace={() => void handleAddWorkspace()}
        onRemoveWorkspace={(p) => void handleRemoveWorkspace(p)}
        onNewSession={handleNewSession}
        onSelectSession={handleSelectSession}
        onRenameSession={(id, title) => void handleRenameSession(id, title)}
        onDeleteSession={(id) => void handleDeleteSession(id)}
        onArchiveSession={(id) => void handleArchiveSession(id)}
        onUnarchiveSession={(id) => void handleUnarchiveSession(id)}
        onOpenSettings={() =>
          setActiveView((v) => (v === "settings" ? "console" : "settings"))
        }
        onOpenPalette={() => setPaletteOpen(true)}
      />

      <main className="app-center">
        <UpdateBanner updater={updater} />
        {activeView === "settings" && (
          <Suspense fallback={<ViewFallback label="Loading settings…" />}>
            <SettingsPage
              fontScale={fontScale}
              ollamaReady={ollamaReady}
              harnessProfile={harnessProfile}
              commandMode={commandMode}
              externalProviders={externalProviders}
              allModels={models}
              modelPrefs={modelPrefs}
              onModelPrefsChange={handleModelPrefsChange}
              mode={mode}
              workspacePath={activeWorkspace?.path ?? null}
              updater={updater}
              onFontScaleChange={setFontScale}
              onHarnessProfileChange={handleSelectProfile}
              onCommandModeChange={handleCommandModeChange}
              onProvidersChanged={() => void refreshModels()}
              onBack={() => setActiveView("console")}
            />
          </Suspense>
        )}
        <div
          style={{
            display: activeView === "console" ? "contents" : "none",
          }}
        >
          <HarnessConsole
            mode={mode}
            workspace={activeWorkspace}
            workspaces={visibleWorkspaces}
            session={activeSession}
            models={visibleModels}
            selectedModelKey={selectedModelKey}
            supportsVision={supportsVision}
            harnessProfile={harnessProfile}
            commandMode={commandMode}
            thinkingPolicy={thinkingPolicy}
            onSelectThinkingPolicy={handleThinkingPolicyChange}
            workspaceFiles={workspaceFiles}
            graphStats={graphStats}
            isBuildingGraph={isBuildingGraph}
            inspectorOpen={inspectorOpen}
            onSelectModel={handleSelectModel}
            onSelectProfile={handleSelectProfile}
            onSelectWorkspace={(p) => void handleSelectWorkspace(p)}
            onAddWorkspace={() => void handleAddWorkspace()}
            onRebuildGraph={() =>
              activeWorkspace &&
              void buildGraphForWorkspace(mode, activeWorkspace.path, true)
            }
            onToggleInspector={handleToggleInspector}
            onOpenPalette={() => setPaletteOpen(true)}
            onEnsureSession={handleEnsureSession}
            onTurnCompleted={handleTurnCompleted}
            onNewSession={handleNewSession}
            onRunningSessionChange={setRunningSessionId}
            pendingApprovals={pendingApprovals}
            onAppendApproval={handleAppendApproval}
            onClearApprovals={handleClearApprovals}
            onResolveApproval={(a, ok, sessionAllow) =>
              void handleResolveApproval(a, ok, sessionAllow)
            }
            composerInsertText={composerInsertText}
            onConsumeComposerInsert={() => setComposerInsertText(null)}
            activeArtifactId={activeArtifact?.id ?? null}
            onOpenArtifact={handleOpenArtifact}
          />
        </div>
      </main>

      {activeView === "console" && activeArtifact && (
        <Suspense fallback={<InspectorFallback />}>
          <ArtifactPanel
            artifact={activeArtifact}
            onClose={() => setActiveArtifact(null)}
          />
        </Suspense>
      )}

      {activeView === "console" &&
        inspectorOpen &&
        activeWorkspace && (
          <Suspense fallback={<InspectorFallback />}>
            <InspectorDrawer
              workspace={activeWorkspace.path}
              mode={mode}
              activeTab={inspectorTab}
              workspaceFiles={workspaceFiles}
              pendingApprovals={pendingApprovals}
              commandMode={commandMode}
              playbookNonce={playbookNonce}
              onTabChange={setInspectorTab}
              onResolveApproval={(a, ok, sessionAllow) =>
                void handleResolveApproval(a, ok, sessionAllow)
              }
              onMentionFile={(mention) => setComposerInsertText(mention)}
              onCommandModeChange={handleCommandModeChange}
            />
          </Suspense>
        )}

      {isDraggingFolder && (
        <div className="folder-drop-overlay" aria-hidden="true">
          <div className="folder-drop-card">
            <FolderPlus size={28} />
            <strong>Drop folder to open workspace</strong>
            <span>Release to add and switch to this folder in ORBIT</span>
          </div>
        </div>
      )}

      {paletteOpen && (
        <CommandPalette
          open={paletteOpen}
          onClose={() => setPaletteOpen(false)}
          onModeChange={handleModeChange}
          onAddWorkspace={() => void handleAddWorkspace()}
          onNewSession={handleNewSession}
          onSelectProfile={handleSelectProfile}
          onToggleInspector={() => handleToggleInspector()}
          onOpenSettings={() => setActiveView("settings")}
        />
      )}

      <ContextMenu onOpenFolder={() => void handleAddWorkspace()} />
    </div>
  );
}
