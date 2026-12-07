//! Physical sunset/sunrise spectral color calculation (CIE 1931 CMF + Planck + Rayleigh/Mie).
//!
//! Computes the transmitted sunlight chromaticity reaching cloud bases along the tangent
//! grazing optical path, producing sRGB hex colors and sky gradients directly from the
//! forecast step's solar elevation, aerosol optical depth, and cloud-base height.

use chrono::DateTime;
use serde_json::{json, Value};

fn step_local_time(step: &Value) -> Option<&str> {
    step["valid_time_local"]
        .as_str()
        .or_else(|| step["valid"].as_str())
}

const R_EARTH_KM: f64 = 6371.0088;
const RAYLEIGH_TAU_550: f64 = 0.098;
const AEROSOL_ANGSTROM: f64 = 1.3;
const AEROSOL_SCALE_HEIGHT_KM: f64 = 1.4;
const RAYLEIGH_SCALE_HEIGHT_KM: f64 = 7.5;
const SUN_TEMP_K: f64 = 5778.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct SpectralSample {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub luminance: f64,
    pub label_zh: &'static str,
    pub label_en: &'static str,
}

impl SpectralSample {
    pub(crate) fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

fn planck(lam_nm: f64) -> f64 {
    let lam = lam_nm * 1e-9;
    let h = 6.626_070_15e-34;
    let c = 2.997_924_58e8;
    let k = 1.380_649e-23;
    let exponent = (h * c / (lam * k * SUN_TEMP_K)).min(700.0);
    (2.0 * h * c * c / lam.powi(5)) / (exponent.exp() - 1.0)
}

fn gauss_lobe(x: f64, mu: f64, s1: f64, s2: f64) -> f64 {
    let s = if x < mu { s1 } else { s2 };
    let z = (x - mu) / s;
    (-0.5 * z * z).exp()
}

/// Wyman, Sloan & Shirley (2013) analytic Gaussian fit to CIE 1931 color matching functions.
fn cie_xyz(lam_nm: f64) -> (f64, f64, f64) {
    let x = 1.056 * gauss_lobe(lam_nm, 599.8, 37.9, 31.0)
        + 0.362 * gauss_lobe(lam_nm, 442.0, 16.0, 26.7)
        - 0.065 * gauss_lobe(lam_nm, 501.1, 20.4, 26.2);
    let y = 0.821 * gauss_lobe(lam_nm, 568.8, 46.9, 40.5)
        + 0.286 * gauss_lobe(lam_nm, 530.9, 16.3, 31.1);
    let z = 1.217 * gauss_lobe(lam_nm, 437.0, 11.8, 36.0)
        + 0.681 * gauss_lobe(lam_nm, 459.0, 26.0, 13.8);
    (x, y, z)
}

fn gamma_srgb(c: f64) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let srgb = if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (srgb.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn airmass(sun_elev_deg: f64, cloud_base_km: f64) -> (f64, f64) {
    if !sun_elev_deg.is_finite() || !cloud_base_km.is_finite() {
        return (f64::INFINITY, f64::INFINITY);
    }
    let h = cloud_base_km.clamp(0.0, 18.0);
    let radius = R_EARTH_KM + h;
    let elevation = sun_elev_deg.clamp(-90.0, 90.0).to_radians();
    if elevation < 0.0 && radius * elevation.cos() <= R_EARTH_KM {
        return (f64::INFINITY, f64::INFINITY);
    }
    // Integrate exponential density along the spherical incoming ray. Each
    // integral is normalized by its vertical sea-level column scale height.
    let mut mass = [0.0; 2];
    let mut previous_distance = 0.0;
    let mut previous_density = [
        (-h / RAYLEIGH_SCALE_HEIGHT_KM).exp(),
        (-h / AEROSOL_SCALE_HEIGHT_KM).exp(),
    ];
    for i in 1..=512 {
        let distance = 2000.0 * (i as f64 / 512.0).powi(2);
        let path_radius =
            (radius * radius + distance * distance + 2.0 * radius * distance * elevation.sin())
                .sqrt();
        let altitude =
            h + distance * (distance + 2.0 * radius * elevation.sin()) / (path_radius + radius);
        for (j, scale) in [RAYLEIGH_SCALE_HEIGHT_KM, AEROSOL_SCALE_HEIGHT_KM]
            .into_iter()
            .enumerate()
        {
            let density = (-altitude / scale).exp();
            mass[j] +=
                0.5 * (previous_density[j] + density) * (distance - previous_distance) / scale;
            previous_density[j] = density;
        }
        previous_distance = distance;
    }
    (mass[0], mass[1])
}

fn classify_glow(r: u8, g: u8, b: u8, sun_elev_deg: f64) -> (&'static str, &'static str) {
    let rf = f64::from(r) / 255.0;
    let gf = f64::from(g) / 255.0;
    let bf = f64::from(b) / 255.0;
    if sun_elev_deg < -6.0 || rf < 0.25 {
        return ("暮蓝微晖", "Dusk Blue");
    }
    let rg_ratio = if gf > 0.05 { rf / gf } else { 4.0 };
    if bf > gf * 1.15 && rf > 0.55 {
        return ("紫红余晖", "Magenta Twilight");
    }
    if rg_ratio >= 2.25 {
        ("绯红火烧", "Crimson Glow")
    } else if rg_ratio >= 1.48 {
        ("赤橙彤霞", "Fiery Tangerine")
    } else if rg_ratio >= 1.12 {
        ("金橙暖辉", "Golden Amber")
    } else {
        ("浅金微霞", "Soft Gold")
    }
}

fn cloud_base_asl(
    value: &Value,
    fallback_terrain_asl_m: Option<f64>,
    observer_elevation_asl_m: f64,
) -> Option<f64> {
    let terrain = value["dominant_burnable_target_terrain_asl_mean_m"]
        .as_f64()
        .filter(|height| height.is_finite())
        .or(fallback_terrain_asl_m);
    let ground_reference = terrain.unwrap_or(observer_elevation_asl_m);
    let is_above_terrain = |base: f64| base.is_finite() && base > ground_reference;
    if let Some(base) = value["dominant_burnable_cloud_base_asl_mean_m"]
        .as_f64()
        .filter(|base| is_above_terrain(*base))
    {
        return Some(base);
    }
    let agl = value["dominant_burnable_cloud_base_agl_mean_m"]
        .as_f64()
        .filter(|height| height.is_finite() && *height > 0.0)?;
    let base = ground_reference + agl;
    is_above_terrain(base).then_some(base)
}

/// Computes the physical sunset/sunrise chromaticity at the cloud base.
pub(crate) fn compute_color(sun_elev_deg: f64, aod550: f64, cloud_base_km: f64) -> SpectralSample {
    let aod = if aod550.is_finite() {
        aod550.clamp(0.02, 2.5)
    } else {
        0.15
    };
    let (m_ray, m_aer) = airmass(sun_elev_deg, cloud_base_km);

    let mut x_sum = 0.0_f64;
    let mut y_sum = 0.0_f64;
    let mut z_sum = 0.0_f64;
    let mut white_y = 0.0_f64;

    for i in 0..=60 {
        let lam = 400.0 + f64::from(i * 5);
        let radiance = planck(lam);
        let tau_ray = RAYLEIGH_TAU_550 * (550.0 / lam).powi(4);
        let tau_aer = aod * (550.0 / lam).powf(AEROSOL_ANGSTROM);
        let transmittance = (-(tau_ray * m_ray + tau_aer * m_aer)).exp();
        let (cx, cy, cz) = cie_xyz(lam);
        let weight = radiance * transmittance;
        x_sum += weight * cx;
        y_sum += weight * cy;
        z_sum += weight * cz;
        white_y += radiance * cy;
    }

    let lum = if white_y > 0.0 {
        (y_sum / white_y).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let lin_r = (3.2406 * x_sum - 1.5372 * y_sum - 0.4986 * z_sum).max(0.0);
    let lin_g = (-0.9689 * x_sum + 1.8758 * y_sum + 0.0415 * z_sum).max(0.0);
    let lin_b = (0.0557 * x_sum - 0.2040 * y_sum + 1.0570 * z_sum).max(0.0);

    let max_chan = lin_r.max(lin_g).max(lin_b).max(1e-12);
    let brightness = lum.sqrt();
    let r = gamma_srgb(lin_r / max_chan * brightness);
    let g = gamma_srgb(lin_g / max_chan * brightness);
    let b = gamma_srgb(lin_b / max_chan * brightness);
    let (label_zh, label_en) = classify_glow(r, g, b, sun_elev_deg);

    SpectralSample {
        r,
        g,
        b,
        // Keep the physical signal until presentation. Rounding to 0.001
        // previously turned faint positive light into an absence verdict.
        luminance: lum,
        label_zh,
        label_en,
    }
}

fn sky_gradient(peak: SpectralSample, sun_elev_deg: f64) -> Vec<String> {
    let twilight = ((-sun_elev_deg + 2.0) / 8.0).clamp(0.0, 1.0);
    let zenith_r = (26.0 * (1.0 - twilight) + 14.0 * twilight).round() as u8;
    let zenith_g = (52.0 * (1.0 - twilight) + 22.0 * twilight).round() as u8;
    let zenith_b = (108.0 * (1.0 - twilight) + 56.0 * twilight).round() as u8;

    let mid_r =
        ((f64::from(zenith_r) * 0.45 + f64::from(peak.r) * 0.55).round() as u8).max(zenith_r);
    let mid_g = (f64::from(zenith_g) * 0.55 + f64::from(peak.g) * 0.45).round() as u8;
    let mid_b = (f64::from(zenith_b) * 0.55 + f64::from(peak.b) * 0.45).round() as u8;

    let light_scale = peak.luminance.clamp(0.0, 1.0).sqrt();
    let horizon_r = peak.r.saturating_add((16.0 * light_scale).round() as u8);
    let horizon_g = ((f64::from(peak.g) * 0.85 + 24.0 * light_scale).min(255.0)).round() as u8;
    let horizon_b = ((f64::from(peak.b) * 0.65 + 12.0 * light_scale).min(255.0)).round() as u8;

    vec![
        format!("#{:02X}{:02X}{:02X}", zenith_r, zenith_g, zenith_b),
        format!("#{:02X}{:02X}{:02X}", mid_r, mid_g, mid_b),
        peak.hex(),
        format!("#{:02X}{:02X}{:02X}", horizon_r, horizon_g, horizon_b),
    ]
}

/// Attaches `spectral_color` summary + per-step chromaticity to a point forecast payload.
pub(crate) fn enrich_point_report(result: &mut Value) {
    let Some(steps) = result["steps"].as_array() else {
        return;
    };
    if steps.is_empty() {
        return;
    }
    let observer_elevation = result["observer_elevation_asl_m"]
        .as_f64()
        .filter(|height| height.is_finite())
        .unwrap_or(0.0);
    let target_terrain = result["dominant_burnable_target_terrain_asl_mean_m"]
        .as_f64()
        .filter(|height| height.is_finite());
    let cloud_base_km = cloud_base_asl(result, target_terrain, observer_elevation)
        .map(|height| height / 1000.0)
        .unwrap_or(5.0);
    let default_aod = result["aerosol"]["aod550"]
        .as_f64()
        .filter(|v| v.is_finite())
        .unwrap_or(0.25);

    let best_time = result["best_time_local"].as_str().map(str::to_owned);
    let mut best_idx = 0usize;
    let mut best_q = f64::NEG_INFINITY;

    let mut step_colors = Vec::with_capacity(steps.len());
    for (idx, step) in steps.iter().enumerate() {
        let elev = step["solar_elevation_deg"].as_f64().unwrap_or(0.0);
        let aod = step["quality_aod550"]
            .as_f64()
            .filter(|v| v.is_finite())
            .unwrap_or(default_aod);
        let q = step["instant_quality_index"].as_f64().unwrap_or(0.0);
        let step_base_km = cloud_base_asl(step, target_terrain, observer_elevation)
            .map_or(cloud_base_km, |height| height / 1000.0);
        // No target distance/bearing is available here. Never substitute an
        // invented horizon target for the observer's solar angle.
        let mut sample = compute_color(elev, aod, step_base_km);
        if q <= 0.0 {
            sample = SpectralSample {
                r: 28,
                g: 32,
                b: 44,
                luminance: 0.0,
                label_zh: "无可见霞光",
                label_en: "No Visible Glow",
            };
        } else if sample.luminance < 0.0005 {
            // This idealized incoming spectrum uses one representative height
            // and the observer's solar angle; it is not the scorer's spatially
            // integrated target/return-path visibility calculation.
            sample.label_zh = "入射光谱极弱";
            sample.label_en = "Very Weak Incident Spectrum";
        }
        if q > best_q {
            best_q = q;
            best_idx = idx;
        }
        step_colors.push((sample, step));
    }

    if let Some(bt) = best_time.as_deref() {
        if let Some(found) = steps.iter().position(|s| step_local_time(s) == Some(bt)) {
            best_idx = found;
        }
    }

    let (peak_sample, peak_step) = step_colors[best_idx];
    let peak_time_local = step_local_time(peak_step);
    let peak_dt = peak_time_local.and_then(|s| DateTime::parse_from_rfc3339(s).ok());
    let peak_elev = peak_step["solar_elevation_deg"].as_f64().unwrap_or(0.0);
    let peak_az = peak_step["solar_azimuth_deg"].as_f64().unwrap_or(270.0);
    let peak_aod = peak_step["quality_aod550"]
        .as_f64()
        .filter(|v| v.is_finite())
        .unwrap_or(default_aod);
    let peak_base_km = cloud_base_asl(peak_step, target_terrain, observer_elevation)
        .map_or(cloud_base_km, |height| height / 1000.0);

    let step_rows: Vec<Value> = step_colors
        .iter()
        .enumerate()
        .map(|(idx, (sample, step))| {
            let valid_local = step_local_time(step);
            let explicit_offset = step["offset_minutes"]
                .as_i64()
                .or_else(|| step["offset_minutes"].as_f64().map(|v| v.round() as i64));
            let offset_minutes = explicit_offset.or_else(|| {
                let dt = valid_local.and_then(|s| DateTime::parse_from_rfc3339(s).ok())?;
                let peak = peak_dt?;
                Some((dt - peak).num_minutes())
            });
            json!({
                "valid_time_local": valid_local,
                "offset_minutes": offset_minutes,
                "hex": sample.hex(),
                "label_zh": sample.label_zh,
                "label_en": sample.label_en,
                "luminance": sample.luminance,
                "is_peak": idx == best_idx,
            })
        })
        .collect();

    result["spectral_color"] = json!({
        "contract": "firesky-spectral-color-v1",
        "scope": "representative-cloud-incoming-spectrum-not-observer-visibility",
        "solar_geometry_source": "observer-angle-at-representative-cloud-height",
        "peak_hex": peak_sample.hex(),
        "peak_label_zh": peak_sample.label_zh,
        "peak_label_en": peak_sample.label_en,
        "peak_time_local": peak_time_local,
        "sky_gradient_hex": sky_gradient(peak_sample, peak_elev),
        "solar_elevation_deg": (peak_elev * 100.0).round() / 100.0,
        "solar_azimuth_deg": (peak_az * 100.0).round() / 100.0,
        "cloud_base_km": (peak_base_km * 100.0).round() / 100.0,
        "aod550": (peak_aod * 1000.0).round() / 1000.0,
        "steps": step_rows,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_cloud_base_above_target_terrain_is_not_replaced_by_five_kilometers() {
        let mut payload = json!({
            "observer_elevation_asl_m": 20.0,
            "dominant_burnable_cloud_base_asl_mean_m": 50.0,
            "dominant_burnable_target_terrain_asl_mean_m": 0.0,
            "aerosol": {"aod550": 0.25},
            "steps": [{
                "solar_elevation_deg": -1.0,
                "instant_quality_index": 1.0,
                "dominant_burnable_cloud_base_asl_mean_m": 50.0,
                "dominant_burnable_target_terrain_asl_mean_m": 0.0
            }]
        });
        enrich_point_report(&mut payload);
        assert_eq!(payload["spectral_color"]["cloud_base_km"], 0.05);
    }

    #[test]
    fn agl_cloud_base_uses_target_terrain_when_converting_to_asl() {
        let mut payload = json!({
            "observer_elevation_asl_m": 900.0,
            "dominant_burnable_cloud_base_agl_mean_m": 50.0,
            "dominant_burnable_target_terrain_asl_mean_m": 400.0,
            "aerosol": {"aod550": 0.25},
            "steps": [{
                "solar_elevation_deg": -1.0,
                "instant_quality_index": 1.0
            }]
        });
        enrich_point_report(&mut payload);
        assert_eq!(payload["spectral_color"]["cloud_base_km"], 0.45);
    }

    #[test]
    fn faint_hangzhou_ec_spectrum_is_not_an_observer_visibility_veto() {
        let sample = compute_color(-2.891433, 1.14308, 10.15277);
        assert!(sample.luminance > 0.0 && sample.luminance < 0.0005);
        let mut payload = json!({
            "dominant_burnable_cloud_base_asl_mean_m": 10152.77,
            "aerosol": {"aod550": 1.14308},
            "steps": [{"solar_elevation_deg": -2.891433, "instant_quality_index": 0.25014}]
        });
        enrich_point_report(&mut payload);
        assert_eq!(payload["spectral_color"]["peak_label_zh"], "入射光谱极弱");
        assert!(
            payload["spectral_color"]["steps"][0]["luminance"]
                .as_f64()
                .unwrap()
                > 0.0
        );
    }

    #[test]
    fn earth_shadow_removes_direct_illumination_and_altitude_reduces_airmass() {
        let overhead = airmass(90., 0.);
        assert!((overhead.0 - 1.).abs() < 0.01 && (overhead.1 - 1.).abs() < 0.01);
        assert_eq!(airmass(-5., 2.), (f64::INFINITY, f64::INFINITY));
        let dark = compute_color(-5., 0.2, 2.);
        assert_eq!(dark.luminance, 0.);
        assert_eq!((dark.r, dark.g, dark.b), (0, 0, 0));
        assert!(airmass(30., 9.).0 < airmass(30., 1.).0 * 0.5);
    }

    #[test]
    fn deep_twilight_spectrum_does_not_invent_a_distant_sunlit_target() {
        let mut payload = json!({
            "dominant_burnable_cloud_base_asl_mean_m": 5000.0,
            "aerosol": { "aod550": 0.20 },
            "steps": [
                {
                    "solar_elevation_deg": -3.0,
                    "instant_quality_index": 1.2
                }
            ]
        });
        enrich_point_report(&mut payload);
        let step = &payload["spectral_color"]["steps"][0];
        assert_eq!(step["luminance"], 0.0);
        assert_eq!(step["label_en"], "Very Weak Incident Spectrum");
        assert_ne!(step["label_en"], "No Visible Glow");
    }

    #[test]
    fn zero_quality_report_has_no_glowing_color_label() {
        let mut payload = json!({"steps":[{"solar_elevation_deg":-1.,"instant_quality_index":0.}]});
        enrich_point_report(&mut payload);
        assert_eq!(
            payload["spectral_color"]["peak_label_en"],
            "No Visible Glow"
        );
        assert_eq!(payload["spectral_color"]["steps"][0]["luminance"], 0.);
    }

    #[test]
    fn negative_solar_elevation_reddens_spectrum_more_than_high_sun() {
        let high = compute_color(8.0, 0.05, 10.0);
        let low = compute_color(-2.0, 0.05, 10.0);
        assert!(high.r >= high.b);
        assert!(low.r > low.g, "expected warm shift at -2 deg: {low:?}");
        assert!(low.g < high.g || low.b < high.b);
    }

    #[test]
    fn enrich_point_report_attaches_valid_spectral_contract() {
        let mut payload = json!({
            "best_time_local": "2026-11-26T17:15:00+08:00",
            "dominant_burnable_cloud_base_agl_mean_m": 6200.0,
            "aerosol": { "aod550": 0.35 },
            "steps": [
                {
                    "offset_minutes": -10,
                    "valid": "2026-11-26T17:05:00+08:00",
                    "solar_elevation_deg": 0.8,
                    "solar_azimuth_deg": 245.0,
                    "quality_aod550": 0.35,
                    "instant_quality_index": 1.1
                },
                {
                    "offset_minutes": 0,
                    "valid": "2026-11-26T17:15:00+08:00",
                    "solar_elevation_deg": -1.4,
                    "solar_azimuth_deg": 247.2,
                    "quality_aod550": 0.38,
                    "instant_quality_index": 1.85
                }
            ]
        });
        enrich_point_report(&mut payload);
        let spectral = &payload["spectral_color"];
        assert_eq!(spectral["contract"], "firesky-spectral-color-v1");
        let hex = spectral["peak_hex"].as_str().unwrap();
        assert_eq!(hex.len(), 7);
        assert!(hex.starts_with('#'));
        assert_eq!(spectral["sky_gradient_hex"].as_array().unwrap().len(), 4);
        assert_eq!(spectral["steps"].as_array().unwrap().len(), 2);
        assert_eq!(spectral["solar_azimuth_deg"], 247.2);
    }

    #[test]
    fn enrich_point_report_aligns_valid_time_local_and_derives_offsets() {
        let mut payload = json!({
            "best_time_local": "2026-11-26T17:15:00+08:00",
            "dominant_burnable_cloud_base_agl_mean_m": 5400.0,
            "aerosol": { "aod550": 0.28 },
            "steps": [
                {
                    "valid_time_local": "2026-11-26T17:05:00+08:00",
                    "solar_elevation_deg": 1.2,
                    "solar_azimuth_deg": 244.0,
                    "instant_quality_index": 0.9
                },
                {
                    "valid_time_local": "2026-11-26T17:15:00+08:00",
                    "solar_elevation_deg": -1.3,
                    "solar_azimuth_deg": 246.5,
                    "instant_quality_index": 1.6
                },
                {
                    "valid_time_local": "2026-11-26T17:25:00+08:00",
                    "solar_elevation_deg": -3.1,
                    "solar_azimuth_deg": 248.0,
                    "instant_quality_index": 1.4
                }
            ]
        });
        enrich_point_report(&mut payload);
        let spectral = &payload["spectral_color"];
        assert_eq!(spectral["peak_time_local"], "2026-11-26T17:15:00+08:00");
        assert_eq!(spectral["solar_azimuth_deg"], 246.5);
        let steps = spectral["steps"].as_array().unwrap();
        assert_eq!(steps[0]["offset_minutes"], -10);
        assert_eq!(steps[0]["valid_time_local"], "2026-11-26T17:05:00+08:00");
        assert_eq!(steps[0]["is_peak"], false);
        assert_eq!(steps[1]["offset_minutes"], 0);
        assert_eq!(steps[1]["is_peak"], true);
        assert_eq!(steps[2]["offset_minutes"], 10);
        assert_eq!(steps[2]["is_peak"], false);
    }

    #[test]
    fn enrich_point_report_falls_back_to_highest_quality_when_best_time_unmatched() {
        let mut payload = json!({
            "best_time_local": "2026-11-26T17:99:00+08:00",
            "dominant_burnable_cloud_base_agl_mean_m": 5400.0,
            "aerosol": { "aod550": 0.28 },
            "steps": [
                {
                    "valid_time_local": "2026-11-26T17:05:00+08:00",
                    "solar_elevation_deg": 1.2,
                    "solar_azimuth_deg": 244.0,
                    "instant_quality_index": 0.5
                },
                {
                    "valid_time_local": "2026-11-26T17:15:00+08:00",
                    "solar_elevation_deg": -1.3,
                    "solar_azimuth_deg": 246.5,
                    "instant_quality_index": 1.1
                },
                {
                    "valid_time_local": "2026-11-26T17:25:00+08:00",
                    "solar_elevation_deg": -3.1,
                    "solar_azimuth_deg": 248.0,
                    "instant_quality_index": 1.9
                }
            ]
        });
        enrich_point_report(&mut payload);
        let spectral = &payload["spectral_color"];
        assert_eq!(spectral["peak_time_local"], "2026-11-26T17:25:00+08:00");
        let steps = spectral["steps"].as_array().unwrap();
        assert_eq!(steps[0]["is_peak"], false);
        assert_eq!(steps[1]["is_peak"], false);
        assert_eq!(steps[2]["is_peak"], true);
    }
}
