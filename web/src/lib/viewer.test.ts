import assert from "node:assert/strict";
import { test } from "node:test";
import { findQuote, itemsCovering, parseCited } from "./viewer.ts";

test("both kinds of project citation are read, and nothing else", () => {
  assert.deepEqual(parseCited("https://api.x/api/files/01ab-cd#page=42", "https://api.x"), { kind: "pdf", file: "01ab-cd", page: 42 });
  assert.deepEqual(parseCited("https://api.x/api/projects/p1/files/f2/text?page=3", "https://api.x"), { kind: "text", project: "p1", file: "f2", page: 3 });
  assert.deepEqual(parseCited("https://api.x/api/projects/p1/files/f2/text?passage=17", "https://api.x"), { kind: "text", project: "p1", file: "f2", passage: 17 });
  assert.equal(parseCited("https://api.x/api/files/f1", "https://api.x"), null);
  assert.equal(parseCited("https://example.com/api/files/f1#page=2", "https://api.x"), null);
});

test("a quote is found whatever the page does to spacing, case and hyphens", () => {
  const page = "Rent is paid monthly.\nAt sea level, pure wa-\nter boils at 100 °C. Salt raises it.";
  const [start, end] = findQuote(page, "at sea level, pure water boils at 100 °C.")!;
  assert.equal(page.slice(start, end), "At sea level, pure wa-\nter boils at 100 °C");
  // The page says it a little differently at the end; its opening words still find it.
  const near = findQuote(page, "At sea level, pure water boils at one hundred degrees")!;
  assert.equal(page.slice(near[0], near[1]), "At sea level, pure wa-\nter boils at");
  assert.equal(findQuote(page, "Mitochondria make energy for the cell"), null);
  assert.deepEqual(findQuote("Наемателят плаща ДЕПОЗИТ от 1000 евро.", "плаща депозит от 1000"), [11, 32]);
});

test("the text items under a quote are the ones to light up", () => {
  const items = ["Rent is paid monthly.", "At sea level, pure wa-", "ter boils at 100 °C.", "Salt raises it."];
  assert.deepEqual(itemsCovering(items, "pure water boils at 100 °C"), [1, 2]);
  assert.deepEqual(itemsCovering(items, "nothing like it here at all"), []);
});
