export interface DirEntryInfo {
  name: string;
  path: string;
  is_dir: boolean;
  is_empty?: boolean;
}

export interface PtySpawnArgs {
  cwd: string;
  cmd: string;
  args: string[];
  cols: number;
  rows: number;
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
}

export interface RelationSearchHit {
  item: WorkItem;
  distance: number;
}

export interface RelationSearchResult {
  selected: WorkItem[];
  related: RelationSearchHit[];
}

export type HarnessAgent = "claude" | "cursor";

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
  | { kind: "session_active"; agent: HarnessAgent; sessionId: string; at: string }
  | { kind: "session_started"; agent: HarnessAgent; sessionId: string; at: string }
  | { kind: "session_ended"; agent: HarnessAgent; sessionId: string; at: string };

export interface CreateResourceArgs {
  agent: HarnessAgent;
  scope: "global" | "project";
  kind: CreatableResourceKind;
  name: string;
  description?: string;
  body: string;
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
  readDir(path: string): Promise<DirEntryInfo[]>;
  readFileText(path: string): Promise<string>;
  writeFileText(path: string, content: string): Promise<void>;
  createFile(path: string): Promise<void>;
  createFolder(path: string): Promise<void>;
  rename(from: string, to: string): Promise<void>;
  deletePath(path: string): Promise<void>;
  revealInFinder(path: string): Promise<void>;
  pathExists(path: string): Promise<boolean>;
  getPathForFile(file: File): string;
  getClaudeConfig(projectRoot: string | null): Promise<ClaudeConfig>;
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
  ptyWrite(sessionId: string, data: string): Promise<void>;
  ptyResize(sessionId: string, cols: number, rows: number): Promise<void>;
  ptyKill(sessionId: string): Promise<void>;
  onPtyData(sessionId: string, cb: (data: string) => void): () => void;
  onPtyExit(
    sessionId: string,
    cb: (info: { exitCode: number; signal?: number }) => void
  ): () => void;
  setProjectRoot(root: string | null): Promise<void>;
  harnessListSessions(
    agent: HarnessAgent,
    projectRoot: string | null
  ): Promise<HarnessSession[]>;
  onHarnessActivity(
    agent: HarnessAgent,
    projectRoot: string | null,
    cb: (ev: HarnessEvent) => void
  ): () => void;
  createResource(args: CreateResourceArgs): Promise<{ path: string }>;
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
}

declare global {
  interface Window {
    api: DripperApi;
  }
}

export {};
