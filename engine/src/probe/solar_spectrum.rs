// Adapted from windy-plugin-fire-cloud-probe (MIT License).
// Copyright (c) 2026 SedimentaryCloud
// Attribution and license: third_party/windy-plugin-fire-cloud-probe-LICENSE.

pub const WEHRLI_1985_SPECTRUM_400_700_NM: [f64; 301] = [
    0.776133, 0.809255, 0.845431, 0.813014, 0.765798, 0.769086, 0.774254, 0.744421, 0.791402,
    0.829222, 0.753582, 0.780127, 0.848015, 0.833686, 0.821471, 0.816303, 0.840968, 0.824759,
    0.787644, 0.796101, 0.813484, 0.836035, 0.794691, 0.774489, 0.818182, 0.814423, 0.797980,
    0.768381, 0.742307, 0.720226, 0.613813, 0.663378, 0.783650, 0.794221, 0.799859, 0.797980,
    0.858821, 0.878318, 0.793282, 0.797745, 0.832041, 0.856942, 0.919662, 0.914494, 0.912849,
    0.892178, 0.872915, 0.933051, 0.952314, 0.940568, 0.980738, 1.000000, 0.952314, 0.919662,
    0.928588, 0.943622, 0.966643, 0.982147, 0.957247, 0.935870, 0.952079, 0.962885, 0.977919,
    0.974395, 0.944327, 0.944797, 0.931877, 0.925534, 0.942683, 0.936810, 0.909326, 0.915903,
    0.954428, 0.948086, 0.950435, 0.956307, 0.933991, 0.947851, 0.960301, 0.960536, 0.966643,
    0.969932, 0.967113, 0.950435, 0.937750, 0.893352, 0.812544, 0.812544, 0.880432, 0.910970,
    0.932817, 0.917782, 0.891708, 0.889829, 0.927883, 0.936810, 0.927179, 0.948790, 0.913319,
    0.902044, 0.899930, 0.862814, 0.871506, 0.900164, 0.894292, 0.908151, 0.929763, 0.909326,
    0.899460, 0.901809, 0.908386, 0.927414, 0.908621, 0.876674, 0.878318, 0.887479, 0.839323,
    0.798450, 0.794926, 0.818887, 0.860465, 0.878788, 0.876909, 0.874090, 0.905802, 0.914259,
    0.847545, 0.823585, 0.875969, 0.897111, 0.910031, 0.920601, 0.878083, 0.868687, 0.889124,
    0.904863, 0.907916, 0.882546, 0.890298, 0.878553, 0.847075, 0.858586, 0.871506, 0.871036,
    0.883721, 0.888889, 0.888889, 0.872915, 0.869157, 0.883721, 0.883486, 0.877848, 0.874090,
    0.876674, 0.888889, 0.892412, 0.874325, 0.862344, 0.854358, 0.845431, 0.858586, 0.862344,
    0.863989, 0.872680, 0.873620, 0.858821, 0.852948, 0.873855, 0.869392, 0.863049, 0.853653,
    0.844961, 0.873620, 0.886070, 0.880197, 0.869392, 0.864459, 0.870801, 0.856237, 0.849424,
    0.862109, 0.867982, 0.876204, 0.877144, 0.874090, 0.856942, 0.849894, 0.864928, 0.846136,
    0.790698, 0.805497, 0.846606, 0.845431, 0.847545, 0.839558, 0.836505, 0.843787, 0.843317,
    0.832276, 0.830867, 0.828048, 0.822410, 0.816068, 0.824524, 0.838149, 0.832746, 0.828753,
    0.827343, 0.823350, 0.820061, 0.810665, 0.811135, 0.811604, 0.796805, 0.798685, 0.805732,
    0.781301, 0.779892, 0.806906, 0.806906, 0.809255, 0.805262, 0.800329, 0.794691, 0.781301,
    0.773315, 0.782946, 0.798215, 0.798215, 0.793517, 0.782867, 0.770965, 0.773784, 0.776603,
    0.777778, 0.778952, 0.778482, 0.778013, 0.777308, 0.776603, 0.767912, 0.759220, 0.760864,
    0.762509, 0.763918, 0.765328, 0.759690, 0.754052, 0.743481, 0.732911, 0.744186, 0.755462,
    0.753817, 0.752173, 0.736434, 0.720695, 0.685929, 0.651163, 0.689922, 0.728682, 0.733850,
    0.739018, 0.735260, 0.731501, 0.732676, 0.733850, 0.727977, 0.722105, 0.724689, 0.727273,
    0.720226, 0.713178, 0.714353, 0.715527, 0.712943, 0.710359, 0.709890, 0.709420, 0.707071,
    0.704722, 0.703312, 0.701903, 0.698849, 0.695795, 0.690157, 0.684520, 0.687339, 0.690157,
    0.688748, 0.687339, 0.684285, 0.681231, 0.681231, 0.681231, 0.678412, 0.675593, 0.670895,
    0.666197, 0.668311, 0.670425, 0.661264,
];

pub const SPECTRAL_SERIES_BANDS: [(u16, &str); 5] = [
    (450, "#6f9dff"),
    (500, "#52d9b0"),
    (550, "#b6e36b"),
    (600, "#ffb35c"),
    (650, "#ff6b6b"),
];

pub fn city_light_spectrum() -> [f64; 301] {
    let mut values = [0.0; 301];
    for (index, value) in values.iter_mut().enumerate() {
        let wavelength = 400.0 + index as f64;
        let sodium = (-0.5 * ((wavelength - 589.0) / 5.0).powi(2)).exp();
        let amber = (-0.5 * ((wavelength - 610.0) / 9.0).powi(2)).exp();
        *value = sodium + 0.25 * amber;
    }
    let peak = values.iter().copied().fold(0.0_f64, f64::max);
    values.iter_mut().for_each(|value| *value *= 0.15 / peak);
    values
}

pub fn ozone_chappuis_tau_fixed(wavelength_nm: f64) -> f64 {
    0.5 * (-0.5 * ((wavelength_nm - 600.0) / 65.0).powi(2)).exp()
}

pub fn spectral_feature_at(wavelength_nm: f64) -> Option<(&'static str, &'static str)> {
    if !wavelength_nm.is_finite() || !(400.0..=700.0).contains(&wavelength_nm) {
        return None;
    }
    for (low, high, zh, en) in [
        (425.0, 435.0, "G 带", "G band"),
        (482.0, 490.0, "氢β线", "H-beta"),
        (514.0, 520.0, "镁b带", "Mg b"),
        (585.0, 593.0, "钠D线", "Na D"),
        (652.0, 660.0, "氢α线", "H-alpha"),
    ] {
        if (low..=high).contains(&wavelength_nm) {
            return Some((zh, en));
        }
    }
    match wavelength_nm {
        400.0..450.0 => Some(("紫蓝连续谱", "violet-blue continuum")),
        450.0..=680.0 => Some(("臭氧 Chappuis 带", "ozone Chappuis band")),
        680.0..=700.0 => Some(("红端连续谱", "red continuum")),
        _ => None,
    }
}

pub fn featured_spectral_markers() -> [(u16, &'static str, &'static str); 5] {
    [
        (430, "G 带", "G band"),
        (486, "氢β线", "H-beta"),
        (517, "镁b带", "Mg b"),
        (589, "钠D线", "Na D"),
        (656, "氢α线", "H-alpha"),
    ]
}

#[cfg(test)]
fn planck_shape(wavelength_nm: f64, temperature_k: f64) -> f64 {
    const C2: f64 = 1.4388e-2;
    let wavelength_m = wavelength_nm * 1.0e-9;
    let exponent = C2 / (wavelength_m * temperature_k);
    -5.0 * wavelength_m.ln() - exponent.exp_m1().ln()
}

pub fn fit_blackbody_temperature(spectrum: &[f64; 301]) -> Option<f64> {
    fit_blackbody_temperature_on_grid(spectrum, 1000.0, 50_000.0)
}

pub fn fit_blackbody_temperature_on_grid(
    spectrum: &[f64; 301],
    min_k: f64,
    max_k: f64,
) -> Option<f64> {
    const DARK_SPECTRUM_MAX: f64 = 1.0e-6;
    const C2: f64 = 1.4388e-2;
    if !min_k.is_finite()
        || !max_k.is_finite()
        || min_k < 1000.0
        || max_k > 50_000.0
        || min_k >= max_k
    {
        return None;
    }
    let peak = spectrum
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(0.0_f64, f64::max);
    if peak <= DARK_SPECTRUM_MAX {
        return None;
    }
    let mut target = [0.0_f64; 301];
    let mut target_sum = 0.0_f64;
    for (index, slot) in target.iter_mut().enumerate() {
        let wavelength_m = (400.0 + index as f64) * 1.0e-9;
        // Fold the temperature-independent `-5 ln(lam)` term into the target
        // once so each candidate temperature evaluates only `-ln(expm1(c2/(lam*T)))`.
        let value = (spectrum[index].max(peak * 1.0e-12) / peak).ln() + 5.0 * wavelength_m.ln();
        *slot = value;
        target_sum += value;
    }
    let target_mean = target_sum / 301.0;
    for value in &mut target {
        *value -= target_mean;
    }
    let inv_c2_over_lam: [f64; 301] =
        std::array::from_fn(|index| C2 / ((400.0 + index as f64) * 1.0e-9));
    let score = |temperature: f64| {
        let inv_t = 1.0 / temperature;
        let mut model = [0.0_f64; 301];
        let mut model_sum = 0.0_f64;
        for (slot, &c2_over_lam) in model.iter_mut().zip(&inv_c2_over_lam) {
            let value = -(c2_over_lam * inv_t).exp_m1().ln();
            *slot = value;
            model_sum += value;
        }
        let model_mean = model_sum / 301.0;
        let mut sse = 0.0_f64;
        for (&m, &o) in model.iter().zip(&target) {
            let diff = (m - model_mean) - o;
            sse += diff * diff;
        }
        sse
    };
    let mut low = min_k;
    let mut high = max_k;
    let mut best = 5778.0_f64.clamp(low, high);
    for step in [100.0, 10.0, 1.0] {
        let mut temperature = low;
        let mut local_best = f64::INFINITY;
        while temperature <= high {
            let candidate = score(temperature);
            if candidate < local_best {
                local_best = candidate;
                best = temperature;
            }
            temperature += step;
        }
        low = (best - step).max(min_k);
        high = (best + step).min(max_k);
    }
    Some(best)
}

pub fn adaptive_tone_map_sqrt(luminance: f64) -> f64 {
    if !luminance.is_finite() || luminance <= 0.0 {
        0.0
    } else {
        let linear = luminance.sqrt().clamp(0.0, 1.0);
        linear.powf(1.0 / 2.2)
    }
}

pub fn adaptive_tone_map_hybrid(luminance: f64) -> f64 {
    crate::glow_spectrum::log_reinhard_brightness(luminance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrum_and_city_curve_are_bounded() {
        assert_eq!(WEHRLI_1985_SPECTRUM_400_700_NM.len(), 301);
        assert!(WEHRLI_1985_SPECTRUM_400_700_NM
            .iter()
            .all(|v| (0.0..=1.0).contains(v)));
        let city = city_light_spectrum();
        assert!((city.iter().copied().fold(0.0_f64, f64::max) - 0.15).abs() < 1e-12);
    }

    #[test]
    fn spectral_markers_prefer_narrow_lines() {
        assert_eq!(spectral_feature_at(589.0), Some(("钠D线", "Na D")));
        assert_eq!(
            spectral_feature_at(620.0),
            Some(("臭氧 Chappuis 带", "ozone Chappuis band"))
        );
        assert_eq!(spectral_feature_at(700.1), None);
    }

    #[test]
    fn blackbody_grid_fit_recovers_solar_temperature() {
        let spectrum: [f64; 301] = std::array::from_fn(|i| planck_shape(400.0 + i as f64, 5778.0));
        let normalized = {
            let max = spectrum.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            std::array::from_fn(|i| (spectrum[i] - max).exp())
        };
        let fit = fit_blackbody_temperature(&normalized).unwrap();
        assert!((fit - 5778.0).abs() < 10.0, "{fit}");
    }
}
