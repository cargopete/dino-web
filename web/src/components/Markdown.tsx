"use client";

import type { Element } from "hast";
import { type MouseEvent, type ReactNode, memo, useContext, useEffect, useId, useMemo, useRef, useState } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import { useI18n } from "@/lib/i18n";
import { normaliseMath, plugins, rehypePositions } from "@/lib/markdown";
import { STUDY_LANGUAGES, type StudyKind } from "@/lib/study";
import { CopyCode } from "./Copy";
import { ResearchPlan } from "./ResearchPlan";
import { fromForum } from "@/lib/bgmamma";
import { SourceViewerContext, preload } from "./SourceViewer";
import { StudyBlock, StudyContext } from "./Study";

const components: Components = {
  // A wide table scrolls in its own box; display: block on the table itself loses its layout.
  table({ node: _node, ...props }) {
    return (
      <div className="md-table">
        <table {...props} />
      </div>
    );
  },
  a({ href, title, children }) {
    if (href?.startsWith("#")) return <a href={href}>{children}</a>;
    return (
      <Link href={href} title={title}>
        {children}
      </Link>
    );
  },
};

// A citation of a project file opens the cited page beside the chat, with the
// quote its source carries; the link stays a link for a new tab.
function Link({ href, title, children }: { href?: string; title?: string; children?: ReactNode }) {
  const view = useContext(SourceViewerContext);
  const { sources } = useContext(StudyContext);
  const label = typeof children === "string" ? children : Array.isArray(children) && children.length === 1 ? children[0] : null;
  const cite = typeof label === "string" && /^\d{1,3}$/.test(label);
  const open = (e: MouseEvent<HTMLAnchorElement>) => {
    if (!view || !href || e.metaKey || e.ctrlKey || e.shiftKey || e.button !== 0) return;
    const source = sources.find((s) => s.url === href) ?? { title: title ?? "", url: href, snippet: "" };
    if (view(source)) e.preventDefault();
  };
  const warm = () => view && href && preload(href);
  return (
    <a href={href} target="_blank" rel="noopener noreferrer" title={title} className={cite ? (fromForum(href, sources) ? "cite forum" : "cite") : undefined} onClick={open} onPointerEnter={warm} onPointerDown={warm} onFocus={warm}>
      {children}
    </a>
  );
}

// A line of a quiz or a card: its paragraphs run on as one line.
const inlineComponents: Components = { ...components, p: ({ children }) => <>{children}</> };

export const Markdown = memo(function Markdown({ text, streaming = false, inline = false, positions = false }: { text: string; streaming?: boolean; inline?: boolean; positions?: boolean }) {
  const { t } = useI18n();
  // KaTeX draws each formula twice, as HTML and as MathML; a copied selection gets its TeX once.
  useEffect(() => void import("katex/contrib/copy-tex"), []);
  const prefix = useId().replace(/[^\w-]/g, "");
  const config = useMemo(() => {
    const base = plugins({ label: t.contents, prefix });
    return positions ? { ...base, rehypePlugins: [...(base.rehypePlugins ?? []), rehypePositions] } : base;
  }, [t.contents, prefix, positions]);
  const all = useMemo<Components>(
    () => ({
      ...(inline ? inlineComponents : components),
      pre({ node, children }) {
        const block = fenced(node);
        if (block?.lang === "mermaid" && !streaming) return <Mermaid source={block.source} />;
        if (block?.lang === "research-plan") return <ResearchPlan source={block.source} streaming={streaming} />;
        if (block && (STUDY_LANGUAGES as readonly string[]).includes(block.lang))
          return <StudyBlock kind={block.lang as StudyKind} source={block.source} streaming={streaming} />;
        return <CodeBlock>{children}</CodeBlock>;
      },
    }),
    [streaming, inline],
  );
  const Wrapper = inline ? "span" : "div";
  return (
    <Wrapper className={inline ? "md md-inline" : "md"}>
      <ReactMarkdown {...config} components={all}>
        {normaliseMath(text, streaming)}
      </ReactMarkdown>
    </Wrapper>
  );
});

function CodeBlock({ children }: { children?: ReactNode }) {
  const pre = useRef<HTMLPreElement>(null);
  return (
    <div className="code">
      <pre ref={pre}>{children}</pre>
      <CopyCode text={() => pre.current?.textContent ?? ""} />
    </div>
  );
}

function fenced(pre: Element | undefined): { lang: string; source: string } | null {
  const code = pre?.children[0];
  if (code?.type !== "element" || code.tagName !== "code") return null;
  const className = code.properties.className;
  const lang = Array.isArray(className) && className.map(String).find((c) => c.startsWith("language-"));
  if (!lang) return null;
  return { lang: lang.slice("language-".length), source: code.children.map((c) => (c.type === "text" ? c.value : "")).join("") };
}

let mermaidReady: Promise<typeof import("mermaid").default> | null = null;
let diagrams = 0;

// Mermaid is large, so it loads only when a reply has a diagram.
function loadMermaid() {
  mermaidReady ??= import("mermaid").then(({ default: mermaid }) => {
    mermaid.initialize({ startOnLoad: false, theme: "neutral", securityLevel: "strict", fontFamily: "inherit" });
    return mermaid;
  });
  return mermaidReady;
}

function Mermaid({ source }: { source: string }) {
  const box = useRef<HTMLDivElement>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let live = true;
    loadMermaid()
      .then((mermaid) => mermaid.render(`mermaid-${++diagrams}`, source))
      .then(({ svg }) => {
        if (live && box.current) box.current.innerHTML = svg;
      })
      .catch(() => live && setFailed(true));
    return () => {
      live = false;
    };
  }, [source]);
  if (failed)
    return (
      <pre>
        <code>{source}</code>
      </pre>
    );
  return <div ref={box} className="diagram" role="img" aria-label={source} />;
}
