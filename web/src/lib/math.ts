// Models write maths as $...$, $$...$$, \(...\) or \[...\]. remark-math reads only dollars,
// and a single $ would turn "$5 and $10" into maths, so everything becomes $$: on lines of its
// own for display, inline otherwise. Code is left exactly as written.

const CODE = /(```[\s\S]*?(?:```|$)|~~~[\s\S]*?(?:~~~|$)|`[^`\n]*`)/g;

export function normaliseMath(markdown: string, streaming = false): string {
  const pieces = tables(markdown)
    .split(CODE)
    .map((piece, i) => (i % 2 ? piece : prose(piece)));
  return streaming ? withoutOpenMath(pieces) : pieces.join("");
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

// GFM splits table cells at every |, even inside maths, so a formula in a table becomes inline
// maths with its bars written as commands, which typeset the same.
const DELIMITER_ROW = /^[ \t]*\|?[ \t]*:?-+:?[ \t]*(\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$/;
const FENCE = /^[ \t]*(```|~~~)/;
const CELL_MATH = /(`[^`\n]*`)|\\\[(.+?)\\\]|\\\((.+?)\\\)|\$\$(.+?)\$\$|(^|[^$\\\w])\$(?![\s$])([^$\n]+?)(?<![\s\\])\$(?![\d$\w])/g;

function tables(markdown: string): string {
  const lines = markdown.split("\n");
  let fence: string | null = null;
  let inTable = false;
  for (let i = 0; i < lines.length; i++) {
    const opened = FENCE.exec(lines[i])?.[1];
    if (fence) {
      if (opened === fence) fence = null;
    } else if (opened) {
      fence = opened;
      inTable = false;
    } else if (!lines[i].trim()) {
      inTable = false;
    } else if (inTable) {
      lines[i] = cellMath(lines[i]);
    } else if (i > 0 && lines[i - 1].includes("|") && lines[i].includes("-") && DELIMITER_ROW.test(lines[i])) {
      inTable = true;
      lines[i - 1] = cellMath(lines[i - 1]);
    }
  }
  return lines.join("\n");
}

function cellMath(row: string): string {
  return row.replace(CELL_MATH, (all: string, code?: string, a?: string, b?: string, c?: string, before?: string, d?: string) => {
    if (code) return all;
    const tex = (a ?? b ?? c ?? d ?? "").trim().replace(/\\?\|/g, (bar) => (bar === "|" ? "\\vert " : "\\Vert "));
    return `${before ?? ""}$$${tex}$$`;
  });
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

// While a reply streams, maths not yet closed would show as raw TeX or swallow the text after
// it, so the reply stops short of it. Once prose() has run, every closed formula is a $$ pair
// and any \[ or \( left over is unclosed.
function withoutOpenMath(pieces: string[]): string {
  let offset = 0;
  let dollars = 0;
  let lastDollar = -1;
  let open = -1;
  for (const [i, piece] of pieces.entries()) {
    if (i % 2 === 0) {
      for (const m of piece.matchAll(/(?<!\\)\$\$|\\[[(]/g)) {
        if (m[0] !== "$$") {
          if (open < 0) open = offset + m.index;
        } else {
          dollars++;
          lastDollar = offset + m.index;
        }
      }
    }
    offset += piece.length;
  }
  const out = pieces.join("");
  const cuts = [open, dollars % 2 ? lastDollar : -1].filter((at) => at >= 0);
  return cuts.length ? out.slice(0, Math.min(...cuts)).trimEnd() : out;
}
