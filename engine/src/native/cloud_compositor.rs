//! Front-to-back cloud alpha compositing with exact sub-bin footprint overlap.

#[derive(Clone, Copy)]
pub(super) struct AngularRect {
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

impl AngularRect {
    const UNIT: Self = Self {
        x0: 0.0,
        x1: 1.0,
        y0: 0.0,
        y1: 1.0,
    };

    pub fn area(self) -> f32 {
        (self.x1 - self.x0).max(0.0) * (self.y1 - self.y0).max(0.0)
    }

    fn intersection(self, other: Self) -> Option<Self> {
        let rect = Self {
            x0: self.x0.max(other.x0),
            x1: self.x1.min(other.x1),
            y0: self.y0.max(other.y0),
            y1: self.y1.min(other.y1),
        };
        (rect.x1 > rect.x0 && rect.y1 > rect.y0).then_some(rect)
    }
}

/// Within a contiguous cloud deck (`delta_km <= ADJACENT_DECK_CORRELATION_KM`),
/// cells in the same pressure family are strictly correlated (maximum overlap).
/// Beyond that separation, distant decks transition exponentially toward random
/// overlap over `OVERLAP_DECORRELATION_KM` (Hogan & Illingworth 2000).
const ADJACENT_DECK_CORRELATION_KM: f32 = 90.0;
const OVERLAP_DECORRELATION_KM: f32 = 80.0;

#[derive(Clone, Copy)]
struct CloudState {
    family_coverage: [f32; 3],
    family_last_distance_km: [f32; 3],
    transmission: f32,
}

impl Default for CloudState {
    fn default() -> Self {
        Self {
            family_coverage: [0.0; 3],
            family_last_distance_km: [f32::NAN; 3],
            transmission: 1.0,
        }
    }
}

impl CloudState {
    #[inline]
    fn composite_with_distance(&mut self, layer: usize, coverage: f32, distance_km: f32) -> f32 {
        let previous = self.family_coverage[layer];
        if previous >= 1.0 - 1e-6 || coverage <= 1e-6 {
            return 0.0;
        }
        let prev_dist = self.family_last_distance_km[layer];
        let next_coverage = if !distance_km.is_finite()
            || !prev_dist.is_finite()
            || (distance_km - prev_dist).abs() <= ADJACENT_DECK_CORRELATION_KM
        {
            if coverage <= previous + 1e-6 {
                return 0.0;
            }
            coverage
        } else {
            let delta_km = (distance_km - prev_dist).abs();
            let corr = (-(delta_km - ADJACENT_DECK_CORRELATION_KM) / OVERLAP_DECORRELATION_KM)
                .exp()
                .clamp(0.0, 1.0);
            let c_max = previous.max(coverage);
            let c_rand = 1.0 - (1.0 - previous) * (1.0 - coverage);
            let next_coverage = (corr * c_max + (1.0 - corr) * c_rand).clamp(previous, 1.0);
            if next_coverage <= previous + 1e-6 {
                return 0.0;
            }
            next_coverage
        };
        let other = match layer {
            0 => (1.0 - self.family_coverage[1]) * (1.0 - self.family_coverage[2]),
            1 => (1.0 - self.family_coverage[0]) * (1.0 - self.family_coverage[2]),
            _ => (1.0 - self.family_coverage[0]) * (1.0 - self.family_coverage[1]),
        };
        let visible = (next_coverage - previous) * other;
        self.transmission = (1.0 - next_coverage) * other;
        self.family_coverage[layer] = next_coverage;
        if distance_km.is_finite() {
            self.family_last_distance_km[layer] = distance_km;
        }
        visible
    }
}

#[derive(Clone, Copy)]
struct Region {
    rect: AngularRect,
    state: CloudState,
}

struct AngularCell {
    uniform: CloudState,
    regions: Vec<Region>,
    minimum_coverage: [f32; 3],
    min_last_distance_km: [f32; 3],
    max_last_distance_km: [f32; 3],
    has_open_transmission: bool,
}

impl Default for AngularCell {
    fn default() -> Self {
        Self {
            uniform: CloudState::default(),
            regions: Vec::new(),
            minimum_coverage: [0.0; 3],
            min_last_distance_km: [f32::INFINITY; 3],
            max_last_distance_km: [f32::NEG_INFINITY; 3],
            has_open_transmission: true,
        }
    }
}

pub(super) struct CloudCompositor {
    cells: Vec<AngularCell>,
    scratch: Vec<Region>,
    generation: u32,
    cell_generations: Vec<u32>,
}

impl CloudCompositor {
    pub fn new(cell_count: usize) -> Self {
        Self {
            cells: (0..cell_count).map(|_| AngularCell::default()).collect(),
            scratch: Vec::new(),
            generation: 1,
            cell_generations: vec![0; cell_count],
        }
    }

    pub fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.cell_generations.fill(0);
            self.generation = 1;
        }
        self.scratch.clear();
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn composite(
        &mut self,
        index: usize,
        rect: AngularRect,
        layer: usize,
        coverage: f32,
    ) -> f32 {
        self.composite_with_distance(index, rect, layer, coverage, f32::NAN)
    }

    pub fn composite_with_distance(
        &mut self,
        index: usize,
        rect: AngularRect,
        layer: usize,
        coverage: f32,
        distance_km: f32,
    ) -> f32 {
        let coverage = coverage.clamp(0.0, 1.0);
        if self.cell_generations[index] != self.generation {
            let cell = &mut self.cells[index];
            cell.uniform = CloudState::default();
            cell.regions.clear();
            cell.minimum_coverage = [0.0; 3];
            cell.min_last_distance_km = [f32::INFINITY; 3];
            cell.max_last_distance_km = [f32::NEG_INFINITY; 3];
            cell.has_open_transmission = true;
            self.cell_generations[index] = self.generation;
        }
        let cell = &mut self.cells[index];
        if !cell.has_open_transmission
            || coverage <= 1e-6
            || cell.minimum_coverage[layer] >= 1.0 - 1e-6
        {
            return 0.0;
        }
        if coverage <= cell.minimum_coverage[layer] + 1e-6 {
            if !distance_km.is_finite() {
                return 0.0;
            }
            let min_d = cell.min_last_distance_km[layer];
            let max_d = cell.max_last_distance_km[layer];
            if min_d > max_d
                || ((distance_km - min_d).abs() <= ADJACENT_DECK_CORRELATION_KM
                    && (distance_km - max_d).abs() <= ADJACENT_DECK_CORRELATION_KM)
            {
                return 0.0;
            }
        }
        let Some(rect) = rect.intersection(AngularRect::UNIT) else {
            return 0.0;
        };
        if cell.regions.is_empty() {
            if rect.area() == 1.0 {
                let visible = cell
                    .uniform
                    .composite_with_distance(layer, coverage, distance_km);
                cell.minimum_coverage = cell.uniform.family_coverage;
                cell.has_open_transmission = cell.uniform.transmission > 0.0;
                let last_d = cell.uniform.family_last_distance_km[layer];
                if last_d.is_finite() {
                    cell.min_last_distance_km[layer] = last_d;
                    cell.max_last_distance_km[layer] = last_d;
                }
                return visible;
            }
            let mut next_state = cell.uniform;
            let delta_vis = next_state.composite_with_distance(layer, coverage, distance_km);
            if next_state.family_coverage[layer] == cell.uniform.family_coverage[layer] {
                return 0.0;
            }
            let uniform_state = cell.uniform;
            let mut minimum = 1.0f32;
            let mut min_d = f32::INFINITY;
            let mut max_d = f32::NEG_INFINITY;
            let mut push_region = |region_rect: AngularRect, region_state: CloudState| {
                if region_state.transmission > 0.0 {
                    minimum = minimum.min(region_state.family_coverage[layer]);
                    let d = region_state.family_last_distance_km[layer];
                    if d.is_finite() {
                        min_d = min_d.min(d);
                        max_d = max_d.max(d);
                    }
                    cell.regions.push(Region {
                        rect: region_rect,
                        state: region_state,
                    });
                }
            };
            if rect.x0 > 0.0 {
                push_region(
                    AngularRect {
                        x1: rect.x0,
                        ..AngularRect::UNIT
                    },
                    uniform_state,
                );
            }
            if rect.x1 < 1.0 {
                push_region(
                    AngularRect {
                        x0: rect.x1,
                        ..AngularRect::UNIT
                    },
                    uniform_state,
                );
            }
            if rect.y0 > 0.0 {
                push_region(
                    AngularRect {
                        x0: rect.x0,
                        x1: rect.x1,
                        y1: rect.y0,
                        ..AngularRect::UNIT
                    },
                    uniform_state,
                );
            }
            if rect.y1 < 1.0 {
                push_region(
                    AngularRect {
                        x0: rect.x0,
                        x1: rect.x1,
                        y0: rect.y1,
                        ..AngularRect::UNIT
                    },
                    uniform_state,
                );
            }
            push_region(rect, next_state);
            cell.has_open_transmission = !cell.regions.is_empty();
            if cell.has_open_transmission {
                cell.minimum_coverage[layer] = minimum;
                cell.min_last_distance_km[layer] = min_d;
                cell.max_last_distance_km[layer] = max_d;
            } else {
                cell.minimum_coverage = [1.0; 3];
                cell.min_last_distance_km = [f32::INFINITY; 3];
                cell.max_last_distance_km = [f32::NEG_INFINITY; 3];
            }
            return rect.area() * delta_vis;
        }

        self.scratch.clear();
        let mut visible = 0.0f32;
        let mut minimum = 1.0f32;
        let mut min_d = f32::INFINITY;
        let mut max_d = f32::NEG_INFINITY;
        let mut track_state = |state: &CloudState| {
            minimum = minimum.min(state.family_coverage[layer]);
            let d = state.family_last_distance_km[layer];
            if d.is_finite() {
                min_d = min_d.min(d);
                max_d = max_d.max(d);
            }
        };
        let orig_len = cell.regions.len();
        let mut write_idx = 0usize;
        for read_idx in 0..orig_len {
            let region = cell.regions[read_idx];
            if region.state.transmission == 0.0 {
                continue;
            }
            let previous = region.state.family_coverage[layer];
            if previous >= 1.0 - 1e-6 || (!distance_km.is_finite() && coverage <= previous + 1e-6) {
                track_state(&region.state);
                cell.regions[write_idx] = region;
                write_idx += 1;
                continue;
            }
            let Some(overlap) = region.rect.intersection(rect) else {
                track_state(&region.state);
                cell.regions[write_idx] = region;
                write_idx += 1;
                continue;
            };
            let mut next_state = region.state;
            let delta_vis = next_state.composite_with_distance(layer, coverage, distance_km);
            if next_state.family_coverage[layer] == previous {
                track_state(&region.state);
                cell.regions[write_idx] = region;
                write_idx += 1;
                continue;
            }
            // Partition only when this hit actually advances cloud state.
            let mut outside = |outside_rect| {
                track_state(&region.state);
                self.scratch.push(Region {
                    rect: outside_rect,
                    state: region.state,
                });
            };
            if overlap.x0 > region.rect.x0 {
                outside(AngularRect {
                    x1: overlap.x0,
                    ..region.rect
                });
            }
            if overlap.x1 < region.rect.x1 {
                outside(AngularRect {
                    x0: overlap.x1,
                    ..region.rect
                });
            }
            if overlap.y0 > region.rect.y0 {
                outside(AngularRect {
                    x0: overlap.x0,
                    x1: overlap.x1,
                    y1: overlap.y0,
                    ..region.rect
                });
            }
            if overlap.y1 < region.rect.y1 {
                outside(AngularRect {
                    x0: overlap.x0,
                    x1: overlap.x1,
                    y0: overlap.y1,
                    ..region.rect
                });
            }
            visible += overlap.area() * delta_vis;
            if next_state.transmission > 0.0 {
                track_state(&next_state);
                cell.regions[write_idx] = Region {
                    rect: overlap,
                    state: next_state,
                };
                write_idx += 1;
            }
        }
        cell.regions.truncate(write_idx);
        cell.regions.append(&mut self.scratch);
        cell.has_open_transmission = !cell.regions.is_empty();
        if cell.has_open_transmission {
            cell.minimum_coverage[layer] = minimum;
            cell.min_last_distance_km[layer] = min_d;
            cell.max_last_distance_km[layer] = max_d;
        } else {
            cell.minimum_coverage = [1.0; 3];
            cell.min_last_distance_km = [f32::INFINITY; 3];
            cell.max_last_distance_km = [f32::NEG_INFINITY; 3];
        }
        visible
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_partial_cover_and_thin_full_cover_attenuate_once() {
        for (front, expected) in [(0.0, 0.8), (0.3, 0.56), (0.5, 0.4), (1.0, 0.0)] {
            let mut compositor = CloudCompositor::new(1);
            compositor.composite(0, AngularRect::UNIT, 2, front);
            let rear = compositor.composite(0, AngularRect::UNIT, 0, 0.8);
            assert!((rear - expected).abs() < 1e-6);
        }
    }

    #[test]
    fn disjoint_elevation_and_azimuth_ranges_do_not_occlude() {
        for (front, rear) in [
            (
                AngularRect {
                    y1: 0.3,
                    ..AngularRect::UNIT
                },
                AngularRect {
                    y0: 0.8,
                    ..AngularRect::UNIT
                },
            ),
            (
                AngularRect {
                    x1: 0.3,
                    ..AngularRect::UNIT
                },
                AngularRect {
                    x0: 0.8,
                    ..AngularRect::UNIT
                },
            ),
        ] {
            let mut compositor = CloudCompositor::new(1);
            compositor.composite(0, front, 2, 1.0);
            let visible = compositor.composite(0, rear, 0, 0.8);
            assert!((visible - rear.area() * 0.8).abs() < 1e-6);
        }
    }

    #[test]
    fn overlapping_rectangles_only_block_their_intersection() {
        let mut compositor = CloudCompositor::new(1);
        compositor.composite(
            0,
            AngularRect {
                x1: 0.5,
                y1: 0.5,
                ..AngularRect::UNIT
            },
            2,
            1.0,
        );
        assert!((compositor.composite(0, AngularRect::UNIT, 0, 0.8) - 0.6).abs() < 1e-6);
    }

    #[test]
    fn same_family_maximum_is_local_to_each_footprint_and_resets() {
        let mut compositor = CloudCompositor::new(1);
        let half = AngularRect {
            x1: 0.5,
            ..AngularRect::UNIT
        };
        assert!((compositor.composite(0, half, 0, 0.8) - 0.4).abs() < 1e-6);
        assert_eq!(compositor.composite(0, half, 0, 0.8), 0.0);
        assert!((compositor.composite(0, AngularRect::UNIT, 0, 1.0) - 0.6).abs() < 1e-6);
        compositor.reset();
        assert!((compositor.composite(0, AngularRect::UNIT, 0, 0.8) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn lazy_reset_clears_a_stale_cell_when_it_is_reused_later() {
        let mut compositor = CloudCompositor::new(2);
        assert!((compositor.composite(0, AngularRect::UNIT, 0, 0.8) - 0.8).abs() < 1e-6);

        compositor.reset();
        assert!((compositor.composite(1, AngularRect::UNIT, 2, 0.3) - 0.3).abs() < 1e-6);
        assert!((compositor.composite(0, AngularRect::UNIT, 0, 0.8) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn fragmented_footprints_match_an_independent_point_grid() {
        const SIDE: usize = 32;
        let mut compositor = CloudCompositor::new(1);
        let mut maxima = [[[0.0f64; 3]; SIDE]; SIDE];
        let mut seed = 17u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        let mut total = 0.0;
        for _ in 0..192 {
            let x0 = next() as usize % SIDE;
            let y0 = next() as usize % SIDE;
            let x1 = x0 + 1 + next() as usize % (SIDE - x0);
            let y1 = y0 + 1 + next() as usize % (SIDE - y0);
            let layer = next() as usize % 3;
            let coverage = (next() % 101) as f32 / 100.0;
            let mut expected = 0.0f64;
            // Every edge lies on this independent grid, so point sampling
            // integrates the rectangles exactly without region splitting.
            for row in &mut maxima[y0..y1] {
                for families in &mut row[x0..x1] {
                    let previous = families[layer];
                    if f64::from(coverage) > previous {
                        let transmission: f64 = families.iter().map(|alpha| 1.0 - alpha).product();
                        expected +=
                            transmission * (f64::from(coverage) - previous) / (1.0 - previous);
                        families[layer] = f64::from(coverage);
                    }
                }
            }
            expected /= (SIDE * SIDE) as f64;
            let visible = compositor.composite(
                0,
                AngularRect {
                    x0: x0 as f32 / SIDE as f32,
                    x1: x1 as f32 / SIDE as f32,
                    y0: y0 as f32 / SIDE as f32,
                    y1: y1 as f32 / SIDE as f32,
                },
                layer,
                coverage,
            );
            assert!((f64::from(visible) - expected).abs() < 1e-6);
            total += visible;
            let open_area_expected: f32 = maxima
                .iter()
                .flat_map(|row| row.iter())
                .filter(|families| families.iter().all(|&a| a < 1.0))
                .count() as f32
                / (SIDE * SIDE) as f32;
            let area: f32 = if !compositor.cells[0].has_open_transmission {
                0.0
            } else if compositor.cells[0].regions.is_empty() {
                1.0
            } else {
                compositor.cells[0]
                    .regions
                    .iter()
                    .map(|region| region.rect.area())
                    .sum()
            };
            assert!((area - open_area_expected).abs() < 1e-6);
        }
        assert!(total <= 1.0 + 1e-6);
    }

    #[test]
    fn distant_same_family_clouds_transition_from_correlated_to_random_overlap() {
        let mut adjacent = CloudCompositor::new(1);
        let a1 = adjacent.composite_with_distance(0, AngularRect::UNIT, 0, 0.5, 100.0);
        let a2 = adjacent.composite_with_distance(0, AngularRect::UNIT, 0, 0.5, 160.0);
        assert!((a1 - 0.5).abs() < 1e-6);
        assert_eq!(a2, 0.0, "adjacent deck (<= 90 km) uses maximum overlap");

        let mut separated = CloudCompositor::new(1);
        let s1 = separated.composite_with_distance(0, AngularRect::UNIT, 0, 0.5, 80.0);
        let s2 = separated.composite_with_distance(0, AngularRect::UNIT, 0, 0.5, 350.0);
        assert!((s1 - 0.5).abs() < 1e-6);
        // 270 km separation (180 km beyond correlation length) -> near-random overlap.
        assert!(
            s2 > 0.21 && s2 < 0.25,
            "expected near-random overlap for distant decks: s2={s2}"
        );
    }

    #[test]
    fn adjacent_repeated_partial_coverage_does_not_split_uniform_or_multi_region_cells() {
        let mut compositor = CloudCompositor::new(1);
        let half = AngularRect {
            x1: 0.5,
            ..AngularRect::UNIT
        };
        let sub = AngularRect {
            x0: 0.1,
            x1: 0.4,
            y0: 0.1,
            y1: 0.9,
        };
        assert!((compositor.composite_with_distance(0, half, 0, 0.6, 100.0) - 0.3).abs() < 1e-6);
        let initial_regions = compositor.cells[0].regions.len();
        // Repeated no-op partial coverage <= 0.6 within 90 km must not split regions.
        for d in [110.0, 140.0, 180.0] {
            assert_eq!(compositor.composite_with_distance(0, sub, 0, 0.5, d), 0.0);
            assert_eq!(compositor.cells[0].regions.len(), initial_regions);
        }

        // Uniform cell hit by a no-op rect within 90 km also remains uniform (0 regions).
        let mut uniform = CloudCompositor::new(1);
        assert!(
            (uniform.composite_with_distance(0, AngularRect::UNIT, 0, 0.7, 50.0) - 0.7).abs()
                < 1e-6
        );
        assert_eq!(uniform.composite_with_distance(0, sub, 0, 0.5, 120.0), 0.0);
        assert!(uniform.cells[0].regions.is_empty());
    }

    #[test]
    fn opaque_cover_marks_cell_closed_and_drops_dead_subregions() {
        let mut compositor = CloudCompositor::new(1);
        let left = AngularRect {
            x1: 0.5,
            ..AngularRect::UNIT
        };
        assert!((compositor.composite_with_distance(0, left, 2, 0.4, 20.0) - 0.2).abs() < 1e-6);
        assert!(!compositor.cells[0].regions.is_empty());
        assert!(compositor.cells[0].has_open_transmission);

        // Full opaque cover on whole bin drops all subregions and closes transmission.
        let vis = compositor.composite_with_distance(0, AngularRect::UNIT, 2, 1.0, 30.0);
        assert!((vis - 0.8).abs() < 1e-6);
        assert!(compositor.cells[0].regions.is_empty());
        assert!(!compositor.cells[0].has_open_transmission);
        assert_eq!(
            compositor.composite_with_distance(0, AngularRect::UNIT, 0, 0.9, 500.0),
            0.0
        );
    }

    #[test]
    fn random_overlapping_rects_and_distances_match_unoptimized_reference() {
        // Independent unoptimized reference matching original CloudCompositor logic.
        struct RefCell {
            regions: Vec<Region>,
        }
        fn ref_composite(
            cell: &mut RefCell,
            rect: AngularRect,
            layer: usize,
            coverage: f32,
            distance_km: f32,
        ) -> f32 {
            let coverage = coverage.clamp(0.0, 1.0);
            if coverage <= 1e-6 {
                return 0.0;
            }
            let Some(rect) = rect.intersection(AngularRect::UNIT) else {
                return 0.0;
            };
            let mut scratch = Vec::new();
            let mut visible = 0.0;
            for region in &mut cell.regions {
                let previous = region.state.family_coverage[layer];
                if region.state.transmission == 0.0
                    || previous >= 1.0 - 1e-6
                    || (!distance_km.is_finite() && coverage <= previous + 1e-6)
                {
                    continue;
                }
                let Some(overlap) = region.rect.intersection(rect) else {
                    continue;
                };
                if overlap.x0 > region.rect.x0 {
                    scratch.push(Region {
                        rect: AngularRect {
                            x1: overlap.x0,
                            ..region.rect
                        },
                        state: region.state,
                    });
                }
                if overlap.x1 < region.rect.x1 {
                    scratch.push(Region {
                        rect: AngularRect {
                            x0: overlap.x1,
                            ..region.rect
                        },
                        state: region.state,
                    });
                }
                if overlap.y0 > region.rect.y0 {
                    scratch.push(Region {
                        rect: AngularRect {
                            x0: overlap.x0,
                            x1: overlap.x1,
                            y1: overlap.y0,
                            ..region.rect
                        },
                        state: region.state,
                    });
                }
                if overlap.y1 < region.rect.y1 {
                    scratch.push(Region {
                        rect: AngularRect {
                            x0: overlap.x0,
                            x1: overlap.x1,
                            y0: overlap.y1,
                            ..region.rect
                        },
                        state: region.state,
                    });
                }
                region.rect = overlap;
                visible += overlap.area()
                    * region
                        .state
                        .composite_with_distance(layer, coverage, distance_km);
            }
            cell.regions.append(&mut scratch);
            visible
        }

        let mut fast = CloudCompositor::new(4);
        let mut ref_cells: Vec<RefCell> = (0..4)
            .map(|_| RefCell {
                regions: vec![Region {
                    rect: AngularRect::UNIT,
                    state: CloudState::default(),
                }],
            })
            .collect();
        let mut seed = 0x1234_5678u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        for _ in 0..400 {
            let idx = next() as usize % 4;
            let x0 = (next() % 10) as f32 / 10.0;
            let x1 = ((next() % 10) as f32 / 10.0).max(x0);
            let y0 = (next() % 10) as f32 / 10.0;
            let y1 = ((next() % 10) as f32 / 10.0).max(y0);
            let rect = AngularRect { x0, x1, y0, y1 };
            let layer = next() as usize % 3;
            let cov = (next() % 105) as f32 / 100.0;
            let dist = if next() % 5 == 0 {
                f32::NAN
            } else {
                20.0 + (next() % 400) as f32
            };
            let v_fast = fast.composite_with_distance(idx, rect, layer, cov, dist);
            let v_ref = ref_composite(&mut ref_cells[idx], rect, layer, cov, dist);
            assert!(
                (v_fast - v_ref).abs() <= 1e-6,
                "mismatch fast={v_fast} ref={v_ref} idx={idx} layer={layer} cov={cov} dist={dist}"
            );
        }
    }
}
