import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { HarnessEvent } from "./global";

type Unlisten = () => void;

function tauriInvoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  return invoke<T>(command, args);
}

function toBytes(data: ArrayBuffer | Uint8Array): number[] {
  const view = data instanceof Uint8Array ? data : new Uint8Array(data);
  return Array.from(view);
}

async function onEvent<T>(event: string, cb: (payload: T) => void): Promise<Unlisten> {
  return listen<T>(event, (ev) => cb(ev.payload));
}

const api = {
  openDirectory: (): Promise<string | null> => tauriInvoke("open_directory"),
  readDir: (path: string) => tauriInvoke("read_dir", { path }),
  readFileText: (path: string) => tauriInvoke("read_file_text", { path }),
  writeFileText: (path: string, content: string) =>
    tauriInvoke("write_file_text", { path, content }),
  createFile: (path: string) => tauriInvoke("create_file", { path }),
  createFolder: (path: string) => tauriInvoke("create_folder", { path }),
  rename: (from: string, to: string) => tauriInvoke("rename_path", { from, to }),
  deletePath: (path: string) => tauriInvoke("delete_path", { path }),
  revealInFinder: (path: string) => tauriInvoke("reveal_in_finder", { path }),
  pathExists: (path: string) => tauriInvoke("path_exists", { path }),
  getPathForFile: (file: File): string =>
    (file as File & { path?: string }).path ?? file.name,

  getClaudeConfig: (projectRoot: string | null) =>
    tauriInvoke("get_claude_config", { projectRoot }),
  getCursorConfig: (projectRoot: string | null) =>
    tauriInvoke("get_cursor_config", { projectRoot }),

  getIntegrationCapabilities: () => tauriInvoke("get_integration_capabilities"),
  listIntegrationConnections: () => tauriInvoke("list_integration_connections"),
  saveIntegrationConnection: (args: unknown) =>
    tauriInvoke("save_integration_connection", { args }),
  disconnectIntegration: (source: string) =>
    tauriInvoke("disconnect_integration", { source }),
  getConnectionSecret: (source: string) =>
    tauriInvoke("get_connection_secret", { source }),
  openExternalUrl: (url: string) => tauriInvoke("open_external_url", { url }),
  listConfluenceSpaces: () => tauriInvoke("list_confluence_spaces"),
  setConfluenceSpaceFilter: (spaceKeys: string[]) =>
    tauriInvoke("set_confluence_space_filter", { spaceKeys }),
  listJiraProjects: () => tauriInvoke("list_jira_projects"),
  setJiraProjectFilter: (projectKeys: string[]) =>
    tauriInvoke("set_jira_project_filter", { projectKeys }),
  pickOneDriveFolders: () => tauriInvoke("pick_onedrive_folders"),
  openOneDriveApp: () => tauriInvoke("open_onedrive_app"),
  resetWorkData: () => tauriInvoke("reset_work_data"),
  getWorkSchema: () => tauriInvoke("get_work_schema"),
  searchWork: (args: unknown) => tauriInvoke("search_work", { args }),
  getWorkAgenda: (args: unknown) => tauriInvoke("get_work_agenda", { args }),
  syncWork: (args: unknown = {}) => tauriInvoke("sync_work", { args }),
  backfillEmbeddings: () => tauriInvoke("backfill_embeddings"),
  semanticSearch: (args: unknown) => tauriInvoke("semantic_search", { args }),
  rebuildClusters: () => tauriInvoke("rebuild_clusters"),
  listClusters: () => tauriInvoke("list_clusters"),
  clusterMembers: (clusterId: number) =>
    tauriInvoke("cluster_members", { clusterId }),
  summarizeClusters: (args: unknown = {}) =>
    tauriInvoke("summarize_clusters", { args }),
  relabelClusters: () => tauriInvoke("relabel_clusters"),
  relationSearch: (args: unknown) => tauriInvoke("relation_search", { args }),

  setProjectRoot: (root: string | null) => tauriInvoke("set_project_root", { root }),
  harnessListSessions: (agent: string, projectRoot: string | null) =>
    tauriInvoke("harness_list_sessions", { agent, projectRoot }),
  onHarnessActivity: (
    agent: string,
    projectRoot: string | null,
    cb: (ev: HarnessEvent) => void
  ) => {
    let disposeEvent: Unlisten | null = null;
    let subId: string | null = null;
    let cancelled = false;
    const pendingPayloads: Array<{ subId: string; ev: HarnessEvent }> = [];
    const cleanup = () => {
      if (disposeEvent) {
        disposeEvent();
        disposeEvent = null;
      }
      if (subId) {
        const id = subId;
        subId = null;
        void tauriInvoke("harness_unsubscribe", { id });
      }
    };
    const flushPending = () => {
      if (!subId) return;
      for (const payload of pendingPayloads.splice(0)) {
        if (payload.subId === subId) cb(payload.ev);
      }
    };
    void onEvent<{ subId: string; ev: HarnessEvent }>("harness:event", (payload) => {
      if (!subId) {
        pendingPayloads.push(payload);
        return;
      }
      if (payload.subId === subId) cb(payload.ev);
    }).then((unlisten) => {
      if (cancelled) {
        unlisten();
        return;
      }
      disposeEvent = unlisten;
      void tauriInvoke<string>("harness_subscribe", { agent, projectRoot }).then((id) => {
        subId = id;
        if (cancelled) {
          cleanup();
          return;
        }
        flushPending();
      });
    });
    return () => {
      cancelled = true;
      cleanup();
    };
  },
  createResource: (args: unknown) => tauriInvoke("create_resource", { args }),
  projectReadSpec: (projectRoot: string) =>
    tauriInvoke("project_read_spec", { projectRoot }),
  projectWriteSpec: (projectRoot: string, body: string) =>
    tauriInvoke("project_write_spec", { projectRoot, body }),
  projectInit: (projectRoot: string) => tauriInvoke("project_init", { projectRoot }),
  projectBootstrapSeed: (projectRoot: string, agent: string) =>
    tauriInvoke("project_bootstrap_seed", { projectRoot, agent }),
  projectScanGraph: (projectRoot: string | null, agent: string) =>
    tauriInvoke("project_scan_graph", { projectRoot, agent }),
  saveClipboardImage: (data: ArrayBuffer | Uint8Array, ext: string) =>
    tauriInvoke("save_clipboard_image", { data: toBytes(data), ext }),
  localeGet: () => tauriInvoke("locale_get"),
  localeSet: (locale: "en" | "ko") => tauriInvoke("locale_set", { locale }),

  ptySpawn: (args: unknown) => tauriInvoke("pty_spawn", { args }),
  ptyWrite: (sessionId: string, data: string) =>
    tauriInvoke("pty_write", { sessionId, data }),
  ptyResize: (sessionId: string, cols: number, rows: number) =>
    tauriInvoke("pty_resize", { sessionId, cols, rows }),
  ptyKill: (sessionId: string) => tauriInvoke("pty_kill", { sessionId }),
  onPtyData: (sessionId: string, cb: (data: string) => void) => {
    let dispose: Unlisten | null = null;
    void onEvent<string>(`pty:${sessionId}:data`, cb).then((unlisten) => {
      dispose = unlisten;
    });
    return () => dispose?.();
  },
  onPtyExit: (
    sessionId: string,
    cb: (info: { exitCode: number; signal?: number }) => void
  ) => {
    let dispose: Unlisten | null = null;
    void onEvent<{ exitCode: number; signal?: number }>(`pty:${sessionId}:exit`, cb).then(
      (unlisten) => {
        dispose = unlisten;
      }
    );
    return () => dispose?.();
  },
  onSyncStates: (cb: (states: never) => void) => {
    let dispose: Unlisten | null = null;
    void onEvent<never>("work:sync_states", cb).then((unlisten) => {
      dispose = unlisten;
    });
    return () => dispose?.();
  },
  onWorkDataChanged: (cb: () => void) => {
    let dispose: Unlisten | null = null;
    void onEvent<undefined>("work:data_changed", () => cb()).then((unlisten) => {
      dispose = unlisten;
    });
    return () => dispose?.();
  },
  onClusterLabeled: (cb: (event: never) => void) => {
    let dispose: Unlisten | null = null;
    void onEvent<never>("work:cluster_labeled", cb).then((unlisten) => {
      dispose = unlisten;
    });
    return () => dispose?.();
  },
};

window.api = api as typeof window.api;
