import assert from "node:assert/strict";
import { test } from "node:test";
import { OPENS_IN } from "./docMode.ts";

test("a document opens drawn, not as its Markdown source", () => {
  assert.equal(OPENS_IN, "preview");
});
