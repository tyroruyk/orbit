import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
} from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import {
  ArrowDown,
  Bot,
  Brain,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  FileCode2,
  FolderOpen,
  GitBranch,
  Loader2,
  Network,
  Pencil,
  Play,
  Plus,
  RotateCcw,
  Search,
  Send,
  Settings2,
  ShieldCheck,
  Sparkles,
  Square,
  Terminal,
  Trash2,
  Undo2,
  Wrench,
  X,
  Zap,
} from "lucide-react";
import ReactMarkdown from "react-markdown";
import rehypeKatex from "rehype-katex";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import "katex/dist/katex.min.css";

import {
  appendStreamedText,
  buildRequestMessages,
  collectSubagentGroups,
  dropTurn,
  formatDuration,
  groupToolTraces,
  isGraphTool,
  mergeReloadedTranscript,
  nextMessageId,
  retryPrompt,
  shortenPath,
  streamingStatusLabel,
  storedMessageId,
  toolLabel,
  turnStartIndex,
  workspaceLabel,
  type AgentToolTrace,
  type AgentTranscriptMessage,
} from "./lib/agentSessions";
import {
  isMemoryEditable,
  memoryEditorValue,
  type ProjectMemory,
} from "./lib/agentMemory";
import {
  countRules,
  emptyPermissions,
  type PermissionSet,
} from "./lib/permissions";
import {
  collectFileEdits,
  diffSummary,
  hasRoundLimitNotice,
  operationLabel,
} from "./lib/diff";
import { agentToolAllowlist, type AgentDefinition } from "./lib/subagents";
import {
  groupAgentModels,
  listAgentModels,
  OLLAMA_PROVIDER_ID,
  providerDisplayName,
  type AgentModel,
} from "./lib/externalProvider";
import AgentSettingsDialog, {
  type CommandMode,
} from "./components/AgentSettingsDialog";
import CustomSelect from "./components/CustomSelect";
import AgentCodeBlock from "./components/AgentCodeBlock";
import DiffView from "./components/DiffView";

const STARTER_PROMPTS = [
  "Explain the architecture and key files of this project",
  "Find potential bugs, edge cases, or TODOs in the codebase",
  "Summarize the most recent changes and how they fit together",
  "Suggest high-value unit tests I should add next",
];

const MARKDOWN_COMPONENTS = {
  // Unwrap <pre> when its child is a fenced code block rendered by AgentCodeBlock,
  // which provides its own styled header + <pre>.
  pre: ({ children }: { children?: React.ReactNode }) => <>{children}</>,
  code: AgentCodeBlock,
};

type AgentPageProps = {
  active: boolean;
  /**
   * Bumped when the external API settings change, so the model list is
   * rebuilt — a newly configured server brings new models with it.
   */
  modelListNonce?: number;
};

type AgentSessionSummary = {
  id: string;
  title: string;
  workspace: string;
  model: string;
  createdAt: string;
  updatedAt: string;
};

type StoredAgentMessage = {
  id: number;
  sessionId: string;
  role: string;
  content: string;
  toolCalls: unknown;
  createdAt: string;
};

type AgentGraphSummary = {
  fileCount: number;
  symbolCount: number;
  edgeCount: number;
  extractedEdgeCount: number;
  inferredEdgeCount: number;
  languages: string[];
};

type AgentWorkspaceInfo = {
  workspace: string;
  files: number;
  symbols: number;
};

type PendingApproval = {
  id: string;
  /**
   * The request id of the turn that asked for the approval.
   *
   * The backend keys pending approvals by it, so an answer reaches the turn
   * that asked rather than whichever turn happens to reuse the id.
   */
  requestId: number;
  /** The command to run, for a command approval. */
  command?: string;
  /** The working directory, for a command approval. */
  cwd?: string;
  /** The path being changed, for a file approval. */
  path?: string;
  /** `write` or `edit`, for a file approval. */
  operation?: string;
  /** The diff to review, for a file approval. */
  diff?: string;
};

type ThinkingMode = "auto" | "on" | "off";

const THINKING_MODES: ThinkingMode[] = ["auto", "on", "off"];

const THINKING_MODE_LABELS: Record<ThinkingMode, string> = {
  auto: "Auto",
  on: "On",
  off: "Off",
};

type HarnessProfile = "auto" | "guided" | "freeHand" | "hybrid";

const HARNESS_PROFILES: HarnessProfile[] = [
  "auto",
  "hybrid",
  "freeHand",
  "guided",
];

const HARNESS_PROFILE_LABELS: Record<HarnessProfile, string> = {
  auto: "Auto",
  hybrid: "Hybrid",
  freeHand: "FreeHand",
  guided: "Guided",
};

type MeterSnapshot = {
  round: number;
  maxRounds: number;
  estimatedTokens: number;
  contextLimit: number;
  contextPercent: number;
  toolCalls: number;
  elapsedMs: number;
};

type AgentEvent =
  | { kind: "content"; text: string }
  | { kind: "thinking"; text: string }
  | { kind: "toolCall"; call: AgentToolTrace }
  | { kind: "toolResult"; call: AgentToolTrace }
  | {
      kind: "commandApprovalRequest";
      id: string;
      command: string;
      cwd: string;
    }
  | {
      kind: "fileApprovalRequest";
      id: string;
      path: string;
      operation: string;
      diff: string;
    }
  | { kind: "meterUpdate"; meter: MeterSnapshot };

function getErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Render a stored tool-call payload back into traces. */
function parseStoredToolCalls(value: unknown): AgentToolTrace[] {
  if (!value) return [];

  let parsed: unknown = value;
  if (typeof value === "string") {
    try {
      parsed = JSON.parse(value);
    } catch {
      return [];
    }
  }

  if (!Array.isArray(parsed)) return [];

  return parsed
    .filter((entry): entry is AgentToolTrace => {
      return (
        typeof entry === "object" &&
        entry !== null &&
        typeof (entry as AgentToolTrace).id === "string" &&
        typeof (entry as AgentToolTrace).name === "string"
      );
    })
    .map((entry) => ({
      ...entry,
      arguments: entry.arguments ?? {},
      summary: entry.summary ?? toolLabel(entry.name),
      status: entry.status ?? "completed",
    }));
}

export default function AgentPage({
  active,
  modelListNonce = 0,
}: AgentPageProps) {
  const [sessions, setSessions] = useState<AgentSessionSummary[]>([]);
  const [activeSessionId, setActiveSessionId] = useState<string | null>(null);
  const [messages, setMessages] = useState<AgentTranscriptMessage[]>([]);
  const [input, setInput] = useState("");
  const [models, setModels] = useState<AgentModel[]>([]);
  const [isLoadingModels, setIsLoadingModels] = useState(true);
  const [selectedModel, setSelectedModel] = useState("");
  // The provider the selected model belongs to. It is sent with the turn so
  // the backend knows which backend to talk to.
  const [selectedProvider, setSelectedProvider] = useState<string>(
    OLLAMA_PROVIDER_ID
  );
  const [workspace, setWorkspace] = useState("");
  const [workspaces, setWorkspaces] = useState<string[]>(() => {
    try {
      const raw = localStorage.getItem("orbit:agent-workspaces");
      if (!raw) return [];
      const parsed = JSON.parse(raw);
      if (!Array.isArray(parsed)) return [];
      return Array.from(
        new Set(
          parsed.filter(
            (item): item is string =>
              typeof item === "string" && item.trim().length > 0
          )
        )
      );
    } catch {
      return [];
    }
  });
  const [workspaceMenuOpen, setWorkspaceMenuOpen] = useState(false);
  const workspaceMenuRef = useRef<HTMLDivElement | null>(null);
  const [modelMenuOpen, setModelMenuOpen] = useState(false);
  const modelMenuRef = useRef<HTMLDivElement | null>(null);
  const [workspaceInfo, setWorkspaceInfo] = useState<AgentWorkspaceInfo | null>(
    null
  );
  const [graphSummary, setGraphSummary] = useState<AgentGraphSummary | null>(
    null
  );
  const [isRunning, setIsRunning] = useState(false);
  const [runningSessionId, setRunningSessionId] = useState<string | null>(null);
  const inFlightAssistantRef = useRef<{
    sessionId: string;
    message: AgentTranscriptMessage;
  } | null>(null);
  const [commandMode, setCommandMode] = useState<CommandMode>("autopilot");
  const [harnessProfile, setHarnessProfile] = useState<HarnessProfile>(() => {
    try {
      const saved = localStorage.getItem("orbit:agent-harness-profile");
      if (
        saved === "auto" ||
        saved === "guided" ||
        saved === "freeHand" ||
        saved === "hybrid"
      ) {
        return saved;
      }
    } catch {
      // Ignore storage errors.
    }
    return "auto";
  });
  const [thinkingMode, setThinkingMode] = useState<ThinkingMode>(() => {
    try {
      const saved = localStorage.getItem("orbit:agent-thinking-mode");
      if (saved === "auto" || saved === "on" || saved === "off") {
        return saved;
      }
    } catch {
      // Ignore storage errors.
    }
    return "auto";
  });
  const [permissions, setPermissions] = useState<PermissionSet>(emptyPermissions());
  const [permissionDraft, setPermissionDraft] = useState<PermissionSet>(
    emptyPermissions()
  );
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [projectMemory, setProjectMemory] = useState<ProjectMemory>({
    content: "",
    source: "none",
    path: null,
    editable: true,
  });
  const [memoryDraft, setMemoryDraft] = useState("");
  const [subagents, setSubagents] = useState<AgentDefinition[]>([]);
  const [subagentsOpen, setSubagentsOpen] = useState(false);
  const [pendingApprovals, setPendingApprovals] = useState<PendingApproval[]>(
    []
  );
  const [turnMeter, setTurnMeter] = useState<MeterSnapshot | null>(null);
  const [streamingMessageId, setStreamingMessageId] = useState<string | null>(
    null
  );
  const [stoppedMessageIds, setStoppedMessageIds] = useState<Set<string>>(
    () => new Set()
  );
  const [expandedWork, setExpandedWork] = useState<Set<string>>(
    () => new Set()
  );
  const [expandedFileDiff, setExpandedFileDiff] = useState<string | null>(null);
  const [messageDurations, setMessageDurations] = useState<
    Record<string, number>
  >({});
  const [liveElapsedSeconds, setLiveElapsedSeconds] = useState(0);
  const turnStartedAtRef = useRef<number | null>(null);
  const [isLoadingSessions, setIsLoadingSessions] = useState(false);
  const [isBuildingGraph, setIsBuildingGraph] = useState(false);
  const [expandedTools, setExpandedTools] = useState<Set<string>>(new Set());
  const [expandedToolSandboxes, setExpandedToolSandboxes] = useState<
    Set<string>
  >(new Set());
  const [collapsedThinking, setCollapsedThinking] = useState<Set<string>>(
    new Set()
  );
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  // The assistant message whose turn failed. It is what the retry button
  // re-runs: the turn is dropped and the question that started it is sent
  // again.
  const [failedMessageId, setFailedMessageId] = useState<string | null>(null);
  // The messages whose content was copied, so the button can show that it
  // worked.
  const [copiedMessageId, setCopiedMessageId] = useState<string | null>(null);
  // The turn being retried, so the button cannot be pressed twice.
  const [isRetrying, setIsRetrying] = useState(false);
  // The model + provider used to generate each assistant message in this
  // session, so we can display it at the end of the message.
  const [messageModels, setMessageModels] = useState<
    Record<string, { provider: string; model: string }>
  >({});
  // Post-edit review state: messages whose edits the user accepted ("Keep all")
  // and individual files reverted via the review bar.
  const [reviewedMessages, setReviewedMessages] = useState<Set<string>>(
    new Set()
  );
  const [revertedFiles, setRevertedFiles] = useState<Set<string>>(new Set());
  // Session sidebar filter and inline rename state.
  const [sessionQuery, setSessionQuery] = useState("");
  const [editingSessionId, setEditingSessionId] = useState<string | null>(null);
  const [editingSessionTitle, setEditingSessionTitle] = useState("");
  // Smart auto-scroll: true when the user scrolled up away from the bottom.
  const [showScrollButton, setShowScrollButton] = useState(false);

  const requestSequence = useRef(0);
  const requestId = useRef(0);
  const pendingContent = useRef("");
  const pendingThinking = useRef("");
  const pendingToolUpdates = useRef<AgentToolTrace[]>([]);
  const streamFlushFrame = useRef<number | null>(null);
  // The session the in-flight assistant message belongs to, so a transcript
  // reload for a different session cannot mix it in.
  const streamingSessionId = useRef<string | null>(null);
  const transcriptRef = useRef<HTMLDivElement>(null);
  const transcriptEndRef = useRef<HTMLDivElement>(null);
  const isNearBottomRef = useRef(true);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  // The timer that puts the copy button back to its idle state.
  const copyResetTimer = useRef<number | null>(null);

  const activeSession = useMemo(
    () => sessions.find((session) => session.id === activeSessionId) ?? null,
    [sessions, activeSessionId]
  );

  const modelGroups = useMemo(() => groupAgentModels(models), [models]);

  const filteredSessions = useMemo(() => {
    const query = sessionQuery.trim().toLowerCase();
    if (!query) return sessions;
    return sessions.filter(
      (session) =>
        session.title.toLowerCase().includes(query) ||
        session.model.toLowerCase().includes(query)
    );
  }, [sessions, sessionQuery]);

  // Load the model list once the page becomes visible.
  //
  // The list covers every provider that is available: the local Ollama
  // service and the external API the user configured in Settings. A provider
  // that cannot be reached is skipped by the backend, so the list still works
  // while one of them is down.
  useEffect(() => {
    if (!active) return;
    let cancelled = false;
    setIsLoadingModels(true);

    void listAgentModels()
      .then((available) => {
        if (cancelled) return;
        setModels(available);
        setSelectedModel((current) => {
          const kept = available.find((model) => model.id === current);
          if (kept) {
            setSelectedProvider(kept.provider);
            return kept.id;
          }
          const first = available[0];
          setSelectedProvider(first?.provider ?? OLLAMA_PROVIDER_ID);
          return first?.id ?? "";
        });
      })
      .catch(() => undefined)
      .finally(() => {
        if (!cancelled) setIsLoadingModels(false);
      });

    return () => {
      cancelled = true;
    };
  }, [active, modelListNonce]);

  const lastSyncedSessionModelRef = useRef<string | null>(null);

  // Sync the model picker to the active session's model (using the most
  // frequently used model in the session if multiple were used, falling back
  // to the session's stored model). Runs once per session once models load so
  // manual picks within the same session are preserved.
  useEffect(() => {
    if (!activeSession || models.length === 0) return;
    if (lastSyncedSessionModelRef.current === activeSession.id) return;

    const counts = new Map<string, { provider: string; model: string; count: number }>();
    for (const msg of messages) {
      if (msg.role !== "assistant") continue;
      const info = messageModels[msg.id];
      if (!info?.model) continue;
      const key = `${info.provider}::${info.model}`;
      const existing = counts.get(key);
      if (existing) {
        existing.count += 1;
      } else {
        counts.set(key, { provider: info.provider, model: info.model, count: 1 });
      }
    }

    let preferredModel = activeSession.model;
    let preferredProvider = "";
    let bestCount = 0;
    for (const entry of counts.values()) {
      if (entry.count > bestCount) {
        bestCount = entry.count;
        preferredModel = entry.model;
        preferredProvider = entry.provider;
      }
    }

    if (!preferredModel) {
      lastSyncedSessionModelRef.current = activeSession.id;
      return;
    }

    const match =
      (preferredProvider
        ? models.find(
            (entry) =>
              entry.provider === preferredProvider &&
              entry.id === preferredModel
          )
        : undefined) ?? models.find((entry) => entry.id === preferredModel);

    if (match) {
      setSelectedModel(match.id);
      setSelectedProvider(match.provider);
      lastSyncedSessionModelRef.current = activeSession.id;
    }
  }, [activeSession, messageModels, messages, models]);

  // Close the workspace dropdown when clicking outside.
  useEffect(() => {
    if (!workspaceMenuOpen) return;
    const handlePointerDown = (event: MouseEvent) => {
      if (
        workspaceMenuRef.current &&
        !workspaceMenuRef.current.contains(event.target as Node)
      ) {
        setWorkspaceMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", handlePointerDown);
    return () => document.removeEventListener("mousedown", handlePointerDown);
  }, [workspaceMenuOpen]);

  // Close the model dropdown when clicking outside or pressing Escape.
  useEffect(() => {
    if (!modelMenuOpen) return;
    const handlePointerDown = (event: MouseEvent) => {
      if (
        modelMenuRef.current &&
        !modelMenuRef.current.contains(event.target as Node)
      ) {
        setModelMenuOpen(false);
      }
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setModelMenuOpen(false);
      }
    };
    document.addEventListener("mousedown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("mousedown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [modelMenuOpen]);

  // Discover workspaces from existing sessions so they appear in the dropdown.
  useEffect(() => {
    if (!active) return;
    let cancelled = false;

    invoke<AgentSessionSummary[]>("list_agent_sessions", { workspace: null })
      .then((allSessions) => {
        if (cancelled) return;
        const fromSessions = allSessions
          .map((session) => session.workspace)
          .filter((ws) => typeof ws === "string" && ws.trim().length > 0);
        if (fromSessions.length === 0) return;

        setWorkspaces((current) => {
          const merged = Array.from(new Set([...current, ...fromSessions]));
          if (merged.length !== current.length) {
            try {
              localStorage.setItem(
                "orbit:agent-workspaces",
                JSON.stringify(merged)
              );
            } catch {
              // ignore storage errors
            }
          }
          return merged;
        });
      })
      .catch(() => {
        // Non-fatal: saved workspaces remain available in the dropdown.
      });

    return () => {
      cancelled = true;
    };
  }, [active]);

  // Load sessions scoped to the active workspace.
  useEffect(() => {
    if (!active) return;
    if (!workspace) {
      setSessions([]);
      setActiveSessionId(null);
      setIsLoadingSessions(false);
      return;
    }

    let cancelled = false;
    setIsLoadingSessions(true);
    invoke<AgentSessionSummary[]>("list_agent_sessions", {
      workspace,
    })
      .then((loaded) => {
        if (cancelled) return;

        setSessions(loaded);
        setActiveSessionId((current) => {
          if (current && loaded.some((session) => session.id === current)) {
            return current;
          }
          return loaded[0]?.id ?? null;
        });
      })
      .catch((loadError) => {
        if (cancelled) return;
        setError(`Could not load agent sessions: ${getErrorMessage(loadError)}`);
      })
      .finally(() => {
        if (!cancelled) setIsLoadingSessions(false);
      });

    return () => {
      cancelled = true;
    };
  }, [active, workspace]);

  // Load the project instructions for the active workspace.
  useEffect(() => {
    if (!workspace) {
      setProjectMemory({
        content: "",
        source: "none",
        path: null,
        editable: true,
      });
      setMemoryDraft("");
      return;
    }

    let cancelled = false;
    invoke<ProjectMemory>("get_agent_project_memory", { workspace })
      .then((loaded) => {
        if (cancelled) return;
        setProjectMemory(loaded);
        setMemoryDraft(loaded.content);
      })
      .catch((loadError) => {
        if (cancelled) return;
        setError(
          `Could not load project instructions: ${getErrorMessage(loadError)}`
        );
      });

    return () => {
      cancelled = true;
    };
  }, [workspace]);

  // Load the permission rules for the active workspace.
  useEffect(() => {
    if (!workspace) {
      setPermissions(emptyPermissions());
      setPermissionDraft(emptyPermissions());
      return;
    }

    let cancelled = false;
    invoke<PermissionSet>("get_agent_permissions", { workspace })
      .then((loaded) => {
        if (cancelled) return;
        setPermissions(loaded);
        setPermissionDraft(loaded);
      })
      .catch((loadError) => {
        if (cancelled) return;
        setError(`Could not load permission rules: ${getErrorMessage(loadError)}`);
      });

    return () => {
      cancelled = true;
    };
  }, [workspace]);

  /**
   * Save everything the settings dialog edits.
   *
   * The rules and the instructions are saved together so one Save button
   * covers the whole dialog. A failure in either is reported, but the other
   * is still saved: the two are independent, and a rules failure should not
   * silently discard the instructions the user just wrote.
   */
  const saveSettings = useCallback(async () => {
    if (!workspace) return;

    let failed = false;

    try {
      await invoke("set_agent_permissions", {
        workspace,
        permissions: permissionDraft,
      });
      setPermissions(permissionDraft);
    } catch (saveError) {
      failed = true;
      setError(`Could not save permission rules: ${getErrorMessage(saveError)}`);
    }

    if (isMemoryEditable(projectMemory)) {
      try {
        await invoke("set_agent_project_memory", {
          workspace,
          content: memoryDraft,
        });
        setProjectMemory((current) => ({ ...current, content: memoryDraft }));
      } catch (saveError) {
        failed = true;
        setError(
          `Could not save project instructions: ${getErrorMessage(saveError)}`
        );
      }
    }

    if (!failed) {
      setNotice("Settings saved.");
      setError(null);
    }

    setSettingsOpen(false);
  }, [memoryDraft, permissionDraft, projectMemory, workspace]);

  // Load the subagents available for the active workspace.
  useEffect(() => {
    if (!workspace) {
      setSubagents([]);
      return;
    }

    let cancelled = false;
    invoke<AgentDefinition[]>("list_agent_subagents", { workspace })
      .then((loaded) => {
        if (cancelled) return;
        setSubagents(loaded);
      })
      .catch(() => {
        // A missing roster is not worth interrupting the user for.
        if (!cancelled) setSubagents([]);
      });

    return () => {
      cancelled = true;
    };
  }, [workspace]);

  // Load the transcript for the selected session.
  useEffect(() => {
    if (!activeSessionId) {
      setMessages([]);
      return;
    }

    let cancelled = false;
    invoke<StoredAgentMessage[]>("get_agent_session", {
      sessionId: activeSessionId,
    })
      .then((stored) => {
        if (cancelled) return;
        // Keep any message that is still being streamed: the reload can land
        // after the turn has started, and replacing it would drop the
        // in-flight content on the floor.
        setMessages((current) => {
          // Only keep in-flight messages when they belong to this session.
          const inFlightFromState =
            streamingSessionId.current === activeSessionId
              ? current.filter((message) => !message.persisted)
              : [];
          const trackedInFlight =
            inFlightAssistantRef.current?.sessionId === activeSessionId
              ? inFlightAssistantRef.current.message
              : null;
          const inFlight =
            trackedInFlight &&
            !inFlightFromState.some((m) => m.id === trackedInFlight.id)
              ? [...inFlightFromState, trackedInFlight]
              : inFlightFromState;
          const loaded: AgentTranscriptMessage[] = stored.map((message) => ({
            id: `stored_${message.id}`,
            role:
              message.role === "user" ||
              message.role === "assistant" ||
              message.role === "system"
                ? message.role
                : "assistant",
            content: message.content,
            toolCalls: parseStoredToolCalls(message.toolCalls),
            persisted: true,
          }));
          // A message can be in both the stored transcript and the in-flight
          // list, so the two are merged rather than concatenated.
          return mergeReloadedTranscript(loaded, inFlight);
        });
      })
      .catch((loadError) => {
        if (cancelled) return;
        setError(`Could not load the transcript: ${getErrorMessage(loadError)}`);
      });

    return () => {
      cancelled = true;
    };
  }, [activeSessionId]);

  // Track whether the user is near the bottom of the transcript so streaming
  // does not hijack scroll when they scroll up to read earlier output.
  const handleTranscriptScroll = useCallback(() => {
    const el = transcriptRef.current;
    if (!el) return;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    const nearBottom = distanceFromBottom < 80;
    isNearBottomRef.current = nearBottom;
    setShowScrollButton(!nearBottom);
  }, []);

  const scrollToBottom = useCallback((behavior: ScrollBehavior = "smooth") => {
    isNearBottomRef.current = true;
    setShowScrollButton(false);
    transcriptEndRef.current?.scrollIntoView({ behavior });
  }, []);

  // Keep the transcript pinned to the bottom as it grows, unless the user
  // intentionally scrolled up.
  useEffect(() => {
    if (isNearBottomRef.current) {
      transcriptEndRef.current?.scrollIntoView({ behavior: "auto" });
    }
  }, [messages]);

  // Auto-resize the composer textarea to fit its content up to a max height.
  useEffect(() => {
    const el = composerRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
  }, [input]);

  const refreshSessions = useCallback(async () => {
    try {
      const loaded = await invoke<AgentSessionSummary[]>("list_agent_sessions", {
        workspace: workspace || null,
      });
      setSessions(loaded);
    } catch (refreshError) {
      setError(`Could not refresh sessions: ${getErrorMessage(refreshError)}`);
    }
  }, [workspace]);

  const selectWorkspace = useCallback(
    (nextWorkspace: string) => {
      setWorkspaceMenuOpen(false);
      if (nextWorkspace === workspace) return;

      setWorkspace(nextWorkspace);
      setActiveSessionId(null);
      setMessages([]);
      setWorkspaceInfo(null);
      setGraphSummary(null);
      setError(null);
      setNotice(null);
    },
    [workspace]
  );

  const pickWorkspace = useCallback(async () => {
    setWorkspaceMenuOpen(false);
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: "Add a workspace folder for the agent",
      });
      if (typeof selected !== "string") return;

      setWorkspaces((current) => {
        const merged = Array.from(new Set([selected, ...current]));
        try {
          localStorage.setItem(
            "orbit:agent-workspaces",
            JSON.stringify(merged)
          );
        } catch {
          // ignore storage errors
        }
        return merged;
      });
      selectWorkspace(selected);
    } catch (pickError) {
      setError(`Could not open the folder picker: ${getErrorMessage(pickError)}`);
    }
  }, [selectWorkspace]);

  const buildGraph = useCallback(
    async (force = false) => {
      if (!workspace) return;
      setIsBuildingGraph(true);
      setError(null);
      setNotice(null);
      try {
        const info = await invoke<AgentWorkspaceInfo>("build_agent_graph", {
          workspace,
          force,
        });
        setWorkspaceInfo(info);
        setNotice(
          `Indexed ${info.files} file${info.files === 1 ? "" : "s"} and ${
            info.symbols
          } symbol${info.symbols === 1 ? "" : "s"}.`
        );
      } catch (buildError) {
        setError(`Could not index the workspace: ${getErrorMessage(buildError)}`);
      } finally {
        setIsBuildingGraph(false);
      }
    },
    [workspace]
  );

  const createSession = useCallback(async () => {
    if (!workspace) {
      setError("Choose a workspace folder before starting a session.");
      return;
    }
    try {
      const session = await invoke<AgentSessionSummary>("create_agent_session", {
        title: null,
        workspace,
        model: selectedModel,
      });
      setSessions((current) => [session, ...current]);
      setActiveSessionId(session.id);
      setMessages([]);
      setError(null);
    } catch (createError) {
      setError(`Could not create a session: ${getErrorMessage(createError)}`);
    }
  }, [workspace, selectedModel]);

  const deleteSession = useCallback(
    async (sessionId: string) => {
      try {
        await invoke("delete_agent_session", { sessionId });
        setSessions((current) =>
          current.filter((session) => session.id !== sessionId)
        );
        setActiveSessionId((current) => {
          if (current !== sessionId) return current;
          const remaining = sessions.filter((session) => session.id !== sessionId);
          return remaining[0]?.id ?? null;
        });
      } catch (deleteError) {
        setError(`Could not delete the session: ${getErrorMessage(deleteError)}`);
      }
    },
    [sessions]
  );

  const startRenameSession = useCallback((session: AgentSessionSummary) => {
    setEditingSessionId(session.id);
    setEditingSessionTitle(session.title);
  }, []);

  const cancelRenameSession = useCallback(() => {
    setEditingSessionId(null);
    setEditingSessionTitle("");
  }, []);

  const commitRenameSession = useCallback(async () => {
    if (!editingSessionId) return;
    const trimmed = editingSessionTitle.trim();
    const targetId = editingSessionId;
    setEditingSessionId(null);
    setEditingSessionTitle("");
    if (!trimmed) return;

    try {
      await invoke("rename_agent_session", {
        sessionId: targetId,
        title: trimmed,
      });
      setSessions((current) =>
        current.map((session) =>
          session.id === targetId ? { ...session, title: trimmed } : session
        )
      );
    } catch (renameError) {
      setError(`Could not rename the session: ${getErrorMessage(renameError)}`);
    }
  }, [editingSessionId, editingSessionTitle]);

  const toggleTool = useCallback((id: string) => {
    setExpandedTools((current) => {
      const next = new Set(current);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      return next;
    });
  }, []);

  const toggleToolSandbox = useCallback((messageId: string) => {
    setExpandedToolSandboxes((current) => {
      const next = new Set(current);
      if (next.has(messageId)) {
        next.delete(messageId);
      } else {
        next.add(messageId);
      }
      return next;
    });
  }, []);

  const resolveApproval = useCallback(
    async (
      ownerRequestId: number,
      approvalId: string,
      approved: boolean,
      allowForSession = false,
      toolName?: string
    ) => {
      // The card knows which turn asked for it, so the answer goes to that
      // turn rather than to whichever turn happens to be current. The card is
      // identified by the pair — the same approval id can be in flight in two
      // turns at once, and answering the wrong one would approve a command
      // the user never looked at.
      setPendingApprovals((current) =>
        current.filter(
          (item) => !(item.id === approvalId && item.requestId === ownerRequestId)
        )
      );
      try {
        await invoke("resolve_agent_approval", {
          requestId: ownerRequestId,
          approvalId,
          approved,
          allowForSession: allowForSession || null,
          sessionId: allowForSession ? activeSessionId : null,
          toolName: allowForSession ? (toolName ?? null) : null,
        });
        if (approved && allowForSession && toolName) {
          setNotice(
            `Allowed ${toolLabel(toolName).toLowerCase()} for the rest of this session.`
          );
        }
      } catch {
        // The turn may already have ended.
      }
    },
    [activeSessionId]
  );

  const revertMessageFiles = useCallback(
    async (message: AgentTranscriptMessage, targetPath?: string) => {
      if (!workspace || isRunning) return;
      const traces = message.toolCalls ?? [];
      const editsToRevert: Array<{
        path: string;
        existed: boolean | null;
        oldText: string | null;
        oldString: string | null;
        newString: string | null;
      }> = [];

      for (let j = traces.length - 1; j >= 0; j -= 1) {
        const trace = traces[j];
        if (
          trace.status !== "completed" ||
          (trace.name !== "write_file" && trace.name !== "edit_file")
        ) {
          continue;
        }
        const args = trace.arguments ?? {};
        const undo =
          typeof args._undo === "object" && args._undo !== null
            ? (args._undo as Record<string, unknown>)
            : null;
        const path =
          typeof undo?.path === "string"
            ? undo.path
            : typeof args.path === "string"
              ? args.path
              : "";
        if (!path) continue;
        if (targetPath && path !== targetPath) continue;
        if (!targetPath && revertedFiles.has(`${message.id}:${path}`)) continue;

        editsToRevert.push({
          path,
          existed: typeof undo?.existed === "boolean" ? undo.existed : null,
          oldText: typeof undo?.oldText === "string" ? undo.oldText : null,
          oldString:
            typeof args.old_string === "string" ? args.old_string : null,
          newString:
            typeof args.new_string === "string" ? args.new_string : null,
        });
      }

      if (editsToRevert.length === 0) return;

      try {
        await invoke<{ restored: number; removed: number }>(
          "restore_agent_files",
          { workspace, edits: editsToRevert }
        );
        if (targetPath) {
          setRevertedFiles((current) => {
            const next = new Set(current);
            next.add(`${message.id}:${targetPath}`);
            return next;
          });
          setNotice(`Reverted ${targetPath}.`);
        } else {
          setRevertedFiles((current) => {
            const next = new Set(current);
            for (const edit of editsToRevert) {
              next.add(`${message.id}:${edit.path}`);
            }
            return next;
          });
          setReviewedMessages((current) => {
            const next = new Set(current);
            next.add(message.id);
            return next;
          });
          setNotice("Reverted all file changes from this turn.");
        }
      } catch (revertError) {
        setError(
          `Could not revert file changes: ${getErrorMessage(revertError)}`
        );
      }
    },
    [isRunning, revertedFiles, workspace]
  );

  // Tick elapsed seconds while a turn is running so the work header updates live.
  useEffect(() => {
    if (!isRunning) {
      setLiveElapsedSeconds(0);
      return;
    }
    const startedAt = turnStartedAtRef.current ?? Date.now();
    setLiveElapsedSeconds(Math.max(0, Math.floor((Date.now() - startedAt) / 1000)));
    const interval = window.setInterval(() => {
      setLiveElapsedSeconds(Math.max(0, Math.floor((Date.now() - startedAt) / 1000)));
    }, 1000);
    return () => window.clearInterval(interval);
  }, [isRunning]);

  const stopTurn = useCallback(async () => {
    requestSequence.current += 1;
    if (streamingMessageId) {
      if (turnStartedAtRef.current !== null) {
        const secs = Math.max(
          1,
          Math.round((Date.now() - turnStartedAtRef.current) / 1000)
        );
        setMessageDurations((current) => ({
          ...current,
          [streamingMessageId]: secs,
        }));
      }
      setStoppedMessageIds((current) => {
        const next = new Set(current);
        next.add(streamingMessageId);
        return next;
      });
    }
    turnStartedAtRef.current = null;
    inFlightAssistantRef.current = null;
    setIsRunning(false);
    setRunningSessionId(null);
    setStreamingMessageId(null);
    streamingSessionId.current = null;
    setPendingApprovals((current) => {
      for (const item of current) {
        void invoke("resolve_agent_approval", {
          requestId: item.requestId,
          approvalId: item.id,
          approved: false,
        }).catch(() => undefined);
      }
      return [];
    });
    try {
      await invoke("cancel_agent_chat", { requestId: requestId.current });
    } catch {
      // The turn may already have finished; nothing to do.
    }
  }, [streamingMessageId]);

  // Allow pressing Escape to stop an active agent turn when no modal is open.
  useEffect(() => {
    if (!active || !isRunning || settingsOpen) return;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        void stopTurn();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [active, isRunning, settingsOpen, stopTurn]);

  /**
   * Run one turn of the agent.
   *
   * `text` is the question to send. `history` is the conversation that leads
   * up to it — the retry passes the transcript with the failed turn already
   * removed, so the agent does not see the attempt it is replacing.
   */
  const runTurn = useCallback(
    async (text: string, history: AgentTranscriptMessage[]) => {
      if (!workspace) {
        setError("Choose a workspace folder before sending a message.");
        return;
      }
      if (!selectedModel) {
        setError("Choose a model for the agent.");
        return;
      }

      // The first message creates the session, so the transcript has somewhere
      // to live from the start.
      let sessionId = activeSessionId;
      let isNewSessionFirstMessage =
        !sessionId ||
        (activeSession?.id === sessionId &&
          activeSession.title === "New session" &&
          history.length === 0);
      if (!sessionId) {
        try {
          const session = await invoke<AgentSessionSummary>(
            "create_agent_session",
            { title: text, workspace, model: selectedModel }
          );
          sessionId = session.id;
          setSessions((current) => [session, ...current]);
          setActiveSessionId(session.id);
        } catch (createError) {
          setError(`Could not create a session: ${getErrorMessage(createError)}`);
          return;
        }
      }

      const requestMessages = buildRequestMessages(history);
      const nextUserMessage: AgentTranscriptMessage = {
        id: nextMessageId("user"),
        role: "user",
        content: text,
      };
      const assistantMessage: AgentTranscriptMessage = {
        id: nextMessageId("assistant"),
        role: "assistant",
        content: "",
        thinking: "",
        toolCalls: [],
      };
      // The target the stream writes into, captured before any state update
      // can change the message list.
      const assistantMessageId = assistantMessage.id;
      const userMessageId = nextUserMessage.id;

      isNearBottomRef.current = true;
      setShowScrollButton(false);
      setMessageModels((current) => ({
        ...current,
        [assistantMessageId]: {
          provider: selectedProvider,
          model: selectedModel,
        },
      }));
      setMessages((current) => [...current, nextUserMessage, assistantMessage]);
      setInput("");
      setError(null);
      setNotice(null);
      setIsRunning(true);
      setRunningSessionId(sessionId);
      inFlightAssistantRef.current = { sessionId, message: assistantMessage };
      turnStartedAtRef.current = Date.now();
      setStreamingMessageId(assistantMessageId);
      setFailedMessageId(null);

      if (isNewSessionFirstMessage) {
        const targetSessionId = sessionId;
        void invoke<string>("generate_agent_session_title", {
          sessionId: targetSessionId,
          model: selectedModel,
          provider: selectedProvider,
          prompt: text,
        })
          .then((generatedTitle) => {
            if (!generatedTitle) return;
            setSessions((current) =>
              current.map((session) =>
                session.id === targetSessionId
                  ? { ...session, title: generatedTitle }
                  : session
              )
            );
          })
          .catch(() => {
            // Fall back to the raw prompt title if generation fails.
            if (activeSession?.title === "New session") {
              void invoke("rename_agent_session", {
                sessionId: targetSessionId,
                title: text,
              }).catch(() => undefined);
            }
          });
      }

      const sequence = ++requestSequence.current;
      requestId.current += 1;
      const thisRequestId = requestId.current;
      // The in-flight assistant message belongs to this session. A transcript
      // reload for any other session must not pull it in.
      streamingSessionId.current = sessionId;

      // Persist the user turn so an interrupted session still shows it.
      //
      // Once it is stored, the local copy is marked persisted too. That flag
      // is what keeps a transcript reload from showing the turn twice: the
      // reload reads the stored copy, and the local copy is dropped because
      // it is no longer in flight. Without it, sending the first message of a
      // new session shows the message once from the reload and once from
      // the local copy.
      void invoke<number>("append_agent_message", {
        sessionId,
        role: "user",
        content: text,
        toolCalls: null,
      })
        .then((storedId) => {
          setMessages((current) =>
            current.map((message) =>
              message.id === userMessageId
                ? { ...message, id: `stored_${storedId}`, persisted: true }
                : message
            )
          );
        })
        .catch(() => undefined);

      pendingContent.current = "";
      pendingThinking.current = "";
      pendingToolUpdates.current = [];

      const flushBuffers = () => {
        const contentChunk = pendingContent.current;
        const thinkingChunk = pendingThinking.current;
        const toolUpdates = pendingToolUpdates.current;
        if (!contentChunk && !thinkingChunk && toolUpdates.length === 0) return;

        pendingContent.current = "";
        pendingThinking.current = "";
        pendingToolUpdates.current = [];

        if (inFlightAssistantRef.current?.message.id === assistantMessageId) {
          const [updated] = appendStreamedText(
            [inFlightAssistantRef.current.message],
            assistantMessageId,
            contentChunk,
            thinkingChunk,
            toolUpdates
          );
          if (updated) {
            inFlightAssistantRef.current = {
              sessionId: inFlightAssistantRef.current.sessionId,
              message: updated,
            };
          }
        }

        // Merge by id, not by position: the transcript can be reloaded from
        // the database mid-turn, and a positional target would write the
        // streamed text into the wrong message.
        setMessages((current) =>
          appendStreamedText(
            current,
            assistantMessageId,
            contentChunk,
            thinkingChunk,
            toolUpdates
          )
        );
      };

      const channel = new Channel<AgentEvent>();
      channel.onmessage = (event) => {
        if (requestSequence.current !== sequence) return;
        if (event.kind === "content") {
          pendingContent.current += event.text;
        } else if (event.kind === "thinking") {
          pendingThinking.current += event.text;
        } else if (event.kind === "commandApprovalRequest") {
          setPendingApprovals((current) => [
            ...current,
            {
              id: event.id,
              requestId: thisRequestId,
              command: event.command,
              cwd: event.cwd,
            },
          ]);
          return;
        } else if (event.kind === "fileApprovalRequest") {
          setPendingApprovals((current) => [
            ...current,
            {
              id: event.id,
              requestId: thisRequestId,
              path: event.path,
              operation: event.operation,
              diff: event.diff,
            },
          ]);
          return;
        } else if (event.kind === "meterUpdate") {
          setTurnMeter(event.meter);
          return;
        } else {
          pendingToolUpdates.current.push(event.call);
        }
        if (streamFlushFrame.current === null) {
          streamFlushFrame.current =
            window.requestAnimationFrame(() => {
              streamFlushFrame.current = null;
              flushBuffers();
            });
        }
      };

      try {
        const response = await invoke<{
          content: string;
          thinking: string;
          toolCalls: AgentToolTrace[];
          cancelled: boolean;
          graphSummary: AgentGraphSummary | null;
        }>("agent_chat", {
          requestId: thisRequestId,
          sessionId,
          model: selectedModel,
          provider: selectedProvider,
          messages: [...requestMessages, { role: "user", content: text }],
          workspace,
          enableTools: true,
          enableThinking: thinkingMode !== "off",
          commandMode,
          harnessProfile,
          onEvent: channel,
        });

        if (requestSequence.current !== sequence) return;

        // Make sure anything buffered after the last animation frame lands.
        if (streamFlushFrame.current !== null) {
          window.cancelAnimationFrame(streamFlushFrame.current);
          streamFlushFrame.current = null;
        }
        flushBuffers();

        // The backend writes the assistant turn before `agent_chat` returns,
        // so the local copy is now in the database too. Marking it persisted
        // keeps a later reload from showing the reply a second time.
        setMessages((current) =>
          current.map((message) =>
            message.id === assistantMessageId
              ? { ...message, persisted: true }
              : message
          )
        );

        if (response.graphSummary) {
          setGraphSummary(response.graphSummary);
        }

        await refreshSessions();
      } catch (chatError) {
        if (requestSequence.current !== sequence) return;
        setError(`The agent could not finish the turn: ${getErrorMessage(chatError)}`);
        // The turn is remembered so the retry button knows which one to run
        // again.
        setFailedMessageId(assistantMessageId);
      } finally {
        if (requestSequence.current === sequence) {
          if (turnStartedAtRef.current !== null) {
            const secs = Math.max(
              1,
              Math.round((Date.now() - turnStartedAtRef.current) / 1000)
            );
            setMessageDurations((current) => ({
              ...current,
              [assistantMessageId]: secs,
            }));
          }
          turnStartedAtRef.current = null;
          inFlightAssistantRef.current = null;
          setIsRunning(false);
          setRunningSessionId(null);
          setStreamingMessageId(null);
          setPendingApprovals([]);
          streamingSessionId.current = null;
        }
      }
    },
    [
      activeSession,
      activeSessionId,
      commandMode,
      thinkingMode,
      harnessProfile,
      refreshSessions,
      selectedModel,
      selectedProvider,
      workspace,
    ]
  );

  const sendMessage = useCallback(
    async (event: FormEvent) => {
      event.preventDefault();
      const text = input.trim();
      if (!text || isRunning) return;
      await runTurn(text, messages);
    },
    [input, isRunning, messages, runTurn]
  );

  /**
   * Run a failed turn again.
   *
   * The turn is dropped from the stored transcript as well as from the local
   * one — otherwise the next reload would show it again, and the agent would
   * see the attempt it is replacing as part of the conversation.
   */
  const retryTurn = useCallback(
    async (messageId: string) => {
      if (isRunning || isRetrying) return;

      const failedIndex = messages.findIndex(
        (message) => message.id === messageId
      );
      if (failedIndex === -1) return;

      const prompt = retryPrompt(messages, failedIndex);
      if (!prompt) return;

      const start = turnStartIndex(messages, failedIndex);
      if (start === null) return;

      // The stored copy of the turn goes first. The id of the first message of
      // the turn is the boundary: everything from it onwards is the turn.
      const storedStart = storedMessageId(messages[start].id);
      if (storedStart !== null && activeSessionId) {
        try {
          await invoke("delete_agent_messages_from", {
            sessionId: activeSessionId,
            fromId: storedStart,
          });
        } catch (deleteError) {
          setError(
            `Could not drop the failed turn: ${getErrorMessage(deleteError)}`
          );
          return;
        }
      }

      const history = dropTurn(messages, failedIndex);
      setMessages(history);
      setFailedMessageId(null);
      setIsRetrying(true);
      try {
        await runTurn(prompt, history);
      } finally {
        setIsRetrying(false);
      }
    },
    [
      activeSessionId,
      isRetrying,
      isRunning,
      messages,
      runTurn,
    ]
  );

  /**
   * Rewind the conversation to just before a given user message, reverting any
   * file edits/creations from the undone turns, removing the turns from both
   * the UI and the database, and placing that message's text back into the
   * composer so the user can edit or resend it.
   */
  const restoreToMessage = useCallback(
    async (messageId: string) => {
      if (isRunning || isRetrying) return;

      const targetIndex = messages.findIndex(
        (message) => message.id === messageId
      );
      if (targetIndex === -1) return;

      const targetMessage = messages[targetIndex];
      const undoneMessages = messages.slice(targetIndex);

      // Collect completed file-mutating tool calls in reverse chronological
      // order so multiple edits to the same file unwind cleanly.
      const editsToRevert: Array<{
        path: string;
        existed: boolean | null;
        oldText: string | null;
        oldString: string | null;
        newString: string | null;
      }> = [];

      for (let i = undoneMessages.length - 1; i >= 0; i -= 1) {
        const traces = undoneMessages[i].toolCalls ?? [];
        for (let j = traces.length - 1; j >= 0; j -= 1) {
          const trace = traces[j];
          if (
            trace.status !== "completed" ||
            (trace.name !== "write_file" && trace.name !== "edit_file")
          ) {
            continue;
          }
          const args = trace.arguments ?? {};
          const undo =
            typeof args._undo === "object" && args._undo !== null
              ? (args._undo as Record<string, unknown>)
              : null;
          const path =
            typeof undo?.path === "string"
              ? undo.path
              : typeof args.path === "string"
                ? args.path
                : "";
          if (!path) continue;
          editsToRevert.push({
            path,
            existed: typeof undo?.existed === "boolean" ? undo.existed : null,
            oldText: typeof undo?.oldText === "string" ? undo.oldText : null,
            oldString:
              typeof args.old_string === "string" ? args.old_string : null,
            newString:
              typeof args.new_string === "string" ? args.new_string : null,
          });
        }
      }

      let fileSummary = "";
      if (editsToRevert.length > 0 && workspace) {
        try {
          const result = await invoke<{ restored: number; removed: number }>(
            "restore_agent_files",
            { workspace, edits: editsToRevert }
          );
          const parts: string[] = [];
          if (result.restored > 0) {
            parts.push(
              `reverted ${result.restored} file${result.restored === 1 ? "" : "s"}`
            );
          }
          if (result.removed > 0) {
            parts.push(
              `removed ${result.removed} created file${result.removed === 1 ? "" : "s"}`
            );
          }
          if (parts.length > 0) {
            fileSummary = ` (${parts.join(", ")})`;
          }
        } catch (restoreError) {
          setError(
            `Could not revert file changes: ${getErrorMessage(restoreError)}`
          );
          return;
        }
      }

      const storedStart = storedMessageId(targetMessage.id);
      if (storedStart !== null && activeSessionId) {
        try {
          await invoke("delete_agent_messages_from", {
            sessionId: activeSessionId,
            fromId: storedStart,
          });
        } catch (deleteError) {
          setError(
            `Could not restore the conversation: ${getErrorMessage(deleteError)}`
          );
          return;
        }
      }

      setMessages(messages.slice(0, targetIndex));
      setFailedMessageId(null);
      setError(null);
      setInput(targetMessage.content);
      setNotice(`Conversation restored to before this message${fileSummary}.`);
      composerRef.current?.focus();
    },
    [activeSessionId, isRetrying, isRunning, messages, workspace]
  );

  /**
   * Copy a message's content to the clipboard.
   *
   * The button shows a check mark for a moment so the user can see that the
   * copy happened.
   */
  const copyMessage = useCallback(
    async (messageId: string, content: string) => {
      try {
        await navigator.clipboard.writeText(content);
      } catch {
        setError("Could not copy the message to the clipboard.");
        return;
      }

      setCopiedMessageId(messageId);
      if (copyResetTimer.current !== null) {
        window.clearTimeout(copyResetTimer.current);
      }
      copyResetTimer.current = window.setTimeout(() => {
        setCopiedMessageId(null);
        copyResetTimer.current = null;
      }, 1500);
    },
    []
  );

  // The copy button's timer must not outlive the page.
  useEffect(
    () => () => {
      if (copyResetTimer.current !== null) {
        window.clearTimeout(copyResetTimer.current);
      }
    },
    []
  );

  const toggleThinking = useCallback(
    (messageId: string, isStreamingMessage: boolean) => {
      const key = `thinking-${messageId}`;
      if (isStreamingMessage) {
        setCollapsedThinking((current) => {
          const next = new Set(current);
          if (next.has(key)) {
            next.delete(key);
          } else {
            next.add(key);
          }
          return next;
        });
        return;
      }
      setExpandedTools((current) => {
        const next = new Set(current);
        if (next.has(key)) {
          next.delete(key);
        } else {
          next.add(key);
        }
        return next;
      });
    },
    []
  );

  return (
    <section className="agent-page" hidden={!active}>
      <aside className="agent-sidebar">
        <div className="agent-sidebar-header">
          <div className="agent-workspace" ref={workspaceMenuRef}>
            <button
              type="button"
              className="agent-workspace-button"
              onClick={() => setWorkspaceMenuOpen((openState) => !openState)}
              aria-expanded={workspaceMenuOpen}
              aria-haspopup="listbox"
              title={workspace || "Select a workspace"}
            >
              <FolderOpen size={15} />
              <span className="agent-workspace-name">
                {workspace ? workspaceLabel(workspace) : "Select workspace"}
              </span>
              <ChevronDown
                size={14}
                className={`agent-workspace-chevron ${
                  workspaceMenuOpen ? "is-open" : ""
                }`}
              />
            </button>
            {workspace && (
              <button
                className="agent-icon-button"
                onClick={() => void buildGraph(false)}
                disabled={isBuildingGraph}
                title="Rebuild the code knowledge graph"
              >
                {isBuildingGraph ? (
                  <Loader2 size={14} className="is-spinning" />
                ) : (
                  <Network size={14} />
                )}
              </button>
            )}

            {workspaceMenuOpen && (
              <div className="agent-workspace-menu" role="listbox">
                {workspaces.length > 0 ? (
                  <div className="agent-workspace-menu-list">
                    {workspaces.map((ws) => {
                      const isSelected = ws === workspace;
                      return (
                        <button
                          key={ws}
                          type="button"
                          role="option"
                          aria-selected={isSelected}
                          className={`agent-workspace-option ${
                            isSelected ? "is-selected" : ""
                          }`}
                          onClick={() => selectWorkspace(ws)}
                          title={ws}
                        >
                          <span className="agent-workspace-option-text">
                            <strong>{workspaceLabel(ws)}</strong>
                            <small>{shortenPath(ws)}</small>
                          </span>
                          {isSelected && <Check size={13} />}
                        </button>
                      );
                    })}
                  </div>
                ) : (
                  <div className="agent-workspace-menu-empty">
                    No workspaces added yet
                  </div>
                )}

                <div className="agent-workspace-menu-divider" />
                <button
                  type="button"
                  className="agent-workspace-add"
                  onClick={() => void pickWorkspace()}
                >
                  <Plus size={14} />
                  <span>Add workspace</span>
                </button>
              </div>
            )}
          </div>
          {workspace && (
            <p className="agent-workspace-path" title={workspace}>
              {shortenPath(workspace)}
            </p>
          )}
        </div>

        <div className="agent-graph-stats">
          {workspaceInfo ? (
            <>
              <div className="agent-stat">
                <strong>{workspaceInfo.files}</strong>
                <span>files</span>
              </div>
              <div className="agent-stat">
                <strong>{workspaceInfo.symbols}</strong>
                <span>symbols</span>
              </div>
              {graphSummary && (
                <div className="agent-stat">
                  <strong>{graphSummary.edgeCount}</strong>
                  <span>relations</span>
                </div>
              )}
            </>
          ) : (
            <button
              type="button"
              className="agent-stat agent-stat-rebuild"
              onClick={() => void buildGraph(false)}
              disabled={!workspace || isBuildingGraph}
              title={
                workspace
                  ? "Rebuild the code knowledge graph"
                  : "Choose a workspace folder first"
              }
            >
              {isBuildingGraph ? (
                <Loader2 size={14} className="is-spinning" />
              ) : (
                <Network size={14} />
              )}
              <span>{isBuildingGraph ? "Rebuilding graph..." : "Rebuild graph"}</span>
            </button>
          )}
        </div>

        {graphSummary && (
          <div className="agent-graph-provenance">
            <span title="Read directly from the source code">
              {graphSummary.extractedEdgeCount} extracted
            </span>
            <span title="Derived by resolving names across files">
              {graphSummary.inferredEdgeCount} inferred
            </span>
          </div>
        )}

        {workspace && subagents.length > 0 && (
          <div className="agent-subagents">
            <button
              className="agent-subagents-toggle"
              onClick={() => setSubagentsOpen((open) => !open)}
              aria-expanded={subagentsOpen}
            >
              {subagentsOpen ? (
                <ChevronDown size={12} />
              ) : (
                <ChevronRight size={12} />
              )}
              <Bot size={12} />
              <span>Subagents</span>
              <span className="agent-subagents-count">{subagents.length}</span>
            </button>

            {subagentsOpen && (
              <ul className="agent-subagents-list">
                {subagents.map((agent) => {
                  const tools = agentToolAllowlist(agent);
                  return (
                    <li key={agent.name} className="agent-subagent-entry">
                      <span className="agent-subagent-entry-name">
                        {agent.name}
                      </span>
                      <span
                        className="agent-subagent-entry-description"
                        title={agent.description}
                      >
                        {agent.description}
                      </span>
                      <span className="agent-subagent-entry-tools">
                        {tools.length > 0 ? (
                          <>
                            <span className="agent-subagent-entry-tools-label">
                              tools
                            </span>
                            {tools.join(", ")}
                          </>
                        ) : (
                          "no tools"
                        )}
                      </span>
                    </li>
                  );
                })}
              </ul>
            )}

            <p className="agent-subagents-note">
              Add your own in <code>.orbit/agents/</code>.
            </p>
          </div>
        )}

        <button
          className="agent-new-session"
          onClick={() => void createSession()}
          disabled={!workspace}
        >
          <Plus size={15} />
          <span>New session</span>
        </button>

        {workspace && sessions.length > 3 && (
          <div className="agent-session-search">
            <Search size={12} />
            <input
              type="text"
              value={sessionQuery}
              onChange={(event) => setSessionQuery(event.target.value)}
              placeholder="Filter sessions…"
              aria-label="Filter sessions"
            />
            {sessionQuery && (
              <button
                type="button"
                className="agent-icon-button"
                onClick={() => setSessionQuery("")}
                title="Clear filter"
                aria-label="Clear filter"
              >
                <X size={11} />
              </button>
            )}
          </div>
        )}

        <div className="agent-session-list">
          {isLoadingSessions ? (
            <p className="agent-empty">Loading sessions…</p>
          ) : !workspace ? (
            <p className="agent-empty">Choose a folder to view its sessions.</p>
          ) : sessions.length === 0 ? (
            <p className="agent-empty">No sessions for this folder yet.</p>
          ) : filteredSessions.length === 0 ? (
            <p className="agent-empty">No matching sessions.</p>
          ) : (
            filteredSessions.map((session) => {
              const isEditing = editingSessionId === session.id;
              return (
                <div
                  key={session.id}
                  className={`agent-session ${
                    session.id === activeSessionId ? "active" : ""
                  }`}
                >
                  {isEditing ? (
                    <input
                      className="agent-session-rename-input"
                      type="text"
                      value={editingSessionTitle}
                      onChange={(event) =>
                        setEditingSessionTitle(event.target.value)
                      }
                      onBlur={() => void commitRenameSession()}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") {
                          event.preventDefault();
                          void commitRenameSession();
                        } else if (event.key === "Escape") {
                          event.preventDefault();
                          cancelRenameSession();
                        }
                      }}
                      autoFocus
                      aria-label="Rename session"
                    />
                  ) : (
                    <>
                      <button
                        className="agent-session-button"
                        onClick={() => {
                          isNearBottomRef.current = true;
                          setShowScrollButton(false);
                          setActiveSessionId(session.id);
                          if (
                            session.workspace &&
                            session.workspace !== workspace
                          ) {
                            setWorkspace(session.workspace);
                          }
                          const match = models.find(
                            (entry) => entry.id === session.model
                          );
                          if (match) {
                            setSelectedModel(match.id);
                            setSelectedProvider(match.provider);
                          }
                        }}
                      >
                        <span className="agent-session-title">
                          {runningSessionId === session.id && (
                            <Loader2
                              size={11}
                              className="is-spinning"
                              style={{ marginRight: 5, verticalAlign: -1 }}
                            />
                          )}
                          {session.title}
                        </span>
                        {session.model && (
                          <span className="agent-session-meta">
                            {session.model}
                          </span>
                        )}
                      </button>
                      <div className="agent-session-actions">
                        <button
                          className="agent-icon-button"
                          onClick={() => startRenameSession(session)}
                          title="Rename this session"
                          aria-label="Rename this session"
                        >
                          <Pencil size={12} />
                        </button>
                        <button
                          className="agent-icon-button"
                          onClick={() => void deleteSession(session.id)}
                          title="Delete this session"
                          aria-label="Delete this session"
                        >
                          <Trash2 size={13} />
                        </button>
                      </div>
                    </>
                  )}
                </div>
              );
            })
          )}
        </div>
      </aside>

      <div className="agent-main">
        <header className="agent-toolbar">
          {selectedModel && selectedProvider && (
            <span
              className={`agent-provider-badge ${
                selectedProvider === "ollama" ? "is-local" : "is-external"
              }`}
              title={
                selectedProvider === "ollama"
                  ? "Local provider: Ollama"
                  : `External provider: ${selectedProvider}`
              }
            >
              {selectedProvider === "ollama" ? "Ollama" : selectedProvider}
            </span>
          )}
          <div className="agent-model-picker" ref={modelMenuRef}>
            {(() => {
              const activeModelOption = modelGroups
                .flatMap((group) => group.models)
                .find(
                  (model) =>
                    model.provider === selectedProvider &&
                    model.id === selectedModel
                );
              const selectedModelLabel =
                activeModelOption?.label ??
                (selectedModel ||
                  (isLoadingModels ? "Finding models..." : "No models available"));
              return (
                <>
                  <button
                    type="button"
                    className="agent-model-button"
                    onClick={() => setModelMenuOpen((openState) => !openState)}
                    aria-expanded={modelMenuOpen}
                    aria-haspopup="listbox"
                    title={selectedModelLabel}
                  >
                    <Bot size={15} />
                    <span className="agent-model-name">
                      {selectedModelLabel}
                    </span>
                    <ChevronDown
                      size={13}
                      className={`agent-model-chevron ${
                        modelMenuOpen ? "is-open" : ""
                      }`}
                    />
                  </button>

                  {modelMenuOpen && (
                    <div className="agent-model-menu" role="listbox">
                      {modelGroups.length === 0 ? (
                        <div className="agent-workspace-menu-empty">
                          {isLoadingModels
                            ? "Finding models..."
                            : "No models available"}
                        </div>
                      ) : (
                        <div className="agent-model-menu-list">
                          {modelGroups.map((group) => (
                            <div
                              key={group.provider}
                              className="agent-model-group"
                            >
                              <div className="agent-model-group-label">
                                {group.label}
                              </div>
                              {group.models.map((model) => {
                                const isSelected =
                                  model.provider === selectedProvider &&
                                  model.id === selectedModel;
                                return (
                                  <button
                                    key={`${model.provider}::${model.id}`}
                                    type="button"
                                    role="option"
                                    aria-selected={isSelected}
                                    className={`agent-model-option ${
                                      isSelected ? "is-selected" : ""
                                    }`}
                                    onClick={() => {
                                      setSelectedProvider(model.provider);
                                      setSelectedModel(model.id);
                                      setModelMenuOpen(false);
                                    }}
                                    title={model.label}
                                  >
                                    <span className="agent-model-option-label">
                                      {model.label}
                                    </span>
                                    {isSelected && <Check size={13} />}
                                  </button>
                                );
                              })}
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                </>
              );
            })()}
          </div>

          <div
            className="agent-mode-toggle"
            role="group"
            aria-label="Command execution mode"
          >
            <button
              type="button"
              className={`agent-mode-option ${
                commandMode === "approve" ? "active" : ""
              }`}
              onClick={() => setCommandMode("approve")}
              title="Ask before running shell commands"
            >
              <ShieldCheck size={13} />
              <span>Approve</span>
            </button>
            <button
              type="button"
              className={`agent-mode-option ${
                commandMode === "autopilot" ? "active" : ""
              }`}
              onClick={() => setCommandMode("autopilot")}
              title="Run shell commands automatically without asking"
            >
              <Zap size={13} />
              <span>Autopilot</span>
            </button>
          </div>

          <CustomSelect
            value={thinkingMode}
            options={THINKING_MODES.map((mode) => ({
              value: mode,
              label: `Thinking: ${THINKING_MODE_LABELS[mode]}`,
            }))}
            onChange={(value) => {
              const next = value as ThinkingMode;
              setThinkingMode(next);
              try {
                localStorage.setItem("orbit:agent-thinking-mode", next);
              } catch {
                // Ignore storage errors.
              }
            }}
            ariaLabel="Thinking mode"
            icon={<Brain size={13} />}
            title="Thinking mode — Auto (enable when model supports reasoning), On, or Off"
            className="agent-harness-select"
            buttonClassName="agent-thinking-button"
          />

          <CustomSelect
            value={harnessProfile}
            options={HARNESS_PROFILES.map((profile) => ({
              value: profile,
              label: `Harness: ${HARNESS_PROFILE_LABELS[profile]}`,
            }))}
            onChange={(value) => {
              const next = value as HarnessProfile;
              setHarnessProfile(next);
              try {
                localStorage.setItem("orbit:agent-harness-profile", next);
              } catch {
                // Ignore storage errors.
              }
            }}
            ariaLabel="Harness profile"
            title="Harness profile — Auto (Guided for Ollama, Hybrid for frontier), Hybrid, FreeHand, or Guided"
            className="agent-harness-select"
            buttonClassName="agent-thinking-button"
          />

          <button
            type="button"
            className="agent-toolbar-settings"
            onClick={() => setSettingsOpen(true)}
            title="Agent settings — mode, permission rules, and project instructions"
            aria-label="Agent settings"
          >
            <Settings2 size={14} />
            {countRules(permissions) > 0 && (
              <span className="agent-mode-count">{countRules(permissions)}</span>
            )}
          </button>
        </header>

        {(error || notice) && (
          <div className="agent-banner">
            {error ? (
              <span className="agent-banner-error">
                <X size={14} />
                {error}
              </span>
            ) : (
              <span className="agent-banner-notice">
                <Check size={14} />
                {notice}
              </span>
            )}
            <button
              className="agent-icon-button"
              onClick={() => {
                setError(null);
                setNotice(null);
              }}
              title="Dismiss"
            >
              <X size={13} />
            </button>
          </div>
        )}

        <div
          className="agent-transcript"
          ref={transcriptRef}
          onScroll={handleTranscriptScroll}
        >
          {messages.length === 0 ? (
            <div className="agent-welcome">
              <GitBranch size={26} />
              <h2>Explore a codebase with the agent</h2>
              <p>
                Pick a workspace folder, index it, and ask questions. The agent
                can read files, query a code knowledge graph built from your
                source, run commands, and make file changes — with a diff to
                review before anything is written.
              </p>
              {!workspace ? (
                <button
                  type="button"
                  className="agent-welcome-cta"
                  onClick={() => void pickWorkspace()}
                >
                  <FolderOpen size={14} />
                  <span>Choose workspace folder</span>
                </button>
              ) : (
                <div className="agent-starter-prompts">
                  {STARTER_PROMPTS.map((prompt) => (
                    <button
                      key={prompt}
                      type="button"
                      className="agent-starter-chip"
                      disabled={isRunning || !selectedModel}
                      onClick={() => void runTurn(prompt, messages)}
                    >
                      <Sparkles size={12} />
                      <span>{prompt}</span>
                    </button>
                  ))}
                </div>
              )}
            </div>
          ) : (
            messages.map((message, messageIndex) => {
              const isStreamingMessage =
                isRunning && message.id === streamingMessageId;
              const isLastMessage = messageIndex === messages.length - 1;
              const statusLabel = streamingStatusLabel(
                message,
                isStreamingMessage
              );
              const thinkingKey = `thinking-${message.id}`;
              const isThinkingOpen = isStreamingMessage
                ? !collapsedThinking.has(thinkingKey)
                : expandedTools.has(thinkingKey);
              const isToolSandboxOpen = expandedToolSandboxes.has(message.id);
              const fileEdits = message.toolCalls
                ? collectFileEdits(message.toolCalls)
                : [];
              const canContinue =
                !isRunning &&
                isLastMessage &&
                message.role === "assistant" &&
                hasRoundLimitNotice(message.content);
              const messageModelInfo =
                message.role === "assistant"
                  ? messageModels[message.id] ??
                    (activeSession?.model
                      ? { provider: "", model: activeSession.model }
                      : null)
                  : null;
              const messageModelLabel = messageModelInfo
                ? messageModelInfo.provider
                  ? `${providerDisplayName(messageModelInfo.provider)} / ${messageModelInfo.model}`
                  : messageModelInfo.model
                : null;
              const isWorkOpen = expandedWork.has(message.id);
              const hasWork =
                Boolean(message.thinking) ||
                Boolean(message.toolCalls && message.toolCalls.length > 0);
              const fallbackToolSecs =
                message.toolCalls && message.toolCalls.length > 0
                  ? Math.max(
                      1,
                      Math.round(
                        message.toolCalls.reduce(
                          (sum, trace) => sum + (trace.durationMs ?? 0),
                          0
                        ) / 1000
                      )
                    )
                  : 0;
              const workedSeconds =
                messageDurations[message.id] ?? fallbackToolSecs;
              const workLabel = isStreamingMessage
                ? liveElapsedSeconds > 0
                  ? `Working for ${liveElapsedSeconds}s`
                  : "Working..."
                : workedSeconds > 0
                ? `Worked for ${workedSeconds}s`
                : "Worked";

              return (
                <div
                  key={message.id}
                  className={`agent-message agent-message-${message.role}`}
                >
                  {message.role === "assistant" &&
                    (hasWork || isStreamingMessage) && (
                      <div className="agent-work-wrap">
                        <button
                          type="button"
                          className="agent-work-toggle"
                          aria-expanded={isWorkOpen}
                          onClick={() =>
                            setExpandedWork((current) => {
                              const next = new Set(current);
                              if (next.has(message.id)) {
                                next.delete(message.id);
                              } else {
                                next.add(message.id);
                              }
                              return next;
                            })
                          }
                        >
                          <span>{workLabel}</span>
                          {isWorkOpen ? (
                            <ChevronDown size={13} />
                          ) : (
                            <ChevronRight size={13} />
                          )}
                        </button>

                        {isWorkOpen && (
                          <div className="agent-work-panel">
                            {message.thinking && (
                              <div
                                className={`agent-thinking ${
                                  isStreamingMessage && !message.content
                                    ? "agent-thinking-live"
                                    : ""
                                }`}
                              >
                                <button
                                  className="agent-thinking-toggle"
                                  onClick={() =>
                                    toggleThinking(
                                      message.id,
                                      isStreamingMessage
                                    )
                                  }
                                >
                                  {isThinkingOpen ? (
                                    <ChevronDown size={13} />
                                  ) : (
                                    <ChevronRight size={13} />
                                  )}
                                  <span>Reasoning</span>
                                </button>
                                {isThinkingOpen && (
                                  <pre className="agent-thinking-body">
                                    {message.thinking}
                                  </pre>
                                )}
                              </div>
                            )}

                            {message.toolCalls &&
                              message.toolCalls.length > 0 && (
                                <div className="agent-tools-sandbox">
                                  <button
                                    type="button"
                                    className="agent-tools-sandbox-header"
                                    onClick={() =>
                                      toggleToolSandbox(message.id)
                                    }
                                    aria-expanded={isToolSandboxOpen}
                                  >
                                    {isToolSandboxOpen ? (
                                      <ChevronDown size={12} />
                                    ) : (
                                      <ChevronRight size={12} />
                                    )}
                                    <Wrench size={12} />
                                    <span>
                                      Tool activity ({message.toolCalls.length}{" "}
                                      {message.toolCalls.length === 1
                                        ? "call"
                                        : "calls"}
                                      )
                                    </span>
                                    {message.toolCalls.some(
                                      (trace) => trace.status === "running"
                                    ) && (
                                      <span className="agent-tools-sandbox-live">
                                        <Loader2
                                          size={11}
                                          className="is-spinning"
                                        />
                                        <span>Running…</span>
                                      </span>
                      )}
                    </button>
                    {isToolSandboxOpen && (
                    <div className="agent-tools">
                    {collectSubagentGroups(message.toolCalls).map((group) => (
                      <div key={group.id} className="agent-subagent">
                        <button
                          className="agent-subagent-header"
                          onClick={() => toggleTool(group.id)}
                        >
                          {expandedTools.has(group.id) ? (
                            <ChevronDown size={12} />
                          ) : (
                            <ChevronRight size={12} />
                          )}
                          <Bot size={12} />
                          <span className="agent-subagent-name">
                            {group.agent} agent
                          </span>
                          {group.durationMs !== null && (
                            <span className="agent-tool-duration">
                              {formatDuration(group.durationMs)}
                            </span>
                          )}
                        </button>
                        {expandedTools.has(group.id) && (
                          <div className="agent-subagent-body">
                            {group.report ? (
                              <ReactMarkdown
                                remarkPlugins={[remarkGfm, remarkMath]}
                                rehypePlugins={[rehypeKatex]}
                              >
                                {group.report}
                              </ReactMarkdown>
                            ) : (
                              <p className="agent-subagent-pending">
                                {group.status === "running"
                                  ? "Working…"
                                  : "No report was returned."}
                              </p>
                            )}
                          </div>
                        )}
                      </div>
                    ))}
                    {groupToolTraces(
                      message.toolCalls.filter(
                        (trace) => trace.name !== "delegate"
                      )
                    ).map((group) => (
                      <div key={group.name} className="agent-tool-group">
                        <div className="agent-tool-group-header">
                          <Wrench size={12} />
                          <span>{toolLabel(group.name)}</span>
                          {group.traces.length > 1 && (
                            <span className="agent-tool-count">
                              ×{group.traces.length}
                            </span>
                          )}
                        </div>
                        {group.traces.map((trace) => {
                          const isOpen = expandedTools.has(trace.id);
                          const isError = trace.status === "error";
                          return (
                            <div
                              key={trace.id}
                              className={`agent-tool ${isError ? "agent-tool-error" : ""}`}
                            >
                              <button
                                className="agent-tool-header"
                                onClick={() => toggleTool(trace.id)}
                              >
                                {isOpen ? (
                                  <ChevronDown size={12} />
                                ) : (
                                  <ChevronRight size={12} />
                                )}
                                <span className="agent-tool-summary">
                                  {trace.summary}
                                </span>
                                {isGraphTool(trace.name) && (
                                  <span
                                    className="agent-tool-badge"
                                    title="Answered from the code knowledge graph"
                                  >
                                    graph
                                  </span>
                                )}
                                {trace.status === "running" && (
                                  <Loader2 size={12} className="is-spinning" />
                                )}
                                {trace.durationMs !== null &&
                                  trace.durationMs !== undefined && (
                                    <span className="agent-tool-duration">
                                      {formatDuration(trace.durationMs)}
                                    </span>
                                  )}
                              </button>
                              {isOpen && (
                                <div className="agent-tool-body">
                                  {trace.error ? (
                                    <pre className="agent-tool-error-text">
                                      {trace.error}
                                    </pre>
                                  ) : (
                                    <pre className="agent-tool-result">
                                      {trace.result ?? ""}
                                    </pre>
                                  )}
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    ))}
                    </div>
                    )}
                  </div>
                )}
                          </div>
                        )}
                      </div>
                    )}

                {fileEdits.length > 0 && (
                  <div className="agent-edited-files-wrap">
                    {!isRunning &&
                      !reviewedMessages.has(message.id) &&
                      fileEdits.some(
                        (edit) => !revertedFiles.has(`${message.id}:${edit.path}`)
                      ) && (
                        <div className="agent-review-bar">
                          <span className="agent-review-label">
                            Review changes ({fileEdits.length}{" "}
                            {fileEdits.length === 1 ? "file" : "files"})
                          </span>
                          <div className="agent-review-actions">
                            <button
                              type="button"
                              className="agent-review-revert"
                              onClick={() => void revertMessageFiles(message)}
                            >
                              <Undo2 size={11} />
                              <span>Revert all</span>
                            </button>
                            <button
                              type="button"
                              className="agent-review-keep"
                              onClick={() =>
                                setReviewedMessages((current) => {
                                  const next = new Set(current);
                                  next.add(message.id);
                                  return next;
                                })
                              }
                            >
                              <Check size={11} />
                              <span>Keep all</span>
                            </button>
                          </div>
                        </div>
                      )}
                    <div className="agent-edited-files">
                      {fileEdits.map((edit) => {
                        const fileKey = `${message.id}:${edit.path}`;
                        const isReverted = revertedFiles.has(fileKey);
                        const isDiffOpen = expandedFileDiff === fileKey;
                        return (
                          <div
                            key={edit.path}
                            role="button"
                            tabIndex={0}
                            className={`agent-edited-file is-clickable ${
                              edit.hasError ? "is-error" : ""
                            } ${isReverted ? "is-reverted" : ""} ${
                              isDiffOpen ? "is-selected" : ""
                            }`}
                            onClick={() =>
                              setExpandedFileDiff((current) =>
                                current === fileKey ? null : fileKey
                              )
                            }
                            onKeyDown={(event) => {
                              if (event.key === "Enter" || event.key === " ") {
                                event.preventDefault();
                                setExpandedFileDiff((current) =>
                                  current === fileKey ? null : fileKey
                                );
                              }
                            }}
                            title={`Click to view changes in ${edit.path}`}
                          >
                            {edit.isRunning ? (
                              <Loader2 size={12} className="is-spinning" />
                            ) : (
                              <FileCode2 size={12} />
                            )}
                            <span className="agent-edited-file-path">
                              {edit.path}
                            </span>
                            {isReverted ? (
                              <span className="agent-edited-reverted-tag">
                                reverted
                              </span>
                            ) : (
                              <>
                                <span className="agent-edited-file-stats">
                                  {edit.added > 0 && (
                                    <span className="agent-edited-add">
                                      +{edit.added}
                                    </span>
                                  )}
                                  {edit.removed > 0 && (
                                    <span className="agent-edited-del">
                                      −{edit.removed}
                                    </span>
                                  )}
                                </span>
                                {!isRunning && !edit.isRunning && (
                                  <button
                                    type="button"
                                    className="agent-edited-file-undo"
                                    onClick={(event) => {
                                      event.stopPropagation();
                                      void revertMessageFiles(
                                        message,
                                        edit.path
                                      );
                                    }}
                                    title={`Revert ${edit.path}`}
                                    aria-label={`Revert ${edit.path}`}
                                  >
                                    <Undo2 size={11} />
                                  </button>
                                )}
                              </>
                            )}
                          </div>
                        );
                      })}
                    </div>
                    {(() => {
                      const openEdit = fileEdits.find(
                        (edit) =>
                          expandedFileDiff === `${message.id}:${edit.path}`
                      );
                      if (!openEdit) return null;
                      return (
                        <div className="agent-edited-diff-box">
                          <div className="agent-edited-diff-header">
                            <span className="agent-edited-diff-path">
                              {openEdit.path}
                            </span>
                            <button
                              type="button"
                              className="agent-edited-diff-close"
                              onClick={() => setExpandedFileDiff(null)}
                              aria-label="Close diff"
                            >
                              <X size={12} />
                            </button>
                          </div>
                          <div className="agent-edited-diff-body">
                            {openEdit.hunks.length === 0 ? (
                              <div className="agent-edited-diff-empty">
                                No diff details recorded for this edit.
                              </div>
                            ) : (
                              openEdit.hunks.map((hunk, hunkIdx) => (
                                <div
                                  key={hunkIdx}
                                  className="agent-edited-diff-hunk"
                                >
                                  {hunk.removed.map((line, lineIdx) => (
                                    <div
                                      key={`r-${lineIdx}`}
                                      className="agent-edited-diff-line is-del"
                                    >
                                      <span className="agent-edited-diff-sign">
                                        −
                                      </span>
                                      <span>{line}</span>
                                    </div>
                                  ))}
                                  {hunk.added.map((line, lineIdx) => (
                                    <div
                                      key={`a-${lineIdx}`}
                                      className="agent-edited-diff-line is-add"
                                    >
                                      <span className="agent-edited-diff-sign">
                                        +
                                      </span>
                                      <span>{line}</span>
                                    </div>
                                  ))}
                                </div>
                              ))
                            )}
                          </div>
                        </div>
                      );
                    })()}
                  </div>
                )}

                {isStreamingMessage &&
                  !message.content &&
                  !message.thinking &&
                  (!message.toolCalls || message.toolCalls.length === 0) && (
                    <div className="agent-typing-dots" aria-label="Thinking">
                      <span />
                      <span />
                      <span />
                    </div>
                  )}

                {message.content && (
                  <div className="agent-message-content">
                    <ReactMarkdown
                      remarkPlugins={[remarkGfm, remarkMath]}
                      rehypePlugins={[rehypeKatex]}
                      components={MARKDOWN_COMPONENTS}
                    >
                      {message.content}
                    </ReactMarkdown>
                  </div>
                )}

                {!isStreamingMessage && stoppedMessageIds.has(message.id) && (
                  <p className="agent-stopped-notice">
                    {message.content ? "Stopped." : "Generation stopped."}
                  </p>
                )}

                {(message.content ||
                  message.id === failedMessageId ||
                  (isStreamingMessage && statusLabel) ||
                  canContinue) && (
                  <div className="agent-message-actions">
                    {message.content && (
                      <button
                        className="agent-message-action"
                        onClick={() => copyMessage(message.id, message.content)}
                        title="Copy message"
                        aria-label="Copy message"
                      >
                        {copiedMessageId === message.id ? (
                          <Check size={13} />
                        ) : (
                          <Copy size={13} />
                        )}
                      </button>
                    )}
                    {message.role === "user" && !isRunning && (
                      <button
                        className="agent-message-action"
                        onClick={() => void restoreToMessage(message.id)}
                        disabled={isRetrying}
                        title="Restore conversation to before this message"
                        aria-label="Restore conversation to before this message"
                      >
                        <Undo2 size={13} />
                      </button>
                    )}
                    {isStreamingMessage && statusLabel && (
                      <span className="agent-status-pill">
                        <Loader2 size={11} className="is-spinning" />
                        <span>{statusLabel}</span>
                      </span>
                    )}
                    {canContinue && (
                      <button
                        type="button"
                        className="agent-continue-button"
                        onClick={() => void runTurn("continue", messages)}
                      >
                        <Play size={11} />
                        <span>Continue</span>
                      </button>
                    )}
                    {message.id === failedMessageId && (
                      <button
                        className="agent-message-action agent-message-action-retry"
                        onClick={() => void retryTurn(message.id)}
                        disabled={isRunning || isRetrying}
                        title="Run this turn again"
                        aria-label="Run this turn again"
                      >
                        {isRetrying ? (
                          <Loader2 size={13} className="is-spinning" />
                        ) : (
                          <RotateCcw size={13} />
                        )}
                      </button>
                    )}
                    {messageModelLabel && (
                      <span
                        className="agent-message-model"
                        title={`Generated by ${messageModelLabel}`}
                      >
                        {messageModelLabel}
                      </span>
                    )}
                  </div>
                )}
                </div>
              );
            })
          )}
          <div ref={transcriptEndRef} />
        </div>

        <div className="agent-composer-wrap">
          {showScrollButton && messages.length > 0 && (
            <button
              type="button"
              className="agent-scroll-bottom"
              onClick={() => scrollToBottom("smooth")}
              title="Jump to bottom"
              aria-label="Jump to bottom"
            >
              <ArrowDown size={13} />
              <span>Jump to bottom</span>
            </button>
          )}
          {turnMeter && (
            <div className="agent-meter-bar">
              <span>
                Round {turnMeter.round}/{turnMeter.maxRounds}
              </span>
              <span>
                Ctx {Math.round(turnMeter.estimatedTokens / 100) / 10}k/
                {Math.round(turnMeter.contextLimit / 100) / 10}k (
                {turnMeter.contextPercent}%)
              </span>
              <span>Tools {turnMeter.toolCalls}</span>
              <span>{(turnMeter.elapsedMs / 1000).toFixed(1)}s</span>
            </div>
          )}
          {pendingApprovals.length > 0 && (
            <div className="agent-approvals">
              {pendingApprovals.map((item) => (
                <div
                  key={`${item.requestId}:${item.id}`}
                  className="agent-approval-card"
                >
                  {item.diff !== undefined ? (
                    <>
                      <div className="agent-approval-header">
                        <FileCode2 size={14} />
                        <span>
                          {operationLabel(
                            item.operation === "edit" ? "edit" : "write"
                          )}{" "}
                          {item.path}
                        </span>
                        {diffSummary(item.diff) && (
                          <span className="agent-approval-summary">
                            {diffSummary(item.diff)}
                          </span>
                        )}
                      </div>
                      <DiffView diff={item.diff} />
                    </>
                  ) : (
                    <>
                      <div className="agent-approval-header">
                        <Terminal size={14} />
                        <span>
                          Run command in {item.cwd || "workspace"}?
                        </span>
                      </div>
                      <pre className="agent-approval-command">
                        {item.command}
                      </pre>
                    </>
                  )}
                  <div className="agent-approval-actions">
                    <button
                      type="button"
                      className="agent-approval-reject"
                      onClick={() =>
                        void resolveApproval(item.requestId, item.id, false)
                      }
                    >
                      <X size={13} />
                      <span>Reject</span>
                    </button>
                    <button
                      type="button"
                      className="agent-approval-session"
                      onClick={() => {
                        const toolName =
                          item.diff !== undefined
                            ? item.operation === "edit"
                              ? "edit_file"
                              : "write_file"
                            : "run_command";
                        void resolveApproval(
                          item.requestId,
                          item.id,
                          true,
                          true,
                          toolName
                        );
                      }}
                      title="Approve this and skip prompts for this tool in this session"
                    >
                      <ShieldCheck size={13} />
                      <span>Allow for session</span>
                    </button>
                    <button
                      type="button"
                      className="agent-approval-approve"
                      onClick={() =>
                        void resolveApproval(item.requestId, item.id, true)
                      }
                    >
                      <Check size={13} />
                      <span>Approve</span>
                    </button>
                  </div>
                </div>
              ))}
            </div>
          )}

          <form className="agent-composer" onSubmit={sendMessage}>
            <textarea
              ref={composerRef}
              value={input}
              onChange={(event) => setInput(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.shiftKey) {
                  event.preventDefault();
                  if (!isRunning) {
                    void sendMessage(event);
                  }
                }
              }}
              placeholder={
                !workspace
                  ? "Choose a workspace folder to start."
                  : isRunning
                    ? "Draft your next message while the agent works…"
                    : "Ask about this codebase…"
              }
              rows={2}
            />
            <div className="agent-composer-actions">
              <span className="agent-composer-hint">
                {commandMode === "autopilot"
                  ? "Autopilot · commands and edits run automatically"
                  : commandMode === "rules"
                    ? "Rules mode · decided by your allow, ask, and deny rules"
                    : "Approve mode · commands and edits require approval"}{" "}
                ·{" "}
                {isRunning
                  ? "Esc to stop"
                  : "Enter to send, Shift+Enter for a new line"}
              </span>
              {isRunning ? (
                <button
                  type="button"
                  className="agent-send agent-stop"
                  onClick={() => void stopTurn()}
                >
                  <Square size={14} />
                  <span>Stop</span>
                </button>
              ) : (
                <button
                  type="submit"
                  className="agent-send"
                  disabled={!input.trim() || !workspace}
                >
                  <Send size={14} />
                  <span>Send</span>
                </button>
              )}
            </div>
          </form>
        </div>
      </div>

      <AgentSettingsDialog
        open={settingsOpen}
        workspace={workspace}
        mode={commandMode}
        permissions={permissions}
        permissionDraft={permissionDraft}
        projectMemory={projectMemory}
        memoryDraft={memoryDraft}
        onModeChange={setCommandMode}
        onPermissionDraftChange={setPermissionDraft}
        onMemoryDraftChange={setMemoryDraft}
        onSave={() => void saveSettings()}
        onClose={() => {
          // Discard the drafts so reopening the dialog shows what is saved.
          setPermissionDraft(permissions);
          setMemoryDraft(memoryEditorValue(projectMemory));
          setSettingsOpen(false);
        }}
      />
    </section>
  );
}
