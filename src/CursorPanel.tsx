import { useCallback, useEffect, useState } from "react";
import type { CursorConfig, CursorScopeInfo } from "./global";
import { FileTree } from "./FileTree";

interface Props {
  projectRoot: string | null;
  onOpenFile: (path: string) => void;
  embedded?: boolean;
  revealRequest?: { path: string; tick: number } | null;
}

export function CursorPanel({
  projectRoot,
  onOpenFile,
  embedded,
  revealRequest,
}: Props) {
  const [config, setConfig] = useState<CursorConfig | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);

  const refresh = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const cfg = await window.api.getCursorConfig(projectRoot);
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
          <span>Cursor-Agent Configuration</span>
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
            subtitle="~/.cursor"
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
                Open a folder to see project-local Cursor config.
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
  info: CursorScopeInfo;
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

  const hasAnything =
    info.exists ||
    info.agentsMdPath !== null ||
    info.configPath !== null ||
    info.skillsRoot !== null ||
    info.rulesRoot !== null;

  if (!hasAnything) {
    return (
      <div className="claude-section">
        <button
          className="claude-section-toggle"
          onClick={() => setOpen((v) => !v)}
        >
          <i className={`codicon codicon-chevron-${open ? "down" : "right"}`} />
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
          {info.exists && (
            <FileTree
              root={info.root}
              label={title}
              embedded
              treatMissingAsEmpty
              onFileOpen={onOpenFile}
              revealRequest={revealRequest}
            />
          )}

          <Group title="Settings">
            <FileLink
              label={
                info.scope === "global" ? "cli-config.json" : "settings.json"
              }
              path={info.configPath}
              onOpen={onOpenFile}
            />
            {info.scope === "project" && (
              <FileLink
                label="AGENTS.md"
                path={info.agentsMdPath}
                onOpen={onOpenFile}
              />
            )}
            {info.scope === "global" && (
              <FileLink
                label="extensions.json"
                path={info.extensionsPath}
                onOpen={onOpenFile}
              />
            )}
          </Group>

          {info.skillsRoot && (
            <FileTree
              root={info.skillsRoot}
              label="Skills"
              embedded
              treatMissingAsEmpty
              onFileOpen={onOpenFile}
              revealRequest={revealRequest}
            />
          )}

          {info.rulesRoot && (
            <FileTree
              root={info.rulesRoot}
              label="Rules"
              embedded
              treatMissingAsEmpty
              onFileOpen={onOpenFile}
              revealRequest={revealRequest}
            />
          )}

          {info.pluginsLocalPath && (
            <FileTree
              root={info.pluginsLocalPath}
              label="Local Plugins"
              embedded
              treatMissingAsEmpty
              onFileOpen={onOpenFile}
              revealRequest={revealRequest}
            />
          )}
        </div>
      )}
    </div>
  );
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
    <button className="claude-link" title={path} onClick={() => onOpen(path)}>
      <i className="codicon codicon-file" />
      <span>{label}</span>
    </button>
  );
}
