//! End-to-end offline QP auditor replay test (`BD-224`, `PO-HALL-3`, `GATE-HALL-02` / `GATE-HALL-03`):
//! Drives the real `fmine-verify` binary on frozen `FMT-CAS-1` (evidence cut + spec + receipts),
//! `FMT-SEG-1` (authority ledger segment), and `FMT-CERT-1` (snapshot certificate), then executes
//! `fmine_reserves::replay::replay_from_snapshot_triple` strictly from the verified offline artifacts,
//! proving bit-identical replay (exit 0) and tamper detection (exit 8 / `FMINE-REF-505`).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use fmine_claim::Confidentiality;
use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::cert::{Certificate, DeterminismClass, InputDigest};
use fmine_core::hash::{blake3_hash, sha256};
use fmine_ledger::l0::L0Ledger;
use fmine_ledger::segment::{SegmentReader, SegmentWriter};
use fmine_object::store::CasStore;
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
    QpDispositionVerdict, QpIndexDisposition, QpReplayInput, ReviewerKind,
    replay_from_snapshot_triple,
};
use fmine_reserves::support_pack::{
    ClassificationSupportPack, DomainSupportMetrics, HeuristicPolicyTriple,
    SimulationHeuristicCheck, SupportPackLane, VariogramParticleProb,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("fmine-verify-bd224-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_verify_bin(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fmine-verify"))
        .args(args)
        .output()
        .expect("spawn fmine-verify");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    (code, stdout)
}

#[test]
fn test_bd224_offline_auditor_cas_segment_cert_and_qp_replay_end_to_end() {
    let tmp = TempDir::new("e2e");
    let cas_dir = tmp.path().join("cas");
    let inputs_dir = tmp.path().join("inputs");
    fs::create_dir_all(&inputs_dir).expect("mkdir inputs");

    // 1. Freeze raw SnapshotTriple payloads into FMT-CAS-1 store and inputs dir.
    let evidence_cut_bytes = b"qp-replay-evidence-cut:drillholes+qaqc:2025-12-31".to_vec();
    let spec_bytes = b"qp-replay-spec:declared-ok:cutoff-1.17-gpt".to_vec();
    let receipt_bytes = b"qp-replay-projection-receipt:block-model-v1".to_vec();

    let cas = CasStore::open(&cas_dir).expect("open cas");
    let ev_manifest = cas
        .put_bytes("application/octet-stream", &evidence_cut_bytes, 8192)
        .expect("put ev");
    let spec_manifest = cas
        .put_bytes("application/octet-stream", &spec_bytes, 8192)
        .expect("put spec");
    let rec_manifest = cas
        .put_bytes("application/octet-stream", &receipt_bytes, 8192)
        .expect("put rec");

    // Verify all three CAS roots using the real `fmine-verify cas` binary!
    for root in [
        ev_manifest.root_digest,
        spec_manifest.root_digest,
        rec_manifest.root_digest,
    ] {
        let hex = root.to_hex();
        let (code, stdout) = run_verify_bin(&["cas", cas_dir.to_str().unwrap(), &hex]);
        assert_eq!(code, 0, "cas verify failed: {stdout}");
        assert!(stdout.contains("\"status\":\"verified\""));
    }

    // 2. Commit CompetentPersonAct + EstimateStatement anchored to SnapshotTriple into L0Ledger,
    //    and freeze into an FMT-SEG-1 segment on disk.
    let d_eff = DateYmd::new(2025, 12, 31).expect("date");
    let cp_act = CompetentPersonAct {
        act_id: "CPA-AUD-2026".to_string(),
        person_ref: "QP-AUD-01".to_string(),
        rpo_membership: "P.Eng. #4410".to_string(),
        relevant_experience_doc: "DOC-EXP-4410".to_string(),
        scope_deposit_id: "pueblo_viejo_syn".to_string(),
        decisions: vec![ClassificationDecision {
            domain: "OXIDE-PIT".to_string(),
            assigned_class: ClassificationLabel::Reserve(ReserveClass::Proved),
            rationale: "Verified drill spacing and reconciliation support Proved".to_string(),
            support_pack_ref: "SPK-AUD-2026".to_string(),
        }],
        support_pack_ref: "SPK-AUD-2026".to_string(),
        signature_digest: blake3_hash(b"sig:qp-aud-01"),
        date: DateYmd::new(2026, 2, 27).expect("date"),
    };
    let stmt = EstimateStatement {
        statement_id: "STMT-AUD-2026".to_string(),
        deposit_id: "pueblo_viejo_syn".to_string(),
        effective_date: d_eff,
        kind: StatementKind::Reserve,
        snapshot: SnapshotTriple {
            evidence_cut: blake3_hash(&evidence_cut_bytes),
            spec_hash: blake3_hash(&spec_bytes),
            projection_receipt_hashes: vec![blake3_hash(&receipt_bytes)],
        },
        process_inventory: ProcessInventoryInclusion::Excluded,
        price_deck_ref: "DECK-AU-1500".to_string(),
        cutoffs: vec![CutoffSpec {
            domain: "OXIDE-PIT".to_string(),
            metal: "Au".to_string(),
            value: ExactRatio::new(117, 100).expect("cog"),
            unit: "g/t".to_string(),
            basis_note: "Flotation+POX cut-off".to_string(),
        }],
        ownership_share: ExactRatio::new(60, 100).expect("60%"),
        resource_inclusion: ResourceInclusion::Inclusive,
        qp_relationship: QpRelationship::Independent,
        item22: Item22Treatment::Included,
        rows: vec![StatementRow {
            row_id: "ROW-OX-1".to_string(),
            domain: "OXIDE-PIT".to_string(),
            source: SourceKind::InSituOpenPit,
            route: Some(ProcessRoute::FlotationPox),
            point_of_reference: PointOfReference::RomAtCrusher,
            metal_stage: MetalStage::Contained,
            tonnes: Some(DryTonnes::new(ExactRatio::from_i64(89_100_000)).expect("t")),
            class: ClassificationLabel::Reserve(ReserveClass::Proved),
            metal: "Au".to_string(),
            metal_qty: ExactQuantity::new(ExactRatio::from_i64(6_368_000), MetalUnit::TroyOz),
            co_metals: Vec::new(),
        }],
        cp_acts: vec![cp_act.act_id.clone()],
        mnpi: Confidentiality::public(),
        supersedes: None,
    };

    let mut producer_ledger = L0Ledger::new();
    let lease = producer_ledger
        .create_cell("cell-aud-pv", "producer-1")
        .expect("cell");
    commit(
        &mut producer_ledger,
        &lease,
        &[
            ReservesChange::Put(ReservesRecord::CompetentPersonAct(cp_act.clone())),
            ReservesChange::Put(ReservesRecord::EstimateStatement(stmt.clone())),
        ],
    )
    .expect("commit");

    let seg_path = inputs_dir.join("reserves.fseg");
    let mut writer = SegmentWriter::create(
        &seg_path,
        "cell-aud-pv",
        0,
        fmine_ledger::batch::GENESIS_PREV_HASH,
        Vec::new(),
    )
    .expect("create seg");
    for b in producer_ledger.batches("cell-aud-pv").expect("batches") {
        writer.append(b).expect("append batch");
    }
    let footer = writer.seal().expect("seal seg");

    // Verify FMT-SEG-1 segment via real `fmine-verify segment` binary!
    let (seg_code, seg_stdout) = run_verify_bin(&["segment", seg_path.to_str().unwrap()]);
    assert_eq!(seg_code, 0, "segment verify failed: {seg_stdout}");
    assert!(seg_stdout.contains("\"status\":\"verified\""));

    // 3. Producer computes expected digests and emits an FMT-CERT-1 certificate binding the segment.
    let render_spec = TableRenderSpec {
        code: DisclosureCode::Ni43101Current,
        lane: RenderLane::Public,
        ownership_basis: OwnershipBasis::Project100,
        contains_internal_sensitivity: false,
        metals: vec![("Au".to_string(), MetalUnit::TroyOz)],
        rounding: TableRoundingRule::pueblo_viejo_2026(),
    };
    let mut acts = BTreeMap::new();
    acts.insert(cp_act.act_id.clone(), cp_act);
    let expected_table = render_statement_table(&stmt, &acts, &render_spec).expect("table");

    let dvi_digest = blake3_hash(b"bd174:pv-index-v1");
    let support_pack = ClassificationSupportPack {
        pack_id: "SPK-AUD-2026".to_string(),
        deposit_id: "pueblo_viejo_syn".to_string(),
        as_of_date: DateYmd::new(2026, 2, 27).expect("date"),
        data_verification_ref: "DVI-PV-2026".to_string(),
        data_verification_digest: dvi_digest,
        volumes: vec![DomainSupportMetrics {
            volume_id: "VOL-OX-01".to_string(),
            domain_id: "OXIDE-PIT".to_string(),
            kriging_efficiency: ExactRatio::new(78, 100).expect("ke"),
            slope_of_regression: ExactRatio::new(90, 100).expect("sor"),
            drill_spacing_m: ExactRatio::from_i64(25),
            variogram_range_m: ExactRatio::from_i64(85),
            distance_to_data_m: ExactRatio::from_i64(11),
            extrapolated: false,
            internal_working_tag: None,
            simulation_checks: vec![SimulationHeuristicCheck {
                policy: HeuristicPolicyTriple::standard_quarterly_15_90().expect("q15"),
                production_volume_tonnes: ExactRatio::from_i64(2_500_000),
                ensemble_probability: ExactRatio::new(930, 1000).expect("p"),
                particle_sensitivity: vec![VariogramParticleProb {
                    particle_id: "P-1".to_string(),
                    mean_smu_correlation: ExactRatio::new(18, 1000).expect("rho"),
                    probability_within_tol: ExactRatio::new(930, 1000).expect("p"),
                }],
            }],
            hypothesis_shares: Vec::new(),
            reconciliation_record: Vec::new(),
        }],
        tenure_flags: Vec::new(),
    };
    let expected_pack = support_pack
        .render(SupportPackLane::PublicMethodology)
        .expect("pack");

    // 4. Independent QP reads ONLY from verified CAS + verified FMT-SEG-1 segment + FMT-CERT-1!
    let ev_from_cas = cas
        .read_object(&ev_manifest.root_digest)
        .expect("read ev cas");
    let spec_from_cas = cas
        .read_object(&spec_manifest.root_digest)
        .expect("read spec cas");
    let rec_from_cas = cas
        .read_object(&rec_manifest.root_digest)
        .expect("read rec cas");
    let inspected_seg = SegmentReader::open(&seg_path).expect("open verified seg");

    let replay_input = QpReplayInput {
        cell_id: "cell-aud-pv".to_string(),
        statement_id: "STMT-AUD-2026".to_string(),
        evidence_cut_payload: ev_from_cas,
        spec_payload: spec_from_cas,
        projection_receipt_payloads: vec![rec_from_cas],
        render_spec,
        support_pack,
        support_pack_lane: SupportPackLane::PublicMethodology,
        expected_ledger_head: Some(footer.head_hash),
        expected_statement_digest: stmt.content_digest().expect("stmt digest"),
        expected_table_digest: expected_table.digest,
        expected_support_pack_digest: expected_pack.digest,
    };
    let report = replay_from_snapshot_triple(&inspected_seg.batches, &replay_input)
        .expect("independent QP replay succeeds");
    assert_eq!(report.rendered_table.rows[0].rounded_tonnes, "89");
    assert_eq!(
        report.rendered_table.rows[0].metals[0].rounded_amount,
        "6.4"
    );
    assert_eq!(
        report.rendered_table.rows[0].metals[0].rounded_grade_gpt,
        "2.22"
    );
    assert!(!report.reserve_disclosure_claim());

    // Bind replay report + segment into FMT-CERT-1 and verify via `fmine-verify cert --inputs-dir`!
    let seg_bytes = fs::read(&seg_path).expect("read seg bytes");
    let cert = Certificate::build(
        "qp_independent_replay",
        "bd-224",
        DeterminismClass::BitwisePortable,
        0,
        vec![InputDigest::new(
            "ledger_segment",
            "reserves.fseg",
            sha256(&seg_bytes),
        )],
        report.replay_digest,
        Some(LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: "cell-aud-pv".to_string(),
            ledger_epoch: 1,
            commit_sequence: 1,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: footer.head_hash,
        }),
    )
    .expect("build cert");
    let cert_path = tmp.path().join("qp_replay.fcert");
    fs::write(&cert_path, cert.to_bytes().expect("cert bytes")).expect("write cert");

    let (cert_code, cert_stdout) = run_verify_bin(&[
        "cert",
        cert_path.to_str().unwrap(),
        "--inputs-dir",
        inputs_dir.to_str().unwrap(),
    ]);
    assert_eq!(cert_code, 0, "cert verify failed: {cert_stdout}");
    assert!(cert_stdout.contains("\"status\":\"verified\""));

    // 5. GATE-HALL-03 honesty check: synthetic dry run CANNOT certify GATE-HALL-03!
    let syn_disp = QpIndexDisposition {
        disposition_id: "DISP-E2E-SYN".to_string(),
        deposit_id: "pueblo_viejo_syn".to_string(),
        index_version: "DVI-PV-2026".to_string(),
        index_digest: dvi_digest,
        reviewer: ReviewerKind::SyntheticDryRun {
            harness_label: "qp_replay_bd_224".to_string(),
        },
        verdict: QpDispositionVerdict::UsableForTechnicalReport,
        unresolved_entries: Vec::new(),
        disposition_date: DateYmd::new(2026, 2, 27).expect("date"),
        signature_digest: fmine_core::hash::Digest32([0u8; 32]),
        rationale: "Automated E2E replay harness cannot supply human QP acceptance".to_string(),
    };
    assert_eq!(
        syn_disp
            .verify_gate_hall_03(dvi_digest)
            .expect_err("synthetic reviewer refused")
            .to_refusal()
            .code,
        "FMINE-REF-304"
    );

    // 6. Single-bit tamper of the frozen segment on disk -> `fmine-verify cert` exits 8 (FMINE-REF-505)!
    let mut tampered = seg_bytes;
    tampered[0] ^= 0x01;
    fs::write(&seg_path, &tampered).expect("write tampered seg");
    let (tamper_code, tamper_stdout) = run_verify_bin(&[
        "cert",
        cert_path.to_str().unwrap(),
        "--inputs-dir",
        inputs_dir.to_str().unwrap(),
    ]);
    assert_eq!(
        tamper_code, 8,
        "expected exit 8 on tamper, got: {tamper_stdout}"
    );
    assert!(tamper_stdout.contains("FMINE-REF-505"));
}
