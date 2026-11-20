"use client";

import { useEffect, useState } from "react";
import { api } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { Grade, StudyCard, StudyOverview } from "@/lib/types";
import { HintButton, HintText } from "./Hint";
import { Markdown } from "./Markdown";

const GRADES: Grade[] = ["again", "hard", "good", "easy"];

const button =
  "rounded-[6px] border border-line-hi px-3 py-1.5 text-sm text-ink transition hover:border-accent hover:text-accent disabled:border-line disabled:text-faint disabled:hover:border-line";

// The project's kept flashcards that are due, and the quizzes taken in its chats.
// Shows nothing until either exists.
export function StudyPanel({ project }: { project: string }) {
  const { t, lang } = useI18n();
  const [overview, setOverview] = useState<StudyOverview | null>(null);
  const [queue, setQueue] = useState<StudyCard[] | null>(null);
  const [back, setBack] = useState(false);
  const [ankiHint, setAnkiHint] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  useEffect(() => {
    api.projects.study(project).then(setOverview, () => {});
  }, [project]);

  if (!overview || (!overview.cards && !overview.quizzes.length)) return null;
  const day = (date: string) => new Date(`${date}T12:00:00Z`).toLocaleDateString(lang === "bg" ? "bg-BG" : "en-GB", { day: "numeric", month: "long" });

  const start = async () => {
    setProblem(null);
    try {
      setQueue(await api.projects.dueCards(project));
      setBack(false);
    } catch {
      setProblem(t.studyFailed);
    }
  };

  const grade = async (card: StudyCard, grade: Grade) => {
    try {
      await api.projects.reviewCard(project, card.id, grade);
    } catch {
      setProblem(t.studyFailed);
      return;
    }
    // A forgotten card comes round again at the end of today's pile.
    setQueue((q) => (q ? [...q.slice(1), ...(grade === "again" ? [card] : [])] : q));
    setBack(false);
    if (queue?.length === 1 && grade !== "again") api.projects.study(project).then(setOverview, () => {});
  };

  const card = queue?.[0];
  return (
    <section aria-labelledby="project-study">
      <h2 id="project-study" className="kicker">
        {t.study}
      </h2>
      {overview.cards > 0 && !queue && (
        <div className="mt-2 flex flex-wrap items-center gap-3">
          <p className="text-sm text-muted">{overview.due ? t.studyDue(overview.due) : t.studyNoneDue(overview.next_due && day(overview.next_due), overview.cards)}</p>
          {overview.due > 0 && (
            <button type="button" onClick={() => void start()} className={button}>
              {t.studyReview}
            </button>
          )}
          <span className="inline-flex items-center gap-0.5">
            <a href={api.projects.ankiUrl(project)} download title={t.ankiHint} className="label text-muted underline decoration-line-hi underline-offset-4 transition hover:text-accent">
              {t.ankiExport}
            </a>
            <HintButton hint={t.ankiHint} open={ankiHint} onToggle={() => setAnkiHint(!ankiHint)} />
          </span>
          {ankiHint && <HintText text={t.ankiHint} className="basis-full" />}
        </div>
      )}
      {queue && !card && <p className="mt-2 text-sm text-muted">{t.studyFinished}</p>}
      {card && (
        <div className="mt-3 rounded-[10px] border border-line bg-elev px-3.5 py-3">
          <p className="label mb-2 flex justify-between gap-2 text-faint">
            <span className="truncate">{card.deck}</span>
            <span>{t.cardOf(1, queue.length)}</span>
          </p>
          <div className="text-lg font-semibold text-ink">
            <Markdown text={card.front} inline />
          </div>
          {back ? (
            <>
              <div className="mt-3 border-t border-line pt-3 text-ink">
                <Markdown text={card.back} inline />
              </div>
              {(card.page || card.source_url) && (
                <p className="mt-1">
                  {card.source_url ? (
                    <a href={card.source_url} target="_blank" rel="noopener noreferrer" className="label text-accent hover:underline">
                      {card.page ? t.atPage(String(card.page)) : card.source_title}
                    </a>
                  ) : (
                    <span className="label text-faint">{t.atPage(String(card.page))}</span>
                  )}
                </p>
              )}
              <div role="group" aria-label={t.studyReview} className="mt-3 flex flex-wrap gap-2">
                {GRADES.map((g) => (
                  <button key={g} type="button" onClick={() => void grade(card, g)} className={button}>
                    {t.studyGrades[g]}
                  </button>
                ))}
              </div>
            </>
          ) : (
            <button type="button" onClick={() => setBack(true)} className={`${button} mt-3`}>
              {t.studyShow}
            </button>
          )}
        </div>
      )}
      {problem && (
        <p role="alert" className="mt-2 text-sm text-rust">
          {problem}
        </p>
      )}
      {overview.quizzes.length > 0 && (
        <div className="mt-4">
          <h3 className="label text-faint">{t.studyQuizzes}</h3>
          <ul className="mt-1.5 flex flex-col gap-1">
            {overview.quizzes.map((q) => (
              <li key={q.taken_at} className="text-sm">
                <details>
                  <summary className="flex cursor-pointer flex-wrap items-baseline gap-x-3 text-ink">
                    <span className="min-w-0 flex-1 truncate">{q.title}</span>
                    <span className="label text-muted">{t.quizScore(q.score, q.total)}</span>
                    <span className="label text-faint">{day(q.taken_at.slice(0, 10))}</span>
                  </summary>
                  {q.missed.length > 0 && (
                    <ul className="mt-1 ml-4 list-disc text-muted">
                      {q.missed.map((m) => (
                        <li key={m}>{m}</li>
                      ))}
                    </ul>
                  )}
                </details>
              </li>
            ))}
          </ul>
        </div>
      )}
    </section>
  );
}
