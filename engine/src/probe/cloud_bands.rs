// Adapted from windy-plugin-fire-cloud-probe (MIT License).
// Copyright (c) 2026 SedimentaryCloud
// Attribution and license: third_party/windy-plugin-fire-cloud-probe-LICENSE.

use crate::probe::{overlap, thermo::SoundingLevel};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug)]
pub struct CloudBand {
    pub base_m: f64,
    pub top_m: f64,
    pub peak_pct: f64,
    pub mean_pct: f64,
    pub levels: usize,
}

pub fn detect_cloud_bands(levels: &[SoundingLevel]) -> Vec<CloudBand> {
    let mut rows: Vec<_> = levels
        .iter()
        .filter(|l| l.z_asl_m.is_finite() && l.cloud_pct.is_finite())
        .collect();
    rows.sort_by(|a, b| a.z_asl_m.total_cmp(&b.z_asl_m));
    if rows.len() < 2 {
        return Vec::new();
    }
    let bottom = rows[0].z_asl_m;
    let span = rows.last().unwrap().z_asl_m - bottom;
    if span <= 0.0 {
        return Vec::new();
    }
    let n = (span / 25.0).ceil().max(2.0) as usize;
    let clouds: Vec<_> = (0..=n)
        .map(|i| {
            value_at(&rows, bottom + span * i as f64 / n as f64, |l| l.cloud_pct).unwrap_or(0.0)
        })
        .collect();
    let mut raw = Vec::new();
    for (i, &peak) in clouds.iter().enumerate() {
        if peak < 1.0 || (i > 0 && peak < clouds[i - 1]) || (i < n && peak < clouds[i + 1]) {
            continue;
        }
        let threshold = (0.5 * peak).min(30.0);
        let (mut low, mut high) = (i, i);
        while low > 0 && clouds[low - 1] >= threshold {
            low -= 1;
        }
        while high < n && clouds[high + 1] >= threshold {
            high += 1;
        }
        raw.push(CloudBand {
            base_m: bottom + span * low as f64 / n as f64,
            top_m: bottom + span * high as f64 / n as f64,
            peak_pct: peak,
            mean_pct: clouds[low..=high].iter().sum::<f64>() / (high - low + 1) as f64,
            levels: high - low + 1,
        });
    }
    raw.sort_by(|a, b| a.base_m.total_cmp(&b.base_m));
    let mut merged: Vec<CloudBand> = Vec::new();
    for band in raw {
        if let Some(last) = merged
            .last_mut()
            .filter(|last| band.base_m <= last.top_m + 25.0)
        {
            last.top_m = last.top_m.max(band.top_m);
            last.peak_pct = last.peak_pct.max(band.peak_pct);
            let low = ((last.base_m - bottom) / span * n as f64).round() as usize;
            let high = ((last.top_m - bottom) / span * n as f64).round() as usize;
            last.levels = high - low + 1;
            last.mean_pct = clouds[low..=high].iter().sum::<f64>() / last.levels as f64;
        } else {
            merged.push(band);
        }
    }
    merged
}

fn value_at(rows: &[&SoundingLevel], z: f64, get: impl Fn(&SoundingLevel) -> f64) -> Option<f64> {
    if rows.len() < 2 || z < rows[0].z_asl_m || z > rows[rows.len() - 1].z_asl_m {
        return None;
    }
    let idx = rows
        .partition_point(|row| row.z_asl_m < z)
        .clamp(1, rows.len() - 1);
    let (lo, hi) = (rows[idx - 1], rows[idx]);
    if hi.z_asl_m <= lo.z_asl_m {
        return None;
    }
    let (a, b) = (get(lo), get(hi));
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    Some(a + (b - a) * (z - lo.z_asl_m) / (hi.z_asl_m - lo.z_asl_m))
}

pub fn vertical_cloud_cover(levels: &[SoundingLevel]) -> f64 {
    let mut rows: Vec<_> = levels
        .iter()
        .filter(|level| level.cloud_pct.is_finite() && level.z_asl_m.is_finite())
        .collect();
    rows.sort_by(|a, b| a.z_asl_m.total_cmp(&b.z_asl_m));
    let Some(first) = rows.first() else {
        return 0.0;
    };
    let mut path = overlap::TwoStateMarkov::stationary_start(first.cloud_pct / 100.0);
    let span = rows.last().unwrap().z_asl_m - first.z_asl_m;
    if span <= 0.0 {
        return (first.cloud_pct / 100.0).clamp(0.0, 1.0);
    }
    let n = (span / 25.0).ceil().max(2.0) as usize;
    let mut previous = first.cloud_pct / 100.0;
    for i in 1..=n {
        let z = first.z_asl_m + span * i as f64 / n as f64;
        let cloud = value_at(&rows, z, |l| l.cloud_pct).unwrap_or(0.0) / 100.0;
        let t = value_at(&rows, z, |l| l.t_c).unwrap_or(-19.0);
        let (lh, lv) = overlap::cloud_overlap_at(&DEFAULT_CLOUD_OVERLAP_POINTS, t);
        path.step(
            previous,
            cloud,
            0.0,
            span / n as f64 / 1000.0,
            lh,
            lv,
            overlap::cloud_extinction_per_km(&overlap::DEFAULT_CLOUD_PHASE_POINTS, t),
        );
        previous = cloud;
    }
    (1.0 - path.transmission()).clamp(0.0, 1.0)
}

pub const DEFAULT_CLOUD_OVERLAP_POINTS: [(f64, f64, f64); 5] =
    overlap::DEFAULT_CLOUD_OVERLAP_POINTS;

pub fn unstable_fraction(levels: &[SoundingLevel]) -> f64 {
    if levels.len() < 2 {
        return 0.0;
    }
    let mut rows: Vec<_> = levels
        .iter()
        .filter(|level| {
            level.z_asl_m.is_finite() && level.t_c.is_finite() && level.p_hpa.is_finite()
        })
        .collect();
    rows.sort_by(|a, b| a.z_asl_m.total_cmp(&b.z_asl_m));
    let mut unstable = 0.0;
    let mut sampled = 0.0;
    for pair in rows.windows(2) {
        let dz = pair[1].z_asl_m - pair[0].z_asl_m;
        if dz <= 0.0 {
            continue;
        }
        let environmental = (pair[0].t_c - pair[1].t_c) / dz;
        let steps = (dz / 100.0).ceil().max(1.0) as usize;
        for i in 0..steps {
            let f = (i as f64 + 0.5) / steps as f64;
            let moist_lapse = crate::probe::thermo::moist_lapse_rate_k_per_m(
                pair[0].t_c + (pair[1].t_c - pair[0].t_c) * f,
                pair[0].p_hpa + (pair[1].p_hpa - pair[0].p_hpa) * f,
            );
            sampled += 1.0;
            if environmental > moist_lapse {
                unstable += 1.0;
            }
        }
    }
    if sampled == 0.0 {
        0.0
    } else {
        unstable / sampled
    }
}

pub fn classify_cloud_genus(band: &CloudBand, instability: f64) -> (&'static str, &'static str) {
    let depth_km = (band.top_m - band.base_m).max(0.0) / 1000.0;
    if band.base_m >= 7000.0 {
        if depth_km < 0.8 {
            ("Ci", "cirrus")
        } else if depth_km < 1.8 {
            ("Cs", "cirrostratus")
        } else {
            ("Cc", "cirrocumulus")
        }
    } else if band.base_m >= 2500.0 {
        if band.mean_pct > 70.0 {
            ("As", "altostratus")
        } else {
            ("Ac", "altocumulus")
        }
    } else if band.mean_pct > 85.0 && depth_km > 2.0 {
        ("Ns", "nimbostratus")
    } else if instability > 0.45 && depth_km > 3.0 {
        ("Cb", "cumulonimbus")
    } else if band.base_m < 500.0 && depth_km < 0.6 {
        ("St", "stratus")
    } else if band.base_m < 1800.0 && depth_km <= 2.5 && band.mean_pct > 60.0 {
        ("Sc", "stratocumulus")
    } else if instability > 0.25 || depth_km > 1.6 {
        ("Cu", "cumulus")
    } else {
        ("Sc", "stratocumulus")
    }
}

pub fn bands_json(levels: &[SoundingLevel]) -> Value {
    let instability = unstable_fraction(levels);
    let mut valid: Vec<_> = levels
        .iter()
        .filter(|l| l.cloud_pct.is_finite() && l.z_asl_m.is_finite())
        .collect();
    valid.sort_by(|a, b| a.z_asl_m.total_cmp(&b.z_asl_m));
    let ground = levels.first().map_or(0.0, |l| l.z_asl_m - l.z_agl_m);
    let bands: Vec<_> = detect_cloud_bands(levels)
        .into_iter()
        .map(|band| {
            let n = ((band.top_m - band.base_m) / 25.0).ceil().max(1.0) as usize;
            let local: Vec<_> = (0..=n)
                .map(|i| {
                    let z = band.base_m + (band.top_m - band.base_m) * i as f64 / n as f64;
                    let mut level = (*valid[0]).clone();
                    level.z_asl_m = z;
                    level.t_c = value_at(&valid, z, |l| l.t_c).unwrap_or(f64::NAN);
                    level.p_hpa = value_at(&valid, z, |l| l.p_hpa).unwrap_or(f64::NAN);
                    level.cloud_pct = value_at(&valid, z, |l| l.cloud_pct).unwrap_or(0.0);
                    level
                })
                .collect();
            let instability = unstable_fraction(&local);
            let relative = CloudBand {
                base_m: band.base_m - ground,
                top_m: band.top_m - ground,
                ..band
            };
            let mean_finite = |pick: fn(&SoundingLevel) -> f64| -> f64 {
                let mut sum = 0.0;
                let mut count = 0usize;
                for v in local.iter().map(pick).filter(|v| v.is_finite()) {
                    sum += v;
                    count += 1;
                }
                if count > 0 {
                    sum / count as f64
                } else {
                    f64::NAN
                }
            };
            let mean_p = mean_finite(|l| l.p_hpa);
            let mean_t = mean_finite(|l| l.t_c);
            let family_base = if mean_p.is_finite() && mean_p <= 400.0 {
                relative.base_m.max(7000.0)
            } else if mean_p.is_finite() && mean_p <= 700.0 {
                relative.base_m.max(2500.0)
            } else {
                relative.base_m
            };
            let pressure_band = CloudBand {
                base_m: family_base,
                top_m: family_base + (relative.top_m - relative.base_m),
                ..relative
            };
            let (genus, genus_en) = if mean_t.is_finite()
                && mean_t < -30.0
                && relative.base_m < 500.0
                && relative.top_m - relative.base_m < 300.0
            {
                ("DD", "diamond dust")
            } else {
                classify_cloud_genus(&pressure_band, instability)
            };
        let adjusted = match genus {
            "St" if instability > 0.6 => "Cu",
            "St" if instability > 0.3 => "Sc",
            "Sc" if instability > 0.6 => "Cu",
            _ => genus,
        };
        json!({"base_asl_m":band.base_m,"top_asl_m":band.top_m,"peak_cloud_pct":band.peak_pct,
            "mean_cloud_pct":band.mean_pct,"sampled_levels":band.levels,"genus":adjusted,
            "genus_source":"firesky-wmo-plus-instability-override","base_genus":genus,"base_genus_en":genus_en,
            "genus_is_heuristic":true,
            "unstable_fraction":instability,"vertical_cloud_cover_pct":vertical_cloud_cover(&local)*100.0})
    }).collect();
    json!({"bands":bands,"vertical_cloud_cover_pct":vertical_cloud_cover(levels)*100.0,
        "unstable_fraction":instability})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::thermo::SoundingLevel;

    #[test]
    fn cloud_bands_merge_nearby_levels_and_tag_wmo_genus() {
        let levels: Vec<_> = [1000.0, 1400.0, 2000.0]
            .into_iter()
            .map(|height| SoundingLevel {
                p_hpa: 900.0,
                z_asl_m: height,
                z_agl_m: height,
                t_c: 8.0,
                td_c: 4.0,
                rh_pct: 80.0,
                cloud_pct: if height < 2000.0 { 70.0 } else { 0.0 },
                u_ms: 0.0,
                v_ms: 0.0,
                is_surface: false,
            })
            .collect();
        let bands = detect_cloud_bands(&levels);
        assert_eq!(bands.len(), 1);
        assert_eq!(classify_cloud_genus(&bands[0], 0.0).0, "Sc");
        assert!(vertical_cloud_cover(&levels) > 0.0);
        let deep = CloudBand {
            base_m: 1200.0,
            top_m: 5200.0,
            peak_pct: 78.0,
            mean_pct: 70.0,
            levels: 4,
        };
        assert_eq!(classify_cloud_genus(&deep, 0.55).0, "Cb");
        let single_peak = SoundingLevel {
            p_hpa: 850.0,
            z_asl_m: 1500.0,
            z_agl_m: 1500.0,
            t_c: 5.0,
            td_c: 3.0,
            rh_pct: 88.0,
            cloud_pct: 42.0,
            u_ms: 0.0,
            v_ms: 0.0,
            is_surface: false,
        };
        assert!((vertical_cloud_cover(&[single_peak]) - 0.42).abs() < 1e-9);
    }
}
