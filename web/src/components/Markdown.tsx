"use client";

import type { Element } from "hast";
import { memo, useEffect, useId, useMemo, useRef, useState } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import { useI18n } from "@/lib/i18n";
import { normaliseMath, plugins } from "@/lib/markdown";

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

export const Markdown = memo(function Markdown({ text, streaming = false }: { text: string; streaming?: boolean }) {
  const { t } = useI18n();
  const prefix = useId().replace(/[^\w-]/g, "");
  const config = useMemo(() => plugins({ label: t.contents, prefix }), [t.contents, prefix]);
  const all = useMemo<Components>(
    () => ({
      ...components,
      pre({ node, children }) {
        const source = mermaidSource(node);
        if (source !== null && !streaming) return <Mermaid source={source} />;
        return <pre>{children}</pre>;
      },
    }),
    [streaming],
  );
  return (
    <div className="md">
      <ReactMarkdown {...config} components={all}>
        {normaliseMath(text, streaming)}
      </ReactMarkdown>
    </div>
  );
});

function mermaidSource(pre: Element | undefined): string | null {
  const code = pre?.children[0];
  if (code?.type !== "element" || code.tagName !== "code") return null;
  const className = code.properties.className;
  if (!Array.isArray(className) || !className.includes("language-mermaid")) return null;
  return code.children.map((c) => (c.type === "text" ? c.value : "")).join("");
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
