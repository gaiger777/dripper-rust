import { Terminal } from "./Terminal";
import { PromptEditor } from "./PromptEditor";
import { remoteTransport } from "./RemoteTransport";
import { useT } from "./i18n/LocaleContext";
import { inferFormat } from "./cli/profiles";
import type { DaemonSessionMeta } from "./global";

interface Props {
  session: DaemonSessionMeta;
  // Changes when the relay reconnects; folded into the Terminal key so it
  // remounts and re-attaches to the surviving host-side daemon session.
  reconnectTick: number;
  onClose: () => void;
}

// Remote terminal lives in the main terminal pane (not the sidebar) and gets a
// `remote:`-prefixed target so its Prompt Editor routes only to this terminal,
// never to the local profile terminals that stay mounted behind it.
export function RemoteTerminalView({ session, reconnectTick, onClose }: Props) {
  const t = useT();
  const target = `remote:${session.profileId ?? session.key}`;
  // Show the tab name (e.g. "cursor") in the prompt editor — not the raw
  // command ("cursor-agent") nor the internal `remote:`-prefixed routing
  // target. Fall back to the command for custom CLIs.
  const fmt = inferFormat(session.cmd);
  const targetLabel = fmt === "none" ? session.cmd : fmt;

  return (
    <div className="remote-terminal-view">
      <div className="panel-header remote-terminal-header">
        <span className="panel-title remote-terminal-title">
          <i className="codicon codicon-remote" />
          {t("remote.terminalTitle", { cwd: session.cwd, cmd: session.cmd })}
        </span>
        <button
          className="remote-terminal-close"
          onClick={onClose}
          title={t("remote.closeTerminal")}
          aria-label={t("remote.closeTerminal")}
        >
          <i className="codicon codicon-close" />
        </button>
      </div>
      <div className="panel-body terminal-panel-body">
        <div className="terminal-slot">
          <Terminal
            key={`${session.key}:${reconnectTick}`}
            transport={remoteTransport}
            cwd={session.cwd}
            cmd={session.cmd}
            args={session.args}
            format={fmt}
            targetKey={target}
            spawnProfileId={session.profileId}
            onExit={onClose}
          />
        </div>
      </div>
      <PromptEditor
        target={target}
        targetLabel={targetLabel}
        draftKey="dripper.promptEditor.draft.remote"
      />
    </div>
  );
}
