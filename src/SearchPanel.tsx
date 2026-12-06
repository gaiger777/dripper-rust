import { useEffect, useRef, useState } from "react";
import type { SearchMatch, WorkspaceSearchResult } from "./global";
import { fileIconClass } from "./fileIcons";
import { basename } from "./FileTree";
import { useT } from "./i18n/LocaleContext";

const DEBOUNCE_MS = 300;
const MIN_QUERY_LEN = 2;

interface Props {
  root: string;
  onOpenFile: (path: string) => void;
  onOpenMatch: (path: string, match: SearchMatch) => void;
  onActiveChange: (active: boolean) => void;
}

function relDir(root: string, filePath: string): string {
  const dir = filePath.slice(0, filePath.length - basename(filePath).length - 1);
  if (dir === root) return "";
  if (dir.startsWith(root + "/")) return dir.slice(root.length + 1);
  return dir;
}

function HighlightedPreview({ match }: { match: SearchMatch }) {
  const { preview, previewCol, len } = match;
  const before = preview.slice(0, previewCol);
  const hit = preview.slice(previewCol, previewCol + len);
  const after = preview.slice(previewCol + len);
  return (
    <span className="search-preview-text">
      {before}
      <mark>{hit}</mark>
      {after}
    </span>
  );
}

export function SearchPanel({ root, onOpenFile, onOpenMatch, onActiveChange }: Props) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [result, setResult] = useState<WorkspaceSearchResult | null>(null);
  const [searching, setSearching] = useState(false);
  // Files start collapsed; previews are fetched per file on first expand so
  // the workspace search itself can return every matching file cheaply.
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [fileMatches, setFileMatches] = useState<
    Map<string, SearchMatch[] | null>
  >(new Map());
  const generation = useRef(0);
  const executedQuery = useRef("");

  const active = query.trim().length >= MIN_QUERY_LEN;

  useEffect(() => {
    onActiveChange(active);
  }, [active, onActiveChange]);

  useEffect(() => {
    const q = query.trim();
    if (q.length < MIN_QUERY_LEN) {
      generation.current++;
      setResult(null);
      setSearching(false);
      return;
    }
    const gen = ++generation.current;
    setSearching(true);
    const timer = window.setTimeout(() => {
      window.api
        .searchWorkspace(root, q, caseSensitive)
        .then((res) => {
          if (generation.current !== gen) return;
          executedQuery.current = q;
          setResult(res);
          setExpanded(new Set());
          setFileMatches(new Map());
          setSearching(false);
        })
        .catch(() => {
          if (generation.current !== gen) return;
          setResult(null);
          setSearching(false);
        });
    }, DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [query, caseSensitive, root]);

  const toggleFile = (path: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
    if (fileMatches.has(path)) return;
    const gen = generation.current;
    setFileMatches((prev) => new Map(prev).set(path, null));
    window.api
      .searchFileMatches(path, executedQuery.current, caseSensitive)
      .then((matches) => {
        if (generation.current !== gen) return;
        setFileMatches((prev) => new Map(prev).set(path, matches));
      })
      .catch(() => {
        if (generation.current !== gen) return;
        setFileMatches((prev) => new Map(prev).set(path, []));
      });
  };

  const totalContentMatches =
    result?.contentMatches.reduce((n, f) => n + f.matchCount, 0) ?? 0;
  const hasAnyResult =
    !!result &&
    (result.nameMatches.length > 0 || result.contentMatches.length > 0);

  return (
    <div className={`search-panel${active ? " active" : ""}`}>
      <div className="search-input-row">
        <i className="codicon codicon-search" />
        <input
          className="search-input"
          type="text"
          value={query}
          spellCheck={false}
          placeholder={t("search.placeholder")}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape" && query) {
              e.stopPropagation();
              setQuery("");
            }
          }}
        />
        <button
          className={`search-toggle${caseSensitive ? " on" : ""}`}
          title={t("search.caseSensitive")}
          aria-pressed={caseSensitive}
          onClick={() => setCaseSensitive((v) => !v)}
        >
          <i className="codicon codicon-case-sensitive" />
        </button>
        {query && (
          <button
            className="search-toggle"
            title={t("search.clear")}
            onClick={() => setQuery("")}
          >
            <i className="codicon codicon-close" />
          </button>
        )}
      </div>
      {active && (
        <div className="search-results">
          {searching && !result && (
            <div className="search-status">{t("search.searching")}</div>
          )}
          {result && !hasAnyResult && !searching && (
            <div className="search-status">{t("search.noResults")}</div>
          )}
          {result && result.nameMatches.length > 0 && (
            <>
              <div className="search-group-header">
                {t("search.group.names", { n: result.nameMatches.length })}
              </div>
              {result.nameMatches.map((p) => (
                <button
                  key={`name:${p}`}
                  className="search-row search-file-row"
                  title={p}
                  onClick={() => onOpenFile(p)}
                >
                  <i className={`codicon ${fileIconClass(basename(p))}`} />
                  <span className="search-file-name">{basename(p)}</span>
                  <span className="search-file-dir">{relDir(root, p)}</span>
                </button>
              ))}
            </>
          )}
          {result && result.contentMatches.length > 0 && (
            <>
              <div className="search-group-header">
                {t("search.group.contents", {
                  n: totalContentMatches,
                  files: result.contentMatches.length,
                })}
              </div>
              {result.contentMatches.map((f) => {
                const isExpanded = expanded.has(f.path);
                const matches = fileMatches.get(f.path);
                return (
                  <div key={`content:${f.path}`}>
                    <button
                      className="search-row search-file-row"
                      title={f.path}
                      onClick={() => toggleFile(f.path)}
                    >
                      <i
                        className={`codicon ${
                          isExpanded
                            ? "codicon-chevron-down"
                            : "codicon-chevron-right"
                        }`}
                      />
                      <i className={`codicon ${fileIconClass(basename(f.path))}`} />
                      <span className="search-file-name">{basename(f.path)}</span>
                      <span className="search-file-dir">{relDir(root, f.path)}</span>
                      <span className="search-count">{f.matchCount}</span>
                    </button>
                    {isExpanded && matches == null && (
                      <div className="search-status">
                        {t("search.searching")}
                      </div>
                    )}
                    {isExpanded &&
                      matches?.map((m, i) => (
                        <button
                          key={`${f.path}:${m.line}:${i}`}
                          className="search-row search-match-row"
                          onClick={() => onOpenMatch(f.path, m)}
                        >
                          <span className="search-line-no">{m.line}</span>
                          <HighlightedPreview match={m} />
                        </button>
                      ))}
                    {isExpanded &&
                      matches != null &&
                      f.matchCount > matches.length && (
                        <div className="search-status">
                          {t("search.matchesCapped", { n: matches.length })}
                        </div>
                      )}
                  </div>
                );
              })}
            </>
          )}
          {result?.truncated && (
            <div className="search-status search-truncated">
              {t("search.truncated")}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
