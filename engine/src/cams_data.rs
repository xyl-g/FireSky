//! CAMS run selection, ADS batching/fallback and validated atomic raw caching.
use crate::{
    ads::{Ads, Config},
    cache_lock::Lock,
    cams, cams_cache,
    grib::{EcCodes, Message},
    tensor_bundle::source_identity,
    time_contract,
};
use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Condvar, Mutex, OnceLock,
    },
    time::{Duration as StdDuration, Instant},
};

const MAX_TARGETS: usize = 256;
/// Maximum CAMS cycle selection rounds when the newest ADS-advertised run
/// fails in MARS because its fields are not yet archived (e.g. `Expected N,
/// got 0`). Caps fallback to 2 earlier cycles so we never loop indefinitely.
const MAX_RUN_FALLBACK_ROUNDS: usize = 3;

fn is_unavailable_run_error(error: &str) -> bool {
    error == crate::ads::UNAVAILABLE_RUN_ERROR
}
static SLOTS: OnceLock<(Mutex<usize>, Condvar, usize)> = OnceLock::new();
#[cfg(test)]
pub(crate) static DOWNLOAD_SLOT_TEST_LOCK: Mutex<()> = Mutex::new(());
struct Slot;
impl Slot {
    fn acquire(seconds: f64, cancel: &AtomicBool) -> Result<Self, String> {
        check_cancelled(cancel)?;
        let (active, cond, limit) = SLOTS.get_or_init(|| {
            let limit = std::env::var("FIRESKY_CAMS_DOWNLOAD_WORKERS")
                .ok()
                .and_then(|v| v.trim().parse::<i32>().ok())
                .unwrap_or(2)
                .clamp(1, 4) as usize;
            (Mutex::new(0), Condvar::new(), limit)
        });
        let deadline = Instant::now() + StdDuration::from_secs_f64(seconds);
        let mut value = active.lock().unwrap_or_else(|e| e.into_inner());
        while *value >= *limit {
            check_cancelled(cancel)?;
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("CAMS download slot timed out".into());
            }
            value = cond
                .wait_timeout(value, left.min(StdDuration::from_millis(50)))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        check_cancelled(cancel)?;
        *value += 1;
        Ok(Self)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        if let Some((active, cond, _)) = SLOTS.get() {
            let mut value = active.lock().unwrap_or_else(|e| e.into_inner());
            *value = value.saturating_sub(1);
            cond.notify_one();
        }
    }
}

fn default_exact() -> bool {
    true
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    pub operation: String,
    pub cache_dir: PathBuf,
    pub area: Value,
    #[serde(default)]
    pub target_utcs: Vec<String>,
    pub target_utc: Option<String>,
    #[serde(default)]
    pub config: Config,
    #[serde(default)]
    pub allow_download: bool,
    #[serde(default = "default_exact")]
    pub require_exact_valid_time: bool,
    pub refresh_before_cycle: Option<String>,
    /// User-directed full-cycle scope: expand every download group to all
    /// leads ADS reports for the chosen run so later requests resolve from
    /// cache without re-queueing ADS jobs.
    #[serde(default)]
    pub all_leads: bool,
    /// Optional model bbox [west, east, north, south]; when present the cache
    /// selectors enforce the scorer's fail-closed model-grid coverage contract
    /// so broad dateline-spanning tiles cannot silently satisfy a part they
    /// miss (which would suppress the ADS download that fixes the hole).
    #[serde(default)]
    pub model_bbox: Option<[f64; 4]>,
    #[serde(default)]
    pub aerosol_source: Option<String>,
}

pub(crate) struct Area {
    bounds: [f64; 4],
    raw: Value,
    key: String,
    tuple: String,
}
impl Area {
    fn new(raw: Value) -> Result<Self, String> {
        let array = raw
            .as_array()
            .filter(|a| a.len() == 4)
            .ok_or("CAMS area must contain four numbers")?;
        let mut bounds = [0.0; 4];
        let mut encoded = Vec::new();
        for (i, value) in array.iter().enumerate() {
            let number = value
                .as_number()
                .ok_or("CAMS area must contain four numbers")?;
            bounds[i] = number
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or("CAMS area numbers must be finite")?;
            let text = if number.is_i64() || number.is_u64() {
                number
                    .as_i64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| number.as_u64().unwrap().to_string())
            } else {
                let v = bounds[i];
                if v != 0.0 && v.abs() < 1e-4 {
                    let text = format!("{v:e}");
                    let (mantissa, exponent) = text.split_once('e').unwrap();
                    let exponent: i32 = exponent.parse().unwrap();
                    format!("{mantissa}e{exponent:+03}")
                } else {
                    serde_json::to_string(&v).map_err(|e| e.to_string())?
                }
            };
            encoded.push(text);
        }
        if bounds[0] > 90.0
            || bounds[2] < -90.0
            || bounds[0] <= bounds[2]
            || bounds[1] == bounds[3]
            || (bounds[1] == 180.0 && bounds[3] == -180.0)
            || bounds[1] < -540.0
            || bounds[3] > 540.0
        {
            return Err("invalid CAMS cache area".into());
        }
        let key = Sha256::digest(format!("[{}]", encoded.join(", ")).as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()[..12]
            .to_owned();
        Ok(Self {
            bounds,
            raw,
            key,
            tuple: format!("({})", encoded.join(", ")),
        })
    }
}
pub(crate) fn area_identity(raw: Value) -> Result<([f64; 4], String, String), String> {
    let area = Area::new(raw)?;
    Ok((area.bounds, area.key, area.tuple))
}

impl Area {
    pub(crate) fn from_bounds(bounds: [f64; 4]) -> Self {
        Self::new(json!(bounds)).expect("validated CAMS area bounds")
    }
}

/// Convert a CAMS area into one or two ordinary rectangles.  CAMS/ADS does
/// not accept a west/east interval that wraps across the dateline, so a
/// wrapped request is represented as two bounded requests whose edge cells
/// can be merged by the assessment reader.
pub(crate) fn split_areas(area: [f64; 4]) -> Result<Vec<[f64; 4]>, String> {
    let [north, west, south, east] = area;
    if [north, west, south, east]
        .iter()
        .any(|value| !value.is_finite())
        || north <= south
        || north > 90.0
        || south < -90.0
        || !(-540.0..=540.0).contains(&west)
        || !(-540.0..=540.0).contains(&east)
        || west == east
    {
        return Err("invalid CAMS area".into());
    }
    let span = if east > west {
        east - west
    } else {
        east + 360.0 - west
    };
    if span <= 0.0 {
        return Err("invalid zero-width CAMS longitude interval".into());
    }
    // Source-grid padding may extend an ordinary interval beyond +/-180.
    // Preserve its arc width before normalizing so it cannot become a near-
    // global request or lose the narrow strip on the other side.
    if span >= 360.0 {
        return Ok(vec![[north, -180.0, south, 180.0]]);
    }
    if west >= -180.0 && east <= 180.0 && west < east {
        return Ok(vec![area]);
    }
    if west > east && west > -180.0 && west < 180.0 && east > -180.0 && east < 180.0 {
        return Ok(vec![
            [north, west, south, 180.0],
            [north, -180.0, south, east],
        ]);
    }
    let west = if (-180.0..180.0).contains(&west) {
        west
    } else {
        (west + 180.0).rem_euclid(360.0) - 180.0
    };
    let end = west + span;
    if end <= 180.0 {
        return Ok(vec![[north, west, south, end]]);
    }
    Ok(vec![
        [north, west, south, 180.0],
        [north, -180.0, south, end - 360.0],
    ])
}
fn base_query(area: &Area) -> Value {
    json!({"variable":["total_aerosol_optical_depth_550nm","aerosol_extinction_coefficient_532nm"],
        "pressure_level":crate::native::cams::LEVELS.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "type":["forecast"],"data_format":"grib","area":area.raw})
}

fn dates(value: &Value, target: NaiveDate) -> Result<Vec<NaiveDate>, String> {
    let specs = value
        .as_array()
        .ok_or("ADS date constraints must be a list")?;
    if specs.len() > 4096 {
        return Err("ADS date constraints exceed 4096 specifications".into());
    }
    let first = target
        .checked_sub_signed(Duration::days(5))
        .ok_or("CAMS date search underflow")?;
    let mut result = BTreeSet::new();
    for spec in specs {
        let text = spec.as_str().ok_or("invalid ADS date constraint")?;
        let (start, end) = match text.split_once('/') {
            Some((a, b)) => (time_contract::parse_date(a)?, time_contract::parse_date(b)?),
            None => {
                let day = time_contract::parse_date(text)?;
                (day, day)
            }
        };
        let mut day = start.max(first);
        let stop = end.min(target);
        while day <= stop {
            result.insert(day);
            if day == stop {
                break;
            }
            day = day.succ_opt().ok_or("CAMS date search overflow")?;
        }
    }
    Ok(result.into_iter().collect())
}
fn strings(value: Option<&Value>, default: &[&str]) -> Result<Vec<String>, String> {
    match value {
        Some(value) => {
            let array = value.as_array().ok_or("ADS constraints must be lists")?;
            if array.len() > 4096 {
                return Err("ADS constraint exceeds 4096 values".into());
            }
            array
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .ok_or("ADS constraint must be a string".into())
                })
                .collect()
        }
        None => Ok(default.iter().map(|v| (*v).into()).collect()),
    }
}

#[derive(Clone)]
struct Run {
    day: NaiveDate,
    clock: String,
    time: DateTime<Utc>,
    lead: u32,
}
struct Availability {
    base: Value,
    constrained: Value,
    days: BTreeMap<NaiveDate, Value>,
    excluded_runs: BTreeSet<(NaiveDate, String)>,
}
impl Availability {
    fn from_base(ads: &mut Ads, base: Value) -> Result<Self, String> {
        let constrained = ads.constraints(&base)?;
        Ok(Self {
            base,
            constrained,
            days: BTreeMap::new(),
            excluded_runs: BTreeSet::new(),
        })
    }
    fn new(ads: &mut Ads, area: &Area) -> Result<Self, String> {
        Self::from_base(ads, base_query(area))
    }
    fn exclude_run(&mut self, run: &Run) {
        self.excluded_runs.insert((run.day, run.clock.clone()));
    }
    fn choose(&mut self, ads: &mut Ads, target: DateTime<Utc>) -> Result<Option<Run>, String> {
        for day in dates(
            self.constrained.get("date").unwrap_or(&json!([])),
            target.date_naive(),
        )? {
            if !self.days.contains_key(&day) {
                let mut query = self.base.clone();
                query["variable"] = json!(["aerosol_extinction_coefficient_532nm"]);
                query["date"] = json!([day.to_string()]);
                self.days.insert(day, ads.constraints(&query)?);
            }
        }
        self.choose_from_loaded(target)
    }
    fn choose_from_loaded(&self, target: DateTime<Utc>) -> Result<Option<Run>, String> {
        let mut best = None;
        let mut rank = None;
        for day in dates(
            self.constrained.get("date").unwrap_or(&json!([])),
            target.date_naive(),
        )? {
            let Some(constraints) = self.days.get(&day) else {
                continue;
            };
            let clocks = strings(constraints.get("time"), &["00:00", "12:00"])?;
            let leads = strings(constraints.get("leadtime_hour"), &["0"])?;
            if clocks.len() > 48 || leads.len() > 1024 {
                return Err("ADS day constraints exceed 48 run times or 1024 leads".into());
            }
            for clock in &clocks {
                if self.excluded_runs.contains(&(day, clock.clone())) {
                    continue;
                }
                if clock.len() != 5 || clock.as_bytes()[2] != b':' {
                    return Err("invalid ADS run time".into());
                }
                let time = NaiveTime::parse_from_str(clock, "%H:%M")
                    .map_err(|_| "invalid ADS run time")?;
                let run = Utc.from_utc_datetime(&day.and_time(time));
                // Existing choose_best_cams_selection ranks using run_hour.
                let ranked_run = run.with_minute(0).unwrap();
                if ranked_run > target {
                    continue;
                }
                for lead in &leads {
                    let lead: u32 = lead.parse().map_err(|_| "invalid ADS lead constraint")?;
                    if lead > 999 {
                        return Err("ADS lead exceeds three-digit CAMS cache range".into());
                    }
                    let valid = time_contract::checked(
                        ranked_run
                            .checked_add_signed(Duration::hours(lead.into()))
                            .ok_or("ADS valid time overflow")?,
                    )?;
                    let delta = (valid - target)
                        .num_microseconds()
                        .ok_or("ADS date span overflow")?
                        .unsigned_abs();
                    let age = (target - ranked_run)
                        .num_microseconds()
                        .ok_or("ADS date span overflow")?;
                    let key = (delta, age, day, clock.clone(), lead);
                    if rank.as_ref().is_none_or(|r| key < *r) {
                        rank = Some(key);
                        best = Some(Run {
                            day,
                            clock: clock.clone(),
                            time: run,
                            lead,
                        });
                    }
                }
            }
        }
        Ok(best)
    }
}

fn current_cache(
    root: &Path,
    area: &Area,
    targets: &[DateTime<Utc>],
    exact: bool,
    refresh: Option<DateTime<Utc>>,
    model_bbox: Option<[f64; 4]>,
    source: cams_cache::AerosolSource,
) -> Result<BTreeMap<DateTime<Utc>, PathBuf>, String> {
    let axes = model_bbox.map(cams_cache::model_axes);
    let part_lons: Vec<f64> = axes
        .as_ref()
        .map(|(_, lons)| {
            let (part_west, part_east) = if area.bounds[1] <= area.bounds[3] {
                (area.bounds[1], area.bounds[3])
            } else {
                (area.bounds[1], area.bounds[3] + 360.0)
            };
            lons.iter()
                .copied()
                .filter(|&lon| {
                    let unwrapped = if lon < part_west { lon + 360.0 } else { lon };
                    unwrapped >= part_west && unwrapped <= part_east
                })
                .collect()
        })
        .unwrap_or_default();
    let coverage = axes.as_ref().map(|(lats, _)| cams_cache::ModelCoverage {
        lats,
        lons: &part_lons,
    });
    // Wrapped groups share the physical +/-180 boundary column. Derive the
    // wrapped sibling rectangles from model_bbox and collect each sibling's
    // newest cached tile per valid time so the seam bridge can use it.
    let sibling_areas = model_bbox
        .map(|bbox| {
            let round = |v: f64| (v * 1000.0).round_ties_even() / 1000.0;
            let padded = [
                round((bbox[2] + 0.6).min(90.0)),
                round(bbox[0] - 0.6),
                round((bbox[3] - 0.6).max(-90.0)),
                round(bbox[1] + 0.6),
            ];
            split_areas(padded).unwrap_or_default()
        })
        .unwrap_or_default();
    let siblings_by_time = sibling_tiles_for_source(
        root,
        area,
        &sibling_areas,
        targets,
        coverage.is_some(),
        source,
    )?;
    let selected = if exact {
        if siblings_by_time.is_empty() {
            let required: BTreeSet<_> = targets.iter().copied().collect();
            cams_cache::select_with_key_for_source(
                root,
                area.bounds,
                &required,
                &area.key,
                coverage.as_ref(),
                &[],
                source,
            )?
        } else {
            let mut hits = BTreeMap::new();
            for &target in targets {
                let siblings = siblings_by_time.get(&target).cloned().unwrap_or_default();
                if let Some(selection) = cams_cache::select_with_key_for_source(
                    root,
                    area.bounds,
                    &[target].into_iter().collect(),
                    &area.key,
                    coverage.as_ref(),
                    &siblings,
                    source,
                )?
                .remove(&target)
                {
                    hits.insert(target, selection);
                }
            }
            hits
        }
    } else {
        BTreeMap::new()
    };
    let mut result = BTreeMap::new();
    for &target in targets {
        let siblings = siblings_by_time.get(&target).cloned().unwrap_or_default();
        let selection = if exact {
            selected.get(&target).cloned()
        } else {
            cams_cache::nearest_with_key_for_source(
                root,
                area.bounds,
                target,
                &area.key,
                coverage.as_ref(),
                &siblings,
                source,
            )?
        };
        if let Some(value) = selection {
            if exact && refresh.is_some_and(|r| r <= target && value.run_time_utc < r) {
                continue;
            }
            result.insert(target, value.path);
        }
    }
    Ok(result)
}

/// Newest cached tile of every sibling part (same wrapped group, different
/// area hash) for each requested valid time. Only used when a model-grid
/// coverage contract is active; ordinary single-area plans keep the legacy
/// header-only selection.
pub(crate) fn sibling_tiles_for_source(
    root: &Path,
    area: &Area,
    sibling_areas: &[[f64; 4]],
    targets: &[DateTime<Utc>],
    active: bool,
    source: cams_cache::AerosolSource,
) -> Result<BTreeMap<DateTime<Utc>, Vec<PathBuf>>, String> {
    let mut result: BTreeMap<DateTime<Utc>, Vec<PathBuf>> = BTreeMap::new();
    if !active {
        return Ok(result);
    }
    let sibling_keys: Vec<String> = sibling_areas
        .iter()
        .filter(|rect| **rect != area.bounds)
        .filter_map(|rect| cams_cache::area_key(*rect).ok())
        .filter(|key| key != &area.key)
        .collect();
    if sibling_keys.is_empty() {
        return Ok(result);
    }
    let required: BTreeSet<_> = targets.iter().copied().collect();
    let mut newest: BTreeMap<(DateTime<Utc>, String), (DateTime<Utc>, PathBuf)> = BTreeMap::new();
    let ext = source.extension();
    for path in cams_cache::paths(root)? {
        let Some(selection) = cams_cache::parse(&path) else {
            continue;
        };
        if selection.source != source || !required.contains(&selection.valid_time) {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with(&format!("-{}.{ext}", area.key)) {
            continue;
        }
        let Some(matched_key) = sibling_keys
            .iter()
            .find(|key| name.ends_with(&format!("-{key}.{ext}")))
        else {
            continue;
        };
        let entry = newest
            .entry((selection.valid_time, matched_key.clone()))
            .or_insert((selection.run_time_utc, path.clone()));
        if selection.run_time_utc > entry.0 {
            *entry = (selection.run_time_utc, path);
        }
    }
    for ((time, _), (_, path)) in newest {
        result.entry(time).or_default().push(path);
    }
    Ok(result)
}

fn parse_step_long(value: i64) -> Result<u32, String> {
    if !(0..=999).contains(&value) {
        return Err("invalid GRIB forecast step".into());
    }
    Ok(value as u32)
}

fn step(message: &Message<'_>) -> Result<u32, String> {
    let parse = |text: &str| -> Result<u32, String> {
        let value: f64 = text
            .trim()
            .parse()
            .map_err(|_| "invalid GRIB forecast step")?;
        if !value.is_finite() || value.fract() != 0.0 || !(0.0..=999.0).contains(&value) {
            return Err("invalid GRIB forecast step".into());
        }
        Ok(value as u32)
    };
    let range = (|| {
        let text = message.string(b"stepRange\0")?;
        match text.trim().split_once('-') {
            Some((a, b)) => {
                let a = parse(a)?;
                let b = parse(b)?;
                if b < a {
                    return Err("reversed GRIB forecast step range".into());
                }
                Ok(b)
            }
            None => parse(&text),
        }
    })();
    range
        .or_else(|_| parse(&message.string(b"step\0")?))
        .or_else(|_| parse_step_long(message.long(b"endStep\0")?))
}

fn split(
    codes: &EcCodes,
    bundle: &Path,
    parent: &Path,
    requested: &BTreeSet<u32>,
) -> Result<BTreeMap<u32, tempfile::TempPath>, String> {
    let mut files = BTreeMap::<u32, tempfile::TempPath>::new();
    codes.visit_file(bundle, 4096, |message| {
        let hour = step(message)?;
        if !requested.contains(&hour) {
            return Err("ADS bundle contains an unrequested lead".into());
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = files.entry(hour) {
            entry.insert(
                tempfile::Builder::new()
                    .prefix(".firesky-cams-split-")
                    .tempfile_in(parent)
                    .map_err(|e| e.to_string())?
                    .into_temp_path(),
            );
        }
        // Close each append immediately; do not retain one descriptor per lead.
        OpenOptions::new()
            .append(true)
            .open(&files[&hour])
            .map_err(|e| e.to_string())?
            .write_all(message.encoded()?)
            .map_err(|e| e.to_string())?;
        Ok(())
    })?;
    if files.is_empty() {
        return Err("ADS bundle has no GRIB messages".into());
    }
    Ok(files)
}

fn target_path(root: &Path, area: &Area, run: &Run, lead: u32) -> Result<PathBuf, String> {
    Ok(root
        .join(run.day.to_string())
        .join(format!("{:02}Z", run.time.hour()))
        .join(format!(
            "cams-optics-v2-{}-{}-{lead:03}-{}.grib",
            run.day,
            run.clock.replace(':', ""),
            area.key
        )))
}

struct Session<'a> {
    ads: Ads<'a>,
    codes: Option<EcCodes>,
    local_work_ms: f64,
    decoder_load_ms: f64,
    decode_ms: f64,
}

fn retrieve_group(
    session: &mut Session,
    root: &Path,
    area: &Area,
    run: &Run,
    leads: &BTreeSet<u32>,
    config: &Config,
    base: &Value,
    cancel: &AtomicBool,
) -> Result<BTreeMap<u32, PathBuf>, String> {
    let started = Instant::now();
    let network_before = session.ads.retrieval_ms;
    let result = retrieve_group_inner(session, root, area, run, leads, config, base, cancel);
    session.local_work_ms +=
        started.elapsed().as_secs_f64() * 1000.0 - (session.ads.retrieval_ms - network_before);
    result
}

fn retrieve_group_inner(
    session: &mut Session,
    root: &Path,
    area: &Area,
    run: &Run,
    leads: &BTreeSet<u32>,
    config: &Config,
    base: &Value,
    cancel: &AtomicBool,
) -> Result<BTreeMap<u32, PathBuf>, String> {
    check_cancelled(cancel)?;
    let first = target_path(
        root,
        area,
        run,
        *leads.first().ok_or("empty CAMS download group")?,
    )?;
    let parent = first.parent().unwrap();
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let lock = parent.join(format!(
        ".cams-{}-{}.lock",
        run.clock.replace(':', ""),
        area.key
    ));
    let _lock = Lock::acquire_checked(&lock, config.lock_timeout_seconds, || {
        check_cancelled(cancel)
    })
    .map_err(|e| {
        if e == "GFS cache lock timed out" {
            "CAMS cache lock timed out".into()
        } else {
            e
        }
    })?;
    if session.codes.is_none() {
        let started = Instant::now();
        session.codes = Some(EcCodes::load()?);
        session.decoder_load_ms += started.elapsed().as_secs_f64() * 1000.0;
    }
    let codes = session.codes.as_ref().unwrap();
    let mut result = BTreeMap::new();
    let mut missing = BTreeSet::new();
    for &lead in leads {
        let path = target_path(root, area, run, lead)?;
        match fs::symlink_metadata(&path) {
            Ok(m) if !m.is_file() => {
                return Err("CAMS destination must be a regular nonsymlink file".into())
            }
            Ok(m) if m.len() > 0 => {
                let started = Instant::now();
                let valid = cams::decode(codes, &path);
                session.decode_ms += started.elapsed().as_secs_f64() * 1000.0;
                if valid.is_ok_and(|v| v.valid_time == run.time + Duration::hours(lead.into())) {
                    result.insert(lead, path);
                    continue;
                }
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => (),
        }
        missing.insert(lead);
    }
    if missing.is_empty() {
        return Ok(result);
    }
    let mut query = base.clone();
    query["date"] = json!([run.day.to_string()]);
    query["time"] = json!([run.clock]);
    query["leadtime_hour"] = json!(missing.iter().map(ToString::to_string).collect::<Vec<_>>());
    let mut bundle = tempfile::Builder::new()
        .prefix(".firesky-cams-bundle-")
        .tempfile_in(parent)
        .map_err(|e| e.to_string())?;
    session.ads.retrieve(&query, &mut bundle)?;
    let files = split(codes, bundle.path(), parent, &missing)?;
    for (lead, temporary) in files {
        let started = Instant::now();
        let valid = cams::decode(codes, &temporary);
        session.decode_ms += started.elapsed().as_secs_f64() * 1000.0;
        if !valid.is_ok_and(|v| v.valid_time == run.time + Duration::hours(lead.into())) {
            continue;
        }
        let path = target_path(root, area, run, lead)?;
        if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
            return Err("CAMS destination changed to a nonregular file".into());
        }
        // 刷盘是耐久性优化而非正确性前提：Windows 下杀软/索引器会瞬时锁住
        // 新写文件（FlushFileBuffers/open 报 ERROR_ACCESS_DENIED），失败时
        // 降级为 stderr 提示继续发布，persist 自身仍校验内容完整性。
        if let Err(error) = std::fs::OpenOptions::new()
            .write(true)
            .open(&temporary)
            .and_then(|f| f.sync_all())
        {
            eprintln!(
                "cams: temp fsync skipped for {}: {error}",
                temporary.display()
            );
        }
        temporary
            .persist(&path)
            .map_err(|e| format!("cams: persist: {}", e.error.to_string()))?;
        #[cfg(unix)]
        File::open(parent)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        result.insert(lead, path);
    }
    Ok(result)
}

fn single(
    session: &mut Session,
    availability: &mut Availability,
    root: &Path,
    area: &Area,
    target: DateTime<Utc>,
    exact: bool,
    config: &Config,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let mut last_unavailable_error: Option<String> = None;
    for round in 0..MAX_RUN_FALLBACK_ROUNDS {
        let Some(run) = availability.choose(&mut session.ads, target)? else {
            return Err(last_unavailable_error
                .unwrap_or_else(|| "no CAMS forecast run is available for target".into()));
        };
        if exact && run.time + Duration::hours(run.lead.into()) != target {
            return Err(last_unavailable_error
                .unwrap_or_else(|| "CAMS did not provide the exact requested valid time".into()));
        }
        let eligible: BTreeSet<u32> = strings(
            availability.constrained.get("leadtime_hour"),
            &[&run.lead.to_string()],
        )?
        .into_iter()
        .map(|v| v.parse().map_err(|_| "invalid ADS lead constraint".into()))
        .collect::<Result<_, String>>()?;
        let candidates = fallback_candidates(run.time, run.lead, target, exact, &eligible)?;
        let mut run_failed_in_mars = false;
        for candidate in candidates {
            check_cancelled(cancel)?;
            match retrieve_group(
                session,
                root,
                area,
                &run,
                &[candidate].into_iter().collect(),
                config,
                &availability.base,
                cancel,
            ) {
                Ok(result) => {
                    if let Some(path) = result.get(&candidate) {
                        return Ok(path.clone());
                    }
                }
                Err(error)
                    if is_unavailable_run_error(&error) && round + 1 < MAX_RUN_FALLBACK_ROUNDS =>
                {
                    availability.exclude_run(&run);
                    last_unavailable_error = Some(error);
                    run_failed_in_mars = true;
                    break;
                }
                Err(error) => return Err(error),
            }
        }
        if !run_failed_in_mars {
            return Err(
                "downloaded CAMS optical profile failed strict validation at every eligible fallback lead"
                    .into(),
            );
        }
    }
    Err(last_unavailable_error
        .unwrap_or_else(|| "no CAMS forecast run is available for target".into()))
}

/// Strict-validation retry leads for one CAMS run. The ±3/+6 neighbors exist
/// to re-fetch the *same* valid time when a file fails strict validation; in
/// exact mode a candidate that lands on a different instant must never be
/// returned, because exact consumers (regional forecasts) fail closed on any
/// row whose valid time differs from the request.
fn fallback_candidates(
    run_time: DateTime<Utc>,
    lead: u32,
    target: DateTime<Utc>,
    exact: bool,
    eligible: &BTreeSet<u32>,
) -> Result<Vec<u32>, String> {
    let mut candidates: Vec<_> = [
        Some(lead),
        lead.checked_add(3),
        lead.checked_sub(3),
        lead.checked_add(6),
    ]
    .into_iter()
    .flatten()
    .filter(|v| *v <= 999 && (eligible.is_empty() || eligible.contains(v)))
    .collect();
    if candidates.is_empty() {
        candidates.push(lead);
    }
    if exact {
        candidates.retain(|lead| {
            run_time
                .checked_add_signed(Duration::hours(i64::from(*lead)))
                .is_some_and(|valid| valid == target)
        });
        if candidates.is_empty() {
            return Err("CAMS did not provide the exact requested valid time".into());
        }
    }
    Ok(candidates)
}

pub(crate) fn resolve_with_source(
    root: &Path,
    area: [f64; 4],
    targets: Vec<DateTime<Utc>>,
    config: Config,
    aerosol_source: Option<String>,
) -> Result<Value, String> {
    execute(Params {
        operation: "resolve".into(),
        cache_dir: root.to_owned(),
        area: json!(area),
        target_utcs: targets.iter().copied().map(time_contract::iso).collect(),
        target_utc: None,
        config,
        allow_download: true,
        require_exact_valid_time: true,
        refresh_before_cycle: None,
        all_leads: false,
        model_bbox: None,
        aerosol_source,
    })
}

pub fn execute(params: Params) -> Result<Value, String> {
    execute_cancellable(params, &AtomicBool::new(false), None)
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("desktop operation cancelled".into())
    } else {
        Ok(())
    }
}

/// Cancellable variant for interactive desktop paths. The flag is checked at
/// every target/group boundary so a cancelled prepare/sync round stops before
/// the next ADS queue instead of running the whole continent batch to the end.
pub fn execute_cancellable<'a>(
    params: Params,
    cancel: &AtomicBool,
    progress: Option<&'a (dyn Fn(Value) -> Result<(), String> + Sync)>,
) -> Result<Value, String> {
    check_cancelled(cancel)?;
    run(params, cancel, progress)
}
fn run<'a>(
    params: Params,
    cancel: &AtomicBool,
    progress: Option<&'a (dyn Fn(Value) -> Result<(), String> + Sync)>,
) -> Result<Value, String> {
    let started = Instant::now();
    params.config.validate()?;
    let source = cams_cache::AerosolSource::parse(params.aerosol_source.as_deref())?;
    let exact = params.require_exact_valid_time;
    if params.cache_dir.as_os_str().is_empty() {
        return Err("invalid CAMS cache area/root".into());
    }
    let area = Area::new(params.area)?;
    let rectangles = split_areas(area.bounds)?;
    if rectangles.len() != 1 || rectangles[0] != area.bounds {
        return Err(
            "CAMS resolver requires an ordinary rectangle; split wrapped or padded areas before resolving"
                .into(),
        );
    }
    let mut targets: Vec<_> = params
        .target_utcs
        .iter()
        .map(|v| time_contract::parse_utc(v))
        .collect::<Result<_, _>>()?;
    if let Some(value) = &params.target_utc {
        targets.push(time_contract::parse_utc(value)?);
    }
    if targets.is_empty() || targets.len() > MAX_TARGETS {
        return Err("CAMS requires 1..256 target times".into());
    }
    targets.sort();
    targets.dedup();
    if exact
        && targets.iter().any(|t| {
            t.hour() % 3 != 0
                || t.minute() != 0
                || t.second() != 0
                || t.timestamp_subsec_nanos() != 0
        })
    {
        return Err("exact CAMS profile downloads require a 3-hour valid time".into());
    }
    let refresh = params
        .refresh_before_cycle
        .as_deref()
        .map(time_contract::parse_utc)
        .transpose()?;
    if !["batch", "download", "resolve"].contains(&params.operation.as_str())
        || params.operation == "download" && targets.len() != 1
    {
        return Err("CAMS operation must be batch, resolve or single-target download".into());
    }
    let mut results = current_cache(
        &params.cache_dir,
        &area,
        &targets,
        exact,
        refresh,
        params.model_bbox,
        source,
    )?;
    let cache_hits = results.len();
    let missing: Vec<_> = targets
        .iter()
        .copied()
        .filter(|t| !results.contains_key(t))
        .collect();
    let mut errors = Vec::new();
    // v1.9.8：session 统计在 scope 内提取（原 ads 变量带借用逃逸，
    // 进度 sink 的 Box 无法随 session 移出作用域）。
    let mut session_stats = Value::Null;
    let mut groups_count = 0;
    let mut fallbacks = 0;
    if params.allow_download && !missing.is_empty() && source == cams_cache::AerosolSource::GeosFp {
        let _slot = Slot::acquire(params.config.lock_timeout_seconds, cancel)?;
        let stage = if params.operation == "resolve" {
            "prepare"
        } else {
            "sync"
        };
        let dl_start = Instant::now();
        let downloaded = crate::geos_fp::download_targets(
            &params.cache_dir,
            area.bounds,
            &area.key,
            &missing,
            refresh,
            stage,
            cancel,
            progress,
        )?;
        let mut runs = BTreeSet::new();
        for (target, path) in downloaded {
            if let Some(parsed) = cams_cache::parse(&path) {
                runs.insert(parsed.run_time_utc);
            }
            results.insert(target, path);
        }
        groups_count = runs.len();
        session_stats = json!({
            "constraints_requests": 0,
            "execution_requests": 0,
            "asset_downloads": results.len().saturating_sub(cache_hits),
            "constraints_ms": 0.0,
            "retrieval_ms": dl_start.elapsed().as_secs_f64() * 1000.0,
            "local_work_ms": 0.0,
            "decoder_load_ms": 0.0,
            "decode_ms": 0.0,
        });
    } else if params.allow_download && !missing.is_empty() {
        let _slot = Slot::acquire(params.config.lock_timeout_seconds, cancel)?;
        // v1.9.8：ADS 排队/读取事件包装为用户可读的 CAMS 进度——排队占
        // 大头（等待分钟级），读取期携带字节量。Box 必须定义在
        // with_shared_cancel 之外：client 里的 &'a 引用随 session 移出
        // 作用域，Box 若在闭包内声明会先于引用死亡（E0521）。
        let stage = if params.operation == "resolve" {
            "prepare"
        } else {
            "sync"
        };
        let ads_sink: Option<Box<dyn Fn(Value) -> Result<(), String> + Sync + 'a>> =
            progress.map(|outer| {
                Box::new(move |event: Value| -> Result<(), String> {
                    let message = match event["stage"].as_str() {
                        Some("ads_queue") if event["status"].as_str() == Some("retrying") => format!(
                            "CAMS 全球大气数据：ADS 状态接口短暂波动（{}），继续等待排队任务 · 已等待 {:.0} 分钟",
                            event["retry_error"].as_str().unwrap_or("网络重试"),
                            event["waited_s"].as_f64().unwrap_or(0.0) / 60.0,
                        ),
                        Some("ads_queue") if event["reattached"].as_bool() == Some(true) => format!(
                            "CAMS 全球大气数据：已接回排队任务（{}）· 已等待 {:.0} 分钟",
                            event["status"].as_str().unwrap_or("queued"),
                            event["waited_s"].as_f64().unwrap_or(0.0) / 60.0,
                        ),
                        Some("ads_queue") => format!(
                            "CAMS 全球大气数据：ADS 排队中（{}）· 已等待 {:.0} 分钟",
                            event["status"].as_str().unwrap_or("queued"),
                            event["waited_s"].as_f64().unwrap_or(0.0) / 60.0,
                        ),
                        Some("ads_read") => {
                            let bytes = event["bytes"].as_u64().unwrap_or(0);
                            format!("CAMS 数据下载中 · {:.0} MB", bytes as f64 / 1024.0 / 1024.0)
                        }
                        _ => return Ok(()),
                    };
                    outer(json!({
                        "stage": stage,
                        "source": "cams",
                        "message": message,
                        "bytes": event["bytes"],
                        "waited_s": event["waited_s"],
                    }))
                }) as Box<dyn Fn(Value) -> Result<(), String> + Sync + 'a>
            });
        // The ADS client owns an Arc flag; a scoped mirror thread copies the
        // caller's borrowed flag into it so queue waits and asset reads also
        // observe cancellation without any unsafe lifetime extension.
        let outcome = crate::cancel_scope::with_shared_cancel(cancel, |shared_cancel| {
            let mut client = Ads::with_cancel_progress(
                params.config.clone(),
                Some(shared_cancel),
                ads_sink.as_deref(),
            )?;
            let mut availability = Availability::new(&mut client, &area)?;
            let mut session = Session {
                ads: client,
                codes: None,
                local_work_ms: 0.0,
                decoder_load_ms: 0.0,
                decode_ms: 0.0,
            };
            let result = (|| -> Result<(), String> {
                if params.operation == "download" {
                    check_cancelled(cancel)?;
                    results.insert(
                        missing[0],
                        single(
                            &mut session,
                            &mut availability,
                            &params.cache_dir,
                            &area,
                            missing[0],
                            exact,
                            &params.config,
                            cancel,
                        )?,
                    );
                    fallbacks = 1;
                } else {
                    let mut last_fallback_error: Option<String> = None;
                    for round in 0..MAX_RUN_FALLBACK_ROUNDS {
                        let pending: Vec<_> = missing
                            .iter()
                            .copied()
                            .filter(|t| !results.contains_key(t))
                            .collect();
                        if pending.is_empty() {
                            break;
                        }
                        let mut groups =
                            BTreeMap::<(NaiveDate, String), Vec<(DateTime<Utc>, Run)>>::new();
                        for &target in &pending {
                            check_cancelled(cancel)?;
                            if let Some(run) = availability.choose(&mut session.ads, target)? {
                                groups
                                    .entry((run.day, run.clock.clone()))
                                    .or_default()
                                    .push((target, run));
                            }
                        }
                        if groups.is_empty() {
                            break;
                        }
                        groups_count += groups.len();
                        let mut fallback_triggered = false;
                        for group in groups.values() {
                            check_cancelled(cancel)?;
                            let run = &group[0].1;
                            let mut leads: BTreeSet<_> = group
                                .iter()
                                .filter_map(|(target, _)| {
                                    let seconds = (*target - run.time).num_seconds();
                                    (seconds >= 0)
                                        .then(|| u32::try_from(seconds / 3600).ok())
                                        .flatten()
                                })
                                .collect();
                            if params.all_leads {
                                let constraints = availability.days.get(&run.day).ok_or(
                                    "missing CAMS day constraints for full-cycle download",
                                )?;
                                for value in strings(constraints.get("leadtime_hour"), &[])? {
                                    let lead: u32 = value
                                        .parse()
                                        .map_err(|_| "invalid ADS lead constraint".to_string())?;
                                    if lead > 999 {
                                        return Err(
                                            "ADS lead exceeds three-digit CAMS cache range".into(),
                                        );
                                    }
                                    leads.insert(lead);
                                }
                            }
                            match retrieve_group(
                                &mut session,
                                &params.cache_dir,
                                &area,
                                run,
                                &leads,
                                &params.config,
                                &availability.base,
                                cancel,
                            ) {
                                Ok(written) => {
                                    if params.all_leads
                                        && leads.iter().any(|lead| !written.contains_key(lead))
                                    {
                                        errors.push(format!(
                                            "CAMS full-cycle download is incomplete for {} {} UTC",
                                            run.day, run.clock
                                        ));
                                        continue;
                                    }
                                    for (target, _) in group {
                                        let seconds = (*target - run.time).num_seconds();
                                        if let Some(lead) = (seconds >= 0)
                                            .then(|| u32::try_from(seconds / 3600).ok())
                                            .flatten()
                                        {
                                            if let Some(path) = written.get(&lead) {
                                                results.insert(*target, path.clone());
                                            }
                                        }
                                    }
                                }
                                Err(error)
                                    if is_unavailable_run_error(&error)
                                        && round + 1 < MAX_RUN_FALLBACK_ROUNDS =>
                                {
                                    availability.exclude_run(run);
                                    last_fallback_error = Some(error);
                                    fallback_triggered = true;
                                    if let Some(outer) = progress {
                                        outer(json!({
                                            "stage": stage,
                                            "source": "cams",
                                            "message": format!(
                                                "CAMS 周期 {} {} UTC 数据尚未在服务端落齐，自动回退至上一周期重试",
                                                run.day, run.clock
                                            ),
                                        }))?;
                                    }
                                }
                                Err(error) => errors.push(error),
                            }
                            check_cancelled(cancel)?;
                        }
                        if !fallback_triggered {
                            break;
                        }
                    }
                    if missing.iter().any(|t| !results.contains_key(t)) && errors.is_empty() {
                        if let Some(error) = last_fallback_error {
                            errors.push(error);
                        }
                    }
                    if params.operation == "resolve" {
                        // Do not restart the cycle retry budget as single-target
                        // requests after the grouped archive fallbacks ran out.
                        if let Some(error) = errors.iter().find(|e| is_unavailable_run_error(e)) {
                            return Err(error.clone());
                        }
                        for &target in &missing {
                            if results.contains_key(&target) {
                                continue;
                            }
                            check_cancelled(cancel)?;
                            fallbacks += 1;
                            results.insert(
                                target,
                                single(
                                    &mut session,
                                    &mut availability,
                                    &params.cache_dir,
                                    &area,
                                    target,
                                    exact,
                                    &params.config,
                                    cancel,
                                )?,
                            );
                        }
                    }
                }
                Ok(())
            })();
            session_stats = json!({
                "constraints_requests": session.ads.constraints_requests,
                "execution_requests": session.ads.submissions,
                "asset_downloads": session.ads.downloads,
                "constraints_ms": session.ads.constraints_ms,
                "retrieval_ms": session.ads.retrieval_ms,
                "local_work_ms": session.local_work_ms,
                "decoder_load_ms": session.decoder_load_ms,
                "decode_ms": session.decode_ms,
            });
            result
        });
        outcome?;
    }
    let mut rows = Vec::new();
    for (target, path) in &results {
        let parsed = cams_cache::parse(path).ok_or("invalid selected CAMS cache filename")?;
        rows.push(json!({"requested_valid_time":time_contract::iso(*target),"path":path,
            "valid_time":time_contract::iso(parsed.valid_time),"run_time_utc":time_contract::iso(parsed.run_time_utc),
            "lead_hours":parsed.lead_hours,"exact":parsed.valid_time==*target,
            "identity":source_identity(path)?}));
    }
    let missing: Vec<_> = targets
        .iter()
        .filter(|t| !results.contains_key(t))
        .copied()
        .map(time_contract::iso)
        .collect();
    Ok(
        json!({"contract":"rust-cams-data-v1","aerosol_source":source.as_str(),"files":rows,"missing_valid_times":missing,
        "cache_hits":cache_hits,"groups":groups_count,"single_fallbacks":fallbacks,"group_errors":errors,
        "network_enabled":params.allow_download,"all_leads":params.all_leads,
        "constraints_requests":session_stats["constraints_requests"],
        "execution_requests":session_stats["execution_requests"],
        "asset_downloads":session_stats["asset_downloads"],
        "timings_ms":{"constraints":session_stats["constraints_ms"],
            "job_poll_transfer":session_stats["retrieval_ms"],
            "local_lock_decode_split_publish":session_stats["local_work_ms"],
            "decoder_load":session_stats["decoder_load_ms"],
            "profile_decode":session_stats["decode_ms"]},
        "downloaded_files_clock_validated":true,"cache_hit_grib_time_verified":false,
        "public_forecast_complete":false,"elapsed_ms":started.elapsed().as_secs_f64()*1000.0}),
    )
}

pub(crate) fn latest_publication_cycle(
    now: DateTime<Utc>,
    config: crate::ads::Config,
) -> Result<DateTime<Utc>, String> {
    let area = json!({
        "variable": [
            "total_aerosol_optical_depth_550nm",
            "aerosol_extinction_coefficient_532nm",
        ],
        "pressure_level": crate::native::cams::LEVELS
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        "type": ["forecast"],
        "data_format": "grib",
    });
    let mut ads = Ads::new(config)?;
    let mut availability = Availability::from_base(&mut ads, area)?;
    let target = now
        .checked_add_signed(Duration::hours(36))
        .ok_or("CAMS publication target overflow")?;
    availability
        .choose(&mut ads, target)?
        .map(|run| run.time)
        .ok_or_else(|| "CAMS provider returned no available forecast run".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Barrier,
    };

    #[test]
    fn download_slots_bound_concurrency_timeout_and_release() {
        let _guard = DOWNLOAD_SLOT_TEST_LOCK.lock().unwrap();
        let none = AtomicBool::new(false);
        let prime = Slot::acquire(0.0, &none).unwrap();
        let limit = SLOTS.get().unwrap().2;
        let mut held = vec![prime];
        for _ in 1..limit {
            held.push(Slot::acquire(0.0, &none).unwrap());
        }
        assert!(Slot::acquire(0.0, &none).is_err());
        // Waiting on a saturated slot must abort promptly when cancelled.
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_trigger = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(StdDuration::from_millis(60));
            cancel_trigger.store(true, Ordering::Release);
        });
        let started = Instant::now();
        let err = Slot::acquire(30.0, &cancel).err().unwrap();
        assert!(err.contains("cancelled"), "{err}");
        assert!(started.elapsed() < StdDuration::from_secs(2));
        drop(held);
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(Barrier::new(8));
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let (active, peak, barrier) = (active.clone(), peak.clone(), barrier.clone());
                std::thread::spawn(move || {
                    let none = AtomicBool::new(false);
                    barrier.wait();
                    let _slot = Slot::acquire(2.0, &none).unwrap();
                    let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(count, Ordering::SeqCst);
                    std::thread::sleep(StdDuration::from_millis(10));
                    active.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert!((1..=limit).contains(&peak.load(Ordering::SeqCst)));
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert!(Slot::acquire(0.0, &none).is_ok());
    }

    #[test]
    fn split_wrapped_area_keeps_two_narrow_rectangles() {
        assert_eq!(
            split_areas([70.0, 170.0, 10.0, -170.0]).unwrap(),
            vec![[70.0, 170.0, 10.0, 180.0], [70.0, -180.0, 10.0, -170.0]]
        );
        assert_eq!(
            split_areas([70.0, -170.0, 10.0, 170.0]).unwrap(),
            vec![[70.0, -170.0, 10.0, 170.0]]
        );
    }

    #[test]
    fn exact_fallback_candidates_never_shift_the_requested_valid_time() {
        let run = time_contract::parse_utc("2026-11-14T12:00:00Z").unwrap();
        let target = time_contract::parse_utc("2026-11-14T12:00:00Z").unwrap();
        // ADS offered the 12Z run at lead 6 (valid 18Z) for a 12Z request:
        // every retry neighbor (9/3/12) lands on a different instant, so
        // exact mode must reject them all instead of returning a shifted
        // file that the regional contract would later fail closed on.
        let error = fallback_candidates(run, 6, target, true, &BTreeSet::new()).unwrap_err();
        assert!(error.contains("exact requested valid time"), "{error}");
        // A lead-3 start keeps its lead-0 neighbor, which is the exact instant.
        assert_eq!(
            fallback_candidates(run, 3, target, true, &BTreeSet::new()).unwrap(),
            vec![0]
        );
        // Non-exact consumers keep the historical ±3/+6 retry ladder.
        assert_eq!(
            fallback_candidates(run, 3, target, false, &BTreeSet::new()).unwrap(),
            vec![3, 6, 0, 9]
        );
        // Eligibility constraints still apply in both modes.
        let eligible: BTreeSet<u32> = [0, 6].into_iter().collect();
        assert_eq!(
            fallback_candidates(run, 3, target, false, &eligible).unwrap(),
            vec![6, 0]
        );
        assert_eq!(
            fallback_candidates(run, 3, target, true, &eligible).unwrap(),
            vec![0]
        );
    }

    #[test]
    fn split_wrapped_area_rejects_zero_width() {
        assert!(split_areas([70.0, 10.0, 10.0, 10.0]).is_err());
        assert!(split_areas([70.0, 180.0, 10.0, -180.0]).is_err());
    }

    #[test]
    fn split_padded_boundary_normalizes_without_expanding_the_arc() {
        // The multi-region EC envelope (east-asia + custom, radius 1000 km)
        // pads east past +180; prepare and preflight must split it into the
        // same two bounded parts.
        assert_eq!(
            split_areas([78.85, 71.15, -6.85, 191.85]).unwrap(),
            vec![
                [78.85, 71.15, -6.85, 180.0],
                [78.85, -180.0, -6.85, -168.15]
            ]
        );
        for area in [[20.0, 169.4, -20.0, 180.6], [20.0, -180.6, -20.0, -169.4]] {
            let parts = split_areas(area).unwrap();
            assert_eq!(parts.len(), 2);
            let span: f64 = parts.iter().map(|part| part[3] - part[1]).sum();
            assert!((span - 11.2).abs() < 1e-9);
            assert!(parts
                .iter()
                .all(|part| part[1] >= -180.0 && part[3] <= 180.0 && part[1] < part[3]));
        }
        assert_eq!(
            split_areas([20.0, -180.6, -20.0, 180.6]).unwrap(),
            vec![[20.0, -180.0, -20.0, 180.0]]
        );
        assert_eq!(
            split_areas([20.0, 180.0, -20.0, -170.0]).unwrap(),
            vec![[20.0, -180.0, -20.0, -170.0]]
        );
    }

    #[test]
    fn sibling_tiles_for_source_finds_newest_split_sibling_tile() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let wrapped = [70.0, 170.0, 10.0, -170.0];
        let parts = split_areas(wrapped).unwrap();
        assert_eq!(parts.len(), 2);
        let west = Area::from_bounds(parts[0]);
        let east_key = cams_cache::area_key(parts[1]).unwrap();
        let target = Utc.with_ymd_and_hms(2026, 11, 26, 12, 0, 0).unwrap();
        let older = root.join("2026-11-26/00Z").join(format!(
            "geosfp-optics-v2-2026-11-26-0000-012-{east_key}.fsopt"
        ));
        let newer = root.join("2026-11-26/06Z").join(format!(
            "geosfp-optics-v2-2026-11-26-0600-006-{east_key}.fsopt"
        ));
        fs::create_dir_all(older.parent().unwrap()).unwrap();
        fs::create_dir_all(newer.parent().unwrap()).unwrap();
        fs::write(&older, b"old").unwrap();
        fs::write(&newer, b"new").unwrap();
        let siblings = sibling_tiles_for_source(
            root,
            &west,
            &parts,
            &[target],
            true,
            cams_cache::AerosolSource::GeosFp,
        )
        .unwrap();
        assert_eq!(siblings.get(&target), Some(&vec![newer]));
    }

    #[test]
    fn unavailable_run_error_detector_matches_ads_and_mars_failures() {
        assert!(is_unavailable_run_error(crate::ads::UNAVAILABLE_RUN_ERROR));
        assert!(!is_unavailable_run_error(
            "ADS job ended with status failed"
        ));
        assert!(!is_unavailable_run_error(
            "ADS job ended with status rejected"
        ));
        assert!(!is_unavailable_run_error(
            "MarsRuntimeError: invalid request"
        ));
        assert!(!is_unavailable_run_error("desktop operation cancelled"));
        assert!(!is_unavailable_run_error("ADS API HTTP status 403"));
    }

    #[test]
    fn availability_choose_falls_back_to_previous_cycle_when_newest_excluded() {
        let d29 = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
        let d30 = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let leads: Vec<String> = (0..=120).step_by(3).map(|h| h.to_string()).collect();
        let mut days = BTreeMap::new();
        days.insert(
            d29,
            json!({"time": ["00:00", "12:00"], "leadtime_hour": leads}),
        );
        days.insert(d30, json!({"time": ["00:00"], "leadtime_hour": leads}));
        let mut availability = Availability {
            base: json!({}),
            constrained: json!({"date": ["2026-11-29/2026-11-30"]}),
            days,
            excluded_runs: BTreeSet::new(),
        };
        let target = Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap();
        let first = availability.choose_from_loaded(target).unwrap().unwrap();
        assert_eq!(first.day, d30);
        assert_eq!(first.clock, "00:00");
        assert_eq!(first.lead, 12);

        availability.exclude_run(&first);
        let fallback = availability.choose_from_loaded(target).unwrap().unwrap();
        assert_eq!(fallback.day, d29);
        assert_eq!(fallback.clock, "12:00");
        assert_eq!(fallback.lead, 24);

        availability.exclude_run(&fallback);
        let last = availability.choose_from_loaded(target).unwrap().unwrap();
        assert_eq!(last.day, d29);
        assert_eq!(last.clock, "00:00");
        assert_eq!(last.lead, 36);

        availability.exclude_run(&last);
        assert!(availability.choose_from_loaded(target).unwrap().is_none());
    }

    #[test]
    fn parse_step_long_validates_end_step_fallback_bounds() {
        assert_eq!(parse_step_long(0).unwrap(), 0);
        assert_eq!(parse_step_long(120).unwrap(), 120);
        assert_eq!(parse_step_long(999).unwrap(), 999);
        assert!(parse_step_long(-1).is_err());
        assert!(parse_step_long(1000).is_err());
    }
}
