import { useCallback, useEffect, useRef, useState } from "react";
import { FileTree, basename } from "./FileTree";
import { TerminalTabs } from "./TerminalTabs";
import { FileViewer } from "./FileViewer";
import { TabBar } from "./TabBar";
import { Resizer } from "./Resizer";
import { GlobalPanel } from "./GlobalPanel";
import { AgentContextMap } from "./AgentContextMap";
import { WorkPanel } from "./WorkPanel";
import { RelationView } from "./RelationView";
import { WorkAgendaView } from "./WorkAgendaView";
import type { HarnessAgent, RelationSearchResult } from "./global";
import dripperLogo from "./assets/dripper.svg";
import { useLocale } from "./i18n/LocaleContext";
import "./monaco-setup";
import "./App.css";

type SidebarView = "explorer" | "global" | "work";
type MainView = "editor" | "global" | "work";
type WorkMainView = "agenda" | "graph";

interface Tab {
  path: string;
  content: string;
  savedContent: string;
  error: string | null;
  loading: boolean;
}

const SIDEBAR_DEFAULT = 280;
const SIDEBAR_MIN = 160;
const SIDEBAR_MAX = 600;
const PANE_MIN = 240;

export default function App() {
  const { locale, setLocale, t } = useLocale();
  const [root, setRoot] = useState<string | null>(null);
  const [tabs, setTabs] = useState<Tab[]>([]);
  const [activePath, setActivePath] = useState<string | null>(null);
  const [sidebarVisible, setSidebarVisible] = useState(true);
  const [sidebarView, setSidebarView] = useState<SidebarView>("explorer");
  const [mainView, setMainView] = useState<MainView>("editor");
  const [workMainView, setWorkMainView] = useState<WorkMainView>("agenda");
  const [sidebarWidth, setSidebarWidth] = useState(SIDEBAR_DEFAULT);
  const [editorWidth, setEditorWidth] = useState<number | null>(null);
  const [relationResult, setRelationResult] = useState<RelationSearchResult | null>(null);
  const [agent, setAgent] = useState<HarnessAgent>("claude");
  const [revealRequest, setRevealRequest] = useState<{ path: string; tick: number } | null>(null);
  const [globalMounted, setGlobalMounted] = useState(false);

  const workspaceRef = useRef<HTMLDivElement>(null);
  const editorPaneRef = useRef<HTMLElement>(null);

  const openFolder = async () => {
    const result = await window.api.openDirectory();
    if (result) {
      setRoot(result);
      await window.api.setProjectRoot(result);
    }
  };

  const revealActiveFile = useCallback(() => {
    if (!activePath) return;
    setRevealRequest((r) => ({ path: activePath, tick: (r?.tick ?? 0) + 1 }));
  }, [activePath]);

  useEffect(() => {
    void window.api.setProjectRoot(root);
  }, [root]);

  useEffect(() => {
    if (mainView === "global") setGlobalMounted(true);
  }, [mainView]);

  const openFileTab = useCallback(async (path: string) => {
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
        alert(`Save failed: ${e}`);
      }
    },
    [tabs]
  );

  const closeTab = useCallback(
    (path: string) => {
      const tab = tabs.find((t) => t.path === path);
      if (tab && tab.content !== tab.savedContent && !tab.error && !tab.loading) {
        const ok = confirm(
          `${basename(path)} has unsaved changes. Close without saving?`
        );
        if (!ok) return;
      }
      setTabs((prev) => {
        const idx = prev.findIndex((t) => t.path === path);
        if (idx < 0) return prev;
        const next = prev.filter((t) => t.path !== path);
        if (path === activePath) {
          const fallback = next[idx] ?? next[idx - 1] ?? null;
          setActivePath(fallback ? fallback.path : null);
          if (!fallback) {
            if (sidebarView === "global") setMainView("global");
            else if (sidebarView === "work") setMainView("work");
          }
        }
        return next;
      });
    },
    [activePath, sidebarView, tabs]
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
        // Pressing ESC switches Chromium into keyboard-mode for the
        // currently focused element, so any button still holding focus
        // from a prior mouse click will start matching :focus-visible.
        // Drop focus on ESC so the ring goes away — matches VS Code.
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
      </header>
      <div className="workspace" ref={workspaceRef}>
        {sidebarVisible && (
          <>
            <aside className="sidebar" style={{ width: sidebarWidth }}>
              <div className="sidebar-tabs" role="tablist">
                <button
                  role="tab"
                  aria-selected={sidebarView === "explorer"}
                  className={`sidebar-tab${sidebarView === "explorer" ? " active" : ""}`}
                  onClick={() => {
                    setSidebarView("explorer");
                    setMainView("editor");
                  }}
                  title={t("sidebar.tab.explorer")}
                >
                  <i className="codicon codicon-files" />
                  <span>{t("sidebar.tab.explorer")}</span>
                </button>
                <button
                  role="tab"
                  aria-selected={sidebarView === "global"}
                  className={`sidebar-tab${sidebarView === "global" ? " active" : ""}`}
                  onClick={() => {
                    setSidebarView("global");
                    setMainView("global");
                  }}
                  title={t("sidebar.tab.studio.tooltip")}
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
              </div>
              {sidebarView === "explorer" ? (
                <>
                  <div className="sidebar-header">
                    <span>{t("sidebar.tab.explorer")}</span>
                    <button
                      className="sidebar-action"
                      onClick={openFolder}
                      title={t("sidebar.openFolder")}
                    >
                      {t("sidebar.openFolder")}
                    </button>
                  </div>
                  {root ? (
                    <FileTree
                      root={root}
                      onFileOpen={openFileTab}
                      revealRequest={revealRequest}
                      onRevealActive={revealActiveFile}
                      revealDisabled={!activePath}
                    />
                  ) : (
                    <div className="empty">{t("sidebar.noFolder")}</div>
                  )}
                </>
              ) : sidebarView === "global" ? (
                <GlobalPanel
                  agent={agent}
                  onAgentChange={setAgent}
                  projectRoot={root}
                  onOpenFile={openFileTab}
                  revealRequest={revealRequest}
                  onRevealActive={revealActiveFile}
                  revealDisabled={!activePath}
                />
              ) : (
                <WorkPanel />
              )}
              <div className="sidebar-footer" role="group" aria-label={t("sidebar.lang.label")}>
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
          {mainView === "work" && (
            <>
              <div className="work-main-tabs" role="tablist">
                <button
                  role="tab"
                  aria-selected={workMainView === "agenda"}
                  className={`work-main-tab${workMainView === "agenda" ? " active" : ""}`}
                  onClick={() => setWorkMainView("agenda")}
                >
                  <i className="codicon codicon-checklist" />
                  <span>Agenda</span>
                </button>
                <button
                  role="tab"
                  aria-selected={workMainView === "graph"}
                  className={`work-main-tab${workMainView === "graph" ? " active" : ""}`}
                  onClick={() => setWorkMainView("graph")}
                >
                  <i className="codicon codicon-graph" />
                  <span>Similarity</span>
                </button>
              </div>
              <div className="editor-body work-graph-host">
                {workMainView === "agenda" ? (
                  <WorkAgendaView
                    onRelationFound={(result) => {
                      setRelationResult(result);
                      setWorkMainView("graph");
                    }}
                  />
                ) : (
                  <RelationView
                    result={relationResult}
                    onClear={() => setRelationResult(null)}
                  />
                )}
              </div>
            </>
          )}
          {globalMounted && (
            <div
              className="editor-pane-global"
              style={{
                display: mainView === "global" ? "flex" : "none",
                flexDirection: "column",
                flex: 1,
                minHeight: 0,
              }}
            >
              <AgentContextMap agent={agent} projectRoot={root} onOpenFile={openFileTab} />
            </div>
          )}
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
                <div className="empty">Loading…</div>
              ) : (
                <FileViewer
                  path={activeTab.path}
                  content={activeTab.content}
                  onChange={(v) => updateTabContent(activeTab.path, v)}
                />
              )
            ) : (
              <div className="empty editor-empty">
                <div className="editor-empty-title">Dripper</div>
                <div className="editor-empty-hint">
                  Open a folder, then click a file to start editing.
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
            <TerminalTabs root={root} />
          ) : (
            <>
              <div className="panel-header">
                <span className="panel-title">TERMINAL</span>
              </div>
              <div className="panel-body">
                <div className="empty">Open a folder to start the terminal</div>
              </div>
            </>
          )}
        </section>
      </div>
      <footer className="statusbar">
        <span className="statusbar-item">{root ?? "No folder"}</span>
        <span className="statusbar-spacer" />
        {activeDirty && <span className="statusbar-item">● Modified</span>}
        <span className="statusbar-item">
          {activeTab ? activeTab.path : "—"}
        </span>
      </footer>
    </div>
  );
}
