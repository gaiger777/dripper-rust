import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { ContextMenu, type MenuItem } from "./ContextMenu";
import {
  chevronIconClass,
  fileIconClass,
  folderIconClass,
} from "./fileIcons";
import type { DirEntryInfo } from "./global";
import { useT } from "./i18n/LocaleContext";

const INDENT_BASE = 8;
const INDENT_STEP = 8;

export interface FileTreeSelectionContextValue {
  selectedPath: string | null;
  setSelectedPath: (p: string | null) => void;
}

export const FileTreeSelectionContext =
  createContext<FileTreeSelectionContextValue | null>(null);

type EditingState =
  | { kind: "rename"; path: string }
  | { kind: "new-file" | "new-folder"; parentPath: string }
  | null;

interface TreeContextValue {
  selectedPath: string | null;
  setSelected: (entry: DirEntryInfo | null) => void;
  editing: EditingState;
  setEditing: (e: EditingState) => void;
  refreshTick: number;
  bumpRefresh: () => void;
  expandedPaths: Set<string>;
  toggleExpanded: (p: string, expanded: boolean) => void;
  beginContextMenu: (x: number, y: number, entry: DirEntryInfo | null) => void;
  onFileOpen?: (path: string) => void;
  revealPath: string | null;
  revealTick: number;
}

const TreeContext = createContext<TreeContextValue | null>(null);

function useTreeContext(): TreeContextValue {
  const ctx = useContext(TreeContext);
  if (!ctx) throw new Error("TreeContext missing");
  return ctx;
}

function basename(p: string): string {
  return p.split("/").pop() ?? p;
}

function dirname(p: string): string {
  const i = p.lastIndexOf("/");
  return i > 0 ? p.slice(0, i) : p;
}

function IndentGuides({ depth }: { depth: number }) {
  if (depth === 0) return null;
  return (
    <>
      {Array.from({ length: depth }).map((_, i) => (
        <span
          key={i}
          className="indent-guide"
          style={{ left: INDENT_BASE + i * INDENT_STEP + 7 }}
        />
      ))}
    </>
  );
}

interface NameInputProps {
  initial: string;
  onCommit: (name: string) => void;
  onCancel: () => void;
  depth: number;
  isFolder?: boolean;
}

function NameInput({ initial, onCommit, onCancel, depth, isFolder }: NameInputProps) {
  const [value, setValue] = useState(initial);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.focus();
    if (initial) {
      const dot = initial.lastIndexOf(".");
      el.setSelectionRange(0, dot > 0 ? dot : initial.length);
    }
  }, [initial]);

  const indentPx = INDENT_BASE + depth * INDENT_STEP;

  return (
    <div className="tree-row editing" style={{ paddingLeft: indentPx }}>
      <IndentGuides depth={depth} />
      <span className="tree-chevron-spacer" />
      <i
        className={`codicon ${
          isFolder ? folderIconClass(false) : "codicon-file"
        } tree-icon-glyph`}
      />
      <input
        ref={inputRef}
        className="tree-input"
        value={value}
        onChange={(e) => setValue(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") onCommit(value.trim());
          else if (e.key === "Escape") onCancel();
        }}
        onBlur={() => {
          const v = value.trim();
          if (v && v !== initial) onCommit(v);
          else onCancel();
        }}
      />
    </div>
  );
}

interface TreeNodeProps {
  entry: DirEntryInfo;
  depth: number;
}

function TreeNode({ entry, depth }: TreeNodeProps) {
  const t = useT();
  const ctx = useTreeContext();
  const expanded = ctx.expandedPaths.has(entry.path);
  const [children, setChildren] = useState<DirEntryInfo[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const rowRef = useRef<HTMLDivElement>(null);
  const hasLoadedRef = useRef(false);

  const isSelected = ctx.selectedPath === entry.path;
  const isEditing =
    ctx.editing?.kind === "rename" && ctx.editing.path === entry.path;
  const isCreateTarget =
    entry.is_dir &&
    !!ctx.editing &&
    (ctx.editing.kind === "new-file" || ctx.editing.kind === "new-folder") &&
    ctx.editing.parentPath === entry.path;
  const isCreatingHere = isCreateTarget && expanded;

  const loadChildren = useCallback(async () => {
    // Only show the "..." spinner on first expand. Background refreshes (manual
    // or fs-watch driven) re-read silently so the tree doesn't flicker.
    if (!hasLoadedRef.current) setLoading(true);
    try {
      const result = await window.api.readDir(entry.path);
      setChildren(result);
      hasLoadedRef.current = true;
      setError(null);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [entry.path]);

  useEffect(() => {
    if (expanded && entry.is_dir) loadChildren();
  }, [ctx.refreshTick, expanded, entry.is_dir, loadChildren]);

  useEffect(() => {
    if (isCreateTarget && !expanded) {
      ctx.toggleExpanded(entry.path, true);
    }
  }, [isCreateTarget, expanded, entry.path, ctx]);

  const { revealPath, revealTick, setSelected } = ctx;
  useEffect(() => {
    if (revealPath !== entry.path) return;
    setSelected(entry);
    rowRef.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }, [revealPath, revealTick, entry, setSelected]);

  const handleClick = () => {
    ctx.setSelected(entry);
    if (!entry.is_dir) {
      ctx.onFileOpen?.(entry.path);
      return;
    }
    if (entry.is_empty) return;
    ctx.toggleExpanded(entry.path, !expanded);
  };

  const handleContextMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    ctx.setSelected(entry);
    ctx.beginContextMenu(e.clientX, e.clientY, entry);
  };

  const commitRename = async (newName: string) => {
    if (!newName || newName === entry.name) {
      ctx.setEditing(null);
      return;
    }
    const target = dirname(entry.path) + "/" + newName;
    try {
      await window.api.rename(entry.path, target);
      ctx.bumpRefresh();
    } catch (e) {
      alert(t("tree.error.renameFailed", { error: String(e) }));
    } finally {
      ctx.setEditing(null);
    }
  };

  if (isEditing) {
    return (
      <NameInput
        initial={entry.name}
        depth={depth}
        isFolder={entry.is_dir}
        onCommit={commitRename}
        onCancel={() => ctx.setEditing(null)}
      />
    );
  }

  const indentPx = INDENT_BASE + depth * INDENT_STEP;
  const iconClass = entry.is_dir
    ? folderIconClass(expanded)
    : fileIconClass(entry.name);

  return (
    <div>
      <div
        ref={rowRef}
        className={"tree-row" + (isSelected ? " selected" : "")}
        style={{ paddingLeft: indentPx }}
        onClick={handleClick}
        onContextMenu={handleContextMenu}
        title={entry.path}
      >
        <IndentGuides depth={depth} />
        {entry.is_dir ? (
          entry.is_empty ? (
            <i className="codicon codicon-dash tree-chevron tree-chevron-empty" />
          ) : (
            <i
              className={`codicon ${chevronIconClass(expanded)} tree-chevron`}
            />
          )
        ) : (
          <span className="tree-chevron-spacer" />
        )}
        <i
          className={`codicon ${iconClass} tree-icon-glyph${
            entry.is_dir ? " folder" : ""
          }`}
        />
        <span className="tree-name">{entry.name}</span>
      </div>
      {expanded && loading && (
        <div
          className="tree-loading"
          style={{ paddingLeft: INDENT_BASE + (depth + 1) * INDENT_STEP }}
        >
          ...
        </div>
      )}
      {isCreatingHere && (
        <CreateInputRow parentPath={entry.path} depth={depth + 1} />
      )}
      {expanded &&
        children &&
        children.map((c) => (
          <TreeNode key={c.path} entry={c} depth={depth + 1} />
        ))}
      {error && (
        <div
          className="tree-error"
          style={{ paddingLeft: INDENT_BASE + (depth + 1) * INDENT_STEP }}
        >
          {error}
        </div>
      )}
    </div>
  );
}

interface CreateInputRowProps {
  parentPath: string;
  depth: number;
}

function CreateInputRow({ parentPath, depth }: CreateInputRowProps) {
  const t = useT();
  const ctx = useTreeContext();
  const isFolder = ctx.editing?.kind === "new-folder";

  const commit = async (name: string) => {
    const trimmed = name.trim();
    if (!trimmed) {
      ctx.setEditing(null);
      return;
    }
    const target = parentPath + "/" + trimmed;
    try {
      if (isFolder) await window.api.createFolder(target);
      else await window.api.createFile(target);
      ctx.bumpRefresh();
    } catch (e) {
      alert(t("tree.error.createFailed", { error: String(e) }));
    } finally {
      ctx.setEditing(null);
    }
  };

  return (
    <NameInput
      initial=""
      depth={depth}
      isFolder={isFolder}
      onCommit={commit}
      onCancel={() => ctx.setEditing(null)}
    />
  );
}

interface RevealRequest {
  path: string;
  tick: number;
}

interface FileTreeProps {
  root: string;
  onFileOpen?: (path: string) => void;
  onChangeRoot?: (path: string) => void;
  label?: string;
  treatMissingAsEmpty?: boolean;
  embedded?: boolean;
  revealRequest?: RevealRequest | null;
  onRevealActive?: () => void;
  revealDisabled?: boolean;
  activePath?: string | null;
}

function ancestorsBetween(root: string, target: string): string[] {
  if (target === root) return [];
  if (!target.startsWith(root + "/")) return [];
  const rel = target.slice(root.length + 1);
  const parts = rel.split("/");
  const out: string[] = [];
  let acc = root;
  for (let i = 0; i < parts.length - 1; i++) {
    acc = acc + "/" + parts[i];
    out.push(acc);
  }
  return out;
}

interface MenuState {
  x: number;
  y: number;
  entry: DirEntryInfo | null;
}

export function FileTree({
  root,
  onFileOpen,
  onChangeRoot,
  label,
  treatMissingAsEmpty,
  embedded,
  revealRequest,
  onRevealActive,
  revealDisabled,
  activePath,
}: FileTreeProps) {
  const t = useT();
  const [entries, setEntries] = useState<DirEntryInfo[]>([]);
  const [error, setError] = useState<string | null>(null);
  const sharedSel = useContext(FileTreeSelectionContext);
  const [selectedEntry, setSelectedEntryRaw] = useState<DirEntryInfo | null>(
    null
  );
  const localPath = selectedEntry?.path ?? null;
  const selectedPath = sharedSel ? sharedSel.selectedPath : localPath;

  const setSelectedEntry = useCallback(
    (entry: DirEntryInfo | null) => {
      setSelectedEntryRaw(entry);
      sharedSel?.setSelectedPath(entry?.path ?? null);
    },
    [sharedSel]
  );

  useEffect(() => {
    if (!sharedSel) return;
    if (sharedSel.selectedPath !== localPath) {
      setSelectedEntryRaw(null);
    }
  }, [sharedSel, localPath]);

  useEffect(() => {
    if (sharedSel) return;
    if (
      activePath &&
      (activePath === root || activePath.startsWith(root + "/"))
    ) {
      setSelectedEntryRaw({
        name: basename(activePath),
        path: activePath,
        is_dir: false,
      });
    } else {
      setSelectedEntryRaw(null);
    }
  }, [activePath, root, sharedSel]);
  const [editing, setEditing] = useState<EditingState>(null);
  const [refreshTick, setRefreshTick] = useState(0);
  const [expandedPaths, setExpandedPaths] = useState<Set<string>>(new Set());
  const [menu, setMenu] = useState<MenuState | null>(null);
  const [revealTick, setRevealTick] = useState(0);
  const revealPath = revealRequest?.path ?? null;
  const revealRequestTick = revealRequest?.tick ?? 0;
  const activeRevealPath =
    revealPath && (revealPath === root || revealPath.startsWith(root + "/"))
      ? revealPath
      : null;

  useEffect(() => {
    if (!activeRevealPath) return;
    const anc = ancestorsBetween(root, activeRevealPath);
    if (anc.length > 0) {
      setExpandedPaths((s) => {
        let changed = false;
        const next = new Set(s);
        for (const a of anc) {
          if (!next.has(a)) {
            next.add(a);
            changed = true;
          }
        }
        return changed ? next : s;
      });
    }
    setRevealTick((t) => t + 1);
  }, [activeRevealPath, root, revealRequestTick]);

  const bumpRefresh = useCallback(() => setRefreshTick((t) => t + 1), []);

  // External fs changes (files created/modified/deleted outside Dripper) under
  // this root → re-read root + expanded dirs. bumpRefresh preserves expansion.
  useEffect(() => {
    return window.api.onFsChanged((paths) => {
      if (paths.some((p) => p === root || p.startsWith(root + "/"))) {
        bumpRefresh();
      }
    });
  }, [root, bumpRefresh]);

  const toggleExpanded = useCallback((p: string, expanded: boolean) => {
    setExpandedPaths((s) => {
      const next = new Set(s);
      if (expanded) next.add(p);
      else next.delete(p);
      return next;
    });
  }, []);

  const beginContextMenu = useCallback(
    (x: number, y: number, entry: DirEntryInfo | null) => {
      setMenu({ x, y, entry });
    },
    []
  );

  useEffect(() => {
    let cancelled = false;
    (async () => {
      if (treatMissingAsEmpty && !(await window.api.pathExists(root))) {
        if (cancelled) return;
        setEntries([]);
        setError(null);
        return;
      }
      try {
        const r = await window.api.readDir(root);
        if (cancelled) return;
        setEntries(r);
        setError(null);
      } catch (e) {
        if (cancelled) return;
        const msg = String(e);
        if (treatMissingAsEmpty && /ENOENT/.test(msg)) {
          setEntries([]);
          setError(null);
        } else {
          setError(msg);
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [root, refreshTick, treatMissingAsEmpty]);

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      if (target.tagName === "INPUT" || target.tagName === "TEXTAREA") return;
      if (e.key === "Escape" && localPath) {
        e.preventDefault();
        setSelectedEntry(null);
        return;
      }
      if (!localPath) return;
      if (e.key === "F2") {
        e.preventDefault();
        setEditing({ kind: "rename", path: localPath });
      } else if (e.key === "Delete" || (e.key === "Backspace" && e.metaKey)) {
        e.preventDefault();
        runDelete(localPath);
      }
    };
    document.addEventListener("keydown", handler);
    return () => document.removeEventListener("keydown", handler);
  }, [localPath, setSelectedEntry]);

  const runDelete = async (p: string) => {
    if (!confirm(t("tree.confirm.trash", { path: p }))) return;
    try {
      await window.api.deletePath(p);
      bumpRefresh();
    } catch (e) {
      alert(t("tree.error.deleteFailed", { error: String(e) }));
    }
  };

  const targetParentDir = (entry: DirEntryInfo | null): string => {
    if (!entry) return root;
    return entry.is_dir ? entry.path : dirname(entry.path);
  };

  const ctxValue: TreeContextValue = {
    selectedPath,
    setSelected: setSelectedEntry,
    editing,
    setEditing,
    refreshTick,
    bumpRefresh,
    expandedPaths,
    toggleExpanded,
    beginContextMenu,
    onFileOpen,
    revealPath: activeRevealPath,
    revealTick,
  };

  const rootName = root.split("/").filter(Boolean).pop() ?? root;
  const headerLabel = label ?? rootName;

  const segments = useMemo(() => {
    const parts = root.split("/").filter(Boolean);
    return parts.map((name, i) => ({
      name,
      path: "/" + parts.slice(0, i + 1).join("/"),
    }));
  }, [root]);
  const parentPath =
    segments.length > 1
      ? segments[segments.length - 2].path
      : segments.length === 1
        ? "/"
        : null;

  const breadcrumbRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = breadcrumbRef.current;
    if (el) el.scrollLeft = el.scrollWidth;
  }, [root]);

  const handleRootContextMenu = (e: React.MouseEvent) => {
    e.preventDefault();
    setSelectedEntry(null);
    beginContextMenu(e.clientX, e.clientY, null);
  };

  const buildMenuItems = (entry: DirEntryInfo | null): MenuItem[] => {
    const parent = targetParentDir(entry);
    const items: MenuItem[] = [
      {
        label: t("tree.menu.newFile"),
        onClick: () => setEditing({ kind: "new-file", parentPath: parent }),
      },
      {
        label: t("tree.menu.newFolder"),
        onClick: () => setEditing({ kind: "new-folder", parentPath: parent }),
      },
    ];
    if (entry) {
      items.push({ separator: true });
      if (!entry.is_dir) {
        items.push({
          label: t("tree.menu.open"),
          onClick: () => onFileOpen?.(entry.path),
        });
      } else if (onChangeRoot) {
        items.push({
          label: t("tree.menu.openAsRoot"),
          onClick: () => onChangeRoot(entry.path),
        });
      }
      items.push({
        label: t("tree.menu.revealInFinder"),
        onClick: () => window.api.revealInFinder(entry.path).catch(() => {}),
      });
      items.push({
        label: t("tree.menu.copyPath"),
        onClick: () => navigator.clipboard.writeText(entry.path),
      });
      items.push({ separator: true });
      items.push({
        label: t("tree.menu.rename"),
        shortcut: "F2",
        onClick: () => setEditing({ kind: "rename", path: entry.path }),
      });
      items.push({
        label: t("tree.menu.delete"),
        shortcut: "⌫",
        onClick: () => runDelete(entry.path),
      });
    }
    return items;
  };

  const handleEmptyAreaClick = (e: React.MouseEvent) => {
    if (e.target === e.currentTarget) setSelectedEntry(null);
  };

  const rootTargeted = selectedEntry === null;

  return (
    <TreeContext.Provider value={ctxValue}>
      <div
        className={"file-tree" + (embedded ? " file-tree-embedded" : "")}
        tabIndex={0}
        onClick={handleEmptyAreaClick}
      >
        <div
          className={
            "tree-root-label" + (rootTargeted ? " root-targeted" : "")
          }
          title={root}
          onClick={() => setSelectedEntry(null)}
          onContextMenu={handleRootContextMenu}
        >
          {onChangeRoot ? (
            <div
              className="tree-nav"
              onClick={(e) => e.stopPropagation()}
            >
              <div className="tree-breadcrumb" ref={breadcrumbRef}>
                {segments.map((seg, i) => (
                  <span key={seg.path} className="breadcrumb-item">
                    {i > 0 && <span className="breadcrumb-sep">›</span>}
                    <button
                      className={
                        "breadcrumb-seg" +
                        (i === segments.length - 1 ? " current" : "")
                      }
                      title={seg.path}
                      disabled={i === segments.length - 1}
                      onClick={() => onChangeRoot(seg.path)}
                    >
                      {seg.name}
                    </button>
                  </span>
                ))}
              </div>
              <button
                className="breadcrumb-up"
                title={t("explorer.parentFolder")}
                disabled={!parentPath}
                onClick={() => parentPath && onChangeRoot(parentPath)}
              >
                <i className="codicon codicon-arrow-up" />
              </button>
            </div>
          ) : (
            <span>{headerLabel}</span>
          )}
          <div
            className="tree-actions"
            onClick={(e) => e.stopPropagation()}
          >
            {onRevealActive && (
              <button
                title={t("tree.action.revealActive")}
                onClick={onRevealActive}
                disabled={revealDisabled}
              >
                <i className="codicon codicon-target" />
              </button>
            )}
            <button
              title={t("tree.menu.newFile")}
              onClick={() =>
                setEditing({
                  kind: "new-file",
                  parentPath: targetParentDir(selectedEntry),
                })
              }
            >
              <i className="codicon codicon-new-file" />
            </button>
            <button
              title={t("tree.menu.newFolder")}
              onClick={() =>
                setEditing({
                  kind: "new-folder",
                  parentPath: targetParentDir(selectedEntry),
                })
              }
            >
              <i className="codicon codicon-new-folder" />
            </button>
            <button title={t("tree.action.refresh")} onClick={bumpRefresh}>
              <i className="codicon codicon-refresh" />
            </button>
          </div>
        </div>
        {error && <div className="tree-error">{error}</div>}
        {editing &&
          (editing.kind === "new-file" || editing.kind === "new-folder") &&
          editing.parentPath === root && (
            <CreateInputRow parentPath={root} depth={0} />
          )}
        {entries.map((e) => (
          <TreeNode key={e.path} entry={e} depth={0} />
        ))}
      </div>
      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          items={buildMenuItems(menu.entry)}
          onClose={() => setMenu(null)}
        />
      )}
    </TreeContext.Provider>
  );
}

export { basename };
