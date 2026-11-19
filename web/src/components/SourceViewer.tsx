"use client";

import { createContext, useEffect, useEffectEvent, useRef, useState } from "react";
import type { PDFDocumentProxy } from "pdfjs-dist";
import { useI18n } from "@/lib/i18n";
import type { Source } from "@/lib/types";
import { type Cited, fileUrl, findQuote, itemsCovering, parseCited, textUrl } from "@/lib/viewer";
import { IconChevron, IconClose, IconDownload } from "./Icons";

export type Viewed = { cited: Cited; url: string; title: string; quote: string };

// Opens a project citation beside the chat. Null where there is no chat to open it beside.
export const SourceViewerContext = createContext<((source: Source) => boolean) | null>(null);

export function viewed(source: Source): Viewed | null {
  const cited = parseCited(source.url);
  return cited && { cited, url: source.url, title: source.title, quote: source.snippet };
}

// The cited page, with the words the answer rests on marked: a PDF's own page
// through pdf.js, fetched by ranges rather than whole, or the text of any other
// file's page, slide or passage.
export function SourceViewer({ source, onClose }: { source: Viewed; onClose: () => void }) {
  const { t } = useI18n();
  const { cited } = source;
  const [page, setPage] = useState(cited.kind === "pdf" ? cited.page : (cited.page ?? null));
  const [pages, setPages] = useState<number | null>(null);
  // Only the cited page has the quote; any other is shown plain.
  const quote = page === (cited.page ?? null) ? source.quote : "";

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const button = "grid size-9 place-items-center rounded-[6px] text-muted hover:text-ink disabled:text-faint disabled:hover:text-faint";
  return (
    <>
      <div className="fixed inset-0 z-30 bg-black/30 lg:hidden" onClick={onClose} aria-hidden="true" />
      <aside
        aria-label={t.sourceViewer}
        className="fixed inset-x-0 bottom-0 z-40 flex h-[88dvh] flex-col rounded-t-[14px] border-t border-line bg-bg shadow-lg lg:static lg:z-auto lg:h-auto lg:w-[min(42rem,45%)] lg:shrink-0 lg:rounded-none lg:border-t-0 lg:border-l lg:shadow-none"
      >
        <header className="flex h-14 shrink-0 items-center gap-1 border-b border-line px-3">
          <p className="min-w-0 flex-1 truncate px-1 text-[0.95rem] font-medium text-ink" title={source.title}>
            {source.title}
          </p>
          {page != null && (
            <>
              <button type="button" className={button} aria-label={t.sourcePrev} title={t.sourcePrev} disabled={page <= 1} onClick={() => setPage(page - 1)}>
                <IconChevron className="rotate-180" />
              </button>
              <span className="label whitespace-nowrap text-faint">{t.sourcePage(page, pages ?? undefined)}</span>
              <button type="button" className={button} aria-label={t.sourceNext} title={t.sourceNext} disabled={pages != null && page >= pages} onClick={() => setPage(page + 1)}>
                <IconChevron />
              </button>
            </>
          )}
          <a href={fileUrl(cited.file, true)} className={button} aria-label={t.sourceDownload} title={t.sourceDownload}>
            <IconDownload />
          </a>
          <button type="button" onClick={onClose} aria-label={t.sourceClose} title={t.sourceClose} className={button}>
            <IconClose />
          </button>
        </header>
        <div className="min-h-0 flex-1 overflow-y-auto">
          {cited.kind === "pdf" && page != null ? (
            <PdfPage key={page} file={cited.file} page={page} quote={quote} onPages={setPages} />
          ) : (
            <TextPage key={page ?? 0} cited={cited.kind === "text" ? { ...cited, ...(page != null && { page }) } : cited} quote={quote} onMissing={() => page != null && page > 1 && (setPages(page - 1), setPage(page - 1))} />
          )}
        </div>
        <footer className="shrink-0 border-t border-line px-4 py-2">
          <a href={cited.kind === "pdf" ? `${fileUrl(cited.file)}#page=${page}` : source.url} target="_blank" rel="noopener noreferrer" className="label text-faint hover:text-accent">
            {t.sourceOpen}
          </a>
        </footer>
      </aside>
    </>
  );
}

type State = "loading" | "shown" | "unmarked" | "failed";

function Note({ state }: { state: State }) {
  const { t } = useI18n();
  if (state === "loading") return <p className="label p-4 text-faint">{t.sourceLoading}</p>;
  if (state === "failed") return <p className="p-4 text-sm text-rust">{t.sourceFailed}</p>;
  if (state === "unmarked") return <p className="label px-4 pt-3 text-faint">{t.sourceUnmarked}</p>;
  return null;
}

let documents: { file: string; doc: Promise<PDFDocumentProxy>; done: () => Promise<void> } | null = null;

// One document stays open, so paging through it fetches only the new page's bytes.
async function open(file: string): Promise<PDFDocumentProxy> {
  if (documents?.file === file) return documents.doc;
  const old = documents;
  let task: { destroy: () => Promise<void> } | null = null;
  const doc = (async () => {
    const pdfjs = await import("pdfjs-dist");
    pdfjs.GlobalWorkerOptions.workerSrc ||= new URL("pdfjs-dist/build/pdf.worker.min.mjs", import.meta.url).toString();
    // Ranges only: a 200 MB textbook must not come down to show one page. Each range is a
    // round trip to the API host, and 256 KiB nearly halves their number for a first page.
    const loading = pdfjs.getDocument({ url: fileUrl(file), withCredentials: true, disableAutoFetch: true, disableStream: true, rangeChunkSize: 262144 });
    task = loading;
    return loading.promise;
  })();
  documents = { file, doc, done: async () => void (await task?.destroy()) };
  doc.catch(() => documents?.doc === doc && (documents = null));
  if (old) void old.done().catch(() => {});
  return doc;
}

let showing = 0;

/** Starts opening a cited PDF before it is clicked, unless another is on screen. False for any other link. */
export function preload(url: string): boolean {
  const cited = parseCited(url);
  if (cited?.kind !== "pdf") return false;
  if (!showing || documents?.file === cited.file) void open(cited.file).catch(() => {});
  return true;
}

function PdfPage({ file, page, quote, onPages }: { file: string; page: number; quote: string; onPages: (n: number) => void }) {
  const box = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const layer = useRef<HTMLDivElement>(null);
  const [state, setState] = useState<State>("loading");

  useEffect(() => {
    showing++;
    return () => void showing--;
  }, []);

  useEffect(() => {
    let live = true;
    let cancel = () => {};
    (async () => {
      const pdfjs = await import("pdfjs-dist");
      const doc = await open(file);
      if (!live) return;
      onPages(doc.numPages);
      const pdfPage = await doc.getPage(Math.min(page, doc.numPages));
      if (!live || !box.current || !canvas.current || !layer.current) return;
      const width = box.current.clientWidth || 600;
      const viewport = pdfPage.getViewport({ scale: width / pdfPage.getViewport({ scale: 1 }).width });
      const ratio = window.devicePixelRatio || 1;
      canvas.current.width = Math.floor(viewport.width * ratio);
      canvas.current.height = Math.floor(viewport.height * ratio);
      canvas.current.style.width = `${viewport.width}px`;
      canvas.current.style.height = `${viewport.height}px`;
      const render = pdfPage.render({ canvas: canvas.current, viewport, transform: ratio === 1 ? undefined : [ratio, 0, 0, ratio, 0, 0] });
      cancel = () => render.cancel();
      layer.current.replaceChildren();
      layer.current.style.setProperty("--total-scale-factor", String(viewport.scale));
      const text = new pdfjs.TextLayer({ textContentSource: await pdfPage.getTextContent(), container: layer.current, viewport });
      await Promise.all([render.promise, text.render()]);
      if (!live) return;
      const marked = quote ? itemsCovering(text.textContentItemsStr, quote) : [];
      marked.forEach((i) => text.textDivs[i]?.classList.add("cited"));
      text.textDivs[marked[0]]?.scrollIntoView({ block: "center" });
      setState(quote && !marked.length ? "unmarked" : "shown");
    })().catch((error: unknown) => {
      if (live && (error as Error)?.name !== "RenderingCancelledException") setState("failed");
    });
    return () => {
      live = false;
      cancel();
    };
  }, [file, page, quote, onPages]);

  return (
    <div ref={box} className="relative">
      <Note state={state} />
      <div className={`pdf-page relative mx-auto bg-white ${state === "failed" ? "hidden" : ""}`}>
        <canvas ref={canvas} className="block" />
        <div ref={layer} className="textLayer" />
      </div>
    </div>
  );
}

function TextPage({ cited, quote, onMissing }: { cited: Cited; quote: string; onMissing: () => void }) {
  const missing = useEffectEvent(onMissing);
  const [text, setText] = useState<string | null>(null);
  const [state, setState] = useState<State>("loading");
  const mark = useRef<HTMLElement>(null);
  const url = cited.kind === "text" ? textUrl(cited) : "";

  useEffect(() => {
    let live = true;
    fetch(url, { credentials: "include" })
      .then(async (res) => {
        if (res.status === 404) missing();
        if (!res.ok) throw new Error(String(res.status));
        const body = await res.text();
        if (!live) return;
        // The first line names the file and page, as the header already does.
        setText(body.slice(body.indexOf("\n\n") + 2).trim());
        setState("shown");
      })
      .catch(() => live && setState("failed"));
    return () => {
      live = false;
    };
  }, [url]);

  const found = text && quote ? findQuote(text, quote) : null;
  const at = found?.[0];
  useEffect(() => {
    mark.current?.scrollIntoView({ block: "center" });
  }, [at, text]);
  if (state !== "shown" || text == null) return <Note state={state} />;
  return (
    <>
      {quote && !found && <Note state="unmarked" />}
      <div className="px-4 py-3 text-[0.95rem] leading-relaxed whitespace-pre-wrap text-ink [overflow-wrap:anywhere]">
        {found ? (
          <>
            {text.slice(0, found[0])}
            <mark ref={mark} className="cited">
              {text.slice(found[0], found[1])}
            </mark>
            {text.slice(found[1])}
          </>
        ) : (
          text
        )}
      </div>
    </>
  );
}
