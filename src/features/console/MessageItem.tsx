import { memo, useCallback, useEffect, useMemo, useState } from "react";
import ReactMarkdown from "react-markdown";
import rehypeKatex from "rehype-katex";
import rehypeRaw from "rehype-raw";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import "katex/dist/katex.min.css";
import {
  AlertCircle,
  BookOpen,
  Brain,
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  FileCode,
  FileDiff,
  FileText,
  GitBranch,
  Globe,
  Image as ImageIcon,
  Layers,
  Loader2,
  Play,
  RotateCcw,
} from "lucide-react";
import AgentCodeBlock from "../../components/AgentCodeBlock";
import {
  artifactKindLabel,
  extractArtifacts,
  type ArtifactItem,
  type ArtifactKind,
} from "../../lib/artifacts";
import {
  collectFileEdits,
  hasRoundLimitNotice,
  type FileEditSummary,
} from "../../lib/diff";
import { formatModelLabel, formatModelTitle } from "../../lib/modelLabel";
import { parseSkillInvocations } from "../../lib/skills";
import type {
  ChatMessage,
  SkillInfo,
  SubagentLane,
  ToolExecutionTrace,
} from "../../lib/types";

type ParsedUserFile = { name: string; stem: string; ext: string; truncated: boolean };

function splitFileName(name: string): { stem: string; ext: string } {
  const dot = name.lastIndexOf(".");
  if (dot > 0 && dot < name.length - 1) {
    return { stem: name.slice(0, dot), ext: name.slice(dot) };
  }
  return { stem: name, ext: "" };
}

export function parseUserAttachments(content: string): {
  prompt: string;
  files: ParsedUserFile[];
} {
  const files: ParsedUserFile[] = [];
  const fileRegex =
    /\n*<attached_file name="([^"]+)"( \(truncated\))?>[\s\S]*?<\/attached_file>/g;
  const imageRegex = /\n*<attached_image name="([^"]+)"\s*\/>/g;
  const prompt = content
    .replace(imageRegex, (_match, name: string) => {
      const { stem, ext } = splitFileName(name);
      files.push({ name, stem, ext, truncated: false });
      return "";
    })
    .replace(fileRegex, (_match, name: string, trunc?: string) => {
      const { stem, ext } = splitFileName(name);
      files.push({ name, stem, ext, truncated: Boolean(trunc) });
      return "";
    })
    .trim();
  return { prompt, files };
}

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

const MARKDOWN_PLUGINS = [remarkGfm, remarkMath];
const REHYPE_PLUGINS = [rehypeRaw, rehypeKatex];

/**
 * Normalize LaTeX delimiters outside fenced code blocks and inline code spans
 * so `remark-math` parses them reliably:
 * - `\[...\]` and standalone single-line `$$...$$` -> multi-line `$$\n...\n$$`
 *   (remark-math v6 treats single-line `$$...$$` as inline math rather than
 *   centered display math)
 * - `\(...\)` -> `$...$`
 */
function normalizeLatexDelimiters(markdown: string): string {
  // Split on fenced code blocks (```...```) and inline code (`...`) to leave code untouched.
  const segments = markdown.split(/(```[\s\S]*?```|`[^`\n]+`)/g);
  return segments
    .map((segment, index) => {
      if (index % 2 === 1) return segment;
      return segment
        .replace(
          /\\\[([\s\S]*?)\\\]/g,
          (_m, expr: string) => `\n$$\n${expr.trim()}\n$$\n`
        )
        .replace(
          /^([ \t]*)\$\$((?:(?!\$\$)[^\n])+?)\$\$[ \t]*$/gm,
          (_m, indent: string, expr: string) =>
            `\n${indent}$$\n${indent}${expr.trim()}\n${indent}$$\n`
        )
        .replace(/\\\(([\s\S]*?)\\\)/g, (_m, expr: string) => `$${expr}$`);
    })
    .join("");
}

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
  table({ children, ...props }: React.ComponentPropsWithoutRef<"table">) {
    return (
      <div className="msg-table-wrap">
        <table {...props}>{children}</table>
      </div>
    );
  },
};

/**
 * Split streaming markdown into a stable prefix (ending at the last `\n\n`
 * boundary outside any open fenced code block) and a growing tail.
 *
 * Keeping the prefix string identical across streaming frames allows the first
 * memoized `MarkdownBody` to skip re-parsing while only the tail updates.
 */
function splitStableMarkdown(content: string): {
  stablePrefix: string;
  tail: string;
} {
  let inFence = false;
  let fenceChar = "";
  let fenceLen = 0;
  let lastSafeSplit = 0;

  let pos = 0;
  const len = content.length;
  while (pos < len) {
    const nl = content.indexOf("\n", pos);
    const lineEnd = nl === -1 ? len : nl;
    const line = content.slice(pos, lineEnd);

    const fenceMatch = line.match(/^[ ]{0,3}(`{3,}|~{3,})/);
    if (fenceMatch) {
      const marker = fenceMatch[1];
      if (!inFence) {
        inFence = true;
        fenceChar = marker[0];
        fenceLen = marker.length;
      } else if (marker[0] === fenceChar && marker.length >= fenceLen) {
        inFence = false;
        fenceChar = "";
        fenceLen = 0;
      }
    }

    if (!inFence && nl !== -1 && nl + 1 < len && content[nl + 1] === "\n") {
      lastSafeSplit = nl + 2;
    }

    if (nl === -1) break;
    pos = nl + 1;
  }

  if (lastSafeSplit === 0) {
    return { stablePrefix: "", tail: content };
  }
  return {
    stablePrefix: content.slice(0, lastSafeSplit),
    tail: content.slice(lastSafeSplit),
  };
}

/** Isolated memoized Markdown body so streaming thinking tokens never re-parse Markdown. */
export const MarkdownBody = memo(function MarkdownBody({
  content,
}: {
  content: string;
}) {
  return (
    <ReactMarkdown
      remarkPlugins={MARKDOWN_PLUGINS}
      rehypePlugins={REHYPE_PLUGINS}
      components={MARKDOWN_COMPONENTS}
    >
      {normalizeLatexDelimiters(content)}
    </ReactMarkdown>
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

/** Single edited file row inside the Edited Files box: collapsed by default, expands to show edited lines. */
const FileEditCard = memo(function FileEditCard({
  edit,
}: {
  edit: FileEditSummary;
}) {
  const [expanded, setExpanded] = useState(false);

  return (
    <div
      className={`file-edit-row ${edit.hasError ? "file-edit-row-error" : ""} ${
        edit.isRunning ? "file-edit-row-running" : ""
      }`}
    >
      <button
        type="button"
        className="file-edit-header"
        onClick={() => setExpanded((v) => !v)}
        aria-expanded={expanded}
      >
        <span className="tool-card-chevron">
          {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        </span>
        <span className="file-edit-path" title={edit.path}>
          {edit.path}
        </span>
        <span className="file-edit-stats">
          <span className="file-edit-added">+{edit.added}</span>
          <span className="file-edit-removed">-{edit.removed}</span>
        </span>
      </button>

      {expanded && (
        <div className="file-edit-body">
          {edit.hunks.length > 0 ? (
            <div className="file-edit-diff" role="region" aria-label={`Changes in ${edit.path}`}>
              {edit.hunks.map((hunk, hunkIdx) => {
                const oldBase = hunk.oldStart ?? 1;
                const newBase = hunk.newStart ?? 1;
                return (
                  <div key={hunkIdx} className="file-edit-hunk">
                    {hunkIdx > 0 && (
                      <div className="file-edit-line agent-diff-meta">
                        <span className="file-edit-ln" aria-hidden="true" />
                        <span className="file-edit-sign" aria-hidden="true" />
                        <span className="file-edit-code">···</span>
                      </div>
                    )}
                    {hunk.removed.map((line, lineIdx) => (
                      <div
                        key={`r-${hunkIdx}-${lineIdx}`}
                        className="file-edit-line agent-diff-del"
                      >
                        <span className="file-edit-ln">
                          {oldBase + lineIdx}
                        </span>
                        <span className="file-edit-sign">-</span>
                        <span className="file-edit-code">{line || " "}</span>
                      </div>
                    ))}
                    {hunk.added.map((line, lineIdx) => (
                      <div
                        key={`a-${hunkIdx}-${lineIdx}`}
                        className="file-edit-line agent-diff-add"
                      >
                        <span className="file-edit-ln">
                          {newBase + lineIdx}
                        </span>
                        <span className="file-edit-sign">+</span>
                        <span className="file-edit-code">{line || " "}</span>
                      </div>
                    ))}
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="file-edit-empty">No line changes recorded.</div>
          )}
        </div>
      )}
    </div>
  );
});

/**
 * Boxed summary of files edited in this turn, rendered directly above the Copy
 * button.
 *
 * Collapsed by default: the per-file diffs are long, and a turn that touches
 * eight files would bury the answer they belong to. The header carries what
 * the user needs while it is folded — how many files, the line totals, and,
 * while the turn is still running, what the agent is doing right now.
 */
const EditedFilesBlock = memo(function EditedFilesBlock({
  edits,
}: {
  edits: FileEditSummary[];
}) {
  const [open, setOpen] = useState(false);
  const totalAdded = edits.reduce((sum, item) => sum + item.added, 0);
  const totalRemoved = edits.reduce((sum, item) => sum + item.removed, 0);

  return (
    <div className="edited-files-box" aria-label="Edited files">
      <button
        type="button"
        className="edited-files-box-head"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
      >
        <span className="tool-card-chevron">
          {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        </span>
        <FileDiff size={13} className="file-edit-icon" />
        <span className="edited-files-box-title">
          {edits.length === 1 ? "1 file edited" : `${edits.length} files edited`}
        </span>
        <span className="file-edit-stats">
          <span className="file-edit-added">+{totalAdded}</span>
          <span className="file-edit-removed">-{totalRemoved}</span>
        </span>
      </button>

      {open && (
        <div className="edited-files-list">
          {edits.map((edit) => (
            <FileEditCard key={edit.path} edit={edit} />
          ))}
        </div>
      )}
    </div>
  );
});

/** Isolated collapsible sources disclosure, collapsed by default. */
const SourcesBlock = memo(function SourcesBlock({
  sources,
  onOpenSource,
}: {
  sources: NonNullable<ChatMessage["sources"]>;
  onOpenSource?: (path: string) => void;
}) {
  const [open, setOpen] = useState(false);

  return (
    <div className="msg-sources" aria-label="Retrieved folder sources">
      <button
        type="button"
        className="msg-sources-toggle"
        onClick={() => setOpen((v) => !v)}
        aria-expanded={open}
      >
        <FileText size={12} />
        <span>
          {sources.length === 1 ? "1 source" : `${sources.length} sources`}
        </span>
        {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
      </button>
      {open && (
        <div className="msg-sources-list">
          {sources.map((src, idx) => (
            <button
              key={`${src.path}-${idx}`}
              type="button"
              className="msg-source-chip"
              onClick={() => onOpenSource?.(src.path)}
              title={`${src.path}${src.matchType ? ` (${src.matchType})` : ""}`}
            >
              <FileText size={11} />
              <span>{src.name || src.path}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
});

type MessageItemProps = {
  message: ChatMessage;
  skills?: SkillInfo[];
  isStreaming?: boolean;
  canUndo?: boolean;
  onRequestUndo?: (message: ChatMessage) => void;
  onOpenSource?: (path: string) => void;
  onOpenArtifact?: (artifact: ArtifactItem) => void;
  activeArtifactId?: string | null;
  onContinue?: (message: ChatMessage) => void;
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

function extractSubagentLanes(trace: ToolExecutionTrace): SubagentLane[] {
  const raw = trace.arguments?._lanes;
  if (!Array.isArray(raw)) return [];
  return raw.filter(
    (item): item is SubagentLane =>
      Boolean(item) &&
      typeof item === "object" &&
      typeof (item as SubagentLane).laneId === "string" &&
      typeof (item as SubagentLane).label === "string"
  );
}

function MultiAgentLaneCard({ trace }: { trace: ToolExecutionTrace }) {
  const isProbe = trace.name === "probe_approaches";
  const lanes = extractSubagentLanes(trace);
  const isRunning = trace.status === "running";
  const [expanded, setExpanded] = useState(false);

  const completedCount = lanes.filter((l) => l.status === "completed").length;
  const headerTitle = isProbe
    ? "Parallel Strategy Probe"
    : `Specialist · ${String(trace.arguments?.agent ?? "subagent")}`;
  const badgeText = isProbe
    ? lanes.length > 0
      ? isRunning
        ? `${completedCount}/${lanes.length} lanes done`
        : `${lanes.length} approaches compared`
      : "Running probes"
    : isRunning
    ? "Exploring"
    : `${lanes[0]?.steps ?? 0} steps`;

  return (
    <div
      className={`multi-agent-card ${isProbe ? "is-probe" : "is-delegate"} ${
        isRunning ? "is-running" : ""
      }`}
    >
      <div className="multi-agent-head">
        <div className="multi-agent-title-row">
          <span className="multi-agent-icon" aria-hidden="true">
            {isRunning ? (
              <Loader2 size={13} className="spin" />
            ) : (
              <Layers size={13} />
            )}
          </span>
          <span className="multi-agent-title">{headerTitle}</span>
          <span className="multi-agent-badge">{badgeText}</span>
        </div>
        <div className="multi-agent-head-right">
          {trace.durationMs != null && !isRunning && (
            <span className="multi-agent-duration">
              {(trace.durationMs / 1000).toFixed(1)}s
            </span>
          )}
          {trace.result && !isRunning && (
            <button
              type="button"
              className="multi-agent-toggle"
              onClick={() => setExpanded((v) => !v)}
            >
              {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
              <span>{expanded ? "Hide report" : "Full report"}</span>
            </button>
          )}
        </div>
      </div>

      {lanes.length > 0 && (
        <div className={`multi-agent-lanes ${lanes.length > 1 ? "is-grid" : ""}`}>
          {lanes.map((lane) => {
            const laneRunning = lane.status === "running";
            const laneFailed = lane.status === "failed";
            return (
              <div
                key={lane.laneId}
                className={`multi-agent-lane is-${lane.status}`}
              >
                <div className="multi-agent-lane-top">
                  <span className="multi-agent-lane-status" aria-hidden="true">
                    {laneRunning ? (
                      <Loader2 size={11} className="spin" />
                    ) : laneFailed ? (
                      <AlertCircle size={11} />
                    ) : (
                      <Check size={11} />
                    )}
                  </span>
                  <span className="multi-agent-lane-label" title={lane.label}>
                    {lane.label}
                  </span>
                </div>
                <div className="multi-agent-lane-meta">
                  {laneRunning && lane.currentTool ? (
                    <span className="multi-agent-lane-tool" title={lane.currentTool}>
                      {lane.currentTool}
                    </span>
                  ) : (
                    <span className="multi-agent-lane-stats">
                      {lane.steps} {lane.steps === 1 ? "tool" : "tools"} ·{" "}
                      {(lane.elapsedMs / 1000).toFixed(1)}s
                    </span>
                  )}
                </div>
                {!laneRunning && lane.preview && (
                  <p className="multi-agent-lane-preview">{lane.preview}</p>
                )}
              </div>
            );
          })}
        </div>
      )}

      {trace.error && (
        <div className="multi-agent-error">
          <AlertCircle size={12} />
          <span>{trace.error}</span>
        </div>
      )}

      {expanded && trace.result && (
        <div className="multi-agent-report">
          <MarkdownBody content={trace.result} />
        </div>
      )}
    </div>
  );
}

function toolActivityLabel(trace: ToolExecutionTrace): string {
  switch (trace.name) {
    case "edit_file":
    case "write_file":
      return "Editing file...";
    case "generate_document":
      return "Generating document...";
    case "read_file":
      return "Reading file...";
    case "run_command":
      return "Running command...";
    case "search_code":
    case "search_workspace":
      return "Searching code...";
    case "list_dir":
      return "Listing files...";
    case "web_search":
      return "Searching web...";
    case "fetch_url":
      return "Fetching page...";
    case "find_symbol":
    case "get_callers":
    case "get_callees":
    case "explain_symbol":
    case "query_graph":
    case "find_path":
      return "Inspecting code...";
    case "delegate":
      return "Running subagent...";
    case "probe_approaches":
      return "Probing parallel strategies...";
    case "todo_add":
    case "todo_update":
    case "todo_list":
      return "Updating plan...";
    default:
      return trace.summary || "Working...";
  }
}

function formatWorkingDuration(totalSeconds: number): string {
  const clamped = Math.max(0, Math.floor(totalSeconds));
  const hours = Math.floor(clamped / 3600);
  const minutes = Math.floor((clamped % 3600) / 60);
  const seconds = clamped % 60;
  if (hours > 0) {
    return `${hours}h ${minutes}m ${seconds}s`;
  }
  if (minutes > 0) {
    return `${minutes}m ${seconds}s`;
  }
  return `${seconds}s`;
}

const MessageItem = memo(function MessageItem({
  message,
  skills = [],
  isStreaming = false,
  canUndo = false,
  onRequestUndo,
  onOpenSource,
  onOpenArtifact,
  activeArtifactId = null,
  onContinue,
  animate = false,
  sessionModel = null,
}: MessageItemProps) {
  const [copied, setCopied] = useState(false);
  const [liveSeconds, setLiveSeconds] = useState<number | null>(() =>
    isStreaming
      ? Math.max(0, Math.floor((Date.now() - (message.startedAt ?? Date.now())) / 1000))
      : null
  );

  useEffect(() => {
    if (!isStreaming) return;
    const origin = message.startedAt ?? Date.now();
    const tick = () => {
      setLiveSeconds(Math.max(0, Math.floor((Date.now() - origin) / 1000)));
    };
    tick();
    const timer = window.setInterval(tick, 1000);
    return () => window.clearInterval(timer);
  }, [isStreaming, message.startedAt]);

  const displaySeconds = isStreaming
    ? liveSeconds ?? 0
    : message.durationMs != null
    ? Math.max(0, Math.round(message.durationMs / 1000))
    : liveSeconds;

  const handleCopy = useCallback(async () => {
    try {
      const textToCopy =
        message.role === "user"
          ? parseUserAttachments(message.content).prompt
          : message.content;
      await navigator.clipboard.writeText(textToCopy);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1400);
    } catch {
      // Clipboard unavailable.
    }
  }, [message.content, message.role]);

  const fileEdits = useMemo(
    () =>
      message.toolCalls && message.toolCalls.length > 0
        ? collectFileEdits(message.toolCalls)
        : [],
    [message.toolCalls]
  );

  const visibleToolCalls = useMemo(
    () =>
      message.toolCalls
        ? message.toolCalls.filter((trace) => trace.name !== "file_diff")
        : [],
    [message.toolCalls]
  );

  const artifacts = useMemo(
    () =>
      !isStreaming && message.role === "assistant" && !message.isError
        ? extractArtifacts(message.id, message.content)
        : [],
    [isStreaming, message.role, message.isError, message.id, message.content]
  );

  // The call the agent is on right now, if any. Its `summary` is generated in
  // Rust by `summarize_tool_call` ("Edit src/App.tsx", "Run `npm test`"), so
  // the edited-files box can say what is happening without any new event.
  const activeTrace = useMemo(() => {
    const calls = message.toolCalls ?? [];
    for (let i = calls.length - 1; i >= 0; i -= 1) {
      const status = calls[i].status;
      if (status === "running" || status === "awaiting_approval") {
        return calls[i];
      }
    }
    return null;
  }, [message.toolCalls]);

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
    const { prompt: rawPrompt, files: attachedFiles } = parseUserAttachments(
      message.content
    );
    const { skillNames: attachedSkills, task: userPrompt } =
      skills.length > 0
        ? parseSkillInvocations(rawPrompt, skills)
        : { skillNames: [] as string[], task: rawPrompt };
    // Fallback chips for any legacy image message persisted before `<attached_image>` tags.
    const displayFiles =
      attachedFiles.length > 0
        ? attachedFiles
        : (message.images ?? []).map((_src, idx) => ({
            name: `attachment-${idx + 1}.png`,
            stem: `attachment-${idx + 1}`,
            ext: ".png",
            truncated: false,
          }));
    const hasHeaderChips = attachedSkills.length > 0 || displayFiles.length > 0;
    return (
      <div className={`msg-item-wrap msg-row-user ${animate ? "msg-animate" : ""}`}>
        <div className="msg-user-col">
          <div className="msg-user-bubble">
            {hasHeaderChips && (
              <div className="msg-user-attachments">
                {attachedSkills.map((skillName) => {
                  const skillDesc = skills.find((s) => s.name === skillName)?.description;
                  return (
                    <span
                      key={`skill-${skillName}`}
                      className="msg-user-skill-chip"
                      title={skillDesc || `/${skillName}`}
                    >
                      <BookOpen size={11} className="msg-user-skill-chip-icon" />
                      <span className="msg-user-skill-chip-name">/{skillName}</span>
                      <span className="msg-user-skill-chip-label">Skill</span>
                    </span>
                  );
                })}
                {displayFiles.map((file, idx) => (
                  <span
                    key={`file-${idx}`}
                    className="msg-user-file-chip"
                    title={
                      file.truncated
                        ? `${file.name} (truncated to fit context)`
                        : file.name
                    }
                  >
                    <FileText size={12} className="msg-user-file-chip-icon" />
                    <span className="msg-user-file-stem">{file.stem}</span>
                    {file.ext && (
                      <span className="msg-user-file-ext">{file.ext}</span>
                    )}
                  </span>
                ))}
              </div>
            )}
            {userPrompt && <div className="msg-user-text">{userPrompt}</div>}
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

      {visibleToolCalls.length > 0 && (
        <div className="tool-calls-stack">
          {visibleToolCalls.map((trace) =>
            trace.name === "probe_approaches" || trace.name === "delegate" ? (
              <MultiAgentLaneCard key={trace.id} trace={trace} />
            ) : (
              <ToolCallCard key={trace.id} trace={trace} />
            )
          )}
        </div>
      )}

      {message.isError ? (
        <>
          <div className="msg-error-box" role="alert">
            <AlertCircle size={15} />
            <span>{message.content}</span>
          </div>
          {!isStreaming && onContinue && (
            <div className="msg-continue-row">
              <button
                type="button"
                className="msg-continue-btn"
                onClick={() => onContinue(message)}
              >
                <Play size={11} />
                <span>Retry / Continue</span>
              </button>
            </div>
          )}
        </>
      ) : hasContent ? (
        isStreaming ? (
          (() => {
            const { stablePrefix, tail } = splitStableMarkdown(message.content);
            return (
              <div className="msg-markdown">
                {stablePrefix && <MarkdownBody content={stablePrefix} />}
                {tail && <MarkdownBody content={tail} />}
              </div>
            );
          })()
        ) : (
          <div className="msg-markdown">
            <MarkdownBody content={message.content} />
          </div>
        )
      ) : isStreaming && !hasThinking ? (
        <div className="msg-streaming-cursor">
          <span className="thinking-live-dot" aria-hidden="true" />
          <span>Thinking...</span>
        </div>
      ) : null}

      {hasContent &&
        !isStreaming &&
        onContinue &&
        hasRoundLimitNotice(message.content) && (
          <div className="msg-continue-row">
            <button
              type="button"
              className="msg-continue-btn"
              onClick={() => onContinue(message)}
            >
              <Play size={12} />
              <span>Continue</span>
            </button>
          </div>
        )}

      {artifacts.length > 0 && onOpenArtifact && (
        <div className="artifact-cards-row">
          {artifacts.map((artifact) => {
            const isOpen = activeArtifactId === artifact.id;
            const iconFor = (kind: ArtifactKind) => {
              switch (kind) {
                case "html":
                  return <Globe size={14} />;
                case "svg":
                  return <ImageIcon size={14} />;
                case "mermaid":
                  return <GitBranch size={14} />;
                case "markdown":
                  return <FileText size={14} />;
                case "code":
                  return <FileCode size={14} />;
              }
            };
            return (
              <button
                key={artifact.id}
                type="button"
                className={`artifact-inline-card ${isOpen ? "is-active" : ""}`}
                onClick={() => onOpenArtifact(artifact)}
                title={`Open ${artifact.title} in split view`}
              >
                <span className="artifact-inline-icon" aria-hidden="true">
                  {iconFor(artifact.kind)}
                </span>
                <span className="artifact-inline-info">
                  <span className="artifact-inline-title">{artifact.title}</span>
                  <span className="artifact-inline-meta">
                    {artifactKindLabel(artifact)} · {artifact.lineCount}{" "}
                    {artifact.lineCount === 1 ? "line" : "lines"} ·{" "}
                    {isOpen ? "Viewing" : "Click to open"}
                  </span>
                </span>
                <ChevronRight size={14} className="artifact-inline-chevron" />
              </button>
            );
          })}
        </div>
      )}

      {message.sources && message.sources.length > 0 && (
        <SourcesBlock sources={message.sources} onOpenSource={onOpenSource} />
      )}

      {fileEdits.length > 0 && <EditedFilesBlock edits={fileEdits} />}

      {(hasContent || isStreaming) && !message.isError && (
        <div
          className={`msg-assistant-actions ${
            isStreaming ? "msg-assistant-actions-live" : ""
          }`}
        >
          <button
            type="button"
            className="msg-action-btn"
            disabled={!hasContent}
            onClick={() => void handleCopy()}
            title="Copy answer"
            aria-label="Copy answer"
          >
            {copied ? <Check size={12} /> : <Copy size={12} />}
            <span>{copied ? "Copied" : "Copy"}</span>
          </button>

          {displaySeconds !== null && (
            <span
              className={`msg-work-duration ${isStreaming ? "is-live" : ""}`}
            >
              {isStreaming ? "Working for" : "Worked for"}{" "}
              {formatWorkingDuration(displaySeconds)}
            </span>
          )}

          {isStreaming && (
            <span className="msg-live-status-text" role="status" aria-live="polite">
              {(() => {
                if (activeTrace) return toolActivityLabel(activeTrace);
                const calls = message.toolCalls;
                const lastTrace =
                  calls && calls.length > 0 ? calls[calls.length - 1] : null;
                if (lastTrace && !hasContent) return toolActivityLabel(lastTrace);
                if (isActivelyThinking) return "Thinking...";
                return "Writing response...";
              })()}
            </span>
          )}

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
