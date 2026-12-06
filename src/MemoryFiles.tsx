import { useCallback, useEffect, useRef, useState } from "react";
import { DiffEditor } from "@monaco-editor/react";
import type { editor } from "monaco-editor";
import type { MemoryFileInfo, MemoryFinding } from "./global";
import { useLocale, useT } from "./i18n/LocaleContext";

interface Props {
  projectRoot: string | null;
  onOpenFile: (path: string) => void;
}

function fmtTokens(n: number): string {
  return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
}

// Same estimate as electron/ipc/claude-md.ts, for the before/after preview.
function estimateTokens(s: string): number {
  let ascii = 0;
  let other = 0;
  for (const ch of s) {
    if (ch.charCodeAt(0) < 128) ascii++;
    else other++;
  }
  return Math.round(ascii / 2.4 + other);
}

function displayPath(p: string, projectRoot: string | null): string {
  if (projectRoot && p.startsWith(projectRoot + "/")) return p.slice(projectRoot.length + 1);
  const i = p.indexOf("/.claude/");
  return i >= 0 ? "~" + p.slice(i) : p;
}

interface Proposal {
  path: string;
  original: string;
  proposed: string;
}

interface Review {
  path: string;
  original: string;
  findings: MemoryFinding[];
  dropped: number;
  selected: boolean[];
}

// Each finding's quote occurs exactly once (validated in main), so applying
// from the last match backwards keeps earlier offsets valid.
function applyFindings(original: string, findings: MemoryFinding[], selected: boolean[]): string {
  const picked = findings
    .filter((_, i) => selected[i])
    .map((f) => ({ f, at: original.indexOf(f.original) }))
    .sort((a, b) => b.at - a.at);
  let out = original;
  for (const { f, at } of picked) {
    out = out.slice(0, at) + f.replacement + out.slice(at + f.original.length);
  }
  return out;
}

export function MemoryFiles({ projectRoot, onOpenFile }: Props) {
  const t = useT();
  const { locale } = useLocale();
  const [files, setFiles] = useState<MemoryFileInfo[] | null>(null);
  const [open, setOpen] = useState(true);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [busyPath, setBusyPath] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [proposal, setProposal] = useState<Proposal | null>(null);
  const [review, setReview] = useState<Review | null>(null);

  const refresh = useCallback(async () => {
    setFiles(await window.api.claudeMdAnalyze(projectRoot));
  }, [projectRoot]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const optimize = async (path: string) => {
    setError(null);
    setReview(null);
    setBusyPath(path);
    try {
      const profiles = await window.api.cliListProfiles();
      const p = profiles.find((x) => x.format === "claude");
      if (!p) {
        setError(t("memory.error.noProfile"));
        return;
      }
      const res = await window.api.claudeMdOptimize({
        path,
        projectRoot,
        cmd: p.cmd,
        args: [...p.args, ...p.headlessArgs],
        lang: locale,
      });
      if (!res.ok) setError(t("memory.error.optimize", { error: res.error ?? "" }));
      else
        setReview({
          path,
          original: res.original,
          findings: res.findings,
          dropped: res.dropped,
          selected: res.findings.map(() => true),
        });
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyPath(null);
    }
  };

  const applyReview = async (r: Review) => {
    setError(null);
    try {
      const current = await window.api.readFileText(r.path);
      if (current !== r.original) {
        setError(t("memory.review.changed"));
        return;
      }
      await window.api.writeFileText(r.path, applyFindings(r.original, r.findings, r.selected));
      setReview(null);
      void refresh();
    } catch (e) {
      setError(String(e));
    }
  };

  if (!files || files.length === 0) return null;
  const total = files.reduce((n, f) => n + f.tokens, 0);
  const max = Math.max(...files.map((f) => f.tokens), 1);

  return (
    <div className="claude-section memory-files">
      <button className="claude-section-toggle" onClick={() => setOpen((v) => !v)}>
        <i className={`codicon codicon-chevron-${open ? "down" : "right"}`} />
        <span className="claude-section-title">{t("memory.title")}</span>
        <span className="claude-section-sub">
          {t("memory.total", { tokens: fmtTokens(total) })}
        </span>
      </button>
      {open && (
        <div className="memory-files-body">
          {files.map((f) => {
            const isOpen = expanded === f.path;
            const top = [...f.sections].sort((a, b) => b.tokens - a.tokens).slice(0, 6);
            return (
              <div key={f.path} className="memory-file">
                <div className="memory-file-row">
                  <button
                    className="memory-file-name"
                    onClick={() => setExpanded(isOpen ? null : f.path)}
                    title={f.path}
                  >
                    <i className={`codicon codicon-chevron-${isOpen ? "down" : "right"}`} />
                    <span className="memory-file-scope">{t(`memory.scope.${f.scope}`)}</span>
                    <span className="memory-file-path">{displayPath(f.path, projectRoot)}</span>
                  </button>
                  {f.brokenRefs.length > 0 && (
                    <i
                      className="codicon codicon-warning memory-file-warn"
                      title={t("memory.brokenRefs", { n: f.brokenRefs.length })}
                    />
                  )}
                  <span className="memory-file-tokens">{fmtTokens(f.tokens)}</span>
                  <span className="memory-file-bar">
                    <span style={{ width: `${(f.tokens / max) * 100}%` }} />
                  </span>
                </div>
                {isOpen && (
                  <div className="memory-file-detail">
                    <div className="memory-file-sub">{t("memory.largestSections")}</div>
                    {top.map((s, i) => (
                      <div key={i} className="memory-file-section">
                        <span>{s.heading || t("memory.intro")}</span>
                        <span>{fmtTokens(s.tokens)}</span>
                      </div>
                    ))}
                    {f.brokenRefs.length > 0 && (
                      <>
                        <div className="memory-file-sub">
                          {t("memory.brokenRefs", { n: f.brokenRefs.length })}
                        </div>
                        {f.brokenRefs.map((r) => (
                          <code key={r} className="memory-file-ref">
                            {r}
                          </code>
                        ))}
                      </>
                    )}
                    <div className="memory-file-actions">
                      <button className="sidebar-action" onClick={() => onOpenFile(f.path)}>
                        {t("memory.open")}
                      </button>
                      <button
                        className="sidebar-action"
                        onClick={() => void optimize(f.path)}
                        disabled={busyPath !== null}
                        title={t("memory.optimizeTip")}
                      >
                        {busyPath === f.path ? t("memory.optimizing") : t("memory.optimize")}
                      </button>
                    </div>
                    {review?.path === f.path && (
                      <ReviewPanel
                        review={review}
                        fileTokens={f.tokens}
                        onToggle={(i) =>
                          setReview({
                            ...review,
                            selected: review.selected.map((v, j) => (j === i ? !v : v)),
                          })
                        }
                        onApply={() => void applyReview(review)}
                        onPreview={() =>
                          setProposal({
                            path: review.path,
                            original: review.original,
                            proposed: applyFindings(review.original, review.findings, review.selected),
                          })
                        }
                        onClose={() => setReview(null)}
                      />
                    )}
                  </div>
                )}
              </div>
            );
          })}
          {error && <div className="claude-error">{error}</div>}
        </div>
      )}
      {proposal && (
        <OptimizeDiff
          proposal={proposal}
          displayName={displayPath(proposal.path, projectRoot)}
          onClose={() => setProposal(null)}
          onApplied={() => {
            setProposal(null);
            setReview(null);
            void refresh();
          }}
        />
      )}
    </div>
  );
}

function ReviewPanel({
  review,
  fileTokens,
  onToggle,
  onApply,
  onPreview,
  onClose,
}: {
  review: Review;
  fileTokens: number;
  onToggle: (i: number) => void;
  onApply: () => void;
  onPreview: () => void;
  onClose: () => void;
}) {
  const t = useT();
  const { findings, selected, dropped } = review;
  const total = findings.reduce((n, f) => n + f.saved, 0);
  const picked = findings.filter((_, i) => selected[i]);
  const pickedSaved = picked.reduce((n, f) => n + f.saved, 0);
  const pct = fileTokens > 0 ? Math.round((total / fileTokens) * 100) : 0;

  return (
    <div className="memory-review">
      <div className="memory-review-head">
        <span>
          {findings.length === 0
            ? t("memory.review.lean")
            : t("memory.review.summary", { n: findings.length, tokens: fmtTokens(total), pct })}
        </span>
        <button className="sidebar-action" onClick={onClose}>
          {t("memory.review.close")}
        </button>
      </div>
      {dropped > 0 && <div className="memory-review-note">{t("memory.review.dropped", { n: dropped })}</div>}
      {findings.map((f, i) => (
        <label key={i} className={`memory-finding${selected[i] ? "" : " off"}`}>
          <div className="memory-finding-head">
            <input type="checkbox" checked={selected[i]} onChange={() => onToggle(i)} />
            <span className={`memory-finding-kind kind-${f.kind}`}>{t(`memory.kind.${f.kind}`)}</span>
            {f.section && <span className="memory-finding-section">{f.section}</span>}
            <span className="memory-finding-saved">−{fmtTokens(f.saved)}</span>
          </div>
          {f.reason && <div className="memory-finding-reason">{f.reason}</div>}
          <div className="memory-finding-text">
            <span className="memory-finding-label">{t("memory.review.original")}</span>
            <pre className="memory-finding-original">{f.original}</pre>
          </div>
          <div className="memory-finding-text">
            <span className="memory-finding-label">{t("memory.review.replacement")}</span>
            {f.replacement ? (
              <pre className="memory-finding-replacement">{f.replacement}</pre>
            ) : (
              <span className="memory-finding-delete">{t("memory.review.delete")}</span>
            )}
          </div>
        </label>
      ))}
      {findings.length > 0 && (
        <div className="memory-file-actions">
          <button className="sidebar-action" onClick={onApply} disabled={picked.length === 0}>
            {t("memory.review.apply", { n: picked.length, tokens: fmtTokens(pickedSaved) })}
          </button>
          <button className="sidebar-action" onClick={onPreview} disabled={picked.length === 0}>
            {t("memory.review.preview")}
          </button>
        </div>
      )}
    </div>
  );
}

function OptimizeDiff({
  proposal,
  displayName,
  onClose,
  onApplied,
}: {
  proposal: Proposal;
  displayName: string;
  onClose: () => void;
  onApplied: () => void;
}) {
  const t = useT();
  const diffRef = useRef<editor.IStandaloneDiffEditor | null>(null);
  const [after, setAfter] = useState(estimateTokens(proposal.proposed));
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const before = estimateTokens(proposal.original);

  const apply = async () => {
    const next = diffRef.current?.getModifiedEditor().getValue() ?? proposal.proposed;
    setSaving(true);
    try {
      await window.api.writeFileText(proposal.path, next);
      onApplied();
    } catch (e) {
      setError(String(e));
      setSaving(false);
    }
  };

  return (
    <div className="spec-modal-backdrop" onClick={onClose}>
      <div className="spec-modal memory-diff-modal" onClick={(e) => e.stopPropagation()}>
        <div className="spec-modal-head">
          <div>
            <div className="spec-modal-title">{t("memory.diff.title")}</div>
            <div className="spec-modal-path">
              {displayName} ·{" "}
              {t("memory.diff.tokens", { before: fmtTokens(before), after: fmtTokens(after) })}
            </div>
          </div>
          <div className="spec-modal-actions">
            <button className="sidebar-action" onClick={onClose}>
              {t("memory.diff.cancel")}
            </button>
            <button className="sidebar-action" onClick={() => void apply()} disabled={saving}>
              {t("memory.diff.apply")}
            </button>
          </div>
        </div>
        <div className="memory-diff-hint">{t("memory.diff.hint")}</div>
        {error && <div className="claude-error">{error}</div>}
        <div className="memory-diff-editor">
          <DiffEditor
            original={proposal.original}
            modified={proposal.proposed}
            language="markdown"
            theme="vs-dark"
            onMount={(ed) => {
              diffRef.current = ed;
              const m = ed.getModifiedEditor();
              m.onDidChangeModelContent(() => setAfter(estimateTokens(m.getValue())));
            }}
            options={{
              renderSideBySide: true,
              originalEditable: false,
              wordWrap: "on",
              minimap: { enabled: false },
              fontSize: 12,
            }}
          />
        </div>
      </div>
    </div>
  );
}
