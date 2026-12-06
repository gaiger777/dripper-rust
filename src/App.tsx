import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { FileTree, basename } from "./FileTree";
import { TerminalTabs } from "./TerminalTabs";
import { FileViewer, type RevealTarget } from "./FileViewer";
import { SearchPanel } from "./SearchPanel";
import { TabBar } from "./TabBar";
import { Resizer } from "./Resizer";
import { WorkPanel } from "./WorkPanel";
import { RemotePanel } from "./RemotePanel";
import { RemoteTerminalView } from "./RemoteTerminalView";
import { RelationView } from "./RelationView";
import { WorkAgendaView } from "./WorkAgendaView";
import { Pulse } from "./studio/Pulse";
import { JobDetail } from "./studio/JobDetail";
import {
  ActiveJobsSidebar,
  scopeJobsByFolder,
} from "./studio/ActiveJobsSidebar";
import { SkillsInUseList } from "./studio/SkillsInUseList";
import { MemoryFiles } from "./MemoryFiles";
import { useJobs } from "./studio/useJobs";
import { useJobHarnessSync } from "./studio/useJobHarnessSync";
import { useCliProfiles } from "./cli/profiles";
import type {
  CliProfile,
  DaemonSessionMeta,
  RelationSearchResult,
  SearchMatch,
} from "./global";
import dripperLogo from "./assets/dripper.svg";
import { useLocale } from "./i18n/LocaleContext";
import "./monaco-setup";
import "./App.css";

type SidebarView = "studio" | "work" | "remote";
type StudioSubView = "jobs" | "explorer";
type MainView = "studio" | "editor" | "work";
type WorkMainView = "agenda" | "graph";

interface Tab {
  path: string;
  content: string;
  savedContent: string;
  error: string | null;
  loading: boolean;
}

function commonAncestorDir(a: string, b: string): string {
  const as = a.split("/");
  const bs = b.split("/");
  const common: string[] = [];
  for (let i = 0; i < Math.min(as.length, bs.length); i++) {
    if (as[i] !== bs[i]) break;
    common.push(as[i]);
  }
  return common.join("/") || "/";
}

const SIDEBAR_DEFAULT = 320;
const SIDEBAR_MIN = 240;
const SIDEBAR_MAX = 600;
const PANE_MIN = 240;
const EXPLORER_ROOT_KEY = "dripper.explorerRoot";

export default function App() {
  const { locale, setLocale, t } = useLocale();
  const [root, setRoot] = useState<string | null>(() => {
    try {
      return localStorage.getItem(EXPLORER_ROOT_KEY);
    } catch {
      return null;
    }
  });
  const [tabs, setTabs] = useState<Tab[]>([]);
  const tabsRef = useRef<Tab[]>([]);
  tabsRef.current = tabs;
  const [activePath, setActivePath] = useState<string | null>(null);
  const [sidebarVisible, setSidebarVisible] = useState(true);
  const [sidebarView, setSidebarView] = useState<SidebarView>("studio");
  const [remoteSession, setRemoteSession] = useState<DaemonSessionMeta | null>(
    null
  );
  // Bumped each time the remote relay reconnects, so the open remote terminal
  // remounts and re-attaches to its (host-side surviving) daemon session.
  const [remoteReconnectTick, setRemoteReconnectTick] = useState(0);
  const [studioSubView, setStudioSubView] = useState<StudioSubView>("jobs");
  const [mainView, setMainView] = useState<MainView>("studio");
  const [workMainView, setWorkMainView] = useState<WorkMainView>("agenda");
  const [sidebarWidth, setSidebarWidth] = useState(SIDEBAR_DEFAULT);
  const [editorWidth, setEditorWidth] = useState<number | null>(null);
  const [relationResult, setRelationResult] = useState<RelationSearchResult | null>(null);
  const [revealRequest, setRevealRequest] = useState<{ path: string; tick: number } | null>(null);
  const [explorerSearchActive, setExplorerSearchActive] = useState(false);
  const [searchReveal, setSearchReveal] = useState<
    (RevealTarget & { path: string }) | null
  >(null);
  const [activeProfile, setActiveProfile] = useState<CliProfile | null>(null);
  const [selectedJobId, setSelectedJobId] = useState<string | null>(null);
  const [viewingJobId, setViewingJobId] = useState<string | null>(null);
  const [showAllFolders, setShowAllFolders] = useState(false);

  const { profiles, loading: profilesLoading, save: saveProfile, remove: removeProfile } =
    useCliProfiles();
  const jobs = useJobs();
  useJobHarnessSync(profiles, root);

  // Dismiss the static boot splash (in index.html) once the first launch
  // finishes loading. The 400ms floor keeps it from flashing on warm starts.
  useEffect(() => {
    if (profilesLoading) return;
    const splash = document.getElementById("splash");
    if (!splash) return;
    const fade = window.setTimeout(() => {
      splash.classList.add("hide");
      const remove = window.setTimeout(() => splash.remove(), 400);
      splash.addEventListener("transitionend", () => {
        window.clearTimeout(remove);
        splash.remove();
      });
    }, 400);
    return () => window.clearTimeout(fade);
  }, [profilesLoading]);

  const workspaceRef = useRef<HTMLDivElement>(null);
  const editorPaneRef = useRef<HTMLElement>(null);

  const openFolder = async () => {
    const result = await window.api.openDirectory();
    if (result) setRoot(result);
  };

  const revealActiveFile = useCallback(() => {
    if (!activePath) return;
    if (root && activePath !== root && !activePath.startsWith(root + "/")) {
      const ancestor = commonAncestorDir(root, activePath);
      if (ancestor !== root) setRoot(ancestor);
    }
    setRevealRequest((r) => ({ path: activePath, tick: (r?.tick ?? 0) + 1 }));
  }, [activePath, root]);

  useEffect(() => {
    if (!activePath) setRevealRequest(null);
  }, [activePath]);

  // Remount the open remote terminal when the relay reconnects so it re-attaches.
  useEffect(
    () =>
      window.api.onRemoteConnectState((info) => {
        if (info.state === "connected") setRemoteReconnectTick((n) => n + 1);
        else if (info.state === "disconnected") setRemoteSession(null);
      }),
    []
  );

  // Forward the OS "network back" signal so the host re-joins the relay (and a
  // reconnecting client retries) immediately, instead of leaving the share
  // unreachable for up to ~a minute after a blip.
  useEffect(() => {
    const onOnline = () => void window.api.remoteNetworkOnline();
    window.addEventListener("online", onOnline);
    return () => window.removeEventListener("online", onOnline);
  }, []);

  useEffect(() => {
    void window.api.setProjectRoot(root);
    try {
      if (root) localStorage.setItem(EXPLORER_ROOT_KEY, root);
      else localStorage.removeItem(EXPLORER_ROOT_KEY);
    } catch {
      // localStorage may be unavailable in some sandboxed contexts
    }
  }, [root]);

  // Drop a restored root that no longer exists on disk.
  useEffect(() => {
    if (!root) return;
    let cancelled = false;
    void window.api.pathExists(root).then((ok) => {
      if (!cancelled && !ok) setRoot(null);
    });
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const [mdPreviewNonce, setMdPreviewNonce] = useState<Record<string, number>>({});

  const openFileTab = useCallback(async (path: string, opts?: { preview?: boolean }) => {
    if (opts?.preview) {
      setMdPreviewNonce((n) => ({ ...n, [path]: (n[path] ?? 0) + 1 }));
    }
    setMainView("editor");
    let alreadyOpen = false;
    setTabs((prev) => {
      if (prev.some((t) => t.path === path)) {
        alreadyOpen = true;
        return prev;
      }
      return [
        ...prev,
        { path, content: "", savedContent: "", error: null, loading: true },
      ];
    });
    setActivePath(path);
    if (alreadyOpen) return;
    try {
      const content = await window.api.readFileText(path);
      setTabs((prev) =>
        prev.map((t) =>
          t.path === path
            ? { ...t, content, savedContent: content, error: null, loading: false }
            : t
        )
      );
    } catch (e) {
      setTabs((prev) =>
        prev.map((t) =>
          t.path === path
            ? {
                ...t,
                content: "",
                savedContent: "",
                error: String(e),
                loading: false,
              }
            : t
        )
      );
    }
  }, []);

  // Reload open tabs when their file changes on disk externally. Clean tabs
  // reload silently (VS Code behavior); dirty tabs are left untouched so the
  // user's unsaved edits aren't clobbered. A self-write echoes back here but
  // is a no-op since the new content already equals the tab's content.
  useEffect(() => {
    return window.api.onFsChanged((paths) => {
      const changed = new Set(paths);
      for (const tab of tabsRef.current) {
        if (!changed.has(tab.path)) continue;
        if (tab.loading || tab.error) continue;
        if (tab.content !== tab.savedContent) continue;
        void window.api
          .readFileText(tab.path)
          .then((content) =>
            setTabs((prev) =>
              prev.map((x) =>
                x.path === tab.path &&
                x.content === x.savedContent &&
                x.content !== content
                  ? { ...x, content, savedContent: content }
                  : x
              )
            )
          )
          .catch((e) =>
            setTabs((prev) =>
              prev.map((x) =>
                x.path === tab.path ? { ...x, error: String(e) } : x
              )
            )
          );
      }
    });
  }, []);

  const openSearchMatch = useCallback(
    (path: string, m: SearchMatch) => {
      void openFileTab(path);
      setSearchReveal((prev) => ({
        path,
        line: m.line,
        col: m.col,
        len: m.len,
        nonce: (prev?.nonce ?? 0) + 1,
      }));
    },
    [openFileTab]
  );

  const updateTabContent = useCallback((path: string, value: string) => {
    setTabs((prev) =>
      prev.map((t) => (t.path === path ? { ...t, content: value } : t))
    );
  }, []);

  const saveTab = useCallback(
    async (path: string) => {
      const tab = tabs.find((t) => t.path === path);
      if (!tab || tab.error || tab.loading) return;
      if (tab.content === tab.savedContent) return;
      try {
        await window.api.writeFileText(path, tab.content);
        setTabs((prev) =>
          prev.map((t) =>
            t.path === path ? { ...t, savedContent: t.content } : t
          )
        );
      } catch (e) {
        alert(t("editor.saveFailed", { err: String(e) }));
      }
    },
    [tabs, t]
  );

  const closeTab = useCallback(
    (path: string) => {
      const tab = tabs.find((t) => t.path === path);
      if (tab && tab.content !== tab.savedContent && !tab.error && !tab.loading) {
        const ok = confirm(t("editor.unsavedConfirm", { name: basename(path) }));
        if (!ok) return;
      }
      const idx = tabs.findIndex((t) => t.path === path);
      if (idx < 0) return;
      const next = tabs.filter((t) => t.path !== path);
      setTabs(next);
      if (path === activePath) {
        const fallback = next[idx] ?? next[idx - 1] ?? null;
        setActivePath(fallback ? fallback.path : null);
        if (!fallback) {
          if (sidebarView === "work") setMainView("work");
          else if (sidebarView === "studio" && studioSubView === "explorer")
            setMainView("editor");
          else setMainView("studio");
        }
      }
    },
    [activePath, sidebarView, studioSubView, tabs, t]
  );

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      const cmd = e.metaKey || e.ctrlKey;
      if (cmd && e.key === "s") {
        if (activePath) {
          e.preventDefault();
          saveTab(activePath);
        }
      } else if (cmd && e.key === "w") {
        if (activePath) {
          e.preventDefault();
          closeTab(activePath);
        }
      } else if (cmd && e.key === "b") {
        e.preventDefault();
        setSidebarVisible((v) => !v);
      } else if (e.key === "Escape") {
        const active = document.activeElement;
        if (
          active instanceof HTMLElement &&
          (active.tagName === "BUTTON" || active.getAttribute("role") === "tab")
        ) {
          active.blur();
        }
      }
    };
    document.addEventListener("keydown", handler);
    return () => document.removeEventListener("keydown", handler);
  }, [activePath, closeTab, saveTab]);

  const onSidebarResize = useCallback((delta: number) => {
    setSidebarWidth((w) =>
      Math.max(SIDEBAR_MIN, Math.min(SIDEBAR_MAX, w + delta))
    );
  }, []);

  const onEditorResizeStart = useCallback(() => {
    if (editorWidth === null && editorPaneRef.current) {
      setEditorWidth(editorPaneRef.current.clientWidth);
    }
  }, [editorWidth]);

  const onEditorResize = useCallback(
    (delta: number) => {
      setEditorWidth((w) => {
        const workspace = workspaceRef.current;
        if (!workspace) return w;
        const sidebarUsed = sidebarVisible ? sidebarWidth : 0;
        const max = workspace.clientWidth - sidebarUsed - PANE_MIN;
        const base = w ?? editorPaneRef.current?.clientWidth ?? 600;
        return Math.max(PANE_MIN, Math.min(max, base + delta));
      });
    },
    [sidebarVisible, sidebarWidth]
  );

  const activeTab = tabs.find((t) => t.path === activePath) ?? null;
  const activeDirty =
    !!activeTab &&
    !activeTab.loading &&
    !activeTab.error &&
    activeTab.content !== activeTab.savedContent;

  const sidebarContent = useMemo(() => {
    if (sidebarView === "studio") {
      return (
        <>
          <div className="studio-subtabs" role="tablist">
            <button
              role="tab"
              aria-selected={studioSubView === "jobs"}
              className={`studio-subtab${studioSubView === "jobs" ? " active" : ""}`}
              onClick={() => {
                setStudioSubView("jobs");
                setMainView("studio");
              }}
              title={t("studio.sub.jobs.tip")}
            >
              <i className="codicon codicon-list-unordered" />
              <span>{t("studio.sub.jobs")}</span>
            </button>
            <button
              role="tab"
              aria-selected={studioSubView === "explorer"}
              className={`studio-subtab${studioSubView === "explorer" ? " active" : ""}`}
              onClick={() => {
                setStudioSubView("explorer");
                setMainView("editor");
              }}
              title={t("sidebar.tab.explorer")}
            >
              <i className="codicon codicon-files" />
              <span>{t("sidebar.tab.explorer")}</span>
            </button>
          </div>
          {studioSubView === "jobs" ? (
            <>
              <ActiveJobsSidebar
                jobs={jobs.jobs}
                profiles={profiles}
                projectRoot={root}
                selectedJobId={viewingJobId}
                showAllFolders={showAllFolders}
                onShowAllFoldersChange={setShowAllFolders}
                onSelectJob={(id) => {
                  setViewingJobId(id);
                  if (id) {
                    setSelectedJobId(id);
                    setMainView("studio");
                  }
                }}
                onClear={() => void jobs.clear()}
                onDelete={(id) => void jobs.remove(id)}
                onDeleteMany={(ids) => void jobs.removeMany(ids)}
                onUpdateDispatch={jobs.updateDispatch}
                onOpenFile={(path) => void openFileTab(path, { preview: true })}
              />
              <SkillsInUseList
                profiles={profiles}
                projectRoot={root}
                onOpen={openFileTab}
              />
              <MemoryFiles
                projectRoot={root}
                onOpenFile={(path) => void openFileTab(path)}
              />
            </>
          ) : (
            <>
              <div className="sidebar-header">
                <span>{t("sidebar.tab.explorer")}</span>
                <button
                  className="sidebar-action"
                  onClick={openFolder}
                >
                  {t("sidebar.openFolder")}
                </button>
              </div>
              {root ? (
                <>
                  <SearchPanel
                    root={root}
                    onOpenFile={(p) => void openFileTab(p)}
                    onOpenMatch={openSearchMatch}
                    onActiveChange={setExplorerSearchActive}
                  />
                  <div
                    className={`explorer-tree-host${
                      explorerSearchActive ? " hidden" : ""
                    }`}
                  >
                    <FileTree
                      root={root}
                      onFileOpen={openFileTab}
                      onChangeRoot={setRoot}
                      revealRequest={revealRequest}
                      onRevealActive={revealActiveFile}
                      revealDisabled={!activePath}
                      activePath={activePath}
                    />
                  </div>
                </>
              ) : (
                <div className="empty">{t("sidebar.noFolder")}</div>
              )}
            </>
          )}
        </>
      );
    }
    return null;
  }, [
    sidebarView,
    studioSubView,
    jobs,
    profiles,
    viewingJobId,
    root,
    openFileTab,
    openSearchMatch,
    explorerSearchActive,
    t,
    revealRequest,
    revealActiveFile,
    activePath,
  ]);

  return (
    <div className="app">
      <header className="titlebar">
        <div className="titlebar-traffic" />
        <button
          className="titlebar-action"
          onClick={() => setSidebarVisible((v) => !v)}
          title={t("titlebar.toggleSidebar")}
          aria-label={t("titlebar.toggleSidebar")}
        >
          <i className="codicon codicon-layout-sidebar-left" />
        </button>
        <img src={dripperLogo} className="titlebar-logo" alt="" />
        <div className="titlebar-title">
          {activeTab
            ? `${activeDirty ? "● " : ""}${basename(activeTab.path)}`
            : t("app.title")}
        </div>
        <div className="titlebar-spacer" />
      </header>
      <div className="workspace" ref={workspaceRef}>
        {sidebarVisible && (
          <>
            <aside className="sidebar" style={{ width: sidebarWidth }}>
              <div className="sidebar-tabs" role="tablist">
                <button
                  role="tab"
                  aria-selected={sidebarView === "studio"}
                  className={`sidebar-tab${sidebarView === "studio" ? " active" : ""}`}
                  onClick={() => {
                    setSidebarView("studio");
                    setMainView(studioSubView === "explorer" ? "editor" : "studio");
                  }}
                  title={t("studio.tabTip")}
                >
                  <i className="codicon codicon-rocket" />
                  <span>{t("sidebar.tab.studio")}</span>
                </button>
                <button
                  role="tab"
                  aria-selected={sidebarView === "work"}
                  className={`sidebar-tab${sidebarView === "work" ? " active" : ""}`}
                  onClick={() => {
                    setSidebarView("work");
                    setMainView("work");
                  }}
                  title={t("sidebar.tab.work.tooltip")}
                >
                  <i className="codicon codicon-graph" />
                  <span>{t("sidebar.tab.work")}</span>
                </button>
                <button
                  role="tab"
                  aria-selected={sidebarView === "remote"}
                  className={`sidebar-tab${sidebarView === "remote" ? " active" : ""}`}
                  onClick={() => setSidebarView("remote")}
                  title={t("remote.title")}
                >
                  <i className="codicon codicon-remote" />
                  <span>{t("remote.tab")}</span>
                </button>
              </div>
              {sidebarContent}
              {/* Always mounted so the WORK panel loads once at startup and
                  survives sidebar tab switches; hidden via display only. */}
              <WorkPanel hidden={sidebarView !== "work"} />
              {sidebarView === "remote" && (
                <RemotePanel open={remoteSession} onOpen={setRemoteSession} />
              )}
              <div
                className="sidebar-footer"
                role="group"
                aria-label={t("sidebar.lang.label")}
              >
                <span className="sidebar-footer-label">{t("sidebar.lang.label")}</span>
                <div className="sidebar-lang-toggle">
                  <button
                    className={`sidebar-lang-btn${locale === "en" ? " active" : ""}`}
                    onClick={() => setLocale("en")}
                    aria-pressed={locale === "en"}
                  >
                    {t("sidebar.lang.en")}
                  </button>
                  <button
                    className={`sidebar-lang-btn${locale === "ko" ? " active" : ""}`}
                    onClick={() => setLocale("ko")}
                    aria-pressed={locale === "ko"}
                  >
                    {t("sidebar.lang.ko")}
                  </button>
                </div>
              </div>
            </aside>
            <Resizer orientation="vertical" onDrag={onSidebarResize} />
          </>
        )}
        <section
          className="editor-pane"
          ref={editorPaneRef}
          style={
            editorWidth !== null
              ? { flex: `0 0 ${editorWidth}px` }
              : undefined
          }
        >
          {mainView === "studio" && (
            <div
              className="editor-pane-global"
              style={{
                display: "flex",
                flexDirection: "column",
                flex: 1,
                minHeight: 0,
              }}
            >
              {root ? (
                (() => {
                  const detailJob =
                    viewingJobId
                      ? jobs.jobs.find((j) => j.id === viewingJobId) ?? null
                      : null;
                  return (
                    <>
                      <div
                        style={{
                          display: detailJob ? "none" : "flex",
                          flexDirection: "column",
                          flex: 1,
                          minHeight: 0,
                        }}
                      >
                        <Pulse
                          projectRoot={root}
                          profiles={profiles}
                          jobs={scopeJobsByFolder(
                            jobs.jobs,
                            root,
                            showAllFolders
                          )}
                          selectedJobId={selectedJobId}
                          showAllFolders={showAllFolders}
                        />
                      </div>
                      {detailJob && (
                        <JobDetail
                          job={detailJob}
                          profiles={profiles}
                          projectRoot={root}
                          onBack={() => {
                            setViewingJobId(null);
                            setSelectedJobId(null);
                          }}
                          onOpenFile={(path) =>
                            void openFileTab(path, { preview: true })
                          }
                        />
                      )}
                    </>
                  );
                })()
              ) : (
                <div className="empty editor-empty">
                  <div className="editor-empty-title">{t("studio.empty.title")}</div>
                  <div className="editor-empty-hint">
                    <button className="acm-btn primary" onClick={openFolder}>
                      {t("sidebar.openFolder")}
                    </button>
                  </div>
                </div>
              )}
            </div>
          )}
          {/* Always mounted so JIRA/Confluence/Files load once at startup and
              survive tab switches; visibility is toggled with display only. */}
          <div
            className="editor-pane-work"
            style={{
              display: mainView === "work" ? "flex" : "none",
              flexDirection: "column",
              flex: 1,
              minHeight: 0,
            }}
          >
            <div className="work-main-tabs" role="tablist">
              <button
                role="tab"
                aria-selected={workMainView === "agenda"}
                className={`work-main-tab${workMainView === "agenda" ? " active" : ""}`}
                onClick={() => setWorkMainView("agenda")}
              >
                <i className="codicon codicon-checklist" />
                <span>{t("work.tab.agenda")}</span>
              </button>
              <button
                role="tab"
                aria-selected={workMainView === "graph"}
                className={`work-main-tab${workMainView === "graph" ? " active" : ""}`}
                onClick={() => setWorkMainView("graph")}
              >
                <i className="codicon codicon-graph" />
                <span>{t("work.tab.similarity")}</span>
              </button>
            </div>
            <div className="editor-body work-graph-host">
              <div
                style={{
                  display: workMainView === "agenda" ? "flex" : "none",
                  flex: 1,
                  minWidth: 0,
                  height: "100%",
                }}
              >
                <WorkAgendaView
                  onRelationFound={(result) => {
                    setRelationResult(result);
                    setWorkMainView("graph");
                  }}
                />
              </div>
              <div
                style={{
                  display: workMainView === "graph" ? "flex" : "none",
                  flex: 1,
                  minWidth: 0,
                  height: "100%",
                }}
              >
                <RelationView
                  result={relationResult}
                  onClear={() => setRelationResult(null)}
                />
              </div>
            </div>
          </div>
          {mainView === "editor" && (
            <>
              <TabBar
                tabs={tabs.map((t) => ({
                  path: t.path,
                  name: basename(t.path),
                  dirty: !t.loading && !t.error && t.content !== t.savedContent,
                }))}
                activePath={activePath}
                onSelect={setActivePath}
                onClose={closeTab}
              />
              <div className="editor-body">
                {activeTab ? (
                  activeTab.error ? (
                    <div className="viewer-error">
                      <div className="viewer-error-path">{activeTab.path}</div>
                      {activeTab.error}
                    </div>
                  ) : activeTab.loading ? (
                    <div className="empty">{t("editor.loading")}</div>
                  ) : (
                    <FileViewer
                      key={`${activeTab.path}:${mdPreviewNonce[activeTab.path] ?? 0}`}
                      path={activeTab.path}
                      content={activeTab.content}
                      onChange={(v) => updateTabContent(activeTab.path, v)}
                      onOpenFile={(p) => void openFileTab(p)}
                      reveal={
                        searchReveal && searchReveal.path === activeTab.path
                          ? searchReveal
                          : null
                      }
                    />
                  )
                ) : (
                  <div className="empty editor-empty">
                    <div className="editor-empty-title">
                      {t("editor.empty.noFile")}
                    </div>
                    <div className="editor-empty-hint">
                      {t("editor.empty.hint")}
                    </div>
                  </div>
                )}
              </div>
            </>
          )}
        </section>
        <Resizer
          orientation="vertical"
          onDragStart={onEditorResizeStart}
          onDrag={onEditorResize}
        />
        <section className="terminal-pane">
          {root ? (
            <>
              {/* Local terminals stay mounted (hidden) while a remote session is
                  open — unmounting would kill their daemon sessions. */}
              <div
                className={`terminal-pane-local${
                  remoteSession ? " hidden" : ""
                }`}
              >
                <TerminalTabs
                  root={root}
                  profiles={profiles}
                  loading={profilesLoading}
                  save={saveProfile}
                  remove={removeProfile}
                  onChangeRoot={setRoot}
                  onActiveProfileChange={setActiveProfile}
                  onCreateJob={jobs.create}
                  onUpdateDispatch={jobs.updateDispatch}
                  onJobCreated={(id) => {
                    setSelectedJobId(id);
                    setViewingJobId(null);
                  }}
                />
              </div>
              {remoteSession && (
                <RemoteTerminalView
                  session={remoteSession}
                  reconnectTick={remoteReconnectTick}
                  onClose={() => setRemoteSession(null)}
                />
              )}
            </>
          ) : (
            <>
              <div className="panel-header">
                <span className="panel-title">{t("terminal.title")}</span>
              </div>
              <div className="panel-body">
                <div className="empty">{t("terminal.empty")}</div>
              </div>
            </>
          )}
        </section>
      </div>
      <footer className="statusbar">
        <span className="statusbar-item">{root ?? t("statusbar.noFolder")}</span>
        <button
          className="statusbar-action"
          onClick={openFolder}
          aria-label={t("sidebar.openFolder")}
        >
          <i className="codicon codicon-folder-opened" />
          <span>{t("sidebar.openFolder")}</span>
        </button>
        <span className="statusbar-spacer" />
        {activeDirty && (
          <span className="statusbar-item">{t("statusbar.modified")}</span>
        )}
        <span className="statusbar-item">
          {activeProfile
            ? activeProfile.label === activeProfile.cmd
              ? activeProfile.label
              : `${activeProfile.label} · ${activeProfile.cmd}`
            : "—"}
        </span>
      </footer>
    </div>
  );
}
