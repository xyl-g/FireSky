<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { HardDrive, RefreshCw, Folder, Trash2, Mountain, Archive, MapPin, Map, FileText, Satellite, Layers, Globe, Copy, Check } from "@lucide/svelte";
  import { rpcRequest } from "../ipc";
  import { formatMB, sourceTitle, type InventoryDataset } from "../data-display";
  import { record, numeric } from "../forecast-display";
  import type { ObservationSpot } from "../workbench-types";
  import FireSkyMark from "./FireSkyMark.svelte";
  let { online, generation, workspace = "", spot, visible = true, onSettings = () => {} }: {
    online: boolean; generation: number; workspace?: string; spot: ObservationSpot; visible?: boolean; onSettings?: () => void;
  } = $props();
  let inventory = $state<InventoryDataset[]>([]);
  let categories = $state<Record<string, unknown>[]>([]);
  let terrain = $state<Record<string, unknown> | null>(null);
  let loading = $state(false), terrainLoading = $state(false), loaded = $state(false);
  let error = $state(""), terrainError = $state(""), terrainRegion = $state("中国");
  let copiedPath = $state(false);
  let revision = 0, terrainRevision = 0;
  let alive = false, identity = "";
  let terrainLocation = "";
  const fileActionsUnavailable = "远程服务未开放文件管理；请在 macOS 服务端操作";
  async function copyWorkspace() {
    if (!workspace) return;
    try {
      await navigator.clipboard.writeText(workspace);
      copiedPath = true;
      setTimeout(() => { if (alive) copiedPath = false; }, 2200);
    } catch { /* Optional clipboard permission. */ }
  }
  const categoryTitles: Record<string, [string, string]> = {
    "point-forecasts": ["单点预测结果缓存", "按地点与起报周期复用单点计算结果"],
    "regional-forecasts": ["区域预测结果缓存", "按区域范围、模式与周期复用计算结果"],
    "map-frames": ["地图渲染帧缓存", "地图与剖面可视化中间帧"],
    reports: ["历史报告产物", "已归档预测报告与快照"],
    satellite: ["卫星实况帧（Himawari HSD）", "葵花卫星多波段观测帧"],
    srtm: ["SRTM 地形瓦片", "离线高程与地形遮挡计算瓦片"],
  };
  const categoryIcons = { "point-forecasts": MapPin, "regional-forecasts": Map, "map-frames": Layers, reports: FileText, satellite: Satellite, srtm: Mountain };
  const terrainSubtitle = $derived(terrain?.coverage_ok === false ? "当前纬度不在 SRTM 覆盖范围（-56 ≤ 纬度 < 60）。" : terrain && terrain.tile ? `目标 ${spot.name} · 瓦片 ${String(record(terrain.tile).name ?? "--")} · ${record(terrain.tile).exists === true ? "已有本地瓦片" : "未下载"}` : terrainLoading ? "正在读取地形状态…" : "显示本地已有地形瓦片。");
  async function loadInventory() {
    if (!online || loading) return;
    const token = ++revision;
    loading = true; error = "";
    try {
      const result = await rpcRequest<Record<string, unknown>>("inventory");
      if (!alive || token !== revision) return;
      inventory = Array.isArray(result.datasets) ? result.datasets as InventoryDataset[] : [];
      const rows = Array.isArray(result.categories) ? result.categories : record(result.categories).categories;
      categories = Array.isArray(rows) ? rows.map(record) : [];
      loaded = true;
    } catch (cause) { if (alive && token === revision) error = cause instanceof Error ? cause.message : String(cause); }
    finally { if (alive && token === revision) loading = false; }
  }
  async function loadTerrain() {
    if (!online || terrainLoading) return;
    const token = ++terrainRevision;
    terrainLoading = true; terrainError = "";
    try {
      const result = await rpcRequest<Record<string, unknown>>("terrain_inventory", { lat: spot.lat, lon: spot.lon });
      if (alive && token === terrainRevision) terrain = result;
    } catch (cause) { if (alive && token === terrainRevision) terrainError = cause instanceof Error ? cause.message : String(cause); }
    finally { if (alive && token === terrainRevision) terrainLoading = false; }
  }
  export function refresh() { void loadInventory(); void loadTerrain(); }
  $effect(() => {
    const key = String(generation) + ":" + online;
    if (key === identity) return;
    identity = key; ++revision; ++terrainRevision;
    inventory = []; categories = []; terrain = null; loading = false; terrainLoading = false; loaded = false; error = ""; terrainError = "";
    if (alive && online && visible) refresh();
  });
  $effect(() => { if (alive && online && visible && !loaded && !loading && !error) void loadInventory(); });
  $effect(() => {
    const key = `${generation}:${spot.lat},${spot.lon}`;
    if (!online || !visible || key === terrainLocation) return;
    terrainLocation = key;
    untrack(() => { ++terrainRevision; terrainLoading = false; terrain = null; if (alive) void loadTerrain(); });
  });
  onMount(() => { alive = true; refresh(); return () => { alive = false; ++revision; ++terrainRevision; }; });
</script>
<div class="data-view">
  <header class="data-header">
    <div class="directory">
      <div class="dir-row">
        <p class="dir-path" title={workspace}>{workspace || "数据目录未设置"}</p>
        {#if workspace}<button type="button" class="icon-button" title="复制工作区路径" aria-label="复制工作区路径" onclick={copyWorkspace}>{#if copiedPath}<Check size={13} />{:else}<Copy size={13} />{/if}</button>{/if}
      </div>
      <small>已统计占用仅覆盖模式数据（GFS / EC / CAMS）；地形与卫星以目录为准。</small>
    </div>
    <div class="header-actions"><button onclick={onSettings}><RefreshCw size={13} />同步设置</button><button class="icon-button" title="刷新本地清单" aria-label="刷新本地清单" disabled={!online || loading} onclick={refresh}><RefreshCw size={15} class={loading ? "spinning" : ""} /></button><button class="icon-button" title="浏览器无法打开服务端目录" aria-label="打开数据目录" disabled><Folder size={15} /></button></div>
  </header>
  <p class="readonly-banner" role="note">远程只读模式：当前浏览器仅展示服务端库存；目录打开、地形下载与清理操作请在桌面端执行。</p>
  {#if !online}<p class="notice" role="status">引擎未连接，连接后可读取清单。</p>{/if}
  <section class="terrain native-glass" aria-label="地形 SRTM">
    <div class="section-header"><Mountain size={23} /><div class="section-title"><h2>地形 SRTM</h2><p>{terrainSubtitle}</p></div>
      <div class="terrain-actions"><select aria-label="下载区域" bind:value={terrainRegion} disabled title={fileActionsUnavailable}>{#each ["中国", "东亚", "欧洲", "北美", "全球"] as name}<option>{name}</option>{/each}</select><button disabled title={fileActionsUnavailable}><Globe size={14} />下载区域地形</button><button class="plain" disabled title={fileActionsUnavailable}>仅当前地点</button><button class="icon-button" disabled={!online || terrainLoading} title="刷新地形状态" aria-label="刷新地形状态" onclick={loadTerrain}><RefreshCw size={14} class={terrainLoading ? "spinning" : ""} /></button></div>
    </div>
    {#if terrainError}<p class="error" role="alert">{terrainError}</p>{/if}
    {#if terrain}<p class="muted">{Array.isArray(terrain.tiles) && terrain.tiles.length && terrain.tiles.length <= 8 ? "本地瓦片：" + terrain.tiles.map((item) => String(record(item).name ?? "")).join("、") : "本地已有 " + (numeric(terrain.tile_count) ?? 0) + " 块瓦片。"}</p>{/if}
  </section>
  {#if error}<p class="error" role="alert">清单读取失败：{error}</p>{/if}
  <div class="inventory-list" aria-label="本地资料库">
    {#each inventory as dataset (dataset.source)}
      <section class="dataset native-glass" aria-label={sourceTitle(dataset.source) + " 库存"}>
        <div class="section-header"><HardDrive size={23} /><h2>{sourceTitle(dataset.source)}</h2><span class="spacer"></span><span class="number">{dataset.total_file_count} 个文件</span><span class="muted number">{formatMB(dataset.total_storage_mb)}</span><button class="icon-button" title="浏览器无法打开服务端目录" aria-label={"打开 " + sourceTitle(dataset.source) + " 目录"} disabled><Folder size={14} /></button><button class="icon-button" title={fileActionsUnavailable} aria-label={"清空该数据源：" + sourceTitle(dataset.source)} disabled><Trash2 size={14} /></button></div>
        <details><summary>{Object.keys(dataset.cycles).length} 个周期</summary>
          {#each Object.entries(dataset.cycles).sort(([a], [b]) => b.localeCompare(a)) as [key, cycle] (key)}
            <div class="cycle-row"><span class="number" title={cycle.label ?? key}>{key}</span><span class="spacer"></span><span class="muted number">{cycle.files} 个文件</span><button class="icon-button" title={fileActionsUnavailable} aria-label={"删除该周期：" + sourceTitle(dataset.source) + " " + key} disabled><Trash2 size={13} /></button></div>
          {:else}<p class="muted">暂无已索引周期</p>{/each}
        </details>
      </section>
    {:else}
      <div class="empty-brand"><FireSkyMark size={64} /><strong>{loading ? "正在读取本地资料库" : loaded ? "本地缓存为空" : "清单未读取"}</strong><p>完成一次预测或在设置中配置数据源后，这里会显示库存。</p></div>
    {/each}
  </div>
  {#if categories.length}
    <section class="auxiliary native-glass" aria-label="预测结果与附加缓存">
      <div class="section-header"><Archive size={21} /><div><h2>预测结果与附加缓存</h2><p>计算过程中的中间产物会在计算结束后立即自动删除，磁盘仅保留最终结果与原始气象、地形数据。</p></div></div>
      {#each categories as item}
        {@const key = String(item.category ?? "")}
        {@const Icon = categoryIcons[key as keyof typeof categoryIcons] ?? Folder}
        <div class="category-row"><Icon size={17} /><div><strong>{categoryTitles[key]?.[0] ?? key}</strong><small>{categoryTitles[key]?.[1] ?? ""}</small></div><span class="spacer"></span><span class="muted number">{numeric(item.file_count) ?? 0} 个文件</span><span class="number">{formatMB((numeric(item.bytes) ?? 0) / 1048576)}</span><button class="icon-button" disabled title="浏览器无法打开服务端目录" aria-label={"打开" + (categoryTitles[key]?.[0] ?? key) + "目录"}><Folder size={14} /></button></div>
      {/each}
    </section>
  {/if}
</div>
<style>
  .data-view { padding: 20px; display: flex; flex-direction: column; gap: 16px; min-width: 0; }
  .data-header, .header-actions, .section-header, .terrain-actions, .cycle-row, .category-row, .dir-row { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .directory { flex: 1; min-width: 0; }
  .dir-path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; direction: rtl; text-align: left; font-family: ui-monospace, SFMono-Regular, Consolas, monospace; font-size: 11px; }
  .directory small { font-size: 10px; }
  .readonly-banner { padding: 9px 12px; border-radius: 10px; border: 1px solid var(--fs-border); background: var(--fs-grouped, var(--fs-hover)); color: var(--fs-ink2); font-size: 11px; }
  p, small { margin: 0; color: var(--fs-ink2); line-height: 1.6; overflow-wrap: anywhere; }
  h2 { font-size: 13px; font-weight: 600; margin: 0; }
  .section-header > :global(svg) { color: var(--fs-ink2); flex-shrink: 0; }
  .section-title { margin-right: auto; }
  .native-glass { padding: 16px; border: 1px solid var(--fs-content-border); border-radius: var(--fs-radius-card, 16px); background: var(--fs-content-surface); backdrop-filter: var(--fs-content-filter); -webkit-backdrop-filter: var(--fs-content-filter); box-shadow: inset 0 1px 0 var(--fs-content-highlight), var(--fs-content-shadow); }
  .terrain { padding: 18px; }
  .terrain-actions { flex-wrap: wrap; justify-content: flex-end; }
  .inventory-list { display: flex; flex-direction: column; gap: 16px; }
  .spacer { flex: 1; }
  .muted { color: var(--fs-ink2); }
  .number { font-variant-numeric: tabular-nums; }
  button, select { display: inline-flex; align-items: center; justify-content: center; gap: 6px; min-height: 28px; padding: 4px 9px; border: 1px solid var(--fs-control-border); border-radius: 6px; background: var(--fs-control); color: var(--fs-ink); font: inherit; font-size: 11px; cursor: pointer; }
  button:hover:enabled { background: var(--fs-hover); }
  button:disabled, select:disabled { opacity: .45; cursor: default; }
  .icon-button { width: 28px; flex: 0 0 28px; padding: 0; background: transparent; border-color: transparent; }
  .plain { border-color: transparent; background: transparent; }
  details { margin-top: 12px; }
  summary { color: var(--fs-ink2); cursor: pointer; font-size: 11px; }
  .cycle-row { padding: 5px 0; font-size: 12px; }
  .category-row { padding: 10px 0; border-top: 1px solid var(--fs-border); font-size: 11px; }
  .category-row div { min-width: 0; }
  .category-row small { display: block; font-size: 10px; }
  .category-row > :global(svg) { color: var(--fs-ink2); flex-shrink: 0; }
  .auxiliary .section-header { padding-bottom: 12px; align-items: flex-start; }
  .auxiliary .section-header p { font-size: 11px; margin-top: 4px; }
  .error { color: var(--fs-error); }
  .notice { color: var(--fs-warning); }
  .empty-brand { display: flex; flex-direction: column; align-items: center; gap: 10px; padding: 24px; text-align: center; }
  .empty-brand p { max-width: 340px; }
  :global(.spinning) { animation: spin 1.5s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (max-width: 1100px) { .terrain .section-header { flex-wrap: wrap; } .terrain-actions { width: 100%; justify-content: flex-start; } }
  @media (max-width: 700px) { .data-view { padding: 16px; gap: 16px; } .data-header { flex-wrap: wrap; } .directory { flex-basis: 100%; } .category-row { flex-wrap: wrap; } .section-header { gap: 7px; } }
  @media (pointer: coarse) { button, select { min-height: 44px; } .icon-button { width: 44px; flex-basis: 44px; } }
</style>
