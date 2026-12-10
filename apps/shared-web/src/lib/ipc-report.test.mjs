import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import ts from "typescript";

const compile = (name) => ts.transpileModule(
  readFileSync(new URL(name, import.meta.url), "utf8").replaceAll("import.meta.env", "({})"),
  { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS } },
).outputText;
const remote = {};
vm.runInNewContext(compile("./remote-connection.ts"), { exports: remote, URL, Error });

test("ipc surface omits removed HTML report opener and rejects desktop-only host actions", async () => {
  const exports = {};
  vm.runInNewContext(compile("./ipc.ts"), {
    exports,
    require: (name) => (name === "./remote-connection" ? remote : {}),
    Error,
    Map,
  });
  assert.equal("openReport" in exports, false);
  await assert.rejects(exports.openCache("gfs"), /缓存目录/);
  await assert.rejects(exports.quitDesktop(), /退出/);
});
