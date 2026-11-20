"use client";

import { type RefObject, useState } from "react";
import { api } from "@/lib/api";
import { docxFromMarkdown, filename, ownFile, sourcesHeading, titleOf } from "@/lib/docx";
import { useI18n } from "@/lib/i18n";
import type { Turn } from "@/lib/thread";
import type { Source } from "@/lib/types";
import { hostOf } from "@/lib/url";
import { IconDownload } from "./Icons";
import { download, markdownOf } from "./SaveAsWord";

// A reply with text is rendered on the server from its Word copy, so equations and tables come
// out as typeset. A ghost chat's reply never leaves the browser, and a picture is not in the
// Word copy: those fall back to the browser's own print. A server that fails says so instead,
// since a print carries the browser's headers and the chat around the reply (#299).
export function SaveAsPdf({ turn, article, ghost, primary }: { turn: Turn; article: RefObject<HTMLElement | null>; ghost?: boolean; primary?: boolean }) {
  const { t } = useI18n();
  const { busy, failed, save } = usePdf(turn, article, ghost);
  return (
    <>
    <button
      type="button"
      onClick={() => void save()}
      disabled={busy}
      title={t.saveAsPdf}
      className={primary ? PRIMARY : "label inline-flex items-center gap-1.5 text-faint transition-colors hover:text-ink disabled:opacity-60"}
    >
      <IconDownload width={13} height={13} />
      {busy ? t.makingPdf : t.saveAsPdf}
    </button>
    {failed && <span role="status" className="text-sm text-rust">{t.pdfFailed}</span>}
    </>
  );
}

export function usePdf(turn: Turn, article: RefObject<HTMLElement | null>, ghost?: boolean) {
  const { t, lang } = useI18n();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const save = async () => {
    const markdown = markdownOf(turn, t);
    if (!ghost && markdown && !turn.parts.some((p) => p.kind === "image")) {
      setBusy(true);
      setFailed(false);
      const done = await savePdf(markdown, turn.sources, titleOf(markdown));
      setBusy(false);
      setFailed(!done);
      return;
    }
    if (article.current) print(page(article.current, turn, lang, sourcesHeading(markdown)));
  };
  return { busy, failed, save };
}

export const PRIMARY =
  "inline-flex items-center gap-1.5 rounded-[6px] border border-accent px-3 py-1 text-sm text-accent transition hover:bg-accent hover:text-bg disabled:opacity-60";

/** Downloads `markdown` as a PDF made on the server; false when the server could not make one. */
export async function savePdf(markdown: string, sources: Source[], title: string): Promise<boolean> {
  try {
    const pdf = await api.pdf(docxFromMarkdown(markdown, sources));
    download(pdf, filename(title, "pdf"));
    return true;
  } catch {
    return false;
  }
}

function page(article: HTMLElement, turn: Turn, lang: string, sourcesLabel: string): string {
  const texts = Array.from(article.querySelectorAll<HTMLElement>(":scope > .md"));
  let next = 0;
  const body = turn.parts
    .map((part) => {
      if (part.kind === "text") return texts[next++]?.innerHTML ?? "";
      if (part.kind === "image") return `<figure><img src="${attr(part.url)}" alt="${attr(part.prompt ?? "")}"></figure>`;
      return "";
    })
    .join("");
  return pageOf(body, turn.sources, lang, sourcesLabel);
}

/** A printable page of rendered Markdown, its sources listed at the end. */
export function pageOf(body: string, sources: Source[], lang: string, sourcesLabel: string): string {
  const listed = sources.length
    ? `<h2 class="sources">${escape(sourcesLabel)}</h2><ol>${sources
        .map((s) => `<li>${escape(s.title || hostOf(s.url))}${ownFile(s.url) ? "" : ` <span>${escape(s.url)}</span>`}</li>`)
        .join("")}</ol>`
    : "";
  const date = new Date().toLocaleDateString(lang === "bg" ? "bg-BG" : "en-GB", {
    day: "numeric",
    month: "long",
    year: "numeric",
  });
  return `<!doctype html><html lang="${lang}"><head><meta charset="utf-8"><title>dancho</title><style>${STYLE}</style></head>
<body><header><b>dancho.</b><span>${escape(date)}</span></header><main>${body}${listed}</main></body></html>`;
}

export function print(html: string) {
  const frame = document.createElement("iframe");
  frame.setAttribute("aria-hidden", "true");
  frame.style.cssText = "position:fixed;right:0;bottom:0;width:0;height:0;border:0;";
  document.body.appendChild(frame);
  const doc = frame.contentDocument;
  const win = frame.contentWindow;
  if (!doc || !win) return frame.remove();
  doc.open();
  doc.write(html);
  doc.close();
  const images = Array.from(doc.images);
  const loaded = images.map((img) => (img.complete ? Promise.resolve() : new Promise((r) => (img.onload = img.onerror = r))));
  void Promise.all(loaded).then(() => {
    win.focus();
    win.print();
    setTimeout(() => frame.remove(), 1000);
  });
}

const escape = (s: string) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c] ?? c);
const attr = escape;

const STYLE = `
@page { margin: 18mm 16mm; }
* { box-sizing: border-box; }
body { margin: 0; color: #1a1917; font: 11pt/1.6 "Helvetica Neue", Helvetica, Arial, "Segoe UI", sans-serif; }
header { display: flex; justify-content: space-between; align-items: baseline; border-bottom: 1px solid #ddd; padding-bottom: 6pt; margin-bottom: 14pt; font-size: 9pt; color: #777; }
header b { font: 600 11pt ui-monospace, Menlo, monospace; color: #1a1917; }
h1, h2, h3 { line-height: 1.25; margin: 14pt 0 6pt; break-after: avoid; }
h1 { font-size: 18pt; } h2 { font-size: 14pt; } h3 { font-size: 12pt; }
p, ul, ol { margin: 0 0 8pt; }
a { color: inherit; text-decoration: none; }
a.cite { font-size: 7.5pt; vertical-align: super; color: #8a5a3c; }
table { border-collapse: collapse; width: 100%; margin: 8pt 0; font-size: 10pt; break-inside: avoid; }
th, td { border: 1px solid #ccc; padding: 4pt 6pt; text-align: left; vertical-align: top; }
th { background: #f3f2ef; }
code { font: 9.5pt ui-monospace, Menlo, monospace; background: #f3f2ef; padding: 0 2pt; }
pre { background: #f3f2ef; padding: 8pt; white-space: pre-wrap; break-inside: avoid; }
blockquote { margin: 8pt 0; padding-left: 10pt; border-left: 2pt solid #ccc; color: #555; }
.katex-html, nav.contents, .code button { display: none; }
.katex-display { margin: 8pt 0; text-align: center; } .katex-display math { display: block math; }
.diagram { margin: 10pt 0; break-inside: avoid; } .diagram svg { max-width: 100%; height: auto; }
.study-live { display: none; } .study-print[hidden] { display: block; }
figure { margin: 10pt 0; } figure img { max-width: 100%; max-height: 120mm; }
h2.sources { font-size: 11pt; margin-top: 20pt; border-top: 1px solid #ddd; padding-top: 10pt; }
h2.sources + ol { font-size: 9pt; color: #444; } h2.sources + ol span { color: #888; word-break: break-all; }
`;
