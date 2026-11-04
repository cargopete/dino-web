"use client";

import { useEffect, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import type { Model } from "@/lib/types";
import { IconCheck, IconChevron } from "./Icons";

type Props = { models: Model[]; current: Model; onPick: (key: string) => void };

export function ModelPicker({ models, current, onPick }: Props) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("pointerdown", away);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);

  return (
    <div ref={box} className="relative min-w-0">
      <button
        type="button"
        onClick={() => setOpen(!open)}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`${t.model}: ${t.levels[current.level]}`}
        title={current.expensive ? t.expensive : undefined}
        className={`flex h-8 max-w-full min-w-0 items-center gap-1 rounded-[6px] px-2 transition-colors hover:bg-inset ${current.expensive ? "text-warn" : "text-muted hover:text-ink"}`}
      >
        <span className="label min-w-0 truncate">{t.levels[current.level]}</span>
        <IconChevron width={13} height={13} className={`shrink-0 transition-transform ${open ? "-rotate-90" : "rotate-90"}`} />
      </button>
      {open && (
        <div
          role="menu"
          aria-label={t.model}
          className="absolute bottom-full left-0 z-20 mb-2 w-60 max-w-[calc(100vw-2rem)] rounded-[10px] border border-line-hi bg-elev p-1 shadow-lg shadow-black/20"
        >
          {models.map((m) => {
            const on = m.key === current.key;
            return (
              <button
                key={m.key}
                type="button"
                role="menuitemradio"
                aria-checked={on}
                onClick={() => {
                  onPick(m.key);
                  setOpen(false);
                }}
                className="flex w-full items-center gap-2 rounded-[6px] px-2.5 py-2 text-left text-sm text-ink hover:bg-inset"
              >
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate">{t.levels[m.level]}</span>
                  {m.expensive && <span className="text-xs text-warn">{t.expensive}</span>}
                  {m.level === "light" && <span className="text-xs text-faint">{t.quick}</span>}
                  {m.level === "uncensored" && <span className="text-xs text-faint">{t.local}</span>}
                </span>
                <IconCheck width={14} height={14} className={`shrink-0 text-accent ${on ? "" : "invisible"}`} />
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
