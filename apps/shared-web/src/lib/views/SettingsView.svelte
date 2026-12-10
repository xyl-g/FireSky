<script lang="ts">
  import { onDestroy, tick, untrack } from "svelte";
  import { KeyRound, Map, Check, Palette, Database, RefreshCw, CircleCheck, Cpu, HardDrive, Save, Link2, Plug, Wrench, ArrowRightCircle, Server, Eye, EyeOff } from "@lucide/svelte";
  import type { BaseId, SourceId } from "../map-grid";
  import {
    clearRemoteServerConfig,
    getRemoteServerConfig,
    isMixedContentBlocked,
    parsePairingUri,
    rpcRequest,
    setRemoteServerConfig,
    testRemoteServerConnection,
  } from "../ipc";
  import { camsConfiguration, camsDescription, parseAerosolSource, parseEcSource, type AerosolSource, type CamsConfiguration, type EcSource, type ElevationSource } from "../settings-state";
  import { selectionKeydown } from "../selection-keyboard";
  import DownloadProbe from "./DownloadProbe.svelte";
  import ServiceActivity from "./ServiceActivity.svelte";

  let {
    provider = $bindable("openfreemap"), tdtKey = $bindable(""), base = $bindable("vector"),
    appearance = $bindable("system"), ecSource = $bindable("ecmwf"), aerosolSource = $bindable("cams"), elevationSource = $bindable("auto"),
    serverAerosolSource = null, serverEcSource = null,
    ecManualOverride = false, aerosolManualOverride = false,
    onManualEcSource, onManualAerosolSource, onAdoptServerSources,
    online = false, engineWorkspace = "", engineBinary = "", onReconnect = () => {},
    reconnecting = false, generation = 0, forecastBusy = false,
    category = $bindable<"general" | "data" | "advanced">("general"), visible = true, onBusy = () => {},
  }: {
    provider?: SourceId; tdtKey?: string; base?: BaseId;
    appearance?: "system" | "light" | "dark"; ecSource?: EcSource; aerosolSource?: AerosolSource; elevationSource?: ElevationSource;
    serverAerosolSource?: AerosolSource | null; serverEcSource?: EcSource | null;
    ecManualOverride?: boolean; aerosolManualOverride?: boolean;
    onManualEcSource?: (value: EcSource) => void; onManualAerosolSource?: (value: AerosolSource) => void; onAdoptServerSources?: () => void;
    online?: boolean; engineWorkspace?: string; engineBinary?: string;
    onReconnect?: () => Promise<void> | void; reconnecting?: boolean; generation?: number; forecastBusy?: boolean;
    category?: "general" | "data" | "advanced"; visible?: boolean; onBusy?: (busy: boolean) => void;
  } = $props();

  let probeView: DownloadProbe | undefined;
  export async function cancelTask() { await probeView?.cancelTask(); }

  const initialRemote = getRemoteServerConfig();
  let activeRemoteUrl = $state(initialRemote.url);
  let remoteUrlDraft = $state(initialRemote.url);
  let remoteTokenDraft = $state(initialRemote.token);
  let showToken = $state(false);
  let pairingDraft = $state("");
  let remoteTesting = $state(false);
  let remoteMessage = $state("");
  let remoteFailed = $state(false);
  const isRemoteMode = $derived(Boolean(activeRemoteUrl.trim()));
  const mixedContentWarning = $derived(
    typeof window !== "undefined" && isMixedContentBlocked(window.location.protocol, remoteUrlDraft.trim()),
  );
  let cams = $state<CamsConfiguration | null>(null);
  let camsLoading = $state(false);
  let camsMessage = $state("");
  let camsFailed = $state(false);
  type RetentionValue = number | null;
  type RetentionSettings = {
    gfs_cycles: RetentionValue;
    ecmwf_cycles: RetentionValue;
    cams_cycles: RetentionValue;
    satellite_days: RetentionValue;
    report_days: RetentionValue;
    map_days: RetentionValue;
  };
  const emptyRetention = (): RetentionSettings => ({
    gfs_cycles: null, ecmwf_cycles: null, cams_cycles: null,
    satellite_days: null, report_days: null, map_days: null,
  });
  let retention = $state<RetentionSettings>(emptyRetention());
  let retentionLoading = $state(false);
  let retentionMessage = $state("");
  let retentionFailed = $state(false);
  let camsRevision = 0;
  let retentionRevision = 0;
  let remoteActionSeq = 0;
  let alive = true;
  const appearanceSubtitle = $derived(appearance === "light" ? "浅色" : appearance === "dark" ? "深色" : "跟随系统");
  const ecSourceLabel = $derived(ecSource === "aws" ? "AWS 镜像" : ecSource === "google" ? "Google 镜像" : "ECMWF 官方");

  function submitPairing() {
    if (!pairingDraft.trim() || remoteTesting || reconnecting) return;
    const seq = ++remoteActionSeq;
    try {
      const parsed = parsePairingUri(pairingDraft);
      remoteUrlDraft = parsed.url;
      remoteTokenDraft = parsed.token;
      pairingDraft = "";
      remoteFailed = false;
      remoteMessage = "已识别配对信息，正在测试连接…";
      remoteTesting = true;
      void testRemoteServerConnection(parsed)
        .then(async (res) => {
          if (!alive || seq !== remoteActionSeq) return;
          const saved = setRemoteServerConfig(parsed);
          activeRemoteUrl = saved.url;
          remoteUrlDraft = saved.url;
          remoteTokenDraft = saved.token;
          remoteFailed = false;
          remoteMessage = res.workspace
            ? `连接测试通过（${res.workspace}），正在连接…`
            : "连接测试通过，正在连接…";
          remoteTesting = false;
          await onReconnect();
          await tick();
          if (!alive || seq !== remoteActionSeq) return;
          remoteFailed = !online;
          remoteMessage = online
            ? (res.workspace ? `已自动保存并连接：${res.workspace}` : "连接测试通过，已自动保存并连接。")
            : "配对测试已通过，但连接未就绪，请检查服务状态或令牌。";
        })
        .catch((err) => {
          if (!alive || seq !== remoteActionSeq) return;
          remoteFailed = true;
          remoteMessage = err instanceof Error ? err.message : String(err);
        })
        .finally(() => {
          if (alive && seq === remoteActionSeq) remoteTesting = false;
        });
    } catch (err) {
      remoteFailed = true;
      remoteMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function saveAndConnect() {
    const seq = ++remoteActionSeq;
    try {
      const saved = setRemoteServerConfig({ url: remoteUrlDraft, token: remoteTokenDraft });
      activeRemoteUrl = saved.url;
      remoteUrlDraft = saved.url;
      remoteTokenDraft = saved.token;
      remoteFailed = false;
      remoteMessage = saved.url ? `已保存远端地址 ${saved.url}，正在连接…` : "已切换为同源服务，正在连接…";
      await onReconnect();
      await tick();
      if (!alive || seq !== remoteActionSeq) return;
      if (online) {
        remoteFailed = false;
        remoteMessage = saved.url ? `已连接到远端服务 ${saved.url}` : "已连接到同源服务。";
      } else {
        remoteFailed = true;
        remoteMessage = "已保存配置，但连接服务失败，请检查地址或令牌。";
      }
    } catch (err) {
      if (!alive || seq !== remoteActionSeq) return;
      remoteFailed = true;
      remoteMessage = err instanceof Error ? err.message : String(err);
    }
  }

  async function refreshCams() {
    if (!online) return;
    const current = ++camsRevision;
    camsLoading = true;
    camsMessage = "";
    camsFailed = false;
    try {
      const result = await rpcRequest("cams_credentials");
      if (alive && current === camsRevision) cams = camsConfiguration(result);
    } catch {
      if (alive && current === camsRevision) {
        cams = null;
        camsMessage = "无法读取本地 CAMS 配置，请重新检查。";
        camsFailed = true;
      }
    } finally {
      if (alive && current === camsRevision) camsLoading = false;
    }
  }

  async function refreshRetention() {
    if (!online) return;
    const current = ++retentionRevision;
    retentionLoading = true;
    retentionMessage = "";
    retentionFailed = false;
    try {
      const result = await rpcRequest<{ settings?: Partial<RetentionSettings> }>("retention_settings");
      const settings = result.settings ?? {};
      if (alive && current === retentionRevision) {
        retention = {
          gfs_cycles: typeof settings.gfs_cycles === "number" ? settings.gfs_cycles : null,
          ecmwf_cycles: typeof settings.ecmwf_cycles === "number" ? settings.ecmwf_cycles : null,
          cams_cycles: typeof settings.cams_cycles === "number" ? settings.cams_cycles : null,
          satellite_days: typeof settings.satellite_days === "number" ? settings.satellite_days : null,
          report_days: typeof settings.report_days === "number" ? settings.report_days : null,
          map_days: typeof settings.map_days === "number" ? settings.map_days : null,
        };
      }
    } catch {
      if (alive && current === retentionRevision) {
        retentionMessage = "无法读取保留策略，请检查服务工作区的写入权限。";
        retentionFailed = true;
      }
    } finally {
      if (alive && current === retentionRevision) retentionLoading = false;
    }
  }

  $effect(() => {
    const connected = online;
    const connection = generation;
    void connection;
    ++camsRevision;
    ++retentionRevision;
    cams = null;
    camsMessage = "";
    camsLoading = false;
    retention = emptyRetention();
    retentionMessage = "";
    retentionFailed = false;
    if (connected) untrack(() => { void refreshCams(); });
    if (connected) untrack(() => { void refreshRetention(); });
  });
  onDestroy(() => { alive = false; ++camsRevision; ++retentionRevision; });
</script>

<div class="settings-shell">
  <!-- 对齐 macOS WorkbenchSettingsViews.swift 顶部居中胶囊分类栏 -->
  <div class="category-bar" role="tablist" aria-label="设置分类">
    <div class="category-capsule">
      <button role="tab" id="settings-tab-general" aria-controls="settings-panel" tabindex={category === "general" ? 0 : -1} aria-selected={category === "general"} class:active={category === "general"} onkeydown={selectionKeydown} onclick={() => { category = "general"; }}>
        <Palette size={13} /><span>通用</span>
      </button>
      <button role="tab" id="settings-tab-data" aria-controls="settings-panel" tabindex={category === "data" ? 0 : -1} aria-selected={category === "data"} class:active={category === "data"} onkeydown={selectionKeydown} onclick={() => { category = "data"; }}>
        <HardDrive size={13} /><span>数据</span>
      </button>
      <button role="tab" id="settings-tab-advanced" aria-controls="settings-panel" tabindex={category === "advanced" ? 0 : -1} aria-selected={category === "advanced"} class:active={category === "advanced"} onkeydown={selectionKeydown} onclick={() => { category = "advanced"; }}>
        <Wrench size={13} /><span>高级</span>
      </button>
    </div>
  </div>

  <div class="settings-view" id="settings-panel" role="tabpanel" aria-labelledby={`settings-tab-${category}`} tabindex="0">
    {#if category === "general"}
      <header class="section-intro">
        <h2>外观与通用</h2>
        <p>本机显示偏好、地图底图与远端 Rust 服务连接</p>
      </header>

      <!-- 对齐 macOS settingsStatusSummary 四格运行状态摘要卡 -->
      <section class="card summary-card" aria-label="运行状态摘要">
        <div class="summary-head">
          <strong>运行状态摘要</strong>
          <button type="button" class="link-btn" onclick={() => { category = "data"; }}>
            管理数据源与保留 <ArrowRightCircle size={13} />
          </button>
        </div>
        <div class="status-grid">
          <div class="status-tile">
            <span>后端连接</span>
            <div><i class:healthy={online}></i><strong>{online ? "已连接" : "未连接"}</strong></div>
          </div>
          <div class="status-tile">
            <span>AOD 数据源</span>
            <div><i class:healthy={aerosolSource === "geos-fp" || !!cams?.configured}></i><strong>{aerosolSource === "geos-fp" ? "GEOS-FP" : "CAMS ADS"}</strong></div>
          </div>
          <div class="status-tile">
            <span>EC 下载源</span>
            <div><i class="healthy"></i><strong>{ecSourceLabel}</strong></div>
          </div>
          <div class="status-tile">
            <span>地图底图</span>
            <div><i class="healthy"></i><strong>OpenStreetMap</strong></div>
          </div>
        </div>
      </section>

      <div class="group-label">远端服务与配对（Cloudflare Tunnel / 局域网）</div>
      <section class="card featured" aria-labelledby="engine-settings">
        <h2 id="engine-settings"><Server size={16} />Rust 服务与远端连接</h2>
        <div class="remote-box">
          <div class="credential-row">
            <label for="pairing-uri">一键粘贴配对链接<span>验证通过后自动保存并连接</span></label>
            <form class="inline-field" onsubmit={(event) => { event.preventDefault(); submitPairing(); }}>
              <input
                id="pairing-uri"
                type="text"
                bind:value={pairingDraft}
                placeholder="粘贴桌面端复制的配对链接"
                autocomplete="off"
                spellcheck={false}
              />
              <button
                type="submit"
                disabled={!pairingDraft.trim() || remoteTesting || reconnecting}
              ><Link2 size={14} />解析并连接</button>
            </form>
          </div>
          <div class="credential-row">
            <label for="remote-url">远端服务地址<span>留空使用当前同源服务</span></label>
            <input
              id="remote-url"
              type="url"
              bind:value={remoteUrlDraft}
              placeholder="填写 Cloudflare Tunnel HTTPS 地址"
              autocomplete="off"
              spellcheck={false}
            />
          </div>
          {#if mixedContentWarning}
            <p class="error" role="alert">当前页面为 HTTPS，浏览器会拦截局域网纯 HTTP 请求；请填写 Cloudflare Tunnel 的 HTTPS 地址。</p>
          {/if}
          <div class="credential-row">
            <label for="remote-token">访问令牌（Bearer）<span>保存在当前浏览器 localStorage</span></label>
            <div class="inline-field">
              <input
                id="remote-token"
                type={showToken ? "text" : "password"}
                bind:value={remoteTokenDraft}
                placeholder="粘贴 Mac 桌面端生成的访问令牌"
                autocomplete="off"
                spellcheck={false}
              />
              <button
                type="button"
                class="icon-button"
                title={showToken ? "隐藏令牌" : "显示令牌"}
                aria-label={showToken ? "隐藏令牌" : "显示令牌"}
                aria-pressed={showToken}
                onclick={() => { showToken = !showToken; }}
              >{#if showToken}<EyeOff size={15} />{:else}<Eye size={15} />{/if}</button>
            </div>
          </div>
          <p class="muted persistence-hint">远端服务地址与访问令牌保存在当前浏览器的本地存储（localStorage）中，刷新页面不会丢失；清除站点数据或点击「恢复默认连接」后，将使用站点的默认服务配置。</p>
          <div class="actions">
            <button
              type="button"
              disabled={remoteTesting || reconnecting}
              onclick={async () => {
                const seq = ++remoteActionSeq;
                const restored = clearRemoteServerConfig();
                remoteUrlDraft = restored.url;
                remoteTokenDraft = restored.token;
                pairingDraft = "";
                activeRemoteUrl = restored.url;
                remoteFailed = false;
                remoteMessage = "已恢复默认服务，正在重新连接…";
                await onReconnect();
                await tick();
                if (alive && seq === remoteActionSeq) {
                  remoteFailed = !online;
                  remoteMessage = online ? "已恢复并连接默认服务。" : "已恢复默认服务，但连接未就绪。";
                }
              }}
            >恢复默认连接</button>
            <div class="button-group">
              <button
                type="button"
                disabled={remoteTesting}
                onclick={() => {
                  const seq = ++remoteActionSeq;
                  remoteTesting = true;
                  remoteFailed = false;
                  remoteMessage = "正在测试连接…";
                  void testRemoteServerConnection({ url: remoteUrlDraft, token: remoteTokenDraft })
                    .then((res) => {
                      if (!alive || seq !== remoteActionSeq) return;
                      remoteFailed = false;
                      remoteMessage = res.workspace ? `连接成功：${res.workspace}` : "连接成功（FireSky 服务在线）。";
                    })
                    .catch((err) => {
                      if (!alive || seq !== remoteActionSeq) return;
                      remoteFailed = true;
                      remoteMessage = err instanceof Error ? err.message : String(err);
                    })
                    .finally(() => {
                      if (alive && seq === remoteActionSeq) remoteTesting = false;
                    });
                }}
              ><Plug size={14} />{remoteTesting ? "测试中…" : "测试连接"}</button>
              <button
                type="button"
                class="primary"
                disabled={remoteTesting || reconnecting}
                onclick={() => { void saveAndConnect(); }}
              ><Check size={14} />保存并连接</button>
            </div>
          </div>
          {#if remoteMessage}<p class:error={remoteFailed} role="status">{remoteMessage}</p>{/if}
        </div>
      </section>

      <div class="group-label">界面</div>
      <section class="card grouped-rows" aria-labelledby="appearance-settings">
        <div class="icon-row">
          <div class="icon-badge"><Palette size={15} /></div>
          <div class="row-copy">
            <strong id="appearance-settings">外观</strong>
            <span>{appearanceSubtitle}</span>
          </div>
          <div class="segmented" role="group" data-segmented aria-label="主题">
            <button type="button" class:active={appearance === "light"} aria-pressed={appearance === "light"} onkeydown={selectionKeydown} onclick={() => { appearance = "light"; }}>浅色</button>
            <button type="button" class:active={appearance === "dark"} aria-pressed={appearance === "dark"} onkeydown={selectionKeydown} onclick={() => { appearance = "dark"; }}>深色</button>
            <button type="button" class:active={appearance === "system"} aria-pressed={appearance === "system"} onkeydown={selectionKeydown} onclick={() => { appearance = "system"; }}>跟随系统</button>
          </div>
        </div>
        <div class="row-divider"></div>
        <div class="icon-row">
          <div class="icon-badge"><Map size={15} /></div>
          <div class="row-copy">
            <strong>地图底图</strong>
            <span>OpenStreetMap · OpenFreeMap 全球矢量底图，免 Key 直连，自动跟随浅/深色主题</span>
          </div>
          <span class="chip-pill">免 Key</span>
        </div>
      </section>

    {:else if category === "data"}
      <header class="section-intro">
        <h2>数据与保留</h2>
        <p>下载源、Copernicus ADS 凭据状态与缓存保留策略</p>
      </header>

      <section class="card" aria-labelledby="source-settings">
        <h2 id="source-settings"><Database size={16} />下载源</h2>
        <div class="setting-row">
          <label for="ec-source">EC 下载源</label>
          <select id="ec-source" value={ecSource} disabled={forecastBusy} onchange={(e) => { const next = parseEcSource(e.currentTarget.value); if (onManualEcSource) onManualEcSource(next); else ecSource = next; }}>
            <option value="ecmwf">ECMWF 官方</option><option value="aws">AWS 欧洲镜像</option><option value="google">Google Cloud 镜像</option>
          </select>
        </div>
        <div class="setting-row">
          <label for="aerosol-source">AOD 数据来源</label>
          <select id="aerosol-source" value={aerosolSource} disabled={forecastBusy} onchange={(e) => { const next = parseAerosolSource(e.currentTarget.value); if (onManualAerosolSource) onManualAerosolSource(next); else aerosolSource = next; }}>
            <option value="cams">CAMS · Copernicus ADS</option><option value="geos-fp">NASA GEOS-FP（免密钥直连）</option>
          </select>
        </div>
        {#if forecastBusy}
          <p class="notice" role="status">预测运行中，完成后可切换数据源。</p>
        {/if}
        {#if ecManualOverride || aerosolManualOverride || (serverAerosolSource && serverAerosolSource !== aerosolSource) || (serverEcSource && serverEcSource !== ecSource)}
          <div class="setting-row">
            <span class="muted">当前使用浏览器数据源选择。服务端默认：AOD {serverAerosolSource === "geos-fp" ? "GEOS-FP" : serverAerosolSource === "cams" ? "CAMS" : "未设"}{serverEcSource ? ` · EC ${serverEcSource.toUpperCase()}` : ""}</span>
            <button type="button" disabled={forecastBusy || !online || (!serverAerosolSource && !serverEcSource)} onclick={() => onAdoptServerSources?.()}><RefreshCw size={13} />跟随服务端配置</button>
          </div>
        {:else if serverAerosolSource || serverEcSource}
          <p class="muted">当前已跟随服务端默认数据源配置。</p>
        {/if}
        <p class="muted">海拔默认使用本地 SRTM 瓦片，未下载时自动走 open-meteo 在线查询；地形瓦片下载由桌面端管理。观测点会显示实际来源。</p>
        <p class="muted">GFS · NOAA NOMADS；CAMS 需 ADS 凭据，GEOS-FP · NASA HTTPS 免密钥直连。</p>
      </section>

      <section class="card" aria-labelledby="cams-settings">
        <h2 id="cams-settings"><KeyRound size={16} />CAMS · Copernicus ADS</h2>
        <div class="configuration-status">
          {#if cams?.configured}<CircleCheck size={17} class="success" />{:else}<KeyRound size={17} />{/if}
          <p role="status">{camsLoading ? "正在检查本地 CAMS 配置…" : camsDescription(cams)}</p>
          <button class="icon-button" type="button" title="重新检查 CAMS 配置" aria-label="重新检查 CAMS 配置" disabled={!online || camsLoading} onclick={refreshCams}><RefreshCw size={15} class={camsLoading ? "spinning" : ""} /></button>
        </div>
        <p class="notice">CAMS 凭据由服务端配置，浏览器不提供凭据写入。修改服务端配置后需重新启动 Rust 服务。</p>
        {#if camsMessage}<p class:error={camsFailed} role="status">{camsMessage}</p>{/if}
        <details class="tutorial">
          <summary>配置教程</summary>
          <ol>
            <li><strong>注册并登录 ADS</strong><span>使用 ECMWF 账号登录 Atmosphere Data Store。</span><a href="https://ads.atmosphere.copernicus.eu/" target="_blank" rel="noreferrer">打开 ADS</a></li>
            <li><strong>复制 Personal Access Token</strong><span>在官方 API 配置页复制 Token，不要粘贴 url 或整段配置。</span><a href="https://ads.atmosphere.copernicus.eu/how-to-api" target="_blank" rel="noreferrer">获取 Token</a></li>
            <li><strong>接受 CAMS 数据集条款</strong><span>在数据集 Download 页接受 Terms of Use，完成网页端授权。</span><a href="https://ads.atmosphere.copernicus.eu/datasets/cams-global-atmospheric-composition-forecasts?tab=download" target="_blank" rel="noreferrer">打开数据集</a></li>
            <li><strong>配置 Rust 服务的 CAMS 凭据</strong><span>配置检查不代表 Token 已通过实际下载验证。</span></li>
          </ol>
        </details>
      </section>

      <section class="card" aria-labelledby="retention-settings">
        <h2 id="retention-settings"><HardDrive size={16} />存储与保留</h2>
        <p class="muted">当前展示服务端保留策略；修改请在桌面端设置中操作。未设置表示不自动清理该类数据。</p>
        <div class="retention-grid">
          <label for="gfs-retention">GFS 周期数<input id="gfs-retention" type="number" placeholder="未设置" value={retention.gfs_cycles ?? ""} readonly /></label>
          <label for="ec-retention">EC 周期数<input id="ec-retention" type="number" placeholder="未设置" value={retention.ecmwf_cycles ?? ""} readonly /></label>
          <label for="cams-retention">CAMS 周期数<input id="cams-retention" type="number" placeholder="未设置" value={retention.cams_cycles ?? ""} readonly /></label>
          <label for="satellite-retention">卫星保留天数<input id="satellite-retention" type="number" placeholder="未设置" value={retention.satellite_days ?? ""} readonly /></label>
          <label for="report-retention">报告保留天数<input id="report-retention" type="number" placeholder="未设置" value={retention.report_days ?? ""} readonly /></label>
          <label for="map-retention">地图保留天数<input id="map-retention" type="number" placeholder="未设置" value={retention.map_days ?? ""} readonly /></label>
        </div>
        {#if retentionLoading}<p role="status" class="muted">正在读取保留策略…</p>{/if}
        <button disabled={!online || retentionLoading} onclick={() => { void refreshRetention(); }}><RefreshCw size={14} />重新检查保留策略</button>
        {#if retentionMessage}<p class:error={retentionFailed} role="status">{retentionMessage}</p>{/if}
      </section>

    {:else}
      <header class="section-intro">
        <h2>高级与诊断</h2>
        <p>服务工作区与底层连接诊断</p>
      </header>

      <section class="card grouped-rows" aria-label="高级与诊断">
        <div class="icon-row">
          <div class="icon-badge"><HardDrive size={15} /></div>
          <div class="row-copy">
            <strong>当前工作区</strong>
            <code>{engineWorkspace || "未连接"}</code>
          </div>
        </div>
        <div class="row-divider"></div>
        <div class="icon-row">
          <div class="icon-badge"><Cpu size={15} /></div>
          <div class="row-copy">
            <strong>引擎连接</strong>
            <span>{online ? (isRemoteMode ? `已连接到远端服务 ${activeRemoteUrl}` : "已连接到同源 Rust 服务") : "当前未连接，可尝试重新建立连接"}</span>
          </div>
          <button type="button" onclick={onReconnect} disabled={reconnecting}><RefreshCw size={14} />{reconnecting ? "重连中…" : "重新连接"}</button>
        </div>
      </section>
    {/if}
    <div class="data-services" hidden={category !== "data"}>
      <DownloadProbe bind:this={probeView} {online} {generation} {ecSource} {aerosolSource} visible={visible && category === "data"} {onBusy} />
      <ServiceActivity {online} {generation} />
    </div>
  </div>
</div>

<style>
  .settings-shell { display: flex; flex-direction: column; min-height: 100%; }
  .data-services { display: grid; gap: 16px; }
  .data-services[hidden] { display: none; }
  .category-bar {
    display: flex;
    justify-content: center;
    padding: 12px 24px 8px;
  }
  .category-capsule {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 4px;
    border-radius: 999px;
    background: var(--fs-segment);
    border: 1px solid var(--fs-border);
  }
  .category-capsule button {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: 32px;
    padding: 5px 16px;
    border: 0;
    border-radius: 999px;
    background: transparent;
    color: var(--fs-ink2);
    font-size: 12px;
    font-weight: 500;
    box-shadow: none;
    cursor: pointer;
    transition: background 0.15s, color 0.15s;
  }
  .category-capsule button:hover { color: var(--fs-ink); }
  .category-capsule button.active {
    background: var(--fs-control);
    color: var(--fs-ink);
    font-weight: 600;
    box-shadow: var(--fs-segment-shadow);
  }
  .category-capsule button.active::after {
    content: "";
    position: absolute;
    left: 50%;
    bottom: 2px;
    transform: translateX(-50%);
    width: 22px;
    height: 2.5px;
    border-radius: 999px;
    background: var(--fs-accent);
  }

  .settings-view {
    display: flex;
    flex-direction: column;
    gap: 14px;
    width: 100%;
    max-width: 820px;
    margin: 0 auto;
    padding: 16px 24px 36px;
  }
  .section-intro h2 { margin: 0; font-size: 22px; font-weight: 700; letter-spacing: 0; }
  .section-intro p { margin: 4px 0 0; font-size: 12px; color: var(--fs-ink2); }
  .group-label { font-size: 11.5px; font-weight: 600; color: var(--fs-ink2); padding: 4px 4px 0; margin-bottom: -6px; }
  .card {
    padding: 16px 18px;
    border: 1px solid var(--fs-content-border);
    border-radius: var(--fs-radius-card, 16px);
    background: var(--fs-content-surface);
    backdrop-filter: var(--fs-content-filter);
    -webkit-backdrop-filter: var(--fs-content-filter);
    box-shadow: inset 0 1px 0 var(--fs-content-highlight), var(--fs-content-shadow);
  }
  .summary-card { padding: 14px; }
  .card.featured { border-color: color-mix(in srgb, var(--fs-accent) 28%, var(--fs-border)); }
  .card.grouped-rows { padding: 4px 16px; }

  .summary-head { display: flex; align-items: center; justify-content: space-between; gap: 10px; margin-bottom: 12px; }
  .summary-head strong { font-size: 13px; font-weight: 650; }
  .link-btn { display: inline-flex; align-items: center; gap: 5px; border: 0; background: transparent; color: var(--fs-accent); padding: 0; min-height: 0; font-size: 11.5px; font-weight: 500; box-shadow: none; }
  .link-btn:hover { text-decoration: underline; }
  .status-grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 10px; }
  .status-tile {
    padding: 9px 12px;
    border-radius: 10px;
    border: 1px solid var(--fs-border);
    background: var(--fs-content-muted);
  }
  .status-tile span { display: block; font-size: 10.5px; color: var(--fs-ink2); margin-bottom: 5px; }
  .status-tile > div { display: flex; align-items: center; gap: 6px; }
  .status-tile i { width: 6px; height: 6px; border-radius: 50%; background: var(--fs-accent); flex-shrink: 0; }
  .status-tile i.healthy { background: var(--fs-success); }
  .status-tile strong { font-size: 12px; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .icon-row { display: flex; align-items: center; gap: 14px; padding: 12px 0; }
  .icon-badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    border-radius: 8px;
    background: var(--fs-hover);
    color: var(--fs-ink);
    flex-shrink: 0;
  }
  .row-copy { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .row-copy strong { font-size: 13px; font-weight: 550; }
  .row-copy span, .row-copy code { font-size: 11px; color: var(--fs-ink2); overflow-wrap: anywhere; }
  .row-divider { height: 1px; margin-left: 46px; background: var(--fs-border); opacity: 0.7; }
  .segmented { display: inline-flex; gap: 2px; padding: 3px; border-radius: 8px; background: var(--fs-segment); border: 1px solid var(--fs-border); flex-shrink: 0; }
  .segmented button { min-height: 26px; padding: 3px 11px; border: 0; border-radius: 6px; background: transparent; color: var(--fs-ink2); font-size: 11px; box-shadow: none; }
  .segmented button.active { background: var(--fs-control); color: var(--fs-ink); font-weight: 600; box-shadow: var(--fs-segment-shadow); }
  .chip-pill { padding: 3px 9px; border-radius: 999px; background: var(--fs-chip-done-bg); color: var(--fs-success); font-size: 10.5px; font-weight: 600; flex-shrink: 0; }

  h2 { display: flex; align-items: center; gap: 8px; margin: 0 0 12px; font-size: 13.5px; font-weight: 650; }
  h2 :global(svg) { color: var(--fs-accent); flex-shrink: 0; }
  .setting-row { display: flex; justify-content: space-between; align-items: center; gap: 16px; min-height: 42px; }
  label { font-size: 12px; }
  select, input { height: 34px; min-width: 0; padding: 6px 10px; color: var(--fs-ink); background: var(--fs-surface-strong); border: 1px solid var(--fs-control-border); border-radius: 8px; font: inherit; }
  input[readonly] { background: var(--fs-grouped, var(--fs-hover)); border-style: dashed; color: var(--fs-ink2); cursor: default; font-variant-numeric: tabular-nums; }
  select { width: 240px; max-width: 60%; }
  input:disabled { opacity: .6; }
  .credential-row { display: flex; flex-direction: column; gap: 6px; margin: 10px 0; }
  .credential-row label { display: flex; justify-content: space-between; gap: 12px; }
  .credential-row span { color: var(--fs-ink2); font-size: 11px; }
  .actions { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 12px; margin-top: 14px; }
  button { display: flex; align-items: center; gap: 7px; min-height: 34px; padding: 7px 13px; color: var(--fs-ink); background: var(--fs-surface-strong); border: 1px solid var(--fs-control-border); border-radius: 9px; font: inherit; font-weight: 500; cursor: pointer; transition: background 0.15s, border-color 0.15s, opacity 0.15s; }
  button:hover:not(:disabled) { border-color: color-mix(in srgb, var(--fs-accent) 35%, var(--fs-control-border)); }
  button :global(svg) { flex-shrink: 0; }
  .primary { background: var(--fs-accent-gradient, var(--fs-accent)); border-color: transparent; color: var(--fs-on-accent); font-weight: 600; }
  button:disabled { opacity: .5; cursor: default; }
  p { margin: 8px 0; line-height: 1.7; font-size: 11px; overflow-wrap: anywhere; }
  .muted, .notice { color: var(--fs-ink2); }
  .persistence-hint { margin: 10px 0 2px; padding: 8px 10px; border-radius: 8px; background: var(--fs-surface); border: 1px solid var(--fs-border); }
  .error { color: var(--fs-error); }
  .configuration-status { display: flex; align-items: flex-start; gap: 10px; }
  .configuration-status > :global(svg) { margin-top: 9px; flex-shrink: 0; color: var(--fs-ink2); }
  .configuration-status > :global(svg.success) { color: var(--fs-success); }
  .configuration-status p { flex: 1; min-width: 0; }
  .icon-button { padding: 8px; flex: 0 0 34px; justify-content: center; }
  .retention-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; margin-top: 12px; }
  .retention-grid label { display: flex; flex-direction: column; gap: 6px; color: var(--fs-ink2); font-size: 11px; }
  .retention-grid input { width: 100%; }
  .tutorial { margin-top: 14px; font-size: 11px; }
  .tutorial summary { cursor: pointer; }
  ol { margin: 14px 0 0; padding-left: 22px; }
  li { padding: 0 0 14px 5px; line-height: 1.7; }
  li strong, li span { display: block; }
  li strong { font-size: 12px; font-weight: 500; }
  li span { color: var(--fs-ink2); }
  a { color: var(--fs-accent-link, var(--fs-accent)); text-decoration: none; }
  a:hover { text-decoration: underline; }
  .remote-box { padding: 12px 14px; border: 1px solid var(--fs-border); border-radius: 10px; background: var(--fs-grouped, var(--fs-surface)); }
  .inline-field { display: flex; gap: 8px; align-items: center; }
  .inline-field input { flex: 1; }
  .button-group { display: flex; flex-wrap: wrap; gap: 8px; }
  .settings-shell :global(.spinning) { animation: spin 1s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .settings-shell :global(.spinning) { animation: none; } }
  @media (max-width: 720px) {
    .status-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .icon-row { flex-wrap: wrap; }
  }
  @media (max-width: 600px) {
    .settings-view { padding: 10px 14px 24px; }
    .card { padding: 14px; }
    select { max-width: 65%; }
    .setting-row { gap: 10px; }
    button, select, input { min-height: 44px; }
    .retention-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  }
  @media (pointer: coarse) {
    .segmented button, .icon-button, .category-capsule button { min-height: 44px; }
    .icon-button { flex-basis: 44px; }
  }
  @media (max-width: 420px) { .retention-grid { grid-template-columns: minmax(0, 1fr); } }
</style>
