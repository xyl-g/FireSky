<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { Network, RefreshCw, Square, CircleCheck, CircleAlert } from "@lucide/svelte";
  import { onEngineProgress, rpcStart, RpcError, type RpcRequestHandle } from "../ipc";
  import { formatMB, initialProbes, probeLabel, sourceTitle, type ProbeRow } from "../data-display";
  import { displayTime } from "../web-report-display";
  const browserZone = Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  let { online, generation, ecSource, aerosolSource, visible = true, onBusy = () => {} }: {
    online: boolean; generation: number; ecSource: string; aerosolSource: string; visible?: boolean; onBusy?: (busy: boolean) => void;
  } = $props();
  let rows = $state<ProbeRow[]>([]);
  let busy = $state(false), cancelling = $state(false), error = $state(""), checkedAt = $state(""), checkedAtUtc = $state("");
  let handle: RpcRequestHandle<{ datasets: ProbeRow[]; checked_at: string }> | null = null;
  let revision = 0, previousGeneration = -1, previousOnline = false, alive = true;
  let previousSource: string | undefined, previousAerosol: string | undefined;
  let activeSource = "", activeAerosol = "";
  const ecLabel = $derived(ecSource === "aws" ? "AWS 欧洲镜像" : ecSource === "google" ? "Google Cloud 镜像" : "ECMWF 官方");
  async function probe() {
    if (!online || busy) return;
    const current = revision, source = ecSource, aerosol = aerosolSource;
    activeSource = source; activeAerosol = aerosol;
    busy = true; cancelling = false; error = ""; checkedAt = "";
    rows = initialProbes(aerosol).map((row) => ({ ...row, state: "testing", detail: "正在连接数据源" }));
    try {
      handle = rpcStart("network_probe", { ecmwf_source: source, aerosol_source: aerosol });
      const result = await handle.result;
      if (!alive || current !== revision || cancelling || source !== ecSource || aerosol !== aerosolSource) return;
      rows = result.datasets;
      checkedAtUtc = result.checked_at;
      checkedAt = displayTime(result.checked_at, browserZone, true);
    } catch (cause) {
      if (!alive || current !== revision || source !== ecSource || aerosol !== aerosolSource) return;
      error = cancelling || (cause instanceof RpcError && cause.code === "cancelled")
        ? "探测已取消；未完成的数据源尚未证明可下载。" : cause instanceof Error ? cause.message : String(cause);
    } finally {
      if (alive && current === revision) {
        if (source !== ecSource || aerosol !== aerosolSource) {
          rows = initialProbes(aerosolSource); checkedAt = ""; error = "下载源已变更，请重新探测当前来源。";
        } else rows = rows.map((row) => row.state === "testing" ? { ...row, state: cancelling ? "cancelled" : "error", detail: "未完成探测" } : row);
        busy = false; cancelling = false; handle = null;
      }
    }
  }
  async function cancel() {
    if (!handle || cancelling) return;
    const active = handle, current = revision;
    cancelling = true;
    try { await active.cancel(); }
    catch (cause) { if (alive && current === revision && handle === active) error = cause instanceof Error ? cause.message : String(cause); }
  }
  export async function cancelTask() {
    const result = handle?.result;
    await cancel();
    if (result) await result.catch(() => undefined);
  }
  $effect(() => { onBusy(busy); });
  $effect(() => {
    if (generation === previousGeneration && online === previousOnline) return;
    previousGeneration = generation; previousOnline = online; ++revision;
    handle = null; busy = false; cancelling = false; rows = initialProbes(aerosolSource); error = ""; checkedAt = "";
  });
  $effect(() => {
    if (ecSource === previousSource && aerosolSource === previousAerosol) return;
    const changed = previousSource !== undefined;
    previousSource = ecSource; previousAerosol = aerosolSource;
    if (!changed) return;
    rows = initialProbes(aerosolSource); checkedAt = "";
    error = busy ? "下载源已变更，等待原探测结束后可重新探测。" : "";
  });
  onMount(() => {
    let stop: (() => void) | undefined;
    void onEngineProgress((id, event) => {
      if (id !== handle?.requestId || cancelling || activeSource !== ecSource || activeAerosol !== aerosolSource || !event.probe) return;
      const next = event.probe as unknown as ProbeRow;
      rows = rows.map((row) => row.source === next.source ? next : row);
    }).then((unsubscribe) => { if (alive) stop = unsubscribe; else unsubscribe(); }).catch(() => { if (alive) error = "进度订阅失败，请重新连接。"; });
    return () => stop?.();
  });
  onDestroy(() => { alive = false; ++revision; void handle?.cancel().catch(() => undefined); onBusy(false); });
</script>

<svelte:window onkeydown={(event) => { if (visible && busy && event.key === "Escape") void cancel(); }} />
<section class="download-probe" aria-labelledby="probe-title">
  <header><h2 id="probe-title"><Network size={16} />下载连通性</h2>
    {#if busy}<button disabled={cancelling} onclick={cancel}><Square size={14} />{cancelling ? "取消中…" : "取消探测"}</button>
    {:else}<button disabled={!online} onclick={probe}><Network size={14} />探测下载</button>{/if}
  </header>
  <p class="source">EC · {ecLabel} · AOD · {aerosolSource === "geos-fp" ? "NASA GEOS-FP（免密钥）" : "CAMS ADS"}</p>
  <div class="probe-list">
    {#each rows as row (row.source)}
      <div class="probe-row">
        <span class="probe-icon" class:ready={row.state === "passed"}>{#if row.state === "testing"}<RefreshCw size={17} class="spinning" />{:else if row.state === "passed"}<CircleCheck size={17} />{:else if row.state === "idle"}<Network size={17} />{:else}<CircleAlert size={17} />{/if}</span>
        <div class="probe-content"><div class="probe-name"><strong>{sourceTitle(row.source)}</strong><span class="probe-state" class:ready={row.state === "passed"} class:error={!["idle", "testing", "passed"].includes(row.state)}>{probeLabel(row.state)}</span></div>
          <div class="probe-detail">{#if row.host}<small>{row.host}</small>{/if}<span>{row.detail}</span></div>
          {#if row.bytes_received != null || row.elapsed_ms != null}<p class="measurement">{row.bytes_received == null ? "" : formatMB(row.bytes_received / 1024 / 1024)}{row.elapsed_ms == null ? "" : ` · ${(row.elapsed_ms / 1000).toFixed(1)} s`}</p>{/if}
        </div>
      </div>
    {/each}
  </div>
  <p class="probe-footer" aria-live="polite" title={checkedAtUtc ? `UTC ${checkedAtUtc}` : undefined}>{busy ? cancelling ? "正在停止探测" : "正在验证真实数据下载" : checkedAt ? `核验时间：${checkedAt} · ${rows.filter((row) => row.state === "passed").length}/${rows.length} 项下载验证通过` : "尚无本次网络的下载验证结果"}</p>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</section>

<style>
  section { padding: 16px 18px; border: 1px solid var(--fs-content-border); border-radius: var(--fs-radius-card, 16px); background: var(--fs-content-surface); backdrop-filter: var(--fs-content-filter); -webkit-backdrop-filter: var(--fs-content-filter); box-shadow: inset 0 1px 0 var(--fs-content-highlight), var(--fs-content-shadow); }
  header, h2, button { display: flex; align-items: center; gap: 8px; }
  header { justify-content: space-between; flex-wrap: wrap; }
  h2 { font-size: 13px; margin: 0; } h2 :global(svg) { color: var(--fs-accent); }
  p { font-size: 11px; line-height: 1.65; color: var(--fs-ink2); overflow-wrap: anywhere; }
  .source { margin: 10px 0; }
  .probe-row { display: flex; align-items: flex-start; gap: 12px; padding: 12px 0; border-bottom: 1px solid var(--fs-border); }
  .probe-row:last-child { border-bottom: 0; }
  .probe-icon { padding-top: 2px; color: var(--fs-ink2); flex-shrink: 0; }
  .probe-content { flex: 1; min-width: 0; }
  .probe-name { display: flex; justify-content: space-between; flex-wrap: wrap; gap: 6px; font-size: 12px; }
  .probe-state { padding: 2px 7px; border-radius: 6px; font-size: 10px; background: var(--fs-hover); color: var(--fs-ink2); }
  .ready { color: var(--fs-success); } .error { color: var(--fs-error); }
  .probe-detail { display: flex; flex-direction: column; gap: 2px; margin-top: 4px; color: var(--fs-ink2); font-size: 11px; line-height: 1.6; overflow-wrap: anywhere; }
  .measurement { margin: 4px 0; font-variant-numeric: tabular-nums; } .probe-footer { margin: 10px 0 0; }
  button { padding: 6px 10px; min-height: 32px; background: var(--fs-control); border: 1px solid var(--fs-control-border); border-radius: 8px; color: var(--fs-ink); font: inherit; font-size: 11px; cursor: pointer; }
  button:hover:enabled { background: var(--fs-hover); } button:disabled { opacity: .5; cursor: default; }
  :global(.download-probe .spinning) { animation: spin 1s linear infinite; } @keyframes spin { to { transform: rotate(360deg); } }
</style>
