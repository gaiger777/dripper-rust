import { useEffect, useMemo, useState } from "react";
import type { CliProfile, HarnessAgent } from "../global";
import { useT } from "../i18n/LocaleContext";
import { useSettings } from "../SettingsContext";
import {
  harnessAgentsFromProfiles,
  profileLabelForAgent,
} from "./harnessAgents";
import { useToolCallHistory } from "./useToolCallHistory";

interface Props {
  projectRoot: string | null;
  profiles: CliProfile[];
  showAllFolders: boolean;
}

const BUCKETS = 60;

interface Track {
  key: string;
  label: string;
  agent: HarnessAgent;
  buckets: number[];
  total: number;
}

export function ActivityTimeline({
  projectRoot,
  profiles,
  showAllFolders,
}: Props) {
  const t = useT();
  const { settings } = useSettings();
  const windowMin = settings.pulseWindowMin;
  const windowMs = windowMin * 60_000;
  const bucketMs = windowMs / BUCKETS;
  const configuredAgents = useMemo(
    () => harnessAgentsFromProfiles(profiles),
    [profiles]
  );
  const history = useToolCallHistory(
    projectRoot,
    showAllFolders,
    { includePrompts: true },
    configuredAgents
  );
  // Re-render once a minute so empty buckets shift left and the timeline
  // visibly progresses even when nothing new arrives.
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 60_000);
    return () => window.clearInterval(id);
  }, []);

  const tracks = useMemo<Track[]>(() => {
    const start = now - windowMs;
    // Group history by agent only (we don't get profileId on tool_call), then
    // surface one track per HarnessAgent we have seen activity for.
    const byAgent = new Map<HarnessAgent, number[]>();
    for (const e of history) {
      if (e.at < start) continue;
      const idx = Math.min(
        BUCKETS - 1,
        Math.max(0, Math.floor((e.at - start) / bucketMs))
      );
      let arr = byAgent.get(e.agent);
      if (!arr) {
        arr = new Array(BUCKETS).fill(0);
        byAgent.set(e.agent, arr);
      }
      arr[idx] += 1;
    }
    const result: Track[] = [];
    for (const agent of configuredAgents) {
      const buckets = byAgent.get(agent) ?? new Array(BUCKETS).fill(0);
      const total = buckets.reduce((a, b) => a + b, 0);
      result.push({
        key: agent,
        label: profileLabelForAgent(profiles, agent),
        agent,
        buckets,
        total,
      });
    }
    return result;
  }, [history, profiles, configuredAgents, now, windowMs, bucketMs]);

  const maxBucket = useMemo(() => {
    let m = 0;
    for (const tr of tracks) {
      for (const v of tr.buckets) if (v > m) m = v;
    }
    return m || 1;
  }, [tracks]);

  const hasActivity = tracks.some((tr) => tr.total > 0);

  return (
    <section className="pulse-timeline">
      <div className="pulse-card-head">
        <span className="pulse-card-title">
          {t("pulse.timeline.title", { min: windowMin })}
        </span>
      </div>
      {tracks.length === 0 ? (
        <div className="pulse-card-empty">{t("pulse.timeline.empty")}</div>
      ) : !hasActivity ? (
        <div className="pulse-timeline-body pulse-timeline-idle">
          {tracks.map((tr) => (
            <div key={tr.key} className={`pulse-track pulse-track-${tr.agent}`}>
              <span className="pulse-track-label">{tr.label}</span>
              <div className="pulse-track-bars pulse-track-bars-idle" />
              <span className="pulse-track-total">0</span>
            </div>
          ))}
          <div className="pulse-card-empty pulse-timeline-idle-hint">
            {t("pulse.timeline.empty")}
          </div>
        </div>
      ) : (
        <div className="pulse-timeline-body">
          {tracks.map((tr) => (
            <div key={tr.key} className={`pulse-track pulse-track-${tr.agent}`}>
              <span className="pulse-track-label" title={`${tr.total} calls`}>
                {tr.label}
              </span>
              <div className="pulse-track-bars">
                {tr.buckets.map((v, i) => {
                  const h = maxBucket > 0 ? (v / maxBucket) * 100 : 0;
                  return (
                    <span
                      key={i}
                      className={`pulse-bucket${v > 0 ? " on" : ""}`}
                      style={{ height: `${h}%` }}
                      title={v > 0 ? `${v} call${v === 1 ? "" : "s"}` : ""}
                    />
                  );
                })}
              </div>
              <span className="pulse-track-total">{tr.total}</span>
            </div>
          ))}
          <div className="pulse-timeline-axis">
            <span>{t("pulse.timeline.axisStart", { min: windowMin })}</span>
            <span>{t("pulse.timeline.axisNow")}</span>
          </div>
        </div>
      )}
    </section>
  );
}
