import assert from "node:assert/strict";
import { test } from "node:test";
import { citation, countSoFar, latexSafe, parseDeck, parsePlan, parseQuiz, planCap, planFullCap, quizTopics, studyAsMarkdown } from "./study.ts";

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

test("a citation is the passage's link, else the page found by the file's page offset", () => {
  const book = (printed: string, pdf: number) => ({ title: `book.pdf, p. ${printed}`, url: `https://x/api/files/f#page=${pdf}`, snippet: "" });
  const sources = [book("xv", 15), book("40", 62), book("47 (OCR)", 69)];
  assert.deepEqual(citation({ source: 2, page: "40" }, sources), { url: sources[1].url, title: "book.pdf, p. 40", page: "40" });
  assert.deepEqual(citation({ page: "43" }, sources), { url: "https://x/api/files/f#page=65", page: "43" });
  assert.deepEqual(citation({ source: 9, page: "xii" }, sources), { url: undefined, page: "xii" });
  const two = [...sources, { title: "notes.pdf, p. 2", url: "https://x/api/files/g#page=2", snippet: "" }];
  assert.equal(citation({ page: "43" }, two).url, undefined, "two files leave the page unlinked");
  assert.equal(citation({ page: "43" }, [book("40", 62), book("50", 70)]).url, undefined, "offsets that disagree link nothing");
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

test("a quiz's topics are weak when any question on them is missed, known when all are right", () => {
  const quiz = parseQuiz(
    JSON.stringify({
      questions: [
        { q: "One?", options: ["a", "b"], answer: 0, topic: "Limits" },
        { q: "Two?", options: ["a", "b"], answer: 0, topic: "Limits" },
        { q: "Three?", options: ["a", "b"], answer: 0, topic: "Series" },
        { q: "What   is  a ring?", answer: "A set" },
      ],
    }),
  )!;
  assert.equal(quiz.questions[0].topic, "Limits");
  assert.deepEqual(quizTopics(quiz, [true, false, true, false]), { weak: ["Limits", "What is a ring?"], strong: ["Series"] });
  assert.deepEqual(quizTopics(quiz, [true, true, true, true]).weak, []);
});

test("a research plan keeps its questions and survives a broken block", () => {
  assert.deepEqual(parsePlan('{"questions":["One?"," ","Two?",3]}'), ["One?", "Two?"]);
  assert.deepEqual(parsePlan("{not json"), []);
});

test("a shorter research plan gets its share of the cap", () => {
  assert.equal(planFullCap('{"cap":3.0,"questions":["One?"]}'), 3);
  assert.equal(planFullCap('{"questions":["One?"]}'), null);
  assert.equal(planCap(3, 1), 0.75);
  assert.equal(planCap(3, 2), 0.75);
  assert.equal(planCap(3, 4), 1.5);
  assert.equal(planCap(3, 10), 3);
});
