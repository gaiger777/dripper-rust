import { useEffect, useState } from "react";
import { useT } from "./i18n/LocaleContext";
import { useSettings } from "./SettingsContext";
import type { DaemonSessionMeta } from "./global";
import { inferFormat } from "./cli/profiles";

interface Props {
  // Lifted to App so the remote terminal renders in the main terminal pane and
  // survives sidebar tab switches; the panel only sets/clears it.
  open: DaemonSessionMeta | null;
  onOpen: (session: DaemonSessionMeta | null) => void;
}

export function RemotePanel({ open, onOpen }: Props) {
  const t = useT();
  const { settings, update } = useSettings();
  const relayUrl = settings.relayUrl ?? "";

  // Show the tab name (claude/cursor/agy/codex) rather than the raw command
  // (e.g. "cursor-agent"); fall back to the command for custom CLIs.
  const tabName = (cmd: string) => {
    const f = inferFormat(cmd);
    return f === "none" ? cmd : f;
  };

  const [shareCode, setShareCode] = useState<string | null>(null);
  const [shareLive, setShareLive] = useState(true);
  const [connected, setConnected] = useState(false);
  const [reconnecting, setReconnecting] = useState(false);
  const [sessions, setSessions] = useState<DaemonSessionMeta[]>([]);
  const [err, setErr] = useState<string | null>(null);
  const [codeInput, setCodeInput] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    void window.api.remoteShareStatus().then((s) => {
      setShareCode(s.sharing ? s.code : null);
      setShareLive(s.live);
    });
    void window.api.remoteConnectStatus().then((s) => setConnected(s.connected));
    const offState = window.api.onRemoteConnectState((info) => {
      if (info.state === "reconnecting") {
        setConnected(true);
        setReconnecting(true);
      } else if (info.state === "disconnected") {
        setConnected(false);
        setReconnecting(false);
        onOpen(null);
      } else {
        setReconnecting(false);
        void window.api.remoteSessionList().then(setSessions).catch(() => {});
      }
    });
    const offShare = window.api.onRemoteShareChanged((info) => setShareLive(info.live));
    return () => {
      offState();
      offShare();
    };
  }, []);

  useEffect(() => {
    if (!connected) {
      setSessions([]);
      return;
    }
    void window.api.remoteSessionList().then(setSessions).catch(() => {});
    const off = window.api.onRemoteSessionChanged((s) => setSessions(s));
    return off;
  }, [connected]);

  const run = (p: Promise<unknown>) => {
    setBusy(true);
    return p.catch((e) => setErr(t("remote.error", { msg: String(e) }))).finally(() => setBusy(false));
  };

  const startShare = () => {
    if (!relayUrl) { setErr(t("remote.needRelayUrl")); return; }
    setErr(null);
    setShareLive(true);
    void run(window.api.remoteShareStart().then((code) => setShareCode(code)));
  };
  const stopShare = () =>
    void run(window.api.remoteShareStop().then(() => setShareCode(null)));

  const connect = () => {
    if (!relayUrl) { setErr(t("remote.needRelayUrl")); return; }
    setErr(null);
    void run(window.api.remoteConnect(codeInput.trim()).then(() => setConnected(true)));
  };
  const disconnect = () =>
    void run(
      window.api.remoteDisconnect().then(() => {
        setConnected(false);
        setReconnecting(false);
        onOpen(null);
      })
    );

  return (
    <div className="remote-panel">
      <div className="panel-header">
        <span className="panel-title">{t("remote.title")}</span>
      </div>

      <div className="remote-panel-body">
        <label className="remote-relay">
          <span className="remote-relay-label">{t("remote.relayUrl")}</span>
          <input
            type="text"
            value={relayUrl}
            placeholder={t("remote.relayUrlPlaceholder")}
            disabled={connected || !!shareCode}
            onChange={(e) => void update({ relayUrl: e.target.value })}
          />
        </label>

        {!connected && (
        <div className="remote-section">
          {shareCode ? (
            <div className="remote-share-active">
              <div className="remote-share-label">
                {shareLive ? t("remote.sharing") : t("remote.shareReconnecting")}
              </div>
              <code className="remote-code">{shareCode}</code>
              <div className="remote-share-actions">
                <button onClick={() => void navigator.clipboard.writeText(shareCode)}>
                  {t("remote.copyCode")}
                </button>
                <button onClick={stopShare} disabled={busy}>
                  {t("remote.stopSharing")}
                </button>
              </div>
            </div>
          ) : (
            <button className="primary" onClick={startShare} disabled={busy}>
              {t("remote.share")}
            </button>
          )}
        </div>
        )}

        {!shareCode && (
        <div className="remote-section">
          {connected ? (
            <div className="remote-connect-active">
              <div className="remote-connect-status">
                <span>{reconnecting ? t("remote.reconnecting") : t("remote.connected")}</span>
                <button onClick={disconnect} disabled={busy}>
                  {t("remote.disconnect")}
                </button>
              </div>
              <div className="remote-sessions-title">{t("remote.remoteSessions")}</div>
              {sessions.length === 0 ? (
                <div className="empty">{t("remote.noSessions")}</div>
              ) : (
                <ul className="remote-session-list">
                  {sessions.map((s) => (
                    <li key={s.key} className="remote-session-row">
                      <span className="remote-session-info">
                        {s.cwd} · {tabName(s.cmd)}
                      </span>
                      <button
                        className={open?.key === s.key ? "active" : ""}
                        onClick={() => onOpen(s)}
                      >
                        {t("remote.open")}
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          ) : (
            <div className="remote-connect-form">
              <input
                type="text"
                value={codeInput}
                placeholder={t("remote.codePlaceholder")}
                onChange={(e) => setCodeInput(e.target.value)}
              />
              <button className="primary" onClick={connect} disabled={busy}>
                {t("remote.connect")}
              </button>
            </div>
          )}
        </div>
        )}

        {err && <div className="remote-error">{err}</div>}
      </div>
    </div>
  );
}
