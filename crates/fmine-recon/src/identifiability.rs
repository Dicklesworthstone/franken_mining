//! Full bias identifiability analysis, observation-operator rank/nullspace decomposition,
//! `FMINE-REF-104` attribution refusal, and Measurement Value of Information (`BD-153`, plan §20.6,
//! `G-TOUCH-2`, `GB-25`).
//! Determinism: DeterministicPerIsa (column-pivoted Modified Gram–Schmidt QR with Kahan–Parlett
//! re-orthogonalization + equilibrated SPD precision inversion).

use std::collections::BTreeSet;

use fmine_core::codec::Encoder;
use fmine_core::det;
use fmine_core::hash::blake3_hash;
use fmine_units::{Neutral, Qty};

use crate::bias::HierarchicalBiasResult;
use crate::error::ReconError;
use crate::linear::{IDENTIFIABILITY_CORRELATION_LIMIT, solve_equilibrated_spd};
use crate::{Correlation, PrecisionUnit, Probability, Usd, VarianceUnit};

/// `sqrt(2 / pi)`: exact expected reduction in absolute error `E[|X|]` per unit SD reduction
/// under a zero-mean Gaussian posterior (normal linear-loss EVSI coefficient).
const SQRT_TWO_OVER_PI: f64 = 0.797_884_560_802_865_4;

/// Relative pivot cutoff for numerical rank determination of the weighted observation operator.
const RANK_REL_TOL: f64 = 1.0e-10;

/// Largest squared projection on ker(H) treated as numerical zero.
const NULLSPACE_PROJECTION_TOL: f64 = 1.0e-10;

/// Candidate separating measurement category from plan §20.6.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CandidateMeasurementKind {
    SamplerAudit,
    CrossBeltAnalyser,
    StockpileResurvey,
    CheckAssayRoundRobin,
    DensityProgramme,
    GradeControlInfill,
}

impl CandidateMeasurementKind {
    /// Stable canonical tag.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SamplerAudit => "sampler_audit",
            Self::CrossBeltAnalyser => "cross_belt_analyser",
            Self::StockpileResurvey => "stockpile_resurvey",
            Self::CheckAssayRoundRobin => "check_assay_round_robin",
            Self::DensityProgramme => "density_programme",
            Self::GradeControlInfill => "grade_control_infill",
        }
    }
}

/// Request for full observation-operator rank + posterior correlation identifiability analysis
/// (`BD-153`, plan §20.6).
#[derive(Clone, Debug, PartialEq)]
pub struct IdentifiabilityRequest {
    /// Parameter names (`len = k`, unique non-empty).
    pub parameter_names: Vec<String>,
    /// Prior means (`len = k`).
    pub prior_means: Vec<Qty<Neutral>>,
    /// Row-major `k x k` SPD prior covariance matrix `Sigma_0`.
    pub prior_covariance: Vec<Qty<VarianceUnit>>,
    /// Row-major `n_obs x k` linear observation operator `H` restricted to the bias parameters.
    pub observation_design: Vec<Qty<Neutral>>,
    /// Observed scalar values `y` (`len = n_obs`).
    pub observed: Vec<Qty<Neutral>>,
    /// Observation standard deviations `sigma` (`len = n_obs`, all `> 0`).
    pub obs_sds: Vec<Qty<Neutral>>,
    /// Credible level in `(0, 1)` (e.g. `0.90` or `0.95`).
    pub confidence_level: Qty<Probability>,
}

/// Posterior summary of one orthonormal contrast `c^T b` spanning `row(H)` (always determined by
/// the data even when individual bias parameters are confounded).
#[derive(Clone, Debug, PartialEq)]
pub struct DeterminedContrastBasis {
    /// Orthonormal unit contrast vector `c` (`len = k`, `||c||_2 = 1`).
    pub weights: Vec<Qty<Neutral>>,
    /// Human-readable formula naming non-zero parameter weights.
    pub formula: String,
    /// Posterior mean `c^T mu_post`.
    pub posterior_mean: Qty<Neutral>,
    /// Posterior standard deviation `sqrt(c^T Sigma_post c)`.
    pub posterior_sd: Qty<Neutral>,
}

/// Per-parameter identifiability status and marginal posterior summary.
#[derive(Clone, Debug, PartialEq)]
pub struct ParameterIdentifiability {
    /// Parameter name.
    pub name: String,
    /// Posterior mean.
    pub posterior_mean: Qty<Neutral>,
    /// Posterior standard deviation.
    pub posterior_sd: Qty<Neutral>,
    /// Lower central credible bound.
    pub ci_lower: Qty<Neutral>,
    /// Upper central credible bound.
    pub ci_upper: Qty<Neutral>,
    /// Fraction of marginal prior variance reduced by data: `1 - var_post / var_prior`.
    pub variance_reduction_fraction: Qty<Neutral>,
    /// Squared projection of `e_i` onto `ker(H)` (`0.0` iff `e_i` lies in `row(H)`).
    pub nullspace_weight: Qty<Neutral>,
    /// Maximum `|posterior_corr(i, j)|` across all `j != i`.
    pub max_abs_pair_correlation: Qty<Correlation>,
    /// `true` iff `nullspace_weight <= 1e-10` AND `max_abs_pair_correlation <= 0.80`.
    pub identifiable: bool,
}

/// Pair of bias parameters refused separate attribution under `G-TOUCH-2` (`FMINE-REF-104`).
#[derive(Clone, Debug, PartialEq)]
pub struct ConfoundedBiasPair {
    /// First parameter name.
    pub first: String,
    /// Second parameter name.
    pub second: String,
    /// Posterior Pearson correlation (`|corr| > 0.80`).
    pub correlation: Qty<Correlation>,
    /// `true` iff the pair also participates in a non-trivial nullspace of `H`.
    pub rank_deficient_split: bool,
}

/// Complete identifiability and rank-decomposition report (`BD-153`, plan §20.6).
#[derive(Clone, Debug, PartialEq)]
pub struct IdentifiabilityReport {
    /// Parameter names (`len = k`).
    pub parameter_names: Vec<String>,
    /// Total number of bias parameters `k`.
    pub parameter_count: usize,
    /// Numerical rank of the standardized observation operator `R^{-1/2} H`.
    pub observation_rank: usize,
    /// Dimension of `ker(H)` (`k - observation_rank`).
    pub nullspace_dimension: usize,
    /// Per-parameter identifiability diagnostics and marginal posteriors.
    pub parameters: Vec<ParameterIdentifiability>,
    /// Pairs with `|posterior_corr| > 0.80` refused separate attribution (`G-TOUCH-2`).
    pub confounded_pairs: Vec<ConfoundedBiasPair>,
    /// Orthonormal basis of `row(H)` — every linear contrast genuinely determined by observations.
    pub identifiable_contrasts: Vec<DeterminedContrastBasis>,
    /// Orthonormal basis of `ker(H)` — unobservable bias directions driven strictly by the prior.
    pub nullspace_directions: Vec<Vec<Qty<Neutral>>>,
    /// Full `k x k` posterior precision matrix `Lambda_post` (retained for exact VOI updates).
    pub posterior_precision: Vec<Qty<PrecisionUnit>>,
    /// Full `k x k` posterior covariance matrix `Sigma_post`.
    pub posterior_covariance: Vec<Qty<VarianceUnit>>,
    /// Weighted observation matrix `R^{-1/2} H` (`n_obs x k`) retained for exact post-measurement rank.
    pub weighted_design: Vec<Qty<Neutral>>,
    /// `true` iff `observation_rank == parameter_count` AND `confounded_pairs.is_empty()`.
    pub is_fully_identifiable: bool,
    /// Deterministic BLAKE3 hex digest.
    pub digest_hex: String,
}

impl IdentifiabilityReport {
    /// Returns `true` iff parameter `name` is individually identifiable (zero nullspace projection
    /// and no partner correlation `> 0.80`).
    #[must_use]
    pub fn is_parameter_identifiable(&self, name: &str) -> bool {
        self.parameters
            .iter()
            .find(|p| p.name == name)
            .is_some_and(|p| p.identifiable)
    }

    /// A determined contrast supported on exactly these two parameters, if one exists.
    /// DESIGN. A row-space basis can mix unrelated nodes. A pair-only vector must
    /// be perpendicular to every null direction restricted to those two coordinates.
    #[must_use]
    pub fn pair_contrast(&self, pair: &ConfoundedBiasPair) -> Option<String> {
        let i = self.parameter_names.iter().position(|n| n == &pair.first)?;
        let j = self
            .parameter_names
            .iter()
            .position(|n| n == &pair.second)?;
        let mut largest = 0.0;
        // When both coordinates are observed, their difference is determined.
        let (mut a, mut b) = (1.0, -1.0);
        for v in &self.nullspace_directions {
            let (x, y) = (v.get(i)?.value(), v.get(j)?.value());
            let norm_sq = x * x + y * y;
            if norm_sq > largest && norm_sq > NULLSPACE_PROJECTION_TOL {
                largest = norm_sq;
                (a, b) = (y, -x);
            }
        }
        let scale = a.signum() / det::sqrt(a * a + b * b);
        let (a, b) = (a * scale, b * scale);
        let residual: f64 = self
            .nullspace_directions
            .iter()
            .map(|v| {
                let dot = a * v[i].value() + b * v[j].value();
                dot * dot
            })
            .sum();
        if i == j
            || a.abs().min(b.abs()) <= 1e-6
            || !residual.is_finite()
            || residual > NULLSPACE_PROJECTION_TOL
        {
            return None;
        }
        let mut weights = vec![0.0; self.parameter_names.len()];
        weights[i] = a;
        weights[j] = b;
        Some(format_contrast_formula(&self.parameter_names, &weights))
    }
}

impl ConfoundedBiasPair {
    /// DESIGN. Minimum direct cost among campaigns that identify both partners.
    /// Break cost ties by higher net VOI across all targets, then stable candidate ID.
    #[must_use]
    pub fn cheapest_separator<'a>(
        &self,
        scores: &'a [MeasurementVoiScore],
    ) -> Option<&'a MeasurementVoiScore> {
        scores
            .iter()
            .filter(|s| {
                s.identifiable_after.contains(&self.first)
                    && s.identifiable_after.contains(&self.second)
            })
            .min_by(|a, b| {
                a.cost_usd
                    .value()
                    .abs()
                    .total_cmp(&b.cost_usd.value().abs())
                    .then_with(|| b.net_voi_usd.value().total_cmp(&a.net_voi_usd.value()))
                    .then_with(|| a.id.cmp(&b.id))
            })
    }
}

/// Candidate separating measurement whose Value of Information is scored under §20.6.
#[derive(Clone, Debug, PartialEq)]
pub struct CandidateMeasurement {
    /// Stable identifier (e.g. `"mill_head_stopped_belt_audit"`).
    pub id: String,
    /// Measurement campaign class (§20.6).
    pub kind: CandidateMeasurementKind,
    /// Human-readable description of the campaign.
    pub description: String,
    /// Linear design row `h_cand` aligned with `parameter_names` (`len = k`).
    pub design_row: Vec<Qty<Neutral>>,
    /// Expected 1-sigma measurement precision (`> 0`).
    pub obs_sd: Qty<Neutral>,
    /// Direct campaign cost in USD (`>= 0`).
    pub cost_usd: Qty<Usd>,
}

/// Request to score and rank candidate separating measurements by exact posterior-variance
/// reduction and Gaussian linear-loss Expected Value of Sample Information (`BD-153`, §20.6).
#[derive(Clone, Debug, PartialEq)]
pub struct MeasurementVoiRequest<'a> {
    /// Baseline identifiability report before running any candidate campaign.
    pub baseline: &'a IdentifiabilityReport,
    /// Parameter indices (`0..k`) whose unresolved bias error drives decision value (empty = all).
    pub target_indices: Vec<usize>,
    /// Annualized decision value exposure in USD per `1.0` unit of bias error (e.g. annual revenue).
    pub unit_error_value_usd: Qty<Usd>,
    /// Candidate measurements to evaluate and rank.
    pub candidates: Vec<CandidateMeasurement>,
}

/// Ranked VOI evaluation for one [`CandidateMeasurement`].
#[derive(Clone, Debug, PartialEq)]
pub struct MeasurementVoiScore {
    /// Candidate identifier.
    pub id: String,
    /// Measurement campaign class.
    pub kind: CandidateMeasurementKind,
    /// Human-readable description.
    pub description: String,
    /// Observation operator rank after adding this measurement.
    pub post_rank: usize,
    /// Maximum `|posterior_corr|` among pairs before the measurement.
    pub max_abs_corr_before: Qty<Correlation>,
    /// Maximum `|posterior_corr|` among pairs after the measurement.
    pub max_abs_corr_after: Qty<Correlation>,
    /// `true` iff adding this measurement yields full rank and `max_abs_corr_after <= 0.80`.
    pub resolves_identifiability: bool,
    /// Parameters clearing both the nullspace and all-partner correlation tests
    /// after this campaign, in baseline order. Other pairs may remain confounded.
    pub identifiable_after: Vec<String>,
    /// Mean fractional posterior variance reduction `1 - var_after / var_before` across targets.
    pub mean_variance_reduction_fraction: Qty<Neutral>,
    /// Fractional reduction of each target's marginal variance, in requested target order.
    pub variance_reduction_by_target: Vec<(String, Qty<Neutral>)>,
    /// Expected decision value of information in USD (`sum_i sqrt(2/pi) * V * (sd_before - sd_after)`).
    pub expected_value_usd: Qty<Usd>,
    /// Campaign direct cost in USD.
    pub cost_usd: Qty<Usd>,
    /// Net Value of Information (`expected_value_usd - cost_usd`).
    pub net_voi_usd: Qty<Usd>,
}

struct OperatorSubspaces {
    rank: usize,
    row_basis: Vec<Vec<f64>>,
    null_basis: Vec<Vec<f64>>,
}

/// Column-pivoted Modified Gram–Schmidt QR with Kahan–Parlett re-orthogonalization on `m x k`
/// matrix `a`, returning exact numerical rank, orthonormal basis of `row(a)`, and orthonormal basis
/// of `ker(a)`.
fn decompose_operator_subspaces(a: &[f64], m: usize, k: usize) -> OperatorSubspaces {
    if m == 0 || k == 0 {
        let mut null_basis = Vec::with_capacity(k);
        for j in 0..k {
            let mut e = vec![0.0_f64; k];
            e[j] = 1.0;
            null_basis.push(e);
        }
        return OperatorSubspaces {
            rank: 0,
            row_basis: Vec::new(),
            null_basis,
        };
    }

    // Store columns of A (k vectors of length m).
    let mut cols: Vec<Vec<f64>> = (0..k)
        .map(|j| (0..m).map(|i| a[i * k + j]).collect())
        .collect();
    let mut perm: Vec<usize> = (0..k).collect();
    let max_steps = m.min(k);
    let mut r_mat = vec![0.0_f64; max_steps * k];
    let mut q_cols: Vec<Vec<f64>> = Vec::with_capacity(max_steps);
    let mut rank = 0usize;
    let mut max_pivot = 0.0_f64;

    for s in 0..max_steps {
        let mut best_col = s;
        let mut best_norm2 = 0.0_f64;
        for (j, col) in cols.iter().enumerate().skip(s) {
            let n2: f64 = col.iter().map(|v| v * v).sum();
            if n2 > best_norm2 {
                best_norm2 = n2;
                best_col = j;
            }
        }
        let pivot_norm = det::sqrt(best_norm2);
        if s == 0 {
            max_pivot = pivot_norm;
        }
        if max_pivot <= 0.0 || pivot_norm <= RANK_REL_TOL * max_pivot {
            break;
        }
        if best_col != s {
            cols.swap(s, best_col);
            perm.swap(s, best_col);
            for prev in 0..s {
                r_mat.swap(prev * k + s, prev * k + best_col);
            }
        }
        let q: Vec<f64> = cols[s].iter().map(|v| v / pivot_norm).collect();
        r_mat[s * k + s] = pivot_norm;

        for j in (s + 1)..k {
            let mut dot1 = 0.0_f64;
            for i in 0..m {
                dot1 += q[i] * cols[j][i];
            }
            for i in 0..m {
                cols[j][i] -= dot1 * q[i];
            }
            // Second pass (Kahan-Parlett re-orthogonalization) for machine-precision orthogonality.
            let mut dot2 = 0.0_f64;
            for i in 0..m {
                dot2 += q[i] * cols[j][i];
            }
            for i in 0..m {
                cols[j][i] -= dot2 * q[i];
            }
            r_mat[s * k + j] = dot1 + dot2;
        }
        q_cols.push(q);
        rank += 1;
    }

    // Orthonormal basis of row(A) from the first `rank` rows of R * P^T.
    let mut raw_rows: Vec<Vec<f64>> = Vec::with_capacity(rank);
    for s in 0..rank {
        let mut row = vec![0.0_f64; k];
        for j in s..k {
            row[perm[j]] = r_mat[s * k + j];
        }
        raw_rows.push(row);
    }
    let row_basis = orthonormalize_vectors(raw_rows);

    // Exact nullspace basis of ker(A) via back-substitution on R_{11} u = -R_{12}[:, f].
    let mut raw_null: Vec<Vec<f64>> = Vec::with_capacity(k - rank);
    for free in rank..k {
        let mut u = vec![0.0_f64; rank];
        for s in (0..rank).rev() {
            let mut rhs = -r_mat[s * k + free];
            for j in (s + 1)..rank {
                rhs -= r_mat[s * k + j] * u[j];
            }
            u[s] = rhs / r_mat[s * k + s];
        }
        let mut v = vec![0.0_f64; k];
        for s in 0..rank {
            v[perm[s]] = u[s];
        }
        v[perm[free]] = 1.0;
        raw_null.push(v);
    }
    let null_basis = orthonormalize_vectors(raw_null);

    OperatorSubspaces {
        rank,
        row_basis,
        null_basis,
    }
}

fn orthonormalize_vectors(mut vecs: Vec<Vec<f64>>) -> Vec<Vec<f64>> {
    let mut basis: Vec<Vec<f64>> = Vec::with_capacity(vecs.len());
    for v in &mut vecs {
        for _ in 0..2 {
            for b in &basis {
                let proj: f64 = v.iter().zip(b).map(|(x, y)| x * y).sum();
                for (x, &y) in v.iter_mut().zip(b) {
                    *x -= proj * y;
                }
            }
        }
        let norm = det::sqrt(v.iter().map(|x| x * x).sum::<f64>());
        if norm > 1e-12 {
            let mut unit: Vec<f64> = v.iter().map(|x| x / norm).collect();
            // Canonicalize sign: first entry with |x| > 1e-9 is positive.
            if let Some(&first_nz) = unit.iter().find(|x| x.abs() > 1e-9)
                && first_nz < 0.0
            {
                for x in &mut unit {
                    *x = -*x;
                }
            }
            basis.push(unit);
        }
    }
    basis
}

fn format_contrast_formula(names: &[String], weights: &[f64]) -> String {
    let mut parts = Vec::new();
    for (name, &w) in names.iter().zip(weights) {
        if w.abs() > 1e-6 {
            parts.push(format!("{w:+.4}*{name}"));
        }
    }
    if parts.is_empty() {
        "0".to_string()
    } else {
        parts.join(" ")
    }
}

fn invert_spd(mat: &[f64], k: usize) -> Result<Vec<f64>, ReconError> {
    let mut inv = vec![0.0_f64; k * k];
    for j in 0..k {
        let mut ej = vec![0.0_f64; k];
        ej[j] = 1.0;
        let col = solve_equilibrated_spd(mat, &ej, k)?;
        for i in 0..k {
            inv[i * k + j] = col[i];
        }
    }
    for i in 0..k {
        for j in (i + 1)..k {
            let avg = 0.5 * (inv[i * k + j] + inv[j * k + i]);
            inv[i * k + j] = avg;
            inv[j * k + i] = avg;
        }
    }
    Ok(inv)
}

fn checked_inv_sd_and_var(sd: f64, context: &str) -> Result<(f64, f64), ReconError> {
    let var = sd * sd;
    if !(var.is_finite() && var > 0.0) {
        return Err(ReconError::NumericalFailure {
            detail: format!("{context} variance overflow/underflow (sd={sd})"),
        });
    }
    let inv_sd = 1.0 / sd;
    let inv_v = 1.0 / var;
    if !(inv_sd.is_finite() && inv_sd > 0.0 && inv_v.is_finite() && inv_v > 0.0) {
        return Err(ReconError::NumericalFailure {
            detail: format!("{context} precision overflow/underflow (sd={sd})"),
        });
    }
    Ok((inv_sd, inv_v))
}

fn validate_symmetric_matrix(mat: &[f64], k: usize, context: &str) -> Result<(), ReconError> {
    if mat.len() != k * k {
        return Err(ReconError::invalid(
            context,
            format!("expected {k}x{k} matrix, got len {}", mat.len()),
        ));
    }
    for i in 0..k {
        let diag = mat[i * k + i];
        if !(diag.is_finite() && diag > 0.0) {
            return Err(ReconError::invalid(
                context,
                format!("diagonal entry [{i},{i}] must be finite and > 0, got {diag}"),
            ));
        }
    }
    for i in 0..k {
        let di = mat[i * k + i];
        for j in (i + 1)..k {
            let a = mat[i * k + j];
            let b = mat[j * k + i];
            if !(a.is_finite() && b.is_finite()) {
                return Err(ReconError::invalid(
                    context,
                    format!("non-finite off-diagonal entry at [{i},{j}]"),
                ));
            }
            let dj = mat[j * k + j];
            let scale = a.abs().max(b.abs()).max(det::sqrt(di * dj)).max(1.0e-30);
            if (a - b).abs() > 1.0e-12 * scale {
                return Err(ReconError::invalid(
                    context,
                    format!("asymmetric matrix at [{i},{j}]: {a} != {b}"),
                ));
            }
        }
    }
    Ok(())
}

#[inline]
fn canonical_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

fn nullspace_weights(subspaces: &OperatorSubspaces, k: usize) -> Vec<f64> {
    let mut weights = vec![0.0; k];
    for v in &subspaces.null_basis {
        for (i, &vi) in v.iter().enumerate() {
            weights[i] += vi * vi;
        }
    }
    weights
}

fn identifiable(null_weight: f64, max_corr: f64) -> bool {
    null_weight <= NULLSPACE_PROJECTION_TOL && max_corr <= IDENTIFIABILITY_CORRELATION_LIMIT
}

fn partner_correlations(
    cov: &[f64],
    k: usize,
    mut on_confounded: impl FnMut(usize, usize, f64),
) -> Result<Vec<f64>, ReconError> {
    let mut sds = Vec::with_capacity(k);
    for i in 0..k {
        let vi = cov[i * k + i];
        if !vi.is_finite() || vi <= 0.0 {
            return Err(ReconError::NumericalFailure {
                detail: format!("invalid posterior variance for bias {i}"),
            });
        }
        sds.push(det::sqrt(vi));
    }
    let mut maxima = vec![0.0_f64; k];
    for (i, &si) in sds.iter().enumerate() {
        for j in (i + 1)..k {
            let sj = sds[j];
            let c = (cov[i * k + j] / si.max(sj)) / si.min(sj);
            if !c.is_finite() {
                return Err(ReconError::NumericalFailure {
                    detail: format!("non-finite posterior correlation for biases {i}, {j}"),
                });
            }
            let corr = c.clamp(-1.0, 1.0);
            maxima[i] = maxima[i].max(corr.abs());
            maxima[j] = maxima[j].max(corr.abs());
            if corr.abs() > IDENTIFIABILITY_CORRELATION_LIMIT {
                on_confounded(i, j, corr);
            }
        }
    }
    Ok(maxima)
}

/// Runs full linear-Gaussian identifiability analysis: checks the rank and nullspace of the
/// standardized observation operator `R^{-1/2} H`, computes posterior correlations and prior
/// variance reductions, and identifies every confounded pair (`BD-153`, plan §20.6, `G-TOUCH-2`).
pub fn analyze_identifiability(
    request: &IdentifiabilityRequest,
) -> Result<IdentifiabilityReport, ReconError> {
    let k = request.parameter_names.len();
    if k == 0 || k > 64 {
        return Err(ReconError::invalid(
            "identifiability.parameter_names",
            format!("require 1..=64 parameters, got {k}"),
        ));
    }
    if request.prior_means.len() != k || request.prior_covariance.len() != k * k {
        return Err(ReconError::invalid(
            "identifiability.prior",
            "prior_means or prior_covariance dimensions do not match parameter_names",
        ));
    }
    let n_obs = request.observed.len();
    if request.obs_sds.len() != n_obs || request.observation_design.len() != n_obs * k {
        return Err(ReconError::invalid(
            "identifiability.observations",
            "observation_design, observed, or obs_sds dimensions mismatch",
        ));
    }
    let conf_level = request.confidence_level.value();
    if !(conf_level.is_finite() && conf_level > 0.0 && conf_level < 1.0) {
        return Err(ReconError::invalid(
            "identifiability.confidence_level",
            format!("must lie in (0, 1), got {conf_level}"),
        ));
    }

    let mut seen_names = BTreeSet::new();
    for name in &request.parameter_names {
        if name.trim().is_empty() || !seen_names.insert(name.as_str()) {
            return Err(ReconError::invalid(
                "identifiability.parameter_names",
                format!("empty or duplicate parameter name '{name}'"),
            ));
        }
    }
    let prior_means: Vec<f64> = request.prior_means.iter().map(|v| v.value()).collect();
    let prior_cov: Vec<f64> = request.prior_covariance.iter().map(|v| v.value()).collect();
    let obs_design: Vec<f64> = request
        .observation_design
        .iter()
        .map(|v| v.value())
        .collect();
    let observed: Vec<f64> = request.observed.iter().map(|v| v.value()).collect();
    let obs_sds: Vec<f64> = request.obs_sds.iter().map(|v| v.value()).collect();
    if prior_means
        .iter()
        .chain(&prior_cov)
        .chain(&obs_design)
        .chain(&observed)
        .any(|v| !v.is_finite())
    {
        return Err(ReconError::invalid(
            "identifiability",
            "all prior and observation inputs must be finite",
        ));
    }
    if obs_sds.iter().any(|s| !s.is_finite() || *s <= 0.0) {
        return Err(ReconError::invalid(
            "identifiability.obs_sds",
            "all observation standard deviations must be finite and > 0",
        ));
    }

    // Prior precision Lambda_0 = Sigma_0^-1 and prior RHS Lambda_0 * mu_0.
    validate_symmetric_matrix(&prior_cov, k, "identifiability.prior_covariance")?;
    let prior_prec = invert_spd(&prior_cov, k)?;
    let mut post_prec = prior_prec.clone();
    let mut post_rhs = vec![0.0_f64; k];
    for i in 0..k {
        let mut s = 0.0_f64;
        for j in 0..k {
            s += prior_prec[i * k + j] * prior_means[j];
        }
        if !s.is_finite() {
            return Err(ReconError::NumericalFailure {
                detail: format!("prior RHS overflow at parameter index {i}"),
            });
        }
        post_rhs[i] = s;
    }

    let mut weighted_design = vec![0.0_f64; n_obs * k];
    for row_idx in 0..n_obs {
        let (inv_sd, inv_v) = checked_inv_sd_and_var(
            obs_sds[row_idx],
            &format!("identifiability.obs_sds[{row_idx}]"),
        )?;
        for i in 0..k {
            let h_i = obs_design[row_idx * k + i];
            let wh_i = h_i * inv_sd;
            if !wh_i.is_finite() {
                return Err(ReconError::NumericalFailure {
                    detail: format!("weighted design overflow at obs {row_idx}, param {i}"),
                });
            }
            weighted_design[row_idx * k + i] = wh_i;
            post_rhs[i] += inv_v * h_i * observed[row_idx];
            if !post_rhs[i].is_finite() {
                return Err(ReconError::NumericalFailure {
                    detail: format!("posterior RHS overflow at obs {row_idx}, param {i}"),
                });
            }
            for j in 0..k {
                let h_j = obs_design[row_idx * k + j];
                post_prec[i * k + j] += inv_v * h_i * h_j;
                if !post_prec[i * k + j].is_finite() {
                    return Err(ReconError::NumericalFailure {
                        detail: format!(
                            "posterior precision overflow at obs {row_idx}, entry [{i},{j}]"
                        ),
                    });
                }
            }
        }
    }

    let mu_post = solve_equilibrated_spd(&post_prec, &post_rhs, k)?;
    let post_cov = invert_spd(&post_prec, k)?;

    build_identifiability_report(
        request.parameter_names.clone(),
        &prior_cov,
        post_prec,
        mu_post,
        post_cov,
        weighted_design,
        n_obs,
        conf_level,
    )
}

/// Runs full `BD-153` identifiability analysis directly on the node biases of a fitted
/// [`HierarchicalBiasResult`] (`BD-152` -> `BD-153` bridge).
pub fn analyze_hierarchical_identifiability(
    hier: &HierarchicalBiasResult,
) -> Result<IdentifiabilityReport, ReconError> {
    let k = hier.node_ids.len();
    let n_obs = hier.observation_sds.len();
    if k == 0
        || k > 64
        || hier.node_posteriors.len() != k
        || hier.node_prior_covariance.len() != k * k
        || hier.node_posterior_covariance.len() != k * k
        || hier.observation_design.len() != n_obs * k
    {
        return Err(ReconError::NumericalFailure {
            detail: "hierarchical bias result has inconsistent node identifiability dimensions"
                .to_string(),
        });
    }
    let conf_level = hier.confidence_level.value();
    if !(conf_level.is_finite() && conf_level > 0.0 && conf_level < 1.0) {
        return Err(ReconError::invalid(
            "identifiability.confidence_level",
            format!("must lie in (0, 1), got {conf_level}"),
        ));
    }
    if hier
        .observation_design
        .iter()
        .any(|v| !v.value().is_finite())
        || hier
            .node_posteriors
            .iter()
            .any(|p| !p.posterior_mean.value().is_finite())
    {
        return Err(ReconError::NumericalFailure {
            detail: "hierarchical bias result contains non-finite design or posterior means"
                .to_string(),
        });
    }
    let node_prior_cov: Vec<f64> = hier
        .node_prior_covariance
        .iter()
        .map(|v| v.value())
        .collect();
    let node_post_cov: Vec<f64> = hier
        .node_posterior_covariance
        .iter()
        .map(|v| v.value())
        .collect();
    validate_symmetric_matrix(&node_prior_cov, k, "identifiability.node_prior_covariance")?;
    validate_symmetric_matrix(
        &node_post_cov,
        k,
        "identifiability.node_posterior_covariance",
    )?;
    let mu_post: Vec<f64> = hier
        .node_posteriors
        .iter()
        .map(|p| p.posterior_mean.value())
        .collect();
    let node_post_prec = invert_spd(&node_post_cov, k)?;
    let mut weighted_design = vec![0.0_f64; n_obs * k];
    for r in 0..n_obs {
        let obs_sd = hier.observation_sds[r].value();
        if !(obs_sd.is_finite() && obs_sd > 0.0) {
            return Err(ReconError::invalid(
                "identifiability.observation_sds",
                format!("observation sd [{r}] must be finite and > 0"),
            ));
        }
        let (inv_sd, _) =
            checked_inv_sd_and_var(obs_sd, &format!("identifiability.observation_sds[{r}]"))?;
        for c in 0..k {
            let w = hier.observation_design[r * k + c].value() * inv_sd;
            if !w.is_finite() {
                return Err(ReconError::NumericalFailure {
                    detail: format!("weighted design overflow at obs {r}, col {c}"),
                });
            }
            weighted_design[r * k + c] = w;
        }
    }

    build_identifiability_report(
        hier.node_ids.clone(),
        &node_prior_cov,
        node_post_prec,
        mu_post,
        node_post_cov,
        weighted_design,
        n_obs,
        conf_level,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_identifiability_report(
    parameter_names: Vec<String>,
    prior_covariance: &[f64],
    post_prec: Vec<f64>,
    mu_post: Vec<f64>,
    post_cov: Vec<f64>,
    weighted_design: Vec<f64>,
    n_obs: usize,
    confidence_level: f64,
) -> Result<IdentifiabilityReport, ReconError> {
    let k = parameter_names.len();
    let subspaces = decompose_operator_subspaces(&weighted_design, n_obs, k);
    let z_crit = det::norm_ppf(0.5 + 0.5 * confidence_level);

    let null_weights = nullspace_weights(&subspaces, k);
    let mut confounded_pairs = Vec::new();
    let max_pair_corr = partner_correlations(&post_cov, k, |i, j, corr| {
        confounded_pairs.push(ConfoundedBiasPair {
            first: parameter_names[i].clone(),
            second: parameter_names[j].clone(),
            correlation: Qty::new(corr),
            rank_deficient_split: null_weights[i] > NULLSPACE_PROJECTION_TOL
                && null_weights[j] > NULLSPACE_PROJECTION_TOL,
        });
    })?;

    let mut parameters = Vec::with_capacity(k);
    for i in 0..k {
        let var_prior = prior_covariance[i * k + i].max(0.0);
        let var_post = post_cov[i * k + i].max(0.0);
        let sd_post = det::sqrt(var_post);
        let lo = mu_post[i] - z_crit * sd_post;
        let hi = mu_post[i] + z_crit * sd_post;
        let vrf = if var_prior > 0.0 {
            (1.0 - var_post / var_prior).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let identifiable = identifiable(null_weights[i], max_pair_corr[i]);
        parameters.push(ParameterIdentifiability {
            name: parameter_names[i].clone(),
            posterior_mean: Qty::new(mu_post[i]),
            posterior_sd: Qty::new(sd_post),
            ci_lower: Qty::new(lo),
            ci_upper: Qty::new(hi),
            variance_reduction_fraction: Qty::new(vrf),
            nullspace_weight: Qty::new(null_weights[i]),
            max_abs_pair_correlation: Qty::new(max_pair_corr[i]),
            identifiable,
        });
    }

    let mut identifiable_contrasts = Vec::with_capacity(subspaces.row_basis.len());
    for c in subspaces.row_basis {
        let mean: f64 = c.iter().zip(&mu_post).map(|(&ci, &mi)| ci * mi).sum();
        let mut var = 0.0_f64;
        for i in 0..k {
            for j in 0..k {
                var += c[i] * post_cov[i * k + j] * c[j];
            }
        }
        let formula = format_contrast_formula(&parameter_names, &c);
        identifiable_contrasts.push(DeterminedContrastBasis {
            weights: c.into_iter().map(Qty::new).collect(),
            formula,
            posterior_mean: Qty::new(mean),
            posterior_sd: Qty::new(det::sqrt(var.max(0.0))),
        });
    }

    let is_fully_identifiable = subspaces.rank == k && confounded_pairs.is_empty();

    let mut enc = Encoder::new_frame(*b"IDN1", 1);
    enc.put_u32(k as u32);
    enc.put_u32(subspaces.rank as u32);
    for p in &parameters {
        enc.put_str(&p.name);
        enc.put_u64(canonical_bits(p.posterior_mean.value()));
        enc.put_u64(canonical_bits(p.posterior_sd.value()));
        enc.put_u8(u8::from(p.identifiable));
    }
    enc.put_u32(confounded_pairs.len() as u32);
    for pair in &confounded_pairs {
        enc.put_str(&pair.first);
        enc.put_str(&pair.second);
        enc.put_u64(canonical_bits(pair.correlation.value()));
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(IdentifiabilityReport {
        parameter_names,
        parameter_count: k,
        observation_rank: subspaces.rank,
        nullspace_dimension: k - subspaces.rank,
        parameters,
        confounded_pairs,
        identifiable_contrasts,
        nullspace_directions: subspaces
            .null_basis
            .into_iter()
            .map(|row| row.into_iter().map(Qty::new).collect())
            .collect(),
        posterior_precision: post_prec.into_iter().map(Qty::new).collect(),
        posterior_covariance: post_cov.into_iter().map(Qty::new).collect(),
        weighted_design: weighted_design.into_iter().map(Qty::new).collect(),
        is_fully_identifiable,
        digest_hex,
    })
}

/// Guard `G-TOUCH-2` (`BD-153`, plan §20.6): refuses full bias attribution with `FMINE-REF-104`
/// when the observation operator is rank-deficient or any bias pair has `|posterior_corr| > 0.80`,
/// naming the determined contrasts that *are* identifiable.
pub fn require_full_identifiability(report: &IdentifiabilityReport) -> Result<(), ReconError> {
    if report.is_fully_identifiable {
        return Ok(());
    }
    if let Some(pair) = report.confounded_pairs.first() {
        let contrast_summary = report
            .pair_contrast(pair)
            .map_or_else(String::new, |c| format!("; determined contrast '{c}'"));
        return Err(ReconError::NonIdentifiable {
            detail: format!(
                "rank={}/{}, pair ('{}', '{}') has posterior corr={:.3} (|corr| > {:.2}); individual attribution refused{contrast_summary}",
                report.observation_rank,
                report.parameter_count,
                pair.first,
                pair.second,
                pair.correlation.value(),
                IDENTIFIABILITY_CORRELATION_LIMIT
            ),
        });
    }
    let contrast_summary = report
        .identifiable_contrasts
        .first()
        .map_or_else(String::new, |c| {
            format!(
                "; determined contrast '{}' = {:.5} ± {:.5}",
                c.formula,
                c.posterior_mean.value(),
                c.posterior_sd.value()
            )
        });
    Err(ReconError::NonIdentifiable {
        detail: format!(
            "observation operator rank {} < {} bias parameters (nullspace dim {}); individual attribution refused{contrast_summary}",
            report.observation_rank, report.parameter_count, report.nullspace_dimension
        ),
    })
}

/// Guard `G-TOUCH-2` for a single named parameter: returns `Ok(&ParameterIdentifiability)` iff that
/// parameter is individually identifiable, else refuses with `FMINE-REF-104`.
pub fn require_parameter_identifiable<'a>(
    report: &'a IdentifiabilityReport,
    parameter_name: &str,
) -> Result<&'a ParameterIdentifiability, ReconError> {
    let Some(param) = report.parameters.iter().find(|p| p.name == parameter_name) else {
        return Err(ReconError::invalid(
            "identifiability.parameter_name",
            format!("unknown bias parameter '{parameter_name}'"),
        ));
    };
    if !param.identifiable {
        return Err(ReconError::NonIdentifiable {
            detail: format!(
                "parameter '{}' is not separately identifiable (nullspace_weight={:.3e}, limit={:.1e}, max_abs_corr={:.5}, limit={:.2})",
                param.name,
                param.nullspace_weight.value(),
                NULLSPACE_PROJECTION_TOL,
                param.max_abs_pair_correlation.value(),
                IDENTIFIABILITY_CORRELATION_LIMIT
            ),
        });
    }
    Ok(param)
}

/// Evaluates and ranks candidate separating measurements by exact posterior-variance reduction,
/// identifiability resolution (`rank == k` and `max |corr| <= 0.80`), and Gaussian linear-loss
/// Expected Value of Sample Information (`BD-153`, plan §20.6).
pub fn evaluate_measurement_voi(
    request: &MeasurementVoiRequest<'_>,
) -> Result<Vec<MeasurementVoiScore>, ReconError> {
    let k = request.baseline.parameter_count;
    if k == 0
        || k > 64
        || request.baseline.parameter_names.len() != k
        || request.baseline.posterior_precision.len() != k * k
        || request.baseline.posterior_covariance.len() != k * k
        || !request.baseline.weighted_design.len().is_multiple_of(k)
    {
        return Err(ReconError::NumericalFailure {
            detail: "VOI baseline identifiability report has inconsistent dimensions".to_string(),
        });
    }
    let unit_error_value_usd = request.unit_error_value_usd.value();
    if !(unit_error_value_usd.is_finite() && unit_error_value_usd >= 0.0) {
        return Err(ReconError::invalid(
            "voi.unit_error_value_usd",
            "unit_error_value_usd must be finite and >= 0",
        ));
    }
    if request.candidates.is_empty() {
        return Err(ReconError::invalid(
            "voi.candidates",
            "at least one candidate measurement is required",
        ));
    }
    let targets: Vec<usize> = if request.target_indices.is_empty() {
        (0..k).collect()
    } else {
        let mut seen_targets = BTreeSet::new();
        for &idx in &request.target_indices {
            if idx >= k {
                return Err(ReconError::invalid(
                    "voi.target_indices",
                    format!("target index {idx} >= parameter count {k}"),
                ));
            }
            if !seen_targets.insert(idx) {
                return Err(ReconError::invalid(
                    "voi.target_indices",
                    format!("duplicate target index {idx}"),
                ));
            }
        }
        request.target_indices.clone()
    };

    let base_post_cov: Vec<f64> = request
        .baseline
        .posterior_covariance
        .iter()
        .map(|v| v.value())
        .collect();
    let base_post_prec: Vec<f64> = request
        .baseline
        .posterior_precision
        .iter()
        .map(|v| v.value())
        .collect();
    let base_weighted_design: Vec<f64> = request
        .baseline
        .weighted_design
        .iter()
        .map(|v| v.value())
        .collect();
    let base_corr_max = partner_correlations(&base_post_cov, k, |_, _, _| {})?
        .into_iter()
        .fold(0.0_f64, f64::max);
    let base_n_obs = base_weighted_design.len() / k;
    let mut seen_ids = BTreeSet::new();
    let mut scores = Vec::with_capacity(request.candidates.len());

    for cand in &request.candidates {
        if cand.id.trim().is_empty() || !seen_ids.insert(cand.id.as_str()) {
            return Err(ReconError::invalid(
                "voi.candidates",
                format!("empty or duplicate candidate id '{}'", cand.id),
            ));
        }
        let design_row: Vec<f64> = cand.design_row.iter().map(|v| v.value()).collect();
        if design_row.len() != k
            || design_row.iter().any(|v| !v.is_finite())
            || design_row.iter().all(|&v| v == 0.0)
        {
            return Err(ReconError::invalid(
                "voi.candidates",
                format!(
                    "candidate '{}' must have finite non-zero design_row of len {k}",
                    cand.id
                ),
            ));
        }
        let cand_obs_sd = cand.obs_sd.value();
        let cand_cost_usd = cand.cost_usd.value();
        if !(cand_obs_sd.is_finite()
            && cand_obs_sd > 0.0
            && cand_cost_usd.is_finite()
            && cand_cost_usd >= 0.0)
        {
            return Err(ReconError::invalid(
                "voi.candidates",
                format!(
                    "candidate '{}' requires finite obs_sd > 0 and cost_usd >= 0",
                    cand.id
                ),
            ));
        }

        // Augmented precision: Lambda_new = Lambda_base + (1 / obs_sd^2) * h * h^T.
        let mut aug_prec = base_post_prec.clone();
        let (inv_sd, inv_v) =
            checked_inv_sd_and_var(cand_obs_sd, &format!("voi.candidate '{}'", cand.id))?;
        for i in 0..k {
            for j in 0..k {
                aug_prec[i * k + j] += inv_v * design_row[i] * design_row[j];
                if !aug_prec[i * k + j].is_finite() {
                    return Err(ReconError::NumericalFailure {
                        detail: format!(
                            "candidate '{}' augmented precision overflow at [{i},{j}]",
                            cand.id
                        ),
                    });
                }
            }
        }
        let aug_cov = invert_spd(&aug_prec, k)?;

        // Augmented weighted design for post-measurement rank check.
        let mut aug_design = Vec::with_capacity((base_n_obs + 1) * k);
        aug_design.extend_from_slice(&base_weighted_design);
        for &h_j in &design_row {
            let w = h_j * inv_sd;
            if !w.is_finite() {
                return Err(ReconError::NumericalFailure {
                    detail: format!("candidate '{}' weighted design row overflow", cand.id),
                });
            }
            aug_design.push(w);
        }
        let post = decompose_operator_subspaces(&aug_design, base_n_obs + 1, k);
        let post_rank = post.rank;
        let null_weights = nullspace_weights(&post, k);
        let maxima = partner_correlations(&aug_cov, k, |_, _, _| {})?;
        let identifiable_after = request
            .baseline
            .parameter_names
            .iter()
            .enumerate()
            .filter(|(i, _)| identifiable(null_weights[*i], maxima[*i]))
            .map(|(_, name)| name.clone())
            .collect();
        let post_corr_max = maxima.into_iter().fold(0.0_f64, f64::max);
        let resolves = post_rank == k && post_corr_max <= IDENTIFIABILITY_CORRELATION_LIMIT;

        let mut vrf_sum = 0.0_f64;
        let mut variance_reduction_by_target = Vec::with_capacity(targets.len());
        let mut expected_value_usd = 0.0_f64;
        for &t in &targets {
            // partner_correlations has already checked both diagonals are positive.
            let var_before = base_post_cov[t * k + t];
            let var_after = aug_cov[t * k + t];
            let sd_before = det::sqrt(var_before);
            let sd_after = det::sqrt(var_after);
            let reduction = (1.0 - var_after / var_before).clamp(0.0, 1.0);
            vrf_sum += reduction;
            variance_reduction_by_target.push((
                request.baseline.parameter_names[t].clone(),
                Qty::new(reduction),
            ));
            let sd_reduction = (sd_before - sd_after).max(0.0);
            expected_value_usd += SQRT_TWO_OVER_PI * unit_error_value_usd * sd_reduction;
        }
        let mean_vrf = vrf_sum / (targets.len() as f64);
        let net_voi_usd = expected_value_usd - cand_cost_usd;
        if !net_voi_usd.is_finite() {
            return Err(ReconError::NumericalFailure {
                detail: format!("candidate '{}' non-finite measurement value", cand.id),
            });
        }

        scores.push(MeasurementVoiScore {
            id: cand.id.clone(),
            kind: cand.kind,
            description: cand.description.clone(),
            post_rank,
            max_abs_corr_before: Qty::new(base_corr_max),
            max_abs_corr_after: Qty::new(post_corr_max),
            resolves_identifiability: resolves,
            identifiable_after,
            mean_variance_reduction_fraction: Qty::new(mean_vrf),
            variance_reduction_by_target,
            expected_value_usd: Qty::new(expected_value_usd),
            cost_usd: cand.cost_usd,
            net_voi_usd: Qty::new(net_voi_usd),
        });
    }

    scores.sort_by(|a, b| {
        b.resolves_identifiability
            .cmp(&a.resolves_identifiability)
            .then_with(|| b.net_voi_usd.value().total_cmp(&a.net_voi_usd.value()))
            .then_with(|| a.id.cmp(&b.id))
    });

    Ok(scores)
}
