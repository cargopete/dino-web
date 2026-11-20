import { useMemo, useRef, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { textOf, type Turn, withoutSuggestions } from "@/lib/thread";
import { Feedback } from "./Feedback";
import { HintButton, HintText } from "./Hint";
import { FileCard, FileChips, GeneratedImage, Photos } from "./Images";
import { Markdown } from "./Markdown";
import { ReportFile } from "./ReportFile";
import { SaveAsPdf } from "./SaveAsPdf";
import { SaveAsMarkdown, SaveAsWord } from "./SaveAsWord";
import { SaveToProject } from "./SaveToProject";
import { Pictures, Sources } from "./Sources";
import { StudyContext } from "./Study";
import { Thinking } from "./Thinking";
import { ToolRow } from "./ToolRow";

type Props = {
  turn: Turn;
  names: Record<string, string>;
  latest?: boolean;
  // A ghost chat's replies are not kept, so there is nothing to rate.
  ghost?: boolean;
  // The chat's project, where a reply's flashcards and quiz results are kept, and a reply can be saved.
  project?: string | null;
  // A sensitive chat's stand-ins put back into what is shown.
  restore?: (text: string) => string;
  // Absent while a reply is being written, so nothing can be sent twice.
  onSend?: (text: string) => void;
  onContinue?: () => void;
  onSplit?: (replyId: string) => void;
  onBranch?: (replyId: string) => void;
  onOpenDocument?: (turn: Turn) => void;
  // Starts the research a drafted plan sets out, as the person left it.
  onResearch?: (plan: string[]) => void;
  // Asks this reply's question again as research, when it ran out of time.
  onResearchAgain?: () => void;
  // The question asked for the answer as this file, which is offered first.
  asked?: "pdf" | "docx" | null;
  // The report that answer hands over as a file in that format.
  report?: Turn;
};

export function TurnView({ turn, names, latest, ghost, project, restore, onSend, onContinue, onSplit, onBranch, onOpenDocument, onResearch, onResearchAgain, asked, report }: Props) {
  if (turn.role === "user") return <UserTurn turn={turn} />;
  const shown = restore ? restored(turn, restore) : turn;
  const file = report === turn ? shown : report && restore ? restored(report, restore) : report;
  return <AssistantTurn turn={shown} names={names} latest={latest} ghost={ghost} project={project} onSend={onSend} onContinue={onContinue} onSplit={onSplit} onBranch={onBranch} onOpenDocument={onOpenDocument} onResearch={onResearch} onResearchAgain={onResearchAgain} asked={asked} report={file} />;
}

function restored(turn: Turn, restore: (text: string) => string): Turn {
  return {
    ...turn,
    parts: turn.parts.map((p) =>
      p.kind === "text" || p.kind === "reasoning"
        ? { ...p, text: restore(p.text) }
        : p.kind === "tool"
          ? { ...p, input: { ...p.input, query: p.input.query && restore(p.input.query), title: p.input.title && restore(p.input.title) } }
          : p,
    ),
    suggestions: turn.suggestions?.map(restore),
  };
}

function UserTurn({ turn }: { turn: Turn }) {
  const { t } = useI18n();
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
      {!!turn.masked && <p className="label text-faint">{t.masked(turn.masked)}</p>}
      {turn.queued && <p className="label text-faint">{t.queued}</p>}
    </div>
  );
}

function AssistantTurn({ turn, names, latest, ghost, project, onSend, onContinue, onSplit, onBranch, onOpenDocument, onResearch, onResearchAgain, asked, report }: Props) {
  const { t } = useI18n();
  const article = useRef<HTMLElement>(null);
  const [hint, setHint] = useState<"document" | "branch" | null>(null);
  const toggle = (h: "document" | "branch") => setHint((open) => (open === h ? null : h));
  const offer = asked && turn.parts.some((p) => p.kind === "text" && p.text.trim()) ? asked : null;
  const study = useMemo(
    () => ({ sources: turn.sources, project: ghost ? null : project, messageId: turn.messageId, onSend: latest ? onSend : undefined, onResearch: latest && !turn.streaming ? onResearch : undefined }),
    [turn.sources, ghost, project, turn.messageId, latest, onSend, onResearch, turn.streaming],
  );
  const last = turn.parts.at(-1);
  const waiting = turn.streaming && (!last || last.kind !== "text");
  return (
    <StudyContext value={study}>
    <article ref={article} className="turn min-w-0">
      <p className="mb-2 flex items-baseline gap-3">
        <span className="kicker">dancho</span>
        {turn.model && <span className="label text-faint">{names[turn.model] ?? turn.model}</span>}
      </p>
      {turn.parts.map((p, i) => {
        if (p.kind === "text") return <Markdown key={i} text={turn.streaming ? withoutSuggestions(p.text) : p.text} streaming={turn.streaming} />;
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
          <span className="label mr-2 text-rust">{turn.spent ? t.allowanceSpent : t.replyFailed}</span>
          <span className="text-ink">{turn.error}</span>
        </div>
      )}
      {turn.stopped && <p className="label mt-3 text-muted">{t.stopped}</p>}
      {turn.cost && !turn.streaming && (
        <p className="label mt-3 text-faint">
          {turn.cost.cap != null ? t.researchCost(turn.cost.usd, turn.cost.cap, turn.cost.billed) : t.replyCost(turn.cost.usd, turn.cost.billed)}
        </p>
      )}
      {latest && turn.truncated && !turn.streaming && (
        <div className="mt-3 flex flex-wrap items-center gap-3">
          <p className="label text-muted">{t.cutOff}</p>
          {onContinue && (
            <button
              type="button"
              onClick={onContinue}
              className="rounded-[6px] border border-line-hi px-3 py-1 text-ink transition hover:border-accent hover:text-accent"
            >
              {t.carryOn}
            </button>
          )}
        </div>
      )}
      {latest && turn.offerResearch && onResearchAgain && !turn.streaming && (
        <div className="mt-3 flex flex-wrap items-center gap-3">
          <p className="label text-muted">{t.researchAgainLead}</p>
          <button
            type="button"
            onClick={onResearchAgain}
            className="rounded-[6px] border border-line-hi px-3 py-1 text-ink transition hover:border-accent hover:text-accent"
          >
            {t.researchAgain}
          </button>
        </div>
      )}
      {turn.interrupted && (
        <div role="alert" className="flex flex-wrap items-center gap-3 rounded-[10px] border border-line bg-wash-rust px-3.5 py-2.5 text-sm">
          <span className="text-ink">{t.interrupted}</span>
          {onSend && turn.interrupted.retry && (
            <button
              type="button"
              onClick={() => onSend(turn.interrupted!.retry)}
              className="rounded-[6px] border border-line-hi px-3 py-1 text-ink transition hover:border-accent hover:text-accent"
            >
              {t.askAgain}
            </button>
          )}
        </div>
      )}
      {asked && report && !(asked === "pdf" && (ghost || report.parts.some((p) => p.kind === "image"))) && (
        <ReportFile report={report} format={asked} />
      )}
      {!turn.streaming && <Pictures sources={turn.sources} text={textOf(turn)} />}
      <Sources sources={turn.sources} />
      {turn.messageId && !turn.streaming && (
        <div className="flex flex-wrap items-start gap-x-5 gap-y-1">
          {!ghost && <Feedback messageId={turn.messageId} initial={turn.feedback ?? null} ask={latest} />}
          {turn.parts.some((p) => p.kind === "text" || p.kind === "image") && (
            <div className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-1">
              {offer === "pdf" && <SaveAsPdf turn={turn} article={article} ghost={ghost} primary />}
              {offer === "docx" && <SaveAsWord turn={turn} primary />}
              {offer !== "pdf" && <SaveAsPdf turn={turn} article={article} ghost={ghost} />}
              {turn.parts.some((p) => p.kind === "text" && p.text.trim()) && (
                <>
                  {offer !== "docx" && <SaveAsWord turn={turn} />}
                  <SaveAsMarkdown turn={turn} />
                </>
              )}
              {onOpenDocument && turn.parts.some((p) => p.kind === "text" && p.text.trim()) && (
                <span className="inline-flex items-center gap-0.5">
                  <button type="button" onClick={() => onOpenDocument(turn)} title={t.openDocumentHint} className="label inline-flex items-center gap-1.5 text-faint transition-colors hover:text-ink">
                    {t.openDocument}
                  </button>
                  <HintButton hint={t.openDocumentHint} open={hint === "document"} onToggle={() => toggle("document")} />
                </span>
              )}
              {onBranch && (
                <span className="inline-flex items-center gap-0.5">
                  <button type="button" onClick={() => onBranch(turn.messageId!)} title={t.branchHint} className="label inline-flex items-center gap-1.5 text-faint transition-colors hover:text-ink">
                    {t.branch}
                  </button>
                  <HintButton hint={t.branchHint} open={hint === "branch"} onToggle={() => toggle("branch")} />
                </span>
              )}
              {project && !ghost && <SaveToProject project={project} messageId={turn.messageId} />}
              {hint && <HintText text={hint === "branch" ? t.branchHint : t.openDocumentHint} className="basis-full" />}
            </div>
          )}
        </div>
      )}
      {latest && onSplit && !turn.streaming && turn.newSubject && turn.messageId && (
        <button
          type="button"
          onClick={() => onSplit(turn.messageId!)}
          className="label mt-4 block text-muted underline decoration-line-hi underline-offset-4 transition hover:text-accent"
        >
          {t.moveToNewChat}
        </button>
      )}
      {latest && onSend && !turn.streaming && !!turn.suggestions?.length && (
        <div role="group" aria-label={t.suggested} className="mt-4 flex flex-wrap gap-2">
          {turn.suggestions.map((s) => (
            <button
              key={s}
              type="button"
              onClick={() => onSend(s)}
              className="rounded-full border border-line-hi px-3.5 py-1.5 text-sm text-ink transition hover:border-accent hover:text-accent"
            >
              {s}
            </button>
          ))}
        </div>
      )}
    </article>
    </StudyContext>
  );
}
