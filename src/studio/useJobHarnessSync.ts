import { useEffect, useMemo } from "react";
import type { CliProfile, HarnessAgent } from "../global";

/**
 * Subscribes to harness activity for every agent that has at least one
 * registered profile and forwards each event to the main process via
 * `maestroOnHarnessEvent`. The main process is responsible for matching
 * sessions to Maestro dispatches, appending md-event sequences, and
 * spawning TERMINAL-type jobs for prompts typed directly into the
 * embedded terminal.
 *
 * One subscriber per (agent, projectRoot) — we don't multiplex per
 * profile because the harness transcripts live in the same dir for all
 * profiles of the same format.
 */
export function useJobHarnessSync(
  profiles: CliProfile[],
  projectRoot: string | null
): void {
  const byAgent = useMemo(() => {
    const m = new Map<HarnessAgent, string>();
    for (const p of profiles) {
      if (p.format === "claude" && !m.has("claude")) m.set("claude", p.id);
      else if (p.format === "cursor" && !m.has("cursor")) m.set("cursor", p.id);
      else if (p.format === "agy" && !m.has("agy")) m.set("agy", p.id);
      else if (p.format === "codex" && !m.has("codex")) m.set("codex", p.id);
    }
    return m;
  }, [profiles]);

  // Stable key so the effect re-runs only when the agent set or its
  // representative profile changes — not on every render.
  const key = [...byAgent.entries()]
    .map(([a, id]) => `${a}:${id}`)
    .sort()
    .join("|");

  useEffect(() => {
    if (byAgent.size === 0) return;
    const offs: (() => void)[] = [];
    for (const [agent, profileId] of byAgent) {
      const off = window.api.onHarnessActivity(agent, projectRoot, (ev) => {
        // maestro drops boot-replay events; don't round-trip thousands of them.
        if (ev.replay) return;
        if (
          ev.kind === "live" ||
          ev.kind === "user_prompt" ||
          ev.kind === "session_ended" ||
          ev.kind === "turn_ended" ||
          ev.kind === "usage" ||
          ev.kind === "tool_call" ||
          ev.kind === "subagent_activity"
        ) {
          void window.api.maestroOnHarnessEvent(ev, profileId, projectRoot);
        }
      });
      offs.push(off);
    }
    return () => {
      for (const f of offs) f();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, projectRoot]);
}
