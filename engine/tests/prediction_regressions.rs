use firesky_engine::native::{cloud, derivation, gfs, quality};
use quality::{Mode, Options, Quality, Row};

fn options(mode: Mode, local_columns: bool) -> Options {
    Options {
        mode,
        apply_duration: true,
        local_columns,
        score_ceiling: false,
        apply_blocker_cap: false,
        radius_km: 200.0,
    }
}

fn cloud_row(offset: f64) -> Row {
    [
        0.8, 0.5, 0.9, 0.9, 0.9, 0.0, 1.0, 0.8, offset, 0.1, 0.8, 0.5, 0.9, 0.9, 0.9, 1.0, 2.5, 1.0,
    ]
}

fn metric(result: &Quality, name: &str) -> f64 {
    result.values[quality::FIELDS
        .iter()
        .position(|&field| field == name)
        .unwrap()]
}

#[test]
fn invalid_samples_do_not_concatenate_separate_event_windows() {
    for mode in [Mode::Scalar, Mode::Regional] {
        for reversed in [false, true] {
            let mut rows: Vec<_> = (0..17)
                .map(|i| {
                    let mut row = cloud_row(f64::from(i) * 5.0);
                    row[17] = f64::from([0, 1, 8, 9, 15, 16].contains(&i));
                    row
                })
                .collect();
            if reversed {
                rows.reverse();
            }
            let reference: Vec<_> = rows
                .iter()
                .map(|row| {
                    let mut row = *row;
                    if row[17] == 0.0 {
                        row[1..5].fill(0.0);
                        row[17] = 1.0;
                    }
                    row
                })
                .collect();
            let actual = quality::score(&rows, options(mode, false), None).unwrap();
            let expected = quality::score(&reference, options(mode, false), None).unwrap();
            assert_eq!(metric(&actual, "duration_minutes"), 25.0);
            assert_eq!(metric(&actual, "duration_window_minutes"), 10.0);
            assert!((actual.index() - expected.index()).abs() < 1e-12);
        }
    }
}

#[test]
fn contiguous_valid_period_does_not_shorten_local_duration() {
    let rows: Vec<_> = (0..5)
        .map(|i| {
            let mut row = cloud_row(f64::from(i) * 5.0);
            row[17] = f64::from((1..=3).contains(&i));
            row
        })
        .collect();
    for mode in [Mode::Scalar, Mode::Regional] {
        let result = quality::score(&rows, options(mode, true), None).unwrap();
        assert_eq!(metric(&result, "duration_minutes"), 15.0);
        assert!((metric(&result, "observer_column_quality_index") - result.index()).abs() < 1e-12);
    }
}

#[test]
fn separated_valid_samples_keep_original_local_duration() {
    let rows: Vec<_> = (0..5)
        .map(|i| {
            let mut row = cloud_row(f64::from(i) * 5.0);
            row[17] = f64::from(i == 0 || i == 4);
            row
        })
        .collect();
    for mode in [Mode::Scalar, Mode::Regional] {
        let result = quality::score(&rows, options(mode, true), None).unwrap();
        assert_eq!(metric(&result, "duration_minutes"), 5.0);
        assert!((metric(&result, "observer_column_quality_index") - result.index()).abs() < 1e-12);
    }
}

#[test]
fn single_valid_endpoint_keeps_its_original_half_interval() {
    let rows: Vec<_> = (0..5)
        .map(|i| {
            let mut row = cloud_row(f64::from(i) * 5.0);
            row[17] = f64::from(i == 0);
            row
        })
        .collect();
    for mode in [Mode::Scalar, Mode::Regional] {
        let result = quality::score(&rows, options(mode, true), None).unwrap();
        assert_eq!(metric(&result, "duration_minutes"), 2.5);
        assert!((metric(&result, "observer_column_quality_index") - result.index()).abs() < 1e-12);
    }
}

#[test]
fn invalid_samples_do_not_enter_statistics_aod_or_local_peak() {
    let rows: Vec<_> = (0..5)
        .map(|i| {
            let mut row = cloud_row(f64::from(i) * 5.0);
            row[17] = f64::from((1..=3).contains(&i));
            if row[17] == 0.0 {
                row[..5].copy_from_slice(&[1.0, 1.0, 2.5, 2.5, 2.5]);
                row[10..15].copy_from_slice(&[1.0, 1.0, 2.5, 2.5, 2.5]);
                row[7] = 1.0;
                row[9] = 99.0;
            }
            row
        })
        .collect();
    let expected_peak = quality::score_instant(&cloud_row(5.0), true, false)[0];
    for mode in [Mode::Scalar, Mode::Regional] {
        let result = quality::score(&rows, options(mode, true), None).unwrap();
        assert!((metric(&result, "local_aod550") - 0.1).abs() < 1e-12);
        assert!((metric(&result, "brightness_color") - 0.8).abs() < 1e-12);
        assert_eq!(metric(&result, "burnable_cloud_coverage_peak"), 0.5);
        assert_eq!(
            metric(&result, "observer_local_burnable_cloud_field_amount_peak"),
            0.5
        );
        assert!((metric(&result, "observer_column_quality_peak") - expected_peak).abs() < 1e-12);
    }
}

#[test]
fn local_time_axis_keeps_explicit_weather_gates_aligned() {
    let rows: Vec<_> = (0..5)
        .map(|i| {
            let mut row = cloud_row(f64::from(i) * 5.0);
            row[17] = f64::from((1..=3).contains(&i));
            row
        })
        .collect();
    for mode in [Mode::Scalar, Mode::Regional] {
        let result = quality::score_with_weather_gates(
            &rows,
            options(mode, true),
            None,
            Some(&[0.8, 0.7, 0.01, 0.9, 1.0]),
        )
        .unwrap();
        assert_eq!(metric(&result, "duration_minutes"), 10.0);
        assert!((metric(&result, "observer_column_quality_index") - result.index()).abs() < 1e-12);
    }
}

#[test]
fn fully_valid_local_and_forward_columns_agree() {
    let rows: Vec<_> = (0..5).map(|i| cloud_row(f64::from(i) * 5.0)).collect();
    for mode in [Mode::Scalar, Mode::Regional] {
        for apply_duration in [false, true] {
            let mut opts = options(mode, true);
            opts.apply_duration = apply_duration;
            let result = quality::score(&rows, opts, None).unwrap();
            assert!(
                (metric(&result, "observer_column_quality_index") - result.index()).abs() < 1e-12
            );
        }
    }
}

fn aggregate_grid(family: usize, average: bool) -> gfs::GfsGrid {
    let mut grid = gfs::GfsGrid::new(vec![30.0], vec![100.0]);
    grid.insert(("surface".into(), 0, "orog".into()), vec![0.0])
        .unwrap();
    for (level, height) in [(300, 9200.0), (500, 5650.0), (850, 1500.0)] {
        for (name, value) in [("gh", height), ("r", 95.0), ("t", 265.0)] {
            grid.insert(("isobaricInhPa".into(), level, name.into()), vec![value])
                .unwrap();
        }
    }
    let kind = ["highCloudLayer", "middleCloudLayer", "lowCloudLayer"][family];
    let name = if average {
        ["avg_hcc", "avg_mcc", "avg_lcc"][family]
    } else {
        ["hcc", "mcc", "lcc"][family]
    };
    grid.insert((kind.into(), 0, name.into()), vec![80.0])
        .unwrap();
    grid
}

fn assert_aggregate_profile(family: usize) {
    let raw = derivation::RawGrid::from_gfs(&aggregate_grid(family, false)).unwrap();
    assert_eq!(raw.semantics[family], 1);
    let derived = derivation::derive(&raw).unwrap();
    let profile = &derived.profiles[family];
    assert!((derived.columns[0][family] - 0.8).abs() < 1e-6);
    assert_eq!(profile[6], 80.0);
    assert!((profile[13] - 0.8).abs() < 1e-6);
    let effective = cloud::effective_profile(profile);
    assert!((effective[0] - derived.columns[0][family]).abs() < 1e-6);
    assert!(effective[2] > 0.0);
}

#[test]
fn middle_aggregate_fallback_is_retained_in_pressure_profile() {
    assert_aggregate_profile(1);
}

#[test]
fn low_aggregate_fallback_is_retained_in_pressure_profile() {
    assert_aggregate_profile(2);
}

#[test]
fn high_aggregate_fallback_remains_consistent_with_pressure_profile() {
    assert_aggregate_profile(0);
}

#[test]
fn explicit_zero_pressure_fraction_overrides_aggregate_fallback() {
    for family in 0..3 {
        let mut grid = aggregate_grid(family, false);
        for level in [300, 500, 850] {
            grid.insert(("isobaricInhPa".into(), level, "tcc".into()), vec![0.0])
                .unwrap();
        }
        let derived = derivation::derive(&derivation::RawGrid::from_gfs(&grid).unwrap()).unwrap();
        assert_eq!(derived.columns[0][family], 0.0);
        assert_eq!(cloud::effective_profile(&derived.profiles[family])[0], 0.0);
    }
}

#[test]
fn averaged_middle_and_low_aggregates_do_not_create_instantaneous_clouds() {
    for family in [1, 2] {
        let raw = derivation::RawGrid::from_gfs(&aggregate_grid(family, true)).unwrap();
        assert_eq!(raw.semantics[family], 2);
        let derived = derivation::derive(&raw).unwrap();
        assert_eq!(derived.columns[0][family], 0.0);
        assert!(derived.profiles[family][6].is_nan());
        assert_eq!(cloud::effective_profile(&derived.profiles[family])[0], 0.0);
    }
}
