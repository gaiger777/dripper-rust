import { useCallback, useEffect, useState } from "react";
import type {
  ClaudeConfig,
  ClaudeMarketplace,
  ClaudeScopeInfo,
} from "./global";
import { FileTree } from "./FileTree";

interface Props {
  projectRoot: string | null;
  onOpenFile: (path: string) => void;
  embedded?: boolean;
  revealRequest?: { path: string; tick: number } | null;
}

export function ClaudePanel({
  projectRoot,
  onOpenFile,
  embedded,
  revealRequest,
}: Props) {
  const [config, setConfig] = useState<ClaudeConfig | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const refresh = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const cfg = await window.api.getClaudeConfig(projectRoot);
      setConfig(cfg);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [projectRoot]);

  useEffect(() => {
    refresh();
  }, [refresh]);

  return (
    <div className="claude-panel">
      {!embedded && (
        <div className="claude-panel-header">
          <span>Claude Configuration</span>
          <button
            className="sidebar-action"
            onClick={refresh}
            disabled={loading}
            title="Refresh"
          >
            {loading ? "…" : "Refresh"}
          </button>
        </div>
      )}
      {error && <div className="claude-error">{error}</div>}
      {config && (
        <div className="claude-scrollarea">
          <ScopeSection
            title="Global"
            subtitle="~/.claude"
            info={config.global}
            onOpenFile={onOpenFile}
            revealRequest={revealRequest}
            defaultOpen
          />
          {config.project ? (
            <ScopeSection
              title="Project"
              subtitle={config.project.root}
              info={config.project}
              onOpenFile={onOpenFile}
              revealRequest={revealRequest}
              defaultOpen
            />
          ) : (
            <div className="claude-section">
              <div className="claude-section-static">
                <span className="claude-section-title">Project</span>
              </div>
              <div className="claude-empty">
                Open a folder to see project-local Claude config.
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

interface ScopeSectionProps {
  title: string;
  subtitle: string;
  info: ClaudeScopeInfo;
  onOpenFile: (path: string) => void;
  defaultOpen?: boolean;
  revealRequest?: { path: string; tick: number } | null;
}

function ScopeSection({
  title,
  subtitle,
  info,
  onOpenFile,
  defaultOpen,
  revealRequest,
}: ScopeSectionProps) {
  const [open, setOpen] = useState(!!defaultOpen);

  if (!info.exists) {
    return (
      <div className="claude-section">
        <button
          className="claude-section-toggle"
          onClick={() => setOpen((v) => !v)}
        >
          <i
            className={`codicon codicon-chevron-${open ? "down" : "right"}`}
          />
          <span className="claude-section-title">{title}</span>
          <span className="claude-section-sub">(not found)</span>
        </button>
        {open && (
          <div className="claude-empty" title={info.root}>
            Directory does not exist: <code>{info.root}</code>
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="claude-section">
      <button
        className="claude-section-toggle"
        onClick={() => setOpen((v) => !v)}
      >
        <i className={`codicon codicon-chevron-${open ? "down" : "right"}`} />
        <span className="claude-section-title">{title}</span>
        <span className="claude-section-sub" title={info.root}>
          {subtitle}
        </span>
      </button>
      {open && (
        <div className="claude-section-body">
          <FileTree
            root={info.root}
            label={title}
            embedded
            treatMissingAsEmpty
            onFileOpen={onOpenFile}
            revealRequest={revealRequest}
          />

          <Group title="Settings">
            <FileLink
              label="settings.json"
              path={info.settingsPath}
              onOpen={onOpenFile}
            />
            <FileLink
              label="settings.local.json"
              path={info.settingsLocalPath}
              onOpen={onOpenFile}
            />
            <FileLink
              label="CLAUDE.md"
              path={info.claudeMdPath}
              onOpen={onOpenFile}
            />
          </Group>

          <Group
            title={`Plugins (${countPlugins(info.marketplaces)} from ${info.marketplaces.length} marketplace${info.marketplaces.length === 1 ? "" : "s"})`}
          >
            {info.marketplaces.length === 0 ? (
              <div className="claude-empty">No marketplaces installed.</div>
            ) : (
              info.marketplaces.map((m) => (
                <MarketplaceRow
                  key={m.key}
                  marketplace={m}
                  enabledPlugins={info.enabledPlugins}
                  onOpenFile={onOpenFile}
                />
              ))
            )}
            {info.enabledPlugins.length > 0 && (
              <div className="claude-enabled">
                <div className="claude-enabled-title">
                  Enabled in settings.json
                </div>
                {info.enabledPlugins.map((p) => (
                  <div key={p} className="claude-pill">
                    {p}
                  </div>
                ))}
              </div>
            )}
          </Group>

          <FileTree
            root={`${info.root}/agents`}
            label="Agents"
            embedded
            treatMissingAsEmpty
            onFileOpen={onOpenFile}
            revealRequest={revealRequest}
          />
          <FileTree
            root={`${info.root}/commands`}
            label="Commands"
            embedded
            treatMissingAsEmpty
            onFileOpen={onOpenFile}
            revealRequest={revealRequest}
          />
          <FileTree
            root={`${info.root}/skills`}
            label="Skills"
            embedded
            treatMissingAsEmpty
            onFileOpen={onOpenFile}
            revealRequest={revealRequest}
          />
        </div>
      )}
    </div>
  );
}

function countPlugins(marketplaces: ClaudeMarketplace[]): number {
  return marketplaces.reduce((acc, m) => acc + m.plugins.length, 0);
}

function Group({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <div className="claude-group">
      <div className="claude-group-title">{title}</div>
      <div className="claude-group-body">{children}</div>
    </div>
  );
}


function FileLink({
  label,
  path,
  onOpen,
}: {
  label: string;
  path: string | null;
  onOpen: (path: string) => void;
}) {
  if (!path) {
    return (
      <div className="claude-link disabled">
        <i className="codicon codicon-circle-slash" />
        <span>{label}</span>
        <span className="claude-link-sub">not present</span>
      </div>
    );
  }
  return (
    <button
      className="claude-link"
      title={path}
      onClick={() => onOpen(path)}
    >
      <i className="codicon codicon-file" />
      <span>{label}</span>
    </button>
  );
}

function MarketplaceRow({
  marketplace,
  enabledPlugins,
  onOpenFile,
}: {
  marketplace: ClaudeMarketplace;
  enabledPlugins: string[];
  onOpenFile: (path: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const enabledSet = new Set(enabledPlugins);
  return (
    <div className="claude-marketplace">
      <button
        className="claude-marketplace-header"
        onClick={() => setOpen((v) => !v)}
      >
        <i
          className={`codicon codicon-chevron-${open ? "down" : "right"}`}
        />
        <i className="codicon codicon-extensions" />
        <span className="claude-marketplace-name">{marketplace.name}</span>
        <span className="claude-marketplace-count">
          {marketplace.plugins.length}
        </span>
      </button>
      {open && (
        <div className="claude-marketplace-body">
          {marketplace.description && (
            <div className="claude-marketplace-desc">
              {marketplace.description}
            </div>
          )}
          {marketplace.manifestPath && (
            <button
              className="claude-link small"
              title={marketplace.manifestPath}
              onClick={() => onOpenFile(marketplace.manifestPath!)}
            >
              <i className="codicon codicon-json" />
              <span>marketplace.json</span>
            </button>
          )}
          {marketplace.plugins.map((p) => {
            const enabled = enabledSet.has(p.name);
            return (
              <div
                key={p.name}
                className={`claude-plugin${enabled ? " enabled" : ""}`}
                title={p.description ?? ""}
              >
                <div className="claude-plugin-head">
                  <span className="claude-plugin-name">{p.name}</span>
                  {enabled && (
                    <span className="claude-pill small">enabled</span>
                  )}
                  {p.category && (
                    <span className="claude-plugin-cat">{p.category}</span>
                  )}
                </div>
                {p.description && (
                  <div className="claude-plugin-desc">{p.description}</div>
                )}
                {p.author && (
                  <div className="claude-plugin-author">by {p.author}</div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
