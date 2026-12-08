// Adapted from windy-plugin-fire-cloud-probe (MIT License).
// Copyright (c) 2026 SedimentaryCloud
// Attribution and license: third_party/windy-plugin-fire-cloud-probe-LICENSE.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const RD: f64 = 287.04;
const EPS: f64 = 0.622;
const CPD: f64 = 1004.0;
const G: f64 = 9.80665;
const KAPPA: f64 = RD / CPD;

fn nan_f64() -> f64 {
    f64::NAN
}

fn de_f64_or_nan<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    Ok(Option::<f64>::deserialize(deserializer)?.unwrap_or(f64::NAN))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SoundingLevel {
    pub p_hpa: f64,
    pub z_asl_m: f64,
    pub z_agl_m: f64,
    pub t_c: f64,
    #[serde(default = "nan_f64", deserialize_with = "de_f64_or_nan")]
    pub td_c: f64,
    #[serde(default = "nan_f64", deserialize_with = "de_f64_or_nan")]
    pub rh_pct: f64,
    #[serde(default = "nan_f64", deserialize_with = "de_f64_or_nan")]
    pub cloud_pct: f64,
    #[serde(default = "nan_f64", deserialize_with = "de_f64_or_nan")]
    pub u_ms: f64,
    #[serde(default = "nan_f64", deserialize_with = "de_f64_or_nan")]
    pub v_ms: f64,
    #[serde(default)]
    pub is_surface: bool,
}

pub fn saturation_vapor_pressure_pa(t_c: f64) -> f64 {
    611.2 * (17.67 * t_c / (t_c + 243.5)).exp()
}

pub fn saturation_vapor_pressure_ice_pa(t_c: f64) -> f64 {
    611.2 * (22.46 * t_c / (t_c + 272.62)).exp()
}

pub fn dewpoint_from_vapor_pressure_c(e_pa: f64) -> f64 {
    if !e_pa.is_finite() || e_pa <= 0.0 {
        return f64::NAN;
    }
    let log = (e_pa.max(1e-6) / 611.2).ln();
    243.5 * log / (17.67 - log)
}

pub fn dewpoint_from_temperature_rh_c(t_c: f64, rh_pct: f64) -> f64 {
    if !t_c.is_finite() || !rh_pct.is_finite() {
        return f64::NAN;
    }
    let e = saturation_vapor_pressure_pa(t_c) * (rh_pct / 100.0).clamp(0.001, 1.2);
    dewpoint_from_vapor_pressure_c(e)
}

pub fn mixing_ratio(e_pa: f64, p_hpa: f64) -> f64 {
    EPS * e_pa / (p_hpa * 100.0 - e_pa).max(1e-6)
}

pub fn potential_temperature_k(t_k: f64, p_hpa: f64) -> f64 {
    t_k * (1000.0 / p_hpa.max(1.0)).powf(KAPPA)
}

pub fn virtual_temperature_k(t_k: f64, mixing_ratio: f64) -> f64 {
    t_k * (1.0 + mixing_ratio / EPS) / (1.0 + mixing_ratio)
}

pub fn wet_bulb_c(t_c: f64, td_c: f64, p_hpa: f64) -> f64 {
    if !t_c.is_finite() || !td_c.is_finite() || !p_hpa.is_finite() || p_hpa <= 0.0 {
        return f64::NAN;
    }
    let target = theta_e_k(t_c, td_c, p_hpa);
    let (mut lo, mut hi) = (-150.0, 80.0);
    for _ in 0..60 {
        let mid = (lo + hi) * 0.5;
        if theta_e_k(mid, mid, p_hpa) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

fn latent_heat_j_kg(t_k: f64) -> f64 {
    2.501e6 - 2370.0 * (t_k - 273.15)
}

pub fn moist_lapse_rate_k_per_pa(t_k: f64, p_hpa: f64) -> f64 {
    let rs = mixing_ratio(saturation_vapor_pressure_pa(t_k - 273.15), p_hpa);
    let lv = latent_heat_j_kg(t_k);
    (RD * t_k + lv * rs) / (p_hpa.max(1.0) * 100.0 * (CPD + lv * lv * rs * EPS / (RD * t_k * t_k)))
}

pub fn moist_lapse_rate_k_per_m(t_c: f64, p_hpa: f64) -> f64 {
    let t_k = t_c + 273.15;
    let es_hpa = saturation_vapor_pressure_pa(t_c) / 100.0;
    let rs = EPS * es_hpa / (p_hpa - es_hpa).max(0.01);
    let lv = latent_heat_j_kg(t_k);
    G * (1.0 + lv * rs / (RD * t_k)) / (CPD + lv * lv * rs * EPS / (RD * t_k * t_k))
}

fn lcl(t_c: f64, td_c: f64, p_hpa: f64) -> (f64, f64) {
    let t_k = t_c + 273.15;
    let td_k = td_c + 273.15;
    let lcl_k = 1.0 / (1.0 / (td_k - 56.0) + (t_k / td_k).ln() / 800.0) + 56.0;
    let p = p_hpa * (lcl_k / t_k).powf(1.0 / KAPPA);
    (p, lcl_k - 273.15)
}

fn theta_e_k(t_c: f64, td_c: f64, p_hpa: f64) -> f64 {
    let tlcl = lcl(t_c, td_c, p_hpa).1 + 273.15;
    let r = mixing_ratio(saturation_vapor_pressure_pa(td_c), p_hpa);
    potential_temperature_k(t_c + 273.15, p_hpa) * (latent_heat_j_kg(tlcl) * r / (CPD * tlcl)).exp()
}

fn interpolate_wind(levels: &[SoundingLevel], height_agl_m: f64) -> [f64; 2] {
    if levels.is_empty() {
        return [0.0; 2];
    }
    if height_agl_m <= levels[0].z_agl_m {
        return [levels[0].u_ms, levels[0].v_ms];
    }
    for pair in levels.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if height_agl_m <= b.z_agl_m {
            let fraction =
                ((height_agl_m - a.z_agl_m) / (b.z_agl_m - a.z_agl_m).max(1e-6)).clamp(0.0, 1.0);
            return [
                a.u_ms + (b.u_ms - a.u_ms) * fraction,
                a.v_ms + (b.v_ms - a.v_ms) * fraction,
            ];
        }
    }
    let last = levels.last().unwrap();
    [last.u_ms, last.v_ms]
}

fn mean_wind(levels: &[SoundingLevel], top_m: f64) -> [f64; 2] {
    let samples = 24;
    let mut sum = [0.0; 2];
    for i in 0..=samples {
        let wind = interpolate_wind(levels, top_m * i as f64 / samples as f64);
        sum[0] += wind[0];
        sum[1] += wind[1];
    }
    [sum[0] / (samples + 1) as f64, sum[1] / (samples + 1) as f64]
}

fn storm_relative_helicity(levels: &[SoundingLevel], top_m: f64, storm: [f64; 2]) -> f64 {
    let count = 60;
    let mut total = 0.0;
    let mut previous = interpolate_wind(levels, 0.0);
    for index in 1..=count {
        let current = interpolate_wind(levels, top_m * index as f64 / count.max(1) as f64);
        total += (current[0] - storm[0]) * (previous[1] - storm[1])
            - (previous[0] - storm[0]) * (current[1] - storm[1]);
        previous = current;
    }
    total
}

pub fn aerosol_scale_height_from_sounding(levels: &[SoundingLevel]) -> Option<f64> {
    let mut valid: Vec<_> = levels
        .iter()
        .filter(|l| l.z_agl_m.is_finite() && l.t_c.is_finite() && l.p_hpa.is_finite())
        .collect();
    valid.sort_by(|a, b| a.z_agl_m.total_cmp(&b.z_agl_m));
    if valid.len() < 2 {
        return None;
    }
    let bottom = valid[0].z_agl_m.max(0.0);
    let top = valid.last()?.z_agl_m.min(3000.0);
    let mut sum = 0.0;
    let mut count = 0;
    let mut z = bottom;
    while z <= top {
        if let Some(pair) = valid
            .windows(2)
            .find(|p| z >= p[0].z_agl_m && z <= p[1].z_agl_m && p[1].z_agl_m > p[0].z_agl_m)
        {
            let lapse = (pair[0].t_c - pair[1].t_c) / (pair[1].z_agl_m - pair[0].z_agl_m);
            sum += (G / CPD - lapse) * 1000.0;
            count += 1;
        }
        z += 100.0;
    }
    (count >= 3).then(|| 3.0 - 2.0 * ((sum / count as f64 + 1.0) / 2.0).clamp(0.0, 1.0))
}

#[derive(Clone, Copy)]
struct ParcelPoint {
    p: f64,
    t_k: f64,
    w: f64,
}

fn lift_parcel(origin: &SoundingLevel) -> Vec<ParcelPoint> {
    let lcl_p = lcl(origin.t_c, origin.td_c, origin.p_hpa)
        .0
        .clamp(100.0, origin.p_hpa);
    let theta = potential_temperature_k(origin.t_c + 273.15, origin.p_hpa);
    let w = mixing_ratio(saturation_vapor_pressure_pa(origin.td_c), origin.p_hpa);
    let mut points = Vec::new();
    let mut p = origin.p_hpa;
    while p > lcl_p {
        points.push(ParcelPoint {
            p,
            t_k: theta * (p / 1000.0).powf(KAPPA),
            w,
        });
        p -= 2.0;
    }
    p = lcl_p;
    let mut t_k = theta * (p / 1000.0).powf(KAPPA);
    while p >= 100.0 {
        points.push(ParcelPoint {
            p,
            t_k,
            w: mixing_ratio(saturation_vapor_pressure_pa(t_k - 273.15), p),
        });
        t_k -= moist_lapse_rate_k_per_pa(t_k, p) * 200.0;
        p -= 2.0;
    }
    points
}

fn parcel_at(points: &[ParcelPoint], p: f64) -> ParcelPoint {
    let index = points.partition_point(|point| point.p > p);
    if index == 0 {
        return points[0];
    }
    if index >= points.len() {
        return *points.last().unwrap();
    }
    let (a, b) = (points[index - 1], points[index]);
    let f = (a.p - p) / (a.p - b.p);
    ParcelPoint {
        p,
        t_k: a.t_k + (b.t_k - a.t_k) * f,
        w: a.w + (b.w - a.w) * f,
    }
}

fn profile_at_pressure(levels: &[SoundingLevel], p: f64) -> Option<SoundingLevel> {
    let pair = levels
        .windows(2)
        .find(|pair| p <= pair[0].p_hpa && p >= pair[1].p_hpa)?;
    let f = (pair[0].p_hpa.ln() - p.ln()) / (pair[0].p_hpa.ln() - pair[1].p_hpa.ln());
    let lerp = |a, b| a + (b - a) * f;
    let mut row = pair[0].clone();
    row.p_hpa = p;
    row.z_agl_m = lerp(pair[0].z_agl_m, pair[1].z_agl_m);
    row.z_asl_m = lerp(pair[0].z_asl_m, pair[1].z_asl_m);
    row.t_c = lerp(pair[0].t_c, pair[1].t_c);
    row.td_c = lerp(pair[0].td_c, pair[1].td_c);
    Some(row)
}

fn parcel_result(levels: &[SoundingLevel], origin: &SoundingLevel, kind: &str) -> Value {
    if levels.len() < 3 || !origin.td_c.is_finite() || origin.p_hpa < 100.0 {
        return json!({"kind":kind,"available":false});
    }
    let path = lift_parcel(origin);
    let lcl_p = lcl(origin.t_c, origin.td_c, origin.p_hpa)
        .0
        .min(origin.p_hpa);
    let valid: Vec<_> = levels
        .iter()
        .filter(|l| l.p_hpa <= origin.p_hpa && l.td_c.is_finite())
        .collect();
    let buoyancy: Vec<_> = valid
        .iter()
        .map(|l| {
            let parcel = parcel_at(&path, l.p_hpa);
            virtual_temperature_k(parcel.t_k, parcel.w)
                - virtual_temperature_k(
                    l.t_c + 273.15,
                    mixing_ratio(saturation_vapor_pressure_pa(l.td_c), l.p_hpa),
                )
        })
        .collect();
    let lfc = valid
        .iter()
        .enumerate()
        .find(|(i, l)| l.p_hpa <= lcl_p && buoyancy[*i] > 0.05)
        .map(|(i, _)| i);
    let el = lfc.and_then(|start| (start..valid.len()).rev().find(|&i| buoyancy[i] > 0.05));
    let (mut cape, mut cin) = (0.0_f64, 0.0_f64);
    for (i, pair) in valid.windows(2).enumerate() {
        let energy =
            RD * (buoyancy[i] + buoyancy[i + 1]) * 0.5 * (pair[0].p_hpa / pair[1].p_hpa).ln();
        if let (Some(lfc), Some(el)) = (lfc, el) {
            if i >= lfc && i < el {
                cape += energy.max(0.0);
            } else if i < lfc {
                cin += energy.min(0.0);
            }
        }
    }
    let stride = path.len().div_ceil(36).max(1);
    let point = |p: &ParcelPoint| json!({"p_hpa":(p.p*1000.0).round()/1000.0,"t_c":((p.t_k-273.15)*1000.0).round()/1000.0});
    let mut output: Vec<_> = path.iter().step_by(stride).map(point).collect();
    if let Some(last) = path.last() {
        output.push(point(last));
    }
    let height = |i: Option<usize>| i.map(|i| valid[i].z_agl_m);
    let li = profile_at_pressure(levels, 500.0)
        .filter(|_| origin.p_hpa >= 500.0)
        .map(|env| env.t_c - (parcel_at(&path, 500.0).t_k - 273.15));
    json!({"kind":kind,"available":true,"origin_pressure_hpa":origin.p_hpa,
        "origin_temperature_c":origin.t_c,"origin_dewpoint_c":origin.td_c,
        "cape_j_kg":cape,"cin_j_kg":cin.abs(),"lcl_pressure_hpa":lcl_p,
        "lfc_pressure_hpa":lfc.map(|i|valid[i].p_hpa),"el_pressure_hpa":el.filter(|i|Some(*i)!=lfc).map(|i|valid[i].p_hpa),
        "lfc_agl_m":height(lfc),"el_agl_m":height(el.filter(|i|Some(*i)!=lfc)),
        "lifted_index_c":li,"path":output})
}

fn compute_parcels(levels: &[SoundingLevel]) -> Vec<Value> {
    if levels.len() < 3 {
        return Vec::new();
    }
    let base = &levels[0];
    let mu = levels
        .iter()
        .filter(|l| l.z_agl_m <= 3000.0 && l.td_c.is_finite())
        .max_by(|a, b| {
            theta_e_k(a.t_c, a.td_c, a.p_hpa).total_cmp(&theta_e_k(b.t_c, b.td_c, b.p_hpa))
        })
        .unwrap_or(base);
    let mut ml = base.clone();
    let layer: Vec<_> = levels
        .iter()
        .filter(|l| l.p_hpa >= base.p_hpa - 100.0)
        .collect();
    let (mut th, mut q, mut weight) = (0.0, 0.0, 0.0);
    for pair in layer.windows(2) {
        let dp = pair[0].p_hpa - pair[1].p_hpa;
        if dp <= 0.0 || !pair.iter().all(|l| l.td_c.is_finite()) {
            continue;
        }
        th += (potential_temperature_k(pair[0].t_c + 273.15, pair[0].p_hpa)
            + potential_temperature_k(pair[1].t_c + 273.15, pair[1].p_hpa))
            * 0.5
            * dp;
        q += (mixing_ratio(saturation_vapor_pressure_pa(pair[0].td_c), pair[0].p_hpa)
            + mixing_ratio(saturation_vapor_pressure_pa(pair[1].td_c), pair[1].p_hpa))
            * 0.5
            * dp;
        weight += dp;
    }
    if weight > 0.0 {
        ml.t_c = th / weight * (base.p_hpa / 1000.0).powf(KAPPA) - 273.15;
        let w = q / weight;
        ml.td_c = dewpoint_from_vapor_pressure_c(w * base.p_hpa * 100.0 / (EPS + w));
    }
    vec![
        parcel_result(levels, base, "SB"),
        parcel_result(levels, mu, "MU"),
        parcel_result(levels, &ml, "ML"),
    ]
}

pub fn custom_parcel(levels: &[SoundingLevel], p: f64, t: f64) -> Result<Value, String> {
    if levels.len() < 3
        || !p.is_finite()
        || !t.is_finite()
        || !(100.0..=1100.0).contains(&p)
        || !(-120.0..=80.0).contains(&t)
        || p > levels[0].p_hpa
    {
        return Err("custom parcel is outside the sounding".into());
    }
    let mut origin =
        profile_at_pressure(levels, p).ok_or("custom parcel has no environmental dewpoint")?;
    if !origin.td_c.is_finite() {
        return Err("custom parcel has no environmental dewpoint".into());
    }
    origin.t_c = t;
    origin.td_c = origin.td_c.min(t - 0.05);
    let mut result = parcel_result(levels, &origin, "custom");
    let theta = potential_temperature_k(t + 273.15, p);
    let w = mixing_ratio(saturation_vapor_pressure_pa(origin.td_c), p);
    let surface_p = levels[0].p_hpa;
    let surface_t = theta * (surface_p / 1000.0).powf(KAPPA) - 273.15;
    let surface_td = dewpoint_from_vapor_pressure_c(w * surface_p * 100.0 / (EPS + w));
    result["surface_temperature_c"] = json!(surface_t);
    result["surface_dewpoint_c"] = json!(surface_td);
    result["surface_rh_pct"] = json!(
        100.0 * saturation_vapor_pressure_pa(surface_td) / saturation_vapor_pressure_pa(surface_t)
    );
    let line = |top: f64, dewpoint: bool| -> Vec<Value> {
        (0..=32)
            .map(|i| {
                let p = surface_p + (top - surface_p) * i as f64 / 32.0;
                let t = if dewpoint {
                    dewpoint_from_vapor_pressure_c(w * p * 100.0 / (EPS + w))
                } else {
                    theta * (p / 1000.0).powf(KAPPA) - 273.15
                };
                json!({"p_hpa":p,"t_c":t})
            })
            .collect()
    };
    result["below_temperature"] = json!(line(p, false));
    result["mixing_ratio_line"] = json!(line(lcl(t, origin.td_c, p).0.min(p), true));
    Ok(result)
}

pub fn wind_barb(speed_ms: f64) -> Value {
    if !speed_ms.is_finite() || speed_ms < 0.0 {
        return Value::Null;
    }
    let units = (speed_ms / 2.0).round() as u32;
    json!({"calm":speed_ms<1.0,"pennants_20ms":units/10,"full_barbs_4ms":units%10/2,"half_barbs_2ms":units%2})
}

pub fn analyze(levels: &[SoundingLevel], completeness: &str) -> Value {
    let mut levels: Vec<_> = levels
        .iter()
        .filter(|level| {
            level.p_hpa.is_finite()
                && level.p_hpa > 0.0
                && level.z_asl_m.is_finite()
                && level.t_c.is_finite()
        })
        .cloned()
        .collect();
    levels.sort_by(|a, b| a.p_hpa.total_cmp(&b.p_hpa).reverse());
    levels.dedup_by(|a, b| a.p_hpa == b.p_hpa);
    let limitations = if completeness == "core-only" {
        let lowest = levels
            .first()
            .map_or("unknown".to_owned(), |l| format!("{:.0}", l.p_hpa));
        vec![format!("低层数据止于 {lowest} hPa；缺少完整地面锚定，气块诊断不能视为地面实况。"),
            format!("Lower-air data stop at {lowest} hPa; the sounding lacks a complete surface anchor and parcel diagnostics are not surface observations.")]
    } else {
        Vec::new()
    };
    if levels.len() < 2 {
        return json!({"levels":levels,"metrics":Value::Null,"limitations":limitations});
    }
    let surface = levels
        .iter()
        .find(|level| level.is_surface)
        .unwrap_or(&levels[0]);
    let theta: Vec<_> = levels
        .iter()
        .map(|level| potential_temperature_k(level.t_c + 273.15, level.p_hpa))
        .collect();
    let thetae: Vec<_> = levels
        .iter()
        .map(|level| theta_e_k(level.t_c, level.td_c, level.p_hpa))
        .collect();
    let mut dry_margin = Vec::new();
    let mut moist_margin = Vec::new();
    for pair in levels.windows(2) {
        let dz_km = ((pair[1].z_asl_m - pair[0].z_asl_m) / 1000.0).max(1e-6);
        let lapse = (pair[0].t_c - pair[1].t_c) / dz_km;
        dry_margin.push(9.8 - lapse);
        let moist = moist_lapse_rate_k_per_m(
            (pair[0].t_c + pair[1].t_c) * 0.5,
            (pair[0].p_hpa + pair[1].p_hpa) * 0.5,
        ) * 1000.0;
        moist_margin.push(moist - lapse);
    }
    let shear = |top| {
        let low = interpolate_wind(&levels, 0.0);
        let high = interpolate_wind(&levels, top);
        [high[0] - low[0], high[1] - low[1]]
    };
    let s01 = shear(1000.0);
    let s06 = shear(6000.0);
    let mean06 = mean_wind(&levels, 6000.0);
    let shear_mag = s06[0].hypot(s06[1]);
    let deviation = if shear_mag >= 0.1 {
        7.5 / shear_mag
    } else {
        0.0
    };
    let bunkers_rm = [
        mean06[0] + deviation * s06[1],
        mean06[1] - deviation * s06[0],
    ];
    let bunkers_lm = [
        mean06[0] - deviation * s06[1],
        mean06[1] + deviation * s06[0],
    ];
    let low_wind = interpolate_wind(&levels, 0.0);
    let high_wind = interpolate_wind(&levels, 500.0);
    let shear05 = [high_wind[0] - low_wind[0], high_wind[1] - low_wind[1]];
    let inflow = [bunkers_rm[0] - low_wind[0], bunkers_rm[1] - low_wind[1]];
    let critical_angle = if shear05[0].hypot(shear05[1]) > 0.1 && inflow[0].hypot(inflow[1]) > 0.1 {
        ((shear05[0] * inflow[0] + shear05[1] * inflow[1])
            / (shear05[0].hypot(shear05[1]) * inflow[0].hypot(inflow[1])))
        .clamp(-1.0, 1.0)
        .acos()
        .to_degrees()
    } else {
        f64::NAN
    };
    let wind_coverage = |top: f64| {
        let below_ok = levels
            .iter()
            .filter(|l| l.z_agl_m <= top)
            .all(|l| l.u_ms.is_finite() && l.v_ms.is_finite());
        let has_exact_top = levels
            .iter()
            .any(|l| (l.z_agl_m - top).abs() < 1e-6 && l.u_ms.is_finite() && l.v_ms.is_finite());
        let upper_bracket_ok = has_exact_top
            || levels
                .iter()
                .find(|l| l.z_agl_m > top)
                .is_some_and(|l| l.u_ms.is_finite() && l.v_ms.is_finite());
        levels[0].z_agl_m <= 10.0
            && levels.last().unwrap().z_agl_m >= top
            && below_ok
            && upper_bracket_ok
    };
    let parcels = compute_parcels(&levels);
    let sb = parcels.first().cloned().unwrap_or(Value::Null);
    json!({
        "levels":levels,
        "metrics":{
            "surface_lcl_pressure_hpa":lcl(surface.t_c,surface.td_c,surface.p_hpa).0,
            "surface_lcl_temperature_c":lcl(surface.t_c,surface.td_c,surface.p_hpa).1,
            "cape_j_kg":sb["cape_j_kg"],"cin_j_kg":sb["cin_j_kg"],"lfc_agl_m":sb["lfc_agl_m"],"el_agl_m":sb["el_agl_m"],"lifted_index_c":sb["lifted_index_c"],
            "theta_k":theta,"theta_e_k":thetae,"wet_bulb_c":levels.iter().map(|v|wet_bulb_c(v.t_c,v.td_c,v.p_hpa)).collect::<Vec<_>>(),
            "dry_stability_margin_k_km":dry_margin,"moist_stability_margin_k_km":moist_margin,
            "wind_shear_0_1km_ms":wind_coverage(1000.0).then(||s01[0].hypot(s01[1])),"wind_shear_0_6km_ms":wind_coverage(6000.0).then(||s06[0].hypot(s06[1])),
            "srh_0_1km_m2_s2":wind_coverage(6000.0).then(||storm_relative_helicity(&levels,1000.0,bunkers_rm)),
            "srh_0_3km_m2_s2":wind_coverage(6000.0).then(||storm_relative_helicity(&levels,3000.0,bunkers_rm)),
            "bunkers_right_mover_uv_ms":wind_coverage(6000.0).then_some(bunkers_rm),"bunkers_left_mover_uv_ms":wind_coverage(6000.0).then_some(bunkers_lm),
            "critical_angle_deg":wind_coverage(6000.0).then_some(critical_angle),"aerosol_scale_height_km":aerosol_scale_height_from_sounding(&levels),
        },
        "parcels":parcels,"parcel_origin_is_surface":surface.is_surface,
        "wind_barbs":levels.iter().map(|l|wind_barb(l.u_ms.hypot(l.v_ms))).collect::<Vec<_>>(),
        "limitations":limitations
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn humidity_and_wet_bulb_are_physically_ordered() {
        let td = dewpoint_from_temperature_rh_c(20.0, 60.0);
        let tw = wet_bulb_c(20.0, td, 1000.0);
        assert!(td < tw && tw < 20.0, "Td={td}, Tw={tw}");
        assert!(moist_lapse_rate_k_per_m(20.0, 1000.0) > 0.0);
    }

    #[test]
    fn sounding_analysis_marks_core_only_limits() {
        let levels = vec![
            SoundingLevel {
                p_hpa: 925.0,
                z_asl_m: 800.0,
                z_agl_m: 0.0,
                t_c: 15.0,
                td_c: 8.0,
                rh_pct: 65.0,
                cloud_pct: 10.0,
                u_ms: 2.0,
                v_ms: 1.0,
                is_surface: false,
            },
            SoundingLevel {
                p_hpa: 500.0,
                z_asl_m: 5500.0,
                z_agl_m: 4700.0,
                t_c: -10.0,
                td_c: -25.0,
                rh_pct: 25.0,
                cloud_pct: 0.0,
                u_ms: 20.0,
                v_ms: 3.0,
                is_surface: false,
            },
        ];
        let result = analyze(&levels, "core-only");
        assert_eq!(result["limitations"].as_array().unwrap().len(), 2);
        assert_eq!(result["levels"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn nan_moisture_returns_nan_and_sounding_level_roundtrips() {
        assert!(dewpoint_from_vapor_pressure_c(f64::NAN).is_nan());
        assert!(dewpoint_from_vapor_pressure_c(-5.0).is_nan());
        assert!(dewpoint_from_temperature_rh_c(20.0, f64::NAN).is_nan());

        let level = SoundingLevel {
            p_hpa: 500.0,
            z_asl_m: 5500.0,
            z_agl_m: 5500.0,
            t_c: -10.0,
            td_c: f64::NAN,
            rh_pct: f64::NAN,
            cloud_pct: f64::NAN,
            u_ms: f64::NAN,
            v_ms: f64::NAN,
            is_surface: false,
        };
        let encoded = serde_json::to_value(&level).unwrap();
        let decoded: SoundingLevel = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded.p_hpa, 500.0);
        assert!(decoded.td_c.is_nan());
        assert!(decoded.u_ms.is_nan());

        // Missing wind at the first bracket above 6000 m must disable 0-6 km wind metrics.
        let lvl = |p_hpa, z_agl_m, t_c, u_ms, v_ms| SoundingLevel {
            p_hpa,
            z_asl_m: z_agl_m,
            z_agl_m,
            t_c,
            td_c: t_c - 5.0,
            rh_pct: 70.0,
            cloud_pct: 0.0,
            u_ms,
            v_ms,
            is_surface: p_hpa >= 1000.0,
        };
        let analyzed = analyze(
            &[
                lvl(1000.0, 0.0, 20.0, 3.0, 2.0),
                lvl(700.0, 3000.0, 2.0, 12.0, 5.0),
                lvl(400.0, 7200.0, -25.0, f64::NAN, f64::NAN),
            ],
            "surface-anchored",
        );
        assert!(analyzed["metrics"]["wind_shear_0_6km_ms"].is_null());
        assert!(analyzed["metrics"]["bunkers_right_mover_uv_ms"].is_null());
    }
}
