import { useRef } from "react";
import { useI18n } from "@/lib/i18n";
import type { Turn } from "@/lib/thread";
import { Feedback } from "./Feedback";
import { FileCard, FileChips, GeneratedImage, Photos } from "./Images";
import { Markdown } from "./Markdown";
import { ReadAloud } from "./ReadAloud";
import { SaveAsPdf } from "./SaveAsPdf";
import { Sources } from "./Sources";
import { Thinking } from "./Thinking";
import { ToolRow } from "./ToolRow";

// `column`: one side of a comparison, headed by its model rather than by dancho.
type Props = { turn: Turn; names: Record<string, string>; column?: boolean };

export function TurnView({ turn, names, column }: Props) {
  if (turn.role === "user") {
    const text = turn.parts.map((p) => (p.kind === "text" ? p.text : "")).join("");
    return (
      <div className="flex flex-col items-end gap-2">
        {!!turn.images?.length && <Photos images={turn.images} />}
        {!!turn.files?.length && <FileChips files={turn.files} />}
        {text && (
          <div className="max-w-[85%] rounded-[10px] border border-line bg-inset px-4 py-2.5 whitespace-pre-wrap [overflow-wrap:anywhere]">
            {text}
          </div>
        )}
      </div>
    );
  }
  return <AssistantTurn turn={turn} names={names} column={column} />;
}

function AssistantTurn({ turn, names, column }: Props) {
  const { t } = useI18n();
  const article = useRef<HTMLElement>(null);
  const last = turn.parts.at(-1);
  const waiting = turn.streaming && (!last || last.kind !== "text");
  return (
    <article ref={article} className="turn min-w-0">
      <p className="mb-2 flex items-baseline gap-3">
        {column && turn.model ? (
          <span className="kicker">{names[turn.model] ?? turn.model}</span>
        ) : (
          <>
            <span className="kicker">dancho</span>
            {turn.model && <span className="label text-faint">{names[turn.model] ?? turn.model}</span>}
          </>
        )}
      </p>
      {turn.parts.map((p, i) => {
        if (p.kind === "text") return <Markdown key={i} text={p.text} />;
        if (p.kind === "reasoning") return <Thinking key={i} text={p.text} live={!!turn.streaming && p === last} />;
        if (p.kind === "image") return <GeneratedImage key={p.id} url={p.url} prompt={p.prompt} />;
        if (p.kind === "file") return <FileCard key={p.id} file={p} />;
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
      {turn.messageId && !turn.streaming && (
        <div className="flex flex-wrap items-start gap-x-5 gap-y-1">
          <Feedback messageId={turn.messageId} initial={turn.feedback ?? null} />
          {turn.parts.some((p) => p.kind === "text" || p.kind === "image") && (
            <div className="mt-3 flex flex-wrap items-center gap-x-5 gap-y-1">
              <SaveAsPdf turn={turn} article={article} />
              <ReadAloud text={turn.parts.map((p) => (p.kind === "text" ? p.text : "")).join("\n")} />
            </div>
          )}
        </div>
      )}
    </article>
  );
}
