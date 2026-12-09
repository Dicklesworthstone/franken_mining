//! Determinism: BitwisePortable
//! Measure-While-Drilling (MWD) Teale mechanical specific energy → UCS proxy `CorrelationCard`
//! with hierarchical rig/bit bias, plus underground development round advance/overbreak tracking
//! (plan §16.3).

use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::{Length, Neutral, Qty};

use crate::{
    AreaM2, Fraction, KilonewtonMetres, Kilonewtons, Megapascals, MetresPerMin, Millimetres, Rpm,
};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-blast::mwd: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

fn check_nonneg(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "fmine-blast::mwd: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

/// Rotary blasthole MWD telemetry + hierarchical rig/bit correlation card inputs.
#[derive(Debug, Clone, PartialEq)]
pub struct MwdHardnessInput {
    pub blasthole_id: String,
    pub rig_id: String,
    pub bit_type: String,
    /// Bit diameter (mm).
    pub bit_diameter_mm: Qty<Millimetres>,
    /// Pull-down thrust force `F` (kN).
    pub pulldown_force_kn: Qty<Kilonewtons>,
    /// Rotary speed `N` (RPM).
    pub rotary_rpm: Qty<Rpm>,
    /// Rotary torque `T` (kN·m).
    pub rotary_torque_knm: Qty<KilonewtonMetres>,
    /// Rate of penetration `ROP` (m/min).
    pub penetration_rate_m_per_min: Qty<MetresPerMin>,
    /// Drilling efficiency / empirical correlation factor `eta` mapping SED -> UCS proxy (typically 0.25–0.45).
    pub sed_to_ucs_slope: Qty<Neutral>,
    /// Hierarchical rig-and-bit additive bias offset (MPa) estimated from paired core tests.
    pub rig_bit_bias_mpa: Qty<Megapascals>,
    pub card_calibrated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MwdHardnessProxyReport {
    pub blasthole_id: String,
    pub rig_id: String,
    pub bit_type: String,
    pub bit_area_m2: Qty<AreaM2>,
    /// Teale thrust term `F / A` (MPa).
    pub thrust_sed_mpa: Qty<Megapascals>,
    /// Teale rotary term `2 * pi * N * T / (A * ROP)` (MPa).
    pub rotary_sed_mpa: Qty<Megapascals>,
    /// Total mechanical specific energy of drilling (MPa).
    pub total_sed_mpa: Qty<Megapascals>,
    /// Hierarchical bias-adjusted UCS proxy (MPa), strictly tagged with its evidence class.
    pub ucs_proxy_mpa: Qty<Megapascals>,
    pub evidence_class: EvidenceClass,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Compute Teale MWD Specific Energy of Drilling (MPa) and bias-adjusted UCS proxy (§16.3).
pub fn evaluate_mwd_hardness_proxy(
    input: &MwdHardnessInput,
) -> Result<MwdHardnessProxyReport, Refusal> {
    if input.blasthole_id.trim().is_empty()
        || input.rig_id.trim().is_empty()
        || input.bit_type.trim().is_empty()
    {
        return Err(domain_err(
            "fmine-blast::mwd: blasthole_id, rig_id, and bit_type must be non-empty",
        ));
    }
    let bit_diameter_mm = input.bit_diameter_mm.value();
    let pulldown_force_kn = input.pulldown_force_kn.value();
    let rotary_rpm = input.rotary_rpm.value();
    let rotary_torque_knm = input.rotary_torque_knm.value();
    let penetration_rate_m_per_min = input.penetration_rate_m_per_min.value();
    let sed_to_ucs_slope = input.sed_to_ucs_slope.value();
    let rig_bit_bias_mpa = input.rig_bit_bias_mpa.value();

    check_pos(bit_diameter_mm, "bit_diameter_mm")?;
    check_nonneg(pulldown_force_kn, "pulldown_force_kn")?;
    check_nonneg(rotary_rpm, "rotary_rpm")?;
    check_nonneg(rotary_torque_knm, "rotary_torque_knm")?;
    check_pos(penetration_rate_m_per_min, "penetration_rate_m_per_min")?;
    check_pos(sed_to_ucs_slope, "sed_to_ucs_slope")?;
    if !rig_bit_bias_mpa.is_finite() {
        return Err(domain_err(
            "fmine-blast::mwd: rig_bit_bias_mpa must be finite",
        ));
    }

    let d_m = bit_diameter_mm / 1_000.0;
    let bit_area_m2 = 0.25 * core::f64::consts::PI * d_m * d_m;
    // F [kN] / A [m^2] = kPa -> / 1000 = MPa
    let thrust_sed_mpa = (pulldown_force_kn / bit_area_m2) / 1_000.0;
    // 2*pi * N [rev/min] * T [kN*m] / (A [m^2] * ROP [m/min]) = kJ/m^3 = kPa -> / 1000 = MPa
    let rotary_sed_mpa = (2.0 * core::f64::consts::PI * rotary_rpm * rotary_torque_knm
        / (bit_area_m2 * penetration_rate_m_per_min))
        / 1_000.0;
    let total_sed_mpa = thrust_sed_mpa + rotary_sed_mpa;
    let ucs_proxy_mpa = sed_to_ucs_slope * total_sed_mpa + rig_bit_bias_mpa;
    if !ucs_proxy_mpa.is_finite() || ucs_proxy_mpa <= 0.0 {
        return Err(domain_err(format!(
            "fmine-blast::mwd: bias-adjusted UCS proxy ({ucs_proxy_mpa:.3} MPa) must be strictly positive"
        )));
    }

    Ok(MwdHardnessProxyReport {
        blasthole_id: input.blasthole_id.clone(),
        rig_id: input.rig_id.clone(),
        bit_type: input.bit_type.clone(),
        bit_area_m2: Qty::new(bit_area_m2),
        thrust_sed_mpa: Qty::new(thrust_sed_mpa),
        rotary_sed_mpa: Qty::new(rotary_sed_mpa),
        total_sed_mpa: Qty::new(total_sed_mpa),
        ucs_proxy_mpa: Qty::new(ucs_proxy_mpa),
        evidence_class: if input.card_calibrated {
            EvidenceClass::ModelledCalibrated
        } else {
            EvidenceClass::ModelledUncalibrated
        },
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Underground development round cycle record (design vs surveyed advance & scanned profile, §16.3).
#[derive(Debug, Clone, PartialEq)]
pub struct DevelopmentRoundInput {
    pub heading_id: String,
    pub round_id: String,
    pub drilled_hole_depth_m: Qty<Length>,
    pub surveyed_advance_m: Qty<Length>,
    pub design_profile_area_m2: Qty<AreaM2>,
    pub scanned_profile_area_m2: Qty<AreaM2>,
    pub max_allowed_overbreak_fraction: Qty<Fraction>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DevelopmentRoundReport {
    pub heading_id: String,
    pub round_id: String,
    pub pull_fraction: Qty<Fraction>,
    /// Positive = overbreak fraction; negative = underbreak fraction.
    pub profile_deviation_fraction: Qty<Fraction>,
    pub overbreak_exceeds_policy: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate underground development round pull fraction and scanned-profile overbreak/underbreak.
pub fn evaluate_development_round(
    input: &DevelopmentRoundInput,
) -> Result<DevelopmentRoundReport, Refusal> {
    if input.heading_id.trim().is_empty() || input.round_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-blast::mwd: heading_id and round_id must be non-empty",
        ));
    }
    let drilled_depth = input.drilled_hole_depth_m.value();
    let surveyed_advance = input.surveyed_advance_m.value();
    let design_area = input.design_profile_area_m2.value();
    let scanned_area = input.scanned_profile_area_m2.value();
    let max_overbreak = input.max_allowed_overbreak_fraction.value();

    check_pos(drilled_depth, "drilled_hole_depth_m")?;
    check_nonneg(surveyed_advance, "surveyed_advance_m")?;
    if surveyed_advance > drilled_depth * 1.15 {
        return Err(domain_err(
            "fmine-blast::mwd: surveyed_advance_m exceeds 1.15x drilled_hole_depth_m",
        ));
    }
    check_pos(design_area, "design_profile_area_m2")?;
    check_pos(scanned_area, "scanned_profile_area_m2")?;
    check_nonneg(max_overbreak, "max_allowed_overbreak_fraction")?;

    let pull_fraction = surveyed_advance / drilled_depth;
    let profile_deviation_fraction = (scanned_area - design_area) / design_area;
    let overbreak_exceeds_policy = profile_deviation_fraction > max_overbreak;

    Ok(DevelopmentRoundReport {
        heading_id: input.heading_id.clone(),
        round_id: input.round_id.clone(),
        pull_fraction: Qty::new(pull_fraction),
        profile_deviation_fraction: Qty::new(profile_deviation_fraction),
        overbreak_exceeds_policy,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
