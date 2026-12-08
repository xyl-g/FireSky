<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { Search, LocateFixed, Star, Maximize2, SlidersHorizontal, RotateCcw, Download, Square, SquareDashed, Play, MapPin, Map, ChevronDown, CalendarDays, RefreshCw, ExternalLink, X, LoaderCircle, CircleCheck, CircleAlert, Database, Copy, Check } from "@lucide/svelte";
  import MapView from "./MapView.svelte";
  import ForecastResults from "./ForecastResults.svelte";
  import ForecastWelcome from "./ForecastWelcome.svelte";
  import RegionalResults from "./RegionalResults.svelte";
  import { ForecastSessionController, isHistoricalLocalOnly, isUpdateAvailable, requiresCycleAgeConfirmation, type ForecastSessionState, type PublishedForecast } from "../forecast-session";
  import { onEngineProgress, openReport, rpcRequest, rpcStart } from "../ipc";
  import { localDate, sourceTitle } from "../data-display";
  import { numeric } from "../forecast-display";
  import { displayTime, reportPaths } from "../web-report-display";
  import type { ForecastKind, MapOptions, ObservationSpot } from "../workbench-types";
  import { parseRestoredRequest, restoredRequest } from "../workbench-restore";
  import { validCustomRegionBounds } from "../map-region";
  import { metadataSourceTitle, withElevationSource, type ElevationSource } from "../settings-state";
  import { selectionKeydown } from "../selection-keyboard";

  let { kind, online, generation, regions = [], ecSource, aerosolSource = "cams", elevationSource = "auto", mapOptions, spot = $bindable(), onOpenMap, onOpenSettings = () => {}, onBusy = () => {}, onSwitchKind }: {
    kind: ForecastKind; online: boolean; generation: number; regions?: Array<Record<string, unknown>>;
    ecSource: string; aerosolSource?: string; elevationSource?: ElevationSource; mapOptions: MapOptions; spot: ObservationSpot; onOpenMap: () => void; onOpenSettings?: () => void; onBusy?: (busy: boolean, message?: string, percent?: number) => void; onSwitchKind?: (next: ForecastKind) => void;
  } = $props();
  const controller = new ForecastSessionController({ start: rpcStart, request: rpcRequest }, (next) => { session = next; });
  let session = $state<ForecastSessionState>(controller.state);
  let query = $state("");
  let locationTab = $state("地图");
  let dateTab = $state("今天");
  let calendarClock = $state(Date.now());
  let targetDate = $state(localDate());
  let phenomenon = $state("dusk");
  let regionalModel = $state("gfs");
  let editCoordinates = $state(false);
  let locationBusy = $state(false);
  let locating = $state(false);
  let localError = $state("");
  let favorites = $state<ObservationSpot[]>([]);
  let selectedRegions = $state(["east-asia"]);
  let defaultRegions = $state(["east-asia"]);
  let customRegion = $state(false);
  let showBounds = $state(false);
  let drawing = $state(false);
  let west = $state(119.5), east = $state(120.5), south = $state(29.75), north = $state(30.75);
  let preflightOpen = $state(false);
  let cycleAgeConfirmed = $state(false);
  let autoStart = $state(false);
  let autoStartNotice = $state("");
  let copiedError = $state(false);
  let preflight: HTMLDialogElement;
  let regionMenu = $state<HTMLDetailsElement>();
  let searchInput = $state<HTMLInputElement>();
  let openingReport = $state(false);
  let alive = false;
  let locationRevision = 0;
  let previousSnapshot = "";
  let previousKind: ForecastKind | "" = "";
  let previousOnline: boolean | null = null;
  let previousGeneration = -1;
  const busy = $derived(["checking", "preparing", "forecasting", "cancelling"].includes(session.phase));
  const hasConfirmedUpdates = $derived(session.report?.datasets.some(isUpdateAvailable) === true);
  const regionOptions = $derived(regions.filter((item) => typeof item.code === "string" && typeof item.label === "string"));
  const regionTitle = $derived([...regionOptions.filter((item) => selectedRegions.includes(String(item.code))).map((item) => String(item.label)), ...(customRegion ? ["自定义范围"] : [])].join("、"));
  const regionMenuTitle = $derived.by(() => {
    const labels = regionOptions.filter((item) => selectedRegions.includes(String(item.code))).map((item) => String(item.label));
    const count = labels.length + (customRegion ? 1 : 0);
    return labels.length ? labels[0] + (count > 1 ? `+${count - 1}` : "") : customRegion ? "自定义范围" : "预测区域";
  });
  function saveDefaultRegions() {
    try { localStorage.setItem("firesky.defaultRegions", JSON.stringify(selectedRegions)); defaultRegions = [...selectedRegions]; }
    catch { localError = "浏览器未允许保存默认区域。"; }
  }
  const progress = $derived(Math.max(0, Math.min(100, session.progress?.percent ?? 0)));
  function todayDateForZone() {
    const parts = new Intl.DateTimeFormat("en", { timeZone: validTimezone() ? spot.timezone_name : "Asia/Shanghai", year: "numeric", month: "2-digit", day: "2-digit" }).formatToParts(new Date(calendarClock));
    const part = (name: string) => parts.find((item) => item.type === name)!.value;
    return `${part("year")}-${part("month")}-${part("day")}`;
  }
  const effectiveTargetDate = $derived(kind === "nowcast" ? todayDateForZone() : targetDate);
  const payload = $derived({
    name: spot.name, lat: spot.lat, lon: spot.lon, elevation_m: spot.elevation_m, timezone_name: spot.timezone_name,
    target_date: effectiveTargetDate, phenomenon, model_source: "both", workers: 1, forecast_mode: "model",
    satellite_source: "off", ecmwf_source: ecSource, aerosol_source: aerosolSource,
    ...(kind === "regional" ? { model_source: regionalModel, regions: [...selectedRegions].sort().concat(customRegion ? ["custom"] : []), custom_bounds: { west, east, south, north }, custom_timezone_name: spot.timezone_name, spacing_deg: .25 } : {}),
  });
  const published = $derived(session.published[kind] ?? null);
  const cycleAgeConfirmationRequired = $derived(requiresCycleAgeConfirmation(session.report));
  const cycleAgeRows = $derived(session.report?.datasets.filter((row) =>
    row.ready && !isHistoricalLocalOnly(row)
      && (row.verified !== true || row.is_latest !== true)) ?? []);
  const cycleAgeConfirmationText = $derived(
    cycleAgeRows.some((row) => row.verified === true && row.is_latest === false)
      ? "已有数据源确认存在更新周期；我了解当前周期较旧，仍使用本次可用数据。"
      : "最新发布尚未核验；当前周期可能不是最新，我了解后仍继续。",
  );
  const result = $derived(published?.result ?? null);
  const resultIsStale = $derived(!!published && (
    JSON.stringify(parseRestoredRequest(kind, published.requestSnapshot.payload)) !== JSON.stringify(parseRestoredRequest(kind, payload))
    || (published.requestSnapshot.payload.ecmwf_source ?? "ecmwf") !== ecSource
    || (published.requestSnapshot.payload.aerosol_source ?? "cams") !== aerosolSource
  ));
  const resultPayload = $derived(published?.requestSnapshot.payload ?? payload);
  const resultSpot = $derived<ObservationSpot>(published ? {
    name: String(resultPayload.name ?? ""), lat: numeric(resultPayload.lat) ?? 0, lon: numeric(resultPayload.lon) ?? 0,
    elevation_m: numeric(resultPayload.elevation_m) ?? 0, timezone_name: String(resultPayload.timezone_name ?? "UTC"), metadataReady: true,
  } : spot);
  const resultDate = $derived(String(resultPayload.target_date ?? ""));
  const resultPhenomenon = $derived(String(resultPayload.phenomenon ?? "dusk"));
  const spotSourceTitle = $derived(metadataSourceTitle(spot.metadataSource));
  // 共享 Web 无桌面宿主打开器限制：报告固定以 HTTP 链接呈现（browser 报告路径）。
  const reports = $derived(reportPaths(result, true));
  const status = $derived(session.phase === "checking" ? "正在检查本地数据" : session.phase === "preparing" ? "正在准备数据"
    : session.phase === "forecasting" ? kind === "nowcast" ? "正在分析实况" : "正在预测"
    : session.phase === "cancelling" ? "正在取消，等待当前阶段结束"
    : session.report ? session.report.ready ? "本次数据已下载" : "本次数据有缺失"
    : result ? "预测完成" : "");
  const preflightMessage = $derived.by(() => {
    if (session.phase === "cancelling") return status;
    if (busy) return session.progress?.message || status;
    if (session.error) return "数据准备未完成";
    const report = session.report;
    if (!report) return status;
    if (!report.ready && historicalCacheMissing()) return "历史缓存不完整，无法预测";
    const title = (row: NonNullable<ForecastSessionState["report"]>["datasets"][number]) =>
      sourceTitle(row.source === "cams" && row.aerosol_source === "geos-fp" ? "geos-fp" : row.source);
    const missing = report.datasets.filter((row) => row.ready !== true).map(title);
    const updates = report.datasets.filter(isUpdateAvailable).map(title);
    if (!report.ready) {
      const required = missing.length ? `需下载 ${missing.join("、")}` : status;
      return updates.length ? `${required} · 可更新 ${updates.join("、")}` : required;
    }
    if (updates.length) return `数据已齐，可更新 ${updates.join("、")}`;
    return kind === "nowcast" ? "数据已齐，可开始分析" : "数据已齐，可开始预测";
  });
  const preflightStep = $derived(session.phase === "checking" || !session.report ? 0 : session.report.ready ? 2 : 1);

  function chooseDate(value: string) {
    dateTab = value;
    if (value === "自定义") return;
    const parts = new Intl.DateTimeFormat("en", { timeZone: validTimezone() ? spot.timezone_name : "Asia/Shanghai", year: "numeric", month: "2-digit", day: "2-digit" }).formatToParts(new Date());
    const part = (name: string) => parts.find((item) => item.type === name)!.value;
    const day = new Date(`${part("year")}-${part("month")}-${part("day")}T12:00:00Z`);
    day.setUTCDate(day.getUTCDate() + (value === "明天" ? 1 : 0));
    targetDate = day.toISOString().slice(0, 10);
  }
  $effect(() => {
    const zone = spot.timezone_name, selected = dateTab, clock = calendarClock;
    void [zone, clock];
    if (selected !== "自定义" && !untrack(() => busy)) untrack(() => chooseDate(selected));
  });
  function validTimezone() {
    try { new Intl.DateTimeFormat("en", { timeZone: spot.timezone_name }); return true; } catch { return false; }
  }
  function invalidateLocation() { spot = { ...spot, metadataReady: false, metadataSource: undefined }; ++locationRevision; locationBusy = false; locating = false; }
  function editNumber(field: "lat" | "lon" | "elevation_m", raw: string) {
    invalidateLocation();
    if (raw.trim() && Number.isFinite(Number(raw))) spot = { ...spot, [field]: Number(raw) };
  }
  async function findLocation() {
    if (!online || busy || !query.trim()) return;
    const revision = ++locationRevision;
    const input = query.trim();
    locationBusy = true; localError = "";
    try {
      const point = await rpcRequest<Record<string, unknown>>("search", withElevationSource({ query: input }, elevationSource));
      if (!alive || revision !== locationRevision || input !== query.trim()) return;
      applyLocation(point);
    } catch (error) { if (alive && revision === locationRevision) localError = error instanceof Error ? error.message : String(error); }
    finally { if (alive && revision === locationRevision) locationBusy = false; }
  }
  function applyLocation(point: Record<string, unknown>) {
    const lat = numeric(point.lat), lon = numeric(point.lon), elevation = numeric(point.elevation_m);
    if (lat === null || lon === null || Math.abs(lat) > 90 || Math.abs(lon) > 180) throw new Error("位置坐标无效。");
    spot = { name: typeof point.name === "string" ? point.name : spot.name, lat, lon,
      elevation_m: elevation ?? -1, timezone_name: typeof point.timezone_name === "string" ? point.timezone_name : spot.timezone_name,
      metadataReady: elevation !== null && elevation !== -1 && typeof point.timezone_name === "string",
      metadataSource: typeof point.source === "string" ? point.source : undefined };
  }
  async function metadata() {
    if (!online || busy || !Number.isFinite(spot.lat) || !Number.isFinite(spot.lon) || Math.abs(spot.lat) > 90 || Math.abs(spot.lon) > 180) {
      localError = "请检查经纬度和引擎连接。"; return;
    }
    const revision = ++locationRevision, lat = spot.lat, lon = spot.lon;
    locationBusy = true; localError = "";
    try {
      const point = await rpcRequest<Record<string, unknown>>("metadata", withElevationSource({ lat, lon }, elevationSource));
      if (alive && revision === locationRevision && lat === spot.lat && lon === spot.lon) applyLocation({ ...point, name: spot.name });
    } catch (error) { if (alive && revision === locationRevision) localError = error instanceof Error ? error.message : String(error); }
    finally { if (alive && revision === locationRevision) locationBusy = false; }
  }
  function locate() {
    if (locating || busy) return;
    if (!navigator.geolocation) { localError = "系统定位不可用，请搜索地点或手动选择。"; return; }
    const revision = ++locationRevision;
    locating = true; localError = "";
    navigator.geolocation.getCurrentPosition(async (position) => {
      if (!alive || revision !== locationRevision) return;
      locating = false;
      if (Date.now() - position.timestamp > 60_000) { localError = "系统返回的位置已过期，请重试。"; return; }
      spot = { ...spot, name: "当前位置", lat: position.coords.latitude, lon: position.coords.longitude, metadataReady: false, metadataSource: undefined };
      await tick();
      if (alive && spot.lat === position.coords.latitude && spot.lon === position.coords.longitude) void metadata();
    }, () => {
      if (!alive || revision !== locationRevision) return;
      locating = false; localError = "未能获取系统位置，请检查定位权限或手动选择。";
    }, { enableHighAccuracy: true, timeout: 20_000, maximumAge: 0 });
  }
  function starLocation() {
    if (!spot.metadataReady) { localError = "请先确认海拔与时区。"; return; }
    favorites = [...favorites.filter((item) => item.lat !== spot.lat || item.lon !== spot.lon), { ...spot }];
    try { localStorage.setItem("firesky.favorites", JSON.stringify(favorites)); }
    catch { localError = "收藏暂时仅保留在本次运行中。"; }
  }
  function removeFavorite(target: ObservationSpot) {
    favorites = favorites.filter((item) => item.lat !== target.lat || item.lon !== target.lon);
    try { localStorage.setItem("firesky.favorites", JSON.stringify(favorites)); }
    catch { /* 列表仅在本次运行内更新，与新增收藏的降级一致。 */ }
  }
  function beginCheck() {
    if (!online || busy || locationBusy || locating) return;
    localError = "";
    autoStartNotice = "";
    if (!targetDate || !validTimezone()) { localError = "请检查目标日期和时区。"; return; }
    if (kind !== "regional" && (!spot.metadataReady || !Number.isFinite(spot.lat) || !Number.isFinite(spot.lon) || Math.abs(spot.lat) > 90 || Math.abs(spot.lon) > 180 || !Number.isFinite(spot.elevation_m) || spot.elevation_m === -1)) {
      editCoordinates = true; localError = "请先获取海拔与时区，或手动确认位置数据。"; return;
    }
    if (kind === "regional" && !selectedRegions.length && !customRegion) { localError = "请至少选择一个预测区域。"; return; }
    if (kind === "regional" && customRegion && !validCustomRegionBounds({ west, east, south, north })) {
      localError = "请检查区域边界：经度须在 ±180° 内、纬度须在 ±90° 内，西界不得等于东界且北界须大于南界。"; return;
    }
    preflightOpen = true;
    void controller.check(kind, payload, kind === "regional" ? regionTitle : spot.name);
  }
  async function closePreflight() {
    if (busy) await controller.cancel();
    if (!alive) return;
    preflightOpen = false;
    controller.invalidate();
  }
  function forecast() {
    if (!busy && session.report?.ready && (!cycleAgeConfirmationRequired || cycleAgeConfirmed)) {
      preflightOpen = false;
      void controller.forecast(cycleAgeConfirmed);
    }
  }
  async function prepare() {
    autoStartNotice = "";
    const preparingRequest = controller.state.requestSnapshot;
    const current = () => alive && preflightOpen && autoStart
      && controller.state.requestSnapshot === preparingRequest;
    await controller.prepare();
    if (!current() || session.phase !== "checked" || !session.report?.ready) return;
    await controller.publications();
    if (!current() || session.phase !== "checked" || !session.session || !session.report?.ready) return;
    if (session.publicationError || requiresCycleAgeConfirmation(session.report)) {
      autoStartNotice = "数据已准备，仍需确认周期后继续。";
      return;
    }
    forecast();
  }
  function missingDetails(row: NonNullable<ForecastSessionState["report"]>["datasets"][number]) {
    if (row.missing_hours?.length) {
      return `缺失预报时效：${row.missing_hours.map((hour) => `F${String(hour).padStart(3, "0")}`).join("、")}`;
    }
    if (row.missing_valid_times?.length) {
      return `缺失有效时次 UTC：${row.missing_valid_times.join("、")}`;
    }
    if (row.ready !== true && (row.missing_count ?? 0) > 0) {
      return `缺少 ${row.missing_count} 项，当前未返回具体标识`;
    }
    return "";
  }
  function historicalCacheMissing() {
    return session.report?.ready !== true
      && session.report?.datasets.some((row) => isHistoricalLocalOnly(row) && row.ready !== true) === true;
  }
  $effect(() => {
    void session.report;
    cycleAgeConfirmed = false;
  });
  export async function cancelTask() { await controller.cancel(); }
  export function focusSearch() { searchInput?.focus(); searchInput?.select(); }
  export function fetchMetadata() { void metadata(); }
  function toggleAutoStart(checked: boolean) {
    autoStart = checked;
    try { localStorage.setItem("firesky.autoStart", checked ? "true" : "false"); } catch { /* Optional storage. */ }
  }
  async function copyErrorText(text: string) {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      copiedError = true;
      setTimeout(() => { if (alive) copiedError = false; }, 2200);
    } catch { /* Clipboard permission optional. */ }
  }
  export function restoreRequest(nextKind: ForecastKind, nextPayload: Record<string, unknown>): boolean {
    if (busy) return false;
    const restored = restoredRequest(kind, nextKind, nextPayload);
    if (!restored) return false;
    controller.invalidate();
    preflightOpen = false; ++locationRevision; locationBusy = false; locating = false; localError = "";
    dateTab = "自定义"; targetDate = restored.targetDate; phenomenon = restored.phenomenon;
    spot = restored.spot;
    if (nextKind === "regional") {
      selectedRegions = restored.regions; customRegion = restored.customRegion;
      regionalModel = restored.regionalModel;
      if (restored.bounds) {
        ({ west, east, south, north } = restored.bounds);
        showBounds = true;
      }
    }
    return true;
  }
  export function restorePublication(publication: PublishedForecast): boolean {
    if (!restoreRequest(publication.kind, publication.requestSnapshot.payload)) return false;
    return controller.restorePublication(publication);
  }
  async function showReport(path: string) {
    if (openingReport) return;
    openingReport = true; localError = "";
    try { await openReport(path); }
    catch (error) { if (alive) localError = error instanceof Error ? error.message : String(error); }
    finally { if (alive) openingReport = false; }
  }
  $effect(() => { onBusy(busy, status, progress); });
  $effect(() => {
    const snapshot = JSON.stringify([kind, payload, spot.metadataReady, online]);
    const gen = generation;
    if (snapshot !== previousSnapshot || gen !== previousGeneration) {
      const canSkipWhileBusy = untrack(() => busy)
        && previousKind === kind
        && previousOnline === online
        && previousGeneration === gen;
      previousSnapshot = snapshot;
      previousKind = kind;
      previousOnline = online;
      previousGeneration = gen;
      if (canSkipWhileBusy) return;
      untrack(() => { controller.invalidate(); preflightOpen = false; ++locationRevision; locationBusy = false; locating = false; });
    }
  });
  $effect(() => { if (preflightOpen) preflight?.showModal(); else preflight?.close(); });
  onMount(() => {
    alive = true;
    try { autoStart = localStorage.getItem("firesky.autoStart") === "true"; } catch { /* Optional storage. */ }
    const clock = window.setInterval(() => { calendarClock = Date.now(); }, 60_000);
    let stop: (() => void) | undefined;
    void onEngineProgress((id, event) => controller.progress(id, event)).then((unlisten) => { if (alive) stop = unlisten; else unlisten(); }).catch(() => { if (alive) localError = "进度订阅失败，请重新连接。"; });
    try {
      const stored: unknown = JSON.parse(localStorage.getItem("firesky.favorites") ?? "[]");
      if (Array.isArray(stored)) favorites = stored.filter((item) => typeof item?.name === "string" && Number.isFinite(item.lat) && Number.isFinite(item.lon) && Math.abs(item.lat) <= 90 && Math.abs(item.lon) <= 180 && Number.isFinite(item.elevation_m) && typeof item.timezone_name === "string").map((item) => ({ ...item, metadataReady: item.elevation_m !== -1 }));
    } catch { /* A corrupt optional favorites list must not block the workbench. */ }
    try {
      const stored: unknown = JSON.parse(localStorage.getItem("firesky.defaultRegions") ?? "null");
      if (Array.isArray(stored) && stored.length && stored.every((value) => typeof value === "string" && /^[a-z0-9-]{1,64}$/.test(value))) selectedRegions = defaultRegions = [...new Set(stored)];
    } catch { /* Ignore an invalid optional regional preference. */ }
    return () => { alive = false; window.clearInterval(clock); ++locationRevision; stop?.(); controller.dispose(); onBusy(false); };
  });
</script>

{#snippet dateControls()}
  {@const shownDateTab = kind === "nowcast" ? "今天" : dateTab}
  <div class="segments date-segments" role="group" data-segmented aria-label="目标日期">
    {#each ["今天", "明天", "自定义"] as item}
      <button
        class:active={shownDateTab === item}
        aria-pressed={shownDateTab === item}
        disabled={kind === "nowcast" && item !== "今天"}
        title={kind === "nowcast" && item !== "今天" ? "卫星实况仅适用距朝霞/晚霞 4 小时以内的当前观测窗口" : undefined}
        onkeydown={selectionKeydown}
        onclick={() => chooseDate(item)}
      >{item}</button>
    {/each}
  </div>
  {#if kind === "nowcast"}
    <p class="nowcast-date-hint">仅适用今天 ±4 小时实况窗口；远期请 <button type="button" class="plain inline-switch" onclick={() => onSwitchKind?.("point")}>切换单点预测</button></p>
  {:else if dateTab === "自定义"}
    <label class="custom-date"><CalendarDays size={14} /><input aria-label="目标日期" type="date" bind:value={targetDate} required /></label>
  {/if}
{/snippet}
{#snippet eventControls()}
  <div class="segments accented" role="group" data-segmented aria-label="观测现象">
    {#each [["dawn", "朝霞"], ["dusk", "晚霞"]] as [value, title]}<button class:active={phenomenon === value} aria-pressed={phenomenon === value} onkeydown={selectionKeydown} onclick={() => { phenomenon = value; }}>{title}</button>{/each}
  </div>
{/snippet}
{#snippet publicationActions()}
  {#if published}
    <div class="report-actions">
      <time datetime={published.publishedAtUtc}>结果发布于 {displayTime(published.publishedAtUtc, resultSpot.timezone_name, true)} · {resultSpot.timezone_name}</time>
      {#each reports as report}<button class="plain" disabled={openingReport} onclick={() => showReport(report.path)}><ExternalLink size={13} />打开{report.label}</button>{/each}
    </div>
  {/if}
{/snippet}

<svelte:window
  onkeydown={(event) => {
    if (event.key === "Escape") {
      showBounds = false;
      if (regionMenu) regionMenu.open = false;
    }
  }}
  onclick={(event) => {
    if (regionMenu?.open && event.target instanceof Node && !regionMenu.contains(event.target)) {
      regionMenu.open = false;
    }
  }}
/>

<div class="workbench" class:regional={kind === "regional"}>
  {#if kind === "regional"}
    <fieldset class="regional-toolbar" disabled={busy}>
      <details class="region-menu" bind:this={regionMenu}>
        <summary title={regionTitle}><Map size={14} />{regionMenuTitle}<ChevronDown size={12} /></summary>
        <div class="region-options">
          {#each regionOptions as item}<label><input type="checkbox" checked={selectedRegions.includes(String(item.code))} onchange={(event) => { const code = String(item.code); selectedRegions = event.currentTarget.checked ? [...selectedRegions, code] : selectedRegions.filter((value) => value !== code); }} />{String(item.label)}</label>{/each}
          <label><input type="checkbox" bind:checked={customRegion} />自定义范围</label>
          <hr /><button class="plain" disabled={!selectedRegions.length} onclick={saveDefaultRegions}>将当前区域设为默认</button>
          <button class="plain" onclick={() => { selectedRegions = [...defaultRegions]; customRegion = false; drawing = false; }}>恢复默认区域</button>
        </div>
      </details>
      <button class="plain" class:active={drawing} aria-pressed={drawing} onclick={() => { drawing = !drawing; }}><SquareDashed size={14} />绘制范围</button>
      <div class="bounds-anchor">
      <button class="icon-button" title="编辑区域坐标" aria-label="编辑区域坐标" aria-expanded={showBounds} onclick={() => { showBounds = !showBounds; }}><SlidersHorizontal size={14} /></button>
      {#if showBounds}<fieldset class="custom-bounds" disabled={busy}>
      <label><input type="checkbox" bind:checked={customRegion} />启用自定义范围</label>
      {#each ["西界", "东界", "南界", "北界"] as label, index}<label>{label}<input aria-label={label} type="number" min={index < 2 ? -180 : -90} max={index < 2 ? 180 : 90} step=".25" value={[west, east, south, north][index]} oninput={(event) => { const value = event.currentTarget.valueAsNumber; if (index === 0) west = value; else if (index === 1) east = value; else if (index === 2) south = value; else north = value; }} /></label>{/each}
      <p>各网格时区按经纬度自动计算</p><button class="plain" onclick={() => { showBounds = false; }}>确定</button>
    </fieldset>{/if}
      </div>
      {#if customRegion}<button class="icon-button" title="清除绘制范围" aria-label="清除绘制范围" onclick={() => { customRegion = false; drawing = false; }}><X size={14} /></button>{/if}
      <div class="regional-date-group">
        <div class="segments compact-date-segments" role="group" data-segmented aria-label="快捷日期">
          {#each ["今天", "明天"] as item}<button type="button" class:active={dateTab === item} aria-pressed={dateTab === item} onkeydown={selectionKeydown} onclick={() => chooseDate(item)}>{item}</button>{/each}
        </div>
        <label class="regional-date"><CalendarDays size={14} /><input aria-label="区域目标日期" type="date" bind:value={targetDate} onchange={() => { dateTab = "自定义"; }} required /></label>
      </div>
      {@render eventControls()}
      <div class="segments" role="group" data-segmented aria-label="区域模式">
        {#each [["gfs", "GFS"], ["ec", "EC"]] as [value, title]}<button class:active={regionalModel === value} aria-pressed={regionalModel === value} onkeydown={selectionKeydown} onclick={() => { regionalModel = value; }}>{title}</button>{/each}
      </div>
      <span class="spacing-label">0.25° × 0.25°</span>
      <button class="primary" disabled={!online || busy} onclick={beginCheck}><Play size={13} />开始预测</button>
    </fieldset>
    {#if published}<p class="published-context">{published.requestSnapshot.label} · {resultDate} {resultPhenomenon === "dawn" ? "朝霞" : "晚霞"}</p>{/if}
    {#if resultIsStale}<p class="stale-result" role="status">参数已修改，当前结果仍对应上一次预测。<button class="plain" disabled={!online || busy} onclick={beginCheck}>重新检查</button></p>{/if}
    {@render publicationActions()}
    <RegionalResults {result} publication={published} {online} {generation} {mapOptions} spot={resultSpot} {busy} model={regionalModel} bind:drawing
      selectionBounds={customRegion ? { west, south, east, north } : null}
      onBounds={(bounds) => {
        if (bounds) {
          west = bounds.west; east = bounds.east; south = bounds.south; north = bounds.north;
          customRegion = true;
        } else customRegion = false;
      }} />
  {:else}
    <aside class="control-rail">
      <div class="control-scroll">
      <fieldset class="location-panel" disabled={busy}>
        <div class="panel-head"><h2>观测点</h2><div class="segments" role="group" data-segmented aria-label="地点视图">{#each ["地图", "收藏"] as item}<button class:active={locationTab === item} aria-pressed={locationTab === item} onkeydown={selectionKeydown} onclick={() => { locationTab = item; }}>{item}</button>{/each}</div></div>
        <form class="search-row" onsubmit={(event) => { event.preventDefault(); void findLocation(); }}>
          <input bind:this={searchInput} aria-label="搜索地名" placeholder="搜索地名，如「西湖」或「杭州」" bind:value={query} oninput={() => { ++locationRevision; locationBusy = false; locating = false; }} />
          <button class="icon-button" title="搜索位置" aria-label="搜索位置" disabled={!online || locationBusy || !query.trim()}>{#if locationBusy}<LoaderCircle size={15} class="activity-spinner" />{:else}<Search size={16} />{/if}</button>
          <button type="button" class="icon-button" title="获取当前位置" aria-label="获取当前位置" disabled={locating || locationBusy} onclick={locate}>{#if locating}<LoaderCircle size={15} class="activity-spinner" />{:else}<LocateFixed size={16} />{/if}</button>
        </form>
        {#if locationTab === "地图"}<div class="mini-map"><MapView {...mapOptions} {spot} mini onPick={(lat, lon) => { spot = { ...spot, lat, lon, name: "地图选点", metadataReady: false, metadataSource: undefined }; void tick().then(() => metadata()); }} /></div>
        {:else}<div class="favorites">{#each favorites as favorite (`${favorite.lat},${favorite.lon}`)}<div class="favorite-row"><button onclick={() => { ++locationRevision; locationBusy = false; locating = false; spot = { ...favorite }; }}><MapPin size={13} />{favorite.name}</button><button class="favorite-remove" title={`删除收藏 ${favorite.name}`} aria-label={`删除收藏 ${favorite.name}`} onclick={() => removeFavorite(favorite)}><X size={12} /></button></div>{:else}<p>暂无收藏地点</p>{/each}</div>{/if}
        <div class="location-name"><i aria-hidden="true"></i><div><strong>{spot.name}</strong><span class="coordinates">{Math.abs(spot.lat).toFixed(4)}° {spot.lat >= 0 ? "N" : "S"}, {Math.abs(spot.lon).toFixed(4)}° {spot.lon >= 0 ? "E" : "W"}</span></div></div>
        <div class="location-meta"><span>{spot.metadataReady ? `海拔 ${spot.elevation_m.toFixed(0)} m` : "海拔未确认"}</span><span>{spot.timezone_name}</span>{#if spotSourceTitle}<span>{spotSourceTitle}</span>{/if}</div>
        <div class="location-actions"><button class="plain" onclick={starLocation}><Star size={13} />收藏当前点</button><button class="plain" onclick={onOpenMap}><Maximize2 size={13} />大地图</button></div>
      </fieldset>
      <fieldset class="parameter-panel" disabled={busy}>
        <div class="panel-head"><h2>观测参数</h2><button class="plain" onclick={() => { chooseDate("今天"); phenomenon = "dusk"; }}><RotateCcw size={12} />重置</button></div>
        <div class="parameter-group"><span class="field-caption">目标日期</span>
        {@render dateControls()}
        </div>
        <div class="parameter-group"><span class="field-caption">观测现象</span>
        {@render eventControls()}
        </div>
        <button class="plain edit-coordinates" aria-expanded={editCoordinates} onclick={() => { editCoordinates = !editCoordinates; }}><SlidersHorizontal size={13} />编辑坐标</button>
        {#if editCoordinates}<div class="coordinate-form">
          <label>名称<input bind:value={spot.name} /></label>
          <label>纬度<input type="number" min="-90" max="90" step=".0001" value={spot.lat} oninput={(event) => editNumber("lat", event.currentTarget.value)} /></label>
          <label>经度<input type="number" min="-180" max="180" step=".0001" value={spot.lon} oninput={(event) => editNumber("lon", event.currentTarget.value)} /></label>
          <label>海拔 (m)<input type="number" step="1" value={spot.elevation_m} oninput={(event) => editNumber("elevation_m", event.currentTarget.value)} /></label>
          <label>时区<input bind:value={spot.timezone_name} oninput={invalidateLocation} /></label>
          <button class="plain" disabled={!online || locationBusy} onclick={metadata}><RefreshCw size={12} />{locationBusy ? "正在获取…" : "获取海拔与时区"}</button>
          <label class="confirmation"><input type="checkbox" bind:checked={spot.metadataReady} />已确认位置数据</label>
        </div>{/if}
      </fieldset>
      </div>
      <button class="primary start-button" disabled={!online || busy || locationBusy || locating} onclick={beginCheck}>{kind === "nowcast" ? "开始实况分析" : "开始预测"}</button>
      {#if !online}<p class="engine-warning">引擎未连接 <button type="button" class="plain inline-switch" onclick={onOpenSettings}>前往设置连接</button></p>{/if}
    </aside>
    <div class="results-column">
      {@render publicationActions()}
      {#if resultIsStale}<p class="stale-result" role="status">参数已修改，当前结果仍对应上一次预测。<button class="plain" disabled={!online || busy} onclick={beginCheck}>重新检查</button></p>{/if}
      {#if !result && kind === "point"}
        <ForecastWelcome metadataReady={spot.metadataReady} {online} onMap={onOpenMap} onCoordinates={() => { editCoordinates = true; }} onSettings={onOpenSettings} onCheck={beginCheck} />
      {:else}
        <ForecastResults {result} publication={published} {online} {generation} nowcast={kind === "nowcast"} name={resultSpot.name} date={resultDate} phenomenon={resultPhenomenon} timezone={resultSpot.timezone_name} onStartNowcast={beginCheck} canStartNowcast={online && !busy && !locationBusy && !locating} onSwitchToPoint={() => onSwitchKind?.("point")} />
      {/if}
    </div>
  {/if}
  {#if (busy && !preflightOpen) || localError || session.error}
    <div class="work-status" role="status">
      {#if busy && !preflightOpen}<progress max="100" value={progress} aria-label="预测进度"></progress><span>{session.phase === "cancelling" ? status : session.progress?.message || status} · {Math.round(progress)}%</span><button class="plain" disabled={session.phase === "cancelling"} onclick={() => controller.cancel()}><Square size={12} />{session.phase === "cancelling" ? "取消中…" : "取消任务"}</button>{/if}
      {#if localError || session.error}
        {@const errText = localError || session.error || ""}
        <p class="error" role="alert">{errText}</p>
        <button type="button" class="plain copy-error" title="复制错误详情" onclick={() => copyErrorText(errText)}>
          {#if copiedError}<Check size={12} />已复制{:else}<Copy size={12} />复制错误{/if}
        </button>
      {/if}
    </div>
  {/if}
</div>

<dialog bind:this={preflight} class="preflight" aria-labelledby="preflight-title" oncancel={(event) => { event.preventDefault(); if (!busy) void closePreflight(); }}>
  <header><div class="preflight-heading"><h2 id="preflight-title">{kind === "nowcast" ? "实况准备" : "预测准备"}</h2><button class="icon-button plain" disabled={busy} title="关闭准备窗口" aria-label="关闭准备窗口" onclick={closePreflight}><X size={16} /></button></div><p>{kind === "regional" ? regionTitle : spot.name} · {effectiveTargetDate} · {phenomenon === "dawn" ? "朝霞" : "晚霞"}</p></header>
  <ol class="preflight-steps" aria-label="准备阶段">
    {#each ["检查数据", "准备数据", kind === "nowcast" ? "开始分析" : "开始预测"] as step, index}
      <li class:current={preflightStep === index} class:complete={preflightStep > index} aria-current={preflightStep === index ? "step" : undefined}><span>{#if preflightStep > index}<CircleCheck size={14} />{:else}{index + 1}{/if}</span>{step}</li>
    {/each}
  </ol>
  <div class="preflight-activity" class:failed={!!session.error} role="status" aria-live="polite">
    {#if busy}<LoaderCircle size={20} class="activity-spinner" />{:else if session.error}<CircleAlert size={20} />{:else if session.report?.ready}<CircleCheck size={20} />{:else}<Database size={20} />{/if}
    <div><strong>{preflightMessage || "等待检查数据"}</strong>{#if busy && session.progress?.percent !== undefined}<span>{Math.round(progress)}%</span>{/if}</div>
    {#if busy}<progress max="100" value={session.progress?.percent !== undefined ? progress : undefined} aria-label="数据准备进度"></progress>{/if}
  </div>
  {#if session.report?.datasets.length}
  <div class="preflight-rows">
    {#each session.report?.datasets ?? [] as row}
      {@const historical = isHistoricalLocalOnly(row)}
      {@const chipState = row.ready !== true ? "pending" : historical ? "ready" : row.verified !== true ? "unverified" : row.is_latest === false ? "stale" : "ready"}
      <div class="preflight-row">{#if row.ready}<CircleCheck size={18} class="dataset-ready" />{:else}<Download size={18} />{/if}<div>
        <strong>{sourceTitle(row.source === "cams" && row.aerosol_source === "geos-fp" ? "geos-fp" : row.source)}</strong>
        <span>所需周期 UTC：{row.request_cycle || "未解析"}</span>
        <span>{historical ? (row.ready ? "历史日期仅使用本地缓存" : "历史缓存不完整，无法联网补齐") : row.ready ? "本地数据完整" : `缺少 ${row.missing_count ?? "--"} 项`}</span>
        <span>{row.verified ? `最新发布 UTC：${row.latest_available_cycle ?? "未知"}${row.is_latest ? " · 当前周期" : " · 有更新周期"}` : "最新发布：未核验"}</span>
        {#if !row.ready && missingDetails(row)}<span class="preflight-missing">{missingDetails(row)}</span>{/if}
      </div><span class="preflight-chip {chipState}">{row.ready ? "已齐" : "待下载"}</span></div>
    {/each}
  </div>
  {/if}
  {#if cycleAgeConfirmationRequired}
    <label class="cycle-confirmation"><input type="checkbox" bind:checked={cycleAgeConfirmed} disabled={busy || session.publicationPending} /><span>{cycleAgeConfirmationText}</span></label>
  {/if}
  {#if session.error}
    <div class="preflight-error-row">
      <p class="error" role="alert">{session.error}</p>
      <button type="button" class="plain copy-error" onclick={() => copyErrorText(session.error ?? "")}><Copy size={12} />复制</button>
    </div>
  {/if}
  {#if session.publicationError}<p class="error" role="alert">发布核验未完成：{session.publicationError}</p>{/if}
  {#if session.report && !session.report.ready && session.phase !== "cancelling"}<label class="auto-start"><input type="checkbox" checked={autoStart} onchange={(event) => toggleAutoStart(event.currentTarget.checked)} />数据准备完成后自动开始{kind === "nowcast" ? "分析" : "预测"}</label>{/if}
  {#if autoStartNotice}<p class="preflight-status" role="status">{autoStartNotice}</p>{/if}
  {#if session.report && !busy}<div class="preflight-secondary"><button class="plain" disabled={!session.session || session.publicationPending} onclick={() => controller.publications()}><RefreshCw size={13} />{session.publicationPending ? "正在核验…" : "核验最新发布"}</button><button class="plain" disabled={session.publicationPending} onclick={() => controller.check(kind, payload, kind === "regional" ? regionTitle : spot.name)}>重新检查</button></div>{/if}
  <footer><button disabled={session.phase === "cancelling"} onclick={closePreflight}>{session.phase === "cancelling" ? "正在取消…" : busy ? "取消任务" : "返回"}</button><span></span>
    {#if !busy}
      {#if session.error || !session.report}<button class="primary" onclick={() => controller.check(kind, payload, kind === "regional" ? regionTitle : spot.name)}><RefreshCw size={14} />重新检查</button>
      {:else if !session.report.ready}<button class="primary" disabled={!session.session || session.publicationPending || historicalCacheMissing()} onclick={prepare}><Download size={14} />{historicalCacheMissing() ? "历史缓存不完整" : "下载缺失数据"}</button>
      {:else}
        {#if hasConfirmedUpdates}<button disabled={!session.session || session.publicationPending} onclick={prepare}><Download size={14} />更新数据</button>{/if}
        <button class="primary" disabled={session.publicationPending || !session.session || (cycleAgeConfirmationRequired && !cycleAgeConfirmed)} onclick={forecast}><Play size={14} />{kind === "nowcast" ? "确认分析" : "确认预测"}</button>
      {/if}
    {/if}
  </footer>
</dialog>

<style>
  .workbench { display: grid; grid-template-columns: 310px minmax(0, 1fr); grid-template-rows: minmax(0, 1fr) auto; align-items: stretch; gap: 12px; padding: 10px 14px 12px; height: 100%; min-height: 0; }
  .control-rail { display: flex; flex-direction: column; gap: 14px; min-width: 0; min-height: 0; }
  .control-scroll { display: flex; flex: 1; min-height: 0; overflow-y: auto; flex-direction: column; gap: 14px; padding: 0 0 4px; scrollbar-width: thin; }
  .results-column { min-width: 0; min-height: 0; overflow-y: auto; scrollbar-width: thin; }
  .published-context { margin: 0; font-size: 11px; color: var(--fs-ink2); overflow-wrap: anywhere; }
  .report-actions { display: flex; justify-content: flex-end; flex-wrap: wrap; gap: 12px; margin-bottom: 8px; }
  .report-actions time { align-self: center; margin-right: auto; color: var(--fs-ink2); font-size: 10px; overflow-wrap: anywhere; }
  fieldset { margin: 0; border: 0; min-width: 0; }
  .location-panel, .parameter-panel { display: flex; flex-direction: column; gap: 12px; padding: 16px; border: 1px solid var(--fs-content-border); border-radius: 16px; background: var(--fs-content-surface); backdrop-filter: var(--fs-content-filter); -webkit-backdrop-filter: var(--fs-content-filter); box-shadow: inset 0 1px 0 var(--fs-content-highlight), var(--fs-content-shadow); }
  .parameter-panel { gap: 16px; }
  .parameter-group { display: flex; flex-direction: column; gap: 8px; }
  .control-scroll > fieldset { flex-shrink: 0; }
  .stale-result { display: flex; align-items: center; flex-wrap: wrap; gap: 10px; padding: 10px 0; margin: 0 0 12px; color: var(--fs-warning); font-size: 11px; border-bottom: 1px solid var(--fs-border); }
  .auto-start { display: flex; align-items: center; gap: 8px; margin: 12px 0; color: var(--fs-ink2); font-size: 12px; }
  .auto-start input { width: 15px; height: 15px; accent-color: var(--fs-accent); }
  .panel-head { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  h2 { margin: 0; font-size: 13px; font-weight: 600; }
  button, input { font: inherit; color: var(--fs-ink); }
  button { display: inline-flex; align-items: center; justify-content: center; gap: 6px; min-height: 30px; border: 1px solid var(--fs-control-border); border-radius: 6px; padding: 5px 10px; background: var(--fs-control); box-shadow: var(--fs-control-shadow); cursor: pointer; }
  button:hover:enabled { background: var(--fs-hover); }
  button:disabled { opacity: .45; cursor: default; }
  input { min-width: 0; height: 32px; padding: 5px 8px; border: 1px solid var(--fs-control-border); border-radius: 5px; background: var(--fs-control); box-shadow: inset 0 1px 2px #00000004; }
  .search-row { display: flex; gap: 8px; }
  .search-row > input { flex: 1; width: 0; font-size: 11px; }
  .icon-button { width: 32px; height: 32px; flex: 0 0 32px; padding: 0; }
  .mini-map { display: flex; height: 160px; flex: 0 0 160px; overflow: hidden; border: 0; border-radius: 6px; background: var(--fs-bg-strong); }
  .favorites { display: flex; flex-direction: column; height: 160px; overflow: auto; padding: 8px; gap: 8px; }
  .favorite-row { display: flex; align-items: center; gap: 4px; }
  .favorite-row > button:first-child { flex: 1; min-width: 0; }
  .favorites button { justify-content: flex-start; border: 0; background: transparent; color: var(--fs-accent); font-size: 11px; }
  .favorite-remove { flex: 0 0 22px; width: 22px; min-height: 22px; padding: 0; justify-content: center; color: var(--fs-ink2); box-shadow: none; }
  .favorite-remove:hover:enabled { color: var(--fs-error); background: transparent; text-decoration: none; }
  .favorites p { color: var(--fs-ink2); font-size: 11px; }
  .location-name { display: flex; align-items: center; gap: 9px; }
  .location-name i { width: 8px; height: 8px; border-radius: 50%; background: var(--fs-accent); }
  .location-name > div { min-width: 0; display: flex; flex-direction: column; gap: 4px; }
  .location-name strong { font-size: 13px; overflow-wrap: anywhere; }
  .coordinates { font-size: 10px; color: var(--fs-ink2); font-variant-numeric: tabular-nums; }
  .location-meta { display: flex; flex-wrap: wrap; gap: 5px; }
  .location-meta span { font-size: 10px; color: var(--fs-ink2); overflow-wrap: anywhere; font-variant-numeric: tabular-nums; }
  .location-actions { display: flex; justify-content: space-between; gap: 8px; }
  .plain { border: 0; background: transparent; color: var(--fs-accent-link, var(--fs-accent)); padding: 2px 0; min-height: 26px; font-size: 11px; box-shadow: none; }
  .plain:hover:enabled { background: transparent; text-decoration: underline; text-underline-offset: 3px; }
  .inline-switch { display: inline; min-height: 0; padding: 0 2px; vertical-align: baseline; }
  .nowcast-date-hint { margin: 2px 0 0; font-size: 10px; line-height: 1.5; color: var(--fs-ink2); }
  .segments { display: flex; gap: 2px; padding: 2px; border-radius: 6px; background: var(--fs-segment); box-shadow: inset 0 1px 1px #00000004; }
  .segments button { flex: 1; min-width: 0; min-height: 26px; padding: 3px 8px; border: 0; border-radius: 4px; background: transparent; box-shadow: none; color: var(--fs-ink2); font-size: 11px; }
  .segments button.active { background: var(--fs-control); color: var(--fs-ink); box-shadow: var(--fs-segment-shadow); font-weight: 500; }
  .accented button.active { color: var(--fs-accent); background: var(--fs-control); }
  .panel-head .segments { width: 128px; }
  .field-caption { font-size: 11px; color: var(--fs-ink2); }
  .custom-date { display: flex; align-items: center; gap: 8px; color: var(--fs-accent); }
  .custom-date input { flex: 1; width: 0; }
  .edit-coordinates { align-self: center; }
  .coordinate-form { display: flex; flex-direction: column; gap: 8px; }
  .coordinate-form label { display: flex; align-items: center; justify-content: space-between; gap: 10px; color: var(--fs-ink2); font-size: 10px; }
  .coordinate-form input { width: 160px; }
  .coordinate-form .confirmation { justify-content: flex-start; }
  .confirmation input { width: 14px; height: 14px; accent-color: var(--fs-accent); }
  button.primary { background: var(--fs-accent-gradient); color: var(--fs-on-accent); border-color: #00000008; font-weight: 600; box-shadow: inset 0 1px 0 #ffffff24, 0 1px 2px #00000012; }
  button.primary:hover:enabled { background: var(--fs-accent-gradient); filter: brightness(1.05); }
  .start-button { flex: 0 0 36px; min-height: 36px; width: 100%; font-size: 12px; background: var(--fs-accent-gradient); }
  .engine-warning, .error { color: var(--fs-error); font-size: 11px; line-height: 1.7; overflow-wrap: anywhere; }
  .engine-warning { text-align: center; margin: 0; }
  .work-status { grid-column: 1 / -1; display: flex; flex-wrap: wrap; align-items: center; gap: 12px; font-size: 10px; color: var(--fs-ink2); font-variant-numeric: tabular-nums; }
  .work-status progress { width: 130px; }
  .work-status p { margin: 0; }
  .copy-error { flex-shrink: 0; font-size: 10.5px; }
  .preflight-error-row { display: flex; align-items: flex-start; justify-content: space-between; gap: 8px; margin-top: 10px; }
  .preflight-error-row p { margin: 0; }
  progress { accent-color: var(--fs-accent); height: 5px; }
  .regional { display: flex; flex-direction: column; align-items: stretch; gap: 12px; min-height: 100%; }
  .regional-toolbar { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; padding: 0 0 12px; width: 100%; border-bottom: 1px solid var(--fs-border); }
  .regional-toolbar label { display: flex; align-items: center; gap: 8px; font-size: 10px; }
  .regional-date-group { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .compact-date-segments { flex: 0 0 auto; }
  .regional-date { display: flex; gap: 8px; }
  .regional-date input { width: 146px; }
  .region-menu { position: relative; }
  .region-menu summary { display: flex; align-items: center; gap: 8px; min-height: 32px; padding: 6px 10px; border: 1px solid var(--fs-control-border); border-radius: 5px; background: var(--fs-control); box-shadow: var(--fs-control-shadow); font-size: 11px; cursor: pointer; list-style: none; }
  .region-menu summary::-webkit-details-marker { display: none; }
  .region-options { position: absolute; z-index: 20; top: calc(100% + 6px); left: 0; min-width: 200px; max-height: 280px; overflow: auto; padding: 7px; background: var(--fs-bg-strong); border: 1px solid var(--fs-border); border-radius: 6px; box-shadow: 0 10px 30px #0002; }
  .region-options label { padding: 7px; }
  .region-options button { width: 100%; justify-content: flex-start; }
  .region-options hr { border: 0; border-top: 1px solid var(--fs-border); }
  .region-options input, .custom-bounds input[type="checkbox"] { width: 14px; height: 14px; accent-color: var(--fs-accent); }
  .spacing-label { color: var(--fs-ink2); font-size: 10px; margin-left: auto; }
  .bounds-anchor { position: relative; }
  .custom-bounds { position: absolute; z-index: 30; top: calc(100% + 8px); left: 0; width: min(310px, calc(100vw - 44px)); display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 14px; padding: 18px; border: 1px solid var(--fs-border); border-radius: 8px; background: var(--fs-glass-strong); backdrop-filter: var(--fs-glass-filter); box-shadow: var(--fs-shadow); }
  .custom-bounds label:first-child, .custom-bounds p { grid-column: 1 / -1; }
  .custom-bounds p { margin: 0; color: var(--fs-ink2); font-size: 10px; }
  .custom-bounds button { grid-column: 2; justify-self: end; }
  .custom-bounds label { display: flex; align-items: center; gap: 6px; font-size: 10px; }
  .custom-bounds input { width: 85px; }
  @media (max-width: 600px) { .custom-bounds { position: fixed; inset: auto 12px 68px 12px; width: auto; max-height: calc(100dvh - 140px); overflow-y: auto; } .custom-bounds input { width: 100%; min-width: 0; } }
  .preflight { --preflight-x: 24px; --preflight-y: 20px; width: min(560px, calc(100vw - 28px)); max-height: calc(100dvh - 28px); overflow: auto; overscroll-behavior: contain; margin: auto; border: 1px solid var(--fs-control-border); border-radius: 16px; padding: var(--preflight-y) var(--preflight-x); background: var(--fs-glass-strong); backdrop-filter: var(--fs-glass-filter); -webkit-backdrop-filter: var(--fs-glass-filter); color: var(--fs-ink); box-shadow: inset 0 1px 0 var(--fs-edge), 0 16px 56px #0004; }
  .preflight::backdrop { background: #0005; backdrop-filter: blur(4px); -webkit-backdrop-filter: blur(4px); }
  .preflight-heading { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .preflight header h2 { font-size: 17px; }
  .preflight header p { margin: 4px 0 18px; color: var(--fs-ink2); font-size: 12px; line-height: 1.6; overflow-wrap: anywhere; }
  .preflight-steps { display: flex; padding: 0 0 18px; margin: 0; list-style: none; gap: 16px; border-bottom: 1px solid var(--fs-border); }
  .preflight-steps li { display: flex; align-items: center; gap: 7px; font-size: 11px; color: var(--fs-ink2); }
  .preflight-steps li > span { display: grid; place-items: center; width: 22px; height: 22px; flex: 0 0 22px; border: 1px solid var(--fs-border); border-radius: 50%; font-variant-numeric: tabular-nums; }
  .preflight-steps .current { color: var(--fs-ink); font-weight: 600; }
  .preflight-steps .current > span { color: var(--fs-on-accent); background: var(--fs-accent); border-color: transparent; }
  .preflight-steps .complete { color: var(--fs-success); }
  .preflight-activity { display: grid; grid-template-columns: 20px minmax(0, 1fr); align-items: center; gap: 12px; padding: 22px 0; color: var(--fs-ink2); }
  .preflight-activity > :global(svg) { color: var(--fs-accent); }
  .preflight-activity > div { display: flex; align-items: baseline; gap: 12px; min-width: 0; }
  .preflight-activity strong { font-size: 12px; line-height: 1.7; font-weight: 500; color: var(--fs-ink); overflow-wrap: anywhere; }
  .preflight-activity span { flex: 0 0 auto; margin-left: auto; font-size: 11px; font-variant-numeric: tabular-nums; }
  .preflight-activity progress { grid-column: 1 / -1; width: 100%; height: 5px; }
  .preflight-activity.failed > :global(svg) { color: var(--fs-error); }
  :global(.activity-spinner) { animation: preparation-spin 1.2s linear infinite; }
  @keyframes preparation-spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { :global(.activity-spinner) { animation: none; } }
  .preflight-rows { border-top: 1px solid var(--fs-border); font-variant-numeric: tabular-nums; }
  .preflight-row { display: flex; align-items: flex-start; gap: 12px; padding: 16px 0; border-bottom: 1px solid var(--fs-border); }
  .preflight-row > :global(svg) { color: var(--fs-ink2); flex: 0 0 18px; margin-top: 1px; }
  .preflight-row > :global(.dataset-ready) { color: var(--fs-success); }
  .preflight-row > div { display: flex; flex: 1; flex-direction: column; gap: 5px; min-width: 0; }
  .preflight-row strong { font-size: 13px; }
  .preflight-row span { color: var(--fs-ink2); font-size: 11px; line-height: 1.6; overflow-wrap: anywhere; }
  .preflight-row .preflight-missing { color: var(--fs-error); }
  .preflight-chip {
    flex: 0 0 auto;
    margin-left: auto;
    padding: 3px 8px;
    border-radius: 6px;
    font-size: 11px;
    font-weight: 600;
    white-space: nowrap;
    border: 1px solid var(--fs-border);
    background: var(--fs-hover);
    color: var(--fs-ink2);
  }
  .preflight-chip.ready { background: var(--fs-chip-done-bg); color: var(--fs-success); border-color: color-mix(in srgb, var(--fs-success) 32%, transparent); }
  .preflight-chip.unverified, .preflight-chip.stale { background: var(--fs-chip-warn-bg); color: var(--fs-warning); border-color: color-mix(in srgb, var(--fs-warning) 32%, transparent); }
  .preflight-chip.pending { background: var(--fs-accent-soft); color: var(--fs-accent); border-color: color-mix(in srgb, var(--fs-accent) 32%, transparent); }
  .cycle-confirmation { display: flex; align-items: flex-start; gap: 9px; margin-top: 12px; color: var(--fs-ink); font-size: 11px; line-height: 1.6; }
  .cycle-confirmation input { width: 15px; height: 15px; flex: 0 0 15px; margin: 2px 0 0; accent-color: var(--fs-accent); }
  .preflight-status { margin: 12px 0; font-size: 11px; color: var(--fs-ink2); line-height: 1.6; }
  .preflight-secondary { display: flex; flex-wrap: wrap; justify-content: space-between; gap: 12px; padding: 8px 0 16px; }
  .preflight footer { position: sticky; bottom: calc(-1 * var(--preflight-y)); z-index: 1; display: flex; flex-wrap: wrap; gap: 8px; margin: 0 calc(-1 * var(--preflight-x)) calc(-1 * var(--preflight-y)); border-top: 1px solid var(--fs-border); padding: 16px var(--preflight-x) var(--preflight-y); background: var(--fs-bg-strong); }
  .preflight footer > span { flex: 1; }
  .preflight footer button { font-size: 12px; min-height: 34px; }
  .preflight .auto-start { margin: 16px 0; line-height: 1.6; }
  .preflight .auto-start input { flex: 0 0 15px; }
  @media (max-width: 900px) { .workbench { grid-template-columns: minmax(0, 1fr); height: auto; min-height: 100%; } .control-scroll { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); align-items: start; overflow: visible; } .results-column { overflow: visible; } .regional-date { flex-wrap: wrap; } }
  @media (max-width: 600px) { .control-scroll { align-items: stretch; } }
  @media (max-width: 600px) { .workbench { padding: 12px 14px 18px; } .control-scroll { display: flex; } .control-rail { display: flex; align-items: stretch; } .regional-toolbar { gap: 8px; } .spacing-label { display: none; } .regional-toolbar .primary { margin-left: auto; } .regional-date { width: 100%; } .preflight { --preflight-x: 16px; --preflight-y: 20px; } .preflight-secondary button, .preflight footer button { min-height: 44px; } .cycle-confirmation { min-height: 44px; } .preflight footer > span { display: none; } .preflight footer button { flex: 1; } }
  @media (pointer: coarse) {
    .icon-button, .segments button, .plain, .favorite-remove { min-height: 44px; }
    .icon-button, .favorite-remove { width: 44px; flex-basis: 44px; }
  }
</style>
