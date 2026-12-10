//! Cache-only high-score sunset/sunrise alert rules and webhook delivery
//! (Bark, Server酱, or generic JSON webhook).

use crate::{paths, time_contract};
use chrono::{DateTime, Duration, Utc};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration as StdDuration, SystemTime},
};

const SETTINGS_CONTRACT: &str = "firesky-alert-rules-v1";
const LEDGER_CONTRACT: &str = "firesky-alert-sent-v1";
const MAX_SETTINGS_BYTES: u64 = 64 * 1024;
const MAX_LEDGER_BYTES: u64 = 256 * 1024;
const MAX_SPOTS: usize = 32;
const MAX_RECENT_ALERTS: usize = 20;
const SENT_TTL_DAYS: i64 = 7;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WatchedSpot {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elevation_m: Option<f64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AlertRules {
    pub contract: String,
    pub enabled: bool,
    pub threshold: f64,
    pub spots: Vec<WatchedSpot>,
    pub webhook_url: String,
    pub webhook_type: String,
    pub notify_desktop: bool,
}

impl Default for AlertRules {
    fn default() -> Self {
        Self {
            contract: SETTINGS_CONTRACT.to_owned(),
            enabled: false,
            threshold: 1.5,
            spots: Vec::new(),
            webhook_url: String::new(),
            webhook_type: "auto".to_owned(),
            notify_desktop: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RecentAlert {
    pub id: String,
    pub title: String,
    pub body: String,
    pub spot_name: String,
    pub target_date: String,
    pub phenomenon: String,
    pub model_source: String,
    pub peak_quality_index: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_time_local: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_hex: Option<String>,
    pub triggered_at_utc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_status: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct AlertLedger {
    contract: String,
    sent: BTreeMap<String, String>,
    recent_alerts: Vec<RecentAlert>,
}

impl Default for AlertLedger {
    fn default() -> Self {
        Self {
            contract: LEDGER_CONTRACT.to_owned(),
            sent: BTreeMap::new(),
            recent_alerts: Vec::new(),
        }
    }
}

fn settings_path(workspace: &Path) -> PathBuf {
    paths::resolve(
        workspace,
        "FIRESKY_SETTINGS_DIR",
        ".firesky/settings",
        "settings",
    )
    .join("alert_rules.json")
}

fn ledger_path(workspace: &Path) -> PathBuf {
    paths::resolve(workspace, "FIRESKY_STATE_DIR", ".firesky/state", "state")
        .join("alert-sent.json")
}

fn ledger_lock_path(workspace: &Path) -> PathBuf {
    ledger_path(workspace).with_file_name("alert-sent.lock")
}

fn atomic_write_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err("alert settings/state path must be a regular file".into());
        }
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("alert path has no parent directory")?;
    fs::create_dir_all(parent).map_err(|e| format!("cannot create alert directory: {e}"))?;
    if !fs::symlink_metadata(parent)
        .map_err(|e| format!("cannot verify alert directory: {e}"))?
        .file_type()
        .is_dir()
    {
        return Err("alert settings/state directory cannot be a symlink".into());
    }
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| format!("cannot serialize alert json: {e}"))?;
    let mut temp = tempfile::Builder::new()
        .prefix(".firesky-alert-")
        .tempfile_in(parent)
        .map_err(|e| format!("cannot create alert temp file: {e}"))?;
    temp.write_all(&bytes)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| format!("cannot write alert temp file: {e}"))?;
    temp.persist(path)
        .map_err(|e| format!("cannot persist alert file: {}", e.error))?;
    Ok(())
}

fn is_loopback_host(raw_host: &str) -> bool {
    let host = raw_host.trim_matches(['[', ']']);
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| match ip {
                std::net::IpAddr::V4(v4) => v4.is_loopback(),
                std::net::IpAddr::V6(v6) => v6.is_loopback(),
            })
}

fn is_disallowed_v4(v4: std::net::Ipv4Addr, block_loopback: bool) -> bool {
    let octets = v4.octets();
    let is_cgnat = octets[0] == 100 && (64..=127).contains(&octets[1]);
    octets[0] == 0
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || is_cgnat
        || (block_loopback && v4.is_loopback())
}

fn is_disallowed_non_loopback_ip(raw_host: &str) -> bool {
    let host = raw_host.trim_matches(['[', ']']);
    let normalized = host.trim_end_matches('.');
    if normalized.eq_ignore_ascii_case("localhost")
        || normalized.to_ascii_lowercase().ends_with(".localhost")
    {
        return true;
    }
    let Ok(ip) = host.parse::<std::net::IpAddr>() else {
        return false;
    };
    match ip {
        std::net::IpAddr::V4(v4) => is_disallowed_v4(v4, false),
        std::net::IpAddr::V6(v6) => {
            v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                || v6
                    .to_ipv4_mapped()
                    .or_else(|| v6.to_ipv4())
                    .is_some_and(|v4| is_disallowed_v4(v4, true))
        }
    }
}

fn validate_webhook_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if trimmed.len() > 1024 || trimmed.chars().any(char::is_whitespace) {
        return Err("invalid webhook URL length or whitespace".into());
    }
    let url = Url::parse(trimmed).map_err(|_| "invalid webhook URL")?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("webhook URL must not include embedded credentials or fragment".into());
    }
    let Some(host) = url.host_str() else {
        return Err("webhook URL must specify a valid host".into());
    };
    let is_loopback = is_loopback_host(host);
    if !(url.scheme() == "https" || (url.scheme() == "http" && is_loopback)) {
        return Err("webhook URL must use HTTPS (HTTP allowed only on localhost)".into());
    }
    if !is_loopback && is_disallowed_non_loopback_ip(host) {
        return Err("webhook URL cannot target non-public IP literals".into());
    }
    Ok(trimmed.to_owned())
}

fn normalize_loaded_rules(mut parsed: AlertRules) -> AlertRules {
    parsed.threshold = if parsed.threshold.is_finite() {
        ((parsed.threshold.clamp(0.3, 2.5)) * 100.0).round() / 100.0
    } else {
        1.5
    };
    if !matches!(
        parsed.webhook_type.as_str(),
        "auto" | "bark" | "serverchan" | "generic"
    ) {
        parsed.webhook_type = "auto".to_owned();
    }
    parsed.webhook_url = validate_webhook_url(&parsed.webhook_url).unwrap_or_default();
    parsed.spots.retain_mut(|spot| {
        let trimmed_name = spot.name.trim();
        if trimmed_name.is_empty()
            || trimmed_name.len() > 128
            || !spot.lat.is_finite()
            || !(-90.0..=90.0).contains(&spot.lat)
            || !spot.lon.is_finite()
            || !(-180.0..=180.0).contains(&spot.lon)
        {
            return false;
        }
        spot.name = trimmed_name.to_owned();
        spot.elevation_m = spot
            .elevation_m
            .filter(|v| v.is_finite() && (-500.0..=9000.0).contains(v));
        spot.note = spot.note.trim().chars().take(128).collect();
        true
    });
    parsed.spots.truncate(MAX_SPOTS);
    parsed
}

fn read_bounded_regular_file(path: &Path, limit: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    let file_meta = file.metadata().ok()?;
    if !file_meta.is_file() || file_meta.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > limit {
        return None;
    }
    Some(bytes)
}

fn read_rules(workspace: &Path) -> AlertRules {
    let path = settings_path(workspace);
    let Some(bytes) = read_bounded_regular_file(&path, MAX_SETTINGS_BYTES) else {
        return AlertRules::default();
    };
    let Ok(parsed) = serde_json::from_slice::<AlertRules>(&bytes) else {
        return AlertRules::default();
    };
    if parsed.contract != SETTINGS_CONTRACT {
        return AlertRules::default();
    }
    normalize_loaded_rules(parsed)
}

fn read_ledger(workspace: &Path) -> AlertLedger {
    let path = ledger_path(workspace);
    let Some(bytes) = read_bounded_regular_file(&path, MAX_LEDGER_BYTES) else {
        return AlertLedger::default();
    };
    let Ok(parsed) = serde_json::from_slice::<AlertLedger>(&bytes) else {
        return AlertLedger::default();
    };
    if parsed.contract != LEDGER_CONTRACT {
        return AlertLedger::default();
    }
    parsed
}

fn optional_bool_field(obj: &serde_json::Map<String, Value>, key: &str, default: bool) -> Result<bool, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(v)) => Ok(*v),
        Some(_) => Err(format!("{key} must be a boolean")),
    }
}

fn optional_str_field<'a>(obj: &'a serde_json::Map<String, Value>, key: &str, default: &'a str) -> Result<&'a str, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

fn validate_and_normalize_rules(params: &Value) -> Result<AlertRules, String> {
    let obj = params
        .as_object()
        .ok_or("alert rules payload must be a JSON object")?;
    let enabled = optional_bool_field(obj, "enabled", false)?;
    let threshold = match obj.get("threshold") {
        None | Some(Value::Null) => 1.5,
        Some(value) => value
            .as_f64()
            .ok_or("alert threshold must be a finite number between 0.3 and 2.5")?,
    };
    if !threshold.is_finite() || !(0.3..=2.5).contains(&threshold) {
        return Err("alert threshold must be between 0.3 and 2.5".into());
    }
    let webhook_type = match optional_str_field(obj, "webhook_type", "auto")? {
        t @ ("auto" | "bark" | "serverchan" | "generic") => t.to_owned(),
        _ => return Err("webhook_type must be auto, bark, serverchan, or generic".into()),
    };
    let webhook_url = validate_webhook_url(optional_str_field(obj, "webhook_url", "")?)?;
    let notify_desktop = optional_bool_field(obj, "notify_desktop", true)?;

    let mut spots = Vec::new();
    let raw_spots = match obj.get("spots") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => Some(items),
        Some(_) => return Err("spots must be an array".into()),
    };
    if let Some(items) = raw_spots {
        if items.len() > MAX_SPOTS {
            return Err("too many watched spots (max 32)".into());
        }
        for item in items {
            let spot_obj = item
                .as_object()
                .ok_or("watched spot must be a JSON object")?;
            let name = spot_obj
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let lat = spot_obj
                .get("lat")
                .and_then(Value::as_f64)
                .unwrap_or(f64::NAN);
            let lon = spot_obj
                .get("lon")
                .and_then(Value::as_f64)
                .unwrap_or(f64::NAN);
            if name.is_empty()
                || name.len() > 128
                || !lat.is_finite()
                || !(-90.0..=90.0).contains(&lat)
                || !lon.is_finite()
                || !(-180.0..=180.0).contains(&lon)
            {
                return Err("watched spot requires valid name and finite lat/lon".into());
            }
            let elevation_m = match spot_obj.get("elevation_m") {
                None | Some(Value::Null) => None,
                Some(val) => {
                    let raw = val
                        .as_f64()
                        .ok_or("watched spot elevation_m must be a finite number")?;
                    (raw.is_finite() && (-500.0..=9000.0).contains(&raw)).then_some(raw)
                }
            };
            let note = optional_str_field(spot_obj, "note", "")?
                .trim()
                .chars()
                .take(128)
                .collect();
            spots.push(WatchedSpot {
                name: name.to_owned(),
                lat,
                lon,
                elevation_m,
                note,
            });
        }
    }

    Ok(AlertRules {
        contract: SETTINGS_CONTRACT.to_owned(),
        enabled,
        threshold: (threshold * 100.0).round() / 100.0,
        spots,
        webhook_url,
        webhook_type,
        notify_desktop,
    })
}

pub fn load_status(workspace: &Path) -> Result<Value, String> {
    let rules = read_rules(workspace);
    let ledger = read_ledger(workspace);
    Ok(json!({
        "contract": SETTINGS_CONTRACT,
        "enabled": rules.enabled,
        "threshold": rules.threshold,
        "spots": rules.spots,
        "webhook_url": rules.webhook_url,
        "webhook_configured": !rules.webhook_url.is_empty(),
        "webhook_type": rules.webhook_type,
        "notify_desktop": rules.notify_desktop,
        "recent_alerts": ledger.recent_alerts,
    }))
}

pub fn save(workspace: &Path, params: Value) -> Result<Value, String> {
    let rules = validate_and_normalize_rules(&params)?;
    atomic_write_json(&settings_path(workspace), &rules)?;
    load_status(workspace)
}

fn resolve_webhook_kind<'a>(webhook_type: &'a str, url: &str) -> &'a str {
    if webhook_type != "auto" {
        return webhook_type;
    }
    let lower = url.to_ascii_lowercase();
    if lower.contains("day.app") {
        "bark"
    } else if lower.contains("sctapi.ftqq.com") || lower.ends_with(".send") {
        "serverchan"
    } else {
        "generic"
    }
}

fn post_webhook(
    webhook_url: &str,
    webhook_type: &str,
    title: &str,
    body: &str,
    meta: &Value,
) -> Result<(), String> {
    let validated = validate_webhook_url(webhook_url)?;
    if validated.is_empty() {
        return Err("webhook URL is empty".into());
    }
    let kind = resolve_webhook_kind(webhook_type, &validated);
    let payload = match kind {
        "bark" => json!({
            "title": title,
            "body": body,
            "group": "FireSky",
        }),
        "serverchan" => json!({
            "title": title,
            "desp": body,
        }),
        _ => json!({
            "event": "firesky_alert",
            "title": title,
            "body": body,
            "meta": meta,
        }),
    };
    static CLIENT: OnceLock<Result<reqwest::blocking::Client, String>> = OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            crate::http_client::builder()
                .timeout(StdDuration::from_secs(12))
                .redirect(reqwest::redirect::Policy::custom(|attempt| {
                    if attempt.previous().len() >= 3 {
                        return attempt.error("too many webhook redirects");
                    }
                    let next = attempt.url();
                    if !next.username().is_empty() || next.password().is_some() {
                        return attempt.error("webhook redirect contains embedded credentials");
                    }
                    let origin_is_loopback = attempt
                        .previous()
                        .first()
                        .and_then(|url| url.host_str())
                        .is_some_and(is_loopback_host);
                    let Some(next_host) = next.host_str() else {
                        return attempt.error("unsafe webhook redirect target");
                    };
                    let next_is_loopback = is_loopback_host(next_host);
                    if next.scheme() == "https"
                        && !next_is_loopback
                        && !is_disallowed_non_loopback_ip(next_host)
                    {
                        attempt.follow()
                    } else if origin_is_loopback
                        && next_is_loopback
                        && (next.scheme() == "http" || next.scheme() == "https")
                    {
                        attempt.follow()
                    } else {
                        attempt.error("unsafe webhook redirect target")
                    }
                }))
                .build()
                .map_err(|_| "cannot build alert HTTP client".to_owned())
        })
        .as_ref()
        .map_err(Clone::clone)?;
    let body_bytes = serde_json::to_vec(&payload).map_err(|_| "cannot encode alert payload")?;
    let resp = client
        .post(&validated)
        .header("Content-Type", "application/json")
        .body(body_bytes)
        .send()
        .map_err(|_| "alert webhook request failed (URL redacted)".to_owned())?;
    if !resp.status().is_success() {
        return Err(format!(
            "alert webhook HTTP status {}",
            resp.status().as_u16()
        ));
    }
    Ok(())
}

pub fn send_test_webhook(workspace: &Path, params: Value) -> Result<Value, String> {
    let saved = read_rules(workspace);
    let url_raw = params["webhook_url"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or(saved.webhook_url);
    let wtype = params["webhook_type"]
        .as_str()
        .unwrap_or(&saved.webhook_type);
    let url = validate_webhook_url(&url_raw)?;
    if url.is_empty() {
        return Err("请先填写 Bark / Server酱 / Webhook URL。".into());
    }
    let title = "FireSky 火烧云测试预警";
    let body = "这是一条来自 FireSky 的测试推送：当关注地点火烧云指数达到设定阈值时将自动提醒。";
    post_webhook(
        &url,
        wtype,
        title,
        body,
        &json!({"test": true, "threshold": saved.threshold}),
    )?;
    Ok(json!({
        "ok": true,
        "webhook_type": resolve_webhook_kind(wtype, &url),
    }))
}

fn spot_dedup_key(date: &str, phenomenon: &str, spot: &WatchedSpot) -> String {
    format!("{date}|{phenomenon}|{:.3}|{:.3}", spot.lat, spot.lon)
}

fn recent_alert_matches_key(alert: &RecentAlert, key: &str) -> bool {
    alert
        .id
        .rsplit_once('|')
        .is_some_and(|(alert_key, _)| alert_key == key)
}

fn best_model_summary(models: &serde_json::Map<String, Value>) -> Option<(&str, &Value, f64)> {
    let mut best: Option<(&str, &Value, f64)> = None;
    for (name, report) in models {
        let Some(peak) = report["peak_quality_index"]
            .as_f64()
            .or_else(|| report["quality_index"].as_f64())
            .filter(|v| v.is_finite())
        else {
            continue;
        };
        if best.is_none_or(|(_, _, cur)| peak > cur) {
            best = Some((name.as_str(), report, peak));
        }
    }
    best
}

fn short_local_time(iso: Option<&str>) -> String {
    iso.and_then(|s| s.split('T').nth(1))
        .and_then(|t| t.get(..5))
        .unwrap_or("—")
        .to_owned()
}

fn longitude_timezone(lon: f64) -> String {
    let offset = (lon / 15.0).round().clamp(-12.0, 14.0) as i32;
    if offset == 0 {
        "UTC".to_owned()
    } else if offset > 0 {
        format!("Etc/GMT-{}", offset)
    } else {
        format!("Etc/GMT+{}", -offset)
    }
}

fn resolve_spot_timezone(timezone_manifest: Option<&Path>, spot: &WatchedSpot) -> String {
    if let Some(manifest) = timezone_manifest {
        if let Ok((zones, _)) =
            crate::timezone_lookup::lookup_batch(manifest, &[[spot.lat, spot.lon]])
        {
            if let Some(zone) = zones.into_iter().next().filter(|z| !z.is_empty()) {
                return zone;
            }
        }
    }
    longitude_timezone(spot.lon)
}

fn spot_local_today(now_utc: DateTime<Utc>, timezone_name: &str, lon: f64) -> chrono::NaiveDate {
    if let Ok(tz) = timezone_name.parse::<chrono_tz::Tz>() {
        return now_utc.with_timezone(&tz).date_naive();
    }
    (now_utc + Duration::minutes((lon * 4.0).round() as i64)).date_naive()
}

fn build_alert_point_payload(
    spot: &WatchedSpot,
    date: &str,
    phenomenon: &str,
    timezone_name: &str,
    aerosol_source: &str,
    ecmwf_source: &str,
) -> Value {
    json!({
        "name": spot.name,
        "lat": spot.lat,
        "lon": spot.lon,
        "elevation_m": spot.elevation_m.unwrap_or(0.0),
        "timezone_name": timezone_name,
        "target_date": date,
        "phenomenon": phenomenon,
        "forecast_mode": "model",
        "model_source": "both",
        "ecmwf_source": ecmwf_source,
        "aerosol_source": aerosol_source,
        "radius_km": crate::desktop_context::DEFAULT_RADIUS_KM,
    })
}

pub fn evaluate_after_sync(workspace: &Path) -> Result<Value, String> {
    evaluate_after_sync_with_runtime(workspace, None, None)
}

pub fn evaluate_after_sync_with_runtime(
    workspace: &Path,
    shared_runtime: Option<&crate::desktop_runtime::Runtime>,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<Value, String> {
    use std::sync::atomic::Ordering;
    let rules = read_rules(workspace);
    if !rules.enabled || rules.spots.is_empty() {
        return Ok(json!({"evaluated": 0, "triggered": 0, "skipped": "disabled_or_no_spots"}));
    }
    let ledger_file = ledger_path(workspace);
    let ledger_parent = ledger_file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or("alert ledger path has no parent directory")?;
    fs::create_dir_all(ledger_parent).map_err(|error| error.to_string())?;
    // The lock covers the ledger read, dedup check, webhook delivery and commit.
    // Desktop and sync-helper processes share it, so concurrent evaluations of
    // the same spot cannot both deliver and overwrite each other's ledger state.
    let _ledger_lock = crate::cache_lock::Lock::acquire(&ledger_lock_path(workspace), 5.0)?;
    let now_utc: DateTime<Utc> = SystemTime::now().into();
    let cutoff = now_utc - Duration::days(SENT_TTL_DAYS);
    let mut ledger = read_ledger(workspace);
    let before_sent_len = ledger.sent.len();
    ledger
        .sent
        .retain(|_, ts| time_contract::parse_utc(ts).is_ok_and(|parsed| parsed >= cutoff));
    let pruned_sent = ledger.sent.len() != before_sent_len;

    let owned_runtime = match shared_runtime {
        Some(_) => None,
        None => Some(crate::desktop_runtime::Runtime::new(workspace)?),
    };
    let runtime = shared_runtime.or(owned_runtime.as_ref()).unwrap();
    let timezone_manifest = crate::app_resources::resolve(workspace)
        .ok()
        .and_then(|res| res.timezone_manifest);
    let sync_status = crate::desktop_sync::status(workspace).ok();
    let aerosol_source = sync_status
        .as_ref()
        .and_then(|v| v["settings"]["aerosol_source"].as_str().map(str::to_owned))
        .filter(|s| matches!(s.as_str(), "cams" | "geos-fp"))
        .unwrap_or_else(|| "cams".to_owned());
    let ecmwf_source = sync_status
        .as_ref()
        .and_then(|v| v["settings"]["ecmwf_source"].as_str().map(str::to_owned))
        .filter(|s| matches!(s.as_str(), "ecmwf" | "aws" | "google"))
        .unwrap_or_else(|| "ecmwf".to_owned());

    let mut evaluated = 0usize;
    let mut triggered = 0usize;
    let mut cancelled = false;
    'outer: for spot in &rules.spots {
        let timezone_name = resolve_spot_timezone(timezone_manifest.as_deref(), spot);
        let today = spot_local_today(now_utc, &timezone_name, spot.lon);
        let dates = [
            today.format("%Y-%m-%d").to_string(),
            (today + Duration::days(1)).format("%Y-%m-%d").to_string(),
        ];
        for date in &dates {
            for phenomenon in ["dusk", "dawn"] {
                if cancel.is_some_and(|flag| flag.load(Ordering::Acquire))
                    || crate::desktop_sync::yield_flag_path(workspace).exists()
                {
                    cancelled = true;
                    break 'outer;
                }
                let key = spot_dedup_key(date, phenomenon, spot);
                if ledger.sent.contains_key(&key) {
                    continue;
                }
                evaluated += 1;
                let payload = build_alert_point_payload(
                    spot,
                    date,
                    phenomenon,
                    &timezone_name,
                    &aerosol_source,
                    &ecmwf_source,
                );
                let Ok(forecast) = runtime.compute_cached_point_for_alert(payload, cancel) else {
                    continue;
                };
                let Some(models) = forecast["model_results"].as_object() else {
                    continue;
                };
                let Some((model_name, report, peak)) = best_model_summary(models) else {
                    continue;
                };
                if peak < rules.threshold {
                    continue;
                }

                triggered += 1;
                let phen_zh = if phenomenon == "dawn" {
                    "朝霞"
                } else {
                    "晚霞"
                };
                let level = report["peak_quality_level"]
                    .as_str()
                    .or_else(|| report["quality_level"].as_str())
                    .unwrap_or("高概率火烧云");
                let best_iso = report["best_time_local"].as_str();
                let best_hhmm = short_local_time(best_iso);
                let peak_hex = report["spectral_color"]["peak_hex"]
                    .as_str()
                    .map(str::to_owned);
                let color_zh = report["spectral_color"]["peak_label_zh"]
                    .as_str()
                    .unwrap_or("");
                let color_note = if color_zh.is_empty() {
                    String::new()
                } else {
                    format!(" · {color_zh}")
                };

                let title = format!("🔥 {} {} 预警（{:.2} 分）", spot.name, phen_zh, peak);
                let body = format!(
                    "{date} {phen_zh}（{}）预计达到「{level}」{color_note}，峰值时刻 {best_hhmm}。",
                    model_name.to_uppercase()
                );

                let webhook_status = if !rules.webhook_url.is_empty() {
                    match post_webhook(
                        &rules.webhook_url,
                        &rules.webhook_type,
                        &title,
                        &body,
                        &json!({
                            "spot_name": spot.name,
                            "target_date": date,
                            "phenomenon": phenomenon,
                            "model_source": model_name,
                            "peak_quality_index": peak,
                            "best_time_local": best_iso,
                            "peak_hex": peak_hex,
                        }),
                    ) {
                        Ok(()) => Some("sent".to_owned()),
                        Err(err) => Some(err),
                    }
                } else {
                    None
                };

                let now_iso = time_contract::iso(now_utc);
                // Only mark sent when no webhook is configured or delivery succeeded,
                // so transient webhook failures can retry on the next sync round.
                if webhook_status.is_none() || webhook_status.as_deref() == Some("sent") {
                    ledger.sent.insert(key.clone(), now_iso.clone());
                }
                ledger
                    .recent_alerts
                    .retain(|entry| !recent_alert_matches_key(entry, &key));
                ledger.recent_alerts.insert(
                    0,
                    RecentAlert {
                        id: format!("{key}|{}", now_utc.timestamp()),
                        title,
                        body,
                        spot_name: spot.name.clone(),
                        target_date: date.clone(),
                        phenomenon: phenomenon.to_owned(),
                        model_source: model_name.to_owned(),
                        peak_quality_index: (peak * 100.0).round() / 100.0,
                        best_time_local: best_iso.map(str::to_owned),
                        peak_hex,
                        triggered_at_utc: now_iso,
                        webhook_status,
                    },
                );
                ledger.recent_alerts.truncate(MAX_RECENT_ALERTS);
            }
        }
    }

    if triggered > 0 || pruned_sent || fs::symlink_metadata(&ledger_file).is_err() {
        atomic_write_json(&ledger_file, &ledger)?;
    }

    Ok(json!({
        "evaluated": evaluated,
        "triggered": triggered,
        "cancelled": cancelled,
        "recent_alerts": ledger.recent_alerts,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    };

    #[test]
    fn alert_paths_use_configured_layout_and_ledger_lock_serializes_writers() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            settings_path(dir.path()),
            dir.path().join("settings/alert_rules.json")
        );
        assert_eq!(
            ledger_path(dir.path()),
            dir.path().join("state/alert-sent.json")
        );
        let parent = ledger_path(dir.path()).parent().unwrap().to_owned();
        fs::create_dir_all(&parent).unwrap();
        let lock_path = ledger_lock_path(dir.path());
        let _held = crate::cache_lock::Lock::acquire(&lock_path, 1.0).unwrap();
        assert!(crate::cache_lock::Lock::acquire(&lock_path, 0.0).is_err());
    }

    #[test]
    fn recent_alert_deduplication_uses_location_key_not_display_name() {
        let first_key = "2026-12-06|dawn|30.000|120.000";
        let second_key = "2026-12-06|dawn|31.000|121.000";
        let make_alert = |key: &str| RecentAlert {
            id: format!("{key}|1796515200"),
            title: "same label".into(),
            body: String::new(),
            spot_name: "Home".into(),
            target_date: "2026-12-06".into(),
            phenomenon: "dawn".into(),
            model_source: "gfs".into(),
            peak_quality_index: 1.5,
            best_time_local: None,
            peak_hex: None,
            triggered_at_utc: "2026-12-06T00:00:00Z".into(),
            webhook_status: None,
        };
        let mut alerts = vec![make_alert(first_key), make_alert(second_key)];

        alerts.retain(|alert| !recent_alert_matches_key(alert, first_key));

        assert_eq!(alerts.len(), 1);
        assert!(recent_alert_matches_key(&alerts[0], second_key));
    }

    #[test]
    fn save_and_load_alert_rules_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let saved = save(
            dir.path(),
            json!({
                "enabled": true,
                "threshold": 1.65,
                "spots": [
                    { "name": "外滩", "lat": 31.23, "lon": 121.47, "note": "浦西视角" }
                ],
                "webhook_url": "https://api.day.app/demo-key",
                "webhook_type": "auto",
                "notify_desktop": true
            }),
        )
        .unwrap();
        assert_eq!(saved["enabled"], true);
        assert_eq!(saved["threshold"], 1.65);
        assert_eq!(saved["webhook_configured"], true);
        assert_eq!(saved["spots"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn bark_webhook_test_posts_expected_json_payload() {
        let dir = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        let captured = Arc::new(Mutex::new(Vec::<String>::new()));
        let cap_srv = captured.clone();

        let handle = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(StdDuration::from_secs(2)));
                        let mut raw = Vec::new();
                        let mut buf = [0u8; 4096];
                        let mut expected_total: Option<usize> = None;
                        while let Ok(n) = stream.read(&mut buf) {
                            if n == 0 {
                                break;
                            }
                            raw.extend_from_slice(&buf[..n]);
                            if expected_total.is_none() {
                                if let Some(hdr_end) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                                {
                                    let hdr = String::from_utf8_lossy(&raw[..hdr_end]);
                                    let cl = hdr
                                        .lines()
                                        .find_map(|line| {
                                            let (k, v) = line.split_once(':')?;
                                            if k.eq_ignore_ascii_case("content-length") {
                                                v.trim().parse::<usize>().ok()
                                            } else {
                                                None
                                            }
                                        })
                                        .unwrap_or(0);
                                    expected_total = Some(hdr_end + 4 + cl);
                                }
                            }
                            if let Some(total) = expected_total {
                                if raw.len() >= total {
                                    break;
                                }
                            }
                        }
                        cap_srv
                            .lock()
                            .unwrap()
                            .push(String::from_utf8_lossy(&raw).into_owned());
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        );
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(StdDuration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let url = format!("http://127.0.0.1:{}/push", addr.port());
        let res = send_test_webhook(
            dir.path(),
            json!({
                "webhook_url": url,
                "webhook_type": "bark"
            }),
        )
        .unwrap();
        assert_eq!(res["ok"], true);
        assert_eq!(res["webhook_type"], "bark");

        stop.store(true, Ordering::Release);
        let _ = handle.join();
        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        assert!(reqs[0].contains("FireSky"));
        assert!(reqs[0].contains("\"group\":\"FireSky\""));
    }

    #[test]
    fn best_model_summary_ignores_failed_models() {
        let val = json!({
            "ec": { "peak_quality_index": 2.1 },
            "gfs": { "error": "cache missing" }
        });
        let models = val.as_object().unwrap();
        let (name, _, peak) = best_model_summary(models).expect("valid model should win");
        assert_eq!(name, "ec");
        assert!((peak - 2.1).abs() < 1e-9);
    }

    #[test]
    fn alert_point_payload_matches_engine_contract() {
        let spot = WatchedSpot {
            name: "杭州西湖".into(),
            lat: 30.25,
            lon: 120.15,
            elevation_m: Some(12.0),
            note: String::new(),
        };
        let tz = resolve_spot_timezone(None, &spot);
        assert!(
            tz.parse::<chrono_tz::Tz>().is_ok(),
            "invalid fallback tz: {tz}"
        );
        for phenomenon in ["dusk", "dawn"] {
            let payload =
                build_alert_point_payload(&spot, "2026-11-28", phenomenon, &tz, "geos-fp", "aws");
            assert_eq!(payload["phenomenon"], phenomenon);
            assert_eq!(payload["model_source"], "both");
            assert_eq!(payload["ecmwf_source"], "aws");
            assert_eq!(payload["aerosol_source"], "geos-fp");
            let radius = payload["radius_km"].as_f64().unwrap();
            assert!((100.0..=1000.0).contains(&radius));
            assert!(payload["timezone_name"]
                .as_str()
                .unwrap()
                .parse::<chrono_tz::Tz>()
                .is_ok());
        }
    }

    #[test]
    fn webhook_host_filter_and_longitude_zero_timezone_behave_consistently() {
        let lan = std::net::Ipv4Addr::new(10, 0, 0, 1).to_string();
        let cgnat = std::net::Ipv4Addr::new(100, 64, 0, 1).to_string();
        assert!(is_disallowed_non_loopback_ip(&lan));
        assert!(is_disallowed_non_loopback_ip(&cgnat));
        assert!(!is_disallowed_non_loopback_ip("api.day.app"));
        for bad in [
            "http://[::ffff:127.0.0.1]/hook",
            "https://[::ffff:127.0.0.1]/hook",
            "https://[::ffff:169.254.169.254]/hook",
            "https://[::ffff:10.0.0.1]/hook",
            "https://foo.localhost/hook",
            "https://0.1.2.3/hook",
        ] {
            assert!(
                validate_webhook_url(bad).is_err(),
                "expected rejection for {bad}"
            );
        }
        assert_eq!(longitude_timezone(0.0), "UTC");
        assert_eq!(longitude_timezone(-180.0), "Etc/GMT+12");
        assert_eq!(longitude_timezone(180.0), "Etc/GMT-12");
    }

    #[test]
    fn spot_local_today_uses_iana_timezone_for_western_china() {
        use chrono::{NaiveDate, TimeZone};
        // 2026-11-27 17:00 UTC = 2026-11-28 01:00 CST (Asia/Shanghai),
        // whereas Kashgar's solar longitude (75.99E, ~UTC+5:04) is still 2026-11-27 22:04.
        let now_utc = Utc.with_ymd_and_hms(2026, 11, 27, 17, 0, 0).unwrap();
        assert_eq!(
            spot_local_today(now_utc, "Asia/Shanghai", 75.99),
            NaiveDate::from_ymd_opt(2026, 11, 28).unwrap()
        );
        assert_eq!(
            spot_local_today(now_utc, "Invalid/Zone", 75.99),
            NaiveDate::from_ymd_opt(2026, 11, 27).unwrap()
        );
    }

    #[test]
    fn normalize_loaded_rules_clamps_threshold_and_filters_invalid_spots() {
        let normalized = normalize_loaded_rules(AlertRules {
            contract: SETTINGS_CONTRACT.to_owned(),
            enabled: true,
            threshold: -2.0,
            spots: vec![
                WatchedSpot {
                    name: "  西湖  ".into(),
                    lat: 30.25,
                    lon: 120.15,
                    elevation_m: Some(f64::INFINITY),
                    note: "  测试  ".into(),
                },
                WatchedSpot {
                    name: "非法纬度".into(),
                    lat: 99.0,
                    lon: 120.0,
                    elevation_m: None,
                    note: String::new(),
                },
            ],
            webhook_url: "http://example.com/insecure".into(),
            webhook_type: "unknown".into(),
            notify_desktop: true,
        });
        assert!((normalized.threshold - 0.3).abs() < 1e-9);
        assert_eq!(normalized.webhook_type, "auto");
        assert!(normalized.webhook_url.is_empty());
        assert_eq!(normalized.spots.len(), 1);
        assert_eq!(normalized.spots[0].name, "西湖");
        assert_eq!(normalized.spots[0].elevation_m, None);
        assert_eq!(normalized.spots[0].note, "测试");
    }

    #[test]
    fn save_rejects_malformed_types_and_symlink_directories() {
        let dir = tempfile::tempdir().unwrap();
        assert!(save(dir.path(), json!(["not-object"])).is_err());
        assert!(save(dir.path(), json!({"threshold": true})).is_err());
        assert!(save(dir.path(), json!({"threshold": "high"})).is_err());
        assert!(save(dir.path(), json!({"enabled": 1})).is_err());
        assert!(save(dir.path(), json!({"spots": {}})).is_err());
        assert!(save(
            dir.path(),
            json!({"spots": [{"name": "西湖", "lat": 30.25, "lon": 120.15, "elevation_m": true}]})
        )
        .is_err());

        #[cfg(unix)]
        {
            let linked_ws = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), linked_ws.path().join("settings")).unwrap();
            assert!(save(linked_ws.path(), json!({"enabled": true, "threshold": 1.5})).is_err());
        }
    }
}
