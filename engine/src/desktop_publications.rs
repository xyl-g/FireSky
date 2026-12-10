//! Native publication-cycle probing for the desktop data workflow.
//!
//! The desktop UI needs a small, provider-backed answer to "what is the
//! newest usable cycle?" This module keeps that probe in the persistent Rust
//! engine so the Python desktop service does not own network availability
//! state. Provider failures deliberately fall back to the same conservative
//! heuristics used by the legacy implementation and mark the result
//! `verified=false`.

use crate::{cams_data, time_contract};
use chrono::{DateTime, Duration, TimeZone, Timelike, Utc};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::{Mutex, OnceLock},
    time::{Duration as StdDuration, Instant, SystemTime},
};

const CACHE_TTL: StdDuration = StdDuration::from_secs(300);
const MAX_CACHE_ENTRIES: usize = 128;
const GFS_PROBE_HOUR: u32 = 6;
const MAX_TIMEOUT_SECONDS: f64 = 60.0;
const GFS_BASE: &str = "https://nomads.ncep.noaa.gov/pub/data/nccf/com/gfs/prod";
const ECMWF_BASES: [(&str, &str); 3] = [
    (
        "aws",
        "https://ecmwf-forecasts.s3.eu-central-1.amazonaws.com",
    ),
    ("google", "https://storage.googleapis.com/ecmwf-open-data"),
    ("ecmwf", "https://data.ecmwf.int/forecasts"),
];

static CACHE: OnceLock<Mutex<HashMap<String, (Instant, Value)>>> = OnceLock::new();

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    #[serde(default)]
    pub sources: Vec<String>,
    pub now_utc: Option<String>,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: f64,
    #[serde(default)]
    pub force_refresh: bool,
    #[serde(default)]
    pub aerosol_source: Option<String>,
    #[serde(default)]
    pub ecmwf_source: Option<String>,
    #[serde(default)]
    pub aerosol_target_times: Vec<String>,
}

fn default_timeout() -> f64 {
    2.0
}

fn cache() -> &'static Mutex<HashMap<String, (Instant, Value)>> {
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn checked_timeout(seconds: f64) -> Result<StdDuration, String> {
    if !seconds.is_finite() || !(0.001..=MAX_TIMEOUT_SECONDS).contains(&seconds) {
        return Err("publication probe timeout must be between 0.001 and 60 seconds".into());
    }
    Ok(StdDuration::from_secs_f64(seconds))
}

fn parse_now(value: Option<&str>) -> Result<DateTime<Utc>, String> {
    value
        .map(time_contract::parse_utc)
        .transpose()
        .map(|value| value.unwrap_or_else(|| DateTime::<Utc>::from(SystemTime::now())))
}

fn choose_cycle(
    reference: DateTime<Utc>,
    cycle_hours: &[u32],
    lag_hours: i64,
) -> Result<DateTime<Utc>, String> {
    let adjusted = reference
        .checked_sub_signed(Duration::hours(lag_hours))
        .ok_or("publication cycle arithmetic overflow")?;
    let day = adjusted.date_naive();
    let (day, hour) = match cycle_hours
        .iter()
        .rev()
        .copied()
        .find(|hour| *hour <= adjusted.hour())
    {
        Some(hour) => (day, hour),
        None => (
            day.pred_opt().ok_or("publication cycle date underflow")?,
            *cycle_hours
                .last()
                .ok_or("publication cycle hours are empty")?,
        ),
    };
    time_contract::checked(
        Utc.from_utc_datetime(
            &day.and_hms_opt(hour, 0, 0)
                .ok_or("invalid publication cycle hour")?,
        ),
    )
}

fn label(cycle: DateTime<Utc>) -> String {
    cycle.format("%Y-%m-%d %HZ").to_string()
}

fn publication(cycle: DateTime<Utc>, verified: bool) -> Value {
    publication_with_error(cycle, verified, None)
}

fn publication_with_error(cycle: DateTime<Utc>, verified: bool, error: Option<String>) -> Value {
    let mut value = json!({
        "cycle": time_contract::iso(cycle),
        "verified": verified,
        "label": label(cycle),
    });
    if let Some(error) = error {
        value["error"] = json!(error);
    }
    value
}

fn heuristic(source: &str, now: DateTime<Utc>) -> Result<DateTime<Utc>, String> {
    match source {
        "gfs" => choose_cycle(now, &[0, 6, 12, 18], 4),
        "ecmwf" => choose_cycle(now, &[0, 12], 7),
        "cams" => {
            // CAMS publication is normally about ten hours after a 00/12Z
            // run becomes available in CDS.
            let adjusted = now
                .checked_sub_signed(Duration::hours(10))
                .ok_or("CAMS publication cycle arithmetic overflow")?;
            let hour = (adjusted.hour() / 12) * 12;
            let day = adjusted.date_naive();
            time_contract::checked(
                Utc.from_utc_datetime(
                    &day.and_hms_opt(hour, 0, 0)
                        .ok_or("invalid CAMS publication cycle hour")?,
                ),
            )
        }
        "geos-fp" => choose_cycle(now, &[0, 12], 6),
        _ => Err("unknown publication source".into()),
    }
}

static PROBE_HTTP_CLIENT: OnceLock<Client> = OnceLock::new();

fn shared_http_client() -> Result<&'static Client, String> {
    if let Some(client) = PROBE_HTTP_CLIENT.get() {
        return Ok(client);
    }
    let client = crate::http_client::builder()
        .redirect(reqwest::redirect::Policy::limited(5))
        .referer(false)
        .retry(reqwest::retry::never())
        .user_agent("firesky/0.1 burning-sunset-engine")
        .build()
        .map_err(|_| "cannot initialize publication probe HTTP client".to_string())?;
    Ok(PROBE_HTTP_CLIENT.get_or_init(|| client))
}

fn head_ok(client: &Client, url: &str, timeout: StdDuration) -> bool {
    client
        .head(url)
        .timeout(timeout)
        .send()
        .is_ok_and(|response| response.status().is_success())
}

fn gfs_probe_url(cycle: DateTime<Utc>) -> String {
    format!(
        "{}/gfs.{}/{:02}/atmos/gfs.t{:02}z.pgrb2.0p25.f{:03}",
        GFS_BASE,
        cycle.format("%Y%m%d"),
        cycle.hour(),
        cycle.hour(),
        GFS_PROBE_HOUR
    )
}

fn ecmwf_probe_url(base: &str, cycle: DateTime<Utc>) -> String {
    format!(
        "{}/{}/{:02}z/ifs/0p25/oper/{}0000-0h-oper-fc.index",
        base.trim_end_matches('/'),
        cycle.format("%Y%m%d"),
        cycle.hour(),
        cycle.format("%Y%m%d%H")
    )
}

fn query_gfs(now: DateTime<Utc>, timeout: StdDuration) -> Result<Value, String> {
    let fallback = heuristic("gfs", now)?;
    let client = shared_http_client()?;
    let mut candidate = fallback;
    for _ in 0..4 {
        if head_ok(client, &gfs_probe_url(candidate), timeout) {
            return Ok(publication(candidate, true));
        }
        candidate = candidate
            .checked_sub_signed(Duration::hours(6))
            .ok_or("GFS publication cycle underflow")?;
    }
    Ok(publication(fallback, false))
}

fn ecmwf_bases_for(preferred_source: Option<&str>) -> Vec<&'static str> {
    if let Some(preferred) = preferred_source {
        ECMWF_BASES
            .iter()
            .filter(|(name, _)| *name == preferred)
            .map(|(_, base)| *base)
            .collect()
    } else {
        ECMWF_BASES.iter().map(|(_, base)| *base).collect()
    }
}

fn query_ecmwf(
    now: DateTime<Utc>,
    timeout: StdDuration,
    preferred_source: Option<&str>,
) -> Result<Value, String> {
    let fallback = heuristic("ecmwf", now)?;
    let client = shared_http_client()?;
    let ordered_bases = ecmwf_bases_for(preferred_source);
    let mut candidate = fallback;
    for _ in 0..2 {
        if ordered_bases
            .iter()
            .any(|base| head_ok(client, &ecmwf_probe_url(base, candidate), timeout))
        {
            return Ok(publication(candidate, true));
        }
        candidate = candidate
            .checked_sub_signed(Duration::hours(12))
            .ok_or("ECMWF publication cycle underflow")?;
    }
    Ok(publication_with_error(
        fallback,
        false,
        Some("ECMWF Open Data 发布探测未命中可用周期或连接超时".into()),
    ))
}

fn query_cams(now: DateTime<Utc>, timeout_seconds: f64) -> Result<Value, String> {
    let fallback = heuristic("cams", now)?;
    let config = crate::ads::Config {
        timeout_seconds,
        wait_timeout_seconds: timeout_seconds,
        request_attempts: 1,
        poll_initial_seconds: 0.0,
        poll_max_seconds: 0.0,
        ..Default::default()
    };
    match cams_data::latest_publication_cycle(now, config) {
        Ok(cycle) => Ok(publication(cycle, true)),
        Err(err) => Ok(publication_with_error(fallback, false, Some(err))),
    }
}

fn query_geos_fp(
    now: DateTime<Utc>,
    timeout_seconds: f64,
    targets: &[DateTime<Utc>],
) -> Result<Value, String> {
    if !targets.is_empty() {
        let run_cycles = crate::geos_fp::latest_cycles_for_targets(now, targets, timeout_seconds)?;
        let cycles: BTreeSet<_> = run_cycles.values().copied().collect();
        let refresh_cycle = *cycles
            .first()
            .ok_or("GEOS-FP publication probe returned no usable cycles")?;
        let label = cycles
            .iter()
            .map(|cycle| label(*cycle))
            .collect::<Vec<_>>()
            .join(" / ");
        let cycles_utc = cycles
            .iter()
            .copied()
            .map(time_contract::iso)
            .collect::<Vec<_>>();
        let run_cycles_by_target: BTreeMap<_, _> = run_cycles
            .into_iter()
            .map(|(target, cycle)| (time_contract::iso(target), time_contract::iso(cycle)))
            .collect();
        return Ok(json!({
            "cycle": time_contract::iso(refresh_cycle),
            "cycles_utc": cycles_utc,
            "run_cycles_by_target": run_cycles_by_target,
            "verified": true,
            "label": label,
        }));
    }
    let fallback = heuristic("geos-fp", now)?;
    match crate::geos_fp::latest_publication_cycle(now, timeout_seconds) {
        Ok(cycle) => Ok(publication(cycle, true)),
        Err(err) => Ok(publication_with_error(fallback, false, Some(err))),
    }
}

fn query(
    source: &str,
    aerosol_source: Option<&str>,
    ecmwf_source: Option<&str>,
    now: DateTime<Utc>,
    timeout: StdDuration,
    timeout_seconds: f64,
    aerosol_targets: &[DateTime<Utc>],
) -> Result<Value, String> {
    match source {
        "gfs" => query_gfs(now, timeout),
        "ecmwf" => query_ecmwf(now, timeout, ecmwf_source),
        "cams" if aerosol_source == Some("geos-fp") => {
            query_geos_fp(now, timeout_seconds, aerosol_targets)
        }
        "cams" => query_cams(now, timeout_seconds),
        _ => Err("unknown publication source".into()),
    }
}

fn cached(source: &str, now: DateTime<Utc>) -> Option<Value> {
    let key = format!("{source}:{}", now.format("%Y%m%d%H"));
    let mut values = cache().lock().unwrap_or_else(|e| e.into_inner());
    let (created, value) = values.get(&key)?.clone();
    if created.elapsed() < CACHE_TTL {
        return Some(value);
    }
    values.remove(&key);
    None
}

fn evict(source: &str, now: DateTime<Utc>) {
    let key = format!("{source}:{}", now.format("%Y%m%d%H"));
    let mut values = cache().lock().unwrap_or_else(|e| e.into_inner());
    values.remove(&key);
}

fn store(source: &str, now: DateTime<Utc>, value: Value) -> Value {
    if value["verified"] != true {
        return value;
    }
    let key = format!("{source}:{}", now.format("%Y%m%d%H"));
    let mut values = cache().lock().unwrap_or_else(|e| e.into_inner());
    values.retain(|_, (created, _)| created.elapsed() < CACHE_TTL);
    if !values.contains_key(&key) && values.len() >= MAX_CACHE_ENTRIES {
        if let Some(oldest_key) = values
            .iter()
            .min_by_key(|(_, (created, _))| *created)
            .map(|(k, _)| k.clone())
        {
            values.remove(&oldest_key);
        }
    }
    values.insert(key, (Instant::now(), value.clone()));
    value
}

fn validate_sources(sources: &[String]) -> Result<Vec<String>, String> {
    if sources.len() > 3 {
        return Err("publication source limit exceeded".into());
    }
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for source in sources {
        if !["gfs", "ecmwf", "cams"].contains(&source.as_str()) {
            return Err("unknown publication source".into());
        }
        if seen.insert(source.as_str()) {
            result.push(source.clone());
        }
    }
    Ok(result)
}

pub fn execute(params: Params) -> Result<Value, String> {
    let timeout = checked_timeout(params.timeout_seconds)?;
    let now = parse_now(params.now_utc.as_deref())?;
    let sources = validate_sources(&params.sources)?;
    let aerosol_source = params.aerosol_source.as_deref();
    if let Some(src) = aerosol_source {
        if !["cams", "geos-fp"].contains(&src) {
            return Err("aerosol_source must be cams or geos-fp".into());
        }
    }
    let ecmwf_source = params.ecmwf_source.as_deref();
    if let Some(src) = ecmwf_source {
        if !["aws", "google", "ecmwf"].contains(&src) {
            return Err("ecmwf_source must be ecmwf, aws or google".into());
        }
    }
    if params.aerosol_target_times.len() > 256 {
        return Err("aerosol target time limit exceeded".into());
    }
    let aerosol_targets: Vec<_> = params
        .aerosol_target_times
        .iter()
        .map(|value| time_contract::parse_utc(value))
        .collect::<Result<BTreeSet<_>, _>>()?
        .into_iter()
        .collect();
    let aerosol_targets_ref = &aerosol_targets;
    let values = std::thread::scope(|scope| {
        let handles = sources
            .into_iter()
            .map(|source| {
                let key = source.clone();
                let is_geos_fp = key == "cams" && aerosol_source == Some("geos-fp");
                let targets = aerosol_targets_ref;
                scope.spawn(move || {
                    let cache_key = if is_geos_fp {
                        if targets.is_empty() {
                            "geos-fp".to_string()
                        } else {
                            format!(
                                "geos-fp:{}",
                                targets
                                    .iter()
                                    .copied()
                                    .map(time_contract::iso)
                                    .collect::<Vec<_>>()
                                    .join("|")
                            )
                        }
                    } else if key == "ecmwf" {
                        match ecmwf_source {
                            Some(src) => format!("ecmwf:{src}"),
                            None => "ecmwf".to_string(),
                        }
                    } else {
                        key.clone()
                    };
                    let cached_value = if params.force_refresh {
                        None
                    } else {
                        cached(&cache_key, now)
                    };
                    let value = if let Some(value) = cached_value {
                        value
                    } else {
                        let fallback_key = if is_geos_fp { "geos-fp" } else { key.as_str() };
                        let value = query(
                            &key,
                            aerosol_source,
                            ecmwf_source,
                            now,
                            timeout,
                            params.timeout_seconds,
                            targets,
                        )
                        .unwrap_or_else(|err| {
                            publication_with_error(
                                heuristic(fallback_key, now).unwrap_or(now),
                                false,
                                Some(err),
                            )
                        });
                        if value["verified"] == true {
                            store(&cache_key, now, value)
                        } else {
                            if params.force_refresh {
                                evict(&cache_key, now);
                            }
                            value
                        }
                    };
                    (key, value)
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .map_err(|_| "publication probe worker panicked".to_string())
            })
            .collect::<Result<Vec<_>, _>>()
    })?;
    let publications = values.into_iter().collect::<Map<_, _>>();
    Ok(json!({
        "contract": "rust-desktop-publications-v1",
        "runtime_python_used": false,
        "publications": publications,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 10, 15, 30, 0).unwrap()
    }

    #[test]
    fn heuristics_match_legacy_cycle_boundaries() {
        assert_eq!(
            heuristic("gfs", now()).unwrap(),
            Utc.with_ymd_and_hms(2026, 11, 10, 6, 0, 0).unwrap()
        );
        assert_eq!(
            heuristic("ecmwf", now()).unwrap(),
            Utc.with_ymd_and_hms(2026, 11, 10, 0, 0, 0).unwrap()
        );
        assert_eq!(
            heuristic("cams", now()).unwrap(),
            Utc.with_ymd_and_hms(2026, 11, 10, 0, 0, 0).unwrap()
        );
    }

    #[test]
    fn probe_urls_match_provider_contracts() {
        let cycle = Utc.with_ymd_and_hms(2026, 11, 10, 6, 0, 0).unwrap();
        assert_eq!(
            gfs_probe_url(cycle),
            "https://nomads.ncep.noaa.gov/pub/data/nccf/com/gfs/prod/gfs.20261110/06/atmos/gfs.t06z.pgrb2.0p25.f006"
        );
        assert_eq!(
            ecmwf_probe_url(ECMWF_BASES[0].1, cycle),
            "https://ecmwf-forecasts.s3.eu-central-1.amazonaws.com/20261110/06z/ifs/0p25/oper/20261110060000-0h-oper-fc.index"
        );
    }

    #[test]
    fn invalid_timeout_and_empty_sources_are_rejected_or_empty() {
        let invalid = execute(Params {
            sources: vec![],
            now_utc: Some("2026-11-10T15:30:00Z".into()),
            timeout_seconds: 0.0001,
            force_refresh: false,
            aerosol_source: None,
            ecmwf_source: None,
            aerosol_target_times: Vec::new(),
        });
        assert!(invalid.is_err());
        let result = execute(Params {
            sources: vec![],
            now_utc: Some("2026-11-10T15:30:00Z".into()),
            timeout_seconds: 0.2,
            force_refresh: false,
            aerosol_source: None,
            ecmwf_source: None,
            aerosol_target_times: Vec::new(),
        })
        .unwrap();
        assert_eq!(result["publications"], json!({}));
        assert_eq!(result["runtime_python_used"], false);
    }

    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn unverified_publications_are_never_cached_and_force_refresh_defaults_false() {
        let _test_guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let probe_time = Utc.with_ymd_and_hms(2026, 11, 18, 9, 0, 0).unwrap();
        let cycle = Utc.with_ymd_and_hms(2026, 11, 18, 0, 0, 0).unwrap();
        let unverified = store("gfs", probe_time, publication(cycle, false));
        assert_eq!(unverified["verified"], false);
        assert!(cached("gfs", probe_time).is_none());

        let verified = store("gfs", probe_time, publication(cycle, true));
        assert_eq!(verified["verified"], true);
        assert_eq!(cached("gfs", probe_time).unwrap()["verified"], true);

        let default_params: Params = serde_json::from_value(json!({
            "sources": ["gfs"]
        }))
        .unwrap();
        assert!(!default_params.force_refresh);
        let forced_params: Params = serde_json::from_value(json!({
            "sources": ["gfs"],
            "force_refresh": true
        }))
        .unwrap();
        assert!(forced_params.force_refresh);
    }

    #[test]
    fn ecmwf_bases_respect_explicit_mirror_selection() {
        assert_eq!(ecmwf_bases_for(Some("aws")), vec![ECMWF_BASES[0].1]);
        assert_eq!(ecmwf_bases_for(Some("google")), vec![ECMWF_BASES[1].1]);
        assert_eq!(ecmwf_bases_for(Some("ecmwf")), vec![ECMWF_BASES[2].1]);
        assert_eq!(ecmwf_bases_for(None).len(), 3);
    }

    #[test]
    fn force_refresh_eviction_and_cache_capacity_bound() {
        let _test_guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base_time = Utc.with_ymd_and_hms(2026, 11, 20, 0, 0, 0).unwrap();
        let cycle = Utc.with_ymd_and_hms(2026, 11, 19, 18, 0, 0).unwrap();
        store("gfs-evict-test", base_time, publication(cycle, true));
        assert!(cached("gfs-evict-test", base_time).is_some());
        evict("gfs-evict-test", base_time);
        assert!(cached("gfs-evict-test", base_time).is_none());

        for idx in 0..(MAX_CACHE_ENTRIES + 16) {
            let t = base_time + Duration::hours(idx as i64);
            store(&format!("cap-test-{idx}"), t, publication(cycle, true));
        }
        let guard = cache().lock().unwrap_or_else(|e| e.into_inner());
        assert!(guard.len() <= MAX_CACHE_ENTRIES);
    }
}
