import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";
import ts from "typescript";

const exports = {};
vm.runInNewContext(ts.transpileModule(readFileSync(new URL("./forecast-time.ts", import.meta.url), "utf8"), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS },
}).outputText, { exports, Date, Set });
const { utcTime, stepUtc, forecastTimes, defaultForecastTime, skyTimeline } = exports;

test("UTC identity retains microseconds and normalizes offset-equivalent instants", () => {
  assert.equal(utcTime("2026-11-11T18:00:00.123456+08:00"), "2026-11-11T10:00:00.123456Z");
  assert.equal(utcTime("2026-11-11t18:00:00.123456z"), "2026-11-11T18:00:00.123456Z");
  assert.equal(utcTime("2026-11-11T18:00:00.123456000+08:00"), "2026-11-11T10:00:00.123456Z");
  assert.equal(utcTime("2026-11-11T00:30:00.000001+01:00"), "2026-11-10T23:30:00.000001Z");
  assert.equal(stepUtc({ valid_time_utc: "invalid", valid_time_local: "2026-11-11T18:00:00+08:00" }), "2026-11-11T10:00:00Z");
});
test("naive, invalid and non-calendar timestamps cannot become query identities", () => {
  for (const time of [null, "2026-11-11T18:00:00", "2026-02-30T18:00:00Z", "2026-11-11T24:00:00Z", "2026-11-11", "2026-11-11T18:00:00+99:00"]) assert.equal(utcTime(time), null);
});
test("time choices deduplicate instants without rounding sub-millisecond rows", () => {
  const report = { steps: [
    { valid_time_utc: "2026-11-11T10:00:00.123456Z", instant_quality_index: 0 },
    { valid_time_local: "2026-11-11T18:00:00.123456+08:00" },
    { valid_time_utc: "2026-11-11T10:00:00.123457Z", instant_quality_index: 1 },
    { valid_time_local: "2026-11-11T18:00:00" },
  ] };
  assert.equal(forecastTimes(report).length, 2);
  assert.equal(defaultForecastTime(report), "2026-11-11T10:00:00.123457Z");
  assert.equal(defaultForecastTime({ ...report, best_time_local: "2026-11-11T18:00:00.123456+08:00" }), "2026-11-11T10:00:00.123456Z");
  assert.equal(defaultForecastTime({ steps: [] }), null);
});

test("timeline countdown uses report date and observation timezone, never today's browser date", () => {
  const report = { target_date: "2026-11-30", timing_window: { start_time_local: "16:30", end_time_local: "17:30" }, best_time_local: "17:00" };
  assert.equal(skyTimeline(report, "Asia/Shanghai", Date.parse("2026-11-30T08:40:00Z")).countdown, "20 分钟后");
  assert.equal(skyTimeline(report, "Asia/Shanghai", Date.parse("2026-12-01T08:40:00Z")).countdown, null);
  assert.equal(skyTimeline(report, "UTC", Date.parse("2026-11-30T08:40:00Z")).countdown, null);
  assert.equal(skyTimeline(report, "invalid", Date.parse("2026-11-30T08:40:00Z")).countdown, null);
  assert.equal(skyTimeline(report, "Asia/Shanghai", Date.parse("2026-11-30T09:10:00Z")).countdown, null);
});

test("timeline preserves cross-midnight windows and explicit DST offsets", () => {
  const report = { target_date: "2026-11-30", timing_window: { start_time_local: "23:30", end_time_local: "00:30" }, best_time_local: "00:00" };
  const cross = skyTimeline(report, "Asia/Shanghai", Date.parse("2026-11-30T15:45:00Z"));
  assert.equal(cross.bestPct, 50);
  assert.equal(cross.countdown, "15 分钟后");
  assert.equal(skyTimeline({ timing_window: { start_time_local: "2026-11-01T01:00:00-04:00", end_time_local: "2026-11-01T02:30:00-05:00" }, best_time_local: "2026-11-01T01:30:00-05:00" }, "America/New_York", Date.parse("2026-11-01T05:30:00Z")).countdown, "1 小时 0 分后");
  assert.equal(skyTimeline(null, "UTC"), null);
  assert.equal(skyTimeline({ timing_window: { start_time_local: "24:00", end_time_local: "01:00" } }, "UTC"), null);
});
