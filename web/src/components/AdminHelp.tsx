"use client";

import { useState } from "react";
import { api } from "@/lib/api";
import type { HelpQuestion, HelpResults, HelpTally } from "@/lib/help";

// What everyone answered on the Help Dancho page, question by question.
export function AdminHelp() {
  const [results, setResults] = useState<HelpResults | string | null>(null);
  const load = () => api.admin.help().then(setResults, (e: Error) => setResults(e.message));
  return (
    <details className="mb-10 rounded-[10px] border border-line" onToggle={(e) => e.currentTarget.open && results === null && void load()}>
      <summary className="kicker cursor-pointer px-4 py-3 select-none">Help Dancho answers</summary>
      <div className="border-t border-line px-4 py-4">
        {results === null ? (
          <span className="spinner" aria-label="Loading" />
        ) : typeof results === "string" ? (
          <p className="text-sm text-rust">{results}</p>
        ) : (
          <Results results={results} onReload={() => void load()} />
        )}
      </div>
    </details>
  );
}

function Results({ results: { people, bank, tallies }, onReload }: { results: HelpResults; onReload: () => void }) {
  const byId = new Map(tallies.map((t) => [t.id, t]));
  return (
    <div className="flex flex-col gap-6">
      <p className="text-sm text-muted">
        {people} {people === 1 ? "person has" : "people have"} answered.{" "}
        <button type="button" onClick={onReload} className="label text-muted hover:text-ink">
          Reload
        </button>
      </p>
      {bank.sections.map((s) => (
        <section key={s.id}>
          <h3 className="mb-2 text-sm font-medium">{s.title.en}</h3>
          <div className="grid gap-3 md:grid-cols-2">
            {bank.questions
              .filter((q) => q.section === s.id)
              .map((q) => (
                <Card key={q.id} q={q} t={byId.get(q.id)} />
              ))}
          </div>
        </section>
      ))}
    </div>
  );
}

function Bar({ label, value, max, shown }: { label: string; value: number; max: number; shown: string }) {
  return (
    <div className="grid grid-cols-[minmax(0,10rem)_1fr_3rem] items-center gap-2 text-xs">
      <span className="truncate text-muted" title={label}>
        {label}
      </span>
      <span className="h-1.5 overflow-hidden rounded-full bg-inset">
        <span className="block h-full rounded-full bg-accent" style={{ width: `${max ? (100 * value) / max : 0}%` }} />
      </span>
      <span className="text-right font-mono text-faint">{shown}</span>
    </div>
  );
}

function Card({ q, t }: { q: HelpQuestion; t?: HelpTally }) {
  if (!t) return null;
  const label = (id: string) => q.options.find((o) => o.id === id)?.en ?? id;
  const most = Math.max(1, ...t.options.map(([, n]) => n));
  return (
    <div className="flex flex-col gap-2 rounded-[8px] border border-line px-3 py-2.5">
      <p className="text-sm text-ink">{q.q.en}</p>
      <p className="label text-faint">
        {t.respondents} answered · {t.later} skipped · {t.declined} declined
      </p>
      {q.type === "rank"
        ? [...t.options].sort((a, b) => a[1] - b[1]).map(([id, place]) => <Bar key={id} label={label(id)} value={q.options.length + 1 - place} max={q.options.length} shown={place ? place.toFixed(1) : "–"} />)
        : t.options.map(([id, n]) => <Bar key={id} label={label(id)} value={n} max={most} shown={String(n)} />)}
      {t.numbers.length > 0 && (
        <>
          {t.numbers.map((n, i) => (
            <Bar key={i} label={String(i + (q.type === "scale" ? 1 : 0))} value={n} max={Math.max(1, ...t.numbers)} shown={String(n)} />
          ))}
          {t.mean !== null && <p className="label text-muted">mean {t.mean.toFixed(2)}{q.type === "nps" ? ` · NPS ${nps(t.numbers)}` : ""}</p>}
        </>
      )}
      {q.type === "pair" && q.pair && (
        <>
          <Bar label={`A: ${q.pair.a.en}`} value={t.picks[0]} max={Math.max(1, t.picks[0] + t.picks[1])} shown={String(t.picks[0])} />
          <Bar label={`B: ${q.pair.b.en}`} value={t.picks[1]} max={Math.max(1, t.picks[0] + t.picks[1])} shown={String(t.picks[1])} />
        </>
      )}
      {t.texts.length > 0 && (
        <details>
          <summary className="label cursor-pointer text-muted">{t.texts.length} written</summary>
          <ul className="mt-1.5 flex max-h-64 flex-col gap-1.5 overflow-y-auto text-xs">
            {t.texts.map(([text, day], i) => (
              <li key={i} className="border-l-2 border-line pl-2">
                <span className="whitespace-pre-wrap text-ink">{text}</span> <span className="text-faint">{day}</span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}

// Promoters (9–10) less detractors (0–6), as a share of everyone who answered.
function nps(numbers: number[]) {
  const all = numbers.reduce((a, b) => a + b, 0);
  if (!all) return 0;
  const promoters = (numbers[9] ?? 0) + (numbers[10] ?? 0);
  const detractors = numbers.slice(0, 7).reduce((a, b) => a + b, 0);
  return Math.round((100 * (promoters - detractors)) / all);
}
