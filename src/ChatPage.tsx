import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type FormEvent,
} from "react";
import {
  Bot,
  ArrowUp,
  BookOpen,
  Check,
  Copy,
  Cpu,
  ExternalLink,
  LoaderCircle,
  RefreshCw,
  Sparkles,
  UserRound,
} from "lucide-react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  getKnowledgeBaseOverviewContext,
  getKnowledgeBases,
  searchKnowledgeBaseContext,
  type KnowledgeBase,
  type KnowledgeBaseContextSource,
} from "./lib/database";
import { isKnowledgeBaseOverviewRequest } from "./lib/chatIntent";

type ChatPageProps = {
  active: boolean;
  resetVersion: number;
};

type ChatMessage = {
  id: number;
  role: "user" | "assistant";
  content: string;
  sources?: KnowledgeBaseContextSource[];
};

type OllamaChatResult = {
  content: string;
  sources: KnowledgeBaseContextSource[];
};

type ChatActivity = "preparing" | "retrieving" | "streaming" | null;

function getErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export default function ChatPage({ active, resetVersion }: ChatPageProps) {
  const [models, setModels] = useState<string[]>([]);
  const [selectedModel, setSelectedModel] = useState("");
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
  const messageSequence = useRef(0);
  const isSending = activity !== null;
  const isOllamaUnreachable =
    modelError?.startsWith("Could not reach Ollama at ") ?? false;

  const refreshModels = useCallback(async () => {
    setIsLoadingModels(true);
    setModelError(null);
    try {
      const availableModels = await invoke<string[]>("list_ollama_models");
      setModels(availableModels);
      setSelectedModel((current) =>
        availableModels.includes(current) ? current : availableModels[0] ?? ""
      );
    } catch (error) {
      setModels([]);
      setSelectedModel("");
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
        if (!cancelled) setChatError(`Could not load knowledge bases: ${getErrorMessage(error)}`);
      })
      .finally(() => {
        if (!cancelled) setIsLoadingKnowledgeBases(false);
      });

    return () => {
      cancelled = true;
    };
  }, [active, refreshModels]);

  useEffect(() => {
    requestSequence.current += 1;
    setActivity(null);
    setMessages([]);
    setInput("");
    setChatError(null);
  }, [resetVersion]);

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

  async function handleOpenSource(path: string) {
    try {
      await invoke("open_indexed_file", { path });
    } catch (error) {
      setChatError(`Could not open source file: ${getErrorMessage(error)}`);
    }
  }

  async function handleOpenOllamaDownload() {
    try {
      await openUrl("https://ollama.com/download");
    } catch (error) {
      setChatError(`Could not open Ollama's download page: ${getErrorMessage(error)}`);
    }
  }

  async function handleSend(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const question = input.trim();
    if (!question || !selectedModel || isSending) return;

    const requestId = ++requestSequence.current;
    const userMessageId = ++messageSequence.current;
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
        isKnowledgeBaseOverviewRequest(
          question,
          messages
            .filter((message) => message.role === "user")
            .map((message) => message.content)
        )
    );
    setActivity(selectedKnowledgeBase ? "retrieving" : "preparing");
    let assistantMessageId: number | null = null;

    try {
      const sources = selectedKnowledgeBase
        ? knowledgeBaseOverview
          ? await getKnowledgeBaseOverviewContext(selectedKnowledgeBase.id)
          : await searchKnowledgeBaseContext(selectedKnowledgeBase.id, question, 5)
        : [];
      if (requestSequence.current !== requestId) return;

      const currentAssistantMessageId = ++messageSequence.current;
      assistantMessageId = currentAssistantMessageId;
      setMessages((current) => [
        ...current,
        {
          id: currentAssistantMessageId,
          role: "assistant",
          content: "",
          sources,
        },
      ]);
      setActivity("streaming");

      const channel = new Channel<string>();
      channel.onmessage = (token) => {
        if (requestSequence.current !== requestId) return;
        setMessages((current) =>
          current.map((message) =>
            message.id === currentAssistantMessageId
              ? { ...message, content: message.content + token }
              : message
          )
        );
      };

      const response = await invoke<OllamaChatResult>(
        "chat_with_ollama",
        {
          model: selectedModel,
          messages: nextMessages.map(({ role, content }) => ({ role, content })),
          sources,
          knowledgeBaseName: selectedKnowledgeBase?.name ?? null,
          knowledgeBaseOverview,
          onChunk: channel,
        }
      );
      if (requestSequence.current !== requestId) return;
      setMessages((current) =>
        current.map((message) =>
          message.id === currentAssistantMessageId
            ? {
                ...message,
                content: response.content,
                sources: response.sources,
              }
            : message
        )
      );
    } catch (error) {
      if (requestSequence.current !== requestId) return;
      setChatError(getErrorMessage(error));
      if (assistantMessageId !== null) {
        setMessages((current) =>
          current.filter(
            (message) =>
              message.id !== assistantMessageId || message.content.length > 0
          )
        );
      }
    } finally {
      if (requestSequence.current === requestId) setActivity(null);
    }
  }

  async function handleCopy(message: ChatMessage) {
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
  }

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
              to explore your own files.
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
            <article
              className={`chat-message ${message.role}`}
              key={message.id}
            >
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
                  {message.role === "assistant" &&
                    activity === "streaming" &&
                    index === messages.length - 1 && (
                      <span className="chat-streaming-label">
                        <i />
                        Streaming
                      </span>
                    )}
                  {message.role === "assistant" && message.content && (
                    <button
                      className="chat-copy"
                      onClick={() => void handleCopy(message)}
                      title={
                        copiedMessageId === message.id
                          ? "Copied"
                          : "Copy response"
                      }
                      aria-label={
                        copiedMessageId === message.id
                          ? "Response copied"
                          : "Copy response"
                      }
                    >
                      {copiedMessageId === message.id ? (
                        <Check size={14} />
                      ) : (
                        <Copy size={14} />
                      )}
                    </button>
                  )}
                </div>
                {message.content ? (
                  <div
                    className={`chat-message-text ${
                      message.role === "assistant" ? "chat-markdown" : ""
                    }`}
                  >
                    {message.role === "assistant" ? (
                      <ReactMarkdown remarkPlugins={[remarkGfm]}>
                        {message.content}
                      </ReactMarkdown>
                    ) : (
                      message.content
                    )}
                  </div>
                ) : (
                  <div className="chat-thinking" role="status">
                    <span className="chat-thinking-dots" aria-hidden="true">
                      <i />
                      <i />
                      <i />
                    </span>
                    <span>Generating locally</span>
                  </div>
                )}
                {message.sources && message.sources.length > 0 && (
                  <details className="chat-sources">
                    <summary>
                      <BookOpen size={13} />
                      Used {message.sources.length} local source
                      {message.sources.length === 1 ? "" : "s"}
                    </summary>
                    {message.sources.map((source, sourceIndex) => (
                      <div className="chat-source" key={source.path}>
                        <button
                          onClick={() => void handleOpenSource(source.path)}
                          title={`Open ${source.name}`}
                        >
                          [{sourceIndex + 1}] {source.name}
                        </button>
                        <small>{source.path}</small>
                        <p>{source.excerpt}</p>
                      </div>
                    ))}
                  </details>
                )}
              </div>
            </article>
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
              ? "Searching your selected sources..."
              : "Preparing your local model..."}
          </div>
        )}
      </div>

      <span className="sr-only" role="status" aria-live="polite">
        {activity === "retrieving"
          ? "Searching selected sources"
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
              ? "Message your local model..."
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
          <button
            className="send-button"
            disabled={!input.trim() || !selectedModel || isSending}
            title={isSending ? "Generating response..." : "Send message"}
            aria-label={isSending ? "Generating response" : "Send message"}
            type="submit"
          >
            {isSending ? (
              <LoaderCircle className="is-spinning" size={17} />
            ) : (
              <ArrowUp size={18} />
            )}
          </button>
        </div>
      </form>

      <p className="chat-privacy-note">
        <span className="privacy-lock" />
        Private by design · Prompts stay on this device
      </p>
    </section>
  );
}
