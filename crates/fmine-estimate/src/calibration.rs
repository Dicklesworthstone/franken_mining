//! Determinism: BitwisePortable
//! `GATE-STRATA-G3` synthetic-truth calibration evaluator (`BD-268`, plan §13.12, `PO-STRATA-6`):
//! - Nominal 80% panel-metal intervals `[p10, p90]` must cover truth in `[0.72, 0.88]` over `>= 50` panels.
//! - Injected 5% F2 bias must be recovered within `±2%` (`|recovered - injected| <= 0.02`).
//! - Injected 8% resource bias must drop to `< 2%` after 12 reconciliation periods.
//! - Failure forces `FallbackUncalibratedDeclaredOkOnly` (`EvidenceClass::ModelledUncalibrated`).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// One synthetic-truth panel metal check against its nominal 80% predictive interval `[p10, p90]`.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelIntervalCheck {
    pub panel_id: String,
    pub true_metal_oz: f64,
    pub interval_p10_oz: f64,
    pub interval_p90_oz: f64,
}

/// Inputs for `GATE-STRATA-G3` synthetic-truth calibration verification (`BD-268`).
#[derive(Debug, Clone, PartialEq)]
pub struct GateStrataG3Input {
    pub benchmark_id: String,
    pub panels: Vec<PanelIntervalCheck>,
    pub injected_f2_bias: f64,
    pub recovered_f2_bias: f64,
    pub post_12_period_residual_resource_bias: f64,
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
    pub empirical_80pct_coverage: f64,
    pub coverage_within_target_band: bool,
    pub f2_bias_recovery_error: f64,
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
    if !input.injected_f2_bias.is_finite()
        || !input.recovered_f2_bias.is_finite()
        || !input.post_12_period_residual_resource_bias.is_finite()
    {
        return Err(domain_err(
            "fmine-estimate::calibration: bias inputs must be finite",
        ));
    }

    let mut covered = 0usize;
    for p in &input.panels {
        if !p.true_metal_oz.is_finite()
            || !p.interval_p10_oz.is_finite()
            || !p.interval_p90_oz.is_finite()
            || p.interval_p10_oz > p.interval_p90_oz
        {
            return Err(domain_err(format!(
                "fmine-estimate::calibration: invalid interval on panel '{}'",
                p.panel_id
            )));
        }
        if p.true_metal_oz >= p.interval_p10_oz && p.true_metal_oz <= p.interval_p90_oz {
            covered += 1;
        }
    }

    let n = input.panels.len();
    let empirical_80pct_coverage = (covered as f64) / (n as f64);
    let coverage_within_target_band = (0.72..=0.88).contains(&empirical_80pct_coverage);
    let f2_bias_recovery_error = (input.recovered_f2_bias - input.injected_f2_bias).abs();
    let f2_bias_check_passed = f2_bias_recovery_error <= 0.02 + 1e-12;
    let resource_bias_check_passed = input.post_12_period_residual_resource_bias.abs() < 0.02;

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

    let mut enc = Encoder::new_frame(*b"G3CL", 1);
    enc.put_str(&input.benchmark_id);
    enc.put_u64(n as u64);
    enc.put_u64(covered as u64);
    enc.put_u64(empirical_80pct_coverage.to_bits());
    enc.put_u64(f2_bias_recovery_error.to_bits());
    enc.put_u8(u8::from(passed));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(GateStrataG3Report {
        benchmark_id: input.benchmark_id.clone(),
        panel_count: n,
        covered_panel_count: covered,
        empirical_80pct_coverage,
        coverage_within_target_band,
        f2_bias_recovery_error,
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
