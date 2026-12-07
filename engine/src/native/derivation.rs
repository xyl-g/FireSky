//! Canonical pressure-grid to regional cloud-column/profile derivation.

use crate::native::{cloud, cloud_structure, gfs};
use rayon::prelude::*;
use std::slice;

pub const RAW_FIELDS: usize = 9;
pub const EXTRA_FIELDS: usize = 15;
pub const COLUMN_FIELDS: usize = 36;
pub const PROFILE_FIELDS: usize = 24;
pub const MAX_CELLS: usize = 500_000;
/// Wrapped (antimeridian) envelopes decode one bounded grid per longitude
/// segment and stitch them; the union may reach two segment budgets while
/// every individual decode stays within MAX_CELLS.
pub const MAX_WRAPPED_CELLS: usize = 2 * MAX_CELLS;
const DEPTH: [f32; 11] = [
    2200., 2000., 1800., 1500., 1200., 900., 700., 550., 500., 450., 300.,
];

fn clean(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(f32::MIN, f32::MAX)
    }
}
fn unit(v: f32) -> f32 {
    clean(v).clamp(0.0, 1.0)
}
fn max(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else {
        a.max(b)
    }
}
fn min(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else {
        a.min(b)
    }
}
fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-8 + 1e-5 * b.abs()
}
fn base_family(level: i32) -> usize {
    if level <= 400 {
        0
    } else if level <= 700 {
        1
    } else {
        2
    }
}

/// Cell-major raw rows: fraction, RH, liquid, ice, height, temperature, omega, u, v.
/// Extras: terrain, visibility, precipitation, three aggregate fractions,
/// three raw high-cloud products, then three bottom/top pressure pairs in Pa.
pub struct RawGrid {
    pub levels: Vec<i32>,
    pub latitudes: Vec<f32>,
    pub longitudes: Vec<f32>,
    pub rows: Vec<[f32; RAW_FIELDS]>,
    pub extras: Vec<[f32; EXTRA_FIELDS]>,
    /// Optional cell-major family assignment from EC-basic sigma layers.
    pub family_overrides: Option<Vec<u8>>,
    /// 0: missing, 1: instantaneous, 2: average.
    pub semantics: [u8; 3],
}

pub struct DerivedGrid {
    pub levels: Vec<i32>,
    pub columns: Vec<[f32; COLUMN_FIELDS]>,
    /// Cell-major, then pressure-level order.
    pub profiles: Vec<[f32; PROFILE_FIELDS]>,
    /// Cell-major, then pressure-level resolved family (`0=high`, `1=mid`, `2=low`).
    pub families: Vec<u8>,
}

impl RawGrid {
    pub fn from_gfs(grid: &gfs::GfsGrid) -> Result<Self, String> {
        let cells = grid.latitudes.len();
        if cells == 0 || cells > MAX_WRAPPED_CELLS || grid.longitudes.len() != cells {
            return Err("invalid canonical grid dimensions (1..1000000 cells)".into());
        }
        for ((kind, level, name), values) in &grid.fields {
            if values.len() != cells {
                return Err("canonical field size mismatch".into());
            }
            let bounds = if [
                "tcc", "tcdc", "hcc", "avg_hcc", "hcdc", "mcc", "avg_mcc", "mcdc", "lcc",
                "avg_lcc", "lcdc", "r",
            ]
            .contains(&name.as_str())
            {
                Some((0.0, 100.0))
            } else {
                match name.as_str() {
                    "clwmr" | "icmr" => Some((0.0, 1.0)),
                    "gh" => Some((-1000.0, 50000.0)),
                    "orog" => Some((-500.0, 9000.0)),
                    "family" if kind == "cloudFamily" => Some((0.0, 2.0)),
                    "pres" | "avg_pres" => Some((100.0, 110000.0)),
                    _ => None,
                }
            };
            if let Some((lower, upper)) = bounds {
                if values.iter().any(|&v| {
                    v.is_finite()
                        && !(lower..=upper).contains(&v)
                        && !(["pres", "avg_pres"].contains(&name.as_str()) && v == 9999.0)
                }) {
                    return Err(format!(
                        "canonical field {kind}/{level}/{name} outside [{lower}, {upper}]"
                    ));
                }
            }
        }
        let field = |kind: &str, level: i32, name: &str| {
            grid.fields.get(&(kind.into(), level, name.into()))
        };
        let levels: Vec<i32> = gfs::PRESSURE_LEVELS
            .into_iter()
            .filter(|&p| {
                field("isobaricInhPa", p, "gh").is_some_and(|v| v.iter().any(|x| x.is_finite()))
            })
            .collect();
        if levels.is_empty() {
            return Err("GFS decoded grid has no supported pressure levels".into());
        }
        let has_family_overrides = grid
            .fields
            .keys()
            .any(|(kind, _, name)| kind == "cloudFamily" && name == "family");
        let family_overrides = if has_family_overrides {
            let fields: Vec<_> = levels
                .iter()
                .map(|&level| field("cloudFamily", level, "family"))
                .collect();
            if fields.iter().any(Option::is_none) {
                return Err("EC cloud-family assignments do not cover every pressure level".into());
            }
            let mut assignments = Vec::with_capacity(cells * levels.len());
            for cell in 0..cells {
                for values in fields.iter().flatten() {
                    let value = values[cell];
                    if !value.is_finite() || !(0.0..=2.0).contains(&value) || value.fract() != 0.0 {
                        return Err("EC cloud-family assignment is invalid".into());
                    }
                    assignments.push(value as u8);
                }
            }
            Some(assignments)
        } else {
            None
        };
        let lookup = |kind: &str, level: i32, names: &[&str]| {
            std::array::from_fn::<_, 2, _>(|i| {
                names
                    .get(i)
                    .and_then(|name| field(kind, level, name))
                    .map(Vec::as_slice)
            })
        };
        let value = |choices: [Option<&[f32]>; 2], cell: usize| {
            let mut result = f32::NAN;
            for values in choices {
                if result.is_finite() {
                    break;
                }
                if let Some(values) = values {
                    result = values[cell];
                }
            }
            result
        };
        // Resolve keys once; the cell loop must not allocate or search field names.
        let pressure_names: [&[&str]; RAW_FIELDS] = [
            &["tcc", "tcdc"],
            &["r"],
            &["clwmr"],
            &["icmr"],
            &["gh"],
            &["t", "tmp"],
            &["w", "vvel"],
            &["u", "ugrd"],
            &["v", "vgrd"],
        ];
        let pressure_fields: Vec<_> = levels
            .iter()
            .map(|&level| pressure_names.map(|names| lookup("isobaricInhPa", level, names)))
            .collect();
        let surface_fields = ["orog", "vis", "prate"].map(|name| lookup("surface", 0, &[name]));
        let high_fields = ["hcdc", "tcc", "tcdc"].map(|name| lookup("highCloudLayer", 0, &[name]));
        let aggregate_names = [
            ("highCloudLayer", ["hcc", "avg_hcc"]),
            ("middleCloudLayer", ["mcc", "avg_mcc"]),
            ("lowCloudLayer", ["lcc", "avg_lcc"]),
        ];
        let selected = aggregate_names.map(|(kind, names)| {
            names
                .into_iter()
                .find(|name| field(kind, 0, name).is_some())
        });
        let semantics = selected
            .map(|name| name.map_or(0, |name| if name.starts_with("avg_") { 2 } else { 1 }));
        let aggregate_fields: [Option<&[f32]>; 3] = std::array::from_fn(|family| {
            selected[family]
                .and_then(|name| field(aggregate_names[family].0, 0, name))
                .map(Vec::as_slice)
        });
        let boundary_fields: [[[Option<&[f32]>; 2]; 2]; 3] = std::array::from_fn(|family| {
            std::array::from_fn(|boundary| {
                let kind = format!(
                    "{}Cloud{}",
                    ["high", "middle", "low"][family],
                    ["Bottom", "Top"][boundary]
                );
                let selected = if field(&kind, 0, "pres").is_some() {
                    "pres"
                } else {
                    "avg_pres"
                };
                lookup(&kind, 0, &[selected])
            })
        });
        let mut rows = Vec::with_capacity(cells * levels.len());
        let mut extras = Vec::with_capacity(cells);
        for cell in 0..cells {
            for fields in &pressure_fields {
                rows.push(fields.map(|choices| value(choices, cell)));
            }
            let mut extra = [f32::NAN; EXTRA_FIELDS];
            for i in 0..3 {
                extra[i] = value(surface_fields[i], cell);
                extra[6 + i] = value(high_fields[i], cell);
            }
            for family in 0..3 {
                if let Some(values) = aggregate_fields[family] {
                    extra[3 + family] = values[cell];
                }
                for boundary in 0..2 {
                    extra[9 + family * 2 + boundary] =
                        value(boundary_fields[family][boundary], cell);
                }
            }
            extras.push(extra);
        }
        Ok(Self {
            levels,
            latitudes: grid.latitudes.clone(),
            longitudes: grid.longitudes.clone(),
            rows,
            extras,
            family_overrides,
            semantics,
        })
    }
}

const MAX_LEVELS: usize = gfs::PRESSURE_LEVELS.len();

struct LevelContext {
    pressure: [f32; MAX_LEVELS],
    log_levels: [f64; MAX_LEVELS],
    depth: [f32; MAX_LEVELS],
}

impl LevelContext {
    fn new(levels: &[i32]) -> Self {
        let mut pressure = [0.0_f32; MAX_LEVELS];
        let mut log_levels = [0.0_f64; MAX_LEVELS];
        let mut depth = [0.0_f32; MAX_LEVELS];
        for (i, &p) in levels.iter().enumerate() {
            pressure[i] = p as f32;
            log_levels[i] = f64::from(p).ln();
            depth[i] = DEPTH[gfs::PRESSURE_LEVELS
                .iter()
                .position(|&level| level == p)
                .unwrap()];
        }
        Self {
            pressure,
            log_levels,
            depth,
        }
    }
}

#[cfg(test)]
fn boundary_height(
    pressure: f32,
    levels: &[i32],
    rows: &[[f32; RAW_FIELDS]],
    sanitized: bool,
) -> f32 {
    let mut log_levels = [0.0_f64; MAX_LEVELS];
    for (dst, &p) in log_levels.iter_mut().zip(levels) {
        *dst = f64::from(p).ln();
    }
    boundary_height_with_logs(
        pressure,
        levels,
        &log_levels[..levels.len()],
        rows,
        sanitized,
    )
}

fn boundary_height_with_logs(
    pressure: f32,
    levels: &[i32],
    log_levels: &[f64],
    rows: &[[f32; RAW_FIELDS]],
    _sanitized: bool,
) -> f32 {
    if levels.len() < 2
        || rows.len() < levels.len()
        || log_levels.len() < levels.len()
        || !pressure.is_finite()
        || pressure <= 0.0
        || (f64::from(pressure) - 9999.0).abs() <= 0.5 + 1e-5 * 9999.0
    {
        return f32::NAN;
    }
    let target = (f64::from(pressure) / 100.0).clamp(
        f64::from(levels[0]) * 0.02,
        f64::from(*levels.last().unwrap()) * 2.0,
    );
    let log_target = target.ln();
    let mut lower = None;
    let mut upper = None;
    for (i, (&level, row)) in levels.iter().zip(rows).enumerate() {
        if !row[4].is_finite() || !log_levels[i].is_finite() {
            continue;
        }
        let level = f64::from(level);
        if (level - target).abs() < 1e-8 {
            return row[4];
        }
        if level < target {
            lower = Some(i);
        } else if upper.is_none() {
            upper = Some(i);
        }
    }
    let scale_height = |i: usize| {
        let temperature = if rows[i][5].is_finite() && rows[i][5] > 0.0 {
            f64::from(rows[i][5])
        } else {
            250.0
        };
        287.05 * temperature / 9.80665
    };
    let result = match (lower, upper) {
        (Some(lower), Some(upper)) => {
            let ratio = (log_target - log_levels[lower]) / (log_levels[upper] - log_levels[lower]);
            f64::from(rows[lower][4]) + ratio * f64::from(rows[upper][4] - rows[lower][4])
        }
        (None, Some(upper)) => {
            let level = f64::from(levels[upper]);
            f64::from(rows[upper][4]) + scale_height(upper) * (level / target).ln()
        }
        (Some(lower), None) => {
            let level = f64::from(levels[lower]);
            f64::from(rows[lower][4]) - scale_height(lower) * (target / level).ln()
        }
        (None, None) => return f32::NAN,
    };
    result as f32
}

fn boundaries(
    levels: &[i32],
    log_levels: &[f64],
    rows: &[[f32; RAW_FIELDS]],
    extra: &[f32; EXTRA_FIELDS],
    sanitized: bool,
) -> [[f32; 2]; 3] {
    std::array::from_fn(|family| {
        let base =
            boundary_height_with_logs(extra[9 + family * 2], levels, log_levels, rows, sanitized);
        let top =
            boundary_height_with_logs(extra[10 + family * 2], levels, log_levels, rows, sanitized);
        if base.is_finite() && top.is_finite() && top > base {
            let base = max(base, clean(extra[0]));
            [base, max(top, base)]
        } else {
            [f32::NAN; 2]
        }
    })
}

fn sparse_support(levels: &[i32], rows: &[[f32; RAW_FIELDS]], aggregate: f32) -> f32 {
    if levels.iter().filter(|&&p| p <= 400).count() < 2 {
        return 0.0;
    }
    let mut amount = 0.0_f32;
    let mut count = 0;
    let mut representative = 0;
    let mut rh = 0.0_f32;
    let mut condensate = 0.0_f32;
    for (&level, row) in levels.iter().zip(rows) {
        if level <= 400 && row[0].is_finite() && row[0] >= 0.5 {
            amount = amount.max(row[0]);
            count += 1;
            representative += usize::from(level == 300);
            rh = rh.max(clean(row[1]));
            condensate = condensate.max(clean(row[2]).max(clean(row[3])));
        }
    }
    let aggregate = clean(aggregate);
    let sparse = (70.0..=80.0).contains(&aggregate)
        && amount > 0.0
        && amount <= 8.0
        && amount < aggregate * 0.20
        && rh >= 55.0
        && condensate >= 3e-7;
    let isolated = (55.0..=100.0).contains(&aggregate)
        && count == 1
        && representative == 1
        && amount >= 15.0
        && amount < aggregate * 0.80
        && rh >= 95.0
        && condensate >= 2.5e-6;
    if isolated {
        aggregate
    } else if sparse {
        aggregate * 0.20
    } else {
        0.0
    }
}

fn coherent_support(values: &[f32], latitudes: &[f32], longitudes: &[f32]) -> Vec<f32> {
    let unique = |values: &[f32]| {
        let mut result = values.to_vec();
        result.sort_by(f32::total_cmp);
        result.dedup_by(|a, b| *a == *b);
        result
    };
    let lats = unique(latitudes);
    let lons = unique(longitudes);
    if lats.len() < 2 || lons.len() < 2 || lats.len().checked_mul(lons.len()) != Some(values.len())
    {
        return values.to_vec();
    }
    let indices: Vec<_> = latitudes
        .iter()
        .zip(longitudes)
        .map(|(&lat, &lon)| {
            (
                lats.binary_search_by(|v| v.partial_cmp(&lat).unwrap())
                    .unwrap(),
                lons.binary_search_by(|v| v.partial_cmp(&lon).unwrap())
                    .unwrap(),
            )
        })
        .collect();
    let mut matrix = vec![false; values.len()];
    for (&value, &(row, col)) in values.iter().zip(&indices) {
        matrix[row * lons.len() + col] = value > 0.0;
    }
    indices
        .iter()
        .zip(values)
        .map(|(&(row, col), &value)| {
            let mut count = 0;
            for r in row.saturating_sub(1)..=(row + 1).min(lats.len() - 1) {
                for c in col.saturating_sub(1)..=(col + 1).min(lons.len() - 1) {
                    count += usize::from(matrix[r * lons.len() + c]);
                }
            }
            count -= usize::from(matrix[row * lons.len() + col]);
            if value > 0.0 && count >= 2 {
                value
            } else {
                0.0
            }
        })
        .collect()
}

fn resolve_fractions(
    levels: &[i32],
    rows: &[[f32; RAW_FIELDS]],
    extra: &[f32; EXTRA_FIELDS],
    semantics: [u8; 3],
    bounds: [[f32; 2]; 3],
) -> [f32; MAX_LEVELS] {
    let mut result = [f32::NAN; MAX_LEVELS];
    for (dst, row) in result.iter_mut().zip(rows) {
        *dst = row[0];
    }
    for family in 0..3 {
        let aggregate = extra[3 + family];
        let [base, top] = bounds[family];
        if semantics[family] != 1
            || !aggregate.is_finite()
            || aggregate < 5.0
            || !base.is_finite()
            || !top.is_finite()
            || top <= base
        {
            continue;
        }
        let mut members = [0usize; MAX_LEVELS];
        let mut member_len = 0usize;
        for (i, &p) in levels.iter().enumerate() {
            if base_family(p) == family
                && rows[i][4].is_finite()
                && rows[i][4] > clean(extra[0]) + 25.0
            {
                members[member_len] = i;
                member_len += 1;
            }
        }
        let members = &members[..member_len];
        let inside = members
            .iter()
            .any(|&i| rows[i][4] >= base - 150.0 && rows[i][4] <= top + 150.0);
        let lower = members.iter().any(|&i| rows[i][4] <= base + 150.0);
        let upper = members.iter().any(|&i| rows[i][4] >= top - 150.0);
        if inside || !lower || !upper {
            continue;
        }
        if let Some(i) = levels.iter().position(|&p| p == [300, 500, 850][family]) {
            if !result[i].is_finite() {
                result[i] = aggregate;
            }
        }
        let midpoint = 0.5 * (base + top);
        let nearest = *members
            .iter()
            .min_by(|&&a, &&b| {
                (rows[a][4] - midpoint)
                    .abs()
                    .total_cmp(&(rows[b][4] - midpoint).abs())
                    .then_with(|| a.cmp(&b))
            })
            .unwrap();
        result[nearest] = if result[nearest].is_finite() {
            result[nearest].max(aggregate)
        } else {
            aggregate
        };
    }
    result
}

fn gate(value: f32, low: f32, high: f32) -> f32 {
    let ratio = ((clean(value) - low) / (high - low).max(1e-6)).clamp(0.0, 1.0);
    ratio * ratio * (3.0 - 2.0 * ratio)
}

fn aggregate_risk(
    amount: &[f32],
    levels: &[i32],
    extra: &[f32; EXTRA_FIELDS],
    bounds: [[f32; 2]; 3],
    family_override: Option<&[u8]>,
) -> f32 {
    let mut high = 0.0_f32;
    let mut middle = 0.0_f32;
    for (i, (&amount, &level)) in amount.iter().zip(levels).enumerate() {
        let family =
            family_override.map_or_else(|| base_family(level), |values| values[i] as usize);
        if family == 0 {
            high = high.max(unit(amount));
        } else if family == 1 {
            middle = middle.max(unit(amount));
        }
    }
    let high_fraction = unit(clean(extra[3]) / 100.0);
    let middle_fraction = unit(clean(extra[4]) / 100.0);
    let valid = |[base, top]: [f32; 2]| base.is_finite() && top.is_finite() && top > base;
    if middle_fraction < 0.60
        || high_fraction < 0.60
        || high <= 0.005
        || middle <= 0.005
        || !valid(bounds[0])
        || !valid(bounds[1])
    {
        return 0.0;
    }
    let depth = gate((bounds[1][1] - bounds[1][0]).max(0.0), 1500.0, 5000.0);
    let precipitation = gate(clean(extra[2]).max(0.0) * 3600.0, 0.10, 1.00);
    let missing = ((middle_fraction - middle).max(0.0) / (1.0 - middle).max(1e-6)).clamp(0.0, 1.0);
    (middle_fraction * missing * depth * precipitation).clamp(0.0, 1.0)
}

#[derive(Clone, Copy, Default)]
struct Deck {
    start: usize,
    end: usize,
    amount: f32,
    peak: f32,
}

#[cfg(test)]
fn derive_cell(
    levels: &[i32],
    raw: &[[f32; RAW_FIELDS]],
    extra: &[f32; EXTRA_FIELDS],
    semantics: [u8; 3],
    sparse: f32,
    raw_sparse: f32,
) -> Result<([f32; COLUMN_FIELDS], Vec<[f32; PROFILE_FIELDS]>), String> {
    let ctx = LevelContext::new(levels);
    let mut profiles = vec![[0.0; PROFILE_FIELDS]; levels.len()];
    let mut families = vec![0u8; levels.len()];
    let column = derive_cell_into(
        levels,
        &ctx,
        raw,
        extra,
        semantics,
        sparse,
        raw_sparse,
        None,
        cloud::RhReference::Water,
        &mut profiles,
        &mut families,
    )?;
    Ok((column, profiles))
}

#[allow(clippy::too_many_arguments)]
fn derive_cell_into(
    levels: &[i32],
    ctx: &LevelContext,
    raw: &[[f32; RAW_FIELDS]],
    extra: &[f32; EXTRA_FIELDS],
    semantics: [u8; 3],
    sparse: f32,
    raw_sparse: f32,
    family_override: Option<&[u8]>,
    rh_reference: cloud::RhReference,
    output_profile: &mut [[f32; PROFILE_FIELDS]],
    output_families: &mut [u8],
) -> Result<[f32; COLUMN_FIELDS], String> {
    let n = levels.len();
    let log_levels = &ctx.log_levels[..n];
    let surface = clean(extra[0]);
    let bounds = boundaries(levels, log_levels, raw, extra, false);
    let column_bounds = boundaries(levels, log_levels, raw, extra, true);
    let resolved_buf = resolve_fractions(levels, raw, extra, semantics, bounds);
    let resolved = &resolved_buf[..n];
    let mut amount = [0.0_f32; MAX_LEVELS];
    let mut presence = [0.0_f32; MAX_LEVELS];
    let mut opacity = [0.0_f32; MAX_LEVELS];
    let mut heights = [0.0_f32; MAX_LEVELS];
    let mut fractions = [f32::NAN; MAX_LEVELS];
    let mut above = [false; MAX_LEVELS];
    for (i, (&level, row)) in levels.iter().zip(raw).enumerate() {
        heights[i] = if row[4].is_finite() { row[4] } else { f32::NAN };
        let profile_above = row[4].is_finite() && row[4] > surface + 25.0;
        let fallback_family = match level {
            300 => Some(0),
            500 => Some(1),
            850 => Some(2),
            _ => None,
        };
        let fallback = fallback_family.map_or(f32::NAN, |family| {
            if family == 0 && sparse > 0.0 {
                sparse
            } else if semantics[family] == 1 {
                extra[3 + family]
            } else {
                f32::NAN
            }
        });
        // Scoring columns and exported profiles share the same resolved
        // fraction; an explicit pressure-level zero remains authoritative.
        let mut fraction = if resolved[i].is_finite() {
            resolved[i]
        } else {
            fallback
        };
        if level == 300 && sparse > 0.0 {
            fraction = clean(fraction).max(sparse);
        }
        let rh_water = cloud::normalize_rh_to_water(row[1], row[5], rh_reference);
        let thickness_m = if n >= 2 && row[4].is_finite() {
            let upper = if i > 0 && raw[i - 1][4].is_finite() {
                (raw[i - 1][4] - row[4]).abs()
            } else {
                0.0
            };
            let lower = if i + 1 < n && raw[i + 1][4].is_finite() {
                (row[4] - raw[i + 1][4]).abs()
            } else {
                0.0
            };
            let dz = if upper > 0.0 && lower > 0.0 {
                0.5 * (upper + lower)
            } else {
                upper.max(lower)
            };
            if dz > 50.0 {
                dz
            } else {
                1_000.0
            }
        } else {
            1_000.0
        };
        let optics = cloud::optics_with_microphysics(
            row[1],
            fraction,
            row[2],
            row[3],
            ctx.pressure[i],
            row[5],
            thickness_m,
            rh_reference,
        );
        output_profile[i] = [
            clean(rh_water),
            heights[i],
            row[5],
            row[6],
            row[7],
            row[8],
            if profile_above { fraction } else { 0.0 },
            extra[3],
            extra[6],
            extra[7],
            extra[8],
            if profile_above { row[2] } else { 0.0 },
            if profile_above { row[3] } else { 0.0 },
            if profile_above { optics[0] } else { 0.0 },
            ctx.pressure[i],
            extra[4],
            extra[5],
            bounds[0][0],
            bounds[0][1],
            bounds[1][0],
            bounds[1][1],
            bounds[2][0],
            bounds[2][1],
            surface,
        ];
        fractions[i] = fraction;
        above[i] = row[4].is_finite() && row[4] > surface + 25.0;
        presence[i] = if above[i] { optics[0] } else { 0.0 };
        opacity[i] = if above[i] { optics[1] } else { 0.0 };
        amount[i] = if !above[i] {
            0.0
        } else if fraction.is_finite() {
            clean(fraction) / 100.0
        } else {
            presence[i]
        };
    }
    let amount_slice = &amount[..n];
    let support_max = |predicate: &dyn Fn(i32) -> bool| {
        levels
            .iter()
            .zip(amount_slice)
            .filter(|(p, _)| predicate(**p))
            .map(|(_, &v)| v)
            .fold(0.0_f32, f32::max)
    };
    let upper_support = support_max(&|p| p <= 300);
    let middle_support = support_max(&|p| p > 400 && p <= 700);
    let boundary = support_max(&|p| p == 400);
    let pair = if levels.contains(&250) && levels.contains(&300) {
        levels
            .iter()
            .zip(amount_slice)
            .filter(|(p, _)| **p == 250 || **p == 300)
            .map(|(_, &v)| v)
            .fold(1.0_f32, f32::min)
    } else {
        0.0
    };
    let continuous = boundary >= 0.60 && (middle_support < 0.40 || pair >= 0.80);
    let mut families = [0usize; MAX_LEVELS];
    if let Some(overrides) = family_override {
        if overrides.len() != n || overrides.iter().any(|&family| family > 2) {
            return Err("invalid per-column cloud-family assignments".into());
        }
        for (dst, &family) in families[..n].iter_mut().zip(overrides) {
            *dst = usize::from(family);
        }
    } else {
        for (dst, &p) in families[..n].iter_mut().zip(levels) {
            *dst = if p == 400 && upper_support >= 0.30 && middle_support >= 0.15 && !continuous {
                1
            } else {
                base_family(p)
            };
        }
    }
    for (dst, &fam) in output_families[..n].iter_mut().zip(&families[..n]) {
        *dst = fam as u8;
    }
    let mut family_decks = [[Deck::default(); MAX_LEVELS]; 3];
    let mut family_deck_counts = [0usize; 3];
    let mut family_amount = [0.0_f32; 3];
    let mut deck_amount = [0.0_f32; MAX_LEVELS];
    let mut local_upper = 0.0_f32;
    for family in 0..3 {
        let mut i = 0;
        while i < n {
            if families[i] != family || !amount[i].is_finite() || amount[i] <= 0.005 {
                i += 1;
                continue;
            }
            let start = i;
            while i < n && families[i] == family && amount[i].is_finite() && amount[i] > 0.005 {
                i += 1;
            }
            let end = i;
            let peak = (start..end).map(|j| amount[j]).fold(0.0_f32, f32::max);
            let mut deck = peak;
            if family == 0 {
                let backed = sparse > 0.0 && (start..end).any(|j| levels[j] == 300);
                // Fraction-only providers cannot supply the condensate evidence
                // used to discount isolated pressure-level cloud detections.
                let fraction_only = (start..end).all(|j| {
                    fractions[j].is_finite() && !raw[j][2].is_finite() && !raw[j][3].is_finite()
                });
                let mut supported_buf = [0usize; MAX_LEVELS];
                let mut supported_len = 0usize;
                for j in start..end {
                    if amount[j] >= (0.20 * peak).max(0.005) {
                        supported_buf[supported_len] = j;
                        supported_len += 1;
                    }
                }
                let supported = &supported_buf[..supported_len];
                let pressure = supported.iter().map(|&j| levels[j]).max().unwrap_or(0);
                let minimum = supported
                    .iter()
                    .map(|&j| amount[j])
                    .fold(f32::INFINITY, f32::min);
                let single_level_confidence = |j: usize| {
                    let rh_water = clean(raw[j][1]);
                    let temp_k = raw[j][5];
                    // Upper-tropospheric cirrus saturates over ice; convert
                    // water-referenced RH to approximate ice-referenced RH.
                    let ice_ratio = if temp_k.is_finite() && temp_k < 273.15 {
                        (-0.0097 * (273.15 - temp_k).clamp(0.0, 60.0)).exp()
                    } else {
                        1.0
                    };
                    let effective_rh = (rh_water / ice_ratio.max(0.5)).min(100.0);
                    let condensate = clean(raw[j][2]).max(clean(raw[j][3]));
                    if condensate >= 2.0e-6 || (fractions[j].is_finite() && effective_rh >= 85.0) {
                        let support =
                            gate(effective_rh, 75.0, 95.0).max(gate(condensate, 1.0e-6, 5.0e-6));
                        0.65 + 0.35 * support
                    } else {
                        0.25 + 0.55 * gate(effective_rh, 65.0, 95.0)
                    }
                };
                let single_confidence = supported
                    .iter()
                    .map(|&j| single_level_confidence(j))
                    .fold(0.0_f32, f32::max);
                let confidence = if supported.len() == 1 {
                    single_confidence
                } else if supported.len() == 2 && pressure <= 400 {
                    single_confidence
                        .max(0.20 + 0.80 * if peak > 0.0 { minimum / peak } else { 0.0 })
                } else {
                    1.0
                };
                deck = if backed {
                    deck.max(sparse / 100.0)
                } else if pressure <= 300 && !fraction_only {
                    deck * confidence
                } else {
                    deck
                };
                local_upper = local_upper.max(if backed {
                    sparse / 100.0
                } else if supported.len() == 2 && pressure <= 400 && minimum >= 0.20 {
                    minimum
                } else {
                    0.0
                });
            }
            for j in start..end {
                deck_amount[j] = deck;
            }
            family_amount[family] =
                (1.0 - (1.0 - family_amount[family]) * (1.0 - deck)).clamp(0.0, 1.0);
            let slot = family_deck_counts[family];
            family_decks[family][slot] = Deck {
                start,
                end,
                amount: deck,
                peak,
            };
            family_deck_counts[family] = slot + 1;
        }
    }
    if sparse > 0.0 {
        family_amount[0] = family_amount[0].max(sparse / 100.0);
    }
    local_upper = local_upper.max(raw_sparse / 100.0);
    let mut geometry = [[false; 3]; MAX_LEVELS];
    let mut family_opacity = [0.0_f32; 3];
    for family in 0..3 {
        let decks = &family_decks[family][..family_deck_counts[family]];
        let dominant = decks.iter().map(|d| d.amount).fold(0.0_f32, f32::max);
        let mut optical_depth = 0.0_f64;
        for deck in decks {
            let significant = close(deck.amount, dominant)
                || (deck.amount >= 0.10 && deck.amount >= 0.20 * dominant);
            for j in deck.start..deck.end {
                let member = significant
                    && (close(amount[j], deck.peak)
                        || (amount[j] >= 0.10 && amount[j] >= 0.20 * deck.peak));
                geometry[j][family] |= member;
                if member {
                    let layer_opacity = f64::from(clean(opacity[j]).clamp(0.0, 1.0));
                    if layer_opacity >= 1.0 {
                        optical_depth = f64::INFINITY;
                    } else if optical_depth.is_finite() {
                        optical_depth += -(-layer_opacity).ln_1p();
                    }
                }
            }
        }
        // Adding a bridge layer may merge two decks; layer optical depths keep
        // that merge from discarding opacity previously counted in both decks.
        family_opacity[family] = if optical_depth.is_finite() {
            (1.0 - (-optical_depth).exp()).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
    }
    let mut winds = [[0.0_f32; 2]; 3];
    for (family, wind) in winds.iter_mut().enumerate() {
        let mut cloud_weights = [0.0_f64; MAX_LEVELS];
        let mut fallback_weights = [0.0_f64; MAX_LEVELS];
        for j in 0..n {
            if above[j] && families[j] == family && raw[j][7].is_finite() && raw[j][8].is_finite() {
                if amount[j].is_finite() && amount[j] > 0.0 {
                    cloud_weights[j] = f64::from(amount[j]);
                }
                let fallback = unit(presence[j]).max(unit(clean(raw[j][1]) / 100.0));
                fallback_weights[j] = f64::from(if fallback > 0.0 { fallback } else { 1.0 });
            }
        }
        let cloud_sum: f64 = cloud_weights[..n].iter().sum();
        let weights = if cloud_sum > 0.0 {
            &cloud_weights[..n]
        } else {
            &fallback_weights[..n]
        };
        let denominator: f64 = weights.iter().sum();
        if denominator > 0.0 {
            for axis in 0..2 {
                let numerator: f64 = weights
                    .iter()
                    .enumerate()
                    .map(|(j, w)| w * f64::from(clean(raw[j][7 + axis])))
                    .sum();
                wind[axis] = (numerator / denominator) as f32;
            }
        }
    }
    let mut bases = [0.0_f32; MAX_LEVELS];
    for (j, &p) in levels.iter().enumerate() {
        let base = if j + 1 < n {
            if raw[j + 1][4].is_finite() {
                0.5 * (heights[j] + max(heights[j + 1], surface))
            } else {
                let next_pressure = ctx.pressure[j + 1];
                let temperature = if raw[j][5].is_finite() && raw[j][5] > 0.0 {
                    raw[j][5]
                } else {
                    250.0
                };
                heights[j]
                    - 0.5 * (287.05 * temperature / 9.80665) * (next_pressure / p as f32).ln()
            }
        } else {
            heights[j] - ctx.depth[j]
        };
        bases[j] = max(base, surface);
    }
    let geometry_slice = &geometry[..n];
    let mut family_bounds = [[0.0_f32; 2]; 3];
    for family in 0..3 {
        if !geometry_slice.iter().any(|m| m[family]) {
            continue;
        }
        let mut base = f32::INFINITY;
        let mut top = f32::NEG_INFINITY;
        for j in 0..n {
            if geometry[j][family] {
                let candidate_base = max(bases[j], surface);
                if candidate_base.is_finite() {
                    base = min(base, candidate_base);
                }
                if heights[j].is_finite() {
                    top = max(top, heights[j]);
                }
            }
        }
        let [direct_base, direct_top] = column_bounds[family];
        if direct_base.is_finite() && direct_top.is_finite() && direct_top > direct_base {
            // Prefer the model's direct cloud bottom/top diagnostic rather than
            // taking an outer union with coarse pressure-level midpoints, which
            // artificially inflates thickness and deep-cloud penalties.
            base = max(direct_base, surface);
            top = max(direct_top, base);
        }
        family_bounds[family] = [if base.is_finite() { base } else { 0.0 }, top];
    }
    // Freeze the same family geometry in profiles and scoring columns. Profile
    // consumers must not reinterpret model boundaries as pressure-cell edges.
    for profile in output_profile.iter_mut() {
        for family in 0..3 {
            profile[17 + family * 2..19 + family * 2].copy_from_slice(&family_bounds[family]);
        }
    }
    let aggregate = aggregate_risk(amount_slice, levels, extra, column_bounds, family_override);
    let mut classifier_rows = [[0.0_f32; cloud_structure::INPUT_FIELDS]; MAX_LEVELS];
    for (j, row) in raw.iter().enumerate() {
        classifier_rows[j] = [
            amount[j],
            heights[j],
            if above[j] { row[2] } else { 0.0 },
            if above[j] { row[3] } else { 0.0 },
            row[6],
            f32::from(
                (fractions[j].is_finite() || row[2].is_finite() || row[3].is_finite()) && above[j],
            ),
        ];
    }
    let pressure = &ctx.pressure[..n];
    let mut classification_masks = [[false; 3]; MAX_LEVELS];
    if family_override.is_some() {
        for (i, mask) in classification_masks[..n].iter_mut().enumerate() {
            mask[families[i]] = true;
        }
    }
    let classification = cloud_structure::classify(
        &classifier_rows[..n],
        pressure,
        Some(aggregate),
        family_override.map(|_| &classification_masks[..n]),
        true,
    )?;
    let family_geometry = std::array::from_fn(|family| {
        [
            family_amount[family],
            family_bounds[family][0],
            family_bounds[family][1],
        ]
    });
    let body = cloud_structure::body_risks(
        amount_slice,
        pressure,
        aggregate,
        geometry_slice,
        family_geometry,
    );
    let deep = classification[3];
    let connected_column = cloud_structure::connected(family_geometry[0], family_geometry[1])
        && cloud_structure::connected(family_geometry[1], family_geometry[2]);
    let connected_deep_blend = if connected_column {
        gate(deep, 0.35, 0.75)
    } else {
        0.0
    };
    let material: [f32; 3] = std::array::from_fn(|family| {
        let base_material = classification[7 + family];
        if connected_deep_blend > 0.0 {
            let capped = min(base_material, classification[6]);
            base_material + connected_deep_blend * (capped - base_material)
        } else {
            base_material
        }
    });
    let mut selected = 0;
    let mut suitability = f32::NEG_INFINITY;
    for j in 0..n {
        let value = if families[j] < 2 {
            amount[j] * if families[j] == 0 { 1.0 } else { 0.86 } * (1.0 - 0.45 * deep)
        } else {
            -1.0
        };
        if value > suitability {
            selected = j;
            suitability = value;
        }
    }
    Ok([
        family_amount[0],
        family_amount[1],
        family_amount[2],
        deep,
        material[0],
        bases[selected],
        heights[selected],
        deck_amount[selected],
        ctx.pressure[selected],
        body[0],
        body[1],
        body[2],
        raw[selected][3],
        extra[1],
        extra[2],
        family_opacity[1],
        family_opacity[2],
        family_bounds[0][0],
        family_bounds[0][1],
        family_bounds[1][0],
        family_bounds[1][1],
        family_bounds[2][0],
        family_bounds[2][1],
        family_opacity[0],
        surface,
        f32::NAN,
        f32::NAN,
        local_upper,
        material[1],
        material[2],
        winds[0][0],
        winds[0][1],
        winds[1][0],
        winds[1][1],
        winds[2][0],
        winds[2][1],
    ])
}

pub fn derive(raw: &RawGrid) -> Result<DerivedGrid, String> {
    derive_with_rh_reference(raw, cloud::RhReference::Water)
}

pub fn derive_with_rh_reference(
    raw: &RawGrid,
    rh_reference: cloud::RhReference,
) -> Result<DerivedGrid, String> {
    derive_with_parallelism_and_rh_reference(raw, true, rh_reference)
}

/// The serial mode is retained for bitwise verification and profiling.
pub fn derive_with_parallelism(raw: &RawGrid, parallel: bool) -> Result<DerivedGrid, String> {
    derive_with_parallelism_and_rh_reference(raw, parallel, cloud::RhReference::Water)
}

pub fn derive_with_parallelism_and_rh_reference(
    raw: &RawGrid,
    parallel: bool,
    rh_reference: cloud::RhReference,
) -> Result<DerivedGrid, String> {
    let cells = raw.latitudes.len();
    let levels = raw.levels.len();
    if cells > MAX_WRAPPED_CELLS
        || raw.longitudes.len() != cells
        || raw.extras.len() != cells
        || levels == 0
        || levels > gfs::PRESSURE_LEVELS.len()
        || raw.rows.len() != cells * levels
        || raw
            .family_overrides
            .as_ref()
            .is_some_and(|values| values.len() != cells * levels || values.iter().any(|&v| v > 2))
        || raw.levels.windows(2).any(|p| p[0] >= p[1])
        || raw.levels.iter().any(|p| !gfs::PRESSURE_LEVELS.contains(p))
        || raw.semantics.iter().any(|&s| s > 2)
        || raw
            .latitudes
            .iter()
            .chain(&raw.longitudes)
            .any(|v| !v.is_finite())
    {
        return Err("invalid raw cloud grid layout, semantics or pressure levels".into());
    }
    let level_ctx = LevelContext::new(&raw.levels);
    let raw_sparse: Vec<_> = if raw.family_overrides.is_some() {
        vec![0.0; cells]
    } else {
        raw.extras
            .iter()
            .enumerate()
            .map(|(cell, extra)| {
                sparse_support(
                    &raw.levels,
                    &raw.rows[cell * levels..(cell + 1) * levels],
                    if raw.semantics[0] == 1 {
                        extra[3]
                    } else {
                        f32::NAN
                    },
                )
            })
            .collect()
    };
    let sparse = coherent_support(&raw_sparse, &raw.latitudes, &raw.longitudes);
    let mut columns = vec![[0.0; COLUMN_FIELDS]; cells];
    let mut profiles = vec![[0.0; PROFILE_FIELDS]; cells * levels];
    let mut families = vec![0u8; cells * levels];
    let derive_row = |cell: usize,
                      output: &mut [f32; COLUMN_FIELDS],
                      output_profile: &mut [[f32; PROFILE_FIELDS]],
                      output_families: &mut [u8]|
     -> Result<(), String> {
        *output = derive_cell_into(
            &raw.levels,
            &level_ctx,
            &raw.rows[cell * levels..(cell + 1) * levels],
            &raw.extras[cell],
            raw.semantics,
            sparse[cell],
            raw_sparse[cell],
            raw.family_overrides
                .as_ref()
                .map(|values| &values[cell * levels..(cell + 1) * levels]),
            rh_reference,
            output_profile,
            output_families,
        )?;
        Ok(())
    };
    if parallel && cells >= 1024 {
        // Spatial support is already resolved; cells now write disjoint rows.
        // Collect in index order so errors preserve the serial first failure.
        let results: Vec<_> = columns
            .par_iter_mut()
            .zip(profiles.par_chunks_mut(levels))
            .zip(families.par_chunks_mut(levels))
            .enumerate()
            .with_min_len(128)
            .map(|(cell, ((column, profile), fam))| derive_row(cell, column, profile, fam))
            .collect();
        for result in results {
            result?;
        }
    } else {
        for (cell, ((column, profile), fam)) in columns
            .iter_mut()
            .zip(profiles.chunks_mut(levels))
            .zip(families.chunks_mut(levels))
            .enumerate()
        {
            derive_row(cell, column, profile, fam)?;
        }
    }
    Ok(DerivedGrid {
        levels: raw.levels.clone(),
        columns,
        profiles,
        families,
    })
}

/// # Safety
/// Input buffers: cells * levels * 9 raw floats, cells * 15 extras,
/// cells * 2 coordinates, levels i32 pressures and 3 semantic bytes.
/// Outputs: cells * 36 columns and cells * levels * 24 profile floats.
/// All buffers must be aligned; outputs must not overlap inputs or each other.
#[no_mangle]
pub unsafe extern "C" fn firesky_derive_grid_v1(
    rows: *const f32,
    extras: *const f32,
    coordinates: *const f32,
    pressure: *const i32,
    semantics: *const u8,
    cells: usize,
    levels: usize,
    columns: *mut f32,
    profiles: *mut f32,
) -> i32 {
    if cells > MAX_CELLS || levels == 0 || levels > gfs::PRESSURE_LEVELS.len() {
        return -1;
    }
    if cells == 0 {
        return 0;
    }
    if rows.is_null()
        || extras.is_null()
        || coordinates.is_null()
        || pressure.is_null()
        || semantics.is_null()
        || columns.is_null()
        || profiles.is_null()
    {
        return -1;
    }
    let coordinates = slice::from_raw_parts(coordinates.cast::<[f32; 2]>(), cells);
    let raw = RawGrid {
        levels: slice::from_raw_parts(pressure, levels).to_vec(),
        latitudes: coordinates.iter().map(|v| v[0]).collect(),
        longitudes: coordinates.iter().map(|v| v[1]).collect(),
        rows: slice::from_raw_parts(rows.cast::<[f32; RAW_FIELDS]>(), cells * levels).to_vec(),
        extras: slice::from_raw_parts(extras.cast::<[f32; EXTRA_FIELDS]>(), cells).to_vec(),
        family_overrides: None,
        semantics: slice::from_raw_parts(semantics, 3).try_into().unwrap(),
    };
    match derive(&raw) {
        Ok(result) => {
            slice::from_raw_parts_mut(columns.cast::<[f32; COLUMN_FIELDS]>(), cells)
                .copy_from_slice(&result.columns);
            slice::from_raw_parts_mut(profiles.cast::<[f32; PROFILE_FIELDS]>(), cells * levels)
                .copy_from_slice(&result.profiles);
            0
        }
        Err(_) => -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fraction_only_high_cloud_preserves_cover_and_cirrus_material() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 0.0;
        let rows = [[80., 60., f32::NAN, f32::NAN, 9500., 230., 0., 0., 0.]];
        let (column, profile) = derive_cell(&[300], &rows, &extra, [0; 3], 0., 0.).unwrap();
        assert!((column[0] - 0.8).abs() < 1e-6);
        assert!(
            column[4] > 0.90,
            "cirrus material quality was {}",
            column[4]
        );
        assert_eq!(profile[0][6], 80.0);
        assert!(profile[0][11].is_nan() && profile[0][12].is_nan());
    }

    #[test]
    fn single_level_gfs_cirrus_uses_ice_saturation_and_avoids_90_percent_slash() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 0.0;
        let rows = [
            [0.0, 30.0, 0.0, 0.0, 10800.0, 220.0, 0.0, 0.0, 0.0],
            [80.0, 80.0, 0.0, 4.0e-6, 9200.0, 230.0, 0.0, 0.0, 0.0],
        ];
        let (column, _) = derive_cell(&[250, 300], &rows, &extra, [0; 3], 0.0, 0.0).unwrap();
        assert!(
            column[0] >= 0.70,
            "single-level ice-saturated cirrus should not be slashed, got {}",
            column[0]
        );
    }

    #[test]
    fn high_cloud_amount_does_not_drop_when_a_second_supported_level_enters() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 0.0;
        let mut previous = None;
        for half_percent in 0..=160 {
            let lower = half_percent as f32 * 0.5;
            let rows = [
                [lower, 95.0, 0.0, 4.0e-6, 10_800.0, 220.0, 0.0, 0.0, 0.0],
                [80.0, 95.0, 0.0, 4.0e-6, 9_200.0, 230.0, 0.0, 0.0, 0.0],
            ];
            let (column, _) = derive_cell(&[250, 300], &rows, &extra, [0; 3], 0.0, 0.0)
                .expect("high-cloud profile derives");
            if let Some(previous) = previous {
                assert!(
                    column[0] + 1e-6 >= previous,
                    "250 hPa cover={lower}% lowered high-family amount from {previous} to {}",
                    column[0]
                );
                assert!(
                    column[0] - previous <= 0.05,
                    "250 hPa cover={lower}% caused a high-family jump from {previous} to {}",
                    column[0]
                );
            }
            previous = Some(column[0]);
        }
    }

    #[test]
    fn four_hundred_hpa_cloud_is_not_promoted_without_middle_level_support() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 0.0;
        let rows = [
            [80.0, 90.0, 0.0, 4.0e-6, 11_000.0, 220.0, 0.0, 0.0, 0.0],
            [40.0, 90.0, 0.0, 4.0e-6, 9_000.0, 225.0, 0.0, 0.0, 0.0],
            [40.0, 90.0, 0.0, 4.0e-6, 7_000.0, 235.0, 0.0, 0.0, 0.0],
            [0.0, 30.0, 0.0, 0.0, 5_500.0, 250.0, 0.0, 0.0, 0.0],
            [0.0, 30.0, 0.0, 0.0, 1_500.0, 275.0, 0.0, 0.0, 0.0],
        ];
        let (column, _) = derive_cell(&[250, 300, 400, 500, 850], &rows, &extra, [0; 3], 0.0, 0.0)
            .expect("pressure profile derives");

        assert_eq!(column[1], 0.0);
        assert!(column[0] >= 0.79);
    }

    #[test]
    fn high_family_opacity_does_not_drop_when_a_cloud_bridges_two_decks() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 0.0;
        let mut previous = None;
        for half_percent in 0..=160 {
            let bridge = half_percent as f32 * 0.5;
            let rows = [
                [80.0, 90.0, 0.0, 4.0e-6, 12_000.0, 220.0, 0.0, 0.0, 0.0],
                [bridge, 90.0, 0.0, 4.0e-6, 10_500.0, 225.0, 0.0, 0.0, 0.0],
                [80.0, 90.0, 0.0, 4.0e-6, 9_000.0, 230.0, 0.0, 0.0, 0.0],
            ];
            let (column, _) = derive_cell(&[200, 250, 300], &rows, &extra, [0; 3], 0.0, 0.0)
                .expect("high-cloud profile derives");
            let opacity = column[23];
            assert!(
                opacity > 0.5,
                "bridge cover={bridge}% must keep positive high-family opacity, got {opacity}"
            );
            if let Some(previous) = previous {
                assert!(
                    opacity + 1e-6 >= previous,
                    "bridge cover={bridge}% lowered high-family opacity from {previous} to {opacity}"
                );
            }
            previous = Some(opacity);
        }
        assert!(previous.unwrap() > 0.89);
    }

    #[test]
    fn sparse_support_never_shrinks_larger_high_cloud_amount() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 0.0;
        let rows = [
            [60.0, 85.0, 0.0, 4.0e-6, 10800.0, 222.0, 0.0, 0.0, 0.0],
            [60.0, 85.0, 0.0, 4.0e-6, 9200.0, 232.0, 0.0, 0.0, 0.0],
        ];
        let (column, _) = derive_cell(&[250, 300], &rows, &extra, [0; 3], 15.0, 15.0).unwrap();
        assert!(
            column[0] >= 0.59,
            "sparse=15% must not overwrite 60% high cloud down to 0.15, got {}",
            column[0]
        );
    }

    #[test]
    fn missing_adjacent_pressure_height_does_not_collapse_cloud_base_to_sea_level() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 0.0;
        let rows = [
            [80.0, 80.0, 0.0, 4.0e-6, 10_000.0, 230.0, 0.0, 0.0, 0.0],
            [80.0, 80.0, 0.0, 4.0e-6, f32::NAN, 230.0, 0.0, 0.0, 0.0],
        ];
        let (column, profile) = derive_cell(&[250, 300], &rows, &extra, [0; 3], 0.0, 0.0).unwrap();
        assert!(
            column[17] > 8_000.0,
            "cloud base collapsed to {} m",
            column[17]
        );
        assert!(column[18] > column[17]);
        assert_eq!(&profile[0][17..19], &column[17..19]);
    }

    #[test]
    fn sparse_support_in_another_cell_cannot_erase_condensate_clouds() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 0.;
        let dry = [0., 20., 0., 0., 11000., 225., 0., 0., 0.];
        let cloud = [f32::NAN, 95., 0., 4e-6, 9500., 230., 0., 0., 0.];
        let mut raw = RawGrid {
            levels: vec![250, 300],
            latitudes: vec![30., 30.],
            longitudes: vec![120., 121.],
            rows: vec![dry, cloud, dry, cloud],
            extras: vec![extra; 2],
            family_overrides: None,
            semantics: [1, 0, 0],
        };
        let before = derive(&raw).unwrap();
        raw.rows[3][0] = 20.;
        raw.extras[1][3] = 80.;
        assert!(sparse_support(&raw.levels, &raw.rows[2..], 80.) > 0.);
        let after = derive(&raw).unwrap();
        assert!(before.columns[0][0] > 0.);
        for (a, b) in before.columns[0].iter().zip(after.columns[0]) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    #[test]
    fn prebound_fields_preserve_alias_and_missing_semantics() {
        let mut fields = std::collections::BTreeMap::new();
        for (kind, name, values) in [
            ("isobaricInhPa", "gh", [10000.0; 3]),
            ("isobaricInhPa", "r", [80.0; 3]),
            ("isobaricInhPa", "tcc", [f32::NAN, 0.0, f32::INFINITY]),
            ("isobaricInhPa", "tcdc", [50.0, 60.0, f32::NEG_INFINITY]),
            ("isobaricInhPa", "t", [f32::NAN, 250.0, f32::INFINITY]),
            ("isobaricInhPa", "tmp", [260.0, 270.0, 280.0]),
            (
                "isobaricInhPa",
                "w",
                [f32::INFINITY, f32::NEG_INFINITY, f32::NAN],
            ),
            ("highCloudLayer", "hcc", [f32::NAN, f32::INFINITY, 0.0]),
            ("highCloudLayer", "avg_hcc", [95.0; 3]),
            ("highCloudBottom", "pres", [f32::NAN, 9999.0, f32::INFINITY]),
            ("highCloudBottom", "avg_pres", [50000.0; 3]),
        ] {
            fields.insert(
                (
                    kind.into(),
                    if kind == "isobaricInhPa" { 300 } else { 0 },
                    name.into(),
                ),
                values.to_vec(),
            );
        }
        let raw = RawGrid::from_gfs(&gfs::GfsGrid {
            latitudes: vec![0.0; 3],
            longitudes: vec![100.0, 101.0, 102.0],
            fields,
        })
        .unwrap();
        assert_eq!(
            raw.rows.iter().map(|row| row[0]).collect::<Vec<_>>(),
            [50.0, 0.0, f32::NEG_INFINITY]
        );
        assert_eq!(
            raw.rows.iter().map(|row| row[5]).collect::<Vec<_>>(),
            [260.0, 250.0, 280.0]
        );
        assert_eq!(raw.rows[0][6], f32::INFINITY);
        assert_eq!(raw.rows[1][6], f32::NEG_INFINITY);
        assert!(raw.rows[2][6].is_nan());
        assert_eq!(raw.semantics, [1, 0, 0]);
        assert!(raw.extras[0][3].is_nan());
        assert_eq!(raw.extras[1][3], f32::INFINITY);
        assert_eq!(raw.extras[2][3], 0.0);
        assert!(raw.extras[0][9].is_nan());
        assert_eq!(raw.extras[1][9], 9999.0);
        assert_eq!(raw.extras[2][9], f32::INFINITY);
    }

    #[test]
    fn invalid_ffi_dimensions_are_rejected_before_slicing() {
        unsafe {
            assert_eq!(
                firesky_derive_grid_v1(
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    usize::MAX,
                    11,
                    std::ptr::null_mut(),
                    std::ptr::null_mut()
                ),
                -1
            );
        }
    }

    #[test]
    fn pressure_boundaries_keep_missing_sentinel_and_extrapolate() {
        let rows = [
            [0., 80., 0., 0., 9000., 250., 0., 0., 0.],
            [0., 80., 0., 0., 3000., 270., 0., 0., 0.],
        ];
        assert!(boundary_height(9999.0, &[300, 700], &rows, false).is_nan());
        assert!(boundary_height(20000., &[300, 700], &rows, false) > 9000.);
        assert!(boundary_height(85000., &[300, 700], &rows, false) < 3000.);
    }

    #[test]
    fn pressure_boundary_skips_missing_height_without_collapsing_interpolation() {
        let rows = [
            [0., 80., 0., 0., 12_000., 220., 0., 0., 0.],
            [0., 80., 0., 0., 9_000., 230., 0., 0., 0.],
            [0., 80., 0., 0., f32::NAN, 240., 0., 0., 0.],
            [0., 80., 0., 0., 5_000., 260., 0., 0., 0.],
            [0., 80., 0., 0., 3_500., 270., 0., 0., 0.],
        ];
        let levels = [200, 300, 400, 500, 600];
        let interpolated = boundary_height(45_000., &levels, &rows, true);
        assert!(interpolated.is_finite());
        assert!((5_000.0..9_000.0).contains(&interpolated), "{interpolated}");
        assert_eq!(boundary_height(50_000., &levels, &rows, false), 5_000.0);
    }

    #[test]
    fn missing_height_above_negative_terrain_does_not_create_a_cloud_level() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = -154.0;
        let row = [80.0, 95.0, 0.0, 0.0, f32::NAN, 270.0, 0.0, 0.0, 0.0];
        let (column, profile) = derive_cell(&[925], &[row], &extra, [0; 3], 0.0, 0.0).unwrap();
        assert_eq!(
            column[2], 0.0,
            "missing 925 hPa height was counted as low cloud"
        );
        assert_eq!(profile[0][6], 0.0);
        assert!(profile[0][1].is_nan());
    }

    #[test]
    fn published_column_layout_keeps_aerosol_placeholders_and_winds() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 0.0;
        let raw = RawGrid {
            levels: vec![300],
            latitudes: vec![30.0],
            longitudes: vec![120.0],
            rows: vec![[50., 90., 1e-6, 1e-6, 9000., 250., 0., 3., -2.]],
            extras: vec![extra],
            family_overrides: None,
            semantics: [0; 3],
        };
        let result = derive(&raw).unwrap();
        let row = result.columns[0];
        assert!(row[25].is_nan() && row[26].is_nan());
        assert_eq!(row[27], 0.0);
        assert_eq!(&row[30..], &[3., -2., 0., 0., 0., 0.]);
        assert_eq!(result.profiles[0][14], 300.0);
        assert_eq!(&result.profiles[0][17..23], &row[17..23]);
    }

    #[test]
    fn spatial_support_treats_signed_zero_as_one_coordinate() {
        let result = coherent_support(&[15.; 4], &[-0., 0., 1., 1.], &[0., 1., 0., 1.]);
        assert_eq!(result, vec![15.; 4]);
    }

    #[test]
    fn standalone_validation_rejects_out_of_range_fields() {
        let mut grid = gfs::GfsGrid::new(vec![30.0], vec![120.0]);
        grid.insert(("isobaricInhPa".into(), 300, "gh".into()), vec![9000.])
            .unwrap();
        grid.insert(("isobaricInhPa".into(), 300, "r".into()), vec![101.])
            .unwrap();
        assert!(RawGrid::from_gfs(&grid).err().unwrap().contains("outside"));
    }

    #[test]
    fn parallel_derivation_matches_every_serial_output_bit() {
        for (cells, levels, semantics) in [
            (1023, vec![300], [0, 0, 0]),
            (1024, vec![300, 500, 700], [1, 1, 1]),
            (4096, gfs::PRESSURE_LEVELS.to_vec(), [2, 1, 0]),
        ] {
            let mut raw = RawGrid {
                levels,
                latitudes: (0..cells).map(|i| 30.0 + (i / 64) as f32 * 0.25).collect(),
                longitudes: (0..cells).map(|i| 100.0 + (i % 64) as f32 * 0.25).collect(),
                rows: Vec::new(),
                extras: Vec::new(),
                family_overrides: None,
                semantics,
            };
            for cell in 0..cells {
                for &level in &raw.levels {
                    let height = 44330.0 * (1.0 - (level as f32 / 1013.25).powf(0.190263));
                    raw.rows.push([
                        if cell % 7 == 0 {
                            f32::NAN
                        } else {
                            (cell % 101) as f32
                        },
                        85.0,
                        if cell % 5 == 0 { 2e-6 } else { 0.0 },
                        if level <= 400 { 3e-6 } else { f32::NAN },
                        height,
                        255.0,
                        if cell % 11 == 0 { f32::INFINITY } else { -0.1 },
                        4.0,
                        -2.0,
                    ]);
                }
                let mut extra = [f32::NAN; EXTRA_FIELDS];
                extra[..6].copy_from_slice(&[100.0, 40000.0, 0.0, 30.0, 20.0, 10.0]);
                raw.extras.push(extra);
            }
            let expected = derive_with_parallelism(&raw, false).unwrap();
            for threads in [1, 4] {
                let pool = rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .build()
                    .unwrap();
                let actual = pool.install(|| derive(&raw)).unwrap();
                assert_eq!(actual.levels, expected.levels);
                for (a, b) in actual
                    .columns
                    .iter()
                    .flatten()
                    .zip(expected.columns.iter().flatten())
                    .chain(
                        actual
                            .profiles
                            .iter()
                            .flatten()
                            .zip(expected.profiles.iter().flatten()),
                    )
                {
                    assert_eq!(a.to_bits(), b.to_bits());
                }
            }
        }
    }

    #[test]
    fn ec_sigma_low_cloud_override_assigns_low_material_above_high_terrain() {
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 3650.0;
        let levels = [250, 300, 400, 500, 600, 700, 850, 925];
        let mut rows = [[0.0_f32; RAW_FIELDS]; 8];
        let heights = [
            10_500.0, 9_200.0, 7_300.0, 5_650.0, 4_250.0, 3_050.0, 1_500.0, 780.0,
        ];
        for (idx, row) in rows.iter_mut().enumerate() {
            *row = [
                0.0,
                40.0,
                f32::NAN,
                f32::NAN,
                heights[idx],
                260.0,
                f32::NAN,
                0.0,
                0.0,
            ];
        }
        rows[4][0] = 80.0;
        rows[4][1] = 88.0;
        let ctx = LevelContext::new(&levels);
        let mut profiles = vec![[0.0; PROFILE_FIELDS]; levels.len()];
        let mut families = vec![0u8; levels.len()];
        let overrides = [0, 0, 1, 1, 2, 2, 2, 2];
        let column = derive_cell_into(
            &levels,
            &ctx,
            &rows,
            &extra,
            [0; 3],
            0.0,
            0.0,
            Some(&overrides),
            cloud::RhReference::Water,
            &mut profiles,
            &mut families,
        )
        .unwrap();
        assert_eq!(families, overrides);
        assert!(
            column[2] >= 0.79,
            "expected strong low amount, got {}",
            column[2]
        );
        assert_eq!(column[1], 0.0);
        assert_eq!(column[28], 0.0, "mid material must stay 0");
        assert!(
            column[29] > 0.0,
            "sigma-overridden 600 hPa low cloud must populate low material (column[29]), got {}",
            column[29]
        );
    }
}
