import {
  memo,
  useCallback,
  useEffect,
  useRef,
  useState,
  type FormEvent,
} from "react";
import {
  ArrowLeftRight,
  ArrowUp,
  BookOpen,
  Bot,
  Brain,
  Calculator,
  Check,
  Clock,
  Copy,
  Cpu,
  ExternalLink,
  Play,
  RefreshCw,
  RotateCcw,
  Search,
  Share2,
  ShieldCheck,
  Sparkles,
  Square,
  UserRound,
  Wrench,
  Zap,
} from "lucide-react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import ReactMarkdown from "react-markdown";
import rehypeKatex from "rehype-katex";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import "katex/dist/katex.min.css";
import {
  getKnowledgeBases,
  type KnowledgeBase,
  type KnowledgeBaseContextSource,
} from "./lib/database";
import { isKnowledgeBaseOverviewRequest } from "./lib/chatIntent";

export type ChatSeed = {
  knowledgeBaseId: string;
  prompt: string;
  nonce: number;
};

type ChatPageProps = {
  active: boolean;
  resetVersion: number;
  pendingSeed?: ChatSeed | null;
};

type ResponseMode = "fast" | "balanced" | "deep";

type ChatMessageMeta = {
  retrievalMode?: string;
  retrievalMs?: number;
  embeddingModel?: string | null;
  evalCount?: number | null;
  evalDurationNs?: number | null;
  cancelled?: boolean;
};

type ToolExecutionTrace = {
  id: string;
  name: string;
  arguments: Record<string, unknown>;
  summary: string;
  status: "running" | "completed" | "error";
  result?: string | null;
  error?: string | null;
  durationMs?: number | null;
};

type ChatMessage = {
  id: number;
  role: "user" | "assistant";
  content: string;
  thinking?: string;
  toolCalls?: ToolExecutionTrace[];
  sources?: KnowledgeBaseContextSource[];
  graphConnections?: string[];
  meta?: ChatMessageMeta;
};

type ChatStreamEvent =
  | { kind: "content"; text: string }
  | { kind: "thinking"; text: string }
  | { kind: "toolCall"; call: ToolExecutionTrace }
  | { kind: "toolResult"; call: ToolExecutionTrace };

type OllamaWorkspaceInfo = {
  chatModels: string[];
  allModels: string[];
  embeddingModel: string | null;
};

type OllamaModelCapabilities = {
  supportsThinking: boolean;
  supportsTools: boolean;
};

type RagRetrievalResult = {
  sources: KnowledgeBaseContextSource[];
  manifest: string[];
  graphConnections: string[];
  totalKbFiles: number;
  readableKbFiles: number;
  retrievalMode: string;
  embeddingModel: string | null;
  retrievalMs: number;
};

type OllamaChatResult = {
  content: string;
  thinking: string;
  sources: KnowledgeSourceList;
  toolCalls: ToolExecutionTrace[];
  cancelled: boolean;
  evalCount: number | null;
  evalDurationNs: number | null;
  promptEvalCount: number | null;
  totalDurationNs: number | null;
};

type KnowledgeSourceList = KnowledgeBaseContextSource[];

type ChatActivity = "preparing" | "retrieving" | "streaming" | null;

function getErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function formatMatchLabel(matchType?: string): string | null {
  switch (matchType) {
    case "full-file":
      return "Full file";
    case "hybrid":
      return "Hybrid";
    case "semantic":
      return "Semantic";
    case "lexical":
      return "Lexical";
    case "overview":
      return "Overview";
    case "manifest-lead":
      return "Lead";
    default:
      return null;
  }
}

function formatMessageTelemetry(
  meta?: ChatMessageMeta,
  sourceCount = 0,
  toolCount = 0
): string | null {
  if (!meta) return null;
  const parts: string[] = [];

  if (sourceCount > 0 && meta.retrievalMode) {
    const modeLabel =
      meta.retrievalMode === "full-context"
        ? "full context"
        : meta.retrievalMode === "fallback-lead"
        ? "lead fallback"
        : meta.retrievalMode;
    parts.push(`${sourceCount} source${sourceCount === 1 ? "" : "s"} · ${modeLabel}`);
    if (typeof meta.retrievalMs === "number") {
      parts.push(`${meta.retrievalMs} ms`);
    }
  }

  if (toolCount > 0) {
    parts.push(`${toolCount} tool call${toolCount === 1 ? "" : "s"}`);
  }

  if (meta.embeddingModel) {
    parts.push(meta.embeddingModel);
  }

  if (
    typeof meta.evalCount === "number" &&
    typeof meta.evalDurationNs === "number" &&
    meta.evalDurationNs > 0
  ) {
    const seconds = meta.evalDurationNs / 1_000_000_000;
    const tokPerSec = meta.evalCount / seconds;
    if (Number.isFinite(tokPerSec) && tokPerSec > 0) {
      parts.push(`${tokPerSec.toFixed(1)} tok/s`);
    }
  }

  if (meta.cancelled) {
    parts.push("stopped");
  }

  return parts.length > 0 ? parts.join(" · ") : null;
}

function getToolDisplayMeta(name: string): { label: string; icon: "math" | "units" | "time" | "search" | "tool" } {
  switch (name) {
    case "calculate_math":
      return { label: "Math calculation", icon: "math" };
    case "convert_units":
      return { label: "Unit conversion", icon: "units" };
    case "get_current_datetime":
      return { label: "Date & time", icon: "time" };
    case "search_knowledge_base":
      return { label: "KB search", icon: "search" };
    default:
      return { label: name, icon: "tool" };
  }
}

function ToolIcon({ kind }: { kind: "math" | "units" | "time" | "search" | "tool" }) {
  switch (kind) {
    case "math":
      return <Calculator size={12} />;
    case "units":
      return <ArrowLeftRight size={12} />;
    case "time":
      return <Clock size={12} />;
    case "search":
      return <Search size={12} />;
    default:
      return <Wrench size={12} />;
  }
}

function upsertToolTraces(
  existing: ToolExecutionTrace[] | undefined,
  updates: ToolExecutionTrace[]
): ToolExecutionTrace[] {
  const next = existing ? [...existing] : [];
  for (const item of updates) {
    const idx = next.findIndex((entry) => entry.id === item.id);
    if (idx >= 0) {
      next[idx] = item;
    } else {
      next.push(item);
    }
  }
  return next;
}

type ParsedTriple = {
  source: string;
  relation: string;
  target: string;
};

function parseGraphTriples(connections: string[]): ParsedTriple[] {
  const triples: ParsedTriple[] = [];
  for (const line of connections) {
    const match = /^(.+?)\s+--\[([^\]]+)\]-->\s+(.+)$/.exec(line.trim());
    if (match) {
      triples.push({
        source: match[1].trim(),
        relation: match[2].trim(),
        target: match[3].trim(),
      });
    }
  }
  return triples;
}

function ChatGraphMiniMap({ connections }: { connections: string[] }) {
  const triples = parseGraphTriples(connections).slice(0, 8);
  if (triples.length === 0) return null;

  const nodeNames = Array.from(
    new Set(triples.flatMap((t) => [t.source, t.target]))
  ).slice(0, 10);
  const width = 520;
  const height = 190;
  const cx = width / 2;
  const cy = height / 2;
  const rx = 185;
  const ry = 64;

  const pos = new Map<string, { x: number; y: number }>();
  nodeNames.forEach((name, idx) => {
    const angle = (idx / Math.max(1, nodeNames.length)) * Math.PI * 2 - Math.PI / 2;
    pos.set(name, {
      x: cx + Math.cos(angle) * rx,
      y: cy + Math.sin(angle) * ry,
    });
  });

  return (
    <svg
      className="chat-graph-svg"
      viewBox={`0 0 ${width} ${height}`}
      role="img"
      aria-label="Knowledge graph connections used in response"
    >
      {triples.map((t, i) => {
        const s = pos.get(t.source);
        const e = pos.get(t.target);
        if (!s || !e) return null;
        const mx = (s.x + e.x) / 2;
        const my = (s.y + e.y) / 2;
        return (
          <g key={`${t.source}-${t.relation}-${t.target}-${i}`}>
            <line
              x1={s.x}
              y1={s.y}
              x2={e.x}
              y2={e.y}
              stroke="#6a5ca8"
              strokeWidth={1.3}
              strokeOpacity={0.7}
            />
            <rect
              x={mx - 28}
              y={my - 7}
              width={56}
              height={14}
              rx={4}
              fill="#171521"
              stroke="#332d48"
              strokeWidth={0.8}
            />
            <text
              x={mx}
              y={my + 3}
              textAnchor="middle"
              fill="#a99ee0"
              fontSize="7.5"
            >
              {t.relation.slice(0, 11)}
            </text>
          </g>
        );
      })}
      {nodeNames.map((name) => {
        const p = pos.get(name)!;
        const short = name.length > 18 ? `${name.slice(0, 16)}…` : name;
        return (
          <g key={name}>
            <circle
              cx={p.x}
              cy={p.y}
              r={7}
              fill="#43c59e"
              stroke="#121118"
              strokeWidth={1.8}
            />
            <rect
              x={p.x - 46}
              y={p.y + 10}
              width={92}
              height={14}
              rx={4}
              fill="rgba(16, 15, 22, 0.9)"
            />
            <text
              x={p.x}
              y={p.y + 20}
              textAnchor="middle"
              fill="#e4e0f2"
              fontSize="8.5"
            >
              {short}
            </text>
          </g>
        );
      })}
    </svg>
  );
}

type ChatMessageItemProps = {
  message: ChatMessage;
  isStreamingLast: boolean;
  isSending: boolean;
  copied: boolean;
  onCopy: (message: ChatMessage) => void;
  onRegenerate: (messageId: number) => void;
  onContinue: (messageId: number) => void;
  onOpenSource: (path: string) => void;
};

const ChatMessageItem = memo(function ChatMessageItem({
  message,
  isStreamingLast,
  isSending,
  copied,
  onCopy,
  onRegenerate,
  onContinue,
  onOpenSource,
}: ChatMessageItemProps) {
  const telemetry = formatMessageTelemetry(
    message.meta,
    message.sources?.length ?? 0,
    message.toolCalls?.length ?? 0
  );
  const hasRunningTool =
    message.toolCalls?.some((call) => call.status === "running") ?? false;

  return (
    <div className={`chat-message-wrap ${message.role}`}>
    <article className={`chat-message ${message.role}`}>
      <div className={`chat-avatar ${message.role}`} aria-hidden="true">
        {message.role === "user" ? (
          <UserRound size={15} />
        ) : (
          <Bot size={16} />
        )}
      </div>
      <div className="chat-message-body">
        <div className="chat-message-heading">
          <strong>{message.role === "user" ? "You" : "ORBIT"}</strong>
          {message.role === "assistant" && isStreamingLast && (
            <span className="chat-streaming-label">
              <i />
              {hasRunningTool
                ? "Using tool"
                : message.thinking && !message.content
                ? "Reasoning"
                : "Streaming"}
            </span>
          )}
        </div>

        {message.role === "assistant" && message.thinking && (
          <details
            className="chat-thinking-trace"
            open={isStreamingLast && !message.content}
          >
            <summary>
              <Brain size={12} />
              <span>
                {isStreamingLast && !message.content
                  ? "Thinking..."
                  : "Thought process"}
              </span>
            </summary>
            <pre>{message.thinking}</pre>
          </details>
        )}

        {message.role === "assistant" &&
          message.toolCalls &&
          message.toolCalls.length > 0 && (
            <div className="chat-tool-traces" aria-label="Tool calculations and calls">
              {message.toolCalls.map((call) => {
                const display = getToolDisplayMeta(call.name);
                return (
                  <details
                    key={call.id}
                    className={`chat-tool-trace status-${call.status}`}
                  >
                    <summary>
                      <span className="chat-tool-badge">
                        <ToolIcon kind={display.icon} />
                        <span>{display.label}</span>
                      </span>
                      <code className="chat-tool-summary">{call.summary}</code>
                      <span className="chat-tool-outcome">
                        {call.status === "running"
                          ? "Running…"
                          : call.status === "error"
                          ? call.error ?? "Failed"
                          : `= ${call.result ?? "done"}`}
                      </span>
                      {typeof call.durationMs === "number" && (
                        <span className="chat-tool-duration">
                          {call.durationMs} ms
                        </span>
                      )}
                    </summary>
                    <div className="chat-tool-detail-body">
                      <div>
                        <small>Input</small>
                        <pre>{JSON.stringify(call.arguments, null, 2)}</pre>
                      </div>
                      {call.result && (
                        <div>
                          <small>Exact output</small>
                          <pre>{call.result}</pre>
                        </div>
                      )}
                      {call.error && (
                        <div>
                          <small>Error</small>
                          <pre>{call.error}</pre>
                        </div>
                      )}
                    </div>
                  </details>
                );
              })}
            </div>
          )}

        {message.content ? (
          <div
            className={`chat-message-text ${
              message.role === "assistant" ? "chat-markdown" : ""
            }`}
          >
            {message.role === "assistant" ? (
              <ReactMarkdown
                remarkPlugins={[remarkGfm, remarkMath]}
                rehypePlugins={[rehypeKatex]}
              >
                {message.content}
              </ReactMarkdown>
            ) : (
              message.content
            )}
          </div>
        ) : isStreamingLast &&
          !message.thinking &&
          !(message.toolCalls?.length) ? (
          <div className="chat-thinking" role="status">
            <span className="chat-thinking-dots" aria-hidden="true">
              <i />
              <i />
              <i />
            </span>
            <span>Generating locally</span>
          </div>
        ) : null}

        {((message.graphConnections?.length ?? 0) > 0 ||
          (message.sources?.length ?? 0) > 0) && (
          <div className="chat-context-details">
            {message.graphConnections && message.graphConnections.length > 0 && (
              <details className="chat-sources chat-graph-details">
                <summary>
                  <Share2 size={13} />
                  Graph connections ({message.graphConnections.length})
                </summary>
                <ChatGraphMiniMap connections={message.graphConnections} />
              </details>
            )}

            {message.sources && message.sources.length > 0 && (
              <details className="chat-sources">
                <summary>
                  <BookOpen size={13} />
                  Used {message.sources.length} local source
                  {message.sources.length === 1 ? "" : "s"}
                </summary>
                {message.sources.map((source, sourceIndex) => {
                  const badge = formatMatchLabel(source.matchType);
                  const preview =
                    source.excerpt.length > 420
                      ? `${source.excerpt.slice(0, 420).trimEnd()}…`
                      : source.excerpt;
                  return (
                    <div className="chat-source" key={`${source.path}-${sourceIndex}`}>
                      <div className="chat-source-header">
                        <button
                          onClick={() => onOpenSource(source.path)}
                          title={`Open ${source.name}`}
                        >
                          [{sourceIndex + 1}] {source.name}
                        </button>
                        {badge && <span className="chat-source-badge">{badge}</span>}
                      </div>
                      {source.heading && (
                        <small className="chat-source-section">
                          Section: {source.heading}
                        </small>
                      )}
                      <small>{source.path}</small>
                      <p>{preview}</p>
                    </div>
                  );
                })}
              </details>
            )}
          </div>
        )}

        {message.role === "assistant" && telemetry && !isStreamingLast && (
          <div className="chat-message-telemetry">{telemetry}</div>
        )}
      </div>
    </article>
    {message.role === "assistant" &&
      !isStreamingLast &&
      (!isSending || Boolean(message.content)) && (
      <div className="chat-message-actions">
        {!isSending && (
          <>
            {message.meta?.cancelled && (
              <button
                className="chat-copy chat-continue-btn"
                onClick={() => onContinue(message.id)}
                title="Continue generating"
                aria-label="Continue generating"
              >
                <Play size={14} />
              </button>
            )}
            <button
              className="chat-copy"
              onClick={() => onRegenerate(message.id)}
              title="Regenerate response"
              aria-label="Regenerate response"
            >
              <RotateCcw size={14} />
            </button>
          </>
        )}
        {message.content && (
          <button
            className="chat-copy"
            onClick={() => onCopy(message)}
            title={copied ? "Copied" : "Copy response"}
            aria-label={copied ? "Response copied" : "Copy response"}
          >
            {copied ? <Check size={14} /> : <Copy size={14} />}
          </button>
        )}
      </div>
    )}
    </div>
  );
});

export default function ChatPage({
  active,
  resetVersion,
  pendingSeed,
}: ChatPageProps) {
  const [models, setModels] = useState<string[]>([]);
  const [selectedModel, setSelectedModel] = useState("");
  const [embeddingModel, setEmbeddingModel] = useState<string | null>(null);
  const [supportsThinking, setSupportsThinking] = useState(false);
  const [supportsTools, setSupportsTools] = useState(false);
  const [enableThinking, setEnableThinking] = useState(false);
  const [enableTools, setEnableTools] = useState(true);
  const [responseMode, setResponseMode] = useState<ResponseMode>("balanced");
  const [strictKb, setStrictKb] = useState(false);
  const [knowledgeBases, setKnowledgeBases] = useState<KnowledgeBase[]>([]);
  const [selectedKnowledgeBaseId, setSelectedKnowledgeBaseId] = useState("");
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [input, setInput] = useState("");
  const [modelError, setModelError] = useState<string | null>(null);
  const [chatError, setChatError] = useState<string | null>(null);
  const [isLoadingModels, setIsLoadingModels] = useState(false);
  const [isLoadingKnowledgeBases, setIsLoadingKnowledgeBases] = useState(false);
  const [activity, setActivity] = useState<ChatActivity>(null);
  const [copiedMessageId, setCopiedMessageId] = useState<number | null>(null);
  const transcript = useRef<HTMLDivElement>(null);
  const textarea = useRef<HTMLTextAreaElement>(null);
  const shouldAutoScroll = useRef(true);
  const requestSequence = useRef(0);
  const activeRequestId = useRef<number | null>(null);
  const messageSequence = useRef(0);
  const pendingContent = useRef("");
  const pendingThinking = useRef("");
  const pendingToolUpdates = useRef<ToolExecutionTrace[]>([]);
  const streamFlushFrame = useRef<number | null>(null);
  const isSending = activity !== null;
  const isOllamaUnreachable =
    modelError?.startsWith("Could not reach Ollama at ") ?? false;

  const clearScheduledFlush = useCallback(() => {
    if (streamFlushFrame.current !== null) {
      window.cancelAnimationFrame(streamFlushFrame.current);
      streamFlushFrame.current = null;
    }
    pendingContent.current = "";
    pendingThinking.current = "";
    pendingToolUpdates.current = [];
  }, []);

  const refreshModels = useCallback(async () => {
    setIsLoadingModels(true);
    setModelError(null);
    try {
      const workspace = await invoke<OllamaWorkspaceInfo>(
        "get_ollama_workspace_info"
      );
      setModels(workspace.chatModels);
      setEmbeddingModel(workspace.embeddingModel);
      setSelectedModel((current) =>
        workspace.chatModels.includes(current)
          ? current
          : workspace.chatModels[0] ?? ""
      );
    } catch (error) {
      setModels([]);
      setSelectedModel("");
      setEmbeddingModel(null);
      setModelError(getErrorMessage(error));
    } finally {
      setIsLoadingModels(false);
    }
  }, []);

  useEffect(() => {
    if (!active) return;

    void refreshModels();
    let cancelled = false;
    setIsLoadingKnowledgeBases(true);
    getKnowledgeBases()
      .then((bases) => {
        if (cancelled) return;
        setKnowledgeBases(bases);
        setSelectedKnowledgeBaseId((current) =>
          bases.some((base) => base.id === current) ? current : ""
        );
      })
      .catch((error: unknown) => {
        if (!cancelled) {
          setChatError(`Could not load knowledge bases: ${getErrorMessage(error)}`);
        }
      })
      .finally(() => {
        if (!cancelled) setIsLoadingKnowledgeBases(false);
      });

    return () => {
      cancelled = true;
    };
  }, [active, refreshModels]);

  useEffect(() => {
    if (!selectedModel || !active) {
      setSupportsThinking(false);
      setSupportsTools(false);
      return;
    }

    let cancelled = false;
    void invoke<OllamaModelCapabilities>("inspect_ollama_model", {
      model: selectedModel,
    })
      .then((capabilities) => {
        if (!cancelled) {
          setSupportsThinking(capabilities.supportsThinking);
          setSupportsTools(capabilities.supportsTools);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setSupportsThinking(false);
          setSupportsTools(false);
        }
      });

    void invoke("warm_ollama_model", { model: selectedModel }).catch(() => undefined);

    return () => {
      cancelled = true;
    };
  }, [selectedModel, active]);

  useEffect(() => {
    if (!pendingSeed) return;
    if (pendingSeed.knowledgeBaseId) {
      setSelectedKnowledgeBaseId(pendingSeed.knowledgeBaseId);
    }
    setInput(pendingSeed.prompt);
    window.setTimeout(() => textarea.current?.focus(), 40);
  }, [pendingSeed]);

  useEffect(() => {
    const runningId = activeRequestId.current;
    if (runningId !== null) {
      void invoke("cancel_ollama_chat", { requestId: runningId }).catch(
        () => undefined
      );
      activeRequestId.current = null;
    }
    clearScheduledFlush();
    requestSequence.current += 1;
    setActivity(null);
    setMessages([]);
    setInput("");
    setChatError(null);
  }, [resetVersion, clearScheduledFlush]);

  useEffect(() => {
    return () => {
      clearScheduledFlush();
    };
  }, [clearScheduledFlush]);

  useEffect(() => {
    const element = transcript.current;
    if (!element || !shouldAutoScroll.current) return;
    element.scrollTo({
      top: element.scrollHeight,
      behavior: activity === "streaming" ? "auto" : "smooth",
    });
  }, [messages, activity]);

  useEffect(() => {
    const element = textarea.current;
    if (!element) return;
    element.style.height = "auto";
    element.style.height = `${Math.min(element.scrollHeight, 180)}px`;
  }, [input]);

  const handleOpenSource = useCallback(async (path: string) => {
    try {
      await invoke("open_indexed_file", { path });
    } catch (error) {
      setChatError(`Could not open source file: ${getErrorMessage(error)}`);
    }
  }, []);

  async function handleOpenOllamaDownload() {
    try {
      await openUrl("https://ollama.com/download");
    } catch (error) {
      setChatError(`Could not open Ollama's download page: ${getErrorMessage(error)}`);
    }
  }

  async function handleStopGeneration() {
    const runningId = activeRequestId.current;
    if (runningId === null) return;
    activeRequestId.current = null;
    if (activity !== "streaming") {
      requestSequence.current += 1;
      clearScheduledFlush();
    }
    setActivity(null);
    try {
      await invoke("cancel_ollama_chat", { requestId: runningId });
    } catch {
      // Request may already be finishing.
    }
  }

  async function runGeneration(
    nextMessages: ChatMessage[],
    questionForRetrieval: string,
    continueTargetId?: number
  ) {
    if (!selectedModel) return;

    clearScheduledFlush();
    const requestId = ++requestSequence.current;
    activeRequestId.current = requestId;
    const priorUserMessages = nextMessages
      .slice(0, -1)
      .filter((message) => message.role === "user")
      .map((message) => message.content);
    shouldAutoScroll.current = true;
    setChatError(null);

    const selectedKnowledgeBase = knowledgeBases.find(
      (base) => base.id === selectedKnowledgeBaseId
    );
    const knowledgeBaseOverview = Boolean(
      selectedKnowledgeBase &&
        !continueTargetId &&
        isKnowledgeBaseOverviewRequest(questionForRetrieval, priorUserMessages)
    );
    setActivity(
      selectedKnowledgeBase && !continueTargetId ? "retrieving" : "preparing"
    );
    let assistantMessageId: number | null = continueTargetId ?? null;
    const existingContinueContent =
      continueTargetId !== undefined
        ? nextMessages.find((m) => m.id === continueTargetId)?.content ?? ""
        : "";
    const existingContinueThinking =
      continueTargetId !== undefined
        ? nextMessages.find((m) => m.id === continueTargetId)?.thinking ?? ""
        : "";

    try {
      const retrieval: RagRetrievalResult | null =
        selectedKnowledgeBase && !continueTargetId
          ? await invoke<RagRetrievalResult>("retrieve_kb_context", {
              knowledgeBaseId: selectedKnowledgeBase.id,
              question: questionForRetrieval,
              priorUserMessages: priorUserMessages.slice(-2),
              overviewRequested: knowledgeBaseOverview,
              embeddingModel,
              responseMode,
            })
          : null;
      if (requestSequence.current !== requestId) return;

      const sources = retrieval?.sources ?? [];
      const currentAssistantMessageId =
        continueTargetId ?? ++messageSequence.current;
      assistantMessageId = currentAssistantMessageId;

      if (continueTargetId !== undefined) {
        setMessages((current) =>
          current.map((message) =>
            message.id === currentAssistantMessageId
              ? {
                  ...message,
                  meta: message.meta
                    ? { ...message.meta, cancelled: false }
                    : undefined,
                }
              : message
          )
        );
      } else {
        setMessages((current) => [
          ...current,
          {
            id: currentAssistantMessageId,
            role: "assistant",
            content: "",
            thinking: "",
            sources,
            graphConnections: retrieval?.graphConnections ?? [],
            meta: retrieval
              ? {
                  retrievalMode: retrieval.retrievalMode,
                  retrievalMs: retrieval.retrievalMs,
                  embeddingModel: retrieval.embeddingModel,
                }
              : undefined,
          },
        ]);
      }
      setActivity("streaming");

      const flushStreamBuffers = () => {
        streamFlushFrame.current = null;
        if (requestSequence.current !== requestId) return;
        const contentChunk = pendingContent.current;
        const thinkingChunk = pendingThinking.current;
        const toolUpdates = pendingToolUpdates.current;
        if (!contentChunk && !thinkingChunk && toolUpdates.length === 0) return;
        pendingContent.current = "";
        pendingThinking.current = "";
        pendingToolUpdates.current = [];

        setMessages((current) =>
          current.map((message) =>
            message.id === currentAssistantMessageId
              ? {
                  ...message,
                  content: message.content + contentChunk,
                  thinking: (message.thinking ?? "") + thinkingChunk,
                  toolCalls:
                    toolUpdates.length > 0
                      ? upsertToolTraces(message.toolCalls, toolUpdates)
                      : message.toolCalls,
                }
              : message
          )
        );
      };

      const channel = new Channel<ChatStreamEvent>();
      channel.onmessage = (chunkEvent) => {
        if (requestSequence.current !== requestId) return;
        if (chunkEvent.kind === "content") {
          pendingContent.current += chunkEvent.text;
        } else if (chunkEvent.kind === "thinking") {
          pendingThinking.current += chunkEvent.text;
        } else {
          pendingToolUpdates.current.push(chunkEvent.call);
        }
        if (streamFlushFrame.current === null) {
          streamFlushFrame.current = window.requestAnimationFrame(flushStreamBuffers);
        }
      };

      const apiMessages =
        continueTargetId !== undefined
          ? [
              ...nextMessages
                .filter((message) => message.content.length > 0)
                .map(({ role, content }) => ({ role, content })),
              {
                role: "user" as const,
                content:
                  "Continue from exactly where you left off without repeating what you already wrote.",
              },
            ].slice(-20)
          : nextMessages
              .filter((message) => message.content.length > 0)
              .map(({ role, content }) => ({ role, content }));

      const response = await invoke<OllamaChatResult>("chat_with_ollama", {
        requestId,
        model: selectedModel,
        messages: apiMessages,
        sources,
        manifest: retrieval?.manifest ?? [],
        graphConnections: retrieval?.graphConnections ?? [],
        totalKbFiles: retrieval?.totalKbFiles ?? null,
        retrievalMode: retrieval?.retrievalMode ?? null,
        knowledgeBaseId: selectedKnowledgeBase?.id ?? null,
        knowledgeBaseName: selectedKnowledgeBase?.name ?? null,
        knowledgeBaseOverview,
        embeddingModel,
        strictKb: Boolean(selectedKnowledgeBase && strictKb),
        enableThinking: supportsThinking ? enableThinking : null,
        enableTools,
        responseMode,
        onEvent: channel,
      });

      clearScheduledFlush();
      if (requestSequence.current !== requestId) return;

      setMessages((current) =>
        current.map((message) =>
          message.id === currentAssistantMessageId
            ? {
                ...message,
                content:
                  continueTargetId !== undefined
                    ? existingContinueContent + response.content
                    : response.content,
                thinking:
                  continueTargetId !== undefined
                    ? existingContinueThinking + response.thinking
                    : response.thinking,
                toolCalls: response.toolCalls,
                sources:
                  continueTargetId !== undefined
                    ? message.sources
                    : response.sources,
                graphConnections:
                  continueTargetId !== undefined
                    ? message.graphConnections
                    : retrieval?.graphConnections ?? [],
                meta: {
                  retrievalMode:
                    continueTargetId !== undefined
                      ? message.meta?.retrievalMode
                      : retrieval?.retrievalMode,
                  retrievalMs:
                    continueTargetId !== undefined
                      ? message.meta?.retrievalMs
                      : retrieval?.retrievalMs,
                  embeddingModel:
                    continueTargetId !== undefined
                      ? message.meta?.embeddingModel
                      : retrieval?.embeddingModel,
                  evalCount: response.evalCount,
                  evalDurationNs: response.evalDurationNs,
                  cancelled: response.cancelled,
                },
              }
            : message
        )
      );
    } catch (error) {
      clearScheduledFlush();
      if (requestSequence.current !== requestId) return;
      setChatError(getErrorMessage(error));
      if (assistantMessageId !== null) {
        setMessages((current) =>
          current.filter(
            (message) =>
              message.id !== assistantMessageId ||
              message.content.length > 0 ||
              (message.thinking?.length ?? 0) > 0 ||
              (message.toolCalls?.length ?? 0) > 0
          )
        );
      }
    } finally {
      if (activeRequestId.current === requestId) {
        activeRequestId.current = null;
      }
      if (requestSequence.current === requestId) {
        setActivity(null);
      }
    }
  }

  async function handleSend(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const question = input.trim();
    if (!question || !selectedModel || isSending) return;

    const userMessageId = ++messageSequence.current;
    const nextMessages = [
      ...messages,
      { id: userMessageId, role: "user" as const, content: question },
    ].slice(-20);
    setMessages(nextMessages);
    setInput("");
    await runGeneration(nextMessages, question);
  }

  const handleRegenerate = useCallback(
    async (messageId: number) => {
      if (!selectedModel || isSending) return;
      const targetIndex = messages.findIndex((m) => m.id === messageId);
      if (targetIndex === -1) return;
      let userIndex = targetIndex - 1;
      while (userIndex >= 0 && messages[userIndex].role !== "user") {
        userIndex -= 1;
      }
      if (userIndex < 0) return;
      const nextMessages = messages.slice(0, userIndex + 1).slice(-20);
      setMessages(nextMessages);
      await runGeneration(nextMessages, messages[userIndex].content);
    },
    [messages, selectedModel, isSending]
  );

  const handleContinue = useCallback(
    async (messageId: number) => {
      if (!selectedModel || isSending) return;
      const targetIndex = messages.findIndex((m) => m.id === messageId);
      if (targetIndex === -1) return;
      const nextMessages = messages.slice(0, targetIndex + 1).slice(-20);
      await runGeneration(nextMessages, "", messageId);
    },
    [messages, selectedModel, isSending]
  );

  const handleCopy = useCallback(async (message: ChatMessage) => {
    try {
      await navigator.clipboard.writeText(message.content);
      setCopiedMessageId(message.id);
      window.setTimeout(
        () =>
          setCopiedMessageId((current) =>
            current === message.id ? null : current
          ),
        1400
      );
    } catch (error) {
      setChatError(`Could not copy response: ${getErrorMessage(error)}`);
    }
  }, []);

  const suggestions = selectedKnowledgeBaseId
    ? [
        "Summarize this knowledge base",
        "What are the most important takeaways?",
        "Find connections across these sources",
      ]
    : [
        "Explain a difficult topic simply",
        "Help me plan my next project",
        "Give me a concise study plan",
      ];

  return (
    <section className="chat-workspace" hidden={!active}>
      <header className="chat-toolbar">
        <div className="chat-toolbar-controls">
          <div
            className="chat-local-status"
            data-ready={!isLoadingModels && !modelError}
          >
            <span className="chat-status-dot" />
            <Cpu size={14} />
            <span>
              {isLoadingModels
                ? "Connecting"
                : models.length > 0
                ? "Ollama ready"
                : modelError
                ? "Ollama offline"
                : "No model installed"}
            </span>
          </div>

          <label className="chat-select">
            <span className="sr-only">Local AI model</span>
            <select
              aria-label="Local AI model"
              disabled={models.length === 0 || isLoadingModels}
              onChange={(event) => setSelectedModel(event.target.value)}
              value={selectedModel}
            >
              {models.length === 0 ? (
                <option value="">
                  {isLoadingModels ? "Loading models..." : "No local models"}
                </option>
              ) : (
                models.map((model) => (
                  <option key={model} value={model}>
                    {model}
                  </option>
                ))
              )}
            </select>
          </label>

          <label className="chat-select chat-knowledge-select">
            <span className="sr-only">Knowledge base context</span>
            <select
              aria-label="Knowledge base context"
              disabled={isLoadingKnowledgeBases}
              onChange={(event) => setSelectedKnowledgeBaseId(event.target.value)}
              value={selectedKnowledgeBaseId}
            >
              <option value="">General chat · no sources</option>
              {knowledgeBases.map((base) => (
                <option key={base.id} value={base.id}>
                  {base.name} · {base.fileCount} source
                  {base.fileCount === 1 ? "" : "s"}
                </option>
              ))}
            </select>
          </label>

          <label className="chat-mode-select" title="Speed vs context depth">
            <Zap size={12} />
            <span className="sr-only">Response mode</span>
            <select
              aria-label="Response mode"
              value={responseMode}
              onChange={(event) =>
                setResponseMode(event.target.value as ResponseMode)
              }
            >
              <option value="fast">Fast</option>
              <option value="balanced">Balanced</option>
              <option value="deep">Deep</option>
            </select>
          </label>

          <button
            type="button"
            className={`chat-pill-toggle ${enableTools ? "active" : ""}`}
            aria-pressed={enableTools}
            onClick={() => setEnableTools((current) => !current)}
            title={
              !enableTools
                ? "Tool calling is off (click to enable exact math calculator, unit converter, date/time, and KB search)"
                : supportsTools
                ? "Native tool calling active: exact math calculator, unit converter, date/time, and KB search"
                : "Tool calling active (prompt-assisted for this model): exact math calculator, unit converter, date/time, and KB search"
            }
          >
            <Wrench size={13} />
            <span>Tools</span>
          </button>

          {supportsThinking && (
            <button
              type="button"
              className={`chat-pill-toggle ${enableThinking ? "active" : ""}`}
              aria-pressed={enableThinking}
              onClick={() => setEnableThinking((current) => !current)}
              title={
                enableThinking
                  ? "Step-by-step thinking is enabled (slower, deeper reasoning)"
                  : "Thinking is off for faster answers (click to enable)"
              }
            >
              <Brain size={13} />
              <span>Think</span>
            </button>
          )}

          {selectedKnowledgeBaseId && (
            <button
              type="button"
              className={`chat-pill-toggle ${strictKb ? "active" : ""}`}
              aria-pressed={strictKb}
              onClick={() => setStrictKb((current) => !current)}
              title={
                strictKb
                  ? "Strict KB mode: answers only from your knowledge base"
                  : "KB-First mode: prioritizes your knowledge base, clearly labels general context"
              }
            >
              <ShieldCheck size={13} />
              <span>Strict KB</span>
            </button>
          )}

          <button
            className="icon-button chat-refresh"
            disabled={isLoadingModels}
            onClick={() => void refreshModels()}
            title="Refresh local models"
            aria-label="Refresh local models"
          >
            <RefreshCw
              className={isLoadingModels ? "is-spinning" : ""}
              size={15}
            />
          </button>
        </div>

        {/* {selectedKnowledgeBaseId && (
          <div className="chat-rag-bar">
            <span>
              {strictKb
                ? "Strict Knowledge Base grounding"
                : "Knowledge Base first grounding"}
            </span>
            <span className="chat-rag-engine">
              {embeddingModel
                ? `Hybrid search (BM25 + ${embeddingModel})`
                : "Lexical search (BM25+ · pull nomic-embed-text for semantic vectors)"}
            </span>
          </div>
        )} */}
      </header>

      {modelError &&
        (isOllamaUnreachable ? (
          <div className="chat-notice chat-error ollama-help" role="alert">
            <strong>Ollama isn’t reachable right now</strong>
            <p>
              ORBIT’s file search and knowledge bases still work offline. Local
              chat needs the separate Ollama service running on this computer.
            </p>
            <ol>
              <li>Open the Ollama app, or install it if it isn’t installed.</li>
              <li>
                If it’s installed but still unavailable, run{" "}
                <code>ollama serve</code> in a terminal.
              </li>
              <li>
                Select <strong>Try again</strong>. If no models appear, install
                one with <code>ollama pull qwen3:8b</code>.
              </li>
            </ol>
            <div className="ollama-help-actions">
              <button
                className="ollama-help-button"
                disabled={isLoadingModels}
                onClick={() => void refreshModels()}
                type="button"
              >
                <RefreshCw
                  className={isLoadingModels ? "is-spinning" : ""}
                  size={14}
                />
                Try again
              </button>
              <button
                className="ollama-help-link"
                onClick={() => void handleOpenOllamaDownload()}
                type="button"
              >
                Download Ollama <ExternalLink size={13} />
              </button>
            </div>
            <details>
              <summary>Technical details</summary>
              <code>{modelError}</code>
            </details>
          </div>
        ) : (
          <p className="chat-notice chat-error" role="alert">
            {modelError}
            <button
              className="chat-inline-retry"
              disabled={isLoadingModels}
              onClick={() => void refreshModels()}
              type="button"
            >
              Try again
            </button>
          </p>
        ))}
      {!modelError && !isLoadingModels && models.length === 0 && (
        <p className="chat-notice">
          Install and start Ollama, then download a model once (for example with{" "}
          <code>ollama pull &lt;model-name&gt;</code>). After that, ORBIT sends
          prompts only to Ollama on this computer.
        </p>
      )}
      {chatError && (
        <p className="chat-notice chat-error" role="alert">
          {chatError}
        </p>
      )}

      <div
        className="chat-transcript"
        ref={transcript}
        onWheel={(event) => {
          if (event.deltaY < 0) {
            shouldAutoScroll.current = false;
          }
        }}
        onScroll={(event) => {
          const element = event.currentTarget;
          shouldAutoScroll.current =
            element.scrollHeight - element.scrollTop - element.clientHeight < 32;
        }}
        aria-label="Conversation"
        aria-live="off"
      >
        {messages.length === 0 ? (
          <div className="chat-welcome">
            <div className="chat-welcome-icon">
              <Sparkles size={24} />
            </div>
            <span className="chat-eyebrow">YOUR PRIVATE AI WORKSPACE</span>
            <h2>What would you like to work on?</h2>
            <p>
              Ask your local model anything, or select a knowledge base above
              to ground answers in your own files first.
            </p>
            <div className="chat-suggestions">
              {suggestions.map((suggestion) => (
                <button
                  key={suggestion}
                  onClick={() => {
                    setInput(suggestion);
                    textarea.current?.focus();
                  }}
                  type="button"
                >
                  {suggestion}
                </button>
              ))}
            </div>
          </div>
        ) : (
          messages.map((message, index) => (
            <ChatMessageItem
              key={message.id}
              message={message}
              isStreamingLast={
                activity === "streaming" && index === messages.length - 1
              }
              isSending={isSending}
              copied={copiedMessageId === message.id}
              onCopy={(target) => void handleCopy(target)}
              onRegenerate={(id) => void handleRegenerate(id)}
              onContinue={(id) => void handleContinue(id)}
              onOpenSource={(path) => void handleOpenSource(path)}
            />
          ))
        )}
        {(activity === "preparing" || activity === "retrieving") && (
          <div className="chat-activity" role="status">
            <span className="chat-thinking-dots" aria-hidden="true">
              <i />
              <i />
              <i />
            </span>
            {activity === "retrieving"
              ? "Searching your selected knowledge base..."
              : "Preparing your local model..."}
          </div>
        )}
      </div>

      <span className="sr-only" role="status" aria-live="polite">
        {activity === "retrieving"
          ? "Searching selected knowledge base"
          : activity === "preparing"
          ? "Preparing local model"
          : activity === "streaming"
          ? "ORBIT is generating a response"
          : ""}
      </span>

      <form
        className="chat-composer"
        onSubmit={(event) => void handleSend(event)}
      >
        <textarea
          ref={textarea}
          aria-label="Message"
          disabled={!selectedModel || isSending}
          maxLength={10_000}
          onChange={(event) => setInput(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey) {
              event.preventDefault();
              event.currentTarget.form?.requestSubmit();
            }
          }}
          placeholder={
            selectedModel
              ? selectedKnowledgeBaseId
                ? "Ask about your knowledge base..."
                : "Message your local model..."
              : "Start Ollama and select a local model to chat..."
          }
          rows={2}
          value={input}
        />
        <div className="chat-composer-footer">
          <span>
            {input.length > 8_000
              ? `${input.length.toLocaleString()} / 10,000`
              : "Shift + Enter for a new line"}
          </span>
          {isSending ? (
            <button
              className="send-button stop-button"
              onClick={() => void handleStopGeneration()}
              title="Stop generation"
              aria-label="Stop generation"
              type="button"
            >
              <Square size={14} fill="currentColor" />
            </button>
          ) : (
            <button
              className="send-button"
              disabled={!input.trim() || !selectedModel}
              title="Send message"
              aria-label="Send message"
              type="submit"
            >
              <ArrowUp size={18} />
            </button>
          )}
        </div>
      </form>

      <p className="chat-privacy-note">
        <span className="privacy-lock" />
        Private by design · Prompts stay on this device
      </p>
    </section>
  );
}
