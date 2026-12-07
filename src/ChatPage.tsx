import {
  memo,
  useCallback,
  useEffect,
  useRef,
  useState,
  type FormEvent,
} from "react";
import {
  ArrowUp,
  BookOpen,
  Bot,
  Brain,
  Check,
  Copy,
  Cpu,
  ExternalLink,
  RefreshCw,
  Share2,
  ShieldCheck,
  Sparkles,
  Square,
  UserRound,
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

type ChatMessage = {
  id: number;
  role: "user" | "assistant";
  content: string;
  thinking?: string;
  sources?: KnowledgeBaseContextSource[];
  graphConnections?: string[];
  meta?: ChatMessageMeta;
};

type ChatStreamEvent =
  | { kind: "content"; text: string }
  | { kind: "thinking"; text: string };

type OllamaWorkspaceInfo = {
  chatModels: string[];
  allModels: string[];
  embeddingModel: string | null;
};

type OllamaModelCapabilities = {
  supportsThinking: boolean;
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
  sources: KnowledgeBaseContextSource[];
  cancelled: boolean;
  evalCount: number | null;
  evalDurationNs: number | null;
  promptEvalCount: number | null;
  totalDurationNs: number | null;
};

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
  sourceCount = 0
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
  copied: boolean;
  onCopy: (message: ChatMessage) => void;
  onOpenSource: (path: string) => void;
};

const ChatMessageItem = memo(function ChatMessageItem({
  message,
  isStreamingLast,
  copied,
  onCopy,
  onOpenSource,
}: ChatMessageItemProps) {
  const telemetry = formatMessageTelemetry(
    message.meta,
    message.sources?.length ?? 0
  );

  return (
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
              {message.thinking && !message.content ? "Reasoning" : "Streaming"}
            </span>
          )}
          {message.role === "assistant" && message.content && (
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
        ) : !message.thinking ? (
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
  const [enableThinking, setEnableThinking] = useState(false);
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
      return;
    }

    let cancelled = false;
    void invoke<OllamaModelCapabilities>("inspect_ollama_model", {
      model: selectedModel,
    })
      .then((capabilities) => {
        if (!cancelled) {
          setSupportsThinking(capabilities.supportsThinking);
        }
      })
      .catch(() => {
        if (!cancelled) setSupportsThinking(false);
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
    try {
      await invoke("cancel_ollama_chat", { requestId: runningId });
    } catch {
      // Request may already be finishing.
    }
  }

  async function handleSend(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const question = input.trim();
    if (!question || !selectedModel || isSending) return;

    clearScheduledFlush();
    const requestId = ++requestSequence.current;
    activeRequestId.current = requestId;
    const userMessageId = ++messageSequence.current;
    const priorUserMessages = messages
      .filter((message) => message.role === "user")
      .map((message) => message.content);
    const nextMessages = [
      ...messages,
      { id: userMessageId, role: "user" as const, content: question },
    ].slice(-20);
    shouldAutoScroll.current = true;
    setMessages(nextMessages);
    setInput("");
    setChatError(null);

    const selectedKnowledgeBase = knowledgeBases.find(
      (base) => base.id === selectedKnowledgeBaseId
    );
    const knowledgeBaseOverview = Boolean(
      selectedKnowledgeBase &&
        isKnowledgeBaseOverviewRequest(question, priorUserMessages)
    );
    setActivity(selectedKnowledgeBase ? "retrieving" : "preparing");
    let assistantMessageId: number | null = null;

    try {
      const retrieval: RagRetrievalResult | null = selectedKnowledgeBase
        ? await invoke<RagRetrievalResult>("retrieve_kb_context", {
            knowledgeBaseId: selectedKnowledgeBase.id,
            question,
            priorUserMessages: priorUserMessages.slice(-2),
            overviewRequested: knowledgeBaseOverview,
            embeddingModel,
            responseMode,
          })
        : null;
      if (requestSequence.current !== requestId) return;

      const sources = retrieval?.sources ?? [];
      const currentAssistantMessageId = ++messageSequence.current;
      assistantMessageId = currentAssistantMessageId;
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
      setActivity("streaming");

      const flushStreamBuffers = () => {
        streamFlushFrame.current = null;
        if (requestSequence.current !== requestId) return;
        const contentChunk = pendingContent.current;
        const thinkingChunk = pendingThinking.current;
        if (!contentChunk && !thinkingChunk) return;
        pendingContent.current = "";
        pendingThinking.current = "";

        setMessages((current) =>
          current.map((message) =>
            message.id === currentAssistantMessageId
              ? {
                  ...message,
                  content: message.content + contentChunk,
                  thinking: (message.thinking ?? "") + thinkingChunk,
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
        } else {
          pendingThinking.current += chunkEvent.text;
        }
        if (streamFlushFrame.current === null) {
          streamFlushFrame.current = window.requestAnimationFrame(flushStreamBuffers);
        }
      };

      const response = await invoke<OllamaChatResult>("chat_with_ollama", {
        requestId,
        model: selectedModel,
        messages: nextMessages.map(({ role, content }) => ({ role, content })),
        sources,
        manifest: retrieval?.manifest ?? [],
        graphConnections: retrieval?.graphConnections ?? [],
        totalKbFiles: retrieval?.totalKbFiles ?? null,
        retrievalMode: retrieval?.retrievalMode ?? null,
        knowledgeBaseName: selectedKnowledgeBase?.name ?? null,
        knowledgeBaseOverview,
        strictKb: Boolean(selectedKnowledgeBase && strictKb),
        enableThinking: supportsThinking ? enableThinking : null,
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
                content: response.content,
                thinking: response.thinking,
                sources: response.sources,
                graphConnections: retrieval?.graphConnections ?? [],
                meta: {
                  retrievalMode: retrieval?.retrievalMode,
                  retrievalMs: retrieval?.retrievalMs,
                  embeddingModel: retrieval?.embeddingModel,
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
              (message.thinking?.length ?? 0) > 0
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
        onScroll={(event) => {
          const element = event.currentTarget;
          shouldAutoScroll.current =
            element.scrollHeight - element.scrollTop - element.clientHeight < 120;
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
              copied={copiedMessageId === message.id}
              onCopy={(target) => void handleCopy(target)}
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
