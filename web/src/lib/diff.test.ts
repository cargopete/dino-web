import assert from "node:assert/strict";
import { test } from "node:test";
import { changed, diff } from "./diff.ts";

const join = (pieces: ReturnType<typeof diff>, kinds: string[]) =>
  pieces
    .filter((p) => kinds.includes(p.kind))
    .map((p) => p.text)
    .join("");

test("both versions can be read back from the pieces", () => {
  const before = "# Report\n\nThe first part is long.\n\nThe end.\n";
  const after = "# Report\n\nThe first part is short.\n\nA new part.\n\nThe end.\n";
  const pieces = diff(before, after);
  assert.equal(join(pieces, ["same", "removed"]), before);
  assert.equal(join(pieces, ["same", "added"]), after);
});

test("a line changed in place shows only the changed words", () => {
  const pieces = diff("Наемът е 500 лв. на месец.\n", "Наемът е 600 лв. на месец.\n");
  assert.deepEqual(
    pieces.filter((p) => p.kind !== "same"),
    [
      { kind: "removed", text: "500" },
      { kind: "added", text: "600" },
    ],
  );
  assert.deepEqual(changed(pieces), { added: 1, removed: 1 });
});

test("a line rewritten through is shown whole, old then new", () => {
  const pieces = diff("The cat sat on the mat today.\n", "Dogs run fast in parks.\n");
  assert.deepEqual(
    pieces.map((p) => p.kind),
    ["removed", "added"],
  );
});

test("unchanged text is one piece", () => {
  assert.deepEqual(diff("same\ntext", "same\ntext"), [{ kind: "same", text: "same\ntext" }]);
  assert.deepEqual(diff("", "new"), [{ kind: "added", text: "new" }]);
});
