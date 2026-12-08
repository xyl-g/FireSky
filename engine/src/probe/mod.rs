// Adapted from windy-plugin-fire-cloud-probe (MIT License).
// Copyright (c) 2026 SedimentaryCloud
// Attribution and license: third_party/windy-plugin-fire-cloud-probe-LICENSE.

pub mod cloud_bands;
pub mod habits;
pub mod overlap;
mod palette;
mod ray_trace;
pub mod solar_spectrum;
pub mod thermo;

use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Hybrid,
    SunsetbotCompat,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Params {
    cross_section: Option<Value>,
    cross_section_params: Option<crate::cross_section::Params>,
    #[serde(default)]
    mode: Mode,
    cloud_base_asl_m: Option<f64>,
    solar_elevation_deg: Option<f64>,
    aod550: Option<f64>,
    aerosol_scale_height_km: Option<f64>,
    angstrom_exponent: Option<f64>,
    #[serde(default)]
    cloud_overlap_points: Vec<(f64, f64, f64)>,
    #[serde(default)]
    cloud_phase_points: Vec<(f64, f64)>,
    custom_parcel: Option<CustomParcel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CustomParcel {
    p_hpa: f64,
    t_c: f64,
}

fn fan_times(section: &Value, elevations: &[f64]) -> Vec<Option<String>> {
    use chrono::{DateTime, Duration, Utc};
    let Some(anchor) = section["valid_time_local"]
        .as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
    else {
        return vec![None; elevations.len()];
    };
    let (Some(lat), Some(lon)) = (
        section["observer"]["lat"].as_f64(),
        section["observer"]["lon"].as_f64(),
    ) else {
        return vec![None; elevations.len()];
    };
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return vec![None; elevations.len()];
    }
    let point = crate::astronomy::Point {
        lat,
        lon,
        elevation_m: section["observer"]["elevation_asl_m"]
            .as_f64()
            .unwrap_or(0.0),
    };
    let samples: Vec<_> = (-180..=180)
        .filter_map(|minute| {
            let time = anchor.checked_add_signed(Duration::minutes(minute))?;
            Some((
                time,
                crate::astronomy::position(point, time.with_timezone(&Utc))[0],
            ))
        })
        .collect();
    elevations
        .iter()
        .map(|&elevation| {
            samples
                .windows(2)
                .filter_map(|pair| {
                    let (a, b) = (pair[0].1, pair[1].1);
                    if elevation < a.min(b) || elevation > a.max(b) || (a - b).abs() < 1e-9 {
                        return None;
                    }
                    let ms = ((elevation - a) / (b - a) * 60_000.0).round() as i64;
                    pair[0].0.checked_add_signed(Duration::milliseconds(ms))
                })
                .min_by_key(|time| (*time - anchor).num_seconds().abs())
                .map(|time| time.to_rfc3339())
        })
        .collect()
}

fn sounding_levels(section: &Value) -> Vec<thermo::SoundingLevel> {
    if let Some(levels) = section["origin_sounding"]["levels"].as_array() {
        return levels
            .iter()
            .filter_map(|row| {
                let n = |key: &str| row[key].as_f64().unwrap_or(f64::NAN);
                let level = thermo::SoundingLevel {
                    p_hpa: n("p_hpa"),
                    z_asl_m: n("z_asl_m"),
                    z_agl_m: n("z_agl_m"),
                    t_c: n("t_c"),
                    td_c: n("td_c"),
                    rh_pct: n("rh_pct"),
                    cloud_pct: n("cloud_pct"),
                    u_ms: n("u_ms"),
                    v_ms: n("v_ms"),
                    is_surface: row["is_surface"].as_bool().unwrap_or(false),
                };
                (level.p_hpa.is_finite() && level.z_asl_m.is_finite() && level.t_c.is_finite())
                    .then_some(level)
            })
            .collect();
    }
    let Some(pressures) = section["pressure_levels_hpa"].as_array() else {
        return Vec::new();
    };
    let terrain = section["terrain_elevation_asl_m"][0]
        .as_f64()
        .unwrap_or(0.0);
    pressures
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(i, p)| {
            let n = |key: &str| section["fields"][key][0][i].as_f64().unwrap_or(f64::NAN);
            let t = n("temperature_c");
            let rh = n("rh_percent");
            let z = n("geopotential_height_asl_m");
            if !z.is_finite() || z < terrain || !t.is_finite() {
                return None;
            }
            Some(thermo::SoundingLevel {
                p_hpa: p.as_f64()?,
                z_asl_m: z,
                z_agl_m: z - terrain,
                t_c: t,
                td_c: if t.is_finite() && rh.is_finite() {
                    thermo::dewpoint_from_temperature_rh_c(t, rh)
                } else {
                    f64::NAN
                },
                rh_pct: rh,
                cloud_pct: n("cloud_fraction_percent"),
                u_ms: n("u_wind_ms"),
                v_ms: n("v_wind_ms"),
                is_surface: false,
            })
        })
        .collect()
}

pub fn execute_rpc(params: Value) -> Result<Value, String> {
    let mut params: Params = serde_json::from_value(params).map_err(|e| e.to_string())?;
    let section = match (
        params.cross_section.take(),
        params.cross_section_params.take(),
    ) {
        (Some(section), None) => section,
        (None, Some(cs_params)) => crate::cross_section::execute(cs_params)?,
        _ => return Err("provide exactly one of cross_section or cross_section_params".into()),
    };
    compute_with_section(&section, &params, false)
}

fn compute_with_section(
    section: &Value,
    params: &Params,
    automatic: bool,
) -> Result<Value, String> {
    let view = ray_trace::Section::new(section)?;
    let bounded =
        |v: Option<f64>, default: f64, low: f64, high: f64, key: &str| -> Result<f64, String> {
            let v = v.unwrap_or(default);
            if !v.is_finite() || !(low..=high).contains(&v) {
                return Err(format!("invalid {key}"));
            }
            Ok(v)
        };
    if params.cloud_overlap_points.len() > 100 || params.cloud_phase_points.len() > 100 {
        return Err("cloud tables exceed 100 points".into());
    }
    let levels = sounding_levels(section);
    if levels.len() > 64
        || levels.iter().any(|l| {
            !(100.0..=1100.0).contains(&l.p_hpa)
                || !(-1000.0..=60_000.0).contains(&l.z_asl_m)
                || !(-1000.0..=60_000.0).contains(&l.z_agl_m)
                || !(-150.0..=80.0).contains(&l.t_c)
                || l.td_c.is_finite() && !(-150.0..=80.0).contains(&l.td_c)
        })
    {
        return Err("invalid origin sounding bounds".into());
    }
    let mut levels = levels;
    levels.sort_by(|a, b| b.p_hpa.total_cmp(&a.p_hpa));
    levels.dedup_by(|a, b| a.p_hpa == b.p_hpa);
    if levels.windows(2).any(|p| p[0].z_asl_m >= p[1].z_asl_m) {
        return Err("origin sounding heights must increase as pressure decreases".into());
    }
    let completeness = section["origin_sounding"]["completeness"]
        .as_str()
        .unwrap_or("core-only");
    let auto_height = thermo::aerosol_scale_height_from_sounding(&levels);
    let scale_height = bounded(
        params.aerosol_scale_height_km,
        auto_height.unwrap_or(if params.mode == Mode::Hybrid {
            1.4
        } else {
            2.0
        }),
        0.2,
        10.0,
        "aerosol_scale_height_km",
    )?;
    let base_default = levels
        .iter()
        .filter(|l| l.cloud_pct >= 1.0)
        .map(|l| l.z_asl_m)
        .filter(|z| z.is_finite())
        .fold(f64::INFINITY, f64::min);
    let base_default = if base_default.is_finite() {
        base_default
    } else {
        view.terrain[0] + 5000.0
    };
    let options = ray_trace::Options {
        mode: params.mode,
        base_m: bounded(
            params.cloud_base_asl_m,
            base_default,
            -500.0,
            18_000.0,
            "cloud_base_asl_m",
        )?,
        aod550: bounded(
            params.aod550,
            if params.mode == Mode::Hybrid {
                0.15
            } else {
                0.1
            },
            0.0,
            2.5,
            "aod550",
        )?,
        scale_height_km: scale_height,
        angstrom: bounded(
            params.angstrom_exponent,
            if params.mode == Mode::Hybrid {
                1.3
            } else {
                1.2
            },
            0.0,
            3.0,
            "angstrom_exponent",
        )?,
        polyline_step_km: if automatic { 20.0 } else { 10.0 },
        overlap: overlap::resolve_overlap_points(&params.cloud_overlap_points),
        phase: overlap::resolve_phase_points(&params.cloud_phase_points),
    };
    let elevation = bounded(
        params.solar_elevation_deg,
        section["solar_elevation_deg"].as_f64().unwrap_or(0.0),
        -90.0,
        90.0,
        "solar_elevation_deg",
    )?;
    let angstrom_factors = ray_trace::angstrom_factors(options.angstrom);
    let selected = ray_trace::trace_with_angstrom(&view, elevation, &options, &angstrom_factors);
    let mut selected_json = selected.summary(params.mode);
    selected_json["intensity_1nm"] = json!(selected.intensity.as_slice());
    selected_json["transmittance_1nm"] = json!(selected.transmittance.as_slice());
    let end = overlap::max_vertex_elevation_deg(options.base_m).clamp(-8.0, -0.1);
    let elevations: Vec<_> = (0..50)
        .map(|i| -0.1 + (end + 0.1) * i as f64 / 49.0)
        .collect();
    let times = fan_times(section, &elevations);
    let mut series = Vec::new();
    let fan: Vec<_> = elevations
        .iter()
        .zip(times)
        .map(|(&ray_elevation, time)| {
            let ray =
                ray_trace::trace_with_angstrom(&view, ray_elevation, &options, &angstrom_factors);
            let mut summary = ray.summary(params.mode);
            summary["time_local"] = json!(time);
            let intensity: Vec<_> = solar_spectrum::SPECTRAL_SERIES_BANDS
                .iter()
                .map(|(nm, _)| {
                    format!("{:.6e}", ray.intensity[*nm as usize - 400])
                        .parse::<f64>()
                        .unwrap_or(0.0)
                })
                .collect();
            series.push(json!({
                "time_local": time,
                "elevation_deg": (ray_elevation * 10000.0).round() / 10000.0,
                "intensity": intensity,
            }));
            summary
        })
        .collect();
    let references: Vec<_> = [-4.0, -2.0, 0.0, 2.0, 4.0]
        .into_iter()
        .map(|offset| {
            let ref_elev = (elevation + offset).clamp(-89.5, 89.5);
            if offset == 0.0 && (ref_elev - elevation).abs() < 1e-12 {
                selected.summary(params.mode)
            } else {
                ray_trace::trace_with_angstrom(&view, ref_elev, &options, &angstrom_factors)
                    .summary(params.mode)
            }
        })
        .collect();
    let bands = cloud_bands::bands_json(&levels);
    let blackbody = solar_spectrum::fit_blackbody_temperature(&selected.intensity);
    let custom = params
        .custom_parcel
        .as_ref()
        .map(|p| thermo::custom_parcel(&levels, p.p_hpa, p.t_c))
        .transpose()?;
    Ok(
        json!({"contract":"firesky-fire-cloud-probe-v1","available":true,"mode":if params.mode==Mode::Hybrid {"hybrid"} else {"sunsetbot_compat"},
            "selected_ray":selected_json,"fan_rays":fan,"reference_rays":references,
            "cloud_base_asl_m":options.base_m,"solar_elevation_deg":elevation,
            "aerosol_scale_height_km":scale_height,"aerosol_scale_height_source":if params.aerosol_scale_height_km.is_some() {"manual"} else if auto_height.is_some() {"sounding-dry-stability"} else {"default"},
            "angstrom_exponent":options.angstrom,"rayleigh_exponent":4.08,"blackbody_temp_k":blackbody,
            "blackbody_out_of_range":blackbody.is_some_and(|v|v<=1000.0||v>=50_000.0),
            "effective_earth_radius_km":overlap::effective_earth_radius_m(options.base_m)/1000.0,
            "sounding":thermo::analyze(&levels,completeness),"custom_parcel":custom,"cloud_bands":bands,
            "ice_habits":habits::possible_habits(&levels),
            "palette":{"hex_grid":palette::build(&selected.intensity,elevation,&options)},
            "spectral_markers":solar_spectrum::featured_spectral_markers(),
            "spectral_series_bands":solar_spectrum::SPECTRAL_SERIES_BANDS,
            "spectral_series":series,"fan_time_source":if fan.iter().any(|ray|ray["time_local"].is_string()) {"astronomy-position-1min-interpolation"} else {"explicit-elevation-scan"},
        }),
    )
}

pub(crate) fn enrich_point_report(result: &mut Value) {
    if !result["cross_section"].is_object() {
        return;
    }
    let params = Params {
        cross_section: None,
        cross_section_params: None,
        mode: Mode::Hybrid,
        cloud_base_asl_m: crate::glow_spectrum::cloud_base_asl(
            result,
            result["dominant_burnable_target_terrain_asl_mean_m"]
                .as_f64()
                .filter(|v| v.is_finite()),
            result["observer_elevation_asl_m"].as_f64().unwrap_or(0.0),
        )
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(-500.0, 18_000.0)),
        solar_elevation_deg: None,
        // CAMS/GEOS-FP valid AOD550 reaches 10.0 in heavy dust/smoke; clamp to
        // probe's [0, 2.5] domain so automatic reports stay available.
        aod550: result["aerosol"]["aod550"]
            .as_f64()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 2.5)),
        aerosol_scale_height_km: None,
        angstrom_exponent: None,
        cloud_overlap_points: Vec::new(),
        cloud_phase_points: Vec::new(),
        custom_parcel: None,
    };
    let computed = compute_with_section(&result["cross_section"], &params, true);
    match computed {
        Ok(probe) => result["fire_cloud_probe"] = probe,
        Err(error) => {
            result["fire_cloud_probe"] =
                json!({"contract":"firesky-fire-cloud-probe-v1","available":false,"reason":error})
        }
    }
}

#[cfg(test)]
pub(crate) fn test_section() -> Value {
    let pressures = [200.0, 500.0, 925.0];
    let heights = [12000.0, 5500.0, 800.0];
    let distances: Vec<_> = (0..=40).map(|i| i as f64 * 25.0).collect();
    let matrix = |row: [f64; 3]| vec![row; distances.len()];
    let sounding: Vec<_> = [
        (1010.0, 0.0, 20.0),
        (1000.0, 100.0, 19.0),
        (975.0, 300.0, 17.0),
        (950.0, 550.0, 15.0),
        (925.0, 800.0, 14.0),
        (850.0, 1500.0, 10.0),
        (700.0, 3000.0, 0.0),
        (500.0, 5500.0, -15.0),
        (300.0, 9000.0, -38.0),
        (200.0, 12000.0, -55.0),
        (150.0, 14000.0, -58.0),
        (100.0, 16000.0, -60.0),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (p, z, t))| {
        json!({"p_hpa":p,"z_asl_m":z,"z_agl_m":z,
            "t_c":t,"td_c":t-4.0,"rh_pct":80.0,"cloud_pct":30.0,"u_ms":i as f64*2.0,"v_ms":i as f64,
            "is_surface":i==0})
    })
    .collect();
    json!({"distances_km":distances,"pressure_levels_hpa":pressures,
        "terrain_elevation_asl_m":vec![0.0;41],"solar_elevation_deg":-2.0,
        "valid_time_local":"2026-12-08T17:00:00+08:00","observer":{"lat":30.0,"lon":120.0,"elevation_asl_m":0.0},
        "origin_sounding":{"completeness":"full-skewt","levels":sounding},
        "fields":{"geopotential_height_asl_m":matrix(heights),"temperature_c":matrix([-55.0,-15.0,14.0]),
            "rh_percent":matrix([70.0;3]),"cloud_fraction_percent":matrix([30.0;3]),
            "u_wind_ms":matrix([10.0;3]),"v_wind_ms":matrix([5.0;3]),
            "cloud_liquid_kg_kg":matrix([0.0;3]),"cloud_ice_kg_kg":matrix([0.0;3])}})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probe_contract_spectra_packet_size_and_modes() {
        for mode in ["hybrid", "sunsetbot_compat"] {
            let result = execute_rpc(
                json!({"cross_section":test_section(),"mode":mode,"cloud_base_asl_m":8000.0}),
            )
            .unwrap();
            let size = serde_json::to_vec(&result).unwrap().len();
            println!(
                "probe {mode}: {size} bytes; selected={}",
                result["selected_ray"]["hex"]
            );
            assert!(size < 120_000, "{size}");
            assert_eq!(
                result["selected_ray"]["intensity_1nm"]
                    .as_array()
                    .unwrap()
                    .len(),
                301
            );
            assert_eq!(
                result["selected_ray"]["transmittance_1nm"]
                    .as_array()
                    .unwrap()
                    .len(),
                301
            );
            assert_eq!(result["fan_rays"].as_array().unwrap().len(), 50);
            assert!(result["fan_rays"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["intensity_1nm"].is_null()));
            assert_eq!(result["palette"]["hex_grid"].as_array().unwrap().len(), 10);
            assert_eq!(
                result["palette"]["hex_grid"][0].as_array().unwrap().len(),
                20
            );
            assert!(result["fan_rays"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["time_local"]
                    .as_str()
                    .is_some_and(|s| s.ends_with("+08:00"))));
            assert_eq!(result["sounding"]["parcels"].as_array().unwrap().len(), 3);
        }
    }

    #[test]
    fn automatic_report_is_bounded_and_preserves_positive_quality_label() {
        let mut report = json!({"cross_section":test_section(),"observer_elevation_asl_m":0.0,
            "dominant_burnable_cloud_base_asl_mean_m":8000.0,
            "steps":[{"solar_elevation_deg":-2.0,"instant_quality_index":2.5}],
            "aerosol":{"aod550":0.15}});
        enrich_point_report(&mut report);
        assert_eq!(report["fire_cloud_probe"]["available"], true);
        let size = serde_json::to_vec(&report["fire_cloud_probe"])
            .unwrap()
            .len();
        println!("automatic probe: {size} bytes");
        assert!(size < 120_000);
        assert_eq!(
            report["fire_cloud_probe"]["selected_ray"]["points"][1][0].as_f64(),
            Some(20.0)
        );
        report["fire_cloud_probe"]["selected_ray"]["hex"] = json!("#000000");
        report["fire_cloud_probe"]["selected_ray"]["luminance"] = json!(0.0);
        crate::glow_spectrum::enrich_point_report(&mut report);
        assert_ne!(report["spectral_color"]["peak_label_en"], "No Visible Glow");
        assert_eq!(report["spectral_color"]["path_coupled_hex"], "#000000");
    }

    #[test]
    fn invalid_input_and_polar_fallback_are_explicit() {
        assert!(execute_rpc(json!({})).is_err());
        assert!(execute_rpc(json!({"cross_section":test_section(),"aod550":-0.5})).is_err());
        assert!(execute_rpc(
            json!({"cross_section":test_section(),"custom_parcel":{"p_hpa":1200.0,"t_c":20.0}})
        )
        .is_err());
        let mut section = test_section();
        section["observer"]["lat"] = json!(90.0);
        assert!(fan_times(&section, &[-0.1, -2.0, -5.0])
            .iter()
            .all(Option::is_none));
    }

    #[test]
    fn compatibility_matches_locked_upstream_numeric_reference() {
        // Reference generated by executing the pinned MIT TypeScript modules.
        let result=execute_rpc(json!({"cross_section":test_section(),"mode":"sunsetbot_compat",
            "cloud_base_asl_m":8000.0,"solar_elevation_deg":-2.0,"aod550":0.1,"aerosol_scale_height_km":2.0})).unwrap();
        assert!(
            (result["selected_ray"]["cloud_optical_depth"]
                .as_f64()
                .unwrap()
                - 8.875533900818711)
                .abs()
                < 1e-10
        );
        let expected = [
            6.6973408072983695e-12,
            1.9733010322340817e-9,
            3.9532530613498694e-8,
            2.2846153976096468e-7,
            6.950251398561229e-7,
            1.7366204920206268e-6,
            3.6299715018235136e-6,
        ];
        for (i, expected) in expected.into_iter().enumerate() {
            let actual = result["selected_ray"]["intensity_1nm"][i * 50]
                .as_f64()
                .unwrap();
            assert!(
                (actual / expected - 1.0).abs() < 1e-9,
                "{i}: {actual} vs {expected}"
            );
        }
        assert_eq!(result["selected_ray"]["hex"], "#160800");
        assert_eq!(result["palette"]["hex_grid"][0][0], "#160800");
        assert_eq!(result["palette"]["hex_grid"][0][19], "#2B639C");
        assert_eq!(result["palette"]["hex_grid"][9][19], "#54505B");
        let parcels = &result["sounding"]["parcels"];
        assert!((parcels[0]["cape_j_kg"].as_f64().unwrap() - 317.8900509037277).abs() < 1e-7);
        assert!((parcels[2]["cin_j_kg"].as_f64().unwrap() - 37.28946324278936).abs() < 1e-7);
        assert!(thermo::wet_bulb_c(20.0, 16.0, 1010.0) - 17.48014243501678 < 1e-10);
    }

    #[test]
    fn high_solar_elevation_clamps_reference_rays_without_underground_wrap() {
        let mut section = test_section();
        section["terrain_elevation_asl_m"] = json!(vec![0.0; 41]);
        let res = execute_rpc(json!({
            "cross_section": section,
            "cloud_base_asl_m": 8000.0,
            "solar_elevation_deg": 89.0,
            "aod550": 0.1
        }))
        .unwrap();
        let refs = res["reference_rays"].as_array().unwrap();
        assert_eq!(refs.len(), 5);
        assert!(refs
            .iter()
            .all(|r| r["elevation_deg"].as_f64().unwrap().abs() <= 89.5));
        assert!(refs.iter().all(|r| r["terrain_blocked"] == false));
    }
}
