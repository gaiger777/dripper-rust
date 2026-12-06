import { useCallback, useEffect, useState } from "react";
import { SourceColumnsView } from "./components/SourceColumnsView";
import type { RelationSearchResult } from "./global";

const MIN_SPINNER_MS = 2500;

type MatchMode = "tight" | "balanced" | "loose";
const MATCH_MAX_DISTANCE: Record<MatchMode, number> = {
  tight: 0.4472,
  balanced: 0.6325,
  loose: 0.7746,
};
const MATCH_LABEL: Record<MatchMode, string> = {
  tight: "Tight (≥0.90)",
  balanced: "Balanced (≥0.80)",
  loose: "Loose (≥0.70)",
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

  const onRelation = useCallback(async () => {
    if (selectedIds.size === 0) return;
    setBusy(true);
    setError(null);
    try {
      const [res] = await Promise.all([
        window.api.relationSearch({
          itemIds: Array.from(selectedIds),
          maxDistance: MATCH_MAX_DISTANCE[matchMode],
        }),
        new Promise<void>((resolve) => setTimeout(resolve, MIN_SPINNER_MS)),
      ]);
      onRelationFound(res);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }, [selectedIds, onRelationFound, matchMode]);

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
          placeholder="Search across JIRA · Confluence · Files — Enter to apply"
        />
        <button type="button" onClick={applyGlobalSearch}>
          Apply
        </button>
        {appliedGlobalSearch && appliedGlobalSearch !== globalSearch && (
          <span className="agenda-owner-hint-current">
            applied: {appliedGlobalSearch}
          </span>
        )}
        <span className="agenda-toolbar-spacer" />
        <label className="agenda-match-mode" title="Similarity threshold (cosine cutoff)">
          Similarity Match
          <select
            value={matchMode}
            onChange={(e) => setMatchMode(e.target.value as MatchMode)}
            disabled={busy}
          >
            {(Object.keys(MATCH_LABEL) as MatchMode[]).map((m) => (
              <option key={m} value={m}>
                {MATCH_LABEL[m]}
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
