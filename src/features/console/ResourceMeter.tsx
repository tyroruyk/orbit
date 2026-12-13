import { memo, useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  Activity,
  AlertTriangle,
  ChevronDown,
  ChevronRight,
  Clock,
  ListTodo,
  Wrench,
} from "lucide-react";
import type { MeterSnapshot, TodoItem, TodoStatus } from "../../lib/types";

type ResourceMeterProps = {
  meter: MeterSnapshot | null;
  isStreaming: boolean;
  sessionId: string | null;
  todoRefreshNonce?: number;
};

const STATUS_BADGE: Record<TodoStatus, string> = {
  pending: "○",
  in_progress: "◐",
  done: "●",
  blocked: "✕",
  skipped: "–",
};

function formatElapsed(ms: number): string {
  if (ms < 1000) return `${ms}ms`;
  const secs = ms / 1000;
  if (secs < 60) return `${secs.toFixed(1)}s`;
  const mins = Math.floor(secs / 60);
  const rem = Math.round(secs % 60);
  return `${mins}m ${rem}s`;
}

function formatTokens(tokens: number): string {
  if (tokens >= 1000) return `${(tokens / 1000).toFixed(1)}k`;
  return `${tokens}`;
}

const ResourceMeter = memo(function ResourceMeter({
  meter,
  isStreaming,
  sessionId,
  todoRefreshNonce = 0,
}: ResourceMeterProps) {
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
  }, [loadTodos, todoRefreshNonce]);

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

  if (!meter && todos.length === 0) {
    return null;
  }

  const pct = meter
    ? Math.min(100, Math.max(0, Math.round(meter.contextPercent)))
    : 0;
  const completedCount = todos.filter(
    (t) => t.status === "done" || t.status === "skipped"
  ).length;

  return (
    <div
      className={`resource-meter-wrap ${
        meter?.lowBudget ? "resource-meter-warn" : ""
      } ${expanded ? "is-expanded" : ""}`}
      role="status"
      aria-live="polite"
    >
      {expanded && (
        <div className="meter-todo-drawer">
          {todos.length === 0 ? (
            <div className="todo-empty">No todos yet.</div>
          ) : (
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
          )}
        </div>
      )}

      <button
        type="button"
        className="resource-meter resource-meter-toggle"
        onClick={() => setExpanded((prev) => !prev)}
        aria-expanded={expanded}
        title="Click to toggle todos"
      >
        {meter && (
          <>
            <div className="meter-item">
              <Activity size={12} className={isStreaming ? "pulse" : ""} />
              <span>
                Round {meter.round}/{meter.maxRounds}
              </span>
            </div>

            <div className="meter-item meter-context">
              {meter.contextLimit > 0 ? (
                <>
                  <span>Context {pct}%</span>
                  <div className="meter-bar">
                    <div
                      className="meter-bar-fill"
                      style={{ width: `${pct}%` }}
                      data-warn={pct >= 75}
                    />
                  </div>
                </>
              ) : (
                <span>~{formatTokens(meter.estimatedTokens)} tok</span>
              )}
            </div>

            <div className="meter-item">
              <Wrench size={12} />
              <span>{meter.toolCalls} tools</span>
            </div>

            <div className="meter-item">
              <Clock size={12} />
              <span>{formatElapsed(meter.elapsedMs)}</span>
            </div>

            {meter.lowBudget && (
              <div className="meter-item meter-warning-tag">
                <AlertTriangle size={12} />
                <span>Low budget</span>
              </div>
            )}
          </>
        )}

        <div className="meter-item meter-todo-trigger">
          <ListTodo size={12} />
          <span>
            Todos {todos.length > 0 ? `${completedCount}/${todos.length}` : "0"}
          </span>
          {expanded ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
        </div>
      </button>
    </div>
  );
});

export default ResourceMeter;
