//! Offline raw-model -> CAMS -> regional ray-trace assessment.
//! This preserves the complete native assessment tensor, not the public
//! forecast/event-window/diagnostic JSON response.
use crate::native::cams::{Mapped, LEVELS};
use crate::native::{derivation, gfs, timeline, NATIONAL_OUTPUT_FIELDS};
use crate::tensor_bundle::{
    source_identity, BundleWriter, ProfileTensor, SourceIdentity, MAX_BUNDLE_BYTES,
};
use crate::time_contract::{parse_date, parse_utc};
use crate::{astronomy::Phenomenon, cams, ecmwf, grib::EcCodes, request_file};
use chrono::{DateTime, Duration, Timelike, Utc};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("assessment cancelled".into())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Model {
    Gfs,
    EcmwfBasic,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Observer {
    pub name: Option<String>,
    pub lat: f64,
    pub lon: f64,
    pub timezone_name: String,
    pub elevation_source: Elevation,
    pub elevation_m: Option<f64>,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Elevation {
    Observer,
    ModelGrid,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Frame {
    pub hour: u32,
    pub path: PathBuf,
    /// Extra longitude-segment files for wrapped (antimeridian) envelopes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<PathBuf>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OpticalFile {
    pub valid_time: String,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Input {
    pub model: Model,
    pub cycle_utc: String,
    pub date: String,
    pub phenomenon: Phenomenon,
    pub points: Vec<Observer>,
    pub frames: Vec<Frame>,
    pub cams: Vec<OpticalFile>,
    pub radius_km: f64,
    pub bbox: Option<[f64; 4]>,
    #[serde(default)]
    pub include_point_core: bool,
    pub point_spacing_deg: Option<f64>,
    pub compute_backend_requested: Option<String>,
    #[serde(default)]
    pub derived_cache: Option<crate::derived_cache::Config>,
    /// Regional grid product: skip the per-cell grid/aerosol tensors, per-point
    /// diagnostics tensors and the full observer DTO; keep the map/timeline
    /// contract plus the bounded frozen profile source. Point and service
    /// forecasts keep the full contract.
    #[serde(default)]
    pub compact_results: bool,
}

#[derive(Serialize)]
struct Source {
    path: PathBuf,
    role: String,
    identity: SourceIdentity,
}
impl Source {
    fn capture(path: PathBuf, role: String) -> Result<Self, String> {
        let metadata = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if !metadata.file_type().is_file() || metadata.len() > 512 * 1024 * 1024 {
            return Err("assessment source must be a regular nonsymlink file <=512 MiB".into());
        }
        let identity = source_identity(&path)?;
        Ok(Self {
            path,
            role,
            identity,
        })
    }
    fn revalidate(&self) -> Result<(), String> {
        let metadata = std::fs::symlink_metadata(&self.path).map_err(|e| e.to_string())?;
        if !metadata.file_type().is_file() || source_identity(&self.path)? != self.identity {
            return Err("assessment source changed during execution".into());
        }
        Ok(())
    }
}

/// Committed children are provisional until the parent manifest is committed.
/// Delete only our known files; preserve unexpected concurrent additions.
#[derive(Default)]
struct Children {
    owned: Vec<PathBuf>,
    root: Option<PathBuf>,
    retained: bool,
}
impl Drop for Children {
    fn drop(&mut self) {
        if !self.retained {
            for root in self.owned.iter().rev() {
                for name in [
                    "profiles.npy",
                    "families.npy",
                    "sounding_surface.npy",
                    "sounding_extra.npy",
                    "sounding_extra_levels_hpa.npy",
                ] {
                    let _ = std::fs::remove_file(root.join(name));
                }
                let _ = std::fs::remove_file(root.join("manifest.json"));
                let _ = std::fs::remove_dir(root);
            }
            if let Some(root) = &self.root {
                let _ = std::fs::remove_dir(root);
            }
        }
    }
}

#[derive(Clone, Serialize)]
pub(crate) struct Geometry {
    rows: usize,
    cols: usize,
    lat0: f32,
    lon0: f32,
    spacing: f32,
    #[serde(skip)]
    lats: Vec<f32>,
    #[serde(skip)]
    lons: Vec<f32>,
}
impl Geometry {
    pub(crate) fn canonicalize(grid: &mut gfs::GfsGrid) -> Result<Self, String> {
        let unique = |values: &[f32]| {
            let mut axis = values.to_vec();
            axis.sort_by(f32::total_cmp);
            axis.dedup_by(|a, b| *a == *b);
            axis
        };
        if grid
            .latitudes
            .iter()
            .chain(&grid.longitudes)
            .any(|v| !v.is_finite())
        {
            return Err("nonfinite regional coordinates".into());
        }
        let lats = unique(&grid.latitudes);
        let mut lons = unique(&grid.longitudes);
        let cells = grid.latitudes.len();
        if cells == 0 || cells > derivation::MAX_WRAPPED_CELLS || lats.len() * lons.len() != cells {
            return Err("regional assessment requires a complete rectangular grid".into());
        }
        let spacing = lats
            .windows(2)
            .next()
            .map(|p| p[1] - p[0])
            .or_else(|| {
                lons.windows(2)
                    .map(|p| p[1] - p[0])
                    .chain((lons.len() > 1).then(|| 360.0 + lons[0] - lons[lons.len() - 1]))
                    .filter(|gap| *gap > 0.0)
                    .min_by(f32::total_cmp)
            })
            .ok_or("cannot infer regional grid spacing")?;
        let regular = |axis: &[f32]| {
            axis.windows(2)
                .all(|p| ((p[1] - p[0]) - spacing).abs() <= 1e-5)
        };
        if !regular(&lons) && lons.len() > 1 {
            // A contiguous circular axis has one omitted arc and no other
            // gaps. Rotate only that seam; arbitrary sparse axes stay invalid.
            let breaks: Vec<_> = (0..lons.len())
                .filter(|&i| {
                    let next = if i + 1 == lons.len() {
                        lons[0] + 360.0
                    } else {
                        lons[i + 1]
                    };
                    ((next - lons[i]) - spacing).abs() > 1e-5
                })
                .collect();
            if breaks.len() == 1 && breaks[0] + 1 < lons.len() {
                let seam = breaks[0] + 1;
                lons = lons[seam..]
                    .iter()
                    .copied()
                    .chain(lons[..seam].iter().map(|lon| lon + 360.0))
                    .collect();
            }
        }
        if !spacing.is_finite() || spacing <= 0.0 || !regular(&lats) || !regular(&lons) {
            return Err(
                "regional assessment requires uniform common latitude/longitude spacing".into(),
            );
        }
        let end = *lons.last().unwrap();
        let unwrap = lons[0] < -180.0 || end > 180.0 || (end == 180.0 && lons[0] > -180.0);
        let center = (lons[0] + lons[lons.len() - 1]) * 0.5;
        let mapped_lons: Vec<_> = grid
            .longitudes
            .iter()
            .map(|&lon| {
                if unwrap {
                    lon + 360.0 * ((center - lon) / 360.0).round()
                } else {
                    lon
                }
            })
            .collect();
        let mut order = vec![usize::MAX; cells];
        for (i, (&lat, &lon)) in grid.latitudes.iter().zip(&mapped_lons).enumerate() {
            let r = lats.partition_point(|v| *v < lat);
            let c = lons.partition_point(|v| *v < lon);
            let target = r * lons.len() + c;
            if order[target] != usize::MAX {
                return Err("duplicate regional coordinate".into());
            }
            order[target] = i;
        }
        if order.contains(&usize::MAX) {
            return Err("regional grid has coordinate holes".into());
        }
        if order.iter().enumerate().any(|(i, v)| i != *v) {
            grid.latitudes = order.iter().map(|&i| grid.latitudes[i]).collect();
            for values in grid.fields.values_mut() {
                *values = order.iter().map(|&i| values[i]).collect();
            }
        }
        if unwrap || order.iter().enumerate().any(|(i, v)| i != *v) {
            grid.longitudes = order.iter().map(|&i| mapped_lons[i]).collect();
        }
        Ok(Self {
            rows: lats.len(),
            cols: lons.len(),
            lat0: lats[0],
            lon0: lons[0],
            spacing,
            lats,
            lons,
        })
    }
    fn longitude(&self, lon: f64) -> f64 {
        let west = f64::from(self.lons[0]);
        let east = f64::from(*self.lons.last().unwrap());
        if west < -180.0 || east > 180.0 || (east == 180.0 && west > -180.0) {
            lon + 360.0 * (((west + east) * 0.5 - lon) / 360.0).round()
        } else if lon == 180.0 && west == -180.0 && east < 180.0 {
            -180.0
        } else {
            lon
        }
    }
    fn inside(&self, lat: f64, lon: f64) -> bool {
        let lon = self.longitude(lon);
        lat >= f64::from(self.lats[0]) - 1e-6
            && lat <= f64::from(*self.lats.last().unwrap()) + 1e-6
            && lon >= f64::from(self.lons[0]) - 1e-6
            && lon <= f64::from(*self.lons.last().unwrap()) + 1e-6
    }
    fn terrain(&self, values: &[f32], lat: f64, lon: f64) -> f64 {
        let bound = |axis: &[f32], x: f64| {
            let b = axis
                .partition_point(|v| f64::from(*v) < x)
                .min(axis.len() - 1);
            let a = b.saturating_sub(1);
            let d = f64::from(axis[b]) - f64::from(axis[a]);
            (
                a,
                b,
                if d > 0.0 {
                    ((x - f64::from(axis[a])) / d).clamp(0.0, 1.0)
                } else {
                    0.0
                },
            )
        };
        let (a, b, y) = bound(&self.lats, lat);
        let (c, d, x) = bound(
            &self.lons,
            self.longitude((lon + 180.0).rem_euclid(360.0) - 180.0),
        );
        let q = |r, c| f64::from(values[r * self.cols + c]);
        q(a, c) * (1.0 - y) * (1.0 - x)
            + q(a, d) * (1.0 - y) * x
            + q(b, c) * y * (1.0 - x)
            + q(b, d) * y * x
    }
    fn stencil(&self, observer: [f32; 3]) -> ([usize; 4], [f32; 4]) {
        let r = (observer[0] - self.lat0) / self.spacing;
        let c = (self.longitude(f64::from(observer[1])) as f32 - self.lon0) / self.spacing;
        let a = r.floor().clamp(0.0, (self.rows - 1) as f32) as usize;
        let b = c.floor().clamp(0.0, (self.cols - 1) as f32) as usize;
        let d = (a + 1).min(self.rows - 1);
        let e = (b + 1).min(self.cols - 1);
        let y = (r - a as f32).clamp(0.0, 1.0);
        let x = (c - b as f32).clamp(0.0, 1.0);
        (
            [
                a * self.cols + b,
                a * self.cols + e,
                d * self.cols + b,
                d * self.cols + e,
            ],
            [(1.0 - y) * (1.0 - x), (1.0 - y) * x, y * (1.0 - x), y * x],
        )
    }
}

fn validate_gfs(grid: &gfs::GfsGrid, terrain: &[f32]) -> Result<(), String> {
    for level in gfs::PRESSURE_LEVELS {
        let get = |name: &str| {
            grid.fields
                .get(&("isobaricInhPa".into(), level, name.into()))
        };
        let height = get("gh");
        let a = get("tcc");
        let b = get("tcdc");
        let liquid = get("clwmr");
        let ice = get("icmr");
        let nominal = 44330.0 * (1.0 - (f64::from(level) / 1013.25).powf(0.190263));
        for (i, &surface) in terrain.iter().enumerate() {
            if f64::from(surface) >= nominal - 500.0 {
                continue;
            }
            if !height.is_some_and(|v| v[i].is_finite()) {
                return Err(format!(
                    "GFS national input missing geometry at {level} hPa"
                ));
            }
            let amount = a.is_some_and(|v| v[i].is_finite()) || b.is_some_and(|v| v[i].is_finite());
            let phase = match (liquid, ice) {
                (Some(l), Some(r)) => {
                    l[i].is_finite() && r[i].is_finite() && (l[i] > 0.0 || r[i] > 0.0)
                }
                _ => false,
            };
            if !(amount || phase) {
                return Err(format!(
                    "GFS national input missing cloud evidence at {level} hPa"
                ));
            }
        }
    }
    Ok(())
}

fn resolve(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_owned()
    } else {
        base.join(path)
    }
}

/// Clamp mild GFS relative-humidity supersaturation or interpolation undershoot
/// into `[0, 100]` (matching the EC and nowcast-prior paths), while leaving
/// corrupted values outside `[-5, 120]` intact so `RawGrid::from_gfs` rejects them.
pub(crate) fn clamp_gfs_humidity(grid: &mut gfs::GfsGrid) {
    for ((kind, _, name), values) in &mut grid.fields {
        if kind == "isobaricInhPa" && name == "r" {
            for value in values.iter_mut() {
                if value.is_finite() && (-5.0..=120.0).contains(value) {
                    *value = value.clamp(0.0, 100.0);
                }
            }
        }
    }
}

fn subset_gfs(grid: &mut gfs::GfsGrid, bbox: Option<[f64; 4]>) -> Result<(), String> {
    let Some([west, east, north, south]) = bbox else {
        return Ok(());
    };
    let indices: Vec<_> = grid
        .latitudes
        .iter()
        .zip(&grid.longitudes)
        .enumerate()
        .filter_map(|(i, (&lat, &lon))| {
            (lat <= north as f32
                && lat >= south as f32
                && gfs::longitude_in_bounds(f64::from(lon), west, east))
            .then_some(i)
        })
        .collect();
    if indices.is_empty() {
        return Err("GFS stored bbox has no cells".into());
    }
    grid.latitudes = indices.iter().map(|&i| grid.latitudes[i]).collect();
    grid.longitudes = indices.iter().map(|&i| grid.longitudes[i]).collect();
    for values in grid.fields.values_mut() {
        *values = indices.iter().map(|&i| values[i]).collect();
    }
    Ok(())
}
/// Stitch a second longitude-segment grid onto `base` (wrapped envelopes).
/// Both parts must share the latitude axis and field set; longitudes are
/// concatenated in segment order and the rectangular layout is re-sorted.
pub(crate) fn merge_gfs_grids(base: &mut gfs::GfsGrid, part: gfs::GfsGrid) -> Result<(), String> {
    if base.fields.keys().collect::<Vec<_>>() != part.fields.keys().collect::<Vec<_>>() {
        return Err("wrapped GFS segments carry different fields".into());
    }
    // Cells are (lat, lon) pairs; order the union by latitude then longitude
    // so Geometry::canonicalize sees the same rectangular layout as a single
    // ordinary file.
    let mut cells: Vec<(f32, f32, usize, usize)> = Vec::new();
    let mut seen = std::collections::HashMap::new();
    for (seg, grid) in [(0_usize, &*base), (1, &part)] {
        for (j, (&lat, &lon)) in grid.latitudes.iter().zip(&grid.longitudes).enumerate() {
            let seam = lon.abs() == 180.0;
            let key = (
                lat.to_bits(),
                if seam {
                    (-180.0_f32).to_bits()
                } else {
                    lon.to_bits()
                },
            );
            if let Some(previous_segment) = seen.get(&key) {
                if seam && *previous_segment == 0 && seg == 1 {
                    continue;
                }
                return Err("wrapped GFS segments overlap".into());
            }
            seen.insert(key, seg);
            cells.push((lat, lon, seg, j));
        }
    }
    cells.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let keys: Vec<_> = base.fields.keys().cloned().collect();
    for key in keys {
        let a = &base.fields[&key];
        let b = &part.fields[&key];
        let merged: Vec<f32> = cells
            .iter()
            .map(|&(_, _, seg, j)| if seg == 0 { a[j] } else { b[j] })
            .collect();
        base.fields.insert(key, merged);
    }
    base.latitudes = cells.iter().map(|&(lat, _, _, _)| lat).collect();
    base.longitudes = cells.iter().map(|&(_, lon, _, _)| lon).collect();
    Ok(())
}

pub(crate) fn segment_bboxes(bbox: Option<[f64; 4]>) -> Vec<[f64; 4]> {
    match bbox {
        Some(bbox) if bbox[0] > bbox[1] => vec![
            [bbox[0], 180.0, bbox[2], bbox[3]],
            [-180.0, bbox[1], bbox[2], bbox[3]],
        ],
        Some(bbox) => vec![bbox],
        None => vec![],
    }
}

fn sample_terrain(grid: &mut gfs::GfsGrid, points: &[Observer]) -> Result<Vec<f64>, String> {
    let geometry = Geometry::canonicalize(grid)?;
    let surface = grid
        .fields
        .get(&("surface".into(), 0, "orog".into()))
        .ok_or("missing model orography")?;
    points
        .iter()
        .map(|point| {
            if !geometry.inside(point.lat, point.lon) {
                return Err("terrain observer is outside the GFS domain".to_string());
            }
            let value = geometry.terrain(surface, point.lat, point.lon);
            if !value.is_finite() || !(-500.0..=9000.0).contains(&value) {
                return Err("invalid sampled GFS terrain".to_string());
            }
            Ok(value)
        })
        .collect()
}

pub(crate) fn terrain_at(
    codes: &EcCodes,
    paths: &[PathBuf],
    cycle: DateTime<Utc>,
    hour: u32,
    bbox: [f64; 4],
    points: &[Observer],
) -> Result<Vec<f64>, String> {
    if paths.is_empty() {
        return Err("terrain prepass requires at least one GFS file".into());
    }
    let before = paths
        .iter()
        .enumerate()
        .map(|(index, path)| Source::capture(path.clone(), format!("terrain-prepass:{index}")))
        .collect::<Result<Vec<_>, _>>()?;
    let segments = segment_bboxes(Some(bbox));
    let base_bbox = segments.first().copied().unwrap_or(bbox);
    // Subset during decode: wide sync envelopes exceed the full-frame budget
    // even though only the point domain's cells are ever consumed.
    let mut grid = codes.decode_gfs_frame_subset(
        &paths[0],
        4096,
        derivation::MAX_CELLS,
        Some((cycle, hour)),
        base_bbox,
    )?;
    for (index, extra) in paths[1..].iter().enumerate() {
        let part_bbox = segments.get(index + 1).copied().unwrap_or(bbox);
        let mut part = codes.decode_gfs_frame_subset(
            extra,
            4096,
            derivation::MAX_CELLS,
            Some((cycle, hour)),
            part_bbox,
        )?;
        subset_gfs(&mut part, Some(part_bbox))?;
        merge_gfs_grids(&mut grid, part)?;
    }
    subset_gfs(&mut grid, Some(bbox))?;
    let values = sample_terrain(&mut grid, points)?;
    for source in &before {
        source.revalidate()?;
    }
    Ok(values)
}
fn epoch(time: DateTime<Utc>) -> f64 {
    time.timestamp() as f64 + f64::from(time.timestamp_subsec_micros()) / 1e6
}
pub(crate) fn from_epoch(value: f64) -> Result<DateTime<Utc>, String> {
    let seconds = value.floor();
    let micros = ((value - seconds) * 1e6).round_ties_even() as i64;
    DateTime::from_timestamp(
        seconds as i64 + micros / 1_000_000,
        (micros % 1_000_000) as u32 * 1000,
    )
    .ok_or("anchor epoch exceeds calendar".into())
}
fn bracket(time: DateTime<Utc>) -> Result<(DateTime<Utc>, DateTime<Utc>, f32), String> {
    cams::bracket(&time.to_rfc3339())
}

fn expand_steps(result: &mut [f32], points: usize, start: usize, stop: usize) {
    let span = stop - start;
    // Expand backwards so no unprocessed compact point is overwritten.
    for point in (0..points).rev() {
        let base = point * timeline::STEPS * NATIONAL_OUTPUT_FIELDS;
        let dest = base + start * NATIONAL_OUTPUT_FIELDS;
        let source = point * span * NATIONAL_OUTPUT_FIELDS;
        result.copy_within(source..source + span * NATIONAL_OUTPUT_FIELDS, dest);
        result[base..dest].fill(0.0);
        result
            [dest + span * NATIONAL_OUTPUT_FIELDS..base + timeline::STEPS * NATIONAL_OUTPUT_FIELDS]
            .fill(0.0);
    }
}

const FRAME_DECODE_BATCH_MAX: usize = 4;
const DERIVED_CACHE_PROBE_MISS: &str = "__firesky_derived_cache_probe_miss__";

/// Thread-safe handle wrapper around `EcCodes`.
///
/// Desktop Unix builds (macOS Homebrew / Linux system ecCodes) compile ecCodes
/// with `GRIB_PTHREADS=1`, so concurrent file handles decoded on independent
/// `FILE*` streams are thread-safe. Windows (MSVC vcpkg) and mobile static
/// builds compile without pthreads support, so those targets serialize only the
/// C decoder calls while still running file hashing, derivation, and CAMS
/// mapping in parallel.
struct SharedDecoder<'a> {
    codes: &'a EcCodes,
    #[cfg(any(windows, mobile_decoder))]
    lock: std::sync::Mutex<()>,
}

impl<'a> SharedDecoder<'a> {
    fn new(codes: &'a EcCodes) -> Self {
        Self {
            codes,
            #[cfg(any(windows, mobile_decoder))]
            lock: std::sync::Mutex::new(()),
        }
    }

    fn call<T>(&self, f: impl FnOnce(&EcCodes) -> Result<T, String>) -> Result<T, String> {
        #[cfg(any(windows, mobile_decoder))]
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "ecCodes decoder mutex poisoned".to_string())?;
        f(self.codes)
    }
}

/// Cross-pass in-memory cache shared between a regional grid forecast and its
/// follow-up `city_ranking` pass on the same frozen domain/cycle. Reuses
static NEXT_PREPARED_GRID_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Reuses mapped optical profiles, written `profiles_XXX` manifests,
/// prepared atmospheric grids, and native spatial/temporal caches across
/// repeated evaluations sharing the same model domain within one request
/// (e.g., regional grid followed by the 694-city ranking pass).
#[derive(Default)]
pub(crate) struct SharedRegionalCache {
    grid_hash: Option<[u8; 32]>,
    levels: Option<Vec<i32>>,
    optical: BTreeMap<(DateTime<Utc>, Vec<PathBuf>), CachedOpticalProfile>,
    profile_model: Option<Model>,
    profile_cycle: Option<DateTime<Utc>>,
    profile_hours: Vec<u32>,
    profile_manifests: Vec<CachedProfileManifest>,
    prepared: Option<CachedPreparedGrid>,
    native_caches: Option<crate::native::ReusableBatchCaches>,
}

struct CachedPreparedGrid {
    cache_token: u64,
    model: Model,
    cycle: DateTime<Utc>,
    frame_hours: Vec<u32>,
    bbox: Option<[f64; 4]>,
    has_sounding: bool,
    frame_input_identities: Vec<Vec<SourceIdentity>>,
    grid_hash: [u8; 32],
    levels: Vec<i32>,
    geometry: Geometry,
    latitudes: Vec<f32>,
    longitudes: Vec<f32>,
    surface: Vec<f32>,
    proxy_coverage: Vec<f64>,
    boundary_semantics: Option<String>,
    derived_cache_frames: Vec<serde_json::Value>,
    cams_identities: BTreeMap<DateTime<Utc>, Vec<SourceIdentity>>,
    populated_time_indices: BTreeSet<usize>,
    grid: Arc<Vec<[f32; 36]>>,
    aerosol: Arc<Vec<[f32; 11]>>,
}

#[derive(Clone)]
struct CachedOpticalProfile {
    identities: Vec<SourceIdentity>,
    mapped: Arc<Mapped>,
    aerosol_source: String,
}

#[derive(Clone)]
struct CachedProfileManifest {
    hour: u32,
    has_sounding: bool,
    input_identities: Vec<SourceIdentity>,
    manifest: PathBuf,
    manifest_identity: SourceIdentity,
}

fn register_aerosol_source(slot: &mut Option<String>, source: &str) -> Result<(), String> {
    if slot.as_deref().is_some_and(|existing| existing != source) {
        return Err("aerosol catalog mixed CAMS and GEOS-FP sources".into());
    }
    slot.get_or_insert_with(|| source.to_owned());
    Ok(())
}

fn profile_cache_header_matches(
    cache: &SharedRegionalCache,
    grid_hash: [u8; 32],
    levels: &[i32],
    model: Model,
    cycle: DateTime<Utc>,
    frame_hours: &[u32],
) -> bool {
    cache.grid_hash == Some(grid_hash)
        && cache.levels.as_deref() == Some(levels)
        && cache.profile_model == Some(model)
        && cache.profile_cycle == Some(cycle)
        && cache.profile_hours == frame_hours
        && cache.profile_manifests.len() == frame_hours.len()
}

fn profile_manifest_matches(
    cached: &CachedProfileManifest,
    hour: u32,
    want_sounding: bool,
    input_identities: &[SourceIdentity],
) -> bool {
    cached.hour == hour
        && (!want_sounding || cached.has_sounding)
        && cached.input_identities == input_identities
}

fn restore_cached_optical_source(
    catalog_source: &mut Option<String>,
    cached: &CachedOpticalProfile,
) -> Result<(), String> {
    register_aerosol_source(catalog_source, &cached.aerosol_source)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct RegionalRunOptions {
    /// Ranking-only pass: skip writing `cross_section_source.json` and skip
    /// building the discarded base64 map `frames` array while keeping
    /// `forecast.json["results"]` bit-for-bit identical.
    pub ranking_only: bool,
}

fn coordinate_grid_hash(latitudes: &[f32], longitudes: &[f32]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update((latitudes.len() as u64).to_le_bytes());
    for &lat in latitudes {
        hasher.update(lat.to_le_bytes());
    }
    hasher.update((longitudes.len() as u64).to_le_bytes());
    for &lon in longitudes {
        hasher.update(lon.to_le_bytes());
    }
    hasher.finalize().into()
}

struct OpticalCatalog {
    files: BTreeMap<DateTime<Utc>, Vec<PathBuf>>,
    mapped: BTreeMap<DateTime<Utc>, Arc<Mapped>>,
    mapped_identities: BTreeMap<DateTime<Utc>, Vec<SourceIdentity>>,
    aerosol_source: Option<String>,
}
impl OpticalCatalog {
    #[allow(clippy::too_many_arguments)]
    fn preload_parallel(
        &mut self,
        times: &[DateTime<Utc>],
        decoder: &SharedDecoder<'_>,
        lats: &[f64],
        lons: &[f64],
        sources: &mut Vec<Source>,
        cancel: &AtomicBool,
        on_progress: &(dyn Fn(usize, usize) + Sync),
    ) -> Result<(), String> {
        let total = times.len().max(1);
        let mut completed = times
            .iter()
            .filter(|time| self.mapped.contains_key(time))
            .count();
        on_progress(completed, total);
        let missing: Vec<DateTime<Utc>> = times
            .iter()
            .copied()
            .filter(|time| !self.mapped.contains_key(time))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let batch_size = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .clamp(1, FRAME_DECODE_BATCH_MAX);
        for chunk in missing.chunks(batch_size) {
            cancelled(cancel)?;
            let loaded = chunk
                .par_iter()
                .map(|&time| {
                    cancelled(cancel)?;
                    let paths = self
                        .files
                        .get(&time)
                        .ok_or_else(|| format!("missing frozen aerosol bracket at {time}"))?;
                    let mut loaded_sources = Vec::with_capacity(paths.len());
                    for (index, path) in paths.iter().enumerate() {
                        cancelled(cancel)?;
                        loaded_sources.push(Source::capture(
                            path.clone(),
                            format!("cams:{time}:{index}"),
                        )?);
                    }
                    cancelled(cancel)?;
                    let optics = decoder.call(|codes| cams::decode_many(codes, paths))?;
                    if optics.valid_time != time {
                        return Err("aerosol actual valid time differs from stored catalog".into());
                    }
                    cancelled(cancel)?;
                    let mapped = crate::native::cams::map(&optics.grid(), lats, lons)?;
                    if mapped.covered.iter().any(|v| !v) {
                        return Err("aerosol full profile does not cover every model cell".into());
                    }
                    for source in &loaded_sources {
                        source.revalidate()?;
                    }
                    Ok((time, loaded_sources, Arc::new(mapped), optics.source))
                })
                .collect::<Result<Vec<_>, String>>()?;
            for (time, loaded_sources, mapped, opt_source) in loaded {
                register_aerosol_source(&mut self.aerosol_source, &opt_source)?;
                let identities: Vec<SourceIdentity> = loaded_sources
                    .iter()
                    .map(|source| source.identity.clone())
                    .collect();
                sources.extend(loaded_sources);
                self.mapped.insert(time, mapped);
                self.mapped_identities.insert(time, identities);
                completed += 1;
            }
            on_progress(completed.min(total), total);
        }
        Ok(())
    }

    fn load(
        &mut self,
        time: DateTime<Utc>,
        codes: &EcCodes,
        lats: &[f64],
        lons: &[f64],
        sources: &mut Vec<Source>,
    ) -> Result<(), String> {
        if self.mapped.contains_key(&time) {
            return Ok(());
        }
        let paths = self
            .files
            .get(&time)
            .ok_or_else(|| format!("missing frozen aerosol bracket at {time}"))?;
        let mut loaded_sources = Vec::with_capacity(paths.len());
        for (index, path) in paths.iter().enumerate() {
            loaded_sources.push(Source::capture(
                path.clone(),
                format!("cams:{time}:{index}"),
            )?);
        }
        let optics = cams::decode_many(codes, paths)?;
        if optics.valid_time != time {
            return Err("aerosol actual valid time differs from stored catalog".into());
        }
        let mapped = crate::native::cams::map(&optics.grid(), lats, lons)?;
        if mapped.covered.iter().any(|v| !v) {
            return Err("aerosol full profile does not cover every model cell".into());
        }
        for source in &loaded_sources {
            source.revalidate()?;
        }
        // Keep the original order stable so source provenance remains
        // deterministic for ordinary single-area catalogs and wrapped
        // two-area catalogs alike.
        register_aerosol_source(&mut self.aerosol_source, &optics.source)?;
        let identities: Vec<SourceIdentity> = loaded_sources
            .iter()
            .map(|source| source.identity.clone())
            .collect();
        sources.extend(loaded_sources);
        self.mapped.insert(time, Arc::new(mapped));
        self.mapped_identities.insert(time, identities);
        Ok(())
    }
}

pub fn run_to_files(path: &Path, output: &Path) -> Result<PathBuf, String> {
    run(path, output, Output::Assessment)
}

pub fn score_to_files(path: &Path, output: &Path) -> Result<PathBuf, String> {
    run(path, output, Output::Quality)
}

pub fn diagnose_to_files(path: &Path, output: &Path) -> Result<PathBuf, String> {
    run(path, output, Output::Diagnostics)
}
pub fn diagnose_profiles_to_files(path: &Path, output: &Path) -> Result<PathBuf, String> {
    run(path, output, Output::ProfileDiagnostics)
}
pub fn frames_to_files(path: &Path, output: &Path) -> Result<PathBuf, String> {
    run(path, output, Output::Frames)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AssessmentProgress {
    DecodeFrames { completed: usize, total: usize },
    AerosolProfiles { completed: usize, total: usize },
    AlignAnchors,
    Batch(crate::native::BatchProgressUpdate),
}

impl AssessmentProgress {
    fn permille(self) -> u128 {
        match self {
            Self::DecodeFrames { completed, total } => {
                1000 * completed as u128 / total.max(1) as u128
            }
            Self::AerosolProfiles { completed, total } => {
                1000 + 200 * completed as u128 / total.max(1) as u128
            }
            Self::AlignAnchors => 1400,
            Self::Batch(update) => update.permille,
        }
    }
}

/// Cancellable variant for desktop regional runs: the flag is checked
/// between frames, CAMS brackets and inside the native observer batch.
#[allow(dead_code)]
pub(crate) fn frames_to_files_cancellable(
    path: &Path,
    output: &Path,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u128) + Sync),
) -> Result<PathBuf, String> {
    frames_to_files_cancellable_detailed(path, output, cancel, &|update| {
        progress(update.permille())
    })
}

pub(crate) fn frames_to_files_cancellable_detailed(
    path: &Path,
    output: &Path,
    cancel: &AtomicBool,
    progress: &(dyn Fn(AssessmentProgress) + Sync),
) -> Result<PathBuf, String> {
    frames_to_files_cancellable_detailed_with_cache(
        path,
        output,
        cancel,
        RegionalRunOptions::default(),
        None,
        progress,
    )
}

pub(crate) fn frames_to_files_cancellable_detailed_with_cache(
    path: &Path,
    output: &Path,
    cancel: &AtomicBool,
    options: RegionalRunOptions,
    shared_cache: Option<&mut SharedRegionalCache>,
    progress: &(dyn Fn(AssessmentProgress) + Sync),
) -> Result<PathBuf, String> {
    let started = Instant::now();
    let (input, source): (Input, _) = request_file::read(path, 64 * 1024 * 1024)?;
    run_input_detailed(
        path,
        output,
        Output::Frames,
        input,
        source,
        None,
        started,
        cancel,
        options,
        shared_cache,
        progress,
    )
}
pub fn point_to_files(path: &Path, output: &Path) -> Result<PathBuf, String> {
    run(path, output, Output::Point)
}
enum Output {
    Assessment,
    Quality,
    Diagnostics,
    ProfileDiagnostics,
    Frames,
    Point,
    Service,
}

fn run(path: &Path, output: &Path, level: Output) -> Result<PathBuf, String> {
    let started = Instant::now();
    let (input, source): (Input, _) = request_file::read(path, 64 * 1024 * 1024)?;
    run_input(
        path,
        output,
        level,
        input,
        source,
        None,
        started,
        &AtomicBool::new(false),
        &|_: u128| {},
    )
}

pub(crate) fn planned_point_to_files(
    path: &Path,
    output: &Path,
    input: Input,
    source: SourceIdentity,
    plan: serde_json::Value,
    started: Instant,
    progress: &(dyn Fn(u128) + Sync),
) -> Result<PathBuf, String> {
    run_input(
        path,
        output,
        Output::Point,
        input,
        source,
        Some(plan),
        started,
        &AtomicBool::new(false),
        progress,
    )
}

pub(crate) fn planned_service_to_files(
    path: &Path,
    output: &Path,
    input: Input,
    source: SourceIdentity,
    plan: serde_json::Value,
    started: Instant,
    progress: &(dyn Fn(u128) + Sync),
) -> Result<PathBuf, String> {
    run_input(
        path,
        output,
        Output::Service,
        input,
        source,
        Some(plan),
        started,
        &AtomicBool::new(false),
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn prepare_frame(
    decoder: &SharedDecoder<'_>,
    path: &Path,
    extra_paths: &[PathBuf],
    input: &Input,
    hour: u32,
    cycle: DateTime<Utc>,
    cancel: &AtomicBool,
) -> Result<(crate::derived_cache::Data, f64, f64), String> {
    cancelled(cancel)?;
    let start = Instant::now();
    let mut ec_proxy_coverage = None;
    let mut ec_native_grid_shape = None;
    // Wrapped envelopes arrive as one file per longitude segment, ordered
    // exactly like gfs_data::request_bboxes. Decode each file against its own
    // segment: a cache hit may be a broader (even global) grid, and subsetting
    // it with the combined wrapped bbox would duplicate the other segment's
    // cells and fail the overlap check in merge_gfs_grids.
    let segment_bboxes = segment_bboxes(input.bbox);
    let base_bbox = if segment_bboxes.is_empty() {
        input.bbox
    } else {
        Some(segment_bboxes[0])
    };
    let mut decoded = match input.model {
        Model::Gfs => {
            if hour > 384 {
                return Err("GFS forecast hour exceeds 384".into());
            }
            decoder.call(|codes| match base_bbox {
                Some(bbox) => codes.decode_gfs_frame_subset(
                    path,
                    4096,
                    derivation::MAX_CELLS,
                    Some((cycle, hour)),
                    bbox,
                ),
                None => {
                    codes.decode_gfs_frame(path, 4096, derivation::MAX_CELLS, Some((cycle, hour)))
                }
            })?
        }
        Model::EcmwfBasic => {
            let raw = decoder.call(|codes| {
                ecmwf::decode_basic(
                    codes,
                    path,
                    input.bbox,
                    Some(&input.cycle_utc),
                    Some(i64::from(hour)),
                    4096,
                    5_000_000,
                )
            })?;
            ec_native_grid_shape = Some(
                serde_json::from_value(raw.metadata()["native_grid_shape"].clone())
                    .map_err(|e| e.to_string())?,
            );
            let (grid, coverage) = raw.native_grid()?;
            ec_proxy_coverage = Some(coverage);
            grid
        }
    };
    let mut decode_ms = start.elapsed().as_secs_f64() * 1000.0;
    // Wrapped envelopes arrive as one file per longitude segment; decode each
    // against the shared bbox and stitch the rectangular grid before derive.
    for (index, extra) in extra_paths.iter().enumerate() {
        cancelled(cancel)?;
        let part_bbox = segment_bboxes.get(index + 1).copied().or(input.bbox);
        let start = Instant::now();
        let mut part = decoder.call(|codes| match part_bbox {
            Some(bbox) => codes.decode_gfs_frame_subset(
                extra,
                4096,
                derivation::MAX_CELLS,
                Some((cycle, hour)),
                bbox,
            ),
            None => codes.decode_gfs_frame(extra, 4096, derivation::MAX_CELLS, Some((cycle, hour))),
        })?;
        decode_ms += start.elapsed().as_secs_f64() * 1000.0;
        if matches!(input.model, Model::Gfs) {
            subset_gfs(&mut part, part_bbox)?;
        }
        merge_gfs_grids(&mut decoded, part)?;
    }
    cancelled(cancel)?;
    let start = Instant::now();
    if matches!(input.model, Model::Gfs) {
        subset_gfs(&mut decoded, input.bbox)?;
        clamp_gfs_humidity(&mut decoded);
    }
    Geometry::canonicalize(&mut decoded)?;
    let terrain = decoded
        .fields
        .get(&("surface".into(), 0, "orog".into()))
        .ok_or("missing model orography")?;
    if terrain
        .iter()
        .any(|v| !v.is_finite() || !(-500.0..=9000.0).contains(v))
    {
        return Err("invalid model orography".into());
    }
    if matches!(input.model, Model::Gfs) {
        validate_gfs(&decoded, terrain)?;
    }
    let mut average = false;
    let mut instantaneous = true;
    for family in ["high", "middle", "low"] {
        for boundary in ["Bottom", "Top"] {
            let kind = format!("{family}Cloud{boundary}");
            if !decoded
                .fields
                .contains_key(&(kind.clone(), 0, "pres".into()))
            {
                if decoded.fields.contains_key(&(kind, 0, "avg_pres".into())) {
                    average = true;
                }
                instantaneous = false;
            }
        }
    }
    let boundary_semantics = if average {
        "average-envelope-not-instantaneous"
    } else if instantaneous {
        "instantaneous"
    } else {
        "unknown"
    }
    .to_owned();
    let raw = derivation::RawGrid::from_gfs(&decoded)?;
    let rh_reference = match input.model {
        Model::EcmwfBasic => crate::native::cloud::RhReference::MixedOrIce,
        Model::Gfs => crate::native::cloud::RhReference::Water,
    };
    let sounding = crate::sounding::enabled(None, input.include_point_core).then(|| {
        crate::sounding::Arrays::from_grid_with_rh_reference(
            &decoded,
            match input.model {
                Model::Gfs => &gfs::SOUNDING_EXTRA_LEVELS,
                Model::EcmwfBasic => &ecmwf::SOUNDING_EXTRA_LEVELS,
            },
            rh_reference,
        )
    });
    let derived = derivation::derive_with_rh_reference(&raw, rh_reference)?;
    let derive_ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok((
        crate::derived_cache::Data {
            sounding,
            latitudes: decoded.latitudes,
            longitudes: decoded.longitudes,
            surface: terrain.clone(),
            derived,
            boundary_semantics,
            ec_proxy_coverage,
            ec_native_grid_shape,
        },
        decode_ms,
        derive_ms,
    ))
}

/// Bounded main-bundle estimate. Compact regional runs publish only the
/// forecast.json report and never store the per-cell grid/aerosol tensors,
/// so their budget mirrors exactly the arrays written below instead of the
/// full-grid layout used by point/service snapshots.
fn estimate_main_bundle_bytes(
    cells: u128,
    frames: u128,
    observers: u128,
    with_quality: bool,
    with_diagnostics: bool,
    with_profiles: bool,
    compact: bool,
) -> u128 {
    let grid = if compact {
        0
    } else {
        cells * frames * (36 + 11) * 4
    };
    grid + observers
        * (7884 + if with_quality { 3640 } else { 0 } + if with_diagnostics { 160 } else { 0 })
        + if with_profiles {
            observers * 20 * 7 * 4
        } else {
            0
        }
        + cells * 8
        + 65536
}

#[allow(clippy::too_many_arguments)]
fn run_input(
    path: &Path,
    output: &Path,
    level: Output,
    input: Input,
    request_source: SourceIdentity,
    plan: Option<serde_json::Value>,
    started: Instant,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u128) + Sync),
) -> Result<PathBuf, String> {
    run_input_detailed(
        path,
        output,
        level,
        input,
        request_source,
        plan,
        started,
        cancel,
        RegionalRunOptions::default(),
        None,
        &|update| progress(update.permille()),
    )
}

#[allow(clippy::too_many_arguments)]
fn run_input_detailed(
    path: &Path,
    output: &Path,
    level: Output,
    mut input: Input,
    request_source: SourceIdentity,
    plan: Option<serde_json::Value>,
    started: Instant,
    cancel: &AtomicBool,
    options: RegionalRunOptions,
    mut shared_cache: Option<&mut SharedRegionalCache>,
    progress: &(dyn Fn(AssessmentProgress) + Sync),
) -> Result<PathBuf, String> {
    cancelled(cancel)?;
    let with_quality = !matches!(level, Output::Assessment);
    let with_diagnostics = matches!(
        level,
        Output::Diagnostics
            | Output::ProfileDiagnostics
            | Output::Frames
            | Output::Point
            | Output::Service
    );
    let with_profiles = matches!(
        level,
        Output::ProfileDiagnostics | Output::Frames | Output::Point | Output::Service
    );
    let with_frames = matches!(level, Output::Frames | Output::Point | Output::Service);
    let with_point = matches!(level, Output::Point | Output::Service);
    let with_service = matches!(level, Output::Service);
    if input.compact_results && !with_frames {
        return Err("compact results require frame output".into());
    }
    if input.compact_results && (with_point || with_service) {
        return Err("compact results are a regional grid product".into());
    }
    // Compact regional runs skip the per-point diagnostics extras, but the
    // frozen cross-section source stays: the desktop inspector reads it back
    // through profile_query, and its per-step profile rows carry the real
    // geometry confidence. The heavy profile grids live in independently
    // bounded children, so the compact main bundle stays small.
    let with_diagnostics = with_diagnostics && !input.compact_results;
    let with_profile_bundles = with_profiles || with_frames;
    if with_service && (!matches!(input.model, Model::EcmwfBasic) || plan.is_none()) {
        return Err("EC service requires independent EC input planning".into());
    }
    if with_point {
        if input.points.len() != 1 {
            return Err("stored point forecast requires exactly one named observer".into());
        }
        input.include_point_core = true;
    }
    let want_sounding = crate::sounding::enabled(None, input.include_point_core);
    if input.points.is_empty()
        || input.points.len() > timeline::MAX_POINTS
        || input.frames.is_empty()
        || input.frames.len() > 64
        || input.cams.is_empty()
        || input.cams.len() > 256
        || !input.radius_km.is_finite()
        || input.radius_km <= 0.0
        || input.radius_km > 20000.0
        || input.frames.windows(2).any(|p| p[0].hour >= p[1].hour)
    {
        return Err(
            "invalid assessment points, frames, aerosol catalog, radius or ordering".into(),
        );
    }
    if with_frames
        && (input.include_point_core && input.points.len() != 1
            || input.points.iter().any(|p| {
                p.name
                    .as_ref()
                    .is_none_or(|n| n.is_empty() || n.len() > 256)
            })
            || input
                .point_spacing_deg
                .is_some_and(|v| !v.is_finite() || v <= 0.0))
    {
        return Err(
            "frame output requires named observers, valid spacing and at most one point core"
                .into(),
        );
    }
    let cycle = ecmwf::expected_cycle(&input.cycle_utc)?;
    if input.bbox.is_some_and(|b| {
        b.iter().any(|v| !v.is_finite())
            || !(-180.0..=180.0).contains(&b[0])
            || !(-180.0..=180.0).contains(&b[1])
            || !(-90.0..=90.0).contains(&b[2])
            || !(-90.0..=90.0).contains(&b[3])
            || b[2] < b[3]
    }) {
        return Err("invalid assessment bbox [west,east,north,south]".into());
    }
    let date = parse_date(&input.date)?;
    let rising = matches!(input.phenomenon, Phenomenon::Dawn);
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let mut catalog = OpticalCatalog {
        files: BTreeMap::new(),
        mapped: BTreeMap::new(),
        mapped_identities: BTreeMap::new(),
        aerosol_source: None,
    };
    for file in &input.cams {
        let time = parse_utc(&file.valid_time)?;
        if time.minute() != 0
            || time.second() != 0
            || time.timestamp_subsec_micros() != 0
            || time.hour() % 3 != 0
            || catalog
                .files
                .insert(
                    time,
                    if file.paths.is_empty() {
                        vec![resolve(base, &file.path)]
                    } else {
                        let mut paths = Vec::with_capacity(file.paths.len() + 1);
                        paths.push(resolve(base, &file.path));
                        for path in &file.paths {
                            let path = resolve(base, path);
                            if !paths.contains(&path) {
                                paths.push(path);
                            }
                        }
                        paths
                    },
                )
                .is_some()
        {
            return Err(
                "aerosol frozen catalog requires unique exact three-hour valid times".into(),
            );
        }
    }
    let frame_hours: Vec<_> = input.frames.iter().map(|frame| frame.hour).collect();
    let hours: Vec<_> = frame_hours.iter().map(|hour| f64::from(*hour)).collect();
    let mut sources = Vec::new();
    let codes = EcCodes::load()?;
    let mut geometry: Option<Geometry> = None;
    let mut latitudes = Vec::new();
    let mut longitudes = Vec::new();
    let mut surface = Vec::new();
    let mut levels = Vec::new();
    let mut grid = Vec::new();
    let mut profiles = Vec::new();
    let mut profile_sources = Vec::new();
    let mut current_profile_manifests = Vec::with_capacity(input.frames.len());
    let mut frame_input_identities = Vec::with_capacity(input.frames.len());
    let mut grid_hash: Option<[u8; 32]> = None;
    let mut reusing_profile_manifests = false;
    let mut boundary_semantics = "unknown".to_owned();
    let mut proxy_coverage = Vec::new();
    let mut decode_ms = 0.0;
    let mut derive_ms = 0.0;
    let mut profile_write_ms = 0.0;
    let mut ec_source_metadata = Vec::new();
    let mut derived_cache =
        crate::derived_cache::Session::new(input.derived_cache.clone(), base, &codes)?;
    let mut writer = BundleWriter::create(
        output,
        if with_service {
            "ecmwf-service-forecast-v1"
        } else if with_point {
            "point-forecast-v1"
        } else if with_frames {
            "regional-frames-v1"
        } else if with_profiles {
            "regional-profile-diagnostics-v1"
        } else if with_diagnostics {
            "regional-diagnostics-v1"
        } else if with_quality {
            "regional-quality-v1"
        } else {
            "regional-assessment-v1"
        },
        request_source.clone(),
        json!({}),
    )?;
    let mut children = Children {
        root: Some(output.to_owned()),
        owned: Vec::new(),
        retained: false,
    };
    let planning_artifact = plan
        .as_ref()
        .map(|plan| {
            writer.json_artifact("input_plan", plan).map(|identity| {
                json!({
                    "file":"input_plan.json","identity":identity,"contract":plan["contract"]
                })
            })
        })
        .transpose()?;
    let decoder = SharedDecoder::new(&codes);
    let iso_cycle = crate::time_contract::iso(cycle);
    let frame_batch_size = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, FRAME_DECODE_BATCH_MAX);
    let total_frames = input.frames.len();
    type PreparedGridReuse = (
        u64,
        BTreeMap<DateTime<Utc>, Vec<SourceIdentity>>,
        BTreeSet<usize>,
        Arc<Vec<[f32; 36]>>,
        Arc<Vec<[f32; 11]>>,
    );
    let mut prepared_reuse: Option<PreparedGridReuse> = None;
    if options.ranking_only && !with_service {
        if let Some(cache) = shared_cache.as_deref() {
            if let Some(cached) = cache.prepared.as_ref().filter(|p| {
                p.model == input.model
                    && p.cycle == cycle
                    && p.frame_hours == frame_hours
                    && p.bbox == input.bbox
                    && (!want_sounding || p.has_sounding)
                    && p.frame_input_identities.len() == total_frames
                    && (!with_profiles || p.boundary_semantics.is_some())
            }) {
                cancelled(cancel)?;
                progress(AssessmentProgress::DecodeFrames {
                    completed: 0,
                    total: total_frames,
                });
                let captured = input
                    .frames
                    .par_iter()
                    .map(|frame| {
                        cancelled(cancel)?;
                        let phase = Instant::now();
                        let source = Source::capture(
                            resolve(base, &frame.path),
                            format!("model:f{:03}", frame.hour),
                        )?;
                        let mut extra_sources = Vec::with_capacity(frame.paths.len());
                        for (part_index, extra) in frame.paths.iter().enumerate() {
                            cancelled(cancel)?;
                            extra_sources.push(Source::capture(
                                resolve(base, extra),
                                format!("model:f{:03}:part{}", frame.hour, part_index + 1),
                            )?);
                        }
                        Ok((
                            source,
                            extra_sources,
                            phase.elapsed().as_secs_f64() * 1000.0,
                        ))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                cancelled(cancel)?;
                let mut captured_identities = Vec::with_capacity(total_frames);
                for (source, extra_sources, _) in &captured {
                    let ids: Vec<_> = std::iter::once(source.identity.clone())
                        .chain(extra_sources.iter().map(|extra| extra.identity.clone()))
                        .collect();
                    captured_identities.push(ids);
                }
                let manifests_valid = if with_profile_bundles {
                    profile_cache_header_matches(
                        cache,
                        cached.grid_hash,
                        &cached.levels,
                        input.model,
                        cycle,
                        &frame_hours,
                    ) && input
                        .frames
                        .iter()
                        .zip(&captured_identities)
                        .enumerate()
                        .all(|(idx, (frame, ids))| {
                            cache.profile_manifests.get(idx).is_some_and(|manifest| {
                                profile_manifest_matches(manifest, frame.hour, want_sounding, ids)
                                    && manifest.manifest.is_file()
                            })
                        })
                } else {
                    true
                };
                if captured_identities == cached.frame_input_identities && manifests_valid {
                    let observers_u128 = input.points.len() as u128;
                    let cells_u128 = cached.latitudes.len() as u128;
                    let main_bytes = estimate_main_bundle_bytes(
                        cells_u128,
                        total_frames as u128,
                        observers_u128,
                        with_quality,
                        with_diagnostics,
                        with_profiles,
                        input.compact_results,
                    );
                    if main_bytes > u128::from(MAX_BUNDLE_BYTES) {
                        return Err("assessment main bundle exceeds bounded output size".into());
                    }
                    for (idx, (source, extra_sources, capture_ms)) in
                        captured.into_iter().enumerate()
                    {
                        decode_ms += capture_ms;
                        if with_profile_bundles {
                            let phase = Instant::now();
                            source.revalidate()?;
                            for extra in &extra_sources {
                                extra.revalidate()?;
                            }
                            let manifest_entry = &cache.profile_manifests[idx];
                            if with_profiles {
                                profile_sources.push(ProfileTensor::open(
                                    &manifest_entry.manifest,
                                    manifest_entry.manifest_identity.clone(),
                                    cached.latitudes.len(),
                                    cached.levels.len(),
                                )?);
                            }
                            let manifest_ref = manifest_entry
                                .manifest
                                .strip_prefix(output)
                                .map(|rel| rel.to_string_lossy().into_owned())
                                .unwrap_or_else(|_| manifest_entry.manifest.display().to_string());
                            profiles.push(json!({
                                "manifest": manifest_ref,
                                "identity": manifest_entry.manifest_identity,
                            }));
                            current_profile_manifests.push(manifest_entry.clone());
                            profile_write_ms += phase.elapsed().as_secs_f64() * 1000.0;
                        }
                        sources.push(source);
                        sources.extend(extra_sources);
                    }
                    geometry = Some(cached.geometry.clone());
                    latitudes = cached.latitudes.clone();
                    longitudes = cached.longitudes.clone();
                    surface = cached.surface.clone();
                    levels = cached.levels.clone();
                    grid_hash = Some(cached.grid_hash);
                    proxy_coverage = cached.proxy_coverage.clone();
                    if with_profiles {
                        boundary_semantics = cached
                            .boundary_semantics
                            .clone()
                            .expect("prepared cache boundary_semantics checked above");
                    }
                    derived_cache.frames = cached.derived_cache_frames.clone();
                    frame_input_identities = captured_identities;
                    prepared_reuse = Some((
                        cached.cache_token,
                        cached.cams_identities.clone(),
                        cached.populated_time_indices.clone(),
                        Arc::clone(&cached.grid),
                        Arc::clone(&cached.aerosol),
                    ));
                    progress(AssessmentProgress::DecodeFrames {
                        completed: total_frames,
                        total: total_frames,
                    });
                }
            }
        }
    }
    if prepared_reuse.is_none() {
        if let Some(cache) = shared_cache.as_deref_mut() {
            cache.prepared = None;
            cache.native_caches = None;
        }
        for chunk_start in (0..total_frames).step_by(frame_batch_size) {
            cancelled(cancel)?;
            let chunk_end = (chunk_start + frame_batch_size).min(total_frames);
            let chunk = &input.frames[chunk_start..chunk_end];
            progress(AssessmentProgress::DecodeFrames {
                completed: chunk_start,
                total: total_frames,
            });
            let captured = chunk
                .par_iter()
                .map(|frame| {
                    cancelled(cancel)?;
                    let phase = Instant::now();
                    let source = Source::capture(
                        resolve(base, &frame.path),
                        format!("model:f{:03}", frame.hour),
                    )?;
                    let mut extra_sources = Vec::with_capacity(frame.paths.len());
                    for (part_index, extra) in frame.paths.iter().enumerate() {
                        cancelled(cancel)?;
                        extra_sources.push(Source::capture(
                            resolve(base, extra),
                            format!("model:f{:03}:part{}", frame.hour, part_index + 1),
                        )?);
                    }
                    Ok((
                        source,
                        extra_sources,
                        phase.elapsed().as_secs_f64() * 1000.0,
                    ))
                })
                .collect::<Result<Vec<_>, String>>()?;
            cancelled(cancel)?;
            let mut prepared: Vec<Option<(crate::derived_cache::Data, f64, f64, bool)>> =
                (0..chunk.len()).map(|_| None).collect();
            let mut missed_offsets = Vec::new();
            if input.derived_cache.is_some() {
                for (offset, (frame, (source, extra_sources, _))) in
                    chunk.iter().zip(&captured).enumerate()
                {
                    cancelled(cancel)?;
                    // Multi-segment wrapped frames combine multiple GRIB files;
                    // bypass the single-file derived cache key to prevent stale hits.
                    if !extra_sources.is_empty() {
                        missed_offsets.push(offset);
                        continue;
                    }
                    match derived_cache.frame_cancellable_with_sounding(
                        &source.path,
                        &source.identity,
                        input.model,
                        &iso_cycle,
                        frame.hour,
                        input.bbox,
                        Some(cancel),
                        want_sounding,
                        || Err(DERIVED_CACHE_PROBE_MISS.into()),
                    ) {
                        Ok(data) => prepared[offset] = Some((data, 0.0, 0.0, true)),
                        Err(error) if error == DERIVED_CACHE_PROBE_MISS => {
                            missed_offsets.push(offset)
                        }
                        Err(error) => return Err(error),
                    }
                }
            } else {
                missed_offsets.extend(0..chunk.len());
            }
            if !missed_offsets.is_empty() {
                cancelled(cancel)?;
                let decoded_misses = if missed_offsets.len() == 1 {
                    let offset = missed_offsets[0];
                    let frame = &chunk[offset];
                    let (source, extra_sources, _) = &captured[offset];
                    let extra_paths: Vec<PathBuf> =
                        extra_sources.iter().map(|s| s.path.clone()).collect();
                    let (data, frame_decode_ms, frame_derive_ms) = prepare_frame(
                        &decoder,
                        &source.path,
                        &extra_paths,
                        &input,
                        frame.hour,
                        cycle,
                        cancel,
                    )?;
                    vec![(offset, data, frame_decode_ms, frame_derive_ms)]
                } else {
                    missed_offsets
                        .par_iter()
                        .map(|&offset| {
                            cancelled(cancel)?;
                            let frame = &chunk[offset];
                            let (source, extra_sources, _) = &captured[offset];
                            let extra_paths: Vec<PathBuf> =
                                extra_sources.iter().map(|s| s.path.clone()).collect();
                            let (data, frame_decode_ms, frame_derive_ms) = prepare_frame(
                                &decoder,
                                &source.path,
                                &extra_paths,
                                &input,
                                frame.hour,
                                cycle,
                                cancel,
                            )?;
                            Ok((offset, data, frame_decode_ms, frame_derive_ms))
                        })
                        .collect::<Result<Vec<_>, String>>()?
                };
                for (offset, data, frame_decode_ms, frame_derive_ms) in decoded_misses {
                    prepared[offset] = Some((data, frame_decode_ms, frame_derive_ms, false));
                }
            }
            for (offset, ((frame, (source, extra_sources, capture_ms)), entry)) in chunk
                .iter()
                .zip(captured.into_iter())
                .zip(prepared.into_iter())
                .enumerate()
            {
                cancelled(cancel)?;
                let index = chunk_start + offset;
                let (data, frame_decode_ms, frame_derive_ms, was_hit) =
                    entry.ok_or("missing prepared model frame")?;
                decode_ms += capture_ms + frame_decode_ms;
                derive_ms += frame_derive_ms;
                let data = if was_hit || !extra_sources.is_empty() {
                    data
                } else {
                    derived_cache.frame_cancellable_with_sounding(
                        &source.path,
                        &source.identity,
                        input.model,
                        &iso_cycle,
                        frame.hour,
                        input.bbox,
                        Some(cancel),
                        want_sounding,
                        || Ok(data),
                    )?
                };
                let mut coordinates = gfs::GfsGrid {
                    latitudes: data.latitudes.clone(),
                    longitudes: data.longitudes.clone(),
                    fields: Default::default(),
                };
                let geom = Geometry::canonicalize(&mut coordinates)?;
                if let Some(coverage) = data.ec_proxy_coverage {
                    proxy_coverage.push(coverage);
                }
                if with_service {
                    let layer_cloud_cover_available =
                        data.derived.profiles.first().is_some_and(|p| {
                            p[7].is_finite() && p[15].is_finite() && p[16].is_finite()
                        });
                    ec_source_metadata.push(json!({
                    "file":source.path.canonicalize().map_err(|e|e.to_string())?,
                    "valid_time_utc":(cycle+chrono::Duration::hours(i64::from(frame.hour))).to_rfc3339_opts(chrono::SecondsFormat::Secs,true),
                    "forecast_hour":frame.hour,"native_grid_shape":data.ec_native_grid_shape,
                    "selected_cell_count":data.latitudes.len(),"grid_spacing_deg":f64::from(geom.spacing),
                    "surface_geopotential_units":"m2 s-2","terrain_units":"m","tcc_units":"%",
                    "layer_cloud_cover_available":layer_cloud_cover_available,
                    "model_level_cloud_fields":"unavailable_in_public_basic_contract",
                }));
                }
                let terrain = &data.surface;
                if index == 0 {
                    geometry = Some(geom);
                    latitudes = data.latitudes.clone();
                    longitudes = data.longitudes.clone();
                    surface = terrain.clone();
                    let cells = latitudes.len() as u128;
                    let observers = input.points.len() as u128;
                    // Profiles live in independently bounded children; no temporal
                    // chunk is dropped merely to fit the main tensor-bundle limit.
                    let main_bytes = estimate_main_bundle_bytes(
                        cells,
                        input.frames.len() as u128,
                        observers,
                        with_quality,
                        with_diagnostics,
                        with_profiles,
                        input.compact_results,
                    );
                    if main_bytes > u128::from(MAX_BUNDLE_BYTES) {
                        return Err("assessment main bundle exceeds bounded output size".into());
                    }
                } else if latitudes.len() != data.latitudes.len()
                    || longitudes.len() != data.longitudes.len()
                    || latitudes
                        .iter()
                        .zip(&data.latitudes)
                        .chain(longitudes.iter().zip(&data.longitudes))
                        .any(|(a, b)| {
                            (a - b).abs()
                                > if matches!(input.model, Model::EcmwfBasic) {
                                    1e-6
                                } else {
                                    0.0
                                }
                        })
                    || surface.iter().zip(terrain).any(|(a, b)| {
                        (a - b).abs()
                            > if matches!(input.model, Model::EcmwfBasic) {
                                2.0
                            } else {
                                1e-4
                            }
                    })
                {
                    return Err(
                        "model frames do not share coordinates and surface orography".into(),
                    );
                }
                if index == 0 && with_profiles {
                    boundary_semantics = data.boundary_semantics;
                }
                let derived = data.derived;
                if index == 0 {
                    levels = derived.levels.clone();
                    let computed_hash = coordinate_grid_hash(&latitudes, &longitudes);
                    grid_hash = Some(computed_hash);
                    if options.ranking_only {
                        if let Some(cache) = shared_cache.as_deref() {
                            reusing_profile_manifests = profile_cache_header_matches(
                                cache,
                                computed_hash,
                                &levels,
                                input.model,
                                cycle,
                                &frame_hours,
                            );
                        }
                    }
                } else if levels != derived.levels {
                    return Err("model frames do not share pressure levels".into());
                }
                let input_identities: Vec<_> = std::iter::once(source.identity.clone())
                    .chain(extra_sources.iter().map(|extra| extra.identity.clone()))
                    .collect();
                if with_profile_bundles {
                    let phase = Instant::now();
                    let cached_profile = reusing_profile_manifests
                        .then(|| {
                            shared_cache
                                .as_deref()
                                .expect("reusing_profile_manifests requires shared_cache")
                                .profile_manifests
                                .get(index)
                        })
                        .flatten()
                        .filter(|cached| {
                            profile_manifest_matches(
                                cached,
                                frame.hour,
                                want_sounding,
                                &input_identities,
                            ) && cached.manifest.is_file()
                        });
                    if let Some(cached) = cached_profile {
                        source.revalidate()?;
                        for extra in &extra_sources {
                            extra.revalidate()?;
                        }
                        if with_profiles {
                            profile_sources.push(ProfileTensor::open(
                                &cached.manifest,
                                cached.manifest_identity.clone(),
                                latitudes.len(),
                                levels.len(),
                            )?);
                        }
                        let manifest_ref = cached
                            .manifest
                            .strip_prefix(output)
                            .map(|rel| rel.to_string_lossy().into_owned())
                            .unwrap_or_else(|_| cached.manifest.display().to_string());
                        profiles.push(
                            json!({"manifest": manifest_ref, "identity": cached.manifest_identity}),
                        );
                        current_profile_manifests.push(cached.clone());
                    } else {
                        let child = output.join(format!("profiles_{index:03}"));
                        let mut profile = BundleWriter::create(
                            &child,
                            "regional-profiles-v2",
                            source.identity.clone(),
                            json!({"frame_index":index,"hour":frame.hour,"pressure_levels":levels,"profile_fields":24}),
                        )?;
                        profile.f32(
                            "profiles",
                            &[latitudes.len() as u64, levels.len() as u64, 24],
                            derived.profiles.iter().flatten().copied(),
                        )?;
                        profile.f32(
                            "families",
                            &[latitudes.len() as u64, levels.len() as u64],
                            derived.families.iter().map(|&f| f32::from(f)),
                        )?;
                        if want_sounding {
                            if let Some(sounding) = &data.sounding {
                                sounding.write(&mut profile, latitudes.len())?;
                            }
                        }
                        source.revalidate()?;
                        for extra in &extra_sources {
                            extra.revalidate()?;
                        }
                        let manifest = profile.commit(&source.path)?;
                        children.owned.push(child);
                        let identity = source_identity(&manifest)?;
                        if with_profiles {
                            profile_sources.push(ProfileTensor::open(
                                &manifest,
                                identity.clone(),
                                latitudes.len(),
                                levels.len(),
                            )?);
                        }
                        if shared_cache.is_some() {
                            current_profile_manifests.push(CachedProfileManifest {
                                hour: frame.hour,
                                has_sounding: want_sounding && data.sounding.is_some(),
                                input_identities: input_identities.clone(),
                                manifest,
                                manifest_identity: identity.clone(),
                            });
                        }
                        profiles.push(
                        json!({"manifest":format!("profiles_{index:03}/manifest.json"),"identity":identity}),
                    );
                    }
                    profile_write_ms += phase.elapsed().as_secs_f64() * 1000.0;
                }
                if shared_cache.is_some() {
                    frame_input_identities.push(input_identities);
                }
                grid.extend(derived.columns);
                sources.push(source);
                sources.extend(extra_sources);
                progress(AssessmentProgress::DecodeFrames {
                    completed: index + 1,
                    total: total_frames,
                });
            }
        }
    }
    if let (Some(cache), Some(computed_hash)) = (shared_cache.as_deref_mut(), grid_hash) {
        if current_profile_manifests.len() == total_frames {
            if cache.grid_hash != Some(computed_hash) {
                cache.optical.clear();
            }
            cache.grid_hash = Some(computed_hash);
            cache.levels = Some(levels.clone());
            cache.profile_model = Some(input.model);
            cache.profile_cycle = Some(cycle);
            cache.profile_hours = frame_hours.clone();
            cache.profile_manifests = current_profile_manifests;
        }
    }
    derived_cache
        .frames
        .sort_by_key(|frame| frame["hour"].as_u64().unwrap_or(u64::MAX));
    let geom = geometry.unwrap();
    let cells = latitudes.len();
    let points = input
        .points
        .iter()
        .map(|p| {
            if !p.lat.is_finite() || !p.lon.is_finite() || !geom.inside(p.lat, p.lon) {
                return Err("observer is outside the prepared model profile domain".to_string());
            }
            let elevation_m =
                match (p.elevation_source, p.elevation_m) {
                    (Elevation::Observer, Some(v)) => v,
                    (Elevation::ModelGrid, None) => geom.terrain(&surface, p.lat, p.lon),
                    _ => return Err(
                        "observer elevation must be explicit; model-grid elevation must be derived"
                            .into(),
                    ),
                };
            if p.timezone_name.len() > 128 {
                return Err("timezone name exceeds limit".into());
            }
            Ok(timeline::Point {
                lat: p.lat,
                lon: p.lon,
                elevation_m,
                timezone: p
                    .timezone_name
                    .parse()
                    .map_err(|_| "unknown observer timezone")?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut solar = timeline::prepare(
        &points,
        date,
        rising,
        Some(timeline::ModelTimes {
            cycle_epoch: epoch(cycle),
            hours: &hours,
        }),
    )
    .map_err(|e| e.to_string())?;
    let model_ms = started.elapsed().as_secs_f64() * 1000.0;
    let samples = solar.samples.as_mut().unwrap();
    let mut time_indices = BTreeSet::new();
    let mut step_start = timeline::STEPS;
    let mut step_stop = 0;
    for row in samples.iter() {
        for (step, sample) in row.as_chunks::<9>().0.iter().enumerate() {
            if sample[6] >= 0.5 {
                time_indices.insert(sample[2] as usize);
                time_indices.insert(sample[3] as usize);
                step_start = step_start.min(step);
                step_stop = step_stop.max(step + 1);
            }
        }
    }
    if step_stop == 0 {
        return Err("assessment requires at least one valid solar sample".into());
    }
    let lats: Vec<_> = latitudes.iter().copied().map(f64::from).collect();
    let lons: Vec<_> = longitudes.iter().copied().map(f64::from).collect();
    let mut aerosol = if prepared_reuse.is_none() {
        for row in &mut grid {
            row[25] = 0.0;
            row[26] = f32::NAN;
        }
        vec![[0.0; 11]; input.frames.len() * cells]
    } else {
        Vec::new()
    };
    let mut required_cams_times = Vec::new();
    let mut seen_cams_times = BTreeSet::new();
    for &index in &time_indices {
        let target = cycle
            .checked_add_signed(Duration::hours(i64::from(input.frames[index].hour)))
            .ok_or("forecast time overflow")?;
        let (left, right, _) = bracket(target)?;
        if seen_cams_times.insert(left) {
            required_cams_times.push(left);
        }
        if seen_cams_times.insert(right) {
            required_cams_times.push(right);
        }
    }
    for row in &solar.rows {
        let target = from_epoch(row.anchor)?;
        let (left, right, _) = bracket(target)?;
        if seen_cams_times.insert(left) {
            required_cams_times.push(left);
        }
        if seen_cams_times.insert(right) {
            required_cams_times.push(right);
        }
    }
    if let (Some(cache), Some(computed_hash)) = (shared_cache.as_deref(), grid_hash) {
        if cache.grid_hash == Some(computed_hash) {
            for &time in &required_cams_times {
                if catalog.mapped.contains_key(&time) {
                    continue;
                }
                let Some(paths) = catalog.files.get(&time) else {
                    continue;
                };
                let Some(cached) = cache.optical.get(&(time, paths.clone())) else {
                    continue;
                };
                let mut captured = Vec::with_capacity(paths.len());
                let mut matched = cached.identities.len() == paths.len();
                if matched {
                    for (index, path) in paths.iter().enumerate() {
                        let source = Source::capture(path.clone(), format!("cams:{time}:{index}"))?;
                        if source.identity != cached.identities[index] {
                            matched = false;
                            break;
                        }
                        captured.push(source);
                    }
                }
                if matched {
                    restore_cached_optical_source(&mut catalog.aerosol_source, cached)?;
                    sources.extend(captured);
                    catalog.mapped.insert(time, Arc::clone(&cached.mapped));
                    catalog
                        .mapped_identities
                        .insert(time, cached.identities.clone());
                }
            }
        }
    }
    catalog.preload_parallel(
        &required_cams_times,
        &decoder,
        &lats,
        &lons,
        &mut sources,
        cancel,
        &|completed, total| {
            progress(AssessmentProgress::AerosolProfiles { completed, total });
        },
    )?;
    if let (Some(cache), Some(computed_hash)) = (shared_cache.as_deref_mut(), grid_hash) {
        if cache.grid_hash != Some(computed_hash) {
            cache.optical.clear();
            cache.profile_manifests.clear();
            cache.profile_model = None;
            cache.profile_cycle = None;
            cache.profile_hours.clear();
            cache.levels = Some(levels.clone());
            cache.grid_hash = Some(computed_hash);
        }
        if let Some(aerosol_source) = &catalog.aerosol_source {
            for (&time, mapped) in &catalog.mapped {
                if let (Some(paths), Some(identities)) = (
                    catalog.files.get(&time),
                    catalog.mapped_identities.get(&time),
                ) {
                    cache.optical.insert(
                        (time, paths.clone()),
                        CachedOpticalProfile {
                            identities: identities.clone(),
                            mapped: Arc::clone(mapped),
                            aerosol_source: aerosol_source.clone(),
                        },
                    );
                }
            }
        } else if !catalog.mapped.is_empty() {
            return Err("cached aerosol profiles are missing source provenance".into());
        }
    }
    let (grid, aerosol, grid_token) = if let Some((
        cached_token,
        cached_cams_ids,
        cached_pop_times,
        mut grid_arc,
        mut aerosol_arc,
    )) = prepared_reuse
    {
        let mut all_matched = time_indices.is_subset(&cached_pop_times);
        if all_matched {
            for &index in &time_indices {
                let target = cycle
                    .checked_add_signed(Duration::hours(i64::from(input.frames[index].hour)))
                    .ok_or("forecast time overflow")?;
                let (left, right, _) = bracket(target)?;
                if catalog.mapped_identities.get(&left) != cached_cams_ids.get(&left)
                    || catalog.mapped_identities.get(&right) != cached_cams_ids.get(&right)
                {
                    all_matched = false;
                    break;
                }
            }
        }
        if all_matched {
            (grid_arc, aerosol_arc, cached_token)
        } else {
            if let Some(cache) = shared_cache.as_deref_mut() {
                cache.prepared = None;
                cache.native_caches = None;
            }
            let grid_mut = Arc::make_mut(&mut grid_arc);
            let aerosol_mut = Arc::make_mut(&mut aerosol_arc);
            for &index in &time_indices {
                cancelled(cancel)?;
                let target = cycle
                    .checked_add_signed(Duration::hours(i64::from(input.frames[index].hour)))
                    .ok_or("forecast time overflow")?;
                let (left, right, w) = bracket(target)?;
                if cached_pop_times.contains(&index)
                    && catalog.mapped_identities.get(&left) == cached_cams_ids.get(&left)
                    && catalog.mapped_identities.get(&right) == cached_cams_ids.get(&right)
                {
                    continue;
                }
                catalog.load(left, &codes, &lats, &lons, &mut sources)?;
                catalog.load(right, &codes, &lats, &lons, &mut sources)?;
                let a = &catalog.mapped[&left];
                let b = &catalog.mapped[&right];
                for cell in 0..cells {
                    grid_mut[index * cells + cell][25] =
                        a.aod[cell] + (b.aod[cell] - a.aod[cell]) * w;
                    for (level, value) in aerosol_mut[index * cells + cell].iter_mut().enumerate() {
                        *value = a.profiles[cell][level]
                            + (b.profiles[cell][level] - a.profiles[cell][level]) * w;
                    }
                }
            }
            let fresh_token = NEXT_PREPARED_GRID_TOKEN.fetch_add(1, Ordering::Relaxed);
            (grid_arc, aerosol_arc, fresh_token)
        }
    } else {
        for &index in &time_indices {
            cancelled(cancel)?;
            let target = cycle
                .checked_add_signed(Duration::hours(i64::from(input.frames[index].hour)))
                .ok_or("forecast time overflow")?;
            let (left, right, w) = bracket(target)?;
            catalog.load(left, &codes, &lats, &lons, &mut sources)?;
            catalog.load(right, &codes, &lats, &lons, &mut sources)?;
            let a = &catalog.mapped[&left];
            let b = &catalog.mapped[&right];
            for cell in 0..cells {
                grid[index * cells + cell][25] = a.aod[cell] + (b.aod[cell] - a.aod[cell]) * w;
                for (level, value) in aerosol[index * cells + cell].iter_mut().enumerate() {
                    *value = a.profiles[cell][level]
                        + (b.profiles[cell][level] - a.profiles[cell][level]) * w;
                }
            }
        }
        let grid_arc = Arc::new(grid);
        let aerosol_arc = Arc::new(aerosol);
        let fresh_token = NEXT_PREPARED_GRID_TOKEN.fetch_add(1, Ordering::Relaxed);
        if let (Some(cache), Some(computed_hash)) = (shared_cache.as_deref_mut(), grid_hash) {
            if frame_input_identities.len() == total_frames {
                cache.prepared = Some(CachedPreparedGrid {
                    cache_token: fresh_token,
                    model: input.model,
                    cycle,
                    frame_hours: frame_hours.clone(),
                    bbox: input.bbox,
                    has_sounding: want_sounding,
                    frame_input_identities,
                    grid_hash: computed_hash,
                    levels: levels.clone(),
                    geometry: geom.clone(),
                    latitudes: latitudes.clone(),
                    longitudes: longitudes.clone(),
                    surface: surface.clone(),
                    proxy_coverage: proxy_coverage.clone(),
                    boundary_semantics: with_profiles.then(|| boundary_semantics.clone()),
                    derived_cache_frames: derived_cache.frames.clone(),
                    cams_identities: catalog.mapped_identities.clone(),
                    populated_time_indices: time_indices,
                    grid: Arc::clone(&grid_arc),
                    aerosol: Arc::clone(&aerosol_arc),
                });
            }
        }
        (grid_arc, aerosol_arc, fresh_token)
    };
    let mut anchor_brackets = Vec::with_capacity(points.len());
    progress(AssessmentProgress::AlignAnchors);
    for (row, sample_row) in solar.rows.iter().zip(samples.iter_mut()) {
        cancelled(cancel)?;
        let target = from_epoch(row.anchor)?;
        let (left, right, _) = bracket(target)?;
        catalog.load(left, &codes, &lats, &lons, &mut sources)?;
        catalog.load(right, &codes, &lats, &lons, &mut sources)?;
        let w = if left == right {
            0.0
        } else {
            target
                .signed_duration_since(left)
                .num_microseconds()
                .unwrap() as f64
                / 10_800_000_000.0
        };
        anchor_brackets.push([epoch(left), epoch(right), w]);
        let (corners, weights) = geom.stencil(row.observer);
        for sample in sample_row
            .as_chunks_mut::<9>()
            .0
            .iter_mut()
            .filter(|s| s[6] >= 0.5)
        {
            let left = sample[2] as usize;
            let right = sample[3] as usize;
            let w = sample[4];
            let values = corners.map(|c| {
                let a = grid[left * cells + c][25];
                a + (grid[right * cells + c][25] - a) * w
            });
            let aod = if let Some(i) = weights.iter().position(|v| *v == 1.0) {
                values[i]
            } else {
                let numerator: f32 = values.iter().zip(weights).map(|(v, w)| v * w).sum();
                let denominator: f32 = weights.iter().sum();
                if denominator > 0.0 {
                    numerator / denominator
                } else {
                    0.0
                }
            };
            sample[5] = aod;
        }
    }
    let aerosol_ms = started.elapsed().as_secs_f64() * 1000.0 - model_ms;
    let observers: Vec<_> = solar
        .rows
        .iter()
        .map(|row| {
            let mut observer = row.observer;
            observer[1] = geom.longitude(f64::from(observer[1])) as f32;
            observer
        })
        .collect();
    let trimmed: Vec<_> = samples
        .iter()
        .flat_map(|row| row[step_start * 9..step_stop * 9].iter().copied())
        .collect();
    let mut result = vec![0.0; points.len() * timeline::STEPS * NATIONAL_OUTPUT_FIELDS];
    let span = step_stop - step_start;
    cancelled(cancel)?;
    progress(AssessmentProgress::Batch(
        crate::native::BatchProgressUpdate {
            phase: crate::native::BatchProgressPhase::SharedPathNodes,
            permille: 1600,
            completed: 0,
            total: cells.max(1),
        },
    ));
    let skip_veto_ledger =
        input.compact_results && std::env::var_os("FIRESKY_NATIVE_KEEP_VETO_LEDGER").is_none();
    crate::native::assess_batch_with_cancel_detailed_progress_and_options(
        grid.as_slice().as_flattened(),
        aerosol.as_slice().as_flattened(),
        11,
        input.frames.len(),
        cells,
        observers.as_slice().as_flattened(),
        points.len(),
        &trimmed,
        points.len() * span,
        span,
        geom.rows,
        geom.cols,
        geom.lat0,
        geom.lon0,
        geom.spacing,
        input.radius_km as f32,
        &mut result[..points.len() * span * NATIONAL_OUTPUT_FIELDS],
        // AtomicBool::load only needs a shared borrow, so the batch can
        // observe the desktop cancel flag without taking ownership.
        &crate::native::BatchCancel::from_ref(cancel),
        &|update| progress(AssessmentProgress::Batch(update)),
        crate::native::BatchExecutionOptions { skip_veto_ledger },
        shared_cache
            .as_deref_mut()
            .map(|cache| (grid_token, &mut cache.native_caches)),
    )
    .map_err(|e| match e {
        crate::native::NationalAssessmentError::Cancelled => "assessment cancelled".to_string(),
        other => format!("native regional assessment failed: {other:?}"),
    })?;
    expand_steps(&mut result, points.len(), step_start, step_stop);
    let assess_ms = started.elapsed().as_secs_f64() * 1000.0 - model_ms - aerosol_ms;
    let n = points.len() as u64;
    let t = hours.len() as u64;
    let c = cells as u64;
    writer.f32("latitudes", &[c], latitudes.iter().copied())?;
    writer.f32(
        "longitudes",
        &[c],
        longitudes.iter().map(|&lon| {
            if !(-180.0..180.0).contains(&lon) {
                (lon + 180.0).rem_euclid(360.0) - 180.0
            } else {
                lon
            }
        }),
    )?;
    writer.f64("hours", &[t], hours.iter().copied())?;
    // Compact consumers (desktop restore, cache read, map publish) only read
    // forecast.json; storing the full per-cell grids would push continental
    // runs past the bounded bundle size for data nobody reads back.
    if !input.compact_results {
        writer.f32("columns", &[t, c, 36], grid.iter().flatten().copied())?;
        writer.f32(
            "aerosol_profiles",
            &[t, c, 11],
            aerosol.iter().flatten().copied(),
        )?;
    }
    writer.f32(
        "observers",
        &[n, 3],
        solar.rows.iter().flat_map(|row| row.observer),
    )?;
    writer.f32("samples", &[n, 20, 9], samples.iter().flatten().copied())?;
    writer.f32(
        "assessment",
        &[n, 20, NATIONAL_OUTPUT_FIELDS as u64],
        result.iter().copied(),
    )?;
    writer.f64(
        "evaluation_epoch",
        &[n, 20],
        solar.rows.iter().flat_map(|r| r.evaluation),
    )?;
    writer.f64("anchor_epoch", &[n], solar.rows.iter().map(|r| r.anchor))?;
    writer.f64(
        "aerosol_anchor_brackets",
        &[n, 3],
        anchor_brackets.iter().flatten().copied(),
    )?;
    let (quality, quality_data) = if with_frames {
        let (metadata, data) = crate::quality::append_with_data(
            &mut writer,
            &result,
            samples.as_slice().as_flattened(),
            points.len(),
            rising,
            input.radius_km,
            true,
        )?;
        (Some(metadata), data)
    } else if with_quality {
        (
            Some(crate::quality::append_tensors(
                &mut writer,
                &result,
                samples.as_slice().as_flattened(),
                points.len(),
                rising,
                input.radius_km,
            )?),
            None,
        )
    } else {
        (None, None)
    };
    let (diagnostics, diagnostic_data) = if with_diagnostics {
        let started = Instant::now();
        let (mut metadata, data) = crate::diagnostics::append_with_data(
            &mut writer,
            &result,
            points.len(),
            rising,
            matches!(input.model, Model::EcmwfBasic),
        )?;
        metadata["composition_and_output_ms"] = json!(started.elapsed().as_secs_f64() * 1000.0);
        (Some(metadata), if with_frames { Some(data) } else { None })
    } else {
        (None, None)
    };
    let (profile_diagnostics, profile_data) = if with_profiles {
        let (metadata, data) = crate::profile_diagnostics::append_with_data(
            &mut writer,
            crate::profile_diagnostics::Stored {
                profiles: &profile_sources,
                columns: &grid,
                observers: &observers,
                samples: samples.as_slice().as_flattened(),
                levels: &levels,
                rows: geom.rows,
                cols: geom.cols,
                origin: [geom.lat0, geom.lon0],
                spacing: geom.spacing,
                boundary_semantics: &boundary_semantics,
            },
        )?;
        (Some(metadata), if with_frames { Some(data) } else { None })
    } else {
        (None, None)
    };
    let mut point_artifact = None;
    let mut ec_artifact = None;
    let mut service_ec = None;
    let mut frame_prepare_ms = 0.0;
    let mut point_postprocess_ms = 0.0;
    let frame_artifact = if with_frames {
        let started = Instant::now();
        let frame_points: Vec<_> = input
            .points
            .iter()
            .zip(&points)
            .map(|(p, normalized)| crate::frames::Point {
                name: p.name.as_ref().unwrap().clone(),
                lat: p.lat,
                lon: p.lon,
                timezone_name: p.timezone_name.clone(),
                elevation_m: normalized.elevation_m,
            })
            .collect();
        let times: Vec<_> = solar
            .rows
            .iter()
            .map(|r| crate::frames::Times {
                evaluation: r.evaluation,
                anchor: r.anchor,
            })
            .collect();
        let aerosol_tag = catalog.aerosol_source.as_deref().unwrap_or("cams-ads");
        let aerosol_quality = if aerosol_tag == "geos-fp" {
            "geos-fp"
        } else {
            "cams"
        };
        let sources = anchor_brackets
            .iter()
            .map(|b| {
                Ok(format!(
                    "{aerosol_tag} {}..{} w={:.6}",
                    from_epoch(b[0])?.format("%Y-%m-%d %H:%MZ"),
                    from_epoch(b[1])?.format("%Y-%m-%d %H:%MZ"),
                    b[2],
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let qualities = vec![aerosol_quality.to_owned(); points.len()];
        let retained = quality_data.as_ref().unwrap();
        let empty_extras = vec![[0.0; 20]; points.len()];
        let payload = crate::frames::Payload::prepare(crate::frames::Input {
            points: &frame_points,
            times: &times,
            values: &result,
            samples: samples.as_slice().as_flattened(),
            columns: &grid,
            profiles: profile_data.as_deref(),
            scores: &retained.scores,
            marks: &retained.marks,
            extras: diagnostic_data.as_deref().unwrap_or(&empty_extras),
            aerosol_sources: &sources,
            aerosol_qualities: &qualities,
            rows: geom.rows,
            cols: geom.cols,
            origin: [geom.lat0, geom.lon0],
            spacing: geom.spacing,
            date: &input.date,
            cycle,
            rising,
            ec: matches!(input.model, Model::EcmwfBasic),
            include_point_core: input.include_point_core,
            point_spacing_deg: input.point_spacing_deg,
            compact_results: input.compact_results,
            skip_frames: options.ranking_only,
        })?;
        frame_prepare_ms = started.elapsed().as_secs_f64() * 1000.0;
        if with_point {
            let point_started = Instant::now();
            let request = crate::point_core::Request::stored(
                &frame_points[0],
                &input.date,
                if rising { "dawn" } else { "dusk" },
                if matches!(input.model, Model::EcmwfBasic) {
                    "ec"
                } else {
                    "gfs"
                },
                input.radius_km,
                crate::time_contract::iso(cycle),
            )
            .with_compute_backend(input.compute_backend_requested.as_deref());
            let point = crate::point_core::materialize(
                &request,
                payload.point_core().ok_or("generated core missing")?,
            )?;
            if matches!(input.model, Model::EcmwfBasic) {
                let ec = crate::ecmwf_point::materialize(
                    &request,
                    payload.point_core().ok_or("generated EC core missing")?,
                    &input.frames.iter().map(|f| f.hour).collect::<Vec<_>>(),
                    samples[0].as_chunks::<9>().0,
                )?;
                let identity = writer.json_artifact("ecmwf_point", &ec)?;
                ec_artifact = Some(json!({
                    "file":"ecmwf_point.json","identity":identity,"contract":"rust-ecmwf-point-report-v1",
                    "report_complete":true,"provenance_complete":false,"public_forecast_complete":false,
                }));
                if with_service {
                    service_ec = Some(ec);
                }
            }
            let composition_ms = point_started.elapsed().as_secs_f64() * 1000.0;
            point_postprocess_ms = composition_ms;
            let identity = writer.json_artifact("point_forecast", &point)?;
            let mut artifact = json!({"file":"point_forecast.json","identity":identity,
                "contract":"rust-stored-point-forecast-v1","point_core_validated":true,
                "validation_and_materialization_ms":composition_ms,
                "validation_materialization_and_output_ms":point_started.elapsed().as_secs_f64()*1000.0,
                "stored_point_payload_complete":true,"automatic_input_selection":plan.is_some(),
                "numpy_blas_tie_parity_proven":false,"public_forecast_complete":false});
            if let Some(plan) = &plan {
                let is_geos_fp = catalog.aerosol_source.as_deref() == Some("geos-fp");
                artifact["automatic_input_selection_scope"] = json!(if is_geos_fp {
                    if matches!(input.model, Model::EcmwfBasic) {
                        "EC-event-hours-and-GEOS-FP"
                    } else {
                        "GFS-event-hours-and-GEOS-FP"
                    }
                } else if plan["cams_download_enabled"] == true {
                    if matches!(input.model, Model::EcmwfBasic) {
                        "EC-event-hours-and-CAMS-ADS"
                    } else {
                        "GFS-event-hours-and-CAMS-ADS"
                    }
                } else {
                    if matches!(input.model, Model::EcmwfBasic) {
                        "EC-event-hours-and-local-CAMS"
                    } else {
                        "GFS-event-hours-and-local-CAMS"
                    }
                });
            }
            point_artifact = Some(artifact);
        }
        let identity = writer.json_artifact("forecast", &payload)?;
        Some(
            json!({"file":"forecast.json","identity":identity,"contract":"rust-regional-frames-v1",
            "frame_version":103,"point_core_version":8,"include_point_core":input.include_point_core,
            "compact_results":input.compact_results,
            "assembly_serialization_and_output_ms":started.elapsed().as_secs_f64()*1000.0,
            "point_core_validator_ported":true,"point_materialization_ported":true,
            "point_core_validated":with_point,
            "instant_scoring_reused":true,
            "performance_scope":"assembly-through-json-serialization-excludes-prior-scoring",
            "numpy_blas_tie_parity_proven":false,"public_forecast_complete":false}),
        )
    } else {
        None
    };
    let cross_section = if with_profiles && !options.ranking_only {
        let source = json!({
            "contract":"rust-cross-section-source-v2",
            "model_source":if matches!(input.model, Model::EcmwfBasic) {"ec"} else {"gfs"},
            "terrain_source":if matches!(input.model, Model::EcmwfBasic) {
                "EC IFS surface geopotential"
            } else {"GFS surface orography"},
            "target_date":input.date,"phenomenon":if rising {"dawn"} else {"dusk"},
            "cycle_utc":input.cycle_utc,"hours":input.frames.iter().map(|f|f.hour).collect::<Vec<_>>(),
            "pressure_levels":levels,"geometry":geom,"profile_bundles":profiles,
        });
        let identity = writer.json_artifact("cross_section_source", &source)?;
        Some(
            json!({"file":"cross_section_source.json","identity":identity,
            "contract":"rust-cross-section-source-v2",
            "layout":"verified-per-hour-cell-pressure-24",
            "combined_python_mmap":false}),
        )
    } else {
        None
    };
    let service_artifact = if with_service {
        let ec = service_ec
            .as_ref()
            .ok_or("EC service point report missing")?;
        let profile_identity = serde_json::from_value(
            cross_section
                .as_ref()
                .ok_or("EC service profile source missing")?["identity"]
                .clone(),
        )
        .map_err(|e| e.to_string())?;
        let point = crate::frames::Point {
            name: input.points[0].name.clone().unwrap(),
            lat: input.points[0].lat,
            lon: input.points[0].lon,
            elevation_m: points[0].elevation_m,
            timezone_name: input.points[0].timezone_name.clone(),
        };
        let source_files = |prefix: &str| -> Result<Vec<PathBuf>, String> {
            sources
                .iter()
                .filter(|s| s.role.starts_with(prefix))
                .map(|s| s.path.canonicalize().map_err(|e| e.to_string()))
                .collect::<Result<BTreeSet<_>, _>>()
                .map(|v| v.into_iter().collect())
        };
        let evidence = json!({
            "files":source_files("model:")?,"cams_files":source_files("cams:")?,
            "source_tensor_metadata":ec_source_metadata,
            "native_derived_cache":derived_cache.metadata(),
            "profile_grid":{"lat0":f64::from(geom.lat0),"lon0":f64::from(geom.lon0),
                "spacing":f64::from(geom.spacing),"rows":geom.rows,"cols":geom.cols},
            "pressure_levels":levels,
            "evaluation_times_utc":crate::ecmwf_service::evaluation_times(&solar.rows[0].evaluation)?,
            "cams_consumed_valid_times_utc":catalog.mapped.keys().map(|v|v.to_rfc3339_opts(chrono::SecondsFormat::Secs,true)).collect::<Vec<_>>(),
            "cams_source_descriptions":[ec["report"]["aerosol"]["source"]],
            "consumed_source_identities":sources,
            "solar_cloud_model":crate::native::solar_cloud_model_name(),
            "timing":crate::ecmwf_service::timing([
                model_ms/1000.0,(aerosol_ms+assess_ms)/1000.0,frame_prepare_ms/1000.0,
                point_postprocess_ms/1000.0,started.elapsed().as_secs_f64()
            ]),
        });
        Some(crate::ecmwf_service::append(
            &mut writer,
            crate::ecmwf_service::Context {
                output,
                plan: plan.as_ref().unwrap(),
                ec,
                evidence,
                point: &point,
                cycle,
                source_path: output.join("cross_section_source.json"),
                source_identity: profile_identity,
            },
        )?)
    } else {
        None
    };
    let aerosol_tag = catalog.aerosol_source.as_deref().unwrap_or("cams-ads");
    let aerosol_quality = if aerosol_tag == "geos-fp" {
        "geos-fp"
    } else {
        "cams"
    };
    *writer.metadata_mut() = json!({
        "backend":if with_point {"rust-stored-point-forecast-v1"} else if with_frames {"rust-stored-frames-v1"} else if with_profiles {"rust-stored-profile-diagnostics-v1"} else if with_diagnostics {"rust-stored-diagnostics-v1"} else if with_quality {"rust-stored-quality-v1"} else {"rust-stored-assessment-v1"},
        "model":input.model,"cycle_utc":input.cycle_utc,
        "date":input.date,"phenomenon":if rising {"dawn"} else {"dusk"},
        "geometry":geom,"radius_km":input.radius_km,"grid_fields":36,"sample_fields":9,
        "assessment_fields":NATIONAL_OUTPUT_FIELDS,"pressure_levels":levels,"aerosol_pressure_levels":LEVELS,
        "compact_results":input.compact_results,
        "profile_bundles":profiles,"sources":sources,
        "point_source_template":format!("{aerosol_tag} {{left:%Y-%m-%d %H:%MZ}}..{{right:%Y-%m-%d %H:%MZ}} w={{weight:.6f}}"),
        "aerosol_anchor_bracket_fields":["left_epoch","right_epoch","right_weight"],
        "point_quality":aerosol_quality,"optical_profile_coverage":1.0,
        "native_step_range":[step_start,step_stop],"native_abi":crate::native::NATIVE_ABI_VERSION,
        "compute_backend":"cpu","source_scope":"consumed-model-and-aerosol-files",
        "timezone_database":chrono_tz::IANA_TZDB_VERSION,"polar_policy":"legacy-hour-angle-clamp",
        "ec_basic_proxy_coverage":proxy_coverage,
        "derived_cache":derived_cache.metadata(),
        "public_forecast_complete":false,
        "timings_ms":{"model_profiles_and_solar":model_ms,"model_decode_and_source_hash":decode_ms,
            "model_pack_and_derive":derive_ms,"profile_write_and_verify":profile_write_ms,
            "cams_assembly":aerosol_ms,"native_assessment":assess_ms}
    });
    if let Some(planning) = planning_artifact {
        writer.metadata_mut()["input_plan"] = planning;
    }
    if let Some(quality) = quality {
        writer.metadata_mut()["quality"] = quality;
    }
    if let Some(diagnostics) = diagnostics {
        writer.metadata_mut()["diagnostics"] = diagnostics;
    }
    if let Some(profile_diagnostics) = profile_diagnostics {
        writer.metadata_mut()["profile_diagnostics"] = profile_diagnostics;
    }
    if let Some(frame_artifact) = frame_artifact {
        writer.metadata_mut()["frame_payload"] = frame_artifact;
    }
    if let Some(point_artifact) = point_artifact {
        writer.metadata_mut()["point_forecast"] = point_artifact;
    }
    if let Some(ec_artifact) = ec_artifact {
        writer.metadata_mut()["ecmwf_point_report"] = ec_artifact;
    }
    if let Some(cross_section) = cross_section {
        writer.metadata_mut()["cross_section_source"] = cross_section;
    }
    if let Some(service) = service_artifact {
        writer.metadata_mut()["ecmwf_service"] = service;
    }
    for source in &sources {
        source.revalidate()?;
    }
    for profile in &profile_sources {
        profile.revalidate()?;
    }
    if source_identity(path)? != request_source {
        return Err("assessment request changed during execution".into());
    }
    let manifest = writer.commit(path)?;
    children.retained = true;
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source_identity(seed: &str) -> SourceIdentity {
        SourceIdentity {
            bytes: seed.len() as u64,
            sha256: seed.into(),
        }
    }

    #[test]
    fn profile_cache_requires_same_model_cycle_and_frame_hours() {
        let cycle = parse_utc("2026-12-07T00:00:00Z").unwrap();
        let mut cache = SharedRegionalCache::default();
        cache.grid_hash = Some([7; 32]);
        cache.levels = Some(vec![1000, 850]);
        cache.profile_model = Some(Model::Gfs);
        cache.profile_cycle = Some(cycle);
        cache.profile_hours = vec![0, 3];
        cache.profile_manifests.push(CachedProfileManifest {
            hour: 0,
            has_sounding: false,
            input_identities: vec![source_identity("frame-0")],
            manifest: PathBuf::from("profiles_000/manifest.json"),
            manifest_identity: source_identity("manifest-0"),
        });
        cache.profile_manifests.push(CachedProfileManifest {
            hour: 3,
            has_sounding: false,
            input_identities: vec![source_identity("frame-3")],
            manifest: PathBuf::from("profiles_001/manifest.json"),
            manifest_identity: source_identity("manifest-1"),
        });
        assert!(profile_cache_header_matches(
            &cache,
            [7; 32],
            &[1000, 850],
            Model::Gfs,
            cycle,
            &[0, 3]
        ));
        assert!(!profile_cache_header_matches(
            &cache,
            [7; 32],
            &[1000, 850],
            Model::EcmwfBasic,
            cycle,
            &[0, 3]
        ));
        assert!(!profile_cache_header_matches(
            &cache,
            [7; 32],
            &[1000, 850],
            Model::Gfs,
            cycle + Duration::hours(6),
            &[0, 3]
        ));
        assert!(!profile_cache_header_matches(
            &cache,
            [7; 32],
            &[1000, 850],
            Model::Gfs,
            cycle,
            &[0, 6]
        ));
    }

    #[test]
    fn profile_cache_rejects_changed_source_contents_for_same_frame() {
        let mut cached = CachedProfileManifest {
            hour: 3,
            has_sounding: false,
            input_identities: vec![source_identity("old-frame")],
            manifest: PathBuf::from("profiles_001/manifest.json"),
            manifest_identity: source_identity("manifest"),
        };
        assert!(profile_manifest_matches(
            &cached,
            3,
            false,
            &[source_identity("old-frame")]
        ));
        assert!(!profile_manifest_matches(
            &cached,
            3,
            true,
            &[source_identity("old-frame")]
        ));
        cached.has_sounding = true;
        assert!(profile_manifest_matches(
            &cached,
            3,
            true,
            &[source_identity("old-frame")]
        ));
        assert!(!profile_manifest_matches(
            &cached,
            3,
            false,
            &[source_identity("new-frame")]
        ));
        assert!(!profile_manifest_matches(
            &cached,
            6,
            false,
            &[source_identity("old-frame")]
        ));
    }

    #[test]
    fn cached_optical_entries_restore_their_own_source_provenance() {
        let cached = |source: &str| CachedOpticalProfile {
            identities: Vec::new(),
            mapped: Arc::new(Mapped {
                aod: Vec::new(),
                profiles: Vec::new(),
                covered: Vec::new(),
            }),
            aerosol_source: source.into(),
        };
        let cams = cached("cams");
        let geos_fp = cached("geos-fp");
        let mut source = None;
        restore_cached_optical_source(&mut source, &cams).unwrap();
        assert_eq!(source.as_deref(), Some("cams"));
        source = None;
        restore_cached_optical_source(&mut source, &geos_fp).unwrap();
        assert_eq!(source.as_deref(), Some("geos-fp"));
    }

    #[test]
    fn compact_budget_mirrors_actual_writes_and_admits_east_asia() {
        // East Asia at 0.25 deg: 71217 observers, 20 frames. The full-grid
        // layout exceeds the 1 GiB bound, but compact runs never store the
        // per-cell tensors, so the same request must fit.
        let cells = 300_000u128;
        let observers = 71_217u128;
        let full = estimate_main_bundle_bytes(cells, 20, observers, true, false, false, false);
        assert!(full > u128::from(MAX_BUNDLE_BYTES));
        let compact = estimate_main_bundle_bytes(cells, 20, observers, true, false, false, true);
        assert!(compact <= u128::from(MAX_BUNDLE_BYTES));
        // The compact estimate covers exactly the arrays written below
        // (coordinates, hours, observers, samples, assessment, epochs,
        // brackets, quality) plus a 400 B/observer manifest headroom.
        let written = cells * 8
            + observers
                * (12
                    + 20 * 9 * 4
                    + 20 * NATIONAL_OUTPUT_FIELDS as u128 * 4
                    + 20 * 8
                    + 8
                    + 24
                    + 3640
                    + 400)
            + 65536;
        assert_eq!(compact, written);
    }

    #[test]
    fn wrapped_segments_subset_to_own_arc_before_merge() {
        // A covering-cache hit may answer the west segment with a broader
        // (even global) grid. Subsetting it with the combined wrapped bbox
        // would keep the east strip too and collide with the east file.
        let (wide_latitudes, wide_longitudes) =
            gfs::coordinates(&[0.0, 0.0], &[170.0, 180.0]).unwrap();
        let mut wide = gfs::GfsGrid::new(wide_latitudes, wide_longitudes);
        wide.fields
            .insert(("surface".into(), 0, "orog".into()), vec![1.0, 2.0]);
        let (east_latitudes, east_longitudes) =
            gfs::coordinates(&[0.0, 0.0], &[-180.0, -170.0]).unwrap();
        let mut east = gfs::GfsGrid::new(east_latitudes, east_longitudes);
        east.fields
            .insert(("surface".into(), 0, "orog".into()), vec![30.0, 40.0]);
        subset_gfs(&mut wide, Some([170.0, 180.0, 0.0, 0.0])).unwrap();
        subset_gfs(&mut east, Some([-180.0, -170.0, 0.0, 0.0])).unwrap();
        merge_gfs_grids(&mut wide, east).unwrap();
        // The shared antimeridian point is kept once from the base segment.
        assert_eq!(wide.longitudes, [-180.0, -170.0, 170.0]);
        assert_eq!(wide.fields.values().next().unwrap(), &[2.0, 40.0, 1.0]);
        // True duplicates (same segment decoded twice) must still fail.
        let mut dup = gfs::GfsGrid::new(vec![0.0, 0.0], vec![-180.0, -170.0]);
        dup.fields
            .insert(("surface".into(), 0, "orog".into()), vec![30.0, 40.0]);
        assert!(merge_gfs_grids(&mut wide, dup).is_err());
    }

    #[test]
    fn wrapped_merge_deduplicates_decoder_normalized_antimeridian() {
        let (west_lat, west_lon) = gfs::coordinates(&[0.0], &[180.0]).unwrap();
        let (east_lat, east_lon) = gfs::coordinates(&[0.0], &[-180.0]).unwrap();
        assert_eq!(west_lon, east_lon);

        let mut west = gfs::GfsGrid::new(west_lat, west_lon);
        west.fields
            .insert(("surface".into(), 0, "orog".into()), vec![10.0]);
        let mut east = gfs::GfsGrid::new(east_lat, east_lon);
        east.fields
            .insert(("surface".into(), 0, "orog".into()), vec![20.0]);

        merge_gfs_grids(&mut west, east).unwrap();
        assert_eq!(west.longitudes, [-180.0]);
        assert_eq!(west.fields.values().next().unwrap(), &[10.0]);
    }

    #[test]
    fn subset_keeps_normalized_antimeridian_at_closed_east_edge() {
        let (latitudes, longitudes) = gfs::coordinates(&[0.0], &[180.0]).unwrap();
        let mut grid = gfs::GfsGrid::new(latitudes, longitudes);
        grid.fields
            .insert(("surface".into(), 0, "orog".into()), vec![10.0]);
        subset_gfs(&mut grid, Some([170.0, 180.0, 0.0, 0.0])).unwrap();
        assert_eq!(grid.longitudes, [-180.0]);
    }

    #[test]
    fn wrapped_terrain_sampling_merges_segments_and_covers_seam() {
        // West segment [179.0] + east segment [-180.0, -179.0] merged across +/-180.
        let mut west = gfs::GfsGrid::new(vec![0.0, 1.0], vec![179.0, 179.0]);
        west.fields
            .insert(("surface".into(), 0, "orog".into()), vec![100.0, 100.0]);
        let mut east = gfs::GfsGrid::new(
            vec![0.0, 0.0, 1.0, 1.0],
            vec![-180.0, -179.0, -180.0, -179.0],
        );
        east.fields.insert(
            ("surface".into(), 0, "orog".into()),
            vec![200.0, 300.0, 200.0, 300.0],
        );
        let obs = |lon: f64| Observer {
            name: None,
            lat: 0.5,
            lon,
            timezone_name: "UTC".into(),
            elevation_source: Elevation::ModelGrid,
            elevation_m: None,
        };
        // Single west segment alone cannot cover an east or seam observer.
        assert!(sample_terrain(&mut west, &[obs(-179.5)]).is_err());
        merge_gfs_grids(&mut west, east).unwrap();
        let values = sample_terrain(&mut west, &[obs(179.5), obs(-179.5)]).unwrap();
        assert!((values[0] - 150.0).abs() < 1e-6, "seam value {}", values[0]);
        assert!((values[1] - 250.0).abs() < 1e-6, "east value {}", values[1]);
    }

    #[test]
    fn expands_every_possible_trim_span_without_cross_point_corruption() {
        for points in [1, 2, 7] {
            for start in 0..timeline::STEPS {
                for stop in start + 1..=timeline::STEPS {
                    let compact = points * (stop - start) * NATIONAL_OUTPUT_FIELDS;
                    let mut actual =
                        vec![f32::NAN; points * timeline::STEPS * NATIONAL_OUTPUT_FIELDS];
                    let mut expected = vec![0.0; actual.len()];
                    for (i, value) in actual[..compact].iter_mut().enumerate() {
                        *value = (i + 1) as f32;
                        let point = i / ((stop - start) * NATIONAL_OUTPUT_FIELDS);
                        let local = i % ((stop - start) * NATIONAL_OUTPUT_FIELDS);
                        expected
                            [(point * timeline::STEPS + start) * NATIONAL_OUTPUT_FIELDS + local] =
                            *value;
                    }
                    expand_steps(&mut actual, points, start, stop);
                    assert_eq!(actual, expected);
                }
            }
        }
    }

    #[test]
    fn coordinate_reordering_preserves_fields_and_rejects_ambiguous_geometry() {
        let mut grid =
            gfs::GfsGrid::new(vec![1.0, 0.0, 1.0, 0.0], vec![101.0, 100.0, 100.0, 101.0]);
        grid.fields.insert(
            ("surface".into(), 0, "orog".into()),
            vec![40.0, 10.0, 30.0, 20.0],
        );
        let geometry = Geometry::canonicalize(&mut grid).unwrap();
        assert_eq!(grid.latitudes, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(grid.longitudes, [100.0, 101.0, 100.0, 101.0]);
        assert_eq!(
            grid.fields.values().next().unwrap(),
            &[10.0, 20.0, 30.0, 40.0]
        );
        assert_eq!(
            geometry.terrain(grid.fields.values().next().unwrap(), 0.5, 100.5),
            25.0
        );
        for (latitudes, longitudes) in [
            (vec![0.0, 0.0, 1.0, 1.0], vec![100.0, 100.0, 100.0, 101.0]),
            (vec![0.0, 0.0, 2.0, 2.0], vec![100.0, 101.0, 100.0, 101.0]),
            (vec![0.0, 1.0, 1.0], vec![100.0, 100.0, 101.0]),
        ] {
            assert!(Geometry::canonicalize(&mut gfs::GfsGrid::new(latitudes, longitudes)).is_err());
        }
    }

    #[test]
    fn wrapped_axis_is_contiguous_and_sampling_uses_equivalent_longitudes() {
        let mut grid = gfs::GfsGrid::new(
            vec![1., 0., 1., 0., 1., 0.],
            vec![-179., 179., 179., -180., -180., -179.],
        );
        grid.fields.insert(
            ("surface".into(), 0, "orog".into()),
            vec![60., 10., 40., 20., 50., 30.],
        );
        let geom = Geometry::canonicalize(&mut grid).unwrap();
        assert_eq!(geom.lons, [179., 180., 181.]);
        assert_eq!(grid.longitudes, [179., 180., 181., 179., 180., 181.]);
        let values = grid.fields.values().next().unwrap();
        assert_eq!(values, &[10., 20., 30., 40., 50., 60.]);
        for lon in [-179.5, 180.5] {
            assert!(geom.inside(0.5, lon));
            assert_eq!(geom.terrain(values, 0.5, lon), 40.);
            assert_eq!(geom.stencil([0.5, lon as f32, 0.]).0, [1, 2, 4, 5]);
            assert_eq!(geom.stencil([0.5, lon as f32, 0.]).1, [0.25; 4]);
        }
        assert!(!geom.inside(0.5, 178.));
        assert!(!geom.inside(0.5, -178.));
        let before = grid.longitudes.clone();
        Geometry::canonicalize(&mut grid).unwrap();
        assert_eq!(grid.longitudes, before);

        for lons in [
            vec![-179., -177., 179., -179., -177., 179.],
            vec![-180., -178., 179., -180., -178., 179.],
        ] {
            assert!(Geometry::canonicalize(&mut gfs::GfsGrid::new(
                vec![0., 0., 0., 1., 1., 1.],
                lons,
            ))
            .is_err());
        }
        let mut edge = gfs::GfsGrid::new(vec![0., 0., 1., 1.], vec![179., -180., 179., -180.]);
        let edge = Geometry::canonicalize(&mut edge).unwrap();
        assert_eq!(edge.lons, [179., 180.]);
        assert!(edge.inside(0., -180.));
        let mut western = gfs::GfsGrid::new(vec![0., 0., 1., 1.], vec![-180., -179., -180., -179.]);
        let western = Geometry::canonicalize(&mut western).unwrap();
        assert!(western.inside(0., 180.));
    }

    #[test]
    fn clamp_gfs_humidity_clamps_mild_overshoot_and_keeps_corrupt_values_rejected() {
        let mut grid = gfs::GfsGrid::new(vec![0.0, 1.0], vec![100.0, 101.0]);
        grid.fields
            .insert(("isobaricInhPa".into(), 500, "r".into()), vec![103.5, -0.4]);
        grid.fields
            .insert(("isobaricInhPa".into(), 300, "r".into()), vec![150.0, 50.0]);
        clamp_gfs_humidity(&mut grid);
        assert_eq!(
            grid.fields[&("isobaricInhPa".into(), 500, "r".into())],
            vec![100.0, 0.0]
        );
        // Corrupted value > 120 must remain untouched so RawGrid::from_gfs still rejects it.
        assert_eq!(
            grid.fields[&("isobaricInhPa".into(), 300, "r".into())],
            vec![150.0, 50.0]
        );
    }
}
