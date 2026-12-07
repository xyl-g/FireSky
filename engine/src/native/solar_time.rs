//! Shared UTC search/window core. The engine owns IANA timezone formatting.
use crate::native::astronomy::{geometric_elevation, julian_day, SolarTerms};
use chrono::{DateTime, Datelike, Duration, Timelike, Utc};

const RADIUS: f64 = 6371.0;

#[derive(Clone, Copy)]
pub struct Point {
    pub lat: f64,
    pub lon: f64,
    pub elevation_m: f64,
}

impl Point {
    pub fn validate(self) -> Result<Self, String> {
        if !self.lat.is_finite()
            || !self.lon.is_finite()
            || !self.elevation_m.is_finite()
            || !(-90.0..=90.0).contains(&self.lat)
            || !(-180.0..=180.0).contains(&self.lon)
        {
            Err("solar point requires finite valid coordinates and elevation".into())
        } else {
            Ok(self)
        }
    }
}

pub fn checked(time: DateTime<Utc>) -> Result<DateTime<Utc>, String> {
    if !(1..=9999).contains(&time.year()) {
        Err("solar time exceeds calendar range".into())
    } else {
        Ok(time)
    }
}

pub fn add(time: DateTime<Utc>, delta: Duration) -> Result<DateTime<Utc>, String> {
    checked(
        time.checked_add_signed(delta)
            .ok_or("solar time arithmetic overflow")?,
    )
}

pub fn position(point: Point, time: DateTime<Utc>) -> [f64; 2] {
    let seconds = time.num_seconds_from_midnight();
    SolarTerms::at(julian_day(time.year(), time.month(), time.day(), seconds)).position(
        point.lat,
        point.lon,
        f64::from(seconds) / 60.0,
    )
}

pub fn half(duration: Duration) -> Result<Duration, String> {
    let micros = duration
        .num_microseconds()
        .ok_or("solar duration overflow")?;
    let quotient = micros.div_euclid(2);
    Ok(Duration::microseconds(
        quotient
            + if micros.rem_euclid(2) != 0 && quotient % 2 != 0 {
                1
            } else {
                0
            },
    ))
}

pub fn crossing(
    point: Point,
    anchor: DateTime<Utc>,
    target: f64,
    rising: bool,
    search: f64,
) -> Result<Option<DateTime<Utc>>, String> {
    point.validate()?;
    checked(anchor)?;
    if !target.is_finite() || !search.is_finite() || !(0.0..=1440.0).contains(&search) {
        return Err("crossing requires finite elevation and search minutes in 0..1440".into());
    }
    let delta = Duration::microseconds((search * 60.0 * 1e6).round_ties_even() as i64);
    let start = add(anchor, -delta)?;
    let end = add(anchor, delta)?;
    let mut left = start;
    let mut left_residual = position(point, left)[0] - target;
    let mut closest: Option<(i64, DateTime<Utc>)> = None;
    let mut consider = |candidate: DateTime<Utc>| {
        let distance_us = (candidate - anchor)
            .num_microseconds()
            .map(|d| d.abs())
            .unwrap_or(i64::MAX);
        if closest.is_none_or(|(best_dist, _)| distance_us < best_dist) {
            closest = Some((distance_us, candidate));
        }
    };
    while left < end {
        let right = (left + Duration::minutes(15)).min(end);
        let right_residual = position(point, right)[0] - target;
        let brackets = if rising {
            left_residual <= 0.0 && right_residual >= 0.0
        } else {
            left_residual >= 0.0 && right_residual <= 0.0
        };
        if brackets {
            let root = if left_residual == 0.0 {
                let slope = if rising {
                    position(point, add(left, Duration::seconds(30))?)[0] - target > 0.0
                        || right_residual > 0.0
                } else {
                    position(point, add(left, Duration::seconds(30))?)[0] - target < 0.0
                        || right_residual < 0.0
                };
                if !slope {
                    left = right;
                    left_residual = right_residual;
                    continue;
                }
                left
            } else if right_residual == 0.0 {
                right
            } else {
                let (mut lower, mut upper) = (left, right);
                for _ in 0..42 {
                    let middle = add(lower, half(upper - lower)?)?;
                    let residual = position(point, middle)[0] - target;
                    if (rising && residual < 0.0) || (!rising && residual > 0.0) {
                        lower = middle;
                    } else {
                        upper = middle;
                    }
                }
                add(lower, half(upper - lower)?)?
            };
            consider(root);
        }
        left = right;
        left_residual = right_residual;
    }
    Ok(closest.map(|(_, time)| time))
}

pub fn shadow_speed(point: Point, time: DateTime<Utc>) -> Result<f64, String> {
    point.validate()?;
    let before = position(point, add(time, Duration::seconds(-30))?)[0];
    let after = position(point, add(time, Duration::seconds(30))?)[0];
    Ok(RADIUS * (after - before).abs().to_radians())
}

pub struct GlowWindow {
    pub start: DateTime<Utc>,
    pub midpoint: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub duration_minutes: f64,
    pub shadow_speed: f64,
    pub maximum_distance: f64,
}

/// `kind=0`: typical deck, `kind=1`: target depth. Parameters are distance km,
/// base m, top m (target only), and observer m (typical only).
pub fn glow_window(
    point: Point,
    anchor: DateTime<Utc>,
    rising: bool,
    kind: u32,
    args: [f64; 4],
) -> Result<Option<GlowWindow>, String> {
    point.validate()?;
    checked(anchor)?;
    if args.iter().any(|v| !v.is_finite()) {
        return Err("window geometry must be finite".into());
    }
    let [distance, base, top, observer] = args;
    let (maximum, a, b) = match kind {
        0 => {
            let base_km = base.max(0.0) / 1000.0;
            let observer_km = observer.max(0.0) / 1000.0;
            let maximum = (2.0 * RADIUS * observer_km).sqrt() + (2.0 * RADIUS * base_km).sqrt();
            if base <= observer || base_km <= 0.0 || distance <= 0.0 || distance > maximum {
                return Ok(None);
            }
            (
                maximum,
                geometric_elevation(-(distance / (2.0 * RADIUS)).atan().to_degrees()),
                geometric_elevation(-(RADIUS / (RADIUS + base_km.max(0.001))).acos().to_degrees()),
            )
        }
        1 => {
            // Earth shadow and the cloud horizon use ASL radii, independently
            // of the observer's altitude above the same reference sphere.
            let base_km = base.max(0.0) / 1000.0;
            let top_km = base.max(top).max(0.0) / 1000.0;
            let maximum = (2.0 * RADIUS * point.elevation_m.max(0.0) / 1000.0).sqrt()
                + (2.0 * RADIUS * top_km).sqrt();
            if top_km <= 0.0
                || top <= point.elevation_m
                || distance <= 0.0
                || distance > maximum * 1.08
            {
                return Ok(None);
            }
            let shadow = |height: f64| {
                geometric_elevation(-(RADIUS / (RADIUS + height.max(0.001))).acos().to_degrees())
            };
            (maximum, shadow(base_km.max(0.001)), shadow(top_km))
        }
        _ => return Err("unknown solar window kind".into()),
    };
    if !maximum.is_finite() {
        return Err("window geometry overflow".into());
    }
    let Some(left) = crossing(point, anchor, a, rising, 90.0)? else {
        return Ok(None);
    };
    let Some(right) = crossing(point, anchor, b, rising, 90.0)? else {
        return Ok(None);
    };
    let (start, end) = (left.min(right), left.max(right));
    if end <= start {
        return Ok(None);
    }
    let midpoint = add(start, half(end - start)?)?;
    Ok(Some(GlowWindow {
        start,
        midpoint,
        end,
        maximum_distance: maximum,
        duration_minutes: (end - start)
            .num_microseconds()
            .ok_or("window duration overflow")? as f64
            / 60e6,
        shadow_speed: shadow_speed(point, midpoint)?,
    }))
}

fn from_micros(time: i64) -> Result<DateTime<Utc>, String> {
    checked(DateTime::from_timestamp_micros(time).ok_or("invalid solar epoch")?)
}

/// # Safety
/// `out` must point to one writable i64. Status 0=time, 1=no crossing, -1=error.
#[no_mangle]
pub unsafe extern "C" fn firesky_solar_crossing_v1(
    lat: f64,
    lon: f64,
    anchor: i64,
    target: f64,
    rising: u32,
    search: f64,
    out: *mut i64,
) -> i32 {
    if out.is_null() || rising > 1 {
        return -1;
    }
    let result = from_micros(anchor).and_then(|time| {
        crossing(
            Point {
                lat,
                lon,
                elevation_m: 0.0,
            },
            time,
            target,
            rising == 1,
            search,
        )
    });
    match result {
        Ok(Some(time)) => {
            *out = time.timestamp_micros();
            0
        }
        Ok(None) => 1,
        Err(_) => -1,
    }
}

/// # Safety
/// `out` must point to one writable f64.
#[no_mangle]
pub unsafe extern "C" fn firesky_solar_shadow_speed_v1(
    lat: f64,
    lon: f64,
    time: i64,
    out: *mut f64,
) -> i32 {
    if out.is_null() {
        return -1;
    }
    match from_micros(time).and_then(|time| {
        shadow_speed(
            Point {
                lat,
                lon,
                elevation_m: 0.0,
            },
            time,
        )
    }) {
        Ok(speed) => {
            *out = speed;
            0
        }
        Err(_) => -1,
    }
}

/// # Safety
/// `point` reads three f64 (lat,lon,elevation), `args` reads four f64 as above.
/// `times` writes three i64 UTC epoch microseconds (start,midpoint,end);
/// `metrics` writes three f64 (duration minutes,shadow speed,maximum distance).
/// All pointers must be valid and non-overlapping. 0=window, 1=none, -1=error.
#[no_mangle]
pub unsafe extern "C" fn firesky_solar_glow_window_v1(
    point: *const f64,
    anchor: i64,
    rising: u32,
    kind: u32,
    args: *const f64,
    times: *mut i64,
    metrics: *mut f64,
) -> i32 {
    if point.is_null() || args.is_null() || times.is_null() || metrics.is_null() || rising > 1 {
        return -1;
    }
    let point = std::slice::from_raw_parts(point, 3);
    let point = Point {
        lat: point[0],
        lon: point[1],
        elevation_m: point[2],
    };
    let values = std::slice::from_raw_parts(args, 4);
    let args = [values[0], values[1], values[2], values[3]];
    match from_micros(anchor).and_then(|time| glow_window(point, time, rising == 1, kind, args)) {
        Ok(Some(window)) => {
            let stamps = [
                window.start.timestamp_micros(),
                window.midpoint.timestamp_micros(),
                window.end.timestamp_micros(),
            ];
            let values = [
                window.duration_minutes,
                window.shadow_speed,
                window.maximum_distance,
            ];
            std::ptr::copy_nonoverlapping(stamps.as_ptr(), times, 3);
            std::ptr::copy_nonoverlapping(values.as_ptr(), metrics, 3);
            0
        }
        Ok(None) => 1,
        Err(_) => -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossing_finds_directional_roots_inside_a_short_day_search() {
        let point = Point {
            lat: 75.0,
            lon: 0.0,
            elevation_m: 0.0,
        };
        let anchor = DateTime::parse_from_rfc3339("2026-10-28T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let target = 90.0 - super::super::astronomy::apparent_event_zenith(0.0);
        let sunrise = crossing(point, anchor, target, true, 360.0)
            .unwrap()
            .unwrap();
        let sunset = crossing(point, anchor, target, false, 360.0)
            .unwrap()
            .unwrap();
        assert!(sunrise < anchor && sunset > anchor);
        assert!((position(point, sunrise)[0] - target).abs() < 0.0015);
        assert!((position(point, sunset)[0] - target).abs() < 0.0015);
    }

    #[test]
    fn half_uses_bankers_rounding() {
        for (input, expected) in [(1, 0), (3, 2), (5, 2), (-1, 0), (-3, -2)] {
            assert_eq!(
                half(Duration::microseconds(input))
                    .unwrap()
                    .num_microseconds(),
                Some(expected)
            );
        }
    }
    #[test]
    fn ffi_rejects_calendar_bounds_null_and_invalid_coordinates() {
        let mut output = 0;
        assert_eq!(
            unsafe { firesky_solar_crossing_v1(0.0, 0.0, i64::MAX, 0.0, 1, 90.0, &mut output) },
            -1
        );
        assert_eq!(
            unsafe { firesky_solar_crossing_v1(91.0, 0.0, 0, 0.0, 1, 90.0, &mut output) },
            -1
        );
        assert_eq!(
            unsafe { firesky_solar_crossing_v1(0.0, 0.0, 0, 0.0, 2, 90.0, &mut output) },
            -1
        );
        assert_eq!(
            unsafe { firesky_solar_crossing_v1(0.0, 0.0, 0, 0.0, 1, 90.0, std::ptr::null_mut()) },
            -1
        );
        assert_eq!(
            unsafe {
                firesky_solar_glow_window_v1(
                    std::ptr::null(),
                    0,
                    1,
                    0,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            },
            -1
        );
    }
    #[test]
    fn cloud_illumination_times_use_asl_at_high_elevation() {
        let anchor = DateTime::from_timestamp(1718964000, 0).unwrap();
        let low = Point {
            lat: 31.2,
            lon: 121.5,
            elevation_m: 0.0,
        };
        let high = Point {
            elevation_m: 3000.0,
            ..low
        };
        let args = [100.0, 6000.0, 8000.0, 0.0];
        let a = glow_window(low, anchor, false, 1, args).unwrap().unwrap();
        let b = glow_window(high, anchor, false, 1, args).unwrap().unwrap();
        assert_eq!(a.start, b.start);
        assert_eq!(a.end, b.end);
        assert!(b.maximum_distance > a.maximum_distance);

        // Typical deck (kind=0) must also use ASL for Earth shadow and expand
        // the geometric horizon when observer elevation increases.
        let typ_low = glow_window(low, anchor, false, 0, [100.0, 6000.0, 0.0, 0.0])
            .unwrap()
            .unwrap();
        let typ_high = glow_window(high, anchor, false, 0, [100.0, 6000.0, 0.0, 3000.0])
            .unwrap()
            .unwrap();
        assert_eq!(typ_low.start, typ_high.start);
        assert_eq!(typ_low.end, typ_high.end);
        assert!(typ_high.maximum_distance > typ_low.maximum_distance);
    }

    #[test]
    fn glow_window_target_depth_clamps_top_below_base_in_meters() {
        let point = Point {
            lat: 31.2,
            lon: 121.5,
            elevation_m: 0.0,
        };
        let anchor = DateTime::from_timestamp(1718964000, 0).unwrap();
        let expected_max = (2.0 * RADIUS * 6.0).sqrt();
        // top (4000m) < base (6000m) should clamp top up to base (6 km), not 4 km.
        let window = glow_window(point, anchor, false, 1, [100.0, 6000.0, 4000.0, 0.0]).unwrap();
        // When top == base, start == end so glow_window returns None, whereas
        // a unit-mixed top (4 km < 6 km) would produce a spurious non-empty window.
        assert!(window.is_none());
        // With top (8000m) > base (6000m), maximum_distance reflects 8 km top.
        let window = glow_window(point, anchor, false, 1, [100.0, 6000.0, 8000.0, 0.0])
            .unwrap()
            .expect("valid target depth window");
        assert!(window.maximum_distance > expected_max);
    }

    #[test]
    fn crossing_selects_root_closest_to_anchor_when_window_contains_two_days() {
        let point = Point {
            lat: 35.0,
            lon: 0.0,
            elevation_m: 0.0,
        };
        let anchor = DateTime::from_timestamp(1781697600, 0).unwrap(); // 2026-06-17T12:00Z
        let sunset = crossing(point, anchor, 0.0, false, 1440.0)
            .unwrap()
            .expect("sunset crossing");
        assert!(
            (sunset - anchor).num_hours().abs() <= 12,
            "crossing returned distant root instead of nearest to anchor: {sunset}"
        );
    }
}
