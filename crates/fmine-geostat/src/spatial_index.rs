//! Anisotropic whitened-metric Morton/Z-order SFC + Metric Ball-Tree spatial index (`NB-21.1`,
//! plan §13.1, `INV-010`).
//!
//! Determinism: BitwisePortable (IEEE-754 `+ − × ÷`, `fmine_core::det::sqrt`, integer Morton codes,
//! ordered `BTreeMap` hole caps, and exact canonical tie-breaking).
//!
//! - **Whitened ellipsoid metric (`u = L⁻¹ R x`):** transforms world coordinates into the search
//!   ellipsoid's rotated, range-scaled frame so Euclidean distance in `u`-space equals exact
//!   anisotropic lag distance `d_Γ(x, y)`. Unlike a naive Euclidean KD-tree, this preserves exact
//!   branch-and-bound pruning under extreme 20:1 geological anisotropy.
//! - **Bit-identical parity with brute-force scan:** each Ball-Tree bounding radius carries a
//!   conservative IEEE-754 slack `(1 + 1e-11) + 1e-12`, and leaves evaluate the exact displacement
//!   `F · (x_i − target)` identical to `OkParams::neighbours`, guaranteeing zero false pruning and
//!   100% bit-identical neighbour sets and kriging weights across rotated 20:1 ellipsoids, octant
//!   caps, per-hole caps, and distance ties.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use fmine_core::det;

use crate::model::{Ranges, Rotation, check_ranges, frame};
use crate::samples::SampleSet;
use crate::{GeostatError, Length, Qty, RangeReachFactor, WhitenedDistance, q3};

/// Maximum samples kept inside one Ball-Tree leaf before subdividing.
const LEAF_CAPACITY: usize = 16;
/// Conservative relative rounding margin on whitened bounding radii to guarantee zero false pruning.
const PRUNE_REL_SLACK: f64 = 1.0 + 1e-11;
/// Conservative additive rounding margin on whitened bounding radii.
const PRUNE_ABS_SLACK: f64 = 1e-12;

/// Deterministic tie-breaking policy when two samples share identical whitened distance to a target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TieBreakMode {
    /// Break ties by ascending sample index in `SampleSet::samples()` (exact `kt3d` / `OkParams` parity).
    #[default]
    SampleIndex,
    /// Permutation-invariant tie-break by `(hole_name, interval_id, sample_index)`.
    HoleAndInterval,
}

/// Neighbourhood selection constraints supporting `kt3d`-style octant and per-hole caps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchConstraints {
    /// Maximum total samples selected (`>= 1`).
    pub max_samples: usize,
    /// Minimum samples required (carried for downstream estimator checks).
    pub min_samples: usize,
    /// Multiplicative radius bound in whitened ellipsoid space (default `1.0` = unit search ellipsoid).
    pub search_radius_scale: Qty<RangeReachFactor>,
    /// Optional `kt3d` octant cap: maximum samples retained in each of the 8 rotated whitened octants.
    pub max_per_octant: Option<usize>,
    /// Optional drillhole cap: maximum samples retained from any single drillhole.
    pub max_per_hole: Option<usize>,
    /// Canonical tie-breaking mode.
    pub tie_break: TieBreakMode,
}

impl SearchConstraints {
    /// Standard unit-ellipsoid `k`-NN search with no octant or per-hole caps (`OkParams` parity).
    #[must_use]
    pub const fn unconstrained(min_samples: usize, max_samples: usize) -> Self {
        Self {
            max_samples,
            min_samples,
            search_radius_scale: Qty::new(1.0),
            max_per_octant: None,
            max_per_hole: None,
            tie_break: TieBreakMode::SampleIndex,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), GeostatError> {
        if self.max_samples == 0 {
            return Err(GeostatError::invalid(
                "search_constraints.max_samples",
                "max_samples must be >= 1",
            ));
        }
        let r = self.search_radius_scale.value();
        if !r.is_finite() || r <= 0.0 {
            return Err(GeostatError::invalid(
                "search_constraints.search_radius_scale",
                format!("search_radius_scale {r} must be positive and finite"),
            ));
        }
        if let Some(oct) = self.max_per_octant
            && oct == 0
        {
            return Err(GeostatError::invalid(
                "search_constraints.max_per_octant",
                "max_per_octant must be >= 1 when set",
            ));
        }
        if let Some(ph) = self.max_per_hole
            && ph == 0
        {
            return Err(GeostatError::invalid(
                "search_constraints.max_per_hole",
                "max_per_hole must be >= 1 when set",
            ));
        }
        Ok(())
    }
}

/// One neighbour returned by [`AnisotropicSpatialIndex::query`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NeighbourHit {
    /// Original sample index inside the indexed [`SampleSet`].
    pub sample_index: usize,
    /// Exact whitened ellipsoid distance `d_Γ = ‖F · (x_i − target)‖₂`.
    pub whitened_distance: Qty<WhitenedDistance>,
    /// Octant index `0..8` of the rotated whitened displacement `F · (x_i − target)`.
    pub octant: u8,
    /// Hole index (`Sample::hole`) for drillhole diversity checks.
    pub hole: u32,
}

/// Diagnostic counters from one spatial-index query (pure telemetry; never changes answers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryStats {
    /// Tree nodes visited during branch-and-bound search.
    pub nodes_visited: usize,
    /// Tree subtrees pruned without inspecting their leaves.
    pub nodes_pruned: usize,
    /// Leaf points whose exact displacement was evaluated.
    pub points_evaluated: usize,
}

#[derive(Clone, Debug)]
struct IndexedPoint {
    sample_index: usize,
    hole: u32,
    pos: [f64; 3],
    u: [f64; 3],
    morton: u64,
}

#[derive(Clone, Debug)]
enum BallNode {
    Leaf {
        center_u: [f64; 3],
        radius_u: f64,
        start: usize,
        end: usize,
    },
    Internal {
        center_u: [f64; 3],
        radius_u: f64,
        left: usize,
        right: usize,
    },
}

impl BallNode {
    #[inline]
    const fn center_u(&self) -> [f64; 3] {
        match *self {
            Self::Leaf { center_u, .. } | Self::Internal { center_u, .. } => center_u,
        }
    }

    #[inline]
    const fn radius_u(&self) -> f64 {
        match *self {
            Self::Leaf { radius_u, .. } | Self::Internal { radius_u, .. } => radius_u,
        }
    }
}

/// Whitened-metric Morton/Z-order + Metric Ball-Tree spatial index over a [`SampleSet`].
#[derive(Clone, Debug)]
pub struct AnisotropicSpatialIndex {
    frame: [[f64; 3]; 3],
    /// Reference origin subtracted before whitening to avoid catastrophic cancellation in UTM frames.
    origin_raw: [f64; 3],
    holes: Vec<String>,
    interval_ids: Vec<String>,
    points: Vec<IndexedPoint>,
    nodes: Vec<BallNode>,
}

impl AnisotropicSpatialIndex {
    /// Build an anisotropic spatial index over `samples` in the ellipsoid metric defined by
    /// `(radii, rotation)`. Optional `interval_ids` (same length as `samples.samples()`) enables
    /// permutation-invariant [`TieBreakMode::HoleAndInterval`] ordering.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `radii` or `rotation` is outside domain, or if `interval_ids`
    /// is supplied with length differing from `samples.samples().len()`.
    pub fn build(
        samples: &SampleSet,
        radii: Ranges,
        rotation: Rotation,
        interval_ids: Option<Vec<String>>,
    ) -> Result<Self, GeostatError> {
        check_ranges("spatial_index.radii", &radii)?;
        rotation.check("spatial_index.rotation")?;
        let raw_samples = samples.samples();
        let interval_ids = match interval_ids {
            Some(ids) => {
                if ids.len() != raw_samples.len() {
                    return Err(GeostatError::invalid(
                        "spatial_index.interval_ids",
                        format!(
                            "expected {} interval ids to match sample count, got {}",
                            raw_samples.len(),
                            ids.len()
                        ),
                    ));
                }
                ids
            }
            None => Vec::new(),
        };

        let f = frame(&rotation, &radii);
        let holes = samples.holes().to_vec();
        let origin_raw = raw_samples.first().map_or([0.0; 3], |s| {
            [s.east_m.value(), s.north_m.value(), s.up_m.value()]
        });
        let mut min_u = [f64::INFINITY; 3];
        let mut max_u = [f64::NEG_INFINITY; 3];

        let mut points: Vec<IndexedPoint> = Vec::with_capacity(raw_samples.len());
        for (idx, s) in raw_samples.iter().enumerate() {
            let pos = [s.east_m.value(), s.north_m.value(), s.up_m.value()];
            let rel = [
                pos[0] - origin_raw[0],
                pos[1] - origin_raw[1],
                pos[2] - origin_raw[2],
            ];
            let u = mat_mul_vec(&f, rel);
            for axis in 0..3 {
                if u[axis] < min_u[axis] {
                    min_u[axis] = u[axis];
                }
                if u[axis] > max_u[axis] {
                    max_u[axis] = u[axis];
                }
            }
            points.push(IndexedPoint {
                sample_index: idx,
                hole: s.hole,
                pos,
                u,
                morton: 0,
            });
        }

        // Assign deterministic 63-bit Z-order Morton codes in whitened ellipsoid space.
        let mut span = [0.0_f64; 3];
        for axis in 0..3 {
            let s = max_u[axis] - min_u[axis];
            span[axis] = if s.is_finite() && s > 0.0 { s } else { 1.0 };
        }
        const MAX_Q: f64 = ((1_u32 << 21) - 1) as f64;
        for pt in &mut points {
            let qx = quantize_21((pt.u[0] - min_u[0]) / span[0], MAX_Q);
            let qy = quantize_21((pt.u[1] - min_u[1]) / span[1], MAX_Q);
            let qz = quantize_21((pt.u[2] - min_u[2]) / span[2], MAX_Q);
            pt.morton = morton_3d(qx, qy, qz);
        }

        // Canonical Morton sort for cache locality and deterministic tree layout.
        points.sort_by(|a, b| {
            a.morton
                .cmp(&b.morton)
                .then_with(|| holes[a.hole as usize].cmp(&holes[b.hole as usize]))
                .then_with(|| a.sample_index.cmp(&b.sample_index))
        });

        let mut nodes = Vec::new();
        if !points.is_empty() {
            let len = points.len();
            build_node(&mut points, 0, len, &mut nodes);
        }

        Ok(Self {
            frame: f,
            origin_raw,
            holes,
            interval_ids,
            points,
            nodes,
        })
    }

    /// Number of indexed samples.
    #[must_use]
    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// Returns `true` when zero samples are indexed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Number of nodes in the metric Ball-Tree.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Returns the whitened coordinates `u = L⁻¹ R x` for `point` (`east, north, up`, m).
    #[must_use]
    pub fn whiten(&self, point: [Qty<Length>; 3]) -> [Qty<WhitenedDistance>; 3] {
        let u = mat_mul_vec(&self.frame, q3(point));
        [Qty::new(u[0]), Qty::new(u[1]), Qty::new(u[2])]
    }

    /// Query nearest neighbours of `target` satisfying `constraints`, returning hits in canonical
    /// distance-ascending tie-broken order along with branch-and-bound pruning telemetry.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `target` contains non-finite coordinates or `constraints` is invalid.
    pub fn query(
        &self,
        target: [Qty<Length>; 3],
        constraints: &SearchConstraints,
    ) -> Result<(Vec<NeighbourHit>, QueryStats), GeostatError> {
        constraints.validate()?;
        let target_raw = q3(target);
        if target_raw.iter().any(|c| !c.is_finite()) {
            return Err(GeostatError::invalid(
                "spatial_index.target",
                format!("{target_raw:?} is not a finite point"),
            ));
        }
        let mut stats = QueryStats {
            nodes_visited: 0,
            nodes_pruned: 0,
            points_evaluated: 0,
        };
        if self.nodes.is_empty() {
            return Ok((Vec::new(), stats));
        }

        let rel_target = [
            target_raw[0] - self.origin_raw[0],
            target_raw[1] - self.origin_raw[1],
            target_raw[2] - self.origin_raw[2],
        ];
        let target_u = mat_mul_vec(&self.frame, rel_target);
        let max_r = constraints.search_radius_scale.value();
        let max_r2 = max_r * max_r;
        let max_r_prune = max_r * PRUNE_REL_SLACK + PRUNE_ABS_SLACK;

        let unconstrained_knn =
            constraints.max_per_octant.is_none() && constraints.max_per_hole.is_none();

        if unconstrained_knn {
            // Fast O(log N) branch-and-bound k-NN with dynamic upper-bound tightening.
            let mut best: Vec<Candidate> = Vec::with_capacity(constraints.max_samples + 1);
            let mut bound_u = max_r_prune;
            self.search_knn_node(
                0,
                target_raw,
                target_u,
                max_r2,
                constraints.max_samples,
                constraints.tie_break,
                &mut bound_u,
                &mut best,
                &mut stats,
            );
            best.sort_by(|a, b| self.cmp_candidate(a, b, constraints.tie_break));
            best.truncate(constraints.max_samples);
            let hits = best
                .into_iter()
                .map(|c| NeighbourHit {
                    sample_index: c.sample_index,
                    whitened_distance: Qty::new(det::sqrt(c.d2)),
                    octant: c.octant,
                    hole: c.hole,
                })
                .collect();
            return Ok((hits, stats));
        }

        // Constrained octant / per-hole search: prune all subtrees outside search ellipsoid in
        // O(log N), then apply exact canonical tie-broken octant & per-hole caps.
        let mut candidates: Vec<Candidate> = Vec::new();
        self.collect_within_radius(
            0,
            target_raw,
            target_u,
            max_r2,
            max_r_prune,
            &mut candidates,
            &mut stats,
        );
        candidates.sort_by(|a, b| self.cmp_candidate(a, b, constraints.tie_break));

        let mut octant_counts = [0_usize; 8];
        let mut hole_counts: BTreeMap<u32, usize> = BTreeMap::new();
        let mut selected = Vec::with_capacity(constraints.max_samples.min(candidates.len()));

        for c in candidates {
            if let Some(oct_cap) = constraints.max_per_octant
                && octant_counts[usize::from(c.octant)] >= oct_cap
            {
                continue;
            }
            if let Some(hole_cap) = constraints.max_per_hole
                && *hole_counts.get(&c.hole).unwrap_or(&0) >= hole_cap
            {
                continue;
            }
            octant_counts[usize::from(c.octant)] += 1;
            *hole_counts.entry(c.hole).or_insert(0) += 1;
            selected.push(NeighbourHit {
                sample_index: c.sample_index,
                whitened_distance: Qty::new(det::sqrt(c.d2)),
                octant: c.octant,
                hole: c.hole,
            });
            if selected.len() == constraints.max_samples {
                break;
            }
        }
        Ok((selected, stats))
    }

    /// Reference exact brute-force search with identical semantics (used for parity audits and tests).
    ///
    /// # Errors
    /// Same as [`Self::query`].
    pub fn brute_force_query(
        &self,
        samples: &SampleSet,
        target: [Qty<Length>; 3],
        constraints: &SearchConstraints,
    ) -> Result<Vec<NeighbourHit>, GeostatError> {
        constraints.validate()?;
        let target_raw = q3(target);
        if target_raw.iter().any(|c| !c.is_finite()) {
            return Err(GeostatError::invalid(
                "spatial_index.target",
                format!("{target_raw:?} is not a finite point"),
            ));
        }
        let max_r = constraints.search_radius_scale.value();
        let max_r2 = max_r * max_r;
        let mut candidates = Vec::new();
        for (idx, s) in samples.samples().iter().enumerate() {
            let pos = [s.east_m.value(), s.north_m.value(), s.up_m.value()];
            let (d2, octant) = exact_whitened_d2_and_octant(&self.frame, pos, target_raw);
            if d2 <= max_r2 {
                candidates.push(Candidate {
                    d2,
                    sample_index: idx,
                    hole: s.hole,
                    octant,
                });
            }
        }
        candidates.sort_by(|a, b| self.cmp_candidate(a, b, constraints.tie_break));

        let mut octant_counts = [0_usize; 8];
        let mut hole_counts: BTreeMap<u32, usize> = BTreeMap::new();
        let mut selected = Vec::with_capacity(constraints.max_samples.min(candidates.len()));
        for c in candidates {
            if let Some(oct_cap) = constraints.max_per_octant
                && octant_counts[usize::from(c.octant)] >= oct_cap
            {
                continue;
            }
            if let Some(hole_cap) = constraints.max_per_hole
                && *hole_counts.get(&c.hole).unwrap_or(&0) >= hole_cap
            {
                continue;
            }
            octant_counts[usize::from(c.octant)] += 1;
            *hole_counts.entry(c.hole).or_insert(0) += 1;
            selected.push(NeighbourHit {
                sample_index: c.sample_index,
                whitened_distance: Qty::new(det::sqrt(c.d2)),
                octant: c.octant,
                hole: c.hole,
            });
            if selected.len() == constraints.max_samples {
                break;
            }
        }
        Ok(selected)
    }

    #[allow(clippy::too_many_arguments)]
    fn search_knn_node(
        &self,
        node_idx: usize,
        target_raw: [f64; 3],
        target_u: [f64; 3],
        max_r2: f64,
        k: usize,
        tie_break: TieBreakMode,
        bound_u: &mut f64,
        best: &mut Vec<Candidate>,
        stats: &mut QueryStats,
    ) {
        let node = &self.nodes[node_idx];
        let lb = lower_bound_u(target_u, node.center_u(), node.radius_u());
        if lb > *bound_u {
            stats.nodes_pruned += 1;
            return;
        }
        stats.nodes_visited += 1;

        match *node {
            BallNode::Leaf { start, end, .. } => {
                for pt in &self.points[start..end] {
                    stats.points_evaluated += 1;
                    let (d2, octant) =
                        exact_whitened_d2_and_octant(&self.frame, pt.pos, target_raw);
                    if d2 > max_r2 {
                        continue;
                    }
                    let cand = Candidate {
                        d2,
                        sample_index: pt.sample_index,
                        hole: pt.hole,
                        octant,
                    };
                    if best.len() < k {
                        insert_sorted(best, cand, |a, b| self.cmp_candidate(a, b, tie_break));
                        if best.len() == k
                            && let Some(worst) = best.last()
                        {
                            let new_bound = det::sqrt(worst.d2) * PRUNE_REL_SLACK + PRUNE_ABS_SLACK;
                            if new_bound < *bound_u {
                                *bound_u = new_bound;
                            }
                        }
                    } else if let Some(worst) = best.last()
                        && self.cmp_candidate(&cand, worst, tie_break) == Ordering::Less
                    {
                        best.pop();
                        insert_sorted(best, cand, |a, b| self.cmp_candidate(a, b, tie_break));
                        if let Some(new_worst) = best.last() {
                            let new_bound =
                                det::sqrt(new_worst.d2) * PRUNE_REL_SLACK + PRUNE_ABS_SLACK;
                            if new_bound < *bound_u {
                                *bound_u = new_bound;
                            }
                        }
                    }
                }
            }
            BallNode::Internal { left, right, .. } => {
                let lb_l = lower_bound_u(
                    target_u,
                    self.nodes[left].center_u(),
                    self.nodes[left].radius_u(),
                );
                let lb_r = lower_bound_u(
                    target_u,
                    self.nodes[right].center_u(),
                    self.nodes[right].radius_u(),
                );
                let (first, second, second_lb) = if lb_l <= lb_r {
                    (left, right, lb_r)
                } else {
                    (right, left, lb_l)
                };
                self.search_knn_node(
                    first, target_raw, target_u, max_r2, k, tie_break, bound_u, best, stats,
                );
                if second_lb <= *bound_u {
                    self.search_knn_node(
                        second, target_raw, target_u, max_r2, k, tie_break, bound_u, best, stats,
                    );
                } else {
                    stats.nodes_pruned += 1;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_within_radius(
        &self,
        node_idx: usize,
        target_raw: [f64; 3],
        target_u: [f64; 3],
        max_r2: f64,
        max_r_prune: f64,
        out: &mut Vec<Candidate>,
        stats: &mut QueryStats,
    ) {
        let node = &self.nodes[node_idx];
        let lb = lower_bound_u(target_u, node.center_u(), node.radius_u());
        if lb > max_r_prune {
            stats.nodes_pruned += 1;
            return;
        }
        stats.nodes_visited += 1;
        match *node {
            BallNode::Leaf { start, end, .. } => {
                for pt in &self.points[start..end] {
                    stats.points_evaluated += 1;
                    let (d2, octant) =
                        exact_whitened_d2_and_octant(&self.frame, pt.pos, target_raw);
                    if d2 <= max_r2 {
                        out.push(Candidate {
                            d2,
                            sample_index: pt.sample_index,
                            hole: pt.hole,
                            octant,
                        });
                    }
                }
            }
            BallNode::Internal { left, right, .. } => {
                self.collect_within_radius(
                    left,
                    target_raw,
                    target_u,
                    max_r2,
                    max_r_prune,
                    out,
                    stats,
                );
                self.collect_within_radius(
                    right,
                    target_raw,
                    target_u,
                    max_r2,
                    max_r_prune,
                    out,
                    stats,
                );
            }
        }
    }

    fn cmp_candidate(&self, a: &Candidate, b: &Candidate, mode: TieBreakMode) -> Ordering {
        a.d2.total_cmp(&b.d2).then_with(|| match mode {
            TieBreakMode::SampleIndex => a.sample_index.cmp(&b.sample_index),
            TieBreakMode::HoleAndInterval => self.holes[a.hole as usize]
                .cmp(&self.holes[b.hole as usize])
                .then_with(|| {
                    let ia = self
                        .interval_ids
                        .get(a.sample_index)
                        .map_or("", String::as_str);
                    let ib = self
                        .interval_ids
                        .get(b.sample_index)
                        .map_or("", String::as_str);
                    ia.cmp(ib)
                })
                .then_with(|| a.sample_index.cmp(&b.sample_index)),
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Candidate {
    d2: f64,
    sample_index: usize,
    hole: u32,
    octant: u8,
}

fn insert_sorted<T>(vec: &mut Vec<T>, item: T, mut cmp: impl FnMut(&T, &T) -> Ordering) {
    let pos = vec
        .binary_search_by(|probe| cmp(probe, &item))
        .unwrap_or_else(|i| i);
    vec.insert(pos, item);
}

fn build_node(
    points: &mut [IndexedPoint],
    start: usize,
    end: usize,
    nodes: &mut Vec<BallNode>,
) -> usize {
    let slice = &points[start..end];
    let count = slice.len();
    let mut center_u = [0.0_f64; 3];
    for pt in slice {
        center_u[0] += pt.u[0];
        center_u[1] += pt.u[1];
        center_u[2] += pt.u[2];
    }
    let inv = 1.0 / (count as f64);
    center_u[0] *= inv;
    center_u[1] *= inv;
    center_u[2] *= inv;

    let mut max_d2 = 0.0_f64;
    for pt in slice {
        let d2 = sq_dist_u(pt.u, center_u);
        if d2 > max_d2 {
            max_d2 = d2;
        }
    }
    let radius_u = det::sqrt(max_d2) * PRUNE_REL_SLACK + PRUNE_ABS_SLACK;

    let my_idx = nodes.len();
    if count <= LEAF_CAPACITY {
        nodes.push(BallNode::Leaf {
            center_u,
            radius_u,
            start,
            end,
        });
        return my_idx;
    }

    // Split along the whitened axis of widest spread using deterministic total_cmp median.
    let mut min_u = [f64::INFINITY; 3];
    let mut max_u = [f64::NEG_INFINITY; 3];
    for pt in slice {
        for axis in 0..3 {
            if pt.u[axis] < min_u[axis] {
                min_u[axis] = pt.u[axis];
            }
            if pt.u[axis] > max_u[axis] {
                max_u[axis] = pt.u[axis];
            }
        }
    }
    let mut split_axis = 0_usize;
    let mut best_spread = max_u[0] - min_u[0];
    for axis in 1..3 {
        let sp = max_u[axis] - min_u[axis];
        if sp > best_spread {
            best_spread = sp;
            split_axis = axis;
        }
    }

    points[start..end].sort_by(|a, b| {
        a.u[split_axis]
            .total_cmp(&b.u[split_axis])
            .then_with(|| a.morton.cmp(&b.morton))
            .then_with(|| a.sample_index.cmp(&b.sample_index))
    });
    let mid = start + count / 2;

    nodes.push(BallNode::Internal {
        center_u,
        radius_u,
        left: 0,
        right: 0,
    });
    let left = build_node(points, start, mid, nodes);
    let right = build_node(points, mid, end, nodes);
    nodes[my_idx] = BallNode::Internal {
        center_u,
        radius_u,
        left,
        right,
    };
    my_idx
}

#[inline]
fn mat_mul_vec(f: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        f[0][0] * v[0] + f[0][1] * v[1] + f[0][2] * v[2],
        f[1][0] * v[0] + f[1][1] * v[1] + f[1][2] * v[2],
        f[2][0] * v[0] + f[2][1] * v[1] + f[2][2] * v[2],
    ]
}

#[inline]
fn exact_whitened_d2_and_octant(f: &[[f64; 3]; 3], pos: [f64; 3], target: [f64; 3]) -> (f64, u8) {
    let lag = [pos[0] - target[0], pos[1] - target[1], pos[2] - target[2]];
    let c0 = f[0][0] * lag[0] + f[0][1] * lag[1] + f[0][2] * lag[2];
    let c1 = f[1][0] * lag[0] + f[1][1] * lag[1] + f[1][2] * lag[2];
    let c2 = f[2][0] * lag[0] + f[2][1] * lag[1] + f[2][2] * lag[2];
    let d2 = c0 * c0 + c1 * c1 + c2 * c2;
    let octant = (u8::from(c0 >= 0.0) << 2) | (u8::from(c1 >= 0.0) << 1) | u8::from(c2 >= 0.0);
    (d2, octant)
}

#[inline]
fn sq_dist_u(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d0 = a[0] - b[0];
    let d1 = a[1] - b[1];
    let d2 = a[2] - b[2];
    d0 * d0 + d1 * d1 + d2 * d2
}

#[inline]
fn lower_bound_u(target_u: [f64; 3], center_u: [f64; 3], radius_u: f64) -> f64 {
    let d = det::sqrt(sq_dist_u(target_u, center_u));
    // Scale-aware rounding cushion accounts for IEEE-754 discrepancy between
    // `F·(x - origin) - F·(t - origin)` and `F·(x - t)` even at extreme UTM offsets.
    let coord_scale = target_u[0]
        .abs()
        .max(target_u[1].abs())
        .max(target_u[2].abs())
        .max(center_u[0].abs())
        .max(center_u[1].abs())
        .max(center_u[2].abs());
    let cushion = 1e-10 * (1.0 + coord_scale);
    (d - radius_u - cushion).max(0.0)
}

#[inline]
fn quantize_21(norm: f64, max_q: f64) -> u32 {
    let clamped = if norm.is_finite() {
        norm.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (clamped * max_q) as u32
}

/// Bit-interleaves three 21-bit integers into a 63-bit 3D Z-order Morton code.
#[inline]
pub(crate) const fn morton_3d(x: u32, y: u32, z: u32) -> u64 {
    split_by_3(x) | (split_by_3(y) << 1) | (split_by_3(z) << 2)
}

#[inline]
const fn split_by_3(a: u32) -> u64 {
    let mut x = (a as u64) & 0x001f_ffff;
    x = (x | (x << 32)) & 0x001f_0000_0000_ffff;
    x = (x | (x << 16)) & 0x001f_0000_ff00_00ff;
    x = (x | (x << 8)) & 0x100f_00f0_0f00_f00f;
    x = (x | (x << 4)) & 0x10c3_0c30_c30c_30c3;
    x = (x | (x << 2)) & 0x1249_2492_4924_9249;
    x
}
