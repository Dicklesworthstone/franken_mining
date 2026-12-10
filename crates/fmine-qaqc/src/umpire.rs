//! Umpire inter-laboratory Reduced Major Axis (RMA) & hierarchical mixed-effects bias estimator
//! (`NB-23.6`, plan §12.3–§12.4, `INV-002`, `INV-006`, `G-CENS`, `PO-CORE-3`).
//! Determinism: BitwisePortable (IEEE-754 arithmetic, Neumaier compensated sums, `fmine_core::det::sqrt`,
//! and ordered `BTreeMap`/`BTreeSet` aggregations; zero I/O, zero ambient clocks, `0/0` bare `f64`).
//!
//! - **Reduced Major Axis (RMA / geometric mean regression):** accounts for measurement error in
//!   BOTH primary and umpire laboratories, recovering the structural slope `β_RMA = sign(S_xy)·(s_y/s_x)`
//!   and intercept `α_RMA = ȳ − β_RMA·x̄` without the attenuation bias suffered by OLS
//!   (`β_OLS = r·(s_y/s_x)`). Emits both RMA and OLS beside each other so attenuation is explicit.
//! - **Hierarchical lab-batch mixed-effects bias:** groups paired differences `d_{b,j} = y_{b,j} − x_{b,j}`
//!   by `batch_id`, estimates between-batch heterogeneity `τ²` via DerSimonian–Laird, computes the
//!   inverse-variance random-effects pooled bias `μ_RE` with Student-t confidence and prediction
//!   intervals, and computes empirical-Bayes shrunken batch posteriors.
//! - **Epistemic honesty (`INV-002`, `INV-006`):** outputs default to
//!   `EvidenceClass::ModelledUncalibrated` with `calibrated = false` until externally scored against
//!   out-of-sample truth, and permanently hold `reserve_disclosure_claim = false`,
//!   `execution_authorized = false`, `geotechnical_signoff = false`, and
//!   `regulatory_compliance_claim = false`.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::det;
use fmine_drill::records::{AssayMethod, AssayValue, SampleType};
use fmine_evidence::EvidenceClass;
use fmine_units::Qty;

use crate::error::QaqcError;
use crate::stats::{t_critical_two_sided, t_two_sided_p};
use crate::{
    Correlation, Grams, MassFraction, MassFractionSquared, Percent, Probability, Ratio, RmaSlope,
    TestStatistic,
};

/// Minimum uncensored matched pairs required for RMA regression with finite SE (`df = n - 2 >= 1`).
pub const UMPIRE_RMA_MIN_PAIRS: usize = 3;

/// One matched primary-vs-umpire laboratory assay pair with batch and support metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct UmpirePair {
    /// Sample id shared by primary and umpire splits (must be unique within one evaluation).
    pub sample_id: String,
    /// Analytical batch identifier used for hierarchical batch random-effects grouping.
    pub batch_id: String,
    /// Primary laboratory identifier.
    pub primary_lab: String,
    /// Umpire laboratory identifier.
    pub umpire_lab: String,
    /// Analyte name (must be identical across all pairs per `PO-CORE-3`).
    pub analyte: String,
    /// Primary assay method.
    pub primary_method: AssayMethod,
    /// Umpire assay method.
    pub umpire_method: AssayMethod,
    /// Primary laboratory assay value.
    pub primary: AssayValue,
    /// Umpire laboratory assay value.
    pub umpire: AssayValue,
    /// Declared primary sample type, if available (for `FMINE-REF-102` support parity).
    pub primary_sample_type: Option<SampleType>,
    /// Declared umpire sample type, if available.
    pub umpire_sample_type: Option<SampleType>,
    /// Declared primary split mass in grams, if weighed.
    pub primary_mass_g: Option<Qty<Grams>>,
    /// Declared umpire split mass in grams, if weighed.
    pub umpire_mass_g: Option<Qty<Grams>>,
    /// Declared grade band (must match across all pairs in one evaluation; `FMINE-REF-102`).
    pub grade_band: String,
}

/// Policy governing umpire inter-laboratory RMA and hierarchical bias evaluation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UmpirePolicy {
    /// Central confidence level in `(0, 1)` for Student-t confidence intervals (default `0.95`).
    pub confidence_level: Qty<Probability>,
    /// Maximum tolerated relative mass discrepancy `|m_ump - m_prim| / m_prim` (default `0.25`).
    pub max_relative_mass_diff: Qty<Ratio>,
    /// When `false` (default), mixed `primary_method != umpire_method` refuses with `FMINE-REF-105`.
    pub allow_different_methods: bool,
}

impl Default for UmpirePolicy {
    fn default() -> Self {
        Self {
            confidence_level: Qty::new(0.95),
            max_relative_mass_diff: Qty::new(0.25),
            allow_different_methods: false,
        }
    }
}

/// Exact Reduced Major Axis (RMA) fit alongside OLS comparison to expose attenuation bias.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RmaRegression {
    /// Number of uncensored pairs fitted (`>= 3`).
    pub n_pairs: usize,
    /// Mean primary assay mass fraction.
    pub primary_mean: Qty<MassFraction>,
    /// Mean umpire assay mass fraction.
    pub umpire_mean: Qty<MassFraction>,
    /// Sample standard deviation of primary assays (`n - 1` denominator).
    pub primary_sd: Qty<MassFraction>,
    /// Sample standard deviation of umpire assays (`n - 1` denominator).
    pub umpire_sd: Qty<MassFraction>,
    /// Pearson correlation `r ∈ [-1, 1]`.
    pub pearson_r: Qty<Correlation>,
    /// RMA structural slope `β_RMA = sign(S_xy) · (s_y / s_x)`.
    pub rma_slope: Qty<RmaSlope>,
    /// Asymptotic standard error `SE(β_RMA) = |β_RMA| · √((1 − r²) / (n − 2))`.
    pub rma_slope_se: Qty<RmaSlope>,
    /// Lower bound of two-sided Student-t CI (`df = n − 2`) for `β_RMA`.
    pub rma_slope_ci_low: Qty<RmaSlope>,
    /// Upper bound of two-sided Student-t CI (`df = n − 2`) for `β_RMA`.
    pub rma_slope_ci_high: Qty<RmaSlope>,
    /// `true` when `1.0` falls strictly outside `[rma_slope_ci_low, rma_slope_ci_high]`.
    pub rma_slope_excludes_unity: bool,
    /// RMA structural intercept `α_RMA = ȳ − β_RMA · x̄`.
    pub rma_intercept: Qty<MassFraction>,
    /// Asymptotic standard error of `α_RMA`.
    pub rma_intercept_se: Qty<MassFraction>,
    /// Lower bound of two-sided Student-t CI (`df = n − 2`) for `α_RMA`.
    pub rma_intercept_ci_low: Qty<MassFraction>,
    /// Upper bound of two-sided Student-t CI (`df = n − 2`) for `α_RMA`.
    pub rma_intercept_ci_high: Qty<MassFraction>,
    /// `true` when `0.0` falls strictly outside `[rma_intercept_ci_low, rma_intercept_ci_high]`.
    pub rma_intercept_excludes_zero: bool,
    /// Comparison OLS slope `β_OLS = S_xy / S_xx` (attenuated by factor `|r|` under EIV).
    pub ols_slope: Qty<RmaSlope>,
    /// Comparison OLS intercept `α_OLS = ȳ − β_OLS · x̄`.
    pub ols_intercept: Qty<MassFraction>,
    /// Attenuation factor `|β_OLS / β_RMA| = |r| ∈ (0, 1]`.
    pub attenuation_ratio: Qty<Ratio>,
}

/// Empirical-Bayes posterior bias estimate for one analytical laboratory batch.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchBiasEstimate {
    /// Batch identifier.
    pub batch_id: String,
    /// Number of uncensored matched pairs in this batch.
    pub n_pairs: usize,
    /// Raw batch mean difference `mean(umpire − primary)`.
    pub raw_mean_diff: Qty<MassFraction>,
    /// Within-batch standard error of the mean difference `√v_b`.
    pub within_se: Qty<MassFraction>,
    /// Empirical-Bayes shrinkage weight `λ_b = τ² / (τ² + v_b) ∈ [0, 1]`.
    pub shrinkage_weight: Qty<Ratio>,
    /// Shrunken batch bias posterior mean `λ_b · d̄_b + (1 − λ_b) · μ_RE`.
    pub posterior_mean_diff: Qty<MassFraction>,
    /// Unconditional empirical-Bayes posterior SD `√(λ_b · v_b + (1 − λ_b)² / W*)`.
    pub posterior_sd: Qty<MassFraction>,
}

/// DerSimonian–Laird hierarchical random-effects model for inter-laboratory batch bias (`umpire − primary`).
#[derive(Clone, Debug, PartialEq)]
pub struct HierarchicalBatchBias {
    /// Number of distinct analytical batches with valid pairs.
    pub batch_count: usize,
    /// Fixed-effect inverse-variance pooled bias `μ_FE`.
    pub pooled_bias_fe: Qty<MassFraction>,
    /// Random-effects inverse-variance pooled bias `μ_RE`.
    pub pooled_bias_re: Qty<MassFraction>,
    /// Standard error of `μ_RE`.
    pub pooled_se_re: Qty<MassFraction>,
    /// Cochran's heterogeneity statistic `Q` across batches (`0` when `batch_count == 1`).
    pub cochran_q: Qty<TestStatistic>,
    /// DerSimonian–Laird between-batch random-effects variance `τ² >= 0`.
    pub between_batch_tau_sq: Qty<MassFractionSquared>,
    /// Between-batch random-effects standard deviation `τ = √τ²`.
    pub between_batch_tau: Qty<MassFraction>,
    /// Higgins–Thompson heterogeneity share `I²` in `[0, 100]` percent.
    pub heterogeneity_i_squared_pct: Qty<Percent>,
    /// Lower bound of two-sided Student-t CI for pooled bias `μ_RE`.
    pub bias_ci_low: Qty<MassFraction>,
    /// Upper bound of two-sided Student-t CI for pooled bias `μ_RE`.
    pub bias_ci_high: Qty<MassFraction>,
    /// `true` when `0.0` falls strictly outside `[bias_ci_low, bias_ci_high]`.
    pub bias_excludes_zero: bool,
    /// Lower bound of new-batch prediction interval `μ_RE − t · √(SE² + τ²)`.
    pub prediction_ci_low: Qty<MassFraction>,
    /// Upper bound of new-batch prediction interval `μ_RE + t · √(SE² + τ²)`.
    pub prediction_ci_high: Qty<MassFraction>,
    /// Student-t statistic `μ_RE / SE(μ_RE)`.
    pub t_statistic: Qty<TestStatistic>,
    /// Two-sided Student-t p-value against `H₀: μ_RE = 0`.
    pub p_two_sided: Qty<Probability>,
    /// Per-batch empirical-Bayes posterior summaries in canonical `batch_id` order.
    pub batches: Vec<BatchBiasEstimate>,
    /// `true` when any batch with `n_b == 1` or zero within-batch dispersion borrowed the pooled
    /// within-batch variance floor rather than receiving infinite inverse-variance weight.
    pub within_variance_pooled: bool,
}

/// Complete umpire inter-laboratory RMA and hierarchical batch bias report (`NB-23.6`).
#[derive(Clone, Debug, PartialEq)]
pub struct UmpireBiasReport {
    /// Primary laboratory identifier.
    pub primary_lab: String,
    /// Umpire laboratory identifier.
    pub umpire_lab: String,
    /// Analyte name.
    pub analyte: String,
    /// Grade band.
    pub grade_band: String,
    /// Total matched pairs supplied by the caller (denominator never shrinks silently).
    pub input_pairs: usize,
    /// Uncensored pairs entering RMA and hierarchical bias estimation.
    pub valid_pairs: usize,
    /// Pairs excluded because either side was censored (`G-CENS`, never DL/2 substituted).
    pub excluded_censored: usize,
    /// Central confidence level used for all reported intervals.
    pub confidence_level: Qty<Probability>,
    /// Evidence class: always `EvidenceClass::ModelledUncalibrated` until scored out-of-sample.
    pub evidence_class: EvidenceClass,
    /// Calibration flag: strictly `false` until scored out-of-sample against frozen truth (`INV-006`).
    pub calibrated: bool,
    /// Exact Reduced Major Axis regression and OLS attenuation comparison.
    pub rma: RmaRegression,
    /// Hierarchical batch mixed-effects bias posterior.
    pub hierarchical: HierarchicalBatchBias,
}

impl UmpireBiasReport {
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

fn neumaier_sum(values: &[f64]) -> f64 {
    let mut sum = 0.0_f64;
    let mut comp = 0.0_f64;
    for &x in values {
        let t = sum + x;
        if sum.abs() >= x.abs() {
            comp += (sum - t) + x;
        } else {
            comp += (x - t) + sum;
        }
        sum = t;
    }
    sum + comp
}

fn validate_assay_value(field: &str, v: AssayValue) -> Result<Option<f64>, QaqcError> {
    match v {
        AssayValue::Measured { mass_fraction } => {
            let x = mass_fraction.value();
            if !x.is_finite() || !(0.0..=1.0).contains(&x) {
                return Err(QaqcError::invalid(
                    field,
                    format!("measured mass fraction {x} outside [0, 1]"),
                ));
            }
            Ok(Some(x))
        }
        AssayValue::BelowDetection { limit } | AssayValue::AboveUpper { limit } => {
            let l = limit.value();
            if !l.is_finite() || !(0.0..=1.0).contains(&l) || l <= 0.0 {
                return Err(QaqcError::invalid(
                    field,
                    format!("censoring limit {l} outside (0, 1]"),
                ));
            }
            Ok(None)
        }
    }
}

fn validate_policy(policy: UmpirePolicy) -> Result<(), QaqcError> {
    let conf = policy.confidence_level.value();
    if !conf.is_finite() || conf <= 0.0 || conf >= 1.0 {
        return Err(QaqcError::invalid(
            "policy.confidence_level",
            format!("confidence level {conf} must lie in (0, 1)"),
        ));
    }
    let mdiff = policy.max_relative_mass_diff.value();
    if !mdiff.is_finite() || mdiff < 0.0 {
        return Err(QaqcError::invalid(
            "policy.max_relative_mass_diff",
            format!("max_relative_mass_diff {mdiff} must be finite and >= 0"),
        ));
    }
    Ok(())
}

/// Evaluates umpire inter-laboratory bias via exact Reduced Major Axis (RMA) regression and a
/// DerSimonian–Laird hierarchical batch random-effects model (`NB-23.6`).
///
/// # Errors
/// - [`QaqcError::InvalidParameter`] (`FMINE-REF-109`): invalid policy, empty ids, duplicate
///   `sample_id`, or out-of-domain assay/mass values.
/// - [`QaqcError::MethodOrAnalyteMismatch`] (`FMINE-REF-105`): mixed analytes, laboratories, or
///   (unless `policy.allow_different_methods` is set) mixed assay methods (`PO-CORE-3`).
/// - [`QaqcError::DuplicateSupportMismatch`] (`FMINE-REF-102`): mismatched `grade_band`,
///   mismatched `SampleType`, or relative mass discrepancy exceeding `policy.max_relative_mass_diff`.
/// - [`QaqcError::InsufficientData`] (`FMINE-REF-201`): fewer than 3 uncensored valid pairs.
/// - [`QaqcError::NumericalFailure`] (`FMINE-REF-207`): zero variance on either lab or zero
///   correlation making RMA slope sign/uncertainty undefined.
pub fn evaluate_umpire_bias(
    pairs: &[UmpirePair],
    policy: UmpirePolicy,
) -> Result<UmpireBiasReport, QaqcError> {
    validate_policy(policy)?;
    let Some(first) = pairs.first() else {
        return Err(QaqcError::InsufficientData {
            context: "umpire_rma".to_string(),
            required: UMPIRE_RMA_MIN_PAIRS,
            actual: 0,
        });
    };
    if first.primary_lab.trim().is_empty()
        || first.umpire_lab.trim().is_empty()
        || first.analyte.trim().is_empty()
        || first.grade_band.trim().is_empty()
    {
        return Err(QaqcError::invalid(
            "umpire_pair",
            "primary_lab, umpire_lab, analyte, and grade_band must be non-empty",
        ));
    }

    let primary_lab = first.primary_lab.clone();
    let umpire_lab = first.umpire_lab.clone();
    let analyte = first.analyte.clone();
    let grade_band = first.grade_band.clone();
    let expected_method = first.primary_method;

    let mut seen_samples: BTreeSet<&str> = BTreeSet::new();
    let mut xs: Vec<f64> = Vec::with_capacity(pairs.len());
    let mut ys: Vec<f64> = Vec::with_capacity(pairs.len());
    let mut by_batch: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut excluded_censored = 0_usize;

    for pair in pairs {
        if pair.sample_id.trim().is_empty() || pair.batch_id.trim().is_empty() {
            return Err(QaqcError::invalid(
                "umpire_pair",
                "sample_id and batch_id must be non-empty",
            ));
        }
        if !seen_samples.insert(pair.sample_id.as_str()) {
            return Err(QaqcError::invalid(
                "umpire_pair.sample_id",
                format!("duplicate sample_id '{}'", pair.sample_id),
            ));
        }
        if pair.analyte != analyte {
            return Err(QaqcError::MethodOrAnalyteMismatch {
                expected: analyte,
                actual: pair.analyte.clone(),
            });
        }
        if pair.primary_lab != primary_lab {
            return Err(QaqcError::MethodOrAnalyteMismatch {
                expected: format!("primary_lab={primary_lab}"),
                actual: format!("primary_lab={}", pair.primary_lab),
            });
        }
        if pair.umpire_lab != umpire_lab {
            return Err(QaqcError::MethodOrAnalyteMismatch {
                expected: format!("umpire_lab={umpire_lab}"),
                actual: format!("umpire_lab={}", pair.umpire_lab),
            });
        }
        if !policy.allow_different_methods
            && (pair.primary_method != expected_method || pair.umpire_method != expected_method)
        {
            return Err(QaqcError::MethodOrAnalyteMismatch {
                expected: expected_method.code().to_string(),
                actual: format!(
                    "{}/{}",
                    pair.primary_method.code(),
                    pair.umpire_method.code()
                ),
            });
        }
        if pair.grade_band != grade_band {
            return Err(QaqcError::DuplicateSupportMismatch {
                original_sample_id: first.sample_id.clone(),
                duplicate_sample_id: pair.sample_id.clone(),
                detail: format!(
                    "grade band '{}' does not match group band '{}'",
                    pair.grade_band, grade_band
                ),
            });
        }
        if let (Some(pt), Some(ut)) = (pair.primary_sample_type, pair.umpire_sample_type)
            && pt != ut
        {
            return Err(QaqcError::DuplicateSupportMismatch {
                original_sample_id: pair.sample_id.clone(),
                duplicate_sample_id: pair.sample_id.clone(),
                detail: format!(
                    "primary sample type '{}' mismatches umpire sample type '{}'",
                    pt.code(),
                    ut.code()
                ),
            });
        }
        if let Some(m) = pair.primary_mass_g.map(Qty::value)
            && (!m.is_finite() || m <= 0.0)
        {
            return Err(QaqcError::invalid(
                "umpire_pair.primary_mass_g",
                format!("primary mass {m} g must be positive and finite"),
            ));
        }
        if let Some(m) = pair.umpire_mass_g.map(Qty::value)
            && (!m.is_finite() || m <= 0.0)
        {
            return Err(QaqcError::invalid(
                "umpire_pair.umpire_mass_g",
                format!("umpire mass {m} g must be positive and finite"),
            ));
        }
        if let (Some(pm), Some(um)) = (pair.primary_mass_g, pair.umpire_mass_g) {
            let rel_diff = (um.value() - pm.value()).abs() / pm.value();
            if rel_diff > policy.max_relative_mass_diff.value() {
                return Err(QaqcError::DuplicateSupportMismatch {
                    original_sample_id: pair.sample_id.clone(),
                    duplicate_sample_id: pair.sample_id.clone(),
                    detail: format!(
                        "relative split mass diff {:.4} exceeds limit {:.4}",
                        rel_diff,
                        policy.max_relative_mass_diff.value()
                    ),
                });
            }
        }

        let px = validate_assay_value("umpire_pair.primary", pair.primary)?;
        let uy = validate_assay_value("umpire_pair.umpire", pair.umpire)?;
        match (px, uy) {
            (Some(x), Some(y)) => {
                xs.push(x);
                ys.push(y);
                by_batch
                    .entry(pair.batch_id.clone())
                    .or_default()
                    .push(y - x);
            }
            _ => {
                // G-CENS: never substitute DL/2; exclude transparently while preserving input_pairs.
                excluded_censored += 1;
            }
        }
    }

    let n = xs.len();
    if n < UMPIRE_RMA_MIN_PAIRS {
        return Err(QaqcError::InsufficientData {
            context: "umpire_rma".to_string(),
            required: UMPIRE_RMA_MIN_PAIRS,
            actual: n,
        });
    }

    let rma = compute_rma(&xs, &ys, policy.confidence_level.value())?;
    let hierarchical = compute_hierarchical_batch_bias(&by_batch, policy.confidence_level.value())?;

    Ok(UmpireBiasReport {
        primary_lab,
        umpire_lab,
        analyte,
        grade_band,
        input_pairs: pairs.len(),
        valid_pairs: n,
        excluded_censored,
        confidence_level: policy.confidence_level,
        evidence_class: EvidenceClass::ModelledUncalibrated,
        calibrated: false,
        rma,
        hierarchical,
    })
}

fn compute_rma(xs: &[f64], ys: &[f64], confidence: f64) -> Result<RmaRegression, QaqcError> {
    let n = xs.len();
    let nf = n as f64;
    let mean_x = neumaier_sum(xs) / nf;
    let mean_y = neumaier_sum(ys) / nf;

    let mut dxx = Vec::with_capacity(n);
    let mut dyy = Vec::with_capacity(n);
    let mut dxy = Vec::with_capacity(n);
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let dx = x - mean_x;
        let dy = y - mean_y;
        dxx.push(dx * dx);
        dyy.push(dy * dy);
        dxy.push(dx * dy);
    }

    let s_xx = neumaier_sum(&dxx);
    let s_yy = neumaier_sum(&dyy);
    let s_xy = neumaier_sum(&dxy);

    if !s_xx.is_finite() || !s_yy.is_finite() || !s_xy.is_finite() || s_xx <= 0.0 || s_yy <= 0.0 {
        return Err(QaqcError::NumericalFailure {
            context: "umpire_rma".to_string(),
            detail: "zero or non-finite dispersion in primary or umpire series".to_string(),
        });
    }

    let denom_r = det::sqrt(s_xx * s_yy);
    if !denom_r.is_finite() || denom_r <= 0.0 {
        return Err(QaqcError::NumericalFailure {
            context: "umpire_rma".to_string(),
            detail: "degenerate covariance norm".to_string(),
        });
    }
    let r = (s_xy / denom_r).clamp(-1.0, 1.0);
    if r.abs() < 1e-12 {
        return Err(QaqcError::NumericalFailure {
            context: "umpire_rma".to_string(),
            detail: "near-zero correlation leaves RMA slope sign unidentified".to_string(),
        });
    }

    let s_x = det::sqrt(s_xx / (nf - 1.0));
    let s_y = det::sqrt(s_yy / (nf - 1.0));
    let sign = if s_xy >= 0.0 { 1.0 } else { -1.0 };

    // Exact Reduced Major Axis (geometric mean regression): β_RMA = sign(S_xy) * (s_y / s_x)
    let rma_slope = sign * (s_y / s_x);
    let rma_intercept = mean_y - rma_slope * mean_x;

    // Comparison Ordinary Least Squares (attenuated toward 0 under errors-in-variables)
    let ols_slope = s_xy / s_xx;
    let ols_intercept = mean_y - ols_slope * mean_x;
    let attenuation_ratio = r.abs();

    // Kermack & Haldane (1950) / Clarke (1980) asymptotic SEs with Student-t (df = n - 2)
    let df_u32 = u32::try_from(n - 2).map_err(|_| QaqcError::NumericalFailure {
        context: "umpire_rma".to_string(),
        detail: "degrees of freedom exceed u32".to_string(),
    })?;
    let df_f = f64::from(df_u32);
    let one_minus_r2 = (1.0 - r * r).max(0.0);
    let rma_slope_se = rma_slope.abs() * det::sqrt(one_minus_r2 / df_f);
    let intercept_var = 2.0 * (s_y * s_y) * (1.0 - r.abs()).max(0.0) / nf
        + (mean_x * mean_x) * (rma_slope_se * rma_slope_se);
    let rma_intercept_se = det::sqrt(intercept_var.max(0.0));

    let t_crit = t_critical_two_sided(confidence, df_u32);
    if !t_crit.is_finite() || !rma_slope_se.is_finite() || !rma_intercept_se.is_finite() {
        return Err(QaqcError::NumericalFailure {
            context: "umpire_rma".to_string(),
            detail: "non-finite RMA standard error or Student-t critical value".to_string(),
        });
    }

    let slope_half = t_crit * rma_slope_se;
    let slope_ci_low = rma_slope - slope_half;
    let slope_ci_high = rma_slope + slope_half;
    let intercept_half = t_crit * rma_intercept_se;
    let intercept_ci_low = rma_intercept - intercept_half;
    let intercept_ci_high = rma_intercept + intercept_half;

    Ok(RmaRegression {
        n_pairs: n,
        primary_mean: Qty::new(mean_x),
        umpire_mean: Qty::new(mean_y),
        primary_sd: Qty::new(s_x),
        umpire_sd: Qty::new(s_y),
        pearson_r: Qty::new(r),
        rma_slope: Qty::new(rma_slope),
        rma_slope_se: Qty::new(rma_slope_se),
        rma_slope_ci_low: Qty::new(slope_ci_low),
        rma_slope_ci_high: Qty::new(slope_ci_high),
        rma_slope_excludes_unity: 1.0 < slope_ci_low || 1.0 > slope_ci_high,
        rma_intercept: Qty::new(rma_intercept),
        rma_intercept_se: Qty::new(rma_intercept_se),
        rma_intercept_ci_low: Qty::new(intercept_ci_low),
        rma_intercept_ci_high: Qty::new(intercept_ci_high),
        rma_intercept_excludes_zero: 0.0 < intercept_ci_low || 0.0 > intercept_ci_high,
        ols_slope: Qty::new(ols_slope),
        ols_intercept: Qty::new(ols_intercept),
        attenuation_ratio: Qty::new(attenuation_ratio),
    })
}

fn compute_hierarchical_batch_bias(
    by_batch: &BTreeMap<String, Vec<f64>>,
    confidence: f64,
) -> Result<HierarchicalBatchBias, QaqcError> {
    // First pass: per-batch means and pooled within-batch sample variance for singleton/zero-var batches.
    let mut batch_stats: Vec<(&str, usize, f64, Option<f64>)> = Vec::with_capacity(by_batch.len());
    let mut all_diffs: Vec<f64> = Vec::new();
    let mut pooled_ss_within = 0.0_f64;
    let mut pooled_df_within = 0_usize;

    for (batch_id, diffs) in by_batch {
        all_diffs.extend_from_slice(diffs);
        let nb = diffs.len();
        let mean_b = neumaier_sum(diffs) / (nb as f64);
        if nb >= 2 {
            let sq: Vec<f64> = diffs.iter().map(|&d| (d - mean_b) * (d - mean_b)).collect();
            let ss = neumaier_sum(&sq);
            pooled_ss_within += ss;
            pooled_df_within += nb - 1;
            let s2 = ss / ((nb - 1) as f64);
            let var_mean = if s2 > 0.0 {
                Some(s2 / (nb as f64))
            } else {
                None
            };
            batch_stats.push((batch_id.as_str(), nb, mean_b, var_mean));
        } else {
            batch_stats.push((batch_id.as_str(), nb, mean_b, None));
        }
    }

    let n_total = all_diffs.len();
    let overall_mean = neumaier_sum(&all_diffs) / (n_total as f64);
    let overall_sq: Vec<f64> = all_diffs
        .iter()
        .map(|&d| (d - overall_mean) * (d - overall_mean))
        .collect();
    let overall_s2 = neumaier_sum(&overall_sq) / ((n_total - 1) as f64);

    let fallback_s2 = if pooled_df_within > 0 && pooled_ss_within > 0.0 {
        pooled_ss_within / (pooled_df_within as f64)
    } else if overall_s2 > 0.0 {
        overall_s2
    } else {
        // Every single pair across every batch had identical difference (zero variance).
        let batches: Vec<BatchBiasEstimate> = batch_stats
            .iter()
            .map(|&(batch_id, nb, mean_b, _)| BatchBiasEstimate {
                batch_id: batch_id.to_string(),
                n_pairs: nb,
                raw_mean_diff: Qty::new(mean_b),
                within_se: Qty::new(0.0),
                shrinkage_weight: Qty::new(0.0),
                posterior_mean_diff: Qty::new(overall_mean),
                posterior_sd: Qty::new(0.0),
            })
            .collect();
        let excludes_zero = overall_mean.abs() > 0.0;
        let t_stat = if excludes_zero {
            if overall_mean > 0.0 {
                f64::INFINITY
            } else {
                f64::NEG_INFINITY
            }
        } else {
            0.0
        };
        let p_val = if excludes_zero { 0.0 } else { 1.0 };
        return Ok(HierarchicalBatchBias {
            batch_count: batches.len(),
            pooled_bias_fe: Qty::new(overall_mean),
            pooled_bias_re: Qty::new(overall_mean),
            pooled_se_re: Qty::new(0.0),
            cochran_q: Qty::new(0.0),
            between_batch_tau_sq: Qty::new(0.0),
            between_batch_tau: Qty::new(0.0),
            heterogeneity_i_squared_pct: Qty::new(0.0),
            bias_ci_low: Qty::new(overall_mean),
            bias_ci_high: Qty::new(overall_mean),
            bias_excludes_zero: excludes_zero,
            prediction_ci_low: Qty::new(overall_mean),
            prediction_ci_high: Qty::new(overall_mean),
            t_statistic: Qty::new(t_stat),
            p_two_sided: Qty::new(p_val),
            batches,
            within_variance_pooled: true,
        });
    };

    let mut within_variance_pooled = false;
    let mut resolved: Vec<(&str, usize, f64, f64)> = Vec::with_capacity(batch_stats.len());
    for &(batch_id, nb, mean_b, var_opt) in &batch_stats {
        let v_b = match var_opt {
            Some(v) => v,
            None => {
                within_variance_pooled = true;
                fallback_s2 / (nb as f64)
            }
        };
        resolved.push((batch_id, nb, mean_b, v_b));
    }

    let k = resolved.len();
    let w_fe: Vec<f64> = resolved.iter().map(|&(_, _, _, v)| 1.0 / v).collect();
    let sum_w = neumaier_sum(&w_fe);
    let w_mean_terms: Vec<f64> = w_fe
        .iter()
        .zip(resolved.iter())
        .map(|(&w, &(_, _, m, _))| w * m)
        .collect();
    let mu_fe = neumaier_sum(&w_mean_terms) / sum_w;

    let (cochran_q, tau_sq, i_sq_pct) = if k >= 2 {
        let q_terms: Vec<f64> = w_fe
            .iter()
            .zip(resolved.iter())
            .map(|(&w, &(_, _, m, _))| w * (m - mu_fe) * (m - mu_fe))
            .collect();
        let q = neumaier_sum(&q_terms).max(0.0);
        let w_sq: Vec<f64> = w_fe.iter().map(|&w| w * w).collect();
        let c = sum_w - neumaier_sum(&w_sq) / sum_w;
        let df_q = (k - 1) as f64;
        let tau2 = if c > 0.0 && q > df_q {
            (q - df_q) / c
        } else {
            0.0
        };
        let i2 = if q > df_q && q > 0.0 {
            100.0 * (q - df_q) / q
        } else {
            0.0
        };
        (q, tau2, i2)
    } else {
        (0.0, 0.0, 0.0)
    };

    let w_re: Vec<f64> = resolved
        .iter()
        .map(|&(_, _, _, v)| 1.0 / (v + tau_sq))
        .collect();
    let sum_w_re = neumaier_sum(&w_re);
    let w_re_mean_terms: Vec<f64> = w_re
        .iter()
        .zip(resolved.iter())
        .map(|(&w, &(_, _, m, _))| w * m)
        .collect();
    let mu_re = neumaier_sum(&w_re_mean_terms) / sum_w_re;
    let se_re = det::sqrt(1.0 / sum_w_re);
    let tau = det::sqrt(tau_sq);

    let df_u32 = if k >= 2 {
        u32::try_from(k - 1).map_err(|_| QaqcError::NumericalFailure {
            context: "umpire_hierarchical".to_string(),
            detail: "batch degrees of freedom exceed u32".to_string(),
        })?
    } else {
        u32::try_from(n_total - 1).map_err(|_| QaqcError::NumericalFailure {
            context: "umpire_hierarchical".to_string(),
            detail: "sample degrees of freedom exceed u32".to_string(),
        })?
    };

    let t_crit = t_critical_two_sided(confidence, df_u32);
    let half_ci = t_crit * se_re;
    let bias_ci_low = mu_re - half_ci;
    let bias_ci_high = mu_re + half_ci;
    let pred_sd = det::sqrt(se_re * se_re + tau_sq);
    let pred_half = t_crit * pred_sd;
    let prediction_ci_low = mu_re - pred_half;
    let prediction_ci_high = mu_re + pred_half;

    let t_stat = mu_re / se_re;
    let p_val = t_two_sided_p(t_stat, df_u32);

    let batches: Vec<BatchBiasEstimate> = resolved
        .iter()
        .map(|&(batch_id, nb, mean_b, v_b)| {
            let lambda = if tau_sq > 0.0 {
                tau_sq / (tau_sq + v_b)
            } else {
                0.0
            };
            let post_mean = lambda * mean_b + (1.0 - lambda) * mu_re;
            // Exact unconditional empirical-Bayes posterior variance:
            // Var(θ_b | y) = λ_b * v_b + (1 - λ_b)² / W*
            let post_var = lambda * v_b + (1.0 - lambda) * (1.0 - lambda) / sum_w_re;
            BatchBiasEstimate {
                batch_id: batch_id.to_string(),
                n_pairs: nb,
                raw_mean_diff: Qty::new(mean_b),
                within_se: Qty::new(det::sqrt(v_b)),
                shrinkage_weight: Qty::new(lambda),
                posterior_mean_diff: Qty::new(post_mean),
                posterior_sd: Qty::new(det::sqrt(post_var.max(0.0))),
            }
        })
        .collect();

    Ok(HierarchicalBatchBias {
        batch_count: k,
        pooled_bias_fe: Qty::new(mu_fe),
        pooled_bias_re: Qty::new(mu_re),
        pooled_se_re: Qty::new(se_re),
        cochran_q: Qty::new(cochran_q),
        between_batch_tau_sq: Qty::new(tau_sq),
        between_batch_tau: Qty::new(tau),
        heterogeneity_i_squared_pct: Qty::new(i_sq_pct),
        bias_ci_low: Qty::new(bias_ci_low),
        bias_ci_high: Qty::new(bias_ci_high),
        bias_excludes_zero: 0.0 < bias_ci_low || 0.0 > bias_ci_high,
        prediction_ci_low: Qty::new(prediction_ci_low),
        prediction_ci_high: Qty::new(prediction_ci_high),
        t_statistic: Qty::new(t_stat),
        p_two_sided: Qty::new(p_val),
        batches,
        within_variance_pooled,
    })
}
