import assert from "node:assert/strict";
import { test } from "node:test";
import { strFromU8, unzipSync } from "fflate";
import { docxFromMarkdown, filename, titleOf } from "./docx.ts";

const REPORT = `# Chapters 1–4: a study guide

Intro with **bold**, *italic* and a source [1](https://example.com/a).

## Chapter 1

1. First
2. Second
   - nested

| Term | Meaning |
| --- | --- |
| A & B | <x> |

\`\`\`
line one
line two
\`\`\`
`;

function partsOf(markdown: string) {
  const files = unzipSync(docxFromMarkdown(markdown, [{ title: "Example", url: "https://example.com/a", snippet: "" }]));
  return Object.fromEntries(Object.entries(files).map(([name, bytes]) => [name, strFromU8(bytes)]));
}

test("a reply becomes a Word package with every part Word needs", () => {
  const parts = partsOf(REPORT);
  for (const name of ["[Content_Types].xml", "_rels/.rels", "word/document.xml", "word/styles.xml", "word/numbering.xml", "word/_rels/document.xml.rels"]) {
    assert.ok(parts[name], name);
  }
});

test("headings, lists, tables, code and citations keep their shape", () => {
  const doc = partsOf(REPORT)["word/document.xml"];
  assert.match(doc, /<w:pStyle w:val="Heading1"\/>.*Chapters 1–4: a study guide/);
  assert.match(doc, /<w:pStyle w:val="Heading2"\/>/);
  assert.match(doc, /<w:b\/><\/w:rPr><w:t xml:space="preserve">bold/);
  assert.match(doc, /<w:i\/><\/w:rPr><w:t xml:space="preserve">italic/);
  assert.match(doc, /<w:hyperlink r:id="rLink1"><w:r><w:rPr><w:color w:val="8A5A3C"\/><w:vertAlign w:val="superscript"\/><\/w:rPr><w:t xml:space="preserve">\[1\]/);
  assert.match(doc, /<w:ilvl w:val="1"\/>/);
  assert.match(doc, /<w:tbl>.*A &amp; B.*&lt;x&gt;.*<\/w:tbl>/);
  assert.match(doc, /line one<\/w:t><\/w:r><w:br\/>/);
  assert.match(doc, /Sources/);
  assert.match(partsOf(REPORT)["word/_rels/document.xml.rels"], /Target="https:\/\/example.com\/a" TargetMode="External"/);
});

test("each numbered list starts again at one", () => {
  const numbering = partsOf("1. a\n2. b\n\ntext\n\n1. c\n")["word/numbering.xml"];
  assert.equal(numbering.match(/<w:startOverride w:val="1"\/>/g)?.length, 3);
});

test("a reply is named by its first heading, kept readable", () => {
  assert.equal(titleOf(REPORT), "Chapters 1–4: a study guide");
  assert.equal(filename(titleOf(REPORT), "docx"), "Chapters 1–4 - a study guide.docx");
  assert.equal(filename("../../etc", "docx"), "etc.docx");
  assert.equal(filename("", "md"), "dino-web.md");
  assert.equal(filename(" ...  ", "pdf"), "dino-web.pdf");
  assert.equal(filename("//??", "docx"), "dino-web.docx");
});

test("maths becomes Word equations, inline and on its own line", () => {
  const doc = partsOf("Inline $\\frac{a}{b}$ and \\(x^2\\).\n\n$$E = mc^2$$\n\n- item\n\n  $$\\sqrt[3]{x}$$\n\nIt costs $5 and $10.")["word/document.xml"];
  assert.match(doc, /<m:oMath><m:f><m:num><m:r><m:t xml:space="preserve">a<\/m:t><\/m:r><\/m:num><m:den><m:r><m:t xml:space="preserve">b<\/m:t><\/m:r><\/m:den><\/m:f><\/m:oMath>/);
  assert.match(doc, /<m:sSup><m:e><m:r><m:t xml:space="preserve">x<\/m:t><\/m:r><\/m:e><m:sup><m:r><m:t xml:space="preserve">2<\/m:t>/);
  assert.match(doc, /<w:p><m:oMathPara><m:oMath><m:r><m:t xml:space="preserve">E<\/m:t>.*<m:sSup>/);
  assert.match(doc, /<m:rad><m:deg><m:r><m:t xml:space="preserve">3<\/m:t><\/m:r><\/m:deg>/);
  assert.match(doc, /It costs \$5 and \$10\./);
  assert.doesNotMatch(doc, /\\frac|\$\$/);
});

test("maths with a bar in a table cell is one Word equation in its cell", () => {
  const doc = partsOf("| Rule | Formula |\n| --- | --- |\n| Product | $$p(Y|X)$$ |\n| Sum | $\\sum_k p(X|k)$ |\n")["word/document.xml"];
  assert.equal(doc.match(/<w:tc>/g)?.length, 6);
  assert.equal(doc.match(/<m:oMath>/g)?.length, 2);
  assert.match(doc, /<w:tc>(?:(?!<\/w:tc>).)*<m:t xml:space="preserve">Y<\/m:t>(?:(?!<\/w:tc>).)*∣(?:(?!<\/w:tc>).)*X<\/m:t>(?:(?!<\/w:tc>).)*<\/w:tc>/);
  assert.doesNotMatch(doc, /\$|\\vert/);
});

test("maths KaTeX cannot read is kept as its source", () => {
  const doc = partsOf("$$\\frac{a$$")["word/document.xml"];
  assert.match(doc, /<w:pStyle w:val="Code"\/>.*\\frac\{a/);
});

const ASKED = `The report is below. Tap the download button under this reply to get it as a PDF.

# Photosynthesis and respiration

Student: ____

## Contents

1. Introduction
2. Comparison

## Introduction

Text.

## Comparison

More.
`;

test("a report with contents gets a title page and a TOC field, without the chat sentence", () => {
  const doc = partsOf(ASKED)["word/document.xml"];
  assert.doesNotMatch(doc, /download button/);
  assert.match(doc, /<w:pStyle w:val="Title"\/>.*Photosynthesis.*Student: ____.*<w:br w:type="page"\/>/);
  assert.match(doc, /<w:pStyle w:val="TOCHeading"\/>.*Contents.*TOC \\o "1-3".*Introduction<\/w:t><\/w:r><w:br\/>.*Comparison.*fldCharType="end".*<w:br w:type="page"\/>.*Heading2/);
  assert.doesNotMatch(doc, /<w:pStyle w:val="Heading2"\/><w:\/pPr><w:r><w:t xml:space="preserve">Contents/);
  assert.match(partsOf(ASKED)["word/settings.xml"], /updateFields/);
});

test("a reply without contents or a marked title page keeps its title as a heading", () => {
  const doc = partsOf(REPORT)["word/document.xml"];
  assert.doesNotMatch(doc, /w:val="Title"|w:type="page"/);
  const marked = partsOf("# Essay\n\nBy me\n\n---\n\nBody.\n")["word/document.xml"];
  assert.match(marked, /w:val="Title".*By me.*w:type="page".*Body/);
});

test("a project file's source shows no link and the list keeps together", () => {
  const own = { title: "bishop-prml.pdf, с. 42", url: "https://api.dancho.online/api/files/f1#page=42", snippet: "" };
  const files = unzipSync(docxFromMarkdown("# Доклад\n\nТекст [1](https://api.dancho.online/api/files/f1#page=42).", [own, own]));
  const doc = strFromU8(files["word/document.xml"]);
  assert.match(doc, /Източници/);
  assert.doesNotMatch(doc, /api\.dancho\.online/);
  assert.doesNotMatch(strFromU8(files["word/_rels/document.xml.rels"]), /api\.dancho\.online/);
  assert.equal(doc.match(/<w:keepNext\/>/g)?.length, 2);
});

test("every table written by write_document, alignment rows and all, is a Word table", () => {
  const md = [
    "# Курсов проект",
    "",
    "| Показател | 2024 | 2025 |",
    "|---|---:|:---:|",
    "| Приходи | 120 | 140 |",
    "| Разходи | 90 | 95 |",
    "",
    "Текст между таблиците.",
    "",
    "| A | B |",
    "|:--|--:|",
    "| x | y |",
    "",
  ].join("\n");
  const doc = partsOf(md)["word/document.xml"];
  assert.equal(doc.match(/<w:tbl>/g)?.length, 2);
  assert.equal(doc.match(/<w:tr>/g)?.length, 5);
  assert.match(doc, /<w:tc>.*Показател.*<\/w:tc>/);
  assert.match(doc, /<w:tc>.*Приходи.*<\/w:tc>/);
  assert.doesNotMatch(doc, /\|---|---:/);
});

// Replies on 1.0.61 said «…и автоматични номера на страниците» of files without any (#443).
test("every page is numbered by a PAGE field in the footer, but not a title page", () => {
  const parts = partsOf("# Рецепта\n\nЛимони.");
  assert.match(parts["word/footer1.xml"] ?? "", /<w:instrText[^>]*> PAGE <\/w:instrText>/);
  assert.match(parts["word/_rels/document.xml.rels"], /Id="rFooter"[^>]*Target="footer1.xml"/);
  assert.match(parts["[Content_Types].xml"], /PartName="\/word\/footer1.xml"/);
  assert.match(parts["word/document.xml"], /<w:sectPr><w:footerReference w:type="default" r:id="rFooter"\/>/);
  assert.doesNotMatch(parts["word/document.xml"], /<w:titlePg\/>/);
  assert.match(partsOf("# Доклад\n\nИме\n\n---\n\nТекст.")["word/document.xml"], /<w:titlePg\/><\/w:sectPr>/);
});
