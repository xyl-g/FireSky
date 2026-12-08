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
const path = `/api/v1/firesky/reports/${"a".repeat(64)}.html`;

function fixture({ blocked = false, status = 200, reportHtml = "<html>report</html>" } = {}) {
  const events = [];
  const blobs = [];
  const tab = { opener: {}, location: { replace: url => events.push(["navigate", url]) }, close: () => events.push(["close"]) };
  const exports = {};
  vm.runInNewContext(compile("./ipc.ts"), {
    exports, require: name => name === "./remote-connection" ? remote : {},
    window: { open: url => { events.push(["open", url]); return blocked ? null : tab; }, setTimeout: () => {} },
    fetch: async (url, init) => { events.push(["fetch", url, init.headers.Authorization]); return { ok: status === 200, status, text: async () => reportHtml }; },
    URL: { createObjectURL: blob => { blobs.push(blob); return "blob:fixture"; }, revokeObjectURL: () => {} }, Blob, Error, Map,
  });
  exports.setRemoteServerConfig({ url: "https://api.example", token: "secret" });
  return { exports, events, blobs, tab };
}

test("remote report reserves a tab before fetching and sends the token only in headers", async () => {
  const { exports, events, blobs, tab } = fixture({
    reportHtml: "<html><body data-x=\"1\"><script>alert(1)</script></body></html>",
  });
  await exports.openReport(path);
  assert.deepEqual(events, [["open", "about:blank"], ["fetch", `https://api.example${path}`, "Bearer secret"], ["navigate", "blob:fixture"]]);
  assert.equal(tab.opener, null);
  assert.equal(blobs.length, 1);
  const rendered = await blobs[0].text();
  assert.match(rendered, /<iframe sandbox="" referrerpolicy="no-referrer" srcdoc="/);
  assert.match(rendered, /script-src 'none'/);
  assert.doesNotMatch(rendered, /<script>alert\(1\)<\/script>/);
  assert.match(rendered, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/);
});

test("blocked report popups do not fetch and failed authentication closes the reserved tab", async () => {
  const blocked = fixture({ blocked: true });
  await assert.rejects(blocked.exports.openReport(path), /弹窗/);
  assert.deepEqual(blocked.events, [["open", "about:blank"]]);
  const denied = fixture({ status: 401 });
  await assert.rejects(denied.exports.openReport(path), /令牌/);
  assert.deepEqual(denied.events.at(-1), ["close"]);
  await assert.rejects(denied.exports.openReport("https://other.example/report.html"), /只能打开/);
});
