// Obsidian-style callouts: a blockquote whose first line is `[!type] Title`
// becomes a titled, color-coded box. remark-gfm leaves these as plain
// blockquotes with a literal `[!type]` text node, so we rewrite the mdast here
// (after remark-breaks, so the title/body split lands on the hard break).

interface MdNode {
  type: string;
  value?: string;
  children?: MdNode[];
  data?: { hName?: string; hProperties?: Record<string, unknown> };
}

// type (and its aliases) → codicon glyph. The color is driven from CSS via a
// per-type class; this map only picks the icon.
const ICONS: Record<string, string> = {
  note: "pencil",
  abstract: "book",
  summary: "book",
  tldr: "book",
  info: "info",
  todo: "checklist",
  tip: "lightbulb",
  hint: "lightbulb",
  important: "lightbulb",
  success: "pass",
  check: "pass",
  done: "pass",
  question: "question",
  help: "question",
  faq: "question",
  warning: "warning",
  caution: "warning",
  attention: "warning",
  failure: "error",
  fail: "error",
  missing: "error",
  danger: "flame",
  error: "flame",
  bug: "bug",
  example: "beaker",
  quote: "quote",
  cite: "quote",
};

const MARKER = /^\[!([\w-]+)\]([+-]?)[ \t]*(.*)$/;

function iconNode(type: string): MdNode {
  return {
    type: "calloutIcon",
    data: {
      hName: "span",
      hProperties: { className: ["codicon", `codicon-${ICONS[type] ?? "note"}`] },
    },
    children: [],
  };
}

function transformBlockquote(bq: MdNode): void {
  const first = bq.children?.[0];
  if (!first || first.type !== "paragraph" || !first.children?.length) return;
  const lead = first.children[0];
  if (lead.type !== "text" || typeof lead.value !== "string") return;
  const m = lead.value.match(MARKER);
  if (!m) return;

  const type = m[1].toLowerCase();
  const title = m[3].trim() || type.charAt(0).toUpperCase() + type.slice(1);

  // Drop the marker text node and the hard break that remark-breaks inserted
  // between the title line and the body; whatever remains is the body.
  const rest = first.children.slice(1);
  if (rest[0]?.type === "break") rest.shift();
  first.children = rest;

  const content: MdNode[] = [];
  if (first.children.length > 0) content.push(first);
  content.push(...(bq.children?.slice(1) ?? []));

  const titleNode: MdNode = {
    type: "calloutTitle",
    data: { hName: "div", hProperties: { className: ["callout-title"] } },
    children: [iconNode(type), { type: "text", value: title }],
  };

  bq.data = {
    hName: "div",
    hProperties: { className: ["callout", `callout-${type}`] },
  };
  bq.children = [titleNode];
  if (content.length > 0) {
    bq.children.push({
      type: "calloutContent",
      data: { hName: "div", hProperties: { className: ["callout-content"] } },
      children: content,
    });
  }
}

function walk(node: MdNode): void {
  if (!node.children) return;
  for (const child of node.children) {
    if (child.type === "blockquote") transformBlockquote(child);
    walk(child);
  }
}

export default function remarkCallouts() {
  return (tree: MdNode): void => walk(tree);
}
