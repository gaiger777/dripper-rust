import { useMemo } from "react";
import type { CliProfile, HarnessAgent, Job } from "../global";
import { useT } from "../i18n/LocaleContext";

interface Props {
  jobs: Job[];
  profiles: CliProfile[];
}

interface AgentRow {
  agent: HarnessAgent;
  active: number;
  inactive: number;
}

function emptyRow(agent: HarnessAgent): AgentRow {
  return { agent, active: 0, inactive: 0 };
}

export function AgentRollup({ jobs, profiles }: Props) {
  const t = useT();

  const { rows, total } = useMemo(() => {
    const profileAgent = new Map<string, HarnessAgent>();
    for (const p of profiles) {
      if (p.format === "claude") profileAgent.set(p.id, "claude");
      else if (p.format === "cursor") profileAgent.set(p.id, "cursor");
      else if (p.format === "agy") profileAgent.set(p.id, "agy");
      else if (p.format === "codex") profileAgent.set(p.id, "codex");
    }

    const map = new Map<HarnessAgent, AgentRow>();
    let total = 0;
    for (const job of jobs) {
      total += 1;
      for (const d of job.dispatches) {
        const agent = profileAgent.get(d.profileId);
        if (!agent) continue;
        let row = map.get(agent);
        if (!row) {
          row = emptyRow(agent);
          map.set(agent, row);
        }
        if (d.status === "running") row.active += 1;
        else row.inactive += 1;
      }
    }
    const rows: AgentRow[] = [];
    for (const agent of ["claude", "cursor", "agy", "codex"] as const) {
      const r = map.get(agent);
      if (r) rows.push(r);
    }
    return { rows, total };
  }, [jobs, profiles]);

  return (
    <section className="pulse-card pulse-today">
      <div className="pulse-card-head">
        <span className="pulse-card-title">{t("pulse.rollup.title")}</span>
      </div>
      {total === 0 || rows.length === 0 ? (
        <div className="pulse-card-empty">{t("pulse.rollup.empty")}</div>
      ) : (
        <div className="pulse-today-body">
          {rows.map((r) => (
            <div
              key={r.agent}
              className={`pulse-today-row pulse-agent-${r.agent}`}
            >
              <span className="pulse-agent-chip">
                {t(`agent.${r.agent}`)}
              </span>
              <div className="pulse-today-stats">
                <span className="pulse-stat">
                  <span className="pulse-stat-dot active" />
                  <span className="pulse-stat-num">{r.active}</span>
                </span>
                <span className="pulse-stat">
                  <span className="pulse-stat-dot inactive" />
                  <span className="pulse-stat-num">{r.inactive}</span>
                </span>
              </div>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
