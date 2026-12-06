import type { CliProfile, HarnessAgent } from "../global";

const ORDER: HarnessAgent[] = ["claude", "cursor", "agy", "codex"];

export function harnessAgentsFromProfiles(profiles: CliProfile[]): HarnessAgent[] {
  const set = new Set<HarnessAgent>();
  for (const p of profiles) {
    if (
      p.format === "claude" ||
      p.format === "cursor" ||
      p.format === "agy" ||
      p.format === "codex"
    ) {
      set.add(p.format);
    }
  }
  return ORDER.filter((a) => set.has(a));
}

export function profileLabelForAgent(
  profiles: CliProfile[],
  agent: HarnessAgent
): string {
  return profiles.find((p) => p.format === agent)?.label ?? agent;
}
