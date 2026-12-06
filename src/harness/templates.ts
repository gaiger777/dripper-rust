import type { CreatableResourceKind, HarnessResourceKind } from "../global";

export type HarnessResourceKindNoMd = Exclude<HarnessResourceKind, "claudemd" | "agentsmd">;

export interface TemplateOption {
  id: string;
  label: string;
  description: string;
  body: (name: string, description: string) => string;
}

type T = (key: string, args?: Record<string, string | number>) => string;

function blankSkill(t: T): TemplateOption {
  return {
    id: "blank-skill",
    label: "Blank with frontmatter only",
    description: t("tpl.skill.blank.desc"),
    body: () => t("tpl.skill.blank.body"),
  };
}

function howtoSkill(t: T): TemplateOption {
  return {
    id: "howto-skill",
    label: '"How-to" pattern',
    description: t("tpl.skill.howto.desc"),
    body: (name) => t("tpl.skill.howto.body", { name }),
  };
}

function reviewerAgent(t: T): TemplateOption {
  return {
    id: "reviewer-agent",
    label: "Reviewer agent",
    description: t("tpl.agent.reviewer.desc"),
    body: (name, description) =>
      t("tpl.agent.reviewer.body", { name, description }),
  };
}

function claudemdStarter(t: T): TemplateOption {
  return {
    id: "claudemd-starter",
    label: "CLAUDE.md starter",
    description: t("tpl.claudemd.desc"),
    body: () =>
      `# Project guide\n\n## Stack\n- ...\n\n## Build & run\n\`\`\`bash\n# ...\n\`\`\`\n\n## Conventions\n- ...\n\n## Pointers\n- docs/...\n`,
  };
}

function commandStarter(t: T): TemplateOption {
  return {
    id: "blank-command",
    label: "Blank command",
    description: t("tpl.command.blank.desc"),
    body: (name) => t("tpl.command.blank.body", { name }),
  };
}

function blankRule(t: T): TemplateOption {
  return {
    id: "blank-rule",
    label: "Blank rule",
    description: t("tpl.rule.blank.desc"),
    body: (name) => t("tpl.rule.blank.body", { name }),
  };
}

function globRule(t: T): TemplateOption {
  return {
    id: "glob-rule",
    label: "Glob-scoped rule",
    description: t("tpl.rule.scoped.desc"),
    body: (name) => t("tpl.rule.scoped.body", { name }),
  };
}

export function templatesFor(
  kind: CreatableResourceKind,
  t: T
): TemplateOption[] {
  switch (kind) {
    case "skill":
      return [blankSkill(t), howtoSkill(t)];
    case "agent":
      return [reviewerAgent(t), blankSkill(t)];
    case "command":
      return [commandStarter(t)];
    case "claudemd":
      return [claudemdStarter(t)];
    case "agentsmd":
      return [claudemdStarter(t)];
    case "rule":
      return [blankRule(t), globRule(t)];
  }
}
