//! Determinism: BitwisePortable
//! Stochastic Life-of-Mine (LOM) evaluation over calibrated Strata realizations (`BD-270`, plan §15,
//! M6 acceptance): computes Expected NPV, `P10/P50/P90`, Expected Value of the Expected-Value
//! solution (`EEV`), Recourse Problem optimum (`RP`), Wait-and-See (`WS`), **Value of the Stochastic
//! Solution (`VSS = RP - EEV`) with paired 95% confidence intervals**, and **Expected Value of
//! Perfect Information (`EVPI = WS - RP`) with paired 95% confidence intervals**.
//!
//! Hard boundaries:
//! - Enforces Birge & Louveaux stochastic-programming identities `EEV <= RP <= WS`, `VSS >= 0`,
//!   `EVPI >= 0`.
//! - `EvidenceClass::ModelledCalibrated` ONLY when `reconciliation_calibrated == true` (linking
//!   M2–M5 reconciliation calibration); otherwise `ModelledUncalibrated` (`INV-006`).
//! - `reserve_disclosure_claim`, `execution_authorized`, and `regulatory_compliance_claim` are
//!   permanently `false` (`INV-002`).

use std::collections::BTreeSet;

use fmine_core::codec::Encoder;
use fmine_core::det::sqrt;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::Qty;

use crate::{Fraction, RatePerYear, Usd};

pub mod compliance;
pub mod execution;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Candidate LOM plan evaluated across all Strata realizations `0..M`.
#[derive(Debug, Clone, PartialEq)]
pub struct CandidateLomPlan {
    pub plan_id: String,
    /// True for the baseline deterministic plan optimized on the expected/mean block model (`EEV`).
    pub is_deterministic_mean_plan: bool,
    /// Per-realization period cash flows: outer index = realization `w` (`0..M`), inner index =
    /// period `t` (`0..T`, end-of-period USD, already including recourse shortfall/rehandle costs).
    pub realization_period_cashflows_usd: Vec<Vec<Qty<Usd>>>,
}

/// Inputs for stochastic LOM evaluation (`BD-270`).
#[derive(Debug, Clone, PartialEq)]
pub struct StochasticLomInput {
    pub study_id: String,
    /// Annual real discount rate `r >= 0` (e.g. `0.08` for 8% WACC).
    pub discount_rate: Qty<RatePerYear>,
    /// True ONLY when the Strata realizations are calibrated by M2–M5 reconciliation (`INV-006`).
    pub reconciliation_calibrated: bool,
    pub candidate_plans: Vec<CandidateLomPlan>,
}

/// Per-plan NPV distribution across the `M` Strata realizations.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanNpvDistribution {
    pub plan_id: String,
    pub is_deterministic_mean_plan: bool,
    pub expected_npv_usd: Qty<Usd>,
    pub npv_std_usd: Qty<Usd>,
    pub npv_p10_usd: Qty<Usd>,
    pub npv_p50_usd: Qty<Usd>,
    pub npv_p90_usd: Qty<Usd>,
    pub prob_negative_npv: Qty<Fraction>,
}

/// Paired confidence interval (`[lo, hi]` at nominal 95% normal half-width `1.96 * SE`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PairedCi95 {
    pub mean_usd: Qty<Usd>,
    pub std_error_usd: Qty<Usd>,
    pub ci95_low_usd: Qty<Usd>,
    pub ci95_high_usd: Qty<Usd>,
}

/// Complete stochastic LOM evaluation emitting `EEV`, `RP`, `WS`, `VSS`, and `EVPI` with CIs.
#[derive(Debug, Clone, PartialEq)]
pub struct StochasticLomReport {
    pub study_id: String,
    pub realization_count: usize,
    pub deterministic_plan_id: String,
    pub best_stochastic_plan_id: String,
    /// Expected Value of the Expected-Value solution (`EEV`, USD).
    pub eev_usd: Qty<Usd>,
    /// Optimal Recourse Problem expected NPV (`RP`, USD).
    pub rp_usd: Qty<Usd>,
    /// Wait-and-See perfect-information expected NPV (`WS`, USD).
    pub ws_usd: Qty<Usd>,
    /// Value of the Stochastic Solution (`VSS = RP - EEV >= 0`) with paired 95% CI.
    pub vss: PairedCi95,
    /// Expected Value of Perfect Information (`EVPI = WS - RP >= 0`) with paired 95% CI.
    pub evpi: PairedCi95,
    /// In-sample lower bound above zero. Selection used the same rows.
    pub vss_statistically_positive_95: bool,
    pub plan_distributions: Vec<PlanNpvDistribution>,
    pub evidence_class: EvidenceClass,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

fn percentile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = q.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = (pos.floor() as usize).min(sorted.len() - 1);
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = pos - (lo as f64);
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

fn finite(value: f64) -> Result<f64, Refusal> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "non-finite stochastic plan valuation or uncertainty",
        ))
    }
}

fn paired_ci95(diffs: &[f64]) -> Result<PairedCi95, Refusal> {
    let n = diffs.len() as f64;
    let mean = diffs.iter().sum::<f64>() / n;
    let se = if diffs.len() >= 2 {
        let var = diffs.iter().map(|&d| (d - mean) * (d - mean)).sum::<f64>() / (n - 1.0);
        sqrt(var / n)
    } else {
        0.0
    };
    let half = 1.959_963_984_540_054 * se;
    Ok(PairedCi95 {
        mean_usd: Qty::new(finite(mean)?),
        std_error_usd: Qty::new(finite(se)?),
        ci95_low_usd: Qty::new(finite(mean - half)?),
        ci95_high_usd: Qty::new(finite(mean + half)?),
    })
}

fn discounted_npv(cfs: &[Qty<Usd>], discount_rate: f64) -> Result<f64, Refusal> {
    let mut npv = 0.0_f64;
    let mut df = 1.0_f64;
    let step = 1.0 / (1.0 + discount_rate);
    for cf_q in cfs {
        let cf = cf_q.value();
        if !cf.is_finite() {
            return Err(domain_err(
                "fmine-plan::stochastic: period cash flow must be finite",
            ));
        }
        df *= step;
        npv += cf * df;
    }
    finite(npv)
}

/// Evaluate candidate LOM plans across calibrated Strata realizations and compute VSS & EVPI with CIs.
pub fn evaluate_stochastic_lom(input: &StochasticLomInput) -> Result<StochasticLomReport, Refusal> {
    if input.study_id.trim().is_empty() || input.candidate_plans.is_empty() {
        return Err(domain_err(
            "fmine-plan::stochastic: study_id and candidate_plans must be non-empty",
        ));
    }
    let discount_rate = input.discount_rate.value();
    if !discount_rate.is_finite() || !(0.0..=1.0).contains(&discount_rate) {
        return Err(domain_err(
            "fmine-plan::stochastic: discount_rate must lie in [0, 1]",
        ));
    }

    let det_indices: Vec<usize> = input
        .candidate_plans
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.is_deterministic_mean_plan.then_some(i))
        .collect();
    if det_indices.len() != 1 {
        return Err(domain_err(
            "fmine-plan::stochastic: exactly one candidate plan must be flagged is_deterministic_mean_plan",
        ));
    }
    let det_idx = det_indices[0];
    let m = input.candidate_plans[0]
        .realization_period_cashflows_usd
        .len();
    if m < 2 {
        return Err(domain_err(
            "fmine-plan::stochastic: at least 2 Strata realizations are required for VSS CIs",
        ));
    }

    // DESIGN (bd-l66s). Rectangular, positional comparisons only. Bind every
    // losing plan and period too, even when it leaves all reported means unchanged.
    let periods = input.candidate_plans[0].realization_period_cashflows_usd[0].len();
    let norm = |x: f64| if x == 0.0 { 0.0 } else { x };
    let mut enc = Encoder::new_frame(*b"SLOM", 2);
    enc.put_str(&input.study_id);
    enc.put_u64(norm(discount_rate).to_bits());
    enc.put_u8(u8::from(input.reconciliation_calibrated));
    enc.put_u64(m as u64);
    enc.put_u64(periods as u64);
    enc.put_u64(input.candidate_plans.len() as u64);

    // Compute per-plan per-realization NPV matrix `npvs[plan_idx][realization_idx]`.
    let mut npvs: Vec<Vec<f64>> = Vec::with_capacity(input.candidate_plans.len());
    let mut plan_distributions = Vec::with_capacity(input.candidate_plans.len());
    let mut seen_plan_ids = BTreeSet::new();

    for plan in &input.candidate_plans {
        if plan.plan_id.trim().is_empty() || !seen_plan_ids.insert(plan.plan_id.as_str()) {
            return Err(domain_err(format!(
                "fmine-plan::stochastic: empty or duplicate plan_id '{}'",
                plan.plan_id
            )));
        }
        if plan.realization_period_cashflows_usd.len() != m {
            return Err(domain_err(format!(
                "fmine-plan::stochastic: plan '{}' has {} realizations, expected {m}",
                plan.plan_id,
                plan.realization_period_cashflows_usd.len()
            )));
        }
        enc.put_str(&plan.plan_id);
        enc.put_u8(u8::from(plan.is_deterministic_mean_plan));
        let mut plan_npvs = Vec::with_capacity(m);
        for (i, cfs) in plan.realization_period_cashflows_usd.iter().enumerate() {
            if cfs.is_empty() || cfs.len() != periods {
                return Err(domain_err(format!(
                    "plan '{}' realization {i} requires the common non-empty horizon of {periods} periods, got {}",
                    plan.plan_id,
                    cfs.len()
                )));
            }
            plan_npvs.push(discounted_npv(cfs, discount_rate)?);
            for cf in cfs {
                enc.put_u64(norm(cf.value()).to_bits());
            }
        }
        let mean = finite(plan_npvs.iter().sum::<f64>() / (m as f64))?;
        let var = plan_npvs
            .iter()
            .map(|&v| (v - mean) * (v - mean))
            .sum::<f64>()
            / ((m - 1) as f64);
        let neg_count = plan_npvs.iter().filter(|&&v| v < 0.0).count();
        let mut sorted = plan_npvs.clone();
        sorted.sort_by(f64::total_cmp);

        plan_distributions.push(PlanNpvDistribution {
            plan_id: plan.plan_id.clone(),
            is_deterministic_mean_plan: plan.is_deterministic_mean_plan,
            expected_npv_usd: Qty::new(mean),
            npv_std_usd: Qty::new(sqrt(finite(var)?)),
            npv_p10_usd: Qty::new(percentile_sorted(&sorted, 0.10)),
            npv_p50_usd: Qty::new(percentile_sorted(&sorted, 0.50)),
            npv_p90_usd: Qty::new(percentile_sorted(&sorted, 0.90)),
            prob_negative_npv: Qty::new((neg_count as f64) / (m as f64)),
        });
        npvs.push(plan_npvs);
    }

    // Best stochastic recourse plan (deterministic tie-break by plan_id).
    let mut best_idx = 0usize;
    for i in 1..plan_distributions.len() {
        let cmp = plan_distributions[i]
            .expected_npv_usd
            .value()
            .total_cmp(&plan_distributions[best_idx].expected_npv_usd.value());
        if cmp == core::cmp::Ordering::Greater
            || (cmp == core::cmp::Ordering::Equal
                && plan_distributions[i].plan_id < plan_distributions[best_idx].plan_id)
        {
            best_idx = i;
        }
    }

    // Per-realization Wait-and-See (perfect information) optimum.
    let mut ws_npvs = Vec::with_capacity(m);
    for w in 0..m {
        let mut best_w = f64::NEG_INFINITY;
        for plan_npvs in &npvs {
            if plan_npvs[w] > best_w {
                best_w = plan_npvs[w];
            }
        }
        ws_npvs.push(best_w);
    }

    let eev_usd = plan_distributions[det_idx].expected_npv_usd.value();
    let rp_usd = plan_distributions[best_idx].expected_npv_usd.value();
    let ws_usd = finite(ws_npvs.iter().sum::<f64>() / (m as f64))?;

    let vss_diffs: Vec<f64> = (0..m)
        .map(|w| npvs[best_idx][w] - npvs[det_idx][w])
        .collect();
    let evpi_diffs: Vec<f64> = (0..m).map(|w| ws_npvs[w] - npvs[best_idx][w]).collect();
    let vss = paired_ci95(&vss_diffs)?;
    let evpi = paired_ci95(&evpi_diffs)?;

    enc.put_str(&plan_distributions[det_idx].plan_id);
    enc.put_str(&plan_distributions[best_idx].plan_id);
    enc.put_u64(norm(eev_usd).to_bits());
    enc.put_u64(norm(rp_usd).to_bits());
    enc.put_u64(norm(ws_usd).to_bits());
    enc.put_u64(norm(vss.mean_usd.value()).to_bits());
    for interval in [vss, evpi] {
        enc.put_u64(norm(interval.ci95_low_usd.value()).to_bits());
        enc.put_u64(norm(interval.ci95_high_usd.value()).to_bits());
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(StochasticLomReport {
        study_id: input.study_id.clone(),
        realization_count: m,
        deterministic_plan_id: plan_distributions[det_idx].plan_id.clone(),
        best_stochastic_plan_id: plan_distributions[best_idx].plan_id.clone(),
        eev_usd: Qty::new(eev_usd),
        rp_usd: Qty::new(rp_usd),
        ws_usd: Qty::new(ws_usd),
        vss,
        evpi,
        vss_statistically_positive_95: vss.ci95_low_usd.value() > 0.0,
        plan_distributions,
        evidence_class: if input.reconciliation_calibrated {
            EvidenceClass::ModelledCalibrated
        } else {
            EvidenceClass::ModelledUncalibrated
        },
        digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_sample_comparison_binds_each_row_and_refuses_incompatible_support() {
        let plan = |name: &str, baseline, amount| CandidateLomPlan {
            plan_id: name.into(),
            is_deterministic_mean_plan: baseline,
            realization_period_cashflows_usd: vec![vec![Qty::new(amount), Qty::new(0.0)]; 2],
        };
        let mut input = StochasticLomInput {
            study_id: "synthetic".into(),
            discount_rate: Qty::new(0.0),
            reconciliation_calibrated: false,
            candidate_plans: vec![plan("det", true, 4.0), plan("alt", false, 6.0)],
        };
        let before = evaluate_stochastic_lom(&input).unwrap();
        assert_eq!(before.vss.mean_usd.value(), 2.0);
        input.candidate_plans[1].realization_period_cashflows_usd =
            vec![vec![Qty::new(5.0), Qty::new(1.0)]; 2];
        let after = evaluate_stochastic_lom(&input).unwrap();
        assert_eq!(before.vss, after.vss);
        assert_ne!(before.digest_hex, after.digest_hex);
        input.reconciliation_calibrated = true;
        assert_ne!(
            after.digest_hex,
            evaluate_stochastic_lom(&input).unwrap().digest_hex
        );
        input.candidate_plans[1].realization_period_cashflows_usd[1].pop();
        assert_eq!(
            evaluate_stochastic_lom(&input).unwrap_err().code,
            "FMINE-REF-109"
        );
        input.candidate_plans[1] = plan("overflow", false, f64::MAX);
        assert_eq!(
            evaluate_stochastic_lom(&input).unwrap_err().code,
            "FMINE-REF-207"
        );
    }
}
