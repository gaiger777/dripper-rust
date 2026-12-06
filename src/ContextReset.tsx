import { useCallback, useEffect, useRef, useState } from "react";
import { useContextBudget, type ContextBudget } from "./harness/useContextBudget";
import { useSettings } from "./SettingsContext";
import { useT } from "./i18n/LocaleContext";
import type { AppSettings } from "./global";

type Phase = "idle" | "writing" | "clearing";

const WRITE_TIMEOUT_MS = 10 * 60_000;

const sleep = (ms: number) => new Promise<void>((r) => window.setTimeout(r, ms));

function fmtK(n: number): string {
  return `${Math.round(n / 1000)}k`;
}

function fmtPct(n: number): string {
  return `${Math.round(n)}%`;
}

function sendToTerminal(target: string, text: string) {
  window.dispatchEvent(
    new CustomEvent("dripper:send-to-terminal", {
      detail: { target, text, submit: true },
    })
  );
}

export interface ContextReset {
  budget: ContextBudget;
  limitPct: number;
  over: boolean;
  phase: Phase;
  error: string | null;
  showBanner: boolean;
  run: () => void;
  dismiss: () => void;
  clearError: () => void;
}

export function useContextReset(
  root: string,
  target: string | null,
  isClaude: boolean
): ContextReset {
  const t = useT();
  const { settings } = useSettings();
  const budget = useContextBudget(root, target, isClaude);
  const budgetRef = useRef(budget);
  budgetRef.current = budget;
  const [phase, setPhase] = useState<Phase>("idle");
  const [error, setError] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState<Set<string>>(new Set());
  const handled = useRef(new Set<string>());
  const runId = useRef(0);
  const failedAtTurn = useRef(0);

  useEffect(() => {
    runId.current++;
    setPhase("idle");
    setError(null);
  }, [root]);

  const limitPct = settings.contextLimitPct;
  const sid = budget.sessionId;
  const over =
    isClaude &&
    !!sid &&
    budget.observedLive &&
    budget.usedPct !== null &&
    budget.usedPct >= limitPct &&
    !handled.current.has(sid);

  const run = useCallback(() => {
    const b = budgetRef.current;
    if (!target || !b.sessionId || !b.idle) return;
    const id = ++runId.current;
    const live = () => runId.current === id;
    const sessionId = b.sessionId;
    const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
    const rel = `.dripper/handoff/${stamp}.md`;
    const abs = `${root}/${rel}`;
    const startTurn = b.lastTurnEndedAt;

    const fail = (msg: string) => {
      failedAtTurn.current = budgetRef.current.lastTurnEndedAt;
      setPhase("idle");
      setError(msg);
    };

    void (async () => {
      setError(null);
      setPhase("writing");
      sendToTerminal(target, t("context.handoff.writePrompt", { path: rel }));
      const deadline = Date.now() + WRITE_TIMEOUT_MS;
      while (live() && budgetRef.current.lastTurnEndedAt <= startTurn) {
        if (Date.now() > deadline) {
          fail(t("context.error.timeout"));
          return;
        }
        await sleep(500);
      }
      if (!live()) return;
      const note = await window.api.readFileText(abs).catch(() => "");
      if (!note.trim()) {
        fail(t("context.error.noFile", { path: rel }));
        return;
      }
      // Mark handled only once the note exists: a write that failed (e.g. the
      // usage limit was hit) must stay eligible for a retry later.
      handled.current.add(sessionId);
      // /clear, not a process restart: the daemon session (and any remote
      // viewer attached to it) survives every failure mode.
      setPhase("clearing");
      sendToTerminal(target, "/clear");
      await sleep(2500);
      if (!live()) return;
      sendToTerminal(target, t("context.handoff.resumePrompt", { path: rel }));
      setPhase("idle");
    })();
  }, [root, target, t]);

  // A failure blocks auto-retry until a later turn completes — i.e. claude is
  // answering again (usage limit lifted) — so retries never spam a stuck TUI.
  useEffect(() => {
    if (error && budget.lastTurnEndedAt > failedAtTurn.current) setError(null);
  }, [error, budget.lastTurnEndedAt]);

  const autoReady = over && budget.idle && phase === "idle" && !error;
  useEffect(() => {
    if (settings.contextMode === "auto" && autoReady) run();
  }, [settings.contextMode, autoReady, run]);

  const dismiss = useCallback(() => {
    if (sid) setDismissed((s) => new Set(s).add(sid));
  }, [sid]);

  const showBanner =
    phase !== "idle" ||
    !!error ||
    (over && settings.contextMode === "banner" && !!sid && !dismissed.has(sid));

  return {
    budget,
    limitPct,
    over,
    phase,
    error,
    showBanner,
    run,
    dismiss,
    clearError: () => setError(null),
  };
}

export function ContextGauge({ reset }: { reset: ContextReset }) {
  const t = useT();
  const { settings, update } = useSettings();
  const [open, setOpen] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!wrapRef.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [open]);

  const { budget, limitPct } = reset;
  if (!budget.sessionId || budget.usedPct === null) return null;
  const ratio = Math.min(1, budget.usedPct / limitPct);
  const tip = t("context.gauge.tip", {
    tokens: fmtK(budget.tokens),
    window: fmtK(budget.windowSize),
    used: fmtPct(budget.usedPct),
    limit: fmtPct(limitPct),
  });
  const level = ratio >= 1 ? " over" : ratio >= 0.8 ? " warn" : "";

  return (
    <div className="context-gauge-wrap" ref={wrapRef}>
      <button
        className={`context-gauge${level}`}
        onClick={() => setOpen((v) => !v)}
        title={tip}
        aria-label={tip}
        aria-expanded={open}
      >
        <span className="context-gauge-num">{fmtPct(budget.usedPct)}</span>
        <span className="context-gauge-bar">
          <span style={{ width: `${ratio * 100}%` }} />
        </span>
      </button>
      {open && (
        <div className="active-jobs-settings-popover context-gauge-popover" role="dialog">
          <label className="active-jobs-settings-row">
            <span>{t("context.settings.limit")}</span>
            <LimitInput
              value={settings.contextLimitPct}
              onCommit={(n) => void update({ contextLimitPct: n })}
            />
          </label>
          <label className="active-jobs-settings-row">
            <span>{t("context.settings.mode")}</span>
            <select
              value={settings.contextMode}
              onChange={(e) =>
                void update({ contextMode: e.target.value as AppSettings["contextMode"] })
              }
            >
              <option value="banner">{t("context.settings.mode.banner")}</option>
              <option value="auto">{t("context.settings.mode.auto")}</option>
              <option value="off">{t("context.settings.mode.off")}</option>
            </select>
          </label>
          <p className="active-jobs-settings-hint">{t("context.settings.hint")}</p>
        </div>
      )}
    </div>
  );
}

function LimitInput({ value, onCommit }: { value: number; onCommit: (n: number) => void }) {
  const [draft, setDraft] = useState(String(value));
  useEffect(() => setDraft(String(value)), [value]);
  const commit = () => {
    const n = Number(draft);
    if (Number.isFinite(n) && n !== value) onCommit(n);
    else setDraft(String(value));
  };
  return (
    <input
      type="number"
      min={10}
      max={95}
      step={5}
      value={draft}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => e.key === "Enter" && commit()}
    />
  );
}

export function ContextBanner({ reset }: { reset: ContextReset }) {
  const t = useT();
  if (!reset.showBanner) return null;
  const { budget, limitPct, phase, error } = reset;

  if (error) {
    return (
      <div className="context-banner error" role="alert">
        <i className="codicon codicon-error" />
        <span className="context-banner-text">{error}</span>
        <button className="context-banner-btn" onClick={reset.clearError}>
          {t("context.banner.dismiss")}
        </button>
      </div>
    );
  }

  if (phase !== "idle") {
    return (
      <div className="context-banner" role="status">
        <i className="codicon codicon-loading codicon-modifier-spin" />
        <span className="context-banner-text">
          {t(`context.phase.${phase}`)}
        </span>
      </div>
    );
  }

  return (
    <div className="context-banner" role="status">
      <i className="codicon codicon-warning" />
      <span className="context-banner-text">
        {t("context.banner.over", {
          used: fmtPct(budget.usedPct ?? 0),
          tokens: fmtK(budget.tokens),
          limit: fmtPct(limitPct),
        })}
      </span>
      <button
        className="context-banner-btn primary"
        onClick={reset.run}
        disabled={!budget.idle}
        title={budget.idle ? undefined : t("context.banner.waitTurn")}
      >
        {t("context.banner.run")}
      </button>
      <button className="context-banner-btn" onClick={reset.dismiss}>
        {t("context.banner.later")}
      </button>
    </div>
  );
}
