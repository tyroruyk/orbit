import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  ChevronDown,
  ChevronRight,
  Download,
  FolderOpen,
  Plus,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { notifySkillsChanged } from "../../lib/skills";
import type { SkillInfo, SkillScope } from "../../lib/types";

type SkillsSectionProps = {
  workspacePath: string | null;
};

export default function SkillsSection({ workspacePath }: SkillsSectionProps) {
  const [skills, setSkills] = useState<SkillInfo[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [listOpen, setListOpen] = useState(false);

  const [gitSource, setGitSource] = useState("");
  const [installScope, setInstallScope] = useState<SkillScope>("global");

  const [showCreate, setShowCreate] = useState(false);
  const [newName, setNewName] = useState("");
  const [newDesc, setNewDesc] = useState("");
  const [newBody, setNewBody] = useState("");

  const effectiveScope: SkillScope =
    installScope === "workspace" && !workspacePath ? "global" : installScope;

  const loadSkills = useCallback(async () => {
    setLoading(true);
    try {
      const list = await invoke<SkillInfo[]>("list_agent_skills", {
        workspace: workspacePath,
      });
      setSkills(list);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [workspacePath]);

  useEffect(() => {
    void loadSkills();
  }, [loadSkills]);

  async function handleToggle(skill: SkillInfo) {
    setError(null);
    setNotice(null);
    const nextEnabled = !skill.enabled;
    setSkills((prev) =>
      prev.map((s) => (s.key === skill.key ? { ...s, enabled: nextEnabled } : s))
    );
    try {
      await invoke("toggle_agent_skill", {
        skillKey: skill.key,
        enabled: nextEnabled,
      });
      notifySkillsChanged();
    } catch (e) {
      setError(String(e));
      void loadSkills();
    }
  }

  async function handleInstallGit() {
    const trimmed = gitSource.trim();
    if (!trimmed) return;
    setBusy("git");
    setError(null);
    setNotice(null);
    try {
      const installed = await invoke<SkillInfo[]>("install_skill_from_git", {
        source: trimmed,
        scope: effectiveScope,
        workspace: workspacePath,
      });
      setGitSource("");
      setNotice(
        `Installed ${installed.length} skill${installed.length === 1 ? "" : "s"} (${installed
          .map((s) => s.name)
          .join(", ")}).`
      );
      await loadSkills();
      notifySkillsChanged();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  async function handleImportFolder() {
    setError(null);
    setNotice(null);
    try {
      const selected = await openDialog({
        directory: true,
        multiple: false,
        title: "Select a Skill Folder (containing SKILL.md)",
      });
      if (!selected || typeof selected !== "string") return;
      setBusy("folder");
      const installed = await invoke<SkillInfo[]>("install_skill_from_folder", {
        folderPath: selected,
        scope: effectiveScope,
        workspace: workspacePath,
      });
      setNotice(
        `Imported ${installed.length} skill${installed.length === 1 ? "" : "s"} (${installed
          .map((s) => s.name)
          .join(", ")}).`
      );
      await loadSkills();
      notifySkillsChanged();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  async function handleCreateSkill() {
    setBusy("create");
    setError(null);
    setNotice(null);
    try {
      const created = await invoke<SkillInfo>("create_agent_skill", {
        name: newName,
        description: newDesc,
        body: newBody,
        scope: effectiveScope,
        workspace: workspacePath,
      });
      setNewName("");
      setNewDesc("");
      setNewBody("");
      setShowCreate(false);
      setNotice(`Created skill '${created.name}'.`);
      await loadSkills();
      notifySkillsChanged();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  async function handleRemove(skill: SkillInfo) {
    setBusy(skill.key);
    setError(null);
    setNotice(null);
    try {
      await invoke("remove_agent_skill", {
        dirPath: skill.dirPath,
        workspace: workspacePath,
      });
      setNotice(`Removed skill '${skill.name}'.`);
      await loadSkills();
      notifySkillsChanged();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  return (
    <section id="settings-skills" className="settings-section">
      <div className="settings-section-head">
        <h2>Agent Skills</h2>
        <p>
          Install reusable <code>SKILL.md</code> workflows compatible with Claude
          Code and the Agent Skills standard. ORBIT also auto-discovers skills in{" "}
          <code>~/.claude/skills</code> and <code>.claude/skills</code>.
        </p>
      </div>

      {/* Install destination scope */}
      <div className="settings-row">
        <div className="settings-row-label">
          <strong>Install scope</strong>
          <span>
            Where newly installed or created skills are saved.
          </span>
        </div>
        <div className="settings-row-control">
          <div className="segmented-control" role="radiogroup" aria-label="Install scope">
            <button
              type="button"
              role="radio"
              aria-checked={effectiveScope === "global"}
              className={`segmented-btn ${effectiveScope === "global" ? "active" : ""}`}
              onClick={() => setInstallScope("global")}
            >
              Global
            </button>
            <button
              type="button"
              role="radio"
              aria-checked={effectiveScope === "workspace"}
              className={`segmented-btn ${effectiveScope === "workspace" ? "active" : ""}`}
              disabled={!workspacePath}
              title={workspacePath ? `Install into ${workspacePath}/.orbit/skills` : "Open a workspace first"}
              onClick={() => setInstallScope("workspace")}
            >
              Workspace
            </button>
          </div>
        </div>
      </div>

      {/* Install from GitHub / Git URL */}
      <div className="settings-row settings-row-stack">
        <div className="settings-row-label">
          <strong>Install from GitHub or Git URL</strong>
          <span>
            Enter <code>owner/repo</code>, <code>owner/repo/path/to/skill</code>, or a full Git URL.
          </span>
        </div>
        <div className="skills-install-bar">
          <input
            type="text"
            className="skills-input"
            placeholder="e.g. anthropics/skills or https://github.com/user/my-skill"
            value={gitSource}
            onChange={(e) => setGitSource(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !busy) void handleInstallGit();
            }}
            disabled={busy !== null}
          />
          <button
            type="button"
            className="primary-button"
            onClick={() => void handleInstallGit()}
            disabled={busy !== null || !gitSource.trim()}
          >
            <Download size={13} />
            <span>{busy === "git" ? "Installing…" : "Install"}</span>
          </button>
          <button
            type="button"
            className="secondary-button"
            onClick={() => void handleImportFolder()}
            disabled={busy !== null}
            title="Import a local folder containing SKILL.md"
          >
            <FolderOpen size={13} />
            <span>{busy === "folder" ? "Importing…" : "Import folder"}</span>
          </button>
          <button
            type="button"
            className="secondary-button"
            onClick={() => setShowCreate((v) => !v)}
            disabled={busy !== null}
          >
            <Plus size={13} />
            <span>New skill</span>
          </button>
        </div>
      </div>

      {/* Inline Create Skill form */}
      {showCreate && (
        <div className="skills-create-card">
          <div className="skills-create-grid">
            <input
              type="text"
              className="skills-input"
              placeholder="skill-name (lowercase, hyphens)"
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
            />
            <input
              type="text"
              className="skills-input"
              placeholder="Short description (when the agent should use this skill)"
              value={newDesc}
              onChange={(e) => setNewDesc(e.target.value)}
            />
          </div>
          <textarea
            className="skills-textarea"
            rows={5}
            placeholder="# Instructions&#10;Step-by-step markdown instructions for the agent…"
            value={newBody}
            onChange={(e) => setNewBody(e.target.value)}
          />
          <div className="skills-create-actions">
            <button
              type="button"
              className="secondary-button"
              onClick={() => setShowCreate(false)}
              disabled={busy === "create"}
            >
              Cancel
            </button>
            <button
              type="button"
              className="primary-button"
              onClick={() => void handleCreateSkill()}
              disabled={busy === "create" || !newName.trim() || !newDesc.trim()}
            >
              {busy === "create" ? "Creating…" : "Create SKILL.md"}
            </button>
          </div>
        </div>
      )}

      {notice && <p className="skills-notice">{notice}</p>}
      {error && <p className="skills-error">{error}</p>}

      {/* Installed skills list */}
      <div className="settings-row settings-row-stack">
        <div className="skills-list-header">
          <button
            type="button"
            className="skills-disclosure-toggle"
            onClick={() => setListOpen((v) => !v)}
            aria-expanded={listOpen}
          >
            {listOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
            <strong>Installed skills ({skills.length})</strong>
          </button>
          <button
            type="button"
            className="secondary-button"
            onClick={() => void loadSkills()}
            disabled={loading}
          >
            <RefreshCw size={12} className={loading ? "spin" : ""} />
            <span>Refresh</span>
          </button>
        </div>

        {listOpen &&
          (loading ? (
            <p className="skills-empty">Scanning skill directories…</p>
          ) : skills.length === 0 ? (
            <p className="skills-empty">
              No skills installed yet. Install one from GitHub, import a local
              folder, or create a new <code>SKILL.md</code> above.
            </p>
          ) : (
            <div className="skills-list">
              {skills.map((skill) => (
                <div
                  key={skill.key}
                  className={`skills-item${skill.enabled ? "" : " disabled"}`}
                >
                  <div className="skills-item-main">
                    <div className="skills-item-title">
                      <code>/{skill.name}</code>
                      <span className="skills-badge">
                        {skill.scope === "workspace" ? "Workspace" : "Global"}
                      </span>
                      <span className="skills-badge">
                        {skill.source === "claude" ? "Claude" : "ORBIT"}
                      </span>
                    </div>
                    <p className="skills-item-desc">{skill.description}</p>
                  </div>
                  <div className="skills-item-actions">
                    <button
                      type="button"
                      className={`secondary-button skills-toggle-btn${skill.enabled ? " enabled" : ""}`}
                      onClick={() => void handleToggle(skill)}
                    >
                      {skill.enabled ? "Enabled" : "Disabled"}
                    </button>
                    {skill.removable && (
                      <button
                        type="button"
                        className="secondary-button skills-remove-btn"
                        onClick={() => void handleRemove(skill)}
                        disabled={busy === skill.key}
                        title="Remove skill"
                        aria-label={`Remove ${skill.name}`}
                      >
                        <Trash2 size={13} />
                      </button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          ))}
      </div>
    </section>
  );
}
