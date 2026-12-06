import PptxGenJS from "pptxgenjs";

export interface PptExportSection {
  heading: string;
  badge?: string;
  body: string;
}

export interface PptExportArgs {
  title: string;
  subtitle: string;
  sections: PptExportSection[];
  defaultFileName: string;
}

const ACCENT = "007ACC";
const DARK = "1F2329";
const BODY = "3A3F44";
const MUTED = "9AA0A6";
const CODE = "4A5568";
const TABLE_HEADER_FILL = "EEF1F4";
const TABLE_BORDER = "DDE1E6";

const BADGE_COLORS: Record<string, string> = {
  done: "1E9E62",
  error: "D64545",
  running: "007ACC",
};

// Slide geometry (inches / points). LAYOUT_16x9 is 10in x 5.625in; the body
// area sits between the section heading rule and the footer line.
const CONTENT_X = 0.55;
const CONTENT_W = 8.95;
const CONTENT_TOP = 1.1;
const CONTENT_W_PT = CONTENT_W * 72;
const BUDGET_PT = 285;
const BLOCK_GAP_PT = 8;
const LINE_MULT = 1.12;

const TABLE_FONT = 8.5;
const TABLE_LINE_PT = TABLE_FONT * 1.25;
const TABLE_CELL_PAD_PT = 9;
const TABLE_MIN_ROW_PT = 18;
const TABLE_MIN_COL_IN = 0.55;

interface StyledLine {
  text: string;
  opts: Record<string, unknown>;
  h: number;
}

type Block =
  | { kind: "text"; lines: StyledLine[] }
  | { kind: "table"; header: string[]; rows: string[][] };

type PageItem =
  | { kind: "text"; lines: StyledLine[]; h: number }
  | {
      kind: "table";
      header: string[];
      rows: string[][];
      colW: number[];
      h: number;
    };

// Full-width (CJK) glyphs count double when estimating rendered width.
function units(text: string): number {
  let w = 0;
  for (const ch of text) w += ch.charCodeAt(0) > 0x2e80 ? 2 : 1;
  return w;
}

function wraps(
  text: string,
  availPt: number,
  fontSize: number,
  charEm: number
): number {
  return Math.max(1, Math.ceil((units(text) * fontSize * charEm) / availPt));
}

function lineHeightPt(fontSize: number): number {
  return fontSize * 1.2 * LINE_MULT;
}

function stripInline(text: string): string {
  return text
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/`([^`]+)`/g, "$1");
}

function isTableRow(raw: string): boolean {
  return /^\s*\|.+\|\s*$/.test(raw);
}

function splitRow(raw: string): string[] {
  let s = raw.trim();
  if (s.startsWith("|")) s = s.slice(1);
  if (s.endsWith("|")) s = s.slice(0, -1);
  return s.split("|").map((c) => stripInline(c.trim()));
}

function isTableSeparator(raw: string): boolean {
  if (!isTableRow(raw) || !raw.includes("-")) return false;
  return splitRow(raw).every((c) => /^:?-+:?$/.test(c));
}

// Turn a markdown-ish body into a flat list of blocks: styled text
// paragraphs (headings bold+accent, list items as real bullets, fenced code
// in mono) and tables. Each line carries its estimated rendered height in
// points so pagination can budget by actual space, including para spacing.
function parseBlocks(body: string): Block[] {
  const blocks: Block[] = [];
  let text: StyledLine[] = [];
  let inCode = false;
  let pendingGap = false;
  const flushText = () => {
    if (text.length > 0) blocks.push({ kind: "text", lines: text });
    text = [];
  };
  const hasPrev = () => text.length > 0 || blocks.length > 0;

  const lines = body.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const raw = lines[i];
    if (/^\s*```/.test(raw)) {
      inCode = !inCode;
      continue;
    }
    if (inCode) {
      text.push({
        text: raw,
        opts: { fontFace: "Menlo", fontSize: 8, color: CODE },
        h: wraps(raw, CONTENT_W_PT, 8, 0.62) * lineHeightPt(8),
      });
      continue;
    }
    if (!raw.trim()) {
      pendingGap = hasPrev();
      continue;
    }

    if (isTableRow(raw) && i + 1 < lines.length && isTableSeparator(lines[i + 1])) {
      flushText();
      const header = splitRow(raw);
      const rows: string[][] = [];
      i++;
      while (i + 1 < lines.length && isTableRow(lines[i + 1]) && !isTableSeparator(lines[i + 1])) {
        i++;
        const cells = splitRow(lines[i]);
        while (cells.length < header.length) cells.push("");
        rows.push(cells.slice(0, header.length));
      }
      blocks.push({ kind: "table", header, rows });
      pendingGap = false;
      continue;
    }

    const gapPt = pendingGap ? 6 : 0;
    const gap = pendingGap ? { paraSpaceBefore: 6 } : {};
    pendingGap = false;

    const heading = raw.match(/^(#{1,6})\s+(.*)/);
    if (heading) {
      const t = stripInline(heading[2]);
      const spaceBefore = hasPrev() ? 10 : 0;
      text.push({
        text: t,
        opts: {
          bold: true,
          fontSize: 11.5,
          color: DARK,
          paraSpaceBefore: spaceBefore,
        },
        h: wraps(t, CONTENT_W_PT, 11.5, 0.55) * lineHeightPt(11.5) + spaceBefore,
      });
      continue;
    }
    const bullet = raw.match(/^(\s*)[-*•]\s+(.*)/);
    const numbered = bullet ? null : raw.match(/^(\s*)(\d+)[.)]\s+(.*)/);
    if (bullet || numbered) {
      const m = (bullet ?? numbered)!;
      const indentLevel = Math.min(3, Math.floor(m[1].length / 2));
      const t = stripInline(bullet ? m[2] : m[3]);
      const avail = CONTENT_W_PT - 20 - indentLevel * 24;
      text.push({
        text: t,
        opts: {
          fontSize: 9.5,
          color: BODY,
          bullet: bullet
            ? { code: "2022", indent: 12 }
            : { type: "number", indent: 12, numberStartAt: Number(m[2]) },
          indentLevel,
          ...gap,
        },
        h: wraps(t, avail, 9.5, 0.55) * lineHeightPt(9.5) + gapPt,
      });
      continue;
    }
    const t = stripInline(raw);
    text.push({
      text: t,
      opts: { fontSize: 9.5, color: BODY, ...gap },
      h: wraps(t, CONTENT_W_PT, 9.5, 0.55) * lineHeightPt(9.5) + gapPt,
    });
  }
  flushText();
  return blocks;
}

function tableColWidths(header: string[], rows: string[][]): number[] {
  const weights = header.map((h, c) => {
    let m = Math.max(6, Math.min(44, units(h)));
    for (const r of rows) m = Math.max(m, Math.min(44, units(r[c] ?? "")));
    return m;
  });
  const sum = weights.reduce((a, b) => a + b, 0);
  let w = weights.map((x) => (CONTENT_W * x) / sum);
  const deficit = w.reduce(
    (a, x) => a + (x < TABLE_MIN_COL_IN ? TABLE_MIN_COL_IN - x : 0),
    0
  );
  if (deficit > 0) {
    const flex = w.reduce(
      (a, x) => a + (x > TABLE_MIN_COL_IN ? x - TABLE_MIN_COL_IN : 0),
      0
    );
    w =
      flex > 0
        ? w.map((x) =>
            x < TABLE_MIN_COL_IN
              ? TABLE_MIN_COL_IN
              : x - ((x - TABLE_MIN_COL_IN) / flex) * deficit
          )
        : header.map(() => CONTENT_W / header.length);
  }
  w = w.map((x) => Math.round(x * 100) / 100);
  w[w.length - 1] = Math.round((CONTENT_W - w.slice(0, -1).reduce((a, b) => a + b, 0)) * 100) / 100;
  return w;
}

function tableRowHeightPt(cells: string[], colW: number[]): number {
  let h = TABLE_MIN_ROW_PT;
  cells.forEach((cell, c) => {
    const avail = Math.max(20, colW[c] * 72 - 10);
    h = Math.max(
      h,
      wraps(cell, avail, TABLE_FONT, 0.55) * TABLE_LINE_PT + TABLE_CELL_PAD_PT
    );
  });
  return h;
}

// PptxGenJS text boxes and tables don't paginate — overflow just runs off
// the slide. Chunk blocks into pages by estimated height; tables split by
// row with the header repeated on each continuation slide.
function paginate(blocks: Block[]): PageItem[][] {
  const pages: PageItem[][] = [];
  let page: PageItem[] = [];
  let used = 0;
  const closePage = () => {
    pages.push(page);
    page = [];
    used = 0;
  };

  for (const block of blocks) {
    if (block.kind === "text") {
      let cur: StyledLine[] = [];
      let curH = 0;
      let curGap = 0;
      for (const line of block.lines) {
        if (cur.length === 0) curGap = page.length > 0 ? BLOCK_GAP_PT : 0;
        if (
          used + curGap + curH + line.h > BUDGET_PT &&
          (cur.length > 0 || page.length > 0)
        ) {
          if (cur.length > 0) page.push({ kind: "text", lines: cur, h: curH });
          closePage();
          cur = [];
          curH = 0;
          curGap = 0;
        }
        cur.push(line);
        curH += line.h;
      }
      if (cur.length > 0) {
        page.push({ kind: "text", lines: cur, h: curH });
        used += curGap + curH;
      }
      continue;
    }

    const colW = tableColWidths(block.header, block.rows);
    const headerH = tableRowHeightPt(block.header, colW);
    const rowH = block.rows.map((r) => tableRowHeightPt(r, colW));
    let start = 0;
    while (start < block.rows.length || (start === 0 && block.rows.length === 0)) {
      const gap = page.length > 0 ? BLOCK_GAP_PT : 0;
      const avail = BUDGET_PT - used - gap - headerH;
      let take = 0;
      let h = 0;
      while (start + take < block.rows.length && h + rowH[start + take] <= avail) {
        h += rowH[start + take];
        take++;
      }
      if (take === 0 && start < block.rows.length) {
        if (page.length > 0) {
          closePage();
          continue;
        }
        take = 1;
        h = rowH[start];
      }
      page.push({
        kind: "table",
        header: block.header,
        rows: block.rows.slice(start, start + take),
        colW,
        h: headerH + h,
      });
      used += gap + headerH + h;
      start += take;
      if (start < block.rows.length) closePage();
      if (block.rows.length === 0) break;
    }
  }
  if (page.length > 0) closePage();
  return pages;
}

export function buildPpt(args: PptExportArgs): PptxGenJS {
  const pptx = new PptxGenJS();
  pptx.layout = "LAYOUT_16x9";

  const title = pptx.addSlide();
  title.addShape("rect", {
    x: 0,
    y: 0,
    w: 0.16,
    h: 5.63,
    fill: { color: ACCENT },
  });
  title.addText("DRIPPER", {
    x: 0.6,
    y: 0.5,
    w: 3,
    h: 0.4,
    fontSize: 12,
    bold: true,
    color: ACCENT,
    charSpacing: 4,
  });
  title.addText(args.title, {
    x: 0.6,
    y: 1.8,
    w: 8.8,
    h: 1.8,
    fontSize: 14,
    bold: true,
    color: DARK,
    valign: "top",
  });
  title.addShape("rect", {
    x: 0.62,
    y: 3.75,
    w: 1.2,
    h: 0.035,
    fill: { color: ACCENT },
  });
  title.addText(args.subtitle, {
    x: 0.6,
    y: 3.95,
    w: 8.8,
    h: 0.5,
    fontSize: 12,
    color: MUTED,
  });

  const slides = args.sections.flatMap((section) => {
    const pages = paginate(parseBlocks(section.body));
    if (pages.length === 0) pages.push([]);
    return pages.map((page, i) => ({ section, page, i, total: pages.length }));
  });

  slides.forEach(({ section, page, i, total }, idx) => {
    const slide = pptx.addSlide();
    const heading =
      total > 1 ? `${section.heading} (${i + 1}/${total})` : section.heading;
    slide.addText(heading, {
      x: 0.55,
      y: 0.32,
      w: 7.2,
      h: 0.5,
      fontSize: 15,
      bold: true,
      color: DARK,
    });
    slide.addShape("rect", {
      x: 0.57,
      y: 0.88,
      w: 1.4,
      h: 0.035,
      fill: { color: ACCENT },
    });
    if (section.badge) {
      slide.addText(section.badge.toUpperCase(), {
        shape: "roundRect",
        rectRadius: 0.09,
        x: 8.1,
        y: 0.38,
        w: 1.35,
        h: 0.36,
        fontSize: 10,
        bold: true,
        color: "FFFFFF",
        align: "center",
        fill: { color: BADGE_COLORS[section.badge] ?? "8A9099" },
      });
    }

    if (page.length === 0) {
      slide.addText("—", {
        x: CONTENT_X,
        y: CONTENT_TOP,
        w: CONTENT_W,
        h: 0.4,
        valign: "top",
        fontSize: 9.5,
        color: BODY,
      });
    }
    let y = CONTENT_TOP;
    page.forEach((item, itemIdx) => {
      if (itemIdx > 0) y += BLOCK_GAP_PT / 72;
      if (item.kind === "text") {
        slide.addText(
          item.lines.map((l) => ({
            text: l.text,
            options: { ...l.opts, breakLine: true },
          })),
          {
            x: CONTENT_X,
            y,
            w: CONTENT_W,
            h: item.h / 72,
            valign: "top",
            fontSize: 9.5,
            color: BODY,
            lineSpacingMultiple: LINE_MULT,
          }
        );
      } else {
        slide.addTable(
          [
            item.header.map((text) => ({
              text,
              options: {
                bold: true,
                color: DARK,
                fill: { color: TABLE_HEADER_FILL },
              },
            })),
            ...item.rows.map((r) => r.map((text) => ({ text }))),
          ],
          {
            x: CONTENT_X,
            y,
            w: CONTENT_W,
            colW: item.colW,
            fontSize: TABLE_FONT,
            color: BODY,
            valign: "middle",
            border: { type: "solid", color: TABLE_BORDER, pt: 0.5 },
            margin: 0.04,
          }
        );
      }
      y += item.h / 72;
    });

    slide.addShape("line", {
      x: 0.55,
      y: 5.22,
      w: 8.95,
      h: 0,
      line: { color: "E3E6EA", width: 0.75 },
    });
    slide.addText("Dripper", {
      x: 0.55,
      y: 5.27,
      w: 2,
      h: 0.3,
      fontSize: 9,
      color: MUTED,
    });
    slide.addText(`${idx + 1} / ${slides.length}`, {
      x: 8.3,
      y: 5.27,
      w: 1.2,
      h: 0.3,
      fontSize: 9,
      color: MUTED,
      align: "right",
    });
  });

  return pptx;
}
