import assert from "node:assert/strict";
import { test } from "node:test";
import { applyEvent, copyableText, fromMessage, spaceBefore, type Turn } from "./thread.ts";
import type { Message } from "./types.ts";

test("a stored reply remembers that it was cut off", () => {
  const message: Message = {
    id: "m1",
    role: "assistant",
    content: "Part one",
    sources: [],
    created_at: "",
    feedback: null,
    model: "qwen3.7-plus",
    images: [],
    truncated: true,
  };
  const turn = fromMessage(message);
  assert.equal(turn.truncated, true);
  const done = applyEvent(turn, { event: "done", data: { ...message, content: "Part one Part two", truncated: false } });
  assert.equal(done.truncated, false);
  assert.equal(done.parts.filter((part) => part.kind === "text").map((part) => (part.kind === "text" ? part.text : "")).join(""), "Part one Part two");
});

test("copying a reply takes its text parts without the trailing tags", () => {
  const turn: Turn = {
    key: "a",
    role: "assistant",
    sources: [],
    parts: [
      { kind: "text", text: "First part.\n" },
      { kind: "tool", id: "t", name: "search", input: {}, status: "ok" },
      { kind: "text", text: "Second **part**.\n<suggestions>\n- More?\n</suggestions>" },
    ],
  };
  assert.equal(copyableText(turn), "First part.\n\nSecond **part**.");
});

test("an answer sits close to its question and the next question further off", () => {
  const turn = (role: "user" | "assistant"): Turn => ({ key: role, role, parts: [], sources: [] });
  const turns = [turn("user"), turn("assistant"), turn("user"), turn("assistant"), turn("assistant")];
  assert.deepEqual(
    turns.map((_, i) => spaceBefore(turns, i)),
    ["none", "answer", "exchange", "answer", "exchange"],
  );
});
