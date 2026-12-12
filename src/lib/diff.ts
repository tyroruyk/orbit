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
  hunks: {
    removed: string[];
    added: string[];
    oldStart?: number;
    newStart?: number;
  }[];
};

function trimUnchangedContext(
  oldLines: string[],
  newLines: string[]
): { removed: string[]; added: string[]; leadingUnchanged: number } {
  let start = 0;
  while (
    start < oldLines.length &&
    start < newLines.length &&
    oldLines[start] === newLines[start]
  ) {
    start += 1;
  }

  let oldEnd = oldLines.length;
  let newEnd = newLines.length;
  while (
    oldEnd > start &&
    newEnd > start &&
    oldLines[oldEnd - 1] === newLines[newEnd - 1]
  ) {
    oldEnd -= 1;
    newEnd -= 1;
  }

  return {
    removed: oldLines.slice(start, oldEnd),
    added: newLines.slice(start, newEnd),
    leadingUnchanged: start,
  };
}

/**
 * Extract heredoc file writes from a shell command (e.g. `cat << 'EOF' > path`
 * or `cat > path << 'EOF'`) as a fallback for turns where `file_diff` traces
 * were not captured (such as historical transcripts or non-git folders).
 */
function extractShellHeredocWrites(
  command: string
): { path: string; content: string }[] {
  const results: { path: string; content: string }[] = [];
  if (!command || !command.includes("<<")) return results;

  const lines = command.split("\n");
  for (let i = 0; i < lines.length; i += 1) {
    const header = lines[i];
    // Match `cat << 'EOF' > path`, `cat > path << 'EOF'`, `tee path << 'EOF'`
    const redirectFirst = header.match(
      /(?:^|[;&|]\s*)(?:cat\s+>\s*|tee\s+)(["']?[^\s"'<>|;&]+["']?)\s*<<-?\s*["']?([A-Za-z0-9_]+)["']?/
    );
    const heredocFirst = header.match(
      /(?:^|[;&|]\s*)cat\s*<<-?\s*["']?([A-Za-z0-9_]+)["']?\s*>\s*(["']?[^\s"'<>|;&]+["']?)/
    );

    let targetPath = "";
    let marker = "";
    if (redirectFirst) {
      targetPath = redirectFirst[1].replace(/^["']|["']$/g, "").trim();
      marker = redirectFirst[2];
    } else if (heredocFirst) {
      marker = heredocFirst[1];
      targetPath = heredocFirst[2].replace(/^["']|["']$/g, "").trim();
    }

    if (!targetPath || !marker || targetPath.startsWith("/dev/")) continue;

    const body: string[] = [];
    let closed = false;
    for (let j = i + 1; j < lines.length; j += 1) {
      if (lines[j].trim() === marker) {
        i = j;
        closed = true;
        break;
      }
      body.push(lines[j]);
    }
    if (closed) {
      results.push({
        path: targetPath.replace(/^\.\//, ""),
        content: body.join("\n"),
      });
    }
  }

  return results;
}

/**
 * Aggregate `edit_file`, `write_file`, `file_diff`, and fallback shell heredoc
 * writes by file path, with added/removed line counts and hunks so the UI can
 * render a collapsible Edited Files box above the Copy button.
 */
export function collectFileEdits(traces: ToolTraceLike[]): FileEditSummary[] {
  const byPath = new Map<string, FileEditSummary>();

  const recordHunk = (
    path: string,
    removedLines: string[],
    addedLines: string[],
    status: string,
    oldStart?: number,
    newStart?: number
  ) => {
    const added = addedLines.length;
    const removed = removedLines.length;
    const hunk: FileEditSummary["hunks"][number] = {
      removed: removedLines,
      added: addedLines,
    };
    if (oldStart !== undefined) hunk.oldStart = oldStart;
    if (newStart !== undefined) hunk.newStart = newStart;

    const existing = byPath.get(path);
    if (existing) {
      existing.added += added;
      existing.removed += removed;
      existing.isRunning = existing.isRunning || status === "running";
      existing.hasError =
        existing.hasError || status === "error" || status === "failed";
      if (removed > 0 || added > 0) {
        existing.hunks.push(hunk);
      }
    } else {
      byPath.set(path, {
        path,
        added,
        removed,
        isRunning: status === "running",
        hasError: status === "error" || status === "failed",
        hunks: removed > 0 || added > 0 ? [hunk] : [],
      });
    }
  };

  const hasExplicitFileDiff = traces.some((t) => t.name === "file_diff");

  for (const trace of traces) {
    if (trace.name === "edit_file" || trace.name === "file_diff") {
      const rawPath = trace.arguments?.path;
      const path = typeof rawPath === "string" ? rawPath.trim() : "";
      if (!path) continue;

      const oldStr =
        typeof trace.arguments?.old_string === "string"
          ? trace.arguments.old_string
          : "";
      const newStr =
        typeof trace.arguments?.new_string === "string"
          ? trace.arguments.new_string
          : "";
      const oldLines = oldStr ? oldStr.split("\n") : [];
      const newLines = newStr ? newStr.split("\n") : [];
      const trimmed =
        trace.name === "edit_file"
          ? trimUnchangedContext(oldLines, newLines)
          : { removed: oldLines, added: newLines, leadingUnchanged: 0 };

      let baseLine: number | undefined;
      if (trace.name === "edit_file") {
        const undo = trace.arguments?._undo as { oldText?: string } | undefined;
        if (typeof undo?.oldText === "string" && oldStr) {
          const idx = undo.oldText.indexOf(oldStr);
          if (idx >= 0) {
            const before = undo.oldText.slice(0, idx);
            baseLine = before.split("\n").length + trimmed.leadingUnchanged;
          }
        }
      }
      recordHunk(
        path,
        trimmed.removed,
        trimmed.added,
        trace.status,
        baseLine,
        baseLine
      );
    } else if (trace.name === "write_file") {
      const rawPath = trace.arguments?.path;
      const path = typeof rawPath === "string" ? rawPath.trim() : "";
      if (!path) continue;

      const content =
        typeof trace.arguments?.content === "string"
          ? trace.arguments.content
          : "";
      const undo = trace.arguments?._undo as
        | { existed?: boolean; oldText?: string }
        | undefined;
      const newLines = content ? content.split("\n") : [];

      if (undo?.existed && typeof undo.oldText === "string") {
        const oldLines = undo.oldText ? undo.oldText.split("\n") : [];
        const trimmed = trimUnchangedContext(oldLines, newLines);
        const startLine = trimmed.leadingUnchanged + 1;
        recordHunk(
          path,
          trimmed.removed,
          trimmed.added,
          trace.status,
          startLine > 1 ? startLine : undefined,
          startLine > 1 ? startLine : undefined
        );
      } else {
        recordHunk(path, [], newLines, trace.status);
      }
    } else if (trace.name === "run_command" && !hasExplicitFileDiff) {
      const cmd =
        typeof trace.arguments?.command === "string"
          ? trace.arguments.command
          : "";
      for (const write of extractShellHeredocWrites(cmd)) {
        const lines = write.content ? write.content.split("\n") : [];
        recordHunk(write.path, [], lines, trace.status);
      }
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
