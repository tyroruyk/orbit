import {
  useEffect,
  useMemo,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ChevronRight,
  FileText,
  Folder,
  FolderOpen,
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
  type IndexedFolder,
  type KnowledgeBase,
} from "./lib/database";
import { buildFolderTree, type FolderTreeNode } from "./lib/fileTree";
import { scanAndPersistSelectedFiles } from "./lib/folderScan";

type KnowledgeBasePageProps = {
  indexedFiles: IndexedFile[];
  indexedFolders: IndexedFolder[];
  onFoldersProcessed: (folders: string[]) => Promise<void>;
  onOpenFullGraph: (knowledgeBaseId: string) => void;
  onAskAboutNode: (knowledgeBaseId: string, prompt: string) => void;
};

const SOURCE_FILE_LIMIT = 300;
const SOURCE_FOLDER_LIMIT = 300;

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
  indexedFolders,
  onFoldersProcessed,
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
  const [isProcessingSources, setIsProcessingSources] = useState(false);
  const [processedFileCount, setProcessedFileCount] = useState(0);
  const [processingTotal, setProcessingTotal] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [sourceNotice, setSourceNotice] = useState<string | null>(null);
  const [kbGraph, setKbGraph] = useState<GraphData | null>(null);
  const [isLoadingGraph, setIsLoadingGraph] = useState(false);
  const [expandedSourceFolders, setExpandedSourceFolders] = useState<Set<string>>(
    () => new Set()
  );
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
    setSourceNotice(null);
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
  const sourceFolderTree = useMemo(() => {
    const query = sourceQuery.trim().toLocaleLowerCase();
    function filterNode(node: FolderTreeNode): FolderTreeNode {
      const files = node.files.filter(
        (file) =>
          !sourcePaths.has(file.path) &&
          (!query ||
            file.name.toLocaleLowerCase().includes(query) ||
            file.path.toLocaleLowerCase().includes(query))
      );
      const directories = node.directories
        .map(filterNode)
        .filter((directory) => directory.fileCount > 0);
      return {
        ...node,
        files,
        directories,
        fileCount:
          files.length +
          directories.reduce((count, directory) => count + directory.fileCount, 0),
      };
    }

    return buildFolderTree(indexedFolders, indexedFiles)
      .map(filterNode)
      .filter((folder) => !query || folder.fileCount > 0);
  }, [indexedFiles, indexedFolders, sourcePaths, sourceQuery]);
  const candidateFileCount = sourceFolderTree.reduce(
    (count, folder) => count + folder.fileCount,
    0
  );

  function getFolderFiles(node: FolderTreeNode): IndexedFile[] {
    return [
      ...node.files,
      ...node.directories.flatMap(getFolderFiles),
    ];
  }

  function toggleFolderSelection(node: FolderTreeNode) {
    const paths = getFolderFiles(node).map((file) => file.path);
    if (paths.length === 0) return;

    setSelectedPaths((current) => {
      const next = new Set(current);
      const allSelected = paths.every((path) => current.has(path));
      for (const path of paths) {
        if (allSelected) next.delete(path);
        else next.add(path);
      }
      return next;
    });
  }

  function areFolderFilesSelected(node: FolderTreeNode): boolean {
    return (
      node.fileCount > 0 &&
      node.files.every((file) => selectedPaths.has(file.path)) &&
      node.directories.every(areFolderFilesSelected)
    );
  }

  function toggleSourceFolder(path: string) {
    setExpandedSourceFolders((current) => {
      const next = new Set(current);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  }

  function renderSourceFolder(node: FolderTreeNode, depth = 0) {
    if (renderedSourceFolderCount >= SOURCE_FOLDER_LIMIT) return null;
    renderedSourceFolderCount += 1;
    const isExpanded = expandedSourceFolders.has(node.path);
    const allSelected = areFolderFilesSelected(node);
    const visibleFiles = node.files.slice(
      0,
      Math.max(0, SOURCE_FILE_LIMIT - renderedSourceFileCount)
    );
    renderedSourceFileCount += visibleFiles.length;
    const visibleDirectories: ReactNode[] = [];
    if (isExpanded) {
      for (const directory of node.directories) {
        if (renderedSourceFolderCount >= SOURCE_FOLDER_LIMIT) break;
        visibleDirectories.push(renderSourceFolder(directory, depth + 1));
      }
    }

    return (
      <div className="tree-folder" key={node.path}>
        <div
          className="tree-folder-row knowledge-source-folder-row"
          style={{ paddingLeft: `${depth * 18}px` }}
        >
          <button
            className="tree-folder-toggle"
            aria-expanded={isExpanded}
            onClick={() => toggleSourceFolder(node.path)}
            title={depth === 0 ? node.path : node.name}
          >
            <ChevronRight
              className={`tree-chevron ${isExpanded ? "expanded" : ""}`}
              size={15}
            />
            {isExpanded ? <FolderOpen size={17} /> : <Folder size={17} />}
            <span>{depth === 0 ? node.path : node.name}</span>
            <small>
              {node.fileCount} file{node.fileCount === 1 ? "" : "s"}
            </small>
          </button>
          <button
            className="secondary-button knowledge-folder-select"
            disabled={isSaving || node.fileCount === 0}
            onClick={() => toggleFolderSelection(node)}
          >
            {allSelected ? "Deselect all" : "Select all"}
          </button>
        </div>

        {isExpanded && (
          <div className="tree-children">
            {visibleDirectories}
            {visibleFiles.map((file) => (
              <label
                className="knowledge-candidate"
                key={file.path}
                style={{ paddingLeft: `${(depth + 1) * 18 + 15}px` }}
              >
                <input
                  checked={selectedPaths.has(file.path)}
                  disabled={isSaving}
                  onChange={() => toggleSource(file.path)}
                  type="checkbox"
                />
                <FileText size={15} />
                <span>
                  <strong>{file.name}</strong>
                  <small>{formatFileSize(file.size)}</small>
                </span>
              </label>
            ))}
            {node.fileCount === 0 && (
              <p className="index-empty">No indexed files in this folder yet.</p>
            )}
          </div>
        )}
      </div>
    );
  }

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
    const filePaths = [...selectedPaths];
    setError(null);
    setSourceNotice(null);
    setIsSaving(true);
    setIsProcessingSources(true);
    setProcessedFileCount(0);
    setProcessingTotal(filePaths.length);
    try {
      const summary = await scanAndPersistSelectedFiles(
        filePaths,
        setProcessedFileCount
      );
      await addKnowledgeBaseFiles(activeId, filePaths);
      const nextSourceFiles = await getKnowledgeBaseFiles(activeId);
      const sourceFilePaths = new Set(nextSourceFiles.map((file) => file.path));
      const processedFolders = buildFolderTree(indexedFolders, indexedFiles)
        .filter((folder) => {
          const paths = getFolderFiles(folder).map((file) => file.path);
          return paths.length > 0 && paths.every((path) => sourceFilePaths.has(path));
        })
        .map((folder) => folder.path);
      await onFoldersProcessed(processedFolders);
      setSourceFiles(nextSourceFiles);
      setKnowledgeBases(await getKnowledgeBases());
      setSelectedPaths(new Set());
      setIsAddingSources(false);
      const notices = [
        `Indexed and added ${summary.file_count} file${
          summary.file_count === 1 ? "" : "s"
        } to this knowledge base.`,
      ];
      if (summary.extraction_failures > 0) {
        notices.push(
          `Text extraction failed for ${summary.extraction_failures} file${
            summary.extraction_failures === 1 ? "" : "s"
          }; filenames were still added.`
        );
      }
      if (summary.extraction_warnings > 0) {
        notices.push(
          `Text extraction was incomplete for ${summary.extraction_warnings} file${
            summary.extraction_warnings === 1 ? "" : "s"
          }.`
        );
      }
      if (summary.content_truncated > 0) {
        notices.push(
          `Extracted text was capped for ${summary.content_truncated} file${
            summary.content_truncated === 1 ? "" : "s"
          }.`
        );
      }
      if (summary.content_limit_reached) {
        notices.push(
          "The per-scan text limit was reached; some selected file contents were not indexed."
        );
      }
      setSourceNotice(notices.join(" "));
    } catch (addError) {
      setError(`Could not index and add sources: ${getErrorMessage(addError)}`);
    } finally {
      setIsProcessingSources(false);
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

  let renderedSourceFileCount = 0;
  let renderedSourceFolderCount = 0;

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
      {sourceNotice && (
        <p className="index-notice" role="status">
          {sourceNotice}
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
                    disabled={isAddingSources || isSaving || isLoadingSources}
                    onClick={() => {
                      setExpandedSourceFolders(new Set());
                      setIsAddingSources(true);
                    }}
                  >
                    <Plus size={15} />
                    Add files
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
                    <strong>Add files</strong>
                    <button
                      className="icon-button"
                      disabled={isSaving}
                      onClick={() => setIsAddingSources(false)}
                      title="Close source picker"
                    >
                      <X size={15} />
                    </button>
                  </div>
                  <input
                    aria-label="Filter indexed files"
                    disabled={isSaving}
                    onChange={(event) => setSourceQuery(event.target.value)}
                    placeholder="Filter by file name or path..."
                    value={sourceQuery}
                  />
                  {isProcessingSources && (
                    <div
                      className="index-scan-progress"
                      role="progressbar"
                      aria-label="Indexing selected files"
                      aria-valuetext={`Indexed ${processedFileCount} of ${processingTotal} files`}
                    >
                      <span />
                    </div>
                  )}
                  {isProcessingSources && (
                    <p className="index-empty" role="status">
                      Extracting and indexing {processedFileCount} of{" "}
                      {processingTotal} selected file
                      {processingTotal === 1 ? "" : "s"}…
                    </p>
                  )}
                  <div className="knowledge-candidates">
                    {sourceFolderTree.map((folder) =>
                      renderSourceFolder(folder)
                    )}
                    {candidateFileCount === 0 && (
                      <p className="index-empty">
                        {indexedFolders.length === 0
                          ? "Add a folder in File Search to browse files here."
                          : sourceQuery
                          ? "No files match this filter."
                          : "No unassigned indexed files are available to add."}
                      </p>
                    )}
                    {candidateFileCount > SOURCE_FILE_LIMIT && (
                      <p className="index-empty">
                        Showing up to {SOURCE_FILE_LIMIT} files at a time. Filter
                        to find other files.
                      </p>
                    )}
                  </div>
                  <div className="knowledge-picker-footer">
                    <span>{selectedPaths.size} selected</span>
                    <button
                      className="primary-button"
                      disabled={
                        selectedPaths.size === 0 ||
                        isSaving
                      }
                      onClick={() => void handleAddSources()}
                    >
                      Add selected files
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
                        ? "Add a folder in File Search to index metadata, then select files here to extract and add them."
                        : "Select indexed files here to extract their text and add them to this collection."}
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
