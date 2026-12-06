import { Fragment, useEffect, useState } from "react";
import type {
  IntegrationCapability,
  IntegrationConnection,
  SyncMode,
  WorkSearchResult,
  WorkSource,
  WorkSyncResult,
} from "./global";
import { useT } from "./i18n/LocaleContext";

interface ScopeItem {
  id: string;
  key: string;
  name: string;
}

const SCOPE_NOUN: Record<
  "confluence" | "jira",
  { singular: string; plural: string; verb: string }
> = {
  confluence: { singular: "space", plural: "spaces", verb: "Pick spaces" },
  jira: { singular: "space", plural: "spaces", verb: "Pick spaces" },
};

function scopeNounFor(source: WorkSource | null) {
  if (source === "confluence" || source === "jira") {
    return SCOPE_NOUN[source];
  }
  return null;
}

function canOpenPicker(
  source: WorkSource,
  connection: IntegrationConnection | null
): boolean {
  if (!connection) return false;
  if (source === "onedrive") return false;
  return connection.hasSecret;
}

const SOURCE_LABELS: Record<WorkSource, string> = {
  jira: "JIRA",
  confluence: "Confluence",
  onedrive: "Files",
};

type SyncRangeParseResult =
  | { mode: SyncMode; days?: number }
  | { error: string };

function parseSyncRange(input: string): SyncRangeParseResult {
  const v = input.trim().toLowerCase();
  if (!v || v === "latest" || v === "최신") return { mode: "latest" };
  if (v === "all" || v === "전부") return { mode: "all" };
  const m = v.match(/^(\d+)\s*d?$/);
  if (m) {
    const days = parseInt(m[1], 10);
    if (days >= 1 && days <= 36500) return { mode: "days", days };
  }
  return { error: `Invalid range "${input}" — use e.g. 30, 1d, latest, all` };
}

const SOURCES: WorkSource[] = ["jira", "confluence", "onedrive"];

type DraftSource = WorkSource | "atlassian";

const DRAFT_SOURCE_LABELS: Record<DraftSource, string> = {
  ...SOURCE_LABELS,
  atlassian: "JIRA + Confluence (Atlassian)",
  onedrive: "Files (OneDrive / Local folders)",
};

const SETUP_SOURCES: DraftSource[] = ["atlassian", "onedrive"];

interface DraftConnection {
  source: DraftSource;
  label: string;
  baseUrl: string;
  cloudId: string;
  tenantId: string;
  clientId: string;
  accountHint: string;
  accessToken: string;
}

function emptyDraft(source: DraftSource): DraftConnection {
  return {
    source,
    label: DRAFT_SOURCE_LABELS[source],
    baseUrl: "",
    cloudId: "",
    tenantId: "",
    clientId: "",
    accountHint: "",
    accessToken: "",
  };
}

function connectionFor(
  source: WorkSource,
  connections: IntegrationConnection[]
): IntegrationConnection | null {
  return connections.find((connection) => connection.source === source) ?? null;
}

function parseOneDriveFolders(baseUrl: string | null | undefined): string[] {
  if (!baseUrl) return [];
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of baseUrl.split("\n")) {
    const trimmed = raw.trim();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    out.push(trimmed);
  }
  return out;
}

function mergeOneDriveFolders(
  existing: string | null | undefined,
  add: string[]
): string {
  const folders = parseOneDriveFolders(existing);
  const seen = new Set(folders);
  for (const path of add) {
    const trimmed = path.trim();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    folders.push(trimmed);
  }
  return folders.join("\n");
}

function removeOneDriveFolder(
  existing: string | null | undefined,
  remove: string
): string {
  return parseOneDriveFolders(existing)
    .filter((p) => p !== remove)
    .join("\n");
}

export function WorkPanel({ hidden = false }: { hidden?: boolean } = {}) {
  const t = useT();
  const [capabilities, setCapabilities] = useState<IntegrationCapability[]>([]);
  const [connections, setConnections] = useState<IntegrationConnection[]>([]);
  const [result, setResult] = useState<WorkSearchResult>({
    items: [],
    relations: [],
    syncStates: [],
  });
  const [draftSource, setDraftSource] = useState<DraftSource>("atlassian");
  const [draft, setDraft] = useState<DraftConnection>(() => emptyDraft("atlassian"));
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [pickerSource, setPickerSource] = useState<WorkSource | null>(null);
  const [scopeItems, setScopeItems] = useState<ScopeItem[] | null>(null);
  const [scopesLoading, setScopesLoading] = useState(false);
  const [pickedKeys, setPickedKeys] = useState<Set<string>>(new Set());
  const [scopeSearch, setScopeSearch] = useState("");
  const [showToken, setShowToken] = useState(false);
  const [syncRange, setSyncRange] = useState("latest");

  const refresh = async () => {
    const [nextCapabilities, nextConnections, nextResult] = await Promise.all([
      window.api.getIntegrationCapabilities(),
      window.api.listIntegrationConnections(),
      window.api.searchWork({ limit: 1 }),
    ]);
    setCapabilities(nextCapabilities);
    setConnections(nextConnections);
    setResult(nextResult);
  };

  useEffect(() => {
    refresh().catch((e) => setMessage(String(e)));
  }, []);

  useEffect(() => {
    return window.api.onSyncStates((states) => {
      setResult((prev) => ({ ...prev, syncStates: states }));
    });
  }, []);

  useEffect(() => {
    return window.api.onWorkDataChanged(() => {
      refresh().catch((e) => setMessage(String(e)));
    });
  }, []);

  const [prefilled, setPrefilled] = useState(false);
  useEffect(() => {
    if (prefilled || connections.length === 0) return;
    setPrefilled(true);
    selectDraftSource(draftSource);
  }, [connections, prefilled, draftSource]);

  const selectDraftSource = (nextSource: DraftSource) => {
    setDraftSource(nextSource);
    if (nextSource === "atlassian") {
      const existing =
        connectionFor("jira", connections) ?? connectionFor("confluence", connections);
      setDraft({
        source: "atlassian",
        label: existing?.label ?? DRAFT_SOURCE_LABELS.atlassian,
        baseUrl: existing?.baseUrl ?? "",
        cloudId: existing?.cloudId ?? "",
        tenantId: "",
        clientId: "",
        accountHint: existing?.accountHint ?? "",
        accessToken: "",
      });
      void prefillSecret("jira", "confluence");
      return;
    }
    const existing = connectionFor(nextSource, connections);
    setDraft({
      source: nextSource,
      label: existing?.label ?? SOURCE_LABELS[nextSource],
      baseUrl: existing?.baseUrl ?? "",
      cloudId: existing?.cloudId ?? "",
      tenantId: existing?.tenantId ?? "",
      clientId: existing?.clientId ?? "",
      accountHint: existing?.accountHint ?? "",
      accessToken: "",
    });
    void prefillSecret(nextSource);
  };

  const prefillSecret = async (...candidates: WorkSource[]) => {
    for (const source of candidates) {
      try {
        const secret = await window.api.getConnectionSecret(source);
        if (secret) {
          setDraft((current) =>
            current.accessToken ? current : { ...current, accessToken: secret }
          );
          return;
        }
      } catch {
        // ignore — fall through to next candidate
      }
    }
  };

  const saveConnection = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const targets: WorkSource[] =
        draft.source === "atlassian" ? ["jira", "confluence"] : [draft.source];
      for (const target of targets) {
        await window.api.saveIntegrationConnection({
          source: target,
          label:
            draft.source === "atlassian"
              ? SOURCE_LABELS[target]
              : draft.label,
          baseUrl: draft.baseUrl || null,
          cloudId: draft.cloudId || null,
          tenantId: draft.tenantId || null,
          clientId: draft.clientId || null,
          accountHint: draft.accountHint || null,
          accessToken: draft.accessToken || null,
        });
      }
      await refresh();
      setMessage(
        draft.source === "atlassian"
          ? "JIRA + Confluence connection saved."
          : `${SOURCE_LABELS[draft.source]} connection saved.`
      );
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  };

  const pickOneDriveFolders = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const picked = await window.api.pickOneDriveFolders();
      if (picked.length === 0) return;
      setDraft((d) => ({
        ...d,
        baseUrl: mergeOneDriveFolders(d.baseUrl, picked),
      }));
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  };

  const repickOneDriveFolders = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const picked = await window.api.pickOneDriveFolders();
      if (picked.length === 0) return;
      const existing = connectionFor("onedrive", connections);
      const nextBaseUrl = mergeOneDriveFolders(existing?.baseUrl ?? "", picked);
      await window.api.saveIntegrationConnection({
        source: "onedrive",
        label: existing?.label ?? SOURCE_LABELS.onedrive,
        baseUrl: nextBaseUrl,
        cloudId: existing?.cloudId ?? null,
        tenantId: existing?.tenantId ?? null,
        clientId: existing?.clientId ?? null,
        accountHint: existing?.accountHint ?? null,
        accessToken: null,
      });
      await refresh();
      const folders = parseOneDriveFolders(nextBaseUrl);
      setMessage(
        `Files: ${folders.length} folder${folders.length === 1 ? "" : "s"} selected.`
      );
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  };

  const openOneDriveApp = async () => {
    setMessage(null);
    try {
      await window.api.openOneDriveApp();
    } catch (e) {
      setMessage(String(e));
    }
  };

  const disconnect = async (target: WorkSource) => {
    setBusy(true);
    setMessage(null);
    try {
      await window.api.disconnectIntegration(target);
      await refresh();
      setMessage(`${SOURCE_LABELS[target]} local cache removed.`);
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  };

  const openPicker = async (source: WorkSource) => {
    if (source !== "confluence" && source !== "jira") return;
    const conn = connectionFor(source, connections);
    setPickedKeys(new Set(conn?.selectedSpaceKeys ?? []));
    setScopeSearch("");
    setPickerSource(source);
    setScopeItems(null);
    setScopesLoading(true);
    setMessage(null);
    try {
      if (source === "confluence") {
        const list = await window.api.listConfluenceSpaces();
        setScopeItems(
          list
            .filter((s) => s.type === "global" && s.status === "current")
            .map((s) => ({ id: s.id, key: s.key, name: s.name }))
        );
      } else {
        const list = await window.api.listJiraProjects();
        setScopeItems(list.map((p) => ({ id: p.id, key: p.key, name: p.name })));
      }
    } catch (e) {
      setMessage(String(e));
      setPickerSource(null);
    } finally {
      setScopesLoading(false);
    }
  };

  const togglePickedKey = (key: string) => {
    setPickedKeys((prev) => {
      const next = new Set(prev);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  };

  const savePickedFilter = async () => {
    if (!pickerSource) return;
    const noun = scopeNounFor(pickerSource);
    if (!noun) return;
    setBusy(true);
    setMessage(null);
    try {
      const keys = Array.from(pickedKeys);
      if (pickerSource === "confluence") {
        await window.api.setConfluenceSpaceFilter(keys);
      } else {
        await window.api.setJiraProjectFilter(keys);
      }
      await refresh();
      setPickerSource(null);
      setMessage(
        keys.length === 0
          ? `${SOURCE_LABELS[pickerSource]} ${noun.singular} filter cleared (will sync all accessible ${noun.plural}).`
          : `${SOURCE_LABELS[pickerSource]} will sync ${keys.length} selected ${noun.plural}.`
      );
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  };

  const renderScopePicker = (source: WorkSource) => {
    const noun = scopeNounFor(source);
    if (!noun) return null;
    return (
      <div className="space-picker">
        {scopesLoading && <div className="empty">Loading {noun.plural}…</div>}
        {!scopesLoading && scopeItems && (() => {
          const visible = [...scopeItems].sort((a, b) =>
            a.name.localeCompare(b.name)
          );
          const needle = scopeSearch.trim().toLowerCase();
          const filtered = needle
            ? visible.filter(
                (s) =>
                  pickedKeys.has(s.key) ||
                  s.name.toLowerCase().includes(needle) ||
                  s.key.toLowerCase().includes(needle)
              )
            : visible;
          return (
            <>
              <div className="space-picker-toolbar">
                <span>
                  {pickedKeys.size === 0
                    ? `None selected — sync will pull all accessible ${noun.plural}`
                    : `${pickedKeys.size} selected`}
                  {needle && ` · ${filtered.length} of ${visible.length} shown`}
                </span>
                <div className="space-picker-actions">
                  <button disabled={busy} onClick={() => setPickedKeys(new Set())}>
                    Clear
                  </button>
                  <button disabled={busy} onClick={savePickedFilter}>
                    Save
                  </button>
                  <button
                    disabled={busy || scopesLoading}
                    onClick={() => openPicker(source)}
                    title={`Reload ${noun.plural} from server`}
                  >
                    Refresh
                  </button>
                </div>
              </div>
              <input
                type="search"
                className="space-picker-search"
                value={scopeSearch}
                onChange={(e) => setScopeSearch(e.target.value)}
                placeholder={`Search ${visible.length} ${noun.plural} by name or key…`}
                autoFocus
              />
              <div className="space-picker-list">
                {filtered.length === 0 ? (
                  <div className="empty">No matching {noun.plural}.</div>
                ) : (
                  filtered.map((scope) => (
                    <label className="space-picker-row" key={scope.id}>
                      <input
                        type="checkbox"
                        checked={pickedKeys.has(scope.key)}
                        onChange={() => togglePickedKey(scope.key)}
                      />
                      <span className="space-picker-name">{scope.name}</span>
                      <code className="space-picker-key">{scope.key}</code>
                    </label>
                  ))
                )}
              </div>
            </>
          );
        })()}
      </div>
    );
  };

  const resetAllData = async () => {
    const ok = window.confirm(t("work.resetConfirm"));
    if (!ok) return;
    setBusy(true);
    setMessage(null);
    try {
      const counts = await window.api.resetWorkData();
      await refresh();
      setMessage(
        t("work.resetComplete", {
          items: counts.items,
          relations: counts.relations,
          vectors: counts.vectors,
          clusters: counts.clusters,
        })
      );
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  };

  const resetSourceData = async (source: WorkSource) => {
    const ok = window.confirm(
      t("work.resetSourceConfirm", { source: SOURCE_LABELS[source] })
    );
    if (!ok) return;
    setBusy(true);
    setMessage(null);
    try {
      const counts = await window.api.resetWorkSourceData(source);
      await refresh();
      setMessage(
        t("work.resetSourceComplete", {
          source: SOURCE_LABELS[source],
          items: counts.items,
          relations: counts.relations,
          vectors: counts.vectors,
          clusters: counts.clusters,
        })
      );
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  };

  const sync = async (
    target: WorkSource | undefined,
    mode: SyncMode,
    days?: number
  ) => {
    setBusy(true);
    setMessage(null);
    try {
      const results = await window.api.syncWork({ source: target, mode, days });
      await refresh();
      const label =
        mode === "all" ? "all" : mode === "latest" ? "latest" : `${days ?? 30}d`;
      setMessage(`[${label}] ${syncSummary(results)}`);
    } catch (e) {
      setMessage(String(e));
    } finally {
      setBusy(false);
    }
  };

  const runRangeSync = (target?: WorkSource) => {
    const parsed = parseSyncRange(syncRange);
    if ("error" in parsed) {
      setMessage(parsed.error);
      return;
    }
    void sync(target, parsed.mode, parsed.days);
  };

  return (
    <div className="work-panel" style={hidden ? { display: "none" } : undefined}>
      <div className="work-panel-header">
        <span>{t("work.title")}</span>
        <div className="work-panel-header-actions">
          <select
            className="work-sync-range-input"
            value={syncRange}
            onChange={(e) => setSyncRange(e.target.value)}
            title={t("work.syncRange")}
            disabled={busy}
          >
            <option value="latest">latest</option>
            <option value="1">1d</option>
            <option value="7">7d</option>
            <option value="30">30d</option>
            <option value="90">90d</option>
            <option value="365">365d</option>
            <option value="all">all</option>
          </select>
          <button
            className="sidebar-action"
            disabled={busy}
            onClick={() => runRangeSync()}
            title={t("work.syncAllTip")}
          >
            {t("work.sync")}
          </button>
          {result.syncStates.some((s) => s.lastSyncAt !== null) && (
            <button
              className="sidebar-action danger"
              disabled={busy}
              onClick={resetAllData}
              title={t("work.resetTip")}
            >
              {t("work.reset")}
            </button>
          )}
        </div>
      </div>

      {message && <div className="work-message">{message}</div>}

      <div className="work-scrollarea">
        <section className="work-section">
          <div className="work-section-title">{t("work.connections")}</div>
          <div className="work-source-list">
            {SOURCES.map((item) => {
              const connection = connectionFor(item, connections);
              const capability = capabilities.find((c) => c.source === item);
              const state = result.syncStates.find((s) => s.source === item);
              const noun = scopeNounFor(item);
              return (
                <Fragment key={item}>
                <div className="work-source-card">
                  <div className="work-source-head">
                    <button
                      className="work-source-name"
                      onClick={() => selectDraftSource(item)}
                    >
                      {SOURCE_LABELS[item]}
                    </button>
                    <span className={`work-status ${state?.status ?? "idle"}`}>
                      {state?.status ?? capability?.status ?? "idle"}
                    </span>
                  </div>
                  <div className="work-source-meta">
                    {connection
                      ? item === "onedrive"
                        ? (() => {
                            const folders = parseOneDriveFolders(
                              connection.baseUrl
                            );
                            if (folders.length === 0) return t("work.noFolderPicked");
                            if (folders.length === 1)
                              return t("work.folderOne", { p: folders[0] });
                            return t("work.foldersMany", {
                              n: folders.length,
                              first: folders[0],
                              more:
                                folders.length > 1
                                  ? ` (+${folders.length - 1})`
                                  : "",
                            });
                          })()
                        : t("work.tokenLine", {
                            label: connection.accountHint ?? connection.label,
                            state: connection.hasSecret
                              ? t("work.tokenSaved")
                              : t("work.tokenMissing"),
                          })
                      : capability?.notes[0] ?? t("work.notConfigured")}
                  </div>
                  {noun && connection && (
                    <div className="work-source-meta">
                      {connection.selectedSpaceKeys.length === 0
                        ? t("work.allAccessible", { plural: noun.plural })
                        : t("work.filtering", {
                            n: connection.selectedSpaceKeys.length,
                            plural: noun.plural,
                            keys: connection.selectedSpaceKeys
                              .slice(0, 4)
                              .join(", "),
                            more:
                              connection.selectedSpaceKeys.length > 4 ? "…" : "",
                          })}
                    </div>
                  )}
                  {state?.status === "syncing" && (
                    <div className="work-loading">
                      <span className="work-loading-spinner" aria-hidden />
                      <span className="work-loading-label">
                        {state.progressTotal && state.progressCurrent !== null
                          ? t("work.syncingProgress", {
                              current: state.progressCurrent.toLocaleString(),
                              total: state.progressTotal.toLocaleString(),
                            })
                          : state.message ?? t("work.syncing")}
                      </span>
                    </div>
                  )}
                  <div className="work-source-actions">
                    <button
                      disabled={busy}
                      onClick={() => runRangeSync(item)}
                      title={t("work.syncThis", { range: syncRange })}
                    >
                      {t("work.sync")}
                    </button>
                    {noun && (
                      <button
                        disabled={busy || !canOpenPicker(item, connection)}
                        onClick={() =>
                          pickerSource === item ? setPickerSource(null) : openPicker(item)
                        }
                        title={t("work.choose", { plural: noun.plural })}
                      >
                        {pickerSource === item ? t("work.close") : noun.verb}
                      </button>
                    )}
                    {item === "onedrive" && (
                      <button
                        disabled={busy || !connection}
                        onClick={repickOneDriveFolders}
                        title={t("work.pickFoldersTip")}
                      >
                        {t("work.pickFolders")}
                      </button>
                    )}
                    {item !== "onedrive" && (
                      <button disabled={!connection} onClick={() => disconnect(item)}>
                        {t("work.disconnect")}
                      </button>
                    )}
                    {state?.lastSyncAt !== null && state?.lastSyncAt !== undefined && (
                      <button
                        className="danger"
                        disabled={busy}
                        onClick={() => resetSourceData(item)}
                        title={t("work.resetSourceTip", {
                          source: SOURCE_LABELS[item],
                        })}
                      >
                        {t("work.reset")}
                      </button>
                    )}
                  </div>
                  {state?.message && <div className="work-source-note">{state.message}</div>}
                </div>
                {pickerSource === item && renderScopePicker(item)}
                </Fragment>
              );
            })}
          </div>
        </section>

        <section className="work-section">
          <div className="work-section-title">{t("work.connectionSetup")}</div>
          <div className="work-form">
            <select
              value={draftSource}
              onChange={(e) => selectDraftSource(e.target.value as DraftSource)}
            >
              {SETUP_SOURCES.map((item) => (
                <option key={item} value={item}>
                  {DRAFT_SOURCE_LABELS[item]}
                </option>
              ))}
            </select>
            {draft.source !== "atlassian" && (
              <input
                value={draft.label}
                onChange={(e) => setDraft({ ...draft, label: e.target.value })}
                placeholder={t("work.displayName")}
              />
            )}

            {(draft.source === "jira" ||
              draft.source === "confluence" ||
              draft.source === "atlassian") && (
              <>
                <input
                  value={draft.baseUrl}
                  onChange={(e) => setDraft({ ...draft, baseUrl: e.target.value })}
                  placeholder={t("work.baseUrl")}
                />
                <input
                  value={draft.accountHint}
                  onChange={(e) =>
                    setDraft({ ...draft, accountHint: e.target.value })
                  }
                  placeholder={t("work.atlassianEmail")}
                />
                <div className="work-form-secret">
                  <input
                    type={showToken ? "text" : "password"}
                    value={draft.accessToken}
                    onChange={(e) =>
                      setDraft({ ...draft, accessToken: e.target.value })
                    }
                    placeholder={t("work.apiToken")}
                  />
                  <button
                    type="button"
                    className="work-form-secret-toggle"
                    onClick={() => setShowToken((v) => !v)}
                    title={showToken ? t("work.hideToken") : t("work.showToken")}
                    aria-label={showToken ? t("work.hideToken") : t("work.showToken")}
                  >
                    <i
                      className={`codicon ${
                        showToken ? "codicon-eye-closed" : "codicon-eye"
                      }`}
                    />
                  </button>
                </div>
                <button disabled={busy} onClick={saveConnection}>
                  {t("work.saveConnection")}
                </button>
              </>
            )}

            {draft.source === "onedrive" && (
              <>
                {(() => {
                  const folders = parseOneDriveFolders(draft.baseUrl);
                  return folders.length === 0 ? (
                    <div className="work-source-meta">
                      {t("work.noFoldersSelected")}
                    </div>
                  ) : (
                    <ul className="work-onedrive-folders">
                      {folders.map((p) => (
                        <li key={p} className="work-onedrive-folder">
                          <span title={p}>{p}</span>
                          <button
                            type="button"
                            disabled={busy}
                            onClick={() =>
                              setDraft((d) => ({
                                ...d,
                                baseUrl: removeOneDriveFolder(d.baseUrl, p),
                              }))
                            }
                            title={t("work.removeFolder")}
                            aria-label={t("work.removeFolder")}
                          >
                            <i className="codicon codicon-close" />
                          </button>
                        </li>
                      ))}
                    </ul>
                  );
                })()}
                <div className="work-form-actions">
                  <button type="button" disabled={busy} onClick={pickOneDriveFolders}>
                    {t("work.pickFolders")}
                  </button>
                  <button type="button" onClick={openOneDriveApp}>
                    {t("work.openOneDriveApp")}
                  </button>
                </div>
                <button
                  disabled={busy || parseOneDriveFolders(draft.baseUrl).length === 0}
                  onClick={saveConnection}
                >
                  {t("work.saveConnection")}
                </button>
                <div className="work-source-notice">
                  {t("work.files.hint1")}
                  (<code>~/Library/CloudStorage/OneDrive-…</code>)
                  {t("work.files.hint2")}
                </div>
              </>
            )}

          </div>
        </section>
      </div>
    </div>
  );
}

function syncSummary(results: WorkSyncResult[]): string {
  return results
    .map((result) => {
      const label = SOURCE_LABELS[result.source];
      return `${label}: ${result.status} (${result.imported} items, ${result.relations} links)`;
    })
    .join(" / ");
}
