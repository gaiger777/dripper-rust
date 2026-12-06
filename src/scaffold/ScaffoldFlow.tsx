import { useEffect, useMemo, useState } from "react";
import type {
  ChangePlanItem,
  CliProfile,
  CommittedResource,
  HarnessAgent,
  ResourceBodyResult,
  ScaffoldMode,
  ScaffoldPlanResult,
  ScaffoldProgress,
  ScaffoldResourceMeta,
} from "../global";
import { useT } from "../i18n/LocaleContext";
import { MarkdownPreview } from "../MarkdownPreview";

interface Props {
  open: boolean;
  onClose: () => void;
  initialRequest: string;
  projectRoot: string | null;
  profiles: CliProfile[];
}

type Stage =
  | "input"
  | "planning"
  | "preview"
  | "generating"
  | "bodies"
  | "committing"
  | "done";

interface BodyEntry {
  body: string;
  error: string | null;
  edited: boolean;
}

type ExistingKind = "claudemd" | "agent" | "command" | "skill";

interface ExistingResource {
  kind: ExistingKind;
  name: string;
  path: string;
}

function combinedResources(
  plan: ScaffoldPlanResult
): Array<{ meta: ScaffoldResourceMeta; action: "create" | "modify" | "reuse"; existingPath?: string; modifyHint?: string }> {
  if (plan.skeleton) {
    return plan.skeleton.resources.map((r) => ({ meta: r, action: "create" as const }));
  }
  if (plan.changePlan) {
    return plan.changePlan.items.map((i: ChangePlanItem) => ({
      meta: {
        kind: i.kind,
        name: i.name,
        description: i.description,
        purpose: i.purpose,
        ...(i.tools ? { tools: i.tools } : {}),
      },
      action: i.action,
      ...(i.existingPath ? { existingPath: i.existingPath } : {}),
      ...(i.modifyHint ? { modifyHint: i.modifyHint } : {}),
    }));
  }
  return [];
}

export function ScaffoldFlow({
  open,
  onClose,
  initialRequest,
  projectRoot,
  profiles,
}: Props) {
  const t = useT();
  const [stage, setStage] = useState<Stage>("input");
  const [mode, setMode] = useState<ScaffoldMode>("greenfield");
  const [agent, setAgent] = useState<HarnessAgent>("claude");
  const [request, setRequest] = useState<string>(initialRequest);
  const [plan, setPlan] = useState<ScaffoldPlanResult | null>(null);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [bodies, setBodies] = useState<Map<number, BodyEntry>>(new Map());
  const [progress, setProgress] = useState<ScaffoldProgress | null>(null);
  const [committed, setCommitted] = useState<CommittedResource[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [previewIndex, setPreviewIndex] = useState<number | null>(null);
  const [expandedDone, setExpandedDone] = useState<Set<number>>(new Set());
  const [doneContent, setDoneContent] = useState<
    Map<number, { text: string | null; loading: boolean; error: string | null }>
  >(new Map());
  const [existing, setExisting] = useState<ExistingResource[]>([]);
  const [expandedExisting, setExpandedExisting] = useState<Set<number>>(new Set());
  const [existingContent, setExistingContent] = useState<
    Map<number, { text: string | null; loading: boolean; error: string | null }>
  >(new Map());

  const planner = useMemo(
    () => profiles.find((p) => p.headlessArgs && p.headlessArgs.length > 0) ?? null,
    [profiles]
  );

  useEffect(() => {
    if (open) setRequest(initialRequest);
  }, [open, initialRequest]);

  useEffect(() => {
    if (!open) return;
    const off = window.api.onScaffoldProgress((p) => {
      if (!plan || p.planId !== plan.planId) return;
      setProgress(p);
    });
    return () => off();
  }, [open, plan]);

  // Auto-detect mode from project state: if project has any existing
  // resources, default to brownfield. Cheap heuristic — user can override.
  // Also surface the list of existing MDs so the user can view them
  // without going through the planner.
  useEffect(() => {
    if (!open || !projectRoot) {
      setExisting([]);
      setExpandedExisting(new Set());
      setExistingContent(new Map());
      return;
    }
    void (async () => {
      try {
        const cfg = await window.api.getClaudeConfig(projectRoot);
        const items: ExistingResource[] = [];
        if (cfg.project?.claudeMdPath) {
          items.push({
            kind: "claudemd",
            name: "CLAUDE.md",
            path: cfg.project.claudeMdPath,
          });
        }
        for (const a of cfg.project?.agents ?? []) {
          items.push({ kind: "agent", name: a.name, path: a.path });
        }
        for (const c of cfg.project?.commands ?? []) {
          items.push({ kind: "command", name: c.name, path: c.path });
        }
        for (const s of cfg.project?.skills ?? []) {
          items.push({ kind: "skill", name: s.name, path: s.path });
        }
        setExisting(items);
        setMode(items.length > 0 ? "brownfield" : "greenfield");
      } catch {
        /* keep default */
      }
    })();
  }, [open, projectRoot]);

  if (!open) return null;

  const resources = plan ? combinedResources(plan) : [];

  const runPlan = async () => {
    if (!projectRoot) {
      setError(t("scaffold.err.openFolder"));
      return;
    }
    if (!planner) {
      setError(t("scaffold.err.noPlanner"));
      return;
    }
    if (!request.trim()) {
      setError(t("scaffold.err.empty"));
      return;
    }
    setError(null);
    setStage("planning");
    try {
      const r = await window.api.scaffoldPlan({
        mode,
        agent,
        projectRoot,
        request: request.trim(),
        plannerProfileId: planner.id,
      });
      setPlan(r);
      if (r.error && resources.length === 0) {
        setError(r.error);
        setStage("input");
        return;
      }
      const allIndices = new Set<number>();
      const list = r.skeleton
        ? r.skeleton.resources
        : r.changePlan
          ? r.changePlan.items
          : [];
      list.forEach((_, i) => allIndices.add(i));
      setSelected(allIndices);
      setStage("preview");
    } catch (e) {
      setError(String(e));
      setStage("input");
    }
  };

  const runGenerate = async () => {
    if (!plan) return;
    if (selected.size === 0) {
      setError(t("scaffold.err.selectAtLeastOne"));
      return;
    }
    setError(null);
    setStage("generating");
    setProgress(null);
    try {
      const indices = [...selected].sort((a, b) => a - b);
      const r = await window.api.scaffoldGenerateBodies({
        planId: plan.planId,
        selectedIndices: indices,
      });
      const next = new Map<number, BodyEntry>();
      for (const b of r.bodies) {
        next.set(b.index, { body: b.bodyText, error: b.error, edited: false });
      }
      setBodies(next);
      setStage("bodies");
    } catch (e) {
      setError(String(e));
      setStage("preview");
    }
  };

  const runCommit = async () => {
    if (!plan) return;
    setError(null);
    setStage("committing");
    setProgress(null);
    try {
      const payload: { index: number; body: string }[] = [];
      for (const idx of [...selected].sort((a, b) => a - b)) {
        const entry = bodies.get(idx);
        if (!entry || entry.error) continue;
        if (!entry.body.trim()) continue;
        payload.push({ index: idx, body: entry.body });
      }
      const r = await window.api.scaffoldCommit({
        planId: plan.planId,
        resources: payload,
      });
      setCommitted(r.committed);
      setStage("done");
    } catch (e) {
      setError(String(e));
      setStage("bodies");
    }
  };

  const runRollback = async () => {
    if (!committed) return;
    const paths = committed
      .filter((c) => !c.error && c.action === "create")
      .map((c) => c.path);
    if (paths.length === 0) return;
    if (!confirm(t("scaffold.rollback.confirm", { count: paths.length }))) {
      return;
    }
    try {
      await window.api.scaffoldRollback(paths);
      onClose();
    } catch (e) {
      setError(String(e));
    }
  };

  const toggleSelected = (idx: number) => {
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(idx)) next.delete(idx);
      else next.add(idx);
      return next;
    });
  };

  const toggleExistingExpanded = (idx: number, path: string) => {
    setExpandedExisting((prev) => {
      const next = new Set(prev);
      if (next.has(idx)) {
        next.delete(idx);
        return next;
      }
      next.add(idx);
      if (!existingContent.has(idx)) {
        setExistingContent((m) => {
          const n = new Map(m);
          n.set(idx, { text: null, loading: true, error: null });
          return n;
        });
        window.api
          .readFileText(path)
          .then((text) => {
            setExistingContent((m) => {
              const n = new Map(m);
              n.set(idx, { text, loading: false, error: null });
              return n;
            });
          })
          .catch((e) => {
            setExistingContent((m) => {
              const n = new Map(m);
              n.set(idx, { text: null, loading: false, error: String(e) });
              return n;
            });
          });
      }
      return next;
    });
  };

  const toggleDoneExpanded = (idx: number, path: string) => {
    setExpandedDone((prev) => {
      const next = new Set(prev);
      if (next.has(idx)) {
        next.delete(idx);
        return next;
      }
      next.add(idx);
      if (!doneContent.has(idx)) {
        setDoneContent((m) => {
          const n = new Map(m);
          n.set(idx, { text: null, loading: true, error: null });
          return n;
        });
        window.api
          .readFileText(path)
          .then((text) => {
            setDoneContent((m) => {
              const n = new Map(m);
              n.set(idx, { text, loading: false, error: null });
              return n;
            });
          })
          .catch((e) => {
            setDoneContent((m) => {
              const n = new Map(m);
              n.set(idx, { text: null, loading: false, error: String(e) });
              return n;
            });
          });
      }
      return next;
    });
  };

  const updateBody = (idx: number, body: string) => {
    setBodies((prev) => {
      const next = new Map(prev);
      const cur = next.get(idx);
      if (!cur) return prev;
      next.set(idx, { ...cur, body, edited: true });
      return next;
    });
  };

  const stageLabel = (() => {
    switch (stage) {
      case "planning":
        return t("scaffold.stage.planning");
      case "generating":
        return progress
          ? t("scaffold.stage.generating", {
              completed: String(progress.completed ?? 0),
              total: String(progress.total ?? 0),
              name: progress.name ?? "",
            })
          : t("scaffold.stage.generatingStart");
      case "committing":
        return progress
          ? t("scaffold.stage.committing", {
              current: String(progress.current ?? 0),
              total: String(progress.total ?? 0),
            })
          : t("scaffold.stage.committingStart");
      default:
        return "";
    }
  })();

  return (
    <div className="scaffold-overlay" role="dialog" aria-modal="true">
      <div className="scaffold-modal">
        <div className="scaffold-head">
          <div className="scaffold-title">
            <i className="codicon codicon-wand" />
            <span>{t("scaffold.title")}</span>
            <span className="scaffold-stage">{stageBadge(stage, t)}</span>
          </div>
          <button
            className="scaffold-close"
            onClick={onClose}
            disabled={stage === "planning" || stage === "generating" || stage === "committing"}
            title={t("scaffold.close")}
          >
            ×
          </button>
        </div>

        {error && <div className="scaffold-error">{error}</div>}

        {stage === "input" && (
          <div className="scaffold-input">
            {existing.length > 0 && (
              <div className="scaffold-existing">
                <div className="scaffold-existing-head">
                  {t("scaffold.existing.title", {
                    count: String(existing.length),
                  })}
                </div>
                <div className="scaffold-list">
                  {existing.map((r, idx) => {
                    const expanded = expandedExisting.has(idx);
                    const content = existingContent.get(idx);
                    return (
                      <div key={idx} className="scaffold-done-item">
                        <div
                          className="scaffold-row scaffold-done-row expandable"
                          onClick={() => toggleExistingExpanded(idx, r.path)}
                          role="button"
                          tabIndex={0}
                          onKeyDown={(e) => {
                            if (e.key === "Enter" || e.key === " ") {
                              e.preventDefault();
                              toggleExistingExpanded(idx, r.path);
                            }
                          }}
                        >
                          <i
                            className={`codicon ${expanded ? "codicon-chevron-down" : "codicon-chevron-right"} scaffold-done-chevron`}
                          />
                          <span className="scaffold-pill action-reuse">
                            {t(`scaffold.existing.kind.${r.kind}`)}
                          </span>
                          <span className="scaffold-name">{r.name}</span>
                          <span className="scaffold-desc" title={r.path}>
                            {r.path}
                          </span>
                        </div>
                        {expanded && (
                          <div className="scaffold-done-content scaffold-existing-content">
                            {content?.loading && (
                              <div className="scaffold-done-loading">
                                {t("scaffold.done.loading")}
                              </div>
                            )}
                            {content?.error && (
                              <div className="scaffold-body-err">
                                {content.error}
                              </div>
                            )}
                            {content &&
                              !content.loading &&
                              !content.error &&
                              (r.path.toLowerCase().endsWith(".md") ? (
                                <MarkdownPreview content={content.text ?? ""} />
                              ) : (
                                <pre className="scaffold-done-pre">
                                  {content.text}
                                </pre>
                              ))}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              </div>
            )}
            <div className="scaffold-input-row">
              <label className="scaffold-field">
                <span>{t("scaffold.field.mode")}</span>
                <select
                  value={mode}
                  onChange={(e) => setMode(e.target.value as ScaffoldMode)}
                >
                  <option value="greenfield">
                    {t("scaffold.mode.greenfield")}
                  </option>
                  <option value="brownfield">
                    {t("scaffold.mode.brownfield")}
                  </option>
                </select>
              </label>
              <label className="scaffold-field">
                <span>{t("scaffold.field.agent")}</span>
                <select
                  value={agent}
                  onChange={(e) => setAgent(e.target.value as HarnessAgent)}
                >
                  <option value="claude">Claude</option>
                  <option value="cursor">Cursor</option>
                </select>
              </label>
            </div>
            <label className="scaffold-field-block">
              <span>{t("scaffold.field.request")}</span>
              <textarea
                className="scaffold-textarea"
                value={request}
                onChange={(e) => setRequest(e.target.value)}
                placeholder={t("scaffold.placeholder")}
                rows={6}
              />
            </label>
            <div className="scaffold-footer">
              <button className="prompt-editor-btn" onClick={onClose}>
                {t("scaffold.cancel")}
              </button>
              <button
                className="prompt-editor-btn primary"
                onClick={runPlan}
                disabled={!projectRoot || !planner || !request.trim()}
              >
                {t("scaffold.startPlan")}
              </button>
            </div>
          </div>
        )}

        {(stage === "planning" || stage === "generating" || stage === "committing") && (
          <div className="scaffold-loading">
            <span className="prompt-editor-spinner" aria-hidden />
            <span>{stageLabel}</span>
          </div>
        )}

        {stage === "preview" && plan && (
          <div className="scaffold-preview">
            {plan.error && (
              <div className="scaffold-warn">{plan.error}</div>
            )}
            {plan.skeleton?.rationale || plan.changePlan?.rationale ? (
              <div className="scaffold-rationale">
                {plan.skeleton?.rationale ?? plan.changePlan?.rationale}
              </div>
            ) : null}
            {(plan.skeleton?.warnings.length ?? 0) +
              (plan.changePlan?.warnings.length ?? 0) >
              0 && (
              <div className="scaffold-warn">
                {t("scaffold.preview.warnings", {
                  list: [
                    ...(plan.skeleton?.warnings ?? []),
                    ...(plan.changePlan?.warnings ?? []),
                  ].join(", "),
                })}
              </div>
            )}
            <div className="scaffold-list">
              {resources.map((r, idx) => (
                <label key={idx} className="scaffold-row">
                  <input
                    type="checkbox"
                    checked={selected.has(idx)}
                    disabled={r.action === "reuse"}
                    onChange={() => toggleSelected(idx)}
                  />
                  <span className={`scaffold-pill action-${r.action}`}>
                    {t(`scaffold.action.${r.action}`)}
                  </span>
                  <span className="scaffold-kind">{r.meta.kind}</span>
                  <span className="scaffold-name">
                    {r.meta.name || "(top-level)"}
                  </span>
                  <span className="scaffold-desc">{r.meta.description}</span>
                </label>
              ))}
            </div>
            <div className="scaffold-footer">
              <button
                className="prompt-editor-btn"
                onClick={() => setStage("input")}
              >
                {t("scaffold.back")}
              </button>
              <div className="scaffold-footer-spacer" />
              <button
                className="prompt-editor-btn primary"
                onClick={runGenerate}
                disabled={selected.size === 0}
              >
                {t("scaffold.generateBodies", { count: String(selected.size) })}
              </button>
            </div>
          </div>
        )}

        {stage === "bodies" && plan && (
          <div className="scaffold-bodies">
            <div className="scaffold-bodies-list">
              {[...bodies.entries()]
                .sort(([a], [b]) => a - b)
                .map(([idx, entry]) => {
                  const r = resources[idx];
                  if (!r) return null;
                  return (
                    <div key={idx} className="scaffold-body-item">
                      <div className="scaffold-body-head">
                        <span className="scaffold-kind">{r.meta.kind}</span>
                        <span className="scaffold-name">
                          {r.meta.name || "(top-level)"}
                        </span>
                        <button
                          className="scaffold-body-toggle"
                          onClick={() =>
                            setPreviewIndex(previewIndex === idx ? null : idx)
                          }
                        >
                          {previewIndex === idx
                            ? t("scaffold.body.collapse")
                            : t("scaffold.body.expand")}
                        </button>
                        {entry.edited && (
                          <span className="scaffold-edited">
                            {t("scaffold.body.edited")}
                          </span>
                        )}
                        {entry.error && (
                          <span className="scaffold-body-err">
                            {entry.error}
                          </span>
                        )}
                      </div>
                      {previewIndex === idx && (
                        <textarea
                          className="scaffold-body-textarea"
                          value={entry.body}
                          onChange={(e) => updateBody(idx, e.target.value)}
                          rows={Math.min(
                            20,
                            Math.max(8, entry.body.split("\n").length + 1)
                          )}
                        />
                      )}
                    </div>
                  );
                })}
            </div>
            <div className="scaffold-footer">
              <button
                className="prompt-editor-btn"
                onClick={() => setStage("preview")}
              >
                {t("scaffold.back")}
              </button>
              <div className="scaffold-footer-spacer" />
              <button
                className="prompt-editor-btn primary"
                onClick={runCommit}
              >
                {t("scaffold.commit")}
              </button>
            </div>
          </div>
        )}

        {stage === "done" && committed && (
          <div className="scaffold-done">
            <div className="scaffold-done-summary">
              {t("scaffold.done.summary", {
                ok: String(committed.filter((c) => !c.error).length),
                total: String(committed.length),
              })}
            </div>
            <div className="scaffold-list">
              {committed.map((c, idx) => {
                const expanded = expandedDone.has(idx);
                const content = doneContent.get(idx);
                const canExpand = !c.error && !!c.path;
                return (
                  <div key={idx} className="scaffold-done-item">
                    <div
                      className={`scaffold-row scaffold-done-row${canExpand ? " expandable" : ""}`}
                      onClick={canExpand ? () => toggleDoneExpanded(idx, c.path) : undefined}
                      role={canExpand ? "button" : undefined}
                      tabIndex={canExpand ? 0 : undefined}
                      onKeyDown={
                        canExpand
                          ? (e) => {
                              if (e.key === "Enter" || e.key === " ") {
                                e.preventDefault();
                                toggleDoneExpanded(idx, c.path);
                              }
                            }
                          : undefined
                      }
                    >
                      {canExpand ? (
                        <i
                          className={`codicon ${expanded ? "codicon-chevron-down" : "codicon-chevron-right"} scaffold-done-chevron`}
                        />
                      ) : (
                        <span className="scaffold-done-chevron-spacer" />
                      )}
                      {c.error ? (
                        <span className="scaffold-pill action-error">
                          {t("scaffold.commitStatus.error")}
                        </span>
                      ) : (
                        <span className={`scaffold-pill action-${c.action}`}>
                          {t(`scaffold.commitStatus.${c.action}`)}
                        </span>
                      )}
                      <span className="scaffold-name">{c.path || "—"}</span>
                      {c.backupPath && (
                        <span className="scaffold-backup" title={c.backupPath}>
                          {t("scaffold.backupSaved")}
                        </span>
                      )}
                      {c.error && (
                        <span className="scaffold-body-err">{c.error}</span>
                      )}
                    </div>
                    {expanded && (
                      <div className="scaffold-done-content">
                        {content?.loading && (
                          <div className="scaffold-done-loading">
                            {t("scaffold.done.loading")}
                          </div>
                        )}
                        {content?.error && (
                          <div className="scaffold-body-err">
                            {content.error}
                          </div>
                        )}
                        {content && !content.loading && !content.error && (
                          <pre className="scaffold-done-pre">
                            {content.text}
                          </pre>
                        )}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
            <div className="scaffold-footer">
              <button
                className="prompt-editor-btn"
                onClick={runRollback}
                disabled={committed.every((c) => c.error || c.action !== "create")}
                title={t("scaffold.rollback.tip")}
              >
                {t("scaffold.rollback.button")}
              </button>
              <div className="scaffold-footer-spacer" />
              <button className="prompt-editor-btn primary" onClick={onClose}>
                {t("scaffold.closeDone")}
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

function stageBadge(stage: Stage, t: ReturnType<typeof useT>): string {
  switch (stage) {
    case "input":
      return t("scaffold.badge.input");
    case "planning":
      return t("scaffold.badge.stage1");
    case "preview":
      return t("scaffold.badge.preview");
    case "generating":
      return t("scaffold.badge.stage2");
    case "bodies":
      return t("scaffold.badge.bodies");
    case "committing":
      return t("scaffold.badge.stage3");
    case "done":
      return t("scaffold.badge.done");
  }
}

// Silence unused import warnings for types only referenced in JSX.
export type _ScaffoldFlowTypes = ResourceBodyResult;
