// Models write maths as $...$, $$...$$, \(...\) or \[...\]. remark-math reads only dollars,
// and a single $ would turn "$5 and $10" into maths, so everything becomes $$: on lines of its
// own for display, inline otherwise. Code is left exactly as written.

const CODE = /(```[\s\S]*?(?:```|$)|~~~[\s\S]*?(?:~~~|$)|`[^`\n]*`)/g;

export function normaliseMath(markdown: string, streaming = false): string {
  const out = markdown
    .split(CODE)
    .map((piece, i) => (i % 2 ? piece : prose(piece)))
    .join("");
  return streaming ? withoutOpenDisplay(out) : out;
}

function prose(text: string): string {
  return (
    text
      .replace(/\\\[([\s\S]+?)\\\]/g, (_, tex: string, at: number, all: string) => display(tex, indentAt(all, at)))
      .replace(/\\\(([\s\S]+?)\\\)/g, (_, tex: string) => `$$${tex.trim()}$$`)
      // A $$...$$ alone on its line is shown as a block, as the writer meant.
      .replace(/^([ \t]*)\$\$([^\n]+?)\$\$[ \t]*$/gm, (_, indent: string, tex: string) => display(tex, indent))
      // Pandoc's rule for a single $: no space inside either dollar, and no digit after the closing one.
      .replace(/(^|[^$\\\w])\$(?![\s$])([^$\n]+?)(?<![\s\\])\$(?![\d$\w])/g, (_, before: string, tex: string) => `${before}$$${tex}$$`)
  );
}

// A block inside a list item keeps the item's indent, or it would end the list.
function indentAt(text: string, at: number): string {
  const line = text.slice(text.lastIndexOf("\n", at - 1) + 1, at);
  return /^[ \t]*$/.test(line) ? line : (/^[ \t]*(?:[-*+]|\d+[.)])?[ \t]*/.exec(line)?.[0] ?? "").replace(/\S/g, " ");
}

function display(tex: string, indent = ""): string {
  const body = tex
    .trim()
    .split("\n")
    .map((l) => indent + l.trim())
    .join("\n");
  return `\n\n${indent}$$\n${body}\n${indent}$$\n\n`;
}

// While a reply streams, a display block not yet closed would swallow the text after it.
function withoutOpenDisplay(markdown: string): string {
  const fences = [...markdown.matchAll(/^[ \t]*\$\$[ \t]*$/gm)];
  if (fences.length % 2 === 0) return markdown;
  return markdown.slice(0, fences.at(-1)!.index).trimEnd();
}
