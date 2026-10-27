"use client";

import { useEffect, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { IconArrowUp, IconStop } from "./Icons";

type Props = { busy: boolean; onSend: (text: string) => void; onStop: () => void; autoFocusKey: string };

export function Composer({ busy, onSend, onStop, autoFocusKey }: Props) {
  const [text, setText] = useState("");
  const { t } = useI18n();
  const ref = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    ref.current?.focus();
  }, [autoFocusKey]);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
  }, [text]);

  const submit = () => {
    const value = text.trim();
    if (!value || busy) return;
    onSend(value);
    setText("");
  };

  return (
    <form
      className="mx-auto w-full max-w-3xl px-3 pb-3 sm:px-6 sm:pb-5"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      <div className="flex items-end gap-2 rounded-[12px] border border-line-hi bg-elev p-2 pl-4 focus-within:border-accent">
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
          className="max-h-60 min-h-[2.25rem] flex-1 resize-none bg-transparent py-1.5 leading-relaxed text-ink outline-none placeholder:text-faint focus-visible:outline-none"
        />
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
            disabled={!text.trim()}
            className="grid size-9 shrink-0 place-items-center rounded-[8px] bg-accent text-bg transition active:scale-[0.98] disabled:bg-inset disabled:text-faint"
          >
            <IconArrowUp />
          </button>
        )}
      </div>
      <p className="label mt-2 hidden text-center text-faint sm:block">
        {t.hint}
      </p>
    </form>
  );
}
