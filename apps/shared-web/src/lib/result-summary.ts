import { modelError, modelReport, numeric, record, windowLabel, type RecordValue } from "./forecast-display";
import { displayTime } from "./web-report-display";

export interface ModelSummary { id: string; name: string; available: boolean; level: string; score: number | null; best: string; window: string; error: string; limitation: string }
export function resultSummary(result: RecordValue | null, nowcast: boolean, timezone: string) {
  const models: ModelSummary[] = (nowcast ? ["satellite"] : ["gfs", "ec"]).map((id) => {
    const report = nowcast ? result : modelReport(result, id);
    const score = numeric(report?.peak_quality_index ?? report?.quality_index);
    const q = record(report?.quality_components);
    return {
      id, name: nowcast ? "卫星实况" : id.toUpperCase(), available: !!report && score !== null,
      level: typeof report?.quality_level === "string" ? report.quality_level : "", score,
      best: displayTime(report?.best_time_local, timezone), window: windowLabel(report),
      error: nowcast ? "" : modelError(result, id),
      limitation: typeof q.quality_limiting_factor === "string" ? q.quality_limiting_factor : "",
    };
  });
  const available = models.filter((model) => model.available);
  const title = !result ? nowcast ? "等待实况分析" : "等待预测"
    : !available.length ? "暂无有效质量结果"
    : nowcast ? available[0].level || "卫星分析已完成"
    : available.length === 1 ? `仅 ${available[0].name} 可用，另一模式未完成`
    : available.every((model) => !!model.level && model.level === available[0].level)
      ? `GFS / EC 档位一致：${available[0].level}`
      : "GFS / EC 独立结果，请对照各自窗口";
  return { models, title };
}

export function resultSummaryText(result: RecordValue, nowcast: boolean, name: string, date: string, phenomenon: string, timezone: string) {
  const summary = resultSummary(result, nowcast, timezone);
  return [
    `FireSky · ${name} · ${date} ${phenomenon === "dawn" ? "朝霞" : "晚霞"}`,
    summary.title, `时区：${timezone}`,
    ...summary.models.map((model) => model.available
      ? `${model.name}：${model.level || "质量指数"} ${model.score!.toFixed(3)} / 2.5；最佳 ${model.best}；推荐 ${model.window}${model.limitation ? `；限制因素 ${model.limitation}` : ""}`
      : `${model.name}：${model.error || "无有效结果"}`),
    "GFS / EC 独立计算；输入支持度不代表命中概率。",
  ].join("\n");
}
