import type { HarnessResourceKind } from "../../harness/types";
import { useT } from "../../i18n/LocaleContext";

export type InventoryKind = HarnessResourceKind | "rule";

export interface InventoryEntry {
  kind: InventoryKind;
  name: string;
  path: string | null;
  scope: "global" | "project";
  description: string | null;
  live: boolean;
  recent: boolean;
  lastUsedAt: number | null;
}

interface Props {
  entries: InventoryEntry[];
  onOpenFile: (path: string) => void;
}

export function ResourceList({ entries, onOpenFile }: Props) {
  const t = useT();
  if (entries.length === 0) {
    return <div className="resource-empty">{t("work.resource.empty")}</div>;
  }
  return (
    <ul className="resource-list">
      {entries.map((e) => (
        <ResourceRow key={`${e.scope}:${e.kind}:${e.name}`} entry={e} onOpenFile={onOpenFile} />
      ))}
    </ul>
  );
}

function ResourceRow({
  entry,
  onOpenFile,
}: {
  entry: InventoryEntry;
  onOpenFile: (path: string) => void;
}) {
  const stateClass = entry.live ? "live" : entry.recent ? "recent" : "idle";
  const minsAgo =
    entry.lastUsedAt != null
      ? Math.max(0, Math.round((Date.now() - entry.lastUsedAt) / 60_000))
      : null;
  return (
    <li className={`resource-row ${stateClass}`} data-kind={entry.kind} data-scope={entry.scope}>
      <button
        className="resource-row-main"
        title={entry.path ?? entry.name}
        disabled={!entry.path}
        onClick={() => entry.path && onOpenFile(entry.path)}
      >
        <span className="resource-kind">{entry.kind}</span>
        <span className="resource-name">{entry.name}</span>
        {entry.description && (
          <span className="resource-desc">{entry.description}</span>
        )}
      </button>
      <span className={`resource-scope-pill ${entry.scope}`}>{entry.scope}</span>
      {entry.live && <span className="resource-live-dot" aria-label="live" />}
      {!entry.live && entry.recent && minsAgo != null && (
        <span className="resource-recent-label">{minsAgo}m</span>
      )}
    </li>
  );
}
