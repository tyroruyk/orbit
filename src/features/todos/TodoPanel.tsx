import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ChevronDown, ChevronRight, ListTodo } from "lucide-react";
import type { TodoItem, TodoStatus } from "../../lib/types";

interface TodoPanelProps {
  sessionId: string | null;
  refreshNonce?: number;
}

const STATUS_BADGE: Record<TodoStatus, string> = {
  pending: "○",
  in_progress: "◐",
  done: "●",
  blocked: "✕",
  skipped: "–",
};

export function TodoPanel({ sessionId, refreshNonce = 0 }: TodoPanelProps) {
  const [todos, setTodos] = useState<TodoItem[]>([]);
  const [expanded, setExpanded] = useState(false);

  const loadTodos = useCallback(async () => {
    if (!sessionId) {
      setTodos([]);
      return;
    }
    try {
      const items = await invoke<TodoItem[]>("list_todos", { sessionId });
      setTodos(items);
    } catch {
      // Ignore transient errors when session is not yet initialized
    }
  }, [sessionId]);

  useEffect(() => {
    void loadTodos();
  }, [loadTodos, refreshNonce]);

  useEffect(() => {
    if (!sessionId) return;
    const unlistenPromise = listen<string>("todos:updated", (event) => {
      if (event.payload === sessionId) {
        void loadTodos();
      }
    });
    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [sessionId, loadTodos]);

  if (todos.length === 0) {
    return null;
  }

  const completedCount = todos.filter(
    (t) => t.status === "done" || t.status === "skipped"
  ).length;
  const activeTodo =
    todos.find((t) => t.status === "in_progress") ??
    todos.find((t) => t.status === "pending");

  return (
    <div className={`todo-dock-box ${expanded ? "is-expanded" : ""}`}>
      <div className="todo-dock-bar">
        <button
          type="button"
          className="todo-dock-toggle"
          onClick={() => setExpanded((prev) => !prev)}
          aria-expanded={expanded}
        >
          {expanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
          <ListTodo size={13} />
          <span className="todo-header-title">
            Todos ({completedCount}/{todos.length})
          </span>
          {!expanded && activeTodo && (
            <span className="todo-dock-preview">{activeTodo.title}</span>
          )}
        </button>
      </div>

      {expanded && (
        <div className="todo-dock-content">
          <ul className="todo-list">
            {todos.map((item) => {
              const isDone =
                item.status === "done" || item.status === "skipped";
              return (
                <li key={item.id} className="todo-item">
                  <span
                    className={`todo-status-btn is-${item.status}`}
                    title={item.status}
                  >
                    {STATUS_BADGE[item.status] ?? "○"}
                  </span>
                  <div className="todo-body">
                    <div className={`todo-title ${isDone ? "is-done" : ""}`}>
                      {item.title}
                    </div>
                    {item.description && (
                      <div className="todo-desc">{item.description}</div>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </div>
  );
}
