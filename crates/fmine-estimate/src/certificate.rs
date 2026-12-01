//! Determinism: BitwisePortable
//! `SnapshotTriple`, `EstimationCertificate`, and `GATE-STRATA-G5` (`GATE-HALL-02`) independent
//! QP replay verification (`BD-269`, plan §13.2, §13.11, `PO-HALL-3`).

use fmine_belief::projection::{ClassificationSupportPack, TonnageGradeCertificate};
use fmine_belief::spec::SpecHash;
use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Immutable replay triple `{data_cut_digest_hex, code_rev, seed_root}` (plan §13.2, `PO-HALL-3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotTriple {
    pub data_cut_digest_hex: String,
    pub code_rev: String,
    pub seed_root: u64,
}

impl SnapshotTriple {
    pub(crate) fn validate(&self) -> Result<(), Refusal> {
        if self.data_cut_digest_hex.trim().is_empty() || self.code_rev.trim().is_empty() {
            return Err(domain_err(
                "fmine-estimate::certificate: SnapshotTriple data_cut_digest_hex and code_rev must be non-empty",
            ));
        }
        Ok(())
    }
}

/// Canonical self-verifying estimation-run certificate (`FMNE` + `ECER`, `INV-002`).
#[derive(Debug, Clone, PartialEq)]
pub struct EstimationCertificate {
    pub run_id: String,
    pub snapshot: SnapshotTriple,
    pub belief_spec_hash: SpecHash,
    pub admitted_assay_count: usize,
    pub evidence_class: EvidenceClass,
    pub tonnage_grade: TonnageGradeCertificate,
    pub classification_support: Option<ClassificationSupportPack>,
    pub certificate_digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

impl EstimationCertificate {
    /// Compute canonical deterministic BLAKE3 digest over the certificate's normative fields.
    #[must_use]
    pub fn compute_digest(
        run_id: &str,
        snapshot: &SnapshotTriple,
        belief_spec_hash: SpecHash,
        admitted_assay_count: usize,
        tonnage_grade_digest_hex: &str,
        calibrated: bool,
    ) -> String {
        let mut enc = Encoder::new_frame(*b"ECER", 1);
        enc.put_str(run_id);
        enc.put_str(&snapshot.data_cut_digest_hex);
        enc.put_str(&snapshot.code_rev);
        enc.put_u64(snapshot.seed_root);
        enc.put_bytes(&belief_spec_hash.0);
        enc.put_u64(admitted_assay_count as u64);
        enc.put_str(tonnage_grade_digest_hex);
        enc.put_u8(u8::from(calibrated));
        // INV-002 flags permanently encoded as zero bytes.
        enc.put_u8(0);
        enc.put_u8(0);
        enc.put_u8(0);
        blake3_hash(&enc.finish()).to_hex()
    }
}

/// Request to verify an independent QP replay against an original [`EstimationCertificate`].
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayVerificationInput {
    pub original: EstimationCertificate,
    pub replayed: EstimationCertificate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QpReplayVerificationReport {
    pub run_id: String,
    pub snapshot_matches: bool,
    pub digest_matches: bool,
    pub certificate_digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Verify `GATE-STRATA-G5` / `PO-HALL-3`: independent QP replay from the snapshot triple must
/// reproduce the exact certificate digest bit-identically, else refuse with `FMINE-REF-502`.
pub fn verify_qp_replay(
    input: &ReplayVerificationInput,
) -> Result<QpReplayVerificationReport, Refusal> {
    if input.original.snapshot != input.replayed.snapshot {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            "GATE-STRATA-G5: replayed SnapshotTriple differs from original certificate snapshot",
        ));
    }
    let expected_orig = EstimationCertificate::compute_digest(
        &input.original.run_id,
        &input.original.snapshot,
        input.original.belief_spec_hash,
        input.original.admitted_assay_count,
        &input.original.tonnage_grade.digest_hex,
        input.original.evidence_class == EvidenceClass::ModelledCalibrated,
    );
    let expected_replayed = EstimationCertificate::compute_digest(
        &input.replayed.run_id,
        &input.replayed.snapshot,
        input.replayed.belief_spec_hash,
        input.replayed.admitted_assay_count,
        &input.replayed.tonnage_grade.digest_hex,
        input.replayed.evidence_class == EvidenceClass::ModelledCalibrated,
    );
    if input.original.certificate_digest_hex != expected_orig
        || input.replayed.certificate_digest_hex != expected_replayed
        || expected_orig != expected_replayed
    {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            format!(
                "GATE-STRATA-G5: QP replay digest mismatch (original={}, replayed={}, recomputed_orig={expected_orig}, recomputed_replayed={expected_replayed})",
                input.original.certificate_digest_hex, input.replayed.certificate_digest_hex
            ),
        ));
    }
    if input.original.reserve_disclosure_claim
        || input.replayed.reserve_disclosure_claim
        || input.original.execution_authorized
        || input.replayed.execution_authorized
        || input.original.regulatory_compliance_claim
        || input.replayed.regulatory_compliance_claim
    {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            "INV-002: EstimationCertificate cannot assert reserve/execution/compliance claim flags",
        ));
    }

    Ok(QpReplayVerificationReport {
        run_id: input.original.run_id.clone(),
        snapshot_matches: true,
        digest_matches: true,
        certificate_digest_hex: expected_orig,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
