/**
 * Pure helpers for the file-change approval card.
 *
 * The diff itself is computed in the backend and sent over the event channel;
 * these helpers only describe it, so the card can say what is changing without
 * re-parsing the diff text.
 *
 * Free of React and Tauri imports so it can be unit tested with the plain
 * `node --test` runner the project already uses.
 */

/** The kind of change an agent wants to make to a file. */
export type FileOperation = "write" | "edit";

/** A file change waiting for the user's approval. */
export type FileApproval = {
  path: string;
  operation: FileOperation;
  diff: string;
};

/**
 * The label describing what the agent wants to do.
 *
 * "Write" for a whole-file change, "Edit" for a change inside an existing
 * file.
 */
export function operationLabel(operation: FileOperation): string {
  return operation === "edit" ? "Edit" : "Write";
}

/**
 * Count the added and removed lines in a rendered diff.
 *
 * The diff is the backend's plain text form: one line per change, prefixed
 * with `+` for an addition, `-` for a removal, and a space for context.
 */
export function countDiffChanges(diff: string): {
  added: number;
  removed: number;
} {
  let added = 0;
  let removed = 0;

  for (const line of diff.split("\n")) {
    if (line.startsWith("+")) added += 1;
    else if (line.startsWith("-")) removed += 1;
  }

  return { added, removed };
}

/**
 * A short summary of a change, such as "+3 −1".
 *
 * Returns an empty string when the diff has no changes, which happens when the
 * agent asked to write a file that already holds the same content.
 */
export function diffSummary(diff: string): string {
  const { added, removed } = countDiffChanges(diff);
  if (added === 0 && removed === 0) return "";
  const parts: string[] = [];
  if (added > 0) parts.push(`+${added}`);
  if (removed > 0) parts.push(`−${removed}`);
  return parts.join(" ");
}

/**
 * The heading for the approval card.
 *
 * The path is included so the user can see which file is about to change
 * without expanding the diff.
 */
export function approvalTitle(approval: FileApproval): string {
  return `${operationLabel(approval.operation)} ${approval.path}`;
}

export type ToolTraceLike = {
  name: string;
  arguments: Record<string, unknown>;
  status: string;
  result?: string | null;
};

export type FileEditSummary = {
  path: string;
  added: number;
  removed: number;
  isRunning: boolean;
  hasError: boolean;
  hunks: { removed: string[]; added: string[] }[];
};

function countLines(text: string): number {
  if (!text) return 0;
  return text.split("\n").length;
}

/**
 * Aggregate `edit_file` and `write_file` tool traces by file path, with
 * approximate added/removed line counts so the UI can show which files are
 * being edited even while the tool activity sandbox is collapsed.
 */
export function collectFileEdits(traces: ToolTraceLike[]): FileEditSummary[] {
  const byPath = new Map<string, FileEditSummary>();

  for (const trace of traces) {
    if (trace.name !== "edit_file" && trace.name !== "write_file") continue;
    const rawPath = trace.arguments?.path;
    const path = typeof rawPath === "string" ? rawPath.trim() : "";
    if (!path) continue;

    let added = 0;
    let removed = 0;
    let hunk: { removed: string[]; added: string[] } = {
      removed: [],
      added: [],
    };

    if (trace.name === "edit_file") {
      const oldStr =
        typeof trace.arguments?.old_string === "string"
          ? trace.arguments.old_string
          : "";
      const newStr =
        typeof trace.arguments?.new_string === "string"
          ? trace.arguments.new_string
          : "";
      removed = countLines(oldStr);
      added = countLines(newStr);
      hunk = {
        removed: oldStr ? oldStr.split("\n") : [],
        added: newStr ? newStr.split("\n") : [],
      };
    } else {
      const content =
        typeof trace.arguments?.content === "string"
          ? trace.arguments.content
          : "";
      added = countLines(content);
      hunk = {
        removed: [],
        added: content ? content.split("\n") : [],
      };
    }

    const existing = byPath.get(path);
    if (existing) {
      existing.added += added;
      existing.removed += removed;
      existing.isRunning = existing.isRunning || trace.status === "running";
      existing.hasError = existing.hasError || trace.status === "error";
      if (hunk.removed.length > 0 || hunk.added.length > 0) {
        existing.hunks.push(hunk);
      }
    } else {
      byPath.set(path, {
        path,
        added,
        removed,
        isRunning: trace.status === "running",
        hasError: trace.status === "error",
        hunks:
          hunk.removed.length > 0 || hunk.added.length > 0 ? [hunk] : [],
      });
    }
  }

  return Array.from(byPath.values());
}

/**
 * Whether an assistant message hit the per-turn tool round limit and can be
 * resumed with a one-click "Continue" action.
 */
export function hasRoundLimitNotice(content: string): boolean {
  return /Reached the \d+-round tool limit for this turn\./.test(content);
}
