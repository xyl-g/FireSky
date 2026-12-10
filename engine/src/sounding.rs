//! Optional meteorological arrays kept outside the fixed scoring profile.
use crate::{native::gfs::GfsGrid, tensor_bundle::BundleWriter};

pub(crate) fn enabled(configured: Option<bool>, point_default: bool) -> bool {
    configured.unwrap_or_else(|| {
        match std::env::var("FIRESKY_INCLUDE_SOUNDING_LEVELS").as_deref() {
            Ok("1" | "true" | "on") => true,
            Ok("0" | "false" | "off") => false,
            _ => point_default,
        }
    })
}

#[derive(Default)]
pub(crate) struct Arrays {
    pub surface: Option<Vec<f32>>,
    pub levels_hpa: Vec<i32>,
    pub extra: Vec<f32>,
}

impl Arrays {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn from_grid(grid: &GfsGrid, extra_levels: &[i32]) -> Self {
        Self::from_grid_with_rh_reference(
            grid,
            extra_levels,
            crate::native::cloud::RhReference::Water,
        )
    }

    pub fn from_grid_with_rh_reference(
        grid: &GfsGrid,
        extra_levels: &[i32],
        rh_reference: crate::native::cloud::RhReference,
    ) -> Self {
        let resolve_slices = |kind: &str, level: i32, names: &[&str]| -> Vec<&[f32]> {
            names
                .iter()
                .filter_map(|name| {
                    grid.fields
                        .get(&(kind.into(), level, (*name).into()))
                        .map(Vec::as_slice)
                })
                .collect()
        };
        let pick = |slices: &[&[f32]], cell: usize| -> f32 {
            slices
                .iter()
                .map(|values| values[cell])
                .find(|v| v.is_finite())
                .unwrap_or(f32::NAN)
        };
        let cells = grid.latitudes.len();
        let surface_slices = [
            resolve_slices("surface", 0, &["sp", "pres"]),
            resolve_slices("heightAboveGround", 2, &["2t", "t"]),
            resolve_slices("heightAboveGround", 2, &["2d", "dpt"]),
            resolve_slices("heightAboveGround", 10, &["10u", "u"]),
            resolve_slices("heightAboveGround", 10, &["10v", "v"]),
        ];
        let surface = if surface_slices.iter().any(|s| !s.is_empty()) {
            let mut values = Vec::with_capacity(cells * 5);
            let mut any_finite = false;
            for cell in 0..cells {
                for slices in &surface_slices {
                    let v = pick(slices, cell);
                    any_finite |= v.is_finite();
                    values.push(v);
                }
            }
            any_finite.then_some(values)
        } else {
            None
        };
        let mut levels_hpa = Vec::new();
        let mut extra_slices: Vec<[Option<&[f32]>; 5]> = Vec::new();
        for &pressure in extra_levels {
            let row = ["gh", "t", "r", "u", "v"].map(|name| {
                grid.fields
                    .get(&("isobaricInhPa".into(), pressure, name.into()))
                    .map(Vec::as_slice)
            });
            if row.iter().any(Option::is_some) {
                levels_hpa.push(pressure);
                extra_slices.push(row);
            }
        }
        let mut extra = Vec::with_capacity(cells * levels_hpa.len() * 5);
        if !extra_slices.is_empty() {
            for cell in 0..cells {
                for row in &extra_slices {
                    let temp_k = row[1].map_or(f32::NAN, |s| s[cell]);
                    for (col, slice) in row.iter().enumerate() {
                        let raw = slice.map_or(f32::NAN, |s| s[cell]);
                        let v = if col == 2
                            && raw.is_finite()
                            && temp_k.is_finite()
                            && rh_reference != crate::native::cloud::RhReference::Water
                        {
                            crate::native::cloud::normalize_rh_to_water(raw, temp_k, rh_reference)
                        } else {
                            raw
                        };
                        extra.push(if v.is_finite() { v } else { f32::NAN });
                    }
                }
            }
        }
        Self {
            surface,
            levels_hpa,
            extra,
        }
    }

    pub fn write(&self, writer: &mut BundleWriter, cells: usize) -> Result<(), String> {
        if let Some(surface) = &self.surface {
            writer.f32(
                "sounding_surface",
                &[cells as u64, 5],
                surface.iter().copied(),
            )?;
        }
        if !self.levels_hpa.is_empty() {
            writer.f32(
                "sounding_extra_levels_hpa",
                &[self.levels_hpa.len() as u64],
                self.levels_hpa.iter().map(|&v| v as f32),
            )?;
            writer.f32(
                "sounding_extra",
                &[cells as u64, self.levels_hpa.len() as u64, 5],
                self.extra.iter().copied(),
            )?;
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn origin_json(
    core: &[[f32; 24]],
    core_pressures: &[f32],
    terrain_m: f64,
    stencil: &crate::native::profile_diagnostics::Stencil,
    cells: &[usize],
    left: Option<&Arrays>,
    right: Option<&Arrays>,
    weight: f32,
) -> serde_json::Value {
    use serde_json::{json, Value};
    let sample = |data: Option<&Arrays>, pressure: Option<i32>, field: usize| -> f64 {
        let Some(data) = data else {
            return f64::NAN;
        };
        let values = match pressure {
            None => data.surface.as_deref(),
            Some(_) => Some(data.extra.as_slice()),
        };
        let Some(values) = values else {
            return f64::NAN;
        };
        let level = pressure.and_then(|p| data.levels_hpa.iter().position(|value| *value == p));
        if pressure.is_some() && level.is_none() {
            return f64::NAN;
        }
        let width = if pressure.is_none() {
            5
        } else {
            data.levels_hpa.len() * 5
        };
        let offset = level.unwrap_or(0) * 5 + field;
        let mut sum = 0.0;
        for (cell, spatial_weight) in stencil.cells().into_iter().zip(stencil.weights()) {
            if spatial_weight <= 0.0 {
                continue;
            }
            let Ok(index) = cells.binary_search(&cell) else {
                return f64::NAN;
            };
            let Some(&raw) = values.get(index * width + offset) else {
                return f64::NAN;
            };
            let value = f64::from(raw);
            if !value.is_finite() {
                return f64::NAN;
            }
            sum += value * f64::from(spatial_weight);
        }
        sum
    };
    let blend = |pressure, field| {
        if weight <= 0.0 {
            sample(left, pressure, field)
        } else if weight >= 1.0 {
            sample(right, pressure, field)
        } else {
            let (a, b) = (
                sample(left, pressure, field),
                sample(right, pressure, field),
            );
            if a.is_finite() && b.is_finite() {
                a + (b - a) * f64::from(weight)
            } else {
                f64::NAN
            }
        }
    };
    let surface: [f64; 5] = std::array::from_fn(|field| blend(None, field));
    let pressure_pa = surface[0];
    let pressure_valid = pressure_pa.is_finite() && (10_000.0..=120_000.0).contains(&pressure_pa);
    let above_ground = |p: f64| !pressure_valid || p * 100.0 <= pressure_pa - 50.0;
    let mut pressures = std::collections::BTreeMap::<i32, Value>::new();
    let level = |p: f64, z: f64, t: f64, rh: f64, cloud: f64, u: f64, v: f64| {
        json!({"p_hpa":p,"z_asl_m":z,"z_agl_m":z-terrain_m,"t_c":t,
            "td_c":if t.is_finite() && rh.is_finite() {crate::probe::thermo::dewpoint_from_temperature_rh_c(t,rh)} else {f64::NAN},
            "rh_pct":rh,"cloud_pct":cloud,"u_ms":u,"v_ms":v,"is_surface":false})
    };
    let extra_pressures: std::collections::BTreeSet<_> = left
        .into_iter()
        .chain(right)
        .flat_map(|data| data.levels_hpa.iter().copied())
        .collect();
    for p in extra_pressures {
        let z = blend(Some(p), 0);
        let t = blend(Some(p), 1) - 273.15;
        if above_ground(f64::from(p)) && z.is_finite() && z >= terrain_m && t.is_finite() {
            pressures.insert(
                p,
                level(
                    f64::from(p),
                    z,
                    t,
                    blend(Some(p), 2),
                    f64::NAN,
                    blend(Some(p), 3),
                    blend(Some(p), 4),
                ),
            );
        }
    }
    for (row, &p) in core.iter().zip(core_pressures) {
        let (z, t) = (f64::from(row[1]), f64::from(row[2]) - 273.15);
        if above_ground(f64::from(p)) && z.is_finite() && z >= terrain_m && t.is_finite() {
            pressures.insert(
                p as i32,
                level(
                    f64::from(p),
                    z,
                    t,
                    f64::from(row[0]),
                    f64::from(row[6]),
                    f64::from(row[4]),
                    f64::from(row[5]),
                ),
            );
        }
    }
    // Allow slight GRIB2/interpolation supersaturation (d2m up to t2m + 1 K)
    // and clamp dewpoint to temperature so saturated fog/rain keeps surface anchor.
    let has_surface = pressure_valid
        && (150.0..=350.0).contains(&surface[1])
        && (120.0..=surface[1] + 1.0).contains(&surface[2]);
    let has_wind = has_surface && surface[3..].iter().all(|v| v.is_finite());
    let mut rows: Vec<Value> = Vec::with_capacity(pressures.len() + usize::from(has_surface));
    let mut min_next_z = if has_surface {
        let t_c = surface[1] - 273.15;
        let td_c = surface[2].min(surface[1]) - 273.15;
        let rh = (100.0 * crate::probe::thermo::saturation_vapor_pressure_pa(td_c)
            / crate::probe::thermo::saturation_vapor_pressure_pa(t_c))
        .clamp(0.0, 100.0);
        rows.push(
            json!({"p_hpa":pressure_pa/100.0,"z_asl_m":terrain_m,"z_agl_m":0.0,
            "t_c":t_c,"td_c":td_c,"rh_pct":rh,"cloud_pct":Value::Null,
            "u_ms":surface[3],"v_ms":surface[4],"is_surface":true}),
        );
        terrain_m + 1.0
    } else {
        f64::NEG_INFINITY
    };
    for (_, row) in pressures.into_iter().rev() {
        let Some(z) = row["z_asl_m"].as_f64() else {
            continue;
        };
        if z <= min_next_z {
            continue;
        }
        min_next_z = z;
        rows.push(row);
    }
    let full = has_surface
        && rows
            .iter()
            .skip(1)
            .any(|row| row["p_hpa"].as_f64().is_some_and(|p| p > 925.0))
        && rows
            .iter()
            .skip(1)
            .any(|row| row["p_hpa"].as_f64().is_some_and(|p| p <= 150.0));
    json!({"completeness":if full {"full-skewt"} else if has_surface {"surface-anchored"} else {"core-only"},
        "has_surface":has_surface,"has_10m_wind":has_wind,"surface_pressure_hpa":if pressure_valid {Some(pressure_pa/100.0)} else {None},
        "pressure_levels_hpa":rows.iter().map(|row|row["p_hpa"].clone()).collect::<Vec<_>>(),"levels":rows})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{derivation, profile_diagnostics::Stencil};

    #[test]
    fn sounding_extras_do_not_change_fixed_scoring_profiles() {
        let mut grid = GfsGrid::new(vec![30.0], vec![120.0]);
        for &p in &crate::native::gfs::PRESSURE_LEVELS {
            for (name, value) in [
                ("gh", 44000.0 * (1.0 - (p as f32 / 1013.25).powf(0.19))),
                ("t", 250.0),
                ("r", 80.0),
                ("tcc", 30.0),
                ("u", 5.0),
                ("v", 2.0),
                ("w", 0.0),
            ] {
                grid.insert(("isobaricInhPa".into(), p, name.into()), vec![value])
                    .unwrap();
            }
        }
        grid.insert(("surface".into(), 0, "orog".into()), vec![0.0])
            .unwrap();
        let before = derivation::derive(&derivation::RawGrid::from_gfs(&grid).unwrap()).unwrap();
        for &p in &crate::native::gfs::SOUNDING_EXTRA_LEVELS {
            for (name, value) in [
                ("gh", 1000.0),
                ("t", 280.0),
                ("r", 90.0),
                ("u", 8.0),
                ("v", 3.0),
            ] {
                grid.insert(("isobaricInhPa".into(), p, name.into()), vec![value])
                    .unwrap();
            }
        }
        grid.insert(("surface".into(), 0, "sp".into()), vec![101000.0])
            .unwrap();
        grid.insert(("heightAboveGround".into(), 2, "2t".into()), vec![293.0])
            .unwrap();
        let after = derivation::derive(&derivation::RawGrid::from_gfs(&grid).unwrap()).unwrap();
        assert_eq!(before.levels, after.levels);
        for (a, b) in before
            .profiles
            .iter()
            .flatten()
            .zip(after.profiles.iter().flatten())
        {
            assert_eq!(a.to_bits(), b.to_bits());
        }
        for (a, b) in before
            .columns
            .iter()
            .flatten()
            .zip(after.columns.iter().flatten())
        {
            assert_eq!(a.to_bits(), b.to_bits());
        }
        let sounding = Arrays::from_grid(&grid, &crate::native::gfs::SOUNDING_EXTRA_LEVELS);
        assert_eq!(sounding.levels_hpa.len(), 6);
        assert_eq!(sounding.surface.unwrap()[1], 293.0);
        assert_eq!(derivation::PROFILE_FIELDS, 24);
    }

    #[test]
    fn origin_spatial_temporal_blend_filters_highland_and_preserves_core_priority() {
        let stencil = Stencil::new([0.5, 0.5], [0.0, 0.0], 1.0, 2, 2).unwrap();
        let data = |temp: f32| Arrays {
            surface: Some(
                (0..4)
                    .flat_map(|_| [80000.0, temp, temp - 5.0, 2.0, 3.0])
                    .collect(),
            ),
            levels_hpa: vec![100, 150, 700, 1000],
            extra: (0..4)
                .flat_map(|_| {
                    [
                        16000.0, 210.0, 60.0, 30.0, 0.0, 14000.0, 215.0, 65.0, 25.0, 0.0, 3200.0,
                        280.0, 75.0, 5.0, 2.0, 100.0, 290.0, 80.0, 2.0, 1.0,
                    ]
                })
                .collect(),
        };
        let (left, right) = (data(285.0), data(295.0));
        let mut row = [f32::NAN; 24];
        row[1] = 3300.0;
        row[2] = 275.0;
        row[0] = 70.0;
        row[4] = 9.0;
        row[5] = 4.0;
        let result = origin_json(
            &[row, row],
            &[700.0, 925.0],
            2500.0,
            &stencil,
            &[0, 1, 2, 3],
            Some(&left),
            Some(&right),
            0.5,
        );
        assert_eq!(result["completeness"], "surface-anchored");
        let rows = result["levels"].as_array().unwrap();
        assert_eq!(rows[0]["t_c"].as_f64().unwrap(), 290.0 - 273.15);
        assert!(rows.iter().all(|l| l["p_hpa"].as_f64().unwrap() <= 800.0));
        assert_eq!(rows[1]["z_asl_m"].as_f64().unwrap(), 3300.0);
        let endpoint = origin_json(
            &[row],
            &[700.0],
            2500.0,
            &stencil,
            &[0, 1, 2, 3],
            Some(&left),
            None,
            0.0,
        );
        assert!(endpoint["has_surface"].as_bool().unwrap());
        let missing = origin_json(
            &[row],
            &[700.0],
            2500.0,
            &stencil,
            &[0, 1, 2, 3],
            Some(&left),
            None,
            0.5,
        );
        assert!(!missing["has_surface"].as_bool().unwrap());
        let legacy = origin_json(
            &[row],
            &[700.0],
            2500.0,
            &stencil,
            &[0, 1, 2, 3],
            None,
            None,
            0.0,
        );
        assert_eq!(legacy["completeness"], "core-only");
    }

    #[test]
    fn ecmwf_extra_levels_normalize_mixed_or_ice_rh_to_water() {
        let mut grid = GfsGrid::new(vec![30.0], vec![120.0]);
        grid.insert(("isobaricInhPa".into(), 150, "gh".into()), vec![14_000.0])
            .unwrap();
        grid.insert(("isobaricInhPa".into(), 150, "t".into()), vec![213.15])
            .unwrap();
        grid.insert(("isobaricInhPa".into(), 150, "r".into()), vec![80.0])
            .unwrap();
        let ec = Arrays::from_grid_with_rh_reference(
            &grid,
            &[150],
            crate::native::cloud::RhReference::MixedOrIce,
        );
        let water_rh = ec.extra[2];
        assert!(
            water_rh > 40.0 && water_rh < 50.0,
            "expected -60C 80% ice-RH to normalize near 44.7% over water, got {water_rh}"
        );
    }
}
