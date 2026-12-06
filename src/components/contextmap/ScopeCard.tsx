import { COPY } from "../../harness/copy";
import { useT } from "../../i18n/LocaleContext";
import type { LiveNodeRef } from "./DiagramFlow";

interface ScopeCardProps {
  variant: "global" | "project" | "session";
  subtitle: string;
  present: boolean;
  counts?: {
    skills?: number;
    agents?: number;
    commands?: number;
    live?: number;
  };
  active?: boolean;
  liveNodes?: LiveNodeRef[];
  onLiveNodeClick?: (id: string) => void;
}

export function ScopeCard({
  variant,
  subtitle,
  present,
  counts,
  active,
  liveNodes,
  onLiveNodeClick,
}: ScopeCardProps) {
  const t = useT();
  const title = COPY.nodeTitles[variant];
  const tooltip = t(`harness.tooltip.${variant}`);
  const stateClass = present
    ? active
      ? "scope-card present active"
      : "scope-card present"
    : "scope-card missing";
  return (
    <div className={stateClass} data-variant={variant} title={tooltip}>
      <div className="scope-card-head">
        <span className="scope-card-title">{title}</span>
        <span className={`scope-card-pill ${present ? "ok" : "missing"}`}>
          {present ? "present" : "missing"}
        </span>
      </div>
      <div className="scope-card-sub">{subtitle}</div>
      {counts && (
        <div className="scope-card-counts">
          {typeof counts.live === "number" && <Stat label="live" value={counts.live} />}
          {typeof counts.skills === "number" && <Stat label="skills" value={counts.skills} />}
          {typeof counts.agents === "number" && <Stat label="agents" value={counts.agents} />}
          {typeof counts.commands === "number" && (
            <Stat label="cmds" value={counts.commands} />
          )}
        </div>
      )}
      {liveNodes && liveNodes.length > 0 && (
        <ul className="scope-card-live-chips">
          {liveNodes.map((n) => (
            <li key={n.id}>
              <button
                type="button"
                className={`scope-card-live-chip ${n.kind}`}
                title={`${n.kind} · ${n.name}`}
                onClick={() => onLiveNodeClick?.(n.id)}
              >
                <span className="scope-card-live-kind">{n.kind}</span>
                <span className="scope-card-live-name">{n.name}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function Stat({ label, value }: { label: string; value: number }) {
  return (
    <div className="scope-card-stat">
      <strong>{value}</strong>
      <span>{label}</span>
    </div>
  );
}
