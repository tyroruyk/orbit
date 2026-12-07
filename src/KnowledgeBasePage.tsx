import { useEffect, useMemo, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  FileText,
  Library,
  Maximize2,
  MessageSquare,
  Plus,
  Share2,
  Trash2,
  X,
} from "lucide-react";
import GraphCanvas, { type GraphData } from "./components/GraphCanvas";
import {
  addKnowledgeBaseFiles,
  createKnowledgeBase,
  deleteKnowledgeBase,
  getKnowledgeBaseFiles,
  getKnowledgeBases,
  removeKnowledgeBaseFile,
  type IndexedFile,
  type KnowledgeBase,
} from "./lib/database";

type KnowledgeBasePageProps = {
  indexedFiles: IndexedFile[];
  onOpenFullGraph: (knowledgeBaseId: string) => void;
  onAskAboutNode: (knowledgeBaseId: string, prompt: string) => void;
};

const SOURCE_LIST_LIMIT = 100;

function formatFileSize(size: number): string {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
  return `${(size / (1024 * 1024)).toFixed(1)} MB`;
}

function getErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export default function KnowledgeBasePage({
  indexedFiles,
  onOpenFullGraph,
  onAskAboutNode,
}: KnowledgeBasePageProps) {
  const [knowledgeBases, setKnowledgeBases] = useState<KnowledgeBase[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);
  const [sourceFiles, setSourceFiles] = useState<IndexedFile[]>([]);
  const [newName, setNewName] = useState("");
  const [sourceQuery, setSourceQuery] = useState("");
  const [selectedPaths, setSelectedPaths] = useState<Set<string>>(
    () => new Set()
  );
  const [isAddingSources, setIsAddingSources] = useState(false);
  const [isDeleteConfirming, setIsDeleteConfirming] = useState(false);
  const [isLoadingBases, setIsLoadingBases] = useState(true);
  const [isLoadingSources, setIsLoadingSources] = useState(false);
  const [isSaving, setIsSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [kbGraph, setKbGraph] = useState<GraphData | null>(null);
  const [isLoadingGraph, setIsLoadingGraph] = useState(false);
  const [selectedGraphNodeKey, setSelectedGraphNodeKey] = useState<
    string | null
  >(null);

  useEffect(() => {
    let cancelled = false;
    getKnowledgeBases()
      .then((bases) => {
        if (!cancelled) {
          setKnowledgeBases(bases);
          setActiveId(bases[0]?.id ?? null);
        }
      })
      .catch((loadError: unknown) => {
        if (!cancelled) setError(`Could not load knowledge bases: ${getErrorMessage(loadError)}`);
      })
      .finally(() => {
        if (!cancelled) setIsLoadingBases(false);
      });

    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    setSelectedPaths(new Set());
    setSourceQuery("");
    setIsAddingSources(false);
    setIsDeleteConfirming(false);

    if (!activeId) {
      setSourceFiles([]);
      return;
    }

    let cancelled = false;
    setIsLoadingSources(true);
    getKnowledgeBaseFiles(activeId)
      .then((files) => {
        if (!cancelled) setSourceFiles(files);
      })
      .catch((loadError: unknown) => {
        if (!cancelled) setError(`Could not load sources: ${getErrorMessage(loadError)}`);
      })
      .finally(() => {
        if (!cancelled) setIsLoadingSources(false);
      });

    return () => {
      cancelled = true;
    };
  }, [activeId]);

  useEffect(() => {
    setSelectedGraphNodeKey(null);
    if (!activeId || sourceFiles.length === 0) {
      setKbGraph(null);
      return;
    }

    let cancelled = false;
    setIsLoadingGraph(true);
    invoke<GraphData>("get_knowledge_graph", { scopeId: activeId })
      .then((data) => {
        if (!cancelled) setKbGraph(data);
      })
      .catch(() => {
        if (!cancelled) setKbGraph(null);
      })
      .finally(() => {
        if (!cancelled) setIsLoadingGraph(false);
      });

    return () => {
      cancelled = true;
    };
  }, [activeId, sourceFiles]);

  const selectedGraphNode = useMemo(
    () =>
      kbGraph?.nodes.find((n) => n.nodeKey === selectedGraphNodeKey) ?? null,
    [kbGraph, selectedGraphNodeKey]
  );

  const activeKnowledgeBase = knowledgeBases.find(
    (knowledgeBase) => knowledgeBase.id === activeId
  );
  const sourcePaths = useMemo(
    () => new Set(sourceFiles.map((file) => file.path)),
    [sourceFiles]
  );
  const matchingFiles = useMemo(() => {
    const query = sourceQuery.trim().toLocaleLowerCase();
    return indexedFiles.filter(
      (file) =>
        !sourcePaths.has(file.path) &&
        (!query ||
          file.name.toLocaleLowerCase().includes(query) ||
          file.path.toLocaleLowerCase().includes(query))
    );
  }, [indexedFiles, sourcePaths, sourceQuery]);
  const visibleFiles = matchingFiles.slice(0, SOURCE_LIST_LIMIT);

  async function handleCreate(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const name = newName.trim();
    if (!name || isSaving) return;

    setError(null);
    setIsSaving(true);
    try {
      const id = await createKnowledgeBase(name);
      setKnowledgeBases(await getKnowledgeBases());
      setNewName("");
      setActiveId(id);
    } catch (createError) {
      setError(`Could not create knowledge base: ${getErrorMessage(createError)}`);
    } finally {
      setIsSaving(false);
    }
  }

  async function handleDelete() {
    if (!activeKnowledgeBase || isSaving) return;

    setError(null);
    setIsSaving(true);
    try {
      await deleteKnowledgeBase(activeKnowledgeBase.id);
      const bases = await getKnowledgeBases();
      setKnowledgeBases(bases);
      setActiveId(bases[0]?.id ?? null);
      setIsDeleteConfirming(false);
    } catch (deleteError) {
      setError(`Could not delete knowledge base: ${getErrorMessage(deleteError)}`);
    } finally {
      setIsSaving(false);
    }
  }

  function toggleSource(path: string) {
    setSelectedPaths((current) => {
      const next = new Set(current);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  }

  async function handleAddSources() {
    if (!activeId || selectedPaths.size === 0 || isSaving) return;
    setError(null);
    setIsSaving(true);
    try {
      await addKnowledgeBaseFiles(activeId, [...selectedPaths]);
      setSourceFiles(await getKnowledgeBaseFiles(activeId));
      setKnowledgeBases(await getKnowledgeBases());
      setSelectedPaths(new Set());
      setIsAddingSources(false);
    } catch (addError) {
      setError(`Could not add sources: ${getErrorMessage(addError)}`);
    } finally {
      setIsSaving(false);
    }
  }

  async function handleRemoveSource(file: IndexedFile) {
    if (!activeId || isSaving) return;
    setError(null);
    setIsSaving(true);
    try {
      await removeKnowledgeBaseFile(activeId, file.path);
      setSourceFiles((current) =>
        current.filter((source) => source.path !== file.path)
      );
      setKnowledgeBases(await getKnowledgeBases());
    } catch (removeError) {
      setError(`Could not remove source: ${getErrorMessage(removeError)}`);
    } finally {
      setIsSaving(false);
    }
  }

  return (
    <section className="page-content knowledge-page">
      <div className="page-heading">
        <h1>Knowledge Base</h1>
        <p>
          Curate local source sets for a course, project, client, or anything
          you work on. Files stay where they are.
        </p>
      </div>

      {error && (
        <p className="index-error" role="alert">
          {error}
        </p>
      )}

      <div className="knowledge-layout">
        <aside className="knowledge-sidebar">
          <div className="knowledge-sidebar-heading">
            <strong>Your knowledge bases</strong>
            <small>{knowledgeBases.length}</small>
          </div>

          <div className="knowledge-base-list">
            {knowledgeBases.map((knowledgeBase) => (
              <button
                className={`knowledge-base-option ${
                  knowledgeBase.id === activeId ? "active" : ""
                }`}
                aria-pressed={knowledgeBase.id === activeId}
                disabled={isSaving}
                key={knowledgeBase.id}
                onClick={() => {
                  setActiveId(knowledgeBase.id);
                  setIsDeleteConfirming(false);
                }}
              >
                <Library size={15} />
                <span>{knowledgeBase.name}</span>
                <small>{knowledgeBase.fileCount}</small>
              </button>
            ))}
            {!isLoadingBases && knowledgeBases.length === 0 && (
              <p className="knowledge-sidebar-empty">No knowledge bases yet.</p>
            )}
          </div>

          <form className="knowledge-create-form" onSubmit={handleCreate}>
            <input
              aria-label="New knowledge base name"
              maxLength={100}
              onChange={(event) => setNewName(event.target.value)}
              placeholder="Name a knowledge base"
              value={newName}
            />
            <button
              className="icon-button"
              disabled={!newName.trim() || isSaving}
              title="Create knowledge base"
              type="submit"
            >
              <Plus size={17} />
            </button>
          </form>
        </aside>

        <div className="knowledge-detail">
          {activeKnowledgeBase ? (
            <>
              <div className="knowledge-detail-heading">
                <div>
                  <h2>{activeKnowledgeBase.name}</h2>
                  <p>
                    {activeKnowledgeBase.fileCount} source
                    {activeKnowledgeBase.fileCount === 1 ? "" : "s"}
                  </p>
                </div>
                <div className="knowledge-actions">
                  <button
                    className="primary-button"
                    disabled={isAddingSources || isSaving || indexedFiles.length === 0}
                    onClick={() => setIsAddingSources(true)}
                  >
                    <Plus size={15} />
                    Add sources
                  </button>
                  <button
                    className="icon-button knowledge-delete"
                    disabled={isSaving}
                    onClick={() => setIsDeleteConfirming(true)}
                    title="Delete knowledge base"
                    aria-label="Delete knowledge base"
                  >
                    <Trash2 size={16} />
                  </button>
                </div>
              </div>

              {isDeleteConfirming && (
                <div
                  className="knowledge-delete-confirm"
                  role="group"
                  aria-labelledby="knowledge-delete-prompt"
                >
                  <p id="knowledge-delete-prompt">
                    Delete “{activeKnowledgeBase.name}” and its source list?
                    Your original files will not be deleted.
                  </p>
                  <div>
                    <button
                      className="secondary-button"
                      disabled={isSaving}
                      onClick={() => setIsDeleteConfirming(false)}
                    >
                      Cancel
                    </button>
                    <button
                      className="danger-button"
                      disabled={isSaving}
                      onClick={() => void handleDelete()}
                    >
                      Delete knowledge base
                    </button>
                  </div>
                </div>
              )}

              {isAddingSources && (
                <div className="knowledge-source-picker">
                  <div className="knowledge-picker-heading">
                    <strong>Add indexed files</strong>
                    <button
                      className="icon-button"
                      onClick={() => setIsAddingSources(false)}
                      title="Close source picker"
                    >
                      <X size={15} />
                    </button>
                  </div>
                  <input
                    aria-label="Filter indexed files"
                    onChange={(event) => setSourceQuery(event.target.value)}
                    placeholder="Filter by file name or path..."
                    value={sourceQuery}
                  />
                  <div className="knowledge-candidates">
                    {visibleFiles.map((file) => (
                      <label className="knowledge-candidate" key={file.path}>
                        <input
                          checked={selectedPaths.has(file.path)}
                          onChange={() => toggleSource(file.path)}
                          type="checkbox"
                        />
                        <FileText size={15} />
                        <span>
                          <strong>{file.name}</strong>
                          <small>{file.path}</small>
                        </span>
                      </label>
                    ))}
                    {matchingFiles.length === 0 && (
                      <p className="index-empty">
                        No indexed files available to add.
                      </p>
                    )}
                    {matchingFiles.length > SOURCE_LIST_LIMIT && (
                      <p className="index-empty">
                        Showing {SOURCE_LIST_LIMIT} of {matchingFiles.length}.
                        Filter to narrow the list.
                      </p>
                    )}
                  </div>
                  <div className="knowledge-picker-footer">
                    <span>{selectedPaths.size} selected</span>
                    <button
                      className="primary-button"
                      disabled={selectedPaths.size === 0 || isSaving}
                      onClick={() => void handleAddSources()}
                    >
                      Add selected
                    </button>
                  </div>
                </div>
              )}

              <div className="knowledge-sources">
                {isLoadingSources ? (
                  <p className="index-empty">Loading sources...</p>
                ) : sourceFiles.length > 0 ? (
                  sourceFiles.map((file) => (
                    <div className="knowledge-source" key={file.path}>
                      <FileText size={17} />
                      <span>
                        <strong>{file.name}</strong>
                        <small>{file.path}</small>
                      </span>
                      <small className="knowledge-source-size">
                        {formatFileSize(file.size)}
                      </small>
                      <button
                        className="icon-button"
                        disabled={isSaving}
                        onClick={() => void handleRemoveSource(file)}
                        title={`Remove ${file.name}`}
                        aria-label={`Remove ${file.name}`}
                      >
                        <X size={15} />
                      </button>
                    </div>
                  ))
                ) : (
                  <div className="knowledge-empty">
                    <Library size={25} />
                    <strong>This knowledge base has no sources yet</strong>
                    <p>
                      {indexedFiles.length === 0
                        ? "Index a folder from File Search before adding sources."
                        : "Add indexed files to build a focused collection."}
                    </p>
                  </div>
                )}
              </div>

              {sourceFiles.length > 0 && (
                <section className="knowledge-graph-section">
                  <div className="knowledge-graph-header">
                    <div>
                      <h3>
                        <Share2 size={14} />
                        Visual Knowledge Graph
                      </h3>
                      <p>
                        {isLoadingGraph
                          ? "Building node connections..."
                          : kbGraph
                          ? `${kbGraph.fileCount} files · ${kbGraph.conceptCount} concepts · ${kbGraph.edges.length} connections`
                          : "Interactive concept map for this collection"}
                      </p>
                    </div>
                    <button
                      type="button"
                      className="secondary-button"
                      onClick={() => onOpenFullGraph(activeKnowledgeBase.id)}
                    >
                      <Maximize2 size={13} />
                      Full explorer
                    </button>
                  </div>

                  {kbGraph && kbGraph.nodes.length > 0 ? (
                    <div className="knowledge-graph-canvas-wrap">
                      <GraphCanvas
                        active={true}
                        nodes={kbGraph.nodes}
                        edges={kbGraph.edges}
                        selectedNodeKey={selectedGraphNodeKey}
                        initialScale={0.78}
                        onSelectNode={setSelectedGraphNodeKey}
                      />
                    </div>
                  ) : !isLoadingGraph ? (
                    <p className="index-empty">
                      Add files with readable text to visualize graph nodes.
                    </p>
                  ) : null}

                  {selectedGraphNode && (
                    <div className="knowledge-graph-selection">
                      <div>
                        <span
                          className={`legend-dot ${
                            selectedGraphNode.aiEnriched
                              ? "ai"
                              : selectedGraphNode.kind === "file"
                              ? "file"
                              : "concept"
                          }`}
                        />
                        <strong>{selectedGraphNode.label}</strong>
                        <small>
                          {selectedGraphNode.kind} · {selectedGraphNode.degree}{" "}
                          connection
                          {selectedGraphNode.degree === 1 ? "" : "s"}
                        </small>
                      </div>
                      <button
                        type="button"
                        className="primary-button"
                        onClick={() =>
                          onAskAboutNode(
                            activeKnowledgeBase.id,
                            selectedGraphNode.kind === "file"
                              ? `Summarize key insights and connections from ${selectedGraphNode.label}`
                              : `Explain ${selectedGraphNode.label} and how it connects across these sources`
                          )
                        }
                      >
                        <MessageSquare size={13} />
                        Ask AI
                      </button>
                    </div>
                  )}
                </section>
              )}
            </>
          ) : (
            <div className="knowledge-empty">
              <Library size={28} />
              <strong>
                {isLoadingBases
                  ? "Loading knowledge bases..."
                  : "Create a knowledge base to get started"}
              </strong>
              <p>
                Group useful files together without moving or copying them.
              </p>
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
