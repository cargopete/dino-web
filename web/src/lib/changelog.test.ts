import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { markSeenHere, releaseNews, seenHere } from "./changelog.ts";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const log = { "1.0.76": ["едно", "две"] };

test("a note shows until it is dismissed", () => {
  assert.deepEqual(releaseNews(log, "1.0.76", []), ["едно", "две"]);
  assert.equal(releaseNews(log, "1.0.76", ["1.0.76"]), null);
});

test("a dismissal counts for its own release only", () => {
  assert.deepEqual(releaseNews({ ...log, "1.0.77": ["три", "четири"] }, "1.0.77", ["1.0.76"]), ["три", "четири"]);
});

test("a release without a note shows nothing", () => {
  for (const version of ["1.0.77", "", "constructor"]) assert.equal(releaseNews(log, version, []), null);
});

test("the browser copy is per person and release, and survives refused storage", () => {
  const items = new Map<string, string>();
  const store = () => ({ getItem: (k: string) => items.get(k) ?? null, setItem: (k: string, v: string) => void items.set(k, v) });
  markSeenHere(store, "vania", "1.0.76");
  assert.equal(seenHere(store, "vania", "1.0.76"), true);
  assert.equal(seenHere(store, "mira", "1.0.76"), false);
  assert.equal(seenHere(store, "vania", "1.0.77"), false);
  const refused = () => {
    throw new Error("no storage");
  };
  markSeenHere(refused, "vania", "1.0.76");
  assert.equal(seenHere(refused, "vania", "1.0.76"), false);
});

test("every note in the file passes the release guard", () => {
  const entries = Object.keys(JSON.parse(readFileSync(join(root, "web/changelog/bg.json"), "utf8")));
  for (const version of entries) execFileSync(process.execPath, [join(root, "web/scripts/check-changelog.mjs"), version]);
});

// A throwaway repository whose VERSION is already tagged, so a release bumps it.
// rsync is a stub that fails, which stops the script before it reaches any host.
function release(changelog: object, args: string[]) {
  const dir = mkdtempSync(join(tmpdir(), "release-"));
  const repo = join(dir, "repo");
  const env = {
    ...process.env,
    PATH: `${join(dir, "bin")}:${process.env.PATH}`,
    GIT_CONFIG_GLOBAL: "/dev/null",
    GIT_AUTHOR_NAME: "t",
    GIT_AUTHOR_EMAIL: "t@example.invalid",
    GIT_COMMITTER_NAME: "t",
    GIT_COMMITTER_EMAIL: "t@example.invalid",
  };
  const git = (...a: string[]) => execFileSync("git", ["-C", repo, ...a], { env, encoding: "utf8" });
  try {
    for (const d of ["bin", "repo/deploy", "repo/web/scripts", "repo/web/changelog", "repo/web/.vercel"]) mkdirSync(join(dir, d), { recursive: true });
    writeFileSync(join(dir, "bin/rsync"), "#!/bin/sh\necho reached-deploy\nexit 1\n");
    chmodSync(join(dir, "bin/rsync"), 0o755);
    for (const f of ["deploy/release.sh", "web/scripts/check-changelog.mjs"]) copyFileSync(join(root, f), join(repo, f));
    writeFileSync(join(repo, "web/changelog/bg.json"), JSON.stringify(changelog));
    writeFileSync(join(repo, "web/.vercel/project.json"), '{"projectName":"dancho-web"}');
    writeFileSync(join(repo, "VERSION"), "1.0.75\n");
    execFileSync("git", ["init", "-q", "--bare", "-b", "main", join(dir, "origin.git")], { env });
    execFileSync("git", ["init", "-q", "-b", "main", repo], { env });
    git("add", "-A");
    git("commit", "-q", "-m", "start");
    git("tag", "v1.0.75");
    git("remote", "add", "origin", join(dir, "origin.git"));
    git("push", "-q", "-u", "origin", "main", "v1.0.75");
    const run = spawnSync("sh", [join(repo, "deploy/release.sh"), ...args], { env, encoding: "utf8" });
    return { out: run.stdout + run.stderr, tags: git("tag").split("\n").filter(Boolean), version: readFileSync(join(repo, "VERSION"), "utf8").trim() };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("a release with a note goes on to deploy", () => {
  assert.match(release(log, []).out, /reached-deploy/);
});

test("a release without a note stops before anything is committed or tagged", () => {
  const missing = release({}, []);
  assert.match(missing.out, /needs 2 to 4 bullets for 1\.0\.76/);
  assert.doesNotMatch(missing.out, /reached-deploy/);
  assert.deepEqual(missing.tags, ["v1.0.75"]);
  assert.equal(missing.version, "1.0.75");
});

test("--silent releases without a note", () => {
  const r = release({}, ["--silent"]);
  assert.match(r.out, /silent release/);
  assert.match(r.out, /reached-deploy/);
  assert.deepEqual(r.tags, ["v1.0.75", "v1.0.76"]);
});
