import type { ForecastKind } from "./workbench-types";
import type { PublishedForecast } from "./forecast-session";

type Row = Record<string, unknown>;
export type TaskStatus = "running" | "done" | "failed" | "cancelled" | "interrupted";
export interface RetryRequest {
  kind: ForecastKind;
  payload: Row;
}
export interface HistoryTask {
  task_id: string;
  method: string;
  status: TaskStatus;
  created_at_utc: string;
  updated_at_utc: string;
  cancel_requested: boolean;
  event_seq: number;
  retry_request: RetryRequest | null;
  result_ref: Row;
  progress: { stage?: string; source?: string; percent?: number };
}
export interface HistoryEvent {
  seq: number;
  at_utc: string;
  event: string;
  data: Row;
}
export interface HistoryState {
  tasks: HistoryTask[];
  total: number;
  issues: number;
  loaded: boolean;
  loading: boolean;
  hasMore: boolean;
  nextCursor: string | null;
  error: string;
  selectedId: string | null;
  events: HistoryEvent[];
  eventsLoading: boolean;
  eventsError: string;
  truncated: boolean;
  forgetting: string | null;
  result: Row | null;
  resultLoading: boolean;
  resultError: string;
}
interface Transport {
  request<T>(method: string, params: Row): Promise<T>;
}
const row = (value: unknown): Row =>
  value && typeof value === "object" && !Array.isArray(value) ? value as Row : {};
const text = (value: unknown, max = 256): string => typeof value === "string" ? value.slice(0, max) : "";
const id = (value: unknown): value is string => typeof value === "string" && /^[a-f0-9]{64}$/i.test(value);
const date = (value: unknown) => {
  const result = text(value, 64);
  return Number.isFinite(Date.parse(result)) ? result : "";
};
const errorText = (error: unknown) => error instanceof Error ? error.message : String(error);
const statuses = new Set(["running", "done", "failed", "cancelled", "interrupted"]);
const initial = (): HistoryState => ({
  tasks: [], total: 0, issues: 0, loaded: false, loading: false, hasMore: false, nextCursor: null, error: "",
  selectedId: null, events: [], eventsLoading: false, eventsError: "", truncated: false, forgetting: null,
  result: null, resultLoading: false, resultError: "",
});

function task(value: unknown): HistoryTask {
  const item = row(value);
  if (!id(item.task_id) || !statuses.has(String(item.status)) || !date(item.created_at_utc) || !date(item.updated_at_utc)
    || !Number.isSafeInteger(item.event_seq) || Number(item.event_seq) < 1) {
    throw new Error("任务记录格式无效，请刷新后重试。");
  }
  const retry = row(item.retry_request);
  const kind = retry.kind;
  const payload = row(retry.payload);
  const progress = row(item.progress);
  const percent = progress.percent;
  return {
    task_id: item.task_id, method: text(item.method, 64), status: item.status as TaskStatus,
    created_at_utc: date(item.created_at_utc), updated_at_utc: date(item.updated_at_utc),
    cancel_requested: item.cancel_requested === true,
    event_seq: Number(item.event_seq),
    retry_request: ["point", "regional", "nowcast"].includes(String(kind)) && retry.payload === payload
      ? { kind: kind as ForecastKind, payload: structuredClone(payload) } : null,
    result_ref: structuredClone(row(item.result_ref)),
    progress: {
      stage: text(progress.stage, 128), source: text(progress.source, 128),
      ...(typeof percent === "number" && Number.isFinite(percent) && percent >= 0 && percent <= 100 ? { percent } : {}),
    },
  };
}

/** A read-only journal client. Restoring parameters is always a separate user action. */
export class TaskHistoryController {
  state = initial();
  private revision = 0;
  private listRevision = 0;
  private eventRevision = 0;
  private loadedEventsSeq = 0;
  private resultRevision = 0;
  private refreshing = false;
  private disposed = false;
  constructor(private readonly transport: Transport, private readonly notify: (state: HistoryState) => void) {}

  private update(patch: Partial<HistoryState>) {
    if (this.disposed) return;
    this.state = { ...this.state, ...patch };
    this.notify(this.state);
  }

  reset() {
    ++this.revision;
    ++this.listRevision;
    ++this.eventRevision;
    ++this.resultRevision;
    this.loadedEventsSeq = 0;
    this.refreshing = false; // 作废旧代请求后不得阻塞下一代读取。
    this.update(initial());
  }

  /** Background polls keep `loading` untouched so the spinner only tracks user-visible reads. */
  async refresh(options: { background?: boolean; older?: boolean } = {}) {
    const background = options.background === true;
    const older = options.older === true;
    if (older && (!this.state.hasMore || !this.state.nextCursor)) return;
    if (this.disposed || this.state.loading || this.state.forgetting || this.refreshing) return;
    const revision = this.revision;
    const listing = ++this.listRevision;
    const current = () => !this.disposed && revision === this.revision && listing === this.listRevision;
    this.refreshing = true;
    this.update(background ? { error: "" } : { loading: true, error: "" });
    try {
      const response = row(await this.transport.request("task_history", { limit: 100, ...(older ? { before: this.state.nextCursor } : {}) }));
      if (!current()) return;
      if (response.schema !== "firesky-task-history-v1" || response.automatic_restart !== false
        || !Array.isArray(response.tasks) || response.tasks.length > 100
        || !Number.isSafeInteger(response.total) || Number(response.total) < response.tasks.length
        || !Array.isArray(response.issues)) throw new Error("任务历史协议不匹配，请重新连接引擎。");
      const page = response.tasks.map(task);
      if (new Set(page.map((item) => item.task_id)).size !== page.length) throw new Error("任务历史包含重复记录。");
      const cursor = typeof response.next_cursor === "string" ? response.next_cursor : null;
      if (response.has_more === true && (!cursor || cursor === this.state.nextCursor && older)) throw new Error("任务历史分页游标无效。");
      // Polls update the latest page while retaining explicitly loaded older records.
      const oldest = page.at(-1);
      const retained = older ? this.state.tasks : background && oldest && response.has_more === true
        ? this.state.tasks.filter((item) => item.created_at_utc < oldest.created_at_utc || item.created_at_utc === oldest.created_at_utc && item.task_id < oldest.task_id) : [];
      const entries = new Map(retained.map((item) => [item.task_id, item]));
      for (const item of page) entries.set(item.task_id, item);
      const tasks = [...entries.values()].sort((a, b) => b.created_at_utc.localeCompare(a.created_at_utc) || b.task_id.localeCompare(a.task_id));
      this.update({ tasks, total: Number(response.total), issues: response.issues.length, loaded: true, error: "",
        ...(!background || this.state.tasks.length <= 100 ? { hasMore: response.has_more === true, nextCursor: cursor } : {}),
      });
      if (this.state.selectedId) {
        const selected = tasks.find((item) => item.task_id === this.state.selectedId);
        if (!selected) this.closeEvents();
        else if (!this.state.eventsLoading && selected.event_seq > this.loadedEventsSeq) void this.select(selected.task_id);
      }
    } catch (error) {
      if (current()) this.update({ error: errorText(error) });
    } finally {
      if (current()) {
        this.refreshing = false;
        if (!background) this.update({ loading: false });
      }
    }
  }

  async select(taskId: string) {
    if (this.disposed || !this.state.tasks.some((item) => item.task_id === taskId)) return;
    const revision = this.revision;
    const eventRevision = ++this.eventRevision;
    const current = () => !this.disposed && revision === this.revision && eventRevision === this.eventRevision;
    const same = this.state.selectedId === taskId;
    this.update({ selectedId: taskId, events: same ? this.state.events : [], eventsLoading: true, eventsError: "", truncated: same && this.state.truncated });
    if (!same) {
      ++this.resultRevision;
      this.update({ result: null, resultLoading: false, resultError: "" });
    }
    const selected = this.state.tasks.find((item) => item.task_id === taskId)!;
    if (canRestoreResult(selected) && !this.state.result && !this.state.resultLoading && !this.state.resultError) void this.loadResult();
    try {
      const response = row(await this.transport.request("task_events", { task_id: taskId, after_seq: 0 }));
      if (!current()) return;
      if (response.task_id !== taskId || !Array.isArray(response.events) || response.events.length > 256
        || !Number.isSafeInteger(response.next_seq) || Number(response.next_seq) < 0
        || typeof response.truncated !== "boolean") throw new Error("任务事件协议不匹配。");
      let previous = 0;
      const events = response.events.map((value): HistoryEvent => {
        const event = row(value);
        if (!Number.isSafeInteger(event.seq) || Number(event.seq) <= previous
          || Number(event.seq) > Number(response.next_seq) || !date(event.at_utc)) throw new Error("任务事件顺序无效。");
        previous = Number(event.seq);
        return { seq: previous, at_utc: date(event.at_utc), event: text(event.event, 64), data: row(event.data) };
      });
      this.loadedEventsSeq = Number(response.next_seq);
      this.update({ events, truncated: response.truncated });
    } catch (error) {
      if (current()) this.update({ eventsError: errorText(error) });
    } finally {
      if (current()) this.update({ eventsLoading: false });
    }
  }

  closeEvents() {
    ++this.eventRevision;
    ++this.resultRevision;
    this.loadedEventsSeq = 0;
    this.update({ selectedId: null, events: [], eventsLoading: false, eventsError: "", truncated: false, result: null, resultLoading: false, resultError: "" });
  }

  async loadResult() {
    const selected = this.state.tasks.find((item) => item.task_id === this.state.selectedId);
    if (this.disposed || !selected || !canRestoreResult(selected) || this.state.resultLoading) return;
    const revision = ++this.resultRevision;
    const current = () => !this.disposed && revision === this.resultRevision && this.state.selectedId === selected.task_id;
    this.update({ result: null, resultLoading: true, resultError: "" });
    try {
      const result = await this.transport.request("result_restore", { task_id: selected.task_id });
      if (!current()) return;
      const data = row(result);
      const nowcast = selected.retry_request?.kind === "nowcast";
      if (data !== result || !Object.keys(data).length
        || (!nowcast && !Object.keys(row(data.model_results)).length)
        || (nowcast && !Object.keys(row(data.nowcast)).length)) throw new Error("历史结果快照不完整，无法恢复。");
      this.update({ result: structuredClone(data) });
    } catch (error) {
      if (current()) this.update({ resultError: errorText(error) });
    } finally {
      if (current()) this.update({ resultLoading: false });
    }
  }

  publication(): PublishedForecast | null {
    const selected = this.state.tasks.find((item) => item.task_id === this.state.selectedId);
    if (this.disposed || !selected?.retry_request || !canRestoreResult(selected) || !this.state.result) return null;
    const request = selected.retry_request;
    return structuredClone({
      kind: request.kind, result: this.state.result,
      requestSnapshot: { ...request, label: typeof request.payload.name === "string" ? request.payload.name : "历史结果" },
      requestId: selected.task_id, publishedAtUtc: selected.updated_at_utc,
    });
  }

  retry(taskId: string): RetryRequest | null {
    const item = this.state.tasks.find((item) => item.task_id === taskId);
    return !this.disposed && item && item.status !== "running" && item.retry_request
      ? structuredClone(item.retry_request) : null;
  }

  async forget(taskId: string) {
    const item = this.state.tasks.find((item) => item.task_id === taskId);
    if (this.disposed || this.state.forgetting || !item || item.status === "running") return false;
    const revision = this.revision;
    const current = () => !this.disposed && revision === this.revision;
    ++this.listRevision;
    this.refreshing = false; // 清单已被作废，放行下一次刷新。
    this.update({ forgetting: taskId, loading: false, error: "" });
    try {
      const response = row(await this.transport.request("task_forget", { task_id: taskId }));
      if (!current()) return false;
      if (typeof response.forgotten !== "boolean") throw new Error("删除任务记录的响应无效。");
      if (this.state.selectedId === taskId) this.closeEvents();
      this.update({ tasks: this.state.tasks.filter((entry) => entry.task_id !== taskId), total: Math.max(0, this.state.total - 1) });
      return true;
    } catch (error) {
      if (current()) this.update({ error: errorText(error) });
      return false;
    } finally {
      if (current()) this.update({ forgetting: null });
    }
  }

  dispose() {
    this.disposed = true;
    ++this.revision;
    ++this.listRevision;
    ++this.eventRevision;
    ++this.resultRevision;
  }
}

export const taskStatus = (value: TaskStatus, cancelling = false) =>
  value === "running" ? cancelling ? "取消中" : "运行中"
  : value === "done" ? "已完成" : value === "failed" ? "失败" : value === "cancelled" ? "已取消" : "已中断";
export const taskMethod = (method: string) =>
  ({ check: "数据检查", prepare: "数据准备", forecast: "预测计算", publications: "发布核验", network_probe: "下载探测", data_sync: "后台同步", terrain_download: "地形下载" } as Record<string, string>)[method] ?? "任务";

export const canRestoreResult = (item: HistoryTask) => item.method === "forecast" && item.status === "done"
  && !!item.retry_request && Object.keys(row(item.result_ref.snapshot)).length > 0;
