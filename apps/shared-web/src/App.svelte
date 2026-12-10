<script lang="ts">
  import { onMount, tick } from "svelte";
  import FireSkyMark from "./lib/views/FireSkyMark.svelte";
  import MapView from "./lib/views/MapView.svelte";
  import WorkbenchView from "./lib/views/WorkbenchView.svelte";
  import SettingsView from "./lib/views/SettingsView.svelte";
  import DataView from "./lib/views/DataView.svelte";
  import TaskHistoryView from "./lib/views/TaskHistoryView.svelte";
  import { Activity, Database, Map, MapPin, Settings, RefreshCw, History, Server, PanelLeft, ChevronRight, Sun, Moon, Contrast, Square, ArrowLeft } from "@lucide/svelte";
  import type { ForecastKind, MapOptions, ObservationSpot } from "./lib/workbench-types";
  import type { BaseId, SourceId } from "./lib/map-grid";
  import type { RetryRequest } from "./lib/task-history";
  import type { PublishedForecast } from "./lib/forecast-session";
  import { parseRestoredRequest } from "./lib/workbench-restore";
  import {
    AEROSOL_SOURCE_MANUAL_KEY, EC_SOURCE_MANUAL_KEY,
    isSourceManualOverride, setSourceManualOverride, parseServerSourceConfig,
    loadElevationSource, saveElevationSource, loadAerosolSource, saveAerosolSource,
    loadEcSource, saveEcSource, parseAerosolSource, parseEcSource,
    type AerosolSource, type EcSource, type ElevationSource,
  } from "./lib/settings-state";
  import {
    getRemoteServerConfig, hello, onDesktopAction, onEngineStatus, quitDesktop, rpcRequest, rpcRestart, rpcStatus, RpcError, type DesktopAction, type EngineStatus,
  } from "./lib/ipc";

  type ViewId = ForecastKind | "data" | "history" | "settings";
  function preference<T extends string>(key: string, choices: readonly T[], fallback: T): T {
    try { const value = localStorage.getItem(key); return choices.includes(value as T) ? value as T : fallback; }
    catch { return fallback; }
  }

  const primaryNav = [
    { id: "point", label: "单点预测", icon: MapPin },
    { id: "regional", label: "区域预测", icon: Map },
    { id: "nowcast", label: "实况观测", icon: Activity },
    { id: "data", label: "数据管理", icon: Database },
    { id: "history", label: "任务历史", icon: History },
  ] as const;
  const nav = [
    ...primaryNav,
    { id: "settings", label: "设置", icon: Settings },
  ] as const;
  let activePage = $derived(nav.find((item) => item.id === current)!);

  let current: ViewId = $state("point");
  let sidebarVisible = $state(true);
  let workKind = $state<ForecastKind>("point");
  let forecastBusy = $state(false);
  let forecastStatus = $state("");
  let forecastProgress = $state(0);
  let cancellingTask = $state(false);
  let settingsBusy = $state(false);
  let settingsCategory = $state<"general" | "data" | "advanced">("general");
  let settingsView = $state<SettingsView>();
  let workbench = $state<WorkbenchView>();
  let dataView = $state<DataView>();
  let historyView = $state<TaskHistoryView>();
  let exitRequested = $state(false);
  let exiting = $state(false);
  let exitError = $state("");
  let exitDialog: HTMLDialogElement;
  let appearance = $state<"system" | "light" | "dark">(preference("firesky.appearance", ["system", "light", "dark"], "system"));
  let systemDark = $state(false);
  let ecSource = $state<EcSource>(loadEcSource(localStorage));
  let aerosolSource = $state<AerosolSource>(loadAerosolSource(localStorage));
  let elevationSource = $state<ElevationSource>(loadElevationSource(localStorage));
  let serverAerosolSource = $state<AerosolSource | null>(null);
  let serverEcSource = $state<EcSource | null>(null);
  let ecManualOverride = $state(isSourceManualOverride(localStorage, EC_SOURCE_MANUAL_KEY));
  let aerosolManualOverride = $state(isSourceManualOverride(localStorage, AEROSOL_SOURCE_MANUAL_KEY));
  let engineWorkspace = $state("");
  let engineBinary = $state("");
  let showMap = $state(false);
  let mapVisited = $state(false);
  let mapDialog: HTMLDialogElement;
  let engineOk = $state<boolean | null>(null); // null = 检测中
  let engineDetail = $state("正在连接引擎…");
  let reconnecting = $state(false);
  let remoteEndpoint = $state(getRemoteServerConfig().url);
  const remoteHostLabel = $derived.by(() => {
    if (!remoteEndpoint) return "同源服务";
    try {
      return new URL(remoteEndpoint).host;
    } catch {
      return remoteEndpoint;
    }
  });
  let subscriptionError = $state("");
  let regions = $state<Array<Record<string, unknown>>>([]);
  let engineGeneration = $state(0);
  let dataVisited = $state(false);
  let historyVisited = $state(false);
  let settingsVisited = $state(false);
  let spot = $state<ObservationSpot>({ lat: 30.2741, lon: 120.1551, name: "杭州", elevation_m: 8, timezone_name: "Asia/Shanghai", metadataReady: true });
  let mapState = $state("地图正在加载");
  let mapError = $state("");
  let mapProvider = $state<SourceId>("openfreemap");
  let tdtKey = $state("");
  let mapBase = $state<BaseId>("vector");
  const dark = $derived(appearance === "dark" || appearance === "system" && systemDark);
  const mapOptions = $derived<MapOptions>({ provider: mapProvider, tdtKey, base: mapBase, dark });
  const formatCoords = (lat: number, lon: number) => `${Math.abs(lat).toFixed(4)}° ${lat >= 0 ? "N" : "S"}, ${Math.abs(lon).toFixed(4)}° ${lon >= 0 ? "E" : "W"}`;
  const showsLocationSubtitle = $derived(current === "point" || current === "regional" || current === "nowcast");
  const subtitle = $derived.by(() => current === "regional" ? "区域质量分布 · GFS / EC 双模式" : `${spot.name} · ${formatCoords(spot.lat, spot.lon)}`);
  const appearanceHelp = $derived(
    appearance === "light" ? "当前：浅色外观（点击切换深色）"
    : appearance === "dark" ? "当前：深色外观（点击跟随系统）"
    : "当前：跟随系统外观（点击切换浅色）",
  );
  let alive = false;
  let storageHydrated = $state(false);
  let connectionAttempt = 0;
  let reconnectSeq = 0;
  let generation = -1;

  function cycleAppearance() {
    appearance = appearance === "system" ? "light" : appearance === "light" ? "dark" : "system";
  }

  function describeError(error: unknown) {
    return error instanceof RpcError ? `${error.code}: ${error.message}` : String(error);
  }

  async function verifyEngine(status: EngineStatus) {
    const attempt = ++connectionAttempt;
    generation = Math.max(generation, status.generation);
    engineGeneration = status.generation;
    engineWorkspace = status.workspace ?? "";
    engineBinary = status.engineBinary ?? "";
    serverAerosolSource = null;
    serverEcSource = null;
    if (!status.running) {
      engineOk = false;
      engineDetail = status.spawnError || "引擎已退出，请重新连接。";
      return;
    }
    engineOk = null;
    engineDetail = "正在校验引擎协议…";
    try {
      const result = await hello();
      const latest = await rpcStatus();
      if (!alive || attempt !== connectionAttempt) return;
      if (!latest.running || latest.generation !== status.generation) {
        engineOk = false;
        engineDetail = "连接已变化，请重新连接。";
        return;
      }
      const compatible = result.protocol === 1 && result.engine === "firesky-rust";
      engineWorkspace = result.workspace;
      regions = compatible ? result.regions : [];
      engineDetail = compatible
        ? `protocol ${result.protocol} · workspace ${result.workspace}`
        : "协议不匹配";
      if (compatible) {
        engineDetail = "正在读取服务端数据源配置…";
        const [syncSettings, camsStatus] = await Promise.all([
          rpcRequest("data_sync_settings").catch(() => null),
          rpcRequest("cams_credentials").catch(() => null),
        ]);
        if (!alive || attempt !== connectionAttempt) return;
        const serverConfig = parseServerSourceConfig(syncSettings, camsStatus);
        serverAerosolSource = serverConfig.aerosolSource;
        serverEcSource = serverConfig.ecSource;
        if (!aerosolManualOverride && serverConfig.aerosolSource) {
          aerosolSource = serverConfig.aerosolSource;
        }
        if (!ecManualOverride && serverConfig.ecSource) {
          ecSource = serverConfig.ecSource;
        }
      }
      engineOk = compatible;
      if (compatible) engineDetail = `protocol ${result.protocol} · workspace ${result.workspace}`;
    } catch (error) {
      if (!alive || attempt !== connectionAttempt) return;
      engineOk = false;
      engineDetail = describeError(error);
    }
  }

  async function reconnect(force = false) {
    if (reconnecting && !force) return;
    const seq = ++reconnectSeq;
    ++connectionAttempt;
    remoteEndpoint = getRemoteServerConfig().url;
    reconnecting = true;
    engineOk = null;
    engineDetail = "正在重连引擎…";
    try {
      const status = await rpcRestart();
      if (alive && seq === reconnectSeq) await verifyEngine(status);
    } catch (error) {
      if (alive && seq === reconnectSeq) {
        engineOk = false;
        engineDetail = describeError(error);
      }
    } finally {
      if (alive && seq === reconnectSeq) reconnecting = false;
    }
  }

  /** 浏览器无推送通道：定期探测状态，引擎退出/服务失联时降级徽章，恢复后走完整重连。 */
  async function heartbeat() {
    if (!alive || exiting || exitRequested || reconnecting) return;
    const seq = reconnectSeq;
    const attempt = connectionAttempt;
    try {
      const status = await rpcStatus();
      if (!alive || reconnecting || seq !== reconnectSeq || attempt !== connectionAttempt) return;
      if (!status.running) {
        if (engineOk === true) { ++connectionAttempt; engineOk = false; }
        if (engineOk === false) engineDetail = status.spawnError || "引擎已退出，请重新连接。";
        return;
      }
      if (status.generation > generation) { generation = status.generation; engineGeneration = status.generation; }
      if (engineOk === false) void reconnect();
    } catch {
      if (!alive || engineOk !== true || reconnecting || seq !== reconnectSeq || attempt !== connectionAttempt) return;
      ++connectionAttempt;
      engineOk = false;
      engineDetail = "引擎心跳失败，请检查服务。";
    }
  }

  async function restoreTask(request: RetryRequest, publication?: PublishedForecast): Promise<boolean> {
    if (forecastBusy || settingsBusy || engineOk !== true) return false;
    if (!parseRestoredRequest(request.kind, request.payload)) return false;
    const previousKind = workKind;
    const previousSource = ecSource;
    const previousAerosol = aerosolSource;
    const connection = engineGeneration;
    workKind = request.kind;
    await tick();
    if (forecastBusy || settingsBusy || engineOk !== true || connection !== engineGeneration) {
      workKind = previousKind;
      return false;
    }
    if (["ecmwf", "aws", "google"].includes(String(request.payload.ecmwf_source))) {
      ecSource = parseEcSource(request.payload.ecmwf_source);
    }
    if (["cams", "geos-fp"].includes(String(request.payload.aerosol_source))) {
      aerosolSource = parseAerosolSource(request.payload.aerosol_source);
    }
    if (publication ? workbench?.restorePublication(publication) : workbench?.restoreRequest(request.kind, request.payload)) {
      current = request.kind;
      return true;
    }
    ecSource = previousSource;
    aerosolSource = previousAerosol;
    workKind = previousKind;
    return false;
  }

  function canNavigate(view: ViewId) {
    return !forecastBusy || view === workKind || view === "settings" || view === "data" || view === "history";
  }

  function onKeydown(event: KeyboardEvent) {
    if (event.target instanceof HTMLElement && event.target.closest("dialog[open]")) return;
    if (event.key === "F5") { event.preventDefault(); desktopAction("refresh"); return; }
    if (!(event.ctrlKey || event.metaKey)) return;
    if (event.key.toLowerCase() === "k") { event.preventDefault(); desktopAction("search"); return; }
    if (event.key === ",") { event.preventDefault(); current = "settings"; return; }
    const index = Number(event.key) - 1;
    if (index >= 0 && index < nav.length) {
      event.preventDefault();
      if (canNavigate(nav[index].id)) current = nav[index].id;
    }
  }

  async function exitNow() {
    if (exiting) return;
    exiting = true; exitError = "";
    try { await quitDesktop(); }
    catch (error) { exitError = describeError(error); exiting = false; exitRequested = true; }
  }
  function requestExit() {
    if (exiting) return;
    if (forecastBusy || settingsBusy) { exitRequested = true; exitError = ""; }
    else void exitNow();
  }
  async function cancelAndExit() {
    if (exiting) return;
    exiting = true; exitError = "";
    try {
      await Promise.all([workbench?.cancelTask(), settingsView?.cancelTask()]);
      await quitDesktop();
    } catch (error) { exitError = describeError(error); exiting = false; }
  }
  function desktopAction(action: DesktopAction) {
    if (action === "quit") { requestExit(); return; }
    if (exiting || exitRequested) return;
    if (action === "cancel") {
      if (showMap) { showMap = false; return; }
      if (forecastBusy) void workbench?.cancelTask();
      if (settingsBusy) void settingsView?.cancelTask();
      return;
    }
    if (action === "refresh") {
      if (current === "data") dataView?.refresh();
      else if (current === "history") historyView?.refresh();
      return;
    }
    if (action === "search") {
      if (forecastBusy) return;
      current = "point";
      requestAnimationFrame(() => workbench?.focusSearch());
    } else if (nav.some((item) => item.id === action) && canNavigate(action as ViewId)) current = action as ViewId;
  }

  $effect(() => { if (current === "data") dataVisited = true; });
  $effect(() => { if (current === "history") historyVisited = true; });
  $effect(() => { if (current === "settings") settingsVisited = true; });
  $effect(() => { if (current === "point" || current === "regional" || current === "nowcast") workKind = current; });
  $effect(() => {
    document.documentElement.dataset.theme = dark ? "dark" : "light";
    try { localStorage.setItem("firesky.appearance", appearance); } catch { /* Optional preference storage. */ }
  });
  function handleManualEcSource(next: EcSource) {
    ecSource = parseEcSource(next);
    ecManualOverride = true;
    setSourceManualOverride(localStorage, EC_SOURCE_MANUAL_KEY, true);
  }
  function handleManualAerosolSource(next: AerosolSource) {
    aerosolSource = parseAerosolSource(next);
    aerosolManualOverride = true;
    setSourceManualOverride(localStorage, AEROSOL_SOURCE_MANUAL_KEY, true);
  }
  function adoptServerSources() {
    if (serverEcSource) ecSource = serverEcSource;
    if (serverAerosolSource) aerosolSource = serverAerosolSource;
    ecManualOverride = false;
    aerosolManualOverride = false;
    setSourceManualOverride(localStorage, EC_SOURCE_MANUAL_KEY, false);
    setSourceManualOverride(localStorage, AEROSOL_SOURCE_MANUAL_KEY, false);
  }

  $effect(() => { saveEcSource(localStorage, ecSource); });
  $effect(() => { saveAerosolSource(localStorage, aerosolSource); });
  $effect(() => { saveElevationSource(localStorage, elevationSource); });
  $effect(() => {
    if (!storageHydrated) return;
    try { localStorage.setItem("firesky.mapProvider", mapProvider); localStorage.setItem("firesky.mapBase", mapBase); } catch { /* Credentials remain in memory. */ }
  });
  $effect(() => { if (showMap) { mapVisited = true; mapDialog?.showModal(); } else mapDialog?.close(); });
  $effect(() => { if (exitRequested) exitDialog?.showModal(); else exitDialog?.close(); });
  $effect(() => {
    void mapProvider;
    void tdtKey;
    mapError = "";
  });

  onMount(() => {
    alive = true;
    const pulse = window.setInterval(() => { void heartbeat(); }, 4000);
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    systemDark = media.matches;
    const updateSystemTheme = () => { systemDark = media.matches; };
    media.addEventListener("change", updateSystemTheme);
    try {
      const value = localStorage.getItem("firesky.appearance");
      if (value === "system" || value === "light" || value === "dark") appearance = value;
      const savedProvider = localStorage.getItem("firesky.mapProvider");
      if (savedProvider === "openfreemap" || savedProvider === "tianditu") mapProvider = savedProvider;
      const savedBase = localStorage.getItem("firesky.mapBase");
      if (savedBase === "imagery" || savedBase === "vector" || savedBase === "terrain") mapBase = savedBase;
    } catch { /* Keep the system appearance when storage is unavailable. */ }
    storageHydrated = true;
    const listeners: Array<() => void> = [];
    const subscribe = async (subscription: Promise<() => void>) => {
      try {
        const unlisten = await subscription;
        if (alive) listeners.push(unlisten);
        else unlisten();
      } catch (error) {
        if (alive) subscriptionError = `事件订阅失败：${describeError(error)}`;
      }
    };
    void (async () => {
      await Promise.all([
        subscribe(onDesktopAction(desktopAction)),
        subscribe(onEngineStatus((status) => {
          if (!alive || status.generation < generation) return;
          generation = status.generation;
          engineGeneration = status.generation;
          if (!status.running) {
            ++connectionAttempt;
            engineOk = false;
            engineDetail = status.spawnError || "引擎已退出，请重新连接。";
          }
        })),
      ]);
      const mountSeq = reconnectSeq;
      const mountAttempt = connectionAttempt;
      try {
        const status = await rpcStatus();
        if (alive && !reconnecting && mountSeq === reconnectSeq && mountAttempt === connectionAttempt) {
          await verifyEngine(status);
        }
      } catch (error) {
        if (alive && !reconnecting && mountSeq === reconnectSeq && mountAttempt === connectionAttempt) {
          engineOk = false;
          engineDetail = describeError(error);
        }
      }
    })();
    return () => {
      alive = false;
      window.clearInterval(pulse);
      media.removeEventListener("change", updateSystemTheme);
      ++connectionAttempt;
      for (const unlisten of listeners) unlisten();
    };
  });
</script>

<svelte:window onkeydown={onKeydown} />

<div class="shell">
  {#if sidebarVisible}
    <aside class="sidebar">
      <div class="brand">
        <FireSkyMark size={28} class="brand-mark" />
        <div class="brand-text">
          <span class="brand-title">FireSky</span>
          <span class="brand-sub">朝晚霞观测台</span>
        </div>
      </div>
      <div class="nav-caption">观测工作台</div>
      <nav aria-label="主要导航">
        {#each primaryNav as item (item.id)}
          <button
            class="nav-item"
            class:active={current === item.id}
            aria-current={current === item.id ? "page" : undefined}
            aria-label={item.label}
            title={canNavigate(item.id) ? item.label : "当前有任务正在运行，请先等待完成或取消"}
            disabled={!canNavigate(item.id)}
            onclick={() => (current = item.id)}
          >
            <item.icon size={15} />
            <span class="nav-label">{item.label}</span>
            {#if current === item.id}<ChevronRight size={12} class="nav-chevron" />{/if}
          </button>
        {/each}
        <div class="nav-spacer"></div>
        <div class="nav-divider"></div>
        <button
          class="nav-item"
          class:active={current === "settings"}
          aria-current={current === "settings" ? "page" : undefined}
          aria-label="设置"
          title="设置"
          onclick={() => (current = "settings")}
        >
          <Settings size={15} />
          <span class="nav-label">设置</span>
          {#if current === "settings"}<ChevronRight size={12} class="nav-chevron" />{/if}
        </button>
      </nav>
      {#if engineOk === false || subscriptionError}
        <div class="engine-alert">
          <small title={subscriptionError || engineDetail}>{subscriptionError || engineDetail}</small>
          <div class="badge-actions">
            <button class="reconnect" disabled={reconnecting || forecastBusy} onclick={() => reconnect(true)}><RefreshCw size={11} />{reconnecting ? "重连中…" : "重连"}</button>
            <button class="reconnect" disabled={forecastBusy} onclick={() => { current = "settings"; }}><Settings size={11} />配置</button>
          </div>
        </div>
      {/if}
    </aside>
  {/if}

  <main class="content">
    <header class="topbar">
      <div class="topbar-left">
        <button
          type="button"
          class="toolbar-icon"
          title={sidebarVisible ? "隐藏侧栏" : "显示侧栏"}
          aria-label={sidebarVisible ? "隐藏侧栏" : "显示侧栏"}
          onclick={() => { sidebarVisible = !sidebarVisible; }}
        >
          <PanelLeft size={14} />
        </button>
        <div class="topbar-title">
          <h1>{activePage.label}</h1>
          {#if showsLocationSubtitle}<p>{subtitle}</p>{/if}
        </div>
      </div>
      <div class="topbar-meta">
        <button
          type="button"
          class="service-pill"
          class:ok={engineOk === true}
          class:bad={engineOk === false}
          title={engineOk === true ? `当前后端：${remoteEndpoint || "同源服务"}（点击修改）` : "点击前往设置配置 Rust 后端地址"}
          onclick={() => { current = "settings"; }}
        >
          <span class="pill-dot"></span>
          <Server size={12} />
          <span>{engineOk === null ? "连接服务中…" : engineOk ? remoteHostLabel : "引擎未连接"}</span>
        </button>
        <button
          type="button"
          class="toolbar-icon"
          title={appearanceHelp}
          aria-label={appearanceHelp}
          onclick={cycleAppearance}
        >
          {#if appearance === "light"}<Sun size={14} />
          {:else if appearance === "dark"}<Moon size={14} />
          {:else}<Contrast size={14} />{/if}
        </button>
      </div>
    </header>
    {#if engineOk === false || subscriptionError}
      <div class="mobile-engine-alert" role="alert">
        <span>{subscriptionError || engineDetail}</span>
        <div class="mobile-alert-actions">
          <button type="button" disabled={reconnecting || forecastBusy} onclick={() => reconnect(true)}><RefreshCw size={12} />{reconnecting ? "重连中…" : "重连"}</button>
          <button type="button" disabled={forecastBusy} onclick={() => { current = "settings"; }}><Settings size={12} />配置</button>
        </div>
      </div>
    {/if}
    {#if forecastBusy && current !== workKind}
      <div class="active-task-bar" role="status">
        <button title="返回当前任务" aria-label="返回当前任务" onclick={() => { current = workKind; }}>
          <ArrowLeft size={13} />
          <span>{forecastStatus} · {Math.round(forecastProgress)}%</span>
          <progress max="100" value={forecastProgress} aria-label="后台预测进度"></progress>
        </button>
        <button class="cancel-task" disabled={cancellingTask} title="取消当前预测任务" aria-label="取消当前预测任务" onclick={() => { cancellingTask = true; void workbench?.cancelTask(); }}>
          <Square size={12} />{cancellingTask ? "取消中…" : "取消"}
        </button>
      </div>
    {/if}
    <div class="workspace">
    <div hidden={current === "data" || current === "history" || current === "settings"}>
      <WorkbenchView bind:this={workbench} kind={workKind} online={engineOk === true} generation={engineGeneration} {regions} {ecSource} {aerosolSource} {elevationSource} {mapOptions} bind:spot onOpenMap={() => { showMap = true; }} onOpenSettings={() => { current = "settings"; }} onSwitchKind={(next) => { workKind = next; current = next; }} onBusy={(value, message, percent) => { forecastBusy = value; if (!value) cancellingTask = false; forecastStatus = message ?? "正在预测"; forecastProgress = percent ?? 0; }} />
    </div>
    {#if dataVisited}
      <div hidden={current !== "data"}>
        <DataView bind:this={dataView} online={engineOk === true} generation={engineGeneration} workspace={engineWorkspace} {spot} visible={current === "data"} onSettings={() => { settingsCategory = "data"; current = "settings"; }} />
      </div>
    {/if}
    {#if historyVisited}
      <div hidden={current !== "history"}>
        <TaskHistoryView bind:this={historyView} online={engineOk === true} generation={engineGeneration} visible={current === "history"} retryDisabled={forecastBusy || settingsBusy} onRestore={restoreTask} onRestoreResult={(publication) => restoreTask(publication.requestSnapshot, publication)} />
      </div>
    {/if}
    {#if settingsVisited}
      <div hidden={current !== "settings"}>
        <SettingsView bind:this={settingsView} bind:category={settingsCategory} visible={current === "settings"} {forecastBusy} onBusy={(value) => { settingsBusy = value; }} bind:provider={mapProvider} bind:tdtKey bind:base={mapBase} bind:appearance bind:ecSource bind:aerosolSource bind:elevationSource {serverAerosolSource} {serverEcSource} {ecManualOverride} {aerosolManualOverride} onManualEcSource={handleManualEcSource} onManualAerosolSource={handleManualAerosolSource} onAdoptServerSources={adoptServerSources} online={engineOk === true} generation={engineGeneration} {engineWorkspace} {engineBinary} onReconnect={() => reconnect(true)} {reconnecting} />
      </div>
    {/if}
    </div>
  </main>
</div>

<dialog bind:this={mapDialog} class="map-dialog" aria-labelledby="map-picker-title" oncancel={() => { showMap = false; }} onclose={() => { showMap = false; }}>
  <header><div><h2 id="map-picker-title">地图选点</h2><span class="coordinates">{spot.lat.toFixed(5)}°, {spot.lon.toFixed(5)}°</span></div><button onclick={() => { showMap = false; }}>完成</button></header>
  {#if mapVisited}<div class="persistent-map"><MapView {...mapOptions} {spot}
    onPick={(lat, lon) => { spot = { ...spot, lat, lon, name: "地图选点", metadataReady: false, metadataSource: undefined }; void tick().then(() => workbench?.fetchMetadata()); }}
    onReady={() => { mapState = ""; mapError = ""; }}
    onError={(error) => { if (error.kind === "initialization") mapState = "地图初始化失败"; if (error.kind !== "tiles") mapError = error.message; }} /></div>{/if}
  {#if mapState || mapError}<footer aria-live="polite">{mapState}{mapError ? ` · ${mapError}` : ""}</footer>{/if}
</dialog>

<dialog bind:this={exitDialog} class="exit-dialog" aria-labelledby="exit-title" oncancel={(event) => { event.preventDefault(); if (!exiting) exitRequested = false; }}>
  <h2 id="exit-title">退出 FireSky？</h2>
  <p>{exiting ? "正在等待任务结束并退出…" : "仍有下载或计算任务正在运行。取消任务需等待当前阶段结束；强制退出会中断未完成的工作。"}</p>
  {#if exitError}<p class="error" role="alert">{exitError}</p>{/if}
  <footer>
    <button disabled={exiting} onclick={() => { exitRequested = false; }}>继续运行</button>
    <button disabled={exiting} onclick={cancelAndExit}>取消任务并退出</button>
    <button class="destructive" disabled={exiting} onclick={exitNow}>强制退出</button>
  </footer>
</dialog>

<style>
  .shell { display: flex; width: 100%; height: 100%; }
  .sidebar {
    display: flex;
    flex-direction: column;
    flex: 0 0 176px;
    min-width: 0;
    padding: 18px 10px 12px;
    border-right: 1px solid var(--fs-border);
    background: var(--fs-sidebar);
    backdrop-filter: blur(26px) saturate(135%);
    -webkit-backdrop-filter: blur(26px) saturate(135%);
    box-shadow: inset -1px 0 0 var(--fs-edge);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 4px 4px 16px;
    color: var(--fs-ink);
  }
  .brand :global(.brand-mark) {
    width: 28px;
    height: 28px;
    flex: 0 0 28px;
    border-radius: 7px;
    box-shadow: 0 3px 10px rgba(15, 41, 77, 0.22);
  }
  .brand-text { display: flex; flex-direction: column; gap: 1px; min-width: 0; }
  .brand-title { font-size: 15px; font-weight: 650; letter-spacing: 0; line-height: 1.15; }
  .brand-sub { font-size: 10px; font-weight: 500; color: var(--fs-ink2); line-height: 1.25; }
  .nav-caption { padding: 0 6px 6px; font-size: 10px; font-weight: 600; color: var(--fs-ink2); }
  nav { display: flex; flex-direction: column; flex: 1; gap: 2px; }
  .nav-spacer { flex: 1; min-height: 12px; }
  .nav-divider { height: 1px; margin: 4px 4px 8px; background: var(--fs-border); opacity: 0.7; }
  .nav-item {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 34px;
    padding: 0 9px;
    border: 0;
    border-radius: 8px;
    cursor: pointer;
    text-align: left;
    font: inherit;
    font-size: 12.5px;
    color: var(--fs-ink2);
    background: transparent;
    transition: background 0.15s, color 0.15s;
  }
  .nav-item :global(svg) { flex-shrink: 0; }
  .nav-label { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .nav-item :global(.nav-chevron) { color: var(--fs-accent); opacity: 0.85; }
  .nav-item:disabled { opacity: .5; cursor: default; }
  .nav-item:hover { background: var(--fs-hover); color: var(--fs-ink); }
  .nav-item.active {
    background: var(--fs-selection);
    color: var(--fs-ink);
    font-weight: 600;
  }
  .nav-item.active::before {
    content: "";
    position: absolute;
    left: 2px;
    top: 50%;
    transform: translateY(-50%);
    width: 3px;
    height: 16px;
    border-radius: 999px;
    background: var(--fs-accent);
  }
  .nav-item.active :global(svg:first-child) { color: var(--fs-accent); }
  .engine-alert { min-width: 0; margin-top: 8px; padding: 8px; border-radius: 9px; border: 1px solid color-mix(in srgb, var(--fs-accent) 30%, var(--fs-border)); background: var(--fs-accent-soft); }
  .engine-alert small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 10px; color: var(--fs-ink2); }
  .badge-actions { display: flex; gap: 6px; margin-top: 6px; }
  .reconnect { flex: 1; display: inline-flex; align-items: center; justify-content: center; gap: 4px; padding: 4px 6px; border: 1px solid var(--fs-border); border-radius: 7px; color: var(--fs-ink); background: var(--fs-control); cursor: pointer; font: inherit; font-size: 10px; }
  .reconnect:disabled { cursor: wait; opacity: 0.6; }
  .content { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .topbar {
    display: flex;
    flex: 0 0 46px;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 6px 14px;
    border-bottom: 1px solid var(--fs-border);
    background: var(--fs-toolbar);
    backdrop-filter: blur(22px) saturate(130%);
    -webkit-backdrop-filter: blur(22px) saturate(130%);
  }
  .topbar-left { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .topbar-title { min-width: 0; }
  .topbar h1 { margin: 0; font-size: 16px; line-height: 1.2; font-weight: 650; }
  .topbar p { margin: 1px 0 0; font-size: 10.5px; color: var(--fs-ink2); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .topbar-meta { display: flex; align-items: center; gap: 8px; flex-shrink: 0; }
  .toolbar-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: 7px;
    background: var(--fs-hover);
    color: var(--fs-ink2);
    cursor: pointer;
    flex-shrink: 0;
    transition: background 0.15s, color 0.15s;
  }
  .toolbar-icon:hover { background: var(--fs-selection); color: var(--fs-ink); }
  .service-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px;
    border-radius: 999px;
    border: 1px solid var(--fs-border);
    background: var(--fs-surface);
    color: var(--fs-ink2);
    font: inherit;
    font-size: 11px;
    font-weight: 500;
    cursor: pointer;
    max-width: 210px;
    transition: background 0.15s, border-color 0.15s, color 0.15s;
  }
  .service-pill span:last-child { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .service-pill:hover:not(:disabled) { background: var(--fs-surface-strong); color: var(--fs-ink); }
  .service-pill.bad {
    border-color: color-mix(in srgb, var(--fs-accent) 42%, var(--fs-border));
    background: var(--fs-accent-soft);
    color: var(--fs-accent);
    font-weight: 600;
  }
  .pill-dot { width: 6px; height: 6px; border-radius: 50%; background: var(--fs-ink2); flex-shrink: 0; }
  .service-pill.ok .pill-dot { background: var(--fs-success); }
  .service-pill.bad .pill-dot { background: var(--fs-accent); }
  .coordinates { font-family: ui-monospace, SFMono-Regular, Consolas, monospace; font-variant-numeric: tabular-nums; }
  .workspace { flex: 1; min-height: 0; overflow: auto; }
  .mobile-engine-alert { display: none; }
  .active-task-bar { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 5px 14px; border-bottom: 1px solid var(--fs-border); background: var(--fs-accent-soft); }
  .active-task-bar button { display: inline-flex; align-items: center; gap: 8px; min-width: 0; padding: 4px 0; border: 0; background: transparent; color: var(--fs-ink); font: inherit; font-size: 11px; cursor: pointer; }
  .active-task-bar button span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-variant-numeric: tabular-nums; }
  .active-task-bar progress { width: 72px; height: 4px; accent-color: var(--fs-accent); flex-shrink: 0; }
  .active-task-bar button:hover:enabled { color: var(--fs-accent); }
  .active-task-bar .cancel-task { flex-shrink: 0; }
  .active-task-bar .cancel-task:disabled { opacity: 0.6; cursor: wait; }
  .workspace > div:not([hidden]) { height: 100%; min-height: 100%; }
  .map-dialog { width: min(900px, calc(100vw - 28px)); height: min(620px, calc(100dvh - 28px)); max-width: none; max-height: none; margin: auto; padding: 0; border: 1px solid var(--fs-border); border-radius: 16px; color: var(--fs-ink); background: var(--fs-bg-strong); box-shadow: 0 24px 80px #0003, 0 0 0 1px #00000008; overflow: hidden; }
  .map-dialog[open] { display: flex; flex-direction: column; }
  .map-dialog::backdrop { background: #0005; backdrop-filter: blur(4px); -webkit-backdrop-filter: blur(4px); }
  .map-dialog header { display: flex; flex: 0 0 auto; justify-content: space-between; align-items: center; padding: 14px 16px; gap: 12px; border-bottom: 1px solid var(--fs-border); }
  .map-dialog h2 { font-size: 14px; margin: 0 0 4px; }
  .map-dialog .coordinates { font-size: 10px; color: var(--fs-ink2); }
  .map-dialog header button { min-height: 30px; padding: 5px 12px; color: var(--fs-ink); border: 1px solid var(--fs-border); border-radius: 8px; background: var(--fs-surface-strong); font: inherit; cursor: pointer; }
  .persistent-map { display: flex; flex: 1; min-height: 0; }
  .map-dialog footer { flex: 0 0 auto; padding: 6px 12px; font-size: 10px; color: var(--fs-ink2); overflow-wrap: anywhere; }
  .exit-dialog { width: min(480px, calc(100vw - 28px)); padding: 24px; margin: auto; border: 1px solid var(--fs-control-border); border-radius: 16px; background: var(--fs-bg-strong); color: var(--fs-ink); box-shadow: 0 16px 56px #0004; }
  .exit-dialog::backdrop { background: #0005; backdrop-filter: blur(4px); -webkit-backdrop-filter: blur(4px); }
  .exit-dialog h2 { margin: 0 0 12px; font-size: 18px; }
  .exit-dialog p { font-size: 12px; line-height: 1.7; }
  .exit-dialog footer { display: flex; justify-content: flex-end; flex-wrap: wrap; gap: 8px; margin-top: 20px; }
  .exit-dialog button { min-height: 32px; border: 1px solid var(--fs-control-border); border-radius: 8px; padding: 6px 12px; background: var(--fs-control); color: var(--fs-ink); font: inherit; cursor: pointer; }
  .exit-dialog button:disabled { opacity: .5; cursor: wait; }
  .exit-dialog .error { color: var(--fs-error); }
  .exit-dialog .destructive { background: var(--fs-error); color: #ffffff; border-color: transparent; font-weight: 600; }
  @media (max-width: 700px) {
    .shell { flex-direction: column; }
    .sidebar {
      order: 2;
      flex: 0 0 auto;
      width: 100%;
      flex-direction: row;
      padding: 4px 6px calc(4px + env(safe-area-inset-bottom, 0px));
      border-right: 0;
      border-top: 1px solid var(--fs-border);
      box-shadow: inset 0 1px 0 var(--fs-edge);
    }
    .brand, .nav-caption, .nav-spacer, .nav-divider, .engine-alert, .topbar-left .toolbar-icon { display: none; }
    nav { flex-direction: row; justify-content: space-around; gap: 2px; width: 100%; }
    .nav-item {
      flex: 1 1 0;
      flex-direction: column;
      justify-content: center;
      gap: 2px;
      min-height: 44px;
      min-width: 0;
      padding: 4px 2px;
      text-align: center;
    }
    .nav-label { flex: 0 0 auto; font-size: 10px; max-width: 100%; }
    .nav-item.active::before {
      left: 50%;
      top: 0;
      transform: translateX(-50%);
      width: 20px;
      height: 2.5px;
    }
    .nav-item :global(.nav-chevron) { display: none; }
    .topbar { padding: 6px 12px; }
    .service-pill { max-width: 144px; padding: 4px 8px; }
    .mobile-engine-alert {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
      padding: 8px 12px;
      border-bottom: 1px solid color-mix(in srgb, var(--fs-accent) 30%, var(--fs-border));
      background: var(--fs-accent-soft);
      font-size: 11px;
      color: var(--fs-ink);
    }
    .mobile-engine-alert span { min-width: 0; overflow-wrap: anywhere; }
    .mobile-alert-actions { display: flex; gap: 6px; flex-shrink: 0; }
    .mobile-alert-actions button {
      display: inline-flex;
      align-items: center;
      gap: 4px;
      min-height: 36px;
      padding: 4px 10px;
      border: 1px solid var(--fs-border);
      border-radius: 8px;
      background: var(--fs-control);
      color: var(--fs-ink);
      font: inherit;
      font-size: 11px;
      cursor: pointer;
    }
  }
  @media (pointer: coarse) {
    .nav-item { min-height: 44px; }
    .toolbar-icon { width: 44px; height: 44px; }
    .service-pill { min-height: 36px; }
  }
</style>
