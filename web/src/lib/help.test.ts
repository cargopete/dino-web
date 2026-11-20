import assert from "node:assert/strict";
import { test } from "node:test";
import { type HelpAnswer, type HelpBank, type HelpQuestion, nextQuestion, possible, sectionProgress } from "./help.ts";

const w = (s: string) => ({ bg: s, en: s });
const q = (id: string, section: string, extra: Partial<HelpQuestion> = {}): HelpQuestion => ({
  id,
  section,
  v: 1,
  type: "single",
  q: w(id),
  hint: null,
  options: [
    { id: "pupil", ...w("pupil"), says: null },
    { id: "retired", ...w("retired"), says: null },
  ],
  other: true,
  optional: false,
  unlock: null,
  profile: false,
  min: null,
  max: null,
  pair: null,
  ...extra,
});
const bank: HelpBank = {
  version: 1,
  sections: [
    { id: "you", title: w("you"), sensitive: false, unlock: null },
    { id: "study", title: w("study"), sensitive: false, unlock: { question: "role", any: ["pupil"] } },
  ],
  questions: [q("role", "you"), q("age", "you"), q("subjects", "study"), q("grade", "you", { unlock: { question: "role", any: ["pupil"] } })],
};
const a = (status: HelpAnswer["status"], value: HelpAnswer["value"], updated_at = "2026-11-20"): HelpAnswer => ({ status, value, updated_at });

test("questions come in order, and a pupil unlocks the study ones", () => {
  assert.equal(nextQuestion(bank, {})?.id, "role");
  const retired = { role: a("answered", { choices: ["retired"] }) };
  assert.equal(nextQuestion(bank, retired)?.id, "age");
  assert.equal(nextQuestion(bank, { ...retired, age: a("never", null) }), null);
  const pupil = { role: a("answered", { choices: ["pupil"] }), age: a("never", null) };
  assert.equal(nextQuestion(bank, pupil)?.id, "subjects");
  assert.equal(nextQuestion(bank, { ...pupil, subjects: a("answered", { choices: ["pupil"] }) })?.id, "grade");
});

test("a question put off comes back once the rest are met, but not straight away", () => {
  const answers = { role: a("answered", { choices: ["retired"] }), age: a("later", null) };
  assert.equal(nextQuestion(bank, answers)?.id, "age");
  assert.equal(nextQuestion(bank, answers, "age"), null);
  assert.deepEqual(sectionProgress(bank, "you", answers), { done: 1, total: 2 });
});

test("the sections add up to every question that may still come", () => {
  const sum = (answers: Record<string, HelpAnswer>) => bank.sections.reduce((n, s) => n + sectionProgress(bank, s.id, answers).total, 0);
  const count = (answers: Record<string, HelpAnswer>) => bank.questions.filter((q) => possible(bank, q, answers)).length;
  assert.equal(sum({}), bank.questions.length);
  const retired = { role: a("answered", { choices: ["retired"] }) };
  assert.equal(count(retired), 2);
  assert.equal(sum(retired), 2);
});
