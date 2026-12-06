import { useEffect, useState } from "react";
import type { HarnessAgent, HarnessEvent, ToolCallDetail } from "../global";
import { useSettings } from "../SettingsContext";

export interface ToolCallEntry {
  id: string;
  agent: HarnessAgent;
  sessionId: string;
  name: string;
  summary: string;
  at: number;
  detail?: ToolCallDetail;
  subagent?: { id: string; type: string };
}

// Subscribes to both Claude and Cursor harness streams and surfaces a rolling
// list of recent tool_call events. Renderer-only — these aren't persisted on
// jobs because the tape is a live signal, not a historical record.
export function useToolCallTape(
  projectRoot: string | null,
  allFolders = false,
  agents: HarnessAgent[] = []
): ToolCallEntry[] {
  const { settings } = useSettings();
  const maxTape = settings.tapeMax;
  const staleAfterMs = settings.pulseWindowMin * 60_000;
  const [tape, setTape] = useState<ToolCallEntry[]>([]);
  // Stable key so a fresh array literal from the caller doesn't resubscribe.
  const agentKey = agents.join("|");

  useEffect(() => {
    setTape([]);
    const offs: Array<() => void> = [];
    let counter = 0;

    const handle = (ev: HarnessEvent) => {
      if (ev.kind !== "tool_call") return;
      const at = Date.parse(ev.at);
      const ts = Number.isFinite(at) ? at : Date.now();
      // primeFile replays tail lines on subscribe with the file's mtime, so
      // historical tool_calls would carpet the tape on every project switch.
      if (Date.now() - ts > staleAfterMs) return;
      counter += 1;
      const entry: ToolCallEntry = {
        id: `${ev.sessionId}:${ts}:${counter}`,
        agent: ev.agent,
        sessionId: ev.sessionId,
        name: ev.name,
        summary: ev.summary,
        at: ts,
        ...(ev.detail ? { detail: ev.detail } : {}),
        ...(ev.subagent ? { subagent: ev.subagent } : {}),
      };
      setTape((prev) => [entry, ...prev].slice(0, maxTape));
    };

    for (const agent of agents) {
      offs.push(
        window.api.onHarnessActivity(agent, projectRoot, handle, allFolders)
      );
    }

    // Periodic sweep — drop entries that have aged past the window so the
    // tape thins out naturally during idle stretches.
    const gc = window.setInterval(() => {
      const cutoff = Date.now() - staleAfterMs;
      setTape((prev) => {
        const next = prev.filter((e) => e.at >= cutoff);
        return next.length === prev.length ? prev : next;
      });
    }, 30_000);

    return () => {
      for (const off of offs) off();
      window.clearInterval(gc);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectRoot, allFolders, staleAfterMs, maxTape, agentKey]);

  return tape;
}
