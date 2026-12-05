//! Explicit live acceptance; retains real optical inputs for inspection/reuse.
use chrono::Duration;
use firesky_engine::{cams, geos_fp, native::cams as sampling};
use serde_json::json;
use std::{
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Instant, SystemTime},
};

#[test]
#[ignore = "downloads approximately 275 MB from NASA; retains output/geos-fp-https-live"]
fn https_download_decode_and_sample() {
    assert!(
        geos_fp::base_url().ends_with("/forecast"),
        "set FIRESKY_GEOS_FP_BASE_URL to the HTTPS archive to run archive acceptance"
    );
    let cycle = geos_fp::latest_publication_cycle(SystemTime::now().into(), 20.0).unwrap();
    let target = cycle + Duration::hours(3);
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../output/geos-fp-https-live");
    let start = Instant::now();
    let received = AtomicU64::new(0);
    let emitted = AtomicU64::new(0);
    let progress = |value: serde_json::Value| {
        if let Some(bytes) = value["bytes"].as_u64() {
            received.store(bytes, Ordering::Relaxed);
            let seconds = start.elapsed().as_secs();
            if seconds.saturating_sub(emitted.load(Ordering::Relaxed)) >= 10 {
                eprintln!("NASA HTTPS: {bytes} bytes, {seconds}s");
                emitted.store(seconds, Ordering::Relaxed);
            }
        }
        Ok(())
    };
    let paths = geos_fp::download_targets(
        &root,
        [30.5, 120.0, 30.0, 120.5],
        "live-hangzhou",
        &[target],
        None,
        "live",
        &AtomicBool::new(false),
        Some(&progress),
    )
    .unwrap();
    let optics = cams::decode_path(None, &paths[&target]).unwrap();
    let mapped = sampling::map(&optics.grid(), &[30.25], &[120.25]).unwrap();
    assert!(mapped.covered[0]);
    assert!(mapped.aod[0].is_finite() && mapped.aod[0] > 0.0);
    assert!(mapped.profiles[0]
        .iter()
        .all(|v| v.is_finite() && *v >= 0.0));
    assert!(mapped.profiles[0].iter().any(|v| *v > 0.0));
    let evidence = json!({
        "source":"geos-fp", "transport":"https-range", "cycle":cycle.to_rfc3339(),
        "valid_time":target.to_rfc3339(), "latitude":30.25, "longitude":120.25,
        "aod550":mapped.aod[0], "pressure_levels_hpa":sampling::LEVELS,
        "extinction_m_inverse":mapped.profiles[0], "bytes":received.load(Ordering::Relaxed),
        "elapsed_seconds":start.elapsed().as_secs_f64(), "cache_path":paths[&target],
    });
    std::fs::write(
        root.join("acceptance.json"),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    )
    .unwrap();
    eprintln!("{evidence}");
}
