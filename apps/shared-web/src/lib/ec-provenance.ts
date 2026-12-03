import type { RecordValue } from './forecast-display';

function record(value: unknown): RecordValue {
  return value !== null && typeof value === 'object' && !Array.isArray(value) ? value as RecordValue : {};
}

export function ecProvenance(report: RecordValue | null): RecordValue {
  const full = Object.fromEntries(Object.entries(record(report?.ecmwf_provenance)).filter(([, value]) => value != null));
  return { ...record(report?.data_provenance), ...full };
}

export function ecSourceRows(report: RecordValue | null): { label: string; value: string }[] {
  const p = ecProvenance(report);
  const semantics = String(p.cloud_semantics ?? '');
  const reasons: Record<string, string> = {
    unsupported_missing_model_level_cloud_fields: '缺少模型层云字段',
    public_open_data_only_total_cloud_cover: '旧缓存仅含总云量',
  };
  return [
    { label: '云场来源', value: semantics.startsWith('layer-hcc-mcc-lcc')
      ? 'HCC/MCC/LCC + RH 垂直分配代理' : semantics.startsWith('tcc-horizontal')
        ? 'TCC + RH 代理（分层云量缺失）' : '未记录' },
    { label: '云相限制', value: p.cloud_phase_semantics === 'unknown_without_model_level_clwc_ciwc'
      ? '未知：缺少模型层液水和冰含量' : String(p.cloud_phase_semantics ?? '未记录') },
    { label: '地面天气否决', value: record(p.surface_weather_gate).status === 'unavailable'
      ? '不可用：缺少能见度和降水率；不代表晴空' : '未记录' },
    { label: '数据限制', value: Array.isArray(p.unsupported_reasons) && p.unsupported_reasons.length
      ? p.unsupported_reasons.map((reason) => reasons[String(reason)] ?? String(reason)).join(' · ') : '未记录' },
    { label: '气溶胶来源', value: String(record(report?.aerosol).source ?? (p.cams_cache_used === true ? 'CAMS' : '未记录')) },
  ];
}
