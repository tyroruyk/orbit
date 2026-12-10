import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Check, Settings2, ShieldCheck, Trash2, X, Zap } from "lucide-react";

type PlaybookEntry = {
  id: string;
  workspace: string;
  category: string;
  lesson: string;
  evidence: string;
  status: "proposed" | "active" | "rejected";
  hitCount: number;
  updatedAt: string;
};

import {
  formatRules,
  parseRules,
  permissionSummary,
  type PermissionSet,
} from "../lib/permissions";
import {
  isMemoryEditable,
  memoryStatusLabel,
  type ProjectMemory,
} from "../lib/agentMemory";

/** How the agent handles commands and edits. */
export type CommandMode = "approve" | "autopilot" | "rules";

type AgentSettingsDialogProps = {
  open: boolean;
  workspace: string;
  mode: CommandMode;
  permissions: PermissionSet;
  permissionDraft: PermissionSet;
  projectMemory: ProjectMemory;
  memoryDraft: string;
  onModeChange: (mode: CommandMode) => void;
  onPermissionDraftChange: (draft: PermissionSet) => void;
  onMemoryDraftChange: (draft: string) => void;
  onSave: () => void;
  onClose: () => void;
};

/**
 * The agent's settings, as one dialog.
 *
 * This holds the command mode, the permission rules, and the project
 * instructions — everything that used to be spread across the toolbar and the
 * sidebar. The rules are consulted by the backend in every mode, so the mode
 * selector lives here rather than in the toolbar: picking "Rules" is a
 * statement about the rules, and the rules are what this dialog edits.
 */
export default function AgentSettingsDialog({
  open,
  workspace,
  mode,
  permissions,
  permissionDraft,
  projectMemory,
  memoryDraft,
  onModeChange,
  onPermissionDraftChange,
  onMemoryDraftChange,
  onSave,
  onClose,
}: AgentSettingsDialogProps) {
  const dialogRef = useRef<HTMLDivElement>(null);
  const [playbookEntries, setPlaybookEntries] = useState<PlaybookEntry[]>([]);

  useEffect(() => {
    if (!open || !workspace) return;
    let active = true;
    invoke<PlaybookEntry[]>("list_agent_playbook", { workspace })
      .then((entries) => {
        if (active) setPlaybookEntries(entries);
      })
      .catch(() => {
        if (active) setPlaybookEntries([]);
      });
    return () => {
      active = false;
    };
  }, [open, workspace]);

  const updatePlaybookStatus = async (
    id: string,
    status: "active" | "rejected"
  ) => {
    try {
      await invoke("set_agent_playbook_status", { id, status });
      setPlaybookEntries((current) =>
        current.map((entry) =>
          entry.id === id ? { ...entry, status } : entry
        )
      );
    } catch {
      // Ignore errors.
    }
  };

  const removePlaybookEntry = async (id: string) => {
    try {
      await invoke("delete_agent_playbook_entry", { id });
      setPlaybookEntries((current) =>
        current.filter((entry) => entry.id !== id)
      );
    } catch {
      // Ignore errors.
    }
  };

  // Escape closes the dialog. The listener is only attached while it is open,
  // so an Escape elsewhere in the app is left alone.
  useEffect(() => {
    if (!open) return;

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.stopPropagation();
        onClose();
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  // Move focus into the dialog when it opens, so the keyboard user is not
  // left behind in the composer.
  useEffect(() => {
    if (!open) return;
    const first = dialogRef.current?.querySelector<HTMLElement>(
      "textarea, button, select, input"
    );
    first?.focus();
  }, [open]);

  if (!open) return null;

  const memoryEditable = isMemoryEditable(projectMemory);

  return (
    <div
      className="agent-dialog-backdrop"
      onMouseDown={(event) => {
        // Only a press that starts on the backdrop itself closes it, so a
        // drag that ends outside a field does not discard the draft.
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        className="agent-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Agent settings"
        ref={dialogRef}
      >
        <header className="agent-dialog-header">
          <Settings2 size={14} />
          <span>Agent settings</span>
          <button
            type="button"
            className="agent-dialog-close"
            onClick={onClose}
            aria-label="Close settings"
          >
            <X size={14} />
          </button>
        </header>

        <div className="agent-dialog-body">
          <section className="agent-dialog-section">
            <div className="agent-dialog-section-header">
              <span className="agent-dialog-section-title">Mode</span>
              <span className="agent-dialog-section-hint">
                {workspace ? "For this workspace" : "Choose a workspace first"}
              </span>
            </div>

            <div
              className="agent-mode-toggle agent-mode-toggle-dialog"
              role="group"
              aria-label="Command execution mode"
            >
              <button
                type="button"
                className={`agent-mode-option ${
                  mode === "approve" ? "active" : ""
                }`}
                onClick={() => onModeChange("approve")}
                title="Ask before running shell commands"
              >
                <ShieldCheck size={13} />
                <span>Approve</span>
              </button>
              <button
                type="button"
                className={`agent-mode-option ${
                  mode === "autopilot" ? "active" : ""
                }`}
                onClick={() => onModeChange("autopilot")}
                title="Run shell commands automatically without asking"
              >
                <Zap size={13} />
                <span>Autopilot</span>
              </button>
              <button
                type="button"
                className={`agent-mode-option ${mode === "rules" ? "active" : ""}`}
                onClick={() => onModeChange("rules")}
                title="Decide with allow, ask, and deny rules"
              >
                <ShieldCheck size={13} />
                <span>Rules</span>
              </button>
            </div>

            <p className="agent-dialog-note">
              {mode === "autopilot"
                ? "Autopilot runs commands and edits automatically. A deny rule still overrides it."
                : mode === "rules"
                  ? "Rules mode decides with your allow, ask, and deny rules. With no rules set, anything that changes the system still asks."
                  : "Approve mode asks before every command and edit."}
            </p>
          </section>

          <section className="agent-dialog-section">
            <div className="agent-dialog-section-header">
              <span className="agent-dialog-section-title">Permission rules</span>
              <span className="agent-dialog-section-hint">
                {permissionSummary(permissions)}
              </span>
            </div>

            <p className="agent-dialog-note">
              Rules are checked deny, then ask, then allow — the first match
              wins, so a deny can never be overridden by a narrower allow. Tool
              names follow Claude Code: <code>Bash</code>, <code>Read</code>,{" "}
              <code>Write</code>, <code>Edit</code>.
            </p>

            {(["allow", "ask", "deny"] as const).map((bucket) => (
              <div key={bucket} className="agent-dialog-field">
                <label className="agent-dialog-label">
                  {bucket === "allow"
                    ? "Allow without asking"
                    : bucket === "ask"
                      ? "Ask first"
                      : "Never allow"}
                </label>
                <textarea
                  className="agent-dialog-textarea"
                  value={formatRules(permissionDraft[bucket])}
                  onChange={(event) =>
                    onPermissionDraftChange({
                      ...permissionDraft,
                      [bucket]: parseRules(event.target.value),
                    })
                  }
                  placeholder={
                    bucket === "deny"
                      ? "Bash(rm *)\nRead(.env)"
                      : bucket === "ask"
                        ? "Bash(git push *)"
                        : "Bash(git *)\nBash(npm run *)"
                  }
                  rows={3}
                />
              </div>
            ))}
          </section>

          <section className="agent-dialog-section">
            <div className="agent-dialog-section-header">
              <span className="agent-dialog-section-title">
                Project instructions
              </span>
              <span className="agent-dialog-section-hint">
                {memoryStatusLabel(projectMemory)}
              </span>
            </div>

            {projectMemory.source === "discovered" && (
              <p className="agent-dialog-note">
                Found in {projectMemory.path}. Edit it there — ORBIT does not write
                to your project.
              </p>
            )}

            <textarea
              className="agent-dialog-textarea"
              value={memoryDraft}
              onChange={(event) => onMemoryDraftChange(event.target.value)}
              placeholder={
                "Conventions, build commands, layout notes…\n\nFor example:\n- Use tabs, not spaces.\n- Run tests with `npm test`.\n- The API lives in src/lib."
              }
              rows={7}
              readOnly={!memoryEditable}
            />

            {!memoryEditable && (
              <p className="agent-dialog-note">
                These instructions come from your project file, so they are
                read-only here.
              </p>
            )}
          </section>

          <section className="agent-dialog-section">
            <div className="agent-dialog-section-header">
              <span className="agent-dialog-section-title">
                Evolving Playbook
              </span>
              <span className="agent-dialog-section-hint">
                {playbookEntries.filter((e) => e.status === "active").length} active ·{" "}
                {playbookEntries.filter((e) => e.status === "proposed").length} proposed
              </span>
            </div>

            {playbookEntries.length === 0 ? (
              <p className="agent-dialog-note">
                Verified build and test commands learned during agent turns will
                appear here for 1-click approval.
              </p>
            ) : (
              <div className="agent-playbook-list">
                {playbookEntries.map((entry) => (
                  <div key={entry.id} className="agent-playbook-item">
                    <div className="agent-playbook-main">
                      <div className="agent-playbook-lesson">
                        <strong>[{entry.category}]</strong> {entry.lesson}
                      </div>
                      <div className="agent-playbook-meta">
                        {entry.status} · seen {entry.hitCount}× · {entry.evidence}
                      </div>
                    </div>
                    <div className="agent-playbook-actions">
                      {entry.status !== "active" && (
                        <button
                          type="button"
                          className="agent-dialog-cancel agent-playbook-btn"
                          onClick={() => updatePlaybookStatus(entry.id, "active")}
                          title="Approve and inject into future sessions"
                        >
                          <Check size={12} />
                        </button>
                      )}
                      {entry.status === "proposed" && (
                        <button
                          type="button"
                          className="agent-dialog-cancel agent-playbook-btn"
                          onClick={() => updatePlaybookStatus(entry.id, "rejected")}
                          title="Dismiss lesson"
                        >
                          <X size={12} />
                        </button>
                      )}
                      <button
                        type="button"
                        className="agent-dialog-cancel agent-playbook-btn"
                        onClick={() => removePlaybookEntry(entry.id)}
                        title="Delete entry"
                      >
                        <Trash2 size={12} />
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </section>
        </div>

        <footer className="agent-dialog-footer">
          <button type="button" className="agent-dialog-cancel" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="agent-dialog-save"
            onClick={onSave}
            disabled={!workspace}
          >
            Save settings
          </button>
        </footer>
      </div>
    </div>
  );
}
