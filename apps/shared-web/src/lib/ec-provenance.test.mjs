import test from 'node:test';
import assert from 'node:assert/strict';
import { ecProvenance, ecSourceRows } from './ec-provenance.ts';

test('full EC provenance wins while missing/null fields fall back', () => {
  const report = { data_provenance: { cloud_semantics: 'tcc-horizontal', cams_cache_used: true },
    ecmwf_provenance: { cloud_semantics: 'layer-hcc-mcc-lcc-occupancy', cams_cache_used: null },
    aerosol: { source: 'geos-fp-live' } };
  assert.equal(ecProvenance(report).cams_cache_used, true);
  const rows = ecSourceRows(report);
  assert.match(rows[0].value, /HCC\/MCC\/LCC/);
  assert.equal(rows[4].value, 'geos-fp-live');
});

test('legacy EC limitations arrays are visible and unknown reasons survive', () => {
  const report = { ecmwf_provenance: { cloud_semantics: 'tcc-horizontal-occupancy',
    cloud_phase_semantics: 'unknown_without_model_level_clwc_ciwc',
    surface_weather_gate: { status: 'unavailable' },
    unsupported_reasons: ['public_open_data_only_total_cloud_cover', 'new_limit'] } };
  const rows = ecSourceRows(report);
  assert.match(rows[0].value, /分层云量缺失/);
  assert.match(rows[1].value, /未知/);
  assert.match(rows[2].value, /不代表晴空/);
  assert.equal(rows[3].value, '旧缓存仅含总云量 · new_limit');
});

test('missing historical metadata does not fabricate a cloud or aerosol source', () => {
  assert.ok(ecSourceRows({}).every((row) => row.value === '未记录'));
  assert.ok(ecSourceRows(null).every((row) => row.value === '未记录'));
});
