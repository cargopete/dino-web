import assert from "node:assert/strict";
import { test } from "node:test";
import { sortPicked } from "./attach.ts";

const file = (name: string, type = "") => new File(["x"], name, { type });

test("a zip goes to the project in a project chat and is refused elsewhere", () => {
  const picked = [file("photo.jpg", "image/jpeg"), file("notes.md"), file("week3.zip", "application/zip"), file("slides.key")];
  const inside = sortPicked(picked, true);
  assert.deepEqual(inside.images.map((f) => f.name), ["photo.jpg"]);
  assert.deepEqual(inside.docs.map((f) => f.name), ["notes.md"]);
  assert.deepEqual(inside.project.map((f) => f.name), ["week3.zip"]);
  assert.deepEqual(inside.unsupported.map((f) => f.name), ["slides.key"]);
  const outside = sortPicked(picked, false);
  assert.deepEqual(outside.project, []);
  assert.deepEqual(outside.unsupported.map((f) => f.name), ["week3.zip", "slides.key"]);
});

test("text and Markdown attach to a message", () => {
  const { docs } = sortPicked([file("a.txt", "text/plain"), file("b.markdown")], false);
  assert.equal(docs.length, 2);
});
