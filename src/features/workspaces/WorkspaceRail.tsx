import { memo, useEffect, useMemo, useRef, useState } from "react";
import { openContextMenu } from "../../components/ContextMenu";
import {
  Archive,
  ArchiveRestore,
  Check,
  ChevronDown,
  ChevronRight,
  Code2,
  Folder,
  FolderPlus,
  MessageSquare,
  PanelLeft,
  Pencil,
  Plus,
  Search,
  Settings,
  ShieldCheck,
  Trash2,
  X,
} from "lucide-react";
import { groupSessionsByDate } from "../../lib/agentSessions";
import { formatLocalRuntimePill } from "../../lib/colibri";
import { filterSessionsForScope } from "../../lib/modeScope";
import type { AgentSession, AppMode, WorkspaceEntry } from "../../lib/types";

const RECENT_LIMIT = 4;

type WorkspaceRailProps = {
  mode: AppMode;
  collapsed: boolean;
  workspaces: WorkspaceEntry[];
  activeWorkspace: string;
  sessions: AgentSession[];
  activeSessionId: string | null;
  runningSessionId: string | null;
  settingsActive: boolean;
  ollamaReady: boolean;
  colibriReady: boolean;
  externalProviderCount: number;
  onModeChange: (mode: AppMode) => void;
  onToggleCollapse: () => void;
  onSelectWorkspace: (path: string) => void;
  onSelectNoFolder: () => void;
  onAddWorkspace: () => void;
  onRemoveWorkspace: (path: string) => void;
  onNewSession: () => void;
  onSelectSession: (session: AgentSession) => void;
  onRenameSession: (id: string, title: string) => void;
  onDeleteSession: (id: string) => void;
  onArchiveSession: (id: string) => void;
  onUnarchiveSession: (id: string) => void;
  onOpenSettings: () => void;
  onOpenPalette: () => void;
};

const WorkspaceRail = memo(function WorkspaceRail({
  mode,
  collapsed,
  workspaces,
  activeWorkspace,
  sessions,
  activeSessionId,
  runningSessionId,
  settingsActive,
  ollamaReady,
  colibriReady,
  externalProviderCount,
  onModeChange,
  onToggleCollapse,
  onSelectWorkspace,
  onSelectNoFolder,
  onAddWorkspace,
  onRemoveWorkspace,
  onNewSession,
  onSelectSession,
  onRenameSession,
  onDeleteSession,
  onArchiveSession,
  onUnarchiveSession,
  onOpenSettings,
  onOpenPalette,
}: WorkspaceRailProps) {
  const [searchQuery, setSearchQuery] = useState("");
  const [wsDropdownOpen, setWsDropdownOpen] = useState(false);
  const [showAllWorkspaces, setShowAllWorkspaces] = useState(false);
  const [editingSessionId, setEditingSessionId] = useState<string | null>(null);
  const [editingTitle, setEditingTitle] = useState("");
  const [showArchived, setShowArchived] = useState(false);
  const dropdownRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!wsDropdownOpen) {
      setShowAllWorkspaces(false);
      return;
    }
    const onPointerDown = (e: MouseEvent) => {
      if (
        dropdownRef.current &&
        !dropdownRef.current.contains(e.target as Node)
      ) {
        setWsDropdownOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setWsDropdownOpen(false);
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [wsDropdownOpen]);

  const currentWorkspaceObj = useMemo(
    () => workspaces.find((w) => w.path === activeWorkspace) ?? null,
    [workspaces, activeWorkspace]
  );

  // The pinned Default Workspace (`~/.orbit/workspace`), always first.
  const defaultWorkspace = useMemo(
    () => workspaces.find((w) => w.isDefault) ?? null,
    [workspaces]
  );

  // Filter sessions strictly to the current mode & selected workspace.
  //
  // The archived sessions are a separate list: they are filed away from the
  // active view, and the archived view shows them instead of the active ones.
  //
  // The mode decides which list a session belongs in — a chat can hold a
  // workspace too, so the workspace alone cannot say it. The folder narrows
  // the list down, except for a chat that is filed under no folder at all:
  // it is not about a folder, so it is visible wherever the user is looking.
  const visibleSessions = useMemo(
    () =>
      filterSessionsForScope(sessions, mode, activeWorkspace, {
        needle: searchQuery,
        showArchived,
      }),
    [sessions, mode, activeWorkspace, searchQuery, showArchived]
  );

  // The visible sessions, grouped by the day they were last updated.
  const sessionGroups = useMemo(
    () => groupSessionsByDate(visibleSessions),
    [visibleSessions]
  );

  // How many sessions are filed away in this scope, so the archive toggle can
  // say so.
  //
  // The count is scoped the same way the archived list is, so the number on
  // the badge is the number of chats the toggle will actually show. Counting
  // every archived session in the database would say "3" and then show none
  // of them, because the list is limited to the current folder.
  const archivedCount = useMemo(
    () =>
      filterSessionsForScope(sessions, mode, activeWorkspace, {
        showArchived: true,
      }).length,
    [sessions, mode, activeWorkspace]
  );

  const recentWorkspaces = useMemo(() => {
    // The Default Workspace is pinned at the top in Code mode and hidden in
    // Chat mode (where General Chat replaces it).
    const pinned =
      mode === "chat" ? [] : workspaces.filter((w) => w.isDefault);
    const rest = workspaces.filter((w) => !w.isDefault);
    return { pinned, recent: rest.slice(0, RECENT_LIMIT), older: rest.slice(RECENT_LIMIT) };
  }, [workspaces, mode]);

  function startRename(session: AgentSession) {
    setEditingSessionId(session.id);
    setEditingTitle(session.title);
  }

  function commitRename() {
    if (editingSessionId && editingTitle.trim()) {
      onRenameSession(editingSessionId, editingTitle.trim());
    }
    setEditingSessionId(null);
    setEditingTitle("");
  }

  if (collapsed) {
    return (
      <aside className="rail rail-compact" aria-label="Navigation">
        <button
          type="button"
          className="rail-icon-btn rail-brand-btn"
          onClick={onToggleCollapse}
          title="Expand sidebar (⌘B)"
          aria-label="Expand sidebar"
        >
          <img src="/orbit-icon.svg" alt="" className="brand-icon-img" />
        </button>

        <button
          type="button"
          className={`rail-icon-btn ${
            !settingsActive && mode === "chat" ? "active" : ""
          }`}
          onClick={() => onModeChange("chat")}
          title="Chat"
          aria-label="Chat mode"
        >
          <MessageSquare size={16} />
        </button>

        <button
          type="button"
          className={`rail-icon-btn ${
            !settingsActive && mode === "code" ? "active" : ""
          }`}
          onClick={() => onModeChange("code")}
          title="Code (Harness)"
          aria-label="Code mode"
        >
          <Code2 size={16} />
        </button>

        <div className="rail-compact-divider" />

        {mode === "chat" ? (
          currentWorkspaceObj && (
            <button
              type="button"
              className="rail-icon-btn"
              onClick={onSelectNoFolder}
              title="Switch to General Chat (no folder)"
              aria-label="General Chat"
            >
              <X size={15} />
            </button>
          )
        ) : (
          defaultWorkspace && (
            <button
              type="button"
              className={`rail-icon-btn ${
                activeWorkspace === defaultWorkspace.path ? "active" : ""
              }`}
              onClick={() => onSelectWorkspace(defaultWorkspace.path)}
              title={`${defaultWorkspace.name} — ${defaultWorkspace.path}`}
              aria-label="Default workspace"
            >
              <ShieldCheck size={16} />
            </button>
          )
        )}

        <button
          type="button"
          className="rail-icon-btn rail-accent-btn"
          onClick={onNewSession}
          title={mode === "chat" ? "New chat (⌘N)" : "New session (⌘N)"}
          aria-label="New session"
        >
          <Plus size={17} />
        </button>

        <button
          type="button"
          className="rail-icon-btn"
          onClick={onOpenPalette}
          title="Command palette (⌘K)"
          aria-label="Command palette"
        >
          <Search size={16} />
        </button>

        <div className="rail-compact-spacer" />

        <div className="rail-compact-bottom">
          <div
            className="rail-status-dot"
            data-ready={ollamaReady}
            title={ollamaReady ? "Ollama local ready" : "Ollama offline"}
          />
          <button
            type="button"
            className={`rail-icon-btn ${settingsActive ? "active" : ""}`}
            onClick={onOpenSettings}
            title="Settings"
            aria-label="Settings"
          >
            <Settings size={17} />
          </button>
        </div>
      </aside>
    );
  }

  return (
    <aside
      className={`rail${settingsActive ? " settings-active" : ""}`}
      aria-label="Navigation"
    >
      <div className="rail-header">
        <div className="rail-brand">
          <div className="brand-icon">
            <img src="/orbit-icon.svg" alt="" className="brand-icon-img" />
          </div>
          <span className="rail-brand-title" title="Open Recursive Base for Intelligent Tooling">
            ORBIT
          </span>
        </div>
        <button
          type="button"
          className="icon-button"
          onClick={onToggleCollapse}
          title="Collapse sidebar (⌘B)"
          aria-label="Collapse sidebar"
        >
          <PanelLeft size={16} />
        </button>
      </div>

      {/* Top Segmented Tabs: Chat | Code */}
      <div className="rail-mode-tabs">
        {/*
          The active tab's pill is a separate element that slides between the
          two positions, so switching modes reads as one object moving rather
          than a highlight blinking from one label to the other.

          It sits outside the tablist because it is decoration, and a
          tablist should hold tabs and nothing else.
        */}
        <span
          className={`rail-mode-tab-indicator ${
            mode === "code" ? "at-code" : "at-chat"
          }`}
          aria-hidden="true"
        />
        <div className="rail-mode-tablist" role="tablist" aria-label="Mode">
          <button
            type="button"
            role="tab"
            aria-selected={mode === "chat"}
            className={`rail-mode-tab ${mode === "chat" ? "active" : ""}`}
            onClick={() => onModeChange("chat")}
          >
            <MessageSquare size={13} />
            <span>Chat</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={mode === "code"}
            className={`rail-mode-tab ${mode === "code" ? "active" : ""}`}
            onClick={() => onModeChange("code")}
          >
            <Code2 size={13} />
            <span>Code</span>
          </button>
        </div>
      </div>

      {/* Workspace Dropdown (Recents + All Previous + Add More) — both modes. */}
      <div className="ws-dropdown-wrap" ref={dropdownRef}>
          <button
            type="button"
            className="ws-dropdown-trigger"
            onClick={() => setWsDropdownOpen((v) => !v)}
            aria-expanded={wsDropdownOpen}
            aria-haspopup="listbox"
            title={
              currentWorkspaceObj
                ? currentWorkspaceObj.path
                : mode === "chat"
                ? "Chats that are not about a folder"
                : "Select or add a workspace folder"
            }
          >
            {mode === "chat" && !currentWorkspaceObj ? (
              <MessageSquare size={14} className="ws-dropdown-folder-icon" />
            ) : (
              <Folder size={14} className="ws-dropdown-folder-icon" />
            )}
            <span className="ws-dropdown-label">
              {currentWorkspaceObj
                ? currentWorkspaceObj.name
                : mode === "chat"
                ? "General Chat"
                : "Select workspace..."}
            </span>
            <ChevronDown
              size={13}
              className={`agent-model-chevron ${
                wsDropdownOpen ? "is-open" : ""
              }`}
            />
          </button>

          {wsDropdownOpen && (
            <div
              className="ws-dropdown-menu"
              role="listbox"
              aria-label="Workspaces"
            >
              {/*
                Chat has a scope that Code does not: the chats that are not
                filed under any folder. They are a list of their own, so they
                need somewhere to live — otherwise they would either be
                invisible or, worse, show up in every folder's list.
              */}
              {mode === "chat" && (
                <>
                  <div className="ws-dropdown-section-label">Scope</div>
                  <div className="ws-dropdown-item-row">
                    <button
                      type="button"
                      role="option"
                      aria-selected={!currentWorkspaceObj}
                      className={`ws-dropdown-item ${
                        !currentWorkspaceObj ? "selected" : ""
                      }`}
                      onClick={() => {
                        onSelectNoFolder();
                        setWsDropdownOpen(false);
                      }}
                    >
                      <MessageSquare size={13} />
                      <div className="ws-dropdown-item-text">
                        <span>General Chat</span>
                        <small>Chats without an attached folder</small>
                      </div>
                      {!currentWorkspaceObj && <Check size={13} />}
                    </button>
                  </div>
                  <div className="ws-dropdown-divider" />
                </>
              )}

              {recentWorkspaces.pinned.length > 0 && (
                <>
                  <div className="ws-dropdown-section-label">Default</div>
                  {recentWorkspaces.pinned.map((ws) => {
                    const isSelected = ws.path === activeWorkspace;
                    return (
                      <div key={ws.path} className="ws-dropdown-item-row">
                        <button
                          type="button"
                          role="option"
                          aria-selected={isSelected}
                          className={`ws-dropdown-item ${
                            isSelected ? "selected" : ""
                          }`}
                          onClick={() => {
                            onSelectWorkspace(ws.path);
                            setWsDropdownOpen(false);
                          }}
                          title={ws.path}
                        >
                          <ShieldCheck size={13} />
                          <div className="ws-dropdown-item-text">
                            <span>{ws.name}</span>
                            <small>{ws.path}</small>
                          </div>
                          {isSelected && <Check size={13} />}
                        </button>
                      </div>
                    );
                  })}
                  {recentWorkspaces.recent.length > 0 && (
                    <div className="ws-dropdown-divider" />
                  )}
                </>
              )}

              {recentWorkspaces.recent.length > 0 ? (
                <>
                  <div className="ws-dropdown-section-label">
                    Recent workspaces
                  </div>
                  {recentWorkspaces.recent.map((ws) => {
                    const isSelected = ws.path === activeWorkspace;
                    return (
                      <div key={ws.path} className="ws-dropdown-item-row">
                        <button
                          type="button"
                          role="option"
                          aria-selected={isSelected}
                          className={`ws-dropdown-item ${
                            isSelected ? "selected" : ""
                          }`}
                          onClick={() => {
                            onSelectWorkspace(ws.path);
                            setWsDropdownOpen(false);
                          }}
                          title={ws.path}
                        >
                          <Folder size={13} />
                          <div className="ws-dropdown-item-text">
                            <span>{ws.name}</span>
                            <small>{ws.path}</small>
                          </div>
                          {isSelected && <Check size={13} />}
                        </button>
                        <button
                          type="button"
                          className="ws-dropdown-remove"
                          onClick={(e) => {
                            e.stopPropagation();
                            onRemoveWorkspace(ws.path);
                          }}
                          title={`Remove ${ws.name} from list`}
                          aria-label={`Remove ${ws.name}`}
                        >
                          <X size={12} />
                        </button>
                      </div>
                    );
                  })}

                  {recentWorkspaces.older.length > 0 && (
                    <>
                      <button
                        type="button"
                        className="ws-dropdown-more-toggle"
                        onClick={() => setShowAllWorkspaces((v) => !v)}
                      >
                        <ChevronRight
                          size={12}
                          className={showAllWorkspaces ? "rotated" : ""}
                        />
                        <span>
                          {showAllWorkspaces
                            ? "Hide previous workspaces"
                            : `All previous workspaces (${recentWorkspaces.older.length})`}
                        </span>
                      </button>

                      {showAllWorkspaces && (
                        <div className="ws-dropdown-older-list">
                          {recentWorkspaces.older.map((ws) => {
                            const isSelected = ws.path === activeWorkspace;
                            return (
                              <div
                                key={ws.path}
                                className="ws-dropdown-item-row"
                              >
                                <button
                                  type="button"
                                  role="option"
                                  aria-selected={isSelected}
                                  className={`ws-dropdown-item ${
                                    isSelected ? "selected" : ""
                                  }`}
                                  onClick={() => {
                                    onSelectWorkspace(ws.path);
                                    setWsDropdownOpen(false);
                                  }}
                                  title={ws.path}
                                >
                                  <Folder size={13} />
                                  <div className="ws-dropdown-item-text">
                                    <span>{ws.name}</span>
                                    <small>{ws.path}</small>
                                  </div>
                                  {isSelected && <Check size={13} />}
                                </button>
                                <button
                                  type="button"
                                  className="ws-dropdown-remove"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    onRemoveWorkspace(ws.path);
                                  }}
                                  title={`Remove ${ws.name} from list`}
                                  aria-label={`Remove ${ws.name}`}
                                >
                                  <X size={12} />
                                </button>
                              </div>
                            );
                          })}
                        </div>
                      )}
                    </>
                  )}
                  <div className="ws-dropdown-divider" />
                </>
              ) : (
                recentWorkspaces.pinned.length === 0 && (
                  <div className="ws-dropdown-empty">
                    No workspaces added yet.
                  </div>
                )
              )}

              <button
                type="button"
                className="ws-dropdown-add-btn"
                onClick={() => {
                  setWsDropdownOpen(false);
                  onAddWorkspace();
                }}
              >
                <FolderPlus size={13} />
                <span>Add workspace folder...</span>
              </button>
            </div>
          )}
        </div>

      <div className="rail-actions">
        <button
          type="button"
          className="rail-new-session"
          disabled={mode === "code" && !currentWorkspaceObj}
          onClick={onNewSession}
          title={
            mode === "chat"
              ? "New chat (⌘N)"
              : "New session in selected workspace (⌘N)"
          }
        >
          <Plus size={15} />
          <span>{mode === "chat" ? "New chat" : "New session"}</span>
          <kbd>⌘N</kbd>
        </button>
      </div>

      <div className="rail-search">
        <Search size={13} />
        <input
          type="text"
          value={searchQuery}
          onChange={(e) => setSearchQuery(e.target.value)}
          placeholder={
            mode === "chat" ? "Filter chats..." : "Filter sessions..."
          }
          aria-label="Filter sessions"
        />
        {searchQuery && (
          <button
            type="button"
            className="rail-search-clear"
            onClick={() => setSearchQuery("")}
            aria-label="Clear filter"
          >
            <X size={12} />
          </button>
        )}
      </div>

      <div className="rail-section-header">
        <span>
          {showArchived
            ? "ARCHIVED"
            : mode === "chat"
            ? "CHATS"
            : currentWorkspaceObj
            ? "SESSIONS"
            : "NO WORKSPACE SELECTED"}
        </span>
        {archivedCount > 0 && (
          <button
            type="button"
            className={`rail-archive-toggle ${showArchived ? "active" : ""}`}
            onClick={() => setShowArchived((v) => !v)}
            title={
              showArchived
                ? "Back to active sessions"
                : `Show ${archivedCount} archived session${archivedCount === 1 ? "" : "s"}`
            }
            aria-label={showArchived ? "Show active sessions" : "Show archived sessions"}
          >
            {showArchived ? (
              <ArchiveRestore size={12} />
            ) : (
              <Archive size={12} />
            )}
            {archivedCount > 0 && <span>{archivedCount}</span>}
          </button>
        )}
      </div>

      {/*
        The list is keyed on the mode and the folder. The rows no longer
        animate in — a list that is already there is better than one that
        slides in — but the key still earns its place: it resets the scroll
        position when the folder changes, so a new folder's list starts at the
        top instead of at wherever the last one was scrolled to.
      */}
      <div className="rail-sessions-scroll" key={`${mode}:${activeWorkspace}`}>
        {mode === "code" && !currentWorkspaceObj ? (
          <div className="rail-sessions-placeholder">
            Select or add a workspace folder above to view its coding sessions.
          </div>
        ) : visibleSessions.length === 0 ? (
          <div className="rail-sessions-placeholder">
            {showArchived
              ? "Nothing archived."
              : searchQuery
              ? "No matching sessions."
              : mode === "chat"
              ? currentWorkspaceObj
                ? "No chats in this folder yet."
                : "No chats yet."
              : "No sessions in this workspace yet."}
          </div>
        ) : (
          sessionGroups.map((group) => (
            <div key={group.label} className="session-group">
              <div className="session-group-label">{group.label}</div>
              {group.sessions.map((session) => {
                const isActive = session.id === activeSessionId;
                const isRunning = session.id === runningSessionId;
                const isEditing = editingSessionId === session.id;

                if (isEditing) {
                  return (
                    <div key={session.id} className="session-edit-row">
                      <input
                        type="text"
                        value={editingTitle}
                        onChange={(e) => setEditingTitle(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") commitRename();
                          if (e.key === "Escape") setEditingSessionId(null);
                        }}
                        onBlur={commitRename}
                        autoFocus
                      />
                      <button
                        type="button"
                        className="ws-action-btn"
                        onClick={commitRename}
                        aria-label="Save title"
                      >
                        <Check size={12} />
                      </button>
                    </div>
                  );
                }

                return (
                  <div
                    key={session.id}
                    className={`session-item ${isActive ? "active" : ""} ${
                      showArchived ? "archived" : ""
                    }`}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      e.stopPropagation();
                      openContextMenu(e.clientX, e.clientY, [
                        {
                          label: "Open",
                          icon: <MessageSquare size={14} />,
                          onClick: () => onSelectSession(session),
                        },
                        ...(showArchived
                          ? [
                              {
                                label: "Restore",
                                icon: <ArchiveRestore size={14} />,
                                onClick: () => onUnarchiveSession(session.id),
                              },
                            ]
                          : [
                              {
                                label: "Rename",
                                icon: <Pencil size={14} />,
                                onClick: () => startRename(session),
                              },
                              {
                                label: "Archive",
                                icon: <Archive size={14} />,
                                onClick: () => onArchiveSession(session.id),
                              },
                            ]),
                        {
                          label: "Delete",
                          icon: <Trash2 size={14} />,
                          danger: true,
                          onClick: () => onDeleteSession(session.id),
                        },
                      ]);
                    }}
                  >
                    <button
                      type="button"
                      className="session-select"
                      onClick={() => onSelectSession(session)}
                      title={session.title}
                    >
                      {isRunning ? (
                        <MessageSquare
                          size={12}
                          fill="currentColor"
                          className="session-running-icon"
                        />
                      ) : (
                        <MessageSquare size={12} />
                      )}
                      <span className="session-title">{session.title}</span>
                    </button>
                    <div className="session-actions">
                      {showArchived ? (
                        <button
                          type="button"
                          className="ws-action-btn"
                          onClick={() => onUnarchiveSession(session.id)}
                          title="Restore"
                          aria-label="Restore from archive"
                        >
                          <ArchiveRestore size={11} />
                        </button>
                      ) : (
                        <>
                          <button
                            type="button"
                            className="ws-action-btn"
                            onClick={() => startRename(session)}
                            title="Rename"
                            aria-label="Rename"
                          >
                            <Pencil size={11} />
                          </button>
                          <button
                            type="button"
                            className="ws-action-btn"
                            onClick={() => onArchiveSession(session.id)}
                            title="Archive"
                            aria-label="Archive"
                          >
                            <Archive size={11} />
                          </button>
                        </>
                      )}
                      <button
                        type="button"
                        className="ws-action-btn ws-action-danger"
                        onClick={() => onDeleteSession(session.id)}
                        title="Delete"
                        aria-label="Delete"
                      >
                        <Trash2 size={11} />
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          ))
        )}
      </div>

      <div className="rail-footer">
        <div className="rail-privacy-pill">
          <ShieldCheck size={13} />
          <span>
            {formatLocalRuntimePill(
              ollamaReady,
              colibriReady,
              externalProviderCount
            )}
          </span>
        </div>
        <button
          type="button"
          className={`rail-settings-btn ${settingsActive ? "active" : ""}`}
          onClick={onOpenSettings}
        >
          <Settings size={15} />
          <span>Settings</span>
          <span className="rail-version">v0.3.4</span>
        </button>
      </div>
    </aside>
  );
});

export default WorkspaceRail;
