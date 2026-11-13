"use client";

import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useI18n } from "@/lib/i18n";
import { IconClose } from "./Icons";

// Bump when there is something new to announce; each device shows it once.
const ANNOUNCEMENT = "2026-11-13";
const KEY = "dancho.news-seen";

const copy = {
  en: {
    title: "New in dancho",
    lead: "A few things it can do now:",
    items: [
      ["Long documents", "Ask for coursework or a long story and it writes the document a chapter at a time, adding to the same file."],
      ["Pictures of products", "When it recommends something from a shop, you see the product's photo under the answer."],
      ["Food diary", "Tell it what you ate and it keeps the day, with calories and macros, to look back on."],
      ["A fresh chat", "Come back after a few hours and a new chat is waiting, so a new question does not land in an old one."],
    ],
    go: "Try it",
  },
  bg: {
    title: "Ново в dancho",
    lead: "Няколко неща, които вече може:",
    items: [
      ["Дълги документи", "Поискай курсова работа или дълъг разказ и ще пише документа глава по глава, в един и същи файл."],
      ["Снимки на продуктите", "Когато препоръча нещо от магазин, под отговора се вижда снимката му."],
      ["Хранителен дневник", "Кажи какво си яла или ял и ще запази деня с калориите и макросите, за да ги видиш после."],
      ["Нов разговор", "Като се върнеш след няколко часа, те чака нов разговор, за да не попадне новият въпрос в стар."],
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
