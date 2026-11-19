// A reply as a Word document, built here from its Markdown: the reply is already in the
// browser, so the server has nothing to add and a ghost chat's reply never leaves it.

import { strToU8, zipSync } from "fflate";
import type { Nodes, Parent, PhrasingContent, Root, RootContent } from "mdast";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import remarkParse from "remark-parse";
import { unified } from "unified";
import { normaliseMath } from "./math.ts";
import { omml } from "./omml.ts";
import type { Source } from "./types.ts";

export const DOCX_TYPE = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

type Doc = { links: string[]; lists: { ordered: boolean }[] };

export function parseMarkdown(markdown: string): Root {
  return unified().use(remarkParse).use(remarkGfm).use(remarkMath, { singleDollarTextMath: false }).parse(normaliseMath(markdown));
}

/** The reply's title: its first heading, else the start of its first line. */
export function titleOf(markdown: string): string {
  const root = parseMarkdown(markdown);
  const heading = root.children.find((n) => n.type === "heading");
  const first = heading ?? root.children.find((n) => n.type === "paragraph");
  const text = first ? plain(first).trim() : "";
  if (heading || text.length <= 60) return text;
  const cut = text.slice(0, 60);
  return cut.slice(0, cut.lastIndexOf(" ") > 20 ? cut.lastIndexOf(" ") : 60);
}

/** Mirrors the server's `docs::filename`, so a reply and a made file are named alike. */
export function filename(title: string, extension: string): string {
  let stem = "";
  for (const c of title) {
    if (c === ":") stem += " - ";
    else if (/[/\\*?"<>|\p{Cc}]/u.test(c)) stem += " ";
    else stem += c;
  }
  stem = stem
    .split(/\s+/)
    .filter((w) => w && !/^\.+$/.test(w))
    .join(" ");
  stem = Array.from(stem).slice(0, 80).join("").replace(/^[.\-\s]+|[.\-\s]+$/g, "");
  return `${stem || "dancho"}.${extension}`;
}

export function docxFromMarkdown(markdown: string, sources: Source[], sourcesLabel: string): Uint8Array {
  const doc: Doc = { links: [], lists: [] };
  let body = blocks(parseMarkdown(markdown).children, doc, 0);
  if (sources.length) {
    body += para(run(sourcesLabel), "Heading2");
    const list = newList(doc, true);
    for (const s of sources) {
      body += para(run(`${s.title || s.url} `) + run(s.url, { color: "6E6A61" }), "ListParagraph", { list, level: 0 });
    }
  }
  const document = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="${W}" xmlns:r="${R}" xmlns:m="${M}"><w:body>${body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134" w:header="567" w:footer="567" w:gutter="0"/></w:sectPr></w:body></w:document>`;
  const rels = doc.links
    .map((url, i) => `<Relationship Id="rLink${i + 1}" Type="${R}/hyperlink" Target="${esc(url)}" TargetMode="External"/>`)
    .join("");
  return zipSync({
    "[Content_Types].xml": strToU8(CONTENT_TYPES),
    "_rels/.rels": strToU8(ROOT_RELS),
    "word/document.xml": strToU8(document),
    "word/styles.xml": strToU8(STYLES),
    "word/numbering.xml": strToU8(numbering(doc)),
    "word/_rels/document.xml.rels": strToU8(
      `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="${PKG}"><Relationship Id="rStyles" Type="${R}/styles" Target="styles.xml"/><Relationship Id="rNumbering" Type="${R}/numbering" Target="numbering.xml"/>${rels}</Relationships>`,
    ),
  });
}

function blocks(nodes: RootContent[], doc: Doc, quote: number): string {
  return nodes.map((n) => block(n, doc, quote)).join("");
}

function block(node: RootContent, doc: Doc, quote: number): string {
  const style = quote ? "Quote" : undefined;
  switch (node.type) {
    case "heading":
      return para(inlines(node.children, doc), `Heading${Math.min(node.depth, 3)}`);
    case "paragraph":
      return para(inlines(node.children, doc), style);
    case "list":
      return list(node, doc, 0);
    case "table":
      return table(node, doc);
    case "code":
      return para(
        node.value
          .split("\n")
          .map((line, i) => (i ? "<w:br/>" : "") + run(line, { mono: true }))
          .join(""),
        "Code",
      );
    case "math": {
      const eq = omml(node.value, true);
      return eq ? `<w:p>${eq}</w:p>` : para(run(node.value, { mono: true }), "Code");
    }
    case "blockquote":
      return blocks(node.children, doc, quote + 1);
    case "thematicBreak":
      return `<w:p><w:pPr><w:pBdr><w:bottom w:val="single" w:sz="4" w:space="1" w:color="CCCCCC"/></w:pBdr></w:pPr></w:p>`;
    case "html":
      return node.value.trim() ? para(run(node.value), style) : "";
    default:
      return "children" in node ? blocks((node as Parent).children as RootContent[], doc, quote) : "";
  }
}

function list(node: Extract<RootContent, { type: "list" }>, doc: Doc, level: number): string {
  const id = newList(doc, !!node.ordered);
  return node.children
    .map((item) =>
      item.children
        .map((child, i) => {
          if (child.type === "list") return list(child, doc, Math.min(level + 1, 8));
          if (child.type === "math" || child.type === "code") return block(child, doc, 0);
          const content = child.type === "paragraph" ? inlines(child.children, doc) : run(plain(child));
          // Only an item's first paragraph carries the bullet; the rest sit under it.
          return i === 0
            ? para(content, "ListParagraph", { list: id, level })
            : para(content, "ListParagraph", undefined, 360 * (level + 1));
        })
        .join(""),
    )
    .join("");
}

function table(node: Extract<RootContent, { type: "table" }>, doc: Doc): string {
  const width = Math.max(...node.children.map((r) => r.children.length));
  const border = ["top", "left", "bottom", "right", "insideH", "insideV"]
    .map((side) => `<w:${side} w:val="single" w:sz="4" w:space="0" w:color="BBBBBB"/>`)
    .join("");
  const rows = node.children
    .map((row, r) => {
      const cells = Array.from({ length: width }, (_, c) => {
        const cell = row.children[c];
        const content = cell ? inlines(cell.children, doc, r === 0) : "";
        const shade = r === 0 ? `<w:shd w:val="clear" w:color="auto" w:fill="F3F2EF"/>` : "";
        return `<w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/>${shade}</w:tcPr>${para(content, "TableText")}</w:tc>`;
      }).join("");
      return `<w:tr>${r === 0 ? "<w:trPr><w:tblHeader/></w:trPr>" : ""}${cells}</w:tr>`;
    })
    .join("");
  return `<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblBorders>${border}</w:tblBorders><w:tblCellMar><w:left w:w="80" w:type="dxa"/><w:right w:w="80" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>${'<w:gridCol/>'.repeat(width)}</w:tblGrid>${rows}</w:tbl><w:p/>`;
}

type Marks = { bold?: boolean; italic?: boolean; strike?: boolean; mono?: boolean; sup?: boolean; color?: string; link?: boolean };

function inlines(nodes: PhrasingContent[], doc: Doc, bold = false, marks: Marks = {}): string {
  const m = bold ? { ...marks, bold: true } : marks;
  return nodes.map((n) => inline(n, doc, m)).join("");
}

function inline(node: PhrasingContent, doc: Doc, marks: Marks): string {
  switch (node.type) {
    case "text":
      return run(node.value, marks);
    case "strong":
      return inlines(node.children, doc, false, { ...marks, bold: true });
    case "emphasis":
      return inlines(node.children, doc, false, { ...marks, italic: true });
    case "delete":
      return inlines(node.children, doc, false, { ...marks, strike: true });
    case "inlineCode":
      return run(node.value, { ...marks, mono: true });
    case "inlineMath":
      return omml(node.value, false) ?? run(node.value, { ...marks, mono: true });
    case "break":
      return "<w:br/>";
    case "link": {
      const label = plain(node);
      // A numbered citation reads as a small raised number, as it does in the chat.
      const cite = /^\d{1,3}$/.test(label);
      const inner = cite ? run(`[${label}]`, { ...marks, sup: true, color: "8A5A3C" }) : inlines(node.children, doc, false, { ...marks, link: true });
      if (!/^https?:\/\//i.test(node.url)) return inner;
      doc.links.push(node.url);
      return `<w:hyperlink r:id="rLink${doc.links.length}">${inner}</w:hyperlink>`;
    }
    case "image":
      return node.alt ? run(node.alt, { ...marks, italic: true }) : "";
    case "html":
      return run(node.value, marks);
    default:
      return "children" in node ? inlines((node as Parent).children as PhrasingContent[], doc, false, marks) : "";
  }
}

function run(text: string, marks: Marks = {}): string {
  if (!text) return "";
  // Word rejects a document whose run properties are out of the schema's order.
  const props = [
    marks.mono && `<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/>`,
    marks.bold && "<w:b/>",
    marks.italic && "<w:i/>",
    marks.strike && "<w:strike/>",
    (marks.color || marks.link) && `<w:color w:val="${marks.color ?? "B05F3A"}"/>`,
    marks.mono && `<w:sz w:val="20"/>`,
    marks.link && `<w:u w:val="single"/>`,
    marks.sup && `<w:vertAlign w:val="superscript"/>`,
  ]
    .filter(Boolean)
    .join("");
  return `<w:r>${props ? `<w:rPr>${props}</w:rPr>` : ""}<w:t xml:space="preserve">${esc(text)}</w:t></w:r>`;
}

function para(content: string, style?: string, numbered?: { list: number; level: number }, indent?: number): string {
  const props = [
    style && `<w:pStyle w:val="${style}"/>`,
    numbered && `<w:numPr><w:ilvl w:val="${numbered.level}"/><w:numId w:val="${numbered.list}"/></w:numPr>`,
    indent && `<w:ind w:left="${indent + 360}"/>`,
  ]
    .filter(Boolean)
    .join("");
  return `<w:p>${props ? `<w:pPr>${props}</w:pPr>` : ""}${content}</w:p>`;
}

function newList(doc: Doc, ordered: boolean): number {
  doc.lists.push({ ordered });
  return doc.lists.length;
}

export function plain(node: Nodes): string {
  if ("value" in node && typeof node.value === "string") return node.value;
  if ("children" in node) return (node.children as Nodes[]).map(plain).join("");
  return "";
}

function numbering(doc: Doc): string {
  const levels = (ordered: boolean) =>
    Array.from({ length: 9 }, (_, i) => {
      const format = ordered ? ["decimal", "lowerLetter", "lowerRoman"][i % 3] : "bullet";
      const text = ordered ? `%${i + 1}.` : ["•", "◦", "▪"][i % 3];
      return `<w:lvl w:ilvl="${i}"><w:start w:val="1"/><w:numFmt w:val="${format}"/><w:lvlText w:val="${text}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="${360 * (i + 1) + 360}" w:hanging="360"/></w:pPr></w:lvl>`;
    }).join("");
  // Each list gets its own number so a numbered list starts again at 1.
  const nums = doc.lists
    .map(
      (l, i) =>
        `<w:num w:numId="${i + 1}"><w:abstractNumId w:val="${l.ordered ? 1 : 0}"/>${l.ordered ? `<w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride>` : ""}</w:num>`,
    )
    .join("");
  return `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="${W}"><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="hybridMultilevel"/>${levels(false)}</w:abstractNum><w:abstractNum w:abstractNumId="1"><w:multiLevelType w:val="hybridMultilevel"/>${levels(true)}</w:abstractNum>${nums}</w:numbering>`;
}

const esc = (s: string) =>
  s
    // Characters XML 1.0 cannot hold at all.
    .replace(/[\u0000-\u0008\u000B\u000C\u000E-\u001F￾￿]/g, "")
    .replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c] ?? c);

const W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const M = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const PKG = "http://schemas.openxmlformats.org/package/2006/relationships";

const CONTENT_TYPES = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>`;

const ROOT_RELS = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="${PKG}"><Relationship Id="rDoc" Type="${R}/officeDocument" Target="word/document.xml"/></Relationships>`;

// Arial and the ink and rust of deploy/docgen.py, so a reply and a made document look alike.
const heading = (id: string, name: string, size: number, level: number) =>
  `<w:style w:type="paragraph" w:styleId="${id}"><w:name w:val="${name}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="${level === 0 ? 360 : 240}" w:after="120"/><w:outlineLvl w:val="${level}"/></w:pPr><w:rPr><w:b/><w:color w:val="1A1917"/><w:sz w:val="${size}"/></w:rPr></w:style>`;

const STYLES = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="${W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:eastAsia="Arial" w:cs="Arial"/><w:color w:val="1A1917"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="bg-BG"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="120" w:line="300" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>
${heading("Heading1", "heading 1", 32, 0)}${heading("Heading2", "heading 2", 26, 1)}${heading("Heading3", "heading 3", 23, 2)}
<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:after="60"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/><w:pPr><w:pBdr><w:left w:val="single" w:sz="12" w:space="8" w:color="CCCCCC"/></w:pBdr><w:ind w:left="360"/></w:pPr><w:rPr><w:color w:val="555555"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Code"><w:name w:val="Code"/><w:basedOn w:val="Normal"/><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="F3F2EF"/><w:spacing w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:sz w:val="20"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="TableText"><w:name w:val="Table Text"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="40" w:after="40" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:sz w:val="20"/></w:rPr></w:style>
</w:styles>`;
