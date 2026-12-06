import { useCallback, useEffect, useState } from "react";
import { SourceColumnsView } from "./components/SourceColumnsView";
import { useT } from "./i18n/LocaleContext";
import type { RelationSearchResult, WorkSource } from "./global";

const MIN_SPINNER_MS = 2500;

type MatchMode = "tight" | "balanced" | "loose";
const MATCH_MAX_DISTANCE: Record<MatchMode, number> = {
  tight: 0.4472,
  balanced: 0.6325,
  loose: 0.7746,
};
const MATCH_LABEL_KEY: Record<MatchMode, string> = {
  tight: "agenda.match.tight",
  balanced: "agenda.match.balanced",
  loose: "agenda.match.loose",
};
const MATCH_MODE_STORAGE_KEY = "work.matchMode";

function readStoredMatchMode(): MatchMode {
  try {
    const v = localStorage.getItem(MATCH_MODE_STORAGE_KEY);
    if (v === "tight" || v === "balanced" || v === "loose") return v;
  } catch {
    // localStorage may be unavailable in some sandboxed contexts
  }
  return "balanced";
}

interface WorkAgendaViewProps {
  onRelationFound: (result: RelationSearchResult) => void;
}

export function WorkAgendaView({ onRelationFound }: WorkAgendaViewProps) {
  const t = useT();
  const [globalSearch, setGlobalSearch] = useState("");
  const [appliedGlobalSearch, setAppliedGlobalSearch] = useState("");
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [matchMode, setMatchMode] = useState<MatchMode>(readStoredMatchMode);

  useEffect(() => {
    try {
      localStorage.setItem(MATCH_MODE_STORAGE_KEY, matchMode);
    } catch {
      // ignore
    }
  }, [matchMode]);

  const applyGlobalSearch = useCallback(() => {
    setAppliedGlobalSearch(globalSearch);
  }, [globalSearch]);

  const onOpen = useCallback(
    (url: string) => window.api.openExternalUrl(url).catch(() => undefined),
    []
  );

  const onToggleSelect = useCallback((id: string) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }, []);

  const onClearSelection = useCallback(() => {
    setSelectedIds(new Set());
  }, []);

  const onRelation = useCallback(
    async (itemIds: string[], sources: WorkSource[] | null) => {
      if (itemIds.length === 0) return;
      setBusy(true);
      setError(null);
      try {
        const [res] = await Promise.all([
          window.api.relationSearch({
            itemIds,
            maxDistance: MATCH_MAX_DISTANCE[matchMode],
            sources: sources ?? undefined,
          }),
          new Promise<void>((resolve) => setTimeout(resolve, MIN_SPINNER_MS)),
        ]);
        onRelationFound(res);
      } catch (e) {
        setError(String(e));
      } finally {
        setBusy(false);
      }
    },
    [onRelationFound, matchMode]
  );

  const onRelationAll = useCallback(
    () => onRelation(Array.from(selectedIds), null),
    [onRelation, selectedIds]
  );

  return (
    <div className="agenda-view">
      <header className="agenda-toolbar">
        <input
          className="agenda-owner-input"
          value={globalSearch}
          onChange={(e) => setGlobalSearch(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              applyGlobalSearch();
            }
          }}
          placeholder={t("agenda.globalSearch.placeholder")}
        />
        <button type="button" onClick={applyGlobalSearch}>
          {t("agenda.globalSearch.apply")}
        </button>
        {appliedGlobalSearch && appliedGlobalSearch !== globalSearch && (
          <span className="agenda-owner-hint-current">
            {t("agenda.globalSearch.appliedPrefix", { q: appliedGlobalSearch })}
          </span>
        )}
        <span className="agenda-toolbar-spacer" />
        <button
          type="button"
          className="agenda-relation-all"
          onClick={onRelationAll}
          disabled={selectedIds.size === 0 || busy}
          title={t("agenda.relation.allTooltip")}
        >
          {busy ? (
            <>
              <i
                className="codicon codicon-loading codicon-modifier-spin"
                aria-hidden
              />
              <span style={{ marginLeft: 4 }}>{t("source.column.searching")}</span>
            </>
          ) : (
            t("agenda.relation.all", { n: selectedIds.size })
          )}
        </button>
        <label
          className="agenda-match-mode"
          title={t("agenda.similarityMatch.tooltip")}
        >
          {t("agenda.similarityMatch.label")}
          <select
            value={matchMode}
            onChange={(e) => setMatchMode(e.target.value as MatchMode)}
            disabled={busy}
          >
            {(Object.keys(MATCH_LABEL_KEY) as MatchMode[]).map((m) => (
              <option key={m} value={m}>
                {t(MATCH_LABEL_KEY[m])}
              </option>
            ))}
          </select>
        </label>
      </header>
      {error && <div className="source-columns-error">{error}</div>}
      <SourceColumnsView
        globalSearch={appliedGlobalSearch}
        selectableKeys={["jira", "confluence", "onedrive"]}
        selectedIds={selectedIds}
        onToggleSelect={onToggleSelect}
        onClearSelection={onClearSelection}
        onRelation={onRelation}
        relationBusy={busy}
        onOpen={onOpen}
      />
    </div>
  );
}
