import assert from "node:assert/strict";
import { test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import ReactMarkdown from "react-markdown";
import { markdownFile, normaliseMath, plugins } from "./markdown.ts";

function render(markdown: string, streaming = false): string {
  return renderToStaticMarkup(createElement(ReactMarkdown, plugins({ label: "Contents", prefix: "t" }), normaliseMath(markdown, streaming)));
}

test("every delimiter a model writes becomes typeset maths", () => {
  for (const md of ["Inline $\\frac{a}{b}$ here.", "Inline \\(\\frac{a}{b}\\) here.", "Inline $$\\frac{a}{b}$$ here."]) {
    const html = render(md);
    assert.match(html, /class="katex"/, md);
    assert.match(html, /<mfrac>/, md);
    assert.doesNotMatch(html, /katex-display/, md);
  }
  for (const md of ["$$E = mc^2$$", "$$\nE = mc^2\n$$", "\\[E = mc^2\\]", "Then\n\\[\nE = mc^2\n\\]\nso."]) {
    assert.match(render(md), /class="katex-display"/, md);
  }
});

test("prices, escaped dollars and code stay as written", () => {
  const html = render("It costs $5 and $10, or \\$3. Code: `$x$` and\n\n```\necho $HOME $PATH\n```");
  assert.doesNotMatch(html, /katex/);
  assert.match(html, /\$5 and \$10/);
  assert.match(html, /<code>\$x\$<\/code>/);
  assert.match(html, /echo \$HOME \$PATH/);
});

test("a formula inside a list item keeps the list together", () => {
  const html = render("1. Solve:\n   \\[x^2 = 4\\]\n2. Check.");
  assert.equal(html.match(/<ol>/g)?.length, 1);
  assert.match(html, /<li>[\s\S]*katex-display[\s\S]*<\/li>/);
});

test("while streaming, an open display block waits rather than swallowing what follows", () => {
  assert.equal(normaliseMath("Before\n\n$$\n\\int_0^1", true), "Before");
  assert.match(render("Before\n\n$$\n\\int_0^1", true), /^<p>Before<\/p>$/);
  assert.match(normaliseMath("$$\nx\n$$\nafter", true), /after/);
});

test("while streaming, a formula not yet closed is never shown as raw TeX", () => {
  for (const md of ["Intro:\n\n$$6\\mathrm{CO_2}+6", "Intro:\n\n$$6\\mathrm{CO_2}+6\\mathrm{H_2O}$", "Intro:\n\n\\[6\\mathrm{CO_2}", "Intro: \\(x^"]) {
    assert.equal(render(md, true), "<p>Intro:</p>", md);
  }
  const done = render("Intro:\n\n$$6\\mathrm{CO_2}$$\n\nAfter `$$` and \\$$5.", true);
  assert.equal(done.match(/class="katex-display"/g)?.length, 1);
  assert.match(done, /After <code>\$\$<\/code>/);
});

test("maths in a table cell keeps its bars and its cell", () => {
  const md = [
    "| Rule | Formula |",
    "| --- | --- |",
    "| Product | $$p(Y|X)p(X)$$ |",
    "| Predictive | $p(t|x, \\mathbf{w})$ |",
    "| Conditional | $p(t \\mid x)$ |",
    "| Norm | \\(\\|x\\|\\) and `a\\|b` |",
    "| Price | $5 or $10 |",
    "",
    "Outside, $p(a|b)$ is untouched.",
  ].join("\n");
  const html = render(md);
  assert.equal(html.match(/<tr>/g)?.length, 6);
  assert.equal(html.match(/<td>/g)?.length, 10);
  assert.equal(html.match(/class="katex"/g)?.length, 5);
  assert.doesNotMatch(html, /katex-display|katex-error|\$\$/);
  assert.match(html, /<code>a\|b<\/code>/);
  assert.match(html, /\$5 or \$10/);
  assert.match(normaliseMath(md), /\$\$p\(Y\\vert X\)p\(X\)\$\$/);
  assert.match(normaliseMath(md), /\$\$\\Vert x\\Vert \$\$/);
  assert.match(normaliseMath(md), /Outside, \$\$p\(a\|b\)\$\$/);
});

test("broken maths shows its source instead of throwing", () => {
  assert.match(render("$$\\frac{a$$"), /katex-error/);
});

test("code is highlighted and a mermaid block is left for the diagram", () => {
  const html = render("```rust\nfn main() { let x = 1; }\n```\n\n```mermaid\ngraph TD; A-->B\n```");
  assert.match(html, /<span class="hljs-keyword">fn<\/span>/);
  assert.match(html, /class="language-mermaid"/);
  assert.doesNotMatch(html, /language-mermaid[^>]*><span/);
});

test("a long report gets a table of contents linking its headings", () => {
  const filler = "word ".repeat(600);
  const md = `# Report\n\n## First $x^2$\n\n${filler}\n\n## Second\n\n${filler}\n\n### Detail\n\n${filler}\n\n## Second\n\nEnd.`;
  const html = render(md);
  assert.match(html, /^<h1 id="t-report">Report<\/h1><nav class="contents"><details><summary>Contents<\/summary>/);
  assert.match(html, /<a href="#t-first-x-2">First x\^2<\/a>/);
  assert.match(html, /<li class="sub"><a href="#t-detail">Detail<\/a>/);
  assert.match(html, /<h2 id="t-second-1">/);
  assert.match(html, /<h2 id="t-first-x-2">/);
  assert.doesNotMatch(render("## A\n\nshort\n\n## B\n\n## C"), /contents/);
});

test("the .md file ends with the reply's sources", () => {
  const md = markdownFile("Answer [1](https://a.example).", [{ title: "A [site]", url: "https://a.example/x y", snippet: "" }]);
  assert.equal(md, "Answer [1](https://a.example).\n\n## Sources\n\n1. [A \\[site\\]](<https://a.example/x y>)\n");
  assert.equal(markdownFile("Plain.", []), "Plain.\n");
});

test("a project file is listed by name, under a heading in the report's language", () => {
  const own = { title: "notes.md, раздел Цикъл на Калвин", url: "https://api.dancho.online/api/projects/p1/files/f2/text?passage=9", snippet: "" };
  assert.equal(markdownFile("Фотосинтезата [1].", [own]), "Фотосинтезата [1].\n\n## Източници\n\n1. notes.md, раздел Цикъл на Калвин\n");
});

test("bold a model wrote loosely is still bold", () => {
  for (const md of ["Към **23 ноември 2026 г.**цената", "Към ** 23 ноември 2026 г** е", "Към **23 ноември 2026 г **е"]) {
    const html = render(md);
    assert.match(html, /<strong>23 ноември 2026 г\.?<\/strong>/, md);
    assert.doesNotMatch(html, /\*\*/, md);
  }
  assert.match(render("Към **23 ноември 2026 г.** цената"), /<strong>23 ноември 2026 г\.<\/strong> цената/);
  assert.match(render("Code `**x**` stays"), /<code>\*\*x\*\*<\/code>/);
  assert.match(render("2 ** 3 is eight"), /2 \*\* 3 is eight/);
});
