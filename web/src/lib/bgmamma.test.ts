import assert from "node:assert/strict";
import { test } from "node:test";
import { byOrigin, fromForum } from "./bgmamma.ts";
import type { Source } from "./types.ts";

const post: Source = { title: "Rosi, 23 ноември 2026 · Сън", url: "https://www.bg-mamma.com/?topic=1.msg2#msg2", snippet: "", origin: "bgmamma" };
const page: Source = { title: "Сън при бебета", url: "https://health.example/sleep", snippet: "" };

test("forum posts and other sources are apart, each keeping its number", () => {
  const { forum, other } = byOrigin([post, page]);
  assert.deepEqual(
    forum.map(({ n }) => n),
    [1],
  );
  assert.deepEqual(
    other.map(({ n, source }) => [n, source.url]),
    [[2, page.url]],
  );
  assert.deepEqual(byOrigin([page]).forum, []);
});

test("a bg-mamma.com page found by ordinary search is not a forum source", () => {
  const found: Source = { title: "Тема", url: "https://www.bg-mamma.com/?topic=7", snippet: "" };
  assert.equal(byOrigin([found]).forum.length, 0);
  assert.equal(fromForum(found.url, [found]), false);
  assert.equal(fromForum(post.url, [post, page]), true);
  assert.equal(fromForum(undefined, [post]), false);
});
