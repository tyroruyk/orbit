/**
 * Pure helpers for the per-mode workspace and session scopes.
 *
 * Chat and Code each remember their own folder and their own conversation. The
 * rules that decide which sessions belong where live here, free of React and
 * Tauri, so they can be unit tested with `node --test`.
 */

import type {
  AgentSession,
  AppMode,
  ModeScope,
  WorkspaceEntry,
} from "./types";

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

/**
 * Whether a registered workspace belongs in the given mode's folder picker
 * and active workspace resolution.
 *
 * The Default Workspace (`~/.orbit/workspace`) is Code-only — General Chat
 * replaces it in Chat mode. Any other folder only appears in Chat when it was
 * explicitly opened or selected in Chat mode.
 */
export function isWorkspaceVisibleInMode(
  workspace: Pick<WorkspaceEntry, "path" | "isDefault">,
  mode: AppMode,
  modeWorkspacePaths: Record<AppMode, string[]>
): boolean {
  if (workspace.isDefault) return mode === "code";
  if (modeWorkspacePaths[mode].includes(workspace.path)) return true;
  // Legacy workspaces created before per-mode lists default to Code mode
  // unless they were explicitly assigned to Chat.
  if (mode === "code" && !modeWorkspacePaths.chat.includes(workspace.path)) {
    return true;
  }
  return false;
}

/**
 * Resolve the initial Chat scope on boot.
 *
 * Unlike Code mode, Chat mode never inherits a legacy Code workspace or
 * silently attaches an unassigned folder: unless a valid Chat folder was
 * explicitly stored, Chat starts in General Chat (`workspacePath: ""`).
 */
export function resolveInitialChatScope(
  storedChatPath: string,
  noFolderChosen: boolean,
  chatWorkspacePaths: string[]
): Pick<ModeScope, "workspacePath" | "noFolderChosen"> {
  const trimmed = normalizeWorkspace(storedChatPath);
  if (noFolderChosen || !trimmed || !chatWorkspacePaths.includes(trimmed)) {
    return { workspacePath: "", noFolderChosen: true };
  }
  return { workspacePath: trimmed, noFolderChosen: false };
}

/**
 * Reconcile a mode's workspace scope against the loaded workspace list.
 *
 * Returns `null` when the scope is already valid, or the updated fields when
 * the folder is missing or disallowed in that mode. Chat falls back to General
 * Chat (`""`), whereas Code falls back to the first workspace (Default).
 */
export function reconcileModeWorkspaceScope(
  mode: AppMode,
  scope: ModeScope,
  workspaces: Pick<WorkspaceEntry, "path" | "isDefault">[],
  modeWorkspacePaths: Record<AppMode, string[]>
): Pick<ModeScope, "workspacePath" | "noFolderChosen"> | null {
  const current = normalizeWorkspace(scope.workspacePath);

  if (mode === "chat") {
    if (scope.noFolderChosen || !current) {
      if (scope.workspacePath === "" && scope.noFolderChosen === true) {
        return null;
      }
      return { workspacePath: "", noFolderChosen: true };
    }
    const entry = workspaces.find((w) => w.path === current);
    if (entry && isWorkspaceVisibleInMode(entry, "chat", modeWorkspacePaths)) {
      return null;
    }
    return { workspacePath: "", noFolderChosen: true };
  }

  if (current && workspaces.some((w) => w.path === current)) {
    return null;
  }
  const fallback = workspaces[0]?.path ?? "";
  if (scope.workspacePath === fallback && !scope.noFolderChosen) {
    return null;
  }
  return { workspacePath: fallback, noFolderChosen: false };
}
