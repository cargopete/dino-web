"use client";

import { useEffect, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import type { Model } from "@/lib/types";
import { IconCheck, IconChevron } from "./Icons";

type Props = { models: Model[]; current: Model; needsVision: boolean; onPick: (key: string) => void; label?: string; alignEnd?: boolean };

export function ModelPicker({ models, current, needsVision, onPick, label, alignEnd }: Props) {
  const { t } = useI18n();
  const name = label ?? t.model;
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
        aria-label={`${name}: ${current.name}`}
        className="flex h-8 max-w-full min-w-0 items-center gap-1 rounded-[6px] px-2 text-muted transition-colors hover:bg-inset hover:text-ink"
      >
        <span className="label min-w-0 truncate">{current.name}</span>
        <IconChevron width={13} height={13} className={`shrink-0 transition-transform ${open ? "-rotate-90" : "rotate-90"}`} />
      </button>
      {open && (
        <div
          role="menu"
          aria-label={name}
          className={`absolute bottom-full ${alignEnd ? "right-0" : "left-0"} z-20 mb-2 w-60 max-w-[calc(100vw-2rem)] rounded-[10px] border border-line-hi bg-elev p-1 shadow-lg shadow-black/20`}
        >
          {models.map((m) => {
            const blocked = needsVision && !m.vision;
            const on = m.key === current.key;
            return (
              <button
                key={m.key}
                type="button"
                role="menuitemradio"
                aria-checked={on}
                disabled={blocked}
                onClick={() => {
                  onPick(m.key);
                  setOpen(false);
                }}
                className="flex w-full items-center gap-2 rounded-[6px] px-2.5 py-2 text-left text-sm text-ink hover:bg-inset disabled:text-faint disabled:hover:bg-transparent"
              >
                <span className="min-w-0 flex-1 truncate">{m.name}</span>
                {m.vision && <span className="label shrink-0 text-faint">{t.seesPhotos}</span>}
                <IconCheck width={14} height={14} className={`shrink-0 text-accent ${on ? "" : "invisible"}`} />
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
