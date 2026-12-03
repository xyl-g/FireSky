//! Complete theoretical pressure-profile cross-sections over verified per-hour bundles.
use crate::astronomy::Phenomenon;
use crate::native::profile_diagnostics::Stencil;
use crate::native::timeline::{self, ModelTimes, Point};
use crate::tensor_bundle::{source_identity, ProfileTensor, SourceIdentity};
use crate::time_contract::{parse_date, parse_utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

const CONTRACT: &str = "rust-cross-section-source-v1";
const RADIUS_KM: f64 = 6371.0;
const OBSERVER_RADIUS_KM: f64 = RADIUS_KM * 7.0 / 6.0;
const MIN_PATH_CLOUD_AMOUNT: f32 = 0.06;
const PATH_LAYER_EDGE_SOFTNESS_M: f64 = 200.0;

#[derive(Clone, Copy)]
struct ObserverCloudDeck {
    family: u8,
    base_m: f64,
    top_m: f64,
    coverage: f32,
}

/// Sampled-section visibility, not the national angular-area integral. Each
/// column owns its midpoint interval; correlated clouds of one family use max
/// coverage, so extra pressure levels or distance samples do not darken a deck.
fn observer_cloud_transmission(
    distances: &[f32],
    decks: &[Vec<ObserverCloudDeck>],
    observer_m: f64,
    target: usize,
    target_family: u8,
    target_m: f64,
) -> f32 {
    let distance = f64::from(distances[target]);
    let mut blocking = [0.0_f32; 3];
    for column in 0..=target {
        let left = if column == 0 {
            0.0
        } else {
            f64::from(distances[column - 1] + distances[column]) * 0.5
        };
        let right = if column == target {
            distance
        } else {
            f64::from(distances[column] + distances[column + 1]) * 0.5
        };
        let (low, high) = if distance <= 1e-6 {
            (observer_m.min(target_m), observer_m.max(target_m))
        } else {
            sight_height_range(observer_m, target_m, distance, left, right)
        };
        for deck in &decks[column] {
            if column == target && deck.family == target_family {
                continue;
            }
            if high > deck.base_m && low < deck.top_m {
                let family = usize::from(deck.family - 1);
                blocking[family] = blocking[family].max(deck.coverage);
            }
        }
    }
    blocking.iter().map(|&amount| 1.0 - amount).product()
}

fn sight_height_range(observer: f64, target: f64, distance: f64, left: f64, right: f64) -> (f64, f64) {
    let a = sight_height(observer, target, distance, left);
    let b = sight_height(observer, target, distance, right);
    let mut low = a.min(b);
    // The chord can pass below both endpoints within a wide sampled interval.
    let radius = OBSERVER_RADIUS_KM * 1000.0;
    let angle = distance / OBSERVER_RADIUS_KM;
    let slope = ((radius + target) * angle.cos() - (radius + observer))
        / ((radius + target) * angle.sin());
    let minimum_distance = (-slope).atan() * OBSERVER_RADIUS_KM;
    if minimum_distance > left && minimum_distance < right {
        low = low.min(sight_height(observer, target, distance, minimum_distance));
    }
    (low, a.max(b))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    source_path: PathBuf,
    source_identity: SourceIdentity,
    point: InputPoint,
    offset_minutes: f64,
    #[serde(default = "default_radius")]
    max_distance_km: f64,
    #[serde(default = "default_step")]
    distance_step_km: f64,
}
fn default_radius() -> f64 {
    1000.0
}
fn default_step() -> f64 {
    25.0
}

fn layer_bounds(profile: &[[f32; 24]], row: usize, terrain_m: f64) -> Option<(f64, f64)> {
    let center = f64::from(profile.get(row)?[1]);
    if !center.is_finite() || center <= terrain_m {
        return None;
    }
    let below = profile
        .iter()
        .map(|value| f64::from(value[1]))
        .filter(|&height| height.is_finite() && height < center)
        .max_by(f64::total_cmp);
    let above = profile
        .iter()
        .map(|value| f64::from(value[1]))
        .filter(|&height| height.is_finite() && height > center)
        .min_by(f64::total_cmp);
    let bottom = below
        .map_or(terrain_m, |height| (height + center) * 0.5)
        .max(terrain_m);
    let top = above.map_or_else(
        || center + (center - bottom).max(500.0) * 0.5,
        |height| (height + center) * 0.5,
    );
    (top > bottom).then_some((bottom, top))
}

fn smooth_unit(value: f64) -> f64 {
    let value = value.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

fn layer_intersection(ray_height_m: f64, bottom_m: f64, top_m: f64) -> f32 {
    if ray_height_m <= bottom_m || ray_height_m >= top_m {
        return 0.0;
    }
    let edge_distance = (ray_height_m - bottom_m).min(top_m - ray_height_m);
    smooth_unit(edge_distance / PATH_LAYER_EDGE_SOFTNESS_M) as f32
}

fn sample_bin_width_km(distances: &[f32], index: usize, target_distance: f32) -> f32 {
    let distance = distances[index];
    let left = if index == 0 {
        distance
    } else {
        (distances[index - 1] + distance) * 0.5
    };
    let right = if index + 1 == distances.len() {
        distance + (distance - distances[index - 1]) * 0.5
    } else {
        (distance + distances[index + 1]) * 0.5
    };
    (right - left.max(target_distance)).max(0.0)
}

/// Estimate cloud extinction from each theoretically sunlit model layer toward
/// the sun using only the sampled vertical profiles in this cross-section.
fn cloud_path_diagnostics(
    distances: &[f32],
    profiles: &[Vec<[f32; 24]>],
    terrain: &[f64],
    required_height: &[f32],
    solar_elevation_deg: f64,
) -> (Vec<Vec<Option<f32>>>, Vec<Vec<Option<f32>>>) {
    let level_count = profiles.first().map_or(0, Vec::len);
    let mut transmissions = vec![vec![None; level_count]; profiles.len()];
    let mut sunlit_fractions = vec![vec![None; level_count]; profiles.len()];
    if profiles.len() != distances.len()
        || profiles.len() != terrain.len()
        || profiles.len() != required_height.len()
        || level_count == 0
        || profiles.iter().any(|profile| profile.len() != level_count)
    {
        return (transmissions, sunlit_fractions);
    }

    let bounds: Vec<Vec<_>> = profiles
        .iter()
        .zip(terrain)
        .map(|(profile, &ground)| {
            (0..level_count)
                .map(|row| layer_bounds(profile, row, ground))
                .collect()
        })
        .collect();
    let optics: Vec<Vec<[f32; 5]>> = profiles
        .iter()
        .map(|profile| {
            profile
                .iter()
                .map(crate::native::cloud::effective_profile)
                .collect()
        })
        .collect();

    for target in 0..profiles.len() {
        for row in 0..level_count {
            let Some((bottom, top)) = bounds[target][row] else {
                continue;
            };
            let amount = optics[target][row][0];
            if !amount.is_finite() || amount < MIN_PATH_CLOUD_AMOUNT {
                continue;
            }
            let lit_bottom = bottom.max(f64::from(required_height[target]));
            let sunlit = ((top - lit_bottom) / (top - bottom)).clamp(0.0, 1.0) as f32;
            if sunlit <= 0.0 {
                continue;
            }
            sunlit_fractions[target][row] = Some(sunlit);
            let target_height = (lit_bottom + top) * 0.5;
            let mut optical_depth = 0.0_f32;
            let mut peak_blocking = 0.0_f32;

            for blocker in target + 1..profiles.len() {
                let path_height = crate::native::solar_ray_height(
                    f64::from(distances[target]),
                    target_height,
                    f64::from(distances[blocker]),
                    solar_elevation_deg,
                );
                let mut transmission = 1.0_f32;
                for blocker_row in 0..level_count {
                    let Some((blocker_bottom, blocker_top)) = bounds[blocker][blocker_row] else {
                        continue;
                    };
                    let blocker_amount = optics[blocker][blocker_row][0];
                    let blocker_opacity = optics[blocker][blocker_row][2];
                    if !blocker_amount.is_finite() || !blocker_opacity.is_finite() {
                        continue;
                    }
                    let intersection = layer_intersection(path_height, blocker_bottom, blocker_top);
                    let blocking =
                        (blocker_amount * blocker_opacity * intersection).clamp(0.0, 1.0);
                    transmission *= 1.0 - blocking;
                }
                let blocking = (1.0 - transmission).clamp(0.0, 1.0);
                let step_km = sample_bin_width_km(distances, blocker, distances[target]);
                optical_depth += crate::native::cloud_optical_depth_increment(blocking, step_km);
                peak_blocking = peak_blocking.max(blocking);
                if optical_depth >= 7.0 {
                    optical_depth = 7.0;
                    break;
                }
            }
            transmissions[target][row] = Some(if optical_depth >= 7.0 {
                0.0
            } else {
                crate::native::cloud_transmission_from_path(optical_depth, peak_blocking)
            });
        }
    }
    (transmissions, sunlit_fractions)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InputPoint {
    lat: f64,
    lon: f64,
    elevation_m: f64,
    timezone_name: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Geometry {
    rows: usize,
    cols: usize,
    lat0: f32,
    lon0: f32,
    spacing: f32,
}

fn family(level: f32) -> usize {
    if level <= 400.0 { 0 } else if level <= 700.0 { 1 } else { 2 }
}

fn profile_wind(profile: &[[f32; 24]], levels: &[f32], cloud_family: usize) -> [f32; 2] {
    let mut cloud = [0.0; 3];
    let mut fallback = [0.0; 3];
    for (row, &level) in profile.iter().zip(levels) {
        if family(level) != cloud_family || !row[4].is_finite() || !row[5].is_finite() { continue; }
        let amount = crate::native::cloud::effective_profile(row)[0];
        let weight = if amount.is_finite() { amount.max(0.0) } else { 0.0 };
        let rh = if row[0].is_finite() { (row[0] / 100.).clamp(0., 1.) } else { 0.0 };
        let fallback_weight = amount.max(rh).max(1e-6);
        for (sum, w) in [(&mut cloud, weight), (&mut fallback, fallback_weight)] {
            sum[0] += row[4] * w;
            sum[1] += row[5] * w;
            sum[2] += w;
        }
    }
    let sum = if cloud[2] > 0. { cloud } else { fallback };
    if sum[2] > 0. { [sum[0] / sum[2], sum[1] / sum[2]] } else { [0.; 2] }
}

fn displaced_stencil(
    geometry: &Geometry, point: [f32; 2], wind: [f32; 2], seconds: f32,
) -> Result<Stencil, String> {
    let lat = (point[0] + (wind[1] * seconds / (RADIUS_KM as f32 * 1000.)).to_degrees()).clamp(-89.9, 89.9);
    let lon = point[1] + (wind[0] * seconds / (RADIUS_KM as f32 * 1000.
        * point[0].to_radians().cos().abs().max(0.2))).to_degrees();
    Stencil::new([lat, lon], [geometry.lat0, geometry.lon0], geometry.spacing, geometry.rows, geometry.cols)
}

fn sample_profiles(tensor: &ProfileTensor, stencils: &[Stencil], levels: usize) -> Result<Vec<Vec<[f32; 24]>>, String> {
    let mut selected: Vec<_> = stencils.iter().flat_map(Stencil::cells).collect();
    selected.sort_unstable();
    selected.dedup();
    let values = tensor.load_cells(&selected)?;
    stencils.iter().map(|stencil| {
        let stencil = stencil.remapped(|cell| selected.binary_search(&cell).unwrap());
        let mut profile = vec![[f32::NAN; 24]; levels];
        stencil.sample_with_missing(0., profile.as_flattened_mut(), f32::NAN, |_, cell, field| values[cell * levels * 24 + field])?;
        Ok(profile)
    }).collect()
}

fn advected_profiles(
    tensor: &ProfileTensor, geometry: &Geometry, points: &[[f32; 2]], levels: &[f32],
    stationary: Vec<Vec<[f32; 24]>>, seconds: f32,
) -> Result<Vec<Vec<[f32; 24]>>, String> {
    if seconds == 0.0 { return Ok(stationary); }
    let mut midpoints = Vec::with_capacity(points.len() * 3);
    for (point, profile) in points.iter().zip(&stationary) {
        for cloud_family in 0..3 {
            midpoints.push(displaced_stencil(geometry, *point, profile_wind(profile, levels, cloud_family), seconds * 0.5)?);
        }
    }
    let midpoint_profiles = sample_profiles(tensor, &midpoints, levels.len())?;
    let mut departures = Vec::with_capacity(midpoints.len());
    for (i, point) in points.iter().enumerate() {
        for cloud_family in 0..3 {
            departures.push(displaced_stencil(geometry, *point,
                profile_wind(&midpoint_profiles[i * 3 + cloud_family], levels, cloud_family), seconds)?);
        }
    }
    let sampled = sample_profiles(tensor, &departures, levels.len())?;
    Ok(stationary.into_iter().enumerate().map(|(i, mut profile)| {
        for (j, &level) in levels.iter().enumerate() {
            let terrain = profile[j][23];
            profile[j] = sampled[i * 3 + family(level)][j];
            profile[j][23] = terrain;
            for cloud_family in 0..3 {
                profile[j][[7, 15, 16][cloud_family]] = mean(&sampled[i * 3 + cloud_family], [7, 15, 16][cloud_family]) as f32;
                for field in 17 + cloud_family * 2..19 + cloud_family * 2 {
                    profile[j][field] = mean(&sampled[i * 3 + cloud_family], field) as f32;
                }
            }
        }
        profile
    }).collect())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    manifest: PathBuf,
    identity: SourceIdentity,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    contract: String,
    model_source: String,
    terrain_source: Option<String>,
    target_date: String,
    phenomenon: Phenomenon,
    cycle_utc: String,
    hours: Vec<f64>,
    pressure_levels: Vec<f32>,
    geometry: Geometry,
    profile_bundles: Vec<Frame>,
}

fn child(root: &Path, path: &Path) -> Result<PathBuf, String> {
    if path.components().count() != 2
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || path.file_name().and_then(|v| v.to_str()) != Some("manifest.json")
    {
        return Err("profile reference must be a local child manifest".into());
    }
    Ok(root.join(path))
}

pub(crate) fn for_point(
    source_path: PathBuf,
    source_identity: SourceIdentity,
    point: &crate::frames::Point,
    offset_minutes: f64,
) -> Result<Value, String> {
    execute(Params {
        source_path,
        source_identity,
        point: InputPoint {
            lat: point.lat,
            lon: point.lon,
            elevation_m: point.elevation_m,
            timezone_name: point.timezone_name.clone(),
        },
        offset_minutes,
        max_distance_km: default_radius(),
        distance_step_km: default_step(),
    })
}

pub fn execute(params: Params) -> Result<Value, String> {
    if !params.offset_minutes.is_finite()
        || !params.max_distance_km.is_finite()
        || !(0.0..=1000.0).contains(&params.max_distance_km)
        || !params.distance_step_km.is_finite()
        || !(0.1..=1000.0).contains(&params.distance_step_km)
        || (params.max_distance_km + 0.1) / params.distance_step_km > 4096.0
        || params.point.timezone_name.len() > 128
    {
        return Err("cross-section requires bounded finite distances, offset and timezone".into());
    }
    let (source, identity): (Source, _) =
        crate::request_file::read(&params.source_path, 256 * 1024)?;
    if identity != params.source_identity {
        return Err("cross-section source checksum mismatch".into());
    }
    let geometry = &source.geometry;
    let levels = &source.pressure_levels;
    let cells = geometry
        .rows
        .checked_mul(geometry.cols)
        .ok_or("grid overflow")?;
    if source.contract != CONTRACT
        || !matches!(source.model_source.as_str(), "ec" | "gfs")
        || source.hours.is_empty()
        || source.hours.len() > 64
        || source.hours.len() != source.profile_bundles.len()
        || source.hours.iter().any(|v| !v.is_finite() || *v < 0.0)
        || source.hours.windows(2).any(|w| w[0] >= w[1])
        || levels.is_empty()
        || levels.len() > 256
        || levels
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0 || *v > 1100.0)
        || levels.windows(2).any(|w| w[0] >= w[1])
    {
        return Err("invalid cross-section source contract or time/pressure axes".into());
    }
    let point = Point {
        lat: params.point.lat,
        lon: params.point.lon,
        elevation_m: params.point.elevation_m,
        timezone: params
            .point
            .timezone_name
            .parse()
            .map_err(|_| "unknown IANA timezone")?,
    };
    // Validate geometry even when the requested path has only its origin.
    Stencil::new(
        [point.lat as f32, point.lon as f32],
        [geometry.lat0, geometry.lon0],
        geometry.spacing,
        geometry.rows,
        geometry.cols,
    )?;
    let cycle = parse_utc(&source.cycle_utc)?;
    let rising = matches!(source.phenomenon, Phenomenon::Dawn);
    let prepared = timeline::prepare(
        &[point],
        parse_date(&source.target_date)?,
        rising,
        Some(ModelTimes {
            cycle_epoch: cycle.timestamp() as f64
                + f64::from(cycle.timestamp_subsec_micros()) / 1e6,
            hours: &source.hours,
        }),
    )
    .map_err(|e| e.to_string())?;
    let row = &prepared.rows[0];
    let index = row
        .evaluation
        .iter()
        .position(|&t| ((t - row.anchor) / 60.0 - params.offset_minutes).abs() <= 1e-7)
        .ok_or("cross-section offset must exactly match the event's five-minute grid")?;
    let samples = prepared
        .samples
        .as_ref()
        .ok_or("missing profile time samples")?;
    let sample = &samples[0][index * 9..index * 9 + 9];
    let left = sample[2] as usize;
    let right = sample[3] as usize;
    let weight = sample[4];
    if right < left
        || right > left + 1
        || right >= source.hours.len()
        || !weight.is_finite()
        || !(0.0..=1.0).contains(&weight)
        || (left == right && weight != 0.0)
    {
        return Err("invalid cross-section time interpolation".into());
    }
    let root = params
        .source_path
        .parent()
        .ok_or("cross-section source has no parent")?;
    let open = |index: usize| -> Result<ProfileTensor, String> {
        let frame = &source.profile_bundles[index];
        let tensor = ProfileTensor::open(
            &child(root, &frame.manifest)?,
            frame.identity.clone(),
            cells,
            levels.len(),
        )?;
        tensor.validate_axis(index, source.hours[index], levels)?;
        Ok(tensor)
    };
    // NumPy arange(float64 start/step, dtype=float32) uses a float32 step.
    let count = ((params.max_distance_km + 0.1) / params.distance_step_km).ceil() as usize;
    let distances: Vec<f32> = (0..count)
        .map(|i| i as f32 * params.distance_step_km as f32)
        .collect();
    let mut stencils = Vec::with_capacity(count);
    let mut coordinates = Vec::with_capacity(count);
    for &distance in &distances {
        let (lat, lon) = crate::native::destination_point(
            point.lat,
            point.lon,
            f64::from(sample[1]),
            f64::from(distance),
        );
        coordinates.push([lat as f32, lon as f32]);
        stencils.push(Stencil::new(
            [lat as f32, lon as f32],
            [geometry.lat0, geometry.lon0],
            geometry.spacing,
            geometry.rows,
            geometry.cols,
        )?);
    }
    let mut selected: Vec<_> = stencils.iter().flat_map(Stencil::cells).collect();
    selected.sort_unstable();
    selected.dedup();
    let first = open(left)?;
    let first_values = first.load_cells(&selected)?;
    let second = if right == left {
        None
    } else {
        Some(open(right)?)
    };
    let second_values = second
        .as_ref()
        .map(|s| s.load_cells(&selected))
        .transpose()?;
    let frames = [
        &first_values[..],
        second_values.as_deref().unwrap_or(&first_values),
    ];
    let mut side_profiles = Vec::with_capacity(2);
    for (side, tensor) in [&first, second.as_ref().unwrap_or(&first)].into_iter().enumerate() {
        let stationary = stencils.iter().map(|stencil| {
            let stencil = stencil.remapped(|cell| selected.binary_search(&cell).unwrap());
            let mut profile = vec![[f32::NAN; 24]; levels.len()];
            stencil.sample_with_missing(0., profile.as_flattened_mut(), f32::NAN,
                |_, cell, field| frames[side][cell * levels.len() * 24 + field])?;
            Ok(profile)
        }).collect::<Result<Vec<_>, String>>()?;
        let seconds = if side == 0 { -sample[7].max(0.) } else { sample[8].max(0.) };
        side_profiles.push(advected_profiles(tensor, geometry, &coordinates, levels, stationary, seconds)?);
    }
    let mut values = Vec::with_capacity(count);
    let mut terrain = Vec::with_capacity(count);
    for (index, stencil) in stencils.into_iter().enumerate() {
        let stencil = stencil.remapped(|cell| selected.binary_search(&cell).unwrap());
        let mut profile = vec![[0.0; 24]; levels.len()];
        stencil.sample_with_missing(weight, profile.as_flattened_mut(), f32::NAN, |second, cell, field| {
            frames[usize::from(second)][cell * levels.len() * 24 + field]
        })?;
        let supported = stencil.has_finite_support(levels.len(), |second, cell, level| {
            frames[usize::from(second)][(cell * levels.len() + level) * 24 + 23]
        });
        let finite: Vec<_> = profile
            .iter()
            .map(|p| p[23])
            .filter(|v| v.is_finite())
            .collect();
        let height = f64::from(numpy_sum(&finite)) / finite.len() as f64;
        if index > 0 && (!supported || !height.is_finite()) {
            return Err(
                "profile lacks remote terrain; observer elevation cannot replace it".into(),
            );
        }
        terrain.push(if index == 0 {
            point.elevation_m
        } else {
            height
        });
        for (level, row) in profile.iter_mut().enumerate() {
            for field in 0..23 {
                let a = side_profiles[0][index][level][field];
                let b = side_profiles[1][index][level][field];
                row[field] = if a.is_finite() && b.is_finite() { a + (b-a)*weight }
                    else if a.is_finite() { a } else { b };
            }
        }
        values.push(profile);
    }
    let result = assemble(
        &source,
        point,
        params.max_distance_km,
        &distances,
        &terrain,
        &values,
        f64::from(sample[0]),
        f64::from(sample[1]),
        ((row.evaluation[index] - row.anchor) / 60.0).round_ties_even() as i32,
        crate::astronomy::local_iso(
            crate::assessment::from_epoch(row.evaluation[index])?,
            point.timezone,
        )?,
    );
    first.revalidate()?;
    if let Some(second) = second {
        second.revalidate()?;
    }
    if source_identity(&params.source_path)? != identity {
        return Err("cross-section source changed during execution".into());
    }
    Ok(result)
}

// NumPy's contiguous float32 pairwise reduction (including its eight lanes).
fn numpy_sum(values: &[f32]) -> f32 {
    if values.len() < 8 {
        return values.iter().fold(-0.0, |s, &v| s + v);
    }
    if values.len() > 128 {
        let middle = (values.len() / 2) / 8 * 8;
        return numpy_sum(&values[..middle]) + numpy_sum(&values[middle..]);
    }
    let mut lanes: [f32; 8] = values[..8].try_into().unwrap();
    let end = values.len() - values.len() % 8;
    for chunk in values[8..end].as_chunks::<8>().0 {
        for (a, b) in lanes.iter_mut().zip(chunk) {
            *a += b;
        }
    }
    let sum = ((lanes[0] + lanes[1]) + (lanes[2] + lanes[3]))
        + ((lanes[4] + lanes[5]) + (lanes[6] + lanes[7]));
    values[end..].iter().fold(sum, |s, &v| s + v)
}
fn mean(profile: &[[f32; 24]], field: usize) -> f64 {
    let values: Vec<_> = profile
        .iter()
        .map(|p| p[field])
        .filter(|v| v.is_finite())
        .collect();
    f64::from(numpy_sum(&values) / values.len() as f32)
}
fn rounded(value: f64, places: i32) -> Value {
    if !value.is_finite() {
        return Value::Null;
    }
    // Formatting, unlike multiply/round/divide, preserves binary half-way cases.
    let value = format!("{:.*}", places as usize, value)
        .parse::<f64>()
        .unwrap();
    json!(value)
}

/// Pick the evaluation step closest to the requested offset. Callers derive
/// offsets from report anchors (sunset/sunrise), which can differ from the
/// timeline anchor by sub-minute amounts; exact matching would reject every
/// such request. On-grid offsets still resolve to their exact step.
fn nearest_evaluation_index(evaluation: &[f64], anchor: f64, offset_minutes: f64) -> Option<usize> {
    let target = anchor + offset_minutes * 60.0;
    evaluation
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - target).abs().total_cmp(&(b.1 - target).abs()))
        .map(|(index, _)| index)
}

/// Snap a report-derived offset onto the event's five-minute evaluation grid.
/// Desktop point/service reports anchor steps at sunset/sunrise while the
/// frozen profile timeline uses its own anchor; the two can differ by
/// sub-minute amounts. Strict `execute` keeps its exact contract for frozen
/// profile queries; automatic cross-sections snap first.
pub(crate) fn snap_offset_to_event_grid(
    source_path: &Path,
    point: &crate::frames::Point,
    offset_minutes: f64,
) -> Result<f64, String> {
    let (source, _identity): (Source, _) = crate::request_file::read(source_path, 256 * 1024)?;
    let cycle = parse_utc(&source.cycle_utc)?;
    let zone: chrono_tz::Tz = point
        .timezone_name
        .parse()
        .map_err(|_| "unknown observer timezone")?;
    let prepared = timeline::prepare(
        &[Point {
            lat: point.lat,
            lon: point.lon,
            elevation_m: point.elevation_m,
            timezone: zone,
        }],
        parse_date(&source.target_date)?,
        matches!(source.phenomenon, Phenomenon::Dawn),
        Some(ModelTimes {
            cycle_epoch: cycle.timestamp() as f64
                + f64::from(cycle.timestamp_subsec_micros()) / 1e6,
            hours: &source.hours,
        }),
    )
    .map_err(|e| e.to_string())?;
    let row = &prepared.rows[0];
    let index = nearest_evaluation_index(&row.evaluation, row.anchor, offset_minutes)
        .ok_or("cross-section event has no evaluation grid")?;
    Ok((row.evaluation[index] - row.anchor) / 60.0)
}

#[allow(clippy::too_many_arguments)]
fn assemble(
    source: &Source,
    observer: Point,
    radius: f64,
    distances: &[f32],
    terrain: &[f64],
    profiles: &[Vec<[f32; 24]>],
    solar: f64,
    azimuth: f64,
    offset: i32,
    valid_time: String,
) -> Value {
    let levels = &source.pressure_levels;
    let shadow: Vec<f32> = distances
        .iter()
        .map(|&distance| {
            crate::native::required_illumination_height_m(f64::from(distance), solar, 0.0) as f32
        })
        .collect();
    let (path_transmission, sunlit_fraction) =
        cloud_path_diagnostics(distances, profiles, terrain, &shadow, solar);
    let mut targets = Vec::new();
    let mut amounts = Vec::new();
    let mut status_rows = Vec::new();
    let mut family_rows = Vec::new();
    let mut base_rows = Vec::new();
    let mut top_rows = Vec::new();
    let mut decks = vec![Vec::new(); profiles.len()];
    let mut target_indices = Vec::new();
    for (distance_index, profile) in profiles.iter().enumerate() {
        let amount: Vec<_> = profile
            .iter()
            .map(|p| crate::native::cloud::effective_profile(p)[0])
            .collect();
        let max_where = |condition: &dyn Fn(f32) -> bool| {
            levels
                .iter()
                .zip(&amount)
                .filter(|(p, _)| condition(**p))
                .map(|(_, &a)| a)
                .fold(0.0_f32, f32::max)
        };
        let upper = max_where(&|p| p <= 300.0);
        let middle = max_where(&|p| p > 400.0 && p <= 700.0);
        let boundary = max_where(&|p| p == 400.0);
        let pair = if levels.contains(&250.0) && levels.contains(&300.0) {
            levels
                .iter()
                .zip(&amount)
                .filter(|(p, _)| **p == 250.0 || **p == 300.0)
                .map(|(_, &a)| a)
                .fold(1.0_f32, f32::min)
        } else {
            0.0
        };
        let adaptive = upper >= 0.30 && !(boundary >= 0.60 && (middle < 0.40 || pair >= 0.80));
        let families: Vec<u8> = levels
            .iter()
            .map(|&p| {
                if p <= 400.0 && !(p == 400.0 && adaptive) {
                    1
                } else if p <= 700.0 {
                    2
                } else {
                    3
                }
            })
            .collect();
        let mut statuses = vec![Value::Null; levels.len()];
        let mut bases = vec![Value::Null; levels.len()];
        let mut tops = vec![Value::Null; levels.len()];
        let distance = f64::from(distances[distance_index]);
        for (code, name, label, base_field) in [
            (1, "high", "高云压力族", 17),
            (2, "middle", "中云压力族", 19),
            (3, "low", "低云压力族", 21),
        ] {
            let cloudy: Vec<_> = families
                .iter()
                .zip(&amount)
                .enumerate()
                .filter(|(_, (&family, &a))| family == code && a >= 0.06)
                .map(|(i, _)| i)
                .collect();
            if cloudy.is_empty() {
                continue;
            }
            let mut base = cloudy
                .iter()
                // A lone cloudy pressure level still represents a layer. Use
                // its lower pressure-cell edge instead of collapsing base and
                // top to the same height (which also hides it in native UIs).
                .filter_map(|&i| layer_bounds(profile, i, terrain[distance_index]))
                .map(|(bottom, _)| bottom)
                .fold(f64::INFINITY, f64::min);
            let mut top = cloudy
                .iter()
                .map(|&i| profile[i][1])
                .fold(f32::NAN, f32::max) as f64;
            let aggregate_base = mean(profile, base_field);
            let aggregate_top = mean(profile, base_field + 1);
            if aggregate_base.is_finite()
                && aggregate_top.is_finite()
                && aggregate_top > aggregate_base
                && !(code == 1
                    && adaptive
                    && levels.contains(&400.0)
                    && (aggregate_base < base - 1500.0 || aggregate_top > top + 1500.0))
            {
                base = base.min(aggregate_base);
                top = top.max(aggregate_top);
            }
            if !base.is_finite() || !top.is_finite() {
                continue;
            }
            let coverage = cloudy.iter().map(|&i| {
                let optics = crate::native::cloud::effective_profile(&profile[i]);
                (optics[0] * optics[2]).clamp(0.0, 1.0)
            }).fold(0.0_f32, f32::max);
            decks[distance_index].push(ObserverCloudDeck {
                family: code, base_m: base, top_m: top, coverage,
            });
            let lit_base = base.max(f64::from(shadow[distance_index]));
            let lit = top > lit_base;
            let visible_height = if lit { 0.5 * (lit_base + top) } else { top };
            let horizon = horizon_margin(observer.elevation_m, visible_height, distance);
            let clearance = (1..=distance_index)
                .map(|i| {
                    sight_height(
                        observer.elevation_m,
                        visible_height,
                        distance,
                        f64::from(distances[i]),
                    ) - terrain[i]
                        - 25.0
                })
                .filter(|v| v.is_finite())
                .fold(f64::INFINITY, f64::min);
            let blocked = clearance <= 0.0;
            let status = if !lit {
                1
            } else if horizon <= 0.0 || blocked {
                2
            } else {
                3
            };
            let reason = if status == 3 {
                "云体至少部分高于理论照明阈值，且受照段高于几何地平线；此候选状态未评估云体遮挡"
            } else if !lit {
                "云体未达到理论照明高度"
            } else if horizon <= 0.0 && blocked {
                "已高于理论照明阈值，但低于几何地平线且回程地形阻挡"
            } else if horizon <= 0.0 {
                "已高于理论照明阈值，但低于几何地平线"
            } else if blocked {
                "已高于理论照明阈值，但回程视线被地形遮挡"
            } else {
                "已高于理论照明阈值，但回程几何视线不可见"
            };
            let condensate = |field: usize| -> f64 {
                let values: Vec<_> = cloudy
                    .iter()
                    .map(|&i| profile[i][field])
                    .map(|v| if v.is_nan() { 0.0 } else { v })
                    .collect();
                f64::from(numpy_sum(&values))
            };
            let mut phase =
                crate::characteristics::phase(Some(condensate(12)), Some(condensate(11)));
            phase["source"] = if phase["label"] == "unknown" {
                json!("same-target-condensate-unavailable")
            } else {
                json!(format!(
                    "{}-pressure-level-condensate-same-distance-same-pressure-family",
                    source.model_source
                ))
            };
            for &i in &cloudy {
                statuses[i] = json!(status);
                bases[i] = rounded(f64::from(base as f32), 2);
                tops[i] = rounded(f64::from(top as f32), 2);
            }
            targets.push(json!({
                "distance_km":distance,"pressure_family":name,"pressure_family_label":label,
                "cloud_phase":phase,"cloud_base_asl_m":base,"cloud_top_asl_m":top,
                "target_terrain_asl_m":terrain[distance_index],
                "cloud_base_agl_m":(base-terrain[distance_index]).max(0.0),
                "cloud_top_agl_m":(top-terrain[distance_index]).max(0.0),
                "cloud_base_above_observer_m":base-observer.elevation_m,
                "cloud_top_above_observer_m":top-observer.elevation_m,
                "geometric_horizon_margin_m":horizon,"observer_terrain_blocked":blocked,
                "observer_terrain_clearance_m":if clearance.is_finite() {Some(clearance)} else {None},
                "required_base_asl_m":f64::from(shadow[distance_index]),
                "required_base_agl_m":f64::from(shadow[distance_index]-terrain[distance_index] as f32),
                "status":if status==3 {"burnable"} else if status==2 {"illuminated_not_visible"} else {"not_burnable"},
                "status_reason":reason,
            }));
            target_indices.push((distance_index, code, visible_height));
        }
        amounts.push(
            amount
                .iter()
                .map(|&a| rounded(f64::from(a), 4))
                .collect::<Vec<_>>(),
        );
        family_rows.push(families);
        status_rows.push(statuses);
        base_rows.push(bases);
        top_rows.push(tops);
    }
    let mut observer_transmission = vec![vec![Value::Null; levels.len()]; profiles.len()];
    for (target, &(column, family, visible_height)) in targets.iter_mut().zip(&target_indices) {
        let transmission = observer_cloud_transmission(
            distances, &decks, observer.elevation_m, column, family, visible_height,
        );
        target["observer_cloud_transmission"] = rounded(f64::from(transmission), 4);
        target["cloud_effective_coverage"] = rounded(f64::from(
            decks[column].iter().find(|deck| deck.family == family).unwrap().coverage,
        ), 4);
        target["status_scope"] = json!("illumination-and-terrain-only");
        if target["status"] == "burnable" {
            target["status_reason"] = json!(format!(
                "云体至少部分达到理论受光高度且通过几何/地形检查；剖面返程云透过率约 {:.1}%，仍需结合入射消光和角度积分判断可见火烧云",
                transmission * 100.0,
            ));
        }
        for (row, &code) in family_rows[column].iter().enumerate() {
            if code == family && !base_rows[column][row].is_null() {
                observer_transmission[column][row] = rounded(f64::from(transmission), 4);
            }
        }
    }
    let matrix = |field: usize, offset: f32| -> Vec<Vec<Value>> {
        profiles
            .iter()
            .map(|p| {
                p.iter()
                    .map(|p| rounded(f64::from(p[field] + offset), 4))
                    .collect()
            })
            .collect()
    };
    // Reuse the exact family coverage used by the return-path diagnostic.
    let effective_coverage: Vec<Vec<Value>> = family_rows.iter().enumerate().map(|(column, families)| {
        families.iter().enumerate().map(|(row, &family)| {
            if base_rows[column][row].is_null() {
                Value::Null
            } else {
                decks[column].iter().find(|deck| deck.family == family)
                    .map(|deck| rounded(f64::from(deck.coverage), 4)).unwrap_or(Value::Null)
            }
        }).collect()
    }).collect();
    json!({
        "model_source":source.model_source,"terrain_source":source.terrain_source,
        "observer":{"lat":observer.lat,"lon":observer.lon,"elevation_asl_m":observer.elevation_m},
        "offset_minutes":offset,"valid_time_local":valid_time,"solar_elevation_deg":solar,
        "solar_azimuth_deg":azimuth,"spatial_sampling":"bilinear-regular-grid","analysis_radius_km":radius,
        "distances_km":distances.iter().map(|&d| f64::from(d)).collect::<Vec<_>>(),
        "terrain_elevation_asl_m":terrain.iter().map(|&v| rounded(v,2)).collect::<Vec<_>>(),
        "pressure_levels_hpa":levels.iter().map(|&v| v as i32).collect::<Vec<_>>(),
        "required_illumination_base_asl_m":shadow.iter().map(|&h| f64::from(h)).collect::<Vec<_>>(),
        "required_illumination_base_agl_m":shadow.iter().zip(terrain).map(|(&h,&t)| rounded(f64::from(h)-t,2)).collect::<Vec<_>>(),
        "cloud_path_diagnostic":{"method":"sampled-profile-beer-lambert-v1","solar_direction":"increasing-distance","radius_limit_km":radius,"peak_blocking_weight":0.72},
        "observer_cloud_diagnostic":{"method":"sampled-family-envelope-max-coverage-v1","scope":"cross-section-only-not-angular-coverage","effective_earth_radius_km":OBSERVER_RADIUS_KM,"includes_observer_column":true},
        "theoretical_targets":targets,
        "fields":{
            "geopotential_height_asl_m":matrix(1,0.0),"temperature_c":matrix(2,-273.15),
            "rh_percent":matrix(0,0.0),"cloud_fraction_percent":matrix(6,0.0),"cloud_presence":matrix(13,0.0),
            "cloud_amount":amounts,"cloud_liquid_kg_kg":matrix(11,0.0),"cloud_ice_kg_kg":matrix(12,0.0),
            "omega_pa_s":matrix(3,0.0),"u_wind_ms":matrix(4,0.0),"v_wind_ms":matrix(5,0.0),
            "cloud_layer_status":status_rows,"pressure_family_code":family_rows,
            "cloud_layer_base_asl_m":base_rows,"cloud_layer_top_asl_m":top_rows,
            "observer_cloud_transmission":observer_transmission,
            "cloud_effective_coverage":effective_coverage,
            "cloud_path_transmission":path_transmission.iter().map(|column| column.iter().map(|value| value.map(|v| rounded(f64::from(v),4)).unwrap_or(Value::Null)).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "cloud_sunlit_fraction":sunlit_fraction.iter().map(|column| column.iter().map(|value| value.map(|v| rounded(f64::from(v),4)).unwrap_or(Value::Null)).collect::<Vec<_>>()).collect::<Vec<_>>(),
        },
    })
}

fn horizon_margin(observer: f64, target: f64, distance: f64) -> f64 {
    if distance <= 1e-6 {
        return target - observer;
    }
    let radius = OBSERVER_RADIUS_KM * 1000.0;
    let horizon_radius = radius.max(radius + observer);
    let depression = -(radius / horizon_radius).min(1.0).acos();
    let angle = distance / OBSERVER_RADIUS_KM;
    let denominator = angle.cos() - depression.tan() * angle.sin();
    if denominator <= 1e-9 {
        f64::NEG_INFINITY
    } else {
        radius + target - horizon_radius / denominator
    }
}
fn sight_height(observer: f64, target: f64, distance: f64, sample: f64) -> f64 {
    let distance = distance.max(0.0);
    let sample = sample.clamp(0.0, distance);
    if distance <= 1e-6 || sample <= 1e-6 {
        return observer;
    }
    if sample >= distance - 1e-6 {
        return target;
    }
    let radius = OBSERVER_RADIUS_KM * 1000.0;
    let origin = radius + observer;
    let target_radius = radius + target;
    let angle = distance / OBSERVER_RADIUS_KM;
    let tangent = (sample / OBSERVER_RADIUS_KM).tan();
    let denominator =
        target_radius * angle.sin() - tangent * (target_radius * angle.cos() - origin);
    if denominator.abs() <= 1e-9 {
        return observer + sample / distance * (target - observer);
    }
    let fraction = (tangent * origin / denominator).clamp(0.0, 1.0);
    (origin + fraction * (target_radius * angle.cos() - origin))
        .hypot(fraction * target_radius * angle.sin())
        - radius
}

#[cfg(test)]
mod tests {
    use super::{cloud_path_diagnostics, nearest_evaluation_index, observer_cloud_transmission,
        sight_height, sight_height_range, ObserverCloudDeck};

    #[test]
    fn profile_advection_moves_each_family_and_keeps_local_terrain() {
        use crate::tensor_bundle::{BundleWriter, source_identity, ProfileTensor};
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        std::fs::write(&source, b"advection-fixture").unwrap();
        let levels = [300.0, 850.0];
        let mut values = Vec::new();
        for cell in 0..3 {
            for (j, pressure) in levels.into_iter().enumerate() {
                let mut row = [0.0; 24];
                row[1] = if j == 0 { 9000.0 } else { 1500.0 };
                row[4] = if j == 0 { 30.88748 } else { -30.88748 };
                row[6] = cell as f32 * 40.0;
                row[11] = f32::NAN;
                row[12] = f32::NAN;
                row[14] = pressure;
                row[23] = cell as f32 * 100.0;
                values.extend(row);
            }
        }
        let mut writer = BundleWriter::create(&dir.path().join("bundle"), "regional-profiles-v1",
            source_identity(&source).unwrap(), serde_json::json!({
                "frame_index":0,"hour":0,"pressure_levels":levels,"profile_fields":24,
            })).unwrap();
        writer.f32("profiles", &[3, 2, 24], values).unwrap();
        let path = writer.commit(&source).unwrap();
        let tensor = ProfileTensor::open(&path, source_identity(&path).unwrap(), 3, 2).unwrap();
        let geometry = super::Geometry { rows: 1, cols: 3, lat0: 0.0, lon0: 0.0, spacing: 1.0 };
        let stencil = super::Stencil::new([0.0, 1.0], [0.0, 0.0], 1.0, 1, 3).unwrap();
        let stationary = super::sample_profiles(&tensor, &[stencil], 2).unwrap();
        let moved = super::advected_profiles(&tensor, &geometry, &[[0.0, 1.0]], &levels, stationary, -3600.0).unwrap();
        assert!(moved[0][0][6] < 0.01);
        assert!(moved[0][1][6] > 79.99);
        assert_eq!(moved[0][0][23], 100.0);
        assert!(moved[0][0][11].is_nan());
    }

    fn deck(family: u8, base_m: f64, top_m: f64, coverage: f32) -> ObserverCloudDeck {
        ObserverCloudDeck { family, base_m, top_m, coverage }
    }

    #[test]
    fn observer_vertical_target_is_blocked_by_local_low_cloud_not_itself() {
        let high = deck(1, 9000.0, 12000.0, 1.0);
        let low = deck(3, 100.0, 2000.0, 1.0);
        assert_eq!(observer_cloud_transmission(&[0.0], &[vec![high]], 20.0, 0, 1, 9000.0), 1.0);
        assert_eq!(observer_cloud_transmission(&[0.0], &[vec![high, low]], 20.0, 0, 1, 9000.0), 0.0);
        // A cloud below a mountain observer does not block the upward ray.
        assert_eq!(observer_cloud_transmission(&[0.0], &[vec![high, low]], 3000.0, 0, 1, 9000.0), 1.0);
    }

    #[test]
    fn observer_partial_cover_combines_families_once() {
        let decks = vec![vec![deck(3, 100.0, 2000.0, 0.75), deck(2, 3000.0, 6000.0, 0.5)]];
        assert_eq!(observer_cloud_transmission(&[0.0], &decks, 20.0, 0, 1, 9000.0), 0.125);
    }

    #[test]
    fn isolated_ec_high_pressure_level_has_visible_depth_and_correct_illumination() {
        let source: super::Source = serde_json::from_value(serde_json::json!({
            "contract": super::CONTRACT, "model_source": "ec", "terrain_source": null,
            "target_date": "2026-12-03", "phenomenon": "dusk", "cycle_utc": "2026-12-02T12:00:00Z",
            "hours": [21.0], "pressure_levels": [200.0, 250.0, 300.0, 850.0, 925.0],
            "geometry": {"rows": 1, "cols": 1, "lat0": 30.25, "lon0": 120.25, "spacing": 0.25},
            "profile_bundles": []
        })).unwrap();
        let profile: Vec<_> = [(200., 12230., 0.), (250., 10775., 78.), (300., 9534., 0.),
            (850., 1572., 48.), (925., 865., 64.)].into_iter().map(|(pressure, height, fraction)| {
                let mut row = [f32::NAN; 24];
                row[0] = 95.; row[1] = height; row[6] = fraction;
                row[13] = fraction / 100.; row[14] = pressure;
                row
            }).collect();
        let section = super::assemble(&source,
            super::Point {lat: 30.25, lon: 120.25, elevation_m: 14., timezone: chrono_tz::Asia::Shanghai},
            25., &[0., 25.], &[14., 14.], &[profile.clone(), profile],
            -2.89, 246., 10, "2026-12-03T17:08:51+08:00".into());
        let high = &section["theoretical_targets"][0];
        assert_eq!(high["pressure_family"], "high");
        assert_eq!(high["status"], "burnable");
        assert!((high["cloud_base_asl_m"].as_f64().unwrap() - 10154.5).abs() < 0.1);
        assert_eq!(high["cloud_top_asl_m"], 10775.);
        assert!(high["observer_cloud_transmission"].as_f64().unwrap() < 0.6,
            "local low cloud must still attenuate the high layer");
        assert_eq!(section["theoretical_targets"][1]["status"], "not_burnable");
    }

    #[test]
    fn gfs_and_ec_profiles_publish_the_same_optics_used_for_return_occlusion() {
        for model in ["gfs", "ec"] {
            let source: super::Source = serde_json::from_value(serde_json::json!({
                "contract": super::CONTRACT, "model_source": model, "terrain_source": null,
                "target_date": "2026-12-02", "phenomenon": "dusk", "cycle_utc": "2026-12-02T00:00:00Z",
                "hours": [0.0], "pressure_levels": [300.0, 850.0, 925.0],
                "geometry": {"rows": 1, "cols": 1, "lat0": 30.0, "lon0": 120.0, "spacing": 0.25},
                "profile_bundles": []
            })).unwrap();
            let profile = |height: f32, amount: f32| {
                let mut row = [0.0; 24];
                row[0] = 95.0;
                row[1] = height;
                row[6] = amount * 100.0;
                row[11] = 1e-3;
                row[13] = amount;
                row[14] = 300.0;
                row
            };
            let high = profile(9000.0, 0.8);
            let low = profile(1000.0, 0.1);
            let thick_low = profile(1000.0, 1.0);
            let section = super::assemble(&source,
                super::Point {lat: 30.0, lon: 120.0, elevation_m: 20.0, timezone: chrono_tz::Asia::Shanghai}, 25.0,
                &[0.0, 25.0], &[0.0, 0.0],
                &[vec![high, low, low], vec![high, thick_low, thick_low]],
                1.0, 245.0, 0, "2026-12-02T16:58:00+08:00".into());
            let fields = &section["fields"];
            let coverage = fields["cloud_effective_coverage"][0][1].as_f64().unwrap();
            assert!(coverage > 0.0 && coverage <= 0.1);
            assert_eq!(fields["cloud_effective_coverage"][0][1], fields["cloud_effective_coverage"][0][2]);
            assert!(fields["cloud_effective_coverage"][1][1].as_f64().unwrap() > coverage * 5.0);
            let returning = fields["observer_cloud_transmission"][0][0].as_f64().unwrap();
            assert!((returning - (1.0 - coverage)).abs() <= 0.00011);
            let target = section["theoretical_targets"].as_array().unwrap().iter()
                .find(|t| t["distance_km"] == 0.0 && t["pressure_family"] == "low").unwrap();
            assert_eq!(target["cloud_effective_coverage"], fields["cloud_effective_coverage"][0][1]);
        }
    }

    #[test]
    fn observer_cloud_intersection_includes_origin_interval_and_excludes_far_cloud() {
        // At the 25-km node the ray is already above this low deck; the ray
        // crosses it inside the observer's 0..12.5-km column interval.
        let decks = vec![vec![deck(3, 100.0, 500.0, 1.0)], vec![], vec![], vec![deck(2, 0.0, 15000.0, 1.0)]];
        assert_eq!(observer_cloud_transmission(&[0.0, 25.0, 50.0, 75.0], &decks, 20.0, 2, 1, 9000.0), 0.0);
        let decks = vec![vec![], vec![deck(3, 100.0, 500.0, 1.0)], vec![], vec![deck(2, 0.0, 15000.0, 1.0)]];
        assert_eq!(observer_cloud_transmission(&[0.0, 25.0, 50.0, 75.0], &decks, 20.0, 2, 1, 9000.0), 1.0);
    }

    #[test]
    fn observer_same_family_coverage_does_not_depend_on_repeated_samples() {
        let low = deck(3, 0.0, 10000.0, 0.6);
        let sparse = observer_cloud_transmission(&[0.0, 50.0], &[vec![low], vec![low]], 20.0, 1, 1, 9000.0);
        let dense = observer_cloud_transmission(&[0.0, 25.0, 50.0], &[vec![low], vec![low, low], vec![low]], 20.0, 2, 1, 9000.0);
        assert_eq!(sparse, dense);
        assert!((dense - 0.4).abs() < 1e-6);
    }

    #[test]
    fn observer_segment_checks_chord_minimum_between_nodes() {
        let (low, high) = sight_height_range(5000.0, 5000.0, 400.0, 0.0, 400.0);
        let center = sight_height(5000.0, 5000.0, 400.0, 200.0);
        assert!((low - center).abs() < 1e-6);
        assert_eq!(high, 5000.0);
        assert!(low < 3000.0);
        let decks = vec![vec![deck(3, 0.0, 3000.0, 1.0)], vec![deck(3, 0.0, 3000.0, 1.0)]];
        assert_eq!(observer_cloud_transmission(&[0.0, 400.0], &decks, 5000.0, 1, 1, 5000.0), 0.0);
    }

    #[test]
    fn offset_snaps_to_nearest_event_grid_step() {
        let anchor = 1_000_000.25;
        let evaluation: Vec<f64> = (-20..0)
            .map(|step| anchor + f64::from(step * 5) * 60.0)
            .collect();
        // Exact on-grid offsets keep their step.
        assert_eq!(
            nearest_evaluation_index(&evaluation, anchor, -75.0),
            Some(5)
        );
        // Report anchors can sit sub-minute away from the timeline anchor;
        // the derived offset must snap instead of failing the whole forecast.
        assert_eq!(
            nearest_evaluation_index(&evaluation, anchor, -75.0 - 0.25 / 60.0),
            Some(5)
        );
        // The grid spans -100..-5; -72.9 still snaps to the -75 step (5),
        // while -70 lands exactly on step 6.
        assert_eq!(
            nearest_evaluation_index(&evaluation, anchor, -72.9),
            Some(5)
        );
        assert_eq!(
            nearest_evaluation_index(&evaluation, anchor, -70.0),
            Some(6)
        );
        assert_eq!(
            nearest_evaluation_index(&evaluation, anchor, -20.0),
            Some(16)
        );
        assert_eq!(nearest_evaluation_index(&[], anchor, 0.0), None);
    }

    #[test]
    fn azimuth_radar_prefers_solar_side_with_mid_high_canvas_and_low_blocking() {
        let mut samples = [None; 16 * 4];
        // Bearing index 10 (225 deg, SW) aligned with solar azimuth 230 deg: rich mid/high cloud, no low cloud.
        for ring in 0..4 {
            samples[10 * 4 + ring] = Some((0.75_f32, 0.05_f32));
            // Opposite bearing 2 (45 deg, NE): heavy low block.
            samples[2 * 4 + ring] = Some((0.50_f32, 0.85_f32));
        }
        let radar = super::compute_radar_payload(230.0, &samples);
        assert_eq!(radar["contract"], "firesky-azimuth-radar-v1");
        assert_eq!(radar["bearings"].as_array().unwrap().len(), 16);
        assert_eq!(radar["best_azimuth_deg"], 225.0);
        assert_eq!(radar["best_direction_zh"], "西南");
        assert_eq!(radar["best_direction_en"], "SW");
    }

    #[test]
    fn cloud_path_diagnostic_marks_lit_layers_and_attenuates_behind_clouds() {
        let profile = |height: f32, fraction: f32| {
            let mut row = [0.0_f32; 24];
            row[0] = 95.0;
            row[1] = height;
            row[6] = fraction;
            row[11] = 1e-3;
            row[13] = fraction / 100.0;
            row[14] = 300.0;
            row[23] = 0.0;
            row
        };
        let profiles = vec![
            vec![profile(8_000.0, 0.0), profile(4_000.0, 100.0)],
            vec![profile(8_000.0, 0.0), profile(4_000.0, 100.0)],
        ];
        let (transmission, sunlit) =
            cloud_path_diagnostics(&[0.0, 25.0], &profiles, &[0.0, 0.0], &[0.0, 0.0], -2.0);
        assert!(sunlit[0][1].is_some_and(|value| value > 0.0));
        assert!(transmission[0][1].is_some_and(|value| value < 1.0));
        assert_eq!(transmission[1][1], Some(1.0));

        let unlit = cloud_path_diagnostics(
            &[0.0, 25.0],
            &profiles,
            &[0.0, 0.0],
            &[10_000.0, 10_000.0],
            -2.0,
        );
        assert_eq!(unlit.0[0][1], None);
        assert_eq!(unlit.1[0][1], None);
    }
}

const RADAR_RINGS_KM: [f64; 4] = [60.0, 140.0, 240.0, 380.0];
const RADAR_CANVAS_WEIGHTS: [f64; 4] = [0.55, 0.90, 1.00, 0.70];
const RADAR_BLOCK_WEIGHTS: [f64; 4] = [0.65, 0.35, 0.0, 0.0];
const RADAR_DIRS: [(&str, &str); 16] = [
    ("北", "N"),
    ("北东北", "NNE"),
    ("东北", "NE"),
    ("东东北", "ENE"),
    ("东", "E"),
    ("东东南", "ESE"),
    ("东南", "SE"),
    ("南东南", "SSE"),
    ("南", "S"),
    ("南西南", "SSW"),
    ("西南", "SW"),
    ("西西南", "WSW"),
    ("西", "W"),
    ("西西北", "WNW"),
    ("西北", "NW"),
    ("北西北", "NNW"),
];

pub(crate) fn azimuth_radar(
    source_path: &Path,
    source_identity: &SourceIdentity,
    point: &crate::frames::Point,
    offset_minutes: f64,
) -> Result<Value, String> {
    if !offset_minutes.is_finite() || !(-240.0..=240.0).contains(&offset_minutes) {
        return Err("azimuth radar requires finite offset_minutes within -240..240".into());
    }
    let (source, identity): (Source, _) = crate::request_file::read(source_path, 256 * 1024)?;
    if &identity != source_identity {
        return Err("azimuth radar source checksum mismatch".into());
    }
    let geometry = &source.geometry;
    let levels = &source.pressure_levels;
    let cells = geometry
        .rows
        .checked_mul(geometry.cols)
        .ok_or("grid overflow")?;
    if source.contract != CONTRACT
        || !matches!(source.model_source.as_str(), "ec" | "gfs")
        || source.hours.is_empty()
        || source.hours.len() != source.profile_bundles.len()
        || levels.is_empty()
    {
        return Err("invalid cross-section source contract for azimuth radar".into());
    }
    let zone: chrono_tz::Tz = point
        .timezone_name
        .parse()
        .map_err(|_| "unknown observer timezone")?;
    let cycle = parse_utc(&source.cycle_utc)?;
    let prepared = timeline::prepare(
        &[Point {
            lat: point.lat,
            lon: point.lon,
            elevation_m: point.elevation_m,
            timezone: zone,
        }],
        parse_date(&source.target_date)?,
        matches!(source.phenomenon, Phenomenon::Dawn),
        Some(ModelTimes {
            cycle_epoch: cycle.timestamp() as f64
                + f64::from(cycle.timestamp_subsec_micros()) / 1e6,
            hours: &source.hours,
        }),
    )
    .map_err(|e| e.to_string())?;
    let row = &prepared.rows[0];
    let index = row
        .evaluation
        .iter()
        .position(|&t| ((t - row.anchor) / 60.0 - offset_minutes).abs() <= 1e-7)
        .or_else(|| nearest_evaluation_index(&row.evaluation, row.anchor, offset_minutes))
        .ok_or("azimuth radar event has no evaluation grid")?;
    let samples = prepared
        .samples
        .as_ref()
        .ok_or("missing profile time samples")?;
    let sample = &samples[0][index * 9..index * 9 + 9];
    let solar_azimuth_deg = f64::from(sample[1]);
    let left = sample[2] as usize;
    let right = sample[3] as usize;
    let weight = sample[4];
    if right < left || right > left + 1 || right >= source.hours.len() {
        return Err("invalid azimuth radar time interpolation".into());
    }

    let mut valid_stencils: Vec<(usize, usize, Stencil)> = Vec::with_capacity(64);
    for bearing_idx in 0..16usize {
        let deg = bearing_idx as f64 * 22.5;
        for (ring_idx, &dist_km) in RADAR_RINGS_KM.iter().enumerate() {
            let (lat, lon) = crate::native::destination_point(point.lat, point.lon, deg, dist_km);
            if let Ok(stencil) = Stencil::new(
                [lat as f32, lon as f32],
                [geometry.lat0, geometry.lon0],
                geometry.spacing,
                geometry.rows,
                geometry.cols,
            ) {
                valid_stencils.push((bearing_idx, ring_idx, stencil));
            }
        }
    }

    let mut ring_metrics: [Option<(f32, f32)>; 16 * 4] = [None; 16 * 4];
    if !valid_stencils.is_empty() {
        let root = source_path
            .parent()
            .ok_or("azimuth radar source has no parent")?;
        let open = |idx: usize| -> Result<ProfileTensor, String> {
            let frame = &source.profile_bundles[idx];
            let tensor = ProfileTensor::open(
                &child(root, &frame.manifest)?,
                frame.identity.clone(),
                cells,
                levels.len(),
            )?;
            tensor.validate_axis(idx, source.hours[idx], levels)?;
            Ok(tensor)
        };
        let mut selected: Vec<_> = valid_stencils
            .iter()
            .flat_map(|(_, _, s)| Stencil::cells(s))
            .collect();
        selected.sort_unstable();
        selected.dedup();
        let first = open(left)?;
        let first_values = first.load_cells(&selected)?;
        let second = if right == left { None } else { Some(open(right)?) };
        let second_values = second.as_ref().map(|s| s.load_cells(&selected)).transpose()?;
        let frames = [
            &first_values[..],
            second_values.as_deref().unwrap_or(&first_values),
        ];
        for (bearing_idx, ring_idx, stencil) in valid_stencils {
            let remapped = stencil.remapped(|cell| selected.binary_search(&cell).unwrap());
            let mut profile = vec![[0.0; 24]; levels.len()];
            remapped.sample_with_missing(weight, profile.as_flattened_mut(), f32::NAN, |second, cell, field| {
                frames[usize::from(second)][cell * levels.len() * 24 + field]
            })?;
            let mut mid_high = 0.0_f32;
            let mut low = 0.0_f32;
            for (lvl, p) in levels.iter().zip(&profile) {
                let amount = crate::native::cloud::effective_profile(p)[0];
                if !amount.is_finite() {
                    continue;
                }
                if *lvl <= 700.0 {
                    mid_high = mid_high.max(amount);
                } else {
                    low = low.max(amount);
                }
            }
            ring_metrics[bearing_idx * 4 + ring_idx] = Some((mid_high.clamp(0.0, 1.0), low.clamp(0.0, 1.0)));
        }
    }

    Ok(compute_radar_payload(solar_azimuth_deg, &ring_metrics))
}

fn compute_radar_payload(solar_azimuth_deg: f64, samples: &[Option<(f32, f32)>; 64]) -> Value {
    let mut bearings = Vec::with_capacity(16);
    let mut best_idx = 0usize;
    let mut best_score = -1.0_f64;

    for idx in 0..16usize {
        let deg = idx as f64 * 22.5;
        let (label_zh, label_en) = RADAR_DIRS[idx];
        let mut c_sum = 0.0_f64;
        let mut c_wt = 0.0_f64;
        let mut b_sum = 0.0_f64;
        let mut b_wt = 0.0_f64;
        for ring in 0..4usize {
            if let Some((mid_high, low)) = samples[idx * 4 + ring] {
                c_sum += f64::from(mid_high) * RADAR_CANVAS_WEIGHTS[ring];
                c_wt += RADAR_CANVAS_WEIGHTS[ring];
                if RADAR_BLOCK_WEIGHTS[ring] > 0.0 {
                    b_sum += f64::from(low) * RADAR_BLOCK_WEIGHTS[ring];
                    b_wt += RADAR_BLOCK_WEIGHTS[ring];
                }
            }
        }
        let canvas = if c_wt > 0.0 { (c_sum / c_wt).clamp(0.0, 1.0) } else { 0.0 };
        let low_block = if b_wt > 0.0 { (b_sum / b_wt).clamp(0.0, 1.0) } else { 0.0 };
        let diff = (deg - solar_azimuth_deg).rem_euclid(360.0);
        let ang_diff = diff.min(360.0 - diff);
        let sector =
            0.20 + 0.80 * (0.5 * (1.0 + (std::f64::consts::PI * (ang_diff / 135.0).min(1.0)).cos()));
        let score = (canvas * (1.0 - 0.65 * low_block) * sector).clamp(0.0, 1.0);
        if score > best_score {
            best_score = score;
            best_idx = idx;
        }
        bearings.push(json!({
            "deg": deg,
            "label_zh": label_zh,
            "label_en": label_en,
            "score": (score * 1000.0).round() / 1000.0,
            "canvas": (canvas * 1000.0).round() / 1000.0,
            "low_block": (low_block * 1000.0).round() / 1000.0,
        }));
    }

    let best_deg = best_idx as f64 * 22.5;
    let (best_zh, best_en) = RADAR_DIRS[best_idx];
    let best_block = bearings[best_idx]["low_block"].as_f64().unwrap_or(0.0);
    let block_hint_zh = if best_block < 0.25 {
        "近处低云遮挡少"
    } else if best_block < 0.55 {
        "近处有中等低云"
    } else {
        "近处低云偏多需碰运气"
    };
    let block_hint_en = if best_block < 0.25 {
        "low near-field blocking"
    } else if best_block < 0.55 {
        "moderate near-field clouds"
    } else {
        "elevated near-field low clouds"
    };

    json!({
        "contract": "firesky-azimuth-radar-v1",
        "solar_azimuth_deg": (solar_azimuth_deg * 10.0).round() / 10.0,
        "best_azimuth_deg": best_deg,
        "best_direction_zh": best_zh,
        "best_direction_en": best_en,
        "best_score": (best_score.max(0.0) * 1000.0).round() / 1000.0,
        "score_semantics": "relative-cloud-canvas-index-not-glow-probability-or-path-visibility",
        "recommendation_zh": format!("云场参考方向：{best_zh}（{best_deg:.0}°），{block_hint_zh}；受光与可见性请结合评分和剖面"),
        "recommendation_en": format!("Cloud-field reference: {best_en} ({best_deg:.0}°), {block_hint_en}; consult the score and section for illumination and visibility"),
        "bearings": bearings,
    })
}
