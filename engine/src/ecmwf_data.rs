//! Strict public/basic IFS raw transport. Offline full catalogs are never fetched.
use crate::{
    cache_lock::Lock, ecmwf, grib::EcCodes, tensor_bundle::source_identity, time_contract,
};
use chrono::{DateTime, Duration, Timelike, Utc};
use reqwest::{blocking::Client, header, Url};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

const MAX_INDEX: u64 = 32 * 1024 * 1024;
const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_RECORDS: usize = 100_000;
const MAX_RETAINED_INDEX: usize = 64 * 1024 * 1024;

/// v1.9.7：跨会话 index 缓存（URL → 记录）。已发布周期的 index 内容
/// 不可变，缓存无失效问题；条目上限防内存膨胀（每条 ≤32 MiB 校验过，
/// 实际每条几百 KB）。命中时计入调用方自己的 LRU，语义不变。
static EC_INDEX_CACHE: std::sync::OnceLock<
    std::sync::Mutex<std::collections::VecDeque<(String, std::sync::Arc<Vec<IndexRecord>>)>>,
> = std::sync::OnceLock::new();

const EC_INDEX_CACHE_ENTRIES: usize = 32;

fn global_index_cache(
) -> &'static std::sync::Mutex<std::collections::VecDeque<(String, std::sync::Arc<Vec<IndexRecord>>)>>
{
    EC_INDEX_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::VecDeque::new()))
}

fn global_index_get(url: &str) -> Option<std::sync::Arc<Vec<IndexRecord>>> {
    let mut cache = global_index_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(position) = cache.iter().position(|(cached, _)| cached == url) {
        if let Some((url, records)) = cache.remove(position) {
            let cloned = std::sync::Arc::clone(&records);
            cache.push_back((url, records));
            return Some(cloned);
        }
    }
    None
}

fn global_index_put(url: &str, records: &std::sync::Arc<Vec<IndexRecord>>) {
    let mut cache = global_index_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if cache.iter().any(|(cached, _)| cached == url) {
        return;
    }
    cache.push_back((url.to_string(), std::sync::Arc::clone(records)));
    while cache.len() > EC_INDEX_CACHE_ENTRIES {
        cache.pop_front();
    }
}

fn index_entry_bytes(records: &std::sync::Arc<Vec<IndexRecord>>, url: &str) -> usize {
    std::mem::size_of::<IndexRecord>() * records.capacity()
        + records
            .iter()
            .flat_map(|row| {
                [
                    &row.param,
                    &row.request_type,
                    &row.step,
                    &row.levtype,
                    &row.levelist,
                ]
            })
            .filter_map(|v| v.as_ref())
            .map(String::capacity)
            .sum::<usize>()
        + url.len()
}
const PRESSURE: [&str; 6] = ["gh", "r", "t", "w", "u", "v"];
const SURFACE: [&str; 4] = ["z", "2t", "2d", "sp"];
const LEGACY_SURFACE: [&str; 3] = ["z", "2t", "2d"];
const CLOUD_PARAMS: [&str; 4] = ["tcc", "hcc", "mcc", "lcc"];
const LEGACY_CLOUD_PARAMS: [&str; 1] = ["tcc"];

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub cache_dir: PathBuf,
    pub source: String,
    pub resolution: String,
    pub base_url: Option<String>,
    pub timeout_seconds: f64,
    pub lock_timeout_seconds: f64,
    pub request_attempts: u32,
    pub retry_seconds: f64,
    pub include_sounding_levels: Option<bool>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            cache_dir: ".cache/ecmwf".into(),
            source: "ecmwf".into(),
            resolution: "0p25".into(),
            base_url: None,
            timeout_seconds: 90.0,
            lock_timeout_seconds: 300.0,
            request_attempts: 3,
            retry_seconds: 1.0,
            include_sounding_levels: None,
        }
    }
}
fn safe_url(value: &str) -> Result<Url, String> {
    let url = Url::parse(value).map_err(|_| "invalid EC data URL")?;
    let local = url.host_str().is_some_and(|v| {
        v == "localhost"
            || v.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    if (url.scheme() != "https" && !(url.scheme() == "http" && local))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.host().is_none()
    {
        return Err(
            "EC data URLs require HTTPS (HTTP only on loopback), without credentials/fragment"
                .into(),
        );
    }
    Ok(url)
}
impl Config {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.cache_dir.as_os_str().is_empty()
            || self.resolution != "0p25"
            || !["aws", "google", "ecmwf"].contains(&self.source.as_str())
            || !self.timeout_seconds.is_finite()
            || !(0.001..=3600.0).contains(&self.timeout_seconds)
            || !self.lock_timeout_seconds.is_finite()
            || !(0.0..=3600.0).contains(&self.lock_timeout_seconds)
            || !self.retry_seconds.is_finite()
            || !(0.0..=120.0).contains(&self.retry_seconds)
            || !(1..=32).contains(&self.request_attempts)
        {
            return Err("invalid bounded EC public/basic data configuration".into());
        }
        if let Some(value) = &self.base_url {
            if safe_url(value)?.query().is_some() {
                return Err("EC data base URL cannot contain a query".into());
            }
        }
        Ok(())
    }
    fn url(&self, cycle: DateTime<Utc>, hour: i64, extension: &str) -> Result<Url, String> {
        let base = self
            .base_url
            .as_deref()
            .unwrap_or(match self.source.as_str() {
                "aws" => "https://ecmwf-forecasts.s3.eu-central-1.amazonaws.com",
                "google" => "https://storage.googleapis.com/ecmwf-open-data",
                _ => "https://data.ecmwf.int/forecasts",
            });
        let stream = if cycle.date_naive() < chrono::NaiveDate::from_ymd_opt(2026, 5, 12).unwrap()
            && [6, 18].contains(&cycle.hour())
        {
            "scda"
        } else {
            "oper"
        };
        safe_url(&format!(
            "{}/{}/{:02}z/ifs/0p25/{stream}/{}0000-{hour}h-{stream}-fc.{extension}",
            base.trim_end_matches('/'),
            cycle.format("%Y%m%d"),
            cycle.hour(),
            cycle.format("%Y%m%d%H")
        ))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    pub operation: String,
    #[serde(default)]
    pub config: Config,
    pub cycle_utc: Option<String>,
    pub forecast_hour: Option<i64>,
    pub forecast_hours: Option<Vec<i64>>,
    pub reference_utc: Option<String>,
    pub now_utc: Option<String>,
    #[serde(default)]
    pub evaluation_utcs: Vec<String>,
    #[serde(default = "max_cycles")]
    pub max_cycles: usize,
    #[serde(default)]
    pub allow_download: bool,
    #[serde(default = "yes")]
    pub use_cache_for_cycle: bool,
}
fn max_cycles() -> usize {
    8
}
fn yes() -> bool {
    true
}
fn parse_cycle(value: &str) -> Result<DateTime<Utc>, String> {
    let cycle = time_contract::parse_utc(value)?;
    if cycle.minute() != 0 || cycle.second() != 0 || cycle.timestamp_subsec_nanos() != 0 {
        return Err("EC public/basic cycle must be on an exact UTC hour".into());
    }
    Ok(cycle)
}
pub(crate) fn path(root: &Path, cycle: DateTime<Utc>, hour: i64) -> PathBuf {
    root.join(cycle.format("%Y-%m-%d").to_string())
        .join(format!("{:02}Z", cycle.hour()))
        .join(format!(
            "ifs-basic-v2-{}-f{hour:03}.grib2",
            cycle.format("%Y%m%d%H")
        ))
}
fn sidecar(path: &Path) -> PathBuf {
    path.with_file_name(format!(
        "{}.json",
        path.file_name().unwrap().to_string_lossy()
    ))
}
#[cfg(test)]
fn metadata_with_cloud_params(
    config: &Config,
    cycle: DateTime<Utc>,
    hour: i64,
    cloud_params: &[&str],
) -> Value {
    metadata_with_params(config, cycle, hour, cloud_params, &SURFACE)
}
fn metadata_with_params(
    config: &Config,
    cycle: DateTime<Utc>,
    hour: i64,
    cloud_params: &[&str],
    surface_params: &[&str],
) -> Value {
    json!({"schema":"firesky-ecmwf-ifs-basic-v2","schema_version":2,
        "contract":"public-open-data/basic","model":"ifs","member":"ecmwf-ifs-basic",
        "source":config.source,"resolution":config.resolution,
        "cycle_utc":cycle.to_rfc3339_opts(chrono::SecondsFormat::Secs,true),"forecast_hour":hour,
        "valid_time_utc":(cycle+Duration::hours(hour)).to_rfc3339_opts(chrono::SecondsFormat::Secs,true),
        "pressure_levels_hpa":ecmwf::LEVELS,"pressure_params":PRESSURE,
        "cloud_params":cloud_params,"surface_params":surface_params,"terrain_step_hour":0})
}
#[cfg(test)]
fn metadata(config: &Config, cycle: DateTime<Utc>, hour: i64) -> Value {
    metadata_with_cloud_params(config, cycle, hour, &CLOUD_PARAMS)
}
fn metadata_has_layer_clouds(stored: &Value) -> bool {
    stored
        .get("cloud_params")
        .and_then(Value::as_array)
        .is_some_and(|params| {
            ["hcc", "mcc", "lcc"]
                .iter()
                .all(|needle| params.iter().any(|item| item.as_str() == Some(*needle)))
        })
}
fn metadata_matches(stored: &Value, config: &Config, cycle: DateTime<Utc>, hour: i64) -> bool {
    let Some(source) = stored.get("source").and_then(Value::as_str) else {
        return false;
    };
    if !["aws", "google", "ecmwf"].contains(&source) {
        return false;
    }
    let mut normalized = stored.clone();
    if let Some(obj) = normalized.as_object_mut() {
        obj.insert("source".into(), json!(config.source));
        obj.remove("sounding_extra_levels_hpa");
        obj.remove("sounding_extra_params");
        obj.remove("sounding_requested");
        if let Some(params) = obj.get_mut("surface_params").and_then(Value::as_array_mut) {
            params.retain(|item| !matches!(item.as_str(), Some("10u" | "10v")));
        }
    }
    [CLOUD_PARAMS.as_slice(), LEGACY_CLOUD_PARAMS.as_slice()]
        .iter()
        .any(|cloud_params| {
            [SURFACE.as_slice(), LEGACY_SURFACE.as_slice()]
                .iter()
                .any(|surface_params| {
                    normalized
                        == metadata_with_params(config, cycle, hour, cloud_params, surface_params)
                })
        })
}
fn regular(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(m) if !m.is_file() => {
            Err("EC cache destination must be a regular nonsymlink file".into())
        }
        Ok(m) if m.len() > MAX_FILE => Err("EC cache file exceeds 512 MiB".into()),
        Ok(m) => Ok(m.len() > 0),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
fn cached(
    codes: &EcCodes,
    config: &Config,
    cycle: DateTime<Utc>,
    hour: i64,
    target: &Path,
) -> Result<(Value, bool), String> {
    let has_layer_clouds = cached_layer_clouds(config, cycle, hour, target)?;
    Ok((
        ecmwf::probe_basic(codes, target, cycle, hour)?,
        has_layer_clouds,
    ))
}

/// Metadata-only admission for desktop preflight; full GRIB validation still
/// happens during resolution. Legacy TCC-only bundles need a layer upgrade.
pub(crate) fn cached_layer_clouds(
    config: &Config,
    cycle: DateTime<Utc>,
    hour: i64,
    target: &Path,
) -> Result<bool, String> {
    let meta_path = sidecar(target);
    if !regular(&meta_path)? {
        return Err("EC cached basic bundle has no valid metadata sidecar".into());
    }
    let mut bytes = Vec::new();
    File::open(meta_path)
        .map_err(|e| e.to_string())?
        .take(64 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let stored =
        serde_json::from_slice::<Value>(&bytes).map_err(|_| "invalid EC cache metadata JSON")?;
    if bytes.len() > 64 * 1024 || !metadata_matches(&stored, config, cycle, hour) {
        return Err("EC cached basic bundle metadata does not match requested contract".into());
    }
    Ok(metadata_has_layer_clouds(&stored))
}

fn index_text<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(value.as_str().map(str::to_owned))
}
fn index_integer<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u64>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    Ok(value.as_u64())
}
#[derive(Deserialize)]
struct IndexRecord {
    #[serde(default, deserialize_with = "index_text")]
    param: Option<String>,
    #[serde(default, rename = "type", deserialize_with = "index_text")]
    request_type: Option<String>,
    #[serde(default, deserialize_with = "index_text")]
    step: Option<String>,
    #[serde(default, deserialize_with = "index_text")]
    levtype: Option<String>,
    #[serde(default, deserialize_with = "index_text")]
    levelist: Option<String>,
    #[serde(default, rename = "_offset", deserialize_with = "index_integer")]
    offset: Option<u64>,
    #[serde(default, rename = "_length", deserialize_with = "index_integer")]
    length: Option<u64>,
}
struct IndexEntry {
    url: String,
    records: Arc<Vec<IndexRecord>>,
    bytes: usize,
}
fn retain_index(
    entries: &mut VecDeque<IndexEntry>,
    retained: &mut usize,
    entry: IndexEntry,
    limit: usize,
) {
    if entry.bytes > limit {
        return;
    }
    while *retained + entry.bytes > limit {
        let old = entries.pop_front().unwrap();
        *retained -= old.bytes;
    }
    *retained += entry.bytes;
    entries.push_back(entry);
}
static EC_HTTP_CLIENT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();

fn shared_http_client() -> Result<Client, String> {
    if let Some(client) = EC_HTTP_CLIENT.get() {
        return Ok(client.clone());
    }
    let client = crate::http_client::builder()
        .retry(reqwest::retry::never())
        .referer(false)
        .user_agent("firesky-rust/0.1")
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 || safe_url(attempt.url().as_str()).is_err() {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|_| "cannot initialize EC HTTP client")?;
    Ok(EC_HTTP_CLIENT.get_or_init(|| client).clone())
}

struct Transfer {
    cancel: Option<Arc<AtomicBool>>,
    client: Client,
    config: Config,
    indexes: VecDeque<IndexEntry>,
    retained_index_bytes: usize,
    index_requests: usize,
    range_requests: usize,
    bytes: u64,
    index_ms: f64,
    range_ms: f64,
    header_probe_ms: f64,
    copy_buffer: Vec<u8>,
}
type PartSelection = (Vec<(u64, u64)>, Vec<&'static str>);

impl Transfer {
    fn new(config: Config, cancel: Option<Arc<AtomicBool>>) -> Result<Self, String> {
        let client = shared_http_client()?;
        Ok(Self {
            cancel,
            client,
            config,
            indexes: VecDeque::new(),
            retained_index_bytes: 0,
            index_requests: 0,
            range_requests: 0,
            bytes: 0,
            index_ms: 0.0,
            range_ms: 0.0,
            header_probe_ms: 0.0,
            copy_buffer: Vec::new(),
        })
    }
    fn check_cancelled(&self) -> Result<(), String> {
        if self
            .cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            Err("desktop operation cancelled".into())
        } else {
            Ok(())
        }
    }
    fn sleep_cancellable(&self, seconds: f64) -> Result<(), String> {
        if seconds <= 0.0 {
            return self.check_cancelled();
        }
        let deadline = Instant::now() + std::time::Duration::from_secs_f64(seconds);
        loop {
            self.check_cancelled()?;
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Ok(());
            };
            if remaining.is_zero() {
                return Ok(());
            }
            std::thread::sleep(remaining.min(std::time::Duration::from_millis(100)));
        }
    }
    fn send(
        &self,
        method: reqwest::Method,
        url: &Url,
        range: Option<(u64, u64)>,
    ) -> Result<reqwest::blocking::Response, String> {
        let attempts = if range.is_some() {
            1
        } else {
            self.config.request_attempts
        };
        for attempt in 1..=attempts {
            self.check_cancelled()?;
            let mut request = self
                .client
                .request(method.clone(), url.clone())
                .header(header::ACCEPT_ENCODING, "identity")
                .timeout(std::time::Duration::from_secs_f64(
                    self.config.timeout_seconds,
                ));
            if let Some((start, len)) = range {
                request =
                    request.header(header::RANGE, format!("bytes={start}-{}", start + len - 1));
            }
            let result = request.send();
            let retryable = result.as_ref().map_or(true, |r| {
                r.status().is_server_error() || r.status().as_u16() == 429
            });
            if retryable && attempt < attempts {
                self.sleep_cancellable(self.config.retry_seconds)?;
                continue;
            }
            return result.map_err(|_| "EC HTTP request failed (URL redacted)".into());
        }
        unreachable!()
    }
    fn probe(&self, cycle: DateTime<Utc>, hour: i64) -> Result<bool, String> {
        let response = self.send(
            reqwest::Method::HEAD,
            &self.config.url(cycle, hour, "index")?,
            None,
        )?;
        match response.status().as_u16() {
            200..=299 => Ok(true),
            404 => Ok(false),
            n => Err(format!("EC index probe returned HTTP {n}")),
        }
    }
    fn index(&mut self, cycle: DateTime<Utc>, hour: i64) -> Result<Arc<Vec<IndexRecord>>, String> {
        let started = Instant::now();
        let result = self.index_inner(cycle, hour);
        self.index_ms += started.elapsed().as_secs_f64() * 1000.0;
        result
    }
    fn index_inner(
        &mut self,
        cycle: DateTime<Utc>,
        hour: i64,
    ) -> Result<Arc<Vec<IndexRecord>>, String> {
        let url = self.config.url(cycle, hour, "index")?;
        if let Some(position) = self.indexes.iter().position(|v| v.url == url.as_str()) {
            let entry = self.indexes.remove(position).unwrap();
            let result = Arc::clone(&entry.records);
            self.indexes.push_back(entry);
            return Ok(result);
        }
        // v1.9.7：跨会话 index 缓存——已发布周期的 index 内容不变，并发
        // 逐小时下载各自新建 Transfer 时避免重复拉取同一 index（v1.9.6
        // 的并行改造把每小时的 index 请求从 1 次放大到 N 次）。
        if let Some(records) = global_index_get(url.as_str()) {
            let bytes = index_entry_bytes(&records, url.as_str());
            retain_index(
                &mut self.indexes,
                &mut self.retained_index_bytes,
                IndexEntry {
                    url: url.to_string(),
                    records: Arc::clone(&records),
                    bytes,
                },
                MAX_RETAINED_INDEX,
            );
            return Ok(records);
        }
        let mut response = self.send(reqwest::Method::GET, &url, None)?;
        self.index_requests += 1;
        if !response.status().is_success() {
            return Err(format!(
                "EC index HTTP status {}",
                response.status().as_u16()
            ));
        }
        if response.content_length().is_some_and(|n| n > MAX_INDEX) {
            return Err("EC index exceeds 32 MiB".into());
        }
        let mut bytes = Vec::new();
        (&mut response)
            .take(MAX_INDEX + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "EC index read failed")?;
        if bytes.len() as u64 > MAX_INDEX {
            return Err("EC index exceeds 32 MiB".into());
        }
        let mut rows = Vec::new();
        for line in bytes
            .split(|b| *b == b'\n')
            .filter(|v| !v.iter().all(u8::is_ascii_whitespace))
        {
            if rows.len() >= MAX_RECORDS || line.len() > 64 * 1024 {
                return Err("EC index record limit exceeded".into());
            }
            if line.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
                return Err("EC index record must be an object".into());
            }
            let row: IndexRecord =
                serde_json::from_slice(line).map_err(|_| "invalid EC index JSON line")?;
            rows.push(row);
        }
        let bytes = std::mem::size_of::<IndexRecord>() * rows.capacity()
            + rows
                .iter()
                .flat_map(|row| {
                    [
                        &row.param,
                        &row.request_type,
                        &row.step,
                        &row.levtype,
                        &row.levelist,
                    ]
                })
                .filter_map(|v| v.as_ref())
                .map(String::capacity)
                .sum::<usize>()
            + url.as_str().len()
            + std::mem::size_of::<IndexEntry>();
        let records = Arc::new(rows);
        global_index_put(url.as_str(), &records);
        retain_index(
            &mut self.indexes,
            &mut self.retained_index_bytes,
            IndexEntry {
                url: url.to_string(),
                records: Arc::clone(&records),
                bytes,
            },
            MAX_RETAINED_INDEX,
        );
        Ok(records)
    }
    #[cfg(test)]
    fn select_part_ranges(
        rows: &[IndexRecord],
        hour: i64,
        kind: &str,
    ) -> Result<PartSelection, String> {
        Self::select_part_ranges_with_sounding(rows, hour, kind, false)
    }

    fn select_part_ranges_with_sounding(
        rows: &[IndexRecord],
        hour: i64,
        kind: &str,
        include_sounding: bool,
    ) -> Result<PartSelection, String> {
        let mut ranges = Vec::<(u64, u64)>::new();
        let mut has_tcc = false;
        let mut has_hcc = false;
        let mut has_mcc = false;
        let mut has_lcc = false;
        let mut has_sp = false;
        let mut has_10u = false;
        let mut has_10v = false;
        let hour_text = hour.to_string();
        for row in rows.iter() {
            if row.request_type.as_deref() != Some("fc") || row.step.as_deref() != Some(&hour_text)
            {
                continue;
            }
            let name = row.param.as_deref().unwrap_or("");
            let selected = match kind {
                "pl" => {
                    row.levtype.as_deref() == Some("pl")
                        && row
                            .levelist
                            .as_deref()
                            .and_then(|v| v.parse::<i32>().ok())
                            .is_some_and(|v| {
                                (ecmwf::LEVELS.contains(&v) && PRESSURE.contains(&name))
                                    || (include_sounding
                                        && ecmwf::SOUNDING_EXTRA_LEVELS.contains(&v)
                                        && ["gh", "r", "t", "u", "v"].contains(&name))
                            })
                }
                "cloud" => {
                    let matched =
                        row.levtype.as_deref() == Some("sfc") && CLOUD_PARAMS.contains(&name);
                    if matched {
                        match name {
                            "tcc" => has_tcc = true,
                            "hcc" => has_hcc = true,
                            "mcc" => has_mcc = true,
                            "lcc" => has_lcc = true,
                            _ => {}
                        }
                    }
                    matched
                }
                "surface" => {
                    let matched = row.levtype.as_deref() == Some("sfc")
                        && (["2t", "2d", "sp"].contains(&name)
                            || (include_sounding && ["10u", "10v"].contains(&name)));
                    if matched && name == "sp" {
                        has_sp = true;
                    }
                    has_10u |= matched && name == "10u";
                    has_10v |= matched && name == "10v";
                    matched
                }
                "terrain" => row.levtype.as_deref() == Some("sfc") && name == "z",
                _ => false,
            };
            if !selected {
                continue;
            }
            let start = row.offset.ok_or("invalid EC index offset")?;
            let length = row
                .length
                .filter(|n| *n >= 16 && *n <= MAX_FILE)
                .ok_or("invalid EC index length")?;
            if start.checked_add(length).is_none() {
                return Err("EC index range overflow".into());
            }
            ranges.push((start, length));
        }
        ranges.sort_unstable();
        if ranges.is_empty() || (kind == "cloud" && !has_tcc) {
            return Err("EC index has no matching required request fields".into());
        }
        let mut merged = Vec::<(u64, u64)>::new();
        for (start, len) in ranges {
            if let Some((a, n)) = merged.last_mut() {
                if start < *a + *n {
                    return Err("EC index contains overlapping selected ranges".into());
                }
                if start == *a + *n {
                    *n = n
                        .checked_add(len)
                        .filter(|n| *n <= MAX_FILE)
                        .ok_or("EC selected part exceeds 512 MiB")?;
                    continue;
                }
            }
            merged.push((start, len));
        }
        let mut selected_params = if kind == "cloud" {
            if has_hcc && has_mcc && has_lcc {
                CLOUD_PARAMS.to_vec()
            } else {
                LEGACY_CLOUD_PARAMS.to_vec()
            }
        } else if kind == "surface" {
            if has_sp {
                SURFACE.to_vec()
            } else {
                LEGACY_SURFACE.to_vec()
            }
        } else {
            Vec::new()
        };
        if has_10u {
            selected_params.push("10u");
        }
        if has_10v {
            selected_params.push("10v");
        }
        Ok((merged, selected_params))
    }

    fn merge_ranges(mut ranges: Vec<(u64, u64)>) -> Result<Vec<(u64, u64)>, String> {
        ranges.sort_unstable();
        let mut merged = Vec::<(u64, u64)>::new();
        for (start, len) in ranges {
            if let Some((a, n)) = merged.last_mut() {
                if start < *a + *n {
                    return Err("EC index contains overlapping selected ranges".into());
                }
                if start == *a + *n {
                    *n = n
                        .checked_add(len)
                        .filter(|n| *n <= MAX_FILE)
                        .ok_or("EC selected part exceeds 512 MiB")?;
                    continue;
                }
            }
            merged.push((start, len));
        }
        Ok(merged)
    }

    fn copy_merged_ranges(
        &mut self,
        url: &Url,
        merged: Vec<(u64, u64)>,
        out: &mut File,
    ) -> Result<(), String> {
        for (start, len) in merged {
            if out
                .stream_position()
                .map_err(|e| e.to_string())?
                .checked_add(len)
                .is_none_or(|n| n > MAX_FILE)
            {
                return Err("EC combined bundle exceeds 512 MiB".into());
            }
            self.copy_range(url, start, len, out)?;
        }
        Ok(())
    }

    fn part(
        &mut self,
        cycle: DateTime<Utc>,
        hour: i64,
        kind: &str,
        out: &mut File,
    ) -> Result<Vec<&'static str>, String> {
        let rows = self.index(cycle, hour)?;
        let (merged, cloud_params) = Self::select_part_ranges_with_sounding(
            &rows,
            hour,
            kind,
            crate::sounding::enabled(self.config.include_sounding_levels, true),
        )?;
        let url = self.config.url(cycle, hour, "grib2")?;
        self.copy_merged_ranges(&url, merged, out)?;
        Ok(cloud_params)
    }

    /// Download `pl`, `cloud`, and `surface` from the same forecast-hour GRIB2
    /// file in one coalesced set of byte ranges to cut HTTP Range round trips.
    fn hour_parts(
        &mut self,
        cycle: DateTime<Utc>,
        hour: i64,
        out: &mut File,
    ) -> Result<(Vec<&'static str>, Vec<&'static str>), String> {
        let rows = self.index(cycle, hour)?;
        let sounding = crate::sounding::enabled(self.config.include_sounding_levels, true);
        let (pl_ranges, _) = Self::select_part_ranges_with_sounding(&rows, hour, "pl", sounding)?;
        let (cloud_ranges, cloud_params) =
            Self::select_part_ranges_with_sounding(&rows, hour, "cloud", sounding)?;
        let (surface_ranges, surface_params) =
            Self::select_part_ranges_with_sounding(&rows, hour, "surface", sounding)?;
        let mut combined =
            Vec::with_capacity(pl_ranges.len() + cloud_ranges.len() + surface_ranges.len());
        combined.extend(pl_ranges);
        combined.extend(cloud_ranges);
        combined.extend(surface_ranges);
        let merged = Self::merge_ranges(combined)?;
        let url = self.config.url(cycle, hour, "grib2")?;
        self.copy_merged_ranges(&url, merged, out)?;
        Ok((cloud_params, surface_params))
    }
    fn copy_range(
        &mut self,
        url: &Url,
        start: u64,
        len: u64,
        out: &mut File,
    ) -> Result<(), String> {
        let started = Instant::now();
        let result = self.copy_range_inner(url, start, len, out);
        self.range_ms += started.elapsed().as_secs_f64() * 1000.0;
        result
    }
    fn copy_range_inner(
        &mut self,
        url: &Url,
        start: u64,
        len: u64,
        out: &mut File,
    ) -> Result<(), String> {
        let offset = out.stream_position().map_err(|e| e.to_string())?;
        if self.copy_buffer.len() < 1024 * 1024 {
            self.copy_buffer.resize(1024 * 1024, 0);
        }
        // Retry body failures from the same output offset, never append a partial range.
        for attempt in 1..=self.config.request_attempts {
            out.set_len(offset).map_err(|e| e.to_string())?;
            out.seek(SeekFrom::Start(offset))
                .map_err(|e| e.to_string())?;
            self.range_requests += 1;
            let result = (|| {
                let mut response = self.send(reqwest::Method::GET, url, Some((start, len)))?;
                if response.status().as_u16() != 206 {
                    return Err(format!(
                        "EC ranged download requires HTTP 206, got {}",
                        response.status().as_u16()
                    ));
                }
                let range = response
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .ok_or("EC ranged response has no Content-Range")?;
                let (interval, total) = range
                    .strip_prefix("bytes ")
                    .and_then(|v| v.split_once('/'))
                    .ok_or("invalid EC Content-Range")?;
                let (left, right) = interval.split_once('-').ok_or("invalid EC Content-Range")?;
                if left.parse::<u64>().ok() != Some(start)
                    || right.parse::<u64>().ok() != Some(start + len - 1)
                    || total.parse::<u64>().ok().is_none_or(|n| n < start + len)
                    || response.content_length().is_some_and(|n| n != len)
                    || response
                        .headers()
                        .get(header::CONTENT_ENCODING)
                        .is_some_and(|v| v != "identity")
                {
                    return Err("EC ranged response boundaries/encoding disagree with index".into());
                }
                let mut copied = 0;
                loop {
                    self.check_cancelled()?;
                    let count = response
                        .read(&mut self.copy_buffer)
                        .map_err(|_| "EC range response read failed")?;
                    if count == 0 {
                        break;
                    }
                    copied += count as u64;
                    if copied > len {
                        return Err("EC ranged response exceeds index length".into());
                    }
                    out.write_all(&self.copy_buffer[..count])
                        .map_err(|e| e.to_string())?;
                }
                if copied != len {
                    return Err("EC ranged response is truncated".into());
                }
                Ok(())
            })();
            if result.is_ok() {
                self.bytes += len;
                return Ok(());
            }
            if attempt == self.config.request_attempts {
                return result;
            }
            self.sleep_cancellable(self.config.retry_seconds)?;
        }
        unreachable!()
    }
}

fn download(
    transfer: &mut Transfer,
    codes: &EcCodes,
    cycle: DateTime<Utc>,
    hour: i64,
    allow: bool,
    refresh_legacy: bool,
) -> Result<Value, String> {
    download_with(
        transfer,
        cycle,
        hour,
        allow,
        refresh_legacy,
        |config, cycle, hour, target| cached(codes, config, cycle, hour, target),
        |transfer, cycle, hour, out_file, out_path| {
            let (cloud_params, surface_params) = transfer.hour_parts(cycle, hour, out_file)?;
            transfer.part(cycle, 0, "terrain", out_file)?;
            let started = Instant::now();
            let probe = ecmwf::probe_basic(codes, out_path, cycle, hour)?;
            transfer.header_probe_ms += started.elapsed().as_secs_f64() * 1000.0;
            Ok((cloud_params, surface_params, probe))
        },
    )
}

#[allow(clippy::type_complexity)]
fn download_with(
    transfer: &mut Transfer,
    cycle: DateTime<Utc>,
    hour: i64,
    allow: bool,
    refresh_legacy: bool,
    mut probe_cached: impl FnMut(&Config, DateTime<Utc>, i64, &Path) -> Result<(Value, bool), String>,
    mut fetch_remote: impl FnMut(
        &mut Transfer,
        DateTime<Utc>,
        i64,
        &mut File,
        &Path,
    ) -> Result<(Vec<&'static str>, Vec<&'static str>, Value), String>,
) -> Result<Value, String> {
    let target = path(&transfer.config.cache_dir, cycle, hour);
    fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
    let lock = target.with_file_name(format!(
        "{}.lock",
        target.file_name().unwrap().to_string_lossy()
    ));
    let _lock = Lock::acquire_checked(&lock, transfer.config.lock_timeout_seconds, || {
        transfer.check_cancelled()
    })
    .map_err(|e| e.replace("GFS", "EC"))?;
    let mut upgrading_legacy = false;
    let mut fallback_probe: Option<Value> = None;
    let cached_hit = if regular(&target)? {
        let started = Instant::now();
        match probe_cached(&transfer.config, cycle, hour, &target) {
            Ok((probe, has_layer_clouds)) => {
                transfer.header_probe_ms += started.elapsed().as_secs_f64() * 1000.0;
                let wants_sounding =
                    crate::sounding::enabled(transfer.config.include_sounding_levels, true);
                let sounding_attempted = fs::read(sidecar(&target))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                    .is_some_and(|v| v["sounding_requested"].as_bool() == Some(true));
                if !allow
                    || (!refresh_legacy || has_layer_clouds)
                        && (!wants_sounding || sounding_attempted)
                {
                    Some(probe)
                } else {
                    if !refresh_legacy || has_layer_clouds {
                        // Existing cache already satisfies cloud coverage; retain it as
                        // a fallback if a sounding-only upgrade fails offline.
                        fallback_probe = Some(probe);
                    }
                    upgrading_legacy = true;
                    None
                }
            }
            Err(_) if allow => {
                // Interrupted pair publication or a corrupt cache must be
                // replaceable; never let a stale target block a fresh download.
                transfer.header_probe_ms += started.elapsed().as_secs_f64() * 1000.0;
                upgrading_legacy = true;
                None
            }
            Err(error) => return Err(error),
        }
    } else {
        if !allow {
            return Err("EC public/basic raw bundle is missing; downloads disabled".into());
        }
        None
    };
    let (hit, probe) = if let Some(probe) = cached_hit {
        (true, probe)
    } else {
        // Check metadata destination before any network work or publication.
        regular(&sidecar(&target))?;
        let parent = target.parent().unwrap();
        let mut stage_upgrade =
            || -> Result<(tempfile::NamedTempFile, tempfile::NamedTempFile, Value), String> {
                let mut temporary = tempfile::Builder::new()
                    .prefix(".firesky-ec-bundle-")
                    .tempfile_in(parent)
                    .map_err(|e| e.to_string())?;
                let temp_path = temporary.path().to_path_buf();
                let (cloud_params, surface_params, probe) = fetch_remote(
                    transfer,
                    cycle,
                    hour,
                    temporary.as_file_mut(),
                    &temp_path,
                )?;
                temporary.as_file().sync_all().map_err(|e| e.to_string())?;
                let mut meta = tempfile::Builder::new()
                    .prefix(".firesky-ec-meta-")
                    .tempfile_in(parent)
                    .map_err(|e| e.to_string())?;
                let mut stored_metadata = metadata_with_params(
                    &transfer.config,
                    cycle,
                    hour,
                    &cloud_params,
                    &surface_params,
                );
                if crate::sounding::enabled(transfer.config.include_sounding_levels, true) {
                    stored_metadata["sounding_requested"] = json!(true);
                }
                serde_json::to_writer(&mut meta, &stored_metadata).map_err(|e| e.to_string())?;
                meta.as_file().sync_all().map_err(|e| e.to_string())?;
                Ok((temporary, meta, probe))
            };
        match stage_upgrade() {
            Ok((temporary, meta, probe)) => {
                if !upgrading_legacy && regular(&target)? {
                    return Err("EC cache target appeared during download".into());
                }
                let meta_path = sidecar(&target);
                regular(&meta_path)?;
                // Persist bundle first so a failed persist never strips an existing
                // valid bundle's metadata sidecar; tempfile::persist atomically replaces
                // existing destinations on both Unix and Windows.
                temporary
                    .persist(&target)
                    .map_err(|e| format!("ec: persist bundle: {}", e.error.to_string()))?;
                meta.persist(&meta_path)
                    .map_err(|e| format!("ec: persist meta: {}", e.error.to_string()))?;
                #[cfg(unix)]
                File::open(parent)
                    .and_then(|f| f.sync_all())
                    .map_err(|e| e.to_string())?;
                (false, probe)
            }
            Err(error) => {
                if !error.contains("cancelled") {
                    if let Some(probe) = fallback_probe {
                        (true, probe)
                    } else {
                        return Err(error);
                    }
                } else {
                    return Err(error);
                }
            }
        }
    };
    Ok(
        json!({"path":target,"cache_hit":hit,"probe":probe,"identity":source_identity(&target)?,
        "forecast_hour":hour,"valid_time_utc":time_contract::iso(cycle+Duration::hours(hour))}),
    )
}

pub fn source_bracket(
    cycle: DateTime<Utc>,
    target: DateTime<Utc>,
) -> Result<(i64, i64, f64), String> {
    let offset = (target - cycle)
        .num_microseconds()
        .ok_or("EC event span overflow")? as f64
        / 3_600_000_000.0;
    if offset < -1e-6 {
        return Err("EC cycle is later than an evaluation time".into());
    }
    let offset = offset.max(0.0);
    let (base, cadence) = if offset <= 144.0 {
        (0.0, 3.0)
    } else {
        (144.0, 6.0)
    };
    let low = (base + ((offset - base) / cadence).floor() * cadence).min(360.0) as i64;
    let high = (base + ((offset - base) / cadence).ceil() * cadence).min(360.0) as i64;
    Ok((
        low,
        high,
        if low == high {
            0.0
        } else {
            ((offset - low as f64) / (high - low) as f64).clamp(0.0, 1.0)
        },
    ))
}
fn hours(cycle: DateTime<Utc>, targets: &[DateTime<Utc>]) -> Result<Vec<i64>, String> {
    let mut hours = Vec::new();
    for target in targets {
        let (a, b, _) = source_bracket(cycle, *target)?;
        hours.extend([a, b]);
    }
    hours.sort_unstable();
    hours.dedup();
    Ok(hours)
}
pub fn execute(params: Params) -> Result<Value, String> {
    execute_cancellable(params, &AtomicBool::new(false))
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        Err("desktop operation cancelled".into())
    } else {
        Ok(())
    }
}

/// Cancellable variant for interactive desktop paths: the flag is checked
/// before every per-hour transfer so a cancelled prepare/sync round releases
/// the operation lock within one file download instead of the whole loop.
pub fn execute_cancellable(params: Params, cancel: &AtomicBool) -> Result<Value, String> {
    check_cancelled(cancel)?;
    params.config.validate()?;
    if !["plan", "probe", "resolve", "download"].contains(&params.operation.as_str())
        || !(1..=64).contains(&params.max_cycles)
        || params.evaluation_utcs.len() > 1024
    {
        return Err("invalid EC data operation/planning limits".into());
    }
    if params
        .forecast_hour
        .is_some_and(|h| !ecmwf::published_step(h))
        || params.forecast_hours.as_ref().is_some_and(|hours| {
            hours.len() > 1024 || hours.iter().any(|h| !ecmwf::published_step(*h))
        })
    {
        return Err("EC requires published forecast hours".into());
    }
    // Share the caller's flag with the transfer so range reads observe
    // cancellation mid-file, not only at hour boundaries.
    crate::cancel_scope::with_shared_cancel(cancel, |shared| {
        let mut transfer = Transfer::new(params.config.clone(), Some(shared))?;
        execute_with_transfer(params, &mut transfer)
    })
}

fn execute_with_transfer(params: Params, mut transfer: &mut Transfer) -> Result<Value, String> {
    let started = Instant::now();
    let targets = params
        .evaluation_utcs
        .iter()
        .map(|v| time_contract::parse_utc(v))
        .collect::<Result<Vec<_>, _>>()?;
    let explicit = params.cycle_utc.as_deref().map(parse_cycle).transpose()?;
    let cycle = if let Some(cycle) = explicit {
        cycle
    } else {
        if targets.is_empty() {
            return Err("automatic EC cycle selection requires event evaluation times".into());
        }
        let reference = time_contract::parse_utc(
            params
                .reference_utc
                .as_deref()
                .ok_or("EC reference_utc is required")?,
        )?;
        let now = params
            .now_utc
            .as_deref()
            .map(time_contract::parse_utc)
            .transpose()?
            .unwrap_or_else(|| DateTime::<Utc>::from(std::time::SystemTime::now()));
        let reference = reference
            .min(now)
            .checked_sub_signed(Duration::hours(7))
            .ok_or("EC cycle selection underflow")?;
        let mut candidate = reference
            .date_naive()
            .and_hms_opt(if reference.hour() < 12 { 0 } else { 12 }, 0, 0)
            .unwrap()
            .and_utc();
        time_contract::checked(candidate)?;
        let mut found = None;
        for _ in 0..params.max_cycles {
            let needed = hours(candidate, &targets)?;
            let mut missing = Vec::new();
            for hour in needed {
                if !params.use_cache_for_cycle
                    || !regular(&path(&transfer.config.cache_dir, candidate, hour))?
                {
                    missing.push(hour);
                }
            }
            let ready = match missing.last() {
                None => true,
                Some(&last_hour) => transfer.probe(candidate, last_hour)?,
            };
            if ready {
                found = Some(candidate);
                break;
            }
            candidate = candidate
                .checked_sub_signed(Duration::hours(12))
                .ok_or("EC cycle selection underflow")?;
            time_contract::checked(candidate)?;
        }
        found.ok_or("EC has no complete cycle for requested event brackets")?
    };
    let mut requested = params.forecast_hours.unwrap_or_default();
    if let Some(hour) = params.forecast_hour {
        requested.push(hour);
    }
    requested.extend(hours(cycle, &targets)?);
    if requested.is_empty()
        || requested.len() > 1024
        || requested.iter().any(|h| !ecmwf::published_step(*h))
    {
        return Err("EC requires 1..1024 published forecast hours".into());
    }
    requested.sort_unstable();
    requested.dedup();
    for hour in &requested {
        time_contract::checked(cycle + Duration::hours(*hour))?;
    }
    let mut files = Vec::new();
    if params.operation == "probe" {
        for hour in &requested {
            files.push(json!({"forecast_hour":hour,"available":transfer.probe(cycle,*hour)?}));
        }
    } else if ["resolve", "download"].contains(&params.operation.as_str()) {
        let codes = EcCodes::load()?;
        for hour in &requested {
            transfer.check_cancelled()?;
            files.push(download(
                &mut transfer,
                &codes,
                cycle,
                *hour,
                params.allow_download,
                params.operation == "download",
            )?);
        }
    } else {
        for hour in &requested {
            let target = path(&transfer.config.cache_dir, cycle, *hour);
            files.push(json!({"forecast_hour":hour,"path":target,"present_nonempty":regular(&target)?,
                "cache_contract_validated":false,"index_url":transfer.config.url(cycle,*hour,"index")?.to_string(),
                "data_url":transfer.config.url(cycle,*hour,"grib2")?.to_string(),
                "surface_index_url":transfer.config.url(cycle,*hour,"index")?.to_string(),
                "terrain_index_url":transfer.config.url(cycle,0,"index")?.to_string()}));
        }
    }
    let brackets = targets
        .iter()
        .map(|target| -> Result<Value, String> {
            let (a, b, w) = source_bracket(cycle, *target)?;
            Ok(
                json!({"evaluation_utc":time_contract::iso(*target),"lower":a,"upper":b,"weight":w,
            "within_public_horizon":*target>=cycle&&*target<=cycle+Duration::hours(360)}),
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(
        json!({"contract":"rust-ecmwf-data-v1","cycle_utc":time_contract::iso(cycle),
        "forecast_hours":requested,"brackets":brackets,"files":files,
        "index_requests":transfer.index_requests,"range_requests":transfer.range_requests,
        "downloaded_bytes":transfer.bytes,"elapsed_ms":started.elapsed().as_secs_f64()*1000.0,
        "timings_ms":{"index":transfer.index_ms,"range":transfer.range_ms,"header_probe":transfer.header_probe_ms},
        "index_cache":{"entries":transfer.indexes.len(),"retained_bytes_estimate":transfer.retained_index_bytes,
            "limit_bytes":MAX_RETAINED_INDEX},
        "public_forecast_complete":false,"full_catalog_download_supported":false}),
    )
}

/// Explicit snapshot identities do not inspect raw files or load ecCodes.
/// Automatic cycles retain the normal publication/cache selection policy.
pub(crate) fn snapshot_cycle(
    config: &Config,
    explicit: Option<&str>,
    anchor: DateTime<Utc>,
    now: Option<&str>,
    targets: &[DateTime<Utc>],
) -> Result<DateTime<Utc>, String> {
    config.validate()?;
    if let Some(value) = explicit {
        let cycle = parse_cycle(value)?;
        hours(cycle, targets)?;
        return Ok(cycle);
    }
    let plan = execute(Params {
        operation: "plan".into(),
        config: config.clone(),
        cycle_utc: None,
        forecast_hour: None,
        forecast_hours: None,
        reference_utc: Some(time_contract::iso(anchor)),
        now_utc: now.map(str::to_owned),
        evaluation_utcs: targets.iter().copied().map(time_contract::iso).collect(),
        max_cycles: 8,
        allow_download: false,
        use_cache_for_cycle: true,
    })?;
    time_contract::parse_utc(
        plan["cycle_utc"]
            .as_str()
            .ok_or("missing EC snapshot cycle")?,
    )
}

pub(crate) fn cycle_cached(
    config: &Config,
    cycle: DateTime<Utc>,
    targets: &[DateTime<Utc>],
) -> bool {
    let Ok(needed) = hours(cycle, targets) else {
        return false;
    };
    !needed.is_empty()
        && needed.into_iter().all(|hour| {
            let target = path(&config.cache_dir, cycle, hour);
            regular(&target).unwrap_or(false)
                && cached_layer_clouds(config, cycle, hour, &target).is_ok()
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_execution_stops_before_any_transfer() {
        let cancel = AtomicBool::new(true);
        let error = execute_cancellable(
            Params {
                operation: "download".into(),
                config: Config::default(),
                cycle_utc: Some("2026-11-13T00:00:00Z".into()),
                forecast_hour: None,
                forecast_hours: Some(vec![24]),
                reference_utc: None,
                now_utc: None,
                evaluation_utcs: Vec::new(),
                max_cycles: 8,
                allow_download: true,
                use_cache_for_cycle: true,
            },
            &cancel,
        )
        .unwrap_err();
        assert!(error.contains("cancelled"), "{error}");
    }

    #[test]
    fn retained_index_is_bounded_and_oversized_entries_do_not_evict() {
        let mut entries = VecDeque::new();
        let mut bytes = 0;
        let entry = |url: &str, bytes| IndexEntry {
            url: url.into(),
            records: Arc::new(Vec::new()),
            bytes,
        };
        retain_index(&mut entries, &mut bytes, entry("a", 6), 10);
        retain_index(&mut entries, &mut bytes, entry("too-large", 11), 10);
        assert_eq!(bytes, 6);
        retain_index(&mut entries, &mut bytes, entry("b", 5), 10);
        assert_eq!(bytes, 5);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].url, "b");
    }

    #[test]
    fn cached_metadata_matches_across_ec_open_data_mirrors() {
        let cycle = parse_cycle("2026-11-13T00:00:00Z").unwrap();
        let aws = Config {
            source: "aws".into(),
            ..Default::default()
        };
        let ecmwf = Config {
            source: "ecmwf".into(),
            ..Default::default()
        };
        let google = Config {
            source: "google".into(),
            ..Default::default()
        };
        let stored = metadata(&aws, cycle, 24);
        assert!(metadata_matches(&stored, &aws, cycle, 24));
        assert!(metadata_matches(&stored, &ecmwf, cycle, 24));
        assert!(metadata_matches(&stored, &google, cycle, 24));
        assert!(!metadata_matches(&stored, &ecmwf, cycle, 27));

        let mut bogus = stored.clone();
        bogus["source"] = json!("noaa");
        assert!(!metadata_matches(&bogus, &ecmwf, cycle, 24));
    }

    #[test]
    fn cached_metadata_accepts_legacy_tcc_only_and_flags_upgrade() {
        let cycle = parse_cycle("2026-12-01T12:00:00Z").unwrap();
        let ecmwf = Config {
            source: "ecmwf".into(),
            ..Default::default()
        };
        let upgraded = metadata(&ecmwf, cycle, 9);
        let legacy = metadata_with_cloud_params(&ecmwf, cycle, 9, &LEGACY_CLOUD_PARAMS);
        assert!(metadata_matches(&upgraded, &ecmwf, cycle, 9));
        assert!(metadata_matches(&legacy, &ecmwf, cycle, 9));
        assert!(metadata_has_layer_clouds(&upgraded));
        assert!(!metadata_has_layer_clouds(&legacy));
        let old_surface = metadata_with_params(&ecmwf, cycle, 9, &CLOUD_PARAMS, &LEGACY_SURFACE);
        assert!(metadata_matches(&old_surface, &ecmwf, cycle, 9));
    }

    #[test]
    fn sounding_index_additions_are_optional_and_legacy_metadata_still_matches() {
        let make = |param: &str, level: &str, kind: &str, offset: u64| {
            serde_json::from_value::<IndexRecord>(json!({
            "param":param,"levelist":level,"levtype":kind,"type":"fc","step":"9","_offset":offset,"_length":20
        })).unwrap()
        };
        let rows = vec![
            make("t", "500", "pl", 0),
            make("t", "100", "pl", 20),
            make("w", "100", "pl", 40),
            make("u", "150", "pl", 60),
            make("2t", "", "sfc", 80),
            make("2d", "", "sfc", 100),
            make("10u", "", "sfc", 120),
            make("10v", "", "sfc", 140),
        ];
        let (old, _) = Transfer::select_part_ranges_with_sounding(&rows, 9, "pl", false).unwrap();
        let (enhanced, _) =
            Transfer::select_part_ranges_with_sounding(&rows, 9, "pl", true).unwrap();
        assert_eq!(old, vec![(0, 20)]);
        assert_eq!(enhanced, vec![(0, 40), (60, 20)]);
        let (_, surface) =
            Transfer::select_part_ranges_with_sounding(&rows, 9, "surface", true).unwrap();
        assert_eq!(surface, vec!["z", "2t", "2d", "10u", "10v"]);
        let config = Config::default();
        let cycle = parse_cycle("2026-12-01T12:00:00Z").unwrap();
        let mut meta = metadata_with_params(&config, cycle, 9, &CLOUD_PARAMS, &surface);
        meta["sounding_requested"] = json!(true);
        assert!(metadata_matches(&meta, &config, cycle, 9));
    }

    #[test]
    fn cycle_cached_requires_a_matching_metadata_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            cache_dir: dir.path().to_owned(),
            ..Default::default()
        };
        let cycle = parse_cycle("2026-12-05T00:00:00Z").unwrap();
        let target_hour = 6;
        let target = path(&config.cache_dir, cycle, target_hour);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"cached bundle").unwrap();
        let targets = [cycle + Duration::hours(target_hour)];

        assert!(!cycle_cached(&config, cycle, &targets));

        fs::write(
            sidecar(&target),
            serde_json::to_vec(&metadata(&config, cycle, target_hour)).unwrap(),
        )
        .unwrap();
        assert!(cycle_cached(&config, cycle, &targets));

        fs::write(sidecar(&target), b"{}").unwrap();
        assert!(!cycle_cached(&config, cycle, &targets));
    }

    #[test]
    fn select_part_ranges_picks_layer_clouds_when_present_and_falls_back_to_tcc() {
        let row = |param: &str, levtype: &str, offset: u64, length: u64| IndexRecord {
            param: Some(param.into()),
            request_type: Some("fc".into()),
            step: Some("9".into()),
            levtype: Some(levtype.into()),
            levelist: None,
            offset: Some(offset),
            length: Some(length),
        };
        let full_rows = vec![
            row("tcc", "sfc", 100, 50),
            row("hcc", "sfc", 150, 50),
            row("mcc", "sfc", 200, 50),
            row("lcc", "sfc", 250, 50),
        ];
        let (ranges, params) = Transfer::select_part_ranges(&full_rows, 9, "cloud").unwrap();
        assert_eq!(ranges, vec![(100, 200)]);
        assert_eq!(params, CLOUD_PARAMS.to_vec());

        let legacy_rows = vec![row("tcc", "sfc", 100, 50)];
        let (ranges, params) = Transfer::select_part_ranges(&legacy_rows, 9, "cloud").unwrap();
        assert_eq!(ranges, vec![(100, 50)]);
        assert_eq!(params, LEGACY_CLOUD_PARAMS.to_vec());

        let missing_tcc = vec![row("lcc", "sfc", 100, 50)];
        assert!(Transfer::select_part_ranges(&missing_tcc, 9, "cloud").is_err());

        let surface = vec![
            row("2t", "sfc", 100, 50),
            row("2d", "sfc", 150, 50),
            row("z", "sfc", 300, 50),
        ];
        assert_eq!(
            Transfer::select_part_ranges(&surface, 9, "surface")
                .unwrap()
                .0,
            vec![(100, 100)]
        );
        assert!(Transfer::select_part_ranges(&surface, 0, "surface").is_err());
        let mut terrain = row("z", "sfc", 300, 50);
        terrain.step = Some("0".into());
        assert_eq!(
            Transfer::select_part_ranges(&[terrain], 0, "terrain")
                .unwrap()
                .0,
            vec![(300, 50)]
        );
    }

    #[test]
    fn surface_pressure_is_selected_when_available_and_remains_optional() {
        let row = |param: &str, offset: u64| IndexRecord {
            param: Some(param.into()),
            request_type: Some("fc".into()),
            step: Some("9".into()),
            levtype: Some("sfc".into()),
            levelist: None,
            offset: Some(offset),
            length: Some(32),
        };
        let with_sp = [row("2t", 100), row("2d", 132), row("sp", 164)];
        assert_eq!(
            Transfer::select_part_ranges(&with_sp, 9, "surface")
                .unwrap()
                .0,
            vec![(100, 96)]
        );
        let without_sp = [row("2t", 100), row("2d", 132)];
        assert_eq!(
            Transfer::select_part_ranges(&without_sp, 9, "surface")
                .unwrap()
                .0,
            vec![(100, 64)]
        );
    }

    #[test]
    fn retry_sleep_aborts_promptly_when_cancelled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let transfer = Transfer::new(Config::default(), Some(cancel.clone())).unwrap();
        let trigger = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(80));
            trigger.store(true, Ordering::Release);
        });
        let started = Instant::now();
        let err = transfer.sleep_cancellable(10.0).unwrap_err();
        assert!(err.contains("cancelled"), "{err}");
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn sounding_upgrade_falls_back_to_existing_ec_bundle_unless_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            cache_dir: dir.path().to_owned(),
            include_sounding_levels: Some(true),
            ..Default::default()
        };
        let cycle = parse_cycle("2026-12-05T00:00:00Z").unwrap();
        let hour = 9;
        let target = path(&config.cache_dir, cycle, hour);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"cached-ec-bundle").unwrap();
        let legacy_meta = metadata_with_params(&config, cycle, hour, &CLOUD_PARAMS, &LEGACY_SURFACE);
        let legacy_meta_bytes = serde_json::to_vec(&legacy_meta).unwrap();
        fs::write(sidecar(&target), &legacy_meta_bytes).unwrap();
        let expected_probe = json!({"tcc": true, "layer_clouds": true});

        let mut transfer = Transfer::new(config.clone(), None).unwrap();
        let fallback = download_with(
            &mut transfer,
            cycle,
            hour,
            true,
            true,
            |_cfg, _cycle, _hour, _path| Ok((expected_probe.clone(), true)),
            |_transfer, _cycle, _hour, _file, _path| Err("upstream 503".into()),
        )
        .unwrap();
        assert_eq!(fallback["cache_hit"], true);
        assert_eq!(fallback["probe"], expected_probe);
        assert_eq!(fs::read(&target).unwrap(), b"cached-ec-bundle");
        assert_eq!(fs::read(sidecar(&target)).unwrap(), legacy_meta_bytes);

        let mut transfer_cancel = Transfer::new(config.clone(), None).unwrap();
        let cancel_err = download_with(
            &mut transfer_cancel,
            cycle,
            hour,
            true,
            true,
            |_cfg, _cycle, _hour, _path| Ok((expected_probe.clone(), true)),
            |_transfer, _cycle, _hour, _file, _path| Err("desktop operation cancelled".into()),
        )
        .unwrap_err();
        assert!(cancel_err.contains("cancelled"));

        // Layer-cloud-missing legacy bundles do NOT fall back when refresh_legacy is true.
        let mut transfer_layer = Transfer::new(config, None).unwrap();
        let layer_err = download_with(
            &mut transfer_layer,
            cycle,
            hour,
            true,
            true,
            |_cfg, _cycle, _hour, _path| Ok((expected_probe.clone(), false)),
            |_transfer, _cycle, _hour, _file, _path| Err("upstream 503".into()),
        )
        .unwrap_err();
        assert_eq!(layer_err, "upstream 503");
    }
}
