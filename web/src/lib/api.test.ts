import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import ts from "typescript";

// api.ts uses syntax and import paths Node cannot load as they stand, so it is compiled here.
function loadApi() {
  const source = readFileSync(new URL("./api.ts", import.meta.url), "utf8");
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  });
  const loaded = { exports: {} as typeof import("./api") };
  new Function("module", "exports", "require", outputText)(loaded, loaded.exports, () => ({}));
  return loaded.exports.api;
}

const report = { message: "x", chat_id: null, page: "/", app_version: "1", attach_chat: false };

test("a 201 with an empty body is a success", async (t) => {
  t.mock.method(globalThis, "fetch", async () => new Response(null, { status: 201 }));
  const api = loadApi();
  assert.equal(await api.productFeedback(report), undefined);
  assert.equal(await api.projects.addQuiz("p", {} as never), undefined);
});

test("a JSON body is still read", async (t) => {
  t.mock.method(globalThis, "fetch", async () => Response.json({ version: "1" }, { status: 201 }));
  assert.deepEqual(await loadApi().health(), { version: "1" });
});
