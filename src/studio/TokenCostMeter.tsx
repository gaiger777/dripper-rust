import { useMemo } from "react";
import type {
  CliProfile,
  DispatchUsage,
  HarnessAgent,
  Job,
} from "../global";
import { useT } from "../i18n/LocaleContext";

interface Props {
  jobs: Job[];
  profiles: CliProfile[];
  currentJobId: string | null;
}

const PRICING: Record<string, { input: number; output: number }> = {
  "claude-opus-4-7": { input: 15, output: 75 },
  "claude-opus-4-6": { input: 15, output: 75 },
  "claude-sonnet-4-6": { input: 3, output: 15 },
  "claude-sonnet-4-5": { input: 3, output: 15 },
  "claude-haiku-4-5": { input: 1, output: 5 },
};
const DEFAULT_PRICING = PRICING["claude-sonnet-4-6"];

function priceFor(model: string | null | undefined) {
  if (!model) return DEFAULT_PRICING;
  for (const [key, p] of Object.entries(PRICING)) {
    if (model.startsWith(key)) return p;
  }
  return DEFAULT_PRICING;
}

interface Aggregate {
  inputTokens: number;
  outputTokens: number;
  cacheCreateTokens: number;
  cacheReadTokens: number;
  costUsd: number;
  dispatches: number;
  model: string | null;
}

function emptyAgg(): Aggregate {
  return {
    inputTokens: 0,
    outputTokens: 0,
    cacheCreateTokens: 0,
    cacheReadTokens: 0,
    costUsd: 0,
    dispatches: 0,
    model: null,
  };
}

function addUsage(a: Aggregate, u: DispatchUsage): Aggregate {
  const p = priceFor(u.model);
  const cost =
    (u.inputTokens * p.input +
      u.outputTokens * p.output +
      u.cacheCreateTokens * p.input * 1.25 +
      u.cacheReadTokens * p.input * 0.1) /
    1_000_000;
  return {
    inputTokens: a.inputTokens + u.inputTokens,
    outputTokens: a.outputTokens + u.outputTokens,
    cacheCreateTokens: a.cacheCreateTokens + u.cacheCreateTokens,
    cacheReadTokens: a.cacheReadTokens + u.cacheReadTokens,
    costUsd: a.costUsd + cost,
    dispatches: a.dispatches + (u.events > 0 ? 1 : 0),
    model: u.model ?? a.model,
  };
}

function formatTokens(n: number): string {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return `${(n / 1000).toFixed(1)}k`;
  return `${(n / 1_000_000).toFixed(2)}M`;
}

function formatCost(usd: number): string {
  if (usd === 0) return "$0";
  if (usd < 0.01) return `<$0.01`;
  if (usd < 1) return `$${usd.toFixed(3)}`;
  return `$${usd.toFixed(2)}`;
}

interface AgentAgg {
  agent: HarnessAgent;
  current: Aggregate;
  project: Aggregate;
  // Dispatches whose transcript carries no usage block — cursor's case, since
  // its agent-transcripts file only stores {role, content} and omits the
  // input/output token counts claude writes per assistant frame. We still
  // surface the dispatch count so users see *something* happened, with a
  // note explaining why no cost figure is shown.
  untrackedDispatches: number;
}

export function TokenCostMeter({ jobs, profiles, currentJobId }: Props) {
  const t = useT();
  const aggs = useMemo<AgentAgg[]>(() => {
    const profileAgent = new Map<string, HarnessAgent>();
    for (const p of profiles) {
      if (p.format === "claude") profileAgent.set(p.id, "claude");
      else if (p.format === "cursor") profileAgent.set(p.id, "cursor");
      else if (p.format === "agy") profileAgent.set(p.id, "agy");
      else if (p.format === "codex") profileAgent.set(p.id, "codex");
    }
    const byAgent = new Map<HarnessAgent, AgentAgg>();
    const getAgg = (agent: HarnessAgent) => {
      let a = byAgent.get(agent);
      if (!a) {
        a = {
          agent,
          current: emptyAgg(),
          project: emptyAgg(),
          untrackedDispatches: 0,
        };
        byAgent.set(agent, a);
      }
      return a;
    };
    for (const j of jobs) {
      for (const d of j.dispatches) {
        const agent = profileAgent.get(d.profileId);
        if (!agent) continue;
        const a = getAgg(agent);
        if (d.usage && d.usage.events > 0) {
          a.project = addUsage(a.project, d.usage);
          if (j.id === currentJobId) a.current = addUsage(a.current, d.usage);
        } else {
          a.untrackedDispatches += 1;
        }
      }
    }
    const out: AgentAgg[] = [];
    for (const agent of ["claude", "cursor", "agy", "codex"] as const) {
      const a = byAgent.get(agent);
      if (a) out.push(a);
    }
    return out;
  }, [jobs, profiles, currentJobId]);

  const hasData = aggs.some(
    (a) => a.project.dispatches > 0 || a.untrackedDispatches > 0
  );

  return (
    <section className="token-meter">
      <div className="token-meter-head">
        <span className="token-meter-title">{t("tokenMeter.title")}</span>
        {!hasData && (
          <span className="token-meter-empty">{t("tokenMeter.empty")}</span>
        )}
      </div>
      {hasData && (
        <div className="token-meter-body">
          {aggs.map((a) => {
            const showCurrent = !!currentJobId && a.current.dispatches > 0;
            const showUntracked =
              a.project.dispatches === 0 && a.untrackedDispatches > 0;
            return (
              <div
                key={a.agent}
                className={`token-meter-agent pulse-agent-${a.agent}`}
              >
                <div className="token-meter-agent-head">
                  <span className="pulse-agent-chip">
                    {t(`agent.${a.agent}`)}
                  </span>
                </div>
                {showUntracked ? (
                  <div className="token-meter-row token-meter-untracked">
                    <div className="token-meter-row-head">
                      <span className="token-meter-row-label">
                        {t("tokenMeter.projectTotal", {
                          n: a.untrackedDispatches,
                        })}
                      </span>
                    </div>
                    <div className="token-meter-untracked-note">
                      {t("tokenMeter.untrackedNote")}
                    </div>
                  </div>
                ) : (
                  <>
                    {showCurrent && (
                      <MeterRow
                        label={t("tokenMeter.currentJob")}
                        agg={a.current}
                        t={t}
                        primary
                      />
                    )}
                    <MeterRow
                      label={t("tokenMeter.projectTotal", {
                        n: a.project.dispatches,
                      })}
                      agg={a.project}
                      t={t}
                    />
                  </>
                )}
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}

function MeterRow({
  label,
  agg,
  t,
  primary,
}: {
  label: string;
  agg: Aggregate;
  t: ReturnType<typeof useT>;
  primary?: boolean;
}) {
  return (
    <div className={`token-meter-row${primary ? " token-meter-primary" : ""}`}>
      <div className="token-meter-row-head">
        <span className="token-meter-row-label">{label}</span>
        <span className="token-meter-cost" title={t("tokenMeter.costTip")}>
          {formatCost(agg.costUsd)}
        </span>
      </div>
      <div className="token-meter-tokens">
        <Stat label={t("tokenMeter.input")} value={agg.inputTokens} />
        <Stat label={t("tokenMeter.output")} value={agg.outputTokens} />
        {agg.cacheCreateTokens > 0 && (
          <Stat
            label={t("tokenMeter.cacheCreate")}
            value={agg.cacheCreateTokens}
            faded
          />
        )}
        {agg.cacheReadTokens > 0 && (
          <Stat
            label={t("tokenMeter.cacheRead")}
            value={agg.cacheReadTokens}
            faded
          />
        )}
        {agg.model && (
          <span className="token-meter-model" title={agg.model}>
            {agg.model.replace(/^claude-/, "")}
          </span>
        )}
      </div>
    </div>
  );
}

function Stat({
  label,
  value,
  faded,
}: {
  label: string;
  value: number;
  faded?: boolean;
}) {
  return (
    <span className={`token-stat${faded ? " token-stat-faded" : ""}`}>
      <span className="token-stat-label">{label}</span>
      <span className="token-stat-value">{formatTokens(value)}</span>
    </span>
  );
}
