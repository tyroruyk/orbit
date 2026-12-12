import { memo, useCallback, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  AlertCircle,
  Brain,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  RotateCcw,
} from "lucide-react";
import AgentCodeBlock from "../../components/AgentCodeBlock";
import { formatModelLabel, formatModelTitle } from "../../lib/modelLabel";
import type { ChatMessage, ToolExecutionTrace } from "../../lib/types";

type ToolCallCardProps = {
  trace: ToolExecutionTrace;
};

const ToolCallCard = memo(function ToolCallCard({ trace }: ToolCallCardProps) {
  const [expanded, setExpanded] = useState(false);

  const isRunning =
    trace.status === "running" || trace.status === "awaiting_approval";
  const isError =
    trace.status === "error" ||
    trace.status === "rejected" ||
    trace.status === "denied";

  return (
    <div
      className={`tool-card ${isError ? "tool-card-error" : ""} ${
        isRunning ? "tool-card-running" : ""
      }`}
    >
      <button
        type="button"
        className="tool-card-header"
        onClick={() => setExpanded((v) => !v)}
        aria-expanded={expanded}
      >
        <span
          className={`tool-dot ${
            isRunning ? "dot-running" : isError ? "dot-error" : "dot-ok"
          }`}
        />
        <span className="tool-card-name">{trace.name}</span>
        <span className="tool-card-summary">{trace.summary}</span>
        {trace.durationMs != null && (
          <span className="tool-card-duration">
            {trace.durationMs < 1000
              ? `${trace.durationMs}ms`
              : `${(trace.durationMs / 1000).toFixed(1)}s`}
          </span>
        )}
        <span className="tool-card-chevron">
          {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        </span>
      </button>

      {expanded && (
        <div className="tool-card-body">
          {trace.arguments && Object.keys(trace.arguments).length > 0 && (
            <div className="tool-card-section">
              <div className="tool-card-label">Input</div>
              <pre>{JSON.stringify(trace.arguments, null, 2)}</pre>
            </div>
          )}
          {trace.result && (
            <div className="tool-card-section">
              <div className="tool-card-label">Output</div>
              <pre>{trace.result}</pre>
            </div>
          )}
          {trace.error && (
            <div className="tool-card-section tool-card-section-error">
              <div className="tool-card-label">Error</div>
              <pre>{trace.error}</pre>
            </div>
          )}
        </div>
      )}
    </div>
  );
});

const MARKDOWN_PLUGINS = [remarkGfm];

const MARKDOWN_COMPONENTS = {
  code({
    className,
    children,
    ...props
  }: React.ComponentPropsWithoutRef<"code">) {
    const isBlock = Boolean(className) || String(children).includes("\n");
    if (isBlock) {
      return (
        <AgentCodeBlock className={className} {...props}>
          {children}
        </AgentCodeBlock>
      );
    }
    return (
      <code className="inline-code" {...props}>
        {children}
      </code>
    );
  },
};

/** Isolated memoized Markdown body so streaming thinking tokens never re-parse Markdown. */
const MarkdownBody = memo(function MarkdownBody({
  content,
}: {
  content: string;
}) {
  return (
    <div className="msg-markdown">
      <ReactMarkdown
        remarkPlugins={MARKDOWN_PLUGINS}
        components={MARKDOWN_COMPONENTS}
      >
        {content}
      </ReactMarkdown>
    </div>
  );
});

/** Isolated thinking disclosure; avoids mounting growing <pre> DOM when collapsed. */
const ThinkingBlock = memo(function ThinkingBlock({
  thinking,
  isActivelyThinking,
}: {
  thinking: string;
  isActivelyThinking: boolean;
}) {
  const [open, setOpen] = useState(false);

  return (
    <div className="thinking-block">
      <button
        type="button"
        className="thinking-toggle"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
      >
        {isActivelyThinking ? (
          <span className="thinking-live-dot" aria-hidden="true" />
        ) : (
          <Brain size={12} />
        )}
        <span>{isActivelyThinking ? "Thinking..." : "Thought process"}</span>
        {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
      </button>
      {open && <pre className="thinking-content">{thinking}</pre>}
    </div>
  );
});

type MessageItemProps = {
  message: ChatMessage;
  isStreaming?: boolean;
  canUndo?: boolean;
  onRequestUndo?: (message: ChatMessage) => void;
  /**
   * Whether the row settles in when it appears.
   *
   * Off by default: a message that is part of a transcript the user just
   * opened is history, not news, and it should be already there when they
   * look at it. Only the live reply opts in.
   */
  animate?: boolean;
  /**
   * The model of the session the message belongs to.
   *
   * Used when the message itself does not name one. The model column was
   * added after the first conversations were written, so the older answers
   * carry no model of their own — but the session they belong to records
   * one, and it is the model that conversation was had with.
   */
  sessionModel?: string | null;
};

const MessageItem = memo(function MessageItem({
  message,
  isStreaming = false,
  canUndo = false,
  onRequestUndo,
  animate = false,
  sessionModel = null,
}: MessageItemProps) {
  const [copied, setCopied] = useState(false);

  const handleCopy = useCallback(async () => {
    try {
      await navigator.clipboard.writeText(message.content);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch {
      // Clipboard unavailable.
    }
  }, [message.content]);

  if (message.role === "system") {
    return (
      <div
        className={`msg-item-wrap msg-system ${animate ? "msg-animate" : ""}`}
        role="status"
      >
        <ReactMarkdown remarkPlugins={MARKDOWN_PLUGINS}>
          {message.content}
        </ReactMarkdown>
      </div>
    );
  }

  if (message.role === "user") {
    return (
      <div className={`msg-item-wrap msg-row-user ${animate ? "msg-animate" : ""}`}>
        <div className="msg-user-col">
          <div className="msg-user-bubble">
            {message.images && message.images.length > 0 && (
              <div className="msg-user-images">
                {message.images.map((src, idx) => (
                  <img
                    key={idx}
                    src={src}
                    alt={`Attachment ${idx + 1}`}
                    className="msg-user-thumb"
                  />
                ))}
              </div>
            )}
            <div className="msg-user-text">{message.content}</div>
          </div>

          <div className="msg-user-actions">
            <button
              type="button"
              className="msg-action-btn"
              onClick={() => void handleCopy()}
              title="Copy question"
              aria-label="Copy question"
            >
              {copied ? <Check size={12} /> : <Copy size={12} />}
              <span>{copied ? "Copied" : "Copy"}</span>
            </button>

            {onRequestUndo && (
              <button
                type="button"
                className="msg-action-btn"
                disabled={!canUndo}
                onClick={() => onRequestUndo(message)}
                title="Undo from this message and revert file edits"
                aria-label="Undo from this message"
              >
                <RotateCcw size={12} />
                <span>Undo</span>
              </button>
            )}
          </div>
        </div>
      </div>
    );
  }

  const hasThinking = Boolean(message.thinking && message.thinking.length > 0);
  const hasContent = Boolean(message.content && message.content.length > 0);
  const isActivelyThinking = isStreaming && !hasContent;
  // A message names the model that wrote it. Older messages do not — the
  // column was added after the first conversations were written — so they
  // fall back to the model of the session they belong to, which is the model
  // that conversation was had with.
  const model = message.model ?? sessionModel;
  const modelLabel = formatModelLabel(model);

  return (
    <div
      className={`msg-item-wrap msg-row-assistant ${
        message.isError ? "msg-error" : ""
      } ${animate ? "msg-animate" : ""}`}
    >
      <div className="msg-assistant-head">
        <span className="msg-assistant-avatar" aria-hidden="true">
          <img src="/orbit-icon.svg" alt="" className="brand-icon-img" />
        </span>
        <span className="msg-assistant-name">ORBIT</span>
      </div>

      {hasThinking && (
        <ThinkingBlock
          thinking={message.thinking!}
          isActivelyThinking={isActivelyThinking}
        />
      )}

      {message.toolCalls && message.toolCalls.length > 0 && (
        <div className="tool-calls-stack">
          {message.toolCalls.map((trace) => (
            <ToolCallCard key={trace.id} trace={trace} />
          ))}
        </div>
      )}

      {message.isError ? (
        <div className="msg-error-box" role="alert">
          <AlertCircle size={15} />
          <span>{message.content}</span>
        </div>
      ) : hasContent ? (
        <MarkdownBody content={message.content} />
      ) : isStreaming && !hasThinking ? (
        <div className="msg-streaming-cursor">
          <span className="thinking-live-dot" aria-hidden="true" />
          <span>Thinking...</span>
        </div>
      ) : null}

      {hasContent && (
        <div className="msg-assistant-actions">
          <button
            type="button"
            className="msg-action-btn"
            onClick={() => void handleCopy()}
            title="Copy answer"
            aria-label="Copy answer"
          >
            {copied ? <Check size={12} /> : <Copy size={12} />}
            <span>{copied ? "Copied" : "Copy"}</span>
          </button>

          {modelLabel && (
            <span className="msg-model-badge" title={formatModelTitle(model)}>
              {modelLabel}
            </span>
          )}
        </div>
      )}
    </div>
  );
});

export default MessageItem;
