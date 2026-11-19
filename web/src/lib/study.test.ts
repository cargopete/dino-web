import assert from "node:assert/strict";
import { test } from "node:test";
import { citation, countSoFar, latexSafe, parseDeck, parseQuiz, studyAsMarkdown } from "./study.ts";

const labels = { answers: "Answers", page: (p: string) => `p. ${p}`, front: "Front", back: "Back" };

test("a quiz keeps its questions, answers by index, text or letter, and drops the broken", () => {
  const quiz = parseQuiz(
    JSON.stringify({
      title: "Chapter 5",
      questions: [
        { q: "Two plus two?", options: ["3", "4", "5", "6"], answer: 1, explain: "Counting.", source: 2, page: 41 },
        { q: "Capital of France?", options: ["Rome", "Paris"], answer: "Paris" },
        { q: "Pick B", options: ["x", "y", "z"], answer: "B" },
        { q: "Define entropy.", answer: "A measure of disorder." },
        { q: "Out of range", options: ["a", "b"], answer: 5 },
        { options: ["no question"], answer: 0 },
      ],
    }),
  );
  assert.ok(quiz);
  assert.equal(quiz.title, "Chapter 5");
  assert.deepEqual(
    quiz.questions.map((q) => q.answer),
    [1, 1, 1, "A measure of disorder."],
  );
  assert.equal(quiz.questions[0].page, "41");
  assert.equal(quiz.questions[0].source, 2);
  assert.equal(quiz.questions[3].options, undefined);
  assert.equal(parseQuiz("not json"), null);
  assert.equal(parseQuiz('{"questions": []}'), null);
});

test("LaTeX written with single backslashes survives, and a real newline stays one", () => {
  const raw = String.raw`{"title": "Calculus", "questions": [{"q": "What is $\frac{d}{dx} x^2$?", "options": ["$2x$", "$x$", "$\alpha$", "$\nabla f$"], "answer": 0, "explain": "Power rule.\nAlways."}]}`;
  const quiz = parseQuiz(raw);
  assert.ok(quiz);
  assert.equal(quiz.questions[0].q, String.raw`What is $\frac{d}{dx} x^2$?`);
  assert.deepEqual(quiz.questions[0].options?.slice(2), [String.raw`$\alpha$`, String.raw`$\nabla f$`]);
  assert.equal(quiz.questions[0].explain, "Power rule.\nAlways.");
  assert.equal(latexSafe(String.raw`"\\frac"`), String.raw`"\\frac"`);
  assert.equal(latexSafe(String.raw`"é"`), String.raw`"é"`);
});

test("cards need a front and a back", () => {
  const deck = parseDeck(JSON.stringify({ title: "Terms", cards: [{ front: "Osmosis", back: "Water through a membrane", page: "12" }, { front: "Empty" }] }));
  assert.deepEqual(deck, { title: "Terms", cards: [{ front: "Osmosis", back: "Water through a membrane", source: undefined, page: "12" }] });
});

test("a citation is the passage's link, or only the page", () => {
  const sources = [{ title: "Book, p. 3", url: "https://x/api/files/f#page=3", snippet: "" }];
  assert.deepEqual(citation({ source: 1, page: "3" }, sources), { url: sources[0].url, title: "Book, p. 3", page: "3" });
  assert.deepEqual(citation({ source: 9, page: "3" }, sources), { url: undefined, title: undefined, page: "3" });
});

test("a block being written counts what it holds so far", () => {
  assert.equal(countSoFar("quiz", '{"questions": [{"q": "a", "options": []}, {"q": "b'), 2);
  assert.equal(countSoFar("flashcards", '{"cards": [{"front": "a"'), 1);
});

test("downloads write the blocks out as questions with answers and a table of cards", () => {
  const md = [
    "Here is your quiz.",
    "",
    "```quiz",
    JSON.stringify({ title: "Ch. 5", questions: [{ q: "Two plus two?", options: ["3", "4"], answer: 1, explain: "Counting.", source: 2, page: 41 }] }),
    "```",
    "",
    "```flashcards",
    JSON.stringify({ cards: [{ front: "A | B", back: "C", page: 7 }] }),
    "```",
    "",
    "```js",
    "const x = 1;",
    "```",
  ].join("\n");
  const out = studyAsMarkdown(md, labels);
  assert.match(out, /### Ch\. 5\n\n1\. Two plus two\?\n {3}- A\) 3\n {3}- B\) 4/);
  assert.match(out, /#### Answers\n\n1\. \*\*B\) 4\*\* Counting\. \(\[2\], p\. 41\)/);
  assert.match(out, /\| A \\\| B \| C \(p\. 7\) \|/);
  assert.match(out, /```js\nconst x = 1;\n```/);
  assert.doesNotMatch(out, /```quiz|```flashcards/);
});
