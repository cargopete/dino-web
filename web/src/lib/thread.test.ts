import assert from "node:assert/strict";
import { test } from "node:test";
import { applyEvent, copiedUpTo, copyableText, fromMessage, settle, spaceBefore, textOf, type Turn, wholeWords, withoutCites } from "./thread.ts";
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

test("while a reply streams, its citation marks are hidden, half-written ones too", () => {
  assert.equal(withoutCites("Water boils at 100 °C [cite: Физика 7.pdf, p. 35]. Next"), "Water boils at 100 °C. Next");
  assert.equal(withoutCites("$$x$$\n\n[Cite : notes.md; b.docx]\n\n## Next"), "$$x$$\n\n\n\n## Next");
  for (const tail of ["[", "[ci", "[cite", "[cite ", "[cite:", "[cite: photosynthesis-no"]) {
    assert.equal(withoutCites(`It respires ${tail}`), "It respires", tail);
  }
  assert.equal(withoutCites("See [the page](https://x) and [1](https://y)"), "See [the page](https://x) and [1](https://y)");
  assert.equal(withoutCites("```\n[cite: a.pdf]\n```"), "```\n[cite: a.pdf]\n```");
});

test("while a reply streams, a half-written word waits for the rest of it", () => {
  assert.equal(wholeWords("положението с опрашването е такова: положениет"), "положението с опрашването е такова:");
  assert.equal(wholeWords("засенчена от съседни дъ"), "засенчена от съседни");
  assert.equal(wholeWords("Done. "), "Done.");
  assert.equal(wholeWords("когато силните мrazове отминат, после"), "когато силните");
  assert.equal(wholeWords("Clean the iPhone и Wi-Fi рутера, после"), "Clean the iPhone и Wi-Fi рутера,");
  assert.equal(wholeWords("**Слива**"), "**Слива**");
  assert.equal(wholeWords("Самоплодните"), "");
});

test("a branch shows the turns up to its reply, without the original's ids", () => {
  const turn = (key: string, role: "user" | "assistant", messageId: string): Turn => ({ key, role, parts: [{ kind: "text", text: key }], sources: [], messageId, suggestions: ["more"] });
  const turns = [turn("q1", "user", "m1"), turn("a1", "assistant", "m2"), turn("q2", "user", "m3"), turn("a2", "assistant", "m4")];
  const copied = copiedUpTo(turns, "m2");
  assert.deepEqual(copied.map((t) => t.key), ["q1", "a1"]);
  assert.ok(copied.every((t) => t.messageId === undefined && !t.suggestions?.length));
  assert.deepEqual(copiedUpTo(turns, "gone"), []);
});

test("raw suggestion blocks become chips on reload, completion and interruption", () => {
  const content = "Избери.\n<suggestions>Аз съм майстор</suggestions> <suggestions>Продавам жилище</suggestions>";
  const message: Message = {
    id: "m", role: "assistant", content, sources: [], created_at: "", feedback: null, model: null, images: [],
    suggestions: ["Аз съм майстор"],
  };
  const draft: Turn = {
    key: "a", role: "assistant", sources: [], streaming: true,
    parts: [{ kind: "text", text: content.slice(0, -6) }],
  };
  for (const turn of [fromMessage(message), applyEvent(draft, { event: "done", data: message }), settle(draft)]) {
    assert.equal(textOf(turn), "Избери.");
    assert.deepEqual(turn.suggestions, ["Аз съм майстор", "Продавам жилище"]);
  }
  assert.equal(textOf(fromMessage({ ...message, role: "user" })), content);
});
