//! Determinism: BitwisePortable
//! Orchestrated Layer-E estimation run (`execute_estimation_run`) combining `fmine-belief` cuts
//! (`INV-016`), `BeliefSpec`, `TonnageGradeCertificate`, optional `ClassificationSupportPack`, and
//! optional `GATE-STRATA-G3` calibration gate into a self-verifying `EstimationCertificate`.

use fmine_belief::projection::{
    ClassificationSupportInput, TonnageGradeInput, build_classification_support_pack,
    build_tonnage_grade_certificate,
};
use fmine_belief::spec::{
    AssayCutCandidate, BeliefSpecInput, check_as_of_decision_assays, hash_belief_spec,
};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};

use crate::calibration::{GateStrataG3Report, is_verified_passing_g3};
use crate::certificate::{EstimationCertificate, SnapshotTriple};

/// Complete inputs to an orchestrated Layer-E estimation run.
#[derive(Debug, Clone, PartialEq)]
pub struct EstimationRunInput {
    pub run_id: String,
    pub snapshot: SnapshotTriple,
    pub belief_spec: BeliefSpecInput,
    pub assay_candidates: Vec<AssayCutCandidate>,
    pub tonnage_grade_input: TonnageGradeInput,
    pub classification_input: Option<ClassificationSupportInput>,
    /// Optional `GATE-STRATA-G3` calibration record; if absent or failed, output stays `ModelledUncalibrated`.
    pub calibration_gate: Option<GateStrataG3Report>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EstimationRunReport {
    pub certificate: EstimationCertificate,
    pub belief_spec_digest_hex: String,
    pub calibrated_by_g3: bool,
}

/// Execute a deterministic Layer-E estimation run and emit a canonical [`EstimationCertificate`].
pub fn execute_estimation_run(input: &EstimationRunInput) -> Result<EstimationRunReport, Refusal> {
    if input.run_id.trim().is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "fmine-estimate::runner: run_id must be non-empty",
        ));
    }
    input.snapshot.validate()?;

    // 1. Hash BeliefSpec (also enforces G-STRATA-10 censored handling).
    let spec_digest = hash_belief_spec(&input.belief_spec)?;

    // 2. Enforce the physical, per-cell commit and availability cut before projection (INV-012/016).
    let admitted_assay_count =
        check_as_of_decision_assays(&input.belief_spec.cut, &input.assay_candidates)?;

    // 3. Determine calibration status strictly from a verified GATE-STRATA-G3 report
    // (INV-006: never self-assert or accept forged G3 structs!).
    let calibrated_by_g3 = input
        .calibration_gate
        .as_ref()
        .is_some_and(is_verified_passing_g3);

    // Override `tonnage_grade_input.calibrated` strictly with `calibrated_by_g3` so callers
    // cannot launder an uncalibrated ensemble as calibrated!
    let mut tg_in = input.tonnage_grade_input.clone();
    tg_in.calibrated = calibrated_by_g3;
    let tonnage_grade = build_tonnage_grade_certificate(&tg_in)?;

    // 4. Optional ClassificationSupportPack (G-STRATA-7 extrapolation tagging; never assigns class!).
    let classification_support = match &input.classification_input {
        Some(ci) => Some(build_classification_support_pack(ci)?),
        None => None,
    };

    let evidence_class = if calibrated_by_g3 {
        EvidenceClass::ModelledCalibrated
    } else {
        EvidenceClass::ModelledUncalibrated
    };
    let certificate_digest_hex = EstimationCertificate::compute_digest(
        &input.run_id,
        &input.snapshot,
        spec_digest.spec_hash,
        admitted_assay_count,
        &tonnage_grade.digest_hex,
        calibrated_by_g3,
    );

    Ok(EstimationRunReport {
        certificate: EstimationCertificate {
            run_id: input.run_id.clone(),
            snapshot: input.snapshot.clone(),
            belief_spec_hash: spec_digest.spec_hash,
            admitted_assay_count,
            evidence_class,
            tonnage_grade,
            classification_support,
            certificate_digest_hex,
            reserve_disclosure_claim: false,
            execution_authorized: false,
            regulatory_compliance_claim: false,
        },
        belief_spec_digest_hex: spec_digest.digest_hex,
        calibrated_by_g3,
    })
}
