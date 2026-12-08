// Adapted from windy-plugin-fire-cloud-probe (MIT License).
// Copyright (c) 2026 SedimentaryCloud
// Attribution and license: third_party/windy-plugin-fire-cloud-probe-LICENSE.

use super::{ray_trace::Options, solar_spectrum, Mode};
use std::sync::LazyLock;

static CIE_XYZ_400_700: LazyLock<[[f64; 3]; 301]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let (x, y, z) = crate::glow_spectrum::cie_xyz(400.0 + i as f64);
        [x, y, z]
    })
});

pub(crate) static RAYLEIGH_FACTOR_400_700: LazyLock<[f64; 301]> =
    LazyLock::new(|| std::array::from_fn(|i| (550.0 / (400.0 + i as f64)).powf(4.08)));

pub(crate) static OZONE_VERTICAL_400_700: LazyLock<[f64; 301]> = LazyLock::new(|| {
    std::array::from_fn(|i| crate::glow_spectrum::ozone_tau_vertical(400.0 + i as f64))
});

pub(crate) static OZONE_CHAPPUIS_FIXED_400_700: LazyLock<[f64; 301]> = LazyLock::new(|| {
    std::array::from_fn(|i| solar_spectrum::ozone_chappuis_tau_fixed(400.0 + i as f64))
});

static WEHRLI_REFERENCE_Y: LazyLock<f64> = LazyLock::new(|| {
    let reference_xyz = xyz(&solar_spectrum::WEHRLI_1985_SPECTRUM_400_700_NM);
    (reference_xyz[0] * (0.2126 * 3.2406 - 0.7152 * 0.9689 + 0.0722 * 0.0557)
        + reference_xyz[1] * (-0.2126 * 1.5372 + 0.7152 * 1.8758 - 0.0722 * 0.204)
        + reference_xyz[2] * (-0.2126 * 0.4986 + 0.7152 * 0.0415 + 0.0722 * 1.057))
        .max(1e-9)
});

static FLAT_XYZ: LazyLock<[f64; 3]> = LazyLock::new(|| xyz(&[1.0; 301]));

static COMPAT_BLUE_UNIT: LazyLock<[f64; 301]> = LazyLock::new(|| {
    let blue = std::array::from_fn(|i| ((300.0 - i as f64) / 300.0).powi(2));
    let norm = xyz(&blue)[1].max(1e-12);
    blue.map(|value| value / norm)
});

static CITY_LIGHT_XYZ: LazyLock<[f64; 3]> =
    LazyLock::new(|| xyz(&solar_spectrum::city_light_spectrum()));

fn xyz(spectrum: &[f64; 301]) -> [f64; 3] {
    let table = &*CIE_XYZ_400_700;
    let mut total = [0.0; 3];
    for i in 0..301 {
        let intensity = spectrum[i].max(0.0);
        let [x, y, z] = table[i];
        total[0] += intensity * x;
        total[1] += intensity * y;
        total[2] += intensity * z;
    }
    total
}

#[inline]
fn xyz_color(xyz: [f64; 3], mode: Mode, exposure: f64) -> (String, f64) {
    let [x, y, z] = xyz;
    let rgb = [
        3.2406 * x - 1.5372 * y - 0.4986 * z,
        -0.9689 * x + 1.8758 * y + 0.0415 * z,
        0.0557 * x - 0.2040 * y + 1.0570 * z,
    ];
    let lum_y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    let luminance = (lum_y / *WEHRLI_REFERENCE_Y).max(0.0);
    let brightness = if mode == Mode::Hybrid {
        solar_spectrum::adaptive_tone_map_hybrid(luminance * exposure)
    } else {
        (luminance * exposure).max(0.0).sqrt().min(1.0)
    };
    let channels = rgb.map(|v| {
        let linear = if lum_y > 1e-12 {
            (v / lum_y * brightness).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if mode == Mode::Hybrid {
            crate::glow_spectrum::gamma_srgb(linear)
        } else {
            (linear.powf(1.0 / 2.2) * 255.0).round() as u8
        }
    });
    (
        format!("#{:02X}{:02X}{:02X}", channels[0], channels[1], channels[2]),
        luminance,
    )
}

pub(crate) fn spectrum_color(spectrum: &[f64; 301], mode: Mode, exposure: f64) -> (String, f64) {
    xyz_color(xyz(spectrum), mode, exposure)
}

fn sky_spectrum(elevation: f64, options: &Options) -> [f64; 301] {
    const Z_STEPS: usize = 241; // 0..=60_000 step 250
    let twilight = if elevation < 0.0 {
        (elevation / 3.0).exp()
    } else {
        1.0
    };
    let mass = 1.0 / elevation.max(0.0).to_radians().sin().max(0.03);
    let is_hybrid = options.mode == Mode::Hybrid;
    let ray_height = if is_hybrid { 7500.0 } else { 8500.0 };
    let aer_height = options.scale_height_km * 1000.0;
    let inv_ray_height = 1.0 / ray_height;
    let inv_aer_height = 1.0 / aer_height;

    let mut rho_ray = [0.0f64; Z_STEPS];
    let mut rho_aer = [0.0f64; Z_STEPS];
    let mut masses = [(0.0f64, 0.0f64, 0.0f64); Z_STEPS];
    // `airmass_with_scale_height` clamps altitude to 18.0 km (zi == 72);
    // reuse that exact value for 18.25..60.0 km to skip 168 redundant 512-step integrals.
    const AIRMASS_CLAMP_ZI: usize = 72;
    for zi in 0..Z_STEPS {
        let z = (zi * 250) as f64;
        rho_ray[zi] = (-z * inv_ray_height).exp();
        rho_aer[zi] = (-z * inv_aer_height).exp();
        if is_hybrid {
            masses[zi] = if zi <= AIRMASS_CLAMP_ZI {
                crate::glow_spectrum::airmass_with_scale_height(
                    elevation,
                    z / 1000.0,
                    options.scale_height_km,
                )
            } else {
                masses[AIRMASS_CLAMP_ZI]
            };
        }
    }

    let ray_factors = &*RAYLEIGH_FACTOR_400_700;
    let ozone_vert = &*OZONE_VERTICAL_400_700;
    let ozone_fixed = &*OZONE_CHAPPUIS_FIXED_400_700;
    let ray_base = if is_hybrid { 0.098 } else { 0.1 };
    let mut result = [0.0; 301];
    let mut global_boost = 1.0_f64;

    for (i, value) in result.iter_mut().enumerate() {
        let wavelength = 400.0 + i as f64;
        let ray_tau = ray_base * ray_factors[i];
        let aerosol_tau = options.aod550 * (550.0 / wavelength).powf(options.angstrom);
        let tau = ray_tau + aerosol_tau;
        let ssa = if tau > 1e-9 {
            (ray_tau + 0.93 * aerosol_tau) / tau
        } else {
            1.0
        };
        let scatter = 1.0 - (-tau * mass * 0.5).exp();
        let boost = (1.0 + 0.55 * ssa * scatter + 0.18 * (ssa * scatter).powi(2)).min(2.4);
        global_boost = global_boost.max(boost);
        let wehrli = solar_spectrum::WEHRLI_1985_SPECTRUM_400_700_NM[i];
        let ray_scat_base = ray_tau * inv_ray_height;
        let aer_scat_base = aerosol_tau * 0.93 * inv_aer_height;
        let o3_base = if is_hybrid {
            ozone_vert[i] * 0.7
        } else {
            ozone_fixed[i]
        };
        let mut acc = 0.0f64;
        for zi in 0..Z_STEPS {
            let rr = rho_ray[zi];
            let ra = rho_aer[zi];
            let (sun_tau, ozone) = if is_hybrid {
                let (mr, ma, mo) = masses[zi];
                if !mr.is_finite() || !mo.is_finite() {
                    continue;
                }
                let aer_term = if aerosol_tau > 0.0 {
                    if !ma.is_finite() {
                        continue;
                    }
                    aerosol_tau * ma
                } else {
                    0.0
                };
                (ray_tau * mr + aer_term, o3_base * mo)
            } else {
                (mass * (ray_tau * rr + aerosol_tau * ra), o3_base)
            };
            let down_tau = ray_tau * (1.0 - rr) + aerosol_tau * (1.0 - ra);
            let atten = (-(sun_tau + ozone + down_tau)).exp();
            let scattering = ray_scat_base * rr + aer_scat_base * ra;
            acc += scattering * wehrli * atten * 250.0;
        }
        *value = acc * 2.2 * twilight * if is_hybrid { boost } else { 1.0 };
    }
    if !is_hybrid {
        result.iter_mut().for_each(|value| *value *= global_boost);
    }
    result
}

pub(crate) fn build(sun: &[f64; 301], elevation: f64, options: &Options) -> [[String; 20]; 10] {
    let mut sky = sky_spectrum(elevation, options);
    if options.mode == Mode::SunsetbotCompat {
        let y = xyz(&sky)[1];
        let unit = &*COMPAT_BLUE_UNIT;
        sky = std::array::from_fn(|i| unit[i] * y);
    }
    sky.iter_mut().for_each(|v| *v *= 0.12);

    // Every spectral component is non-negative, so CIE XYZ projection is exact
    // under linear combination across the 20x10 palette grid.
    let sun_xyz = xyz(sun);
    let sky_xyz = xyz(&sky);
    let flat_xyz = *FLAT_XYZ;
    let flat_y = flat_xyz[1].max(1e-12);
    let city_xyz = *CITY_LIGHT_XYZ;
    let sigmoid = |v: f64| 1.0 / (1.0 + (-8.0 * (v - 0.3)).exp());
    let sig0 = sigmoid(0.0);
    let sig_span = sigmoid(1.0) - sig0;
    let col_base_xyz: [[f64; 3]; 20] = std::array::from_fn(|column| {
        let mix = (sigmoid(column as f64 / 19.0) - sig0) / sig_span;
        [
            sun_xyz[0] * (1.0 - mix) + sky_xyz[0] * mix,
            sun_xyz[1] * (1.0 - mix) + sky_xyz[1] * mix,
            sun_xyz[2] * (1.0 - mix) + sky_xyz[2] * mix,
        ]
    });
    let col_gray: [f64; 20] = std::array::from_fn(|column| col_base_xyz[column][1] / flat_y);

    std::array::from_fn(|row| {
        let haze = row as f64 / 9.0;
        let keep = 1.0 - 0.78 * haze;
        let desat = 0.78 * haze;
        let dim = 1.0 - 0.55 * haze;
        let city_w = 0.004 * haze;
        std::array::from_fn(|column| {
            let base = col_base_xyz[column];
            let gray = col_gray[column];
            let cell_xyz = [
                (base[0] * keep + gray * flat_xyz[0] * desat) * dim + city_xyz[0] * city_w,
                (base[1] * keep + gray * flat_xyz[1] * desat) * dim + city_xyz[1] * city_w,
                (base[2] * keep + gray * flat_xyz[2] * desat) * dim + city_xyz[2] * city_w,
            ];
            xyz_color(cell_xyz, options.mode, 3.5).0
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hybrid_zero_aod_twilight_sky_stays_non_black() {
        let sky = sky_spectrum(-2.0, &Options {
            mode: Mode::Hybrid,
            base_m: 8000.0,
            aod550: 0.0,
            scale_height_km: 1.4,
            angstrom: 1.3,
            polyline_step_km: 10.0,
            overlap: crate::probe::overlap::DEFAULT_CLOUD_OVERLAP_POINTS.to_vec(),
            phase: crate::probe::overlap::DEFAULT_CLOUD_PHASE_POINTS.to_vec(),
        });
        assert!(sky.iter().all(|v| v.is_finite() && *v >= 0.0));
        assert!(sky.iter().any(|v| *v > 0.0), "expected sunlit upper-air sky scattering");
        let grid = build(
            &[0.0; 301],
            -2.0,
            &Options {
                mode: Mode::Hybrid,
                base_m: 8000.0,
                aod550: 0.0,
                scale_height_km: 1.4,
                angstrom: 1.3,
                polyline_step_km: 10.0,
                overlap: crate::probe::overlap::DEFAULT_CLOUD_OVERLAP_POINTS.to_vec(),
                phase: crate::probe::overlap::DEFAULT_CLOUD_PHASE_POINTS.to_vec(),
            },
        );
        assert_ne!(grid[0][19], "#000000");
    }
}
