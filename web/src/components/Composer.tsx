"use client";

/* eslint-disable @next/next/no-img-element -- local blob previews */
import { useCallback, useEffect, useRef, useState } from "react";
import { ApiError, api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { Models } from "@/lib/models";
import { kindOf, MAX_FILE_BYTES, type FileKind } from "@/lib/files";
import { toJpeg, Unreadable } from "@/lib/photos";
import { useDictation } from "@/lib/speech";
import type { FileRef, ImageRef } from "@/lib/types";
import { IconArrowUp, IconClose, IconImage, IconMic, IconStop } from "./Icons";
import { Badge } from "./Images";
import { ModelPicker } from "./ModelPicker";

const MAX_PHOTOS = 4;
const MAX_FILES = 3;
const ACCEPT = "image/*,.pdf,.docx,application/pdf,application/vnd.openxmlformats-officedocument.wordprocessingml.document";

type Status = "uploading" | "ready" | "failed";
type Photo = { key: number; preview: string; status: Status; ref?: ImageRef };
type Doc = { key: number; name: string; kind: FileKind; status: Status; ref?: FileRef };

type Props = {
  busy: boolean;
  onSend: (text: string, images: ImageRef[], files: FileRef[]) => void;
  onCompare: (text: string, pair: [string, string], images: ImageRef[], files: FileRef[]) => void;
  onStop: () => void;
  autoFocusKey: string;
  models: Models;
};

export function Composer({ busy, onSend, onCompare, onStop, autoFocusKey, models }: Props) {
  const [text, setText] = useState("");
  const [photos, setPhotos] = useState<Photo[]>([]);
  const [docs, setDocs] = useState<Doc[]>([]);
  const [note, setNote] = useState<string | null>(null);
  // The model chosen before photos forced a switch, restored if they are all removed.
  const [switchedFrom, setSwitchedFrom] = useState<string | null>(null);
  const [switchedSecondFrom, setSwitchedSecondFrom] = useState<string | null>(null);
  // Per question: it turns itself off after sending.
  const [comparing, setComparing] = useState(false);
  const { t, lang } = useI18n();
  const ref = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const seq = useRef(0);
  const live = useRef(photos);
  const dictation = useDictation(lang, setText, useCallback(() => setNote(t.micDenied), [t]));

  useEffect(() => {
    ref.current?.focus();
  }, [autoFocusKey]);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
  }, [text]);

  useEffect(() => {
    live.current = photos;
  }, [photos]);
  useEffect(() => () => live.current.forEach((p) => URL.revokeObjectURL(p.preview)), []);

  const patch = (key: number, next: Partial<Photo>) =>
    setPhotos((ps) => ps.map((p) => (p.key === key ? { ...p, ...next } : p)));

  const upload = async (key: number, file: File) => {
    try {
      const up = await api.upload(await toJpeg(file));
      patch(key, { status: "ready", ref: { id: up.id, url: up.url } });
    } catch (e) {
      patch(key, { status: "failed" });
      setNote(e instanceof Unreadable ? t.unreadable : e instanceof ApiError && e.status === 413 ? t.photoTooBig : t.uploadFailed);
    }
  };

  const patchDoc = (key: number, next: Partial<Doc>) =>
    setDocs((ds) => ds.map((d) => (d.key === key ? { ...d, ...next } : d)));

  const uploadDoc = async (key: number, file: File) => {
    try {
      patchDoc(key, { status: "ready", ref: await api.uploadFile(file) });
    } catch (e) {
      patchDoc(key, { status: "failed" });
      const status = e instanceof ApiError ? e.status : 0;
      setNote(status === 415 ? t.notSupported : status === 413 ? t.fileTooBig : t.fileUploadFailed);
    }
  };

  const attach = (chosen: File[]) => {
    const images = chosen.filter((f) => f.type.startsWith("image/"));
    const others = chosen.filter((f) => !f.type.startsWith("image/"));
    const notes = attachDocs(others);
    const room = MAX_PHOTOS - photos.length;
    const picked = images.slice(0, Math.max(0, room));
    if (images.length > room) notes.push(t.photoLimit);
    if (picked.length) notes.push(...seeing(comparing));
    setNote(notes.join(" ") || null);
    if (!picked.length) return;
    const added = picked.map((file) => ({ key: ++seq.current, preview: URL.createObjectURL(file), status: "uploading" as const }));
    setPhotos((ps) => [...ps, ...added]);
    added.forEach((p, i) => void upload(p.key, picked[i]));
  };

  // Photos need a model that sees them, and in a comparison both models must.
  const seeing = (compare: boolean): string[] => {
    const notes: string[] = [];
    const { list, current, vision, second } = models;
    let first = current;
    if (current && !current.vision && vision) {
      setSwitchedFrom(current.key);
      models.choose(vision.key, false);
      notes.push(t.switchedModel(vision.name));
      first = vision;
    }
    if (compare && second && (!second.vision || second.key === first?.key)) {
      const other = list.find((m) => m.vision && m.key !== first?.key);
      if (other) {
        setSwitchedSecondFrom(second.key);
        models.chooseSecond(other.key, false);
        notes.push(t.switchedModel(other.name));
      } else notes.push(t.compareNoVision);
    }
    return notes;
  };

  // Documents go up as they are: no resizing, and any model can read them.
  const attachDocs = (chosen: File[]): string[] => {
    const notes: string[] = [];
    const typed = chosen.flatMap((file) => {
      const kind = kindOf(file.type, file.name);
      if (kind !== "PDF" && kind !== "DOCX") {
        notes.push(t.notSupported);
        return [];
      }
      if (file.size > MAX_FILE_BYTES) {
        notes.push(t.fileTooBig);
        return [];
      }
      return [{ file, kind }];
    });
    const room = Math.max(0, MAX_FILES - docs.length);
    if (typed.length > room) notes.push(t.fileLimit);
    const picked = typed.slice(0, room);
    const added = picked.map(({ file, kind }) => ({ key: ++seq.current, name: file.name, kind, status: "uploading" as const }));
    setDocs((ds) => [...ds, ...added]);
    added.forEach((d, i) => void uploadDoc(d.key, picked[i].file));
    return [...new Set(notes)];
  };

  const removeDoc = (key: number) => {
    setDocs((ds) => ds.filter((d) => d.key !== key));
    setNote(null);
  };

  const remove = (key: number) => {
    const gone = photos.find((p) => p.key === key);
    if (gone) URL.revokeObjectURL(gone.preview);
    const rest = photos.filter((p) => p.key !== key);
    setPhotos(rest);
    setNote(null);
    if (!rest.length && switchedFrom) {
      models.choose(switchedFrom, false);
      setSwitchedFrom(null);
    }
    if (!rest.length && switchedSecondFrom) {
      models.chooseSecond(switchedSecondFrom, false);
      setSwitchedSecondFrom(null);
    }
  };

  const all = [...photos, ...docs];
  const uploading = all.some((p) => p.status === "uploading");
  const failed = all.some((p) => p.status === "failed");
  const ready = photos.flatMap((p) => (p.status === "ready" && p.ref ? [p.ref] : []));
  const readyDocs = docs.flatMap((d) => (d.status === "ready" && d.ref ? [d.ref] : []));
  const { current, second } = models;
  const pair = comparing && current && second ? ([current.key, second.key] as [string, string]) : null;
  const unseen = !!pair && photos.length > 0 && !(current?.vision && second?.vision);
  const sendable = !busy && !uploading && !failed && !unseen && (!!text.trim() || ready.length > 0 || readyDocs.length > 0);

  const submit = () => {
    if (!sendable) return;
    dictation.stop();
    if (pair) onCompare(text.trim(), pair, ready, readyDocs);
    else onSend(text.trim(), ready, readyDocs);
    setComparing(false);
    setSwitchedSecondFrom(null);
    setText("");
    photos.forEach((p) => URL.revokeObjectURL(p.preview));
    setPhotos([]);
    setDocs([]);
    setNote(null);
    setSwitchedFrom(null);
  };

  const tool = "grid size-8 shrink-0 place-items-center rounded-[6px] text-muted transition-colors hover:bg-inset hover:text-ink disabled:text-faint disabled:hover:bg-transparent";

  return (
    <form
      className="mx-auto w-full max-w-3xl px-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] sm:px-6 sm:pb-5"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      <div className="rounded-[12px] border border-line-hi bg-elev p-2 focus-within:border-accent">
        {all.length > 0 && (
          <ul className="flex flex-wrap items-center gap-2 px-2 pt-1 pb-2">
            {photos.map((p, i) => (
              <li key={p.key} className="relative">
                <img
                  src={p.preview}
                  alt={t.photo(i + 1)}
                  className={`size-16 rounded-[8px] border object-cover ${p.status === "failed" ? "border-rust opacity-50" : "border-line"} ${p.status === "uploading" ? "opacity-60" : ""}`}
                />
                {p.status === "uploading" && (
                  <span className="absolute inset-0 grid place-items-center" role="status" aria-label={t.uploading}>
                    <span className="pulse size-2 rounded-full bg-rust" />
                  </span>
                )}
                <button
                  type="button"
                  onClick={() => remove(p.key)}
                  aria-label={t.removePhoto}
                  className="absolute -top-1.5 -right-1.5 grid size-5 place-items-center rounded-full border border-line-hi bg-elev text-muted hover:text-ink"
                >
                  <IconClose width={12} height={12} />
                </button>
              </li>
            ))}
            {docs.map((d) => (
              <li
                key={d.key}
                title={d.name}
                className={`flex h-10 max-w-[14rem] min-w-0 items-center gap-2 rounded-[8px] border bg-bg py-1 pr-1 pl-1.5 ${
                  d.status === "failed" ? "border-rust" : "border-line"
                }`}
              >
                <span className={d.status === "ready" ? "" : "opacity-50"}>
                  <Badge kind={d.kind} small />
                </span>
                <span className={`min-w-0 flex-1 truncate text-sm ${d.status === "failed" ? "text-rust" : "text-ink"}`}>{d.name}</span>
                {d.status === "uploading" && (
                  <span role="status" aria-label={t.uploading} className="pulse size-2 shrink-0 rounded-full bg-rust" />
                )}
                <button
                  type="button"
                  onClick={() => removeDoc(d.key)}
                  aria-label={`${t.removeFile}: ${d.name}`}
                  className="grid size-6 shrink-0 place-items-center rounded-full text-muted hover:bg-inset hover:text-ink"
                >
                  <IconClose width={12} height={12} />
                </button>
              </li>
            ))}
          </ul>
        )}
        <label htmlFor="composer" className="sr-only">
          {t.message}
        </label>
        <textarea
          id="composer"
          ref={ref}
          rows={1}
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              submit();
            }
          }}
          placeholder={t.placeholder}
          className="block max-h-60 min-h-[2.25rem] w-full resize-none bg-transparent px-2 py-1.5 leading-relaxed text-ink outline-none placeholder:text-faint focus-visible:outline-none"
        />
        <div className="mt-1 flex items-center gap-1">
          <input
            ref={picker}
            type="file"
            accept={ACCEPT}
            multiple
            hidden
            onChange={(e) => {
              attach([...(e.target.files ?? [])]);
              e.target.value = "";
            }}
          />
          <button
            type="button"
            onClick={() => picker.current?.click()}
            disabled={photos.length >= MAX_PHOTOS && docs.length >= MAX_FILES}
            aria-label={t.attach}
            title={t.attach}
            className={tool}
          >
            <IconImage />
          </button>
          {dictation.supported && (
            <button
              type="button"
              onClick={() => dictation.toggle(text)}
              aria-label={dictation.listening ? t.stopDictating : t.dictate}
              aria-pressed={dictation.listening}
              title={dictation.listening ? t.stopDictating : t.dictate}
              className={`${tool} ${dictation.listening ? "bg-wash-rust text-rust hover:bg-wash-rust hover:text-rust" : ""}`}
            >
              <IconMic className={dictation.listening ? "pulse" : undefined} />
            </button>
          )}
          {current && (
            <ModelPicker
              models={models.list}
              current={current}
              needsVision={photos.length > 0}
              onPick={(key) => {
                models.choose(key);
                setSwitchedFrom(null);
              }}
            />
          )}
          {current && second && (
            <button
              type="button"
              aria-pressed={comparing}
              onClick={() => {
                const on = !comparing;
                setComparing(on);
                if (on && photos.length) setNote(seeing(true).join(" ") || null);
              }}
              className={`label h-8 shrink-0 rounded-[6px] px-2 transition-colors hover:bg-inset ${comparing ? "text-accent" : "text-faint hover:text-ink"}`}
            >
              {t.compare}
            </button>
          )}
          {pair && second && (
            <>
              <span className="label hidden shrink-0 text-faint sm:inline">{t.versus}</span>
              <ModelPicker
                models={models.others}
                current={second}
                needsVision={photos.length > 0}
                label={t.secondModel}
                alignEnd
                onPick={(key) => {
                  models.chooseSecond(key);
                  setSwitchedSecondFrom(null);
                }}
              />
            </>
          )}
          <span className="flex-1" />
          {busy ? (
            <button
              type="button"
              onClick={onStop}
              aria-label={t.stop}
              className="grid size-9 shrink-0 place-items-center rounded-[8px] border border-line-hi bg-inset text-ink transition hover:border-rust hover:text-rust active:scale-[0.98]"
            >
              <IconStop />
            </button>
          ) : (
            <button
              type="submit"
              aria-label={t.send}
              disabled={!sendable}
              className="grid size-9 shrink-0 place-items-center rounded-[8px] bg-accent text-bg transition active:scale-[0.98] disabled:bg-inset disabled:text-faint"
            >
              <IconArrowUp />
            </button>
          )}
        </div>
      </div>
      {pair && (
        <p className="mt-2 px-1 text-center text-[0.8rem] text-muted">
          {t.compareHint}
        </p>
      )}
      {note && (
        <p role="status" className="mt-2 px-1 text-center text-[0.8rem] text-muted">
          {note}
        </p>
      )}
      <p className="label mt-2 hidden text-center text-faint sm:block">
        {t.hint}
      </p>
    </form>
  );
}
