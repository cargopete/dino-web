"use client";

import { useEffect, useRef, useState } from "react";
import { api } from "@/lib/api";
import { type HelpAnswer, type HelpBank, type HelpPage, type HelpProgress, type HelpQuestion, type HelpValue, type Unlock, type Words, known, nextQuestion, possible, sectionProgress, unlocked } from "@/lib/help";
import { useI18n } from "@/lib/i18n";
import { IconChevron, IconClose } from "./Icons";

type Props = { onProgress: (p: HelpProgress) => void; onClose: () => void };
// What the card area shows besides a question.
type Pause = { kind: "said"; section: string } | { kind: "today" } | null;

const CHIP = "rounded-[8px] border px-3 py-2 text-left text-sm transition";
const QUIET = "label text-muted transition hover:text-ink";

export function HelpDancho({ onProgress, onClose }: Props) {
  const { t, lang } = useI18n();
  const dialog = useRef<HTMLDialogElement>(null);
  const [page, setPage] = useState<HelpPage | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [view, setView] = useState<"cards" | "list">("cards");
  // A question picked from the list to change; otherwise the next one is shown.
  const [picked, setPicked] = useState<string | null>(null);
  const [after, setAfter] = useState<string | undefined>(undefined);
  const [pause, setPause] = useState<Pause>(null);
  const [saving, setSaving] = useState(false);
  const [confirmAll, setConfirmAll] = useState(false);
  // The answer just deleted from the list, to put back.
  const [undo, setUndo] = useState<{ q: HelpQuestion; was: HelpAnswer } | null>(null);
  const say = (w: Words) => w[lang];

  useEffect(() => {
    const d = dialog.current;
    if (d && !d.open) d.showModal();
    api.help.get().then(setPage, (e: Error) => setFailed(e.message));
  }, []);

  useEffect(() => {
    if (page) onProgress(page.progress);
  }, [page, onProgress]);

  if (!page) {
    return (
      <Shell dialog={dialog} onClose={onClose}>
        <div className="grid flex-1 place-items-center p-8 text-muted">{failed ?? <span className="spinner" aria-label="…" />}</div>
      </Shell>
    );
  }

  const { bank, answers } = page;
  const current = picked ? bank.questions.find((q) => q.id === picked) ?? null : nextQuestion(bank, answers, after);

  const saved = (next: HelpPage, q: HelpQuestion, answeredNow: boolean) => {
    setPage(next);
    setFailed(null);
    setAfter(q.id);
    if (picked) {
      setPicked(null);
      setView("list");
      return;
    }
    const left = sectionProgress(next.bank, q.section, next.answers);
    if (answeredNow && left.done === left.total && next.said.some((s) => s.section === q.section)) setPause({ kind: "said", section: q.section });
  };

  const run = async (q: HelpQuestion, call: () => Promise<HelpPage>, answeredNow: boolean, guess?: HelpAnswer) => {
    setSaving(true);
    setUndo(null);
    const before = page;
    // Shown straight away; the server's count replaces it, or the old one comes back on failure.
    if (guess) {
      setAfter(q.id);
      const fresh = page.answers[q.id]?.status !== "answered" && guess.status === "answered";
      setPage({ ...page, answers: { ...page.answers, [q.id]: guess }, progress: { ...page.progress, answered: page.progress.answered + (fresh ? 1 : 0) } });
    }
    try {
      saved(await call(), q, answeredNow);
      return true;
    } catch {
      setPage(before);
      setFailed(t.helpFailed);
      return false;
    } finally {
      setSaving(false);
    }
  };
  const answering = (status: HelpAnswer["status"], value: HelpValue | null): HelpAnswer => ({ status, value, updated_at: new Date().toISOString() });

  const percent = known(page.progress);
  const header = (
    <div className="flex flex-col gap-2 border-b border-line px-5 pt-4 pb-3">
      <div className="flex items-center gap-3">
        <h2 id="help-title" className="flex-1 text-[1.05rem] font-medium">
          {t.helpTitle}
        </h2>
        <div className="flex rounded-[6px] border border-line text-xs" role="tablist">
          {(["cards", "list"] as const).map((v) => (
            <button
              key={v}
              type="button"
              role="tab"
              aria-selected={view === v}
              onClick={() => {
                setView(v);
                setPicked(null);
                setPause(null);
              }}
              className={`px-2.5 py-1 ${view === v ? "bg-inset text-ink" : "text-muted hover:text-ink"}`}
            >
              {v === "cards" ? t.helpCards : t.helpList}
            </button>
          ))}
        </div>
        <button type="button" onClick={() => dialog.current?.close()} aria-label={t.close} className="grid size-8 place-items-center rounded-[6px] text-muted hover:text-ink">
          <IconClose />
        </button>
      </div>
      <div className="flex items-center gap-3">
        <div className="h-1.5 flex-1 overflow-hidden rounded-full bg-inset" aria-hidden="true">
          <div className="h-full rounded-full bg-accent transition-all duration-500" style={{ width: `${percent}%` }} />
        </div>
        <span className="label shrink-0 text-muted">{t.helpKnows(percent)}</span>
      </div>
    </div>
  );

  let body;
  if (view === "list") {
    body = (
      <div className="flex-1 overflow-y-auto px-5 py-4">
        {bank.sections.map((section) => {
          const shown = bank.questions.filter((q) => q.section === section.id && possible(bank, q, answers));
          if (!shown.length) return null;
          const { done, total } = sectionProgress(bank, section.id, answers);
          return (
            <details key={section.id} className="group mb-3 rounded-[10px] border border-line">
              <summary className="flex cursor-pointer list-none items-center gap-2 px-3 py-2.5 select-none [&::-webkit-details-marker]:hidden">
                <IconChevron width={14} height={14} className="shrink-0 text-faint transition-transform group-open:rotate-90" />
                <span className="flex-1 text-sm font-medium">{say(section.title)}</span>
                {section.sensitive && <span className="label text-faint">{t.helpOptional}</span>}
                <span className="label text-faint">{t.helpProgress(done, total)}</span>
              </summary>
              <ul className="flex flex-col border-t border-line">
                {shown.map((q) =>
                  !unlocked(bank, q, answers) ? (
                    <li key={q.id} className="border-b border-line px-3 py-2.5 last:border-b-0">
                      <p className="text-sm text-faint">{say(q.q)}</p>
                      <p className="mt-0.5 text-xs text-faint">{t.helpLocked(gateOf(bank, q, answers, lang))}</p>
                    </li>
                  ) : (
                  <li key={q.id} className="flex items-start gap-3 border-b border-line px-3 py-2.5 last:border-b-0">
                    <div className="min-w-0 flex-1">
                      <p className="text-sm text-ink">{say(q.q)}</p>
                      <p className="mt-0.5 truncate text-xs text-muted">{shownAnswer(q, answers[q.id], lang, t)}</p>
                    </div>
                    <button
                      type="button"
                      onClick={() => {
                        setPicked(q.id);
                        setPause(null);
                        setView("cards");
                      }}
                      className={QUIET}
                    >
                      {t.helpEdit}
                    </button>
                    {answers[q.id] && (
                      <button
                        type="button"
                        disabled={saving}
                        onClick={() => {
                          const was = answers[q.id];
                          void run(q, () => api.help.forget(q.id), false).then((ok) => ok && setUndo({ q, was }));
                        }}
                        className={`${QUIET} hover:text-rust`}
                      >
                        {t.helpForget}
                      </button>
                    )}
                  </li>
                  ),
                )}
              </ul>
            </details>
          );
        })}
        {undo && (
          <p role="status" className="mb-3 flex items-center gap-3 rounded-[8px] border border-line px-3 py-2 text-sm text-muted">
            <span className="flex-1">{t.helpForgotten}</span>
            <button
              type="button"
              disabled={saving}
              onClick={() => {
                const { q, was } = undo;
                void run(q, () => (was.status === "answered" && was.value ? api.help.answer(q.id, was.value) : api.help.put(q.id, was.status === "never" ? "never" : "later")), false);
              }}
              className="text-accent underline underline-offset-4"
            >
              {t.helpUndo}
            </button>
          </p>
        )}
        <p className="mt-4 text-xs leading-relaxed text-muted">{t.helpHow}</p>
        <div className="mt-3 flex flex-wrap items-center gap-3">
          {confirmAll ? (
            <>
              <span className="text-sm text-ink">{t.helpForgetAllAsk}</span>
              <button
                type="button"
                onClick={() => {
                  setConfirmAll(false);
                  void api.help.forgetAll().then(setPage, () => setFailed(t.helpFailed));
                }}
                className="rounded-[6px] border border-rust px-3 py-1 text-sm text-rust"
              >
                {t.helpForgetAll}
              </button>
              <button type="button" onClick={() => setConfirmAll(false)} className={QUIET}>
                {t.cancel}
              </button>
            </>
          ) : (
            <button type="button" onClick={() => setConfirmAll(true)} className={`${QUIET} hover:text-rust`}>
              {t.helpForgetAll}
            </button>
          )}
        </div>
      </div>
    );
  } else if (pause?.kind === "said") {
    const section = bank.sections.find((s) => s.id === pause.section);
    body = (
      <Centre>
        <p className="kicker mb-2">{section && say(section.title)}</p>
        <p className="mb-3 text-[1.05rem] text-ink">{t.helpNowWill}…</p>
        <ul className="mb-6 flex list-disc flex-col gap-1.5 pl-5 text-sm text-ink">
          {page.said
            .filter((s) => s.section === pause.section)
            .map((s, i) => (
              <li key={i}>{s[lang]}</li>
            ))}
        </ul>
        <button type="button" autoFocus onClick={() => setPause(null)} className="w-fit rounded-[6px] border border-accent px-4 py-1.5 text-sm text-accent hover:bg-accent hover:text-bg">
          {t.helpNext}
        </button>
      </Centre>
    );
  } else if (pause?.kind === "today" || !current) {
    body = (
      <Centre>
        <p className="mb-6 text-[1.05rem] text-ink">{!current ? t.helpAllDone : failed ? t.helpDoneUnsaved : t.helpDoneToday}</p>
        <button type="button" autoFocus onClick={() => dialog.current?.close()} className="w-fit rounded-[6px] border border-line-hi px-4 py-1.5 text-sm text-ink hover:border-accent hover:text-accent">
          {t.close}
        </button>
      </Centre>
    );
  } else {
    const section = bank.sections.find((s) => s.id === current.section);
    const { done, total } = sectionProgress(bank, current.section, answers);
    body = (
      <div className="flex flex-1 flex-col overflow-y-auto px-5 py-5">
        <div className="mx-auto flex w-full max-w-xl flex-1 flex-col">
          <p className="kicker mb-3 flex items-center gap-2">
            <span>{section && say(section.title)}</span>
            <span className="text-faint">{t.helpProgress(done, total)}</span>
            {current.optional && <span className="text-faint">· {t.helpOptional}</span>}
          </p>
          <p className="mb-1 text-[1.15rem] leading-snug font-medium text-ink">{say(current.q)}</p>
          {current.hint && <p className="mb-2 text-sm text-muted">{say(current.hint)}</p>}
          <div className="mt-3">
            <Ask key={current.id} question={current} given={answers[current.id]?.value ?? null} busy={saving} onAnswer={(value) => void run(current, () => api.help.answer(current.id, value), true, answering("answered", value))} />
          </div>
          {failed && <p role="alert" className="mt-3 text-sm text-rust">{failed}</p>}
          <div className="mt-auto flex flex-wrap items-center gap-x-5 gap-y-2 border-t border-line pt-4">
            <button type="button" disabled={saving} onClick={() => void run(current, () => api.help.put(current.id, "later"), false, answering("later", null))} className={QUIET}>
              {t.helpSkip}
            </button>
            <button type="button" disabled={saving} onClick={() => void run(current, () => api.help.put(current.id, "never"), false, answering("never", null))} className={QUIET}>
              {t.helpNever}
            </button>
            <button type="button" onClick={() => setPause({ kind: "today" })} className={`${QUIET} ml-auto`}>
              {t.helpEnough}
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <Shell dialog={dialog} onClose={onClose}>
      {header}
      {body}
    </Shell>
  );
}

function Shell({ dialog, onClose, children }: { dialog: React.RefObject<HTMLDialogElement | null>; onClose: () => void; children: React.ReactNode }) {
  return (
    <dialog
      ref={dialog}
      onClose={onClose}
      aria-labelledby="help-title"
      className="m-auto flex h-[min(44rem,calc(100dvh-2rem))] w-[calc(100%-2rem)] max-w-2xl flex-col rounded-[12px] border border-line-hi bg-elev p-0 text-ink shadow-lg shadow-black/20 backdrop:bg-bg/70 [&:not([open])]:hidden"
    >
      {children}
    </dialog>
  );
}

function Centre({ children }: { children: React.ReactNode }) {
  return <div className="mx-auto flex w-full max-w-xl flex-1 flex-col justify-center px-5 py-8">{children}</div>;
}

type Strings = ReturnType<typeof useI18n>["t"];

// The question still to be answered before `q` is shown.
function gateOf(bank: HelpBank, q: HelpQuestion, answers: Record<string, HelpAnswer>, lang: "bg" | "en"): string {
  const section = bank.sections.find((s) => s.id === q.section);
  const met = (u: Unlock) => answers[u.question]?.status === "answered" && (answers[u.question].value?.choices ?? []).some((c) => u.any.includes(c));
  const unlock = section?.unlock && !met(section.unlock) ? section.unlock : q.unlock;
  return (unlock && bank.questions.find((g) => g.id === unlock.question)?.q[lang]) ?? "";
}

function shownAnswer(q: HelpQuestion, a: HelpAnswer | undefined, lang: "bg" | "en", t: Strings): string {
  if (!a) return t.helpUnanswered;
  if (a.status === "later") return t.helpSkipped;
  if (a.status === "never" || !a.value) return t.helpDeclined;
  const v = a.value;
  const label = (id: string) => q.options.find((o) => o.id === id)?.[lang] ?? id;
  if (v.choices) return [...v.choices.map(label), ...(v.other ? [v.other] : [])].join(", ");
  if (v.order) return v.order.map(label).join(" › ");
  if (v.number !== undefined) return q.type === "scale" ? `${v.number} / 5` : `${v.number} / 10`;
  if (v.pick && q.pair) return `„${q.pair[v.pick][lang].slice(0, 80)}…“`;
  return v.text ?? "";
}

function Ask({ question: q, given, busy, onAnswer }: { question: HelpQuestion; given: HelpValue | null; busy: boolean; onAnswer: (v: HelpValue) => void }) {
  const { t, lang } = useI18n();
  const [choices, setChoices] = useState<string[]>(given?.choices ?? []);
  const [other, setOther] = useState(given?.other ?? "");
  const [writing, setWriting] = useState(!!given?.other);
  const [text, setText] = useState(given?.text ?? "");
  const [order, setOrder] = useState<string[]>(given?.order ?? q.options.map((o) => o.id));
  const say = (w: Words) => w[lang];
  const next = (disabled: boolean, value: () => HelpValue) => (
    <button type="button" disabled={busy || disabled} onClick={() => onAnswer(value())} className="mt-4 w-fit rounded-[6px] border border-accent px-4 py-1.5 text-sm text-accent transition hover:bg-accent hover:text-bg disabled:border-line disabled:text-faint disabled:hover:bg-transparent">
      {t.helpNext}
    </button>
  );
  const on = (id: string) => choices.includes(id);
  const chip = (active: boolean) => `${CHIP} ${active ? "border-accent bg-wash-blue text-ink" : "border-line text-ink hover:border-line-hi"}`;
  const otherChip = q.other && (
    <button type="button" aria-pressed={writing} onClick={() => setWriting((w) => !w)} className={chip(writing)}>
      {t.helpOtherChip}
    </button>
  );
  const otherBox = q.other && writing && (
    <input
      autoFocus
      value={other}
      onChange={(e) => setOther(e.target.value)}
      placeholder={t.helpOther}
      maxLength={2000}
      className="mt-3 w-full rounded-[8px] border border-line bg-bg px-3 py-2 text-sm text-ink placeholder:text-faint focus:border-accent focus:outline-none"
    />
  );

  switch (q.type) {
    case "single":
    case "yesno":
      return (
        <div>
          <div className={`grid gap-2 ${q.type === "yesno" ? "grid-cols-2" : "sm:grid-cols-2"}`}>
            {q.options.map((o) => (
              <button key={o.id} type="button" disabled={busy} onClick={() => onAnswer({ choices: [o.id] })} className={chip(on(o.id))}>
                {o[lang]}
              </button>
            ))}
            {otherChip}
          </div>
          {otherBox}
          {q.other && other.trim() && next(false, () => ({ choices: [], other: other.trim() }))}
        </div>
      );
    case "multi":
      return (
        <div>
          <p className="mb-2 text-xs text-muted">{t.helpPickMany}</p>
          <div className="flex flex-wrap gap-2">
            {q.options.map((o) => (
              <button key={o.id} type="button" aria-pressed={on(o.id)} onClick={() => setChoices((c) => (c.includes(o.id) ? c.filter((x) => x !== o.id) : [...c, o.id]))} className={chip(on(o.id))}>
                {o[lang]}
              </button>
            ))}
            {otherChip}
          </div>
          {otherBox}
          {next(!choices.length && !other.trim(), () => ({ choices, other: other.trim() || null }))}
        </div>
      );
    case "scale":
    case "nps": {
      const [low, high] = q.type === "scale" ? [1, 5] : [0, 10];
      return (
        <div className="w-fit max-w-full">
          <div className="flex flex-wrap gap-1.5">
            {Array.from({ length: high - low + 1 }, (_, i) => low + i).map((n) => (
              <button key={n} type="button" disabled={busy} onClick={() => onAnswer({ number: n })} className={`${chip(given?.number === n)} grid min-w-10 place-items-center font-mono`}>
                {n}
              </button>
            ))}
          </div>
          {(q.min || q.max) && (
            <div className="mt-1.5 flex justify-between gap-4 text-xs text-muted">
              <span>{q.min && `${low} = ${say(q.min)}`}</span>
              <span className="text-right">{q.max && `${high} = ${say(q.max)}`}</span>
            </div>
          )}
        </div>
      );
    }
    case "text":
      return (
        <div>
          <textarea
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder={t.helpWrite}
            rows={4}
            maxLength={2000}
            autoFocus
            className="w-full resize-y rounded-[8px] border border-line bg-bg px-3 py-2 text-sm text-ink placeholder:text-faint focus:border-accent focus:outline-none"
          />
          {next(!text.trim(), () => ({ text: text.trim() }))}
        </div>
      );
    case "rank":
      return (
        <div>
          <p className="mb-2 text-xs text-muted">{t.helpRankHint}</p>
          <ol className="flex flex-col gap-1.5">
            {order.map((id, i) => {
              const move = (by: number) =>
                setOrder((o) => {
                  const next = [...o];
                  [next[i], next[i + by]] = [next[i + by], next[i]];
                  return next;
                });
              return (
                <li key={id} className="flex items-center gap-2 rounded-[8px] border border-line px-3 py-1.5 text-sm">
                  <span className="w-5 font-mono text-xs text-faint">{i + 1}</span>
                  <span className="flex-1">{q.options.find((o) => o.id === id)?.[lang]}</span>
                  <button type="button" disabled={i === 0} onClick={() => move(-1)} aria-label={t.helpUp} className="grid size-7 place-items-center rounded text-muted hover:text-ink disabled:opacity-30">
                    <IconChevron width={14} height={14} className="-rotate-90" />
                  </button>
                  <button type="button" disabled={i === order.length - 1} onClick={() => move(1)} aria-label={t.helpDown} className="grid size-7 place-items-center rounded text-muted hover:text-ink disabled:opacity-30">
                    <IconChevron width={14} height={14} className="rotate-90" />
                  </button>
                </li>
              );
            })}
          </ol>
          {next(false, () => ({ order }))}
        </div>
      );
    case "pair":
      return q.pair ? (
        <div className="grid gap-3 sm:grid-cols-2">
          {(["a", "b"] as const).map((side) => (
            <button key={side} type="button" disabled={busy} onClick={() => onAnswer({ pick: side })} className={`${chip(given?.pick === side)} flex flex-col gap-3`}>
              <span className="text-sm leading-relaxed whitespace-pre-line">{say(q.pair![side])}</span>
              <span className="label mt-auto text-accent">{t.helpThisOne}</span>
            </button>
          ))}
        </div>
      ) : null;
  }
}
