import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useT } from "../i18n/LocaleContext";
import type {
  AgendaSectionKey,
  SourceFilter,
  WorkItem,
  WorkSource,
} from "../global";
import {
  ConfluenceDetailPanel,
  JiraDetailPanel,
  JiraFields,
  JiraStatusBadge,
  htmlToText,
  statusToCategory,
  timeAgo,
} from "./itemDetail";

const SECTION_KEYS: AgendaSectionKey[] = ["jira", "confluence", "onedrive"];
const SECTION_LABELS: Record<AgendaSectionKey, string> = {
  jira: "JIRA",
  confluence: "Confluence",
  onedrive: "Files",
};
const ALL_PAGE = 100;
const MIN_SPINNER_MS = 2500;

interface ColumnState {
  itemIds: string[];
  itemMap: Record<string, WorkItem>;
  offset: number;
  hasMore: boolean;
  loading: boolean;
  total: number;
  statusCounts: Record<string, number>;
  search: string;
  committedSearch: string;
  statuses: string[] | null;
}

const EMPTY_COLUMN: ColumnState = {
  itemIds: [],
  itemMap: {},
  offset: 0,
  hasMore: false,
  loading: false,
  total: 0,
  statusCounts: {},
  search: "",
  committedSearch: "",
  statuses: null,
};

export interface SourceColumnsViewProps {
  globalSearch: string;
  selectableKeys?: AgendaSectionKey[];
  selectedIds?: Set<string>;
  onToggleSelect?: (id: string) => void;
  onClearSelection?: () => void;
  onRelation?: (itemIds: string[], sources: WorkSource[] | null) => void;
  relationBusy?: boolean;
  onOpen: (url: string) => Promise<void>;
}

export function SourceColumnsView({
  globalSearch,
  selectableKeys,
  selectedIds,
  onToggleSelect,
  onClearSelection,
  onRelation,
  relationBusy,
  onOpen,
}: SourceColumnsViewProps) {
  const [columns, setColumns] = useState<Record<AgendaSectionKey, ColumnState>>({
    jira: { ...EMPTY_COLUMN },
    confluence: { ...EMPTY_COLUMN },
    onedrive: { ...EMPTY_COLUMN },
  });
  const [error, setError] = useState<string | null>(null);
  const [expandedKey, setExpandedKey] = useState<AgendaSectionKey | null>(null);

  const columnsRef = useRef(columns);
  columnsRef.current = columns;

  const refreshColumn = useCallback(
    async (key: AgendaSectionKey) => {
      setColumns((prev) => ({
        ...prev,
        [key]: { ...prev[key], loading: true },
      }));
      setError(null);
      try {
        const cur = columnsRef.current[key];
        const filters: Partial<Record<AgendaSectionKey, SourceFilter>> = {};
        filters[key] = {
          search: cur.committedSearch,
          statuses: cur.statuses,
          offset: 0,
          limit: ALL_PAGE,
        };
        const next = await window.api.getWorkAgenda({
          globalSearch: globalSearch.trim() || null,
          filters,
        });
        const section = next.sections.find((s) => s.key === key);
        if (!section) {
          setColumns((prev) => ({
            ...prev,
            [key]: { ...prev[key], loading: false },
          }));
          return;
        }
        const map: Record<string, WorkItem> = {};
        for (const id of section.itemIds) {
          const item = next.items[id];
          if (item) map[id] = item;
        }
        setColumns((prev) => ({
          ...prev,
          [key]: {
            ...prev[key],
            itemIds: section.itemIds,
            itemMap: map,
            offset: section.itemIds.length,
            hasMore: section.hasMore,
            loading: false,
            total: section.total,
            statusCounts: section.statusCounts,
          },
        }));
      } catch (e) {
        setError(String(e));
        setColumns((prev) => ({
          ...prev,
          [key]: { ...prev[key], loading: false },
        }));
      }
    },
    [globalSearch]
  );

  const loadMoreColumn = useCallback(
    async (key: AgendaSectionKey) => {
      const cur = columnsRef.current[key];
      if (cur.loading || !cur.hasMore) return;
      setColumns((prev) => ({
        ...prev,
        [key]: { ...prev[key], loading: true },
      }));
      try {
        const filters: Partial<Record<AgendaSectionKey, SourceFilter>> = {};
        filters[key] = {
          search: cur.committedSearch,
          statuses: cur.statuses,
          offset: cur.offset,
          limit: ALL_PAGE,
        };
        const next = await window.api.getWorkAgenda({
          globalSearch: globalSearch.trim() || null,
          filters,
        });
        const section = next.sections.find((s) => s.key === key);
        if (!section) {
          setColumns((prev) => ({
            ...prev,
            [key]: { ...prev[key], loading: false },
          }));
          return;
        }
        setColumns((prev) => {
          const merged: Record<string, WorkItem> = { ...prev[key].itemMap };
          for (const id of section.itemIds) {
            const item = next.items[id];
            if (item) merged[id] = item;
          }
          return {
            ...prev,
            [key]: {
              ...prev[key],
              itemIds: [...prev[key].itemIds, ...section.itemIds],
              itemMap: merged,
              offset: prev[key].offset + section.itemIds.length,
              hasMore: section.hasMore,
              loading: false,
            },
          };
        });
      } catch (e) {
        setError(String(e));
        setColumns((prev) => ({
          ...prev,
          [key]: { ...prev[key], loading: false },
        }));
      }
    },
    [globalSearch]
  );

  useEffect(() => {
    for (const key of SECTION_KEYS) {
      void refreshColumn(key);
    }
  }, [refreshColumn]);

  useEffect(() => {
    return window.api.onWorkDataChanged(() => {
      for (const key of SECTION_KEYS) {
        void refreshColumn(key);
      }
    });
  }, [refreshColumn]);

  const sentinelRefs = useMemo(
    () => ({
      jira: { current: null as HTMLDivElement | null },
      confluence: { current: null as HTMLDivElement | null },
      onedrive: { current: null as HTMLDivElement | null },
    }),
    []
  );
  const bodyRefs = useMemo(
    () => ({
      jira: { current: null as HTMLDivElement | null },
      confluence: { current: null as HTMLDivElement | null },
      onedrive: { current: null as HTMLDivElement | null },
    }),
    []
  );

  const observerStateRef = useRef({ loadMoreColumn });
  observerStateRef.current = { loadMoreColumn };

  const sentinelKeysActive = SECTION_KEYS.map(
    (k) => columns[k].hasMore || columns[k].loading
  ).join(",");
  useEffect(() => {
    const observers: IntersectionObserver[] = [];
    for (const key of SECTION_KEYS) {
      const sentinel = sentinelRefs[key].current;
      const root = bodyRefs[key].current;
      if (!sentinel || !root) continue;
      const observer = new IntersectionObserver(
        (entries) => {
          const entry = entries[0];
          if (!entry?.isIntersecting) return;
          const cur = columnsRef.current[key];
          if (cur.loading || !cur.hasMore) return;
          void observerStateRef.current.loadMoreColumn(key);
        },
        { root, rootMargin: "200px" }
      );
      observer.observe(sentinel);
      observers.push(observer);
    }
    return () => observers.forEach((o) => o.disconnect());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sentinelKeysActive]);

  const setSearch = useCallback((key: AgendaSectionKey, value: string) => {
    setColumns((prev) => ({
      ...prev,
      [key]: { ...prev[key], search: value },
    }));
  }, []);

  const submitSearch = useCallback(
    (key: AgendaSectionKey) => {
      const cur = columnsRef.current[key];
      const next = cur.search;
      if (cur.committedSearch === next && !cur.loading) {
        void refreshColumn(key);
        return;
      }
      setColumns((prev) => ({
        ...prev,
        [key]: { ...prev[key], committedSearch: next },
      }));
      window.setTimeout(() => void refreshColumn(key), 0);
    },
    [refreshColumn]
  );

  const clearSearch = useCallback(
    (key: AgendaSectionKey) => {
      const cur = columnsRef.current[key];
      if (cur.search === "" && cur.committedSearch === "") return;
      setColumns((prev) => ({
        ...prev,
        [key]: { ...prev[key], search: "", committedSearch: "" },
      }));
      window.setTimeout(() => void refreshColumn(key), 0);
    },
    [refreshColumn]
  );

  const setStatuses = useCallback(
    (key: AgendaSectionKey, next: string[] | null) => {
      setColumns((prev) => ({
        ...prev,
        [key]: { ...prev[key], statuses: next },
      }));
      window.setTimeout(() => void refreshColumn(key), 0);
    },
    [refreshColumn]
  );

  const selectableSet = useMemo(
    () => new Set(selectableKeys ?? []),
    [selectableKeys]
  );

  return (
    <div className="source-columns">
      {error && <div className="source-columns-error">{error}</div>}
      <div className="source-columns-row">
        {SECTION_KEYS.map((key) => {
          if (expandedKey && expandedKey !== key) return null;
          const col = columns[key];
          const isSelectable = selectableSet.has(key);
          const selectedIdsInColumn = isSelectable
            ? col.itemIds.filter((id) => selectedIds?.has(id))
            : [];
          return (
            <SourceColumn
              key={key}
              sectionKey={key}
              label={SECTION_LABELS[key]}
              column={col}
              selectable={isSelectable}
              selectedIds={selectedIds}
              selectedInColumn={selectedIdsInColumn.length}
              onToggleSelect={onToggleSelect}
              onClearSelection={onClearSelection}
              onRelation={
                onRelation
                  ? () => onRelation(selectedIdsInColumn, [key])
                  : undefined
              }
              relationBusy={relationBusy}
              onOpen={onOpen}
              onSearchChange={(v) => setSearch(key, v)}
              onSearchSubmit={() => submitSearch(key)}
              onSearchClear={() => clearSearch(key)}
              onStatusChange={(s) => setStatuses(key, s)}
              bodyRef={bodyRefs[key]}
              sentinelRef={sentinelRefs[key]}
              onScrollTop={() =>
                bodyRefs[key].current?.scrollTo({ top: 0, behavior: "smooth" })
              }
              onScrollBottom={() => {
                const node = bodyRefs[key].current;
                if (node) node.scrollTo({ top: node.scrollHeight, behavior: "smooth" });
              }}
              expanded={expandedKey === key}
              onToggleExpand={() =>
                setExpandedKey((cur) => (cur === key ? null : key))
              }
            />
          );
        })}
      </div>
    </div>
  );
}

interface SourceColumnProps {
  sectionKey: AgendaSectionKey;
  label: string;
  column: ColumnState;
  selectable: boolean;
  selectedIds?: Set<string>;
  selectedInColumn: number;
  onToggleSelect?: (id: string) => void;
  onClearSelection?: () => void;
  onRelation?: () => void;
  relationBusy?: boolean;
  onOpen: (url: string) => Promise<void>;
  onSearchChange: (value: string) => void;
  onSearchSubmit: () => void;
  onSearchClear: () => void;
  onStatusChange: (next: string[] | null) => void;
  bodyRef: { current: HTMLDivElement | null };
  sentinelRef: { current: HTMLDivElement | null };
  onScrollTop: () => void;
  onScrollBottom: () => void;
  expanded?: boolean;
  onToggleExpand?: () => void;
}

function SourceColumn({
  sectionKey,
  label,
  column,
  selectable,
  selectedIds,
  selectedInColumn,
  onToggleSelect,
  onClearSelection,
  onRelation,
  relationBusy,
  onOpen,
  onSearchChange,
  onSearchSubmit,
  onSearchClear,
  onStatusChange,
  bodyRef,
  sentinelRef,
  onScrollTop,
  onScrollBottom,
  expanded,
  onToggleExpand,
}: SourceColumnProps) {
  const t = useT();
  return (
    <section className="source-column">
      <header className="source-column-header">
        {onToggleExpand && (
          <button
            type="button"
            className="source-column-nav source-column-expand"
            onClick={onToggleExpand}
            title={expanded ? t("source.column.collapse") : t("source.column.expand")}
          >
            {expanded ? "⤡" : "⤢"}
          </button>
        )}
        <span className="source-column-label">{label}</span>
        <span className="source-column-count">
          {column.itemIds.length}/{column.total}
        </span>
        {selectable && onRelation && (
          <>
            <button
              type="button"
              className="source-column-relation"
              onClick={onRelation}
              disabled={selectedInColumn === 0 || relationBusy}
              title={t("source.column.findRelated")}
            >
              {relationBusy ? (
                <>
                  <i
                    className="codicon codicon-loading codicon-modifier-spin"
                    aria-hidden
                  />
                  <span style={{ marginLeft: 4 }}>{t("source.column.searching")}</span>
                </>
              ) : (
                t("source.column.similarity", { n: selectedInColumn })
              )}
            </button>
            {selectedInColumn > 0 && onClearSelection && (
              <button
                type="button"
                className="source-column-relation source-column-relation-clear"
                onClick={onClearSelection}
                title={t("source.column.clearSelection")}
              >
                {t("source.column.clear")}
              </button>
            )}
          </>
        )}
        {sectionKey === "jira" && (
          <StatusDropdown
            counts={column.statusCounts}
            selected={column.statuses}
            onChange={onStatusChange}
          />
        )}
        <span className="source-column-spacer" />
        <button
          type="button"
          className="source-column-nav"
          onClick={onScrollTop}
          title={t("source.column.scrollTop")}
        >
          ↑
        </button>
        <button
          type="button"
          className="source-column-nav"
          onClick={onScrollBottom}
          disabled={column.hasMore}
          title={
            column.hasMore
              ? t("source.column.scrollBottomBlocked")
              : t("source.column.scrollBottom")
          }
        >
          ↓
        </button>
      </header>
      <div className="source-column-search">
        <input
          type="search"
          value={column.search}
          onChange={(e) => onSearchChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              onSearchSubmit();
            }
          }}
          placeholder={t("source.column.filterPlaceholder", { label })}
        />
        <button
          type="button"
          className="source-column-search-btn"
          onClick={onSearchSubmit}
          disabled={column.loading}
          title={t("source.column.search")}
        >
          {t("source.column.search")}
        </button>
        {column.committedSearch && (
          <button
            type="button"
            className="source-column-search-btn source-column-search-clear"
            onClick={onSearchClear}
            disabled={column.loading}
            title={t("source.column.searchClear")}
          >
            ×
          </button>
        )}
        {column.loading && (
          <span className="source-column-spinner">{t("source.column.loading")}</span>
        )}
      </div>
      <div
        className="source-column-body"
        ref={(el) => {
          bodyRef.current = el;
        }}
      >
        {column.itemIds.length === 0 ? (
          <div className="source-column-empty">{t("source.column.empty")}</div>
        ) : (
          column.itemIds.map((id) => {
            const item = column.itemMap[id];
            if (!item) return null;
            return (
              <SourceRow
                key={id}
                sectionKey={sectionKey}
                item={item}
                selectable={selectable}
                selected={selectedIds?.has(id) ?? false}
                onToggleSelect={onToggleSelect}
                onOpen={onOpen}
              />
            );
          })
        )}
        {(column.hasMore || column.loading) && (
          <div
            className="source-column-sentinel"
            ref={(el) => {
              sentinelRef.current = el;
            }}
          >
            {column.loading ? t("source.column.loading") : ""}
          </div>
        )}
      </div>
    </section>
  );
}

interface SourceRowProps {
  sectionKey: AgendaSectionKey;
  item: WorkItem;
  selectable: boolean;
  selected: boolean;
  onToggleSelect?: (id: string) => void;
  onOpen: (url: string) => Promise<void>;
}

function SourceRow({
  sectionKey,
  item,
  selectable,
  selected,
  onToggleSelect,
  onOpen,
}: SourceRowProps) {
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  const [opening, setOpening] = useState(false);
  const expandable = sectionKey === "jira" || sectionKey === "confluence";

  const handleOpen = async () => {
    if (opening || !item.url) return;
    setOpening(true);
    try {
      await Promise.all([
        onOpen(item.url),
        new Promise<void>((resolve) => setTimeout(resolve, MIN_SPINNER_MS)),
      ]);
    } finally {
      setOpening(false);
    }
  };

  return (
    <article className="source-column-row">
      <div className="source-column-row-head">
        {selectable && (
          <input
            type="checkbox"
            checked={selected}
            onChange={() => onToggleSelect?.(item.id)}
          />
        )}
        <div className="source-column-row-main">
          <div className="source-column-row-title">
            <strong title={item.title}>{item.title}</strong>
            {sectionKey === "jira" && <JiraStatusBadge item={item} />}
            {(() => {
              const ts = item.updatedAt ?? item.createdAt;
              const rel = timeAgo(ts);
              if (!rel) return null;
              return (
                <span
                  className="source-column-row-time"
                  title={ts ?? undefined}
                >
                  {rel}
                </span>
              );
            })()}
          </div>
          {sectionKey === "jira" ? (
            <JiraFields item={item} />
          ) : (
            <p>{htmlToText(item.summary) || htmlToText(item.content).slice(0, 200)}</p>
          )}
        </div>
        {expandable && (
          <button
            type="button"
            className="source-column-row-expand"
            onClick={() => setExpanded((v) => !v)}
            title={expanded ? t("source.row.collapse") : t("source.row.showDetails")}
          >
            {expanded ? "▾" : "▸"}
          </button>
        )}
        {item.url && (
          <button onClick={handleOpen} disabled={opening}>
            {opening ? (
              <i
                className="codicon codicon-loading codicon-modifier-spin"
                aria-hidden
              />
            ) : (
              t("source.row.open")
            )}
          </button>
        )}
      </div>
      {expanded && sectionKey === "jira" && <JiraDetailPanel item={item} />}
      {expanded && sectionKey === "confluence" && (
        <ConfluenceDetailPanel item={item} />
      )}
    </article>
  );
}

interface StatusDropdownProps {
  counts: Record<string, number>;
  selected: string[] | null;
  onChange: (next: string[] | null) => void;
}

function StatusDropdown({ counts, selected, onChange }: StatusDropdownProps) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const entries = Object.entries(counts).sort((a, b) => b[1] - a[1]);
  const fullKeys = entries.map(([k]) => k);
  const selectedSet = selected == null ? null : new Set(selected);

  const isChecked = (key: string): boolean => {
    if (selectedSet == null) return true;
    return selectedSet.has(key);
  };

  const toggle = (key: string) => {
    if (selectedSet == null) {
      // All → exclude this one
      const next = fullKeys.filter((k) => k !== key);
      onChange(next);
      return;
    }
    const base = new Set(selectedSet);
    if (base.has(key)) base.delete(key);
    else base.add(key);
    const arr = Array.from(base);
    // If user re-selected every visible status, collapse back to "All".
    if (arr.length === fullKeys.length && fullKeys.every((k) => base.has(k))) {
      onChange(null);
    } else {
      onChange(arr);
    }
  };

  const label =
    selectedSet == null
      ? t("source.status.all")
      : selectedSet.size === 0
        ? t("source.status.none")
        : t("source.status.selected", { n: selectedSet.size });

  return (
    <div className="agenda-status-dropdown">
      <button
        type="button"
        className="agenda-status-trigger"
        onClick={() => setOpen((v) => !v)}
      >
        ☰ {label}
      </button>
      {open && (
        <div className="agenda-status-menu" onMouseLeave={() => setOpen(false)}>
          <div className="agenda-status-actions">
            <button onClick={() => onChange(null)}>{t("source.status.actionAll")}</button>
            <button onClick={() => onChange([])}>{t("source.status.actionNone")}</button>
          </div>
          {entries.length === 0 ? (
            <div className="agenda-status-empty">{t("source.status.empty")}</div>
          ) : (
            entries.map(([key, n]) => {
              const category = statusToCategory(key);
              return (
                <label key={key} className="agenda-status-row">
                  <input
                    type="checkbox"
                    checked={isChecked(key)}
                    onChange={() => toggle(key)}
                  />
                  <span className={`agenda-item-status status-${category}`}>{key}</span>
                  <span className="agenda-status-count">{n}</span>
                </label>
              );
            })
          )}
        </div>
      )}
    </div>
  );
}

