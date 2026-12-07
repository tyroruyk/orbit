import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ExternalLink,
  FileText,
  MessageSquare,
  RefreshCw,
  Search,
  Share2,
  Sparkles,
  Tag,
  X,
} from "lucide-react";
import GraphCanvas, {
  type GraphCanvasHandle,
  type GraphData,
  type GraphEdge,
  type GraphNode,
} from "./components/GraphCanvas";
import { getKnowledgeBases, type KnowledgeBase } from "./lib/database";

type GraphPageProps = {
  active: boolean;
  requestedScope?: { scopeId: string; nonce: number } | null;
  onAskAboutNode: (knowledgeBaseId: string, prompt: string) => void;
};

type GraphNeighbor = {
  nodeKey: string;
  kind: string;
  label: string;
  relation: string;
  weight: number;
  aiGenerated: boolean;
};

type GraphEvidence = {
  fileName: string;
  filePath: string;
  heading: string;
  excerpt: string;
};

type GraphNodeDetails = {
  node: GraphNode;
  neighbors: GraphNeighbor[];
  evidence: GraphEvidence[];
};

type GraphEnrichResult = {
  addedTriples: number;
  graph: GraphData;
};

type OllamaWorkspaceInfo = {
  chatModels: string[];
  allModels: string[];
  embeddingModel: string | null;
};

function getErrorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export default function GraphPage({
  active,
  requestedScope,
  onAskAboutNode,
}: GraphPageProps) {
  const [knowledgeBases, setKnowledgeBases] = useState<KnowledgeBase[]>([]);
  const [selectedScopeId, setSelectedScopeId] = useState<string>("__all__");
  const [graph, setGraph] = useState<GraphData | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [isEnriching, setIsEnriching] = useState(false);
  const [models, setModels] = useState<string[]>([]);
  const [selectedModel, setSelectedModel] = useState("");
  const [searchQuery, setSearchQuery] = useState("");
  const [showFiles, setShowFiles] = useState(true);
  const [showConcepts, setShowConcepts] = useState(true);
  const [selectedNodeKey, setSelectedNodeKey] = useState<string | null>(null);
  const [nodeDetails, setNodeDetails] = useState<GraphNodeDetails | null>(null);
  const [isLoadingDetails, setIsLoadingDetails] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const graphCanvasRef = useRef<GraphCanvasHandle>(null);

  useEffect(() => {
    if (!requestedScope) return;
    setSelectedNodeKey(null);
    setSelectedScopeId(requestedScope.scopeId || "__all__");
  }, [requestedScope]);

  const loadGraph = useCallback(async (scopeId: string) => {
    setIsLoading(true);
    setError(null);
    setNotice(null);
    try {
      const data = await invoke<GraphData>("get_knowledge_graph", {
        scopeId,
      });
      setGraph(data);
      setSelectedNodeKey((current) =>
        current && data.nodes.some((n) => n.nodeKey === current) ? current : null
      );
    } catch (loadError) {
      setError(`Could not load knowledge graph: ${getErrorMessage(loadError)}`);
    } finally {
      setIsLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!active) return;
    let cancelled = false;

    getKnowledgeBases()
      .then((bases) => {
        if (cancelled) return;
        setKnowledgeBases(bases);
        setSelectedScopeId((current) => {
          if (current === "__all__") {
            return bases[0]?.id ?? "__all__";
          }
          return bases.some((b) => b.id === current)
            ? current
            : bases[0]?.id ?? "__all__";
        });
      })
      .catch(() => undefined);

    invoke<OllamaWorkspaceInfo>("get_ollama_workspace_info")
      .then((info) => {
        if (cancelled) return;
        setModels(info.chatModels);
        setSelectedModel((current) =>
          info.chatModels.includes(current)
            ? current
            : info.chatModels[0] ?? ""
        );
      })
      .catch(() => undefined);

    return () => {
      cancelled = true;
    };
  }, [active]);

  useEffect(() => {
    if (!active) return;
    void loadGraph(selectedScopeId);
  }, [active, selectedScopeId, loadGraph]);

  useEffect(() => {
    if (!selectedNodeKey || !active) {
      setNodeDetails(null);
      return;
    }
    let cancelled = false;
    setIsLoadingDetails(true);
    invoke<GraphNodeDetails>("get_graph_node_details", {
      scopeId: selectedScopeId,
      nodeKey: selectedNodeKey,
    })
      .then((details) => {
        if (!cancelled) setNodeDetails(details);
      })
      .catch((detailsError) => {
        if (!cancelled) {
          setError(`Could not inspect node: ${getErrorMessage(detailsError)}`);
        }
      })
      .finally(() => {
        if (!cancelled) setIsLoadingDetails(false);
      });

    return () => {
      cancelled = true;
    };
  }, [selectedNodeKey, selectedScopeId, active]);

  const visibleGraph = useMemo(() => {
    if (!graph) return { nodes: [] as GraphNode[], edges: [] as GraphEdge[] };
    const nodes = graph.nodes.filter(
      (n) =>
        (n.kind === "file" && showFiles) ||
        (n.kind !== "file" && showConcepts)
    );
    const visibleSet = new Set(nodes.map((n) => n.nodeKey));
    const edges = graph.edges.filter(
      (e) => visibleSet.has(e.sourceKey) && visibleSet.has(e.targetKey)
    );
    return { nodes, edges };
  }, [graph, showFiles, showConcepts]);

  function focusNode(nodeKey: string) {
    setSelectedNodeKey(nodeKey);
    graphCanvasRef.current?.focusNode(nodeKey);
  }

  async function handleEnrichWithAi() {
    if (!selectedModel || isEnriching || isLoading) return;
    setIsEnriching(true);
    setError(null);
    setNotice(null);
    try {
      const result = await invoke<GraphEnrichResult>("enrich_knowledge_graph", {
        scopeId: selectedScopeId,
        model: selectedModel,
      });
      setGraph(result.graph);
      setNotice(
        result.addedTriples > 0
          ? `Extracted ${result.addedTriples} semantic relationship${
              result.addedTriples === 1 ? "" : "s"
            } using ${selectedModel}.`
          : `Analyzed sources with ${selectedModel}; graph is up to date.`
      );
    } catch (enrichError) {
      setError(`AI enrichment failed: ${getErrorMessage(enrichError)}`);
    } finally {
      setIsEnriching(false);
    }
  }

  async function handleOpenFile(path: string) {
    try {
      await invoke("open_indexed_file", { path });
    } catch (openError) {
      setError(`Could not open file: ${getErrorMessage(openError)}`);
    }
  }

  const activeKbId = selectedScopeId === "__all__" ? "" : selectedScopeId;

  return (
    <section className="graph-workspace" hidden={!active}>
      <header className="graph-toolbar">
        <div className="graph-toolbar-row">
          <label className="chat-select graph-scope-select">
            <span className="sr-only">Graph scope</span>
            <select
              aria-label="Graph scope"
              value={selectedScopeId}
              onChange={(event) => {
                setSelectedNodeKey(null);
                setSelectedScopeId(event.target.value);
              }}
            >
              {knowledgeBases.map((base) => (
                <option key={base.id} value={base.id}>
                  {base.name} · {base.fileCount} source
                  {base.fileCount === 1 ? "" : "s"}
                </option>
              ))}
              <option value="__all__">All indexed files</option>
            </select>
          </label>

          <div className="graph-search-input">
            <Search size={13} />
            <input
              aria-label="Filter graph nodes"
              placeholder="Find node or concept..."
              value={searchQuery}
              onChange={(event) => setSearchQuery(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && searchQuery.trim()) {
                  const q = searchQuery.trim().toLowerCase();
                  const hit = visibleGraph.nodes.find((n) =>
                    n.label.toLowerCase().includes(q)
                  );
                  if (hit) focusNode(hit.nodeKey);
                }
              }}
            />
          </div>

          <button
            type="button"
            className={`chat-pill-toggle ${showFiles ? "active" : ""}`}
            onClick={() => setShowFiles((v) => !v)}
          >
            <FileText size={13} />
            <span>Files</span>
          </button>

          <button
            type="button"
            className={`chat-pill-toggle ${showConcepts ? "active" : ""}`}
            onClick={() => setShowConcepts((v) => !v)}
          >
            <Tag size={13} />
            <span>Concepts</span>
          </button>

          <button
            type="button"
            className="graph-enrich-button"
            disabled={
              !selectedModel ||
              isEnriching ||
              isLoading ||
              (graph?.nodes.length ?? 0) === 0
            }
            onClick={() => void handleEnrichWithAi()}
            title={
              selectedModel
                ? `Extract deep semantic relations using ${selectedModel}`
                : "Start Ollama and pull a chat model to extract AI relations"
            }
          >
            <Sparkles size={13} className={isEnriching ? "is-spinning" : ""} />
            <span>{isEnriching ? "Extracting..." : "Enrich with AI"}</span>
          </button>

          {models.length > 0 && (
            <label
              className="chat-mode-select"
              title="Model for AI graph enrichment"
            >
              <span className="sr-only">Enrichment model</span>
              <select
                aria-label="Enrichment model"
                value={selectedModel}
                onChange={(event) => setSelectedModel(event.target.value)}
              >
                {models.map((m) => (
                  <option key={m} value={m}>
                    {m}
                  </option>
                ))}
              </select>
            </label>
          )}

          <button
            className="icon-button chat-refresh"
            disabled={isLoading}
            onClick={() => void loadGraph(selectedScopeId)}
            title="Rebuild graph"
            aria-label="Rebuild graph"
          >
            <RefreshCw size={14} className={isLoading ? "is-spinning" : ""} />
          </button>
        </div>

        <div className="graph-stats-bar">
          <span>
            {graph
              ? `${graph.fileCount} files · ${graph.conceptCount} concepts · ${graph.edges.length} connections${
                  graph.aiEdgeCount > 0
                    ? ` (${graph.aiEdgeCount} AI-extracted)`
                    : ""
                }`
              : "Loading graph..."}
          </span>
          <div className="graph-legend">
            <span>
              <i className="legend-dot file" /> File
            </span>
            <span>
              <i className="legend-dot concept" /> Concept
            </span>
            <span>
              <i className="legend-dot ai" /> AI Relation
            </span>
          </div>
        </div>
      </header>

      {error && (
        <p className="chat-notice chat-error" role="alert">
          {error}
        </p>
      )}
      {notice && (
        <p className="storage-notice graph-notice" role="status">
          {notice}
        </p>
      )}

      <div className="graph-body">
        {visibleGraph.nodes.length === 0 && !isLoading ? (
          <div className="graph-stage">
            <div className="graph-empty">
              <Share2 size={28} />
              <strong>No graph nodes in this scope yet</strong>
              <p>
                Index a folder or add files with readable text to a Knowledge
                Base to generate an interactive node graph.
              </p>
            </div>
          </div>
        ) : (
          <GraphCanvas
            ref={graphCanvasRef}
            active={active}
            nodes={visibleGraph.nodes}
            edges={visibleGraph.edges}
            selectedNodeKey={selectedNodeKey}
            searchQuery={searchQuery}
            onSelectNode={setSelectedNodeKey}
          />
        )}

        {selectedNodeKey && (
          <aside className="graph-inspector">
            <div className="graph-inspector-header">
              <div>
                <span className="graph-node-kind">
                  {nodeDetails?.node.kind === "file"
                    ? "File node"
                    : "Concept node"}
                  {nodeDetails?.node.aiEnriched ? " · AI enriched" : ""}
                </span>
                <h3>{nodeDetails?.node.label ?? "Loading..."}</h3>
              </div>
              <button
                type="button"
                className="icon-button"
                onClick={() => setSelectedNodeKey(null)}
                aria-label="Close inspector"
              >
                <X size={15} />
              </button>
            </div>

            {isLoadingDetails || !nodeDetails ? (
              <p className="index-empty">Loading connections...</p>
            ) : (
              <div className="graph-inspector-content">
                <div className="graph-inspector-actions">
                  <button
                    type="button"
                    className="primary-button"
                    onClick={() =>
                      onAskAboutNode(
                        activeKbId,
                        nodeDetails.node.kind === "file"
                          ? `Summarize key insights and connections from ${nodeDetails.node.label}`
                          : `Explain ${nodeDetails.node.label} and how it connects across these sources`
                      )
                    }
                  >
                    <MessageSquare size={14} />
                    Ask AI about this
                  </button>

                  {nodeDetails.node.filePath && (
                    <button
                      type="button"
                      className="secondary-button"
                      onClick={() =>
                        void handleOpenFile(nodeDetails.node.filePath!)
                      }
                    >
                      <ExternalLink size={14} />
                      Open file
                    </button>
                  )}
                </div>

                <div className="graph-inspector-section">
                  <h4>Connected nodes ({nodeDetails.neighbors.length})</h4>
                  <div className="graph-neighbor-list">
                    {nodeDetails.neighbors.map((neighbor) => (
                      <button
                        type="button"
                        key={`${neighbor.nodeKey}-${neighbor.relation}`}
                        className="graph-neighbor-item"
                        onClick={() => focusNode(neighbor.nodeKey)}
                      >
                        <span
                          className={`legend-dot ${
                            neighbor.aiGenerated
                              ? "ai"
                              : neighbor.kind === "file"
                              ? "file"
                              : "concept"
                          }`}
                        />
                        <strong>{neighbor.label}</strong>
                        <small>{neighbor.relation}</small>
                      </button>
                    ))}
                    {nodeDetails.neighbors.length === 0 && (
                      <p className="index-empty">No connected nodes.</p>
                    )}
                  </div>
                </div>

                <div className="graph-inspector-section">
                  <h4>Supporting passages</h4>
                  <div className="graph-evidence-list">
                    {nodeDetails.evidence.map((item, index) => (
                      <div
                        className="graph-evidence-card"
                        key={`${item.filePath}-${index}`}
                      >
                        <button
                          type="button"
                          onClick={() => void handleOpenFile(item.filePath)}
                        >
                          {item.fileName}
                        </button>
                        {item.heading && (
                          <small className="chat-source-section">
                            Section: {item.heading}
                          </small>
                        )}
                        <p>
                          {item.excerpt.length > 320
                            ? `${item.excerpt.slice(0, 320).trimEnd()}…`
                            : item.excerpt}
                        </p>
                      </div>
                    ))}
                    {nodeDetails.evidence.length === 0 && (
                      <p className="index-empty">
                        No indexed excerpts available.
                      </p>
                    )}
                  </div>
                </div>
              </div>
            )}
          </aside>
        )}
      </div>
    </section>
  );
}
