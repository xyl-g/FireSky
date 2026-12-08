//! Content-addressed, optional native model-frame cache. Never caches CAMS,
//! scores, observers, or reports; complete profile children remain in outputs.
use crate::native::{derivation, gfs};
use crate::{
    assessment::{Geometry, Model},
    cache_lock::Lock,
    ecmwf,
    grib::EcCodes,
    tensor_bundle::{source_identity, BundleWriter, F32Bundle, SourceIdentity},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

const KIND: &str = "native-derived-frame-v2";
fn default_timeout() -> f64 {
    30.0
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    pub directory: Option<PathBuf>,
    #[serde(default = "default_timeout")]
    pub lock_timeout_seconds: f64,
}
impl Config {
    pub(crate) fn resolve(&mut self, base: &Path) -> Result<(), String> {
        if !self.lock_timeout_seconds.is_finite()
            || !(0.0..=3600.0).contains(&self.lock_timeout_seconds)
            || self
                .directory
                .as_ref()
                .is_some_and(|p| p.as_os_str().is_empty())
        {
            return Err("invalid derived cache directory or lock timeout".into());
        }
        if let Some(path) = &mut self.directory {
            if path.is_relative() {
                let base = if base.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    base
                };
                *path = base.canonicalize().map_err(|e| e.to_string())?.join(&path);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    key: String,
    cells: usize,
    pressure_levels: Vec<i32>,
    boundary_semantics: String,
    ec_proxy_coverage: Option<f64>,
    ec_native_grid_shape: Option<[usize; 2]>,
    #[serde(default)]
    sounding_captured: bool,
}
enum ReadOutcome {
    Hit(Data),
    NeedsSoundingUpgrade,
    Invalid(String),
}
pub(crate) struct Data {
    pub sounding: Option<crate::sounding::Arrays>,
    pub latitudes: Vec<f32>,
    pub longitudes: Vec<f32>,
    pub surface: Vec<f32>,
    pub derived: derivation::DerivedGrid,
    pub boundary_semantics: String,
    pub ec_proxy_coverage: Option<f64>,
    pub ec_native_grid_shape: Option<[usize; 2]>,
}
impl Data {
    fn validate(&self, model: Model) -> Result<(), String> {
        let cells = self.latitudes.len();
        let levels = &self.derived.levels;
        if cells == 0
            || cells > derivation::MAX_WRAPPED_CELLS
            || self.longitudes.len() != cells
            || self.surface.len() != cells
            || self.derived.columns.len() != cells
            || levels.is_empty()
            || levels.len() > gfs::PRESSURE_LEVELS.len()
            || levels.windows(2).any(|w| w[0] >= w[1])
            || levels.iter().any(|v| !gfs::PRESSURE_LEVELS.contains(v))
            || self.derived.profiles.len() != cells * levels.len()
            || self.derived.families.len() != cells * levels.len()
            || self.derived.families.iter().any(|&v| v > 2)
            || !matches!(
                self.boundary_semantics.as_str(),
                "instantaneous" | "average-envelope-not-instantaneous" | "unknown"
            )
            || self
                .surface
                .iter()
                .any(|v| !v.is_finite() || !(-500.0..=9000.0).contains(v))
        {
            return Err("invalid derived cache frame geometry/levels/terrain".into());
        }
        match model {
            Model::Gfs
                if self.ec_proxy_coverage.is_none() && self.ec_native_grid_shape.is_none() => {}
            Model::EcmwfBasic
                if self
                    .ec_proxy_coverage
                    .is_some_and(|v| v.is_finite() && (0.0..=1.0).contains(&v))
                    && self.ec_native_grid_shape.is_some_and(|v| {
                        v.iter().all(|n| *n > 0)
                            && v[0]
                                .checked_mul(v[1])
                                .is_some_and(|n| n >= cells && n <= 5_000_000)
                    })
                    && levels.iter().all(|v| crate::ecmwf::LEVELS.contains(v)) => {}
            _ => return Err("invalid derived cache model metadata".into()),
        }
        if let Some(sounding) = &self.sounding {
            let expected_surface = cells
                .checked_mul(5)
                .ok_or_else(|| "derived cache sounding surface size overflow".to_string())?;
            if let Some(surface) = &sounding.surface {
                if surface.len() != expected_surface {
                    return Err("invalid derived cache sounding surface length".into());
                }
            }
            let allowed: &[i32] = match model {
                Model::Gfs => &gfs::SOUNDING_EXTRA_LEVELS,
                Model::EcmwfBasic => &ecmwf::SOUNDING_EXTRA_LEVELS,
            };
            let mut seen_levels = BTreeSet::new();
            for &pressure in &sounding.levels_hpa {
                if !allowed.contains(&pressure) || !seen_levels.insert(pressure) {
                    return Err("invalid derived cache sounding pressure levels".into());
                }
            }
            if sounding.levels_hpa.windows(2).any(|w| w[0] >= w[1]) {
                return Err("invalid derived cache sounding pressure levels".into());
            }
            let expected_extra = cells
                .checked_mul(sounding.levels_hpa.len())
                .and_then(|v| v.checked_mul(5))
                .ok_or_else(|| "derived cache sounding extra size overflow".to_string())?;
            if sounding.extra.len() != expected_extra {
                return Err("invalid derived cache sounding extra length".into());
            }
        }
        let mut coordinates = gfs::GfsGrid {
            latitudes: self.latitudes.clone(),
            longitudes: self.longitudes.clone(),
            fields: Default::default(),
        };
        Geometry::canonicalize(&mut coordinates)?;
        if coordinates.latitudes != self.latitudes || coordinates.longitudes != self.longitudes {
            return Err("derived cache coordinates are not canonical".into());
        }
        Ok(())
    }

    fn read_for(
        root: &Path,
        key: &str,
        source: &SourceIdentity,
        model: Model,
        require_sounding: bool,
    ) -> ReadOutcome {
        const BASE_ARRAYS: [&str; 6] = [
            "columns",
            "families",
            "latitudes",
            "longitudes",
            "profiles",
            "surface",
        ];
        let bundle = match F32Bundle::<Metadata>::open(&root.join("manifest.json"), KIND, source) {
            Ok(bundle) => bundle,
            Err(err) => return ReadOutcome::Invalid(err),
        };
        let meta = bundle.metadata().clone();
        let names: Vec<&str> = bundle.names().collect();
        let valid_arrays = if !meta.sounding_captured {
            names == BASE_ARRAYS
        } else {
            BASE_ARRAYS.iter().all(|name| names.contains(name))
                && names.iter().all(|name| {
                    BASE_ARRAYS.contains(name)
                        || matches!(
                            *name,
                            "sounding_surface" | "sounding_extra_levels_hpa" | "sounding_extra"
                        )
                })
                && names.contains(&"sounding_extra_levels_hpa") == names.contains(&"sounding_extra")
        };
        if meta.key != key
            || meta.cells == 0
            || meta.cells > derivation::MAX_WRAPPED_CELLS
            || meta.pressure_levels.is_empty()
            || meta.pressure_levels.len() > gfs::PRESSURE_LEVELS.len()
            || !valid_arrays
        {
            return ReadOutcome::Invalid("invalid derived cache metadata/arrays".into());
        }
        if require_sounding && !meta.sounding_captured {
            return ReadOutcome::NeedsSoundingUpgrade;
        }
        let load = || -> Result<Self, String> {
            let n = meta.cells as u64;
            let p = meta.pressure_levels.len() as u64;
            let scalar = |name| -> Result<Vec<f32>, String> {
                Ok(bundle
                    .rows::<1>(name, &[n])?
                    .into_iter()
                    .map(|v| v[0])
                    .collect())
            };
            let families = bundle
                .rows::<1>("families", &[n, p])?
                .into_iter()
                .map(|[v]| {
                    if !v.is_finite() || !(0.0..=2.0).contains(&v) || v.fract() != 0.0 {
                        Err("invalid derived cache cloud-family code".into())
                    } else {
                        Ok(v as u8)
                    }
                })
                .collect::<Result<Vec<u8>, String>>()?;
            let sounding = if require_sounding && meta.sounding_captured {
                let surface = if names.contains(&"sounding_surface") {
                    Some(
                        bundle
                            .rows::<5>("sounding_surface", &[n, 5])?
                            .into_iter()
                            .flatten()
                            .collect(),
                    )
                } else {
                    None
                };
                let (levels_hpa, extra) = if names.contains(&"sounding_extra_levels_hpa") {
                    let allowed: &[i32] = match model {
                        Model::Gfs => &gfs::SOUNDING_EXTRA_LEVELS,
                        Model::EcmwfBasic => &ecmwf::SOUNDING_EXTRA_LEVELS,
                    };
                    let k = match bundle.shape("sounding_extra_levels_hpa") {
                        Some([k]) if *k >= 1 && *k <= allowed.len() as u64 => *k,
                        _ => {
                            return Err(
                                "invalid derived cache sounding extra levels shape".into(),
                            )
                        }
                    };
                    let levels_hpa = bundle
                        .rows::<1>("sounding_extra_levels_hpa", &[k])?
                        .into_iter()
                        .map(|[v]| {
                            if !v.is_finite() || v.fract() != 0.0 || !(1.0..=1200.0).contains(&v)
                            {
                                Err("invalid derived cache sounding extra level".into())
                            } else {
                                Ok(v as i32)
                            }
                        })
                        .collect::<Result<Vec<i32>, String>>()?;
                    let extra = bundle
                        .rows::<5>("sounding_extra", &[n, k, 5])?
                        .into_iter()
                        .flatten()
                        .collect();
                    (levels_hpa, extra)
                } else {
                    (Vec::new(), Vec::new())
                };
                Some(crate::sounding::Arrays {
                    surface,
                    levels_hpa,
                    extra,
                })
            } else {
                None
            };
            let data = Self {
                sounding,
                latitudes: scalar("latitudes")?,
                longitudes: scalar("longitudes")?,
                surface: scalar("surface")?,
                derived: derivation::DerivedGrid {
                    levels: meta.pressure_levels,
                    columns: bundle.rows::<36>("columns", &[n, 36])?,
                    profiles: bundle.rows::<24>("profiles", &[n, p, 24])?,
                    families,
                },
                boundary_semantics: meta.boundary_semantics,
                ec_proxy_coverage: meta.ec_proxy_coverage,
                ec_native_grid_shape: meta.ec_native_grid_shape,
            };
            data.validate(model)?;
            bundle.revalidate()?;
            Ok(data)
        };
        match load() {
            Ok(data) => ReadOutcome::Hit(data),
            Err(err) => ReadOutcome::Invalid(err),
        }
    }
    fn write(
        &self,
        root: &Path,
        key: &str,
        source_path: &Path,
        source: &SourceIdentity,
    ) -> Result<(), String> {
        let mut writer = BundleWriter::create(
            root,
            KIND,
            source.clone(),
            serde_json::to_value(Metadata {
                key: key.into(),
                cells: self.latitudes.len(),
                pressure_levels: self.derived.levels.clone(),
                boundary_semantics: self.boundary_semantics.clone(),
                ec_proxy_coverage: self.ec_proxy_coverage,
                ec_native_grid_shape: self.ec_native_grid_shape,
                sounding_captured: self.sounding.is_some(),
            })
            .map_err(|e| e.to_string())?,
        )?;
        let n = self.latitudes.len() as u64;
        for (name, values) in [
            ("latitudes", &self.latitudes),
            ("longitudes", &self.longitudes),
            ("surface", &self.surface),
        ] {
            writer.f32(name, &[n], values.iter().copied())?;
        }
        writer.f32(
            "columns",
            &[n, 36],
            self.derived.columns.iter().flatten().copied(),
        )?;
        writer.f32(
            "profiles",
            &[n, self.derived.levels.len() as u64, 24],
            self.derived.profiles.iter().flatten().copied(),
        )?;
        writer.f32(
            "families",
            &[n, self.derived.levels.len() as u64],
            self.derived.families.iter().map(|&f| f32::from(f)),
        )?;
        if let Some(sounding) = &self.sounding {
            sounding.write(&mut writer, self.latitudes.len())?;
        }
        writer.commit(source_path)?;
        Ok(())
    }
}

pub(crate) struct Session {
    config: Option<Config>,
    decoder: Option<String>,
    fingerprint_ms: f64,
    pub frames: Vec<Value>,
}
impl Session {
    pub(crate) fn new(
        config: Option<Config>,
        base: &Path,
        codes: &EcCodes,
    ) -> Result<Self, String> {
        let mut config = config;
        if let Some(config) = &mut config {
            config.resolve(base)?;
        }
        let start = Instant::now();
        let decoder = config
            .as_ref()
            .map(|_| codes.cache_identity())
            .transpose()?;
        Ok(Self {
            config,
            decoder,
            fingerprint_ms: start.elapsed().as_secs_f64() * 1000.0,
            frames: Vec::new(),
        })
    }
    #[allow(clippy::too_many_arguments)]
    #[cfg(test)]
    pub(crate) fn frame(
        &mut self,
        source_path: &Path,
        source: &SourceIdentity,
        model: Model,
        cycle: &str,
        hour: u32,
        bbox: Option<[f64; 4]>,
        build: impl FnOnce() -> Result<Data, String>,
    ) -> Result<Data, String> {
        self.frame_cancellable(source_path, source, model, cycle, hour, bbox, None, build)
    }
    #[allow(clippy::too_many_arguments)]
    #[cfg(test)]
    pub(crate) fn frame_cancellable(
        &mut self,
        source_path: &Path,
        source: &SourceIdentity,
        model: Model,
        cycle: &str,
        hour: u32,
        bbox: Option<[f64; 4]>,
        cancel: Option<&AtomicBool>,
        build: impl FnOnce() -> Result<Data, String>,
    ) -> Result<Data, String> {
        self.frame_cancellable_with_sounding(
            source_path,
            source,
            model,
            cycle,
            hour,
            bbox,
            cancel,
            false,
            build,
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame_cancellable_with_sounding(
        &mut self,
        source_path: &Path,
        source: &SourceIdentity,
        model: Model,
        cycle: &str,
        hour: u32,
        bbox: Option<[f64; 4]>,
        cancel: Option<&AtomicBool>,
        require_sounding: bool,
        build: impl FnOnce() -> Result<Data, String>,
    ) -> Result<Data, String> {
        let check_cancel = || {
            if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                Err("assessment cancelled".into())
            } else {
                Ok(())
            }
        };
        check_cancel()?;
        let Some(config) = &self.config else {
            self.frames.push(json!({"hour":hour,"status":"disabled"}));
            return build();
        };
        let start = Instant::now();
        let key_input = json!({
            "contract":KIND,"source":source,"model":model,"cycle_utc":cycle,"hour":hour,"bbox":bbox,
            "engine_source":env!("FIRESKY_ENGINE_SOURCE_ID"),"decoder":self.decoder,
            "architecture":std::env::consts::ARCH,"os":std::env::consts::OS,
        });
        let key: String =
            Sha256::digest(serde_json::to_vec(&key_input).map_err(|e| e.to_string())?)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
        let root = config
            .directory
            .clone()
            .unwrap_or_else(|| source_path.parent().unwrap().join(".rust-derived-v1"));
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        if !fs::symlink_metadata(&root)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_dir()
        {
            return Err("derived cache root must be a nonsymlink directory".into());
        }
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        let _lock = Lock::acquire_checked(
            &root.join(format!("{key}.lock")),
            config.lock_timeout_seconds,
            check_cancel,
        )
        .map_err(|e| e.replace("GFS cache", "derived cache"))?;
        let target = root.join(&key);
        let existed = match fs::symlink_metadata(&target) {
            Ok(meta) if meta.file_type().is_dir() => true,
            Ok(_) => return Err("derived cache entry must be a nonsymlink directory".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(e.to_string()),
        };
        let mut invalid_reason = None;
        let mut verified_sounding_upgrade = false;
        if existed {
            match Data::read_for(&target, &key, source, model, require_sounding) {
                ReadOutcome::Hit(data) => {
                    if source_identity(source_path)? != *source {
                        return Err("derived source changed during cache lookup".into());
                    }
                    self.frames.push(json!({"hour":hour,"status":"hit","key":key,"lookup_ms":start.elapsed().as_secs_f64()*1000.0}));
                    return Ok(data);
                }
                ReadOutcome::NeedsSoundingUpgrade => {
                    verified_sounding_upgrade = true;
                    invalid_reason = Some("derived cache missing optional sounding arrays".into());
                }
                ReadOutcome::Invalid(error) => invalid_reason = Some(error),
            }
        }
        let lookup_ms = start.elapsed().as_secs_f64() * 1000.0;
        let start = Instant::now();
        let data = build()?;
        data.validate(model)?;
        if require_sounding && data.sounding.is_none() {
            return Err("derived cache builder omitted required sounding arrays".into());
        }
        let build_ms = start.elapsed().as_secs_f64() * 1000.0;
        let start = Instant::now();
        let staging = tempfile::Builder::new()
            .prefix(".derived-pending-")
            .tempdir_in(&root)
            .map_err(|e| e.to_string())?;
        let bundle = staging.path().join("bundle");
        data.write(&bundle, &key, source_path, source)?;
        sync_dir(&bundle)?;
        if existed {
            let quarantine_dir = |src: &Path| -> Result<(), String> {
                let quarantine = tempfile::Builder::new()
                    .prefix(".derived-invalid-")
                    .tempdir_in(&root)
                    .map_err(|e| e.to_string())?;
                let quarantine = quarantine.keep();
                fs::rename(src, quarantine.join(&key)).map_err(|e| e.to_string())?;
                sync_dir(&quarantine)
            };
            if verified_sounding_upgrade {
                let old = staging.path().join("replaced");
                fs::rename(&target, &old).map_err(|e| e.to_string())?;
                if !remove_clean_legacy_derived_dir(&old) {
                    quarantine_dir(&old)?;
                }
            } else {
                // Preserve malformed entries and unknown additions for inspection.
                // Never recursively delete a directory we did not create.
                quarantine_dir(&target)?;
            }
        }
        fs::rename(&bundle, &target).map_err(|e| e.to_string())?;
        sync_dir(&root)?;
        self.frames.push(json!({
            "hour":hour,"status":if existed {"rebuilt"} else {"miss"},"key":key,"source":source,
            "lookup_ms":lookup_ms,"build_ms":build_ms,"publish_ms":start.elapsed().as_secs_f64()*1000.0,
            "invalid_reason":invalid_reason,
        }));
        Ok(data)
    }
    pub(crate) fn metadata(&self) -> Value {
        json!({"contract":KIND,"enabled":self.config.is_some(),"engine_source":env!("FIRESKY_ENGINE_SOURCE_ID"),
            "decoder":self.decoder,"decoder_fingerprint_ms":self.fingerprint_ms,
            "hits":self.frames.iter().filter(|f| f["status"]=="hit").count(),"frames":self.frames})
    }
}
fn remove_clean_legacy_derived_dir(dir: &Path) -> bool {
    const ALLOWED: [&str; 7] = [
        "manifest.json",
        "columns.npy",
        "families.npy",
        "latitudes.npy",
        "longitudes.npy",
        "profiles.npy",
        "surface.npy",
    ];
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut paths = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let Ok(file_type) = entry.file_type() else {
            return false;
        };
        if !file_type.is_file() {
            return false;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return false;
        };
        if !ALLOWED.contains(&name) {
            return false;
        }
        paths.push(entry.path());
    }
    for path in paths {
        if fs::remove_file(path).is_err() {
            return false;
        }
    }
    fs::remove_dir(dir).is_ok()
}

fn sync_dir(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    fs::File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|e| e.to_string())?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> Data {
        Data {
            sounding: None,
            latitudes: vec![0., 0., 1., 1.],
            longitudes: vec![100., 101., 100., 101.],
            surface: vec![20.; 4],
            derived: derivation::DerivedGrid {
                levels: vec![300],
                columns: vec![[f32::from_bits(0x7fc01234); 36]; 4],
                profiles: vec![[f32::from_bits(0x7fc05678); 24]; 4],
                families: vec![0; 4],
            },
            boundary_semantics: "unknown".into(),
            ec_proxy_coverage: None,
            ec_native_grid_shape: None,
        }
    }
    fn session(root: &Path) -> Session {
        Session {
            config: Some(Config {
                directory: Some(root.to_owned()),
                lock_timeout_seconds: 0.,
            }),
            decoder: Some("test-decoder".into()),
            fingerprint_ms: 0.,
            frames: Vec::new(),
        }
    }
    #[test]
    fn relative_directory_resolution_is_idempotent_and_does_not_create_it() {
        let cwd = std::env::current_dir().unwrap();
        let temp = tempfile::tempdir_in(&cwd).unwrap();
        let base = temp.path().strip_prefix(&cwd).unwrap();
        let mut config = Config {
            directory: Some("cache".into()),
            lock_timeout_seconds: 0.,
        };
        config.resolve(base).unwrap();
        let expected = temp.path().canonicalize().unwrap().join("cache");
        assert_eq!(config.directory.as_ref().unwrap(), &expected);
        config.resolve(base).unwrap();
        assert_eq!(config.directory.as_ref().unwrap(), &expected);
        assert!(!expected.exists());
    }
    #[test]
    fn request_filename_without_a_parent_uses_current_directory() {
        let mut config = Config {
            directory: Some("cache".into()),
            lock_timeout_seconds: 0.,
        };
        config.resolve(Path::new("")).unwrap();
        assert_eq!(
            config.directory.unwrap(),
            std::env::current_dir()
                .unwrap()
                .canonicalize()
                .unwrap()
                .join("cache")
        );
    }
    #[test]
    fn hit_streams_original_float32_nan_payloads() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("raw");
        fs::write(&source, b"source").unwrap();
        let identity = source_identity(&source).unwrap();
        let mut cache = session(&temp.path().join("cache"));
        cache
            .frame(
                &source,
                &identity,
                Model::Gfs,
                "2026-11-09T00:00:00Z",
                9,
                None,
                || Ok(data()),
            )
            .unwrap();
        let hit = cache
            .frame(
                &source,
                &identity,
                Model::Gfs,
                "2026-11-09T00:00:00Z",
                9,
                None,
                || panic!("unexpected decode"),
            )
            .unwrap();
        assert_eq!(hit.derived.columns[0][0].to_bits(), 0x7fc01234);
        assert_eq!(hit.derived.profiles[0][0].to_bits(), 0x7fc05678);
        assert_eq!(hit.derived.families, vec![0; 4]);
        assert_eq!(cache.frames[1]["status"], "hit");
    }
    #[test]
    fn changed_source_cannot_publish_and_staging_is_cleaned() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("raw");
        fs::write(&source, b"source").unwrap();
        let identity = source_identity(&source).unwrap();
        let root = temp.path().join("cache");
        let mut cache = session(&root);
        let result = cache.frame(
            &source,
            &identity,
            Model::Gfs,
            "2026-11-09T00:00:00Z",
            9,
            None,
            || {
                fs::write(&source, b"changed").unwrap();
                Ok(data())
            },
        );
        assert!(result.is_err());
        assert!(fs::read_dir(root).unwrap().all(|e| e
            .unwrap()
            .path()
            .extension()
            .is_some_and(|e| e == "lock")));
    }
    #[test]
    fn failed_build_never_becomes_a_hit() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("raw");
        fs::write(&source, b"source").unwrap();
        let identity = source_identity(&source).unwrap();
        let mut cache = session(&temp.path().join("cache"));
        assert!(cache
            .frame(
                &source,
                &identity,
                Model::Gfs,
                "2026-11-09T00:00:00Z",
                9,
                None,
                || Err("failed decode".into())
            )
            .is_err());
        cache
            .frame(
                &source,
                &identity,
                Model::Gfs,
                "2026-11-09T00:00:00Z",
                9,
                None,
                || Ok(data()),
            )
            .unwrap();
        assert_eq!(cache.frames[0]["status"], "miss");
    }
    #[test]
    fn cycle_hour_bbox_and_decoder_have_independent_keys() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("raw");
        fs::write(&source, b"source").unwrap();
        let identity = source_identity(&source).unwrap();
        let mut cache = session(&temp.path().join("cache"));
        for (cycle, hour, bbox, decoder) in [
            ("2026-11-09T00:00:00Z", 9, None, "one"),
            ("2026-11-09T06:00:00Z", 9, None, "one"),
            ("2026-11-09T00:00:00Z", 12, None, "one"),
            ("2026-11-09T00:00:00Z", 9, Some([100., 101., 1., 0.]), "one"),
            ("2026-11-09T00:00:00Z", 9, None, "two"),
        ] {
            cache.decoder = Some(decoder.into());
            cache
                .frame(&source, &identity, Model::Gfs, cycle, hour, bbox, || {
                    Ok(data())
                })
                .unwrap();
        }
        assert!(cache.frames.iter().all(|frame| frame["status"] == "miss"));
        let keys: std::collections::BTreeSet<_> = cache
            .frames
            .iter()
            .map(|f| f["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys.len(), 5);
    }
    #[test]
    fn frame_cancellable_aborts_promptly_when_lock_is_held() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("raw");
        fs::write(&source, b"source").unwrap();
        let identity = source_identity(&source).unwrap();
        let root = temp.path().join("cache");
        fs::create_dir_all(&root).unwrap();
        let mut cache = Session {
            config: Some(Config {
                directory: Some(root.clone()),
                lock_timeout_seconds: 30.0,
            }),
            decoder: Some("test-decoder".into()),
            fingerprint_ms: 0.,
            frames: Vec::new(),
        };
        let key_input = json!({
            "contract": KIND,
            "source": &identity,
            "model": Model::Gfs,
            "cycle_utc": "2026-11-09T00:00:00Z",
            "hour": 9u32,
            "bbox": Option::<[f64; 4]>::None,
            "engine_source": env!("FIRESKY_ENGINE_SOURCE_ID"),
            "decoder": "test-decoder",
            "architecture": std::env::consts::ARCH,
            "os": std::env::consts::OS,
        });
        let key: String = Sha256::digest(serde_json::to_vec(&key_input).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let _held = Lock::acquire(&root.join(format!("{key}.lock")), 1.0).unwrap();
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let cancel_writer = cancel.clone();
        let trigger = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(80));
            cancel_writer.store(true, Ordering::Release);
        });
        let started = Instant::now();
        let error = cache
            .frame_cancellable(
                &source,
                &identity,
                Model::Gfs,
                "2026-11-09T00:00:00Z",
                9,
                None,
                Some(cancel.as_ref()),
                || Ok(data()),
            )
            .err()
            .expect("expected cancelled error");
        trigger.join().unwrap();
        assert!(error.contains("cancelled"), "{error}");
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn sounding_arrays_round_trip_and_upgrade_legacy_cache_when_required() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("raw");
        fs::write(&source, b"source").unwrap();
        let identity = source_identity(&source).unwrap();
        let cache_dir = temp.path().join("cache");

        // Write a legacy cache entry lacking `sounding_captured` in manifest.json.
        let mut legacy_session = session(&cache_dir);
        legacy_session
            .frame(&source, &identity, Model::Gfs, "2026-11-09T00:00:00Z", 9, None, || {
                Ok(data())
            })
            .unwrap();
        assert_eq!(legacy_session.frames[0]["status"], "miss");
        let entry_key = legacy_session.frames[0]["key"].as_str().unwrap().to_owned();
        let manifest_path = cache_dir.join(&entry_key).join("manifest.json");
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        manifest["metadata"]
            .as_object_mut()
            .unwrap()
            .remove("sounding_captured");
        fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

        // Reading without sounding hits the legacy cache entry (`sounding == None`).
        let mut regional_session = session(&cache_dir);
        let legacy_hit = regional_session
            .frame_cancellable_with_sounding(
                &source,
                &identity,
                Model::Gfs,
                "2026-11-09T00:00:00Z",
                9,
                None,
                None,
                false,
                || panic!("legacy cache should hit when sounding is not required"),
            )
            .unwrap();
        assert!(legacy_hit.sounding.is_none());
        assert_eq!(regional_session.frames[0]["status"], "hit");

        // Reading with `require_sounding == true` rebuilds the entry and preserves NaN bits.
        let nan_payload = f32::from_bits(0x7fc0abcd);
        let mut with_sounding = data();
        with_sounding.sounding = Some(crate::sounding::Arrays {
            surface: Some(vec![
                101_325.0,
                290.0,
                nan_payload,
                1.5,
                -2.0,
                101_200.0,
                289.0,
                285.0,
                2.0,
                -1.0,
                101_100.0,
                288.0,
                284.0,
                3.0,
                0.0,
                101_000.0,
                287.0,
                283.0,
                4.0,
                1.0,
            ]),
            levels_hpa: vec![150, 1000],
            extra: (0..4 * 2 * 5).map(|i| 100.0 + i as f32).collect(),
        });

        let mut rebuild_session = session(&cache_dir);
        let err = rebuild_session
            .frame_cancellable_with_sounding(
                &source,
                &identity,
                Model::Gfs,
                "2026-11-09T00:00:00Z",
                9,
                None,
                None,
                true,
                || Err("probe-miss".into()),
            )
            .err()
            .unwrap();
        assert_eq!(err, "probe-miss");
        assert!(rebuild_session.frames.is_empty());

        let mut populate_session = session(&cache_dir);
        let rebuilt = populate_session
            .frame_cancellable_with_sounding(
                &source,
                &identity,
                Model::Gfs,
                "2026-11-09T00:00:00Z",
                9,
                None,
                None,
                true,
                || Ok(with_sounding),
            )
            .unwrap();
        assert_eq!(populate_session.frames[0]["status"], "rebuilt");
        assert!(rebuilt.sounding.is_some());
        assert!(
            !fs::read_dir(&cache_dir)
                .unwrap()
                .filter_map(Result::ok)
                .any(|e| e.file_name().to_string_lossy().starts_with(".derived-invalid-")),
            "clean legacy-to-sounding upgrade must not leave quarantined directories"
        );

        // Unsorted sounding levels must be rejected by Data::validate.
        let mut bad_order = data();
        bad_order.sounding = Some(crate::sounding::Arrays {
            surface: None,
            levels_hpa: vec![1000, 150],
            extra: vec![0.0; 4 * 2 * 5],
        });
        assert!(bad_order.validate(Model::Gfs).is_err());

        // Subsequent reads hit for both `require_sounding == true` and `false` (which skips sounding arrays).
        for require_sounding in [true, false] {
            let mut verify_session = session(&cache_dir);
            let loaded = verify_session
                .frame_cancellable_with_sounding(
                    &source,
                    &identity,
                    Model::Gfs,
                    "2026-11-09T00:00:00Z",
                    9,
                    None,
                    None,
                    require_sounding,
                    || panic!("expected cache hit after sounding rebuild"),
                )
                .unwrap();
            assert_eq!(verify_session.frames[0]["status"], "hit");
            if require_sounding {
                let sounding = loaded.sounding.as_ref().unwrap();
                assert_eq!(sounding.levels_hpa, vec![150, 1000]);
                let surface = sounding.surface.as_ref().unwrap();
                assert_eq!(surface.len(), 20);
                assert_eq!(surface[2].to_bits(), nan_payload.to_bits());
                assert_eq!(sounding.extra.len(), 40);
                assert_eq!(sounding.extra[17], 117.0);
            } else {
                assert!(loaded.sounding.is_none());
            }
        }

        // Empty captured sounding (`Some(Arrays::default())`) writes `sounding_captured: true`
        // and hits on subsequent `require_sounding == true`.
        let mut empty_session = session(&temp.path().join("cache-empty"));
        let mut empty_data = data();
        empty_data.sounding = Some(crate::sounding::Arrays::default());
        empty_session
            .frame_cancellable_with_sounding(
                &source,
                &identity,
                Model::Gfs,
                "2026-11-09T00:00:00Z",
                12,
                None,
                None,
                true,
                || Ok(empty_data),
            )
            .unwrap();
        let mut empty_hit = session(&temp.path().join("cache-empty"));
        let loaded_empty = empty_hit
            .frame_cancellable_with_sounding(
                &source,
                &identity,
                Model::Gfs,
                "2026-11-09T00:00:00Z",
                12,
                None,
                None,
                true,
                || panic!("empty captured sounding should still hit"),
            )
            .unwrap();
        assert_eq!(empty_hit.frames[0]["status"], "hit");
        let sounding = loaded_empty.sounding.unwrap();
        assert!(sounding.surface.is_none());
        assert!(sounding.levels_hpa.is_empty());
        assert!(sounding.extra.is_empty());
    }
}
