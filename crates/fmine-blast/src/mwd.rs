//! Determinism: BitwisePortable
//! Measure-While-Drilling (MWD) Teale mechanical specific energy → UCS proxy `CorrelationCard`
//! with hierarchical rig/bit bias, plus underground development round advance/overbreak tracking
//! (plan §16.3).

use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};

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
    pub bit_diameter_mm: f64,
    /// Pull-down thrust force `F` (kN).
    pub pulldown_force_kn: f64,
    /// Rotary speed `N` (RPM).
    pub rotary_rpm: f64,
    /// Rotary torque `T` (kN·m).
    pub rotary_torque_knm: f64,
    /// Rate of penetration `ROP` (m/min).
    pub penetration_rate_m_per_min: f64,
    /// Drilling efficiency / empirical correlation factor `eta` mapping SED -> UCS proxy (typically 0.25–0.45).
    pub sed_to_ucs_slope: f64,
    /// Hierarchical rig-and-bit additive bias offset (MPa) estimated from paired core tests.
    pub rig_bit_bias_mpa: f64,
    pub card_calibrated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MwdHardnessProxyReport {
    pub blasthole_id: String,
    pub rig_id: String,
    pub bit_type: String,
    pub bit_area_m2: f64,
    /// Teale thrust term `F / A` (MPa).
    pub thrust_sed_mpa: f64,
    /// Teale rotary term `2 * pi * N * T / (A * ROP)` (MPa).
    pub rotary_sed_mpa: f64,
    /// Total mechanical specific energy of drilling (MPa).
    pub total_sed_mpa: f64,
    /// Hierarchical bias-adjusted UCS proxy (MPa), strictly tagged with its evidence class.
    pub ucs_proxy_mpa: f64,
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
    check_pos(input.bit_diameter_mm, "bit_diameter_mm")?;
    check_nonneg(input.pulldown_force_kn, "pulldown_force_kn")?;
    check_nonneg(input.rotary_rpm, "rotary_rpm")?;
    check_nonneg(input.rotary_torque_knm, "rotary_torque_knm")?;
    check_pos(
        input.penetration_rate_m_per_min,
        "penetration_rate_m_per_min",
    )?;
    check_pos(input.sed_to_ucs_slope, "sed_to_ucs_slope")?;
    if !input.rig_bit_bias_mpa.is_finite() {
        return Err(domain_err(
            "fmine-blast::mwd: rig_bit_bias_mpa must be finite",
        ));
    }

    let d_m = input.bit_diameter_mm / 1_000.0;
    let bit_area_m2 = 0.25 * core::f64::consts::PI * d_m * d_m;
    // F [kN] / A [m^2] = kPa -> / 1000 = MPa
    let thrust_sed_mpa = (input.pulldown_force_kn / bit_area_m2) / 1_000.0;
    // 2*pi * N [rev/min] * T [kN*m] / (A [m^2] * ROP [m/min]) = kJ/m^3 = kPa -> / 1000 = MPa
    let rotary_sed_mpa = (2.0 * core::f64::consts::PI * input.rotary_rpm * input.rotary_torque_knm
        / (bit_area_m2 * input.penetration_rate_m_per_min))
        / 1_000.0;
    let total_sed_mpa = thrust_sed_mpa + rotary_sed_mpa;
    let ucs_proxy_mpa = input.sed_to_ucs_slope * total_sed_mpa + input.rig_bit_bias_mpa;
    if !ucs_proxy_mpa.is_finite() || ucs_proxy_mpa <= 0.0 {
        return Err(domain_err(format!(
            "fmine-blast::mwd: bias-adjusted UCS proxy ({ucs_proxy_mpa:.3} MPa) must be strictly positive"
        )));
    }

    Ok(MwdHardnessProxyReport {
        blasthole_id: input.blasthole_id.clone(),
        rig_id: input.rig_id.clone(),
        bit_type: input.bit_type.clone(),
        bit_area_m2,
        thrust_sed_mpa,
        rotary_sed_mpa,
        total_sed_mpa,
        ucs_proxy_mpa,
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
    pub drilled_hole_depth_m: f64,
    pub surveyed_advance_m: f64,
    pub design_profile_area_m2: f64,
    pub scanned_profile_area_m2: f64,
    pub max_allowed_overbreak_fraction: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DevelopmentRoundReport {
    pub heading_id: String,
    pub round_id: String,
    pub pull_fraction: f64,
    /// Positive = overbreak fraction; negative = underbreak fraction.
    pub profile_deviation_fraction: f64,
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
    check_pos(input.drilled_hole_depth_m, "drilled_hole_depth_m")?;
    check_nonneg(input.surveyed_advance_m, "surveyed_advance_m")?;
    if input.surveyed_advance_m > input.drilled_hole_depth_m * 1.15 {
        return Err(domain_err(
            "fmine-blast::mwd: surveyed_advance_m exceeds 1.15x drilled_hole_depth_m",
        ));
    }
    check_pos(input.design_profile_area_m2, "design_profile_area_m2")?;
    check_pos(input.scanned_profile_area_m2, "scanned_profile_area_m2")?;
    check_nonneg(
        input.max_allowed_overbreak_fraction,
        "max_allowed_overbreak_fraction",
    )?;

    let pull_fraction = input.surveyed_advance_m / input.drilled_hole_depth_m;
    let profile_deviation_fraction = (input.scanned_profile_area_m2 - input.design_profile_area_m2)
        / input.design_profile_area_m2;
    let overbreak_exceeds_policy =
        profile_deviation_fraction > input.max_allowed_overbreak_fraction;

    Ok(DevelopmentRoundReport {
        heading_id: input.heading_id.clone(),
        round_id: input.round_id.clone(),
        pull_fraction,
        profile_deviation_fraction,
        overbreak_exceeds_policy,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
