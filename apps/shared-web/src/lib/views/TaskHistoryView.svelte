<script lang="ts">
  import { onMount } from "svelte";
  import { History, RefreshCw, RotateCcw, Trash2, List, X, ExternalLink, Ellipsis, Eye, CircleCheck, CircleX, CirclePause, Clock, LoaderCircle } from "@lucide/svelte";
  import FireSkyMark from "./FireSkyMark.svelte";
  import { openReport, rpcRequest } from "../ipc";
  import { TaskHistoryController, canRestoreResult, taskMethod, taskStatus, type HistoryState, type HistoryTask, type RetryRequest } from "../task-history";
  import type { PublishedForecast } from "../forecast-session";
  import { resultSummary } from "../result-summary";
  import { displayTime, reportPaths } from "../web-report-display";
  import { selectionKeydown } from "../selection-keyboard";

  let { online, generation, visible, retryDisabled = false, onRestore, onRestoreResult }: {
    online: boolean;
    generation: number;
    visible: boolean;
    retryDisabled?: boolean;
    onRestore: (request: RetryRequest) => Promise<boolean>;
    onRestoreResult: (publication: PublishedForecast) => Promise<boolean>;
  } = $props();
  const controller = new TaskHistoryController({ request: rpcRequest }, (next) => { historyState = next; });
  let historyState = $state<HistoryState>(controller.state);
  let kindFilter = $state<"all" | "active" | "sync">("all");
  let alive = $state(false);
  let previousGeneration = -1;
  let previouslyOnline = false;
  let forgetTarget = $state<HistoryTask | null>(null);
  let restoring = $state<string | null>(null);
  let restoreError = $state("");
  let confirmDialog: HTMLDialogElement;
  let restoreDialog: HTMLDialogElement;
  let restoreTarget = $state<string | null>(null);
  const visibleTasks = $derived.by(() => {
    if (kindFilter === "active") return historyState.tasks.filter((item) => item.method !== "data_sync");
    if (kindFilter === "sync") return historyState.tasks.filter((item) => item.method === "data_sync");
    return historyState.tasks;
  });
  const selected = $derived(historyState.tasks.find((item) => item.task_id === historyState.selectedId));
  const resultSummaryRows = $derived(resultSummary(historyState.result, selected?.retry_request?.kind === "nowcast", String(selected?.retry_request?.payload.timezone_name ?? "UTC")).models);
  const reports = $derived(reportPaths(historyState.result, true));
  const browserZone = Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  const localTime = (value: string) => displayTime(value, browserZone, true);
  function closeOpenTaskMenus(except?: EventTarget | null) {
    if (typeof document === "undefined") return;
    for (const el of document.querySelectorAll<HTMLDetailsElement>("details.task-menu[open]")) {
      if (!except || !(except instanceof Node) || !el.contains(except)) el.open = false;
    }
  }
  const kindTitle = (item: HistoryTask) => item.retry_request?.kind === "regional" ? "区域 · "
    : item.retry_request?.kind === "nowcast" ? "实况 · " : item.retry_request?.kind === "point" ? "单点 · " : "";
  const context = (item: HistoryTask) => {
    const payload = item.retry_request?.payload ?? {};
    const name = typeof payload.name === "string" ? payload.name : Array.isArray(payload.regions) ? payload.regions.join("、") : "";
    const date = typeof payload.target_date === "string" ? payload.target_date : "";
    const event = payload.phenomenon === "dawn" ? "朝霞" : payload.phenomenon === "dusk" ? "晚霞" : "";
    const joined = [name, date, event].filter(Boolean).join(" · ");
    if (!joined && item.method === "data_sync") return "后台数据同步轮次";
    return joined;
  };
  const eventTitle = (event: string) =>
    ({ running: "开始", progress: "进度", cancel_requested: "请求取消", done: "完成", failed: "失败", cancelled: "已取消", interrupted: "已中断" } as Record<string, string>)[event] ?? "状态更新";
  const eventDetail = (data: Record<string, unknown>) => {
    const parts = ["stage", "source"].map((key) => typeof data[key] === "string" ? String(data[key]).slice(0, 128) : "").filter(Boolean);
    if (typeof data.percent === "number" && Number.isFinite(data.percent)) parts.push(`${data.percent}%`);
    return parts.join(" · ");
  };
  export function refresh() { void controller.refresh(); }

  function filter(value: typeof kindFilter) {
    kindFilter = value;
    if (selected && ((value === "sync" && selected.method !== "data_sync") || (value === "active" && selected.method === "data_sync"))) controller.closeEvents();
  }
  function select(item: HistoryTask, event?: MouseEvent) {
    const menu = (event?.currentTarget as HTMLElement | undefined)?.closest("details");
    if (menu) menu.open = false;
    void controller.select(item.task_id);
  }
  async function restoreResult() {
    restoreTarget = null;
    const publication = controller.publication();
    if (!publication || !online || retryDisabled || restoring) return;
    const connection = generation;
    restoring = historyState.selectedId;
    restoreError = "";
    try {
      if (!await onRestoreResult(publication) && alive && connection === generation) restoreError = "无法恢复结果，请等待当前任务结束后重试。";
    } catch (error) {
      if (alive && connection === generation) restoreError = error instanceof Error ? error.message : String(error);
    } finally {
      if (alive && connection === generation) restoring = null;
    }
  }
  async function showReport(path: string) {
    try { await openReport(path); }
    catch (error) { if (alive) restoreError = error instanceof Error ? error.message : String(error); }
  }

  async function restore(item: HistoryTask) {
    if (!online || retryDisabled || restoring) return;
    const retry = controller.retry(item.task_id);
    if (!retry) return;
    restoring = item.task_id;
    restoreError = "";
    try {
      if (!await onRestore(retry) && alive) restoreError = "无法恢复这份参数，请等待当前任务结束，或重新选择地点与日期。";
    } catch (error) {
      if (alive) restoreError = error instanceof Error ? error.message : String(error);
    } finally {
      if (alive) restoring = null;
    }
  }

  async function forget() {
    if (!forgetTarget || !online) return;
    const target = forgetTarget;
    const removed = await controller.forget(target.task_id);
    if (alive && removed) forgetTarget = null;
  }

  $effect(() => {
    if (generation === previousGeneration && online === previouslyOnline) return;
    previousGeneration = generation;
    previouslyOnline = online;
    controller.reset();
    forgetTarget = null;
    restoreTarget = null;
    restoreError = "";
    restoring = null;
  });
  $effect(() => {
    if (!alive || !online || !visible) return;
    void controller.refresh();
    // 5 秒后台轮询不翻转 loading，避免刷新图标与「正在读取」反复闪烁。
    const timer = setInterval(() => { void controller.refresh({ background: true }); }, 5000);
    return () => clearInterval(timer);
  });
  $effect(() => {
    if (forgetTarget && visible) confirmDialog?.showModal();
    else confirmDialog?.close();
  });
  $effect(() => {
    if (restoreTarget && visible && online && restoreTarget === historyState.selectedId) restoreDialog?.showModal();
    else { restoreDialog?.close(); restoreTarget = null; }
  });
  onMount(() => {
    alive = true;
    return () => { alive = false; controller.dispose(); };
  });
</script>

<svelte:window
  onkeydown={(event) => { if (event.key === "Escape") closeOpenTaskMenus(); }}
  onclick={(event) => { closeOpenTaskMenus(event.target); }}
/>

<section class="history-section" aria-labelledby="history-title">
  <header class="history-bar">
    <div>
      <h2 id="history-title" class="sr-only">任务历史</h2>
      <p class="summary muted" aria-live="polite">{!online ? "引擎未连接，暂时无法读取历史。" : historyState.loaded ? `显示最近 ${historyState.tasks.length} 项 · 共 ${historyState.total} 项` : historyState.loading ? "正在读取任务记录…" : "尚未读取任务记录"}</p>
    </div>
    <div class="bar-controls">
      <div class="filter-segments" role="group" data-segmented aria-label="任务类型筛选">
        <button class:active={kindFilter === "all"} aria-pressed={kindFilter === "all"} onkeydown={selectionKeydown} onclick={() => filter("all")}>全部</button>
        <button class:active={kindFilter === "active"} aria-pressed={kindFilter === "active"} onkeydown={selectionKeydown} onclick={() => filter("active")}>主动任务</button>
        <button class:active={kindFilter === "sync"} aria-pressed={kindFilter === "sync"} onkeydown={selectionKeydown} onclick={() => filter("sync")}>后台同步</button>
      </div>
      <button class="icon-button" aria-label="刷新任务历史" title="刷新任务历史" disabled={!online || historyState.loading || !!historyState.forgetting} onclick={() => controller.refresh()}><RefreshCw size={15} class={historyState.loading ? "spinning" : ""} /></button>
    </div>
  </header>

  {#if historyState.error}<p class="error banner" role="alert">{historyState.error}</p>{/if}
  {#if restoreError}<p class="error banner" role="alert">{restoreError}</p>{/if}
  {#if historyState.issues}<p class="error banner" role="status">{historyState.issues} 项记录无法核验，未将未知状态标为中断。</p>{/if}

  <div class="master-detail" class:has-detail={!!historyState.selectedId}>
    <div class="task-list">
      {#each visibleTasks as item (item.task_id)}
        <article class="task-row" class:selected={historyState.selectedId === item.task_id} aria-label={`${taskMethod(item.method)} ${taskStatus(item.status, item.cancel_requested)}`}>
          <button class="task-main" aria-label={`查看${taskMethod(item.method)}详情`} aria-expanded={historyState.selectedId === item.task_id} onclick={() => select(item)}>
            <span class="task-symbol" class:done={item.status === "done"} class:failed={item.status === "failed"}>
              {#if item.status === "done"}<CircleCheck size={19} />{:else if item.status === "failed"}<CircleX size={19} />{:else if item.status === "interrupted" || item.status === "cancelled"}<CirclePause size={19} />{:else}<Clock size={19} />{/if}
            </span>
            <span class="task-copy">
              <span class="task-heading">
                <span class="task-title">{kindTitle(item)}{taskMethod(item.method)}</span>
                <span
                  class="status-chip"
                  class:done={item.status === "done"}
                  class:failed={item.status === "failed"}
                  class:attention={item.status === "interrupted" || item.status === "running"}
                >{taskStatus(item.status, item.cancel_requested)}</span>
                {#if item.retry_request}<span class="model-chip">{item.retry_request.kind === "nowcast" ? "卫星" : String(item.retry_request.payload.model_source ?? "both") === "both" ? "GFS + EC" : String(item.retry_request.payload.model_source).toUpperCase()}</span>{/if}
              </span>
              {#if context(item)}<span class="context">{context(item)}</span>{/if}
              <span class="muted task-meta"><time datetime={item.created_at_utc} title={`UTC ${item.created_at_utc}`}>{localTime(item.created_at_utc)}</time>
                {#if item.status === "running" && item.progress.stage}<span>{item.progress.stage}</span>{/if}
                {#if item.status === "running" && item.progress.percent != null}<span>{item.progress.percent}%</span>{/if}
                {#if item.status === "interrupted"}<span>不会自动重跑</span>{/if}
              </span>
            </span>
          </button>
          <div class="actions">
            <details class="task-menu" name="history-task-actions">
              <summary title="任务操作" aria-label={`${kindTitle(item)}${taskMethod(item.method)}操作`}><Ellipsis size={17} /></summary>
              <div class="task-menu-items">
                {#if canRestoreResult(item)}<button disabled={!online || retryDisabled || !!restoring} onclick={(event) => { event.currentTarget.closest("details")!.open = false; select(item); restoreTarget = item.task_id; }}><Eye size={15} />查看该次结果</button>{/if}
                <button disabled={!online || !!historyState.forgetting} onclick={(event) => select(item, event)}><List size={15} />查看详情与事件</button>
                {#if item.retry_request}<button title="恢复参数后需重新检查数据" disabled={!online || retryDisabled || item.status === "running" || !!restoring || !!historyState.forgetting} onclick={(event) => { event.currentTarget.closest("details")!.open = false; void restore(item); }}><RotateCcw size={14} />恢复参数并重新检查数据</button>{/if}
                <button class="destructive" disabled title="远程服务未开放删除任务记录；请在 macOS 服务端操作"><Trash2 size={14} />删除记录</button>
              </div>
            </details>
          </div>
        </article>
      {:else}
        {#if online && historyState.loaded}
          <div class="empty-brand">
            <FireSkyMark size={52} />
            <strong>{historyState.tasks.length ? "没有符合筛选的任务" : "暂无任务记录"}</strong>
            <p class="muted">{historyState.tasks.length ? "当前筛选条件下没有记录，可切换回「全部」查看。" : "完成一次数据检查或预测后，任务记录会显示在这里。"}</p>
          </div>
        {/if}
      {/each}
      {#if historyState.hasMore}<button class="load-older" disabled={!online || historyState.loading} onclick={() => controller.refresh({ older: true })}><History size={14} />{historyState.loading ? "正在读取…" : "加载更早任务"}</button>{/if}
    </div>

    {#if historyState.selectedId}
      <aside class="events">
        <header>
          <div>
            <h3>{selected ? `${kindTitle(selected)}${taskMethod(selected.method)}` : "任务"}详情</h3>
            {#if selected && context(selected)}<p class="muted detail-sub">{context(selected)}</p>{/if}
          </div>
          <button class="icon-button" title="关闭任务事件" aria-label="关闭任务事件" onclick={() => controller.closeEvents()}><X size={15} /></button>
        </header>
        {#if selected}
          <dl class="detail-facts"><div><dt>状态</dt><dd>{taskStatus(selected.status, selected.cancel_requested)}</dd></div><div><dt>创建时间</dt><dd title={`UTC ${selected.created_at_utc}`}>{localTime(selected.created_at_utc)}</dd></div><div><dt>更新时间</dt><dd title={`UTC ${selected.updated_at_utc}`}>{localTime(selected.updated_at_utc)}</dd></div></dl>
          {#if selected.status === "running" && selected.progress.percent != null}<progress max="100" value={selected.progress.percent} aria-label="历史任务进度"></progress>{/if}
          {#if selected.cancel_requested}<p class="muted">已请求取消，等待任务停止</p>{/if}
          {#if canRestoreResult(selected)}<div class="result-actions"><button class="primary" disabled={!online || retryDisabled || !!restoring || historyState.resultLoading || !historyState.result} onclick={() => { restoreTarget = selected!.task_id; }}><Eye size={14} />{restoring ? "恢复中…" : "查看该次结果"}</button>{#each reports as report}<button disabled={!online} onclick={() => showReport(report.path)}><ExternalLink size={14} />完整{report.label}</button>{/each}</div>{/if}
          {#if canRestoreResult(selected)}
            <section class="result-detail" aria-label="历史预测结果">
              <h4>已发布结果</h4>
              {#if historyState.resultLoading}<p role="status" class="muted">正在读取结果快照…</p>
              {:else if historyState.resultError}<p role="alert" class="error">{historyState.resultError}</p><button disabled={!online} onclick={() => controller.loadResult()}><RefreshCw size={14} />重新读取结果</button>
              {:else if historyState.result}
                {#each resultSummaryRows as row}
                  <div class="history-model"><strong>{row.name}</strong>{#if row.available}<b>{row.score!.toFixed(3)} / 2.5</b><span>{row.level}</span><p>最佳 {row.best} · 窗口 {row.window}</p>{:else}<p class="error">{row.error || "暂无有效结果"}</p>{/if}</div>
                {/each}
              {/if}
            </section>
          {/if}
        {/if}
        <h4>任务事件</h4>
        {#if historyState.eventsLoading}<p role="status" class="muted">正在读取事件…</p>{/if}
        {#if historyState.eventsError}<p class="error" role="alert">{historyState.eventsError}</p>{/if}
        {#if historyState.truncated}<p class="muted">较早的事件已超出保留上限。</p>{/if}
        <ol>
          {#each historyState.events as event (event.seq)}
            <li><time datetime={event.at_utc}>{localTime(event.at_utc)}</time><strong>{eventTitle(event.event)}</strong><span class="muted">{eventDetail(event.data)}</span></li>
          {/each}
        </ol>
      </aside>
    {/if}
  </div>
</section>

<dialog bind:this={confirmDialog} class="confirm-dialog" aria-labelledby="forget-title" oncancel={(event) => { event.preventDefault(); if (!historyState.forgetting) forgetTarget = null; }}>
  <h2 id="forget-title">删除任务记录？</h2>
  <p>仅删除这份任务的状态与事件，不删除已发布结果、报告或天气数据。</p>
  <footer><button disabled={!!historyState.forgetting} onclick={() => { forgetTarget = null; }}>保留记录</button><button class="destructive" disabled={!online || !!historyState.forgetting} onclick={forget}><Trash2 size={15} />{historyState.forgetting ? "删除中…" : "删除记录"}</button></footer>
</dialog>

<dialog bind:this={restoreDialog} class="confirm-dialog" aria-labelledby="restore-title" oncancel={(event) => { event.preventDefault(); restoreTarget = null; }}>
  <h2 id="restore-title">查看该次结果？</h2>
  <p>工作台会切到该次已发布结果并回填其原始参数；当前未保存的输入会被替换。恢复结果不会重新检查数据。</p>
  {#if historyState.resultLoading}
    <p class="muted loading-inline" role="status"><LoaderCircle size={14} class="spinning" />正在加载结果快照…</p>
  {:else if historyState.resultError}
    <p class="error" role="alert">{historyState.resultError}</p>
  {/if}
  <footer><button onclick={() => { restoreTarget = null; }}>取消</button><button class="primary" disabled={!online || retryDisabled || !!restoring || historyState.resultLoading || !historyState.result || restoreTarget !== historyState.selectedId} onclick={restoreResult}><Eye size={15} />{historyState.resultLoading ? "读取中…" : "恢复并查看"}</button></footer>
</dialog>

<style>
  .history-section { display: flex; flex-direction: column; gap: 0; height: 100%; min-height: 0; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); }
  .history-bar { padding: 10px 20px; border-bottom: 1px solid var(--fs-border); background: var(--fs-toolbar); backdrop-filter: var(--fs-glass-filter); }
  .task-symbol { width: 22px; flex: 0 0 22px; color: var(--fs-warning); align-self: flex-start; padding-top: 1px; }
  .task-symbol.done { color: var(--fs-success); }
  .task-symbol.failed { color: var(--fs-error); }
  .task-copy { min-width: 0; flex: 1; display: flex; flex-direction: column; gap: 3px; }
  .model-chip { padding: 2px 6px; font-size: 10px; background: var(--fs-hover); border-radius: 6px; color: var(--fs-ink2); }
  .load-older { margin: 12px auto; }
  button.primary { background: var(--fs-accent-gradient); color: var(--fs-on-accent); border-color: transparent; }
  .history-bar, h2, .task-heading, .task-meta, .actions, button, footer, .bar-controls { display: flex; align-items: center; gap: 8px; }
  .history-bar { justify-content: space-between; flex-wrap: wrap; gap: 12px 16px; }
  h2 { font-size: 18px; margin: 0; font-weight: 700; }
  h2 :global(svg) { color: var(--fs-accent); }
  h3 { margin: 0; font-size: 13.5px; font-weight: 650; }
  p { line-height: 1.65; overflow-wrap: anywhere; margin: 3px 0; }
  .muted { color: var(--fs-ink2); }
  .summary, .task-meta, .detail-sub { font-size: 11px; }
  .filter-segments { display: flex; gap: 2px; padding: 3px; border-radius: 9px; background: var(--fs-segment); border: 1px solid var(--fs-border); }
  .filter-segments button { min-height: 28px; padding: 3px 11px; border: 0; border-radius: 6px; background: transparent; color: var(--fs-ink2); font-size: 11px; box-shadow: none; }
  .filter-segments button.active { background: var(--fs-control); color: var(--fs-ink); font-weight: 600; box-shadow: var(--fs-segment-shadow); }
  .banner { padding: 10px 14px; border-radius: 10px; background: var(--fs-chip-failed-bg); margin: 0; }
  .master-detail { display: grid; grid-template-columns: minmax(0, 1fr); gap: 0; flex: 1; min-height: 0; align-items: stretch; }
  .master-detail.has-detail { grid-template-columns: minmax(0, 1fr) 360px; }
  .task-list { min-height: 0; overflow-y: auto; }
  .events { min-height: 0; overflow-y: auto; padding: 18px; border-left: 1px solid var(--fs-content-border); background: var(--fs-content-surface); backdrop-filter: var(--fs-content-filter); }
  .task-row { display: flex; align-items: center; gap: 10px; padding: 12px 16px; border-radius: 0; border-bottom: 1px solid var(--fs-border); transition: background 0.15s; }
  .task-row:last-child { border-bottom: 0; }
  .task-row:hover { background: var(--fs-hover); }
  .task-row.selected { background: var(--fs-selection); }
  button.task-main { flex: 1 1 0; min-width: 0; padding: 0; gap: 12px; background: transparent; border: 0; text-align: left; justify-content: flex-start; }
  .task-heading, .task-meta { flex-wrap: wrap; }
  .task-title { padding: 0; min-height: 28px; background: transparent; border: 0; font-size: 12.5px; font-weight: 600; text-align: left; }
  .task-title:hover:enabled { color: var(--fs-accent); background: transparent; }
  .task-menu { position: relative; }
  .task-menu summary { display: grid; place-items: center; width: 32px; height: 32px; border-radius: 6px; cursor: pointer; list-style: none; }
  .task-menu summary::-webkit-details-marker { display: none; }
  .task-menu summary:hover, .task-menu[open] summary { background: var(--fs-hover); }
  .task-menu[open] { z-index: 3; }
  .task-menu-items { position: absolute; top: 34px; right: 0; width: 240px; max-width: 80vw; padding: 4px; background: var(--fs-surface-strong); border: 1px solid var(--fs-border); border-radius: 8px; box-shadow: var(--fs-shadow); }
  .task-menu-items button { justify-content: flex-start; width: 100%; border: 0; background: transparent; }
  .detail-facts { margin: 12px 0; padding: 12px; font-size: 11px; border-radius: 8px; background: var(--fs-grouped); }
  .detail-facts div { display: flex; justify-content: space-between; gap: 10px; padding: 4px 0; }
  .detail-facts dt { color: var(--fs-ink2); flex-shrink: 0; }
  .detail-facts dd { margin: 0; overflow-wrap: anywhere; text-align: right; font-variant-numeric: tabular-nums; }
  h4 { margin: 12px 0 8px; font-size: 12px; }
  .result-detail { border-top: 1px solid var(--fs-border); border-bottom: 1px solid var(--fs-border); padding-bottom: 12px; }
  .history-model { padding: 8px 0; font-size: 11px; }
  .history-model strong, .history-model b { margin-right: 8px; }
  .history-model b { font-variant-numeric: tabular-nums; }
  .history-model p { color: var(--fs-ink2); }
  .result-actions { display: flex; flex-wrap: wrap; gap: 6px; }
  .context { font-size: 11.5px; color: var(--fs-ink2); }
  .task-meta { gap: 6px 12px; }
  .status-chip { padding: 2px 8px; border-radius: 6px; font-size: 10.5px; font-weight: 600; border: 1px solid var(--fs-border); background: var(--fs-hover); color: var(--fs-ink2); }
  .status-chip.done { background: var(--fs-chip-done-bg); color: var(--fs-success); border-color: color-mix(in srgb, var(--fs-success) 30%, transparent); }
  .status-chip.failed { background: var(--fs-chip-failed-bg); color: var(--fs-error); border-color: color-mix(in srgb, var(--fs-error) 30%, transparent); }
  .status-chip.attention { background: var(--fs-chip-warn-bg); color: var(--fs-warning); border-color: color-mix(in srgb, var(--fs-warning) 30%, transparent); }
  .failed, .error, .destructive { color: var(--fs-error); }
  .confirm-dialog .destructive { background: var(--fs-error); color: #ffffff; border-color: transparent; }
  .loading-inline { display: flex; align-items: center; gap: 6px; font-size: 11px; }
  .actions { flex-shrink: 0; flex-wrap: wrap; }
  button { justify-content: center; min-height: 32px; padding: 5px 10px; color: var(--fs-ink); background: var(--fs-control); border: 1px solid var(--fs-control-border); border-radius: 8px; font: inherit; font-size: 11.5px; cursor: pointer; transition: background 0.15s; }
  button:hover:enabled { background: var(--fs-hover); }
  button:disabled { opacity: .5; cursor: default; }
  .icon-button { width: 32px; flex: 0 0 32px; padding: 0; }
  .empty-brand { display: flex; flex-direction: column; align-items: center; text-align: center; gap: 8px; padding: 36px 18px; }
  .empty-brand strong { font-size: 13.5px; margin-top: 4px; }
  .empty-brand p { font-size: 11.5px; max-width: 340px; }
  .events header { display: flex; align-items: flex-start; justify-content: space-between; gap: 10px; padding-bottom: 10px; border-bottom: 1px solid var(--fs-border); }
  ol { margin: 8px 0 0; padding: 0; list-style: none; max-height: 460px; overflow-y: auto; }
  li { display: flex; flex-wrap: wrap; gap: 4px 10px; padding: 8px 0; line-height: 1.55; border-bottom: 1px solid var(--fs-border); font-size: 11px; overflow-wrap: anywhere; }
  li:last-child { border-bottom: 0; }
  time { font-variant-numeric: tabular-nums; }
  .confirm-dialog { width: min(440px, calc(100% - 40px)); padding: 24px; color: var(--fs-ink); background: var(--fs-bg-strong); border: 1px solid var(--fs-control-border); border-radius: 16px; box-shadow: 0 16px 50px #0004; }
  .confirm-dialog::backdrop { background: #0006; backdrop-filter: blur(4px); }
  .confirm-dialog h2 { margin-bottom: 12px; font-size: 17px; }
  footer { justify-content: end; flex-wrap: wrap; margin-top: 18px; }
  @media (max-width: 960px) { .master-detail.has-detail { grid-template-columns: minmax(0, 1fr); overflow-y: auto; } .events { border-left: 0; border-top: 1px solid var(--fs-border); overflow: visible; } .task-list { overflow: visible; } }
  @media (pointer: coarse) { button { min-height: 44px; } .icon-button { width: 44px; flex-basis: 44px; } .task-menu summary { width: 44px; height: 44px; } }
</style>
