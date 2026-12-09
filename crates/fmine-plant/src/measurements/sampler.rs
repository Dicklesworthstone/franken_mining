//! DESIGN: AMIRA P754 sampler bias, per-stream precision models, anytime-valid `eproc`
//! sampler/weightometer drift monitoring, and check-in/check-out MCF accounting
//! (plan §17.5, BD-178; E210, E239, C3 §3.12).
//! Determinism: BitwisePortable

use fmine_core::codec::Encoder;
use fmine_core::det;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::eproc::BettingEProcess;
use fmine_units::Qty;

/// Marker for an AMIRA P754 coverage multiplier (`k = 2.0` or `1.96`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoverageMultiplier;

/// Marker for dimensionless relative SD, precision, or relative bias fraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelativePrecision;

/// Marker for a dimensionless variance share in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VarianceShare;

/// Marker for a paired or drift-checked sampled measurand scalar (one declared basis).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampledMeasurand;

/// Marker for a statistical Type-I error budget / significance level `alpha` in `(0, 1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignificanceLevel;

/// Marker for a dimensionless standardized drift z-score.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZScore;

/// Marker for a probability integral transform (PIT) quantile in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PitValue;

/// Marker for an anytime-valid betting e-process wealth or Ville threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EProcessWealth;

/// Marker for plant throughput capacity in million tonnes per annum (`Mtpa`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThroughputMtpa;

/// Marker for check-in/check-out accounted fine metal mass (on one declared unit basis).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountedMetal;

/// Marker for a dimensionless Mine Call Factor (MCF) ratio or unaccounted gain fraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McfRatio;

/// Source-bound additive bias audit with a joint sampler/reference covariance.
pub mod correlated;

type SamplerResult<T> = std::result::Result<T, Refusal>;

/// Maximum paired observations or sequential drift steps admitted per evaluation.
pub const MAX_SAMPLER_OBSERVATIONS: usize = 100_000;

/// Maximum streams in a single P754 precision audit batch.
pub const MAX_PRECISION_STREAMS: usize = 256;

fn err(code: RefusalCode, what: impl Into<String>) -> Refusal {
    Refusal::new(code, format!("p754 sampler model: {}", what.into()))
}

fn check_label(raw: &str, field: &str) -> SamplerResult<()> {
    if raw.is_empty() || raw.trim() != raw || raw.len() > 128 || raw.chars().any(char::is_control) {
        return Err(err(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!("{field} must be a trimmed non-empty label of at most 128 non-control bytes"),
        ));
    }
    Ok(())
}

fn check_nonneg_finite(v: f64, field: &str) -> SamplerResult<()> {
    if !v.is_finite() || v < 0.0 {
        return Err(err(
            RefusalCode::OutsidePhysicalDomain109,
            format!("{field} ({v}) must be finite and nonnegative"),
        ));
    }
    Ok(())
}

fn check_pos_finite(v: f64, field: &str) -> SamplerResult<()> {
    if !v.is_finite() || v <= 0.0 {
        return Err(err(
            RefusalCode::OutsidePhysicalDomain109,
            format!("{field} ({v}) must be finite and strictly positive"),
        ));
    }
    Ok(())
}

/// Coverage multiplier mapping 1-sigma relative SD to AMIRA P754 stated relative precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum P754CoverageFactor {
    /// AMIRA P754 engineering 95% convention (`k = 2.0`).
    TwoSigma,
    /// Asymptotic two-sided normal 95% quantile (`k = 1.959963984540054`).
    Normal95,
}

impl P754CoverageFactor {
    /// Multiplier `k` applied to combined 1-sigma relative SD.
    #[must_use]
    pub const fn multiplier(self) -> Qty<CoverageMultiplier> {
        match self {
            Self::TwoSigma => Qty::new(2.0),
            Self::Normal95 => Qty::new(1.959_963_984_540_054),
        }
    }

    /// Canonical tag for serialization and digest binding.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TwoSigma => "two_sigma",
            Self::Normal95 => "normal_95",
        }
    }
}

/// Per-stream AMIRA P754 measurement error budget and site policy target (`BD-178`, §17.5).
#[derive(Debug, Clone, PartialEq)]
pub struct StreamPrecisionSpec {
    pub stream_id: String,
    pub measurand: String,
    /// 1-sigma relative mass-measurement SD (weightometer / flowmeter / density), fraction >= 0.
    pub mass_rel_sd: Qty<RelativePrecision>,
    /// 1-sigma relative primary/secondary sampling SD (Gy fundamental + grouping/segregation), fraction >= 0.
    pub sampling_rel_sd: Qty<RelativePrecision>,
    /// 1-sigma relative sample-preparation SD (crushing/splitting/pulverizing), fraction >= 0.
    pub prep_rel_sd: Qty<RelativePrecision>,
    /// 1-sigma relative analytical assay SD, fraction >= 0.
    pub analytical_rel_sd: Qty<RelativePrecision>,
    /// Site P754 policy target relative precision (e.g. `0.02` for +/-2% at the chosen coverage factor).
    pub target_rel_precision: Qty<RelativePrecision>,
    /// Coverage factor converting combined 1-sigma SD into stated relative precision.
    pub coverage_factor: P754CoverageFactor,
}

/// Dominant variance component in a stream's P754 relative error budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrecisionComponent {
    MassMeasurement,
    Sampling,
    Preparation,
    Analytical,
    ZeroVariance,
}

/// Evaluated AMIRA P754 precision audit against site policy target (`BD-178`, §17.5).
#[derive(Debug, Clone, PartialEq)]
pub struct StreamPrecisionReport {
    pub stream_id: String,
    pub measurand: String,
    pub combined_rel_sd: Qty<RelativePrecision>,
    pub achieved_rel_precision: Qty<RelativePrecision>,
    pub target_rel_precision: Qty<RelativePrecision>,
    pub meets_target: bool,
    /// Nonnegative excess `max(0, achieved - target)`; positive gaps flag a VOI upgrade candidate.
    pub precision_gap: Qty<RelativePrecision>,
    /// True when achieved precision exceeds the site's P754 policy target (§17.5 / §20.6 VOI candidate).
    pub voi_candidate: bool,
    pub mass_variance_share: Qty<VarianceShare>,
    pub sampling_variance_share: Qty<VarianceShare>,
    pub prep_variance_share: Qty<VarianceShare>,
    pub analytical_variance_share: Qty<VarianceShare>,
    pub dominant_component: PrecisionComponent,
    pub digest_hex: String,
}

/// Evaluate a stream's AMIRA P754 combined relative precision against its site policy target (`BD-178`).
pub fn evaluate_stream_precision(
    spec: &StreamPrecisionSpec,
) -> SamplerResult<StreamPrecisionReport> {
    check_label(&spec.stream_id, "stream_id")?;
    check_label(&spec.measurand, "measurand")?;
    let mass_sd = spec.mass_rel_sd.value();
    let sampling_sd = spec.sampling_rel_sd.value();
    let prep_sd = spec.prep_rel_sd.value();
    let analytical_sd = spec.analytical_rel_sd.value();
    let target_prec = spec.target_rel_precision.value();
    check_nonneg_finite(mass_sd, "mass_rel_sd")?;
    check_nonneg_finite(sampling_sd, "sampling_rel_sd")?;
    check_nonneg_finite(prep_sd, "prep_rel_sd")?;
    check_nonneg_finite(analytical_sd, "analytical_rel_sd")?;
    check_pos_finite(target_prec, "target_rel_precision")?;

    let v_mass = mass_sd * mass_sd;
    let v_samp = sampling_sd * sampling_sd;
    let v_prep = prep_sd * prep_sd;
    let v_anal = analytical_sd * analytical_sd;
    let total_var = v_mass + v_samp + v_prep + v_anal;
    if !total_var.is_finite() {
        return Err(err(
            RefusalCode::NumericalCertificateFailed207,
            "combined relative variance overflowed binary64",
        ));
    }

    let combined_rel_sd = det::sqrt(total_var);
    let achieved_rel_precision = spec.coverage_factor.multiplier().value() * combined_rel_sd;
    if !achieved_rel_precision.is_finite() {
        return Err(err(
            RefusalCode::NumericalCertificateFailed207,
            "achieved relative precision overflowed binary64",
        ));
    }

    let (mass_share, samp_share, prep_share, anal_share, dominant) = if total_var > 0.0 {
        let shares = [
            (PrecisionComponent::MassMeasurement, v_mass / total_var),
            (PrecisionComponent::Sampling, v_samp / total_var),
            (PrecisionComponent::Preparation, v_prep / total_var),
            (PrecisionComponent::Analytical, v_anal / total_var),
        ];
        let mut best_comp = shares[0].0;
        let mut best_val = shares[0].1;
        for &(c, s) in &shares[1..] {
            if s > best_val {
                best_comp = c;
                best_val = s;
            }
        }
        (
            shares[0].1,
            shares[1].1,
            shares[2].1,
            shares[3].1,
            best_comp,
        )
    } else {
        (0.0, 0.0, 0.0, 0.0, PrecisionComponent::ZeroVariance)
    };

    let meets_target = achieved_rel_precision <= target_prec;
    let precision_gap = if meets_target {
        0.0
    } else {
        achieved_rel_precision - target_prec
    };
    let voi_candidate = !meets_target;

    let mut enc = Encoder::new_frame(*b"P754", 1);
    enc.put_str(&spec.stream_id);
    enc.put_str(&spec.measurand);
    enc.put_str(spec.coverage_factor.as_str());
    enc.put_u64(combined_rel_sd.to_bits());
    enc.put_u64(achieved_rel_precision.to_bits());
    enc.put_u64(target_prec.to_bits());
    enc.put_u8(u8::from(meets_target));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(StreamPrecisionReport {
        stream_id: spec.stream_id.clone(),
        measurand: spec.measurand.clone(),
        combined_rel_sd: Qty::new(combined_rel_sd),
        achieved_rel_precision: Qty::new(achieved_rel_precision),
        target_rel_precision: spec.target_rel_precision,
        meets_target,
        precision_gap: Qty::new(precision_gap),
        voi_candidate,
        mass_variance_share: Qty::new(mass_share),
        sampling_variance_share: Qty::new(samp_share),
        prep_variance_share: Qty::new(prep_share),
        analytical_variance_share: Qty::new(anal_share),
        dominant_component: dominant,
        digest_hex,
    })
}

/// One paired sampler bias test observation: routine sampler reading vs reference (e.g., stopped belt).
#[derive(Debug, Clone, PartialEq)]
pub struct SamplerBiasPair {
    pub pair_id: String,
    pub routine_value: Qty<SampledMeasurand>,
    pub reference_value: Qty<SampledMeasurand>,
}

/// Request for paired sampler bias and empirical precision evaluation (`BD-178`).
#[derive(Debug, Clone, PartialEq)]
pub struct SamplerBiasTestRequest {
    pub sampler_id: String,
    pub measurand: String,
    /// Two-sided significance level `alpha` in `(0, 1)` (e.g., `0.05` -> 95% confidence interval).
    pub alpha: Qty<SignificanceLevel>,
    pub pairs: Vec<SamplerBiasPair>,
}

/// Exact empirical paired bias and relative precision report (`BD-178`).
#[derive(Debug, Clone, PartialEq)]
pub struct SamplerBiasReport {
    pub sampler_id: String,
    pub measurand: String,
    pub pair_count: usize,
    /// Sample mean of `(routine_i - reference_i) / reference_i`.
    pub mean_rel_bias: Qty<RelativePrecision>,
    /// Unbiased sample SD of per-pair relative differences (`ddof = 1`).
    pub rel_diff_sd: Qty<RelativePrecision>,
    /// Standard error of `mean_rel_bias` (`rel_diff_sd / sqrt(n)`).
    pub mean_bias_se: Qty<RelativePrecision>,
    /// Two-sided `(1 - alpha)` normal confidence interval on `mean_rel_bias`.
    pub bias_ci_lower: Qty<RelativePrecision>,
    pub bias_ci_upper: Qty<RelativePrecision>,
    /// True iff `[bias_ci_lower, bias_ci_upper]` excludes `0.0`.
    pub bias_detected: bool,
    /// True whenever a statistically significant bias is detected (requires investigation, never silent clamping).
    pub opens_investigation_case: bool,
    pub digest_hex: String,
}

/// Evaluate empirical relative bias and pair dispersion from paired routine-vs-reference samples (`BD-178`).
pub fn evaluate_paired_sampler_bias(
    request: &SamplerBiasTestRequest,
) -> SamplerResult<SamplerBiasReport> {
    check_label(&request.sampler_id, "sampler_id")?;
    check_label(&request.measurand, "measurand")?;
    let alpha = request.alpha.value();
    if !alpha.is_finite() || alpha <= 0.0 || alpha >= 1.0 {
        return Err(err(
            RefusalCode::OutsidePhysicalDomain109,
            format!("alpha ({alpha}) must be finite and in (0, 1)"),
        ));
    }
    if request.pairs.len() < 2 || request.pairs.len() > MAX_SAMPLER_OBSERVATIONS {
        return Err(err(
            RefusalCode::NotObservable202,
            format!(
                "paired sampler bias test requires 2..={MAX_SAMPLER_OBSERVATIONS} pairs, got {}",
                request.pairs.len()
            ),
        ));
    }

    let mut seen_pairs = std::collections::BTreeSet::new();
    let mut rel_diffs = Vec::with_capacity(request.pairs.len());
    for pair in &request.pairs {
        check_label(&pair.pair_id, "pair_id")?;
        if !seen_pairs.insert(pair.pair_id.as_str()) {
            return Err(err(
                RefusalCode::BasisMismatch105,
                format!("duplicate sampler bias pair_id '{}'", pair.pair_id),
            ));
        }
        let routine = pair.routine_value.value();
        let reference = pair.reference_value.value();
        check_nonneg_finite(routine, "routine_value")?;
        check_pos_finite(reference, "reference_value")?;
        let d = (routine - reference) / reference;
        if !d.is_finite() {
            return Err(err(
                RefusalCode::NumericalCertificateFailed207,
                format!("non-finite relative difference on pair {}", pair.pair_id),
            ));
        }
        rel_diffs.push(d);
    }

    let n = rel_diffs.len() as f64;
    let mean_rel_bias = rel_diffs.iter().sum::<f64>() / n;
    let ss: f64 = rel_diffs
        .iter()
        .map(|&d| {
            let delta = d - mean_rel_bias;
            delta * delta
        })
        .sum();
    if !ss.is_finite() {
        return Err(err(
            RefusalCode::NumericalCertificateFailed207,
            "sum of squared relative differences overflowed binary64",
        ));
    }
    let rel_diff_sd = det::sqrt(ss / (n - 1.0));
    let mean_bias_se = rel_diff_sd / det::sqrt(n);
    let z_crit = det::norm_ppf(1.0 - alpha * 0.5);
    let half_width = z_crit * mean_bias_se;
    let bias_ci_lower = mean_rel_bias - half_width;
    let bias_ci_upper = mean_rel_bias + half_width;
    let bias_detected = bias_ci_lower > 0.0 || bias_ci_upper < 0.0;

    let mut enc = Encoder::new_frame(*b"SBIA", 1);
    enc.put_str(&request.sampler_id);
    enc.put_str(&request.measurand);
    enc.put_u64(request.pairs.len() as u64);
    enc.put_u64(alpha.to_bits());
    enc.put_u64(mean_rel_bias.to_bits());
    enc.put_u64(rel_diff_sd.to_bits());
    enc.put_u8(u8::from(bias_detected));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(SamplerBiasReport {
        sampler_id: request.sampler_id.clone(),
        measurand: request.measurand.clone(),
        pair_count: request.pairs.len(),
        mean_rel_bias: Qty::new(mean_rel_bias),
        rel_diff_sd: Qty::new(rel_diff_sd),
        mean_bias_se: Qty::new(mean_bias_se),
        bias_ci_lower: Qty::new(bias_ci_lower),
        bias_ci_upper: Qty::new(bias_ci_upper),
        bias_detected,
        opens_investigation_case: bias_detected,
        digest_hex,
    })
}

/// One sequential check observation feeding a sampler or weightometer `eproc` drift monitor (§17.5).
#[derive(Debug, Clone, PartialEq)]
pub struct DriftCheckObservation {
    pub period_label: String,
    pub observed_value: Qty<SampledMeasurand>,
    pub expected_value: Qty<SampledMeasurand>,
    /// Expected 1-sigma measurement residual SD under the null (strictly positive).
    pub expected_sd: Qty<SampledMeasurand>,
}

/// Configuration for running an anytime-valid `BettingEProcess` drift monitor on a sampler or weightometer.
#[derive(Debug, Clone, PartialEq)]
pub struct SamplerDriftRequest {
    pub instrument_id: String,
    /// Anytime-valid Type-I error budget `alpha` in `(0, 1)` (Ville threshold `1 / alpha`).
    pub alpha: Qty<SignificanceLevel>,
    pub observations: Vec<DriftCheckObservation>,
}

/// Per-step audit record emitted by the sampler drift monitor (measurements are never dropped).
#[derive(Debug, Clone, PartialEq)]
pub struct DriftStepRecord {
    pub step_index: usize,
    pub period_label: String,
    pub z_score: Qty<ZScore>,
    pub pit_u: Qty<PitValue>,
    pub wealth: Qty<EProcessWealth>,
    pub max_wealth: Qty<EProcessWealth>,
    pub alarm_active: bool,
}

/// Anytime-valid `eproc` drift-monitor report for one sampler or weightometer (`BD-178`, §17.5).
#[derive(Debug, Clone, PartialEq)]
pub struct SamplerDriftReport {
    pub instrument_id: String,
    pub alpha: Qty<SignificanceLevel>,
    pub ville_threshold: Qty<EProcessWealth>,
    pub total_observations: usize,
    pub final_wealth: Qty<EProcessWealth>,
    pub max_wealth: Qty<EProcessWealth>,
    pub alarm_triggered: bool,
    pub first_alarm_step: Option<usize>,
    /// Per plan §17.5: any failed drift test opens an `InvestigationCase` (never silently dropped).
    pub opens_investigation_case: bool,
    pub steps: Vec<DriftStepRecord>,
    pub digest_hex: String,
}

/// Run an anytime-valid PIT `BettingEProcess` drift monitor on sequential sampler/weightometer checks.
pub fn run_sampler_drift_monitor(
    request: &SamplerDriftRequest,
) -> SamplerResult<SamplerDriftReport> {
    check_label(&request.instrument_id, "instrument_id")?;
    if request.observations.is_empty() || request.observations.len() > MAX_SAMPLER_OBSERVATIONS {
        return Err(err(
            RefusalCode::NotObservable202,
            format!(
                "drift monitor requires 1..={MAX_SAMPLER_OBSERVATIONS} observations, got {}",
                request.observations.len()
            ),
        ));
    }

    let alpha = request.alpha.value();
    let mut eproc = BettingEProcess::new(0.5, alpha).map_err(|e| {
        err(
            RefusalCode::OutsidePhysicalDomain109,
            format!("invalid e-process parameters: {e}"),
        )
    })?;

    let mut steps = Vec::with_capacity(request.observations.len());
    let mut first_alarm_step: Option<usize> = None;

    for (idx, obs) in request.observations.iter().enumerate() {
        check_label(&obs.period_label, "period_label")?;
        let observed = obs.observed_value.value();
        let expected = obs.expected_value.value();
        let expected_sd = obs.expected_sd.value();
        if !observed.is_finite() || !expected.is_finite() {
            return Err(err(
                RefusalCode::OutsidePhysicalDomain109,
                format!("non-finite observation or expected value at step {idx}"),
            ));
        }
        check_pos_finite(expected_sd, "expected_sd")?;

        let z = (observed - expected) / expected_sd;
        if !z.is_finite() {
            return Err(err(
                RefusalCode::NumericalCertificateFailed207,
                format!("non-finite standardized residual at step {idx}"),
            ));
        }
        let u = det::norm_cdf(z);
        let wealth = eproc.observe(u).map_err(|e| {
            err(
                RefusalCode::NumericalCertificateFailed207,
                format!("e-process update failed at step {idx}: {e}"),
            )
        })?;
        if !wealth.is_finite() || !eproc.max_wealth.is_finite() {
            return Err(err(
                RefusalCode::NumericalCertificateFailed207,
                format!("e-process wealth overflowed binary64 at step {idx}"),
            ));
        }
        let alarm_active = eproc.rejected_null();
        if alarm_active && first_alarm_step.is_none() {
            first_alarm_step = Some(idx);
        }
        steps.push(DriftStepRecord {
            step_index: idx,
            period_label: obs.period_label.clone(),
            z_score: Qty::new(z),
            pit_u: Qty::new(u),
            wealth: Qty::new(wealth),
            max_wealth: Qty::new(eproc.max_wealth),
            alarm_active,
        });
    }

    let alarm_triggered = eproc.rejected_null();
    let mut enc = Encoder::new_frame(*b"SDRF", 1);
    enc.put_str(&request.instrument_id);
    enc.put_u64(alpha.to_bits());
    enc.put_u64(steps.len() as u64);
    enc.put_u64(eproc.wealth.to_bits());
    enc.put_u64(eproc.max_wealth.to_bits());
    enc.put_u8(u8::from(alarm_triggered));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(SamplerDriftReport {
        instrument_id: request.instrument_id.clone(),
        alpha: request.alpha,
        ville_threshold: Qty::new(eproc.threshold()),
        total_observations: steps.len(),
        final_wealth: Qty::new(eproc.wealth),
        max_wealth: Qty::new(eproc.max_wealth),
        alarm_triggered,
        first_alarm_step,
        opens_investigation_case: alarm_triggered,
        steps,
        digest_hex,
    })
}

/// Plant capacity stored as distinct nameplate vs demonstrated figures (plan §17.5, E239).
#[derive(Debug, Clone, PartialEq)]
pub struct PlantCapacityRecord {
    pub site_id: String,
    /// Original design/nameplate throughput capacity in Mtpa (strictly positive).
    pub nameplate_mtpa: Qty<ThroughputMtpa>,
    /// Demonstrated sustained throughput capacity in Mtpa (strictly positive).
    pub demonstrated_mtpa: Qty<ThroughputMtpa>,
    /// Optional operating target capacity in Mtpa.
    pub target_mtpa: Option<Qty<ThroughputMtpa>>,
    /// Optional demonstrated peak capacity in Mtpa.
    pub peak_mtpa: Option<Qty<ThroughputMtpa>>,
}

/// Site AMIRA P754 training status recorded as a neutral assurance-scoring input (Loulo C3 §3.12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum P754TrainingStatus {
    FormalTrainingCompleted,
    /// Applied in practice without formal P754 certification (assurance input, not a personnel finding).
    AppliedWithoutFormalTraining,
    NotAssessed,
}

/// Input for AMIRA P754 check-in vs check-out MCF accounting (plan §17.5; E210, C3 §3.12).
#[derive(Debug, Clone, PartialEq)]
pub struct McfCheckInOutInput {
    pub site_id: String,
    pub period_label: String,
    /// Check-in contained metal fed to the plant (positive physical mass, e.g., troy oz or kg).
    pub check_in_feed_metal: Qty<AccountedMetal>,
    /// Check-out accounted metal (produced + tails + inventory delta; positive physical mass).
    pub check_out_accounted_metal: Qty<AccountedMetal>,
    /// Produced/poured fine metal (positive physical mass).
    pub produced_metal: Qty<AccountedMetal>,
    /// Identifier of the primary plant-feed tonnage flowmeter/weightometer.
    pub plant_feed_flowmeter_id: String,
    /// Identifier of the flowmeter/weightometer used in the tonnage MCF denominator.
    pub tonnage_mcf_flowmeter_id: String,
    /// Separate nameplate vs demonstrated capacity record (E239).
    pub capacity: PlantCapacityRecord,
    /// P754 training status for neutral metal-accounting assurance scoring (C3 §3.12).
    pub p754_training: P754TrainingStatus,
}

/// Separate check-in and check-out MCF report with unaccounted gain and flowmeter-blindness flag.
#[derive(Debug, Clone, PartialEq)]
pub struct McfCheckInOutReport {
    pub site_id: String,
    pub period_label: String,
    /// `produced_metal / check_in_feed_metal` (check-in basis).
    pub mcf_in: Qty<McfRatio>,
    /// `produced_metal / check_out_accounted_metal` (check-out basis).
    pub mcf_out: Qty<McfRatio>,
    /// `(check_out_accounted_metal - check_in_feed_metal) / check_in_feed_metal` (E210: Kibali `+0.026`).
    pub unaccounted_gain_fraction: Qty<McfRatio>,
    /// True when tonnage MCF reuses the same flowmeter as plant feed (cannot detect flowmeter bias; Loulo C3 §3.12).
    pub shared_flowmeter_bias_blind: bool,
    pub flowmeter_warning: Option<String>,
    pub capacity: PlantCapacityRecord,
    pub p754_training: P754TrainingStatus,
    pub digest_hex: String,
}

/// Evaluate separate check-in and check-out MCF figures, unaccounted gain, and flowmeter-bias blindness (§17.5).
pub fn evaluate_mcf_check_in_out(input: &McfCheckInOutInput) -> SamplerResult<McfCheckInOutReport> {
    check_label(&input.site_id, "site_id")?;
    check_label(&input.period_label, "period_label")?;
    check_label(&input.plant_feed_flowmeter_id, "plant_feed_flowmeter_id")?;
    check_label(&input.tonnage_mcf_flowmeter_id, "tonnage_mcf_flowmeter_id")?;
    check_label(&input.capacity.site_id, "capacity.site_id")?;
    if input.capacity.site_id != input.site_id {
        return Err(err(
            RefusalCode::SupportMismatch102,
            "capacity.site_id does not match MCF input site_id",
        ));
    }
    let check_in = input.check_in_feed_metal.value();
    let check_out = input.check_out_accounted_metal.value();
    let produced = input.produced_metal.value();
    let nameplate = input.capacity.nameplate_mtpa.value();
    let demonstrated = input.capacity.demonstrated_mtpa.value();
    check_pos_finite(check_in, "check_in_feed_metal")?;
    check_pos_finite(check_out, "check_out_accounted_metal")?;
    check_pos_finite(produced, "produced_metal")?;
    check_pos_finite(nameplate, "capacity.nameplate_mtpa")?;
    check_pos_finite(demonstrated, "capacity.demonstrated_mtpa")?;
    if let Some(t) = input.capacity.target_mtpa {
        check_pos_finite(t.value(), "capacity.target_mtpa")?;
    }
    if let Some(p) = input.capacity.peak_mtpa {
        check_pos_finite(p.value(), "capacity.peak_mtpa")?;
    }

    let mcf_in = produced / check_in;
    let mcf_out = produced / check_out;
    let unaccounted_gain_fraction = (check_out - check_in) / check_in;
    if !(mcf_in.is_finite() && mcf_out.is_finite() && unaccounted_gain_fraction.is_finite()) {
        return Err(err(
            RefusalCode::NumericalCertificateFailed207,
            "non-finite MCF ratio or unaccounted gain",
        ));
    }

    let shared_flowmeter_bias_blind =
        input.plant_feed_flowmeter_id == input.tonnage_mcf_flowmeter_id;
    let flowmeter_warning = if shared_flowmeter_bias_blind {
        Some(format!(
            "tonnage MCF uses the same flowmeter '{}' as plant feed and therefore cannot detect flowmeter bias (plan §17.5, C3 §3.12)",
            input.plant_feed_flowmeter_id
        ))
    } else {
        None
    };

    let mut enc = Encoder::new_frame(*b"MCFC", 1);
    enc.put_str(&input.site_id);
    enc.put_str(&input.period_label);
    enc.put_u64(mcf_in.to_bits());
    enc.put_u64(mcf_out.to_bits());
    enc.put_u64(unaccounted_gain_fraction.to_bits());
    enc.put_u8(u8::from(shared_flowmeter_bias_blind));
    enc.put_u64(nameplate.to_bits());
    enc.put_u64(demonstrated.to_bits());
    for opt in [input.capacity.target_mtpa, input.capacity.peak_mtpa] {
        match opt {
            None => enc.put_u8(0),
            Some(v) => {
                enc.put_u8(1);
                enc.put_u64(v.value().to_bits());
            }
        }
    }
    enc.put_u8(match input.p754_training {
        P754TrainingStatus::FormalTrainingCompleted => 1,
        P754TrainingStatus::AppliedWithoutFormalTraining => 2,
        P754TrainingStatus::NotAssessed => 0,
    });
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(McfCheckInOutReport {
        site_id: input.site_id.clone(),
        period_label: input.period_label.clone(),
        mcf_in: Qty::new(mcf_in),
        mcf_out: Qty::new(mcf_out),
        unaccounted_gain_fraction: Qty::new(unaccounted_gain_fraction),
        shared_flowmeter_bias_blind,
        flowmeter_warning,
        capacity: input.capacity.clone(),
        p754_training: input.p754_training,
        digest_hex,
    })
}
