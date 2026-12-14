import { memo, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowUp,
  Brain,
  Cpu,
  FileText,
  Paperclip,
  Shield,
  Sliders,
  Square,
  Terminal,
  X,
} from "lucide-react";
import CustomSelect from "../../components/CustomSelect";
import type { AgentModel } from "../../lib/externalProvider";
import { filterSlashCommands } from "../../lib/slashCommands";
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
  models: AgentModel[];
  selectedModelKey: string;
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
  onSelectModel: (key: string) => void;
  onSelectProfile: (profile: HarnessProfile) => void;
  onSelectThinkingPolicy: (policy: ThinkingPolicy) => void;
  onOpenHarnessSettings: (tab: InspectorTab) => void;
  onAddAttachments: (files: FileList | File[]) => void;
  onPickFiles: () => void;
  onRemoveAttachment: (id: string) => void;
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
  models,
  selectedModelKey,
  attachments,
  attachmentNotice,
  onDismissAttachmentNotice,
  harnessProfile,
  commandMode,
  thinkingPolicy,
  hasWorkspace = false,
  strictFolder = false,
  onToggleStrictFolder,
  onSelectModel,
  onSelectProfile,
  onSelectThinkingPolicy,
  onOpenHarnessSettings,
  onAddAttachments,
  onPickFiles,
  onRemoveAttachment,
  onChange,
  onSubmit,
  onStop,
}: ComposerProps) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const fileInputRef = useRef<HTMLInputElement>(null);
  const [selectedIndex, setSelectedIndex] = useState(0);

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

  const slashSuggestions = useMemo(
    () => (mode === "code" ? filterSlashCommands(value) : []),
    [mode, value]
  );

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

  function applySlash(name: string) {
    const needsArg = name === "profile" || name === "probe";
    onChange(needsArg ? `/${name} ` : `/${name}`);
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
          applySlash(slashSuggestions[selectedIndex].name);
          return;
        }
        if (fileMentionMatch && fileMentionMatch.hits.length > 0) {
          e.preventDefault();
          applyFileMention(fileMentionMatch.hits[selectedIndex].path);
          return;
        }
      }
    }

    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      if (!isStreaming && !disabled && value.trim()) {
        onSubmit(value);
      }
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
                applySlash(cmd.name);
              }}
            >
              <Terminal size={13} />
              <strong>/{cmd.name}</strong>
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

        <textarea
          ref={textareaRef}
          rows={1}
          value={value}
          disabled={disabled}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={handleKeyDown}
          onPaste={(e) => {
            if (disabled) return;
            const imageFiles = Array.from(e.clipboardData.files).filter((f) =>
              f.type.startsWith("image/")
            );
            if (imageFiles.length > 0) {
              e.preventDefault();
              onAddAttachments(imageFiles);
            }
          }}
          placeholder={placeholder}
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

          <div className="composer-submit-group">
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
                disabled={disabled || (!value.trim() && attachments.length === 0)}
                onClick={() => onSubmit(value)}
                title="Send message (Enter)"
                aria-label="Send message"
              >
                <ArrowUp size={15} />
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
});

export default Composer;
