// The Help Dancho questions as the server sends them, and which one comes next.

export type Words = { bg: string; en: string };
export type Unlock = { question: string; any: string[] };
export type HelpSection = { id: string; title: Words; sensitive: boolean; unlock: Unlock | null };
export type HelpChoice = { id: string; bg: string; en: string; says: Words | null };
export type HelpKind = "single" | "multi" | "scale" | "nps" | "text" | "yesno" | "rank" | "pair";
export type HelpQuestion = {
  id: string;
  section: string;
  v: number;
  type: HelpKind;
  q: Words;
  hint: Words | null;
  options: HelpChoice[];
  other: boolean;
  optional: boolean;
  unlock: Unlock | null;
  profile: boolean;
  min: Words | null;
  max: Words | null;
  pair: { a: Words; b: Words } | null;
};
export type HelpBank = { version: number; sections: HelpSection[]; questions: HelpQuestion[] };
export type HelpValue = { choices?: string[]; other?: string | null; number?: number; text?: string; order?: string[]; pick?: "a" | "b" };
export type HelpAnswer = { status: "answered" | "later" | "never"; value: HelpValue | null; updated_at: string };
export type HelpProgress = { answered: number; declined: number; total: number };
export type HelpSaid = { section: string; bg: string; en: string };
export type HelpPage = { bank: HelpBank; answers: Record<string, HelpAnswer>; progress: HelpProgress; said: HelpSaid[] };

const open = (unlock: Unlock | null, answers: Record<string, HelpAnswer>) => {
  if (!unlock) return true;
  const a = answers[unlock.question];
  return a?.status === "answered" && (a.value?.choices ?? []).some((c) => unlock.any.includes(c));
};

export function unlocked(bank: HelpBank, q: HelpQuestion, answers: Record<string, HelpAnswer>): boolean {
  const section = bank.sections.find((s) => s.id === q.section);
  return !!section && open(section.unlock, answers) && open(q.unlock, answers);
}

// Shown now or still able to be: no answer so far has ruled it out. The server counts its total the same way.
export function possible(bank: HelpBank, q: HelpQuestion, answers: Record<string, HelpAnswer>): boolean {
  const may = (unlock: Unlock | null): boolean => {
    if (!unlock) return true;
    const a = answers[unlock.question];
    if (a?.status === "answered") return (a.value?.choices ?? []).some((c) => unlock.any.includes(c));
    if (a?.status === "never") return false;
    const gate = bank.questions.find((g) => g.id === unlock.question);
    return !gate || possible(bank, gate, answers);
  };
  const section = bank.sections.find((s) => s.id === q.section);
  return !!section && may(section.unlock) && may(q.unlock);
}

// Unmet questions in the bank's order, then those put off for later, oldest first.
export function nextQuestion(bank: HelpBank, answers: Record<string, HelpAnswer>, after?: string): HelpQuestion | null {
  const shown = bank.questions.filter((q) => unlocked(bank, q, answers));
  const fresh = shown.filter((q) => !answers[q.id]);
  if (fresh.length) return fresh[0];
  const later = shown
    .filter((q) => answers[q.id]?.status === "later" && q.id !== after)
    .sort((a, b) => answers[a.id].updated_at.localeCompare(answers[b.id].updated_at));
  return later[0] ?? null;
}

export function sectionProgress(bank: HelpBank, section: string, answers: Record<string, HelpAnswer>) {
  const shown = bank.questions.filter((q) => q.section === section && possible(bank, q, answers));
  const done = shown.filter((q) => unlocked(bank, q, answers) && answers[q.id] && answers[q.id].status !== "later");
  return { done: done.length, total: shown.length };
}

// The share of shown questions answered, as "Dancho knows you N%".
export const known = (p: HelpProgress) => (p.total ? Math.round((100 * p.answered) / p.total) : 0);

export type HelpTally = {
  id: string;
  respondents: number;
  later: number;
  declined: number;
  options: [string, number][];
  numbers: number[];
  mean: number | null;
  picks: [number, number];
  texts: [string, string][];
};
export type HelpResults = { people: number; bank: HelpBank; tallies: HelpTally[] };
