<script lang="ts">
  import { Map, MapPin, KeyRound, CircleArrowDown, Play, ChartColumn, CloudSun, Clock } from "@lucide/svelte";
  import FireSkyMark from "./FireSkyMark.svelte";
  let { metadataReady, online, onMap, onCoordinates, onSettings, onCheck }: {
    metadataReady: boolean; online: boolean; onMap: () => void; onCoordinates: () => void;
    onSettings: () => void; onCheck: () => void;
  } = $props();
</script>

<section class="first-forecast" aria-label="首次预测">
  <header class="hero">
    <FireSkyMark size={36} />
    <div class="hero-copy">
      <h2>准备就绪，开始首次朝晚霞预测</h2>
      <p>预测完成后，这里会依次展示双模式行动结论、GFS 与 EC 独立指数、大气垂直剖面和逐时台账。</p>
    </div>
    <button type="button" class="start-cta" disabled={!online} onclick={onCheck}><Play size={14} />开始首次预测</button>
  </header>

  <div class="steps">
    <article><div><Map size={16} /><span>01</span></div><h3>选好地点</h3><p>搜索、地图选点或选择收藏点</p><button type="button" onclick={onMap}>打开地图</button></article>
    <article><div><MapPin size={16} /><span>02</span></div><h3>确认位置</h3><p>{metadataReady ? "海拔与时区已确认" : "确认海拔与时区"}</p><button type="button" onclick={onCoordinates}>调整坐标</button></article>
    <article><div><KeyRound size={16} /><span>03</span></div><h3>数据源</h3><p>{online ? "服务已连接" : "等待连接服务"}</p><button type="button" onclick={onSettings}>查看配置</button></article>
    <article><div><CircleArrowDown size={16} /><span>04</span></div><h3>预检与下载</h3><p>逐项确认缺失数据，过程中可取消</p><button type="button" disabled={!online} onclick={onCheck}>数据预检</button></article>
  </div>

  <footer class="capabilities">
    <span><ChartColumn size={13} />GFS 0.25° 与 EC 各自评分（0–2.5），不平均</span>
    <span><CloudSun size={13} />沿太阳光路查看高中低云层与地形遮挡</span>
    <span><Clock size={13} />给出推荐到达时段与可导出摘要</span>
  </footer>
</section>

<style>
  .first-forecast {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 18px 20px;
    background: var(--fs-content-surface);
    border: 1px solid color-mix(in srgb, var(--fs-accent) 28%, var(--fs-content-border));
    border-radius: var(--fs-radius-card, 16px);
    box-shadow: inset 0 1px 0 var(--fs-content-highlight), var(--fs-content-shadow);
    backdrop-filter: var(--fs-content-filter);
    -webkit-backdrop-filter: var(--fs-content-filter);
  }
  .hero { display: flex; align-items: center; gap: 14px; flex-wrap: wrap; }
  .hero-copy { flex: 1; min-width: 200px; }
  h2, h3, p { margin: 0; }
  h2 { font-size: 16px; font-weight: 650; }
  .hero-copy p { margin-top: 4px; font-size: 12px; color: var(--fs-ink2); line-height: 1.55; }
  .start-cta {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: 38px;
    padding: 8px 16px;
    border: 0;
    border-radius: var(--fs-radius-control, 8px);
    background: var(--fs-accent-gradient);
    color: var(--fs-on-accent);
    font: inherit;
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
    flex-shrink: 0;
  }
  .start-cta:disabled { opacity: .45; cursor: default; }
  .steps { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 10px; max-width: 960px; }
  article {
    display: flex;
    flex-direction: column;
    min-height: 112px;
    padding: 11px 12px;
    border: 1px solid var(--fs-border);
    border-radius: 10px;
    background: var(--fs-hover);
    min-width: 0;
  }
  article > div { display: flex; align-items: center; gap: 7px; margin-bottom: 8px; color: var(--fs-ink2); font-size: 11px; font-weight: 600; font-variant-numeric: tabular-nums; }
  article :global(svg) { color: var(--fs-accent); flex-shrink: 0; }
  h3 { font-size: 12.5px; font-weight: 600; }
  article p { font-size: 11px; line-height: 1.5; color: var(--fs-ink2); margin-top: 4px; overflow-wrap: anywhere; }
  article button {
    font: inherit;
    font-size: 11px;
    font-weight: 600;
    color: var(--fs-accent-link, var(--fs-accent));
    border: 0;
    background: transparent;
    padding: 10px 0 0;
    margin-top: auto;
    text-align: left;
    cursor: pointer;
  }
  article button:hover:enabled { text-decoration: underline; text-underline-offset: 3px; }
  article button:disabled { opacity: .45; cursor: default; }
  .capabilities {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 18px;
    padding-top: 12px;
    border-top: 1px solid var(--fs-border);
    font-size: 11px;
    color: var(--fs-ink2);
  }
  .capabilities span { display: inline-flex; align-items: center; gap: 6px; }
  .capabilities :global(svg) { color: var(--fs-accent); flex-shrink: 0; }
  @media (max-width: 1100px) { .steps { grid-template-columns: repeat(2, minmax(0, 1fr)); } }
  @media (max-width: 600px) {
    .first-forecast { padding: 14px; }
    .start-cta { width: 100%; justify-content: center; min-height: 44px; }
    .steps { grid-template-columns: 1fr; }
    article button { min-height: 44px; display: inline-flex; align-items: center; }
  }
</style>
