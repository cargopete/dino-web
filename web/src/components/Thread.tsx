"use client";

import { useEffect, useRef } from "react";
import { askedFormat, isReport } from "@/lib/asked";
import { spaceBefore, textOf, type Turn } from "@/lib/thread";
import { TurnView } from "./TurnView";

const SPACE = { none: "", answer: "mt-3", exchange: "mt-10" };

type Props = { turns: Turn[]; names: Record<string, string>; busy: boolean; ghost: boolean; project?: string | null; restore?: (text: string) => string; onSend: (text: string) => void; onContinue?: () => void; onRetry?: () => void; onSplit?: (replyId: string) => void; onBranch?: (replyId: string) => void; onOpenDocument?: (turn: Turn) => void; onResearch?: (plan: string[]) => void; onResearchAgain?: (question: string) => void };

// The report a reply hands over as a file: its own, or for a short "same, as Word" the latest before it.
function reportFor(turns: Turn[], i: number): Turn | undefined {
  if (isReport(textOf(turns[i]))) return turns[i];
  if (textOf(turns[i]).length > 400) return undefined;
  return turns.slice(0, i).findLast((t) => t.role === "assistant" && isReport(textOf(t)));
}

export function Thread({ turns, names, busy, ghost, project, restore, onSend, onContinue, onRetry, onSplit, onBranch, onOpenDocument, onResearch, onResearchAgain }: Props) {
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
      <div className="mx-auto flex w-full max-w-3xl flex-col px-4 py-8 sm:px-6" aria-live="polite" aria-busy={turns.some((t) => t.streaming)}>
        {turns.map((t, i) => {
          const question = turns[i - 1]?.role === "user" ? textOf(turns[i - 1]) : null;
          const asked = question !== null ? askedFormat(question) : null;
          return (
            <div key={t.key} className={SPACE[spaceBefore(turns, i)]}>
              <TurnView turn={t} names={names} latest={i === turns.length - 1} ghost={ghost} project={project} restore={restore} onSend={busy ? undefined : onSend} onContinue={busy ? undefined : onContinue} onRetry={busy ? undefined : onRetry} onSplit={busy ? undefined : onSplit} onBranch={busy || ghost ? undefined : onBranch} onOpenDocument={ghost ? undefined : onOpenDocument} onResearch={busy || ghost ? undefined : onResearch} onResearchAgain={busy || ghost || !question || !onResearchAgain ? undefined : () => onResearchAgain(question)} asked={asked} report={asked && t.role === "assistant" && !t.streaming ? reportFor(turns, i) : undefined} />
            </div>
          );
        })}
      </div>
    </div>
  );
}
