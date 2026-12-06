import { useEffect, useMemo, useRef, useState } from "react";
import { useT } from "./i18n/LocaleContext";
import type { CliProfile, DaemonSessionMeta } from "./global";

function basename(p: string): string {
  const parts = p.replace(/\/+$/, "").split("/");
  return parts[parts.length - 1] || p;
}

interface Props {
  profiles: CliProfile[];
  currentRoot: string | null;
  onActivate: (cwd: string, profileId: string) => void;
}

// Tab-bar dropdown listing every live daemon session, grouped by root. Click a
// row to switch to that root + profile (re-attaches); ✕ kills the session.
// Also hosts the "keep sessions on quit" toggle since it's the session hub.
export function SessionDropdown({ profiles, currentRoot, onActivate }: Props) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [sessions, setSessions] = useState<DaemonSessionMeta[]>([]);
  const [keepAlive, setKeepAlive] = useState(true);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    void window.api.sessionList().then(setSessions);
    const unsub = window.api.onSessionChanged(setSessions);
    void window.api.sessionGetKeepAlive().then(setKeepAlive);
    return unsub;
  }, []);

  useEffect(() => {
    if (!open) return;
    const onDoc = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", onDoc);
    return () => document.removeEventListener("mousedown", onDoc);
  }, [open]);

  const ago = (ms: number): string => {
    const sec = Math.max(0, Math.floor((Date.now() - ms) / 1000));
    if (sec < 60) return t("time.secAgo", { n: sec });
    const m = Math.floor(sec / 60);
    if (m < 60) return t("time.minAgo", { n: m });
    const h = Math.floor(m / 60);
    if (h < 24) return t("time.hourAgo", { n: h });
    return t("time.dayAgo", { n: Math.floor(h / 24) });
  };

  const labelFor = (s: DaemonSessionMeta): string =>
    profiles.find((p) => p.id === s.profileId)?.label ?? s.cmd;

  const groups = useMemo(() => {
    const byRoot = new Map<string, DaemonSessionMeta[]>();
    for (const s of sessions) {
      const arr = byRoot.get(s.cwd) ?? [];
      arr.push(s);
      byRoot.set(s.cwd, arr);
    }
    return [...byRoot.entries()];
  }, [sessions]);

  const toggleKeepAlive = () => {
    const next = !keepAlive;
    setKeepAlive(next);
    void window.api.sessionSetKeepAlive(next);
  };

  return (
    <div className="session-dropdown" ref={ref} style={{ position: "relative" }}>
      <button
        className="terminal-tab-sessions"
        onClick={() => setOpen((o) => !o)}
        title={t("terminal.sessions.button")}
        aria-label={t("terminal.sessions.button")}
      >
        <i className="codicon codicon-server-process" />
        <span>{sessions.length}</span>
      </button>
      {open && (
        <div
          className="session-dropdown-panel"
          style={{
            position: "absolute",
            top: "100%",
            right: 0,
            zIndex: 50,
            minWidth: 280,
            maxHeight: 360,
            overflowY: "auto",
            background: "#252526",
            border: "1px solid #3c3c3c",
            borderRadius: 4,
            padding: 6,
            boxShadow: "0 4px 12px rgba(0,0,0,0.4)",
          }}
        >
          <label
            style={{
              display: "flex",
              alignItems: "center",
              gap: 6,
              padding: "4px 6px",
              fontSize: 12,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              checked={keepAlive}
              onChange={toggleKeepAlive}
            />
            {t("settings.keepAlive.label")}
          </label>
          <div style={{ borderTop: "1px solid #3c3c3c", margin: "4px 0" }} />
          {sessions.length === 0 ? (
            <div style={{ padding: "8px 6px", fontSize: 12, opacity: 0.6 }}>
              {t("terminal.sessions.empty")}
            </div>
          ) : (
            groups.map(([cwd, rows]) => (
              <div key={cwd} style={{ marginBottom: 6 }}>
                <div
                  style={{
                    fontSize: 11,
                    opacity: 0.55,
                    padding: "2px 6px",
                    textTransform: "uppercase",
                  }}
                  title={cwd}
                >
                  {basename(cwd)}
                </div>
                {rows.map((s) => (
                  <div
                    key={s.key}
                    className="session-row"
                    style={{
                      display: "flex",
                      alignItems: "center",
                      gap: 6,
                      padding: "3px 6px",
                      borderRadius: 3,
                      cursor: s.profileId ? "pointer" : "default",
                    }}
                    onClick={() => {
                      if (!s.profileId) return;
                      onActivate(s.cwd, s.profileId);
                      setOpen(false);
                    }}
                    title={
                      s.cwd === currentRoot
                        ? t("terminal.sessions.reattach")
                        : t("terminal.sessions.switchAndReattach")
                    }
                  >
                    <span
                      style={{
                        width: 7,
                        height: 7,
                        borderRadius: "50%",
                        flex: "0 0 auto",
                        background:
                          s.status === "running" ? "#4ec9b0" : "#888",
                      }}
                    />
                    <span style={{ fontSize: 12, flex: 1, minWidth: 0 }}>
                      {labelFor(s)}
                      {s.status === "exited" && (
                        <span style={{ opacity: 0.5 }}>
                          {" "}
                          · {t("terminal.sessions.exited")}
                        </span>
                      )}
                    </span>
                    <span style={{ fontSize: 11, opacity: 0.5 }}>
                      {ago(s.lastActivityAt)}
                    </span>
                    <button
                      className="session-row-kill"
                      onClick={(e) => {
                        e.stopPropagation();
                        void window.api.sessionKill(s.key);
                      }}
                      title={t("terminal.sessions.kill")}
                      aria-label={t("terminal.sessions.kill")}
                      style={{
                        border: "none",
                        background: "transparent",
                        color: "inherit",
                        cursor: "pointer",
                        opacity: 0.6,
                      }}
                    >
                      ×
                    </button>
                  </div>
                ))}
              </div>
            ))
          )}
        </div>
      )}
    </div>
  );
}
