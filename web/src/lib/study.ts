// The ```quiz and ```flashcards blocks a project reply may hold: parsed for the
// page to draw, and written out as plain Markdown for Word and .md downloads.

import type { Source } from "./types.ts";

export type Question = {
  q: string;
  // Absent for a short-answer question, whose answer is then text.
  options?: string[];
  answer: number | string;
  explain?: string;
  source?: number;
  page?: string;
  // The idea it tests, shared by questions on the same idea.
  topic?: string;
};

export type Quiz = { title: string; questions: Question[] };

export type Card = { front: string; back: string; source?: number; page?: string };

export type Deck = { title: string; cards: Card[] };

export const STUDY_LANGUAGES = ["quiz", "flashcards"] as const;
export type StudyKind = (typeof STUDY_LANGUAGES)[number];

const str = (v: unknown): string => (typeof v === "string" ? v.trim() : typeof v === "number" ? String(v) : "");

const page = (v: unknown): string | undefined => str(v) || undefined;

const source = (v: unknown): number | undefined => {
  const n = typeof v === "number" ? v : typeof v === "string" ? Number.parseInt(v.replace(/\D/g, ""), 10) : NaN;
  return Number.isInteger(n) && n > 0 ? n : undefined;
};

// Models write LaTeX in JSON with single backslashes, and "\frac" would read as
// a form feed and "\alpha" not at all: a backslash before a word, or before
// anything JSON cannot escape, is taken as LaTeX's own.
export function latexSafe(json: string): string {
  return json.replace(/\\(\\|u[0-9a-fA-F]{4}|[a-zA-Z]{2,}|[\s\S])/g, (whole, next: string) => {
    if (next === "\\" || /^u[0-9a-fA-F]{4}$/.test(next)) return whole;
    if (next.length === 1 && '"/bfnrt'.includes(next)) return whole;
    // "\nThe" is a newline before a word; "\nabla" is maths.
    if ("bfnrt".includes(next[0]) && !LATEX_ON_ESCAPE.test(next)) return whole;
    return `\\\\${next}`;
  });
}

const LATEX_ON_ESCAPE =
  /^(?:b(?:eta|ar|inom|f|m|oldsymbol|ig\w*|ullet|ot\w*|ackslash|egin|ox)|f(?:rac|orall|lat|box)|n(?:abla|eq?|u|ot|i|ewline|eg|leq|geq)|r(?:ight\w*|ho|angle|m|floor|ceil)|t(?:heta|au|imes|ext\w*|an|anh|ilde|o|op|riangle\w*|frac))$/;

// The repaired reading comes first: a clean parse may have read "\frac" as a form feed.
function parse(json: string): Record<string, unknown> | null {
  for (const attempt of [latexSafe(json), json]) {
    try {
      const value: unknown = JSON.parse(attempt);
      if (Array.isArray(value)) return { items: value };
      if (value && typeof value === "object") return value as Record<string, unknown>;
    } catch {}
  }
  return null;
}

export function parseQuiz(json: string): Quiz | null {
  const raw = parse(json);
  if (!raw) return null;
  const list = Array.isArray(raw.questions) ? raw.questions : Array.isArray(raw.items) ? raw.items : [];
  const questions: Question[] = [];
  for (const item of list as Record<string, unknown>[]) {
    if (!item || typeof item !== "object") continue;
    const q = str(item.q ?? item.question);
    if (!q) continue;
    const options = Array.isArray(item.options) ? item.options.map(str).filter(Boolean) : [];
    const base = { q, explain: str(item.explain ?? item.explanation) || undefined, source: source(item.source), page: page(item.page), topic: str(item.topic) || undefined };
    if (options.length >= 2) {
      let answer = typeof item.answer === "number" ? item.answer : NaN;
      if (Number.isNaN(answer)) {
        const given = str(item.answer);
        answer = options.findIndex((o) => o === given);
        if (answer < 0 && /^[A-Za-z]$/.test(given)) answer = given.toUpperCase().charCodeAt(0) - 65;
      }
      if (Number.isInteger(answer) && answer >= 0 && answer < options.length) questions.push({ ...base, options, answer });
      continue;
    }
    const answer = str(item.answer);
    if (answer) questions.push({ ...base, answer });
  }
  return questions.length ? { title: str(raw.title), questions } : null;
}

export function parseDeck(json: string): Deck | null {
  const raw = parse(json);
  if (!raw) return null;
  const list = Array.isArray(raw.cards) ? raw.cards : Array.isArray(raw.items) ? raw.items : [];
  const cards: Card[] = [];
  for (const item of list as Record<string, unknown>[]) {
    if (!item || typeof item !== "object") continue;
    const front = str(item.front ?? item.q);
    const back = str(item.back ?? item.a);
    if (front && back) cards.push({ front, back, source: source(item.source), page: page(item.page) });
  }
  return cards.length ? { title: str(raw.title), cards } : null;
}

/** Where a question or card came from: its cited passage, else only its page. */
export function citation(item: { source?: number; page?: string }, sources: Source[]): { url?: string; title?: string; page?: string } {
  const cited = item.source ? sources[item.source - 1] : undefined;
  if (cited) return { url: cited.url, title: cited.title, page: item.page };
  return { url: pageLink(item.page, sources), page: item.page };
}

// A page read whole has no passage to cite. When the reply's passages are all
// from one file, their printed pages and PDF pages give the offset to link it.
function pageLink(page: string | undefined, sources: Source[]): string | undefined {
  const printed = Number(page);
  if (!Number.isInteger(printed) || printed < 1) return undefined;
  const files = new Map<string, Set<number>>();
  for (const s of sources) {
    const at = s.url.match(/^(.*\/api\/files\/[^#]+)#page=(\d+)$/);
    const shown = s.title.match(/(\d+)(?:\s*\(OCR\))?$/);
    if (!at || !shown) continue;
    const offsets = files.get(at[1]) ?? new Set();
    offsets.add(Number(at[2]) - Number(shown[1]));
    files.set(at[1], offsets);
  }
  if (files.size !== 1) return undefined;
  const [[file, offsets]] = files;
  return offsets.size === 1 ? `${file}#page=${printed + [...offsets][0]}` : undefined;
}

const TOPIC_CHARS = 80;

/**
 * The topics a finished quiz showed to be weak, with a question on them missed,
 * and those it showed known, with every question on them right. A question with
 * no topic stands for its own.
 */
export function quizTopics(quiz: Quiz, right: boolean[]): { weak: string[]; strong: string[] } {
  const missed = new Map<string, boolean>();
  quiz.questions.forEach((q, i) => {
    const topic = (q.topic || q.q).split(/\s+/).join(" ").slice(0, TOPIC_CHARS);
    missed.set(topic, (missed.get(topic) ?? false) || !right[i]);
  });
  const all = [...missed];
  return { weak: all.filter(([, m]) => m).map(([t]) => t), strong: all.filter(([, m]) => !m).map(([t]) => t) };
}

/** How many questions or cards a block still being written holds so far. */
export function countSoFar(kind: StudyKind, partial: string): number {
  return (partial.match(kind === "quiz" ? /"(?:q|question)"\s*:/g : /"front"\s*:/g) ?? []).length;
}

const letter = (i: number) => String.fromCharCode(65 + i);

type Labels = { answers: string; page: (p: string) => string; front: string; back: string; sources?: Source[] };

function cite(item: { source?: number; page?: string }, labels: Labels): string {
  const url = item.source && labels.sources?.[item.source - 1]?.url;
  const number = item.source ? (url ? `[${item.source}](${url})` : `[${item.source}]`) : "";
  const bits = [number, item.page ? labels.page(item.page) : ""].filter(Boolean);
  return bits.length ? ` (${bits.join(", ")})` : "";
}

function quizMarkdown(quiz: Quiz, labels: Labels): string {
  const out: string[] = [];
  if (quiz.title) out.push(`### ${quiz.title}`, "");
  quiz.questions.forEach((q, i) => {
    out.push(`${i + 1}. ${q.q}`);
    q.options?.forEach((o, k) => out.push(`   - ${letter(k)}) ${o}`));
  });
  out.push("", `#### ${labels.answers}`, "");
  quiz.questions.forEach((q, i) => {
    const answer = typeof q.answer === "number" ? `${letter(q.answer)}) ${q.options?.[q.answer] ?? ""}` : q.answer;
    out.push(`${i + 1}. **${answer}**${q.explain ? ` ${q.explain}` : ""}${cite(q, labels)}`);
  });
  return out.join("\n");
}

const cell = (s: string) => s.replace(/\|/g, "\\|").replace(/\n+/g, " ");

function deckMarkdown(deck: Deck, labels: Labels): string {
  const out: string[] = [];
  if (deck.title) out.push(`### ${deck.title}`, "");
  out.push(`| ${labels.front} | ${labels.back} |`, "| --- | --- |");
  for (const c of deck.cards) out.push(`| ${cell(c.front)} | ${cell(c.back)}${cite(c, labels)} |`);
  return out.join("\n");
}

/** The reply with each study block written out as questions, answers or a table of cards. */
export function studyAsMarkdown(markdown: string, labels: Labels): string {
  return markdown.replace(/^```(quiz|flashcards)[^\n]*\n([\s\S]*?)^```[ \t]*$/gm, (whole, kind: StudyKind, body: string) => {
    if (kind === "quiz") {
      const quiz = parseQuiz(body);
      return quiz ? quizMarkdown(quiz, labels) : whole;
    }
    const deck = parseDeck(body);
    return deck ? deckMarkdown(deck, labels) : whole;
  });
}

// A research plan's cap for this many questions, of the cap for a full plan;
// the browser's copy of the server's `plan_cap` (#331).
export function planCap(full: number, questions: number): number {
  return (full * Math.min(Math.max(questions, 2), 8)) / 8;
}

// The cap of a full plan, as the server set it; plans drafted before #331 have none.
export function planFullCap(source: string): number | null {
  try {
    const cap = (JSON.parse(source) as { cap?: unknown }).cap;
    return typeof cap === "number" && cap > 0 ? cap : null;
  } catch {
    return null;
  }
}

// A drafted research plan's sub-questions; none when the block is broken.
export function parsePlan(source: string): string[] {
  try {
    const questions = (JSON.parse(source) as { questions?: unknown }).questions;
    return Array.isArray(questions) ? questions.filter((q): q is string => typeof q === "string" && !!q.trim()).slice(0, 10) : [];
  } catch {
    return [];
  }
}
