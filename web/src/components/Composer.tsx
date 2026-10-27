"use client";

/* eslint-disable @next/next/no-img-element -- local blob previews */
import { useCallback, useEffect, useRef, useState } from "react";
import { ApiError, api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { Models } from "@/lib/models";
import { toJpeg, Unreadable } from "@/lib/photos";
import { useDictation } from "@/lib/speech";
import type { ImageRef } from "@/lib/types";
import { IconArrowUp, IconClose, IconImage, IconMic, IconStop } from "./Icons";
import { ModelPicker } from "./ModelPicker";

const MAX_PHOTOS = 4;

type Photo = { key: number; preview: string; status: "uploading" | "ready" | "failed"; ref?: ImageRef };

type Props = {
  busy: boolean;
  onSend: (text: string, images: ImageRef[]) => void;
  onStop: () => void;
  autoFocusKey: string;
  models: Models;
};

export function Composer({ busy, onSend, onStop, autoFocusKey, models }: Props) {
  const [text, setText] = useState("");
  const [photos, setPhotos] = useState<Photo[]>([]);
  const [note, setNote] = useState<string | null>(null);
  // The model chosen before photos forced a switch, restored if they are all removed.
  const [switchedFrom, setSwitchedFrom] = useState<string | null>(null);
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

  const attach = (files: File[]) => {
    const room = MAX_PHOTOS - photos.length;
    const picked = files.slice(0, Math.max(0, room));
    const notes = files.length > room ? [t.photoLimit] : [];
    const { current, vision } = models;
    if (picked.length && current && !current.vision && vision) {
      setSwitchedFrom(current.key);
      models.choose(vision.key, false);
      notes.push(t.switchedModel(vision.name));
    }
    setNote(notes.join(" ") || null);
    if (!picked.length) return;
    const added = picked.map((file) => ({ key: ++seq.current, preview: URL.createObjectURL(file), status: "uploading" as const }));
    setPhotos((ps) => [...ps, ...added]);
    added.forEach((p, i) => void upload(p.key, picked[i]));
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
  };

  const uploading = photos.some((p) => p.status === "uploading");
  const failed = photos.some((p) => p.status === "failed");
  const ready = photos.flatMap((p) => (p.status === "ready" && p.ref ? [p.ref] : []));
  const sendable = !busy && !uploading && !failed && (!!text.trim() || ready.length > 0);

  const submit = () => {
    if (!sendable) return;
    dictation.stop();
    onSend(text.trim(), ready);
    setText("");
    photos.forEach((p) => URL.revokeObjectURL(p.preview));
    setPhotos([]);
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
        {photos.length > 0 && (
          <ul className="flex gap-2 px-2 pt-1 pb-2">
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
            accept="image/*"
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
            disabled={photos.length >= MAX_PHOTOS}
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
          {models.current && (
            <ModelPicker
              models={models.list}
              current={models.current}
              needsVision={photos.length > 0}
              onPick={(key) => {
                models.choose(key);
                setSwitchedFrom(null);
              }}
            />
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
