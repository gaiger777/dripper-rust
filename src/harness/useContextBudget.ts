import { useEffect, useRef, useState } from "react";
import type { HarnessEvent } from "./types";
import type { ClaudeStatus } from "../global";

export interface ContextBudget {
  sessionId: string | null;
  tokens: number;
  windowSize: number;
  usedPct: number | null;
  // True when the latest turn has ended (no prompt in flight) — the only
  // safe moment to inject a handoff prompt into the TUI.
  idle: boolean;
  lastTurnEndedAt: number;
  // A turn ended while we were watching. A status file can outlive the claude
  // process that wrote it, so only a session observed live may trigger a handoff.
  observedLive: boolean;
}

interface SessionRec {
  lastPromptAt: number;
  lastTurnEndedAt: number;
}

const EMPTY: ContextBudget = {
  sessionId: null,
  tokens: 0,
  windowSize: 0,
  usedPct: null,
  idle: true,
  lastTurnEndedAt: 0,
  observedLive: false,
};

// Tracks the claude session running in one terminal (`${projectRoot}:${profileId}`).
// The session id and context size come from that terminal's statusLine feed
// (see electron/ipc/claude-status.ts), so /clear and other sessions in the same
// folder can't mix in; the transcript only supplies turn boundaries.
export function useContextBudget(
  projectRoot: string | null,
  profileId: string | null,
  enabled: boolean
): ContextBudget {
  const recs = useRef(new Map<string, SessionRec>());
  const [budget, setBudget] = useState<ContextBudget>(EMPTY);

  useEffect(() => {
    recs.current = new Map();
    setBudget(EMPTY);
    if (!enabled || !projectRoot || !profileId) return;
    const mountedAt = Date.now();
    let status: ClaudeStatus | null = null;

    const publish = () => {
      const sid = status?.sessionId;
      if (!status || !sid) return setBudget(EMPTY);
      const r = recs.current.get(sid);
      const usedPct =
        status.usedPct ??
        (status.windowSize > 0 ? (status.tokens / status.windowSize) * 100 : null);
      setBudget({
        sessionId: sid,
        tokens: status.tokens,
        windowSize: status.windowSize,
        usedPct,
        idle: !r || r.lastTurnEndedAt >= r.lastPromptAt,
        lastTurnEndedAt: r?.lastTurnEndedAt ?? 0,
        observedLive: !!r && r.lastTurnEndedAt >= mountedAt,
      });
    };

    const handle = (ev: HarnessEvent) => {
      if (ev.kind !== "user_prompt" && ev.kind !== "turn_ended") return;
      const parsed = Date.parse(ev.at);
      const at = Number.isFinite(parsed) ? parsed : Date.now();
      const r = recs.current.get(ev.sessionId) ?? { lastPromptAt: 0, lastTurnEndedAt: 0 };
      if (ev.kind === "user_prompt") {
        if (at > r.lastPromptAt) r.lastPromptAt = at;
      } else if (at > r.lastTurnEndedAt) {
        r.lastTurnEndedAt = at;
      }
      recs.current.set(ev.sessionId, r);
      publish();
    };

    const unStatus = window.api.onClaudeStatus(`${projectRoot}:${profileId}`, (s) => {
      status = s;
      publish();
    });
    const unHarness = window.api.onHarnessActivity("claude", projectRoot, handle);
    return () => {
      unStatus();
      unHarness();
    };
  }, [projectRoot, profileId, enabled]);

  return budget;
}
