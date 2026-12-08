// Adapted from windy-plugin-fire-cloud-probe (MIT License).
// Copyright (c) 2026 SedimentaryCloud
// Attribution and license: third_party/windy-plugin-fire-cloud-probe-LICENSE.

use super::thermo::SoundingLevel;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
pub struct SchemeHabit {
    scheme: &'static str,
    broad: &'static str,
    sub: &'static str,
    transition: bool,
}

pub fn scheme_habits(t: f64, si: f64) -> Vec<SchemeHabit> {
    let mut result = Vec::new();
    let ratio = crate::native::cloud::buck_water_to_ice_ratio(t);
    let wet = si >= ratio - 1.0;
    for scheme in [
        "Nakaya/Hallett-Mason",
        "Bailey & Hallett 2009",
        "Orikasa & Murakami 2015",
        "Um et al. 2015 (non-anvil)",
        "TTL cirrus (Woods 2018)",
    ] {
        if scheme == "TTL cirrus (Woods 2018)" && t > -40.0 {
            continue;
        }
        let (broad, sub, transition) = if t >= 0.0 {
            ("liquid", "liquid", false)
        } else if si < -0.001 {
            ("uncertain", "sublimating / no growth", false)
        } else {
            match scheme {
                "Nakaya/Hallett-Mason" => {
                    if t > -3.0 {
                        (
                            "plate",
                            if wet {
                                "thin / dendritic plate"
                            } else {
                                "thick plate"
                            },
                            false,
                        )
                    } else if t > -6.0 {
                        (
                            "column",
                            if wet { "needle" } else { "hollow column" },
                            false,
                        )
                    } else if t > -8.0 {
                        (
                            "column",
                            if wet { "hollow column" } else { "solid column" },
                            false,
                        )
                    } else if t > -12.0 {
                        (
                            "plate",
                            if wet { "sectored plate" } else { "thick plate" },
                            false,
                        )
                    } else if t > -17.0 {
                        ("plate", if wet { "dendrite" } else { "thick plate" }, false)
                    } else if t > -22.0 {
                        (
                            "plate",
                            if wet { "sectored plate" } else { "thick plate" },
                            false,
                        )
                    } else if t > -40.0 {
                        (
                            "prism",
                            if wet { "hollow prism" } else { "solid prism" },
                            false,
                        )
                    } else {
                        ("uncertain", "beyond classic diagram (< -40 C)", false)
                    }
                }
                "Bailey & Hallett 2009" => {
                    if t > -4.0 {
                        ("plate", "plate", false)
                    } else if t > -8.0 {
                        ("column", if si > 0.25 { "needle" } else { "column" }, false)
                    } else if t > -20.0 {
                        (
                            "plate",
                            if t <= -12.0 && t > -17.0 && si > 0.15 {
                                "dendrite"
                            } else if si > 0.15 {
                                "sectored plate"
                            } else {
                                "plate"
                            },
                            false,
                        )
                    } else if t > -40.0 {
                        (
                            "plate",
                            if si > 0.15 {
                                "polycrystalline plate / side planes"
                            } else {
                                "plate"
                            },
                            t < -35.0,
                        )
                    } else if t > -70.0 {
                        if si < 0.1 {
                            ("equant", "compact polycrystal", false)
                        } else {
                            (
                                "column",
                                if si < 0.25 {
                                    "short solid column"
                                } else {
                                    "bullet rosette"
                                },
                                t > -48.0,
                            )
                        }
                    } else {
                        ("column", "compact polycrystal / short column", false)
                    }
                }
                "Orikasa & Murakami 2015" => {
                    if t > -20.0 {
                        ("plate", "plate", false)
                    } else if t > -60.0 {
                        ("column", "single bullet", t > -25.0)
                    } else {
                        ("column", "column / bullet rosette", t > -65.0)
                    }
                }
                "Um et al. 2015 (non-anvil)" => {
                    if t > -20.0 {
                        ("plate", "plate", false)
                    } else if t > -55.0 {
                        ("column", "column (ubiquitous)", t > -50.0 && t < -40.0)
                    } else {
                        ("column", "column (non-anvil; plates minor)", false)
                    }
                }
                _ => {
                    if t > -60.0 {
                        ("equant", "quasi-spheroid (mixed)", true)
                    } else {
                        ("equant", "quasi-spheroid", t > -65.0)
                    }
                }
            }
        };
        result.push(SchemeHabit {
            scheme,
            broad,
            sub,
            transition,
        });
    }
    result
}

pub fn possible_habits(levels: &[SoundingLevel]) -> Value {
    let mut valid: Vec<_> = levels
        .iter()
        .filter(|l| l.z_asl_m.is_finite() && l.t_c.is_finite() && l.rh_pct.is_finite())
        .collect();
    valid.sort_by(|a, b| a.z_asl_m.total_cmp(&b.z_asl_m));
    let mut segments = Vec::new();
    let mut totals = BTreeMap::<(&str, &str), f64>::new();
    for pair in valid.windows(2) {
        let dz = pair[1].z_asl_m - pair[0].z_asl_m;
        if dz <= 0.0 {
            continue;
        }
        let n = (dz / 100.0).ceil() as usize;
        for i in 0..n {
            let f = (i as f64 + 0.5) / n as f64;
            let t = pair[0].t_c + (pair[1].t_c - pair[0].t_c) * f;
            if t >= 0.0 {
                continue;
            }
            let rh = pair[0].rh_pct + (pair[1].rh_pct - pair[0].rh_pct) * f;
            let ratio = crate::native::cloud::buck_water_to_ice_ratio(t);
            let si = rh / 100.0 * ratio - 1.0;
            let habits = scheme_habits(t, si);
            let mut unique = BTreeSet::new();
            for h in &habits {
                if unique.insert((h.broad, h.sub)) {
                    *totals.entry((h.broad, h.sub)).or_default() += dz / n as f64;
                }
            }
            let faceted: BTreeSet<_> = habits
                .iter()
                .map(|h| h.broad)
                .filter(|b| *b != "liquid" && *b != "uncertain")
                .collect();
            let mut segment = json!({"base_asl_m":(pair[0].z_asl_m+dz*i as f64/n as f64).round(),
                "top_asl_m":(pair[0].z_asl_m+dz*(i+1) as f64/n as f64).round(),"temperature_c":t,
                "ice_supersaturation_fraction":si,"mixed_phase_possible":t>= -38.0,
                "transition":faceted.len()>1 || habits.iter().any(|h|h.transition),
                "disagreement":faceted.len()>1,"schemes":habits});
            if let Some(last) = segments.last_mut().filter(|last: &&mut Value| {
                last["schemes"] == segment["schemes"]
                    && last["mixed_phase_possible"] == segment["mixed_phase_possible"]
                    && last["top_asl_m"] == segment["base_asl_m"]
            }) {
                last["top_asl_m"] = segment["top_asl_m"].take();
            } else {
                segments.push(segment);
            }
        }
    }
    let mut summary: Vec<_> = totals
        .into_iter()
        .map(|((broad, sub), thickness)| json!({"broad":broad,"sub":sub,"thickness_m":thickness}))
        .collect();
    summary.sort_by(|a, b| {
        b["thickness_m"]
            .as_f64()
            .unwrap()
            .total_cmp(&a["thickness_m"].as_f64().unwrap())
    });
    json!({"qualitative_possible_habits_not_probability":true,"segments":segments,"summary":summary})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literature_schemes_retain_cold_and_mixed_regimes() {
        let cold = scheme_habits(-65.0, 0.3);
        assert_eq!(cold.len(), 5);
        assert!(cold.iter().any(|h| h.sub == "bullet rosette"));
        assert!(cold.iter().any(|h| h.sub == "quasi-spheroid"));
        assert_eq!(scheme_habits(-15.0, 0.3).len(), 4);
        assert!(scheme_habits(-15.0, -0.1)
            .iter()
            .all(|h| h.broad == "uncertain"));
    }

    #[test]
    fn ec_normalized_cold_cirrus_activates_ttl_habit_regime() {
        for t in [-40.0_f64, -50.0, -60.0, -70.0] {
            let rh_water = f64::from(crate::native::cloud::normalize_rh_to_water(
                100.0,
                (273.15 + t) as f32,
                crate::native::cloud::RhReference::MixedOrIce,
            ));
            let levels = [
                SoundingLevel {
                    p_hpa: 250.0,
                    z_asl_m: 10_000.0,
                    z_agl_m: 10_000.0,
                    t_c: t,
                    td_c: t,
                    rh_pct: rh_water,
                    cloud_pct: 100.0,
                    u_ms: 10.0,
                    v_ms: 0.0,
                    is_surface: false,
                },
                SoundingLevel {
                    p_hpa: 200.0,
                    z_asl_m: 10_500.0,
                    z_agl_m: 10_500.0,
                    t_c: t,
                    td_c: t,
                    rh_pct: rh_water,
                    cloud_pct: 100.0,
                    u_ms: 10.0,
                    v_ms: 0.0,
                    is_surface: false,
                },
            ];
            let result = possible_habits(&levels);
            let segments = result["segments"].as_array().unwrap();
            assert!(!segments.is_empty(), "t={t}");
            let seg = &segments[0];
            let si = seg["ice_supersaturation_fraction"].as_f64().unwrap();
            assert!(si >= -0.001, "t={t} si={si} should stay saturated wrt ice");
            let schemes = seg["schemes"].as_array().unwrap();
            let ttl = schemes
                .iter()
                .find(|s| s["scheme"] == "TTL cirrus (Woods 2018)")
                .unwrap_or_else(|| panic!("t={t} missing TTL scheme: {schemes:?}"));
            assert_ne!(ttl["broad"], "uncertain", "t={t} got TTL uncertain: {ttl:?}");
        }
    }
}
