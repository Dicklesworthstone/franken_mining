//! Frozen forecast ledger (`INV-008`), proper scoring rules (`CRPS`, log, Winkler),
//! `CalibrationFlag` auto-downgrade (`NL-8`), `REFCLASS-` $\varepsilon$-contamination (`GB-32`),
//! and Vecchia/Rosenblatt spatial PIT e-process monitoring (`GB-08`, `BD-311`).
//! Determinism: BitwisePortable (transcendentals via `fmine_core::det`; the file's three golden digests agreed on
//! x86_64-linux and aarch64-macos in CI run 41237993223 at 84f32ac, bd-hp2j.3). The calib-rest digest was
//! re-pinned on aarch64-macos when the spatial monitor's scores changed (bd-311), and an x86_64-linux rch worker
//! gave the same value; no CI run of it exists yet.

use fmine_claim::Claim;
use fmine_core::det;
use fmine_core::hash::blake3_hash;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_numerics::cholesky_solve;
use fmine_numerics::eproc::ScoreBettingEProcess;
use fmine_numerics::eproc::cusum::TwoSidedCusum;
use fmine_numerics::norm_cdf;
pub use fmine_units::{Length, Qty};

/// Dimensionless real scalar parameter or error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scalar;
/// Value in the forecast target's own declared unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForecastValue;
/// Proper scoring rule loss, difference, or calibration score.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScoreValue;
/// Probability, coverage fraction, significance level, or PIT in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probability;
/// Standardized residual, bias, or CUSUM threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZScore;
/// Dimensionless scale factor or multiplier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScaleFactor;
/// Variance in the target's squared unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variance;
/// E-process log wealth or log alarm threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogWealth;
/// Equicorrelation parameter in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Correlation;
/// Effective sample size count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectiveCount;

pub mod guidance_scores;
pub mod ledger;
pub mod record;
pub mod scoring;
pub mod spatial;
pub use ledger::{
    Assessment, AssessmentPolicy, AssessmentSummary, Cohort, CohortSpec, CoverageMonitorAssessment,
    CoverageMonitorPolicy, CoverageObservation, CoverageSummary, DescriptiveSummary,
    EffectiveSampleSize, EventLogScoreSummary, ForecastLedger, ForecastMetadata, ForecastPayload,
    ForecastSegment, FrozenForecast, MemberAssessment, MemberOutcome, MissingReason,
    OutcomeCitation, OutcomeEvent, OutcomeKind, OutcomeSelector, ScoreBounds, ScoreSummary,
    SegmentAssessment, SegmentedAssessment,
};

/// Calibration health classification (`BD-049`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalibrationFlag {
    Calibrated,
    Overconfident,
    Biased,
    Unscored,
    /// Scores are descriptive: the declared effective sample is too small, membership is unresolved, or the
    /// forecast has no stated probability level. It cannot confer calibrated evidence (BD-343).
    Descriptive,
}

impl CalibrationFlag {
    /// Stable spelling used in saved assessment reports.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Calibrated => "calibrated",
            Self::Overconfident => "overconfident",
            Self::Biased => "biased",
            Self::Unscored => "unscored",
            Self::Descriptive => "descriptive",
        }
    }
}

/// Summary report produced by `ForecastLedger::evaluate_model` (`BD-048`, `BD-049`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibrationReport {
    pub n_members: usize,
    pub n_scored: usize,
    pub n_unresolved: usize,
    /// A bound on final coverage, not a confidence interval; absent for an empty model.
    pub whole_cohort_coverage_80: Option<(Qty<Probability>, Qty<Probability>)>,
    pub mean_crps: Qty<ScoreValue>,
    pub mean_winkler_80: Qty<ScoreValue>,
    pub empirical_coverage_80: Qty<Probability>,
    pub mean_standardized_bias: Qty<ZScore>,
    pub flag: CalibrationFlag,
}

/// Applies `CalibrationFlag` to a `Claim<T>`, enforcing `NL-8`: if `flag` is `Overconfident`
/// or `Biased`, marks `calibration_failed = true`. Either way, and for `Unscored` or `Descriptive`, a `ModelledCalibrated` claim
/// has lost its track record and becomes `ModelledUncalibrated` (`BD-049`, NL-4).
///
/// The class is hashed into the claim's id, so the lowered claim is a new one that supersedes the old
/// (`Claim::downgraded`, §8.1); `calibration_failed` is outside the id and is set in place.
pub fn apply_calibration_gate<T: Clone>(claim: &mut Claim<T>, flag: CalibrationFlag) {
    if flag == CalibrationFlag::Calibrated {
        return;
    }
    claim.calibration_failed |= matches!(
        flag,
        CalibrationFlag::Overconfident | CalibrationFlag::Biased
    );
    if claim.evidence == EvidenceClass::ModelledCalibrated {
        *claim = claim.downgraded(EvidenceClass::ModelledUncalibrated);
    }
}

// --- Proper Scoring Rules (BD-048) ---

/// Closed-form Gneiting & Raftery (2007) Continuous Ranked Probability Score (`CRPS`)
/// for $\mathcal{N}(\mu, \sigma^2)$ evaluated at realization $y$:
/// $\text{CRPS}(\mathcal{N}(\mu, \sigma^2), y) = \sigma \left[ z (2 \Phi(z) - 1) + 2 \phi(z) - \frac{1}{\sqrt{\pi}} \right]$.
pub fn gaussian_crps(mean: f64, std_dev: f64, y: f64) -> Result<Qty<ScoreValue>, ScoreError> {
    check_gaussian(mean, std_dev, y)?;
    let z = standardized_residual(mean, std_dev, y);
    let inv_sqrt_pi = 1.0 / std::f64::consts::PI.sqrt();
    if !z.is_finite() {
        // DESIGN: an overflowing standardized residual has Gaussian tail terms below f64 precision.
        // The absolute error may still be representable when the forecast scale is subnormal.
        return finite_score((y - mean).abs() - std_dev * inv_sqrt_pi, "Gaussian CRPS")
            .map(Qty::new);
    }
    let phi_cdf = norm_cdf(z);
    let phi_pdf = det::exp(-0.5 * z * z) / (2.0 * std::f64::consts::PI).sqrt();
    finite_score(
        std_dev * (z * (2.0 * phi_cdf - 1.0) + 2.0 * phi_pdf - inv_sqrt_pi),
        "Gaussian CRPS",
    )
    .map(Qty::new)
}

/// $\ln 2\pi$ as the literal `det::ln(2π)` returns (`test_ln_2pi_literal_matches_det` pins the bits). It is 0.525
/// ulp from the exact logarithm of the f64 2π, one ulp above the correctly rounded value (bd-hp2j.2).
const LN_2PI: f64 = 1.837_877_066_409_345_6;

/// Negative log predictive density (`NLL`) for $\mathcal{N}(\mu, \sigma^2)$ at $y$.
pub fn gaussian_log_score(mean: f64, std_dev: f64, y: f64) -> Result<Qty<ScoreValue>, ScoreError> {
    check_gaussian(mean, std_dev, y)?;
    let z = standardized_residual(mean, std_dev, y);
    finite_score(
        0.5 * LN_2PI + det::ln(std_dev) + 0.5 * z * z,
        "Gaussian log score",
    )
    .map(Qty::new)
}

fn standardized_residual(mean: f64, std_dev: f64, y: f64) -> f64 {
    let difference = y - mean;
    if difference.is_finite() {
        difference / std_dev
    } else {
        // Opposite-sign finite endpoints can overflow subtraction even when their scaled gap fits.
        y / std_dev - mean / std_dev
    }
}

fn finite_score(value: f64, quantity: &'static str) -> Result<f64, ScoreError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ScoreError::Arithmetic { quantity })
    }
}

/// The Philox key of the scoring-rule golden digests (bd-hp2j.3).
pub const SCORE_DIGEST_KEY: RngKey = RngKey {
    seed_root: 0x6361_6c69,
    partition: 1,
    domain: 0,
    var_group: 0,
    realization: 0,
    brick: 0,
};

/// The 10,000 `(mean, std_dev, y)` triples of the scoring-rule digests: mean uniform on [−100, 100], `std_dev`
/// log-uniform on [1e-3, 1e3] (through `det`), and `y = mean + z·std_dev` with `z` uniform on [−12, 12], so
/// |z| > 8 is a third of them.
#[must_use]
pub fn score_digest_inputs(
    key: RngKey,
) -> Vec<(Qty<ForecastValue>, Qty<ForecastValue>, Qty<ForecastValue>)> {
    let mut rng = PhiloxStream::new(key);
    let (lo, hi) = (det::ln(1e-3), det::ln(1e3));
    (0..10_000)
        .map(|_| {
            let mean = 200.0 * rng.next_f64_open01() - 100.0;
            let std_dev = det::exp(lo + rng.next_f64_open01() * (hi - lo));
            let z = 24.0 * rng.next_f64_open01() - 12.0;
            (
                Qty::new(mean),
                Qty::new(std_dev),
                Qty::new(mean + z * std_dev),
            )
        })
        .collect()
}

/// BLAKE3 over each score's little-endian bits over [`score_digest_inputs`]; a refusal hashes as `u64::MAX`.
fn digest_scores(
    key: RngKey,
    score: fn(f64, f64, f64) -> Result<Qty<ScoreValue>, ScoreError>,
) -> String {
    let bytes: Vec<u8> = score_digest_inputs(key)
        .into_iter()
        .map(|(m, s, y)| {
            score(m.value(), s.value(), y.value()).map_or(u64::MAX, |v| v.value().to_bits())
        })
        .flat_map(u64::to_le_bytes)
        .collect();
    blake3_hash(&bytes).to_hex()
}

/// The digest of [`gaussian_crps`] over [`score_digest_inputs`].
#[must_use]
pub fn digest_gaussian_crps(key: RngKey) -> String {
    digest_scores(key, gaussian_crps)
}

/// The digest of [`gaussian_log_score`] over [`score_digest_inputs`].
#[must_use]
pub fn digest_gaussian_log_score(key: RngKey) -> String {
    digest_scores(key, gaussian_log_score)
}

/// The values behind [`digest_calib_rest`]; a refusal is `u64::MAX`.
fn calib_rest_bits(key: RngKey) -> Vec<u64> {
    let inputs = score_digest_inputs(key);
    let mut bits = Vec::with_capacity(34_104);
    let prior = ReferenceClassPrior::GREENFIELD_PORPHYRY_CAPEX;
    for &(mean, std_dev, y) in &inputs {
        let (mean, std_dev, y) = (mean.value(), std_dev.value(), y.value());
        let (lo, hi) = (mean - 1.28 * std_dev, mean + 1.28 * std_dev);
        bits.push(winkler_interval_score(lo, hi, 0.2, y).map_or(u64::MAX, |v| v.value().to_bits()));
        match prior.blend(mean, std_dev) {
            Ok((m, s)) => bits.extend([m.value().to_bits(), s.value().to_bits()]),
            Err(_) => bits.extend([u64::MAX; 2]),
        }
    }
    let mut ledger = ForecastLedger::new();
    for (i, &(mean, std_dev, y)) in inputs.iter().step_by(100).enumerate() {
        let t = 3 * i as i64;
        let scored = ledger
            .register("digest", t, t + 1, mean.value(), std_dev.value())
            .and_then(|id| ledger.record_outcome(id, t + 2, y.value()));
        bits.push(scored.map_or(u64::MAX, |()| 0));
    }
    // The frozen probe predates strict registration; retain its historical reduction order only.
    let report = ledger.evaluate_model_ordered_by("digest", |record| {
        let ForecastPayload::Gaussian { mean, std_dev } = &record.payload else {
            return record.forecast_id;
        };
        let t = record.registered_ns / 3;
        let ordering_label = format!("digest:{t}:{t}:{:.8}:{:.8}", mean.value(), std_dev.value());
        fmine_core::id::ObjectId::from_canonical_bytes(
            fmine_core::id::PrefixKind::Forecast,
            ordering_label.as_bytes(),
        )
    });
    match report {
        Ok(r) => bits.extend(
            [
                r.mean_crps.value(),
                r.mean_winkler_80.value(),
                r.empirical_coverage_80.value(),
                r.mean_standardized_bias.value(),
            ]
            .map(f64::to_bits),
        ),
        Err(_) => bits.extend([u64::MAX; 4]),
    }
    let mut rng = PhiloxStream::new(key);
    let mut unit = || rng.next_f64_open01();
    match SpatialFrontPitMonitor::new(0.05, 1.0, Qty::new(50.0), 8, 0.05) {
        Ok(mut monitor) => {
            for i in 0..1_000 {
                // A bias that flips at sample 200 takes the location stake to both of its limits and the pair to
                // the alarm.
                let bias = if i < 200 { 3.0 } else { -3.0 };
                let sample = SpatialSample {
                    x: Qty::new(500.0 * unit()),
                    y: Qty::new(500.0 * unit()),
                    z: Qty::new(100.0 * unit()),
                    prior_mean: Qty::new(5.0),
                    observed_value: Qty::new(3.0 + bias + 4.0 * unit()),
                };
                match monitor.observe_sample(sample) {
                    Ok((u, alarm)) => bits.extend([
                        u.value().to_bits(),
                        u64::from(alarm),
                        monitor.location_eproc.log_wealth().to_bits(),
                        monitor.dispersion_eproc.log_wealth().to_bits(),
                    ]),
                    Err(_) => bits.extend([u64::MAX; 4]),
                }
            }
        }
        Err(_) => bits.extend([u64::MAX; 4_000]),
    }
    bits
}

/// The digest of the rest of this file, so that one class covers all of it (bd-hp2j.3). On
/// [`score_digest_inputs`]: each Winkler score and reference-class blend, then a ledger of every hundredth input
/// and its report. Then 1,000 samples through [`SpatialFrontPitMonitor`], which also runs `BettingEProcess`.
#[must_use]
pub fn digest_calib_rest(key: RngKey) -> String {
    let bytes: Vec<u8> = calib_rest_bits(key)
        .into_iter()
        .flat_map(u64::to_le_bytes)
        .collect();
    blake3_hash(&bytes).to_hex()
}

/// [`digest_calib_rest`] under [`SCORE_DIGEST_KEY`] (partition 2).
#[must_use]
pub fn golden_digest_calib_rest_10k() -> String {
    digest_calib_rest(RngKey {
        partition: 2,
        ..SCORE_DIGEST_KEY
    })
}

/// [`digest_gaussian_crps`] under [`SCORE_DIGEST_KEY`].
#[must_use]
pub fn golden_digest_gaussian_crps_10k() -> String {
    digest_gaussian_crps(SCORE_DIGEST_KEY)
}

/// [`digest_gaussian_log_score`] under [`SCORE_DIGEST_KEY`].
#[must_use]
pub fn golden_digest_gaussian_log_score_10k() -> String {
    digest_gaussian_log_score(SCORE_DIGEST_KEY)
}

/// Winkler interval score for the central $(1 - \alpha)$ interval $[l, u]$ at realization $y$.
///
/// Refuses `alpha` outside `(0, 1)`, an inverted interval, non-finite inputs and unrepresentable scores.
pub fn winkler_interval_score(
    lo: f64,
    hi: f64,
    alpha: f64,
    y: f64,
) -> Result<Qty<ScoreValue>, ScoreError> {
    if !(lo.is_finite() && hi.is_finite() && alpha.is_finite() && y.is_finite()) {
        return Err(ScoreError::NonFinite);
    }
    if !(alpha > 0.0 && alpha < 1.0) {
        return Err(ScoreError::AlphaOutOfDomain(Qty::new(alpha)));
    }
    if lo > hi {
        return Err(ScoreError::InvertedInterval {
            lo: Qty::new(lo),
            hi: Qty::new(hi),
        });
    }
    let width = hi - lo;
    let penalty = |distance| {
        let multiplier = 2.0 / alpha;
        if multiplier.is_finite() {
            multiplier * distance
        } else {
            // Divide the miss first: tiny alpha and a proportionally tiny miss can have a finite score.
            (distance / alpha) * 2.0
        }
    };
    let score = if y < lo {
        width + penalty(lo - y)
    } else if y > hi {
        width + penalty(y - hi)
    } else {
        width
    };
    finite_score(score, "Winkler interval score").map(Qty::new)
}

/// Why a proper score refused (`bd-8wrk`): out-of-domain inputs are never floored or clamped (AGENTS rule 5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScoreError {
    /// A mean, bound, level or realization is NaN or infinite.
    NonFinite,
    /// The predictive standard deviation is not positive.
    NonPositiveStdDev(Qty<Scalar>),
    /// The interval level `alpha` is outside `(0, 1)`.
    AlphaOutOfDomain(Qty<Probability>),
    /// The interval's lower bound exceeds its upper bound.
    InvertedInterval {
        lo: Qty<ForecastValue>,
        hi: Qty<ForecastValue>,
    },
    /// A model parameter is outside its documented domain.
    InvalidParameter {
        name: &'static str,
        value: Qty<Scalar>,
    },
    /// Valid inputs produce a score component that cannot be represented reliably.
    Arithmetic { quantity: &'static str },
}

impl std::fmt::Display for ScoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonFinite => write!(f, "score inputs must be finite"),
            Self::NonPositiveStdDev(s) => {
                write!(f, "predictive std_dev must be positive, got {}", s.value())
            }
            Self::AlphaOutOfDomain(a) => {
                write!(
                    f,
                    "interval level alpha must lie in (0, 1), got {}",
                    a.value()
                )
            }
            Self::InvertedInterval { lo, hi } => {
                write!(
                    f,
                    "interval is inverted: lo {} > hi {}",
                    lo.value(),
                    hi.value()
                )
            }
            Self::InvalidParameter { name, value } => {
                write!(
                    f,
                    "parameter {name} = {} is outside its domain",
                    value.value()
                )
            }
            Self::Arithmetic { quantity } => {
                write!(f, "score arithmetic cannot represent {quantity}")
            }
        }
    }
}

impl std::error::Error for ScoreError {}

fn check_gaussian(mean: f64, std_dev: f64, y: f64) -> Result<(), ScoreError> {
    if !(mean.is_finite() && std_dev.is_finite() && y.is_finite()) {
        return Err(ScoreError::NonFinite);
    }
    if std_dev <= 0.0 {
        return Err(ScoreError::NonPositiveStdDev(Qty::new(std_dev)));
    }
    Ok(())
}

// --- Reference-Class Epsilon-Contamination Prior (BD-050, GB-32) ---

/// Huber $\varepsilon$-contaminated reference-class prior blending an internal engineering estimate
/// $\mathcal{N}(\mu_{\text{int}}, \sigma_{\text{int}}^2)$ with an industry outside-view reference class
/// $\mathcal{N}(\mu_{\text{ref}}, \sigma_{\text{ref}}^2)$ (`GB-32`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReferenceClassPrior {
    pub class_id: &'static str,
    pub ref_mean_multiplier: Qty<ScaleFactor>,
    pub ref_std_multiplier: Qty<ScaleFactor>,
    pub epsilon: Qty<Probability>,
}

impl ReferenceClassPrior {
    /// Outside-view greenfield porphyry Cu-Au project capex overrun prior (`REFCLASS-CAPEX-GREENFIELD`).
    pub const GREENFIELD_PORPHYRY_CAPEX: Self = Self {
        class_id: "REFCLASS-CAPEX-GREENFIELD",
        ref_mean_multiplier: Qty::new(1.28),
        ref_std_multiplier: Qty::new(0.35),
        epsilon: Qty::new(0.25),
    };

    /// Computes the moment-matched blended mean and standard deviation for an internal baseline `base`.
    ///
    /// Refuses an `epsilon` outside `[0, 1]`, a negative `base_std` and non-finite inputs (bd-8wrk: `epsilon` was
    /// clamped).
    pub fn blend(
        &self,
        base_mean: f64,
        base_std: f64,
    ) -> Result<(Qty<ForecastValue>, Qty<ForecastValue>), ScoreError> {
        let eps = self.epsilon.value();
        let ref_mean_mult = self.ref_mean_multiplier.value();
        let ref_std_mult = self.ref_std_multiplier.value();
        if !(eps.is_finite() && (0.0..=1.0).contains(&eps)) {
            return Err(ScoreError::InvalidParameter {
                name: "epsilon",
                value: Qty::new(eps),
            });
        }
        if !(base_mean.is_finite()
            && base_std.is_finite()
            && ref_mean_mult.is_finite()
            && ref_std_mult.is_finite())
        {
            return Err(ScoreError::NonFinite);
        }
        if base_std < 0.0 {
            return Err(ScoreError::NonPositiveStdDev(Qty::new(base_std)));
        }
        if ref_std_mult < 0.0 {
            return Err(ScoreError::InvalidParameter {
                name: "ref_std_multiplier",
                value: Qty::new(ref_std_mult),
            });
        }
        if eps == 0.0 {
            return Ok((Qty::new(base_mean), Qty::new(base_std)));
        }
        let ref_mean = base_mean * ref_mean_mult;
        let ref_std = base_mean.abs() * ref_std_mult;
        if !(ref_mean.is_finite() && ref_std.is_finite()) {
            return Err(ScoreError::Arithmetic {
                quantity: "reference component moments",
            });
        }
        if eps == 1.0 || (ref_mean == base_mean && ref_std == base_std) {
            return Ok((Qty::new(ref_mean), Qty::new(ref_std)));
        }

        let blended_mean = (1.0 - eps) * base_mean + eps * ref_mean;
        let m2_int = base_std * base_std + base_mean * base_mean;
        let m2_ref = ref_std * ref_std + ref_mean * ref_mean;
        let second = (1.0 - eps) * m2_int + eps * m2_ref;
        let variance = second - blended_mean * blended_mean;
        // Keep the pinned raw-moment evaluation when subtraction loses at most six binary digits.
        // At small spreads or extreme scales, use the within- and between-component spreads directly.
        let sd = if variance.is_normal() && variance >= second / 64.0 {
            det::sqrt(variance)
        } else {
            let (w0, w1) = (det::sqrt(1.0 - eps), det::sqrt(eps));
            let within = det::hypot(w0 * base_std, w1 * ref_std);
            let delta = ref_mean - base_mean;
            let weight = det::sqrt(eps * (1.0 - eps));
            let between = if delta.is_finite() {
                weight * delta
            } else {
                weight * ref_mean - weight * base_mean
            };
            det::hypot(within, between)
        };
        if !(sd.is_finite() && blended_mean.is_finite()) {
            return Err(ScoreError::Arithmetic {
                quantity: "blended moments",
            });
        }
        Ok((Qty::new(blended_mean), Qty::new(sd)))
    }
}

// --- Vecchia / Rosenblatt Spatial Front PIT Monitor (BD-051, BD-311, GB-08) ---

/// 3D spatial sample observed at an advancing mining face or blast-hole pattern (`BD-311`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialSample {
    pub x: Qty<Length>,
    pub y: Qty<Length>,
    pub z: Qty<Length>,
    pub prior_mean: Qty<ForecastValue>,
    pub observed_value: Qty<ForecastValue>,
}

/// $c_0 = \mathbb{E}_0[\tanh((Z^2 - 1)/2)]$ for $Z \sim N(0, 1)$, the centre of the dispersion score (plan §10.4).
/// Uncentred, that score has null mean $c_0 \approx -0.075$, a negative stake earns on it, and Ville's bound fails.
/// From `scripts/oracle/front_pit_constants.py` (Simpson on CPython's `tanh` and `exp`, summed exactly).
const DISPERSION_SCORE_CENTRE: f64 = -0.074_848_061_759_276_64;
/// $\mathbb{E}_0[\tanh(Z/2)^2]$: the location stake's prior second moment (same script).
const LOCATION_SCORE_SECOND_MOMENT: f64 = 0.173_516_143_432_371_87;
/// $\mathbb{E}_0[(\tanh((Z^2 - 1)/2) - c_0)^2]$: the dispersion stake's prior second moment (same script).
const DISPERSION_SCORE_SECOND_MOMENT: f64 = 0.188_861_986_137_620_65;
/// The stake truncation $c$: each wealth factor stays at or above $1 - c$. The plan's simulated detection times
/// (§10.4) are reproduced at 0.5.
const STAKE_TRUNCATION: f64 = 0.5;
/// Bounds on the dispersion score: its infimum is $\tanh(-1/2) - c_0 \approx -0.38727$ (at $z = 0$), its supremum
/// $1 - c_0$. The declared range is slightly wider, so a last-place rounding never refuses a score.
const DISPERSION_SCORE_RANGE: (f64, f64) = (-0.3873, 1.0749);

/// The location score $\psi_{loc}(z) = \tanh(z/2)$: in $(-1, 1)$, mean 0 under $N(0, 1)$ by symmetry.
fn location_score(z: f64) -> f64 {
    det::tanh(z / 2.0)
}

/// The centred dispersion score $\psi_{disp}(z) = \tanh((z^2 - 1)/2) - c_0$: mean 0 under $N(0, 1)$, positive on
/// average when the model's spread is too small.
fn dispersion_score(z: f64) -> f64 {
    det::tanh((z * z - 1.0) / 2.0) - DISPERSION_SCORE_CENTRE
}

/// Vecchia-conditioned Rosenblatt PIT sequential monitor (`Monitor::SpatialFrontPit`, `GB-08`, `BD-311`).
///
/// Each polygon or ring $y_k$, taken in availability order, is conditioned on up to `max_neighbors` nearest
/// earlier observations under an isotropic exponential covariance
/// $C(h) = \sigma_0^2 \mathbb{I}(h=0) + \sigma_1^2 \exp(-h / r)$ (the registered Vecchia joint model). The
/// standardized conditional residual $z_k = (y_k - \mu_{k|\mathcal{N}(k)}) / \sigma_{k|\mathcal{N}(k)}$ is i.i.d.
/// $N(0, 1)$ when that model is the true joint law, however correlated the polygons are (Rosenblatt 1952). Two
/// [`ScoreBettingEProcess`]es bet against that null, each at half of `alpha`: one on the location score
/// $\tanh(z/2)$, one on the centred dispersion score $\tanh((z^2 - 1)/2) - c_0$ (plan §10.4). The pair alarms when either wealth reaches $2/\alpha$, so the false-alarm
/// probability over any horizon is at most `alpha`.
#[derive(Debug, Clone)]
pub struct SpatialFrontPitMonitor {
    pub nugget_var: Qty<Variance>,
    pub sill_var: Qty<Variance>,
    pub range_m: Qty<Length>,
    pub max_neighbors: usize,
    pub history: Vec<SpatialSample>,
    pub location_eproc: ScoreBettingEProcess,
    pub dispersion_eproc: ScoreBettingEProcess,
}

impl SpatialFrontPitMonitor {
    /// Creates a new `SpatialFrontPitMonitor` with exponential variogram parameters and significance `alpha`.
    /// The nugget and sill are variances of the observed quantity, in its unit squared; the range is a length.
    ///
    /// Refuses (rather than floors or clamps, bd-8wrk) a nugget or sill below 1e-6, a range below 1 m, a
    /// neighbourhood outside 1..=16 and `alpha` outside (0, 1).
    pub fn new(
        nugget_var: f64,
        sill_var: f64,
        range_m: Qty<Length>,
        max_neighbors: usize,
        alpha: f64,
    ) -> Result<Self, ScoreError> {
        let check = |name: &'static str, value: f64, ok: bool| {
            if value.is_finite() && ok {
                Ok(())
            } else {
                Err(ScoreError::InvalidParameter {
                    name,
                    value: Qty::new(value),
                })
            }
        };
        check("nugget_var", nugget_var, nugget_var >= 1e-6)?;
        check("sill_var", sill_var, sill_var >= 1e-6)?;
        check("range_m", range_m.value(), range_m.value() >= 1.0)?;
        check(
            "max_neighbors",
            max_neighbors as f64,
            (1..=16).contains(&max_neighbors),
        )?;
        if !(alpha.is_finite() && alpha > 0.0 && alpha < 1.0) {
            return Err(ScoreError::AlphaOutOfDomain(Qty::new(alpha)));
        }
        // Each monitor gets half of `alpha`. Only a subnormal `alpha` whose half rounds to 0 is refused here.
        let eproc = |(lo, hi), second_moment| {
            ScoreBettingEProcess::new(lo, hi, second_moment, STAKE_TRUNCATION, alpha * 0.5)
                .map_err(|_| ScoreError::AlphaOutOfDomain(Qty::new(alpha)))
        };
        Ok(Self {
            nugget_var: Qty::new(nugget_var),
            sill_var: Qty::new(sill_var),
            range_m,
            max_neighbors,
            history: Vec::new(),
            location_eproc: eproc((-1.0, 1.0), LOCATION_SCORE_SECOND_MOMENT)?,
            dispersion_eproc: eproc(DISPERSION_SCORE_RANGE, DISPERSION_SCORE_SECOND_MOMENT)?,
        })
    }

    fn covariance(&self, a: &SpatialSample, b: &SpatialSample) -> f64 {
        let dx = a.x.value() - b.x.value();
        let dy = a.y.value() - b.y.value();
        let dz = a.z.value() - b.z.value();
        let h = (dx * dx + dy * dy + dz * dz).sqrt();
        if h < 1e-9 {
            self.nugget_var.value() + self.sill_var.value()
        } else {
            self.sill_var.value() * det::exp(-h / self.range_m.value())
        }
    }

    /// The registered model's predictive distribution for an observation at `(x, y, z)` with prior mean
    /// `prior_mean`, given the history: the Gaussian conditional mean and standard deviation on the nearest
    /// `max_neighbors` earlier observations. Its 80% interval is `mean ± 1.2816 sd`. Nothing is recorded.
    ///
    /// Refuses with `FMINE-REF-109` a NaN or infinite coordinate or prior mean, and with `FMINE-REF-207` a
    /// neighbour covariance that is not positive definite.
    fn predictive(&self, x: f64, y: f64, z: f64, prior_mean: f64) -> Result<(f64, f64), Refusal> {
        let fields = [("x", x), ("y", y), ("z", z), ("prior_mean", prior_mean)];
        if let Some((name, value)) = fields.into_iter().find(|(_, v)| !v.is_finite()) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("spatial sample {name} is {value}"),
            ));
        }
        let sample = SpatialSample {
            x: Qty::new(x),
            y: Qty::new(y),
            z: Qty::new(z),
            prior_mean: Qty::new(prior_mean),
            observed_value: Qty::new(prior_mean),
        };
        let total_var = self.nugget_var.value() + self.sill_var.value();
        if self.history.is_empty() {
            Ok((sample.prior_mean.value(), det::sqrt(total_var)))
        } else {
            let mut indexed_dists: Vec<(f64, usize)> = self
                .history
                .iter()
                .enumerate()
                .map(|(idx, prev)| {
                    let dx = sample.x.value() - prev.x.value();
                    let dy = sample.y.value() - prev.y.value();
                    let dz = sample.z.value() - prev.z.value();
                    (dx * dx + dy * dy + dz * dz, idx)
                })
                .collect();
            // Distance, then history index: a total order, so the k nearest and their order are those of a full
            // sort. Selecting them first keeps each step linear in the history.
            let order = |a: &(f64, usize), b: &(f64, usize)| {
                a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1))
            };
            let k = indexed_dists.len().min(self.max_neighbors);
            if k < indexed_dists.len() {
                indexed_dists.select_nth_unstable_by(k, order);
            }
            indexed_dists[..k].sort_by(order);
            let neighbors: Vec<SpatialSample> = indexed_dists[..k]
                .iter()
                .map(|&(_, idx)| self.history[idx])
                .collect();

            let mut k_mat = vec![0.0_f64; k * k];
            let mut k_vec = vec![0.0_f64; k];
            for i in 0..k {
                k_vec[i] = self.covariance(&sample, &neighbors[i]);
                for j in 0..k {
                    k_mat[i * k + j] = if i == j {
                        total_var
                    } else {
                        self.covariance(&neighbors[i], &neighbors[j])
                    };
                }
            }

            let weights = cholesky_solve(&k_mat, &k_vec, k)?;
            let mut mu = sample.prior_mean.value();
            let mut var_red = 0.0_f64;
            for i in 0..k {
                mu += weights[i]
                    * (neighbors[i].observed_value.value() - neighbors[i].prior_mean.value());
                var_red += weights[i] * k_vec[i];
            }
            let c_var = (total_var - var_red).max(self.nugget_var.value());
            Ok((mu, det::sqrt(c_var)))
        }
    }

    /// Conditions `sample` on its nearest Vecchia predecessors (the private `predictive`), bets both scores on the
    /// standardized residual, and appends `sample` to the conditioning history (`BD-311`). Returns the PIT
    /// $u = \Phi(z)$ and whether the pair has alarmed.
    ///
    /// Refuses with `FMINE-REF-109` a sample with a NaN or infinite coordinate, prior mean or value, and changes
    /// nothing (bd-a482). An infinite value used to give a PIT of 1 and join the history, so every later sample
    /// conditioned on it. A refusal from either e-process also changes nothing.
    pub fn observe_sample(
        &mut self,
        sample: SpatialSample,
    ) -> Result<(Qty<Probability>, bool), Refusal> {
        let obs = sample.observed_value.value();
        if !obs.is_finite() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("spatial sample observed_value is {obs}"),
            ));
        }
        let (cond_mean, cond_std) = self.predictive(
            sample.x.value(),
            sample.y.value(),
            sample.z.value(),
            sample.prior_mean.value(),
        )?;
        let z_star = (obs - cond_mean) / cond_std;
        // Finite inputs can still overflow the conditional mean and give a NaN residual. Refuse it before either
        // e-process moves.
        if z_star.is_nan() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "spatial residual is NaN (observed {obs}, prior mean {})",
                    sample.prior_mean.value()
                ),
            ));
        }
        let refuse = |e: fmine_numerics::eproc::EProcError| {
            Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string())
        };
        // Both bets succeed or neither is kept.
        let mut location = self.location_eproc.clone();
        location.observe(location_score(z_star)).map_err(refuse)?;
        let mut dispersion = self.dispersion_eproc.clone();
        dispersion
            .observe(dispersion_score(z_star))
            .map_err(refuse)?;
        self.location_eproc = location;
        self.dispersion_eproc = dispersion;
        self.history.push(sample);

        let alarm = self.location_eproc.rejected_null() || self.dispersion_eproc.rejected_null();
        Ok((Qty::new(norm_cdf(z_star)), alarm))
    }
}

// --- Combined E-Process + Page CUSUM Surprise Monitor (BD-051, plan §10.4, GATE-PLUMB-E5) ---

/// Dimensionless standardized innovation residual `z = (y - mu) / sigma` (`BD-051`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandardizedResidual(pub Qty<ZScore>);

/// Explicit configuration for [`DualSurpriseMonitor`] (`BD-051`, `GATE-PLUMB-E5`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DualSurpriseConfig {
    pub eproc_alpha: Qty<Probability>,
    pub cusum_k: Qty<ZScore>,
    pub cusum_h: Qty<ZScore>,
    pub alarm_scale: Qty<ScaleFactor>,
}

/// Point-in-time snapshot of [`DualSurpriseMonitor`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DualSurpriseSnapshot {
    pub n: u64,
    pub eproc_location_alarm: bool,
    pub eproc_dispersion_alarm: bool,
    pub eproc_alarm: bool,
    pub cusum_alarm: bool,
    pub any_alarm: bool,
    pub first_eproc_alarm: Option<u64>,
    pub first_cusum_alarm: Option<u64>,
    pub first_any_alarm: Option<u64>,
    /// Causal L3 predictive scale multiplier (`1.0` while quiet; `alarm_scale` once alarmed).
    pub l3_scale: Qty<ScaleFactor>,
}

/// Paired sequential surprise monitor combining:
/// 1. Anytime-valid Waudby-Smith/Ramdas [`ScoreBettingEProcess`]es on standardized location
///    (`tanh(z/2)`) and centred dispersion (`tanh((z^2 - 1)/2) - c0`), each at `eproc_alpha / 2`;
/// 2. Standardized two-sided Page [`TwoSidedCusum`] (`k`, `h`) for fast mean-shift detection.
///
/// Alarms are sticky and feed a causal Layer-3 scale multiplier (`l3_scale()`) applied strictly
/// to subsequent predictions (never retroactively to the observation that triggered the alarm).
#[derive(Debug, Clone)]
pub struct DualSurpriseMonitor {
    location_eproc: ScoreBettingEProcess,
    dispersion_eproc: ScoreBettingEProcess,
    cusum: TwoSidedCusum,
    alarm_scale: f64,
    n: u64,
    first_eproc_alarm: Option<u64>,
    first_cusum_alarm: Option<u64>,
}

impl DualSurpriseMonitor {
    /// Construct a dual surprise monitor; refuses any out-of-domain parameter without clamping.
    pub fn new(config: DualSurpriseConfig) -> Result<Self, ScoreError> {
        let eproc_alpha = config.eproc_alpha.value();
        let cusum_k = config.cusum_k.value();
        let cusum_h = config.cusum_h.value();
        let alarm_scale = config.alarm_scale.value();
        if !(eproc_alpha.is_finite() && eproc_alpha > 0.0 && eproc_alpha < 1.0) {
            return Err(ScoreError::AlphaOutOfDomain(Qty::new(eproc_alpha)));
        }
        if !(cusum_k.is_finite() && cusum_k > 0.0) {
            return Err(ScoreError::InvalidParameter {
                name: "cusum_k",
                value: Qty::new(cusum_k),
            });
        }
        if !(cusum_h.is_finite() && cusum_h > 0.0) {
            return Err(ScoreError::InvalidParameter {
                name: "cusum_h",
                value: Qty::new(cusum_h),
            });
        }
        if !(alarm_scale.is_finite() && alarm_scale >= 1.0) {
            return Err(ScoreError::InvalidParameter {
                name: "alarm_scale",
                value: Qty::new(alarm_scale),
            });
        }
        let eproc = |(lo, hi), second_moment| {
            ScoreBettingEProcess::new(lo, hi, second_moment, STAKE_TRUNCATION, eproc_alpha * 0.5)
                .map_err(|_| ScoreError::AlphaOutOfDomain(Qty::new(eproc_alpha)))
        };
        let cusum =
            TwoSidedCusum::new(cusum_k, cusum_h).map_err(|_| ScoreError::InvalidParameter {
                name: "cusum",
                value: Qty::new(cusum_h),
            })?;
        Ok(Self {
            location_eproc: eproc((-1.0, 1.0), LOCATION_SCORE_SECOND_MOMENT)?,
            dispersion_eproc: eproc(DISPERSION_SCORE_RANGE, DISPERSION_SCORE_SECOND_MOMENT)?,
            cusum,
            alarm_scale,
            n: 0,
            first_eproc_alarm: None,
            first_cusum_alarm: None,
        })
    }

    /// Current causal Layer-3 predictive scale factor (`1.0` before any alarm; `alarm_scale` after).
    #[must_use]
    pub fn l3_scale(&self) -> Qty<ScaleFactor> {
        Qty::new(
            if self.first_eproc_alarm.is_some() || self.first_cusum_alarm.is_some() {
                self.alarm_scale
            } else {
                1.0
            },
        )
    }

    /// Current sticky alarm and scale snapshot.
    #[must_use]
    pub fn snapshot(&self) -> DualSurpriseSnapshot {
        let eproc_loc = self.location_eproc.rejected_null();
        let eproc_disp = self.dispersion_eproc.rejected_null();
        let eproc_alarm = self.first_eproc_alarm.is_some() || eproc_loc || eproc_disp;
        let cusum_alarm = self.first_cusum_alarm.is_some() || self.cusum.snapshot().alarmed();
        let first_any = match (self.first_eproc_alarm, self.first_cusum_alarm) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        };
        DualSurpriseSnapshot {
            n: self.n,
            eproc_location_alarm: eproc_loc,
            eproc_dispersion_alarm: eproc_disp,
            eproc_alarm,
            cusum_alarm,
            any_alarm: eproc_alarm || cusum_alarm,
            first_eproc_alarm: self.first_eproc_alarm,
            first_cusum_alarm: self.first_cusum_alarm,
            first_any_alarm: first_any,
            l3_scale: self.l3_scale(),
        }
    }

    /// Observe one standardized innovation residual. Atomic: a non-finite residual or internal
    /// overflow refuses (`FMINE-REF-207`) without mutating any monitor state.
    pub fn observe(
        &mut self,
        residual: StandardizedResidual,
    ) -> Result<DualSurpriseSnapshot, Refusal> {
        let z = residual.0.value();
        if !z.is_finite() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("DualSurpriseMonitor standardized residual must be finite, got {z}"),
            ));
        }
        let refuse_ep = |e: fmine_numerics::eproc::EProcError| {
            Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string())
        };
        let refuse_cu = |e: fmine_numerics::eproc::cusum::CusumError| {
            Refusal::new(RefusalCode::NumericalCertificateFailed207, e.to_string())
        };
        let mut loc = self.location_eproc.clone();
        loc.observe(location_score(z)).map_err(refuse_ep)?;
        let mut disp = self.dispersion_eproc.clone();
        disp.observe(dispersion_score(z)).map_err(refuse_ep)?;
        let mut cusum = self.cusum.clone();
        let cusum_snap = cusum.observe(z).map_err(refuse_cu)?;

        let n = self.n.checked_add(1).ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "DualSurpriseMonitor observation counter overflowed u64::MAX",
            )
        })?;
        let ep_now = loc.rejected_null() || disp.rejected_null();
        if ep_now && self.first_eproc_alarm.is_none() {
            self.first_eproc_alarm = Some(n);
        }
        if cusum_snap.alarmed() && self.first_cusum_alarm.is_none() {
            self.first_cusum_alarm = Some(n);
        }
        self.location_eproc = loc;
        self.dispersion_eproc = disp;
        self.cusum = cusum;
        self.n = n;
        Ok(self.snapshot())
    }
}

// --- Layer-3 Post-Alarm Segmented Student-t Recalibrator (BD-259, plan §9.2 & §10.7, GATE-PLUMB-E3) ---

/// Raw L1/L2 Gaussian predictive forecast handed into [`LayeredRecalibrator`] (`BD-259`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawForecast {
    pub mean: Qty<ForecastValue>,
    pub std_dev: Qty<ForecastValue>,
}

/// Realized scalar outcome in the same unit as [`RawForecast`] (`BD-259`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ForecastOutcome(pub Qty<ForecastValue>);

/// Two-sided 80% central predictive interval (`alpha = 0.20`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PredictiveInterval80 {
    pub center: Qty<ForecastValue>,
    pub lower: Qty<ForecastValue>,
    pub upper: Qty<ForecastValue>,
    pub half_width: Qty<ForecastValue>,
}

impl PredictiveInterval80 {
    #[must_use]
    pub fn contains(&self, y: ForecastOutcome) -> bool {
        let v = y.0.value();
        v.is_finite() && v >= self.lower.value() && v <= self.upper.value()
    }
}

/// Explicit configuration for [`LayeredRecalibrator`] (`BD-259`, `GATE-PLUMB-E3`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayeredConfig {
    pub monitor: DualSurpriseConfig,
    /// Weak conjugate prior pseudo-count on post-alarm mean error (`> 0`).
    pub prior_kappa: Qty<Scalar>,
    /// Conjugate Inverse-Gamma shape (`>= 0.5`, so prior degrees of freedom `2 * prior_alpha >= 1`).
    pub prior_alpha: Qty<Scalar>,
    /// Anchor multiplier on `raw.std_dev` for the prior variance scale (`> 0`).
    pub prior_scale_mult: Qty<ScaleFactor>,
}

/// Dual-surface prediction emitted by [`LayeredRecalibrator::predict`] so the calibration ledger
/// scores both raw L1/L2 and published L3 intervals separately (plan §9.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayeredPrediction {
    pub raw_interval_80: PredictiveInterval80,
    pub published_interval_80: PredictiveInterval80,
    pub alarmed: bool,
    pub post_alarm_resolutions: u64,
}

const Q90_NORMAL: f64 = 1.281_551_565_544_600_4;

/// Portable Lanczos `ln(Gamma(z))` for `z > 0` (`BitwisePortable`, using `fmine_core::det::ln`).
fn ln_gamma_portable(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let zm1 = z - 1.0;
    let mut x = COEFFS[0];
    for (idx, &coeff) in COEFFS.iter().enumerate().skip(1) {
        x += coeff / (zm1 + (idx as f64));
    }
    let t = zm1 + 7.5;
    0.5 * LN_2PI + (zm1 + 0.5) * det::ln(t) - t + det::ln(x)
}

/// Lentz continued fraction for the incomplete beta function `I_x(a, b)` (`BitwisePortable`).
fn betacf_portable(a: f64, b: f64, x: f64) -> f64 {
    const FPMIN: f64 = 1e-30;
    const EPS: f64 = 1e-14;
    let qab = a + b;
    let qap = a + 1.0;
    let qam = a - 1.0;
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < FPMIN {
        d = FPMIN;
    }
    d = 1.0 / d;
    let mut h = d;
    for m in 1..=200 {
        let mf = m as f64;
        let m2 = 2.0 * mf;
        let aa = mf * (b - mf) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        h *= d * c;
        let aa2 = -(a + mf) * (qab + mf) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa2 * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa2 / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < EPS {
            break;
        }
    }
    h
}

/// Regularized incomplete beta function `I_x(a, b)` for `0 <= x <= 1`, `a > 0`, `b > 0`.
fn regularized_incomplete_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let bt = det::exp(
        ln_gamma_portable(a + b) - ln_gamma_portable(a) - ln_gamma_portable(b)
            + a * det::ln(x)
            + b * det::ln(1.0 - x),
    );
    if x < (a + 1.0) / (a + b + 2.0) {
        bt * betacf_portable(a, b, x) / a
    } else {
        1.0 - bt * betacf_portable(b, a, 1.0 - x) / b
    }
}

/// `BitwisePortable` 90th percentile `t_{0.90, nu}` (80% two-sided interval critical value) for Student's t
/// distribution with `nu >= 1.0` degrees of freedom. Below `nu = 200` it inverts the regularized incomplete beta
/// function by bisection. From 200 on, where `ln B(nu/2, 1/2)` loses digits to cancellation, it sums the
/// Cornish-Fisher expansion in `1/nu` (Abramowitz and Stegun 26.7.5, four terms), which is smooth and decreasing
/// and reaches the normal quantile only as `nu` goes to infinity. Within 2.4e-13 of SciPy 1.18's `t.ppf(0.9, nu)`
/// on a 630-point grid over [1, 2e6] (2026-11-27).
fn student_t_quantile_90(nu: f64) -> f64 {
    if nu >= 200.0 {
        let (x, x2) = (Q90_NORMAL, Q90_NORMAL * Q90_NORMAL);
        let g1 = (x2 + 1.0) * x / 4.0;
        let g2 = ((5.0 * x2 + 16.0) * x2 + 3.0) * x / 96.0;
        let g3 = (((3.0 * x2 + 19.0) * x2 + 17.0) * x2 - 15.0) * x / 384.0;
        let g4 = ((((79.0 * x2 + 776.0) * x2 + 1482.0) * x2 - 1920.0) * x2 - 945.0) * x / 92160.0;
        let r = 1.0 / nu;
        return x + r * (g1 + r * (g2 + r * (g3 + r * g4)));
    }
    // Two-sided tail probability P(|T_nu| >= x) = I_{nu / (nu + x^2)}(nu / 2, 1 / 2).
    // Strictly decreasing in x > 0; target two-sided tail = 0.20 (80% central coverage).
    let two_sided_tail = |x: f64| {
        let z = nu / (nu + x * x);
        regularized_incomplete_beta(0.5 * nu, 0.5, z)
    };
    let mut lo = 1.0_f64;
    let mut hi = 4.0_f64;
    for _ in 0..30 {
        if two_sided_tail(hi) <= 0.20 {
            break;
        }
        hi *= 2.0;
    }
    for _ in 0..64 {
        let mid = 0.5 * (lo + hi);
        if two_sided_tail(mid) > 0.20 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Online sufficient statistics for dimensionless innovations `z = (y - mu_raw) / sigma_raw`.
/// The next forecast's raw scale maps the standardized Student-t interval back to physical units.
#[derive(Debug, Clone)]
struct ConjugateResidualSegment {
    prior_kappa: f64,
    prior_alpha: f64,
    prior_scale_mult: f64,
    n: u64,
    mean_z: f64,
    m2_z: f64,
}

impl ConjugateResidualSegment {
    fn new(prior_kappa: f64, prior_alpha: f64, prior_scale_mult: f64) -> Self {
        Self {
            prior_kappa,
            prior_alpha,
            prior_scale_mult,
            n: 0,
            mean_z: 0.0,
            m2_z: 0.0,
        }
    }

    fn try_observe_z(&mut self, z: f64) -> Result<(), Refusal> {
        let next_n = self.n.checked_add(1).ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "ConjugateResidualSegment observation counter overflowed u64::MAX",
            )
        })?;
        let nf = next_n as f64;
        let delta = z - self.mean_z;
        let next_mean = self.mean_z + delta / nf;
        let delta2 = z - next_mean;
        let next_m2 = self.m2_z + delta * delta2;
        let kappa_n = self.prior_kappa + nf;
        let shrink_term = 0.5 * (self.prior_kappa * (nf / kappa_n)) * (next_mean * next_mean);
        if !(next_mean.is_finite() && next_m2.is_finite() && shrink_term.is_finite()) {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "overflow updating ConjugateResidualSegment moments",
            ));
        }
        self.n = next_n;
        self.mean_z = next_mean;
        self.m2_z = next_m2;
        Ok(())
    }

    fn predict_80(&self, raw: RawForecast) -> Result<PredictiveInterval80, Refusal> {
        // DESIGN (bd-9mk9): Use the declared proper prior for zero or one residual. Once the
        // segment has two residuals, use its mean and scatter with a flat location prior and
        // a small variance ridge. The ridge gives repeated residuals positive predictive scale.
        const VARIANCE_RIDGE_SHAPE: f64 = 0.01;
        let nf = self.n as f64;
        let prior_var = self.prior_scale_mult * self.prior_scale_mult;
        let (mu_z, pred_var_z, nu) = if self.n < 2 {
            let kappa_n = self.prior_kappa + nf;
            let mu_z = (nf * self.mean_z) / kappa_n;
            let alpha_n = self.prior_alpha + 0.5 * nf;
            let beta_0 = self.prior_alpha * prior_var;
            let beta_n = beta_0
                + 0.5 * self.m2_z
                + 0.5 * (self.prior_kappa * (nf / kappa_n)) * (self.mean_z * self.mean_z);
            let pred_var_z = (beta_n / alpha_n) * ((kappa_n + 1.0) / kappa_n);
            (mu_z, pred_var_z, 2.0 * alpha_n)
        } else {
            let nu = (nf - 1.0) + 2.0 * VARIANCE_RIDGE_SHAPE;
            let s2 = (self.m2_z + 2.0 * VARIANCE_RIDGE_SHAPE * prior_var) / nu;
            let pred_var_z = s2 * (1.0 + 1.0 / nf);
            (self.mean_z, pred_var_z, nu)
        };
        if !(pred_var_z.is_finite() && pred_var_z > 0.0) {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "LayeredRecalibrator predictive variance is non-finite or non-positive",
            ));
        }
        let t_crit = student_t_quantile_90(nu);
        let (raw_mean, raw_sd) = (raw.mean.value(), raw.std_dev.value());
        let half_width = t_crit * det::sqrt(pred_var_z) * raw_sd;
        let center = raw_mean + mu_z * raw_sd;
        let lower = center - half_width;
        let upper = center + half_width;
        if !(center.is_finite()
            && half_width.is_finite()
            && half_width > 0.0
            && lower.is_finite()
            && upper.is_finite())
        {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "LayeredRecalibrator interval bounds are non-finite",
            ));
        }
        Ok(PredictiveInterval80 {
            center: Qty::new(center),
            lower: Qty::new(lower),
            upper: Qty::new(upper),
            half_width: Qty::new(half_width),
        })
    }
}

fn validate_prior(config: LayeredConfig) -> Result<(), ScoreError> {
    let (kappa, alpha, mult) = (
        config.prior_kappa.value(),
        config.prior_alpha.value(),
        config.prior_scale_mult.value(),
    );
    if !(kappa.is_finite() && kappa > 0.0) {
        return Err(ScoreError::InvalidParameter {
            name: "prior_kappa",
            value: config.prior_kappa,
        });
    }
    if !(alpha.is_finite() && alpha >= 0.5) {
        return Err(ScoreError::InvalidParameter {
            name: "prior_alpha",
            value: config.prior_alpha,
        });
    }
    if !(mult.is_finite() && mult > 0.0) {
        return Err(ScoreError::InvalidParameter {
            name: "prior_scale_mult",
            value: Qty::new(mult),
        });
    }
    Ok(())
}

fn validate_raw_forecast(raw: RawForecast) -> Result<(), Refusal> {
    let (mean, sd) = (raw.mean.value(), raw.std_dev.value());
    if !(mean.is_finite() && sd.is_finite() && sd > 0.0) {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("invalid RawForecast (mean={mean}, std_dev={sd})"),
        ));
    }
    Ok(())
}

/// Layered epistemic stack combining Layer-5 [`DualSurpriseMonitor`] with a causal Layer-3
/// segmented Student-t discrepancy recalibrator (`BD-259`, plan §9.2, `GATE-PLUMB-E3`).
///
/// - Before L5 alarms: pass-through of raw L1/L2 forecasts (preserving `< 10%` sharpness loss on
///   correctly specified control mines, `GATE-PLUMB-E5`).
/// - After L5 alarms: opens a fresh post-alarm discrepancy segment strictly from post-alarm
///   resolutions (`t > t_alarm`, avoiding stopping-time selection bias and pre-fault staleness)
///   and emits finite-sample Student-t 80% intervals alongside raw L1/L2 intervals.
#[derive(Debug, Clone)]
pub struct LayeredRecalibrator {
    monitor: DualSurpriseMonitor,
    post_alarm: ConjugateResidualSegment,
}

impl LayeredRecalibrator {
    pub fn new(config: LayeredConfig) -> Result<Self, ScoreError> {
        validate_prior(config)?;
        let monitor = DualSurpriseMonitor::new(config.monitor)?;
        Ok(Self {
            monitor,
            post_alarm: ConjugateResidualSegment::new(
                config.prior_kappa.value(),
                config.prior_alpha.value(),
                config.prior_scale_mult.value(),
            ),
        })
    }

    /// Current Layer-5 surprise monitor snapshot.
    #[must_use]
    pub fn monitor_snapshot(&self) -> DualSurpriseSnapshot {
        self.monitor.snapshot()
    }

    /// Emit strictly causal raw L1/L2 and published L3 80% predictive intervals for the next period.
    pub fn predict(&self, raw: RawForecast) -> Result<LayeredPrediction, Refusal> {
        validate_raw_forecast(raw)?;
        let (mean, sd) = (raw.mean.value(), raw.std_dev.value());
        let raw_half = Q90_NORMAL * sd;
        let raw_lower = mean - raw_half;
        let raw_upper = mean + raw_half;
        if !(raw_half.is_finite()
            && raw_half > 0.0
            && raw_lower.is_finite()
            && raw_upper.is_finite())
        {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "RawForecast 80% interval bounds overflowed to non-finite",
            ));
        }
        let raw_interval_80 = PredictiveInterval80 {
            center: raw.mean,
            lower: Qty::new(raw_lower),
            upper: Qty::new(raw_upper),
            half_width: Qty::new(raw_half),
        };
        let alarmed = self.monitor.snapshot().any_alarm;
        let published_interval_80 = if alarmed {
            self.post_alarm.predict_80(raw)?
        } else {
            raw_interval_80
        };
        Ok(LayeredPrediction {
            raw_interval_80,
            published_interval_80,
            alarmed,
            post_alarm_resolutions: self.post_alarm.n,
        })
    }

    /// Log one realized outcome through L5 first, then update L3's post-alarm segment strictly for
    /// resolutions arriving after the alarm (`t > t_alarm`; plan §9.2 & `INV-008`). Atomic: if
    /// either L5 or L3 refuses, neither state is mutated.
    pub fn observe_resolution(
        &mut self,
        raw: RawForecast,
        outcome: ForecastOutcome,
    ) -> Result<DualSurpriseSnapshot, Refusal> {
        validate_raw_forecast(raw)?;
        let y = outcome.0.value();
        if !y.is_finite() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("non-finite ForecastOutcome {y}"),
            ));
        }
        let err = y - raw.mean.value();
        let z = err / raw.std_dev.value();
        if !(err.is_finite() && z.is_finite()) {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "overflow computing residual for LayeredRecalibrator",
            ));
        }
        let was_alarmed = self.monitor.snapshot().any_alarm;
        let mut next_post = self.post_alarm.clone();
        if was_alarmed {
            next_post.try_observe_z(z)?;
        }
        // L5 logs the resolution; if L5 fails, neither monitor nor post_alarm is mutated.
        let snap = self.monitor.observe(StandardizedResidual(Qty::new(z)))?;
        self.post_alarm = next_post;
        Ok(snap)
    }
}

/// Unsegmented single global conjugate posterior baseline (`GATE-PLUMB-E3`, plan §9.2):
/// uses the same Student-t predictive rule as [`LayeredRecalibrator`]
/// but pools all historical resolutions without alarm segmentation.
#[derive(Debug, Clone)]
pub struct GlobalPosteriorBaseline {
    segment: ConjugateResidualSegment,
}

impl GlobalPosteriorBaseline {
    pub fn new(config: LayeredConfig) -> Result<Self, ScoreError> {
        validate_prior(config)?;
        Ok(Self {
            segment: ConjugateResidualSegment::new(
                config.prior_kappa.value(),
                config.prior_alpha.value(),
                config.prior_scale_mult.value(),
            ),
        })
    }

    pub fn predict(&self, raw: RawForecast) -> Result<PredictiveInterval80, Refusal> {
        validate_raw_forecast(raw)?;
        self.segment.predict_80(raw)
    }

    pub fn observe_resolution(
        &mut self,
        raw: RawForecast,
        outcome: ForecastOutcome,
    ) -> Result<(), Refusal> {
        validate_raw_forecast(raw)?;
        let y = outcome.0.value();
        if !y.is_finite() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("non-finite ForecastOutcome {y}"),
            ));
        }
        let err = y - raw.mean.value();
        let z = err / raw.std_dev.value();
        if !(err.is_finite() && z.is_finite()) {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "overflow computing residual for GlobalPosteriorBaseline",
            ));
        }
        self.segment.try_observe_z(z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_claim::{AdditivityClass, Confidentiality, Representation, SpatialSupport};
    use fmine_core::anchor::SourceAnchor;
    use fmine_core::id::{ObjectId, PrefixKind};
    use fmine_core::rand::{PhiloxStream, RngKey};
    use fmine_evidence::{EpistemicStatus, KnowledgeState, KuKind};
    use fmine_numerics::eproc::BettingEProcess;

    #[test]
    fn test_student_t_quantile_90_known_answers() {
        // Closed-form elementary-sum values (verified independently via Python):
        // nu=1 -> tan(0.4*pi), nu=2 -> sqrt(32/9), even nu=2m -> exact finite-sum CDF root.
        let cases = [
            (1.0, 3.077_683_537_175_253, 1e-10),
            (2.0, 1.885_618_083_164_126_7, 1e-10),
            (4.0, 1.533_206_274_058_943_8, 1e-10),
            (10.0, 1.372_183_641_110_335_6, 1e-10),
            (1000.0, 1.282_398_721_460_927_1, 1e-10),
        ];
        for (nu, expected, tol) in cases {
            let got = student_t_quantile_90(nu);
            assert!(
                (got - expected).abs() <= tol,
                "t_0.90(nu={nu}): got {got}, expected {expected}"
            );
        }
    }

    #[test]
    fn test_layered_recalibrator_pass_through_before_alarm_and_atomic_refusal() {
        let base_cfg = LayeredConfig {
            monitor: DualSurpriseConfig {
                eproc_alpha: Qty::new(0.04),
                cusum_k: Qty::new(0.5),
                cusum_h: Qty::new(8.5),
                alarm_scale: Qty::new(1.5),
            },
            prior_kappa: Qty::new(0.25),
            prior_alpha: Qty::new(1.0),
            prior_scale_mult: Qty::new(1.0),
        };
        // Invalid prior parameters must fail closed.
        assert!(
            LayeredRecalibrator::new(LayeredConfig {
                prior_kappa: Qty::new(0.0),
                ..base_cfg
            })
            .is_err()
        );
        assert!(
            LayeredRecalibrator::new(LayeredConfig {
                prior_alpha: Qty::new(0.25),
                ..base_cfg
            })
            .is_err()
        );
        assert!(
            LayeredRecalibrator::new(LayeredConfig {
                prior_scale_mult: Qty::new(-1.0),
                ..base_cfg
            })
            .is_err()
        );
        assert!(
            GlobalPosteriorBaseline::new(LayeredConfig {
                prior_kappa: Qty::new(f64::NAN),
                ..base_cfg
            })
            .is_err()
        );

        let mut stack = LayeredRecalibrator::new(base_cfg).expect("valid layered stack");
        let mut global = GlobalPosteriorBaseline::new(base_cfg).expect("valid global baseline");
        let raw = RawForecast {
            mean: Qty::new(2.0),
            std_dev: Qty::new(0.2),
        };
        let pred = stack.predict(raw).expect("predict");
        assert!(!pred.alarmed);
        assert_eq!(pred.raw_interval_80, pred.published_interval_80);

        // Interval bound overflow refuses cleanly instead of returning +/-inf bounds.
        let huge = RawForecast {
            mean: Qty::new(1e308),
            std_dev: Qty::new(1e308),
        };
        assert_eq!(
            stack.predict(huge).unwrap_err().code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );
        assert_eq!(
            global.predict(huge).unwrap_err().code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );

        // Non-finite outcome refuses without mutating L5 or L3 state.
        let before = stack.monitor_snapshot();
        assert_eq!(
            stack
                .observe_resolution(raw, ForecastOutcome(Qty::new(f64::NAN)))
                .unwrap_err()
                .code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );
        assert_eq!(stack.monitor_snapshot(), before);
        assert_eq!(
            global
                .observe_resolution(raw, ForecastOutcome(Qty::new(f64::NAN)))
                .unwrap_err()
                .code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );

        // Extreme standardized residual (z = 1e200) overflows moments and refuses atomically.
        let before_iv = global.predict(raw).expect("before huge z");
        assert_eq!(
            global
                .observe_resolution(
                    RawForecast {
                        mean: Qty::new(0.0),
                        std_dev: Qty::new(1e-100),
                    },
                    ForecastOutcome(Qty::new(1e100)),
                )
                .unwrap_err()
                .code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );
        assert_eq!(global.predict(raw).expect("unchanged"), before_iv);

        // Large physical units with moderate standardized residual (z = 10) succeed without overflow.
        global
            .observe_resolution(
                RawForecast {
                    mean: Qty::new(0.0),
                    std_dev: Qty::new(1e199),
                },
                ForecastOutcome(Qty::new(1e200)),
            )
            .expect("dimensionless z=10 succeeds");
    }

    #[test]
    fn test_dispersion_recalibration_uses_segment_scatter_after_two_resolutions() {
        let cfg = LayeredConfig {
            monitor: DualSurpriseConfig {
                eproc_alpha: Qty::new(0.04),
                cusum_k: Qty::new(0.5),
                cusum_h: Qty::new(8.5),
                alarm_scale: Qty::new(1.5),
            },
            prior_kappa: Qty::new(0.25),
            prior_alpha: Qty::new(1.0),
            prior_scale_mult: Qty::new(1.0),
        };
        let raw = RawForecast {
            mean: Qty::new(10.0),
            std_dev: Qty::new(2.0),
        };
        let mut layered = LayeredRecalibrator::new(cfg).expect("layered stack");
        let mut global = GlobalPosteriorBaseline::new(cfg).expect("global baseline");
        let alarm = layered
            .observe_resolution(raw, ForecastOutcome(Qty::new(42.0)))
            .expect("planted alarm");
        assert_eq!(alarm.first_any_alarm, Some(1));
        let check = |layered: &LayeredRecalibrator,
                     global: &GlobalPosteriorBaseline,
                     count,
                     center: f64,
                     width: f64| {
            let point = layered.predict(raw).expect("post-alarm interval");
            assert!(point.alarmed);
            assert_eq!(point.post_alarm_resolutions, count);
            assert_eq!(
                point.published_interval_80,
                global.predict(raw).expect("comparator interval")
            );
            assert!((point.published_interval_80.center.value() - center).abs() < 1e-12);
            assert!((point.published_interval_80.half_width.value() - width).abs() < 1e-10);
        };

        // FACT: Known widths integrate the Student-t density over the central 0.8 mass.
        // For z = [-1, 3], mean = 1, M2 = 8 and the predictive scale squared is 8.02 * 1.5 / 1.02.
        check(&layered, &global, 0, 10.0, 8.432_740_427_116);
        layered
            .observe_resolution(raw, ForecastOutcome(Qty::new(8.0)))
            .expect("first post-alarm residual");
        global
            .observe_resolution(raw, ForecastOutcome(Qty::new(8.0)))
            .expect("first comparator residual");
        check(&layered, &global, 1, 8.4, 3.763_250_015_529);

        let mut repeated = layered.clone();
        let mut repeated_global = global.clone();
        repeated
            .observe_resolution(raw, ForecastOutcome(Qty::new(8.0)))
            .expect("identical residual");
        repeated_global
            .observe_resolution(raw, ForecastOutcome(Qty::new(8.0)))
            .expect("identical comparator residual");
        check(&repeated, &repeated_global, 2, 8.0, 1.033_754_476_646);

        layered
            .observe_resolution(raw, ForecastOutcome(Qty::new(16.0)))
            .expect("dispersed residual");
        global
            .observe_resolution(raw, ForecastOutcome(Qty::new(16.0)))
            .expect("dispersed comparator residual");
        check(&layered, &global, 2, 12.0, 20.700_917_262_581);
    }

    #[test]
    fn test_layered_recalibrator_scale_equivariance_heteroscedasticity_and_determinism() {
        let cfg = LayeredConfig {
            monitor: DualSurpriseConfig {
                eproc_alpha: Qty::new(0.04),
                cusum_k: Qty::new(0.5),
                cusum_h: Qty::new(8.5),
                alarm_scale: Qty::new(1.5),
            },
            prior_kappa: Qty::new(0.25),
            prior_alpha: Qty::new(1.0),
            prior_scale_mult: Qty::new(1.0),
        };
        let scale = 1_000_000.0;
        let mut a = LayeredRecalibrator::new(cfg).expect("stack a");
        let mut a_dup = LayeredRecalibrator::new(cfg).expect("stack a_dup");
        let mut b = LayeredRecalibrator::new(cfg).expect("stack b");
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: 0x0259_5CA1,
            partition: 259,
            domain: 9,
            var_group: 1,
            realization: 0,
            brick: 0,
        });

        for t in 0..50 {
            let sd = if t % 2 == 0 { 0.05 } else { 0.50 };
            let mean = 10.0 + 0.1 * (t as f64);
            let raw_a = RawForecast {
                mean: Qty::new(mean),
                std_dev: Qty::new(sd),
            };
            let raw_b = RawForecast {
                mean: Qty::new(mean * scale),
                std_dev: Qty::new(sd * scale),
            };
            let pred_a = a.predict(raw_a).expect("pred a");
            let pred_dup = a_dup.predict(raw_a).expect("pred dup");
            let pred_b = b.predict(raw_b).expect("pred b");

            // Bitwise determinism across identical runs.
            assert_eq!(
                pred_a.published_interval_80.center.value().to_bits(),
                pred_dup.published_interval_80.center.value().to_bits()
            );
            assert_eq!(
                pred_a.published_interval_80.half_width.value().to_bits(),
                pred_dup.published_interval_80.half_width.value().to_bits()
            );

            // Exact scale equivariance across 10^6 unit rescaling.
            assert_eq!(pred_a.alarmed, pred_b.alarmed);
            assert_eq!(pred_a.post_alarm_resolutions, pred_b.post_alarm_resolutions);
            let (ac, ah) = (
                pred_a.published_interval_80.center.value(),
                pred_a.published_interval_80.half_width.value(),
            );
            let (bc, bh) = (
                pred_b.published_interval_80.center.value(),
                pred_b.published_interval_80.half_width.value(),
            );
            let rel_center = (bc - ac * scale).abs() / (ac.abs() * scale).max(1.0);
            let rel_hw = (bh - ah * scale).abs() / (ah * scale);
            assert!(
                rel_center < 1e-12 && rel_hw < 1e-12,
                "t={t}: scale equivariance drift rel_center={rel_center}, rel_hw={rel_hw}"
            );

            // Inject +2.0 sigma standardized shift from t >= 15.
            let z_true = if t < 15 {
                rng.next_normal()
            } else {
                2.0 + rng.next_normal()
            };
            let y_a = ForecastOutcome(Qty::new(mean + z_true * sd));
            let y_b = ForecastOutcome(Qty::new((mean + z_true * sd) * scale));
            a.observe_resolution(raw_a, y_a).expect("obs a");
            a_dup.observe_resolution(raw_a, y_a).expect("obs dup");
            b.observe_resolution(raw_b, y_b).expect("obs b");
        }

        // Heteroscedastic proportionality: after adapting, odd sd (0.50) gives exactly 10x the
        // half-width of even sd (0.05) at the same state.
        assert!(a.monitor_snapshot().any_alarm);
        let iv_small = a
            .predict(RawForecast {
                mean: Qty::new(10.0),
                std_dev: Qty::new(0.05),
            })
            .expect("small sd")
            .published_interval_80;
        let iv_large = a
            .predict(RawForecast {
                mean: Qty::new(10.0),
                std_dev: Qty::new(0.50),
            })
            .expect("large sd")
            .published_interval_80;
        let ratio = iv_large.half_width.value() / iv_small.half_width.value();
        assert!(
            (ratio - 10.0).abs() < 1e-12,
            "heteroscedastic half-width ratio expected 10.0, got {ratio}"
        );
    }

    /// Review of 6a8cf66d (2026-11-27): the incomplete-beta solve lost digits to cancellation as `nu` grew
    /// (1.2e-9 at 8e5, and 86 rises stepping by 1,000 over [1e5, 1e6]), and from 1e6 the value dropped to the
    /// normal quantile, 8.4e-7 low.
    #[test]
    fn test_student_t_quantile_90_matches_reference_and_decreases_through_large_nu() {
        // SciPy 1.18 `scipy.stats.t.ppf(0.9, nu)`.
        for (nu, reference) in [
            (1.0, 3.077_683_537_175_254_4),
            (2.0, 1.885_618_083_164_127_2),
            (5.0, 1.475_884_048_824_481),
            (30.0, 1.310_415_025_391_395_5),
            (199.0, 1.285_820_209_259_409_3),
            (200.0, 1.285_798_793_994_801_5),
            (1000.0, 1.282_398_721_460_924_3),
            (1e5, 1.281_560_031_449_361_4),
            (2e6, 1.281_551_988_837_126_5),
        ] {
            let q = student_t_quantile_90(nu);
            assert!(
                (q - reference).abs() < 3e-13,
                "t_0.90(nu={nu}) = {q}, reference {reference}"
            );
        }
        let mut prev = f64::INFINITY;
        let mut nu = 1.0;
        while nu <= 2e6 {
            let q = student_t_quantile_90(nu);
            assert!(
                q < prev && q > Q90_NORMAL,
                "t_0.90(nu={nu}) = {q} is not below {prev} and above the normal quantile"
            );
            prev = q;
            nu += if nu < 1000.0 { 1.0 } else { 1000.0 };
        }
        assert_eq!(
            student_t_quantile_90(f64::INFINITY).to_bits(),
            Q90_NORMAL.to_bits()
        );
    }

    #[test]
    fn test_dual_surprise_monitor_atomic_refusal_and_sticky_alarms() {
        let cfg = |eproc_alpha, cusum_k, cusum_h, alarm_scale| DualSurpriseConfig {
            eproc_alpha: Qty::new(eproc_alpha),
            cusum_k: Qty::new(cusum_k),
            cusum_h: Qty::new(cusum_h),
            alarm_scale: Qty::new(alarm_scale),
        };
        assert!(DualSurpriseMonitor::new(cfg(0.0, 0.5, 6.8, 1.5)).is_err());
        assert!(DualSurpriseMonitor::new(cfg(1.0, 0.5, 6.8, 1.5)).is_err());
        assert!(DualSurpriseMonitor::new(cfg(0.05, 0.0, 6.8, 1.5)).is_err());
        assert!(DualSurpriseMonitor::new(cfg(0.05, 0.5, -1.0, 1.5)).is_err());
        assert!(DualSurpriseMonitor::new(cfg(0.05, 0.5, 6.8, 0.99)).is_err());

        let mut mon = DualSurpriseMonitor::new(cfg(0.05, 0.5, 4.0, 1.5)).expect("valid monitor");
        assert_eq!(mon.l3_scale().value(), 1.0);
        assert!(!mon.snapshot().any_alarm);

        let before = mon.snapshot();
        assert_eq!(
            mon.observe(StandardizedResidual(Qty::new(f64::NAN)))
                .unwrap_err()
                .code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );
        assert_eq!(mon.snapshot(), before);

        // Sustained positive mean shift trips CUSUM quickly; quiet observations afterward never erase it.
        for _ in 0..10 {
            mon.observe(StandardizedResidual(Qty::new(2.0)))
                .expect("finite");
        }
        let alarmed = mon.snapshot();
        assert!(alarmed.cusum_alarm && alarmed.any_alarm);
        assert_eq!(mon.l3_scale().value(), 1.5);
        let first_cu = alarmed.first_cusum_alarm.expect("cusum crossing");
        for _ in 0..20 {
            mon.observe(StandardizedResidual(Qty::new(0.0)))
                .expect("finite");
        }
        let after_quiet = mon.snapshot();
        assert!(after_quiet.cusum_alarm && after_quiet.any_alarm);
        assert_eq!(after_quiet.first_cusum_alarm, Some(first_cu));
        assert_eq!(mon.l3_scale().value(), 1.5);
    }

    #[test]
    fn test_dual_surprise_monitor_catches_variance_inflation_via_dispersion_eproc() {
        let mut mon = DualSurpriseMonitor::new(DualSurpriseConfig {
            eproc_alpha: Qty::new(0.05),
            cusum_k: Qty::new(0.5),
            cusum_h: Qty::new(6.8),
            alarm_scale: Qty::new(1.5),
        })
        .expect("valid monitor");
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: 0x051D_159E,
            partition: 51,
            domain: 1,
            var_group: 1,
            realization: 0,
            brick: 0,
        });
        // Pure zero-mean 2.2x variance explosion: dispersion e-process must alarm.
        for _ in 0..200 {
            let z = 2.2 * rng.next_normal();
            mon.observe(StandardizedResidual(Qty::new(z)))
                .expect("finite");
        }
        let snap = mon.snapshot();
        assert!(
            snap.eproc_dispersion_alarm && snap.eproc_alarm && snap.any_alarm,
            "expected dispersion e-process to detect 2.2x variance shift: {snap:?}"
        );
    }

    /// bd-hp2j.2: the literal is the bits `det::ln(2π)` returns, so the log score depends on no platform libm.
    #[test]
    fn test_ln_2pi_literal_matches_det() {
        let from_det = det::ln(2.0 * std::f64::consts::PI);
        assert_eq!(
            LN_2PI.to_bits(),
            from_det.to_bits(),
            "det::ln(2π) = {from_det:?}"
        );
    }

    /// The bd-hp2j.3 log line: kernel, input count, the folded Philox key and counter prefix, digest, host.
    fn digest_line(kernel: &str, key: RngKey, digest: &str) -> String {
        let (k, c) = key.to_philox_key_and_hi_ctr();
        format!(
            "{{\"kernel\":\"{kernel}\",\"n\":10000,\"rng_key\":\"{:08x}{:08x}{:08x}{:08x}\",\"digest\":\"{digest}\",\
             \"target\":\"{}-{}\"}}",
            k[0],
            k[1],
            c[0],
            c[1],
            std::env::consts::ARCH,
            std::env::consts::OS
        )
    }

    // TARGETs, first observed on aarch64-macos (bd-hp2j.3). Never regenerated on another host: a difference
    // there is the failure this test exists to catch.
    const GAUSSIAN_CRPS_10K: &str =
        "d3a20c177f23259db387f4451373c8662dbd4d3178ec2b24e6b0e05d05b75f65";
    const GAUSSIAN_LOG_SCORE_10K: &str =
        "b59d447a25e88d6a669ac00492a8bb883be9a28ac4db057865be3cf659a8b1a8";
    // bd-311 replaced the spatial monitor's scores (PIT and |PIT - 1/2|) with the plan's tanh scores and aGRAPA
    // stakes. The probe's PIT bits are unchanged; its wealth and alarm bits are not. Re-pinned on aarch64-macos;
    // the value before was 0652013fb792cbe11d0da7eb5b378ca8f2af427cdd42447f3a9fd792348af9c5.
    const CALIB_REST_10K: &str = "9b06b492532266132b0df763ea0937e90f56bde07ef230789678c7a36134aedd";

    #[test]
    fn test_golden_digest_calib_rest_10k() {
        let d = golden_digest_calib_rest_10k();
        let key = RngKey {
            partition: 2,
            ..SCORE_DIGEST_KEY
        };
        println!("{}", digest_line("calib_rest", key, &d));
        assert_eq!(d, CALIB_REST_10K);
    }

    /// A digest of refusals would agree across hosts and prove nothing, so every part must produce values.
    #[test]
    fn test_calib_rest_digest_runs_every_part_and_changes_with_key() {
        let key = RngKey {
            partition: 2,
            ..SCORE_DIGEST_KEY
        };
        let bits = calib_rest_bits(key);
        assert_eq!(bits.len(), 30_000 + 100 + 4 + 4_000);
        assert!(!bits.contains(&u64::MAX));
        assert!(bits[30_104..].chunks(4).any(|sample| sample[1] == 1));
        let other = RngKey {
            seed_root: key.seed_root + 1,
            ..key
        };
        assert_ne!(digest_calib_rest(other), digest_calib_rest(key));
    }

    #[test]
    fn test_golden_digest_gaussian_crps_10k() {
        let d = golden_digest_gaussian_crps_10k();
        println!("{}", digest_line("gaussian_crps", SCORE_DIGEST_KEY, &d));
        assert_eq!(d, GAUSSIAN_CRPS_10K);
    }

    #[test]
    fn test_golden_digest_gaussian_log_score_10k() {
        let d = golden_digest_gaussian_log_score_10k();
        println!(
            "{}",
            digest_line("gaussian_log_score", SCORE_DIGEST_KEY, &d)
        );
        assert_eq!(d, GAUSSIAN_LOG_SCORE_10K);
    }

    #[test]
    fn test_score_digest_inputs_cover_tails_and_change_with_key() {
        let inputs = score_digest_inputs(SCORE_DIGEST_KEY);
        let z = |&(m, s, y): &(Qty<ForecastValue>, Qty<ForecastValue>, Qty<ForecastValue>)| {
            (y.value() - m.value()) / s.value()
        };
        assert!(inputs.iter().any(|t| z(t) > 8.0) && inputs.iter().any(|t| z(t) < -8.0));
        assert!(
            inputs
                .iter()
                .all(|t| gaussian_crps(t.0.value(), t.1.value(), t.2.value()).is_ok())
        );
        let other = RngKey {
            seed_root: SCORE_DIGEST_KEY.seed_root + 1,
            ..SCORE_DIGEST_KEY
        };
        assert_ne!(
            digest_gaussian_crps(other),
            golden_digest_gaussian_crps_10k()
        );
        assert_ne!(
            digest_gaussian_log_score(other),
            golden_digest_gaussian_log_score_10k()
        );
    }

    #[test]
    fn test_frozen_forecast_ledger_immutability() {
        let mut ledger = ForecastLedger::new();
        let fid = ledger
            .register("grade_control_carlin", 1_000, 2_000, 3.5, 0.4)
            .expect("valid pre-freeze registration");

        // Registering after freeze_time must fail with FMINE-REF-206 (late registration, INV-008).
        let err_late = ledger
            .register("grade_control_carlin", 2_500, 2_000, 3.5, 0.4)
            .expect_err("must reject post-freeze registration");
        assert_eq!((err_late.code, err_late.exit_code), ("FMINE-REF-206", 3));

        // Recording outcome after freeze_time succeeds once, then refuses mutation.
        ledger
            .record_outcome(fid, 3_000, 3.6)
            .expect("first outcome");
        let err_mut = ledger
            .record_outcome(fid, 3_500, 4.0)
            .expect_err("must reject outcome mutation");
        assert_eq!((err_mut.code, err_mut.exit_code), ("FMINE-REF-507", 6));
    }

    /// BD-328.S3: each ledger refusal carries the code whose plan meaning matches it; none is 403 (unknown
    /// moisture vs TML, a shipment-safety code).
    #[test]
    fn test_ledger_refusals_by_condition() {
        let mut ledger = ForecastLedger::new();
        let code = |r: Refusal| (r.code, r.exit_code);
        // test_late_forecast_refuses_206
        let late = ledger.register("m", 3, 2, 1.0, 1.0).expect_err("late");
        assert_eq!(code(late), ("FMINE-REF-206", 3));
        // test_nonpositive_std_dev_refuses_109 (the other half of register's old combined check)
        for (mean, sd) in [
            (1.0, 0.0),
            (1.0, -1.0),
            (f64::NAN, 1.0),
            (1.0, f64::INFINITY),
        ] {
            let bad = ledger.register("m", 1, 2, mean, sd).expect_err("domain");
            assert_eq!(code(bad), ("FMINE-REF-109", 3), "{mean} {sd}");
        }
        // Registering the same record twice is a frozen-record mutation.
        let fid = ledger.register("m", 1, 2, 1.0, 1.0).expect("first");
        let dup = ledger.register("m", 1, 2, 1.0, 1.0).expect_err("dup");
        assert_eq!(code(dup), ("FMINE-REF-507", 6));
        // test_outcome_before_freeze_refuses_206 (the other half of record_outcome's old combined check)
        let early = ledger.record_outcome(fid, 2, 1.0).expect_err("early");
        assert_eq!(code(early), ("FMINE-REF-206", 3));
        let nan = ledger.record_outcome(fid, 3, f64::NAN).expect_err("nan");
        assert_eq!(code(nan), ("FMINE-REF-109", 3));
        // An unknown id is no claim in the domain.
        let other = ObjectId::from_canonical_bytes(PrefixKind::Forecast, b"absent");
        let unknown = ledger.record_outcome(other, 3, 1.0).expect_err("unknown");
        assert_eq!(code(unknown), ("FMINE-REF-201", 3));
        // test_outcome_overwrite_refuses_507
        ledger.record_outcome(fid, 3, 1.0).expect("first outcome");
        let again = ledger.record_outcome(fid, 4, 2.0).expect_err("overwrite");
        assert_eq!(code(again), ("FMINE-REF-507", 6));
    }

    #[test]
    fn test_proper_scoring_rules_crps_and_winkler() {
        // Perfect mean has lower CRPS than biased mean.
        let c_good = gaussian_crps(2.0, 0.5, 2.0).expect("valid").value();
        let c_bad = gaussian_crps(4.0, 0.5, 2.0).expect("valid").value();
        assert!(c_good < c_bad);

        // Winkler score penalizes observations outside [lo, hi]: width 2 plus (2 / 0.2) * 1 = 12.
        let w_in = winkler_interval_score(1.0, 3.0, 0.20, 2.0)
            .expect("valid")
            .value();
        let w_out = winkler_interval_score(1.0, 3.0, 0.20, 4.0)
            .expect("valid")
            .value();
        assert!((w_in - 2.0).abs() < 1e-12);
        assert!((w_out - 12.0).abs() < 1e-12);
    }

    /// BD-048 known answers, from `scripts/oracle/score_known_answers.py`: CRPS integrated from its definition
    /// (Simpson, CPython `erfc`), not from the closed form used here, and the log score from CPython's `log`. Rows are
    /// `(mean, std_dev, y, crps, log_score)`; N(0, 1) at 0 gives (√2 − 1)/√π and ln(2π)/2.
    #[test]
    fn test_crps_and_log_score_known_answers() {
        let rows = [
            (
                0.0,
                1.0,
                0.0,
                0.233_694_977_255_099_83,
                0.918_938_533_204_672_7,
            ),
            (
                0.0,
                1.0,
                1.0,
                0.602_441_357_627_615_1,
                1.418_938_533_204_672_7,
            ),
            (
                0.0,
                1.0,
                -2.5,
                1.939_818_690_810_345_6,
                4.043_938_533_204_672,
            ),
            (
                2.0,
                0.5,
                2.0,
                0.116_847_488_627_549_93,
                0.225_791_352_644_727_38,
            ),
            (4.0, 0.5, 2.0, 1.717_912_353_484_474, 8.225_791_352_644_727),
            (
                100.0,
                25.0,
                160.0,
                46.031_282_615_096_73,
                7.017_814_358_072_873,
            ),
            (
                -3.0,
                0.01,
                -2.97,
                0.024_365_747_250_863_2,
                0.813_768_347_216_523_1,
            ),
            (1.0, 3.0, 9.0, 6.314_521_076_418_091, 5.573_106_377_428_338),
        ];
        let close = |got: f64, want: f64| (got - want).abs() <= 1e-12 * want.abs();
        for (mean, sd, y, crps, log) in rows {
            let got = gaussian_crps(mean, sd, y).expect("valid").value();
            assert!(
                close(got, crps),
                "CRPS N({mean}, {sd}) at {y}: {got} vs {crps}"
            );
            let got = gaussian_log_score(mean, sd, y).expect("valid").value();
            assert!(
                close(got, log),
                "log score N({mean}, {sd}) at {y}: {got} vs {log}"
            );
        }
    }

    /// Regression for the 2026-10-29 finding (bd-8wrk): alpha used to be clamped to [1e-6, 1 − 1e-6], an inverted
    /// interval became width 0, and a non-positive std_dev was floored to 1e-12. Each now refuses.
    #[test]
    fn test_scores_refuse_out_of_domain_inputs() {
        assert_eq!(
            winkler_interval_score(1.0, 3.0, 0.0, 2.0),
            Err(ScoreError::AlphaOutOfDomain(Qty::new(0.0)))
        );
        assert_eq!(
            winkler_interval_score(1.0, 3.0, 1.0, 2.0),
            Err(ScoreError::AlphaOutOfDomain(Qty::new(1.0)))
        );
        assert_eq!(
            winkler_interval_score(3.0, 1.0, 0.2, 2.0),
            Err(ScoreError::InvertedInterval {
                lo: Qty::new(3.0),
                hi: Qty::new(1.0)
            })
        );
        assert_eq!(
            winkler_interval_score(1.0, 3.0, 0.2, f64::NAN),
            Err(ScoreError::NonFinite)
        );
        assert_eq!(
            gaussian_crps(2.0, 0.0, 2.0),
            Err(ScoreError::NonPositiveStdDev(Qty::new(0.0)))
        );
        assert_eq!(
            gaussian_log_score(2.0, -1.0, 2.0),
            Err(ScoreError::NonPositiveStdDev(Qty::new(-1.0)))
        );
        assert_eq!(
            gaussian_log_score(f64::INFINITY, 1.0, 2.0),
            Err(ScoreError::NonFinite)
        );
        // A degenerate interval (lo == hi) is valid and scores its miss penalty only.
        assert_eq!(
            winkler_interval_score(2.0, 2.0, 0.5, 3.0),
            Ok(Qty::new(4.0))
        );
    }

    /// BD-048: independent limiting answers; no candidate-generated oracle or clamped input.
    #[test]
    fn test_scores_preserve_representable_extreme_values() {
        let tiny = f64::from_bits(1);
        // The interval has zero width and the miss is alpha, so the penalty is exactly two.
        for alpha in [tiny, 1e-310] {
            assert_eq!(
                winkler_interval_score(0.0, 0.0, alpha, alpha),
                Ok(Qty::new(2.0))
            );
            assert_eq!(
                winkler_interval_score(0.0, 0.0, alpha, -alpha),
                Ok(Qty::new(2.0))
            );
            assert_eq!(
                winkler_interval_score(0.0, 0.0, alpha, 0.0),
                Ok(Qty::new(0.0))
            );
        }
        // At these scales the CRPS differs from absolute error by less than one ulp.
        for sd in [tiny, 1e-310] {
            for y in [-1.0, 1.0, f64::MAX] {
                assert_eq!(gaussian_crps(0.0, sd, y), Ok(Qty::new(y.abs())));
            }
        }
        // FACT: CPython math.erfc/log at standardized residual two give these independent answers.
        // The unscaled endpoint subtraction overflows, but both proper scores are representable.
        for (mean, y) in [(-1e308, 1e308), (1e308, -1e308)] {
            let crps = gaussian_crps(mean, 1e308, y).unwrap().value() / 1e308;
            assert!((crps - 1.452_791_821_685_903_3).abs() < 1e-12);
            let log = gaussian_log_score(mean, 1e308, y).unwrap().value();
            assert!((log - 712.115_147_175_370_8).abs() < 1e-12);
        }
    }

    #[test]
    fn test_scores_refuse_unrepresentable_arithmetic() {
        for result in [
            gaussian_crps(-f64::MAX, 1.0, f64::MAX),
            gaussian_log_score(-f64::MAX, 1.0, f64::MAX),
            gaussian_log_score(0.0, f64::from_bits(1), 1.0),
            winkler_interval_score(-f64::MAX, f64::MAX, 0.2, 0.0),
            winkler_interval_score(0.0, 0.0, f64::from_bits(1), 1.0),
        ] {
            assert!(
                matches!(result, Err(ScoreError::Arithmetic { .. })),
                "{result:?}"
            );
        }
    }

    /// `evaluate_model` had no test. Known answer over three resolved forecasts, plus the entry refusals that keep
    /// unscorable records out of the ledger (so no record is ever skipped during evaluation).
    #[test]
    fn test_evaluate_model_known_answer_and_entry_refusals() {
        let mut ledger = ForecastLedger::new();
        let mut ids = Vec::new();
        for (i, mean) in [10.0, 20.0, 30.0].into_iter().enumerate() {
            let t = 1_000 * (i as i64 + 1);
            ids.push(
                ledger
                    .register("m", t, t + 100, mean, 1.0)
                    .expect("register"),
            );
        }
        // Outcomes: exactly on the mean, inside the 80% band, far outside it.
        for (fid, y) in ids.iter().zip([10.0, 20.5, 35.0]) {
            ledger.record_outcome(*fid, 10_000, y).expect("outcome");
        }
        let report = ledger.evaluate_model("m").expect("scorable");
        assert_eq!(report.n_scored, 3);
        assert!((report.empirical_coverage_80.value() - 2.0 / 3.0).abs() < 1e-12);
        assert!((report.mean_standardized_bias.value() - 5.5 / 3.0).abs() < 1e-12);
        assert_eq!(report.flag, CalibrationFlag::Descriptive);
        let z80 = 1.281_551_565_544_600_4_f64;
        let width = 2.0 * z80;
        let expected_winkler = (3.0 * width + (2.0 / 0.2) * (35.0 - (30.0 + z80))) / 3.0;
        assert!((report.mean_winkler_80.value() - expected_winkler).abs() < 1e-9);
        assert_eq!(
            ledger.evaluate_model("absent").expect("empty").flag,
            CalibrationFlag::Unscored
        );

        assert!(
            ledger.register("m", 1, 2, 1.0, 0.0).is_err(),
            "zero std_dev refused"
        );
        assert!(
            ledger.register("m", 1, 2, 1.0, f64::NAN).is_err(),
            "NaN std_dev refused"
        );
        assert!(
            ledger.register("m", 1, 2, f64::NAN, 1.0).is_err(),
            "NaN mean refused"
        );
        // The ledger has already recorded outcomes at 10_000; this independent record must advance time.
        let fid = ledger
            .register("n", 11_000, 12_000, 1.0, 1.0)
            .expect("register");
        assert!(
            ledger.record_outcome(fid, 13_000, f64::NAN).is_err(),
            "NaN outcome refused"
        );
        assert!(
            ledger.record_outcome(fid, 13_000, 1.0).is_ok(),
            "the refused write left the record open"
        );
    }

    #[test]
    fn reference_blend_preserves_spread_across_cost_scales_and_refuses_bad_components() {
        let prior = ReferenceClassPrior {
            class_id: "synthetic",
            epsilon: Qty::new(0.5),
            ref_mean_multiplier: Qty::new(1.0),
            ref_std_multiplier: Qty::new(1e-12),
        };
        let (mean, sd) = prior.blend(1e12, 1.0).expect("identical components");
        assert_eq!(mean.value(), 1e12);
        assert!((sd.value() - 1.0).abs() < 1e-15, "{}", sd.value());
        let (_, different) = prior.blend(1e12, 7.0).expect("two different spreads");
        assert!((different.value() - 5.0).abs() < 2e-15);
        let (_, tiny) = prior.blend(0.0, 1e-200).expect("finite weighted spread");
        assert!((tiny.value() / 1e-200 - 0.5_f64.sqrt()).abs() < 1e-15);
        let huge = ReferenceClassPrior {
            ref_std_multiplier: Qty::new(0.5),
            ..prior
        };
        let (mean, sd) = huge
            .blend(1e300, 5e299)
            .expect("representable despite squared overflow");
        assert_eq!(mean.value(), 1e300);
        assert!((sd.value() / 5e299 - 1.0).abs() < 1e-15);
        let opposite = ReferenceClassPrior {
            ref_mean_multiplier: Qty::new(-1.0),
            ref_std_multiplier: Qty::new(0.0),
            ..prior
        };
        assert_eq!(
            opposite.blend(f64::MAX, 0.0),
            Ok((Qty::new(0.0), Qty::new(f64::MAX)))
        );
        let zero = ReferenceClassPrior {
            epsilon: Qty::new(0.0),
            ref_mean_multiplier: Qty::new(2.0),
            ..prior
        };
        assert_eq!(
            zero.blend(f64::MAX, 1.0),
            Ok((Qty::new(f64::MAX), Qty::new(1.0)))
        );
        let one = ReferenceClassPrior {
            epsilon: Qty::new(1.0),
            ..prior
        };
        assert_eq!(
            one.blend(1e12, f64::MAX),
            Ok((Qty::new(1e12), Qty::new(1.0)))
        );
        assert!(
            ReferenceClassPrior {
                ref_std_multiplier: Qty::new(-1.0),
                ..prior
            }
            .blend(1.0, 1.0)
            .is_err()
        );
        assert!(
            ReferenceClassPrior {
                ref_mean_multiplier: Qty::new(f64::NAN),
                ..prior
            }
            .blend(1.0, 1.0)
            .is_err()
        );
        assert!(
            ReferenceClassPrior {
                ref_mean_multiplier: Qty::new(2.0),
                ..prior
            }
            .blend(f64::MAX, 0.0)
            .is_err()
        );
    }

    #[test]
    fn test_reference_class_epsilon_contamination_gb32() {
        // Reko Diq Phase 1 internal estimate $5.6B blended with greenfield reference class.
        let (mean, std) = ReferenceClassPrior::GREENFIELD_PORPHYRY_CAPEX
            .blend(5_600.0, 400.0)
            .expect("valid");
        let (mean, std) = (mean.value(), std.value());
        let bad = ReferenceClassPrior {
            epsilon: Qty::new(1.5),
            ..ReferenceClassPrior::GREENFIELD_PORPHYRY_CAPEX
        };
        assert_eq!(
            bad.blend(5_600.0, 400.0),
            Err(ScoreError::InvalidParameter {
                name: "epsilon",
                value: Qty::new(1.5)
            })
        );
        assert!(
            ReferenceClassPrior::GREENFIELD_PORPHYRY_CAPEX
                .blend(5_600.0, -1.0)
                .is_err()
        );
        assert!(mean > 5_600.0, "reference class must lift expected capex");
        assert!(std > 400.0, "reference class must widen capex dispersion");

        // Verify NL-8 auto-downgrade on biased calibration flag.
        let mut claim = Claim::new(
            "reko_diq_capex",
            mean,
            "5992.0",
            Representation::Gaussian { mean, std_dev: std },
            SpatialSupport::PeriodAggregate,
            AdditivityClass::ExtensiveAdditive,
            EvidenceClass::ModelledCalibrated,
            EpistemicStatus::KnownUnknown(KuKind::Parametric),
            KnowledgeState::Estimated,
            Confidentiality::public(),
            vec![],
            vec![],
            vec![SourceAnchor::new("esia.pdf", [0; 32], "p.1")],
        );
        let unscored = claim.clone();
        apply_calibration_gate(&mut claim, CalibrationFlag::Biased);
        assert!(claim.calibration_failed);
        assert_eq!(claim.evidence, EvidenceClass::ModelledUncalibrated);
        // The lowered class is a new claim that supersedes the old one (§8.1), and its id names its body.
        assert_eq!(claim.supersedes, Some(unscored.claim_id));
        assert_ne!(claim.claim_id, unscored.claim_id);
        assert_eq!(claim.check_id(), Ok(()));
        assert_eq!(
            claim.color().map(|_| ()).map_err(|e| e.code),
            Err("FMINE-REF-205")
        );

        // Unscored loses the class but has not failed.
        let mut unscored = unscored;
        apply_calibration_gate(&mut unscored, CalibrationFlag::Unscored);
        assert!(!unscored.calibration_failed);
        assert_eq!(unscored.evidence, EvidenceClass::ModelledUncalibrated);

        // A passing flag leaves the class alone, and no flag raises one.
        let mut assumed = unscored.clone();
        assumed.evidence = EvidenceClass::Assumed;
        apply_calibration_gate(&mut assumed, CalibrationFlag::Calibrated);
        assert_eq!(assumed.evidence, EvidenceClass::Assumed);
    }

    /// BD-049: what each of the five flags does to a calibrated Claim, and that a run of flags only ever lowers it.
    /// A later Calibrated flag neither clears a failure nor gives the class back (NL-4, NL-8).
    #[test]
    fn test_calibration_gate_per_flag_and_over_a_run_of_flags() {
        let calibrated = Claim::new(
            "grade_forecast",
            1.2,
            "1.2",
            Representation::Gaussian {
                mean: 1.2,
                std_dev: 0.1,
            },
            SpatialSupport::PeriodAggregate,
            AdditivityClass::IntensiveWeighted,
            EvidenceClass::ModelledCalibrated,
            EpistemicStatus::KnownUnknown(KuKind::Parametric),
            KnowledgeState::Estimated,
            Confidentiality::public(),
            vec![],
            vec![],
            vec![SourceAnchor::new("model_card.md", [0; 32], "s.1")],
        );
        use CalibrationFlag::*;
        for (flag, failed, evidence) in [
            (Calibrated, false, EvidenceClass::ModelledCalibrated),
            (Overconfident, true, EvidenceClass::ModelledUncalibrated),
            (Biased, true, EvidenceClass::ModelledUncalibrated),
            (Unscored, false, EvidenceClass::ModelledUncalibrated),
            (Descriptive, false, EvidenceClass::ModelledUncalibrated),
        ] {
            let mut claim = calibrated.clone();
            apply_calibration_gate(&mut claim, flag);
            assert_eq!(
                (claim.calibration_failed, claim.evidence),
                (failed, evidence),
                "{flag:?}"
            );
            let mut again = claim.clone();
            apply_calibration_gate(&mut again, flag);
            assert_eq!(again, claim, "{flag:?} applied twice");
        }

        let mut claim = calibrated.clone();
        let mut trace = Vec::new();
        for flag in [
            Calibrated,
            Descriptive,
            Calibrated,
            Overconfident,
            Unscored,
            Calibrated,
            Biased,
            Descriptive,
        ] {
            apply_calibration_gate(&mut claim, flag);
            trace.push((claim.calibration_failed, claim.evidence));
        }
        let (ok, lost, failed) = (
            (false, EvidenceClass::ModelledCalibrated),
            (false, EvidenceClass::ModelledUncalibrated),
            (true, EvidenceClass::ModelledUncalibrated),
        );
        assert_eq!(
            trace,
            [ok, lost, lost, failed, failed, failed, failed, failed]
        );
    }

    /// bd-8wrk: the monitor's constructor used to floor nugget and sill at 1e-6, range at 1 m, and clamp the
    /// neighbourhood to 1..=16. Out-of-domain parameters now refuse.
    #[test]
    fn test_spatial_monitor_refuses_out_of_domain_parameters() {
        let p = |name: &'static str, value: f64| {
            Err(ScoreError::InvalidParameter {
                name,
                value: Qty::new(value),
            })
        };
        assert_eq!(
            SpatialFrontPitMonitor::new(0.0, 0.75, Qty::new(30.0), 6, 0.02).map(|_| ()),
            p("nugget_var", 0.0)
        );
        assert_eq!(
            SpatialFrontPitMonitor::new(0.25, -1.0, Qty::new(30.0), 6, 0.02).map(|_| ()),
            p("sill_var", -1.0)
        );
        assert_eq!(
            SpatialFrontPitMonitor::new(0.25, 0.75, Qty::new(0.5), 6, 0.02).map(|_| ()),
            p("range_m", 0.5)
        );
        assert_eq!(
            SpatialFrontPitMonitor::new(0.25, 0.75, Qty::new(30.0), 0, 0.02).map(|_| ()),
            p("max_neighbors", 0.0)
        );
        assert_eq!(
            SpatialFrontPitMonitor::new(0.25, 0.75, Qty::new(30.0), 17, 0.02).map(|_| ()),
            p("max_neighbors", 17.0)
        );
        assert_eq!(
            SpatialFrontPitMonitor::new(0.25, 0.75, Qty::new(30.0), 6, 1.0).map(|_| ()),
            Err(ScoreError::AlphaOutOfDomain(Qty::new(1.0)))
        );
        // bd-a482: half of the smallest subnormal rounds to 0, which the e-processes refuse instead of clamping.
        assert_eq!(
            SpatialFrontPitMonitor::new(0.25, 0.75, Qty::new(30.0), 6, f64::from_bits(1))
                .map(|_| ()),
            Err(ScoreError::AlphaOutOfDomain(Qty::new(f64::from_bits(1))))
        );
    }

    /// bd-a482: a NaN value used to reach the e-processes as a NaN PIT and turn their wealth to NaN, and an
    /// infinite one gave a PIT of 1 and joined the history.
    #[test]
    fn test_spatial_monitor_refuses_non_finite_sample_and_changes_nothing() {
        let mut monitor = SpatialFrontPitMonitor::new(0.25, 0.75, Qty::new(30.0), 6, 0.05)
            .expect("valid parameters");
        let sample = |x, observed_value| SpatialSample {
            x: Qty::new(x),
            y: Qty::new(0.0),
            z: Qty::new(0.0),
            prior_mean: Qty::new(1.0),
            observed_value: Qty::new(observed_value),
        };
        monitor
            .observe_sample(sample(0.0, 1.4))
            .expect("finite sample");
        let eprocs = (
            monitor.location_eproc.clone(),
            monitor.dispersion_eproc.clone(),
        );
        for bad in [
            sample(0.0, f64::NAN),
            sample(0.0, f64::INFINITY),
            sample(f64::NAN, 1.0),
        ] {
            let refusal = monitor.observe_sample(bad).expect_err("refused");
            assert_eq!(refusal.code, RefusalCode::OutsidePhysicalDomain109.as_str());
            assert_eq!(
                (
                    monitor.location_eproc.clone(),
                    monitor.dispersion_eproc.clone()
                ),
                eprocs
            );
            assert_eq!(monitor.history.len(), 1);
            assert_eq!(monitor.location_eproc.n_steps(), 1);
        }
        monitor
            .observe_sample(sample(5.0, 0.6))
            .expect("finite sample");
        assert_eq!(monitor.history.len(), 2);
    }

    /// Simpson on [-12, 12] with compensated summation, on `fmine_core::det`.
    fn normal_expectation(f: impl Fn(f64) -> f64) -> f64 {
        let (a, n) = (-12.0_f64, 240_000_u32);
        let h = 24.0 / f64::from(n);
        let (mut sum, mut carry) = (0.0_f64, 0.0_f64);
        for i in 0..=n {
            let z = a + f64::from(i) * h;
            let weight = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            let term = weight * f(z) * det::exp(-0.5 * z * z);
            let next = sum + term;
            carry += if sum.abs() >= term.abs() {
                (sum - next) + term
            } else {
                (term - next) + sum
            };
            sum = next;
        }
        (sum + carry) * h / 3.0 / det::sqrt(2.0 * std::f64::consts::PI)
    }

    /// The scores' constants against `scripts/oracle/front_pit_constants.py`, and that both scores have null
    /// mean 0 once centred.
    #[test]
    fn test_front_pit_score_constants_known_answers() {
        let c0 = normal_expectation(|z| det::tanh((z * z - 1.0) / 2.0));
        let q_loc = normal_expectation(|z| location_score(z) * location_score(z));
        let q_disp = normal_expectation(|z| dispersion_score(z) * dispersion_score(z));
        for (name, got, pinned) in [
            ("c0", c0, DISPERSION_SCORE_CENTRE),
            ("q_loc", q_loc, LOCATION_SCORE_SECOND_MOMENT),
            ("q_disp", q_disp, DISPERSION_SCORE_SECOND_MOMENT),
        ] {
            assert!((got - pinned).abs() <= 1e-14, "{name}: {got} vs {pinned}");
        }
        assert!(normal_expectation(location_score).abs() <= 1e-15);
        assert!(normal_expectation(dispersion_score).abs() <= 1e-14);
        // The declared dispersion range holds the score's infimum (z = 0) and supremum.
        let (lo, hi) = DISPERSION_SCORE_RANGE;
        assert!(lo < dispersion_score(0.0) && dispersion_score(1e300) < hi);
    }

    /// The acceptance test below draws its truth from `predictive`, so it cannot see a wrong predictive. These are
    /// the Gaussian conditionals worked by hand: with total variance t = nugget + sill and C(h) = sill e^(-h/r),
    /// one neighbour gives mean prior + C(h) r1 / t and variance t - C(h)^2 / t; two give the 2 x 2 solve.
    #[test]
    fn test_front_pit_predictive_known_answers() {
        let (nugget, sill, range) = (0.2, 0.8, 40.0);
        let total = nugget + sill;
        let c = |h: f64| sill * (-h / range).exp();
        let mut monitor =
            SpatialFrontPitMonitor::new(nugget, sill, Qty::new(range), 1, 0.05).expect("valid");
        assert_eq!(
            monitor.predictive(3.0, 4.0, 0.0, 2.5).expect("finite"),
            (2.5, total.sqrt())
        );
        let at = |x, y, prior_mean, observed_value| SpatialSample {
            x: Qty::new(x),
            y: Qty::new(y),
            z: Qty::new(0.0),
            prior_mean: Qty::new(prior_mean),
            observed_value: Qty::new(observed_value),
        };
        monitor
            .observe_sample(at(0.0, 0.0, 1.0, 1.6))
            .expect("finite");
        // The farther point, 50 m away, must not be used with one neighbour.
        monitor
            .observe_sample(at(60.0, 0.0, 1.0, -3.0))
            .expect("finite");
        let (mean, sd) = monitor.predictive(6.0, 8.0, 0.0, 2.0).expect("finite");
        let ch = c(10.0);
        assert!((mean - (2.0 + ch * 0.6 / total)).abs() <= 1e-14, "{mean}");
        assert!(
            (sd - (total - ch * ch / total).sqrt()).abs() <= 1e-14,
            "{sd}"
        );

        let mut two =
            SpatialFrontPitMonitor::new(nugget, sill, Qty::new(range), 2, 0.05).expect("valid");
        two.observe_sample(at(0.0, 0.0, 1.0, 1.6)).expect("finite");
        two.observe_sample(at(20.0, 0.0, 1.0, 0.7)).expect("finite");
        let (mean, sd) = two.predictive(10.0, 0.0, 0.0, 1.0).expect("finite");
        // Symmetric case: both neighbours 10 m away, 20 m apart, so the weights are equal: w = C(10) / (t + C(20)).
        let w = c(10.0) / (total + c(20.0));
        assert!((mean - (1.0 + w * (0.6 - 0.3))).abs() <= 1e-14, "{mean}");
        assert!(
            (sd - (total - 2.0 * w * c(10.0)).sqrt()).abs() <= 1e-14,
            "{sd}"
        );

        let refusal = two
            .predictive(f64::NAN, 0.0, 0.0, 1.0)
            .expect_err("refused");
        assert_eq!(refusal.code, RefusalCode::OutsidePhysicalDomain109.as_str());
    }

    /// Seed of the bd-311 acceptance runs, fixed before the first run.
    const FRONT_PIT_SEED: u64 = 0x0042_4433_3131;
    /// From `scripts/oracle/front_pit_constants.py`: the location shift and the spread factor at which the
    /// model's 80% interval covers 58%.
    const SHIFT_58: f64 = 1.054_676_155_906_398_2;
    const SPREAD_58: f64 = 1.589_183_779_920_438_2;

    fn front_key(partition: u32, run: u32) -> RngKey {
        RngKey {
            seed_root: FRONT_PIT_SEED,
            partition,
            domain: 1,
            var_group: 1,
            realization: run,
            brick: 0,
        }
    }

    /// Polygon `k` of a bench mined row by row: 20 polygons a row at 10 m, rows 10 m apart, on a prior-mean trend.
    fn polygon(k: usize) -> (f64, f64, f64) {
        let (x, y) = ((k % 20) as f64 * 10.0, (k / 20) as f64 * 10.0);
        (x, y, 2.0 + 0.002 * (x + y))
    }

    /// One run of the monitor on synthetic truth: each polygon is drawn as `mean + sd * z` from the monitor's own
    /// predictive, so with `z ~ N(0, 1)` the run is an exact draw from the registered Vecchia joint law. Returns
    /// the residuals and the first alarm (1-based). Checks at every polygon that the PIT is `Phi(z)`.
    fn front_run(
        draw: &mut dyn FnMut() -> f64,
        horizon: usize,
        stop_at_alarm: bool,
    ) -> (Vec<f64>, Option<usize>) {
        let mut monitor = SpatialFrontPitMonitor::new(0.2, 0.8, Qty::new(40.0), 8, 0.05)
            .expect("valid parameters");
        let mut zs = Vec::with_capacity(horizon);
        let mut first = None;
        for k in 0..horizon {
            let (x, y, prior_mean) = polygon(k);
            let (mean, sd) = monitor.predictive(x, y, 0.0, prior_mean).expect("finite");
            let z = draw();
            let (u, alarm) = monitor
                .observe_sample(SpatialSample {
                    x: Qty::new(x),
                    y: Qty::new(y),
                    z: Qty::new(0.0),
                    prior_mean: Qty::new(prior_mean),
                    observed_value: Qty::new(mean + sd * z),
                })
                .expect("finite");
            assert!(
                (u.value() - norm_cdf(z)).abs() <= 1e-12,
                "polygon {k}: PIT {}, Phi(z) {}",
                u.value(),
                norm_cdf(z)
            );
            zs.push(z);
            if alarm && first.is_none() {
                first = Some(k + 1);
                if stop_at_alarm {
                    break;
                }
            }
        }
        (zs, first)
    }

    /// First alarm (1-based) of a pair of e-processes fed `scores(z)` for each residual.
    fn pair_alarm<A, B>(
        zs: &[f64],
        mut a: A,
        mut b: B,
        step: impl Fn(&mut A, &mut B, f64) -> bool,
    ) -> Option<usize> {
        zs.iter()
            .position(|&z| step(&mut a, &mut b, z))
            .map(|i| i + 1)
    }

    fn median(times: &[Option<usize>], censor: usize) -> usize {
        let mut t: Vec<usize> = times.iter().map(|x| x.unwrap_or(censor + 1)).collect();
        t.sort_unstable();
        t[t.len() / 2]
    }

    /// bd-311 acceptance (plan §39 BD-311: median alarm ≤ 25 polygons for the 58%-coverage location shift and
    /// ≤ 40 for the dispersion shift; null false-alarm rate ≤ α over 600 polygons). Declared before the first run:
    /// - end to end, 200 null runs of 600 polygons through the monitor: the PIT is `Phi(z)` at every polygon, and
    ///   each run's first alarm is the one the pair of score e-processes gives on its residuals;
    /// - those e-processes, configured as the monitor configures them, on 20,000 null runs of 600 i.i.d. N(0, 1)
    ///   residuals: false-alarm rate ≤ α = 0.05;
    /// - end to end, 200 runs each: every run alarms within 300 polygons; median ≤ 25 under z ~ N(1.0547, 1) and
    ///   ≤ 40 under z ~ N(0, 1.5892²), the two shifts that take 80% coverage to 58%.
    ///
    /// Added after the first run (694 of 20,000 alarmed): the one-sided 95% Clopper–Pearson upper bound on that
    /// false-alarm rate is ≤ α too, the statistic GATE-PLUMB-E5 asks of a correctly specified control.
    ///
    /// Planted negatives on the same residuals: the dispersion score left uncentred breaks the false-alarm bound,
    /// and the scores this monitor used before bd-311 (the PIT and |PIT - 1/2| on `BettingEProcess`) miss the
    /// dispersion criterion.
    #[test]
    fn test_spatial_front_pit_detects_58pct_coverage_shift_and_keeps_ville_bound() {
        let q90 = 1.281_551_565_544_600_4;
        let cover = |lo: f64, hi: f64| norm_cdf(hi) - norm_cdf(lo);
        assert!((cover(-q90 - SHIFT_58, q90 - SHIFT_58) - 0.58).abs() < 1e-9);
        assert!((cover(-q90 / SPREAD_58, q90 / SPREAD_58) - 0.58).abs() < 1e-9);

        let fresh = SpatialFrontPitMonitor::new(0.2, 0.8, Qty::new(40.0), 8, 0.05)
            .expect("valid parameters");
        let pair = |zs: &[f64], centre: f64| {
            let disp_range = (det::tanh(-0.5) - centre, 1.0 - centre);
            let disp = ScoreBettingEProcess::new(
                disp_range.0,
                disp_range.1,
                DISPERSION_SCORE_SECOND_MOMENT,
                STAKE_TRUNCATION,
                0.025,
            )
            .expect("valid");
            pair_alarm(zs, fresh.location_eproc.clone(), disp, |loc, disp, z| {
                loc.observe(location_score(z)).expect("in range");
                disp.observe(det::tanh((z * z - 1.0) / 2.0) - centre)
                    .expect("in range");
                loc.rejected_null() || disp.rejected_null()
            })
        };
        let monitor_pair = |zs: &[f64]| {
            pair_alarm(
                zs,
                fresh.location_eproc.clone(),
                fresh.dispersion_eproc.clone(),
                |loc, disp, z| {
                    loc.observe(location_score(z)).expect("in range");
                    disp.observe(dispersion_score(z)).expect("in range");
                    loc.rejected_null() || disp.rejected_null()
                },
            )
        };
        let before_bd311 = |zs: &[f64]| {
            let eproc = |m| BettingEProcess::new(m, 0.025).expect("valid");
            pair_alarm(zs, eproc(0.5), eproc(0.25), |mean, spread, z| {
                let u = norm_cdf(z);
                mean.observe(u).expect("in [0, 1]");
                spread.observe((u - 0.5).abs()).expect("in [0, 1]");
                mean.rejected_null() || spread.rejected_null()
            })
        };

        // End to end under the null.
        let mut e2e_alarms = 0;
        for run in 0..200 {
            let mut rng = PhiloxStream::new(front_key(1, run));
            let (zs, first) = front_run(&mut || rng.next_normal(), 600, false);
            assert_eq!(first, monitor_pair(&zs), "null run {run}");
            e2e_alarms += usize::from(first.is_some());
        }

        // The false-alarm rate, on i.i.d. residuals.
        let (runs, mut alarms, mut uncentred) = (20_000_u32, 0_u32, 0_u32);
        for run in 0..runs {
            let mut rng = PhiloxStream::new(front_key(2, run));
            let zs: Vec<f64> = (0..600).map(|_| rng.next_normal()).collect();
            alarms += u32::from(monitor_pair(&zs).is_some());
            uncentred += u32::from(pair(&zs, 0.0).is_some());
        }
        let fpr = f64::from(alarms) / f64::from(runs);
        let (_, fpr_upper) = fmine_numerics::exact_feas::power::clopper_pearson(
            u64::from(alarms),
            u64::from(runs),
            0.10,
        )
        .expect("alarms <= runs");
        let fpr_uncentred = f64::from(uncentred) / f64::from(runs);

        // End to end under the two 58% alternatives.
        let shifted = |partition: u32, shift: f64, spread: f64| {
            let mut now = Vec::new();
            let mut old = Vec::new();
            for run in 0..200 {
                let mut rng = PhiloxStream::new(front_key(partition, run));
                let (_, first) = front_run(&mut || shift + spread * rng.next_normal(), 300, true);
                now.push(first);
                let mut rng = PhiloxStream::new(front_key(partition, run));
                let zs: Vec<f64> = (0..300)
                    .map(|_| shift + spread * rng.next_normal())
                    .collect();
                old.push(before_bd311(&zs));
            }
            (now, old)
        };
        let (location, location_old) = shifted(3, SHIFT_58, 1.0);
        let (dispersion, dispersion_old) = shifted(4, 0.0, SPREAD_58);
        let (m_loc, m_disp) = (median(&location, 300), median(&dispersion, 300));
        let (o_loc, o_disp) = (median(&location_old, 300), median(&dispersion_old, 300));
        println!(
            "bd-311: null end to end {e2e_alarms}/200 alarmed; false-alarm rate {fpr:.4} over {runs} runs of 600, \
             one-sided 95% upper bound {fpr_upper:.4} (uncentred dispersion score {fpr_uncentred:.4}); median \
             alarm {m_loc} polygons (location), {m_disp} (dispersion); before bd-311 {o_loc} and {o_disp}"
        );
        assert!(fpr <= 0.05, "false-alarm rate {fpr}");
        assert!(fpr_upper <= 0.05, "false-alarm upper bound {fpr_upper}");
        assert!(location.iter().chain(&dispersion).all(Option::is_some));
        assert!(m_loc <= 25, "location median {m_loc}");
        assert!(m_disp <= 40, "dispersion median {m_disp}");
        assert!(fpr_uncentred > 0.05, "uncentred {fpr_uncentred}");
        assert!(o_disp > 40, "the scores before bd-311 gave {o_disp}");
    }

    #[test]
    fn test_vecchia_spatial_front_pit_eprocess_gb08() {
        // 1. Under well-specified spatial innovations, monitor does not trip false alarm.
        let mut monitor_ok = SpatialFrontPitMonitor::new(0.25, 0.75, Qty::new(30.0), 6, 0.02)
            .expect("valid parameters");
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: 777,
            partition: 1,
            domain: 1,
            var_group: 1,
            realization: 0,
            brick: 0,
        });
        for i in 0..80 {
            let x = (i as f64) * 50.0; // Wide spacing so marginal innovation ~ N(0, 1)
            let y = rng.next_normal();
            let (_, alarm) = monitor_ok
                .observe_sample(SpatialSample {
                    x: Qty::new(x),
                    y: Qty::new(0.0),
                    z: Qty::new(0.0),
                    prior_mean: Qty::new(0.0),
                    observed_value: Qty::new(y),
                })
                .unwrap();
            assert!(!alarm, "unexpected false alarm under null at step {i}");
        }

        // 2. Under systematic +1.5g/t unmodeled high-grade shear zone, monitor trips alarm.
        let mut monitor_shift = SpatialFrontPitMonitor::new(0.25, 0.75, Qty::new(30.0), 6, 0.05)
            .expect("valid parameters");
        let mut tripped = false;
        for i in 0..60 {
            let x = (i as f64) * 10.0;
            let (_, alarm) = monitor_shift
                .observe_sample(SpatialSample {
                    x: Qty::new(x),
                    y: Qty::new(0.0),
                    z: Qty::new(0.0),
                    prior_mean: Qty::new(1.0),
                    observed_value: Qty::new(2.8),
                })
                .unwrap();
            if alarm {
                tripped = true;
                break;
            }
        }
        assert!(
            tripped,
            "Vecchia spatial PIT e-process must detect shifted bench grade"
        );
    }
}
