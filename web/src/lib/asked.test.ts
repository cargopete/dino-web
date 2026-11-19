import assert from "node:assert/strict";
import { test } from "node:test";
import { askedFormat, offersReplySave } from "./asked.ts";

test("a report asked for as a file offers that file", () => {
  assert.equal(askedFormat("Write a report on eigenvalues, SVD and PCA as a PDF"), "pdf");
  assert.equal(askedFormat("write it up in pdf format"), "pdf");
  assert.equal(askedFormat("Напиши доклад за x, y и z като PDF"), "pdf");
  assert.equal(askedFormat("искам го в pdf"), "pdf");
  assert.equal(askedFormat("направи го на PDF, моля"), "pdf");
  assert.equal(askedFormat("Make me a study guide in Word"), "docx");
  assert.equal(askedFormat("as a Word document please"), "docx");
  assert.equal(askedFormat("Напиши есе като Word документ"), "docx");
  assert.equal(askedFormat("искам го във Word"), "docx");
  assert.equal(askedFormat("save it as .docx"), "docx");
});

test("a file already sent is not a format asked for", () => {
  assert.equal(askedFormat("Summarise this PDF"), null);
  assert.equal(askedFormat("What does the PDF say about week 3?"), null);
  assert.equal(askedFormat("Обобщи PDF-а от лекцията"), null);
  assert.equal(askedFormat("Help me with these word problems"), null);
  assert.equal(askedFormat("What does the PDF file say about it?"), null);
  assert.equal(askedFormat("какво пише в PDF-а за матриците"), null);
  assert.equal(askedFormat("Fix the formatting in this Word document"), null);
  assert.equal(askedFormat("What is the longest word in English?"), null);
  assert.equal(askedFormat("a report on x, y and z"), null);
});

test("save buttons sit on the latest reply, and not on one that already has a file", () => {
  assert.equal(offersReplySave(true, [{ kind: "text" }]), true);
  assert.equal(offersReplySave(false, [{ kind: "text" }]), false);
  assert.equal(offersReplySave(true, [{ kind: "text" }, { kind: "file" }]), false);
});
