import { useEffect, useMemo, useState } from "react";
import {
  Code2,
  FolderPlus,
  MessageSquare,
  PanelRight,
  Plus,
  Search,
  Settings,
  Sliders,
} from "lucide-react";
import type { AppMode, HarnessProfile } from "../../lib/types";

type CommandPaletteProps = {
  open: boolean;
  onClose: () => void;
  onModeChange: (mode: AppMode) => void;
  onAddWorkspace: () => void;
  onNewSession: () => void;
  onSelectProfile: (profile: HarnessProfile) => void;
  onToggleInspector: () => void;
  onOpenSettings: () => void;
};

type PaletteAction = {
  id: string;
  group: string;
  label: string;
  sublabel?: string;
  icon: React.ReactNode;
  run: () => void;
};

export default function CommandPalette({
  open,
  onClose,
  onModeChange,
  onAddWorkspace,
  onNewSession,
  onSelectProfile,
  onToggleInspector,
  onOpenSettings,
}: CommandPaletteProps) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(0);

  useEffect(() => {
    if (open) {
      setQuery("");
      setSelected(0);
    }
  }, [open]);

  const actions = useMemo<PaletteAction[]>(() => {
    const items: PaletteAction[] = [
      {
        id: "mode:chat",
        group: "Modes",
        label: "Switch to Chat",
        icon: <MessageSquare size={14} />,
        run: () => onModeChange("chat"),
      },
      {
        id: "mode:code",
        group: "Modes",
        label: "Switch to Code (Harness)",
        icon: <Code2 size={14} />,
        run: () => onModeChange("code"),
      },
      {
        id: "action:new",
        group: "Actions",
        label: "New chat / session",
        sublabel: "⌘N",
        icon: <Plus size={14} />,
        run: onNewSession,
      },
      {
        id: "action:add-ws",
        group: "Actions",
        label: "Add workspace folder",
        icon: <FolderPlus size={14} />,
        run: onAddWorkspace,
      },
      {
        id: "action:inspector",
        group: "Actions",
        label: "Toggle right Inspector",
        sublabel: "⌘\\",
        icon: <PanelRight size={14} />,
        run: onToggleInspector,
      },
      {
        id: "action:settings",
        group: "Actions",
        label: "Open Settings",
        icon: <Settings size={14} />,
        run: onOpenSettings,
      },
      ...(["auto", "hybrid", "freeHand", "guided"] as HarnessProfile[]).map(
        (p) => ({
          id: `profile:${p}`,
          group: "Harness Profiles",
          label: `Switch profile to ${p}`,
          icon: <Sliders size={14} />,
          run: () => onSelectProfile(p),
        })
      ),
    ];

    const needle = query.trim().toLowerCase();
    if (!needle) return items;
    return items.filter(
      (i) =>
        i.label.toLowerCase().includes(needle) ||
        (i.sublabel?.toLowerCase().includes(needle) ?? false) ||
        i.group.toLowerCase().includes(needle)
    );
  }, [
    query,
    onModeChange,
    onNewSession,
    onAddWorkspace,
    onToggleInspector,
    onOpenSettings,
    onSelectProfile,
  ]);

  useEffect(() => {
    setSelected(0);
  }, [query]);

  if (!open) return null;

  function handleKeyDown(e: React.KeyboardEvent<HTMLInputElement>) {
    if (e.key === "Escape") {
      onClose();
      return;
    }
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelected((i) => (actions.length ? (i + 1) % actions.length : 0));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelected((i) =>
        actions.length ? (i - 1 + actions.length) % actions.length : 0
      );
    } else if (e.key === "Enter" && actions[selected]) {
      e.preventDefault();
      actions[selected].run();
      onClose();
    }
  }

  return (
    <div
      className="modal-backdrop palette-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="Command Palette"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="palette-card">
        <div className="palette-input-row">
          <Search size={15} />
          <input
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder="Run a command or switch mode / profile..."
            autoFocus
          />
          <kbd>ESC</kbd>
        </div>

        <div className="palette-list">
          {actions.length === 0 ? (
            <div className="palette-empty">No matching commands.</div>
          ) : (
            actions.map((item, idx) => (
              <button
                key={item.id}
                type="button"
                className={`palette-item ${idx === selected ? "selected" : ""}`}
                onClick={() => {
                  item.run();
                  onClose();
                }}
              >
                <span className="palette-item-icon">{item.icon}</span>
                <span className="palette-item-label">{item.label}</span>
                {item.sublabel && (
                  <span className="palette-item-sub">{item.sublabel}</span>
                )}
              </button>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
