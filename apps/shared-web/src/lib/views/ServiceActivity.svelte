<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { RefreshCw, Bell, RefreshCcw, Mountain } from "@lucide/svelte";
  import { rpcRequest } from "../ipc";
  import { record, numeric, type RecordValue } from "../forecast-display";
  import { displayTime } from "../web-report-display";
  let { online, generation }: { online: boolean; generation: number } = $props();
  type Status = { value: RecordValue | null; error: string };
  const empty = (): Status => ({ value: null, error: "" });
  let sync = $state<Status>(empty()), alerts = $state<Status>(empty()), terrain = $state<Status>(empty());
  let loading = $state(false);
  let revision = 0, alive = true;
  const settings = $derived(record(sync.value?.settings));
  const sources = $derived(record(record(sync.value?.state).sources));
  const recent = $derived(Array.isArray(alerts.value?.recent_alerts) ? alerts.value.recent_alerts.map(record) : []);
  const spots = $derived(Array.isArray(alerts.value?.spots) ? alerts.value.spots.map(record) : []);
  async function refresh() {
    if (!online || loading) return;
    const current = ++revision;
    loading = true;
    const read = async (method: string): Promise<Status> => {
      try { return { value: record(await rpcRequest(method)), error: "" }; }
      catch { return { value: null, error: "状态读取失败，可重新检查。" }; }
    };
    const result = await Promise.all([read("data_sync_settings"), read("alert_settings"), read("terrain_inventory")]);
    if (!alive || current !== revision) return;
    [sync, alerts, terrain] = result;
    loading = false;
  }
  $effect(() => {
    void generation;
    const connected = online;
    ++revision; loading = false; sync = empty(); alerts = empty(); terrain = empty();
    if (connected) untrack(() => { void refresh(); });
  });
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  function stopPolling() {
    if (pollTimer !== null) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
  }
  $effect(() => {
    const anyActive = online && ["gfs", "ec", "cams"].some((id) => record(sources[id]).in_progress === true);
    if (!anyActive) {
      stopPolling();
      return;
    }
    if (pollTimer === null) {
      pollTimer = setInterval(() => {
        if (alive && online && !loading) void refresh();
      }, 3000);
    }
    return () => stopPolling();
  });
  onDestroy(() => { alive = false; ++revision; stopPolling(); });
  const browserZone = Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  const text = (value: unknown) => typeof value === "string" && value ? value : "--";
  function sourceState(row: RecordValue) {
    if (row.in_progress === true) {
      const live = record(row.live_progress);
      const pct = numeric(live.percent);
      return pct != null && pct > 0 ? `同步中 ${Math.round(pct)}%` : "同步中";
    }
    if (row.suspended === true) return "退避等待";
    const status = record(row.last_result).status;
    return ({ synced: "已同步", current: "已是最新", failed: "失败", cancelled: "已取消", skipped: "已跳过" } as Record<string, string>)[String(status)] ?? "尚无记录";
  }
  function liveMessage(row: RecordValue): string {
    if (row.in_progress !== true) return "";
    const msg = record(row.live_progress).message;
    return typeof msg === "string" ? msg : "";
  }
</script>

<div class="service-activity">
  <header><h2>服务状态</h2><button class="icon-button" title="刷新服务状态" aria-label="刷新服务状态" disabled={!online || loading} onclick={refresh}><RefreshCw size={15} class={loading ? "spinning" : ""} /></button></header>
  {#if !online}<p role="status">连接服务后查看同步、预警和地形状态。</p>{/if}
  <section aria-label="后台数据同步">
    <h3><RefreshCcw size={15} />后台数据同步 <span class:enabled={settings.enabled === true}>{sync.value ? settings.enabled === true ? "已启用" : "未启用" : loading ? "读取中" : "未读取"}</span></h3>
    {#if sync.error}<p role="alert" class="error">{sync.error}</p>{/if}
    {#if sync.value}
      <dl><div><dt>检查间隔</dt><dd>{numeric(settings.interval_minutes) ?? "--"} 分钟</dd></div><div><dt>锚定区域</dt><dd>{text(settings.anchor_region)}</dd></div><div><dt>预报时效</dt><dd>{numeric(settings.lead_horizon_hours) ?? "--"} 小时</dd></div></dl>
      <div class="source-list">{#each ["gfs", "ec", "cams"] as id}
        {@const row = record(sources[id])}
        {@const live = liveMessage(row)}
        <div><strong>{id === "cams" && settings.aerosol_source === "geos-fp" ? "GEOS-FP" : id.toUpperCase()}</strong><span>{sourceState(row)}</span><time>{text(row.last_cycle)}</time>{#if live}<small class="live-msg">{live}</small>{/if}{#if row.suspended}<small title={`UTC ${String(row.next_retry_at_utc ?? "")}`}>下次重试 {displayTime(row.next_retry_at_utc, browserZone, true)}</small>{/if}</div>
      {/each}</div>
    {/if}
  </section>
  <section aria-label="火烧云预警">
    <h3><Bell size={15} />火烧云预警 <span class:enabled={alerts.value?.enabled === true}>{alerts.value ? alerts.value.enabled === true ? "已启用" : "未启用" : loading ? "读取中" : "未读取"}</span></h3>
    {#if alerts.error}<p role="alert" class="error">{alerts.error}</p>{/if}
    {#if alerts.value}
      <dl><div><dt>质量阈值</dt><dd>{numeric(alerts.value.threshold)?.toFixed(2) ?? "--"} / 2.5</dd></div><div><dt>监测地点</dt><dd>{spots.length}</dd></div><div><dt>推送通道</dt><dd>{alerts.value.webhook_configured === true ? "已配置" : "未配置"}</dd></div></dl>
      {#if spots.length}<p>{spots.map((spot) => text(spot.name)).join("、")}</p>{/if}
      {#each recent.slice(0, 5) as alert}<article><strong>{text(alert.title)}</strong><p>{text(alert.body)}</p><time title={`UTC ${String(alert.triggered_at_utc ?? "")}`}>{displayTime(alert.triggered_at_utc, browserZone, true)}</time></article>{:else}<p>暂无预警记录</p>{/each}
    {/if}
  </section>
  <section aria-label="地形库存">
    <h3><Mountain size={15} />地形库存</h3>
    {#if terrain.error}<p role="alert" class="error">{terrain.error}</p>{/if}
    {#if terrain.value}<dl><div><dt>已缓存瓦片</dt><dd>{numeric(terrain.value.tile_count) ?? (Array.isArray(terrain.value.tiles) ? terrain.value.tiles.length : "--")}</dd></div><div><dt>来源</dt><dd>SRTM</dd></div></dl>{/if}
  </section>
  <p class="footnote">服务端同步、预警及地形配置在桌面端管理；此处显示当前状态。</p>
</div>

<style>
  .service-activity {
    padding: 16px 18px;
    border: 1px solid var(--fs-border);
    border-radius: var(--fs-radius-card, 16px);
    background: var(--fs-content-surface);
    backdrop-filter: var(--fs-content-filter);
    -webkit-backdrop-filter: var(--fs-content-filter);
    box-shadow: inset 0 1px 0 var(--fs-content-highlight), var(--fs-content-shadow);
  }
  header, h3 { display: flex; align-items: center; gap: 8px; }
  header { justify-content: space-between; }
  h2 { font-size: 14px; margin: 0; } h3 { font-size: 12px; margin: 0 0 12px; }
  h3 span { margin-left: auto; font-size: 10px; font-weight: 500; color: var(--fs-ink2); }
  h3 span.enabled { color: var(--fs-success); }
  section { padding: 16px 0; border-bottom: 1px solid var(--fs-border); }
  dl { display: grid; grid-template-columns: repeat(3,minmax(0,1fr)); gap: 12px; margin: 0; }
  dl div { min-width: 0; } dt, p, time, small { font-size: 11px; color: var(--fs-ink2); line-height: 1.65; overflow-wrap: anywhere; }
  dd { margin: 4px 0 0; font-size: 12px; font-variant-numeric: tabular-nums; overflow-wrap: anywhere; }
  .source-list { margin-top: 14px; } .source-list > div { display: grid; grid-template-columns: 80px 85px minmax(0,1fr); align-items: center; gap: 8px; padding: 8px 0; border-top: 1px solid var(--fs-border); font-size: 11px; }
  .source-list small { grid-column: 2/-1; } article { padding: 10px 0; } article strong { font-size: 12px; } article p { margin: 5px 0; }
  .icon-button { display: inline-flex; align-items: center; justify-content: center; width: 32px; height: 32px; padding: 0; border: 1px solid var(--fs-border); border-radius: 6px; background: var(--fs-control); color: var(--fs-ink2); cursor: pointer; }
  .error { color: var(--fs-error); } .footnote { margin: 14px 0 0; }
  :global(.service-activity .spinning) { animation: spin 1s linear infinite; } @keyframes spin { to { transform: rotate(360deg); } }
  @media(max-width: 520px) { dl { grid-template-columns: 1fr 1fr; } .source-list > div { grid-template-columns: 65px minmax(0,1fr); } .source-list time { grid-column: 1/-1; } }
</style>
