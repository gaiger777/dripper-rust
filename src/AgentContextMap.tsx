import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type {
  BootstrapSeedResult,
  GraphNode,
  GraphAgent,
  ProjectGraph,
  ProjectSpec,
} from "./global";
import { DiagramFlow, type DiagramData } from "./components/contextmap/DiagramFlow";
import { RelationGraph } from "./studio/RelationGraph";
import { useHarnessActivity } from "./harness/useHarnessActivity";
import { useT } from "./i18n/LocaleContext";

interface Props {
  agent: GraphAgent;
  projectRoot: string | null;
  onOpenFile: (path: string) => void;
}

export function AgentContextMap({ agent, projectRoot, onOpenFile }: Props) {
  const t = useT();
  const [spec, setSpec] = useState<ProjectSpec | null>(null);
  const [draft, setDraft] = useState<string>("");
  const [specLoading, setSpecLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [bootstrapping, setBootstrapping] = useState(false);
  const [bootstrapResult, setBootstrapResult] =
    useState<BootstrapSeedResult | null>(null);
  const [graph, setGraph] = useState<ProjectGraph | null>(null);
  const [graphLoading, setGraphLoading] = useState(false);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [specModalOpen, setSpecModalOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [resubscribeNonce, setResubscribeNonce] = useState(0);
  const activity = useHarnessActivity(agent, projectRoot, resubscribeNonce);

  const loadSpec = useCallback(async () => {
    if (!projectRoot) {
      setSpec(null);
      setDraft("");
      return;
    }
    setSpecLoading(true);
    try {
      const s = await window.api.projectReadSpec(projectRoot);
      setSpec(s);
      setDraft(s.body ?? "");
    } catch (e) {
      setError(String(e));
    } finally {
      setSpecLoading(false);
    }
  }, [projectRoot]);

  const loadGraph = useCallback(async () => {
    setGraphLoading(true);
    try {
      const g = await window.api.projectScanGraph(projectRoot, agent);
      setGraph(g);
    } catch (e) {
      setError(String(e));
    } finally {
      setGraphLoading(false);
    }
  }, [projectRoot, agent]);

  const refreshAll = useCallback(async () => {
    setError(null);
    setResubscribeNonce((n) => n + 1);
    await Promise.all([loadSpec(), loadGraph()]);
  }, [loadSpec, loadGraph]);

  useEffect(() => {
    void refreshAll();
  }, [refreshAll]);

  const dirty = spec?.exists ? draft !== (spec.body ?? "") : draft.length > 0;

  const nodeById = useMemo(() => {
    const map = new Map<string, GraphNode>();
    if (graph) for (const n of graph.nodes) map.set(n.id, n);
    return map;
  }, [graph]);

  const selectedNode = selectedId ? (nodeById.get(selectedId) ?? null) : null;

  const { liveIds, recentIds } = useMemo<{
    liveIds: Set<string>;
    recentIds: Set<string>;
  }>(() => {
    const live = new Set<string>();
    const recent = new Set<string>();
    if (!graph) return { liveIds: live, recentIds: recent };
    for (const n of graph.nodes) {
      const meta =
        activity.byPath.get(n.path) ?? activity.byName.get(n.name);
      if (!meta) continue;
      if (meta.live) live.add(n.id);
      else if (meta.recent) recent.add(n.id);
    }
    return { liveIds: live, recentIds: recent };
  }, [graph, activity.byPath, activity.byName]);

  const { calls, calledBy } = useMemo<{
    calls: GraphNode[];
    calledBy: GraphNode[];
  }>(() => {
    if (!graph || !selectedId) return { calls: [], calledBy: [] };
    const callsIds = new Set<string>();
    const calledByIds = new Set<string>();
    for (const e of graph.edges) {
      if (e.source === selectedId) callsIds.add(e.target);
      if (e.target === selectedId) calledByIds.add(e.source);
    }
    const resolve = (ids: Set<string>): GraphNode[] => {
      const out: GraphNode[] = [];
      for (const id of ids) {
        const n = nodeById.get(id);
        if (n) out.push(n);
      }
      out.sort((a, b) => a.name.localeCompare(b.name));
      return out;
    };
    return { calls: resolve(callsIds), calledBy: resolve(calledByIds) };
  }, [graph, selectedId, nodeById]);

  const diagramData = useMemo<DiagramData | null>(() => {
    if (!graph) return null;
    const count = (scope: "global" | "project", kind: GraphNode["kind"]) =>
      graph.nodes.filter((n) => n.scope === scope && n.kind === kind).length;
    const kindOrder: Record<GraphNode["kind"], number> = {
      skill: 0,
      agent: 1,
      command: 2,
      rule: 3,
    };
    const liveNodes = graph.nodes
      .filter((n) => liveIds.has(n.id))
      .sort((a, b) => {
        const k = kindOrder[a.kind] - kindOrder[b.kind];
        return k !== 0 ? k : a.name.localeCompare(b.name);
      })
      .map((n) => ({ id: n.id, name: n.name, kind: n.kind }));
    const sessionNode = {
      subtitle:
        activity.liveSessions > 0
          ? `${activity.liveSessions} live session${activity.liveSessions === 1 ? "" : "s"}`
          : activity.lastEventAt !== null
            ? `last seen ${formatAgo(activity.lastEventAt)}`
            : "no live session",
      present: activity.liveSessions > 0,
      liveCount: activity.liveSessions,
      liveNodes,
    };
    const globalSub = compact(
      `~/.${agent === "claude" ? "claude" : "cursor"}`
    );
    const projectSub = projectRoot
      ? compact(`${projectRoot}/.${agent === "claude" ? "claude" : "cursor"}`)
      : t("studio.openFolderFirst");
    return {
      global: {
        subtitle: globalSub,
        present: graph.nodes.some((n) => n.scope === "global"),
        counts: {
          skills: count("global", "skill"),
          agents: count("global", "agent") + count("global", "rule"),
          commands: count("global", "command"),
        },
      },
      project: {
        subtitle: projectSub,
        present: !!projectRoot && graph.nodes.some((n) => n.scope === "project"),
        counts: {
          skills: count("project", "skill"),
          agents: count("project", "agent") + count("project", "rule"),
          commands: count("project", "command"),
        },
      },
      session: sessionNode,
    };
  }, [graph, liveIds, activity.liveSessions, activity.lastEventAt, agent, projectRoot, t]);

  const openSpecModal = async () => {
    setSpecModalOpen(true);
    if (!projectRoot) return;
    if (!spec?.exists) {
      setSaving(true);
      setError(null);
      try {
        const s = await window.api.projectInit(projectRoot);
        setSpec(s);
        setDraft(s.body ?? "");
      } catch (e) {
        setError(String(e));
      } finally {
        setSaving(false);
      }
    }
  };

  const closeSpecModal = () => {
    if (dirty) {
      const ok = confirm(t("studio.confirm.unsavedSpec"));
      if (!ok) return;
      setDraft(spec?.body ?? "");
    }
    setSpecModalOpen(false);
  };

  const onSave = async () => {
    if (!projectRoot) return;
    setSaving(true);
    setError(null);
    try {
      const s = await window.api.projectWriteSpec(projectRoot, draft);
      setSpec(s);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const onRunBootstrap = async () => {
    if (!projectRoot || !spec?.exists) return;
    const confirmMsg =
      agent === "claude" ? t("studio.confirm.claude") : t("studio.confirm.cursor");
    const ok = confirm(confirmMsg);
    if (!ok) return;
    setBootstrapping(true);
    setError(null);
    try {
      const res = await window.api.projectBootstrapSeed(projectRoot, agent);
      setBootstrapResult(res);
      await loadGraph();
      const target = agent;
      const text =
        agent === "claude"
          ? "/bootstrap"
          : "Read PROJECT.md and act as the architect defined in .cursor/rules/architect.mdc — scaffold .cursor/rules/*.mdc and update AGENTS.md per the project's goals. Pause to confirm before creating any file.";
      window.dispatchEvent(
        new CustomEvent("dripper:focus-terminal", { detail: { target } })
      );
      window.dispatchEvent(
        new CustomEvent("dripper:send-to-terminal", {
          detail: { target, text },
        })
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBootstrapping(false);
    }
  };

  const sidePanel = bootstrapResult
    ? { kind: "bootstrap" as const }
    : selectedNode
      ? { kind: "node" as const }
      : null;

  const stageRef = useRef<HTMLDivElement>(null);
  const [panelOffsetByAgent, setPanelOffsetByAgent] = useState<
    Record<GraphAgent, { x: number; y: number }>
  >({ claude: { x: 0, y: 0 }, cursor: { x: 0, y: 0 } });
  const panelOffset = panelOffsetByAgent[agent];
  const setPanelOffset = (next: { x: number; y: number }) => {
    setPanelOffsetByAgent((prev) => ({ ...prev, [agent]: next }));
  };
  const [graphZoom, setGraphZoom] = useState(1);
  const dragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    baseX: number;
    baseY: number;
  } | null>(null);

  const agentRef = useRef(agent);
  agentRef.current = agent;
  useEffect(() => {
    // Reset only the current agent's offset when its selection changes.
    // Not in deps: `agent` — switching agents must NOT clear the other
    // agent's stored offset.
    setPanelOffsetByAgent((prev) => ({
      ...prev,
      [agentRef.current]: { x: 0, y: 0 },
    }));
  }, [sidePanel?.kind, selectedId]);

  const onPanelHeadPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest("button")) return;
    const target = e.currentTarget;
    target.setPointerCapture(e.pointerId);
    dragRef.current = {
      pointerId: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      baseX: panelOffset.x,
      baseY: panelOffset.y,
    };
  };
  const onPanelHeadPointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    if (!d || d.pointerId !== e.pointerId) return;
    setPanelOffset({
      x: d.baseX + (e.clientX - d.startX),
      y: d.baseY + (e.clientY - d.startY),
    });
  };
  const onPanelHeadPointerUp = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = dragRef.current;
    if (!d || d.pointerId !== e.pointerId) return;
    e.currentTarget.releasePointerCapture(e.pointerId);
    dragRef.current = null;
  };

  return (
    <div className="agent-context-map studio-main">
      <header className="acm-head">
        <div>
          <div className="acm-title">
            {t("studio.title", {
              agent: agent === "claude" ? "Claude" : "Cursor",
            })}
          </div>
          <div className="acm-sub">
            {activity.liveSessions > 0 ? (
              <span className="acm-live-badge">
                <span className="live-dot" />{" "}
                {t("studio.live", { n: activity.liveSessions })}
              </span>
            ) : (
              <span>{t("studio.idle")}</span>
            )}
            {activity.staleSince !== null && (
              <span className="acm-stale">{t("harness.stale")}</span>
            )}
            {graph && (
              <span className="acm-counts">
                {t("studio.counts", {
                  nodes: graph.nodes.length,
                  edges: graph.edges.length,
                })}
                {liveIds.size > 0 && (
                  <span
                    className="acm-active-count"
                    title={t("studio.activeTitle")}
                  >
                    {t("studio.active", { n: liveIds.size })}
                  </span>
                )}
              </span>
            )}
          </div>
        </div>
        <div className="acm-actions">
          <button
            className="acm-btn"
            onClick={openSpecModal}
            disabled={!projectRoot || saving}
            title={
              !projectRoot
                ? t("studio.openFolderFirst")
                : spec?.exists
                  ? t("studio.editSpecTip")
                  : t("studio.createSpecTip")
            }
          >
            {spec?.exists ? t("studio.editSpec") : t("studio.createSpec")}
            {dirty && <span className="acm-dirty-dot" aria-label="unsaved" />}
          </button>
          <button
            className="acm-btn primary"
            onClick={onRunBootstrap}
            disabled={
              bootstrapping || !projectRoot || !spec?.exists || dirty
            }
            title={
              !spec?.exists
                ? t("studio.runSpecFirst")
                : dirty
                  ? t("studio.runSaveFirst")
                  : agent === "claude"
                    ? t("studio.runBootstrapTip")
                    : t("studio.runArchitectTip")
            }
          >
            {bootstrapping
              ? t("studio.running")
              : agent === "claude"
                ? t("studio.runBootstrap")
                : t("studio.runArchitect")}
          </button>
          <button className="acm-btn" disabled={graphLoading} onClick={refreshAll}>
            {graphLoading || specLoading ? "…" : t("studio.refresh")}
          </button>
        </div>
      </header>

      {error && <div className="acm-error">{error}</div>}

      {diagramData && (
        <DiagramFlow data={diagramData} onLiveNodeClick={setSelectedId} />
      )}

      <div className="studio-stage" ref={stageRef}>
        {graph ? (
          <RelationGraph
            graph={graph}
            selectedId={selectedId}
            onSelect={setSelectedId}
            liveIds={liveIds}
            recentIds={recentIds}
            onViewportChange={(vp) => setGraphZoom(vp.zoom)}
          />
        ) : (
          <div className="studio-placeholder-body">
            {graphLoading ? t("rg.scanning") : t("rg.waiting")}
          </div>
        )}

        {sidePanel && (
          <aside
            className="studio-side-panel"
            aria-label="Detail"
            style={{
              transform: `translate(${panelOffset.x}px, ${panelOffset.y}px) scale(${graphZoom})`,
            }}
          >
            <div
              className="studio-side-head studio-side-head-draggable"
              onPointerDown={onPanelHeadPointerDown}
              onPointerMove={onPanelHeadPointerMove}
              onPointerUp={onPanelHeadPointerUp}
              onPointerCancel={onPanelHeadPointerUp}
              title={t("studio.side.dragHint")}
            >
              <span className="studio-side-title">
                {sidePanel.kind === "bootstrap"
                  ? t("studio.side.bootstrap")
                  : t("studio.side.detail")}
              </span>
              <button
                className="studio-side-close"
                onClick={() => {
                  if (sidePanel.kind === "bootstrap") setBootstrapResult(null);
                  else setSelectedId(null);
                }}
                title={t("studio.side.close")}
                aria-label={t("studio.side.close")}
              >
                ×
              </button>
            </div>
            {sidePanel.kind === "bootstrap" ? (
              <BootstrapResultView
                result={bootstrapResult!}
                onOpenFile={onOpenFile}
                agent={agent}
              />
            ) : (
              <div className="studio-detail-body">
                <div className="studio-detail-name">
                  <span className={`bootstrap-kind-pill ${selectedNode!.kind}`}>
                    {selectedNode!.kind}
                  </span>
                  <b>{selectedNode!.name}</b>
                  <span className="studio-detail-scope">
                    {selectedNode!.scope}
                  </span>
                </div>
                {selectedNode!.description && (
                  <p className="studio-detail-desc">
                    {selectedNode!.description}
                  </p>
                )}
                <div className="studio-detail-path">
                  {compact(selectedNode!.path)}
                </div>
                <div className="studio-detail-actions">
                  <button
                    className="acm-btn"
                    onClick={() => onOpenFile(selectedNode!.path)}
                  >
                    {t("studio.detail.openFile")}
                  </button>
                </div>
                <NeighborSection
                  title={t("studio.detail.callsTitle")}
                  empty={t("studio.detail.callsEmpty")}
                  nodes={calls}
                  onSelect={setSelectedId}
                />
                <NeighborSection
                  title={t("studio.detail.calledByTitle")}
                  empty={t("studio.detail.calledByEmpty")}
                  nodes={calledBy}
                  onSelect={setSelectedId}
                />
                <div className="studio-detail-hint">
                  {t("studio.detail.hint")}
                </div>
              </div>
            )}
          </aside>
        )}
      </div>

      {specModalOpen && (
        <SpecModal
          projectRoot={projectRoot}
          spec={spec}
          draft={draft}
          dirty={dirty}
          saving={saving}
          onChange={setDraft}
          onSave={onSave}
          onClose={closeSpecModal}
          onOpenInTab={(p) => {
            onOpenFile(p);
            setSpecModalOpen(false);
          }}
        />
      )}
    </div>
  );
}

function compact(p: string): string {
  return p.replace(/^\/Users\/[^/]+/, "~");
}

function formatAgo(at: number): string {
  const secs = Math.max(0, Math.floor((Date.now() - at) / 1000));
  if (secs < 60) return `${secs}s ago`;
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins}m ago`;
  const hrs = Math.floor(mins / 60);
  if (hrs < 24) return `${hrs}h ago`;
  return `${Math.floor(hrs / 24)}d ago`;
}

function NeighborSection({
  title,
  empty,
  nodes,
  onSelect,
}: {
  title: string;
  empty: string;
  nodes: GraphNode[];
  onSelect: (id: string) => void;
}) {
  return (
    <div className="studio-neighbor">
      <div className="studio-neighbor-title">{title}</div>
      {nodes.length === 0 ? (
        <div className="studio-neighbor-empty">{empty}</div>
      ) : (
        <ul className="studio-neighbor-list">
          {nodes.map((n) => (
            <li key={n.id}>
              <button
                className={`studio-neighbor-chip ${n.kind}`}
                title={n.description ?? n.path}
                onClick={() => onSelect(n.id)}
              >
                <span className="studio-neighbor-kind">{n.kind}</span>
                <span className="studio-neighbor-name">{n.name}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function BootstrapResultView({
  result,
  onOpenFile,
  agent,
}: {
  result: BootstrapSeedResult;
  onOpenFile: (path: string) => void;
  agent: GraphAgent;
}) {
  const t = useT();
  const created = result.files.filter((f) => f.created);
  const skipped = result.files.filter((f) => !f.created);
  return (
    <div className="bootstrap-result">
      <div className="bootstrap-result-section">
        {created.length > 0 ? (
          <>
            <div className="bootstrap-result-heading">{t("bootstrap.created")}</div>
            <ul className="bootstrap-file-list">
              {created.map((f) => (
                <li key={f.path}>
                  <span className={`bootstrap-kind-pill ${f.kind}`}>
                    {f.kind}
                  </span>
                  <button
                    className="studio-link"
                    title={f.path}
                    onClick={() => onOpenFile(f.path)}
                  >
                    {f.name}
                  </button>
                </li>
              ))}
            </ul>
          </>
        ) : (
          <div className="bootstrap-result-heading">
            {t("bootstrap.noNew")}
          </div>
        )}
        {skipped.length > 0 && (
          <>
            <div className="bootstrap-result-heading dim">
              {t("bootstrap.skipped")}
            </div>
            <ul className="bootstrap-file-list">
              {skipped.map((f) => (
                <li key={f.path} className="dim">
                  <span className={`bootstrap-kind-pill ${f.kind}`}>
                    {f.kind}
                  </span>
                  <button
                    className="studio-link"
                    title={f.path}
                    onClick={() => onOpenFile(f.path)}
                  >
                    {f.name}
                  </button>
                </li>
              ))}
            </ul>
          </>
        )}
      </div>
      <div className="bootstrap-next">
        <div className="bootstrap-result-heading">{t("bootstrap.runningTitle")}</div>
        <p className="bootstrap-next-hint">
          {agent === "claude"
            ? t("bootstrap.runningClaude")
            : t("bootstrap.runningCursor")}
        </p>
      </div>
    </div>
  );
}

function SpecModal({
  projectRoot,
  spec,
  draft,
  dirty,
  saving,
  onChange,
  onSave,
  onClose,
  onOpenInTab,
}: {
  projectRoot: string | null;
  spec: ProjectSpec | null;
  draft: string;
  dirty: boolean;
  saving: boolean;
  onChange: (v: string) => void;
  onSave: () => void;
  onClose: () => void;
  onOpenInTab: (p: string) => void;
}) {
  const t = useT();
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
      if ((e.metaKey || e.ctrlKey) && e.key === "s") {
        e.preventDefault();
        if (dirty && !saving) onSave();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [dirty, saving, onClose, onSave]);

  return (
    <div className="spec-modal-backdrop" onClick={onClose}>
      <div
        className="spec-modal"
        role="dialog"
        aria-modal="true"
        onClick={(e) => e.stopPropagation()}
      >
        <header className="spec-modal-head">
          <div>
            <div className="spec-modal-title">{t("spec.title")}</div>
            {spec?.exists && (
              <button
                className="studio-link spec-modal-path"
                onClick={() => onOpenInTab(spec.path)}
                title={spec.path}
              >
                {compact(spec.path)}
              </button>
            )}
          </div>
          <div className="spec-modal-actions">
            <button
              className="acm-btn primary"
              onClick={onSave}
              disabled={saving || !dirty}
              title={dirty ? t("spec.saveTip") : t("spec.noChanges")}
            >
              {saving ? t("spec.saving") : dirty ? t("spec.save") : t("spec.saved")}
            </button>
            <button className="acm-btn" onClick={onClose}>
              {t("spec.close")}
            </button>
          </div>
        </header>
        {!projectRoot ? (
          <div className="studio-spec-empty">{t("spec.openFolderFirst")}</div>
        ) : !spec?.exists ? (
          <div className="studio-spec-empty">{t("spec.initializing")}</div>
        ) : (
          <textarea
            autoFocus
            className="spec-modal-editor"
            value={draft}
            onChange={(e) => onChange(e.target.value)}
            spellCheck={false}
            placeholder={t("spec.placeholder")}
          />
        )}
      </div>
    </div>
  );
}
