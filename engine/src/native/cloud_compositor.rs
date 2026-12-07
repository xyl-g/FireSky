//! Front-to-back cloud alpha compositing with exact sub-bin footprint overlap.

#[derive(Clone, Copy)]
#[repr(C)]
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

    #[inline]
    fn intersection(self, other: Self) -> Option<Self> {
        let rect = Self {
            x0: self.x0.max(other.x0),
            x1: self.x1.min(other.x1),
            y0: self.y0.max(other.y0),
            y1: self.y1.min(other.y1),
        };
        (rect.x1 > rect.x0 && rect.y1 > rect.y0).then_some(rect)
    }

    #[inline]
    fn union(self, other: Self) -> Self {
        Self {
            x0: self.x0.min(other.x0),
            x1: self.x1.max(other.x1),
            y0: self.y0.min(other.y0),
            y1: self.y1.max(other.y1),
        }
    }
}

#[inline]
fn try_merge_adjacent(a: AngularRect, b: AngularRect) -> Option<AngularRect> {
    if a.y0 == b.y0 && a.y1 == b.y1 && (a.x1 == b.x0 || b.x1 == a.x0) {
        return Some(AngularRect {
            x0: a.x0.min(b.x0),
            x1: a.x1.max(b.x1),
            y0: a.y0,
            y1: a.y1,
        });
    }
    if a.x0 == b.x0 && a.x1 == b.x1 && (a.y1 == b.y0 || b.y1 == a.y0) {
        return Some(AngularRect {
            x0: a.x0,
            x1: a.x1,
            y0: a.y0.min(b.y0),
            y1: a.y1.max(b.y1),
        });
    }
    None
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
    dist_mask: u8,
}

impl Default for CloudState {
    fn default() -> Self {
        Self {
            family_coverage: [0.0; 3],
            family_last_distance_km: [0.0; 3],
            transmission: 1.0,
            dist_mask: 0,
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
        let bit = 1u8 << layer;
        let prev_dist = self.family_last_distance_km[layer];
        let next_coverage = if !distance_km.is_finite()
            || (self.dist_mask & bit) == 0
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
            self.dist_mask |= bit;
        }
        visible
    }

    #[inline]
    fn eq_bits(&self, other: &Self) -> bool {
        if self.dist_mask != other.dist_mask
            || self.transmission.to_bits() != other.transmission.to_bits()
            || self.family_coverage[0].to_bits() != other.family_coverage[0].to_bits()
            || self.family_coverage[1].to_bits() != other.family_coverage[1].to_bits()
            || self.family_coverage[2].to_bits() != other.family_coverage[2].to_bits()
        {
            return false;
        }
        for i in 0..3 {
            if (self.dist_mask & (1 << i)) != 0
                && self.family_last_distance_km[i].to_bits()
                    != other.family_last_distance_km[i].to_bits()
            {
                return false;
            }
        }
        true
    }
}

#[inline]
fn record_distance(
    has_d: &mut bool,
    min_d: &mut f32,
    max_d: &mut f32,
    state: &CloudState,
    layer: usize,
    bit: u8,
) {
    if (state.dist_mask & bit) != 0 {
        let d = state.family_last_distance_km[layer];
        if !*has_d {
            *min_d = d;
            *max_d = d;
            *has_d = true;
        } else {
            *min_d = (*min_d).min(d);
            *max_d = (*max_d).max(d);
        }
    }
}

fn coalesce_axis(
    rects: &mut Vec<AngularRect>,
    states: &mut Vec<CloudState>,
    order: &mut Vec<usize>,
    scratch_rects: &mut Vec<AngularRect>,
    scratch_states: &mut Vec<CloudState>,
    horizontal: bool,
) -> bool {
    let len = rects.len();
    if len < 2 {
        return false;
    }
    order.clear();
    order.extend(0..len);
    order.sort_unstable_by(|&a, &b| {
        let ra = rects[a];
        let rb = rects[b];
        if horizontal {
            ra.y0
                .total_cmp(&rb.y0)
                .then_with(|| ra.y1.total_cmp(&rb.y1))
                .then_with(|| ra.x0.total_cmp(&rb.x0))
        } else {
            ra.x0
                .total_cmp(&rb.x0)
                .then_with(|| ra.x1.total_cmp(&rb.x1))
                .then_with(|| ra.y0.total_cmp(&rb.y0))
        }
    });
    scratch_rects.clear();
    scratch_states.clear();
    for &idx in order.iter() {
        let cur_r = rects[idx];
        let cur_s = states[idx];
        if let (Some(prev_r), Some(prev_s)) = (scratch_rects.last_mut(), scratch_states.last()) {
            let can_merge = if horizontal {
                prev_r.y0 == cur_r.y0 && prev_r.y1 == cur_r.y1 && prev_r.x1 == cur_r.x0
            } else {
                prev_r.x0 == cur_r.x0 && prev_r.x1 == cur_r.x1 && prev_r.y1 == cur_r.y0
            };
            if can_merge && prev_s.eq_bits(&cur_s) {
                if horizontal {
                    prev_r.x1 = cur_r.x1;
                } else {
                    prev_r.y1 = cur_r.y1;
                }
                continue;
            }
        }
        scratch_rects.push(cur_r);
        scratch_states.push(cur_s);
    }
    let merged = scratch_rects.len() < len;
    if merged {
        std::mem::swap(rects, scratch_rects);
        std::mem::swap(states, scratch_states);
    }
    merged
}

fn coalesce_exact_rects(
    rects: &mut Vec<AngularRect>,
    states: &mut Vec<CloudState>,
    order: &mut Vec<usize>,
    scratch_rects: &mut Vec<AngularRect>,
    scratch_states: &mut Vec<CloudState>,
) {
    for _ in 0..8 {
        let merged_h = coalesce_axis(rects, states, order, scratch_rects, scratch_states, true);
        let merged_v = coalesce_axis(rects, states, order, scratch_rects, scratch_states, false);
        let _ = merged_h;
        if !merged_v || rects.len() < 2 {
            break;
        }
    }
}

#[inline]
fn recompute_open_bounds(rects: &[AngularRect]) -> AngularRect {
    let Some((&first, rest)) = rects.split_first() else {
        return AngularRect::UNIT;
    };
    let mut bounds = first;
    for &r in rest {
        bounds = bounds.union(r);
    }
    bounds
}

struct AngularCell {
    uniform: CloudState,
    rects: Vec<AngularRect>,
    states: Vec<CloudState>,
    open_bounds: AngularRect,
    minimum_coverage: [f32; 3],
    min_last_distance_km: [f32; 3],
    max_last_distance_km: [f32; 3],
    dist_mask: u8,
    has_open_transmission: bool,
    coalesce_threshold: u16,
}

impl Default for AngularCell {
    fn default() -> Self {
        Self {
            uniform: CloudState::default(),
            rects: Vec::new(),
            states: Vec::new(),
            open_bounds: AngularRect::UNIT,
            minimum_coverage: [0.0; 3],
            min_last_distance_km: [0.0; 3],
            max_last_distance_km: [0.0; 3],
            dist_mask: 0,
            has_open_transmission: true,
            coalesce_threshold: 32,
        }
    }
}

pub(super) struct CloudCompositor {
    cells: Vec<AngularCell>,
    scratch_rects: Vec<AngularRect>,
    scratch_states: Vec<CloudState>,
    scratch_order: Vec<usize>,
    generation: u32,
    cell_generations: Vec<u32>,
}

impl CloudCompositor {
    pub fn new(cell_count: usize) -> Self {
        Self {
            cells: (0..cell_count).map(|_| AngularCell::default()).collect(),
            scratch_rects: Vec::with_capacity(32),
            scratch_states: Vec::with_capacity(32),
            scratch_order: Vec::with_capacity(64),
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
        self.scratch_rects.clear();
        self.scratch_states.clear();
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
        if coverage <= 1e-6 {
            return 0.0;
        }
        let Some(rect) = rect.intersection(AngularRect::UNIT) else {
            return 0.0;
        };
        let is_full = rect.x0 == 0.0 && rect.x1 == 1.0 && rect.y0 == 0.0 && rect.y1 == 1.0;
        let bit = 1u8 << layer;

        if self.cell_generations[index] != self.generation {
            let cell = &mut self.cells[index];
            self.cell_generations[index] = self.generation;
            cell.rects.clear();
            cell.states.clear();
            cell.coalesce_threshold = 32;
            let mut first_state = CloudState {
                family_coverage: [0.0; 3],
                family_last_distance_km: [0.0; 3],
                transmission: 1.0 - coverage,
                dist_mask: 0,
            };
            first_state.family_coverage[layer] = coverage;
            if distance_km.is_finite() {
                first_state.family_last_distance_km[layer] = distance_km;
                first_state.dist_mask = bit;
            }
            if is_full {
                cell.uniform = first_state;
                cell.open_bounds = AngularRect::UNIT;
                cell.minimum_coverage = first_state.family_coverage;
                cell.min_last_distance_km = first_state.family_last_distance_km;
                cell.max_last_distance_km = first_state.family_last_distance_km;
                cell.dist_mask = first_state.dist_mask;
                cell.has_open_transmission = first_state.transmission > 0.0;
                return coverage;
            }
            let uniform_state = CloudState::default();
            cell.uniform = uniform_state;
            let mut open_bounds: Option<AngularRect> = None;
            let mut push_first = |r: AngularRect, s: CloudState| {
                open_bounds = Some(match open_bounds {
                    Some(b) => b.union(r),
                    None => r,
                });
                cell.rects.push(r);
                cell.states.push(s);
            };
            if rect.x0 > 0.0 {
                push_first(
                    AngularRect {
                        x1: rect.x0,
                        ..AngularRect::UNIT
                    },
                    uniform_state,
                );
            }
            if rect.x1 < 1.0 {
                push_first(
                    AngularRect {
                        x0: rect.x1,
                        ..AngularRect::UNIT
                    },
                    uniform_state,
                );
            }
            if rect.y0 > 0.0 {
                push_first(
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
                push_first(
                    AngularRect {
                        x0: rect.x0,
                        x1: rect.x1,
                        y0: rect.y1,
                        ..AngularRect::UNIT
                    },
                    uniform_state,
                );
            }
            cell.minimum_coverage = [0.0; 3];
            cell.min_last_distance_km = [0.0; 3];
            cell.max_last_distance_km = [0.0; 3];
            if first_state.transmission > 0.0 {
                push_first(rect, first_state);
                if first_state.dist_mask != 0 {
                    cell.min_last_distance_km[layer] = distance_km;
                    cell.max_last_distance_km[layer] = distance_km;
                    cell.dist_mask = bit;
                } else {
                    cell.dist_mask = 0;
                }
            } else {
                cell.dist_mask = 0;
            }
            cell.has_open_transmission = !cell.rects.is_empty();
            cell.open_bounds = open_bounds.unwrap_or(AngularRect::UNIT);
            return rect.area() * coverage;
        }

        let cell = &mut self.cells[index];
        if !cell.has_open_transmission || cell.minimum_coverage[layer] >= 1.0 - 1e-6 {
            return 0.0;
        }
        if coverage <= cell.minimum_coverage[layer] + 1e-6
            && (!distance_km.is_finite()
                || (cell.dist_mask & bit) == 0
                || ((distance_km - cell.min_last_distance_km[layer]).abs()
                    <= ADJACENT_DECK_CORRELATION_KM
                    && (distance_km - cell.max_last_distance_km[layer]).abs()
                        <= ADJACENT_DECK_CORRELATION_KM))
        {
            return 0.0;
        }

        if cell.rects.is_empty() {
            if is_full {
                let visible = cell
                    .uniform
                    .composite_with_distance(layer, coverage, distance_km);
                cell.minimum_coverage = cell.uniform.family_coverage;
                cell.has_open_transmission = cell.uniform.transmission > 0.0;
                if (cell.uniform.dist_mask & bit) != 0 {
                    let last_d = cell.uniform.family_last_distance_km[layer];
                    cell.min_last_distance_km[layer] = last_d;
                    cell.max_last_distance_km[layer] = last_d;
                    cell.dist_mask |= bit;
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
            let mut has_d = false;
            let mut min_d = 0.0f32;
            let mut max_d = 0.0f32;
            let mut open_bounds: Option<AngularRect> = None;
            let mut push_region = |region_rect: AngularRect, region_state: CloudState| {
                if region_state.transmission > 0.0 {
                    minimum = minimum.min(region_state.family_coverage[layer]);
                    record_distance(
                        &mut has_d,
                        &mut min_d,
                        &mut max_d,
                        &region_state,
                        layer,
                        bit,
                    );
                    open_bounds = Some(match open_bounds {
                        Some(b) => b.union(region_rect),
                        None => region_rect,
                    });
                    cell.rects.push(region_rect);
                    cell.states.push(region_state);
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
            cell.has_open_transmission = !cell.rects.is_empty();
            cell.open_bounds = open_bounds.unwrap_or(AngularRect::UNIT);
            if cell.has_open_transmission {
                cell.minimum_coverage[layer] = minimum;
                if has_d {
                    cell.min_last_distance_km[layer] = min_d;
                    cell.max_last_distance_km[layer] = max_d;
                    cell.dist_mask |= bit;
                } else {
                    cell.dist_mask &= !bit;
                }
            } else {
                cell.minimum_coverage = [1.0; 3];
                cell.min_last_distance_km = [0.0; 3];
                cell.max_last_distance_km = [0.0; 3];
                cell.dist_mask = 0;
            }
            return rect.area() * delta_vis;
        }

        debug_assert_eq!(cell.rects.len(), cell.states.len());
        let orig_len = cell.rects.len().min(cell.states.len());
        if is_full {
            let mut visible = 0.0f32;
            let mut minimum = 1.0f32;
            let mut has_d = false;
            let mut min_d = 0.0f32;
            let mut max_d = 0.0f32;
            let mut write_idx = 0usize;
            let rects_ptr = cell.rects.as_mut_ptr();
            let states_ptr = cell.states.as_mut_ptr();
            for read_idx in 0..orig_len {
                // SAFETY: `write_idx <= read_idx < orig_len <= cell.rects.len() == cell.states.len()`.
                let (r, mut s) = unsafe { (*rects_ptr.add(read_idx), *states_ptr.add(read_idx)) };
                if s.transmission == 0.0 {
                    continue;
                }
                let delta_vis = s.composite_with_distance(layer, coverage, distance_km);
                if delta_vis > 0.0 {
                    visible += r.area() * delta_vis;
                }
                if s.transmission > 0.0 {
                    minimum = minimum.min(s.family_coverage[layer]);
                    record_distance(&mut has_d, &mut min_d, &mut max_d, &s, layer, bit);
                    if write_idx != read_idx {
                        unsafe {
                            *rects_ptr.add(write_idx) = r;
                            *states_ptr.add(write_idx) = s;
                        }
                    } else if delta_vis > 0.0 {
                        unsafe {
                            *states_ptr.add(write_idx) = s;
                        }
                    }
                    write_idx += 1;
                }
            }
            cell.rects.truncate(write_idx);
            cell.states.truncate(write_idx);
            cell.has_open_transmission = write_idx > 0;
            if cell.has_open_transmission {
                if write_idx < orig_len {
                    cell.open_bounds = recompute_open_bounds(&cell.rects);
                }
                cell.minimum_coverage[layer] = minimum;
                if has_d {
                    cell.min_last_distance_km[layer] = min_d;
                    cell.max_last_distance_km[layer] = max_d;
                    cell.dist_mask |= bit;
                } else {
                    cell.dist_mask &= !bit;
                }
            } else {
                cell.open_bounds = AngularRect::UNIT;
                cell.minimum_coverage = [1.0; 3];
                cell.min_last_distance_km = [0.0; 3];
                cell.max_last_distance_km = [0.0; 3];
                cell.dist_mask = 0;
            }
            return visible;
        }

        if rect.intersection(cell.open_bounds).is_none() {
            return 0.0;
        }
        self.scratch_rects.clear();
        self.scratch_states.clear();
        let mut visible = 0.0f32;
        let old_min = cell.minimum_coverage[layer];
        let mut touched_min = false;
        let mut any_closed = false;
        let mut any_updated = false;
        let mut write_idx = 0usize;
        let mut read_idx = 0usize;
        let rects_ptr = cell.rects.as_mut_ptr();
        let states_ptr = cell.states.as_mut_ptr();

        macro_rules! process_overlapping_rect {
            ($r:expr, $cur_idx:expr, $overlap:expr) => {{
                let r = $r;
                let cur_idx = $cur_idx;
                let overlap = $overlap;
                let s = unsafe { *states_ptr.add(cur_idx) };
                if s.transmission == 0.0 {
                    any_closed = true;
                } else {
                    let previous = s.family_coverage[layer];
                    if previous >= 1.0 - 1e-6
                        || (!distance_km.is_finite() && coverage <= previous + 1e-6)
                    {
                        if write_idx != cur_idx {
                            unsafe {
                                *rects_ptr.add(write_idx) = r;
                                *states_ptr.add(write_idx) = s;
                            }
                        }
                        write_idx += 1;
                    } else {
                        let mut next_state = s;
                        let delta_vis =
                            next_state.composite_with_distance(layer, coverage, distance_km);
                        if next_state.family_coverage[layer] == previous {
                            if write_idx != cur_idx {
                                unsafe {
                                    *rects_ptr.add(write_idx) = r;
                                    *states_ptr.add(write_idx) = s;
                                }
                            }
                            write_idx += 1;
                        } else {
                            any_updated = true;
                            if previous <= old_min + 1e-6 {
                                touched_min = true;
                            }
                            if overlap.x0 > r.x0 {
                                self.scratch_rects.push(AngularRect {
                                    x1: overlap.x0,
                                    ..r
                                });
                                self.scratch_states.push(s);
                            }
                            if overlap.x1 < r.x1 {
                                self.scratch_rects.push(AngularRect {
                                    x0: overlap.x1,
                                    ..r
                                });
                                self.scratch_states.push(s);
                            }
                            if overlap.y0 > r.y0 {
                                self.scratch_rects.push(AngularRect {
                                    x0: overlap.x0,
                                    x1: overlap.x1,
                                    y1: overlap.y0,
                                    ..r
                                });
                                self.scratch_states.push(s);
                            }
                            if overlap.y1 < r.y1 {
                                self.scratch_rects.push(AngularRect {
                                    x0: overlap.x0,
                                    x1: overlap.x1,
                                    y0: overlap.y1,
                                    ..r
                                });
                                self.scratch_states.push(s);
                            }
                            visible += overlap.area() * delta_vis;
                            if next_state.transmission > 0.0 {
                                let merged_prev = if write_idx > 0
                                    && unsafe {
                                        (*states_ptr.add(write_idx - 1)).eq_bits(&next_state)
                                    } {
                                    let prev_rect = unsafe { *rects_ptr.add(write_idx - 1) };
                                    try_merge_adjacent(prev_rect, overlap)
                                } else {
                                    None
                                };
                                if let Some(merged) = merged_prev {
                                    unsafe {
                                        *rects_ptr.add(write_idx - 1) = merged;
                                    }
                                } else {
                                    unsafe {
                                        *rects_ptr.add(write_idx) = overlap;
                                        *states_ptr.add(write_idx) = next_state;
                                    }
                                    write_idx += 1;
                                }
                            } else {
                                any_closed = true;
                            }
                        }
                    }
                }
            }};
        }

        #[cfg(target_arch = "aarch64")]
        while read_idx + 4 <= orig_len {
            let hit_mask: [u32; 4] = unsafe {
                use std::arch::aarch64::*;
                let r4 = vld4q_f32(rects_ptr.add(read_idx) as *const f32);
                let rx0 = vdupq_n_f32(rect.x0);
                let rx1 = vdupq_n_f32(rect.x1);
                let ry0 = vdupq_n_f32(rect.y0);
                let ry1 = vdupq_n_f32(rect.y1);
                let hx = vandq_u32(vcgtq_f32(r4.1, rx0), vcltq_f32(r4.0, rx1));
                let hy = vandq_u32(vcgtq_f32(r4.3, ry0), vcltq_f32(r4.2, ry1));
                let hit = vandq_u32(hx, hy);
                if vmaxvq_u32(hit) == 0 {
                    if write_idx != read_idx {
                        std::ptr::copy(rects_ptr.add(read_idx), rects_ptr.add(write_idx), 4);
                        std::ptr::copy(states_ptr.add(read_idx), states_ptr.add(write_idx), 4);
                    }
                    read_idx += 4;
                    write_idx += 4;
                    continue;
                }
                std::mem::transmute(hit)
            };
            for (lane, &lane_hit) in hit_mask.iter().enumerate() {
                let cur_idx = read_idx + lane;
                // SAFETY: `write_idx <= cur_idx < orig_len <= cell.rects.len() == cell.states.len()`.
                let r = unsafe { *rects_ptr.add(cur_idx) };
                if lane_hit == 0 {
                    if write_idx != cur_idx {
                        unsafe {
                            *rects_ptr.add(write_idx) = r;
                            *states_ptr.add(write_idx) = *states_ptr.add(cur_idx);
                        }
                    }
                    write_idx += 1;
                    continue;
                }
                let overlap = AngularRect {
                    x0: r.x0.max(rect.x0),
                    x1: r.x1.min(rect.x1),
                    y0: r.y0.max(rect.y0),
                    y1: r.y1.min(rect.y1),
                };
                process_overlapping_rect!(r, cur_idx, overlap);
            }
            read_idx += 4;
        }

        while read_idx < orig_len {
            // Inspect compact 16-byte `AngularRect` before loading 32-byte `CloudState`.
            // SAFETY: `write_idx <= read_idx < orig_len <= cell.rects.len() == cell.states.len()`.
            let r = unsafe { *rects_ptr.add(read_idx) };
            let Some(overlap) = r.intersection(rect) else {
                if write_idx != read_idx {
                    unsafe {
                        *rects_ptr.add(write_idx) = r;
                        *states_ptr.add(write_idx) = *states_ptr.add(read_idx);
                    }
                }
                write_idx += 1;
                read_idx += 1;
                continue;
            };
            process_overlapping_rect!(r, read_idx, overlap);
            read_idx += 1;
        }
        cell.rects.truncate(write_idx);
        cell.states.truncate(write_idx);
        if !self.scratch_rects.is_empty() {
            cell.rects.extend_from_slice(&self.scratch_rects);
            cell.states.extend_from_slice(&self.scratch_states);
        }
        if any_updated && cell.rects.len() >= cell.coalesce_threshold as usize {
            coalesce_exact_rects(
                &mut cell.rects,
                &mut cell.states,
                &mut self.scratch_order,
                &mut self.scratch_rects,
                &mut self.scratch_states,
            );
            cell.coalesce_threshold =
                (cell.rects.len().saturating_add(16)).clamp(32, u16::MAX as usize) as u16;
        }
        cell.has_open_transmission = !cell.rects.is_empty();
        if !cell.has_open_transmission {
            cell.open_bounds = AngularRect::UNIT;
            cell.minimum_coverage = [1.0; 3];
            cell.min_last_distance_km = [0.0; 3];
            cell.max_last_distance_km = [0.0; 3];
            cell.dist_mask = 0;
        } else {
            if any_closed {
                cell.open_bounds = recompute_open_bounds(&cell.rects);
            }
            if touched_min || any_closed {
                let mut minimum = 1.0f32;
                let mut has_d = false;
                let mut min_d = 0.0f32;
                let mut max_d = 0.0f32;
                for state in &cell.states {
                    minimum = minimum.min(state.family_coverage[layer]);
                    record_distance(&mut has_d, &mut min_d, &mut max_d, state, layer, bit);
                }
                cell.minimum_coverage[layer] = minimum;
                if has_d {
                    cell.min_last_distance_km[layer] = min_d;
                    cell.max_last_distance_km[layer] = max_d;
                    cell.dist_mask |= bit;
                } else {
                    cell.dist_mask &= !bit;
                }
            } else if any_updated && distance_km.is_finite() {
                if (cell.dist_mask & bit) == 0 {
                    cell.min_last_distance_km[layer] = distance_km;
                    cell.max_last_distance_km[layer] = distance_km;
                    cell.dist_mask |= bit;
                } else {
                    cell.min_last_distance_km[layer] =
                        cell.min_last_distance_km[layer].min(distance_km);
                    cell.max_last_distance_km[layer] =
                        cell.max_last_distance_km[layer].max(distance_km);
                }
            }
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
            } else if compositor.cells[0].rects.is_empty() {
                1.0
            } else {
                compositor.cells[0]
                    .rects
                    .iter()
                    .map(|rect| rect.area())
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
        let initial_regions = compositor.cells[0].rects.len();
        // Repeated no-op partial coverage <= 0.6 within 90 km must not split regions.
        for d in [110.0, 140.0, 180.0] {
            assert_eq!(compositor.composite_with_distance(0, sub, 0, 0.5, d), 0.0);
            assert_eq!(compositor.cells[0].rects.len(), initial_regions);
        }

        // Uniform cell hit by a no-op rect within 90 km also remains uniform (0 regions).
        let mut uniform = CloudCompositor::new(1);
        assert!(
            (uniform.composite_with_distance(0, AngularRect::UNIT, 0, 0.7, 50.0) - 0.7).abs()
                < 1e-6
        );
        assert_eq!(uniform.composite_with_distance(0, sub, 0, 0.5, 120.0), 0.0);
        assert!(uniform.cells[0].rects.is_empty());
    }

    #[test]
    fn opaque_cover_marks_cell_closed_and_drops_dead_subregions() {
        let mut compositor = CloudCompositor::new(1);
        let left = AngularRect {
            x1: 0.5,
            ..AngularRect::UNIT
        };
        assert!((compositor.composite_with_distance(0, left, 2, 0.4, 20.0) - 0.2).abs() < 1e-6);
        assert!(!compositor.cells[0].rects.is_empty());
        assert!(compositor.cells[0].has_open_transmission);

        // Full opaque cover on whole bin drops all subregions and closes transmission.
        let vis = compositor.composite_with_distance(0, AngularRect::UNIT, 2, 1.0, 30.0);
        assert!((vis - 0.8).abs() < 1e-6);
        assert!(compositor.cells[0].rects.is_empty());
        assert!(!compositor.cells[0].has_open_transmission);
        assert_eq!(
            compositor.composite_with_distance(0, AngularRect::UNIT, 0, 0.9, 500.0),
            0.0
        );
    }

    #[test]
    fn random_overlapping_rects_and_distances_match_unoptimized_reference() {
        #[derive(Clone, Copy)]
        struct Region {
            rect: AngularRect,
            state: CloudState,
        }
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

    #[test]
    fn partial_hits_tighten_minimum_coverage_and_widen_distance_bounds() {
        let mut compositor = CloudCompositor::new(1);
        let left = AngularRect {
            x1: 0.5,
            ..AngularRect::UNIT
        };
        let right = AngularRect {
            x0: 0.5,
            ..AngularRect::UNIT
        };
        let mid = AngularRect {
            x0: 0.25,
            x1: 0.75,
            y0: 0.25,
            y1: 0.75,
        };

        assert!((compositor.composite_with_distance(0, left, 0, 0.6, 100.0) - 0.3).abs() < 1e-6);
        assert_eq!(compositor.cells[0].minimum_coverage[0], 0.0);
        // Completing the right half at 0.6 raises cell-wide minimum to 0.6 and widens distance bounds.
        assert!((compositor.composite_with_distance(0, right, 0, 0.6, 150.0) - 0.3).abs() < 1e-6);
        assert!((compositor.cells[0].minimum_coverage[0] - 0.6).abs() < 1e-6);
        assert_eq!(compositor.cells[0].min_last_distance_km[0], 100.0);
        assert_eq!(compositor.cells[0].max_last_distance_km[0], 150.0);

        // Correlated no-op hit (within 90 km of both 100 km and 150 km) fast-rejects without splitting.
        let count_before = compositor.cells[0].rects.len();
        assert_eq!(
            compositor.composite_with_distance(0, mid, 0, 0.5, 130.0),
            0.0
        );
        assert_eq!(compositor.cells[0].rects.len(), count_before);

        // Decorrelated distant hit (> 90 km from 100 km) is NOT rejected.
        let v_far = compositor.composite_with_distance(0, mid, 0, 0.5, 350.0);
        assert!(v_far > 0.04);

        // Mixed NaN distance preserves finite distance on untouched half after reset.
        compositor.reset();
        assert!((compositor.composite_with_distance(0, left, 1, 0.4, f32::NAN) - 0.2).abs() < 1e-6);
        assert!((compositor.composite_with_distance(0, right, 1, 0.5, 220.0) - 0.25).abs() < 1e-6);
        assert_eq!(compositor.cells[0].dist_mask & (1 << 1), 1 << 1);
        assert_eq!(compositor.cells[0].min_last_distance_km[1], 220.0);
        assert_eq!(compositor.cells[0].max_last_distance_km[1], 220.0);
    }

    #[test]
    fn full_cover_on_multi_region_cell_compacts_opaque_and_matches_reference() {
        let mut compositor = CloudCompositor::new(1);
        let q1 = AngularRect {
            x1: 0.4,
            y1: 0.5,
            ..AngularRect::UNIT
        };
        let q2 = AngularRect {
            x0: 0.4,
            y0: 0.5,
            ..AngularRect::UNIT
        };
        let v1 = compositor.composite_with_distance(0, q1, 0, 1.0, 50.0);
        let v2 = compositor.composite_with_distance(0, q2, 0, 0.5, 80.0);
        // Full-bin thin cover should composite across remaining open regions and compact cleanly.
        let v3 = compositor.composite_with_distance(0, AngularRect::UNIT, 1, 0.5, 120.0);
        let open_area = 1.0 - q1.area();
        let expected_v3 = (open_area - q2.area()) * 0.5 + q2.area() * (0.5 * 0.5);
        assert!((v1 - q1.area()).abs() < 1e-6);
        assert!((v2 - q2.area() * 0.5).abs() < 1e-6);
        assert!((v3 - expected_v3).abs() < 1e-6);
        assert!(compositor.cells[0].has_open_transmission);

        // Full-bin opaque cover clears all regions and closes the cell.
        let v4 = compositor.composite_with_distance(0, AngularRect::UNIT, 2, 1.0, 200.0);
        assert!((v1 + v2 + v3 + v4 - 1.0).abs() < 1e-6);
        assert!(!compositor.cells[0].has_open_transmission);
        assert!(compositor.cells[0].rects.is_empty());
    }

    #[test]
    fn exact_neon_open_bounds_and_coalescing_match_scalar_reference() {
        #[derive(Clone, Copy)]
        struct RefPiece {
            rect: AngularRect,
            state: CloudState,
        }
        fn ref_composite(
            cell: &mut Vec<RefPiece>,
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
            let mut next = Vec::with_capacity(cell.len() + 8);
            let mut visible = 0.0f32;
            for piece in cell.iter() {
                let Some(overlap) = piece.rect.intersection(rect) else {
                    next.push(*piece);
                    continue;
                };
                if piece.rect.x0 < overlap.x0 {
                    next.push(RefPiece {
                        rect: AngularRect {
                            x1: overlap.x0,
                            ..piece.rect
                        },
                        state: piece.state,
                    });
                }
                if overlap.x1 < piece.rect.x1 {
                    next.push(RefPiece {
                        rect: AngularRect {
                            x0: overlap.x1,
                            ..piece.rect
                        },
                        state: piece.state,
                    });
                }
                if piece.rect.y0 < overlap.y0 {
                    next.push(RefPiece {
                        rect: AngularRect {
                            x0: overlap.x0,
                            x1: overlap.x1,
                            y1: overlap.y0,
                            ..piece.rect
                        },
                        state: piece.state,
                    });
                }
                if overlap.y1 < piece.rect.y1 {
                    next.push(RefPiece {
                        rect: AngularRect {
                            x0: overlap.x0,
                            x1: overlap.x1,
                            y0: overlap.y1,
                            ..piece.rect
                        },
                        state: piece.state,
                    });
                }
                let mut updated = piece.state;
                let delta = updated.composite_with_distance(layer, coverage, distance_km);
                visible += overlap.area() * delta;
                if updated.transmission > 0.0 {
                    next.push(RefPiece {
                        rect: overlap,
                        state: updated,
                    });
                }
            }
            *cell = next;
            visible
        }

        let mut fast = CloudCompositor::new(2);
        let mut refs = vec![
            vec![RefPiece {
                rect: AngularRect::UNIT,
                state: CloudState::default(),
            }],
            vec![RefPiece {
                rect: AngularRect::UNIT,
                state: CloudState::default(),
            }],
        ];
        // Build many tiny fragments (> 32 threshold) to exercise both NEON 4-wide path and coalescing.
        let mut seed = 0x9E37_79B9u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        for step in 0..800 {
            if step == 400 {
                fast.reset();
                for r in &mut refs {
                    *r = vec![RefPiece {
                        rect: AngularRect::UNIT,
                        state: CloudState::default(),
                    }];
                }
            }
            let idx = (step % 2) as usize;
            let x0 = (next() % 16) as f32 / 16.0;
            let x1 = ((next() % 16) as f32 / 16.0).max(x0);
            let y0 = (next() % 16) as f32 / 16.0;
            let y1 = ((next() % 16) as f32 / 16.0).max(y0);
            let rect = AngularRect { x0, x1, y0, y1 };
            let layer = (next() % 3) as usize;
            let cov = (next() % 102) as f32 / 100.0;
            let dist = if step % 3 == 0 {
                f32::NAN
            } else {
                10.0 + (next() % 380) as f32
            };
            let v_fast = fast.composite_with_distance(idx, rect, layer, cov, dist);
            let v_ref = ref_composite(&mut refs[idx], rect, layer, cov, dist);
            assert!(
                (v_fast - v_ref).abs() <= 1e-5,
                "step={step} idx={idx} v_fast={v_fast} v_ref={v_ref}"
            );
        }
    }

    #[test]
    fn open_bounds_fast_rejects_and_coalescing_collapses_identical_tiles() {
        let mut compositor = CloudCompositor::new(1);
        let left_closed = AngularRect {
            x0: 0.0,
            x1: 0.5,
            y0: 0.0,
            y1: 1.0,
        };
        assert!((compositor.composite(0, left_closed, 0, 1.0) - 0.5).abs() < 1e-6);
        assert!(compositor.cells[0].open_bounds.x0 >= 0.5);
        // Query completely inside closed half returns 0 via open_bounds.
        let query_closed = AngularRect {
            x0: 0.1,
            x1: 0.4,
            y0: 0.2,
            y1: 0.8,
        };
        assert_eq!(compositor.composite(0, query_closed, 1, 0.5), 0.0);

        // Fragment a fresh cell with an 8x6 grid of identical layer-0 coverage -> exceeds threshold 32 and collapses to 1 rect.
        compositor.reset();
        let mut total = 0.0f32;
        for gx in 0..8 {
            for gy in 0..6 {
                let r = AngularRect {
                    x0: gx as f32 / 8.0,
                    x1: (gx + 1) as f32 / 8.0,
                    y0: gy as f32 / 6.0,
                    y1: (gy + 1) as f32 / 6.0,
                };
                total += compositor.composite(0, r, 0, 0.4);
            }
        }
        assert!((total - 0.4).abs() < 1e-5);
        assert!(compositor.cells[0].rects.len() < 32);
        let cell0 = &mut compositor.cells[0];
        coalesce_exact_rects(
            &mut cell0.rects,
            &mut cell0.states,
            &mut compositor.scratch_order,
            &mut compositor.scratch_rects,
            &mut compositor.scratch_states,
        );
        assert_eq!(compositor.cells[0].rects.len(), 1);
        let collapsed = compositor.cells[0].rects[0];
        assert_eq!(
            (collapsed.x0, collapsed.x1, collapsed.y0, collapsed.y1),
            (0.0, 1.0, 0.0, 1.0)
        );
        // Subsequent full hit on layer 1 yields 0.6 * 0.6 = 0.36.
        assert!((compositor.composite(0, AngularRect::UNIT, 1, 0.6) - 0.36).abs() < 1e-6);
    }
}
