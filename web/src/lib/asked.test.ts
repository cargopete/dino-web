import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { askedFormat, isReport } from "./asked.ts";

// The server's claims::asked_format reads the same file, so a case added here holds both to it.
const cases: Record<string, string[]> = JSON.parse(readFileSync(new URL("./asked.cases.json", import.meta.url), "utf8"));

test("the shared cases are read as the server reads them", () => {
  const wrong = Object.entries(cases).flatMap(([format, texts]) =>
    texts.filter((t) => (askedFormat(t) ?? "none") !== format).map((t) => `${t} => ${askedFormat(t)}`),
  );
  assert.deepEqual(wrong, []);
});

test("long runs of blank space or repeated words are read quickly", () => {
  const slow = Object.entries({
    newlines: "\n".repeat(20_000),
    spaces: " ".repeat(20_000),
    mixed: " \n\t\r\n  \n".repeat(3_000),
    and: "and ".repeat(10_000),
    please: "please\n".repeat(5_000),
    make: "make ".repeat(8_000),
    dashes: `${"-".repeat(40_000)}x`,
  }).flatMap(([name, run]) => {
    const start = performance.now();
    askedFormat(`Hello ${run} there`);
    assert.equal(askedFormat(`${run}\nMake me a PDF`), "pdf");
    const ms = Math.round(performance.now() - start);
    return ms < 250 ? [] : [`${name}: ${ms} ms`];
  });
  assert.deepEqual(slow, []);
});

test("a reply is a report when it opens with a # title", () => {
  assert.ok(isReport("# Фотосинтеза\n\nТекст."));
  assert.ok(isReport("Ето доклада.\n\n# Фотосинтеза\n\nТекст."));
  assert.ok(!isReport("## Стъпки\n\n1. Едно"));
  assert.ok(!isReport("Същият доклад е по-горе."));
});
