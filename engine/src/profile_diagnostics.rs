//! Observer-column sampling and material/geometry diagnostics.

use crate::native::profile_diagnostics::{self as native, Stencil};
use crate::tensor_bundle::{BundleWriter, ProfileTensor, MAX_BUNDLE_BYTES};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Instant;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Params {
    profiles: Vec<Vec<Vec<[Option<f32>; 24]>>>,
    aggregates: Vec<Vec<[Option<f32>; 7]>>,
    #[serde(default)]
    families: Option<Vec<Vec<Vec<u8>>>>,
    #[serde(default)]
    pressure_levels: Vec<f32>,
    points: Vec<[f32; 2]>,
    samples: Vec<[f32; 9]>,
    origin: [f32; 2],
    spacing: f32,
    rows: usize,
    cols: usize,
    #[serde(default)]
    average_envelope: bool,
    #[serde(default)]
    include_sampled: bool,
}

pub fn execute(params: Params) -> Result<Value, String> {
    let levels = params
        .profiles
        .first()
        .and_then(|f| f.first())
        .map_or(0, Vec::len);
    let pressure_levels = if params.pressure_levels.len() == levels {
        params.pressure_levels.clone()
    } else {
        params
            .profiles
            .first()
            .and_then(|f| f.first())
            .into_iter()
            .flatten()
            .map(|row| row[14].unwrap_or(f32::NAN))
            .collect()
    };
    let cells = params
        .rows
        .checked_mul(params.cols)
        .ok_or("grid size overflow")?;
    let frames = params.profiles.len();
    if frames == 0
        || frames > 64
        || cells == 0
        || cells > 4096
        || levels == 0
        || levels > 256
        || pressure_levels.iter().any(|v| !v.is_finite() || *v <= 0.0)
        || frames.saturating_mul(cells).saturating_mul(levels).saturating_mul(24) > 65536
        || params.points.is_empty()
        || params.points.len() > 4096
        || params.points.len().saturating_mul(levels).saturating_mul(24) > 65536
        || params.samples.len() != params.points.len()
        || params.samples.iter().flatten().any(|v| !v.is_finite())
        || params.aggregates.len() != frames
        || params
            .profiles
            .iter()
            .any(|frame| frame.len() != cells || frame.iter().any(|cell| cell.len() != levels))
        || params.aggregates.iter().any(|frame| frame.len() != cells)
        || params.families.as_ref().is_some_and(|fam| {
            fam.len() != frames
                || fam.iter().any(|frame| {
                    frame.len() != cells
                        || frame
                            .iter()
                            .any(|cell| cell.len() != levels || cell.iter().any(|&v| v > 2))
                })
        })
    {
        return Err("invalid profile diagnostic shapes or bounded sample count".into());
    }
    let profiles: Vec<Vec<[f32; 24]>> = params
        .profiles
        .into_iter()
        .map(|frame| {
            frame
                .into_iter()
                .flatten()
                .map(|row| row.map(|v| v.unwrap_or(f32::NAN)))
                .collect()
        })
        .collect();
    let aggregates: Vec<Vec<[f32; 7]>> = params
        .aggregates
        .into_iter()
        .map(|frame| {
            frame
                .into_iter()
                .map(|row| row.map(|v| v.unwrap_or(f32::NAN)))
                .collect()
        })
        .collect();
    let mut output = Vec::with_capacity(params.points.len());
    let mut sampled = Vec::new();
    let mut sampled_aggregates = Vec::new();
    for (point, sample) in params.points.iter().zip(&params.samples) {
        let stencil = Stencil::new_bounded(
            *point,
            params.origin,
            params.spacing,
            params.rows,
            params.cols,
        )?;
        let left = frame_index(sample[2], frames);
        let right = frame_index(sample[3], frames);
        let mut profile = vec![[0.0; 24]; levels];
        stencil.sample_with_missing(
            sample[4],
            profile.as_flattened_mut(),
            f32::NAN,
            |second, cell, field| {
                profiles[if second { right } else { left }][cell * levels + field / 24][field % 24]
            },
        )?;
        let mut aggregate = [0.0; 7];
        stencil.sample_with(sample[4], &mut aggregate, |second, cell, field| {
            aggregates[if second { right } else { left }][cell][field]
        })?;
        let sampled_families = params
            .families
            .as_ref()
            .map(|fam| {
                let mut col = vec![0u8; levels];
                stencil.sample_family_column(
                    sample[4],
                    levels,
                    &mut col,
                    |second, cell, level_idx| {
                        profiles[if second { right } else { left }][cell * levels + level_idx]
                    },
                    |second, cell, level_idx| {
                        fam[if second { right } else { left }][cell][level_idx]
                    },
                )?;
                Ok::<_, String>(col)
            })
            .transpose()?;
        output.push(native::diagnose_with_families(
            &profile,
            &pressure_levels,
            sampled_families.as_deref(),
            aggregate,
            params.average_envelope,
        )?);
        if params.include_sampled {
            sampled.push(profile);
            sampled_aggregates.push(aggregate);
        }
    }
    Ok(json!({
        "contract":"rust-profile-diagnostics-v1",
        "fields":native::FIELDS,
        "values":output,
        "sampled_profiles":if params.include_sampled {json!(sampled)} else {Value::Null},
        "sampled_aggregates":if params.include_sampled {json!(sampled_aggregates)} else {Value::Null},
        "confidence_affects_quality":false,
        "target_phase_proven":false,
    }))
}

pub(crate) fn frame_index(value: f32, frames: usize) -> usize {
    if frames <= 1 || !value.is_finite() {
        return 0;
    }
    // Python casts to int64 (truncation) before clamping.
    (value as i64).clamp(0, (frames - 1) as i64) as usize
}

pub(crate) struct Stored<'a> {
    pub profiles: &'a [ProfileTensor],
    pub columns: &'a [[f32; 36]],
    pub observers: &'a [[f32; 3]],
    pub samples: &'a [f32],
    pub levels: &'a [i32],
    pub rows: usize,
    pub cols: usize,
    pub origin: [f32; 2],
    pub spacing: f32,
    pub boundary_semantics: &'a str,
}

pub(crate) fn append_with_data(
    writer: &mut BundleWriter,
    input: Stored<'_>,
) -> Result<(Value, Vec<[f32; 7]>), String> {
    let started = Instant::now();
    let points = input.observers.len();
    let cells = input
        .rows
        .checked_mul(input.cols)
        .ok_or("profile grid size overflow")?;
    let frames = input.profiles.len();
    if frames == 0
        || frames > 64
        || points == 0
        || points > 500_000
        || input.levels.is_empty()
        || input.levels.len() > 256
        || input.levels.iter().any(|&v| v <= 0)
        || frames.checked_mul(cells) != Some(input.columns.len())
        || points.checked_mul(20 * 9) != Some(input.samples.len())
        || input.samples.iter().any(|v| !v.is_finite())
    {
        return Err("invalid stored profile sampling shape".into());
    }
    let levels: Vec<_> = input.levels.iter().map(|&v| v as f32).collect();
    let frame_bytes = cells as u128 * levels.len() as u128 * 24 * 4;
    let family_bytes = cells as u128 * levels.len() as u128;
    if (frame_bytes + family_bytes) * 2 > u128::from(MAX_BUNDLE_BYTES) {
        return Err("selected-column two-frame working set exceeds 1 GiB".into());
    }
    let stencils = input
        .observers
        .iter()
        .map(|p| {
            Stencil::new_bounded(
                [p[0], p[1]],
                input.origin,
                input.spacing,
                input.rows,
                input.cols,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut groups: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (index, sample) in input.samples.as_chunks::<9>().0.iter().enumerate() {
        groups
            .entry((
                frame_index(sample[2], frames),
                frame_index(sample[3], frames),
            ))
            .or_default()
            .push(index);
    }
    let mut cache: BTreeMap<usize, (Vec<f32>, Vec<u8>)> = BTreeMap::new();
    let mut output = vec![[0.0; 7]; points * 20];
    let mut load_ms = 0.0;
    let mut compute_ms = 0.0;
    let mut loads = 0;
    for ((left, right), indices) in groups {
        cache.retain(|&index, _| index == left || index == right);
        let phase = Instant::now();
        for index in [left, right] {
            if let std::collections::btree_map::Entry::Vacant(entry) = cache.entry(index) {
                entry.insert((
                    input.profiles[index].load()?,
                    input.profiles[index].load_families()?,
                ));
                loads += 1;
            }
        }
        load_ms += phase.elapsed().as_secs_f64() * 1000.0;
        let phase = Instant::now();
        let work: Vec<_> = indices
            .iter()
            .map(|&index| native::SelectedSample {
                stencil: stencils[index / 20],
                time_weight: input.samples[index * 9 + 4],
            })
            .collect();
        let pair = native::FramePair {
            profiles: [&cache[&left].0, &cache[&right].0],
            families: Some([&cache[&left].1, &cache[&right].1]),
            columns: [
                &input.columns[left * cells..(left + 1) * cells],
                &input.columns[right * cells..(right + 1) * cells],
            ],
            levels: &levels,
            average_envelope: input.boundary_semantics == "average-envelope-not-instantaneous",
        };
        let values = pair.diagnose_many(&work, true)?;
        for (index, row) in indices.into_iter().zip(values) {
            output[index] = row;
        }
        compute_ms += phase.elapsed().as_secs_f64() * 1000.0;
    }
    drop(cache);
    writer.f32(
        "profile_diagnostics",
        &[points as u64, 20, 7],
        output.iter().flatten().copied(),
    )?;
    Ok((
        json!({
            "contract":"rust-profile-diagnostics-v1", "fields":native::FIELDS,
            "boundary_temporal_semantics":input.boundary_semantics,
            "sampling_policy":"temporal-finite-fallback-then-horizontal-finite-normalization-f32",
            "confidence_affects_quality":false, "target_phase_proven":false,
            "maximum_resident_profile_frames":2, "frame_payload_bytes":frame_bytes as u64,
            "frame_loads":loads, "profile_load_and_verify_ms":load_ms,
            "sampling_and_classification_ms":compute_ms,
            "composition_and_output_ms":started.elapsed().as_secs_f64() * 1000.0,
        }),
        output,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::derivation::{self, RawGrid, EXTRA_FIELDS, RAW_FIELDS};
    use crate::tensor_bundle::source_identity;

    #[test]
    fn append_with_data_loads_families_for_ec_highland_sigma_low_cloud() {
        let levels = [250, 300, 400, 500, 600, 700, 850, 925];
        let heights = [
            10_500.0, 9_200.0, 7_300.0, 5_650.0, 4_250.0, 3_050.0, 1_500.0, 780.0,
        ];
        let mut rows = Vec::with_capacity(levels.len());
        for (&level, height) in levels.iter().zip(heights) {
            let mut row = [0.0_f32; RAW_FIELDS];
            row[0] = if level == 600 { 80.0 } else { 0.0 };
            row[1] = if level == 600 { 92.0 } else { 20.0 };
            row[2] = f32::NAN;
            row[3] = f32::NAN;
            row[4] = height;
            row[5] = 265.0;
            row[6] = f32::NAN;
            rows.push(row);
        }
        let mut extra = [f32::NAN; EXTRA_FIELDS];
        extra[0] = 3_650.0;
        let raw = RawGrid {
            levels: levels.to_vec(),
            latitudes: vec![30.0],
            longitudes: vec![100.0],
            rows,
            extras: vec![extra],
            family_overrides: Some(vec![0, 0, 1, 1, 2, 2, 2, 2]),
            semantics: [0; 3],
        };
        let derived = derivation::derive(&raw).unwrap();

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        std::fs::write(&source, b"obs-highland").unwrap();
        let levels_f32: Vec<f32> = levels.iter().map(|&l| l as f32).collect();
        let mut prof_writer = BundleWriter::create(
            &dir.path().join("profiles_000"),
            "regional-profiles-v2",
            source_identity(&source).unwrap(),
            json!({
                "frame_index": 0,
                "hour": 0,
                "pressure_levels": levels_f32,
                "profile_fields": 24,
            }),
        )
        .unwrap();
        prof_writer
            .f32(
                "profiles",
                &[1, levels.len() as u64, 24],
                derived.profiles.iter().flatten().copied(),
            )
            .unwrap();
        prof_writer
            .f32(
                "families",
                &[1, levels.len() as u64],
                derived.families.iter().map(|&f| f32::from(f)),
            )
            .unwrap();
        let prof_manifest = prof_writer.commit(&source).unwrap();
        let tensor = ProfileTensor::open(
            &prof_manifest,
            source_identity(&prof_manifest).unwrap(),
            1,
            levels.len(),
        )
        .unwrap();

        let mut out_writer = BundleWriter::create(
            &dir.path().join("out"),
            "regional-diagnostics-v1",
            source_identity(&source).unwrap(),
            json!({}),
        )
        .unwrap();
        let samples = vec![0.0_f32; 20 * 9];
        let (_meta, output) = append_with_data(
            &mut out_writer,
            Stored {
                profiles: &[tensor],
                columns: &derived.columns,
                observers: &[[30.0, 100.0, 3_650.0]],
                samples: &samples,
                levels: &levels,
                rows: 1,
                cols: 1,
                origin: [30.0, 100.0],
                spacing: 0.25,
                boundary_semantics: "instantaneous",
            },
        )
        .unwrap();
        assert_eq!(output[0][0], 6.0);
    }

    #[test]
    fn frame_index_handles_zero_single_or_nonfinite_inputs_without_panicking() {
        assert_eq!(frame_index(0.0, 0), 0);
        assert_eq!(frame_index(5.0, 1), 0);
        assert_eq!(frame_index(f32::NAN, 4), 0);
        assert_eq!(frame_index(f32::INFINITY, 4), 0);
        assert_eq!(frame_index(-3.7, 4), 0);
        assert_eq!(frame_index(2.9, 4), 2);
        assert_eq!(frame_index(99.0, 4), 3);
    }
}
