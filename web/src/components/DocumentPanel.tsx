"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { ApiError, api } from "@/lib/api";
import { changed, diff, type Piece } from "@/lib/diff";
import { DOCX_TYPE, docxFromMarkdown, filename, sourcesHeading } from "@/lib/docx";
import { useI18n } from "@/lib/i18n";
import { markdownFile, normaliseMath } from "@/lib/markdown";
import { locate } from "@/lib/pick";
import { OPENS_IN, type DocMode } from "@/lib/docMode";
import type { ChatDocument } from "@/lib/types";
import { HintButton, HintText } from "./Hint";
import { IconAddSquare, IconClose, IconDownload } from "./Icons";
import { Markdown } from "./Markdown";
import { pageOf, print, savePdf } from "./SaveAsPdf";
import { download } from "./SaveAsWord";

const SAVE_AFTER_MS = 1500;

type Selection = { start: number; end: number };
type Status = "saved" | "saving" | "unsaved" | "failed";

const words = (text: string) => text.split(/\s+/).filter(Boolean).length;

type Props = {
  doc: ChatDocument;
  onClose: () => void;
  // The chat's project, which a selection can be cited from and the document kept in.
  project?: string | null;
  // Goes up each time dancho writes into this document from the chat.
  revision?: number;
};

// A reply opened as a document beside the chat: edited by hand, with any
// selected passage rewritten by dancho. Every change is a version.
export function DocumentPanel({ doc: opened, onClose, project, revision = 0 }: Props) {
  const { t, lang } = useI18n();
  const [doc, setDoc] = useState(opened);
  const [text, setText] = useState(opened.markdown);
  const [title, setTitle] = useState(opened.title);
  const [mode, setMode] = useState<DocMode>(OPENS_IN);
  const [keepHint, setKeepHint] = useState(false);
  const [status, setStatus] = useState<Status>("saved");
  const [note, setNote] = useState<string | null>(null);
  const [selection, setSelection] = useState<Selection | null>(null);
  const [instruction, setInstruction] = useState("");
  const [revising, setRevising] = useState(false);
  const [history, setHistory] = useState(false);
  const [viewing, setViewing] = useState<{ id: number; markdown: string } | null>(null);
  const [comparing, setComparing] = useState<{ id: number; pieces: Piece[] } | null>(null);
  const [kept, setKept] = useState<"idle" | "saving" | "saved">("idle");
  const editor = useRef<HTMLTextAreaElement>(null);
  const preview = useRef<HTMLDivElement>(null);
  const changes = useRef<HTMLDivElement>(null);
  // What the server holds, so a save sends only a real change, on the newest version.
  const saved = useRef({ markdown: opened.markdown, version: opened.version, title: opened.title });

  const take = useCallback((next: ChatDocument) => {
    saved.current = { markdown: next.markdown, version: next.version, title: next.title };
    setDoc(next);
  }, []);

  const save = useCallback(async (): Promise<boolean> => {
    const markdown = editor.current?.value ?? text;
    const titleNow = title.trim();
    if (markdown === saved.current.markdown && (titleNow === saved.current.title || !titleNow)) return true;
    setStatus("saving");
    try {
      take(await api.documents.save(doc.id, markdown, saved.current.version, titleNow || undefined));
      setStatus("saved");
      return true;
    } catch (e) {
      if (e instanceof ApiError && e.code === "changed") {
        const fresh = await api.documents.get(doc.id);
        take(fresh);
        setText(fresh.markdown);
        setNote(t.docChanged);
        setStatus("saved");
      } else setStatus("failed");
      return false;
    }
  }, [doc.id, take, text, title, t.docChanged]);

  useEffect(() => {
    if (status !== "unsaved") return;
    const timer = window.setTimeout(() => void save(), SAVE_AFTER_MS);
    return () => window.clearTimeout(timer);
  }, [status, text, save]);

  // dancho wrote into it from the chat: the newest version is shown, unless the
  // person has typed since, whose save will then be told it changed.
  const typed = useRef(false);
  useEffect(() => {
    typed.current = status === "unsaved" || status === "saving";
  }, [status]);
  useEffect(() => {
    if (!revision) return;
    let live = true;
    api.documents.get(opened.id).then(
      (fresh) => {
        if (!live || typed.current) return;
        take(fresh);
        setText(fresh.markdown);
        setTitle(fresh.title);
        setSelection(null);
        setMode(OPENS_IN);
      },
      () => {},
    );
    return () => {
      live = false;
    };
  }, [revision, opened.id, take]);

  const readSelection = () => {
    const el = editor.current;
    if (!el) return;
    setSelection(el.selectionEnd > el.selectionStart ? { start: el.selectionStart, end: el.selectionEnd } : null);
  };

  // A selection in the preview is found in the Markdown by the blocks it spans.
  const readPreviewSelection = () => {
    const picked = window.getSelection();
    const box = preview.current;
    if (!picked || picked.isCollapsed || !box || viewing || comparing) return setSelection(null);
    const block = (node: Node | null) => {
      const el = node instanceof Element ? node : node?.parentElement;
      const found = el?.closest<HTMLElement>("[data-start]");
      return found && box.contains(found) ? found : null;
    };
    const range = picked.getRangeAt(0);
    const first = block(range.startContainer);
    const last = block(range.endContainer);
    if (!first || !last) return setSelection(null);
    const source = normaliseMath(text);
    const slice = (el: HTMLElement) => source.slice(Number(el.dataset.start), Number(el.dataset.end));
    const found = locate(text, { first: slice(first), last: slice(last), near: Number(first.dataset.start) }, picked.toString());
    setSelection(found && found.end > found.start ? found : null);
    if (!found) setNote(t.docPickInEditor);
  };

  const revise = async (asked: string, cite = false) => {
    if (!selection || !asked.trim()) return;
    if (!(await save())) return;
    const before = saved.current.markdown;
    const picked = before.slice(selection.start, selection.end);
    setRevising(true);
    setNote(null);
    try {
      const next = await api.documents.revise(doc.id, { start: selection.start, selection: picked, instruction: asked.trim(), base: saved.current.version, cite, lang });
      take(next);
      setText(next.markdown);
      setInstruction("");
      // The rewritten passage stays selected, to be asked about again.
      const end = selection.end + (next.markdown.length - before.length);
      const el = editor.current;
      setSelection({ start: selection.start, end });
      if (el)
        requestAnimationFrame(() => {
          el.focus();
          el.setSelectionRange(selection.start, end);
        });
    } catch (e) {
      const code = e instanceof ApiError ? e.code : undefined;
      setNote(code === "changed" ? t.docChanged : code === "no_passages" ? t.docNoPassages : t.docReviseFailed);
    } finally {
      setRevising(false);
    }
  };

  const view = async (id: number) => {
    setComparing(null);
    if (id === doc.version) return setViewing(null);
    try {
      setViewing({ id, markdown: (await api.documents.version(doc.id, id)).markdown });
    } catch {
      setNote(t.docFailed);
    }
  };

  // What one version changed from the one before it.
  const compare = async (id: number) => {
    const at = doc.versions.findIndex((v) => v.id === id);
    if (at < 1) return;
    try {
      const [was, now] = await Promise.all([
        api.documents.version(doc.id, doc.versions[at - 1].id),
        id === doc.version ? Promise.resolve({ markdown: saved.current.markdown }) : api.documents.version(doc.id, id),
      ]);
      setViewing(null);
      setComparing({ id, pieces: diff(was.markdown, now.markdown) });
      requestAnimationFrame(() => changes.current?.querySelector("ins, del")?.scrollIntoView({ block: "center" }));
    } catch {
      setNote(t.docFailed);
    }
  };

  const restore = async (id: number) => {
    try {
      const next = await api.documents.restore(doc.id, id);
      take(next);
      setText(next.markdown);
      setViewing(null);
    } catch {
      setNote(t.docFailed);
    }
  };

  const keep = async () => {
    if (!project || !(await save())) return;
    setKept("saving");
    try {
      await api.documents.keep(doc.id);
      setKept("saved");
    } catch (e) {
      setKept("idle");
      setNote((e instanceof ApiError && e.code && t.projectFileErrors[e.code]) || (e as Error).message);
    }
  };

  const shown = viewing?.markdown ?? text;
  const name = title.trim() || doc.title;
  const exportWord = () => download(new Blob([docxFromMarkdown(shown, doc.sources) as BlobPart], { type: DOCX_TYPE }), filename(name, "docx"));
  const exportMarkdown = () =>
    download(new Blob([markdownFile(shown, doc.sources)], { type: "text/markdown;charset=utf-8" }), filename(name, "md"));
  const exportPdf = async () => {
    if (await savePdf(shown, doc.sources, name)) return;
    // The preview is what prints, so it is drawn first if the editor was showing.
    setComparing(null);
    setMode("preview");
    requestAnimationFrame(() => {
      const html = preview.current?.querySelector(".md")?.innerHTML;
      if (html) print(pageOf(html, doc.sources, lang, sourcesHeading(shown)));
    });
  };

  const tab = (active: boolean) => `rounded-[4px] px-2 py-0.5 text-xs transition-colors ${active ? "bg-inset text-ink" : "text-muted hover:text-ink"}`;
  const exportButton = "label inline-flex items-center gap-1 text-faint transition-colors hover:text-ink disabled:hover:text-faint";
  const chip = "rounded-full border border-line-hi px-2.5 py-1 text-xs text-ink transition hover:border-accent hover:text-accent disabled:text-faint";
  const statusText = status === "saving" ? t.docSaving : status === "failed" ? t.docNotSaved : status === "unsaved" ? "" : t.docSaved;
  const editing = mode === "edit" && !viewing && !comparing;
  const asking = !viewing && !comparing;
  const counted = comparing && changed(comparing.pieces);

  return (
    <aside
      aria-label={t.document}
      className="fixed inset-0 z-40 flex flex-col bg-bg lg:static lg:z-auto lg:w-[min(46rem,50%)] lg:shrink-0 lg:border-l lg:border-line"
    >
      <header className="flex h-14 shrink-0 items-center gap-2 border-b border-line px-3">
        <input
          value={title}
          maxLength={200}
          aria-label={t.docTitle}
          onChange={(e) => setTitle(e.target.value)}
          onBlur={() => void save()}
          className="min-w-0 flex-1 truncate rounded-[6px] border border-transparent bg-transparent px-2 py-1 text-[0.95rem] font-medium text-ink outline-none hover:border-line focus:border-accent"
        />
        <span className="label hidden text-faint sm:inline" role="status">
          {statusText}
        </span>
        <button type="button" onClick={onClose} aria-label={t.docClose} title={t.docClose} className="grid size-9 place-items-center rounded-[6px] text-muted hover:text-ink">
          <IconClose />
        </button>
      </header>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line px-4 py-2">
        <div role="radiogroup" aria-label={t.document} className="flex rounded-[6px] border border-line-hi p-0.5">
          <button
            type="button"
            role="radio"
            aria-checked={editing}
            disabled={!!viewing}
            onClick={() => {
              setComparing(null);
              setSelection(null);
              setMode("edit");
            }}
            className={tab(editing)}
          >
            {t.docEdit}
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={!editing && !comparing}
            onClick={() => {
              setComparing(null);
              setSelection(null);
              setMode("preview");
            }}
            className={tab(!editing && !comparing)}
          >
            {t.docPreview}
          </button>
        </div>
        <button type="button" onClick={() => setHistory((h) => !h)} aria-expanded={history} className={tab(history)}>
          {t.docHistory} {doc.versions.length}
        </button>
        <span className="label text-faint">{t.docWords(words(shown))}</span>
        <span className="mr-auto" />
        <button type="button" onClick={exportWord} className={exportButton}>
          <IconDownload width={13} height={13} /> Word
        </button>
        <button type="button" onClick={exportMarkdown} className={exportButton}>
          <IconDownload width={13} height={13} /> Markdown
        </button>
        <button type="button" onClick={() => void exportPdf()} className={exportButton}>
          <IconDownload width={13} height={13} /> PDF
        </button>
        {project && (
          <span className="inline-flex items-center gap-0.5">
            <button type="button" onClick={() => void keep()} disabled={kept !== "idle"} title={t.docKeepHint} className={exportButton}>
              <IconAddSquare width={13} height={13} /> {kept === "saved" ? t.savedToProject : t.saveToProject}
            </button>
            <HintButton hint={t.docKeepHint} open={keepHint} onToggle={() => setKeepHint(!keepHint)} />
          </span>
        )}
        {project && keepHint && <HintText text={t.docKeepHint} className="basis-full" />}
      </div>
      {history && (
        <ol className="max-h-48 shrink-0 overflow-y-auto border-b border-line px-4 py-2 text-sm">
          {[...doc.versions].reverse().map((v, i) => (
            <li key={v.id} className="flex items-center gap-1">
              <button
                type="button"
                onClick={() => void view(v.id)}
                className={`flex min-w-0 flex-1 items-baseline gap-3 rounded-[6px] px-2 py-1 text-left hover:bg-inset ${(viewing?.id ?? (comparing ? -1 : doc.version)) === v.id ? "bg-inset" : ""}`}
              >
                <span className="label w-6 shrink-0 text-faint">{doc.versions.length - i}</span>
                <span className="shrink-0 text-ink">{t.docVersionBy(v.author)}</span>
                <span className="min-w-0 flex-1 truncate text-muted">{v.note.startsWith("restored ") ? t.docRestored(versionNumber(doc, Number(v.note.slice(9)))) : v.note}</span>
                <span className="label shrink-0 text-faint">{new Date(v.created_at).toLocaleTimeString(lang === "bg" ? "bg-BG" : "en-GB", { hour: "2-digit", minute: "2-digit" })}</span>
              </button>
              {i < doc.versions.length - 1 && (
                <button type="button" onClick={() => void compare(v.id)} className={`label shrink-0 rounded-[6px] px-2 py-1 hover:text-ink ${comparing?.id === v.id ? "bg-inset text-ink" : "text-faint"}`}>
                  {t.docChanges}
                </button>
              )}
            </li>
          ))}
        </ol>
      )}
      {viewing && (
        <div className="flex shrink-0 flex-wrap items-center gap-3 border-b border-line bg-wash-blue px-4 py-2 text-sm">
          <span className="text-ink">{t.docViewing(versionNumber(doc, viewing.id))}</span>
          <button type="button" onClick={() => void restore(viewing.id)} className={chip}>
            {t.docRestore}
          </button>
          <button type="button" onClick={() => void compare(viewing.id)} className="label text-muted hover:text-ink">
            {t.docChanges}
          </button>
          <button type="button" onClick={() => setViewing(null)} className="label text-muted hover:text-ink">
            {t.docBack}
          </button>
        </div>
      )}
      {comparing && counted && (
        <div className="flex shrink-0 flex-wrap items-center gap-3 border-b border-line bg-wash-blue px-4 py-2 text-sm">
          <span className="text-ink">{t.docComparing(versionNumber(doc, comparing.id), counted.added, counted.removed)}</span>
          <button type="button" onClick={() => setComparing(null)} className="label text-muted hover:text-ink">
            {t.docBack}
          </button>
        </div>
      )}
      {note && (
        <p role="alert" className="flex shrink-0 items-center gap-3 border-b border-line bg-wash-rust px-4 py-2 text-sm">
          <span className="min-w-0 flex-1 text-ink">{note}</span>
          <button type="button" onClick={() => setNote(null)} className="label text-muted hover:text-ink">
            {t.dismiss}
          </button>
        </p>
      )}
      {comparing ? (
        <div ref={changes} className="min-h-0 flex-1 overflow-y-auto px-5 py-4 font-mono text-[0.85rem] leading-relaxed whitespace-pre-wrap text-muted">
          {comparing.pieces.map((p, i) =>
            p.kind === "added" ? (
              <ins key={i} className="bg-wash-green text-ink no-underline">
                {p.text}
              </ins>
            ) : p.kind === "removed" ? (
              <del key={i} className="bg-wash-rust text-ink">
                {p.text}
              </del>
            ) : (
              <span key={i}>{p.text}</span>
            ),
          )}
        </div>
      ) : editing ? (
        <textarea
          ref={editor}
          value={text}
          readOnly={revising}
          aria-label={t.document}
          spellCheck
          onChange={(e) => {
            setText(e.target.value);
            setStatus("unsaved");
          }}
          onSelect={readSelection}
          onMouseUp={readSelection}
          onKeyUp={readSelection}
          onBlur={() => void save()}
          className="min-h-0 flex-1 resize-none bg-bg px-5 py-4 font-mono text-[0.85rem] leading-relaxed text-ink outline-none"
        />
      ) : (
        <div ref={preview} onMouseUp={readPreviewSelection} onKeyUp={readPreviewSelection} onTouchEnd={() => window.setTimeout(readPreviewSelection, 0)} className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
          <Markdown text={shown} positions={!viewing} />
        </div>
      )}
      {asking && (
        <div className="shrink-0 border-t border-line px-4 py-3">
          {revising ? (
            <p className="label text-muted" role="status">
              <span className="pulse mr-2 inline-block size-2 rounded-full bg-accent" />
              {t.docRevising}
            </p>
          ) : selection ? (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                void revise(instruction);
              }}
              className="flex flex-col gap-2"
            >
              <p className="label text-faint">{t.docSelected(selection.end - selection.start)}</p>
              <div className="flex flex-wrap gap-1.5">
                {t.docQuick.map((q) => (
                  <button key={q} type="button" onMouseDown={(e) => e.preventDefault()} onClick={() => void revise(q)} className={chip}>
                    {q}
                  </button>
                ))}
                {project && (
                  <button type="button" onMouseDown={(e) => e.preventDefault()} onClick={() => void revise(t.docCite, true)} className={chip}>
                    {t.docCite}
                  </button>
                )}
              </div>
              <div className="flex gap-2">
                <input
                  value={instruction}
                  onChange={(e) => setInstruction(e.target.value)}
                  placeholder={t.docAskPlaceholder}
                  maxLength={2000}
                  className="min-w-0 flex-1 rounded-[8px] border border-line-hi bg-bg px-3 py-1.5 text-sm text-ink outline-none placeholder:text-faint focus:border-accent"
                />
                <button type="submit" disabled={!instruction.trim()} className="rounded-[6px] border border-line-hi px-3 py-1.5 text-sm text-ink transition hover:border-accent hover:text-accent disabled:text-faint">
                  {t.docAsk}
                </button>
              </div>
            </form>
          ) : (
            <p className="label text-faint">{t.docSelectHint}</p>
          )}
        </div>
      )}
    </aside>
  );
}

// Versions are shown counted from 1, not by their ids.
function versionNumber(doc: ChatDocument, id: number): number {
  const at = doc.versions.findIndex((v) => v.id === id);
  return at < 0 ? id : at + 1;
}
