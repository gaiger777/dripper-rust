use serde::{Deserialize, Serialize};

use super::scaffold_schema::ScaffoldResourceMeta;

// === Stage 1: skeleton planners ===
// The planner returns ONLY the metadata (kind / name / description / purpose /
// tools). It does NOT generate body text — that happens in Stage 2 with a
// separate LLM call per resource so the response stays small and the JSON
// parser doesn't choke on multi-KB markdown bodies.

const CLAUDE_GREENFIELD: &str = r#"You are designing the agent/skill/command structure for a new Claude Code project on an empty repository.

User request:
{REQUEST}

The project has no existing CLAUDE.md, agents, commands, or skills. Design a minimal but complete set of resources so a single "main agent" (Claude Code itself, reading CLAUDE.md) can dispatch focused subagents for planning, architecture, design, frontend, backend, and any other concerns the request implies.

Reply with STRICT JSON only — no prose, no markdown fences:
{
  "resources": [
    {
      "kind": "claudemd" | "agent" | "command" | "skill",
      "name": "<kebab-case for agent/command/skill, omitted for claudemd>",
      "description": "<one-line frontmatter description, in the user's language>",
      "purpose": "<2-3 sentences in the user's language describing what this resource does>",
      "tools": ["Read","Write","Edit","Bash","Grep","Glob","Task"]
    }
  ],
  "rationale": "<2-3 sentence summary in the user's language>"
}

Rules:
- Include exactly one "claudemd" entry. Its purpose should describe routing policy (which agent handles what) so Stage 2 can write the dispatcher CLAUDE.md.
- 4–7 "agent" entries covering distinct concerns. Avoid one mega-agent.
- Each agent name must be kebab-case (a–z, 0–9, hyphens between alphanumerics, starts with a letter).
- "tools" is required for agents only. Omit for claudemd/command/skill.
- 0–3 skills, 0–2 commands. Only include if clearly useful.
- Do NOT include "rule" kind — that is Cursor-only."#;

const CURSOR_GREENFIELD: &str = r#"You are designing the agent/rule/skill structure for a new Cursor project on an empty repository.

User request:
{REQUEST}

The project has no existing AGENTS.md, rules, agents, or skills. Design a minimal but complete set of resources so the main Cursor agent (reading AGENTS.md and applicable rules) can handle planning, architecture, design, frontend, backend, and any other concerns.

Reply with STRICT JSON only — no prose, no markdown fences:
{
  "resources": [
    {
      "kind": "agentsmd" | "rule" | "agent" | "command" | "skill",
      "name": "<kebab-case for non-agentsmd; omitted for agentsmd>",
      "description": "<one-line frontmatter description, in the user's language>",
      "purpose": "<2-3 sentences in the user's language describing what this resource does>"
    }
  ],
  "rationale": "<2-3 sentence summary in the user's language>"
}

Rules:
- Include exactly one "agentsmd" entry — the project-level AGENTS.md routing policy.
- 2–5 "rule" entries (one per concern: frontend, backend, design, testing, etc.). Rules become .mdc files Cursor auto-attaches by glob.
- 0–4 "agent" entries for focused subagents.
- 0–3 skills, 0–2 commands.
- Names must be kebab-case.
- Do NOT include "claudemd"."#;

const CLAUDE_BROWNFIELD: &str = r#"You are planning Claude Code resource changes for an EXISTING project.

User's new request (what they want to do next):
{REQUEST}

Existing resources currently in the project (you may reuse, modify, or create new):
{INVENTORY}

Reply with STRICT JSON only — no prose, no markdown fences:
{
  "items": [
    {
      "action": "create" | "modify" | "reuse",
      "kind": "claudemd" | "agent" | "command" | "skill",
      "name": "<kebab-case>",
      "description": "<frontmatter description in the user's language>",
      "purpose": "<2-3 sentences in the user's language>",
      "tools": ["Read","Write","Edit","Bash","Grep","Glob","Task"],
      "existingPath": "<absolute path from the inventory (modify or reuse only)>",
      "modifyHint": "<what changes (modify only)>"
    }
  ],
  "rationale": "<2-3 sentence summary>"
}

Rules:
- Prefer "reuse" when an existing resource's description already fits the new request.
- Prefer "modify" when an existing resource is the right place but needs a focused change.
- Use "create" only when no existing resource covers the need.
- For modify/reuse, "existingPath" MUST come verbatim from the inventory.
- "tools" only for agents.
- Do NOT include "rule" kind."#;

const CURSOR_BROWNFIELD: &str = r#"You are planning Cursor resource changes for an EXISTING project.

User's new request (what they want to do next):
{REQUEST}

Existing resources currently in the project (you may reuse, modify, or create new):
{INVENTORY}

Reply with STRICT JSON only — no prose, no markdown fences:
{
  "items": [
    {
      "action": "create" | "modify" | "reuse",
      "kind": "agentsmd" | "rule" | "agent" | "command" | "skill",
      "name": "<kebab-case; omitted for agentsmd>",
      "description": "<frontmatter description in the user's language>",
      "purpose": "<2-3 sentences in the user's language>",
      "existingPath": "<absolute path from the inventory (modify or reuse only)>",
      "modifyHint": "<what changes (modify only)>"
    }
  ],
  "rationale": "<2-3 sentence summary>"
}

Rules:
- Prefer "reuse" first, then "modify", then "create".
- For modify/reuse, "existingPath" MUST come verbatim from the inventory.
- Do NOT include "claudemd"."#;

// === Stage 2: body generator ===
// Single template, parameterized. Stage 2 calls this once per resource and
// expects markdown body text (NOT JSON), so the output is just the body.

const BODY_TEMPLATE: &str = "You are writing the body of a {KIND_LABEL} for {AGENT_LABEL}.

Project request (original user ask):
{REQUEST}

This resource's role in the structure:
- name: {NAME}
- description: {DESCRIPTION}
- purpose: {PURPOSE}
{SIBLINGS_BLOCK}{MODIFY_BLOCK}

{FORMAT_GUIDANCE}

Output the body markdown ONLY. Do NOT include YAML frontmatter (the harness adds it). Do NOT wrap in code fences. Write in the user's language matching the request.";

fn format_guidance(kind: &str) -> &'static str {
    match kind {
        "claudemd" => "Format guidance for CLAUDE.md:
- Top-level project overview (1 paragraph).
- A clear \"Subagents\" or \"Routing\" section that lists each subagent by name and when to dispatch it. The main agent reads this to decide who handles what.
- Conventions, tech stack, build commands if relevant.
- Keep it scannable. Bullet lists over prose where possible.",
        "agentsmd" => "Format guidance for AGENTS.md:
- Top-level project overview.
- \"Rules\" section pointing to which .mdc rules apply where.
- \"Subagents\" section listing each agent by name and trigger.
- Build/run commands.",
        "agent" => "Format guidance for an agent file (.claude/agents/<name>.md):
- Open with one line restating the agent's purpose.
- \"When to use\" — 2-4 bullets describing trigger conditions.
- \"Process\" — short numbered steps the agent follows.
- \"Output expectations\" — what the agent should report back to the main agent.
- Be focused. An agent file is read every time it's dispatched; keep it under ~60 lines.",
        "command" => "Format guidance for a slash command (.claude/commands/<name>.md or .cursor/commands/<name>.md):
- One-paragraph description of what the command does.
- \"Steps\" — what should happen when the user invokes it.
- \"Arguments\" section if the command takes input.",
        "skill" => "Format guidance for a skill (SKILL.md):
- One-paragraph \"When to use\" — exact trigger conditions.
- \"Steps\" — numbered procedure.
- \"Pitfalls\" or \"Notes\" if there are subtle gotchas.
- Keep it under ~80 lines.",
        "rule" => "Format guidance for a Cursor rule (.cursor/rules/<name>.mdc):
- One paragraph: what behavior this rule enforces.
- \"Apply when\" — describe the files or conditions where this rule matters.
- Bullet list of concrete dos and don'ts.",
        _ => "",
    }
}

fn kind_label(kind: &str) -> &str {
    match kind {
        "claudemd" => "CLAUDE.md routing/policy file",
        "agentsmd" => "AGENTS.md routing/policy file",
        "agent" => "subagent definition",
        "command" => "slash command",
        "skill" => "skill",
        "rule" => "Cursor rule",
        other => other,
    }
}

fn agent_label(agent: &str) -> &str {
    match agent {
        "claude" => "Claude Code",
        "cursor" => "Cursor",
        "agy" => "AGY",
        "codex" => "Codex",
        other => other,
    }
}

// JS String.prototype.replace with a string pattern: first occurrence only,
// applied in sequence.
fn fill(template: &str, pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .fold(template.to_string(), |acc, (k, v)| acc.replacen(k, v, 1))
}

pub fn build_greenfield_skeleton_prompt(agent: &str, request: &str) -> String {
    let tmpl = if agent == "claude" { CLAUDE_GREENFIELD } else { CURSOR_GREENFIELD };
    fill(tmpl, &[("{REQUEST}", request)])
}

pub fn build_brownfield_skeleton_prompt(agent: &str, request: &str, inventory: &str) -> String {
    let tmpl = if agent == "claude" { CLAUDE_BROWNFIELD } else { CURSOR_BROWNFIELD };
    fill(tmpl, &[("{REQUEST}", request), ("{INVENTORY}", inventory)])
}

pub struct ModifyContext {
    pub existing_body: String,
    pub hint: String,
}

pub fn build_body_prompt(
    agent: &str,
    request: &str,
    resource: &ScaffoldResourceMeta,
    siblings: &[&ScaffoldResourceMeta],
    modify: Option<&ModifyContext>,
) -> String {
    let siblings_block = if siblings.is_empty() {
        String::new()
    } else {
        let lines: Vec<String> = siblings
            .iter()
            .map(|s| {
                let label = if s.kind == "claudemd" || s.kind == "agentsmd" {
                    s.kind.clone()
                } else {
                    format!("{}:{}", s.kind, s.name)
                };
                let desc = if s.description.is_empty() { &s.purpose } else { &s.description };
                format!("- {label} — {desc}")
            })
            .collect();
        format!(
            "\nOther resources in this structure (for context only — do NOT duplicate their content):\n{}\n",
            lines.join("\n")
        )
    };
    let modify_block = modify.map_or(String::new(), |m| {
        format!(
            "\nThis is a MODIFY. The existing body is below; revise it according to the hint instead of rewriting from scratch.\n\nModify hint: {}\n\nExisting body:\n---\n{}\n---\n",
            m.hint, m.existing_body
        )
    });
    let name = if resource.name.is_empty() { "(top-level)" } else { &resource.name };
    let description = if resource.description.is_empty() { "(none)" } else { &resource.description };
    fill(
        BODY_TEMPLATE,
        &[
            ("{KIND_LABEL}", kind_label(&resource.kind)),
            ("{AGENT_LABEL}", agent_label(agent)),
            ("{REQUEST}", request),
            ("{NAME}", name),
            ("{DESCRIPTION}", description),
            ("{PURPOSE}", &resource.purpose),
            ("{SIBLINGS_BLOCK}", &siblings_block),
            ("{MODIFY_BLOCK}", &modify_block),
            ("{FORMAT_GUIDANCE}", format_guidance(&resource.kind)),
        ],
    )
}

// Render a project's inventory into a compact text block for the brownfield
// planner. One line per resource so a large project doesn't blow the budget.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InventoryEntry {
    pub kind: String,
    pub name: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

pub fn render_inventory(entries: &[InventoryEntry]) -> String {
    if entries.is_empty() {
        return "(no existing resources)".into();
    }
    entries
        .iter()
        .map(|e| {
            let desc = e
                .description
                .as_deref()
                .filter(|d| !d.is_empty())
                .map_or(String::new(), |d| format!(" — {d}"));
            let name = if e.name.is_empty() { "(top-level)" } else { &e.name };
            format!("- {}: {name} @ {}{desc}", e.kind, e.path)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(kind: &str, name: &str, description: &str) -> ScaffoldResourceMeta {
        ScaffoldResourceMeta {
            kind: kind.into(),
            name: name.into(),
            description: description.into(),
            purpose: format!("{kind} purpose"),
            tools: None,
        }
    }

    #[test]
    fn skeleton_prompts_pick_template_by_agent() {
        let p = build_greenfield_skeleton_prompt("claude", "build X");
        assert!(p.contains("User request:\nbuild X\n"));
        assert!(p.contains("Claude Code project"));
        let p = build_brownfield_skeleton_prompt("cursor", "do Y", "- a");
        assert!(p.contains("Cursor resource changes"));
        assert!(p.contains("do Y") && p.contains("new):\n- a\n"));
    }

    #[test]
    fn body_prompt_includes_siblings_and_modify_block() {
        let r = meta("claudemd", "", "");
        let a = meta("agent", "fe", "");
        let m = ModifyContext {
            existing_body: "old".into(),
            hint: "add x".into(),
        };
        let p = build_body_prompt("claude", "req", &r, &[&a], Some(&m));
        assert!(p.starts_with("You are writing the body of a CLAUDE.md routing/policy file for Claude Code."));
        assert!(p.contains("- name: (top-level)\n- description: (none)\n"));
        assert!(p.contains("- agent:fe — agent purpose\n"));
        assert!(p.contains("Modify hint: add x\n\nExisting body:\n---\nold\n---\n"));
        assert!(p.contains("Format guidance for CLAUDE.md:"));
    }

    #[test]
    fn inventory_renders_one_line_each() {
        assert_eq!(render_inventory(&[]), "(no existing resources)");
        let e = vec![
            InventoryEntry { kind: "claudemd".into(), name: "".into(), path: "/p/CLAUDE.md".into(), description: None },
            InventoryEntry { kind: "agent".into(), name: "a".into(), path: "/p/a.md".into(), description: Some("d".into()) },
        ];
        assert_eq!(render_inventory(&e), "- claudemd: (top-level) @ /p/CLAUDE.md\n- agent: a @ /p/a.md — d");
    }
}
