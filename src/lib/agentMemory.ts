/**
 * Pure helpers for the project-memory panel.
 *
 * Free of React and Tauri imports so it can be unit tested with the plain
 * `node --test` runner the project already uses.
 */

/** Where a block of project memory came from. */
export type MemorySource = "stored" | "discovered" | "none";

/** The project memory for a workspace. */
export type ProjectMemory = {
  content: string;
  source: MemorySource;
  path: string | null;
  editable: boolean;
};

/**
 * Count the lines of project memory.
 *
 * Blank lines still count: the number describes how much the user wrote, not how
 * much of it is meaningful.
 */
export function memoryLineCount(content: string): number {
  if (content.trim().length === 0) return 0;
  return content.split(/\r?\n/).length;
}

/**
 * Derive a one-line title for project memory.
 *
 * Mirrors the backend's `derive_title`: the first non-empty line, trimmed, capped
 * at 60 characters with an ellipsis.
 */
export function deriveMemoryTitle(content: string): string {
  const firstLine = content
    .split(/\r?\n/)
    .map((line) => line.trim())
    .find((line) => line.length > 0);

  if (!firstLine) return "Project instructions";

  const title = firstLine.slice(0, 60);
  return firstLine.length > 60 ? `${title}…` : title;
}

/**
 * A short status line describing the current project memory.
 *
 * `source` distinguishes instructions the user wrote from ones discovered in the
 * workspace, because only the former can be edited in place.
 */
export function memoryStatusLabel(memory: ProjectMemory): string {
  if (memory.source === "none" || memory.content.trim().length === 0) {
    return "No project instructions";
  }

  const lines = memoryLineCount(memory.content);
  const count = `${lines} line${lines === 1 ? "" : "s"}`;

  if (memory.source === "discovered") {
    return `${count} · from ${memory.path ?? "CLAUDE.md"}`;
  }
  return `${count} · stored`;
}

/**
 * Whether the memory can be edited in the app.
 *
 * Discovered files live in the user's repository and are edited there, so the app
 * refuses to write them.
 */
export function isMemoryEditable(memory: ProjectMemory): boolean {
  return memory.source !== "discovered" && memory.editable;
}

/**
 * The text to show in the editor for a given memory.
 *
 * A discovered file is shown read-only, so the editor still displays its content
 * but must not offer to save it.
 */
export function memoryEditorValue(memory: ProjectMemory): string {
  return memory.content;
}
