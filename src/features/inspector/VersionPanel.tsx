import { useCallback, useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ArrowDown,
  ArrowUp,
  Check,
  ChevronDown,
  GitBranch,
  GitCommit,
  Minus,
  Plus,
  RefreshCw,
  RotateCcw,
  Sparkles,
  X,
} from "lucide-react";

type GitFileChange = {
  path: string;
  status: string;
};

type GitStatus = {
  isRepo: boolean;
  branch: string;
  ahead: number;
  behind: number;
  staged: GitFileChange[];
  unstaged: GitFileChange[];
  untracked: GitFileChange[];
};

type GitCommitEntry = {
  hash: string;
  shortHash: string;
  message: string;
  author: string;
  relativeTime: string;
};

type VersionPanelProps = {
  workspace: string | null;
  pendingApprovalCount: number;
  approvalsSlot: ReactNode;
};

export default function VersionPanel({
  workspace,
  pendingApprovalCount,
  approvalsSlot,
}: VersionPanelProps) {
  const [status, setStatus] = useState<GitStatus | null>(null);
  const [branches, setBranches] = useState<string[]>([]);
  const [branchMenuOpen, setBranchMenuOpen] = useState(false);
  const [newBranchName, setNewBranchName] = useState("");
  const [commits, setCommits] = useState<GitCommitEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [commitMsg, setCommitMsg] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [bottomTab, setBottomTab] = useState<"approvals" | "commits">(
    pendingApprovalCount > 0 ? "approvals" : "commits"
  );
  const [diffPreview, setDiffPreview] = useState<{
    path: string;
    staged: boolean;
    text: string;
  } | null>(null);

  useEffect(() => {
    if (pendingApprovalCount > 0) {
      setBottomTab("approvals");
    }
  }, [pendingApprovalCount]);

  const refresh = useCallback(async () => {
    if (!workspace) {
      setStatus(null);
      setCommits([]);
      return;
    }
    setLoading(true);
    try {
      const st = await invoke<GitStatus>("git_status", { workspace });
      setStatus(st);
      if (st.isRepo) {
        const [log, br] = await Promise.all([
          invoke<GitCommitEntry[]>("git_log", {
            workspace,
            limit: 20,
          }),
          invoke<string[]>("git_branches", { workspace }),
        ]);
        setCommits(log);
        setBranches(br);
      } else {
        setCommits([]);
        setBranches([]);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [workspace]);

  useEffect(() => {
    setDiffPreview(null);
    setBranchMenuOpen(false);
    setNewBranchName("");
    setError(null);
    setNotice(null);
    void refresh();
  }, [refresh]);

  async function runAction(
    key: string,
    fn: () => Promise<void>,
    successMsg?: string
  ) {
    setBusy(key);
    setError(null);
    setNotice(null);
    try {
      await fn();
      if (successMsg) setNotice(successMsg);
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  async function handleViewDiff(path: string, staged: boolean) {
    if (!workspace) return;
    if (diffPreview && diffPreview.path === path && diffPreview.staged === staged) {
      setDiffPreview(null);
      return;
    }
    try {
      const text = await invoke<string>("git_diff", {
        workspace,
        path,
        staged,
      });
      setDiffPreview({
        path,
        staged,
        text: text.trim() || "(No diff output — file may be binary or untracked.)",
      });
    } catch (e) {
      setError(String(e));
    }
  }

  function handleGenerateCommitMessage() {
    if (!status) return;
    const pool =
      status.staged.length > 0
        ? status.staged
        : [...status.unstaged, ...status.untracked];
    if (pool.length === 0) return;

    const baseName = (p: string) => p.split("/").pop() || p;
    const allAdded = pool.every((f) => f.status === "A" || f.status === "?");
    const allDeleted = pool.every((f) => f.status === "D");
    const prefix = allAdded ? "feat" : allDeleted ? "chore" : "chore";

    let generated: string;
    if (pool.length === 1) {
      const f = pool[0];
      const name = baseName(f.path);
      if (f.status === "A" || f.status === "?") {
        generated = `feat: add ${name}`;
      } else if (f.status === "D") {
        generated = `chore: remove ${name}`;
      } else {
        generated = `chore: update ${name}`;
      }
    } else if (pool.length <= 3) {
      const names = pool.map((f) => baseName(f.path)).join(", ");
      const verb = allAdded ? "add" : allDeleted ? "remove" : "update";
      generated = `${prefix}: ${verb} ${names}`;
    } else {
      const firstTwo = pool
        .slice(0, 2)
        .map((f) => baseName(f.path))
        .join(", ");
      const verb = allAdded ? "add" : allDeleted ? "remove" : "update";
      generated = `${prefix}: ${verb} ${firstTwo} and ${pool.length - 2} more`;
    }

    setCommitMsg(generated);
    setNotice("Generated commit message.");
  }

  const workingChangesCount =
    (status?.unstaged.length ?? 0) + (status?.untracked.length ?? 0);
  const stagedCount = status?.staged.length ?? 0;
  const totalChangesCount = stagedCount + workingChangesCount;

  return (
    <div
      className="inspector-pane"
      style={{
        display: "flex",
        flexDirection: "column",
        flex: 1,
        minHeight: 0,
        height: "100%",
        gap: 0,
        padding: 0,
        overflow: "hidden",
      }}
    >
      {/* TOP PANE: Git Working Tree */}
      <div
        style={{
          flex: "6 1 0%",
          minHeight: 0,
          display: "flex",
          flexDirection: "column",
          overflow: "hidden",
          padding: "10px 12px",
          gap: 8,
        }}
      >
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 6,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 6, minWidth: 0 }}>
            {workspace && status?.isRepo ? (
              <button
                type="button"
                className="secondary-button"
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 5,
                  padding: "3px 7px",
                  fontSize: 12,
                  minWidth: 0,
                }}
                onClick={() => setBranchMenuOpen((v) => !v)}
                title="Switch or create branch"
              >
                <GitBranch size={12} />
                <strong
                  style={{
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                  }}
                >
                  {status.branch}
                </strong>
                <ChevronDown size={11} style={{ opacity: 0.7 }} />
              </button>
            ) : (
              <>
                <GitBranch size={13} />
                <strong
                  style={{
                    fontSize: 12,
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                  }}
                >
                  {!workspace ? "No workspace" : "Git"}
                </strong>
              </>
            )}
            {status?.isRepo && (status.ahead > 0 || status.behind > 0) && (
              <span style={{ fontSize: 11, opacity: 0.7 }}>
                {status.ahead > 0 ? `↑${status.ahead}` : ""}
                {status.behind > 0 ? ` ↓${status.behind}` : ""}
              </span>
            )}
          </div>
          {workspace && status?.isRepo && (
            <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
              <button
                type="button"
                className="secondary-button"
                style={{ padding: "3px 6px", fontSize: 11 }}
                disabled={busy !== null}
                title="Git Pull"
                onClick={() =>
                  void runAction(
                    "pull",
                    async () => {
                      await invoke("git_pull", { workspace });
                    },
                    "Pulled latest changes."
                  )
                }
              >
                <ArrowDown size={12} />
              </button>
              <button
                type="button"
                className="secondary-button"
                style={{ padding: "3px 6px", fontSize: 11 }}
                disabled={busy !== null}
                title="Git Push"
                onClick={() =>
                  void runAction(
                    "push",
                    async () => {
                      await invoke("git_push", { workspace });
                    },
                    "Pushed commits."
                  )
                }
              >
                <ArrowUp size={12} />
              </button>
              <button
                type="button"
                className="secondary-button"
                style={{ padding: "3px 6px", fontSize: 11 }}
                disabled={loading || busy !== null}
                title="Refresh Git status"
                onClick={() => void refresh()}
              >
                <RefreshCw size={12} />
              </button>
            </div>
          )}
        </div>

        {!workspace ? (
          <div className="inspector-empty" style={{ padding: "16px 8px" }}>
            <GitBranch size={18} />
            <p>Open a workspace folder to use Git.</p>
          </div>
        ) : status && !status.isRepo ? (
          <div className="inspector-empty" style={{ padding: "16px 8px" }}>
            <GitBranch size={18} />
            <p>This folder is not a Git repository.</p>
            <button
              type="button"
              className="primary-button"
              style={{ marginTop: 8 }}
              disabled={busy !== null}
              onClick={() =>
                void runAction(
                  "init",
                  async () => {
                    await invoke("git_init", { workspace });
                  },
                  "Initialized Git repository."
                )
              }
            >
              <span>{busy === "init" ? "Initializing…" : "Initialize Git"}</span>
            </button>
          </div>
        ) : (
          <>
            {branchMenuOpen && (
              <div
                style={{
                  border: "1px solid var(--border-subtle, rgba(255,255,255,0.1))",
                  borderRadius: 6,
                  padding: 8,
                  display: "flex",
                  flexDirection: "column",
                  gap: 6,
                }}
              >
                <div
                  style={{
                    maxHeight: 110,
                    overflowY: "auto",
                    display: "flex",
                    flexDirection: "column",
                    gap: 2,
                  }}
                >
                  {branches.map((b) => {
                    const active = b === status?.branch;
                    return (
                      <button
                        key={b}
                        type="button"
                        className="secondary-button"
                        style={{
                          display: "flex",
                          alignItems: "center",
                          justifyContent: "space-between",
                          padding: "4px 8px",
                          fontSize: 12,
                          textAlign: "left",
                          opacity: active ? 1 : 0.85,
                        }}
                        disabled={busy !== null || active}
                        onClick={() =>
                          void runAction(
                            `checkout:${b}`,
                            async () => {
                              await invoke("git_checkout", {
                                workspace,
                                branch: b,
                                create: false,
                              });
                              setBranchMenuOpen(false);
                              setDiffPreview(null);
                            },
                            `Switched to branch "${b}".`
                          )
                        }
                      >
                        <span
                          style={{
                            overflow: "hidden",
                            textOverflow: "ellipsis",
                            whiteSpace: "nowrap",
                          }}
                        >
                          {b}
                        </span>
                        {active && <Check size={11} />}
                      </button>
                    );
                  })}
                </div>
                <div style={{ display: "flex", gap: 4 }}>
                  <input
                    type="text"
                    className="skills-input"
                    style={{ flex: 1, fontSize: 11, padding: "4px 7px" }}
                    placeholder="New branch name…"
                    value={newBranchName}
                    onChange={(e) => setNewBranchName(e.target.value)}
                    onKeyDown={(e) => {
                      if (
                        e.key === "Enter" &&
                        newBranchName.trim() &&
                        busy === null
                      ) {
                        const target = newBranchName.trim();
                        void runAction(
                          "create-branch",
                          async () => {
                            await invoke("git_checkout", {
                              workspace,
                              branch: target,
                              create: true,
                            });
                            setNewBranchName("");
                            setBranchMenuOpen(false);
                            setDiffPreview(null);
                          },
                          `Created and switched to "${target}".`
                        );
                      }
                    }}
                  />
                  <button
                    type="button"
                    className="primary-button"
                    style={{ padding: "4px 8px", fontSize: 11 }}
                    disabled={busy !== null || !newBranchName.trim()}
                    title="Create and switch to branch"
                    onClick={() => {
                      const target = newBranchName.trim();
                      void runAction(
                        "create-branch",
                        async () => {
                          await invoke("git_checkout", {
                            workspace,
                            branch: target,
                            create: true,
                          });
                          setNewBranchName("");
                          setBranchMenuOpen(false);
                          setDiffPreview(null);
                        },
                        `Created and switched to "${target}".`
                      );
                    }}
                  >
                    <Plus size={11} />
                  </button>
                </div>
              </div>
            )}

            {/* Commit box */}
            <div style={{ display: "flex", gap: 6 }}>
              <div style={{ position: "relative", flex: 1, minWidth: 0 }}>
                <input
                  type="text"
                  className="skills-input"
                  style={{ width: "100%", fontSize: 12, padding: "5px 28px 5px 8px" }}
                  placeholder="Commit message…"
                  value={commitMsg}
                  onChange={(e) => setCommitMsg(e.target.value)}
                  onKeyDown={(e) => {
                    if (
                      e.key === "Enter" &&
                      commitMsg.trim() &&
                      stagedCount > 0 &&
                      busy === null
                    ) {
                      void runAction(
                        "commit",
                        async () => {
                          await invoke("git_commit", {
                            workspace,
                            message: commitMsg,
                          });
                          setCommitMsg("");
                          setDiffPreview(null);
                        },
                        "Committed staged changes."
                      );
                    }
                  }}
                />
                <button
                  type="button"
                  disabled={busy !== null || totalChangesCount === 0}
                  title={
                    totalChangesCount === 0
                      ? "No changes to summarize"
                      : "Generate commit message"
                  }
                  aria-label="Generate commit message"
                  onClick={handleGenerateCommitMessage}
                  style={{
                    position: "absolute",
                    right: 4,
                    top: "50%",
                    transform: "translateY(-50%)",
                    display: "inline-flex",
                    alignItems: "center",
                    justifyContent: "center",
                    width: 20,
                    height: 20,
                    padding: 0,
                    border: "none",
                    borderRadius: 4,
                    background: "transparent",
                    color: "inherit",
                    opacity: busy !== null || totalChangesCount === 0 ? 0.3 : 0.7,
                    cursor:
                      busy !== null || totalChangesCount === 0
                        ? "not-allowed"
                        : "pointer",
                  }}
                >
                  <Sparkles size={12} />
                </button>
              </div>
              <button
                type="button"
                className="primary-button"
                style={{ padding: "5px 10px", fontSize: 12 }}
                disabled={busy !== null || !commitMsg.trim() || stagedCount === 0}
                title={
                  stagedCount === 0
                    ? "Stage at least one file to commit"
                    : "Commit staged changes"
                }
                onClick={() =>
                  void runAction(
                    "commit",
                    async () => {
                      await invoke("git_commit", {
                        workspace,
                        message: commitMsg,
                      });
                      setCommitMsg("");
                      setDiffPreview(null);
                    },
                    "Committed staged changes."
                  )
                }
              >
                <Check size={12} />
                <span>Commit</span>
              </button>
            </div>

            {notice && (
              <div style={{ fontSize: 11, color: "var(--success, #3fb950)" }}>
                {notice}
              </div>
            )}
            {error && (
              <div style={{ fontSize: 11, color: "var(--danger, #e5534b)" }}>
                {error}
              </div>
            )}

            {/* File lists */}
            <div
              style={{
                flex: 1,
                minHeight: 0,
                overflowY: "auto",
                display: "flex",
                flexDirection: "column",
                gap: 8,
              }}
            >
              {stagedCount === 0 && workingChangesCount === 0 ? (
                <div style={{ fontSize: 12, opacity: 0.65, padding: "8px 2px" }}>
                  Working tree clean.
                </div>
              ) : (
                <>
                  {stagedCount > 0 && (
                    <div>
                      <div
                        style={{
                          display: "flex",
                          alignItems: "center",
                          justifyContent: "space-between",
                          fontSize: 11,
                          opacity: 0.75,
                          marginBottom: 4,
                        }}
                      >
                        <span>STAGED ({stagedCount})</span>
                        <button
                          type="button"
                          className="secondary-button"
                          style={{ padding: "1px 6px", fontSize: 10 }}
                          disabled={busy !== null}
                          onClick={() =>
                            void runAction("unstage-all", async () => {
                              await invoke("git_unstage", {
                                workspace,
                                paths: [],
                              });
                            })
                          }
                        >
                          Unstage all
                        </button>
                      </div>
                      {status?.staged.map((f) => (
                        <div
                          key={`staged:${f.path}`}
                          style={{
                            display: "flex",
                            alignItems: "center",
                            justifyContent: "space-between",
                            gap: 6,
                            padding: "3px 4px",
                            fontSize: 12,
                            borderRadius: 4,
                            cursor: "pointer",
                          }}
                          onClick={() => void handleViewDiff(f.path, true)}
                        >
                          <span
                            style={{
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                            }}
                            title={f.path}
                          >
                            <code style={{ marginRight: 6, opacity: 0.75 }}>
                              {f.status}
                            </code>
                            {f.path}
                          </span>
                          <button
                            type="button"
                            className="secondary-button"
                            style={{ padding: "2px 4px" }}
                            title="Unstage"
                            disabled={busy !== null}
                            onClick={(e) => {
                              e.stopPropagation();
                              void runAction(`unstage:${f.path}`, async () => {
                                await invoke("git_unstage", {
                                  workspace,
                                  paths: [f.path],
                                });
                              });
                            }}
                          >
                            <Minus size={11} />
                          </button>
                        </div>
                      ))}
                    </div>
                  )}

                  {workingChangesCount > 0 && (
                    <div>
                      <div
                        style={{
                          display: "flex",
                          alignItems: "center",
                          justifyContent: "space-between",
                          fontSize: 11,
                          opacity: 0.75,
                          marginBottom: 4,
                        }}
                      >
                        <span>CHANGES ({workingChangesCount})</span>
                        <button
                          type="button"
                          className="secondary-button"
                          style={{ padding: "1px 6px", fontSize: 10 }}
                          disabled={busy !== null}
                          onClick={() =>
                            void runAction("stage-all", async () => {
                              await invoke("git_stage", {
                                workspace,
                                paths: [],
                              });
                            })
                          }
                        >
                          Stage all
                        </button>
                      </div>
                      {[
                        ...(status?.unstaged.map((f) => ({
                          ...f,
                          isUntracked: false,
                        })) ?? []),
                        ...(status?.untracked.map((f) => ({
                          ...f,
                          isUntracked: true,
                        })) ?? []),
                      ].map((f) => (
                        <div
                          key={`work:${f.path}`}
                          style={{
                            display: "flex",
                            alignItems: "center",
                            justifyContent: "space-between",
                            gap: 6,
                            padding: "3px 4px",
                            fontSize: 12,
                            borderRadius: 4,
                            cursor: "pointer",
                          }}
                          onClick={() => void handleViewDiff(f.path, false)}
                        >
                          <span
                            style={{
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                            }}
                            title={f.path}
                          >
                            <code style={{ marginRight: 6, opacity: 0.75 }}>
                              {f.status}
                            </code>
                            {f.path}
                          </span>
                          <div style={{ display: "flex", gap: 4 }}>
                            <button
                              type="button"
                              className="secondary-button"
                              style={{ padding: "2px 4px" }}
                              title="Stage"
                              disabled={busy !== null}
                              onClick={(e) => {
                                e.stopPropagation();
                                void runAction(`stage:${f.path}`, async () => {
                                  await invoke("git_stage", {
                                    workspace,
                                    paths: [f.path],
                                  });
                                });
                              }}
                            >
                              <Plus size={11} />
                            </button>
                            <button
                              type="button"
                              className="secondary-button"
                              style={{ padding: "2px 4px" }}
                              title="Discard changes"
                              disabled={busy !== null}
                              onClick={(e) => {
                                e.stopPropagation();
                                void runAction(`discard:${f.path}`, async () => {
                                  await invoke("git_discard", {
                                    workspace,
                                    path: f.path,
                                    untracked: f.isUntracked,
                                  });
                                });
                              }}
                            >
                              <RotateCcw size={11} />
                            </button>
                          </div>
                        </div>
                      ))}
                    </div>
                  )}
                </>
              )}

              {diffPreview && (
                <div
                  style={{
                    border: "1px solid var(--border-subtle, rgba(255,255,255,0.1))",
                    borderRadius: 6,
                    padding: 8,
                    fontSize: 11,
                  }}
                >
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                      marginBottom: 6,
                    }}
                  >
                    <strong>
                      {diffPreview.path} ({diffPreview.staged ? "staged" : "working"})
                    </strong>
                    <button
                      type="button"
                      className="secondary-button"
                      style={{ padding: "1px 4px" }}
                      onClick={() => setDiffPreview(null)}
                    >
                      <X size={11} />
                    </button>
                  </div>
                  <pre
                    style={{
                      margin: 0,
                      maxHeight: 160,
                      overflow: "auto",
                      whiteSpace: "pre-wrap",
                      wordBreak: "break-word",
                      fontFamily: "var(--font-mono, monospace)",
                      fontSize: 11,
                    }}
                  >
                    {diffPreview.text}
                  </pre>
                </div>
              )}
            </div>
          </>
        )}
      </div>

      {/* BOTTOM PANE: Commits / Approvals */}
      <div
        style={{
          flex: "4 1 0%",
          minHeight: 0,
          display: "flex",
          flexDirection: "column",
          borderTop: "1px solid var(--border-subtle, rgba(255,255,255,0.1))",
          padding: "8px 12px",
          gap: 8,
          overflow: "hidden",
        }}
      >
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "flex-start",
          }}
        >
          <div
            className="segmented-control"
            role="tablist"
            aria-label="Version history"
            style={{ width: "fit-content" }}
          >
            <button
              type="button"
              role="tab"
              aria-selected={bottomTab === "commits"}
              className={`segmented-btn ${bottomTab === "commits" ? "active" : ""}`}
              style={{ fontSize: 11, padding: "3px 8px" }}
              onClick={() => setBottomTab("commits")}
            >
              Commits
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={bottomTab === "approvals"}
              className={`segmented-btn ${bottomTab === "approvals" ? "active" : ""}`}
              style={{ fontSize: 11, padding: "3px 8px" }}
              onClick={() => setBottomTab("approvals")}
            >
              Approvals{pendingApprovalCount > 0 ? ` (${pendingApprovalCount})` : ""}
            </button>
          </div>
        </div>

        <div style={{ flex: 1, minHeight: 0, overflowY: "auto" }}>
          {bottomTab === "approvals" ? (
            approvalsSlot
          ) : commits.length === 0 ? (
            <div className="inspector-empty" style={{ padding: "16px 8px" }}>
              <GitCommit size={18} />
              <p>No commits yet.</p>
            </div>
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
              {commits.map((c) => (
                <div
                  key={c.hash}
                  style={{
                    display: "flex",
                    flexDirection: "column",
                    gap: 2,
                    padding: "4px 6px",
                    borderRadius: 4,
                    fontSize: 12,
                  }}
                >
                  <div
                    style={{
                      display: "flex",
                      alignItems: "baseline",
                      gap: 6,
                    }}
                  >
                    <code style={{ fontSize: 11, opacity: 0.7 }}>{c.shortHash}</code>
                    <span
                      style={{
                        overflow: "hidden",
                        textOverflow: "ellipsis",
                        whiteSpace: "nowrap",
                      }}
                      title={c.message}
                    >
                      {c.message}
                    </span>
                  </div>
                  <div style={{ fontSize: 11, opacity: 0.6 }}>
                    {c.author} · {c.relativeTime}
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
