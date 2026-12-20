import assert from "node:assert/strict";
import { test } from "node:test";
import { joinOrStart } from "./inflight.ts";

test("two sends before the first chat exists make one chat", async () => {
  const slot = { current: null as Promise<string> | null };
  let made = 0;
  const create = async () => {
    made += 1;
    await new Promise((r) => setTimeout(r, 5));
    return `chat-${made}`;
  };
  const [a, b] = await Promise.all([joinOrStart(slot, create), joinOrStart(slot, create)]);
  assert.equal(made, 1);
  assert.equal(a, b);
  assert.equal(slot.current, null);
  assert.equal(await joinOrStart(slot, create), "chat-2");
});

test("a failed creation can be tried again", async () => {
  const slot = { current: null as Promise<string> | null };
  await assert.rejects(joinOrStart(slot, async () => Promise.reject(new Error("down"))));
  assert.equal(await joinOrStart(slot, async () => "chat"), "chat");
});
