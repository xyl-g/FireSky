use super::*;

#[test]
fn cancel_and_completion_are_linearized_by_active_request_lock() {
    let active = ActiveRequests::default();
    active
        .lock()
        .unwrap()
        .insert("request".into(), Arc::new(AtomicBool::new(false)));

    {
        let mut requests = active.lock().unwrap();
        assert!(request_active_cancel(&mut requests, "request").is_some());
    }
    assert!(take_active_completion(&active, "request").unwrap());
    {
        let mut requests = active.lock().unwrap();
        assert!(request_active_cancel(&mut requests, "request").is_none());
    }

    active
        .lock()
        .unwrap()
        .insert("completed".into(), Arc::new(AtomicBool::new(false)));
    assert!(!take_active_completion(&active, "completed").unwrap());
    {
        let mut requests = active.lock().unwrap();
        assert!(request_active_cancel(&mut requests, "completed").is_none());
    }
}

#[test]
fn hello_is_python_free_and_advertises_native_nowcast() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let value = runtime.dispatch("hello", json!({})).unwrap();
    assert_eq!(value["runtime_python_used"], false);
    assert_eq!(value["production_desktop_complete"], false);
    assert!(value["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("nowcast")));
    assert!(value["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("result_restore")));
    assert!(value["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("data_sync")));
    assert!(runtime
        .dispatch("check", json!({"kind":"nowcast","payload":{}}))
        .is_err());
}

#[test]
fn nowcast_session_never_claims_ready_without_satellite_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let checked = runtime
        .dispatch(
            "check",
            json!({
                "kind":"nowcast","payload":{
                    "lat":30.2741,"lon":120.1551,"elevation_m":30,
                    "timezone_name":"Asia/Shanghai","target_date":"2026-11-07",
                    "phenomenon":"dusk","radius_km":900,
                    "reference_time_utc":"2026-11-07T12:00:00Z",
                    "_gfs_cycle_override":"2026-11-07T00:00:00Z",
                },
            }),
        )
        .unwrap();
    assert_eq!(checked["report"]["ready"], false);
    assert_eq!(checked["report"]["satellite_frames"], 0);
    let token = checked["session"].as_str().unwrap();
    let snapshot = runtime.session("get", token, json!({})).unwrap();
    assert_eq!(snapshot["kind"], "nowcast");
    assert_eq!(
        snapshot["payload"]["reference_time_utc"],
        checked["report"]["reference_time_utc"]
    );
    let denied = runtime
        .dispatch("forecast", json!({"session":token,"confirmed":true}))
        .unwrap_err();
    assert!(denied.contains("prepare data"));
    runtime
        .dispatch("dismiss", json!({"session":token}))
        .unwrap();
    assert!(runtime.session("get", token, json!({})).is_err());
}

#[test]
fn sessions_are_owner_scoped_and_single_use() {
    let dir = tempfile::tempdir().unwrap();
    let a = Runtime::new(dir.path()).unwrap();
    let b = Runtime::new(dir.path()).unwrap();
    let created = a
        .session(
            "create",
            "",
            json!({
                "kind":"point","payload":{},"report":{"ready":true},
            }),
        )
        .unwrap();
    let token = created["session"].as_str().unwrap();
    assert!(b.session("get", token, json!({})).is_err());
    a.session("consume", token, json!({})).unwrap();
    assert!(a.session("consume", token, json!({})).is_err());
}

#[test]
fn forecast_rejects_unconfirmed_or_not_ready_before_filesystem_work() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let created = runtime
        .session(
            "create",
            "",
            json!({
                "kind":"point","payload":{},"report":{"ready":false},
            }),
        )
        .unwrap();
    let params = json!({"session":created["session"]});
    assert!(runtime
        .dispatch("forecast", params.clone())
        .unwrap_err()
        .contains("confirmation"));
    let mut params = params;
    params["confirmed"] = json!(true);
    assert!(runtime
        .dispatch("forecast", params)
        .unwrap_err()
        .contains("missing"));
    assert!(runtime
        .session("get", created["session"].as_str().unwrap(), json!({}))
        .is_ok());
}

#[test]
fn result_restore_recovers_snapshot_without_raw_cache_and_fails_closed_on_missing_report() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let html = b"<html>historical</html>";
    let sha: String = Sha256::digest(html)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let html_dir = runtime.report_dir.join("native-html");
    fs::create_dir_all(&html_dir).unwrap();
    fs::write(html_dir.join(format!("{sha}.html")), html).unwrap();
    let url = format!("/api/v1/firesky/reports/{sha}.html");
    let result = json!({
        "model_results":{"gfs":{"html_report_url":url,"score":0.7}},"model_errors":{},
    });
    let task = runtime
        .begin_task(
            "restore-req",
            "forecast",
            &json!({"kind":"point","payload":{"name":"Hangzhou"}}),
        )
        .unwrap()
        .unwrap();
    let id = task.id().to_owned();
    task.finish(&Ok(result.clone()), false).unwrap();
    // No runtime cache record was ever published, yet the snapshot restores.
    assert_eq!(
        runtime
            .dispatch("result_restore", json!({"task_id":id}))
            .unwrap(),
        result
    );
    assert!(runtime.dispatch("result_restore", json!({})).is_err());
    assert!(runtime
        .dispatch("result_restore", json!({"task_id":"a".repeat(64)}))
        .is_err());
    // Removing the external report artifact makes restore fail closed.
    fs::remove_file(html_dir.join(format!("{sha}.html"))).unwrap();
    assert!(runtime
        .dispatch("result_restore", json!({"task_id":id}))
        .is_err());
}

#[test]
fn ready_unverified_or_older_cycle_requires_separate_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let created = runtime
        .session(
            "create",
            "",
            json!({
                "kind":"regional","payload":{},
                "report":{"ready":true,"datasets":[{
                    "source":"gfs","ready":true,"verified":true,"is_latest":false,
                }]},
            }),
        )
        .unwrap();
    let token = created["session"].as_str().unwrap();
    let error = runtime
        .dispatch("forecast", json!({"session":token,"confirmed":true}))
        .unwrap_err();
    assert!(error.contains("cycle-age confirmation"));
    assert!(runtime.session("get", token, json!({})).is_ok());

    let report = json!({"ready":true,"datasets":[{
        "ready":true,"verified":true,"is_latest":true,
    }]});
    assert!(!needs_cycle_age_confirmation(&report));
    let unverified = json!({"ready":true,"datasets":[{
        "ready":true,"verified":false,"is_latest":false,
    }]});
    assert!(needs_cycle_age_confirmation(&unverified));

    let historical = json!({"ready":true,"datasets":[{
        "ready":true,"verified":true,"is_latest":false,
        "policy":"past-local-cache-only","historical_local_only":true,
    }]});
    assert!(!needs_cycle_age_confirmation(&historical));
    let legacy_historical = json!({"ready":true,"datasets":[{
        "ready":true,"verified":false,"is_latest":false,
        "policy":"past_local_only",
    }]});
    assert!(!needs_cycle_age_confirmation(&legacy_historical));
}

#[test]
fn cancelled_compute_does_not_start_a_context_or_provider() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let result = runtime.compute_with_cancel(json!({}), false, Arc::new(AtomicBool::new(true)));
    assert!(result.unwrap_err().contains("cancelled"));
}

/// Regional requests run exactly one model per call; "both" must be
/// rejected before any planning work, and an explicit choice is kept.
#[test]
fn regional_check_requires_a_single_model() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let payload = json!({
        "regions": ["east-asia"], "target_date": "2026-11-13",
        "phenomenon": "dusk", "model_source": "both",
    });
    let error = runtime
        .dispatch("check", json!({"kind":"regional","payload":payload}))
        .unwrap_err();
    assert!(error.contains("one model per request"), "{error}");
    let mut payload = payload.clone();
    payload["model_source"] = json!("ec");
    let checked = runtime
        .dispatch("check", json!({"kind":"regional","payload":payload}))
        .unwrap();
    let token = checked["session"].as_str().unwrap();
    let snapshot = runtime.session("get", token, json!({})).unwrap();
    assert_eq!(snapshot["payload"]["model_source"], json!("ec"));
    assert_eq!(snapshot["payload"]["spacing_deg"], json!(0.25));
    runtime
        .dispatch("dismiss", json!({"session":token}))
        .unwrap();
}

#[test]
fn native_cache_keys_are_scope_specific_and_force_refresh_independent() {
    assert_eq!(
        cache_key(&json!({"model_source":"gfs"}), false).unwrap(),
        cache_key(&json!({"force_refresh":true,"model_source":"gfs"}), false).unwrap()
    );
    assert_ne!(
        cache_key(&json!({"model_source":"gfs"}), false).unwrap(),
        cache_key(&json!({"model_source":"gfs"}), true).unwrap()
    );
}

#[test]
fn native_registry_verifies_report_checksum_and_scope() {
    let dir = tempfile::tempdir().unwrap();
    let mut runtime = Runtime::new(dir.path()).unwrap();
    runtime.report_dir = dir.path().join("reports");
    runtime.point_cache_dir = dir.path().join("point-cache");
    runtime.regional_cache_dir = dir.path().join("regional-cache");
    runtime.map_cache_dir = dir.path().join("map-cache");
    runtime.inventory.cams_cache_dir = dir.path().join("cams");
    let cycle = "2026-11-11T00:00:00Z";
    let payload =
        json!({"model_source":"gfs","target_date":"2026-11-11","gfs_cycle_override":cycle});
    let source = dir.path().join("input.grib");
    fs::write(&source, b"native-fixture").unwrap();
    let identity = tensor_bundle::regular_identity(&source).unwrap();
    let html = b"<html>native-cache-fixture</html>";
    let html_id = format!(
        "{}.html",
        Sha256::digest(html)
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>()
    );
    fs::create_dir_all(runtime.report_dir.join("native-html")).unwrap();
    fs::write(runtime.report_dir.join("native-html").join(&html_id), html).unwrap();
    let key = cache_key(&payload, false).unwrap();
    let catalog = runtime
        .aerosol_catalog_identity(&payload, &AtomicBool::new(false))
        .unwrap();
    let value = runtime
        .publish_cache(
            &payload,
            false,
            &key,
            json!({"model_results":{"gfs":{"forecast_mode":"model","cycle_time_utc":cycle,
                "html_report_url":format!("/api/v1/firesky/reports/{html_id}"),
                "input_manifest":{"sources":[{"path":source,"identity":identity}]}}},"model_errors":{}}),
            Some(&catalog),
            &AtomicBool::new(false),
        )
        .unwrap();
    let cached = runtime.read_cache(json!({"key":key})).unwrap();
    assert_eq!(cached["model_results"]["gfs"]["cache"]["status"], "hit");
    assert!(runtime
        .read_cache(json!({"key":key,"regional":true}))
        .is_err());
    assert!(runtime.read_cache(json!({"key":"../../escape"})).is_err());
    fs::write(&source, b"changed-fixture").unwrap();
    assert!(runtime
        .read_cache(json!({"key":key}))
        .unwrap_err()
        .contains("source identity"));
    fs::write(&source, b"native-fixture").unwrap();
    let report = runtime
        .report_dir
        .join(value["cache"]["report_file"].as_str().unwrap());
    fs::write(report, b"{}").unwrap();
    assert!(runtime
        .read_cache(json!({"key":key}))
        .unwrap_err()
        .contains("integrity"));
}

#[test]
fn native_cache_persists_beyond_300s_while_rejecting_future_timestamps() {
    let dir = tempfile::tempdir().unwrap();
    let mut runtime = Runtime::new(dir.path()).unwrap();
    runtime.report_dir = dir.path().join("reports");
    runtime.point_cache_dir = dir.path().join("point-cache");
    runtime.regional_cache_dir = dir.path().join("regional-cache");
    runtime.map_cache_dir = dir.path().join("map-cache");
    runtime.inventory.cams_cache_dir = dir.path().join("cams");
    let cycle = "2026-11-11T00:00:00Z";
    let payload =
        json!({"model_source":"gfs","target_date":"2026-11-11","gfs_cycle_override":cycle});
    let source = dir.path().join("input.grib");
    fs::write(&source, b"native-fixture").unwrap();
    let identity = tensor_bundle::regular_identity(&source).unwrap();
    let html = b"<html>native-cache-ttl-fixture</html>";
    let html_id = format!(
        "{}.html",
        Sha256::digest(html)
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>()
    );
    fs::create_dir_all(runtime.report_dir.join("native-html")).unwrap();
    fs::write(runtime.report_dir.join("native-html").join(&html_id), html).unwrap();
    let key = cache_key(&payload, false).unwrap();
    let catalog = runtime
        .aerosol_catalog_identity(&payload, &AtomicBool::new(false))
        .unwrap();
    runtime
        .publish_cache(
            &payload,
            false,
            &key,
            json!({"model_results":{"gfs":{"forecast_mode":"model","cycle_time_utc":cycle,
                "html_report_url":format!("/api/v1/firesky/reports/{html_id}"),
                "input_manifest":{"sources":[{"path":source,"identity":identity}]}}},"model_errors":{}}),
            Some(&catalog),
            &AtomicBool::new(false),
        )
        .unwrap();

    let record_path = runtime
        .point_cache_dir
        .join("rust-runtime-v1")
        .join(format!("{key}.json"));
    let mut record: Value =
        serde_json::from_str(&fs::read_to_string(&record_path).unwrap()).unwrap();
    record["generated_at_utc"] = json!(time_contract::iso(
        chrono::DateTime::<Utc>::from(std::time::SystemTime::now()) - chrono::Duration::hours(2)
    ));
    fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();

    let cached = runtime.read_cache(json!({"key":key})).unwrap();
    assert_eq!(cached["model_results"]["gfs"]["cache"]["status"], "hit");
    assert_eq!(cached["cache"]["max_age_seconds"], Value::Null);

    record["generated_at_utc"] = json!(time_contract::iso(
        chrono::DateTime::<Utc>::from(std::time::SystemTime::now()) + chrono::Duration::minutes(5)
    ));
    fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
    assert!(runtime
        .read_cache(json!({"key":key}))
        .unwrap_err()
        .contains("invalid or expired"));
}

#[test]
fn native_cache_requires_live_profile_sources_for_point_and_regional_results() {
    for regional in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut runtime = Runtime::new(dir.path()).unwrap();
        runtime.report_dir = dir.path().join("reports");
        runtime.point_cache_dir = dir.path().join("point-cache");
        runtime.regional_cache_dir = dir.path().join("regional-cache");
        runtime.inventory.cams_cache_dir = dir.path().join("cams");
        let (profile, anchor) = crate::desktop_profiles::tests::model_fixture(dir.path(), "gfs");
        let payload = json!({"model_source":"gfs","target_date":"2026-11-09",
            "gfs_cycle_override":profile["cycle_utc"]});
        let input = dir.path().join("input.grib");
        fs::write(&input, b"native-profile-cache-fixture").unwrap();
        let html = b"<html>native-profile-cache-fixture</html>";
        let html_id = format!(
            "{}.html",
            Sha256::digest(html)
                .iter()
                .map(|v| format!("{v:02x}"))
                .collect::<String>()
        );
        fs::create_dir_all(runtime.report_dir.join("native-html")).unwrap();
        fs::write(runtime.report_dir.join("native-html").join(&html_id), html).unwrap();
        let key = cache_key(&payload, regional).unwrap();
        let catalog = runtime
            .aerosol_catalog_identity(&payload, &AtomicBool::new(false))
            .unwrap();
        let mut result = json!({"model_results":{"gfs":{
            "cycle_time_utc":profile["cycle_utc"],"profile_source":profile,
            "html_report_url":format!("/api/v1/firesky/reports/{html_id}"),
            "input_manifest":{"sources":[{"path":input,
                "identity":tensor_bundle::regular_identity(&input).unwrap()}]}}},"model_errors":{}});
        let publish = |result| {
            runtime
                .publish_cache(
                    &payload,
                    regional,
                    &key,
                    result,
                    Some(&catalog),
                    &AtomicBool::new(false),
                )
                .unwrap();
        };
        let read = || runtime.read_cache(json!({"key":key,"regional":regional}));
        publish(result.clone());
        let record_path = runtime
            .cache_dir(regional)
            .join("rust-runtime-v1")
            .join(format!("{key}.json"));
        let mut record: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
        record["generated_at_utc"] = json!(time_contract::iso(
            chrono::DateTime::<Utc>::from(std::time::SystemTime::now())
                - chrono::Duration::hours(2)
        ));
        fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
        assert_eq!(read().unwrap()["cache"]["status"], "hit");
        assert_eq!(runtime.dispatch("profile_query", json!({
            "result_id":profile["result_id"],"source_identity":profile["source_identity"],
            "model_source":"gfs","lat":0.25,"lon":100.25,"valid_time_utc":anchor,
        })).unwrap()["status"], "ready");

        let profiles = crate::paths::resolve(
            dir.path(),
            "FIRESKY_PROFILES_DIR",
            ".cache/profiles/rust-v1",
            "profiles/rust-v1",
        );
        let source_path = profiles
            .join(profile["result_id"].as_str().unwrap())
            .join("source.json");
        let source_bytes = fs::read(&source_path).unwrap();
        fs::remove_file(&source_path).unwrap();
        assert!(read().unwrap_err().contains("profile source"));
        fs::write(&source_path, source_bytes).unwrap();
        assert!(read().is_ok());
        fs::remove_dir_all(source_path.parent().unwrap()).unwrap();
        assert!(read().unwrap_err().contains("profile source"));

        let (profile, _) = crate::desktop_profiles::tests::model_fixture(dir.path(), "ec");
        let mut wrong_model = result.clone();
        wrong_model["model_results"]["gfs"]["profile_source"] = profile.clone();
        publish(wrong_model);
        assert!(read().unwrap_err().contains("profile source"));
        fs::remove_dir_all(dir.path().join("fixture-gfs")).unwrap();
        let (replacement, _) = crate::desktop_profiles::tests::model_fixture(dir.path(), "gfs");
        result["model_results"]["gfs"]["profile_source"] = replacement.clone();
        publish(result.clone());
        assert!(read().is_ok());
        let expired = crate::desktop_profiles::tests::expire_fixture(dir.path(), replacement);
        let mut expired_result = result.clone();
        expired_result["model_results"]["gfs"]["profile_source"] = expired;
        publish(expired_result);
        assert!(read().unwrap_err().contains("expired"));

        result["model_results"]["gfs"]["profile_source"] = json!({"available":false});
        publish(result);
        assert!(read().is_ok());
    }
}

#[test]
fn native_cache_rejects_newer_aerosol_while_old_inputs_are_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let mut runtime = Runtime::new(dir.path()).unwrap();
    runtime.report_dir = dir.path().join("reports");
    runtime.regional_cache_dir = dir.path().join("regional-cache");
    runtime.inventory.cams_cache_dir = dir.path().join("cams");
    fs::create_dir_all(&runtime.inventory.cams_cache_dir).unwrap();
    let cycle = "2026-11-11T00:00:00Z";
    let payload = json!({"model_source":"gfs","target_date":"2026-11-11",
        "gfs_cycle_override":cycle,"aerosol_source":"geos-fp"});
    let area = [32.0, 118.0, 28.0, 122.0];
    let area_key = crate::cams_cache::area_key(area).unwrap();
    let write_optics = |clock: &str, lead: u32, aod: f32| {
        let path = runtime.inventory.cams_cache_dir.join(format!(
            "geosfp-optics-v2-2026-11-11-{clock}00-{lead:03}-{area_key}.fsopt"
        ));
        crate::geos_fp::write_fsopt(
            &path,
            &crate::geos_fp::FsoptHeader {
                contract: "firesky-optics-v2".into(),
                source: "geos-fp".into(),
                valid_time_utc: "2026-11-11T12:00:00Z".into(),
                run_time_utc: format!("2026-11-11T{clock}:00:00Z"),
                lead_hours: lead,
                n_lat: 2,
                n_lon: 2,
                pressure_levels: crate::native::cams::LEVELS.to_vec(),
                bounds: area,
            },
            &[28.0, 32.0],
            &[118.0, 122.0],
            &[aod; 4],
            &vec![1e-5; 4 * 11],
        )
        .unwrap();
        path
    };
    let old = write_optics("00", 12, 0.2);
    let targets = [time_contract::parse_utc("2026-11-11T12:00:00Z").unwrap()]
        .into_iter()
        .collect();
    let select = || {
        crate::cams_cache::select_with_key_for_source(
            &runtime.inventory.cams_cache_dir,
            area,
            &targets,
            &area_key,
            None,
            &[],
            crate::cams_cache::AerosolSource::GeosFp,
        )
        .unwrap()
        .into_values()
        .next()
        .unwrap()
        .path
    };
    assert_eq!(select(), old);
    let old_identity = tensor_bundle::regular_identity(&old).unwrap();
    let key = cache_key(&payload, true).unwrap();
    let catalog = runtime
        .aerosol_catalog_identity(&payload, &AtomicBool::new(false))
        .unwrap();
    let result = json!({"model_results":{"gfs":{"cycle_time_utc":cycle,
        "input_manifest":{"sources":[{"path":old,"identity":old_identity}]}}},
        "model_errors":{}});
    runtime
        .publish_cache(
            &payload,
            true,
            &key,
            result.clone(),
            Some(&catalog),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert!(runtime
        .read_cache(json!({"key":key,"regional":true}))
        .is_ok());
    let newer = write_optics("06", 6, 0.6);
    assert_eq!(select(), newer);
    assert_eq!(tensor_bundle::regular_identity(&old).unwrap(), old_identity);
    assert!(runtime
        .read_cache(json!({"key":key,"regional":true}))
        .unwrap_err()
        .contains("aerosol catalog"));
    // A sync completed while the forecast was computing: publishing must not
    // label the old result with the newly observed catalog.
    runtime
        .publish_cache(
            &payload,
            true,
            &key,
            result,
            Some(&catalog),
            &AtomicBool::new(false),
        )
        .unwrap();
    assert!(runtime
        .read_cache(json!({"key":key,"regional":true}))
        .unwrap_err()
        .contains("aerosol catalog"));
}

#[test]
fn native_aerosol_catalog_ignores_non_inputs_and_separates_sources() {
    let dir = tempfile::tempdir().unwrap();
    let mut runtime = Runtime::new(dir.path()).unwrap();
    runtime.inventory.cams_cache_dir = dir.path().join("cams");
    fs::create_dir_all(&runtime.inventory.cams_cache_dir).unwrap();
    let cancel = AtomicBool::new(false);
    let cams = json!({"aerosol_source":"cams"});
    let geos = json!({"aerosol_source":"geos-fp"});
    let cams_before = runtime.aerosol_catalog_identity(&cams, &cancel).unwrap();
    let geos_before = runtime.aerosol_catalog_identity(&geos, &cancel).unwrap();
    fs::write(
        runtime.inventory.cams_cache_dir.join("download.lock"),
        b"lock",
    )
    .unwrap();
    fs::write(
        runtime
            .inventory
            .cams_cache_dir
            .join(".cams-area-index.json"),
        b"{}",
    )
    .unwrap();
    assert_eq!(
        runtime.aerosol_catalog_identity(&cams, &cancel).unwrap(),
        cams_before
    );
    fs::write(
        runtime
            .inventory
            .cams_cache_dir
            .join("cams-optics-v2-2026-11-11-0000-012-area.grib"),
        b"candidate",
    )
    .unwrap();
    assert_ne!(
        runtime.aerosol_catalog_identity(&cams, &cancel).unwrap(),
        cams_before
    );
    assert_eq!(
        runtime.aerosol_catalog_identity(&geos, &cancel).unwrap(),
        geos_before
    );
    fs::write(
        runtime
            .inventory
            .cams_cache_dir
            .join("geosfp-optics-v1-2026-11-11-0000-012-area.fsopt"),
        b"legacy-unreadable",
    )
    .unwrap();
    assert_eq!(
        runtime.aerosol_catalog_identity(&geos, &cancel).unwrap(),
        geos_before
    );
    fs::write(
        runtime
            .inventory
            .cams_cache_dir
            .join("geosfp-optics-v2-2026-11-11-0000-012-area.fsopt"),
        b"candidate",
    )
    .unwrap();
    assert_ne!(
        runtime.aerosol_catalog_identity(&geos, &cancel).unwrap(),
        geos_before
    );
    assert!(runtime
        .aerosol_catalog_identity(&cams, &AtomicBool::new(true))
        .is_err());
}

#[test]
fn cancelled_result_is_not_published() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let payload = json!({"model_source":"gfs"});
    let key = cache_key(&payload, false).unwrap();
    assert!(runtime
        .publish_cache(
            &payload,
            false,
            &key,
            json!({"model_results":{},"model_errors":{}}),
            None,
            &AtomicBool::new(true)
        )
        .unwrap_err()
        .contains("cancelled"));
}

fn save_cams_only_sync_settings(workspace: &Path) {
    crate::desktop_sync::save(
        workspace,
        json!({"settings":{"enabled":true,"sources":{"cams":true},
            "interval_minutes":60,"anchor_region":"china"}}),
    )
    .unwrap();
}

#[test]
fn data_sync_yields_to_manual_work_and_serializes_rounds() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    save_cams_only_sync_settings(dir.path());
    // Manual prepare/forecast holds the compute lock; the round yields
    // with the "active" keyword that maps to the FFI busy code.
    let operation = runtime.operation.try_lock().unwrap();
    let error = runtime
        .dispatch("data_sync_run", json!({"sources":["cams"]}))
        .unwrap_err();
    assert!(error.contains("another prepare/forecast is active"));
    assert!(error.contains("active"));
    drop(operation);
    // A second concurrent round is rejected by the dedicated sync mutex.
    let sync = runtime.sync.try_lock().unwrap();
    let error = runtime
        .dispatch("data_sync_run", json!({"sources":["cams"]}))
        .unwrap_err();
    assert!(error.contains("another data sync is active"));
    // due() reports busy (and skips the probe) while a round is running;
    // sources that are not enabled in settings stay "disabled".
    let value = runtime.dispatch("data_sync_due", json!({})).unwrap();
    assert_eq!(value["sources"]["cams"]["reason"], "busy");
    assert_eq!(value["sources"]["gfs"]["reason"], "disabled");
    assert_eq!(value["due_for_any"], false);
    drop(sync);
}

#[test]
fn data_sync_settings_persist_and_report_merged_status() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let saved = runtime
        .dispatch(
            "save_data_sync_settings",
            json!({"settings":{"enabled":true,"sources":{"cams":true,"gfs":true},
                "interval_minutes":90,"anchor_region":"china","lead_horizon_hours":120,
                "ecmwf_source":"aws"}}),
        )
        .unwrap();
    assert_eq!(saved["settings"]["enabled"], true);
    assert_eq!(saved["retention_configured"], false);
    let status = runtime.dispatch("data_sync_settings", json!({})).unwrap();
    assert_eq!(status["configured"], true);
    assert_eq!(status["settings"]["interval_minutes"], 90);
    assert_eq!(status["state"]["contract"], "rust-data-sync-state-v1");
    // Invalid payloads are rejected and leave the saved settings intact.
    assert!(runtime
        .dispatch(
            "save_data_sync_settings",
            json!({"settings":{"enabled":true}})
        )
        .is_err());
    assert!(runtime
        .dispatch(
            "save_data_sync_settings",
            json!({"settings":{"enabled":true,"sources":{"cams":true,"gfs":true},
                "interval_minutes":90,"anchor_region":"china"}})
        )
        .is_err());
    let status = runtime.dispatch("data_sync_settings", json!({})).unwrap();
    assert_eq!(status["settings"]["interval_minutes"], 90);
    assert_eq!(status["settings"]["lead_horizon_hours"], 120);
}

#[test]
fn data_sync_run_rejects_disabled_state_and_unlisted_sources_without_probing() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    assert!(runtime
        .dispatch("data_sync_run", json!({"sources":["cams"]}))
        .unwrap_err()
        .contains("not enabled"));
    // Empty and unknown source lists are rejected before any state write.
    assert!(runtime.dispatch("data_sync_run", json!({})).is_err());
    assert!(runtime
        .dispatch("data_sync_run", json!({"sources":[]}))
        .is_err());
    assert!(runtime
        .dispatch("data_sync_run", json!({"sources":["satellite"]}))
        .is_err());
    save_cams_only_sync_settings(dir.path());
    let error = runtime
        .dispatch("data_sync_run", json!({"sources":["gfs"]}))
        .unwrap_err();
    assert!(error.contains("gfs is not enabled in settings"));
}

#[test]
fn data_sync_rounds_are_tracked_as_cancellable_history_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let task = runtime
        .begin_task("sync-req-1", "data_sync", &json!({"sources":["cams"]}))
        .unwrap()
        .unwrap();
    let id = task.id().to_owned();
    task.finish(&Ok(json!({"sources":{}})), false).unwrap();
    let list = runtime
        .dispatch("task_history", json!({"limit":10}))
        .unwrap();
    assert_eq!(list["tasks"][0]["method"], "data_sync");
    assert_eq!(list["tasks"][0]["status"], "done");
    assert_eq!(list["tasks"][0]["task_id"], id);
    // A cancelled round is a terminal cancelled state with no published result.
    let task = runtime
        .begin_task("sync-req-2", "data_sync", &json!({"sources":[]}))
        .unwrap()
        .unwrap();
    task.finish(&Ok(json!({"sources":{}})), true).unwrap();
    let list = runtime
        .dispatch("task_history", json!({"limit":10}))
        .unwrap();
    let cancelled = list["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["method"] == "data_sync" && task["status"] == "cancelled")
        .cloned()
        .unwrap();
    let detail = runtime
        .task_history_detail(cancelled["task_id"].as_str().unwrap())
        .unwrap();
    assert_eq!(detail["result_ref"], Value::Null);
}

#[test]
fn terrain_download_records_workflow_history() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    // v1.9.5 回归：runtime 与 TaskHistory 两份白名单必须同步——此前
    // runtime 侧放行 terrain_download、TaskHistory::begin 侧拒绝，
    // GUI 地形下载报 "method does not create workflow history"。
    let task = runtime
        .begin_task(
            "terrain-req-1",
            "terrain_download",
            &json!({"region":"中国"}),
        )
        .unwrap()
        .unwrap();
    task.finish(&Ok(json!({"tile_count": 1})), false).unwrap();
    let list = runtime
        .dispatch("task_history", json!({"limit":10}))
        .unwrap();
    assert_eq!(list["tasks"][0]["method"], "terrain_download");
    assert_eq!(list["tasks"][0]["status"], "done");
    // 读取类地形方法不产生历史。
    assert!(runtime
        .begin_task("terrain-req-2", "terrain_inventory", &json!({}))
        .unwrap()
        .is_none());
}

#[test]
fn data_sync_wire_method_records_history_under_design_label() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    // The wire method is `data_sync_run`; the history label stays `data_sync`
    // (design 7.2), so a round that fails contract validation is still a
    // queryable failed task instead of vanishing from the workflow record.
    let task = runtime
        .begin_task("sync-wire-1", "data_sync_run", &json!({"sources":[]}))
        .unwrap()
        .unwrap();
    task.finish(
        &Err("data sync requires an explicit nonempty sources array".into()),
        false,
    )
    .unwrap();
    let list = runtime
        .dispatch("task_history", json!({"limit":10}))
        .unwrap();
    assert_eq!(list["tasks"][0]["method"], "data_sync");
    assert_eq!(list["tasks"][0]["status"], "failed");
    // Read-only setup methods never create workflow history.
    assert!(runtime
        .begin_task("sync-wire-2", "data_sync_due", &json!({}))
        .unwrap()
        .is_none());
    assert!(runtime
        .begin_task("sync-wire-3", "save_data_sync_settings", &json!({}))
        .unwrap()
        .is_none());
}

#[test]
fn regional_temp_derived_cache_is_reused_by_cloned_city_request_and_cleaned_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    let expected_cache_dir = dir.path().join("derived-cache");
    let request = json!({
        "model": "gfs",
        "cycle_utc": "2026-11-11T00:00:00Z",
        "derived_cache": regional_temp_derived_cache(dir.path()),
    });
    let mut city_request = request.clone();
    city_request["points"] = json!([]);
    assert_eq!(city_request["derived_cache"], request["derived_cache"]);
    let config: crate::derived_cache::Config =
        serde_json::from_value(city_request["derived_cache"].clone()).unwrap();
    assert_eq!(
        config.directory.as_deref(),
        Some(expected_cache_dir.as_path())
    );
    assert_eq!(config.lock_timeout_seconds, 30.0);
    if let Ok(codes) = crate::grib::EcCodes::load() {
        let source = dir.path().join("frame.grib2");
        fs::write(&source, b"synthetic-grib-payload").unwrap();
        let identity = tensor_bundle::source_identity(&source).unwrap();
        let sample_data = || crate::derived_cache::Data {
            sounding: None,
            latitudes: vec![30.0, 30.0, 31.0, 31.0],
            longitudes: vec![110.0, 111.0, 110.0, 111.0],
            surface: vec![100.0; 4],
            derived: crate::native::derivation::DerivedGrid {
                levels: vec![300],
                columns: vec![[0.0; 36]; 4],
                profiles: vec![[0.0; 24]; 4],
                families: vec![0; 4],
            },
            boundary_semantics: "instantaneous".into(),
            ec_proxy_coverage: None,
            ec_native_grid_shape: None,
        };
        let mut primary =
            crate::derived_cache::Session::new(Some(config.clone()), dir.path(), &codes).unwrap();
        primary
            .frame(
                &source,
                &identity,
                assessment::Model::Gfs,
                "2026-11-11T00:00:00Z",
                6,
                None,
                || Ok(sample_data()),
            )
            .unwrap();
        assert_eq!(primary.frames[0]["status"], "miss");
        assert!(expected_cache_dir.is_dir());

        let mut city_ranking =
            crate::derived_cache::Session::new(Some(config), dir.path(), &codes).unwrap();
        city_ranking
            .frame(
                &source,
                &identity,
                assessment::Model::Gfs,
                "2026-11-11T00:00:00Z",
                6,
                None,
                || panic!("city ranking must hit temp derived cache without re-decoding"),
            )
            .unwrap();
        assert_eq!(city_ranking.frames[0]["status"], "hit");
    }
    drop(dir);
    assert!(!expected_cache_dir.exists());
}

#[test]
fn watchdog_exits_immediately_without_thirty_second_stall() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let started = Instant::now();
    let cancel = Arc::new(AtomicBool::new(false));
    let err = runtime
        .dispatch_cancellable(
            "check",
            json!({"kind": "nowcast", "payload": {}}),
            Arc::clone(&cancel),
            &|_| Ok(()),
            None,
        )
        .unwrap_err();
    assert!(!err.is_empty());
    let ok = runtime
        .dispatch_cancellable(
            "check",
            json!({
                "kind": "nowcast",
                "payload": {
                    "lat": 30.2741,
                    "lon": 120.1551,
                    "elevation_m": 30,
                    "timezone_name": "Asia/Shanghai",
                    "target_date": "2026-11-07",
                    "phenomenon": "dusk",
                    "radius_km": 900,
                    "reference_time_utc": "2026-11-07T12:00:00Z",
                    "_gfs_cycle_override": "2026-11-07T00:00:00Z",
                },
            }),
            cancel,
            &|_| Ok(()),
            None,
        )
        .unwrap();
    assert!(ok.get("session").and_then(Value::as_str).is_some());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "dispatch_cancellable stalled for {:?}",
        started.elapsed()
    );
}

#[test]
fn apply_prepare_refresh_targets_upgrades_stale_cycles_and_preserves_explicit_override() {
    let report = json!({
        "event_start": "2026-11-27T09:00:00+00:00",
        "model_cycle": "2026-11-26T00:00:00+00:00",
        "cams_update_cycle": "2026-11-26T12:00:00+00:00",
        "datasets": [
            {
                "source": "gfs",
                "verified": true,
                "is_latest": false,
                "latest_available_cycle_utc": "2026-11-26T06:00:00+00:00"
            },
            {
                "source": "cams",
                "verified": true,
                "is_latest": false,
                "latest_available_cycle_utc": "2026-11-26T12:00:00+00:00"
            }
        ]
    });

    let mut payload = json!({
        "model_source": "gfs",
        "_gfs_cycle_override": "2026-11-26T00:00:00+00:00"
    });
    apply_prepare_refresh_targets(&mut payload, &report);
    assert_eq!(
        payload["_cams_refresh_cycle"],
        json!("2026-11-26T12:00:00+00:00")
    );
    assert_eq!(
        payload["_gfs_cycle_override"],
        json!("2026-11-26T06:00:00+00:00")
    );

    // Explicit user override must not be overwritten.
    let mut manual = json!({
        "model_source": "gfs",
        "gfs_cycle_override": "2026-11-25T18:00:00+00:00",
        "_gfs_cycle_override": "2026-11-25T18:00:00+00:00"
    });
    apply_prepare_refresh_targets(&mut manual, &report);
    assert_eq!(
        manual["_gfs_cycle_override"],
        json!("2026-11-25T18:00:00+00:00")
    );

    // Published cycle later than event_start must not be promoted for GFS.
    let future_report = json!({
        "event_start": "2026-11-26T03:00:00+00:00",
        "model_cycle": "2026-11-25T18:00:00+00:00",
        "datasets": [
            {
                "source": "gfs",
                "verified": true,
                "is_latest": false,
                "latest_available_cycle_utc": "2026-11-26T06:00:00+00:00"
            }
        ]
    });
    let mut past_event = json!({
        "model_source": "gfs",
        "_gfs_cycle_override": "2026-11-25T18:00:00+00:00"
    });
    apply_prepare_refresh_targets(&mut past_event, &future_report);
    assert_eq!(
        past_event["_gfs_cycle_override"],
        json!("2026-11-25T18:00:00+00:00")
    );

    // EC cycle must also be upgraded when a newer verified EC cycle covers the event window.
    let dual_report = json!({
        "model_windows": {
            "gfs": "2026-11-26T10:00:00+00:00",
            "ec": "2026-11-26T10:00:00+00:00"
        },
        "model_cycles": {
            "gfs": "2026-11-26T00:00:00+00:00",
            "ec": "2026-11-25T12:00:00+00:00"
        },
        "datasets": [
            {
                "source": "gfs",
                "verified": true,
                "is_latest": false,
                "latest_available_cycle_utc": "2026-11-26T06:00:00+00:00"
            },
            {
                "source": "ecmwf",
                "verified": true,
                "is_latest": false,
                "latest_available_cycle_utc": "2026-11-26T00:00:00+00:00"
            }
        ]
    });
    let mut dual_payload = json!({
        "model_source": "both",
        "_gfs_cycle_override": "2026-11-26T00:00:00+00:00",
        "_ec_cycle_override": "2026-11-25T12:00:00+00:00"
    });
    apply_prepare_refresh_targets(&mut dual_payload, &dual_report);
    assert_eq!(
        dual_payload["_gfs_cycle_override"],
        json!("2026-11-26T06:00:00+00:00")
    );
    assert_eq!(
        dual_payload["_ec_cycle_override"],
        json!("2026-11-26T00:00:00+00:00")
    );

    // Explicit EC user override must not be overwritten.
    let mut manual_ec = json!({
        "model_source": "ec",
        "ec_cycle_override": "2026-11-25T12:00:00+00:00",
        "_ec_cycle_override": "2026-11-25T12:00:00+00:00"
    });
    apply_prepare_refresh_targets(&mut manual_ec, &dual_report);
    assert_eq!(
        manual_ec["_ec_cycle_override"],
        json!("2026-11-25T12:00:00+00:00")
    );
}

#[test]
fn apply_publications_uses_geos_cycle_coverage_per_target() {
    let early = "2026-12-06T12:00:00Z";
    let late = "2026-12-12T18:00:00Z";
    let mut report = json!({
        "datasets": [{
            "source": "cams",
            "aerosol_source": "geos-fp",
            "ready": true,
            "verified": false,
            "is_latest": false,
            "request_cycle": "2026-12-04 00Z / 2026-12-04 12Z",
            "aerosol_cycles_by_target": {
                early: ["2026-12-04T12:00:00Z"],
                late: ["2026-12-04T00:00:00Z"]
            }
        }]
    });
    let publications = json!({
        "cams": {
            "verified": true,
            "label": "2026-12-04 00Z / 2026-12-04 12Z",
            "cycle": "2026-12-04T00:00:00Z",
            "cycles_utc": ["2026-12-04T00:00:00Z", "2026-12-04T12:00:00Z"],
            "run_cycles_by_target": {
                early: "2026-12-04T12:00:00Z",
                late: "2026-12-04T00:00:00Z"
            }
        }
    });
    apply_publications(&mut report, &publications);
    assert_eq!(report["datasets"][0]["is_latest"], true);
    assert_eq!(report["datasets"][0]["verified"], true);
    assert_eq!(
        report["datasets"][0]["latest_available_cycle_utc"],
        "2026-12-04T00:00:00Z / 2026-12-04T12:00:00Z"
    );

    report["datasets"][0]["aerosol_cycles_by_target"][early] = json!(["2026-12-04T00:00:00Z"]);
    apply_publications(&mut report, &publications);
    assert_eq!(report["datasets"][0]["is_latest"], false);
}

#[test]
fn apply_publications_keeps_cycle_freshness_separate_from_missing_data() {
    let mut report = json!({
        "datasets": [{
            "source": "gfs",
            "ready": false,
            "verified": false,
            "is_latest": false,
            "request_cycle": "2026-12-04 00Z",
            "missing_count": 2
        }]
    });
    let publications = json!({
        "gfs": {
            "verified": true,
            "label": "2026-12-04 00Z",
            "cycle": "2026-12-04T00:00:00Z",
            "cycles_utc": ["2026-12-04T00:00:00Z"]
        }
    });

    apply_publications(&mut report, &publications);

    assert_eq!(report["datasets"][0]["ready"], false);
    assert_eq!(report["datasets"][0]["verified"], true);
    assert_eq!(report["datasets"][0]["is_latest"], true);
}

#[test]
fn regional_progress_weights_raytrace_and_reports_live_observer_counts() {
    let start = format_regional_progress_event(
        assessment::AssessmentProgress::Batch(crate::native::BatchProgressUpdate {
            phase: crate::native::BatchProgressPhase::Raytrace,
            permille: 1880,
            completed: 0,
            total: 1000,
        }),
        20,
        65,
        "光线追踪评估",
        false,
    );
    let mid = format_regional_progress_event(
        assessment::AssessmentProgress::Batch(crate::native::BatchProgressUpdate {
            phase: crate::native::BatchProgressPhase::Raytrace,
            permille: 1940,
            completed: 500,
            total: 1000,
        }),
        20,
        65,
        "光线追踪评估",
        false,
    );
    let end = format_regional_progress_event(
        assessment::AssessmentProgress::Batch(crate::native::BatchProgressUpdate {
            phase: crate::native::BatchProgressPhase::Raytrace,
            permille: 2000,
            completed: 1000,
            total: 1000,
        }),
        20,
        65,
        "光线追踪评估",
        false,
    );
    let city_decode = format_regional_progress_event(
        assessment::AssessmentProgress::DecodeFrames {
            completed: 1,
            total: 12,
        },
        85,
        10,
        "城市排行评估",
        true,
    );
    assert_eq!(start["percent"], 47);
    assert_eq!(mid["percent"], 66);
    assert_eq!(end["percent"], 85);
    assert_eq!(mid["completed"], 500);
    assert_eq!(mid["total"], 1000);
    assert_eq!(mid["message"], "光线追踪评估 · 500/1000（50%）");
    assert_eq!(city_decode["message"], "城市排行评估 · 解码模型帧 · 1/12");
}

#[test]
fn set_solar_cloud_model_updates_runtime_and_rejects_invalid_values() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = Runtime::new(dir.path()).unwrap();
    let _isolate = crate::native::isolate_solar_cloud_model_for_test();

    let hello = runtime.dispatch("hello", json!({})).unwrap();
    assert!(hello["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("solar_cloud_model")));

    let updated = runtime
        .dispatch("set_solar_cloud_model", json!({"model": "er_markov"}))
        .unwrap();
    assert_eq!(updated["solar_cloud_model"], "er_markov");
    assert_eq!(
        runtime.dispatch("hello", json!({})).unwrap()["solar_cloud_model"],
        "er_markov"
    );

    let back = runtime
        .dispatch("set_solar_cloud_model", json!({"model": "legacy"}))
        .unwrap();
    assert_eq!(back["solar_cloud_model"], "legacy");

    assert!(runtime
        .dispatch("set_solar_cloud_model", json!({"model": "invalid"}))
        .is_err());
}
