// The pipeline a reply is rendered with, kept apart from the component so it can be tested.

import type { Element, ElementContent, Root, RootContent } from "hast";
import type { Options } from "react-markdown";
import rehypeHighlight from "rehype-highlight";
import rehypeKatex from "rehype-katex";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import { ownFile, sourcesHeading } from "./docx.ts";
import type { Source } from "./types.ts";

export { normaliseMath } from "./math.ts";

/** Replies this long get a table of contents above them. */
export const CONTENTS_WORDS = 1500;

export function plugins(contents: { label: string; prefix: string }): Pick<Options, "remarkPlugins" | "rehypePlugins"> {
  return {
    remarkPlugins: [remarkGfm, [remarkMath, { singleDollarTextMath: false }], remarkLooseStrong],
    rehypePlugins: [
      [rehypeKatex, { throwOnError: false, strict: "ignore" }],
      [rehypeHighlight, { detect: false, plainText: ["mermaid", "quiz", "flashcards", "research-plan"] }],
      [rehypeContents, contents],
    ],
  };
}

type Mdast = { type: string; value?: string; children?: Mdast[] };
const LOOSE_STRONG = /\*\*\s*([^*\n]*?[^\s*])\s*\*\*/g;

// CommonMark leaves `** x**` and `**x.**y` as stars, and Kimi writes both; whatever
// pairs are still in the text after parsing become bold.
export function remarkLooseStrong() {
  const walk = (node: Mdast) => {
    if (!node.children) return;
    node.children = node.children.flatMap((child): Mdast[] => {
      if (child.type !== "text" || !child.value?.includes("**")) {
        walk(child);
        return [child];
      }
      const out: Mdast[] = [];
      let last = 0;
      for (const m of child.value.matchAll(LOOSE_STRONG)) {
        if (m.index > last) out.push({ type: "text", value: child.value.slice(last, m.index) });
        out.push({ type: "strong", children: [{ type: "text", value: m[1] }] });
        last = m.index + m[0].length;
      }
      if (last === 0) return [child];
      if (last < child.value.length) out.push({ type: "text", value: child.value.slice(last) });
      return out;
    });
  };
  return (tree: Mdast) => walk(tree);
}

const BLOCKS = new Set(["p", "li", "h1", "h2", "h3", "h4", "h5", "h6", "td", "th", "pre", "blockquote"]);

// Marks each block with where its Markdown starts and ends, so a selection in
// the preview can be found in the source.
export function rehypePositions() {
  const mark = (node: Root | Element) => {
    for (const child of node.children) {
      if (child.type !== "element") continue;
      const at = child.position;
      if (BLOCKS.has(child.tagName) && at?.start.offset !== undefined && at.end.offset !== undefined) {
        child.properties.dataStart = at.start.offset;
        child.properties.dataEnd = at.end.offset;
      }
      mark(child);
    }
  };
  return (tree: Root) => mark(tree);
}

function rehypeContents({ label, prefix }: { label: string; prefix: string }) {
  return (tree: Root) => {
    const headings = tree.children.filter((n): n is Element => n.type === "element" && /^h[1-3]$/.test(n.tagName));
    const seen = new Map<string, number>();
    for (const h of headings) {
      const base = slug(text(h)) || "section";
      const n = seen.get(base) ?? 0;
      seen.set(base, n + 1);
      h.properties.id = `${prefix}-${base}${n ? `-${n}` : ""}`;
    }
    const listed = headings.filter((h) => h.tagName !== "h1");
    if (listed.length < 3 || words(tree) < CONTENTS_WORDS) return;
    const items: ElementContent[] = listed.map((h) =>
      el("li", { className: [h.tagName === "h3" ? "sub" : "top"] }, [el("a", { href: `#${h.properties.id}` }, [{ type: "text", value: text(h) }])]),
    );
    const nav = el("nav", { className: ["contents"] }, [
      el("details", {}, [el("summary", {}, [{ type: "text", value: label }]), el("ol", {}, items)]),
    ]);
    const first = tree.children.findIndex((n) => n.type === "element");
    const at = first >= 0 && (tree.children[first] as Element).tagName === "h1" ? first + 1 : Math.max(first, 0);
    tree.children.splice(at, 0, nav);
  };
}

function el(tagName: string, properties: Element["properties"], children: ElementContent[]): Element {
  return { type: "element", tagName, properties, children };
}

function text(node: Root | RootContent): string {
  if (node.type === "text") return node.value;
  // KaTeX renders maths twice, as HTML and as MathML; its TeX source reads best in a link.
  if (node.type === "element" && classes(node).includes("katex")) return annotation(node);
  return "children" in node ? (node.children as RootContent[]).map(text).join("") : "";
}

function annotation(node: Element): string {
  for (const child of node.children) {
    if (child.type !== "element") continue;
    if (child.tagName === "annotation") return child.children.map((c) => (c.type === "text" ? c.value : "")).join("");
    const found = annotation(child);
    if (found) return found;
  }
  return "";
}

function classes(node: Element): unknown[] {
  return Array.isArray(node.properties.className) ? node.properties.className : [];
}

function words(tree: Root): number {
  return text(tree).split(/\s+/).filter(Boolean).length;
}

function slug(s: string): string {
  return s
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60);
}

/** The reply as a .md file, its sources listed at the end as the chat shows them. */
export function markdownFile(markdown: string, sources: Source[]): string {
  if (!sources.length) return `${markdown}\n`;
  const list = sources
    .map((s, i) => {
      const title = (s.title || s.url).replace(/[[\]]/g, "\\$&");
      return `${i + 1}. ${ownFile(s.url) ? title : `[${title}](<${s.url}>)`}`;
    })
    .join("\n");
  return `${markdown}\n\n## ${sourcesHeading(markdown)}\n\n${list}\n`;
}
