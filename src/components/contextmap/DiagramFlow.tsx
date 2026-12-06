import type { GraphNodeKind } from "../../global";
import { ScopeCard } from "./ScopeCard";

export interface LiveNodeRef {
  id: string;
  name: string;
  kind: GraphNodeKind;
}

export interface DiagramData {
  global: { subtitle: string; present: boolean; counts: { skills: number; agents: number; commands: number } };
  project: { subtitle: string; present: boolean; counts: { skills: number; agents: number; commands: number } };
  session: {
    subtitle: string;
    present: boolean;
    liveCount: number;
    liveNodes: LiveNodeRef[];
  };
}

interface Props {
  data: DiagramData;
  onLiveNodeClick?: (id: string) => void;
}

export function DiagramFlow({ data, onLiveNodeClick }: Props) {
  const projectOk = data.global.present && data.project.present;
  const sessionOk = data.session.present;
  return (
    <div className="diagram-flow">
      <ScopeCard
        variant="global"
        subtitle={data.global.subtitle}
        present={data.global.present}
        counts={data.global.counts}
      />
      <Arrow active={projectOk} label="overlays" />
      <ScopeCard
        variant="project"
        subtitle={data.project.subtitle}
        present={data.project.present}
        counts={data.project.counts}
      />
      <Arrow active={sessionOk} label="runs" />
      <ScopeCard
        variant="session"
        subtitle={data.session.subtitle}
        present={data.session.present}
        active={data.session.liveCount > 0}
        counts={{ live: data.session.liveCount }}
        liveNodes={data.session.liveNodes}
        onLiveNodeClick={onLiveNodeClick}
      />
    </div>
  );
}

function Arrow({ active, label }: { active: boolean; label: string }) {
  return (
    <svg
      className={`diagram-arrow${active ? " active" : ""}`}
      width="80"
      height="48"
      viewBox="0 0 80 48"
      aria-hidden
    >
      <defs>
        <marker
          id={`head-${label}`}
          markerWidth="6"
          markerHeight="6"
          refX="5"
          refY="3"
          orient="auto"
        >
          <path d="M0,0 L6,3 L0,6 z" />
        </marker>
      </defs>
      <path
        d="M 2 24 L 74 24"
        markerEnd={`url(#head-${label})`}
        className="diagram-arrow-line"
      />
      <text x="40" y="14" textAnchor="middle" className="diagram-arrow-label">
        {label}
      </text>
    </svg>
  );
}
