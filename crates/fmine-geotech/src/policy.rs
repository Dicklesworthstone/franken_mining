//! Determinism: BitwisePortable
//! Site-registered Highwall Design Acceptance Criteria (`dac_basis`) evaluation (`BD-305`,
//! plan §14.2, `E214`, `E215`, `G-HIGH-2`, `INV-002`).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::Qty;

use crate::{FactorOfSafety, Probability};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Site-registered Design Acceptance Criteria basis (`BD-305`, plan §14.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DacBasis {
    /// Deterministic FoS criterion only (e.g. Kibali open pits `E214`, Kibali CTSF3 `E215`).
    FoS,
    /// Calibrated probability-of-failure criterion only.
    PoF,
    /// Joint FoS and calibrated PoF criteria (e.g. Read & Stacey 2009 pattern).
    FoSAndPoF,
}

/// Site acceptance policy registered as data (`BD-305`, §14.2).
#[derive(Debug, Clone, PartialEq)]
pub struct HighwallAcceptancePolicy {
    pub site_id: String,
    pub sector_class: String,
    pub dac_basis: DacBasis,
    /// Static minimum Factor of Safety threshold (required for `FoS` and `FoSAndPoF`).
    pub min_fos_static: Option<Qty<FactorOfSafety>>,
    /// Optional pseudo-static minimum FoS threshold (e.g. Kibali CTSF3 `> 1.1`, `E215`).
    pub min_fos_pseudostatic: Option<Qty<FactorOfSafety>>,
    /// Nullable maximum Probability of Failure threshold (required for `PoF` and `FoSAndPoF`).
    pub pof_threshold: Option<Qty<Probability>>,
    pub citation: String,
}

/// Sector stability evidence submitted against a site's `HighwallAcceptancePolicy`.
#[derive(Debug, Clone, PartialEq)]
pub struct SectorStabilityInput {
    pub sector_id: String,
    pub fos_static: Qty<FactorOfSafety>,
    pub fos_pseudostatic: Option<Qty<FactorOfSafety>>,
    /// Candidate PoF = `P(FoS < 1)` if computed over a realization ensemble.
    pub candidate_pof: Option<Qty<Probability>>,
    /// True ONLY when inputs have a vetted/calibrated reference class (`G-HIGH-2`, §9.3).
    pub inputs_calibrated: bool,
    /// Explicit UU flip margin stated whenever PoF is uncalibrated or suppressed (`G-HIGH-2`).
    pub uu_flip_margin_note: String,
}

/// Outcome of comparing sector evidence against the site's registered policy (evidence for the
/// engineer's design acceptance, NEVER a geotechnical sign-off).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcceptanceVerdict {
    MeetsRegisteredPolicy,
    BelowRegisteredPolicy,
    IndeterminateUncalibratedPof,
}

/// Rendered acceptance-policy evaluation carrying exact margins, `G-HIGH-2` PoF handling,
/// and `INV-002` permanently-false authority flags.
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptanceEvaluationReport {
    pub site_id: String,
    pub sector_id: String,
    pub dac_basis: DacBasis,
    pub verdict: AcceptanceVerdict,
    pub fos_static_margin: Option<Qty<FactorOfSafety>>,
    pub fos_pseudostatic_margin: Option<Qty<FactorOfSafety>>,
    /// Reported calibrated PoF; `None` if uncalibrated (`G-HIGH-2` suppresses uncalibrated PoF!).
    pub stated_pof: Option<Qty<Probability>>,
    /// True when `stated_pof` is displayed purely as side-by-side evidence on an `FoS`-only policy.
    pub pof_is_advisory_evidence_only: bool,
    /// Explicit UU flip margin always retained for uncalibrated or boundary governance (`G-HIGH-2`).
    pub uu_flip_margin_note: String,
    /// Permanently `false` (`INV-002`).
    pub geotechnical_signoff: bool,
    /// Permanently `false` (`INV-002`).
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

/// Evaluate sector stability evidence strictly on the site's declared `dac_basis` (`BD-305`,
/// `E214`, `E215`, `G-HIGH-2`).
pub fn evaluate_acceptance_policy(
    policy: &HighwallAcceptancePolicy,
    input: &SectorStabilityInput,
) -> Result<AcceptanceEvaluationReport, Refusal> {
    if policy.site_id.trim().is_empty() || input.sector_id.trim().is_empty() {
        return Err(domain_err(
            "acceptance policy: site_id and sector_id must be non-empty",
        ));
    }
    let fos_static = input.fos_static.value();
    if !fos_static.is_finite() || fos_static <= 0.0 {
        return Err(domain_err(
            "acceptance policy: fos_static must be finite and > 0",
        ));
    }
    if let Some(fp) = input.fos_pseudostatic.map(Qty::value)
        && (!fp.is_finite() || fp <= 0.0)
    {
        return Err(domain_err(
            "acceptance policy: fos_pseudostatic must be finite and > 0",
        ));
    }
    if let Some(pof) = input.candidate_pof.map(Qty::value)
        && (!pof.is_finite() || !(0.0..=1.0).contains(&pof))
    {
        return Err(domain_err(
            "acceptance policy: candidate_pof must lie in [0, 1]",
        ));
    }
    if input.uu_flip_margin_note.trim().is_empty() {
        return Err(Refusal::new(
            RefusalCode::UnbudgetedUnknowns204,
            "G-UU / G-HIGH-2: sector stability evaluation must carry a non-empty UU flip margin",
        ));
    }

    match policy.dac_basis {
        DacBasis::FoS => {
            if policy.min_fos_static.is_none() {
                return Err(domain_err("FoS policy requires min_fos_static"));
            }
        }
        DacBasis::PoF => {
            if policy.pof_threshold.is_none() {
                return Err(domain_err("PoF policy requires pof_threshold"));
            }
        }
        DacBasis::FoSAndPoF => {
            if policy.min_fos_static.is_none() || policy.pof_threshold.is_none() {
                return Err(domain_err(
                    "FoSAndPoF policy requires both min_fos_static and pof_threshold",
                ));
            }
        }
    }
    if let Some(t) = policy.min_fos_static.map(Qty::value)
        && (!t.is_finite() || t <= 0.0)
    {
        return Err(domain_err("min_fos_static must be finite and > 0"));
    }
    if let Some(t) = policy.min_fos_pseudostatic.map(Qty::value)
        && (!t.is_finite() || t <= 0.0)
    {
        return Err(domain_err("min_fos_pseudostatic must be finite and > 0"));
    }
    if let Some(t) = policy.pof_threshold.map(Qty::value)
        && (!t.is_finite() || !(0.0..=1.0).contains(&t))
    {
        return Err(domain_err("pof_threshold must lie in [0, 1]"));
    }

    let fos_static_margin = policy
        .min_fos_static
        .map(|req| Qty::new(fos_static - req.value()));
    let fos_pseudostatic_margin = match (policy.min_fos_pseudostatic, input.fos_pseudostatic) {
        (Some(req), Some(obs)) => Some(Qty::new(obs.value() - req.value())),
        (Some(_), None) => {
            return Err(Refusal::new(
                RefusalCode::NotObservable202,
                "policy specifies min_fos_pseudostatic but sector input omitted fos_pseudostatic",
            ));
        }
        (None, _) => None,
    };

    // G-HIGH-2: suppress PoF whenever inputs are not calibrated / vetted.
    let stated_pof = if input.inputs_calibrated {
        input.candidate_pof
    } else {
        None
    };
    let pof_is_advisory_evidence_only = policy.dac_basis == DacBasis::FoS;

    let fos_ok = fos_static_margin.is_none_or(|m| m.value() >= 0.0)
        && fos_pseudostatic_margin.is_none_or(|m| m.value() >= 0.0);

    let verdict = match policy.dac_basis {
        DacBasis::FoS => {
            if fos_ok {
                AcceptanceVerdict::MeetsRegisteredPolicy
            } else {
                AcceptanceVerdict::BelowRegisteredPolicy
            }
        }
        DacBasis::PoF => match (stated_pof, policy.pof_threshold) {
            (Some(p), Some(thr)) if p.value() <= thr.value() => {
                AcceptanceVerdict::MeetsRegisteredPolicy
            }
            (Some(_), Some(_)) => AcceptanceVerdict::BelowRegisteredPolicy,
            _ => AcceptanceVerdict::IndeterminateUncalibratedPof,
        },
        DacBasis::FoSAndPoF => {
            if !fos_ok {
                AcceptanceVerdict::BelowRegisteredPolicy
            } else {
                match (stated_pof, policy.pof_threshold) {
                    (Some(p), Some(thr)) if p.value() <= thr.value() => {
                        AcceptanceVerdict::MeetsRegisteredPolicy
                    }
                    (Some(_), Some(_)) => AcceptanceVerdict::BelowRegisteredPolicy,
                    _ => AcceptanceVerdict::IndeterminateUncalibratedPof,
                }
            }
        }
    };

    let mut enc = Encoder::new_frame(*b"HDAC", 1);
    enc.put_str(&policy.site_id);
    enc.put_str(&input.sector_id);
    enc.put_u64(fos_static.to_bits());
    enc.put_u8(match verdict {
        AcceptanceVerdict::MeetsRegisteredPolicy => 1,
        AcceptanceVerdict::BelowRegisteredPolicy => 2,
        AcceptanceVerdict::IndeterminateUncalibratedPof => 3,
    });
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(AcceptanceEvaluationReport {
        site_id: policy.site_id.clone(),
        sector_id: input.sector_id.clone(),
        dac_basis: policy.dac_basis,
        verdict,
        fos_static_margin,
        fos_pseudostatic_margin,
        stated_pof,
        pof_is_advisory_evidence_only,
        uu_flip_margin_note: input.uu_flip_margin_note.clone(),
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}
