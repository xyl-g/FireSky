// Modified Rust event-time arithmetic adapted from Astral 3.2 (Apache-2.0).
// Copyright 2009-2021, Simon Kennedy, sffjunkie+code@gmail.com
// Attribution and license: third_party/astral/NOTICE and LICENSE.
use crate::native::astronomy::{julian_day, transit_minutes, SolarTerms};
use crate::native::solar_time;
use crate::time_contract::{checked, iso, parse_date, parse_zoned};
use chrono::{DateTime, Datelike, Duration, NaiveDate, Offset, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub lat: f64,
    pub lon: f64,
    #[serde(default)]
    pub elevation_m: f64,
}

impl Point {
    fn validate(self) -> Result<Self, String> {
        if !self.lat.is_finite()
            || !self.lon.is_finite()
            || !self.elevation_m.is_finite()
            || !(-90.0..=90.0).contains(&self.lat)
            || !(-180.0..=180.0).contains(&self.lon)
            || !(-10_000.0..=100_000.0).contains(&self.elevation_m)
        {
            return Err("solar point requires finite valid coordinates and elevation".into());
        }
        Ok(self)
    }
}

impl From<Point> for solar_time::Point {
    fn from(point: Point) -> Self {
        Self {
            lat: point.lat,
            lon: point.lon,
            elevation_m: point.elevation_m,
        }
    }
}

#[derive(Clone, Copy, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phenomenon {
    Dawn,
    Dusk,
}

fn zone(name: &str) -> Result<Tz, String> {
    name.parse()
        .map_err(|_| format!("unknown IANA timezone: {name}"))
}

pub(crate) fn local_iso(time: DateTime<Utc>, tz: Tz) -> Result<String, String> {
    let time = time.with_timezone(&tz);
    if !(1..=9999).contains(&time.year()) {
        return Err("local time exceeds calendar range".into());
    }
    // Historical IANA offsets can contain seconds. Preserve them rather than
    // silently rounding to RFC3339's minute-resolution offsets.
    let offset = time.offset().fix().local_minus_utc();
    let magnitude = offset.abs();
    let seconds = magnitude % 60;
    let micros = time.timestamp_subsec_micros().min(999_999);
    let fraction = if micros == 0 {
        String::new()
    } else {
        format!(".{micros:06}")
    };
    Ok(format!(
        "{}{}{}{:02}:{:02}{}",
        time.format("%Y-%m-%dT%H:%M:%S"),
        fraction,
        if offset < 0 { "-" } else { "+" },
        magnitude / 3600,
        magnitude / 60 % 60,
        if seconds == 0 {
            String::new()
        } else {
            format!(":{seconds:02}")
        }
    ))
}

fn terms(time: DateTime<Utc>) -> SolarTerms {
    SolarTerms::at(julian_day(
        time.year(),
        time.month(),
        time.day(),
        time.num_seconds_from_midnight(),
    ))
}

pub fn position(point: Point, time: DateTime<Utc>) -> [f64; 2] {
    solar_time::position(point.into(), time)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventsParams {
    pub point: Point,
    pub date: String,
    pub timezone_name: String,
    pub phenomenon: Phenomenon,
}

fn add(time: DateTime<Utc>, delta: Duration) -> Result<DateTime<Utc>, String> {
    checked(
        time.checked_add_signed(delta)
            .ok_or("solar time arithmetic overflow")?,
    )
}

fn transit(
    point: Point,
    date: NaiveDate,
    zenith: f64,
    rising: bool,
) -> Result<DateTime<Utc>, String> {
    let minutes = transit_minutes(
        julian_day(date.year(), date.month(), date.day(), 0),
        point.lat,
        point.lon,
        point.elevation_m,
        zenith,
        rising,
    )?;
    if !minutes.is_finite() || minutes.abs() > 1_000_000.0 {
        return Err("solar transit minutes out of range".into());
    }
    // Astral truncates each component, rather than rounding the total duration.
    let days = (minutes / 1440.0).trunc();
    let seconds = (minutes - days * 1440.0) * 60.0;
    let integer = seconds.trunc();
    let micros = ((seconds - integer) * 1e6).trunc();
    let delta = Duration::try_days(days as i64)
        .and_then(|d| d.checked_add(&Duration::try_seconds(integer as i64)?))
        .and_then(|d| d.checked_add(&Duration::microseconds(micros as i64)))
        .ok_or("solar transit duration overflow")?;
    add(
        Utc.from_utc_datetime(&date.and_hms_opt(0, 0, 0).ok_or("invalid solar date")?),
        delta,
    )
}

fn event(
    point: Point,
    date: NaiveDate,
    tz: Tz,
    zenith: f64,
    rising: bool,
) -> Result<DateTime<Utc>, String> {
    let candidates = [date.pred_opt(), Some(date), date.succ_opt()];
    let mut best: Option<DateTime<Utc>> = None;
    for candidate_date in candidates.into_iter().flatten() {
        let Ok(candidate) = transit(point, candidate_date, zenith, rising) else {
            continue;
        };
        if candidate.with_timezone(&tz).date_naive() == date {
            best = Some(best.map_or(candidate, |prev| prev.min(candidate)));
        }
    }
    best.ok_or_else(|| "unable to find solar event on the specified local date".into())
}

fn light_window_json(
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
    tz: Tz,
) -> Result<Value, String> {
    let (Some(start), Some(end)) = (start, end) else {
        return Ok(Value::Null);
    };
    let secs = (end - start).num_milliseconds() as f64 / 1000.0;
    if secs <= 0.0 {
        return Ok(Value::Null);
    }
    let duration_minutes = (secs / 60.0 * 10.0).round() / 10.0;
    Ok(json!({
        "start_local": local_iso(start, tz)?,
        "end_local": local_iso(end, tz)?,
        "duration_minutes": duration_minutes,
    }))
}

pub fn events(params: EventsParams) -> Result<Value, String> {
    let point = params.point.validate()?;
    let date = parse_date(&params.date)?;
    let tz = zone(&params.timezone_name)?;
    // The existing point API calls Astral sun(), not sunrise()/sunset() alone.
    // Civil twilight can disappear before sunrise/sunset at high latitudes.
    let dawn = event(point, date, tz, 96.0, true).ok();
    let sunrise = match params.phenomenon {
        Phenomenon::Dawn => Some(event(point, date, tz, 90.0 + 32.0 / (60.0 * 2.0), true)?),
        Phenomenon::Dusk => event(point, date, tz, 90.0 + 32.0 / (60.0 * 2.0), true).ok(),
    };
    let sunset = match params.phenomenon {
        Phenomenon::Dawn => event(point, date, tz, 90.0 + 32.0 / (60.0 * 2.0), false).ok(),
        Phenomenon::Dusk => Some(event(point, date, tz, 90.0 + 32.0 / (60.0 * 2.0), false)?),
    };
    let dusk = event(point, date, tz, 96.0, false).ok();
    // Photography standard (Astral / PhotoPills): Blue Hour (-6° to -4°), Golden Hour (-4° to +6°).
    // Use .ok() so high-latitude edge cases degrade to null instead of failing solar events.
    let morning_blue_end = event(point, date, tz, 94.0, true).ok();
    let morning_golden_end = event(point, date, tz, 84.0, true).ok();
    let evening_golden_start = event(point, date, tz, 84.0, false).ok();
    let evening_blue_start = event(point, date, tz, 94.0, false).ok();
    let morning_blue = light_window_json(dawn, morning_blue_end, tz)?;
    let morning_golden = light_window_json(morning_blue_end, morning_golden_end, tz)?;
    let evening_golden = light_window_json(evening_golden_start, evening_blue_start, tz)?;
    let evening_blue = light_window_json(evening_blue_start, dusk, tz)?;
    let (blue_hour, golden_hour) = match params.phenomenon {
        Phenomenon::Dawn => (morning_blue.clone(), morning_golden.clone()),
        Phenomenon::Dusk => (evening_blue.clone(), evening_golden.clone()),
    };
    let minutes = SolarTerms::at(julian_day(date.year(), date.month(), date.day(), 0))
        .noon_minutes(point.lon);
    if !minutes.is_finite() || minutes.abs() > 1_000_000.0 {
        return Err("solar noon minutes out of range".into());
    }
    let hours = minutes / 60.0;
    let hour = hours.trunc();
    let minute = ((hours - hour) * 60.0).trunc();
    let second = ((((hours - hour) * 60.0) - minute) * 60.0).trunc();
    let noon_delta = Duration::try_seconds((hour * 3600.0 + minute * 60.0 + second) as i64)
        .ok_or("solar noon duration overflow")?;
    let mut noon = add(
        Utc.from_utc_datetime(&date.and_hms_opt(0, 0, 0).ok_or("invalid solar date")?),
        noon_delta,
    )?;
    let date_shift = date.signed_duration_since(noon.with_timezone(&tz).date_naive());
    noon = add(noon, date_shift)?;
    if noon.with_timezone(&tz).date_naive() != date {
        return Err("unable to find solar noon on the specified local date".into());
    }
    let anchor = match params.phenomenon {
        Phenomenon::Dawn => sunrise.ok_or("unable to find sunrise on the specified local date")?,
        Phenomenon::Dusk => sunset.ok_or("unable to find sunset on the specified local date")?,
    };
    let dawn_local = dawn.map(|time| local_iso(time, tz)).transpose()?;
    let sunrise_local = sunrise.map(|time| local_iso(time, tz)).transpose()?;
    let sunset_local = sunset.map(|time| local_iso(time, tz)).transpose()?;
    let dusk_local = dusk.map(|time| local_iso(time, tz)).transpose()?;
    Ok(
        json!({"backend": "rust-astronomy-v1", "anchor_time_utc": iso(anchor),
        "anchor_time_local": local_iso(anchor,tz)?,
        "events": {
            "dawn": dawn_local, "sunrise": sunrise_local,
            "noon": local_iso(noon,tz)?, "sunset": sunset_local, "dusk": dusk_local,
        },
        "light_windows": {
            "blue_hour": blue_hour,
            "golden_hour": golden_hour,
            "morning": {
                "blue_hour": morning_blue,
                "golden_hour": morning_golden,
            },
            "evening": {
                "blue_hour": evening_blue,
                "golden_hour": evening_golden,
            },
        }}),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotsParams {
    pub point: Point,
    pub times: Vec<String>,
    pub timezone_name: String,
}

pub fn snapshots(params: SnapshotsParams) -> Result<Value, String> {
    let point = params.point.validate()?;
    let tz = zone(&params.timezone_name)?;
    if params.times.len() > 4096 {
        return Err("solar snapshot time limit exceeded".into());
    }
    let mut cache = HashMap::new();
    let mut output = Vec::with_capacity(params.times.len());
    for value in params.times {
        let time = checked(parse_zoned(&value)?.with_timezone(&Utc))?;
        let terms = *cache.entry(time.timestamp()).or_insert_with(|| terms(time));
        let [elevation, azimuth] = terms.position(
            point.lat,
            point.lon,
            f64::from(time.num_seconds_from_midnight()) / 60.0,
        );
        output.push(
            json!({"valid_time_utc": iso(time), "valid_time_local": local_iso(time,tz)?,
            "elevation_deg": elevation, "azimuth_deg": azimuth}),
        );
    }
    Ok(json!({"backend": "rust-astronomy-v1", "snapshots": output}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrossingParams {
    pub point: Point,
    pub anchor: String,
    pub target_elevation_deg: f64,
    pub phenomenon: Phenomenon,
    #[serde(default = "default_search")]
    pub search_minutes: f64,
}
fn default_search() -> f64 {
    90.0
}

pub fn crossing(
    point: Point,
    anchor: DateTime<Utc>,
    target: f64,
    phenomenon: Phenomenon,
    search: f64,
) -> Result<Option<DateTime<Utc>>, String> {
    solar_time::crossing(
        point.into(),
        anchor,
        target,
        matches!(phenomenon, Phenomenon::Dawn),
        search,
    )
}

pub fn crossing_payload(params: CrossingParams) -> Result<Value, String> {
    let point = params.point.validate()?;
    let anchor = checked(parse_zoned(&params.anchor)?.with_timezone(&Utc))?;
    Ok(
        json!({"time_utc": crossing(point,anchor,params.target_elevation_deg,params.phenomenon,params.search_minutes)?.map(iso)}),
    )
}

pub fn shadow_speed(point: Point, time: DateTime<Utc>) -> Result<f64, String> {
    solar_time::shadow_speed(point.into(), time)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowParams {
    pub point: Point,
    pub time: String,
}

pub fn shadow_payload(params: ShadowParams) -> Result<Value, String> {
    Ok(
        json!({"value": shadow_speed(params.point.validate()?, checked(parse_zoned(&params.time)?.with_timezone(&Utc))?)?}),
    )
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WindowKind {
    Typical {
        edge_distance_km: f64,
        cloud_base_m: f64,
        observer_elevation_m: Option<f64>,
    },
    Target {
        target_distance_km: f64,
        cloud_base_m: f64,
        cloud_top_m: f64,
        regime: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlowParams {
    pub point: Point,
    pub anchor: String,
    pub timezone_name: String,
    pub phenomenon: Phenomenon,
    pub window: WindowKind,
}

pub fn glow_window(params: GlowParams) -> Result<Value, String> {
    let point = params.point.validate()?;
    let anchor = checked(parse_zoned(&params.anchor)?.with_timezone(&Utc))?;
    let tz = zone(&params.timezone_name)?;
    let (regime, kind, args) = match params.window {
        WindowKind::Typical {
            edge_distance_km: distance,
            cloud_base_m: base,
            observer_elevation_m,
        } => (
            "typical_local_deck".to_string(),
            0,
            [
                distance,
                base,
                0.0,
                observer_elevation_m.unwrap_or(point.elevation_m),
            ],
        ),
        WindowKind::Target {
            target_distance_km: distance,
            cloud_base_m: base,
            cloud_top_m: top,
            regime,
        } => {
            if regime.len() > 128 {
                return Err("window regime exceeds 128 bytes".into());
            }
            (regime, 1, [distance, base, top, 0.0])
        }
    };
    let Some(window) = solar_time::glow_window(
        point.into(),
        anchor,
        matches!(params.phenomenon, Phenomenon::Dawn),
        kind,
        args,
    )?
    else {
        return Ok(json!({"window": null}));
    };
    let (start, midpoint, end) = (window.start, window.midpoint, window.end);
    Ok(json!({"window": {
        "regime": regime, "start_time_utc": iso(start), "start_time_local": local_iso(start,tz)?,
        "midpoint_time_utc": iso(midpoint), "midpoint_time_local": local_iso(midpoint,tz)?,
        "end_time_utc": iso(end), "end_time_local": local_iso(end,tz)?,
        "duration_minutes": window.duration_minutes,
        "shadow_speed_km_per_min": window.shadow_speed, "edge_distance_km": args[0],
        "cloud_base_m": args[1], "geometric_max_distance_km": window.maximum_distance,
    }}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn solar_noon_stays_on_requested_date_east_of_dateline() {
        for (timezone_name, lat, lon) in [
            ("Pacific/Kiritimati", 1.87, -157.4),
            ("Pacific/Apia", -13.83, -171.75),
        ] {
            let payload = events(EventsParams {
                point: Point {
                    lat,
                    lon,
                    elevation_m: 0.0,
                },
                date: "2026-12-02".into(),
                timezone_name: timezone_name.into(),
                phenomenon: Phenomenon::Dusk,
            })
            .unwrap();
            assert!(payload["events"]["noon"]
                .as_str()
                .unwrap()
                .starts_with("2026-12-02T"));
        }
    }

    #[test]
    fn polar_and_calendar_failures_are_explicit() {
        assert!(events(EventsParams {
            point: Point {
                lat: 89.0,
                lon: 0.0,
                elevation_m: 0.0
            },
            date: "2026-06-21".into(),
            timezone_name: "UTC".into(),
            phenomenon: Phenomenon::Dawn
        })
        .is_err());
        assert!(zone("not/a/timezone").is_err());
    }

    #[test]
    fn missing_civil_twilight_does_not_block_an_existing_sunrise_anchor() {
        let point = Point {
            lat: 66.0,
            lon: 0.0,
            elevation_m: 0.0,
        };
        let date = parse_date("2026-05-15").unwrap();
        let tz = zone("UTC").unwrap();
        assert!(event(point, date, tz, 96.0, true).is_err());
        assert!(event(point, date, tz, 90.0 + 32.0 / 120.0, true).is_ok());

        let payload = events(EventsParams {
            point,
            date: "2026-05-15".into(),
            timezone_name: "UTC".into(),
            phenomenon: Phenomenon::Dawn,
        })
        .expect("sunrise remains available without civil twilight");
        assert!(payload["events"]["dawn"].is_null());
        assert!(payload["events"]["sunrise"].is_string());
        assert_eq!(payload["anchor_time_local"], payload["events"]["sunrise"]);
    }

    #[test]
    fn mid_latitude_events_include_contiguous_blue_and_golden_hours() {
        let payload = events(EventsParams {
            point: Point {
                lat: 39.9042,
                lon: 116.4074,
                elevation_m: 50.0,
            },
            date: "2026-06-21".into(),
            timezone_name: "Asia/Shanghai".into(),
            phenomenon: Phenomenon::Dusk,
        })
        .expect("mid-latitude solar events");
        let lw = &payload["light_windows"];
        let golden = &lw["golden_hour"];
        let blue = &lw["blue_hour"];
        assert_eq!(golden["end_local"], blue["start_local"]);
        assert_eq!(blue["end_local"], payload["events"]["dusk"]);
        assert!(golden["duration_minutes"].as_f64().unwrap_or(0.0) > 20.0);
        assert!(blue["duration_minutes"].as_f64().unwrap_or(0.0) > 5.0);
        assert_eq!(
            lw["morning"]["blue_hour"]["start_local"],
            payload["events"]["dawn"]
        );
        assert_eq!(
            lw["morning"]["blue_hour"]["end_local"],
            lw["morning"]["golden_hour"]["start_local"]
        );
    }

    #[test]
    fn high_latitude_events_survive_single_missing_crossing_and_adjacent_date_transitions() {
        let reyk = events(EventsParams {
            point: Point {
                lat: 64.1466,
                lon: -21.9426,
                elevation_m: 0.0,
            },
            date: "2026-06-16".into(),
            timezone_name: "Atlantic/Reykjavik".into(),
            phenomenon: Phenomenon::Dawn,
        })
        .expect("dawn must succeed even if sunset skips local date");
        assert!(reyk["events"]["sunrise"].is_string());

        for (date, lat, lon, phen, field) in [
            ("2026-05-31", 67.2804, 14.4049, Phenomenon::Dusk, "sunset"),
            ("2026-05-18", 69.6492, 18.9553, Phenomenon::Dawn, "sunrise"),
        ] {
            let res = events(EventsParams {
                point: Point {
                    lat,
                    lon,
                    elevation_m: 0.0,
                },
                date: date.into(),
                timezone_name: "Europe/Oslo".into(),
                phenomenon: phen,
            })
            .unwrap_or_else(|e| panic!("{date} {field} should resolve via adjacent transit: {e}"));
            assert!(
                res["events"][field]
                    .as_str()
                    .is_some_and(|s| s.starts_with(date)),
                "{date} {field} landed on wrong local date: {:?}",
                res["events"][field]
            );
        }
    }

    #[test]
    fn rejects_extreme_elevation_without_duration_panic_and_bounds_leap_micros() {
        assert!(events(EventsParams {
            point: Point {
                lat: 30.0,
                lon: 120.0,
                elevation_m: 1e300,
            },
            date: "2026-06-21".into(),
            timezone_name: "UTC".into(),
            phenomenon: Phenomenon::Dusk,
        })
        .is_err());

        let leap = Utc
            .with_ymd_and_hms(2016, 12, 31, 23, 59, 59)
            .unwrap()
            .with_nanosecond(1_500_000_000)
            .unwrap();
        let formatted = local_iso(leap, zone("UTC").unwrap()).unwrap();
        assert!(formatted.contains(".999999+"));
    }
}
