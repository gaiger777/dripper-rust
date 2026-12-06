import { useMemo } from "react";
import type { CliProfile, Job } from "../global";
import { useT } from "../i18n/LocaleContext";

interface Props {
  jobs: Job[];
  profiles: CliProfile[];
}

const RECENT_N = 5;

function formatTime(iso: string): string {
  const d = new Date(iso);
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${hh}:${mm}`;
}

export function RouterDecisionLog({ jobs, profiles }: Props) {
  const t = useT();

  const recent = useMemo(
    () =>
      jobs
        .filter((j) => j.router !== null)
        .slice(0, RECENT_N),
    [jobs]
  );

  const profileLabel = (id: string) =>
    profiles.find((p) => p.id === id)?.label ?? id;

  return (
    <section className="pulse-card pulse-router-log">
      <div className="pulse-card-head">
        <span className="pulse-card-title">{t("pulse.routerLog.title")}</span>
      </div>
      {recent.length === 0 ? (
        <div className="pulse-card-empty">{t("pulse.routerLog.empty")}</div>
      ) : (
        <ul className="pulse-router-list">
          {recent.map((job) => (
            <RouterRow
              key={job.id}
              job={job}
              profileLabel={profileLabel}
              t={t}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

function RouterRow({
  job,
  profileLabel,
  t,
}: {
  job: Job;
  profileLabel: (id: string) => string;
  t: (key: string, args?: Record<string, string | number>) => string;
}) {
  const r = job.router!;
  if (r.error) {
    return (
      <li className="pulse-router-row failed">
        <span className="pulse-router-time">{formatTime(job.createdAt)}</span>
        <div className="pulse-router-main">
          <span className="pulse-router-status">
            {t("pulse.routerLog.failed")}
          </span>
          <span className="pulse-router-reason">{r.error}</span>
          <span className="pulse-router-fallback">
            {t("pulse.routerLog.fallback")}
          </span>
        </div>
      </li>
    );
  }
  if (!r.decision) return null;
  const targets = job.dispatches
    .map((d) => profileLabel(d.profileId))
    .join(" · ");
  return (
    <li className="pulse-router-row">
      <span className="pulse-router-time">{formatTime(job.createdAt)}</span>
      <div className="pulse-router-main">
        <span className="pulse-router-routed">
          {t("pulse.routerLog.routed", { targets })}
        </span>
        <span className="pulse-router-reason">"{r.decision.reason}"</span>
        <span className="pulse-router-meta">
          {t("pulse.routerLog.meta", { mode: r.decision.mode, ms: r.ms })}
        </span>
      </div>
    </li>
  );
}
