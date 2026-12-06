import { useEffect, useMemo, useState } from "react";
import type { CliProfile, HarnessAgent } from "../global";
import { useT } from "../i18n/LocaleContext";
import { useSettings } from "../SettingsContext";
import { useSkillsInUse, type ActiveResourceKind, type SkillInUse } from "./useSkillsInUse";

interface Props {
  profiles: CliProfile[];
  projectRoot: string | null;
  onOpen: (path: string) => void;
}

function useFormatAgoShort(): (ts: number) => string {
  const t = useT();
  return (ts: number) => {
    const sec = Math.max(0, Math.floor((Date.now() - ts) / 1000));
    if (sec < 60) return t("time.short.sec", { n: sec });
    const m = Math.floor(sec / 60);
    if (m < 60) return t("time.short.min", { n: m });
    const h = Math.floor(m / 60);
    if (h < 24) return t("time.short.hour", { n: h });
    return t("time.short.day", { n: Math.floor(h / 24) });
  };
}

function kindIcon(kind: ActiveResourceKind): string {
  switch (kind) {
    case "skill":
      return "🎯";
    case "agent":
      return "🤖";
    case "command":
      return "⌘";
  }
}

const AGENT_ORDER: HarnessAgent[] = ["claude", "cursor", "agy", "codex"];

function agentLabel(a: HarnessAgent): string {
  if (a === "claude") return "Claude";
  if (a === "cursor") return "Cursor";
  if (a === "codex") return "Codex";
  return "AGY";
}

export function SkillsInUseList({ profiles, projectRoot, onOpen }: Props) {
  const t = useT();
  const { settings } = useSettings();
  const formatAgo = useFormatAgoShort();
  const items = useSkillsInUse(profiles, projectRoot);

  const [, setTick] = useState(0);
  useEffect(() => {
    const id = window.setInterval(() => setTick((x) => x + 1), 5000);
    return () => window.clearInterval(id);
  }, []);

  const grouped = useMemo(() => {
    const m = new Map<HarnessAgent, SkillInUse[]>();
    for (const it of items) {
      const list = m.get(it.agent) ?? [];
      list.push(it);
      m.set(it.agent, list);
    }
    const ordered: { agent: HarnessAgent; rows: SkillInUse[] }[] = [];
    for (const a of AGENT_ORDER) {
      const rows = m.get(a);
      if (rows && rows.length) ordered.push({ agent: a, rows });
      m.delete(a);
    }
    for (const [a, rows] of m) ordered.push({ agent: a, rows });
    return ordered;
  }, [items]);

  return (
    <div className="skills-in-use">
      <div className="sidebar-header">
        <span title={t("activeMd.tooltip", { min: settings.pulseWindowMin })}>
          {t("activeMd.title")}
          {items.length > 0 && (
            <span className="skills-count"> ({items.length})</span>
          )}
        </span>
      </div>
      {items.length === 0 ? (
        <div className="empty skills-empty">{t("activeMd.empty")}</div>
      ) : (
        <div className="skills-list">
          {grouped.map(({ agent, rows }) => (
            <div key={agent} className="skills-group">
              <div className="skills-group-head">
                {agentLabel(agent)}{" "}
                <span className="skills-group-count">({rows.length})</span>
              </div>
              {rows.map((s) => {
                const key = `${s.agent}:${s.resourceKind}:${s.name}:${s.path ?? ""}`;
                const meta = (
                  <>
                    <span className="skill-row-name">
                      <span className="skill-row-kind">
                        {kindIcon(s.resourceKind)}
                      </span>
                      <span>{s.name}</span>
                    </span>
                    <span className="skill-row-meta">
                      {t(`activeMd.kind.${s.resourceKind}`)} ·{" "}
                      {formatAgo(s.lastSeenAt)}
                    </span>
                  </>
                );
                if (!s.path) {
                  // Built-in sub-agent (no on-disk file) — render as a
                  // non-interactive row to mirror JobDetail's behavior.
                  return (
                    <div
                      key={key}
                      className={`skill-row skill-row-static skill-kind-${s.resourceKind}`}
                      title={s.name}
                    >
                      {meta}
                    </div>
                  );
                }
                const filePath = s.path;
                return (
                  <button
                    key={key}
                    className={`skill-row skill-kind-${s.resourceKind}`}
                    onClick={async () => {
                      if (await window.api.pathExists(filePath)) {
                        onOpen(filePath);
                        return;
                      }
                      const resolved = await window.api.resolveResourcePath(
                        s.agent,
                        s.resourceKind,
                        s.name
                      );
                      onOpen(resolved ?? filePath);
                    }}
                    title={filePath}
                  >
                    {meta}
                  </button>
                );
              })}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
