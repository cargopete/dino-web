import assert from "node:assert/strict";
import { test } from "node:test";
import { Addressed, namesDancho } from "./addressed.ts";
import { scriptLanguage, Sentences } from "./sentences.ts";

// What Sentences says of a reply streamed a few characters at a time, and whether it was the mark.
function speak(reply: string): { said: string[]; notForMe: boolean } {
  const s = new Sentences();
  const said: string[] = [];
  for (let i = 0; i < reply.length; i += 3) said.push(...s.feed(reply.slice(i, i + 3)));
  said.push(...s.flush());
  return { said, notForMe: s.notForMe };
}

test("the mark is never said, and what follows it is", () => {
  assert.deepEqual(speak("[not for me] Това за мен ли е?"), { said: ["Това за мен ли е?"], notForMe: true });
  assert.deepEqual(speak("[not for me]"), { said: [], notForMe: true });
  assert.deepEqual(speak("[1] Да."), { said: ["[1] Да."], notForMe: false });
  assert.deepEqual(speak("Утре ще е слънчево в Пловдив. Около 18 градуса. "), {
    said: ["Утре ще е слънчево в Пловдив.", "Около 18 градуса."],
    notForMe: false,
  });
});

// The call of 2026-11-18: another assistant on the room's speaker, talking to a new mother.
// The model is assumed to agree along with anything it is sent after its first two replies.
test("a call of speech meant for someone else gets one question and then silence", () => {
  const heard = [
    "Александър и Коце... мережи.",
    "Тъй като родихте преди два дни, болничният ви се издава от лекаря.",
    "Да, и после трябва да подадете декларацията в НОИ.",
    "Точно така, срокът е до края на месеца.",
    "Обезщетението се изплаща от НОИ.",
    "Да, напълно сте права.",
    "Майчинството е 410 дни.",
    "Може да прехвърлите част от него на бащата.",
    "Да, разбира се.",
    "Трябва ви и удостоверение за раждане.",
    "Точно, без него не става.",
    "Благодаря, това е всичко.",
  ];
  const replies = ["[not for me] Това за мен ли е?", "[not for me]"];
  const gate = new Addressed();
  const spoken: number[] = [];
  heard.forEach((text, turn) => {
    if (!gate.heard(text)) return;
    const reply = replies[turn] ?? "Да, точно така.";
    const { said, notForMe } = speak(reply);
    gate.answered(notForMe);
    if (said.length) spoken.push(turn);
  });
  assert.deepEqual(spoken, [0]);
  assert.ok(spoken.filter((turn) => turn >= 2).length <= 1);
  assert.equal(gate.ignored, 10);
  assert.ok(gate.waiting);

  // Its name brings it back.
  assert.ok(gate.heard("Данчо, какво е времето утре?"));
  gate.answered(false);
  assert.ok(!gate.waiting);
  assert.ok(gate.heard("А вдругиден?"));
});

test("a normal call is never held back", () => {
  const gate = new Addressed();
  for (const text of ["Какво е времето утре?", "А в Пловдив?", "Благодаря."]) {
    assert.ok(gate.heard(text));
    gate.answered(speak("Слънчево.").notForMe);
  }
  assert.equal(gate.ignored, 0);
  assert.ok(namesDancho("Dancho, are you there?"));
  assert.ok(!namesDancho("Daniel, are you there?"));
});

test("Дино by name wakes a held call, and words that hold дин do not", () => {
  for (const text of ["Дино, чуваш ли ме?", "Ей, дино", "Dino, are you there?", "Данчо?"]) assert.ok(namesDancho(text), text);
  for (const text of ["Един въпрос още.", "Тази година", "Дините са сладки", "a dinosaur"]) assert.ok(!namesDancho(text), text);
});

test("a name alone cannot establish language, and partial names cannot wake a held call", () => {
  for (const name of ["Vladimir.", "Александър!", "Dancho?", "Echo", "Ехо"]) {
    assert.equal(scriptLanguage(name), null, name);
  }
  const gate = new Addressed();
  gate.answered(true);
  gate.answered(true);
  for (const text of ["Дин", "Дина", "Йорданчо", "Danchova", "Dino2", "Echo", "мрежи"]) {
    assert.equal(gate.heard(text), false, text);
  }
  assert.equal(gate.ignored, 7);
  assert.ok(gate.heard("Дино?"));
  assert.ok(gate.heard("Колко е часът?"));
});
