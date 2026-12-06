import { useCallback, useEffect, useMemo, useRef } from "react";
import {
  Background,
  ControlButton,
  Controls,
  Handle,
  Position,
  ReactFlow,
  useEdgesState,
  useNodesState,
  useReactFlow,
  type Edge,
  type Node,
  type NodeProps,
  type Viewport,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import type { GraphNodeKind, GraphScope, ProjectGraph } from "../global";
import { useT } from "../i18n/LocaleContext";

interface Props {
  graph: ProjectGraph;
  selectedId: string | null;
  onSelect: (id: string | null) => void;
  liveIds?: ReadonlySet<string>;
  recentIds?: ReadonlySet<string>;
  onViewportChange?: (vp: Viewport) => void;
}

const KIND_COLUMN: Record<GraphNodeKind, number> = {
  command: 0,
  agent: 1,
  rule: 1,
  skill: 2,
};

const COL_X = [40, 340, 640];
const ROW_GAP = 130;
const ROW_Y0 = 60;

interface ResourceNodeData extends Record<string, unknown> {
  kind: GraphNodeKind;
  scope: GraphScope;
  name: string;
  description: string | null;
  selected: boolean;
  live: boolean;
  recent: boolean;
}

function ResourceNode({ data }: NodeProps<Node<ResourceNodeData>>) {
  const cls = [
    "rg-node",
    `rg-node-${data.kind}`,
    `rg-scope-${data.scope}`,
    data.selected ? "selected" : "",
    data.live ? "live" : "",
    !data.live && data.recent ? "recent" : "",
  ]
    .filter(Boolean)
    .join(" ");
  return (
    <div className={cls}>
      <Handle type="target" position={Position.Left} />
      <div className="rg-node-meta">
        <span className="rg-node-kind">{data.kind}</span>
        {data.live && <span className="rg-node-live-dot" aria-label="live" />}
        <span className={`rg-node-scope rg-scope-${data.scope}`}>
          {data.scope === "global" ? "G" : "P"}
        </span>
      </div>
      <div className="rg-node-name">{data.name}</div>
      {data.description && (
        <div className="rg-node-desc" title={data.description}>
          {data.description.length > 80
            ? data.description.slice(0, 80) + "…"
            : data.description}
        </div>
      )}
      <Handle type="source" position={Position.Right} />
    </div>
  );
}

const NODE_TYPES = { resource: ResourceNode };

// Only the OS window resize and the explicit fitView button re-fit the
// viewport. Internal layout changes (sidebar drag, editor pane drag, side
// panel open/close, tab switches) must NOT auto-fit — that surprised users
// by silently re-centering the graph mid-work.
function AutoFitOnWindowResize() {
  const { fitView } = useReactFlow();
  useEffect(() => {
    let timer: number | null = null;
    const onResize = () => {
      if (timer !== null) window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        fitView({ padding: 0.15, duration: 200 });
      }, 120);
    };
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("resize", onResize);
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [fitView]);
  return null;
}

// React Flow's viewport (zoom + pan) lives inside its internal store and
// survives prop changes, so switching agents kept the previous agent's
// zoom/pan applied to the new graph. Snapshot the viewport per agent on
// switch and restore it on return; fitView on first visit.
function PerAgentViewport({ agent }: { agent: string }) {
  const { getViewport, setViewport, fitView } = useReactFlow();
  const lastAgentRef = useRef<string | null>(null);
  const viewportsRef = useRef<Record<string, Viewport>>({});

  useEffect(() => {
    const oldAgent = lastAgentRef.current;
    if (oldAgent !== null && oldAgent !== agent) {
      viewportsRef.current[oldAgent] = getViewport();
      const saved = viewportsRef.current[agent];
      if (saved) {
        setViewport(saved, { duration: 0 });
      } else {
        fitView({ padding: 0.15, duration: 0 });
      }
    }
    lastAgentRef.current = agent;
  }, [agent, getViewport, setViewport, fitView]);

  return null;
}

export function RelationGraph({
  graph,
  selectedId,
  onSelect,
  liveIds,
  recentIds,
  onViewportChange,
}: Props) {
  const t = useT();

  const initialNodes = useMemo<Node<ResourceNodeData>[]>(() => {
    const rowByCol: Record<number, number> = { 0: 0, 1: 0, 2: 0 };
    return graph.nodes.map((n) => {
      const col = KIND_COLUMN[n.kind];
      const row = rowByCol[col]++;
      return {
        id: n.id,
        type: "resource",
        position: { x: COL_X[col], y: ROW_Y0 + row * ROW_GAP },
        data: {
          kind: n.kind,
          scope: n.scope,
          name: n.name,
          description: n.description,
          selected: n.id === selectedId,
          live: liveIds?.has(n.id) ?? false,
          recent: recentIds?.has(n.id) ?? false,
        },
      };
    });
  }, [graph, selectedId, liveIds, recentIds]);

  const initialEdges = useMemo<Edge[]>(() => {
    return graph.edges.map((e) => {
      const adjacent =
        selectedId !== null &&
        (e.source === selectedId || e.target === selectedId);
      const touchesLive = !!(
        liveIds &&
        (liveIds.has(e.source) || liveIds.has(e.target))
      );
      const bothLive =
        touchesLive &&
        liveIds!.has(e.source) &&
        liveIds!.has(e.target);
      const dim = selectedId !== null && !adjacent && !touchesLive;
      const cls = [
        touchesLive ? "rg-edge-live" : null,
        bothLive ? "rg-edge-loop" : null,
        adjacent && !touchesLive ? "rg-edge-selected" : null,
        dim ? "rg-edge-dim" : null,
      ]
        .filter(Boolean)
        .join(" ");
      return {
        id: e.id,
        source: e.source,
        target: e.target,
        type: "smoothstep",
        animated: adjacent || touchesLive,
        className: cls,
      };
    });
  }, [graph, selectedId, liveIds]);

  const [nodes, setNodes, onNodesChange] = useNodesState(initialNodes);
  const [edges, setEdges, onEdgesChange] = useEdgesState(initialEdges);
  const hostRef = useRef<HTMLDivElement>(null);

  // Per-agent position cache. Node ids (`${scope}:${kind}:${name}`) can
  // collide across agents (e.g. both ./claude and ./cursor have a skill
  // named "ipc-handler"), so we partition saved positions by agent to
  // keep one agent's drag positions from bleeding into the other on tab
  // switch, and to restore them on round-trip.
  const positionsByAgentRef = useRef<Record<string, Map<string, { x: number; y: number }>>>({});
  const lastAgentRef = useRef<string | null>(null);

  useEffect(() => {
    const newAgent = graph.agent;
    const oldAgent = lastAgentRef.current;
    const switched = oldAgent !== null && oldAgent !== newAgent;

    // setNodes updater must stay pure: under React.StrictMode (dev),
    // updaters run twice. Side effects on a ref *inside* the updater
    // (e.g. flipping lastAgentRef) flip "switched" on the replay and
    // corrupt the result. Capture oldAgent/switched in the effect
    // closure and bump lastAgentRef AFTER setNodes returns.
    setNodes((current) => {
      if (switched) {
        positionsByAgentRef.current[oldAgent!] = new Map(
          current.map((n) => [n.id, n.position])
        );
      }
      const posById = switched
        ? (positionsByAgentRef.current[newAgent] ?? new Map())
        : new Map(current.map((n) => [n.id, n.position]));
      return initialNodes.map((n) => {
        const pos = posById.get(n.id);
        return pos ? { ...n, position: pos } : n;
      });
    });

    lastAgentRef.current = newAgent;
  }, [initialNodes, setNodes, graph.agent]);

  useEffect(() => {
    setEdges(initialEdges);
  }, [initialEdges, setEdges]);

  const resetLayout = useCallback(() => {
    setNodes((current) => {
      const posById = new Map(initialNodes.map((n) => [n.id, n.position]));
      return current.map((n) => {
        const pos = posById.get(n.id);
        return pos ? { ...n, position: pos } : n;
      });
    });
  }, [initialNodes, setNodes]);

  if (graph.nodes.length === 0) {
    return (
      <div className="rg-empty">
        <p>{t("rg.empty.title")}</p>
        <p>{t("rg.empty.body")}</p>
      </div>
    );
  }

  return (
    <div className="rg-host" ref={hostRef}>
      <ReactFlow
        nodes={nodes}
        edges={edges}
        onNodesChange={onNodesChange}
        onEdgesChange={onEdgesChange}
        nodeTypes={NODE_TYPES}
        fitView
        fitViewOptions={{ padding: 0.15 }}
        proOptions={{ hideAttribution: true }}
        onViewportChange={onViewportChange}
        onNodeClick={(_, node) => onSelect(node.id)}
        nodesDraggable
        nodesConnectable={false}
        edgesFocusable={false}
        deleteKeyCode={null}
      >
        <AutoFitOnWindowResize />
        <PerAgentViewport agent={graph.agent} />
        <Background gap={20} size={1} color="#2c2c2c" />
        <Controls showInteractive={false} fitViewOptions={{ padding: 0.15 }}>
          <ControlButton
            onClick={resetLayout}
            title={t("studio.resetLayout")}
            aria-label={t("studio.resetLayout")}
          >
            <i className="codicon codicon-layout" />
          </ControlButton>
        </Controls>
      </ReactFlow>
    </div>
  );
}
