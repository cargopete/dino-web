import assert from "node:assert/strict";
import { test } from "node:test";
import { amount, pickLang } from "./lang.ts";

test("a stored choice wins, then a Bulgarian browser or Sofia time", () => {
  assert.equal(pickLang("en", ["bg-BG"], "Europe/Sofia"), "en");
  assert.equal(pickLang(null, ["en-US", "bg"], "Europe/London"), "bg");
  assert.equal(pickLang(null, ["en-US"], "Europe/Sofia"), "bg");
  assert.equal(pickLang(null, ["en-GB"], "Europe/London"), "en");
  assert.equal(pickLang("fr", [], ""), "en");
});

test("amounts read the Bulgarian way in Bulgarian", () => {
  assert.equal(amount(1317), "1,317");
  assert.equal(amount(10_000_000), "10M");
  assert.equal(amount(10_000_000, "bg"), "10 млн.");
  assert.equal(amount(2_500_000, "bg"), "2,5 млн.");
  assert.equal(amount(1317, "bg"), "1317");
  assert.match(amount(12_345, "bg"), /^12\s345$/);
});
