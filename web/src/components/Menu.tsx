"use client";

import { type ReactNode, useEffect, useRef, useState } from "react";

export const MENU_ITEM = "block w-full rounded-[6px] px-2.5 py-2 text-left text-sm text-ink hover:bg-inset disabled:text-muted disabled:hover:bg-transparent";

// A button that opens a list of actions; `children` gets a close for the actions to call.
export function Menu({
  label,
  trigger,
  className,
  place = "up",
  children,
}: {
  label: string;
  trigger: ReactNode;
  className: string;
  // Up from a reply's row, as the latest one sits at the foot of the thread; down from the header.
  place?: "up" | "down";
  children: (close: () => void) => ReactNode;
}) {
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
    <div ref={box} className="relative">
      <button type="button" onClick={() => setOpen(!open)} aria-haspopup="menu" aria-expanded={open} aria-label={label} title={label} className={className}>
        {trigger}
      </button>
      {open && (
        <div
          role="menu"
          aria-label={label}
          className={`absolute z-30 flex w-72 max-w-[calc(100vw-2rem)] flex-col gap-0.5 rounded-[10px] border border-line-hi bg-elev p-1.5 shadow-lg shadow-black/20 ${
            place === "up" ? "bottom-full left-0 mb-1" : "top-full right-0 mt-1"
          }`}
        >
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  );
}
