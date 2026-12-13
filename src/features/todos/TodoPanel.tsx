import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { TodoItem, TodoStatus } from "../../lib/types";

interface TodoPanelProps {
  sessionId: string | null;
  workspace: string;
}

const NEXT_STATUS: Record<TodoStatus, TodoStatus> = {
  pending: "in_progress",
  in_progress: "done",
  done: "pending",
  blocked: "pending",
  skipped: "pending",
};

const STATUS_BADGE: Record<TodoStatus, string> = {
  pending: "○",
  in_progress: "◐",
  done: "●",
  blocked: "✕",
  skipped: "–",
};

export function TodoPanel({ sessionId, workspace }: TodoPanelProps) {
  const [todos, setTodos] = useState<TodoItem[]>([]);
  const [newTitle, setNewTitle] = useState("");
  const [loading, setLoading] = useState(false);

  const loadTodos = useCallback(async () => {
    if (!sessionId) {
      setTodos([]);
      return;
    }
    setLoading(true);
    try {
      const items = await invoke<TodoItem[]>("list_todos", { sessionId });
      setTodos(items);
    } catch {
      // Ignore transient errors when session is not yet initialized
    } finally {
      setLoading(false);
    }
  }, [sessionId]);

  useEffect(() => {
    void loadTodos();
  }, [loadTodos]);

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

  const handleAdd = async (e: React.FormEvent) => {
    e.preventDefault();
    const title = newTitle.trim();
    if (!title || !sessionId) return;
    setNewTitle("");
    await invoke("create_todo", {
      sessionId,
      workspace,
      title,
      description: null,
      priority: null,
    });
    await loadTodos();
  };

  const handleCycleStatus = async (item: TodoItem) => {
    const next = NEXT_STATUS[item.status] ?? "pending";
    await invoke("update_todo", {
      id: item.id,
      title: null,
      description: null,
      status: next,
      priority: null,
    });
    await loadTodos();
  };

  const handleDelete = async (item: TodoItem) => {
    if (!sessionId) return;
    await invoke("delete_todo", { sessionId, id: item.id });
    await loadTodos();
  };

  const handleClearCompleted = async () => {
    if (!sessionId) return;
    await invoke("clear_completed_todos", { sessionId });
    await loadTodos();
  };

  const completedCount = todos.filter(
    (t) => t.status === "done" || t.status === "skipped",
  ).length;

  return (
    <div className="flex flex-col gap-3 p-3 text-sm">
      <div className="flex items-center justify-between">
        <span className="font-medium text-neutral-200">
          Session Todos ({todos.length})
        </span>
        {completedCount > 0 && (
          <button
            type="button"
            onClick={() => void handleClearCompleted()}
            className="text-xs text-neutral-400 hover:text-neutral-200"
          >
            Clear completed ({completedCount})
          </button>
        )}
      </div>

      <form onSubmit={(e) => void handleAdd(e)} className="flex gap-2">
        <input
          type="text"
          value={newTitle}
          onChange={(e) => setNewTitle(e.target.value)}
          placeholder={sessionId ? "Add a todo..." : "Start a session to add todos"}
          disabled={!sessionId}
          className="flex-1 rounded border border-neutral-700 bg-neutral-900 px-2.5 py-1.5 text-xs text-neutral-100 placeholder-neutral-500 focus:border-neutral-500 focus:outline-none"
        />
        <button
          type="submit"
          disabled={!sessionId || !newTitle.trim()}
          className="rounded bg-neutral-800 px-2.5 py-1.5 text-xs font-medium text-neutral-200 hover:bg-neutral-700 disabled:opacity-40"
        >
          Add
        </button>
      </form>

      {loading && todos.length === 0 ? (
        <div className="text-xs text-neutral-500">Loading todos...</div>
      ) : todos.length === 0 ? (
        <div className="text-xs text-neutral-500">
          No todos yet. Both you and the agent can track tasks here.
        </div>
      ) : (
        <ul className="flex flex-col gap-1.5">
          {todos.map((item) => (
            <li
              key={item.id}
              className="flex items-start justify-between gap-2 rounded border border-neutral-800 bg-neutral-900/60 px-2.5 py-2"
            >
              <button
                type="button"
                onClick={() => void handleCycleStatus(item)}
                title={`Status: ${item.status} (click to cycle)`}
                className="mt-0.5 shrink-0 font-mono text-xs text-neutral-300 hover:text-white"
              >
                {STATUS_BADGE[item.status] ?? "○"}
              </button>
              <div className="min-w-0 flex-1">
                <div
                  className={
                    item.status === "done" || item.status === "skipped"
                      ? "text-xs text-neutral-500 line-through"
                      : "text-xs text-neutral-100"
                  }
                >
                  {item.title}
                </div>
                {item.description && (
                  <div className="mt-0.5 text-[11px] text-neutral-400">
                    {item.description}
                  </div>
                )}
              </div>
              <button
                type="button"
                onClick={() => void handleDelete(item)}
                title="Delete todo"
                className="shrink-0 text-xs text-neutral-500 hover:text-red-400"
              >
                ×
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
