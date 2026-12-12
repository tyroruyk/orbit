import { memo, useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { BookOpen, Loader2 } from "lucide-react";
import { memoryStatusLabel, type ProjectMemory } from "../../lib/agentMemory";
import type { WorkspaceIndexSummary } from "../../lib/types";

type SummaryPanelProps = {
  workspace: string;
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
  onOpenFile,
}: SummaryPanelProps) {
  const [summary, setSummary] = useState<WorkspaceIndexSummary | null>(null);
  const [memory, setMemory] = useState<ProjectMemory | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);

  const load = useCallback(async () => {
    if (!workspace) return;
    setLoading(true);
    setError(null);

    const [summaryResult, memoryResult] = await Promise.allSettled([
      invoke<WorkspaceIndexSummary>("summarize_agent_index", { workspace }),
      invoke<ProjectMemory>("get_agent_project_memory", { workspace }),
    ]);

    if (summaryResult.status === "fulfilled") {
      setSummary(summaryResult.value);
    } else {
      setSummary(null);
      setError(String(summaryResult.reason));
    }

    if (memoryResult.status === "fulfilled") {
      setMemory(memoryResult.value);
    } else {
      setMemory(null);
    }

    setLoading(false);
  }, [workspace]);

  useEffect(() => {
    void load();
  }, [load]);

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
