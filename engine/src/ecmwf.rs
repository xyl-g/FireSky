//! Strict EC public/basic and separate offline hybrid-level input contracts.

use crate::grib::{EcCodes, Message, RegularLlSignature};
use crate::native::gfs::{FieldKey, GfsGrid};
use crate::tensor_bundle::{BundleWriter, SourceIdentity};
use chrono::{DateTime, Duration, SecondsFormat, TimeZone, Utc};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const LEVELS: [i32; 9] = [200, 250, 300, 400, 500, 600, 700, 850, 925];
pub const SOUNDING_EXTRA_LEVELS: [i32; 3] = [100, 150, 1000];
const PARAMETERS: [&str; 6] = ["gh", "r", "t", "w", "u", "v"];
const GRAVITY: f32 = 9.80665;
const MAX_RETAINED_VALUES: usize = 64_000_000;
pub const DEFAULT_MODEL_LEVELS: usize = 137;
// The complete catalog needs 54 pressure fields, four surface fields, and
// three messages per model level within the common 4096-message budget.
pub const MAX_MODEL_LEVELS: usize = (4096 - 58 - 17) / 3;

enum Catalog {
    Basic,
    Full(Vec<i32>),
}

impl Catalog {
    fn full(&self) -> bool {
        matches!(self, Self::Full(_))
    }

    fn levels(&self) -> &[i32] {
        match self {
            Self::Basic => &[],
            Self::Full(levels) => levels,
        }
    }

    fn retains(&self, field: &FieldKey) -> bool {
        field.0 != "hybrid" || self.levels().contains(&field.1)
    }
}

pub struct DecodeOptions<'a> {
    pub bbox: Option<[f64; 4]>,
    pub expected_cycle_utc: Option<&'a str>,
    pub expected_hour: Option<i64>,
    pub max_messages: usize,
    pub max_points: usize,
}

fn key(level_type: &str, level: i32, name: &str) -> FieldKey {
    (level_type.into(), level, name.into())
}

fn normalise_longitude(value: f32) -> f32 {
    (value + 180.0).rem_euclid(360.0) - 180.0
}

fn basic_proxy_rh_bounds(pressure_hpa: i32) -> (f32, f32) {
    match pressure_hpa {
        ..=400 => (50.0, 92.0),
        401..=700 => (60.0, 95.0),
        _ => (68.0, 96.0),
    }
}

fn basic_proxy_rh_support(rh_percent: f32, pressure_hpa: i32) -> f32 {
    if !rh_percent.is_finite() {
        return 0.0;
    }
    let (low, high) = basic_proxy_rh_bounds(pressure_hpa);
    ((rh_percent - low) / (high - low)).clamp(0.0, 1.0)
}

fn allocate_cover_across_levels(
    cover_percent: f32,
    levels: &[i32],
    rh_values: &[f32],
    fallback_level: Option<i32>,
    out: &mut [f32],
) {
    debug_assert!(levels.len() <= LEVELS.len() && out.len() == levels.len());
    out.fill(0.0);
    if !cover_percent.is_finite() || cover_percent <= 0.0 || levels.is_empty() {
        return;
    }
    let cover = cover_percent.clamp(0.0, 100.0);
    let mut supports = [0.0_f32; LEVELS.len()];
    let mut max_support = 0.0_f32;
    for (slot, (&pressure, &rh)) in supports.iter_mut().zip(levels.iter().zip(rh_values)) {
        let support = basic_proxy_rh_support(rh, pressure);
        *slot = support;
        max_support = max_support.max(support);
    }
    if max_support > 0.0 {
        for _ in 0..levels.len() {
            let mut segments = [(0usize, 0usize, 0.0_f32); LEVELS.len()];
            let mut segment_count = 0;
            let mut i = 0;
            while i < levels.len() {
                if supports[i] <= 0.0 {
                    i += 1;
                    continue;
                }
                let start = i;
                let mut peak = 0.0_f32;
                while i < levels.len() && supports[i] > 0.0 {
                    peak = peak.max(supports[i]);
                    i += 1;
                }
                segments[segment_count] = (start, i, peak);
                segment_count += 1;
            }
            if segment_count == 0 {
                break;
            }
            let total_weight: f32 = segments[..segment_count]
                .iter()
                .map(|segment| segment.2)
                .sum();
            let uncovered = 1.0 - cover / 100.0;
            out.fill(0.0);
            for &(start, end, peak) in &segments[..segment_count] {
                let segment_cover = if uncovered <= 0.0 {
                    1.0
                } else {
                    1.0 - uncovered.powf(peak / total_weight)
                } * 100.0;
                for (dst, &support) in out[start..end].iter_mut().zip(&supports[start..end]) {
                    *dst = (segment_cover * (support / peak)).clamp(0.0, 100.0);
                }
            }
            if cover <= 0.5 || !out.iter().any(|&v| v > 0.5) {
                return;
            }
            let mut pruned = false;
            for idx in 0..levels.len() {
                if supports[idx] > 0.0 && out[idx] <= 0.5 {
                    supports[idx] = 0.0;
                    pruned = true;
                }
            }
            if !pruned {
                return;
            }
        }
        return;
    }
    let mut best_index = 0;
    let mut best_norm = -2.0_f32;
    let mut best_is_fallback = false;
    let mut best_pressure = i32::MIN;
    for (i, (&pressure, &rh)) in levels.iter().zip(rh_values).enumerate() {
        let (_, high) = basic_proxy_rh_bounds(pressure);
        let norm = if rh.is_finite() { rh / high } else { -1.0 };
        let is_fallback = fallback_level == Some(pressure);
        let better = if (norm - best_norm).abs() > 1e-4 {
            norm > best_norm
        } else if is_fallback != best_is_fallback {
            is_fallback
        } else {
            pressure > best_pressure
        };
        if i == 0 || better {
            best_index = i;
            best_norm = norm;
            best_is_fallback = is_fallback;
            best_pressure = pressure;
        }
    }
    out[best_index] = cover;
}

fn basic_proxy_family(pressure_hpa: i32, surface_pressure_pa: Option<f32>) -> u8 {
    if let Some(surface_pressure_pa) =
        surface_pressure_pa.filter(|pressure| pressure.is_finite() && *pressure > 0.0)
    {
        let sigma = pressure_hpa as f32 * 100.0 / surface_pressure_pa;
        if sigma < 0.45 {
            0
        } else if sigma <= 0.8 {
            1
        } else {
            2
        }
    } else if pressure_hpa <= 400 {
        0
    } else if pressure_hpa <= 700 {
        1
    } else {
        2
    }
}

/// Allocate EC cloud cover vertically using RH gating and layer isolation.
///
/// When `layer_covers` (`[hcc, mcc, lcc]` %) is available, each family is
/// allocated strictly within its own pressure band (`200..=400`, `500..=700`,
/// `850..=925`), preventing high/low cloud from bleeding into dry middle layers
/// and preserving shallow sub-925 hPa low cloud at 925 hPa. When only legacy
/// `tcc` is cached, `tcc` is distributed strictly across RH-gated levels.
#[cfg(test)]
fn basic_proxy_column_cloud_fractions(
    tcc_percent: f32,
    rh_by_level: &[f32; LEVELS.len()],
    layer_covers: Option<[f32; 3]>,
) -> [f32; LEVELS.len()] {
    let families = std::array::from_fn(|idx| basic_proxy_family(LEVELS[idx], None));
    basic_proxy_column_cloud_fractions_for_levels(
        tcc_percent,
        rh_by_level,
        layer_covers,
        &families,
        &[true; LEVELS.len()],
    )
}

fn basic_proxy_column_cloud_fractions_for_levels(
    tcc_percent: f32,
    rh_by_level: &[f32; LEVELS.len()],
    layer_covers: Option<[f32; 3]>,
    families: &[u8; LEVELS.len()],
    above_terrain: &[bool; LEVELS.len()],
) -> [f32; LEVELS.len()] {
    let mut out = [0.0_f32; LEVELS.len()];
    let covers = layer_covers.unwrap_or([tcc_percent; 3]);
    for family in 0..if layer_covers.is_some() { 3 } else { 1 } {
        let mut selected_levels = [0_i32; LEVELS.len()];
        let mut selected_rh = [0.0_f32; LEVELS.len()];
        let mut selected_indices = [0usize; LEVELS.len()];
        let mut count = 0;
        for idx in 0..LEVELS.len() {
            if above_terrain[idx] && (layer_covers.is_none() || families[idx] == family as u8) {
                selected_levels[count] = LEVELS[idx];
                selected_rh[count] = rh_by_level[idx];
                selected_indices[count] = idx;
                count += 1;
            }
        }
        let mut allocated = [0.0_f32; LEVELS.len()];
        let fallback = if family == 0 && layer_covers.is_none() {
            Some(925)
        } else {
            None
        };
        allocate_cover_across_levels(
            covers[family],
            &selected_levels[..count],
            &selected_rh[..count],
            fallback,
            &mut allocated[..count],
        );
        for selected in 0..count {
            out[selected_indices[selected]] = allocated[selected];
        }
    }
    out
}

fn coordinate_bits(value: f32) -> u32 {
    if value == 0.0 {
        0
    } else {
        value.to_bits()
    }
}

fn validate_coordinates(
    latitudes: &[f32],
    longitudes: &[f32],
    shape: [usize; 2],
) -> Result<(), String> {
    if shape.contains(&0)
        || shape[0].checked_mul(shape[1]) != Some(latitudes.len())
        || longitudes.len() != latitudes.len()
        || latitudes.iter().chain(longitudes).any(|v| !v.is_finite())
    {
        return Err("EC native coordinates contain nonfinite values or invalid dimensions".into());
    }
    let unique = |mut bits: Vec<u32>| {
        bits.sort_unstable();
        !bits.windows(2).any(|pair| pair[0] == pair[1])
    };
    let ni = shape[1];
    let first_longitudes: Vec<_> = longitudes[..ni]
        .iter()
        .copied()
        .map(normalise_longitude)
        .collect();
    // Prove the Cartesian product directly for normal row-major scans.
    // Unusual scan orders still use the exact set-based contract below.
    if unique(
        first_longitudes
            .iter()
            .copied()
            .map(coordinate_bits)
            .collect(),
    ) && unique(
        latitudes
            .iter()
            .step_by(ni)
            .copied()
            .map(coordinate_bits)
            .collect(),
    ) && latitudes
        .chunks_exact(ni)
        .zip(longitudes.chunks_exact(ni))
        .all(|(lats, lons)| {
            lats.iter()
                .zip(lons)
                .zip(&first_longitudes)
                .all(|((&lat, &lon), &expected_lon)| {
                    lat == lats[0] && normalise_longitude(lon) == expected_lon
                })
        })
    {
        return Ok(());
    }
    let lats: BTreeSet<_> = latitudes.iter().map(|&v| coordinate_bits(v)).collect();
    let lons: BTreeSet<_> = longitudes
        .iter()
        .map(|&v| coordinate_bits(normalise_longitude(v)))
        .collect();
    let pairs: BTreeSet<_> = latitudes
        .iter()
        .zip(longitudes)
        .map(|(&a, &b)| (coordinate_bits(a), coordinate_bits(normalise_longitude(b))))
        .collect();
    if lats.len().checked_mul(lons.len()) != Some(latitudes.len()) || pairs.len() != latitudes.len()
    {
        return Err("EC native grid has missing or duplicated cells".into());
    }
    Ok(())
}

fn date(message: &Message<'_>, date_key: &[u8], time_key: &[u8]) -> Result<DateTime<Utc>, String> {
    let date = message.long(date_key)?;
    let time = message.long(time_key)?;
    let (hour, minute) = (time / 100, time % 100);
    if !(10_000_000..=99_999_999).contains(&date)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
    {
        return Err("EC invalid UTC date/time".into());
    }
    Utc.with_ymd_and_hms(
        (date / 10_000) as i32,
        ((date / 100) % 100) as u32,
        (date % 100) as u32,
        hour as u32,
        minute as u32,
        0,
    )
    .single()
    .ok_or_else(|| "EC invalid UTC date/time".into())
}

pub fn expected_cycle(value: &str) -> Result<DateTime<Utc>, String> {
    let date = DateTime::parse_from_rfc3339(value).map_err(|e| e.to_string())?;
    if date.offset().local_minus_utc() != 0 {
        return Err("EC expected cycle must be aware UTC".into());
    }
    Ok(date.with_timezone(&Utc))
}

pub fn published_step(hour: i64) -> bool {
    (0..=144).contains(&hour) && hour % 3 == 0 || (150..=360).contains(&hour) && hour % 6 == 0
}

struct Record {
    raw_key: FieldKey,
    units: String,
    raw: Vec<f32>,
    converted: Option<Vec<f32>>,
}

impl Record {
    fn values(&self) -> &[f32] {
        self.converted.as_deref().unwrap_or(&self.raw)
    }

    fn values_mut(&mut self) -> &mut [f32] {
        self.converted.get_or_insert_with(|| self.raw.clone())
    }
}

fn conversion(name: &str, level_type: &str, units: &str) -> Option<fn(f32) -> f32> {
    if name == "z" && level_type == "isobaricInhPa" {
        Some(|value| value / GRAVITY)
    } else if ["tcc", "hcc", "mcc", "lcc"].contains(&name) && units != "%" {
        Some(|value| value * 100.0)
    } else if name == "cc" && units == "%" {
        Some(|value| value / 100.0)
    } else {
        None
    }
}

pub struct InputTensor {
    pub latitudes: Vec<f32>,
    pub longitudes: Vec<f32>,
    native_latitudes: Vec<f32>,
    native_longitudes: Vec<f32>,
    shape: [usize; 2],
    cycle: DateTime<Utc>,
    valid_time: DateTime<Utc>,
    hour: i64,
    records: BTreeMap<FieldKey, Record>,
    terrain: Vec<f32>,
    surface_pressure: Option<Vec<f32>>,
    humidity_low: usize,
    humidity_high: usize,
    model_levels: Vec<i32>,
    hybrid_pv: Option<Vec<f32>>,
}

/// Existing basic-decoder callers may retain the original type name.
pub type BasicTensor = InputTensor;

struct Metadata {
    canonical: FieldKey,
    raw: FieldKey,
    units: String,
    cycle: DateTime<Utc>,
    valid_time: DateTime<Utc>,
    hour: i64,
    shape: [usize; 2],
}

fn metadata(message: &Message<'_>, catalog: &Catalog) -> Result<Option<Metadata>, String> {
    let level_type = message.string(b"typeOfLevel\0")?;
    let level = i32::try_from(message.long(b"level\0")?).map_err(|_| "EC invalid level")?;
    let name = message.string(b"shortName\0")?;
    let canonical = if level_type == "isobaricInhPa"
        && (LEVELS.contains(&level)
            || (SOUNDING_EXTRA_LEVELS.contains(&level)
                && ["gh", "z", "r", "t", "u", "v"].contains(&name.as_str())))
        && (PARAMETERS.contains(&name.as_str()) || name == "z")
    {
        key(
            "isobaricInhPa",
            level,
            if name == "z" { "gh" } else { &name },
        )
    } else if level_type == "surface" && level == 0 && name == "z" {
        key("surface", 0, "z")
    } else if !catalog.full() && level_type == "surface" && level == 0 && name == "sp" {
        key("surface", 0, "sp")
    } else if (level_type == "surface"
        && level == 0
        && ["2t", "2d", "10u", "10v"].contains(&name.as_str()))
        || (level_type == "heightAboveGround"
            && level == 2
            && ["2t", "2d"].contains(&name.as_str()))
        || (level_type == "heightAboveGround"
            && level == 10
            && ["10u", "10v"].contains(&name.as_str()))
        || (catalog.full()
            && level == 0
            && name == "lnsp"
            && ["surface", "hybrid", "hybridLevel"].contains(&level_type.as_str()))
    {
        key("surface", 0, &name)
    } else if catalog.full()
        && ["hybrid", "hybridLevel"].contains(&level_type.as_str())
        && level > 0
        && ["cc", "clwc", "ciwc"].contains(&name.as_str())
    {
        key("hybrid", level, &name)
    } else if !catalog.full() && level == 0 {
        match name.as_str() {
            "tcc"
                if [
                    "entireAtmosphere",
                    "atmosphere",
                    "entireAtmosphereSingleLayer",
                ]
                .contains(&level_type.as_str()) =>
            {
                key("entireAtmosphere", 0, "tcc")
            }
            "hcc"
                if [
                    "surface",
                    "highCloudLayer",
                    "entireAtmosphere",
                    "atmosphere",
                    "entireAtmosphereSingleLayer",
                ]
                .contains(&level_type.as_str()) =>
            {
                key("highCloudLayer", 0, "hcc")
            }
            "mcc"
                if [
                    "surface",
                    "middleCloudLayer",
                    "entireAtmosphere",
                    "atmosphere",
                    "entireAtmosphereSingleLayer",
                ]
                .contains(&level_type.as_str()) =>
            {
                key("middleCloudLayer", 0, "mcc")
            }
            "lcc"
                if [
                    "surface",
                    "lowCloudLayer",
                    "entireAtmosphere",
                    "atmosphere",
                    "entireAtmosphereSingleLayer",
                ]
                .contains(&level_type.as_str()) =>
            {
                key("lowCloudLayer", 0, "lcc")
            }
            _ => return Ok(None),
        }
    } else {
        return Ok(None);
    };
    let units = message.string(b"units\0")?;
    let accepted: &[&str] = match name.as_str() {
        "gh" => &["gpm", "m"],
        "z" => &["m**2 s**-2", "m2 s-2", "m^2 s^-2", "m**2 s^-2"],
        "sp" => &["Pa"],
        "r" => &["%"],
        "t" | "2t" | "2d" => &["K"],
        "w" => &["Pa s**-1", "Pa s-1", "Pa s^-1", "Pa/s"],
        "u" | "v" | "10u" | "10v" => &["m s**-1", "m s-1", "m s^-1", "m/s"],
        "tcc" | "hcc" | "mcc" | "lcc" => &["%", "(0 - 1)", "0 - 1", "1"],
        "cc" => &["%", "(0 - 1)", "0 - 1", "1"],
        "clwc" | "ciwc" => &["kg kg**-1", "kg kg-1", "kg/kg"],
        "lnsp" => &["Numeric", "ln(Pa)", "1"],
        _ => unreachable!(),
    };
    if !accepted.contains(&units.as_str()) {
        return Err(format!("EC {:?} units={units:?}", canonical));
    }
    let cycle = date(message, b"dataDate\0", b"dataTime\0")
        .or_else(|_| date(message, b"date\0", b"time\0"))?;
    let hour: f64 = message
        .string(b"step\0")?
        .parse()
        .map_err(|_| "EC invalid step")?;
    if message.long(b"stepUnits\0")? != 1
        || !hour.is_finite()
        || !(0.0..=1_000_000.0).contains(&hour)
        || hour.fract() != 0.0
    {
        return Err("EC step must be nonnegative integer hours".into());
    }
    let stream = message
        .string(b"marsStream\0")
        .or_else(|_| message.string(b"stream\0"))?;
    let legacy_scda = stream == "scda"
        && cycle.date_naive() < chrono::NaiveDate::from_ymd_opt(2026, 5, 12).unwrap()
        && [6, 18].contains(&chrono::Timelike::hour(&cycle));
    if message
        .string(b"marsType\0")
        .or_else(|_| message.string(b"type\0"))?
        != "fc"
        || (stream != "oper" && !legacy_scda)
    {
        return Err(
            "EC messages must have type=fc and stream=oper (legacy 06/18Z scda accepted)".into(),
        );
    }
    let ni = message.long(b"Ni\0")?;
    let nj = message.long(b"Nj\0")?;
    if message.string(b"gridType\0")? != "regular_ll" || ni <= 0 || nj <= 0 {
        return Err("EC requires a regular_ll grid with positive Ni/Nj".into());
    }
    Ok(Some(Metadata {
        canonical,
        raw: (level_type, level, name),
        units,
        cycle,
        valid_time: date(message, b"validityDate\0", b"validityTime\0")?,
        hour: hour as i64,
        shape: [nj as usize, ni as usize],
    }))
}

fn validate_bbox(bbox: Option<[f64; 4]>) -> Result<Option<[f32; 4]>, String> {
    if let Some([west, east, north, south]) = bbox {
        if ![west, east, north, south].iter().all(|v| v.is_finite())
            || !(-180.0..=180.0).contains(&west)
            || !(-180.0..=180.0).contains(&east)
            || !(-90.0..=90.0).contains(&north)
            || !(-90.0..=90.0).contains(&south)
            || south > north
        {
            return Err("EC invalid bbox [west,east,north,south]".into());
        }
        Ok(Some([west as f32, east as f32, north as f32, south as f32]))
    } else {
        Ok(None)
    }
}

/// Cache admission checks only headers, as the existing basic adapter does.
/// Full numerical/coordinate validation remains the decoder's responsibility.
pub fn probe_basic(
    codes: &EcCodes,
    path: &Path,
    cycle: DateTime<Utc>,
    hour: i64,
) -> Result<Value, String> {
    if !published_step(hour) {
        return Err("EC forecast hour is not on the published open-data step grid".into());
    }
    let mut seen = BTreeSet::new();
    let mut shape = None;
    codes.visit_file(path, 4096, |message| {
        let Some(meta) = metadata(message, &Catalog::Basic)? else {
            return Ok(());
        };
        if !seen.insert(meta.canonical.clone()) {
            return Err("EC duplicate canonical field".into());
        }
        if meta.cycle != cycle {
            return Err("EC cache messages do not share the expected cycle".into());
        }
        if meta.canonical == key("surface", 0, "z") {
            if meta.hour != 0 && meta.hour != hour {
                return Err("EC surface geopotential step is not static or forecast step".into());
            }
        } else if meta.hour != hour || meta.valid_time != cycle + Duration::hours(hour) {
            return Err("EC cache forecast steps or valid times disagree".into());
        }
        if shape.is_some_and(|shape| shape != meta.shape) {
            return Err("EC cache messages do not share one native grid shape".into());
        }
        shape = Some(meta.shape);
        Ok(())
    })?;
    for level in LEVELS {
        for parameter in PARAMETERS {
            if !seen.contains(&key("isobaricInhPa", level, parameter)) {
                return Err(format!("EC missing required field {level}/{parameter}"));
            }
        }
    }
    for field in [key("surface", 0, "z"), key("entireAtmosphere", 0, "tcc")] {
        if !seen.contains(&field) {
            return Err(format!("EC missing required field {field:?}"));
        }
    }
    Ok(json!({"supported":true,"contract":"public-open-data/basic",
        "native_grid_shape":shape,"required_field_count":seen.len(),
        "numeric_values_validated":false}))
}

pub fn decode_basic(
    codes: &EcCodes,
    path: &Path,
    bbox: Option<[f64; 4]>,
    expected_cycle_utc: Option<&str>,
    expected_hour: Option<i64>,
    max_messages: usize,
    max_points: usize,
) -> Result<BasicTensor, String> {
    decode(
        codes,
        path,
        Catalog::Basic,
        DecodeOptions {
            bbox,
            expected_cycle_utc,
            expected_hour,
            max_messages,
            max_points,
        },
    )
}

pub fn decode_full(
    codes: &EcCodes,
    path: &Path,
    model_levels: Vec<i32>,
    options: DecodeOptions<'_>,
) -> Result<InputTensor, String> {
    if model_levels.is_empty()
        || model_levels.len() > MAX_MODEL_LEVELS
        || model_levels
            .iter()
            .enumerate()
            .any(|(i, &v)| v != i as i32 + 1)
    {
        return Err(format!(
            "EC full model levels must be the complete sequence 1..N, N <= {MAX_MODEL_LEVELS}"
        ));
    }
    decode(codes, path, Catalog::Full(model_levels), options)
}

/// Decode only the surface geopotential (z) field for the terrain prepass.
///
/// Regional bundles cover whole continents; the full basic catalog retains
/// ~38 fields per cell and exceeds `MAX_RETAINED_VALUES` for large regional
/// envelopes. The prepass only samples orography, so this reads the single z
/// message (static hour 0 or the forecast step, matching `probe_basic`) and
/// returns elevation in metres on the bbox-selected cells.
pub fn decode_basic_terrain(
    codes: &EcCodes,
    path: &Path,
    bbox: Option<[f64; 4]>,
    expected_cycle_utc: Option<&str>,
    expected_hour: Option<i64>,
    max_messages: usize,
    max_points: usize,
) -> Result<GfsGrid, String> {
    let bbox = validate_bbox(bbox)?;
    let expected_cycle = expected_cycle_utc.map(expected_cycle).transpose()?;
    if expected_hour.is_some_and(|hour| !published_step(hour)) {
        return Err("EC expected forecast hour is not on the published open-data step grid".into());
    }
    if !(1..=5_000_000).contains(&max_points) {
        return Err("EC max_points must be 1..5000000".into());
    }
    let mut grid: Option<GfsGrid> = None;
    codes.visit_while(path, max_messages, |message| {
        let level_type = message.string(b"typeOfLevel\0")?;
        let level = message.long(b"level\0")?;
        let name = message.string(b"shortName\0")?;
        if level_type != "surface" || level != 0 || name != "z" {
            return Ok(true);
        }
        let units = message.string(b"units\0")?;
        if !["m**2 s**-2", "m2 s-2", "m^2 s^-2", "m**2 s^-2"].contains(&units.as_str()) {
            return Err(format!("EC surface z units={units:?}"));
        }
        let cycle = date(message, b"dataDate\0", b"dataTime\0")
            .or_else(|_| date(message, b"date\0", b"time\0"))?;
        if expected_cycle.is_some_and(|expected| expected != cycle) {
            return Err("EC messages do not share the expected cycle".into());
        }
        let hour: f64 = message
            .string(b"step\0")?
            .parse()
            .map_err(|_| "EC invalid step")?;
        if message.long(b"stepUnits\0")? != 1
            || !hour.is_finite()
            || !(0.0..=1_000_000.0).contains(&hour)
            || hour.fract() != 0.0
        {
            return Err("EC step must be nonnegative integer hours".into());
        }
        let hour = hour as i64;
        if hour != 0 && expected_hour.is_some_and(|expected| hour != expected) {
            return Err("EC surface geopotential step is not static or forecast step".into());
        }
        let count = message.size(b"values\0")?;
        if count == 0 || count > max_points {
            return Err("EC invalid grid shape or decoded point limit exceeded".into());
        }
        let latitudes: Vec<f32> = message
            .array(b"latitudes\0", count)?
            .into_iter()
            .map(|v| v as f32)
            .collect();
        let longitudes: Vec<f32> = message
            .array(b"longitudes\0", count)?
            .into_iter()
            .map(|v| v as f32)
            .collect();
        let ni = message.long(b"Ni\0")?;
        let nj = message.long(b"Nj\0")?;
        if message.string(b"gridType\0")? != "regular_ll" || ni <= 0 || nj <= 0 {
            return Err("EC requires a regular_ll grid with positive Ni/Nj".into());
        }
        validate_coordinates(&latitudes, &longitudes, [nj as usize, ni as usize])?;
        let indices: Vec<usize> = (0..count)
            .filter(|&i| {
                bbox.is_none_or(|[west, east, north, south]| {
                    let lon = normalise_longitude(longitudes[i]);
                    latitudes[i] >= south
                        && latitudes[i] <= north
                        && crate::native::gfs::longitude_in_bounds(
                            lon.into(),
                            west.into(),
                            east.into(),
                        )
                })
            })
            .collect();
        if indices.is_empty() {
            return Err("EC native grid has no cells inside bbox".into());
        }
        let values = message.values(count)?;
        let elevation: Vec<f32> = indices.iter().map(|&i| values[i] / GRAVITY).collect();
        if elevation
            .iter()
            .any(|v| !v.is_finite() || !(-500.0..=9000.0).contains(v))
        {
            return Err("EC surface geopotential produces invalid terrain elevation".into());
        }
        let mut terrain = GfsGrid::new(
            indices.iter().map(|&i| latitudes[i]).collect(),
            indices
                .iter()
                .map(|&i| normalise_longitude(longitudes[i]))
                .collect(),
        );
        terrain.insert(key("surface", 0, "orog"), elevation)?;
        grid = Some(terrain);
        Ok(false)
    })?;
    grid.ok_or_else(|| "EC GRIB has no surface geopotential field".into())
}

fn hybrid_coordinates(message: &Message<'_>, levels: usize) -> Result<Option<Vec<f64>>, String> {
    let limit = 2 * (levels + 1);
    if let Some(pv) = message.optional_array(b"pv\0", limit)? {
        return Ok(Some(pv));
    }
    let a = message.optional_array(b"hybridA\0", levels + 1)?;
    let b = message.optional_array(b"hybridB\0", levels + 1)?;
    Ok(match (a, b) {
        (Some(mut a), Some(b)) if a.len() == b.len() => {
            a.extend(b);
            Some(a)
        }
        _ => None,
    })
}

fn decode(
    codes: &EcCodes,
    path: &Path,
    catalog: Catalog,
    options: DecodeOptions<'_>,
) -> Result<InputTensor, String> {
    let bbox = validate_bbox(options.bbox)?;
    let expected_cycle = options.expected_cycle_utc.map(expected_cycle).transpose()?;
    if options
        .expected_hour
        .is_some_and(|hour| !published_step(hour))
    {
        return Err("EC expected forecast hour is not on the published open-data step grid".into());
    }
    if !(1..=5_000_000).contains(&options.max_points) {
        return Err("EC max_points must be 1..5000000".into());
    }
    let mut records = BTreeMap::new();
    let mut native_latitudes: Vec<f32> = Vec::new();
    let mut native_longitudes: Vec<f32> = Vec::new();
    let mut indices = Vec::new();
    let mut shape = [0, 0];
    let mut cycle = None;
    let mut forecast = None;
    let mut terrain_step = None;
    let mut retained = 0;
    let mut seen = BTreeSet::new();
    let mut declared_shape = None;
    let mut hybrid_pv: Option<Vec<f64>> = None;
    let mut cached_sig: Option<RegularLlSignature> = None;
    codes.visit_file(path, options.max_messages, |message| {
        let Some(meta) = metadata(message, &catalog)? else {
            return Ok(());
        };
        if !seen.insert(meta.canonical.clone()) {
            return Err(format!("EC duplicate canonical field {:?}", meta.canonical));
        }
        if cycle.is_some_and(|cycle| cycle != meta.cycle)
            || expected_cycle.is_some_and(|cycle| cycle != meta.cycle)
        {
            return Err("EC messages do not share the expected cycle".into());
        }
        cycle = Some(meta.cycle);
        let is_terrain = meta.canonical == key("surface", 0, "z");
        if is_terrain {
            // Bundles carry surface z either as a static analysis (hour 0)
            // or at the forecast step; probe_basic accepts both, and the
            // terrain prepass decodes non-zero hours from the same bundles.
            if meta.hour != 0 && options.expected_hour.is_some_and(|hour| meta.hour != hour) {
                return Err("EC surface geopotential step is not static or forecast step".into());
            }
            terrain_step = Some(meta.hour);
        } else {
            let time = meta
                .cycle
                .checked_add_signed(Duration::hours(meta.hour))
                .ok_or("EC forecast time overflow")?;
            if time != meta.valid_time
                || forecast.is_some_and(|(h, t)| h != meta.hour || t != meta.valid_time)
                || options.expected_hour.is_some_and(|hour| hour != meta.hour)
            {
                return Err("EC forecast steps or valid times disagree".into());
            }
            forecast = Some((meta.hour, meta.valid_time));
        }
        if declared_shape.is_some_and(|shape| shape != meta.shape) {
            return Err("EC messages do not share one native grid shape".into());
        }
        declared_shape = Some(meta.shape);
        if meta.canonical.0 == "hybrid" {
            let pv = hybrid_coordinates(message, catalog.levels().len())?;
            if meta.canonical.2 == "cc" && catalog.retains(&meta.canonical) && pv.is_none() {
                return Err("EC model cloud fraction is missing hybrid A/B coordinates".into());
            }
            if let Some(pv) = pv {
                if pv.len() != 2 * (catalog.levels().len() + 1)
                    || hybrid_pv.as_ref().is_some_and(|previous| previous != &pv)
                {
                    return Err("EC hybrid A/B coordinate lengths or values disagree".into());
                }
                hybrid_pv = Some(pv);
            }
        }
        // The reference probes extra model-level metadata, but only retains
        // the explicitly requested complete 1..N catalog's values.
        if !catalog.retains(&meta.canonical) {
            return Ok(());
        }
        let count = message.size(b"values\0")?;
        if count == 0
            || count > options.max_points
            || meta.shape[0].checked_mul(meta.shape[1]) != Some(count)
        {
            return Err("EC invalid grid shape or decoded point limit exceeded".into());
        }
        let msg_sig = message.regular_ll_signature(count)?;
        let reuse_coords = !native_latitudes.is_empty()
            && shape == meta.shape
            && cached_sig.is_some()
            && msg_sig == cached_sig;
        if !reuse_coords {
            let latitudes: Vec<f32> = message
                .array(b"latitudes\0", count)?
                .into_iter()
                .map(|v| v as f32)
                .collect();
            let longitudes: Vec<f32> = message
                .array(b"longitudes\0", count)?
                .into_iter()
                .map(|v| v as f32)
                .collect();
            if native_latitudes.is_empty() {
                validate_coordinates(&latitudes, &longitudes, meta.shape)?;
                indices = (0..count)
                    .filter(|&i| {
                        bbox.is_none_or(|[west, east, north, south]| {
                            let lon = normalise_longitude(longitudes[i]);
                            latitudes[i] >= south
                                && latitudes[i] <= north
                                && crate::native::gfs::longitude_in_bounds(
                                    lon.into(),
                                    west.into(),
                                    east.into(),
                                )
                        })
                    })
                    .collect();
                if indices.is_empty() {
                    return Err("EC native grid has no cells inside bbox".into());
                }
                native_latitudes = latitudes;
                native_longitudes = longitudes;
                shape = meta.shape;
                cached_sig = msg_sig;
            } else if shape != meta.shape
                || latitudes != native_latitudes
                || longitudes != native_longitudes
            {
                return Err("EC messages do not share one native coordinate grid".into());
            }
        }
        retained += indices.len();
        if retained > MAX_RETAINED_VALUES {
            return Err("EC retained value limit exceeded (64000000)".into());
        }
        let full_values = message.values(count)?;
        // Missing values outside the selected bbox must also fail, as in the reference.
        if full_values.iter().any(|v| !v.is_finite()) {
            return Err(format!("EC {:?} contains missing values", meta.canonical));
        }
        let raw: Vec<f32> = indices.iter().map(|&i| full_values[i]).collect();
        let converted = conversion(&meta.raw.2, &meta.canonical.0, &meta.units)
            .map(|convert| raw.iter().copied().map(convert).collect());
        records.insert(
            meta.canonical,
            Record {
                raw_key: meta.raw,
                units: meta.units,
                raw,
                converted,
            },
        );
        Ok(())
    })?;
    for level in LEVELS {
        for parameter in PARAMETERS {
            if !records.contains_key(&key("isobaricInhPa", level, parameter)) {
                return Err(format!("EC missing required field {level}/{parameter}"));
            }
        }
    }
    let mut required = vec![key("surface", 0, "z")];
    if catalog.full() {
        required.extend(["lnsp", "2t", "2d"].map(|name| key("surface", 0, name)));
        for &level in catalog.levels() {
            required.extend(["cc", "clwc", "ciwc"].map(|name| key("hybrid", level, name)));
        }
    } else {
        required.push(key("entireAtmosphere", 0, "tcc"));
    }
    for required in required {
        if !records.contains_key(&required) {
            return Err(format!("EC missing required field {required:?}"));
        }
    }
    let (hour, valid_time) = forecast.ok_or("EC no forecast fields")?;
    if ![Some(0), Some(hour)].contains(&terrain_step) {
        return Err("EC surface geopotential step is not static or forecast step".into());
    }
    let mut humidity_low = 0;
    let mut humidity_high = 0;
    for level in LEVELS {
        let humidity = records.get_mut(&key("isobaricInhPa", level, "r")).unwrap();
        if humidity
            .values()
            .iter()
            .any(|&v| !v.is_finite() || !(-5.0..=140.0).contains(&v))
        {
            return Err("EC relative humidity is outside [-5, 140]%".into());
        }
        let low = humidity.values().iter().filter(|&&v| v < 0.0).count();
        let high = humidity.values().iter().filter(|&&v| v > 100.0).count();
        humidity_low += low;
        humidity_high += high;
        if low + high > 0 {
            for value in humidity.values_mut() {
                *value = value.clamp(0.0, 100.0);
            }
        }
        if records[&key("isobaricInhPa", level, "t")]
            .values()
            .iter()
            .any(|v| !(120.0..=380.0).contains(v))
        {
            return Err("EC temperature is invalid".into());
        }
    }
    for level in SOUNDING_EXTRA_LEVELS {
        if let Some(humidity) = records.get_mut(&key("isobaricInhPa", level, "r")) {
            if humidity
                .values()
                .iter()
                .any(|&v| !v.is_finite() || !(-5.0..=140.0).contains(&v))
            {
                return Err("EC relative humidity is outside [-5, 140]%".into());
            }
            if humidity
                .values()
                .iter()
                .any(|&v| !(0.0..=100.0).contains(&v))
            {
                for value in humidity.values_mut() {
                    *value = value.clamp(0.0, 100.0);
                }
            }
        }
        if let Some(temp) = records.get(&key("isobaricInhPa", level, "t")) {
            if temp.values().iter().any(|v| !(120.0..=380.0).contains(v)) {
                return Err("EC temperature is invalid".into());
            }
        }
    }
    let terrain: Vec<f32> = records[&key("surface", 0, "z")]
        .values()
        .iter()
        .map(|v| v / GRAVITY)
        .collect();
    if terrain
        .iter()
        .any(|v| !v.is_finite() || !(-500.0..=9000.0).contains(v))
    {
        return Err("EC surface geopotential produces invalid terrain elevation".into());
    }
    let surface_pressure = if let Some(sp) = records.get(&key("surface", 0, "sp")) {
        Some(sp.values().to_vec())
    } else if catalog.full() {
        records.get(&key("surface", 0, "lnsp")).map(|record| {
            record
                .values()
                .iter()
                .map(|&v| if v.is_finite() { v.exp() } else { f32::NAN })
                .collect::<Vec<f32>>()
        })
    } else {
        None
    };
    if surface_pressure.as_ref().is_some_and(|values| {
        values
            .iter()
            .any(|value| !(10_000.0..=120_000.0).contains(value))
    }) {
        return Err("EC surface pressure is outside 10000..120000 Pa".into());
    }
    if !catalog.full() {
        for cloud_key in [
            key("entireAtmosphere", 0, "tcc"),
            key("highCloudLayer", 0, "hcc"),
            key("middleCloudLayer", 0, "mcc"),
            key("lowCloudLayer", 0, "lcc"),
        ] {
            if let Some(record) = records.get_mut(&cloud_key) {
                if record
                    .values()
                    .iter()
                    .any(|&v| !v.is_finite() || !(-0.05..=100.05).contains(&v))
                {
                    return Err(format!("EC public {} cloud cover is invalid", cloud_key.2));
                }
                for value in record.values_mut() {
                    *value = value.clamp(0.0, 100.0);
                }
            }
        }
    }
    for &level in catalog.levels() {
        if records[&key("hybrid", level, "cc")]
            .values()
            .iter()
            .any(|v| !(0.0..=1.0).contains(v))
            || ["clwc", "ciwc"].iter().any(|name| {
                records[&key("hybrid", level, name)]
                    .values()
                    .iter()
                    .any(|v| *v < 0.0)
            })
        {
            return Err("EC model-level cloud fraction or condensate is invalid".into());
        }
    }
    let hybrid_pv = hybrid_pv.map(|pv| pv.into_iter().map(|v| v as f32).collect::<Vec<_>>());
    if catalog.full()
        && hybrid_pv
            .as_ref()
            .is_none_or(|pv| pv.iter().any(|v| !v.is_finite()))
    {
        return Err("EC full catalog requires finite float32 hybrid A/B coordinates".into());
    }
    Ok(InputTensor {
        latitudes: indices.iter().map(|&i| native_latitudes[i]).collect(),
        longitudes: indices
            .iter()
            .map(|&i| normalise_longitude(native_longitudes[i]))
            .collect(),
        native_latitudes,
        native_longitudes,
        shape,
        cycle: cycle.ok_or("EC no cycle")?,
        valid_time,
        hour,
        records,
        terrain,
        surface_pressure,
        humidity_low,
        humidity_high,
        model_levels: catalog.levels().to_vec(),
        hybrid_pv,
    })
}

impl InputTensor {
    pub fn has_layer_cloud_cover(&self) -> bool {
        self.model_levels.is_empty()
            && self.records.contains_key(&key("highCloudLayer", 0, "hcc"))
            && self
                .records
                .contains_key(&key("middleCloudLayer", 0, "mcc"))
            && self.records.contains_key(&key("lowCloudLayer", 0, "lcc"))
    }

    pub fn metadata(&self) -> Value {
        let has_layers = self.has_layer_cloud_cover();
        let mut metadata = json!({
            "contract": "public-open-data/basic", "resolution": "0p25", "grid_type": "regular_ll",
            "cycle_utc": self.cycle.to_rfc3339_opts(SecondsFormat::Secs, false),
            "valid_time_utc": self.valid_time.to_rfc3339_opts(SecondsFormat::Secs, false),
            "forecast_hour": self.hour, "native_grid_shape": self.shape, "pressure_levels": LEVELS,
            "layer_cloud_cover_available": has_layers,
            "surface_pressure_available": self.surface_pressure.is_some(),
            "raw_keys": self.records.values().map(|r| &r.raw_key).collect::<Vec<_>>(),
            "raw_units": self.records.values().map(|r| &r.units).collect::<Vec<_>>(),
            "value_diagnostics": {
                "relative_humidity_below_zero_count": self.humidity_low,
                "relative_humidity_above_100_count": self.humidity_high,
                "relative_humidity_clipped_count": self.humidity_low + self.humidity_high,
            },
            "unsupported_reasons": if has_layers {
                vec!["unsupported_missing_model_level_cloud_fields"]
            } else {
                vec![
                    "unsupported_missing_model_level_cloud_fields",
                    "public_open_data_only_total_cloud_cover",
                ]
            },
        });
        if !self.model_levels.is_empty() {
            metadata["contract"] = json!("full-catalog/offline-bundle");
            metadata["decoder_backend"] = json!("rust-ec-full-v1");
            metadata["model_level_numbers"] = json!(self.model_levels);
            metadata["unsupported_reasons"] = json!([]);
        }
        metadata
    }

    pub fn write(&self, root: &Path, source: SourceIdentity) -> Result<BundleWriter, String> {
        let cells = self.latitudes.len() as u64;
        let full = !self.model_levels.is_empty();
        let mut writer = BundleWriter::create(
            root,
            if full {
                "ecmwf-full-v1"
            } else {
                "ecmwf-basic-v1"
            },
            source,
            self.metadata(),
        )?;
        for (name, values) in [
            ("latitudes", self.latitudes.as_slice()),
            ("longitudes", self.longitudes.as_slice()),
            ("native_latitudes", self.native_latitudes.as_slice()),
            ("native_longitudes", self.native_longitudes.as_slice()),
            ("terrain", self.terrain.as_slice()),
            (
                "surface_geopotential",
                self.records[&key("surface", 0, "z")].values(),
            ),
        ] {
            writer.f32(name, &[values.len() as u64], values.iter().copied())?;
        }
        let mut sounding = crate::sounding::Arrays::default();
        let cell_count = cells as usize;
        let sample = |slice: Option<&[f32]>, cell: usize| slice.map_or(f32::NAN, |values| values[cell]);
        let record_values = |kind: &str, level: i32, name: &str| {
            self.records
                .get(&key(kind, level, name))
                .map(|r| r.values())
        };
        let surface_sp = self.surface_pressure.as_deref();
        let surface_2t = record_values("surface", 0, "2t");
        let surface_2d = record_values("surface", 0, "2d");
        let surface_10u = record_values("surface", 0, "10u");
        let surface_10v = record_values("surface", 0, "10v");
        let mut surface = Vec::with_capacity(cell_count.saturating_mul(5));
        for cell in 0..cell_count {
            surface.extend_from_slice(&[
                sample(surface_sp, cell),
                sample(surface_2t, cell),
                sample(surface_2d, cell),
                sample(surface_10u, cell),
                sample(surface_10v, cell),
            ]);
        }
        sounding.surface = surface.iter().any(|v| v.is_finite()).then_some(surface);
        let extra_levels: Vec<(i32, [Option<&[f32]>; 5])> = SOUNDING_EXTRA_LEVELS
            .into_iter()
            .filter_map(|p| {
                let slices = [
                    record_values("isobaricInhPa", p, "gh"),
                    record_values("isobaricInhPa", p, "t"),
                    record_values("isobaricInhPa", p, "r"),
                    record_values("isobaricInhPa", p, "u"),
                    record_values("isobaricInhPa", p, "v"),
                ];
                slices.iter().any(Option::is_some).then_some((p, slices))
            })
            .collect();
        sounding.levels_hpa = extra_levels.iter().map(|(p, _)| *p).collect();
        sounding.extra.reserve(
            cell_count
                .saturating_mul(extra_levels.len())
                .saturating_mul(5),
        );
        for cell in 0..cell_count {
            for (_, slices) in &extra_levels {
                let gh = sample(slices[0], cell);
                let temp_k = sample(slices[1], cell);
                let raw_rh = sample(slices[2], cell);
                let rh = if raw_rh.is_finite() && temp_k.is_finite() {
                    crate::native::cloud::normalize_rh_to_water(
                        raw_rh,
                        temp_k,
                        crate::native::cloud::RhReference::MixedOrIce,
                    )
                } else {
                    raw_rh
                };
                let u = sample(slices[3], cell);
                let v = sample(slices[4], cell);
                sounding.extra.extend_from_slice(&[gh, temp_k, rh, u, v]);
            }
        }
        sounding.write(&mut writer, cells as usize)?;
        if full {
            for (name, field) in [
                ("lnsp", "lnsp"),
                ("surface_temperature", "2t"),
                ("surface_dewpoint", "2d"),
            ] {
                writer.f32(
                    name,
                    &[cells],
                    self.records[&key("surface", 0, field)]
                        .values()
                        .iter()
                        .copied(),
                )?;
            }
            let pv = self.hybrid_pv.as_ref().ok_or("missing hybrid A/B")?;
            let half = self.model_levels.len() + 1;
            writer.f32("hybrid_a", &[half as u64], pv[..half].iter().copied())?;
            writer.f32("hybrid_b", &[half as u64], pv[half..].iter().copied())?;
            for name in ["cc", "clwc", "ciwc"] {
                writer.f32(
                    &format!("model_{name}"),
                    &[self.model_levels.len() as u64, cells],
                    self.model_levels.iter().flat_map(|&level| {
                        self.records[&key("hybrid", level, name)]
                            .values()
                            .iter()
                            .copied()
                    }),
                )?;
            }
        } else {
            for (name, field_name) in [("surface_temperature", "2t"), ("surface_dewpoint", "2d")] {
                if let Some(record) = self.records.get(&key("surface", 0, field_name)) {
                    writer.f32(name, &[cells], record.values().iter().copied())?;
                }
            }
            if let Some(surface_pressure) = &self.surface_pressure {
                writer.f32(
                    "surface_pressure",
                    &[cells],
                    surface_pressure.iter().copied(),
                )?;
            }
            writer.f32(
                "total_cloud",
                &[cells],
                self.records[&key("entireAtmosphere", 0, "tcc")]
                    .values()
                    .iter()
                    .copied(),
            )?;
            if self.has_layer_cloud_cover() {
                for (name, field_key) in [
                    ("high_cloud", key("highCloudLayer", 0, "hcc")),
                    ("middle_cloud", key("middleCloudLayer", 0, "mcc")),
                    ("low_cloud", key("lowCloudLayer", 0, "lcc")),
                ] {
                    writer.f32(
                        name,
                        &[cells],
                        self.records[&field_key].values().iter().copied(),
                    )?;
                }
            }
        }
        for parameter in PARAMETERS {
            writer.f32(
                parameter,
                &[LEVELS.len() as u64, cells],
                LEVELS.iter().flat_map(|&level| {
                    self.records[&key("isobaricInhPa", level, parameter)]
                        .values()
                        .iter()
                        .copied()
                }),
            )?;
        }
        writer.f32(
            "raw_fields",
            &[self.records.len() as u64, cells],
            self.records.values().flat_map(|r| r.raw.iter().copied()),
        )?;
        Ok(writer)
    }

    /// Explicit EC-basic TCC/RH proxy; missing condensates stay missing.
    pub fn native_grid(&self) -> Result<(GfsGrid, f64), String> {
        if !self.model_levels.is_empty() {
            return Err("EC full hybrid fields must not use the basic TCC/RH proxy".into());
        }
        let mut order: Vec<_> = (0..self.latitudes.len()).collect();
        order.sort_by(|&a, &b| {
            self.latitudes[a]
                .partial_cmp(&self.latitudes[b])
                .unwrap()
                .then_with(|| self.longitudes[a].partial_cmp(&self.longitudes[b]).unwrap())
        });
        let latitudes: Vec<_> = order.iter().map(|&i| self.latitudes[i]).collect();
        let longitudes: Vec<_> = order.iter().map(|&i| self.longitudes[i]).collect();
        let axis = |values: &[f32]| {
            let mut unique = values.to_vec();
            unique.sort_by(|a, b| a.partial_cmp(b).unwrap());
            unique.dedup();
            unique
        };
        let lat_axis = axis(&latitudes);
        let lon_axis = axis(&longitudes);
        if lat_axis.len().checked_mul(lon_axis.len()) != Some(order.len()) {
            return Err("EC proxy requires a complete rectangular grid".into());
        }
        let mut spacing: Option<f64> = None;
        for (axis, circular) in [(&lat_axis, false), (&lon_axis, true)] {
            if axis.len() > 1 {
                let mut delta = axis
                    .windows(2)
                    .map(|v| f64::from(v[1] - v[0]))
                    .fold(f64::INFINITY, f64::min);
                if circular {
                    delta = delta
                        .min(f64::from(lon_axis[0]) + 360.0 - f64::from(*lon_axis.last().unwrap()));
                }
                if delta <= 0.0 || spacing.is_some_and(|spacing| (spacing - delta).abs() > 1e-4) {
                    return Err("EC proxy requires equally spaced latitude/longitude axes".into());
                }
                if spacing.is_none() {
                    spacing = Some(delta);
                }
            }
        }
        // A dateline-crossing regional envelope normalizes longitudes into
        // [-180, 180], which introduces a single circular seam (e.g. 179.75 ->
        // -180). The axis is still uniformly spaced around the circle; detect
        // that one seam and accept it. Geometry::canonicalize rotates the seam
        // downstream, so the proxy grid stays rectangular and equally spaced.
        let regular_axis = |axis: &[f32], delta: f64| -> bool {
            axis.windows(2)
                .all(|v| (v[1] as f64 - v[0] as f64 - delta).abs() <= 1e-4)
        };
        if lon_axis.len() > 1 {
            let delta = spacing.unwrap();
            if !regular_axis(&lon_axis, delta) {
                let breaks: Vec<usize> = (0..lon_axis.len())
                    .filter(|&i| {
                        let next = if i + 1 == lon_axis.len() {
                            lon_axis[0] as f64 + 360.0
                        } else {
                            lon_axis[i + 1] as f64
                        };
                        (next - lon_axis[i] as f64 - delta).abs() > 1e-4
                    })
                    .collect();
                if breaks.len() != 1 {
                    return Err("EC proxy requires equally spaced latitude/longitude axes".into());
                }
            }
        }
        if lat_axis.len() > 1 && !regular_axis(&lat_axis, spacing.unwrap()) {
            return Err("EC proxy requires equally spaced latitude/longitude axes".into());
        }
        let spacing = spacing.ok_or("EC proxy requires at least one non-singleton axis")?;
        let ordered = |values: &[f32]| order.iter().map(|&i| values[i]).collect::<Vec<_>>();
        let mut fields = BTreeMap::new();
        for (field_key, record) in &self.records {
            if (field_key.0 == "isobaricInhPa" && SOUNDING_EXTRA_LEVELS.contains(&field_key.1))
                || (field_key.0 == "surface"
                    && ["sp", "2t", "2d", "10u", "10v"].contains(&field_key.2.as_str()))
            {
                let canonical = match field_key.2.as_str() {
                    "2t" | "2d" => key("heightAboveGround", 2, &field_key.2),
                    "10u" | "10v" => key("heightAboveGround", 10, &field_key.2),
                    _ => field_key.clone(),
                };
                fields.insert(canonical, ordered(record.values()));
            }
        }
        fields.insert(key("surface", 0, "orog"), ordered(&self.terrain));
        fields.insert(
            key("surface", 0, "z"),
            ordered(self.records[&key("surface", 0, "z")].values()),
        );
        let tcc = self.records[&key("entireAtmosphere", 0, "tcc")].values();
        fields.insert(key("surface", 0, "tcc"), ordered(tcc));
        let layer_covers = if self.has_layer_cloud_cover() {
            let hcc = self.records[&key("highCloudLayer", 0, "hcc")].values();
            let mcc = self.records[&key("middleCloudLayer", 0, "mcc")].values();
            let lcc = self.records[&key("lowCloudLayer", 0, "lcc")].values();
            fields.insert(key("highCloudLayer", 0, "hcc"), ordered(hcc));
            fields.insert(key("middleCloudLayer", 0, "mcc"), ordered(mcc));
            fields.insert(key("lowCloudLayer", 0, "lcc"), ordered(lcc));
            Some((hcc, mcc, lcc))
        } else {
            None
        };
        let rh_slices: [&[f32]; LEVELS.len()] = std::array::from_fn(|level_idx| {
            self.records[&key("isobaricInhPa", LEVELS[level_idx], "r")].values()
        });
        let height_slices: [&[f32]; LEVELS.len()] = std::array::from_fn(|level_idx| {
            self.records[&key("isobaricInhPa", LEVELS[level_idx], "gh")].values()
        });
        let mut level_tcc: [Vec<f32>; LEVELS.len()] =
            std::array::from_fn(|_| Vec::with_capacity(order.len()));
        let mut level_families: [Vec<f32>; LEVELS.len()] =
            std::array::from_fn(|_| Vec::with_capacity(order.len()));
        for &i in &order {
            let rh_col: [f32; LEVELS.len()] = std::array::from_fn(|idx| rh_slices[idx][i]);
            let surface_pressure = self.surface_pressure.as_ref().map(|values| values[i]);
            let mut families =
                std::array::from_fn(|idx| basic_proxy_family(LEVELS[idx], surface_pressure));
            let above_terrain: [bool; LEVELS.len()] = std::array::from_fn(|idx| {
                height_slices[idx][i].is_finite() && height_slices[idx][i] > self.terrain[i] + 25.0
            });
            let layers = layer_covers.map(|(h, m, l)| [h[i], m[i], l[i]]);
            if let Some(covers) = layers {
                let active_families = covers.iter().filter(|cover| **cover > 0.0).count();
                if active_families == 1 {
                    if let Some(target_family) = covers.iter().position(|cover| *cover > 0.0) {
                        let represented = (0..LEVELS.len())
                            .any(|idx| above_terrain[idx] && families[idx] == target_family as u8);
                        if !represented {
                            let fallback_idx = if target_family == 0 {
                                (0..LEVELS.len())
                                    .filter(|&idx| above_terrain[idx])
                                    .min_by_key(|&idx| LEVELS[idx])
                            } else {
                                (0..LEVELS.len())
                                    .filter(|&idx| above_terrain[idx])
                                    .max_by_key(|&idx| LEVELS[idx])
                            };
                            if let Some(fallback_idx) = fallback_idx {
                                families[fallback_idx] = target_family as u8;
                            }
                        }
                    }
                }
            }
            let allocated = basic_proxy_column_cloud_fractions_for_levels(
                tcc[i],
                &rh_col,
                layers,
                &families,
                &above_terrain,
            );
            for (idx, val) in allocated.into_iter().enumerate() {
                level_tcc[idx].push(val);
                level_families[idx].push(families[idx] as f32);
            }
        }
        for (level_idx, level) in LEVELS.into_iter().enumerate() {
            for parameter in PARAMETERS {
                fields.insert(
                    key("isobaricInhPa", level, parameter),
                    ordered(self.records[&key("isobaricInhPa", level, parameter)].values()),
                );
            }
            fields.insert(
                key("isobaricInhPa", level, "tcc"),
                std::mem::take(&mut level_tcc[level_idx]),
            );
            fields.insert(
                key("cloudFamily", level, "family"),
                std::mem::take(&mut level_families[level_idx]),
            );
            for name in ["clwmr", "icmr"] {
                fields.insert(
                    key("isobaricInhPa", level, name),
                    vec![f32::NAN; order.len()],
                );
            }
        }
        Ok((
            GfsGrid {
                latitudes,
                longitudes,
                fields,
            },
            spacing,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ec_basic_sounding_bundle_and_native_grid_preserve_scoring_layers() {
        let record = |kind: &str, p: i32, name: &str, value: f32| Record {
            raw_key: key(kind, p, name),
            units: String::new(),
            raw: vec![value; 4],
            converted: None,
        };
        let mut records = BTreeMap::new();
        for p in LEVELS {
            for name in PARAMETERS {
                let value = match name {
                    "gh" => 44000.0 * (1.0 - (p as f32 / 1013.25).powf(0.19)),
                    "t" => 260.0,
                    "r" => 70.0,
                    _ => 0.0,
                };
                records.insert(
                    key("isobaricInhPa", p, name),
                    record("isobaricInhPa", p, name, value),
                );
            }
        }
        for (name, value) in [("z", 0.0), ("2t", 290.0), ("2d", 285.0), ("sp", 101000.0)] {
            records.insert(key("surface", 0, name), record("surface", 0, name, value));
        }
        records.insert(
            key("entireAtmosphere", 0, "tcc"),
            record("entireAtmosphere", 0, "tcc", 50.0),
        );
        let cycle = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
        let mut tensor = InputTensor {
            latitudes: vec![1.0, 1.0, 0.0, 0.0],
            longitudes: vec![0.0, 1.0, 0.0, 1.0],
            native_latitudes: vec![1.0, 1.0, 0.0, 0.0],
            native_longitudes: vec![0.0, 1.0, 0.0, 1.0],
            shape: [2, 2],
            cycle,
            valid_time: cycle + Duration::hours(9),
            hour: 9,
            records,
            terrain: vec![0.0; 4],
            surface_pressure: Some(vec![101000.0; 4]),
            humidity_low: 0,
            humidity_high: 0,
            model_levels: Vec::new(),
            hybrid_pv: None,
        };
        let before = tensor.native_grid().unwrap().0;
        for p in SOUNDING_EXTRA_LEVELS {
            for (name, value) in [
                ("gh", 16000.0),
                ("t", 220.0),
                ("r", 60.0),
                ("u", 20.0),
                ("v", 5.0),
            ] {
                tensor.records.insert(
                    key("isobaricInhPa", p, name),
                    record("isobaricInhPa", p, name, value),
                );
            }
        }
        for name in ["10u", "10v"] {
            tensor
                .records
                .insert(key("surface", 0, name), record("surface", 0, name, 3.0));
        }
        let after = tensor.native_grid().unwrap().0;
        for (key, values) in &before.fields {
            assert!(values
                .iter()
                .zip(&after.fields[key])
                .all(|(a, b)| a.to_bits() == b.to_bits()));
        }
        let sounding = crate::sounding::Arrays::from_grid(&after, &SOUNDING_EXTRA_LEVELS);
        assert_eq!(sounding.levels_hpa, vec![100, 150, 1000]);
        assert_eq!(sounding.surface.unwrap()[3], 3.0);
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.grib");
        std::fs::write(&source, b"fixture").unwrap();
        let path = tensor
            .write(
                &temp.path().join("bundle"),
                crate::tensor_bundle::source_identity(&source).unwrap(),
            )
            .unwrap()
            .commit(&source)
            .unwrap();
        let manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for name in [
            "surface_temperature",
            "surface_dewpoint",
            "sounding_surface",
            "sounding_extra",
            "sounding_extra_levels_hpa",
        ] {
            assert!(manifest["arrays"][name].is_object(), "{name}");
        }
        assert_eq!(
            manifest["arrays"]["sounding_extra"]["shape"],
            json!([4, 3, 5])
        );
        assert_eq!(LEVELS.len(), 9);
    }
    /// Regression for the dateline-crossing regional EC proxy grid: the
    /// multi-region envelope wraps across +/-180, so the normalized longitude
    /// axis carries one circular seam. native_grid must accept that seam and
    /// produce a rectangular proxy grid instead of rejecting the spacing.
    #[test]
    fn ec_proxy_native_grid_accepts_dateline_seam() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
        let cache = root.join(".cache/ecmwf");
        let cycle = chrono::Utc
            .with_ymd_and_hms(2026, 11, 12, 12, 0, 0)
            .unwrap();
        let bundle = crate::ecmwf_data::path(&cache, cycle, 21);
        if !bundle.is_file() {
            return;
        }
        let codes = crate::grib::EcCodes::load().unwrap();
        let bbox = [44.75, 173.25, 69.25, 2.75];
        let area_bbox = crate::desktop_context::ec_regional_model_bbox(bbox, 1000.0).unwrap();
        // The envelope must actually wrap across the dateline for this test.
        assert!(area_bbox[0] > area_bbox[1], "expected a wrapped envelope");
        let tensor = decode_basic(
            &codes,
            &bundle,
            Some(area_bbox),
            Some("2026-11-12T12:00:00+00:00"),
            Some(21),
            4096,
            5_000_000,
        )
        .unwrap();
        let (grid, spacing) = tensor
            .native_grid()
            .expect("dateline seam must be accepted");
        assert!((spacing - 0.25).abs() < 1e-6);
        assert!(grid
            .fields
            .contains_key(&("surface".into(), 0, "orog".into())));
        assert!(grid.latitudes.len() > 100_000);
    }

    #[test]
    fn converts_units_once_and_copies_only_when_values_change() {
        for (name, level_type, units) in [
            ("gh", "isobaricInhPa", "gpm"),
            ("z", "surface", "m**2 s**-2"),
            ("r", "isobaricInhPa", "%"),
            ("cc", "hybrid", "(0 - 1)"),
            ("clwc", "hybrid", "kg kg**-1"),
            ("tcc", "entireAtmosphere", "%"),
        ] {
            assert!(conversion(name, level_type, units).is_none());
        }
        assert_eq!(conversion("cc", "hybrid", "%").unwrap()(25.0), 0.25);
        for name in ["tcc", "hcc", "mcc", "lcc"] {
            let level_type = if name == "tcc" {
                "entireAtmosphere"
            } else {
                "surface"
            };
            assert!(conversion(name, level_type, "%").is_none());
            assert_eq!(conversion(name, level_type, "(0 - 1)").unwrap()(0.25), 25.0);
            assert_eq!(conversion(name, level_type, "1").unwrap()(0.75), 75.0);
        }
        assert_eq!(
            conversion("z", "isobaricInhPa", "m**2 s**-2").unwrap()(GRAVITY),
            1.0
        );
        let mut record = Record {
            raw_key: key("isobaricInhPa", 500, "r"),
            units: "%".into(),
            raw: vec![-1.0, 101.0, -0.0],
            converted: None,
        };
        assert_eq!(record.values().as_ptr(), record.raw.as_ptr());
        for value in record.values_mut() {
            *value = value.clamp(0.0, 100.0);
        }
        assert_eq!(record.values(), &[0.0, 100.0, -0.0]);
        assert_eq!(record.raw[..2], [-1.0, 101.0]);
        assert_eq!(record.raw[2].to_bits(), (-0.0_f32).to_bits());
        assert_eq!(record.values()[2].to_bits(), (-0.0_f32).to_bits());
    }

    #[test]
    fn ec_basic_proxy_never_fabricates_mid_cloud_in_dry_middle_layer() {
        // Suzhou 2026-12-02 dawn-like column: moist high deck (300/400 hPa),
        // bone-dry middle levels (500/600/700 hPa RH = 19/20/29% or 5/5/4%),
        // moist/dry low levels, high TCC/HCC.
        let rh = [34.0, 23.0, 80.0, 62.0, 19.0, 20.0, 29.0, 38.0, 57.0];
        let legacy = basic_proxy_column_cloud_fractions(85.0, &rh, None);
        assert_eq!(legacy[4], 0.0, "500 hPa dry level must stay clear");
        assert_eq!(legacy[5], 0.0, "600 hPa dry level must stay clear");
        assert_eq!(legacy[6], 0.0, "700 hPa dry level must stay clear");
        assert!(
            legacy[2] > 80.0,
            "300 hPa moist level must receive high cover"
        );

        let layered = basic_proxy_column_cloud_fractions(85.0, &rh, Some([80.0, 0.0, 0.0]));
        assert_eq!(layered[4], 0.0);
        assert_eq!(layered[5], 0.0);
        assert_eq!(layered[6], 0.0);
        assert_eq!(layered[7], 0.0);
        assert_eq!(layered[8], 0.0);
        assert!((layered[2] - 80.0).abs() < 1e-4);
    }

    #[test]
    fn ec_basic_proxy_pure_low_cloud_overcast_never_fabricates_upper_burnable_cloud() {
        let rh = [15.0, 20.0, 25.0, 30.0, 25.0, 20.0, 35.0, 92.0, 95.0];
        for layer_covers in [None, Some([0.0, 0.0, 95.0])] {
            let out = basic_proxy_column_cloud_fractions(95.0, &rh, layer_covers);
            for (idx, level) in LEVELS.iter().enumerate() {
                if *level <= 700 {
                    assert_eq!(
                        out[idx], 0.0,
                        "{level} hPa must stay clear under pure low cloud"
                    );
                }
            }
            assert!(
                out[7] >= 75.0,
                "850 hPa low cloud should remain strong: {}",
                out[7]
            );
            assert!(
                (out[8] - 95.0).abs() < 1e-4,
                "925 hPa should retain full cover"
            );
        }
    }

    #[test]
    fn ec_basic_proxy_high_cloud_never_smears_into_dry_low_layers() {
        let rh = [40.0, 35.0, 88.0, 82.0, 20.0, 15.0, 22.0, 38.0, 57.0];
        for layer_covers in [None, Some([85.0, 0.0, 0.0])] {
            let out = basic_proxy_column_cloud_fractions(85.0, &rh, layer_covers);
            assert_eq!(out[4], 0.0);
            assert_eq!(out[5], 0.0);
            assert_eq!(out[6], 0.0);
            assert_eq!(
                out[7], 0.0,
                "850 hPa dry layer must not get phantom local low cloud"
            );
            assert_eq!(
                out[8], 0.0,
                "925 hPa dry layer must not get phantom local low cloud"
            );
            assert!(out[2] >= 80.0);
        }
    }

    #[test]
    fn ec_basic_proxy_preserves_shallow_sub_925hpa_low_cloud_under_inversion() {
        // Shallow winter Yangtze-Delta low cloud below 925 hPa: 850 hPa dry (35%),
        // 925 hPa sub-threshold (65%), upper levels dry (20-30%), LCC = 85%.
        let rh = [20.0, 20.0, 25.0, 30.0, 20.0, 20.0, 25.0, 35.0, 65.0];
        for layer_covers in [Some([0.0, 0.0, 85.0]), None] {
            let out = basic_proxy_column_cloud_fractions(85.0, &rh, layer_covers);
            for idx in 0..8 {
                assert_eq!(out[idx], 0.0, "level {} should be 0", LEVELS[idx]);
            }
            assert!(
                (out[8] - 85.0).abs() < 1e-4,
                "925 hPa must retain shallow LCC"
            );
        }
    }

    #[test]
    fn ec_basic_proxy_zero_cover_always_zero_even_with_high_rh() {
        let rh = [98.0; LEVELS.len()];
        assert_eq!(
            basic_proxy_column_cloud_fractions(0.0, &rh, None),
            [0.0; LEVELS.len()]
        );
        assert_eq!(
            basic_proxy_column_cloud_fractions(95.0, &rh, Some([0.0, 0.0, 0.0])),
            [0.0; LEVELS.len()]
        );
    }

    #[test]
    fn ec_basic_proxy_multi_deck_high_plus_low_with_dry_mid_preserves_both() {
        // Suzhou 400 km two-deck profile: high deck at 300 hPa (95% RH) +
        // low deck at 850/925 hPa (96/84% RH), bone-dry middle (5% RH).
        let rh = [45.0, 40.0, 95.0, 60.0, 5.0, 5.0, 5.0, 96.0, 84.0];
        let out = basic_proxy_column_cloud_fractions(92.0, &rh, Some([80.0, 0.0, 80.0]));
        assert!((out[2] - 80.0).abs() < 1e-4);
        assert_eq!(out[4], 0.0);
        assert_eq!(out[5], 0.0);
        assert_eq!(out[6], 0.0);
        assert!((out[7] - 80.0).abs() < 1e-4);
        assert!(out[8] > 40.0 && out[8] <= 80.0);
    }

    #[test]
    fn separated_wet_high_cloud_segments_preserve_the_input_cover() {
        let rh = [92.0, 20.0, 92.0, 20.0, 20.0, 20.0, 20.0, 20.0, 20.0];
        let families = [0; LEVELS.len()];
        let above = [true; LEVELS.len()];
        let fractions = basic_proxy_column_cloud_fractions_for_levels(
            50.0,
            &rh,
            Some([50.0, 0.0, 0.0]),
            &families,
            &above,
        );
        assert!((fractions[0] - 29.289_322).abs() < 1e-3);
        assert_eq!(fractions[1], 0.0);
        assert!((fractions[2] - 29.289_322).abs() < 1e-3);

        let mut extra = [f32::NAN; crate::native::derivation::EXTRA_FIELDS];
        extra[0] = 0.0;
        let rows = [
            [
                fractions[0],
                92.0,
                f32::NAN,
                f32::NAN,
                12_000.0,
                220.0,
                0.0,
                0.0,
                0.0,
            ],
            [
                fractions[1],
                20.0,
                f32::NAN,
                f32::NAN,
                11_000.0,
                230.0,
                0.0,
                0.0,
                0.0,
            ],
            [
                fractions[2],
                92.0,
                f32::NAN,
                f32::NAN,
                9_500.0,
                240.0,
                0.0,
                0.0,
                0.0,
            ],
        ];
        let raw = crate::native::derivation::RawGrid {
            levels: LEVELS[..3].to_vec(),
            latitudes: vec![30.0],
            longitudes: vec![120.0],
            rows: rows.to_vec(),
            extras: vec![extra],
            family_overrides: Some(families[..3].to_vec()),
            semantics: [0; 3],
        };
        let derived = crate::native::derivation::derive(&raw).unwrap();
        assert!((derived.columns[0][0] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn ec_basic_uses_surface_pressure_sigma_for_highland_low_cloud() {
        let cycle = Utc.with_ymd_and_hms(2026, 12, 1, 12, 0, 0).unwrap();
        let latitudes = vec![30.0, 30.0, 30.25, 30.25];
        let longitudes = vec![120.0, 120.25, 120.0, 120.25];
        let mut records = BTreeMap::new();
        let add =
            |records: &mut BTreeMap<FieldKey, Record>, field: FieldKey, units: &str, value: f32| {
                records.insert(
                    field.clone(),
                    Record {
                        raw_key: field,
                        units: units.into(),
                        raw: vec![value; 4],
                        converted: None,
                    },
                );
            };
        add(&mut records, key("surface", 0, "z"), "m**2 s**-2", 35_794.2);
        add(&mut records, key("entireAtmosphere", 0, "tcc"), "%", 80.0);
        for (kind, name, value) in [
            ("highCloudLayer", "hcc", 0.0),
            ("middleCloudLayer", "mcc", 0.0),
            ("lowCloudLayer", "lcc", 80.0),
        ] {
            add(&mut records, key(kind, 0, name), "%", value);
        }
        for level in LEVELS {
            let height = 44_330.0 * (1.0 - (level as f32 / 1_013.25).powf(0.190_263));
            let rh = if level == 600 { 95.0 } else { 20.0 };
            for (name, units, value) in [
                ("gh", "gpm", height),
                ("r", "%", rh),
                ("t", "K", 270.0),
                ("w", "Pa s**-1", 0.0),
                ("u", "m s**-1", 0.0),
                ("v", "m s**-1", 0.0),
            ] {
                add(
                    &mut records,
                    key("isobaricInhPa", level, name),
                    units,
                    value,
                );
            }
        }
        let tensor = InputTensor {
            latitudes: latitudes.clone(),
            longitudes: longitudes.clone(),
            native_latitudes: latitudes,
            native_longitudes: longitudes,
            shape: [2, 2],
            cycle,
            valid_time: cycle + Duration::hours(9),
            hour: 9,
            records,
            terrain: vec![3_650.0; 4],
            surface_pressure: Some(vec![65_000.0; 4]),
            humidity_low: 0,
            humidity_high: 0,
            model_levels: Vec::new(),
            hybrid_pv: None,
        };
        let (grid, _) = tensor.native_grid().unwrap();
        let raw = crate::native::derivation::RawGrid::from_gfs(&grid).unwrap();
        let families = raw.family_overrides.as_ref().unwrap();
        assert!(families.chunks_exact(LEVELS.len()).all(|cell| cell[5] == 2));
        let derived = crate::native::derivation::derive(&raw).unwrap();
        assert!(derived.columns[0][2] >= 0.79);
        assert_eq!(derived.columns[0][0], 0.0);
        assert_eq!(derived.columns[0][1], 0.0);
    }

    #[test]
    fn native_grid_and_derivation_respect_ec_layer_cloud_isolation() {
        fn build_tensor(
            tcc: f32,
            rh_col: [f32; LEVELS.len()],
            layers: Option<[f32; 3]>,
        ) -> InputTensor {
            let lats = vec![31.0, 31.0, 31.25, 31.25];
            let lons = vec![120.5, 120.75, 120.5, 120.75];
            let heights = [
                11800.0_f32,
                10400.0,
                9200.0,
                7200.0,
                5600.0,
                4200.0,
                3000.0,
                1500.0,
                750.0,
            ];
            let temps = [
                218.0_f32, 224.0, 232.0, 246.0, 258.0, 267.0, 274.0, 281.0, 285.0,
            ];
            let mut records = BTreeMap::new();
            let make_rec = |k: FieldKey, units: &str, v: f32| Record {
                raw_key: k,
                units: units.into(),
                raw: vec![v; 4],
                converted: None,
            };
            records.insert(
                key("surface", 0, "z"),
                make_rec(key("surface", 0, "z"), "m**2 s**-2", 20.0),
            );
            records.insert(
                key("entireAtmosphere", 0, "tcc"),
                make_rec(key("entireAtmosphere", 0, "tcc"), "%", tcc),
            );
            if let Some([hcc, mcc, lcc]) = layers {
                records.insert(
                    key("highCloudLayer", 0, "hcc"),
                    make_rec(key("highCloudLayer", 0, "hcc"), "%", hcc),
                );
                records.insert(
                    key("middleCloudLayer", 0, "mcc"),
                    make_rec(key("middleCloudLayer", 0, "mcc"), "%", mcc),
                );
                records.insert(
                    key("lowCloudLayer", 0, "lcc"),
                    make_rec(key("lowCloudLayer", 0, "lcc"), "%", lcc),
                );
            }
            for (idx, &level) in LEVELS.iter().enumerate() {
                records.insert(
                    key("isobaricInhPa", level, "gh"),
                    make_rec(key("isobaricInhPa", level, "gh"), "gpm", heights[idx]),
                );
                records.insert(
                    key("isobaricInhPa", level, "r"),
                    make_rec(key("isobaricInhPa", level, "r"), "%", rh_col[idx]),
                );
                records.insert(
                    key("isobaricInhPa", level, "t"),
                    make_rec(key("isobaricInhPa", level, "t"), "K", temps[idx]),
                );
                for name in ["w", "u", "v"] {
                    records.insert(
                        key("isobaricInhPa", level, name),
                        make_rec(key("isobaricInhPa", level, name), "m s**-1", 0.0),
                    );
                }
            }
            let cycle = expected_cycle("2026-12-01T12:00:00Z").unwrap();
            InputTensor {
                latitudes: lats.clone(),
                longitudes: lons.clone(),
                native_latitudes: lats,
                native_longitudes: lons,
                shape: [2, 2],
                cycle,
                valid_time: cycle + Duration::hours(9),
                hour: 9,
                records,
                terrain: vec![2.0; 4],
                humidity_low: 0,
                humidity_high: 0,
                model_levels: Vec::new(),
                hybrid_pv: None,
                surface_pressure: None,
            }
        }

        // Case A: Suzhou-like high cloud + dry middle + dry local low
        let tensor_a = build_tensor(
            81.0,
            [40.0, 88.0, 92.0, 45.0, 19.0, 20.0, 29.0, 38.0, 57.0],
            Some([80.0, 0.0, 0.0]),
        );
        assert!(tensor_a.has_layer_cloud_cover());
        for lons in [
            [179.75, -180.0, 179.75, -180.0],
            [-180.0, -179.75, -180.0, -179.75],
        ] {
            let mut seam = build_tensor(80.0, [70.0; LEVELS.len()], Some([80.0, 0.0, 0.0]));
            seam.longitudes = lons.to_vec();
            seam.native_longitudes = lons.to_vec();
            assert!((seam.native_grid().unwrap().1 - 0.25).abs() < 1e-6);
        }
        assert_eq!(
            tensor_a.metadata()["layer_cloud_cover_available"],
            json!(true)
        );
        let (grid_a, spacing) = tensor_a.native_grid().unwrap();
        assert!((spacing - 0.25).abs() < 1e-6);
        assert!(grid_a.fields.contains_key(&key("highCloudLayer", 0, "hcc")));
        assert!(grid_a
            .fields
            .contains_key(&key("middleCloudLayer", 0, "mcc")));
        assert!(grid_a.fields.contains_key(&key("lowCloudLayer", 0, "lcc")));
        let raw_a = crate::native::derivation::RawGrid::from_gfs(&grid_a).unwrap();
        let derived_a = crate::native::derivation::derive(&raw_a).unwrap();
        assert!(
            derived_a.columns[0][0] >= 0.70,
            "high cloud should stay strong, got {}",
            derived_a.columns[0][0]
        );
        assert_eq!(derived_a.columns[0][1], 0.0, "dry mid must stay 0");
        assert_eq!(derived_a.columns[0][2], 0.0, "dry low must stay 0");
        for p in &derived_a.profiles[4..7] {
            assert_eq!(p[6], 0.0, "500-700 hPa profile fraction must be 0");
            assert_eq!(p[13], 0.0, "500-700 hPa profile presence must be 0");
        }

        // Case B: Pure low-cloud overcast (both with layer fields and legacy TCC-only)
        for layers in [Some([0.0, 0.0, 95.0]), None] {
            let tensor_b = build_tensor(
                95.0,
                [15.0, 20.0, 25.0, 30.0, 25.0, 20.0, 35.0, 92.0, 95.0],
                layers,
            );
            let (grid_b, _) = tensor_b.native_grid().unwrap();
            let raw_b = crate::native::derivation::RawGrid::from_gfs(&grid_b).unwrap();
            let derived_b = crate::native::derivation::derive(&raw_b).unwrap();
            assert_eq!(derived_b.columns[0][0], 0.0, "high cloud must be 0");
            assert_eq!(derived_b.columns[0][1], 0.0, "middle cloud must be 0");
            assert!(
                derived_b.columns[0][2] >= 0.85,
                "low cloud column amount must be >= 0.85, got {}",
                derived_b.columns[0][2]
            );
        }

        // Weak bridge layer yielding <= 0.5% fraction is pruned so derivation
        // does not split into two 50% decks and overshoot to 75%.
        let mut bridge_rh = [20.0_f32; LEVELS.len()];
        bridge_rh[1] = 92.0; // 250 hPa
        bridge_rh[2] = 50.1; // 300 hPa
        bridge_rh[3] = 92.0; // 400 hPa
        let tensor_bridge = build_tensor(50.0, bridge_rh, Some([50.0, 0.0, 0.0]));
        let (grid_bridge, _) = tensor_bridge.native_grid().unwrap();
        let raw_bridge = crate::native::derivation::RawGrid::from_gfs(&grid_bridge).unwrap();
        let derived_bridge = crate::native::derivation::derive(&raw_bridge).unwrap();
        assert!(
            (derived_bridge.columns[0][0] - 0.50).abs() < 0.02,
            "50% hcc across [92, 50.1, 92] must stay near 0.50 instead of 0.75 overshoot, got {}",
            derived_bridge.columns[0][0]
        );
    }
    #[test]
    fn cartesian_proof_and_fallback_accept_all_scan_permutations() {
        fn permutations(order: &mut [usize], start: usize) {
            if start == order.len() {
                let latitudes: Vec<_> = order
                    .iter()
                    .map(|i| if *i < 3 { -0.0 } else { 1.0 })
                    .collect();
                let longitudes: Vec<_> =
                    order.iter().map(|i| [179.0, 180.0, 181.0][i % 3]).collect();
                assert!(validate_coordinates(&latitudes, &longitudes, [2, 3]).is_ok());
                assert!(validate_coordinates(&latitudes, &longitudes, [3, 2]).is_ok());
                let mut duplicate_lats = latitudes.clone();
                let mut duplicate_lons = longitudes.clone();
                duplicate_lats[0] = duplicate_lats[1];
                duplicate_lons[0] = duplicate_lons[1];
                assert!(validate_coordinates(&duplicate_lats, &duplicate_lons, [2, 3]).is_err());
                return;
            }
            for i in start..order.len() {
                order.swap(start, i);
                permutations(order, start + 1);
                order.swap(start, i);
            }
        }
        permutations(&mut [0, 1, 2, 3, 4, 5], 0);
        assert!(validate_coordinates(&[f32::NAN], &[100.0], [1, 1]).is_err());
        assert!(validate_coordinates(&[0.0], &[100.0], [0, 1]).is_err());
    }

    #[test]
    fn validates_published_cadence_and_utc() {
        for hour in [0, 3, 144, 150, 360] {
            assert!(published_step(hour));
        }
        for hour in [-1, 1, 145, 147, 361] {
            assert!(!published_step(hour));
        }
        assert!(expected_cycle("2026-11-09T12:00:00+00:00").is_ok());
        assert!(expected_cycle("2026-11-09T12:00:00+08:00").is_err());
        assert!(expected_cycle("2026-11-09T12:00:00").is_err());
    }
}
