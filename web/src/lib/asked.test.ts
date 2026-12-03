import assert from "node:assert/strict";
import { test } from "node:test";
import { askedFormat, isReport } from "./asked.ts";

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

test("a request to make a PDF or Word file asks for it", () => {
  const missed = (format: "pdf" | "docx", texts: string[]) => texts.filter((t) => askedFormat(t) !== format);
  assert.deepEqual(missed("pdf", [
    "Сега направи PDF на български: чадър, вода, шапка", "направи PDF", "Make me a PDF", "make a PDF of this list",
    "Can you create a PDF file with the recipe?", "OK, now generate me a PDF.", "Please make it a PDF",
    "Може ли да направиш PDF?", "Направи ми го PDF, моля", "направете ми един PDF файл", "Преведи го и направи PDF",
    "Translate this and make a PDF",
  ]), []);
  assert.deepEqual(missed("docx", [
    "Сега направи Word на български: чадър, вода", "направи ми Word файл", "Make me a Word document",
    "can you create a docx?", "Може ли да направиш един Word документ с рецептата?",
    "Make a Word document and save it as pdf",
  ]), []);
});

test("long runs of blank space are read quickly", () => {
  const slow = Object.entries({
    newlines: "\n".repeat(20_000),
    spaces: " ".repeat(20_000),
    mixed: " \n\t\r\n  \n".repeat(3_000),
  }).flatMap(([name, blank]) => {
    const start = performance.now();
    assert.equal(askedFormat(`Hello${blank}there`), null);
    assert.equal(askedFormat(`${blank}Make me a PDF`), "pdf");
    const ms = Math.round(performance.now() - start);
    return ms < 500 ? [] : [`${name}: ${ms} ms`];
  });
  assert.deepEqual(slow, []);
});

test("a question or a mention of making a file does not ask for one", () => {
  assert.deepEqual([
    "прочети този PDF", "why can't I open this PDF?", "don't make a PDF", "Do not make me a Word document",
    "не прави PDF", "не искам да правиш PDF", "How do I make a PDF?", "How do I scan this and make a PDF?",
    "Как да направя PDF?", "Защо не можеш да направиш PDF?", "Why can't you make a PDF?", "Did you make a PDF?",
    "Той направи PDF и го изпрати", "I make a PDF every week", "make the PDF smaller", "направи PDF-а по-малък",
    "make a PDF reader in Python", "make a word cloud", "make a word for happiness", "Make PDF files smaller",
  ].filter((t) => askedFormat(t) !== null), []);
});

test("a reply is a report when it opens with a # title", () => {
  assert.ok(isReport("# Фотосинтеза\n\nТекст."));
  assert.ok(isReport("Ето доклада.\n\n# Фотосинтеза\n\nТекст."));
  assert.ok(!isReport("## Стъпки\n\n1. Едно"));
  assert.ok(!isReport("Същият доклад е по-горе."));
});
