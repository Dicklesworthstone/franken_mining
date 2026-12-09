//! Determinism: BitwisePortable
//! `GATE-STRATA-G3` synthetic-truth calibration evaluator (`BD-268`, plan §13.12, `PO-STRATA-6`):
//! - Nominal 80% panel-metal intervals `[p10, p90]` must cover truth in `[0.72, 0.88]` over `>= 50` panels.
//! - Injected 5% F2 bias must be recovered within `±2%` (`|recovered - injected| <= 0.02`).
//! - Injected 8% resource bias must drop to `< 2%` after 12 reconciliation periods.
//! - Failure forces `FallbackUncalibratedDeclaredOkOnly` (`EvidenceClass::ModelledUncalibrated`).

use std::collections::BTreeSet;

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::{Contained, Dry, Mass, MassFraction, Neutral, Qty};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// One synthetic-truth panel metal check against its nominal 80% predictive interval `[p10, p90]`.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelIntervalCheck {
    pub panel_id: String,
    pub true_metal_oz: Qty<Mass, Dry, Contained>,
    pub interval_p10_oz: Qty<Mass, Dry, Contained>,
    pub interval_p90_oz: Qty<Mass, Dry, Contained>,
}

/// Inputs for `GATE-STRATA-G3` synthetic-truth calibration verification (`BD-268`).
#[derive(Debug, Clone, PartialEq)]
pub struct GateStrataG3Input {
    pub benchmark_id: String,
    pub panels: Vec<PanelIntervalCheck>,
    pub injected_f2_bias: Qty<Neutral>,
    pub recovered_f2_bias: Qty<Neutral>,
    pub post_12_period_residual_resource_bias: Qty<Neutral>,
}

/// Gate verdict per plan §13.12 (`GATE-STRATA-G3` pass vs declared-estimator-only kill fallback).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateStrataG3Verdict {
    Passed,
    FallbackUncalibratedDeclaredOkOnly,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GateStrataG3Report {
    pub benchmark_id: String,
    pub panel_count: usize,
    pub covered_panel_count: usize,
    pub empirical_80pct_coverage: MassFraction,
    pub coverage_within_target_band: bool,
    pub f2_bias_recovery_error: Qty<Neutral>,
    pub f2_bias_check_passed: bool,
    pub resource_bias_check_passed: bool,
    pub verdict: GateStrataG3Verdict,
    pub resulting_evidence_class: EvidenceClass,
    pub probabilistic_management_claims_allowed: bool,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate `GATE-STRATA-G3` (`BD-268`, plan §13.12) across `>= 50` synthetic-truth panels.
pub fn evaluate_gate_strata_g3(input: &GateStrataG3Input) -> Result<GateStrataG3Report, Refusal> {
    if input.benchmark_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-estimate::calibration: benchmark_id must be non-empty",
        ));
    }
    if input.panels.len() < 50 {
        return Err(domain_err(format!(
            "fmine-estimate::calibration: GATE-STRATA-G3 requires >= 50 panels (got {})",
            input.panels.len()
        )));
    }
    let injected_f2 = input.injected_f2_bias.value();
    let recovered_f2 = input.recovered_f2_bias.value();
    let residual_res = input.post_12_period_residual_resource_bias.value();
    if !injected_f2.is_finite() || !recovered_f2.is_finite() || !residual_res.is_finite() {
        return Err(domain_err(
            "fmine-estimate::calibration: bias inputs must be finite",
        ));
    }

    let mut covered = 0usize;
    let mut seen_panels = BTreeSet::new();
    for p in &input.panels {
        if p.panel_id.trim().is_empty() || !seen_panels.insert(p.panel_id.as_str()) {
            return Err(domain_err(format!(
                "fmine-estimate::calibration: empty or duplicate panel_id '{}' (distinct panels required)",
                p.panel_id
            )));
        }
        let truth = p.true_metal_oz.value();
        let p10 = p.interval_p10_oz.value();
        let p90 = p.interval_p90_oz.value();
        if !truth.is_finite() || !p10.is_finite() || !p90.is_finite() || p10 > p90 {
            return Err(domain_err(format!(
                "fmine-estimate::calibration: invalid interval on panel '{}'",
                p.panel_id
            )));
        }
        if truth >= p10 && truth <= p90 {
            covered += 1;
        }
    }

    let n = input.panels.len();
    let empirical_80pct_coverage = (covered as f64) / (n as f64);
    let empirical_coverage = MassFraction::new(empirical_80pct_coverage)
        .map_err(|_| domain_err("fmine-estimate::calibration: empirical coverage out of [0, 1]"))?;
    let coverage_within_target_band = (0.72..=0.88).contains(&empirical_80pct_coverage);
    let f2_bias_recovery_error = (recovered_f2 - injected_f2).abs();
    let f2_bias_check_passed = f2_bias_recovery_error <= 0.02 + 1e-12;
    let resource_bias_check_passed = residual_res.abs() < 0.02;

    let passed = coverage_within_target_band && f2_bias_check_passed && resource_bias_check_passed;
    let verdict = if passed {
        GateStrataG3Verdict::Passed
    } else {
        GateStrataG3Verdict::FallbackUncalibratedDeclaredOkOnly
    };
    let resulting_evidence_class = if passed {
        EvidenceClass::ModelledCalibrated
    } else {
        EvidenceClass::ModelledUncalibrated
    };

    let digest_hex = compute_g3_digest(
        &input.benchmark_id,
        n,
        covered,
        empirical_80pct_coverage,
        f2_bias_recovery_error,
        passed,
    );

    Ok(GateStrataG3Report {
        benchmark_id: input.benchmark_id.clone(),
        panel_count: n,
        covered_panel_count: covered,
        empirical_80pct_coverage: empirical_coverage,
        coverage_within_target_band,
        f2_bias_recovery_error: Qty::new(f2_bias_recovery_error),
        f2_bias_check_passed,
        resource_bias_check_passed,
        verdict,
        resulting_evidence_class,
        probabilistic_management_claims_allowed: passed,
        digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Canonical `G3CL` digest for [`GateStrataG3Report`] integrity verification (`INV-006`).
#[must_use]
pub(crate) fn compute_g3_digest(
    benchmark_id: &str,
    panel_count: usize,
    covered_panel_count: usize,
    empirical_80pct_coverage: f64,
    f2_bias_recovery_error: f64,
    passed: bool,
) -> String {
    let norm = |x: f64| if x == 0.0 { 0.0 } else { x };
    let mut enc = Encoder::new_frame(*b"G3CL", 1);
    enc.put_str(benchmark_id);
    enc.put_u64(panel_count as u64);
    enc.put_u64(covered_panel_count as u64);
    enc.put_u64(norm(empirical_80pct_coverage).to_bits());
    enc.put_u64(norm(f2_bias_recovery_error).to_bits());
    enc.put_u8(u8::from(passed));
    blake3_hash(&enc.finish()).to_hex()
}

/// Independently verify that a [`GateStrataG3Report`] passed every G3 threshold and matches its
/// canonical `G3CL` digest (prevents forged/spoofed calibration laundering under `INV-006`).
#[must_use]
pub(crate) fn is_verified_passing_g3(g3: &GateStrataG3Report) -> bool {
    if g3.benchmark_id.trim().is_empty()
        || g3.panel_count < 50
        || g3.covered_panel_count > g3.panel_count
        || g3.verdict != GateStrataG3Verdict::Passed
        || !g3.coverage_within_target_band
        || !g3.f2_bias_check_passed
        || !g3.resource_bias_check_passed
        || !g3.probabilistic_management_claims_allowed
        || g3.resulting_evidence_class != EvidenceClass::ModelledCalibrated
        || g3.reserve_disclosure_claim
        || g3.execution_authorized
        || g3.regulatory_compliance_claim
    {
        return false;
    }
    let expected_cov = (g3.covered_panel_count as f64) / (g3.panel_count as f64);
    let cov = g3.empirical_80pct_coverage.value();
    let f2_err = g3.f2_bias_recovery_error.value();
    if !(0.72..=0.88).contains(&expected_cov)
        || (cov - expected_cov).abs() > 1e-12
        || !f2_err.is_finite()
        || f2_err > 0.02 + 1e-12
    {
        return false;
    }
    let expected_digest = compute_g3_digest(
        &g3.benchmark_id,
        g3.panel_count,
        g3.covered_panel_count,
        cov,
        f2_err,
        true,
    );
    g3.digest_hex == expected_digest
}
