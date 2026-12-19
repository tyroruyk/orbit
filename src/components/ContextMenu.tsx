import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Copy,
  FolderOpen,
  Scissors,
  ClipboardPaste,
  SquarePlus,
  CheckSquare,
} from "lucide-react";

export type ContextMenuItem = {
  label: string;
  shortcut?: string;
  icon: React.ReactNode;
  disabled?: boolean;
  danger?: boolean;
  onClick: () => void;
};

type MenuItem = ContextMenuItem;

const CUSTOM_MENU_EVENT = "orbit:context-menu";

export function openContextMenu(x: number, y: number, items: ContextMenuItem[]) {
  window.dispatchEvent(
    new CustomEvent(CUSTOM_MENU_EVENT, { detail: { x, y, items } })
  );
}

type MenuState = {
  x: number;
  y: number;
  items: MenuItem[];
};

type ContextMenuProps = {
  onOpenFolder: () => void;
};

export function ContextMenu({ onOpenFolder }: ContextMenuProps) {
  const [menu, setMenu] = useState<MenuState | null>(null);

  useEffect(() => {
    const close = () => setMenu(null);
    let hadSelectionOnRightClick = false;

    const handleContextMenu = (e: MouseEvent) => {
      e.preventDefault();

      const target = e.target as HTMLElement | null;
      const isEditable =
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        Boolean(target?.isContentEditable);
      const selection = hadSelectionOnRightClick
        ? (window.getSelection()?.toString() ?? "")
        : "";
      const hasSelection = selection.length > 0;

      const items: MenuItem[] = [];

      if (isEditable || hasSelection) {
        if (isEditable) {
          items.push({
            label: "Cut",
            shortcut: "⌘X",
            icon: <Scissors size={14} />,
            disabled: !hasSelection,
            onClick: () => document.execCommand("cut"),
          });
        }
        items.push({
          label: "Copy",
          shortcut: "⌘C",
          icon: <Copy size={14} />,
          disabled: !hasSelection,
          onClick: () => {
            if (hasSelection) {
              void navigator.clipboard.writeText(selection);
            }
          },
        });
        if (isEditable) {
          items.push({
            label: "Paste",
            shortcut: "⌘V",
            icon: <ClipboardPaste size={14} />,
            onClick: async () => {
              try {
                const text = await navigator.clipboard.readText();
                document.execCommand("insertText", false, text);
              } catch {
                document.execCommand("paste");
              }
            },
          });
        }
        items.push({
          label: "Select All",
          shortcut: "⌘A",
          icon: <CheckSquare size={14} />,
          onClick: () => document.execCommand("selectAll"),
        });
      }

      const isInDialog = Boolean(target?.closest('[role="dialog"]'));

      if (!isInDialog) {
        items.push(
          {
            label: "New Window",
            shortcut: "⌘N",
            icon: <SquarePlus size={14} />,
            onClick: () => {
              void invoke("open_new_window");
            },
          },
          {
            label: "Open Folder...",
            shortcut: "⌘O",
            icon: <FolderOpen size={14} />,
            onClick: onOpenFolder,
          }
        );
      }

      if (items.length === 0) return;

      // Keep menu inside the viewport
      const menuW = 210;
      const menuH = items.length * 32 + 12;
      const x = Math.min(e.clientX, window.innerWidth - menuW - 8);
      const y = Math.min(e.clientY, window.innerHeight - menuH - 8);

      setMenu({ x: Math.max(8, x), y: Math.max(8, y), items });
    };

    const handleCustomMenu = (e: Event) => {
      const detail = (e as CustomEvent<MenuState>).detail;
      if (!detail || !detail.items.length) return;
      const menuW = 210;
      const menuH = detail.items.length * 32 + 12;
      const x = Math.min(detail.x, window.innerWidth - menuW - 8);
      const y = Math.min(detail.y, window.innerHeight - menuH - 8);
      setMenu({ x: Math.max(8, x), y: Math.max(8, y), items: detail.items });
    };

    const handleMouseDown = (e: MouseEvent) => {
      if (e.button !== 2) return;
      const existingSelection = window.getSelection()?.toString() ?? "";
      hadSelectionOnRightClick = existingSelection.length > 0;
      const target = e.target as HTMLElement | null;
      const isEditable =
        target instanceof HTMLInputElement ||
        target instanceof HTMLTextAreaElement ||
        Boolean(target?.isContentEditable);
      if (isEditable) return;
      if (!hadSelectionOnRightClick) {
        e.preventDefault();
        window.requestAnimationFrame(() => {
          window.getSelection()?.removeAllRanges();
        });
      }
    };

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") close();
    };

    window.addEventListener("mousedown", handleMouseDown);
    window.addEventListener("contextmenu", handleContextMenu);
    window.addEventListener(CUSTOM_MENU_EVENT, handleCustomMenu);
    window.addEventListener("click", close);
    window.addEventListener("blur", close);
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("mousedown", handleMouseDown);
      window.removeEventListener("contextmenu", handleContextMenu);
      window.removeEventListener(CUSTOM_MENU_EVENT, handleCustomMenu);
      window.removeEventListener("click", close);
      window.removeEventListener("blur", close);
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [onOpenFolder]);

  if (!menu) return null;

  return (
    <div
      className="orbit-context-menu"
      style={{ left: menu.x, top: menu.y }}
      onClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
      role="menu"
    >
      {menu.items.map((item) => (
        <button
          key={item.label}
          type="button"
          className="orbit-context-menu-item"
          disabled={item.disabled}
          onClick={() => {
            setMenu(null);
            item.onClick();
          }}
          role="menuitem"
        >
          <span className="orbit-context-menu-icon">{item.icon}</span>
          <span className="orbit-context-menu-label">{item.label}</span>
          {item.shortcut && (
            <span className="orbit-context-menu-shortcut">{item.shortcut}</span>
          )}
        </button>
      ))}
    </div>
  );
}
