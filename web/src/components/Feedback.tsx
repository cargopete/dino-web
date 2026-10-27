"use client";

import { useState } from "react";
import { api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { Feedback as Stored, Rating } from "@/lib/types";
import { IconThumbDown, IconThumbUp } from "./Icons";

// `ask` puts the question in words on the latest answer, where a rating is most likely.
export function Feedback({ messageId, initial, ask }: { messageId: string; initial: Stored | null; ask?: boolean }) {
  const { t } = useI18n();
  const [rating, setRating] = useState<Rating | null>(initial?.rating ?? null);
  const [asking, setAsking] = useState(false);
  const [comment, setComment] = useState(initial?.comment ?? "");
  const [note, setNote] = useState<string | null>(null);

  const save = async (next: Rating, text?: string) => {
    const prev = rating;
    setRating(next);
    setNote(null);
    try {
      await api.feedback(messageId, next, text?.trim());
      if (text !== undefined) setNote(t.thanks);
      return true;
    } catch {
      setRating(prev);
      setNote(t.feedbackFailed);
      return false;
    }
  };

  const button = (value: Rating) => {
    const on = rating === value;
    const Glyph = value === 1 ? IconThumbUp : IconThumbDown;
    return (
      <button
        type="button"
        aria-label={value === 1 ? t.goodAnswer : t.badAnswer}
        title={value === 1 ? t.goodAnswer : t.badAnswer}
        aria-pressed={on}
        onClick={() => {
          setAsking(value === -1);
          // Posting replaces, so a repeat click would drop a saved comment.
          if (!on) void save(value);
        }}
        className={`grid size-10 place-items-center rounded-[6px] transition-colors ${on ? "text-accent" : "text-muted hover:text-ink"}`}
      >
        <Glyph width={19} height={19} fill={on ? "currentColor" : "none"} fillOpacity={0.25} />
      </button>
    );
  };

  return (
    <div className="mt-3 flex flex-col gap-2">
      <div className="-ml-2.5 flex items-center gap-0.5">
        {ask && rating === null && <span className="label mr-1 ml-2.5 text-muted">{t.wasHelpful}</span>}
        {button(1)}
        {button(-1)}
        {note && <span className="label ml-2 text-faint">{note}</span>}
      </div>
      {asking && (
        <form
          className="flex max-w-md gap-2"
          onSubmit={async (e) => {
            e.preventDefault();
            if (await save(-1, comment)) setAsking(false);
          }}
        >
          <input
            value={comment}
            onChange={(e) => setComment(e.target.value)}
            placeholder={t.whatWentWrong}
            aria-label={t.whatWentWrong}
            maxLength={500}
            autoFocus
            className="min-w-0 flex-1 rounded-[6px] border border-line-hi bg-elev px-3 py-1.5 text-sm text-ink outline-none placeholder:text-faint focus:border-accent"
          />
          <button
            type="submit"
            className="rounded-[6px] border border-line-hi px-3 py-1.5 text-sm text-ink transition hover:border-accent hover:text-accent"
          >
            {t.send}
          </button>
        </form>
      )}
    </div>
  );
}
