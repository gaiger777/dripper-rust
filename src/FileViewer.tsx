import Editor from "@monaco-editor/react";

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

interface Props {
  path: string;
  content: string;
  onChange: (value: string) => void;
}

export function FileViewer({ path, content, onChange }: Props) {
  const lang = detectLanguage(path);

  return (
    <div className="file-viewer">
      <Editor
        height="100%"
        theme="vs-dark"
        language={lang}
        value={content}
        path={path}
        onChange={(v) => onChange(v ?? "")}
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
    </div>
  );
}
