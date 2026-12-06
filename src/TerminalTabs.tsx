import { useEffect, useMemo, useState } from "react";
import { Terminal } from "./Terminal";
import { basename } from "./FileTree";
import { PromptEditor } from "./PromptEditor";
import { ProfileDialog } from "./cli/ProfileDialog";
import { SessionDropdown } from "./SessionDropdown";
import type {
  CliProfile,
  CreateJobArgs,
  Job,
  JobDispatch,
} from "./global";
import { useT } from "./i18n/LocaleContext";
import { ContextBanner, ContextGauge, useContextReset } from "./ContextReset";

interface Props {
  root: string;
  profiles: CliProfile[];
  loading: boolean;
  save: (profile: Partial<CliProfile>) => Promise<CliProfile>;
  remove: (id: string) => Promise<void>;
  onActiveProfileChange?: (profile: CliProfile | null) => void;
  onCreateJob?: (args: CreateJobArgs) => Promise<Job>;
  onUpdateDispatch?: (
    jobId: string,
    profileId: string,
    patch: Partial<JobDispatch>
  ) => Promise<void>;
  onJobCreated?: (jobId: string) => void;
  onChangeRoot?: (root: string) => void;
}

export function TerminalTabs({
  root,
  profiles,
  loading,
  save,
  remove,
  onActiveProfileChange,
  onCreateJob,
  onUpdateDispatch,
  onJobCreated,
  onChangeRoot,
}: Props) {
  const t = useT();
  const [activeId, setActiveId] = useState<string | null>(null);
  const [exited, setExited] = useState<Record<string, boolean>>({});
  const [nonce, setNonce] = useState<Record<string, number>>({});
  const [editingProfile, setEditingProfile] = useState<CliProfile | null>(null);
  const [creating, setCreating] = useState(false);

  useEffect(() => {
    if (!activeId && profiles.length > 0) setActiveId(profiles[0].id);
    if (activeId && !profiles.some((p) => p.id === activeId)) {
      setActiveId(profiles[0]?.id ?? null);
    }
  }, [profiles, activeId]);

  useEffect(() => {
    setExited({});
    setNonce({});
  }, [root]);

  useEffect(() => {
    const focusHandler = (e: Event) => {
      const detail = (e as CustomEvent<{ target: string }>).detail;
      if (!detail?.target) return;
      const byKey =
        profiles.find((p) => p.id === detail.target) ??
        profiles.find((p) => p.label === detail.target) ??
        profiles.find(
          (p) =>
            (detail.target === "claude" && p.format === "claude") ||
            (detail.target === "cursor" && p.format === "cursor")
        );
      if (byKey) setActiveId(byKey.id);
    };
    window.addEventListener("dripper:focus-terminal", focusHandler);
    return () =>
      window.removeEventListener("dripper:focus-terminal", focusHandler);
  }, [profiles]);

  useEffect(() => {
    // Re-dispatch legacy "claude"/"cursor" target events to the active
    // profile's id so multiple same-format profiles don't all receive
    // the same input.
    const handler = (e: Event) => {
      const detail = (e as CustomEvent<{ target: string }>).detail;
      if (!detail?.target) return;
      if (detail.target !== "claude" && detail.target !== "cursor") return;
      const active = profiles.find((p) => p.id === activeId);
      if (!active) return;
      const legacyFormat = active.format === "cursor" ? "cursor" : "claude";
      if (legacyFormat !== detail.target) return;
      const rest = { ...(e as CustomEvent).detail, target: active.id };
      window.dispatchEvent(
        new CustomEvent("dripper:send-to-terminal", { detail: rest })
      );
    };
    window.addEventListener("dripper:send-to-terminal", handler);
    return () =>
      window.removeEventListener("dripper:send-to-terminal", handler);
  }, [profiles, activeId]);

  useEffect(() => {
    const active = profiles.find((p) => p.id === activeId) ?? null;
    onActiveProfileChange?.(active);
  }, [activeId, profiles, onActiveProfileChange]);

  // Explicit restart = a genuinely new daemon session. Kill the existing one
  // first (the daemon deletes it synchronously) so the remount below ensures a
  // fresh spawn instead of re-attaching to the same `${root}:${id}` session.
  const restart = (id: string) => {
    setActiveId(id);
    setExited((s) => ({ ...s, [id]: false }));
    void window.api.sessionKill(`${root}:${id}`).finally(() => {
      setNonce((s) => ({ ...s, [id]: (s[id] ?? 0) + 1 }));
    });
  };

  // Deleting a profile also kills its background daemon session.
  const removeProfile = async (id: string) => {
    await window.api.sessionKill(`${root}:${id}`).catch(() => {});
    await remove(id);
  };

  // Activate a session from the dropdown: switch the explorer root if needed
  // (profiles are global so the same tab exists there), then select the tab —
  // the Terminal re-attaches to the live session on mount/activation.
  const activateSession = (cwd: string, profileId: string) => {
    if (cwd !== root) onChangeRoot?.(cwd);
    setActiveId(profileId);
  };

  const activeProfile = useMemo(
    () => profiles.find((p) => p.id === activeId) ?? null,
    [profiles, activeId]
  );

  const promptTarget = activeProfile?.id ?? "";

  const claudeTarget =
    activeProfile?.format === "claude"
      ? activeProfile.id
      : (profiles.find((p) => p.format === "claude")?.id ?? null);
  const contextReset = useContextReset(root, claudeTarget, !!claudeTarget);

  return (
    <>
      <div className="panel-header">
        <div className="terminal-tab-bar" role="tablist">
          {profiles.map((p) => {
            const cmdline = `${p.cmd}${p.args.length ? " " + p.args.join(" ") : ""}`;
            return (
            <div
              key={p.id}
              className={`terminal-tab-group${activeId === p.id ? " active" : ""}`}
            >
              <button
                role="tab"
                aria-selected={activeId === p.id}
                className={`terminal-tab${activeId === p.id ? " active" : ""}${exited[p.id] ? " exited" : ""}`}
                onClick={() => setActiveId(p.id)}
                title={t("terminal.tabs.tabTip", {
                  cmdline,
                  folder: basename(root),
                })}
                onContextMenu={(e) => {
                  e.preventDefault();
                  setEditingProfile(p);
                }}
              >
                {p.label}
                {exited[p.id] && <span className="terminal-tab-dead-dot" />}
              </button>
            </div>
            );
          })}
          <div className="terminal-tab-actions" role="group">
            <button
              className="terminal-tab-add"
              onClick={() => setCreating(true)}
              title={t("terminal.tabs.addProfile")}
              aria-label={t("terminal.tabs.addProfile")}
              disabled={loading}
            >
              <i className="codicon codicon-add" />
            </button>
            {activeProfile && (
              <>
              <button
                className={`terminal-tab-restart${exited[activeProfile.id] ? " exited" : ""}`}
                onClick={() => {
                  // Running session: confirm before killing it. Exited session:
                  // nothing to lose, so restart straight away.
                  if (
                    !exited[activeProfile.id] &&
                    !confirm(
                      t("terminal.tabs.restartConfirm", {
                        label: activeProfile.label,
                      })
                    )
                  )
                    return;
                  restart(activeProfile.id);
                }}
                title={t("terminal.tabs.restart", { cmd: activeProfile.cmd })}
                aria-label={t("terminal.tabs.restart", {
                  cmd: activeProfile.cmd,
                })}
              >
                <i className="codicon codicon-debug-restart" />
              </button>
              <button
                className="terminal-tab-edit"
                onClick={() => setEditingProfile(activeProfile)}
                title={t("terminal.tabs.editProfile")}
                aria-label={t("terminal.tabs.editProfile")}
              >
                <i className="codicon codicon-edit" />
              </button>
              <button
                className="terminal-tab-close"
                onClick={() => {
                  if (
                    confirm(
                      t("terminal.tabs.deleteProfileConfirm", {
                        label: activeProfile.label,
                      })
                    )
                  ) {
                    void removeProfile(activeProfile.id);
                  }
                }}
                title={t("terminal.tabs.deleteProfile")}
                aria-label={t("terminal.tabs.deleteProfile")}
              >
                <i className="codicon codicon-close" />
              </button>
              </>
            )}
          </div>
          <div
            style={{ marginLeft: "auto", display: "flex", alignItems: "center" }}
          >
            <ContextGauge reset={contextReset} />
            <SessionDropdown
              profiles={profiles}
              currentRoot={root}
              onActivate={activateSession}
            />
          </div>
        </div>
      </div>
      <ContextBanner reset={contextReset} />
      <div className="panel-body terminal-panel-body">
        {profiles.map((p) => (
          <div
            key={p.id}
            className={`terminal-slot${activeId === p.id ? "" : " inactive"}`}
          >
            <Terminal
              key={`${root}:${p.id}:${nonce[p.id] ?? 0}`}
              cwd={root}
              cmd={p.cmd}
              args={p.args}
              targetKey={p.id}
              format={p.format}
              onExit={() => setExited((st) => ({ ...st, [p.id]: true }))}
            />
          </div>
        ))}
      </div>
      <PromptEditor
        target={promptTarget}
        profiles={profiles}
        projectRoot={root}
        onCreateJob={onCreateJob}
        onUpdateDispatch={onUpdateDispatch}
        onJobCreated={onJobCreated}
      />
      {(creating || editingProfile) && (
        <ProfileDialog
          profile={editingProfile}
          onSave={async (next) => {
            const saved = await save(next);
            // 편집으로 연결 정보를 고친 경우, 해당 탭을 새 정보로 재시작해
            // 이전 실패 세션의 exited 상태(↻ 리프레시 버튼)를 정리한다.
            if (editingProfile && saved?.id) restart(saved.id);
          }}
          onDelete={async (id) => {
            await removeProfile(id);
          }}
          onClose={() => {
            setCreating(false);
            setEditingProfile(null);
          }}
        />
      )}
    </>
  );
}
