import { useEffect, useId, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkBreaks from "remark-breaks";
import remarkCallouts from "./remarkCallouts";
import mermaid from "mermaid";

mermaid.initialize({
  startOnLoad: false,
  theme: "dark",
  securityLevel: "loose",
  fontFamily:
    '-apple-system, BlinkMacSystemFont, "Segoe UI", system-ui, sans-serif',
});

function MermaidBlock({ code }: { code: string }) {
  const rawId = useId();
  const id = `mermaid-${rawId.replace(/[^a-zA-Z0-9_-]/g, "")}`;
  const [svg, setSvg] = useState<string>("");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    mermaid
      .render(id, code)
      .then((result) => {
        if (!cancelled) {
          setSvg(result.svg);
          setError(null);
        }
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(String(e instanceof Error ? e.message : e));
      });
    return () => {
      cancelled = true;
    };
  }, [code, id]);

  if (error) {
    return (
      <div className="mermaid-error">
        <div className="mermaid-error-title">Mermaid render error</div>
        <pre>{error}</pre>
        <pre className="mermaid-error-source">{code}</pre>
      </div>
    );
  }
  return (
    <div
      className="mermaid-block"
      dangerouslySetInnerHTML={{ __html: svg }}
    />
  );
}

interface Props {
  content: string;
  basePath?: string;
  onOpenFile?: (path: string) => void;
}

function hasUrlScheme(href: string): boolean {
  return /^[a-z][a-z0-9+.-]*:/i.test(href);
}

// A leading `---`-delimited YAML block isn't markdown body: fed to the parser
// it mis-renders as an <hr> plus a setext <h2> (the closing `---` underlines
// the joined key lines), collapsing every field onto one run-on line. Pull it
// out so it can render verbatim with its line breaks intact, and hand the
// parser only the real content.
function splitFrontmatter(content: string): {
  frontmatter: string | null;
  body: string;
} {
  const m = content.match(/^\uFEFF?---[ \t]*\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/);
  if (!m) return { frontmatter: null, body: content };
  return { frontmatter: m[1], body: content.slice(m[0].length) };
}

function resolveLocalPath(base: string, rel: string): string {
  const cleanRel = decodeURIComponent(rel.split(/[?#]/)[0] ?? "");
  if (!cleanRel) return "";
  if (cleanRel.startsWith("/")) return cleanRel;
  const baseDir = base.slice(0, base.lastIndexOf("/"));
  const parts = (baseDir + "/" + cleanRel).split("/");
  const out: string[] = [];
  for (const p of parts) {
    if (p === "" || p === ".") continue;
    if (p === "..") out.pop();
    else out.push(p);
  }
  return "/" + out.join("/");
}

export function MarkdownPreview({ content, basePath, onOpenFile }: Props) {
  const { frontmatter, body } = splitFrontmatter(content);
  return (
    <div className="markdown-preview">
      <div className="markdown-preview-inner">
        {frontmatter !== null && (
          <div className="markdown-frontmatter">{frontmatter}</div>
        )}
        <ReactMarkdown
          remarkPlugins={[remarkGfm, remarkBreaks, remarkCallouts]}
          components={{
            code(props) {
              const { className, children, ...rest } = props;
              const match = /language-(\w+)/.exec(className || "");
              const lang = match?.[1];
              if (lang === "mermaid") {
                return (
                  <MermaidBlock
                    code={String(children).replace(/\n$/, "")}
                  />
                );
              }
              return (
                <code className={className} {...rest}>
                  {children}
                </code>
              );
            },
            a({ href, children, ...rest }) {
              const isLocal =
                !!href &&
                !href.startsWith("#") &&
                !hasUrlScheme(href) &&
                !!basePath &&
                !!onOpenFile;
              if (isLocal) {
                return (
                  <a
                    href={href}
                    onClick={(e) => {
                      e.preventDefault();
                      const resolved = resolveLocalPath(basePath!, href!);
                      if (resolved) onOpenFile!(resolved);
                    }}
                    {...rest}
                  >
                    {children}
                  </a>
                );
              }
              return (
                <a
                  href={href}
                  target="_blank"
                  rel="noopener noreferrer"
                  {...rest}
                >
                  {children}
                </a>
              );
            },
          }}
        >
          {body}
        </ReactMarkdown>
      </div>
    </div>
  );
}
