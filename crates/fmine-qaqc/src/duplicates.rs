//! Duplicate precision statistics (`CV_AVR%`, `HARD`, `AMPD`, Thompson–Howarth, `E374` mass
//! match, `FieldDuplicateAbsent`), Gy's fundamental sampling error (general and calibrated form
//! with `K`/`α` provenance and grade-level validity), and nugget split → protocol-vs-infill
//! decision options (`BD-167`, `BD-284`; plan §12.3, E359–E363, E369–E374, E390, FX-1, FX-4).
//! Determinism: BitwisePortable (IEEE-754 arithmetic and `fmine_core::det` primitives only).

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::det;
use fmine_drill::records::{AssayValue, DuplicateStage, SampleType};
use fmine_units::Qty;

use crate::error::QaqcError;
use crate::stats::{pow_pos, sorted_quantile};
use crate::{
    Centimetres, Grams, GyConstant, GyExponent, MassFraction, MineralogicalDensity, Percent, Ratio,
    RelativeVariance,
};

/// Mandatory Thompson–Howarth caveat (plan §12.3, E369–E370).
pub const THOMPSON_HOWARTH_CAVEAT: &str = "assumes normal errors; optimistic";

/// Minimum duplicate pairs required by the Thompson–Howarth estimator (E369).
pub const THOMPSON_HOWARTH_MIN_PAIRS: usize = 50;

/// Default François-Bongarçon (1993) uncalibrated Gy constants (`E363`).
pub const GY_DEFAULT_K: Qty<GyConstant> = Qty::new(470.0);
/// Default François-Bongarçon (1993) uncalibrated Gy exponent (`E363`).
pub const GY_DEFAULT_ALPHA: Qty<GyExponent> = Qty::new(1.5);
/// Gy's default safety line: relative variance `0.01` = 10% relative error (`E360`).
pub const GY_SAFETY_LINE_REL_VAR: Qty<RelativeVariance> = Qty::new(0.01);
/// Minimum increments/cuts before a sampling protocol is flagged (AMG PDF 144, plan §12.3).
pub const GY_MIN_INCREMENTS: usize = 30;

/// One duplicate assay pair (original and split) with optional mass/support metadata (`E374`).
#[derive(Clone, Debug, PartialEq)]
pub struct DuplicatePair {
    /// Original sample id.
    pub original_sample_id: String,
    /// Duplicate sample id.
    pub duplicate_sample_id: String,
    /// Stage at which the duplicate was split.
    pub stage: DuplicateStage,
    /// Original assay value.
    pub original: AssayValue,
    /// Duplicate assay value.
    pub duplicate: AssayValue,
    /// Original sample type (for E374 quarter-core-of-half-core guard).
    pub original_sample_type: Option<SampleType>,
    /// Duplicate sample type.
    pub duplicate_sample_type: Option<SampleType>,
    /// Original sample mass in grams, if weighed.
    pub original_mass_g: Option<Qty<Grams>>,
    /// Duplicate sample mass in grams, if weighed.
    pub duplicate_mass_g: Option<Qty<Grams>>,
    /// Optional grade band label for grouped reporting.
    pub grade_band: Option<String>,
}

/// Policy governing duplicate pair evaluation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DuplicatePolicy {
    /// Maximum tolerated relative mass discrepancy `|m_dup - m_orig| / m_orig` (default `0.25`).
    pub max_relative_mass_diff: Qty<Ratio>,
    /// If `true`, any mass/support mismatch (`E374`) fails the call with
    /// [`QaqcError::DuplicateSupportMismatch`]; if `false`, unfit pairs are excluded and listed.
    pub refuse_on_mass_mismatch: bool,
}

impl Default for DuplicatePolicy {
    fn default() -> Self {
        Self {
            max_relative_mass_diff: Qty::new(0.25),
            refuse_on_mass_mismatch: false,
        }
    }
}

/// Thompson–Howarth precision estimate (`E369`, `E370`).
#[derive(Clone, Debug, PartialEq)]
pub struct ThompsonHowarthEstimate {
    /// Number of eligible pairs supplied (always `>= 50`), including the final incomplete bin.
    pub n_pairs: usize,
    /// Pairs entering full 11-pair regression bins.
    pub fitted_pairs: usize,
    /// Eligible pairs left over after forming full bins; retained in the other precision summaries.
    pub unbinned_pairs: usize,
    /// Number of 11-pair Thompson–Howarth bins formed.
    pub n_bins: usize,
    /// Fitted zero-concentration intercept `s_0` (absolute SD at grade 0).
    pub intercept_s0: Qty<MassFraction>,
    /// Fitted proportional slope `k` (`SD(c) = s_0 + k * c`).
    pub slope_k: Qty<Ratio>,
    /// Relative precision error (%) at the median pair mean (`100 * SD(c_med) / c_med`).
    pub relative_sd_pct_at_median: Qty<Percent>,
    /// Mandatory caveat: `"assumes normal errors; optimistic"` (`E370`).
    pub caveat: String,
}

/// Disposition of each supplied duplicate pair; exclusions never change the input denominator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DuplicatePairStatus {
    Included,
    Censored,
    BothZero,
    MassSupportMismatch,
}

/// One pair's eligibility and precision, retaining caller order and sample identity.
#[derive(Clone, Debug, PartialEq)]
pub struct DuplicatePairVerdict {
    pub index: usize,
    pub original_sample_id: String,
    pub duplicate_sample_id: String,
    pub status: DuplicatePairStatus,
    pub detail: Option<String>,
    /// `100 * |a-b| / (a+b)` for an included pair, not a population precision estimate.
    pub pair_hard_pct: Option<Qty<Percent>>,
    /// Both sample types and both masses were declared and passed the supplied policy.
    /// Absent metadata never counts as verified support.
    pub mass_support_verified: bool,
}

/// Canonical duplicate precision report for one group (plan §12.3, E369–E374).
#[derive(Clone, Debug, PartialEq)]
pub struct DuplicatePrecisionReport {
    /// Number of input pairs supplied.
    pub input_pairs: usize,
    /// Valid uncensored positive-sum mass-matched pairs included in `CV_AVR%`.
    pub valid_pairs: usize,
    /// Pairs excluded because either side was censored (`G-CENS`, never substituted).
    pub excluded_censored: usize,
    /// Pairs excluded because both sides were `0.0` (`0/0` undefined).
    pub excluded_zero_pairs: usize,
    /// Duplicate sample ids rejected for `E374` mass or support mismatch.
    pub unfit_mass_mismatch_ids: Vec<String>,
    /// Included pairs whose missing mass/type metadata prevents verifying support equality.
    pub unverified_support_pairs: usize,
    /// Every supplied pair, including each censored, zero-sum or mismatched exclusion.
    pub pairs: Vec<DuplicatePairVerdict>,
    /// Canonical relative precision: `CV_AVR% = 100 * sqrt((2/N) * sum((a-b)^2/(a+b)^2))` (`E371`).
    pub cv_avr_pct: Qty<Percent>,
    /// Relative variance `(CV_AVR% / 100)^2` feeding the stage/nugget decomposition.
    pub relative_variance: Qty<RelativeVariance>,
    /// Derived HARD view: `CV_AVR% / sqrt(2)` (`E371`).
    pub hard_from_cv_pct: Qty<Percent>,
    /// Derived AMPD view: `sqrt(2) * CV_AVR%` (`E371`).
    pub ampd_from_cv_pct: Qty<Percent>,
    /// Empirical median per-pair HARD (`100 * |a-b| / (a+b)`).
    pub median_pair_hard_pct: Qty<Percent>,
    /// Empirical 90th-percentile per-pair HARD (`100 * |a-b| / (a+b)`).
    pub p90_pair_hard_pct: Qty<Percent>,
    /// Empirical mean per-pair AMPD (`200 * |a-b| / (a+b)`).
    pub mean_pair_ampd_pct: Qty<Percent>,
    /// Thompson–Howarth view when `valid_pairs >= 50` and the fitted relationship is identifiable
    /// and finite (always carries the optimistic caveat). An unavailable fit is `None`.
    pub thompson_howarth: Option<ThompsonHowarthEstimate>,
}

/// Evaluates duplicate precision for a slice of pairs under `policy`.
///
/// Computes canonical `CV_AVR%`, derived `HARD` and `AMPD`, enforces `E374` mass matching,
/// preserves censored pairs without DL/2 substitution, and emits Thompson–Howarth only when
/// `N >= 50` with its mandatory `"assumes normal errors; optimistic"` label. One evaluation must
/// contain exactly one stage and grade-band declaration; analyte/method grouping is the caller's
/// responsibility. Missing support metadata is explicitly reported as unverified.
pub fn evaluate_duplicates(
    pairs: &[DuplicatePair],
    policy: &DuplicatePolicy,
) -> Result<DuplicatePrecisionReport, QaqcError> {
    validate_pairs(pairs, true)?;
    validate_policy(policy)?;

    let mut excluded_censored = 0usize;
    let mut excluded_zero_pairs = 0usize;
    let mut unfit_mass_mismatch_ids = Vec::new();
    let mut valid_ab: Vec<(f64, f64)> = Vec::new();
    let mut verdicts = Vec::with_capacity(pairs.len());
    let mut unverified_support_pairs = 0;

    for (index, p) in pairs.iter().enumerate() {
        let mut verdict = DuplicatePairVerdict {
            index,
            original_sample_id: p.original_sample_id.clone(),
            duplicate_sample_id: p.duplicate_sample_id.clone(),
            status: DuplicatePairStatus::Included,
            detail: None,
            pair_hard_pct: None,
            mass_support_verified: p.original_sample_type.is_some()
                && p.duplicate_sample_type.is_some()
                && p.original_mass_g.is_some()
                && p.duplicate_mass_g.is_some(),
        };
        if let Some(reason) = check_mass_support_mismatch(p, policy.max_relative_mass_diff.value())
        {
            if policy.refuse_on_mass_mismatch {
                return Err(QaqcError::DuplicateSupportMismatch {
                    original_sample_id: p.original_sample_id.clone(),
                    duplicate_sample_id: p.duplicate_sample_id.clone(),
                    detail: reason,
                });
            }
            unfit_mass_mismatch_ids.push(p.duplicate_sample_id.clone());
            verdict.status = DuplicatePairStatus::MassSupportMismatch;
            verdict.detail = Some(reason);
            verdict.mass_support_verified = false;
            verdicts.push(verdict);
            continue;
        }
        match (p.original, p.duplicate) {
            (
                AssayValue::Measured { mass_fraction: a },
                AssayValue::Measured { mass_fraction: b },
            ) => {
                let (a, b) = (a.value(), b.value());
                if a + b == 0.0 {
                    excluded_zero_pairs += 1;
                    verdict.status = DuplicatePairStatus::BothZero;
                    verdict.detail = Some(
                        "both measured grades are zero; relative difference is undefined".into(),
                    );
                } else {
                    valid_ab.push((a, b));
                    verdict.pair_hard_pct = Some(Qty::new(100.0 * (a - b).abs() / (a + b)));
                    unverified_support_pairs += usize::from(!verdict.mass_support_verified);
                }
            }
            _ => {
                excluded_censored += 1;
                verdict.status = DuplicatePairStatus::Censored;
                verdict.detail =
                    Some("at least one assay is censored; no numerical substitution".into());
            }
        }
        verdicts.push(verdict);
    }

    if valid_ab.is_empty() {
        return Err(QaqcError::InsufficientData {
            context: "duplicates.evaluate".to_string(),
            required: 1,
            actual: 0,
        });
    }

    let n = valid_ab.len();
    let mut ratios: Vec<f64> = valid_ab
        .iter()
        .map(|&(a, b)| (a - b).abs() / (a + b))
        .collect();
    ratios.sort_by(f64::total_cmp);
    let sum_sq_rel = compensated_sum(ratios.iter().map(|ratio| ratio * ratio));
    let pair_hard: Vec<f64> = ratios.iter().map(|ratio| 100.0 * ratio).collect();
    let sum_ampd = compensated_sum(ratios.iter().map(|ratio| 200.0 * ratio));

    let relative_variance = (2.0 / (n as f64)) * sum_sq_rel;
    let cv_avr_pct = 100.0 * det::sqrt(relative_variance);
    let sqrt2 = det::sqrt(2.0);
    let hard_from_cv_pct = cv_avr_pct / sqrt2;
    let ampd_from_cv_pct = sqrt2 * cv_avr_pct;

    let median_pair_hard_pct = sorted_quantile(&pair_hard, 0.50);
    let p90_pair_hard_pct = sorted_quantile(&pair_hard, 0.90);
    let mean_pair_ampd_pct = sum_ampd / (n as f64);

    let thompson_howarth = if n >= THOMPSON_HOWARTH_MIN_PAIRS {
        compute_thompson_howarth(&valid_ab)
    } else {
        None
    };

    unfit_mass_mismatch_ids.sort();

    Ok(DuplicatePrecisionReport {
        input_pairs: pairs.len(),
        valid_pairs: n,
        excluded_censored,
        excluded_zero_pairs,
        unfit_mass_mismatch_ids,
        unverified_support_pairs,
        pairs: verdicts,
        cv_avr_pct: Qty::new(cv_avr_pct),
        relative_variance: Qty::new(relative_variance),
        hard_from_cv_pct: Qty::new(hard_from_cv_pct),
        ampd_from_cv_pct: Qty::new(ampd_from_cv_pct),
        median_pair_hard_pct: Qty::new(median_pair_hard_pct),
        p90_pair_hard_pct: Qty::new(p90_pair_hard_pct),
        mean_pair_ampd_pct: Qty::new(mean_pair_ampd_pct),
        thompson_howarth,
    })
}

/// Validate every input before exclusion, so a censor or support mismatch cannot hide invalid data.
fn validate_pairs(pairs: &[DuplicatePair], same_stage: bool) -> Result<(), QaqcError> {
    let mut duplicate_ids = BTreeSet::new();
    for p in pairs {
        for id in [&p.original_sample_id, &p.duplicate_sample_id] {
            if id.is_empty()
                || id.trim() != id
                || id.len() > 128
                || id.chars().any(char::is_control)
            {
                return Err(QaqcError::invalid(
                    "duplicate.sample_id",
                    "sample IDs must be nonempty bounded text without controls or surrounding whitespace",
                ));
            }
        }
        if p.original_sample_id == p.duplicate_sample_id
            || !duplicate_ids.insert(&p.duplicate_sample_id)
        {
            return Err(QaqcError::invalid(
                "duplicate.sample_id",
                "a split must differ from its original and each duplicate sample may occur only once",
            ));
        }
        if p.grade_band.as_ref().is_some_and(|band| {
            band.is_empty()
                || band.trim() != band
                || band.len() > 256
                || band.chars().any(char::is_control)
        }) {
            return Err(QaqcError::invalid(
                "duplicate.grade_band",
                "a declared grade band must be nonempty bounded text",
            ));
        }
        if let Some(first) = pairs.first()
            && (p.grade_band != first.grade_band || (same_stage && p.stage != first.stage))
        {
            return Err(QaqcError::invalid(
                "duplicate.group",
                "evaluate each stage and grade band separately; stage decomposition also requires one common grade band",
            ));
        }
        for value in [p.original, p.duplicate] {
            let valid = match value {
                AssayValue::Measured { mass_fraction } => {
                    let mass_fraction = mass_fraction.value();
                    mass_fraction.is_finite() && (0.0..=1.0).contains(&mass_fraction)
                }
                AssayValue::BelowDetection { limit } => {
                    let limit = limit.value();
                    limit.is_finite() && limit > 0.0 && limit <= 1.0
                }
                AssayValue::AboveUpper { limit } => {
                    let limit = limit.value();
                    limit.is_finite() && limit > 0.0 && limit < 1.0
                }
            };
            if !valid {
                return Err(QaqcError::invalid(
                    "duplicate.value",
                    format!(
                        "pair ('{}', '{}'): measured fractions must lie in [0, 1] and censoring bounds in (0, 1]",
                        p.original_sample_id, p.duplicate_sample_id
                    ),
                ));
            }
        }
        for mass in [p.original_mass_g, p.duplicate_mass_g]
            .into_iter()
            .flatten()
        {
            let mass = mass.value();
            if !mass.is_finite() || mass <= 0.0 {
                return Err(QaqcError::invalid(
                    "duplicate.mass_g",
                    "every supplied mass must be finite and positive, even when the other mass is absent",
                ));
            }
        }
    }
    Ok(())
}

fn validate_policy(policy: &DuplicatePolicy) -> Result<(), QaqcError> {
    let max_diff = policy.max_relative_mass_diff.value();
    if !(max_diff.is_finite() && max_diff >= 0.0) {
        return Err(QaqcError::invalid(
            "duplicate_policy.max_relative_mass_diff",
            "must be finite and nonnegative",
        ));
    }
    Ok(())
}

fn compensated_sum(values: impl Iterator<Item = f64>) -> f64 {
    let (mut total, mut correction) = (0.0_f64, 0.0);
    for value in values {
        let next = total + value;
        correction += if total.abs() >= value.abs() {
            (total - next) + value
        } else {
            (value - next) + total
        };
        total = next;
    }
    total + correction
}

fn check_mass_support_mismatch(p: &DuplicatePair, max_rel_diff: f64) -> Option<String> {
    if let (Some(orig_t), Some(dup_t)) = (p.original_sample_type, p.duplicate_sample_type)
        && orig_t != dup_t
    {
        return Some(format!(
            "duplicate sample type '{}' does not match original '{}' (unequal support mass; E374)",
            dup_t.code(),
            orig_t.code()
        ));
    }
    if let (Some(orig_m), Some(dup_m)) = (p.original_mass_g, p.duplicate_mass_g) {
        let (orig_m, dup_m) = (orig_m.value(), dup_m.value());
        let rel = (dup_m - orig_m).abs() / orig_m;
        if rel > max_rel_diff {
            return Some(format!(
                "mass mismatch {:.1}% exceeds tolerance {:.1}% (orig={orig_m} g, dup={dup_m} g; E374)",
                100.0 * rel,
                100.0 * max_rel_diff
            ));
        }
    }
    None
}

fn compute_thompson_howarth(pairs: &[(f64, f64)]) -> Option<ThompsonHowarthEstimate> {
    if pairs.len() < THOMPSON_HOWARTH_MIN_PAIRS {
        return None;
    }
    // Scale before regression: at very low grades, raw concentration squares underflow and erase
    // the fitted proportional error. The scale cancels in k and relative SD, and restores s_0.
    let scale = pairs
        .iter()
        .map(|&(a, b)| a.max(b))
        .max_by(f64::total_cmp)?;
    // Sort pairs ascending by pair mean and partition into groups of 11 (Thompson & Howarth 1978).
    let mut ordered: Vec<(f64, f64)> = pairs
        .iter()
        .map(|&(a, b)| (0.5 * (a / scale + b / scale), (a - b).abs() / scale))
        .collect();
    if ordered.iter().any(|&(mean, _)| mean == 0.0) {
        return None;
    }
    ordered.sort_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.1.total_cmp(&y.1)));

    const GROUP_SIZE: usize = 11;
    // For |a - b| where a, b ~ N(c, s^2), median(|a - b|) = sqrt(2) * Phi^-1(0.75) * s = 0.95387255 * s.
    const MEDIAN_DIFF_TO_SD: f64 = 0.953_872_552_408_939_7;

    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for chunk in ordered.as_chunks::<GROUP_SIZE>().0 {
        let mean_c = compensated_sum(chunk.iter().map(|&(m, _)| m)) / (GROUP_SIZE as f64);
        let mut diffs: Vec<f64> = chunk.iter().map(|&(_, d)| d).collect();
        diffs.sort_by(f64::total_cmp);
        let med_diff = diffs[GROUP_SIZE / 2];
        xs.push(mean_c);
        ys.push(med_diff / MEDIAN_DIFF_TO_SD);
    }
    if xs.len() < 2 {
        return None;
    }

    let n_bins = xs.len();
    let x_bar = compensated_sum(xs.iter().copied()) / (n_bins as f64);
    let y_bar = compensated_sum(ys.iter().copied()) / (n_bins as f64);
    let x_span = xs.last()? - xs.first()?;
    if x_span <= 0.0 {
        return None; // One grade cannot identify an intercept and a proportional slope.
    }
    let sxx = compensated_sum(xs.iter().map(|&x| {
        let normalized = (x - x_bar) / x_span;
        normalized * normalized
    }));
    let sxy = compensated_sum(
        xs.iter()
            .zip(&ys)
            .map(|(&x, &y)| ((x - x_bar) / x_span) * (y - y_bar)),
    );
    let slope_k = (sxy / sxx) / x_span;
    let intercept_scaled = y_bar - slope_k * x_bar;
    let intercept_s0 = intercept_scaled * scale;

    let all_means: Vec<f64> = ordered.iter().map(|&(m, _)| m).collect();
    let c_med = sorted_quantile(&all_means, 0.50);
    let relative_sd_pct_at_median = 100.0 * (y_bar + slope_k * (c_med - x_bar)) / c_med;
    if [slope_k, intercept_s0, relative_sd_pct_at_median]
        .iter()
        .any(|x| !x.is_finite())
        || relative_sd_pct_at_median < 0.0
        || (intercept_scaled != 0.0 && intercept_s0 == 0.0)
    {
        return None;
    }

    Some(ThompsonHowarthEstimate {
        n_pairs: pairs.len(),
        fitted_pairs: n_bins * GROUP_SIZE,
        unbinned_pairs: pairs.len() % GROUP_SIZE,
        n_bins,
        intercept_s0: Qty::new(intercept_s0),
        slope_k: Qty::new(slope_k),
        relative_sd_pct_at_median: Qty::new(relative_sd_pct_at_median),
        caveat: THOMPSON_HOWARTH_CAVEAT.to_string(),
    })
}

/// Identifiability status of duplicate stage variance decomposition (plan §12.3, C4 P12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageDecompositionStatus {
    /// All present stages decomposed cleanly with non-negative incremental variances.
    Identified,
    /// No valid field duplicates were provided (`C4 P12`, Porgera): stage decomposition is not identifiable.
    FieldDuplicateAbsent,
    /// Field controls exist, but not all three stages can be estimated; absent components stay absent.
    IncompleteStages,
    /// An upstream stage's relative variance was smaller than a downstream stage's (non-negative
    /// incremental variance violated; reported verbatim without clamping).
    NonMonotoneStageVariance,
}

/// Decomposition of duplicate relative variance across field, coarse-reject, and pulp stages.
#[derive(Clone, Debug, PartialEq)]
pub struct StageVarianceDecomposition {
    /// Identifiability status.
    pub status: StageDecompositionStatus,
    /// Per-stage precision reports present.
    pub by_stage: BTreeMap<DuplicateStage, DuplicatePrecisionReport>,
    /// Supplied stages having no usable pairs; retained rather than silently discarded.
    pub unavailable_stages: Vec<DuplicateStage>,
    /// Pulp (analytical) relative variance (`σ²_pulp`), if pulp duplicates exist.
    pub analytical_rel_var: Option<Qty<RelativeVariance>>,
    /// Coarse-reject incremental variance (`σ²_coarse - σ²_pulp`), if both exist.
    pub prep_incremental_rel_var: Option<Qty<RelativeVariance>>,
    /// Field incremental variance (`σ²_field - σ²_coarse`), only when both stages exist.
    pub field_incremental_rel_var: Option<Qty<RelativeVariance>>,
}

/// Decomposes duplicate pairs across stages (`Field`, `CoarseReject`, `Pulp`).
///
/// Sets [`StageDecompositionStatus::FieldDuplicateAbsent`] when no field duplicates exist (C4 P12)
/// and reports negative incremental residuals verbatim without clamping.
pub fn decompose_duplicate_stages(
    pairs: &[DuplicatePair],
    policy: &DuplicatePolicy,
) -> Result<StageVarianceDecomposition, QaqcError> {
    validate_policy(policy)?;
    validate_pairs(pairs, false)?;
    let mut grouped: BTreeMap<DuplicateStage, Vec<DuplicatePair>> = BTreeMap::new();
    for p in pairs {
        grouped.entry(p.stage).or_default().push(p.clone());
    }

    let mut by_stage = BTreeMap::new();
    let mut unavailable_stages = Vec::new();
    for (stage, stage_pairs) in grouped {
        match evaluate_duplicates(&stage_pairs, policy) {
            Ok(rep) => {
                by_stage.insert(stage, rep);
            }
            Err(QaqcError::InsufficientData { .. }) => unavailable_stages.push(stage),
            Err(err) => return Err(err),
        }
    }

    let pulp_v = by_stage
        .get(&DuplicateStage::Pulp)
        .map(|r| r.relative_variance.value());
    let coarse_v = by_stage
        .get(&DuplicateStage::CoarseReject)
        .map(|r| r.relative_variance.value());
    let field_v = by_stage
        .get(&DuplicateStage::Field)
        .map(|r| r.relative_variance.value());

    let prep_inc = match (coarse_v, pulp_v) {
        (Some(c), Some(p)) => Some(c - p),
        _ => None,
    };
    let field_inc = match (field_v, coarse_v) {
        (Some(f), Some(c)) => Some(f - c),
        _ => None,
    };

    let status = if field_v.is_none() {
        StageDecompositionStatus::FieldDuplicateAbsent
    } else if prep_inc.is_some_and(|v| v < 0.0) || field_inc.is_some_and(|v| v < 0.0) {
        StageDecompositionStatus::NonMonotoneStageVariance
    } else if coarse_v.is_none() || pulp_v.is_none() {
        StageDecompositionStatus::IncompleteStages
    } else {
        StageDecompositionStatus::Identified
    };

    Ok(StageVarianceDecomposition {
        status,
        by_stage,
        unavailable_stages,
        analytical_rel_var: pulp_v.map(Qty::new),
        prep_incremental_rel_var: prep_inc.map(Qty::new),
        field_incremental_rel_var: field_inc.map(Qty::new),
    })
}

/// Reference duplicate precision levels (Abzalov 2008 / AMG Table 10.3, `E372`, `FX-4`).
/// Registered strictly as `PolicyDefault`, never as compliance.
#[derive(Clone, Debug, PartialEq)]
pub struct PrecisionReferenceLevel {
    /// Deposit and analyte description.
    pub deposit_and_analyte: &'static str,
    /// Stage (`CoarseReject` or `Pulp`).
    pub stage: DuplicateStage,
    /// Best-practice CV_AVR% level.
    pub best_cv_avr_pct: Qty<Percent>,
    /// Acceptable CV_AVR% level.
    pub acceptable_cv_avr_pct: Qty<Percent>,
    /// Provenance notice confirming `PolicyDefault` status.
    pub basis: &'static str,
}

/// Registered `PolicyDefault` duplicate precision reference table (`E372`, `FX-4`, AMG Table 10.3).
#[must_use]
pub fn reference_precision_policy_defaults() -> Vec<PrecisionReferenceLevel> {
    const BASIS: &str =
        "PolicyDefault (Abzalov 2008 / AMG Table 10.3, E372, FX-4; never compliance)";
    vec![
        PrecisionReferenceLevel {
            deposit_and_analyte: "Gold (coarse to medium)",
            stage: DuplicateStage::CoarseReject,
            best_cv_avr_pct: Qty::new(20.0),
            acceptable_cv_avr_pct: Qty::new(30.0),
            basis: BASIS,
        },
        PrecisionReferenceLevel {
            deposit_and_analyte: "Gold (coarse to medium)",
            stage: DuplicateStage::Pulp,
            best_cv_avr_pct: Qty::new(10.0),
            acceptable_cv_avr_pct: Qty::new(20.0),
            basis: BASIS,
        },
        PrecisionReferenceLevel {
            deposit_and_analyte: "Cu-Mo-Au porphyry (Cu)",
            stage: DuplicateStage::CoarseReject,
            best_cv_avr_pct: Qty::new(5.0),
            acceptable_cv_avr_pct: Qty::new(10.0),
            basis: BASIS,
        },
        PrecisionReferenceLevel {
            deposit_and_analyte: "Cu-Mo-Au porphyry (Cu)",
            stage: DuplicateStage::Pulp,
            best_cv_avr_pct: Qty::new(3.0),
            acceptable_cv_avr_pct: Qty::new(10.0),
            basis: BASIS,
        },
        PrecisionReferenceLevel {
            deposit_and_analyte: "Cu-Mo-Au porphyry (Au)",
            stage: DuplicateStage::CoarseReject,
            best_cv_avr_pct: Qty::new(10.0),
            acceptable_cv_avr_pct: Qty::new(15.0),
            basis: BASIS,
        },
        PrecisionReferenceLevel {
            deposit_and_analyte: "Cu-Mo-Au porphyry (Au)",
            stage: DuplicateStage::Pulp,
            best_cv_avr_pct: Qty::new(5.0),
            acceptable_cv_avr_pct: Qty::new(10.0),
            basis: BASIS,
        },
        PrecisionReferenceLevel {
            deposit_and_analyte: "Cu-Au-Fe skarn / IOCG (Cu)",
            stage: DuplicateStage::CoarseReject,
            best_cv_avr_pct: Qty::new(7.5),
            acceptable_cv_avr_pct: Qty::new(15.0),
            basis: BASIS,
        },
        PrecisionReferenceLevel {
            deposit_and_analyte: "Cu-Au-Fe skarn / IOCG (Au)",
            stage: DuplicateStage::CoarseReject,
            best_cv_avr_pct: Qty::new(15.0),
            acceptable_cv_avr_pct: Qty::new(25.0),
            basis: BASIS,
        },
    ]
}

// ============================================================================
// Gy's Fundamental Sampling Error (FSE) & Calibrated Nomogram (BD-284, §12.3)
// ============================================================================

/// Parameters for Gy's general FSE form: `σ²_FSE = (1/M_S - 1/M_L) * c * f * g * l * d^3`
/// (`d` in cm, `M_S < M_L` in g, `c` in g/cm³; plan §12.3, E359–E363).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GyGeneralInput {
    /// Sample mass `M_S` (g).
    pub sample_mass_g: Qty<Grams>,
    /// Lot mass `M_L` (g); strictly greater than `M_S`.
    pub lot_mass_g: Qty<Grams>,
    /// Mineralogical factor `c` (g/cm³).
    pub mineralogical_c_g_per_cm3: Qty<MineralogicalDensity>,
    /// Shape factor `f` (dimensionless, `(0, 1]`, typically ~0.5).
    pub shape_f: Qty<Ratio>,
    /// Granulometric factor `g` (dimensionless, `(0, 1]`, typically ~0.25).
    pub granulometric_g: Qty<Ratio>,
    /// Liberation factor `l` (dimensionless, `(0, 1]`).
    pub liberation_l: Qty<Ratio>,
    /// Nominal top particle size `d` (cm).
    pub nominal_diameter_cm: Qty<Centimetres>,
}

/// Evaluates Gy's general FSE variance `σ²_FSE = (1/M_S - 1/M_L) * c * f * g * l * d^3`.
pub fn gy_general_fse_variance(input: &GyGeneralInput) -> Result<Qty<RelativeVariance>, QaqcError> {
    let sample_mass_g = input.sample_mass_g.value();
    let lot_mass_g = input.lot_mass_g.value();
    let mineralogical_c = input.mineralogical_c_g_per_cm3.value();
    let shape_f = input.shape_f.value();
    let granulometric_g = input.granulometric_g.value();
    let liberation_l = input.liberation_l.value();
    let nominal_diameter_cm = input.nominal_diameter_cm.value();
    if !(sample_mass_g.is_finite()
        && lot_mass_g.is_finite()
        && sample_mass_g > 0.0
        && lot_mass_g > sample_mass_g)
    {
        return Err(QaqcError::invalid(
            "gy.mass",
            format!("require 0 < sample_mass_g ({sample_mass_g}) < lot_mass_g ({lot_mass_g})"),
        ));
    }
    if !(mineralogical_c.is_finite() && mineralogical_c > 0.0) {
        return Err(QaqcError::invalid(
            "gy.c",
            format!("must be > 0, got {mineralogical_c}"),
        ));
    }
    for (name, val) in [
        ("gy.f", shape_f),
        ("gy.g", granulometric_g),
        ("gy.l", liberation_l),
    ] {
        if !(val.is_finite() && val > 0.0 && val <= 1.0) {
            return Err(QaqcError::invalid(
                name,
                format!("must lie in (0, 1], got {val}"),
            ));
        }
    }
    if !(nominal_diameter_cm.is_finite() && nominal_diameter_cm > 0.0) {
        return Err(QaqcError::invalid(
            "gy.d_cm",
            format!("must be > 0, got {nominal_diameter_cm}"),
        ));
    }
    let d3 = nominal_diameter_cm * nominal_diameter_cm * nominal_diameter_cm;
    let var = (1.0 / sample_mass_g - 1.0 / lot_mass_g)
        * mineralogical_c
        * shape_f
        * granulometric_g
        * liberation_l
        * d3;
    if !var.is_finite() {
        return Err(QaqcError::NumericalFailure {
            context: "gy.general_fse".to_string(),
            detail: "FSE relative variance overflowed to non-finite value".to_string(),
        });
    }
    Ok(Qty::new(var))
}

/// Calibration provenance of Gy's `(K, α)` constants (plan §12.3, E361–E363).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GyCalibrationMethod {
    /// Minimum Sampling Theory Experiment (MSTE).
    Mste,
    /// Abzalov / Pitard "30-pieces" test (`FX-1`, E361).
    ThirtyPieces,
    /// Heterogeneity test (HT).
    HeterogeneityTest,
    /// Calibrated empirically from drill-core duplicate data.
    DrillData,
    /// Uncalibrated assumption (e.g. François-Bongarçon 1993 default `K = 470, α = 1.5`, E363).
    /// Renders any derived nomogram `Speculative` (`E362`).
    Assumed {
        /// Citation or rationale for the assumed constants.
        source: String,
    },
}

/// Calibrated Gy sampling constants with provenance and grade validity range (`E359`, `E361–E363`).
#[derive(Clone, Debug, PartialEq)]
pub struct GyCalibratedConstants {
    /// Sampling constant `K` (`g · cm^-α`).
    pub k: Qty<GyConstant>,
    /// Granulometric exponent `α` (typically `1.5`, in `(0, 3]`).
    pub alpha: Qty<GyExponent>,
    /// How `K` and `α` were obtained.
    pub method: GyCalibrationMethod,
    /// Reference grade at which `K` was calibrated (mass fraction or consistent positive grade unit).
    pub calibration_grade: Qty<MassFraction>,
    /// Valid lower grade bound for this calibration (`E359`).
    pub valid_grade_min: Qty<MassFraction>,
    /// Valid upper grade bound for this calibration (`E359`).
    pub valid_grade_max: Qty<MassFraction>,
}

/// Calibration grade validity window for [`GyCalibratedConstants`] (`E359`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GyGradeWindow {
    /// Reference grade at which `K` was calibrated.
    pub calibration_grade: Qty<MassFraction>,
    /// Valid lower grade bound.
    pub valid_grade_min: Qty<MassFraction>,
    /// Valid upper grade bound.
    pub valid_grade_max: Qty<MassFraction>,
}

impl GyCalibratedConstants {
    /// François-Bongarçon (1993) uncalibrated default (`K = 470, α = 1.5`, `E363`), tagged `Assumed`.
    #[must_use]
    pub fn francois_bongarcon_assumed(window: GyGradeWindow) -> Self {
        Self {
            k: GY_DEFAULT_K,
            alpha: GY_DEFAULT_ALPHA,
            method: GyCalibrationMethod::Assumed {
                source: "Francois-Bongarcon 1993 default (E363; uncalibrated)".to_string(),
            },
            calibration_grade: window.calibration_grade,
            valid_grade_min: window.valid_grade_min,
            valid_grade_max: window.valid_grade_max,
        }
    }

    /// Validates Gy constants and grade validity bounds.
    pub fn validate(&self) -> Result<(), QaqcError> {
        let k = self.k.value();
        let alpha = self.alpha.value();
        let calibration_grade = self.calibration_grade.value();
        let valid_grade_min = self.valid_grade_min.value();
        let valid_grade_max = self.valid_grade_max.value();
        if !(k.is_finite() && k > 0.0) {
            return Err(QaqcError::invalid("gy.k", format!("must be > 0, got {k}")));
        }
        if !(alpha.is_finite() && alpha > 0.0 && alpha <= 3.0) {
            return Err(QaqcError::invalid(
                "gy.alpha",
                format!("must lie in (0, 3], got {alpha}"),
            ));
        }
        if !(calibration_grade.is_finite()
            && calibration_grade > 0.0
            && valid_grade_min.is_finite()
            && valid_grade_max.is_finite()
            && valid_grade_min > 0.0
            && valid_grade_min <= calibration_grade
            && calibration_grade <= valid_grade_max)
        {
            return Err(QaqcError::invalid(
                "gy.calibration_grade",
                format!(
                    "require 0 < valid_grade_min ({valid_grade_min}) <= calibration_grade ({calibration_grade}) <= valid_grade_max ({valid_grade_max})"
                ),
            ));
        }
        Ok(())
    }
}

/// Input to calibrate `K` from a "30-pieces" test (`FX-1`, E361, AMG PDF 141).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThirtyPiecesInput {
    /// Observed relative variance of the 30 pieces (e.g. `9.41` in FX-1).
    pub relative_variance: Qty<RelativeVariance>,
    /// Mean piece mass in grams (e.g. `2889.0` g in FX-1).
    pub mean_piece_mass_g: Qty<Grams>,
    /// Either equivalent sphere diameter (cm) to convert via `d_N = d_sphere / 0.25^(1/3)`,
    /// or direct nominal diameter `d_N` (cm).
    pub diameter: ThirtyPiecesDiameter,
    /// Exponent `α` (typically `1.5`).
    pub alpha: Qty<GyExponent>,
    /// Grade at which the 30-pieces test was calibrated.
    pub calibration_grade: Qty<MassFraction>,
    /// Lower valid grade bound (`E359`).
    pub valid_grade_min: Qty<MassFraction>,
    /// Upper valid grade bound (`E359`).
    pub valid_grade_max: Qty<MassFraction>,
}

/// Diameter input convention for [`calibrate_thirty_pieces`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ThirtyPiecesDiameter {
    /// Equivalent sphere diameter `d_s` (cm), converted via `d_N = d_s / 0.25^(1/3)` (FX-1).
    EquivalentSphereCm(Qty<Centimetres>),
    /// Direct nominal diameter `d_N` (cm).
    NominalCm(Qty<Centimetres>),
}

/// Result of calibrating Gy's `K` from a 30-pieces experiment (`FX-1`).
#[derive(Clone, Debug, PartialEq)]
pub struct ThirtyPiecesCalibration {
    /// Nominal particle diameter `d_N` (cm).
    pub nominal_diameter_cm: Qty<Centimetres>,
    /// Calibrated constants with `GyCalibrationMethod::ThirtyPieces`.
    pub constants: GyCalibratedConstants,
}

/// Calibrates Gy's `K = relative_variance * mass_g / d_N^α` from a 30-pieces test (`FX-1`, E361).
pub fn calibrate_thirty_pieces(
    input: &ThirtyPiecesInput,
) -> Result<ThirtyPiecesCalibration, QaqcError> {
    let relative_variance = input.relative_variance.value();
    let mean_piece_mass_g = input.mean_piece_mass_g.value();
    let alpha = input.alpha.value();
    if !(relative_variance.is_finite() && relative_variance > 0.0) {
        return Err(QaqcError::invalid(
            "thirty_pieces.relative_variance",
            format!("must be > 0, got {relative_variance}"),
        ));
    }
    if !(mean_piece_mass_g.is_finite() && mean_piece_mass_g > 0.0) {
        return Err(QaqcError::invalid(
            "thirty_pieces.mean_piece_mass_g",
            format!("must be > 0, got {mean_piece_mass_g}"),
        ));
    }
    if !(alpha.is_finite() && alpha > 0.0 && alpha <= 3.0) {
        return Err(QaqcError::invalid(
            "thirty_pieces.alpha",
            format!("must lie in (0, 3], got {alpha}"),
        ));
    }
    let nominal_diameter_cm = match input.diameter {
        ThirtyPiecesDiameter::EquivalentSphereCm(d_s) => {
            let d_s = d_s.value();
            if !(d_s.is_finite() && d_s > 0.0) {
                return Err(QaqcError::invalid(
                    "thirty_pieces.sphere_diameter_cm",
                    format!("must be > 0, got {d_s}"),
                ));
            }
            d_s / pow_pos(0.25, 1.0 / 3.0)
        }
        ThirtyPiecesDiameter::NominalCm(d_n) => {
            let d_n = d_n.value();
            if !(d_n.is_finite() && d_n > 0.0) {
                return Err(QaqcError::invalid(
                    "thirty_pieces.nominal_diameter_cm",
                    format!("must be > 0, got {d_n}"),
                ));
            }
            d_n
        }
    };

    let k = relative_variance * mean_piece_mass_g / pow_pos(nominal_diameter_cm, alpha);
    let constants = GyCalibratedConstants {
        k: Qty::new(k),
        alpha: input.alpha,
        method: GyCalibrationMethod::ThirtyPieces,
        calibration_grade: input.calibration_grade,
        valid_grade_min: input.valid_grade_min,
        valid_grade_max: input.valid_grade_max,
    };
    constants.validate()?;

    Ok(ThirtyPiecesCalibration {
        nominal_diameter_cm: Qty::new(nominal_diameter_cm),
        constants,
    })
}

/// One mass-reduction stage of a sampling protocol (e.g. crush → riffle split → pulverize → fire assay).
#[derive(Clone, Debug, PartialEq)]
pub struct GySamplingStage {
    /// Human-readable stage name (e.g. `"crush_2mm_split"`).
    pub stage_name: String,
    /// Nominal top particle size `d_N` (cm) entering the split.
    pub nominal_diameter_cm: Qty<Centimetres>,
    /// Input lot mass `M_L` (g).
    pub lot_mass_g: Qty<Grams>,
    /// Output sample mass `M_S` (g), strictly less than `lot_mass_g`.
    pub sample_mass_g: Qty<Grams>,
    /// Number of increments or cutter passes forming the split (flagged when `< 30`).
    pub increments: usize,
}

/// Request to evaluate a multi-stage Gy sampling protocol nomogram.
#[derive(Clone, Debug, PartialEq)]
pub struct GyNomogramRequest {
    /// Calibrated (or assumed) Gy constants with calibration grade range.
    pub constants: GyCalibratedConstants,
    /// Grade level at which the protocol is being evaluated (checked against calibration range, `E359`).
    pub evaluation_grade: Qty<MassFraction>,
    /// Policy acceptance safety line on relative variance (default `0.01`, `E360`).
    pub safety_line_rel_var: Qty<RelativeVariance>,
    /// Ordered sampling stages.
    pub stages: Vec<GySamplingStage>,
}

/// Evidence class of a Gy nomogram (plan §12.3, E362–E363).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NomogramEvidence {
    /// Calibrated from experimental/drill data (`Mste`, `ThirtyPieces`, `HeterogeneityTest`, `DrillData`).
    Derived,
    /// Built from uncalibrated `Assumed` constants (`K = 470, α = 1.5`).
    Speculative,
}

/// Validity status of a Gy nomogram at the queried grade (`E359`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NomogramValidity {
    /// Evaluation grade falls within `[valid_grade_min, valid_grade_max]`.
    WithinValidity,
    /// Evaluation grade falls outside the calibration grade band (`OutsideValidity`, `E359`).
    OutsideValidity,
}

/// Per-stage FSE evaluation inside a [`GyNomogramReport`].
#[derive(Clone, Debug, PartialEq)]
pub struct GyStageOutcome {
    /// Stage name.
    pub stage_name: String,
    /// Stage FSE relative variance `K * d_N^α * (1/M_S - 1/M_L)`.
    pub fse_rel_var: Qty<RelativeVariance>,
    /// Stage relative standard error `100 * sqrt(fse_rel_var)` (%).
    pub fse_rel_sd_pct: Qty<Percent>,
    /// `true` when `fse_rel_var > safety_line_rel_var`.
    pub exceeds_safety_line: bool,
    /// `true` when `increments < 30` (AMG PDF 144).
    pub insufficient_increments: bool,
}

/// Complete Gy sampling nomogram report (`BD-284`, plan §12.3).
#[derive(Clone, Debug, PartialEq)]
pub struct GyNomogramReport {
    /// `Derived` if calibrated, `Speculative` if `Assumed` (`E362–E363`).
    pub evidence: NomogramEvidence,
    /// `WithinValidity` or `OutsideValidity` off the calibration grade (`E359`).
    pub validity: NomogramValidity,
    /// Calibration method provenance.
    pub calibration_method: GyCalibrationMethod,
    /// Policy safety line used (default `0.01`).
    pub safety_line_rel_var: Qty<RelativeVariance>,
    /// Per-stage FSE breakdown.
    pub stages: Vec<GyStageOutcome>,
    /// Total cumulative FSE relative variance across stages (`Σ σ²_FSE,i`).
    pub total_fse_rel_var: Qty<RelativeVariance>,
    /// Total cumulative FSE relative standard error `100 * sqrt(Σ σ²_FSE,i)` (%).
    pub total_fse_rel_sd_pct: Qty<Percent>,
    /// `true` iff total FSE variance is within the safety line AND no stage has `< 30` increments
    /// AND `validity == WithinValidity`.
    pub protocol_within_policy: bool,
}

/// Evaluates a Gy calibrated sampling protocol across one or more splitting stages (`BD-284`).
pub fn evaluate_gy_nomogram(request: &GyNomogramRequest) -> Result<GyNomogramReport, QaqcError> {
    request.constants.validate()?;
    let evaluation_grade = request.evaluation_grade.value();
    let safety_line_rel_var = request.safety_line_rel_var.value();
    if !(evaluation_grade.is_finite() && evaluation_grade > 0.0) {
        return Err(QaqcError::invalid(
            "gy.evaluation_grade",
            format!("must be > 0, got {evaluation_grade}"),
        ));
    }
    if !(safety_line_rel_var.is_finite() && safety_line_rel_var > 0.0) {
        return Err(QaqcError::invalid(
            "gy.safety_line_rel_var",
            format!("must be > 0, got {safety_line_rel_var}"),
        ));
    }
    if request.stages.is_empty() {
        return Err(QaqcError::InsufficientData {
            context: "gy.nomogram.stages".to_string(),
            required: 1,
            actual: 0,
        });
    }

    let evidence = match request.constants.method {
        GyCalibrationMethod::Assumed { .. } => NomogramEvidence::Speculative,
        _ => NomogramEvidence::Derived,
    };
    let validity = if evaluation_grade >= request.constants.valid_grade_min.value()
        && evaluation_grade <= request.constants.valid_grade_max.value()
    {
        NomogramValidity::WithinValidity
    } else {
        NomogramValidity::OutsideValidity
    };

    let mut stage_outcomes = Vec::with_capacity(request.stages.len());
    let mut total_fse_rel_var = 0.0;
    let mut any_increment_flag = false;

    for st in &request.stages {
        if st.stage_name.trim().is_empty() {
            return Err(QaqcError::invalid("gy.stage.name", "must not be empty"));
        }
        let nominal_diameter_cm = st.nominal_diameter_cm.value();
        let sample_mass_g = st.sample_mass_g.value();
        let lot_mass_g = st.lot_mass_g.value();
        if !(nominal_diameter_cm.is_finite() && nominal_diameter_cm > 0.0) {
            return Err(QaqcError::invalid(
                "gy.stage.nominal_diameter_cm",
                format!("stage '{}': diameter must be > 0", st.stage_name),
            ));
        }
        if !(sample_mass_g.is_finite()
            && lot_mass_g.is_finite()
            && sample_mass_g > 0.0
            && lot_mass_g > sample_mass_g)
        {
            return Err(QaqcError::invalid(
                "gy.stage.mass",
                format!(
                    "stage '{}': require 0 < sample_mass_g ({sample_mass_g}) < lot_mass_g ({lot_mass_g})",
                    st.stage_name
                ),
            ));
        }
        let var = request.constants.k.value()
            * pow_pos(nominal_diameter_cm, request.constants.alpha.value())
            * (1.0 / sample_mass_g - 1.0 / lot_mass_g);
        if !var.is_finite() {
            return Err(QaqcError::NumericalFailure {
                context: format!("gy.stage '{}'", st.stage_name),
                detail: "stage FSE relative variance overflowed to non-finite value".to_string(),
            });
        }
        let insufficient_increments = st.increments < GY_MIN_INCREMENTS;
        if insufficient_increments {
            any_increment_flag = true;
        }
        total_fse_rel_var += var;
        if !total_fse_rel_var.is_finite() {
            return Err(QaqcError::NumericalFailure {
                context: "gy.nomogram".to_string(),
                detail: "cumulative FSE relative variance overflowed to non-finite value"
                    .to_string(),
            });
        }
        stage_outcomes.push(GyStageOutcome {
            stage_name: st.stage_name.clone(),
            fse_rel_var: Qty::new(var),
            fse_rel_sd_pct: Qty::new(100.0 * det::sqrt(var)),
            exceeds_safety_line: var > safety_line_rel_var,
            insufficient_increments,
        });
    }

    let protocol_within_policy = validity == NomogramValidity::WithinValidity
        && total_fse_rel_var <= safety_line_rel_var
        && !any_increment_flag;

    Ok(GyNomogramReport {
        evidence,
        validity,
        calibration_method: request.constants.method.clone(),
        safety_line_rel_var: request.safety_line_rel_var,
        stages: stage_outcomes,
        total_fse_rel_var: Qty::new(total_fse_rel_var),
        total_fse_rel_sd_pct: Qty::new(100.0 * det::sqrt(total_fse_rel_var)),
        protocol_within_policy,
    })
}

// ============================================================================
// Nugget Split -> Protocol-vs-Infill Information Option (BD-284, E390, §12.3)
// ============================================================================

/// Information-gathering option proposed to Helm for EVSI pricing (`E390`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InformationOption {
    /// Additional infill drilling to reduce geological spacing uncertainty.
    InfillDrilling,
    /// Improve the sampling/preparation protocol (larger split mass, finer crush) because
    /// sampling variance dominates the variogram nugget (`E390`).
    ImproveSamplingProtocol,
}

/// Input to split the pairwise-relative-variogram nugget into sampling vs geological components.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NuggetSplitInput {
    /// Duplicate relative variance at composite support (`σ²_samp >= 0`).
    pub duplicate_rel_var_at_composite: Qty<RelativeVariance>,
    /// Pairwise-relative-variogram total nugget (`C_0 > 0`).
    pub variogram_relative_nugget: Qty<RelativeVariance>,
    /// Policy threshold share above which `ImproveSamplingProtocol` enters Helm's options (e.g. `0.50`).
    pub policy_share_threshold: Qty<Ratio>,
}

/// Output of the nugget split feeding Helm's EVSI options (`E390`, plan §12.3).
#[derive(Clone, Debug, PartialEq)]
pub struct NuggetSplitDecision {
    /// Sampling share of the total nugget (`σ²_samp / C_0`, in `[0, 1]`).
    pub sampling_share: Qty<Ratio>,
    /// Geological share of the total nugget (`1 - sampling_share`).
    pub geological_share: Qty<Ratio>,
    /// Implied geological nugget (`C_0 - σ²_samp >= 0`).
    pub geological_nugget: Qty<RelativeVariance>,
    /// Whether `sampling_share > policy_share_threshold`.
    pub sampling_dominates: bool,
    /// Candidate information options forwarded to Helm for equal-basis EVSI pricing.
    pub helm_options: Vec<InformationOption>,
}

/// Splits the pairwise-relative-variogram nugget into geological vs sampling variance (`BD-284`, `E390`).
///
/// Refuses (`FMINE-REF-104` `NonIdentifiable`) when duplicate variance exceeds the total variogram
/// nugget rather than clamping the geological nugget to zero.
pub fn evaluate_nugget_split(input: &NuggetSplitInput) -> Result<NuggetSplitDecision, QaqcError> {
    let dup_var = input.duplicate_rel_var_at_composite.value();
    let var_nugget = input.variogram_relative_nugget.value();
    let policy_share_threshold = input.policy_share_threshold.value();
    if !(dup_var.is_finite() && dup_var >= 0.0) {
        return Err(QaqcError::invalid(
            "nugget_split.duplicate_rel_var_at_composite",
            format!("must be >= 0, got {dup_var}"),
        ));
    }
    if !(var_nugget.is_finite() && var_nugget > 0.0) {
        return Err(QaqcError::invalid(
            "nugget_split.variogram_relative_nugget",
            format!("must be > 0, got {var_nugget}"),
        ));
    }
    if !(policy_share_threshold.is_finite()
        && policy_share_threshold > 0.0
        && policy_share_threshold < 1.0)
    {
        return Err(QaqcError::invalid(
            "nugget_split.policy_share_threshold",
            format!("must lie in (0, 1), got {policy_share_threshold}"),
        ));
    }
    if dup_var > var_nugget {
        return Err(QaqcError::NonIdentifiable {
            detail: format!(
                "composite duplicate relative variance ({dup_var}) exceeds pairwise-relative variogram nugget ({var_nugget}); geological nugget cannot be negative"
            ),
        });
    }

    let sampling_share = dup_var / var_nugget;
    let geological_nugget = var_nugget - dup_var;
    let geological_share = 1.0 - sampling_share;
    let sampling_dominates = sampling_share > policy_share_threshold;

    let helm_options = if sampling_dominates {
        vec![
            InformationOption::ImproveSamplingProtocol,
            InformationOption::InfillDrilling,
        ]
    } else {
        vec![InformationOption::InfillDrilling]
    };

    Ok(NuggetSplitDecision {
        sampling_share: Qty::new(sampling_share),
        geological_share: Qty::new(geological_share),
        geological_nugget: Qty::new(geological_nugget),
        sampling_dominates,
        helm_options,
    })
}
