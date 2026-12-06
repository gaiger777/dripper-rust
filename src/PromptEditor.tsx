import { useEffect, useRef, useState } from "react";

interface Props {
  target: "claude" | "cursor";
}

interface Attachment {
  path: string;
  name: string;
  isImage: boolean;
}

const STORAGE_KEY = "dripper.promptEditor.draft";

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

export function PromptEditor({ target }: Props) {
  const [text, setText] = useState<string>(() => {
    try {
      return localStorage.getItem(STORAGE_KEY) ?? "";
    } catch {
      return "";
    }
  });
  const [attachments, setAttachments] = useState<Attachment[]>([]);
  const [dragActive, setDragActive] = useState(false);
  const taRef = useRef<HTMLTextAreaElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const dragDepthRef = useRef(0);
  // True while a CJK IME is composing a syllable; React state lags
  // behind the DOM during this window, so we read .value directly and
  // defer Cmd+Enter until compositionend.
  const composingRef = useRef(false);
  const pendingSubmitRef = useRef(false);
  const sendRef = useRef<((opts: { submit: boolean }) => void) | null>(null);

  useEffect(() => {
    try {
      if (text) localStorage.setItem(STORAGE_KEY, text);
      else localStorage.removeItem(STORAGE_KEY);
    } catch {}
  }, [text]);

  useEffect(() => {
    taRef.current?.focus();
  }, []);

  const addAttachment = (att: Attachment) => {
    setAttachments((prev) => {
      if (prev.some((p) => p.path === att.path)) return prev;
      return [...prev, att];
    });
  };

  const removeAttachment = (path: string) => {
    setAttachments((prev) => prev.filter((p) => p.path !== path));
  };

  const dispatchSend = (value: string, submit: boolean) => {
    const trimmed = value.trim();
    if (!trimmed && attachments.length === 0) return;

    const paths =
      attachments.length > 0
        ? attachments.map((a) => shellEscape(a.path))
        : undefined;

    window.dispatchEvent(
      new CustomEvent("dripper:focus-terminal", { detail: { target } })
    );
    window.dispatchEvent(
      new CustomEvent("dripper:send-to-terminal", {
        detail: { target, text: trimmed, paths, submit },
      })
    );
    setText("");
    setAttachments([]);
    taRef.current?.focus();
  };

  const send = (opts: { submit: boolean }) => {
    const value = taRef.current?.value ?? text;
    dispatchSend(value, opts.submit);
  };
  sendRef.current = send;

  // Focus can sit on chips or buttons after drag/drop or attachment edits.
  // Keep Cmd/Ctrl+Enter working anywhere inside the prompt editor.
  useEffect(() => {
    const onDocKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Enter" || !(e.metaKey || e.ctrlKey)) return;
      if (e.isComposing) return;
      const active = document.activeElement;
      if (active === taRef.current) return;
      const root = rootRef.current;
      if (!root || !(active instanceof Node) || !root.contains(active)) return;
      e.preventDefault();
      sendRef.current?.({ submit: true });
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
      send({ submit: true });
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
      dispatchSend(e.currentTarget.value, true);
    }
  };

  const onPaste = async (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const items = e.clipboardData?.items;
    if (!items || items.length === 0) return;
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

  const lineCount = text ? text.split("\n").length : 0;
  const sendDisabled = !text.trim() && attachments.length === 0;

  return (
    <div
      ref={rootRef}
      className={`prompt-editor${dragActive ? " drag-active" : ""}`}
      onDragEnter={onDragEnter}
      onDragLeave={onDragLeave}
      onDragOver={onDragOver}
      onDrop={onDrop}
    >
      <div className="prompt-editor-head">
        <div className="prompt-editor-title">
          <i className="codicon codicon-edit" />
          <span>Prompt Editor</span>
          <span className="prompt-editor-target">→ {target}</span>
        </div>
        <div className="prompt-editor-actions">
          <span className="prompt-editor-hint">
            {lineCount > 0
              ? `${lineCount} line${lineCount === 1 ? "" : "s"}`
              : "empty"}
            {attachments.length > 0
              ? `  ·  ${attachments.length} attached`
              : ""}
            {"  "}·{"  "}⌘↵ Send
          </span>
          <button
            className="prompt-editor-btn"
            onClick={() => {
              setText("");
              setAttachments([]);
            }}
            disabled={!text && attachments.length === 0}
            title="Clear draft and attachments"
          >
            Clear
          </button>
          <button
            className="prompt-editor-btn"
            onClick={() => send({ submit: false })}
            disabled={sendDisabled}
            title="Paste into terminal without pressing Enter"
          >
            Paste
          </button>
          <button
            className="prompt-editor-btn primary"
            onClick={() => send({ submit: true })}
            disabled={sendDisabled}
            title="Send to terminal and submit (⌘↵)"
          >
            Send ↵
          </button>
        </div>
      </div>
      {attachments.length > 0 && (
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
                title="Remove attachment"
                aria-label={`Remove ${a.name}`}
              >
                ×
              </button>
            </div>
          ))}
        </div>
      )}
      <textarea
        ref={taRef}
        className="prompt-editor-textarea"
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={onKeyDown}
        onCompositionStart={onCompositionStart}
        onCompositionEnd={onCompositionEnd}
        onPaste={onPaste}
        placeholder={`Compose a multi-line prompt for ${target}…\nPress ⌘↵ (or click Send) to submit. Drop or paste images to attach.`}
        spellCheck={false}
      />
    </div>
  );
}
