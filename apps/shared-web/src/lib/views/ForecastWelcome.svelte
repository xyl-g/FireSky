<script lang="ts">
  import { Map, MapPin, KeyRound, CircleArrowDown, Sparkles, ChartColumn, CloudSun, Clock } from "@lucide/svelte";
  import FireSkyMark from "./FireSkyMark.svelte";
  let { metadataReady, online, onMap, onCoordinates, onSettings, onCheck }: {
    metadataReady: boolean; online: boolean; onMap: () => void; onCoordinates: () => void;
    onSettings: () => void; onCheck: () => void;
  } = $props();
</script>

<section class="first-forecast" aria-label="首次预测">
  <header><Sparkles size={17} /><h2>首次预测 · 四步完成</h2><span>每一步都可稍后调整</span></header>
  <div class="steps">
    <article><div><Map size={18} /><span>01</span></div><h3>选好地点</h3><p>搜索、地图选点或选择收藏点</p><button onclick={onMap}>打开地图</button></article>
    <article><div><MapPin size={18} /><span>02</span></div><h3>确认位置</h3><p>{metadataReady ? "海拔与时区已确认" : "确认海拔与时区"}</p><button onclick={onCoordinates}>调整坐标</button></article>
    <article><div><KeyRound size={18} /><span>03</span></div><h3>数据源</h3><p>{online ? "服务已连接" : "等待连接服务"}</p><button onclick={onSettings}>查看配置</button></article>
    <article><div><CircleArrowDown size={18} /><span>04</span></div><h3>预检与下载</h3><p>逐项确认缺失数据，过程中可取消</p><button disabled={!online} onclick={onCheck}>数据预检</button></article>
  </div>
  <p class="note">首次下载量取决于本机缺失的数据集；预检会列出本次所需文件与状态。</p>
</section>
<section class="welcome" aria-label="预测空态">
  <header><FireSkyMark size={34} /><div><h2>准备就绪，开始首次朝晚霞预测</h2><p>预测完成后，这里会依次展示双模式行动结论、GFS 与 EC 独立指数、大气垂直剖面和逐时台账。</p></div></header>
  <div class="features">
    <article><h3><ChartColumn size={17} />双模式独立对比</h3><p>GFS 0.25° 与 EC 公开数据各自评分（0–2.5），不平均、不互相填补。</p></article>
    <article><h3><CloudSun size={17} />太阳方向大气剖面</h3><p>沿太阳光路查看高中低云层、地形遮挡与理论受光高度。</p></article>
    <article><h3><Clock size={17} />最佳时刻与窗口</h3><p>给出推荐到达时段、主要限制因素，并支持导出摘要。</p></article>
  </div>
</section>

<style>
  section { padding: 16px; background: var(--fs-glass); border: 1px solid var(--fs-edge); border-radius: 16px; box-shadow: var(--fs-panel-shadow); backdrop-filter: var(--fs-glass-filter); -webkit-backdrop-filter: var(--fs-glass-filter); }
  .first-forecast { border-color: color-mix(in srgb, var(--fs-accent) 30%, var(--fs-edge)); margin-bottom: 10px; }
  header { display: flex; align-items: center; gap: 10px; margin-bottom: 14px; }
  header > :global(svg), article :global(svg) { color: var(--fs-accent); flex-shrink: 0; }
  h2, h3, p { margin: 0; }
  h2 { font-size: 14px; font-weight: 600; }
  header > span { margin-left: auto; font-size: 10px; color: var(--fs-ink2); }
  .steps { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 10px; max-width: 900px; }
  article { padding: 10px; border: 1px solid var(--fs-border); border-radius: 8px; background: var(--fs-hover); min-width: 0; }
  .steps article { display: flex; flex-direction: column; min-height: 116px; }
  .steps article > div { display: flex; align-items: center; gap: 8px; margin-bottom: 10px; color: var(--fs-ink2); font-size: 11px; font-weight: 600; }
  h3 { display: flex; align-items: center; gap: 8px; font-size: 12px; font-weight: 600; }
  p { font-size: 11px; line-height: 1.5; color: var(--fs-ink2); margin-top: 4px; overflow-wrap: anywhere; }
  button { font: inherit; font-size: 11px; font-weight: 600; color: var(--fs-accent); border: 0; background: transparent; padding: 12px 0 0; margin-top: auto; text-align: left; cursor: pointer; }
  button:disabled { opacity: .45; }
  .note { margin-top: 10px; font-size: 10px; }
  .welcome header { margin: 4px 0 18px; gap: 18px; }
  .welcome header > div { min-width: 0; }
  .welcome header :global(svg) { flex-shrink: 0; }
  .features { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 10px; max-width: 900px; }
  @media (max-width: 1100px) { .steps { grid-template-columns: repeat(2, minmax(0, 1fr)); } .features { grid-template-columns: 1fr; } }
  @media (max-width: 600px) { header { flex-wrap: wrap; } header > span { margin-left: 0; } .welcome header { flex-wrap: nowrap; } .steps { grid-template-columns: 1fr; } }
</style>
