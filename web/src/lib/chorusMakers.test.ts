import assert from "node:assert/strict";
import { test } from "node:test";
import { chorusMakers, listed } from "./chorusMakers.ts";

const LINEUP = ["Claude Opus 5.5", "Claude Fable 5.2", "GPT-6.2 Astra", "GPT-6.2 Sol", "Kimi K3.1 Pro", "Gemini 3.1 Pro"];

test("the provider list follows the Chorus lineup", () => {
  assert.deepEqual(chorusMakers(LINEUP), ["Anthropic", "OpenAI", "Moonshot AI", "Google"]);
  assert.ok(!chorusMakers(LINEUP).includes("xAI"));
  assert.deepEqual(chorusMakers([...LINEUP, "Grok 5"]).at(-1), "xAI");
  assert.deepEqual(chorusMakers(["Mistral Large"]), ["Mistral Large"]);
});

test("makers read as a sentence", () => {
  assert.equal(listed(["Anthropic", "OpenAI", "Google"], "and"), "Anthropic, OpenAI and Google");
  assert.equal(listed(["Anthropic", "Google"], "и"), "Anthropic и Google");
  assert.equal(listed(["Google"], "and"), "Google");
});
