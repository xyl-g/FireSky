// Adapted from windy-plugin-fire-cloud-probe (MIT License).
// Copyright (c) 2026 SedimentaryCloud
// Attribution and license: third_party/windy-plugin-fire-cloud-probe-LICENSE.

pub const EARTH_RADIUS_M: f64 = 6_371_000.0;

pub fn effective_earth_radius_m(height_m: f64) -> f64 {
    EARTH_RADIUS_M + 1_270_000.0 * (-height_m.max(0.0) / 14_000.0).exp()
}

pub fn ray_height_m(distance_m: f64, elevation_deg: f64, base_height_m: f64) -> f64 {
    if !distance_m.is_finite() || !elevation_deg.is_finite() || !base_height_m.is_finite() {
        return f64::NAN;
    }
    let radius = effective_earth_radius_m(base_height_m);
    let elevation = elevation_deg.to_radians();
    base_height_m + elevation.tan() * distance_m + distance_m.powi(2) / (2.0 * radius)
}

pub fn ray_vertex_km(elevation_deg: f64, base_height_m: f64) -> f64 {
    -effective_earth_radius_m(base_height_m) * elevation_deg.to_radians().tan() / 1000.0
}

pub fn horizon_distance_km(height_m: f64) -> f64 {
    if !height_m.is_finite() || height_m <= 0.0 {
        return 0.0;
    }
    let radius = effective_earth_radius_m(height_m);
    (2.0 * radius * height_m).sqrt() / 1000.0
}

pub fn max_vertex_elevation_deg(height_m: f64) -> f64 {
    if !height_m.is_finite() || height_m <= 0.0 {
        return 0.0;
    }
    let radius = effective_earth_radius_m(height_m);
    -(horizon_distance_km(height_m) * 1000.0 / radius)
        .atan()
        .to_degrees()
}

pub fn local_viewing_angle_deg(distance_km: f64, observer_m: f64, target_m: f64) -> f64 {
    if !distance_km.is_finite() || !observer_m.is_finite() || !target_m.is_finite() {
        return f64::NAN;
    }
    if distance_km <= 1e-9 {
        return if target_m >= observer_m { 90.0 } else { -90.0 };
    }
    (target_m - observer_m)
        .atan2(distance_km * 1000.0)
        .to_degrees()
}

pub const DEFAULT_CLOUD_OVERLAP_POINTS: [(f64, f64, f64); 5] = [
    (-80.0, 80.0, 2.0),
    (-59.0, 40.0, 2.0),
    (-38.0, 20.0, 2.0),
    (0.0, 20.0, 2.0),
    (10.0, 10.0, 2.0),
];

pub const DEFAULT_CLOUD_PHASE_POINTS: [(f64, f64); 6] = [
    (-80.0, 0.01),
    (-60.0, 0.1),
    (-55.0, 0.2),
    (-38.0, 1.0),
    (0.0, 15.0),
    (10.0, 15.0),
];

pub fn resolve_overlap_points(points: &[(f64, f64, f64)]) -> Vec<(f64, f64, f64)> {
    let mut result = Vec::<(f64, f64, f64)>::new();
    for &(temperature, horizontal, vertical) in points {
        if !temperature.is_finite() || !horizontal.is_finite() || !vertical.is_finite() {
            continue;
        }
        let point = (
            temperature.clamp(-100.0, 20.0),
            horizontal.clamp(1.0, 200.0),
            vertical.clamp(0.5, 20.0),
        );
        result.retain(|old| old.0 != point.0);
        result.push(point);
    }
    if result.is_empty() {
        result.extend(DEFAULT_CLOUD_OVERLAP_POINTS);
    }
    result.sort_by(|a, b| a.0.total_cmp(&b.0));
    result
}

pub fn resolve_phase_points(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut result = Vec::<(f64, f64)>::new();
    for &(temperature, extinction) in points {
        if !temperature.is_finite() || !extinction.is_finite() {
            continue;
        }
        let point = (temperature.clamp(-100.0, 20.0), extinction.clamp(0.0, 50.0));
        result.retain(|old| old.0 != point.0);
        result.push(point);
    }
    if result.is_empty() {
        result.extend(DEFAULT_CLOUD_PHASE_POINTS);
    }
    result.sort_by(|a, b| a.0.total_cmp(&b.0));
    result
}

pub fn cloud_overlap_at(points: &[(f64, f64, f64)], temperature_c: f64) -> (f64, f64) {
    let temperature_c = if temperature_c.is_finite() {
        temperature_c
    } else {
        -19.0
    };
    let Some(first) = points.first() else {
        return (20.0, 2.0);
    };
    if temperature_c <= first.0 {
        return (first.1, first.2);
    }
    for pair in points.windows(2) {
        if temperature_c <= pair[1].0 {
            let w = (temperature_c - pair[0].0) / (pair[1].0 - pair[0].0);
            return (
                pair[0].1 + (pair[1].1 - pair[0].1) * w,
                pair[0].2 + (pair[1].2 - pair[0].2) * w,
            );
        }
    }
    let last = points.last().unwrap();
    (last.1, last.2)
}

pub fn cloud_extinction_per_km(points: &[(f64, f64)], temperature_c: f64) -> f64 {
    let temperature_c = if temperature_c.is_finite() {
        temperature_c
    } else {
        -19.0
    };
    let Some(first) = points.first() else {
        return 0.0;
    };
    if temperature_c <= first.0 {
        return first.1;
    }
    for pair in points.windows(2) {
        if temperature_c <= pair[1].0 {
            let w = (temperature_c - pair[0].0) / (pair[1].0 - pair[0].0);
            return pair[0].1 + (pair[1].1 - pair[0].1) * w;
        }
    }
    points.last().unwrap().1
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    pub cloud_to_cloud: f64,
    pub clear_to_cloud: f64,
    pub cloud_to_clear: f64,
}

pub fn cloud_clear_transition(c0: f64, c1: f64, alpha: f64) -> Transition {
    let c0 = c0.clamp(0.0, 1.0);
    let c1 = c1.clamp(0.0, 1.0);
    let alpha = alpha.clamp(0.0, 1.0);
    let p11 = c0 * c1 + alpha * (c0.min(c1) - c0 * c1);
    if c0 >= 1.0 - 1e-9 {
        let clear_to_cloud = if c1 >= 1.0 - 1e-9 {
            1.0
        } else {
            (c1 * (1.0 - alpha)).clamp(0.0, 1.0)
        };
        let cloud_to_cloud = c1;
        return Transition {
            cloud_to_cloud,
            clear_to_cloud,
            cloud_to_clear: (1.0 - cloud_to_cloud).clamp(0.0, 1.0),
        };
    }
    if c0 <= 1e-9 {
        let cloud_to_cloud = if c1 <= 1e-9 {
            0.0
        } else {
            (c1 + alpha * (1.0 - c1)).clamp(0.0, 1.0)
        };
        return Transition {
            cloud_to_cloud,
            clear_to_cloud: c1,
            cloud_to_clear: (1.0 - cloud_to_cloud).clamp(0.0, 1.0),
        };
    }
    let cloud_to_cloud = (p11 / c0).clamp(0.0, 1.0);
    let cloud_to_clear = ((c0 - p11) / c0).clamp(0.0, 1.0);
    let clear_to_cloud = ((c1 - p11) / (1.0 - c0)).clamp(0.0, 1.0);
    Transition {
        cloud_to_cloud,
        clear_to_cloud,
        cloud_to_clear,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TwoStateMarkov {
    clear: f64,
    cloud: f64,
}

impl TwoStateMarkov {
    pub fn clear_start() -> Self {
        Self {
            clear: 1.0,
            cloud: 0.0,
        }
    }

    pub fn stationary_start(cloud_fraction: f64) -> Self {
        let cloud = cloud_fraction.clamp(0.0, 1.0);
        Self {
            clear: 1.0 - cloud,
            cloud,
        }
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        c0: f64,
        c1: f64,
        distance_km: f64,
        vertical_km: f64,
        lh_km: f64,
        lv_km: f64,
        extinction_per_km: f64,
    ) {
        let lh = lh_km.max(1e-6);
        let lv = lv_km.max(1e-6);
        let alpha = (-(distance_km.abs() / lh + vertical_km.abs() / lv)).exp();
        let attenuation = (-extinction_per_km.max(0.0) * distance_km.hypot(vertical_km)).exp();
        self.step_precomputed(c0, c1, alpha, attenuation);
    }

    #[inline]
    fn step_precomputed(&mut self, c0: f64, c1: f64, alpha: f64, attenuation: f64) {
        let transition = cloud_clear_transition(c0, c1, alpha);
        let next_clear =
            self.clear * (1.0 - transition.clear_to_cloud) + self.cloud * transition.cloud_to_clear;
        self.cloud = (self.clear * transition.clear_to_cloud
            + self.cloud * (1.0 - transition.cloud_to_clear))
            * attenuation;
        self.clear = next_clear;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step_uniform_subdivided(
        &mut self,
        c0: f64,
        c1: f64,
        distance_km: f64,
        vertical_km: f64,
        lh_km: f64,
        lv_km: f64,
        max_step_km: f64,
        extinction_per_km: f64,
    ) {
        let c0 = c0.clamp(0.0, 1.0);
        let c1 = c1.clamp(0.0, 1.0);
        let path_km = distance_km.hypot(vertical_km);
        if !path_km.is_finite() {
            return;
        }
        let ext = extinction_per_km.max(0.0);

        // Exact O(1) fast path for clear-air segments.
        if c0 <= 1e-9 && c1 <= 1e-9 {
            self.clear += self.cloud;
            self.cloud = 0.0;
            return;
        }
        // Exact O(1) fast path for overcast segments.
        if c0 >= 1.0 - 1e-9 && c1 >= 1.0 - 1e-9 {
            let total = self.clear + self.cloud;
            self.clear = 0.0;
            self.cloud = if ext > 0.0 && path_km > 0.0 {
                total * (-ext * path_km).exp()
            } else {
                total
            };
            return;
        }

        let count = (path_km / max_step_km.max(1e-6)).ceil().max(1.0) as usize;
        let inv_count = 1.0 / count as f64;
        let lh = lh_km.max(1e-6);
        let lv = lv_km.max(1e-6);
        let alpha = (-(distance_km.abs() / lh + vertical_km.abs() / lv) * inv_count).exp();
        let attenuation = (-ext * path_km * inv_count).exp();

        // Exact O(log count) matrix exponentiation for uniform partial-cloud segments.
        if (c0 - c1).abs() <= 1e-12 {
            let transition = cloud_clear_transition(c0, c0, alpha);
            let mut m = [
                1.0 - transition.clear_to_cloud,
                transition.cloud_to_clear,
                transition.clear_to_cloud * attenuation,
                (1.0 - transition.cloud_to_clear) * attenuation,
            ];
            let mut clear = self.clear;
            let mut cloud = self.cloud;
            let mut n = count;
            while n > 0 {
                if (n & 1) != 0 {
                    let next_clear = m[0] * clear + m[1] * cloud;
                    let next_cloud = m[2] * clear + m[3] * cloud;
                    clear = next_clear;
                    cloud = next_cloud;
                }
                n >>= 1;
                if n > 0 {
                    m = [
                        m[0] * m[0] + m[1] * m[2],
                        m[0] * m[1] + m[1] * m[3],
                        m[2] * m[0] + m[3] * m[2],
                        m[2] * m[1] + m[3] * m[3],
                    ];
                }
            }
            self.clear = clear;
            self.cloud = cloud;
            return;
        }

        // General linear ramp: loop invariants alpha and attenuation are hoisted.
        let mut previous = c0;
        let dc = c1 - c0;
        for index in 1..=count {
            let current = c0 + dc * (index as f64 * inv_count);
            self.step_precomputed(previous, current, alpha, attenuation);
            previous = current;
        }
    }

    pub fn transmission(&self) -> f64 {
        (self.clear + self.cloud).clamp(0.0, 1.0)
    }

    pub fn effective_tau(&self) -> f64 {
        (-self.transmission().max((-700.0_f64).exp()).ln()).min(700.0)
    }

    pub fn cloud_probability(&self) -> f64 {
        self.cloud
    }
}

pub fn isa_temperature_c(height_msl_m: f64) -> f64 {
    (15.0 - 6.5 * (height_msl_m / 1000.0).clamp(0.0, 11.0)).max(-56.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_radius_matches_reference_heights() {
        for (height_km, expected_km) in
            [(0.2, 7623.0), (2.0, 7471.9), (10.0, 6992.7), (14.0, 6838.2)]
        {
            let actual = effective_earth_radius_m(height_km * 1000.0) / 1000.0;
            assert!((actual - expected_km).abs() < 0.2, "{height_km}: {actual}");
        }
    }

    #[test]
    fn markov_transmission_is_bounded_and_tau_is_finite() {
        let mut path = TwoStateMarkov::stationary_start(0.5);
        path.step_uniform_subdivided(0.5, 0.8, 100.0, 2.0, 20.0, 2.0, 1.0, 5.0);
        assert!((0.0..=1.0).contains(&path.transmission()));
        assert!(path.effective_tau().is_finite() && path.effective_tau() <= 700.0);
    }

    #[test]
    fn subdivided_fast_paths_match_naive_substepping_to_machine_precision() {
        let cases = [
            (0.0, 0.0, 28.0, 0.4, 20.0, 2.0, 15.0),
            (1.0, 1.0, 28.0, 0.4, 20.0, 2.0, 15.0),
            (0.35, 0.35, 35.0, 0.8, 40.0, 2.0, 1.0),
            (0.1, 0.85, 28.0, 0.5, 20.0, 2.0, 5.0),
            (0.9, 0.0, 24.0, -0.3, 10.0, 2.0, 12.0),
            (1.0, 0.0, 25.0, 0.2, 20.0, 2.0, 15.0),
            (0.0, 1.0, 25.0, 0.2, 20.0, 2.0, 15.0),
        ];
        for (c0, c1, dist, vert, lh, lv, ext) in cases {
            for start in [
                TwoStateMarkov::clear_start(),
                TwoStateMarkov::stationary_start(0.4),
            ] {
                let mut fast = start;
                fast.step_uniform_subdivided(c0, c1, dist, vert, lh, lv, 1.0, ext);

                let mut naive = start;
                let count = (dist.hypot(vert) / 1.0).ceil().max(1.0) as usize;
                let mut prev = c0;
                for i in 1..=count {
                    let cur = c0 + (c1 - c0) * (i as f64 / count as f64);
                    naive.step(
                        prev,
                        cur,
                        dist / count as f64,
                        vert / count as f64,
                        lh,
                        lv,
                        ext,
                    );
                    prev = cur;
                }
                assert!(
                    (fast.transmission() - naive.transmission()).abs() < 1e-12,
                    "c0={c0} c1={c1}: fast={} naive={}",
                    fast.transmission(),
                    naive.transmission()
                );
                assert!(
                    (fast.cloud_probability() - naive.cloud_probability()).abs() < 1e-12,
                    "cloud prob mismatch c0={c0} c1={c1}"
                );
            }
        }
    }

    #[test]
    fn boundary_transitions_preserve_probability_and_clear_air_releases_ghost_cloud() {
        for (c0, c1) in [
            (0.0, 0.0),
            (0.0, 0.5),
            (0.0, 1.0),
            (1.0, 0.0),
            (1.0, 0.5),
            (1.0, 1.0),
        ] {
            for alpha in [0.0, 0.5, 1.0] {
                let tr = cloud_clear_transition(c0, c1, alpha);
                assert!(
                    (tr.cloud_to_cloud + tr.cloud_to_clear - 1.0).abs() < 1e-12,
                    "c0={c0} c1={c1} alpha={alpha}: {tr:?}"
                );
            }
        }

        // Stepping from overcast (1.0) into clear air (0.0) must not trap clear_start flux in cloud.
        let mut exit = TwoStateMarkov::clear_start();
        exit.step(1.0, 0.0, 1.0, 0.0, 20.0, 2.0, 15.0);
        assert!(exit.transmission() > 0.99, "got {}", exit.transmission());

        // Clear-air segments release residual cloud probability instead of attenuating forever.
        let mut clear = TwoStateMarkov::stationary_start(0.5);
        clear.step_uniform_subdivided(0.0, 0.0, 50.0, 0.0, 20.0, 2.0, 1.0, 15.0);
        assert_eq!(clear.cloud_probability(), 0.0);
        assert_eq!(clear.transmission(), 1.0);
    }
}
