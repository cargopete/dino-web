"use client";

import { useEffect, useRef, useState } from "react";
import { ApiError, api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { IconClose } from "./Icons";

const LIMIT = 2000;

type Props = { memory: string | null; onChange: (memory: string) => void; onClose: () => void };

export function MemoryPanel({ memory, onChange, onClose }: Props) {
  const { t } = useI18n();
  const dialog = useRef<HTMLDialogElement>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  // Null until edited, so a note dancho changes mid-chat shows through untouched.
  const [draft, setDraft] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [saving, setSaving] = useState(false);
  const value = draft ?? memory ?? "";
  const loading = memory === null && !failed;

  useEffect(() => {
    const d = dialog.current;
    if (d && !d.open) d.showModal();
    area.current?.focus();
    api.memory().then(
      (r) => onChange(r.memory),
      () => setFailed(true),
    );
  }, [onChange]);

  const put = async (next: string) => {
    setSaving(true);
    setNote(null);
    try {
      const r = await api.setMemory(next);
      onChange(r.memory);
      setDraft(null);
      setFailed(false);
      setNote(t.saved);
    } catch (e) {
      setNote(e instanceof ApiError && e.code === "too_long" ? t.memoryTooLong : t.notSaved);
    } finally {
      setSaving(false);
    }
  };

  const button = "rounded-[6px] border border-line-hi px-3 py-1.5 text-sm text-ink transition hover:border-accent hover:text-accent disabled:border-line disabled:text-faint disabled:hover:border-line";

  return (
    <dialog
      ref={dialog}
      onClose={onClose}
      onClick={(e) => e.target === dialog.current && dialog.current?.close()}
      aria-labelledby="memory-title"
      className="m-auto w-[calc(100%-2rem)] max-w-lg rounded-[12px] border border-line-hi bg-elev p-0 text-ink shadow-lg shadow-black/20 backdrop:bg-bg/70"
    >
      <form
        className="flex flex-col gap-3 p-4 sm:p-5"
        onSubmit={(e) => {
          e.preventDefault();
          void put(value);
        }}
      >
        <div className="flex items-center justify-between gap-3">
          <h2 id="memory-title" className="kicker">
            {t.memory}
          </h2>
          <button
            type="button"
            onClick={() => dialog.current?.close()}
            aria-label={t.close}
            className="-mr-1.5 grid size-8 place-items-center rounded-[6px] text-muted hover:bg-inset hover:text-ink"
          >
            <IconClose width={16} height={16} />
          </button>
        </div>
        <p className="text-sm text-muted">{t.memoryLead}</p>
        <textarea
          ref={area}
          value={value}
          readOnly={loading}
          aria-busy={loading}
          aria-label={t.memory}
          aria-describedby="memory-count"
          maxLength={LIMIT}
          rows={8}
          placeholder={loading ? "" : t.memoryEmpty}
          onChange={(e) => {
            setDraft(e.target.value);
            setNote(null);
          }}
          className="min-h-40 w-full resize-y rounded-[8px] border border-line-hi bg-bg px-3 py-2 text-sm leading-relaxed text-ink outline-none placeholder:text-faint focus:border-accent focus-visible:outline-none"
        />
        <div className="flex flex-wrap items-center gap-2">
          <span id="memory-count" className={`label mr-auto ${value.length >= LIMIT ? "text-rust" : "text-faint"}`}>
            {t.memoryCount(value.length)}
          </span>
          {(note || failed) && (
            <span role="status" className="label text-faint">
              {note ?? t.memoryLoadFailed}
            </span>
          )}
          <button type="button" onClick={() => void put("")} disabled={saving || loading || (!value && !memory)} className={button}>
            {t.clear}
          </button>
          <button type="submit" disabled={saving || loading || draft === null} className={button}>
            {t.save}
          </button>
        </div>
      </form>
    </dialog>
  );
}
