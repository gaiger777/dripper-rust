import { useEffect, useMemo, useRef, useState } from "react";
import type { CliProfile, HarnessAgent } from "../global";
import { useSettings } from "../SettingsContext";

export type ActiveResourceKind = "skill" | "agent" | "command";

// "Recently Used" semantics: keep a resource visible as long as its owning
// session emitted an event within the shared Pulse window (settings.
// pulseWindowMin) — the same window the tool tape, hot files, and timeline use.
const SESSION_GC_INTERVAL_MS = 30_000;

export interface SkillInUse {
  name: string;
  // null for built-in sub-agents (Explore, Plan, general-purpose, …) that
  // don't have an on-disk SKILL.md / agent file. UI renders these as
  // non-clickable rows.
  path: string | null;
  resourceKind: ActiveResourceKind;
  agent: HarnessAgent;
  sessionId: string;
  lastSeenAt: number;
}

function uniqueAgents(profiles: CliProfile[]): HarnessAgent[] {
  const set = new Set<HarnessAgent>();
  for (const p of profiles) {
    if (p.format === "claude") set.add("claude");
    else if (p.format === "cursor") set.add("cursor");
    else if (p.format === "agy") set.add("agy");
    else if (p.format === "codex") set.add("codex");
  }
  return [...set].sort();
}

function normalizeName(name: string): string {
  const idx = name.indexOf(":");
  return idx >= 0 ? name.slice(idx + 1) : name;
}

function keyFor(agent: HarnessAgent, name: string): string {
  return `${agent}::${normalizeName(name)}`;
}

// Prefer the entry whose path is more likely to exist on disk. The harness
// parser emits two flavors of "live" events for the same skill: one from the
// Skill tool call (name like `superpowers:brainstorming`, path is a speculative
// project-local guess that often doesn't exist) and one from the subsequent
// Read of the actual SKILL.md (name like `brainstorming`, path is the real
// plugin-cache file). Treat the un-prefixed-name variant as authoritative.
// Also: if one variant has a real path and the other doesn't, prefer the one
// with a path (a built-in agent emission can be superseded by a real file
// reference once a Read fires).
function preferIncoming(existing: SkillInUse, incoming: SkillInUse): boolean {
  if (existing.path && !incoming.path) return false;
  if (!existing.path && incoming.path) return true;
  const existingHasNs = existing.name.includes(":");
  const incomingHasNs = incoming.name.includes(":");
  if (existingHasNs && !incomingHasNs) return true;
  if (!existingHasNs && incomingHasNs) return false;
  return incoming.lastSeenAt >= existing.lastSeenAt;
}

export function useSkillsInUse(
  profiles: CliProfile[],
  projectRoot: string | null
): SkillInUse[] {
  const { settings } = useSettings();
  const maxItems = settings.skillsMax;
  // Read the shared Pulse window through a ref so changing the slider doesn't
  // tear down the subscription effect (and wipe the accumulated list).
  const windowMsRef = useRef(settings.pulseWindowMin * 60_000);
  windowMsRef.current = settings.pulseWindowMin * 60_000;
  // Key by (agent, name) so a single resource name doesn't appear twice even
  // when the harness reports it under multiple paths (e.g. global vs plugin
  // copies of the same skill) or under different `resourceKind` labels.
  const [byKey, setByKey] = useState<Map<string, SkillInUse>>(new Map());
  // (agent → (sessionId → lastSeenAt ms)). Sessions are GC'd by the
  // interval below once they stop emitting events.
  const liveByAgentRef = useRef<Map<HarnessAgent, Map<string, number>>>(new Map());
  const agentsKey = uniqueAgents(profiles).join(",");

  useEffect(() => {
    setByKey(new Map());
    liveByAgentRef.current = new Map();
    const agents = agentsKey ? (agentsKey.split(",") as HarnessAgent[]) : [];
    const offFns: (() => void)[] = [];

    const sweepStale = (): void => {
      const cutoff = Date.now() - windowMsRef.current;
      let dropped = false;
      for (const sessions of liveByAgentRef.current.values()) {
        for (const [sid, ts] of sessions) {
          if (ts < cutoff) {
            sessions.delete(sid);
            dropped = true;
          }
        }
      }
      if (!dropped) return;
      setByKey((prev) => {
        let mutated = false;
        let next = prev;
        for (const [k, m] of prev) {
          const sessions = liveByAgentRef.current.get(m.agent);
          if (!sessions || !sessions.has(m.sessionId)) {
            if (next === prev) next = new Map(prev);
            next.delete(k);
            mutated = true;
          }
        }
        return mutated ? next : prev;
      });
    };
    const gcId = window.setInterval(sweepStale, SESSION_GC_INTERVAL_MS);

    for (const agent of agents) {
      liveByAgentRef.current.set(agent, new Map());
      const off = window.api.onHarnessActivity(agent, projectRoot, (ev) => {
        const sessions = liveByAgentRef.current.get(agent)!;
        const at = Date.parse(ev.at);
        const ts = Number.isFinite(at) ? at : Date.now();
        if (
          (ev.kind === "session_started" ||
            ev.kind === "session_active" ||
            ev.kind === "live" ||
            ev.kind === "user_prompt") &&
          // Drop primed events outside the recency window so cold-start
          // replays don't briefly resurrect dormant sessions before GC.
          Date.now() - ts < windowMsRef.current
        ) {
          const prev = sessions.get(ev.sessionId) ?? 0;
          sessions.set(ev.sessionId, Math.max(prev, ts));
        } else if (ev.kind === "session_ended") {
          sessions.delete(ev.sessionId);
        }

        setByKey((prev) => {
          let mutated = false;
          let next = prev;
          for (const [k, m] of prev) {
            const live = liveByAgentRef.current.get(m.agent);
            if (!live || !live.has(m.sessionId)) {
              if (next === prev) next = new Map(prev);
              next.delete(k);
              mutated = true;
            }
          }

          if (
            ev.kind === "live" &&
            (ev.resourceKind === "skill" ||
              ev.resourceKind === "agent" ||
              ev.resourceKind === "command") &&
            // primeFile replays transcript tails with the file's mtime;
            // anything older than the recency window is a stale historical
            // event we don't want to surface.
            Date.now() - (Date.parse(ev.at) || 0) < windowMsRef.current
          ) {
            const at = Date.parse(ev.at);
            const ts = Number.isFinite(at) ? at : Date.now();
            const k = keyFor(ev.agent, ev.name);
            const existing = next.get(k);
            // Built-in sub-agents (Explore, Plan, …) emit path: null. Keep
            // them in the list so the panel reflects "what's running now",
            // even when there's no file to open. SkillsInUseList renders
            // path-less rows as non-clickable.
            const entry: SkillInUse = {
              name: ev.name,
              path: ev.path ?? null,
              resourceKind: ev.resourceKind,
              agent: ev.agent,
              sessionId: ev.sessionId,
              lastSeenAt: ts,
            };
            if (!existing || preferIncoming(existing, entry)) {
              if (next === prev) next = new Map(prev);
              next.set(k, entry);
              mutated = true;
            } else if (ts > existing.lastSeenAt) {
              if (next === prev) next = new Map(prev);
              next.set(k, { ...existing, lastSeenAt: ts });
              mutated = true;
            }
          }

          return mutated ? next : prev;
        });
      });
      offFns.push(off);
    }
    return () => {
      window.clearInterval(gcId);
      for (const f of offFns) f();
    };
  }, [agentsKey, projectRoot]);

  return useMemo(
    () =>
      [...byKey.values()]
        .sort((a, b) => b.lastSeenAt - a.lastSeenAt)
        .slice(0, maxItems),
    [byKey, maxItems]
  );
}
