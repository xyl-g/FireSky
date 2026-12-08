//! GFS NOMADS requests, shared Python cache metadata, and checked downloads.
use crate::{cache_lock::Lock, request_file, time_contract};
use chrono::{DateTime, Utc};
use reqwest::{blocking::Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
#[cfg(unix)]
use std::fs::File;
use std::fs::{self, Metadata};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(not(unix))]
use std::time::UNIX_EPOCH;
use std::time::{Duration, Instant};

const INDEX_FORMAT: &str = "firesky-gfs-metadata-index-v1";
const INDEX_DIR: &str = ".gfs-metadata-index-v1";
const MAX_METADATA_BYTES: u64 = 256 * 1024;
const MAX_INDEX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const VARIABLES: &[&str] = &[
    "RH", "HGT", "TMP", "VVEL", "UGRD", "VGRD", "TCDC", "HCDC", "MCDC", "LCDC", "CLWMR", "ICMR",
    "DPT", "PRES", "VIS", "PRATE",
];

fn resolution() -> String {
    "0p25".into()
}
fn timeout() -> f64 {
    90.0
}
fn lock_timeout() -> f64 {
    300.0
}
fn attempts() -> u32 {
    4
}
fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    Url,
    Find,
    Resolve,
    Download,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    operation: Operation,
    cache_dir: Option<PathBuf>,
    cycle_utc: Option<String>,
    forecast_hour: Option<u32>,
    forecast_hours: Option<Vec<u32>>,
    bbox: Option<[f64; 4]>,
    #[serde(default = "resolution")]
    resolution: String,
    region: Option<String>,
    #[serde(default)]
    include_diagnostic_fields: bool,
    #[serde(default)]
    include_sounding_levels: Option<bool>,
    url: Option<String>,
    #[serde(default = "yes")]
    allow_download: bool,
    #[serde(default = "timeout")]
    timeout_seconds: f64,
    #[serde(default = "lock_timeout")]
    lock_timeout_seconds: f64,
    #[serde(default = "attempts")]
    download_attempts: u32,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub cache_dir: PathBuf,
    #[serde(default = "resolution")]
    pub resolution: String,
    pub region: Option<String>,
    #[serde(default = "timeout")]
    pub timeout_seconds: f64,
    #[serde(default = "lock_timeout")]
    pub lock_timeout_seconds: f64,
    #[serde(default = "attempts")]
    pub download_attempts: u32,
    #[serde(default)]
    pub include_sounding_levels: Option<bool>,
}

impl Config {
    fn validate(&self) -> Result<(), String> {
        grid_spacing(&self.resolution)?;
        if self.cache_dir.as_os_str().is_empty()
            || !self.timeout_seconds.is_finite()
            || !(0.001..=3600.0).contains(&self.timeout_seconds)
            || !self.lock_timeout_seconds.is_finite()
            || !(0.0..=3600.0).contains(&self.lock_timeout_seconds)
            || !(1..=32).contains(&self.download_attempts)
        {
            return Err("invalid bounded GFS client configuration".into());
        }
        if let Some(region) = &self.region {
            if region.is_empty()
                || region.len() > 256
                || region == "."
                || region == ".."
                || region.contains(['/', '\\', '\0'])
            {
                return Err("GFS region must be one nonempty path component".into());
            }
        }
        Ok(())
    }
}

fn grid_spacing(resolution: &str) -> Result<f64, String> {
    match resolution {
        "0p25" => Ok(0.25),
        "0p50" => Ok(0.5),
        _ => Err("GFS resolution must be 0p25 or 0p50".into()),
    }
}

pub fn canonical_bbox(bbox: [f64; 4], resolution: &str) -> Result<[f64; 4], String> {
    let [west, east, north, south] = bbox;
    if bbox.iter().any(|v| !v.is_finite())
        || !(-180.0..=180.0).contains(&west)
        || !(-180.0..=180.0).contains(&east)
        || !(-90.0..=90.0).contains(&south)
        || !(-90.0..=90.0).contains(&north)
        || south > north
    {
        return Err("invalid GFS bbox".into());
    }
    let step = grid_spacing(resolution)?;
    Ok([
        (-180.0_f64).max((west / step).floor() * step),
        180.0_f64.min((east / step).ceil() * step),
        90.0_f64.min((north / step).ceil() * step),
        (-90.0_f64).max((south / step).floor() * step),
    ]
    .map(|v| if v == 0.0 { 0.0 } else { v }))
}

/// Return whether `outer` covers every longitude/latitude cell in `inner`.
///
/// Longitudes use the public FireSky convention `[west, east, north, south]`.
/// A `west > east` interval wraps through the antimeridian and is represented
/// as two ordinary intervals for containment checks.  Keeping this logic in
/// the cache index means a wrapped request can reuse a larger cached subset
/// without being mistaken for an empty or near-global rectangle.
fn bbox_covers(outer: [f64; 4], inner: [f64; 4]) -> bool {
    if outer[2] < inner[2] || outer[3] > inner[3] {
        return false;
    }
    let segments = |west: f64, east: f64| {
        if west <= east {
            vec![(west, east)]
        } else {
            vec![(west, 180.0), (-180.0, east)]
        }
    };
    let outer = segments(outer[0], outer[1]);
    segments(inner[0], inner[1])
        .into_iter()
        .all(|(left, right)| {
            outer
                .iter()
                .any(|(outer_left, outer_right)| *outer_left <= left && *outer_right >= right)
        })
}

/// NOMADS serves longitudes in 0..360 and returns the literal requested
/// interval, even when rightlon > 180. Legacy cache metadata normalized that
/// interval back into [-180,180] as a wrapped bbox, hiding the fact that the
/// file physically covers the 180..360 span. Recover the as-served extent
/// from the stored request URL so coverage checks and subset decodes do not
/// mistake a trans-antimeridian file for a wrapped one.
pub(crate) fn served_extent(stored: [f64; 4], url: &str) -> [f64; 4] {
    if stored[0] <= stored[1] {
        return stored;
    }
    let pairs = query_pairs(url);
    let value = |key: &str| {
        pairs
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.parse::<f64>().ok())
    };
    let Some(left) = value("leftlon") else {
        return stored;
    };
    let Some(right) = value("rightlon") else {
        return stored;
    };
    if !(0.0..=360.0).contains(&left) || right < left || right > 540.0 {
        return stored;
    }
    // Confirm the URL really is the wrapped request this entry stored.
    let normalize = |v: f64| {
        let n = (v + 180.0).rem_euclid(360.0) - 180.0;
        if n == -180.0 && v > 0.0 {
            180.0
        } else {
            n
        }
    };
    if (normalize(left) - stored[0]).abs() > 0.01 || (normalize(right) - stored[1]).abs() > 0.01 {
        return stored;
    }
    [left, right, stored[2], stored[3]]
}

pub fn build_url(
    cycle: DateTime<Utc>,
    hour: u32,
    bbox: Option<[f64; 4]>,
    resolution: &str,
    diagnostic: bool,
) -> Result<String, String> {
    build_url_with_sounding(cycle, hour, bbox, resolution, diagnostic, false)
}

pub fn build_url_with_sounding(
    cycle: DateTime<Utc>,
    hour: u32,
    bbox: Option<[f64; 4]>,
    resolution: &str,
    diagnostic: bool,
    sounding: bool,
) -> Result<String, String> {
    grid_spacing(resolution)?;
    let mut url = Url::parse(&format!(
        "https://nomads.ncep.noaa.gov/cgi-bin/filter_gfs_{resolution}.pl"
    ))
    .map_err(|e| e.to_string())?;
    let mut query = url.query_pairs_mut();
    query.append_pair(
        "file",
        &format!("gfs.t{}z.pgrb2.{resolution}.f{hour:03}", cycle.format("%H")),
    );
    query.append_pair(
        "dir",
        &format!(
            "/gfs.{}/{}/atmos",
            cycle.format("%Y%m%d"),
            cycle.format("%H")
        ),
    );
    if let Some(bbox) = bbox {
        let [west, east, north, south] = canonical_bbox(bbox, resolution)?;
        // NOMADS expects longitudes in 0..360 with rightlon >= leftlon. A
        // full-longitude span ([-180, 180]) maps to 0..360, while a wrapped
        // request (west > east) is expressed as west..east+360.
        let (left, right) = if (east - west) >= 360.0 - 1e-6 {
            (0.0, 360.0)
        } else {
            let left = if west < 0.0 { west + 360.0 } else { west };
            let mut right = if east < 0.0 { east + 360.0 } else { east };
            if right < left {
                right += 360.0;
            }
            (left, right)
        };
        let longitude = |v: f64| format!("{v:.3}");
        for (key, value) in [
            ("subregion", String::new()),
            ("leftlon", longitude(left)),
            ("rightlon", longitude(right)),
            ("toplat", format!("{north:.3}")),
            ("bottomlat", format!("{south:.3}")),
        ] {
            query.append_pair(key, &value);
        }
    }
    for level in crate::native::gfs::PRESSURE_LEVELS
        .into_iter()
        .chain([1000, 975, 950, 900].into_iter().filter(|_| diagnostic))
    {
        query.append_pair(&format!("lev_{level}_mb"), "on");
    }
    if sounding {
        for level in crate::native::gfs::SOUNDING_EXTRA_LEVELS {
            if !diagnostic || ![1000, 975, 950, 900].contains(&level) {
                query.append_pair(&format!("lev_{level}_mb"), "on");
            }
        }
        query.append_pair("lev_2_m_above_ground", "on");
        query.append_pair("lev_10_m_above_ground", "on");
    }
    for layer in [
        "low_cloud_layer",
        "middle_cloud_layer",
        "high_cloud_layer",
        "low_cloud_bottom_level",
        "low_cloud_top_level",
        "middle_cloud_bottom_level",
        "middle_cloud_top_level",
        "high_cloud_bottom_level",
        "high_cloud_top_level",
        "surface",
    ] {
        query.append_pair(&format!("lev_{layer}"), "on");
    }
    for variable in VARIABLES
        .iter()
        .copied()
        .chain(["RWMR", "SNMR", "GRLE"].into_iter().filter(|_| diagnostic))
    {
        query.append_pair(&format!("var_{variable}"), "on");
    }
    drop(query);
    Ok(url.into())
}

/// NOMADS serves a single contiguous 0..360 longitude span per request. A
/// wrapped bbox (west > east) therefore cannot be requested literally: the
/// filter would answer with the complementary span. Split it into its two
/// ordinary segments so every request matches the physical file extent.
pub fn request_bboxes(bbox: [f64; 4], resolution: &str) -> Result<Vec<[f64; 4]>, String> {
    let canonical = canonical_bbox(bbox, resolution)?;
    if canonical[0] <= canonical[1] {
        return Ok(vec![canonical]);
    }
    Ok(vec![
        [canonical[0], 180.0, canonical[2], canonical[3]],
        [-180.0, canonical[1], canonical[2], canonical[3]],
    ])
}

pub fn build_urls(
    cycle: DateTime<Utc>,
    hour: u32,
    bbox: Option<[f64; 4]>,
    resolution: &str,
    diagnostic: bool,
) -> Result<Vec<String>, String> {
    match bbox {
        None => Ok(vec![build_url(cycle, hour, None, resolution, diagnostic)?]),
        Some(bbox) => request_bboxes(bbox, resolution)?
            .into_iter()
            .map(|part| build_url(cycle, hour, Some(part), resolution, diagnostic))
            .collect(),
    }
}

fn cycle_key(cycle: DateTime<Utc>) -> String {
    cycle.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}
fn parse_cycle(value: &str) -> Result<DateTime<Utc>, String> {
    Ok(time_contract::parse_zoned(value)?.with_timezone(&Utc))
}
fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}
fn signature(metadata: &Metadata) -> (u64, i128) {
    (metadata.len(), modified_ns(metadata))
}
fn modified_ns(metadata: &Metadata) -> i128 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        i128::from(metadata.mtime()) * 1_000_000_000 + i128::from(metadata.mtime_nsec())
    }
    #[cfg(not(unix))]
    {
        match metadata
            .modified()
            .unwrap_or(UNIX_EPOCH)
            .duration_since(UNIX_EPOCH)
        {
            Ok(value) => value.as_nanos() as i128,
            Err(value) => -(value.duration().as_nanos() as i128),
        }
    }
}
fn regular(path: &Path) -> Option<Metadata> {
    fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.file_type().is_file())
}
fn nonempty(path: &Path) -> bool {
    regular(path).is_some_and(|m| m.len() > 0)
}

fn query_pairs(url: &str) -> Vec<(String, String)> {
    let parsed = Url::parse(url).or_else(|_| Url::parse("http://localhost/").unwrap().join(url));
    parsed
        .map(|url| {
            url.query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect()
        })
        .unwrap_or_default()
}
fn spatial_key(key: &str) -> bool {
    matches!(
        key,
        "leftlon" | "rightlon" | "toplat" | "bottomlat" | "subregion"
    )
}
fn schema(url: &str) -> Vec<(String, String)> {
    let mut pairs: Vec<_> = query_pairs(url)
        .into_iter()
        .filter(|(k, _)| !spatial_key(k))
        .collect();
    pairs.sort();
    pairs
}

fn is_optional_sounding_key(key: &str) -> bool {
    matches!(
        key,
        "lev_100_mb"
            | "lev_150_mb"
            | "lev_900_mb"
            | "lev_950_mb"
            | "lev_975_mb"
            | "lev_1000_mb"
            | "lev_2_m_above_ground"
            | "lev_10_m_above_ground"
    )
}

fn schema_contains(cached: &[(String, String)], requested: &[(String, String)]) -> bool {
    requested
        .iter()
        .all(|pair| cached.binary_search(pair).is_ok())
}

fn schema_matches_without_optional_sounding(
    cached: &[(String, String)],
    requested: &[(String, String)],
) -> bool {
    if !requested
        .iter()
        .any(|(k, v)| k == "lev_2_m_above_ground" && v == "on")
    {
        return false;
    }
    requested
        .iter()
        .filter(|(k, _)| !is_optional_sounding_key(k))
        .all(|pair| cached.binary_search(pair).is_ok())
}

#[derive(Copy, Clone, Eq, PartialEq)]
enum CacheMatchPolicy {
    ExactOrSuperset,
    PreferSuperset,
    ExactLegacyOnly,
}

fn is_cancelled_error(error: &str) -> bool {
    error.contains("cancelled")
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    metadata_path: PathBuf,
    metadata_size: u64,
    metadata_mtime_ns: i128,
    cycle: String,
    forecast_hour: i64,
    file: PathBuf,
    bbox: Option<[f64; 4]>,
    #[serde(rename = "global")]
    global_cache: bool,
    spatially_unbounded: bool,
    request_schema: Vec<(String, String)>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Stamp {
    path: PathBuf,
    device: u64,
    inode: u64,
    mtime_ns: i128,
}
impl Stamp {
    fn new(root: &Path, path: &Path) -> Result<Self, String> {
        let metadata = fs::metadata(path).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        let (device, inode) = {
            use std::os::unix::fs::MetadataExt;
            (metadata.dev(), metadata.ino())
        };
        #[cfg(not(unix))]
        let (device, inode) = (0, 0);
        let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
        Ok(Self {
            path: if relative.as_os_str().is_empty() {
                ".".into()
            } else {
                relative.into()
            },
            device,
            inode,
            mtime_ns: modified_ns(&metadata),
        })
    }
    fn matches(&self, root: &Path) -> bool {
        Self::new(root, &root.join(&self.path)).is_ok_and(|m| {
            m.device == self.device && m.inode == self.inode && m.mtime_ns == self.mtime_ns
        })
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Index {
    format: String,
    cache_root: PathBuf,
    entries: Vec<Entry>,
    directories: Vec<Stamp>,
}

struct CachedIndex {
    signature: (u64, i128),
    index: Arc<Index>,
}
static INDEX_CACHE: OnceLock<Mutex<VecDeque<CachedIndex>>> = OnceLock::new();

fn remember_index(index: Arc<Index>, signature: (u64, i128)) {
    if signature.0 > MAX_INDEX_BYTES {
        return;
    }
    let mut cache = INDEX_CACHE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    cache.retain(|old| old.index.cache_root != index.cache_root);
    cache.push_back(CachedIndex { signature, index });
    // Bound retained roots and serialized index bytes, not an RSS guarantee.
    while cache.len() > 4 || cache.iter().map(|v| v.signature.0).sum::<u64>() > MAX_INDEX_BYTES {
        cache.pop_front();
    }
}

fn metadata_number(value: &Value) -> Option<f64> {
    let number = match value {
        Value::Number(v) => v.as_f64()?,
        Value::Bool(v) => f64::from(u8::from(*v)),
        Value::String(v) => v.trim().parse().ok()?,
        _ => return None,
    };
    number.is_finite().then_some(number)
}

fn entry(root: &Path, path: &Path) -> Option<Entry> {
    let before = regular(path)?;
    let (data, _): (Value, _) = request_file::read(path, MAX_METADATA_BYTES).ok()?;
    let after = regular(path)?;
    if signature(&before) != signature(&after) {
        return None;
    }
    let metadata_path = path.strip_prefix(root).ok()?.to_path_buf();
    let file = PathBuf::from(data["file"].as_str()?);
    if !relative(&file) {
        return None;
    }
    let bbox = if data["bbox"].is_null() {
        None
    } else {
        let values = data["bbox"].as_array()?;
        if values.len() != 4 {
            return None;
        }
        Some([
            metadata_number(&values[0])?,
            metadata_number(&values[1])?,
            metadata_number(&values[2])?,
            metadata_number(&values[3])?,
        ])
    };
    let url = data["url"].as_str().unwrap_or("");
    let forecast_hour = data["forecast_hour"].as_i64().or_else(|| {
        if let Some(value) = data["forecast_hour"].as_str() {
            value.trim().parse().ok()
        } else {
            metadata_number(&data["forecast_hour"])
                .filter(|v| *v >= i64::MIN as f64 && *v < -(i64::MIN as f64))
                .map(|v| v.trunc() as i64)
        }
    })?;
    Some(Entry {
        metadata_path,
        metadata_size: after.len(),
        metadata_mtime_ns: modified_ns(&after),
        cycle: data["cycle"].as_str().unwrap_or("").into(),
        forecast_hour,
        file,
        bbox,
        global_cache: match &data["global"] {
            Value::Null => false,
            Value::Bool(v) => *v,
            Value::Number(v) => v.as_f64().is_none_or(|v| v != 0.0),
            Value::String(v) => !v.is_empty(),
            Value::Array(v) => !v.is_empty(),
            Value::Object(v) => !v.is_empty(),
        },
        spatially_unbounded: !query_pairs(url).iter().any(|(k, _)| spatial_key(k)),
        request_schema: schema(url),
    })
}

// Do not follow directory symlinks. The index directory is excluded so its
// own atomic replacements cannot invalidate the surrounding cache stamps.
fn walk(root: &Path, collect_files: bool) -> Result<(Vec<PathBuf>, Vec<Stamp>), String> {
    let mut pending = vec![(root.to_path_buf(), 0)];
    let mut files = Vec::new();
    let mut stamps = Vec::new();
    let mut visited = 0;
    while let Some((directory, depth)) = pending.pop() {
        if depth > 64 {
            return Err("GFS cache directory depth exceeds 64".into());
        }
        stamps.push(Stamp::new(root, &directory)?);
        for item in fs::read_dir(&directory).map_err(|e| e.to_string())? {
            let item = item.map_err(|e| e.to_string())?;
            visited += 1;
            if visited > 1_000_000 {
                return Err("GFS cache scan exceeds one million entries".into());
            }
            let kind = item.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir() && item.file_name() != INDEX_DIR {
                pending.push((item.path(), depth + 1));
            } else if collect_files
                && kind.is_file()
                && item.file_name().to_string_lossy().ends_with(".grib2.json")
            {
                files.push(item.path());
                if files.len() > MAX_ENTRIES {
                    return Err("GFS metadata index exceeds 100000 entries".into());
                }
            }
        }
    }
    files.sort();
    stamps.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((files, stamps))
}

fn index_paths(root: &Path) -> Result<(PathBuf, PathBuf), String> {
    let directory = root.join(INDEX_DIR);
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    Ok((directory.join("index.json"), directory.join("index.lock")))
}
fn read_index(root: &Path, path: &Path, validate_dirs: bool) -> Option<Arc<Index>> {
    let root_key = fs::canonicalize(root).ok()?;
    let before = signature(&regular(path)?);
    let cached = {
        let mut cache = INDEX_CACHE
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cache
            .iter()
            .position(|old| old.index.cache_root == root_key && old.signature == before)
            .and_then(|position| cache.remove(position))
            .map(|old| {
                let index = Arc::clone(&old.index);
                cache.push_back(old);
                index
            })
    };
    if let Some(index) = cached {
        return (!validate_dirs || index.directories.iter().all(|s| s.matches(root)))
            .then_some(index);
    }
    let (mut index, _): (Index, _) = request_file::read(path, MAX_INDEX_BYTES).ok()?;
    if index.format != INDEX_FORMAT
        || index.cache_root != root_key
        || signature(&regular(path)?) != before
        || index.entries.len() > MAX_ENTRIES
        || index.directories.len() > 1_000_000
        || !index.directories.iter().any(|s| s.path == Path::new("."))
        || index.directories.iter().any(|s| !relative(&s.path))
        || index.entries.iter().any(|e| {
            !relative(&e.metadata_path)
                || !relative(&e.file)
                || e.bbox.is_some_and(|v| v.iter().any(|n| !n.is_finite()))
        })
        || (validate_dirs && index.directories.iter().any(|s| !s.matches(root)))
    {
        return None;
    }
    index
        .entries
        .sort_by(|a, b| a.metadata_path.cmp(&b.metadata_path));
    let index = Arc::new(index);
    remember_index(Arc::clone(&index), before);
    Some(index)
}
fn atomic_json(path: &Path, data: &impl Serialize, limit: u64) -> Result<(), String> {
    if fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        return Err("GFS metadata destination is not a regular file".into());
    }
    let parent = path.parent().ok_or("GFS metadata has no parent")?;
    let bytes = serde_json::to_vec(data).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("GFS metadata exceeds byte limit".into());
    }
    let mut temporary = tempfile::Builder::new()
        .prefix(".firesky-tmp-")
        .tempfile_in(parent)
        .map_err(|e| e.to_string())?;
    temporary.write_all(&bytes).map_err(|e| e.to_string())?;
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    temporary.persist(path).map_err(|e| e.error.to_string())?;
    sync_directory(parent)
}
fn sync_directory(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        File::open(path)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}
fn rebuild_locked(root: &Path, path: &Path) -> Result<Arc<Index>, String> {
    let (files, directories) = walk(root, true)?;
    let entries = files.iter().filter_map(|p| entry(root, p)).collect();
    let index = Index {
        format: INDEX_FORMAT.into(),
        cache_root: fs::canonicalize(root).map_err(|e| e.to_string())?,
        entries,
        directories,
    };
    atomic_json(path, &index, MAX_INDEX_BYTES)?;
    let index = Arc::new(index);
    if let Some(metadata) = regular(path) {
        remember_index(Arc::clone(&index), signature(&metadata));
    }
    Ok(index)
}
fn check_cancelled_flag(cancel: Option<&AtomicBool>) -> Result<(), String> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        Err("desktop operation cancelled".into())
    } else {
        Ok(())
    }
}
fn sleep_cancellable(duration: Duration, cancel: Option<&AtomicBool>) -> Result<(), String> {
    let deadline = Instant::now() + duration;
    loop {
        check_cancelled_flag(cancel)?;
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Ok(());
        };
        if remaining.is_zero() {
            return Ok(());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    }
}
fn load_index(
    root: &Path,
    seconds: f64,
    force: bool,
    cancel: Option<&AtomicBool>,
) -> Result<Arc<Index>, String> {
    let (path, lock) = index_paths(root)?;
    if !force {
        if let Some(index) = read_index(root, &path, true) {
            return Ok(index);
        }
    }
    let _guard = Lock::acquire_checked(&lock, seconds, || check_cancelled_flag(cancel))?;
    if !force {
        if let Some(index) = read_index(root, &path, true) {
            return Ok(index);
        }
    }
    rebuild_locked(root, &path)
}

fn refresh_directory_stamps(
    root: &Path,
    existing: &[Stamp],
    target_dir: &Path,
) -> Result<Vec<Stamp>, String> {
    let mut updated = existing.to_vec();
    let mut current = Some(target_dir);
    while let Some(dir) = current {
        let stamp = Stamp::new(root, dir)?;
        match updated.binary_search_by(|s| s.path.cmp(&stamp.path)) {
            Ok(pos) => updated[pos] = stamp,
            Err(pos) => updated.insert(pos, stamp),
        }
        if dir == root {
            break;
        }
        current = dir.parent();
    }
    Ok(updated)
}

pub struct GfsClient {
    config: Config,
    cancel: Option<Arc<AtomicBool>>,
    http_client: OnceLock<Client>,
    include_sounding_levels: bool,
}
impl GfsClient {
    pub fn new(config: Config) -> Result<Self, String> {
        config.validate()?;
        let include_sounding_levels = crate::sounding::enabled(config.include_sounding_levels, false);
        Ok(Self {
            config,
            cancel: None,
            http_client: OnceLock::new(),
            include_sounding_levels,
        })
    }
    /// Interactive variant: the flag is checked inside transfer read loops so
    /// a cancelled prepare/sync releases the operation lock within ~1 MiB of
    /// progress instead of riding out a stalled multi-minute download.
    /// Callers mirror their borrowed flag into this Arc (a 100 ms scoped
    /// poller) for the duration of the download session.
    pub fn with_cancel(config: Config, cancel: Arc<AtomicBool>) -> Result<Self, String> {
        config.validate()?;
        let include_sounding_levels = crate::sounding::enabled(config.include_sounding_levels, false);
        Ok(Self {
            config,
            cancel: Some(cancel),
            http_client: OnceLock::new(),
            include_sounding_levels,
        })
    }
    pub fn with_sounding_levels(mut self, enabled: bool) -> Self {
        self.include_sounding_levels = enabled;
        self
    }

    fn request_url(
        &self,
        cycle: DateTime<Utc>,
        hour: u32,
        bbox: Option<[f64; 4]>,
        diagnostic: bool,
    ) -> Result<String, String> {
        build_url_with_sounding(
            cycle,
            hour,
            bbox,
            &self.config.resolution,
            diagnostic,
            self.include_sounding_levels,
        )
    }

    fn http_client(&self) -> Result<&Client, String> {
        if let Some(client) = self.http_client.get() {
            return Ok(client);
        }
        let client = crate::http_client::builder()
            .timeout(Duration::from_secs_f64(self.config.timeout_seconds))
            .connect_timeout(Duration::from_secs_f64(self.config.timeout_seconds))
            .redirect(reqwest::redirect::Policy::limited(10))
            .referer(false)
            .retry(reqwest::retry::never())
            .user_agent("firesky/0.1 burning-sunset-engine")
            .build()
            .map_err(|e| e.without_url().to_string())?;
        Ok(self.http_client.get_or_init(|| client))
    }
    fn check_cancelled(&self) -> Result<(), String> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            Err("desktop operation cancelled".into())
        } else {
            Ok(())
        }
    }
    fn served_bbox(&self, entry: &Entry) -> Option<[f64; 4]> {
        let stored = entry.bbox?;
        if stored[0] <= stored[1] {
            return Some(stored);
        }
        // Only wrapped entries need the URL check; read their sidecar once.
        let metadata = std::fs::read_to_string(self.config.cache_dir.join(&entry.metadata_path))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let url = metadata
            .as_ref()
            .and_then(|data| data["url"].as_str())
            .unwrap_or("");
        Some(served_extent(stored, url))
    }
    pub fn find(
        &self,
        cycle: DateTime<Utc>,
        hour: u32,
        bbox: Option<[f64; 4]>,
        url: Option<&str>,
    ) -> Result<Option<PathBuf>, String> {
        self.find_with_policy(cycle, hour, bbox, url, CacheMatchPolicy::PreferSuperset)
    }

    fn find_with_policy(
        &self,
        cycle: DateTime<Utc>,
        hour: u32,
        bbox: Option<[f64; 4]>,
        url: Option<&str>,
        policy: CacheMatchPolicy,
    ) -> Result<Option<PathBuf>, String> {
        let mut index = load_index(
            &self.config.cache_dir,
            self.config.lock_timeout_seconds,
            false,
            self.cancel.as_deref(),
        )?;
        self.find_with_index(&mut index, cycle, hour, bbox, url, policy)
    }

    /// Return `(indexed_file_count, latest_cycle_label)` directly from the
    /// cached metadata index without re-reading or hashing sidecars on disk.
    pub fn summary_from_index(&self) -> Result<(usize, Option<String>), String> {
        if !self.config.cache_dir.is_dir() {
            return Ok((0, None));
        }
        let index = load_index(
            &self.config.cache_dir,
            self.config.lock_timeout_seconds,
            false,
            self.cancel.as_deref(),
        )?;
        let latest = index
            .entries
            .iter()
            .filter_map(|entry| parse_cycle(&entry.cycle).ok())
            .max()
            .map(|cycle| cycle.format("%Y-%m-%d %HZ").to_string());
        Ok((index.entries.len(), latest))
    }

    /// Check multiple `(hour, bbox, url)` queries while loading and validating
    /// directory stamps once instead of once per forecast hour.
    pub fn find_missing_hours(
        &self,
        cycle: DateTime<Utc>,
        hours: &[u32],
        segments: &[[f64; 4]],
        diagnostic: bool,
    ) -> Result<Vec<u32>, String> {
        self.find_missing_hours_with_policy(
            cycle,
            hours,
            segments,
            diagnostic,
            CacheMatchPolicy::PreferSuperset,
        )
    }

    pub fn find_missing_hours_strict(
        &self,
        cycle: DateTime<Utc>,
        hours: &[u32],
        segments: &[[f64; 4]],
        diagnostic: bool,
    ) -> Result<Vec<u32>, String> {
        self.find_missing_hours_with_policy(
            cycle,
            hours,
            segments,
            diagnostic,
            CacheMatchPolicy::ExactOrSuperset,
        )
    }

    fn find_missing_hours_with_policy(
        &self,
        cycle: DateTime<Utc>,
        hours: &[u32],
        segments: &[[f64; 4]],
        diagnostic: bool,
        policy: CacheMatchPolicy,
    ) -> Result<Vec<u32>, String> {
        let mut index = load_index(
            &self.config.cache_dir,
            self.config.lock_timeout_seconds,
            false,
            self.cancel.as_deref(),
        )?;
        let mut missing = Vec::new();
        for &hour in hours {
            let mut covered = true;
            for &part in segments {
                let url = self.request_url(cycle, hour, Some(part), diagnostic)?;
                if self
                    .find_with_index(&mut index, cycle, hour, Some(part), Some(&url), policy)?
                    .is_none()
                {
                    covered = false;
                    break;
                }
            }
            if !covered {
                missing.push(hour);
            }
        }
        Ok(missing)
    }

    fn find_with_index(
        &self,
        index: &mut Arc<Index>,
        cycle: DateTime<Utc>,
        hour: u32,
        bbox: Option<[f64; 4]>,
        url: Option<&str>,
        policy: CacheMatchPolicy,
    ) -> Result<Option<PathBuf>, String> {
        let bbox = bbox
            .map(|b| canonical_bbox(b, &self.config.resolution))
            .transpose()?;
        let key = cycle_key(cycle);
        let requested_schema = url.map(schema);
        for attempt in 0..2 {
            let mut stale = false;
            let mut fallback_file: Option<PathBuf> = None;
            for entry in &index.entries {
                if entry.cycle != key || entry.forecast_hour != i64::from(hour) {
                    continue;
                }
                let path = self.config.cache_dir.join(&entry.metadata_path);
                if regular(&path)
                    .is_none_or(|m| signature(&m) != (entry.metadata_size, entry.metadata_mtime_ns))
                {
                    stale = true;
                    break;
                }
                let mut file = path.parent().unwrap().join(&entry.file);
                if !file.exists() {
                    file = self.config.cache_dir.join(&entry.file);
                }
                if !nonempty(&file) {
                    continue;
                }
                let (matched_primary, matched_fallback) =
                    match (policy, requested_schema.as_deref()) {
                        (_, None) => (true, false),
                        (CacheMatchPolicy::ExactOrSuperset, Some(s)) => {
                            (schema_contains(&entry.request_schema, s), false)
                        }
                        (CacheMatchPolicy::PreferSuperset, Some(s)) => {
                            if schema_contains(&entry.request_schema, s) {
                                (true, false)
                            } else if schema_matches_without_optional_sounding(
                                &entry.request_schema,
                                s,
                            ) {
                                (false, true)
                            } else {
                                (false, false)
                            }
                        }
                        (CacheMatchPolicy::ExactLegacyOnly, Some(s)) => {
                            let matched = schema_contains(&entry.request_schema, s)
                                && entry
                                    .request_schema
                                    .binary_search(&("lev_2_m_above_ground".into(), "on".into()))
                                    .is_err();
                            (matched, false)
                        }
                    };
                if !matched_primary && !matched_fallback {
                    continue;
                }
                // Coverage uses the as-served extent: legacy metadata stored
                // wrapped bboxes for NOMADS 0..360 downloads, which must not
                // satisfy ordinary requests they do not physically cover.
                let outer = self.served_bbox(entry);
                let covered = if entry.global_cache {
                    entry.bbox == Some([-180.0, 180.0, 90.0, -90.0]) && entry.spatially_unbounded
                } else if let (Some(outer), Some(inner)) = (outer, bbox) {
                    bbox_covers(outer, inner)
                } else {
                    false
                };
                if !covered {
                    continue;
                }
                if matched_primary {
                    return Ok(Some(file));
                }
                if fallback_file.is_none() {
                    fallback_file = Some(file);
                }
            }
            if stale && attempt == 0 {
                *index = load_index(
                    &self.config.cache_dir,
                    self.config.lock_timeout_seconds,
                    true,
                    self.cancel.as_deref(),
                )?;
            } else {
                return Ok(if matches!(
                    policy,
                    CacheMatchPolicy::ExactOrSuperset | CacheMatchPolicy::ExactLegacyOnly
                ) {
                    None
                } else {
                    fallback_file
                });
            }
        }
        Ok(None)
    }
    pub fn resolve(
        &self,
        cycle: DateTime<Utc>,
        hour: u32,
        bbox: Option<[f64; 4]>,
        diagnostic: bool,
        allow_download: bool,
    ) -> Result<Option<Value>, String> {
        self.resolve_with(cycle, hour, bbox, diagnostic, allow_download, |url, part| {
            self.download(url, Some(cycle), Some(hour), part)
        })
    }

    fn resolve_with(
        &self,
        cycle: DateTime<Utc>,
        hour: u32,
        bbox: Option<[f64; 4]>,
        diagnostic: bool,
        allow_download: bool,
        mut download_fn: impl FnMut(&str, Option<[f64; 4]>) -> Result<Value, String>,
    ) -> Result<Option<Value>, String> {
        let url = self.request_url(cycle, hour, bbox, diagnostic)?;
        let initial_policy = if allow_download {
            CacheMatchPolicy::ExactOrSuperset
        } else {
            CacheMatchPolicy::PreferSuperset
        };
        if let Some(path) = self.find_with_policy(cycle, hour, bbox, Some(&url), initial_policy)? {
            return Ok(Some(json!({
                "path": path,
                "status": "covering_cache",
                "url": url,
                "content_verified": false,
            })));
        }
        if !allow_download {
            return Ok(None);
        }
        match download_fn(&url, bbox) {
            Ok(row) => Ok(Some(row)),
            Err(error) => {
                self.check_cancelled()?;
                if is_cancelled_error(&error) {
                    return Err(error);
                }
                if let Some(path) = self.find_with_policy(
                    cycle,
                    hour,
                    bbox,
                    Some(&url),
                    CacheMatchPolicy::PreferSuperset,
                )? {
                    return Ok(Some(json!({
                        "path": path,
                        "status": "covering_cache",
                        "url": url,
                        "content_verified": false,
                    })));
                }
                Err(error)
            }
        }
    }

    /// Resolve every longitude segment of a possibly wrapped bbox. Wrapped
    /// requests are split so each NOMADS download covers exactly the span it
    /// is asked for; ordinary bboxes keep the single-URL `resolve` contract.
    pub fn resolve_parts(
        &self,
        cycle: DateTime<Utc>,
        hour: u32,
        bbox: Option<[f64; 4]>,
        diagnostic: bool,
        allow_download: bool,
    ) -> Result<Vec<Value>, String> {
        self.resolve_parts_with(cycle, hour, bbox, diagnostic, allow_download, |url, part| {
            self.download(url, Some(cycle), Some(hour), part)
        })
    }

    fn resolve_parts_with(
        &self,
        cycle: DateTime<Utc>,
        hour: u32,
        bbox: Option<[f64; 4]>,
        diagnostic: bool,
        allow_download: bool,
        mut download_fn: impl FnMut(&str, Option<[f64; 4]>) -> Result<Value, String>,
    ) -> Result<Vec<Value>, String> {
        let Some(bbox) = bbox else {
            return Ok(
                match self.resolve_with(cycle, hour, None, diagnostic, allow_download, download_fn)? {
                    Some(row) => vec![row],
                    None => vec![],
                },
            );
        };
        let parts = request_bboxes(bbox, &self.config.resolution)?;
        if parts.len() == 1 {
            return Ok(
                match self.resolve_with(
                    cycle,
                    hour,
                    Some(parts[0]),
                    diagnostic,
                    allow_download,
                    download_fn,
                )? {
                    Some(row) => vec![row],
                    None => vec![],
                },
            );
        }
        let mut sounding_urls = Vec::with_capacity(parts.len());
        let mut legacy_urls = Vec::with_capacity(parts.len());
        for &part in &parts {
            sounding_urls.push(build_url_with_sounding(
                cycle,
                hour,
                Some(part),
                &self.config.resolution,
                diagnostic,
                true,
            )?);
            legacy_urls.push(build_url_with_sounding(
                cycle,
                hour,
                Some(part),
                &self.config.resolution,
                diagnostic,
                false,
            )?);
        }
        let mut index = load_index(
            &self.config.cache_dir,
            self.config.lock_timeout_seconds,
            false,
            self.cancel.as_deref(),
        )?;
        let try_uniform_cache = |index: &mut Arc<Index>,
                                 urls: &[String],
                                 policy: CacheMatchPolicy|
         -> Result<Option<Vec<Value>>, String> {
            let mut rows = Vec::with_capacity(parts.len());
            for (&part, url) in parts.iter().zip(urls) {
                let Some(path) =
                    self.find_with_index(index, cycle, hour, Some(part), Some(url), policy)?
                else {
                    return Ok(None);
                };
                rows.push(json!({
                    "path": path,
                    "status": "covering_cache",
                    "url": url,
                    "content_verified": false,
                }));
            }
            Ok(Some(rows))
        };
        if !allow_download {
            if let Some(rows) =
                try_uniform_cache(&mut index, &sounding_urls, CacheMatchPolicy::ExactOrSuperset)?
            {
                return Ok(rows);
            }
            return Ok(try_uniform_cache(
                &mut index,
                &legacy_urls,
                CacheMatchPolicy::ExactLegacyOnly,
            )?
            .unwrap_or_default());
        }
        if !self.include_sounding_levels {
            if let Some(rows) = try_uniform_cache(
                &mut index,
                &legacy_urls,
                CacheMatchPolicy::ExactLegacyOnly,
            )? {
                return Ok(rows);
            }
            if let Some(rows) =
                try_uniform_cache(&mut index, &sounding_urls, CacheMatchPolicy::ExactOrSuperset)?
            {
                return Ok(rows);
            }
            let mut rows = Vec::with_capacity(parts.len());
            for (&part, url) in parts.iter().zip(&legacy_urls) {
                if let Some(path) = self.find_with_index(
                    &mut index,
                    cycle,
                    hour,
                    Some(part),
                    Some(url),
                    CacheMatchPolicy::ExactLegacyOnly,
                )? {
                    rows.push(json!({
                        "path": path,
                        "status": "covering_cache",
                        "url": url,
                        "content_verified": false,
                    }));
                    continue;
                }
                rows.push(download_fn(url, Some(part))?);
            }
            return Ok(rows);
        }
        let mut rows = Vec::with_capacity(parts.len());
        let mut download_error: Option<String> = None;
        for (&part, url) in parts.iter().zip(&sounding_urls) {
            if let Some(path) = self.find_with_index(
                &mut index,
                cycle,
                hour,
                Some(part),
                Some(url),
                CacheMatchPolicy::ExactOrSuperset,
            )? {
                rows.push(json!({
                    "path": path,
                    "status": "covering_cache",
                    "url": url,
                    "content_verified": false,
                }));
                continue;
            }
            match download_fn(url, Some(part)) {
                Ok(row) => rows.push(row),
                Err(error) => {
                    self.check_cancelled()?;
                    if is_cancelled_error(&error) {
                        return Err(error);
                    }
                    download_error = Some(error);
                    break;
                }
            }
        }
        let Some(error) = download_error else {
            return Ok(rows);
        };
        index = load_index(
            &self.config.cache_dir,
            self.config.lock_timeout_seconds,
            false,
            self.cancel.as_deref(),
        )?;
        try_uniform_cache(&mut index, &legacy_urls, CacheMatchPolicy::ExactLegacyOnly)?
            .ok_or(error)
    }
    fn target(&self, url: &str, cycle: Option<DateTime<Utc>>) -> PathBuf {
        let digest: String = Sha256::digest(url.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut directory = self.config.cache_dir.clone();
        if let Some(cycle) = cycle {
            directory.push(cycle.format("%Y-%m-%d").to_string());
            directory.push(cycle.format("%HZ").to_string());
            if let Some(region) = &self.config.region {
                directory.push(region);
            }
            directory.push(&self.config.resolution);
        } else {
            directory.push("undated");
        }
        directory.join(format!("{}.grib2", &digest[..20]))
    }
    fn metadata(
        &self,
        path: &Path,
        url: &str,
        cycle: Option<DateTime<Utc>>,
        hour: Option<u32>,
        bbox: Option<[f64; 4]>,
    ) -> Result<(), String> {
        let (Some(cycle), Some(hour)) = (cycle, hour) else {
            return Ok(());
        };
        let mut data = json!({"model":"gfs","cycle":cycle_key(cycle),"forecast_hour":hour,
            "file":path.file_name().unwrap().to_string_lossy(),"url":url});
        data["bbox"] = json!(bbox.unwrap_or([-180.0, 180.0, 90.0, -90.0]));
        if bbox.is_none() {
            data["global"] = json!(true);
        }
        let (index_path, lock_path) = index_paths(&self.config.cache_dir)?;
        let _guard = Lock::acquire_checked(&lock_path, self.config.lock_timeout_seconds, || {
            self.check_cancelled()
        })?;
        let metadata_path = path.with_extension("grib2.json");
        atomic_json(&metadata_path, &data, MAX_METADATA_BYTES)?;
        if index_path.is_file() {
            let root = &self.config.cache_dir;
            if let (Some(previous), Some(new)) = (
                read_index(root, &index_path, false),
                entry(root, &metadata_path),
            ) {
                let mut entries = previous.entries.clone();
                match entries.binary_search_by(|e| e.metadata_path.cmp(&new.metadata_path)) {
                    Ok(position) => entries[position] = new,
                    Err(position) => entries.insert(position, new),
                }
                if entries.len() > MAX_ENTRIES {
                    return Err("GFS metadata index exceeds 100000 entries".into());
                }
                let directories = if let Some(parent) = metadata_path.parent() {
                    refresh_directory_stamps(root, &previous.directories, parent)
                        .unwrap_or_else(|_| Vec::new())
                } else {
                    Vec::new()
                };
                let directories = if directories.iter().any(|s| s.path == Path::new(".")) {
                    directories
                } else {
                    walk(root, false)?.1
                };
                let index = Arc::new(Index {
                    format: INDEX_FORMAT.into(),
                    cache_root: previous.cache_root.clone(),
                    entries,
                    directories,
                });
                atomic_json(&index_path, index.as_ref(), MAX_INDEX_BYTES)?;
                if let Some(metadata) = regular(&index_path) {
                    remember_index(index, signature(&metadata));
                }
            } else {
                rebuild_locked(root, &index_path)?;
            }
        }
        Ok(())
    }
    pub fn download(
        &self,
        url: &str,
        cycle: Option<DateTime<Utc>>,
        hour: Option<u32>,
        bbox: Option<[f64; 4]>,
    ) -> Result<Value, String> {
        let parsed = Url::parse(url).map_err(|_| "invalid GFS HTTP URL")?;
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.fragment().is_some()
        {
            return Err("GFS downloads require HTTP(S), without credentials or fragments".into());
        }
        let bbox = bbox
            .map(|b| canonical_bbox(b, &self.config.resolution))
            .transpose()?;
        let target = self.target(url, cycle);
        let parent = target.parent().unwrap();
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        if nonempty(&target) {
            self.metadata(&target, url, cycle, hour, bbox)?;
            return Ok(json!({"path":target,"status":"exact_cache","content_verified":false}));
        }
        let _guard = Lock::acquire_checked(
            &target.with_extension("grib2.lock"),
            self.config.lock_timeout_seconds,
            || self.check_cancelled(),
        )?;
        if nonempty(&target) {
            self.metadata(&target, url, cycle, hour, bbox)?;
            return Ok(json!({"path":target,"status":"exact_cache","content_verified":false}));
        }
        if fs::symlink_metadata(&target).is_ok_and(|m| !m.file_type().is_file()) {
            return Err("GFS destination is not a regular file".into());
        }
        let client = self.http_client()?;
        let mut last_error = String::new();
        for attempt in 1..=self.config.download_attempts {
            self.check_cancelled()?;
            let mut temporary = tempfile::Builder::new()
                .prefix(".firesky-tmp-")
                .tempfile_in(parent)
                .map_err(|e| e.to_string())?;
            match download_once(&client, &parsed, &mut temporary, self.cancel.as_deref()) {
                Ok(identity) => {
                    if nonempty(&target) {
                        self.metadata(&target, url, cycle, hour, bbox)?;
                        return Ok(
                            json!({"path":target,"status":"exact_cache","content_verified":false}),
                        );
                    }
                    // Empty cache placeholders are replaceable; nonempty files
                    // are never overwritten. The per-target lock spans publish.
                    if target.exists() {
                        fs::remove_file(&target).map_err(|e| {
                            format!("gfs: remove stale placeholder {}: {e}", target.display())
                        })?;
                    }
                    temporary
                        .persist_noclobber(&target)
                        .map_err(|e| format!("gfs: persist {}: {e}", target.display()))?;
                    sync_directory(parent)?;
                    self.metadata(&target, url, cycle, hour, bbox)?;
                    return Ok(
                        json!({"path":target,"status":"downloaded","identity":identity,
                        "content_verified":true,"verification":"length-and-GRIB-boundary-markers",
                        "model_fields_validated":false,"attempts":attempt}),
                    );
                }
                Err(error) => last_error = error,
            }
            drop(temporary);
            if attempt < self.config.download_attempts {
                let backoff = Duration::from_secs((1_u64 << (attempt - 1).min(4)).min(12));
                sleep_cancellable(backoff, self.cancel.as_deref())?;
            }
        }
        Err(format!(
            "GFS download failed after {} attempts: {last_error}",
            self.config.download_attempts
        ))
    }
}

fn download_once(
    client: &Client,
    url: &Url,
    temporary: &mut tempfile::NamedTempFile,
    cancel: Option<&AtomicBool>,
) -> Result<Value, String> {
    let check = || -> Result<(), String> {
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            Err("desktop operation cancelled".into())
        } else {
            Ok(())
        }
    };
    check()?;
    let mut response = client
        .get(url.clone())
        .header("Accept-Encoding", "identity")
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.without_url().to_string())?;
    let expected = response
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if expected.is_some_and(|v| v > MAX_DOWNLOAD) {
        return Err("GFS response exceeds 512 MiB".into());
    }
    let mut buffer = vec![0; 1024 * 1024];
    let mut bytes = 0_u64;
    let mut hash = Sha256::new();
    loop {
        check()?;
        let count = response
            .read(&mut buffer)
            .map_err(|e| format!("GFS response read: {e}"))?;
        if count == 0 {
            break;
        }
        bytes += count as u64;
        if bytes > MAX_DOWNLOAD {
            return Err("GFS response exceeds 512 MiB".into());
        }
        temporary
            .write_all(&buffer[..count])
            .map_err(|e| e.to_string())?;
        hash.update(&buffer[..count]);
    }
    if expected.is_some_and(|v| v != bytes) {
        return Err("incomplete GFS response length".into());
    }
    if bytes < 16 {
        return Err("GFS response is too small".into());
    }
    temporary
        .seek(SeekFrom::Start(0))
        .map_err(|e| e.to_string())?;
    let mut marker = [0; 4];
    temporary
        .read_exact(&mut marker)
        .map_err(|e| e.to_string())?;
    if marker != *b"GRIB" {
        return Err("GFS response is not a GRIB file".into());
    }
    temporary
        .seek(SeekFrom::End(-4))
        .map_err(|e| e.to_string())?;
    temporary
        .read_exact(&mut marker)
        .map_err(|e| e.to_string())?;
    if marker != *b"7777" {
        return Err("GFS response has no GRIB end marker".into());
    }
    temporary.as_file().sync_all().map_err(|e| e.to_string())?;
    Ok(
        json!({"bytes":bytes, "sha256":hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()}),
    )
}

pub fn execute(params: Params) -> Result<Value, String> {
    execute_cancellable(params, &AtomicBool::new(false))
}

pub fn execute_cancellable(params: Params, cancel: &AtomicBool) -> Result<Value, String> {
    check_cancelled_flag(Some(cancel))?;
    let started = Instant::now();
    let cycle = params.cycle_utc.as_deref().map(parse_cycle).transpose()?;
    let required_cycle = || cycle.ok_or_else(|| "GFS operation requires cycle_utc".to_string());
    let hour = || {
        params
            .forecast_hour
            .ok_or_else(|| "GFS operation requires forecast_hour".to_string())
    };
    if matches!(params.operation, Operation::Url) {
        let bbox = params
            .bbox
            .map(|b| canonical_bbox(b, &params.resolution))
            .transpose()?;
        return Ok(
            json!({"url":build_url_with_sounding(required_cycle()?,hour()?,bbox,&params.resolution,params.include_diagnostic_fields,crate::sounding::enabled(params.include_sounding_levels, true))?,
            "bbox":bbox}),
        );
    }
    let config = Config {
        cache_dir: params.cache_dir.ok_or("GFS operation requires cache_dir")?,
        resolution: params.resolution,
        region: params.region,
        timeout_seconds: params.timeout_seconds,
        lock_timeout_seconds: params.lock_timeout_seconds,
        download_attempts: params.download_attempts,
        include_sounding_levels: params.include_sounding_levels,
    };
    let result = crate::cancel_scope::with_shared_cancel(cancel, |shared| {
        let client = GfsClient::with_cancel(config, shared)?.with_sounding_levels(
            crate::sounding::enabled(params.include_sounding_levels, true),
        );
        match params.operation {
            Operation::Url => unreachable!(),
            Operation::Find => Ok(
                json!({"path":client.find(required_cycle()?,hour()?,params.bbox,params.url.as_deref())?}),
            ),
            Operation::Download => client.download(
                params.url.as_deref().ok_or("download requires url")?,
                cycle,
                params.forecast_hour,
                params.bbox,
            ),
            Operation::Resolve => {
                let hours = params
                    .forecast_hours
                    .ok_or("resolve requires forecast_hours")?;
                if hours.is_empty() || hours.len() > 64 || hours.windows(2).any(|v| v[0] >= v[1]) {
                    return Err("GFS hours must be 1..64 unique ascending integers".into());
                }
                let mut files = Vec::new();
                let mut missing = Vec::new();
                for hour in hours {
                    check_cancelled_flag(Some(cancel))?;
                    let resolved = client.resolve_parts(
                        required_cycle()?,
                        hour,
                        params.bbox,
                        params.include_diagnostic_fields,
                        params.allow_download,
                    )?;
                    if resolved.is_empty() {
                        missing.push(hour);
                    } else {
                        for mut file in resolved {
                            file["hour"] = json!(hour);
                            files.push(file);
                        }
                    }
                }
                Ok(json!({"files":files,"missing_hours":missing,"complete":missing.is_empty()}))
            }
        }
    })?;
    let mut result = result;
    result["elapsed_ms"] = json!(started.elapsed().as_secs_f64() * 1000.0);
    result["contract"] = json!("rust-gfs-data-v1");
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::{bbox_covers, canonical_bbox};

    #[test]
    fn wrapped_request_uses_nomads_0_360_interval() {
        use super::build_url;
        use chrono::TimeZone;
        let cycle = chrono::Utc
            .with_ymd_and_hms(2026, 11, 13, 12, 0, 0)
            .unwrap();
        // Hangzhou 2000 km point domain: wrapped in [-180,180].
        let url = build_url(
            cycle,
            20,
            Some([99.25, -168.75, 48.5, 12.25]),
            "0p25",
            false,
        )
        .unwrap();
        assert!(url.contains("leftlon=99.250"), "{url}");
        assert!(url.contains("rightlon=191.250"), "{url}");
        // Ordinary western-hemisphere request keeps both values in 0..360.
        let url = build_url(cycle, 20, Some([-100.0, -80.0, 40.0, 20.0]), "0p25", false).unwrap();
        assert!(url.contains("leftlon=260.000"), "{url}");
        assert!(url.contains("rightlon=280.000"), "{url}");
    }

    #[test]
    fn wrapped_request_bboxes_split_into_two_ordinary_segments() {
        use super::{build_urls, request_bboxes};
        use chrono::TimeZone;
        let cycle = chrono::Utc
            .with_ymd_and_hms(2026, 11, 13, 12, 0, 0)
            .unwrap();
        let parts = request_bboxes([51.75, -170.75, 78.25, -6.25], "0p25").unwrap();
        assert_eq!(
            parts,
            vec![
                [51.75, 180.0, 78.25, -6.25],
                [-180.0, -170.75, 78.25, -6.25]
            ]
        );
        let urls = build_urls(
            cycle,
            20,
            Some([51.75, -170.75, 78.25, -6.25]),
            "0p25",
            false,
        )
        .unwrap();
        assert_eq!(urls.len(), 2);
        assert!(urls[0].contains("leftlon=51.750") && urls[0].contains("rightlon=180.000"));
        assert!(urls[1].contains("leftlon=180.000") && urls[1].contains("rightlon=189.250"));
        // Ordinary bboxes keep a single request.
        assert_eq!(
            request_bboxes([99.25, 141.25, 48.5, 12.25], "0p25").unwrap(),
            vec![[99.25, 141.25, 48.5, 12.25]]
        );
    }

    #[test]
    fn served_extent_recovers_trans_antimeridian_span() {
        use super::served_extent;
        let url = "https://nomads.ncep.noaa.gov/cgi-bin/filter_gfs_0p25.pl?file=gfs.t12z.pgrb2.0p25.f020&leftlon=26.750&rightlon=191.250&toplat=78.250&bottomlat=-6.250";
        let stored = [26.75, -168.75, 78.25, -6.25];
        assert_eq!(served_extent(stored, url), [26.75, 191.25, 78.25, -6.25]);
        // A request crossing the antimeridian is NOT covered by the served
        // 26.75..191.25 span (its -180..-170 part lives at 180..190 only
        // partially); the old wrapped-bbox logic wrongly accepted it.
        assert!(!bbox_covers(
            served_extent(stored, url),
            [170.0, -170.0, 40.0, 20.0]
        ));
        // The China-side request IS physically covered and may be reused.
        assert!(bbox_covers(
            served_extent(stored, url),
            [99.25, 141.25, 48.5, 12.25]
        ));
        // Without a matching URL the stored bbox is kept unchanged.
        assert_eq!(served_extent(stored, ""), stored);
        // Ordinary entries pass through untouched.
        let ordinary = [99.25, 141.25, 48.5, 12.0];
        assert_eq!(served_extent(ordinary, url), ordinary);
    }

    #[test]
    fn cancelled_transfer_stops_before_first_byte() {
        use super::download_once;
        use std::sync::atomic::AtomicBool;
        let cancel = AtomicBool::new(true);
        let client = reqwest::blocking::Client::new();
        let url = reqwest::Url::parse("https://nomads.example.invalid/test.grib2").unwrap();
        let mut temporary = tempfile::NamedTempFile::new().unwrap();
        let started = std::time::Instant::now();
        let error = download_once(&client, &url, &mut temporary, Some(&cancel)).unwrap_err();
        assert!(error.contains("cancelled"), "{error}");
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn canonical_bbox_preserves_wrapped_longitude_order() {
        assert_eq!(
            canonical_bbox([170.01, -170.01, 10.01, -10.01], "0p25").unwrap(),
            [170.0, -170.0, 10.25, -10.25]
        );
    }

    #[test]
    fn wrapped_cache_coverage_does_not_expand_to_global() {
        assert!(bbox_covers(
            [170.0, -170.0, 20.0, -20.0],
            [175.0, -175.0, 10.0, -10.0]
        ));
        assert!(bbox_covers(
            [-180.0, 180.0, 90.0, -90.0],
            [175.0, -175.0, 10.0, -10.0]
        ));
        assert!(!bbox_covers(
            [170.0, -170.0, 20.0, -20.0],
            [160.0, 170.0, 10.0, -10.0]
        ));
    }

    #[test]
    fn summary_from_index_reports_count_and_latest_cycle_label() {
        use super::{Config, GfsClient};
        let dir = tempfile::tempdir().unwrap();
        let missing_dir = dir.path().join("absent");
        let empty_client = GfsClient::new(Config {
            cache_dir: missing_dir.clone(),
            resolution: "0p25".into(),
            region: None,
            timeout_seconds: 10.0,
            lock_timeout_seconds: 10.0,
            download_attempts: 1,
            include_sounding_levels: None,
        })
        .unwrap();
        assert_eq!(empty_client.summary_from_index().unwrap(), (0, None));
        assert!(!missing_dir.exists());

        let cache = dir.path().join("gfs");
        std::fs::create_dir_all(&cache).unwrap();
        for (name, cycle, hour) in [
            ("a.grib2", "2026-11-21T06:00:00Z", 6),
            ("b.grib2", "2026-11-22T12:00:00Z", 12),
        ] {
            let grib = cache.join(name);
            std::fs::write(&grib, b"GRIB12347777").unwrap();
            std::fs::write(
                grib.with_extension("grib2.json"),
                serde_json::json!({
                    "cycle": cycle,
                    "forecast_hour": hour,
                    "file": name,
                    "bbox": [70.0, 140.0, 55.0, 15.0],
                    "url": "https://nomads.ncep.noaa.gov/cgi-bin/filter_gfs_0p25.pl?file=x"
                })
                .to_string(),
            )
            .unwrap();
        }
        let client = GfsClient::new(Config {
            cache_dir: cache,
            resolution: "0p25".into(),
            region: None,
            timeout_seconds: 10.0,
            lock_timeout_seconds: 10.0,
            download_attempts: 1,
            include_sounding_levels: None,
        })
        .unwrap();
        assert_eq!(
            client.summary_from_index().unwrap(),
            (2, Some("2026-11-22 12Z".to_string()))
        );
    }

    #[test]
    fn cancelled_download_aborts_while_waiting_on_cache_lock() {
        use super::{Config, GfsClient};
        use std::sync::{atomic::AtomicBool, Arc};

        let dir = tempfile::tempdir().unwrap();
        let url = "https://nomads.example.invalid/cgi-bin/filter_gfs_0p25.pl?file=test";
        let cancel = Arc::new(AtomicBool::new(false));
        let client = GfsClient::with_cancel(
            Config {
                cache_dir: dir.path().to_path_buf(),
                resolution: "0p25".into(),
                region: None,
                timeout_seconds: 5.0,
                lock_timeout_seconds: 30.0,
                download_attempts: 1,
                include_sounding_levels: None,
            },
            cancel.clone(),
        )
        .unwrap();
        let target = client.target(url, None);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        let lock_path = target.with_extension("grib2.lock");
        let _held = crate::cache_lock::Lock::acquire(&lock_path, 1.0).unwrap();

        let cancel_trigger = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(80));
            cancel_trigger.store(true, std::sync::atomic::Ordering::Release);
        });

        let started = std::time::Instant::now();
        let err = client.download(url, None, None, None).unwrap_err();
        assert!(err.contains("cancelled"), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn retry_backoff_sleep_aborts_promptly_when_cancelled() {
        use super::sleep_cancellable;
        use std::sync::{atomic::AtomicBool, Arc};
        use std::time::{Duration, Instant};

        let cancel = Arc::new(AtomicBool::new(false));
        let trigger = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            trigger.store(true, std::sync::atomic::Ordering::Release);
        });

        let started = Instant::now();
        let err = sleep_cancellable(Duration::from_secs(10), Some(cancel.as_ref())).unwrap_err();
        assert!(err.contains("cancelled"), "{err}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn execute_cancellable_stops_immediately_when_cancelled() {
        use super::{execute_cancellable, Params};
        use std::sync::atomic::AtomicBool;
        let dir = tempfile::tempdir().unwrap();
        let params: Params = serde_json::from_value(serde_json::json!({
            "operation": "resolve",
            "cache_dir": dir.path(),
            "cycle_utc": "2026-11-11T00:00:00Z",
            "forecast_hours": [3],
            "allow_download": true
        }))
        .unwrap();
        let err = execute_cancellable(params, &AtomicBool::new(true)).unwrap_err();
        assert!(err.contains("cancelled"), "{err}");
    }
    #[test]
    fn sounding_url_adds_optional_levels_without_changing_scoring_axis() {
        use super::{build_url, build_url_with_sounding, parse_cycle};
        let cycle = parse_cycle("2026-12-01T00:00:00Z").unwrap();
        let url = build_url_with_sounding(cycle, 9, None, "0p25", false, true).unwrap();
        let query: std::collections::BTreeMap<_, _> = reqwest::Url::parse(&url)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        for level in crate::native::gfs::SOUNDING_EXTRA_LEVELS {
            assert_eq!(query[&format!("lev_{level}_mb")], "on");
        }
        assert_eq!(query["lev_2_m_above_ground"], "on");
        assert_eq!(query["lev_10_m_above_ground"], "on");
        assert_eq!(crate::native::gfs::PRESSURE_LEVELS.len(), 11);
        let legacy = build_url(cycle, 9, None, "0p25", false).unwrap();
        assert!(!legacy.contains("lev_100_mb"));
        assert!(!legacy.contains("lev_2_m_above_ground"));
    }

    #[test]
    fn sounding_and_legacy_schemas_reuse_each_other_with_superset_preference() {
        use super::{build_url_with_sounding, parse_cycle, Config, GfsClient};
        let dir = tempfile::tempdir().unwrap();
        let cycle = parse_cycle("2026-12-07T00:00:00Z").unwrap();
        let bbox = [100.0, 130.0, 40.0, 20.0];
        let legacy_url =
            build_url_with_sounding(cycle, 9, Some(bbox), "0p25", false, false).unwrap();
        let sounding_url =
            build_url_with_sounding(cycle, 9, Some(bbox), "0p25", false, true).unwrap();

        // 1. Legacy cached file satisfies both legacy and sounding lookups.
        let legacy_grib = dir.path().join("a_legacy.grib2");
        std::fs::write(&legacy_grib, b"GRIB12347777").unwrap();
        std::fs::write(
            legacy_grib.with_extension("grib2.json"),
            serde_json::json!({
                "cycle": "2026-12-07T00:00:00Z",
                "forecast_hour": 9,
                "file": "a_legacy.grib2",
                "bbox": bbox,
                "url": legacy_url,
            })
            .to_string(),
        )
        .unwrap();
        let client = GfsClient::new(Config {
            cache_dir: dir.path().to_path_buf(),
            resolution: "0p25".into(),
            region: None,
            timeout_seconds: 10.0,
            lock_timeout_seconds: 10.0,
            download_attempts: 1,
            include_sounding_levels: None,
        })
        .unwrap();
        assert_eq!(
            client
                .find(cycle, 9, Some(bbox), Some(&sounding_url))
                .unwrap(),
            Some(legacy_grib.clone())
        );

        // 2. When a sounding-superset file is also present, sounding lookup
        // prefers it, and legacy lookup also accepts the superset.
        let sounding_grib = dir.path().join("b_sounding.grib2");
        std::fs::write(&sounding_grib, b"GRIB56787777").unwrap();
        std::fs::write(
            sounding_grib.with_extension("grib2.json"),
            serde_json::json!({
                "cycle": "2026-12-07T00:00:00Z",
                "forecast_hour": 9,
                "file": "b_sounding.grib2",
                "bbox": bbox,
                "url": sounding_url,
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            client
                .find(cycle, 9, Some(bbox), Some(&sounding_url))
                .unwrap(),
            Some(sounding_grib.clone())
        );
        std::fs::remove_file(&legacy_grib).unwrap();
        assert_eq!(
            client
                .find(cycle, 9, Some(bbox), Some(&legacy_url))
                .unwrap(),
            Some(sounding_grib)
        );
    }

    #[test]
    fn resolve_upgrades_legacy_cache_when_allowed_and_falls_back_unless_cancelled() {
        use super::{build_url_with_sounding, parse_cycle, request_bboxes, Config, GfsClient};
        let dir = tempfile::tempdir().unwrap();
        let cycle = parse_cycle("2026-12-07T00:00:00Z").unwrap();
        let bbox = [100.0, 130.0, 40.0, 20.0];
        let legacy_url =
            build_url_with_sounding(cycle, 9, Some(bbox), "0p25", false, false).unwrap();
        let sounding_url =
            build_url_with_sounding(cycle, 9, Some(bbox), "0p25", false, true).unwrap();

        let legacy_grib = dir.path().join("legacy.grib2");
        std::fs::write(&legacy_grib, b"GRIB12347777").unwrap();
        std::fs::write(
            legacy_grib.with_extension("grib2.json"),
            serde_json::json!({
                "cycle": "2026-12-07T00:00:00Z",
                "forecast_hour": 9,
                "file": "legacy.grib2",
                "bbox": bbox,
                "url": legacy_url,
            })
            .to_string(),
        )
        .unwrap();

        let parsed_cfg: Config = serde_json::from_value(serde_json::json!({
            "cache_dir": dir.path(),
        }))
        .unwrap();
        assert_eq!(parsed_cfg.include_sounding_levels, None);

        let sounding_client = GfsClient::new(Config {
            cache_dir: dir.path().to_path_buf(),
            resolution: "0p25".into(),
            region: None,
            timeout_seconds: 10.0,
            lock_timeout_seconds: 10.0,
            download_attempts: 1,
            include_sounding_levels: Some(true),
        })
        .unwrap();

        // Offline resolve accepts legacy cache without downloading.
        let offline = sounding_client
            .resolve_with(cycle, 9, Some(bbox), false, false, |_, _| {
                panic!("offline resolve must not download")
            })
            .unwrap()
            .unwrap();
        assert_eq!(offline["path"], legacy_grib.to_string_lossy().as_ref());

        // Online resolve attempts upgrade when only legacy exists and propagates cancellation.
        let cancel_err = sounding_client
            .resolve_with(cycle, 9, Some(bbox), false, true, |url, _| {
                assert_eq!(url, sounding_url);
                Err("desktop operation cancelled".into())
            })
            .unwrap_err();
        assert!(cancel_err.contains("cancelled"));

        // Non-cancelled download failure falls back to legacy cache.
        let fallback = sounding_client
            .resolve_with(cycle, 9, Some(bbox), false, true, |_, _| {
                Err("upstream timeout".into())
            })
            .unwrap()
            .unwrap();
        assert_eq!(fallback["path"], legacy_grib.to_string_lossy().as_ref());

        // Successful download upgrades to sounding cache and skips download thereafter.
        let upgraded_grib = dir.path().join("sounding.grib2");
        std::fs::write(&upgraded_grib, b"GRIB99997777").unwrap();
        std::fs::write(
            upgraded_grib.with_extension("grib2.json"),
            serde_json::json!({
                "cycle": "2026-12-07T00:00:00Z",
                "forecast_hour": 9,
                "file": "sounding.grib2",
                "bbox": bbox,
                "url": sounding_url,
            })
            .to_string(),
        )
        .unwrap();
        let upgraded = sounding_client
            .resolve_with(cycle, 9, Some(bbox), false, true, |_, _| {
                panic!("superset cache should satisfy online resolve")
            })
            .unwrap()
            .unwrap();
        assert_eq!(upgraded["path"], upgraded_grib.to_string_lossy().as_ref());

        // Wrapped resolve_parts_with falls back uniformly across all segments on non-cancelled failure.
        let wrap_dir = tempfile::tempdir().unwrap();
        let wrapped_bbox = [160.0, -170.0, 30.0, 10.0];
        let parts = request_bboxes(wrapped_bbox, "0p25").unwrap();
        assert_eq!(parts.len(), 2);
        let mut legacy_paths = Vec::new();
        for (idx, &part) in parts.iter().enumerate() {
            let p_legacy = wrap_dir.path().join(format!("p{idx}_legacy.grib2"));
            let p_legacy_url =
                build_url_with_sounding(cycle, 9, Some(part), "0p25", false, false).unwrap();
            std::fs::write(&p_legacy, b"GRIB12347777").unwrap();
            std::fs::write(
                p_legacy.with_extension("grib2.json"),
                serde_json::json!({
                    "cycle": "2026-12-07T00:00:00Z",
                    "forecast_hour": 9,
                    "file": format!("p{idx}_legacy.grib2"),
                    "bbox": part,
                    "url": p_legacy_url,
                })
                .to_string(),
            )
            .unwrap();
            legacy_paths.push(p_legacy);
        }
        // Part 0 also has a sounding cache, while part 1 fails to upgrade.
        let p0_sounding = wrap_dir.path().join("p0_sounding.grib2");
        let p0_sounding_url =
            build_url_with_sounding(cycle, 9, Some(parts[0]), "0p25", false, true).unwrap();
        std::fs::write(&p0_sounding, b"GRIB56787777").unwrap();
        std::fs::write(
            p0_sounding.with_extension("grib2.json"),
            serde_json::json!({
                "cycle": "2026-12-07T00:00:00Z",
                "forecast_hour": 9,
                "file": "p0_sounding.grib2",
                "bbox": parts[0],
                "url": p0_sounding_url,
            })
            .to_string(),
        )
        .unwrap();
        let wrap_client = GfsClient::new(Config {
            cache_dir: wrap_dir.path().to_path_buf(),
            resolution: "0p25".into(),
            region: None,
            timeout_seconds: 10.0,
            lock_timeout_seconds: 10.0,
            download_attempts: 1,
            include_sounding_levels: Some(true),
        })
        .unwrap();
        let fallback_rows = wrap_client
            .resolve_parts_with(cycle, 9, Some(wrapped_bbox), false, true, |_, _| {
                Err("network error".into())
            })
            .unwrap();
        assert_eq!(fallback_rows.len(), 2);
        assert_eq!(fallback_rows[0]["path"], legacy_paths[0].to_string_lossy().as_ref());
        assert_eq!(fallback_rows[1]["path"], legacy_paths[1].to_string_lossy().as_ref());

        // Removing part 1 legacy cache leaves wrapped fallback incomplete -> error propagates.
        std::fs::remove_file(&legacy_paths[1]).unwrap();
        let incomplete_err = wrap_client
            .resolve_parts_with(cycle, 9, Some(wrapped_bbox), false, true, |_, _| {
                Err("network error".into())
            })
            .unwrap_err();
        assert!(incomplete_err.contains("network error"));

        // Mixed [p0 sounding-only, p1 legacy-only] must fail online and return empty offline,
        // never mixing fields across wrapped segments.
        std::fs::remove_file(&legacy_paths[0]).unwrap();
        std::fs::write(
            &legacy_paths[1],
            b"GRIB12347777",
        )
        .unwrap();
        assert!(wrap_client
            .resolve_parts_with(cycle, 9, Some(wrapped_bbox), false, false, |_, _| {
                panic!("offline must not download")
            })
            .unwrap()
            .is_empty());
        assert!(wrap_client
            .resolve_parts_with(cycle, 9, Some(wrapped_bbox), false, true, |_, _| {
                Err("network error".into())
            })
            .is_err());

        // Non-sounding client (`include_sounding_levels: false`) must not mix [p0_sounding, p1_legacy].
        let non_sounding_client = GfsClient::new(Config {
            cache_dir: wrap_dir.path().to_path_buf(),
            resolution: "0p25".into(),
            region: None,
            timeout_seconds: 10.0,
            lock_timeout_seconds: 10.0,
            download_attempts: 1,
            include_sounding_levels: Some(false),
        })
        .unwrap();
        let non_sounding_rows = non_sounding_client
            .resolve_parts_with(cycle, 9, Some(wrapped_bbox), false, true, |url, part| {
                assert_eq!(part, Some(parts[0]));
                assert!(!url.contains("lev_2_m_above_ground"));
                Ok(serde_json::json!({
                    "path": wrap_dir.path().join("downloaded_legacy_p0.grib2"),
                    "status": "downloaded",
                    "url": url,
                }))
            })
            .unwrap();
        assert_eq!(non_sounding_rows.len(), 2);
        assert!(non_sounding_rows[0]["url"]
            .as_str()
            .unwrap()
            .contains("downloaded_legacy_p0")
            || non_sounding_rows[0]["path"]
                .as_str()
                .unwrap()
                .contains("downloaded_legacy_p0"));
        assert_eq!(
            non_sounding_rows[1]["path"],
            legacy_paths[1].to_string_lossy().as_ref()
        );

        // find_missing_hours_strict flags legacy-only hours when sounding is enabled.
        assert_eq!(
            wrap_client
                .find_missing_hours_strict(cycle, &[9], &[parts[1]], false)
                .unwrap(),
            vec![9]
        );
        assert!(wrap_client
            .find_missing_hours(cycle, &[9], &[parts[1]], false)
            .unwrap()
            .is_empty());

        // Full-longitude [-180, 180] maps to 0.000..360.000 rather than 180.000..180.000.
        let global_url =
            build_url_with_sounding(cycle, 9, Some([-180.0, 180.0, 60.0, -60.0]), "0p25", false, false)
                .unwrap();
        assert!(global_url.contains("leftlon=0.000"), "{global_url}");
        assert!(global_url.contains("rightlon=360.000"), "{global_url}");
    }
}
