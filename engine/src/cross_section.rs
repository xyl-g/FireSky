//! Complete theoretical pressure-profile cross-sections over verified per-hour bundles.
use crate::astronomy::Phenomenon;
use crate::native::profile_diagnostics::Stencil;
use crate::native::timeline::{self, ModelTimes, Point};
use crate::tensor_bundle::{source_identity, ProfileTensor, SourceIdentity};
use crate::time_contract::{parse_date, parse_utc};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};

const CONTRACT: &str = "rust-cross-section-source-v2";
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

fn sight_height_range(
    observer: f64,
    target: f64,
    distance: f64,
    left: f64,
    right: f64,
) -> (f64, f64) {
    let a = sight_height(observer, target, distance, left);
    let b = sight_height(observer, target, distance, right);
    let mut low = a.min(b);
    // The chord can pass below both endpoints within a wide sampled interval.
    let radius = OBSERVER_RADIUS_KM * 1000.0;
    let angle = distance / OBSERVER_RADIUS_KM;
    let slope =
        ((radius + target) * angle.cos() - (radius + observer)) / ((radius + target) * angle.sin());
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
    #[serde(default)]
    bearing_deg: Option<f64>,
}
fn default_radius() -> f64 {
    1000.0
}
fn default_step() -> f64 {
    25.0
}

#[cfg_attr(not(test), allow(dead_code))]
fn layer_bounds(profile: &[[f32; 24]], row: usize, terrain_m: f64) -> Option<(f64, f64)> {
    layer_bounds_with_families(profile, row, terrain_m, None, None)
}

fn layer_bounds_with_families(
    profile: &[[f32; 24]],
    row: usize,
    terrain_m: f64,
    levels: Option<&[f32]>,
    families: Option<&[u8]>,
) -> Option<(f64, f64)> {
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
    let mut bottom = below
        .map_or(terrain_m, |height| (height + center) * 0.5)
        .max(terrain_m);
    let mut top = above.map_or_else(
        || center + (center - bottom).max(500.0) * 0.5,
        |height| (height + center) * 0.5,
    );
    let cloud_family = profile_family_resolved(profile, row, levels, families);
    if let Some((base, ceiling)) = family_bounds(profile, cloud_family, terrain_m) {
        let mut has_cloudy_below = false;
        let mut has_cloudy_above = false;
        for (index, p) in profile.iter().enumerate() {
            if !p[1].is_finite() {
                continue;
            }
            let height = f64::from(p[1]);
            if height <= terrain_m {
                continue;
            }
            if profile_family_resolved(profile, index, levels, families) == cloud_family
                && crate::native::cloud::effective_profile(p)[0] >= MIN_PATH_CLOUD_AMOUNT
            {
                if height < center {
                    has_cloudy_below = true;
                } else if height > center {
                    has_cloudy_above = true;
                }
            }
        }
        if !has_cloudy_below {
            bottom = base;
        }
        if !has_cloudy_above {
            top = ceiling;
        }
        bottom = bottom.max(base);
        top = top.min(ceiling);
    }
    (top > bottom).then_some((bottom, top))
}

fn row_pressure(row: &[f32; 24], idx: usize, levels: Option<&[f32]>) -> f32 {
    if let Some(level) = levels
        .and_then(|l| l.get(idx).copied())
        .filter(|v| v.is_finite())
    {
        level
    } else {
        row[14]
    }
}

fn valid_bounds_pair(base: f32, top: f32) -> bool {
    base.is_finite() && top.is_finite() && top > base
}

fn mean_valid_bounds(profile: &[[f32; 24]], cloud_family: usize) -> Option<(f32, f32)> {
    let bf = 17 + cloud_family * 2;
    let tf = bf + 1;
    let mut b_sum = 0.0_f64;
    let mut t_sum = 0.0_f64;
    let mut count = 0usize;
    for row in profile {
        let base = row[bf];
        let top = row[tf];
        if valid_bounds_pair(base, top) {
            b_sum += f64::from(base);
            t_sum += f64::from(top);
            count += 1;
        }
    }
    (count > 0).then(|| ((b_sum / count as f64) as f32, (t_sum / count as f64) as f32))
}

fn height_within_bounds(height: f32, base: f32, top: f32) -> bool {
    height.is_finite()
        && valid_bounds_pair(base, top)
        && height >= base - 1.0
        && height <= top + 1.0
}

fn family_bounds_low_override(row: &[f32; 24]) -> bool {
    let height = row[1];
    let in_high = height_within_bounds(height, row[17], row[18]);
    let in_mid = height_within_bounds(height, row[19], row[20]);
    let in_low = height_within_bounds(height, row[21], row[22]);
    in_low && !in_mid && !in_high
}

#[cfg_attr(not(test), allow(dead_code))]
fn profile_family(profile: &[[f32; 24]], row: usize) -> usize {
    profile_family_resolved(profile, row, None, None)
}

fn profile_family_resolved(
    profile: &[[f32; 24]],
    row: usize,
    levels: Option<&[f32]>,
    families: Option<&[u8]>,
) -> usize {
    if let Some(code) = families
        .and_then(|f| f.get(row).copied())
        .filter(|&c| c <= 2)
    {
        return usize::from(code);
    }
    let pressure = row_pressure(&profile[row], row, levels);
    if (pressure - 400.0).abs() < 0.5 {
        let amount = |p: &[f32; 24]| crate::native::cloud::effective_profile(p)[0];
        let max_where = |condition: &dyn Fn(f32) -> bool| {
            profile
                .iter()
                .enumerate()
                .filter(|(idx, p)| condition(row_pressure(p, *idx, levels)))
                .map(|(_, p)| amount(p))
                .fold(0.0_f32, f32::max)
        };
        let upper = max_where(&|p| p <= 300.5);
        let middle = max_where(&|p| p > 400.5 && p <= 700.5);
        let boundary = max_where(&|p| (p - 400.0).abs() < 0.5);
        let has_250 = profile
            .iter()
            .enumerate()
            .any(|(idx, p)| (row_pressure(p, idx, levels) - 250.0).abs() < 0.5);
        let has_300 = profile
            .iter()
            .enumerate()
            .any(|(idx, p)| (row_pressure(p, idx, levels) - 300.0).abs() < 0.5);
        let pair = if has_250 && has_300 {
            profile
                .iter()
                .enumerate()
                .filter(|(idx, p)| {
                    let level = row_pressure(p, *idx, levels);
                    (level - 250.0).abs() < 0.5 || (level - 300.0).abs() < 0.5
                })
                .map(|(_, p)| amount(p))
                .fold(1.0_f32, f32::min)
        } else {
            0.0
        };
        return usize::from(
            upper >= 0.30
                && middle >= 0.15
                && !(boundary >= 0.60 && (middle < 0.40 || pair >= 0.80)),
        );
    }
    if family_bounds_low_override(&profile[row]) {
        2
    } else {
        family(pressure)
    }
}

fn family_bounds(profile: &[[f32; 24]], cloud_family: usize, terrain_m: f64) -> Option<(f64, f64)> {
    let (base, top) = mean_valid_bounds(profile, cloud_family)?;
    let base = f64::from(base).max(terrain_m);
    let top = f64::from(top);
    (top > base).then_some((base, top))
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

type CloudPathMatrices = (Vec<Vec<Option<f32>>>, Vec<Vec<Option<f32>>>);

/// Estimate cloud extinction from each theoretically sunlit model layer toward
/// the sun using only the sampled vertical profiles in this cross-section.
#[cfg_attr(not(test), allow(dead_code))]
fn cloud_path_diagnostics(
    distances: &[f32],
    profiles: &[Vec<[f32; 24]>],
    terrain: &[f64],
    required_height: &[f32],
    solar_elevation_deg: f64,
) -> CloudPathMatrices {
    cloud_path_diagnostics_with_families(
        distances,
        profiles,
        None,
        None,
        terrain,
        required_height,
        solar_elevation_deg,
    )
}

fn cloud_path_diagnostics_with_families(
    distances: &[f32],
    profiles: &[Vec<[f32; 24]>],
    levels: Option<&[f32]>,
    families: Option<&[Vec<u8>]>,
    terrain: &[f64],
    required_height: &[f32],
    solar_elevation_deg: f64,
) -> CloudPathMatrices {
    cloud_path_diagnostics_model(
        distances,
        profiles,
        levels,
        families,
        terrain,
        required_height,
        solar_elevation_deg,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn cloud_path_diagnostics_model(
    distances: &[f32],
    profiles: &[Vec<[f32; 24]>],
    levels: Option<&[f32]>,
    families: Option<&[Vec<u8>]>,
    terrain: &[f64],
    required_height: &[f32],
    solar_elevation_deg: f64,
    markov: bool,
) -> CloudPathMatrices {
    let level_count = profiles.first().map_or(0, Vec::len);
    let mut transmissions = vec![vec![None; level_count]; profiles.len()];
    let mut sunlit_fractions = vec![vec![None; level_count]; profiles.len()];
    if profiles.len() != distances.len()
        || profiles.len() != terrain.len()
        || profiles.len() != required_height.len()
        || families.is_some_and(|f| {
            f.len() != profiles.len() || f.iter().any(|col| col.len() != level_count)
        })
        || level_count == 0
        || profiles.iter().any(|profile| profile.len() != level_count)
    {
        return (transmissions, sunlit_fractions);
    }

    let bounds: Vec<Vec<_>> = profiles
        .iter()
        .zip(terrain)
        .enumerate()
        .map(|(idx, (profile, &ground))| {
            let col_families = families.map(|f| f[idx].as_slice());
            (0..level_count)
                .map(|row| layer_bounds_with_families(profile, row, ground, levels, col_families))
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
            let mut path = crate::probe::overlap::TwoStateMarkov::clear_start();
            let mut previous_cloud = None;
            let mut previous_extinction: Option<f64> = None;
            let mut previous_height = target_height;

            for blocker in target + 1..profiles.len() {
                let path_height = crate::native::solar_ray_height(
                    f64::from(distances[target]),
                    target_height,
                    f64::from(distances[blocker]),
                    solar_elevation_deg,
                );
                if terrain[blocker].is_finite() && path_height <= terrain[blocker] {
                    optical_depth = 7.0;
                    break;
                }
                let mut transmission = 1.0_f32;
                let mut geom_transmission = 1.0_f32;
                let mut extinction = 0.0_f64;
                let mut temperature = crate::probe::overlap::isa_temperature_c(path_height);
                let mut max_blocker_weight = 0.0_f32;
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
                    let geom_blocking = (blocker_amount * intersection).clamp(0.0, 1.0);
                    let blocking = (geom_blocking * blocker_opacity).clamp(0.0, 1.0);
                    transmission *= 1.0 - blocking;
                    geom_transmission *= 1.0 - geom_blocking;
                    if markov && geom_blocking > 0.0 {
                        let profile = &profiles[blocker][blocker_row];
                        let row_temp = if profile[2].is_finite() {
                            Some(f64::from(profile[2]) - 273.15)
                        } else {
                            None
                        };
                        if geom_blocking >= max_blocker_weight {
                            max_blocker_weight = geom_blocking;
                            if let Some(t) = row_temp {
                                temperature = t;
                            }
                        }
                        let row_t_c = row_temp.unwrap_or(temperature);
                        let physical = levels.and_then(|p| {
                            crate::native::cloud::physical_optical_depth(
                                p[blocker_row],
                                profile[2],
                                profile[6],
                                profile[11],
                                profile[12],
                                1000.0,
                            )
                        });
                        let k = physical
                            .filter(|&v| v.is_finite() && v > 0.0)
                            .map(f64::from)
                            .unwrap_or_else(|| {
                                crate::probe::overlap::cloud_extinction_per_km(
                                    &crate::probe::overlap::DEFAULT_CLOUD_PHASE_POINTS,
                                    row_t_c,
                                )
                            });
                        extinction = extinction.max(k);
                    }
                }
                let blocking = (1.0 - transmission).clamp(0.0, 1.0);
                let geom_cloud = (1.0 - geom_transmission).clamp(0.0, 1.0);
                let step_km = sample_bin_width_km(distances, blocker, distances[target]);
                if markov {
                    let (lh, lv) = crate::probe::overlap::cloud_overlap_at(
                        &crate::probe::overlap::DEFAULT_CLOUD_OVERLAP_POINTS,
                        temperature,
                    );
                    let prev_c = previous_cloud.unwrap_or(f64::from(geom_cloud));
                    let cur_c = f64::from(geom_cloud);
                    let step_ext = match (prev_c > 0.0, cur_c > 0.0, previous_extinction) {
                        (true, true, Some(pe)) => 0.5 * (pe + extinction),
                        (true, false, Some(pe)) => pe,
                        (_, true, _) => extinction,
                        _ => 0.0,
                    };
                    path.step_uniform_subdivided(
                        prev_c,
                        cur_c,
                        f64::from(step_km),
                        (path_height - previous_height) / 1000.0,
                        lh,
                        lv,
                        1.0,
                        step_ext,
                    );
                    optical_depth = path.effective_tau() as f32;
                    previous_cloud = Some(cur_c);
                    previous_extinction = Some(extinction);
                    previous_height = path_height;
                } else {
                    optical_depth +=
                        crate::native::cloud_optical_depth_increment(blocking, step_km);
                }
                peak_blocking = peak_blocking.max(blocking);
                if optical_depth >= 7.0 {
                    optical_depth = 7.0;
                    break;
                }
            }
            transmissions[target][row] = Some(if optical_depth >= 7.0 {
                0.0
            } else {
                if markov {
                    (-optical_depth).exp()
                } else {
                    crate::native::cloud_transmission_from_path(optical_depth, peak_blocking)
                }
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
    if level <= 400.0 {
        0
    } else if level <= 700.0 {
        1
    } else {
        2
    }
}

fn profile_wind(profile: &[[f32; 24]], families: &[u8], cloud_family: usize) -> [f32; 2] {
    let mut cloud = [0.0; 3];
    let mut fallback = [0.0; 3];
    for (row, &fam) in profile.iter().zip(families) {
        if usize::from(fam) != cloud_family || !row[4].is_finite() || !row[5].is_finite() {
            continue;
        }
        let amount = crate::native::cloud::effective_profile(row)[0];
        let weight = if amount.is_finite() {
            amount.max(0.0)
        } else {
            0.0
        };
        let rh = if row[0].is_finite() {
            (row[0] / 100.).clamp(0., 1.)
        } else {
            0.0
        };
        let fallback_weight = amount.max(rh).max(1e-6);
        for (sum, w) in [(&mut cloud, weight), (&mut fallback, fallback_weight)] {
            sum[0] += row[4] * w;
            sum[1] += row[5] * w;
            sum[2] += w;
        }
    }
    let sum = if cloud[2] > 0. { cloud } else { fallback };
    if sum[2] > 0. {
        [sum[0] / sum[2], sum[1] / sum[2]]
    } else {
        [0.; 2]
    }
}

fn displaced_point_at_cos_lat(
    point: [f32; 2],
    cos_lat_deg: f32,
    wind: [f32; 2],
    seconds: f32,
) -> [f32; 2] {
    let lat = (point[0] + (wind[1] * seconds / (RADIUS_KM as f32 * 1000.)).to_degrees())
        .clamp(-89.9, 89.9);
    let raw_lon = point[1]
        + (wind[0] * seconds
            / (RADIUS_KM as f32 * 1000. * cos_lat_deg.to_radians().cos().abs().max(0.2)))
        .to_degrees();
    let lon = (raw_lon + 180.0).rem_euclid(360.0) - 180.0;
    [lat, lon]
}

fn displaced_stencil_at_cos_lat(
    geometry: &Geometry,
    point: [f32; 2],
    cos_lat_deg: f32,
    wind: [f32; 2],
    seconds: f32,
) -> Result<Stencil, String> {
    let displaced = displaced_point_at_cos_lat(point, cos_lat_deg, wind, seconds);
    Stencil::new_bounded(
        displaced,
        [geometry.lat0, geometry.lon0],
        geometry.spacing,
        geometry.rows,
        geometry.cols,
    )
}

#[cfg_attr(not(test), allow(dead_code))]
fn displaced_stencil(
    geometry: &Geometry,
    point: [f32; 2],
    wind: [f32; 2],
    seconds: f32,
) -> Result<Stencil, String> {
    displaced_stencil_at_cos_lat(geometry, point, point[0], wind, seconds)
}

fn sample_family_column(
    stencil: &Stencil,
    level_count: usize,
    profiles_flat: &[f32],
    families_flat: &[u8],
) -> Vec<u8> {
    let mut out = vec![0u8; level_count];
    stencil
        .sample_family_column(
            0.0,
            level_count,
            &mut out,
            |_, cell, level_idx| {
                let start = (cell * level_count + level_idx) * 24;
                profiles_flat[start..start + 24]
                    .try_into()
                    .expect("profile row slice length")
            },
            |_, cell, level_idx| families_flat[cell * level_count + level_idx],
        )
        .expect("valid zero time weight");
    out
}

fn sample_profile_column(
    stencil: &Stencil,
    level_count: usize,
    values_flat: &[f32],
) -> Result<Vec<[f32; 24]>, String> {
    let mut profile = vec![[f32::NAN; 24]; level_count];
    stencil.sample_with_missing(
        0.,
        profile.as_flattened_mut(),
        f32::NAN,
        |_, cell, field| values_flat[cell * level_count * 24 + field],
    )?;
    for (level_idx, row) in profile.iter_mut().enumerate() {
        for cloud_family in 0..3 {
            let bf = 17 + cloud_family * 2;
            let tf = bf + 1;
            let mut b_sum = 0.0_f32;
            let mut t_sum = 0.0_f32;
            let mut w_sum = 0.0_f32;
            let mut any_finite = false;
            for (&cell, &w) in stencil.cells().iter().zip(&stencil.weights()) {
                if !w.is_finite() || w <= 0.0 {
                    continue;
                }
                let offset = (cell * level_count + level_idx) * 24;
                let b = values_flat[offset + bf];
                let t = values_flat[offset + tf];
                if b.is_finite() && t.is_finite() {
                    any_finite = true;
                    if valid_bounds_pair(b, t) {
                        b_sum += b * w;
                        t_sum += t * w;
                        w_sum += w;
                    }
                }
            }
            if w_sum > 0.0 {
                row[bf] = b_sum / w_sum;
                row[tf] = t_sum / w_sum;
            } else if any_finite {
                row[bf] = 0.0;
                row[tf] = 0.0;
            } else {
                row[bf] = f32::NAN;
                row[tf] = f32::NAN;
            }
        }
    }
    Ok(profile)
}

fn blend_bounds_pair(a_base: f32, a_top: f32, b_base: f32, b_top: f32, weight: f32) -> (f32, f32) {
    if weight <= 0.0 {
        return (a_base, a_top);
    }
    if weight >= 1.0 {
        return (b_base, b_top);
    }
    let a_valid = valid_bounds_pair(a_base, a_top);
    let b_valid = valid_bounds_pair(b_base, b_top);
    match (a_valid, b_valid) {
        (true, true) => (
            a_base + (b_base - a_base) * weight,
            a_top + (b_top - a_top) * weight,
        ),
        (true, false) => (a_base, a_top),
        (false, true) => (b_base, b_top),
        (false, false) => (
            blend_profile_value(a_base, b_base, weight),
            blend_profile_value(a_top, b_top, weight),
        ),
    }
}

fn blend_profile_families(
    left_profile: &[[f32; 24]],
    left_families: &[u8],
    right_profile: &[[f32; 24]],
    right_families: &[u8],
    weight: f32,
) -> Vec<u8> {
    if weight <= 0.0 {
        return left_families.to_vec();
    }
    if weight >= 1.0 {
        return right_families.to_vec();
    }
    let explicit_amount = |row: &[f32; 24]| -> f32 {
        let above_terrain = row[1].is_finite() && row[23].is_finite() && row[1] > row[23] + 25.0;
        if !above_terrain {
            return 0.0;
        }
        let optics = crate::native::cloud::effective_profile(row);
        if optics[4] > 0.0 && optics[0].is_finite() && optics[0] > 0.0 {
            optics[0]
        } else {
            0.0
        }
    };
    left_profile
        .iter()
        .zip(left_families)
        .zip(right_profile.iter().zip(right_families))
        .map(|((lp, &lf), (rp, &rf))| {
            let lw = (1.0 - weight) * explicit_amount(lp);
            let rw = weight * explicit_amount(rp);
            if lw > 0.0 || rw > 0.0 {
                if rw > lw || (rw == lw && rf > lf) {
                    rf
                } else {
                    lf
                }
            } else if weight < 0.5 {
                lf
            } else if weight > 0.5 {
                rf
            } else {
                lf.max(rf)
            }
        })
        .collect()
}

fn sample_profiles(
    tensor: &ProfileTensor,
    stencils: &[Stencil],
    levels: usize,
) -> Result<(Vec<Vec<[f32; 24]>>, Vec<Vec<u8>>), String> {
    let mut selected: Vec<_> = stencils.iter().flat_map(Stencil::cells).collect();
    selected.sort_unstable();
    selected.dedup();
    let values = tensor.load_cells(&selected)?;
    let family_values = tensor.load_family_cells(&selected)?;
    let mut sampled_profiles = Vec::with_capacity(stencils.len());
    let mut sampled_families = Vec::with_capacity(stencils.len());
    for stencil in stencils {
        let stencil = stencil.remapped(|cell| selected.binary_search(&cell).unwrap());
        let profile = sample_profile_column(&stencil, levels, &values)?;
        let families = sample_family_column(&stencil, levels, &values, &family_values);
        sampled_profiles.push(profile);
        sampled_families.push(families);
    }
    Ok((sampled_profiles, sampled_families))
}

fn advected_profiles(
    tensor: &ProfileTensor,
    geometry: &Geometry,
    points: &[[f32; 2]],
    levels: &[f32],
    stationary: Vec<Vec<[f32; 24]>>,
    stationary_families: Vec<Vec<u8>>,
    seconds: f32,
) -> Result<(Vec<Vec<[f32; 24]>>, Vec<Vec<u8>>), String> {
    if seconds == 0.0 {
        return Ok((stationary, stationary_families));
    }
    let mut midpoints = Vec::with_capacity(points.len() * 3);
    let mut half_lats = Vec::with_capacity(points.len() * 3);
    for ((point, profile), families) in points.iter().zip(&stationary).zip(&stationary_families) {
        for cloud_family in 0..3 {
            let wind = profile_wind(profile, families, cloud_family);
            let mid = displaced_point_at_cos_lat(*point, point[0], wind, seconds * 0.5);
            half_lats.push(mid[0]);
            midpoints.push(Stencil::new_bounded(
                mid,
                [geometry.lat0, geometry.lon0],
                geometry.spacing,
                geometry.rows,
                geometry.cols,
            )?);
        }
    }
    let (midpoint_profiles, midpoint_families) = sample_profiles(tensor, &midpoints, levels.len())?;
    let mut departures = Vec::with_capacity(midpoints.len());
    for (i, point) in points.iter().enumerate() {
        for cloud_family in 0..3 {
            let slot = i * 3 + cloud_family;
            departures.push(displaced_stencil_at_cos_lat(
                geometry,
                *point,
                half_lats[slot],
                profile_wind(
                    &midpoint_profiles[slot],
                    &midpoint_families[slot],
                    cloud_family,
                ),
                seconds,
            )?);
        }
    }
    let (sampled, sampled_families) = sample_profiles(tensor, &departures, levels.len())?;
    let mut out_profiles = Vec::with_capacity(stationary.len());
    let mut out_families = Vec::with_capacity(stationary.len());
    for (i, (mut profile, local_families)) in
        stationary.into_iter().zip(stationary_families).enumerate()
    {
        let mut families_row = vec![0u8; levels.len()];
        for (j, _) in levels.iter().enumerate() {
            let local_fam = usize::from(local_families[j]).min(2);
            let terrain = profile[j][23];
            let explicit_above_amount = |row: &[f32; 24]| -> Option<f32> {
                if !row[1].is_finite() || (terrain.is_finite() && row[1] <= terrain + 25.0) {
                    return None;
                }
                let optics = crate::native::cloud::effective_profile(row);
                (optics[4] > 0.0 && optics[0].is_finite()).then_some(optics[0])
            };
            let local_matches = usize::from(sampled_families[i * 3 + local_fam][j]) == local_fam;
            let mut chosen_stream = local_fam;
            let mut chosen_matches = local_matches;
            let mut chosen_amount = if local_matches {
                explicit_above_amount(&sampled[i * 3 + local_fam][j])
            } else {
                None
            };
            for stream in 0..3 {
                if stream == local_fam || usize::from(sampled_families[i * 3 + stream][j]) != stream
                {
                    continue;
                }
                let cand = explicit_above_amount(&sampled[i * 3 + stream][j]);
                if chosen_matches {
                    let Some(amount) = cand.filter(|&a| a > 0.0) else {
                        continue;
                    };
                    if chosen_amount.is_none_or(|prev| {
                        amount > prev
                            || (amount == prev
                                && chosen_stream != local_fam
                                && stream > chosen_stream)
                    }) {
                        chosen_stream = stream;
                        chosen_amount = Some(amount);
                    }
                } else if cand.is_some() {
                    chosen_stream = stream;
                    chosen_matches = true;
                    chosen_amount = cand;
                }
            }
            profile[j] = sampled[i * 3 + chosen_stream][j];
            profile[j][23] = terrain;
            if chosen_matches {
                families_row[j] = sampled_families[i * 3 + chosen_stream][j];
            } else {
                // No family owns a cloud at this level along its departure.
                // Keep the meteorology, but reject every foreign cloud channel.
                for field in [6, 11, 12, 13] {
                    profile[j][field] = 0.0;
                }
                families_row[j] = local_families[j];
            }
            for cloud_family in 0..3 {
                profile[j][[7, 15, 16][cloud_family]] =
                    mean(&sampled[i * 3 + cloud_family], [7, 15, 16][cloud_family]) as f32;
                let (base, top) = mean_valid_bounds(&sampled[i * 3 + cloud_family], cloud_family)
                    .unwrap_or_else(|| {
                        (
                            mean(&sampled[i * 3 + cloud_family], 17 + cloud_family * 2) as f32,
                            mean(&sampled[i * 3 + cloud_family], 18 + cloud_family * 2) as f32,
                        )
                    });
                profile[j][17 + cloud_family * 2] = base;
                profile[j][18 + cloud_family * 2] = top;
            }
        }
        out_profiles.push(profile);
        out_families.push(families_row);
    }
    Ok((out_profiles, out_families))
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
        bearing_deg: None,
    })
}

pub fn execute(params: Params) -> Result<Value, String> {
    if !params.offset_minutes.is_finite()
        || params
            .bearing_deg
            .is_some_and(|v| !v.is_finite() || !(0.0..360.0).contains(&v))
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
    Stencil::new_bounded(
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
            params.bearing_deg.unwrap_or(f64::from(sample[1])),
            f64::from(distance),
        );
        coordinates.push([lat as f32, lon as f32]);
        stencils.push(Stencil::new_bounded(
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
    let first = (weight < 1.0).then(|| open(left)).transpose()?;
    let second = (right != left && weight > 0.0)
        .then(|| open(right))
        .transpose()?;
    let origin_stencil = stencils[0];
    let mut origin_cells = origin_stencil.cells().to_vec();
    origin_cells.sort_unstable();
    origin_cells.dedup();
    let left_sounding = first
        .as_ref()
        .map(|tensor| tensor.sounding_cells(&origin_cells))
        .transpose()?
        .flatten();
    let right_sounding = second
        .as_ref()
        .map(|tensor| tensor.sounding_cells(&origin_cells))
        .transpose()?
        .flatten();
    let first_values = first
        .as_ref()
        .map(|tensor| tensor.load_cells(&selected))
        .transpose()?;
    let second_values = second
        .as_ref()
        .map(|tensor| tensor.load_cells(&selected))
        .transpose()?;
    let first_families = first
        .as_ref()
        .map(|tensor| tensor.load_family_cells(&selected))
        .transpose()?;
    let second_families = second
        .as_ref()
        .map(|tensor| tensor.load_family_cells(&selected))
        .transpose()?;
    let left_values = first_values
        .as_deref()
        .or(second_values.as_deref())
        .ok_or("cross-section has no selected profile frame")?;
    let right_values = second_values
        .as_deref()
        .or(first_values.as_deref())
        .ok_or("cross-section has no selected profile frame")?;
    let left_family_values = first_families
        .as_deref()
        .or(second_families.as_deref())
        .ok_or("cross-section has no selected profile family frame")?;
    let right_family_values = second_families
        .as_deref()
        .or(first_families.as_deref())
        .ok_or("cross-section has no selected profile family frame")?;
    let frames = [left_values, right_values];
    let family_frames = [left_family_values, right_family_values];
    let sides: &[usize] = if weight <= 0.0 {
        &[0]
    } else if weight >= 1.0 {
        &[1]
    } else {
        &[0, 1]
    };
    let mut side_profiles: [Option<Vec<Vec<[f32; 24]>>>; 2] = [None, None];
    let mut side_families: [Option<Vec<Vec<u8>>>; 2] = [None, None];
    for &side in sides {
        let tensor = if side == 0 {
            first.as_ref().ok_or("missing left profile frame")?
        } else {
            second.as_ref().ok_or("missing right profile frame")?
        };
        let frame_values = frames[side];
        let frame_families = family_frames[side];
        let mut stationary = Vec::with_capacity(stencils.len());
        let mut stationary_families = Vec::with_capacity(stencils.len());
        for stencil in &stencils {
            let stencil = stencil.remapped(|cell| selected.binary_search(&cell).unwrap());
            let profile = sample_profile_column(&stencil, levels.len(), frame_values)?;
            let fam_col =
                sample_family_column(&stencil, levels.len(), frame_values, frame_families);
            stationary.push(profile);
            stationary_families.push(fam_col);
        }
        let seconds = if side == 0 {
            -sample[7].max(0.)
        } else {
            sample[8].max(0.)
        };
        let (advected, advected_families) = advected_profiles(
            tensor,
            geometry,
            &coordinates,
            levels,
            stationary,
            stationary_families,
            seconds,
        )?;
        side_profiles[side] = Some(advected);
        side_families[side] = Some(advected_families);
    }
    let mut values = Vec::with_capacity(count);
    let mut blended_families = Vec::with_capacity(count);
    let mut terrain = Vec::with_capacity(count);
    for (index, stencil) in stencils.into_iter().enumerate() {
        let stencil = stencil.remapped(|cell| selected.binary_search(&cell).unwrap());
        let mut profile = vec![[0.0; 24]; levels.len()];
        stencil.sample_with_missing(
            weight,
            profile.as_flattened_mut(),
            f32::NAN,
            |second, cell, field| frames[usize::from(second)][cell * levels.len() * 24 + field],
        )?;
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
            for field in 0..17 {
                let a = side_profiles[0]
                    .as_ref()
                    .map_or(f32::NAN, |profiles| profiles[index][level][field]);
                let b = side_profiles[1]
                    .as_ref()
                    .map_or(f32::NAN, |profiles| profiles[index][level][field]);
                row[field] = blend_profile_value(a, b, weight);
            }
            for cloud_family in 0..3 {
                let bf = 17 + cloud_family * 2;
                let tf = bf + 1;
                let (a_base, a_top) = side_profiles[0]
                    .as_ref()
                    .map_or((f32::NAN, f32::NAN), |profiles| {
                        (profiles[index][level][bf], profiles[index][level][tf])
                    });
                let (b_base, b_top) = side_profiles[1]
                    .as_ref()
                    .map_or((f32::NAN, f32::NAN), |profiles| {
                        (profiles[index][level][bf], profiles[index][level][tf])
                    });
                let (base, top) = blend_bounds_pair(a_base, a_top, b_base, b_top, weight);
                row[bf] = base;
                row[tf] = top;
            }
        }
        let col_families = match (&side_profiles, &side_families) {
            ([Some(lp), Some(rp)], [Some(lf), Some(rf)]) => {
                blend_profile_families(&lp[index], &lf[index], &rp[index], &rf[index], weight)
            }
            ([Some(_), None], [Some(lf), None]) => lf[index].clone(),
            ([None, Some(_)], [None, Some(rf)]) => rf[index].clone(),
            _ => return Err("missing cross-section profile family state".into()),
        };
        values.push(profile);
        blended_families.push(col_families);
    }
    let mut result = assemble_with_families(
        &source,
        point,
        params.max_distance_km,
        &distances,
        &terrain,
        &values,
        Some(&blended_families),
        f64::from(sample[0]),
        f64::from(sample[1]),
        ((row.evaluation[index] - row.anchor) / 60.0).round_ties_even() as i32,
        crate::astronomy::local_iso(
            crate::assessment::from_epoch(row.evaluation[index])?,
            point.timezone,
        )?,
        params.bearing_deg,
    );
    result["origin_sounding"] = crate::sounding::origin_json(
        &values[0],
        levels,
        point.elevation_m,
        &origin_stencil,
        &origin_cells,
        left_sounding.as_ref(),
        right_sounding.as_ref(),
        weight,
    );
    if let Some(first) = first {
        first.revalidate()?;
    }
    if let Some(second) = second {
        second.revalidate()?;
    }
    if source_identity(&params.source_path)? != identity {
        return Err("cross-section source changed during execution".into());
    }
    Ok(result)
}

fn blend_profile_value(left: f32, right: f32, weight: f32) -> f32 {
    if weight <= 0.0 {
        left
    } else if weight >= 1.0 {
        right
    } else if left.is_finite() && right.is_finite() {
        left + (right - left) * weight
    } else if left.is_finite() {
        left
    } else {
        right
    }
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
    if profile.len() <= 32 {
        let mut buf = [0.0_f32; 32];
        let mut len = 0;
        for p in profile {
            let v = p[field];
            if v.is_finite() {
                buf[len] = v;
                len += 1;
            }
        }
        return f64::from(numpy_sum(&buf[..len]) / len as f32);
    }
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
    let (index, distance) = evaluation
        .iter()
        .enumerate()
        .map(|(index, &time)| (index, (time - target).abs()))
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    // A report anchor may differ from the timeline anchor by seconds, and
    // callers may round its offset. Do not turn a request outside the event
    // window into a forecast for the first or last available step.
    (distance <= 150.0).then_some(index)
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
#[cfg_attr(not(test), allow(dead_code))]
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
    assemble_with_families(
        source, observer, radius, distances, terrain, profiles, None, solar, azimuth, offset,
        valid_time, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn assemble_with_families(
    source: &Source,
    observer: Point,
    radius: f64,
    distances: &[f32],
    terrain: &[f64],
    profiles: &[Vec<[f32; 24]>],
    families_by_distance: Option<&[Vec<u8>]>,
    solar: f64,
    azimuth: f64,
    offset: i32,
    valid_time: String,
    custom_bearing: Option<f64>,
) -> Value {
    let bearing = custom_bearing.unwrap_or(azimuth);
    let sector_delta_deg = crate::native::angular_difference(bearing, azimuth);
    let levels = &source.pressure_levels;
    let shadow: Vec<f32> = distances
        .iter()
        .map(|&distance| {
            crate::native::required_illumination_height_m(
                f64::from(distance),
                solar,
                sector_delta_deg,
            ) as f32
        })
        .collect();
    let (path_transmission, sunlit_fraction) = cloud_path_diagnostics_with_families(
        distances,
        profiles,
        Some(levels),
        families_by_distance,
        terrain,
        &shadow,
        solar,
    );
    let (markov_transmission, _) = cloud_path_diagnostics_model(
        distances,
        profiles,
        Some(levels),
        families_by_distance,
        terrain,
        &shadow,
        solar,
        true,
    );
    let differences: Vec<_> = path_transmission
        .iter()
        .flatten()
        .zip(markov_transmission.iter().flatten())
        .filter_map(|(a, b)| Some((a.as_ref()? - b.as_ref()?).abs()))
        .collect();
    let mean_diff = if differences.is_empty() {
        0.0
    } else {
        differences.iter().sum::<f32>() / differences.len() as f32
    };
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
        let col_families = families_by_distance.map(|f| f[distance_index].as_slice());
        let families: Vec<u8> = (0..levels.len())
            .map(|row_idx| {
                profile_family_resolved(profile, row_idx, Some(levels), col_families) as u8 + 1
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
            let (base, top) = if let Some((aggregate_base, aggregate_top)) =
                family_bounds(profile, (base_field - 17) / 2, terrain[distance_index])
            {
                (aggregate_base, aggregate_top)
            } else {
                // A lone cloudy pressure level still represents a layer. Use
                // its pressure-cell edges instead of collapsing base and top
                // to the same height (which also hides it in native UIs).
                cloudy
                    .iter()
                    .filter_map(|&i| {
                        layer_bounds_with_families(
                            profile,
                            i,
                            terrain[distance_index],
                            Some(levels),
                            col_families,
                        )
                    })
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (b, t)| {
                        (lo.min(b), hi.max(t))
                    })
            };
            if !base.is_finite() || !top.is_finite() || top <= base {
                continue;
            }
            let coverage = cloudy
                .iter()
                .map(|&i| {
                    let optics = crate::native::cloud::effective_profile(&profile[i]);
                    (optics[0] * optics[2]).clamp(0.0, 1.0)
                })
                .fold(0.0_f32, f32::max);
            decks[distance_index].push(ObserverCloudDeck {
                family: code,
                base_m: base,
                top_m: top,
                coverage,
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
            distances,
            &decks,
            observer.elevation_m,
            column,
            family,
            visible_height,
        );
        target["observer_cloud_transmission"] = rounded(f64::from(transmission), 4);
        target["cloud_effective_coverage"] = rounded(
            f64::from(
                decks[column]
                    .iter()
                    .find(|deck| deck.family == family)
                    .unwrap()
                    .coverage,
            ),
            4,
        );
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
    let matrix_prec = |field: usize, offset: f32, places: i32| -> Vec<Vec<Value>> {
        profiles
            .iter()
            .map(|p| {
                p.iter()
                    .map(|p| rounded(f64::from(p[field] + offset), places))
                    .collect()
            })
            .collect()
    };
    let matrix = |field: usize, offset: f32| -> Vec<Vec<Value>> { matrix_prec(field, offset, 4) };
    // Reuse the exact family coverage used by the return-path diagnostic.
    let effective_coverage: Vec<Vec<Value>> = family_rows
        .iter()
        .enumerate()
        .map(|(column, families)| {
            families
                .iter()
                .enumerate()
                .map(|(row, &family)| {
                    if base_rows[column][row].is_null() {
                        Value::Null
                    } else {
                        decks[column]
                            .iter()
                            .find(|deck| deck.family == family)
                            .map(|deck| rounded(f64::from(deck.coverage), 4))
                            .unwrap_or(Value::Null)
                    }
                })
                .collect()
        })
        .collect();
    json!({
        "model_source":source.model_source,"terrain_source":source.terrain_source,
        "observer":{"lat":observer.lat,"lon":observer.lon,"elevation_asl_m":observer.elevation_m},
        "offset_minutes":offset,"valid_time_local":valid_time,"solar_elevation_deg":solar,
        "solar_azimuth_deg":azimuth,"bearing_deg":bearing,"bearing_source":if custom_bearing.is_some() { "custom" } else { "solar-azimuth" },"spatial_sampling":"bilinear-regular-grid","analysis_radius_km":radius,
        "distances_km":distances.iter().map(|&d| f64::from(d)).collect::<Vec<_>>(),
        "terrain_elevation_asl_m":terrain.iter().map(|&v| rounded(v,2)).collect::<Vec<_>>(),
        "pressure_levels_hpa":levels.iter().map(|&v| v as i32).collect::<Vec<_>>(),
        "required_illumination_base_asl_m":shadow.iter().map(|&h| f64::from(h)).collect::<Vec<_>>(),
        "required_illumination_base_agl_m":shadow.iter().zip(terrain).map(|(&h,&t)| rounded(f64::from(h)-t,2)).collect::<Vec<_>>(),
        "cloud_path_diagnostic":{"method":"sampled-profile-beer-lambert-v1","solar_direction":if sector_delta_deg <= 1e-6 { "increasing-distance" } else { "off-solar-bearing" },"radius_limit_km":radius,"peak_blocking_weight":0.72,
            "er_markov":{"method":"two-state-1km-substeps-physical-or-temperature-extinction","mean_abs_diff":mean_diff}},
        "observer_cloud_diagnostic":{"method":"sampled-family-envelope-max-coverage-v1","scope":"cross-section-only-not-angular-coverage","effective_earth_radius_km":OBSERVER_RADIUS_KM,
            "effective_earth_radius_km_isa_at_observer":crate::probe::overlap::effective_earth_radius_m(observer.elevation_m)/1000.0,"includes_observer_column":true},
        "theoretical_targets":targets,
        "fields":{
            "geopotential_height_asl_m":matrix(1,0.0),"temperature_c":matrix(2,-273.15),
            "rh_percent":matrix(0,0.0),"cloud_fraction_percent":matrix(6,0.0),"cloud_presence":matrix(13,0.0),
            "cloud_amount":amounts,"cloud_liquid_kg_kg":matrix_prec(11,0.0,8),"cloud_ice_kg_kg":matrix_prec(12,0.0,8),
            "omega_pa_s":matrix(3,0.0),"u_wind_ms":matrix(4,0.0),"v_wind_ms":matrix(5,0.0),
            "cloud_layer_status":status_rows,"pressure_family_code":family_rows,
            "cloud_layer_base_asl_m":base_rows,"cloud_layer_top_asl_m":top_rows,
            "observer_cloud_transmission":observer_transmission,
            "cloud_effective_coverage":effective_coverage,
            "cloud_path_transmission":path_transmission.iter().map(|column| column.iter().map(|value| value.map(|v| rounded(f64::from(v),4)).unwrap_or(Value::Null)).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "cloud_path_transmission_markov":markov_transmission.iter().map(|column|column.iter().map(|v|v.map(|v|rounded(f64::from(v),4)).unwrap_or(Value::Null)).collect::<Vec<_>>()).collect::<Vec<_>>(),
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
    use super::{
        cloud_path_diagnostics, cloud_path_diagnostics_model, displaced_point_at_cos_lat,
        nearest_evaluation_index, observer_cloud_transmission, radar_clip_context,
        radar_profile_metrics_with_families_clipped, sight_height, sight_height_range,
        ObserverCloudDeck,
    };

    #[test]
    fn stored_custom_bearing_samples_requested_direction_and_keeps_parallel_diagnostics() {
        use crate::tensor_bundle::{source_identity, BundleWriter};
        use serde_json::json;
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input");
        std::fs::write(&input, b"bearing-fixture").unwrap();
        let levels = [200.0_f32, 500.0, 925.0];
        let mut profiles = Vec::new();
        for cell in 0..25 {
            for (i, (&p, z)) in levels.iter().zip([12000.0, 5500.0, 800.0]).enumerate() {
                let mut row = [0.0; 24];
                row[0] = 80.0;
                row[1] = z;
                row[2] = [218.15, 258.15, 287.15][i] + cell as f32;
                row[6] = 50.0;
                row[11] = f32::NAN;
                row[12] = f32::NAN;
                row[13] = 0.5;
                row[14] = p;
                row[17..23].copy_from_slice(&[11000.0, 12500.0, 4000.0, 6000.0, 500.0, 1500.0]);
                profiles.extend(row);
            }
        }
        let mut frames = Vec::new();
        for (index, hour) in [0.0, 24.0].into_iter().enumerate() {
            let name = format!("frame{index}");
            let mut writer = BundleWriter::create(
                &dir.path().join(&name),
                "regional-profiles-v2",
                source_identity(&input).unwrap(),
                json!({"frame_index":index,"hour":hour,
                    "pressure_levels":levels,"profile_fields":24}),
            )
            .unwrap();
            writer
                .f32("profiles", &[25, 3, 24], profiles.iter().copied())
                .unwrap();
            writer
                .f32("families", &[25, 3], (0..25).flat_map(|_| [0.0, 1.0, 2.0]))
                .unwrap();
            let manifest = writer.commit(&input).unwrap();
            frames.push(json!({"manifest":format!("{name}/manifest.json"),"identity":source_identity(&manifest).unwrap()}));
        }
        let source = dir.path().join("source.json");
        std::fs::write(
            &source,
            serde_json::to_vec(&json!({"contract":super::CONTRACT,
            "model_source":"gfs","target_date":"2026-12-08","phenomenon":"dusk",
            "cycle_utc":"2026-12-08T00:00:00Z","hours":[0.0,24.0],"pressure_levels":levels,
            "geometry":{"rows":5,"cols":5,"lat0":28.0,"lon0":118.0,"spacing":1.0},
            "profile_bundles":frames}))
            .unwrap(),
        )
        .unwrap();
        let mut params = json!({"source_path":source,"source_identity":source_identity(&source).unwrap(),
            "point":{"lat":30.0,"lon":120.0,"elevation_m":0.0,"timezone_name":"Asia/Shanghai"},
            "offset_minutes":0.0,"max_distance_km":50.0,"distance_step_km":25.0});
        let default = super::execute(serde_json::from_value(params.clone()).unwrap()).unwrap();
        assert_eq!(default["bearing_source"], "solar-azimuth");
        assert_eq!(
            default["bearing_deg"].as_f64(),
            default["solar_azimuth_deg"].as_f64()
        );
        params["bearing_deg"] = json!(90.0);
        let custom = super::execute(serde_json::from_value(params).unwrap()).unwrap();
        assert_eq!(custom["bearing_source"], "custom");
        assert_eq!(custom["bearing_deg"].as_f64(), Some(90.0));
        assert_ne!(
            custom["fields"]["temperature_c"][2][0].as_f64(),
            default["fields"]["temperature_c"][2][0].as_f64()
        );
        for section in [&default, &custom] {
            assert_eq!(
                section["fields"]["cloud_path_transmission"]
                    .as_array()
                    .unwrap()
                    .len(),
                3
            );
            assert_eq!(
                section["fields"]["cloud_path_transmission_markov"]
                    .as_array()
                    .unwrap()
                    .len(),
                3
            );
            assert!(
                section["cloud_path_diagnostic"]["er_markov"]["mean_abs_diff"]
                    .as_f64()
                    .unwrap()
                    > 0.0
            );
            assert_eq!(section["origin_sounding"]["completeness"], "core-only");
        }
    }

    #[test]
    fn markov_path_diagnostics_fall_back_when_condensate_is_zero() {
        let levels = [500.0_f32, 850.0_f32];
        let mut target_row = [0.0_f32; 24];
        target_row[1] = 1_500.0;
        target_row[2] = 278.15;
        target_row[6] = 80.0;
        target_row[11] = 0.0;
        target_row[12] = 0.0;
        target_row[21] = 1_000.0;
        target_row[22] = 2_000.0;

        let mut blocker_row = target_row;
        blocker_row[2] = 278.15;
        blocker_row[6] = 100.0; // overcast GFS-style cloud with finite 0.0 condensate
        let mut clear_high = [0.0_f32; 24];
        clear_high[1] = 5_500.0;
        clear_high[2] = 250.0;
        clear_high[6] = 0.0;
        clear_high[11] = 0.0;
        clear_high[12] = 0.0;

        let distances = [0.0_f32, 25.0, 50.0];
        let terrain = [0.0_f64; 3];
        let required = [0.0_f32; 3];
        let profiles = vec![
            vec![clear_high, target_row],
            vec![clear_high, blocker_row],
            vec![clear_high, blocker_row],
        ];
        let (markov, _) = cloud_path_diagnostics_model(
            &distances,
            &profiles,
            Some(&levels),
            None,
            &terrain,
            &required,
            0.0,
            true,
        );
        let t = markov[0][1].expect("target cloud transmission should be evaluated");
        assert!(t < 0.99, "expected zero-condensate cloud to attenuate via kappa(T), got {t}");
    }

    #[test]
    fn markov_cloud_exit_ramp_attenuates_and_condensate_keeps_eight_decimals() {
        let levels = [300.0_f32];
        let mut target_row = [0.0_f32; 24];
        target_row[0] = 85.0;
        target_row[1] = 9_500.0;
        target_row[2] = 230.0;
        target_row[6] = 80.0;
        target_row[11] = 1.234e-5;
        target_row[12] = 5.67e-7;
        target_row[13] = 0.8;
        target_row[14] = 300.0;

        let mut blocker_row = target_row;
        blocker_row[2] = 213.15;
        blocker_row[6] = 100.0;
        blocker_row[11] = 0.0;
        blocker_row[12] = 0.0;
        blocker_row[13] = 1.0;

        let mut clear_row = [0.0_f32; 24];
        clear_row[0] = 20.0;
        clear_row[1] = 9_500.0;
        clear_row[2] = 213.15;
        clear_row[6] = 0.0;
        clear_row[14] = 300.0;

        let (no_exit, _) = cloud_path_diagnostics_model(
            &[0.0_f32, 5.0],
            &[vec![target_row], vec![blocker_row]],
            Some(&levels),
            None,
            &[0.0_f64; 2],
            &[0.0_f32; 2],
            0.0,
            true,
        );
        let (with_exit, _) = cloud_path_diagnostics_model(
            &[0.0_f32, 5.0, 10.0],
            &[vec![target_row], vec![blocker_row], vec![clear_row]],
            Some(&levels),
            None,
            &[0.0_f64; 3],
            &[0.0_f32; 3],
            0.0,
            true,
        );
        let t_no_exit = no_exit[0][0].expect("no-exit transmission");
        let t_with_exit = with_exit[0][0].expect("with-exit transmission");
        assert!(
            t_no_exit > 0.0 && t_no_exit < 0.99 && t_with_exit > 0.0 && t_with_exit < t_no_exit,
            "cloud->clear exit ramp must continue attenuating over exit bin: with_exit={t_with_exit} no_exit={t_no_exit}"
        );

        let source: super::Source = serde_json::from_value(serde_json::json!({
            "contract": super::CONTRACT, "model_source": "gfs", "terrain_source": null,
            "target_date": "2026-12-03", "phenomenon": "dusk", "cycle_utc": "2026-12-02T12:00:00Z",
            "hours": [21.0], "pressure_levels": [300.0],
            "geometry": {"rows": 1, "cols": 1, "lat0": 30.25, "lon0": 120.25, "spacing": 0.25},
            "profile_bundles": []
        }))
        .unwrap();
        let observer = super::Point {
            lat: 30.25,
            lon: 120.25,
            elevation_m: 14.,
            timezone: chrono_tz::Asia::Shanghai,
        };
        let sunward = super::assemble_with_families(
            &source,
            observer,
            200.,
            &[0., 200.],
            &[14., 14.],
            &[vec![target_row], vec![blocker_row]],
            None,
            -2.0,
            246.,
            0,
            "2026-12-03T17:15:00+08:00".into(),
            None,
        );
        let anti_solar = super::assemble_with_families(
            &source,
            observer,
            200.,
            &[0., 200.],
            &[14., 14.],
            &[vec![target_row], vec![blocker_row]],
            None,
            -2.0,
            246.,
            0,
            "2026-12-03T17:15:00+08:00".into(),
            Some(66.),
        );
        assert_eq!(anti_solar["bearing_deg"].as_f64(), Some(66.0));
        assert_eq!(anti_solar["bearing_source"].as_str(), Some("custom"));
        assert_eq!(
            anti_solar["cloud_path_diagnostic"]["solar_direction"].as_str(),
            Some("off-solar-bearing")
        );
        assert!(
            (anti_solar["fields"]["cloud_liquid_kg_kg"][0][0]
                .as_f64()
                .unwrap()
                - 1.234e-5)
                .abs()
                < 1e-8
        );
        assert!(
            anti_solar["fields"]["cloud_ice_kg_kg"][0][0]
                .as_f64()
                .unwrap()
                > 5e-7
        );
        let shadow_sunward = sunward["required_illumination_base_asl_m"][1]
            .as_f64()
            .unwrap();
        let shadow_anti = anti_solar["required_illumination_base_asl_m"][1]
            .as_f64()
            .unwrap();
        assert!(
            shadow_anti > shadow_sunward + 5_000.0,
            "anti-solar shadow base must be much higher than sunward: anti={shadow_anti} sunward={shadow_sunward}"
        );
    }

    #[test]
    fn radar_clip_context_clips_earth_shadow_and_inner_terrain_while_preserving_low_blocker() {
        let levels = [300.0_f32, 850.0_f32];
        let mut high_row = [0.0_f32; 24];
        high_row[1] = 6_000.0;
        high_row[6] = 80.0; // cloud cover 80%
        high_row[11] = f32::NAN;
        high_row[12] = f32::NAN;
        high_row[14] = 300.0;
        high_row[23] = 100.0;

        let mut low_row = [0.0_f32; 24];
        low_row[1] = 1_800.0;
        low_row[6] = 70.0;
        low_row[11] = f32::NAN;
        low_row[12] = f32::NAN;
        low_row[14] = 850.0;
        low_row[23] = 100.0;

        let profile = [high_row, low_row];
        let families = [0u8, 2u8];

        // Sunlit sunward ring at 60 km, solar elevation +1 deg -> both mid/high and low survive.
        let lit_clip = radar_clip_context(50.0, 60.0, &[], 1.0, 0.0);
        let (mid_lit, low_lit) = radar_profile_metrics_with_families_clipped(
            &levels,
            &profile,
            Some(&families),
            Some(lit_clip),
        )
        .expect("lit ring should have full support");
        assert!(mid_lit > 0.5, "expected lit mid/high canvas: {mid_lit}");
        assert!(low_lit > 0.1, "expected visible low blocker: {low_lit}");

        // Anti-solar ring at 240 km, solar elevation -3 deg -> 6 km cloud is deep in Earth shadow,
        // so mid/high canvas is clipped to 0 while support remains intact (not None).
        let shadow_clip = radar_clip_context(50.0, 240.0, &[], -3.0, 180.0);
        assert!(shadow_clip.min_lit_asl_m > 6_000.0);
        let (mid_shadow, _low_shadow) = radar_profile_metrics_with_families_clipped(
            &levels,
            &profile,
            Some(&families),
            Some(shadow_clip),
        )
        .expect("shadowed ring should report 0 canvas rather than missing support");
        assert_eq!(mid_shadow, 0.0);

        // Tall mountain ridge (3500 m) at 60 km blocks 6000 m clouds at 140 km behind it.
        let terrain_clip = radar_clip_context(100.0, 140.0, &[(60.0, 3_500.0)], 2.0, 0.0);
        assert!(terrain_clip.min_visible_asl_m > 6_000.0);
        let (mid_blocked, low_blocked) = radar_profile_metrics_with_families_clipped(
            &levels,
            &profile,
            Some(&families),
            Some(terrain_clip),
        )
        .expect("terrain-blocked ring should retain support");
        assert_eq!(mid_blocked, 0.0);
        assert_eq!(low_blocked, 0.0);
    }

    #[test]
    fn displaced_point_at_cos_lat_uses_midpoint_meridian_convergence() {
        let start = [60.0_f32, 120.0_f32];
        let wind = [25.0_f32, 25.0_f32];
        let seconds = 3_600.0_f32;
        let mid = displaced_point_at_cos_lat(start, start[0], wind, seconds * 0.5);
        let with_start_lat = displaced_point_at_cos_lat(start, start[0], wind, seconds);
        let with_half_lat = displaced_point_at_cos_lat(start, mid[0], wind, seconds);
        assert!(mid[0] > start[0]);
        assert!(
            with_half_lat[1] > with_start_lat[1],
            "poleward motion should widen longitudinal displacement via cos(half_lat)"
        );
    }

    #[test]
    fn profile_advection_moves_each_family_and_keeps_local_terrain() {
        use crate::tensor_bundle::{source_identity, BundleWriter, ProfileTensor};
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
        let mut writer = BundleWriter::create(
            &dir.path().join("bundle"),
            "regional-profiles-v2",
            source_identity(&source).unwrap(),
            serde_json::json!({
                "frame_index":0,"hour":0,"pressure_levels":levels,"profile_fields":24,
            }),
        )
        .unwrap();
        writer.f32("profiles", &[3, 2, 24], values).unwrap();
        writer
            .f32("families", &[3, 2], [0.0, 2.0, 0.0, 2.0, 0.0, 2.0])
            .unwrap();
        let path = writer.commit(&source).unwrap();
        let tensor = ProfileTensor::open(&path, source_identity(&path).unwrap(), 3, 2).unwrap();
        let geometry = super::Geometry {
            rows: 1,
            cols: 3,
            lat0: 0.0,
            lon0: 0.0,
            spacing: 1.0,
        };
        let stencil = super::Stencil::new([0.0, 1.0], [0.0, 0.0], 1.0, 1, 3).unwrap();
        let (stationary, stationary_families) =
            super::sample_profiles(&tensor, &[stencil], 2).unwrap();
        let (moved, moved_families) = super::advected_profiles(
            &tensor,
            &geometry,
            &[[0.0, 1.0]],
            &levels,
            stationary,
            stationary_families,
            -3600.0,
        )
        .unwrap();
        assert!(moved[0][0][6] < 0.01);
        assert!(moved[0][1][6] > 79.99);
        assert_eq!(moved[0][0][23], 100.0);
        assert_eq!(moved_families[0], vec![0, 2]);
        assert!(moved[0][0][11].is_nan());
    }

    #[test]
    fn profile_advection_rejects_foreign_cloud_when_no_stream_matches() {
        use crate::native::derivation::{derive, RawGrid, EXTRA_FIELDS};
        use crate::tensor_bundle::{source_identity, BundleWriter, ProfileTensor};

        for fraction in [80.0, f32::NAN] {
            let levels = [300, 500, 600, 850];
            let heights = [9200.0, 5650.0, 4250.0, 1500.0];
            let mut rows = Vec::new();
            let mut extras = Vec::new();
            let mut families = Vec::new();
            for cell in 0..3 {
                let mut extra = [f32::NAN; EXTRA_FIELDS];
                extra[0] = if cell == 0 { 3650.0 } else { 0.0 };
                extras.push(extra);
                families.extend(if cell == 0 {
                    [1, 1, 2, 2]
                } else {
                    [0, 1, 1, 2]
                });
                for (&level, height) in levels.iter().zip(heights) {
                    let cloudy = cell == 0 && level == 600;
                    let rh = if level == 500 || cloudy { 95.0 } else { 0.0 };
                    let wind = match level {
                        500 => 30.88748,
                        600 | 850 => -30.88748,
                        _ => 0.0,
                    };
                    rows.push([
                        if cloudy { fraction } else { 0.0 },
                        rh,
                        if cloudy { 1e-4 } else { f32::NAN },
                        if cloudy { 1e-5 } else { f32::NAN },
                        height,
                        265.0,
                        0.0,
                        wind,
                        0.0,
                    ]);
                }
            }
            let derived = derive(&RawGrid {
                levels: levels.to_vec(),
                latitudes: vec![0.0; 3],
                longitudes: vec![0.0, 1.0, 2.0],
                rows,
                extras,
                family_overrides: Some(families),
                semantics: [0; 3],
            })
            .unwrap();
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("source");
            std::fs::write(&source, b"unmatched-family-advection").unwrap();
            let levels = levels.map(|v| v as f32);
            let mut writer = BundleWriter::create(
                &dir.path().join("bundle"),
                "regional-profiles-v2",
                source_identity(&source).unwrap(),
                serde_json::json!({
                    "frame_index": 0, "hour": 0, "pressure_levels": levels, "profile_fields": 24,
                }),
            )
            .unwrap();
            writer
                .f32(
                    "profiles",
                    &[3, 4, 24],
                    derived.profiles.iter().flatten().copied(),
                )
                .unwrap();
            writer
                .f32(
                    "families",
                    &[3, 4],
                    derived.families.iter().map(|&v| f32::from(v)),
                )
                .unwrap();
            let path = writer.commit(&source).unwrap();
            let tensor = ProfileTensor::open(&path, source_identity(&path).unwrap(), 3, 4).unwrap();
            let geometry = super::Geometry {
                rows: 1,
                cols: 3,
                lat0: 0.0,
                lon0: 0.0,
                spacing: 1.0,
            };
            let point = [0.0, 1.0];
            let stencil = super::Stencil::new(point, [0.0, 0.0], 1.0, 1, 3).unwrap();
            let (stationary, stationary_families) =
                super::sample_profiles(&tensor, &[stencil], 4).unwrap();
            assert_eq!(stationary_families[0][2], 1);

            // Confirm all three departures reject ownership at 600 hPa; only
            // the middle-family wind reaches the western highland low cloud.
            let midpoints: Vec<_> = (0..3)
                .map(|family| {
                    super::displaced_stencil(
                        &geometry,
                        point,
                        super::profile_wind(&stationary[0], &stationary_families[0], family),
                        -1800.0,
                    )
                    .unwrap()
                })
                .collect();
            let (mid_profiles, mid_families) =
                super::sample_profiles(&tensor, &midpoints, 4).unwrap();
            let departures: Vec<_> = (0..3)
                .map(|family| {
                    super::displaced_stencil(
                        &geometry,
                        point,
                        super::profile_wind(&mid_profiles[family], &mid_families[family], family),
                        -3600.0,
                    )
                    .unwrap()
                })
                .collect();
            let (sampled, sampled_families) =
                super::sample_profiles(&tensor, &departures, 4).unwrap();
            for stream in 0..3 {
                assert_ne!(usize::from(sampled_families[stream][2]), stream);
            }
            assert!(crate::native::cloud::effective_profile(&sampled[1][2])[0] > 0.5);
            assert_eq!(
                crate::native::cloud::effective_profile(&sampled[2][2])[0],
                0.0
            );

            let (moved, moved_families) = super::advected_profiles(
                &tensor,
                &geometry,
                &[point],
                &levels,
                stationary,
                stationary_families,
                -3600.0,
            )
            .unwrap();
            let row = moved[0][2];
            for field in [6, 11, 12, 13] {
                assert_eq!(
                    row[field], 0.0,
                    "foreign cloud field {field}, fraction={fraction}"
                );
            }
            assert_eq!(row[23], 0.0);
            assert_eq!(moved_families[0][2], 1);
            let optics = crate::native::cloud::effective_profile(&row);
            assert_eq!((optics[0], optics[2]), (0.0, 0.0));
            assert_eq!(
                super::radar_profile_metrics_with_families(
                    &levels,
                    &moved[0],
                    Some(&moved_families[0])
                ),
                Some((0.0, 0.0)),
            );
        }
    }

    #[test]
    fn radar_advection_failure_does_not_reuse_stationary_profiles() {
        use crate::tensor_bundle::{source_identity, BundleWriter, ProfileTensor};
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        std::fs::write(&source, b"radar-advection-fixture").unwrap();
        let levels = [300.0, 850.0];
        let mut values = Vec::new();
        for _ in 0..3 {
            for pressure in levels {
                let mut row = [0.0; 24];
                row[1] = if pressure <= 700.0 { 9_000.0 } else { 1_500.0 };
                row[4] = 100.0;
                row[6] = 50.0;
                row[14] = pressure;
                row[23] = 0.0;
                values.extend(row);
            }
        }
        let mut writer = BundleWriter::create(
            &dir.path().join("bundle"),
            "regional-profiles-v2",
            source_identity(&source).unwrap(),
            serde_json::json!({
                "frame_index":0,"hour":0,"pressure_levels":levels,"profile_fields":24,
            }),
        )
        .unwrap();
        writer.f32("profiles", &[3, 2, 24], values).unwrap();
        writer
            .f32("families", &[3, 2], [0.0, 2.0, 0.0, 2.0, 0.0, 2.0])
            .unwrap();
        let path = writer.commit(&source).unwrap();
        let tensor = ProfileTensor::open(&path, source_identity(&path).unwrap(), 3, 2).unwrap();
        let geometry = super::Geometry {
            rows: 1,
            cols: 3,
            lat0: 0.0,
            lon0: 0.0,
            spacing: 1.0,
        };
        let point = [0.0, 1.0];
        let stencil = super::Stencil::new(point, [0.0, 0.0], 1.0, 1, 3).unwrap();
        let (stationary, stationary_families) =
            super::sample_profiles(&tensor, &[stencil], levels.len()).unwrap();
        let result = super::advected_profiles(
            &tensor,
            &geometry,
            &[point],
            &levels,
            stationary,
            stationary_families,
            -3_600.0,
        );
        assert!(
            result.is_err(),
            "out-of-grid advection must not reuse stationary data"
        );
    }

    fn deck(family: u8, base_m: f64, top_m: f64, coverage: f32) -> ObserverCloudDeck {
        ObserverCloudDeck {
            family,
            base_m,
            top_m,
            coverage,
        }
    }

    #[test]
    fn observer_vertical_target_is_blocked_by_local_low_cloud_not_itself() {
        let high = deck(1, 9000.0, 12000.0, 1.0);
        let low = deck(3, 100.0, 2000.0, 1.0);
        assert_eq!(
            observer_cloud_transmission(&[0.0], &[vec![high]], 20.0, 0, 1, 9000.0),
            1.0
        );
        assert_eq!(
            observer_cloud_transmission(&[0.0], &[vec![high, low]], 20.0, 0, 1, 9000.0),
            0.0
        );
        // A cloud below a mountain observer does not block the upward ray.
        assert_eq!(
            observer_cloud_transmission(&[0.0], &[vec![high, low]], 3000.0, 0, 1, 9000.0),
            1.0
        );
    }

    #[test]
    fn observer_partial_cover_combines_families_once() {
        let decks = vec![vec![
            deck(3, 100.0, 2000.0, 0.75),
            deck(2, 3000.0, 6000.0, 0.5),
        ]];
        assert_eq!(
            observer_cloud_transmission(&[0.0], &decks, 20.0, 0, 1, 9000.0),
            0.125
        );
    }

    #[test]
    fn isolated_ec_high_pressure_level_has_visible_depth_and_correct_illumination() {
        let source: super::Source = serde_json::from_value(serde_json::json!({
            "contract": super::CONTRACT, "model_source": "ec", "terrain_source": null,
            "target_date": "2026-12-03", "phenomenon": "dusk", "cycle_utc": "2026-12-02T12:00:00Z",
            "hours": [21.0], "pressure_levels": [200.0, 250.0, 300.0, 850.0, 925.0],
            "geometry": {"rows": 1, "cols": 1, "lat0": 30.25, "lon0": 120.25, "spacing": 0.25},
            "profile_bundles": []
        }))
        .unwrap();
        let profile: Vec<_> = [
            (200., 12230., 0.),
            (250., 10775., 78.),
            (300., 9534., 0.),
            (850., 1572., 48.),
            (925., 865., 64.),
        ]
        .into_iter()
        .map(|(pressure, height, fraction)| {
            let mut row = [f32::NAN; 24];
            row[0] = 95.;
            row[1] = height;
            row[6] = fraction;
            row[13] = fraction / 100.;
            row[14] = pressure;
            row
        })
        .collect();
        let section = super::assemble(
            &source,
            super::Point {
                lat: 30.25,
                lon: 120.25,
                elevation_m: 14.,
                timezone: chrono_tz::Asia::Shanghai,
            },
            25.,
            &[0., 25.],
            &[14., 14.],
            &[profile.clone(), profile],
            -2.89,
            246.,
            10,
            "2026-12-03T17:08:51+08:00".into(),
        );
        let high = &section["theoretical_targets"][0];
        assert_eq!(high["pressure_family"], "high");
        assert_eq!(high["status"], "burnable");
        assert!((high["cloud_base_asl_m"].as_f64().unwrap() - 10154.5).abs() < 0.1);
        assert!((high["cloud_top_asl_m"].as_f64().unwrap() - 11502.5).abs() < 0.1);
        assert!(
            high["observer_cloud_transmission"].as_f64().unwrap() < 0.6,
            "local low cloud must still attenuate the high layer"
        );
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
            let section = super::assemble(
                &source,
                super::Point {
                    lat: 30.0,
                    lon: 120.0,
                    elevation_m: 20.0,
                    timezone: chrono_tz::Asia::Shanghai,
                },
                25.0,
                &[0.0, 25.0],
                &[0.0, 0.0],
                &[vec![high, low, low], vec![high, thick_low, thick_low]],
                1.0,
                245.0,
                0,
                "2026-12-02T16:58:00+08:00".into(),
            );
            let fields = &section["fields"];
            let coverage = fields["cloud_effective_coverage"][0][1].as_f64().unwrap();
            assert!(coverage > 0.0 && coverage <= 0.1);
            assert_eq!(
                fields["cloud_effective_coverage"][0][1],
                fields["cloud_effective_coverage"][0][2]
            );
            assert!(fields["cloud_effective_coverage"][1][1].as_f64().unwrap() > coverage * 5.0);
            let returning = fields["observer_cloud_transmission"][0][0]
                .as_f64()
                .unwrap();
            assert!((returning - (1.0 - coverage)).abs() <= 0.00011);
            let target = section["theoretical_targets"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["distance_km"] == 0.0 && t["pressure_family"] == "low")
                .unwrap();
            assert_eq!(
                target["cloud_effective_coverage"],
                fields["cloud_effective_coverage"][0][1]
            );
        }
    }

    #[test]
    fn observer_cloud_intersection_includes_origin_interval_and_excludes_far_cloud() {
        // At the 25-km node the ray is already above this low deck; the ray
        // crosses it inside the observer's 0..12.5-km column interval.
        let decks = vec![
            vec![deck(3, 100.0, 500.0, 1.0)],
            vec![],
            vec![],
            vec![deck(2, 0.0, 15000.0, 1.0)],
        ];
        assert_eq!(
            observer_cloud_transmission(&[0.0, 25.0, 50.0, 75.0], &decks, 20.0, 2, 1, 9000.0),
            0.0
        );
        let decks = vec![
            vec![],
            vec![deck(3, 100.0, 500.0, 1.0)],
            vec![],
            vec![deck(2, 0.0, 15000.0, 1.0)],
        ];
        assert_eq!(
            observer_cloud_transmission(&[0.0, 25.0, 50.0, 75.0], &decks, 20.0, 2, 1, 9000.0),
            1.0
        );
    }

    #[test]
    fn observer_same_family_coverage_does_not_depend_on_repeated_samples() {
        let low = deck(3, 0.0, 10000.0, 0.6);
        let sparse =
            observer_cloud_transmission(&[0.0, 50.0], &[vec![low], vec![low]], 20.0, 1, 1, 9000.0);
        let dense = observer_cloud_transmission(
            &[0.0, 25.0, 50.0],
            &[vec![low], vec![low, low], vec![low]],
            20.0,
            2,
            1,
            9000.0,
        );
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
        let decks = vec![
            vec![deck(3, 0.0, 3000.0, 1.0)],
            vec![deck(3, 0.0, 3000.0, 1.0)],
        ];
        assert_eq!(
            observer_cloud_transmission(&[0.0, 400.0], &decks, 5000.0, 1, 1, 5000.0),
            0.0
        );
    }

    #[test]
    fn profile_temporal_blend_preserves_exact_endpoint_missingness() {
        assert_eq!(super::blend_profile_value(4.0, f32::NAN, 0.0), 4.0);
        assert!(super::blend_profile_value(f32::NAN, 4.0, 0.0).is_nan());
        assert_eq!(super::blend_profile_value(f32::NAN, 5.0, 1.0), 5.0);
        assert!(super::blend_profile_value(5.0, f32::NAN, 1.0).is_nan());
        assert_eq!(
            super::blend_profile_value(-f32::MAX, f32::MAX, 0.0),
            -f32::MAX
        );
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
        assert_eq!(nearest_evaluation_index(&evaluation, anchor, -105.0), None);
        assert_eq!(nearest_evaluation_index(&evaluation, anchor, 20.0), None);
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
    fn azimuth_radar_does_not_recommend_when_no_samples_are_supported() {
        let samples = [None; 16 * 4];
        assert!(super::compute_radar_payload(230.0, &samples).is_null());
    }

    #[test]
    fn azimuth_radar_does_not_recommend_north_for_an_all_clear_sky() {
        let samples = [Some((0.0, 0.0)); 16 * 4];
        assert!(super::compute_radar_payload(230.0, &samples).is_null());
    }

    #[test]
    fn azimuth_radar_requires_complete_direction_and_range_coverage() {
        let mut complete = [Some((0.2, 0.1)); 16 * 4];
        assert!(super::has_complete_radar_coverage(&complete));
        complete[63] = None;
        assert!(!super::has_complete_radar_coverage(&complete));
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

    #[test]
    fn cloud_path_diagnostic_blocks_solar_ray_hitting_distant_terrain() {
        let profile = |height: f32, fraction: f32| {
            let mut row = [0.0_f32; 24];
            row[0] = 95.0;
            row[1] = height;
            row[6] = fraction;
            row[11] = 1e-3;
            row[13] = fraction / 100.0;
            row[14] = 500.0;
            row[23] = 0.0;
            row
        };
        let profiles = vec![
            vec![profile(8_000.0, 0.0), profile(4_000.0, 100.0)],
            vec![profile(8_000.0, 0.0), profile(4_000.0, 0.0)],
        ];
        let (clear, _) =
            cloud_path_diagnostics(&[0.0, 25.0], &profiles, &[0.0, 0.0], &[0.0, 0.0], -2.0);
        assert_eq!(clear[0][1], Some(1.0));

        let (blocked, _) =
            cloud_path_diagnostics(&[0.0, 25.0], &profiles, &[0.0, 4_500.0], &[0.0, 0.0], -2.0);
        assert_eq!(blocked[0][1], Some(0.0));
    }

    #[test]
    fn assemble_uses_the_same_family_bounds_as_the_scoring_column() {
        let source: super::Source = serde_json::from_value(serde_json::json!({
            "contract": super::CONTRACT, "model_source": "ec", "terrain_source": null,
            "target_date": "2026-12-03", "phenomenon": "dusk", "cycle_utc": "2026-12-02T12:00:00Z",
            "hours": [21.0], "pressure_levels": [200.0, 250.0, 300.0],
            "geometry": {"rows": 1, "cols": 1, "lat0": 30.25, "lon0": 120.25, "spacing": 0.25},
            "profile_bundles": []
        }))
        .unwrap();
        let profile: Vec<_> = [(200., 12230., 0.), (250., 10775., 78.), (300., 9534., 0.)]
            .into_iter()
            .map(|(pressure, height, fraction)| {
                let mut row = [f32::NAN; 24];
                row[0] = 95.;
                row[1] = height;
                row[6] = fraction;
                row[13] = fraction / 100.;
                row[14] = pressure;
                row[17] = 6000.;
                row[18] = 14000.;
                row
            })
            .collect();
        let section = super::assemble(
            &source,
            super::Point {
                lat: 30.25,
                lon: 120.25,
                elevation_m: 14.,
                timezone: chrono_tz::Asia::Shanghai,
            },
            25.,
            &[0.],
            &[14.],
            &[profile],
            -2.89,
            246.,
            10,
            "2026-12-03T17:08:51+08:00".into(),
        );
        let high = &section["theoretical_targets"][0];
        assert_eq!(high["cloud_base_asl_m"], 6000.0);
        assert_eq!(high["cloud_top_asl_m"], 14000.0);
    }

    #[test]
    fn missing_family_bounds_preserve_pressure_cell_fallback() {
        let mut profile = vec![[f32::NAN; 24]; 3];
        for (row, height) in profile.iter_mut().zip([12000., 10000., 8000.]) {
            row[1] = height;
            row[6] = 80.;
            row[13] = 0.8;
            row[14] = 300.;
            row[18] = 15000.;
        }
        assert_eq!(super::family_bounds(&profile, 0, 0.), None);
        assert_eq!(super::layer_bounds(&profile, 1, 0.), Some((9000., 11000.)));
        for row in &mut profile {
            row[17] = 6000.;
        }
        assert_eq!(super::layer_bounds(&profile, 0, 0.), Some((11000., 15000.)));
        assert_eq!(super::layer_bounds(&profile, 2, 0.), Some((6000., 9000.)));
    }

    #[test]
    fn adaptive_400_hpa_cloud_uses_middle_family_bounds_in_light_paths() {
        let mut profile = vec![[f32::NAN; 24]; 4];
        for (row, (pressure, height, amount)) in profile.iter_mut().zip([
            (250., 11000., 0.8),
            (300., 9000., 0.8),
            (400., 6000., 0.3),
            (500., 4000., 0.6),
        ]) {
            row[1] = height;
            row[6] = amount * 100.;
            row[13] = amount;
            row[14] = pressure;
            row[17..21].copy_from_slice(&[8000., 12000., 3500., 6500.]);
        }
        assert_eq!(super::profile_family(&profile, 2), 1);
        assert_eq!(super::layer_bounds(&profile, 2, 0.), Some((5000., 6500.)));
        assert_eq!(super::layer_bounds(&profile, 1, 0.), Some((8000., 10000.)));
    }

    #[test]
    fn radar_profile_metrics_scales_low_cloud_blocking_by_opacity() {
        let levels = [300.0_f32, 850.0];
        let mut high = [f32::NAN; 24];
        high[0] = 90.0;
        high[1] = 9500.0;
        high[6] = 80.0;
        high[13] = 0.8;
        high[14] = 300.0;
        high[23] = 0.0;

        let mut thin_low = [f32::NAN; 24];
        thin_low[0] = 88.0;
        thin_low[1] = 1500.0;
        thin_low[6] = 80.0;
        thin_low[11] = 1e-6;
        thin_low[12] = 0.0;
        thin_low[13] = 0.8;
        thin_low[14] = 850.0;
        thin_low[23] = 0.0;

        let mut thick_low = thin_low;
        thick_low[11] = 1e-3;

        let (mid_high_thin, low_thin) =
            super::radar_profile_metrics(&levels, &[high, thin_low]).unwrap();
        let (mid_high_thick, low_thick) =
            super::radar_profile_metrics(&levels, &[high, thick_low]).unwrap();
        assert!((mid_high_thin - mid_high_thick).abs() < 1e-6);
        assert!(
            low_thin < low_thick,
            "thin low cloud ({low_thin}) should block less than thick low cloud ({low_thick})"
        );
    }

    #[test]
    fn radar_profile_metrics_distinguishes_missing_cloud_fields_from_clear_sky() {
        let levels = [300.0_f32, 850.0];
        let mut missing = [[f32::NAN; 24]; 2];
        for (row, (&pressure, height)) in missing
            .iter_mut()
            .zip(levels.iter().zip([9_500.0, 1_500.0]))
        {
            row[1] = height;
            row[14] = pressure;
            row[23] = 0.0;
        }
        assert_eq!(super::radar_profile_metrics(&levels, &missing), None);

        for (row, (&pressure, height)) in missing
            .iter_mut()
            .zip(levels.iter().zip([9_500.0, 1_500.0]))
        {
            row[1] = height;
            row[6] = 0.0;
            row[14] = pressure;
            row[23] = 0.0;
        }
        assert_eq!(
            super::radar_profile_metrics(&levels, &missing),
            Some((0.0, 0.0))
        );
    }

    #[test]
    fn radar_profile_metrics_treats_subterranean_low_pressure_levels_as_clear() {
        let levels = [300.0_f32, 850.0, 925.0];
        let mut high = [f32::NAN; 24];
        high[0] = 90.0;
        high[1] = 9_500.0;
        high[6] = 80.0;
        high[13] = 0.8;
        high[14] = 300.0;
        high[23] = 3_650.0;

        let mut underground = [[f32::NAN; 24]; 2];
        for (row, (&pressure, height)) in underground
            .iter_mut()
            .zip(levels[1..].iter().zip([1_500.0, 700.0]))
        {
            row[1] = height;
            row[14] = pressure;
            row[23] = 3_650.0;
        }
        let metrics =
            super::radar_profile_metrics(&levels, &[high, underground[0], underground[1]])
                .expect("valid mid/high cloud plus terrain-screened low levels");
        assert!(metrics.0 > 0.0);
        assert_eq!(metrics.1, 0.0);

        underground[1][1] = f32::NAN;
        assert_eq!(
            super::radar_profile_metrics(&levels, &[high, underground[0], underground[1]]),
            None,
            "a missing low-level height must not be mistaken for below-ground data"
        );
    }

    #[test]
    fn radar_temporal_blend_preserves_terrain_support() {
        let levels = [300.0_f32, 850.0];
        let mut high = [f32::NAN; 24];
        high[0] = 90.0;
        high[1] = 9_500.0;
        high[6] = 80.0;
        high[11] = 1e-3;
        high[13] = 0.8;
        high[14] = 300.0;
        high[23] = 0.0;
        let mut low = [f32::NAN; 24];
        low[0] = 88.0;
        low[1] = 1_500.0;
        low[6] = 80.0;
        low[11] = 1e-3;
        low[13] = 0.8;
        low[14] = 850.0;
        low[23] = 0.0;

        let blended = super::blend_radar_profiles(&[high, low], &[high, low], 0.5);
        assert_eq!(blended[0][23], 0.0);
        assert_eq!(blended[1][23], 0.0);
        assert!(super::radar_profile_metrics(&levels, &blended).is_some());
    }

    #[test]
    fn radar_temporal_blend_keeps_exact_endpoint_cloud_support() {
        let profile = |pressure: f32, height: f32, fraction: Option<f32>| {
            let mut row = [f32::NAN; 24];
            row[0] = 90.0;
            row[1] = height;
            row[6] = fraction.map_or(f32::NAN, |value| value * 100.0);
            row[13] = fraction.unwrap_or(f32::NAN);
            row[14] = pressure;
            row[23] = 0.0;
            row
        };
        let levels = [300.0_f32, 850.0];
        let clear_high = profile(300.0, 9_500.0, None);
        let cloudy_high = profile(300.0, 9_500.0, Some(0.8));
        let clear_low = profile(850.0, 1_500.0, Some(0.0));

        let at_left =
            super::blend_radar_profiles(&[clear_high, clear_low], &[cloudy_high, clear_low], 0.0);
        assert_eq!(
            super::radar_profile_metrics(&levels, &at_left),
            None,
            "a future-frame cloud must not fill a missing exact left endpoint"
        );

        let at_right =
            super::blend_radar_profiles(&[cloudy_high, clear_low], &[clear_high, clear_low], 1.0);
        assert_eq!(
            super::radar_profile_metrics(&levels, &at_right),
            None,
            "a past-frame cloud must not fill a missing exact right endpoint"
        );
    }

    #[test]
    fn adaptive_400_hpa_requires_middle_support_at_least_0_15() {
        let mut profile = vec![[f32::NAN; 24]; 4];
        for (row, (pressure, height, amount)) in profile.iter_mut().zip([
            (250.0, 11_000.0, 0.8),
            (300.0, 9_000.0, 0.8),
            (400.0, 7_000.0, 0.3),
            (500.0, 5_000.0, 0.10),
        ]) {
            row[1] = height;
            row[6] = amount * 100.0;
            row[13] = amount;
            row[14] = pressure;
            row[17..21].copy_from_slice(&[6_500.0, 11_500.0, 4_500.0, 6_000.0]);
            row[23] = 0.0;
        }
        assert_eq!(super::profile_family(&profile, 2), 0);
        assert_eq!(
            super::layer_bounds(&profile, 2, 0.0),
            Some((6_500.0, 8_000.0))
        );
        let (tx, sunlit) = super::cloud_path_diagnostics(
            &[0.0],
            std::slice::from_ref(&profile),
            &[0.0],
            &[0.0],
            -2.0,
        );
        assert!(tx[0][2].is_some());
        assert!(sunlit[0][2].is_some());

        let source: super::Source = serde_json::from_value(serde_json::json!({
            "contract": super::CONTRACT, "model_source": "ec", "terrain_source": null,
            "target_date": "2026-12-03", "phenomenon": "dusk", "cycle_utc": "2026-12-02T12:00:00Z",
            "hours": [21.0], "pressure_levels": [250.0, 300.0, 400.0, 500.0],
            "geometry": {"rows": 1, "cols": 1, "lat0": 30.25, "lon0": 120.25, "spacing": 0.25},
            "profile_bundles": []
        }))
        .unwrap();
        let observer = super::Point {
            lat: 30.25,
            lon: 120.25,
            elevation_m: 0.0,
            timezone: chrono_tz::Asia::Shanghai,
        };
        let section = super::assemble(
            &source,
            observer,
            200.0,
            &[0.0],
            &[0.0],
            &[profile],
            -2.0,
            240.0,
            0,
            "2026-12-03T17:00:00+08:00".into(),
        );
        assert_eq!(section["fields"]["pressure_family_code"][0][2], 1);
    }

    #[test]
    fn radar_profile_metrics_honors_ec_highland_sigma_low_cloud() {
        use crate::native::derivation::{self, RawGrid, EXTRA_FIELDS, RAW_FIELDS};

        let levels = [250, 300, 400, 500, 600, 700, 850, 925];
        let heights_by_level = [
            10_500.0, 9_200.0, 7_300.0, 5_650.0, 4_250.0, 3_050.0, 1_500.0, 780.0,
        ];
        let mut rows = Vec::with_capacity(levels.len());
        for (&level, height) in levels.iter().zip(heights_by_level) {
            let mut row = [0.0_f32; RAW_FIELDS];
            row[0] = if level == 600 { 80.0 } else { 0.0 };
            row[1] = if level == 600 { 92.0 } else { 20.0 };
            row[2] = f32::NAN;
            row[3] = f32::NAN;
            row[4] = height;
            row[5] = 265.0;
            row[6] = f32::NAN;
            rows.push(row);
        }
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 3_650.0;
        let raw = RawGrid {
            levels: levels.to_vec(),
            latitudes: vec![30.0],
            longitudes: vec![100.0],
            rows,
            extras: vec![extra],
            // At 3650 m (~650 hPa sp), EC sigma classifies 600 hPa (sigma ~= 0.92 > 0.8) as low (2).
            family_overrides: Some(vec![0, 0, 0, 1, 2, 2, 2, 2]),
            semantics: [0; 3],
        };
        let derived = derivation::derive(&raw).unwrap();
        let levels_f32: Vec<f32> = derived.levels.iter().map(|&l| l as f32).collect();
        let cell_profiles = &derived.profiles[..levels.len()];
        let cell_families = &derived.families[..levels.len()];

        let (mid_high_with_fam, low_with_fam) = super::radar_profile_metrics_with_families(
            &levels_f32,
            cell_profiles,
            Some(cell_families),
        )
        .expect("derived highland low cloud should produce radar metrics");
        assert_eq!(mid_high_with_fam, 0.0);
        assert!(
            low_with_fam > 0.0,
            "expected low blocking > 0, got {low_with_fam}"
        );

        let (mid_high_bounds, low_bounds) =
            super::radar_profile_metrics(&levels_f32, cell_profiles)
                .expect("family bounds fallback should classify 600 hPa low cloud");
        assert_eq!(mid_high_bounds, 0.0);
        assert!(
            low_bounds > 0.0,
            "expected low blocking > 0, got {low_bounds}"
        );
    }

    #[test]
    fn radar_profile_bundle_preserves_ec_highland_low_cloud_across_clear_edge() {
        use crate::tensor_bundle::{source_identity, BundleWriter, ProfileTensor};
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        std::fs::write(&source, b"plateau-edge").unwrap();
        let levels = [500.0_f32, 600.0, 850.0];
        let heights = [5650.0_f32, 4250.0, 1500.0];
        let mut profiles = Vec::new();
        // Cell 0: highland 600 hPa low cloud (fam=2, [3950, 4250]) with low wind -30.88748 and mid wind +30.88748.
        for (idx, (&pressure, &height)) in levels.iter().zip(&heights).enumerate() {
            let mut row = [f32::NAN; 24];
            row[0] = 85.0;
            row[1] = height;
            row[4] = if idx == 0 { 30.88748 } else { -30.88748 };
            row[5] = 0.0;
            row[6] = if idx == 1 { 80.0 } else { 0.0 };
            row[11] = f32::NAN;
            row[12] = f32::NAN;
            row[13] = if idx == 1 { 0.8 } else { 0.0 };
            row[14] = pressure;
            row[19] = 0.0;
            row[20] = 0.0;
            row[21] = 3950.0;
            row[22] = 4250.0;
            row[23] = 3650.0;
            profiles.extend(row);
        }
        // Cell 1: clear lowland destination (600 hPa fam=1, 850 hPa fam=2) with mid wind +30.88748 (-> cell 0,
        // weighted on 500 hPa via rh=95%) and low wind -30.88748 (-> cell 2, on 600/850 hPa).
        for (idx, (&pressure, &height)) in levels.iter().zip(&heights).enumerate() {
            let mut row = [f32::NAN; 24];
            row[0] = if idx == 1 { 0.0 } else { 95.0 };
            row[1] = height;
            row[4] = if idx == 0 { 30.88748 } else { -30.88748 };
            row[5] = 0.0;
            row[6] = 0.0;
            row[11] = f32::NAN;
            row[12] = f32::NAN;
            row[13] = 0.0;
            row[14] = pressure;
            row[19] = 0.0;
            row[20] = 0.0;
            row[21] = 0.0;
            row[22] = 0.0;
            row[23] = 0.0;
            profiles.extend(row);
        }
        // Cell 2: highland 600 hPa low cloud (fam=2, [3950, 4250]) reached by -3600s low-family wind from [0, 1.0].
        // Set mid wind on 500 hPa to +30.88748 so stream=1 at cell 1 moves west to clear lowland cell 0 if we clear cell 0's 600hPa?
        // Instead keep cell 0 clear at 500 hPa (stream=1 departure is cell 0 -> 600 hPa fam=2 != 1!Wait: test cross-family!).
        for (idx, (&pressure, &height)) in levels.iter().zip(&heights).enumerate() {
            let mut row = [f32::NAN; 24];
            row[0] = 85.0;
            row[1] = height;
            row[4] = if idx == 0 { 30.88748 } else { -30.88748 };
            row[5] = 0.0;
            row[6] = if idx == 1 { 80.0 } else { 0.0 };
            row[11] = f32::NAN;
            row[12] = f32::NAN;
            row[13] = if idx == 1 { 0.8 } else { 0.0 };
            row[14] = pressure;
            row[19] = 0.0;
            row[20] = 0.0;
            row[21] = 3950.0;
            row[22] = 4250.0;
            row[23] = 3650.0;
            profiles.extend(row);
        }

        let mut writer = BundleWriter::create(
            &dir.path().join("bundle"),
            "regional-profiles-v2",
            source_identity(&source).unwrap(),
            serde_json::json!({
                "frame_index": 0, "hour": 0, "pressure_levels": levels, "profile_fields": 24,
            }),
        )
        .unwrap();
        writer
            .f32("profiles", &[3, 3, 24], profiles.iter().copied())
            .unwrap();
        writer
            .f32(
                "families",
                &[3, 3],
                [1.0, 2.0, 2.0, 1.0, 1.0, 2.0, 1.0, 2.0, 2.0],
            )
            .unwrap();
        let path = writer.commit(&source).unwrap();
        let tensor = ProfileTensor::open(&path, source_identity(&path).unwrap(), 3, 3).unwrap();

        // 0.25 cloudy highland (cell 0, [3950, 4250]) + 0.75 clear lowland (cell 1, [0, 0]):
        // cloud amount becomes ~20%, family stays 2, and bounds stay [3950, 4250] instead of collapsing to 987.5-1062.5!
        let stencil = super::Stencil::new([0.0, 0.75], [0.0, 0.0], 1.0, 1, 3).unwrap();
        let (sampled_profiles, sampled_families) =
            super::sample_profiles(&tensor, &[stencil], 3).unwrap();
        let blended = &sampled_profiles[0];
        let voted_families = &sampled_families[0];
        assert!((blended[1][6] - 20.0).abs() < 1e-4);
        assert_eq!(voted_families, &vec![1, 2, 2]);
        assert_eq!(blended[1][21], 3950.0);
        assert_eq!(blended[1][22], 4250.0);
        assert_eq!(
            super::layer_bounds_with_families(
                blended,
                1,
                912.5,
                Some(&levels),
                Some(voted_families),
            ),
            Some((3950.0, 4250.0))
        );
        let (mid_high, low) =
            super::radar_profile_metrics_with_families(&levels, blended, Some(voted_families))
                .unwrap();
        assert_eq!(mid_high, 0.0);
        assert!(low > 0.0);

        // Make cell 0 clear at 600 hPa (fam=1) while keeping cell 2 cloudy (fam=2) so without cross-family advection
        // lowland destination cell 1 (local_fam[1] = 1) would follow mid stream (-> cell 0, 0%) and miss cell 2 (80%)!
        let mut profiles_adv = profiles.clone();
        profiles_adv[24 + 6] = 0.0;
        profiles_adv[24 + 13] = 0.0;
        profiles_adv[24 + 21] = 0.0;
        profiles_adv[24 + 22] = 0.0;
        let mut writer_adv = BundleWriter::create(
            &dir.path().join("bundle_adv"),
            "regional-profiles-v2",
            source_identity(&source).unwrap(),
            serde_json::json!({
                "frame_index": 0, "hour": 0, "pressure_levels": levels, "profile_fields": 24,
            }),
        )
        .unwrap();
        writer_adv
            .f32("profiles", &[3, 3, 24], profiles_adv.iter().copied())
            .unwrap();
        writer_adv
            .f32(
                "families",
                &[3, 3],
                [1.0, 1.0, 2.0, 1.0, 1.0, 2.0, 1.0, 2.0, 2.0],
            )
            .unwrap();
        let path_adv = writer_adv.commit(&source).unwrap();
        let tensor_adv =
            ProfileTensor::open(&path_adv, source_identity(&path_adv).unwrap(), 3, 3).unwrap();

        let geometry = super::Geometry {
            rows: 1,
            cols: 3,
            lat0: 0.0,
            lon0: 0.0,
            spacing: 1.0,
        };
        let adv_stencil = super::Stencil::new([0.0, 1.0], [0.0, 0.0], 1.0, 1, 3).unwrap();
        let (stat_p, stat_f) = super::sample_profiles(&tensor_adv, &[adv_stencil], 3).unwrap();
        // Lowland destination naturally classifies 600 hPa as mid (1), not low (2) — no manual overwrite!
        assert_eq!(stat_f[0], vec![1, 1, 2]);
        let (moved_p, moved_f) = super::advected_profiles(
            &tensor_adv,
            &geometry,
            &[[0.0, 1.0]],
            &levels,
            stat_p,
            stat_f,
            -3_600.0,
        )
        .unwrap();
        assert_eq!(moved_f[0][1], 2);
        assert!(moved_p[0][1][6] > 79.9);
        assert_eq!(moved_p[0][1][21], 3950.0);
        assert_eq!(moved_p[0][1][22], 4250.0);
    }

    #[test]
    fn temporal_blend_and_advection_preserve_bounds_and_block_ghost_cross_family_imports() {
        let mut cloudy_row = [f32::NAN; 24];
        cloudy_row[6] = 80.0;
        cloudy_row[13] = 0.8;
        cloudy_row[21] = 3950.0;
        cloudy_row[22] = 4250.0;
        cloudy_row[23] = 3650.0;
        let mut clear_row = [f32::NAN; 24];
        clear_row[6] = 0.0;
        clear_row[13] = 0.0;
        clear_row[21] = 0.0;
        clear_row[22] = 0.0;
        clear_row[23] = 0.0;
        let blended = super::blend_radar_profiles(&[cloudy_row], &[clear_row], 0.75);
        assert!((blended[0][6] - 20.0).abs() < 1e-4);
        assert_eq!(blended[0][21], 3950.0);
        assert_eq!(blended[0][22], 4250.0);
        assert_eq!(
            super::blend_bounds_pair(3950.0, 4250.0, 0.0, 0.0, 0.75),
            (3950.0, 4250.0)
        );

        // Non-owning stream guard: local_fam=1 at destination follows stream 1 to a cell where 600 hPa
        // has fam=2 (80% low cloud), while owning stream 2 arrives at clear lowland cell (fam=2, 0%).
        // Result must use owning stream 2 (0% clear) instead of importing a ghost cloud from stream 1.
        use crate::tensor_bundle::{source_identity, BundleWriter, ProfileTensor};
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("ghost-source");
        std::fs::write(&source, b"ghost-guard").unwrap();
        let levels = [500.0_f32, 600.0, 850.0];
        let heights = [5650.0_f32, 4250.0, 1500.0];
        let mut profiles = Vec::new();
        // Cell 0 (reached by mid wind +30.88748 from 500 hPa): 600 hPa is fam=2 with 80% cloud.
        for (idx, (&pressure, &height)) in levels.iter().zip(&heights).enumerate() {
            let mut row = [f32::NAN; 24];
            row[0] = if idx == 1 { 85.0 } else { 95.0 };
            row[1] = height;
            row[4] = if idx == 0 { 30.88748 } else { -30.88748 };
            row[5] = 0.0;
            row[6] = if idx == 1 { 80.0 } else { 0.0 };
            row[11] = f32::NAN;
            row[12] = f32::NAN;
            row[13] = if idx == 1 { 0.8 } else { 0.0 };
            row[14] = pressure;
            row[21] = 3950.0;
            row[22] = 4250.0;
            row[23] = 3650.0;
            profiles.extend(row);
        }
        // Cell 1 (destination): 600 hPa is fam=1, 850 hPa is fam=2.
        for (idx, (&pressure, &height)) in levels.iter().zip(&heights).enumerate() {
            let mut row = [f32::NAN; 24];
            row[0] = if idx == 1 { 0.0 } else { 95.0 };
            row[1] = height;
            row[4] = if idx == 0 { 30.88748 } else { -30.88748 };
            row[5] = 0.0;
            row[6] = 0.0;
            row[11] = f32::NAN;
            row[12] = f32::NAN;
            row[13] = 0.0;
            row[14] = pressure;
            row[23] = 0.0;
            profiles.extend(row);
        }
        // Cell 2 (reached by low wind -30.88748): 600 hPa is fam=2 and clear (0%).
        for (idx, (&pressure, &height)) in levels.iter().zip(&heights).enumerate() {
            let mut row = [f32::NAN; 24];
            row[0] = if idx == 1 { 0.0 } else { 95.0 };
            row[1] = height;
            row[4] = if idx == 0 { 30.88748 } else { -30.88748 };
            row[5] = 0.0;
            row[6] = 0.0;
            row[11] = f32::NAN;
            row[12] = f32::NAN;
            row[13] = 0.0;
            row[14] = pressure;
            row[23] = 0.0;
            profiles.extend(row);
        }
        let mut writer = BundleWriter::create(
            &dir.path().join("bundle"),
            "regional-profiles-v2",
            source_identity(&source).unwrap(),
            serde_json::json!({
                "frame_index": 0, "hour": 0, "pressure_levels": levels, "profile_fields": 24,
            }),
        )
        .unwrap();
        writer
            .f32("profiles", &[3, 3, 24], profiles.iter().copied())
            .unwrap();
        writer
            .f32(
                "families",
                &[3, 3],
                [1.0, 2.0, 2.0, 1.0, 1.0, 2.0, 1.0, 2.0, 2.0],
            )
            .unwrap();
        let path = writer.commit(&source).unwrap();
        let tensor = ProfileTensor::open(&path, source_identity(&path).unwrap(), 3, 3).unwrap();
        let geometry = super::Geometry {
            rows: 1,
            cols: 3,
            lat0: 0.0,
            lon0: 0.0,
            spacing: 1.0,
        };
        let adv_stencil = super::Stencil::new([0.0, 1.0], [0.0, 0.0], 1.0, 1, 3).unwrap();
        let (stat_p, stat_f) = super::sample_profiles(&tensor, &[adv_stencil], 3).unwrap();
        let (moved_p, moved_f) = super::advected_profiles(
            &tensor,
            &geometry,
            &[[0.0, 1.0]],
            &levels,
            stat_p,
            stat_f,
            -3_600.0,
        )
        .unwrap();
        assert_eq!(moved_f[0][1], 2);
        assert_eq!(moved_p[0][1][6], 0.0);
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
    if right < left
        || right > left + 1
        || right >= source.hours.len()
        || !weight.is_finite()
        || !(0.0..=1.0).contains(&weight)
        || (left == right && weight != 0.0)
    {
        return Err("invalid azimuth radar time interpolation".into());
    }

    let mut valid_stencils: Vec<(usize, usize, [f32; 2], Stencil)> = Vec::with_capacity(64);
    for bearing_idx in 0..16usize {
        let deg = bearing_idx as f64 * 22.5;
        for (ring_idx, &dist_km) in RADAR_RINGS_KM.iter().enumerate() {
            let (lat, lon) = crate::native::destination_point(point.lat, point.lon, deg, dist_km);
            if let Ok(stencil) = Stencil::new_bounded(
                [lat as f32, lon as f32],
                [geometry.lat0, geometry.lon0],
                geometry.spacing,
                geometry.rows,
                geometry.cols,
            ) {
                valid_stencils.push((bearing_idx, ring_idx, [lat as f32, lon as f32], stencil));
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
            .flat_map(|(_, _, _, s)| Stencil::cells(s))
            .collect();
        selected.sort_unstable();
        selected.dedup();
        let first = (weight < 1.0).then(|| open(left)).transpose()?;
        let second = (right != left && weight > 0.0)
            .then(|| open(right))
            .transpose()?;
        let first_values = first
            .as_ref()
            .map(|tensor| tensor.load_cells(&selected))
            .transpose()?;
        let second_values = second
            .as_ref()
            .map(|tensor| tensor.load_cells(&selected))
            .transpose()?;
        let first_families = first
            .as_ref()
            .map(|tensor| tensor.load_family_cells(&selected))
            .transpose()?;
        let second_families = second
            .as_ref()
            .map(|tensor| tensor.load_family_cells(&selected))
            .transpose()?;
        let left_values = first_values
            .as_deref()
            .or(second_values.as_deref())
            .ok_or("azimuth radar has no selected profile frame")?;
        let right_values = second_values
            .as_deref()
            .or(first_values.as_deref())
            .ok_or("azimuth radar has no selected profile frame")?;
        let left_family_values = first_families
            .as_deref()
            .or(second_families.as_deref())
            .ok_or("azimuth radar has no selected profile family frame")?;
        let right_family_values = second_families
            .as_deref()
            .or(first_families.as_deref())
            .ok_or("azimuth radar has no selected profile family frame")?;
        let frames = [left_values, right_values];
        let family_frames = [left_family_values, right_family_values];
        let coordinates: Vec<[f32; 2]> = valid_stencils.iter().map(|(_, _, c, _)| *c).collect();
        let sides: &[usize] = if weight <= 0.0 {
            &[0]
        } else if weight >= 1.0 {
            &[1]
        } else {
            &[0, 1]
        };
        let mut side_profiles: [Option<Vec<Vec<[f32; 24]>>>; 2] = [None, None];
        let mut side_families: [Option<Vec<Vec<u8>>>; 2] = [None, None];
        for &side in sides {
            let tensor = if side == 0 {
                first.as_ref().ok_or("missing left radar profile frame")?
            } else {
                second.as_ref().ok_or("missing right radar profile frame")?
            };
            let mut stationary = Vec::with_capacity(valid_stencils.len());
            let mut stationary_families = Vec::with_capacity(valid_stencils.len());
            for (_, _, _, stencil) in &valid_stencils {
                let remapped = stencil.remapped(|cell| selected.binary_search(&cell).unwrap());
                let profile = sample_profile_column(&remapped, levels.len(), frames[side])?;
                let fam_col = sample_family_column(
                    &remapped,
                    levels.len(),
                    frames[side],
                    family_frames[side],
                );
                stationary.push(profile);
                stationary_families.push(fam_col);
            }
            let seconds = if side == 0 {
                -sample[7].max(0.0)
            } else {
                sample[8].max(0.0)
            };
            let (advected, advected_families) = advected_profiles(
                tensor,
                geometry,
                &coordinates,
                levels,
                stationary,
                stationary_families,
                seconds,
            )?;
            side_profiles[side] = Some(advected);
            side_families[side] = Some(advected_families);
        }
        let mut bearing_inner_terrains: [Vec<(f32, f32)>; 16] =
            std::array::from_fn(|_| Vec::with_capacity(4));
        for (idx, (bearing_idx, ring_idx, _, _)) in valid_stencils.into_iter().enumerate() {
            let (profile, families) = if weight <= 0.0 {
                (
                    side_profiles[0]
                        .as_ref()
                        .ok_or("missing left radar profile result")?[idx]
                        .clone(),
                    side_families[0]
                        .as_ref()
                        .ok_or("missing left radar profile family result")?[idx]
                        .clone(),
                )
            } else if weight >= 1.0 {
                (
                    side_profiles[1]
                        .as_ref()
                        .ok_or("missing right radar profile result")?[idx]
                        .clone(),
                    side_families[1]
                        .as_ref()
                        .ok_or("missing right radar profile family result")?[idx]
                        .clone(),
                )
            } else {
                let lp = &side_profiles[0]
                    .as_ref()
                    .ok_or("missing left radar profile result")?[idx];
                let rp = &side_profiles[1]
                    .as_ref()
                    .ok_or("missing right radar profile result")?[idx];
                let lf = &side_families[0]
                    .as_ref()
                    .ok_or("missing left radar profile family result")?[idx];
                let rf = &side_families[1]
                    .as_ref()
                    .ok_or("missing right radar profile family result")?[idx];
                (
                    blend_radar_profiles(lp, rp, weight),
                    blend_profile_families(lp, lf, rp, rf, weight),
                )
            };
            let terrain_m = profile
                .iter()
                .find_map(|p| p[23].is_finite().then_some(p[23]))
                .unwrap_or(0.0);
            let dist_km = RADAR_RINGS_KM[ring_idx];
            let bearing_deg = bearing_idx as f64 * 22.5;
            let solar_elev_deg = f64::from(sample[0]);
            let az_delta = crate::native::angular_difference(bearing_deg, solar_azimuth_deg);
            let clip = radar_clip_context(
                point.elevation_m as f32,
                dist_km as f32,
                &bearing_inner_terrains[bearing_idx],
                solar_elev_deg,
                az_delta,
            );
            bearing_inner_terrains[bearing_idx].push((dist_km as f32, terrain_m));
            ring_metrics[bearing_idx * 4 + ring_idx] = radar_profile_metrics_with_families_clipped(
                levels,
                &profile,
                Some(&families),
                Some(clip),
            );
        }
        if let Some(first) = first {
            first.revalidate()?;
        }
        if let Some(second) = second {
            second.revalidate()?;
        }
    }

    if !has_complete_radar_coverage(&ring_metrics) {
        return Ok(Value::Null);
    }

    Ok(compute_radar_payload(solar_azimuth_deg, &ring_metrics))
}

fn blend_radar_profiles(left: &[[f32; 24]], right: &[[f32; 24]], weight: f32) -> Vec<[f32; 24]> {
    if weight <= 0.0 {
        return left.to_vec();
    }
    if weight >= 1.0 {
        return right.to_vec();
    }
    left.iter()
        .zip(right)
        .map(|(a, b)| {
            let mut row = [f32::NAN; 24];
            for field in 0..17 {
                row[field] = blend_profile_value(a[field], b[field], weight);
            }
            for cloud_family in 0..3 {
                let bf = 17 + cloud_family * 2;
                let tf = bf + 1;
                let (base, top) = blend_bounds_pair(a[bf], a[tf], b[bf], b[tf], weight);
                row[bf] = base;
                row[tf] = top;
            }
            row[23] = blend_profile_value(a[23], b[23], weight);
            row
        })
        .collect()
}

fn is_low_radar_row(level: f32, p: &[f32; 24], explicit_family: Option<u8>) -> bool {
    if let Some(fam) = explicit_family.filter(|&f| f <= 2) {
        return fam == 2;
    }
    let in_high = height_within_bounds(p[1], p[17], p[18]);
    let in_mid = height_within_bounds(p[1], p[19], p[20]);
    let in_low = height_within_bounds(p[1], p[21], p[22]);
    if in_low && !in_mid && !in_high {
        return true;
    }
    if (in_mid || in_high) && !in_low {
        return false;
    }
    level > 700.0
}

#[cfg_attr(not(test), allow(dead_code))]
fn radar_profile_metrics(levels: &[f32], profile: &[[f32; 24]]) -> Option<(f32, f32)> {
    radar_profile_metrics_with_families(levels, profile, None)
}

#[derive(Clone, Copy, Debug)]
struct RadarClipContext {
    min_visible_asl_m: f32,
    min_lit_asl_m: f32,
}

fn radar_clip_context(
    observer_elevation_m: f32,
    dist_km: f32,
    inner_terrains: &[(f32, f32)],
    solar_elev_deg: f64,
    az_delta_deg: f64,
) -> RadarClipContext {
    // Unified refracted effective Earth radius (7/6 R_E) shared across national.rs and cross_section.rs.
    let eff_radius_m = (crate::native::EFFECTIVE_VISUAL_EARTH_RADIUS_KM * 1000.0) as f32;
    let h_obs = if observer_elevation_m.is_finite() {
        observer_elevation_m.max(0.0)
    } else {
        0.0
    };
    let d_m = dist_km.max(0.0) * 1000.0;
    let d_hor_m = (2.0 * eff_radius_m * h_obs).sqrt();
    let mut min_visible_asl_m = if d_m > d_hor_m {
        let excess = d_m - d_hor_m;
        (excess * excess) / (2.0 * eff_radius_m)
    } else {
        0.0
    };
    for &(inner_km, inner_terrain_m) in inner_terrains {
        if !inner_terrain_m.is_finite() || inner_km <= 0.0 || inner_km >= dist_km {
            continue;
        }
        let d_in = inner_km * 1000.0;
        let slope = (inner_terrain_m - h_obs - (d_in * d_in) / (2.0 * eff_radius_m)) / d_in;
        let blocked_asl = h_obs + slope * d_m + (d_m * d_m) / (2.0 * eff_radius_m);
        min_visible_asl_m = min_visible_asl_m.max(blocked_asl);
    }
    let min_lit_asl_m = crate::native::required_illumination_height_m(
        f64::from(dist_km),
        solar_elev_deg,
        az_delta_deg,
    ) as f32;
    RadarClipContext {
        min_visible_asl_m: min_visible_asl_m.max(0.0),
        min_lit_asl_m: if min_lit_asl_m.is_finite() {
            min_lit_asl_m.max(0.0)
        } else {
            0.0
        },
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn radar_profile_metrics_with_families(
    levels: &[f32],
    profile: &[[f32; 24]],
    families: Option<&[u8]>,
) -> Option<(f32, f32)> {
    radar_profile_metrics_with_families_clipped(levels, profile, families, None)
}

fn radar_profile_metrics_with_families_clipped(
    levels: &[f32],
    profile: &[[f32; 24]],
    families: Option<&[u8]>,
    clip: Option<RadarClipContext>,
) -> Option<(f32, f32)> {
    let mut mid_high = 0.0_f32;
    let mut low = 0.0_f32;
    let mut has_mid_high_support = false;
    let mut has_low_support = false;
    let mut low_pressure_rows = 0usize;
    let mut below_terrain_low_rows = 0usize;
    for (idx, (lvl, p)) in levels.iter().zip(profile).enumerate() {
        let optics = crate::native::cloud::effective_profile(p);
        let above_terrain = p[1].is_finite() && p[23].is_finite() && p[1] > p[23] + 25.0;
        let is_low = is_low_radar_row(*lvl, p, families.and_then(|f| f.get(idx).copied()));
        if is_low {
            low_pressure_rows += 1;
            if p[1].is_finite() && p[23].is_finite() && p[1] <= p[23] + 25.0 {
                below_terrain_low_rows += 1;
            }
        }
        if !above_terrain || optics[4] <= 0.0 {
            continue;
        }
        let amount = optics[0];
        if !amount.is_finite() {
            continue;
        }
        if !is_low {
            has_mid_high_support = true;
            let visible_and_lit = clip.map_or(true, |c| {
                p[1] >= c.min_visible_asl_m && p[1] >= c.min_lit_asl_m
            });
            if visible_and_lit {
                mid_high = mid_high.max(amount);
            }
        } else {
            has_low_support = true;
            let visible = clip.map_or(true, |c| p[1] >= c.min_visible_asl_m);
            if visible {
                let opacity = optics[2];
                let effective_low = if opacity.is_finite() {
                    (amount * opacity).clamp(0.0, 1.0)
                } else {
                    amount
                };
                low = low.max(effective_low);
            }
        }
    }
    if !has_low_support && low_pressure_rows > 0 && below_terrain_low_rows == low_pressure_rows {
        has_low_support = true;
    }
    (has_mid_high_support && has_low_support)
        .then_some((mid_high.clamp(0.0, 1.0), low.clamp(0.0, 1.0)))
}

fn has_complete_radar_coverage(samples: &[Option<(f32, f32)>; 64]) -> bool {
    samples.iter().all(Option::is_some)
}

fn compute_radar_payload(solar_azimuth_deg: f64, samples: &[Option<(f32, f32)>; 64]) -> Value {
    if samples.iter().all(Option::is_none) {
        return Value::Null;
    }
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
        let canvas = if c_wt > 0.0 {
            (c_sum / c_wt).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let low_block = if b_wt > 0.0 {
            (b_sum / b_wt).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let diff = (deg - solar_azimuth_deg).rem_euclid(360.0);
        let ang_diff = diff.min(360.0 - diff);
        let sector = 0.20
            + 0.80 * (0.5 * (1.0 + (std::f64::consts::PI * (ang_diff / 135.0).min(1.0)).cos()));
        let score = (canvas * (1.0 - 0.65 * low_block) * sector).clamp(0.0, 1.0);
        if c_wt > 0.0 && b_wt > 0.0 && score > best_score {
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

    if best_score <= 0.0 {
        return Value::Null;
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
