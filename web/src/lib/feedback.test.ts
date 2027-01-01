import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const component = (name: string) => readFileSync(new URL(`../components/${name}.tsx`, import.meta.url), "utf8");

test("product feedback is reachable from sidebar and desktop chat header", () => {
  assert.match(component("Sidebar"), /onClick=\{onFeedback\}/);
  assert.match(component("ChatApp"), /Нещо не е както трябва\?/);
  assert.match(component("ChatApp"), /onFeedback=\{close/);
});

test("attachment is opt-in and feedback has accessible labels and status", () => {
  const dialog = component("ProductFeedback");
  assert.match(dialog, /\[attach, setAttach\] = useState\(false\)/);
  assert.match(dialog, /attach_chat: !!chatId && attach/);
  assert.match(dialog, /aria-labelledby="feedback-title"/);
  assert.match(dialog, /htmlFor="feedback-message"/);
  assert.match(component("ChatApp"), /role="status"/);
});
