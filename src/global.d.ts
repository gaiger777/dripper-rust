export interface DirEntryInfo {
  name: string;
  path: string;
  is_dir: boolean;
  is_empty?: boolean;
}

export interface SearchMatch {
  line: number;
  // 0-based char offset of the match in the real file line (for Monaco) vs.
  // in the windowed preview string (for list highlighting) — they differ
  // when the line is long enough to be windowed.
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

export type CliFormat = "claude" | "cursor" | "agy" | "codex" | "single-file" | "none";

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

export type JobType = "bug" | "feature" | "improvement" | "other" | "terminal";

export interface JobMdEvent {
  name: string;
  kind: "skill" | "agent" | "command";
  path: string | null;
  at: string;
  sessionId: string;
}

export type ToolCallDetail =
  | { kind: "edit"; oldText: string; newText: string; replaceAll?: boolean }
  | { kind: "bash"; command: string }
  | { kind: "write"; content: string }
  | { kind: "task_create"; subject: string }
  | { kind: "task_update"; taskId: string; status?: string };

export interface JobToolCall {
  name: string;
  summary: string;
  at: string;
  sessionId: string;
  detail?: ToolCallDetail;
  subagent?: { id: string; type: string };
}

export interface DispatchUsage {
  inputTokens: number;
  outputTokens: number;
  cacheCreateTokens: number;
  cacheReadTokens: number;
  events: number;
  // Last-seen model identifier (e.g. "claude-opus-4-7"). Used to pick a
  // pricing tier for the cost estimate; null when no usage event has been
  // recorded yet for this dispatch.
  model: string | null;
}

// A subagent (Task/Agent/Subagent tool) spawned by a dispatch's session.
// Both claude and cursor write these to `<parentSession>/subagents/<id>.jsonl`;
// we attribute them to the parent dispatch by that path. `usage` is claude-only
// (cursor transcripts carry no token block).
export interface JobSubagent {
  agentId: string;
  agentType: string;
  description: string;
  status: "running" | "done";
  startedAt: string;
  endedAt?: string | null;
  lastActivity?: string;
  usage?: DispatchUsage;
}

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
  sessionId?: string | null;
  mdEvents?: JobMdEvent[];
  toolCalls?: JobToolCall[];
  usage?: DispatchUsage;
  subagents?: JobSubagent[];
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
  // Folder the job ran in. Used to scope HISTORY by folder and to resolve the
  // transcript on disk (the path is derived from this, not the open folder).
  // Older jobs persisted before this field existed will lack it.
  projectRoot?: string;
}

export interface CreateJobArgs {
  type: JobType;
  request: string;
  mode: DispatchMode;
  manualTargets?: string[];
  routerProfileId?: string | null;
  projectRoot: string;
  // Optional response-language directive appended to every dispatch's
  // instruction (so each CLI replies in the chosen language). Empty/omitted
  // leaves the model's default. Lives on instruction only, not on `request`.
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

export interface AppSettings {
  maxJobs: number;
  pulseWindowMin: number;
  tapeMax: number;
  historyMax: number;
  skillsMax: number;
  relayUrl: string;
  contextLimitPct: number;
  contextMode: "banner" | "auto" | "off";
}

export interface MemoryFileSection {
  heading: string;
  tokens: number;
}

export interface MemoryFileInfo {
  path: string;
  scope: "user" | "project" | "local" | "automem";
  tokens: number;
  sections: MemoryFileSection[];
  brokenRefs: string[];
}

export type MemoryFindingKind = "duplicate" | "discoverable" | "verbose" | "stale" | "conflict";

export interface MemoryFinding {
  kind: MemoryFindingKind;
  section: string;
  original: string;
  replacement: string;
  reason: string;
  saved: number;
}

export interface MemoryOptimizeResult {
  ok: boolean;
  original: string;
  findings: MemoryFinding[];
  // Suggestions discarded because their quote didn't match the file exactly once.
  dropped: number;
  error: string | null;
}

export interface HistorySessionMeta {
  sessionId: string;
  jsonlPath: string;
  mtimeMs: number;
  sizeBytes: number;
  firstPromptPreview: string | null;
  firstPromptAt: string | null;
  gitBranch: string | null;
}

export type HistoryTurnRole = "user" | "assistant";

export interface HistoryToolCall {
  name: string;
  input: unknown;
}

export interface HistoryTurn {
  role: HistoryTurnRole;
  text: string;
  at: string;
  model?: string | null;
  toolCalls?: HistoryToolCall[];
}

export type HarnessResourceKind =
  | "skill"
  | "agent"
  | "command"
  | "claudemd"
  | "agentsmd";

export type CreatableResourceKind = HarnessResourceKind | "rule";

// `replay: true` marks events re-emitted by harness primeFile when an
// existing JSONL is picked up at boot (vs. a live readNewLines emission
// for a fresh write). maestro uses this to drop historical user_prompts
// that would otherwise duplicate TERMINAL jobs already persisted in
// jobs.json — the previous mtime-based 60s filter let them leak through
// whenever claude's last write was within 60s of restart.
export type HarnessEvent = (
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
  | { kind: "turn_ended"; agent: HarnessAgent; sessionId: string; at: string }
  | {
      kind: "usage";
      agent: HarnessAgent;
      sessionId: string;
      at: string;
      model: string | null;
      inputTokens: number;
      outputTokens: number;
      cacheCreateTokens: number;
      cacheReadTokens: number;
    }
  | {
      kind: "tool_call";
      agent: HarnessAgent;
      sessionId: string;
      at: string;
      name: string;
      summary: string;
      detail?: ToolCallDetail;
      // Set when this call came from a subagent transcript. parentSessionId
      // attributes it to the parent dispatch; subagent carries the badge.
      parentSessionId?: string;
      subagent?: { id: string; type: string };
    }
  | {
      kind: "subagent_activity";
      agent: HarnessAgent;
      parentSessionId: string;
      agentId: string;
      agentType: string;
      description: string;
      status: "running" | "done";
      lastActivity: string;
      at: string;
      usage?: {
        model: string | null;
        inputTokens: number;
        outputTokens: number;
        cacheCreateTokens: number;
        cacheReadTokens: number;
      };
    }
) & { replay?: boolean };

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

export interface DripperApi {
  openDirectory(): Promise<string | null>;
  openFiles(): Promise<string[]>;
  readDir(path: string): Promise<DirEntryInfo[]>;
  readFileText(path: string): Promise<string>;
  writeFileText(path: string, content: string): Promise<void>;
  createFile(path: string): Promise<void>;
  createFolder(path: string): Promise<void>;
  rename(from: string, to: string): Promise<void>;
  deletePath(path: string): Promise<void>;
  revealInFinder(path: string): Promise<void>;
  pathExists(path: string): Promise<boolean>;
  onFsChanged(cb: (paths: string[]) => void): () => void;
  searchWorkspace(
    root: string,
    query: string,
    caseSensitive: boolean
  ): Promise<WorkspaceSearchResult>;
  searchFileMatches(
    filePath: string,
    query: string,
    caseSensitive: boolean
  ): Promise<SearchMatch[]>;
  exportPpt(args: PptExportArgs): Promise<string | null>;
  getPathForFile(file: File): string;
  getClaudeConfig(projectRoot: string | null): Promise<ClaudeConfig>;
  claudeMdAnalyze(projectRoot: string | null): Promise<MemoryFileInfo[]>;
  claudeMdOptimize(args: {
    path: string;
    projectRoot: string | null;
    cmd: string;
    args: string[];
    lang: string;
  }): Promise<MemoryOptimizeResult>;
  resolveResourcePath(
    agent: HarnessAgent,
    kind: "skill" | "agent" | "command",
    name: string
  ): Promise<string | null>;
  getCursorConfig(projectRoot: string | null): Promise<CursorConfig>;
  getIntegrationCapabilities(): Promise<IntegrationCapability[]>;
  listIntegrationConnections(): Promise<IntegrationConnection[]>;
  saveIntegrationConnection(
    args: SaveIntegrationConnectionArgs
  ): Promise<IntegrationConnection>;
  disconnectIntegration(source: WorkSource): Promise<void>;
  getConnectionSecret(source: WorkSource): Promise<string | null>;
  openExternalUrl(url: string): Promise<void>;
  listConfluenceSpaces(): Promise<ConfluenceSpace[]>;
  setConfluenceSpaceFilter(
    spaceKeys: string[]
  ): Promise<IntegrationConnection>;
  listJiraProjects(): Promise<JiraProject[]>;
  pickOneDriveFolders(): Promise<string[]>;
  openOneDriveApp(): Promise<void>;
  setJiraProjectFilter(
    projectKeys: string[]
  ): Promise<IntegrationConnection>;
  resetWorkData(): Promise<{
    items: number;
    relations: number;
    vectors: number;
    clusters: number;
  }>;
  resetWorkSourceData(source: WorkSource): Promise<{
    items: number;
    relations: number;
    vectors: number;
    clusters: number;
  }>;
  getWorkSchema(): Promise<string>;
  searchWork(args: WorkSearchArgs): Promise<WorkSearchResult>;
  getWorkAgenda(args: WorkAgendaArgs): Promise<WorkAgenda>;
  syncWork(args?: {
    source?: WorkSource;
    mode?: SyncMode;
    days?: number;
  }): Promise<WorkSyncResult[]>;
  onSyncStates(cb: (states: SyncState[]) => void): () => void;
  onWorkDataChanged(cb: () => void): () => void;
  backfillEmbeddings(): Promise<{
    provider: string;
    attempted: number;
    embedded: number;
    skipped: number;
    failed: number;
  }>;
  semanticSearch(args: {
    query: string;
    limit?: number;
  }): Promise<{
    provider: string;
    hits: Array<{ itemId: string; distance: number }>;
  }>;
  rebuildClusters(): Promise<{
    clusters: number;
    clusteredItems: number;
    singletons: number;
  }>;
  listClusters(): Promise<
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
  >;
  clusterMembers(clusterId: number): Promise<WorkItem[]>;
  summarizeClusters(args?: {
    force?: boolean;
  }): Promise<{
    total: number;
    summarized: number;
    skipped: number;
    failed: number;
    provider: string | null;
    message: string | null;
  }>;
  relabelClusters(): Promise<{ queued: number }>;
  onClusterLabeled(
    cb: (event: { clusterId: number; label: string | null; source: "ai" }) => void
  ): () => void;
  relationSearch(args: RelationSearchArgs): Promise<RelationSearchResult>;
  ptySpawn(args: PtySpawnArgs): Promise<string>;
  onClaudeStatus(key: string, cb: (status: ClaudeStatus) => void): () => void;
  ptyWrite(sessionId: string, data: string): Promise<void>;
  ptyResize(sessionId: string, cols: number, rows: number): Promise<void>;
  ptyKill(sessionId: string): Promise<void>;
  onPtyData(sessionId: string, cb: (data: string) => void): () => void;
  onPtyCleanFrame(
    sessionId: string,
    cb: (snapshot: string) => void
  ): () => void;
  onPtySize(
    sessionId: string,
    cb: (size: { cols: number; rows: number }) => void
  ): () => void;
  onPtyExit(
    sessionId: string,
    cb: (info: { exitCode: number; signal?: number }) => void
  ): () => void;
  sessionList(): Promise<DaemonSessionMeta[]>;
  sessionKill(key: string): Promise<void>;
  sessionKillAll(): Promise<void>;
  sessionGetKeepAlive(): Promise<boolean>;
  sessionSetKeepAlive(v: boolean): Promise<void>;
  onSessionChanged(cb: (sessions: DaemonSessionMeta[]) => void): () => void;
  remoteShareStart(): Promise<string>;
  remoteShareStop(): Promise<void>;
  remoteShareStatus(): Promise<{ sharing: boolean; code: string | null; live: boolean }>;
  onRemoteShareChanged(cb: (info: { live: boolean }) => void): () => void;
  remoteConnect(code: string): Promise<void>;
  remoteDisconnect(): Promise<void>;
  remoteConnectStatus(): Promise<{ connected: boolean }>;
  remoteNetworkOnline(): Promise<void>;
  onRemoteConnectState(
    cb: (info: { state: "reconnecting" | "connected" | "disconnected" }) => void
  ): () => void;
  remoteSessionList(): Promise<DaemonSessionMeta[]>;
  remoteSessionKill(key: string): Promise<void>;
  onRemoteSessionChanged(cb: (sessions: DaemonSessionMeta[]) => void): () => void;
  remotePtySpawn(args: PtySpawnArgs): Promise<string>;
  remotePtyWrite(id: string, data: string): Promise<void>;
  remotePtyResize(id: string, cols: number, rows: number): Promise<void>;
  remotePtyKill(id: string): Promise<void>;
  remoteUpload(localPath: string, uploadId: string): Promise<string>;
  remoteUploadCancel(uploadId: string): Promise<void>;
  onRemoteUploadProgress(
    cb: (p: { uploadId: string; sent: number; total: number }) => void
  ): () => void;
  onRemotePtyData(id: string, cb: (data: string) => void): () => void;
  onRemotePtyCleanFrame(id: string, cb: (snapshot: string) => void): () => void;
  onRemotePtySize(id: string, cb: (size: { cols: number; rows: number }) => void): () => void;
  onRemotePtyExit(id: string, cb: (info: { exitCode: number; signal?: number }) => void): () => void;
  setProjectRoot(root: string | null): Promise<void>;
  harnessListSessions(
    agent: HarnessAgent,
    projectRoot: string | null,
    allFolders?: boolean
  ): Promise<HarnessSession[]>;
  historyListSessions(projectRoot: string | null): Promise<HistorySessionMeta[]>;
  historyReadSession(jsonlPath: string): Promise<HistoryTurn[]>;
  historyReadSessionById(
    projectRoot: string | null,
    sessionId: string
  ): Promise<HistoryTurn[]>;
  onHarnessActivity(
    agent: HarnessAgent,
    projectRoot: string | null,
    cb: (ev: HarnessEvent) => void,
    allFolders?: boolean
  ): () => void;
  createResource(args: CreateResourceArgs): Promise<{ path: string }>;
  modifyResource(
    args: CreateResourceArgs
  ): Promise<{ path: string; backupPath: string }>;
  scaffoldPlan(args: ScaffoldPlanArgs): Promise<ScaffoldPlanResult>;
  scaffoldGenerateBodies(
    args: ScaffoldGenerateArgs
  ): Promise<ScaffoldGenerateResult>;
  scaffoldCommit(args: ScaffoldCommitArgs): Promise<ScaffoldCommitResult>;
  scaffoldRollback(paths: string[]): Promise<{ deleted: string[] }>;
  onScaffoldProgress(
    cb: (progress: ScaffoldProgress) => void
  ): () => void;
  projectReadSpec(projectRoot: string): Promise<ProjectSpec>;
  projectWriteSpec(projectRoot: string, body: string): Promise<ProjectSpec>;
  projectInit(projectRoot: string): Promise<ProjectSpec>;
  projectBootstrapSeed(
    projectRoot: string,
    agent: GraphAgent
  ): Promise<BootstrapSeedResult>;
  projectScanGraph(
    projectRoot: string | null,
    agent: GraphAgent
  ): Promise<ProjectGraph>;
  saveClipboardImage(
    data: ArrayBuffer | Uint8Array,
    ext: string
  ): Promise<string>;
  localeGet(): Promise<"en" | "ko">;
  localeSet(locale: "en" | "ko"): Promise<"en" | "ko">;
  settingsGet(): Promise<AppSettings>;
  settingsSet(patch: Partial<AppSettings>): Promise<AppSettings>;
  cliListProfiles(): Promise<CliProfile[]>;
  cliSaveProfile(profile: Partial<CliProfile>): Promise<CliProfile>;
  cliDeleteProfile(id: string): Promise<boolean>;
  cliReorderProfiles(
    ordered: { id: string; order: number }[]
  ): Promise<CliProfile[]>;
  maestroListJobs(): Promise<Job[]>;
  maestroCreateJob(args: CreateJobArgs): Promise<Job>;
  maestroUpdateDispatch(
    jobId: string,
    profileId: string,
    patch: Partial<JobDispatch>
  ): Promise<Job | null>;
  maestroDeleteJob(jobId: string): Promise<boolean>;
  maestroDeleteJobs(jobIds: string[]): Promise<boolean>;
  maestroClearJobs(): Promise<boolean>;
  maestroOnHarnessEvent(
    ev: HarnessEvent,
    profileId: string,
    projectRoot: string | null
  ): Promise<void>;
  onMaestroJobsChanged(cb: () => void): () => void;
}

declare global {
  interface Window {
    api: DripperApi;
  }
}

export {};
