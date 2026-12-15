import { memo, useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { BookOpen, Loader2 } from "lucide-react";
import { memoryStatusLabel, type ProjectMemory } from "../../lib/agentMemory";
import type { WorkspaceIndexSummary } from "../../lib/types";

type IndexProgressEvent = {
  workspace: string;
  phase: string;
  current: number;
  total: number;
  file: string;
  largeFiles?: number;
  done: boolean;
};

type SummaryPanelProps = {
  workspace: string;
  refreshNonce?: number;
  onOpenFile: (relativePath: string) => void;
};

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/**
 * A digest of the workspace: what is in it, and the standing instructions
 * the agent follows while working there.
 *
 * This is the Chat-mode counterpart to the code-mode Files tab — the point of
 * it is to answer "what am I looking at?" before asking anything of the model.
 */
const SummaryPanel = memo(function SummaryPanel({
  workspace,
  refreshNonce = 0,
  onOpenFile,
}: SummaryPanelProps) {
  const [summary, setSummary] = useState<WorkspaceIndexSummary | null>(null);
  const [memory, setMemory] = useState<ProjectMemory | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [indexProgress, setIndexProgress] = useState<IndexProgressEvent | null>(
    null
  );
  const [deferredLargeFiles, setDeferredLargeFiles] = useState<number>(0);

  const load = useCallback(
    async (silent = false) => {
      if (!workspace) return;
      if (!silent) setLoading(true);
      setError(null);

      const [summaryResult, memoryResult] = await Promise.allSettled([
        invoke<WorkspaceIndexSummary>("summarize_agent_index", { workspace }),
        invoke<ProjectMemory>("get_agent_project_memory", { workspace }),
      ]);

      if (summaryResult.status === "fulfilled") {
        setSummary(summaryResult.value);
      } else if (!silent) {
        setSummary(null);
        setError(String(summaryResult.reason));
      }

      if (memoryResult.status === "fulfilled") {
        setMemory(memoryResult.value);
      } else if (!silent) {
        setMemory(null);
      }

      if (!silent) setLoading(false);
    },
    [workspace]
  );

  useEffect(() => {
    void load(false);
  }, [load]);

  useEffect(() => {
    if (refreshNonce > 0) {
      void load(true);
    }
  }, [refreshNonce, load]);

  const isIndexing = indexProgress !== null;

  useEffect(() => {
    const onFocus = () => void load(true);
    window.addEventListener("focus", onFocus);
    return () => {
      window.removeEventListener("focus", onFocus);
    };
  }, [load]);

  useEffect(() => {
    if (!isIndexing) return;
    const timer = window.setInterval(() => {
      void load(true);
    }, 5000);
    return () => {
      window.clearInterval(timer);
    };
  }, [isIndexing, load]);

  useEffect(() => {
    if (!workspace) return;
    const unlistenPromise = listen<IndexProgressEvent>(
      "index:progress",
      (event) => {
        const p = event.payload;
        if (p.workspace !== workspace) return;
        if (p.done) {
          setIndexProgress(null);
          setDeferredLargeFiles(p.largeFiles ?? 0);
          void load(true);
        } else {
          setIndexProgress(p);
          if (p.phase === "metadata" && p.current > 0) {
            void load(true);
          }
        }
      }
    );
    return () => {
      void unlistenPromise.then((unlisten) => unlisten());
    };
  }, [workspace, load]);

  if (loading) {
    return (
      <div className="inspector-pane inspector-summary-pane">
        <div className="inspector-empty">
          <Loader2 size={20} className="spin" />
          <p>Reading the workspace...</p>
        </div>
      </div>
    );
  }

  const kindEntries = summary
    ? Object.entries(summary.byKind).sort((a, b) => b[1] - a[1])
    : [];

  return (
    <div className="inspector-pane inspector-summary-pane">
      {indexProgress && !indexProgress.done && (
        <div className="index-progress-card" role="status" aria-live="polite">
          <div className="index-progress-head">
            <Loader2 size={12} className="spin" />
            <span>
              {indexProgress.phase === "metadata"
                ? `Indexing metadata (${indexProgress.current}/${indexProgress.total})`
                : `Indexing ${indexProgress.current}/${indexProgress.total}`}
            </span>
            {indexProgress.file && (
              <span className="index-progress-file" title={indexProgress.file}>
                {indexProgress.file}
              </span>
            )}
          </div>
          <div className="index-progress-track">
            <div
              className="index-progress-fill"
              style={{
                width: `${
                  indexProgress.total > 0
                    ? Math.min(
                        100,
                        Math.round(
                          (indexProgress.current / indexProgress.total) * 100
                        )
                      )
                    : 0
                }%`,
              }}
            />
          </div>
        </div>
      )}

      {!indexProgress && deferredLargeFiles > 0 && (
        <div className="index-progress-card" role="status">
          <div className="index-progress-head">
            <span>
              {deferredLargeFiles} large file
              {deferredLargeFiles === 1 ? "" : "s"} (&gt;10 MB) — index now or
              later?
            </span>
          </div>
          <div className="index-progress-actions">
            <button
              type="button"
              className="index-progress-btn is-primary"
              onClick={() => {
                setDeferredLargeFiles(0);
                void invoke("index_agent_workspace", {
                  workspace,
                  includeLargeFiles: true,
                });
              }}
            >
              Index now
            </button>
            <button
              type="button"
              className="index-progress-btn"
              onClick={() => setDeferredLargeFiles(0)}
            >
              Later
            </button>
          </div>
        </div>
      )}

      {error && <small className="inspector-error">{error}</small>}

      {summary && (
        <>
          <section className="inspector-section">
            <div className="inspector-section-title">
              <BookOpen size={13} />
              <span>At a glance</span>
            </div>
            <div className="summary-stats">
              <div className="summary-stat">
                <strong>{summary.fileCount}</strong>
                <span>files</span>
              </div>
              <div className="summary-stat">
                <strong>{summary.indexedCount}</strong>
                <span>searchable</span>
              </div>
              <div className="summary-stat">
                <strong>{formatBytes(summary.totalBytes)}</strong>
                <span>on disk</span>
              </div>
            </div>
          </section>

          {kindEntries.length > 0 && (
            <section className="inspector-section">
              <div className="inspector-section-title">
                <span>Contents</span>
              </div>
              <div className="summary-kinds">
                {kindEntries.map(([kind, count]) => (
                  <span key={kind} className="summary-kind-chip">
                    <span className="summary-kind-count">{count}</span>
                    {kind}
                  </span>
                ))}
              </div>
            </section>
          )}

          {summary.largestFiles.length > 0 && (
            <section className="inspector-section">
              <div className="inspector-section-title">
                <span>Largest files</span>
              </div>
              <div className="summary-file-list">
                {summary.largestFiles.map((file) => (
                  <button
                    key={file.path}
                    type="button"
                    className="summary-file"
                    onClick={() => onOpenFile(file.path)}
                    title={file.path}
                  >
                    <span className="summary-file-name">{file.name}</span>
                    <span className="summary-file-size">
                      {formatBytes(file.sizeBytes)}
                    </span>
                  </button>
                ))}
              </div>
            </section>
          )}
        </>
      )}

      {memory && (
        <section className="inspector-section">
          <div className="inspector-section-title">
            <span>Workspace instructions</span>
          </div>
          <small className="inspector-muted">{memoryStatusLabel(memory)}</small>
          {memory.content ? (
            <pre className="summary-instructions">{memory.content}</pre>
          ) : (
            <p className="inspector-muted">
              No standing instructions yet. Add an ORBIT.md or CLAUDE.md to the
              folder root, or set them in the Code mode's Harness tab.
            </p>
          )}
        </section>
      )}
    </div>
  );
});

export default SummaryPanel;
