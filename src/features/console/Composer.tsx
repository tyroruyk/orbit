import { memo, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowUp,
  BookOpen,
  Brain,
  Cpu,
  FileText,
  Globe,
  Paperclip,
  Shield,
  Sliders,
  Square,
  Terminal,
  X,
} from "lucide-react";
import CustomSelect from "../../components/CustomSelect";
import type { AgentModel } from "../../lib/externalProvider";
import {
  CHAT_SLASH_COMMANDS,
  SLASH_COMMANDS,
  findSlashTrigger,
  removeSlashTrigger,
  type SlashCommandDef,
} from "../../lib/slashCommands";
import { parseSkillInvocations, skillSlashCommands } from "../../lib/skills";
import {
  thinkingPolicyDescription,
  type ThinkingLevel,
  type ThinkingPolicy,
} from "../../lib/thinking";
import type {
  AppMode,
  ChatAttachment,
  CommandMode,
  HarnessProfile,
  InspectorTab,
  LocalModelOptions,
  SkillInfo,
  WorkspaceFileEntry,
} from "../../lib/types";

type ComposerProps = {
  mode: AppMode;
  value: string;
  isStreaming: boolean;
  isStopping?: boolean;
  disabled: boolean;
  placeholder: string;
  workspaceFiles: WorkspaceFileEntry[];
  skills?: SkillInfo[];
  selectedSkillNames?: string[];
  onSelectSkillNames?: (names: string[]) => void;
  models: AgentModel[];
  selectedModelKey: string;
  localModelOptions: LocalModelOptions;
  onLocalModelOptionsChange: (options: LocalModelOptions) => void;
  supportsVision: boolean;
  attachments: ChatAttachment[];
  attachmentNotice?: string | null;
  onDismissAttachmentNotice?: () => void;
  harnessProfile: HarnessProfile;
  commandMode: CommandMode;
  thinkingPolicy: ThinkingPolicy;
  hasWorkspace?: boolean;
  strictFolder?: boolean;
  onToggleStrictFolder?: () => void;
  webSearch?: boolean;
  onToggleWebSearch?: () => void;
  onSelectModel: (key: string) => void;
  onSelectProfile: (profile: HarnessProfile) => void;
  onSelectThinkingPolicy: (policy: ThinkingPolicy) => void;
  onOpenHarnessSettings: (tab: InspectorTab) => void;
  onAddAttachments: (files: FileList | File[]) => void;
  onPickFiles: () => void;
  onRemoveAttachment: (id: string) => void;
  queuedMessages?: string[];
  onRemoveQueuedMessage?: (index: number) => void;
  onSendQueuedNow?: () => void;
  onChange: (value: string) => void;
  onSubmit: (text: string) => void;
  onStop: () => void;
};

const PROFILE_OPTIONS: Array<{ value: HarnessProfile; label: string }> = [
  { value: "auto", label: "Auto" },
  { value: "hybrid", label: "Hybrid" },
  { value: "freeHand", label: "FreeHand" },
  { value: "guided", label: "Guided" },
];

const COMMAND_MODE_LABEL: Record<CommandMode, string> = {
  autopilot: "Autopilot",
  approve: "Ask before cmds",
  rules: "Rules",
};

/**
 * The thinking control's options.
 *
 * `auto` is first because it is the default and the one the harness uses on
 * its own; the fixed levels are the override.
 */
const THINKING_OPTIONS: Array<{ value: string; label: string }> = [
  { value: "auto", label: "Auto" },
  { value: "off", label: "Off" },
  { value: "low", label: "Low" },
  { value: "medium", label: "Medium" },
  { value: "high", label: "High" },
];

/** The value the control sends back for the current policy. */
function thinkingControlValue(policy: ThinkingPolicy): string {
  return policy.kind === "auto" ? "auto" : policy.level;
}

const Composer = memo(function Composer({
  mode,
  value,
  isStreaming,
  isStopping = false,
  disabled,
  placeholder,
  workspaceFiles,
  skills = [],
  selectedSkillNames: controlledSkillNames,
  onSelectSkillNames,
  models,
  selectedModelKey,
  localModelOptions,
  onLocalModelOptionsChange,
  attachments,
  attachmentNotice,
  onDismissAttachmentNotice,
  harnessProfile,
  commandMode,
  thinkingPolicy,
  hasWorkspace = false,
  strictFolder = false,
  onToggleStrictFolder,
  webSearch = false,
  onToggleWebSearch,
  onSelectModel,
  onSelectProfile,
  onSelectThinkingPolicy,
  onOpenHarnessSettings,
  onAddAttachments,
  onPickFiles,
  onRemoveAttachment,
  queuedMessages = [],
  onRemoveQueuedMessage,
  onSendQueuedNow,
  onChange,
  onSubmit,
  onStop,
}: ComposerProps) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [caretPos, setCaretPos] = useState<number>(value.length);
  /**
   * Skills picked from the `/` list, held apart from the text as chips.
   *
   * Multiple skills can be combined on a single message: each picked skill
   * renders as a badge and is prepended as `/<name>` tokens on submit.
   */
  const [localSkillNames, setLocalSkillNames] = useState<string[]>([]);
  const [localOptionsOpen, setLocalOptionsOpen] = useState(false);
  const selectedSkillNames =
    controlledSkillNames !== undefined ? controlledSkillNames : localSkillNames;
  const selectedModel = models.find(
    (model) => `${model.provider}::${model.id}` === selectedModelKey
  );
  const isLocalModel =
    selectedModel?.provider === "ollama" || selectedModel?.provider === "colibri";
  const isOllamaModel = selectedModel?.provider === "ollama";
  const setSelectedSkillNames = (names: string[]) => {
    if (onSelectSkillNames) {
      onSelectSkillNames(names);
    } else {
      setLocalSkillNames(names);
    }
  };

  // Auto-resize textarea cleanly; hide vertical scrollbar until max height is exceeded.
  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    const maxHeight = 180;
    const nextHeight = Math.min(el.scrollHeight, maxHeight);
    el.style.height = `${nextHeight}px`;
    el.style.overflowY = el.scrollHeight > maxHeight ? "auto" : "hidden";
  }, [value]);

  const modelOptions = useMemo(
    () =>
      models.map((m) => ({
        value: `${m.provider}::${m.id}`,
        label: m.id,
        group: m.provider === "ollama" ? "Local (Ollama)" : m.provider,
      })),
    [models]
  );

  const selectedSkills = useMemo(() => {
    const byName = new Map(
      skills.filter((skill) => skill.enabled).map((skill) => [skill.name, skill])
    );
    const out: SkillInfo[] = [];
    const seen = new Set<string>();
    for (const name of selectedSkillNames) {
      if (seen.has(name)) continue;
      const skill = byName.get(name);
      if (skill) {
        seen.add(name);
        out.push(skill);
      }
    }
    return out;
  }, [skills, selectedSkillNames]);

  const effectiveCaret = Math.min(caretPos, value.length);
  const slashTrigger = useMemo(
    () => findSlashTrigger(value, effectiveCaret),
    [value, effectiveCaret]
  );

  // `/` works anywhere in the prompt (at start or after whitespace), in both
  // Code and Chat modes, and stays open for adding additional skills even when
  // one or more skill chips are already selected.
  const slashSuggestions = useMemo(() => {
    if (!slashTrigger) return [];
    const selectedSet = new Set(selectedSkills.map((s) => s.name));
    const availableSkills = skillSlashCommands(skills).filter(
      (s) => !selectedSet.has(s.name)
    );
    const builtins = mode === "code" ? SLASH_COMMANDS : CHAT_SLASH_COMMANDS;
    const pool =
      slashTrigger.atStart && selectedSkills.length === 0
        ? [...builtins, ...availableSkills]
        : availableSkills;
    return pool.filter((c) => c.name.startsWith(slashTrigger.query));
  }, [mode, slashTrigger, skills, selectedSkills]);

  // `@` mentions list files in the selected workspace. They are file-generic,
  // not code-specific — only the code *graph* needs source files — so they
  // work in Chat mode too, as long as a workspace is attached.
  const fileMentionMatch = useMemo(() => {
    if (workspaceFiles.length === 0) return null;
    const match = value.match(/(?:^|\s)@([^\s@]*)$/);
    if (!match) return null;
    const needle = match[1].toLowerCase();
    const hits = workspaceFiles
      .filter((f) => f.path.toLowerCase().includes(needle))
      .slice(0, 8);
    return { needle, hits };
  }, [value, workspaceFiles]);

  const activeSuggestionsCount =
    slashSuggestions.length > 0
      ? slashSuggestions.length
      : fileMentionMatch?.hits.length ?? 0;

  useEffect(() => {
    setSelectedIndex(0);
  }, [activeSuggestionsCount, value]);

  function applySlash(cmd: SlashCommandDef) {
    const trigger = slashTrigger ?? findSlashTrigger(value, effectiveCaret);
    if (cmd.kind === "skill") {
      if (!selectedSkillNames.includes(cmd.name)) {
        setSelectedSkillNames([...selectedSkillNames, cmd.name]);
      }
      if (trigger) {
        const { text, cursor } = removeSlashTrigger(value, trigger);
        onChange(text);
        setCaretPos(cursor);
        requestAnimationFrame(() => {
          const el = textareaRef.current;
          if (el) {
            el.focus();
            el.setSelectionRange(cursor, cursor);
          }
        });
      } else {
        textareaRef.current?.focus();
      }
      return;
    }
    const needsArg =
      cmd.name === "profile" || cmd.name === "probe" || cmd.name === "think";
    const replacement = needsArg ? `/${cmd.name} ` : `/${cmd.name}`;
    if (trigger) {
      const next =
        value.slice(0, trigger.start) + replacement + value.slice(trigger.end);
      const nextCursor = trigger.start + replacement.length;
      onChange(next);
      setCaretPos(nextCursor);
      requestAnimationFrame(() => {
        const el = textareaRef.current;
        if (el) {
          el.focus();
          el.setSelectionRange(nextCursor, nextCursor);
        }
      });
    } else {
      onChange(replacement);
      setCaretPos(replacement.length);
      textareaRef.current?.focus();
    }
  }

  /** What actually goes to the agent: all selected skills, then the task. */
  function composedText(): string {
    if (selectedSkills.length === 0) return value;
    const prefix = selectedSkills.map((s) => `/${s.name}`).join(" ");
    const task = value.trim();
    return task ? `${prefix} ${task}` : prefix;
  }

  function submit() {
    if (disabled) return;
    const text = composedText();
    // When already streaming, allow queuing text follow-ups; otherwise an
    // attachment on its own is enough to send.
    if (!text.trim() && (isStreaming || attachments.length === 0)) return;
    onSubmit(text);
    if (isStreaming) {
      setSelectedSkillNames([]);
    }
  }

  // A turn starting is the signal that the message was accepted. The paths
  // that refuse one — no model, no workspace — never reach it, so the skills
  // stay picked and the text is still there to send again.
  useEffect(() => {
    if (isStreaming) setSelectedSkillNames([]);
  }, [isStreaming]);

  function removeSkill(name: string) {
    setSelectedSkillNames(selectedSkillNames.filter((n) => n !== name));
    textareaRef.current?.focus();
  }

  function applyFileMention(path: string) {
    const next = value.replace(/(^|\s)@[^\s@]*$/, `$1@${path} `);
    onChange(next);
    textareaRef.current?.focus();
  }

  function handleKeyDown(e: React.KeyboardEvent<HTMLTextAreaElement>) {
    if (disabled) return;

    if (activeSuggestionsCount > 0) {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIndex((i) => (i + 1) % activeSuggestionsCount);
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIndex(
          (i) => (i - 1 + activeSuggestionsCount) % activeSuggestionsCount
        );
        return;
      }
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
        if (slashSuggestions.length > 0) {
          e.preventDefault();
          applySlash(slashSuggestions[selectedIndex]);
          return;
        }
        if (fileMentionMatch && fileMentionMatch.hits.length > 0) {
          e.preventDefault();
          applyFileMention(fileMentionMatch.hits[selectedIndex].path);
          return;
        }
      }
    }

    if (
      e.key === "Backspace" &&
      value.length === 0 &&
      selectedSkills.length > 0
    ) {
      e.preventDefault();
      const last = selectedSkills[selectedSkills.length - 1];
      removeSkill(last.name);
      return;
    }

    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submit();
    }
  }

  return (
    <div className="composer-wrap">
      {slashSuggestions.length > 0 && (
        <div className="composer-popup" role="listbox" aria-label="Slash commands">
          {slashSuggestions.map((cmd, idx) => (
            <button
              key={cmd.name}
              type="button"
              role="option"
              aria-selected={idx === selectedIndex}
              disabled={disabled}
              className={`composer-popup-item ${
                idx === selectedIndex ? "selected" : ""
              }`}
              onMouseDown={(e) => {
                e.preventDefault();
                if (disabled) return;
                applySlash(cmd);
              }}
            >
              {cmd.kind === "skill" ? (
                <BookOpen size={13} className="composer-popup-skill-icon" />
              ) : (
                <Terminal size={13} />
              )}
              <strong>/{cmd.name}</strong>
              {cmd.kind === "skill" && (
                <span className="composer-popup-kind">Skill</span>
              )}
              <span className="composer-popup-desc">{cmd.description}</span>
            </button>
          ))}
        </div>
      )}

      {slashSuggestions.length === 0 &&
        fileMentionMatch &&
        fileMentionMatch.hits.length > 0 && (
          <div className="composer-popup" role="listbox" aria-label="Workspace files">
            {fileMentionMatch.hits.map((file, idx) => (
              <button
                key={file.path}
                type="button"
                role="option"
                aria-selected={idx === selectedIndex}
                disabled={disabled}
                className={`composer-popup-item ${
                  idx === selectedIndex ? "selected" : ""
                }`}
                onMouseDown={(e) => {
                  e.preventDefault();
                  if (disabled) return;
                  applyFileMention(file.path);
                }}
              >
                <FileText size={13} />
                <span className="composer-popup-path">{file.path}</span>
              </button>
            ))}
          </div>
        )}

      <div className={`composer-box ${disabled ? "is-disabled" : ""}`}>
        {attachmentNotice && (
          <div className="composer-attachment-notice" role="status">
            <span>{attachmentNotice}</span>
            {onDismissAttachmentNotice && (
              <button
                type="button"
                className="composer-attachment-remove"
                onClick={onDismissAttachmentNotice}
                aria-label="Dismiss notice"
              >
                <X size={11} />
              </button>
            )}
          </div>
        )}

        {selectedSkills.length > 0 && (
          <div className="composer-skills">
            {selectedSkills.map((skill) => (
              <div
                key={skill.name}
                className="composer-skill-chip"
                title={skill.description || undefined}
              >
                <BookOpen size={12} className="composer-skill-chip-icon" />
                <span className="composer-skill-chip-name">/{skill.name}</span>
                <span className="composer-skill-chip-label">Skill</span>
                <button
                  type="button"
                  className="composer-attachment-remove"
                  onClick={() => removeSkill(skill.name)}
                  aria-label={`Remove skill ${skill.name}`}
                  disabled={disabled}
                >
                  <X size={11} />
                </button>
              </div>
            ))}
          </div>
        )}

        {attachments.length > 0 && (
          <div className="composer-attachments">
            {attachments.map((att) => (
              <div
                key={att.id}
                className="composer-attachment-chip"
                title={
                  att.kind === "file" && att.truncated
                    ? `${att.name} (truncated to fit context)`
                    : att.name
                }
              >
                {att.kind === "image" && att.dataUrl ? (
                  <img src={att.dataUrl} alt={att.name} />
                ) : (
                  <FileText size={13} className="composer-attachment-file-icon" />
                )}
                <span>{att.name}</span>
                <button
                  type="button"
                  className="composer-attachment-remove"
                  onClick={() => onRemoveAttachment(att.id)}
                  aria-label={`Remove ${att.name}`}
                  disabled={disabled}
                >
                  <X size={11} />
                </button>
              </div>
            ))}
          </div>
        )}

        {queuedMessages.length > 0 && (
          <div
            style={{
              display: "flex",
              flexDirection: "column",
              gap: 4,
              padding: "6px 10px",
              borderBottom: "1px solid var(--border-subtle, rgba(255,255,255,0.08))",
              fontSize: 11,
            }}
          >
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 8,
              }}
            >
              <span style={{ color: "var(--text-2)", fontWeight: 500 }}>
                Queued ({queuedMessages.length}) —{" "}
                {isStreaming
                  ? "sends one by one as each reply finishes"
                  : "saved in queue"}
              </span>
              {!isStreaming && onSendQueuedNow && (
                <button
                  type="button"
                  className="secondary-button"
                  onClick={onSendQueuedNow}
                  style={{ padding: "2px 8px", fontSize: 11 }}
                  title="Send next queued message now"
                >
                  Send next
                </button>
              )}
            </div>
            {queuedMessages.map((msg, idx) => (
              <div
                key={`${idx}-${msg.slice(0, 24)}`}
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 8,
                  padding: "3px 7px",
                  borderRadius: 6,
                  background: "var(--surface-2, rgba(255,255,255,0.04))",
                }}
              >
                <span
                  style={{
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                    flex: 1,
                    color: "var(--text-1)",
                  }}
                  title={msg}
                >
                  {idx + 1}. {msg}
                </span>
                {onRemoveQueuedMessage && (
                  <button
                    type="button"
                    className="composer-attachment-remove"
                    onClick={() => onRemoveQueuedMessage(idx)}
                    aria-label="Remove queued message"
                    title="Remove from queue"
                  >
                    <X size={11} />
                  </button>
                )}
              </div>
            ))}
          </div>
        )}

        <textarea
          ref={textareaRef}
          rows={1}
          value={value}
          disabled={disabled}
          onChange={(e) => {
            setCaretPos(e.target.selectionStart ?? e.target.value.length);
            onChange(e.target.value);
          }}
          onClick={(e) => {
            setCaretPos(e.currentTarget.selectionStart ?? value.length);
          }}
          onKeyUp={(e) => {
            setCaretPos(e.currentTarget.selectionStart ?? value.length);
          }}
          onSelect={(e) => {
            setCaretPos(e.currentTarget.selectionStart ?? value.length);
          }}
          onKeyDown={handleKeyDown}
          onCopy={(e) => {
            if (selectedSkills.length === 0) return;
            const el = e.currentTarget;
            const selStart = el.selectionStart ?? 0;
            const selEnd = el.selectionEnd ?? 0;
            const allSelected =
              value.length === 0 || (selStart === 0 && selEnd === value.length);
            if (allSelected) {
              e.preventDefault();
              e.clipboardData.setData("text/plain", composedText());
            }
          }}
          onPaste={(e) => {
            if (disabled) return;
            const imageFiles = Array.from(e.clipboardData.files).filter((f) =>
              f.type.startsWith("image/")
            );
            if (imageFiles.length > 0) {
              e.preventDefault();
              onAddAttachments(imageFiles);
              return;
            }
            const el = e.currentTarget;
            const selStart = el.selectionStart ?? 0;
            const selEnd = el.selectionEnd ?? 0;
            const replacesAll =
              value.length === 0 || (selStart === 0 && selEnd === value.length);
            if (replacesAll) {
              const pastedText = e.clipboardData.getData("text/plain");
              const parsed = parseSkillInvocations(pastedText, skills);
              if (parsed.skillNames.length > 0) {
                e.preventDefault();
                const merged = Array.from(
                  new Set([...selectedSkillNames, ...parsed.skillNames])
                );
                setSelectedSkillNames(merged);
                onChange(parsed.task);
                setCaretPos(parsed.task.length);
              }
            }
          }}
          placeholder={
            selectedSkills.length > 0 ? "Describe the task…" : placeholder
          }
          aria-label="Prompt input"
        />

        <input
          ref={fileInputRef}
          type="file"
          accept="image/png,image/jpeg,image/webp,image/gif"
          multiple
          hidden
          onChange={(e) => {
            if (disabled) {
              e.target.value = "";
              return;
            }
            if (e.target.files && e.target.files.length > 0) {
              onAddAttachments(e.target.files);
              e.target.value = "";
            }
          }}
        />

        <div className="composer-footer">
          <div className="composer-controls">
            <button
              type="button"
              className="composer-attach-btn"
              disabled={disabled || isStreaming}
              onClick={onPickFiles}
              title="Attach files or images to this session"
              aria-label="Attach files"
            >
              <Paperclip size={14} />
            </button>

            <CustomSelect
              value={selectedModelKey}
              options={
                modelOptions.length > 0
                  ? modelOptions
                  : [{ value: "", label: "No models found" }]
              }
              onChange={onSelectModel}
              ariaLabel="Select model"
              icon={<Cpu size={12} />}
              title="Active model"
              className="composer-select"
              menuClassName="menu-up"
              disabled={disabled}
            />

            {isLocalModel && (
              <button
                type="button"
                className={`composer-mode-btn ${
                  localOptionsOpen ? "is-active" : ""
                }`}
                onClick={() => setLocalOptionsOpen((open) => !open)}
                title="Local model generation options"
                aria-expanded={localOptionsOpen}
                aria-controls="local-model-options"
                disabled={disabled}
              >
                <Sliders size={12} />
                <span>Options</span>
              </button>
            )}

            {mode === "code" && (
              <>
                <CustomSelect
                  value={harnessProfile}
                  options={PROFILE_OPTIONS}
                  onChange={(v) => onSelectProfile(v as HarnessProfile)}
                  ariaLabel="Harness profile"
                  icon={<Sliders size={12} />}
                  title="Harness execution profile"
                  className="composer-select composer-profile-select"
                  menuClassName="menu-up"
                  disabled={disabled}
                />

                <button
                  type="button"
                  className="composer-mode-btn"
                  onClick={() => onOpenHarnessSettings("harness")}
                  title="Command execution policy & permissions"
                  disabled={disabled}
                >
                  <Shield size={12} />
                  <span>{COMMAND_MODE_LABEL[commandMode]}</span>
                </button>
              </>
            )}

            {onToggleWebSearch && (
              <button
                type="button"
                className={`composer-mode-btn ${webSearch ? "is-active" : ""}`}
                onClick={onToggleWebSearch}
                title={
                  webSearch
                    ? "Web access ON — model can search the web and read public URLs"
                    : "Web access OFF — offline only (click to enable web search & URL fetch)"
                }
                aria-pressed={webSearch}
                disabled={disabled}
              >
                <Globe size={12} />
                <span>Web</span>
              </button>
            )}

            {mode === "chat" && hasWorkspace && onToggleStrictFolder && (
              <button
                type="button"
                className={`composer-mode-btn ${strictFolder ? "is-active" : ""}`}
                onClick={onToggleStrictFolder}
                title={
                  strictFolder
                    ? "Strict folder mode ON — answer only from files in this folder"
                    : "Strict folder mode OFF — prefer folder files, allow general knowledge"
                }
                aria-pressed={strictFolder}
                disabled={disabled}
              >
                <Shield size={12} />
                <span>Strict folder</span>
              </button>
            )}

            <CustomSelect
              value={thinkingControlValue(thinkingPolicy)}
              options={THINKING_OPTIONS}
              onChange={(next) => {
                if (next === "auto") {
                  onSelectThinkingPolicy({ kind: "auto" });
                  return;
                }
                onSelectThinkingPolicy({
                  kind: "fixed",
                  level: next as ThinkingLevel,
                });
              }}
              ariaLabel="Thinking effort"
              icon={<Brain size={12} />}
              title={thinkingPolicyDescription(thinkingPolicy)}
              className="composer-select composer-thinking-select"
              menuClassName="menu-up"
              disabled={disabled}
            />
          </div>

          <div className="composer-submit-group" style={{ display: "flex", alignItems: "center", gap: 6 }}>
            {isStreaming && (value.trim() || selectedSkills.length > 0) && (
              <button
                type="button"
                className="composer-send-btn"
                disabled={disabled}
                onClick={submit}
                title="Queue message (Enter)"
                aria-label="Queue message"
              >
                <ArrowUp size={15} />
              </button>
            )}
            {isStreaming ? (
              <button
                type="button"
                className="composer-stop-btn"
                disabled={isStopping}
                onClick={onStop}
                title="Stop generation (Esc)"
                aria-label="Stop generation"
              >
                <Square size={11} />
                <span>{isStopping ? "Stopping..." : "Stop"}</span>
              </button>
            ) : (
              <button
                type="button"
                className="composer-send-btn"
                disabled={
                  disabled ||
                  (!value.trim() &&
                    selectedSkills.length === 0 &&
                    attachments.length === 0)
                }
                onClick={submit}
                title="Send message (Enter)"
                aria-label="Send message"
              >
                <ArrowUp size={15} />
              </button>
            )}
          </div>
        </div>

        {isLocalModel && localOptionsOpen && (
          <div
            id="local-model-options"
            className="local-model-options"
            aria-label={`${selectedModel?.provider} model options`}
          >
            <label className="local-model-option">
              <span>
                Temperature <output>{localModelOptions.temperature.toFixed(1)}</output>
              </span>
              <input
                type="range"
                min="0"
                max="2"
                step="0.1"
                value={localModelOptions.temperature}
                aria-label="Local model temperature"
                disabled={isStreaming}
                onChange={(event) =>
                  onLocalModelOptionsChange({
                    ...localModelOptions,
                    temperature: Number(event.currentTarget.value),
                  })
                }
              />
            </label>

            <label className="local-model-option">
              <span>Maximum output tokens (0 = provider default)</span>
              <input
                type="number"
                min="0"
                max="131072"
                step="256"
                value={localModelOptions.maxOutputTokens}
                aria-label="Maximum output tokens"
                disabled={isStreaming}
                onChange={(event) =>
                  onLocalModelOptionsChange({
                    ...localModelOptions,
                    maxOutputTokens: Math.min(
                      131072,
                      Math.max(0, Number(event.currentTarget.value) || 0)
                    ),
                  })
                }
              />
            </label>

            {isOllamaModel ? (
              <>
                <label className="local-model-option">
                  <span>Context length (0 = model default)</span>
                  <input
                    type="number"
                    min="0"
                    max="131072"
                    step="1024"
                    value={localModelOptions.contextLength}
                    aria-label="Ollama context length"
                    disabled={isStreaming}
                    onChange={(event) =>
                      onLocalModelOptionsChange({
                        ...localModelOptions,
                        contextLength: Math.min(
                          131072,
                          Math.max(0, Number(event.currentTarget.value) || 0)
                        ),
                      })
                    }
                  />
                </label>
                <label className="local-model-option">
                  <span>Keep model loaded</span>
                  <select
                    value={localModelOptions.keepAlive}
                    aria-label="Ollama keep-alive duration"
                    disabled={isStreaming}
                    onChange={(event) =>
                      onLocalModelOptionsChange({
                        ...localModelOptions,
                        keepAlive: event.currentTarget
                          .value as LocalModelOptions["keepAlive"],
                      })
                    }
                  >
                    <option value="0">Unload after request</option>
                    <option value="5m">5 minutes</option>
                    <option value="15m">15 minutes</option>
                    <option value="1h">1 hour</option>
                    <option value="24h">24 hours</option>
                  </select>
                </label>
              </>
            ) : (
              <p className="local-model-options-note">
                Colibri context and cache are controlled in Settings → Colibri.
              </p>
            )}
          </div>
        )}
      </div>
    </div>
  );
});

export default Composer;
