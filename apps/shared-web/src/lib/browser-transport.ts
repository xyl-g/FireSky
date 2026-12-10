import type { EngineStatus, ProgressEvent, RpcRequestHandle } from "./ipc";
import type { RemoteServerConfig } from "./remote-connection";

const PREFIX = "/api/v1/firesky/desktop";
const METHODS = new Set([
  "hello", "search", "metadata", "inventory", "check", "prepare", "forecast",
  "publications", "dismiss", "network_probe", "cams_credentials", "profile_query",
  "retention_settings", "save_retention_settings", "data_sync_settings", "alert_settings",
  "terrain_inventory", "task_history", "task_events", "task_forget", "result_restore",
]);
type FailureCode = "invalid_request" | "operation_failed" | "cancelled" | "engine_unavailable" | "engine_exited";
type Row = Record<string, unknown>;
const object = (value: unknown): value is Row => typeof value === "object" && value !== null && !Array.isArray(value);
const fail = (code: FailureCode, message: string) => Object.assign(new Error(message), { code });
const disconnected = () => fail("engine_exited", "服务连接已变化，请重新检查数据；已提交的服务端任务可能仍在执行。");
const defaultRemoteConfig = (): RemoteServerConfig => ({ url: "", token: "" });

interface Connection {
  instance: string;
  generation: number;
}
interface Active {
  generation: number;
  reject(error: unknown): void;
  abort?: () => void;
}

/** The browser reconnects its own session; it never restarts the shared service. */
export class BrowserTransport {
  private config: RemoteServerConfig;
  private generation = 0;
  private instance: string | null = null;
  private current: EngineStatus = {
    running: false, workspace: null, python: null, engineBinary: null, spawnError: null, generation: 0,
  };
  private statusRevision = 0;
  private pendingStatus: Promise<EngineStatus> | null = null;
  private active = new Map<string, Active>();
  private inFlightIds = new Map<string, symbol>();
  private statusHandlers = new Set<(status: EngineStatus) => void>();
  private progressHandlers = new Set<(requestId: string, event: ProgressEvent) => void>();

  constructor(
    private readonly fetcher: typeof fetch = (...args) => fetch(...args),
    private readonly delay: (ms: number) => Promise<void> = (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
    private readonly configProvider: () => RemoteServerConfig = defaultRemoteConfig,
    private readonly useSSE: boolean = typeof TextDecoder === "function" && typeof AbortController === "function",
  ) { this.config = { ...configProvider() }; }

  private resolveEndpoint(path: string): { baseUrl: string; target: string; cleanToken: string } {
    const baseUrl = (this.config.url ?? "").trim().replace(/\/+$/, "");
    const rawToken = (this.config.token ?? "").trim();
    if (rawToken && (/[^\x21-\x7E]/.test(rawToken) || rawToken.length > 4096)) {
      throw fail("invalid_request", "访问令牌仅支持可见 ASCII 字符且长度不得超过 4096，请在设置页重新配置。");
    }
    const cleanToken = baseUrl ? rawToken : "";
    return { baseUrl, target: baseUrl ? `${baseUrl}${PREFIX}${path}` : `${PREFIX}${path}`, cleanToken };
  }

  private emitStatus() {
    for (const handler of this.statusHandlers) {
      try { handler({ ...this.current }); } catch { /* Isolate subscriber exceptions. */ }
    }
  }

  private invalidate() {
    ++this.generation;
    for (const operation of this.active.values()) {
      operation.abort?.();
      operation.reject(disconnected());
    }
    this.active.clear();
    this.inFlightIds.clear();
  }

  private offline(message: string) {
    if (this.current.running) this.invalidate();
    this.instance = null;
    this.current = { ...this.current, running: false, generation: this.generation, spawnError: message };
    this.emitStatus();
  }

  private async json(path: string, body?: Row, notifyDisconnect = true): Promise<Row> {
    const generation = this.generation;
    const revision = this.statusRevision;
    const notifyOffline = (message: string) => {
      if (notifyDisconnect && generation === this.generation && revision === this.statusRevision) this.offline(message);
    };
    const { baseUrl, target, cleanToken } = this.resolveEndpoint(path);
    const headers: Record<string, string> = body === undefined
      ? { Accept: "application/json" }
      : { Accept: "application/json", "Content-Type": "application/json" };
    if (cleanToken) headers.Authorization = `Bearer ${cleanToken}`;
    let response: Response;
    try {
      response = await this.fetcher(target, {
        method: body === undefined ? "GET" : "POST",
        credentials: baseUrl ? "omit" : "same-origin",
        cache: "no-store",
        headers,
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      });
    } catch {
      const message = baseUrl
        ? "无法连接远端 Rust 服务，请检查服务器地址、Cloudflare Tunnel 与跨域白名单配置。"
        : "无法连接 Rust 服务；已提交的任务可能仍在执行，请重新连接后检查。";
      notifyOffline(message);
      throw fail("engine_unavailable", message);
    }
    let value: unknown;
    try { value = await response.json(); }
    catch {
      throw fail("operation_failed", "Rust 服务返回了非 JSON 响应。");
    }
    if (!response.ok) {
      const detail = object(value) ? value.error : undefined;
      const code = object(detail) && typeof detail.code === "string" ? detail.code : response.status === 400 ? "invalid_request" : "operation_failed";
      const message = response.status === 401
        ? "访问令牌无效或未配置，请在设置页检查远端服务器令牌。"
        : object(detail) && typeof detail.message === "string"
          ? detail.message : typeof detail === "string" ? detail : `Rust 服务请求失败 (${response.status})。`;
      if (code === "engine_exited" || response.status === 401 || response.status === 403) notifyOffline(message);
      throw fail(code as FailureCode, message);
    }
    if (!object(value)) throw fail("operation_failed", "Rust 服务响应必须是对象。");
    return value;
  }

  /**
   * 尝试消费服务端实时 SSE 事件流（GET /desktop/jobs/{id}/events）。
   * 若服务端不支持（404 / 非 event-stream）或流中途断开，返回 `{ fallback: true }` 无感回退轮询。
   */
  private async tryConsumeSSE<T>(
    requestId: string,
    connection: Connection,
    state: { lastProgress: number },
    release: () => void,
    signal: AbortSignal,
  ): Promise<{ fallback: true } | { fallback: false; value: T }> {
    const path = `/jobs/${encodeURIComponent(requestId)}/events?instance_id=${encodeURIComponent(connection.instance)}`;
    const { baseUrl, target, cleanToken } = this.resolveEndpoint(path);
    const headers: Record<string, string> = { Accept: "text/event-stream" };
    if (cleanToken) headers.Authorization = `Bearer ${cleanToken}`;
    let response: Response;
    try {
      response = await this.fetcher(target, {
        method: "GET",
        credentials: baseUrl ? "omit" : "same-origin",
        cache: "no-store",
        headers,
        signal,
      });
    } catch {
      this.assertConnection(connection);
      return { fallback: true };
    }
    this.assertConnection(connection);
    if (response.status === 409) {
      this.offline("服务连接已变化，请重新检查数据；已提交的服务端任务可能仍在执行。");
      throw disconnected();
    }
    if (response.status === 401 || response.status === 403) {
      const msg = response.status === 401
        ? "访问令牌无效或未配置，请在设置页检查远端服务器令牌。"
        : `Rust 服务拒绝访问 (${response.status})。`;
      this.offline(msg);
      throw fail("operation_failed", msg);
    }
    const contentType = response.headers?.get?.("content-type") ?? "";
    if (!response.ok || !response.body || !contentType.toLowerCase().includes("text/event-stream")) {
      return { fallback: true };
    }

    const MAX_SSE_BUFFER_CHARS = 64 * 1024 * 1024;
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    let lineParts: string[] = [];
    let lineLen = 0;
    let dataLines: string[] = [];
    let frameLen = 0;

    const flushFrame = (): { value: T } | null => {
      if (!dataLines.length) return null;
      const joined = dataLines.join("\n");
      dataLines = [];
      frameLen = 0;
      let row: unknown;
      try { row = JSON.parse(joined); }
      catch { return null; }
      if (!object(row)) return null;
      return this.handleJobRow<T>(requestId, connection, row, state, release);
    };

    const consumeLine = (rawLine: string): { value: T } | null | "overflow" => {
      const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
      if (line.length === 0) return flushFrame();
      if (line.startsWith(":")) return null;
      if (line.startsWith("data:")) {
        const rest = line.slice(5);
        const piece = rest.startsWith(" ") ? rest.slice(1) : rest;
        frameLen += piece.length + 1;
        if (frameLen > MAX_SSE_BUFFER_CHARS) return "overflow";
        dataLines.push(piece);
      }
      return null;
    };

    try {
      for (;;) {
        const { done, value } = await reader.read();
        this.assertConnection(connection);
        const chunk = value ? decoder.decode(value, { stream: !done }) : (done ? decoder.decode() : "");
        if (chunk.length > 0) {
          let start = 0;
          for (;;) {
            const nl = chunk.indexOf("\n", start);
            if (nl < 0) break;
            const segment = chunk.slice(start, nl);
            if (lineLen + segment.length > MAX_SSE_BUFFER_CHARS) return { fallback: true };
            const fullLine = lineParts.length ? (lineParts.push(segment), lineParts.join("")) : segment;
            lineParts = [];
            lineLen = 0;
            start = nl + 1;
            const settled = consumeLine(fullLine);
            if (settled === "overflow") return { fallback: true };
            if (settled) return { fallback: false, value: settled.value };
          }
          if (start < chunk.length) {
            const tail = chunk.slice(start);
            lineLen += tail.length;
            if (lineLen > MAX_SSE_BUFFER_CHARS) return { fallback: true };
            lineParts.push(tail);
          }
        }
        if (done) {
          if (lineParts.length) {
            const settled = consumeLine(lineParts.join(""));
            lineParts = [];
            lineLen = 0;
            if (settled === "overflow") return { fallback: true };
            if (settled) return { fallback: false, value: settled.value };
          }
          const trailing = flushFrame();
          if (trailing) return { fallback: false, value: trailing.value };
          return { fallback: true };
        }
      }
    } catch (error) {
      if (error && typeof error === "object" && "code" in error) throw error;
      this.assertConnection(connection);
      return { fallback: true };
    } finally {
      try { await reader.cancel(); } catch { /* Stream already closed. */ }
    }
  }

  private handleJobRow<T>(
    requestId: string,
    connection: Connection,
    row: Row,
    state: { lastProgress: number },
    release: () => void,
  ): { value: T } | null {
    this.assertConnection(connection);
    if (row.request_id !== requestId || row.instance_id !== connection.instance
      || !Number.isSafeInteger(row.progress_seq) || (row.progress_seq as number) < state.lastProgress) {
      throw fail("operation_failed", "Rust 服务任务身份或进度序号不匹配。");
    }
    const seq = row.progress_seq as number;
    if (seq > state.lastProgress && object(row.progress)) {
      for (const handler of this.progressHandlers) {
        try { handler(requestId, row.progress as ProgressEvent); } catch { /* Isolate subscriber exceptions. */ }
      }
    }
    state.lastProgress = seq;
    if (row.status === "done") {
      release();
      if (!("result" in row)) throw fail("operation_failed", "Rust 服务任务缺少结果。");
      return { value: row.result as T };
    }
    if (row.status === "cancelled") { release(); throw fail("cancelled", "任务已取消。"); }
    if (row.status === "failed") {
      release();
      const error = object(row.error) ? row.error : {};
      throw fail(
        typeof error.code === "string" ? error.code as FailureCode : "operation_failed",
        typeof error.message === "string" ? error.message : "Rust 服务任务失败。",
      );
    }
    if (row.status !== "running") throw fail("operation_failed", "Rust 服务任务状态无效。");
    return null;
  }

  status(): Promise<EngineStatus> {
    if (this.pendingStatus) return this.pendingStatus;
    const revision = this.statusRevision;
    const pending = (async () => {
      const raw = await this.json("/status");
      if (revision !== this.statusRevision) throw disconnected();
      if (raw.running !== true || raw.protocol !== 1 || raw.engine !== "firesky-rust"
        || typeof raw.instance_id !== "string" || !raw.instance_id || typeof raw.workspace !== "string") {
        this.offline("Rust 服务握手不匹配。");
        throw fail("engine_unavailable", this.current.spawnError!);
      }
      if (this.instance !== null && this.instance !== raw.instance_id) this.invalidate();
      if (this.generation === 0) this.generation = 1;
      this.instance = raw.instance_id;
      this.current = {
        running: true, workspace: raw.workspace, python: null, engineBinary: null,
        spawnError: null, generation: this.generation,
      };
      this.emitStatus();
      return { ...this.current };
    })();
    this.pendingStatus = pending;
    void pending.finally(() => { if (this.pendingStatus === pending) this.pendingStatus = null; }).catch(() => undefined);
    return pending;
  }

  async restart(): Promise<EngineStatus> {
    ++this.statusRevision;
    this.pendingStatus = null;
    this.invalidate();
    this.instance = null;
    this.config = { ...this.configProvider() };
    this.current = { ...this.current, running: false, generation: this.generation, spawnError: null };
    this.emitStatus();
    return this.status();
  }

  private assertConnection(connection: Connection) {
    if (!this.current.running || connection.generation !== this.generation || connection.instance !== this.instance) throw disconnected();
  }

  start<T>(requestId: string, method: string, params: Row): RpcRequestHandle<T> {
    if (!METHODS.has(method)) throw fail("invalid_request", "此操作不通过浏览器远程接口提供。");
    if (typeof requestId !== "string" || !requestId.trim() || this.inFlightIds.has(requestId) || this.active.has(requestId)) {
      throw fail("invalid_request", "请求标识无效或正在执行中。");
    }
    const flight = Symbol();
    this.inFlightIds.set(requestId, flight);
    let connection: Connection;
    const started = (async () => {
      if (this.current.running && this.instance !== null) {
        connection = { instance: this.instance, generation: this.generation };
      } else {
        const status = await this.status();
        connection = { instance: this.instance!, generation: status.generation };
      }
      this.assertConnection(connection);
      const ack = await this.json("/jobs", { request_id: requestId, instance_id: connection.instance, method, params });
      this.assertConnection(connection);
      if (ack.request_id !== requestId || ack.instance_id !== connection.instance || ack.status !== "running") {
        throw fail("operation_failed", "Rust 服务任务确认不匹配。");
      }
    })();
    const result = started.then(async () => {
      let rejectStale!: (error: unknown) => void;
      const stale = new Promise<never>((_, reject) => { rejectStale = reject; });
      const controller = this.useSSE && typeof AbortController === "function" ? new AbortController() : null;
      const operation: Active = {
        generation: connection.generation,
        reject: rejectStale,
        abort: controller ? () => controller.abort() : undefined,
      };
      this.active.set(requestId, operation);
      const progressState = { lastProgress: 0 };
      const release = () => {
        void this.json(`/jobs/${encodeURIComponent(requestId)}/release`, { instance_id: connection.instance }, false)
          .catch(() => undefined);
      };
      const monitor = (async () => {
        if (this.useSSE && controller) {
          const sse = await this.tryConsumeSSE<T>(requestId, connection, progressState, release, controller.signal);
          if (!sse.fallback) return sse.value;
        }
        for (;;) {
          this.assertConnection(connection);
          const row = await this.json(`/jobs/${encodeURIComponent(requestId)}?instance_id=${encodeURIComponent(connection.instance)}`);
          const settled = this.handleJobRow<T>(requestId, connection, row, progressState, release);
          if (settled) return settled.value;
          await this.delay(300);
        }
      })();
      try { return await Promise.race([monitor, stale]); }
      finally {
        controller?.abort();
        if (this.active.get(requestId) === operation) this.active.delete(requestId);
      }
    }).finally(() => {
      if (this.inFlightIds.get(requestId) === flight) this.inFlightIds.delete(requestId);
    });
    void result.catch(() => undefined);
    return {
      requestId, result,
      cancel: async () => {
        await started;
        this.assertConnection(connection);
        const row = await this.json(`/jobs/${encodeURIComponent(requestId)}/cancel`, { instance_id: connection.instance });
        this.assertConnection(connection);
        if (typeof row.requested !== "boolean") throw fail("operation_failed", "Rust 服务取消确认无效。");
        return { requested: row.requested };
      },
    };
  }

  onStatus(handler: (status: EngineStatus) => void): () => void {
    this.statusHandlers.add(handler);
    return () => { this.statusHandlers.delete(handler); };
  }

  onProgress(handler: (requestId: string, event: ProgressEvent) => void): () => void {
    this.progressHandlers.add(handler);
    return () => { this.progressHandlers.delete(handler); };
  }
}
