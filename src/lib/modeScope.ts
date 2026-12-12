/**
 * Pure helpers for the per-mode workspace and session scopes.
 *
 * Chat and Code each remember their own folder and their own conversation. The
 * rules that decide which sessions belong where live here, free of React and
 * Tauri, so they can be unit tested with `node --test`.
 */

import type { AgentSession, AppMode } from "./types";

/**
 * The folder a scope points at, normalised for comparison.
 *
 * An empty string means "no folder". Trimming matters because the two lists
 * used to compare paths inconsistently — one trimmed, the other did not — so a
 * path with stray whitespace could land in one list and not the other.
 */
export function normalizeWorkspace(path: string | null | undefined): string {
  return (path ?? "").trim();
}

/**
 * Whether a session belongs to the given mode.
 *
 * A session from a backend that predates the `mode` column is a code
 * session: that is what every session was before the column existed.
 */
export function sessionMatchesMode(session: AgentSession, mode: AppMode): boolean {
  return (session.mode ?? "code") === mode;
}

/**
 * The mode a session opens in.
 *
 * A chat can hold a workspace, so the workspace on its own cannot say which
 * mode a session belongs to — the recorded mode does.
 */
export function sessionTargetMode(session: AgentSession): AppMode {
  return session.mode ?? "code";
}

/**
 * Whether a session belongs in the list of the mode that is showing it.
 *
 * The mode decides the list; the folder narrows it down. A chat that is not
 * filed under any folder belongs to the "no folder" scope and nowhere else:
 * it is a chat that is not about a folder, so it belongs with the chats that
 * are also not about one — not with every folder's chats.
 *
 * Showing it in every folder instead would put a chat from one folder in the
 * list of another, which is the thing the per-mode split exists to prevent.
 */
export function sessionBelongsToScope(
  session: AgentSession,
  mode: AppMode,
  workspacePath: string
): boolean {
  if (!sessionMatchesMode(session, mode)) return false;

  const scope = normalizeWorkspace(workspacePath);
  const sessionWorkspace = normalizeWorkspace(session.workspace);

  return sessionWorkspace === scope;
}

/**
 * The sessions to show for a mode, newest first.
 *
 * Archived sessions are hidden unless `showArchived` is set, and the search
 * needle matches the title.
 */
export function filterSessionsForScope(
  sessions: AgentSession[],
  mode: AppMode,
  workspacePath: string,
  options?: { needle?: string; showArchived?: boolean }
): AgentSession[] {
  const needle = (options?.needle ?? "").trim().toLowerCase();
  const showArchived = options?.showArchived ?? false;

  return sessions.filter((session) => {
    if (session.archived !== showArchived) return false;
    if (!sessionBelongsToScope(session, mode, workspacePath)) return false;
    if (needle && !session.title.toLowerCase().includes(needle)) return false;
    return true;
  });
}
