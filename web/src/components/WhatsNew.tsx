"use client";

import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useI18n } from "@/lib/i18n";
import { IconClose } from "./Icons";

// Bump when there is something new to announce; each device shows it once.
const ANNOUNCEMENT = "2026-11-10";
const KEY = "dancho.news-seen";

const copy = {
  en: {
    title: "New in dancho",
    lead: "A few things it can do now:",
    items: [
      ["Pictures", "Ask it to draw something, or send a photo and ask for a change, like a different sofa colour. Ten a day."],
      ["Flights and hotels", "Real prices for your dates, in euro, with a link to the offer."],
      ["Voice", "Tap the microphone and talk. It now works in every browser and keeps up with long dictation."],
      ["PDFs", "Send a link to a PDF and dancho reads it."],
    ],
    go: "Try it",
  },
  bg: {
    title: "Ново в dancho",
    lead: "Няколко неща, които вече може:",
    items: [
      ["Картинки", "Помоли го да нарисува нещо или изпрати снимка и поискай промяна, например друг цвят на дивана. До десет на ден."],
      ["Полети и хотели", "Истински цени за твоите дати, в евро, с линк към офертата."],
      ["Глас", "Натисни микрофона и говори. Вече работи във всеки браузър и се справя с дълго диктуване."],
      ["PDF", "Изпрати линк към PDF и dancho ще го прочете."],
    ],
    go: "Пробвай",
  },
} as const;

const never = () => () => {};

function seen(): boolean {
  try {
    return localStorage.getItem(KEY) === ANNOUNCEMENT;
  } catch {
    return false;
  }
}

export function WhatsNew() {
  const { t, lang } = useI18n();
  const dialog = useRef<HTMLDialogElement>(null);
  const unseen = useSyncExternalStore(never, () => !seen(), () => false);
  const [dismissed, setDismissed] = useState(false);
  const open = unseen && !dismissed;
  const text = copy[lang];

  useEffect(() => {
    const d = dialog.current;
    if (open && d && !d.open) d.showModal();
  }, [open]);

  const close = () => {
    try {
      localStorage.setItem(KEY, ANNOUNCEMENT);
    } catch {
      // Private windows may refuse storage; it then shows again next time.
    }
    setDismissed(true);
  };

  if (!open) return null;
  return (
    <dialog
      ref={dialog}
      onClose={close}
      onClick={(e) => e.target === dialog.current && dialog.current?.close()}
      aria-labelledby="news-title"
      className="m-auto w-[calc(100%-2rem)] max-w-md rounded-[12px] border border-line-hi bg-elev p-0 text-ink shadow-lg shadow-black/20 backdrop:bg-bg/70"
    >
      <div className="flex flex-col gap-4 p-4 sm:p-5">
        <div className="flex items-center justify-between gap-3">
          <h2 id="news-title" className="kicker">
            {text.title}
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
        <p className="text-sm text-muted">{text.lead}</p>
        <ul className="flex flex-col gap-3">
          {text.items.map(([name, what]) => (
            <li key={name} className="text-sm leading-relaxed">
              <span className="font-medium text-ink">{name}.</span> <span className="text-muted">{what}</span>
            </li>
          ))}
        </ul>
        <button
          type="button"
          onClick={() => dialog.current?.close()}
          className="self-end rounded-[8px] border border-line-hi px-4 py-2 text-sm font-medium text-ink transition hover:border-accent hover:text-accent"
        >
          {text.go}
        </button>
      </div>
    </dialog>
  );
}
