import { test, expect } from "@playwright/test";
import { IN_PAGE_RPC_MOCK } from "./helpers/in-page-rpc.mjs";

// Isolated native-transport fixture; browser HTTP coverage lives in browser-http-ui.
async function fixture(page) {
  await page.addInitScript(IN_PAGE_RPC_MOCK);
  await page.addInitScript(() => {
    const tickets = new Map();
    const requests = [];
    let generation = 1;
    let offline = false;
    let historyResult = null;
    let historyError = "";
    const historyTasks = [
      {
        task_id: "a".repeat(64), request_id: "fixture-interrupted", method: "forecast", status: "interrupted",
        created_at_utc: "2026-11-11T08:00:00Z", updated_at_utc: "2026-11-11T08:01:00Z",
        cancel_requested: false, event_seq: 2, progress: { stage: "assessment", percent: 0 },
        retry_request: { kind: "point", payload: {
          name: "历史地点", lat: 30.2741, lon: 120.1551, elevation_m: 8, timezone_name: "Asia/Shanghai",
          target_date: "2026-11-15", phenomenon: "dusk", model_source: "both", forecast_mode: "model",
          satellite_source: "off", ecmwf_source: "ecmwf",
        } },
        events: [
          { seq: 1, at_utc: "2026-11-11T08:00:00Z", event: "running", data: { method: "forecast" } },
          { seq: 2, at_utc: "2026-11-11T08:01:00Z", event: "interrupted", data: { reason: "runtime_exited", retry_requires_check: true } },
        ],
      },
    ];
    const activeTicket = (method) => [...tickets.values()].findLast((item) => item.method === method && !item.settled);
    const report = (ready) => ({
      ready, datasets: ["gfs", "ecmwf", "cams"].map((source) => ({
        source, ready, request_cycle: "2026-11-11 00Z",
        missing_count: ready ? 0 : 2, verified: false,
      })),
    });
    const datasets = ["gfs", "ecmwf", "cams"].map((source) => ({
      source, path: `/fixture/cache/${source}/long-but-valid-cache-directory`,
      total_file_count: source === "cams" ? 0 : 2, total_storage_mb: source === "cams" ? 0 : 2048,
      unindexed_file_count: 0, latest_cycle: source === "cams" ? null : "2026-11-11 00Z",
      cycles: source === "cams" ? {} : {
        "2026111100": { label: "2026-11-11 00Z", files: 2, mb: 2048, hours: [0, 3, 6, 9, 12, 15, 18, 21, 24], coverage: { 0: [[0, 125, 40, 0]] } },
      },
    }));
    window.__rpcFixture = {
      requests,
      setHistory(items, result, error = "") { historyTasks.splice(0, historyTasks.length, ...items); historyResult = result; historyError = error; },
      setHistoryError(error) { historyError = error; },
      hasPending(method) { return activeTicket(method) !== undefined; },
      finishPrepare(ready = true) {
        activeTicket("prepare")?.resolve({ session: "fixture-session", report: report(ready) });
      },
      failPrepare() {
        activeTicket("prepare")?.reject({ code: "operation_failed", message: "fixture transfer failed" });
      },
      finishCancel() {
        for (const ticket of tickets.values()) {
          if (ticket.cancelled) ticket.reject({ code: "cancelled", message: "fixture cancelled" });
        }
      },
      disconnect() {
        offline = true;
        generation++;
        window.__rpcStatus = () => ({ generation, running: false, spawnError: "fixture disconnected" });
      },
      reconnect() {
        offline = false;
        generation++;
        window.__rpcStatus = () => ({ generation });
      },
      finishProbe() {
        activeTicket("network_probe")?.resolve({ checked_at: "2026-11-11T00:00:00Z", datasets: [
          { source: "gfs", state: "passed", detail: "fixture decoded GRIB", bytes_received: 1024, elapsed_ms: 200 },
          { source: "ec", state: "timeout", detail: "fixture timed out" },
          { source: "cams", state: "not_configured", detail: "fixture missing credentials" },
        ] });
      },
      appendHistoryEvent() {
        const item = historyTasks[0];
        item.status = "done";
        item.event_seq += 1;
        item.updated_at_utc = "2026-11-11T08:02:00Z";
        item.events.push({ seq: item.event_seq, at_utc: item.updated_at_utc, event: "done", data: {} });
      },
    };
    window.__rpcStatus = () => (offline ? { generation, running: false, spawnError: "fixture disconnected" } : { generation });
    window.__rpcDirect = (method, params) => {
      if (method === "hello") { requests.push({ method, params: undefined }); return { protocol: 1, engine: "firesky-rust", workspace: "/fixture", regions: [
        { code: "east-asia", label: "东亚" }, { code: "china", label: "中国" },
      ] }; }
      if (method === "inventory") return { datasets };
      if (method === "cams_credentials") return { configured: false, can_save: true, description: "fixture CAMS not configured" };
      if (method === "dismiss") return { dismissed: true };
      if (method === "publications") return { session: "fixture-session", report: report(false) };
      if (method === "retention_settings") return { settings: { prune_on_prepare: false } };
      if (method === "task_history") return {
        schema: "firesky-task-history-v1", tasks: historyTasks.map(({ events, ...item }) => item),
        total: historyTasks.length, issues: [], automatic_restart: false,
      };
      if (method === "task_events") {
        const item = historyTasks.find((row) => row.task_id === params.task_id);
        return { task_id: params.task_id, status: item?.status, events: item?.events ?? [], next_seq: item?.event_seq ?? 0, truncated: false };
      }
      if (method === "result_restore") {
        requests.push({ method, params });
        if (historyError) throw new Error(historyError);
        return structuredClone(historyResult);
      }
      if (method === "task_forget") return { forgotten: true };
      return undefined;
    };
    window.__rpcSubmit = (job) => {
      requests.push({ method: job.method, params: job.params });
      tickets.set(job.id, job);
      if (job.method === "check") job.resolve({ session: "fixture-session", report: report(false) });
      if (job.method === "prepare") job.progress({ percent: 49, message: "GFS fixture preparation" });
    };
    window.__rpcCancelJob = (job) => {
      requests.push({ method: "cancel", params: { requestId: job.id } });
      job.cancelled = true;
      return true;
    };
  });
  await page.goto("/?mapOffline=1");
  await expect(page.locator(".service-pill.ok")).toBeVisible();
  await page.getByRole("button", { name: "数据管理", exact: true }).click();
  await expect(page.getByText("0.0 MB", { exact: true })).toBeVisible();
}

test("data preparation uses an explicit dialog, retains task on navigation, and never forecasts", async ({ page }) => {
  await fixture(page);
  await page.getByRole("button", { name: "检查数据", exact: true }).click();
  await expect(page.getByText("本次数据有缺失", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "准备 / 更新数据" }).click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Control+1");
  await expect(page.getByRole("heading", { name: "数据管理", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "确认准备", exact: true }).click();
  await expect(page.getByText("GFS fixture preparation · 49%")).toBeVisible();
  await page.getByRole("button", { name: "单点预测", exact: true }).click();
  await page.getByRole("button", { name: "数据管理", exact: true }).click();
  await expect(page.getByRole("button", { name: "取消", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "取消", exact: true }).click();
  await expect(page.getByRole("button", { name: "取消中…", exact: true })).toBeDisabled();
  await expect(page.getByRole("button", { name: "检查数据", exact: true })).toBeDisabled();
  await page.evaluate(() => window.__rpcFixture.finishCancel());
  await expect(page.getByRole("button", { name: "检查数据", exact: true })).toBeEnabled();
  await page.getByRole("button", { name: "检查数据", exact: true }).click();
  await expect(page.getByText("本次数据有缺失", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "准备 / 更新数据" }).click();
  await page.getByRole("button", { name: "确认准备", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__rpcFixture.hasPending("prepare"))).toBe(true);
  await page.evaluate(() => window.__rpcFixture.finishPrepare());
  await expect(page.getByText("本次数据已齐", { exact: true })).toBeVisible();
  const methods = await page.evaluate(() => window.__rpcFixture.requests.map((request) => request.method));
  expect(methods).not.toContain("forecast");
  expect(methods).not.toContain("network_probe");
  expect(methods).not.toContain("publications");
  await page.getByRole("combobox", { name: "事件", exact: true }).selectOption("dawn");
  await expect(page.getByText("尚未检查", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "准备 / 更新数据" })).toBeDisabled();
});

test("history restores a published snapshot and original parameters without new computation", async ({ page }) => {
  await fixture(page);
  await page.evaluate(() => {
    window.__openedReports = [];
    window.open = (path) => { window.__openedReports.push(path); return null; };
    const payload = { name: "历史观测点", lat: 30, lon: 120, elevation_m: 0, timezone_name: "Asia/Shanghai", target_date: "2026-11-15", phenomenon: "dusk", model_source: "both", forecast_mode: "model", ecmwf_source: "google", aerosol_source: "geos-fp" };
    window.__rpcFixture.setHistory([{
      task_id: "c".repeat(64), method: "forecast", status: "done", created_at_utc: "2026-11-11T08:00:00Z", updated_at_utc: "2026-11-11T08:02:00Z", cancel_requested: false, event_seq: 1, progress: {}, retry_request: { kind: "point", payload }, result_ref: { snapshot: { contract: "firesky-result-snapshot-v1" } }, events: [],
    }], { model_results: { gfs: { quality_index: 0, best_time_local: "2026-11-15T17:00:00+08:00", html_report_url: `/api/v1/firesky/reports/${"a".repeat(64)}` } }, model_errors: { ec: "fixture EC unavailable" } });
  });
  await page.getByRole("button", { name: "任务历史", exact: true }).click();
  await page.getByRole("button", { name: "查看预测计算详情", exact: true }).click();
  const detail = page.getByRole("region", { name: "历史预测结果" });
  await expect(detail).toContainText("0.000 / 2.5");
  await expect(detail).toContainText("fixture EC unavailable");
  await detail.getByRole("button", { name: "打开GFS 诊断报告", exact: true }).click();
  expect(await page.evaluate(() => window.__openedReports)).toEqual([`/api/v1/firesky/reports/${"a".repeat(64)}`]);
  await detail.getByRole("button", { name: "恢复结果", exact: true }).click();
  await expect(page.getByRole("heading", { name: "单点预测", exact: true })).toBeVisible();
  await expect(page.locator(".model-summary").first().locator(".score b")).toHaveText("0.00");
  await expect(page.locator(".forecast-hero .context")).toContainText("历史观测点 · 2026-11-15 晚霞");
  await expect(page.locator(".stale-result")).toHaveCount(0);
  await expect(page.getByText("海拔 0 m", { exact: true })).toBeVisible();
  const methods = await page.evaluate(() => window.__rpcFixture.requests.map((r) => r.method));
  for (const method of ["check", "prepare", "forecast"]) expect(methods).not.toContain(method);
});

test("expired history snapshots can retry and filters close an excluded selection", async ({ page }) => {
  await fixture(page);
  await page.evaluate(() => window.__rpcFixture.setHistory([{
    task_id: "c".repeat(64), method: "forecast", status: "done", created_at_utc: "2026-11-11T08:00:00Z", updated_at_utc: "2026-11-11T08:02:00Z", cancel_requested: false, event_seq: 1, progress: {}, retry_request: { kind: "point", payload: { name: "历史结果" } }, result_ref: { snapshot: { contract: "firesky-result-snapshot-v1" } }, events: [],
  }], { model_results: { gfs: { quality_index: 1 } } }, "结果快照已清理"));
  await page.getByRole("button", { name: "任务历史", exact: true }).click();
  await page.getByRole("button", { name: "查看预测计算详情", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("结果快照已清理");
  await expect(page.getByRole("button", { name: "恢复结果", exact: true })).toHaveCount(0);
  await page.evaluate(() => window.__rpcFixture.setHistoryError(""));
  await page.getByRole("button", { name: "重新读取结果", exact: true }).click();
  await expect(page.getByRole("region", { name: "历史预测结果" })).toContainText("1.000 / 2.5");
  await page.getByRole("button", { name: "后台同步", exact: true }).click();
  await expect(page.locator(".events")).toHaveCount(0);
  await expect(page.getByText("没有符合筛选的任务", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "后台同步", exact: true })).toHaveAttribute("aria-pressed", "true");
});

test("probe failures stay distinct from decoded success and reconnect invalidates readiness", async ({ page }) => {
  await fixture(page);
  await page.getByRole("button", { name: "同步设置", exact: true }).click();
  await page.getByRole("button", { name: "探测下载", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__rpcFixture.hasPending("network_probe"))).toBe(true);
  await page.evaluate(() => window.__rpcFixture.finishProbe());
  await expect(page.getByText("下载解码通过", { exact: true })).toBeVisible();
  await expect(page.getByText("超时", { exact: true })).toBeVisible();
  await expect(page.getByText("未配置凭据", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "数据管理", exact: true }).click();
  await page.getByRole("button", { name: "检查数据", exact: true }).click();
  await expect(page.getByText("本次数据有缺失", { exact: true })).toBeVisible();
  await page.evaluate(() => window.__rpcFixture.disconnect());
  await expect(page.getByRole("button", { name: "准备 / 更新数据" })).toBeDisabled();
  await expect(page.getByText("尚未检查", { exact: true })).toBeVisible();
  await page.evaluate(() => window.__rpcFixture.reconnect());
  await page.getByRole("button", { name: "设置", exact: true }).click();
  await page.getByRole("tab", { name: "高级", exact: true }).click();
  await page.getByRole("button", { name: "重新连接", exact: true }).click();
  await page.getByRole("button", { name: "数据管理", exact: true }).click();
  await expect(page.getByRole("button", { name: "检查数据", exact: true })).toBeEnabled();
});

test("populated data layout fits narrow and wide windows in both themes", async ({ page }) => {
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await fixture(page);
  await page.getByRole("button", { name: "检查数据", exact: true }).click();
  for (const [width, height] of [[390, 667], [768, 720], [1024, 720], [1440, 720]]) {
    await page.setViewportSize({ width, height });
    for (const theme of ["light", "dark"]) {
      await expect(page.getByRole("button", { name: "检查数据", exact: true })).toBeVisible();
      await page.evaluate(async (value) => {
        document.documentElement.dataset.theme = value;
        document.querySelector(".workspace").scrollTop = 0;
        await document.fonts.ready;
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      }, theme);
      const overflow = await page.evaluate(() => ({
        document: document.documentElement.scrollWidth > innerWidth,
        workspace: document.querySelector(".workspace").scrollWidth > document.querySelector(".workspace").clientWidth,
      }));
      expect(overflow).toEqual({ document: false, workspace: false });
      // 视觉基线（tests/__screenshots__/）：布局回归不再只靠 DOM 断言兜底。
      // 字体敏感区域放 2% 像素差容忍，基线跨次运行必须逐字节稳定。
      await expect(page).toHaveScreenshot(`data-${width}-${theme}.png`, {
        fullPage: true, animations: "disabled", caret: "hide", maxDiffPixelRatio: 0.02,
      });
    }
  }
  expect(errors).toEqual([]);
});

test("changing EC source does not mislabel an in-flight probe or retain the old check snapshot", async ({ page }) => {
  await fixture(page);
  await page.getByRole("button", { name: "检查数据", exact: true }).click();
  await expect(page.getByText("本次数据有缺失", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "同步设置", exact: true }).click();
  await page.getByRole("button", { name: "探测下载", exact: true }).click();
  await page.getByRole("tab", { name: "通用", exact: true }).click();
  await page.getByRole("button", { name: "数据管理", exact: true }).click();
  await page.getByRole("button", { name: "设置", exact: true }).click();
  await page.getByRole("tablist", { name: "设置分类" }).getByRole("tab", { name: "数据", exact: true }).click();
  await page.getByLabel("EC 下载源", { exact: true }).selectOption("aws");
  await expect(page.getByRole("button", { name: "取消探测", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "数据管理", exact: true }).click();
  await expect(page.getByText("尚未检查", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "准备 / 更新数据" })).toBeDisabled();
  expect(await page.evaluate(() => window.__rpcFixture.requests.filter((request) => request.method === "cancel"))).toHaveLength(0);
  await page.evaluate(() => window.__rpcFixture.finishProbe());
  await page.getByRole("button", { name: "同步设置", exact: true }).click();
  await expect(page.getByText("下载源已变更，请重新探测当前来源。", { exact: true })).toBeVisible();
  await expect(page.getByText("下载解码通过", { exact: true })).toHaveCount(0);
  await expect(page.getByText("未探测", { exact: true })).toHaveCount(3);
  await page.getByRole("button", { name: "数据管理", exact: true }).click();
  await page.getByRole("button", { name: "检查数据", exact: true }).click();
  await expect(page.getByText("本次数据有缺失", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "同步设置", exact: true }).click();
  await page.getByRole("button", { name: "探测下载", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.__rpcFixture.requests.filter((request) => request.method === "network_probe").length)).toBe(2);
  expect(await page.evaluate(() => ({
    probe: window.__rpcFixture.requests.findLast((request) => request.method === "network_probe").params.ecmwf_source,
    check: window.__rpcFixture.requests.findLast((request) => request.method === "check").params.payload.ecmwf_source,
  }))).toEqual({ probe: "aws", check: "aws" });
  await page.evaluate(() => window.__rpcFixture.finishProbe());
  await expect(page.getByText("下载解码通过", { exact: true })).toBeVisible();
});

test("task history exposes interrupted work, replays terminal events, and restores without restarting", async ({ page }) => {
  await fixture(page);
  await page.getByRole("button", { name: "任务历史", exact: true }).click();
  await expect(page.getByRole("heading", { name: "任务历史", exact: true })).toBeVisible();
  await expect(page.getByText("不会自动重跑", { exact: true })).toBeVisible();
  const row = page.locator(".task-row").filter({ hasText: "历史地点" });
  await row.getByRole("button", { name: "查看预测计算详情", exact: true }).click();
  await expect(page.getByRole("heading", { name: "单点 · 预测计算详情", exact: true })).toBeVisible();
  await expect(page.getByText("已中断", { exact: true }).first()).toBeVisible();
  await page.evaluate(() => window.__rpcFixture.appendHistoryEvent());
  await page.getByRole("button", { name: "刷新任务历史", exact: true }).click();
  await expect(page.locator(".events ol").getByText("完成", { exact: true })).toBeVisible();
  const history = page.locator(".history-section");
  for (const [width, height] of [[390, 667], [1440, 720]]) {
    await page.setViewportSize({ width, height });
    for (const theme of ["light", "dark"]) {
      await page.evaluate(async (value) => {
        document.documentElement.dataset.theme = value;
        await document.fonts.ready;
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      }, theme);
      await history.scrollIntoViewIfNeeded();
      const layout = await page.locator(".task-row").evaluateAll((rows) => rows.map((row) => {
        const main = row.querySelector(".task-main").getBoundingClientRect();
        const actions = row.querySelector(".actions").getBoundingClientRect();
        return { overlap: main.right > actions.left + 1 && actions.right > main.left + 1 && main.bottom > actions.top + 1 && actions.bottom > main.top + 1 };
      }));
      expect(layout.some((item) => item.overlap)).toBe(false);
      expect(await history.evaluate((element) => element.scrollWidth > element.clientWidth)).toBe(false);
      // 视觉基线：历史区在 390/1440 × 双主题的像素级快照。
      await expect(history).toHaveScreenshot(`history-${width}-${theme}.png`, {
        animations: "disabled", maxDiffPixelRatio: 0.02,
      });
    }
  }

  await row.locator("summary").click();
  await row.getByRole("button", { name: "恢复参数", exact: true }).click();
  await expect(page.getByRole("heading", { name: "单点预测", exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "开始预测", exact: true })).toBeEnabled();
  let methods = await page.evaluate(() => window.__rpcFixture.requests.map((request) => request.method));
  expect(methods).not.toContain("check");
  expect(methods).not.toContain("prepare");
  expect(methods).not.toContain("forecast");

  await page.getByRole("button", { name: "开始预测", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "预测准备", exact: true });
  await expect(dialog).toContainText("历史地点 · 2026-11-15 · 晚霞");
  await expect.poll(() => page.evaluate(() => window.__rpcFixture.requests.map((request) => request.method))).toContain("check");
  methods = await page.evaluate(() => window.__rpcFixture.requests.map((request) => request.method));
  expect(methods).toContain("check");
  expect(methods).not.toContain("prepare");
  expect(methods).not.toContain("forecast");
});
