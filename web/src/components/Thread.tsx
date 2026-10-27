"use client";

import { useEffect, useRef } from "react";
import { rows, type Turn } from "@/lib/thread";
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
      className="@container min-h-0 flex-1 overflow-y-auto"
      onScroll={(e) => {
        const el = e.currentTarget;
        pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
      }}
    >
      <div className="flex flex-col gap-8 py-8" aria-live="polite" aria-busy={turns.some((t) => t.streaming)}>
        {rows(turns, Object.keys(names)).map((r) =>
          r.kind === "turn" ? (
            <div key={r.turn.key} className="mx-auto w-full max-w-3xl px-4 sm:px-6">
              <TurnView turn={r.turn} names={names} />
            </div>
          ) : (
            // Side by side once the thread is wide enough for two readable columns.
            <div key={r.turns[0].key} className="mx-auto grid w-full max-w-6xl gap-8 px-4 sm:px-6 @3xl:grid-cols-2 @3xl:gap-6">
              {r.turns.map((t) => (
                <div key={t.key} className="min-w-0 @3xl:border-l @3xl:border-line @3xl:pl-6 @3xl:first:border-l-0 @3xl:first:pl-0">
                  <TurnView turn={t} names={names} column />
                </div>
              ))}
            </div>
          ),
        )}
      </div>
    </div>
  );
}
