import type { GridCell } from "./map-grid";

export type RecordValue = Record<string, unknown>;
export const record = (value: unknown): RecordValue =>
  value !== null && typeof value === "object" && !Array.isArray(value) ? value as RecordValue : {};
export const numeric = (value: unknown): number | null =>
  typeof value === "number" && Number.isFinite(value) ? value : null;
const cleanNegativeZero = (formatted: string): string =>
  formatted.replace(/^-0(?:\.0+)?$/, (match) => match.slice(1));
export function cloudFieldScopeLabel(value: unknown): string {
  const halfAngle = numeric(value);
  if (halfAngle === null) return "前方";
  if (halfAngle >= 179.5) return "全天";
  if (halfAngle >= 89.5) return "太阳前向半天";
  return "太阳方向扇区";
}
export const format = (value: unknown, digits = 2): string => {
  const num = numeric(value);
  return num === null ? "--" : cleanNegativeZero(num.toFixed(digits));
};
export const percent = (value: unknown): string => {
  const num = numeric(value);
  return num === null ? "--" : `${cleanNegativeZero((num * 100).toFixed(0))}%`;
};
export const timeLabel = (value: unknown): string => typeof value === "string" && value.length >= 16 ? value.slice(11, 16) : "--";
export function modelReport(result: RecordValue | null, model: string): RecordValue | null {
  if (record(result?.model_errors)[model] != null) return null;
  const value = record(result?.model_results)[model];
  return value && typeof value === "object" ? record(value) : null;
}
export function modelError(result: RecordValue | null, model: string): string {
  const value = record(result?.model_errors)[model];
  return typeof value === "string" ? value : "";
}
export function windowLabel(report: RecordValue | null): string {
  const window = record(report?.timing_window);
  const geometry = record(report?.geometry_window), samples = steps(report);
  return `${timeLabel(window.start_time_local ?? geometry.start_time_local ?? samples[0]?.valid_time_local)} - ${timeLabel(window.end_time_local ?? geometry.end_time_local ?? samples.at(-1)?.valid_time_local)}`;
}
export const metrics = [
  ["burnable", "有效可烧云量", "有效可烧云占比"],
  ["material", "云质厚度", "云体材质负载"],
  ["brightness", "亮度色彩", "霞光亮度与色彩评分"],
  ["cloud_layer", "主要云层", "云底–云顶 AGL"],
  ["aod", "AOD 550", "事件时刻 · 气溶胶光学厚度"],
  ["incoming", "入射受光", "太阳入射照亮云体的因子"],
  ["contrast", "返程对比度", "观测者视线大气对比因子"],
  ["duration", "持续时长", "核心观赏窗口 · 分钟"],
  ["confidence", "输入支持度", "数据与输入支持情况，非命中概率"],
  ["convective", "对流风险", "模式对流风险指标 · 非事件概率"],
];
export const nowcastMetrics = [
  ["near_cloud_ratio", "近场云量", "观测点附近卫星云覆盖"],
  ["far_cloud_ratio", "远场云量", "太阳方向远场云覆盖"],
  ["cloud_blanket_score", "云幕", "光学观测 · 卫星云幕评分"],
  ["cloud_texture_score", "纹理", "光学观测 · 卫星云顶纹理"],
  ["horizon_clearance_score", "地平线通透", "光学观测 · 地平线通透度"],
  ["satellite_low_cloud_state", "低云状态", "卫星校准与垂直先验"],
  ["cloud_type_label", "多光谱云类", "桌面实况未计算 · HSD 通道不产生云类概率"],
  ["satellite_motion_quality", "运动质量", "卫星云体运动状态"],
  ["geometric_path_blocking_risk", "光路阻塞风险", "太阳入射路径"],
  ["calibrated_sample_coverage_ratio", "采样覆盖率", "卫星有效采样比例"],
  ["confidence", "实况支持度", "卫星反演支持 · 非命中概率"],
  ["effective_convective_risk", "区域对流风险", "雷达有效值 · 非事件概率"],
  ["effective_path_blocking_risk", "雷达有效光路风险", "雷达有效值 · 光路约束风险"],
  ["convective_score_ceiling", "对流顶棚", "评分顶棚 · 约束封顶上限"],
  ["aod", "AOD 550", "事件时刻 · 气溶胶光学厚度"],
];
const MOTION_LABELS: Record<string, string> = {
  observation: "原始观测",
  strong: "可靠",
  decayed: "已衰减",
  unknown: "未知",
  "diagnostic-only": "仅供诊断",
};
const LOW_CLOUD_LABELS: Record<string, string> = {
  detected: "检测到低云",
  clear: "无低云",
  unknown: "未知",
};
export function metricValue(key: string, report: RecordValue | null, nowcast = false): string {
  if (!report) return "--";
  if (key === "aod") return format(record(report.aerosol).aod550);
  if (key === "confidence") return percent(nowcast ? record(report.nowcast).confidence : report.confidence_score);
  const components = record(report.quality_components);
  if (nowcast) {
    const value = record(report.nowcast)[key];
    if (key === "satellite_motion_quality") {
      return typeof value === "string"
        ? (Object.hasOwn(MOTION_LABELS, value) ? MOTION_LABELS[value] : (value || "--"))
        : "--";
    }
    if (key === "satellite_low_cloud_state") {
      return typeof value === "string"
        ? (Object.hasOwn(LOW_CLOUD_LABELS, value) ? LOW_CLOUD_LABELS[value] : (value || "--"))
        : "--";
    }
    if (key === "cloud_type_label") return typeof value === "string" && value ? value : Object.keys(record(report.nowcast)).length ? "未计算" : "--";
    return percent(value);
  }
  switch (key) {
    case "burnable": return percent(components.burnable_cloud_coverage_effective ?? report.burnable_cloud_coverage_effective);
    case "material": return percent(components.cloud_material);
    case "brightness": return percent(components.brightness_color);
    case "cloud_layer": return cloudLayerMetricValue(report);
    case "incoming": return format(components.incoming_aod_illumination_factor);
    case "contrast": return format(components.observer_aod_contrast_factor);
    case "duration": return format(report.duration_minutes ?? components.duration_minutes, 0);
    case "confidence": return percent(report.confidence_score);
    case "convective": return format(report.convective_risk);
    case "disagreement": return format(report.model_disagreement_score);
    default: return "--";
  }
}

function cloudLayerMetricValue(report: RecordValue): string {
  const base = numeric(report.dominant_burnable_cloud_base_agl_mean_m);
  const top = numeric(report.dominant_burnable_cloud_top_agl_mean_m);
  return base === null || top === null || base < 0 || top < base ? "--" : `${(base / 1000).toFixed(1)}–${(top / 1000).toFixed(1)} km`;
}

export type AodReading = { source: string; value: string; available: boolean };

/** Read the shared environmental AOD range without averaging model reports. */
export function aodReading(reports: Array<RecordValue | null>): AodReading {
  const values: number[] = [];
  const sources: string[] = [];
  for (const report of reports) {
    const aerosol = record(report?.aerosol);
    const value = numeric(aerosol.aod550);
    if (value === null || value < 0) continue;
    values.push(value);
    const source = String(aerosol.source ?? aerosol.quality ?? "").toLowerCase();
    sources.push(source.startsWith("geos") || source.includes("geos") ? "GEOS-FP" : source.includes("cams") ? "CAMS" : "其他来源");
  }
  if (!values.length) return { source: "暂无来源", value: "--", available: false };
  const source = sources.every((value) => value === "CAMS") ? "CAMS"
    : sources.every((value) => value === "GEOS-FP") ? "GEOS-FP"
    : sources.every((value) => value !== "CAMS" && value !== "GEOS-FP") ? "其他来源" : "混合来源";
  let low = values[0], high = values[0];
  for (const v of values) {
    if (v < low) low = v;
    if (v > high) high = v;
  }
  return { source, value: low === high ? low.toFixed(2) : `${low.toFixed(2)} – ${high.toFixed(2)}`, available: true };
}
export function steps(report: RecordValue | null): RecordValue[] {
  return Array.isArray(report?.steps) ? report.steps.map(record) : [];
}
/** Preserve invalid samples as gaps; do not connect a curve across missing data. */
export function curveSegments(report: RecordValue | null): Array<Array<{ time: number; value: number }>> {
  const segments: Array<Array<{ time: number; value: number }>> = [[]];
  const seen = new Set<number>();
  for (const step of steps(report)) {
    // The Python report emits offset-aware local times; never parse naive times in the browser's zone.
    const stamp = step.valid_time_utc ?? step.valid_time_local;
    const time = typeof stamp === "string" && /(?:z|[+-]\d{2}:\d{2})$/i.test(stamp) ? Date.parse(stamp) : NaN;
    const value = numeric(step.instant_quality_index);
    if (!Number.isFinite(time) || value === null || value < 0 || value > 2.5
      || step.valid === false || step.selected_regime === "invalid") {
      if (segments.at(-1)!.length) segments.push([]);
      continue;
    }
    if (seen.has(time)) continue;
    seen.add(time);
    const current = segments.at(-1)!;
    if (current.length && time <= current[current.length - 1].time) {
      segments.push([{ time, value }]);
      continue;
    }
    current.push({ time, value });
  }
  return segments.filter((segment) => segment.length);
}
export function regionalCells(report: RecordValue | null): GridCell[] {
  const cells = new Map<string, GridCell>();
  for (const [rows, failed] of [[report?.points, false], [report?.errors, true]] as const) {
    if (!Array.isArray(rows)) continue;
    for (const item of rows) {
      const row = record(item), lat = numeric(row.lat), lon = numeric(row.lon);
      if (lat === null || lon === null || Math.abs(lat) > 90 || Math.abs(lon) > 180) continue;
      const cellInvalid = failed || row.valid === false || row.selected_regime === "invalid";
      const value = cellInvalid ? null : numeric(row.peak_quality_index ?? row.quality_index);
      cells.set(`${lat},${lon}`, [lat, lon, value !== null && value >= 0 && value <= 2.5 ? value : null]);
    }
  }
  return [...cells.values()];
}
