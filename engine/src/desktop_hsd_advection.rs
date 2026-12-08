//! Native HSD advection over validated compact tensor bundles.
//!
//! The Python provider still owns remote discovery and retrieval policy. This
//! module owns only the deterministic, continuous bilinear projection of the
//! calibrated B07/B13/B15 arrays. Output bundles are source-bound to the input
//! manifest so Python can verify the derived result without re-reading NPZ.

use crate::tensor_bundle::{verify_files, BundleWriter, F32Bundle, SourceIdentity};
use crate::time_contract;
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

const CACHE_SCHEMA_VERSION: u64 = 2;
const FRAME_SCHEMA_VERSION: u64 = 1;
const CACHE_ALGORITHM: &str = "ahi-hsd-calibrated-frame-v1";
const ADVECTION_ALGORITHM_VERSION: &str = "ahi-hsd-motion-projection-v4";
const PROJECTION_IDENTITY: &str = "ahi-geos9-himawari9-full-disk-5500x5500-v1";
const MAX_CELLS: usize = 16_000_000;
const MAX_HORIZON_HOURS: f64 = 4.0;
const MAX_MOTION_COMPONENT: f64 = 10_000.0;
const MAX_FIELD_GRID: usize = 64;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionField {
    grid: [usize; 2],
    dx_px_per_hour: Vec<f64>,
    dy_px_per_hour: Vec<f64>,
    confidence: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    manifest_path: PathBuf,
    output_dir: PathBuf,
    target_time_utc: String,
    horizon_hours: f64,
    scale: f64,
    applied: bool,
    motion_dx_px_per_hour: f64,
    motion_dy_px_per_hour: f64,
    motion_quality: String,
    reason: String,
    #[serde(default)]
    motion_field: Option<MotionField>,
}

struct Frame {
    manifest_path: PathBuf,
    source: SourceIdentity,
    shape: [usize; 2],
    latitudes: Vec<f32>,
    longitudes: Vec<f32>,
    bands: [Vec<f32>; 3],
}

struct FrameHeader {
    manifest_path: PathBuf,
    manifest_identity: SourceIdentity,
    bundle_source: SourceIdentity,
    metadata: Value,
    valid_time: DateTime<Utc>,
    shape: [usize; 2],
}

fn metadata_string<'a>(metadata: &'a Value, key: &str) -> Result<&'a str, String> {
    metadata
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("HSD advection metadata field {key} is missing"))
}

fn validate_metadata(metadata: &Value) -> Result<DateTime<Utc>, String> {
    let object = metadata
        .as_object()
        .ok_or("HSD advection frame metadata is not an object")?;
    if object.get("cache_schema_version").and_then(Value::as_u64) != Some(CACHE_SCHEMA_VERSION)
        || metadata_string(metadata, "cache_algorithm")? != CACHE_ALGORITHM
        || object.get("frame_schema_version").and_then(Value::as_u64) != Some(FRAME_SCHEMA_VERSION)
        || metadata_string(metadata, "source")?.is_empty()
        || metadata_string(metadata, "projection_identity")? != PROJECTION_IDENTITY
        || object.get("bands") != Some(&json!(["B07", "B13", "B15"]))
        || object.get("units") != Some(&json!({"B07": "K", "B13": "K", "B15": "K"}))
    {
        return Err("HSD advection frame metadata contract is invalid".into());
    }
    let valid_time = time_contract::parse_utc(metadata_string(metadata, "valid_time_utc")?)?;
    let observation_time = match metadata.get("observation_time_utc") {
        Some(value) => time_contract::parse_utc(
            value
                .as_str()
                .ok_or("HSD observation_time_utc must be a string")?,
        )?,
        None => valid_time,
    };
    let ready_time = time_contract::parse_utc(metadata_string(metadata, "ready_time_utc")?)?;
    if ready_time != valid_time + Duration::minutes(5) {
        return Err("HSD advection frame ready time must be five minutes after valid time".into());
    }
    if observation_time > valid_time {
        return Err("HSD observation time cannot be after its valid time".into());
    }
    Ok(valid_time)
}

fn load_header(path: &Path) -> Result<FrameHeader, String> {
    if !path.is_absolute() {
        return Err("HSD advection manifest must be absolute".into());
    }
    let verified = verify_files(path, "hsd-compact-frame-v1")?;
    let valid_time = validate_metadata(&verified.metadata)?;
    let expected = [
        "latitudes",
        "longitudes",
        "band_b07",
        "band_b13",
        "band_b15",
    ];
    if verified.shapes.len() != expected.len()
        || expected
            .iter()
            .any(|name| !verified.shapes.contains_key(*name))
    {
        return Err("HSD advection frame arrays do not match the HSD contract".into());
    }
    let coordinate_shape = verified
        .shapes
        .get("latitudes")
        .ok_or("HSD advection latitudes are missing")?;
    if coordinate_shape.len() != 2
        || verified.shapes.get("longitudes") != Some(coordinate_shape)
        || expected
            .iter()
            .any(|name| verified.shapes.get(*name) != Some(coordinate_shape))
    {
        return Err("HSD advection arrays must share one 2-D shape".into());
    }
    let height =
        usize::try_from(coordinate_shape[0]).map_err(|_| "HSD advection height is too large")?;
    let width =
        usize::try_from(coordinate_shape[1]).map_err(|_| "HSD advection width is too large")?;
    let cells = height
        .checked_mul(width)
        .ok_or("HSD advection shape overflows")?;
    if height == 0 || width == 0 || cells > MAX_CELLS {
        return Err("HSD advection shape exceeds bounds".into());
    }
    Ok(FrameHeader {
        manifest_path: path.to_owned(),
        manifest_identity: verified.manifest,
        bundle_source: verified.source,
        metadata: verified.metadata,
        valid_time,
        shape: [height, width],
    })
}

fn materialize_frame(header: FrameHeader) -> Result<Frame, String> {
    let [height, width] = header.shape;
    let bundle = F32Bundle::<Value>::open(
        &header.manifest_path,
        "hsd-compact-frame-v1",
        &header.bundle_source,
    )?;
    let latitudes = bundle
        .rows::<1>(
            "latitudes",
            &[header.shape[0] as u64, header.shape[1] as u64],
        )?
        .into_iter()
        .map(|[value]| value)
        .collect::<Vec<_>>();
    let longitudes = bundle
        .rows::<1>(
            "longitudes",
            &[header.shape[0] as u64, header.shape[1] as u64],
        )?
        .into_iter()
        .map(|[value]| value)
        .collect::<Vec<_>>();
    let mut bands = Vec::with_capacity(3);
    for name in ["band_b07", "band_b13", "band_b15"] {
        let values = bundle
            .rows::<1>(name, &[header.shape[0] as u64, header.shape[1] as u64])?
            .into_iter()
            .map(|[value]| value)
            .collect::<Vec<_>>();
        bands.push(values);
    }
    bundle.revalidate()?;
    let mut earth_count = 0usize;
    for (&lat, &lon) in latitudes.iter().zip(&longitudes) {
        match (lat.is_finite(), lon.is_finite()) {
            (true, true) => {
                if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                    return Err("HSD advection arrays contain invalid values".into());
                }
                earth_count += 1;
            }
            (false, false) => {
                if !lat.is_nan() || !lon.is_nan() {
                    return Err("HSD advection arrays contain invalid values".into());
                }
            }
            _ => return Err("HSD advection arrays contain invalid values".into()),
        }
    }
    if earth_count == 0
        || bands
            .iter()
            .any(|values| values.iter().any(|value| value.is_infinite()))
    {
        return Err("HSD advection arrays contain invalid values".into());
    }
    let bands: [Vec<f32>; 3] = bands
        .try_into()
        .map_err(|_| "HSD advection band contract is invalid")?;
    Ok(Frame {
        manifest_path: header.manifest_path,
        source: header.manifest_identity,
        shape: [height, width],
        latitudes,
        longitudes,
        bands,
    })
}

/// Central wavelengths (micrometers) for Himawari AHI bands B07, B13, B15.
const AHI_BAND_WAVELENGTHS_UM: [f64; 3] = [3.885, 10.41, 12.38];
const PLANCK_C2_UM_K: f64 = 14_387.768_77;

#[inline]
fn planck_radiance_rel(temp_k: f64, wavelength_um: f64) -> f64 {
    let x = (PLANCK_C2_UM_K / (wavelength_um * temp_k)).min(700.0);
    1.0 / (x.exp() - 1.0).max(1e-30)
}

#[inline]
fn inv_planck_temp_k(radiance_rel: f64, wavelength_um: f64) -> f64 {
    PLANCK_C2_UM_K / (wavelength_um * (1.0 + 1.0 / radiance_rel.max(1e-30)).ln())
}

/// Spatial bilinear interpolation in Planck radiance space for thermal IR bands,
/// eliminating brightness-temperature cold bias across sharp cloud edges.
#[inline]
fn bilinear_sample_4_planck(
    v00: f32,
    v01: f32,
    v10: f32,
    v11: f32,
    wx: f64,
    wy: f64,
    wavelength_um: f64,
) -> Option<f32> {
    let one_minus_wy = 1.0 - wy;
    let one_minus_wx = 1.0 - wx;
    let w00 = one_minus_wy * one_minus_wx;
    let w01 = one_minus_wy * wx;
    let w10 = wy * one_minus_wx;
    let w11 = wy * wx;
    if (w00 > 0.0 && !v00.is_finite())
        || (w01 > 0.0 && !v01.is_finite())
        || (w10 > 0.0 && !v10.is_finite())
        || (w11 > 0.0 && !v11.is_finite())
    {
        return None;
    }
    let positive_thermal = (w00 == 0.0 || v00 > 120.0)
        && (w01 == 0.0 || v01 > 120.0)
        && (w10 == 0.0 || v10 > 120.0)
        && (w11 == 0.0 || v11 > 120.0);
    if !positive_thermal {
        return bilinear_sample_4(v00, v01, v10, v11, wx, wy);
    }
    let mut rad_sum = 0.0f64;
    if w00 > 0.0 {
        rad_sum += planck_radiance_rel(f64::from(v00), wavelength_um) * w00;
    }
    if w01 > 0.0 {
        rad_sum += planck_radiance_rel(f64::from(v01), wavelength_um) * w01;
    }
    if w10 > 0.0 {
        rad_sum += planck_radiance_rel(f64::from(v10), wavelength_um) * w10;
    }
    if w11 > 0.0 {
        rad_sum += planck_radiance_rel(f64::from(v11), wavelength_um) * w11;
    }
    Some(inv_planck_temp_k(rad_sum, wavelength_um) as f32)
}

#[inline]
fn bilinear_sample_4(v00: f32, v01: f32, v10: f32, v11: f32, wx: f64, wy: f64) -> Option<f32> {
    let one_minus_wy = 1.0 - wy;
    let one_minus_wx = 1.0 - wx;
    let w00 = one_minus_wy * one_minus_wx;
    let w01 = one_minus_wy * wx;
    let w10 = wy * one_minus_wx;
    let w11 = wy * wx;
    if (w00 > 0.0 && !v00.is_finite())
        || (w01 > 0.0 && !v01.is_finite())
        || (w10 > 0.0 && !v10.is_finite())
        || (w11 > 0.0 && !v11.is_finite())
    {
        return None;
    }
    let mut sum = 0.0f64;
    if w00 > 0.0 {
        sum += f64::from(v00) * w00;
    }
    if w01 > 0.0 {
        sum += f64::from(v01) * w01;
    }
    if w10 > 0.0 {
        sum += f64::from(v10) * w10;
    }
    if w11 > 0.0 {
        sum += f64::from(v11) * w11;
    }
    Some(sum as f32)
}

#[cfg_attr(not(test), allow(dead_code))]
fn shifted(values: &[f32], shape: [usize; 2], dx: f64, dy: f64) -> Vec<f32> {
    shifted_band(values, shape, dx, dy, None)
}

fn shifted_band(
    values: &[f32],
    shape: [usize; 2],
    dx: f64,
    dy: f64,
    wavelength_um: Option<f64>,
) -> Vec<f32> {
    let [height, width] = shape;
    let mut result = vec![f32::NAN; values.len()];
    let dx_f32 = dx as f32;
    let dy_f32 = dy as f32;
    let max_x = (width - 1) as f64;
    let max_y = (height - 1) as f64;
    for y in 0..height {
        // Match NumPy's float32 coordinate grid: the scalar motion is
        // cast during subtraction before bilinear weights are widened.
        let source_y = f64::from(y as f32 - dy_f32);
        if !source_y.is_finite() || source_y < 0.0 || source_y > max_y {
            continue;
        }
        let y0 = source_y.floor() as usize;
        let y1 = (y0 + 1).min(height - 1);
        let wy = source_y - y0 as f64;
        let row0 = y0 * width;
        let row1 = y1 * width;
        let dst_row = y * width;
        for x in 0..width {
            let source_x = f64::from(x as f32 - dx_f32);
            if !source_x.is_finite() || source_x < 0.0 || source_x > max_x {
                continue;
            }
            let x0 = source_x.floor() as usize;
            let x1 = (x0 + 1).min(width - 1);
            let wx = source_x - x0 as f64;
            let sample = match wavelength_um {
                Some(wl) => bilinear_sample_4_planck(
                    values[row0 + x0],
                    values[row0 + x1],
                    values[row1 + x0],
                    values[row1 + x1],
                    wx,
                    wy,
                    wl,
                ),
                None => bilinear_sample_4(
                    values[row0 + x0],
                    values[row0 + x1],
                    values[row1 + x0],
                    values[row1 + x1],
                    wx,
                    wy,
                ),
            };
            if let Some(sampled) = sample {
                result[dst_row + x] = sampled;
            }
        }
    }
    result
}

fn validate_motion_field(field: &MotionField) -> Result<(), String> {
    let [grid_y, grid_x] = field.grid;
    if grid_y == 0 || grid_x == 0 || grid_y > MAX_FIELD_GRID || grid_x > MAX_FIELD_GRID {
        return Err("HSD advection motion field grid is out of bounds".into());
    }
    let cells = grid_y * grid_x;
    if field.dx_px_per_hour.len() != cells
        || field.dy_px_per_hour.len() != cells
        || field.confidence.len() != cells
    {
        return Err("HSD advection motion field arrays do not match its grid".into());
    }
    if field
        .dx_px_per_hour
        .iter()
        .chain(&field.dy_px_per_hour)
        .any(|value| !value.is_finite() || value.abs() > MAX_MOTION_COMPONENT)
    {
        return Err("HSD advection motion field velocity is invalid".into());
    }
    if field
        .confidence
        .iter()
        .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
    {
        return Err("HSD advection motion field confidence is invalid".into());
    }
    Ok(())
}

fn field_fingerprint(field: &MotionField) -> String {
    let mut input = format!("{}x{}", field.grid[0], field.grid[1]);
    for value in field
        .dx_px_per_hour
        .iter()
        .chain(&field.dy_px_per_hour)
        .chain(&field.confidence)
    {
        let value = if *value == 0.0 { 0.0 } else { *value };
        input.push_str(&format!("|{value:.17e}"));
    }
    Sha256::digest(input.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Per-pixel displacement from a coarse motion field, bilinearly interpolated
/// over block centers and blended toward the rigid global velocity by local
/// confidence, so unreliable blocks advect exactly like the global estimate.
fn field_displacements(
    shape: [usize; 2],
    horizon_hours: f64,
    global_dx: f64,
    global_dy: f64,
    field: &MotionField,
) -> (Vec<f64>, Vec<f64>) {
    let [height, width] = shape;
    let [grid_y, grid_x] = field.grid;
    let block_count = grid_y * grid_x;
    let mut blended_vx = Vec::with_capacity(block_count);
    let mut blended_vy = Vec::with_capacity(block_count);
    for i in 0..block_count {
        let confidence = field.confidence[i].clamp(0.0, 1.0);
        blended_vx.push(confidence * field.dx_px_per_hour[i] + (1.0 - confidence) * global_dx);
        blended_vy.push(confidence * field.dy_px_per_hour[i] + (1.0 - confidence) * global_dy);
    }
    let mut disp_x = Vec::with_capacity(height * width);
    let mut disp_y = Vec::with_capacity(height * width);
    let col_interp: Vec<(usize, usize, f64, f64)> = (0..width)
        .map(|x| {
            let gx = ((x as f64 + 0.5) * grid_x as f64 / width as f64 - 0.5)
                .clamp(0.0, (grid_x - 1) as f64);
            let x0 = gx.floor() as usize;
            let x1 = (x0 + 1).min(grid_x - 1);
            let wx = gx - x0 as f64;
            (x0, x1, wx, 1.0 - wx)
        })
        .collect();
    for y in 0..height {
        let gy = ((y as f64 + 0.5) * grid_y as f64 / height as f64 - 0.5)
            .clamp(0.0, (grid_y - 1) as f64);
        let y0 = gy.floor() as usize;
        let y1 = (y0 + 1).min(grid_y - 1);
        let wy = gy - y0 as f64;
        let one_minus_wy = 1.0 - wy;
        let row0 = y0 * grid_x;
        let row1 = y1 * grid_x;
        for &(x0, x1, wx, one_minus_wx) in &col_interp {
            let w00 = one_minus_wy * one_minus_wx;
            let w01 = one_minus_wy * wx;
            let w10 = wy * one_minus_wx;
            let w11 = wy * wx;
            let i00 = row0 + x0;
            let i01 = row0 + x1;
            let i10 = row1 + x0;
            let i11 = row1 + x1;
            let vx = w00 * blended_vx[i00]
                + w01 * blended_vx[i01]
                + w10 * blended_vx[i10]
                + w11 * blended_vx[i11];
            let vy = w00 * blended_vy[i00]
                + w01 * blended_vy[i01]
                + w10 * blended_vy[i10]
                + w11 * blended_vy[i11];
            disp_x.push(vx * horizon_hours);
            disp_y.push(vy * horizon_hours);
        }
    }
    (disp_x, disp_y)
}

#[cfg_attr(not(test), allow(dead_code))]
fn shifted_by_displacements(
    values: &[f32],
    shape: [usize; 2],
    disp_x: &[f64],
    disp_y: &[f64],
) -> Vec<f32> {
    shifted_by_displacements_band(values, shape, disp_x, disp_y, None)
}

fn shifted_by_displacements_band(
    values: &[f32],
    shape: [usize; 2],
    disp_x: &[f64],
    disp_y: &[f64],
    wavelength_um: Option<f64>,
) -> Vec<f32> {
    let [height, width] = shape;
    let mut result = vec![f32::NAN; values.len()];
    let max_x = (width - 1) as f64;
    let max_y = (height - 1) as f64;
    for y in 0..height {
        let dst_row = y * width;
        let y_f32 = y as f32;
        for x in 0..width {
            let idx = dst_row + x;
            let source_x = f64::from(x as f32 - disp_x[idx] as f32);
            let source_y = f64::from(y_f32 - disp_y[idx] as f32);
            if !source_x.is_finite()
                || !source_y.is_finite()
                || source_x < 0.0
                || source_x > max_x
                || source_y < 0.0
                || source_y > max_y
            {
                continue;
            }
            let x0 = source_x.floor() as usize;
            let y0 = source_y.floor() as usize;
            let x1 = (x0 + 1).min(width - 1);
            let y1 = (y0 + 1).min(height - 1);
            let row0 = y0 * width;
            let row1 = y1 * width;
            let wx = source_x - x0 as f64;
            let wy = source_y - y0 as f64;
            let sample = match wavelength_um {
                Some(wl) => bilinear_sample_4_planck(
                    values[row0 + x0],
                    values[row0 + x1],
                    values[row1 + x0],
                    values[row1 + x1],
                    wx,
                    wy,
                    wl,
                ),
                None => bilinear_sample_4(
                    values[row0 + x0],
                    values[row0 + x1],
                    values[row1 + x0],
                    values[row1 + x1],
                    wx,
                    wy,
                ),
            };
            if let Some(sampled) = sample {
                result[idx] = sampled;
            }
        }
    }
    result
}

fn output_metadata(
    metadata: &Value,
    target_time: DateTime<Utc>,
    reason: &str,
    horizon_hours: f64,
) -> Result<Value, String> {
    let source = metadata_string(metadata, "source")?;
    let observation_time = match metadata.get("observation_time_utc") {
        Some(value) => time_contract::parse_utc(
            value
                .as_str()
                .ok_or("HSD observation_time_utc must be a string")?,
        )?,
        None => time_contract::parse_utc(metadata_string(metadata, "valid_time_utc")?)?,
    };
    let mut updated = metadata
        .as_object()
        .ok_or("HSD advection frame metadata is not an object")?
        .clone();
    updated.insert(
        "valid_time_utc".into(),
        Value::String(time_contract::iso(target_time)),
    );
    updated.insert(
        "observation_time_utc".into(),
        Value::String(time_contract::iso(observation_time)),
    );
    updated.insert(
        "ready_time_utc".into(),
        Value::String(time_contract::iso(target_time + Duration::minutes(5))),
    );
    updated.insert(
        "source".into(),
        Value::String(format!(
            "{source}|advection={reason}|horizon={horizon_hours:.3}h"
        )),
    );
    Ok(Value::Object(updated))
}

fn output_key(
    source: &SourceIdentity,
    valid_time: DateTime<Utc>,
    target_time: DateTime<Utc>,
    params: &Params,
    dx: f64,
    dy: f64,
) -> String {
    let field_part = params
        .motion_field
        .as_ref()
        .map(field_fingerprint)
        .unwrap_or_default();
    let input = format!(
        "{ADVECTION_ALGORITHM_VERSION}|{}|{}|{target_time}|{horizon_hours:.17e}|{scale:.17e}|{dx:.17e}|{dy:.17e}|{reason}|{field_part}",
        source.sha256,
        time_contract::iso(valid_time),
        horizon_hours = params.horizon_hours,
        scale = params.scale,
        reason = params.reason,
    );
    Sha256::digest(input.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn response(manifest_path: PathBuf, metadata: &Value, applied: bool) -> Result<Value, String> {
    let observation_time = metadata
        .get("observation_time_utc")
        .and_then(Value::as_str)
        .unwrap_or(metadata_string(metadata, "valid_time_utc")?);
    Ok(json!({
        "contract": "rust-desktop-nowcast-hsd-advection-v2",
        "runtime_python_used": false,
        "manifest_path": manifest_path,
        "applied": applied,
        "valid_time_utc": metadata_string(metadata, "valid_time_utc")?,
        "observation_time_utc": observation_time,
        "source": metadata_string(metadata, "source")?,
        "quality": metadata_string(metadata, "quality")?,
    }))
}

pub fn execute(params: Params) -> Result<Value, String> {
    if !params.output_dir.is_absolute()
        || !fs::symlink_metadata(&params.output_dir)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_dir()
    {
        return Err("HSD advection output directory must be an existing directory".into());
    }
    if !params.horizon_hours.is_finite()
        || !(0.0..=MAX_HORIZON_HOURS).contains(&params.horizon_hours)
        || !params.scale.is_finite()
        || !(0.0..=1.0).contains(&params.scale)
        || !params.motion_dx_px_per_hour.is_finite()
        || !params.motion_dx_px_per_hour.abs().le(&MAX_MOTION_COMPONENT)
        || !params.motion_dy_px_per_hour.is_finite()
        || !params.motion_dy_px_per_hour.abs().le(&MAX_MOTION_COMPONENT)
        || params.reason.is_empty()
        || params.reason.len() > 64
        || !params.reason.is_ascii()
        || !matches!(
            params.motion_quality.as_str(),
            "strong" | "decayed" | "observation" | "unknown" | "diagnostic-only"
        )
    {
        return Err("invalid HSD advection request".into());
    }
    if let Some(field) = &params.motion_field {
        validate_motion_field(field)?;
    }
    let header = load_header(&params.manifest_path)?;
    let target_time = time_contract::parse_utc(&params.target_time_utc)?;
    let expected_horizon = target_time
        .signed_duration_since(header.valid_time)
        .num_microseconds()
        .ok_or("HSD advection target interval overflows")? as f64
        / 3_600_000_000.0;
    if (expected_horizon - params.horizon_hours).abs() > 1e-6 {
        return Err("HSD advection horizon does not match target time".into());
    }
    if !params.applied {
        return response(params.manifest_path, &header.metadata, false);
    }
    if target_time <= header.valid_time
        || params.scale <= 0.0
        || !matches!(params.motion_quality.as_str(), "strong" | "decayed")
    {
        return Err("applied HSD advection has an invalid plan".into());
    }
    let metadata = output_metadata(
        &header.metadata,
        target_time,
        &params.reason,
        params.horizon_hours,
    )?;
    let effective_horizon = params.horizon_hours * params.scale;
    let dx = params.motion_dx_px_per_hour * effective_horizon;
    let dy = params.motion_dy_px_per_hour * effective_horizon;
    let root = params.output_dir.join(format!(
        "advection-{}",
        output_key(
            &header.manifest_identity,
            header.valid_time,
            target_time,
            &params,
            dx,
            dy,
        )
    ));
    let manifest_path = root.join("manifest.json");
    if fs::symlink_metadata(&manifest_path)
        .ok()
        .is_some_and(|metadata| metadata.file_type().is_file())
    {
        let existing = verify_files(&manifest_path, "hsd-compact-frame-v1")?;
        if existing.source != header.manifest_identity {
            return Err("HSD advection bundle source identity changed".into());
        }
        return response(manifest_path, &metadata, true);
    }
    if fs::symlink_metadata(&root).is_ok() {
        return Err("HSD advection output bundle already exists but is incomplete".into());
    }
    let frame = materialize_frame(header)?;
    let bands: [Vec<f32>; 3] = if let Some(field) = &params.motion_field {
        let (disp_x, disp_y) = field_displacements(
            frame.shape,
            effective_horizon,
            params.motion_dx_px_per_hour,
            params.motion_dy_px_per_hour,
            field,
        );
        [
            shifted_by_displacements_band(
                &frame.bands[0],
                frame.shape,
                &disp_x,
                &disp_y,
                Some(AHI_BAND_WAVELENGTHS_UM[0]),
            ),
            shifted_by_displacements_band(
                &frame.bands[1],
                frame.shape,
                &disp_x,
                &disp_y,
                Some(AHI_BAND_WAVELENGTHS_UM[1]),
            ),
            shifted_by_displacements_band(
                &frame.bands[2],
                frame.shape,
                &disp_x,
                &disp_y,
                Some(AHI_BAND_WAVELENGTHS_UM[2]),
            ),
        ]
    } else {
        [
            shifted_band(
                &frame.bands[0],
                frame.shape,
                dx,
                dy,
                Some(AHI_BAND_WAVELENGTHS_UM[0]),
            ),
            shifted_band(
                &frame.bands[1],
                frame.shape,
                dx,
                dy,
                Some(AHI_BAND_WAVELENGTHS_UM[1]),
            ),
            shifted_band(
                &frame.bands[2],
                frame.shape,
                dx,
                dy,
                Some(AHI_BAND_WAVELENGTHS_UM[2]),
            ),
        ]
    };
    let mut writer = BundleWriter::create(
        &root,
        "hsd-compact-frame-v1",
        frame.source.clone(),
        metadata.clone(),
    )?;
    let shape = [frame.shape[0] as u64, frame.shape[1] as u64];
    writer.f32("latitudes", &shape, frame.latitudes)?;
    writer.f32("longitudes", &shape, frame.longitudes)?;
    let [band_b07, band_b13, band_b15] = bands;
    writer.f32("band_b07", &shape, band_b07)?;
    writer.f32("band_b13", &shape, band_b13)?;
    writer.f32("band_b15", &shape, band_b15)?;
    let manifest = writer.commit(&frame.manifest_path)?;
    response(manifest, &metadata, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advection_metadata_keeps_observation_time_separate_from_target_time() {
        let source_time = time_contract::parse_utc("2026-12-07T08:00:00Z").unwrap();
        let target_time = time_contract::parse_utc("2026-12-07T12:00:00Z").unwrap();
        let metadata = json!({
            "valid_time_utc": time_contract::iso(source_time),
            "ready_time_utc": time_contract::iso(source_time + Duration::minutes(5)),
            "source": "noaa-himawari9-hsd-calibrated:fixture"
        });

        let projected = output_metadata(&metadata, target_time, "strong", 4.0).unwrap();

        assert_eq!(projected["valid_time_utc"], time_contract::iso(target_time));
        assert_eq!(
            projected["observation_time_utc"],
            time_contract::iso(source_time)
        );
        assert_eq!(
            projected["ready_time_utc"],
            time_contract::iso(target_time + Duration::minutes(5))
        );

        let next_target = target_time + Duration::hours(1);
        let advected_again = output_metadata(&projected, next_target, "decayed", 5.0).unwrap();
        assert_eq!(
            advected_again["valid_time_utc"],
            time_contract::iso(next_target)
        );
        assert_eq!(
            advected_again["observation_time_utc"],
            time_contract::iso(source_time)
        );
    }

    #[test]
    fn exact_edges_and_zero_weight_missing_neighbors_remain_sampleable() {
        let values = [1., 2., 3., f32::NAN, 5., 6.];
        let still = shifted(&values, [2, 3], 0., 0.);
        assert_eq!(&still[..3], &[1., 2., 3.]);
        assert_eq!(&still[4..], &[5., 6.]);
        let moved = shifted(&values, [2, 3], 1., 0.);
        assert_eq!(moved[5], 5.);
        let field = shifted_by_displacements(&values, [2, 3], &[0.; 6], &[0.; 6]);
        for (a, b) in field.iter().zip(still) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    fn field(grid: [usize; 2], dx: Vec<f64>, dy: Vec<f64>, confidence: Vec<f64>) -> MotionField {
        MotionField {
            grid,
            dx_px_per_hour: dx,
            dy_px_per_hour: dy,
            confidence,
        }
    }

    #[test]
    fn field_validation_rejects_mismatched_lengths() {
        let bad = field([2, 2], vec![0.0; 3], vec![0.0; 4], vec![1.0; 4]);
        assert!(validate_motion_field(&bad).is_err());
    }

    #[test]
    fn field_validation_rejects_bad_confidence() {
        let bad = field([1, 1], vec![0.0], vec![0.0], vec![1.5]);
        assert!(validate_motion_field(&bad).is_err());
        let good = field([1, 1], vec![0.0], vec![0.0], vec![1.0]);
        assert!(validate_motion_field(&good).is_ok());
    }

    #[test]
    fn zero_confidence_field_matches_global() {
        let shape = [8, 16];
        let f = field([2, 2], vec![99.0; 4], vec![-99.0; 4], vec![0.0; 4]);
        let (dx, dy) = field_displacements(shape, 2.0, 3.0, -2.0, &f);
        assert!(dx.iter().all(|v| (*v - 6.0).abs() < 1e-9));
        assert!(dy.iter().all(|v| (*v + 4.0).abs() < 1e-9));
    }

    #[test]
    fn uniform_full_confidence_field_matches_global() {
        let shape = [8, 16];
        let f = field([2, 2], vec![3.0; 4], vec![-2.0; 4], vec![1.0; 4]);
        let (dx, dy) = field_displacements(shape, 2.0, 3.0, -2.0, &f);
        assert!(dx.iter().all(|v| (*v - 6.0).abs() < 1e-9));
        assert!(dy.iter().all(|v| (*v + 4.0).abs() < 1e-9));
    }

    #[test]
    fn varying_field_interpolates_across_blocks() {
        let shape = [8, 16];
        let f = field([1, 2], vec![0.0, 10.0], vec![0.0, 0.0], vec![1.0, 1.0]);
        let (dx, _dy) = field_displacements(shape, 1.0, 0.0, 0.0, &f);
        assert!(dx[0] < dx[7]);
        assert!(dx[7] < dx[15]);
        assert!((dx[15] - 10.0).abs() < 1e-9);
        assert!(dx[0].abs() < 1e-9);
    }

    #[test]
    fn block_confidence_blends_velocity_before_spatial_interpolation() {
        let f = field([1, 2], vec![10.0, 0.0], vec![0.0, 0.0], vec![1.0, 0.0]);
        let (dx, _) = field_displacements([1, 3], 1.0, 0.0, 0.0, &f);
        assert_eq!(dx, [10.0, 5.0, 0.0]);
    }

    #[test]
    fn motion_field_fingerprint_normalizes_signed_zero() {
        let positive = field([1, 1], vec![0.0], vec![0.0], vec![0.0]);
        let negative = field([1, 1], vec![-0.0], vec![-0.0], vec![-0.0]);
        assert_eq!(field_fingerprint(&positive), field_fingerprint(&negative));
    }

    #[test]
    fn uniform_displacements_match_global_shift() {
        let shape = [16, 16];
        let values: Vec<f32> = (0..256).map(|i| (i % 17) as f32 * 3.0).collect();
        let (dx, dy) = (2.5_f64, -1.5_f64);
        let disp_x = vec![dx; 256];
        let disp_y = vec![dy; 256];
        let field_shifted = shifted_by_displacements(&values, shape, &disp_x, &disp_y);
        let global_shifted = shifted(&values, shape, dx, dy);
        assert_eq!(field_shifted.len(), global_shifted.len());
        for (left, right) in field_shifted.iter().zip(&global_shifted) {
            match (left.is_finite(), right.is_finite()) {
                (true, true) => assert!((left - right).abs() < 1e-6),
                (false, false) => {}
                _ => panic!("finite mismatch"),
            }
        }
    }
}
