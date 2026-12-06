import { useCallback, useEffect, useState } from "react";
import type { CliProfile } from "../global";

export interface UseCliProfilesResult {
  profiles: CliProfile[];
  loading: boolean;
  error: string | null;
  refresh: () => Promise<void>;
  save: (profile: Partial<CliProfile>) => Promise<CliProfile>;
  remove: (id: string) => Promise<void>;
}

export function useCliProfiles(): UseCliProfilesResult {
  const [profiles, setProfiles] = useState<CliProfile[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const list = await window.api.cliListProfiles();
      setProfiles(list);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const save = useCallback(
    async (profile: Partial<CliProfile>) => {
      const saved = await window.api.cliSaveProfile(profile);
      await refresh();
      return saved;
    },
    [refresh]
  );

  const remove = useCallback(
    async (id: string) => {
      await window.api.cliDeleteProfile(id);
      await refresh();
    },
    [refresh]
  );

  return { profiles, loading, error, refresh, save, remove };
}

export function defaultMdRoot(format: CliProfile["format"]): string | null {
  switch (format) {
    case "claude":
      return ".claude";
    case "cursor":
      return ".cursor";
    case "agy":
      return "GEMINI.md";
    case "codex":
      return "AGENTS.md";
    case "single-file":
      return "AGENTS.md";
    case "none":
      return null;
  }
}

// Guess the Studio integration style from the command the user typed, so a
// freshly-added profile preselects the right format (claude/cursor/agy)
// without the user picking it. Aliases like `d_claude` / `cursor-agent` still
// match by substring. An unrecognized CLI falls back to "none" (terminal only).
export function inferFormat(cmd: string): CliProfile["format"] {
  const c = cmd.toLowerCase();
  if (c.includes("claude")) return "claude";
  if (c.includes("cursor")) return "cursor";
  if (c.includes("codex")) return "codex";
  if (c.includes("agy") || c.includes("gemini")) return "agy";
  return "none";
}

export function parseArgsString(s: string): string[] {
  const out: string[] = [];
  const re = /"([^"]*)"|'([^']*)'|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(s)) !== null) {
    out.push(m[1] ?? m[2] ?? m[3]);
  }
  return out;
}

export function argsToString(args: string[]): string {
  return args
    .map((a) => (/\s/.test(a) ? `"${a.replace(/"/g, '\\"')}"` : a))
    .join(" ");
}

export function profileDisplayName(p: CliProfile): string {
  return p.label || p.cmd;
}

export function uniqueMdRoots(profiles: CliProfile[]): {
  format: CliProfile["format"];
  mdRoot: string;
  profileIds: string[];
}[] {
  const map = new Map<
    string,
    { format: CliProfile["format"]; mdRoot: string; profileIds: string[] }
  >();
  for (const p of profiles) {
    if (p.format === "none" || !p.mdRoot) continue;
    const key = `${p.format}::${p.mdRoot}`;
    const ex = map.get(key);
    if (ex) ex.profileIds.push(p.id);
    else map.set(key, { format: p.format, mdRoot: p.mdRoot, profileIds: [p.id] });
  }
  return [...map.values()];
}
