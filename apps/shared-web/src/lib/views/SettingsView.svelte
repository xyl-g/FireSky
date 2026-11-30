<script lang="ts">
  import { onDestroy, untrack } from "svelte";
  import { KeyRound, Map, Check, Palette, Database, RefreshCw, CircleCheck, Cpu, HardDrive, Save, Link2, Plug } from "@lucide/svelte";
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
  import { camsConfiguration, camsDescription, elevationSourceDescription, type AerosolSource, type CamsConfiguration, type ElevationSource } from "../settings-state";

  let {
    provider = $bindable("openfreemap"), tdtKey = $bindable(""), base = $bindable("vector"),
    appearance = $bindable("system"), ecSource = $bindable("ecmwf"), aerosolSource = $bindable("cams"), elevationSource = $bindable("auto"),
    online = false, engineWorkspace = "", engineBinary = "", onReconnect = () => {},
    reconnecting = false, generation = 0,
  }: {
    provider?: SourceId; tdtKey?: string; base?: BaseId;
    appearance?: "system" | "light" | "dark"; ecSource?: string; aerosolSource?: AerosolSource; elevationSource?: ElevationSource;
    online?: boolean; engineWorkspace?: string; engineBinary?: string;
    onReconnect?: () => void; reconnecting?: boolean; generation?: number;
  } = $props();
  const initialRemote = getRemoteServerConfig();
  let remoteUrlDraft = $state(initialRemote.url);
  let remoteTokenDraft = $state(initialRemote.token);
  let pairingDraft = $state("");
  let remoteTesting = $state(false);
  let remoteMessage = $state("");
  let remoteFailed = $state(false);
  const mixedContentWarning = $derived(
    typeof window !== "undefined" && isMixedContentBlocked(window.location.protocol, remoteUrlDraft.trim()),
  );
  let tdtDraft = $state("");
  let message = $state("");
  let failed = $state(false);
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
  let retentionSaving = $state(false);
  let retentionMessage = $state("");
  let retentionFailed = $state(false);
  let camsRevision = 0;
  let retentionRevision = 0;
  let alive = true;
  const canSaveRetention = $derived(online && !retentionLoading && !retentionSaving);

  function applyKeys() {
    if (/-----BEGIN|PRIVATE KEY/i.test(tdtDraft) || tdtDraft.length > 512) {
      failed = true;
      message = "请输入天地图浏览器 Key，不要输入私钥。";
      return;
    }
    if (tdtDraft.trim()) tdtKey = tdtDraft.trim();
    tdtDraft = "";
    failed = false;
    message = "地图凭据已应用，仅本次运行有效。";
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
    if (!online || retentionSaving) return;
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

  async function saveRetention() {
    if (!canSaveRetention) return;
    const current = ++retentionRevision;
    retentionSaving = true;
    retentionMessage = "";
    retentionFailed = false;
    try {
      await rpcRequest("save_retention_settings", { settings: retention });
      if (alive && current === retentionRevision) retentionMessage = "保留策略已保存；下一次成功准备数据后自动清理。";
    } catch {
      if (alive && current === retentionRevision) {
        retentionMessage = "保留策略保存失败，请检查数值范围和服务工作区权限。";
        retentionFailed = true;
      }
    } finally {
      if (alive && current === retentionRevision) retentionSaving = false;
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

<div class="settings-view">
  <section class="card featured" aria-labelledby="engine-settings">
    <h2 id="engine-settings"><Cpu size={17} />Rust 服务与远端连接</h2>
    <div class="engine-row"><span>服务工作区</span><code>{engineWorkspace || "未连接"}</code></div>
    <div class="remote-box">
      <div class="credential-row">
        <label for="pairing-uri">一键粘贴配对链接<span>验证通过后自动保存并连接</span></label>
        <div class="inline-field">
          <input
            id="pairing-uri"
            type="text"
            bind:value={pairingDraft}
            placeholder="粘贴桌面端复制的配对链接"
            autocomplete="off"
            spellcheck={false}
          />
          <button
            type="button"
            disabled={!pairingDraft.trim() || remoteTesting}
            onclick={() => {
              try {
                const parsed = parsePairingUri(pairingDraft);
                remoteUrlDraft = parsed.url;
                remoteTokenDraft = parsed.token;
                pairingDraft = "";
                remoteFailed = false;
                remoteMessage = "已识别配对信息，正在测试连接…";
                remoteTesting = true;
                void testRemoteServerConnection(parsed)
                  .then((res) => {
                    if (!alive) return;
                    const saved = setRemoteServerConfig(parsed);
                    remoteUrlDraft = saved.url;
                    remoteTokenDraft = saved.token;
                    remoteFailed = false;
                    remoteMessage = res.workspace
                      ? `已自动保存并连接：${res.workspace}`
                      : "连接测试通过，已自动保存并连接。";
                    onReconnect();
                  })
                  .catch((err) => {
                    if (!alive) return;
                    remoteFailed = true;
                    remoteMessage = err instanceof Error ? err.message : String(err);
                  })
                  .finally(() => {
                    if (alive) remoteTesting = false;
                  });
              } catch (err) {
                remoteFailed = true;
                remoteMessage = err instanceof Error ? err.message : String(err);
              }
            }}
          ><Link2 size={14} />解析并连接</button>
        </div>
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
        <input
          id="remote-token"
          type="password"
          bind:value={remoteTokenDraft}
          placeholder="粘贴 Mac 桌面端生成的访问令牌"
          autocomplete="off"
          spellcheck={false}
        />
      </div>
      <p class="muted persistence-hint">远端服务地址与访问令牌会持久化保存在当前浏览器的本地存储（localStorage）中，刷新页面不会丢失；清除站点数据或点击「恢复同源默认」后才会清空。</p>
      <div class="actions">
        <button
          type="button"
          disabled={remoteTesting || reconnecting}
          onclick={() => {
            remoteUrlDraft = "";
            remoteTokenDraft = "";
            pairingDraft = "";
            clearRemoteServerConfig();
            remoteFailed = false;
            remoteMessage = "已恢复同源默认服务，正在重新连接…";
            onReconnect();
          }}
        >恢复同源默认</button>
        <div class="button-group">
          <button
            type="button"
            disabled={remoteTesting}
            onclick={() => {
              remoteTesting = true;
              remoteFailed = false;
              remoteMessage = "正在测试连接…";
              void testRemoteServerConnection({ url: remoteUrlDraft, token: remoteTokenDraft })
                .then((res) => {
                  if (!alive) return;
                  remoteFailed = false;
                  remoteMessage = res.workspace ? `连接成功：${res.workspace}` : "连接成功（FireSky 服务在线）。";
                })
                .catch((err) => {
                  if (!alive) return;
                  remoteFailed = true;
                  remoteMessage = err instanceof Error ? err.message : String(err);
                })
                .finally(() => {
                  if (alive) remoteTesting = false;
                });
            }}
          ><Plug size={14} />{remoteTesting ? "测试中…" : "测试连接"}</button>
          <button
            type="button"
            class="primary"
            disabled={remoteTesting || reconnecting}
            onclick={() => {
              try {
                const saved = setRemoteServerConfig({ url: remoteUrlDraft, token: remoteTokenDraft });
                remoteUrlDraft = saved.url;
                remoteTokenDraft = saved.token;
                remoteFailed = false;
                remoteMessage = saved.url ? `已保存远端地址 ${saved.url}，正在连接…` : "已切换为同源服务，正在连接…";
                onReconnect();
              } catch (err) {
                remoteFailed = true;
                remoteMessage = err instanceof Error ? err.message : String(err);
              }
            }}
          ><Check size={14} />保存并连接</button>
        </div>
      </div>
      {#if remoteMessage}<p class:error={remoteFailed} role="status">{remoteMessage}</p>{/if}
    </div>
    <div class="actions engine-actions"><span class="engine-state"><span class:connected={online} class="status-dot"></span>{online ? "引擎已连接" : "引擎未连接"}</span><button type="button" onclick={onReconnect} disabled={reconnecting}><RefreshCw size={15} />{reconnecting ? "重连中…" : "重新连接"}</button></div>
  </section>

  <section class="card" aria-labelledby="appearance-settings">
    <h2 id="appearance-settings"><Palette size={17} />外观</h2>
    <div class="setting-row">
      <label for="appearance">主题</label>
      <select id="appearance" bind:value={appearance}>
        <option value="system">跟随系统</option><option value="light">浅色</option><option value="dark">深色</option>
      </select>
    </div>
  </section>

  <section class="card" aria-labelledby="source-settings">
    <h2 id="source-settings"><Database size={17} />数据源</h2>
    <div class="setting-row">
      <label for="ec-source">EC 下载源</label>
      <select id="ec-source" bind:value={ecSource}>
        <option value="ecmwf">ECMWF 官方</option><option value="aws">AWS 欧洲镜像</option><option value="google">Google Cloud 镜像</option>
      </select>
    </div>
    <div class="setting-row">
      <label for="aerosol-source">AOD 数据来源</label>
      <select id="aerosol-source" bind:value={aerosolSource}>
        <option value="cams">CAMS · Copernicus ADS</option><option value="geos-fp">NASA GEOS-FP（免密钥直连）</option>
      </select>
    </div>
    <p class="muted">海拔默认使用本地 SRTM 瓦片，未下载时自动走 open-meteo 在线查询；地形瓦片可在数据页按区域预下载。来源作用于「获取海拔与时区」和地名搜索，观测点会显示实际来源。</p>
    <p class="muted">GFS · NOAA NOMADS；CAMS 需 ADS 凭据，GEOS-FP · NASA HTTPS 免密钥直连。</p>
  </section>

  <section class="card" aria-labelledby="retention-settings">
    <h2 id="retention-settings"><HardDrive size={17} />缓存与历史保留</h2>
    <p class="muted">留空表示不自动清理该类数据。周期数按最新周期计，卫星按扫描时间滚动计算。</p>
    <div class="retention-grid">
      <label for="gfs-retention">GFS 周期数<input id="gfs-retention" type="number" min="1" max="10000" step="1" placeholder="不设置" bind:value={retention.gfs_cycles} disabled={!online || retentionLoading} /></label>
      <label for="ec-retention">EC 周期数<input id="ec-retention" type="number" min="1" max="10000" step="1" placeholder="不设置" bind:value={retention.ecmwf_cycles} disabled={!online || retentionLoading} /></label>
      <label for="cams-retention">CAMS 周期数<input id="cams-retention" type="number" min="1" max="10000" step="1" placeholder="不设置" bind:value={retention.cams_cycles} disabled={!online || retentionLoading} /></label>
      <label for="satellite-retention">卫星保留天数<input id="satellite-retention" type="number" min="0" max="3650" step="0.5" placeholder="不设置" bind:value={retention.satellite_days} disabled={!online || retentionLoading} /></label>
      <label for="report-retention">报告保留天数<input id="report-retention" type="number" min="0" max="3650" step="0.5" placeholder="不设置" bind:value={retention.report_days} disabled={!online || retentionLoading} /></label>
      <label for="map-retention">地图保留天数<input id="map-retention" type="number" min="0" max="3650" step="0.5" placeholder="不设置" bind:value={retention.map_days} disabled={!online || retentionLoading} /></label>
    </div>
    <div class="actions">
      <span class="muted">{retentionLoading ? "正在读取保留策略…" : retentionSaving ? "正在保存…" : "准备成功后执行自动清理"}</span>
      <button type="button" class="primary" disabled={!canSaveRetention} onclick={() => { void saveRetention(); }}><Save size={15} />保存保留策略</button>
    </div>
    {#if retentionMessage}<p class:error={retentionFailed} role="status">{retentionMessage}</p>{/if}
  </section>

  <section class="card" aria-labelledby="map-settings">
    <h2 id="map-settings"><Map size={17} />地图</h2>
    <div class="setting-row">
      <span>地图服务</span>
      <span class="muted">OpenStreetMap · OpenFreeMap 矢量底图</span>
    </div>
    <p class="notice">默认使用基于 OpenStreetMap 数据的 OpenFreeMap 全球矢量底图，免 Key 直连，自动跟随浅色 / 深色主题。</p>
  </section>

  <section class="card" aria-labelledby="cams-settings">
    <h2 id="cams-settings"><KeyRound size={17} />CAMS · Copernicus ADS</h2>
    <div class="configuration-status">
      {#if cams?.configured}<CircleCheck size={17} class="success" />{:else}<KeyRound size={17} />{/if}
      <p role="status">{camsLoading ? "正在检查本地 CAMS 配置…" : camsDescription(cams)}</p>
      <button class="icon-button" type="button" title="重新检查 CAMS 配置" aria-label="重新检查 CAMS 配置" disabled={!online || camsLoading} onclick={refreshCams}><RefreshCw size={16} class={camsLoading ? "spinning" : ""} /></button>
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
</div>

<style>
  .settings-view {
    display: flex;
    flex-direction: column;
    gap: 14px;
    max-width: 920px;
    margin: 0 auto;
    padding: 18px 28px 34px;
  }
  .card {
    padding: 18px 20px;
    border: 1px solid var(--fs-border);
    border-radius: 14px;
    background: var(--fs-surface);
    backdrop-filter: blur(18px) saturate(125%);
    box-shadow: var(--fs-panel-shadow);
  }
  .card.featured {
    border-color: color-mix(in srgb, var(--fs-accent) 28%, var(--fs-border));
  }
  h2 { display: flex; align-items: center; gap: 9px; margin: 0 0 12px; font-size: 13.5px; font-weight: 650; }
  h2 :global(svg) { color: var(--fs-accent); flex-shrink: 0; }
  .setting-row { display: flex; justify-content: space-between; align-items: center; gap: 16px; min-height: 42px; }
  label { font-size: 12px; }
  select, input { height: 34px; min-width: 0; padding: 6px 10px; color: var(--fs-ink); background: var(--fs-surface-strong); border: 1px solid var(--fs-control-border); border-radius: 8px; font: inherit; }
  select { width: 240px; max-width: 60%; }
  input:disabled { opacity: .6; }
  .credential-row { display: flex; flex-direction: column; gap: 7px; margin: 12px 0; }
  .credential-row label { display: flex; justify-content: space-between; gap: 12px; }
  .credential-row span { color: var(--fs-ink2); font-size: 11px; }
  .actions { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 12px; margin-top: 14px; }
  button { display: flex; align-items: center; gap: 7px; min-height: 34px; padding: 7px 13px; color: var(--fs-ink); background: var(--fs-surface-strong); border: 1px solid var(--fs-control-border); border-radius: 9px; font: inherit; font-weight: 500; cursor: pointer; transition: background 0.15s, border-color 0.15s, opacity 0.15s; }
  button:hover:not(:disabled) { border-color: color-mix(in srgb, var(--fs-accent) 35%, var(--fs-control-border)); }
  button :global(svg) { flex-shrink: 0; }
  .primary { background: var(--fs-accent-gradient, var(--fs-accent)); border-color: transparent; color: var(--fs-on-accent); font-weight: 600; }
  button:disabled { opacity: .5; cursor: default; }
  p { margin: 9px 0; line-height: 1.7; font-size: 11px; overflow-wrap: anywhere; }
  .muted { color: var(--fs-ink2); }
  .persistence-hint { margin: 10px 0 2px; padding: 8px 10px; border-radius: 8px; background: var(--fs-grouped, var(--fs-hover)); }
  .notice { color: var(--fs-ink2); }
  .error { color: var(--fs-error); }
  .configuration-status { display: flex; align-items: flex-start; gap: 10px; }
  .configuration-status > :global(svg) { margin-top: 9px; flex-shrink: 0; color: var(--fs-ink2); }
  .configuration-status > :global(svg.success) { color: var(--fs-teal); }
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
  a { color: var(--fs-accent); text-decoration: none; }
  a:hover { text-decoration: underline; }
  .engine-row { display: grid; grid-template-columns: 88px minmax(0, 1fr); gap: 16px; align-items: baseline; padding: 6px 0 8px; font-size: 12px; }
  .engine-row code { min-width: 0; overflow-wrap: anywhere; font-size: 11px; color: var(--fs-ink2); }
  .remote-box { margin-top: 6px; padding: 12px 14px; border: 1px solid var(--fs-border); border-radius: 10px; background: var(--fs-grouped, var(--fs-surface)); }
  .inline-field { display: flex; gap: 8px; align-items: center; }
  .inline-field input { flex: 1; }
  .button-group { display: flex; flex-wrap: wrap; gap: 8px; }
  .engine-state { display: inline-flex; align-items: center; gap: 7px; color: var(--fs-ink2); font-size: 11px; }
  .status-dot { width: 6px; height: 6px; border-radius: 50%; background: var(--fs-ink2); }
  .status-dot.connected { background: var(--fs-teal); }
  .settings-view :global(.spinning) { animation: spin 1s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg); } }
  @media (prefers-reduced-motion: reduce) { .settings-view :global(.spinning) { animation: none; } }
  @media (max-width: 600px) {
    .settings-view { padding: 12px 14px 24px; }
    .card { padding: 14px; }
    select { max-width: 65%; }
    .setting-row { gap: 10px; }
    .engine-row { grid-template-columns: 64px minmax(0, 1fr); gap: 10px; }
    button, select, input { min-height: 38px; }
    .retention-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  }
  @media (max-width: 420px) { .retention-grid { grid-template-columns: minmax(0, 1fr); } }
</style>
