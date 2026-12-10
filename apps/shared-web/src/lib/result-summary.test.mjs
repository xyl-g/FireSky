import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import ts from "typescript";
import vm from "node:vm";
const cache = new Map();
function load(name) {
  if (cache.has(name)) return cache.get(name);
  const exports = {}; cache.set(name, exports);
  const source = ts.transpileModule(readFileSync(new URL(`${name}.ts`, import.meta.url), "utf8"), { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS } }).outputText;
  vm.runInNewContext(source, { exports, require: load, Intl, Date, Set }, { filename: name });
  return exports;
}
const { resultSummary, resultSummaryText } = load("./result-summary");
test("zero is a valid score, a failed model never reuses the other model", () => {
  const result = { model_results: { gfs: { peak_quality_index: 0, quality_level: "较弱" }, ec: { peak_quality_index: 2 } }, model_errors: { ec: "数据缺失" } };
  const summary = resultSummary(result, false, "Asia/Shanghai");
  assert.equal(summary.models[0].available, true);
  assert.equal(summary.models[0].score, 0);
  assert.equal(summary.models[1].available, false);
  assert.equal(summary.models[1].score, null);
  assert.match(resultSummaryText(result, false, "杭州", "2026-11-30", "dusk", "Asia/Shanghai"), /EC：数据缺失/);
});
test("missing scores do not become zero and matching levels retain independent times", () => {
  assert.equal(resultSummary({ model_results: { gfs: {} } }, false, "UTC").models[0].available, false);
  const summary = resultSummary({ model_results: { gfs: { quality_index: 1, quality_level: "良好", best_time_local: "2026-11-30T17:00:00+08:00" }, ec: { quality_index: 1.2, quality_level: "良好", best_time_local: "2026-11-30T17:20:00+08:00" } } }, false, "Asia/Shanghai");
  assert.match(summary.title, /档位一致/);
  assert.equal(summary.models[0].best, "17:00");
  assert.equal(summary.models[1].best, "17:20");
});
test("out-of-range or invalid reports are excluded while peak_quality_level and nowcast footer resolve", () => {
  assert.equal(resultSummary({ model_results: { gfs: { peak_quality_index: -0.5, quality_level: "错误" }, ec: { selected_regime: "invalid", quality_index: 0 } } }, false, "UTC").models.every((m) => !m.available), true);
  const nowcastReport = { peak_quality_index: 1.5, peak_quality_level: "典型大烧", best_time_local: "2026-11-30T17:15:00+08:00" };
  const nowcastSummary = resultSummary(nowcastReport, true, "Asia/Shanghai");
  assert.equal(nowcastSummary.models[0].level, "典型大烧");
  assert.match(resultSummaryText(nowcastReport, true, "杭州", "2026-11-30", "dusk", "Asia/Shanghai"), /卫星实况分析；实况支持度不代表命中概率/);
});
