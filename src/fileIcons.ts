const CODE_EXT = new Set([
  "ts", "tsx", "js", "jsx", "mjs", "cjs",
  "py", "go", "rs", "rb", "java", "kt", "swift",
  "c", "h", "cpp", "hpp", "cc", "m", "mm",
  "php", "sh", "bash", "zsh", "fish",
  "sql", "vue", "svelte", "lua", "dart", "scala",
]);

const CONFIG_EXT = new Set([
  "json", "json5", "jsonc",
  "yaml", "yml",
  "toml", "ini", "env", "cfg", "conf",
  "xml", "plist",
]);

const TEXT_EXT = new Set([
  "md", "markdown", "rst", "txt", "log", "csv", "tsv",
]);

const STYLE_EXT = new Set(["css", "scss", "sass", "less", "stylus"]);
const HTML_EXT = new Set(["html", "htm", "xhtml"]);
const MEDIA_EXT = new Set([
  "png", "jpg", "jpeg", "gif", "webp", "ico", "bmp", "tiff",
  "svg",
  "mp4", "mov", "webm", "mp3", "wav", "ogg",
]);
const BINARY_EXT = new Set([
  "zip", "tar", "gz", "rar", "7z", "exe", "dll", "so", "dylib", "bin",
]);

export function fileIconClass(name: string): string {
  const lower = name.toLowerCase();
  if (lower === "package.json" || lower === "tsconfig.json") return "codicon-json";
  if (lower === "dockerfile" || lower.endsWith(".dockerfile"))
    return "codicon-file-binary";
  if (lower === ".gitignore" || lower === ".gitattributes")
    return "codicon-source-control";
  if (lower === "readme.md" || lower === "readme") return "codicon-book";
  const dot = lower.lastIndexOf(".");
  const ext = dot >= 0 ? lower.slice(dot + 1) : "";
  if (CODE_EXT.has(ext)) return "codicon-file-code";
  if (CONFIG_EXT.has(ext)) return "codicon-json";
  if (TEXT_EXT.has(ext)) return "codicon-file-text";
  if (STYLE_EXT.has(ext)) return "codicon-symbol-color";
  if (HTML_EXT.has(ext)) return "codicon-file-code";
  if (MEDIA_EXT.has(ext)) return "codicon-file-media";
  if (BINARY_EXT.has(ext)) return "codicon-file-binary";
  return "codicon-file";
}

export function folderIconClass(expanded: boolean): string {
  return expanded ? "codicon-folder-opened" : "codicon-folder";
}

export function chevronIconClass(expanded: boolean): string {
  return expanded ? "codicon-chevron-down" : "codicon-chevron-right";
}
