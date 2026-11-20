"use client";

import { useContext, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { parsePlan, planCap, planFullCap } from "@/lib/study";
import { StudyContext } from "./Study";

const MAX_QUESTIONS = 10;

// A drafted research plan: its sub-questions can be changed, dropped or added
// to before the research, which takes minutes and costs, is started.
export function ResearchPlan({ source, streaming }: { source: string; streaming: boolean }) {
  const { t } = useI18n();
  const { onResearch } = useContext(StudyContext);
  const [questions, setQuestions] = useState(() => parsePlan(source));
  const fullCap = planFullCap(source);
  const [started, setStarted] = useState(false);
  if (streaming) return null;
  const kept = questions.map((q) => q.trim()).filter(Boolean);
  const set = (i: number, q: string) => setQuestions((all) => all.map((x, j) => (j === i ? q : x)));
  const open = !!onResearch && !started;

  return (
    <section className="my-3 rounded-[10px] border border-line-hi bg-inset px-4 py-3" aria-label={t.researchPlan}>
      <p className="kicker mb-1">{t.researchPlan}</p>
      <p className="mb-3 text-sm text-muted">{open ? t.researchPlanHint : t.researchPlanDone}</p>
      <ol className="flex flex-col gap-2">
        {questions.map((q, i) => (
          <li key={i} className="flex items-center gap-2">
            <span className="label w-5 shrink-0 text-faint">{i + 1}</span>
            {open ? (
              <textarea
                value={q}
                rows={1}
                onChange={(e) => set(i, e.target.value)}
                maxLength={300}
                aria-label={t.researchQuestion(i + 1)}
                className="min-w-0 flex-1 resize-none rounded-[6px] border border-line bg-bg px-2.5 py-1.5 text-sm text-ink outline-none [field-sizing:content] focus:border-accent"
              />
            ) : (
              <p className="min-w-0 flex-1 px-2.5 py-1 text-sm text-ink">{q}</p>
            )}
            {open && (
              <button type="button" onClick={() => setQuestions((all) => all.filter((_, j) => j !== i))} aria-label={t.researchRemove} className="label px-1 text-faint hover:text-rust">
                ×
              </button>
            )}
          </li>
        ))}
      </ol>
      {open && (
        <div className="mt-3 flex flex-wrap items-center gap-3">
          {questions.length < MAX_QUESTIONS && (
            <button type="button" onClick={() => setQuestions((all) => [...all, ""])} className="label text-muted hover:text-ink">
              + {t.researchAdd}
            </button>
          )}
          <span className="mr-auto" />
          {fullCap != null && <span className="label text-faint">{t.researchCap(planCap(fullCap, kept.length))}</span>}
          <button
            type="button"
            disabled={kept.length < 1}
            onClick={() => {
              setStarted(true);
              onResearch?.(kept);
            }}
            className="rounded-[6px] border border-accent px-3 py-1.5 text-sm text-accent transition hover:bg-wash-blue disabled:border-line disabled:text-faint"
          >
            {t.researchStart}
          </button>
        </div>
      )}
    </section>
  );
}
