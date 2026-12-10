//! End-to-end `CELL-DEC` authority-ledger persistence, replay, supersession (`INV-003`),
//! epoch fencing (`INV-004`), and `INV-002` non-authority enforcement for S0 `EvidenceRow` /
//! `DecisionRow` records (`§26.5`, `BD-058`).
//! Determinism: BitwisePortable

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::color::ColorRank;
use fmine_evidence::{
    CELL_DEC_ID, DecisionRow, EvidenceClass, EvidenceRow, KnowledgeState, NoClaimBoundary, RowError,
};
use fmine_ledger::batch::{
    DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V1, GENESIS_PREV_HASH, LedgerError, Witness,
    WitnessKind,
};
use fmine_ledger::cell::{AdmitOutcome, CellAuthority};
use fmine_ledger::segment::{SegmentReader, SegmentWriter};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("fmine-ledger-{label}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn hex32(hex: &str) -> Digest32 {
    assert_eq!(hex.len(), 64);
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("valid hex");
    }
    Digest32(out)
}

fn bd058_rows() -> (EvidenceRow, EvidenceRow, DecisionRow) {
    // Evidence 1: Mine Stats workbooks carry TCC->AISC only as a residual (C1 item 10, E111).
    let ev_mine_stats = EvidenceRow {
        row_id: "evid/bd-058/mine-stats-residual-c1-item10".to_string(),
        subject: "barrick:per-site-tcc-to-aisc-components".to_string(),
        evidence_class: EvidenceClass::Derived,
        knowledge_state: KnowledgeState::Known,
        color_rank: Some(ColorRank::Validated),
        source_path: "planning/corpus/C1_barrick_public_stats.md".to_string(),
        // SHA-256 of Barrick_Q2_2026_Mine_Stats.xlsx (registered in registries/sources/barrick.toml).
        source_sha256: hex32("cf0d3f4fea9c96f967c138d0aca549f4ff4f4a233bd2c5946c4035bf96c3df8e"),
        source_locator: "C1 item 10; E111 (T11: 98/98 residual $5-80/oz; Bulyanhulu -$12 to -$14/oz)"
            .to_string(),
        recorded_at_ns: 1_796_860_000_000_000_000,
        supersedes: None,
        summary: "Mine Stats workbooks publish CoS, royalties/oz, depreciation/oz, TCC, AISC, and cash sustaining capex per site, giving TCC->AISC only as a residual; G&A $/oz, sustaining leases, minesite exploration, reclamation accretion, and by-product credits are absent per site.".to_string(),
    };

    // Evidence 2: SEC EDGAR Q3 2026 MD&A Exhibit 99.2 Tables 273-274 (verified 84/84 + 21 split signs).
    let ev_edgar_mda = EvidenceRow {
        row_id: "evid/bd-058/edgar-2026q3-ex99-2-tables-273-274".to_string(),
        subject: "barrick:per-site-tcc-to-aisc-components".to_string(),
        evidence_class: EvidenceClass::Derived,
        knowledge_state: KnowledgeState::Known,
        color_rank: Some(ColorRank::Verified),
        source_path: "https://www.sec.gov/Archives/edgar/data/756894/000119312526453391/0001193125-26-453391.txt"
            .to_string(),
        source_sha256: hex32("09518b635655ce60a2a8b10b24f9136031cdb02fe44bb21c45af42c57ea93a85"),
        source_locator: "Ex.99.2 Tables 273-274 rows 11,19,21,23,25,27,29 x 12 columns (84/84 verified; 21 split negatives)"
            .to_string(),
        recorded_at_ns: 1_796_860_000_000_000_000,
        supersedes: None,
        summary: "Filed Q3 2026 MD&A reconciliation panels carry all 7 per-site TCC->AISC components in USD millions (by-products, G&A, exploration, sustaining capital, sustaining leases, rehabilitation, NCI) across 12 reported columns including NGM subtotal; 21 negative cells use adjacent closing-parenthesis cells bound via HtmlSourceTable::split_accounting_number.".to_string(),
    };

    let mut digests = vec![
        ev_mine_stats.content_digest().expect("mine stats digest"),
        ev_edgar_mda.content_digest().expect("edgar digest"),
    ];
    digests.sort();

    let dec = DecisionRow {
        decision_id: "dec/bd-058/per-site-tcc-to-aisc-source-selection".to_string(),
        bead_ref: "BD-058".to_string(),
        subject: "barrick:per-site-tcc-to-aisc-components".to_string(),
        chosen_action: "Source per-site TCC->AISC component splits exclusively from filed quarterly MD&A HTML reconciliations with explicit split-accounting-sign binding; treat Mine Stats as residual-only for TCC->AISC.".to_string(),
        rationale: "Verified on Q3 2026 EDGAR accession 0001193125-26-453391 Ex.99.2 Tables 273-274 (84/84 component cells, 21 split negatives, 0 false matches) against Mine Stats C1 item 10 residual finding. Scope: Q3 2026 verified; earlier quarters require their own registered filed MD&A exhibit before emitting component-level Claims.".to_string(),
        evidence_digests: digests,
        headline_color: ColorRank::Validated,
        recorded_by: "role:public-lane-verifier".to_string(),
        recorded_at_ns: 1_796_860_000_000_000_000,
        supersedes: None,
        no_claim: NoClaimBoundary::new(),
    };

    (ev_mine_stats, ev_edgar_mda, dec)
}

fn make_batch(
    epoch: u64,
    seq: u64,
    prev_hash: Digest32,
    mut deltas: Vec<DeltaOp>,
    witness_subject: &str,
    witness_digest: Digest32,
) -> DeltaBatch {
    deltas.sort_by(|a, b| a.key.cmp(&b.key));
    let mut state_input = Vec::new();
    for d in &deltas {
        state_input.extend_from_slice(d.key.as_bytes());
        state_input.extend_from_slice(d.payload_digest.as_bytes());
    }
    DeltaBatch {
        format_version: FMT_LEDGER_V1,
        cell_id: CELL_DEC_ID.to_string(),
        epoch,
        seq,
        prev_hash,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: CELL_DEC_ID.to_string(),
            ledger_epoch: epoch,
            commit_sequence: seq,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: sha256(&state_input),
        },
        deltas,
        witnesses: vec![Witness::new(
            WitnessKind::Continuity,
            witness_subject,
            witness_digest,
        )],
        cross_cell_refs: Vec::new(),
    }
}

#[test]
fn test_bd058_source_selection_decision_commits_and_replays_on_cell_dec() {
    let (ev_stats, ev_edgar, dec) = bd058_rows();
    dec.validate_against_evidence(&[ev_stats.clone(), ev_edgar.clone()])
        .expect("BD-058 decision validates against both evidence rows");

    // NL-1 anti-laundering control: raising headline_color to Verified past Validated Mine Stats evidence refuses.
    let mut overclaimed = dec.clone();
    overclaimed.headline_color = ColorRank::Verified;
    assert!(matches!(
        overclaimed.validate_against_evidence(&[ev_stats.clone(), ev_edgar.clone()]),
        Err(RowError::ColorLaundering { .. })
    ));

    let ev_stats_bytes = ev_stats.to_bytes().expect("encode ev_stats");
    let ev_edgar_bytes = ev_edgar.to_bytes().expect("encode ev_edgar");
    let dec_bytes = dec.to_bytes().expect("encode dec");
    let dec_digest = dec.content_digest().expect("dec digest");

    // Pin deterministic canonical digests so docs/delivery/DEC-BD-058.md binds exact verified hashes.
    assert_eq!(
        ev_stats.content_digest().unwrap().to_hex(),
        "9ba492b6abf5dc79fbfcf4d881a8ddf85103ab856d0372b08949a3beed3df961"
    );
    assert_eq!(
        ev_edgar.content_digest().unwrap().to_hex(),
        "57f5b4add1c7ef0c1d4de0acc36adbcd716852d7fc9d82ebe745f64be60321fd"
    );
    assert_eq!(
        dec_digest.to_hex(),
        "b0c1843cadb2215154c8a3b4f1fd4372a71dca2ddec7ef357ec0011520c50541"
    );

    // Commit to a CellAuthority(CELL-DEC) and persist to an FMT-SEG-1 segment on disk.
    let mut cell = CellAuthority::new(CELL_DEC_ID, "writer:cell-dec-primary").expect("cell");
    let lease = cell.active_lease().clone();

    let b0 = make_batch(
        lease.epoch,
        0,
        GENESIS_PREV_HASH,
        vec![
            DeltaOp::new(ev_stats.ledger_delta_key(), DeltaKind::Put, ev_stats_bytes),
            DeltaOp::new(ev_edgar.ledger_delta_key(), DeltaKind::Put, ev_edgar_bytes),
        ],
        "bd-058/evidence-ingest",
        sha256(b"bd-058-evidence"),
    );
    let h0 = cell
        .commit_with_lease(&lease, b0.clone())
        .expect("commit b0");

    let b1 = make_batch(
        lease.epoch,
        1,
        h0,
        vec![DeltaOp::new(
            dec.ledger_delta_key(),
            DeltaKind::Put,
            dec_bytes,
        )],
        "bd-058/decision-record",
        dec_digest,
    );
    let h1 = cell
        .commit_with_lease(&lease, b1.clone())
        .expect("commit b1");

    let tmp = TempDir::new("cell-dec-bd058");
    let seg_path = tmp.0.join("cell_dec_0000.fmseg");
    let mut writer =
        SegmentWriter::create(&seg_path, CELL_DEC_ID, 0, GENESIS_PREV_HASH, Vec::new())
            .expect("create segment");
    assert_eq!(writer.append(&b0).expect("append b0"), h0);
    assert_eq!(writer.append(&b1).expect("append b1"), h1);
    let footer = writer.seal().expect("seal segment");
    assert_eq!(footer.head_hash, h1);
    assert_eq!(footer.mmr_root, cell.mmr_root());

    // Replay from disk and verify exact EvidenceRow / DecisionRow round-trip and INV-002 flags.
    let replayed = SegmentReader::open(&seg_path).expect("replay segment");
    assert_eq!(replayed.batches.len(), 2);
    let replayed_evs: Vec<EvidenceRow> = replayed.batches[0]
        .deltas
        .iter()
        .map(|d| EvidenceRow::from_bytes(&d.payload).expect("decode replayed evidence"))
        .collect();
    assert_eq!(replayed_evs.len(), 2);

    let replayed_dec = DecisionRow::from_bytes(&replayed.batches[1].deltas[0].payload)
        .expect("decode replayed decision");
    assert_eq!(replayed_dec, dec);
    assert_eq!(replayed_dec.content_digest().unwrap(), dec_digest);
    replayed_dec
        .validate_against_evidence(&replayed_evs)
        .expect("replayed decision validates against replayed evidence");
    assert!(!replayed_dec.no_claim.reserve_disclosure_claim());
    assert!(!replayed_dec.no_claim.execution_authorized());
    assert!(!replayed_dec.no_claim.geotechnical_signoff());
    assert!(!replayed_dec.no_claim.regulatory_compliance_claim());
}

#[test]
fn test_cell_dec_supersession_and_stale_lease_quarantine() {
    let (ev_stats, ev_edgar, dec_v1) = bd058_rows();
    let mut cell = CellAuthority::new(CELL_DEC_ID, "writer:epoch1").expect("cell");
    let lease1 = cell.active_lease().clone();

    let b0 = make_batch(
        lease1.epoch,
        0,
        GENESIS_PREV_HASH,
        vec![
            DeltaOp::new(
                ev_stats.ledger_delta_key(),
                DeltaKind::Put,
                ev_stats.to_bytes().unwrap(),
            ),
            DeltaOp::new(
                ev_edgar.ledger_delta_key(),
                DeltaKind::Put,
                ev_edgar.to_bytes().unwrap(),
            ),
        ],
        "bd-058/evidence",
        sha256(b"bd-058-ev"),
    );
    let h0 = cell.commit_with_lease(&lease1, b0).expect("commit b0");

    let b1 = make_batch(
        lease1.epoch,
        1,
        h0,
        vec![DeltaOp::new(
            dec_v1.ledger_delta_key(),
            DeltaKind::Put,
            dec_v1.to_bytes().unwrap(),
        )],
        "bd-058/decision-v1",
        dec_v1.content_digest().unwrap(),
    );
    let h1 = cell.commit_with_lease(&lease1, b1).expect("commit b1");

    // Transfer writer lease to epoch 2 (INV-004): stale epoch-1 writer must be refused & quarantined.
    let lease2 = cell
        .transfer_lease("writer:epoch2")
        .expect("transfer lease");
    assert_eq!(lease2.epoch, 2);

    let mut dec_v2 = dec_v1.clone();
    dec_v2.supersedes = Some(dec_v1.content_digest().unwrap());
    dec_v2.recorded_at_ns += 1_000_000_000;
    dec_v2
        .rationale
        .push_str(" Superseded after registering additional prior-quarter MD&A HTML exhibits.");

    let stale_batch = make_batch(
        lease1.epoch,
        2,
        h1,
        vec![DeltaOp::new(
            dec_v2.ledger_delta_key(),
            DeltaKind::Supersede,
            dec_v2.to_bytes().unwrap(),
        )],
        "bd-058/stale-supersede",
        dec_v2.content_digest().unwrap(),
    );
    let err = cell
        .commit_with_lease(&lease1, stale_batch.clone())
        .expect_err("stale lease must refuse");
    assert!(matches!(err, LedgerError::EpochRegression { .. }));
    assert!(matches!(
        cell.admit_received_batch(stale_batch)
            .expect("receiver quarantines split-brain batch"),
        AdmitOutcome::Quarantined(_)
    ));
    assert_eq!(cell.conflicts().len(), 1);

    // Active epoch-2 writer commits INV-003 superseding DecisionRow; original v1 remains immutable at seq=1.
    let valid_v2 = make_batch(
        lease2.epoch,
        2,
        h1,
        vec![DeltaOp::new(
            dec_v2.ledger_delta_key(),
            DeltaKind::Supersede,
            dec_v2.to_bytes().unwrap(),
        )],
        "bd-058/decision-v2",
        dec_v2.content_digest().unwrap(),
    );
    cell.commit_with_lease(&lease2, valid_v2)
        .expect("epoch-2 supersession commits");
    assert_eq!(cell.batches().len(), 3);
    assert_eq!(
        DecisionRow::from_bytes(&cell.batches()[1].deltas[0].payload).unwrap(),
        dec_v1
    );
    let committed_v2 = DecisionRow::from_bytes(&cell.batches()[2].deltas[0].payload).unwrap();
    assert_eq!(
        committed_v2.supersedes,
        Some(dec_v1.content_digest().unwrap())
    );
}
