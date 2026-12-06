import { useEffect, useMemo, useState } from "react";
import { ResourceList, type InventoryEntry, type InventoryKind } from "./ResourceList";
import type { HarnessAgent } from "../../harness/types";
import { useT } from "../../i18n/LocaleContext";

type FilterId = "all" | InventoryKind;

interface Props {
  agent: HarnessAgent;
  all: InventoryEntry[];
  onOpenFile: (path: string) => void;
}

const CLAUDE_FILTERS: Array<{ id: FilterId; label: string }> = [
  { id: "all", label: "All" },
  { id: "skill", label: "Skills" },
  { id: "agent", label: "Agents" },
  { id: "command", label: "Commands" },
  { id: "claudemd", label: "CLAUDE.md" },
];

const CURSOR_FILTERS: Array<{ id: FilterId; label: string }> = [
  { id: "all", label: "All" },
  { id: "skill", label: "Skills" },
  { id: "rule", label: "Rules" },
  { id: "agentsmd", label: "AGENTS.md" },
];

export function InventoryGrid({ agent, all, onOpenFile }: Props) {
  const t = useT();
  const filters = agent === "claude" ? CLAUDE_FILTERS : CURSOR_FILTERS;
  const [filter, setFilter] = useState<FilterId>("all");
  const [query, setQuery] = useState("");

  useEffect(() => {
    setFilter("all");
  }, [agent]);

  const entries = useMemo(() => {
    const q = query.trim().toLowerCase();
    return all.filter((e) => {
      if (filter !== "all" && e.kind !== filter) return false;
      if (!q) return true;
      return (
        e.name.toLowerCase().includes(q) ||
        (e.description ?? "").toLowerCase().includes(q)
      );
    });
  }, [all, filter, query]);

  return (
    <div className="inventory">
      <div className="inventory-toolbar">
        <div className="inventory-chips" role="tablist">
          {filters.map((f) => (
            <button
              key={f.id}
              role="tab"
              aria-selected={filter === f.id}
              className={`inventory-chip${filter === f.id ? " active" : ""}`}
              onClick={() => setFilter(f.id)}
            >
              {f.label}
            </button>
          ))}
        </div>
        <input
          className="inventory-search"
          type="search"
          placeholder={t("inventory.searchPlaceholder")}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
      </div>
      <ResourceList entries={entries} onOpenFile={onOpenFile} />
    </div>
  );
}
