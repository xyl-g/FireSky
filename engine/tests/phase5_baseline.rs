//! Phase 5 Step 0 offline synthetic baseline & regression benchmark.
//!
//! Run with `-- --nocapture` before and after each Phase 5 wave to record exact
//! metric deltas across representative geographic and meteorological regimes.

use firesky_engine::native::quality::{self, Mode, Options, Row};
use firesky_engine::native::{assess_batch_with_status, NATIONAL_OUTPUT_FIELDS as OUTPUT_FIELDS};

const GRID_FIELDS: usize = 36;
const SAMPLE_FIELDS: usize = 9;
const VIEW_DIAGNOSTIC_OFFSET: usize = 43;

const HIGH: usize = 0;
const MID: usize = 1;
const LOW: usize = 2;
const HIGH_MATERIAL: usize = 4;
const BASE: usize = 5;
const TOP: usize = 6;
const PRESSURE: usize = 8;
const HIGH_TARGET_BODY_RISK: usize = 9;
const MID_TARGET_BODY_RISK: usize = 10;
const LOW_TARGET_BODY_RISK: usize = 11;
const VISIBILITY: usize = 13;
const PRECIPITATION: usize = 14;
const MID_BLOCKER_OPACITY: usize = 15;
const LOW_BLOCKER_OPACITY: usize = 16;
const HIGH_BASE: usize = 17;
const HIGH_TOP: usize = 18;
const MID_BASE: usize = 19;
const MID_TOP: usize = 20;
const LOW_BASE: usize = 21;
const LOW_TOP: usize = 22;
const HIGH_BLOCKER_OPACITY: usize = 23;
const TERRAIN_ELEVATION: usize = 24;
const AEROSOL_AOD550: usize = 25;
const LOCAL_UPPER_SUPPORT: usize = 27;
const MID_MATERIAL: usize = 28;
const LOW_MATERIAL: usize = 29;
const HIGH_U: usize = 30;
const HIGH_V: usize = 31;
const MID_U: usize = 32;
const MID_V: usize = 33;
const LOW_U: usize = 34;
const LOW_V: usize = 35;

#[derive(Clone, Copy)]
struct SceneConfig {
    name: &'static str,
    obs_lat: f32,
    obs_lon: f32,
    obs_elev_m: f32,
    solar_azimuth_deg: f32,
    aod550: f32,
    high_amount: f32,
    high_opacity: f32,
    high_base_m: f32,
    high_top_m: f32,
    low_wall_amount: f32,
    low_wall_opacity: f32,
    wind_u_ms: f32,
    wind_v_ms: f32,
}

#[derive(Debug, Clone, Copy)]
struct SceneSummary {
    quality_index: f64,
    peak_instant_quality: f64,
    burnable_peak: f64,
    duration_minutes: f64,
    best_offset_minutes: f64,
    visible_peak: f64,
}

fn run_scene(cfg: SceneConfig) -> SceneSummary {
    let rows = 21usize;
    let cols = 21usize;
    let spacing = 1.0_f32;
    let lat0 = cfg.obs_lat - 10.0;
    let lon0 = cfg.obs_lon - 10.0;
    let cell_count = rows * cols;
    let time_count = 2usize;

    let mut grid = vec![0.0_f32; time_count * cell_count * GRID_FIELDS];
    for t in 0..time_count {
        for r in 0..rows {
            for c in 0..cols {
                let cell = r * cols + c;
                let off = (t * cell_count + cell) * GRID_FIELDS;
                let lat = lat0 + r as f32 * spacing;
                let lon = lon0 + c as f32 * spacing;
                let dlat = lat - cfg.obs_lat;
                let dlon = (lon - cfg.obs_lon) * cfg.obs_lat.to_radians().cos().abs().max(0.2);
                let dist_deg = dlat.hypot(dlon);

                // Place a realistic cloud band in the sunward half and overhead.
                let az_rad = cfg.solar_azimuth_deg.to_radians();
                let proj_deg = dlat * az_rad.cos() + dlon * az_rad.sin();
                let has_high = if cfg.wind_u_ms.abs() > 1.0 || cfg.wind_v_ms.abs() > 1.0 {
                    // Spatially varying cloud patch to exercise RK2 advection.
                    dist_deg <= 4.5 && proj_deg >= -1.0
                } else {
                    dist_deg <= 5.0
                };

                grid[off + TERRAIN_ELEVATION] = cfg.obs_elev_m;
                grid[off + AEROSOL_AOD550] = cfg.aod550;
                grid[off + VISIBILITY] = 25_000.0;
                grid[off + PRECIPITATION] = 0.0;
                grid[off + HIGH_U] = cfg.wind_u_ms;
                grid[off + HIGH_V] = cfg.wind_v_ms;
                grid[off + MID_U] = cfg.wind_u_ms * 0.6;
                grid[off + MID_V] = cfg.wind_v_ms * 0.6;
                grid[off + LOW_U] = cfg.wind_u_ms * 0.3;
                grid[off + LOW_V] = cfg.wind_v_ms * 0.3;

                if has_high {
                    grid[off + HIGH] = cfg.high_amount;
                    grid[off + HIGH_BLOCKER_OPACITY] = cfg.high_opacity;
                    grid[off + HIGH_MATERIAL] = 0.85;
                    grid[off + HIGH_BASE] = cfg.high_base_m;
                    grid[off + HIGH_TOP] = cfg.high_top_m;
                    grid[off + BASE] = cfg.high_base_m;
                    grid[off + TOP] = cfg.high_top_m;
                    grid[off + PRESSURE] = 300.0;
                    grid[off + LOCAL_UPPER_SUPPORT] = cfg.high_amount;
                    grid[off + HIGH_TARGET_BODY_RISK] = 0.12;
                }

                // Optional low-cloud occlusion wall 0.8..5.0 deg toward the sun.
                if cfg.low_wall_amount > 0.0 && (0.8..=5.0).contains(&proj_deg) {
                    grid[off + LOW] = cfg.low_wall_amount;
                    grid[off + LOW_BLOCKER_OPACITY] = cfg.low_wall_opacity;
                    grid[off + LOW_MATERIAL] = 0.25;
                    grid[off + LOW_BASE] = cfg.obs_elev_m + 1_000.0;
                    grid[off + LOW_TOP] = cfg.obs_elev_m + 4_500.0;
                    grid[off + LOW_TARGET_BODY_RISK] = 0.65;
                }

                // Leave MID clear for crisp attribution.
                grid[off + MID] = 0.0;
                grid[off + MID_BLOCKER_OPACITY] = 0.0;
                grid[off + MID_MATERIAL] = 0.0;
                grid[off + MID_BASE] = 0.0;
                grid[off + MID_TOP] = 0.0;
                grid[off + MID_TARGET_BODY_RISK] = 0.0;
            }
        }
    }

    let observers = [cfg.obs_lat, cfg.obs_lon, cfg.obs_elev_m];
    // 15 evaluation steps from +4.0 deg down to -3.0 deg (step = 0.5 deg, 5 min each).
    let step_count = 15usize;
    let mut samples = vec![0.0_f32; step_count * SAMPLE_FIELDS];
    for i in 0..step_count {
        let elev = 4.0 - i as f32 * 0.5;
        let frac = i as f32 / (step_count - 1) as f32;
        let off = i * SAMPLE_FIELDS;
        samples[off] = elev;
        samples[off + 1] = cfg.solar_azimuth_deg;
        samples[off + 2] = 0.0;
        samples[off + 3] = 1.0;
        samples[off + 4] = frac;
        samples[off + 5] = (i as f32 - 8.0) * 5.0; // offset_minutes: -40..+30
        samples[off + 6] = 1.0; // valid
        samples[off + 7] = frac * 3_600.0;
        samples[off + 8] = (1.0 - frac) * 3_600.0;
    }

    let aerosol_level_count = 11usize;
    let aerosol_pressures = [
        1000.0_f32, 950.0, 925.0, 900.0, 850.0, 800.0, 700.0, 600.0, 500.0, 400.0, 300.0,
    ];
    let mut aerosol_profiles = vec![0.0_f32; time_count * cell_count * aerosol_level_count];
    for t in 0..time_count {
        for cell in 0..cell_count {
            let base = (t * cell_count + cell) * aerosol_level_count;
            for (lvl, &p_hpa) in aerosol_pressures.iter().enumerate() {
                let h_m = 44_330.0 * (1.0 - (p_hpa / 1013.25_f32).powf(0.1903));
                aerosol_profiles[base + lvl] = (-h_m / 1800.0).exp();
            }
        }
    }

    let mut output = vec![0.0_f32; step_count * OUTPUT_FIELDS];
    assess_batch_with_status(
        &grid,
        &aerosol_profiles,
        aerosol_level_count,
        time_count,
        cell_count,
        &observers,
        1,
        &samples,
        step_count,
        step_count,
        rows,
        cols,
        lat0,
        lon0,
        spacing,
        600.0,
        &mut output,
    )
    .expect("synthetic baseline assess_batch_with_status should succeed");

    let mut score_rows: Vec<Row> = Vec::with_capacity(step_count);
    let mut visible_peak = 0.0_f64;
    let mut burnable_peak = 0.0_f64;
    for i in 0..step_count {
        let out = &output[i * OUTPUT_FIELDS..(i + 1) * OUTPUT_FIELDS];
        let diag = &out[VIEW_DIAGNOSTIC_OFFSET..];
        let visible = f64::from(diag[0]);
        let burnable = f64::from(diag[1]);
        let load = f64::from(diag[2]);
        let material_load = f64::from(diag[3]);
        let incoming_aerosol_load = f64::from(diag[19]);
        let obs_visible = f64::from(diag[11]);
        let obs_burnable = f64::from(diag[12]);
        let obs_load = f64::from(diag[13]);
        let obs_material_load = f64::from(diag[18]);
        let obs_sunlight_load = f64::from(diag[20]);
        let incoming_block = f64::from(diag[17]);
        visible_peak = visible_peak.max(visible);
        burnable_peak = burnable_peak.max(burnable);

        let offset_min = f64::from(samples[i * SAMPLE_FIELDS + 5]);
        score_rows.push([
            visible,
            burnable,
            load,
            material_load,
            incoming_aerosol_load,
            incoming_block,
            1.0, // weather_gate
            1.0, // brightness_color
            offset_min,
            f64::from(cfg.aod550),
            obs_visible,
            obs_burnable,
            obs_load,
            obs_material_load,
            obs_sunlight_load,
            1.0, // observer_return_transmission
            2.5, // cloud_scale
            1.0, // valid
        ]);
    }

    let q = quality::score(
        &score_rows,
        Options {
            mode: Mode::Regional,
            apply_duration: true,
            local_columns: false,
            score_ceiling: false,
            apply_blocker_cap: false,
            radius_km: 600.0,
        },
        None,
    )
    .expect("quality::score should succeed");

    let field_val = |name: &str| q.values[quality::FIELDS.iter().position(|&f| f == name).unwrap()];
    let mut peak_instant_quality = 0.0_f64;
    let mut best_offset_minutes = 0.0_f64;
    for row in &score_rows {
        let inst = quality::score_instant(row, true, false)[0];
        if inst > peak_instant_quality {
            peak_instant_quality = inst;
            best_offset_minutes = row[8];
        }
    }

    SceneSummary {
        quality_index: q.index(),
        peak_instant_quality,
        burnable_peak,
        duration_minutes: field_val("duration_minutes"),
        best_offset_minutes,
        visible_peak,
    }
}

#[test]
fn phase5_synthetic_baseline_suite() {
    let scenes = [
        SceneConfig {
            name: "lowland_clear_high_cloud",
            obs_lat: 30.0,
            obs_lon: 120.0,
            obs_elev_m: 10.0,
            solar_azimuth_deg: 265.0,
            aod550: 0.15,
            high_amount: 0.65,
            high_opacity: 0.45,
            high_base_m: 8_500.0,
            high_top_m: 10_000.0,
            low_wall_amount: 0.0,
            low_wall_opacity: 0.0,
            wind_u_ms: 0.0,
            wind_v_ms: 0.0,
        },
        SceneConfig {
            name: "thick_low_cloud_occlusion",
            obs_lat: 30.0,
            obs_lon: 120.0,
            obs_elev_m: 10.0,
            solar_azimuth_deg: 265.0,
            aod550: 0.15,
            high_amount: 0.65,
            high_opacity: 0.45,
            high_base_m: 8_500.0,
            high_top_m: 10_000.0,
            low_wall_amount: 0.90,
            low_wall_opacity: 0.90,
            wind_u_ms: 0.0,
            wind_v_ms: 0.0,
        },
        SceneConfig {
            name: "tibetan_highland_elevation",
            obs_lat: 30.0,
            obs_lon: 91.0,
            obs_elev_m: 3_650.0,
            solar_azimuth_deg: 265.0,
            aod550: 0.08,
            high_amount: 0.65,
            high_opacity: 0.45,
            high_base_m: 9_500.0,
            high_top_m: 11_000.0,
            low_wall_amount: 0.0,
            low_wall_opacity: 0.0,
            wind_u_ms: 0.0,
            wind_v_ms: 0.0,
        },
        SceneConfig {
            name: "high_latitude_long_twilight",
            obs_lat: 53.0,
            obs_lon: 122.0,
            obs_elev_m: 300.0,
            solar_azimuth_deg: 305.0,
            aod550: 0.12,
            high_amount: 0.65,
            high_opacity: 0.45,
            high_base_m: 8_500.0,
            high_top_m: 10_000.0,
            low_wall_amount: 0.0,
            low_wall_opacity: 0.0,
            wind_u_ms: 0.0,
            wind_v_ms: 0.0,
        },
        SceneConfig {
            name: "high_aod_haze",
            obs_lat: 40.0,
            obs_lon: 116.0,
            obs_elev_m: 50.0,
            solar_azimuth_deg: 270.0,
            aod550: 1.20,
            high_amount: 0.65,
            high_opacity: 0.45,
            high_base_m: 8_500.0,
            high_top_m: 10_000.0,
            low_wall_amount: 0.0,
            low_wall_opacity: 0.0,
            wind_u_ms: 0.0,
            wind_v_ms: 0.0,
        },
        SceneConfig {
            name: "high_lat_advected_shear",
            obs_lat: 53.0,
            obs_lon: 122.0,
            obs_elev_m: 300.0,
            solar_azimuth_deg: 305.0,
            aod550: 0.12,
            high_amount: 0.65,
            high_opacity: 0.45,
            high_base_m: 8_500.0,
            high_top_m: 10_000.0,
            low_wall_amount: 0.0,
            low_wall_opacity: 0.0,
            wind_u_ms: 25.0,
            wind_v_ms: 25.0,
        },
    ];

    let mut summaries = Vec::with_capacity(scenes.len());
    for scene in scenes {
        let s = run_scene(scene);
        println!(
            "BASELINE {:<28} qi={:.4} peak={:.4} burn={:.4} vis={:.4} dur={:.1}m best={:+.1}m",
            scene.name,
            s.quality_index,
            s.peak_instant_quality,
            s.burnable_peak,
            s.visible_peak,
            s.duration_minutes,
            s.best_offset_minutes,
        );
        assert!(s.quality_index.is_finite() && s.quality_index >= 0.0);
        assert!(s.burnable_peak.is_finite() && (0.0..=1.0).contains(&s.burnable_peak));
        assert!(s.visible_peak.is_finite() && (0.0..=1.0).contains(&s.visible_peak));
        summaries.push((scene.name, s));
    }

    // Physical sanity invariants that must hold across all Phase 5 waves:
    let clear = summaries[0].1;
    let occluded = summaries[1].1;
    let highland = summaries[2].1;
    let high_lat = summaries[3].1;
    assert!(
        clear.quality_index > occluded.quality_index,
        "thick low-cloud wall must reduce quality: clear={:?} occluded={:?}",
        clear,
        occluded
    );
    assert!(
        clear.burnable_peak > 0.25
            && highland.burnable_peak > 0.25
            && high_lat.burnable_peak > 0.25,
        "clear high-cloud scenes must remain strongly burnable"
    );
}
