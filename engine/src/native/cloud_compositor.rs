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
    fn composite_with_distance(&mut self, layer: usize, coverage: f32, distance_km: f32) -> f32 {
        let previous = self.family_coverage[layer];
        if previous >= 1.0 - 1e-6 || coverage <= 1e-6 {
            return 0.0;
        }
        let prev_dist = self.family_last_distance_km[layer];
        let corr = if distance_km.is_finite() && prev_dist.is_finite() {
            let delta_km = (distance_km - prev_dist).abs();
            if delta_km <= ADJACENT_DECK_CORRELATION_KM {
                1.0
            } else {
                (-(delta_km - ADJACENT_DECK_CORRELATION_KM) / OVERLAP_DECORRELATION_KM)
                    .exp()
                    .clamp(0.0, 1.0)
            }
        } else {
            1.0
        };
        let c_max = previous.max(coverage);
        let c_rand = 1.0 - (1.0 - previous) * (1.0 - coverage);
        let next_coverage = (corr * c_max + (1.0 - corr) * c_rand).clamp(previous, 1.0);
        if next_coverage <= previous + 1e-6 {
            return 0.0;
        }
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

#[derive(Default)]
struct AngularCell {
    uniform: CloudState,
    regions: Vec<Region>,
    minimum_coverage: [f32; 3],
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
            self.cell_generations[index] = self.generation;
        }
        let cell = &mut self.cells[index];
        if coverage <= 1e-6 || cell.minimum_coverage[layer] >= 1.0 - 1e-6 {
            return 0.0;
        }
        if !distance_km.is_finite() && coverage <= cell.minimum_coverage[layer] + 1e-6 {
            return 0.0;
        }
        let Some(rect) = rect.intersection(AngularRect::UNIT) else {
            return 0.0;
        };
        if cell.regions.is_empty() && rect.area() == 1.0 {
            let visible = cell
                .uniform
                .composite_with_distance(layer, coverage, distance_km);
            cell.minimum_coverage = cell.uniform.family_coverage;
            return visible;
        }
        if cell.regions.is_empty() {
            cell.regions.push(Region {
                rect: AngularRect::UNIT,
                state: cell.uniform,
            });
        }

        self.scratch.clear();
        let mut visible = 0.0;
        let mut minimum = 1.0f32;
        for region in &mut cell.regions {
            let previous = region.state.family_coverage[layer];
            if region.state.transmission == 0.0
                || previous >= 1.0 - 1e-6
                || (!distance_km.is_finite() && coverage <= previous + 1e-6)
            {
                minimum = minimum.min(previous);
                continue;
            }
            let Some(overlap) = region.rect.intersection(rect) else {
                minimum = minimum.min(previous);
                continue;
            };
            // Partition only at actual cloud edges. Fully covered bins stay
            // uniform, and disjoint portions of a boundary bin never interact.
            let mut outside = |rect| {
                self.scratch.push(Region {
                    rect,
                    state: region.state,
                });
                minimum = minimum.min(previous);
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
            region.rect = overlap;
            visible += overlap.area()
                * region
                    .state
                    .composite_with_distance(layer, coverage, distance_km);
            minimum = minimum.min(region.state.family_coverage[layer]);
        }
        cell.regions.append(&mut self.scratch);
        // Only this family's coverage changed; splitting preserves all other
        // families' minima and does not require copying unaffected regions.
        cell.minimum_coverage[layer] = minimum;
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
            let area: f32 = if compositor.cells[0].regions.is_empty() {
                1.0
            } else {
                compositor.cells[0]
                    .regions
                    .iter()
                    .map(|region| region.rect.area())
                    .sum()
            };
            assert!((area - 1.0).abs() < 1e-6);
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
}
