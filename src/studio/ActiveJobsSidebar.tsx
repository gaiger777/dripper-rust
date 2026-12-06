import { useEffect, useRef, useState } from "react";
import type {
  CliProfile,
  DispatchStatus,
  Job,
  JobDispatch,
  JobMdEvent,
} from "../global";
import { useT } from "../i18n/LocaleContext";
import { useSettings } from "../SettingsContext";

// Jobs from other folders can't render their detail against the open folder's
// transcript dir without their own projectRoot, and the list mixes projects
// confusingly — default to the open folder, with a toggle to see everything.
// Legacy jobs lacking projectRoot stay visible regardless (can't be scoped).
// Shared by the sidebar list and the Pulse widgets so both honor one toggle.
export function scopeJobsByFolder(
  jobs: Job[],
  projectRoot: string | null,
  showAllFolders: boolean
): Job[] {
  if (showAllFolders || !projectRoot) return jobs;
  return jobs.filter((j) => !j.projectRoot || j.projectRoot === projectRoot);
}

export function otherFolderJobCount(
  jobs: Job[],
  projectRoot: string | null
): number {
  return projectRoot
    ? jobs.filter((j) => j.projectRoot && j.projectRoot !== projectRoot).length
    : 0;
}

interface Props {
  jobs: Job[];
  profiles: CliProfile[];
  projectRoot: string | null;
  selectedJobId: string | null;
  showAllFolders: boolean;
  onShowAllFoldersChange: (v: boolean) => void;
  onSelectJob: (id: string | null) => void;
  onClear: () => void;
  onDelete: (id: string) => void;
  onDeleteMany: (ids: string[]) => void;
  onUpdateDispatch: (
    jobId: string,
    profileId: string,
    patch: Partial<JobDispatch>
  ) => Promise<void>;
  onOpenFile?: (path: string) => void;
}

// Job-level rollup. Strict 2-state: a job is `active` while any of its
// dispatches is `running`, otherwise `inactive`. The previous live/idle
// split relied on PTY heuristics that flickered (long thinking phases
// looked idle, ambient TUI repaints looked live) and stranded rows in
// IDLE forever when a session died before turn_ended fired — both classes
// of bug fold away once we trust the storage state.
type EffectiveStatus = "active" | "inactive";

const STATUS_META: Record<
  EffectiveStatus,
  { codicon: string; labelKey: string; tipKey: string }
> = {
  active: {
    codicon: "circle-filled",
    labelKey: "activeJobs.status.active",
    tipKey: "activeJobs.status.tooltip.active",
  },
  inactive: {
    codicon: "check",
    labelKey: "activeJobs.status.inactive",
    tipKey: "activeJobs.status.tooltip.inactive",
  },
};

const MD_INLINE_LIMIT = 3;

function useFormatAgo(): (iso: string) => string {
  const t = useT();
  return (iso: string) => {
    const ts = Date.parse(iso);
    if (!Number.isFinite(ts)) return "";
    const sec = Math.max(0, Math.floor((Date.now() - ts) / 1000));
    if (sec < 60) return t("time.secAgo", { n: sec });
    const m = Math.floor(sec / 60);
    if (m < 60) return t("time.minAgo", { n: m });
    const h = Math.floor(m / 60);
    if (h < 24) return t("time.hourAgo", { n: h });
    return t("time.dayAgo", { n: Math.floor(h / 24) });
  };
}

function folderName(p: string | null | undefined): string {
  if (!p) return "";
  const parts = p.replace(/\/+$/, "").split("/");
  return parts[parts.length - 1] || p;
}

function effectiveStatus(j: Job): EffectiveStatus {
  return j.dispatches.some((d) => {
    // A settled dispatch is never active. A genuinely working subagent
    // revives its parent to "running" (see reviveDispatch in maestro.ts), so
    // a done/stopped parent carrying a "running" child is always an orphaned
    // record — e.g. a session cut off at its limit — not live work. Without
    // this guard that stale child pins the row ACTIVE forever.
    if (d.status === "done" || d.status === "stopped") return false;
    return (
      d.status === "running" ||
      (d.subagents ?? []).some((s) => s.status === "running")
    );
  })
    ? "active"
    : "inactive";
}

// Collapse stopped→done for display so the dot/label show the same color
// for naturally-completed and externally-stopped dispatches. Stop is just
// "done by Ctrl-C" from the user's POV.
function displayDispatchStatus(s: DispatchStatus): DispatchStatus {
  return s === "stopped" ? "done" : s;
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

export function ActiveJobsSidebar({
  jobs,
  profiles,
  projectRoot,
  selectedJobId,
  showAllFolders,
  onShowAllFoldersChange,
  onSelectJob,
  onClear,
  onDelete,
  onDeleteMany,
  onUpdateDispatch,
  onOpenFile,
}: Props) {
  const t = useT();
  const formatAgo = useFormatAgo();
  const [selectMode, setSelectMode] = useState(false);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [settingsOpen, setSettingsOpen] = useState(false);
  const { settings, update: updateSettings } = useSettings();

  const settingsWrapRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!settingsOpen) return;
    const onDocPointer = (e: MouseEvent) => {
      if (!settingsWrapRef.current?.contains(e.target as Node)) {
        setSettingsOpen(false);
      }
    };
    document.addEventListener("mousedown", onDocPointer);
    return () => document.removeEventListener("mousedown", onDocPointer);
  }, [settingsOpen]);
  const profileLabel = (id: string) =>
    profiles.find((p) => p.id === id)?.label ?? id;

  const otherFolderCount = otherFolderJobCount(jobs, projectRoot);
  // Each segment shows its own HISTORY count (active + inactive jobs):
  // current = jobs in the open folder, all = jobs across every folder.
  const currentFolderCount = scopeJobsByFolder(jobs, projectRoot, false).length;
  const allFoldersCount = jobs.length;
  const visible = scopeJobsByFolder(jobs, projectRoot, showAllFolders);

  const sorted = [...visible].sort(
    (a, b) => Date.parse(b.createdAt) - Date.parse(a.createdAt)
  );

  const exitSelect = () => {
    setSelectMode(false);
    setPicked(new Set());
  };

  const togglePick = (id: string) => {
    setPicked((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const allPicked = sorted.length > 0 && picked.size === sorted.length;
  const toggleAll = () => {
    setPicked(allPicked ? new Set() : new Set(sorted.map((j) => j.id)));
  };

  const deletePicked = () => {
    if (picked.size === 0) return;
    if (confirm(t("activeJobs.deleteSelectedConfirm", { n: picked.size }))) {
      onDeleteMany([...picked]);
      exitSelect();
    }
  };

  const onStop = async (job: Job, profileId: string) => {
    window.dispatchEvent(
      new CustomEvent("dripper:focus-terminal", {
        detail: { target: profileId },
      })
    );
    window.dispatchEvent(
      new CustomEvent("dripper:send-to-terminal", {
        detail: { target: profileId, text: "\x03" },
      })
    );
    // Stop is unconditional. A manual Ctrl-C kills the process before the
    // harness emits the subagents' "done" events, so any still-"running"
    // child would otherwise keep effectiveStatus() pinned to "active". Sweep
    // them to done here — only the explicit stop button forces this, so a
    // turn that's merely parked on a question stays as-is.
    const d = job.dispatches.find((x) => x.profileId === profileId);
    const endedAt = new Date().toISOString();
    const patch: Partial<JobDispatch> = { status: "stopped", endedAt };
    if (d?.subagents?.length) {
      patch.subagents = d.subagents.map((s) =>
        s.status === "running"
          ? { ...s, status: "done" as const, endedAt: s.endedAt ?? endedAt }
          : s
      );
    }
    await onUpdateDispatch(job.id, profileId, patch);
    // Sequential: promote next queued so the chain doesn't stall
    if (
      job.mode === "sequential" ||
      job.router?.decision?.mode === "sequential"
    ) {
      const idx = job.dispatches.findIndex((d) => d.profileId === profileId);
      const next = job.dispatches
        .slice(idx + 1)
        .find((d) => d.status === "queued");
      if (next) {
        await onUpdateDispatch(job.id, next.profileId, {
          status: "running",
          startedAt: new Date().toISOString(),
        });
        sendToTerminal(next.profileId, next.instruction);
      }
    }
  };

  const onRunNext = async (job: Job, profileId: string) => {
    const d = job.dispatches.find((x) => x.profileId === profileId);
    if (!d || d.status !== "queued") return;
    await onUpdateDispatch(job.id, profileId, {
      status: "running",
      startedAt: new Date().toISOString(),
    });
    sendToTerminal(profileId, d.instruction);
  };

  return (
    <div className="active-jobs-sidebar">
      <div className="sidebar-header">
        <span>{t("activeJobs.title")}</span>
        <div className="sidebar-header-actions">
          {selectMode ? (
            <>
              <button
                className="sidebar-action danger"
                onClick={deletePicked}
                disabled={picked.size === 0}
                title={t("activeJobs.deleteSelected", { n: picked.size })}
              >
                {t("activeJobs.deleteSelected", { n: picked.size })}
              </button>
              <button className="sidebar-action" onClick={exitSelect}>
                {t("activeJobs.selectCancel")}
              </button>
            </>
          ) : (
            <>
              {sorted.length > 0 && (
                <>
                  <button
                    className="sidebar-action"
                    onClick={() => setSelectMode(true)}
                    title={t("activeJobs.selectTip")}
                  >
                    {t("activeJobs.select")}
                  </button>
                  <button
                    className="sidebar-action"
                    onClick={() => {
                      if (confirm(t("activeJobs.clearConfirm"))) onClear();
                    }}
                    title={t("activeJobs.clearTip")}
                  >
                    {t("activeJobs.clear")}
                  </button>
                </>
              )}
              <div className="active-jobs-settings-wrap" ref={settingsWrapRef}>
                <button
                  className={`sidebar-action icon${settingsOpen ? " active" : ""}`}
                  onClick={() => setSettingsOpen((v) => !v)}
                  title={t("activeJobs.settings.title")}
                  aria-label={t("activeJobs.settings.title")}
                  aria-expanded={settingsOpen}
                >
                  <i className="codicon codicon-gear" />
                </button>
                {settingsOpen && (
                  <div className="active-jobs-settings-popover" role="dialog">
                    <SettingNumberRow
                      label={t("activeJobs.settings.maxJobs")}
                      value={settings.maxJobs}
                      min={10}
                      max={1000}
                      step={10}
                      onCommit={(n) => updateSettings({ maxJobs: n })}
                      onEnter={() => setSettingsOpen(false)}
                    />
                    <p className="active-jobs-settings-hint">
                      {t("activeJobs.settings.maxJobsHint")}
                    </p>
                    <div className="active-jobs-settings-section">
                      {t("activeJobs.settings.pulseSection")}
                    </div>
                    <SettingNumberRow
                      label={t("activeJobs.settings.pulseWindow")}
                      value={settings.pulseWindowMin}
                      min={5}
                      max={180}
                      step={5}
                      onCommit={(n) => updateSettings({ pulseWindowMin: n })}
                      onEnter={() => setSettingsOpen(false)}
                    />
                    <p className="active-jobs-settings-hint">
                      {t("activeJobs.settings.pulseWindowHint")}
                    </p>
                    <SettingNumberRow
                      label={t("activeJobs.settings.tapeMax")}
                      value={settings.tapeMax}
                      min={5}
                      max={200}
                      step={5}
                      onCommit={(n) => updateSettings({ tapeMax: n })}
                      onEnter={() => setSettingsOpen(false)}
                    />
                    <SettingNumberRow
                      label={t("activeJobs.settings.historyMax")}
                      value={settings.historyMax}
                      min={50}
                      max={2000}
                      step={50}
                      onCommit={(n) => updateSettings({ historyMax: n })}
                      onEnter={() => setSettingsOpen(false)}
                    />
                    <SettingNumberRow
                      label={t("activeJobs.settings.skillsMax")}
                      value={settings.skillsMax}
                      min={5}
                      max={200}
                      step={5}
                      onCommit={(n) => updateSettings({ skillsMax: n })}
                      onEnter={() => setSettingsOpen(false)}
                    />
                  </div>
                )}
              </div>
            </>
          )}
        </div>
      </div>

      {otherFolderCount > 0 && (
        <div
          className="active-jobs-folder-toggle"
          role="radiogroup"
          aria-label={t("activeJobs.folder.current")}
        >
          <button
            type="button"
            className={`folder-seg${showAllFolders ? "" : " active"}`}
            role="radio"
            aria-checked={!showAllFolders}
            onClick={() => onShowAllFoldersChange(false)}
            title={t("activeJobs.folder.currentTip")}
          >
            <i className="codicon codicon-filter" />
            {t("activeJobs.folder.current", { n: currentFolderCount })}
          </button>
          <button
            type="button"
            className={`folder-seg${showAllFolders ? " active" : ""}`}
            role="radio"
            aria-checked={showAllFolders}
            onClick={() => onShowAllFoldersChange(true)}
            title={t("activeJobs.folder.allTip", { n: otherFolderCount })}
          >
            <i className="codicon codicon-list-flat" />
            {t("activeJobs.folder.all", { n: allFoldersCount })}
          </button>
        </div>
      )}

      {sorted.length === 0 && (
        <div className="empty active-jobs-empty">
          {t("activeJobs.empty.line1")}<br />
          {t("activeJobs.empty.line2")}
        </div>
      )}

      <div className="active-jobs-list">
        {sorted.length > 0 && (
          <div className="active-jobs-section">
            <div className="active-jobs-section-title">
              {selectMode ? (
                <label className="job-select-all">
                  <input
                    type="checkbox"
                    checked={allPicked}
                    onChange={toggleAll}
                  />
                  {t("activeJobs.selectAll")}
                </label>
              ) : (
                t("activeJobs.history")
              )}
            </div>
            {sorted.map((j) => (
              <JobRow
                key={j.id}
                job={j}
                profileLabel={profileLabel}
                formatAgo={formatAgo}
                folderBadge={showAllFolders ? folderName(j.projectRoot) : ""}
                selected={selectedJobId === j.id}
                status={effectiveStatus(j)}
                selectMode={selectMode}
                picked={picked.has(j.id)}
                onTogglePick={() => togglePick(j.id)}
                onSelect={() => onSelectJob(j.id)}
                onDelete={() => onDelete(j.id)}
                onStop={(profileId) => void onStop(j, profileId)}
                onRunNext={(profileId) => void onRunNext(j, profileId)}
                onOpenFile={onOpenFile}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function JobRow({
  job,
  profileLabel,
  formatAgo,
  folderBadge,
  selected,
  status,
  selectMode,
  picked,
  onTogglePick,
  onSelect,
  onDelete,
  onStop,
  onRunNext,
  onOpenFile,
}: {
  job: Job;
  profileLabel: (id: string) => string;
  formatAgo: (iso: string) => string;
  folderBadge: string;
  selected: boolean;
  status: EffectiveStatus;
  selectMode: boolean;
  picked: boolean;
  onTogglePick: () => void;
  onSelect: () => void;
  onDelete: () => void;
  onStop: (profileId: string) => void;
  onRunNext: (profileId: string) => void;
  onOpenFile?: (path: string) => void;
}) {
  const t = useT();
  const meta = STATUS_META[status];
  return (
    <div
      className={`job-row job-row-${status}${selected ? " selected" : ""}${selectMode && picked ? " picked" : ""}`}
      onClick={selectMode ? onTogglePick : onSelect}
    >
      <div className="job-row-head">
        {selectMode && (
          <input
            type="checkbox"
            className="job-row-check"
            checked={picked}
            onChange={onTogglePick}
            onClick={(e) => e.stopPropagation()}
          />
        )}
        <span
          className={`job-status-pill job-status-pill-${status}`}
          title={t(meta.tipKey)}
        >
          <i className={`codicon codicon-${meta.codicon}`} />
          <span className="job-status-pill-label">{t(meta.labelKey)}</span>
        </span>
        <span className="job-row-type">{job.type}</span>
        {folderBadge && (
          <span className="job-row-folder" title={job.projectRoot}>
            <i className="codicon codicon-folder" />
            {folderBadge}
          </span>
        )}
        <span className="job-row-time">{formatAgo(job.createdAt)}</span>
        {!selectMode && (
          <button
            className="job-row-delete"
            onClick={(e) => {
              e.stopPropagation();
              if (confirm(t("activeJobs.deleteConfirm"))) onDelete();
            }}
            title={t("activeJobs.delete")}
            aria-label={t("activeJobs.deleteAria")}
          >
            ×
          </button>
        )}
      </div>
      <div className="job-row-request" title={job.request}>
        {truncate(job.request, 80)}
      </div>
      <div className="job-row-dispatches">
        {job.dispatches.map((d) => (
          <DispatchLine
            key={d.profileId}
            dispatch={d}
            label={profileLabel(d.profileId)}
            onReplay={() => sendToTerminal(d.profileId, d.instruction)}
            onStop={() => onStop(d.profileId)}
            onRunNext={() => onRunNext(d.profileId)}
            onOpenFile={onOpenFile}
          />
        ))}
      </div>
    </div>
  );
}

function DispatchLine({
  dispatch,
  label,
  onReplay,
  onStop,
  onRunNext,
  onOpenFile,
}: {
  dispatch: JobDispatch;
  label: string;
  onReplay: () => void;
  onStop: () => void;
  onRunNext: () => void;
  onOpenFile?: (path: string) => void;
}) {
  const t = useT();
  const mds = dispatch.mdEvents ?? [];
  const subs = dispatch.subagents ?? [];
  const tail = mds.slice(-MD_INLINE_LIMIT);
  const overflow = mds.length - tail.length;
  const isRunning = dispatch.status === "running";
  const isQueued = dispatch.status === "queued";
  const visual = displayDispatchStatus(dispatch.status);
  const stopClick = (e: React.MouseEvent) => {
    e.stopPropagation();
    onStop();
  };
  const replayClick = (e: React.MouseEvent) => {
    e.stopPropagation();
    onReplay();
  };
  const runClick = (e: React.MouseEvent) => {
    e.stopPropagation();
    onRunNext();
  };

  return (
    <>
    <div className={`job-row-dispatch dispatch-${visual}`}>
      <span className="dispatch-line-label">
        <span className={`dispatch-dot dispatch-dot-${visual}`} />
        {label}
      </span>
      {!isRunning && (
        <span className="dispatch-line-status">
          {t(`activeJobs.dispatchStatus.${visual}`)}
        </span>
      )}
      {mds.length > 0 ? (
        <span className="dispatch-mds">
          {tail.map((m, i) => {
            const builtIn = !m.path;
            return onOpenFile && m.path ? (
              <button
                key={`${m.kind}:${m.name}:${i}`}
                type="button"
                className={`dispatch-md dispatch-md-${m.kind}${builtIn ? " dispatch-md-builtin" : ""}`}
                onClick={(e) => {
                  e.stopPropagation();
                  onOpenFile(m.path!);
                }}
                title={m.path ?? m.name}
              >
                <span className="dispatch-md-icon">{kindIcon(m.kind)}</span>
                <span className="dispatch-md-name">{m.name}</span>
              </button>
            ) : (
              <span
                key={`${m.kind}:${m.name}:${i}`}
                className={`dispatch-md dispatch-md-${m.kind}${builtIn ? " dispatch-md-builtin" : ""}`}
                title={m.path ?? m.name}
              >
                <span className="dispatch-md-icon">{kindIcon(m.kind)}</span>
                <span className="dispatch-md-name">{m.name}</span>
              </span>
            );
          })}
          {overflow > 0 && (
            <span
              className="dispatch-md-overflow"
              title={t("activeJobs.mdMore", { n: overflow })}
            >
              +{overflow}
            </span>
          )}
        </span>
      ) : isRunning ? (
        <span className="dispatch-mds-empty">
          {t("activeJobs.mdsEmpty")}
        </span>
      ) : null}
      {dispatch.usage &&
        (dispatch.usage.inputTokens > 0 || dispatch.usage.outputTokens > 0) && (
          <span
            className="dispatch-usage"
            title={t("activeJobs.usage.tooltip", {
              inT: dispatch.usage.inputTokens,
              outT: dispatch.usage.outputTokens,
              cc: dispatch.usage.cacheCreateTokens,
              cr: dispatch.usage.cacheReadTokens,
              model: dispatch.usage.model ?? "—",
            })}
          >
            ↑{compactTokens(dispatch.usage.inputTokens)}
            <span className="dispatch-usage-sep">·</span>
            ↓{compactTokens(dispatch.usage.outputTokens)}
          </span>
        )}
      <span className="dispatch-actions">
        {isRunning && (
          <button
            className="dispatch-action dispatch-action-stop"
            onClick={stopClick}
            title={t("activeJobs.action.stop")}
            aria-label={t("activeJobs.action.stopAria")}
          >
            ⏹
          </button>
        )}
        {isQueued && (
          <button
            className="dispatch-action"
            onClick={runClick}
            title={t("activeJobs.action.runNow")}
            aria-label={t("activeJobs.action.runNowAria")}
          >
            ▶
          </button>
        )}
        {!isRunning && !isQueued && (
          <button
            className="dispatch-action"
            onClick={replayClick}
            title={t("activeJobs.action.replay")}
            aria-label={t("activeJobs.action.replayAria")}
          >
            🔁
          </button>
        )}
      </span>
    </div>
    {subs.length > 0 && (
      <div className="dispatch-subagents">
        {subs.map((s) => (
          <div
            key={s.agentId}
            className={`dispatch-subagent dispatch-subagent-${s.status}`}
            title={s.description || s.agentType}
          >
            <span className={`subagent-dot subagent-dot-${s.status}`} />
            <span className="subagent-type">🤖 {s.agentType}</span>
            {s.lastActivity && (
              <span className="subagent-activity">
                {truncate(s.lastActivity, 48)}
              </span>
            )}
            <span className="subagent-meta">
              {t(`activeJobs.subagent.status.${s.status}`)}
              <span className="dispatch-usage-sep">·</span>
              {formatDuration(s.startedAt, s.endedAt)}
              {s.usage && s.usage.outputTokens > 0 && (
                <>
                  <span className="dispatch-usage-sep">·</span>↓
                  {compactTokens(s.usage.outputTokens)}
                </>
              )}
            </span>
          </div>
        ))}
      </div>
    )}
    </>
  );
}

function formatDuration(startIso: string, endIso?: string | null): string {
  const start = Date.parse(startIso);
  if (!Number.isFinite(start)) return "";
  const end = endIso ? Date.parse(endIso) : Date.now();
  const sec = Math.max(0, Math.floor((end - start) / 1000));
  const m = Math.floor(sec / 60);
  return m > 0 ? `${m}m ${sec % 60}s` : `${sec}s`;
}

function sendToTerminal(profileId: string, text: string): void {
  window.dispatchEvent(
    new CustomEvent("dripper:focus-terminal", {
      detail: { target: profileId },
    })
  );
  window.setTimeout(() => {
    window.dispatchEvent(
      new CustomEvent("dripper:send-to-terminal", {
        detail: { target: profileId, text, submit: true },
      })
    );
  }, 50);
}

function truncate(s: string, n: number): string {
  return s.length > n ? s.slice(0, n - 1) + "…" : s;
}

function SettingNumberRow({
  label,
  value,
  min,
  max,
  step,
  onCommit,
  onEnter,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  step: number;
  onCommit: (n: number) => void;
  onEnter?: () => void;
}) {
  // Local draft so the user can clear/retype freely; main clamps on commit and
  // the context value snaps the input back to the accepted number.
  const [draft, setDraft] = useState(String(value));
  useEffect(() => setDraft(String(value)), [value]);

  const commit = () => {
    const n = Number.parseInt(draft, 10);
    if (Number.isFinite(n)) onCommit(n);
    else setDraft(String(value));
  };

  return (
    <label className="active-jobs-settings-row">
      <span>{label}</span>
      <input
        type="number"
        min={min}
        max={max}
        step={step}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            commit();
            onEnter?.();
          }
        }}
      />
    </label>
  );
}

function compactTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return String(n);
}
