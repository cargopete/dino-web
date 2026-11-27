"use client";

import Link from "next/link";
import { DinoMark } from "./DinoMark";
import { useRouter } from "next/navigation";
import { useEffect, useRef, useState } from "react";
import { chorusMakers } from "@/lib/chorusMakers";
import { ApiError, api, askChorus, chorusModels, chorusSummary, chorusToChat, type ChorusEvent, type ChorusModel } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { LangToggle } from "./LangToggle";
import { Markdown } from "./Markdown";

type Phase = "ready" | "waiting" | "asking" | "thinking" | "searching" | "answering" | "reading" | "writing" | "done" | "failed";
type Card = { text: string; phase: Phase; started: number; ended: number; cost: number | null; error: string | null };
type Gate = { kind: "loading" } | { kind: "out" } | { kind: "off" } | { kind: "ok"; models: ChorusModel[] };

const SUMMARY = "summary";
// The summary leads with the figure, which goes in the meter rather than the prose.
const AGREEMENT = /^\s*\**\s*(?:Agreement|Съгласие):?\s*\**\s*(\d{1,3})\s*%\**[^\n]*\n?/i;
const blank = (phase: Phase): Card => ({ text: "", phase, started: 0, ended: 0, cost: null, error: null });
const live = (phase: Phase) => phase !== "ready" && phase !== "done" && phase !== "failed";
const cyrillic = (text: string) => (/[Ѐ-ӿ]/.test(text) ? "bg" : undefined);

export function Chorus() {
  const { t } = useI18n();
  const [gate, setGate] = useState<Gate>({ kind: "loading" });
  const [question, setQuestion] = useState("");
  const [asked, setAsked] = useState<string | null>(null);
  const [cards, setCards] = useState<Record<string, Card>>({});
  const [error, setError] = useState<string | null>(null);
  const [running, setRunning] = useState(false);
  const [now, setNow] = useState(0);
  const [moving, setMoving] = useState(false);
  const router = useRouter();
  const controller = useRef<AbortController | null>(null);

  useEffect(() => {
    (async () => {
      // One retry: a release restarts the API for a few seconds, and a visit then saw "not available".
      for (let attempt = 0; ; attempt++) {
        try {
          await api.me();
          setGate({ kind: "ok", models: await chorusModels() });
          return;
        } catch (e) {
          const out = e instanceof ApiError && e.status === 401;
          if (out || attempt > 0) return setGate(out ? { kind: "out" } : { kind: "off" });
          await new Promise((done) => setTimeout(done, 2000));
        }
      }
    })();
    return () => controller.current?.abort();
  }, []);

  useEffect(() => {
    if (!running) return;
    const timer = setInterval(() => setNow(performance.now()), 1000);
    return () => clearInterval(timer);
  }, [running]);

  if (gate.kind === "loading") return <main className="min-h-dvh bg-bg" />;
  if (gate.kind !== "ok")
    return (
      <main className="mx-auto grid min-h-dvh max-w-xl place-content-center gap-4 px-4 text-center">
        <p className="text-muted">{gate.kind === "out" ? t.chorusSignIn : t.chorusOff}</p>
        <Link href="/" className="label text-accent">
          {t.chorusBack}
        </Link>
      </main>
    );
  const models = gate.models;

  const update = (id: string, change: (card: Card) => Partial<Card>) =>
    setCards((all) => (all[id] ? { ...all, [id]: { ...all[id], ...change(all[id]) } } : all));

  const fail = (e: unknown) => {
    const code = e instanceof ApiError ? e.code : null;
    // A dropped fetch is a TypeError in every browser, worded by the browser ("Load failed").
    setError(
      code === "daily_limit"
        ? t.chorusLimit
        : code === "consent_required"
          ? t.consentRequired
          : e instanceof TypeError
            ? t.chorusDropped
            : (e as Error).message,
    );
  };

  const follow = async (events: AsyncGenerator<ChorusEvent>) => {
    try {
      for await (const e of events) {
        const at = performance.now();
        const summary = e.model === SUMMARY;
        if (summary) update(SUMMARY, (c) => (c.phase === "waiting" ? { phase: "reading", started: at } : {}));
        if (e.kind === "thinking" || e.kind === "searching") {
          const phase = e.kind;
          update(e.model, () => ({ phase }));
        }
        else if (e.kind === "text")
          update(e.model, (c) => ({ phase: summary ? "writing" : "answering", text: c.text + e.text }));
        else if (e.kind === "cost") update(e.model, () => ({ cost: Number(e.text) }));
        else if (e.kind === "done") update(e.model, () => ({ phase: "done", ended: at }));
        // The raw error is in the server's log with the run id; the page says it plainly.
        else if (e.kind === "error") {
          const limit = !summary && /usage limit|rate limit|quota/i.test(e.text);
          update(e.model, () => ({ phase: "failed", ended: at, error: summary ? t.chorusSummaryFailed : limit ? t.chorusModelLimit : t.chorusModelFailed }));
        }
        else if (e.kind === "reset") update(e.model, () => ({ phase: "reading", text: "", error: null }));
      }
    } catch (e) {
      if ((e as Error).name === "AbortError") return;
      fail(e);
    } finally {
      const at = performance.now();
      setCards((all) =>
        Object.fromEntries(
          Object.entries(all).map(([id, c]) => [id, live(c.phase) ? { ...c, phase: "failed", ended: at, error: c.error ?? (id === SUMMARY ? t.chorusSummaryFailed : t.chorusCut) } : c]),
        ),
      );
      setRunning(false);
    }
  };

  const fresh = () => {
    controller.current?.abort();
    const abort = new AbortController();
    controller.current = abort;
    const start = performance.now();
    setError(null);
    setNow(start);
    setRunning(true);
    return { signal: abort.signal, start };
  };

  const ask = async () => {
    const q = question.trim();
    if (!q || running) return;
    const { signal, start } = fresh();
    setAsked(q);
    setCards({
      ...Object.fromEntries(models.map((m) => [m.id, { ...blank("asking"), started: start }])),
      [SUMMARY]: blank("waiting"),
    });
    await follow(askChorus(q, signal));
  };

  const answers = models
    .filter((m) => cards[m.id]?.phase === "done" && cards[m.id].text.trim())
    .map((m) => ({ name: m.name, text: cards[m.id].text }));

  const summarise = async () => {
    if (!asked || running || answers.length < 2) return;
    const { signal, start } = fresh();
    setCards((all) => ({ ...all, [SUMMARY]: { ...blank("reading"), started: start } }));
    await follow(chorusSummary(asked, answers, signal));
  };

  const carryOn = async () => {
    if (!asked || running || moving || !answers.length) return;
    setMoving(true);
    try {
      const done = cards[SUMMARY]?.phase === "done" ? cards[SUMMARY].text : null;
      const chat = await chorusToChat(asked, answers, done);
      router.push(`/#${chat.id}`);
    } catch (e) {
      fail(e);
      setMoving(false);
    }
  };

  const total = Object.values(cards).reduce((sum, c) => sum + (c.cost ?? 0), 0);
  const priced = Object.values(cards).some((c) => c.cost !== null);
  const summary = cards[SUMMARY];

  return (
    <main className="mx-auto max-w-[96rem] px-4 pt-8 pb-16 sm:pt-12">
      <div className="mb-6 flex items-center justify-between gap-4">
        <Link href="/" className="label flex items-center gap-2 text-muted hover:text-ink">
          <DinoMark size={28} />
          <span>← {t.chorusBack}</span>
        </Link>
        <LangToggle />
      </div>
      <p className="label mb-2 text-accent">{t.chorus}</p>
      <h1 className="mb-2 max-w-[20ch] text-[clamp(1.8rem,5vw,3rem)] leading-tight font-semibold tracking-tight">
        {t.chorusTitle(models.length)}
      </h1>
      <p className="mb-4 max-w-[60ch] text-muted">{t.chorusBody}</p>
      <div role="note" className="mb-6 max-w-[60ch] rounded-[10px] border border-rust/40 bg-wash-rust px-4 py-3 text-sm text-ink">
        <p className="label mb-1 text-rust">{t.chorusExpensive}</p>
        <p>{t.chorusCostWarning(models.length + 1)}</p>
        <p className="mt-1 text-muted">{t.chorusWhere(chorusMakers(models.map((m) => m.name)))}</p>
      </div>

      <form
        className="mb-8 grid gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          void ask();
        }}
      >
        <label htmlFor="chorus-q" className="label text-faint">
          {t.chorusQuestion}
        </label>
        <textarea
          id="chorus-q"
          value={question}
          lang={cyrillic(question)}
          spellCheck
          onChange={(e) => setQuestion(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
              e.preventDefault();
              void ask();
            }
          }}
          placeholder={t.chorusPlaceholder}
          maxLength={8000}
          className="min-h-28 w-full resize-y rounded-[10px] border border-line-hi bg-elev px-4 py-3 text-ink focus-visible:outline-2 focus-visible:outline-accent"
        />
        <div className="flex flex-wrap items-center gap-3">
          <button
            type="submit"
            disabled={running || !question.trim()}
            className="label rounded-[6px] bg-person px-5 py-3 text-bg disabled:bg-inset disabled:text-muted"
          >
            {t.chorusAsk}
          </button>
          <span className="label text-faint">Ctrl + Enter</span>
        </div>
      </form>

      {error && <p className="mb-6 rounded-[10px] bg-wash-rust px-4 py-3 text-rust">{error}</p>}

      {asked && (
        <>
          <p lang={cyrillic(asked)} className="mb-4 border-l-2 border-accent py-1 pl-4 whitespace-pre-wrap">
            {asked}
          </p>
          {priced && (
            <p className={`label mb-6 ${running ? "text-muted" : "text-ink"}`}>
              {running ? t.chorusSoFar(total) : t.chorusCost(total)}
            </p>
          )}
        </>
      )}

      {summary && <SummaryCard card={summary} now={now} />}
      {asked && !running && answers.length > 0 && (
        <div className="mb-6 flex flex-wrap gap-3">
          {summary?.phase === "failed" && answers.length >= 2 && (
            <button type="button" onClick={() => void summarise()} className="label rounded-[6px] bg-person px-4 py-2 text-bg">
              {t.chorusRetry}
            </button>
          )}
          <button
            type="button"
            onClick={() => void carryOn()}
            disabled={moving}
            className="label rounded-[6px] border border-line-hi px-4 py-2 text-ink hover:bg-inset disabled:text-muted"
          >
            {t.chorusToChat}
          </button>
        </div>
      )}

      <section className="grid items-start gap-4 [grid-template-columns:repeat(auto-fill,minmax(min(100%,340px),1fr))]" aria-live="polite">
        {models.map((m) => (
          <ModelCard key={m.id} name={m.name} search={m.search !== false} card={cards[m.id] ?? blank("ready")} now={now} />
        ))}
      </section>
      <p className="label mt-10 border-t border-line pt-4 text-faint">{t.chorusFooter}</p>
    </main>
  );
}

function State({ card, now }: { card: Card; now: number }) {
  const { t } = useI18n();
  // The clock ticks once a second, so it can read earlier than a phase that just began.
  const secs = (Math.max(0, (card.ended || now) - card.started) / 1000).toFixed(card.ended ? 1 : 0);
  const cost = card.cost !== null ? ` · $${card.cost.toFixed(3)}` : "";
  const label =
    card.phase === "ready" || card.phase === "waiting"
      ? t.chorusPhase[card.phase]
      : `${t.chorusPhase[card.phase]} · ${secs}s${card.ended ? cost : ""}`;
  const tone =
    card.phase === "done" ? "bg-wash-green text-ok" : card.phase === "failed" ? "bg-wash-rust text-rust" : live(card.phase) ? "bg-wash-blue text-accent-ink" : "bg-inset text-muted";
  return <span className={`label shrink-0 rounded-[4px] px-2 py-0.5 whitespace-nowrap ${tone}`}>{label}</span>;
}

function Body({ card, text }: { card: Card; text: string }) {
  const { t } = useI18n();
  if (card.error && !text) return <p className="font-mono text-sm break-words text-rust">{card.error}</p>;
  if (!text) return <p className="text-muted italic">{card.phase === "ready" ? t.chorusIdle : card.phase === "waiting" ? t.chorusWaitAll : t.chorusAsking}</p>;
  return (
    <div lang={cyrillic(text)} className="hyphens-auto break-words">
      <Markdown text={text} streaming={live(card.phase)} />
      {card.error && <p className="mt-2 font-mono text-sm text-rust">{card.error}</p>}
    </div>
  );
}

function ModelCard({ name, search, card, now }: { name: string; search: boolean; card: Card; now: number }) {
  const { t } = useI18n();
  return (
    <article className="min-h-36 rounded-[10px] border border-line bg-elev px-5 pt-5 pb-4">
      <header className="mb-3 flex items-baseline justify-between gap-3 border-b border-line pb-3">
        <h2 className="label text-accent">
          {name}
          {!search && <span className="text-faint"> · {t.chorusNoSearch}</span>}
        </h2>
        <State card={card} now={now} />
      </header>
      <Body card={card} text={card.text} />
    </article>
  );
}

function SummaryCard({ card, now }: { card: Card; now: number }) {
  const { t } = useI18n();
  const found = card.text.match(AGREEMENT);
  const pct = found ? Math.min(100, Number(found[1])) : null;
  const text = found ? card.text.slice(found[0].length) : card.text;
  return (
    <article className="mb-4 rounded-[10px] border border-l-2 border-line-hi border-l-accent bg-elev px-5 pt-5 pb-4" aria-live="polite">
      <header className="mb-3 flex items-baseline justify-between gap-3 border-b border-line pb-3">
        <h2 className="label text-accent">{t.chorusSummary}</h2>
        <State card={card} now={now} />
      </header>
      {pct !== null && (
        <div className="mb-4 flex items-center gap-3">
          <span className="min-w-[4ch] text-3xl leading-none font-semibold tracking-tight">{pct}%</span>
          <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-inset">
            <div className="h-full bg-accent transition-[width] duration-500" style={{ width: `${pct}%` }} />
          </div>
          <span className="label text-muted">{t.chorusAgreement}</span>
        </div>
      )}
      <Body card={card} text={text} />
    </article>
  );
}
