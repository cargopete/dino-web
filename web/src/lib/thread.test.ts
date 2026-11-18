import assert from "node:assert/strict";
import { test } from "node:test";
import { applyEvent, fromMessage } from "./thread.ts";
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
