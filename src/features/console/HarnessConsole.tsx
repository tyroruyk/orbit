import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  Folder,
  FolderPlus,
  Loader2,
} from "lucide-react";
import { bottomScrollTop, isNearBottom } from "../../lib/agentScroll";
import { isFolderOverviewRequest } from "../../lib/chatIntent";
import type { AgentModel } from "../../lib/externalProvider";
import { formatReadinessModelLabel } from "../../lib/modelLabel";
import {
  DEFAULT_LOCAL_MODEL_OPTIONS,
  loadLocalModelOptions,
  saveLocalModelOptions,
} from "../../lib/localModelOptions";
import {
  CHAT_SLASH_COMMANDS,
  SLASH_COMMANDS,
  parseSlashCommand,
} from "../../lib/slashCommands";
import type { ArtifactItem } from "../../lib/artifacts";
import {
  isSkillInvocation,
  parseSkillInvocations,
  SKILLS_CHANGED_EVENT,
} from "../../lib/skills";
import type { ThinkingPolicy } from "../../lib/thinking";
import {
  mergeTranscript,
  splitStreamingTail,
} from "../../lib/transcript";
import type {
  AgentChatResponse,
  AgentEvent,
  AgentSession,
  AppMode,
  ChatAttachment,
  ChatMessage,
  CommandMode,
  HarnessProfile,
  InspectorTab,
  MeterSnapshot,
  PendingApproval,
  SkillInfo,
  StoredAgentMessage,
  TopbarIndexStats,
  WorkspaceEntry,
  WorkspaceFileEntry,
} from "../../lib/types";
import ApprovalCard from "./ApprovalCard";
import Composer from "./Composer";
import ConsoleTopbar from "./ConsoleTopbar";
import MessageItem, { parseUserAttachments } from "./MessageItem";
import ResourceMeter from "./ResourceMeter";

type HarnessConsoleProps = {
  mode: AppMode;
  workspace: WorkspaceEntry | null;
  workspaces: WorkspaceEntry[];
  session: AgentSession | null;
  models: AgentModel[];
  selectedModelKey: string;
  supportsVision: boolean;
  harnessProfile: HarnessProfile;
  commandMode: CommandMode;
  thinkingPolicy: ThinkingPolicy;
  workspaceFiles: WorkspaceFileEntry[];
  graphStats: TopbarIndexStats | null;
  isBuildingGraph: boolean;
  inspectorOpen: boolean;
  onSelectModel: (key: string) => void;
  onSelectProfile: (profile: HarnessProfile) => void;
  onSelectThinkingPolicy: (policy: ThinkingPolicy) => void;
  onSelectWorkspace: (path: string) => void;
  onAddWorkspace: () => void;
  onRebuildGraph: () => void;
  onToggleInspector: (tab?: InspectorTab) => void;
  onOpenPalette: () => void;
  onEnsureSession: (firstPrompt: string) => Promise<AgentSession | null>;
  onTurnCompleted: (hadWorkspaceMutation: boolean) => void;
  onNewSession: () => void;
  onRunningSessionChange: (sessionId: string | null) => void;
  pendingApprovals: PendingApproval[];
  onAppendApproval: (approval: PendingApproval) => void;
  onClearApprovals: () => void;
  onResolveApproval: (
    approval: PendingApproval,
    approved: boolean,
    allowForSession?: boolean
  ) => void;
  composerInsertText: string | null;
  onConsumeComposerInsert: () => void;
  activeArtifactId?: string | null;
  onOpenArtifact?: (artifact: ArtifactItem) => void;
};

type FileRestoreEntry = {
  path: string;
  existed?: boolean;
  oldText?: string;
  oldString?: string;
  newString?: string;
};

let nextRequestId = 1;

const INFLIGHT_DRAFT_KEY = "orbit.inflightDrafts.v1";
const MESSAGE_QUEUES_KEY = "orbit.messageQueues.v1";

function readStoredMessageQueues(): Record<string, string[]> {
  try {
    const raw = window.localStorage.getItem(MESSAGE_QUEUES_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object") return {};
    const out: Record<string, string[]> = {};
    for (const [sid, list] of Object.entries(parsed)) {
      if (Array.isArray(list)) {
        const clean = list
          .filter((item): item is string => typeof item === "string")
          .map((item) => item.trim())
          .filter(Boolean);
        if (clean.length > 0) out[sid] = clean;
      }
    }
    return out;
  } catch {
    return {};
  }
}

function writeStoredMessageQueues(queues: Record<string, string[]>): void {
  try {
    const clean: Record<string, string[]> = {};
    for (const [sid, list] of Object.entries(queues)) {
      if (Array.isArray(list) && list.length > 0) {
        clean[sid] = list;
      }
    }
    if (Object.keys(clean).length === 0) {
      window.localStorage.removeItem(MESSAGE_QUEUES_KEY);
    } else {
      window.localStorage.setItem(MESSAGE_QUEUES_KEY, JSON.stringify(clean));
    }
  } catch {}
}

type InflightDraft = {
  sessionId: string;
  content: string;
  thinking: string;
  toolCalls: NonNullable<ChatMessage["toolCalls"]>;
  sources?: ChatMessage["sources"];
  model?: string;
  startedAt: number;
};

function readInflightDrafts(): Record<string, InflightDraft> {
  try {
    const raw = window.localStorage.getItem(INFLIGHT_DRAFT_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    return {};
  }
}

function writeInflightDraft(draft: InflightDraft): void {
  try {
    const map = readInflightDrafts();
    map[draft.sessionId] = draft;
    window.localStorage.setItem(INFLIGHT_DRAFT_KEY, JSON.stringify(map));
  } catch {}
}

function clearInflightDraft(sessionId: string): void {
  try {
    const map = readInflightDrafts();
    if (sessionId in map) {
      delete map[sessionId];
      window.localStorage.setItem(INFLIGHT_DRAFT_KEY, JSON.stringify(map));
    }
  } catch {}
}

function parseSqliteTimestamp(value?: string | null): number | null {
  if (!value) return null;
  const trimmed = value.trim();
  if (!trimmed) return null;
  const iso = trimmed.includes("T") ? trimmed : `${trimmed.replace(" ", "T")}Z`;
  const parsed = Date.parse(iso);
  return Number.isFinite(parsed) ? parsed : null;
}

function storedToChat(msg: StoredAgentMessage): ChatMessage {
  const isError = msg.role === "error";
  return {
    id: `db_${msg.id}`,
    dbId: msg.id,
    role:
      msg.role === "user"
        ? "user"
        : msg.role === "system"
        ? "system"
        : "assistant",
    content: msg.content,
    isError: isError || undefined,
    toolCalls: msg.toolCalls ?? undefined,
    images: msg.images && msg.images.length > 0 ? msg.images : undefined,
    model: msg.model ?? undefined,
    durationMs:
      !isError && msg.durationMs != null && msg.durationMs >= 0
        ? msg.durationMs
        : undefined,
  };
}

function storedListToChat(
  rows: StoredAgentMessage[],
  cachedDurations?: Map<number, number>
): ChatMessage[] {
  let lastUserEpoch: number | null = null;
  return rows.map((row) => {
    const chat = storedToChat(row);
    const rowEpoch = parseSqliteTimestamp(row.createdAt);
    if (chat.role === "user") {
      lastUserEpoch = rowEpoch;
      return chat;
    }
    if (chat.role === "assistant" && !chat.isError && chat.durationMs == null) {
      const cached = cachedDurations?.get(row.id);
      if (cached != null) {
        chat.durationMs = cached;
      } else {
        const toolSum = (row.toolCalls ?? []).reduce(
          (acc, t) => acc + (t.durationMs ?? 0),
          0
        );
        if (lastUserEpoch != null && rowEpoch != null && rowEpoch >= lastUserEpoch) {
          chat.durationMs = Math.max(rowEpoch - lastUserEpoch, toolSum);
        } else if (toolSum > 0) {
          chat.durationMs = toolSum;
        }
      }
    }
    return chat;
  });
}

/** Extract reversible file edits in reverse chronological order from a slice of turns. */
function collectFileUndoEntries(slice: ChatMessage[]): FileRestoreEntry[] {
  const entries: FileRestoreEntry[] = [];
  for (const msg of slice) {
    if (!msg.toolCalls) continue;
    for (const call of msg.toolCalls) {
      if (call.status !== "completed") continue;
      if (call.name !== "write_file" && call.name !== "edit_file") continue;
      const args = call.arguments ?? {};
      const undo = args._undo as
        | { path?: string; existed?: boolean; oldText?: string }
        | undefined;
      if (undo && typeof undo.path === "string") {
        entries.push({
          path: undo.path,
          existed: undo.existed,
          oldText: undo.oldText,
        });
      } else if (typeof args.path === "string") {
        entries.push({
          path: args.path,
          oldString:
            typeof args.old_string === "string" ? args.old_string : undefined,
          newString:
            typeof args.new_string === "string" ? args.new_string : undefined,
        });
      }
    }
  }
  entries.reverse();
  return entries;
}

export default function HarnessConsole({
  mode,
  workspace,
  workspaces,
  session,
  models,
  selectedModelKey,
  supportsVision,
  harnessProfile,
  commandMode,
  thinkingPolicy,
  workspaceFiles,
  graphStats,
  isBuildingGraph,
  inspectorOpen,
  onSelectModel,
  onSelectProfile,
  onSelectThinkingPolicy,
  onSelectWorkspace,
  onAddWorkspace,
  onRebuildGraph,
  onToggleInspector,
  onOpenPalette,
  onEnsureSession,
  onTurnCompleted,
  onNewSession,
  onRunningSessionChange,
  pendingApprovals,
  onAppendApproval,
  onClearApprovals,
  onResolveApproval,
  composerInsertText,
  onConsumeComposerInsert,
  activeArtifactId = null,
  onOpenArtifact,
}: HarnessConsoleProps) {
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [input, setInput] = useState("");
  const [attachments, setAttachments] = useState<ChatAttachment[]>([]);
  const [attachmentNotice, setAttachmentNotice] = useState<string | null>(null);
  const [strictFolder, setStrictFolder] = useState(false);
  const [chatWebSearch, setChatWebSearch] = useState(false);
  const [codeWebSearch, setCodeWebSearch] = useState(true);
  const webSearch = mode === "code" ? codeWebSearch : chatWebSearch;
  const [runningRequests, setRunningRequests] = useState<Record<string, number>>({});
  const runningRequestsRef = useRef<Record<string, number>>({});
  const [streamingTails, setStreamingTails] = useState<Record<string, ChatMessage>>({});
  const [messageQueues, setMessageQueues] = useState<Record<string, string[]>>(() =>
    readStoredMessageQueues()
  );
  const messageQueuesRef = useRef<Record<string, string[]>>(messageQueues);
  const drainingSessionsRef = useRef<Set<string>>(new Set());
  const stoppedSessionsRef = useRef<Set<string>>(new Set());

  const commitMessageQueues = useCallback(
    (next: Record<string, string[]>) => {
      messageQueuesRef.current = next;
      setMessageQueues(next);
      writeStoredMessageQueues(next);
    },
    []
  );
  const isCurrentSessionStreaming = Boolean(
    session?.id && runningRequests[session.id] !== undefined
  );
  const isStreaming = isCurrentSessionStreaming;
  const [isStopping, setIsStopping] = useState(false);
  const [meter, setMeter] = useState<MeterSnapshot | null>(null);

  const activeSessionId = session?.id ?? null;

  useEffect(() => {
    if (!activeSessionId) {
      setMeter(null);
      return;
    }
    try {
      const raw = localStorage.getItem(`orbit.meter.${activeSessionId}`);
      setMeter(raw ? (JSON.parse(raw) as MeterSnapshot) : null);
    } catch {
      setMeter(null);
    }
  }, [activeSessionId]);

  useEffect(() => {
    if (!activeSessionId || !meter) return;
    try {
      localStorage.setItem(
        `orbit.meter.${activeSessionId}`,
        JSON.stringify(meter)
      );
    } catch {
      // Ignore quota / storage errors
    }
  }, [activeSessionId, meter]);
  const [localOptionsByModel, setLocalOptionsByModel] = useState(
    loadLocalModelOptions
  );
  const [todoNonce, setTodoNonce] = useState(0);
  const [skills, setSkills] = useState<SkillInfo[]>([]);
  const [selectedSkillNames, setSelectedSkillNames] = useState<string[]>([]);
  const [indexingMetadataWorkspace, setIndexingMetadataWorkspace] = useState<
    string | null
  >(null);

  const selectedLocalModelOptions =
    localOptionsByModel[selectedModelKey] ?? DEFAULT_LOCAL_MODEL_OPTIONS;

  useEffect(() => {
    saveLocalModelOptions(localOptionsByModel);
  }, [localOptionsByModel]);

  useEffect(() => {
    const unlistenPromise = listen<{
      workspace: string;
      phase: string;
      done: boolean;
    }>("index:progress", (event) => {
      const p = event.payload;
      if (p.phase === "metadata" && !p.done) {
        setIndexingMetadataWorkspace(p.workspace);
      } else {
        setIndexingMetadataWorkspace((current) =>
          current === p.workspace ? null : current
        );
      }
    });
    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, []);

  const isIndexingMetadata = Boolean(
    workspace?.path && indexingMetadataWorkspace === workspace.path
  );

  // Skills are filesystem state, so the list is re-read whenever the folder
  // changes. `list_agent_skills` tolerates a null workspace, which is what
  // makes the global skills show up before a folder is chosen.
  const workspacePath = workspace?.path ?? null;
  useEffect(() => {
    let cancelled = false;
    const loadSkills = () => {
      void invoke<SkillInfo[]>("list_agent_skills", { workspace: workspacePath })
        .then((list) => {
          if (!cancelled) setSkills(list);
        })
        .catch(() => {
          if (!cancelled) setSkills([]);
        });
    };
    loadSkills();
    window.addEventListener(SKILLS_CHANGED_EVENT, loadSkills);
    return () => {
      cancelled = true;
      window.removeEventListener(SKILLS_CHANGED_EVENT, loadSkills);
    };
  }, [workspacePath]);

  const [undoTarget, setUndoTarget] = useState<ChatMessage | null>(null);
  const [isUndoing, setIsUndoing] = useState(false);
  /**
   * Whether a transcript is being fetched.
   *
   * The transcript is read from the database, so it is not there the instant
   * a chat is clicked. Without this flag the console would keep showing the
   * previous chat's messages for the length of the read and then swap them
   * out — the old conversation flashing under the new one. The flag says
   * "nothing is loaded yet", so the console can show a clean state instead.
   */
  const [isLoadingTranscript, setIsLoadingTranscript] = useState(false);
  /**
   * Whether the browser's own scroll anchoring is held off.
   *
   * Anchoring and the console's scroll-to-end do the same job at once while a
   * transcript loads, and they disagree about the target: the browser keeps
   * the visible content still, the console puts the transcript at its end.
   * Each one undoes the other, and the view jumps on the way in.
   *
   * The hold is separate from the loading flag because it has to outlive it.
   * The loading flag is cleared in the same render that puts the messages in
   * the DOM, but the scroll-to-end only happens after that render — so the
   * anchoring has to still be off when it runs.
   */
  const [isScrollSettling, setIsScrollSettling] = useState(false);

  const activeRequestIdRef = useRef<number | null>(null);
  const justCreatedSessionIdRef = useRef<string | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const isNearBottomRef = useRef(true);
  /**
   * Set when a stored transcript has just been loaded.
   *
   * The transcript opens at its end, but the scroll can only be pinned to the
   * bottom once the DOM has grown to the full height of the loaded messages.
   * Scrolling in the same tick as the load lands on the pre-load height and
   * stops short of the last message.
   */
  const pendingScrollToEndRef = useRef(false);
  /**
   * Counts how many transcripts have been loaded.
   *
   * The scroll-to-end effect is keyed on this rather than on the message
   * count: two transcripts can hold the same number of messages, and the
   * second one still has to open at its end.
   */
  const [loadedTranscriptCount, setLoadedTranscriptCount] = useState(0);
  /**
   * The messages of the turn that is currently generating, tagged with the
   * session they belong to.
   *
   * The assistant reply is only persisted when the turn ends, so a transcript
   * reload that lands mid-generation cannot know about it. Keeping the live
   * messages here lets the reload merge them back in instead of replacing
   * the console with a transcript that has no reply yet.
   */
  const inFlightMessagesRef = useRef<
    { sessionId: string; message: ChatMessage }[]
  >([]);
  /**
   * The session the running turn belongs to.
   *
   * The turn keeps streaming after the user switches chats, so the live
   * reply has to be filed under the session that started it.
   */
  const streamingSessionIdRef = useRef<string | null>(null);
  const streamingModelRef = useRef<string | null>(null);
  /**
   * The session currently on screen.
   *
   * A turn keeps running when the user switches chats, so its result has to
   * be checked against this before it is written into the console.
   */
  const activeSessionIdRef = useRef<string | null>(null);
  const sessionDurationsRef = useRef<Map<number, number>>(new Map());
  const sessionErrorsRef = useRef<Map<string, ChatMessage>>(new Map());

  // Checkpoint in-flight streaming output for all active sessions to localStorage
  // every 10s and on window close/unload so closing the app mid-generation never loses work.
  const streamingTailsRef = useRef<Record<string, ChatMessage>>({});
  streamingTailsRef.current = streamingTails;
  const hasAnyRunningSession = Object.keys(runningRequests).length > 0;

  useEffect(() => {
    if (!hasAnyRunningSession) return;
    const persistDrafts = () => {
      for (const [sid, tail] of Object.entries(streamingTailsRef.current)) {
        const content = tail.content ?? "";
        const thinking = tail.thinking ?? "";
        const tools = tail.toolCalls ?? [];
        if (!content && !thinking && tools.length === 0) continue;
        writeInflightDraft({
          sessionId: sid,
          content,
          thinking,
          toolCalls: [...tools],
          sources: tail.sources ? [...tail.sources] : undefined,
          model: tail.model ?? selectedModelKey,
          startedAt: tail.startedAt ?? Date.now(),
        });
      }
    };
    const timer = window.setInterval(persistDrafts, 10000);
    window.addEventListener("beforeunload", persistDrafts);
    window.addEventListener("pagehide", persistDrafts);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("beforeunload", persistDrafts);
      window.removeEventListener("pagehide", persistDrafts);
    };
  }, [hasAnyRunningSession, selectedModelKey]);

  /**
   * The live reply, but only when it belongs to the chat on screen.
   *
   * A turn keeps generating after the user switches chats, so the live reply
   * belongs to the chat that started it. Rendering it in whatever chat
   * happens to be open put one conversation's reply inside another's
   * transcript. The reply itself is still kept, so switching back shows it
   * again where it left off.
   */
  const visibleStreamingMsg = useMemo(() => {
    if (!session?.id) return null;
    return streamingTails[session.id] ?? null;
  }, [streamingTails, session?.id]);

  // Append external file-mention inserts from the Inspector Files tab.
  useEffect(() => {
    if (!composerInsertText) return;
    setInput((prev) =>
      prev.length === 0 || prev.endsWith(" ")
        ? `${prev}${composerInsertText} `
        : `${prev} ${composerInsertText} `
    );
    onConsumeComposerInsert();
  }, [composerInsertText, onConsumeComposerInsert]);

  // Load persisted messages when switching sessions (skip if we just created it mid-turn).
  useEffect(() => {
    activeSessionIdRef.current = session?.id ?? null;
    if (!session) {
      setMessages([]);
      setMeter(null);
      setUndoTarget(null);
      setIsLoadingTranscript(false);
      // No transcript is being read, so there is nothing to settle. Anchoring
      // is released here, or it would stay off for the rest of the session.
      setIsScrollSettling(false);
      return;
    }
    if (justCreatedSessionIdRef.current === session.id) {
      justCreatedSessionIdRef.current = null;
      setIsLoadingTranscript(false);
      setIsScrollSettling(false);
      return;
    }
    let cancelled = false;
    // The console is emptied before the read starts, not after it finishes.
    // The transcript is read from the database, so for as long as the read
    // takes the previous chat's messages would still be on screen — the old
    // conversation flashing under the new one as the two swapped. Clearing
    // here means the console shows a clean loading state and only ever
    // shows one conversation at a time.
    setMessages([]);
    setUndoTarget(null);
    setMeter(null);
    // The scroll position belongs to the chat that was on screen, so it does
    // not carry over — but it is not moved here either. The container has no
    // scrollable content at this point, so there is nowhere to scroll to, and
    // writing a scroll offset now only fights the scroll-to-end that follows
    // the load. The transcript is put at its end in one go, once it has
    // landed, rather than in steps that show as a jump.
    isNearBottomRef.current = true;
    setIsLoadingTranscript(true);
    setIsScrollSettling(true);
    invoke<StoredAgentMessage[]>("get_agent_session", {
      sessionId: session.id,
    })
      .then((rows) => {
        if (cancelled) return;
        // The reload has to merge with whatever is still in flight for this
        // session, not replace it. An assistant reply is only written to the
        // database once the turn ends, so a reload that lands mid-generation
        // reads back a transcript without it — replacing the local state
        // with that copy is what left the console empty when switching to
        // another chat and back mid-generation.
        const inFlight = inFlightMessagesRef.current
          .filter((entry) => entry.sessionId === session.id)
          .map((entry) => entry.message);
        // The streaming reply renders on its own, below the transcript, so it
        // is kept out of the message list and restored as the tail instead.
        const { settled, tail } = splitStreamingTail(inFlight);
        const isSessionActivelyRunning =
          runningRequestsRef.current[session.id] !== undefined ||
          Boolean(streamingTailsRef.current[session.id]);
        const cachedError = sessionErrorsRef.current.get(session.id);
        let merged = mergeTranscript(
          storedListToChat(rows, sessionDurationsRef.current),
          settled
        );

        // Recover any interrupted draft saved before an unexpected app close.
        // Never treat a live background-streaming session as an interrupted draft!
        const savedDraft =
          !tail && !isSessionActivelyRunning
            ? readInflightDrafts()[session.id]
            : undefined;
        if (savedDraft) {
          clearInflightDraft(session.id);
          const recoveredContent = savedDraft.content
            ? `${savedDraft.content}\n\n*(Interrupted — app closed)*`
            : "*(Interrupted — app closed)*";
          const recoveredMsg: ChatMessage = {
            id: `recovered_${Date.now()}`,
            role: "assistant",
            content: recoveredContent,
            thinking: savedDraft.thinking || undefined,
            toolCalls:
              savedDraft.toolCalls.length > 0
                ? savedDraft.toolCalls
                : undefined,
            sources: savedDraft.sources,
            model: savedDraft.model,
            durationMs: Math.max(0, Date.now() - savedDraft.startedAt),
          };
          merged = [...merged, recoveredMsg];
          void invoke("append_agent_message", {
            sessionId: session.id,
            role: "assistant",
            content: recoveredContent,
            toolCalls:
              savedDraft.toolCalls.length > 0 ? savedDraft.toolCalls : null,
          }).catch(() => {});
        }

        const lastMerged = merged[merged.length - 1];
        const alreadyPersistedError =
          cachedError &&
          lastMerged?.isError &&
          lastMerged.content === cachedError.content;
        if (alreadyPersistedError) {
          sessionErrorsRef.current.delete(session.id);
        }
        setMessages(
          cachedError && !alreadyPersistedError
            ? [...merged, cachedError]
            : merged
        );
        setIsLoadingTranscript(false);
        // A loaded transcript opens at its end, not its start: the reply the
        // user came back for is the last one, and scrolling to the bottom
        // before the DOM has grown to fit it lands short of the true end.
        pendingScrollToEndRef.current = true;
        setLoadedTranscriptCount((count) => count + 1);
      })
      .catch((error) => {
        if (!cancelled) {
          setMessages([
            {
              id: `err_${Date.now()}`,
              role: "assistant",
              content: `Could not load session: ${String(error)}`,
              isError: true,
            },
          ]);
          setIsLoadingTranscript(false);
          // The transcript never arrived, so there is no scroll to settle.
          // Releasing the hold here keeps anchoring from staying off for the
          // rest of the session.
          setIsScrollSettling(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [session?.id]);

  // Smooth auto-scroll ONLY when visible height changes (not on hidden collapsed thinking tokens!).
  const visibleContentLen = visibleStreamingMsg?.content.length ?? 0;
  const visibleToolCount = visibleStreamingMsg?.toolCalls?.length ?? 0;
  const hasAnyThinking = Boolean(visibleStreamingMsg?.thinking);

  const hasStreamingMsg = Boolean(visibleStreamingMsg);

  const scrollRafRef = useRef<number | null>(null);
  const pendingAutoScrollRef = useRef(false);
  const pendingScrollCheckRef = useRef(false);
  const forceScrollToBottomRef = useRef(false);

  const scheduleScrollWork = useCallback(() => {
    if (scrollRafRef.current !== null) return;
    scrollRafRef.current = requestAnimationFrame(() => {
      scrollRafRef.current = null;
      const el = scrollRef.current;
      const checkScroll = pendingScrollCheckRef.current;
      const autoScroll = pendingAutoScrollRef.current;
      const forceBottom = forceScrollToBottomRef.current;
      pendingScrollCheckRef.current = false;
      pendingAutoScrollRef.current = false;
      forceScrollToBottomRef.current = false;
      if (!el) return;
      if (forceBottom) {
        el.scrollTop = bottomScrollTop(el.scrollHeight, el.clientHeight);
        isNearBottomRef.current = true;
        return;
      }
      if (checkScroll) {
        isNearBottomRef.current = isNearBottom(
          el.scrollHeight,
          el.scrollTop,
          el.clientHeight
        );
      }
      if (autoScroll && isNearBottomRef.current) {
        el.scrollTop = bottomScrollTop(el.scrollHeight, el.clientHeight);
      }
    });
  }, []);

  useEffect(() => {
    return () => {
      if (scrollRafRef.current !== null) {
        cancelAnimationFrame(scrollRafRef.current);
        scrollRafRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    pendingAutoScrollRef.current = true;
    scheduleScrollWork();
  }, [
    messages.length,
    hasStreamingMsg,
    isStreaming,
    visibleContentLen,
    visibleToolCount,
    hasAnyThinking,
    pendingApprovals.length,
    scheduleScrollWork,
  ]);

  // Pin a freshly loaded transcript to its end.
  //
  // The effect above only fires when the visible height changes, and loading a
  // transcript changes the height all at once — so by the time it runs, the
  // list is already at its final height and the scroll is correct. This effect
  // covers the case where the messages arrive before the DOM has laid them
  // out: the scroll then lands short, and the browser has not yet grown the
  // container. A second pass on the next frame catches it.
  //
  // It is keyed on the load counter, not the message count: two transcripts
  // can hold the same number of messages, and the second one still has to open
  // at its end.
  //
  // The scroll is made in one go, at the end of the load, and the browser's
  // own scroll anchoring is held off until it has settled. The two were
  // running at once: the browser adjusts the offset to compensate for the
  // transcript changing height, while the console moves the offset to the end
  // of the transcript. Each one undid the other, and the view jumped on the
  // way in — the glitch at the end of a chat opening.
  useLayoutEffect(() => {
    if (!pendingScrollToEndRef.current) return;

    const el = scrollRef.current;
    if (!el) return;

    // Scroll before the browser paints, so the transcript never shows at its
    // top first. Reading scrollHeight forces layout, so this is accurate for
    // everything already in the DOM; the frame pass below catches late growth.
    el.scrollTop = bottomScrollTop(el.scrollHeight, el.clientHeight);
    isNearBottomRef.current = true;

    // The scroll is made once, on the next frame, and it stays there.
    //
    // It used to be made twice: once immediately and once on the next frame.
    // The immediate pass landed short, because the messages had not been laid
    // out yet, and the frame pass corrected it — so the view moved twice, and
    // the second move read as a jump. Waiting for the frame means the scroll
    // is made once, against the final height, and it stays there.
    //
    // The transcript is pinned to the bottom of the body, so a conversation
    // that fits on the screen needs no scroll at all. This is for the ones
    // that do not: it puts the last reply in view and leaves it there.
    const frame = requestAnimationFrame(() => {
      const current = scrollRef.current;
      if (!current) return;
      current.scrollTop = bottomScrollTop(current.scrollHeight, current.clientHeight);
      isNearBottomRef.current = true;
      // The transcript is at its end and the browser is no longer adjusting
      // the offset underneath it, so anchoring can take over again. The hold
      // has to outlive the load itself: it is cleared in the render that puts
      // the messages in the DOM, but this scroll happens after that render.
      setIsScrollSettling(false);
    });

    pendingScrollToEndRef.current = false;
    return () => cancelAnimationFrame(frame);
  }, [loadedTranscriptCount]);

  function handleScroll() {
    pendingScrollCheckRef.current = true;
    scheduleScrollWork();
  }

  const handleStop = useCallback(async () => {
    const sid = session?.id ?? null;
    const reqId =
      (sid ? runningRequestsRef.current[sid] : undefined) ??
      activeRequestIdRef.current;
    if (reqId === null || reqId === undefined) return;
    if (sid) {
      stoppedSessionsRef.current.add(sid);
    }
    setIsStopping(true);
    try {
      await invoke("cancel_agent_chat", { requestId: reqId });
    } catch {
      // Ignore if turn already finished.
    }
  }, [session?.id]);

  // Escape stops an active generation or closes the undo confirmation dialog.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (undoTarget && !isUndoing) {
        setUndoTarget(null);
      } else if (isStreaming) {
        void handleStop();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [isStreaming, undoTarget, isUndoing, handleStop]);

  // Reset view when switching between Chat and Code when no session is selected.
  useEffect(() => {
    if (!session) {
      setMessages([]);
      setMeter(null);
      setUndoTarget(null);
    }
  }, [mode, workspace?.path, session]);

  // Compute how many file edits will be reverted for the active Undo alert modal.
  const pendingUndoEdits = useMemo(() => {
    if (!undoTarget) return [];
    const idx = messages.findIndex((m) => m.id === undoTarget.id);
    if (idx < 0) return [];
    return collectFileUndoEntries(messages.slice(idx));
  }, [undoTarget, messages]);

  const handleConfirmUndo = useCallback(async () => {
    if (!undoTarget || isUndoing) return;
    if (mode === "code" && !workspace) return;
    const idx = messages.findIndex((m) => m.id === undoTarget.id);
    if (idx < 0) {
      setUndoTarget(null);
      return;
    }

    setIsUndoing(true);
    const slice = messages.slice(idx);
    const edits = mode === "code" ? collectFileUndoEntries(slice) : [];

    try {
      if (edits.length > 0 && workspace) {
        await invoke("restore_agent_files", {
          workspace: workspace.path,
          edits,
        });
      }

      if (session) {
        let fromId = undoTarget.dbId;
        if (fromId === undefined) {
          // Fallback: resolve stored row id if this message was created earlier in the session.
          const stored = await invoke<StoredAgentMessage[]>(
            "get_agent_session",
            { sessionId: session.id }
          ).catch(() => [] as StoredAgentMessage[]);
          if (stored[idx]) {
            fromId = stored[idx].id;
          }
        }
        if (fromId !== undefined) {
          await invoke("delete_agent_messages_from", {
            sessionId: session.id,
            fromId,
          });
        }
      }

      setMessages((prev) => prev.slice(0, idx));
      const cleanPrompt = parseUserAttachments(undoTarget.content).prompt;
      const restoredInput =
        cleanPrompt === "Please review the attached file(s)." ||
        cleanPrompt === "Please review the attached image(s)."
          ? ""
          : cleanPrompt;

      // Restore skill badges if the undone message invoked enabled skills.
      const parsedSkills = parseSkillInvocations(restoredInput, skills);
      if (parsedSkills.skillNames.length > 0) {
        setSelectedSkillNames(parsedSkills.skillNames);
        setInput(parsedSkills.task);
      } else {
        setSelectedSkillNames([]);
        setInput(restoredInput);
      }

      // Restore attached files and images as composer attachment badges.
      const restoredAttachments: ChatAttachment[] = [];
      const fileRegex =
        /\n*<attached_file name="([^"]+)"( \(truncated\))?>([\s\S]*?)<\/attached_file>/g;
      let fileMatch: RegExpExecArray | null;
      let attIdx = 0;
      while ((fileMatch = fileRegex.exec(undoTarget.content)) !== null) {
        const name = fileMatch[1];
        const truncated = Boolean(fileMatch[2]);
        const textContent = fileMatch[3].replace(/^\n|\n$/g, "");
        restoredAttachments.push({
          id: `undo_file_${Date.now()}_${attIdx++}`,
          kind: "file",
          name,
          mimeType: "text/plain",
          textContent,
          sizeBytes: textContent.length,
          truncated,
        });
      }
      if (undoTarget.images && undoTarget.images.length > 0) {
        const imageNames: string[] = [];
        const imageRegex = /\n*<attached_image name="([^"]+)"\s*\/>/g;
        let imgMatch: RegExpExecArray | null;
        while ((imgMatch = imageRegex.exec(undoTarget.content)) !== null) {
          imageNames.push(imgMatch[1]);
        }
        undoTarget.images.forEach((dataUrl, i) => {
          const mimeMatch = dataUrl.match(/^data:([^;]+);/);
          restoredAttachments.push({
            id: `undo_img_${Date.now()}_${attIdx++}`,
            kind: "image",
            name: imageNames[i] ?? `image-${i + 1}.png`,
            mimeType: mimeMatch?.[1] ?? "image/png",
            dataUrl,
          });
        });
      }

      setAttachments(restoredAttachments);
      setAttachmentNotice(null);
      setUndoTarget(null);
      onTurnCompleted(edits.length > 0);
    } catch (error) {
      setUndoTarget(null);
      setMessages((prev) => [
        ...prev,
        {
          id: `err_${Date.now()}`,
          role: "assistant",
          content: `Undo failed: ${
            error instanceof Error ? error.message : String(error)
          }`,
          isError: true,
        },
      ]);
    } finally {
      setIsUndoing(false);
    }
  }, [mode, undoTarget, workspace, isUndoing, messages, session, skills, onTurnCompleted]);

  const handleAddAttachments = useCallback((files: FileList | File[]) => {
    const MAX_BYTES = 8 * 1024 * 1024;
    const list = Array.from(files)
      .filter((f) => f.type.startsWith("image/") && f.size <= MAX_BYTES)
      .slice(0, 6);

    for (const file of list) {
      const reader = new FileReader();
      reader.onload = () => {
        if (typeof reader.result !== "string") return;
        const dataUrl = reader.result;
        setAttachments((prev) => {
          if (prev.length >= 6) return prev;
          return [
            ...prev,
            {
              id: `att_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`,
              kind: "image",
              name: file.name || "image.png",
              dataUrl,
              mimeType: file.type,
            },
          ];
        });
      };
      reader.readAsDataURL(file);
    }
  }, []);

  const handleRemoveAttachment = useCallback((id: string) => {
    setAttachments((prev) => prev.filter((a) => a.id !== id));
  }, []);

  const appendSystemNote = useCallback((markdown: string) => {
    setMessages((prev) => [
      ...prev,
      {
        id: `sys_${Date.now()}_${Math.random()}`,
        role: "system",
        content: markdown,
      },
    ]);
  }, []);

  const attachFilePaths = useCallback(async (paths: string[]) => {
    if (paths.length === 0) return;
    const errors: string[] = [];
    for (const filePath of paths.slice(0, 6)) {
      try {
        const payload = await invoke<{
          kind: "image" | "file";
          name: string;
          mimeType: string;
          sizeBytes: number;
          dataUrl?: string | null;
          textContent?: string | null;
          truncated: boolean;
        }>("read_attached_file", { path: filePath });

        setAttachments((prev) => {
          if (prev.length >= 6) return prev;
          return [
            ...prev,
            {
              id: `att_${Date.now()}_${Math.random().toString(36).slice(2, 7)}`,
              kind: payload.kind,
              name: payload.name,
              mimeType: payload.mimeType,
              sizeBytes: payload.sizeBytes,
              dataUrl: payload.dataUrl ?? undefined,
              textContent: payload.textContent ?? undefined,
              truncated: payload.truncated,
            },
          ];
        });
      } catch (err) {
        errors.push(
          typeof err === "string"
            ? err
            : err instanceof Error
              ? err.message
              : `Could not attach ${filePath}`
        );
      }
    }
    if (errors.length > 0) {
      setAttachmentNotice(errors.join(" "));
    } else {
      setAttachmentNotice(null);
    }
  }, []);

  useEffect(() => {
    const onDroppedFiles = (event: Event) => {
      const detail = (event as CustomEvent<string[]>).detail;
      if (!Array.isArray(detail) || detail.length === 0) return;
      void attachFilePaths(detail);
    };
    window.addEventListener("orbit:attach-dropped-files", onDroppedFiles);
    return () => {
      window.removeEventListener("orbit:attach-dropped-files", onDroppedFiles);
    };
  }, [attachFilePaths]);

  const handlePickFiles = useCallback(async () => {
    try {
      const picked = await open({
        directory: false,
        multiple: true,
        title: "Attach files to session",
      });
      if (!picked) return;
      const paths = Array.isArray(picked) ? picked : [picked];
      await attachFilePaths(paths);
    } catch {
      // User cancelled or dialog unavailable.
    }
  }, [attachFilePaths]);

  const sendPrompt = useCallback(
    async (
      rawText: string,
      options?: { targetSession?: AgentSession; fromQueue?: boolean }
    ) => {
      const trimmed = rawText.trim();
      const isQueuedTurn = Boolean(options?.fromQueue);
      if (!trimmed && (isQueuedTurn || attachments.length === 0)) return;
      if (mode === "code" && !workspace) return;

      const effectiveSession = options?.targetSession ?? session;

      // If THIS session is already generating (or already draining its next
      // queued item), enqueue the message instead of sending concurrently —
      // while other sessions remain free to start immediately.
      if (
        !isQueuedTurn &&
        effectiveSession?.id &&
        (runningRequestsRef.current[effectiveSession.id] !== undefined ||
          drainingSessionsRef.current.has(effectiveSession.id))
      ) {
        if (!trimmed) return;
        const sid = effectiveSession.id;
        const nextQueue = [...(messageQueuesRef.current[sid] ?? []), trimmed];
        commitMessageQueues({
          ...messageQueuesRef.current,
          [sid]: nextQueue,
        });
        setInput("");
        setSelectedSkillNames([]);
        return;
      }

      // 1. Handle slash commands locally in Code mode (and /think, /clear, /help in Chat mode).
      let parsed = parseSlashCommand(trimmed);
      if (mode === "chat" && parsed) {
        const isChatCmd =
          parsed.kind === "think" ||
          parsed.kind === "clear" ||
          parsed.kind === "help" ||
          (parsed.kind === "error" &&
            /^\/think(?:\s|$)/i.test(trimmed));
        if (!isChatCmd) {
          parsed = null;
        }
      }
      // `/<skill-name>` is not a built-in, so `parseSlashCommand` reports it as
      // unknown — but the backend matches it against the installed skills and
      // injects the SKILL.md body. Dropping the parse result here is what lets
      // the prompt reach `agent_chat` instead of dying as a system note.
      if (parsed?.kind === "error" && isSkillInvocation(trimmed, skills)) {
        parsed = null;
      }
      if (parsed) {
        setInput("");
        setSelectedSkillNames([]);
        switch (parsed.kind) {
          case "profile":
            onSelectProfile(parsed.profile);
            appendSystemNote(
              `Switched Harness profile to **${parsed.profile}**.`
            );
            return;
          case "think": {
            onSelectThinkingPolicy(parsed.policy);
            appendSystemNote(
              parsed.policy.kind === "auto"
                ? "Thinking effort set to **Auto** — the harness decides per turn whether to reason, and how hard."
                : `Thinking effort set to **${parsed.policy.level}**.`
            );
            return;
          }
          case "playbook":
            onToggleInspector("harness");
            return;
          case "permissions":
            onToggleInspector("harness");
            return;
          case "diff":
            onToggleInspector("changes");
            return;
          case "clear":
            onNewSession();
            return;
          case "help": {
            const availableCommands =
              mode === "code" ? SLASH_COMMANDS : CHAT_SLASH_COMMANDS;
            const helpMd = [
              mode === "code"
                ? "**Harness Slash Commands**"
                : "**Chat Slash Commands**",
              ...availableCommands.map(
                (c) => `- \`${c.usage}\` — ${c.description}`
              ),
            ].join("\n");
            appendSystemNote(helpMd);
            return;
          }
          case "error":
            appendSystemNote(parsed.message);
            return;
          case "compact":
            return sendPrompt(
              "Use `manage_context` to compact older rounds into a concise summary and pin the key facts, then briefly confirm what was kept."
            );
          case "probe":
            return sendPrompt(
              `Use \`probe_approaches\` to evaluate 2–3 distinct strategies in parallel for this task, compare their tradeoffs against the codebase, and recommend the best path:\n\n${parsed.task}`
            );
        }
      }

      const [providerId, ...modelParts] = selectedModelKey.split("::");
      const modelId = modelParts.join("::");
      if (!providerId || !modelId) {
        appendSystemNote(
          "No model selected. Start local **Ollama** or add an OpenAI-compatible provider in **Settings**."
        );
        return;
      }

      if (!isQueuedTurn) {
        setInput("");
      }
      const imageAttachments = isQueuedTurn
        ? []
        : attachments.filter((a) => a.kind === "image" && a.dataUrl);
      const attachedImages =
        imageAttachments.length > 0
          ? imageAttachments.map((a) => a.dataUrl as string)
          : undefined;
      const attachedFiles = isQueuedTurn
        ? []
        : attachments.filter(
            (a) => a.kind === "file" && a.textContent !== undefined
          );
      if (!isQueuedTurn) {
        setAttachments([]);
        setAttachmentNotice(null);
      }

      const basePrompt =
        trimmed ||
        (attachedFiles.length > 0
          ? "Please review the attached file(s)."
          : "Please review the attached image(s).");
      const attachmentBlocks = [
        ...imageAttachments.map((img) => `<attached_image name="${img.name}" />`),
        ...attachedFiles.map((f) => {
          const truncNote = f.truncated ? " (truncated)" : "";
          return `<attached_file name="${f.name}"${truncNote}>\n${f.textContent}\n</attached_file>`;
        }),
      ];
      const finalContent =
        attachmentBlocks.length > 0
          ? [basePrompt, ...attachmentBlocks].join("\n\n")
          : basePrompt;

      const isBrandNewSession = effectiveSession === null;
      let activeSession = effectiveSession;
      if (!activeSession) {
        const created = await onEnsureSession(basePrompt);
        if (!created) return;
        justCreatedSessionIdRef.current = created.id;
        activeSession = created;
      }

      const targetSessionId = activeSession.id;
      const viewingTargetSession = activeSessionIdRef.current === targetSessionId;

      // Always read the fresh stored transcript when draining a queued message
      // (or sending in the background) so the previous turn's assistant reply
      // is guaranteed to be included in `nextHistory`, preventing stale-closure
      // overwrites and ensuring strictly sequential one-by-one execution.
      let baseHistory = messages;
      if (isQueuedTurn || !viewingTargetSession) {
        const storedRows = await invoke<StoredAgentMessage[]>(
          "get_agent_session",
          { sessionId: targetSessionId }
        ).catch(() => null);
        if (storedRows) {
          baseHistory = storedListToChat(storedRows, sessionDurationsRef.current);
        }
      }

      const userMsg: ChatMessage = {
        id: `u_${Date.now()}`,
        role: "user",
        content: finalContent,
        images: attachedImages,
      };
      const nextHistory = [...baseHistory, userMsg];
      if (activeSessionIdRef.current === targetSessionId) {
        forceScrollToBottomRef.current = true;
        isNearBottomRef.current = true;
        pendingScrollCheckRef.current = false;
        pendingAutoScrollRef.current = true;
        setMessages(nextHistory);
        scheduleScrollWork();
        requestAnimationFrame(() => {
          requestAnimationFrame(() => {
            const el = scrollRef.current;
            if (el) {
              el.scrollTop = bottomScrollTop(el.scrollHeight, el.clientHeight);
              isNearBottomRef.current = true;
            }
          });
        });
      }

      // Persist user message (Rust `agent_chat` persists the assistant reply).
      let userDbId: number | undefined;
      try {
        userDbId = await invoke<number>("append_agent_message", {
          sessionId: activeSession.id,
          role: "user",
          content: finalContent,
          toolCalls: null,
          images: attachedImages ?? null,
        });
        if (userDbId !== undefined && activeSessionIdRef.current === activeSession.id) {
          setMessages((prev) =>
            prev.map((m) =>
              m.id === userMsg.id ? { ...m, dbId: userDbId } : m
            )
          );
        }
      } catch {
        // Non-fatal; continue turn.
      }

      // Prepare isolated per-session throttled streaming state so multiple
      // sessions can stream concurrently without overwriting each other.
      const reqId = nextRequestId++;
      const currentSessionId = activeSession.id;
      const turnModelKey = selectedModelKey || null;
      const turnStartedAt = Date.now();
      let turnContent = "";
      let turnThinking = "";
      let turnTools: NonNullable<ChatMessage["toolCalls"]> = [];
      let turnSources: NonNullable<ChatMessage["sources"]> = [];
      let turnFrameId: number | null = null;

      const publishTurnTail = () => {
        turnFrameId = null;
        const tail: ChatMessage = {
          id: `streaming_${currentSessionId}`,
          role: "assistant",
          content: turnContent,
          thinking: turnThinking || undefined,
          toolCalls: turnTools.length > 0 ? [...turnTools] : undefined,
          sources: turnSources.length > 0 ? [...turnSources] : undefined,
          model: turnModelKey ?? undefined,
          startedAt: turnStartedAt,
          streaming: true,
        };
        setStreamingTails((prev) => ({ ...prev, [currentSessionId]: tail }));
        inFlightMessagesRef.current = [
          ...inFlightMessagesRef.current.filter(
            (entry) =>
              entry.sessionId !== currentSessionId || !entry.message.streaming
          ),
          { sessionId: currentSessionId, message: tail },
        ];
      };

      const scheduleTurnPublish = () => {
        if (turnFrameId !== null) return;
        turnFrameId = window.requestAnimationFrame(publishTurnTail);
      };

      const clearTurnTail = () => {
        if (turnFrameId !== null) {
          window.cancelAnimationFrame(turnFrameId);
          turnFrameId = null;
        }
        setStreamingTails((prev) => {
          if (!(currentSessionId in prev)) return prev;
          const next = { ...prev };
          delete next[currentSessionId];
          return next;
        });
      };

      sessionErrorsRef.current.delete(currentSessionId);
      stoppedSessionsRef.current.delete(currentSessionId);
      drainingSessionsRef.current.delete(currentSessionId);
      activeRequestIdRef.current = reqId;
      runningRequestsRef.current = {
        ...runningRequestsRef.current,
        [currentSessionId]: reqId,
      };
      setRunningRequests(runningRequestsRef.current);

      // Remove this message from the persistent queue ONLY now that its own turn
      // is officially registered in `runningRequestsRef` — so closing the app
      // before it starts never loses it, and new messages stay queued behind it.
      if (isQueuedTurn) {
        const currentQueue = messageQueuesRef.current[currentSessionId] ?? [];
        if (currentQueue.length > 0) {
          const [, ...rest] = currentQueue;
          const updatedQueues = { ...messageQueuesRef.current };
          if (rest.length > 0) {
            updatedQueues[currentSessionId] = rest;
          } else {
            delete updatedQueues[currentSessionId];
          }
          commitMessageQueues(updatedQueues);
        }
      }
      setIsStopping(false);
      onRunningSessionChange(currentSessionId);
      inFlightMessagesRef.current = [
        ...inFlightMessagesRef.current.filter(
          (entry) => entry.sessionId !== currentSessionId
        ),
        { sessionId: currentSessionId, message: userMsg },
      ];
      publishTurnTail();

      const channel = new Channel<AgentEvent>();
      channel.onmessage = (event) => {
        switch (event.kind) {
          case "content":
            turnContent += event.text;
            scheduleTurnPublish();
            break;
          case "thinking":
            turnThinking += event.text;
            scheduleTurnPublish();
            break;
          case "toolCall": {
            const idx = turnTools.findIndex((t) => t.id === event.call.id);
            if (idx >= 0) {
              turnTools = turnTools.map((t, i) => (i === idx ? event.call : t));
            } else {
              turnTools = [...turnTools, event.call];
            }
            scheduleTurnPublish();
            break;
          }
          case "toolResult": {
            const idx = turnTools.findIndex((t) => t.id === event.call.id);
            if (idx >= 0) {
              turnTools = turnTools.map((t, i) => (i === idx ? event.call : t));
            } else {
              turnTools = [...turnTools, event.call];
            }
            scheduleTurnPublish();
            if (
              event.call.name === "todo_add" ||
              event.call.name === "todo_update"
            ) {
              setTodoNonce((n) => n + 1);
            }
            break;
          }
          case "fileApprovalRequest":
            onAppendApproval({
              kind: "file",
              id: event.id,
              requestId: reqId,
              sessionId: currentSessionId,
              path: event.path,
              operation: event.operation,
              diff: event.diff,
            });
            break;
          case "commandApprovalRequest":
            onAppendApproval({
              kind: "command",
              id: event.id,
              requestId: reqId,
              sessionId: currentSessionId,
              command: event.command,
              cwd: event.cwd,
            });
            break;
          case "meterUpdate":
            if (activeSessionIdRef.current === currentSessionId) {
              setMeter(event.meter);
            }
            break;
          case "sources":
            turnSources = event.sources;
            scheduleTurnPublish();
            break;
          case "subagentProgress": {
            const lane = {
              laneId: event.laneId,
              label: event.label,
              status: event.status,
              currentTool: event.currentTool,
              steps: event.steps,
              elapsedMs: event.elapsedMs,
              preview: event.preview,
            };
            turnTools = turnTools.map((t) => {
              if (t.id !== event.parentCallId) return t;
              const existingRaw = t.arguments?._lanes;
              const existing = Array.isArray(existingRaw)
                ? (existingRaw as Array<typeof lane>).slice()
                : [];
              const idx = existing.findIndex((l) => l.laneId === lane.laneId);
              if (idx >= 0) existing[idx] = { ...existing[idx], ...lane };
              else existing.push(lane);
              return {
                ...t,
                arguments: {
                  ...t.arguments,
                  _lanes: existing,
                },
              };
            });
            scheduleTurnPublish();
            break;
          }
        }
      };

      let hadWorkspaceMutation = false;

      try {
        const apiMessages = nextHistory
          .filter(
            (m) =>
              (m.role === "user" || m.role === "assistant") && !m.isError
          )
          .map((m) => ({
            role: m.role,
            content: m.content,
            ...(m.images && m.images.length > 0 ? { images: m.images } : {}),
          }));

        const priorUserMessages = nextHistory
          .slice(0, -1)
          .filter((m) => m.role === "user")
          .map((m) => m.content);
        const overviewRequested =
          mode === "chat" &&
          Boolean(workspace?.path) &&
          isFolderOverviewRequest(trimmed, priorUserMessages);

        const response = await invoke<AgentChatResponse>("agent_chat", {
          requestId: reqId,
          sessionId: currentSessionId,
          model: modelId,
          provider: providerId,
          messages: apiMessages,
          workspace: workspace?.path ?? "",
          enableTools: true,
          thinkingPolicy,
          commandMode,
          harnessProfile,
          mode,
          strictFolder: mode === "chat" ? strictFolder : false,
          webSearch,
          overviewRequested,
          localModelOptions:
            providerId === "ollama" || providerId === "colibri"
              ? selectedLocalModelOptions
              : null,
          onEvent: channel,
        });

        const finalContent = response.content || turnContent;
        const finalThinking = response.thinking || turnThinking;
        const finalTools =
          response.toolCalls.length > 0 ? response.toolCalls : turnTools;
        const finalSources =
          response.sources && response.sources.length > 0
            ? response.sources
            : turnSources.length > 0
            ? [...turnSources]
            : undefined;

        hadWorkspaceMutation = finalTools.some(
          (t) =>
            t.name === "write_file" ||
            t.name === "edit_file" ||
            t.name === "generate_document" ||
            t.name === "run_command"
        );

        // Reload stored messages so new assistant _undo metadata & dbIds are synced cleanly.
        const reloaded = await invoke<StoredAgentMessage[]>(
          "get_agent_session",
          { sessionId: currentSessionId }
        ).catch(() => null);

        // The user may have switched to another chat while the turn was
        // running. Writing this transcript into the console would then replace
        // the other session's messages with this one's, so the result is only
        // applied when this session is still the one on screen.
        const stillViewing = activeSessionIdRef.current === currentSessionId;

        const turnDurationMs = Math.max(0, Date.now() - turnStartedAt);

        if (reloaded && reloaded.length > 0) {
          const mapped = storedListToChat(reloaded, sessionDurationsRef.current);
          // Preserve inline thinking, tool traces, retrieved folder sources, & measured duration on the latest assistant message.
          if (mapped.length > 0) {
            const last = mapped[mapped.length - 1];
            if (last.role === "assistant") {
              if (finalThinking) last.thinking = finalThinking;
              if (finalSources) last.sources = finalSources;
              if (
                (!last.toolCalls || last.toolCalls.length === 0) &&
                finalTools.length > 0
              ) {
                last.toolCalls = finalTools;
              }
              if (last.durationMs == null) {
                last.durationMs = turnDurationMs;
              }
              if (last.dbId != null) {
                sessionDurationsRef.current.set(last.dbId, last.durationMs);
              }
            }
          }
          if (response.cancelled && !finalContent && finalTools.length === 0) {
            mapped.push({
              id: `a_${Date.now()}`,
              role: "assistant",
              content: "*(Stopped)*",
              thinking: finalThinking || undefined,
              model: streamingModelRef.current ?? selectedModelKey,
              durationMs: turnDurationMs,
            });
          } else if (
            response.cancelled &&
            mapped.length > 0 &&
            mapped[mapped.length - 1].role === "assistant"
          ) {
            mapped[mapped.length - 1].content = `${mapped[mapped.length - 1].content}\n\n*(Stopped)*`;
          }
          if (stillViewing) {
            setMessages((prev) => {
              const prevById = new Map(prev.map((m) => [m.id, m]));
              return mapped.map((next) => {
                const old = prevById.get(next.id);
                if (!old) return next;
                const oldTools = old.toolCalls;
                const nextTools = next.toolCalls;
                const oldSig =
                  oldTools && oldTools.length > 0
                    ? `${oldTools.length}:${oldTools[oldTools.length - 1].id}:${oldTools[oldTools.length - 1].status}`
                    : "";
                const nextSig =
                  nextTools && nextTools.length > 0
                    ? `${nextTools.length}:${nextTools[nextTools.length - 1].id}:${nextTools[nextTools.length - 1].status}`
                    : "";
                if (
                  old.role === next.role &&
                  old.content === next.content &&
                  old.durationMs === next.durationMs &&
                  old.model === next.model &&
                  oldSig === nextSig
                ) {
                  return old;
                }
                return next;
              });
            });
          }
        } else {
          const assistantMsg: ChatMessage = {
            id: `a_${Date.now()}`,
            role: "assistant",
            content: response.cancelled
              ? finalContent
                ? `${finalContent}\n\n*(Stopped)*`
                : "*(Stopped)*"
              : finalContent,
            thinking: finalThinking || undefined,
            toolCalls: finalTools.length > 0 ? finalTools : undefined,
            sources: finalSources,
            model: streamingModelRef.current ?? selectedModelKey,
            durationMs: turnDurationMs,
          };
          if (stillViewing) {
            setMessages((prev) => [...prev, assistantMsg]);
          }
        }

        clearTurnTail();

        if (isBrandNewSession && !response.cancelled) {
          void invoke<string>("generate_agent_session_title", {
            sessionId: currentSessionId,
            model: modelId,
            provider: providerId,
            prompt: basePrompt,
          })
            .then(() => onTurnCompleted(false))
            .catch(() => {});
        }
      } catch (error) {
        const partialContent = turnContent;
        const partialThinking = turnThinking;
        const partialTools = [...turnTools];
        const partialSources =
          turnSources.length > 0 ? [...turnSources] : undefined;
        const turnDurationMs = Math.max(0, Date.now() - turnStartedAt);
        const hasPartial =
          Boolean(partialContent) ||
          Boolean(partialThinking) ||
          partialTools.length > 0;

        clearTurnTail();

        const nextAdditions: ChatMessage[] = [];
        let partialPersistedPromise: Promise<unknown> = Promise.resolve();
        if (hasPartial) {
          nextAdditions.push({
            id: `a_partial_${Date.now()}`,
            role: "assistant",
            content: partialContent,
            thinking: partialThinking || undefined,
            toolCalls: partialTools.length > 0 ? partialTools : undefined,
            sources: partialSources,
            model: turnModelKey ?? selectedModelKey,
            durationMs: turnDurationMs,
          });
          partialPersistedPromise = invoke("append_agent_message", {
            sessionId: currentSessionId,
            role: "assistant",
            content: partialContent,
            toolCalls: partialTools.length > 0 ? partialTools : null,
          }).catch(() => {});
        }
        const errorText = error instanceof Error ? error.message : String(error);
        const errorMsg: ChatMessage = {
          id: `err_${Date.now()}`,
          role: "assistant",
          content: errorText,
          isError: true,
        };
        sessionErrorsRef.current.set(currentSessionId, errorMsg);
        nextAdditions.push(errorMsg);

        if (activeSessionIdRef.current === currentSessionId) {
          setMessages((prev) => [...prev, ...nextAdditions]);
        }

        // Persist the partial assistant text *before* the error row so SQLite
        // row IDs always keep the error strictly below the generated text!
        void partialPersistedPromise.then(() =>
          invoke<number>("append_agent_message", {
            sessionId: currentSessionId,
            role: "error",
            content: errorText,
            toolCalls: null,
          })
            .then((dbId) => {
              sessionErrorsRef.current.delete(currentSessionId);
              if (activeSessionIdRef.current === currentSessionId) {
                setMessages((prev) =>
                  prev.map((m) => (m.id === errorMsg.id ? { ...m, dbId } : m))
                );
              }
            })
            .catch(() => {})
        );
      } finally {
        clearInflightDraft(currentSessionId);
        if (activeRequestIdRef.current === reqId) {
          activeRequestIdRef.current = null;
        }
        const nextRunning = { ...runningRequestsRef.current };
        if (nextRunning[currentSessionId] === reqId) {
          delete nextRunning[currentSessionId];
        }
        runningRequestsRef.current = nextRunning;
        setRunningRequests(nextRunning);
        // The reply is persisted now, so it no longer needs to be merged
        // back in by a transcript reload.
        inFlightMessagesRef.current = inFlightMessagesRef.current.filter(
          (entry) => entry.sessionId !== currentSessionId
        );
        if (streamingSessionIdRef.current === currentSessionId) {
          streamingSessionIdRef.current = null;
          streamingModelRef.current = null;
        }
        setIsStopping(false);
        const remainingRunningSession = Object.keys(nextRunning)[0] ?? null;
        onRunningSessionChange(remainingRunningSession);
        onClearApprovals();
        onTurnCompleted(hadWorkspaceMutation);

        // Drain the next queued message ONE BY ONE for this session (unless
        // manually stopped, in which case the remaining items stay safely in
        // the persisted queue until the user sends or removes them).
        const wasStopped = stoppedSessionsRef.current.delete(currentSessionId);
        const queuedForSession = messageQueuesRef.current[currentSessionId] ?? [];
        if (
          !wasStopped &&
          queuedForSession.length > 0 &&
          !drainingSessionsRef.current.has(currentSessionId)
        ) {
          const nextMsg = queuedForSession[0];
          const capturedSession = activeSession;
          drainingSessionsRef.current.add(currentSessionId);
          window.setTimeout(() => {
            void sendPromptRef.current?.(nextMsg, {
              targetSession: capturedSession,
              fromQueue: true,
            }).catch(() => {
              drainingSessionsRef.current.delete(currentSessionId);
            });
          }, 40);
        }
      }
    },
    [
      mode,
      isStreaming,
      workspace,
      selectedModelKey,
      selectedLocalModelOptions,
      supportsVision,
      attachments,
      session,
      messages,
      skills,
      commandMode,
      harnessProfile,
      thinkingPolicy,
      strictFolder,
      webSearch,
      commitMessageQueues,
      onEnsureSession,
      onSelectProfile,
      onToggleInspector,
      onNewSession,
      onRunningSessionChange,
      onAppendApproval,
      onClearApprovals,
      onTurnCompleted,
      appendSystemNote,
      scheduleScrollWork,
    ]
  );

  const sendPromptRef = useRef(sendPrompt);
  sendPromptRef.current = sendPrompt;

  const handleRequestUndo = useCallback((target: ChatMessage) => {
    setUndoTarget(target);
  }, []);

  const handleOpenSource = useCallback(
    (path: string) => {
      if (!workspace?.path) return;
      void invoke("open_workspace_file", {
        workspace: workspace.path,
        path,
      }).catch(() => {});
    },
    [workspace?.path]
  );

  const handleContinue = useCallback((msg: ChatMessage) => {
    if (msg.isError) {
      const sid = activeSessionIdRef.current;
      if (sid) {
        sessionErrorsRef.current.delete(sid);
      }
      setMessages((prev) => prev.filter((m) => m.id !== msg.id));
    }
    void sendPromptRef.current("continue");
  }, []);

  const needsWorkspaceSelection = mode === "code" && !workspace;

  return (
    <section className="console-shell">
      <ConsoleTopbar
        mode={mode}
        sessionTitle={session?.title ?? null}
        workspace={workspace}
        graphStats={graphStats}
        isBuildingGraph={isBuildingGraph}
        inspectorOpen={inspectorOpen}
        pendingApprovalCount={pendingApprovals.length}
        onRebuildGraph={onRebuildGraph}
        onToggleInspector={onToggleInspector}
        onOpenPalette={onOpenPalette}
        onAddWorkspace={onAddWorkspace}
      />

      <div
        className={`console-stream ${isScrollSettling ? "no-anchor" : ""} ${
          isScrollSettling && !isLoadingTranscript ? "is-settling" : ""
        }`}
        ref={scrollRef}
        onScroll={handleScroll}
      >
        {/*
          The body is keyed on the mode, so switching modes remounts it and
          the two modes do not share state.

          The key deliberately does not cover the session. Opening a different
          chat within the same mode is a normal navigation, and remounting the
          whole transcript for it would throw away the scroll position for no
          reason. There is no entrance animation on the body either — a chat
          that is open should simply be there.
        */}
        <div className="console-mode-body" key={mode}>
        {needsWorkspaceSelection ? (
          <div className="console-empty">
            <div className="console-empty-icon">
              <Folder size={22} />
            </div>
            <h1>Select a workspace folder</h1>
            <p>
              Open any local project directory to unlock the Coding Harness,
              deterministic Tree-Sitter Code Graph, and evolving playbook.
            </p>
            <div className="console-ws-picker-empty">
              <button
                type="button"
                className="primary-button"
                onClick={onAddWorkspace}
              >
                <FolderPlus size={15} />
                <span>Add workspace folder</span>
              </button>
              {workspaces.length > 0 && (
                <div className="console-recent-ws-list">
                  {workspaces.slice(0, 4).map((ws) => (
                    <button
                      key={ws.path}
                      type="button"
                      className="secondary-button"
                      onClick={() => onSelectWorkspace(ws.path)}
                    >
                      <Folder size={13} />
                      <span>{ws.name}</span>
                    </button>
                  ))}
                </div>
              )}
            </div>
          </div>
        ) : isLoadingTranscript ? (
          <div className="console-empty console-loading">
            <div className="console-empty-icon">
              <Loader2 size={22} className="spin" />
            </div>
            <h1>Loading conversation</h1>
          </div>
        ) : messages.length === 0 && !visibleStreamingMsg ? (
          <div className="console-empty console-empty-ready">
            <div className="console-empty-icon">
              <img src="/orbit-icon.svg" alt="" className="brand-icon-img" />
            </div>
            <h1>
              {mode === "chat"
                ? "Private Chat"
                : workspace?.name ?? "ORBIT Harness"}
            </h1>
            <p>
              {mode === "chat"
                ? "Ask anything privately offline with Ollama or your connected API models."
                : "Local-first coding harness with deterministic Tree-Sitter Code Graph, parallel strategy probes, and diff-first undo."}
            </p>
            <div className="readiness-strip">
              {mode === "code" ? (
                <span className="readiness-pill">
                  <span
                    className={`readiness-dot ${
                      isBuildingGraph
                        ? "is-busy"
                        : graphStats?.kind === "graph" && graphStats.files > 0
                        ? "is-ready"
                        : "is-idle"
                    }`}
                  />
                  {isBuildingGraph
                    ? "Indexing code graph..."
                    : graphStats?.kind === "graph" && graphStats.files > 0
                    ? `${graphStats.files} files · ${graphStats.symbols} symbols indexed`
                    : "Workspace ready"}
                </span>
              ) : (
                <span className="readiness-pill">
                  <span
                    className={`readiness-dot ${
                      isBuildingGraph
                        ? "is-busy"
                        : workspace &&
                          graphStats?.kind === "search" &&
                          graphStats.indexed > 0
                        ? "is-ready"
                        : "is-idle"
                    }`}
                  />
                  {!workspace
                    ? "General Chat · No folder"
                    : isBuildingGraph
                    ? "Indexing folder..."
                    : graphStats?.kind === "search" && graphStats.totalFiles > 0
                    ? `${graphStats.indexed}/${graphStats.totalFiles} files indexed · ${workspace.name}`
                    : `${workspace.name} · Ready`}
                </span>
              )}
              <span className="readiness-pill">
                <span
                  className={`readiness-dot ${
                    selectedModelKey ? "is-ready" : "is-warn"
                  }`}
                />
                {formatReadinessModelLabel(selectedModelKey) ||
                  "Select a model below"}
              </span>
            </div>
          </div>
        ) : (
          <div className="console-messages">
            {messages.map((msg, idx) => (
              <MessageItem
                key={msg.id}
                message={msg}
                skills={skills}
                canUndo={!isStreaming}
                sessionModel={session?.model}
                onRequestUndo={msg.role === "user" ? handleRequestUndo : undefined}
                onContinue={
                  !isStreaming &&
                  msg.role === "assistant" &&
                  idx === messages.length - 1
                    ? handleContinue
                    : undefined
                }
                onOpenSource={workspace ? handleOpenSource : undefined}
                onOpenArtifact={onOpenArtifact}
                activeArtifactId={activeArtifactId}
              />
            ))}
            {visibleStreamingMsg && (
              <MessageItem
                message={visibleStreamingMsg}
                isStreaming
                animate
                sessionModel={session?.model}
                onOpenSource={workspace ? handleOpenSource : undefined}
                onOpenArtifact={onOpenArtifact}
                activeArtifactId={activeArtifactId}
              />
            )}
            {pendingApprovals
              .filter(
                (approval) =>
                  !approval.sessionId || approval.sessionId === session?.id
              )
              .map((approval) => (
                <ApprovalCard
                  key={approval.id}
                  approval={approval}
                  onResolve={onResolveApproval}
                />
              ))}
          </div>
        )}
        </div>
      </div>

      <div className="console-dock">
        <ResourceMeter
          meter={meter}
          isStreaming={isStreaming}
          sessionId={session?.id ?? null}
          todoRefreshNonce={todoNonce}
        />
        <Composer
          mode={mode}
          value={input}
          isStreaming={isStreaming}
          isStopping={isStopping}
          disabled={needsWorkspaceSelection || isIndexingMetadata}
          placeholder={
            isIndexingMetadata
              ? "Indexing workspace metadata..."
              : mode === "chat"
              ? "Message ORBIT..."
              : needsWorkspaceSelection
              ? "Select a workspace folder above to start coding..."
              : `Work in ${workspace?.name ?? "workspace"} — type / for commands or @ for files...`
          }
          workspaceFiles={workspaceFiles}
          skills={skills}
          selectedSkillNames={selectedSkillNames}
          onSelectSkillNames={setSelectedSkillNames}
          models={models}
          selectedModelKey={selectedModelKey}
          localModelOptions={selectedLocalModelOptions}
          onLocalModelOptionsChange={(options) =>
            setLocalOptionsByModel((current) => ({
              ...current,
              [selectedModelKey]: options,
            }))
          }
          supportsVision={supportsVision}
          attachments={attachments}
          attachmentNotice={attachmentNotice}
          onDismissAttachmentNotice={() => setAttachmentNotice(null)}
          harnessProfile={harnessProfile}
          commandMode={commandMode}
          thinkingPolicy={thinkingPolicy}
          hasWorkspace={Boolean(workspace)}
          strictFolder={strictFolder}
          onToggleStrictFolder={() => setStrictFolder((v) => !v)}
          webSearch={webSearch}
          onToggleWebSearch={() => {
            if (mode === "code") setCodeWebSearch((v) => !v);
            else setChatWebSearch((v) => !v);
          }}
          onSelectModel={onSelectModel}
          onSelectProfile={onSelectProfile}
          onSelectThinkingPolicy={onSelectThinkingPolicy}
          onOpenHarnessSettings={onToggleInspector}
          onAddAttachments={handleAddAttachments}
          onPickFiles={handlePickFiles}
          onRemoveAttachment={handleRemoveAttachment}
          queuedMessages={session?.id ? messageQueues[session.id] ?? [] : []}
          onRemoveQueuedMessage={(idx) => {
            if (!session?.id) return;
            const sid = session.id;
            const current = messageQueuesRef.current[sid] ?? [];
            const next = current.filter((_, i) => i !== idx);
            const updated = { ...messageQueuesRef.current };
            if (next.length > 0) {
              updated[sid] = next;
            } else {
              delete updated[sid];
            }
            commitMessageQueues(updated);
          }}
          onSendQueuedNow={
            !isStreaming &&
            Boolean(session?.id && (messageQueues[session.id]?.length ?? 0) > 0)
              ? () => {
                  if (!session) return;
                  const sid = session.id;
                  const queue = messageQueuesRef.current[sid] ?? [];
                  if (queue.length === 0) return;
                  drainingSessionsRef.current.add(sid);
                  void sendPrompt(queue[0], {
                    targetSession: session,
                    fromQueue: true,
                  }).catch(() => {
                    drainingSessionsRef.current.delete(sid);
                  });
                }
              : undefined
          }
          onChange={setInput}
          onSubmit={(text) => void sendPrompt(text)}
          onStop={() => void handleStop()}
        />
      </div>

      {undoTarget && (
        <div
          className="modal-backdrop"
          role="alertdialog"
          aria-modal="true"
          aria-labelledby="undo-dialog-title"
          onClick={(e) => {
            if (e.target === e.currentTarget && !isUndoing) {
              setUndoTarget(null);
            }
          }}
        >
          <div className="undo-alert-card">
            <div className="undo-alert-header">
              <span className="undo-alert-icon">
                <AlertTriangle size={16} />
              </span>
              <h3 id="undo-dialog-title">Undo from this message?</h3>
            </div>
            <p className="undo-alert-body">
              {mode === "chat" ? (
                <>
                  This will remove this message and all subsequent replies from
                  the chat.
                </>
              ) : (
                <>
                  This will remove this question and all subsequent replies from
                  the session, and <strong>revert any file changes</strong> made
                  by the agent since this turn.
                  {pendingUndoEdits.length > 0 && (
                    <>
                      {" "}
                      (<strong>{pendingUndoEdits.length}</strong> file edit
                      {pendingUndoEdits.length === 1 ? "" : "s"} will be
                      reverted on disk.)
                    </>
                  )}
                </>
              )}
            </p>
            <div className="undo-alert-actions">
              <button
                type="button"
                className="secondary-button"
                disabled={isUndoing}
                onClick={() => setUndoTarget(null)}
              >
                Cancel
              </button>
              <button
                type="button"
                className="undo-confirm-btn"
                disabled={isUndoing}
                onClick={() => void handleConfirmUndo()}
              >
                {isUndoing
                  ? "Reverting..."
                  : mode === "chat"
                  ? "Undo"
                  : "Undo & revert files"}
              </button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}
