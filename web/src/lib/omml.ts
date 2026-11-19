// LaTeX as Word's own equations (OMML), so maths in a downloaded reply can still be edited.
// KaTeX does the parsing and gives MathML, whose shape maps onto OMML nearly one to one.

import katex from "katex";

type Node = { tag: string; attrs: Record<string, string>; children: Node[] } | string;

/** OMML for one formula, or null when KaTeX cannot read it. */
export function omml(tex: string, display: boolean): string | null {
  const html = katex.renderToString(tex, { output: "mathml", throwOnError: false, strict: "ignore", displayMode: display });
  const math = find(parse(html), "math");
  if (!math) return null;
  const body = convert(math);
  return display ? `<m:oMathPara><m:oMath>${body}</m:oMath></m:oMathPara>` : `<m:oMath>${body}</m:oMath>`;
}

function convert(node: Node): string {
  if (typeof node === "string") return "";
  const kids = node.children.filter((c): c is Exclude<Node, string> => typeof c !== "string");
  const arg = (i: number) => (kids[i] ? convert(kids[i]) : "");
  switch (node.tag) {
    case "annotation":
    case "mphantom":
      return "";
    case "mi":
      return run(textOf(node), node.attrs.mathvariant ?? (textOf(node).length > 1 ? "normal" : undefined));
    case "mn":
    case "mo":
      return run(textOf(node), node.attrs.mathvariant);
    case "mtext":
      return run(textOf(node), "normal");
    case "mspace":
      return run(" ");
    case "mfrac": {
      const bar = node.attrs.linethickness?.startsWith("0") ? `<m:fPr><m:type m:val="noBar"/></m:fPr>` : "";
      return `<m:f>${bar}<m:num>${arg(0)}</m:num><m:den>${arg(1)}</m:den></m:f>`;
    }
    case "msup":
      return `<m:sSup><m:e>${arg(0)}</m:e><m:sup>${arg(1)}</m:sup></m:sSup>`;
    case "msub":
      return `<m:sSub><m:e>${arg(0)}</m:e><m:sub>${arg(1)}</m:sub></m:sSub>`;
    case "msubsup":
      return `<m:sSubSup><m:e>${arg(0)}</m:e><m:sub>${arg(1)}</m:sub><m:sup>${arg(2)}</m:sup></m:sSubSup>`;
    case "msqrt":
      return `<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e>${kids.map(convert).join("")}</m:e></m:rad>`;
    case "mroot":
      return `<m:rad><m:deg>${arg(1)}</m:deg><m:e>${arg(0)}</m:e></m:rad>`;
    case "mover": {
      const mark = kids[1] ? textOf(kids[1]) : "";
      if (mark === "‾" || mark === "¯") return `<m:bar><m:barPr><m:pos m:val="top"/></m:barPr><m:e>${arg(0)}</m:e></m:bar>`;
      if (node.attrs.accent === "true") return `<m:acc><m:accPr><m:chr m:val="${esc(mark)}"/></m:accPr><m:e>${arg(0)}</m:e></m:acc>`;
      return `<m:limUpp><m:e>${arg(0)}</m:e><m:lim>${arg(1)}</m:lim></m:limUpp>`;
    }
    case "munder":
      return `<m:limLow><m:e>${arg(0)}</m:e><m:lim>${arg(1)}</m:lim></m:limLow>`;
    case "munderover":
      return `<m:limUpp><m:e><m:limLow><m:e>${arg(0)}</m:e><m:lim>${arg(1)}</m:lim></m:limLow></m:e><m:lim>${arg(2)}</m:lim></m:limUpp>`;
    case "mtable":
      return `<m:m>${kids
        .map((row) => `<m:mr>${(typeof row === "string" ? [] : row.children).map((cell) => `<m:e>${convert(cell)}</m:e>`).join("")}</m:mr>`)
        .join("")}</m:m>`;
    default:
      return kids.map(convert).join("");
  }
}

function run(text: string, variant?: string): string {
  if (!text) return "";
  const style =
    variant === "normal"
      ? `<m:sty m:val="p"/>`
      : variant === "bold"
        ? `<m:sty m:val="b"/>`
        : variant === "double-struck"
          ? `<m:scr m:val="double-struck"/><m:sty m:val="p"/>`
          : variant === "fraktur"
            ? `<m:scr m:val="fraktur"/><m:sty m:val="p"/>`
            : variant === "script"
              ? `<m:scr m:val="script"/><m:sty m:val="p"/>`
              : "";
  return `<m:r>${style ? `<m:rPr>${style}</m:rPr>` : ""}<m:t xml:space="preserve">${esc(text)}</m:t></m:r>`;
}

function textOf(node: Node): string {
  return typeof node === "string" ? node : node.children.map(textOf).join("");
}

function find(nodes: Node[], tag: string): Exclude<Node, string> | null {
  for (const n of nodes) {
    if (typeof n === "string") continue;
    if (n.tag === tag) return n;
    const inner = find(n.children, tag);
    if (inner) return inner;
  }
  return null;
}

// KaTeX's output is regular, well-formed XML, so a small reader does.
function parse(xml: string): Node[] {
  const root: Exclude<Node, string> = { tag: "", attrs: {}, children: [] };
  const stack = [root];
  for (const [, close, tag, attrs, self, text] of xml.matchAll(/<(\/?)([\w:-]+)([^>]*?)(\/?)>|([^<]+)/g)) {
    const top = stack.at(-1)!;
    if (text !== undefined) top.children.push(unescape(text));
    else if (close) {
      if (stack.length > 1) stack.pop();
    } else {
      const node = { tag, attrs: Object.fromEntries([...attrs.matchAll(/([\w:-]+)="([^"]*)"/g)].map(([, k, v]) => [k, unescape(v)])), children: [] };
      top.children.push(node);
      if (!self) stack.push(node);
    }
  }
  return root.children;
}

function unescape(s: string): string {
  return s.replace(/&(#x[\da-f]+|#\d+|amp|lt|gt|quot|apos);/gi, (_, e: string) =>
    e[0] === "#"
      ? String.fromCodePoint(e[1].toLowerCase() === "x" ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10))
      : ({ amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" } as Record<string, string>)[e.toLowerCase()],
  );
}

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c] ?? c);
