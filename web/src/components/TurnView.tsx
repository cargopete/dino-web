import { useI18n } from "@/lib/i18n";
import type { Turn } from "@/lib/thread";
import { Feedback } from "./Feedback";
import { Markdown } from "./Markdown";
import { Sources } from "./Sources";
import { Thinking } from "./Thinking";
import { ToolRow } from "./ToolRow";

export function TurnView({ turn }: { turn: Turn }) {
  if (turn.role === "user") {
    return (
      <div className="flex justify-end">
        <div className="max-w-[85%] rounded-[10px] border border-line bg-inset px-4 py-2.5 whitespace-pre-wrap [overflow-wrap:anywhere]">
          {turn.parts.map((p) => (p.kind === "text" ? p.text : "")).join("")}
        </div>
      </div>
    );
  }
  return <AssistantTurn turn={turn} />;
}

function AssistantTurn({ turn }: { turn: Turn }) {
  const { t } = useI18n();
  const last = turn.parts.at(-1);
  const waiting = turn.streaming && (!last || last.kind !== "text");
  return (
    <article className="turn min-w-0">
      <p className="kicker mb-2">dancho</p>
      {turn.parts.map((p, i) => {
        if (p.kind === "text") return <Markdown key={i} text={p.text} />;
        if (p.kind === "reasoning") return <Thinking key={i} text={p.text} live={!!turn.streaming && p === last} />;
        return <ToolRow key={p.id} tool={p} />;
      })}
      {waiting && !turn.parts.some((p) => p.kind === "tool" && p.status === "running") && (
        <span className="pulse mt-2 inline-block size-2 rounded-full bg-rust" aria-label={t.working} />
      )}
      {turn.error && (
        <div role="alert" className="mt-3 rounded-[10px] border border-line bg-wash-rust px-3.5 py-2.5 text-sm">
          <span className="label mr-2 text-rust">{t.replyFailed}</span>
          <span className="text-ink">{turn.error}</span>
        </div>
      )}
      {turn.stopped && <p className="label mt-3 text-muted">{t.stopped}</p>}
      <Sources sources={turn.sources} />
      {turn.messageId && !turn.streaming && <Feedback messageId={turn.messageId} initial={turn.feedback ?? null} />}
    </article>
  );
}
