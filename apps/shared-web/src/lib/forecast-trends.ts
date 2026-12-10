import { cloudFieldScopeLabel } from "./forecast-display";
import { stepUtc } from "./forecast-time";

export type TrendKey = "cloud" | "coverage" | "burnable" | "ratio" | "transmission" | "blocking";
export type TrendValueKey = TrendKey | "aod";
export interface TrendDefinition {
  key: TrendKey;
  field: string;
  label: string;
  color: string;
  dash: string;
}
export const TREND_SERIES: TrendDefinition[] = [
  { key: "cloud", field: "forward_view_cloud_field_amount", label: "总云量", color: "var(--fs-chart-coverage)", dash: "" },
  { key: "coverage", field: "burnable_cloud_coverage", label: "可烧云占比", color: "var(--fs-chart-coverage)", dash: "7 3" },
  { key: "burnable", field: "forward_burnable_cloud_field_amount", label: "可烧云量", color: "var(--fs-chart-illumination)", dash: "2 3" },
  { key: "ratio", field: "forward_burnable_cloud_ratio", label: "可烧比例", color: "var(--fs-chart-illumination)", dash: "8 3 2 3" },
  { key: "transmission", field: "observer_return_transmission", label: "气溶胶回程 T", color: "var(--fs-chart-transmission)", dash: "" },
  { key: "blocking", field: "solar_incoming_block_risk", label: "太阳入射阻挡", color: "var(--fs-error)", dash: "4 3" },
];
export function trendDefinitionsForReport(
  report: Record<string, unknown> | null,
  nowcast = false,
): TrendDefinition[] {
  const components = report?.quality_components;
  const scope = cloudFieldScopeLabel(
    components !== null && typeof components === "object"
      ? (components as Record<string, unknown>).forward_sector_half_angle_deg
      : null,
  );
  const scoped = TREND_SERIES.map((item) => ({
    ...item,
    label: item.key === "cloud" ? scope + "总云量"
      : item.key === "burnable" ? scope + "可烧云量"
        : item.key === "coverage" ? scope + "有效可烧云占比"
          : item.key === "ratio" ? scope + "可烧比例" : item.label,
  }));
  return nowcast
    ? scoped.filter((item) => ["coverage", "ratio", "transmission"].includes(item.key))
    : scoped;
}
export interface TrendSample {
  utc: string | null;
  time: number | null;
  valid: boolean;
  quality: number | null;
  aod: number | null;
  values: Record<TrendKey, number | null>;
}
export interface TrendPoint { time: number; value: number }
export const finiteTrend = (value: unknown): number | null =>
  typeof value === "number" && Number.isFinite(value) ? value : null;

function ratio(value: unknown): number | null {
  const number = finiteTrend(value);
  return number !== null && number >= 0 && number <= 1 ? number : null;
}
/** Keep invalid rows in place so each missing measurement can break its own line. */
export function trendSamples(report: Record<string, unknown> | null, aodField = "quality_aod550"): TrendSample[] {
  if (!Array.isArray(report?.steps)) return [];
  const seen = new Set<string>();
  const samples: TrendSample[] = [];
  for (const raw of report.steps) {
    const step = raw !== null && typeof raw === "object" && !Array.isArray(raw)
      ? raw as Record<string, unknown> : {};
    const utc = stepUtc(step);
    const parsedTime = utc === null ? Number.NaN : Date.parse(utc);
    const time = Number.isFinite(parsedTime) ? parsedTime : null;
    if (utc !== null && time !== null && seen.has(utc)) continue;
    if (utc !== null && time !== null) seen.add(utc);
    const valid = step.valid !== false && step.selected_regime !== "invalid" && time !== null;
    const values = Object.fromEntries(TREND_SERIES.map(({ key, field }) =>
      [key, valid ? ratio(step[field]) : null])) as Record<TrendKey, number | null>;
    const quality = finiteTrend(step.instant_quality_index);
    const aod = finiteTrend(step[aodField]);
    samples.push({
      utc: time !== null ? utc : null,
      time,
      valid,
      values,
      quality: valid && quality !== null && quality >= 0 && quality <= 2.5 ? quality : null,
      aod: valid && aod !== null && aod >= 0 ? aod : null,
    });
  }
  return samples;
}

export function trendValue(sample: TrendSample, key: TrendValueKey): number | null {
  return key === "aod" ? sample.aod : sample.values[key];
}

export function trendSegments(samples: TrendSample[], key: TrendValueKey): TrendPoint[][] {
  const segments: TrendPoint[][] = [];
  let current: TrendPoint[] = [];
  const flush = () => { if (current.length) segments.push(current); current = []; };
  for (const sample of samples) {
    const value = trendValue(sample, key);
    if (!sample.valid || sample.time === null || !Number.isFinite(sample.time) || value === null) {
      flush();
      continue;
    }
    if (current.length && sample.time <= current[current.length - 1].time) flush();
    current.push({ time: sample.time, value });
  }
  flush();
  return segments;
}

export function trendSummary(samples: TrendSample[]) {
  let peakIndex: number | null = null;
  let validCount = 0;
  let firstTime: number | null = null;
  let lastTime: number | null = null;
  let aodMin: number | null = null;
  let aodMax: number | null = null;
  for (const [index, sample] of samples.entries()) {
    if (sample.time !== null && Number.isFinite(sample.time)) {
      if (firstTime === null || sample.time < firstTime) firstTime = sample.time;
      if (lastTime === null || sample.time > lastTime) lastTime = sample.time;
    }
    if (!sample.valid) continue;
    validCount += 1;
    if (sample.aod !== null && Number.isFinite(sample.aod)) {
      if (aodMin === null || sample.aod < aodMin) aodMin = sample.aod;
      if (aodMax === null || sample.aod > aodMax) aodMax = sample.aod;
    }
    if (sample.quality !== null
      && (peakIndex === null || sample.quality > (samples[peakIndex].quality ?? -Infinity))) {
      peakIndex = index;
    }
  }
  return {
    validCount, peakIndex,
    firstTime,
    lastTime,
    aodMin,
    aodMax,
  };
}

export function trendTime(time: number | null, timezone: string): string {
  if (time === null || !Number.isFinite(time)) return "--";
  try {
    return new Intl.DateTimeFormat("zh-CN", {
      timeZone: timezone, hour: "2-digit", minute: "2-digit", hour12: false,
    }).format(time);
  } catch { return "--"; }
}
