import type { WorkItem } from "../global";

let entityDecoder: HTMLTextAreaElement | null = null;
function decodeHtmlEntities(s: string): string {
  if (!s) return "";
  if (!entityDecoder) entityDecoder = document.createElement("textarea");
  entityDecoder.innerHTML = s;
  return entityDecoder.value;
}

export function htmlToText(s: string | null | undefined): string {
  if (!s) return "";
  const withNewlines = s
    .replace(/<(style|script)\b[^>]*>[\s\S]*?<\/\1>/gi, " ")
    .replace(/<br\s*\/?>/gi, "\n")
    .replace(/<\/li>/gi, "\n")
    .replace(/<li\b[^>]*>/gi, "\n• ")
    .replace(/<\/(p|div|h[1-6]|tr|blockquote|section|article|header|footer|table|ul|ol|pre)>/gi, "\n");
  return decodeHtmlEntities(withNewlines.replace(/<[^>]+>/g, " "))
    .replace(/[ \t\f\v]*\n[ \t\f\v]*/g, "\n")
    .replace(/[ \t\f\v]+/g, " ")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

export function timeAgo(iso: string | null | undefined): string {
  if (!iso) return "";
  const t = new Date(iso).getTime();
  if (!Number.isFinite(t)) return "";
  const minutes = Math.round((Date.now() - t) / 60000);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.round(minutes / 60);
  if (hours < 48) return `${hours}h`;
  const days = Math.round(hours / 24);
  return `${days}d`;
}

export type StatusCategory =
  | "todo"
  | "progress"
  | "done"
  | "blocked"
  | "review"
  | "assigned"
  | "other";

export function statusToCategory(name: string): StatusCategory {
  const n = name.toLowerCase();
  if (
    n.includes("done") ||
    n.includes("close") ||
    n.includes("resolve") ||
    n.includes("complete") ||
    n.includes("ship") ||
    n.includes("배포 완료") ||
    n.includes("이행 완료") ||
    n.includes("완료") ||
    n.includes("종료") ||
    n.includes("해결")
  ) return "done";
  if (
    n.includes("block") ||
    n.includes("hold") ||
    n.includes("reject") ||
    n.includes("cancel") ||
    n.includes("보류") ||
    n.includes("중단") ||
    n.includes("거부") ||
    n.includes("반려") ||
    n.includes("철회") ||
    n.includes("취소")
  ) return "blocked";
  if (
    n.includes("review") ||
    n.includes("리뷰") ||
    n.includes("검토") ||
    n.includes("승인") ||
    n.includes("approval") ||
    n.includes("qa") ||
    n.includes("verify") ||
    n.includes("verification")
  ) return "review";
  if (
    n.includes("assign") ||
    n.includes("할당") ||
    n.includes("배정") ||
    n.includes("접수")
  ) return "assigned";
  if (
    n.includes("progress") ||
    n.includes("doing") ||
    n.includes("test") ||
    n.includes("dev") ||
    n.includes("implement") ||
    n.includes("deploy") ||
    n.includes("진행") ||
    n.includes("테스트") ||
    n.includes("개발") ||
    n.includes("분석") ||
    n.includes("구현") ||
    n.includes("수정") ||
    n.includes("배포") ||
    n.includes("작업")
  ) return "progress";
  if (
    n.includes("todo") ||
    n.includes("open") ||
    n.includes("backlog") ||
    n.includes("new") ||
    n.includes("ready") ||
    n.includes("대기") ||
    n.includes("신규") ||
    n.includes("등록") ||
    n.includes("준비")
  ) return "todo";
  return "other";
}

export function JiraStatusBadge({ item }: { item: WorkItem }) {
  const fields = (item.metadata as { fields?: Record<string, unknown> } | undefined)?.fields;
  const status = (fields?.status as { name?: string } | undefined)?.name;
  if (!status) return null;
  const category = statusToCategory(status);
  return <span className={`agenda-item-status status-${category}`}>{status}</span>;
}

function extractFieldValue(value: unknown): string | null {
  if (value == null) return null;
  if (typeof value === "string") return value || null;
  if (typeof value === "number" || typeof value === "boolean") {
    return String(value);
  }
  if (Array.isArray(value)) {
    const parts = value
      .map((v) => extractFieldValue(v))
      .filter((s): s is string => !!s);
    return parts.length > 0 ? parts.join(", ") : null;
  }
  if (typeof value === "object") {
    const obj = value as Record<string, unknown>;
    const candidates = [
      obj.displayName,
      obj.name,
      obj.value,
      obj.summary,
      obj.key,
    ];
    for (const c of candidates) {
      if (typeof c === "string" && c.length > 0) return c;
    }
  }
  return null;
}

interface JiraNamedFields {
  fields?: Record<string, unknown>;
  names?: Record<string, string>;
}

function findFieldByLabel(
  fields: Record<string, unknown> | undefined,
  labels: string[]
): string | null {
  if (!fields) return null;
  for (const label of labels) {
    const direct = fields[label];
    const v = extractFieldValue(direct);
    if (v) return v;
  }
  return null;
}

function fieldByName(meta: JiraNamedFields, koLabels: string[]): string | null {
  const { fields, names } = meta;
  if (!fields) return null;
  if (names) {
    for (const [fieldId, displayName] of Object.entries(names)) {
      if (typeof displayName !== "string") continue;
      if (koLabels.some((l) => displayName.includes(l))) {
        const v = extractFieldValue(fields[fieldId]);
        if (v) return v;
      }
    }
  }
  return findFieldByLabel(fields, koLabels);
}

export function JiraFields({ item }: { item: WorkItem }) {
  const meta = item.metadata as JiraNamedFields;
  const fields = meta?.fields;
  if (!fields) return <p>{item.summary || item.content.slice(0, 160)}</p>;

  const assignee = extractFieldValue(fields.assignee) ?? item.author ?? null;
  const priority = extractFieldValue(fields.priority);
  const issuetype = extractFieldValue(fields.issuetype);
  const parent = extractFieldValue(fields.parent);

  const solutionType = fieldByName(meta, ["솔루션 구분", "솔루션구분", "Solution"]);
  const featureType = fieldByName(meta, ["기능 구분", "기능구분", "Feature"]);
  const defectType = fieldByName(meta, ["결함 구분", "결함구분", "Defect Type", "Defect Category"]);
  const severity = fieldByName(meta, ["결함 심각도", "심각도", "Severity"]);

  const rows: Array<[string, string]> = [];
  if (assignee) rows.push(["담당자", assignee]);
  if (priority) rows.push(["우선순위", priority]);
  if (severity) rows.push(["결함 심각도", severity]);
  if (issuetype) rows.push(["타입", issuetype]);
  if (defectType) rows.push(["결함 구분", defectType]);
  if (solutionType) rows.push(["솔루션 구분", solutionType]);
  if (featureType) rows.push(["기능 구분", featureType]);
  if (parent) rows.push(["상위", parent]);

  return (
    <div className="jira-fields">
      {rows.length === 0 ? (
        <p>{item.summary || item.content.slice(0, 160)}</p>
      ) : (
        <dl>
          {rows.map(([k, v]) => (
            <div className="jira-field-row" key={k}>
              <dt>{k}</dt>
              <dd>{v}</dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  );
}

function decodeAdfText(node: unknown): string {
  if (node == null) return "";
  if (typeof node === "string") return node;
  if (Array.isArray(node)) return node.map(decodeAdfText).join("");
  if (typeof node === "object") {
    const obj = node as { type?: string; text?: string; content?: unknown };
    if (typeof obj.text === "string") return obj.text;
    if (obj.content) {
      const inner = decodeAdfText(obj.content);
      return obj.type === "paragraph" || obj.type === "heading"
        ? `${inner}\n`
        : inner;
    }
  }
  return "";
}

function jiraDescriptionText(item: WorkItem): string {
  if (!item.content) return "";
  try {
    const parsed = JSON.parse(item.content);
    const text = decodeAdfText(parsed).trim();
    if (text) return text;
  } catch {
    // Not ADF JSON — fall through.
  }
  return item.content.trim();
}

export function JiraDetailPanel({ item }: { item: WorkItem }) {
  const meta = item.metadata as JiraNamedFields;
  const names = meta?.names ?? {};
  const fields = meta?.fields ?? {};
  const description = jiraDescriptionText(item);

  const allRows: Array<[string, string]> = [];
  for (const [key, value] of Object.entries(fields)) {
    const text = extractFieldValue(value);
    if (!text) continue;
    const label = names[key] ?? key;
    allRows.push([label, text]);
  }
  allRows.sort((a, b) => a[0].localeCompare(b[0], "ko"));

  return (
    <div className="item-detail-panel">
      {description && (
        <section className="item-detail-section">
          <h5>설명</h5>
          <pre className="item-detail-text">{description}</pre>
        </section>
      )}
      {allRows.length > 0 && (
        <section className="item-detail-section">
          <h5>모든 필드 ({allRows.length})</h5>
          <dl className="item-detail-fields">
            {allRows.map(([k, v]) => (
              <div className="jira-field-row" key={k}>
                <dt>{k}</dt>
                <dd>{v}</dd>
              </div>
            ))}
          </dl>
        </section>
      )}
    </div>
  );
}

export function ConfluenceDetailPanel({ item }: { item: WorkItem }) {
  const text = htmlToText(item.content);
  if (!text) {
    return <div className="item-detail-panel item-detail-empty">No content.</div>;
  }
  return (
    <div className="item-detail-panel">
      <pre className="item-detail-text">{text}</pre>
    </div>
  );
}
