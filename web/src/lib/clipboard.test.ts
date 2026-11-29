import assert from "node:assert/strict";
import { test } from "node:test";
import { copyText } from "./clipboard.ts";

test("copying writes the text to the clipboard", async () => {
  let written = "";
  assert.equal(await copyText("# Hi", { writeText: async (t) => void (written = t) }), true);
  assert.equal(written, "# Hi");
});

test("copying without a clipboard says it failed", async () => {
  assert.equal(await copyText("x", undefined), false);
});

test("a clipboard that refuses is a failure, not a throw", async () => {
  assert.equal(await copyText("x", { writeText: () => Promise.reject(new Error("denied")) }), false);
});

test("a clipboard that never answers is a failure", async () => {
  assert.equal(await copyText("x", { writeText: () => new Promise(() => {}) }, 10), false);
});
