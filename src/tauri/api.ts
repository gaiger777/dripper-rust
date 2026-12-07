import { ipcRenderer, webUtils } from "./ipcRenderer";

export interface DirEntryInfo {
  name: string;
  path: string;
  is_dir: boolean;
  is_empty?: boolean;
}

export interface SearchMatch {
  line: number;
  col: number;
  len: number;
  preview: string;
  previewCol: number;
}

export interface SearchFileResult {
  path: string;
  matchCount: number;
}

export interface WorkspaceSearchResult {
  nameMatches: string[];
  contentMatches: SearchFileResult[];
  truncated: boolean;
}

export interface PptExportSection {
  heading: string;
  badge?: string;
  body: string;
}

export interface PptExportArgs {
  title: string;
  subtitle: string;
  sections: PptExportSection[];
  defaultFileName: string;
}

export interface PtySpawnArgs {
  cwd: string;
  cmd: string;
  args: string[];
  cols: number;
  rows: number;
  profileId?: string;
  claudeStatus?: boolean;
}

export interface ClaudeStatus {
  sessionId: string | null;
  tokens: number;
  windowSize: number;
  usedPct: number | null;
}

export interface DaemonSessionMeta {
  key: string;
  profileId?: string;
  cwd: string;
  cmd: string;
  args: string[];
  status: "running" | "exited";
  createdAt: number;
  lastActivityAt: number;
  exitCode?: number;
}

export interface ClaudeFileRef {
  name: string;
  path: string;
}

export interface AppSettings {
  maxJobs: number;
  pulseWindowMin: number;
  tapeMax: number;
  historyMax: number;
  skillsMax: number;
}

export interface ClaudePluginInfo {
  name: string;
  description: string | null;
  category: string | null;
  author: string | null;
  homepage: string | null;
  source: unknown;
}

export interface ClaudeMarketplace {
  key: string;
  name: string;
  description: string | null;
  source: unknown;
  manifestPath: string | null;
  installLocation: string | null;
  lastUpdated: string | null;
  plugins: ClaudePluginInfo[];
}

export interface ClaudeScopeInfo {
  scope: "global" | "project";
  root: string;
  exists: boolean;
  settingsPath: string | null;
  settingsLocalPath: string | null;
  claudeMdPath: string | null;
  agents: ClaudeFileRef[];
  commands: ClaudeFileRef[];
  skills: ClaudeFileRef[];
  marketplaces: ClaudeMarketplace[];
  enabledPlugins: string[];
}

export interface MemoryFileInfo {
  path: string;
  scope: "user" | "project" | "local" | "automem";
  tokens: number;
  sections: { heading: string; tokens: number }[];
  brokenRefs: string[];
}

export interface MemoryOptimizeResult {
  ok: boolean;
  original: string;
  findings: {
    kind: "duplicate" | "discoverable" | "verbose" | "stale" | "conflict";
    section: string;
    original: string;
    replacement: string;
    reason: string;
    saved: number;
  }[];
  dropped: number;
  error: string | null;
}

export interface ClaudeConfig {
  global: ClaudeScopeInfo;
  project: ClaudeScopeInfo | null;
}

export interface CursorFileRef {
  name: string;
  path: string;
  kind: "file" | "directory";
}

export interface CursorScopeInfo {
  scope: "global" | "project";
  root: string;
  exists: boolean;
  configPath: string | null;
  agentsMdPath: string | null;
  skillsRoot: string | null;
  rulesRoot: string | null;
  extensionsPath: string | null;
  pluginsLocalPath: string | null;
  skills: CursorFileRef[];
  rules: CursorFileRef[];
}

export interface CursorConfig {
  global: CursorScopeInfo;
  project: CursorScopeInfo | null;
}

export type WorkSource =
  | "jira"
  | "confluence"
  | "onedrive";

export type SyncMode = "all" | "latest" | "days";

export type WorkItemType = "issue" | "page" | "file";

export interface IntegrationCapability {
  source: WorkSource;
  label: string;
  authMode: "oauth" | "api_token" | "imap" | "vendor_api" | "unconfirmed";
  status: "ready" | "needs_admin" | "needs_config";
  readModels: WorkItemType[];
  notes: string[];
}

export interface IntegrationConnection {
  id: string;
  source: WorkSource;
  label: string;
  baseUrl: string | null;
  cloudId: string | null;
  tenantId: string | null;
  clientId: string | null;
  accountHint: string | null;
  hasSecret: boolean;
  hasOauth: boolean;
  selectedSpaceKeys: string[];
  createdAt: string;
  updatedAt: string;
}

export interface ConfluenceSpace {
  id: string;
  key: string;
  name: string;
  type: "global" | "personal";
  status: "current" | "archived";
}

export interface JiraProject {
  id: string;
  key: string;
  name: string;
}

export interface SaveIntegrationConnectionArgs {
  source: WorkSource;
  label: string;
  baseUrl?: string | null;
  cloudId?: string | null;
  tenantId?: string | null;
  clientId?: string | null;
  accountHint?: string | null;
  accessToken?: string | null;
}

export interface WorkItem {
  id: string;
  source: WorkSource;
  type: WorkItemType;
  title: string;
  summary: string;
  content: string;
  url: string | null;
  author: string | null;
  externalId: string;
  updatedAt: string | null;
  createdAt: string;
  metadata: Record<string, unknown>;
}

export interface WorkRelation {
  id: string;
  fromItemId: string;
  toItemId: string;
  type:
    | "mentions"
    | "attached_to"
    | "same_topic"
    | "authored_by"
    | "references"
    | "follow_up";
  status: "confirmed" | "suggested" | "dismissed";
  reason: string;
  confidence: number;
  createdAt: string;
}

export interface SyncState {
  source: WorkSource;
  lastSyncAt: string | null;
  cursor: string | null;
  status: "idle" | "syncing" | "ok" | "needs_config" | "error";
  message: string | null;
  progressCurrent: number | null;
  progressTotal: number | null;
}

export interface WorkSearchArgs {
  query?: string;
  source?: WorkSource | "all";
  type?: WorkItemType | "all";
  limit?: number;
}

export type AgendaSectionKey = "jira" | "confluence" | "onedrive";

export interface SourceFilter {
  search?: string;
  statuses?: string[] | null;
  offset?: number;
  limit?: number;
}

export interface WorkAgendaArgs {
  globalSearch?: string | null;
  filters?: Partial<Record<AgendaSectionKey, SourceFilter>>;
}

export interface AgendaCluster {
  clusterId: number | null;
  label: string;
  itemIds: string[];
}

export interface AgendaSection {
  key: AgendaSectionKey;
  label: string;
  itemIds: string[];
  clusters: AgendaCluster[];
  statusCounts: Record<string, number>;
  total: number;
  hasMore: boolean;
}

export interface WorkAgenda {
  globalSearch: string | null;
  generatedAt: string;
  sections: AgendaSection[];
  items: Record<string, WorkItem>;
  relations: WorkRelation[];
  clusterSummaries: Record<number, string | null>;
}

export interface WorkSearchResult {
  items: WorkItem[];
  relations: WorkRelation[];
  syncStates: SyncState[];
  totalItems?: number;
}

export interface WorkSyncResult {
  source: WorkSource;
  imported: number;
  relations: number;
  status: SyncState["status"];
  message: string | null;
}

export interface RelationSearchArgs {
  itemIds: string[];
  topK?: number;
  excludeSelected?: boolean;
  maxDistance?: number;
  sources?: WorkSource[];
}

export interface RelationSearchHit {
  item: WorkItem;
  distance: number;
}

export interface RelationSearchResult {
  selected: WorkItem[];
  related: RelationSearchHit[];
}

export type HarnessAgent = "claude" | "cursor" | "agy" | "codex";

export type CliFormat = "claude" | "cursor" | "agy" | "single-file" | "none";

export interface CliProfile {
  id: string;
  label: string;
  cmd: string;
  args: string[];
  mdRoot: string | null;
  format: CliFormat;
  builtin: boolean;
  order: number;
  headlessArgs: string[];
}

export type JobType = "bug" | "feature" | "improvement" | "other";
export type DispatchMode = "manual" | "auto" | "parallel" | "sequential";
export type DispatchStatus =
  | "queued"
  | "running"
  | "done"
  | "stopped"
  | "error"
  | "skipped";

export interface RouterDecision {
  dispatch: string[];
  reason: string;
  instructions: Record<string, string>;
  mode: "sequential" | "parallel";
}

export interface JobDispatch {
  profileId: string;
  instruction: string;
  status: DispatchStatus;
  startedAt: string | null;
  endedAt: string | null;
}

export interface Job {
  id: string;
  createdAt: string;
  type: JobType;
  request: string;
  mode: DispatchMode;
  router: {
    profileId: string;
    decisionRaw: string;
    decision: RouterDecision | null;
    error: string | null;
    ms: number;
  } | null;
  dispatches: JobDispatch[];
}

export interface CreateJobArgs {
  type: JobType;
  request: string;
  mode: DispatchMode;
  manualTargets?: string[];
  routerProfileId?: string | null;
  projectRoot: string;
  langDirective?: string;
}

export interface HarnessSession {
  agent: HarnessAgent;
  sessionId: string;
  jsonlPath: string;
  startedAt: string;
  updatedAt: string;
  lineCount: number;
}

export type HarnessResourceKind =
  | "skill"
  | "agent"
  | "command"
  | "claudemd"
  | "agentsmd";

export type CreatableResourceKind = HarnessResourceKind | "rule";

export type HarnessEvent =
  | {
      kind: "live";
      agent: HarnessAgent;
      sessionId: string;
      resourceKind: "skill" | "agent" | "command";
      name: string;
      path: string | null;
      at: string;
    }
  | {
      kind: "touched";
      agent: HarnessAgent;
      resourceKind: HarnessResourceKind;
      path: string;
      at: string;
    }
  | {
      kind: "user_prompt";
      agent: HarnessAgent;
      sessionId: string;
      text: string;
      at: string;
    }
  | { kind: "session_active"; agent: HarnessAgent; sessionId: string; at: string }
  | { kind: "session_started"; agent: HarnessAgent; sessionId: string; at: string }
  | { kind: "session_ended"; agent: HarnessAgent; sessionId: string; at: string }
  | { kind: "turn_ended"; agent: HarnessAgent; sessionId: string; at: string };

export interface CreateResourceArgs {
  agent: HarnessAgent;
  scope: "global" | "project";
  kind: CreatableResourceKind;
  name: string;
  description?: string;
  body: string;
}

export type ScaffoldMode = "greenfield" | "brownfield";
export type ScaffoldAction = "create" | "modify" | "reuse";

export interface ScaffoldResourceMeta {
  kind: CreatableResourceKind;
  name: string;
  description: string;
  purpose: string;
  tools?: string[];
}

export interface ChangePlanItem extends ScaffoldResourceMeta {
  action: ScaffoldAction;
  existingPath?: string;
  modifyHint?: string;
}

export interface ValidatedSkeleton {
  resources: ScaffoldResourceMeta[];
  rationale: string;
  warnings: string[];
}

export interface ValidatedChangePlan {
  items: ChangePlanItem[];
  rationale: string;
  warnings: string[];
}

export interface InventoryEntry {
  kind: string;
  name: string;
  path: string;
  description?: string;
}

export interface ScaffoldPlanArgs {
  mode: ScaffoldMode;
  agent: HarnessAgent;
  projectRoot: string;
  request: string;
  plannerProfileId?: string | null;
}

export interface ScaffoldPlanResult {
  planId: string;
  mode: ScaffoldMode;
  agent: HarnessAgent;
  projectRoot: string;
  request: string;
  plannerProfileId: string;
  skeleton: ValidatedSkeleton | null;
  changePlan: ValidatedChangePlan | null;
  inventoryEntries: InventoryEntry[];
  rawResponse: string;
  ms: number;
  error: string | null;
}

export interface ScaffoldGenerateArgs {
  planId: string;
  selectedIndices: number[];
}

export interface ResourceBodyResult {
  index: number;
  bodyText: string;
  error: string | null;
  ms: number;
}

export interface ScaffoldGenerateResult {
  planId: string;
  bodies: ResourceBodyResult[];
}

export interface ScaffoldCommitArgs {
  planId: string;
  resources: { index: number; body: string }[];
}

export interface CommittedResource {
  index: number;
  path: string;
  action: "create" | "modify";
  backupPath: string | null;
  error: string | null;
}

export interface ScaffoldCommitResult {
  planId: string;
  committed: CommittedResource[];
}

export interface ScaffoldProgress {
  planId: string;
  stage: 2 | 3;
  status:
    | "starting"
    | "generating"
    | "item-done"
    | "writing"
    | "done";
  index?: number;
  kind?: string;
  name?: string;
  current?: number;
  completed?: number;
  total?: number;
}

export interface ProjectSpec {
  path: string;
  exists: boolean;
  body: string | null;
}

export interface BootstrapSeedFile {
  path: string;
  kind: "agent" | "command" | "rule";
  name: string;
  created: boolean;
}

export interface BootstrapSeedResult {
  specPath: string;
  specExists: boolean;
  files: BootstrapSeedFile[];
}

export type GraphNodeKind = "agent" | "skill" | "command" | "rule";
export type GraphScope = "global" | "project";
export type GraphAgent = "claude" | "cursor";

export interface GraphNode {
  id: string;
  kind: GraphNodeKind;
  scope: GraphScope;
  name: string;
  path: string;
  description: string | null;
}

export interface GraphEdge {
  id: string;
  source: string;
  target: string;
  kind: "link";
}

export interface ProjectGraph {
  agent: GraphAgent;
  projectRoot: string | null;
  generatedAt: string;
  nodes: GraphNode[];
  edges: GraphEdge[];
  unresolvedLinks: Array<{ from: string; to: string }>;
}

const api = {
  openDirectory: (): Promise<string | null> =>
    ipcRenderer.invoke("dialog:open_directory"),

  openFiles: (): Promise<string[]> => ipcRenderer.invoke("dialog:open_files"),

  readDir: (p: string): Promise<DirEntryInfo[]> =>
    ipcRenderer.invoke("fs:read_dir", p),

  readFileText: (p: string): Promise<string> =>
    ipcRenderer.invoke("fs:read_file_text", p),

  writeFileText: (p: string, content: string): Promise<void> =>
    ipcRenderer.invoke("fs:write_file_text", p, content),

  createFile: (p: string): Promise<void> =>
    ipcRenderer.invoke("fs:create_file", p),

  createFolder: (p: string): Promise<void> =>
    ipcRenderer.invoke("fs:create_folder", p),

  rename: (from: string, to: string): Promise<void> =>
    ipcRenderer.invoke("fs:rename", from, to),

  deletePath: (p: string): Promise<void> =>
    ipcRenderer.invoke("fs:delete", p),

  revealInFinder: (p: string): Promise<void> =>
    ipcRenderer.invoke("fs:reveal", p),

  pathExists: (p: string): Promise<boolean> =>
    ipcRenderer.invoke("fs:exists", p),

  onFsChanged: (cb: (paths: string[]) => void): (() => void) => {
    const handler = (_e: Electron.IpcRendererEvent, payload: { paths: string[] }) =>
      cb(payload.paths);
    ipcRenderer.on("fs:changed", handler);
    return () => ipcRenderer.off("fs:changed", handler);
  },

  searchWorkspace: (
    root: string,
    query: string,
    caseSensitive: boolean
  ): Promise<WorkspaceSearchResult> =>
    ipcRenderer.invoke("fs:search", root, query, caseSensitive),

  searchFileMatches: (
    filePath: string,
    query: string,
    caseSensitive: boolean
  ): Promise<SearchMatch[]> =>
    ipcRenderer.invoke("fs:search_file", filePath, query, caseSensitive),

  exportPpt: (args: PptExportArgs): Promise<string | null> =>
    ipcRenderer.invoke("export:ppt", args),

  getPathForFile: (file: File): string => webUtils.getPathForFile(file),

  getClaudeConfig: (projectRoot: string | null): Promise<ClaudeConfig> =>
    ipcRenderer.invoke("claude:get_config", projectRoot),
  claudeMdAnalyze: (projectRoot: string | null): Promise<MemoryFileInfo[]> =>
    ipcRenderer.invoke("claudemd:analyze", projectRoot),
  claudeMdOptimize: (args: {
    path: string;
    projectRoot: string | null;
    cmd: string;
    args: string[];
    lang: string;
  }): Promise<MemoryOptimizeResult> =>
    ipcRenderer.invoke("claudemd:optimize", args),

  resolveResourcePath: (
    agent: "claude" | "cursor",
    kind: "skill" | "agent" | "command",
    name: string
  ): Promise<string | null> =>
    ipcRenderer.invoke("claude:resolve_resource", agent, kind, name),

  getCursorConfig: (projectRoot: string | null): Promise<CursorConfig> =>
    ipcRenderer.invoke("cursor:get_config", projectRoot),

  getIntegrationCapabilities: (): Promise<IntegrationCapability[]> =>
    ipcRenderer.invoke("integrations:get_capabilities"),

  listIntegrationConnections: (): Promise<IntegrationConnection[]> =>
    ipcRenderer.invoke("integrations:list_connections"),

  saveIntegrationConnection: (
    args: SaveIntegrationConnectionArgs
  ): Promise<IntegrationConnection> =>
    ipcRenderer.invoke("integrations:save_connection", args),

  disconnectIntegration: (source: WorkSource): Promise<void> =>
    ipcRenderer.invoke("integrations:disconnect", source),

  getConnectionSecret: (source: WorkSource): Promise<string | null> =>
    ipcRenderer.invoke("integrations:get_secret", source),

  openExternalUrl: (url: string): Promise<void> =>
    ipcRenderer.invoke("integrations:open_url", url),

  listConfluenceSpaces: (): Promise<ConfluenceSpace[]> =>
    ipcRenderer.invoke("confluence:list_spaces"),

  setConfluenceSpaceFilter: (
    spaceKeys: string[]
  ): Promise<IntegrationConnection> =>
    ipcRenderer.invoke("confluence:set_space_filter", spaceKeys),

  listJiraProjects: (): Promise<JiraProject[]> =>
    ipcRenderer.invoke("jira:list_projects"),

  setJiraProjectFilter: (
    projectKeys: string[]
  ): Promise<IntegrationConnection> =>
    ipcRenderer.invoke("jira:set_project_filter", projectKeys),

  pickOneDriveFolders: (): Promise<string[]> =>
    ipcRenderer.invoke("onedrive:pick_folders"),

  openOneDriveApp: (): Promise<void> =>
    ipcRenderer.invoke("onedrive:open_app"),

  resetWorkData: (): Promise<{
    items: number;
    relations: number;
    vectors: number;
    clusters: number;
  }> => ipcRenderer.invoke("work:reset_data"),

  resetWorkSourceData: (
    source: WorkSource
  ): Promise<{
    items: number;
    relations: number;
    vectors: number;
    clusters: number;
  }> => ipcRenderer.invoke("work:reset_source_data", source),

  getWorkSchema: (): Promise<string> => ipcRenderer.invoke("work:get_schema"),

  searchWork: (args: WorkSearchArgs): Promise<WorkSearchResult> =>
    ipcRenderer.invoke("work:search", args),

  getWorkAgenda: (args: WorkAgendaArgs): Promise<WorkAgenda> =>
    ipcRenderer.invoke("work:get_agenda", args),

  syncWork: (
    args: { source?: WorkSource; mode?: SyncMode; days?: number } = {}
  ): Promise<WorkSyncResult[]> => ipcRenderer.invoke("work:sync", args),

  backfillEmbeddings: (): Promise<{
    provider: string;
    attempted: number;
    embedded: number;
    skipped: number;
    failed: number;
  }> => ipcRenderer.invoke("work:backfill_embeddings"),

  semanticSearch: (
    args: { query: string; limit?: number }
  ): Promise<{
    provider: string;
    hits: Array<{ itemId: string; distance: number }>;
  }> => ipcRenderer.invoke("work:semantic_search", args),

  rebuildClusters: (): Promise<{
    clusters: number;
    clusteredItems: number;
    singletons: number;
  }> => ipcRenderer.invoke("work:rebuild_clusters"),

  listClusters: (): Promise<
    Array<{
      id: number;
      label: string | null;
      summary: string | null;
      labelSource: "local" | "ai";
      signature: string | null;
      itemCount: number;
      updatedAt: string;
      statusCounts: Record<string, number>;
      sourceCounts: Record<string, number>;
    }>
  > => ipcRenderer.invoke("work:list_clusters"),

  clusterMembers: (clusterId: number): Promise<WorkItem[]> =>
    ipcRenderer.invoke("work:cluster_members", clusterId),

  summarizeClusters: (
    args?: { force?: boolean }
  ): Promise<{
    total: number;
    summarized: number;
    skipped: number;
    failed: number;
    provider: string | null;
    message: string | null;
  }> => ipcRenderer.invoke("work:summarize_clusters", args ?? {}),

  relabelClusters: (): Promise<{ queued: number }> =>
    ipcRenderer.invoke("work:relabel_clusters"),

  relationSearch: (args: RelationSearchArgs): Promise<RelationSearchResult> =>
    ipcRenderer.invoke("work:relation_search", args),

  setProjectRoot: (root: string | null): Promise<void> =>
    ipcRenderer.invoke("app:set_project_root", root),

  harnessListSessions: (
    agent: HarnessAgent,
    projectRoot: string | null,
    allFolders = false
  ): Promise<HarnessSession[]> =>
    ipcRenderer.invoke("harness:list_sessions", agent, projectRoot, allFolders),

  historyListSessions: (projectRoot: string | null) =>
    ipcRenderer.invoke("history:list_sessions", projectRoot),

  historyReadSession: (jsonlPath: string) =>
    ipcRenderer.invoke("history:read_session", jsonlPath),

  historyReadSessionById: (projectRoot: string | null, sessionId: string) =>
    ipcRenderer.invoke("history:read_session_by_id", projectRoot, sessionId),

  onHarnessActivity: (
    agent: HarnessAgent,
    projectRoot: string | null,
    cb: (ev: HarnessEvent) => void,
    allFolders = false
  ): (() => void) => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    void ipcRenderer
      .invoke("harness:subscribe", agent, projectRoot, allFolders)
      .then((id: string) => {
        if (cancelled) {
          void ipcRenderer.invoke("harness:unsubscribe", id);
          return;
        }
        const handler = (
          _e: Electron.IpcRendererEvent,
          payload: { subId: string; ev?: HarnessEvent; evs?: HarnessEvent[] }
        ) => {
          if (payload.subId !== id) return;
          // Boot replay arrives batched per transcript file (see harness.rs).
          if (payload.evs) for (const ev of payload.evs) cb(ev);
          else if (payload.ev) cb(payload.ev);
        };
        ipcRenderer.on("harness:event", handler);
        unlisten = () => {
          ipcRenderer.off("harness:event", handler);
          void ipcRenderer.invoke("harness:unsubscribe", id);
        };
      });
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  },

  createResource: (args: CreateResourceArgs): Promise<{ path: string }> =>
    ipcRenderer.invoke("writer:create_resource", args),

  modifyResource: (
    args: CreateResourceArgs
  ): Promise<{ path: string; backupPath: string }> =>
    ipcRenderer.invoke("writer:modify_resource", args),

  scaffoldPlan: (args: ScaffoldPlanArgs): Promise<ScaffoldPlanResult> =>
    ipcRenderer.invoke("scaffold:plan", args),

  scaffoldGenerateBodies: (
    args: ScaffoldGenerateArgs
  ): Promise<ScaffoldGenerateResult> =>
    ipcRenderer.invoke("scaffold:generate_bodies", args),

  scaffoldCommit: (args: ScaffoldCommitArgs): Promise<ScaffoldCommitResult> =>
    ipcRenderer.invoke("scaffold:commit", args),

  scaffoldRollback: (paths: string[]): Promise<{ deleted: string[] }> =>
    ipcRenderer.invoke("scaffold:rollback", paths),

  onScaffoldProgress: (
    cb: (progress: ScaffoldProgress) => void
  ): (() => void) => {
    const handler = (
      _e: Electron.IpcRendererEvent,
      progress: ScaffoldProgress
    ) => cb(progress);
    ipcRenderer.on("scaffold:progress", handler);
    return () => ipcRenderer.off("scaffold:progress", handler);
  },

  projectReadSpec: (projectRoot: string): Promise<ProjectSpec> =>
    ipcRenderer.invoke("project:read_spec", projectRoot),

  projectWriteSpec: (projectRoot: string, body: string): Promise<ProjectSpec> =>
    ipcRenderer.invoke("project:write_spec", projectRoot, body),

  projectInit: (projectRoot: string): Promise<ProjectSpec> =>
    ipcRenderer.invoke("project:init", projectRoot),

  projectBootstrapSeed: (
    projectRoot: string,
    agent: GraphAgent
  ): Promise<BootstrapSeedResult> =>
    ipcRenderer.invoke("project:bootstrap_seed", projectRoot, agent),

  projectScanGraph: (
    projectRoot: string | null,
    agent: GraphAgent
  ): Promise<ProjectGraph> =>
    ipcRenderer.invoke("project:scan_graph", projectRoot, agent),

  saveClipboardImage: (
    data: ArrayBuffer | Uint8Array,
    ext: string
  ): Promise<string> =>
    ipcRenderer.invoke("clipboard:save_image", data, ext),

  localeGet: (): Promise<"en" | "ko"> => ipcRenderer.invoke("locale:get"),
  localeSet: (locale: "en" | "ko"): Promise<"en" | "ko"> =>
    ipcRenderer.invoke("locale:set", locale),

  settingsGet: (): Promise<AppSettings> => ipcRenderer.invoke("settings:get"),
  settingsSet: (patch: Partial<AppSettings>): Promise<AppSettings> =>
    ipcRenderer.invoke("settings:set", patch),

  cliListProfiles: (): Promise<CliProfile[]> =>
    ipcRenderer.invoke("cli:list_profiles"),
  cliSaveProfile: (profile: Partial<CliProfile>): Promise<CliProfile> =>
    ipcRenderer.invoke("cli:save_profile", profile),
  cliDeleteProfile: (id: string): Promise<boolean> =>
    ipcRenderer.invoke("cli:delete_profile", id),
  cliReorderProfiles: (
    ordered: { id: string; order: number }[]
  ): Promise<CliProfile[]> =>
    ipcRenderer.invoke("cli:reorder_profiles", ordered),

  maestroListJobs: (): Promise<Job[]> =>
    ipcRenderer.invoke("maestro:list_jobs"),
  maestroCreateJob: (args: CreateJobArgs): Promise<Job> =>
    ipcRenderer.invoke("maestro:create_job", args),
  maestroUpdateDispatch: (
    jobId: string,
    profileId: string,
    patch: Partial<JobDispatch>
  ): Promise<Job | null> =>
    ipcRenderer.invoke("maestro:update_dispatch", jobId, profileId, patch),
  maestroDeleteJob: (jobId: string): Promise<boolean> =>
    ipcRenderer.invoke("maestro:delete_job", jobId),
  maestroDeleteJobs: (jobIds: string[]): Promise<boolean> =>
    ipcRenderer.invoke("maestro:delete_jobs", jobIds),
  maestroClearJobs: (): Promise<boolean> =>
    ipcRenderer.invoke("maestro:clear_jobs"),
  maestroOnHarnessEvent: (
    ev: HarnessEvent,
    profileId: string,
    projectRoot: string | null
  ): Promise<void> =>
    ipcRenderer.invoke("maestro:on_harness_event", ev, profileId, projectRoot),
  onMaestroJobsChanged: (cb: () => void): (() => void) => {
    const handler = () => cb();
    ipcRenderer.on("maestro:jobs_changed", handler);
    return () => ipcRenderer.off("maestro:jobs_changed", handler);
  },

  onClusterLabeled: (
    cb: (event: { clusterId: number; label: string | null; source: "ai" }) => void
  ): (() => void) => {
    const handler = (
      _e: Electron.IpcRendererEvent,
      event: { clusterId: number; label: string | null; source: "ai" }
    ) => cb(event);
    ipcRenderer.on("work:cluster_labeled", handler);
    return () => ipcRenderer.off("work:cluster_labeled", handler);
  },

  onSyncStates: (cb: (states: SyncState[]) => void): (() => void) => {
    const handler = (_e: Electron.IpcRendererEvent, states: SyncState[]) =>
      cb(states);
    ipcRenderer.on("work:sync_states", handler);
    return () => ipcRenderer.off("work:sync_states", handler);
  },

  onWorkDataChanged: (cb: () => void): (() => void) => {
    const handler = () => cb();
    ipcRenderer.on("work:data_changed", handler);
    return () => ipcRenderer.off("work:data_changed", handler);
  },

  ptySpawn: (args: PtySpawnArgs): Promise<string> =>
    ipcRenderer.invoke("pty:spawn", args),

  onClaudeStatus: (key: string, cb: (status: ClaudeStatus) => void): (() => void) => {
    let cancelled = false;
    let unlisten: (() => void) | null = null;
    void ipcRenderer
      .invoke("claude-status:get", key)
      .then(({ channel, status }: { channel: string; status: ClaudeStatus | null }) => {
        if (cancelled) return;
        const handler = (_e: Electron.IpcRendererEvent, s: ClaudeStatus) => cb(s);
        ipcRenderer.on(channel, handler);
        unlisten = () => ipcRenderer.off(channel, handler);
        if (status) cb(status);
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  },

  ptyWrite: (sessionId: string, data: string): Promise<void> =>
    ipcRenderer.invoke("pty:write", sessionId, data),

  ptyResize: (sessionId: string, cols: number, rows: number): Promise<void> =>
    ipcRenderer.invoke("pty:resize", sessionId, cols, rows),

  ptyKill: (sessionId: string): Promise<void> =>
    ipcRenderer.invoke("pty:kill", sessionId),

  onPtyData: (sessionId: string, cb: (data: string) => void): (() => void) => {
    const channel = `pty:${sessionId}:data`;
    const handler = (_e: Electron.IpcRendererEvent, data: string) => cb(data);
    ipcRenderer.on(channel, handler);
    return () => ipcRenderer.off(channel, handler);
  },

  onPtyCleanFrame: (
    sessionId: string,
    cb: (snapshot: string) => void
  ): (() => void) => {
    const channel = `pty:${sessionId}:clean-frame`;
    const handler = (_e: Electron.IpcRendererEvent, snapshot: string) =>
      cb(snapshot);
    ipcRenderer.on(channel, handler);
    return () => ipcRenderer.off(channel, handler);
  },

  onPtySize: (
    sessionId: string,
    cb: (size: { cols: number; rows: number }) => void
  ): (() => void) => {
    const channel = `pty:${sessionId}:size`;
    const handler = (
      _e: Electron.IpcRendererEvent,
      size: { cols: number; rows: number }
    ) => cb(size);
    ipcRenderer.on(channel, handler);
    return () => ipcRenderer.off(channel, handler);
  },

  onPtyExit: (
    sessionId: string,
    cb: (info: { exitCode: number; signal?: number }) => void
  ): (() => void) => {
    const channel = `pty:${sessionId}:exit`;
    const handler = (
      _e: Electron.IpcRendererEvent,
      info: { exitCode: number; signal?: number }
    ) => cb(info);
    ipcRenderer.on(channel, handler);
    return () => ipcRenderer.off(channel, handler);
  },

  sessionList: (): Promise<DaemonSessionMeta[]> =>
    ipcRenderer.invoke("session:list"),

  sessionKill: (key: string): Promise<void> =>
    ipcRenderer.invoke("session:kill", key),

  sessionKillAll: (): Promise<void> => ipcRenderer.invoke("session:killAll"),

  sessionGetKeepAlive: (): Promise<boolean> =>
    ipcRenderer.invoke("session:getKeepAlive"),

  sessionSetKeepAlive: (v: boolean): Promise<void> =>
    ipcRenderer.invoke("session:setKeepAlive", v),

  onSessionChanged: (
    cb: (sessions: DaemonSessionMeta[]) => void
  ): (() => void) => {
    const handler = (
      _e: Electron.IpcRendererEvent,
      sessions: DaemonSessionMeta[]
    ) => cb(sessions);
    ipcRenderer.on("session:changed", handler);
    return () => ipcRenderer.off("session:changed", handler);
  },

  remoteShareStart: (): Promise<string> => ipcRenderer.invoke("remote:share:start"),
  remoteShareStop: (): Promise<void> => ipcRenderer.invoke("remote:share:stop"),
  remoteShareStatus: (): Promise<{ sharing: boolean; code: string | null; live: boolean }> =>
    ipcRenderer.invoke("remote:share:status"),
  onRemoteShareChanged: (cb: (info: { live: boolean }) => void): (() => void) => {
    const handler = (_e: Electron.IpcRendererEvent, info: { live: boolean }) => cb(info);
    ipcRenderer.on("remote:share:changed", handler);
    return () => ipcRenderer.off("remote:share:changed", handler);
  },

  remoteConnect: (code: string): Promise<void> =>
    ipcRenderer.invoke("remote:connect", code),
  remoteDisconnect: (): Promise<void> => ipcRenderer.invoke("remote:disconnect"),
  remoteConnectStatus: (): Promise<{ connected: boolean }> =>
    ipcRenderer.invoke("remote:connect:status"),
  remoteNetworkOnline: (): Promise<void> =>
    ipcRenderer.invoke("remote:network:online"),
  onRemoteConnectState: (
    cb: (info: { state: "reconnecting" | "connected" | "disconnected" }) => void
  ): (() => void) => {
    const handler = (
      _e: Electron.IpcRendererEvent,
      info: { state: "reconnecting" | "connected" | "disconnected" }
    ) => cb(info);
    ipcRenderer.on("remote:connect:state", handler);
    return () => ipcRenderer.off("remote:connect:state", handler);
  },

  remoteSessionList: (): Promise<DaemonSessionMeta[]> =>
    ipcRenderer.invoke("remote:session:list"),
  remoteSessionKill: (key: string): Promise<void> =>
    ipcRenderer.invoke("remote:session:kill", key),
  onRemoteSessionChanged: (cb: (sessions: DaemonSessionMeta[]) => void): (() => void) => {
    const handler = (_e: Electron.IpcRendererEvent, s: DaemonSessionMeta[]) => cb(s);
    ipcRenderer.on("remote:session:changed", handler);
    return () => ipcRenderer.off("remote:session:changed", handler);
  },

  remotePtySpawn: (args: PtySpawnArgs): Promise<string> =>
    ipcRenderer.invoke("remote:pty:spawn", args),
  remotePtyWrite: (id: string, data: string): Promise<void> =>
    ipcRenderer.invoke("remote:pty:write", id, data),
  remotePtyResize: (id: string, cols: number, rows: number): Promise<void> =>
    ipcRenderer.invoke("remote:pty:resize", id, cols, rows),
  remotePtyKill: (id: string): Promise<void> =>
    ipcRenderer.invoke("remote:pty:kill", id),
  remoteUpload: (localPath: string, uploadId: string): Promise<string> =>
    ipcRenderer.invoke("remote:upload", localPath, uploadId),
  remoteUploadCancel: (uploadId: string): Promise<void> =>
    ipcRenderer.invoke("remote:upload:cancel", uploadId),
  onRemoteUploadProgress: (
    cb: (p: { uploadId: string; sent: number; total: number }) => void
  ): (() => void) => {
    const channel = "remote:upload:progress";
    const handler = (
      _e: Electron.IpcRendererEvent,
      p: { uploadId: string; sent: number; total: number }
    ) => cb(p);
    ipcRenderer.on(channel, handler);
    return () => ipcRenderer.off(channel, handler);
  },
  onRemotePtyData: (id: string, cb: (data: string) => void): (() => void) => {
    const channel = `remote-pty:${id}:data`;
    const handler = (_e: Electron.IpcRendererEvent, data: string) => cb(data);
    ipcRenderer.on(channel, handler);
    return () => ipcRenderer.off(channel, handler);
  },
  onRemotePtyCleanFrame: (id: string, cb: (snapshot: string) => void): (() => void) => {
    const channel = `remote-pty:${id}:clean-frame`;
    const handler = (_e: Electron.IpcRendererEvent, snap: string) => cb(snap);
    ipcRenderer.on(channel, handler);
    return () => ipcRenderer.off(channel, handler);
  },
  onRemotePtySize: (id: string, cb: (size: { cols: number; rows: number }) => void): (() => void) => {
    const channel = `remote-pty:${id}:size`;
    const handler = (_e: Electron.IpcRendererEvent, size: { cols: number; rows: number }) =>
      cb(size);
    ipcRenderer.on(channel, handler);
    return () => ipcRenderer.off(channel, handler);
  },
  onRemotePtyExit: (id: string, cb: (info: { exitCode: number }) => void): (() => void) => {
    const channel = `remote-pty:${id}:exit`;
    const handler = (_e: Electron.IpcRendererEvent, info: { exitCode: number }) => cb(info);
    ipcRenderer.on(channel, handler);
    return () => ipcRenderer.off(channel, handler);
  },
};

(window as unknown as { api: typeof api }).api = api;

export type Api = typeof api;
