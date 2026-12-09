//! Determinism: BitwisePortable
//! Rock-mass cards and corpus guard rules (`BD-305`, plan §14.1, `E195`, `E392`, `E396–E398`, `G-HIGH-3`).

use fmine_claim::AdditivityClass;
use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::{Neutral, Qty};

use crate::{Percent, StressMpa};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos_finite(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "highwall card: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

/// Water-accounting basis declared on an index-derived rock-mass strength card (`BD-305`, §14.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaterBasis {
    /// Index was normalised dry (RMR groundwater = dry / 15, Q `Jw = 1.0`); safe to pair with
    /// explicit §14.5 pore-pressure fields in LEM without double-counting water.
    DryNormalised,
    /// Index retains as-logged wet groundwater rating or `Jw < 1.0`.
    AsLogged,
}

/// Excavation applicability domain for empirical rock-mass cards (`G-HIGH-3`, `E397`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcavationDomain {
    TunnelSupport,
    OpenPitSlope,
}

/// Index-derived strength card metadata checked before LEM with explicit pore pressure (`E392`).
#[derive(Debug, Clone, PartialEq)]
pub struct StrengthCardInput {
    pub card_id: String,
    pub water_basis: WaterBasis,
    /// Optional Q-system joint water reduction factor `Jw`; must equal `1.0` when `DryNormalised`.
    pub q_jw: Option<Qty<Neutral>>,
    /// Whether explicit §14.5 pore-pressure field is also supplied to the LEM run.
    pub lem_has_explicit_pore_pressure: bool,
}

/// Lint that water is counted at most once (`BD-305`, plan §14.1): refuses with `FMINE-REF-105`
/// (`"water double-counted"`) when an LEM run with explicit pore pressure receives a non-dry-normalised
/// index strength card or `Jw != 1.0`.
pub fn lint_water_basis_for_lem(input: &StrengthCardInput) -> Result<(), Refusal> {
    if input.card_id.trim().is_empty() {
        return Err(domain_err("highwall card: card_id must be non-empty"));
    }
    if let Some(jw) = input.q_jw.map(Qty::value) {
        check_pos_finite(jw, "q_jw")?;
    }
    if input.lem_has_explicit_pore_pressure {
        if input.water_basis != WaterBasis::DryNormalised {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!(
                    "water double-counted: strength card '{}' has water_basis=AsLogged while LEM \
                     also supplies explicit §14.5 pore pressure; use DryNormalised (groundwater dry, Jw = 1)",
                    input.card_id
                ),
            ));
        }
        if let Some(jw) = input.q_jw.map(Qty::value)
            && (jw - 1.0).abs() > 1e-12
        {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!(
                    "water double-counted: strength card '{}' declares DryNormalised but carries \
                     Jw = {jw} != 1.0 alongside explicit §14.5 pore pressure",
                    input.card_id
                ),
            ));
        }
    }
    Ok(())
}

/// Inputs for the Barton Q-system rock-mass card (`BD-305`, `E397`, `G-HIGH-3`):
/// `Q = (max(RQD, 10) / Jn) * (Jr / Ja) * (Jw / SRF)`.
#[derive(Debug, Clone, PartialEq)]
pub struct QCardInput {
    pub domain_id: String,
    pub excavation_domain: ExcavationDomain,
    /// Site-specific open-pit calibration citation; `None` triggers `FMINE-REF-203` on open pits.
    pub site_calibration_ref: Option<String>,
    /// Rock Quality Designation percentage in `[0, 100]` (floored at `10.0` per Barton `E397`).
    pub rqd_percent: Qty<Percent>,
    pub jn: Qty<Neutral>,
    pub jr: Qty<Neutral>,
    pub ja: Qty<Neutral>,
    pub jw: Qty<Neutral>,
    pub srf: Qty<Neutral>,
}

/// Evaluated Q-system card output (strictly `NonAdditive` ordinal index per `INV-014`).
#[derive(Debug, Clone, PartialEq)]
pub struct QCardReport {
    pub domain_id: String,
    pub rqd_effective_percent: Qty<Percent>,
    pub rqd_floor_applied: bool,
    pub q_value: Qty<Neutral>,
    pub water_basis: WaterBasis,
    pub additivity: AdditivityClass,
    pub evidence_class: EvidenceClass,
    pub sole_design_input_allowed: bool,
    pub geotechnical_signoff: bool,
    pub digest_hex: String,
}

/// Evaluate Barton's Q card with mandatory `max(RQD, 10)` floor (`E397`) and `G-HIGH-3` validity
/// domain check (open-pit use without site calibration refuses with `FMINE-REF-203`).
pub fn evaluate_q_card(input: &QCardInput) -> Result<QCardReport, Refusal> {
    if input.domain_id.trim().is_empty() {
        return Err(domain_err("Q card: domain_id must be non-empty"));
    }
    let rqd_percent = input.rqd_percent.value();
    let jn = input.jn.value();
    let jr = input.jr.value();
    let ja = input.ja.value();
    let jw = input.jw.value();
    let srf = input.srf.value();
    if !rqd_percent.is_finite() || !(0.0..=100.0).contains(&rqd_percent) {
        return Err(domain_err(format!(
            "Q card: rqd_percent ({rqd_percent}) must lie in [0, 100]"
        )));
    }
    check_pos_finite(jn, "jn")?;
    check_pos_finite(jr, "jr")?;
    check_pos_finite(ja, "ja")?;
    check_pos_finite(jw, "jw")?;
    check_pos_finite(srf, "srf")?;

    let has_site_cal = input
        .site_calibration_ref
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    if input.excavation_domain == ExcavationDomain::OpenPitSlope && !has_site_cal {
        return Err(Refusal::new(
            RefusalCode::OutsideAoa203,
            format!(
                "G-HIGH-3 OutsideValidity: Q card for domain '{}' has validity domain TunnelSupport \
                 (E397); OpenPitSlope evaluation requires a registered site calibration reference",
                input.domain_id
            ),
        ));
    }

    let rqd_floor_applied = rqd_percent < 10.0;
    let rqd_effective_percent = rqd_percent.max(10.0);
    let q_value = (rqd_effective_percent / jn) * (jr / ja) * (jw / srf);
    if !q_value.is_finite() {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "Q card evaluation overflowed binary64",
        ));
    }
    let water_basis = if (jw - 1.0).abs() <= 1e-12 {
        WaterBasis::DryNormalised
    } else {
        WaterBasis::AsLogged
    };
    let evidence_class = if has_site_cal {
        EvidenceClass::ModelledCalibrated
    } else {
        EvidenceClass::ModelledUncalibrated
    };

    let mut enc = Encoder::new_frame(*b"HQCD", 1);
    enc.put_str(&input.domain_id);
    enc.put_u64(rqd_effective_percent.to_bits());
    enc.put_u64(q_value.to_bits());
    enc.put_u8(u8::from(rqd_floor_applied));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(QCardReport {
        domain_id: input.domain_id.clone(),
        rqd_effective_percent: Qty::new(rqd_effective_percent),
        rqd_floor_applied,
        q_value: Qty::new(q_value),
        water_basis,
        additivity: AdditivityClass::NonAdditive,
        evidence_class,
        sole_design_input_allowed: false,
        geotechnical_signoff: false,
        digest_hex,
    })
}

/// Inputs for the `UCS(Is50) = k * Is50` empirical conversion card (`BD-305`, `E396`, `G-HIGH-3`).
#[derive(Debug, Clone, PartialEq)]
pub struct UcsFromIs50Input {
    pub domain_id: String,
    /// Point-load strength index `Is50` in MPa (must lie inside `[min_is50_mpa, max_is50_mpa]`).
    pub is50_mpa: Qty<StressMpa>,
    /// Conversion factor `k` (e.g. textbook prior `20.0`, or domain-calibrated `k`).
    pub k_factor: Qty<Neutral>,
    /// Relative test/conversion uncertainty fraction (e.g. `0.20` for textbook `±20%`, `E396`).
    pub rel_error_fraction: Qty<Neutral>,
    /// Valid lower bound of `Is50` in MPa for this card's validity box.
    pub min_is50_mpa: Qty<StressMpa>,
    /// Valid upper bound of `Is50` in MPa for this card's validity box.
    pub max_is50_mpa: Qty<StressMpa>,
    /// Domain-specific calibration study reference (`None` marks output `EvidenceClass::Assumed`).
    pub domain_calibration_ref: Option<String>,
}

/// Evaluated `UCS(Is50)` conversion output with explicit uncertainty interval & evidence class.
#[derive(Debug, Clone, PartialEq)]
pub struct UcsFromIs50Report {
    pub domain_id: String,
    pub ucs_point_mpa: Qty<StressMpa>,
    pub ucs_lo_mpa: Qty<StressMpa>,
    pub ucs_hi_mpa: Qty<StressMpa>,
    pub k_factor: Qty<Neutral>,
    pub evidence_class: EvidenceClass,
    pub additivity: AdditivityClass,
    pub geotechnical_signoff: bool,
    pub digest_hex: String,
}

/// Evaluate `UCS = k * Is50` inside its declared validity box (`G-HIGH-3`, `E396`).
/// Textbook prior `k ≈ 20 ± 20%` without a domain calibration reference is always `Assumed`.
pub fn evaluate_ucs_from_is50(input: &UcsFromIs50Input) -> Result<UcsFromIs50Report, Refusal> {
    if input.domain_id.trim().is_empty() {
        return Err(domain_err("UCS(Is50): domain_id must be non-empty"));
    }
    let is50_mpa = input.is50_mpa.value();
    let k_factor = input.k_factor.value();
    let rel_error_fraction = input.rel_error_fraction.value();
    let min_is50_mpa = input.min_is50_mpa.value();
    let max_is50_mpa = input.max_is50_mpa.value();
    check_pos_finite(is50_mpa, "is50_mpa")?;
    check_pos_finite(k_factor, "k_factor")?;
    check_pos_finite(min_is50_mpa, "min_is50_mpa")?;
    check_pos_finite(max_is50_mpa, "max_is50_mpa")?;
    if min_is50_mpa >= max_is50_mpa {
        return Err(domain_err(
            "UCS(Is50): min_is50_mpa must be strictly less than max_is50_mpa",
        ));
    }
    if !rel_error_fraction.is_finite() || !(0.0..1.0).contains(&rel_error_fraction) {
        return Err(domain_err(
            "UCS(Is50): rel_error_fraction must lie in [0, 1)",
        ));
    }
    if is50_mpa < min_is50_mpa || is50_mpa > max_is50_mpa {
        return Err(Refusal::new(
            RefusalCode::OutsideAoa203,
            format!(
                "G-HIGH-3 OutsideValidity: Is50={:.3} MPa for domain '{}' lies outside validity box \
                 [{:.3}, {:.3}] MPa",
                is50_mpa, input.domain_id, min_is50_mpa, max_is50_mpa
            ),
        ));
    }

    let ucs_point_mpa = k_factor * is50_mpa;
    let ucs_lo_mpa = ucs_point_mpa * (1.0 - rel_error_fraction);
    let ucs_hi_mpa = ucs_point_mpa * (1.0 + rel_error_fraction);
    let has_cal = input
        .domain_calibration_ref
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let evidence_class = if has_cal {
        EvidenceClass::ModelledCalibrated
    } else {
        EvidenceClass::Assumed
    };

    let mut enc = Encoder::new_frame(*b"HUCS", 1);
    enc.put_str(&input.domain_id);
    enc.put_u64(ucs_point_mpa.to_bits());
    enc.put_u64(ucs_lo_mpa.to_bits());
    enc.put_u64(ucs_hi_mpa.to_bits());
    enc.put_u8(u8::from(has_cal));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(UcsFromIs50Report {
        domain_id: input.domain_id.clone(),
        ucs_point_mpa: Qty::new(ucs_point_mpa),
        ucs_lo_mpa: Qty::new(ucs_lo_mpa),
        ucs_hi_mpa: Qty::new(ucs_hi_mpa),
        k_factor: input.k_factor,
        evidence_class,
        additivity: AdditivityClass::NonAdditive,
        geotechnical_signoff: false,
        digest_hex,
    })
}

/// Input for model-currency & independent-review check (`E195`, Carlin GQ7CN Feb 2024 lesson).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelCurrencyInput {
    pub sector_id: String,
    pub geology_model_year: u16,
    pub stability_analysis_year: u16,
    pub current_year: u16,
    pub max_model_age_years: u16,
    pub independently_reviewed: bool,
}

/// Currency and review posture of a geotechnical design model (`E195`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelCurrencyStatus {
    CurrentAndReviewed,
    StaleOrUnreviewed,
}

/// Output of model-currency audit (never promotes stale/unreviewed designs to sign-off).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelCurrencyReport {
    pub sector_id: String,
    pub geology_age_years: u16,
    pub analysis_age_years: u16,
    pub status: ModelCurrencyStatus,
    pub findings: Vec<String>,
    pub geotechnical_signoff: bool,
}

/// Audit geology-model age, stability-analysis age, and independent review status (`E195`).
pub fn evaluate_model_currency(input: &ModelCurrencyInput) -> Result<ModelCurrencyReport, Refusal> {
    if input.sector_id.trim().is_empty() {
        return Err(domain_err("model currency: sector_id must be non-empty"));
    }
    if input.geology_model_year > input.current_year
        || input.stability_analysis_year > input.current_year
    {
        return Err(domain_err(
            "model currency: model/analysis year cannot exceed current_year",
        ));
    }
    let geology_age_years = input.current_year - input.geology_model_year;
    let analysis_age_years = input.current_year - input.stability_analysis_year;
    let mut findings = Vec::new();
    if geology_age_years > input.max_model_age_years {
        findings.push(format!(
            "geology model age ({geology_age_years} yr) exceeds policy ceiling ({} yr)",
            input.max_model_age_years
        ));
    }
    if analysis_age_years > input.max_model_age_years {
        findings.push(format!(
            "stability analysis age ({analysis_age_years} yr) exceeds policy ceiling ({} yr)",
            input.max_model_age_years
        ));
    }
    if !input.independently_reviewed {
        findings.push(
            "design analysis lacks recorded independent geotechnical review (E195)".to_string(),
        );
    }
    let status = if findings.is_empty() {
        ModelCurrencyStatus::CurrentAndReviewed
    } else {
        ModelCurrencyStatus::StaleOrUnreviewed
    };
    Ok(ModelCurrencyReport {
        sector_id: input.sector_id.clone(),
        geology_age_years,
        analysis_age_years,
        status,
        findings,
        geotechnical_signoff: false,
    })
}
