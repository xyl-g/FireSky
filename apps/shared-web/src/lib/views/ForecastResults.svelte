<script lang="ts">
  import { onDestroy, onMount, untrack } from "svelte";
  import { aodReading, curveSegments, format, metricValue, metrics, modelError, modelReport, nowcastMetrics, numeric, record, timeLabel, windowLabel, type RecordValue } from "../forecast-display";
  import ProfileChart from "./ProfileChart.svelte";
  import WebReportDetails from "./WebReportDetails.svelte";
  import WebHourlyLedger from "./WebHourlyLedger.svelte";
  import WebTrendChart from "./WebTrendChart.svelte";
  import SatellitePathDiagnostics from "./SatellitePathDiagnostics.svelte";
  import { defaultForecastTime, forecastTimes, skyTimeline } from "../forecast-time";
  import { selectionKeydown } from "../selection-keyboard";
  import { displayTime } from "../web-report-display";
  import { ProfileQueryController, profileRequest, profileRequestKey, type ProfileQueryState } from "../profile-query";
  import { rpcStart } from "../ipc";
  import type { PublishedForecast } from "../forecast-session";
  import { Copy, Check, Download, Telescope, CircleAlert, Sun, MoonStar, SlidersHorizontal, X, Play, ArrowRight } from "@lucide/svelte";
  import { resultSummary, resultSummaryText } from "../result-summary";
  let { result, nowcast = false, name, date, phenomenon, timezone, publication = null, online = true, generation = 0, onStartNowcast = () => {}, canStartNowcast = false, onSwitchToPoint = () => {} }: {
    result: RecordValue | null; nowcast?: boolean; name: string; date: string; phenomenon: string; timezone: string;
    publication?: PublishedForecast | null; online?: boolean; generation?: number;
    onStartNowcast?: () => void; canStartNowcast?: boolean; onSwitchToPoint?: () => void;
  } = $props();
  // 对齐 macOS WorkAnalysisTabs：居中 3 胶囊（概览 / 大气剖面 / 逐时台账）+ 右侧独立「诊断」弹窗按钮。
  const tabs = ["概览", "大气剖面", "逐时台账"];
  let tab = $state("概览");
  let model = $state("gfs");
  let exportMessage = $state("");
  let exportTimer: ReturnType<typeof setTimeout> | null = null;
  let copiedError = $state(false);
  let diagnosticsOpen = $state(false);
  let diagnosticsDialog: HTMLDialogElement;
  let clock = $state(Date.now());
  onMount(() => {
    const timer = window.setInterval(() => { clock = Date.now(); }, 30_000);
    return () => window.clearInterval(timer);
  });
  function showExportMessage(msg: string) {
    exportMessage = msg;
    if (exportTimer) clearTimeout(exportTimer);
    exportTimer = setTimeout(() => { exportMessage = ""; exportTimer = null; }, 3000);
  }
  const actionSummary = $derived(resultSummary(result, nowcast, timezone));
  async function copySummary() {
    if (!result) return;
    try { await navigator.clipboard.writeText(resultSummaryText(result, nowcast, name, date, phenomenon, timezone)); showExportMessage("摘要已复制"); }
    catch { showExportMessage("无法访问剪贴板，请下载摘要。"); }
  }
  function downloadSummary() {
    if (!result) return;
    const url = URL.createObjectURL(new Blob([resultSummaryText(result, nowcast, name, date, phenomenon, timezone)], { type: "text/plain;charset=utf-8" }));
    const link = document.createElement("a");
    link.href = url; link.download = `FireSky-${nowcast ? "nowcast" : "forecast"}-${date || "summary"}.txt`;
    link.click(); setTimeout(() => URL.revokeObjectURL(url), 1000); showExportMessage("摘要已下载");
  }
  async function copyText(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copiedError = true;
      setTimeout(() => { copiedError = false; }, 2200);
    } catch { /* Optional clipboard access. */ }
  }

  function lightWindowBadge(report: RecordValue | null, key: "golden_hour" | "blue_hour"): string | null {
    const lw = record(report?.light_windows);
    const win = record(lw[key]);
    const start = timeLabel(win.start_local);
    const end = timeLabel(win.end_local);
    if (start === "--" || end === "--") return null;
    return `${start}–${end}`;
  }

  let selectedTimes = $state<Record<string, string>>({});
  const query = new ProfileQueryController(rpcStart, (next) => { profile = next; });
  let profile = $state<ProfileQueryState>(query.state);
  const selectedModel = $derived(nowcast ? "satellite" : model === "ec" ? "ec" : "gfs");
  const models = $derived(nowcast ? ["satellite"] : ["gfs", "ec"]);
  const reportFor = (id: string) => nowcast ? result : modelReport(result, id);
  const selectedReport = $derived(reportFor(model));
  const resultTimes = $derived(forecastTimes(selectedReport));
  const selectedUtc = $derived(resultTimes.some((row) => row.utc === selectedTimes[selectedModel]) ? selectedTimes[selectedModel] : defaultForecastTime(selectedReport));
  const sharedAod = $derived(aodReading([reportFor("gfs"), reportFor("ec")]));
  const request = $derived(profileRequest(publication, selectedReport, selectedModel, selectedUtc));
  const profileContext = $derived(`${publication?.requestId ?? ""}:${generation}:${selectedModel}`);
  const currentProfile = $derived(request && profile.key === `${profileContext}:${profileRequestKey(request)}` ? profile : null);
  function selectTime(utc: string) { selectedTimes = { ...selectedTimes, [selectedModel]: utc }; }
  $effect(() => {
    const identity = publication?.requestId;
    const kind = nowcast;
    void [identity, kind];
    untrack(() => { selectedTimes = {}; query.invalidate(); diagnosticsOpen = false; });
  });
  $effect(() => {
    const selectedRequest = request, context = profileContext, active = tab === "大气剖面", connected = online;
    const cycle = record(selectedReport?.profile_source).cycle_utc;
    untrack(() => {
      if (active && connected && selectedRequest) void query.select(selectedRequest, context, typeof cycle === "string" ? cycle : undefined);
      else query.invalidate();
    });
  });
  $effect(() => {
    if (diagnosticsOpen) diagnosticsDialog?.showModal();
    else diagnosticsDialog?.close();
  });
  onDestroy(() => { query.dispose(); if (exportTimer) clearTimeout(exportTimer); });
  const specs = $derived(nowcast ? nowcastMetrics : metrics);
  const groups = $derived(nowcast ? ["卫星云况", "运动与采样", "光学与雷达"] : ["云况与色彩", "大气光学", "时效与可靠性"]);
  const observation = $derived(record(result?.nowcast));
  const satelliteProfile = $derived(record(observation.satellite_vertical_profile));
  const outsideToday = $derived.by(() => {
    try { return date !== new Intl.DateTimeFormat("sv-SE", { timeZone: timezone, year: "numeric", month: "2-digit", day: "2-digit" }).format(clock); }
    catch { return true; }
  });
  const coverageStatus = $derived(({ available: "完整覆盖", partial_unknown: "部分未知" } as Record<string, string>)[String(satelliteProfile.status)] ?? "不可用");
  const coverageText = $derived(typeof satelliteProfile.coverage === "number" ? `${Math.round(satelliteProfile.coverage * 100)}%` : "--");
  const groupSpecs = (index: number) => nowcast
    ? index === 0 ? specs.slice(0, observation.cloud_type_label ? 7 : 6) : index === 1 ? specs.slice(7, 11) : [specs[14], ...specs.slice(11, 14)]
    : index === 0 ? specs.slice(0, 4) : index === 1 ? specs.slice(4, 7) : specs.slice(7, 10);
  const isSpecActive = (spec: string[]) => models.some((id) => {
    const val = metricValue(spec[0], reportFor(id), nowcast);
    return val !== "--" && val !== "未计算";
  });
  const curves = $derived(models.flatMap((id) => curveSegments(reportFor(id)).map((points) => ({ id, points }))));
  const times = $derived(curves.flatMap((line) => line.points.map((point) => point.time)));
  const low = $derived(times.length ? Math.min(...times) : 0);
  const high = $derived(times.length ? Math.max(...times) : 1);
  const selectedTimeMs = $derived.by(() => {
    if (!selectedUtc) return null;
    const ms = Date.parse(selectedUtc);
    return Number.isFinite(ms) ? ms : null;
  });
  function selectCurveTime(timeMs: number) {
    const match = resultTimes.find((row) => Date.parse(row.utc) === timeMs);
    if (match) selectTime(match.utc);
  }
  const x = (time: number) => 42 + (time - low) / Math.max(1, high - low) * 620;
  const y = (value: number) => 160 - Math.min(2.5, Math.max(0, value)) / 2.5 * 140;
  const chartTime = (value: number) => {
    try { return new Intl.DateTimeFormat("zh-CN", { timeZone: timezone, hour: "2-digit", minute: "2-digit", hour12: false }).format(value); }
    catch { return "--"; }
  };
</script>

<div class="forecast-results" class:nowcast>
  {#if nowcast && !result}
    <section class="glass-card result-empty" aria-label="实况空态">
      <div class="empty-head">
        <Telescope size={24} />
        <div>
          <h2>准备进行卫星临近实况分析</h2>
          <p>{name} · {date} {phenomenon === "dawn" ? "朝霞" : "晚霞"}</p>
        </div>
      </div>
      <p class="nowcast-window">卫星实况仅适用距朝霞/晚霞 4 小时以内的当前观测窗口；远期日期请改用「单点预测」或「区域预测」。</p>
      <div class="empty-actions">
        <button type="button" class="primary-cta" disabled={!canStartNowcast} onclick={onStartNowcast}><Play size={14} />立即开始分析</button>
        <button type="button" class="link-action" onclick={onSwitchToPoint}>改用单点预测 <ArrowRight size={13} /></button>
      </div>
    </section>
  {:else}
  {#if result && !nowcast}
    <section class="glass-card action-summary" aria-label="观测行动摘要">
      <div class="action-heading">
        <span class="action-pill">行动摘要</span>
        <Telescope size={16} />
        <h2>{actionSummary.title}</h2>
        <div class="summary-actions">
          <button title="复制观测摘要" aria-label="复制观测摘要" onclick={copySummary}><Copy size={14} /></button>
          <button title="下载观测摘要" aria-label="下载观测摘要" onclick={downloadSummary}><Download size={14} /></button>
        </div>
      </div>
      <div class="action-windows">
        {#each actionSummary.models as row}
          <div>
            <strong>{row.name}</strong>
            {#if row.available}
              <span>最佳 {row.best}</span>
              <span>推荐 {row.window}</span>
            {:else}
              <span class="error"><CircleAlert size={12} />{row.error || "无有效质量结果"}</span>
            {/if}
          </div>
        {/each}
      </div>
      {#if exportMessage}<p role="status">{exportMessage}</p>{/if}
    </section>
  {:else if !nowcast}
    <section class="glass-card result-empty" aria-label="预测空态">
      <Telescope size={24} />
      <h2>选择地点，开始下一次观测</h2>
      <p>确认地点、日期与朝晚霞后开始预测。</p>
    </section>
  {/if}

  <section class="glass-card forecast-hero" aria-label={nowcast ? "实况摘要" : "双模型摘要"}>
    <div class="hero-header">
      <strong>{nowcast ? "卫星实况" : "模式结果"}</strong>
      <p class="context">{name} · {date} {phenomenon === "dawn" ? "朝霞" : "晚霞"}</p>
      {#if nowcast}<span class="nowcast-status">{result ? "分析完成" : "等待分析"}</span>{/if}
    </div>
    {#if nowcast && (!result || outsideToday)}<p class="nowcast-window">卫星实况仅适用距朝霞/晚霞 4 小时以内的当前观测窗口；远期日期请改用「单点预测」或「区域预测」。</p>{/if}
    <div class="model-summaries">
      {#each models as id}
        {@const report = reportFor(id)}
        {@const error = nowcast ? "" : modelError(result, id)}
        {@const timeline = skyTimeline(report, timezone, clock)}
        {@const golden = lightWindowBadge(report, "golden_hour")}
        {@const blue = lightWindowBadge(report, "blue_hour")}
        {@const scoreNum = numeric(report?.peak_quality_index ?? report?.quality_index)}
        <div class="model-summary" class:ec={id === "ec"} class:satellite={nowcast}>
          <div class="model-heading">
            <strong><i aria-hidden="true"></i>{nowcast ? "卫星实况" : id.toUpperCase()}</strong>
            <span class="status-tag" class:done={!!report && !error} class:error={!!error}>
              {error ? "未完成" : report ? nowcast ? "分析完成" : "预测完成" : nowcast ? "等待分析" : "等待预测"}
            </span>
          </div>
          <div class="score-row">
            <div class="score-block">
              <div class="score" class:missing={!report}><b>{format(report?.peak_quality_index ?? report?.quality_index)}</b><span>/ 2.5</span></div>
              <div class="quality-meter" aria-hidden="true"><span style:width={`${scoreNum == null ? 0 : Math.min(100, Math.max(0, (scoreNum / 2.5) * 100))}%`}></span></div>
              <p>{String(report?.peak_quality_level ?? report?.quality_level ?? "峰值质量指数")}{#if nowcast} · 卫星覆盖：{report ? `${coverageStatus} · ${coverageText}` : "等待分析"}{/if}</p>
            </div>
            <div class="best-time">
              <span>最佳时刻</span>
              <strong>{timeLabel(report?.best_time_local)}</strong>
              {#if nowcast}<small>卫星观测 {displayTime(observation.image_valid_time_utc, timezone)} · {String(observation.source ?? "未提供")}（{String(observation.image_channel ?? "--")}）</small>{/if}
            </div>
          </div>
          {#if timeline}
            <div class="sky-timeline" aria-label={`观测窗口 ${timeline.startLabel} 至 ${timeline.endLabel}`}>
              <div class="sky-track">
                <div class="sky-fill"></div>
                {#if timeline.bestPct !== null}
                  <span class="sky-dot" style:left={`${timeline.bestPct}%`}></span>
                {/if}
              </div>
              <div class="sky-labels">
                <span>{timeline.startLabel}</span>
                {#if timeline.bestLabel}<span class="sky-best">最佳 {timeline.bestLabel}{timeline.countdown ? ` · ${timeline.countdown}` : ""}</span>{/if}
                <span>{timeline.endLabel}</span>
              </div>
            </div>
          {:else if !nowcast}
            <p class="window-fallback">推荐窗口 {windowLabel(report)}</p>
          {/if}
          {#if golden || blue}
            <div class="light-windows-row">
              {#if golden}<span class="light-chip golden"><Sun size={11} />金色 {golden}</span>{/if}
              {#if blue}<span class="light-chip blue"><MoonStar size={11} />蓝调 {blue}</span>{/if}
            </div>
          {/if}
          {#if error}
            <div class="model-error-row">
              <p class="error">{error}</p>
              <button type="button" class="copy-err-btn" title="复制错误信息" onclick={() => copyText(error)}>{#if copiedError}<Check size={12} />{:else}<Copy size={12} />{/if}</button>
            </div>
          {/if}
        </div>
      {/each}
    </div>
  </section>

  <!-- 对齐 macOS WorkAnalysisTabs：居中 3 胶囊 + 右侧独立「诊断」胶囊按钮 -->
  <div class="analysis-bar">
    <div class="analysis-spacer"></div>
    <div class="analysis-tabs" role="tablist" aria-label="分析视图">
      {#each tabs as item, index}<button role="tab" id={`analysis-tab-${index}`} aria-controls="analysis-panel" aria-selected={tab === item} tabindex={tab === item ? 0 : -1} class:active={tab === item} onkeydown={selectionKeydown} onclick={() => { tab = item; }}>{item}</button>{/each}
    </div>
    <div class="analysis-actions">
      <button
        type="button"
        class="diag-pill"
        disabled={!result}
        title="查看诊断与时间窗详情"
        onclick={() => { diagnosticsOpen = true; }}
      >
        <SlidersHorizontal size={12} />
        <span>诊断</span>
      </button>
    </div>
  </div>

  <div class="result-body" id="analysis-panel" role="tabpanel" aria-labelledby={`analysis-tab-${tabs.indexOf(tab)}`} tabindex="0">
    {#if tab !== "概览" && !nowcast}
      <div class="model-selector" role="group" data-segmented aria-label="结果模式">
        {#each ["gfs", "ec"] as id}<button class:active={model === id} aria-pressed={model === id} onkeydown={selectionKeydown} onclick={() => { model = id; }}>{id.toUpperCase()}</button>{/each}
      </div>
    {/if}
    {#if tab !== "概览" && resultTimes.length}
      <div class="result-time">
        <label>时次<select aria-label="结果时次" value={selectedUtc ?? ""} onchange={(event) => selectTime(event.currentTarget.value)}>
          {#each resultTimes as row}<option value={row.utc}>{displayTime(row.utc, timezone)}{row.step.valid === false ? " · 缺测" : ""}</option>{/each}
        </select></label>
        {#if selectedUtc}<time datetime={selectedUtc}>{selectedUtc}</time>{/if}
      </div>
    {/if}
    {#if tab === "概览"}
      {@const allFirst = groupSpecs(0)}
      {@const activeFirst = nowcast ? allFirst.filter(isSpecActive) : allFirst}
      {@const inactiveFirst = nowcast ? allFirst.filter((s) => !isSpecActive(s)) : []}
      <!-- 第一组：云况与色彩（通栏 3 列） -->
      <section class="glass-card metric-group" aria-label={groups[0]}>
        <h2>{groups[0]}</h2>
        <div class="metrics cloud-metrics">
          {#each (activeFirst.length ? activeFirst : allFirst) as spec}
            <article class="metric">
              <h3>{spec[1]}</h3>
              <div class="metric-values">
                {#if spec[0] === "aod"}
                  <div class="shared-reading"><span>{sharedAod.source}</span><strong>{sharedAod.value}</strong></div>
                {:else}
                  {#each models as id}
                    <div><span class:ec={id === "ec"}>{nowcast ? "" : id.toUpperCase()}</span><strong class:compact-value={spec[0] === "cloud_layer"}>{metricValue(spec[0], reportFor(id), nowcast)}</strong></div>
                  {/each}
                {/if}
              </div>
              <p>{spec[2]}</p>
            </article>
          {/each}
        </div>
        {#if nowcast && activeFirst.length && inactiveFirst.length}
          <details class="uncomputed-metrics">
            <summary>未接入 / 未计算项（{inactiveFirst.length}）</summary>
            <div class="metrics">
              {#each inactiveFirst as spec}
                <article class="metric">
                  <h3>{spec[1]}</h3>
                  <div class="metric-values">
                    {#each models as id}
                      {#if spec[0] === "aod"}
                        <div class="shared-reading"><span>{sharedAod.source}</span><strong>{sharedAod.value}</strong></div>
                      {:else}
                        <div><span class:ec={id === "ec"}>{nowcast ? "" : id.toUpperCase()}</span><strong class:compact-value={spec[0] === "cloud_layer"}>{metricValue(spec[0], reportFor(id), nowcast)}</strong></div>
                      {/if}
                    {/each}
                  </div>
                  <p>{spec[2]}</p>
                </article>
              {/each}
            </div>
          </details>
        {/if}
      </section>

      <!-- 第二、三组：大气光学 & 时效与可靠性（对齐 macOS 宽屏左右并排） -->
      <div class="metric-pair">
        {#each [1, 2] as groupIndex}
          <section class="glass-card metric-group" aria-label={groups[groupIndex]}>
            <h2>{groups[groupIndex]}</h2>
            {#if nowcast && groupIndex === 2}<p class="radar-timeliness">{observation.radar_source ? `雷达 ${observation.radar_source} · 观测 ${timeLabel(observation.radar_valid_time_utc)} UTC · 帧龄 ${format(observation.radar_age_minutes, 0)} 分钟` : "雷达：后端未接入雷达观测"}</p>{/if}
            <div class="metrics compact-metrics">
              {#each groupSpecs(groupIndex) as spec}
                <article class="metric">
                  <h3>{spec[1]}</h3>
                  <div class="metric-values">
                    {#each models as id}
                      {#if spec[0] === "aod"}
                        <div class="shared-reading"><span>{sharedAod.source}</span><strong>{sharedAod.value}</strong></div>
                      {:else}
                        <div><span class:ec={id === "ec"}>{nowcast ? "" : id.toUpperCase()}</span><strong class:compact-value={spec[0] === "cloud_layer"}>{metricValue(spec[0], reportFor(id), nowcast)}</strong></div>
                      {/if}
                    {/each}
                  </div>
                  <p>{nowcast && spec[0] === "geometric_path_blocking_risk" ? typeof observation.geometric_path_samples === "number" ? `太阳入射路径 · 基于 ${observation.geometric_path_samples} 个光路样本` : "光路样本数未提供" : spec[2]}</p>
                </article>
              {/each}
            </div>
          </section>
        {/each}
      </div>

      <section class="glass-card curve">
        <div class="curve-title"><h2>质量指数趋势</h2><span>{nowcast ? "卫星实况" : "GFS"} <i aria-hidden="true"></i>{#if !nowcast} EC <i class="ec" aria-hidden="true"></i>{/if}</span></div>
        {#if curves.length}
          <svg viewBox="0 0 690 190" role="img" aria-label="质量指数时间曲线">
            {#each [0, .5, 1, 1.5, 2, 2.5] as value}
              <line x1="42" x2="662" y1={y(value)} y2={y(value)} class="guide" />
              <text x="30" y={y(value) + 4} text-anchor="end">{value.toFixed(1)}</text>
            {/each}
            {#if selectedTimeMs !== null && selectedTimeMs >= low && selectedTimeMs <= high}
              <line x1={x(selectedTimeMs)} x2={x(selectedTimeMs)} y1="16" y2="164" class="selected-guide" />
            {/if}
            {#each curves as line}
              <polyline points={line.points.map((point) => `${x(point.time)},${y(point.value)}`).join(" ")} class:ec={line.id === "ec"} />
              {#each line.points as point}
                {@const isSelected = selectedTimeMs === point.time}
                <circle
                  cx={x(point.time)}
                  cy={y(point.value)}
                  r={isSelected ? "4.5" : "2.5"}
                  class:ec={line.id === "ec"}
                  class:active={isSelected}
                  role="button"
                  tabindex="0"
                  aria-label={`${line.id.toUpperCase()} ${chartTime(point.time)} 质量指数 ${point.value.toFixed(3)}`}
                  onclick={() => selectCurveTime(point.time)}
                  onkeydown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); selectCurveTime(point.time); } }}
                ><title>{chartTime(point.time)} · {point.value.toFixed(3)}</title></circle>
              {/each}
            {/each}
            <text x="42" y="183">{chartTime(low)}</text><text x="662" y="183" text-anchor="end">{chartTime(high)}</text>
          </svg>
        {:else}<p class="empty">{nowcast ? "等待实况分析" : "等待预测"}</p>{/if}
      </section>
      {#if !nowcast}
        <div class="model-selector" role="group" data-segmented aria-label="概览细节模式">
          {#each ["gfs", "ec"] as id}<button class:active={model === id} aria-pressed={model === id} onkeydown={selectionKeydown} onclick={() => { model = id; }}>{id.toUpperCase()}</button>{/each}
        </div>
      {/if}
      <div class="glass-card">
        <WebTrendChart report={selectedReport} {timezone} {selectedUtc} {nowcast} onSelect={selectTime} />
      </div>
      {#if !nowcast}<WebReportDetails report={selectedReport} {timezone} mode="overview" />{/if}
    {:else if !nowcast && modelError(result, model)}
      <div class="result-notice error-row">
        <p class="error">{model.toUpperCase()} 未完成：{modelError(result, model)}</p>
        <button type="button" class="copy-err-btn" title="复制错误信息" onclick={() => copyText(modelError(result, model))}>{#if copiedError}<Check size={12} />已复制{:else}<Copy size={12} />复制{/if}</button>
      </div>
    {:else if tab === "逐时台账"}
      <div class="glass-card">
        <WebHourlyLedger report={selectedReport} {timezone} {selectedUtc} onSelect={selectTime} emptyLabel={nowcast ? "等待实况分析" : "等待预测"} />
      </div>
    {:else}
      {#if request}
        {#if !online}<p class="profile-status" role="status">服务未连接，动态剖面暂不可用。</p>
        {:else if currentProfile?.phase === "ready" && currentProfile.crossSection}
          <div class="glass-card">
            {#if nowcast}<SatellitePathDiagnostics section={currentProfile.crossSection} utc={selectedUtc!} />
            {:else}<ProfileChart report={{ ...selectedReport, cross_section: currentProfile.crossSection }} />{/if}
          </div>
        {:else}<p class="profile-status" class:error={currentProfile?.phase === "error"} role="status">{currentProfile?.message || "正在读取所选时次剖面…"}</p>{/if}
      {:else if selectedReport}
        <p class="profile-status" role="status">{resultTimes.length ? "报告内嵌剖面 · 无动态资源" : "报告内嵌剖面 · 无可查询的 UTC 时次"}</p>
      {/if}
      {#if nowcast || !request}<div class="glass-card"><ProfileChart report={selectedReport} satellite={nowcast} /></div>{/if}
    {/if}
  </div>
  {/if}
</div>

<!-- 对齐 macOS 独立「诊断与时间窗」弹窗 -->
<dialog
  bind:this={diagnosticsDialog}
  class="diagnostics-dialog"
  aria-labelledby="diagnostics-dialog-title"
  oncancel={() => { diagnosticsOpen = false; }}
  onclose={() => { diagnosticsOpen = false; }}
>
  <header class="diag-header">
    <div>
      <h2 id="diagnostics-dialog-title">诊断与时间窗</h2>
      <p>{name} · {date} {phenomenon === "dawn" ? "朝霞" : "晚霞"}</p>
    </div>
    <div class="diag-controls">
      {#if !nowcast}
        <div class="model-selector" role="group" data-segmented aria-label="诊断模式">
          {#each ["gfs", "ec"] as id}<button class:active={model === id} aria-pressed={model === id} onkeydown={selectionKeydown} onclick={() => { model = id; }}>{id.toUpperCase()}</button>{/each}
        </div>
      {/if}
      <button type="button" class="diag-close" aria-label="关闭诊断" onclick={() => { diagnosticsOpen = false; }}><X size={15} /></button>
    </div>
  </header>
  <div class="diag-body">
    {#if !nowcast && modelError(result, model)}
      <p class="error result-notice">{model.toUpperCase()} 未完成：{modelError(result, model)}</p>
    {:else if selectedReport}
      <WebReportDetails report={selectedReport} {timezone} mode="diagnostics" />
    {:else}
      <p class="empty">暂无诊断数据</p>
    {/if}
  </div>
</dialog>

<style>
  .nowcast-status { margin-left: auto; color: var(--fs-ink2); font-size: 10px; white-space: nowrap; }
  .radar-timeliness { color: var(--fs-ink2); font-size: 10px; margin-bottom: 8px; }
  .nowcast-window { margin: 8px 0; padding: 6px 10px; border-radius: 8px; background: var(--fs-accent-soft); color: var(--fs-ink2); font-size: 11px; line-height: 1.6; }
  .empty-head { display: flex; align-items: center; gap: 12px; }
  .empty-head > :global(svg) { color: var(--fs-accent); flex-shrink: 0; }
  .empty-actions { display: flex; flex-wrap: wrap; align-items: center; gap: 12px; margin-top: 6px; }
  .primary-cta {
    display: inline-flex; align-items: center; gap: 6px;
    min-height: 36px; padding: 7px 14px; border-radius: var(--fs-radius-control, 8px);
    background: var(--fs-accent-gradient); color: var(--fs-on-accent); font-size: 12px; font-weight: 600;
  }
  .primary-cta:disabled { opacity: .45; cursor: default; }
  .link-action { display: inline-flex; align-items: center; gap: 4px; color: var(--fs-accent-link, var(--fs-accent)); font-size: 11.5px; font-weight: 500; }
  .link-action:hover { text-decoration: underline; text-underline-offset: 3px; }
  .uncomputed-metrics { margin-top: 10px; padding-top: 8px; border-top: 1px solid var(--fs-border); }
  .uncomputed-metrics summary { cursor: pointer; font-size: 11px; color: var(--fs-ink2); padding: 4px 0; }
  .uncomputed-metrics .metrics { margin-top: 8px; }
  .nowcast .forecast-hero { padding: 11px; }
  .nowcast .model-heading { display: none; }
  .nowcast .score-row { align-items: center; }
  .nowcast .score-row > div { flex: 1; min-width: 0; }
  .nowcast .score b { font-size: 28px; }
  .nowcast .best-time { border-left: 1px solid var(--fs-border); padding-left: 14px; align-items: flex-start; }
  .nowcast .best-time strong { font-size: 20px; }
  .nowcast .best-time small { font-size: 10px; color: var(--fs-ink2); overflow-wrap: anywhere; }
  .nowcast .compact-metrics { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .nowcast .metric-group { padding: 11px; }
  .nowcast .metrics { gap: 0; }
  .nowcast .metric { min-height: 66px; padding: 7px 10px; border: 0; border-radius: 0; background: transparent; border-left: 1px solid var(--fs-border); }
  .nowcast .metric:nth-child(3n + 1) { border-left: 0; }
  .nowcast .metric:nth-child(n + 4) { border-top: 1px solid var(--fs-border); }
  .nowcast .compact-metrics .metric:nth-child(n) { border-left: 0; border-top: 0; }
  .nowcast .compact-metrics .metric:nth-child(2n) { border-left: 1px solid var(--fs-border); }
  .nowcast .compact-metrics .metric:nth-child(n + 3) { border-top: 1px solid var(--fs-border); }
  .nowcast .metric h3 { margin-bottom: 3px; }
  .nowcast .metric-values { margin-bottom: 3px; }
  .nowcast .metric-values span:empty { display: none; }
  .nowcast { container-type: inline-size; }
  @container (max-width: 640px) {
    .nowcast .metric-group > .metrics { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .nowcast .metric-group > .metrics .metric:nth-child(n) { border-left: 0; border-top: 0; }
    .nowcast .metric-group > .metrics .metric:nth-child(2n) { border-left: 1px solid var(--fs-border); }
    .nowcast .metric-group > .metrics .metric:nth-child(n + 3) { border-top: 1px solid var(--fs-border); }
  }
  .nowcast :global(.plots) { grid-template-columns: minmax(0, 1fr); }
  .forecast-results { display: flex; flex-direction: column; min-width: 0; gap: 10px; padding-bottom: 18px; }
  .glass-card {
    padding: 15px 18px;
    border: 1px solid var(--fs-content-border);
    border-radius: var(--fs-radius-card, 16px);
    background: var(--fs-content-surface);
    backdrop-filter: var(--fs-content-filter);
    -webkit-backdrop-filter: var(--fs-content-filter);
    box-shadow: inset 0 1px 0 var(--fs-content-highlight), var(--fs-content-shadow);
  }
  .result-time { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; padding: 6px 0; color: var(--fs-ink2); font-size: 10.5px; }
  .result-time label { display: flex; align-items: center; gap: 8px; }
  .result-time select { min-height: 30px; max-width: 100%; border: 1px solid var(--fs-control-border); border-radius: 8px; padding: 4px 10px; color: var(--fs-ink); background: var(--fs-control); font: inherit; }
  .result-time time { overflow-wrap: anywhere; font-variant-numeric: tabular-nums; }
  .profile-status { padding: 12px 14px; border-radius: 10px; background: var(--fs-content-surface); border: 1px solid var(--fs-content-border); color: var(--fs-ink2); font-size: 11px; overflow-wrap: anywhere; }
  .action-summary { border-color: color-mix(in srgb, var(--fs-accent) 28%, var(--fs-border)); }
  .action-summary { padding: 9px 12px; }
  .forecast-hero { padding: 11px; }
  .action-heading { display: flex; align-items: center; gap: 8px; }
  .action-pill {
    padding: 2px 7px;
    border-radius: 999px;
    background: var(--fs-accent-soft);
    color: var(--fs-accent);
    font-size: 10px;
    font-weight: 600;
    flex-shrink: 0;
  }
  .action-heading > :global(svg) { color: var(--fs-accent); flex-shrink: 0; }
  .action-heading h2 { line-height: 1.4; font-size: 14px; font-weight: 650; }
  .summary-actions { display: flex; gap: 6px; margin-left: auto; flex-shrink: 0; }
  .summary-actions button { display: inline-flex; justify-content: center; align-items: center; width: 30px; height: 30px; border: 1px solid var(--fs-control-border); border-radius: 8px; background: var(--fs-control); color: var(--fs-ink2); transition: background 0.15s, color 0.15s; }
  .summary-actions button:hover { background: var(--fs-hover); color: var(--fs-ink); }
  .action-windows { display: flex; flex-direction: column; gap: 6px; margin-top: 10px; }
  .action-windows > div { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 14px; font-size: 11.5px; }
  .action-windows strong { width: 56px; font-size: 11px; }
  .action-windows span { display: inline-flex; align-items: center; gap: 5px; color: var(--fs-ink2); font-variant-numeric: tabular-nums; }
  .action-summary > p { font-size: 11px; color: var(--fs-teal); margin-top: 8px; }
  .result-empty { display: flex; flex-direction: column; align-items: flex-start; gap: 8px; padding: 22px 20px; color: var(--fs-ink2); }
  .result-empty > :global(svg) { color: var(--fs-accent); }
  .result-empty h2 { color: var(--fs-ink); font-size: 15px; }
  .result-empty p { font-size: 12px; }
  p { margin: 0; line-height: 1.6; }
  .hero-header { display: flex; align-items: baseline; gap: 8px; margin-bottom: 12px; }
  .hero-header strong { font-size: 12.5px; font-weight: 650; }
  .context { font-size: 11px; color: var(--fs-ink2); }
  .model-summaries { display: flex; gap: 14px; }
  .model-summary { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 8px; }
  .model-summary + .model-summary { padding-left: 14px; border-left: 1px solid var(--fs-content-border); }
  .model-heading { display: flex; align-items: center; justify-content: space-between; gap: 6px; }
  .model-heading strong { display: flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 650; }
  .status-tag { font-size: 10px; padding: 2px 7px; border-radius: 6px; border: 1px solid var(--fs-border); background: var(--fs-hover); color: var(--fs-ink2); font-weight: 500; }
  .status-tag.done { background: var(--fs-chip-done-bg); color: var(--fs-success); border-color: color-mix(in srgb, var(--fs-success) 30%, transparent); }
  .status-tag.error { background: var(--fs-chip-failed-bg); color: var(--fs-error); border-color: color-mix(in srgb, var(--fs-error) 30%, transparent); }
  .score-row p, .window-fallback { font-size: 11px; color: var(--fs-ink2); }
  i { display: inline-block; width: 6px; height: 6px; border-radius: 50%; background: var(--fs-accent); }
  .ec i, i.ec { background: var(--fs-cool); } .satellite i { background: var(--fs-success); }
  .score-row { display: flex; justify-content: space-between; align-items: flex-start; gap: 12px; }
  .score-block { flex: 1; min-width: 0; }
  .score { display: flex; align-items: baseline; gap: 5px; white-space: nowrap; }
  .score b { font-family: ui-monospace, SFMono-Regular, Consolas, monospace; font-size: 26px; font-weight: 600; line-height: 1.1; color: var(--fs-ink); font-variant-numeric: tabular-nums; }
  .score span { font-size: 10.5px; color: var(--fs-ink2); }
  .missing b { color: var(--fs-ink2) !important; }
  .quality-meter { height: 4px; width: 100%; max-width: 140px; margin: 5px 0 4px; border-radius: 999px; background: var(--fs-segment); overflow: hidden; }
  .quality-meter span { display: block; height: 100%; border-radius: 999px; background: var(--fs-accent-gradient); }
  .ec .quality-meter span { background: var(--fs-cool); }
  .satellite .quality-meter span { background: var(--fs-success); }
  .best-time { display: flex; flex-direction: column; align-items: flex-end; gap: 4px; }
  .best-time span { font-size: 10px; color: var(--fs-ink2); }
  .best-time strong { font-size: 18px; font-weight: 650; font-variant-numeric: tabular-nums; }
  .sky-timeline { display: flex; flex-direction: column; gap: 4px; }
  .sky-track { position: relative; height: 7px; border-radius: 999px; background: var(--fs-segment); overflow: visible; }
  .sky-fill { position: absolute; inset: 0; border-radius: 999px; background: var(--fs-accent-gradient); opacity: 0.9; }
  .sky-dot { position: absolute; top: 50%; width: 9px; height: 9px; transform: translate(-50%, -50%); border-radius: 50%; background: var(--fs-surface-strong); border: 2px solid var(--fs-success); box-shadow: 0 1px 3px rgba(0, 0, 0, 0.28); }
  .sky-labels { display: flex; justify-content: space-between; gap: 6px; font-size: 10px; color: var(--fs-ink2); font-variant-numeric: tabular-nums; }
  .sky-best { color: var(--fs-success); font-weight: 600; }
  .light-windows-row { display: flex; flex-wrap: wrap; gap: 6px; }
  .light-chip { display: inline-flex; align-items: center; gap: 4px; padding: 2px 8px; border-radius: 999px; font-size: 10px; font-variant-numeric: tabular-nums; border: 1px solid var(--fs-border); background: var(--fs-grouped, var(--fs-hover)); color: var(--fs-ink2); }
  .light-chip.golden :global(svg) { color: var(--fs-chart-illumination); }
  .light-chip.blue :global(svg) { color: var(--fs-cool); }
  .model-error-row, .error-row { display: flex; align-items: flex-start; justify-content: space-between; gap: 8px; }
  .copy-err-btn { display: inline-flex; align-items: center; gap: 4px; min-height: 28px; padding: 3px 8px; border-radius: 6px; border: 1px solid var(--fs-border); background: var(--fs-control); color: var(--fs-ink2); font-size: 10.5px; flex-shrink: 0; }
  .copy-err-btn:hover { color: var(--fs-ink); background: var(--fs-hover); }

  .analysis-bar {
    position: sticky;
    top: 0;
    z-index: 6;
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    gap: 10px;
    padding: 4px 0;
  }
  .analysis-tabs {
    display: inline-flex;
    justify-content: center;
    gap: 3px;
    padding: 3px;
    border: 1px solid var(--fs-border);
    border-radius: 999px;
    background: var(--fs-glass-strong);
    backdrop-filter: var(--fs-glass-filter);
    -webkit-backdrop-filter: var(--fs-glass-filter);
    box-shadow: var(--fs-panel-shadow);
  }
  .analysis-actions { display: flex; justify-content: flex-end; }
  .diag-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    min-height: 30px;
    padding: 4px 12px;
    border: 1px solid var(--fs-border);
    border-radius: 999px;
    background: var(--fs-glass-strong);
    backdrop-filter: var(--fs-glass-filter);
    -webkit-backdrop-filter: var(--fs-glass-filter);
    color: var(--fs-ink2);
    font-size: 11.5px;
    font-weight: 500;
    box-shadow: var(--fs-control-shadow);
    transition: background 0.15s, color 0.15s;
  }
  .diag-pill:hover:enabled { color: var(--fs-ink); background: var(--fs-control); }
  .diag-pill:disabled { opacity: .45; cursor: default; }

  button { color: var(--fs-ink2); font: inherit; border: 0; background: transparent; cursor: pointer; }
  .analysis-tabs button { min-height: 28px; padding: 4px 15px; border-radius: 999px; font-size: 11.5px; white-space: nowrap; transition: background 0.15s, color 0.15s; }
  .analysis-tabs button:hover { color: var(--fs-ink); }
  .analysis-tabs button.active { color: var(--fs-ink); background: var(--fs-control); box-shadow: var(--fs-segment-shadow); font-weight: 600; }

  .result-body { display: flex; flex-direction: column; gap: 10px; }
  h2 { margin: 0; font-size: 13px; font-weight: 650; }
  .metric-group { padding: 11px; }
  .metric-group > h2 { margin-bottom: 8px; color: var(--fs-ink2); font-size: 10.5px; font-weight: 600; }
  .metric-pair { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; align-items: stretch; }
  .metrics { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 0; }
  .forecast-results:not(.nowcast) .cloud-metrics { grid-template-columns: repeat(4, minmax(0, 1fr)); }
  .compact-metrics { grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 0; }
  .metric { min-height: 78px; padding: 0 10px; background: transparent; border: 0; border-left: 1px solid var(--fs-content-border); border-radius: 0; }
  .metric:first-child { padding-left: 0; border-left: 0; }
  .metric:last-child { padding-right: 0; }
  h3 { margin: 0 0 7px; font-size: 11px; font-weight: 550; color: var(--fs-ink); }
  .metric-values { display: flex; gap: 8px; margin-bottom: 6px; }
  .metric-values > div { display: flex; flex: 1; flex-direction: column; min-width: 0; gap: 2px; }
  .metric-values span { color: var(--fs-accent); font-size: 10px; font-weight: 600; }
  .metric-values span.ec { color: var(--fs-cool); }
  .metric-values strong { font-size: 16.5px; line-height: 1.25; font-weight: 650; overflow-wrap: anywhere; font-variant-numeric: tabular-nums; }
  .metric-values strong.compact-value { font-size: 13px; }
  .shared-reading span { color: var(--fs-cool) !important; }
  .metric p { font-size: 10px; color: var(--fs-ink2); }
  .curve-title { display: flex; justify-content: space-between; align-items: center; gap: 12px; }
  .curve-title span { font-size: 10.5px; color: var(--fs-ink2); display: inline-flex; align-items: center; gap: 6px; }
  svg { display: block; width: 100%; max-height: 210px; margin-top: 10px; }
  svg text { font-size: 10px; fill: var(--fs-ink2); }
  .guide { stroke: var(--fs-border); }
  .selected-guide { stroke: var(--fs-ink2); stroke-dasharray: 3 4; opacity: 0.6; }
  polyline { fill: none; stroke: var(--fs-accent); stroke-width: 2; }
  polyline.ec { stroke: var(--fs-cool); stroke-dasharray: 5 4; }
  circle { fill: var(--fs-accent); cursor: pointer; } circle.ec { fill: var(--fs-cool); }
  circle.active { stroke: var(--fs-ink); stroke-width: 1.5; }
  .empty { text-align: center; color: var(--fs-ink2); padding: 40px 12px; font-size: 12px; }
  .model-selector { align-self: flex-start; display: flex; gap: 2px; padding: 3px; border-radius: 9px; background: var(--fs-segment); border: 1px solid var(--fs-border); }
  .model-selector button { min-width: 60px; padding: 4px 11px; border-radius: 6px; font-size: 11px; }
  .model-selector button.active { color: var(--fs-ink); background: var(--fs-control); box-shadow: var(--fs-segment-shadow); font-weight: 600; }
  .error, .model-error-row .error { color: var(--fs-error); }
  .result-notice { padding: 16px 18px; border-radius: 12px; background: var(--fs-glass); border: 1px solid var(--fs-border); }

  .diagnostics-dialog {
    width: min(760px, calc(100vw - 28px));
    max-height: calc(100dvh - 36px);
    margin: auto;
    padding: 0;
    border: 1px solid var(--fs-border);
    border-radius: 16px;
    background: var(--fs-bg-strong);
    color: var(--fs-ink);
    box-shadow: var(--fs-shadow);
    overflow: hidden;
  }
  .diagnostics-dialog[open] { display: flex; flex-direction: column; }
  .diagnostics-dialog::backdrop { background: #0006; backdrop-filter: blur(5px); }
  .diag-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 18px;
    border-bottom: 1px solid var(--fs-border);
    background: var(--fs-toolbar);
  }
  .diag-header h2 { font-size: 15px; font-weight: 700; }
  .diag-header p { font-size: 11px; color: var(--fs-ink2); margin-top: 2px; }
  .diag-controls { display: flex; align-items: center; gap: 10px; }
  .diag-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    border-radius: 8px;
    border: 1px solid var(--fs-control-border);
    background: var(--fs-control);
    color: var(--fs-ink2);
  }
  .diag-close:hover { color: var(--fs-ink); background: var(--fs-hover); }
  .diag-body { flex: 1; overflow-y: auto; padding: 0 18px 18px; }

  @media (max-width: 1180px) {
    .metric-pair { grid-template-columns: 1fr; }
    .forecast-results:not(.nowcast) .cloud-metrics { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .forecast-results:not(.nowcast) .cloud-metrics .metric:nth-child(odd) { padding-left: 0; border-left: 0; }
    .forecast-results:not(.nowcast) .cloud-metrics .metric:nth-child(even) { padding-right: 0; border-left: 1px solid var(--fs-content-border); }
    .forecast-results:not(.nowcast) .cloud-metrics .metric:nth-child(n + 3) { padding-top: 10px; border-top: 1px solid var(--fs-content-border); }
  }
  @media (max-width: 1200px) and (min-width: 901px) { .score-row { flex-direction: column; } .best-time { align-items: flex-start; flex-direction: row; gap: 8px; } }
  @media (max-width: 720px) {
    .analysis-bar { grid-template-columns: 1fr auto; }
    .analysis-spacer { display: none; }
    .analysis-tabs { justify-self: start; }
  }
  @media (max-width: 600px) {
    .glass-card { padding: 14px; }
    .model-summaries { flex-direction: column; gap: 14px; }
    .model-summary + .model-summary { padding-left: 0; padding-top: 14px; border-left: 0; border-top: 1px solid var(--fs-border); }
    .analysis-tabs button { padding: 4px 10px; font-size: 11px; min-height: 36px; }
    .metrics, .compact-metrics { grid-template-columns: 1fr; gap: 8px; }
    .metrics .metric, .compact-metrics .metric,
    .forecast-results:not(.nowcast) .cloud-metrics .metric {
      min-height: 72px;
      padding: 8px 0;
      border-top: 1px solid var(--fs-content-border);
      border-left: 0;
    }
    .metrics .metric:first-child, .compact-metrics .metric:first-child,
    .forecast-results:not(.nowcast) .cloud-metrics .metric:first-child {
      padding-top: 0;
      border-top: 0;
    }
    .metric { min-height: 92px; }
    .metric-values strong { font-size: 19px; }
  }
  @media (pointer: coarse) {
    .summary-actions button, .diag-close, .diag-pill, .analysis-tabs button, .copy-err-btn { min-height: 44px; }
    .summary-actions button, .diag-close { width: 44px; }
  }
</style>
