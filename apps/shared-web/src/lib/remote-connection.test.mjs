import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import ts from "typescript";

const source = ts.transpileModule(readFileSync(new URL("./remote-connection.ts", import.meta.url), "utf8"), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS },
}).outputText;
const exports = {};
vm.runInNewContext(source, { exports, URL, Error });
const { normalizeServerUrl, parsePairingUri, saveRemoteConfig, loadRemoteConfig, clearRemoteConfig, isMixedContentBlocked } = exports;

test("remote configuration rejects unsafe protocols and credential-bearing URLs", () => {
  for (const url of ["javascript:alert(1)", "https://user:pass@example.com", "https://example.com/?token=secret", "https://example.com/#secret"]) {
    assert.throws(() => normalizeServerUrl(url));
  }
  assert.equal(normalizeServerUrl(" https://example.com/proxy/// "), "https://example.com/proxy");
  const config = parsePairingUri("firesky://connect?url=https%3A%2F%2Fexample.com&token=test");
  assert.equal(config.url, "https://example.com");
  assert.equal(config.token, "test");
  assert.throws(() => parsePairingUri("firesky://other?url=https://example.com"));
  assert.throws(() => parsePairingUri("firesky://connect?token=test"));
});

test("remote storage clears obsolete tokens and tolerates unavailable storage", () => {
  const values = new Map();
  const storage = { getItem: key => values.get(key), setItem: (key, value) => values.set(key, value), removeItem: key => values.delete(key) };
  saveRemoteConfig(storage, { url: "https://example.com", token: " secret " });
  assert.equal(loadRemoteConfig(storage).token, "secret");
  saveRemoteConfig(storage, { url: "https://example.com", token: "" });
  assert.equal(loadRemoteConfig(storage).token, "");
  clearRemoteConfig(storage);
  assert.equal(values.size, 0);
  assert.equal(saveRemoteConfig(undefined, { url: "", token: "secret" }).token, "");
  assert.equal(isMixedContentBlocked("https:", "http://192.168.1.2"), true);
  assert.equal(isMixedContentBlocked("https:", "http://[::1]:8000"), false);
});

test("public defaults connect without storage and never leak credentials to an override", () => {
  const defaults = ["https://public.example", "public-token"];
  assert.equal(loadRemoteConfig(undefined, ...defaults).token, "public-token");
  const values = new Map();
  const storage = { getItem: key => values.get(key), setItem: (key, value) => values.set(key, value), removeItem: key => values.delete(key) };
  saveRemoteConfig(storage, { url: "https://private.example", token: "private-token" });
  assert.equal(loadRemoteConfig(storage, ...defaults).token, "private-token");
  saveRemoteConfig(storage, { url: "https://private.example", token: "" });
  assert.equal(loadRemoteConfig(storage, ...defaults).token, "");
  saveRemoteConfig(storage, { url: "", token: "" });
  assert.equal(loadRemoteConfig(storage, ...defaults).url, "");
  assert.equal(loadRemoteConfig(storage, ...defaults).token, "");
  clearRemoteConfig(storage);
  assert.equal(loadRemoteConfig(storage, ...defaults).token, "public-token");
  assert.equal(loadRemoteConfig(undefined, "", "public-token").token, "");
});
