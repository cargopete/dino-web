import assert from "node:assert/strict";
import { test } from "node:test";
import { type Dropped, isZip, nameFor, suggestedName, tagOf } from "./dropped.ts";

test("a dropped file's folder is its tag", () => {
  assert.equal(tagOf("/Linear Algebra/Week 3/lecture.pdf"), "Linear Algebra/Week 3");
  assert.equal(tagOf("Week 3/lecture.pdf"), "Week 3");
  assert.equal(tagOf("lecture.pdf"), "");
  assert.equal(tagOf("C:\\Course\\notes.docx"), "C:/Course");
});

test("a name the project already holds takes its folder", () => {
  const taken = new Set(["lecture.pdf", "notes (week 2).docx"]);
  assert.equal(nameFor("syllabus.pdf", "", taken), "syllabus.pdf");
  assert.equal(nameFor("Lecture.pdf", "Course/Week 3", taken), "Lecture (Week 3).pdf");
  assert.equal(nameFor("lecture.pdf", "", taken), null);
  assert.equal(nameFor("notes.docx", "Week 2", new Set(["notes.docx", ...taken])), null);
  assert.ok(isZip("Course.ZIP"));
  assert.ok(!isZip("zip.pdf"));
});

test("a drop from one folder or one .zip suggests the project's name", () => {
  const drop = (...paths: string[]): Dropped[] => paths.map((p) => ({ file: new File([], p.split("/").at(-1) ?? p), tag: tagOf(p) }));
  assert.equal(suggestedName(drop("/Linear Algebra/Week 3/lecture.pdf", "/Linear Algebra/syllabus.pdf")), "Linear Algebra");
  assert.equal(suggestedName(drop("History.zip")), "History");
  assert.equal(suggestedName(drop("lecture.pdf")), null);
  assert.equal(suggestedName(drop("/Maths/a.pdf", "/History/b.pdf")), null);
  assert.equal(suggestedName(drop("/Maths/a.pdf", "b.pdf")), null);
});
