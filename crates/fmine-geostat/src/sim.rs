//! Conditional and unconditional Gaussian simulation on keyed Philox streams (`BD-239`),
//! regenerate-don't-store voxel bricks with compact SMU summaries (`BD-240`, `G-STRATA-5`, `GB-10`),
//! support-consistent physical-space regularization (`G-STRATA-11`), and soft-contact CRN blending
//! (`BD-317`, `GB-12`, plan §13.4–§13.5).
//!
//! Determinism: BitwisePortable (`+ − × ÷`, `sqrt`, `floor`; `exp`, `ln`, `sin_cos`, `cos`, `norm_cdf`,
//! `norm_ppf` through `fmine_core::det`; counter-based `PhiloxStream` keyed by `RngKey`; Cholesky solves
//! through `fmine_numerics::cholesky_solve`; every sum and sort runs in a fixed order).
//!
//! Public functions obey `L-6` (no bare `f64` parameters in `pub fn` signatures).

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_1_PI, PI, SQRT_2};

use fmine_core::det;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_geom::vdb::VdbGrid;
pub use fmine_geom::vdb::VdbStats;
use fmine_numerics::cholesky_solve;

use crate::krige::{MAX_NEIGHBOURS, Search};
use crate::model::{Model, Shape, check_ranges, frame};
use crate::{
    ContainedMetal, Correlation, Dry, DryBulkDensity, GeostatError, Length, Mass, NormalScoreUnit,
    Probability, Qty, SampleValue, TailPower, Variance, Volume, l3, q3,
};

/// Edge length (nodes per axis) of a sparse leaf realization brick (8×8×8 = 512 nodes, plan §13.5).
pub const BRICK_EDGE: usize = 8;

/// Number of nodes inside one `8×8×8` realization brick.
pub const BRICK_NODES: usize = BRICK_EDGE * BRICK_EDGE * BRICK_EDGE;

/// Maximum turning-bands lines permitted per structure.
pub const MAX_TURNING_BANDS_LINES: usize = 4_096;

/// Maximum magnitude of each brick coordinate axis (21-bit biased encoding fits 3 axes in 63 bits).
pub const MAX_BRICK_COORD: i32 = (1 << 20) - 1;

/// Canonical partition name for domain-agnostic background Philox streams (`BD-317`, plan §13.5).
pub const STRATA_BG_PARTITION_NAME: &str = "strata_bg";

/// Canonical `"strata_bg"` partition hash (`u32`, little-endian prefix of `BLAKE3(b"strata_bg")`).
#[must_use]
pub fn strata_bg_partition() -> u32 {
    let d = blake3_hash(STRATA_BG_PARTITION_NAME.as_bytes());
    let b = d.as_bytes();
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Construct a domain-agnostic background [`RngKey`] for soft-contact Common Random Numbers (`BD-317`, plan §13.5).
///
/// The `partition` is keyed to `"strata_bg"` and `domain` is fixed to `0`, so shifting a domain contact surface
/// does not alter the underlying Philox innovation stream.
#[must_use]
pub fn background_rng_key(seed_root: u64, var_group: u32, realization: u32, brick: u64) -> RngKey {
    RngKey {
        seed_root,
        partition: strata_bg_partition(),
        domain: 0,
        var_group,
        realization,
        brick,
    }
}

/// A value in standard normal-score space $\mathcal{N}(0, 1)$.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalScore(pub Qty<NormalScoreUnit>);

/// A value in original physical units (e.g. g/t Au, % Cu, t/m³).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OriginalValue(pub Qty<SampleValue>);

/// Stationary prior mean in Gaussian space (usually `GaussianMean(Qty::new(0.0))` for standard normal scores).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GaussianMean(pub Qty<NormalScoreUnit>);

/// Signed distance $\phi(x)$ to a geological contact surface, m (positive inside domain A, negative in domain B).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SignedDistanceM(pub Qty<Length>);

/// Logistic transition half-width $\ell > 0$ across a soft contact, m.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransitionWidthM(pub Qty<Length>);

/// Cross-correlation $\rho_{ab} \in (-1, 1]$ between domain A and domain B Gaussian fields at a contact node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrossCorrelation(pub Qty<Correlation>);

/// Tail extrapolation parameters for normal-score back-transformation (GSLIB `backtr` power-law tails).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TailModel {
    /// Minimum physical value attained in the lower tail ($z_{\min} \le \min_i z_i$).
    pub lower_bound: Qty<SampleValue>,
    /// Maximum physical value attained in the upper tail ($z_{\max} \ge \max_i z_i$).
    pub upper_bound: Qty<SampleValue>,
    /// Lower-tail power parameter $\omega_{\text{low}} > 0$ (`1.0` = linear in CDF).
    pub lower_power: Qty<TailPower>,
    /// Upper-tail power parameter $\omega_{\text{high}} > 0$ (`1.0` = linear in CDF).
    pub upper_power: Qty<TailPower>,
}

impl TailModel {
    /// Linear-in-CDF tails bounded at `[lower_bound, upper_bound]`.
    #[must_use]
    pub const fn linear(lower_bound: OriginalValue, upper_bound: OriginalValue) -> Self {
        Self {
            lower_bound: lower_bound.0,
            upper_bound: upper_bound.0,
            lower_power: Qty::new(1.0),
            upper_power: Qty::new(1.0),
        }
    }
}

/// Empirical normal-score anamorphosis transform (`BD-239`, `G-STRATA-11`).
///
/// Maps an arbitrary finite sample distribution to standard normal scores using Hazen plotting positions
/// $p_k = (k + 0.5) / n$ with deterministic tie-breaking by original sample index, and inverts monotonically
/// via piecewise-linear interpolation plus GSLIB power tails.
#[derive(Clone, Debug, PartialEq)]
pub struct NormalScoreTransform {
    /// Sorted original sample values $z_{(0)} \le \dots \le z_{(n-1)}$.
    sorted_values: Vec<f64>,
    /// Corresponding plotting positions $p_k = (k + 0.5) / n$.
    probs: Vec<f64>,
    /// Corresponding normal scores $y_k = \Phi^{-1}(p_k)$.
    scores: Vec<f64>,
    /// Forward scores aligned with the original input order (exact despiked transform of the training samples).
    forward_scores: Vec<Qty<NormalScoreUnit>>,
    /// Tail extrapolation bounds and powers.
    tails: TailModel,
}

impl NormalScoreTransform {
    /// Fit a normal-score transform to `values` (at least 2 finite values) with explicit `tails`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if fewer than 2 values are supplied, any value is non-finite, or `tails`
    /// violates `lower_bound <= min(values)`, `upper_bound >= max(values)`, or positive finite powers.
    pub fn fit(values: &[Qty<SampleValue>], tails: TailModel) -> Result<Self, GeostatError> {
        if values.len() < 2 {
            return Err(GeostatError::invalid(
                "nscore.values",
                format!("{} values; at least 2 required", values.len()),
            ));
        }
        for (i, &v) in values.iter().enumerate() {
            if !v.value().is_finite() {
                return Err(GeostatError::invalid(
                    format!("nscore.values[{i}]"),
                    format!("{} is not finite", v.value()),
                ));
            }
        }
        for (name, v) in [
            ("tails.lower_bound", tails.lower_bound.value()),
            ("tails.upper_bound", tails.upper_bound.value()),
        ] {
            if !v.is_finite() {
                return Err(GeostatError::invalid(name, format!("{v} is not finite")));
            }
        }
        for (name, p) in [
            ("tails.lower_power", tails.lower_power.value()),
            ("tails.upper_power", tails.upper_power.value()),
        ] {
            if !(p.is_finite() && p > 0.0) {
                return Err(GeostatError::invalid(
                    name,
                    format!("{p} must be positive and finite"),
                ));
            }
        }

        let mut indexed: Vec<(f64, usize)> = values
            .iter()
            .enumerate()
            .map(|(i, v)| (v.value(), i))
            .collect();
        indexed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));

        let z_min = indexed[0].0;
        let z_max = indexed[indexed.len() - 1].0;
        if tails.lower_bound.value() > z_min {
            return Err(GeostatError::invalid(
                "nscore.tails.lower_bound",
                format!(
                    "lower bound {} exceeds minimum sample value {z_min}",
                    tails.lower_bound.value()
                ),
            ));
        }
        if tails.upper_bound.value() < z_max {
            return Err(GeostatError::invalid(
                "nscore.tails.upper_bound",
                format!(
                    "upper bound {} is below maximum sample value {z_max}",
                    tails.upper_bound.value()
                ),
            ));
        }

        let n = values.len();
        let nf = n as f64;
        let mut sorted_values = Vec::with_capacity(n);
        let mut probs = Vec::with_capacity(n);
        let mut scores = Vec::with_capacity(n);
        let mut forward_scores = vec![Qty::new(0.0); n];

        for (rank, &(val, orig_idx)) in indexed.iter().enumerate() {
            let p = (rank as f64 + 0.5) / nf;
            let y = det::norm_ppf(p);
            sorted_values.push(val);
            probs.push(p);
            scores.push(y);
            forward_scores[orig_idx] = Qty::new(y);
        }

        Ok(Self {
            sorted_values,
            probs,
            scores,
            forward_scores,
            tails,
        })
    }

    /// The despiked normal scores of the original training samples, in their original order.
    #[must_use]
    pub fn training_scores(&self) -> &[Qty<NormalScoreUnit>] {
        &self.forward_scores
    }

    /// Map an arbitrary physical value to its normal score by monotone interpolation on the empirical table.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `value` is not finite or lies outside `[lower_bound, upper_bound]`.
    pub fn forward(&self, value: OriginalValue) -> Result<NormalScore, GeostatError> {
        let z = value.0.value();
        let lo_bound = self.tails.lower_bound.value();
        let hi_bound = self.tails.upper_bound.value();
        let lo_pow = self.tails.lower_power.value();
        let hi_pow = self.tails.upper_power.value();
        if !z.is_finite() {
            return Err(GeostatError::invalid("nscore.value", "not finite"));
        }
        if z < lo_bound || z > hi_bound {
            return Err(GeostatError::invalid(
                "nscore.value",
                format!("{z} lies outside declared tail bounds [{lo_bound}, {hi_bound}]"),
            ));
        }
        let n = self.sorted_values.len();
        let z0 = self.sorted_values[0];
        let zn = self.sorted_values[n - 1];

        if z < z0 {
            let span = z0 - lo_bound;
            if span <= 0.0 {
                return Ok(NormalScore(Qty::new(self.scores[0])));
            }
            let ratio = ((z - lo_bound) / span).clamp(0.0, 1.0);
            if ratio == 0.0 {
                // Bounded strictly inside (0, 1) so the normal score remains finite.
                let p = self.probs[0] * 1e-6;
                return Ok(NormalScore(Qty::new(det::norm_ppf(p))));
            }
            let p = self.probs[0] * det_pow(ratio, lo_pow);
            return Ok(NormalScore(Qty::new(det::norm_ppf(
                p.clamp(1e-15, 1.0 - 1e-15),
            ))));
        }

        if z > zn {
            let span = hi_bound - zn;
            if span <= 0.0 {
                return Ok(NormalScore(Qty::new(self.scores[n - 1])));
            }
            let ratio = ((hi_bound - z) / span).clamp(0.0, 1.0);
            if ratio == 0.0 {
                let p = 1.0 - (1.0 - self.probs[n - 1]) * 1e-6;
                return Ok(NormalScore(Qty::new(det::norm_ppf(p))));
            }
            let tail_prob = (1.0 - self.probs[n - 1]) * det_pow(ratio, hi_pow);
            let p = (1.0 - tail_prob).clamp(1e-15, 1.0 - 1e-15);
            return Ok(NormalScore(Qty::new(det::norm_ppf(p))));
        }

        // Exact tie-plateau handling: map exact ties to the midpoint of their normal-score span.
        let lo_idx = self.sorted_values.partition_point(|&v| v < z);
        if lo_idx < n && self.sorted_values[lo_idx] == z {
            let hi_idx = self.sorted_values.partition_point(|&v| v <= z) - 1;
            return Ok(NormalScore(Qty::new(
                0.5 * (self.scores[lo_idx] + self.scores[hi_idx]),
            )));
        }
        // Strictly between sorted_values[lo_idx - 1] and sorted_values[lo_idx].
        let i0 = lo_idx - 1;
        let i1 = lo_idx;
        let dz = self.sorted_values[i1] - self.sorted_values[i0];
        let frac = (z - self.sorted_values[i0]) / dz;
        Ok(NormalScore(Qty::new(
            self.scores[i0] + frac * (self.scores[i1] - self.scores[i0]),
        )))
    }

    /// Back-transform a standard normal score to physical units.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `score` is not finite.
    pub fn back_transform(&self, score: NormalScore) -> Result<OriginalValue, GeostatError> {
        let y = score.0.value();
        let lo_bound = self.tails.lower_bound.value();
        let hi_bound = self.tails.upper_bound.value();
        let lo_pow = self.tails.lower_power.value();
        let hi_pow = self.tails.upper_power.value();
        if !y.is_finite() {
            return Err(GeostatError::invalid("nscore.score", "not finite"));
        }
        let n = self.scores.len();
        let y0 = self.scores[0];
        let yn = self.scores[n - 1];

        if y <= y0 {
            let p = det::norm_cdf(y);
            let ratio = (p / self.probs[0]).clamp(0.0, 1.0);
            let factor = if ratio == 0.0 {
                0.0
            } else {
                det_pow(ratio, 1.0 / lo_pow)
            };
            let z = lo_bound + (self.sorted_values[0] - lo_bound) * factor;
            return Ok(OriginalValue(Qty::new(z)));
        }

        if y >= yn {
            let p = det::norm_cdf(y);
            let upper_tail = 1.0 - self.probs[n - 1];
            let ratio = ((1.0 - p) / upper_tail).clamp(0.0, 1.0);
            let factor = if ratio == 0.0 {
                0.0
            } else {
                det_pow(ratio, 1.0 / hi_pow)
            };
            let z = hi_bound - (hi_bound - self.sorted_values[n - 1]) * factor;
            return Ok(OriginalValue(Qty::new(z)));
        }

        let hi = self.scores.partition_point(|&s| s < y);
        if self.scores[hi] == y {
            return Ok(OriginalValue(Qty::new(self.sorted_values[hi])));
        }
        let lo = hi - 1;
        let frac = (y - self.scores[lo]) / (self.scores[hi] - self.scores[lo]);
        let z = self.sorted_values[lo] + frac * (self.sorted_values[hi] - self.sorted_values[lo]);
        Ok(OriginalValue(Qty::new(z)))
    }
}

/// Deterministic `x^p` for `x > 0`, using `fmine_core::det::{exp, ln}` (no libm `powf`).
fn det_pow(x: f64, p: f64) -> f64 {
    if (p - 1.0).abs() == 0.0 {
        return x;
    }
    det::exp(p * det::ln(x))
}

/// Space in which sub-cell node values live (`G-STRATA-11`, plan §13.4).
///
/// Regularization across supports is admissible ONLY in [`ValueSpace::Physical`]. Averaging values in
/// normal-score, ILR, MAF or PPMT space before back-transformation is refused with `FMINE-REF-103`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueSpace {
    /// Physical space: dry bulk density $\rho$ and concentration $z_m$ already back-transformed.
    Physical,
    /// Normal-score Gaussian space (nonlinear anamorphosis; averaging across supports is refused).
    NormalScore,
    /// Isometric log-ratio space (nonlinear compositional transform; averaging across supports is refused).
    Ilr,
    /// Minimum/maximum autocorrelation factors (averaging across supports before back-transform is refused).
    Maf,
    /// Projection pursuit multivariate transform (averaging across supports before back-transform is refused).
    Ppmt,
}

/// One fine-support sub-cell node in physical space, ready for mass-conservative block regularization (`G-STRATA-11`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubCellNode {
    /// Sub-cell volume weight $w_q > 0$, m³.
    pub volume_m3: Qty<Volume>,
    /// Dry bulk density $\rho(x_q) > 0$, t/m³.
    pub dry_density_t_per_m3: Qty<DryBulkDensity>,
    /// Concentration / grade $z_m(x_q)$ in physical units (e.g. g/t or fraction).
    pub grade: Qty<SampleValue>,
}

/// One fine-support sub-cell node in normal-score space, prior to back-transformation (`G-STRATA-11`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformedSubCell {
    /// Sub-cell volume weight $w_q > 0$, m³.
    pub volume_m3: Qty<Volume>,
    /// Normal score of dry bulk density.
    pub density_score: NormalScore,
    /// Normal score of grade.
    pub grade_score: NormalScore,
}

/// Support-consistent regularized block accumulation (`G-STRATA-11`, plan §13.4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegularizedBlock {
    /// Total volume $V = \sum_q w_q$, m³.
    pub total_volume_m3: Qty<Volume>,
    /// Total dry mass $M_V = \sum_q w_q \rho(x_q)$, t.
    pub dry_mass_t: Qty<Mass, Dry>,
    /// Contained metal quantity $Q_{V,m} = \sum_q w_q \rho(x_q) z_m(x_q)$ (in mass × grade units).
    pub contained_metal: Qty<ContainedMetal>,
    /// Density-weighted mean grade $g_{V,m} = Q_{V,m} / M_V$.
    pub mean_grade: Qty<SampleValue>,
    /// Volume-weighted mean dry bulk density $\bar{\rho}_V = M_V / V$, t/m³.
    pub mean_density_t_per_m3: Qty<DryBulkDensity>,
}

/// Regularize fine-support sub-cells into one block (`G-STRATA-11`, plan §13.4).
///
/// Refuses any non-[`ValueSpace::Physical`] space with [`GeostatError::NonAdditiveAverage`] (`FMINE-REF-103`)
/// because normal-score, ILR, MAF and PPMT transforms are nonlinear and must be inverted per node before
/// density-weighted accumulation.
///
/// # Errors
/// - [`GeostatError::NonAdditiveAverage`] (`FMINE-REF-103`) if `space != ValueSpace::Physical`.
/// - [`GeostatError::Invalid`] (`FMINE-REF-109`) if `subcells` is empty or any volume/density is non-positive
///   or non-finite, or any grade is non-finite.
pub fn regularize_subcells(
    space: ValueSpace,
    subcells: &[SubCellNode],
) -> Result<RegularizedBlock, GeostatError> {
    if space != ValueSpace::Physical {
        return Err(GeostatError::non_additive_average(format!(
            "G-STRATA-11: cannot average sub-cells across supports in {space:?} space; back-transform each node to Physical space before density-weighted accumulation"
        )));
    }
    if subcells.is_empty() {
        return Err(GeostatError::invalid(
            "regularize.subcells",
            "at least one sub-cell is required",
        ));
    }
    let mut total_volume_m3 = 0.0;
    let mut dry_mass_t = 0.0;
    let mut contained_metal = 0.0;
    for (i, cell) in subcells.iter().enumerate() {
        let vol = cell.volume_m3.value();
        let rho = cell.dry_density_t_per_m3.value();
        let grade = cell.grade.value();
        if !(vol.is_finite() && vol > 0.0) {
            return Err(GeostatError::invalid(
                format!("regularize.subcells[{i}].volume_m3"),
                format!("{vol} must be positive and finite"),
            ));
        }
        if !(rho.is_finite() && rho > 0.0) {
            return Err(GeostatError::invalid(
                format!("regularize.subcells[{i}].dry_density_t_per_m3"),
                format!("{rho} must be positive and finite"),
            ));
        }
        if !grade.is_finite() {
            return Err(GeostatError::invalid(
                format!("regularize.subcells[{i}].grade"),
                format!("{grade} is not finite"),
            ));
        }
        let mass = vol * rho;
        total_volume_m3 += vol;
        dry_mass_t += mass;
        contained_metal += mass * grade;
    }
    if !(total_volume_m3.is_finite()
        && dry_mass_t.is_finite()
        && dry_mass_t > 0.0
        && contained_metal.is_finite())
    {
        return Err(GeostatError::NoConvergence {
            detail: "regularization accumulation overflowed finite f64 range".to_string(),
        });
    }
    Ok(RegularizedBlock {
        total_volume_m3: Qty::new(total_volume_m3),
        dry_mass_t: Qty::new(dry_mass_t),
        contained_metal: Qty::new(contained_metal),
        mean_grade: Qty::new(contained_metal / dry_mass_t),
        mean_density_t_per_m3: Qty::new(dry_mass_t / total_volume_m3),
    })
}

/// Back-transform each fine-support node from normal-score space to physical density and grade, then
/// accumulate conservatively into a block (`G-STRATA-11`, plan §13.4).
///
/// # Errors
/// Propagates any [`GeostatError::Invalid`] from back-transformation or regularization.
pub fn back_transform_and_regularize(
    grade_transform: &NormalScoreTransform,
    density_transform: &NormalScoreTransform,
    nodes: &[TransformedSubCell],
) -> Result<RegularizedBlock, GeostatError> {
    if nodes.is_empty() {
        return Err(GeostatError::invalid(
            "regularize.nodes",
            "at least one sub-cell is required",
        ));
    }
    let mut physical = Vec::with_capacity(nodes.len());
    for node in nodes {
        let grade = grade_transform.back_transform(node.grade_score)?.0;
        let dry_density_t_per_m3 = Qty::new(
            density_transform
                .back_transform(node.density_score)?
                .0
                .value(),
        );
        physical.push(SubCellNode {
            volume_m3: node.volume_m3,
            dry_density_t_per_m3,
            grade,
        });
    }
    regularize_subcells(ValueSpace::Physical, &physical)
}

/// One conditioning point in 3D projected coordinates (m) with its Gaussian-space value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConditioningPoint {
    /// Coordinate `[east_m, north_m, up_m]`.
    pub pos_m: [Qty<Length>; 3],
    /// Value at `pos_m` (in Gaussian normal-score space for SGS / turning-bands conditioning).
    pub value: Qty<NormalScoreUnit>,
}

/// Validated Simple Kriging parameters (`Estimator::Sk`, plan §13.3).
#[derive(Clone, Debug, PartialEq)]
pub struct SkParams {
    model: Model,
    search: Search,
    search_frame: [[f64; 3]; 3],
    prior_mean: f64,
}

/// Simple Kriging output at a target point.
#[derive(Clone, Debug, PartialEq)]
pub enum SkResult {
    /// Simple kriging estimate and variance (falls back to prior `(m, C(0))` when `neighbours == 0` and
    /// `min_samples == 0`).
    Estimate {
        /// $m + \sum_i \lambda_i (z_i - m)$.
        value: Qty<NormalScoreUnit>,
        /// $C(0) - \sum_i \lambda_i c_i$.
        variance: Qty<Variance>,
        /// Number of conditioning neighbours used.
        neighbours: usize,
    },
    /// Fewer than `search.min_samples` neighbours inside the search ellipsoid.
    Unestimated {
        /// Neighbours found.
        found: usize,
    },
}

impl SkParams {
    /// Validate and construct Simple Kriging parameters.
    ///
    /// Unlike Ordinary Kriging, Simple Kriging admits `min_samples == 0` (stationary prior fallback) and
    /// `max_samples >= 1`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] for a zero-sill model, non-finite mean, invalid search radii/rotation, or
    /// `max_samples == 0 || max_samples < min_samples || max_samples > MAX_NEIGHBOURS`.
    pub fn new(
        model: Model,
        search: Search,
        prior_mean: GaussianMean,
    ) -> Result<Self, GeostatError> {
        if model.sill_raw() <= 0.0 {
            return Err(GeostatError::invalid(
                "sk.model",
                "a model with no sill has no covariance to krige with",
            ));
        }
        let pm = prior_mean.0.value();
        if !pm.is_finite() {
            return Err(GeostatError::invalid(
                "sk.prior_mean",
                format!("{pm} is not finite"),
            ));
        }
        check_ranges("sk.search", &search.radii)?;
        search.rotation.check("sk.search.rotation")?;
        if search.max_samples == 0
            || search.max_samples < search.min_samples
            || search.max_samples > MAX_NEIGHBOURS
        {
            return Err(GeostatError::invalid(
                "sk.search.max_samples",
                format!(
                    "{} samples; must be in [max(1, {}), {MAX_NEIGHBOURS}]",
                    search.max_samples, search.min_samples
                ),
            ));
        }
        Ok(Self {
            search_frame: frame(&search.rotation, &search.radii),
            model,
            search,
            prior_mean: pm,
        })
    }

    /// The covariance model.
    #[must_use]
    pub const fn model(&self) -> &Model {
        &self.model
    }

    /// The search ellipsoid.
    #[must_use]
    pub const fn search(&self) -> &Search {
        &self.search
    }

    /// The stationary prior mean.
    #[must_use]
    pub const fn prior_mean(&self) -> GaussianMean {
        GaussianMean(Qty::new(self.prior_mean))
    }

    fn point_covariance(&self, lag: [f64; 3]) -> f64 {
        if lag == [0.0; 3] {
            self.model.sill_raw()
        } else {
            self.model.structured_covariance(lag)
        }
    }

    fn neighbours(&self, pool: &[ConditioningPoint], target: [f64; 3]) -> Vec<usize> {
        let mut inside: Vec<(f64, usize)> = Vec::new();
        for (i, p) in pool.iter().enumerate() {
            let lag = sub3(q3(p.pos_m), target);
            let mut d2 = 0.0;
            for row in &self.search_frame {
                let c = row[0] * lag[0] + row[1] * lag[1] + row[2] * lag[2];
                d2 += c * c;
            }
            if d2 <= 1.0 {
                inside.push((d2, i));
            }
        }
        inside.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        inside.truncate(self.search.max_samples);
        inside.into_iter().map(|(_, i)| i).collect()
    }

    /// Solve Simple Kriging at `target` against `pool`, returning `(estimate, variance, neighbour_count)`.
    fn solve_internal(
        &self,
        pool: &[ConditioningPoint],
        target: [f64; 3],
    ) -> Result<(f64, f64, usize), GeostatError> {
        let near = self.neighbours(pool, target);
        let n = near.len();
        let sill = self.model.sill_raw();
        if n == 0 {
            return Ok((self.prior_mean, sill, 0));
        }
        let mut c = vec![0.0; n * n];
        for (i, &si) in near.iter().enumerate() {
            for (j, &sj) in near.iter().enumerate().take(i + 1) {
                let v = self.point_covariance(sub3(q3(pool[si].pos_m), q3(pool[sj].pos_m))) / sill;
                c[i * n + j] = v;
                c[j * n + i] = v;
            }
        }
        let mut r = Vec::with_capacity(n);
        for &si in &near {
            r.push(self.point_covariance(sub3(q3(pool[si].pos_m), target)) / sill);
        }
        let weights = cholesky_solve(&c, &r, n).map_err(|e| {
            GeostatError::not_observable(format!(
                "simple kriging covariance matrix of {n} neighbours near {target:?} is singular: {e}"
            ))
        })?;
        let mut est = self.prior_mean;
        let mut explained = 0.0;
        for (k, &si) in near.iter().enumerate() {
            let w = weights[k];
            est += w * (pool[si].value.value() - self.prior_mean);
            explained += w * r[k];
        }
        let variance = sill * (1.0 - explained);
        Ok((est, variance, n))
    }
}

/// Point Simple Kriging of `conditioning` data at `target` under `params`.
///
/// # Errors
/// - [`GeostatError::Invalid`] if `target` or any conditioning point has a non-finite coordinate or value.
/// - [`GeostatError::NotObservable`] if the neighbourhood covariance matrix is singular (e.g. duplicate points).
pub fn simple_krige(
    params: &SkParams,
    conditioning: &[ConditioningPoint],
    target: [Qty<Length>; 3],
) -> Result<SkResult, GeostatError> {
    let target = q3(target);
    check_point("sk.target", target)?;
    check_conditioning(conditioning)?;
    let (value, variance, neighbours) = params.solve_internal(conditioning, target)?;
    if neighbours < params.search.min_samples {
        return Ok(SkResult::Unestimated { found: neighbours });
    }
    Ok(SkResult::Estimate {
        value: Qty::new(value),
        variance: Qty::new(variance),
        neighbours,
    })
}

/// Configuration for Sequential Gaussian Simulation (`BD-239`).
#[derive(Clone, Debug, PartialEq)]
pub struct SgsConfig {
    /// Simple kriging parameters (covariance model, search ellipsoid, stationary Gaussian mean).
    pub sk: SkParams,
    /// Keyed Philox stream identity `(seed_root, partition, domain, var_group, realization, brick)`.
    pub rng_key: RngKey,
}

/// Output of one Sequential Gaussian Simulation realization (`BD-239`).
#[derive(Clone, Debug, PartialEq)]
pub struct SgsResult {
    /// Simulated Gaussian-space values aligned with the input `targets` slice.
    pub values: Vec<Qty<NormalScoreUnit>>,
    /// Visit order (indices into `targets`) drawn deterministically from the keyed Philox stream.
    pub visit_order: Vec<usize>,
    /// BLAKE3 digest over canonical little-endian IEEE-754 output bytes.
    pub digest: Digest32,
}

/// Run Sequential Gaussian Simulation on a keyed `PhiloxStream` (`BD-239`, `BitwisePortable`).
///
/// Visits `targets` in a deterministic Fisher–Yates permutation drawn from `config.rng_key`, conditioning
/// each node via Simple Kriging on hard `conditioning` points plus previously simulated nodes within
/// `config.sk.search`. Any target coincident with a hard datum honours that datum exactly without inserting a
/// duplicate row into the Cholesky pool.
///
/// # Errors
/// - [`GeostatError::Invalid`] for empty targets, non-finite coordinates/values, or duplicate target coordinates.
/// - [`GeostatError::NotObservable`] if the conditioning neighbourhood covariance matrix is singular.
/// - [`GeostatError::NoConvergence`] if Simple Kriging produces a negative variance beyond IEEE-754 rounding
///   tolerance (`-1e-12 * sill`).
pub fn sgs_simulate(
    config: &SgsConfig,
    conditioning: &[ConditioningPoint],
    targets: &[[Qty<Length>; 3]],
) -> Result<SgsResult, GeostatError> {
    if targets.is_empty() {
        return Err(GeostatError::invalid(
            "sgs.targets",
            "at least one target coordinate is required",
        ));
    }
    check_conditioning(conditioning)?;
    let raw_targets: Vec<[f64; 3]> = targets.iter().map(|&t| q3(t)).collect();
    for (i, &t) in raw_targets.iter().enumerate() {
        check_point(&format!("sgs.targets[{i}]"), t)?;
    }
    check_no_duplicate_targets(&raw_targets)?;

    let mut stream = PhiloxStream::new(config.rng_key);
    let n_targets = raw_targets.len();
    let mut visit_order: Vec<usize> = (0..n_targets).collect();
    for i in (1..n_targets).rev() {
        let j = next_bounded_usize(&mut stream, i + 1);
        visit_order.swap(i, j);
    }

    let mut pool: Vec<ConditioningPoint> = Vec::with_capacity(conditioning.len() + n_targets);
    pool.extend_from_slice(conditioning);

    let sill = config.sk.model().sill_raw();
    let neg_var_tol = -1e-12 * sill;
    let mut raw_values = vec![0.0; n_targets];

    for &idx in &visit_order {
        let target = raw_targets[idx];
        let u = stream.next_normal();
        // Exact datum honouring: if target coincides with a hard datum, take its value directly and do not
        // duplicate the coordinate in `pool`. Refuse duplicate hard data at the exact same coordinate.
        let mut hard_matches = conditioning.iter().filter(|p| q3(p.pos_m) == target);
        if let Some(first_hard) = hard_matches.next() {
            if hard_matches.next().is_some() {
                return Err(GeostatError::not_observable(format!(
                    "duplicate conditioning samples at target {target:?} produce a singular covariance matrix"
                )));
            }
            raw_values[idx] = first_hard.value.value();
            continue;
        }
        let (mean, var, _) = config.sk.solve_internal(&pool, target)?;
        if var < neg_var_tol {
            return Err(GeostatError::NoConvergence {
                detail: format!(
                    "SGS simple kriging variance {var} fell below numerical tolerance at target {target:?}"
                ),
            });
        }
        let std_dev = if var <= 0.0 { 0.0 } else { det::sqrt(var) };
        let simulated = mean + std_dev * u;
        raw_values[idx] = simulated;
        pool.push(ConditioningPoint {
            pos_m: l3(target),
            value: Qty::new(simulated),
        });
    }

    let digest = hash_f64_slice(b"FMNESGS1", &raw_values);
    Ok(SgsResult {
        values: raw_values.into_iter().map(Qty::new).collect(),
        visit_order,
        digest,
    })
}

/// Configuration for 3D continuous Turning-Bands Simulation (`BD-239`, `BD-240`).
#[derive(Clone, Debug, PartialEq)]
pub struct TurningBandsConfig {
    /// Target covariance model (nugget + up to 4 nested anisotropic spherical/exponential/Gaussian structures).
    pub model: Model,
    /// Number of turning-bands lines per nested structure (e.g. 256 or 512; recommended >= 128).
    pub n_lines: usize,
    /// Origin `[east_m, north_m, up_m]` subtracted before phase projection to preserve precision in UTM frames.
    pub origin_m: [Qty<Length>; 3],
    /// Keyed Philox stream identity `(seed_root, partition, domain, var_group, realization, brick)`.
    pub rng_key: RngKey,
}

impl TurningBandsConfig {
    /// Validate a turning-bands configuration.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `model.sill() <= 0`, `n_lines == 0` or `> MAX_TURNING_BANDS_LINES`, or
    /// `origin_m` is not finite.
    pub fn new(
        model: Model,
        n_lines: usize,
        origin_m: [Qty<Length>; 3],
        rng_key: RngKey,
    ) -> Result<Self, GeostatError> {
        if model.sill_raw() <= 0.0 {
            return Err(GeostatError::invalid(
                "tb.model",
                "a model with no sill cannot be simulated",
            ));
        }
        if n_lines == 0 || n_lines > MAX_TURNING_BANDS_LINES {
            return Err(GeostatError::invalid(
                "tb.n_lines",
                format!("{n_lines} lines; must be in 1..={MAX_TURNING_BANDS_LINES}"),
            ));
        }
        check_point("tb.origin_m", q3(origin_m))?;
        Ok(Self {
            model,
            n_lines,
            origin_m,
            rng_key,
        })
    }
}

#[derive(Clone, Debug)]
enum LineProcess {
    /// Exact Matheron/Emery–Lantuéjoul shifted linear ramp on unit intervals: exact 3D spherical covariance.
    Spherical {
        /// Random unit shift $U_\ell \in (0, 1)$.
        shift: f64,
        /// Per-line keyed Philox stream evaluated at counter `zig_zag_u64(bucket_k)`.
        bucket_stream: PhiloxStream,
    },
    /// Exact 3D radial spectral cosine process (Exponential or Gaussian).
    SpectralCosine {
        /// Frequency in cycles per unit scaled length, $\omega_\ell / (2\pi)$.
        freq_cycles: f64,
        /// Random uniform phase in cycles, $u_\ell \in (0, 1)$.
        phase_cycles: f64,
    },
}

#[derive(Clone, Debug)]
struct StructureBandSet {
    /// Square root of structure sill divided by $\sqrt{L}$ (for Spherical) or $\sqrt{2/L}$ (for Cosine).
    scale: f64,
    /// Scaled anisotropy frame $F_s$.
    frame: [[f64; 3]; 3],
    /// Rotated quasi-uniform Fibonacci hemisphere directions $\mathbf{u}_\ell \in S^2$.
    directions: Vec<[f64; 3]>,
    /// Exact 1D process state per line.
    lines: Vec<LineProcess>,
}

/// An instantiated unconditional 3D Turning-Bands Gaussian field (`BD-239`, `BD-240`).
///
/// Evaluates $Z_{uc}(\mathbf{x})$ in $O(L)$ at any coordinate $\mathbf{x} \in \mathbb{R}^3$ without
/// materializing a 1D or 3D grid, guaranteeing exact brick-boundary continuity and `BitwisePortable`
/// regeneration from `RngKey`.
#[derive(Clone, Debug)]
pub struct TurningBandsField {
    origin_m: [f64; 3],
    nugget_std: f64,
    nugget_key_digest: Digest32,
    structures: Vec<StructureBandSet>,
}

impl TurningBandsField {
    /// Construct an unconditional 3D Turning-Bands field from a validated [`TurningBandsConfig`].
    ///
    /// # Errors
    /// Propagates validation errors if `config` was modified outside [`TurningBandsConfig::new`].
    pub fn new(config: &TurningBandsConfig) -> Result<Self, GeostatError> {
        if config.model.sill_raw() <= 0.0 {
            return Err(GeostatError::invalid(
                "tb.model",
                "a model with no sill cannot be simulated",
            ));
        }
        if config.n_lines == 0 || config.n_lines > MAX_TURNING_BANDS_LINES {
            return Err(GeostatError::invalid(
                "tb.n_lines",
                format!(
                    "{} lines; must be in 1..={MAX_TURNING_BANDS_LINES}",
                    config.n_lines
                ),
            ));
        }
        let origin_m = q3(config.origin_m);
        check_point("tb.origin_m", origin_m)?;

        let base_digest = hash_rng_key(config.rng_key);
        let nugget_key_digest = derive_tag_digest(&base_digest, b"FMNETBNU", 0, 0);
        let nugget_std = det::sqrt(config.model.nugget().value());
        let inv_sqrt_l = 1.0 / det::sqrt(config.n_lines as f64);
        let sqrt12 = det::sqrt(12.0);
        let sqrt6 = det::sqrt(6.0);
        let inv_2pi = 0.5 * FRAC_1_PI;

        let mut structures = Vec::with_capacity(config.model.structures().len());
        for (s_idx, (s, &s_frame)) in config
            .model
            .structures()
            .iter()
            .zip(config.model.frames().iter())
            .enumerate()
        {
            let sill = s.sill.value();
            if sill == 0.0 {
                continue;
            }
            let struct_key = derive_child_rng_key(&base_digest, b"FMNETBST", s_idx as u32, 0);
            let mut stream = PhiloxStream::new(struct_key);
            let rot = random_rotation_so3(&mut stream);
            let directions = fibonacci_hemisphere(config.n_lines, &rot);

            let mut lines = Vec::with_capacity(config.n_lines);
            let scale = match s.shape {
                Shape::Spherical => {
                    for line_idx in 0..config.n_lines {
                        let shift = stream.next_f64_open01();
                        let bucket_key = derive_child_rng_key(
                            &base_digest,
                            b"FMNETBSP",
                            s_idx as u32,
                            line_idx as u32,
                        );
                        lines.push(LineProcess::Spherical {
                            shift,
                            bucket_stream: PhiloxStream::new(bucket_key),
                        });
                    }
                    det::sqrt(sill) * inv_sqrt_l * sqrt12
                }
                Shape::Exponential => {
                    for _ in 0..config.n_lines {
                        let n1 = stream.next_normal();
                        let n2 = stream.next_normal();
                        let n3 = stream.next_normal();
                        let mut n4 = stream.next_normal();
                        while n4.abs() < 1e-7 {
                            n4 = stream.next_normal();
                        }
                        // Exact 3D radial spectral density of exp(-3 r): omega = 3 * chi_3 / |N(0,1)|.
                        let chi3 = det::sqrt(n1 * n1 + n2 * n2 + n3 * n3);
                        let omega = 3.0 * chi3 / n4.abs();
                        let phase_cycles = stream.next_f64_open01();
                        lines.push(LineProcess::SpectralCosine {
                            freq_cycles: omega * inv_2pi,
                            phase_cycles,
                        });
                    }
                    det::sqrt(sill) * inv_sqrt_l * SQRT_2
                }
                Shape::Gaussian => {
                    for _ in 0..config.n_lines {
                        let n1 = stream.next_normal();
                        let n2 = stream.next_normal();
                        let n3 = stream.next_normal();
                        // Exact 3D radial spectral density of exp(-3 r^2): k ~ N(0, 6 I_3), omega = sqrt(6) * chi_3.
                        let chi3 = det::sqrt(n1 * n1 + n2 * n2 + n3 * n3);
                        let omega = sqrt6 * chi3;
                        let phase_cycles = stream.next_f64_open01();
                        lines.push(LineProcess::SpectralCosine {
                            freq_cycles: omega * inv_2pi,
                            phase_cycles,
                        });
                    }
                    det::sqrt(sill) * inv_sqrt_l * SQRT_2
                }
            };

            structures.push(StructureBandSet {
                scale,
                frame: s_frame,
                directions,
                lines,
            });
        }

        Ok(Self {
            origin_m,
            nugget_std,
            nugget_key_digest,
            structures,
        })
    }

    /// Evaluate the unconditional zero-mean Turning-Bands field $Z_{uc}(\mathbf{x})$ at `pos_m`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `pos_m` is not finite or its scaled projection exceeds safe bucket range.
    pub fn eval_unconditional(
        &self,
        pos_m: [Qty<Length>; 3],
    ) -> Result<Qty<NormalScoreUnit>, GeostatError> {
        self.eval_unconditional_raw(q3(pos_m)).map(Qty::new)
    }

    fn eval_unconditional_raw(&self, pos_m: [f64; 3]) -> Result<f64, GeostatError> {
        check_point("tb.pos_m", pos_m)?;
        let rel = sub3(pos_m, self.origin_m);
        check_point("tb.rel", rel)?;
        let mut total = 0.0;

        for band in &self.structures {
            let sx =
                band.frame[0][0] * rel[0] + band.frame[0][1] * rel[1] + band.frame[0][2] * rel[2];
            let sy =
                band.frame[1][0] * rel[0] + band.frame[1][1] * rel[1] + band.frame[1][2] * rel[2];
            let sz =
                band.frame[2][0] * rel[0] + band.frame[2][1] * rel[1] + band.frame[2][2] * rel[2];

            let mut sum = 0.0;
            for (u, line) in band.directions.iter().zip(&band.lines) {
                let t = u[0] * sx + u[1] * sy + u[2] * sz;
                match line {
                    LineProcess::Spherical {
                        shift,
                        bucket_stream,
                    } => {
                        let shifted = t - *shift;
                        if !shifted.is_finite() || shifted.abs() > 1.0e15 {
                            return Err(GeostatError::invalid(
                                "tb.pos_m",
                                "scaled projection exceeds exact spherical bucket range",
                            ));
                        }
                        let mut k_f = shifted.floor();
                        let mut local = shifted - k_f;
                        if local >= 1.0 {
                            k_f += 1.0;
                            local = 0.0;
                        }
                        let k = k_f as i64;
                        let z_k = normal_from_block(bucket_stream.block_at(zig_zag_u64(k)));
                        sum += (local - 0.5) * z_k;
                    }
                    LineProcess::SpectralCosine {
                        freq_cycles,
                        phase_cycles,
                    } => {
                        let cycles = freq_cycles * t + phase_cycles;
                        if !cycles.is_finite() {
                            return Err(GeostatError::invalid(
                                "tb.pos_m",
                                "spectral turning-bands phase overflowed finite f64 range",
                            ));
                        }
                        let mut frac = cycles - cycles.floor();
                        if frac >= 1.0 {
                            frac = 0.0;
                        }
                        sum += det::cos(2.0 * PI * frac);
                    }
                }
            }
            total += band.scale * sum;
        }

        if self.nugget_std > 0.0 {
            let n_draw = coordinate_nugget_normal(&self.nugget_key_digest, pos_m);
            total += self.nugget_std * n_draw;
        }

        Ok(total)
    }
}

/// Output of conditional or unconditional Turning-Bands simulation (`BD-239`).
#[derive(Clone, Debug, PartialEq)]
pub struct TurningBandsResult {
    /// Simulated values aligned with `targets`.
    pub values: Vec<Qty<NormalScoreUnit>>,
    /// BLAKE3 digest over canonical little-endian IEEE-754 output bytes.
    pub digest: Digest32,
}

/// Run conditional (or unconditional, if `conditioning` is empty) Turning-Bands simulation (`BD-239`, plan §13.5).
///
/// Conditioning uses exact kriging of residuals (`realization = m + Z_uc(x) + K · ((data - m) - Z_uc@data)`),
/// preserving exact hard-data honouring and theoretical conditional mean/variance.
///
/// # Errors
/// - [`GeostatError::Invalid`] for empty targets, invalid config, or non-finite coordinates/values.
/// - [`GeostatError::NotObservable`] if the conditioning neighbourhood covariance matrix is singular.
pub fn turning_bands_simulate(
    config: &TurningBandsConfig,
    sk_search: &Search,
    prior_mean: GaussianMean,
    conditioning: &[ConditioningPoint],
    targets: &[[Qty<Length>; 3]],
) -> Result<TurningBandsResult, GeostatError> {
    if targets.is_empty() {
        return Err(GeostatError::invalid(
            "tb.targets",
            "at least one target coordinate is required",
        ));
    }
    check_conditioning(conditioning)?;
    let raw_targets: Vec<[f64; 3]> = targets.iter().map(|&t| q3(t)).collect();
    for (i, &t) in raw_targets.iter().enumerate() {
        check_point(&format!("tb.targets[{i}]"), t)?;
    }

    let field = TurningBandsField::new(config)?;
    let raw_values = evaluate_conditioned_field(
        &field,
        &config.model,
        sk_search,
        prior_mean,
        conditioning,
        &raw_targets,
    )?;
    let digest = hash_f64_slice(b"FMNETB01", &raw_values);
    Ok(TurningBandsResult {
        values: raw_values.into_iter().map(Qty::new).collect(),
        digest,
    })
}

fn evaluate_conditioned_field(
    field: &TurningBandsField,
    model: &Model,
    sk_search: &Search,
    prior_mean: GaussianMean,
    conditioning: &[ConditioningPoint],
    targets: &[[f64; 3]],
) -> Result<Vec<f64>, GeostatError> {
    let pm = prior_mean.0.value();
    if !pm.is_finite() {
        return Err(GeostatError::invalid(
            "tb.prior_mean",
            format!("{pm} is not finite"),
        ));
    }
    // Validate search & model unconditionally so invalid search parameters are never silently ignored when
    // conditioning is empty.
    let sk_zero = SkParams::new(model.clone(), *sk_search, GaussianMean(Qty::new(0.0)))?;
    if conditioning.is_empty() {
        let mut out = Vec::with_capacity(targets.len());
        for &t in targets {
            out.push(pm + field.eval_unconditional_raw(t)?);
        }
        return Ok(out);
    }

    // Build residual pool: e_i = (z_i - m) - Z_uc(x_i), kriged with zero prior mean!
    let mut residual_pool = Vec::with_capacity(conditioning.len());
    for pt in conditioning {
        let z_uc = field.eval_unconditional_raw(q3(pt.pos_m))?;
        residual_pool.push(ConditioningPoint {
            pos_m: pt.pos_m,
            value: Qty::new((pt.value.value() - pm) - z_uc),
        });
    }
    let mut out = Vec::with_capacity(targets.len());
    for &t in targets {
        let z_uc = field.eval_unconditional_raw(t)?;
        let (k_residual, _, _) = sk_zero.solve_internal(&residual_pool, t)?;
        out.push(pm + z_uc + k_residual);
    }
    Ok(out)
}

/// 3D brick coordinate `(bx, by, bz)` addressing an `8×8×8` (512-node) leaf brick (`BD-240`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BrickCoord {
    /// Brick index along easting.
    pub bx: i32,
    /// Brick index along northing.
    pub by: i32,
    /// Brick index along elevation.
    pub bz: i32,
}

impl BrickCoord {
    /// Construct and range-check a brick coordinate.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if any axis exceeds `[-MAX_BRICK_COORD - 1, MAX_BRICK_COORD]`.
    pub fn new(bx: i32, by: i32, bz: i32) -> Result<Self, GeostatError> {
        let lo = -(MAX_BRICK_COORD + 1);
        for (name, c) in [("bx", bx), ("by", by), ("bz", bz)] {
            if c < lo || c > MAX_BRICK_COORD {
                return Err(GeostatError::invalid(
                    format!("brick.{name}"),
                    format!("{c} outside [{lo}, {MAX_BRICK_COORD}]"),
                ));
            }
        }
        Ok(Self { bx, by, bz })
    }

    /// Bijective 63-bit packing into a `u64` key (zero collisions across all valid brick coordinates).
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if any axis is out of bounds.
    pub fn pack_key(self) -> Result<u64, GeostatError> {
        let _ = Self::new(self.bx, self.by, self.bz)?;
        let bias = 1i64 << 20;
        let x = (i64::from(self.bx) + bias) as u64;
        let y = (i64::from(self.by) + bias) as u64;
        let z = (i64::from(self.bz) + bias) as u64;
        Ok(x | (y << 21) | (z << 42))
    }

    /// Global voxel origin `[bx * 8, by * 8, bz * 8]` aligning 1-to-1 with a `VdbGrid` `8×8×8` leaf.
    #[must_use]
    pub const fn voxel_origin(self) -> [i32; 3] {
        [
            self.bx * (BRICK_EDGE as i32),
            self.by * (BRICK_EDGE as i32),
            self.bz * (BRICK_EDGE as i32),
        ]
    }

    /// Global voxel coordinate for local node `(ix, iy, iz)` inside this `8×8×8` brick.
    #[must_use]
    pub const fn voxel_coord(self, ix: usize, iy: usize, iz: usize) -> [i32; 3] {
        let [ox, oy, oz] = self.voxel_origin();
        [ox + ix as i32, oy + iy as i32, oz + iz as i32]
    }
}

/// Grid geometry for `8×8×8` realization bricks (`BD-240`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrickGridSpec {
    /// World origin `[east_m, north_m, up_m]` of brick `(0, 0, 0)` corner `(0, 0, 0)`.
    pub origin_m: [Qty<Length>; 3],
    /// Node spacing `[dx_m, dy_m, dz_m]`, strictly positive and finite.
    pub node_spacing_m: [Qty<Length>; 3],
}

impl BrickGridSpec {
    /// Validate a brick grid geometry.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] for non-finite origin or non-positive/non-finite spacing.
    pub fn new(
        origin_m: [Qty<Length>; 3],
        node_spacing_m: [Qty<Length>; 3],
    ) -> Result<Self, GeostatError> {
        check_point("brick_grid.origin_m", q3(origin_m))?;
        for (axis, &s) in ["east", "north", "up"].iter().zip(&q3(node_spacing_m)) {
            if !(s.is_finite() && s > 0.0) {
                return Err(GeostatError::invalid(
                    format!("brick_grid.node_spacing_m.{axis}"),
                    format!("{s} must be positive and finite"),
                ));
            }
        }
        Ok(Self {
            origin_m,
            node_spacing_m,
        })
    }

    /// Cell-centre coordinates of all 512 nodes in `coord` in canonical `(ix, iy, iz)` order (`ix * 64 + iy * 8 + iz`).
    #[must_use]
    pub fn brick_node_coords(&self, coord: BrickCoord) -> Vec<[Qty<Length>; 3]> {
        self.brick_node_coords_raw(coord)
            .into_iter()
            .map(l3)
            .collect()
    }

    fn brick_node_coords_raw(&self, coord: BrickCoord) -> Vec<[f64; 3]> {
        let mut out = Vec::with_capacity(BRICK_NODES);
        let origin = q3(self.origin_m);
        let spacing = q3(self.node_spacing_m);
        let base_x = i64::from(coord.bx) * (BRICK_EDGE as i64);
        let base_y = i64::from(coord.by) * (BRICK_EDGE as i64);
        let base_z = i64::from(coord.bz) * (BRICK_EDGE as i64);
        for ix in 0..BRICK_EDGE {
            let x = origin[0] + ((base_x + ix as i64) as f64 + 0.5) * spacing[0];
            for iy in 0..BRICK_EDGE {
                let y = origin[1] + ((base_y + iy as i64) as f64 + 0.5) * spacing[1];
                for iz in 0..BRICK_EDGE {
                    let z = origin[2] + ((base_z + iz as i64) as f64 + 0.5) * spacing[2];
                    out.push([x, y, z]);
                }
            }
        }
        out
    }
}

/// Regenerated `8×8×8` realization brick with canonical `FMNEBRCK` BLAKE3 digest (`BD-240`, `G-STRATA-5`).
#[derive(Clone, Debug, PartialEq)]
pub struct RegeneratedBrick {
    /// Content hash of the `BeliefSpec` governing this brick.
    pub spec_hash: Digest32,
    /// Realization index $r$.
    pub realization: u32,
    /// Brick coordinate `(bx, by, bz)`.
    pub coord: BrickCoord,
    /// 512 simulated values in canonical `(ix, iy, iz)` order.
    pub values: Vec<Qty<NormalScoreUnit>>,
    /// BLAKE3 digest over the canonical `FMNEBRCK` encoding of header + 512 values.
    pub digest: Digest32,
}

impl RegeneratedBrick {
    /// Compute the canonical `FMNEBRCK` v1 BLAKE3 digest of this brick's fields.
    #[must_use]
    pub fn compute_digest(&self) -> Digest32 {
        let mut buf = Vec::with_capacity(8 + 2 + 32 + 4 + 12 + 8 + self.values.len() * 8);
        buf.extend_from_slice(b"FMNEBRCK");
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(self.spec_hash.as_bytes());
        buf.extend_from_slice(&self.realization.to_le_bytes());
        buf.extend_from_slice(&self.coord.bx.to_le_bytes());
        buf.extend_from_slice(&self.coord.by.to_le_bytes());
        buf.extend_from_slice(&self.coord.bz.to_le_bytes());
        buf.extend_from_slice(&(self.values.len() as u64).to_le_bytes());
        for &v in &self.values {
            buf.extend_from_slice(&canonical_f64_bits(v.value()).to_le_bytes());
        }
        blake3_hash(&buf)
    }
}

/// Specification for regenerating any `8×8×8` brick independently from `(SpecHash, r, BrickCoord)` (`BD-240`).
#[derive(Clone, Debug, PartialEq)]
pub struct BrickRegenSpec {
    /// `BeliefSpec` digest.
    pub spec_hash: Digest32,
    /// Study seed root.
    pub seed_root: u64,
    /// Partition ID (use `strata_bg_partition()` for soft-contact background streams).
    pub partition: u32,
    /// Domain ID (`0` for soft-contact background streams).
    pub domain: u32,
    /// Variable group ID.
    pub var_group: u32,
    /// Covariance model.
    pub model: Model,
    /// Turning-bands line count per nested structure.
    pub n_lines: usize,
    /// Kriging search neighbourhood for conditioning residuals.
    pub search: Search,
    /// Stationary Gaussian mean.
    pub prior_mean: GaussianMean,
    /// Brick grid geometry.
    pub grid: BrickGridSpec,
}

/// Regenerate one `8×8×8` (512-node) realization brick bit-identically from `(spec, realization, coord)` (`BD-240`).
///
/// The underlying Turning-Bands field is keyed at field level (`brick = 0`) so adjacent bricks share a single
/// seamless 3D continuous field with zero seam artifacts, while any individual brick can be rebuilt in isolation
/// with an identical `FMNEBRCK` BLAKE3 digest.
///
/// # Errors
/// Propagates validation or singular-neighbourhood errors from [`TurningBandsField`] or Simple Kriging.
pub fn regenerate_brick(
    spec: &BrickRegenSpec,
    realization: u32,
    coord: BrickCoord,
    conditioning: &[ConditioningPoint],
) -> Result<RegeneratedBrick, GeostatError> {
    let _ = coord.pack_key()?;
    let _ = BrickGridSpec::new(spec.grid.origin_m, spec.grid.node_spacing_m)?;
    check_conditioning(conditioning)?;

    // Field-level key (brick = 0) ensures seamless spatial continuity across adjacent brick faces.
    let field_key = RngKey {
        seed_root: spec.seed_root,
        partition: spec.partition,
        domain: spec.domain,
        var_group: spec.var_group,
        realization,
        brick: 0,
    };
    let tb_cfg = TurningBandsConfig::new(
        spec.model.clone(),
        spec.n_lines,
        spec.grid.origin_m,
        field_key,
    )?;
    let field = TurningBandsField::new(&tb_cfg)?;
    let targets = spec.grid.brick_node_coords_raw(coord);
    let values = evaluate_conditioned_field(
        &field,
        &spec.model,
        &spec.search,
        spec.prior_mean,
        conditioning,
        &targets,
    )?
    .into_iter()
    .map(Qty::new)
    .collect();

    let mut brick = RegeneratedBrick {
        spec_hash: spec.spec_hash,
        realization,
        coord,
        values,
        digest: Digest32([0u8; 32]),
    };
    brick.digest = brick.compute_digest();
    Ok(brick)
}

/// Enforce `G-STRATA-5`: verify that a regenerated brick matches both its own payload and `expected_digest`.
///
/// # Errors
/// [`GeostatError::DigestMismatch`] (`FMINE-REF-505`) on any digest mismatch or payload tamper.
pub fn verify_brick_regeneration(
    expected_digest: Digest32,
    brick: &RegeneratedBrick,
) -> Result<(), GeostatError> {
    if brick.values.len() != BRICK_NODES {
        return Err(GeostatError::invalid(
            "brick.values",
            format!(
                "expected {BRICK_NODES} brick nodes, got {}",
                brick.values.len()
            ),
        ));
    }
    let recomputed = brick.compute_digest();
    if recomputed != brick.digest {
        return Err(GeostatError::DigestMismatch {
            expected: brick.digest.to_hex(),
            actual: recomputed.to_hex(),
        });
    }
    if recomputed != expected_digest {
        return Err(GeostatError::DigestMismatch {
            expected: expected_digest.to_hex(),
            actual: recomputed.to_hex(),
        });
    }
    Ok(())
}

/// Roll up per-brick digests into a canonical sorted Merkle root for incremental diffs (plan §13.5, `BD-240`).
#[must_use]
pub fn brick_merkle_root(bricks: &[(BrickCoord, Digest32)]) -> Digest32 {
    if bricks.is_empty() {
        return blake3_hash(b"FMNEBRKE");
    }
    let mut sorted: Vec<(BrickCoord, Digest32)> = bricks.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));

    let mut level: Vec<Digest32> = sorted
        .into_iter()
        .map(|(coord, digest)| {
            let mut leaf = [0u8; 8 + 12 + 32];
            leaf[0..8].copy_from_slice(b"FMNEBRKL");
            leaf[8..12].copy_from_slice(&coord.bx.to_le_bytes());
            leaf[12..16].copy_from_slice(&coord.by.to_le_bytes());
            leaf[16..20].copy_from_slice(&coord.bz.to_le_bytes());
            leaf[20..52].copy_from_slice(digest.as_bytes());
            blake3_hash(&leaf)
        })
        .collect();

    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        for pair in level.chunks(2) {
            let left = pair[0];
            let right = if pair.len() == 2 { pair[1] } else { pair[0] };
            let mut node = [0u8; 8 + 64];
            node[0..8].copy_from_slice(b"FMNEBRKP");
            node[8..40].copy_from_slice(left.as_bytes());
            node[40..72].copy_from_slice(right.as_bytes());
            next.push(blake3_hash(&node));
        }
        level = next;
    }
    level[0]
}

/// Compact per-SMU summary stored in place of full realization ensembles (plan §13.5: TARGET <= 64 B/block).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmuSummary {
    /// Ensemble e-type mean grade/metal.
    pub e_type: f32,
    /// Conditional variance across realizations.
    pub cond_variance: f32,
    /// 10th percentile of block metal/grade.
    pub p10_metal: f32,
    /// 50th percentile (median) of block metal/grade.
    pub p50_metal: f32,
    /// 90th percentile of block metal/grade.
    pub p90_metal: f32,
    /// Distance to nearest conditioning datum, m.
    pub distance_to_data_m: f32,
    /// Exceedance probabilities $P(Z > c_k)$ at up to 4 registered cut-offs.
    pub prob_above_cutoffs: [f32; 4],
    /// Top-4 domain membership probabilities quantized to `u16` (`65535 == 1.0`).
    pub domain_probs_q16: [u16; 4],
    /// Domain IDs corresponding to `domain_probs_q16`.
    pub domain_ids: [u16; 4],
    /// Number of realizations summarized (capped at `u16::MAX`).
    pub realization_count: u16,
    /// Status flags (bit 0 = populated, bit 1 = soft-contact blended).
    pub flags: u16,
}

// Compile-time enforcement of plan §13.5 & BD-240 storage budget (<= 64 bytes per SMU block).
const _: () = assert!(std::mem::size_of::<SmuSummary>() <= 64);

impl SmuSummary {
    /// Inactive background sentinel stored in unpopulated `VdbGrid` leaves (`flags == 0`).
    pub const EMPTY: Self = Self {
        e_type: 0.0,
        cond_variance: 0.0,
        p10_metal: 0.0,
        p50_metal: 0.0,
        p90_metal: 0.0,
        distance_to_data_m: 0.0,
        prob_above_cutoffs: [0.0; 4],
        domain_probs_q16: [0; 4],
        domain_ids: [0; 4],
        realization_count: 0,
        flags: 0,
    };
}

/// Sparse `VdbGrid<SmuSummary>` brick summary store paired with per-brick `FMNEBRCK` digests for
/// regenerate-don't-store verification (`BD-240`, `BD-191`, `G-STRATA-5`, plan §13.5).
///
/// Each active `8×8×8` [`BrickCoord`] maps 1-to-1 onto one `8×8×8` `VdbGrid` leaf (`512` SMU
/// summaries, `<= 64 B/block` resident including leaf bitmask and tree overhead), while unpopulated
/// waste/air bricks allocate zero leaves. Full realizations are never retained after a brick is
/// summarized; callers regenerate any `(coord, realization)` on demand via
/// [`Self::regenerate_verified_brick`].
pub struct SparseBrickSummaryGrid {
    spec_hash: Digest32,
    grid: BrickGridSpec,
    vdb: VdbGrid<SmuSummary>,
    brick_digests: BTreeMap<(BrickCoord, u32), Digest32>,
    active_bricks: BTreeMap<BrickCoord, u32>,
}

/// Exact brick-level conditional tonnage/grade expectations accumulated in `f64` from the
/// regenerated realization ensemble before discarding full realizations (`NB-21.1`, `L-6`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrickCutoffAccumulation {
    /// Folded BLAKE3 digest over all `realizations` canonical `FMNEBRCK` digests for this brick.
    pub folded_brick_digest: Digest32,
    /// Sum across all `512` SMU nodes in the brick of `P(Z_v > c_k) = (1/R) Σ_r 1_{Z_{v,r} > c_k}`.
    pub sum_prob_above: [Qty<SampleValue>; 4],
    /// Sum across all `512` SMU nodes in the brick of `E[Z_v · 1_{Z_v > c_k}]` (non-negative grade),
    /// ensuring exact conditional metal recovery and `E[Z | Z > c_k] >= c_k`.
    pub sum_grade_above: [Qty<SampleValue>; 4],
}

impl SparseBrickSummaryGrid {
    /// Construct an empty sparse brick summary grid bound to `(spec_hash, grid)`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `grid` fails [`BrickGridSpec::new`] validation.
    pub fn new(spec_hash: Digest32, grid: BrickGridSpec) -> Result<Self, GeostatError> {
        let validated = BrickGridSpec::new(grid.origin_m, grid.node_spacing_m)?;
        Ok(Self {
            spec_hash,
            grid: validated,
            vdb: VdbGrid::new(SmuSummary::EMPTY),
            brick_digests: BTreeMap::new(),
            active_bricks: BTreeMap::new(),
        })
    }

    /// Governing `BeliefSpec` content digest.
    #[must_use]
    pub const fn spec_hash(&self) -> Digest32 {
        self.spec_hash
    }

    /// Validated `8×8×8` brick grid geometry.
    #[must_use]
    pub const fn grid_spec(&self) -> BrickGridSpec {
        self.grid
    }

    /// Number of populated active `8×8×8` bricks.
    #[must_use]
    pub fn active_brick_count(&self) -> usize {
        self.active_bricks.len()
    }

    /// Number of active SMU summary voxels in the underlying `VdbGrid`.
    #[must_use]
    pub fn active_voxel_count(&self) -> u64 {
        self.vdb.active_count()
    }

    /// Layout-estimated resident memory and leaf topology statistics of the sparse `VdbGrid`.
    #[must_use]
    pub fn memory_stats(&self) -> VdbStats {
        self.vdb.memory_stats()
    }

    /// Read the compact [`SmuSummary`] for an active voxel, or `None` if unpopulated.
    #[must_use]
    pub fn get_summary(&self, voxel: [i32; 3]) -> Option<SmuSummary> {
        self.vdb.is_active(voxel).then(|| self.vdb.get(voxel))
    }

    /// Stored canonical `FMNEBRCK` digest for `(coord, realization)`, if populated.
    #[must_use]
    pub fn expected_brick_digest(&self, coord: BrickCoord, realization: u32) -> Option<Digest32> {
        self.brick_digests.get(&(coord, realization)).copied()
    }

    /// Canonical Merkle root across all active bricks populated for `realization`.
    #[must_use]
    pub fn merkle_root_for_realization(&self, realization: u32) -> Digest32 {
        let pairs: Vec<(BrickCoord, Digest32)> = self
            .brick_digests
            .iter()
            .filter_map(|(&(coord, r), &digest)| (r == realization).then_some((coord, digest)))
            .collect();
        brick_merkle_root(&pairs)
    }

    /// Regenerate `realizations` (`0..realizations`) for one active `8×8×8` brick, populate its
    /// compact `<= 64 B` [`SmuSummary`] leaf, and return both the folded `FMNEBRCK` digest and
    /// exact `f64` conditional metal/exceedance sums (`E[1_{Z > c_k}]`, `E[Z · 1_{Z > c_k}]`)
    /// accumulated before dropping the full realizations.
    ///
    /// # Errors
    /// Same as [`Self::populate_brick`].
    pub fn populate_brick_with_cutoffs(
        &mut self,
        spec: &BrickRegenSpec,
        coord: BrickCoord,
        realizations: u32,
        conditioning: &[ConditioningPoint],
        transform: &NormalScoreTransform,
        meta: &SmuSummaryMeta,
    ) -> Result<BrickCutoffAccumulation, GeostatError> {
        if spec.spec_hash != self.spec_hash {
            return Err(GeostatError::DigestMismatch {
                expected: self.spec_hash.to_hex(),
                actual: spec.spec_hash.to_hex(),
            });
        }
        if spec.grid != self.grid {
            return Err(GeostatError::invalid(
                "sparse_brick.grid",
                "spec.grid does not match SparseBrickSummaryGrid geometry",
            ));
        }
        if realizations == 0 {
            return Err(GeostatError::invalid(
                "sparse_brick.realizations",
                "at least one realization is required",
            ));
        }
        let _ = coord.pack_key()?;
        check_conditioning(conditioning)?;

        let r_count = realizations as usize;
        let mut node_reals: Vec<Vec<Qty<SampleValue>>> = (0..BRICK_NODES)
            .map(|_| Vec::with_capacity(r_count))
            .collect();
        let mut digests: Vec<(u32, Digest32)> = Vec::with_capacity(r_count);

        for r in 0..realizations {
            let brick = regenerate_brick(spec, r, coord, conditioning)?;
            digests.push((r, brick.digest));
            for (idx, &ns_val) in brick.values.iter().enumerate() {
                let phys = transform.back_transform(NormalScore(ns_val))?;
                node_reals[idx].push(phys.0);
            }
        }

        let coords_raw = self.grid.brick_node_coords_raw(coord);
        let mut summaries = Vec::with_capacity(BRICK_NODES);
        let mut sum_prob_above = [0.0_f64; 4];
        let mut sum_grade_above = [0.0_f64; 4];
        let inv_r = 1.0 / (r_count as f64);
        for (idx, reals) in node_reals.iter().enumerate() {
            let mut node_meta = *meta;
            if !conditioning.is_empty() {
                let p = coords_raw[idx];
                let mut best_sq = f64::INFINITY;
                for c in conditioning {
                    let cp = q3(c.pos_m);
                    let dx = p[0] - cp[0];
                    let dy = p[1] - cp[1];
                    let dz = p[2] - cp[2];
                    let d2 = dx * dx + dy * dy + dz * dz;
                    if d2 < best_sq {
                        best_sq = d2;
                    }
                }
                node_meta.distance_to_data_m = Qty::new(det::sqrt(best_sq));
            }
            summaries.push(summarize_smu_ensemble(reals, &node_meta)?);
            for (k, c_qty) in meta.cutoffs.iter().enumerate() {
                let c = c_qty.value();
                if c.is_finite() {
                    let mut count_above = 0u64;
                    let mut grade_sum = 0.0_f64;
                    for &rv in reals {
                        let v = rv.value();
                        if v > c {
                            count_above += 1;
                            grade_sum += v.max(0.0);
                        }
                    }
                    sum_prob_above[k] += (count_above as f64) * inv_r;
                    sum_grade_above[k] += grade_sum * inv_r;
                }
            }
        }

        // Commit atomically after every realization and summary has succeeded.
        for ix in 0..BRICK_EDGE {
            for iy in 0..BRICK_EDGE {
                for iz in 0..BRICK_EDGE {
                    let idx = ix * (BRICK_EDGE * BRICK_EDGE) + iy * BRICK_EDGE + iz;
                    self.vdb.set(coord.voxel_coord(ix, iy, iz), summaries[idx]);
                }
            }
        }
        let mut fold_buf = Vec::with_capacity(8 + 12 + 4 + r_count * 32);
        fold_buf.extend_from_slice(b"FMNEVDBB");
        fold_buf.extend_from_slice(&coord.bx.to_le_bytes());
        fold_buf.extend_from_slice(&coord.by.to_le_bytes());
        fold_buf.extend_from_slice(&coord.bz.to_le_bytes());
        fold_buf.extend_from_slice(&realizations.to_le_bytes());
        for (r, d) in digests {
            self.brick_digests.insert((coord, r), d);
            fold_buf.extend_from_slice(d.as_bytes());
        }
        self.active_bricks.insert(coord, realizations);
        Ok(BrickCutoffAccumulation {
            folded_brick_digest: blake3_hash(&fold_buf),
            sum_prob_above: sum_prob_above.map(Qty::new),
            sum_grade_above: sum_grade_above.map(Qty::new),
        })
    }

    /// Regenerate `realizations` (`0..realizations`) for one active `8×8×8` brick, back-transform to
    /// physical space via `transform`, store its 512 compact [`SmuSummary`] values into one sparse
    /// `VdbGrid` leaf, record each realization's `FMNEBRCK` digest, and drop the full realizations.
    ///
    /// Returns a BLAKE3 digest folding the `realizations` canonical `FMNEBRCK` digests of this brick.
    ///
    /// # Errors
    /// - [`GeostatError::DigestMismatch`] (`FMINE-REF-505`) if `spec.spec_hash != self.spec_hash`.
    /// - [`GeostatError::Invalid`] if `realizations == 0`, `spec.grid != self.grid`, `coord` is out
    ///   of bounds, or summary/back-transform inputs are invalid.
    pub fn populate_brick(
        &mut self,
        spec: &BrickRegenSpec,
        coord: BrickCoord,
        realizations: u32,
        conditioning: &[ConditioningPoint],
        transform: &NormalScoreTransform,
        meta: &SmuSummaryMeta,
    ) -> Result<Digest32, GeostatError> {
        self.populate_brick_with_cutoffs(spec, coord, realizations, conditioning, transform, meta)
            .map(|acc| acc.folded_brick_digest)
    }

    /// Regenerate `(coord, realization)` on demand and verify `G-STRATA-5` (`FMINE-REF-505`) against
    /// the canonical `FMNEBRCK` digest stored when this brick was populated.
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] if `(coord, realization)` was not populated in this store.
    /// - [`GeostatError::DigestMismatch`] (`FMINE-REF-505`) if `spec.spec_hash` or the regenerated
    ///   brick digest does not match the recorded digest.
    pub fn regenerate_verified_brick(
        &self,
        spec: &BrickRegenSpec,
        realization: u32,
        coord: BrickCoord,
        conditioning: &[ConditioningPoint],
    ) -> Result<RegeneratedBrick, GeostatError> {
        let Some(expected) = self.expected_brick_digest(coord, realization) else {
            return Err(GeostatError::invalid(
                "sparse_brick.coord",
                format!(
                    "brick ({}, {}, {}) realization {realization} is not populated",
                    coord.bx, coord.by, coord.bz
                ),
            ));
        };
        if spec.spec_hash != self.spec_hash {
            return Err(GeostatError::DigestMismatch {
                expected: self.spec_hash.to_hex(),
                actual: spec.spec_hash.to_hex(),
            });
        }
        let brick = regenerate_brick(spec, realization, coord, conditioning)?;
        verify_brick_regeneration(expected, &brick)?;
        Ok(brick)
    }
}

/// Inputs for computing a compact [`SmuSummary`] from an ensemble of physical-space SMU values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmuSummaryMeta {
    /// Up to 4 cut-off thresholds (unused slots may be `Qty::new(f64::INFINITY)`).
    pub cutoffs: [Qty<SampleValue>; 4],
    /// Distance to nearest conditioning datum, m (`>= 0`, finite).
    pub distance_to_data_m: Qty<Length>,
    /// Top-4 domain membership probabilities in `[0, 1]`.
    pub domain_probs: [Qty<Probability>; 4],
    /// Corresponding domain IDs.
    pub domain_ids: [u16; 4],
    /// Whether this SMU was produced with soft-contact blending.
    pub soft_contact: bool,
}

/// Summarize an ensemble of SMU physical-space realizations into a `<= 64 B` [`SmuSummary`] (`BD-240`, plan §13.5).
///
/// # Errors
/// [`GeostatError::Invalid`] if `realizations` is empty, any realization is non-finite, `distance_to_data_m`
/// is negative or non-finite, or any `domain_probs` entry lies outside `[0, 1]`.
pub fn summarize_smu_ensemble(
    realizations: &[Qty<SampleValue>],
    meta: &SmuSummaryMeta,
) -> Result<SmuSummary, GeostatError> {
    if realizations.is_empty() {
        return Err(GeostatError::invalid(
            "smu.realizations",
            "at least one realization is required",
        ));
    }
    let dist_m = meta.distance_to_data_m.value();
    if !(dist_m.is_finite() && dist_m >= 0.0) {
        return Err(GeostatError::invalid(
            "smu.distance_to_data_m",
            format!("{dist_m} must be finite and non-negative"),
        ));
    }
    let mut raw_reals = Vec::with_capacity(realizations.len());
    for (i, &v) in realizations.iter().enumerate() {
        let val = v.value();
        if !val.is_finite() {
            return Err(GeostatError::invalid(
                format!("smu.realizations[{i}]"),
                format!("{val} is not finite"),
            ));
        }
        raw_reals.push(val);
    }
    let mut domain_probs_q16 = [0u16; 4];
    let mut domain_prob_sum = 0.0;
    for (i, &p) in meta.domain_probs.iter().enumerate() {
        let p = p.value();
        if !(p.is_finite() && (0.0..=1.0).contains(&p)) {
            return Err(GeostatError::invalid(
                format!("smu.domain_probs[{i}]"),
                format!("{p} must be in [0, 1]"),
            ));
        }
        domain_prob_sum += p;
        domain_probs_q16[i] = (p * 65_535.0).round() as u16;
    }
    if domain_prob_sum > 1.0 + 1e-9 {
        return Err(GeostatError::invalid(
            "smu.domain_probs",
            format!("domain membership probabilities sum to {domain_prob_sum} > 1.0"),
        ));
    }

    let n = raw_reals.len();
    let nf = n as f64;
    let mean = raw_reals.iter().fold(0.0, |acc, &v| acc + v) / nf;
    let var = raw_reals
        .iter()
        .fold(0.0, |acc, &v| acc + (v - mean) * (v - mean))
        / nf;

    let mut sorted = raw_reals.clone();
    sorted.sort_by(f64::total_cmp);

    let p10 = empirical_quantile_sorted(&sorted, 0.10);
    let p50 = empirical_quantile_sorted(&sorted, 0.50);
    let p90 = empirical_quantile_sorted(&sorted, 0.90);

    let mut prob_above_cutoffs = [0.0f32; 4];
    for (slot, &c) in prob_above_cutoffs.iter_mut().zip(&meta.cutoffs) {
        let c = c.value();
        if c.is_nan() {
            return Err(GeostatError::invalid("smu.cutoffs", "NaN cutoff"));
        }
        let count = raw_reals.iter().filter(|&&v| v > c).count();
        *slot = (count as f64 / nf) as f32;
    }

    let flags = 1u16 | if meta.soft_contact { 2u16 } else { 0u16 };
    let realization_count = u16::try_from(n).unwrap_or(u16::MAX);

    Ok(SmuSummary {
        e_type: mean as f32,
        cond_variance: var as f32,
        p10_metal: p10 as f32,
        p50_metal: p50 as f32,
        p90_metal: p90 as f32,
        distance_to_data_m: dist_m as f32,
        prob_above_cutoffs,
        domain_probs_q16,
        domain_ids: meta.domain_ids,
        realization_count,
        flags,
    })
}

/// Parameters for variance-preserving soft-contact partition-of-unity blending (`BD-317`, plan §13.5 / `GB-12`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoftContactSpec {
    /// Logistic contact transition width $\ell > 0$, m.
    pub transition_width: TransitionWidthM,
    /// Cross-correlation $\rho_{ab} \in (-1, 1]$ between domain A and domain B Gaussian fields.
    pub rho_ab: CrossCorrelation,
}

impl SoftContactSpec {
    /// Validate a soft-contact blending specification.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `transition_width <= 0` or non-finite, or `rho_ab` is outside `(-1, 1]`.
    pub fn new(
        transition_width: TransitionWidthM,
        rho_ab: CrossCorrelation,
    ) -> Result<Self, GeostatError> {
        let tw = transition_width.0.value();
        let rho = rho_ab.0.value();
        if !(tw.is_finite() && tw > 0.0) {
            return Err(GeostatError::invalid(
                "soft_contact.transition_width",
                format!("{tw} must be positive and finite"),
            ));
        }
        if !(rho.is_finite() && rho > -1.0 && rho <= 1.0) {
            return Err(GeostatError::invalid(
                "soft_contact.rho_ab",
                format!("{rho} must be finite and in (-1, 1]"),
            ));
        }
        Ok(Self {
            transition_width,
            rho_ab,
        })
    }
}

/// Variance-preserving soft-contact blend in normal-score space (`BD-317`, plan §13.5):
///
/// $$w = \sigma(\phi(x) / \ell), \qquad
/// Z = \frac{w Z_a + (1 - w) Z_b}{\sqrt{w^2 + (1 - w)^2 + 2 w (1 - w)\rho_{ab}}}.$$
///
/// When $Z_a, Z_b \sim \mathcal{N}(0, 1)$ with $\operatorname{Corr}(Z_a, Z_b) = \rho_{ab}$, the blended
/// normal score $Z$ has exact unit variance $\operatorname{Var}(Z) = 1$ at every signed distance $\phi(x)$.
///
/// # Errors
/// [`GeostatError::Invalid`] if any input is non-finite or `spec` is invalid.
pub fn blend_soft_contact(
    z_a: NormalScore,
    z_b: NormalScore,
    signed_distance: SignedDistanceM,
    spec: &SoftContactSpec,
) -> Result<NormalScore, GeostatError> {
    let _ = SoftContactSpec::new(spec.transition_width, spec.rho_ab)?;
    let za = z_a.0.value();
    let zb = z_b.0.value();
    let sd = signed_distance.0.value();
    for (name, v) in [
        ("soft_contact.z_a", za),
        ("soft_contact.z_b", zb),
        ("soft_contact.signed_distance", sd),
    ] {
        if !v.is_finite() {
            return Err(GeostatError::invalid(name, format!("{v} is not finite")));
        }
    }
    let u = sd / spec.transition_width.0.value();
    let w = logistic_sigmoid(u);
    let one_minus_w = 1.0 - w;
    let var = w * w + one_minus_w * one_minus_w + 2.0 * w * one_minus_w * spec.rho_ab.0.value();
    let denom = det::sqrt(var);
    Ok(NormalScore(Qty::new((w * za + one_minus_w * zb) / denom)))
}

/// Blend paired domain-A and domain-B normal-score fields across a contact signed-distance array (`BD-317`).
///
/// # Errors
/// [`GeostatError::Invalid`] if slice lengths differ or any value/spec is invalid.
pub fn blend_soft_contact_fields(
    field_a: &[Qty<NormalScoreUnit>],
    field_b: &[Qty<NormalScoreUnit>],
    signed_distances_m: &[Qty<Length>],
    spec: &SoftContactSpec,
) -> Result<Vec<Qty<NormalScoreUnit>>, GeostatError> {
    let _ = SoftContactSpec::new(spec.transition_width, spec.rho_ab)?;
    if field_a.len() != field_b.len() || field_a.len() != signed_distances_m.len() {
        return Err(GeostatError::invalid(
            "soft_contact.fields",
            format!(
                "length mismatch: field_a={}, field_b={}, signed_distances={}",
                field_a.len(),
                field_b.len(),
                signed_distances_m.len()
            ),
        ));
    }
    let mut out = Vec::with_capacity(field_a.len());
    for ((&za, &zb), &phi) in field_a.iter().zip(field_b).zip(signed_distances_m) {
        let z = blend_soft_contact(NormalScore(za), NormalScore(zb), SignedDistanceM(phi), spec)?;
        out.push(z.0);
    }
    Ok(out)
}

fn logistic_sigmoid(u: f64) -> f64 {
    if u >= 0.0 {
        1.0 / (1.0 + det::exp(-u))
    } else {
        let e = det::exp(u);
        e / (1.0 + e)
    }
}

fn empirical_quantile_sorted(sorted: &[f64], q: f64) -> f64 {
    let n = sorted.len();
    if n == 1 {
        return sorted[0];
    }
    let pos = q * ((n - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(n - 1);
    let frac = pos - (lo as f64);
    sorted[lo] + frac * (sorted[hi] - sorted[lo])
}

fn check_point(field: &str, p: [f64; 3]) -> Result<(), GeostatError> {
    if p.iter().any(|c| !c.is_finite()) {
        return Err(GeostatError::invalid(field, format!("{p:?} is not finite")));
    }
    Ok(())
}

fn check_conditioning(conditioning: &[ConditioningPoint]) -> Result<(), GeostatError> {
    for (i, pt) in conditioning.iter().enumerate() {
        check_point(&format!("conditioning[{i}].pos_m"), q3(pt.pos_m))?;
        if !pt.value.value().is_finite() {
            return Err(GeostatError::invalid(
                format!("conditioning[{i}].value"),
                format!("{} is not finite", pt.value.value()),
            ));
        }
    }
    Ok(())
}

fn check_no_duplicate_targets(targets: &[[f64; 3]]) -> Result<(), GeostatError> {
    let mut keyed: Vec<([u64; 3], usize)> = targets
        .iter()
        .enumerate()
        .map(|(i, p)| {
            (
                [
                    canonical_f64_bits(p[0]),
                    canonical_f64_bits(p[1]),
                    canonical_f64_bits(p[2]),
                ],
                i,
            )
        })
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    for pair in keyed.windows(2) {
        if pair[0].0 == pair[1].0 {
            return Err(GeostatError::invalid(
                "sgs.targets",
                format!(
                    "duplicate target coordinate at indices {} and {}",
                    pair[0].1, pair[1].1
                ),
            ));
        }
    }
    Ok(())
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn canonical_f64_bits(x: f64) -> u64 {
    if x == 0.0 {
        0.0_f64.to_bits()
    } else {
        x.to_bits()
    }
}

fn zig_zag_u64(k: i64) -> u64 {
    ((k << 1) ^ (k >> 63)) as u64
}

fn normal_from_block(blk: [u32; 4]) -> f64 {
    let u1_bits = ((u64::from(blk[0]) | (u64::from(blk[1]) << 32)) >> 11) | 1;
    let u2_bits = ((u64::from(blk[2]) | (u64::from(blk[3]) << 32)) >> 11) | 1;
    let u1 = (u1_bits as f64) * (1.0 / 9_007_199_254_740_992.0);
    let u2 = (u2_bits as f64) * (1.0 / 9_007_199_254_740_992.0);
    let r = det::sqrt(-2.0 * det::ln(u1));
    let theta = 2.0 * PI * u2;
    r * det::cos(theta)
}

fn next_bounded_usize(stream: &mut PhiloxStream, bound: usize) -> usize {
    let b = bound as u64;
    let zone = u64::MAX - (u64::MAX % b);
    loop {
        let r = stream.next_u64();
        if r < zone {
            return (r % b) as usize;
        }
    }
}

fn hash_rng_key(key: RngKey) -> Digest32 {
    let mut buf = [0u8; 32];
    buf[0..8].copy_from_slice(&key.seed_root.to_le_bytes());
    buf[8..12].copy_from_slice(&key.partition.to_le_bytes());
    buf[12..16].copy_from_slice(&key.domain.to_le_bytes());
    buf[16..20].copy_from_slice(&key.var_group.to_le_bytes());
    buf[20..24].copy_from_slice(&key.realization.to_le_bytes());
    buf[24..32].copy_from_slice(&key.brick.to_le_bytes());
    blake3_hash(&buf)
}

fn derive_tag_digest(base: &Digest32, tag: &[u8; 8], a: u32, b: u32) -> Digest32 {
    let mut buf = [0u8; 48];
    buf[0..8].copy_from_slice(tag);
    buf[8..40].copy_from_slice(base.as_bytes());
    buf[40..44].copy_from_slice(&a.to_le_bytes());
    buf[44..48].copy_from_slice(&b.to_le_bytes());
    blake3_hash(&buf)
}

fn derive_child_rng_key(base: &Digest32, tag: &[u8; 8], a: u32, b: u32) -> RngKey {
    let d = derive_tag_digest(base, tag, a, b);
    let bytes = d.as_bytes();
    RngKey {
        seed_root: u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]),
        partition: u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
        domain: u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
        var_group: u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
        realization: u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
        brick: u64::from_le_bytes([
            bytes[24], bytes[25], bytes[26], bytes[27], bytes[28], bytes[29], bytes[30], bytes[31],
        ]),
    }
}

fn coordinate_nugget_normal(nugget_key_digest: &Digest32, pos_m: [f64; 3]) -> f64 {
    let mut buf = [0u8; 32 + 24];
    buf[0..32].copy_from_slice(nugget_key_digest.as_bytes());
    buf[32..40].copy_from_slice(&canonical_f64_bits(pos_m[0]).to_le_bytes());
    buf[40..48].copy_from_slice(&canonical_f64_bits(pos_m[1]).to_le_bytes());
    buf[48..56].copy_from_slice(&canonical_f64_bits(pos_m[2]).to_le_bytes());
    let d = blake3_hash(&buf);
    let b = d.as_bytes();
    let key = RngKey {
        seed_root: u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
        partition: u32::from_le_bytes([b[8], b[9], b[10], b[11]]),
        domain: u32::from_le_bytes([b[12], b[13], b[14], b[15]]),
        var_group: u32::from_le_bytes([b[16], b[17], b[18], b[19]]),
        realization: u32::from_le_bytes([b[20], b[21], b[22], b[23]]),
        brick: u64::from_le_bytes([b[24], b[25], b[26], b[27], b[28], b[29], b[30], b[31]]),
    };
    let mut stream = PhiloxStream::new(key);
    stream.next_normal()
}

/// Uniformly distributed 3D rotation matrix in $SO(3)$ via Shoemake's unit quaternion method.
fn random_rotation_so3(stream: &mut PhiloxStream) -> [[f64; 3]; 3] {
    let u1 = stream.next_f64_open01();
    let u2 = stream.next_f64_open01();
    let u3 = stream.next_f64_open01();
    let a = det::sqrt(1.0 - u1);
    let b = det::sqrt(u1);
    let (s2, c2) = det::sin_cos(2.0 * PI * u2);
    let (s3, c3) = det::sin_cos(2.0 * PI * u3);
    let (qx, qy, qz, qw) = (a * s2, a * c2, b * s3, b * c3);
    [
        [
            1.0 - 2.0 * (qy * qy + qz * qz),
            2.0 * (qx * qy - qz * qw),
            2.0 * (qx * qz + qy * qw),
        ],
        [
            2.0 * (qx * qy + qz * qw),
            1.0 - 2.0 * (qx * qx + qz * qz),
            2.0 * (qy * qz - qx * qw),
        ],
        [
            2.0 * (qx * qz - qy * qw),
            2.0 * (qy * qz + qx * qw),
            1.0 - 2.0 * (qx * qx + qy * qy),
        ],
    ]
}

/// Quasi-uniform Fibonacci lattice on the upper hemisphere rotated by `rot` in $SO(3)$.
fn fibonacci_hemisphere(n_lines: usize, rot: &[[f64; 3]; 3]) -> Vec<[f64; 3]> {
    // Golden angle = pi * (3 - sqrt(5)).
    let golden_angle = PI * (3.0 - det::sqrt(5.0));
    let nf = n_lines as f64;
    let mut out = Vec::with_capacity(n_lines);
    for l in 0..n_lines {
        let z = (l as f64 + 0.5) / nf;
        let r = det::sqrt((1.0 - z * z).max(0.0));
        let theta = (l as f64) * golden_angle;
        let cycles = theta * (0.5 * FRAC_1_PI);
        let frac = cycles - cycles.floor();
        let (st, ct) = det::sin_cos(2.0 * PI * frac);
        let vx = r * ct;
        let vy = r * st;
        let vz = z;
        out.push([
            rot[0][0] * vx + rot[0][1] * vy + rot[0][2] * vz,
            rot[1][0] * vx + rot[1][1] * vy + rot[1][2] * vz,
            rot[2][0] * vx + rot[2][1] * vy + rot[2][2] * vz,
        ]);
    }
    out
}

fn hash_f64_slice(tag: &[u8; 8], values: &[f64]) -> Digest32 {
    let mut buf = Vec::with_capacity(8 + 8 + values.len() * 8);
    buf.extend_from_slice(tag);
    buf.extend_from_slice(&(values.len() as u64).to_le_bytes());
    for &v in values {
        buf.extend_from_slice(&canonical_f64_bits(v).to_le_bytes());
    }
    blake3_hash(&buf)
}
