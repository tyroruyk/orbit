import { memo, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  BookOpen,
  Check,
  ChevronDown,
  ChevronRight,
  ExternalLink,
  FileDiff,
  FileText,
  Folder,
  FolderOpen,
  Search,
  Shield,
  Sliders,
  Trash2,
  X,
  Zap,
} from "lucide-react";
import {
  isMemoryEditable,
  memoryStatusLabel,
  type ProjectMemory,
} from "../../lib/agentMemory";
import {
  MAX_THRESHOLD_PERCENT,
  MIN_THRESHOLD_PERCENT,
  autoCompactDescription,
  clampAutoCompactThreshold,
  defaultAutoCompactPolicy,
  normalizeAutoCompactPolicy,
  type AutoCompactPolicy,
} from "../../lib/autoCompact";
import {
  formatRules,
  parseRules,
  type PermissionSet,
} from "../../lib/permissions";
import type {
  AppMode,
  CommandMode,
  InspectorTab,
  PendingApproval,
  PlaybookEntry,
  WorkspaceFileEntry,
} from "../../lib/types";
import ApprovalCard from "../console/ApprovalCard";
import SearchPanel from "./SearchPanel";
import SummaryPanel from "./SummaryPanel";
import VersionPanel from "./VersionPanel";

type InspectorDrawerProps = {
  workspace: string;
  mode: AppMode;
  activeTab: InspectorTab;
  workspaceFiles: WorkspaceFileEntry[];
  pendingApprovals: PendingApproval[];
  commandMode: CommandMode;
  playbookNonce: number;
  onTabChange: (tab: InspectorTab) => void;
  onResolveApproval: (
    approval: PendingApproval,
    approved: boolean,
    allowForSession?: boolean
  ) => void;
  onMentionFile: (relativePath: string) => void;
  onCommandModeChange: (mode: CommandMode) => void;
};

type FileTreeNode = {
  name: string;
  path: string;
  folders: FileTreeNode[];
  files: WorkspaceFileEntry[];
  totalFiles: number;
};

function buildFileTree(entries: WorkspaceFileEntry[]): FileTreeNode {
  type MutableNode = {
    name: string;
    path: string;
    folders: Map<string, MutableNode>;
    files: WorkspaceFileEntry[];
  };

  const root: MutableNode = {
    name: "",
    path: "",
    folders: new Map(),
    files: [],
  };

  for (const entry of entries) {
    const parts = entry.path.split("/").filter(Boolean);
    if (parts.length === 0) continue;

    let current = root;
    for (let i = 0; i < parts.length - 1; i++) {
      const seg = parts[i];
      const nextPath = current.path ? `${current.path}/${seg}` : seg;
      let child = current.folders.get(seg);
      if (!child) {
        child = {
          name: seg,
          path: nextPath,
          folders: new Map(),
          files: [],
        };
        current.folders.set(seg, child);
      }
      current = child;
    }
    current.files.push(entry);
  }

  function finalize(node: MutableNode): FileTreeNode {
    const folders = Array.from(node.folders.values())
      .map(finalize)
      .sort((a, b) => a.name.localeCompare(b.name));
    const files = [...node.files].sort((a, b) =>
      a.name.localeCompare(b.name)
    );
    const totalFiles =
      files.length + folders.reduce((sum, f) => sum + f.totalFiles, 0);
    return {
      name: node.name,
      path: node.path,
      folders,
      files,
      totalFiles,
    };
  }

  return finalize(root);
}

const EMPTY_PERMISSIONS: PermissionSet = { allow: [], ask: [], deny: [] };

const InspectorDrawer = memo(function InspectorDrawer({
  workspace,
  mode,
  activeTab,
  workspaceFiles,
  pendingApprovals,
  commandMode,
  playbookNonce,
  onTabChange,
  onResolveApproval,
  onMentionFile,
  onCommandModeChange,
}: InspectorDrawerProps) {
  const [fileFilter, setFileFilter] = useState("");
  const [expandedDirs, setExpandedDirs] = useState<Set<string>>(() => new Set());
  const [playbookOpen, setPlaybookOpen] = useState(false);
  const [playbook, setPlaybook] = useState<PlaybookEntry[]>([]);
  const [memory, setMemory] = useState<ProjectMemory>({
    content: "",
    source: "none",
    path: null,
    editable: true,
  });
  const [memoryDraft, setMemoryDraft] = useState("");
  const [permDraft, setPermDraft] = useState<PermissionSet>(EMPTY_PERMISSIONS);
  const [autoCompactDraft, setAutoCompactDraft] =
    useState<AutoCompactPolicy>(defaultAutoCompactPolicy());
  const [savingNotice, setSavingNotice] = useState<string | null>(null);

  // Reset expanded folders when workspace changes.
  useEffect(() => {
    setExpandedDirs(new Set());
  }, [workspace]);

  useEffect(() => {
    if (!workspace || activeTab !== "harness") return;
    let cancelled = false;

    void invoke<PlaybookEntry[]>("list_agent_playbook", { workspace })
      .then((entries) => {
        if (!cancelled) setPlaybook(entries);
      })
      .catch(() => {
        if (!cancelled) setPlaybook([]);
      });

    void invoke<ProjectMemory>("get_agent_project_memory", { workspace })
      .then((mem) => {
        if (!cancelled) {
          setMemory(mem);
          setMemoryDraft(mem.content);
        }
      })
      .catch(() => {});

    void invoke<PermissionSet>("get_agent_permissions", { workspace })
      .then((perms) => {
        if (!cancelled) setPermDraft(perms);
      })
      .catch(() => {});

    void invoke<AutoCompactPolicy>("get_agent_auto_compact", { workspace })
      .then((policy) => {
        if (!cancelled) setAutoCompactDraft(normalizeAutoCompactPolicy(policy));
      })
      .catch(() => {
        // Reset to the default, so switching workspaces never leaves the
        // previous workspace's setting on screen.
        if (!cancelled) setAutoCompactDraft(defaultAutoCompactPolicy());
      });

    return () => {
      cancelled = true;
    };
  }, [workspace, activeTab, playbookNonce]);

  const filteredEntries = useMemo(() => {
    const needle = fileFilter.trim().toLowerCase();
    if (!needle) return workspaceFiles;
    return workspaceFiles.filter((f) => f.path.toLowerCase().includes(needle));
  }, [workspaceFiles, fileFilter]);

  const fileTree = useMemo(
    () => buildFileTree(filteredEntries),
    [filteredEntries]
  );

  const isFiltering = fileFilter.trim().length > 0;

  function toggleDir(path: string) {
    setExpandedDirs((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  }

  async function updatePlaybook(id: string, status: "active" | "rejected") {
    try {
      await invoke("set_agent_playbook_status", { id, status });
      setPlaybook((prev) =>
        prev.map((e) => (e.id === id ? { ...e, status } : e))
      );
    } catch {
      // Ignore transient errors.
    }
  }

  async function deletePlaybook(id: string) {
    try {
      await invoke("delete_agent_playbook_entry", { id });
      setPlaybook((prev) => prev.filter((e) => e.id !== id));
    } catch {
      // Ignore transient errors.
    }
  }

  async function saveHarnessConfig() {
    if (!workspace) return;
    setSavingNotice(null);
    try {
      await invoke("set_agent_permissions", {
        workspace,
        permissions: permDraft,
      });
      await invoke("set_agent_auto_compact", {
        workspace,
        policy: normalizeAutoCompactPolicy(autoCompactDraft),
      });
      if (isMemoryEditable(memory)) {
        const updated = await invoke<ProjectMemory | null>(
          "set_agent_project_memory",
          {
            workspace,
            content: memoryDraft,
          }
        );
        if (updated) {
          setMemory(updated);
        }
      }
      setSavingNotice("Saved workspace rules & instructions.");
      window.setTimeout(() => setSavingNotice(null), 2200);
    } catch (error) {
      setSavingNotice(`Save failed: ${String(error)}`);
    }
  }

  async function handleOpenFile(relativePath: string) {
    try {
      await invoke("open_workspace_file", { workspace, relativePath });
    } catch {
      // Ignore open failures.
    }
  }

  function renderFolderNode(node: FileTreeNode, depth: number) {
    const isOpen = isFiltering || expandedDirs.has(node.path);
    return (
      <div key={node.path} className="inspector-tree-group">
        <button
          type="button"
          className="inspector-tree-folder"
          style={{ paddingLeft: `${depth * 11 + 4}px` }}
          onClick={() => toggleDir(node.path)}
          aria-expanded={isOpen}
          title={node.path}
        >
          {isOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          {isOpen ? <FolderOpen size={13} /> : <Folder size={13} />}
          <span className="inspector-tree-name">{node.name}</span>
          <small className="inspector-tree-count">{node.totalFiles}</small>
        </button>

        {isOpen && (
          <div className="inspector-tree-children">
            {node.folders.map((sub) => renderFolderNode(sub, depth + 1))}
            {node.files.map((file) => renderFileRow(file, depth + 1))}
          </div>
        )}
      </div>
    );
  }

  function renderFileRow(file: WorkspaceFileEntry, depth: number) {
    return (
      <div
        key={file.path}
        className="inspector-file-row"
        style={{ paddingLeft: `${depth * 11 + 14}px` }}
      >
        <button
          type="button"
          className="inspector-file-btn"
          onClick={() => onMentionFile(`@${file.path}`)}
          title={`Mention @${file.path} in prompt`}
        >
          <FileText size={12} />
          <span>{file.name}</span>
        </button>
        <button
          type="button"
          className="ws-action-btn inspector-file-open"
          onClick={() => void handleOpenFile(file.path)}
          title={`Open ${file.path}`}
          aria-label={`Open ${file.name}`}
        >
          <ExternalLink size={11} />
        </button>
      </div>
    );
  }

  const proposedCount = useMemo(
    () => playbook.filter((p) => p.status === "proposed").length,
    [playbook]
  );

  return (
    <aside className="inspector-drawer" aria-label="Workspace Inspector">
      <div className="inspector-header">
        <div className="inspector-tabs" role="tablist">
          {/* Code mode reviews edits and configures the harness; Chat mode
              researches the workspace instead, so it gets Summary + Search. */}
          {mode === "code" ? (
            <>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === "changes"}
                className={`inspector-tab ${activeTab === "changes" ? "active" : ""}`}
                onClick={() => onTabChange("changes")}
              >
                <FileDiff size={13} />
                <span>Version</span>
                {pendingApprovals.length > 0 && (
                  <span className="inspector-tab-count">
                    {pendingApprovals.length}
                  </span>
                )}
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === "files"}
                className={`inspector-tab ${activeTab === "files" ? "active" : ""}`}
                onClick={() => onTabChange("files")}
              >
                <FolderOpen size={13} />
                <span>Files</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === "harness"}
                className={`inspector-tab ${activeTab === "harness" ? "active" : ""}`}
                onClick={() => onTabChange("harness")}
              >
                <Sliders size={13} />
                <span>Harness</span>
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === "summary"}
                className={`inspector-tab ${activeTab === "summary" ? "active" : ""}`}
                onClick={() => onTabChange("summary")}
              >
                <BookOpen size={13} />
                <span>Summary</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === "files"}
                className={`inspector-tab ${activeTab === "files" ? "active" : ""}`}
                onClick={() => onTabChange("files")}
              >
                <FolderOpen size={13} />
                <span>Files</span>
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={activeTab === "search"}
                className={`inspector-tab ${activeTab === "search" ? "active" : ""}`}
                onClick={() => onTabChange("search")}
              >
                <Search size={13} />
                <span>Search</span>
              </button>
            </>
          )}
        </div>
      </div>

      <div
        className={`inspector-body ${activeTab === "changes" ? "inspector-body-split" : ""}`}
      >
        {/*
          The pane is keyed on the tab and the mode. The mode is part of the
          key because the two modes show different tabs — landing on "files"
          in Chat is a different panel from "files" in Code — so the remount
          is what keeps the two apart.
        */}
        <div className="inspector-pane-host" key={`${mode}:${activeTab}`}>
        {activeTab === "changes" && (
          <VersionPanel
            workspace={workspace}
            pendingApprovalCount={pendingApprovals.length}
            approvalsSlot={
              pendingApprovals.length === 0 ? (
                <div className="inspector-empty">
                  <FileDiff size={22} />
                  <p>No pending file diffs or command approvals.</p>
                  <small>
                    File edits and guarded commands appear here for line-by-line
                    review.
                  </small>
                </div>
              ) : (
                pendingApprovals.map((approval) => (
                  <ApprovalCard
                    key={approval.id}
                    approval={approval}
                    onResolve={onResolveApproval}
                  />
                ))
              )
            }
          />
        )}

        {activeTab === "files" && (
          <div className="inspector-pane">
            <div className="inspector-search">
              <Search size={13} />
              <input
                type="text"
                value={fileFilter}
                onChange={(e) => setFileFilter(e.target.value)}
                placeholder="Filter files..."
              />
              {fileFilter && (
                <button
                  type="button"
                  className="rail-search-clear"
                  onClick={() => setFileFilter("")}
                  aria-label="Clear file filter"
                >
                  <X size={12} />
                </button>
              )}
            </div>

            <div className="inspector-file-list">
              {fileTree.totalFiles === 0 ? (
                <div className="inspector-empty">
                  <FolderOpen size={20} />
                  <p>No files found in this workspace.</p>
                </div>
              ) : (
                <>
                  {fileTree.folders.map((folder) =>
                    renderFolderNode(folder, 0)
                  )}
                  {fileTree.files.map((file) => renderFileRow(file, 0))}
                </>
              )}
            </div>
          </div>
        )}

        {activeTab === "summary" && mode === "chat" && (
          <SummaryPanel workspace={workspace} onOpenFile={handleOpenFile} />
        )}

        {activeTab === "search" && mode === "chat" && (
          <SearchPanel workspace={workspace} onOpenFile={handleOpenFile} />
        )}

        {activeTab === "harness" && (
          <div className="inspector-pane inspector-harness-pane">
            {/* Collapsed by default Evolving Playbook section */}
            <section className="inspector-section">
              <button
                type="button"
                className="inspector-collapsible-trigger"
                onClick={() => setPlaybookOpen((v) => !v)}
                aria-expanded={playbookOpen}
              >
                {playbookOpen ? (
                  <ChevronDown size={13} />
                ) : (
                  <ChevronRight size={13} />
                )}
                <Zap size={13} />
                <span>Evolving Playbook</span>
                <span className="inspector-collapsible-badge">
                  {proposedCount > 0 ? `${proposedCount} new` : playbook.length}
                </span>
              </button>

              {playbookOpen &&
                (playbook.length === 0 ? (
                  <p className="inspector-muted">
                    Verified build/test commands and recovery lessons are mined
                    here automatically after turns.
                  </p>
                ) : (
                  <div className="playbook-list">
                    {playbook.map((entry) => (
                      <div key={entry.id} className="playbook-card">
                        <div className="playbook-card-top">
                          <span className="playbook-badge">
                            {entry.category}
                          </span>
                          <span
                            className={`playbook-status status-${entry.status}`}
                          >
                            {entry.status}
                          </span>
                        </div>
                        <p className="playbook-lesson">{entry.lesson}</p>
                        <div className="playbook-actions">
                          {entry.status !== "active" && (
                            <button
                              type="button"
                              className="playbook-btn"
                              onClick={() =>
                                void updatePlaybook(entry.id, "active")
                              }
                            >
                              <Check size={11} /> Approve
                            </button>
                          )}
                          {entry.status !== "rejected" && (
                            <button
                              type="button"
                              className="playbook-btn"
                              onClick={() =>
                                void updatePlaybook(entry.id, "rejected")
                              }
                            >
                              <X size={11} /> Dismiss
                            </button>
                          )}
                          <button
                            type="button"
                            className="playbook-btn playbook-btn-danger"
                            onClick={() => void deletePlaybook(entry.id)}
                            aria-label="Delete lesson"
                          >
                            <Trash2 size={11} />
                          </button>
                        </div>
                      </div>
                    ))}
                  </div>
                ))}
            </section>

            <section className="inspector-section">
              <div className="inspector-section-title">
                <Shield size={13} />
                <span>Command Mode &amp; Permissions</span>
              </div>
              <div className="mode-pills">
                {(["autopilot", "approve", "rules"] as CommandMode[]).map(
                  (m) => (
                    <button
                      key={m}
                      type="button"
                      className={`mode-pill ${commandMode === m ? "active" : ""}`}
                      onClick={() => onCommandModeChange(m)}
                    >
                      {m === "autopilot"
                        ? "Autopilot"
                        : m === "approve"
                        ? "Approve"
                        : "Rules"}
                    </button>
                  )
                )}
              </div>

              <label className="inspector-field">
                <span>Allow rules (one per line)</span>
                <textarea
                  rows={2}
                  value={formatRules(permDraft.allow)}
                  onChange={(e) =>
                    setPermDraft((p) => ({
                      ...p,
                      allow: parseRules(e.target.value),
                    }))
                  }
                  placeholder="run_command(cargo test*)"
                />
              </label>

              <label className="inspector-field">
                <span>Deny rules (one per line)</span>
                <textarea
                  rows={2}
                  value={formatRules(permDraft.deny)}
                  onChange={(e) =>
                    setPermDraft((p) => ({
                      ...p,
                      deny: parseRules(e.target.value),
                    }))
                  }
                  placeholder="run_command(rm -rf *)"
                />
              </label>
            </section>

            <section className="inspector-section">
              <div className="inspector-section-title">
                <Sliders size={13} />
                <span>Auto-Compact</span>
              </div>
              <div className="mode-pills">
                {(["off", "on"] as const).map((value) => (
                  <button
                    key={value}
                    type="button"
                    className={`mode-pill ${
                      autoCompactDraft.enabled === (value === "on") ? "active" : ""
                    }`}
                    onClick={() =>
                      setAutoCompactDraft((policy) => ({ ...policy, enabled: value === "on" }))
                    }
                  >
                    {value === "on" ? "On" : "Off"}
                  </button>
                ))}
              </div>

              <label className="inspector-field inspector-field-inline">
                <span>Compact at</span>
                <input
                  type="number"
                  min={MIN_THRESHOLD_PERCENT}
                  max={MAX_THRESHOLD_PERCENT}
                  step={1}
                  value={autoCompactDraft.thresholdPercent}
                  disabled={!autoCompactDraft.enabled}
                  onChange={(e) =>
                    setAutoCompactDraft((policy) => ({
                      ...policy,
                      thresholdPercent: clampAutoCompactThreshold(
                        Number.parseInt(e.target.value, 10)
                      ),
                    }))
                  }
                />
                <span className="inspector-unit">% of context</span>
              </label>

              <small className="inspector-muted">
                {autoCompactDescription(autoCompactDraft)}
              </small>
            </section>

            <section className="inspector-section">
              <div className="inspector-section-title">
                <FileText size={13} />
                <span>Workspace Instructions</span>
              </div>
              <small className="inspector-muted">
                {memoryStatusLabel(memory)}
              </small>
              <textarea
                rows={4}
                value={memoryDraft}
                disabled={!isMemoryEditable(memory)}
                onChange={(e) => setMemoryDraft(e.target.value)}
                placeholder="Standing conventions for this workspace (or place ORBIT.md / CLAUDE.md in the folder root)..."
              />
            </section>

            <div className="inspector-save-row">
              <button
                type="button"
                className="primary-button"
                onClick={() => void saveHarnessConfig()}
              >
                Save Workspace Settings
              </button>
              {savingNotice && (
                <small className="inspector-notice">{savingNotice}</small>
              )}
            </div>
          </div>
        )}
        </div>
      </div>
    </aside>
  );
});

export default InspectorDrawer;
