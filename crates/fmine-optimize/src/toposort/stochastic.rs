//! Stochastic LOM evaluation on calibrated Strata realizations, out-of-sample Value of the
//! Stochastic Solution (`VSS`) with paired confidence intervals, `SaaGap` and `VssCertificate`
//! construction, and Pushback guards `G-PUSH-4` and `G-PUSH-5` (`BD-270`, plan §15.2, §15.9).
//! Determinism: BitwisePortable (exact `i128` summation for paired means, `fmine_core::det`
//! `sqrt`/`norm_ppf` for confidence intervals, canonical BLAKE3 digests).

use std::collections::BTreeSet;

use fmine_core::cert::InputDigest;
use fmine_core::codec::Encoder;
use fmine_core::det;
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_core::plan_cert::{
    PlanCalibrationStatus, PlanCertificate, PlanHorizon, SaaGap, VssCertificate,
};
use fmine_core::rand::RngKey;
use fmine_evidence::{Refusal, RefusalCode};

/// Minimum out-of-sample evaluation realizations mandated by guard `G-PUSH-4` (plan §15.9).
pub const MIN_OOS_EVAL_REALIZATIONS: usize = 200;

/// Maximum realizations admitted in a single VSS evaluation call.
pub const MAX_REALIZATIONS: usize = 50_000;

/// Provenance record linking calibrated realization adjustments to an M2–M5 Touchstone reconciliation
/// posterior cut (`BD-270`, plan §15.2 & §20.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReconciliationCalibrationRecord {
    /// Touchstone reconciliation evidence cut ID (e.g. `"cut-m5-p12"`).
    pub evidence_cut_id: String,
    /// Number of reconciled historical periods (`>= 1`).
    pub reconciled_periods: u32,
    /// Applied multiplicative bias factor numerator/denominator in basis points (`10_000` = `1.0000`,
    /// e.g. `9_200` = `-8.0%` calibrated Strata correction).
    pub applied_factor_bps: u32,
}

/// Pushback guards G-PUSH-5/6 after checking independent outcomes (plan §15.9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StochasticPlanPolicy {
    /// Both lower limits are positive at ≥95% and M-PUSH-1 passed.
    StochasticRecommended,
    /// Missing, failed or inconclusive evidence keeps the deterministic baseline.
    DeterministicDefaultStochasticAdvisory,
}

impl StochasticPlanPolicy {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StochasticRecommended => "stochastic_recommended",
            Self::DeterministicDefaultStochasticAdvisory => {
                "deterministic_default_stochastic_advisory"
            }
        }
    }
}

/// Descriptive arithmetic for two aligned series. Array lengths and labels cannot
/// establish pairing or independence. Only [`SignedVss`] can enter a plan builder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StochasticVssRequest {
    pub det_plan_id: String,
    pub sto_plan_id: String,
    pub opt_set_id: String,
    pub eval_set_id: String,
    /// Two-sided confidence level in basis points (e.g. `9500` for 95% CI, `9000` for 90% CI).
    pub conf_bps: u16,
    /// Optional M2–M5 reconciliation calibration provenance applied to the Strata realizations.
    pub calibration_record: Option<ReconciliationCalibrationRecord>,
    /// Paired in-sample scaled values of the deterministic baseline plan on `opt_set_id`.
    pub det_opt_values_scaled: Vec<i128>,
    /// Paired in-sample scaled values of the stochastic plan on `opt_set_id`.
    pub sto_opt_values_scaled: Vec<i128>,
    /// Paired out-of-sample scaled values of the deterministic baseline plan on `eval_set_id` (`>= 200`).
    pub det_eval_values_scaled: Vec<i128>,
    /// Paired out-of-sample scaled values of the stochastic plan on `eval_set_id` (`>= 200`).
    pub sto_eval_values_scaled: Vec<i128>,
}

/// Conditional statistics given the caller's pairing assumption. Only a signed
/// comparison with independent checks can recommend a plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StochasticVssEvaluation {
    pub det_plan_id: String,
    pub sto_plan_id: String,
    pub det_oos_mean_scaled: i128,
    pub sto_oos_mean_scaled: i128,
    pub vss_oos_mean_scaled: i128,
    pub vss_oos_se_scaled: i128,
    pub vss_in_sample_scaled: i128,
    pub optimism_scaled: i128,
    /// Out-of-sample SAA sampling gap certificate for the stochastic plan (`FMT-PCERT-1` compatible).
    pub sto_saa_gap: SaaGap,
    /// Out-of-sample paired VSS certificate (`FMT-PCERT-1` compatible).
    pub vss_certificate: VssCertificate,
    /// Calibration provenance attached to this stochastic evaluation.
    pub calibration_record: Option<ReconciliationCalibrationRecord>,
    /// Bitwise-portable BLAKE3 digest of all inputs and certified bounds.
    pub digest_hex: String,
}

impl StochasticVssEvaluation {
    #[must_use]
    pub fn positive_interval(&self) -> bool {
        self.vss_certificate.vss_oos_lo_scaled > 0
    }

    /// `INV-002`: stochastic LOM evaluation never authorizes execution or classifies reserves.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }
}

/// DESIGN (bd-tzgq). One independent world per row. The world pin identifies
/// simulated inputs, never their economic value or a caller's set name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draw {
    pub stream: RngKey,
    pub world_sha256: Digest32,
    pub scenario_sha256: Digest32,
    /// Whole-world observation in the units and scale pinned by support_sha256.
    pub support_value_scaled: i128,
}

/// Both plans must commit to this design before their comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VssDesign {
    pub origin: String,
    pub inputs_sha256: Digest32,
    pub support_sha256: Digest32,
    pub discounts_sha256: Digest32,
    pub horizon: PlanHorizon,
    pub calibration: ReconciliationCalibrationRecord,
    pub calibration_sha256: Digest32,
    pub conf_bps: u16,
    pub opt_set_id: String,
    pub eval_set_id: String,
    pub optimization: Vec<Draw>,
    pub evaluation: Vec<Draw>,
    /// Independent challenge worlds. Empty admits descriptive comparisons only.
    pub truth: Vec<Draw>,
}

impl VssDesign {
    /// Canonical bytes for the `vss_design` input. Check streams and worlds
    /// separately across both sets, including within-set repetitions.
    pub fn bytes(&self) -> Result<Vec<u8>, Refusal> {
        if !is_valid_id(&self.origin)
            || !is_valid_id(&self.opt_set_id)
            || !is_valid_id(&self.eval_set_id)
            || self.opt_set_id == self.eval_set_id
            || !(2..=MAX_REALIZATIONS).contains(&self.optimization.len())
            || !(MIN_OOS_EVAL_REALIZATIONS..=MAX_REALIZATIONS).contains(&self.evaluation.len())
            || (!self.truth.is_empty()
                && !(MIN_OOS_EVAL_REALIZATIONS..=MAX_REALIZATIONS).contains(&self.truth.len()))
            || !(1..10_000).contains(&self.conf_bps)
            || !is_valid_id(&self.calibration.evidence_cut_id)
            || self.calibration.reconciled_periods == 0
            || self.calibration.applied_factor_bps == 0
        {
            return Err(push4_refusal(
                "invalid VSS design, calibration or sample counts",
            ));
        }
        let mut enc = Encoder::new_frame(*b"VDSN", 2);
        enc.put_str("paired-difference/normal-two-sided/outward-rounded/v1");
        enc.put_str("whole-world/midrank-pit/central80/ks-squared-2/positive95/v1");
        enc.put_str(&self.origin);
        for pin in [
            self.inputs_sha256,
            self.support_sha256,
            self.discounts_sha256,
            self.calibration_sha256,
        ] {
            if pin == Digest32::default() {
                return Err(push4_refusal(
                    "missing VSS source, support, discount or calibration pin",
                ));
            }
            enc.put_fixed(pin.as_bytes());
        }
        enc.put_u8(self.horizon.tag());
        enc.put_str(&self.calibration.evidence_cut_id);
        enc.put_u32(self.calibration.reconciled_periods);
        enc.put_u32(self.calibration.applied_factor_bps);
        enc.put_u16(self.conf_bps);
        let mut streams = BTreeSet::new();
        let mut worlds = BTreeSet::new();
        for (id, rows) in [
            (self.opt_set_id.as_str(), &self.optimization),
            (self.eval_set_id.as_str(), &self.evaluation),
            ("independent-truth", &self.truth),
        ] {
            enc.put_str(id);
            enc.put_u64(rows.len() as u64);
            for (i, draw) in rows.iter().enumerate() {
                let key = draw.stream;
                if draw.world_sha256 == Digest32::default()
                    || draw.scenario_sha256 == Digest32::default()
                    || !streams.insert(key.to_philox_key_and_hi_ctr())
                    || !worlds.insert(draw.world_sha256)
                {
                    return Err(push4_refusal(format!(
                        "G-PUSH-4: missing membership or repeated stream/world at {id}[{i}]"
                    )));
                }
                enc.put_u64(key.seed_root);
                enc.put_u32(key.partition);
                enc.put_u32(key.domain);
                enc.put_u32(key.var_group);
                enc.put_u32(key.realization);
                enc.put_u64(key.brick);
                enc.put_fixed(draw.world_sha256.as_bytes());
                enc.put_fixed(draw.scenario_sha256.as_bytes());
                enc.put_i128(draw.support_value_scaled);
            }
        }
        Ok(enc.finish())
    }
}

/// Payoffs in the sealed plan's scaled currency, keyed at valuation.
#[derive(Clone, Debug)]
pub struct PlanPayoffs {
    pub plan_digest: Digest32,
    pub optimization: Vec<(Draw, i128)>,
    pub evaluation: Vec<(Draw, i128)>,
    pub truth: Vec<(Draw, i128)>,
}

/// DESIGN (bd-n9k9). Compare a frozen predictive ensemble with independent
/// whole worlds on the declared support. These are diagnostic thresholds,
/// never a site calibration claim or a significance test on individual blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnsembleCheck {
    pub worlds: u32,
    pub covered80: u32,
    pub pit_distance_bps: u32,
    pub monitor_passed: bool,
    pub truth_mean_scaled: i128,
    pub truth_lo_scaled: i128,
    pub truth_hi_scaled: i128,
}

fn challenge(design: &VssDesign, diffs: &[i128]) -> Result<EnsembleCheck, Refusal> {
    let sorted = |rows: &[Draw]| {
        let mut values: Vec<_> = rows.iter().map(|d| d.support_value_scaled).collect();
        values.sort_unstable();
        values
    };
    let predictions = sorted(&design.evaluation);
    let outcomes = sorted(&design.truth);
    let (m, n) = (predictions.len() as u128, outcomes.len() as u128);
    let mut covered = 0;
    let mut distance = 0;
    // Midrank PIT uses denominator 2m. Check both sides of every empirical
    // jump, including ties. All products fit u128 under MAX_REALIZATIONS.
    for (i, x) in outcomes.iter().enumerate() {
        let rank = (predictions.partition_point(|v| v < x)
            + predictions.partition_point(|v| v <= x)) as u128;
        if (m..=9 * m).contains(&(5 * rank)) {
            covered += 1;
        }
        for j in [i, i + 1] {
            distance = distance.max((rank * n).abs_diff(2 * m * j as u128));
        }
    }
    // DESIGN. Central coverage in [70%,90%] and D² ≤ 2(1/m + 1/n).
    // Compare before rounding the displayed distance to basis points.
    let monitor_passed =
        (7 * n..=9 * n).contains(&(10 * covered)) && distance * distance <= 8 * m * n * (m + n);
    let (q, rem, mean, _, se) = mean_and_se_scaled(diffs)?;
    let z = det::norm_ppf(0.5 + 0.5 * (f64::from(design.conf_bps) / 10_000.0));
    let (lo, hi) = ci_bounds_scaled(q, rem, mean, z, se, "independent truth")?;
    Ok(EnsembleCheck {
        worlds: n as u32,
        covered80: covered as u32,
        pit_distance_bps: (distance * 10_000).div_ceil(2 * m * n) as u32,
        monitor_passed,
        truth_mean_scaled: mean,
        truth_lo_scaled: lo,
        truth_hi_scaled: hi,
    })
}

/// Only constructed after checking both sealed plans and every keyed payoff.
/// The seals bind caller evidence. They do not attest generator independence,
/// the truth of the calibration history or the identity of a human signer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairedVss {
    stochastic_plan: Digest32,
    result: StochasticVssEvaluation,
    check: Option<EnsembleCheck>,
    evidence: Vec<u8>,
}

impl PairedVss {
    pub fn evaluate(
        design: &VssDesign,
        calibration_bytes: &[u8],
        det: &PlanCertificate,
        baseline: &PlanPayoffs,
        sto: &PlanCertificate,
        candidate: &PlanPayoffs,
    ) -> Result<Self, Refusal> {
        let design_pin = sha256(&design.bytes()?);
        if calibration_bytes.is_empty() || sha256(calibration_bytes) != design.calibration_sha256 {
            return Err(push4_refusal("missing or changed reconciliation evidence"));
        }
        if det.currency_code != sto.currency_code
            || det.value_scale_denominator != sto.value_scale_denominator
            || det.calibration != sto.calibration
        {
            return Err(push4_refusal(
                "VSS plan currency, scale or calibration differs",
            ));
        }
        for (plan, payoffs) in [(det, baseline), (sto, candidate)] {
            plan.verify().map_err(|e| push4_refusal(e.to_string()))?;
            let mut pins = plan.inputs.iter().filter(|i| i.role == "vss_design");
            if pins.next().map(|i| i.sha256) != Some(design_pin)
                || pins.next().is_some()
                || plan.certificate_digest != payoffs.plan_digest
                || plan.opt_set_id != design.opt_set_id
                || plan.horizon != design.horizon
                || plan.vss.is_some()
                || plan.saa.is_some()
                || plan.bound.is_none()
                || !plan.refusal_codes.is_empty()
            {
                return Err(push4_refusal(
                    "VSS requires matching bare bounded plans and design pins",
                ));
            }
            let cal = &design.calibration;
            if !matches!(&plan.calibration,
                PlanCalibrationStatus::Calibrated { ledger_ref, n_resolved, bias_bps, .. }
                if ledger_ref == &cal.evidence_cut_id && *n_resolved == cal.reconciled_periods
                && i64::from(*bias_bps) + 10_000 == i64::from(cal.applied_factor_bps))
            {
                return Err(push4_refusal(
                    "VSS calibration does not match the sealed evidence cut",
                ));
            }
        }
        let mut enc = Encoder::new_frame(*b"VPRS", 2);
        enc.put_fixed(design_pin.as_bytes());
        enc.put_fixed(det.certificate_digest.as_bytes());
        enc.put_fixed(sto.certificate_digest.as_bytes());
        let mut diffs = Vec::with_capacity(design.truth.len());
        let mut paired =
            |keys: &[Draw], left: &[(Draw, i128)], right: &[(Draw, i128)], truth: bool| {
                if left.len() != keys.len() || right.len() != keys.len() {
                    return Err(push4_refusal("G-PUSH-4: incomplete or extra payoff rows"));
                }
                enc.put_u64(keys.len() as u64);
                for (i, key) in keys.iter().enumerate() {
                    let (a, d) = left[i];
                    let (b, s) = right[i];
                    if a != *key || b != *key {
                        return Err(push4_refusal(format!("G-PUSH-4: wrong draw at row {i}")));
                    }
                    enc.put_i128(d);
                    enc.put_i128(s);
                    let diff = s
                        .checked_sub(d)
                        .ok_or_else(|| numerical("VSS difference overflow"))?;
                    enc.put_i128(diff);
                    if truth {
                        diffs.push(diff);
                    }
                }
                Ok(())
            };
        paired(
            &design.optimization,
            &baseline.optimization,
            &candidate.optimization,
            false,
        )?;
        paired(
            &design.evaluation,
            &baseline.evaluation,
            &candidate.evaluation,
            false,
        )?;
        paired(&design.truth, &baseline.truth, &candidate.truth, true)?;
        let check = if design.truth.is_empty() {
            enc.put_u8(0);
            None
        } else {
            let c = challenge(design, &diffs)?;
            enc.put_u8(1);
            enc.put_u32(c.worlds);
            enc.put_u32(c.covered80);
            enc.put_u32(c.pit_distance_bps);
            enc.put_u8(u8::from(c.monitor_passed));
            enc.put_i128(c.truth_mean_scaled);
            enc.put_i128(c.truth_lo_scaled);
            enc.put_i128(c.truth_hi_scaled);
            Some(c)
        };
        let values = |rows: &[(Draw, i128)]| rows.iter().map(|r| r.1).collect();
        let result = evaluate_stochastic_lom_vss(&StochasticVssRequest {
            det_plan_id: det.plan_id.clone(),
            sto_plan_id: sto.plan_id.clone(),
            opt_set_id: design.opt_set_id.clone(),
            eval_set_id: design.eval_set_id.clone(),
            conf_bps: design.conf_bps,
            calibration_record: Some(design.calibration.clone()),
            det_opt_values_scaled: values(&baseline.optimization),
            sto_opt_values_scaled: values(&candidate.optimization),
            det_eval_values_scaled: values(&baseline.evaluation),
            sto_eval_values_scaled: values(&candidate.evaluation),
        })?;
        enc.put_str(&result.digest_hex);
        Ok(Self {
            stochastic_plan: sto.certificate_digest,
            result,
            check,
            evidence: enc.finish(),
        })
    }

    #[must_use]
    pub fn result(&self) -> &StochasticVssEvaluation {
        &self.result
    }

    /// Message to sign. Binds both verified parent digests in role order,
    /// the common design, all paired payoffs, differences and computed result.
    #[must_use]
    pub fn evidence(&self) -> &[u8] {
        &self.evidence
    }

    /// DESIGN. Select the trusted comparison key independently of the supplied
    /// signature. This verifies an attestation to the comparison, never approval.
    #[cfg(feature = "signed-vss")]
    pub fn verify_signature(
        self,
        trusted: [u8; 32],
        signature: [u8; 64],
    ) -> Result<SignedVss, Refusal> {
        use ed25519_dalek::{Signature, VerifyingKey};
        VerifyingKey::from_bytes(&trusted)
            .and_then(|key| key.verify_strict(&self.evidence, &Signature::from_bytes(&signature)))
            .map_err(|_| Refusal::new(RefusalCode::DigestMismatch505, "invalid VSS signature"))?;
        Ok(SignedVss {
            paired: self,
            trusted,
            signature,
        })
    }
}

/// A checked attestation under a caller-selected key. Private fields prevent
/// replacing the evidence, key or result between verification and sealing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedVss {
    paired: PairedVss,
    trusted: [u8; 32],
    signature: [u8; 64],
}

impl SignedVss {
    #[must_use]
    pub fn ensemble_check(&self) -> Option<&EnsembleCheck> {
        self.paired.check.as_ref()
    }

    #[must_use]
    pub fn policy(&self) -> StochasticPlanPolicy {
        if self.result().sto_saa_gap.conf_bps >= 9_500
            && self.result().positive_interval()
            && self
                .ensemble_check()
                .is_some_and(|c| c.monitor_passed && c.truth_lo_scaled > 0)
        {
            StochasticPlanPolicy::StochasticRecommended
        } else {
            StochasticPlanPolicy::DeterministicDefaultStochasticAdvisory
        }
    }

    #[must_use]
    pub fn result(&self) -> &StochasticVssEvaluation {
        self.paired.result()
    }

    /// Bytes for the `vss_pairs` input, including the signer key and signature.
    #[must_use]
    pub fn evidence(&self) -> Vec<u8> {
        [
            self.trusted.as_slice(),
            self.signature.as_slice(),
            self.paired.evidence(),
        ]
        .concat()
    }

    pub(crate) fn input(&self, plan: Digest32) -> Result<InputDigest, Refusal> {
        // DESIGN. A calibrated parent must never lend a Validated colour to
        // missing or failed challenge evidence. Keep the diagnostic available.
        if !self.ensemble_check().is_some_and(|c| c.monitor_passed) {
            return Err(push4_refusal(
                "M-PUSH-1 missing or failed, retain the deterministic baseline",
            ));
        }
        if self.paired.stochastic_plan != plan {
            return Err(push4_refusal(
                "VSS evaluated on a different stochastic plan",
            ));
        }
        Ok(InputDigest::new(
            "vss_pairs",
            "vss-pairs.bin",
            sha256(&self.evidence()),
        ))
    }
}

fn is_valid_id(s: &str) -> bool {
    !s.trim().is_empty() && s.trim() == s && s.len() <= 128 && !s.chars().any(char::is_control)
}

fn domain(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

fn push4_refusal(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::CalibrationRequired205, detail)
}

fn numerical(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, detail)
}

const MAX_SAFE_F64_TO_I128: f64 = 1.0e30;

fn f64_to_i128_checked(x: f64, label: &str) -> Result<i128, Refusal> {
    if !x.is_finite() || x.abs() > MAX_SAFE_F64_TO_I128 {
        return Err(numerical(format!("{label} overflowed safe i128 range")));
    }
    Ok(x as i128)
}

/// Exact integer-centered sample mean `(quot, rem_f, rounded_mean_i128)` and standard error `se_f`.
///
/// Centering deviations around `quot = sum / n` avoids catastrophic cancellation in `f64` even
/// when scaled NPVs exceed `2^53`.
fn mean_and_se_scaled(values: &[i128]) -> Result<(i128, f64, i128, i128, f64), Refusal> {
    let n = values.len();
    if n < 2 {
        return Err(domain("at least 2 realizations required for mean and SE"));
    }
    let mut sum: i128 = 0;
    for &v in values {
        sum = sum
            .checked_add(v)
            .ok_or_else(|| numerical("realization sum overflowed i128"))?;
    }
    let n_i128 = n as i128;
    let quot = sum / n_i128;
    let rem = sum % n_i128;
    let rem_f = (rem as f64) / (n as f64);

    let mean_i = if rem
        .unsigned_abs()
        .checked_mul(2)
        .is_some_and(|x| x >= (n as u128))
    {
        quot.checked_add(rem.signum())
            .ok_or_else(|| numerical("realization mean overflowed i128"))?
    } else {
        quot
    };

    let mut ss = 0.0_f64;
    for &v in values {
        let delta = v
            .checked_sub(quot)
            .ok_or_else(|| numerical("realization centered delta overflowed i128"))?;
        let diff = (delta as f64) - rem_f;
        ss += diff * diff;
    }
    let var = ss / ((n - 1) as f64);
    let se_f = det::sqrt((var / (n as f64)).max(0.0));
    if !(rem_f.is_finite() && se_f.is_finite()) {
        return Err(numerical("realization statistics overflowed binary64"));
    }
    let se_i = f64_to_i128_checked(se_f.ceil().max(0.0), "standard error")?;
    Ok((quot, rem_f, mean_i, se_i, se_f))
}

fn ci_bounds_scaled(
    quot: i128,
    rem_f: f64,
    mean_i: i128,
    z: f64,
    se_f: f64,
    label: &str,
) -> Result<(i128, i128), Refusal> {
    let half = z * se_f;
    let lo_delta = f64_to_i128_checked((rem_f - half).floor(), label)?;
    let hi_delta = f64_to_i128_checked((rem_f + half).ceil(), label)?;
    let ci_lo = quot
        .checked_add(lo_delta)
        .ok_or_else(|| numerical(format!("{label} lower CI overflowed i128")))?
        .min(mean_i);
    let ci_hi = quot
        .checked_add(hi_delta)
        .ok_or_else(|| numerical(format!("{label} upper CI overflowed i128")))?
        .max(mean_i);
    Ok((ci_lo, ci_hi))
}

/// Compute descriptive VSS statistics conditional on the supplied array alignment.
/// Use [`PairedVss::evaluate`] to check G-PUSH-4 membership before certification.
///
/// # Refusals
/// - `FMINE-REF-205` (`G-PUSH-4`): refuses `eval_set_id == opt_set_id`, `n_eval < 200`, or unpaired
///   realization arrays (`det.len() != sto.len()`).
/// - `FMINE-REF-109`: invalid identifiers, identical `det_plan_id == sto_plan_id`, `conf_bps`
///   outside `1..=9999`, empty `opt_set`, or invalid calibration factor.
pub fn evaluate_stochastic_lom_vss(
    req: &StochasticVssRequest,
) -> Result<StochasticVssEvaluation, Refusal> {
    if !is_valid_id(&req.det_plan_id)
        || !is_valid_id(&req.sto_plan_id)
        || !is_valid_id(&req.opt_set_id)
        || !is_valid_id(&req.eval_set_id)
    {
        return Err(domain(
            "stochastic VSS requires valid non-empty plan and realization-set identifiers",
        ));
    }
    if req.det_plan_id == req.sto_plan_id {
        return Err(domain("det_plan_id and sto_plan_id must be distinct plans"));
    }
    if req.conf_bps == 0 || req.conf_bps >= 10_000 {
        return Err(domain(format!(
            "conf_bps ({}) must lie in 1..=9999",
            req.conf_bps
        )));
    }
    if let Some(cal) = &req.calibration_record
        && (!is_valid_id(&cal.evidence_cut_id)
            || cal.reconciled_periods == 0
            || cal.applied_factor_bps == 0)
    {
        return Err(domain("invalid ReconciliationCalibrationRecord"));
    }

    // Guard G-PUSH-4: strictly disjoint eval_set != opt_set, paired draws, and n_eval >= 200.
    if req.eval_set_id == req.opt_set_id {
        return Err(push4_refusal(format!(
            "G-PUSH-4 violation: eval_set_id '{}' equals opt_set_id (in-sample VSS is forbidden)",
            req.eval_set_id
        )));
    }
    if req.det_opt_values_scaled.len() != req.sto_opt_values_scaled.len() {
        return Err(push4_refusal(format!(
            "G-PUSH-4 violation: unpaired opt-set draws (det={} vs sto={})",
            req.det_opt_values_scaled.len(),
            req.sto_opt_values_scaled.len()
        )));
    }
    if req.det_eval_values_scaled.len() != req.sto_eval_values_scaled.len() {
        return Err(push4_refusal(format!(
            "G-PUSH-4 violation: unpaired eval-set draws (det={} vs sto={})",
            req.det_eval_values_scaled.len(),
            req.sto_eval_values_scaled.len()
        )));
    }
    let n_opt = req.det_opt_values_scaled.len();
    let n_eval = req.det_eval_values_scaled.len();
    if !(2..=MAX_REALIZATIONS).contains(&n_opt) {
        return Err(domain(format!(
            "opt_set realizations ({n_opt}) must lie in 2..={MAX_REALIZATIONS}"
        )));
    }
    if n_eval < MIN_OOS_EVAL_REALIZATIONS {
        return Err(push4_refusal(format!(
            "G-PUSH-4 violation: n_eval ({n_eval}) < {MIN_OOS_EVAL_REALIZATIONS} required for out-of-sample VSS"
        )));
    }
    if n_eval > MAX_REALIZATIONS {
        return Err(domain(format!(
            "eval_set realizations ({n_eval}) exceeds maximum {MAX_REALIZATIONS}"
        )));
    }

    // Paired in-sample differences: d_opt[i] = sto_opt[i] - det_opt[i].
    let mut opt_diffs = Vec::with_capacity(n_opt);
    for (&d, &s) in req
        .det_opt_values_scaled
        .iter()
        .zip(&req.sto_opt_values_scaled)
    {
        opt_diffs.push(
            s.checked_sub(d)
                .ok_or_else(|| numerical("in-sample paired difference overflowed i128"))?,
        );
    }
    let (_, _, vss_in_sample_scaled, _, _) = mean_and_se_scaled(&opt_diffs)?;

    // Paired out-of-sample differences (common random numbers): d_eval[i] = sto_eval[i] - det_eval[i].
    let mut eval_diffs = Vec::with_capacity(n_eval);
    for (&d, &s) in req
        .det_eval_values_scaled
        .iter()
        .zip(&req.sto_eval_values_scaled)
    {
        eval_diffs.push(
            s.checked_sub(d)
                .ok_or_else(|| numerical("out-of-sample paired difference overflowed i128"))?,
        );
    }
    let (_, _, det_oos_mean_scaled, _, _) = mean_and_se_scaled(&req.det_eval_values_scaled)?;
    let (sto_quot, sto_rem_f, sto_oos_mean_scaled, sto_oos_se_scaled, sto_se_f) =
        mean_and_se_scaled(&req.sto_eval_values_scaled)?;
    let (vss_quot, vss_rem_f, vss_oos_mean_scaled, vss_oos_se_scaled, vss_se_f) =
        mean_and_se_scaled(&eval_diffs)?;

    // Two-sided normal critical value (n_eval >= 200 => normal quantile agrees with t_{>=199} to <0.6%).
    let conf = f64::from(req.conf_bps) / 10_000.0;
    let z = det::norm_ppf(0.5 + 0.5 * conf);
    if !(z.is_finite() && z > 0.0) {
        return Err(numerical("confidence quantile non-finite"));
    }

    let (sto_ci_lo, sto_ci_hi) = ci_bounds_scaled(
        sto_quot,
        sto_rem_f,
        sto_oos_mean_scaled,
        z,
        sto_se_f,
        "SAA CI",
    )?;
    let (vss_oos_lo_scaled, vss_oos_hi_scaled) = ci_bounds_scaled(
        vss_quot,
        vss_rem_f,
        vss_oos_mean_scaled,
        z,
        vss_se_f,
        "VSS OOS CI",
    )?;

    let optimism_scaled = vss_in_sample_scaled
        .checked_sub(vss_oos_mean_scaled)
        .ok_or_else(|| numerical("VSS optimism overflowed i128"))?;
    // Ensure FMT-PCERT-1 VssCertificate optimism bounds cannot overflow on downstream validation.
    let _ = vss_in_sample_scaled
        .checked_sub(vss_oos_hi_scaled)
        .ok_or_else(|| numerical("VSS optimism lower bound overflowed i128"))?;
    let _ = vss_in_sample_scaled
        .checked_sub(vss_oos_lo_scaled)
        .ok_or_else(|| numerical("VSS optimism upper bound overflowed i128"))?;

    let n_eval_u32 = u32::try_from(n_eval).map_err(|_| domain("eval_set count overflows u32"))?;

    let sto_saa_gap = SaaGap {
        opt_set_id: req.opt_set_id.clone(),
        eval_set_id: req.eval_set_id.clone(),
        n_eval: n_eval_u32,
        sample_mean_scaled: sto_oos_mean_scaled,
        sample_se_scaled: sto_oos_se_scaled,
        conf_bps: req.conf_bps,
        ci_lo_scaled: sto_ci_lo,
        ci_hi_scaled: sto_ci_hi,
    };

    let vss_certificate = VssCertificate {
        det_plan_id: req.det_plan_id.clone(),
        sto_plan_id: req.sto_plan_id.clone(),
        opt_set_id: req.opt_set_id.clone(),
        eval_set_id: req.eval_set_id.clone(),
        n_eval: n_eval_u32,
        vss_oos_lo_scaled,
        vss_oos_hi_scaled,
        vss_in_sample_scaled,
        optimism_scaled,
    };

    let mut enc = Encoder::new_frame(*b"SVSS", 3);
    enc.put_str(&req.det_plan_id);
    enc.put_str(&req.sto_plan_id);
    enc.put_str(&req.opt_set_id);
    enc.put_str(&req.eval_set_id);
    enc.put_u16(req.conf_bps);
    enc.put_u64(n_opt as u64);
    enc.put_u64(n_eval as u64);
    for values in [
        &req.det_opt_values_scaled,
        &req.sto_opt_values_scaled,
        &req.det_eval_values_scaled,
        &req.sto_eval_values_scaled,
    ] {
        for &value in values {
            enc.put_i128(value);
        }
    }
    enc.put_i128(det_oos_mean_scaled);
    enc.put_i128(sto_oos_mean_scaled);
    enc.put_i128(sto_oos_se_scaled);
    enc.put_i128(sto_ci_lo);
    enc.put_i128(sto_ci_hi);
    enc.put_i128(vss_in_sample_scaled);
    enc.put_i128(vss_oos_mean_scaled);
    enc.put_i128(vss_oos_se_scaled);
    enc.put_i128(vss_oos_lo_scaled);
    enc.put_i128(vss_oos_hi_scaled);
    enc.put_i128(optimism_scaled);
    match &req.calibration_record {
        None => enc.put_u8(0),
        Some(cal) => {
            enc.put_u8(1);
            enc.put_str(&cal.evidence_cut_id);
            enc.put_u32(cal.reconciled_periods);
            enc.put_u32(cal.applied_factor_bps);
        }
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(StochasticVssEvaluation {
        det_plan_id: req.det_plan_id.clone(),
        sto_plan_id: req.sto_plan_id.clone(),
        det_oos_mean_scaled,
        sto_oos_mean_scaled,
        vss_oos_mean_scaled,
        vss_oos_se_scaled,
        vss_in_sample_scaled,
        optimism_scaled,
        sto_saa_gap,
        vss_certificate,
        calibration_record: req.calibration_record.clone(),
        digest_hex,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_zero_se_and_large_i128_baseline_preserve_full_precision() {
        // Baseline > 2^53 (1e18) with exact constant +500 uplift per realization.
        let base = 1_000_000_000_000_000_000_i128;
        let det_opt = vec![base, base + 10, base - 10, base + 20];
        let sto_opt = det_opt.iter().map(|&v| v + 600).collect();
        let det_eval: Vec<i128> = (0..200_i128).map(|i| base + (i % 7) * 100).collect();
        let sto_eval: Vec<i128> = det_eval.iter().map(|&v| v + 500).collect();

        let req = StochasticVssRequest {
            det_plan_id: "det-v1".into(),
            sto_plan_id: "sto-v1".into(),
            opt_set_id: "opt-set-a".into(),
            eval_set_id: "eval-set-b".into(),
            conf_bps: 9_500,
            calibration_record: Some(ReconciliationCalibrationRecord {
                evidence_cut_id: "cut-m5-p12".into(),
                reconciled_periods: 12,
                applied_factor_bps: 9_200,
            }),
            det_opt_values_scaled: det_opt,
            sto_opt_values_scaled: sto_opt,
            det_eval_values_scaled: det_eval,
            sto_eval_values_scaled: sto_eval,
        };
        let eval = evaluate_stochastic_lom_vss(&req).unwrap();
        assert_eq!(eval.vss_oos_mean_scaled, 500);
        assert_eq!(eval.vss_oos_se_scaled, 0);
        assert_eq!(eval.vss_certificate.vss_oos_lo_scaled, 500);
        assert_eq!(eval.vss_certificate.vss_oos_hi_scaled, 500);
        assert_eq!(eval.vss_in_sample_scaled, 600);
        assert_eq!(eval.optimism_scaled, 100);
        assert!(eval.positive_interval());
        assert!(!eval.execution_authorized());

        // Changing calibration cut must alter digest_hex.
        let mut req2 = req.clone();
        req2.calibration_record = None;
        let eval2 = evaluate_stochastic_lom_vss(&req2).unwrap();
        assert_ne!(eval.digest_hex, eval2.digest_hex);
    }

    #[test]
    fn guard_push4_and_push5_enforce_disjoint_size_and_zero_ci_policy() {
        let base_req = StochasticVssRequest {
            det_plan_id: "det-a".into(),
            sto_plan_id: "sto-b".into(),
            opt_set_id: "set-1".into(),
            eval_set_id: "set-2".into(),
            conf_bps: 9_500,
            calibration_record: None,
            det_opt_values_scaled: vec![100; 10],
            sto_opt_values_scaled: vec![120; 10],
            det_eval_values_scaled: vec![100; 200],
            sto_eval_values_scaled: (0..200_i128)
                .map(|i| if i % 2 == 0 { 110 } else { 92 })
                .collect(),
        };
        // Mean diff = +1, SE ~ 0.64 -> 95% CI straddles 0 -> G-PUSH-5 advisory policy!
        let eval = evaluate_stochastic_lom_vss(&base_req).unwrap();
        assert!(eval.vss_certificate.vss_oos_lo_scaled <= 0);
        assert!(!eval.positive_interval());
        assert!(eval.vss_certificate.vss_oos_hi_scaled > 0);

        // G-PUSH-4: eval_set_id == opt_set_id refused with FMINE-REF-205.
        let mut same_set = base_req.clone();
        same_set.eval_set_id = "set-1".into();
        assert_eq!(
            evaluate_stochastic_lom_vss(&same_set).unwrap_err().code,
            "FMINE-REF-205"
        );

        // G-PUSH-4: n_eval == 199 < 200 refused with FMINE-REF-205.
        let mut short_eval = base_req.clone();
        short_eval.det_eval_values_scaled.pop();
        short_eval.sto_eval_values_scaled.pop();
        assert_eq!(
            evaluate_stochastic_lom_vss(&short_eval).unwrap_err().code,
            "FMINE-REF-205"
        );

        // Overflow protection: near i128::MAX refuses with FMINE-REF-207 rather than silently clamping.
        let mut overflow_req = base_req;
        overflow_req.sto_eval_values_scaled[0] = i128::MAX;
        assert_eq!(
            evaluate_stochastic_lom_vss(&overflow_req).unwrap_err().code,
            "FMINE-REF-207"
        );
    }
}
