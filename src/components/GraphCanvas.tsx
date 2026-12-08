import {
  useEffect,
  useImperativeHandle,
  useRef,
  useState,
  forwardRef,
} from "react";
import { Maximize2, ZoomIn, ZoomOut } from "lucide-react";

export type GraphNode = {
  nodeKey: string;
  kind: "file" | "concept" | string;
  label: string;
  filePath: string | null;
  weight: number;
  degree: number;
  aiEnriched: boolean;
};

export type GraphEdge = {
  sourceKey: string;
  targetKey: string;
  relation: string;
  weight: number;
  evidencePath: string | null;
  aiGenerated: boolean;
};

export type GraphData = {
  scopeId: string;
  nodes: GraphNode[];
  edges: GraphEdge[];
  fileCount: number;
  conceptCount: number;
  aiEdgeCount: number;
};

type SimNode = GraphNode & {
  x: number;
  y: number;
  vx: number;
  vy: number;
  radius: number;
};

type Camera = {
  x: number;
  y: number;
  scale: number;
};

export type GraphCanvasHandle = {
  focusNode: (nodeKey: string) => void;
  fitView: () => void;
};

type GraphCanvasProps = {
  active: boolean;
  nodes: GraphNode[];
  edges: GraphEdge[];
  selectedNodeKey: string | null;
  searchQuery?: string;
  initialScale?: number;
  onSelectNode: (nodeKey: string | null) => void;
};

function getRenderRadius(baseRadius: number, scale: number): number {
  return scale > 1 ? baseRadius / Math.sqrt(scale) : baseRadius;
}

const GraphCanvas = forwardRef<GraphCanvasHandle, GraphCanvasProps>(
  function GraphCanvas(
    {
      active,
      nodes,
      edges,
      selectedNodeKey,
      searchQuery = "",
      initialScale = 1.2,
      onSelectNode,
    },
    ref
  ) {
    const [hoveredNodeKey, setHoveredNodeKey] = useState<string | null>(null);
    const canvasRef = useRef<HTMLCanvasElement>(null);
    const stageRef = useRef<HTMLDivElement>(null);
    const simNodesRef = useRef<SimNode[]>([]);
    const simNodeMapRef = useRef<Map<string, SimNode>>(new Map());
    const cameraRef = useRef<Camera>({ x: 0, y: 0, scale: initialScale });
    const alphaRef = useRef(1);
    const draggingNodeRef = useRef<SimNode | null>(null);
    const isPanningRef = useRef(false);
    const dragMovedRef = useRef(false);
    const lastPointerRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
    const selectedKeyRef = useRef<string | null>(null);
    const hoveredKeyRef = useRef<string | null>(null);
    const searchLowerRef = useRef("");

    selectedKeyRef.current = selectedNodeKey;
    hoveredKeyRef.current = hoveredNodeKey;
    searchLowerRef.current = searchQuery.trim().toLowerCase();

    useImperativeHandle(
      ref,
      () => ({
        focusNode(nodeKey: string) {
          const simNode = simNodeMapRef.current.get(nodeKey);
          if (simNode) {
            cameraRef.current.x = -simNode.x * cameraRef.current.scale;
            cameraRef.current.y = -simNode.y * cameraRef.current.scale;
          }
        },
        fitView() {
          cameraRef.current = { x: 0, y: 0, scale: initialScale };
          alphaRef.current = Math.max(alphaRef.current, 0.4);
        },
      }),
      [initialScale]
    );

    useEffect(() => {
      const previousPositions = new Map(
        simNodesRef.current.map((n) => [n.nodeKey, { x: n.x, y: n.y }] as const)
      );
      const total = nodes.length;
      const files = nodes.filter((n) => n.kind === "file");
      const fileIndexMap = new Map(files.map((f, idx) => [f.nodeKey, idx]));

      const simNodes: SimNode[] = nodes.map((node, index) => {
        const prev = previousPositions.get(node.nodeKey);
        const radius =
          node.kind === "file"
            ? Math.min(14, 6 + Math.sqrt(node.degree + 1) * 1.5)
            : Math.min(11, 4 + Math.sqrt(node.degree + 1) * 1.3);

        if (prev) {
          return { ...node, x: prev.x, y: prev.y, vx: 0, vy: 0, radius };
        }

        if (node.kind === "file") {
          const idx = fileIndexMap.get(node.nodeKey) ?? index;
          const angle = (idx / Math.max(1, files.length)) * Math.PI * 2;
          const ring = 140 + Math.min(160, files.length * 10);
          return {
            ...node,
            x: Math.cos(angle) * ring,
            y: Math.sin(angle) * ring,
            vx: 0,
            vy: 0,
            radius,
          };
        }

        const angle = (index / Math.max(1, total)) * Math.PI * 2 * 2.4;
        const r = 60 + ((index * 37) % 240);
        return {
          ...node,
          x: Math.cos(angle) * r,
          y: Math.sin(angle) * r,
          vx: 0,
          vy: 0,
          radius,
        };
      });

      const map = new Map<string, SimNode>();
      for (const node of simNodes) map.set(node.nodeKey, node);

      simNodesRef.current = simNodes;
      simNodeMapRef.current = map;
      alphaRef.current = 1;
      cameraRef.current = { x: 0, y: 0, scale: initialScale };
    }, [nodes, edges, initialScale]);

    useEffect(() => {
      if (!active) return;
      const canvas = canvasRef.current;
      const stage = stageRef.current;
      if (!canvas || !stage) return;

      const ctx = canvas.getContext("2d");
      if (!ctx) return;

      let rafId = 0;

      const resizeCanvas = () => {
        const rect = stage.getBoundingClientRect();
        const dpr = window.devicePixelRatio || 1;
        const targetW = Math.max(1, Math.floor(rect.width * dpr));
        const targetH = Math.max(1, Math.floor(rect.height * dpr));
        if (canvas.width !== targetW || canvas.height !== targetH) {
          canvas.width = targetW;
          canvas.height = targetH;
        }
      };

      const stepPhysics = () => {
        const simNodes = simNodesRef.current;
        const nodeMap = simNodeMapRef.current;
        const alpha = alphaRef.current;
        if (simNodes.length === 0 || alpha < 0.002) return;

        const repulsion = 2600;
        for (let i = 0; i < simNodes.length; i++) {
          const a = simNodes[i];
          a.vx -= a.x * 0.0025 * alpha;
          a.vy -= a.y * 0.0025 * alpha;

          for (let j = i + 1; j < simNodes.length; j++) {
            const b = simNodes[j];
            const dx = b.x - a.x;
            const dy = b.y - a.y;
            const distSq = dx * dx + dy * dy + 25;
            if (distSq > 90000) continue;
            const dist = Math.sqrt(distSq);
            const force = (repulsion * alpha) / distSq;
            const fx = (dx / dist) * force;
            const fy = (dy / dist) * force;
            a.vx -= fx;
            a.vy -= fy;
            b.vx += fx;
            b.vy += fy;
          }
        }

        for (const edge of edges) {
          const source = nodeMap.get(edge.sourceKey);
          const target = nodeMap.get(edge.targetKey);
          if (!source || !target) continue;
          const dx = target.x - source.x;
          const dy = target.y - source.y;
          const dist = Math.sqrt(dx * dx + dy * dy) || 1;
          const desired = edge.relation === "shared_topic" ? 170 : 105;
          const stiffness = edge.aiGenerated ? 0.045 : 0.03;
          const force = (dist - desired) * stiffness * alpha;
          const fx = (dx / dist) * force;
          const fy = (dy / dist) * force;
          source.vx += fx;
          source.vy += fy;
          target.vx -= fx;
          target.vy -= fy;
        }

        for (const node of simNodes) {
          if (draggingNodeRef.current === node) {
            node.vx = 0;
            node.vy = 0;
            continue;
          }
          node.vx *= 0.84;
          node.vy *= 0.84;
          node.x += Math.max(-18, Math.min(18, node.vx));
          node.y += Math.max(-18, Math.min(18, node.vy));
        }

        alphaRef.current *= 0.985;
      };

      const draw = () => {
        resizeCanvas();
        stepPhysics();

        const dpr = window.devicePixelRatio || 1;
        const width = canvas.width / dpr;
        const height = canvas.height / dpr;

        ctx.save();
        ctx.scale(dpr, dpr);
        ctx.clearRect(0, 0, width, height);

        const cam = cameraRef.current;
        const centerX = width / 2 + cam.x;
        const centerY = height / 2 + cam.y;

        const activeKey = hoveredKeyRef.current ?? selectedKeyRef.current;
        const searchLower = searchLowerRef.current;
        const nodeMap = simNodeMapRef.current;

        const connectedToActive = new Set<string>();
        if (activeKey) {
          connectedToActive.add(activeKey);
          for (const edge of edges) {
            if (edge.sourceKey === activeKey) connectedToActive.add(edge.targetKey);
            if (edge.targetKey === activeKey) connectedToActive.add(edge.sourceKey);
          }
        }

        const matchingSearch = new Set<string>();
        if (searchLower) {
          for (const n of simNodesRef.current) {
            if (n.label.toLowerCase().includes(searchLower)) {
              matchingSearch.add(n.nodeKey);
            }
          }
        }

        ctx.translate(centerX, centerY);
        ctx.scale(cam.scale, cam.scale);

        for (const edge of edges) {
          const s = nodeMap.get(edge.sourceKey);
          const t = nodeMap.get(edge.targetKey);
          if (!s || !t) continue;

          const touchesActive =
            activeKey &&
            (edge.sourceKey === activeKey || edge.targetKey === activeKey);
          const touchesSearch =
            searchLower &&
            (matchingSearch.has(edge.sourceKey) ||
              matchingSearch.has(edge.targetKey));

          let alpha = 0.24;
          if (activeKey) {
            alpha = touchesActive ? 0.9 : 0.06;
          } else if (searchLower) {
            alpha = touchesSearch ? 0.72 : 0.07;
          }

          ctx.save();
          ctx.beginPath();
          if (edge.relation === "shared_topic") {
            ctx.setLineDash([4, 4]);
          }
          ctx.moveTo(s.x, s.y);
          ctx.lineTo(t.x, t.y);

          if (edge.aiGenerated) {
            ctx.strokeStyle = `rgba(233, 184, 107, ${alpha})`;
            ctx.lineWidth = touchesActive ? 2.1 : 1.35;
          } else if (edge.relation === "shared_topic") {
            ctx.strokeStyle = `rgba(143, 126, 245, ${alpha})`;
            ctx.lineWidth = touchesActive ? 1.8 : 1.1;
          } else {
            ctx.strokeStyle = `rgba(130, 125, 155, ${alpha})`;
            ctx.lineWidth = touchesActive ? 1.6 : 0.9;
          }
          ctx.stroke();

          if (touchesActive && cam.scale > 0.5) {
            const mx = (s.x + t.x) / 2;
            const my = (s.y + t.y) / 2;
            ctx.setLineDash([]);
            ctx.font = "500 9px system-ui, -apple-system, sans-serif";
            ctx.textAlign = "center";
            ctx.textBaseline = "middle";
            const labelWidth = ctx.measureText(edge.relation).width + 8;
            ctx.fillStyle = "rgba(18, 17, 24, 0.88)";
            ctx.fillRect(mx - labelWidth / 2, my - 7, labelWidth, 14);
            ctx.fillStyle = edge.aiGenerated ? "#f4cc83" : "#bbb3df";
            ctx.fillText(edge.relation, mx, my);
          }
          ctx.restore();
        }

        for (const node of simNodesRef.current) {
          const isSelected = selectedKeyRef.current === node.nodeKey;
          const isHovered = hoveredKeyRef.current === node.nodeKey;
          const isSearchHit = matchingSearch.has(node.nodeKey);

          let dim = false;
          if (activeKey && !connectedToActive.has(node.nodeKey)) {
            dim = true;
          } else if (searchLower && !isSearchHit) {
            dim = true;
          }

          const fill =
            node.kind === "file"
              ? "#8b7cf6"
              : node.aiEnriched
              ? "#e9b86b"
              : "#43c59e";
          const stroke = isSelected
            ? "#ffffff"
            : isHovered || isSearchHit
            ? "#ece6ff"
            : "rgba(255,255,255,0.22)";

          const renderRadius = getRenderRadius(node.radius, cam.scale);
          const haloPadding = cam.scale > 1 ? 6 / Math.sqrt(cam.scale) : 6;

          ctx.save();
          ctx.globalAlpha = dim ? 0.18 : 1;

          if (isSelected || isHovered || isSearchHit) {
            ctx.beginPath();
            ctx.arc(node.x, node.y, renderRadius + haloPadding, 0, Math.PI * 2);
            ctx.fillStyle =
              node.kind === "file"
                ? "rgba(139, 124, 246, 0.25)"
                : node.aiEnriched
                ? "rgba(233, 184, 107, 0.25)"
                : "rgba(67, 197, 158, 0.25)";
            ctx.fill();
          }

          ctx.beginPath();
          ctx.arc(node.x, node.y, renderRadius, 0, Math.PI * 2);
          ctx.fillStyle = fill;
          ctx.fill();
          ctx.lineWidth = isSelected ? 2.2 : 1.2;
          ctx.strokeStyle = stroke;
          ctx.stroke();

          const showLabel =
            isSelected ||
            isHovered ||
            isSearchHit ||
            (node.kind === "file" && cam.scale >= 1.4) ||
            (node.kind !== "file" && node.degree >= 3 && cam.scale >= 1.15);
          if (showLabel && !dim) {
            ctx.font = `${
              node.kind === "file" ? "600 10.5px" : "500 9.5px"
            } system-ui, -apple-system, sans-serif`;
            ctx.textAlign = "center";
            ctx.textBaseline = "top";
            const label =
              node.label.length > 26
                ? `${node.label.slice(0, 24)}…`
                : node.label;
            ctx.fillStyle = "rgba(12, 11, 16, 0.78)";
            const w = ctx.measureText(label).width + 8;
            ctx.fillRect(node.x - w / 2, node.y + renderRadius + 4, w, 14);
            ctx.fillStyle = isSelected ? "#ffffff" : "#e3dff0";
            ctx.fillText(label, node.x, node.y + renderRadius + 6);
          }

          ctx.restore();
        }

        ctx.restore();
        rafId = window.requestAnimationFrame(draw);
      };

      rafId = window.requestAnimationFrame(draw);
      return () => {
        window.cancelAnimationFrame(rafId);
      };
    }, [active, edges]);

    function screenToWorld(clientX: number, clientY: number) {
      const canvas = canvasRef.current;
      if (!canvas) return { x: 0, y: 0 };
      const rect = canvas.getBoundingClientRect();
      const sx = clientX - rect.left;
      const sy = clientY - rect.top;
      const cam = cameraRef.current;
      return {
        x: (sx - rect.width / 2 - cam.x) / cam.scale,
        y: (sy - rect.height / 2 - cam.y) / cam.scale,
      };
    }

    function findNodeAt(worldX: number, worldY: number): SimNode | null {
      const simNodes = simNodesRef.current;
      for (let i = simNodes.length - 1; i >= 0; i--) {
        const n = simNodes[i];
        const dx = worldX - n.x;
        const dy = worldY - n.y;
        const hitRadius =
          getRenderRadius(n.radius, cameraRef.current.scale) +
          5 / Math.max(0.5, cameraRef.current.scale);
        if (dx * dx + dy * dy <= hitRadius * hitRadius) {
          return n;
        }
      }
      return null;
    }

    function zoomAt(clientX: number, clientY: number, factor: number) {
      const canvas = canvasRef.current;
      if (!canvas) return;

      const rect = canvas.getBoundingClientRect();
      const cam = cameraRef.current;
      const scale = Math.max(0.28, Math.min(3.2, cam.scale * factor));
      const pointerX = clientX - rect.left - rect.width / 2;
      const pointerY = clientY - rect.top - rect.height / 2;
      const worldX = (pointerX - cam.x) / cam.scale;
      const worldY = (pointerY - cam.y) / cam.scale;

      cam.scale = scale;
      cam.x = pointerX - worldX * scale;
      cam.y = pointerY - worldY * scale;
    }

    function handlePointerDown(event: React.PointerEvent<HTMLCanvasElement>) {
      event.currentTarget.setPointerCapture(event.pointerId);
      lastPointerRef.current = { x: event.clientX, y: event.clientY };
      dragMovedRef.current = false;
      const world = screenToWorld(event.clientX, event.clientY);
      const hit = findNodeAt(world.x, world.y);
      if (hit) {
        draggingNodeRef.current = hit;
        alphaRef.current = Math.max(alphaRef.current, 0.35);
      } else {
        isPanningRef.current = true;
      }
    }

    function handlePointerMove(event: React.PointerEvent<HTMLCanvasElement>) {
      const dx = event.clientX - lastPointerRef.current.x;
      const dy = event.clientY - lastPointerRef.current.y;
      if (Math.abs(dx) > 2 || Math.abs(dy) > 2) {
        dragMovedRef.current = true;
      }
      lastPointerRef.current = { x: event.clientX, y: event.clientY };

      if (draggingNodeRef.current) {
        const world = screenToWorld(event.clientX, event.clientY);
        draggingNodeRef.current.x = world.x;
        draggingNodeRef.current.y = world.y;
        alphaRef.current = Math.max(alphaRef.current, 0.25);
        return;
      }

      if (isPanningRef.current) {
        cameraRef.current.x += dx;
        cameraRef.current.y += dy;
        return;
      }

      const world = screenToWorld(event.clientX, event.clientY);
      const hit = findNodeAt(world.x, world.y);
      setHoveredNodeKey(hit ? hit.nodeKey : null);
    }

    function handlePointerUp(event: React.PointerEvent<HTMLCanvasElement>) {
      try {
        event.currentTarget.releasePointerCapture(event.pointerId);
      } catch {
        // Ignore if pointer wasn't captured.
      }
      if (!dragMovedRef.current) {
        const world = screenToWorld(event.clientX, event.clientY);
        const hit = findNodeAt(world.x, world.y);
        onSelectNode(hit ? hit.nodeKey : null);
      }
      draggingNodeRef.current = null;
      isPanningRef.current = false;
    }

    function handleWheel(event: React.WheelEvent<HTMLCanvasElement>) {
      event.preventDefault();
      zoomAt(event.clientX, event.clientY, event.deltaY < 0 ? 1.12 : 1 / 1.12);
    }

    return (
      <div className="graph-stage" ref={stageRef}>
        <canvas
          ref={canvasRef}
          className="graph-canvas"
          style={{ cursor: hoveredNodeKey ? "pointer" : "grab" }}
          onPointerDown={handlePointerDown}
          onPointerMove={handlePointerMove}
          onPointerUp={handlePointerUp}
          onWheel={handleWheel}
        />

        <div className="graph-zoom-controls">
          <button
            type="button"
            className="icon-button"
            onClick={() => {
              const rect = canvasRef.current?.getBoundingClientRect();
              if (!rect) return;
              zoomAt(rect.left + rect.width / 2, rect.top + rect.height / 2, 1.2);
            }}
            title="Zoom in"
            aria-label="Zoom in"
          >
            <ZoomIn size={15} />
          </button>
          <button
            type="button"
            className="icon-button"
            onClick={() => {
              const rect = canvasRef.current?.getBoundingClientRect();
              if (!rect) return;
              zoomAt(rect.left + rect.width / 2, rect.top + rect.height / 2, 1 / 1.2);
            }}
            title="Zoom out"
            aria-label="Zoom out"
          >
            <ZoomOut size={15} />
          </button>
          <button
            type="button"
            className="icon-button"
            onClick={() => {
              cameraRef.current = { x: 0, y: 0, scale: initialScale };
              alphaRef.current = Math.max(alphaRef.current, 0.4);
            }}
            title="Reset view"
            aria-label="Reset view"
          >
            <Maximize2 size={14} />
          </button>
        </div>
        <span className="graph-canvas-hint" aria-hidden="true">
          Scroll to zoom · drag to pan
        </span>
      </div>
    );
  }
);

export default GraphCanvas;
