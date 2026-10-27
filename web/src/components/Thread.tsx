"use client";

import { useEffect, useRef } from "react";
import type { Turn } from "@/lib/thread";
import { TurnView } from "./TurnView";

export function Thread({ turns, names }: { turns: Turn[]; names: Record<string, string> }) {
  const scroller = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);

  useEffect(() => {
    const el = scroller.current;
    if (el && pinned.current) el.scrollTop = el.scrollHeight;
  }, [turns]);

  return (
    <div
      ref={scroller}
      className="min-h-0 flex-1 overflow-y-auto"
      onScroll={(e) => {
        const el = e.currentTarget;
        pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
      }}
    >
      <div className="mx-auto flex w-full max-w-3xl flex-col gap-8 px-4 py-8 sm:px-6" aria-live="polite" aria-busy={turns.some((t) => t.streaming)}>
        {turns.map((t) => (
          <TurnView key={t.key} turn={t} names={names} />
        ))}
      </div>
    </div>
  );
}
