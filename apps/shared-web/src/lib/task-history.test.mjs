import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import ts from "typescript";

const source = ts.transpileModule(readFileSync(new URL("./task-history.ts", import.meta.url), "utf8"), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS },
}).outputText;
const exports = {};
vm.runInNewContext(source, { exports, structuredClone, Date, Set, Error }, { filename: "task-history.ts" });
const { TaskHistoryController, taskStatus } = exports;
const plain = (value) => JSON.parse(JSON.stringify(value));
const first = "a".repeat(64), second = "b".repeat(64);
function record(task_id = first, status = "interrupted") {
  return {
    task_id, method: "forecast", status, created_at_utc: "2026-11-11T09:00:00Z",
    updated_at_utc: "2026-11-11T09:01:00Z", cancel_requested: false, event_seq: 2,
    retry_request: { kind: "point", payload: { name: "杭州", lat: 30, lon: 120, target_date: "2026-11-11" } },
    progress: { stage: "assessment", percent: 0 },
  };
}
const response = (...tasks) => ({ schema: "firesky-task-history-v1", tasks, total: tasks.length, issues: [], automatic_restart: false });
test("history pagination forwards opaque cursors, merges pages and rejects a repeated cursor", async () => {
  const f = fixture();
  const cursor = "2026-11-11T09:00:00Z|" + first;
  let pending = f.controller.refresh();
  f.requests.at(-1).resolve({ ...response(record()), total: 3, has_more: true, next_cursor: cursor });
  await pending;
  pending = f.controller.refresh({ older: true });
  assert.equal(f.requests.at(-1).params.before, cursor);
  f.requests.at(-1).resolve({ ...response(record(second)), total: 3, has_more: true, next_cursor: cursor });
  await pending;
  assert.notEqual(f.controller.state.error, "");
  assert.equal(f.controller.state.tasks.length, 1);
  pending = f.controller.refresh({ older: true });
  f.requests.at(-1).resolve({ ...response(record(second)), total: 2, has_more: false, next_cursor: null });
  await pending;
  assert.equal(f.controller.state.tasks.length, 2);
  assert.equal(f.controller.state.hasMore, false);
});
function fixture() {
  const requests = [], updates = [];
  const controller = new TaskHistoryController({
    request(method, params) {
      let resolve, reject;
      const promise = new Promise((yes, no) => { resolve = yes; reject = no; });
      requests.push({ method, params, resolve, reject });
      return promise;
    },
  }, (state) => updates.push(state));
  return { controller, requests, updates };
}
async function load(f, ...tasks) {
  const promise = f.controller.refresh();
  f.requests.at(-1).resolve(response(...tasks));
  await promise;
}

test("history is read-only, retains zero progress, and restore clones parameters without starting work", async () => {
  const f = fixture();
  await load(f, record());
  assert.equal(f.controller.state.tasks[0].progress.percent, 0);
  assert.equal(taskStatus("interrupted"), "已中断");
  const retry = f.controller.retry(first);
  retry.payload.name = "changed";
  assert.equal(f.controller.retry(first).payload.name, "杭州");
  assert.deepEqual(f.requests.map((item) => item.method), ["task_history"]);
});

test("a new generation ignores a late list response or failure", async () => {
  for (const failure of [false, true]) {
    const f = fixture();
    const old = f.controller.refresh();
    f.controller.reset();
    await load(f, record(second));
    if (failure) f.requests[0].reject(new Error("old engine exited"));
    else f.requests[0].resolve(response(record(first)));
    await old;
    assert.equal(f.controller.state.tasks[0].task_id, second);
    assert.equal(f.controller.state.error, "");
    assert.equal(f.controller.state.loading, false);
  }
});

test("unknown protocol and duplicate task IDs cannot replace a verified list", async () => {
  const f = fixture();
  await load(f, record());
  for (const value of [
    { ...response(record(second)), automatic_restart: true },
    response(record(second), record(second)),
    response({ ...record(second), status: "unknown" }),
  ]) {
    const refreshing = f.controller.refresh();
    f.requests.at(-1).resolve(value);
    await refreshing;
    assert.equal(f.controller.state.tasks[0].task_id, first);
    assert.notEqual(f.controller.state.error, "");
  }
});

test("running tasks cannot restore or forget and cancellation remains running", async () => {
  const f = fixture();
  const running = { ...record(first, "running"), cancel_requested: true };
  await load(f, running);
  assert.equal(f.controller.retry(first), null);
  assert.equal(await f.controller.forget(first), false);
  assert.equal(f.requests.length, 1);
  assert.equal(taskStatus("running", true), "取消中");
});

test("event replay is scoped to selected task and late response never replaces a newer selection", async () => {
  const f = fixture();
  await load(f, record(), record(second));
  const old = f.controller.select(first);
  const latest = f.controller.select(second);
  f.requests[2].resolve({ task_id: second, events: [{ seq: 7, at_utc: "2026-11-11T09:00:00Z", event: "interrupted", data: {} }], next_seq: 7, truncated: true });
  await latest;
  f.requests[1].resolve({ task_id: first, events: [], next_seq: 0, truncated: false });
  await old;
  assert.equal(f.controller.state.selectedId, second);
  assert.equal(f.controller.state.events[0].seq, 7);
  assert.equal(f.controller.state.truncated, true);
});

test("invalid event identities and sequences are rejected, and closing invalidates pending replay", async () => {
  const f = fixture();
  await load(f, record());
  for (const value of [
    { task_id: second, events: [], next_seq: 0, truncated: false },
    { task_id: first, events: [{ seq: 2, at_utc: "2026-11-11T09:00:00Z" }], next_seq: 1, truncated: false },
  ]) {
    const selecting = f.controller.select(first);
    f.requests.at(-1).resolve(value);
    await selecting;
    assert.notEqual(f.controller.state.eventsError, "");
  }
  const selecting = f.controller.select(first);
  f.controller.closeEvents();
  f.requests.at(-1).reject(new Error("late"));
  await selecting;
  assert.equal(f.controller.state.selectedId, null);
  assert.equal(f.controller.state.eventsError, "");
});

test("list refresh replays newly appended events and closes a selection removed by another client", async () => {
  const f = fixture();
  await load(f, record(first, "running"));
  const opening = f.controller.select(first);
  f.requests.at(-1).resolve({ task_id: first, events: [], next_seq: 2, truncated: false });
  await opening;
  await load(f, { ...record(first, "done"), event_seq: 3 });
  assert.equal(f.requests.at(-1).method, "task_events");
  f.requests.at(-1).resolve({ task_id: first, events: [{ seq: 3, at_utc: "2026-11-11T09:01:00Z", event: "done", data: {} }], next_seq: 3, truncated: false });
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(f.controller.state.events[0].event, "done");
  await load(f);
  assert.equal(f.controller.state.selectedId, null);
  assert.equal(f.controller.state.events.length, 0);
});

test("forget invalidates pending list, closes events and never deletes forecast artifacts", async () => {
  const f = fixture();
  await load(f, record());
  const listing = f.controller.refresh();
  const forgetting = f.controller.forget(first);
  assert.equal(f.controller.state.forgetting, first);
  f.requests[2].resolve({ forgotten: true });
  assert.equal(await forgetting, true);
  f.requests[1].resolve(response(record()));
  await listing;
  assert.equal(f.controller.state.tasks.length, 0);
  assert.equal(f.controller.state.total, 0);
  assert.deepEqual(plain(f.requests[2].params), { task_id: first });
  assert.deepEqual(f.requests.map((item) => item.method), ["task_history", "task_history", "task_forget"]);
});

test("disconnect during forget cannot mutate the next generation and disposal stops notifications", async () => {
  const f = fixture();
  await load(f, record());
  const forgetting = f.controller.forget(first);
  f.controller.reset();
  await load(f, record(second));
  f.requests[1].resolve({ forgotten: true });
  assert.equal(await forgetting, false);
  assert.equal(f.controller.state.tasks[0].task_id, second);
  const listing = f.controller.refresh();
  const count = f.updates.length;
  f.controller.dispose();
  f.requests.at(-1).reject(new Error("late"));
  await listing;
  assert.equal(f.updates.length, count);
});

test("background refresh updates the list without flipping loading or the spinner state", async () => {
  const f = fixture();
  await load(f, record());
  assert.equal(f.controller.state.loading, false);
  const poll = f.controller.refresh({ background: true });
  assert.equal(f.controller.state.loading, false);
  const blocked = f.controller.refresh();
  f.requests.at(-1).resolve(response(record(first, "running")));
  await poll;
  await blocked;
  assert.equal(f.controller.state.tasks[0].status, "running");
  assert.equal(f.controller.state.loading, false);
  assert.equal(f.controller.state.error, "");
  assert.equal(f.requests.length, 2);
});

test("result snapshots load without computation, clone on adoption, and reject stale selection or generation", async () => {
  const f = fixture();
  const completed = { ...record(first, "done"), result_ref: { snapshot: { contract: "firesky-result-snapshot-v1" } } };
  const result = { model_results: { gfs: { quality_index: 0 } } };
  await load(f, completed, record(second));
  const events = f.controller.select(first);
  const snapshot = f.requests.find((r) => r.method === "result_restore");
  snapshot.resolve(result);
  f.requests.find((r) => r.method === "task_events").resolve({ task_id: first, events: [], next_seq: 2, truncated: false });
  await events;
  await new Promise((resolve) => setImmediate(resolve));
  const publication = f.controller.publication();
  assert.equal(publication.result.model_results.gfs.quality_index, 0);
  publication.result.model_results.gfs.quality_index = 1;
  assert.equal(f.controller.publication().result.model_results.gfs.quality_index, 0);
  assert.equal(publication.requestId, first);
  assert.equal(publication.publishedAtUtc, completed.updated_at_utc);
  assert.deepEqual(f.requests.map((r) => r.method), ["task_history", "result_restore", "task_events"]);
  for (const reset of [false, true]) {
    f.controller.closeEvents();
    const selecting = f.controller.select(first);
    const pending = f.requests.findLast((r) => r.method === "result_restore");
    if (reset) f.controller.reset();
    else f.controller.closeEvents();
    pending.resolve(result);
    f.requests.findLast((r) => r.method === "task_events").resolve({ task_id: first, events: [], next_seq: 2, truncated: false });
    await selecting;
    assert.equal(f.controller.state.result, null);
    assert.equal(f.controller.publication(), null);
  }
});

test("missing or malformed snapshots display an error and can be explicitly retried", async () => {
  const f = fixture();
  await load(f, { ...record(first, "done"), result_ref: { snapshot: { contract: "firesky-result-snapshot-v1" } } });
  const selecting = f.controller.select(first);
  f.requests.find((r) => r.method === "result_restore").reject(new Error("snapshot expired"));
  f.requests.find((r) => r.method === "task_events").resolve({ task_id: first, events: [], next_seq: 2, truncated: false });
  await selecting;
  assert.equal(f.controller.state.resultError, "snapshot expired");
  assert.equal(f.controller.publication(), null);
  const retry = f.controller.loadResult();
  f.requests.at(-1).resolve({ model_results: {} });
  await retry;
  assert.match(f.controller.state.resultError, /不完整/);
  assert.equal(f.controller.state.resultLoading, false);
});

test("stale refresh finally does not clear refreshing for a newer reset generation", async () => {
  const f = fixture();
  const stale = f.controller.refresh();
  f.controller.reset();
  const next = f.controller.refresh();
  assert.equal(f.requests.length, 2);
  f.requests[0].reject(new Error("stale"));
  await stale;
  // Newer generation's in-flight refresh must still hold refreshing = true and ignore another concurrent refresh.
  const ignored = f.controller.refresh();
  assert.equal(f.requests.length, 2);
  f.requests[1].resolve(response(record(first)));
  await next;
  await ignored;
  assert.equal(f.controller.state.tasks.length, 1);
  assert.equal(f.controller.state.loading, false);
});
