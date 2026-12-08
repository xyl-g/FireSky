//! Float32 cloud optics shared by regional derivation and the standalone engine.

use std::slice;

pub const OPTICS_INPUT_FIELDS: usize = 4;
pub const OPTICS_OUTPUT_FIELDS: usize = 2;
pub const PROFILE_FIELDS: usize = 24;
pub const EFFECTIVE_FIELDS: usize = 5;

pub fn condensate_component(value: f32) -> f32 {
    if !value.is_finite() || value <= 0.0 {
        0.0
    } else {
        ((value.max(1e-12).log10() + 7.0) / 3.5).clamp(0.0, 1.0)
    }
}

fn nan_to_num(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(f32::MIN, f32::MAX)
    }
}

/// Relative humidity saturation reference used by the upstream NWP model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RhReference {
    /// Saturation vapor pressure over liquid water at all temperatures (GFS convention).
    #[default]
    Water,
    /// Mixed water/ice saturation vapor pressure below 0 C (ECMWF IFS convention).
    MixedOrIce,
}

/// Converts model relative humidity (%) to the unified over-water RH benchmark.
///
/// Below 273.16 K, ECMWF IFS reports RH relative to a mixed liquid/ice saturation
/// vapor pressure (`e_s,mix = alpha * e_s,w + (1 - alpha) * e_s,i`), which inflates
/// upper-tropospheric cirrus RH relative to GFS's over-water RH. Converting to
/// over-water RH removes the systematic EC-vs-GFS high-cirrus bias.
pub fn buck_es_water_ice_hpa(t_c: f64) -> (f64, f64) {
    // Buck / WMO saturation vapor pressures over water and ice (hPa).
    let es_water = 6.1121 * ((18.678 - t_c / 234.5) * (t_c / (257.14 + t_c))).exp();
    let es_ice = 6.1115 * ((23.036 - t_c / 333.7) * (t_c / (279.82 + t_c))).exp();
    (es_water, es_ice)
}

pub fn buck_water_to_ice_ratio(t_c: f64) -> f64 {
    let (es_water, es_ice) = buck_es_water_ice_hpa(t_c);
    es_water / es_ice.max(1e-12)
}

pub fn normalize_rh_to_water(rh_percent: f32, temperature_k: f32, reference: RhReference) -> f32 {
    if !rh_percent.is_finite()
        || reference == RhReference::Water
        || !temperature_k.is_finite()
        || temperature_k >= 273.16
    {
        return rh_percent;
    }
    let t_c = f64::from(temperature_k) - 273.15;
    let (es_water, es_ice) = buck_es_water_ice_hpa(t_c);
    // ECMWF IFS Cycle 47r1/48r1 mixed-phase liquid fraction alpha(T).
    let alpha = ((f64::from(temperature_k) - 250.16) / (273.16 - 250.16))
        .clamp(0.0, 1.0)
        .powi(2);
    let es_mix = alpha * es_water + (1.0 - alpha) * es_ice;
    let ratio = (es_mix / es_water.max(1e-9)).clamp(0.1, 1.0);
    (f64::from(rh_percent) * ratio) as f32
}

/// Physical vertical cloud optical depth `tau = beta_ext * dz` from cloud
/// liquid/ice mixing ratios, air density `rho(p, T) = p / (R_d * T)`, and
/// in-cloud effective radii (`r_eff,w = 10 um`, `r_eff,i = 30 um`).
pub fn physical_optical_depth(
    pressure_hpa: f32,
    temperature_k: f32,
    fraction_percent: f32,
    liquid_kg_kg: f32,
    ice_kg_kg: f32,
    thickness_m: f32,
) -> Option<f32> {
    if !pressure_hpa.is_finite()
        || pressure_hpa <= 0.0
        || !temperature_k.is_finite()
        || temperature_k <= 120.0
        || !thickness_m.is_finite()
        || thickness_m <= 0.0
    {
        return None;
    }
    let has_condensate = liquid_kg_kg.is_finite() || ice_kg_kg.is_finite();
    if !has_condensate {
        return None;
    }
    let q_liq = nan_to_num(liquid_kg_kg).max(0.0);
    let q_ice = nan_to_num(ice_kg_kg).max(0.0);
    if q_liq + q_ice <= 0.0 {
        return Some(0.0);
    }
    let _ = fraction_percent;
    const R_DRY_AIR: f32 = 287.05;
    const RHO_WATER: f32 = 1_000.0;
    const RHO_ICE: f32 = 917.0;
    const R_EFF_WATER_M: f32 = 10.0e-6;
    const R_EFF_ICE_M: f32 = 30.0e-6;
    // Reference in-cloud enhancement factor (1 / 0.5 = 2.0) keeps layer opacity
    // independent of fractional grid cover and strictly monotonic when bridging decks.
    const IN_CLOUD_ENHANCEMENT: f32 = 2.0;
    let rho_air = (pressure_hpa * 100.0) / (R_DRY_AIR * temperature_k);
    let beta_water = 1.5 * rho_air * (q_liq * IN_CLOUD_ENHANCEMENT) / (RHO_WATER * R_EFF_WATER_M);
    let beta_ice = 1.5 * rho_air * (q_ice * IN_CLOUD_ENHANCEMENT) / (RHO_ICE * R_EFF_ICE_M);
    Some(((beta_water + beta_ice) * thickness_m).max(0.0))
}

pub fn optics(rh: f32, fraction: f32, liquid: f32, ice: f32) -> [f32; 2] {
    let total = nan_to_num(liquid).max(0.0) + nan_to_num(ice).max(0.0);
    let condensate = condensate_component(total);
    let has_condensate = liquid.is_finite() || ice.is_finite();
    let rh_opacity = ((nan_to_num(rh) - 82.0) / 16.0).clamp(0.0, 1.0);
    if fraction.is_finite() {
        let presence = (fraction / 100.0).clamp(0.0, 1.0);
        let opacity = if fraction > 0.0 {
            let optical = if has_condensate {
                (0.15 + 0.85 * condensate).clamp(0.0, 1.0)
            } else {
                (0.35 + 0.65 * rh_opacity).clamp(0.0, 1.0)
            };
            (0.22 * rh_opacity + 0.78 * optical).clamp(0.0, 1.0)
        } else {
            0.0
        };
        [presence, opacity]
    } else if has_condensate {
        [
            condensate,
            (0.22 * rh_opacity + 0.78 * condensate).clamp(0.0, 1.0),
        ]
    } else {
        // Humidity alone does not establish a model cloud.
        [0.0, 0.0]
    }
}

/// Microphysics-aware cloud optics with unified over-water RH normalization and
/// physical `beta_ext * dz` optical depth when pressure, temperature, thickness,
/// and condensate are available.
#[allow(clippy::too_many_arguments)]
pub fn optics_with_microphysics(
    rh: f32,
    fraction: f32,
    liquid: f32,
    ice: f32,
    pressure_hpa: f32,
    temperature_k: f32,
    thickness_m: f32,
    rh_ref: RhReference,
) -> [f32; 2] {
    let rh_water = normalize_rh_to_water(rh, temperature_k, rh_ref);
    let base = optics(rh_water, fraction, liquid, ice);
    if base[0] <= 0.0 {
        return base;
    }
    let Some(tau) = physical_optical_depth(
        pressure_hpa,
        temperature_k,
        fraction,
        liquid,
        ice,
        thickness_m,
    ) else {
        return base;
    };
    if tau <= 0.0 {
        return base;
    }
    let rh_opacity = ((nan_to_num(rh_water) - 82.0) / 16.0).clamp(0.0, 1.0);
    // Map vertical optical depth tau -> twilight slant-path cloud opacity
    // (tau ~ 0.16 thin cirrus -> ~0.40, tau ~ 1.0 altostratus -> ~0.96).
    let physical_opacity = (1.0 - (-tau * 3.2).exp()).clamp(0.0, 1.0);
    let blended = (0.22 * rh_opacity + 0.78 * (0.15 + 0.85 * physical_opacity).clamp(0.0, 1.0))
        .clamp(0.0, 1.0);
    [base[0], blended]
}

pub fn effective_profile(profile: &[f32; PROFILE_FIELDS]) -> [f32; EFFECTIVE_FIELDS] {
    let presence = nan_to_num(profile[13]).clamp(0.0, 1.0);
    let fraction = if !profile[6].is_finite() && profile[14].round_ties_even() == 300.0 {
        profile[7]
    } else {
        profile[6]
    };
    let opacity = optics(profile[0], fraction, profile[11], profile[12])[1];
    let amount = if fraction.is_finite() {
        (nan_to_num(fraction) / 100.0).clamp(0.0, 1.0)
    } else {
        presence
    };
    let explicit = fraction.is_finite() || profile[11].is_finite() || profile[12].is_finite();
    [
        amount,
        amount,
        opacity,
        fraction,
        if explicit { 1.0 } else { 0.0 },
    ]
}

unsafe fn map_rows<const INPUT: usize, const OUTPUT: usize>(
    input: *const f32,
    len: usize,
    output: *mut f32,
    function: impl Fn(&[f32; INPUT]) -> [f32; OUTPUT],
) -> i32 {
    let max = isize::MAX as usize / std::mem::size_of::<f32>() / INPUT.max(OUTPUT);
    if len > max {
        return -1;
    }
    if len == 0 {
        return 0;
    }
    if input.is_null() || output.is_null() {
        return -1;
    }
    let input = slice::from_raw_parts(input, len * INPUT);
    let output = slice::from_raw_parts_mut(output, len * OUTPUT);
    for (row, target) in input
        .chunks_exact(INPUT)
        .zip(output.chunks_exact_mut(OUTPUT))
    {
        target.copy_from_slice(&function(row.try_into().unwrap()));
    }
    0
}

/// # Safety
/// Input holds len * 4 floats; output holds len * 2 floats, without overlap.
#[no_mangle]
pub unsafe extern "C" fn firesky_cloud_optics(
    input: *const f32,
    len: usize,
    output: *mut f32,
) -> i32 {
    map_rows(input, len, output, |row: &[f32; 4]| {
        optics(row[0], row[1], row[2], row[3])
    })
}

/// # Safety
/// Input holds len * 24 floats; output holds len * 5 floats, without overlap.
#[no_mangle]
pub unsafe extern "C" fn firesky_cloud_effective_profiles(
    input: *const f32,
    len: usize,
    output: *mut f32,
) -> i32 {
    map_rows(input, len, output, effective_profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_condensate_is_not_an_explicit_zero_thickness_measurement() {
        let unknown = optics(100., 80., f32::NAN, f32::NAN);
        let zero = optics(100., 80., 0., 0.);
        assert_eq!(unknown[0], zero[0]);
        assert_eq!(unknown[1], 1.0);
        assert!(zero[1] < 0.5);
        assert_eq!(optics(100., 0., f32::NAN, f32::NAN), [0.; 2]);
    }

    #[test]
    fn humidity_is_not_a_cloud_and_explicit_zero_is_authoritative() {
        assert_eq!(optics(100.0, f32::NAN, f32::NAN, f32::NAN), [0.0; 2]);
        assert_eq!(optics(100.0, 0.0, 1e-3, 1e-3), [0.0; 2]);
        assert_eq!(optics(100.0, 11.0, 1e-3, 1e-3)[0], 0.11);
    }

    #[test]
    fn cloud_fraction_and_opacity_are_not_multiplied_twice() {
        let thin = optics(90.0, 10.0, 1e-6, 0.0);
        let full = optics(90.0, 100.0, 1e-6, 0.0);
        assert_eq!(thin[1], full[1]);
        assert_eq!(full[0], 1.0);
    }

    #[test]
    fn condensate_mapping_is_continuous_across_thin_cloud_amounts() {
        let low = optics(100.0, f32::NAN, 1e-5, 0.0);
        let higher = optics(100.0, f32::NAN, 1e-4, 0.0);
        assert!((low[0] - (2.0 / 3.5)).abs() < 1e-6);
        assert!((higher[0] - (3.0 / 3.5)).abs() < 1e-6);
        assert!(higher[0] > low[0]);
    }

    #[test]
    fn high_fraction_fallback_uses_ties_to_even_and_preserves_explicit_fraction() {
        let mut profile = [f32::NAN; PROFILE_FIELDS];
        profile[7] = 40.0;
        profile[14] = 300.5;
        assert_eq!(effective_profile(&profile)[0], 0.4);
        profile[6] = 11.0;
        assert_eq!(effective_profile(&profile)[0], 0.11);
        profile[6] = f32::NAN;
        profile[14] = 500.0;
        assert!(effective_profile(&profile)[3].is_nan());
        assert_eq!(effective_profile(&profile)[4], 0.0);
    }

    #[test]
    fn ffi_bounds_are_checked_before_slicing() {
        unsafe {
            assert_eq!(
                firesky_cloud_optics(std::ptr::null(), 1, std::ptr::null_mut()),
                -1
            );
            assert_eq!(
                firesky_cloud_effective_profiles(
                    std::ptr::null(),
                    usize::MAX,
                    std::ptr::null_mut()
                ),
                -1
            );
            assert_eq!(
                firesky_cloud_optics(std::ptr::null(), 0, std::ptr::null_mut()),
                0
            );
        }
    }

    #[test]
    fn ec_mixed_ice_rh_normalizes_down_to_gfs_water_reference_in_cold_cirrus() {
        assert_eq!(
            normalize_rh_to_water(85.0, 280.0, RhReference::MixedOrIce),
            85.0
        );
        let rh_w = normalize_rh_to_water(95.0, 233.15, RhReference::MixedOrIce);
        assert!(rh_w > 60.0 && rh_w < 68.0, "rh_w={rh_w}");
        assert_eq!(
            normalize_rh_to_water(95.0, 233.15, RhReference::Water),
            95.0
        );
    }

    #[test]
    fn physical_optical_depth_scales_with_density_condensate_and_thickness() {
        let tau_thin_ice = physical_optical_depth(300.0, 230.0, 80.0, 0.0, 4.0e-6, 1500.0).unwrap();
        let tau_thick_liq =
            physical_optical_depth(850.0, 280.0, 80.0, 2.0e-4, 0.0, 1000.0).unwrap();
        assert!(
            tau_thin_ice > 0.05 && tau_thin_ice < 0.5,
            "tau_thin_ice={tau_thin_ice}"
        );
        assert!(tau_thick_liq > 20.0, "tau_thick_liq={tau_thick_liq}");
    }
}
