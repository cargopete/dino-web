import assert from "node:assert/strict";
import { test } from "node:test";
import { locate } from "./pick.ts";

const doc = "# Доклад\n\nПърви **абзац** с текст.\n\n- точка\n- друга точка\n\nПърви **абзац** с текст.\n";

test("words selected once within their block are taken exactly", () => {
  const r = locate(doc, { first: "Първи **абзац** с текст.", last: "Първи **абзац** с текст.", near: 0 }, "с текст.");
  assert.deepEqual(r, { start: doc.indexOf("с текст."), end: doc.indexOf("с текст.") + "с текст.".length });
});

test("formatted words are taken as whole blocks, the nearest copy", () => {
  const second = doc.lastIndexOf("Първи");
  const r = locate(doc, { first: "Първи **абзац** с текст.", last: "Първи **абзац** с текст.", near: second }, "Първи абзац");
  assert.deepEqual(r, { start: second, end: second + "Първи **абзац** с текст.".length });
});

test("a selection across blocks runs from the first to the last", () => {
  const r = locate(doc, { first: "точка", last: "друга точка", near: doc.indexOf("- точка") }, "точка\nдруга");
  assert.ok(r);
  assert.equal(doc.slice(r.start, r.end), "точка\n- друга точка");
  assert.equal(locate(doc, { first: "липсва", last: "липсва", near: 0 }, "x"), null);
});
