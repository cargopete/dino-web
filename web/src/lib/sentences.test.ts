import assert from "node:assert/strict";
import { test } from "node:test";
import { Sentences, scriptLanguage, spoken } from "./sentences.ts";

const stream = (s: Sentences, text: string) => [...text].flatMap((c) => s.feed(c));

test("a reply is said a sentence at a time as it streams", () => {
  const s = new Sentences();
  const said = stream(s, "Утре в Пловдив ще е слънчево. Около 18 градуса, т.е. приятно за разходка. ");
  assert.deepEqual(said, ["Утре в Пловдив ще е слънчево.", "Около 18 градуса, т.е. приятно за разходка."]);
  assert.deepEqual(s.flush(), []);
});

test("short sentences and decimals do not end a piece", () => {
  const s = new Sentences();
  assert.deepEqual(stream(s, "Да. Цената е 2.5 лв. за брой, или 17% отстъпка."), []);
  assert.deepEqual(s.flush(), ["Да. Цената е 2.5 лв. за брой, или 17% отстъпка."]);
});

test("the suggestions and topic tags are never said", () => {
  const s = new Sentences();
  const said = stream(s, "Хубаво време за разходка в парка.\n<suggestions>Още | Не</suggestions><topic>Времето</topic>");
  assert.deepEqual([...said, ...s.flush()], ["Хубаво време за разходка в парка."]);
});

test("a reply followed again from the start is not said twice", () => {
  const s = new Sentences();
  const first = stream(s, "Първото изречение е готово вече. Второто");
  s.restart();
  const again = stream(s, "Първото изречение е готово вече. Второто идва сега, малко по-късно. ");
  assert.deepEqual(first, ["Първото изречение е готово вече."]);
  assert.deepEqual(again, ["Второто идва сега, малко по-късно."]);
});

test("Markdown, links and citations are not read out", () => {
  assert.equal(spoken("**Според** [БНР](https://bnr.bg/a) е така [1](https://x.bg)."), "Според БНР е така .");
  assert.equal(spoken("- първо\n- второ"), "първо второ");
});

test("the language of a transcript is told from its letters", () => {
  assert.equal(scriptLanguage("Колко градуса е навън днес?"), "bg");
  assert.equal(scriptLanguage("What is the weather like in London tomorrow?"), "en");
  assert.equal(scriptLanguage("Колко струва iPhone 17 в Технополис?"), "bg");
  assert.equal(scriptLanguage("How much is a ticket to Пловдив?"), "en");
  assert.equal(scriptLanguage("OK"), null);
  assert.equal(scriptLanguage(""), null);
});
