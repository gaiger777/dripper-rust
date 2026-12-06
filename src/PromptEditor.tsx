import { useEffect, useMemo, useRef, useState } from "react";
import type {
  CliProfile,
  CreateJobArgs,
  Job,
  JobDispatch,
  JobType,
} from "./global";
import { useT } from "./i18n/LocaleContext";
import { ScaffoldFlow } from "./scaffold/ScaffoldFlow";

type ExecMode = "parallel" | "sequential";

interface Props {
  // Default target (active terminal) used when the Multi-CLI panel is
  // collapsed — the prompt is sent to this CLI only. Carries the active
  // profile's id so it routes straight to that terminal's targetKey.
  target: string;
  // Optional display label for the target. Overrides the profile-derived
  // label — the remote editor uses this to show the CLI name ("claude")
  // instead of its internal `remote:`-prefixed routing target.
  targetLabel?: string;
  // Multi-CLI dispatch context. When all three are provided, the Multi-CLI
  // toggle becomes available and expanding it lets the LLM router fan out
  // to the picked CLIs (parallel or sequential, user's choice).
  profiles?: CliProfile[];
  projectRoot?: string | null;
  onCreateJob?: (args: CreateJobArgs) => Promise<Job>;
  onUpdateDispatch?: (
    jobId: string,
    profileId: string,
    patch: Partial<JobDispatch>
  ) => Promise<void>;
  onJobCreated?: (jobId: string) => void;
  // Distinct draft persistence key so the remote editor's text never bleeds
  // into the local editor's (both stay mounted, sharing localStorage).
  draftKey?: string;
}

interface Attachment {
  path: string;
  name: string;
  isImage: boolean;
}

const TEXT_KEY = "dripper.promptEditor.draft";
const DISPATCH_STATE_KEY = "dripper.promptEditor.dispatchState";

const JOB_TYPE_KEYS: Record<JobType, string> = {
  bug: "dispatch.type.bug",
  feature: "dispatch.type.feature",
  improvement: "dispatch.type.improvement",
  other: "dispatch.type.other",
  terminal: "dispatch.type.terminal",
};

const EXEC_MODE_KEYS: Record<ExecMode, string> = {
  parallel: "dispatch.mode.parallel",
  sequential: "dispatch.mode.sequential",
};

function shellEscape(s: string): string {
  return s.replace(/([ \\'"()[\]<>|&;*?$`])/g, "\\$1");
}

function basename(p: string): string {
  const idx = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\"));
  return idx >= 0 ? p.slice(idx + 1) : p;
}

function isImageFilename(name: string): boolean {
  return /\.(png|jpe?g|gif|webp|bmp|svg|heic|tiff?)$/i.test(name);
}

interface PersistedDispatchState {
  multiActive?: boolean;
  type?: JobType;
  mode?: ExecMode;
}

function loadDispatchState(): PersistedDispatchState {
  try {
    const raw = localStorage.getItem(DISPATCH_STATE_KEY);
    if (!raw) return {};
    return JSON.parse(raw);
  } catch {
    return {};
  }
}

export function PromptEditor({
  target,
  targetLabel: targetLabelProp,
  profiles,
  projectRoot,
  onCreateJob,
  onUpdateDispatch,
  onJobCreated,
  draftKey = TEXT_KEY,
}: Props) {
  const t = useT();
  const dispatchEnabled = Boolean(
    profiles && profiles.length > 0 && onCreateJob && onUpdateDispatch
  );

  const persisted = useMemo(() => loadDispatchState(), []);

  const [text, setText] = useState<string>(() => {
    try {
      return localStorage.getItem(draftKey) ?? "";
    } catch {
      return "";
    }
  });
  // Attachments are scoped per target so switching tabs (claude → cursor, or
  // between remote sessions) shows that tab's own images, not a shared set.
  const [attachmentsByTarget, setAttachmentsByTarget] = useState<
    Record<string, Attachment[]>
  >({});
  const attachments = attachmentsByTarget[target] ?? [];
  const clearAttachments = () =>
    setAttachmentsByTarget((prev) =>
      prev[target]?.length ? { ...prev, [target]: [] } : prev
    );
  const [dragActive, setDragActive] = useState(false);

  // Panel visibility — transient, not persisted (always starts collapsed).
  const [expanded, setExpanded] = useState<boolean>(false);
  // Committed Multi-CLI settings (used when Send is pressed).
  const [multiActive, setMultiActive] = useState<boolean>(
    persisted.multiActive ?? false
  );
  const [jobType, setJobType] = useState<JobType>(persisted.type ?? "bug");
  const [mode, setMode] = useState<ExecMode>(persisted.mode ?? "sequential");

  // Draft state — what the form inside the Multi-CLI panel shows. Synced
  // from committed values when the panel opens; only flows back via Apply.
  const [draftType, setDraftType] = useState<JobType>(jobType);
  const [draftMode, setDraftMode] = useState<ExecMode>(mode);

  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [scaffoldOpen, setScaffoldOpen] = useState(false);

  const taRef = useRef<HTMLTextAreaElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const dragDepthRef = useRef(0);
  // True while a CJK IME is composing a syllable; React state lags
  // behind the DOM during this window, so we read .value directly and
  // defer Cmd+Enter until compositionend.
  const composingRef = useRef(false);
  const pendingSubmitRef = useRef(false);
  const sendRef = useRef<(() => void) | null>(null);

  const targetLabel =
    targetLabelProp ?? profiles?.find((p) => p.id === target)?.label ?? target;

  const router = profiles?.[0] ?? null;
  const routerCanHeadless =
    router && router.headlessArgs && router.headlessArgs.length > 0;

  useEffect(() => {
    try {
      if (text) localStorage.setItem(draftKey, text);
      else localStorage.removeItem(draftKey);
    } catch {}
  }, [text, draftKey]);

  useEffect(() => {
    try {
      localStorage.setItem(
        DISPATCH_STATE_KEY,
        JSON.stringify({
          multiActive,
          type: jobType,
          mode,
        })
      );
    } catch {}
  }, [multiActive, jobType, mode]);

  useEffect(() => {
    taRef.current?.focus();
  }, []);

  const openDispatchPanel = () => {
    setDraftType(jobType);
    setDraftMode(mode);
    setExpanded(true);
  };
  const closeDispatchPanel = () => {
    setError(null);
    setExpanded(false);
  };

  const applyDispatch = () => {
    if (!routerCanHeadless) {
      setError(t("dispatch.err.noRouter"));
      return;
    }
    setJobType(draftType);
    setMode(draftMode);
    setMultiActive(true);
    setError(null);
    setExpanded(false);
    taRef.current?.focus();
  };
  const disableMulti = () => {
    setMultiActive(false);
    setExpanded(false);
    taRef.current?.focus();
  };

  const addAttachment = (att: Attachment) => {
    setAttachmentsByTarget((prev) => {
      const cur = prev[target] ?? [];
      if (cur.some((p) => p.path === att.path)) return prev;
      return { ...prev, [target]: [...cur, att] };
    });
  };
  const removeAttachment = (path: string) => {
    setAttachmentsByTarget((prev) => ({
      ...prev,
      [target]: (prev[target] ?? []).filter((p) => p.path !== path),
    }));
  };

  const sendSingle = (rawText: string) => {
    const trimmed = rawText.trim();
    if (!trimmed && attachments.length === 0) return;
    const paths =
      attachments.length > 0
        ? attachments.map((a) => shellEscape(a.path))
        : undefined;
    // Raw (unescaped) paths so a remote terminal can upload the files to the
    // host before pasting; the host can't read these client-side paths.
    const rawPaths =
      attachments.length > 0 ? attachments.map((a) => a.path) : undefined;
    window.dispatchEvent(
      new CustomEvent("dripper:focus-terminal", { detail: { target } })
    );
    window.dispatchEvent(
      new CustomEvent("dripper:send-to-terminal", {
        detail: { target, text: trimmed, paths, rawPaths, submit: true },
      })
    );
    setText("");
    clearAttachments();
    taRef.current?.focus();
  };

  const sendMulti = async (rawText: string) => {
    if (!dispatchEnabled || !onCreateJob || !onUpdateDispatch || !profiles) {
      return;
    }
    if (!projectRoot) {
      setError(t("dispatch.err.openFolder"));
      return;
    }
    if (!routerCanHeadless) {
      setError(t("dispatch.err.noRouter"));
      return;
    }
    const trimmed = rawText.trim();
    if (!trimmed && attachments.length === 0) {
      setError(t("dispatch.err.typeRequest"));
      return;
    }
    setError(null);
    setSubmitting(true);
    try {
      const attachmentNote =
        attachments.length > 0
          ? `\n\n[Attached: ${attachments.map((a) => a.name).join(", ")}]`
          : "";
      const requestText = (trimmed + attachmentNote).trim();
      const escapedPaths = attachments.map((a) => shellEscape(a.path));

      const job = await onCreateJob({
        type: jobType,
        request: requestText,
        mode: "auto",
        routerProfileId: router?.id ?? null,
        projectRoot,
      });

      // The LLM router picks which CLIs to dispatch to; the user controls
      // execution mode (parallel vs sequential), so always honor `mode`
      // here rather than the router's decision.mode.
      if (mode === "sequential") {
        await runSequential(job, profiles, onUpdateDispatch, escapedPaths);
      } else {
        await runParallel(job, profiles, onUpdateDispatch, escapedPaths);
      }

      onJobCreated?.(job.id);
      setText("");
      clearAttachments();
      taRef.current?.focus();
    } catch (e) {
      setError(String(e));
    } finally {
      setSubmitting(false);
    }
  };

  const isMultiActive = dispatchEnabled && multiActive;

  const send = () => {
    const value = taRef.current?.value ?? text;
    if (isMultiActive) {
      void sendMulti(value);
    } else {
      sendSingle(value);
    }
  };
  sendRef.current = send;

  // Drop, chip-remove clicks, and Send/Paste buttons all move focus off the
  // textarea, so its onKeyDown stops seeing Cmd+Enter. Catch the shortcut at
  // the document level whenever focus is anywhere inside the prompt editor.
  useEffect(() => {
    const onDocKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Enter" || !(e.metaKey || e.ctrlKey)) return;
      if (e.isComposing) return;
      const active = document.activeElement;
      if (active === taRef.current) return;
      const root = rootRef.current;
      if (!root || !(active instanceof Node) || !root.contains(active)) return;
      e.preventDefault();
      sendRef.current?.();
    };
    document.addEventListener("keydown", onDocKeyDown);
    return () => document.removeEventListener("keydown", onDocKeyDown);
  }, []);

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      if (composingRef.current || e.nativeEvent.isComposing) {
        pendingSubmitRef.current = true;
        return;
      }
      send();
    }
  };

  const onCompositionStart = () => {
    composingRef.current = true;
  };

  const onCompositionEnd = (
    e: React.CompositionEvent<HTMLTextAreaElement>
  ) => {
    composingRef.current = false;
    if (pendingSubmitRef.current) {
      pendingSubmitRef.current = false;
      const value = e.currentTarget.value;
      if (isMultiActive) {
        void sendMulti(value);
      } else {
        sendSingle(value);
      }
    }
  };

  const onPaste = async (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const items = e.clipboardData?.items;
    if (!items || items.length === 0) return;
    // PowerPoint/Word and the like put both text and a rendered image on the
    // clipboard. When text is present, prefer it and let the textarea paste it.
    const hasText = e.clipboardData?.getData("text/plain").length ? true : false;
    if (hasText) return;
    const imageItems: DataTransferItem[] = [];
    for (let i = 0; i < items.length; i++) {
      const it = items[i];
      if (it.kind === "file" && it.type.startsWith("image/")) {
        imageItems.push(it);
      }
    }
    if (imageItems.length === 0) return; // let the textarea handle text paste
    e.preventDefault();
    for (const item of imageItems) {
      const file = item.getAsFile();
      if (!file) continue;
      try {
        const ab = await file.arrayBuffer();
        const ext = item.type.split("/")[1] ?? "png";
        const savedPath = await window.api.saveClipboardImage(ab, ext);
        const name = file.name || `clipboard.${ext}`;
        addAttachment({ path: savedPath, name, isImage: true });
      } catch (err) {
        console.error("[prompt-editor] save clipboard image failed", err);
        setError(t("dispatch.attach.saveFailed"));
      }
    }
  };

  const onDragEnter = (e: React.DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer?.types.includes("Files")) return;
    dragDepthRef.current += 1;
    setDragActive(true);
  };
  const onDragLeave = () => {
    dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
    if (dragDepthRef.current === 0) setDragActive(false);
  };
  const onDragOver = (e: React.DragEvent<HTMLDivElement>) => {
    if (!e.dataTransfer?.types.includes("Files")) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "copy";
  };
  const onDrop = (e: React.DragEvent<HTMLDivElement>) => {
    const files = e.dataTransfer?.files;
    dragDepthRef.current = 0;
    setDragActive(false);
    if (!files || files.length === 0) return;
    e.preventDefault();
    const added: Attachment[] = [];
    for (const file of Array.from(files)) {
      const p = window.api.getPathForFile(file);
      if (!p) continue;
      added.push({
        path: p,
        name: file.name || basename(p),
        isImage: isImageFilename(file.name || p),
      });
    }
    for (const a of added) addAttachment(a);
    taRef.current?.focus();
  };

  const pickFiles = async () => {
    try {
      const paths = await window.api.openFiles();
      for (const p of paths) {
        const name = basename(p);
        addAttachment({ path: p, name, isImage: isImageFilename(name) });
      }
    } catch (err) {
      console.error("[prompt-editor] pick files failed", err);
      setError(t("dispatch.attach.pickFailed"));
    }
  };

  const lineCount = text ? text.split("\n").length : 0;
  const baseSendDisabled = !text.trim() && attachments.length === 0;
  const sendDisabled =
    submitting ||
    baseSendDisabled ||
    (isMultiActive && (!projectRoot || !routerCanHeadless));

  const sendLabel = t("dispatch.send");

  return (
    <div
      ref={rootRef}
      className={`prompt-editor${dragActive ? " drag-active" : ""}${
        isMultiActive ? " is-multi" : ""
      }`}
      onDragEnter={onDragEnter}
      onDragLeave={onDragLeave}
      onDragOver={onDragOver}
      onDrop={onDrop}
    >
      <div className="prompt-editor-head">
        <div className="prompt-editor-title">
          <i className="codicon codicon-edit" />
          <span>Prompt Editor</span>
          {isMultiActive ? (
            <span className="prompt-editor-target multi">
              → router · {mode}
            </span>
          ) : (
            <span className="prompt-editor-target">→ {targetLabel}</span>
          )}
        </div>
        <div className="prompt-editor-actions">
          {dispatchEnabled && (
            <button
              className={`prompt-editor-btn dispatch-toggle${
                expanded ? " on" : ""
              }${multiActive ? " active" : ""}`}
              onClick={() => (expanded ? closeDispatchPanel() : openDispatchPanel())}
              title={t("dispatch.toggleTip")}
              type="button"
            >
              <i
                className={`codicon ${
                  expanded ? "codicon-chevron-down" : "codicon-chevron-right"
                }`}
              />
              <span>{t("dispatch.toggle")}</span>
            </button>
          )}
          {dispatchEnabled && profiles && (
            <button
              className="prompt-editor-btn scaffold-trigger"
              onClick={() => setScaffoldOpen(true)}
              title={t("scaffold.trigger.tip")}
              type="button"
              disabled={!projectRoot}
            >
              <i className="codicon codicon-wand" />
              <span>{t("scaffold.trigger")}</span>
            </button>
          )}
          <span className="prompt-editor-hint">
            {lineCount > 0
              ? `${lineCount} line${lineCount === 1 ? "" : "s"}`
              : "empty"}
            {attachments.length > 0
              ? `  ·  ${attachments.length} attached`
              : ""}
            {"  "}·{"  "}⌘↵
          </span>
          <button
            className="prompt-editor-btn"
            onClick={pickFiles}
            disabled={submitting}
            title={t("dispatch.attach.buttonTip")}
            type="button"
          >
            <i className="codicon codicon-paperclip" />
            <span>{t("dispatch.attach.button")}</span>
          </button>
          <button
            className="prompt-editor-btn"
            onClick={() => {
              setText("");
              clearAttachments();
              setError(null);
            }}
            disabled={!text && attachments.length === 0}
            title={t("dispatch.clearTip")}
            type="button"
          >
            {t("dispatch.clear")}
          </button>
          <button
            className="prompt-editor-btn primary"
            onClick={send}
            disabled={sendDisabled}
            title="Send (⌘↵)"
            type="button"
          >
            {submitting && (
              <span className="prompt-editor-spinner" aria-hidden />
            )}
            <span>{sendLabel}</span>
          </button>
        </div>
      </div>

      {dispatchEnabled && expanded && (
        <div className="prompt-editor-dispatch">
          <div className="prompt-editor-dispatch-row two-col">
            <label className="dispatch-field">
              <span>{t("dispatch.field.type")}</span>
              <select
                value={draftType}
                onChange={(e) => setDraftType(e.target.value as JobType)}
              >
                {(Object.keys(JOB_TYPE_KEYS) as JobType[]).map((jt) => (
                  <option key={jt} value={jt}>
                    {t(JOB_TYPE_KEYS[jt])}
                  </option>
                ))}
              </select>
            </label>
            <label className="dispatch-field">
              <span>{t("dispatch.field.mode")}</span>
              <select
                value={draftMode}
                onChange={(e) => setDraftMode(e.target.value as ExecMode)}
                disabled={!routerCanHeadless}
              >
                <option value="sequential">
                  {t(EXEC_MODE_KEYS.sequential)}
                </option>
                <option value="parallel">{t(EXEC_MODE_KEYS.parallel)}</option>
              </select>
            </label>
          </div>

          {routerCanHeadless && router ? (
            <div className="dispatch-hint">
              {t("dispatch.autoHint", { router: router.label })}
            </div>
          ) : (
            <div className="dispatch-hint dispatch-hint-warn">
              {t("dispatch.routerUnavailable")}
            </div>
          )}

          <div className="prompt-editor-dispatch-footer">
            {multiActive && (
              <button
                className="prompt-editor-btn dispatch-disable"
                onClick={disableMulti}
                type="button"
                title={t("dispatch.disableTip")}
              >
                {t("dispatch.disable")}
              </button>
            )}
            <div className="prompt-editor-dispatch-footer-spacer" />
            <button
              className="prompt-editor-btn"
              onClick={closeDispatchPanel}
              type="button"
            >
              {t("dispatch.cancel")}
            </button>
            <button
              className="prompt-editor-btn primary"
              onClick={applyDispatch}
              type="button"
              disabled={!routerCanHeadless}
            >
              {t("dispatch.apply")}
            </button>
          </div>
        </div>
      )}

      {error && <div className="prompt-editor-error">{error}</div>}

      {!expanded && attachments.length > 0 && (
        <div className="prompt-editor-attachments">
          {attachments.map((a) => (
            <div
              key={a.path}
              className={`prompt-editor-chip${a.isImage ? " image" : ""}`}
              title={a.path}
            >
              <i
                className={`codicon ${
                  a.isImage ? "codicon-file-media" : "codicon-file"
                }`}
              />
              <span className="prompt-editor-chip-name">{a.name}</span>
              <button
                className="prompt-editor-chip-remove"
                onClick={() => removeAttachment(a.path)}
                title={t("dispatch.attach.remove")}
                aria-label={t("dispatch.attach.removeAria", { name: a.name })}
              >
                ×
              </button>
            </div>
          ))}
        </div>
      )}
      {!expanded && (
        <textarea
          ref={taRef}
          className="prompt-editor-textarea"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={onKeyDown}
          onCompositionStart={onCompositionStart}
          onCompositionEnd={onCompositionEnd}
          onPaste={onPaste}
          placeholder={t("dispatch.placeholder")}
          spellCheck={false}
        />
      )}
      {profiles && (
        <ScaffoldFlow
          open={scaffoldOpen}
          onClose={() => setScaffoldOpen(false)}
          initialRequest={text}
          projectRoot={projectRoot ?? null}
          profiles={profiles}
        />
      )}
    </div>
  );
}

async function runParallel(
  job: Job,
  profiles: CliProfile[],
  onUpdateDispatch: (
    jobId: string,
    profileId: string,
    patch: Partial<JobDispatch>
  ) => Promise<void>,
  paths: string[] = []
): Promise<void> {
  for (const d of job.dispatches) {
    const p = profiles.find((x) => x.id === d.profileId);
    if (!p) continue;
    await onUpdateDispatch(job.id, d.profileId, { status: "running" });
    sendToTerminal(d.profileId, d.instruction, paths);
  }
}

async function runSequential(
  job: Job,
  profiles: CliProfile[],
  onUpdateDispatch: (
    jobId: string,
    profileId: string,
    patch: Partial<JobDispatch>
  ) => Promise<void>,
  paths: string[] = []
): Promise<void> {
  for (let i = 0; i < job.dispatches.length; i++) {
    const d = job.dispatches[i];
    const p = profiles.find((x) => x.id === d.profileId);
    if (!p) continue;
    if (i === 0) {
      await onUpdateDispatch(job.id, d.profileId, { status: "running" });
      sendToTerminal(d.profileId, d.instruction, paths);
    } else {
      await onUpdateDispatch(job.id, d.profileId, { status: "queued" });
    }
  }
}

function sendToTerminal(
  profileId: string,
  text: string,
  paths: string[] = []
): void {
  window.dispatchEvent(
    new CustomEvent("dripper:focus-terminal", { detail: { target: profileId } })
  );
  window.setTimeout(() => {
    window.dispatchEvent(
      new CustomEvent("dripper:send-to-terminal", {
        detail: {
          target: profileId,
          text,
          paths: paths.length > 0 ? paths : undefined,
          submit: true,
        },
      })
    );
  }, 50);
}
