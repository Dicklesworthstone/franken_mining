//! Determinism: BitwisePortable
//! Kuz-Ram (`19/30` exponent, plan §16.3 & Appendix G row 6), Swebrec fines-tail PSD, and
//! optical camera fines-under-counting bias cards.

use fmine_core::codec::Encoder;
use fmine_core::det::{exp, ln};
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::{Length, Neutral, Qty};

use crate::{Centimetres, Fraction, MassKg, Millimetres, PowderFactor};

/// Exact Kuz-Ram RWS exponent `19/30` (plan §16.3, Appendix G row 6 — never `19/20`).
pub const KUZ_RAM_RWS_EXPONENT: f64 = 19.0 / 30.0;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-blast::fragmentation: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

fn check_nonneg(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "fmine-blast::fragmentation: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

fn pow_pos(base: f64, exponent: f64) -> f64 {
    exp(exponent * ln(base))
}

/// Inputs for the Kuz-Ram median fragment size (`x50`) and Cunningham uniformity index (`n`).
#[derive(Debug, Clone, PartialEq)]
pub struct KuzRamInput {
    pub domain_id: String,
    /// Per-domain learned rock factor `A` (dimensionless, typically 0.8–22).
    pub rock_factor_a: Qty<Neutral>,
    /// Powder factor `K` (kg explosive per m^3 rock).
    pub powder_factor_kg_per_m3: Qty<PowderFactor>,
    /// Explosive charge mass per blasthole `Q` (kg).
    pub charge_mass_kg: Qty<MassKg>,
    /// Relative weight strength `RWS` of explosive (ANFO = 100, TNT = 115).
    pub rws_anfo_100: Qty<Neutral>,
    /// Burden `B` (m).
    pub burden_m: Qty<Length>,
    /// Spacing `S` (m).
    pub spacing_m: Qty<Length>,
    /// Hole diameter `d` (mm).
    pub hole_diameter_mm: Qty<Millimetres>,
    /// Drilling accuracy standard deviation `W` (m).
    pub drilling_accuracy_sd_m: Qty<Length>,
    /// Total charge length `L` (m).
    pub charge_length_m: Qty<Length>,
    /// Bench height `H` (m).
    pub bench_height_m: Qty<Length>,
    /// True for staggered drilling pattern (`1.1x` uniformity multiplier), false for rectangular.
    pub staggered_pattern: bool,
    /// True if rock factor `A` has been calibrated to site sieve/belt-cut data.
    pub domain_calibrated: bool,
}

/// Kuz-Ram fragmentation prediction report.
#[derive(Debug, Clone, PartialEq)]
pub struct KuzRamReport {
    pub domain_id: String,
    /// Median fragment size `x50` (cm, canonical Kuz-Ram output unit).
    pub x50_cm: Qty<Centimetres>,
    /// Median fragment size `x50` (mm).
    pub x50_mm: Qty<Millimetres>,
    /// Cunningham uniformity index `n` (clamped-free raw formula; refused if <= 0).
    pub uniformity_index_n: Qty<Neutral>,
    pub rws_exponent_used: Qty<Neutral>,
    pub evidence_class: EvidenceClass,
    pub digest_hex: String,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate Kuz-Ram `x50 = A * K^(-0.8) * Q^(1/6) * (115 / RWS)^(19/30)` and uniformity index `n`.
pub fn evaluate_kuz_ram(input: &KuzRamInput) -> Result<KuzRamReport, Refusal> {
    if input.domain_id.trim().is_empty() {
        return Err(domain_err("fmine-blast: domain_id must be non-empty"));
    }
    let rock_factor_a = input.rock_factor_a.value();
    let powder_factor_kg_per_m3 = input.powder_factor_kg_per_m3.value();
    let charge_mass_kg = input.charge_mass_kg.value();
    let rws_anfo_100 = input.rws_anfo_100.value();
    let burden_m = input.burden_m.value();
    let spacing_m = input.spacing_m.value();
    let hole_diameter_mm = input.hole_diameter_mm.value();
    let drilling_accuracy_sd_m = input.drilling_accuracy_sd_m.value();
    let charge_length_m = input.charge_length_m.value();
    let bench_height_m = input.bench_height_m.value();

    check_pos(rock_factor_a, "rock_factor_a")?;
    check_pos(powder_factor_kg_per_m3, "powder_factor_kg_per_m3")?;
    check_pos(charge_mass_kg, "charge_mass_kg")?;
    check_pos(rws_anfo_100, "rws_anfo_100")?;
    check_pos(burden_m, "burden_m")?;
    check_pos(spacing_m, "spacing_m")?;
    check_pos(hole_diameter_mm, "hole_diameter_mm")?;
    check_nonneg(drilling_accuracy_sd_m, "drilling_accuracy_sd_m")?;
    check_pos(charge_length_m, "charge_length_m")?;
    check_pos(bench_height_m, "bench_height_m")?;

    let x50_cm = rock_factor_a
        * pow_pos(powder_factor_kg_per_m3, -0.8)
        * pow_pos(charge_mass_kg, 1.0 / 6.0)
        * pow_pos(115.0 / rws_anfo_100, KUZ_RAM_RWS_EXPONENT);
    let x50_mm = x50_cm * 10.0;

    // Cunningham (1987) uniformity index:
    // n = (2.2 - 14 B/d) * sqrt((1 + S/B)/2) * (1 - W/B) * (L/H) * (1.1 if staggered else 1.0)
    let ratio_bd = burden_m / hole_diameter_mm;
    let base_term = 2.2 - 14.0 * ratio_bd;
    let ratio_sb = spacing_m / burden_m;
    let acc_term = 1.0 - drilling_accuracy_sd_m / burden_m;
    let pattern_mult = if input.staggered_pattern { 1.1 } else { 1.0 };
    let n = base_term
        * fmine_core::det::sqrt(0.5 * (1.0 + ratio_sb))
        * acc_term
        * (charge_length_m / bench_height_m)
        * pattern_mult;
    if !n.is_finite() || n <= 0.0 {
        return Err(domain_err(format!(
            "fmine-blast: computed Cunningham uniformity index n = {n:.4} is non-positive (check B/d or W/B)"
        )));
    }

    let evidence_class = if input.domain_calibrated {
        EvidenceClass::ModelledCalibrated
    } else {
        EvidenceClass::ModelledUncalibrated
    };

    let mut enc = Encoder::new_frame(*b"KR19", 1);
    enc.put_str(&input.domain_id);
    enc.put_u64(x50_mm.to_bits());
    enc.put_u64(n.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(KuzRamReport {
        domain_id: input.domain_id.clone(),
        x50_cm: Qty::new(x50_cm),
        x50_mm: Qty::new(x50_mm),
        uniformity_index_n: Qty::new(n),
        rws_exponent_used: Qty::new(KUZ_RAM_RWS_EXPONENT),
        evidence_class,
        digest_hex,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Inputs for the Swebrec particle-size distribution (fixes Rosin–Rammler's fines tail, §16.3).
#[derive(Debug, Clone, PartialEq)]
pub struct SwebrecInput {
    pub domain_id: String,
    pub x50_mm: Qty<Millimetres>,
    pub x_max_mm: Qty<Millimetres>,
    pub undulation_b: Qty<Neutral>,
    /// Sieve sizes `x` (mm) at which cumulative fraction passing `P(x)` is evaluated.
    pub eval_sizes_mm: Vec<Qty<Millimetres>>,
    pub domain_calibrated: bool,
}

/// Evaluated Swebrec passing curve and key SAG/crusher quantiles (`P20`, `P50`, `P80`).
#[derive(Debug, Clone, PartialEq)]
pub struct SwebrecCurveReport {
    pub domain_id: String,
    pub p20_mm: Qty<Millimetres>,
    pub p50_mm: Qty<Millimetres>,
    pub p80_mm: Qty<Millimetres>,
    /// `(size_mm, fraction_passing)` pairs in input order.
    pub passing_curve: Vec<(Qty<Millimetres>, Qty<Fraction>)>,
    pub evidence_class: EvidenceClass,
    pub digest_hex: String,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

fn swebrec_passing(x: f64, x50: f64, x_max: f64, b: f64) -> f64 {
    if x >= x_max {
        return 1.0;
    }
    let ratio = ln(x_max / x) / ln(x_max / x50);
    1.0 / (1.0 + pow_pos(ratio, b))
}

fn swebrec_quantile(p: f64, x50: f64, x_max: f64, b: f64) -> f64 {
    let odds = (1.0 / p) - 1.0;
    let log_ratio = ln(x_max / x50) * pow_pos(odds, 1.0 / b);
    x_max * exp(-log_ratio)
}

/// Evaluate Swebrec `P(x) = 1 / (1 + [ln(x_max/x) / ln(x_max/x50)]^b)` and inverse quantiles.
pub fn evaluate_swebrec(input: &SwebrecInput) -> Result<SwebrecCurveReport, Refusal> {
    if input.domain_id.trim().is_empty() {
        return Err(domain_err("fmine-blast: domain_id must be non-empty"));
    }
    let x50_mm = input.x50_mm.value();
    let x_max_mm = input.x_max_mm.value();
    let undulation_b = input.undulation_b.value();

    check_pos(x50_mm, "x50_mm")?;
    check_pos(x_max_mm, "x_max_mm")?;
    check_pos(undulation_b, "undulation_b")?;
    if x50_mm >= x_max_mm {
        return Err(domain_err(format!(
            "fmine-blast::swebrec: x50_mm ({x50_mm}) must be strictly less than x_max_mm ({x_max_mm})"
        )));
    }
    let mut passing_curve = Vec::with_capacity(input.eval_sizes_mm.len());
    for &x_qty in &input.eval_sizes_mm {
        let x = x_qty.value();
        check_pos(x, "eval_size_mm")?;
        let p = swebrec_passing(x, x50_mm, x_max_mm, undulation_b);
        passing_curve.push((Qty::new(x), Qty::new(p)));
    }

    let p20_mm = swebrec_quantile(0.20, x50_mm, x_max_mm, undulation_b);
    let p50_mm = x50_mm;
    let p80_mm = swebrec_quantile(0.80, x50_mm, x_max_mm, undulation_b);
    let evidence_class = if input.domain_calibrated {
        EvidenceClass::ModelledCalibrated
    } else {
        EvidenceClass::ModelledUncalibrated
    };

    let mut enc = Encoder::new_frame(*b"SWBR", 1);
    enc.put_str(&input.domain_id);
    enc.put_u64(p20_mm.to_bits());
    enc.put_u64(p50_mm.to_bits());
    enc.put_u64(p80_mm.to_bits());
    enc.put_u64(passing_curve.len() as u64);
    for &(x, p) in &passing_curve {
        enc.put_u64(x.value().to_bits());
        enc.put_u64(p.value().to_bits());
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(SwebrecCurveReport {
        domain_id: input.domain_id.clone(),
        p20_mm: Qty::new(p20_mm),
        p50_mm: Qty::new(p50_mm),
        p80_mm: Qty::new(p80_mm),
        passing_curve,
        evidence_class,
        digest_hex,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Optical fragmentation camera bias record (image methods under-count fines, plan §16.3).
#[derive(Debug, Clone, PartialEq)]
pub struct ImageFinesBiasInput {
    pub sensor_id: String,
    pub camera_fines_cutoff_mm: Qty<Millimetres>,
    pub optical_p50_mm: Qty<Millimetres>,
    pub sieve_reference_p50_mm: Option<Qty<Millimetres>>,
    pub optical_fines_fraction_below_cutoff: Qty<Fraction>,
    pub swebrec_expected_fines_below_cutoff: Qty<Fraction>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImageFinesBiasReport {
    pub sensor_id: String,
    pub fines_under_count_fraction: Qty<Fraction>,
    pub p50_coarsening_bias_mm: Option<Qty<Millimetres>>,
    pub calibrated_to_sieve: bool,
    pub evidence_class: EvidenceClass,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Quantify optical camera fines under-counting relative to Swebrec/sieve truth (§16.3).
pub fn evaluate_image_fines_bias(
    input: &ImageFinesBiasInput,
) -> Result<ImageFinesBiasReport, Refusal> {
    if input.sensor_id.trim().is_empty() {
        return Err(domain_err("fmine-blast: sensor_id must be non-empty"));
    }
    let cutoff = input.camera_fines_cutoff_mm.value();
    let optical_p50 = input.optical_p50_mm.value();
    let optical_fines = input.optical_fines_fraction_below_cutoff.value();
    let swebrec_fines = input.swebrec_expected_fines_below_cutoff.value();

    check_pos(cutoff, "camera_fines_cutoff_mm")?;
    check_pos(optical_p50, "optical_p50_mm")?;
    if !optical_fines.is_finite() || !(0.0..=1.0).contains(&optical_fines) {
        return Err(domain_err(
            "fmine-blast: optical_fines_fraction_below_cutoff must lie in [0, 1]",
        ));
    }
    if !swebrec_fines.is_finite() || !(0.0..=1.0).contains(&swebrec_fines) {
        return Err(domain_err(
            "fmine-blast: swebrec_expected_fines_below_cutoff must lie in [0, 1]",
        ));
    }
    let p50_coarsening_bias_mm = match input.sieve_reference_p50_mm {
        Some(sieve) => {
            check_pos(sieve.value(), "sieve_reference_p50_mm")?;
            Some(Qty::new(optical_p50 - sieve.value()))
        }
        None => None,
    };
    let calibrated_to_sieve = p50_coarsening_bias_mm.is_some();
    let fines_under_count_fraction = swebrec_fines - optical_fines;

    Ok(ImageFinesBiasReport {
        sensor_id: input.sensor_id.clone(),
        fines_under_count_fraction: Qty::new(fines_under_count_fraction),
        p50_coarsening_bias_mm,
        calibrated_to_sieve,
        evidence_class: if calibrated_to_sieve {
            EvidenceClass::ModelledCalibrated
        } else {
            EvidenceClass::ModelledUncalibrated
        },
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
