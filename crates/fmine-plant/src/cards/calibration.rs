//! Determinism: BitwisePortable
//! Crucible K2 recovery calibration card over aligned lab-vs-plant monthly lot pairs
//! (`BD-289`, plan §17.3, `FACT E177`: Turquoise Ridge 71 BTAC-vs-plant monthly lots).
//!
//! Pure exact rational (`ExactQty`) and integer-square-root arithmetic with zero bare `f64`
//! parameters (L-6) and zero floating-point variance across ISAs. Expanding-window online
//! coverage is strictly causal (`0..t -> t`, `INV-008` / `INV-016` zero lookahead). Missing lab
//! lots are accounted for explicitly and never silently filled with zero.

use core::cmp::Ordering;
use std::collections::BTreeSet;

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::ExactQty;

/// Mandatory disclosure banner on every recovery calibration card (`INV-002`, `NL-8`).
pub const RECOVERY_CALIBRATION_NO_CLAIM: &str = "Historical lab-vs-plant recovery calibration card over explicitly supplied lot pairs. Strictly causal expanding-window coverage and bias describe the supplied lot sequence only; missing lab lots are counted and never imputed. This card does not classify a resource or reserve, authorize plant control, or guarantee transferability to untested ore domains.";

/// Status of one historical lot row in a lab-vs-plant comparison table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LotPairStatus {
    /// Both bench/lab and commercial plant recoveries are recorded (in percentage points `[0, 100]`).
    Paired {
        lab_recovery_pct: ExactQty,
        plant_recovery_pct: ExactQty,
        /// Optional printed `plant - lab` column from the source table, checked against rounding tolerance.
        printed_diff_pct_pts: Option<ExactQty>,
    },
    /// Lab test result is unavailable/missing (e.g., `"No Results Available"` / `"N/A"`).
    MissingLabResult {
        plant_recovery_pct: Option<ExactQty>,
        reason: String,
    },
}

/// One chronological lot observation (e.g., one monthly stockpile lot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabVsPlantLot {
    pub period_label: String,
    pub lot_id: String,
    pub status: LotPairStatus,
}

/// Policy parameters governing bias, outlier, rounding-audit, and causal coverage classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalibrationCardPolicy {
    /// Number of initial paired lots used to warm up the causal expanding-window estimator (`>= 2`).
    pub warmup_lots: usize,
    /// Half-width in percentage points for evaluating raw uncalibrated lab predictions (`> 0`).
    pub naive_half_width_pct_pts: ExactQty,
    /// Predictive interval half-width multiplier `z > 0` applied to `sqrt(s_t^2 * (1 + 1/t))`
    /// (e.g., `128155 / 100000` for nominal 80% normal coverage).
    pub calibrated_z_multiplier: ExactQty,
    /// Nominal target coverage fraction in `(0, 1]` (e.g., `80 / 100`).
    pub nominal_coverage_target: ExactQty,
    /// Acceptable shortfall below `nominal_coverage_target` before flagging `Overconfident` (`[0, 1]`).
    pub coverage_lower_tolerance: ExactQty,
    /// Maximum acceptable `|mean_bias| / sample_sd` before flagging `Biased` (`>= 0`).
    pub max_abs_standardized_bias: ExactQty,
    /// Symmetric outlier magnitude threshold in percentage points (e.g., `5` for `> +5` / `< -5`).
    pub outlier_threshold_pct_pts: ExactQty,
    /// Maximum allowed discrepancy between a table's printed `Difference` column and `plant - lab`
    /// (`>= 0`; e.g., `1 / 10` = `0.1` pct pt for single-decimal independently rounded columns).
    pub max_printed_diff_rounding_tolerance: ExactQty,
}

impl CalibrationCardPolicy {
    /// Standard 80%-coverage recovery calibration policy matching `E177` thresholds (`±5` pts,
    /// `0.1` pt printed-diff rounding tolerance, `z = 1.28155`, warmup = 10 lots).
    pub fn standard_80pct() -> Result<Self, Refusal> {
        Ok(Self {
            warmup_lots: 10,
            naive_half_width_pct_pts: ExactQty::from_integer(5),
            calibrated_z_multiplier: ExactQty::new(128_155, 100_000).map_err(units_err)?,
            nominal_coverage_target: ExactQty::new(80, 100).map_err(units_err)?,
            coverage_lower_tolerance: ExactQty::new(10, 100).map_err(units_err)?,
            max_abs_standardized_bias: ExactQty::new(25, 100).map_err(units_err)?,
            outlier_threshold_pct_pts: ExactQty::from_integer(5),
            max_printed_diff_rounding_tolerance: ExactQty::new(1, 10).map_err(units_err)?,
        })
    }

    fn validate(&self) -> Result<(), Refusal> {
        let zero = ExactQty::from_integer(0);
        let one = ExactQty::from_integer(1);
        if self.warmup_lots < 2 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "calibration warmup_lots must be >= 2 to define sample variance",
            ));
        }
        if self.naive_half_width_pct_pts.signum() <= 0
            || self.calibrated_z_multiplier.signum() <= 0
            || self.outlier_threshold_pct_pts.signum() <= 0
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "half-width, z-multiplier, and outlier threshold must be strictly positive",
            ));
        }
        if self.nominal_coverage_target.signum() <= 0
            || cmp_qty(self.nominal_coverage_target, one)? == Ordering::Greater
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "nominal_coverage_target must lie in (0, 1]",
            ));
        }
        if self.coverage_lower_tolerance.signum() < 0
            || cmp_qty(self.coverage_lower_tolerance, self.nominal_coverage_target)?
                != Ordering::Less
            || self.max_abs_standardized_bias.signum() < 0
            || cmp_qty(self.max_printed_diff_rounding_tolerance, zero)? == Ordering::Less
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "tolerances must be non-negative and coverage_lower_tolerance < nominal_coverage_target",
            ));
        }
        Ok(())
    }
}

/// Calibration health classification emitted by a [`RecoveryCalibrationCard`] (`BD-049`, `NL-8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryCalibrationFlag {
    Calibrated,
    Biased,
    Overconfident,
    BiasedAndOverconfident,
    Unscored,
}

impl RecoveryCalibrationFlag {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Calibrated => "calibrated",
            Self::Biased => "biased",
            Self::Overconfident => "overconfident",
            Self::BiasedAndOverconfident => "biased_and_overconfident",
            Self::Unscored => "unscored",
        }
    }

    fn tag(self) -> u8 {
        match self {
            Self::Calibrated => 1,
            Self::Biased => 2,
            Self::Overconfident => 3,
            Self::BiasedAndOverconfident => 4,
            Self::Unscored => 5,
        }
    }
}

/// One strictly causal expanding-window out-of-sample evaluation step (`0..t -> t`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineStepDiagnostic {
    pub lot_id: String,
    pub lab_recovery_pct: ExactQty,
    pub plant_recovery_pct: ExactQty,
    pub residual_pct_pts: ExactQty,
    /// Sample mean of `plant - lab` over prior paired lots `0..t` only.
    pub prior_mean_bias_pct_pts: ExactQty,
    /// `true` iff `|plant - lab| <= naive_half_width_pct_pts`.
    pub raw_lab_covered: bool,
    /// `true` iff `(plant - (lab + prior_mean_bias))^2 <= z^2 * s_prior^2 * (1 + 1/t)`.
    pub bias_corrected_covered: bool,
}

/// Complete deterministic recovery calibration card with bias, dispersion, outliers, and causal
/// coverage (`BD-289`, `E177`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryCalibrationCard {
    pub card_id: String,
    pub site: String,
    pub circuit: String,
    pub source_locator: String,
    pub source_sha256_hex: String,
    pub total_lots: usize,
    pub paired_count: usize,
    pub missing_lab_count: usize,
    /// Exact rational sample mean of `plant_recovery_pct - lab_recovery_pct` (percentage points).
    pub mean_bias_pct_pts: ExactQty,
    /// Exact rational unbiased sample variance `Σ(d_i - d̄)^2 / (n - 1)`.
    pub sample_variance_pct_pts_sq: ExactQty,
    /// Exact `10^-6`-scaled integer square root of `sample_variance_pct_pts_sq`.
    pub sample_sd_pct_pts: ExactQty,
    pub min_residual_pct_pts: ExactQty,
    pub max_residual_pct_pts: ExactQty,
    pub lots_strictly_above_threshold: usize,
    pub lots_strictly_below_neg_threshold: usize,
    /// Count of rows where the source's printed `Difference` column differed from `plant - lab`
    /// by a non-zero amount within `max_printed_diff_rounding_tolerance`.
    pub printed_diff_rounding_discrepancies: usize,
    pub scored_online_count: usize,
    pub raw_lab_covered_count: usize,
    pub raw_lab_coverage: ExactQty,
    pub bias_corrected_covered_count: usize,
    pub bias_corrected_coverage: ExactQty,
    pub raw_lab_flag: RecoveryCalibrationFlag,
    pub bias_corrected_flag: RecoveryCalibrationFlag,
    pub online_steps: Vec<OnlineStepDiagnostic>,
    pub no_claim: &'static str,
    pub card_digest: Digest32,
}

/// Parse a multi-page Markdown pipe table of lab-vs-plant monthly lots (`|Date|Lot|Lab|Plant|Diff|`)
/// beginning after `table_header_marker`.
///
/// Tolerates page-break headers/footers between continuation chunks and marks empty / `"No Results Available"`
/// / `"N/A"` lab entries explicitly as [`LotPairStatus::MissingLabResult`].
pub fn parse_markdown_lab_vs_plant_table(
    markdown: &str,
    table_header_marker: &str,
) -> Result<Vec<LabVsPlantLot>, Refusal> {
    if table_header_marker.trim().is_empty() {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "table_header_marker must be non-empty",
        ));
    }

    let mut in_table = false;
    let mut saw_first_lot = false;
    let mut lots = Vec::new();

    for (idx, raw_line) in markdown.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();
        if !in_table {
            if line.contains(table_header_marker) {
                in_table = true;
            }
            continue;
        }
        if is_page_break_line(line) {
            continue;
        }
        if !line.starts_with('|') {
            if saw_first_lot {
                break;
            }
            continue;
        }

        let trimmed_pipes = line.trim_matches('|');
        let cols: Vec<&str> = trimmed_pipes.split('|').map(str::trim).collect();
        // Skip header and Markdown divider rows.
        if !cols.is_empty()
            && (cols[0].contains("**")
                || cols[0].chars().all(|c| c == '-' || c == ':' || c == ' ')
                || cols.get(1).is_some_and(|c| c.contains("**")))
        {
            continue;
        }
        if cols.len() < 4 {
            return Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!(
                    "line {line_no}: expected >= 4 pipe columns in lab-vs-plant table, got {}",
                    cols.len()
                ),
            ));
        }

        let period_label = cols[0].to_string();
        let lot_id = cols[1].to_string();
        if period_label.is_empty() || lot_id.is_empty() {
            return Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                format!("line {line_no}: empty period or lot_id in lab-vs-plant table"),
            ));
        }

        let lab_raw = cols[2];
        let plant_raw = cols[3];
        let diff_raw = cols.get(4).copied().unwrap_or("");
        saw_first_lot = true;

        let lab_missing = lab_raw.is_empty()
            || lab_raw.eq_ignore_ascii_case("n/a")
            || lab_raw.to_ascii_lowercase().contains("no results");

        let status = if lab_missing {
            let plant_opt = if plant_raw.is_empty() || plant_raw.eq_ignore_ascii_case("n/a") {
                None
            } else {
                Some(parse_exact_pct(plant_raw, line_no, "plant")?)
            };
            let reason = if lab_raw.is_empty() {
                "blank_lab_cell".to_string()
            } else {
                lab_raw.to_string()
            };
            LotPairStatus::MissingLabResult {
                plant_recovery_pct: plant_opt,
                reason,
            }
        } else {
            let lab_recovery_pct = parse_exact_pct(lab_raw, line_no, "lab")?;
            let plant_recovery_pct = parse_exact_pct(plant_raw, line_no, "plant")?;
            let printed_diff_pct_pts =
                if diff_raw.is_empty() || diff_raw.eq_ignore_ascii_case("n/a") {
                    None
                } else {
                    Some(parse_exact_pct(diff_raw, line_no, "printed_diff")?)
                };
            LotPairStatus::Paired {
                lab_recovery_pct,
                plant_recovery_pct,
                printed_diff_pct_pts,
            }
        };

        lots.push(LabVsPlantLot {
            period_label,
            lot_id,
            status,
        });
    }

    if lots.is_empty() {
        return Err(Refusal::new(
            RefusalCode::NoClaimInDomain201,
            format!("no lot rows found after marker {table_header_marker:?}"),
        ));
    }
    Ok(lots)
}

/// Build and verify a deterministic [`RecoveryCalibrationCard`] from chronological lab-vs-plant lots.
#[allow(clippy::too_many_arguments)]
pub fn build_recovery_calibration_card(
    card_id: impl Into<String>,
    site: impl Into<String>,
    circuit: impl Into<String>,
    source_locator: impl Into<String>,
    source_sha256_hex: impl Into<String>,
    lots: &[LabVsPlantLot],
    policy: &CalibrationCardPolicy,
) -> Result<RecoveryCalibrationCard, Refusal> {
    let card_id = card_id.into();
    let site = site.into();
    let circuit = circuit.into();
    let source_locator = source_locator.into();
    let source_sha256_hex = source_sha256_hex.into();

    if card_id.trim().is_empty()
        || site.trim().is_empty()
        || circuit.trim().is_empty()
        || source_locator.trim().is_empty()
    {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "card_id, site, circuit, and source_locator must be non-empty",
        ));
    }
    if !is_lower_hex64(&source_sha256_hex) {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!("source_sha256_hex must be 64 lowercase hex chars, got {source_sha256_hex:?}"),
        ));
    }
    policy.validate()?;

    let zero = ExactQty::from_integer(0);
    let hundred = ExactQty::from_integer(100);
    let mut seen_lots = BTreeSet::new();
    let mut paired: Vec<(&str, ExactQty, ExactQty, ExactQty)> = Vec::new();
    let mut missing_lab_count = 0usize;
    let mut printed_diff_rounding_discrepancies = 0usize;

    for lot in lots {
        if lot.lot_id.trim().is_empty()
            || lot.period_label.trim().is_empty()
            || lot.lot_id != lot.lot_id.trim()
            || lot.period_label != lot.period_label.trim()
        {
            return Err(Refusal::new(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                "every lot must have non-empty, trimmed period_label and lot_id",
            ));
        }
        if !seen_lots.insert(lot.lot_id.as_str()) {
            return Err(Refusal::new(
                RefusalCode::FrozenRecordMutation507,
                format!("duplicate lot_id {:?}", lot.lot_id),
            ));
        }
        match &lot.status {
            LotPairStatus::MissingLabResult {
                plant_recovery_pct, ..
            } => {
                if let Some(p) = *plant_recovery_pct {
                    validate_pct_range("plant_recovery_pct", p, zero, hundred)?;
                }
                missing_lab_count += 1;
            }
            LotPairStatus::Paired {
                lab_recovery_pct,
                plant_recovery_pct,
                printed_diff_pct_pts,
            } => {
                validate_pct_range("lab_recovery_pct", *lab_recovery_pct, zero, hundred)?;
                validate_pct_range("plant_recovery_pct", *plant_recovery_pct, zero, hundred)?;
                let diff = plant_recovery_pct
                    .checked_sub(*lab_recovery_pct)
                    .map_err(units_err)?;
                if let Some(printed) = *printed_diff_pct_pts {
                    let gap = abs_qty(printed.checked_sub(diff).map_err(units_err)?)?;
                    if cmp_qty(gap, policy.max_printed_diff_rounding_tolerance)?
                        == Ordering::Greater
                    {
                        return Err(Refusal::new(
                            RefusalCode::FrozenRecordMutation507,
                            format!(
                                "lot {:?}: printed diff disagrees with plant - lab by {}/{} > tolerance {}/{}",
                                lot.lot_id,
                                gap.num(),
                                gap.den(),
                                policy.max_printed_diff_rounding_tolerance.num(),
                                policy.max_printed_diff_rounding_tolerance.den()
                            ),
                        ));
                    }
                    if gap.signum() > 0 {
                        printed_diff_rounding_discrepancies += 1;
                    }
                }
                paired.push((
                    lot.lot_id.as_str(),
                    *lab_recovery_pct,
                    *plant_recovery_pct,
                    diff,
                ));
            }
        }
    }

    let paired_count = paired.len();
    if paired_count < 2 {
        return Err(Refusal::new(
            RefusalCode::NoClaimInDomain201,
            format!(
                "need >= 2 paired lots to compute bias and sample variance, got {paired_count}"
            ),
        ));
    }

    // Exact sample mean, unbiased variance, min/max, and outlier counts.
    let mut sum_diff = zero;
    let mut min_res = paired[0].3;
    let mut max_res = paired[0].3;
    let neg_thresh = policy
        .outlier_threshold_pct_pts
        .checked_neg()
        .map_err(units_err)?;
    let mut above_cnt = 0usize;
    let mut below_cnt = 0usize;

    for &(_, _, _, d) in &paired {
        sum_diff = sum_diff.checked_add(d).map_err(units_err)?;
        if cmp_qty(d, min_res)? == Ordering::Less {
            min_res = d;
        }
        if cmp_qty(d, max_res)? == Ordering::Greater {
            max_res = d;
        }
        if cmp_qty(d, policy.outlier_threshold_pct_pts)? == Ordering::Greater {
            above_cnt += 1;
        }
        if cmp_qty(d, neg_thresh)? == Ordering::Less {
            below_cnt += 1;
        }
    }

    let n_qty = ExactQty::from_integer(paired_count as i128);
    let mean_bias_pct_pts = sum_diff.checked_div(n_qty).map_err(units_err)?;

    let mut sum_sq = zero;
    for &(_, _, _, d) in &paired {
        let centered = d.checked_sub(mean_bias_pct_pts).map_err(units_err)?;
        let sq = centered.checked_mul(centered).map_err(units_err)?;
        sum_sq = sum_sq.checked_add(sq).map_err(units_err)?;
    }
    let sample_variance_pct_pts_sq = sum_sq
        .checked_div(ExactQty::from_integer((paired_count - 1) as i128))
        .map_err(units_err)?;
    let sample_sd_pct_pts = exact_sqrt_micro(sample_variance_pct_pts_sq)?;

    // Strictly causal expanding-window online coverage (0..t predicts lot t).
    let z_sq = policy
        .calibrated_z_multiplier
        .checked_mul(policy.calibrated_z_multiplier)
        .map_err(units_err)?;
    let mut online_steps = Vec::new();
    let mut raw_covered_count = 0usize;
    let mut corr_covered_count = 0usize;
    let mut online_corr_errors: Vec<ExactQty> = Vec::new();

    if paired_count > policy.warmup_lots {
        for t in policy.warmup_lots..paired_count {
            let (lot_id, lab, plant, diff) = paired[t];
            let mut prior_sum = zero;
            for &(_, _, _, pd) in &paired[..t] {
                prior_sum = prior_sum.checked_add(pd).map_err(units_err)?;
            }
            let t_qty = ExactQty::from_integer(t as i128);
            let prior_mean = prior_sum.checked_div(t_qty).map_err(units_err)?;

            let mut prior_sq = zero;
            for &(_, _, _, pd) in &paired[..t] {
                let c = pd.checked_sub(prior_mean).map_err(units_err)?;
                prior_sq = prior_sq
                    .checked_add(c.checked_mul(c).map_err(units_err)?)
                    .map_err(units_err)?;
            }
            let prior_var = prior_sq
                .checked_div(ExactQty::from_integer((t - 1) as i128))
                .map_err(units_err)?;

            // Raw uncalibrated check: |plant - lab| <= naive_half_width.
            let raw_ok =
                cmp_qty(abs_qty(diff)?, policy.naive_half_width_pct_pts)? != Ordering::Greater;
            if raw_ok {
                raw_covered_count += 1;
            }

            // Bias-corrected causal prediction: lab + prior_mean, predictive variance = prior_var * (t + 1) / t.
            let corr_err = diff.checked_sub(prior_mean).map_err(units_err)?;
            // Quantize to 10^-6 pct-pt grid so summing across varying denominators 1..t never
            // triggers LCM growth overflow in i128 rational arithmetic.
            online_corr_errors.push(quantize_micro(corr_err)?);
            let corr_err_sq = corr_err.checked_mul(corr_err).map_err(units_err)?;
            let pred_factor = ExactQty::new((t + 1) as i128, t as i128).map_err(units_err)?;
            let pred_half_width_sq = z_sq
                .checked_mul(prior_var)
                .map_err(units_err)?
                .checked_mul(pred_factor)
                .map_err(units_err)?;
            let corr_ok = cmp_qty(corr_err_sq, pred_half_width_sq)? != Ordering::Greater;
            if corr_ok {
                corr_covered_count += 1;
            }

            online_steps.push(OnlineStepDiagnostic {
                lot_id: lot_id.to_string(),
                lab_recovery_pct: lab,
                plant_recovery_pct: plant,
                residual_pct_pts: diff,
                prior_mean_bias_pct_pts: prior_mean,
                raw_lab_covered: raw_ok,
                bias_corrected_covered: corr_ok,
            });
        }
    }

    let scored_online_count = online_steps.len();
    let (raw_lab_coverage, bias_corrected_coverage, raw_lab_flag, bias_corrected_flag) =
        if scored_online_count < 2 {
            let (raw_cov, corr_cov) = if scored_online_count == 0 {
                (zero, zero)
            } else {
                (
                    ExactQty::new(raw_covered_count as i128, scored_online_count as i128)
                        .map_err(units_err)?,
                    ExactQty::new(corr_covered_count as i128, scored_online_count as i128)
                        .map_err(units_err)?,
                )
            };
            (
                raw_cov,
                corr_cov,
                RecoveryCalibrationFlag::Unscored,
                RecoveryCalibrationFlag::Unscored,
            )
        } else {
            let raw_cov = ExactQty::new(raw_covered_count as i128, scored_online_count as i128)
                .map_err(units_err)?;
            let corr_cov = ExactQty::new(corr_covered_count as i128, scored_online_count as i128)
                .map_err(units_err)?;
            let min_cov = policy
                .nominal_coverage_target
                .checked_sub(policy.coverage_lower_tolerance)
                .map_err(units_err)?;

            let raw_biased = is_biased(
                mean_bias_pct_pts,
                sample_variance_pct_pts_sq,
                policy.max_abs_standardized_bias,
            )?;
            let raw_overconf = cmp_qty(raw_cov, min_cov)? == Ordering::Less;
            let raw_flag = classify_flag(raw_biased, raw_overconf);

            let (corr_mean, corr_var) = exact_mean_and_var(&online_corr_errors)?;
            let corr_biased = is_biased(corr_mean, corr_var, policy.max_abs_standardized_bias)?;
            let corr_overconf = cmp_qty(corr_cov, min_cov)? == Ordering::Less;
            let corr_flag = classify_flag(corr_biased, corr_overconf);

            (raw_cov, corr_cov, raw_flag, corr_flag)
        };

    // Canonical SHA-256 digest over card metadata, policy, full ordered lot sequence, summary
    // statistics, and online verdicts so distinct sequences can never collide on aggregate stats.
    let mut enc = Encoder::new_frame(*b"RCC1", 2);
    enc.put_str(&card_id);
    enc.put_str(&site);
    enc.put_str(&circuit);
    enc.put_str(&source_locator);
    enc.put_str(&source_sha256_hex);
    enc.put_u64(policy.warmup_lots as u64);
    put_qty(&mut enc, policy.naive_half_width_pct_pts);
    put_qty(&mut enc, policy.calibrated_z_multiplier);
    put_qty(&mut enc, policy.nominal_coverage_target);
    put_qty(&mut enc, policy.coverage_lower_tolerance);
    put_qty(&mut enc, policy.max_abs_standardized_bias);
    put_qty(&mut enc, policy.outlier_threshold_pct_pts);
    put_qty(&mut enc, policy.max_printed_diff_rounding_tolerance);
    enc.put_u64(lots.len() as u64);
    for lot in lots {
        enc.put_str(&lot.period_label);
        enc.put_str(&lot.lot_id);
        match &lot.status {
            LotPairStatus::Paired {
                lab_recovery_pct,
                plant_recovery_pct,
                printed_diff_pct_pts,
            } => {
                enc.put_u8(1);
                put_qty(&mut enc, *lab_recovery_pct);
                put_qty(&mut enc, *plant_recovery_pct);
                enc.put_u8(u8::from(printed_diff_pct_pts.is_some()));
                if let Some(d) = *printed_diff_pct_pts {
                    put_qty(&mut enc, d);
                }
            }
            LotPairStatus::MissingLabResult {
                plant_recovery_pct,
                reason,
            } => {
                enc.put_u8(2);
                enc.put_u8(u8::from(plant_recovery_pct.is_some()));
                if let Some(p) = *plant_recovery_pct {
                    put_qty(&mut enc, p);
                }
                enc.put_str(reason);
            }
        }
    }
    enc.put_u64(paired_count as u64);
    enc.put_u64(missing_lab_count as u64);
    put_qty(&mut enc, mean_bias_pct_pts);
    put_qty(&mut enc, sample_variance_pct_pts_sq);
    put_qty(&mut enc, sample_sd_pct_pts);
    put_qty(&mut enc, min_res);
    put_qty(&mut enc, max_res);
    enc.put_u64(above_cnt as u64);
    enc.put_u64(below_cnt as u64);
    enc.put_u64(printed_diff_rounding_discrepancies as u64);
    enc.put_u64(scored_online_count as u64);
    enc.put_u64(raw_covered_count as u64);
    enc.put_u64(corr_covered_count as u64);
    enc.put_u8(raw_lab_flag.tag());
    enc.put_u8(bias_corrected_flag.tag());
    let card_digest = sha256(&enc.finish());

    Ok(RecoveryCalibrationCard {
        card_id,
        site,
        circuit,
        source_locator,
        source_sha256_hex,
        total_lots: lots.len(),
        paired_count,
        missing_lab_count,
        mean_bias_pct_pts,
        sample_variance_pct_pts_sq,
        sample_sd_pct_pts,
        min_residual_pct_pts: min_res,
        max_residual_pct_pts: max_res,
        lots_strictly_above_threshold: above_cnt,
        lots_strictly_below_neg_threshold: below_cnt,
        printed_diff_rounding_discrepancies,
        scored_online_count,
        raw_lab_covered_count: raw_covered_count,
        raw_lab_coverage,
        bias_corrected_covered_count: corr_covered_count,
        bias_corrected_coverage,
        raw_lab_flag,
        bias_corrected_flag,
        online_steps,
        no_claim: RECOVERY_CALIBRATION_NO_CLAIM,
        card_digest,
    })
}

fn units_err(err: fmine_units::UnitsError) -> Refusal {
    Refusal::new(
        RefusalCode::OutsidePhysicalDomain109,
        format!("exact rational arithmetic error: {err}"),
    )
}

/// Overflow-free exact comparison of any two `ExactQty` values using 256-bit cross-multiplication.
fn cmp_qty(a: ExactQty, b: ExactQty) -> Result<Ordering, Refusal> {
    let sa = a.signum();
    let sb = b.signum();
    if sa != sb {
        return Ok(sa.cmp(&sb));
    }
    if sa == 0 {
        return Ok(Ordering::Equal);
    }
    let lhs = mul_wide_u128(a.num().unsigned_abs(), b.den().unsigned_abs());
    let rhs = mul_wide_u128(b.num().unsigned_abs(), a.den().unsigned_abs());
    let mag_ord = lhs.cmp(&rhs);
    Ok(if sa > 0 { mag_ord } else { mag_ord.reverse() })
}

fn mul_wide_u128(a: u128, b: u128) -> (u128, u128) {
    let mask = u128::from(u64::MAX);
    let a_lo = a & mask;
    let a_hi = a >> 64;
    let b_lo = b & mask;
    let b_hi = b >> 64;

    let lo_lo = a_lo * b_lo;
    let hi_lo = a_hi * b_lo;
    let lo_hi = a_lo * b_hi;
    let hi_hi = a_hi * b_hi;

    let mid1 = (lo_lo >> 64) + (hi_lo & mask) + (lo_hi & mask);
    let lo = (lo_lo & mask) | (mid1 << 64);
    let hi = hi_hi + (hi_lo >> 64) + (lo_hi >> 64) + (mid1 >> 64);
    (hi, lo)
}

fn is_page_break_line(line: &str) -> bool {
    if line.is_empty()
        || line.starts_with("<!--")
        || line.starts_with("Page ")
        || line.starts_with('#')
        || line.contains("Technical Report")
    {
        return true;
    }
    const MONTHS: [&str; 12] = [
        "January ",
        "February ",
        "March ",
        "April ",
        "May ",
        "June ",
        "July ",
        "August ",
        "September ",
        "October ",
        "November ",
        "December ",
    ];
    MONTHS.iter().any(|m| {
        line.strip_prefix(m).is_some_and(|rest| {
            rest.len() <= 12
                && rest.contains(',')
                && rest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b',' || b == b' ')
        })
    })
}

fn abs_qty(q: ExactQty) -> Result<ExactQty, Refusal> {
    if q.signum() < 0 {
        q.checked_neg().map_err(units_err)
    } else {
        Ok(q)
    }
}

fn validate_pct_range(
    field: &str,
    val: ExactQty,
    lo: ExactQty,
    hi: ExactQty,
) -> Result<(), Refusal> {
    if cmp_qty(val, lo)? == Ordering::Less || cmp_qty(val, hi)? == Ordering::Greater {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "{field} must lie in [0, 100]%, got {}/{}",
                val.num(),
                val.den()
            ),
        ));
    }
    Ok(())
}

fn is_lower_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn parse_exact_pct(raw: &str, line_no: usize, field: &str) -> Result<ExactQty, Refusal> {
    let cleaned = raw.trim().trim_end_matches('%').trim();
    ExactQty::from_decimal_str(cleaned).map_err(|err| {
        Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!("line {line_no}: invalid {field} decimal {raw:?}: {err}"),
        )
    })
}

fn exact_mean_and_var(vals: &[ExactQty]) -> Result<(ExactQty, ExactQty), Refusal> {
    let zero = ExactQty::from_integer(0);
    if vals.is_empty() {
        return Ok((zero, zero));
    }
    let mut sum = zero;
    for &v in vals {
        sum = sum.checked_add(v).map_err(units_err)?;
    }
    let mean = sum
        .checked_div(ExactQty::from_integer(vals.len() as i128))
        .map_err(units_err)?;
    if vals.len() < 2 {
        return Ok((mean, zero));
    }
    let mut sq = zero;
    for &v in vals {
        let c = v.checked_sub(mean).map_err(units_err)?;
        sq = sq
            .checked_add(c.checked_mul(c).map_err(units_err)?)
            .map_err(units_err)?;
    }
    let var = sq
        .checked_div(ExactQty::from_integer((vals.len() - 1) as i128))
        .map_err(units_err)?;
    Ok((mean, var))
}

/// Exact test `mean_bias^2 > limit^2 * variance` (equivalent to `|mean_bias / sd| > limit`
/// with zero floating point; if `variance == 0`, any non-zero bias flags `true`).
fn is_biased(mean: ExactQty, variance: ExactQty, limit: ExactQty) -> Result<bool, Refusal> {
    if variance.signum() == 0 {
        return Ok(mean.signum() != 0);
    }
    let mean_sq = mean.checked_mul(mean).map_err(units_err)?;
    let lim_sq_var = limit
        .checked_mul(limit)
        .map_err(units_err)?
        .checked_mul(variance)
        .map_err(units_err)?;
    Ok(cmp_qty(mean_sq, lim_sq_var)? == Ordering::Greater)
}

fn classify_flag(biased: bool, overconfident: bool) -> RecoveryCalibrationFlag {
    match (biased, overconfident) {
        (false, false) => RecoveryCalibrationFlag::Calibrated,
        (true, false) => RecoveryCalibrationFlag::Biased,
        (false, true) => RecoveryCalibrationFlag::Overconfident,
        (true, true) => RecoveryCalibrationFlag::BiasedAndOverconfident,
    }
}

/// Compute `floor(sqrt(var) * 10^6) / 10^6` using exact `u128` arithmetic (zero floating point).
fn exact_sqrt_micro(var: ExactQty) -> Result<ExactQty, Refusal> {
    if var.signum() < 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "variance cannot be negative",
        ));
    }
    if var.signum() == 0 {
        return Ok(ExactQty::from_integer(0));
    }
    let scale: u128 = 1_000_000_000_000; // (10^6)^2
    let num = var.num() as u128;
    let den = var.den() as u128;
    let scaled = if let Some(prod) = num.checked_mul(scale) {
        prod / den
    } else {
        // Split off the integral part, then divide the wide scaled remainder by comparison.
        let q = num / den;
        let r = num % den;
        let hi = q.checked_mul(scale).ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "variance too large for micro sqrt",
            )
        })?;
        let numerator = mul_wide_u128(r, scale);
        let mut lower = 0;
        let mut upper = scale;
        while lower < upper {
            let candidate = lower + (upper - lower).div_ceil(2);
            if mul_wide_u128(candidate, den) <= numerator {
                lower = candidate;
            } else {
                upper = candidate - 1;
            }
        }
        hi.checked_add(lower).ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "variance too large for micro sqrt",
            )
        })?
    };
    let root = isqrt_u128(scaled);
    ExactQty::new(root as i128, 1_000_000).map_err(units_err)
}

/// Round an `ExactQty` half-away-from-zero onto the `10^-6` rational grid to bound LCM growth
/// across expanding-window out-of-sample residuals.
fn quantize_micro(q: ExactQty) -> Result<ExactQty, Refusal> {
    const MICRO: i128 = 1_000_000;
    let neg = q.signum() < 0;
    let abs_num = q.num().unsigned_abs();
    let den = q.den().unsigned_abs();
    let q_int = abs_num / den;
    let r = abs_num % den;
    let mut r_s = r;
    let mut d_s = den;
    while r_s.checked_mul(MICRO as u128).is_none() && d_s > 1 {
        r_s >>= 1;
        d_s >>= 1;
    }
    let scaled_rem = r_s.saturating_mul(MICRO as u128);
    let frac = scaled_rem / d_s.max(1);
    let rem2 = scaled_rem % d_s.max(1);
    let round_up = u128::from(rem2.saturating_mul(2) >= d_s.max(1));
    let total_micro = q_int
        .checked_mul(MICRO as u128)
        .and_then(|v| v.checked_add(frac))
        .and_then(|v| v.checked_add(round_up))
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "quantize_micro overflow",
            )
        })?;
    let signed = i128::try_from(total_micro).map_err(|_| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "quantize_micro signed overflow",
        )
    })?;
    ExactQty::new(if neg { -signed } else { signed }, MICRO).map_err(units_err)
}

fn isqrt_u128(n: u128) -> u128 {
    if n < 2 {
        return n;
    }
    let mut x = 1_u128 << ((128 - n.leading_zeros()).div_ceil(2));
    loop {
        let next = (x + n / x) / 2;
        if next >= x {
            return x;
        }
        x = next;
    }
}

fn put_qty(enc: &mut Encoder, q: ExactQty) {
    enc.put_i128(q.num());
    enc.put_i128(q.den());
}

include!("../../../xtask/testdata/plant_cards_calibration_unit_tests.rs");
