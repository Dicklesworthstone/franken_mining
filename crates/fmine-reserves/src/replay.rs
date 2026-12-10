//! Determinism: BitwisePortable
//!
//! Independent Qualified / Competent Person (QP/CP) replay harness from the [`SnapshotTriple`]
//! (`BD-224`, `PO-HALL-3`, `GATE-HALL-02`, `GATE-HALL-03`, plan §24.3, §24.9).
//!
//! ## What this module proves and refuses
//! - **`PO-HALL-3` replay:** given ONLY the frozen authority-ledger [`DeltaBatch`] stream, the
//!   raw evidence-cut / specification / projection-receipt payloads anchored in the statement's
//!   [`SnapshotTriple`], and the declared [`TableRenderSpec`] + [`ClassificationSupportPack`],
//!   [`replay_from_snapshot_triple`] reconstructs an isolated [`L0Ledger`] under [`reserves_law`],
//!   verifies every cryptographic anchor in `SnapshotTriple`, independently re-renders the
//!   [`RenderedTable`] (`PO-HALL-1`) and [`RenderedSupportPack`] (`G-HALL-1`), and checks
//!   bit-for-bit digest equality against the recorded certificate targets (`FMINE-REF-505` on any
//!   single-bit drift).
//! - **`GATE-HALL-03` human QP disposition:** [`QpIndexDisposition`] retains a pilot QP's signed
//!   disposition on whether the `BD-174` data-verification index is usable for a technical report,
//!   along with index version, index digest, and unresolved entries. Acceptance or refusal belongs
//!   strictly to a pilot human QP; [`ReviewerKind::SyntheticDryRun`] is **unconditionally refused**
//!   from satisfying `GATE-HALL-03` (`FMINE-REF-304`).

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::{Decoder, Encoder};
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_ledger::batch::DeltaBatch;
use fmine_ledger::l0::L0Ledger;

use crate::ledger::{current_cp_act, current_statement, reserves_law};
use crate::register::{
    CompetentPersonAct, DateYmd, MAX_ID_BYTES, MAX_ITEMS, MAX_TEXT_BYTES, SnapshotTriple, check_id,
    check_text, put_date, verify_statement_cp_coverage,
};
use crate::render::{RenderedTable, TableRenderSpec, render_statement_table};
use crate::support_pack::{ClassificationSupportPack, RenderedSupportPack, SupportPackLane};
use crate::{RESERVE_DISCLOSURE_CLAIM, ReservesError};

/// Inner frame tag for canonical [`QpReplayReport`] digest (`FMNE` `QPRP` v1).
pub const QP_REPLAY_REPORT_TAG: [u8; 4] = *b"QPRP";
/// Inner frame tag for canonical [`QpIndexDisposition`] bytes (`FMNE` `QPDP` v1).
pub const QP_DISPOSITION_TAG: [u8; 4] = *b"QPDP";
/// Canonical frame version for `QPRP` and `QPDP`.
pub const REPLAY_FRAME_VERSION: u16 = 1;
/// Maximum allowed epoch advance per replayed batch (defends offline auditor against epoch-DoS).
pub const MAX_REPLAY_EPOCH_STEP: u64 = 1024;

/// Complete self-contained inputs an independent QP supplies to [`replay_from_snapshot_triple`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QpReplayInput {
    pub cell_id: String,
    pub statement_id: String,
    /// Raw bytes of the frozen authority evidence cut (`blake3` must match `snapshot.evidence_cut`).
    pub evidence_cut_payload: Vec<u8>,
    /// Raw bytes of the declared estimation / modifying-factor spec (`blake3` must match `snapshot.spec_hash`).
    pub spec_payload: Vec<u8>,
    /// Ordered raw bytes of projection receipts (`blake3` must match `snapshot.projection_receipt_hashes`).
    pub projection_receipt_payloads: Vec<Vec<u8>>,
    /// Pure table renderer specification (`PO-HALL-1`).
    pub render_spec: TableRenderSpec,
    /// Classification support pack consulted by the QP (`BD-223`, `G-HALL-1`).
    pub support_pack: ClassificationSupportPack,
    pub support_pack_lane: SupportPackLane,
    /// Optional expected `L0Ledger` head hash after replaying all batches.
    pub expected_ledger_head: Option<Digest32>,
    /// Expected canonical `ESTM` statement content digest.
    pub expected_statement_digest: Digest32,
    /// Expected canonical `RDTB` rendered table digest (`PO-HALL-1`).
    pub expected_table_digest: Digest32,
    /// Expected canonical `CSPK` rendered support-pack digest (`BD-223`).
    pub expected_support_pack_digest: Digest32,
}

/// Verified bit-identical replay report emitted by [`replay_from_snapshot_triple`] (`PO-HALL-3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QpReplayReport {
    pub cell_id: String,
    pub statement_id: String,
    pub deposit_id: String,
    pub batches_replayed: u64,
    pub ledger_head_hash: Digest32,
    pub snapshot: SnapshotTriple,
    pub statement_digest: Digest32,
    pub rendered_table: RenderedTable,
    pub rendered_support_pack: RenderedSupportPack,
    /// Canonical `FMNE` `QPRP` v1 BLAKE3 digest committing to every replayed artifact.
    pub replay_digest: Digest32,
}

impl QpReplayReport {
    /// Hard-wired `false` (`INV-002`): replaying a statement verifies reproducibility, never claims disclosure.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        RESERVE_DISCLOSURE_CLAIM
    }
}

/// Independently replays `batches` from genesis in a fresh [`L0Ledger`] under [`reserves_law`],
/// verifies every digest in the target statement's [`SnapshotTriple`], re-renders the disclosure
/// table (`PO-HALL-1`) and classification support pack (`G-HALL-1`), and enforces exact bit-for-bit
/// parity (`PO-HALL-3`, `FMINE-REF-505` on any mismatch).
pub fn replay_from_snapshot_triple(
    batches: &[DeltaBatch],
    input: &QpReplayInput,
) -> Result<QpReplayReport, ReservesError> {
    check_id("replay.cell_id", &input.cell_id)?;
    check_id("replay.statement_id", &input.statement_id)?;
    if batches.is_empty() {
        return Err(ReservesError::invalid(
            "replay.batches",
            "at least one DeltaBatch is required for independent QP replay",
        ));
    }

    // 1. Rebuild an isolated L0Ledger strictly by replaying batches under reserves_law.
    let mut ledger = L0Ledger::new();
    let mut lease = ledger.create_cell(&input.cell_id, "qp-independent-replay")?;
    for batch in batches {
        if batch.cell_id != input.cell_id {
            return Err(ReservesError::BasisMismatch {
                detail: format!(
                    "batch cell_id '{}' does not match replay target cell '{}'",
                    batch.cell_id, input.cell_id
                ),
            });
        }
        if batch.epoch == 0 {
            return Err(ReservesError::corrupt(
                "PO-HALL-3: replayed batch has invalid epoch 0",
            ));
        }
        if batch.epoch.saturating_sub(lease.epoch) > MAX_REPLAY_EPOCH_STEP {
            return Err(ReservesError::corrupt(format!(
                "PO-HALL-3: batch epoch jump {} -> {} exceeds MAX_REPLAY_EPOCH_STEP ({MAX_REPLAY_EPOCH_STEP})",
                lease.epoch, batch.epoch
            )));
        }
        while lease.epoch < batch.epoch {
            lease = ledger.transfer_lease(&input.cell_id, "qp-independent-replay")?;
        }
        ledger.commit_with_conservation(&lease, batch.clone(), reserves_law)?;
    }

    let ledger_head_hash = ledger.head_hash(&input.cell_id)?;
    if let Some(expected_head) = input.expected_ledger_head
        && ledger_head_hash != expected_head
    {
        return Err(ReservesError::corrupt(format!(
            "PO-HALL-3: replayed ledger head {} != expected {}",
            ledger_head_hash.to_hex(),
            expected_head.to_hex()
        )));
    }

    // 2. Load replayed statement and verify exact ESTM content digest.
    let statement =
        current_statement(&ledger, &input.cell_id, &input.statement_id)?.ok_or_else(|| {
            ReservesError::corrupt(format!(
                "PO-HALL-3: statement '{}' not present in replayed ledger cell '{}'",
                input.statement_id, input.cell_id
            ))
        })?;
    let statement_digest = statement.content_digest()?;
    if statement_digest != input.expected_statement_digest {
        return Err(ReservesError::corrupt(format!(
            "PO-HALL-3: replayed statement '{}' digest {} != expected {}",
            statement.statement_id,
            statement_digest.to_hex(),
            input.expected_statement_digest.to_hex()
        )));
    }

    // 3. Verify every anchor of the SnapshotTriple against raw payloads.
    let actual_evidence_cut = blake3_hash(&input.evidence_cut_payload);
    if actual_evidence_cut != statement.snapshot.evidence_cut {
        return Err(ReservesError::corrupt(format!(
            "PO-HALL-3: snapshot.evidence_cut mismatch (actual {}, expected {})",
            actual_evidence_cut.to_hex(),
            statement.snapshot.evidence_cut.to_hex()
        )));
    }
    let actual_spec_hash = blake3_hash(&input.spec_payload);
    if actual_spec_hash != statement.snapshot.spec_hash {
        return Err(ReservesError::corrupt(format!(
            "PO-HALL-3: snapshot.spec_hash mismatch (actual {}, expected {})",
            actual_spec_hash.to_hex(),
            statement.snapshot.spec_hash.to_hex()
        )));
    }
    if input.projection_receipt_payloads.len() != statement.snapshot.projection_receipt_hashes.len()
    {
        return Err(ReservesError::corrupt(format!(
            "PO-HALL-3: snapshot projection receipt count {} != expected {}",
            input.projection_receipt_payloads.len(),
            statement.snapshot.projection_receipt_hashes.len()
        )));
    }
    for (idx, (payload, expected_hash)) in input
        .projection_receipt_payloads
        .iter()
        .zip(statement.snapshot.projection_receipt_hashes.iter())
        .enumerate()
    {
        let actual = blake3_hash(payload);
        if actual != *expected_hash {
            return Err(ReservesError::corrupt(format!(
                "PO-HALL-3: projection_receipt[{idx}] digest mismatch (actual {}, expected {})",
                actual.to_hex(),
                expected_hash.to_hex()
            )));
        }
    }

    // 4. Load every cited CompetentPersonAct from replayed ledger and verify G-HALL-3 coverage.
    let mut acts: BTreeMap<String, CompetentPersonAct> = BTreeMap::new();
    for act_id in &statement.cp_acts {
        let act = current_cp_act(&ledger, &input.cell_id, act_id)?.ok_or_else(|| {
            ReservesError::MissingCompetentPersonAct {
                detail: format!(
                    "PO-HALL-3: cited CompetentPersonAct '{act_id}' missing from replayed cell '{}'",
                    input.cell_id
                ),
            }
        })?;
        acts.insert(act_id.clone(), act);
    }
    verify_statement_cp_coverage(&statement, &acts)?;

    if input.support_pack.deposit_id != statement.deposit_id {
        return Err(ReservesError::BasisMismatch {
            detail: format!(
                "support pack deposit '{}' != replayed statement deposit '{}'",
                input.support_pack.deposit_id, statement.deposit_id
            ),
        });
    }
    let pack_referenced = acts.values().any(|act| {
        act.support_pack_ref == input.support_pack.pack_id
            || act
                .decisions
                .iter()
                .any(|d| d.support_pack_ref == input.support_pack.pack_id)
    });
    if !pack_referenced {
        return Err(ReservesError::BasisMismatch {
            detail: format!(
                "support pack '{}' is not referenced by any cited CompetentPersonAct on statement '{}'",
                input.support_pack.pack_id, statement.statement_id
            ),
        });
    }

    // 5. Re-render both disclosure table (PO-HALL-1) and support pack (G-HALL-1) and verify exact digests!
    let rendered_table = render_statement_table(&statement, &acts, &input.render_spec)?;
    if rendered_table.digest != input.expected_table_digest {
        return Err(ReservesError::corrupt(format!(
            "PO-HALL-3: replayed table digest {} != expected {}",
            rendered_table.digest.to_hex(),
            input.expected_table_digest.to_hex()
        )));
    }

    let rendered_support_pack = input.support_pack.render(input.support_pack_lane)?;
    if rendered_support_pack.digest != input.expected_support_pack_digest {
        return Err(ReservesError::corrupt(format!(
            "PO-HALL-3: replayed support-pack digest {} != expected {}",
            rendered_support_pack.digest.to_hex(),
            input.expected_support_pack_digest.to_hex()
        )));
    }

    let batches_replayed = batches.len() as u64;
    let mut enc = Encoder::new_frame(QP_REPLAY_REPORT_TAG, REPLAY_FRAME_VERSION);
    enc.put_str(&input.cell_id);
    enc.put_str(&statement.statement_id);
    enc.put_str(&statement.deposit_id);
    enc.put_u64(batches_replayed);
    enc.put_fixed(&ledger_head_hash.0);
    enc.put_fixed(&statement.snapshot.evidence_cut.0);
    enc.put_fixed(&statement.snapshot.spec_hash.0);
    enc.put_u32(statement.snapshot.projection_receipt_hashes.len() as u32);
    for h in &statement.snapshot.projection_receipt_hashes {
        enc.put_fixed(&h.0);
    }
    enc.put_fixed(&statement_digest.0);
    enc.put_u32(acts.len() as u32);
    for (act_id, act) in &acts {
        enc.put_str(act_id);
        enc.put_fixed(&act.content_digest()?.0);
    }
    enc.put_fixed(&rendered_table.digest.0);
    enc.put_fixed(&rendered_support_pack.digest.0);
    enc.put_u8(u8::from(RESERVE_DISCLOSURE_CLAIM));
    let replay_digest = blake3_hash(&enc.finish());

    Ok(QpReplayReport {
        cell_id: input.cell_id.clone(),
        statement_id: statement.statement_id,
        deposit_id: statement.deposit_id,
        batches_replayed,
        ledger_head_hash,
        snapshot: statement.snapshot,
        statement_digest,
        rendered_table,
        rendered_support_pack,
        replay_digest,
    })
}

/// Identity class of a reviewer inspecting the `BD-174` data-verification index (`GATE-HALL-03`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewerKind {
    /// Pilot human Qualified/Competent Person — the ONLY reviewer class admissible for `GATE-HALL-03`.
    PilotHumanQp {
        person_ref: String,
        rpo_membership: String,
    },
    /// Synthetic / automated test-harness dry run — NEVER admissible for `GATE-HALL-03` acceptance!
    SyntheticDryRun { harness_label: String },
}

/// Disposition rendered by a reviewer on the `BD-174` data-verification index (`GATE-HALL-03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QpDispositionVerdict {
    /// Index accepted by the pilot QP as usable for a technical report with no blocking items.
    UsableForTechnicalReport,
    /// Index accepted by the pilot QP subject to explicitly listed unresolved reservations.
    UsableWithConditions,
    /// Index refused by the pilot QP; acceptance/refusal belongs strictly to the QP.
    RefusedByQp,
}

impl QpDispositionVerdict {
    const fn tag(self) -> u8 {
        match self {
            Self::UsableForTechnicalReport => 1,
            Self::UsableWithConditions => 2,
            Self::RefusedByQp => 3,
        }
    }

    fn from_tag(tag: u8) -> Result<Self, ReservesError> {
        match tag {
            1 => Ok(Self::UsableForTechnicalReport),
            2 => Ok(Self::UsableWithConditions),
            3 => Ok(Self::RefusedByQp),
            other => Err(ReservesError::corrupt(format!(
                "unknown QpDispositionVerdict tag {other}"
            ))),
        }
    }
}

/// One unresolved item recorded alongside a [`QpIndexDisposition`] (`BD-224`, `GATE-HALL-03`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedIndexEntry {
    pub item_code: String,
    pub summary: String,
    /// True if this unresolved gap blocks unconditional technical-report usability.
    pub blocking: bool,
}

impl UnresolvedIndexEntry {
    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("unresolved.item_code", &self.item_code)?;
        check_text("unresolved.summary", &self.summary)
    }
}

/// Retained pilot QP disposition record on whether the `BD-174` data-verification index is usable
/// for a technical report (`BD-224`, `GATE-HALL-03`, plan §24).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QpIndexDisposition {
    pub disposition_id: String,
    pub deposit_id: String,
    pub index_version: String,
    pub index_digest: Digest32,
    pub reviewer: ReviewerKind,
    pub verdict: QpDispositionVerdict,
    pub unresolved_entries: Vec<UnresolvedIndexEntry>,
    pub disposition_date: DateYmd,
    pub signature_digest: Digest32,
    pub rationale: String,
}

impl QpIndexDisposition {
    /// Hard-wired `false` (`INV-002`): recording a QP disposition never creates a software disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        RESERVE_DISCLOSURE_CLAIM
    }

    pub fn validate(&self) -> Result<(), ReservesError> {
        check_id("disposition.disposition_id", &self.disposition_id)?;
        check_id("disposition.deposit_id", &self.deposit_id)?;
        check_id("disposition.index_version", &self.index_version)?;
        if self.index_digest.0 == [0u8; 32] {
            return Err(ReservesError::invalid(
                "disposition.index_digest",
                "index_digest cannot be all-zero",
            ));
        }
        match &self.reviewer {
            ReviewerKind::PilotHumanQp {
                person_ref,
                rpo_membership,
            } => {
                check_id("disposition.person_ref", person_ref)?;
                check_text("disposition.rpo_membership", rpo_membership)?;
                if self.signature_digest.0 == [0u8; 32] {
                    return Err(ReservesError::MissingCompetentPersonAct {
                        detail: format!(
                            "pilot QP disposition '{}' requires non-zero signature_digest",
                            self.disposition_id
                        ),
                    });
                }
            }
            ReviewerKind::SyntheticDryRun { harness_label } => {
                check_id("disposition.harness_label", harness_label)?;
            }
        }
        if self.unresolved_entries.len() > MAX_ITEMS {
            return Err(ReservesError::invalid(
                "disposition.unresolved_entries",
                "unresolved_entries exceeds MAX_ITEMS",
            ));
        }
        let mut seen_items = BTreeSet::new();
        for u in &self.unresolved_entries {
            u.validate()?;
            if !seen_items.insert(u.item_code.as_str()) {
                return Err(ReservesError::invalid(
                    "disposition.unresolved_entries",
                    format!("duplicate unresolved item_code '{}'", u.item_code),
                ));
            }
        }
        if self.verdict == QpDispositionVerdict::UsableForTechnicalReport
            && self.unresolved_entries.iter().any(|u| u.blocking)
        {
            return Err(ReservesError::invalid(
                "disposition.verdict",
                "UsableForTechnicalReport cannot coexist with blocking unresolved_entries; use UsableWithConditions or RefusedByQp",
            ));
        }
        if self.verdict == QpDispositionVerdict::UsableWithConditions
            && self.unresolved_entries.is_empty()
        {
            return Err(ReservesError::invalid(
                "disposition.verdict",
                "UsableWithConditions requires at least one explicit unresolved_entries condition",
            ));
        }
        self.disposition_date.validate()?;
        check_text("disposition.rationale", &self.rationale)
    }

    /// Evaluates whether this disposition satisfies `GATE-HALL-03` for `expected_index_digest`.
    ///
    /// - Refuses `FMINE-REF-505` if `self.index_digest != expected_index_digest`.
    /// - **Unconditionally refuses `ReviewerKind::SyntheticDryRun`** (`FMINE-REF-304`): a synthetic
    ///   reviewer can NEVER supply `GATE-HALL-03` acceptance evidence.
    /// - Returns `Ok(true)` for a signed `PilotHumanQp` acceptance (`UsableForTechnicalReport` or
    ///   `UsableWithConditions`), and `Ok(false)` for `RefusedByQp`.
    pub fn verify_gate_hall_03(
        &self,
        expected_index_digest: Digest32,
    ) -> Result<bool, ReservesError> {
        self.validate()?;
        if self.index_digest != expected_index_digest {
            return Err(ReservesError::corrupt(format!(
                "GATE-HALL-03: disposition index_digest {} != expected {}",
                self.index_digest.to_hex(),
                expected_index_digest.to_hex()
            )));
        }
        if matches!(self.reviewer, ReviewerKind::SyntheticDryRun { .. }) {
            return Err(ReservesError::MissingCompetentPersonAct {
                detail: "GATE-HALL-03 requires a pilot human QP disposition; a synthetic reviewer cannot supply this evidence"
                    .to_string(),
            });
        }
        Ok(matches!(
            self.verdict,
            QpDispositionVerdict::UsableForTechnicalReport
                | QpDispositionVerdict::UsableWithConditions
        ))
    }

    /// Canonical `FMNE` `QPDP` v1 bytes.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, ReservesError> {
        self.validate()?;
        let mut enc = Encoder::new_frame(QP_DISPOSITION_TAG, REPLAY_FRAME_VERSION);
        enc.put_str(&self.disposition_id);
        enc.put_str(&self.deposit_id);
        enc.put_str(&self.index_version);
        enc.put_fixed(&self.index_digest.0);
        match &self.reviewer {
            ReviewerKind::PilotHumanQp {
                person_ref,
                rpo_membership,
            } => {
                enc.put_u8(1);
                enc.put_str(person_ref);
                enc.put_str(rpo_membership);
            }
            ReviewerKind::SyntheticDryRun { harness_label } => {
                enc.put_u8(2);
                enc.put_str(harness_label);
            }
        }
        enc.put_u8(self.verdict.tag());
        enc.put_u32(self.unresolved_entries.len() as u32);
        for u in &self.unresolved_entries {
            enc.put_str(&u.item_code);
            enc.put_str(&u.summary);
            enc.put_u8(u8::from(u.blocking));
        }
        put_date(&mut enc, self.disposition_date);
        enc.put_fixed(&self.signature_digest.0);
        enc.put_str(&self.rationale);
        enc.put_u8(u8::from(RESERVE_DISCLOSURE_CLAIM));
        Ok(enc.finish())
    }

    /// Decodes canonical `FMNE` `QPDP` v1 bytes and verifies byte-for-byte canonicality.
    pub fn decode_canonical(bytes: &[u8]) -> Result<Self, ReservesError> {
        let mut dec = Decoder::open_frame(
            bytes,
            QP_DISPOSITION_TAG,
            REPLAY_FRAME_VERSION,
            REPLAY_FRAME_VERSION,
        )
        .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let disposition_id = dec
            .get_str(MAX_ID_BYTES)
            .map(str::to_string)
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let deposit_id = dec
            .get_str(MAX_ID_BYTES)
            .map(str::to_string)
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let index_version = dec
            .get_str(MAX_ID_BYTES)
            .map(str::to_string)
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let index_digest = Digest32(
            dec.get_fixed::<32>()
                .map_err(|e| ReservesError::corrupt(e.to_string()))?,
        );
        let reviewer = match dec
            .get_u8()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?
        {
            1 => ReviewerKind::PilotHumanQp {
                person_ref: dec
                    .get_str(MAX_ID_BYTES)
                    .map(str::to_string)
                    .map_err(|e| ReservesError::corrupt(e.to_string()))?,
                rpo_membership: dec
                    .get_str(MAX_TEXT_BYTES)
                    .map(str::to_string)
                    .map_err(|e| ReservesError::corrupt(e.to_string()))?,
            },
            2 => ReviewerKind::SyntheticDryRun {
                harness_label: dec
                    .get_str(MAX_ID_BYTES)
                    .map(str::to_string)
                    .map_err(|e| ReservesError::corrupt(e.to_string()))?,
            },
            other => {
                return Err(ReservesError::corrupt(format!(
                    "unknown ReviewerKind tag {other}"
                )));
            }
        };
        let verdict = QpDispositionVerdict::from_tag(
            dec.get_u8()
                .map_err(|e| ReservesError::corrupt(e.to_string()))?,
        )?;
        let nu = dec
            .get_u32()
            .map_err(|e| ReservesError::corrupt(e.to_string()))? as usize;
        if nu > MAX_ITEMS {
            return Err(ReservesError::corrupt("unresolved_entries overflow"));
        }
        if nu.saturating_mul(9) > dec.remaining() {
            return Err(ReservesError::corrupt(
                "unresolved_entries count exceeds remaining frame bytes",
            ));
        }
        let mut unresolved_entries = Vec::with_capacity(nu);
        for _ in 0..nu {
            let item_code = dec
                .get_str(MAX_ID_BYTES)
                .map(str::to_string)
                .map_err(|e| ReservesError::corrupt(e.to_string()))?;
            let summary = dec
                .get_str(MAX_TEXT_BYTES)
                .map(str::to_string)
                .map_err(|e| ReservesError::corrupt(e.to_string()))?;
            let blocking = match dec
                .get_u8()
                .map_err(|e| ReservesError::corrupt(e.to_string()))?
            {
                0 => false,
                1 => true,
                other => return Err(ReservesError::corrupt(format!("invalid bool tag {other}"))),
            };
            unresolved_entries.push(UnresolvedIndexEntry {
                item_code,
                summary,
                blocking,
            });
        }
        let year = dec
            .get_u16()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let month = dec
            .get_u8()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let day = dec
            .get_u8()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let disposition_date = DateYmd::new(year, month, day)?;
        let signature_digest = Digest32(
            dec.get_fixed::<32>()
                .map_err(|e| ReservesError::corrupt(e.to_string()))?,
        );
        let rationale = dec
            .get_str(MAX_TEXT_BYTES)
            .map(str::to_string)
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        let claim_flag = dec
            .get_u8()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;
        if claim_flag != 0 {
            return Err(ReservesError::corrupt(
                "INV-002 violation: reserve_disclosure_claim byte must be 0",
            ));
        }
        dec.finish()
            .map_err(|e| ReservesError::corrupt(e.to_string()))?;

        let disp = Self {
            disposition_id,
            deposit_id,
            index_version,
            index_digest,
            reviewer,
            verdict,
            unresolved_entries,
            disposition_date,
            signature_digest,
            rationale,
        };
        if disp.canonical_bytes()? != bytes {
            return Err(ReservesError::corrupt("QPDP bytes are not canonical"));
        }
        Ok(disp)
    }

    pub fn content_digest(&self) -> Result<Digest32, ReservesError> {
        Ok(blake3_hash(&self.canonical_bytes()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_qpdp_decode_canonical_refuses_hostile_oom_unresolved_count() {
        let mut enc = Encoder::new_frame(QP_DISPOSITION_TAG, REPLAY_FRAME_VERSION);
        enc.put_str("DISP-001");
        enc.put_str("DEP-SYN");
        enc.put_str("v1");
        enc.put_fixed(&[0x11; 32]);
        enc.put_u8(2); // SyntheticHarness
        enc.put_str("harness-syn");
        enc.put_u8(1); // Approved / first verdict tag
        enc.put_u32(MAX_ITEMS as u32); // hostile count in tiny frame
        let err = QpIndexDisposition::decode_canonical(&enc.finish()).unwrap_err();
        assert!(
            err.to_string().contains("exceeds remaining frame bytes"),
            "{err}"
        );
    }
}
