import assert from "node:assert/strict";
import { test } from "node:test";
import { remembered, startingModel } from "./modelPick.ts";
import type { Model } from "./types.ts";

const list: Model[] = [
  { key: "haiku", name: "Лек", level: "light", default: false },
  { key: "kimi", name: "Нормален", level: "normal", default: true },
  { key: "opus", name: "Ултра", level: "ultra", default: false, expensive: true },
];

test("a new chat never starts on the expensive model", () => {
  assert.equal(startingModel(list, "opus")?.key, "kimi");
  assert.equal(startingModel(list, null)?.key, "kimi");
  assert.equal(startingModel(list, "gone")?.key, "kimi");
});

test("a cheap pick carries over to the next chat", () => {
  assert.equal(startingModel(list, "haiku")?.key, "haiku");
  assert.equal(remembered(list[0]), true);
  assert.equal(remembered(list[2]), false);
});
