import { memo } from "react";
import { Code2, Folder, MessageSquare, PanelRight, RefreshCw } from "lucide-react";
import type {
  AppMode,
  InspectorTab,
  TopbarIndexStats,
  WorkspaceEntry,
} from "../../lib/types";

type ConsoleTopbarProps = {
  mode: AppMode;
  sessionTitle: string | null;
  workspace: WorkspaceEntry | null;
  graphStats: TopbarIndexStats | null;
  isBuildingGraph: boolean;
  inspectorOpen: boolean;
  pendingApprovalCount: number;
  onRebuildGraph: () => void;
  onToggleInspector: (tab?: InspectorTab) => void;
  onOpenPalette: () => void;
  onAddWorkspace: () => void;
};

const ConsoleTopbar = memo(function ConsoleTopbar({
  mode,
  sessionTitle,
  workspace,
  graphStats,
  isBuildingGraph,
  inspectorOpen,
  pendingApprovalCount,
  onRebuildGraph,
  onToggleInspector,
  onOpenPalette,
  onAddWorkspace,
}: ConsoleTopbarProps) {
  // Both modes name the current session in the top bar. Code mode uses the
  // Code2 icon, matching the rail's mode tabs.
  const sessionLabel =
    sessionTitle ?? (mode === "code" ? "New session" : "New chat");

  return (
    <header className="console-topbar">
      <div className="topbar-left">
        <div className="topbar-session-title">
          {mode === "code" ? <Code2 size={13} /> : <MessageSquare size={13} />}
          <span>{sessionLabel}</span>
        </div>

        {workspace ? (
          <>
            <button
              type="button"
              className="topbar-ws-pill"
              onClick={onOpenPalette}
              title={`${workspace.path} — Press ⌘K to switch`}
            >
              <Folder size={13} />
              <span>{workspace.name}</span>
              <kbd>⌘K</kbd>
            </button>

            {graphStats && (
              <button
                type="button"
                className="topbar-graph-pill"
                onClick={onRebuildGraph}
                disabled={isBuildingGraph}
                title={
                  graphStats.kind === "search"
                    ? "Workspace Search Index (click to refresh)"
                    : "Tree-Sitter Code Graph (click to refresh)"
                }
              >
                <RefreshCw size={11} className={isBuildingGraph ? "spin" : ""} />
                <span>
                  {graphStats.kind === "search"
                    ? `${graphStats.indexed} / ${graphStats.totalFiles} indexed`
                    : `${graphStats.files} files · ${graphStats.symbols} symbols`}
                </span>
              </button>
            )}
          </>
        ) : (
          <button
            type="button"
            className="topbar-ws-pill"
            onClick={onAddWorkspace}
          >
            <Folder size={13} />
            <span>Select workspace folder...</span>
          </button>
        )}
      </div>

      <div className="topbar-right">
        {workspace && (
          <button
            type="button"
            className={`icon-button topbar-inspector-btn ${
              inspectorOpen ? "active" : ""
            }`}
            onClick={() => onToggleInspector()}
            title="Toggle Inspector (⌘\)"
            aria-label="Toggle Inspector"
          >
            <PanelRight size={16} />
            {pendingApprovalCount > 0 && (
              <span className="inspector-badge">{pendingApprovalCount}</span>
            )}
          </button>
        )}
      </div>
    </header>
  );
});

export default ConsoleTopbar;
