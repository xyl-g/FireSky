use super::*;

fn scene(
    family: usize,
    low_amount: f32,
    low_opacity: f32,
    low_cell: usize,
    low_base: f32,
    low_top: f32,
) -> (Vec<f32>, Vec<f32>) {
    let cells = 6;
    let mut grid = vec![0.0; cells * GRID_FIELDS];
    let low = low_cell * GRID_FIELDS;
    grid[low + LOW] = low_amount;
    grid[low + LOW_BLOCKER_OPACITY] = low_opacity;
    grid[low + LOW_MATERIAL] = 1.0;
    grid[low + LOW_BASE] = low_base;
    grid[low + LOW_TOP] = low_top;
    let (amount, opacity, material, base, top, base_m, top_m) = if family == HIGH {
        (
            HIGH,
            HIGH_BLOCKER_OPACITY,
            HIGH_MATERIAL,
            HIGH_BASE,
            HIGH_TOP,
            5000.0,
            9000.0,
        )
    } else {
        (
            MID,
            MID_BLOCKER_OPACITY,
            MID_MATERIAL,
            MID_BASE,
            MID_TOP,
            4500.0,
            6000.0,
        )
    };
    let target = 2 * GRID_FIELDS;
    grid[target + amount] = 0.8;
    grid[target + opacity] = 0.2;
    grid[target + material] = 1.0;
    grid[target + base] = base_m;
    grid[target + top] = top_m;
    let observers = [0.0, 0.0, 0.0];
    let mut samples = [0.0; SAMPLE_FIELDS];
    samples[0] = -0.1;
    samples[1] = 90.0;
    samples[SAMPLE_VALID] = 1.0;
    let batch = Batch {
        grid: &grid,
        aerosol_profiles: &[],
        time_count: 1,
        cell_count: cells,
        observers: &observers,
        samples: &samples,
        step_count: 1,
        rows: 1,
        cols: cells,
        lat0: 0.0,
        lon0: 0.0,
        spacing: 0.25,
        radius_km: 150.0,
        observer_geometry_templates: None,
        solar_cloud_model: SolarCloudTransmissionModel::configured(),
    };
    let mut buffers = SkyBuffers::new();
    let mut expected = vec![0.0; OUTPUT_FIELDS];
    batch.assess_observer_sky_v2(0, &mut expected, &mut buffers);

    // Normal fused scoring, both sort paths, footprint caching, batch return
    // tracing, and both audit modes must agree on the authoritative fields.
    let mut target_output = vec![0.0; TARGET_AUDIT_FIELDS * TARGET_AUDIT_MAX_RECORDS];
    for (unified, cached_footprints, batch_paths) in [
        (true, true, true),
        (true, false, false),
        (false, true, true),
        (false, false, false),
    ] {
        let mut buffers = SkyBuffers::new();
        buffers.unified_projection_sort_enabled = unified;
        buffers.angular_footprint_cache_enabled = cached_footprints;
        buffers.observer_path_batch_enabled = batch_paths;
        let mut output = vec![0.0; OUTPUT_FIELDS];
        batch.assess_observer_sky_v2(0, &mut output, &mut buffers);
        assert_eq!(output, expected);
        batch.assess_observer_sky_v2_with_target_audit(
            0,
            &mut output,
            &mut buffers,
            &mut target_output,
        );
        assert_eq!(output, expected);
        let mut audit = PathAuditSummary::default();
        batch.assess_observer_sky_v2_with_audit(0, &mut output, &mut buffers, &mut audit);
        assert_eq!(output, expected);
        assert!(audit.pb_decomposition_error.abs() < 1e-6);
    }
    (expected, target_output)
}

fn view(frame: &[f32], family: usize) -> f32 {
    frame[VIEW_DIAGNOSTIC_OFFSET + 5 + family]
}

fn burn(frame: &[f32], family: usize) -> f32 {
    frame[VIEW_DIAGNOSTIC_OFFSET + 8 + family]
}

#[test]
fn partial_low_cloud_attenuates_middle_and_high_clouds_once() {
    for family in [MID, HIGH] {
        let (clear, _) = scene(family, 0.0, 1.0, 0, 500.0, 3000.0);
        let (partial, _) = scene(family, 0.5, 1.0, 0, 500.0, 3000.0);
        assert!(burn(&clear, family) > 0.0);
        assert!((view(&partial, family) / view(&clear, family) - 0.5).abs() < 1e-6);
        assert!((burn(&partial, family) / burn(&clear, family) - 0.5).abs() < 1e-6);
    }
}

#[test]
fn low_cloud_transparency_is_continuous_and_full_opacity_blocks() {
    for family in [MID, HIGH] {
        let (clear, _) = scene(family, 0.0, 1.0, 0, 500.0, 3000.0);
        for amount in [0.0, 0.25, 0.5, 1.0] {
            for opacity in [0.0, 0.01, 0.3, 0.7, 1.0] {
                let (frame, _) = scene(family, amount, opacity, 0, 500.0, 3000.0);
                let expected = 1.0 - amount * opacity;
                let view_ratio = view(&frame, family) / view(&clear, family);
                let burn_ratio = burn(&frame, family) / burn(&clear, family);
                assert!(
                    (view_ratio - expected).abs() < 1e-6 && (burn_ratio - expected).abs() < 1e-6,
                    "amount={amount} opacity={opacity} view={view_ratio} burn={burn_ratio}"
                );
            }
        }
    }
}

#[test]
fn disjoint_cloud_footprints_within_one_elevation_bin_do_not_block() {
    let (clear, _) = scene(HIGH, 0.0, 1.0, 1, 300.0, 800.0);
    let (separate, _) = scene(HIGH, 1.0, 1.0, 1, 300.0, 800.0);
    // The low top is 3.2258 degrees and upper base is 3.8466 degrees.
    assert!(view(&separate, LOW) > 0.0);
    assert!((view(&clear, HIGH) - view(&separate, HIGH)).abs() < 1e-8);
    assert!((burn(&clear, HIGH) - burn(&separate, HIGH)).abs() < 1e-8);
}

#[test]
fn foreground_cloud_does_not_become_target_self_shielding() {
    let (_, clear_records) = scene(HIGH, 0.0, 1.0, 0, 500.0, 3000.0);
    let (_, records) = scene(HIGH, 0.5, 1.0, 0, 500.0, 3000.0);
    let clear_high = clear_records
        .chunks_exact(TARGET_AUDIT_FIELDS)
        .find(|row| {
            row[TARGET_AUDIT_VALID_OFFSET] > 0.5 && row[TARGET_AUDIT_FAMILY_CODE_OFFSET] == 1.0
        })
        .unwrap();
    let high = records
        .chunks_exact(TARGET_AUDIT_FIELDS)
        .find(|row| {
            row[TARGET_AUDIT_VALID_OFFSET] > 0.5 && row[TARGET_AUDIT_FAMILY_CODE_OFFSET] == 1.0
        })
        .unwrap();
    assert_eq!(high[TARGET_AUDIT_PATH_AUDIT_AVAILABLE_OFFSET], 1.0);
    assert!(high[TARGET_AUDIT_TARGET_SELF_TRANSMISSION_OFFSET] > 0.0);
    assert_eq!(
        high[TARGET_AUDIT_TARGET_SELF_TRANSMISSION_OFFSET],
        clear_high[TARGET_AUDIT_TARGET_SELF_TRANSMISSION_OFFSET]
    );
    assert_eq!(
        high[TARGET_AUDIT_TARGET_SELF_TAU_OFFSET],
        clear_high[TARGET_AUDIT_TARGET_SELF_TAU_OFFSET]
    );
}

fn checked_frame(grid: &[f32], solar: f32, radius_km: f32) -> Vec<f32> {
    checked_frame_at_latitude(grid, solar, radius_km, 0.0, 0.0)
}

fn checked_frame_at_latitude(
    grid: &[f32],
    solar: f32,
    radius_km: f32,
    latitude: f32,
    aod: f32,
) -> Vec<f32> {
    checked_frame_for_observer(grid, solar, radius_km, latitude, 0.0, aod)
}

fn checked_frame_for_observer(
    grid: &[f32],
    solar: f32,
    radius_km: f32,
    latitude: f32,
    elevation: f32,
    aod: f32,
) -> Vec<f32> {
    let mut grid = grid.to_vec();
    for cell in grid.chunks_exact_mut(GRID_FIELDS) {
        cell[AEROSOL_AOD550] = aod;
    }
    let grid = grid.as_slice();
    let cells = grid.len() / GRID_FIELDS;
    let observers = [latitude, 0.0, elevation];
    let mut samples = [0.0; SAMPLE_FIELDS];
    samples[0] = solar;
    samples[1] = 90.0;
    samples[SAMPLE_VALID] = 1.0;
    let profiles: Vec<f32> = (0..cells)
        .flat_map(|_| {
            if aod > 0.0 {
                [1e-5; AEROSOL_PROFILE_LEVELS]
            } else {
                [0.0; AEROSOL_PROFILE_LEVELS]
            }
        })
        .collect();
    let batch = Batch {
        grid,
        aerosol_profiles: &profiles,
        time_count: 1,
        cell_count: cells,
        observers: &observers,
        samples: &samples,
        step_count: 1,
        rows: 1,
        cols: cells,
        lat0: latitude,
        lon0: 0.0,
        spacing: 0.25,
        radius_km,
        observer_geometry_templates: None,
        solar_cloud_model: SolarCloudTransmissionModel::configured(),
    };
    let mut expected = vec![0.0; OUTPUT_FIELDS];
    assess_batch_with_status(
        grid,
        &profiles,
        AEROSOL_PROFILE_LEVELS,
        1,
        cells,
        &observers,
        1,
        &samples,
        1,
        1,
        1,
        cells,
        latitude,
        0.0,
        0.25,
        radius_km,
        &mut expected,
    )
    .unwrap();
    assert!(expected.iter().all(|value| value.is_finite()));
    let mut records = vec![0.0; TARGET_AUDIT_FIELDS * TARGET_AUDIT_MAX_RECORDS];
    for (unified, cached, batched) in [
        (true, true, true),
        (true, false, false),
        (false, true, true),
        (false, false, false),
    ] {
        let mut buffers = SkyBuffers::new();
        buffers.unified_projection_sort_enabled = unified;
        buffers.angular_footprint_cache_enabled = cached;
        buffers.observer_path_batch_enabled = batched;
        let mut frame = vec![0.0; OUTPUT_FIELDS];
        batch.assess_observer_sky_v2(0, &mut frame, &mut buffers);
        assert_eq!(frame, expected);
        batch.assess_observer_sky_v2_with_target_audit(0, &mut frame, &mut buffers, &mut records);
        assert_eq!(frame, expected);
        let mut summary = PathAuditSummary::default();
        batch.assess_observer_sky_v2_with_audit(0, &mut frame, &mut buffers, &mut summary);
        assert_eq!(frame, expected);
        assert!(summary.pb_decomposition_error.abs() < 1e-6);
    }
    expected
}

fn high_cloud_grid(cell: usize, base_m: f32, top_m: f32, opacity: f32) -> Vec<f32> {
    let mut grid = vec![0.0; 8.max(cell + 1) * GRID_FIELDS];
    let offset = cell * GRID_FIELDS;
    grid[offset + HIGH] = 0.8;
    grid[offset + HIGH_BLOCKER_OPACITY] = opacity;
    grid[offset + HIGH_MATERIAL] = 1.0;
    grid[offset + HIGH_BASE] = base_m;
    grid[offset + HIGH_TOP] = top_m;
    grid
}

#[test]
fn solar_zero_crossing_has_continuous_burnable_area() {
    let grid = high_cloud_grid(2, 6000.0, 9000.0, 0.6);
    for angle in [-3.0, -1.2, -1.0, -0.8, -0.5, -0.1, 0.0, 0.1, 1.0, 5.0] {
        let before = checked_frame(&grid, angle - 0.0001, 200.0);
        let after = checked_frame(&grid, angle + 0.0001, 200.0);
        assert_eq!(view(&before, HIGH), view(&after, HIGH));
        let scale = burn(&before, HIGH).max(burn(&after, HIGH)).max(1e-8);
        assert!(
            (burn(&before, HIGH) - burn(&after, HIGH)).abs() / scale < 0.002,
            "solar={angle} before={} after={}",
            burn(&before, HIGH),
            burn(&after, HIGH)
        );
    }
}

#[test]
fn curved_target_body_intersection_is_continuous_at_local_tangency() {
    assert_eq!(target_cloud_path_fraction(-0.01, 3.0, 40.0), 0.0);
    assert_eq!(target_cloud_path_fraction(0.0, 3.0, 40.0), 1.0);
    assert!((target_cloud_path_fraction(-1e-8, 3.0, 40.0) - 1.0).abs() < 1e-5);
    assert!((target_cloud_path_fraction(1e-8, 3.0, 40.0) - 1.0).abs() < 1e-5);
    assert!((target_cloud_path_fraction(0.1, 1.0, 20.0) - 0.5).abs() < 0.005);
    assert_eq!(target_cloud_path_fraction(0.0, 0.0, 40.0), 0.0);
}

#[test]
fn incoming_self_shielding_uses_target_local_solar_geometry() {
    let grid = vec![0.0; 8 * GRID_FIELDS];
    let batch = Batch {
        grid: &grid,
        aerosol_profiles: &[],
        time_count: 1,
        cell_count: 8,
        observers: &[],
        samples: &[],
        step_count: 0,
        rows: 1,
        cols: 8,
        lat0: 0.0,
        lon0: 0.0,
        spacing: 0.25,
        radius_km: 200.0,
        observer_geometry_templates: None,
        solar_cloud_model: SolarCloudTransmissionModel::configured(),
    };
    let trace = |distance, observer_angle: f32| {
        let mut buffers = SkyBuffers::new();
        buffers.begin_layer_cache(8);
        buffers.audit_enabled = true;
        batch.solar_cloud_base_light_uncached(
            0,
            0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.5,
            distance,
            0.0,
            1.0,
            HIGH,
            6000.0,
            9000.0,
            0.8,
            0.6,
            0.0,
            observer_angle,
            0.01 - distance / EARTH_RADIUS_KM,
            90.0,
            None,
            None,
            &mut buffers,
        )
    };
    let local = trace(0.0, 1.0);
    let remote = trace(100.0, -1.0);
    assert_eq!(local.cloud_transmission, remote.cloud_transmission);
    assert_eq!(local.audit.target_self_tau, remote.audit.target_self_tau);
    assert!((local.cloud_transmission - (-2.4f32 * 0.6).exp()).abs() < 1e-6);
    assert_eq!(local.path_cloud_transmission_before_target_self, 1.0);
}

#[test]
fn partial_ridge_preserves_upper_cloud_view_without_inventing_base_light() {
    for multilayer in [false, true] {
        let mut grid = high_cloud_grid(4, 4000.0, 10000.0, 0.2);
        if multilayer {
            let target = 4 * GRID_FIELDS;
            grid[target + MID] = 0.4;
            grid[target + MID_BLOCKER_OPACITY] = 0.3;
            grid[target + MID_MATERIAL] = 1.0;
            grid[target + MID_BASE] = 2000.0;
            grid[target + MID_TOP] = 3500.0;
        }
        let clear = checked_frame(&grid, -0.1, 200.0);
        // The nearest-cell terrain plateau begins half a grid step away.
        grid[GRID_FIELDS + TERRAIN_ELEVATION] = 750.0;
        let partial = checked_frame(&grid, -0.1, 200.0);
        assert!(view(&partial, HIGH) > 0.0);
        assert!(view(&partial, HIGH) < view(&clear, HIGH));
        assert_eq!(burn(&partial, HIGH), 0.0);
        assert!(partial[VETO_CANDIDATE_OFFSET] > partial[VIEW_DIAGNOSTIC_OFFSET]);
        grid[GRID_FIELDS + TERRAIN_ELEVATION] = 3500.0;
        let blocked = checked_frame(&grid, -0.1, 200.0);
        assert_eq!(view(&blocked, HIGH), 0.0);
        assert_eq!(burn(&blocked, HIGH), 0.0);
    }
}

#[test]
fn subhorizon_rectangles_do_not_occlude_the_visible_sky() {
    let mut compositor = CloudCompositor::new(VIEW_ANGULAR_CELLS);
    let footprint = |base, top| AngularCloudFootprint {
        azimuth_start_deg: 0.0,
        azimuth_end_deg: 5.0,
        wrap_azimuth_start_deg: 0.0,
        wrap_azimuth_end_deg: 0.0,
        remote_base_deg: base,
        remote_top_deg: top,
        source_top_m: 1000.0,
        azimuth_bin_start: 36,
        azimuth_bin_end: 37,
        wrap_azimuth_bin_start: 0,
        wrap_azimuth_bin_end: 0,
        contains_observer: false,
    };
    let mut front_area = 0.0;
    for_each_angular_cloud_rect_precomputed(
        footprint(-1.4, -0.2),
        90.0,
        90.0,
        100.0,
        100.0,
        0.25,
        0.0,
        |index, rect| {
            front_area += rect.area();
            compositor.composite(index, rect, LOW, 1.0);
        },
    );
    let mut rear_visible = 0.0;
    for_each_angular_cloud_rect_precomputed(
        footprint(0.6, 0.9),
        90.0,
        90.0,
        200.0,
        3000.0,
        0.25,
        0.0,
        |index, rect| rear_visible += compositor.composite(index, rect, HIGH, 0.8),
    );
    assert_eq!(front_area, 0.0);
    assert!((rear_visible - 0.24).abs() < 1e-6);
    let mut crossing_area = 0.0;
    for_each_angular_cloud_rect_precomputed(
        footprint(-1.4, 0.2),
        90.0,
        90.0,
        100.0,
        100.0,
        0.25,
        0.0,
        |_, rect| crossing_area += rect.area(),
    );
    assert!((crossing_area - 0.2).abs() < 1e-6);
}

#[test]
fn physical_subhorizon_low_deck_does_not_hide_high_cloud() {
    let mut grid = vec![0.0; 18 * GRID_FIELDS];
    let high = 12 * GRID_FIELDS;
    grid[high + HIGH] = 0.8;
    grid[high + HIGH_BLOCKER_OPACITY] = 0.2;
    grid[high + HIGH_MATERIAL] = 1.0;
    grid[high + HIGH_BASE] = 9000.0;
    grid[high + HIGH_TOP] = 10000.0;
    let clear = checked_frame(&grid, -0.1, 400.0);
    let low = 7 * GRID_FIELDS;
    grid[low + LOW] = 1.0;
    grid[low + LOW_BLOCKER_OPACITY] = 1.0;
    grid[low + LOW_MATERIAL] = 1.0;
    grid[low + LOW_BASE] = 0.0;
    grid[low + LOW_TOP] = 800.0;
    let with_low = checked_frame(&grid, -0.1, 400.0);
    assert!(view(&clear, HIGH) > 0.0);
    assert_eq!(view(&clear, HIGH), view(&with_low, HIGH));
    assert_eq!(view(&with_low, LOW), 0.0);
}

#[test]
fn resolved_ridges_cannot_be_skipped_at_middle_or_high_latitudes() {
    for (latitude, ridge_cell, ridge_height) in [(60.0, 1, 3500.0), (30.0, 4, 5000.0)] {
        let mut grid = high_cloud_grid(8, 4000.0, 10000.0, 0.2);
        grid.resize(18 * GRID_FIELDS, 0.0);
        let clear = checked_frame_at_latitude(&grid, -0.1, 400.0, latitude, 0.0);
        grid[ridge_cell * GRID_FIELDS + TERRAIN_ELEVATION] = ridge_height;
        let ridge = checked_frame_at_latitude(&grid, -0.1, 400.0, latitude, 0.0);
        assert!(burn(&clear, HIGH) > 0.0);
        assert_eq!(burn(&ridge, HIGH), 0.0, "latitude={latitude}");
        assert!(
            view(&ridge, HIGH) < view(&clear, HIGH),
            "latitude={latitude}"
        );
    }
}

#[test]
fn refracted_return_ray_keeps_a_clear_distant_cloud_base_eligible() {
    let mut grid = high_cloud_grid(12, 8200.0, 10000.0, 0.2);
    grid.resize(18 * GRID_FIELDS, 0.0);
    let frame = checked_frame(&grid, -0.1, 400.0);
    assert!(view(&frame, HIGH) > 0.0);
    assert!(burn(&frame, HIGH) > 0.0);
    assert!(frame[VETO_TARGET_ELIGIBLE_OFFSET] > 0.0);
    assert!(frame[VETO_EXTERNAL_PATH_TRANSMISSION_OFFSET] > 0.0);
}

#[test]
fn partial_ridge_does_not_invent_aerosol_and_retains_real_aerosol_response() {
    for multilayer in [false, true] {
        let mut grid = high_cloud_grid(4, 4000.0, 10000.0, 0.2);
        grid[GRID_FIELDS + TERRAIN_ELEVATION] = 750.0;
        if multilayer {
            let target = 4 * GRID_FIELDS;
            grid[target + MID] = 0.4;
            grid[target + MID_BLOCKER_OPACITY] = 0.3;
            grid[target + MID_MATERIAL] = 1.0;
            grid[target + MID_BASE] = 2000.0;
            grid[target + MID_TOP] = 3500.0;
        }
        let clear = checked_frame(&grid, -0.1, 200.0);
        assert!(view(&clear, HIGH) > 0.0);
        assert_eq!(burn(&clear, HIGH), 0.0);
        assert_eq!(clear[VIEW_DIAGNOSTIC_OFFSET + 30], 0.0);
        assert!((clear[VIEW_DIAGNOSTIC_OFFSET + 31] - 1.0).abs() < 1e-6);
        let hazy = checked_frame_at_latitude(&grid, -0.1, 200.0, 0.0, 0.2);
        assert_eq!(view(&hazy, HIGH), view(&clear, HIGH));
        assert_eq!(burn(&hazy, HIGH), 0.0);
        assert!(hazy[VIEW_DIAGNOSTIC_OFFSET + 30] > 0.0);
        assert!(hazy[VIEW_DIAGNOSTIC_OFFSET + 30] < 100.0);
        assert!(hazy[VIEW_DIAGNOSTIC_OFFSET + 31] > 0.0);
        assert!(hazy[VIEW_DIAGNOSTIC_OFFSET + 31] < 1.0);
    }
}

#[test]
fn terrain_crossings_cover_oblique_dateline_and_polar_paths() {
    for (latitude, longitude, lat0, lon0, rows, cols, bearings) in [
        (
            60.0,
            140.0,
            50.0,
            130.0,
            81,
            81,
            &[0.0, 17.0, 45.0, 89.0, 135.0, 180.0, 270.0, 359.0][..],
        ),
        (
            -60.0,
            140.0,
            -70.0,
            130.0,
            81,
            81,
            &[17.0, 45.0, 135.0, 225.0][..],
        ),
        (0.0, 179.5, -10.0, 178.0, 81, 33, &[45.0, 90.0, 135.0][..]),
        (
            89.0,
            0.0,
            80.0,
            -180.0,
            41,
            1441,
            &[0.0, 1.0, 17.0, 90.0, 180.0][..],
        ),
    ] {
        let batch = Batch {
            grid: &[],
            aerosol_profiles: &[],
            time_count: 0,
            cell_count: rows * cols,
            observers: &[],
            samples: &[],
            step_count: 0,
            rows,
            cols,
            lat0,
            lon0,
            spacing: 0.25,
            radius_km: 400.0,
            observer_geometry_templates: None,
        solar_cloud_model: SolarCloudTransmissionModel::configured(),
        };
        for &bearing in bearings {
            let geometry = TerrainPathGeometry::new(latitude, longitude, bearing);
            let cell_at = |distance| {
                let (lat, lon) = geometry.target_point(distance);
                cell_for_point(lat, lon, lat0, lon0, 0.25, rows, cols)
            };
            let crossings = batch.observer_terrain_crossings(latitude, longitude, bearing, 400.0);
            let visited: HashSet<_> = crossings
                .windows(2)
                .filter_map(|interval| cell_at((interval[0] + interval[1]) * 0.5))
                .collect();
            for index in 1..4000 {
                if let Some(cell) = cell_at(index as f64 * 0.1) {
                    assert!(visited.contains(&cell),
                        "missed cell={cell} distance={} latitude={latitude} longitude={longitude} bearing={bearing}", index as f32 * 0.1);
                }
            }
        }
    }
}

#[test]
fn observer_ray_and_projection_share_curvature_at_elevated_stations() {
    for observer_m in [-120.0, 0.0, 4011.0] {
        for distance in [25.0, 111.32, 333.96, 800.0] {
            let target_m = observer_m + 10000.0;
            let angle = apparent_elevation(distance, target_m - observer_m).to_radians();
            for fraction in [0.0, 0.1, 0.5, 0.9, 1.0] {
                let sample = distance * fraction;
                let projected_height = observer_m
                    + sample * 1000.0 * angle.tan()
                    + sample * sample * 1000.0 / (2.0 * OBSERVER_EFFECTIVE_RADIUS_KM);
                assert!(
                    (observer_ray_height_m(observer_m, target_m, distance, sample)
                        - projected_height)
                        .abs()
                        < 0.02
                );
            }
        }
    }
}

#[test]
fn visible_cloud_above_a_high_station_does_not_make_its_hidden_base_burnable() {
    let grid = high_cloud_grid(2, 2000.0, 8000.0, 0.2);
    let frame = checked_frame_for_observer(&grid, -0.1, 200.0, 0.0, 4000.0, 0.0);
    assert!(view(&frame, HIGH) > 0.0);
    assert_eq!(burn(&frame, HIGH), 0.0);
    assert_eq!(frame[VETO_TARGET_ELIGIBLE_OFFSET], 0.0);
    assert_eq!(frame[VIEW_DIAGNOSTIC_OFFSET + 30], 0.0);
    assert!((frame[VIEW_DIAGNOSTIC_OFFSET + 31] - 1.0).abs() < 1e-6);
}

#[test]
fn aerosol_diagnostic_follows_a_visible_near_edge_when_cloud_center_is_hidden() {
    let mut grid = high_cloud_grid(4, 4000.0, 6000.0, 0.2);
    grid[GRID_FIELDS + TERRAIN_ELEVATION] = 750.0;
    let clear = checked_frame(&grid, -0.1, 200.0);
    let hazy = checked_frame_at_latitude(&grid, -0.1, 200.0, 0.0, 0.2);
    assert!(view(&clear, HIGH) > 0.0);
    assert_eq!(view(&hazy, HIGH), view(&clear, HIGH));
    assert_eq!(burn(&hazy, HIGH), 0.0);
    assert_eq!(clear[VIEW_DIAGNOSTIC_OFFSET + 30], 0.0);
    assert!(hazy[VIEW_DIAGNOSTIC_OFFSET + 30] > 0.0);
    assert!(hazy[VIEW_DIAGNOSTIC_OFFSET + 31] > 0.0);
    assert!(hazy[VIEW_DIAGNOSTIC_OFFSET + 31] < 1.0);
}

#[test]
fn incoming_solar_ray_cannot_skip_a_sunward_high_latitude_ridge() {
    let mut grid = high_cloud_grid(2, 4000.0, 10000.0, 0.2);
    let clear = checked_frame_at_latitude(&grid, -0.1, 200.0, 60.0, 0.0);
    grid[3 * GRID_FIELDS + TERRAIN_ELEVATION] = 5000.0;
    let ridge = checked_frame_at_latitude(&grid, -0.1, 200.0, 60.0, 0.0);
    assert!(burn(&clear, HIGH) > 0.0);
    assert_eq!(view(&ridge, HIGH), view(&clear, HIGH));
    assert_eq!(burn(&ridge, HIGH), 0.0);
}

fn solar_test_batch(grid: &[f32], latitude: f32, spacing: f32) -> Batch<'_> {
    let cells = grid.len() / GRID_FIELDS;
    Batch {
        grid,
        aerosol_profiles: &[],
        time_count: 1,
        cell_count: cells,
        observers: &[],
        samples: &[],
        step_count: 0,
        rows: 1,
        cols: cells,
        lat0: latitude,
        lon0: 0.0,
        spacing,
        radius_km: 200.0,
        observer_geometry_templates: None,
        solar_cloud_model: SolarCloudTransmissionModel::configured(),
    }
}

fn solar_test_trace(batch: &Batch<'_>, base_m: f32, slope: f32) -> SolarCloudBaseLight {
    let mut buffers = SkyBuffers::new();
    buffers.begin_layer_cache(batch.cell_count);
    buffers.audit_enabled = true;
    batch.solar_cloud_base_light_uncached(
        0,
        0,
        0.0,
        0.0,
        0.0,
        batch.lat0,
        0.0,
        0.0,
        0.0,
        1.0,
        HIGH,
        base_m,
        base_m + 1000.0,
        0.8,
        0.2,
        0.0,
        0.0,
        slope.atan(),
        90.0,
        None,
        None,
        &mut buffers,
    )
}

#[test]
fn incoming_solar_ray_checks_the_height_minimum_between_nodes() {
    let mut grid = vec![0.0; 24 * GRID_FIELDS];
    grid[3 * GRID_FIELDS + TERRAIN_ELEVATION] = 260.0;
    let batch = solar_test_batch(&grid, 0.0, 0.25);
    let trace = solar_test_trace(&batch, 1000.0, -0.015);
    assert!(!trace.geometry_reachable);
}

#[test]
fn incoming_cloud_integral_does_not_skip_repeated_cells_or_overweight_the_last_step() {
    // The constant cloud slab encloses the complete ray for both grid sizes.
    // Its optical depth must depend on traversed distance, not node/cell count.
    let run = |spacing, cells| {
        let mut grid = vec![0.0; cells * GRID_FIELDS];
        for cell in grid.chunks_exact_mut(GRID_FIELDS) {
            cell[MID] = 0.5;
            cell[MID_BLOCKER_OPACITY] = 0.5;
            cell[MID_BASE] = 100.0;
            cell[MID_TOP] = 40000.0;
        }
        let mut batch = solar_test_batch(&grid, 0.0, spacing);
        batch.radius_km = 3.0;
        solar_test_trace(&batch, 5000.0, 0.0)
    };
    let fine = run(0.25, 40);
    let coarse = run(1.0, 12);
    assert!(
        (fine.audit.external_tau - coarse.audit.external_tau).abs() < 1e-5,
        "fine={} coarse={}",
        fine.audit.external_tau,
        coarse.audit.external_tau
    );
}

#[test]
fn observer_radius_includes_all_resolved_high_latitude_cells() {
    let grid = vec![0.0; 81 * GRID_FIELDS];
    let batch = solar_test_batch(&grid, 85.0, 0.25);
    let mut buffers = SkyBuffers::new();
    batch.ensure_observer_geometry(&mut buffers, 0, 85.0, 10.0);
    let expected: Vec<usize> = (0..81)
        .filter(|col| {
            let east = (*col as f32 * batch.spacing - 10.0) * 111.320 * 85.0f32.to_radians().cos();
            east.abs() <= batch.radius_km
        })
        .collect();
    assert_eq!(
        buffers
            .observer_geometry
            .iter()
            .map(|g| g.cell)
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn observer_geometry_accepts_equivalent_dateline_longitudes() {
    let grid = vec![0.0; 9 * GRID_FIELDS];
    let mut batch = solar_test_batch(&grid, 0.0, 0.25);
    batch.lon0 = 179.0;
    let mut west = SkyBuffers::new();
    let mut east = SkyBuffers::new();
    batch.ensure_observer_geometry(&mut west, 0, 0.0, -179.75);
    batch.ensure_observer_geometry(&mut east, 0, 0.0, 180.25);
    assert_eq!(west.observer_cell, east.observer_cell);
    let signature = |buffers: &SkyBuffers| {
        buffers
            .observer_geometry
            .iter()
            .map(|g| (g.cell, g.distance_km.to_bits(), g.bearing_deg.to_bits()))
            .collect::<Vec<_>>()
    };
    assert_eq!(signature(&west), signature(&east));
}

#[test]
fn high_latitude_observer_templates_include_the_same_radius_as_scalar_geometry() {
    let grid = vec![0.0; 81 * GRID_FIELDS];
    let mut batch = solar_test_batch(&grid, 85.0, 0.25);
    let observers: Vec<f32> = (0..128).flat_map(|_| [85.0, 10.0, 0.0]).collect();
    batch.observer_geometry_templates =
        ObserverGeometryTemplates::build(&observers, 128, 1, 81, 85.0, 0.0, 0.25, 200.0);
    assert!(batch.observer_geometry_templates.is_some());
    let mut buffers = SkyBuffers::new();
    batch.ensure_observer_geometry(&mut buffers, 0, 85.0, 10.0);
    assert_eq!(buffers.observer_geometry.len(), 81);
}

#[test]
fn periodic_grid_seam_preserves_neighbor_cells_and_interpolation() {
    let grid = vec![0.0; 1440 * GRID_FIELDS];
    let mut batch = solar_test_batch(&grid, 0.0, 0.25);
    batch.lon0 = -180.0;
    assert_eq!(
        cell_for_point(0.0, 179.9, 0.0, -180.0, 0.25, 1, 1440),
        Some(0)
    );
    let weights = batch.cloud_horizontal_weights(0.0, 179.875).unwrap();
    assert_eq!(weights[0], (1439, 0.5));
    assert_eq!(weights[1], (0, 0.5));
    let mut buffers = SkyBuffers::new();
    batch.ensure_observer_geometry(&mut buffers, 0, 0.0, 179.75);
    assert!(buffers
        .observer_geometry
        .iter()
        .any(|g| g.cell == 0 && g.distance_km < 30.0));
    assert!(buffers
        .observer_geometry
        .iter()
        .any(|g| g.cell == 1438 && g.distance_km < 30.0));
    for row in &buffers.observer_geometry_rows {
        for (offset, g) in buffers.observer_geometry[row.start..row.end]
            .iter()
            .enumerate()
        {
            assert_eq!(g.cell, row.first_col + offset);
        }
    }
}

#[test]
fn atmospheric_path_geometry_remains_resolved_near_the_pole() {
    for latitude in [89.9, 89.99, 89.999, 90.0, -89.999] {
        for bearing in [0.0, 45.0, 90.0, 180.0, 270.0] {
            for distance in [1.0, 10.0, 200.0] {
                let actual =
                    DestinationPathGeometry::new(latitude, 10.0, bearing).target_point(distance);
                let expected =
                    TerrainPathGeometry::new(latitude, 10.0, bearing).target_point(distance as f64);
                let north = (actual.0 - expected.0) * 111.0;
                let east = ((actual.1 - expected.1 + 180.0).rem_euclid(360.0) - 180.0)
                    * 111.0
                    * expected.0.to_radians().cos();
                assert!(north.hypot(east) < 0.01,
                    "lat={latitude} bearing={bearing} distance={distance} actual={actual:?} expected={expected:?}");
            }
        }
    }
}

fn light_signature(light: SolarCloudBaseLight) -> [f32; 11] {
    [
        light.cloud_transmission,
        if light.geometry_reachable { 1.0 } else { 0.0 },
        light.path_cloud_transmission_before_target_self,
        light.aerosol_optical_depth,
        light.target_deck_connected,
        light.target_deck_attenuated_fraction,
        light.cloud_optical_depth,
        light.peak_blocking,
        light.clear_gap_count,
        light.audit.external_tau,
        light.audit.target_self_tau,
    ]
}

#[test]
fn incoming_multilayer_scalar_and_cached_paths_agree_across_geometry_and_weather() {
    for latitude in [0.0, 60.0, 85.0] {
        let cells = 32;
        let mut grid = vec![0.0; 2 * cells * GRID_FIELDS];
        for (index, cell) in grid.chunks_exact_mut(GRID_FIELDS).enumerate() {
            cell[MID] = if index % 3 == 0 { 0.0 } else { 0.5 };
            cell[MID_BLOCKER_OPACITY] = 0.6;
            cell[MID_BASE] = 100.0;
            cell[MID_TOP] = 12000.0;
            cell[TERRAIN_ELEVATION] = if index == cells + 1 { 3000.0 } else { -200.0 };
        }
        let mut batch = solar_test_batch(&grid, latitude, 0.25);
        batch.cell_count = cells;
        batch.cols = cells;
        batch.time_count = 2;
        let clouds = [7000.0, 4000.0, 1000.0].map(|base_m| CloudLayerSample {
            amount: 0.8,
            opacity: 0.2,
            material_quality: 1.0,
            base_m,
            top_m: base_m + 1000.0,
        });
        let mut cached = SkyBuffers::new();
        cached.audit_enabled = true;
        for (weight, slope) in [(0.0f32, 0.0f32), (1.0, -0.015), (0.5, 0.005), (0.0, 0.0)] {
            let key = LayerCacheKey {
                left: 0,
                right: 1,
                weight_bits: weight.to_bits(),
                left_seconds_bits: 0,
                right_seconds_bits: 0,
            };
            cached.begin_layer_cache_with_key(cells, Some(key));
            cached.begin_horizontal_path_cache();
            let actual = batch.solar_cloud_base_lights_uncached(
                0,
                1,
                weight,
                0.0,
                0.0,
                latitude,
                0.0,
                0.0,
                0.0,
                1.0,
                [true; 3],
                clouds,
                [0.0; 3],
                0.0,
                slope.atan(),
                90.0,
                None,
                &mut cached,
            );
            for layer in 0..3 {
                let mut fresh = SkyBuffers::new();
                fresh.audit_enabled = true;
                fresh.begin_layer_cache_with_key(cells, Some(key));
                let expected = batch.solar_cloud_base_light_uncached(
                    0,
                    1,
                    weight,
                    0.0,
                    0.0,
                    latitude,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    layer,
                    clouds[layer].base_m,
                    clouds[layer].top_m,
                    0.8,
                    0.2,
                    0.0,
                    0.0,
                    slope.atan(),
                    90.0,
                    None,
                    Some(CloudLayerSample::default()),
                    &mut fresh,
                );
                for (a, e) in light_signature(actual[layer])
                    .into_iter()
                    .zip(light_signature(expected))
                {
                    assert!(
                        (a - e).abs() < 1e-6,
                        "latitude={latitude} weight={weight} layer={layer} actual={a} expected={e}"
                    );
                }
            }
        }
    }
}

#[test]
fn terrain_geometry_cache_reuses_crossings_without_reusing_weather_heights() {
    let cells = 8;
    let mut grid = vec![0.0; 2 * cells * GRID_FIELDS];
    grid[(cells + 1) * GRID_FIELDS + TERRAIN_ELEVATION] = 3000.0;
    let mut batch = solar_test_batch(&grid, 60.0, 0.25);
    batch.cell_count = cells;
    batch.cols = cells;
    batch.time_count = 2;
    let mut buffers = SkyBuffers::new();
    let mut scratch_ptr = None;
    for weight in [0.0f32, 1.0, 0.0] {
        let key = LayerCacheKey {
            left: 0,
            right: 1,
            weight_bits: weight.to_bits(),
            left_seconds_bits: 0,
            right_seconds_bits: 0,
        };
        buffers.begin_layer_cache_with_key(cells, Some(key));
        let required = batch.solar_terrain_required_base_m(
            0,
            1,
            weight,
            60.0,
            0.0,
            90.0,
            400.0,
            0.0,
            None,
            &mut buffers,
        );
        assert_eq!(required > 2000.0, weight == 1.0);
        assert!(!buffers.terrain_crossings_scratch.is_empty());
        let ptr = buffers.terrain_crossings_scratch.as_ptr();
        assert_eq!(*scratch_ptr.get_or_insert(ptr), ptr);
    }
}

#[test]
fn empty_aerosol_return_paths_keep_terrain_veto_without_building_quadrature_nodes() {
    let mut grid = vec![0.0; 8 * GRID_FIELDS];
    grid[GRID_FIELDS + TERRAIN_ELEVATION] = 2000.0;
    let batch = solar_test_batch(&grid, 0.0, 0.25);
    let mut buffers = SkyBuffers::new();
    buffers.begin_layer_cache(8);
    buffers.aerosol_empty = true;
    for (base, blocked) in [(1000.0, true), (10000.0, false)] {
        let path = batch.observer_cloud_base_aerosol_optical_depth(
            0,
            0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            55.6,
            90.0,
            base,
            HIGH,
            false,
            &mut buffers,
        );
        assert_eq!(path.terrain_blocked, blocked);
        assert_eq!(path.optical_depth, 0.0);
        assert_eq!(path.cloud_transmission, if blocked { 0.0 } else { 1.0 });
        assert!(buffers.observer_horizontal_path.is_empty());
    }
}

#[test]
fn three_hour_ec_bracket_conserves_span_in_temporal_cache_key() {
    let key = temporal_cache_key(0, 1, 0.25, 2700.0, 8100.0, *TEMPORAL_CACHE_MODE);
    let (w, l, r) = temporal_cache_inputs(key);
    assert_eq!(l + r, 10800.0);
    assert!((l - 2700.0).abs() <= 60.0);
    assert!((w - l / 10800.0).abs() < 1e-6);
}

#[test]
fn anti_solar_clouds_produce_visible_and_burnable_glow() {
    // Observer at lon=1.0, sun at azimuth=90 (east); cloud at lon=0.5 (west,
    // 180 deg opposite the sun) represents classic anti-solar glow (反霞).
    let mut grid = vec![0.0; 9 * GRID_FIELDS];
    let west = 2 * GRID_FIELDS;
    grid[west + HIGH] = 0.8;
    grid[west + HIGH_BLOCKER_OPACITY] = 0.4;
    grid[west + HIGH_MATERIAL] = 0.9;
    grid[west + HIGH_BASE] = 8000.0;
    grid[west + HIGH_TOP] = 10000.0;
    let observers = [0.0, 1.0, 0.0];
    let mut samples = [0.0; SAMPLE_FIELDS];
    samples[0] = -0.5;
    samples[1] = 90.0;
    samples[SAMPLE_VALID] = 1.0;
    let batch = Batch {
        grid: &grid,
        aerosol_profiles: &[],
        time_count: 1,
        cell_count: 9,
        observers: &observers,
        samples: &samples,
        step_count: 1,
        rows: 1,
        cols: 9,
        lat0: 0.0,
        lon0: 0.0,
        spacing: 0.25,
        radius_km: 200.0,
        observer_geometry_templates: None,
        solar_cloud_model: SolarCloudTransmissionModel::configured(),
    };
    let mut buffers = SkyBuffers::new();
    let mut out = vec![0.0; OUTPUT_FIELDS];
    batch.assess_observer_sky_v2(0, &mut out, &mut buffers);
    assert!(
        view(&out, HIGH) > 0.0,
        "anti-solar high cloud should be visible"
    );
    assert!(
        burn(&out, HIGH) > 0.0,
        "anti-solar high cloud should be burnable"
    );
}

#[test]
fn distant_anti_solar_clouds_survive_candidate_selection_in_all_directions() {
    let side = 13;
    let observers = [0.0, 0.0, 0.0];
    for (azimuth, row, col) in [(0.0, 2, 6), (90.0, 6, 2), (180.0, 10, 6), (270.0, 6, 10)] {
        let mut grid = vec![0.0; side * side * GRID_FIELDS];
        let cloud = &mut grid[(row * side + col) * GRID_FIELDS..][..GRID_FIELDS];
        cloud[HIGH] = 0.8;
        cloud[HIGH_BLOCKER_OPACITY] = 0.4;
        cloud[HIGH_MATERIAL] = 0.9;
        cloud[HIGH_BASE] = 8000.0;
        cloud[HIGH_TOP] = 10000.0;
        let mut samples = [0.0; SAMPLE_FIELDS];
        samples[0] = -0.5;
        samples[1] = azimuth;
        samples[SAMPLE_VALID] = 1.0;
        let batch = Batch {
            grid: &grid,
            aerosol_profiles: &[],
            time_count: 1,
            cell_count: side * side,
            observers: &observers,
            samples: &samples,
            step_count: 1,
            rows: side,
            cols: side,
            lat0: -1.5,
            lon0: -1.5,
            spacing: 0.25,
            radius_km: 200.0,
            observer_geometry_templates: None,
        solar_cloud_model: SolarCloudTransmissionModel::configured(),
        };
        for fused in [false, true] {
            let mut buffers = SkyBuffers::new();
            buffers.unified_projection_sort_enabled = fused;
            let mut output = vec![0.0; OUTPUT_FIELDS];
            batch.assess_observer_sky_v2(0, &mut output, &mut buffers);
            assert!(
                view(&output, HIGH) > 0.0,
                "distant anti-solar cloud culled at azimuth={azimuth}, fused={fused}"
            );
            assert!(
                burn(&output, HIGH) > 0.0,
                "distant anti-solar cloud unlit at azimuth={azimuth}, fused={fused}"
            );
        }
    }
}

#[test]
fn anti_solar_meridian_crossing_wraps_azimuth_without_clipping() {
    // A cloud centered at +180 deg (directly opposite the sun) must cover the
    // same angular solid angle as an identical anti-solar cloud at +140 deg.
    let footprint_seam = angular_cloud_footprint(270.0, 90.0, 50.0, 6000.0, 9000.0, 0.25, 0.0);
    let footprint_mid = angular_cloud_footprint(230.0, 90.0, 50.0, 6000.0, 9000.0, 0.25, 0.0);
    let mut seam_area = 0.0f32;
    for_each_angular_cloud_rect_precomputed(
        footprint_seam,
        270.0,
        90.0,
        50.0,
        6000.0,
        0.25,
        0.0,
        |_, rect| seam_area += rect.area(),
    );
    let mut mid_area = 0.0f32;
    for_each_angular_cloud_rect_precomputed(
        footprint_mid,
        230.0,
        90.0,
        50.0,
        6000.0,
        0.25,
        0.0,
        |_, rect| mid_area += rect.area(),
    );
    assert!(
        (seam_area - mid_area).abs() < 1e-4,
        "anti-solar seam cloud lost area: seam={seam_area} mid={mid_area}"
    );
}

#[test]
fn incoming_block_risk_uses_unsaturated_full_sky_area() {
    let forward_reference =
        VIEW_AZIMUTH_EFFECTIVE_BINS * (VIEW_ELEVATION_BINS as f32).to_radians().sin();
    let view = forward_reference * 1.25;
    let blocked = forward_reference * 0.25;
    assert!((angular_incoming_block_risk(view, blocked) - 0.2).abs() < 1e-6);
    assert_eq!(angular_incoming_block_risk(view, 0.0), 0.0);
    assert_eq!(angular_incoming_block_risk(0.0, blocked), 0.0);
}

#[test]
fn rayleigh_reddening_damps_high_sun_daylight_clouds_and_vividness() {
    let grid = high_cloud_grid(2, 6000.0, 9000.0, 0.4);
    let sunset = checked_frame(&grid, -0.5, 200.0);
    let high_sun = checked_frame(&grid, 7.5, 200.0);
    let sunset_load = sunset[VIEW_DIAGNOSTIC_OFFSET + 2];
    let high_sun_load = high_sun[VIEW_DIAGNOSTIC_OFFSET + 2];
    assert!(
        sunset_load > high_sun_load * 2.0,
        "sunset load ({sunset_load}) should greatly exceed high-sun daylight load ({high_sun_load})"
    );
    assert!(
        sunset[4] > high_sun[4],
        "sunset vividness ({}) should exceed high-sun vividness ({})",
        sunset[4],
        high_sun[4]
    );
    // In clean air (AOD = 0), high-sun Rayleigh damping must not pollute
    // incoming_aod_illumination_factor (incoming_load / material_load).
    let high_sun_mat = high_sun[VIEW_DIAGNOSTIC_OFFSET + 3];
    let high_sun_inc = high_sun[VIEW_DIAGNOSTIC_OFFSET + 19];
    assert!(
        high_sun_mat > 0.0 && (high_sun_inc / high_sun_mat - 1.0).abs() < 1e-5,
        "clean-air incoming AOD factor polluted at high sun: inc={high_sun_inc} mat={high_sun_mat}"
    );
}

#[test]
fn material_reference_cap_prevents_high_quality_clouds_subsidizing_low_quality_clouds() {
    let mut grid = vec![0.0; 6 * GRID_FIELDS];
    let a = 2 * GRID_FIELDS;
    grid[a + HIGH] = 0.8;
    grid[a + HIGH_BLOCKER_OPACITY] = 0.4;
    grid[a + HIGH_MATERIAL] = 0.98;
    grid[a + HIGH_BASE] = 7000.0;
    grid[a + HIGH_TOP] = 9000.0;
    let frame = checked_frame(&grid, -0.1, 200.0);
    let burn_area = frame[VIEW_DIAGNOSTIC_OFFSET + 1];
    let material_load = frame[VIEW_DIAGNOSTIC_OFFSET + 3];
    let effective_material = material_load / (2.5 * burn_area.max(1e-6));
    assert!(
        effective_material <= MATERIAL_REFERENCE_QUALITY + 1e-4,
        "effective material ({effective_material}) should be capped at 0.72 per cloud"
    );
}

#[test]
fn saturated_all_sky_area_does_not_apply_a_second_incoming_cloud_penalty() {
    let cells = 81;
    let mut grid = vec![0.0; cells * GRID_FIELDS];
    for column in grid.chunks_exact_mut(GRID_FIELDS) {
        column[HIGH] = 1.0;
        column[HIGH_BLOCKER_OPACITY] = 1.0;
        column[HIGH_MATERIAL] = 0.9;
        column[HIGH_BASE] = 6000.0;
        column[HIGH_TOP] = 6100.0;
        column[VISIBILITY] = 20_000.0;
    }
    let observers = [1.0, 1.0, 0.0];
    let samples = [0.0, 90.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let batch = Batch {
        grid: &grid,
        aerosol_profiles: &[],
        time_count: 1,
        cell_count: cells,
        observers: &observers,
        samples: &samples,
        step_count: 1,
        rows: 9,
        cols: 9,
        lat0: 0.0,
        lon0: 0.0,
        spacing: 0.25,
        radius_km: 200.0,
        observer_geometry_templates: None,
        solar_cloud_model: SolarCloudTransmissionModel::configured(),
    };
    for fused in [true, false] {
        let mut buffers = SkyBuffers::new();
        buffers.unified_projection_sort_enabled = fused;
        let mut out = [0.0; OUTPUT_FIELDS];
        batch.assess_observer_sky_v2(0, &mut out, &mut buffers);
        assert_eq!(out[VIEW_DIAGNOSTIC_OFFSET], 1.0);
        assert!(out[VIEW_DIAGNOSTIC_OFFSET + 1] > 0.5);
        let row = crate::quality::ledger_row(&out, &samples, 0.0);
        let raytraced = crate::native::quality::score_instant(&row, true, false);
        let proxy_capped = crate::native::quality::score_instant(&row, true, true);
        assert!((raytraced[6] - f64::from(out[44])).abs() < 1e-6);
        assert!(proxy_capped[6] <= raytraced[6] + 1e-6);
        assert!(proxy_capped[0] <= raytraced[0] + 1e-6);
        let mut audit = PathAuditSummary::default();
        batch.assess_observer_sky_v2_with_audit(0, &mut out, &mut buffers, &mut audit);
        assert!(
            audit.pb_decomposition_error.abs() < 1e-5,
            "saturated sky self-loss decomposition: {}",
            audit.pb_decomposition_error
        );
    }
}

#[test]
fn identical_stationary_frames_preserve_real_cloud_gaps_at_every_interpolation_weight() {
    for cloud_family in [HIGH, LOW] {
        let mut grid = vec![0.0; 2 * 60 * GRID_FIELDS];
        for frame in grid.chunks_exact_mut(60 * GRID_FIELDS) {
            for (cell, column) in frame.chunks_exact_mut(GRID_FIELDS).enumerate() {
                column[VISIBILITY] = 20_000.0;
                if (1..=25).contains(&cell) && cell != 2 {
                    let (material, opacity, base, top, height) = if cloud_family == HIGH {
                        (
                            HIGH_MATERIAL,
                            HIGH_BLOCKER_OPACITY,
                            HIGH_BASE,
                            HIGH_TOP,
                            5000.0,
                        )
                    } else {
                        (LOW_MATERIAL, LOW_BLOCKER_OPACITY, LOW_BASE, LOW_TOP, 1500.0)
                    };
                    column[cloud_family] = 0.8;
                    column[material] = 0.9;
                    column[opacity] = 0.4;
                    column[base] = height;
                    column[top] = height + 600.0;
                }
            }
        }
        let observers = [0.0, 0.0, 0.0];
        let mut reference: Option<[f32; OUTPUT_FIELDS]> = None;
        for weight in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let samples = [
                -1.0,
                90.0,
                0.0,
                1.0,
                weight,
                0.0,
                1.0,
                weight * 3600.0,
                (1.0 - weight) * 3600.0,
            ];
            let batch = Batch {
                grid: &grid,
                aerosol_profiles: &[],
                time_count: 2,
                cell_count: 60,
                observers: &observers,
                samples: &samples,
                step_count: 1,
                rows: 1,
                cols: 60,
                lat0: 0.0,
                lon0: 0.0,
                spacing: 0.25,
                radius_km: 200.0,
                observer_geometry_templates: None,
        solar_cloud_model: SolarCloudTransmissionModel::configured(),
            };
            for fused in [true, false] {
                let mut buffers = SkyBuffers::new();
                buffers.unified_projection_sort_enabled = fused;
                let mut out = [0.0; OUTPUT_FIELDS];
                batch.assess_observer_sky_v2(0, &mut out, &mut buffers);
                if let Some(expected) = reference {
                    for (field, (&a, &b)) in out.iter().zip(&expected).enumerate() {
                        assert!(
                            (a - b).abs() < 1e-5,
                            "family={cloud_family} weight={weight} field={field}: {a} != {b}"
                        );
                    }
                } else {
                    assert!(
                        out[44] > 0.002,
                        "family={cloud_family} weight={weight} out[44]={}",
                        out[44]
                    );
                    reference = Some(out);
                }
            }
        }
    }
}
