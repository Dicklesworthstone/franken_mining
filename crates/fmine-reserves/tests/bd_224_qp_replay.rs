//! `BD-224` (`PO-HALL-3`, `GATE-HALL-02`, `GATE-HALL-03`, `INV-002`):
//! Independent QP replay harness from the [`SnapshotTriple`] alone (bit-identical replay across
//! multi-epoch authority ledger batches + single-bit tamper refusals) and pilot QP disposition
//! verification for the `BD-174` data-verification index (refusing synthetic reviewers!).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use fmine_claim::Confidentiality;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_ledger::l0::L0Ledger;
use fmine_reserves::ledger::{ReservesChange, ReservesRecord, commit};
use fmine_reserves::register::{
    ClassificationDecision, ClassificationLabel, CompetentPersonAct, CutoffSpec, DateYmd,
    DryTonnes, EstimateStatement, ExactQuantity, ExactRatio, Item22Treatment, MetalStage,
    MetalUnit, PointOfReference, ProcessInventoryInclusion, ProcessRoute, QpRelationship,
    ReserveClass, ResourceInclusion, SnapshotTriple, SourceKind, StatementKind, StatementRow,
};
use fmine_reserves::render::{
    DisclosureCode, OwnershipBasis, RenderLane, TableRenderSpec, TableRoundingRule,
    render_statement_table,
};
use fmine_reserves::replay::{
    QpDispositionVerdict, QpIndexDisposition, QpReplayInput, ReviewerKind, UnresolvedIndexEntry,
    replay_from_snapshot_triple,
};
use fmine_reserves::support_pack::{
    ClassificationSupportPack, DomainSupportMetrics, HeuristicPolicyTriple,
    SimulationHeuristicCheck, SupportPackLane, VariogramParticleProb,
};

fn d32(seed: &[u8]) -> Digest32 {
    blake3_hash(seed)
}

fn r(n: i128, d: i128) -> ExactRatio {
    ExactRatio::new(n, d).expect("ratio")
}

fn ymd(y: u16, m: u8, d: u8) -> DateYmd {
    DateYmd::new(y, m, d).expect("date")
}

fn build_replay_fixture() -> (L0Ledger, QpReplayInput, Digest32) {
    let evidence_cut_payload = b"frozen-drill-and-geology-evidence-cut-v1".to_vec();
    let spec_payload = b"declared-ok-variogram-and-cutoff-spec-v1".to_vec();
    let receipt_0 = b"strata-projection-receipt-block-model-v1".to_vec();
    let receipt_1 = b"crucible-recovery-card-receipt-v1".to_vec();

    let snapshot = SnapshotTriple {
        evidence_cut: blake3_hash(&evidence_cut_payload),
        spec_hash: blake3_hash(&spec_payload),
        projection_receipt_hashes: vec![blake3_hash(&receipt_0), blake3_hash(&receipt_1)],
    };

    let cp_act = CompetentPersonAct {
        act_id: "CPA-QP-REPLAY-2026".to_string(),
        person_ref: "QP-IND-8812".to_string(),
        rpo_membership: "FAusIMM(CP) #8812".to_string(),
        relevant_experience_doc: "DOC-EXP-8812".to_string(),
        scope_deposit_id: "syn_carlin_replay".to_string(),
        decisions: vec![ClassificationDecision {
            domain: "DOM-MAIN".to_string(),
            assigned_class: ClassificationLabel::Reserve(ReserveClass::Proved),
            rationale: "Reconciled pit domain with 25m infill and completed QA/QC index"
                .to_string(),
            support_pack_ref: "SPK-REPLAY-2026".to_string(),
        }],
        support_pack_ref: "SPK-REPLAY-2026".to_string(),
        signature_digest: d32(b"sig:qp-ind-8812"),
        date: ymd(2026, 2, 15),
    };

    let mut stmt = EstimateStatement {
        statement_id: "STMT-REPLAY-2026".to_string(),
        deposit_id: "syn_carlin_replay".to_string(),
        effective_date: ymd(2025, 12, 31),
        kind: StatementKind::Reserve,
        snapshot,
        process_inventory: ProcessInventoryInclusion::Excluded,
        price_deck_ref: "DECK-AU-1500".to_string(),
        cutoffs: vec![CutoffSpec {
            domain: "DOM-MAIN".to_string(),
            metal: "Au".to_string(),
            value: r(108, 100),
            unit: "g/t".to_string(),
            basis_note: "Roaster in-pit breakeven cut-off (E184)".to_string(),
        }],
        ownership_share: r(615, 1000),
        resource_inclusion: ResourceInclusion::Exclusive,
        qp_relationship: QpRelationship::Independent,
        item22: Item22Treatment::Included,
        rows: vec![StatementRow {
            row_id: "ROW-MAIN-PROVED".to_string(),
            domain: "DOM-MAIN".to_string(),
            source: SourceKind::InSituOpenPit,
            route: Some(ProcessRoute::Roaster),
            point_of_reference: PointOfReference::PlantFeed,
            metal_stage: MetalStage::Contained,
            tonnes: Some(DryTonnes::new(ExactRatio::from_i64(42_000_000)).expect("t")),
            class: ClassificationLabel::Reserve(ReserveClass::Proved),
            metal: "Au".to_string(),
            metal_qty: ExactQuantity::new(ExactRatio::from_i64(3_600_000), MetalUnit::TroyOz),
            co_metals: Vec::new(),
        }],
        cp_acts: vec![cp_act.act_id.clone()],
        mnpi: Confidentiality::internal(),
        supersedes: None,
    };

    // Commit across TWO epochs (epoch 1: CP act + internal draft; epoch 2: supersede to public filing)
    // to prove independent replay handles multi-epoch authority histories cleanly!
    let mut ledger = L0Ledger::new();
    let lease1 = ledger
        .create_cell("cell-qp-replay", "writer-1")
        .expect("cell");
    commit(
        &mut ledger,
        &lease1,
        &[
            ReservesChange::Put(ReservesRecord::CompetentPersonAct(cp_act.clone())),
            ReservesChange::Put(ReservesRecord::EstimateStatement(stmt.clone())),
        ],
    )
    .expect("batch 0");

    let lease2 = ledger
        .transfer_lease("cell-qp-replay", "writer-2")
        .expect("epoch 2");
    stmt.mnpi = Confidentiality::public();
    commit(
        &mut ledger,
        &lease2,
        &[ReservesChange::Supersede {
            record: ReservesRecord::EstimateStatement(stmt.clone()),
            reason: "Published technical report".to_string(),
        }],
    )
    .expect("batch 1");

    let render_spec = TableRenderSpec {
        code: DisclosureCode::Sk1300,
        lane: RenderLane::Public,
        ownership_basis: OwnershipBasis::Attributable,
        contains_internal_sensitivity: false,
        metals: vec![("Au".to_string(), MetalUnit::TroyOz)],
        rounding: TableRoundingRule::pueblo_viejo_2026(),
    };
    let mut acts = BTreeMap::new();
    acts.insert(cp_act.act_id.clone(), cp_act);
    let expected_table = render_statement_table(&stmt, &acts, &render_spec).expect("ref table");

    let dvi_digest = d32(b"bd174:data-verification-index-v2026.1");
    let support_pack = ClassificationSupportPack {
        pack_id: "SPK-REPLAY-2026".to_string(),
        deposit_id: "syn_carlin_replay".to_string(),
        as_of_date: ymd(2026, 2, 15),
        data_verification_ref: "DVI-2026-V1".to_string(),
        data_verification_digest: dvi_digest,
        volumes: vec![DomainSupportMetrics {
            volume_id: "VOL-MAIN-01".to_string(),
            domain_id: "DOM-MAIN".to_string(),
            kriging_efficiency: r(81, 100),
            slope_of_regression: r(92, 100),
            drill_spacing_m: r(25, 1),
            variogram_range_m: r(90, 1),
            distance_to_data_m: r(12, 1),
            extrapolated: false,
            internal_working_tag: None,
            simulation_checks: vec![SimulationHeuristicCheck {
                policy: HeuristicPolicyTriple::standard_quarterly_15_90().expect("q15"),
                production_volume_tonnes: ExactRatio::from_i64(2_000_000),
                ensemble_probability: r(940, 1000),
                particle_sensitivity: vec![VariogramParticleProb {
                    particle_id: "P-01".to_string(),
                    mean_smu_correlation: r(15, 1000),
                    probability_within_tol: r(940, 1000),
                }],
            }],
            hypothesis_shares: Vec::new(),
            reconciliation_record: Vec::new(),
        }],
        tenure_flags: Vec::new(),
    };
    let expected_pack = support_pack
        .render(SupportPackLane::PublicMethodology)
        .expect("ref pack");

    let input = QpReplayInput {
        cell_id: "cell-qp-replay".to_string(),
        statement_id: "STMT-REPLAY-2026".to_string(),
        evidence_cut_payload,
        spec_payload,
        projection_receipt_payloads: vec![receipt_0, receipt_1],
        render_spec,
        support_pack,
        support_pack_lane: SupportPackLane::PublicMethodology,
        expected_ledger_head: Some(ledger.head_hash("cell-qp-replay").expect("head")),
        expected_statement_digest: stmt.content_digest().expect("stmt digest"),
        expected_table_digest: expected_table.digest,
        expected_support_pack_digest: expected_pack.digest,
    };

    (ledger, input, dvi_digest)
}

/// PO-HALL-3: independent QP replay reproduces ledger head, statement, rendered table, and support
/// pack bit-identically across multi-epoch batches and refuses ANY single-bit tamper (FMINE-REF-505).
#[test]
fn test_bd224_independent_qp_replay_bit_identical_and_tamper_refusals() {
    let (ledger, input, _) = build_replay_fixture();
    let batches = ledger.batches("cell-qp-replay").expect("batches");

    let rep1 = replay_from_snapshot_triple(batches, &input).expect("replay 1");
    let rep2 = replay_from_snapshot_triple(batches, &input).expect("replay 2");
    assert_eq!(rep1, rep2);
    assert_eq!(rep1.replay_digest, rep2.replay_digest);
    assert_eq!(rep1.batches_replayed, 2);
    assert!(!rep1.reserve_disclosure_claim());

    // Tamper 1: 1-bit flip in evidence_cut_payload -> FMINE-REF-505!
    let mut bad_ev = input.clone();
    bad_ev.evidence_cut_payload[0] ^= 0x01;
    assert_eq!(
        replay_from_snapshot_triple(batches, &bad_ev)
            .expect_err("tampered evidence cut refused")
            .to_refusal()
            .code,
        "FMINE-REF-505"
    );

    // Tamper 2: 1-bit flip in spec_payload -> FMINE-REF-505!
    let mut bad_spec = input.clone();
    bad_spec.spec_payload[0] ^= 0x80;
    assert_eq!(
        replay_from_snapshot_triple(batches, &bad_spec)
            .expect_err("tampered spec refused")
            .to_refusal()
            .code,
        "FMINE-REF-505"
    );

    // Tamper 3: 1-bit flip in projection_receipt_payloads[1] -> FMINE-REF-505!
    let mut bad_rec = input.clone();
    bad_rec.projection_receipt_payloads[1][0] ^= 0x04;
    assert_eq!(
        replay_from_snapshot_triple(batches, &bad_rec)
            .expect_err("tampered projection receipt refused")
            .to_refusal()
            .code,
        "FMINE-REF-505"
    );

    // Tamper 4: wrong expected_table_digest -> FMINE-REF-505!
    let mut bad_tbl = input.clone();
    bad_tbl.expected_table_digest.0[31] ^= 0x01;
    assert_eq!(
        replay_from_snapshot_triple(batches, &bad_tbl)
            .expect_err("table digest mismatch refused")
            .to_refusal()
            .code,
        "FMINE-REF-505"
    );

    // Tamper 5: wrong expected_support_pack_digest -> FMINE-REF-505!
    let mut bad_pack = input.clone();
    bad_pack.expected_support_pack_digest.0[0] ^= 0x01;
    assert_eq!(
        replay_from_snapshot_triple(batches, &bad_pack)
            .expect_err("support pack digest mismatch refused")
            .to_refusal()
            .code,
        "FMINE-REF-505"
    );

    // Fresh-eyes regression 1: unreferenced support_pack (different pack_id for same deposit) refuses FMINE-REF-105!
    let mut wrong_pack_ref = input.clone();
    wrong_pack_ref.support_pack.pack_id = "SPK-STALE-2019".to_string();
    let stale_rendered = wrong_pack_ref
        .support_pack
        .render(SupportPackLane::PublicMethodology)
        .expect("stale render");
    wrong_pack_ref.expected_support_pack_digest = stale_rendered.digest;
    assert_eq!(
        replay_from_snapshot_triple(batches, &wrong_pack_ref)
            .expect_err("unreferenced support pack refused")
            .to_refusal()
            .code,
        "FMINE-REF-105"
    );

    // Fresh-eyes regression 2: hostile epoch jump (DoS defense) refuses FMINE-REF-505 immediately!
    let mut hostile_batches = batches.to_vec();
    hostile_batches[1].epoch = u64::MAX;
    assert_eq!(
        replay_from_snapshot_triple(&hostile_batches, &input)
            .expect_err("hostile epoch jump refused without spinning")
            .to_refusal()
            .code,
        "FMINE-REF-505"
    );
}

/// GATE-HALL-03: retains pilot human QP acceptance/refusal on the BD-174 data-verification index
/// with canonical QPDP round-trip, and UNCONDITIONALLY REFUSES SyntheticDryRun reviewers (FMINE-REF-304)!
#[test]
fn test_bd224_gate_hall_03_pilot_qp_disposition_refuses_synthetic_reviewers() {
    let (_, _, dvi_digest) = build_replay_fixture();

    // 1. Signed pilot human QP conditional acceptance passes GATE-HALL-03 & round-trips canonically!
    let human_accept = QpIndexDisposition {
        disposition_id: "DISP-PV-2026-01".to_string(),
        deposit_id: "syn_carlin_replay".to_string(),
        index_version: "DVI-2026-V1".to_string(),
        index_digest: dvi_digest,
        reviewer: ReviewerKind::PilotHumanQp {
            person_ref: "QP-PILOT-901".to_string(),
            rpo_membership: "SME Registered Member #901".to_string(),
        },
        verdict: QpDispositionVerdict::UsableWithConditions,
        unresolved_entries: vec![UnresolvedIndexEntry {
            item_code: "ITEM-12-DENSITY".to_string(),
            summary: "Legacy 2004 bulk-density certificates pending scan verification".to_string(),
            blocking: false,
        }],
        disposition_date: ymd(2026, 3, 1),
        signature_digest: d32(b"sig:qp-pilot-901"),
        rationale: "Data-verification index usable for Item 12 with noted legacy-density caveat"
            .to_string(),
    };
    assert!(!human_accept.reserve_disclosure_claim());
    assert!(
        human_accept
            .verify_gate_hall_03(dvi_digest)
            .expect("human accept")
    );
    let encoded = human_accept.canonical_bytes().expect("encode qpdp");
    assert_eq!(
        QpIndexDisposition::decode_canonical(&encoded).expect("decode qpdp"),
        human_accept
    );

    // 2. Signed pilot human QP REFUSAL is honestly returned as Ok(false) (never overridden!).
    let mut human_refuse = human_accept.clone();
    human_refuse.verdict = QpDispositionVerdict::RefusedByQp;
    human_refuse.unresolved_entries[0].blocking = true;
    assert!(
        !human_refuse
            .verify_gate_hall_03(dvi_digest)
            .expect("human refusal preserved")
    );

    // 3. Unconditional UsableForTechnicalReport with a blocking unresolved item is refused (FMINE-REF-109)!
    let mut inconsistent = human_refuse;
    inconsistent.verdict = QpDispositionVerdict::UsableForTechnicalReport;
    assert_eq!(
        inconsistent
            .verify_gate_hall_03(dvi_digest)
            .expect_err("blocking item with unconditional usable refused")
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );

    // 4. SyntheticDryRun reviewer is UNCONDITIONALLY REFUSED from satisfying GATE-HALL-03 (FMINE-REF-304)!
    let synthetic = QpIndexDisposition {
        disposition_id: "DISP-SYN-01".to_string(),
        deposit_id: "syn_carlin_replay".to_string(),
        index_version: "DVI-2026-V1".to_string(),
        index_digest: dvi_digest,
        reviewer: ReviewerKind::SyntheticDryRun {
            harness_label: "ci-auto-harness".to_string(),
        },
        verdict: QpDispositionVerdict::UsableForTechnicalReport,
        unresolved_entries: Vec::new(),
        disposition_date: ymd(2026, 3, 1),
        signature_digest: Digest32([0u8; 32]),
        rationale: "Automated replay check only; cannot substitute for human QP".to_string(),
    };
    assert_eq!(
        synthetic
            .verify_gate_hall_03(dvi_digest)
            .expect_err("synthetic reviewer cannot satisfy GATE-HALL-03")
            .to_refusal()
            .code,
        "FMINE-REF-304"
    );

    // 5. Digest mismatch against the actual data-verification index refuses FMINE-REF-505!
    let wrong_digest = d32(b"other-index");
    assert_eq!(
        human_accept
            .verify_gate_hall_03(wrong_digest)
            .expect_err("wrong index digest refused")
            .to_refusal()
            .code,
        "FMINE-REF-505"
    );

    // 6. Fresh-eyes regressions: duplicate unresolved item_code & empty-conditions UsableWithConditions refused!
    let mut dup_items = human_accept.clone();
    let cloned = dup_items.unresolved_entries[0].clone();
    dup_items.unresolved_entries.push(cloned);
    assert_eq!(
        dup_items
            .validate()
            .expect_err("duplicate unresolved item_code refused")
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );

    let mut empty_conds = human_accept;
    empty_conds.unresolved_entries.clear();
    assert_eq!(
        empty_conds
            .validate()
            .expect_err("UsableWithConditions without entries refused")
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );
}
