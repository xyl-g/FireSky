// Adapted from windy-plugin-fire-cloud-probe (MIT License).
// Copyright (c) 2026 SedimentaryCloud
// Attribution and license: third_party/windy-plugin-fire-cloud-probe-LICENSE.

use super::{overlap, palette, solar_spectrum, Mode};
use serde_json::{json, Value};

#[derive(Clone)]
struct SortedColumn {
    heights: Vec<f64>,
    pressures: Vec<f64>,
    cloud: Vec<f64>,
    temperature: Vec<f64>,
    liquid: Vec<f64>,
    ice: Vec<f64>,
}

impl SortedColumn {
    #[inline]
    fn interp(&self, values: &[f64], z: f64) -> Option<f64> {
        let len = self.heights.len();
        if len == 0 {
            return None;
        }
        let first_h = self.heights[0];
        let last_h = self.heights[len - 1];
        if z < first_h || z > last_h {
            return None;
        }
        if (z - first_h).abs() < 1e-6 {
            let v = values[0];
            return v.is_finite().then_some(v);
        }
        let hi = self.heights.partition_point(|&h| h < z).min(len - 1);
        let h1 = self.heights[hi];
        if (z - h1).abs() < 1e-6 {
            let v = values[hi];
            return v.is_finite().then_some(v);
        }
        if hi == 0 {
            let v = values[0];
            return v.is_finite().then_some(v);
        }
        let lo = hi - 1;
        let h0 = self.heights[lo];
        let v0 = values[lo];
        let v1 = values[hi];
        if !v0.is_finite() || !v1.is_finite() {
            return None;
        }
        let w = (z - h0) / (h1 - h0).max(1e-9);
        Some(v0 + (v1 - v0) * w)
    }
}

pub(crate) struct Section<'a> {
    pub value: &'a Value,
    pub distances: Vec<f64>,
    pub pressures: Vec<f64>,
    pub terrain: Vec<f64>,
    columns: Vec<SortedColumn>,
    max_height_m: f64,
}

impl<'a> Section<'a> {
    pub fn new(value: &'a Value) -> Result<Self, String> {
        let numbers = |key: &str| -> Result<Vec<f64>, String> {
            value[key]
                .as_array()
                .ok_or_else(|| format!("cross_section.{key} must be an array"))?
                .iter()
                .map(|v| {
                    v.as_f64()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| format!("invalid cross_section.{key}"))
                })
                .collect()
        };
        let distances = numbers("distances_km")?;
        let pressures = numbers("pressure_levels_hpa")?;
        let terrain = numbers("terrain_elevation_asl_m")?;
        if distances.is_empty()
            || distances.len() > 4096
            || pressures.is_empty()
            || pressures.len() > 256
            || distances.len() != terrain.len()
            || distances[0] != 0.0
            || *distances.last().unwrap() > 1000.0
            || distances.windows(2).any(|p| p[0] >= p[1])
            || pressures.iter().any(|p| *p <= 0.0 || *p > 1100.0)
            || pressures.windows(2).any(|p| p[0] >= p[1])
        {
            return Err("invalid cross-section distance/pressure/terrain axes".into());
        }
        if terrain.iter().any(|z| !(-1000.0..=10_000.0).contains(z)) {
            return Err("invalid terrain height".into());
        }
        for key in [
            "geopotential_height_asl_m",
            "temperature_c",
            "rh_percent",
            "cloud_fraction_percent",
            "u_wind_ms",
            "v_wind_ms",
        ] {
            let matrix = value["fields"][key]
                .as_array()
                .ok_or_else(|| format!("missing cross_section.fields.{key}"))?;
            if matrix.len() != distances.len()
                || matrix.iter().any(|row| {
                    row.as_array().is_none_or(|row| {
                        row.len() != pressures.len()
                            || row
                                .iter()
                                .any(|v| !v.is_null() && v.as_f64().is_none_or(|n| !n.is_finite()))
                    })
                })
            {
                return Err(format!("invalid cross_section.fields.{key} matrix"));
            }
            if key == "geopotential_height_asl_m"
                && matrix
                    .iter()
                    .flat_map(|row| row.as_array().unwrap())
                    .filter_map(Value::as_f64)
                    .any(|z| !(-1000.0..=60_000.0).contains(&z))
            {
                return Err("invalid profile height".into());
            }
        }
        for key in ["cloud_liquid_kg_kg", "cloud_ice_kg_kg"] {
            if !value["fields"][key].is_null()
                && value["fields"][key].as_array().is_none_or(|matrix| {
                    matrix.len() != distances.len()
                        || matrix.iter().any(|row| {
                            row.as_array().is_none_or(|row| {
                                row.len() != pressures.len()
                                    || row.iter().any(|v| {
                                        !v.is_null()
                                            && v.as_f64().is_none_or(|n| !n.is_finite() || n < 0.0)
                                    })
                            })
                        })
                })
            {
                return Err(format!("invalid cross_section.fields.{key} matrix"));
            }
        }

        // Pre-extract and height-sort every distance column once so tracing 56+
        // rays never touches serde_json or heap-allocates/sorts per step.
        let h_mat = value["fields"]["geopotential_height_asl_m"]
            .as_array()
            .unwrap();
        let c_mat = value["fields"]["cloud_fraction_percent"]
            .as_array()
            .unwrap();
        let t_mat = value["fields"]["temperature_c"].as_array().unwrap();
        let l_mat = value["fields"]["cloud_liquid_kg_kg"].as_array();
        let i_mat = value["fields"]["cloud_ice_kg_kg"].as_array();
        let mut columns = Vec::with_capacity(distances.len());
        let mut max_height_m = 0.0_f64;
        for col in 0..distances.len() {
            let h_row = h_mat[col].as_array().unwrap();
            let c_row = c_mat[col].as_array().unwrap();
            let t_row = t_mat[col].as_array().unwrap();
            let l_row = l_mat.and_then(|m| m[col].as_array());
            let i_row = i_mat.and_then(|m| m[col].as_array());
            let mut order: Vec<(f64, usize)> = h_row
                .iter()
                .enumerate()
                .filter_map(|(idx, v)| Some((v.as_f64()?, idx)))
                .collect();
            order.sort_by(|a, b| a.0.total_cmp(&b.0));
            if let Some(&(top_h, _)) = order.last() {
                max_height_m = max_height_m.max(top_h);
            }
            let n = order.len();
            let mut heights = Vec::with_capacity(n);
            let mut col_pressures = Vec::with_capacity(n);
            let mut cloud = Vec::with_capacity(n);
            let mut temperature = Vec::with_capacity(n);
            let mut liquid = Vec::with_capacity(n);
            let mut ice = Vec::with_capacity(n);
            for (h, idx) in order {
                heights.push(h);
                col_pressures.push(pressures[idx]);
                cloud.push(c_row[idx].as_f64().unwrap_or(f64::NAN));
                temperature.push(t_row[idx].as_f64().unwrap_or(f64::NAN));
                liquid.push(l_row.and_then(|r| r[idx].as_f64()).unwrap_or(f64::NAN));
                ice.push(i_row.and_then(|r| r[idx].as_f64()).unwrap_or(f64::NAN));
            }
            columns.push(SortedColumn {
                heights,
                pressures: col_pressures,
                cloud,
                temperature,
                liquid,
                ice,
            });
        }
        Ok(Self {
            value,
            distances,
            pressures,
            terrain,
            columns,
            max_height_m,
        })
    }

    #[inline]
    fn horizontal(&self, x: f64) -> Option<(usize, usize, f64)> {
        if x < 0.0 || x > *self.distances.last()? {
            return None;
        }
        let right = self
            .distances
            .partition_point(|v| *v < x)
            .min(self.distances.len() - 1);
        let left = right.saturating_sub(1);
        let w = if right == left {
            0.0
        } else {
            (x - self.distances[left]) / (self.distances[right] - self.distances[left])
        };
        Some((left, right, w))
    }

    #[inline]
    pub fn terrain_at(&self, x: f64) -> Option<f64> {
        let (a, b, w) = self.horizontal(x)?;
        Some(self.terrain[a] + (self.terrain[b] - self.terrain[a]) * w)
    }

    #[inline]
    fn column_value(&self, column: usize, z: f64, key: &str) -> Option<f64> {
        let col = &self.columns[column];
        match key {
            "cloud_fraction_percent" => col.interp(&col.cloud, z),
            "temperature_c" => col.interp(&col.temperature, z),
            "cloud_liquid_kg_kg" => col.interp(&col.liquid, z),
            "cloud_ice_kg_kg" => col.interp(&col.ice, z),
            "pressure_hpa" => col.interp(&col.pressures, z),
            _ => {
                let heights =
                    self.value["fields"]["geopotential_height_asl_m"][column].as_array()?;
                let values = self.value["fields"][key][column].as_array()?;
                let mut rows: Vec<_> = heights
                    .iter()
                    .enumerate()
                    .filter_map(|(i, h)| Some((h.as_f64()?, values[i].as_f64())))
                    .collect();
                rows.sort_by(|a, b| a.0.total_cmp(&b.0));
                let first = rows.first()?;
                let last = rows.last()?;
                if z < first.0 || z > last.0 {
                    return None;
                }
                if (z - first.0).abs() < 1e-6 {
                    return first.1;
                }
                for pair in rows.windows(2) {
                    if z <= pair[1].0 {
                        if (z - pair[1].0).abs() < 1e-6 {
                            return pair[1].1;
                        }
                        let w = (z - pair[0].0) / (pair[1].0 - pair[0].0).max(1e-9);
                        return Some(pair[0].1? + (pair[1].1? - pair[0].1?) * w);
                    }
                }
                last.1
            }
        }
    }

    #[inline]
    fn sample_horiz(
        &self,
        a: usize,
        b: usize,
        w: f64,
        z: f64,
        select: impl Fn(&SortedColumn) -> &[f64],
    ) -> Option<f64> {
        let ca = &self.columns[a];
        if w <= 0.0 {
            return ca.interp(select(ca), z);
        }
        let cb = &self.columns[b];
        if w >= 1.0 {
            return cb.interp(select(cb), z);
        }
        let lo = ca.interp(select(ca), z)?;
        let hi = cb.interp(select(cb), z)?;
        Some(lo + (hi - lo) * w)
    }

    pub fn field_at(&self, x: f64, z: f64, key: &str) -> Option<f64> {
        let (a, b, w) = self.horizontal(x)?;
        if w <= 0.0 {
            return self.column_value(a, z, key);
        }
        if w >= 1.0 {
            return self.column_value(b, z, key);
        }
        let (lo, hi) = (self.column_value(a, z, key)?, self.column_value(b, z, key)?);
        Some(lo + (hi - lo) * w)
    }

    #[inline]
    fn max_height(&self) -> f64 {
        self.max_height_m
    }
}

pub(crate) struct Ray {
    pub elevation: f64,
    pub points: Vec<[f64; 2]>,
    pub blocked: bool,
    pub tau_cloud: f64,
    pub intensity: [f64; 301],
    pub transmittance: [f64; 301],
    pub missing_cloud_samples: usize,
    pub model_top_exit: bool,
}

#[derive(Clone)]
pub(crate) struct Options {
    pub mode: Mode,
    pub base_m: f64,
    pub aod550: f64,
    pub scale_height_km: f64,
    pub angstrom: f64,
    pub polyline_step_km: f64,
    pub overlap: Vec<(f64, f64, f64)>,
    pub phase: Vec<(f64, f64)>,
}

pub(crate) fn angstrom_factors(angstrom: f64) -> [f64; 301] {
    std::array::from_fn(|i| (550.0 / (400.0 + i as f64)).powf(angstrom))
}

#[cfg(test)]
pub(crate) fn trace(section: &Section<'_>, elevation: f64, options: &Options) -> Ray {
    let factors = angstrom_factors(options.angstrom);
    trace_with_angstrom(section, elevation, options, &factors)
}

pub(crate) fn trace_with_angstrom(
    section: &Section<'_>,
    elevation: f64,
    options: &Options,
    angstrom_factors: &[f64; 301],
) -> Ray {
    let mut path = overlap::TwoStateMarkov::clear_start();
    let mut previous: Option<(f64, f64, Option<f64>)> = None;
    let mut rayleigh_mass = 0.0;
    let mut aerosol_mass = 0.0;
    let mut points = Vec::new();
    let mut blocked = false;
    let mut missing = 0;
    let mut model_top_exit = false;
    let top = section.max_height();
    let max_distance = *section.distances.last().unwrap();
    let steps = max_distance.ceil() as usize;
    let is_hybrid = options.mode == Mode::Hybrid;
    let ray_scale_m = if is_hybrid { 7500.0 } else { 8500.0 };
    let inv_ray_scale_m = 1.0 / ray_scale_m;
    let inv_ray_scale_km = 1000.0 * inv_ray_scale_m;
    let inv_aer_scale_m = 1.0 / (options.scale_height_km * 1000.0);
    let inv_aer_scale_km = 1.0 / options.scale_height_km;
    let terrain0 = section.terrain[0];

    for step in 0..=steps {
        let x = (step as f64).min(max_distance);
        let z = overlap::ray_height_m(x * 1000.0, elevation, options.base_m);
        let above_top = z > top;
        if !is_hybrid && above_top {
            model_top_exit = true;
            break;
        }
        if is_hybrid && above_top {
            model_top_exit = true;
        }
        let horiz = section.horizontal(x);
        let terrain = horiz
            .map(|(a, b, w)| section.terrain[a] + (section.terrain[b] - section.terrain[a]) * w)
            .unwrap_or(terrain0);
        if z < terrain {
            blocked = true;
            break;
        }
        if !above_top && (step == 0 || x % options.polyline_step_km < 1e-6 || step == steps) {
            points.push([x, (z * 10.0).round() / 10.0]);
        }
        let cloud = if above_top {
            None
        } else {
            horiz
                .and_then(|(a, b, w)| section.sample_horiz(a, b, w, z, |c| &c.cloud))
                .map(|v| (v / 100.0).clamp(0.0, 1.0))
        };
        if !above_top && cloud.is_none() {
            missing += 1;
        }
        if let Some((last_x, last_z, last_cloud)) = previous {
            let dx = x - last_x;
            let dz = (z - last_z) / 1000.0;
            let length = dx.hypot(dz);
            rayleigh_mass += (-z.max(0.0) * inv_ray_scale_m).exp() * length * inv_ray_scale_km;
            aerosol_mass +=
                (-(z - terrain).max(0.0) * inv_aer_scale_m).exp() * length * inv_aer_scale_km;
            if let (Some(c0), Some(c1)) = (last_cloud, cloud) {
                if is_hybrid || overlap::local_viewing_angle_deg(x, terrain0, z) <= 5.0 {
                    let (a, b, w) = horiz.unwrap();
                    let t = section
                        .sample_horiz(a, b, w, z, |c| &c.temperature)
                        .unwrap_or(-19.0);
                    let mut extinction = overlap::cloud_extinction_per_km(&options.phase, t);
                    if is_hybrid {
                        let liquid = section
                            .sample_horiz(a, b, w, z, |c| &c.liquid)
                            .unwrap_or(0.0)
                            .max(0.0);
                        let ice = section
                            .sample_horiz(a, b, w, z, |c| &c.ice)
                            .unwrap_or(0.0)
                            .max(0.0);
                        if liquid + ice > 0.0 {
                            if let Some(pressure) =
                                section.sample_horiz(a, b, w, z, |c| &c.pressures)
                            {
                                if let Some(physical) = crate::native::cloud::physical_optical_depth(
                                    pressure as f32,
                                    (t + 273.15) as f32,
                                    (c1 * 100.0) as f32,
                                    liquid as f32,
                                    ice as f32,
                                    1000.0,
                                ) {
                                    extinction = f64::from(physical);
                                }
                            }
                        }
                    }
                    let (lh, lv) = overlap::cloud_overlap_at(&options.overlap, t);
                    path.step(c0, c1, dx, dz, lh, lv, extinction);
                }
            }
        }
        previous = Some((x, z, cloud));
    }
    let tau_cloud = path.effective_tau();
    let mut intensity = [0.0; 301];
    let mut transmittance = [0.0; 301];
    if !blocked {
        let ozone_mass = if is_hybrid {
            if options.scale_height_km == crate::glow_spectrum::AEROSOL_SCALE_HEIGHT_KM {
                crate::glow_spectrum::airmass(elevation, options.base_m / 1000.0).2
            } else {
                crate::glow_spectrum::airmass_with_scale_height(
                    elevation,
                    options.base_m / 1000.0,
                    options.scale_height_km,
                )
                .2
            }
        } else {
            0.0
        };
        let ray_factors = &*palette::RAYLEIGH_FACTOR_400_700;
        let ozone_vert = &*palette::OZONE_VERTICAL_400_700;
        let ozone_fixed = &*palette::OZONE_CHAPPUIS_FIXED_400_700;
        let external = if !is_hybrid && model_top_exit {
            0.02
        } else {
            0.0
        };
        let ray_coeff = (if is_hybrid { 0.098 } else { 0.10 }) * rayleigh_mass + external;
        let aer_coeff = options.aod550 * aerosol_mass;
        for i in 0..301 {
            let ray_tau = ray_coeff * ray_factors[i];
            let aerosol_tau = aer_coeff * angstrom_factors[i];
            let ozone_tau = if is_hybrid {
                ozone_mass * ozone_vert[i]
            } else {
                ozone_fixed[i]
            };
            transmittance[i] = (-(ray_tau + aerosol_tau + ozone_tau + tau_cloud).min(745.0)).exp();
            intensity[i] = solar_spectrum::WEHRLI_1985_SPECTRUM_400_700_NM[i] * transmittance[i];
        }
    }
    Ray {
        elevation,
        points,
        blocked,
        tau_cloud,
        intensity,
        transmittance,
        missing_cloud_samples: missing,
        model_top_exit,
    }
}

impl Ray {
    pub fn summary(&self, mode: Mode) -> Value {
        let (hex, luminance) = super::palette::spectrum_color(&self.intensity, mode, 3.5);
        let points: Vec<_> = self
            .points
            .iter()
            .map(|p| {
                json!([
                    if p[0].fract() == 0.0 {
                        json!(p[0] as i64)
                    } else {
                        json!(p[0])
                    },
                    p[1].round() as i64
                ])
            })
            .collect();
        json!({"elevation_deg":(self.elevation*10000.0).round()/10000.0,"points":points,"terrain_blocked":self.blocked,
            "cloud_optical_depth":self.tau_cloud,"hex":hex,"luminance":luminance,
            "missing_cloud_samples":self.missing_cloud_samples,"model_top_exit":self.model_top_exit})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options(mode: Mode) -> Options {
        Options {
            mode,
            base_m: 5000.0,
            aod550: 0.15,
            scale_height_km: 1.4,
            angstrom: 1.3,
            polyline_step_km: 10.0,
            overlap: overlap::DEFAULT_CLOUD_OVERLAP_POINTS.to_vec(),
            phase: overlap::DEFAULT_CLOUD_PHASE_POINTS.to_vec(),
        }
    }
    #[test]
    fn no_cloud_extrapolation_and_terrain_stops_before_underground_point() {
        let mut value = super::super::test_section();
        let section = Section::new(&value).unwrap();
        assert!(section
            .field_at(0.0, 13000.0, "cloud_fraction_percent")
            .is_none());
        assert!(section
            .field_at(0.0, 0.0, "cloud_fraction_percent")
            .is_none());
        value["terrain_elevation_asl_m"] = json!(vec![9000.0; 41]);
        let section = Section::new(&value).unwrap();
        let ray = trace(&section, -2.0, &options(Mode::Hybrid));
        assert!(ray.blocked);
        assert!(ray.points.is_empty());
        assert!(ray.intensity.iter().all(|v| *v == 0.0));
    }
    #[test]
    fn physical_condensate_and_mode_top_exit_are_applied() {
        let clear = super::super::test_section();
        let section = Section::new(&clear).unwrap();
        let mut options = options(Mode::Hybrid);
        options.base_m = 8000.0;
        let baseline = trace(&section, -1.0, &options);
        let mut wet = clear.clone();
        wet["fields"]["cloud_liquid_kg_kg"] = json!(vec![[0.001; 3]; 41]);
        let section = Section::new(&wet).unwrap();
        let wet = trace(&section, -1.0, &options);
        assert!(wet.tau_cloud > baseline.tau_cloud);
        options.mode = Mode::SunsetbotCompat;
        let ray = trace(&Section::new(&clear).unwrap(), 5.0, &options);
        assert!(ray.model_top_exit);
        assert!(!ray.blocked);
        options.mode = Mode::Hybrid;
        let hybrid_exit = trace(&Section::new(&clear).unwrap(), 5.0, &options);
        assert!(hybrid_exit.model_top_exit);
        assert_eq!(hybrid_exit.missing_cloud_samples, 0);
        assert!(hybrid_exit.points.last().unwrap()[1] <= 12_000.0);
    }

    #[test]
    fn missing_layers_are_not_bridged_and_invalid_condensate_is_rejected() {
        let mut value = super::super::test_section();
        value["fields"]["cloud_fraction_percent"][0][1] = Value::Null;
        let section = Section::new(&value).unwrap();
        assert_eq!(
            section.field_at(0.0, 12000.0, "cloud_fraction_percent"),
            Some(30.0)
        );
        assert!(section
            .field_at(0.0, 8000.0, "cloud_fraction_percent")
            .is_none());
        value["fields"]["cloud_liquid_kg_kg"][0][1] = json!("invalid");
        assert!(Section::new(&value).is_err());
        value["fields"]["cloud_liquid_kg_kg"][0][1] = json!(-0.01);
        assert!(Section::new(&value).is_err());
    }
}
