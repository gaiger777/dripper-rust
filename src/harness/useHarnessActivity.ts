import { useEffect, useMemo, useRef, useState } from "react";
import type { HarnessAgent, HarnessEvent } from "./types";

interface Record {
  lastLiveAt: number;
  lastTouchedAt: number;
}

interface ActivityState {
  liveSessions: number;
  byPath: ReadonlyMap<string, { live: boolean; recent: boolean; lastUsedAt: number }>;
  byName: ReadonlyMap<string, { live: boolean; recent: boolean; lastUsedAt: number }>;
  staleSince: number | null;
  lastEventAt: number | null;
}

const LIVE_MS = 30_000;
const RECENT_MS = 24 * 60 * 60 * 1000;
const STALE_MS = 6_000;
const TICK_MS = 1_000;

function tickState(
  rec: Map<string, Record>,
  recByName: Map<string, Record>,
  sessionActivity: Map<string, number>,
  lastEventAt: number | null
): ActivityState {
  const now = Date.now();
  const project = (r: Record) => ({
    live: now - r.lastLiveAt <= LIVE_MS,
    recent: now - r.lastTouchedAt <= RECENT_MS,
    lastUsedAt: Math.max(r.lastLiveAt, r.lastTouchedAt),
  });
  const byPath = new Map<string, ReturnType<typeof project>>();
  for (const [k, v] of rec) byPath.set(k, project(v));
  const byName = new Map<string, ReturnType<typeof project>>();
  for (const [k, v] of recByName) byName.set(k, project(v));
  let live = 0;
  for (const at of sessionActivity.values()) {
    if (now - at <= LIVE_MS) live++;
  }
  const stale =
    live > 0 && lastEventAt && now - lastEventAt > STALE_MS ? lastEventAt : null;
  return {
    liveSessions: live,
    byPath,
    byName,
    staleSince: stale,
    lastEventAt,
  };
}

export function useHarnessActivity(
  agent: HarnessAgent,
  projectRoot: string | null,
  resubscribeNonce: number = 0
): ActivityState {
  const records = useRef(new Map<string, Record>());
  const recordsByName = useRef(new Map<string, Record>());
  const sessionActivity = useRef(new Map<string, number>());
  const lastEventAt = useRef<number | null>(null);
  const [state, setState] = useState<ActivityState>(() =>
    tickState(records.current, recordsByName.current, sessionActivity.current, null)
  );

  useEffect(() => {
    const handle = (ev: HarnessEvent) => {
      const now = Date.now();
      const parsed = Date.parse(ev.at);
      const at = Number.isFinite(parsed) ? Math.min(parsed, now) : now;
      if (ev.kind === "session_ended") {
        sessionActivity.current.delete(ev.sessionId);
        return;
      }
      if (ev.kind === "session_started") {
        // session_started 자체는 활동이 아님 — file birthtime이라 live 카운트에 넣지 않음.
        return;
      }
      if (at > (lastEventAt.current ?? 0)) lastEventAt.current = at;
      if (ev.kind === "session_active") {
        const prev = sessionActivity.current.get(ev.sessionId) ?? 0;
        if (at > prev) sessionActivity.current.set(ev.sessionId, at);
        return;
      }
      if (ev.kind === "live") {
        const prev = sessionActivity.current.get(ev.sessionId) ?? 0;
        if (at > prev) sessionActivity.current.set(ev.sessionId, at);
        const r =
          (ev.path && records.current.get(ev.path)) ||
          recordsByName.current.get(ev.name) ||
          { lastLiveAt: 0, lastTouchedAt: 0 };
        if (at > r.lastLiveAt) r.lastLiveAt = at;
        if (ev.path) records.current.set(ev.path, r);
        recordsByName.current.set(ev.name, r);
      } else if (ev.kind === "touched") {
        const r = records.current.get(ev.path) ?? { lastLiveAt: 0, lastTouchedAt: 0 };
        if (at > r.lastTouchedAt) r.lastTouchedAt = at;
        records.current.set(ev.path, r);
      }
    };
    const off = window.api.onHarnessActivity(agent, projectRoot, handle);
    return () => {
      off();
      records.current = new Map();
      recordsByName.current = new Map();
      sessionActivity.current = new Map();
      lastEventAt.current = null;
      setState(tickState(new Map(), new Map(), new Map(), null));
    };
  }, [agent, projectRoot, resubscribeNonce]);

  useEffect(() => {
    const t = setInterval(() => {
      setState(
        tickState(
          records.current,
          recordsByName.current,
          sessionActivity.current,
          lastEventAt.current
        )
      );
    }, TICK_MS);
    return () => clearInterval(t);
  }, []);

  return useMemo(() => state, [state]);
}
