"use client";

import type { Element } from "hast";
import { memo, useEffect, useId, useMemo, useRef, useState } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import { useI18n } from "@/lib/i18n";
import { normaliseMath, plugins, rehypePositions } from "@/lib/markdown";
import { STUDY_LANGUAGES, type StudyKind } from "@/lib/study";
import { ResearchPlan } from "./ResearchPlan";
import { StudyBlock } from "./Study";

const components: Components = {
  a({ href, title, children }) {
    if (href?.startsWith("#")) return <a href={href}>{children}</a>;
    const label = typeof children === "string" ? children : Array.isArray(children) && children.length === 1 ? children[0] : null;
    const cite = typeof label === "string" && /^\d{1,3}$/.test(label);
    return (
      <a href={href} target="_blank" rel="noopener noreferrer" title={title} className={cite ? "cite" : undefined}>
        {children}
      </a>
    );
  },
};

// A line of a quiz or a card: its paragraphs run on as one line.
const inlineComponents: Components = { ...components, p: ({ children }) => <>{children}</> };

export const Markdown = memo(function Markdown({ text, streaming = false, inline = false, positions = false }: { text: string; streaming?: boolean; inline?: boolean; positions?: boolean }) {
  const { t } = useI18n();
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
        return <pre>{children}</pre>;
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
