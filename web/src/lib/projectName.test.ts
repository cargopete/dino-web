import assert from "node:assert/strict";
import { test } from "node:test";
import { tagOf, type Dropped } from "./dropped.ts";
import { isPlaceholderName, nameFromChat, nameFromUpload, ownedPlaceholder } from "./projectName.ts";

const drop = (...paths: string[]): Dropped[] => paths.map((p) => ({ file: new File([], p.split("/").at(-1) ?? p), tag: tagOf(p) }));

test("a folder or zip still names the project, and a loose file uses its own name", () => {
  assert.equal(nameFromUpload(drop("/Linear Algebra/Week 3/lecture.pdf", "/Linear Algebra/syllabus.pdf")), "Linear Algebra");
  assert.equal(nameFromUpload(drop("History.zip")), "History");
  assert.equal(nameFromUpload(drop("lecture.pdf")), "lecture");
  assert.equal(nameFromUpload(drop("notes.docx", "homework.pdf")), "notes");
  assert.equal(nameFromUpload(drop("New project.pdf")), null);
});

test("the first chat becomes a short name, and a placeholder is never duplicated", () => {
  assert.equal(nameFromChat("How do I balance a redox reaction?\nShow the steps."), "How do I balance a redox reaction");
  assert.equal(nameFromChat("  \nОбясни ми eigenvalues"), "Обясни ми eigenvalues");
  assert.equal(nameFromChat("?"), null);
  assert.equal(nameFromChat("New project"), null);
  assert.equal(nameFromChat("Нов проект"), null);
  const long = "word ".repeat(30);
  const named = nameFromChat(long);
  assert.ok(named);
  assert.ok([...named].length <= 60);
  assert.equal(named?.includes("  "), false);

  assert.equal(isPlaceholderName("New project"), true);
  assert.equal(isPlaceholderName("Нов проект"), true);
  assert.equal(isPlaceholderName("Biology"), false);
  const projects = [
    { id: "shared", name: "New project", shared_by: "Ana" },
    { id: "mine", name: "Нов проект", shared_by: null },
    { id: "old", name: "New project", shared_by: null },
  ];
  assert.equal(ownedPlaceholder(projects)?.id, "mine");
  assert.equal(ownedPlaceholder([{ id: "bio", name: "Biology", shared_by: null }]), undefined);
});
