export type AppMode = "chat" | "code";

export type HarnessProfile = "auto" | "hybrid" | "freeHand" | "guided";

export type CommandMode = "autopilot" | "approve" | "rules";

export type TodoStatus = "pending" | "in_progress" | "done" | "blocked" | "skipped";

export type TodoItem = {
  id: string;
  sessionId: string;
  workspace: string;
  title: string;
  description: string;
  status: TodoStatus;
  priority: number;
  createdAt: string;
  updatedAt: string;
};

export type WorkspaceEntry = {
  path: string;
  name: string;
  isDefault: boolean;
  createdAt: string;
  lastOpenedAt: string;
};

export type SkillScope = "global" | "workspace";
export type SkillSource = "orbit" | "claude";

/** Mirrors the Rust `SkillInfo`, which serializes in camelCase. */
export type SkillInfo = {
  key: string;
  name: string;
  description: string;
  scope: SkillScope;
  source: SkillSource;
  path: string;
  dirPath: string;
  enabled: boolean;
  allowedTools: string[];
  disableModelInvocation: boolean;
  license?: string;
  compatibility?: string;
  removable: boolean;
};

export type AgentSession = {
  id: string;
  title: string;
  workspace: string;
  model: string;
  /**
   * Which mode the session belongs to.
   *
   * A chat can hold a workspace too, so the workspace alone does not say which
   * list the session belongs in — the mode does.
   */
  mode?: AppMode;
  /** True when the session is filed away from the active list. */
  archived: boolean;
  /** When the session was archived, if it was. */
  archivedAt?: string | null;
  createdAt: string;
  updatedAt: string;
};

/**
 * What one mode remembers: the folder it is pointed at and the conversation it
 * is showing.
 *
 * Chat and Code each keep their own, so a research folder can stay open in
 * Chat while a codebase is open in Code.
 */
export type ModeScope = {
  /** The folder this mode is pointed at. "" means no folder. */
  workspacePath: string;
  /** The conversation this mode is showing. null means none selected. */
  sessionId: string | null;
  /**
   * Whether the user deliberately pointed this mode at no folder.
   *
   * Chat has a scope of its own for the chats that are not about a folder.
   * An empty `workspacePath` means two different things — "the user chose
   * no folder" and "nothing has been chosen yet" — and they have to be told
   * apart: the first is a choice to keep, the second should fall back to the
   * Default Workspace.
   */
  noFolderChosen?: boolean;
};

export type ModeScopes = Record<AppMode, ModeScope>;

export type ToolExecutionTrace = {
  id: string;
  name: string;
  arguments: Record<string, unknown>;
  summary: string;
  status: string;
  result?: string;
  error?: string;
  durationMs?: number;
};

export type StoredAgentMessage = {
  id: number;
  sessionId: string;
  role: string;
  content: string;
  toolCalls?: ToolExecutionTrace[] | null;
  images?: string[] | null;
  /** The model that produced this message, for assistant turns. */
  model?: string | null;
  /** Wall-clock duration of the assistant turn in milliseconds. */
  durationMs?: number | null;
  createdAt: string;
};

export type ChatAttachment = {
  id: string;
  kind: "image" | "file";
  name: string;
  mimeType: string;
  dataUrl?: string;
  textContent?: string;
  sizeBytes?: number;
  truncated?: boolean;
};

export type ChatSource = {
  path: string;
  name: string;
  excerpt: string;
  matchType: string;
};

export type ChatMessage = {
  id: string;
  dbId?: number;
  role: "user" | "assistant" | "system";
  content: string;
  thinking?: string;
  toolCalls?: ToolExecutionTrace[];
  sources?: ChatSource[];
  images?: string[];
  isError?: boolean;
  /**
   * The model that produced this answer.
   *
   * Shown as a badge under the answer so it is always clear which model
   * wrote it. Persisted with the message, because the transcript is re-read
   * from disk after every turn.
   */
  model?: string;
  /** Epoch ms when the turn started streaming. */
  startedAt?: number;
  /** Total elapsed duration of the turn in milliseconds once completed. */
  durationMs?: number;
  /**
   * True while the message is still being streamed.
   *
   * An assistant reply is only written to the database once the turn ends,
   * so a transcript reload that lands mid-generation reads back a copy
   * without it. Such a message has to survive the reload, otherwise
   * switching to another chat and back leaves the console empty.
   */
  streaming?: boolean;
};

export type MeterSnapshot = {
  round: number;
  maxRounds: number;
  toolCalls: number;
  estimatedTokens: number;
  toolSchemaTokens: number;
  /**
   * Reported model context capacity or a per-turn context override, in tokens.
   * When a provider uses its own default context, this may be an estimate.
   *
   * Named `contextLimit` to match the Rust `MeterSnapshot.context_limit`,
   * which serializes in camelCase.
   */
  contextLimit: number;
  contextPercent: number;
  elapsedMs: number;
  lowBudget: boolean;
};

export type LocalModelOptions = {
  temperature: number;
  contextLength: number;
  maxOutputTokens: number;
  keepAlive: "0" | "5m" | "15m" | "1h" | "24h";
};

export type PendingFileApproval = {
  kind: "file";
  id: string;
  requestId: number;
  sessionId: string;
  path: string;
  operation: string;
  diff: string;
};

export type PendingCommandApproval = {
  kind: "command";
  id: string;
  requestId: number;
  sessionId: string;
  command: string;
  cwd: string;
};

export type PendingApproval = PendingFileApproval | PendingCommandApproval;

export type SubagentLane = {
  laneId: string;
  label: string;
  status: string;
  currentTool?: string;
  steps: number;
  elapsedMs: number;
  preview?: string;
};

export type AgentEvent =
  | { kind: "content"; text: string }
  | { kind: "thinking"; text: string }
  | { kind: "toolCall"; call: ToolExecutionTrace }
  | { kind: "toolResult"; call: ToolExecutionTrace }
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
  | { kind: "meterUpdate"; meter: MeterSnapshot }
  | { kind: "sources"; sources: ChatSource[] }
  | ({ kind: "subagentProgress"; parentCallId: string } & SubagentLane);

export type AgentChatResponse = {
  content: string;
  thinking: string;
  toolCalls: ToolExecutionTrace[];
  cancelled: boolean;
  sources?: ChatSource[];
  graphSummary?: {
    fileCount: number;
    symbolCount: number;
    edgeCount: number;
    extractedEdgeCount: number;
    inferredEdgeCount: number;
    languages: string[];
  } | null;
};

export type WorkspaceFileEntry = {
  path: string;
  name: string;
  isDir: boolean;
  size: number;
};

export type PlaybookEntry = {
  id: string;
  workspace: string;
  category: string;
  lesson: string;
  evidence: string;
  status: "pending" | "proposed" | "active" | "rejected";
  hitCount: number;
  updatedAt: string;
};

export type HarnessStorageStats = {
  dbPath: string;
  dbFileBytes: number;
  workspaceCount: number;
  sessionCount: number;
  messageCount: number;
  playbookCount: number;
  codeNodeCount: number;
  codeEdgeCount: number;
};

export type InspectorTab =
  | "changes"
  | "files"
  | "harness"
  | "summary"
  | "search";

/** The kind of an indexed file, used to badge search results. */
export type IndexedFileKind =
  | "text"
  | "markdown"
  | "code"
  | "pdf"
  | "office"
  | "image"
  | "other";

/** How a search result matched. */
export type SearchMatchType = "content" | "filename" | "both";

export type SearchHit = {
  path: string;
  name: string;
  kind: IndexedFileKind;
  matchType: SearchMatchType;
  excerpt: string;
  score: number;
};

export type IndexSummary = {
  workspace: string;
  indexed: number;
  skipped: number;
  failed: number;
  totalFiles: number;
};

export type TopbarIndexStats =
  | { kind: "graph"; files: number; symbols: number }
  | { kind: "search"; indexed: number; totalFiles: number };

export type WorkspaceIndexSummary = {
  workspace: string;
  fileCount: number;
  indexedCount: number;
  totalBytes: number;
  byKind: Record<string, number>;
  largestFiles: {
    path: string;
    name: string;
    kind: IndexedFileKind;
    sizeBytes: number;
    modifiedAt: number;
    hasContent: boolean;
  }[];
};
