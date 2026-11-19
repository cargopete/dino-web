"use client";

import { createContext, useContext, useEffect, useMemo, useState } from "react";
import { api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { citation, countSoFar, type Deck, parseDeck, parseQuiz, type Question, type Quiz, quizTopics, studyAsMarkdown, type StudyKind } from "@/lib/study";
import type { Source } from "@/lib/types";
import { Markdown } from "./Markdown";

// What a reply's quiz or cards need from the turn around them.
export type StudyScope = { sources: Source[]; project?: string | null; messageId?: string; onSend?: (text: string) => void; onResearch?: (plan: string[]) => void };

export const StudyContext = createContext<StudyScope>({ sources: [] });

const button =
  "rounded-[6px] border border-line-hi px-3 py-1 text-sm text-ink transition hover:border-accent hover:text-accent disabled:border-line disabled:text-faint disabled:hover:border-line";

export function StudyBlock({ kind, source, streaming }: { kind: StudyKind; source: string; streaming: boolean }) {
  const { t } = useI18n();
  const parsed = useMemo(() => (streaming ? null : kind === "quiz" ? parseQuiz(source) : parseDeck(source)), [kind, source, streaming]);
  if (streaming)
    return (
      <p className="label rounded-[10px] border border-line bg-elev px-3.5 py-3 text-muted" role="status">
        {kind === "quiz" ? t.quizWriting(countSoFar(kind, source)) : t.cardsWriting(countSoFar(kind, source))}
      </p>
    );
  if (!parsed)
    return (
      <pre>
        <code>{source}</code>
      </pre>
    );
  const labels = { answers: t.quizAnswers, page: t.atPage, front: t.cardFront, back: t.cardBack };
  const fence = `\`\`\`${kind}\n${source}\n\`\`\``;
  return (
    <div className="study">
      <div className="study-live">{kind === "quiz" ? <QuizView quiz={parsed as Quiz} /> : <DeckView deck={parsed as Deck} />}</div>
      {/* What Save as PDF prints instead of the buttons. */}
      <div className="study-print" hidden>
        <Markdown text={studyAsMarkdown(fence, labels)} />
      </div>
    </div>
  );
}

function Cite({ item }: { item: { source?: number; page?: string } }) {
  const { t } = useI18n();
  const { sources } = useContext(StudyContext);
  const { url, title, page } = citation(item, sources);
  if (!url && !page) return null;
  const label = page ? t.atPage(page) : (title ?? `[${item.source}]`);
  return url ? (
    <a href={url} target="_blank" rel="noopener noreferrer" title={title} className="label whitespace-nowrap text-accent hover:underline">
      {label}
    </a>
  ) : (
    <span className="label whitespace-nowrap text-faint">{label}</span>
  );
}

type Answer = { picked?: number; typed?: string; shown?: boolean; right?: boolean };
type Saved = { answers: Answer[]; saved?: boolean };

const storageKey = (messageId: string | undefined, quiz: Quiz) => messageId && `dancho.quiz.${messageId}.${quiz.title}.${quiz.questions[0]?.q.slice(0, 40)}`;

function load(key: string | undefined, size: number): Saved {
  if (key)
    try {
      const saved = JSON.parse(localStorage.getItem(key) ?? "null") as Saved | null;
      if (saved && Array.isArray(saved.answers) && saved.answers.length === size) return saved;
    } catch {}
  return { answers: Array.from({ length: size }, () => ({})) };
}

function QuizView({ quiz }: { quiz: Quiz }) {
  const { t, lang } = useI18n();
  const { project, messageId, onSend } = useContext(StudyContext);
  const key = storageKey(messageId, quiz);
  const [state, setState] = useState<Saved>(() => load(key, quiz.questions.length));
  const { answers } = state;
  const decided = answers.filter((a) => a.right !== undefined).length;
  const score = answers.filter((a) => a.right).length;
  const done = decided === quiz.questions.length;

  useEffect(() => {
    if (key)
      try {
        localStorage.setItem(key, JSON.stringify(state));
      } catch {}
  }, [key, state]);

  const answer = (i: number, change: Answer) => {
    const next = answers.map((a, k) => (k === i ? { ...a, ...change } : a));
    const finished = next.every((a) => a.right !== undefined);
    // The first result is kept with the project, so its page can show what was studied.
    const keep = finished && !state.saved && !!project;
    if (keep) {
      const missed = quiz.questions.filter((_, k) => !next[k].right).map((q) => q.q);
      const right = next.filter((a) => a.right).length;
      const topics = quizTopics(quiz, next.map((a) => !!a.right));
      api.projects.addQuiz(project, { title: quiz.title || t.quiz, score: right, total: quiz.questions.length, missed, ...topics, lang }).catch(() => {});
    }
    setState({ answers: next, saved: state.saved || keep });
  };

  const review = () => {
    if (!onSend) return;
    const lines = quiz.questions.flatMap((q, i) => {
      const a = answers[i];
      if (q.options) {
        if (a.right) return [];
        return [t.quizMissedLine(i + 1, q.q, q.options[a.picked ?? -1] ?? "", q.options[q.answer as number])];
      }
      return [t.quizTypedLine(i + 1, q.q, a.typed?.trim() || "", a.right ?? false)];
    });
    onSend(t.quizReviewAsk(quiz.title || t.quiz, score, quiz.questions.length, lines));
  };

  return (
    <section aria-label={quiz.title || t.quiz} className="rounded-[10px] border border-line bg-elev px-3.5 py-3">
      <header className="mb-3 flex flex-wrap items-baseline justify-between gap-2">
        <p className="font-semibold text-ink">{quiz.title || t.quiz}</p>
        <span className="label text-faint" role="status">
          {t.quizProgress(decided, quiz.questions.length, score)}
        </span>
      </header>
      <ol className="flex flex-col gap-5" style={{ listStyle: "none", paddingLeft: 0 }}>
        {quiz.questions.map((q, i) => (
          <QuestionView key={i} n={i + 1} q={q} a={answers[i]} onAnswer={(change) => answer(i, change)} />
        ))}
      </ol>
      {done && (
        <div className="mt-4 flex flex-wrap items-center gap-3 border-t border-line pt-3">
          <p className="font-semibold text-ink">{t.quizScore(score, quiz.questions.length)}</p>
          {onSend && (
            <button type="button" onClick={review} className={button}>
              {score === quiz.questions.length ? t.quizNext : t.quizReview}
            </button>
          )}
          <button type="button" onClick={() => setState({ answers: quiz.questions.map(() => ({})), saved: state.saved })} className="label text-muted hover:text-ink">
            {t.quizRetry}
          </button>
        </div>
      )}
    </section>
  );
}

function QuestionView({ n, q, a, onAnswer }: { n: number; q: Question; a: Answer; onAnswer: (change: Answer) => void }) {
  const { t } = useI18n();
  const decided = a.right !== undefined;
  return (
    <li>
      <div className="text-ink">
        <span className="label mr-2 text-faint">{n}.</span>
        <Markdown text={q.q} inline />
      </div>
      {q.options ? (
        <div role="group" aria-label={t.quizChoices} className="mt-2 flex flex-col gap-1.5">
          {q.options.map((o, k) => {
            const right = k === q.answer;
            const picked = a.picked === k;
            const tone = !decided
              ? "border-line-hi hover:border-accent"
              : right
                ? "border-ok bg-wash-green"
                : picked
                  ? "border-rust bg-wash-rust"
                  : "border-line opacity-70";
            return (
              <button
                key={k}
                type="button"
                disabled={decided}
                aria-pressed={picked}
                onClick={() => onAnswer({ picked: k, right })}
                className={`flex items-start gap-2 rounded-[8px] border px-3 py-1.5 text-left text-sm text-ink transition ${tone}`}
              >
                <span className="label pt-0.5 text-faint">{String.fromCharCode(65 + k)}</span>
                <span className="min-w-0 flex-1">
                  <Markdown text={o} inline />
                </span>
                {decided && right && <span className="label text-ok">{t.quizRight}</span>}
                {decided && picked && !right && <span className="label text-rust">{t.quizWrong}</span>}
              </button>
            );
          })}
        </div>
      ) : (
        <div className="mt-2 flex flex-col gap-2">
          <textarea
            value={a.typed ?? ""}
            disabled={a.shown}
            rows={2}
            aria-label={t.quizYourAnswer}
            placeholder={t.quizYourAnswer}
            onChange={(e) => onAnswer({ typed: e.target.value })}
            className="w-full resize-y rounded-[8px] border border-line-hi bg-bg px-3 py-2 text-sm text-ink outline-none placeholder:text-faint focus:border-accent"
          />
          {!a.shown ? (
            <button type="button" onClick={() => onAnswer({ shown: true })} className={`${button} self-start`}>
              {t.quizShowAnswer}
            </button>
          ) : (
            <div className="rounded-[8px] border border-line bg-inset px-3 py-2 text-sm">
              <Markdown text={String(q.answer)} />
              {!decided && (
                <div className="mt-2 flex flex-wrap gap-2">
                  <button type="button" onClick={() => onAnswer({ right: true })} className={button}>
                    {t.quizHadIt}
                  </button>
                  <button type="button" onClick={() => onAnswer({ right: false })} className={button}>
                    {t.quizMissedIt}
                  </button>
                </div>
              )}
            </div>
          )}
        </div>
      )}
      {decided && (q.explain || q.page || q.source) && (
        <div className="mt-2 text-sm text-muted">
          {q.explain && <Markdown text={q.explain} inline />} <Cite item={q} />
        </div>
      )}
    </li>
  );
}

function DeckView({ deck }: { deck: Deck }) {
  const { t } = useI18n();
  const { project, sources } = useContext(StudyContext);
  const [at, setAt] = useState(0);
  const [back, setBack] = useState(false);
  const [kept, setKept] = useState<"saving" | "failed" | number | null>(null);
  const card = deck.cards[at];
  const go = (to: number) => {
    setAt((to + deck.cards.length) % deck.cards.length);
    setBack(false);
  };

  const keep = async () => {
    if (!project) return;
    setKept("saving");
    try {
      const cards = deck.cards.map((c) => {
        const { url, title } = citation(c, sources);
        const page = Number.parseInt(c.page ?? "", 10);
        return { front: c.front, back: c.back, source_title: title, source_url: url, page: Number.isNaN(page) ? undefined : page };
      });
      const { added, kept } = await api.projects.addCards(project, deck.title, cards);
      setKept(added + kept);
    } catch {
      setKept("failed");
    }
  };

  return (
    <section aria-label={deck.title || t.cards} className="rounded-[10px] border border-line bg-elev px-3.5 py-3">
      <header className="mb-3 flex flex-wrap items-baseline justify-between gap-2">
        <p className="font-semibold text-ink">{deck.title || t.cards}</p>
        <span className="label text-faint">{t.cardOf(at + 1, deck.cards.length)}</span>
      </header>
      <button
        type="button"
        onClick={() => setBack((b) => !b)}
        aria-label={back ? t.cardShowFront : t.cardShowBack}
        className={`flex min-h-36 w-full flex-col items-center justify-center gap-2 rounded-[8px] border px-4 py-5 text-center transition ${back ? "border-accent bg-wash-blue" : "border-line-hi bg-bg hover:border-accent"}`}
      >
        <span className="label text-faint">{back ? t.cardBack : t.cardFront}</span>
        <span className={back ? "text-ink" : "text-lg font-semibold text-ink"}>
          <Markdown text={back ? card.back : card.front} inline />
        </span>
      </button>
      <div className="mt-3 flex flex-wrap items-center gap-2">
        <button type="button" onClick={() => go(at - 1)} className={button} aria-label={t.cardPrev}>
          ←
        </button>
        <button type="button" onClick={() => go(at + 1)} className={button} aria-label={t.cardNext}>
          →
        </button>
        {back && <Cite item={card} />}
        <span className="mr-auto" />
        {project &&
          (typeof kept === "number" ? (
            <span className="label text-ok" role="status">
              {t.cardsKept(kept)}
            </span>
          ) : (
            <>
              {kept === "failed" && <span className="label text-rust">{t.cardsKeepFailed}</span>}
              <button type="button" onClick={() => void keep()} disabled={kept === "saving"} className={button}>
                {t.cardsKeep}
              </button>
            </>
          ))}
      </div>
    </section>
  );
}
