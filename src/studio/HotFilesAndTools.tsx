import { useMemo } from "react";
import type { CliProfile, HarnessAgent, Job } from "../global";
import { useT } from "../i18n/LocaleContext";
import { useSettings } from "../SettingsContext";
import { harnessAgentsFromProfiles } from "./harnessAgents";
import { useToolCallHistory } from "./useToolCallHistory";

interface Props {
  projectRoot: string | null;
  profiles: CliProfile[];
  jobs: Job[];
  showAllFolders: boolean;
}

const TOP_N = 5;

interface Counted {
  agent: HarnessAgent;
  name: string;
  count: number;
}

function pathHint(summary: string): string | null {
  if (!summary) return null;
  const m = summary.match(/^(?:Read|Edit|Write|Create|Glob|Grep)\s+(\S+)/);
  if (m) return m[1];
  const first = summary.split(/\s+/, 1)[0] ?? "";
  if (first.includes("/") || first.endsWith(".ts") || first.endsWith(".tsx")) {
    return first;
  }
  return null;
}

function bump(map: Map<string, Counted>, agent: HarnessAgent, name: string) {
  const key = `${agent}:${name}`;
  const cur = map.get(key);
  if (cur) cur.count += 1;
  else map.set(key, { agent, name, count: 1 });
}

function topN(map: Map<string, Counted>): Counted[] {
  return [...map.values()].sort((a, b) => b.count - a.count).slice(0, TOP_N);
}

export function HotFilesAndTools({
  projectRoot,
  profiles,
  jobs,
  showAllFolders,
}: Props) {
  const t = useT();
  const { settings } = useSettings();
  const windowMin = settings.pulseWindowMin;
  const windowMs = windowMin * 60_000;
  const configuredAgents = useMemo(
    () => harnessAgentsFromProfiles(profiles),
    [profiles]
  );
  const history = useToolCallHistory(
    projectRoot,
    showAllFolders,
    {},
    configuredAgents
  );

  const { files, tools, skills, empty } = useMemo(() => {
    const profileAgent = new Map<string, HarnessAgent>();
    for (const p of profiles) {
      if (p.format === "claude") profileAgent.set(p.id, "claude");
      else if (p.format === "cursor") profileAgent.set(p.id, "cursor");
      else if (p.format === "agy") profileAgent.set(p.id, "agy");
      else if (p.format === "codex") profileAgent.set(p.id, "codex");
    }
    const cutoff = Date.now() - windowMs;

    const filesMap = new Map<string, Counted>();
    const toolsMap = new Map<string, Counted>();
    const skillsMap = new Map<string, Counted>();

    for (const e of history) {
      if (e.name === "prompt") continue;
      bump(toolsMap, e.agent, e.name);
      const p = pathHint(e.summary);
      if (p) bump(filesMap, e.agent, p);
    }

    for (const job of jobs) {
      for (const d of job.dispatches) {
        if (!d.mdEvents) continue;
        const agent = profileAgent.get(d.profileId);
        if (!agent) continue;
        for (const ev of d.mdEvents) {
          const ts = Date.parse(ev.at);
          if (Number.isFinite(ts) && ts < cutoff) continue;
          if (ev.kind !== "skill") continue;
          bump(skillsMap, agent, ev.name);
        }
      }
    }

    const files = topN(filesMap);
    const tools = topN(toolsMap);
    const skills = topN(skillsMap);
    return {
      files,
      tools,
      skills,
      empty: files.length === 0 && tools.length === 0 && skills.length === 0,
    };
  }, [history, jobs, profiles, windowMs]);

  return (
    <section className="pulse-card pulse-hot">
      <div className="pulse-card-head">
        <span className="pulse-card-title">{t("pulse.hot.title")}</span>
      </div>
      {empty ? (
        <div className="pulse-card-empty">
          {t("pulse.hot.empty", { min: windowMin })}
        </div>
      ) : (
        <div className="pulse-hot-body">
          {files.length > 0 && (
            <HotSection
              title={t("pulse.hot.section.files")}
              entries={files}
              monospace
            />
          )}
          {tools.length > 0 && (
            <HotSection title={t("pulse.hot.section.tools")} entries={tools} />
          )}
          {skills.length > 0 && (
            <HotSection
              title={t("pulse.hot.section.skills")}
              entries={skills}
            />
          )}
        </div>
      )}
    </section>
  );
}

function HotSection({
  title,
  entries,
  monospace,
}: {
  title: string;
  entries: Counted[];
  monospace?: boolean;
}) {
  const t = useT();
  return (
    <div className="pulse-hot-section">
      <div className="pulse-hot-section-title">{title}</div>
      <ul className="pulse-hot-list">
        {entries.map((e) => (
          <li
            key={`${e.agent}:${e.name}`}
            className={`pulse-hot-row pulse-agent-${e.agent}`}
          >
            <span
              className={`pulse-agent-chip pulse-hot-chip pulse-agent-${e.agent}`}
            >
              {t(`agent.${e.agent}`)}
            </span>
            <span
              className={`pulse-hot-name${monospace ? " mono" : ""}`}
              title={e.name}
            >
              {e.name}
            </span>
            <span className="pulse-hot-count">{e.count}×</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
