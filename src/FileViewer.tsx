import { useEffect, useRef, useState } from "react";
import Editor, { type OnMount } from "@monaco-editor/react";
import { MarkdownPreview } from "./MarkdownPreview";

const EXT_TO_LANG: Record<string, string> = {
  ts: "typescript",
  tsx: "typescript",
  js: "javascript",
  jsx: "javascript",
  json: "json",
  rs: "rust",
  toml: "ini",
  md: "markdown",
  markdown: "markdown",
  html: "html",
  htm: "html",
  css: "css",
  scss: "scss",
  less: "less",
  py: "python",
  go: "go",
  java: "java",
  kt: "kotlin",
  swift: "swift",
  c: "c",
  h: "c",
  cpp: "cpp",
  hpp: "cpp",
  cc: "cpp",
  rb: "ruby",
  php: "php",
  sh: "shell",
  bash: "shell",
  zsh: "shell",
  yml: "yaml",
  yaml: "yaml",
  xml: "xml",
  sql: "sql",
  dockerfile: "dockerfile",
};

function detectLanguage(path: string): string {
  const base = path.split("/").pop() ?? "";
  if (base.toLowerCase() === "dockerfile") return "dockerfile";
  const dot = base.lastIndexOf(".");
  if (dot < 0) return "plaintext";
  const ext = base.slice(dot + 1).toLowerCase();
  return EXT_TO_LANG[ext] ?? "plaintext";
}

type MarkdownMode = "edit" | "preview";

export interface RevealTarget {
  line: number;
  col: number;
  len: number;
  nonce: number;
}

interface Props {
  path: string;
  content: string;
  onChange: (value: string) => void;
  onOpenFile?: (path: string) => void;
  reveal?: RevealTarget | null;
}

export function FileViewer({ path, content, onChange, onOpenFile, reveal }: Props) {
  const lang = detectLanguage(path);
  const isMarkdown = lang === "markdown";
  const [mdMode, setMdMode] = useState<MarkdownMode>("preview");
  const editorRef = useRef<Parameters<OnMount>[0] | null>(null);
  const monacoRef = useRef<Parameters<OnMount>[1] | null>(null);
  const [editorReady, setEditorReady] = useState(0);
  const appliedNonce = useRef(0);

  // A reveal points at a concrete line, which only the raw editor shows —
  // markdown tabs default to the rendered preview, so flip to edit first.
  useEffect(() => {
    if (reveal && isMarkdown) setMdMode("edit");
  }, [reveal, isMarkdown]);

  useEffect(() => {
    const editor = editorRef.current;
    const monaco = monacoRef.current;
    if (!reveal || !editor || !monaco) return;
    if (appliedNonce.current === reveal.nonce) return;
    appliedNonce.current = reveal.nonce;
    const range = new monaco.Range(
      reveal.line,
      reveal.col + 1,
      reveal.line,
      reveal.col + 1 + reveal.len
    );
    editor.setSelection(range);
    editor.revealRangeInCenter(range);
    editor.focus();
  }, [reveal, editorReady]);

  return (
    <div className="file-viewer">
      {isMarkdown && (
        <div className="markdown-toolbar" role="tablist">
          <button
            role="tab"
            aria-selected={mdMode === "edit"}
            className={`markdown-toolbar-btn${mdMode === "edit" ? " active" : ""}`}
            onClick={() => setMdMode("edit")}
            title="Edit raw markdown"
          >
            <i className="codicon codicon-edit" />
            <span>Edit</span>
          </button>
          <button
            role="tab"
            aria-selected={mdMode === "preview"}
            className={`markdown-toolbar-btn${mdMode === "preview" ? " active" : ""}`}
            onClick={() => setMdMode("preview")}
            title="Rendered preview"
          >
            <i className="codicon codicon-open-preview" />
            <span>Preview</span>
          </button>
        </div>
      )}
      {isMarkdown && mdMode === "preview" ? (
        <MarkdownPreview
          content={content}
          basePath={path}
          onOpenFile={onOpenFile}
        />
      ) : (
        <Editor
          height="100%"
          theme="vs-dark"
          language={lang}
          value={content}
          path={path}
          onChange={(v) => onChange(v ?? "")}
          onMount={(editor, monaco) => {
            editorRef.current = editor;
            monacoRef.current = monaco;
            setEditorReady((n) => n + 1);
          }}
          options={{
            minimap: { enabled: false },
            overviewRulerLanes: 0,
            overviewRulerBorder: false,
            hideCursorInOverviewRuler: true,
            fontSize: 13,
            fontFamily:
              'Menlo, "SF Mono", Monaco, "DejaVu Sans Mono", monospace',
            lineNumbers: "on",
            lineNumbersMinChars: 3,
            lineDecorationsWidth: 10,
            glyphMargin: false,
            folding: true,
            showFoldingControls: "mouseover",
            renderLineHighlight: "all",
            renderLineHighlightOnlyWhenFocus: false,
            selectOnLineNumbers: true,
            selectionHighlight: true,
            occurrencesHighlight: "singleFile",
            cursorBlinking: "blink",
            cursorStyle: "line",
            cursorWidth: 2,
            smoothScrolling: true,
            scrollBeyondLastLine: true,
            wordWrap: "off",
            renderWhitespace: "selection",
            guides: {
              indentation: true,
              highlightActiveIndentation: true,
              bracketPairs: false,
            },
            bracketPairColorization: { enabled: true },
            stickyScroll: { enabled: false },
            contextmenu: true,
            mouseWheelZoom: false,
            automaticLayout: true,
            padding: { top: 6, bottom: 6 },
            fixedOverflowWidgets: true,
            tabSize: 2,
          }}
        />
      )}
    </div>
  );
}
