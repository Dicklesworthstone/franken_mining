//! Determinism: BitwisePortable
//! Non-monotone underground paste/CRF backfill strength curves (`E233–E234`), `G-HEAD-7`
//! `FMINE-REF-504` secondary-stope blast refusal, `DilutionMatrix` (`E235`), and `G-HEAD-5`
//! `FMINE-REF-401` reactive-ground charge refusal (`BD-307`, `BD-320`, plan §16.3).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Length, Qty};

use crate::{Celsius, Days, Fraction, Megapascals, Percent};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// One attested cylinder-test checkpoint `(age_days, ucs_mpa)` on a `FillStrength(t)` curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FillAgeStrengthPoint {
    pub age_days: Qty<Days>,
    pub ucs_mpa: Qty<Megapascals>,
}

/// Non-monotone backfill strength curve capturing early-age cure AND late-age sulphate/pyrrhotite
/// strength degradation (e.g. Loulo 3.5% binder: `2.65 MPa @ 56 d -> 1.10 MPa @ 112 d`, `E233`).
#[derive(Debug, Clone, PartialEq)]
pub struct FillStrengthCurve {
    pub mix_id: String,
    pub binder_percent: Qty<Percent>,
    pub checkpoints: Vec<FillAgeStrengthPoint>,
}

/// QA status of cylinder compression tests and binder-dosage batch records (`G-HEAD-7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackfillQaState {
    Validated,
    Missing,
    Conflicted,
}

/// Request to check whether a secondary/tertiary stope exposing filled primary stopes may receive
/// a ring-charge or extraction plan (`G-HEAD-7`, `FMINE-REF-504`).
#[derive(Debug, Clone, PartialEq)]
pub struct SecondaryStopeBlastInput {
    pub stope_id: String,
    pub adjacent_primary_stope_id: String,
    pub fill_curve: FillStrengthCurve,
    pub qa_state: BackfillQaState,
    /// Fill cure age `t` in days at planned ring firing.
    pub blast_age_days: Qty<Days>,
    /// Exposed fill wall height (m, > 0), span (m, > 0), and number of exposed faces (`1..=4`).
    pub exposed_wall_height_m: Qty<Length>,
    pub exposed_span_m: Qty<Length>,
    pub exposed_face_count: u8,
    /// Site-engineered design uniaxial compressive strength `UCS_design(height, span, exposures)` (MPa).
    pub ucs_design_mpa: Qty<Megapascals>,
}

/// Cleared secondary-stope backfill check (emitted ONLY when `FillStrength(t) >= UCS_design` AND
/// QA is validated; `execution_authorized` remains `false` per `INV-002`/`INV-011`).
#[derive(Debug, Clone, PartialEq)]
pub struct SecondaryStopeClearanceReport {
    pub stope_id: String,
    pub adjacent_primary_stope_id: String,
    pub evaluated_strength_mpa: Qty<Megapascals>,
    pub ucs_design_mpa: Qty<Megapascals>,
    pub strength_margin_mpa: Qty<Megapascals>,
    pub late_age_degradation_detected: bool,
    pub execution_authorized: bool,
    pub geotechnical_signoff: bool,
    pub digest_hex: String,
}

fn eval_fill_curve(curve: &FillStrengthCurve, age_days: f64) -> Result<(f64, bool), Refusal> {
    if curve.mix_id.trim().is_empty() {
        return Err(domain_err("backfill: mix_id must be non-empty"));
    }
    if !curve.binder_percent.value().is_finite() || curve.binder_percent.value() <= 0.0 {
        return Err(domain_err(
            "backfill: binder_percent must be finite and > 0",
        ));
    }
    if curve.checkpoints.len() < 2 {
        return Err(domain_err(
            "backfill: FillStrength(t) requires at least 2 age checkpoints",
        ));
    }
    if !age_days.is_finite() || age_days < 0.0 {
        return Err(domain_err(
            "backfill: blast_age_days must be finite and >= 0",
        ));
    }
    let mut prev_t = f64::NEG_INFINITY;
    let mut peak_ucs = 0.0_f64;
    let mut degraded = false;
    for pt in &curve.checkpoints {
        let pt_age = pt.age_days.value();
        let pt_ucs = pt.ucs_mpa.value();
        if !pt_age.is_finite()
            || pt_age < 0.0
            || pt_age <= prev_t
            || !pt_ucs.is_finite()
            || pt_ucs < 0.0
        {
            return Err(domain_err(
                "backfill: checkpoints require strictly increasing finite ages and non-negative ucs_mpa",
            ));
        }
        if pt_ucs + 1e-9 < peak_ucs {
            degraded = true;
        } else {
            peak_ucs = pt_ucs;
        }
        prev_t = pt_age;
    }

    let first = curve.checkpoints[0];
    let last = curve.checkpoints[curve.checkpoints.len() - 1];
    if age_days < first.age_days.value() || age_days > last.age_days.value() {
        return Err(Refusal::new(
            RefusalCode::UncuredBackfill504,
            format!(
                "G-HEAD-7: blast age {age_days:.1} d lies outside attested FillStrength(t) test \
                 horizon [{:.1}, {:.1}] d for mix '{}'",
                first.age_days.value(),
                last.age_days.value(),
                curve.mix_id
            ),
        ));
    }
    for win in curve.checkpoints.windows(2) {
        let a_age = win[0].age_days.value();
        let b_age = win[1].age_days.value();
        let a_ucs = win[0].ucs_mpa.value();
        let b_ucs = win[1].ucs_mpa.value();
        if age_days >= a_age && age_days <= b_age {
            let frac = (age_days - a_age) / (b_age - a_age);
            let ucs = a_ucs + frac * (b_ucs - a_ucs);
            return Ok((ucs, degraded));
        }
    }
    Ok((last.ucs_mpa.value(), degraded))
}

/// Enforce `G-HEAD-7` (`FMINE-REF-504: AdjacentFillUncured`, plan §16.3, `E233–E234`).
pub fn evaluate_secondary_stope_blast_clearance(
    input: &SecondaryStopeBlastInput,
) -> Result<SecondaryStopeClearanceReport, Refusal> {
    if input.stope_id.trim().is_empty() || input.adjacent_primary_stope_id.trim().is_empty() {
        return Err(domain_err("backfill: stope IDs must be non-empty"));
    }
    let exposed_wall_height_m = input.exposed_wall_height_m.value();
    let exposed_span_m = input.exposed_span_m.value();
    let ucs_design_mpa = input.ucs_design_mpa.value();
    let blast_age_days = input.blast_age_days.value();
    if !exposed_wall_height_m.is_finite()
        || exposed_wall_height_m <= 0.0
        || !exposed_span_m.is_finite()
        || exposed_span_m <= 0.0
        || !ucs_design_mpa.is_finite()
        || ucs_design_mpa <= 0.0
        || input.exposed_face_count == 0
        || input.exposed_face_count > 4
    {
        return Err(domain_err(
            "backfill: invalid stope exposure geometry or ucs_design_mpa",
        ));
    }

    if input.qa_state != BackfillQaState::Validated {
        return Err(Refusal::new(
            RefusalCode::UncuredBackfill504,
            format!(
                "G-HEAD-7: secondary stope '{}' adjacent to '{}' has {:?} cylinder/binder QA; \
                 no ring-charge or extraction plan emitted",
                input.stope_id, input.adjacent_primary_stope_id, input.qa_state
            ),
        ));
    }

    let (evaluated_strength_mpa, late_age_degradation_detected) =
        eval_fill_curve(&input.fill_curve, blast_age_days)?;
    if evaluated_strength_mpa < ucs_design_mpa {
        return Err(Refusal::new(
            RefusalCode::UncuredBackfill504,
            format!(
                "G-HEAD-7: stope '{}' adjacent fill '{}' evaluated FillStrength({:.1} d) = {:.3} MPa \
                 < UCS_design {:.3} MPa (late_age_degradation={late_age_degradation_detected}); \
                 no secondary stope blast plan emitted",
                input.stope_id,
                input.adjacent_primary_stope_id,
                blast_age_days,
                evaluated_strength_mpa,
                ucs_design_mpa
            ),
        ));
    }

    let strength_margin_mpa = evaluated_strength_mpa - ucs_design_mpa;
    let mut enc = Encoder::new_frame(*b"BFIL", 1);
    enc.put_str(&input.stope_id);
    enc.put_str(&input.adjacent_primary_stope_id);
    enc.put_u64(evaluated_strength_mpa.to_bits());
    enc.put_u64(ucs_design_mpa.to_bits());
    enc.put_u8(u8::from(late_age_degradation_detected));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(SecondaryStopeClearanceReport {
        stope_id: input.stope_id.clone(),
        adjacent_primary_stope_id: input.adjacent_primary_stope_id.clone(),
        evaluated_strength_mpa: Qty::new(evaluated_strength_mpa),
        ucs_design_mpa: input.ucs_design_mpa,
        strength_margin_mpa: Qty::new(strength_margin_mpa),
        late_age_degradation_detected,
        execution_authorized: false,
        geotechnical_signoff: false,
        digest_hex,
    })
}

/// Stope mining method class for `DilutionMatrix` (`BD-307`, `E235`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StopeType {
    LongholeOpenStope,
    TransversePrimarySecondary,
    LongitudinalRetreat,
}

/// Stope extraction sequence stage (`BD-307`, `E235`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SequenceStage {
    Primary,
    Secondary,
    Tertiary,
}

/// Wall rock or backfill material exposed by the stope (`E235`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExposedWallType {
    InSituHostRock,
    PasteBackfill,
    CementedRockFill,
}

/// One registered row of `DilutionMatrix(stope_type × sequence × wall × n_exposures)` (`E235`).
#[derive(Debug, Clone, PartialEq)]
pub struct DilutionMatrixEntry {
    pub stope_type: StopeType,
    pub sequence: SequenceStage,
    pub wall: ExposedWallType,
    pub n_exposures: u8,
    pub planned_dilution_fraction: Qty<Fraction>,
    pub citation: String,
}

/// Request to look up planned stope dilution from a site's registered `DilutionMatrix`.
#[derive(Debug, Clone, PartialEq)]
pub struct DilutionLookupRequest {
    pub stope_type: StopeType,
    pub sequence: SequenceStage,
    pub wall: ExposedWallType,
    pub n_exposures: u8,
    pub matrix: Vec<DilutionMatrixEntry>,
}

/// Matched planned dilution entry (`BD-307`, `E235`).
#[derive(Debug, Clone, PartialEq)]
pub struct DilutionLookupReport {
    pub planned_dilution_fraction: Qty<Fraction>,
    pub citation: String,
}

/// Look up exact typed dilution in `DilutionMatrix` (refuses unmapped cells with `FMINE-REF-201`).
pub fn lookup_planned_dilution(
    request: &DilutionLookupRequest,
) -> Result<DilutionLookupReport, Refusal> {
    for row in &request.matrix {
        let dil = row.planned_dilution_fraction.value();
        if !dil.is_finite() || !(0.0..=1.0).contains(&dil) {
            return Err(domain_err(
                "DilutionMatrix: planned_dilution_fraction must lie in [0, 1]",
            ));
        }
        if row.stope_type == request.stope_type
            && row.sequence == request.sequence
            && row.wall == request.wall
            && row.n_exposures == request.n_exposures
        {
            return Ok(DilutionLookupReport {
                planned_dilution_fraction: row.planned_dilution_fraction,
                citation: row.citation.clone(),
            });
        }
    }
    Err(Refusal::new(
        RefusalCode::NoClaimInDomain201,
        format!(
            "DilutionMatrix has no registered row for ({:?}, {:?}, {:?}, n_exposures={})",
            request.stope_type, request.sequence, request.wall, request.n_exposures
        ),
    ))
}

/// Pyritic reactive-ground classification for `G-HEAD-5` (`FMINE-REF-401`, plan §16.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroundReactivityClass {
    NonReactiveTested,
    ReactiveRequiresInhibitedProduct,
    Unknown,
}

/// Input for checking whether an ANFO/emulsion charge plan is permitted (`G-HEAD-5`, `FMINE-REF-401`).
#[derive(Debug, Clone, PartialEq)]
pub struct ReactiveGroundInput {
    pub pattern_id: String,
    pub domain_id: String,
    pub reactivity_class: GroundReactivityClass,
    pub uses_inhibited_explosive: bool,
    pub measured_ground_temp_c: Option<Qty<Celsius>>,
    pub max_permitted_temp_c: Qty<Celsius>,
}

/// Cleared reactive-ground screening receipt (`execution_authorized = false` per `INV-002`).
#[derive(Debug, Clone, PartialEq)]
pub struct ReactiveGroundClearanceReport {
    pub pattern_id: String,
    pub domain_id: String,
    pub execution_authorized: bool,
    pub digest_hex: String,
}

/// Enforce `G-HEAD-5` (`FMINE-REF-401: UnknownReactiveGround401`, plan §16.3).
pub fn evaluate_reactive_ground_charge_clearance(
    input: &ReactiveGroundInput,
) -> Result<ReactiveGroundClearanceReport, Refusal> {
    if input.pattern_id.trim().is_empty() || input.domain_id.trim().is_empty() {
        return Err(domain_err(
            "reactive ground: pattern_id and domain_id required",
        ));
    }
    let max_permitted_temp_c = input.max_permitted_temp_c.value();
    if !max_permitted_temp_c.is_finite() {
        return Err(domain_err(
            "reactive ground: max_permitted_temp_c must be finite",
        ));
    }
    match input.reactivity_class {
        GroundReactivityClass::Unknown => {
            return Err(Refusal::new(
                RefusalCode::UnknownReactiveGround401,
                format!(
                    "G-HEAD-5: pattern '{}' in domain '{}' has Unknown reactivity class; \
                     no ANFO/emulsion charge plan produced",
                    input.pattern_id, input.domain_id
                ),
            ));
        }
        GroundReactivityClass::ReactiveRequiresInhibitedProduct
            if !input.uses_inhibited_explosive =>
        {
            return Err(Refusal::new(
                RefusalCode::UnknownReactiveGround401,
                format!(
                    "G-HEAD-5: pattern '{}' in reactive domain '{}' requires an approved \
                     inhibited explosive product",
                    input.pattern_id, input.domain_id
                ),
            ));
        }
        _ => {}
    }
    let Some(temp_q) = input.measured_ground_temp_c else {
        return Err(Refusal::new(
            RefusalCode::UnknownReactiveGround401,
            format!(
                "G-HEAD-5: pattern '{}' missing measured ground temperature; no ANFO plan produced",
                input.pattern_id
            ),
        ));
    };
    let temp = temp_q.value();
    if !temp.is_finite() {
        return Err(domain_err(
            "reactive ground: measured_ground_temp_c must be finite",
        ));
    }
    if temp > max_permitted_temp_c {
        return Err(Refusal::new(
            RefusalCode::UnknownReactiveGround401,
            format!(
                "G-HEAD-5: pattern '{}' ground temperature {:.1} C exceeds policy ceiling {:.1} C; \
                 no ANFO/emulsion charge plan produced",
                input.pattern_id, temp, max_permitted_temp_c
            ),
        ));
    }

    let mut enc = Encoder::new_frame(*b"RGRD", 1);
    enc.put_str(&input.pattern_id);
    enc.put_str(&input.domain_id);
    enc.put_u64(temp.to_bits());
    Ok(ReactiveGroundClearanceReport {
        pattern_id: input.pattern_id.clone(),
        domain_id: input.domain_id.clone(),
        execution_authorized: false,
        digest_hex: blake3_hash(&enc.finish()).to_hex(),
    })
}
