import { useMemo, useState } from "react";
import type { CliProfile } from "../global";
import { useToolCallTape, type ToolCallEntry } from "./useToolCallTape";
import { useT } from "../i18n/LocaleContext";
import { harnessAgentsFromProfiles } from "./harnessAgents";
import { ToolCallDetailView, hasExpandableDetail } from "./ToolCallDetailView";

interface Props {
  projectRoot: string | null;
  profiles: CliProfile[];
  showAllFolders: boolean;
}

function isRead(name: string): boolean {
  return name === "Read" || name === "ReadFile";
}

function toolIcon(name: string): string {
  switch (name) {
    case "Bash":
      return "▶";
    case "Read":
    case "ReadFile":
      return "📖";
    case "Write":
    case "WriteFile":
      return "📝";
    case "Edit":
    case "NotebookEdit":
      return "✏️";
    case "Grep":
      return "🔎";
    case "Glob":
      return "🗂";
    case "WebFetch":
    case "WebSearch":
      return "🌐";
    case "Skill":
      return "🎯";
    case "Agent":
    case "Task":
    case "Subagent":
      return "🤖";
    default:
      return "·";
  }
}

function formatAgo(at: number, now: number): string {
  const sec = Math.max(0, Math.floor((now - at) / 1000));
  if (sec < 1) return "now";
  if (sec < 60) return `${sec}s`;
  const m = Math.floor(sec / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  return `${h}h`;
}

// Only a *streak* of Reads of the same file — 3+ in a row within one session
// with no other tool call breaking it — counts as wasted. Reads interleaved
// with real work (Read→Edit→Read→Edit→Read) are intentional and not flagged.
const READ_RUN_THRESHOLD = 3;

interface ReadRunInfo {
  // entry.id → length of the consecutive same-file Read streak it belongs to,
  // only for streaks that reach READ_RUN_THRESHOLD.
  runById: Map<string, number>;
  runs: { file: string; len: number }[];
}

function buildReadRuns(tape: ToolCallEntry[]): ReadRunInfo {
  const runById = new Map<string, number>();
  const runs: { file: string; len: number }[] = [];
  // Group by session so an interleaved call from another concurrent session
  // doesn't falsely break a streak. Tape order is preserved within each group.
  const bySession = new Map<string, ToolCallEntry[]>();
  for (const e of tape) {
    const list = bySession.get(e.sessionId);
    if (list) list.push(e);
    else bySession.set(e.sessionId, [e]);
  }
  for (const list of bySession.values()) {
    let i = 0;
    while (i < list.length) {
      const key = isRead(list[i].name) ? list[i].summary.trim() : "";
      if (!key) {
        i += 1;
        continue;
      }
      let j = i + 1;
      while (
        j < list.length &&
        isRead(list[j].name) &&
        list[j].summary.trim() === key
      ) {
        j += 1;
      }
      const len = j - i;
      if (len >= READ_RUN_THRESHOLD) {
        for (let k = i; k < j; k++) runById.set(list[k].id, len);
        runs.push({ file: key, len });
      }
      i = j;
    }
  }
  return { runById, runs };
}

export function ToolCallTape({ projectRoot, profiles, showAllFolders }: Props) {
  const t = useT();
  const configuredAgents = useMemo(
    () => harnessAgentsFromProfiles(profiles),
    [profiles]
  );
  const tape = useToolCallTape(projectRoot, showAllFolders, configuredAgents);
  const now = Date.now();

  const { runById, runs: dupRuns } = useMemo(() => buildReadRuns(tape), [tape]);

  return (
    <section className="tool-tape">
      <div className="tool-tape-head">
        <span className="tool-tape-title">{t("toolTape.title")}</span>
        <span className="tool-tape-count">
          {tape.length > 0 && t("toolTape.count", { n: tape.length })}
        </span>
      </div>
      {dupRuns.length > 0 && (
        <div
          className="tool-tape-dup-warn"
          title={dupRuns.map((r) => `${r.file} ×${r.len}`).join("\n")}
        >
          ⚠ {t("toolTape.dupWarning", { n: dupRuns.length })}
        </div>
      )}
      {tape.length === 0 ? (
        <div className="tool-tape-empty">{t("toolTape.empty")}</div>
      ) : (
        <ul className="tool-tape-list">
          {tape.map((e) => (
            <ToolCallRow
              key={e.id}
              entry={e}
              now={now}
              readCount={runById.get(e.id) ?? 1}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

function ToolCallRow({
  entry,
  now,
  readCount,
}: {
  entry: ToolCallEntry;
  now: number;
  readCount: number;
}) {
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  const duped = isRead(entry.name) && readCount > 1;
  const canExpand = hasExpandableDetail(entry.detail);
  return (
    <li
      className={`tool-tape-row tool-tape-${entry.agent}${duped ? " tool-tape-dup" : ""}${canExpand ? " tool-tape-expandable" : ""}`}
    >
      <div
        className="tool-tape-row-main"
        title={entry.summary}
        onClick={canExpand ? () => setExpanded((v) => !v) : undefined}
      >
        <span className="tool-tape-chevron" aria-hidden>
          {canExpand && (
            <i
              className={`codicon ${
                expanded ? "codicon-chevron-down" : "codicon-chevron-right"
              }`}
            />
          )}
        </span>
        <span className={`pulse-agent-chip tool-tape-chip pulse-agent-${entry.agent}`}>
          {t(`agent.${entry.agent}`)}
        </span>
        {entry.subagent && (
          <span
            className="tool-tape-subagent"
            title={t("toolTape.viaSubagent", { type: entry.subagent.type })}
          >
            🤖 {entry.subagent.type}
          </span>
        )}
        <span className="tool-tape-icon">{toolIcon(entry.name)}</span>
        <span className="tool-tape-name">{entry.name}</span>
        {entry.summary && (
          <span className="tool-tape-summary">{entry.summary}</span>
        )}
        {duped && (
          <span
            className="tool-tape-dup-badge"
            title={t("toolTape.dupBadge", { n: readCount })}
          >
            ×{readCount}
          </span>
        )}
        <span className="tool-tape-ago">{formatAgo(entry.at, now)}</span>
      </div>
      {expanded && entry.detail && <ToolCallDetailView detail={entry.detail} />}
    </li>
  );
}
