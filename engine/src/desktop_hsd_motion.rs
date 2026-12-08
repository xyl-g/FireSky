//! Native cross-correlation motion diagnostics for exported compact HSD frames.
//!
//! Cloud displacement is estimated from the energy-weighted cross-correlation
//! of the Hann-windowed B13 pair (rather than a fully whitened phase
//! correlation, which amplifies quantization/sensor noise on smooth fields).
//! The integer peak is refined to sub-pixel precision by parabolic
//! interpolation of the periodic correlation magnitudes, and the quality
//! correlation is measured at that refined shift with wrapped bilinear
//! sampling, so slow cloud drift is no longer quantized to whole pixels per
//! frame pair.
//!
//! When older frames are supplied (`earlier_manifests`), each consecutive pair
//! is estimated independently and the per-pair velocities are combined into a
//! correlation- and recency-weighted mean anchored to the latest pair. Earlier
//! pairs that contradict the latest velocity are rejected as outliers, and a
//! latest pair contradicted by a majority of earlier pairs is gated to
//! `unknown`. With only two frames the result is identical to the single-pair
//! estimate. The output contract and `strong`/`unknown` gate are unchanged.

use crate::tensor_bundle::{regular_identity, verify_files, F32Bundle, SourceIdentity};
use crate::time_contract;
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const DEFAULT_MIN_OVERLAP: f64 = 0.85;
const DEFAULT_MIN_CORRELATION: f64 = 0.35;
const MAX_CELLS: usize = 16_000_000;
const MAX_MOTION_CACHE: usize = 64;
const MAX_FRAMES: usize = 8;
const MAX_BLOCK_FIELD_PAIRS: usize = 3;
const VELOCITY_CONSISTENCY_FLOOR: f64 = 3.0;
const VELOCITY_CONSISTENCY_RATIO: f64 = 0.6;
const LAGRANGIAN_DELTA_BOUND_K: f64 = 50.0;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    previous_manifest: PathBuf,
    latest_manifest: PathBuf,
    #[serde(default)]
    earlier_manifests: Vec<PathBuf>,
    #[serde(default = "default_min_overlap")]
    min_overlap: f64,
    #[serde(default = "default_min_correlation")]
    min_correlation: f64,
    /// Optional lookup/evaluation UTC timestamp; when present, `age_minutes` is
    /// reported as `latest` relative to `lookup` time rather than the pair interval.
    #[serde(default)]
    lookup_time_utc: Option<String>,
}

fn default_min_overlap() -> f64 {
    DEFAULT_MIN_OVERLAP
}

fn default_min_correlation() -> f64 {
    DEFAULT_MIN_CORRELATION
}

struct Frame {
    valid_time: chrono::DateTime<chrono::Utc>,
    shape: [usize; 2],
    values: Vec<f64>,
    center_lat_lon: Option<(f64, f64)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ManifestVersion {
    manifest: SourceIdentity,
    band_b13: SourceIdentity,
}

struct CachedMotion {
    previous: ManifestVersion,
    latest: ManifestVersion,
    earlier: Vec<ManifestVersion>,
    min_overlap: u64,
    min_correlation: u64,
    result: Value,
}

static MOTION_CACHE: OnceLock<Mutex<VecDeque<CachedMotion>>> = OnceLock::new();

fn manifest_version(path: &Path) -> Result<ManifestVersion, String> {
    if !path.is_absolute() {
        return Err("HSD motion manifests must be absolute".into());
    }
    let root = path.parent().ok_or("HSD motion manifest has no parent")?;
    Ok(ManifestVersion {
        manifest: regular_identity(path)?,
        band_b13: regular_identity(&root.join("band_b13.npy"))?,
    })
}

fn cached_motion(
    previous: &ManifestVersion,
    latest: &ManifestVersion,
    earlier: &[ManifestVersion],
    min_overlap: f64,
    min_correlation: f64,
) -> Option<Value> {
    let mut cache = MOTION_CACHE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let position = cache.iter().position(|entry| {
        entry.previous == *previous
            && entry.latest == *latest
            && entry.earlier == earlier
            && entry.min_overlap == min_overlap.to_bits()
            && entry.min_correlation == min_correlation.to_bits()
    })?;
    let entry = cache.remove(position)?;
    let result = entry.result.clone();
    cache.push_back(entry);
    Some(result)
}

fn remember_motion(
    previous: ManifestVersion,
    latest: ManifestVersion,
    earlier: Vec<ManifestVersion>,
    min_overlap: f64,
    min_correlation: f64,
    result: &Value,
) {
    let mut cache = MOTION_CACHE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    cache.retain(|entry| {
        entry.previous != previous
            || entry.latest != latest
            || entry.earlier != earlier
            || entry.min_overlap != min_overlap.to_bits()
            || entry.min_correlation != min_correlation.to_bits()
    });
    cache.push_back(CachedMotion {
        previous,
        latest,
        earlier,
        min_overlap: min_overlap.to_bits(),
        min_correlation: min_correlation.to_bits(),
        result: result.clone(),
    });
    while cache.len() > MAX_MOTION_CACHE {
        cache.pop_front();
    }
}

fn frame(path: &Path) -> Result<Frame, String> {
    if !path.is_absolute() {
        return Err("HSD motion manifests must be absolute".into());
    }
    let verified = verify_files(path, "hsd-compact-frame-v1")?;
    let metadata = verified
        .metadata
        .as_object()
        .ok_or("HSD motion frame metadata is not an object")?;
    let valid_time = time_contract::parse_utc(
        metadata
            .get("valid_time_utc")
            .and_then(Value::as_str)
            .ok_or("HSD motion frame time is missing")?,
    )?;
    let shape = verified
        .shapes
        .get("band_b13")
        .ok_or("HSD motion frame is missing B13")?;
    if shape.len() != 2 {
        return Err("HSD motion B13 must be two-dimensional".into());
    }
    let height = usize::try_from(shape[0]).map_err(|_| "HSD motion height is too large")?;
    let width = usize::try_from(shape[1]).map_err(|_| "HSD motion width is too large")?;
    let cells = height
        .checked_mul(width)
        .ok_or("HSD motion shape overflows")?;
    if height == 0 || width == 0 || cells > MAX_CELLS {
        return Err("HSD motion frame shape exceeds bounds".into());
    }
    let bundle = F32Bundle::<Value>::open(path, "hsd-compact-frame-v1", &verified.source)?;
    let rows = bundle.rows::<1>("band_b13", shape)?;
    bundle.revalidate()?;
    let values = rows.into_iter().map(|[value]| f64::from(value)).collect();
    let center_lat = metadata
        .get("target_lat")
        .or_else(|| metadata.get("center_lat"))
        .or_else(|| metadata.get("observer_lat"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite());
    let center_lon = metadata
        .get("target_lon")
        .or_else(|| metadata.get("center_lon"))
        .or_else(|| metadata.get("observer_lon"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite());
    let center_lat_lon = center_lat.zip(center_lon);
    Ok(Frame {
        valid_time,
        shape: [height, width],
        values,
        center_lat_lon,
    })
}

fn fft2_with_scratch(
    values: &mut [Complex<f64>],
    height: usize,
    width: usize,
    row_fft: &Arc<dyn rustfft::Fft<f64>>,
    column_fft: &Arc<dyn rustfft::Fft<f64>>,
    inverse: bool,
    column: &mut Vec<Complex<f64>>,
    fft_scratch: &mut Vec<Complex<f64>>,
) {
    let row_scratch_len = row_fft.get_inplace_scratch_len();
    let column_scratch_len = column_fft.get_inplace_scratch_len();
    let required_scratch = row_scratch_len.max(column_scratch_len);
    if fft_scratch.len() < required_scratch {
        fft_scratch.resize(required_scratch, Complex::new(0.0, 0.0));
    }
    for row in values.chunks_exact_mut(width) {
        row_fft.process_with_scratch(row, &mut fft_scratch[..row_scratch_len]);
    }
    column.resize(height, Complex::new(0.0, 0.0));
    for x in 0..width {
        for y in 0..height {
            column[y] = values[y * width + x];
        }
        column_fft.process_with_scratch(column, &mut fft_scratch[..column_scratch_len]);
        for y in 0..height {
            values[y * width + x] = column[y];
        }
    }
    if inverse {
        let scale = 1.0 / (height * width) as f64;
        for value in values {
            *value *= scale;
        }
    }
}

fn subpixel_offset(
    map: &[Complex<f64>],
    width: usize,
    height: usize,
    peak_y: usize,
    peak_x: usize,
) -> (f64, f64) {
    let magnitude = |y: usize, x: usize| map[y * width + x].re;
    let axis = |left: f64, center: f64, right: f64| {
        let denominator = left - 2.0 * center + right;
        if !denominator.is_finite() || denominator >= 0.0 {
            return 0.0;
        }
        (0.5 * (left - right) / denominator).clamp(-0.5, 0.5)
    };
    let center = magnitude(peak_y, peak_x);
    let offset_x = axis(
        magnitude(peak_y, (peak_x + width - 1) % width),
        center,
        magnitude(peak_y, (peak_x + 1) % width),
    );
    let offset_y = axis(
        magnitude((peak_y + height - 1) % height, peak_x),
        center,
        magnitude((peak_y + 1) % height, peak_x),
    );
    (offset_x, offset_y)
}

fn shifted_bilinear_into(
    values: &[f64],
    shape: [usize; 2],
    shift_x: f64,
    shift_y: f64,
    result: &mut Vec<f64>,
) {
    let [height, width] = shape;
    result.clear();
    result.reserve(values.len().saturating_sub(result.capacity()));
    for y in 0..height {
        let source_y = y as f64 - shift_y;
        let y0 = source_y.floor();
        let wy = source_y - y0;
        let row0 = (y0 as isize).rem_euclid(height as isize) as usize;
        let row1 = (y0 as isize + 1).rem_euclid(height as isize) as usize;
        for x in 0..width {
            let source_x = x as f64 - shift_x;
            let x0 = source_x.floor();
            let wx = source_x - x0;
            let col0 = (x0 as isize).rem_euclid(width as isize) as usize;
            let col1 = (x0 as isize + 1).rem_euclid(width as isize) as usize;
            result.push(
                (1.0 - wy) * (1.0 - wx) * values[row0 * width + col0]
                    + (1.0 - wy) * wx * values[row0 * width + col1]
                    + wy * (1.0 - wx) * values[row1 * width + col0]
                    + wy * wx * values[row1 * width + col1],
            );
        }
    }
}

fn shifted_bilinear(values: &[f64], shape: [usize; 2], shift_x: f64, shift_y: f64) -> Vec<f64> {
    let mut result = Vec::with_capacity(values.len());
    shifted_bilinear_into(values, shape, shift_x, shift_y, &mut result);
    result
}

fn hann_weight(index: usize, size: usize) -> f64 {
    if size <= 1 {
        1.0
    } else {
        0.5 * (1.0 - (2.0 * std::f64::consts::PI * index as f64 / (size - 1) as f64).cos())
    }
}

fn unknown(
    previous: &Frame,
    latest: &Frame,
    overlap_ratio: f64,
    age_minutes: f64,
    pair_count: usize,
) -> Value {
    json!({
        "contract": "rust-desktop-nowcast-hsd-motion-v1",
        "runtime_python_used": false,
        "dx_px_per_hour": 0.0,
        "dy_px_per_hour": 0.0,
        "correlation": 0.0,
        "overlap_ratio": overlap_ratio,
        "age_minutes": age_minutes,
        "quality": "unknown",
        "pair_count": pair_count,
        "lagrangian_b13_trend_k_per_hour": Value::Null,
        "previous_time_utc": time_contract::iso(previous.valid_time),
        "latest_time_utc": time_contract::iso(latest.valid_time),
    })
}

pub fn execute(params: Params) -> Result<Value, String> {
    if !params.min_overlap.is_finite()
        || !(0.0..=1.0).contains(&params.min_overlap)
        || !params.min_correlation.is_finite()
        || !(0.0..=1.0).contains(&params.min_correlation)
    {
        return Err("invalid HSD motion thresholds".into());
    }
    if params.earlier_manifests.len() + 2 > MAX_FRAMES {
        return Err("HSD motion frame count exceeds the supported bound".into());
    }
    let previous_version = manifest_version(&params.previous_manifest)?;
    let latest_version = manifest_version(&params.latest_manifest)?;
    let earlier_versions = params
        .earlier_manifests
        .iter()
        .map(|path| manifest_version(path))
        .collect::<Result<Vec<_>, _>>()?;
    let mut result = if let Some(cached) = cached_motion(
        &previous_version,
        &latest_version,
        &earlier_versions,
        params.min_overlap,
        params.min_correlation,
    ) {
        cached
    } else {
        let computed = execute_uncached(&params)?;
        remember_motion(
            previous_version,
            latest_version,
            earlier_versions,
            params.min_overlap,
            params.min_correlation,
            &computed,
        );
        computed
    };
    if let Some(lookup_utc) = params.lookup_time_utc.as_deref() {
        let lookup_time = time_contract::parse_utc(lookup_utc)?;
        let latest_utc = result
            .get("latest_time_utc")
            .and_then(Value::as_str)
            .ok_or("HSD motion result missing latest_time_utc")?;
        let latest_time = time_contract::parse_utc(latest_utc)?;
        let delta_us = lookup_time
            .signed_duration_since(latest_time)
            .num_microseconds()
            .ok_or("HSD motion lookup age overflows")?;
        if let Some(obj) = result.as_object_mut() {
            obj.insert(
                "age_minutes".into(),
                json!((delta_us as f64 / 60_000_000.0).max(0.0)),
            );
        }
    }
    Ok(result)
}

#[derive(Clone, Copy)]
struct PairMotion {
    shift_x: f64,
    shift_y: f64,
    correlation: f64,
    overlap_ratio: f64,
    age_minutes: f64,
    strong: bool,
}

/// Linear-time O(N) thermal cloud-mask threshold detection: when a frame spans
/// both warm surface/coastline (`p90 >= 278 K`) and cold cloud tops
/// (`p90 - p05 >= 15 K`), returns the sigmoid threshold so warm ground gradients
/// are attenuated while clouds retain full weight.
fn thermal_cloud_mask_threshold(previous: &[f64], latest: &[f64], finite: &[bool]) -> Option<f64> {
    let mut sample_temps: Vec<f64> = previous
        .iter()
        .zip(latest)
        .zip(finite)
        .filter_map(|((l, r), valid)| valid.then_some(0.5 * (l + r)))
        .collect();
    let n = sample_temps.len();
    if n < 20 {
        return None;
    }
    let idx_p05 = n / 20;
    let idx_p90 = (n * 9) / 10;
    let (_, p05_ref, _) = sample_temps.select_nth_unstable_by(idx_p05, f64::total_cmp);
    let p05 = *p05_ref;
    let (_, p90_ref, _) = sample_temps.select_nth_unstable_by(idx_p90, f64::total_cmp);
    let p90 = *p90_ref;
    (p90 >= 278.0 && p90 - p05 >= 15.0).then(|| (p90 - 14.0).min(276.0))
}

#[inline]
fn thermal_cloud_mask_weight(temp_k: f64, valid: bool, threshold: Option<f64>) -> f64 {
    let Some(threshold) = threshold else {
        return 1.0;
    };
    if !valid {
        return 0.0;
    }
    let cold_signal = ((threshold - temp_k) / 3.0).clamp(-10.0, 10.0);
    0.02 + 0.98 / (1.0 + (-cold_signal).exp())
}

fn pair_motion(
    previous: &Frame,
    latest: &Frame,
    min_overlap: f64,
    min_correlation: f64,
    planner: &mut FftPlanner<f64>,
) -> Result<PairMotion, String> {
    if previous.shape != latest.shape {
        return Err("satellite motion frames must have matching 2-D grids".into());
    }
    let delta = latest.valid_time.signed_duration_since(previous.valid_time);
    let delta_seconds = delta
        .num_microseconds()
        .ok_or("HSD motion interval overflows")? as f64
        / 1_000_000.0;
    if !(0.0..=2.0 * 3600.0).contains(&delta_seconds) || delta_seconds <= 0.0 {
        return Err("HSD motion frame interval is outside the supported range".into());
    }
    let finite: Vec<bool> = previous
        .values
        .iter()
        .zip(&latest.values)
        .map(|(left, right)| left.is_finite() && right.is_finite())
        .collect();
    let finite_count = finite.iter().filter(|value| **value).count();
    let overlap_ratio = finite_count as f64 / finite.len().max(1) as f64;
    let age_minutes = delta_seconds / 60.0;
    let gated = PairMotion {
        shift_x: 0.0,
        shift_y: 0.0,
        correlation: 0.0,
        overlap_ratio,
        age_minutes,
        strong: false,
    };
    if finite_count == 0 || overlap_ratio < min_overlap {
        return Ok(gated);
    }
    let common_count = finite_count
        .checked_mul(2)
        .ok_or("HSD motion count overflow")?;
    let common_sum: f64 = previous
        .values
        .iter()
        .zip(&latest.values)
        .zip(&finite)
        .filter_map(|((left, right), valid)| valid.then_some(left + right))
        .sum();
    let common_mean = common_sum / common_count as f64;
    let mut previous_work = Vec::with_capacity(previous.values.len());
    let mut latest_work = Vec::with_capacity(latest.values.len());
    for ((left, right), valid) in previous.values.iter().zip(&latest.values).zip(&finite) {
        previous_work.push(if *valid { *left } else { common_mean });
        latest_work.push(if *valid { *right } else { common_mean });
    }
    let previous_mean = previous_work.iter().sum::<f64>() / previous_work.len() as f64;
    let latest_mean = latest_work.iter().sum::<f64>() / latest_work.len() as f64;
    for (left, right) in previous_work.iter_mut().zip(&mut latest_work) {
        *left -= previous_mean;
        *right -= latest_mean;
    }
    let previous_std = (previous_work.iter().map(|value| value * value).sum::<f64>()
        / previous_work.len() as f64)
        .sqrt();
    let latest_std = (latest_work.iter().map(|value| value * value).sum::<f64>()
        / latest_work.len() as f64)
        .sqrt();
    if previous_std < 1e-4 || latest_std < 1e-4 {
        return Ok(gated);
    }

    let [height, width] = previous.shape;
    let row_forward = planner.plan_fft_forward(width);
    let column_forward = planner.plan_fft_forward(height);
    let row_inverse = planner.plan_fft_inverse(width);
    let column_inverse = planner.plan_fft_inverse(height);
    let cloud_mask_threshold =
        thermal_cloud_mask_threshold(&previous.values, &latest.values, &finite);
    let hann_x: Vec<f64> = (0..width).map(|x| hann_weight(x, width)).collect();
    let mut previous_fft = Vec::with_capacity(previous_work.len());
    let mut latest_fft = Vec::with_capacity(latest_work.len());
    for y in 0..height {
        let wy = hann_weight(y, height);
        let row_off = y * width;
        for (x, &wx) in hann_x.iter().enumerate() {
            let idx = row_off + x;
            let hann = wy * wx;
            let prev_mask =
                thermal_cloud_mask_weight(previous.values[idx], finite[idx], cloud_mask_threshold);
            let latest_mask =
                thermal_cloud_mask_weight(latest.values[idx], finite[idx], cloud_mask_threshold);
            previous_fft.push(Complex::new(previous_work[idx] * prev_mask * hann, 0.0));
            latest_fft.push(Complex::new(latest_work[idx] * latest_mask * hann, 0.0));
        }
    }
    // Remove DC after windowing when thermal cloud masking is active so masked
    // clear-sky pixels stay flat at zero instead of forming a stationary Hann hill.
    if cloud_mask_threshold.is_some() {
        let n = previous_fft.len() as f64;
        let prev_dc = previous_fft.iter().map(|c| c.re).sum::<f64>() / n;
        let latest_dc = latest_fft.iter().map(|c| c.re).sum::<f64>() / n;
        for (p, l) in previous_fft.iter_mut().zip(&mut latest_fft) {
            p.re -= prev_dc;
            l.re -= latest_dc;
        }
    }
    let mut column = Vec::with_capacity(height);
    let mut fft_scratch = Vec::new();
    fft2_with_scratch(
        &mut previous_fft,
        height,
        width,
        &row_forward,
        &column_forward,
        false,
        &mut column,
        &mut fft_scratch,
    );
    fft2_with_scratch(
        &mut latest_fft,
        height,
        width,
        &row_forward,
        &column_forward,
        false,
        &mut column,
        &mut fft_scratch,
    );
    let mut correlation_map = Vec::with_capacity(previous_fft.len());
    for (latest_value, previous_value) in latest_fft.iter().zip(&previous_fft) {
        correlation_map.push(*latest_value * previous_value.conj());
    }
    let row_inverse = row_inverse;
    let column_inverse = column_inverse;
    fft2_with_scratch(
        &mut correlation_map,
        height,
        width,
        &row_inverse,
        &column_inverse,
        true,
        &mut column,
        &mut fft_scratch,
    );
    let mut peak_index = 0usize;
    let mut peak_value = f64::NEG_INFINITY;
    for (index, value) in correlation_map.iter().enumerate() {
        let magnitude = value.re;
        if magnitude > peak_value {
            peak_value = magnitude;
            peak_index = index;
        }
    }
    let peak_y = peak_index / width;
    let peak_x = peak_index % width;
    let (offset_x, offset_y) = subpixel_offset(&correlation_map, width, height, peak_y, peak_x);
    let mut shift_x = peak_x as f64 + offset_x;
    let mut shift_y = peak_y as f64 + offset_y;
    if shift_x > width as f64 / 2.0 {
        shift_x -= width as f64;
    }
    if shift_y > height as f64 / 2.0 {
        shift_y -= height as f64;
    }
    let max_shift = 0.20 * height.min(width) as f64;
    if shift_x.abs() > max_shift || shift_y.abs() > max_shift {
        return Ok(gated);
    }

    let shifted = shifted_bilinear(&previous_work, previous.shape, shift_x, shift_y);
    let selected_count = finite_count as f64;
    let selected_previous_mean = shifted
        .iter()
        .zip(&latest_work)
        .zip(&finite)
        .filter_map(|((left, _), valid)| valid.then_some(*left))
        .sum::<f64>()
        / selected_count;
    let selected_latest_mean = latest_work
        .iter()
        .zip(&finite)
        .filter_map(|(value, valid)| valid.then_some(*value))
        .sum::<f64>()
        / selected_count;
    let mut covariance = 0.0;
    let mut previous_variance = 0.0;
    let mut latest_variance = 0.0;
    for ((left, right), valid) in shifted.iter().zip(&latest_work).zip(&finite) {
        if *valid {
            let left = *left - selected_previous_mean;
            let right = *right - selected_latest_mean;
            covariance += left * right;
            previous_variance += left * left;
            latest_variance += right * right;
        }
    }
    let correlation = if previous_variance > 0.0 && latest_variance > 0.0 {
        (covariance / (previous_variance * latest_variance).sqrt()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Ok(PairMotion {
        shift_x,
        shift_y,
        correlation,
        overlap_ratio,
        age_minutes,
        strong: correlation >= min_correlation,
    })
}

fn pair_velocity(pair: &PairMotion) -> (f64, f64) {
    let hours = pair.age_minutes / 60.0;
    (pair.shift_x / hours, pair.shift_y / hours)
}

/// Combine per-pair velocities into a robust estimate anchored to the latest
/// pair. Earlier pairs are weighted by correlation and halved per step back in
/// time, so the result stays close to the most recent observation while still
/// averaging out sensor noise. Pairs that contradict the latest velocity are
/// dropped as outliers; a latest pair contradicted by a majority of earlier
/// pairs yields `None` (gated to `unknown`). Returns `(dx, dy, consistent_indices)`.
fn refine_velocity(pairs: &[PairMotion]) -> Option<(f64, f64, Vec<usize>)> {
    let anchor = pairs.last()?;
    let (anchor_x, anchor_y) = pair_velocity(anchor);
    let anchor_speed = (anchor_x * anchor_x + anchor_y * anchor_y).sqrt();
    let tolerance = VELOCITY_CONSISTENCY_FLOOR.max(VELOCITY_CONSISTENCY_RATIO * anchor_speed);
    let last = pairs.len() - 1;
    let mut weight_sum = anchor.correlation;
    let mut sum_x = anchor.correlation * anchor_x;
    let mut sum_y = anchor.correlation * anchor_y;
    let mut consistent_indices = Vec::with_capacity(pairs.len());
    let mut inconsistent = 0usize;
    for (index, pair) in pairs.iter().enumerate().take(last) {
        if !pair.strong {
            continue;
        }
        let (vx, vy) = pair_velocity(pair);
        let deviation = ((vx - anchor_x).powi(2) + (vy - anchor_y).powi(2)).sqrt();
        if deviation > tolerance {
            inconsistent += 1;
            continue;
        }
        consistent_indices.push(index);
        let weight = pair.correlation * 2f64.powi(index as i32 - last as i32);
        weight_sum += weight;
        sum_x += weight * vx;
        sum_y += weight * vy;
    }
    let consistent = consistent_indices.len();
    if inconsistent >= 2 && inconsistent > consistent {
        return None;
    }
    consistent_indices.push(last);
    if !weight_sum.is_finite() || weight_sum <= 0.0 {
        return None;
    }
    Some((sum_x / weight_sum, sum_y / weight_sum, consistent_indices))
}

const FIELD_TARGET_BLOCK: usize = 96;
const FIELD_MAX_GRID: usize = 6;
const FIELD_MIN_BLOCK: usize = 12;

fn field_grid_dim(size: usize) -> usize {
    size.div_ceil(FIELD_TARGET_BLOCK).clamp(1, FIELD_MAX_GRID)
}

fn sample_frame_bilinear(
    values: &[f64],
    height: usize,
    width: usize,
    source_y: f64,
    source_x: f64,
) -> f64 {
    if height == 0
        || width == 0
        || !source_y.is_finite()
        || !source_x.is_finite()
        || source_y < 0.0
        || source_x < 0.0
        || source_y > (height - 1) as f64
        || source_x > (width - 1) as f64
    {
        return f64::NAN;
    }
    let y0 = (source_y.floor() as usize).min(height - 1);
    let y1 = (y0 + 1).min(height - 1);
    let x0 = (source_x.floor() as usize).min(width - 1);
    let x1 = (x0 + 1).min(width - 1);
    let wy = source_y - y0 as f64;
    let wx = source_x - x0 as f64;
    let v00 = values[y0 * width + x0];
    let v01 = values[y0 * width + x1];
    let v10 = values[y1 * width + x0];
    let v11 = values[y1 * width + x1];
    let samples = [
        (v00, (1.0 - wy) * (1.0 - wx)),
        (v01, (1.0 - wy) * wx),
        (v10, wy * (1.0 - wx)),
        (v11, wy * wx),
    ];
    if samples
        .iter()
        .any(|(value, weight)| *weight > 0.0 && !value.is_finite())
    {
        return f64::NAN;
    }
    let value = samples
        .iter()
        .filter(|(_, weight)| *weight > 0.0)
        .map(|(value, weight)| value * weight)
        .sum::<f64>();
    if value.is_finite() {
        value
    } else {
        f64::NAN
    }
}

/// Local sub-pixel shift for one block, estimated as a residual around the
/// global displacement. `previous` must already be globally aligned from the
/// full previous frame by `(global_shift_x, global_shift_y)` (non-wrapping),
/// then cross-correlated with the latest block; the residual peak is refined
/// to sub-pixel precision. Estimating the residual (rather than the absolute
/// shift) keeps uniform motion unbiased, because the Hann-windowed correlation
/// no longer has to locate a large peak away from zero. Returns `None` when
/// the block is too flat, the residual exceeds the block's motion bound, or
/// the match correlation is below the gate.
struct BlockFftPlans {
    row_forward: Arc<dyn rustfft::Fft<f64>>,
    column_forward: Arc<dyn rustfft::Fft<f64>>,
    row_inverse: Arc<dyn rustfft::Fft<f64>>,
    column_inverse: Arc<dyn rustfft::Fft<f64>>,
    hann_y: Vec<f64>,
    hann_x: Vec<f64>,
}

struct BlockFftScratch {
    planner: FftPlanner<f64>,
    plans: HashMap<(usize, usize), BlockFftPlans>,
    finite: Vec<bool>,
    previous_work: Vec<f64>,
    latest_work: Vec<f64>,
    aligned_fft: Vec<Complex<f64>>,
    latest_fft: Vec<Complex<f64>>,
    correlation_map: Vec<Complex<f64>>,
    shifted: Vec<f64>,
    column: Vec<Complex<f64>>,
    fft_scratch: Vec<Complex<f64>>,
}

impl BlockFftScratch {
    fn new() -> Self {
        Self {
            planner: FftPlanner::new(),
            plans: HashMap::new(),
            finite: Vec::new(),
            previous_work: Vec::new(),
            latest_work: Vec::new(),
            aligned_fft: Vec::new(),
            latest_fft: Vec::new(),
            correlation_map: Vec::new(),
            shifted: Vec::new(),
            column: Vec::new(),
            fft_scratch: Vec::new(),
        }
    }

    fn plans_for(&mut self, height: usize, width: usize) -> &BlockFftPlans {
        let planner = &mut self.planner;
        self.plans
            .entry((height, width))
            .or_insert_with(|| BlockFftPlans {
                row_forward: planner.plan_fft_forward(width),
                column_forward: planner.plan_fft_forward(height),
                row_inverse: planner.plan_fft_inverse(width),
                column_inverse: planner.plan_fft_inverse(height),
                hann_y: (0..height).map(|y| hann_weight(y, height)).collect(),
                hann_x: (0..width).map(|x| hann_weight(x, width)).collect(),
            })
    }
}

#[allow(clippy::too_many_arguments)]
fn block_shift(
    previous: &[f64],
    latest: &[f64],
    height: usize,
    width: usize,
    min_correlation: f64,
    global_shift_x: f64,
    global_shift_y: f64,
    scratch: &mut BlockFftScratch,
) -> Option<(f64, f64, f64)> {
    let cells = height * width;
    scratch.finite.clear();
    scratch.finite.extend(
        previous
            .iter()
            .zip(latest)
            .map(|(left, right)| left.is_finite() && right.is_finite()),
    );
    let finite_count = scratch.finite.iter().filter(|value| **value).count();
    if finite_count * 10 < cells * 8 {
        return None;
    }
    let mean: f64 = previous
        .iter()
        .zip(latest)
        .zip(&scratch.finite)
        .filter_map(|((left, right), valid)| valid.then_some(left + right))
        .sum::<f64>()
        / (2 * finite_count) as f64;
    scratch.previous_work.clear();
    scratch.latest_work.clear();
    for ((left, right), valid) in previous.iter().zip(latest).zip(&scratch.finite) {
        scratch
            .previous_work
            .push(if *valid { *left } else { mean });
        scratch.latest_work.push(if *valid { *right } else { mean });
    }
    let previous_mean = scratch.previous_work.iter().sum::<f64>() / cells as f64;
    let latest_mean = scratch.latest_work.iter().sum::<f64>() / cells as f64;
    for (left, right) in scratch
        .previous_work
        .iter_mut()
        .zip(&mut scratch.latest_work)
    {
        *left -= previous_mean;
        *right -= latest_mean;
    }
    let previous_std =
        (scratch.previous_work.iter().map(|v| v * v).sum::<f64>() / cells as f64).sqrt();
    let latest_std = (scratch.latest_work.iter().map(|v| v * v).sum::<f64>() / cells as f64).sqrt();
    if previous_std < 1e-4 || latest_std < 1e-4 {
        return None;
    }
    let _ = scratch.plans_for(height, width);
    let plans = &scratch.plans[&(height, width)];
    let block_mask_threshold = thermal_cloud_mask_threshold(previous, latest, &scratch.finite);
    scratch.aligned_fft.clear();
    scratch.latest_fft.clear();
    for y in 0..height {
        let wy = plans.hann_y[y];
        let row_off = y * width;
        for x in 0..width {
            let idx = row_off + x;
            let hann = wy * plans.hann_x[x];
            let prev_mask =
                thermal_cloud_mask_weight(previous[idx], scratch.finite[idx], block_mask_threshold);
            let latest_mask =
                thermal_cloud_mask_weight(latest[idx], scratch.finite[idx], block_mask_threshold);
            scratch.aligned_fft.push(Complex::new(
                scratch.previous_work[idx] * prev_mask * hann,
                0.0,
            ));
            scratch.latest_fft.push(Complex::new(
                scratch.latest_work[idx] * latest_mask * hann,
                0.0,
            ));
        }
    }
    if block_mask_threshold.is_some() {
        let n = scratch.aligned_fft.len() as f64;
        let prev_dc = scratch.aligned_fft.iter().map(|c| c.re).sum::<f64>() / n;
        let latest_dc = scratch.latest_fft.iter().map(|c| c.re).sum::<f64>() / n;
        for (p, l) in scratch.aligned_fft.iter_mut().zip(&mut scratch.latest_fft) {
            p.re -= prev_dc;
            l.re -= latest_dc;
        }
    }
    fft2_with_scratch(
        &mut scratch.aligned_fft,
        height,
        width,
        &plans.row_forward,
        &plans.column_forward,
        false,
        &mut scratch.column,
        &mut scratch.fft_scratch,
    );
    fft2_with_scratch(
        &mut scratch.latest_fft,
        height,
        width,
        &plans.row_forward,
        &plans.column_forward,
        false,
        &mut scratch.column,
        &mut scratch.fft_scratch,
    );
    scratch.correlation_map.clear();
    for (latest_value, aligned_value) in scratch.latest_fft.iter().zip(&scratch.aligned_fft) {
        scratch
            .correlation_map
            .push(*latest_value * aligned_value.conj());
    }
    fft2_with_scratch(
        &mut scratch.correlation_map,
        height,
        width,
        &plans.row_inverse,
        &plans.column_inverse,
        true,
        &mut scratch.column,
        &mut scratch.fft_scratch,
    );
    let mut peak_index = 0usize;
    let mut peak_value = f64::NEG_INFINITY;
    for (index, value) in scratch.correlation_map.iter().enumerate() {
        let magnitude = value.re;
        if magnitude > peak_value {
            peak_value = magnitude;
            peak_index = index;
        }
    }
    let peak_y = peak_index / width;
    let peak_x = peak_index % width;
    let (offset_x, offset_y) =
        subpixel_offset(&scratch.correlation_map, width, height, peak_y, peak_x);
    let mut residual_x = peak_x as f64 + offset_x;
    let mut residual_y = peak_y as f64 + offset_y;
    if residual_x > width as f64 / 2.0 {
        residual_x -= width as f64;
    }
    if residual_y > height as f64 / 2.0 {
        residual_y -= height as f64;
    }
    let max_shift = 0.20 * height.min(width) as f64;
    if residual_x.abs() > max_shift || residual_y.abs() > max_shift {
        return None;
    }
    shifted_bilinear_into(
        &scratch.previous_work,
        [height, width],
        residual_x,
        residual_y,
        &mut scratch.shifted,
    );
    let selected_count = finite_count as f64;
    let previous_mean = scratch
        .shifted
        .iter()
        .zip(&scratch.finite)
        .filter_map(|(value, valid)| valid.then_some(*value))
        .sum::<f64>()
        / selected_count;
    let latest_mean = scratch
        .latest_work
        .iter()
        .zip(&scratch.finite)
        .filter_map(|(value, valid)| valid.then_some(*value))
        .sum::<f64>()
        / selected_count;
    let mut covariance = 0.0;
    let mut previous_variance = 0.0;
    let mut latest_variance = 0.0;
    for ((left, right), valid) in scratch
        .shifted
        .iter()
        .zip(&scratch.latest_work)
        .zip(&scratch.finite)
    {
        if *valid {
            let left = *left - previous_mean;
            let right = *right - latest_mean;
            covariance += left * right;
            previous_variance += left * left;
            latest_variance += right * right;
        }
    }
    if previous_variance <= 0.0 || latest_variance <= 0.0 {
        return None;
    }
    let correlation = (covariance / (previous_variance * latest_variance).sqrt()).clamp(0.0, 1.0);
    if correlation < min_correlation {
        return None;
    }
    Some((
        global_shift_x + residual_x,
        global_shift_y + residual_y,
        correlation,
    ))
}

fn median_f64(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        0.5 * (values[mid - 1] + values[mid])
    }
}

/// Reject isolated outlier block vectors via a 3×3 neighborhood median check
/// and apply a center-weighted 3×3 spatial smoothing pass over valid blocks so
/// advected fields stay spatially coherent without washing out real shear.
fn smooth_block_field(
    grid_y: usize,
    grid_x: usize,
    dx: &mut [f64],
    dy: &mut [f64],
    confidence: &mut [f64],
    valid: &[bool],
) {
    let cells = grid_y * grid_x;
    let mut cleaned_dx = dx.to_vec();
    let mut cleaned_dy = dy.to_vec();
    let mut cleaned_conf = confidence.to_vec();

    // Pass 1: 3×3 neighborhood median outlier rejection across valid neighbors.
    for by in 0..grid_y {
        for bx in 0..grid_x {
            let idx = by * grid_x + bx;
            if !valid[idx] {
                continue;
            }
            let mut nb_x = Vec::with_capacity(8);
            let mut nb_y = Vec::with_capacity(8);
            for oy in -1isize..=1 {
                let ny = by as isize + oy;
                if ny < 0 || ny >= grid_y as isize {
                    continue;
                }
                for ox in -1isize..=1 {
                    if oy == 0 && ox == 0 {
                        continue;
                    }
                    let nx = bx as isize + ox;
                    if nx < 0 || nx >= grid_x as isize {
                        continue;
                    }
                    let n_idx = ny as usize * grid_x + nx as usize;
                    if valid[n_idx] {
                        nb_x.push(dx[n_idx]);
                        nb_y.push(dy[n_idx]);
                    }
                }
            }
            if nb_x.len() < 3 {
                continue;
            }
            let mut sorted_x = nb_x.clone();
            let mut sorted_y = nb_y.clone();
            let med_x = median_f64(&mut sorted_x);
            let med_y = median_f64(&mut sorted_y);
            let mut deviations: Vec<f64> = nb_x
                .iter()
                .zip(&nb_y)
                .map(|(vx, vy)| (vx - med_x).hypot(vy - med_y))
                .collect();
            let mad = median_f64(&mut deviations);
            let med_speed = med_x.hypot(med_y);
            let threshold = VELOCITY_CONSISTENCY_FLOOR
                .max(0.75 * med_speed)
                .max(3.0 * mad);
            let self_dev = (dx[idx] - med_x).hypot(dy[idx] - med_y);
            if self_dev > threshold {
                cleaned_dx[idx] = med_x;
                cleaned_dy[idx] = med_y;
                cleaned_conf[idx] = confidence[idx] * 0.5;
            }
        }
    }

    // Pass 2: confidence-weighted 3×3 spatial smoothing across valid blocks.
    let mut smoothed_dx = vec![0.0; cells];
    let mut smoothed_dy = vec![0.0; cells];
    for by in 0..grid_y {
        for bx in 0..grid_x {
            let idx = by * grid_x + bx;
            if !valid[idx] {
                smoothed_dx[idx] = cleaned_dx[idx];
                smoothed_dy[idx] = cleaned_dy[idx];
                continue;
            }
            let mut w_sum = 0.0;
            let mut sx = 0.0;
            let mut sy = 0.0;
            for oy in -1isize..=1 {
                let ny = by as isize + oy;
                if ny < 0 || ny >= grid_y as isize {
                    continue;
                }
                for ox in -1isize..=1 {
                    let nx = bx as isize + ox;
                    if nx < 0 || nx >= grid_x as isize {
                        continue;
                    }
                    let n_idx = ny as usize * grid_x + nx as usize;
                    if !valid[n_idx] {
                        continue;
                    }
                    let kernel = match (oy.abs(), ox.abs()) {
                        (0, 0) => 4.0,
                        (1, 0) | (0, 1) => 0.5,
                        _ => 0.25,
                    };
                    let weight = kernel * cleaned_conf[n_idx].max(1e-3);
                    w_sum += weight;
                    sx += weight * cleaned_dx[n_idx];
                    sy += weight * cleaned_dy[n_idx];
                }
            }
            if w_sum > 0.0 {
                smoothed_dx[idx] = sx / w_sum;
                smoothed_dy[idx] = sy / w_sum;
            } else {
                smoothed_dx[idx] = cleaned_dx[idx];
                smoothed_dy[idx] = cleaned_dy[idx];
            }
        }
    }
    dx.copy_from_slice(&smoothed_dx);
    dy.copy_from_slice(&smoothed_dy);
    confidence.copy_from_slice(&cleaned_conf);
}

/// Estimate a coarse spatially-varying motion field across up to the 3 most
/// recent valid frame pairs (weighted by correlation quality and recency,
/// converted to px/hour), followed by a 3×3 median outlier rejection and
/// weighted spatial smoothing pass. Blocks that fail the local gate fall back
/// to the global velocity with zero confidence.
fn estimate_block_field(
    frames: &[Frame],
    pairs: &[PairMotion],
    consistent_indices: &[usize],
    global_dx: f64,
    global_dy: f64,
    min_correlation: f64,
) -> Value {
    let [height, width] = frames[0].shape;
    let grid_y = field_grid_dim(height);
    let grid_x = field_grid_dim(width);
    let cells = grid_y * grid_x;
    let last_pair_idx = pairs.len() - 1;
    let active_pairs: Vec<usize> = consistent_indices
        .iter()
        .rev()
        .take(MAX_BLOCK_FIELD_PAIRS)
        .copied()
        .collect();
    let mut raw_dx = Vec::with_capacity(cells);
    let mut raw_dy = Vec::with_capacity(cells);
    let mut raw_conf = Vec::with_capacity(cells);
    let mut valid = Vec::with_capacity(cells);
    let mut fft_scratch = BlockFftScratch::new();
    let mut previous_block = Vec::new();
    let mut latest_block = Vec::new();
    for by in 0..grid_y {
        let row0 = by * height / grid_y;
        let row1 = (by + 1) * height / grid_y;
        let block_height = row1 - row0;
        for bx in 0..grid_x {
            let col0 = bx * width / grid_x;
            let col1 = (bx + 1) * width / grid_x;
            let block_width = col1 - col0;
            let mut sum_w = 0.0;
            let mut sum_vx = 0.0;
            let mut sum_vy = 0.0;
            let mut sum_recency = 0.0;
            let mut sum_recency_corr = 0.0;
            let mut anchor_block: Option<(f64, f64)> = None;
            if block_height >= FIELD_MIN_BLOCK && block_width >= FIELD_MIN_BLOCK {
                for &pair_idx in &active_pairs {
                    let prev_frame = &frames[pair_idx];
                    let next_frame = &frames[pair_idx + 1];
                    let pair = &pairs[pair_idx];
                    let hours = pair.age_minutes / 60.0;
                    if !hours.is_finite() || hours <= 0.0 {
                        continue;
                    }
                    let global_shift_x = global_dx * hours;
                    let global_shift_y = global_dy * hours;
                    previous_block.clear();
                    latest_block.clear();
                    for y in row0..row1 {
                        for x in col0..col1 {
                            previous_block.push(sample_frame_bilinear(
                                &prev_frame.values,
                                height,
                                width,
                                y as f64 - global_shift_y,
                                x as f64 - global_shift_x,
                            ));
                            latest_block.push(next_frame.values[y * width + x]);
                        }
                    }
                    if let Some((shift_x, shift_y, correlation)) = block_shift(
                        &previous_block,
                        &latest_block,
                        block_height,
                        block_width,
                        min_correlation,
                        global_shift_x,
                        global_shift_y,
                        &mut fft_scratch,
                    ) {
                        let vx = shift_x / hours;
                        let vy = shift_y / hours;
                        if let Some((ax, ay)) = anchor_block {
                            let tol = VELOCITY_CONSISTENCY_FLOOR
                                .max(VELOCITY_CONSISTENCY_RATIO * ax.hypot(ay));
                            if (vx - ax).hypot(vy - ay) > tol {
                                continue;
                            }
                        } else {
                            anchor_block = Some((vx, vy));
                        }
                        let recency = 2f64.powi(pair_idx as i32 - last_pair_idx as i32);
                        let weight = correlation * recency;
                        sum_w += weight;
                        sum_vx += weight * vx;
                        sum_vy += weight * vy;
                        sum_recency += recency;
                        sum_recency_corr += recency * correlation;
                    }
                }
            }
            if sum_w > 0.0 {
                raw_dx.push(sum_vx / sum_w);
                raw_dy.push(sum_vy / sum_w);
                raw_conf.push((sum_recency_corr / sum_recency).clamp(0.0, 1.0));
                valid.push(true);
            } else {
                raw_dx.push(global_dx);
                raw_dy.push(global_dy);
                raw_conf.push(0.0);
                valid.push(false);
            }
        }
    }
    smooth_block_field(
        grid_y,
        grid_x,
        &mut raw_dx,
        &mut raw_dy,
        &mut raw_conf,
        &valid,
    );
    let dx: Vec<f32> = raw_dx.into_iter().map(|v| v as f32).collect();
    let dy: Vec<f32> = raw_dy.into_iter().map(|v| v as f32).collect();
    let confidence: Vec<f32> = raw_conf.into_iter().map(|v| v as f32).collect();
    json!({
        "grid": [grid_y, grid_x],
        "dx_px_per_hour": dx,
        "dy_px_per_hour": dy,
        "confidence": confidence,
    })
}

/// Non-wrapping Lagrangian B13 evolution rate (K/hour): negative indicates
/// cloud-top cooling/thickening/rising along the motion trajectory, positive
/// indicates warming/thinning/dissipating. Aggregated across up to the 3 most
/// recent consistent frame pairs weighted by correlation and recency.
fn lagrangian_b13_trend(
    frames: &[Frame],
    pairs: &[PairMotion],
    consistent_indices: &[usize],
    global_dx: f64,
    global_dy: f64,
) -> Option<f64> {
    let last_pair_idx = pairs.len().checked_sub(1)?;
    let mut weight_sum = 0.0;
    let mut rate_sum = 0.0;
    for &pair_idx in consistent_indices.iter().rev().take(MAX_BLOCK_FIELD_PAIRS) {
        let prev = &frames[pair_idx];
        let next = &frames[pair_idx + 1];
        let pair = &pairs[pair_idx];
        let hours = pair.age_minutes / 60.0;
        if !hours.is_finite() || hours <= 0.0 {
            continue;
        }
        let [height, width] = prev.shape;
        let shift_x = global_dx * hours;
        let shift_y = global_dy * hours;
        let mut delta_sum = 0.0;
        let mut valid_count = 0usize;
        for y in 0..height {
            let source_y = y as f64 - shift_y;
            let y0 = source_y.floor() as isize;
            let y1 = y0 + 1;
            if y0 < 0 || y1 >= height as isize {
                continue;
            }
            let wy = source_y - y0 as f64;
            let row0 = y0 as usize * width;
            let row1 = y1 as usize * width;
            for x in 0..width {
                let source_x = x as f64 - shift_x;
                let x0 = source_x.floor() as isize;
                let x1 = x0 + 1;
                if x0 < 0 || x1 >= width as isize {
                    continue;
                }
                let next_val = next.values[y * width + x];
                if !next_val.is_finite() {
                    continue;
                }
                let c0 = x0 as usize;
                let c1 = x1 as usize;
                let v00 = prev.values[row0 + c0];
                let v01 = prev.values[row0 + c1];
                let v10 = prev.values[row1 + c0];
                let v11 = prev.values[row1 + c1];
                if !v00.is_finite() || !v01.is_finite() || !v10.is_finite() || !v11.is_finite() {
                    continue;
                }
                let wx = source_x - x0 as f64;
                let shifted_prev = (1.0 - wy) * (1.0 - wx) * v00
                    + (1.0 - wy) * wx * v01
                    + wy * (1.0 - wx) * v10
                    + wy * wx * v11;
                let delta_k = next_val - shifted_prev;
                if delta_k.is_finite() && delta_k.abs() <= LAGRANGIAN_DELTA_BOUND_K {
                    delta_sum += delta_k;
                    valid_count += 1;
                }
            }
        }
        if valid_count * 4 < height * width {
            continue;
        }
        let pair_rate = (delta_sum / valid_count as f64) / hours;
        if pair_rate.is_finite() {
            let recency = 2f64.powi(pair_idx as i32 - last_pair_idx as i32);
            let weight = pair.correlation * recency;
            weight_sum += weight;
            rate_sum += weight * pair_rate;
        }
    }
    if weight_sum > 0.0 {
        let rate = rate_sum / weight_sum;
        rate.is_finite().then_some(rate)
    } else {
        None
    }
}

fn execute_uncached(params: &Params) -> Result<Value, String> {
    let previous = frame(&params.previous_manifest)?;
    let latest = frame(&params.latest_manifest)?;
    let mut frames = Vec::with_capacity(params.earlier_manifests.len() + 2);
    for path in &params.earlier_manifests {
        frames.push(frame(path)?);
    }
    frames.push(previous);
    frames.push(latest);
    frames.sort_by_key(|frame| frame.valid_time);
    for window in frames.windows(2) {
        if window[0].valid_time >= window[1].valid_time {
            return Err("HSD motion frames must be ordered oldest to newest".into());
        }
    }
    let mut planner = FftPlanner::<f64>::new();
    let mut pairs = Vec::with_capacity(frames.len() - 1);
    for window in frames.windows(2) {
        pairs.push(pair_motion(
            &window[0],
            &window[1],
            params.min_overlap,
            params.min_correlation,
            &mut planner,
        )?);
    }
    let latest_pair = pairs.last().unwrap();
    let previous = &frames[frames.len() - 2];
    let latest = frames.last().unwrap();
    let reported_age_minutes = latest_pair.age_minutes;
    if !latest_pair.strong {
        return Ok(unknown(
            previous,
            latest,
            latest_pair.overlap_ratio,
            reported_age_minutes,
            0,
        ));
    }
    let Some((dx, dy, consistent_indices)) = refine_velocity(&pairs) else {
        return Ok(unknown(
            previous,
            latest,
            latest_pair.overlap_ratio,
            reported_age_minutes,
            0,
        ));
    };
    let motion_field = estimate_block_field(
        &frames,
        &pairs,
        &consistent_indices,
        dx,
        dy,
        params.min_correlation,
    );
    let lagrangian_trend = lagrangian_b13_trend(&frames, &pairs, &consistent_indices, dx, dy);
    let mut payload = json!({
        "contract": "rust-desktop-nowcast-hsd-motion-v1",
        "runtime_python_used": false,
        "dx_px_per_hour": dx,
        "dy_px_per_hour": dy,
        "correlation": latest_pair.correlation,
        "overlap_ratio": latest_pair.overlap_ratio,
        "age_minutes": reported_age_minutes,
        "quality": "strong",
        "pair_count": consistent_indices.len(),
        "lagrangian_b13_trend_k_per_hour": lagrangian_trend,
        "motion_field": motion_field,
        "previous_time_utc": time_contract::iso(previous.valid_time),
        "latest_time_utc": time_contract::iso(latest.valid_time),
    });
    if let Some((lat, lon)) = latest.center_lat_lon {
        let (scale_x_km, scale_y_km) =
            crate::desktop_hsd_retrieval::himawari_pixel_scale_km(lat, lon);
        let speed_km_per_hour = (dx * scale_x_km).hypot(dy * scale_y_km);
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("pixel_scale_km".into(), json!([scale_x_km, scale_y_km]));
            obj.insert("speed_km_per_hour".into(), json!(speed_km_per_hour));
        }
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tensor_bundle::{source_identity, BundleWriter};
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn frame_bilinear_ignores_nonfinite_zero_weight_neighbors() {
        let values = [1.0, f64::NAN, f64::NAN, f64::NAN];
        assert_eq!(sample_frame_bilinear(&values, 2, 2, 0.0, 0.0), 1.0);
        assert!(sample_frame_bilinear(&values, 2, 2, 0.0, 1.0).is_nan());
    }

    #[test]
    fn frame_bilinear_rejects_missing_positive_weight_neighbors() {
        let values = [1.0, f64::NAN, 3.0, 4.0];
        assert!(sample_frame_bilinear(&values, 2, 2, 0.0, 0.25).is_nan());
        assert_eq!(sample_frame_bilinear(&values, 2, 2, 1.0, 0.0), 3.0);
    }

    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    const SHAPE: [usize; 2] = [256, 256];
    const HOURS: f64 = 1.0 / 6.0;

    fn directory() -> PathBuf {
        std::env::temp_dir().join(format!(
            "firesky-motion-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn cloud_field() -> Vec<f64> {
        let [height, width] = SHAPE;
        let mut values = Vec::with_capacity(height * width);
        for y in 0..height {
            for x in 0..width {
                let fx = x as f64 / width as f64;
                let fy = y as f64 / height as f64;
                let mut value = 250.0
                    + 12.0 * (2.0 * std::f64::consts::PI * (3.0 * fx + 2.0 * fy)).sin()
                    + 8.0 * (2.0 * std::f64::consts::PI * (5.0 * fx - 4.0 * fy + 0.7)).cos();
                for (cx, cy, sigma, amplitude) in [
                    (0.30, 0.35, 0.08, -35.0),
                    (0.65, 0.60, 0.11, -28.0),
                    (0.55, 0.25, 0.06, 20.0),
                    (0.20, 0.75, 0.09, -18.0),
                ] {
                    let dx = fx - cx;
                    let dy = fy - cy;
                    value += amplitude * (-(dx * dx + dy * dy) / (2.0 * sigma * sigma)).exp();
                }
                values.push(value);
            }
        }
        values
    }

    fn noise_field(seed: u64) -> Vec<f64> {
        let mut state = seed;
        (0..SHAPE[0] * SHAPE[1])
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                250.0 + 30.0 * ((state >> 33) as f64 / (1u64 << 31) as f64)
            })
            .collect()
    }

    fn write_frame(
        directory: &Path,
        name: &str,
        valid_time_utc: &str,
        values: Vec<f32>,
    ) -> PathBuf {
        let source = directory.join(format!("{name}.source"));
        fs::write(&source, name.as_bytes()).unwrap();
        let mut writer = BundleWriter::create(
            &directory.join(name),
            "hsd-compact-frame-v1",
            source_identity(&source).unwrap(),
            json!({"valid_time_utc": valid_time_utc}),
        )
        .unwrap();
        writer
            .f32("band_b13", &[SHAPE[0] as u64, SHAPE[1] as u64], values)
            .unwrap();
        writer.commit(&source).unwrap()
    }

    fn estimate(previous: Vec<f64>, latest: Vec<f64>) -> (Value, PathBuf) {
        let directory = directory();
        fs::create_dir_all(&directory).unwrap();
        let previous = write_frame(
            &directory,
            "previous",
            "2026-11-12T00:00:00+00:00",
            previous.into_iter().map(|value| value as f32).collect(),
        );
        let latest = write_frame(
            &directory,
            "latest",
            "2026-11-12T00:10:00+00:00",
            latest.into_iter().map(|value| value as f32).collect(),
        );
        let result = execute(Params {
            previous_manifest: previous,
            latest_manifest: latest,
            earlier_manifests: Vec::new(),
            min_overlap: DEFAULT_MIN_OVERLAP,
            min_correlation: DEFAULT_MIN_CORRELATION,
            lookup_time_utc: None,
        })
        .unwrap();
        (result, directory)
    }

    fn shifted_field(shift_x: f64, shift_y: f64) -> (Value, PathBuf) {
        let field = cloud_field();
        let latest = shifted_bilinear(&field, SHAPE, shift_x, shift_y);
        estimate(field, latest)
    }

    fn shift_estimate(result: &Value) -> (f64, f64) {
        (
            result["dx_px_per_hour"].as_f64().unwrap() * HOURS,
            result["dy_px_per_hour"].as_f64().unwrap() * HOURS,
        )
    }

    #[test]
    fn integer_shift_is_recovered() {
        let (result, directory) = shifted_field(3.0, -2.0);
        let (x, y) = shift_estimate(&result);
        assert!((x - 3.0).abs() < 0.2, "dx shift {x}");
        assert!((y + 2.0).abs() < 0.2, "dy shift {y}");
        assert_eq!(result["quality"], "strong");
        assert!(result["correlation"].as_f64().unwrap() > 0.98);
        assert_eq!(result["contract"], "rust-desktop-nowcast-hsd-motion-v1");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn subpixel_shift_beats_integer_quantization() {
        let (result, directory) = shifted_field(2.35, -1.6);
        let (x, y) = shift_estimate(&result);
        assert!((x - 2.35).abs() < 0.25, "dx shift {x}");
        assert!((y + 1.6).abs() < 0.25, "dy shift {y}");
        assert_eq!(result["quality"], "strong");
        assert!(result["correlation"].as_f64().unwrap() > 0.9);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn slow_drift_is_strong_and_accurate() {
        let (result, directory) = shifted_field(0.45, 0.30);
        let (x, y) = shift_estimate(&result);
        assert!((x - 0.45).abs() < 0.25, "dx shift {x}");
        assert!((y - 0.30).abs() < 0.25, "dy shift {y}");
        assert_eq!(result["quality"], "strong");
        assert!(result["correlation"].as_f64().unwrap() > 0.9);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn wrapped_shift_is_refined_across_the_edge() {
        let (result, directory) = shifted_field(SHAPE[1] as f64 - 3.5, -2.0);
        let (x, y) = shift_estimate(&result);
        assert!((x + 3.5).abs() < 0.25, "dx shift {x}");
        assert!((y + 2.0).abs() < 0.25, "dy shift {y}");
        assert_eq!(result["quality"], "strong");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn identical_frames_have_zero_motion() {
        let field = cloud_field();
        let (result, directory) = estimate(field.clone(), field);
        let (x, y) = shift_estimate(&result);
        assert!(x.abs() < 1e-9 && y.abs() < 1e-9);
        assert_eq!(result["quality"], "strong");
        assert!(result["correlation"].as_f64().unwrap() > 0.999);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn zero_finite_overlap_is_gated_even_when_minimum_overlap_is_zero() {
        let directory = directory();
        fs::create_dir_all(&directory).unwrap();
        let previous = write_frame(
            &directory,
            "previous",
            "2026-11-12T00:00:00+00:00",
            vec![f32::NAN; SHAPE[0] * SHAPE[1]],
        );
        let latest = write_frame(
            &directory,
            "latest",
            "2026-11-12T00:10:00+00:00",
            vec![f32::NAN; SHAPE[0] * SHAPE[1]],
        );

        let result = execute(Params {
            previous_manifest: previous,
            latest_manifest: latest,
            earlier_manifests: Vec::new(),
            min_overlap: 0.0,
            min_correlation: 0.0,
            lookup_time_utc: None,
        })
        .unwrap();

        assert_eq!(result["quality"], "unknown");
        assert_eq!(result["overlap_ratio"], 0.0);
        assert_eq!(result["dx_px_per_hour"], 0.0);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn zero_correlation_anchor_cannot_create_nonfinite_velocity() {
        let anchor = PairMotion {
            shift_x: 2.0,
            shift_y: -1.0,
            correlation: 0.0,
            overlap_ratio: 1.0,
            age_minutes: 10.0,
            strong: true,
        };

        assert!(refine_velocity(&[anchor]).is_none());
    }

    #[test]
    fn changed_b13_payload_invalidates_cached_motion() {
        let directory = directory();
        fs::create_dir_all(&directory).unwrap();
        let field = cloud_field();
        let previous = write_frame(
            &directory,
            "previous",
            "2026-11-12T00:00:00+00:00",
            field.iter().map(|value| *value as f32).collect(),
        );
        let latest = write_frame(
            &directory,
            "latest",
            "2026-11-12T00:10:00+00:00",
            shifted_bilinear(&field, SHAPE, 2.0, -1.0)
                .into_iter()
                .map(|value| value as f32)
                .collect(),
        );
        let params = || Params {
            previous_manifest: previous.clone(),
            latest_manifest: latest.clone(),
            earlier_manifests: Vec::new(),
            min_overlap: DEFAULT_MIN_OVERLAP,
            min_correlation: DEFAULT_MIN_CORRELATION,
            lookup_time_utc: None,
        };

        assert_eq!(execute(params()).unwrap()["quality"], "strong");

        let payload_path = latest.parent().unwrap().join("band_b13.npy");
        let mut payload = fs::read(&payload_path).unwrap();
        let last = payload.last_mut().unwrap();
        *last ^= 1;
        fs::write(&payload_path, payload).unwrap();

        assert!(execute(params()).is_err());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn identical_bundles_in_distinct_directories_hit_motion_cache() {
        let dir_a = directory();
        let dir_b = directory();
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();
        let field = cloud_field();
        let next_field: Vec<f32> = shifted_bilinear(&field, SHAPE, 1.5, -1.0)
            .into_iter()
            .map(|value| value as f32)
            .collect();
        let prev_f32: Vec<f32> = field.iter().map(|value| *value as f32).collect();

        let prev_a = write_frame(&dir_a, "previous", "2026-11-12T00:00:00+00:00", prev_f32.clone());
        let next_a = write_frame(&dir_a, "latest", "2026-11-12T00:10:00+00:00", next_field.clone());
        let prev_b = write_frame(&dir_b, "previous", "2026-11-12T00:00:00+00:00", prev_f32);
        let next_b = write_frame(&dir_b, "latest", "2026-11-12T00:10:00+00:00", next_field);

        assert_eq!(
            manifest_version(&prev_a).unwrap(),
            manifest_version(&prev_b).unwrap()
        );
        assert_eq!(
            manifest_version(&next_a).unwrap(),
            manifest_version(&next_b).unwrap()
        );

        let expected = execute(Params {
            previous_manifest: prev_a,
            latest_manifest: next_a,
            earlier_manifests: Vec::new(),
            min_overlap: DEFAULT_MIN_OVERLAP,
            min_correlation: DEFAULT_MIN_CORRELATION,
            lookup_time_utc: None,
        })
        .unwrap();
        // Remove payload in dir_b's manifest? No, verify lookup hits cached value
        // even after removing dir_a's payloads on disk? We already verified
        // manifest_version(&prev_b) matches & remember_motion stores by content;
        // check cached_motion directly hits with dir_b versions and execute matches.
        let cached = cached_motion(
            &manifest_version(&prev_b).unwrap(),
            &manifest_version(&next_b).unwrap(),
            &[],
            DEFAULT_MIN_OVERLAP,
            DEFAULT_MIN_CORRELATION,
        )
        .expect("identical bundle in another temp directory should hit MOTION_CACHE");
        assert_eq!(cached, expected);
        assert_eq!(
            execute(Params {
                previous_manifest: prev_b,
                latest_manifest: next_b,
                earlier_manifests: Vec::new(),
                min_overlap: DEFAULT_MIN_OVERLAP,
                min_correlation: DEFAULT_MIN_CORRELATION,
                lookup_time_utc: None,
            })
            .unwrap(),
            expected
        );
        fs::remove_dir_all(dir_a).unwrap();
        fs::remove_dir_all(dir_b).unwrap();
    }

    #[test]
    fn anticorrelated_frames_cannot_produce_confident_zero_motion() {
        let previous = noise_field(7);
        let latest = previous.iter().map(|v| 500.0 - v).collect();
        let (result, directory) = estimate(previous, latest);
        assert_eq!(result["quality"], "unknown");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn uncorrelated_frames_are_unknown() {
        let (result, directory) = estimate(noise_field(7), noise_field(91));
        assert_eq!(result["quality"], "unknown");
        assert_eq!(result["dx_px_per_hour"], json!(0.0));
        assert_eq!(result["dy_px_per_hour"], json!(0.0));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn subpixel_shift_survives_sensor_noise() {
        let field = cloud_field();
        let shifted = shifted_bilinear(&field, SHAPE, 1.7, -2.4);
        let mut state = 12345u64;
        let mut noise = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 1.2
        };
        let previous: Vec<f64> = field.iter().map(|value| value + noise()).collect();
        let latest: Vec<f64> = shifted.iter().map(|value| value + noise()).collect();
        let (result, directory) = estimate(previous, latest);
        let (x, y) = shift_estimate(&result);
        assert!((x - 1.7).abs() < 0.3, "dx shift {x}");
        assert!((y + 2.4).abs() < 0.3, "dy shift {y}");
        assert_eq!(result["quality"], "strong");
        fs::remove_dir_all(directory).unwrap();
    }

    fn estimate_sequence(frames: &[(Vec<f64>, &str)]) -> (Value, PathBuf) {
        let directory = directory();
        fs::create_dir_all(&directory).unwrap();
        let mut manifests = Vec::new();
        for (index, (values, time)) in frames.iter().enumerate() {
            manifests.push(write_frame(
                &directory,
                &format!("frame{index}"),
                time,
                values.iter().map(|value| *value as f32).collect(),
            ));
        }
        let count = manifests.len();
        let result = execute(Params {
            previous_manifest: manifests[count - 2].clone(),
            latest_manifest: manifests[count - 1].clone(),
            earlier_manifests: manifests[..count - 2].to_vec(),
            min_overlap: DEFAULT_MIN_OVERLAP,
            min_correlation: DEFAULT_MIN_CORRELATION,
            lookup_time_utc: None,
        })
        .unwrap();
        (result, directory)
    }

    fn noisy(values: &[f64], seed: u64, amplitude: f64) -> Vec<f64> {
        let mut state = seed;
        values
            .iter()
            .map(|value| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                value + ((state >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * amplitude
            })
            .collect()
    }

    #[test]
    fn multiframe_constant_velocity_is_consistent() {
        let field = cloud_field();
        let first = shifted_bilinear(&field, SHAPE, 2.0, -1.0);
        let second = shifted_bilinear(&first, SHAPE, 2.0, -1.0);
        let (result, directory) = estimate_sequence(&[
            (field, "2026-11-12T00:00:00+00:00"),
            (first, "2026-11-12T00:10:00+00:00"),
            (second, "2026-11-12T00:20:00+00:00"),
        ]);
        let (x, y) = shift_estimate(&result);
        assert!((x - 2.0).abs() < 0.25, "dx shift {x}");
        assert!((y + 1.0).abs() < 0.25, "dy shift {y}");
        assert_eq!(result["quality"], "strong");
        assert_eq!(result["contract"], "rust-desktop-nowcast-hsd-motion-v1");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn multiframe_averages_out_a_noisy_latest_frame() {
        let field = cloud_field();
        let first = shifted_bilinear(&field, SHAPE, 2.0, -1.0);
        let second_clean = shifted_bilinear(&first, SHAPE, 2.0, -1.0);
        let second = noisy(&second_clean, 999, 6.0);
        let (single, single_dir) = estimate(first.clone(), second.clone());
        let (multi, multi_dir) = estimate_sequence(&[
            (field, "2026-11-12T00:00:00+00:00"),
            (first, "2026-11-12T00:10:00+00:00"),
            (second, "2026-11-12T00:20:00+00:00"),
        ]);
        let (sx, sy) = shift_estimate(&single);
        let (mx, my) = shift_estimate(&multi);
        let single_error = ((sx - 2.0).powi(2) + (sy + 1.0).powi(2)).sqrt();
        let multi_error = ((mx - 2.0).powi(2) + (my + 1.0).powi(2)).sqrt();
        assert_eq!(multi["quality"], "strong");
        assert!(
            multi_error < single_error,
            "multi {multi_error} should beat single {single_error}"
        );
        assert!(multi_error < 0.3, "multi error {multi_error}");
        fs::remove_dir_all(single_dir).unwrap();
        fs::remove_dir_all(multi_dir).unwrap();
    }

    #[test]
    fn multiframe_rejects_inconsistent_earlier_pair() {
        let field = cloud_field();
        let first = shifted_bilinear(&field, SHAPE, -5.0, 4.0);
        let second = shifted_bilinear(&first, SHAPE, 2.0, -1.0);
        let third = shifted_bilinear(&second, SHAPE, 2.0, -1.0);
        let (result, directory) = estimate_sequence(&[
            (field, "2026-11-12T00:00:00+00:00"),
            (first, "2026-11-12T00:10:00+00:00"),
            (second, "2026-11-12T00:20:00+00:00"),
            (third, "2026-11-12T00:30:00+00:00"),
        ]);
        let (x, y) = shift_estimate(&result);
        assert!((x - 2.0).abs() < 0.25, "dx shift {x}");
        assert!((y + 1.0).abs() < 0.25, "dy shift {y}");
        assert_eq!(result["quality"], "strong");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn multiframe_gates_spurious_latest_pair() {
        let field = cloud_field();
        let first = shifted_bilinear(&field, SHAPE, 2.0, -1.0);
        let second = shifted_bilinear(&first, SHAPE, 2.0, -1.0);
        let third = shifted_bilinear(&second, SHAPE, -4.0, 3.0);
        let (result, directory) = estimate_sequence(&[
            (field, "2026-11-12T00:00:00+00:00"),
            (first, "2026-11-12T00:10:00+00:00"),
            (second, "2026-11-12T00:20:00+00:00"),
            (third, "2026-11-12T00:30:00+00:00"),
        ]);
        assert_eq!(result["quality"], "unknown");
        assert_eq!(result["dx_px_per_hour"], json!(0.0));
        assert_eq!(result["dy_px_per_hour"], json!(0.0));
        fs::remove_dir_all(directory).unwrap();
    }

    fn sample_wrap(values: &[f64], shape: [usize; 2], sx: f64, sy: f64) -> f64 {
        let [height, width] = shape;
        let x0 = sx.floor();
        let y0 = sy.floor();
        let wx = sx - x0;
        let wy = sy - y0;
        let r0 = (y0 as isize).rem_euclid(height as isize) as usize;
        let r1 = (y0 as isize + 1).rem_euclid(height as isize) as usize;
        let c0 = (x0 as isize).rem_euclid(width as isize) as usize;
        let c1 = (x0 as isize + 1).rem_euclid(width as isize) as usize;
        (1.0 - wy) * (1.0 - wx) * values[r0 * width + c0]
            + (1.0 - wy) * wx * values[r0 * width + c1]
            + wy * (1.0 - wx) * values[r1 * width + c0]
            + wy * wx * values[r1 * width + c1]
    }

    fn sheared_field(dx_left: f64, dx_right: f64, dy: f64) -> Vec<f64> {
        let field = cloud_field();
        let [height, width] = SHAPE;
        let mut result = Vec::with_capacity(height * width);
        for y in 0..height {
            for x in 0..width {
                let t = x as f64 / (width - 1) as f64;
                let shift_x = dx_left + (dx_right - dx_left) * t;
                result.push(sample_wrap(
                    &field,
                    SHAPE,
                    x as f64 - shift_x,
                    y as f64 - dy,
                ));
            }
        }
        result
    }

    #[test]
    fn motion_field_recovers_uniform_shift() {
        let (result, directory) = shifted_field(2.0, -1.0);
        let field = &result["motion_field"];
        let grid = field["grid"].as_array().unwrap();
        let grid_y = grid[0].as_u64().unwrap() as usize;
        let grid_x = grid[1].as_u64().unwrap() as usize;
        let dx = field["dx_px_per_hour"].as_array().unwrap();
        let dy = field["dy_px_per_hour"].as_array().unwrap();
        let confidence = field["confidence"].as_array().unwrap();
        assert_eq!(dx.len(), grid_y * grid_x);
        assert_eq!(dy.len(), grid_y * grid_x);
        assert_eq!(confidence.len(), grid_y * grid_x);
        let mean_dx = dx.iter().map(|v| v.as_f64().unwrap()).sum::<f64>() / dx.len() as f64;
        let mean_dy = dy.iter().map(|v| v.as_f64().unwrap()).sum::<f64>() / dy.len() as f64;
        assert!((mean_dx - 2.0 / HOURS).abs() < 2.0, "mean dx {mean_dx}");
        assert!((mean_dy + 1.0 / HOURS).abs() < 2.0, "mean dy {mean_dy}");
        let confident = confidence
            .iter()
            .filter(|v| v.as_f64().unwrap() > DEFAULT_MIN_CORRELATION)
            .count();
        assert!(confident >= grid_y * grid_x / 2, "confident {confident}");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn motion_field_captures_spatial_variation() {
        let field = cloud_field();
        let latest = sheared_field(1.0, 5.0, -1.0);
        let (result, directory) = estimate(field, latest);
        assert_eq!(result["quality"], "strong");
        let field = &result["motion_field"];
        let grid_y = field["grid"][0].as_u64().unwrap() as usize;
        let grid_x = field["grid"][1].as_u64().unwrap() as usize;
        let dx = field["dx_px_per_hour"].as_array().unwrap();
        let column_mean = |column: usize| {
            (0..grid_y)
                .map(|row| dx[row * grid_x + column].as_f64().unwrap())
                .sum::<f64>()
                / grid_y as f64
        };
        let left = column_mean(0);
        let right = column_mean(grid_x - 1);
        // Center-weighted 3x3 smoothing pulls edge columns slightly toward the
        // middle column, so expect > 1.5 px per 10 min (9.0 px/h) across the 3-column grid.
        assert!(
            right > left + 1.5 / HOURS,
            "left {left} should be slower than right {right}"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn unknown_motion_has_no_field() {
        let (result, directory) = estimate(noise_field(7), noise_field(91));
        assert_eq!(result["quality"], "unknown");
        assert!(result["motion_field"].is_null());
        assert_eq!(result["pair_count"], 0);
        assert!(result["lagrangian_b13_trend_k_per_hour"].is_null());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn multipair_block_motion_and_spatial_smoothing_reject_outlier_block() {
        // 5 frames = 4 consecutive pairs (exercises expanded MAX_FRAMES and multi-pair block aggregation).
        let f0 = cloud_field();
        let f1 = shifted_bilinear(&f0, SHAPE, 2.0, -1.0);
        let f2 = shifted_bilinear(&f1, SHAPE, 2.0, -1.0);
        let f3 = shifted_bilinear(&f2, SHAPE, 2.0, -1.0);
        let f4 = shifted_bilinear(&f3, SHAPE, 2.0, -1.0);
        let (result, directory) = estimate_sequence(&[
            (f0, "2026-11-12T00:00:00+00:00"),
            (f1, "2026-11-12T00:10:00+00:00"),
            (f2, "2026-11-12T00:20:00+00:00"),
            (f3, "2026-11-12T00:30:00+00:00"),
            (f4, "2026-11-12T00:40:00+00:00"),
        ]);
        assert_eq!(result["quality"], "strong");
        assert_eq!(result["pair_count"], 4);
        let (x, y) = shift_estimate(&result);
        assert!((x - 2.0).abs() < 0.25, "dx shift {x}");
        assert!((y + 1.0).abs() < 0.25, "dy shift {y}");
        // Verify motion_field still satisfies desktop_hsd_advection's strict deny_unknown_fields schema.
        let _: crate::desktop_hsd_advection::MotionField =
            serde_json::from_value(result["motion_field"].clone()).unwrap();
        fs::remove_dir_all(directory).unwrap();

        // Direct unit check on 3×3 median outlier rejection + weighted smoothing:
        // center block has an isolated +90 px/h spike surrounded by coherent 12 px/h blocks.
        let mut dx = vec![12.0; 9];
        let mut dy = vec![-6.0; 9];
        let mut conf = vec![0.9; 9];
        let valid = vec![true; 9];
        dx[4] = 90.0;
        dy[4] = 45.0;
        smooth_block_field(3, 3, &mut dx, &mut dy, &mut conf, &valid);
        assert!(
            (dx[4] - 12.0).abs() < 1.0,
            "isolated outlier dx was not rejected: {}",
            dx[4]
        );
        assert!(
            (dy[4] + 6.0).abs() < 1.0,
            "isolated outlier dy was not rejected: {}",
            dy[4]
        );
        assert!(conf[4] < 0.9, "outlier confidence should be attenuated");
    }

    #[test]
    fn lagrangian_b13_trend_detects_cooling_and_warming() {
        let f0 = cloud_field();
        let f1_cool: Vec<f64> = shifted_bilinear(&f0, SHAPE, 2.0, -1.0)
            .into_iter()
            .map(|v| v - 2.0)
            .collect();
        let f2_cool: Vec<f64> = shifted_bilinear(&f1_cool, SHAPE, 2.0, -1.0)
            .into_iter()
            .map(|v| v - 2.0)
            .collect();
        let (cool_result, cool_dir) = estimate_sequence(&[
            (f0.clone(), "2026-11-12T00:00:00+00:00"),
            (f1_cool, "2026-11-12T00:10:00+00:00"),
            (f2_cool, "2026-11-12T00:20:00+00:00"),
        ]);
        assert_eq!(cool_result["quality"], "strong");
        assert_eq!(cool_result["pair_count"], 2);
        let cool_rate = cool_result["lagrangian_b13_trend_k_per_hour"]
            .as_f64()
            .unwrap();
        // -2.0 K per 10 minutes = -12.0 K/hour.
        assert!(
            (cool_rate + 12.0).abs() < 0.8,
            "expected cooling rate near -12.0 K/h, got {cool_rate}"
        );
        fs::remove_dir_all(cool_dir).unwrap();

        let f1_warm: Vec<f64> = shifted_bilinear(&f0, SHAPE, 2.0, -1.0)
            .into_iter()
            .map(|v| v + 1.5)
            .collect();
        let f2_warm: Vec<f64> = shifted_bilinear(&f1_warm, SHAPE, 2.0, -1.0)
            .into_iter()
            .map(|v| v + 1.5)
            .collect();
        let (warm_result, warm_dir) = estimate_sequence(&[
            (f0, "2026-11-12T00:00:00+00:00"),
            (f1_warm, "2026-11-12T00:10:00+00:00"),
            (f2_warm, "2026-11-12T00:20:00+00:00"),
        ]);
        let warm_rate = warm_result["lagrangian_b13_trend_k_per_hour"]
            .as_f64()
            .unwrap();
        // +1.5 K per 10 minutes = +9.0 K/hour.
        assert!(
            (warm_rate - 9.0).abs() < 0.8,
            "expected warming rate near +9.0 K/h, got {warm_rate}"
        );
        fs::remove_dir_all(warm_dir).unwrap();
    }

    #[test]
    fn pixel_scale_speed_and_lookup_age_are_reported_when_metadata_present() {
        let directory = directory();
        fs::create_dir_all(&directory).unwrap();
        let field = cloud_field();
        let shifted = shifted_bilinear(&field, SHAPE, 3.0, -4.0);
        let write_geo = |name: &str, valid_time_utc: &str, values: Vec<f32>| -> PathBuf {
            let source = directory.join(format!("{name}.source"));
            fs::write(&source, name.as_bytes()).unwrap();
            let mut writer = BundleWriter::create(
                &directory.join(name),
                "hsd-compact-frame-v1",
                source_identity(&source).unwrap(),
                json!({
                    "valid_time_utc": valid_time_utc,
                    "target_lat": 35.0,
                    "target_lon": 120.0,
                }),
            )
            .unwrap();
            writer
                .f32("band_b13", &[SHAPE[0] as u64, SHAPE[1] as u64], values)
                .unwrap();
            writer.commit(&source).unwrap()
        };
        let previous = write_geo(
            "previous",
            "2026-11-12T00:00:00+00:00",
            field.into_iter().map(|v| v as f32).collect(),
        );
        let latest = write_geo(
            "latest",
            "2026-11-12T00:10:00+00:00",
            shifted.into_iter().map(|v| v as f32).collect(),
        );
        let result = execute(Params {
            previous_manifest: previous.clone(),
            latest_manifest: latest.clone(),
            earlier_manifests: Vec::new(),
            min_overlap: DEFAULT_MIN_OVERLAP,
            min_correlation: DEFAULT_MIN_CORRELATION,
            lookup_time_utc: Some("2026-11-12T00:25:00+00:00".into()),
        })
        .unwrap();
        assert_eq!(result["quality"], "strong");
        assert!((result["age_minutes"].as_f64().unwrap() - 15.0).abs() < 1e-6);
        // Cache hit with a newer lookup_time_utc must still recompute age_minutes accurately.
        let later = execute(Params {
            previous_manifest: previous,
            latest_manifest: latest,
            earlier_manifests: Vec::new(),
            min_overlap: DEFAULT_MIN_OVERLAP,
            min_correlation: DEFAULT_MIN_CORRELATION,
            lookup_time_utc: Some("2026-11-12T01:05:00+00:00".into()),
        })
        .unwrap();
        assert!((later["age_minutes"].as_f64().unwrap() - 55.0).abs() < 1e-6);
        let scale = result["pixel_scale_km"].as_array().unwrap();
        let scale_x = scale[0].as_f64().unwrap();
        let scale_y = scale[1].as_f64().unwrap();
        let speed = result["speed_km_per_hour"].as_f64().unwrap();
        // At (35N, 120E) oblique Himawari-9 view stretches pixel scale > 2.0 km nadir.
        assert!(
            scale_x > 2.0 && scale_x < 3.5,
            "unexpected scale_x {scale_x}"
        );
        assert!(
            scale_y > 2.2 && scale_y < 4.0,
            "unexpected scale_y {scale_y}"
        );
        // Shift is (3, -4) px / 10 min = (18, -24) px/h -> speed ~ hypot(18*sx, 24*sy).
        let expected_speed = (18.0 * scale_x).hypot(24.0 * scale_y);
        assert!(
            (speed - expected_speed).abs() < 6.0,
            "unexpected speed {speed} vs {expected_speed}"
        );
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn thermal_cloud_mask_tracks_moving_cold_clouds_over_stationary_warm_coastline() {
        let [height, width] = SHAPE;
        let make_scene = |cloud_shift_x: f64, cloud_shift_y: f64| -> Vec<f64> {
            let mut values = Vec::with_capacity(height * width);
            for y in 0..height {
                for x in 0..width {
                    // Stationary warm land/sea coastline (296 K vs 284 K) with sharp gradient.
                    let surface_k = if x < width / 2 { 296.0 } else { 284.0 };
                    // Moving textured cold cloud deck (225..245 K) overlaid on top.
                    let sx = x as f64 - cloud_shift_x;
                    let sy = y as f64 - cloud_shift_y;
                    let mut cloud_weight = 0.0_f64;
                    for (cx, cy, sigma) in [
                        (0.32, 0.38, 12.0),
                        (0.50, 0.52, 14.0),
                        (0.66, 0.44, 11.0),
                        (0.45, 0.66, 13.0),
                    ] {
                        let dx = (sx - cx * width as f64) / sigma;
                        let dy = (sy - cy * height as f64) / sigma;
                        cloud_weight = cloud_weight.max((-0.5 * (dx * dx + dy * dy)).exp());
                    }
                    let cloud_top_k =
                        232.0 + 8.0 * (2.0 * std::f64::consts::PI * (sx / 24.0 + sy / 32.0)).sin();
                    values.push(surface_k * (1.0 - cloud_weight) + cloud_top_k * cloud_weight);
                }
            }
            values
        };
        let prev = make_scene(0.0, 0.0);
        let next = make_scene(3.0, -2.0);
        let (result, directory) = estimate(prev, next);
        let (dx, dy) = shift_estimate(&result);
        assert_eq!(result["quality"], "strong");
        assert!((dx - 3.0).abs() < 0.4, "cloud mask failed to track dx={dx}");
        assert!((dy + 2.0).abs() < 0.4, "cloud mask failed to track dy={dy}");
        fs::remove_dir_all(directory).unwrap();
    }
}
