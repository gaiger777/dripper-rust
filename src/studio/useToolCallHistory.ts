import { useEffect, useState } from "react";
import type { HarnessAgent, HarnessEvent } from "../global";
import { useSettings } from "../SettingsContext";

export interface ToolCallHistoryEntry {
  id: string;
  agent: HarnessAgent;
  sessionId: string;
  name: string;
  summary: string;
  at: number;
}

interface Options {
  /** Count user prompts as timeline pulses (Activity Timeline only). */
  includePrompts?: boolean;
}

// Longer-window companion to useToolCallTape. The tape keeps ~30 most-recent
// entries for the live list; this hook keeps a 30-minute window for the
// activity timeline and hot-files/tools widgets.
export function useToolCallHistory(
  projectRoot: string | null,
  allFolders = false,
  options: Options = {},
  agents: HarnessAgent[] = []
): ToolCallHistoryEntry[] {
  const { includePrompts = false } = options;
  const { settings } = useSettings();
  const windowMs = settings.pulseWindowMin * 60_000;
  const hardCap = settings.historyMax;
  const [history, setHistory] = useState<ToolCallHistoryEntry[]>([]);
  // Stable key so a fresh array literal from the caller doesn't resubscribe.
  const agentKey = agents.join("|");

  useEffect(() => {
    setHistory([]);
    const offs: Array<() => void> = [];
    let counter = 0;

    const handle = (ev: HarnessEvent) => {
      const isTool = ev.kind === "tool_call";
      const isPrompt = includePrompts && ev.kind === "user_prompt";
      if (!isTool && !isPrompt) return;
      const at = Date.parse(ev.at);
      let ts = Number.isFinite(at) ? at : Date.now();
      // primeFile replays the tail of every transcript on subscribe with the
      // file's original timestamp. Drop anything outside the window so old
      // replays don't pollute the timeline.
      if (Date.now() - ts > windowMs) {
        // Cursor transcripts lack per-line timestamps; primeFile stamps the
        // whole tail with the file mtime. If that mtime sits just outside the
        // pulse window, clamp so a recently-touched session still registers.
        if (ev.replay && isTool) {
          const cutoff = Date.now() - windowMs;
          if (ts >= cutoff - 5 * 60_000) ts = cutoff + 1;
          else return;
        } else return;
      }
      counter += 1;
      let entry: ToolCallHistoryEntry;
      if (ev.kind === "user_prompt") {
        entry = {
          id: `${ev.sessionId}:${ts}:${counter}`,
          agent: ev.agent,
          sessionId: ev.sessionId,
          name: "prompt",
          summary: ev.text.slice(0, 120),
          at: ts,
        };
      } else {
        entry = {
          id: `${ev.sessionId}:${ts}:${counter}`,
          agent: ev.agent,
          sessionId: ev.sessionId,
          name: ev.name,
          summary: ev.summary,
          at: ts,
        };
      }
      setHistory((prev) => {
        const next = [entry, ...prev];
        if (next.length > hardCap) next.length = hardCap;
        return next;
      });
    };

    for (const agent of agents) {
      offs.push(
        window.api.onHarnessActivity(agent, projectRoot, handle, allFolders)
      );
    }

    const gc = window.setInterval(() => {
      const cutoff = Date.now() - windowMs;
      setHistory((prev) => {
        const next = prev.filter((e) => e.at >= cutoff);
        return next.length === prev.length ? prev : next;
      });
    }, 30_000);

    return () => {
      for (const off of offs) off();
      window.clearInterval(gc);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectRoot, allFolders, windowMs, hardCap, includePrompts, agentKey]);

  return history;
}
