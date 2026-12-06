import { useEffect, useRef, useState } from "react";
import type {
  CliProfile,
  HistoryTurn,
  Job,
  JobDispatch,
  JobMdEvent,
  JobToolCall,
  ToolCallDetail,
} from "../global";
import { useT } from "../i18n/LocaleContext";
import { MarkdownPreview } from "../MarkdownPreview";
import {
  ToolCallDetailView,
  hasExpandableDetail,
  miniDiff,
} from "./ToolCallDetailView";

interface Props {
  job: Job;
  profiles: CliProfile[];
  projectRoot: string | null;
  onBack: () => void;
  onOpenFile?: (path: string) => void;
}

function kindIcon(kind: JobMdEvent["kind"]): string {
  switch (kind) {
    case "skill":
      return "🎯";
    case "agent":
      return "🤖";
    case "command":
      return "⌘";
  }
}

function statusIcon(status: string): string {
  switch (status) {
    case "running":
      return "●";
    case "queued":
      return "⏳";
    case "done":
    case "stopped":
      return "✓";
    case "error":
      return "✗";
    case "skipped":
      return "—";
    default:
      return "·";
  }
}

function displayStatus(status: string): string {
  return status === "stopped" ? "done" : status;
}

function formatTimestamp(iso: string): string {
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return iso;
  const d = new Date(ts);
  return d.toLocaleString();
}

export function JobDetail({ job, profiles, projectRoot, onBack, onOpenFile }: Props) {
  const t = useT();
  // REQUEST duplicates the dispatch instruction and is rarely re-read — start
  // collapsed so SKILLS/AGENTS/COMMANDS and ACTIVITY sit higher up.
  const [reqOpen, setReqOpen] = useState(false);
  const [exporting, setExporting] = useState(false);
  const profileLabel = (id: string) =>
    profiles.find((p) => p.id === id)?.label ?? id;
  // Resolve the transcript against the folder the job actually ran in, not the
  // folder currently open in the explorer. Otherwise clicking a job from
  // another project yields an empty detail (the session jsonl lives under a
  // path derived from the job's own cwd). Fall back to the open folder for
  // legacy jobs persisted before projectRoot was recorded.
  const lookupRoot = job.projectRoot ?? projectRoot;
  const totalEvents = job.dispatches.reduce(
    (n, d) => n + (d.mdEvents?.length ?? 0) + (d.toolCalls?.length ?? 0),
    0
  );

  // While a dispatch is live the transcript poll keeps appending content
  // below the fold. Stick the scroll position to the bottom so new turns
  // stay visible — but only while the user hasn't scrolled up to read
  // something (re-pins when they scroll back down).
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const pinnedRef = useRef(true);
  const isLive = job.dispatches.some(
    (d) => d.status === "running" || d.status === "queued"
  );

  useEffect(() => {
    pinnedRef.current = true;
  }, [job.id]);

  useEffect(() => {
    const el = bodyRef.current;
    if (!el || !isLive) return;
    // The programmatic snap below fires its own scroll event, which would
    // read as "at bottom" and re-pin while the user is mid wheel-up. Flag
    // snaps so onScroll ignores them, and treat any upward wheel as an
    // explicit unpin so the user wins immediately.
    let programmatic = false;
    const snap = () => {
      const target = el.scrollHeight - el.clientHeight;
      if (el.scrollTop >= target - 1) return;
      programmatic = true;
      el.scrollTop = target;
    };
    const onScroll = () => {
      if (programmatic) {
        programmatic = false;
        return;
      }
      pinnedRef.current =
        el.scrollHeight - el.scrollTop - el.clientHeight < 40;
    };
    const onWheel = (e: WheelEvent) => {
      if (e.deltaY < 0) pinnedRef.current = false;
    };
    el.addEventListener("scroll", onScroll);
    el.addEventListener("wheel", onWheel, { passive: true });
    const observer = new MutationObserver(() => {
      if (pinnedRef.current) snap();
    });
    observer.observe(el, {
      childList: true,
      subtree: true,
      characterData: true,
    });
    if (pinnedRef.current) snap();
    return () => {
      el.removeEventListener("scroll", onScroll);
      el.removeEventListener("wheel", onWheel);
      observer.disconnect();
    };
  }, [isLive, job.id]);

  const exportPpt = async () => {
    setExporting(true);
    try {
      const sections = [];
      for (const d of job.dispatches) {
        let turns: HistoryTurn[] = [];
        if (lookupRoot && d.sessionId) {
          try {
            const all = await window.api.historyReadSessionById(
              lookupRoot,
              d.sessionId
            );
            turns = pickAssistantResponse(all, d.instruction);
          } catch {
            // transcript may be gone; export the section as empty
          }
        }
        sections.push({
          heading: profileLabel(d.profileId),
          badge: displayStatus(d.status),
          body:
            buildExportBody(d, turns, t) ||
            t("jobDetail.exportPpt.noResponse"),
        });
      }
      await window.api.exportPpt({
        title: job.request.replace(/\s+/g, " ").slice(0, 120),
        subtitle: `${job.type} · ${formatTimestamp(job.createdAt)}${
          job.projectRoot ? ` · ${job.projectRoot}` : ""
        }`,
        sections,
        defaultFileName: `dripper-${job.createdAt.slice(0, 10)}-${job.type}.pptx`,
      });
    } catch (e) {
      alert(t("jobDetail.exportPpt.failed", { error: String(e) }));
    } finally {
      setExporting(false);
    }
  };

  return (
    <div className="job-detail">
      <header className="job-detail-head">
        <button
          className="job-detail-back"
          onClick={onBack}
          title={t("jobDetail.back")}
        >
          <i className="codicon codicon-arrow-left" />
          <span>{t("jobDetail.back")}</span>
        </button>
        <div className="job-detail-title">
          <span className="job-detail-type">{job.type}</span>
          <span className="job-detail-time">
            {formatTimestamp(job.createdAt)}
          </span>
        </div>
        <button
          className="job-detail-export"
          onClick={() => void exportPpt()}
          disabled={exporting}
          title={t("jobDetail.exportPpt")}
        >
          <i
            className={`codicon ${
              exporting
                ? "codicon-loading codicon-modifier-spin"
                : "codicon-desktop-download"
            }`}
          />
          <span>{t("jobDetail.exportPpt.short")}</span>
        </button>
      </header>

      <div className="job-detail-body" ref={bodyRef}>
        <section className="job-detail-section">
          <button
            type="button"
            className="job-detail-section-title job-detail-collapsible"
            onClick={() => setReqOpen((v) => !v)}
            aria-expanded={reqOpen}
          >
            <i
              className={`codicon ${
                reqOpen ? "codicon-chevron-down" : "codicon-chevron-right"
              }`}
            />
            {t("jobDetail.request")}
          </button>
          {reqOpen && <div className="job-detail-request">{job.request}</div>}
        </section>

        {job.router?.decision && (
          <section className="job-detail-section">
            <div className="job-detail-section-title">
              {t("jobDetail.router")}
            </div>
            <div className="job-detail-router-reason">
              "{job.router.decision.reason}"
            </div>
            <div className="job-detail-router-meta">
              {t("jobDetail.routerMeta", {
                mode: job.router.decision.mode,
                ms: job.router.ms,
              })}
            </div>
          </section>
        )}

        <section className="job-detail-section">
          <div className="job-detail-section-title">
            {t("jobDetail.dispatches")}
          </div>
          <div className="job-detail-dispatches">
            {job.dispatches.map((d) => (
              <DispatchBlock
                key={d.profileId}
                dispatch={d}
                profileLabel={profileLabel(d.profileId)}
                projectRoot={lookupRoot}
                onOpenFile={onOpenFile}
              />
            ))}
          </div>
        </section>

        {totalEvents === 0 && (
          <div className="job-detail-empty-events">
            {t("jobDetail.noEvents")}
          </div>
        )}
      </div>
    </div>
  );
}

function DispatchBlock({
  dispatch,
  profileLabel,
  projectRoot,
  onOpenFile,
}: {
  dispatch: JobDispatch;
  profileLabel: string;
  projectRoot: string | null;
  onOpenFile?: (path: string) => void;
}) {
  const t = useT();
  const [instrOpen, setInstrOpen] = useState(false);
  const list = dispatch.mdEvents ?? [];
  const toolCalls = dispatch.toolCalls ?? [];
  const responseTurns = useDispatchResponse(
    projectRoot,
    dispatch.sessionId ?? null,
    dispatch.instruction,
    dispatch.status
  );
  return (
    <div className={`job-detail-dispatch dispatch-${displayStatus(dispatch.status)}`}>
      <div className="job-detail-dispatch-head">
        <span className="job-detail-dispatch-icon">
          {statusIcon(dispatch.status)}
        </span>
        <span className="job-detail-dispatch-name">{profileLabel}</span>
        <span className="job-detail-dispatch-status">{displayStatus(dispatch.status)}</span>
        {list.length > 0 && (
          <span className="job-detail-dispatch-count">
            {t("jobDetail.eventsCount", { n: list.length })}
          </span>
        )}
        {toolCalls.length > 0 && (
          <span className="job-detail-dispatch-count">
            {t("jobDetail.toolCallsCount", { n: toolCalls.length })}
          </span>
        )}
      </div>
      {dispatch.instruction && (
        <div className="job-detail-instruction-wrap">
          <button
            type="button"
            className="job-detail-instruction-toggle"
            onClick={() => setInstrOpen((v) => !v)}
            aria-expanded={instrOpen}
          >
            <i
              className={`codicon ${
                instrOpen ? "codicon-chevron-down" : "codicon-chevron-right"
              }`}
            />
            {t("jobDetail.instruction")}
          </button>
          {instrOpen && (
            <div
              className="job-detail-dispatch-instruction"
              title={dispatch.instruction}
            >
              ↳ {dispatch.instruction}
            </div>
          )}
        </div>
      )}
      {list.length > 0 && (
        <>
          <div className="job-detail-subsection-title">
            {t("jobDetail.resources")}
          </div>
          <ol className="job-detail-event-list">
            {list.map((m, i) => (
              <li
                key={`${m.sessionId}:${m.path ?? m.name}:${i}`}
                className={`job-detail-event job-md-${m.kind}`}
              >
                <span className="job-detail-event-idx">{i + 1}.</span>
                <span className="job-detail-event-kind-icon">
                  {kindIcon(m.kind)}
                </span>
                {onOpenFile && m.path ? (
                  <button
                    type="button"
                    className="job-detail-event-name"
                    onClick={() => onOpenFile(m.path!)}
                    title={m.path}
                  >
                    {m.name}
                  </button>
                ) : (
                  <span
                    className="job-detail-event-name"
                    title={m.path ?? m.name}
                  >
                    {m.name}
                  </span>
                )}
                <span className="job-detail-event-kind">
                  {t(`activeMd.kind.${m.kind}`)}
                </span>
              </li>
            ))}
          </ol>
        </>
      )}
      <DispatchActivity
        toolCalls={toolCalls}
        responseTurns={responseTurns}
        onOpenFile={onOpenFile}
      />
    </div>
  );
}

type TimelineItem =
  | { kind: "text"; key: string; at: number; seq: number; text: string }
  | {
      kind: "tool";
      key: string;
      at: number;
      seq: number;
      idx: number;
      call: JobToolCall;
      displaySummary: string;
    };

function buildTimeline(
  toolCalls: JobToolCall[],
  responseState: ResponseState
): TimelineItem[] {
  const displays = annotateTaskCalls(toolCalls);
  const turns = responseState.kind === "ready" ? responseState.turns : [];

  // Cursor transcript lines carry no timestamps, so text turns parse to
  // at=0 while tool calls got stamped with harness *parse* time — sorting
  // by time would dump every tool call below the whole response. Derive a
  // sequence index from transcript order instead: each picked turn owns one
  // slot, and the k-th non-subagent tool call maps to the turn containing
  // the k-th tool_use. Subagent calls inherit the slot of the main-session
  // call that spawned them.
  const toolSlots: number[] = [];
  turns.forEach((turn, ti) => {
    for (let k = 0; k < (turn.toolCalls?.length ?? 0); k++) toolSlots.push(ti);
  });

  const items: TimelineItem[] = [];
  let slot = 0;
  let lastSlot = 0;
  toolCalls.forEach((c, i) => {
    let seq: number;
    if (c.subagent) {
      seq = lastSlot;
    } else {
      seq = slot < toolSlots.length ? toolSlots[slot++] : turns.length;
      lastSlot = seq;
    }
    items.push({
      kind: "tool",
      key: `tool-${c.sessionId}:${c.at}:${i}`,
      at: Date.parse(c.at) || 0,
      seq,
      idx: i + 1,
      call: c,
      displaySummary: displays[i],
    });
  });
  turns.forEach((turn, ti) => {
    if (!turn.text) return;
    items.push({
      kind: "text",
      key: `text-${turn.at}:${ti}`,
      at: Date.parse(turn.at) || 0,
      seq: ti,
      text: turn.text,
    });
  });
  // Claude lines all carry timestamps — order by time. If any item lacks
  // one (cursor), fall back to the transcript-derived sequence. Tie-break:
  // text first, since the model narrates before calling a tool in the same
  // frame. Array.prototype.sort is stable, so equal keys keep list order.
  const haveAts = items.every((it) => it.at > 0);
  items.sort((a, b) => {
    const d = haveAts ? a.at - b.at : a.seq - b.seq;
    if (d !== 0) return d;
    if (a.kind === b.kind) return 0;
    return a.kind === "text" ? -1 : 1;
  });
  return items;
}

// Mirror the on-screen detail as markdown for the PPT export: the Used
// resources list, then the full activity timeline — response text, every
// tool call, and the expanded edit/bash/write bodies.
function buildExportBody(
  dispatch: JobDispatch,
  turns: HistoryTurn[],
  t: (key: string, args?: Record<string, string | number>) => string
): string {
  const parts: string[] = [];
  const mdEvents = dispatch.mdEvents ?? [];
  if (mdEvents.length > 0) {
    parts.push(`### ${t("jobDetail.resources")}`);
    mdEvents.forEach((m, i) => {
      parts.push(
        `${i + 1}. ${kindIcon(m.kind)} ${m.name} (${t(
          `activeMd.kind.${m.kind}`
        )})`
      );
    });
  }
  const items = buildTimeline(dispatch.toolCalls ?? [], {
    kind: "ready",
    turns,
  });
  if (items.length > 0) {
    if (parts.length > 0) parts.push("");
    parts.push(`### ${t("jobDetail.activity")}`);
    for (const it of items) {
      if (it.kind === "text") {
        parts.push("", it.text);
        continue;
      }
      const subagent = it.call.subagent ? `🤖 ${it.call.subagent.type} · ` : "";
      parts.push("", `${it.idx}. ${subagent}${it.call.name} — ${it.displaySummary}`);
      const detail = toolDetailBlock(it.call.detail);
      if (detail) parts.push(detail);
    }
  }
  return parts.join("\n").trim();
}

function toolDetailBlock(detail?: ToolCallDetail): string | null {
  if (!detail) return null;
  if (detail.kind === "edit") {
    const rows = miniDiff(detail.oldText, detail.newText).map(
      (r) => `${r.kind === "add" ? "+" : r.kind === "del" ? "-" : " "} ${r.text}`
    );
    return ["```", ...rows, "```"].join("\n");
  }
  if (detail.kind === "bash") return ["```", detail.command, "```"].join("\n");
  if (detail.kind === "write") return ["```", detail.content, "```"].join("\n");
  return null;
}

function DispatchActivity({
  toolCalls,
  responseTurns,
  onOpenFile,
}: {
  toolCalls: JobToolCall[];
  responseTurns: ResponseState;
  onOpenFile?: (path: string) => void;
}) {
  const t = useT();
  const items = buildTimeline(toolCalls, responseTurns);
  const showLoading =
    responseTurns.kind === "loading" && toolCalls.length === 0;
  const showEmptyNote =
    responseTurns.kind === "empty" && toolCalls.length === 0;
  if (items.length === 0 && !showLoading && !showEmptyNote) return null;
  return (
    <>
      <div className="job-detail-subsection-title">
        {t("jobDetail.activity")}
      </div>
      <div className="job-detail-activity">
        {items.map((it) =>
          it.kind === "text" ? (
            <div key={it.key} className="job-detail-response-bubble">
              <MarkdownPreview content={it.text} />
            </div>
          ) : (
            <ToolCallRow
              key={it.key}
              idx={it.idx}
              call={it.call}
              displaySummary={it.displaySummary}
              onOpenFile={onOpenFile}
            />
          )
        )}
        {showLoading && (
          <div className="job-detail-response-loading">
            {t("jobDetail.responseLoading")}
          </div>
        )}
        {showEmptyNote && (
          <div className="job-detail-response-empty">
            {t("jobDetail.responseEmpty")}
          </div>
        )}
      </div>
    </>
  );
}

type ResponseState =
  | { kind: "skip" }
  | { kind: "loading" }
  | { kind: "empty" }
  | { kind: "ready"; turns: HistoryTurn[] };

function normalizeForMatch(s: string): string {
  return s.replace(/\s+/g, " ").trim();
}

function useDispatchResponse(
  projectRoot: string | null,
  sessionId: string | null,
  instruction: string,
  status: string
): ResponseState {
  const [state, setState] = useState<ResponseState>({ kind: "skip" });
  const [tick, setTick] = useState(0);
  const wasLiveRef = useRef(false);

  const isLive = status === "running" || status === "queued";

  // Drop a retained "ready" transcript when the viewed dispatch identity
  // changes (DispatchBlock is keyed by profileId, so the instance is reused
  // across jobs that dispatch to the same CLI) or when an idle dispatch
  // re-enters a live run. Without this, the live-poll guard below keeps the
  // previous run's answer on screen until the fresh turn is flushed and
  // matched. Must run before the data-read effect so that effect sees a
  // non-"ready" prev and shows loading instead of the stale turns.
  const idRef = useRef<string | null>(null);
  const prevLiveRef = useRef(isLive);
  useEffect(() => {
    const identity = `${sessionId ?? ""}|${instruction}`;
    const idChanged = idRef.current !== null && idRef.current !== identity;
    const freshRun = isLive && !prevLiveRef.current;
    idRef.current = identity;
    prevLiveRef.current = isLive;
    if (idChanged || freshRun) {
      setState(sessionId ? { kind: "loading" } : { kind: "skip" });
    }
  }, [sessionId, instruction, isLive]);

  // While the dispatch is live, poll the transcript so newly written turns
  // appear without re-selecting the job. When it settles, the harness may
  // still flush the final turn after flipping status, so do one delayed
  // re-read — but only if we were actually live (don't re-read finished jobs
  // opened from history).
  useEffect(() => {
    if (isLive) {
      wasLiveRef.current = true;
      const id = setInterval(() => setTick((n) => n + 1), 1500);
      return () => clearInterval(id);
    }
    if (!wasLiveRef.current) return;
    wasLiveRef.current = false;
    const id = setTimeout(() => setTick((n) => n + 1), 1200);
    return () => clearTimeout(id);
  }, [isLive]);

  useEffect(() => {
    if (!projectRoot || !sessionId) {
      setState({ kind: "skip" });
      return;
    }
    let cancelled = false;
    // Only flash "loading" on the first read; keep the visible turns during
    // poll refreshes so the panel doesn't blank out every cycle.
    setState((prev) => (prev.kind === "ready" ? prev : { kind: "loading" }));
    window.api
      .historyReadSessionById(projectRoot, sessionId)
      .then((turns) => {
        if (cancelled) return;
        const picked = pickAssistantResponse(turns, instruction);
        if (picked.length === 0) {
          setState((prev) => (prev.kind === "ready" ? prev : { kind: "empty" }));
        } else {
          setState({ kind: "ready", turns: picked });
        }
      })
      .catch(() => {
        if (!cancelled)
          setState((prev) => (prev.kind === "ready" ? prev : { kind: "empty" }));
      });
    return () => {
      cancelled = true;
    };
  }, [projectRoot, sessionId, instruction, status, tick]);

  return state;
}

function pickAssistantResponse(
  turns: HistoryTurn[],
  instruction: string
): HistoryTurn[] {
  const wanted = normalizeForMatch(instruction);
  let startIdx = -1;
  if (wanted) {
    const prefix = wanted.slice(0, 200);
    // Scan from the end: a re-run appends the same instruction again, so the
    // session can hold the prompt more than once. Pick the LAST occurrence so
    // the panel follows the most recent run rather than replaying the prior
    // run's answer. With a single occurrence (the history case) last == first.
    for (let i = turns.length - 1; i >= 0; i--) {
      const turn = turns[i];
      if (turn.role !== "user") continue;
      const t = normalizeForMatch(turn.text);
      if (t === wanted || t.startsWith(prefix)) {
        startIdx = i;
        break;
      }
    }
  }
  if (startIdx < 0) {
    // No matching user turn. Claude reuses one sessionId for a whole terminal
    // conversation, so a session can hold turns from several jobs. Only fall
    // back to the session tail when there's a single user turn — then it
    // unambiguously belongs to this dispatch. With multiple user turns the
    // tail is some *other* job's answer; show nothing (the freshly-created
    // job's own turn just isn't flushed/matchable yet) rather than leaking it.
    const userTurns = turns.filter((tn) => tn.role === "user").length;
    if (userTurns > 1) return [];
    const out: HistoryTurn[] = [];
    for (let i = turns.length - 1; i >= 0; i--) {
      const turn = turns[i];
      if (turn.role === "user") break;
      if (turn.role === "assistant") out.unshift(turn);
    }
    return out;
  }
  const out: HistoryTurn[] = [];
  for (let i = startIdx + 1; i < turns.length; i++) {
    const turn = turns[i];
    if (turn.role === "user") break;
    if (turn.role === "assistant") out.push(turn);
  }
  return out;
}

function pathFromSummary(summary: string): string | null {
  if (!summary) return null;
  const m = summary.match(/^(?:Read|Edit|Write|Create|Glob|Grep)\s+(\S+)/);
  if (m) return m[1];
  return null;
}

// TaskCreate's input has the subject but not the assigned taskId (that lives
// in the tool_result, which we don't parse). TaskUpdate's input has the real
// taskId but no subject. Within one dispatch, infer the mapping by:
//   1. Take min observed taskId from TaskUpdate calls as the anchor for the
//      first TaskCreate in chronological order.
//   2. Assign sequential IDs to the rest.
//   3. Validate: the set of TaskUpdate taskIds must fit inside the inferred
//      range. If not, the dispatch is updating tasks from a prior session
//      and we cannot map reliably — fall back to id-only display.
function annotateTaskCalls(toolCalls: JobToolCall[]): string[] {
  const out = toolCalls.map((c) => c.summary);
  const updates: { i: number; taskId: string; status?: string }[] = [];
  const createIndices: number[] = [];
  for (let i = 0; i < toolCalls.length; i++) {
    const d = toolCalls[i].detail;
    if (d?.kind === "task_update") {
      updates.push({ i, taskId: d.taskId, status: d.status });
    } else if (d?.kind === "task_create") {
      createIndices.push(i);
    }
  }
  if (createIndices.length === 0 && updates.length === 0) return out;

  let anchor: number | null = null;
  if (updates.length > 0) {
    const nums = updates
      .map((u) => Number.parseInt(u.taskId, 10))
      .filter((n) => Number.isFinite(n));
    if (nums.length > 0) anchor = Math.min(...nums);
  }
  if (anchor === null) anchor = 1;

  const subjectById = new Map<number, string>();
  const inferredIds: number[] = [];
  createIndices.forEach((ci, k) => {
    const id = (anchor as number) + k;
    inferredIds.push(id);
    const d = toolCalls[ci].detail;
    if (d?.kind === "task_create") subjectById.set(id, d.subject);
  });

  const updateIdsOk = updates.every((u) => {
    const n = Number.parseInt(u.taskId, 10);
    if (!Number.isFinite(n)) return false;
    if (createIndices.length === 0) return true;
    return (
      n >= (anchor as number) &&
      n < (anchor as number) + createIndices.length
    );
  });

  createIndices.forEach((ci, k) => {
    const d = toolCalls[ci].detail;
    if (d?.kind !== "task_create") return;
    out[ci] = `#${inferredIds[k]} ${d.subject}`;
  });

  for (const u of updates) {
    const status = u.status ? ` → ${u.status}` : "";
    if (updateIdsOk && createIndices.length > 0) {
      const n = Number.parseInt(u.taskId, 10);
      const subject = subjectById.get(n);
      out[u.i] = subject
        ? `#${u.taskId} ${subject}${status}`
        : `#${u.taskId}${status}`;
    } else {
      out[u.i] = `#${u.taskId}${status}`;
    }
  }
  return out;
}

function ToolCallRow({
  idx,
  call,
  displaySummary,
  onOpenFile,
}: {
  idx: number;
  call: JobToolCall;
  displaySummary: string;
  onOpenFile?: (path: string) => void;
}) {
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  const path = pathFromSummary(call.summary);
  const hasDetail = hasExpandableDetail(call.detail);
  return (
    <div className="job-detail-toolcall">
      <div className="job-detail-toolcall-row">
        <span className="job-detail-event-idx">{idx}.</span>
        {hasDetail ? (
          <button
            type="button"
            className="job-detail-toolcall-chevron"
            onClick={() => setExpanded((v) => !v)}
            title={t(
              expanded ? "jobDetail.toolCallHide" : "jobDetail.toolCallShow"
            )}
            aria-expanded={expanded}
          >
            <i
              className={`codicon ${
                expanded ? "codicon-chevron-down" : "codicon-chevron-right"
              }`}
            />
          </button>
        ) : (
          <span className="job-detail-toolcall-chevron placeholder" />
        )}
        {call.subagent && (
          <span
            className="job-detail-toolcall-subagent"
            title={t("toolTape.viaSubagent", { type: call.subagent.type })}
          >
            🤖 {call.subagent.type}
          </span>
        )}
        <span className="job-detail-toolcall-name">{call.name}</span>
        {path && onOpenFile ? (
          <button
            type="button"
            className="job-detail-toolcall-summary mono"
            onClick={() => onOpenFile(path)}
            title={displaySummary}
          >
            {displaySummary}
          </button>
        ) : (
          <span
            className="job-detail-toolcall-summary mono"
            title={displaySummary}
          >
            {displaySummary}
          </span>
        )}
      </div>
      {expanded && call.detail && (
        <ToolCallDetailView detail={call.detail} />
      )}
    </div>
  );
}
