import { useCallback, useState } from "react";
import type { RelationSearchResult, WorkItem } from "./global";
import { useT } from "./i18n/LocaleContext";

const MIN_SPINNER_MS = 2500;
import {
  ConfluenceDetailPanel,
  JiraDetailPanel,
  JiraFields,
  JiraStatusBadge,
  htmlToText,
  timeAgo,
} from "./components/itemDetail";

const SOURCE_LABEL: Record<string, string> = {
  jira: "JIRA",
  confluence: "Confluence",
  onedrive: "Files",
};

// L2 distance of normalized embeddings → cosine → percent.
// d² = 2 - 2·cos, so cos = 1 - d²/2. Clamp to [0, 100].
function similarityPercent(distance: number): number {
  const cos = 1 - (distance * distance) / 2;
  return Math.max(0, Math.min(100, Math.round(cos * 100)));
}

interface RelationViewProps {
  result: RelationSearchResult | null;
  onClear: () => void;
}

export function RelationView({ result, onClear }: RelationViewProps) {
  const t = useT();
  const onOpen = useCallback(
    (url: string) => window.api.openExternalUrl(url).catch(() => undefined),
    []
  );

  if (!result) {
    return (
      <div className="relation-view">
        <div className="relation-empty">
          <p>{t("work.relation.empty")}</p>
        </div>
      </div>
    );
  }

  return (
    <div className="relation-view">
      <div className="relation-result">
        <header>
          <button onClick={onClear}>{t("work.relation.clear")}</button>
          <span>
            {t("work.relation.relatedTo", {
              n: result.selected.length,
              label:
                result.selected.length === 1
                  ? t("work.relation.item")
                  : t("work.relation.items"),
            })}
          </span>
        </header>
        <section className="relation-result-section">
          <h4>{t("work.relation.selectedHeading")}</h4>
          <div className="relation-card-grid">
            {result.selected.map((it) => (
              <RelationCard key={it.id} item={it} onOpen={onOpen} />
            ))}
          </div>
        </section>
        <section className="relation-result-section">
          <h4>{t("work.relation.relatedHeading", { n: result.related.length })}</h4>
          {result.related.length === 0 ? (
            <div className="source-column-empty">{t("work.relation.noneFound")}</div>
          ) : (
            <div className="relation-card-grid">
              {[...result.related]
                .sort((a, b) => a.distance - b.distance)
                .map((hit) => (
                  <RelationCard
                    key={hit.item.id}
                    item={hit.item}
                    distance={hit.distance}
                    onOpen={onOpen}
                  />
                ))}
            </div>
          )}
        </section>
      </div>
    </div>
  );
}

interface RelationCardProps {
  item: WorkItem;
  distance?: number;
  onOpen: (url: string) => Promise<void>;
}

function RelationCard({ item, distance, onOpen }: RelationCardProps) {
  const t = useT();
  const [expanded, setExpanded] = useState(false);
  const [opening, setOpening] = useState(false);
  const expandable = item.source === "jira" || item.source === "confluence";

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
    <article className="relation-card">
      <header>
        <span>{SOURCE_LABEL[item.source] ?? item.source}</span>
        {item.source === "jira" && <JiraStatusBadge item={item} />}
        {distance !== undefined && (
          <span
            className="relation-card-similarity"
            title={`L2 distance ${distance.toFixed(4)}`}
          >
            {similarityPercent(distance)}%
          </span>
        )}
        {(() => {
          const ts = item.updatedAt ?? item.createdAt;
          const rel = timeAgo(ts);
          if (!rel) return null;
          return (
            <span className="relation-card-time" title={ts ?? undefined}>
              {rel}
            </span>
          );
        })()}
      </header>
      <strong>{item.title}</strong>
      {item.source === "jira" ? (
        <JiraFields item={item} />
      ) : (
        <p>{htmlToText(item.summary) || htmlToText(item.content).slice(0, 240)}</p>
      )}
      <div className="relation-card-actions">
        {expandable && (
          <button
            type="button"
            className="relation-card-expand"
            onClick={() => setExpanded((v) => !v)}
            title={expanded ? t("work.relation.collapse") : t("work.relation.expand")}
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
              t("work.relation.open")
            )}
          </button>
        )}
      </div>
      {expanded && item.source === "jira" && <JiraDetailPanel item={item} />}
      {expanded && item.source === "confluence" && (
        <ConfluenceDetailPanel item={item} />
      )}
    </article>
  );
}
