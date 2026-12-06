import type { ToolCallDetail } from "../global";
import { useT } from "../i18n/LocaleContext";

export function ToolCallDetailView({ detail }: { detail: ToolCallDetail }) {
  const t = useT();
  if (detail.kind === "edit") {
    const rows = miniDiff(detail.oldText, detail.newText);
    return (
      <div className="job-detail-toolcall-detail">
        {detail.replaceAll && (
          <div className="job-detail-toolcall-detail-flag">
            {t("jobDetail.toolCallReplaceAll")}
          </div>
        )}
        <pre className="job-detail-diff mono">
          {rows.map((r, i) => (
            <div key={i} className={`diff-line diff-${r.kind}`}>
              <span className="diff-marker">
                {r.kind === "add" ? "+" : r.kind === "del" ? "−" : " "}
              </span>
              <span className="diff-text">{r.text || " "}</span>
            </div>
          ))}
        </pre>
      </div>
    );
  }
  if (detail.kind === "bash") {
    return (
      <div className="job-detail-toolcall-detail">
        <pre className="job-detail-code mono">{detail.command}</pre>
      </div>
    );
  }
  if (detail.kind === "write") {
    return (
      <div className="job-detail-toolcall-detail">
        <pre className="job-detail-code mono">{detail.content}</pre>
      </div>
    );
  }
  // task_create / task_update — the summary already carries the resolved
  // subject/status, no further expanded body is useful.
  return null;
}

// True when `detail` has an expandable body worth a chevron (edit/bash/write).
export function hasExpandableDetail(detail?: ToolCallDetail): boolean {
  const k = detail?.kind;
  return k === "edit" || k === "bash" || k === "write";
}

export interface DiffRow {
  kind: "eq" | "add" | "del";
  text: string;
}

// Line-level mini-diff: shared prefix/suffix is rendered as context, then
// removed lines, then added lines. Not a full LCS — Edit's old/new typically
// share a contiguous prefix and suffix around the changed region, so this
// produces the right output for the common case and stays cheap.
export function miniDiff(oldText: string, newText: string): DiffRow[] {
  const oldLines = oldText.split("\n");
  const newLines = newText.split("\n");
  let prefix = 0;
  while (
    prefix < oldLines.length &&
    prefix < newLines.length &&
    oldLines[prefix] === newLines[prefix]
  ) {
    prefix += 1;
  }
  let suffix = 0;
  while (
    suffix < oldLines.length - prefix &&
    suffix < newLines.length - prefix &&
    oldLines[oldLines.length - 1 - suffix] ===
      newLines[newLines.length - 1 - suffix]
  ) {
    suffix += 1;
  }
  const rows: DiffRow[] = [];
  for (let i = 0; i < prefix; i++) rows.push({ kind: "eq", text: oldLines[i] });
  for (let i = prefix; i < oldLines.length - suffix; i++) {
    rows.push({ kind: "del", text: oldLines[i] });
  }
  for (let i = prefix; i < newLines.length - suffix; i++) {
    rows.push({ kind: "add", text: newLines[i] });
  }
  for (let i = oldLines.length - suffix; i < oldLines.length; i++) {
    rows.push({ kind: "eq", text: oldLines[i] });
  }
  return rows;
}
