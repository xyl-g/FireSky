//! Bounded, identity-checked HTTPS range access to NASA's NetCDF4 archive.
use crate::geos_fp::{CycleAxes, DodsGrid, SubsetSpec, TimeAxis, COL_2D_AOD, COL_3D_EXT};
use chrono::{DateTime, NaiveDateTime, Utc};
use hdf5_pure::{FormatError, Source};
use reqwest::blocking::Client;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

pub(crate) const BASE: &str = "https://portal.nccs.nasa.gov/datashare/gmao/geos-fp/forecast";
const PAGE: u64 = 256 * 1024;
const MAX_TRANSFER: u64 = 512 * 1024 * 1024;
const MAX_RANGE_CACHE: u64 = 1024 * 1024 * 1024;
const RANGE_SWEEP_INTERVAL_BYTES: u64 = 32 * 1024 * 1024;
static RANGE_CACHE_WRITTEN_SINCE_SWEEP: AtomicU64 = AtomicU64::new(u64::MAX);

pub(crate) fn is_archive(base: &str) -> bool {
    base.trim_end_matches('/').ends_with("/forecast")
}

pub(crate) fn directory(base: &str, cycle: DateTime<Utc>) -> String {
    format!(
        "{}/{}/",
        base.trim_end_matches('/'),
        cycle.format("Y%Y/M%m/D%d/H%H")
    )
}

pub(crate) fn file_url(
    base: &str,
    collection: &str,
    cycle: DateTime<Utc>,
    target: DateTime<Utc>,
) -> String {
    format!(
        "{}GEOS.fp.fcst.{collection}.{}%2B{}.V01.nc4",
        directory(base, cycle),
        cycle.format("%Y%m%d_%H"),
        target.format("%Y%m%d_%H%M")
    )
}

pub(crate) fn parse_axes(text: &str, cycle: DateTime<Utc>) -> Result<Option<CycleAxes>, String> {
    let mut axes = Vec::new();
    for (collection, step) in [(COL_2D_AOD, 60), (COL_3D_EXT, 180)] {
        let expression = format!(
            r#"href="GEOS\.fp\.fcst\.{}\.{}(?:%2[Bb]|\+)(\d{{8}}_\d{{4}})\.V01\.nc4""#,
            regex::escape(collection),
            cycle.format("%Y%m%d_%H")
        );
        let regex = regex::Regex::new(&expression).map_err(|e| e.to_string())?;
        let times: std::collections::BTreeSet<_> = regex
            .captures_iter(text)
            .filter_map(|c| NaiveDateTime::parse_from_str(&c[1], "%Y%m%d_%H%M").ok())
            .map(|t| t.and_utc())
            .collect();
        let Some(&start) = times.first() else {
            return Ok(None);
        };
        // Do not advertise a half-published or gapped forecast as complete.
        let size = times
            .iter()
            .enumerate()
            .take_while(|(i, t)| **t == start + chrono::Duration::minutes(*i as i64 * step))
            .count();
        axes.push(TimeAxis {
            start,
            step_minutes: step,
            size,
        });
    }
    Ok(Some(CycleAxes {
        cycle,
        aod_time: axes.remove(0),
        ext_time: axes.remove(0),
        source_base: BASE.to_owned(),
    }))
}

fn string_attr(
    attrs: &std::collections::HashMap<String, hdf5_pure::AttrValue>,
    key: &str,
) -> Result<String, String> {
    use hdf5_pure::AttrValue;
    match attrs.get(key) {
        Some(AttrValue::String(s) | AttrValue::AsciiString(s)) => Ok(s.clone()),
        Some(AttrValue::StringSized { value, .. } | AttrValue::AsciiStringSized { value, .. }) => {
            Ok(value.clone())
        }
        _ => Err(format!("GEOS-FP missing string attribute {key}")),
    }
}

fn validate_packing(
    attrs: &std::collections::HashMap<String, hdf5_pure::AttrValue>,
) -> Result<(), String> {
    use hdf5_pure::AttrValue;
    for (key, expected) in [("scale_factor", 1.0), ("add_offset", 0.0)] {
        let value = match attrs.get(key) {
            None => expected,
            Some(AttrValue::F32(v)) => *v as f64,
            Some(AttrValue::F64(v)) => *v,
            Some(AttrValue::F32Array(v)) if v.len() == 1 => v[0] as f64,
            Some(AttrValue::F64Array(v)) if v.len() == 1 => v[0],
            _ => return Err(format!("invalid GEOS-FP {key}")),
        };
        if value != expected {
            return Err(format!("unsupported GEOS-FP packed data: {key}={value}"));
        }
    }
    Ok(())
}

fn validate_time(file: &hdf5_pure::File, target: DateTime<Utc>) -> Result<(), String> {
    let ds = file.dataset("time").map_err(|e| e.to_string())?;
    let attrs = ds.attrs().map_err(|e| e.to_string())?;
    let units = string_attr(&attrs, "units")?;
    validate_packing(&attrs)?;
    let start = units
        .strip_prefix("minutes since ")
        .ok_or("unsupported GEOS-FP archive time units")?;
    let start = NaiveDateTime::parse_from_str(start, "%Y-%m-%d %H:%M:%S")
        .map_err(|e| e.to_string())?
        .and_utc();
    let values = ds.read_f64().map_err(|e| e.to_string())?;
    if values.len() != 1
        || !values[0].is_finite()
        || values[0] != values[0].trunc()
        || values[0].abs() > 20000.0
        || start + chrono::Duration::minutes(values[0] as i64) != target
    {
        return Err("GEOS-FP archive valid time differs from requested time".into());
    }
    Ok(())
}

pub(crate) fn grids(
    client: &Client,
    base: &str,
    cycle: DateTime<Utc>,
    target: DateTime<Utc>,
    subset: &SubsetSpec,
    cache_root: &Path,
    cancel: &AtomicBool,
    on_bytes: &(impl Fn(usize) -> Result<(), String> + Sync),
) -> Result<
    (
        DodsGrid,
        Option<DodsGrid>,
        Vec<DodsGrid>,
        Option<Vec<DodsGrid>>,
    ),
    String,
> {
    let read = |collection: &str, names: &[&str], profile: bool| {
        with_file_cache(
            client,
            &file_url(base, collection, cycle, target),
            Some(cache_root),
            cancel,
            on_bytes,
            |file| {
                validate_time(&file, target)?;
                let lat = file
                    .dataset("lat")
                    .and_then(|d| d.read_f64())
                    .map_err(|e| e.to_string())?;
                let lon = file
                    .dataset("lon")
                    .and_then(|d| d.read_f64())
                    .map_err(|e| e.to_string())?;
                if lat.len() != 721
                    || lon.len() != 1152
                    || lat
                        .iter()
                        .enumerate()
                        .any(|(i, v)| (*v - (-90.0 + i as f64 * 0.25)).abs() > 1e-5)
                    || lon
                        .iter()
                        .enumerate()
                        .any(|(i, v)| (*v - (-180.0 + i as f64 * 0.3125)).abs() > 1e-5)
                {
                    return Err("unexpected GEOS-FP archive spatial axes".into());
                }
                let lev = if profile {
                    let ds = file.dataset("lev").map_err(|e| e.to_string())?;
                    let attrs = ds.attrs().map_err(|e| e.to_string())?;
                    if string_attr(&attrs, "units")? != "hPa" {
                        return Err("GEOS-FP archive pressure axis must use hPa".into());
                    }
                    ds.read_f64().map_err(|e| e.to_string())?
                } else {
                    Vec::new()
                };
                let levels = if profile {
                    crate::native::cams::LEVELS
                        .iter()
                        .map(|p| {
                            lev.iter()
                                .position(|v| (*v - *p as f64).abs() < 1e-3)
                                .ok_or_else(|| {
                                    format!("GEOS-FP archive missing pressure level {p}")
                                })
                        })
                        .collect::<Result<Vec<_>, _>>()?
                } else {
                    vec![0]
                };
                let mut main = Vec::new();
                let mut seam = Vec::new();
                for name in names {
                    let ds = file
                        .dataset(name)
                        .map_err(|e| format!("GEOS-FP {name}: {e}"))?;
                    let shape = ds.shape().map_err(|e| e.to_string())?;
                    let expected = if profile {
                        vec![1, lev.len() as u64, 721, 1152]
                    } else {
                        vec![1, 721, 1152]
                    };
                    if shape != expected {
                        return Err(format!(
                            "GEOS-FP {name} has unexpected dimensions {shape:?}"
                        ));
                    }
                    let attrs = ds.attrs().map_err(|e| e.to_string())?;
                    validate_packing(&attrs)?;
                    let units = string_attr(&attrs, "units")?;
                    if (!profile && units != "1")
                        || (profile && !["m-1", "m^-1", "1/m"].contains(&units.as_str()))
                    {
                        return Err(format!("GEOS-FP {name} unsupported units {units}"));
                    }
                    let read_part = |west: usize, east: usize| -> Result<DodsGrid, String> {
                        let rows = subset.lat_end - subset.lat_start + 1;
                        let cols = east - west + 1;
                        let out_rows = rows.div_ceil(subset.stride);
                        let out_cols = cols.div_ceil(subset.stride);
                        let mut values = Vec::with_capacity(levels.len() * out_rows * out_cols);
                        for &level in &levels {
                            let (start, count) = if profile {
                                (
                                    vec![0, level as u64, subset.lat_start as u64, west as u64],
                                    vec![1, 1, rows as u64, cols as u64],
                                )
                            } else {
                                (
                                    vec![0, subset.lat_start as u64, west as u64],
                                    vec![1, rows as u64, cols as u64],
                                )
                            };
                            let dense = ds
                                .read_f32_region(&start, &count)
                                .map_err(|e| format!("GEOS-FP {name} region: {e}"))?;
                            for y in (0..rows).step_by(subset.stride) {
                                for x in (0..cols).step_by(subset.stride) {
                                    values.push(dense[y * cols + x]);
                                }
                            }
                        }
                        let mut maps = vec![vec![0.0]];
                        if profile {
                            maps.push(
                                crate::native::cams::LEVELS
                                    .iter()
                                    .map(|v| *v as f64)
                                    .collect(),
                            );
                        }
                        maps.push(
                            (subset.lat_start..=subset.lat_end)
                                .step_by(subset.stride)
                                .map(|i| lat[i])
                                .collect(),
                        );
                        maps.push(
                            (west..=east)
                                .step_by(subset.stride)
                                .map(|i| lon[i])
                                .collect(),
                        );
                        Ok(DodsGrid { values, maps })
                    };
                    main.push(read_part(subset.lon_start, subset.lon_end)?);
                    if subset.seam {
                        seam.push(read_part(0, 0)?);
                    }
                }
                Ok((main, if subset.seam { Some(seam) } else { None }))
            },
        )
    };
    // Fetch independent 2D AOD and 3D EXT NetCDF4 files concurrently.
    let (aod_res, ext_res) = std::thread::scope(|scope| {
        let aod_handle = scope.spawn(|| read(COL_2D_AOD, &["TOTEXTTAU"], false));
        let ext_res = read(
            COL_3D_EXT,
            &[
                "DUEXT", "SSEXT", "SUEXT", "OCEXT", "BCEXT", "BREXT", "NIEXT",
            ],
            true,
        );
        let aod_res = aod_handle
            .join()
            .unwrap_or_else(|_| Err("GEOS-FP 2D AOD reader panicked".into()));
        (aod_res, ext_res)
    });
    let (mut aod, seam) = aod_res?;
    let (ext, ext_seam) = ext_res?;
    Ok((aod.remove(0), seam.map(|mut s| s.remove(0)), ext, ext_seam))
}

pub(crate) fn probe(
    client: &Client,
    base: &str,
    cycle: DateTime<Utc>,
    target: DateTime<Utc>,
    cancel: &AtomicBool,
    on_bytes: &impl Fn(usize) -> Result<(), String>,
) -> Result<(), String> {
    for (collection, names, profile) in [
        (COL_2D_AOD, vec!["TOTEXTTAU"], false),
        (COL_3D_EXT, vec!["DUEXT", "SUEXT"], true),
    ] {
        with_file(
            client,
            &file_url(base, collection, cycle, target),
            cancel,
            on_bytes,
            |file| {
                validate_time(&file, target)?;
                for name in names {
                    let ds = file.dataset(name).map_err(|e| e.to_string())?;
                    let (start, count) = if profile {
                        (vec![0, 0, 480, 960], vec![1, 1, 2, 2])
                    } else {
                        (vec![0, 480, 960], vec![1, 2, 2])
                    };
                    let values = ds
                        .read_f32_region(&start, &count)
                        .map_err(|e| e.to_string())?;
                    if values.len() != 4
                        || values
                            .iter()
                            .any(|v| !v.is_finite() || *v < 0.0 || *v >= 1e14)
                    {
                        return Err(format!("invalid GEOS-FP HTTPS {name} probe sample"));
                    }
                }
                Ok(())
            },
        )?;
    }
    Ok(())
}

#[derive(Default)]
struct Transfer {
    cancel: AtomicBool,
    bytes: AtomicU64,
}

#[derive(Default)]
struct PageCache {
    map: BTreeMap<u64, Vec<u8>>,
    order: VecDeque<u64>,
}

impl PageCache {
    fn insert(&mut self, offset: u64, page: Vec<u8>) {
        if self.map.contains_key(&offset) {
            self.map.insert(offset, page);
            return;
        }
        // Evict oldest non-header page (keep first 2 pages pinned for HDF5 superblock/B-tree).
        while self.map.len() >= 128 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if oldest < 2 * PAGE && self.map.len() > 2 {
                self.order.push_back(oldest);
                continue;
            }
            self.map.remove(&oldest);
        }
        self.map.insert(offset, page);
        self.order.push_back(offset);
    }
}

struct Remote {
    client: Client,
    url: String,
    len: u64,
    etag: String,
    pages: Mutex<PageCache>,
    state: Arc<Transfer>,
    cache: Option<(PathBuf, String)>,
}

impl Remote {
    fn open(client: &Client, url: &str, state: Arc<Transfer>) -> Result<Self, String> {
        let mut last_error = String::new();
        for _ in 0..3 {
            if state.cancel.load(Ordering::Acquire) {
                return Err("desktop operation cancelled".into());
            }
            match Self::open_once(client, url, state.clone()) {
                Ok(remote) => return Ok(remote),
                Err(error) => last_error = error,
            }
        }
        Err(last_error)
    }

    fn open_once(client: &Client, url: &str, state: Arc<Transfer>) -> Result<Self, String> {
        let response = client
            .get(url)
            .header("Range", "bytes=0-0")
            .header("Accept-Encoding", "identity")
            .send()
            .map_err(|e| format!("GEOS-FP HTTPS connection failed: {e:?}"))?;
        if response.status().as_u16() != 206 {
            return Err(format!(
                "GEOS-FP archive requires HTTP 206, got {}: {url}",
                response.status()
            ));
        }
        let range = response
            .headers()
            .get("Content-Range")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let len = range
            .strip_prefix("bytes 0-0/")
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&n| n > 8 && n <= 8 * 1024 * 1024 * 1024)
            .ok_or("invalid GEOS-FP Content-Range")?;
        let etag = response
            .headers()
            .get("ETag")
            .and_then(|v| v.to_str().ok())
            .filter(|v| !v.starts_with("W/"))
            .ok_or("GEOS-FP archive missing strong ETag")?
            .to_owned();
        let body = response
            .take(2)
            .bytes()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        if body.len() != 1 {
            return Err("truncated GEOS-FP range probe".into());
        }
        state.bytes.fetch_add(1, Ordering::Relaxed);
        Ok(Self {
            client: client.clone(),
            url: url.into(),
            len,
            etag,
            pages: Mutex::new(PageCache::default()),
            state,
            cache: None,
        })
    }

    fn range(&self, start: u64, end: u64) -> Result<Vec<u8>, String> {
        if self.state.cancel.load(Ordering::Acquire) {
            return Err("desktop operation cancelled".into());
        }
        if let Some(bytes) = self.cached_range(start, end) {
            return Ok(bytes);
        }
        let expected = format!("bytes {start}-{end}/{}", self.len);
        let mut last = String::new();
        for _ in 0..3 {
            if self.state.cancel.load(Ordering::Acquire) {
                return Err("desktop operation cancelled".into());
            }
            if self
                .state
                .bytes
                .load(Ordering::Relaxed)
                .saturating_add(end - start + 1)
                > MAX_TRANSFER
            {
                return Err("GEOS-FP regional transfer exceeds 512 MiB limit".into());
            }
            let result = (|| {
                let mut response = self
                    .client
                    .get(&self.url)
                    .header("Range", format!("bytes={start}-{end}"))
                    .header("If-Match", &self.etag)
                    .header("Accept-Encoding", "identity")
                    .send()
                    .map_err(|e| format!("GEOS-FP HTTPS range failed: {e:?}"))?;
                if response.status().as_u16() != 206
                    || response
                        .headers()
                        .get("Content-Range")
                        .and_then(|v| v.to_str().ok())
                        != Some(expected.as_str())
                    || response.headers().get("ETag").and_then(|v| v.to_str().ok())
                        != Some(self.etag.as_str())
                {
                    return Err("GEOS-FP range response or file identity changed".to_owned());
                }
                let size = (end - start + 1) as usize;
                let mut bytes = Vec::with_capacity(size);
                let mut buf = [0u8; 32 * 1024];
                loop {
                    if self.state.cancel.load(Ordering::Acquire) {
                        return Err("desktop operation cancelled".into());
                    }
                    let n = response.read(&mut buf).map_err(|e| e.to_string())?;
                    if n == 0 {
                        break;
                    }
                    self.state.bytes.fetch_add(n as u64, Ordering::Relaxed);
                    if bytes.len() + n > size {
                        return Err("oversized GEOS-FP range body".into());
                    }
                    bytes.extend_from_slice(&buf[..n]);
                }
                if bytes.len() != size {
                    return Err("truncated GEOS-FP range body".into());
                }
                Ok(bytes)
            })();
            match result {
                Ok(bytes) => {
                    // Caching is optional: an unwritable/full cache must not fail a download.
                    let _ = self.save_range(start, end, &bytes);
                    return Ok(bytes);
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn cache_path(&self, start: u64, end: u64) -> Option<PathBuf> {
        let (root, identity) = self.cache.as_ref()?;
        Some(root.join(format!("{identity}-{start}-{end}.range")))
    }

    fn cached_range(&self, start: u64, end: u64) -> Option<Vec<u8>> {
        let path = self.cache_path(start, end)?;
        let size = end.checked_sub(start)?.checked_add(1)? as usize;
        let metadata = fs::symlink_metadata(&path).ok()?;
        if !metadata.is_file() || metadata.len() != size as u64 + 32 {
            return None;
        }
        let mut bytes = Vec::new();
        fs::File::open(path)
            .ok()?
            .take(size as u64 + 33)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() != size + 32 || Sha256::digest(&bytes[..size]).as_slice() != &bytes[size..] {
            return None;
        }
        bytes.truncate(size);
        Some(bytes)
    }

    fn save_range(&self, start: u64, end: u64, bytes: &[u8]) -> Result<(), String> {
        let Some(path) = self.cache_path(start, end) else {
            return Ok(());
        };
        let root = path.parent().ok_or("missing range cache directory")?;
        fs::create_dir_all(root).map_err(|e| e.to_string())?;
        if !fs::symlink_metadata(root)
            .map_err(|e| e.to_string())?
            .is_dir()
        {
            return Err("range cache must be a directory".into());
        }
        let entry_bytes = bytes.len() as u64 + 32;
        let prev = RANGE_CACHE_WRITTEN_SINCE_SWEEP.load(Ordering::Relaxed);
        let should_sweep =
            prev == u64::MAX || prev.saturating_add(entry_bytes) >= RANGE_SWEEP_INTERVAL_BYTES;
        if should_sweep {
            let _lock = crate::cache_lock::Lock::acquire(&root.join(".write.lock"), 0.5)?;
            let mut entries = Vec::new();
            let mut total = 0u64;
            for entry in fs::read_dir(root).map_err(|e| e.to_string())?.flatten() {
                if entry.path().extension().and_then(|s| s.to_str()) != Some("range") {
                    continue;
                }
                let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
                    continue;
                };
                if !metadata.is_file() {
                    continue;
                }
                total = total.saturating_add(metadata.len());
                entries.push((metadata.modified().ok(), entry.path(), metadata.len()));
            }
            entries.sort_by_key(|entry| entry.0);
            for (_, old, size) in entries {
                if total.saturating_add(entry_bytes) <= MAX_RANGE_CACHE {
                    break;
                }
                if fs::remove_file(old).is_ok() {
                    total = total.saturating_sub(size);
                }
            }
            RANGE_CACHE_WRITTEN_SINCE_SWEEP.store(0, Ordering::Relaxed);
            if total.saturating_add(entry_bytes) > MAX_RANGE_CACHE {
                return Ok(());
            }
        } else {
            RANGE_CACHE_WRITTEN_SINCE_SWEEP.fetch_add(entry_bytes, Ordering::Relaxed);
        }
        let mut temporary = tempfile::Builder::new()
            .prefix(".range-")
            .tempfile_in(root)
            .map_err(|e| e.to_string())?;
        temporary.write_all(bytes).map_err(|e| e.to_string())?;
        temporary
            .write_all(&Sha256::digest(bytes))
            .map_err(|e| e.to_string())?;
        temporary.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

impl Source for Remote {
    fn len(&self) -> u64 {
        self.len
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), FormatError> {
        let mut run = || -> Result<(), String> {
            if offset
                .checked_add(buf.len() as u64)
                .is_none_or(|end| end > self.len)
            {
                return Err("GEOS-FP read outside archive file".into());
            }
            let mut pages = self
                .pages
                .lock()
                .map_err(|_| "GEOS-FP page cache poisoned")?;
            let mut position = offset;
            let mut written = 0;
            while written < buf.len() {
                if self.state.cancel.load(Ordering::Acquire) {
                    return Err("desktop operation cancelled".into());
                }
                let start = position / PAGE * PAGE;
                if !pages.map.contains_key(&start) {
                    // Fetch a compressed HDF5 chunk in one request, rather than
                    // paying one network round trip for every page it spans.
                    let wanted_end = (offset + buf.len() as u64).div_ceil(PAGE) * PAGE;
                    let end = wanted_end.min(start + 16 * 1024 * 1024).min(self.len);
                    let bytes = self.range(start, end - 1)?;
                    for (index, page) in bytes.chunks(PAGE as usize).enumerate() {
                        pages.insert(start + index as u64 * PAGE, page.to_vec());
                    }
                }
                let page = &pages.map[&start];
                let at = (position - start) as usize;
                let count = (buf.len() - written).min(page.len() - at);
                buf[written..written + count].copy_from_slice(&page[at..at + count]);
                written += count;
                position += count as u64;
            }
            Ok(())
        };
        run().map_err(FormatError::Source)
    }
}

pub(crate) fn with_file<T>(
    client: &Client,
    url: &str,
    cancel: &AtomicBool,
    on_bytes: &impl Fn(usize) -> Result<(), String>,
    read: impl FnOnce(hdf5_pure::File) -> Result<T, String> + Send,
) -> Result<T, String>
where
    T: Send,
{
    with_file_cache(client, url, None, cancel, on_bytes, read)
}

fn with_file_cache<T>(
    client: &Client,
    url: &str,
    cache_root: Option<&Path>,
    cancel: &AtomicBool,
    on_bytes: &impl Fn(usize) -> Result<(), String>,
    read: impl FnOnce(hdf5_pure::File) -> Result<T, String> + Send,
) -> Result<T, String>
where
    T: Send,
{
    if cancel.load(Ordering::Acquire) {
        return Err("desktop operation cancelled".into());
    }
    let state = Arc::new(Transfer::default());
    std::thread::scope(|scope| {
        let state_read = state.clone();
        let worker = scope.spawn(move || {
            let result = Remote::open(client, url, state_read.clone())
                .map(|mut remote| {
                    remote.cache = cache_root.map(|root| {
                        let mut hash = Sha256::new();
                        for part in [url, remote.etag.as_str(), &remote.len.to_string()] {
                            hash.update(part.as_bytes());
                            hash.update([0]);
                        }
                        (
                            root.join(".https-ranges-v1"),
                            hash.finalize()
                                .iter()
                                .map(|byte| format!("{byte:02x}"))
                                .collect(),
                        )
                    });
                    remote
                })
                .and_then(|source| hdf5_pure::File::from_source(source).map_err(|e| e.to_string()))
                .and_then(read);
            result
        });
        let mut reported = 0;
        let mut callback_error = None;
        while !worker.is_finished() {
            let bytes = state.bytes.load(Ordering::Relaxed);
            if callback_error.is_none() {
                if let Err(e) = on_bytes((bytes - reported) as usize) {
                    callback_error = Some(e);
                }
            }
            reported = bytes;
            if cancel.load(Ordering::Acquire) || callback_error.is_some() {
                state.cancel.store(true, Ordering::Release);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let result = worker
            .join()
            .map_err(|_| "GEOS-FP archive reader panicked")?;
        if let Some(e) = callback_error {
            return Err(e);
        }
        if cancel.load(Ordering::Acquire) {
            return Err("desktop operation cancelled".into());
        }
        on_bytes((state.bytes.load(Ordering::Relaxed) - reported) as usize)?;
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::{io::Write, net::TcpListener};

    #[test]
    fn persistent_ranges_reuse_verified_bytes_and_reject_corruption() {
        let root = tempfile::tempdir().unwrap();
        let mut remote = Remote {
            client: Client::new(),
            url: "http://127.0.0.1:1/file".into(),
            len: 16,
            etag: "original".into(),
            pages: Mutex::new(PageCache::default()),
            state: Arc::new(Transfer::default()),
            cache: Some((root.path().to_path_buf(), "identity-a".into())),
        };
        remote.save_range(0, 15, b"0123456789abcdef").unwrap();
        assert_eq!(remote.range(0, 15).unwrap(), b"0123456789abcdef");
        assert_eq!(remote.state.bytes.load(Ordering::Acquire), 0);
        remote.cache.as_mut().unwrap().1 = "identity-b".into();
        assert!(remote.cached_range(0, 15).is_none());
        remote.cache.as_mut().unwrap().1 = "identity-a".into();
        let path = remote.cache_path(0, 15).unwrap();
        let mut bytes = fs::read(&path).unwrap();
        bytes[0] ^= 1;
        fs::write(path, bytes).unwrap();
        assert!(remote.cached_range(0, 15).is_none());
        remote.state.cancel.store(true, Ordering::Release);
        assert!(remote.range(0, 15).is_err());
    }

    #[test]
    fn archive_urls_and_partial_publication() {
        let cycle = Utc.with_ymd_and_hms(2026, 11, 29, 0, 0, 0).unwrap();
        assert_eq!(file_url(BASE, COL_2D_AOD, cycle, cycle), format!("{BASE}/Y2026/M11/D29/H00/GEOS.fp.fcst.inst1_2d_hwl_Nx.20261129_00%2B20261129_0000.V01.nc4"));
        let mut listing = String::new();
        for (col, hour) in [
            (COL_2D_AOD, 0),
            (COL_2D_AOD, 1),
            (COL_2D_AOD, 3),
            (COL_3D_EXT, 0),
            (COL_3D_EXT, 3),
        ] {
            listing.push_str(&format!(r#"<a href="GEOS.fp.fcst.{col}.20261129_00%2B20261129_{hour:02}00.V01.nc4">file</a>"#));
        }
        let axes = parse_axes(&listing, cycle).unwrap().unwrap();
        assert_eq!(axes.aod_time.size, 2);
        assert_eq!(axes.ext_time.size, 2);
        assert!(axes
            .aod_time
            .index_of(cycle + chrono::Duration::hours(3))
            .is_none());
        assert!(parse_axes("<html>maintenance</html>", cycle)
            .unwrap()
            .is_none());
    }

    #[test]
    fn range_rejects_full_download_and_identity_changes() {
        for bad in ["HTTP/1.1 200 OK\r\nContent-Length: 1000000000\r\n", "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-15/16\r\nContent-Length: 16\r\nETag: \"changed\"\r\n"] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/file.nc4",listener.local_addr().unwrap());
            let worker = std::thread::spawn(move || {
                for index in 0..4 {
                    let (mut socket, _) = listener.accept().unwrap();
                    let mut request = [0;4096];
                    let _ = socket.read(&mut request);
                    let response = if index == 0 {
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-0/16\r\nContent-Length: 1\r\nETag: \"original\"\r\nConnection: close\r\n\r\nx".to_owned()
                    } else {format!("{bad}Connection: close\r\n\r\n0123456789abcdef")};
                    let _ = socket.write_all(response.as_bytes());
                }
            });
            let client = Client::builder().no_proxy().timeout(Duration::from_secs(2)).build().unwrap();
            let remote = Remote::open(&client,&url,Arc::new(Transfer::default())).unwrap();
            assert!(remote.read_at(0,&mut [0;16]).is_err());
            worker.join().unwrap();
        }
    }

    #[test]
    fn range_reuses_pages_and_honors_cancellation() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file.nc4", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            for (range, body) in [("0-0", "0"), ("0-15", "0123456789abcdef")] {
                let (mut socket, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let n = socket.read(&mut request).unwrap();
                assert!(String::from_utf8_lossy(&request[..n])
                    .to_lowercase()
                    .contains(&format!("range: bytes={range}")));
                write!(socket, "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {range}/16\r\nContent-Length: {}\r\nETag: \"same\"\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let state = Arc::new(Transfer::default());
        let remote = Remote::open(&client, &url, state.clone()).unwrap();
        let mut buf = [0; 4];
        remote.read_at(3, &mut buf).unwrap();
        assert_eq!(&buf, b"3456");
        worker.join().unwrap();
        remote.read_at(8, &mut buf).unwrap();
        assert_eq!(&buf, b"89ab");
        assert_eq!(state.bytes.load(Ordering::Relaxed), 17);
        state.cancel.store(true, Ordering::Release);
        assert!(remote.read_at(0, &mut buf).is_err());
        assert!(remote.read_at(15, &mut buf).is_err());
    }

    #[test]
    fn rejects_unhandled_packing() {
        let mut attrs = std::collections::HashMap::new();
        attrs.insert(
            "scale_factor".to_owned(),
            hdf5_pure::AttrValue::F32Array(vec![1.0]),
        );
        validate_packing(&attrs).unwrap();
        attrs.insert(
            "add_offset".to_owned(),
            hdf5_pure::AttrValue::F32Array(vec![2.0]),
        );
        assert!(validate_packing(&attrs).is_err());
    }
    #[test]
    #[ignore = "downloads real NASA HTTPS ranges"]
    fn live_archive_layout() {
        let client = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let url = format!("{BASE}/Y2026/M11/D29/H00/GEOS.fp.fcst.inst3_3d_ext_Np.20261129_00%2B20261129_0000.V01.nc4");
        let count = AtomicU64::new(0);
        with_file(
            &client,
            &url,
            &AtomicBool::new(false),
            &|n| {
                count.fetch_add(n as u64, Ordering::Relaxed);
                Ok(())
            },
            |file| {
                eprintln!("datasets={:?}", file.group("/").and_then(|g| g.datasets()));
                for name in ["lev", "time", "DUEXT"] {
                    let ds = file.dataset(name).map_err(|e| format!("{name}: {e}"))?;
                    eprintln!(
                        "{name} shape={:?} attrs={:?} layout={:?}",
                        ds.shape(),
                        ds.attrs(),
                        ds.layout()
                    );
                    if name != "DUEXT" {
                        eprintln!("values={:?}", ds.read_f64());
                    } else {
                        eprintln!(
                            "sample={:?}",
                            ds.read_f32_region(&[0, 0, 480, 960], &[1, 1, 2, 2])
                        );
                    }
                }
                Ok(())
            },
        )
        .unwrap();
        eprintln!("transferred {} bytes", count.load(Ordering::Relaxed));
    }
}
