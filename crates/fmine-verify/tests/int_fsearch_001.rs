//! `INT-FSEARCH-001` (`BD-262`, plan §27.4 & §31.1–§31.2) end-to-end verification of the
//! physically wall-isolated `fsqlite` FTS5 fallback (`fmine-projection::search::WallSearchStore`)
//! and workspace closure hygiene (zero `ort`, `fastembed`, or `tantivy` crates in `Cargo.lock`).

#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::RefusalCode;
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V1, GENESIS_PREV_HASH};
use fmine_ledger::cell::CellLease;
use fmine_ledger::l0::L0Ledger;
use fmine_projection::projection::{Projection, Projector};
use fmine_projection::search::{
    SearchDocSpec, WallIndexState, WallSearchStore, doc_key, encode_doc,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn commit_docs(
    ledger: &mut L0Ledger,
    lease: &CellLease,
    seq: u64,
    prev_hash: Digest32,
    docs: &[(&SearchDocSpec, DeltaKind)],
) -> Digest32 {
    let mut deltas: Vec<DeltaOp> = docs
        .iter()
        .map(|(d, k)| DeltaOp::new(doc_key(&d.doc_id), *k, encode_doc(d)))
        .collect();
    deltas.sort_by(|a, b| a.key.cmp(&b.key));
    let batch = DeltaBatch {
        format_version: FMT_LEDGER_V1,
        cell_id: lease.cell_id.clone(),
        epoch: lease.epoch,
        seq,
        prev_hash,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: lease.cell_id.clone(),
            ledger_epoch: lease.epoch,
            commit_sequence: seq,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: sha256(format!("int-fsearch-001:{seq}:{}", docs.len()).as_bytes()),
        },
        deltas,
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    };
    ledger.commit(lease, batch).expect("commit docs batch")
}

#[test]
fn test_int_fsearch_001_physical_wall_isolation_non_interference_and_closure_hygiene() {
    // -------------------------------------------------------------------------
    // 1. Closure hygiene (plan §27.4 & L-5): zero ort, fastembed, or tantivy in Cargo.lock.
    // -------------------------------------------------------------------------
    let lock_text =
        std::fs::read_to_string(workspace_root().join("Cargo.lock")).expect("read Cargo.lock");
    for banned in [
        "name = \"ort\"",
        "name = \"fastembed\"",
        "name = \"tantivy\"",
    ] {
        assert!(
            !lock_text.contains(banned),
            "banned dependency {banned} must not appear in Cargo.lock"
        );
    }

    // -------------------------------------------------------------------------
    // 2. Physical on-disk wall isolation: separate SQLite FTS5 file per Confidentiality scope
    // -------------------------------------------------------------------------
    let tmp_guard = TempDirGuard(
        std::env::temp_dir().join(format!("fmine_int_fsearch_001_{}", std::process::id())),
    );
    let tmp = &tmp_guard.0;
    let _ = std::fs::remove_dir_all(tmp);
    std::fs::create_dir_all(tmp).expect("create temp dir");

    let reg = LabelRegistry::new(["ngm", "pv", "kibali"], ["W-fourmile", "W-reko"]).unwrap();
    let pub_scope = Confidentiality::public();
    let internal_scope = Confidentiality::internal();
    let ngm_scope = Confidentiality::venture(reg.venture("ngm").unwrap());
    let pv_scope = Confidentiality::venture(reg.venture("pv").unwrap());
    let fourmile_scope = Confidentiality::mnpi(reg.wall("W-fourmile").unwrap());
    let ngm_fourmile = ngm_scope.join(&fourmile_scope);

    let mut ledger = L0Ledger::new();
    let lease = ledger
        .create_cell("CELL-SEARCH", "steward-m1")
        .expect("create cell");

    // Batch 0: 50 public filings docs containing "refractory" & "autoclave".
    let mut b0_docs = Vec::new();
    for i in 0..50 {
        b0_docs.push(SearchDocSpec {
            doc_id: format!("pub-{i:03}"),
            scope: pub_scope.clone(),
            title: format!("Public Technical Filing {i}"),
            body: format!("gold refractory autoclave recovery report batch {i}"),
            deleted: false,
        });
    }
    let b0_refs: Vec<(&SearchDocSpec, DeltaKind)> =
        b0_docs.iter().map(|d| (d, DeltaKind::Put)).collect();
    let h0 = commit_docs(&mut ledger, &lease, 0, GENESIS_PREV_HASH, &b0_refs);

    let store_dir = tmp.join("wall_search");
    let store = WallSearchStore::open(&store_dir, reg.clone())
        .expect("open WallSearchStore")
        .with_max_rows_per_wall(150);
    let mut proj = Projection::open(store).expect("open Projection");
    proj.catch_up_with(&ledger, "CELL-SEARCH")
        .expect("catch_up batch 0");

    // Record exact Public baseline BEFORE any MNPI/venture documents exist.
    let baseline_pub = proj
        .projector()
        .search(&pub_scope, "refractory")
        .expect("baseline public search");
    assert_eq!(baseline_pub.hits.len(), 50);
    assert_eq!(
        baseline_pub.walls_queried,
        BTreeSet::from(["Public".to_string()])
    );

    // Batch 1: add 100 Venture(ngm) docs, 50 Venture(pv) docs, 160 Mnpi(W-fourmile) docs (deliberately
    // overflowing W-fourmile's 150-row cap!), and 25 Venture(ngm)+Mnpi(W-fourmile) composite docs,
    // all containing unique canary tokens AND the shared token "refractory".
    let mut b1_docs = Vec::new();
    for i in 0..100 {
        b1_docs.push(SearchDocSpec {
            doc_id: format!("ngm-{i:03}"),
            scope: ngm_scope.clone(),
            title: format!("NGM Internal Memo {i}"),
            body: format!("CANARY_NGM_SECRET refractory autoclave ore blend {i}"),
            deleted: false,
        });
    }
    for i in 0..50 {
        b1_docs.push(SearchDocSpec {
            doc_id: format!("pv-{i:03}"),
            scope: pv_scope.clone(),
            title: format!("Pueblo Viejo Ops {i}"),
            body: format!("CANARY_PV_SECRET refractory lime consumption {i}"),
            deleted: false,
        });
    }
    for i in 0..160 {
        b1_docs.push(SearchDocSpec {
            doc_id: format!("fm-{i:03}"),
            scope: fourmile_scope.clone(),
            title: format!("Fourmile Embargoed Core {i}"),
            body: format!("CANARY_FOURMILE_MNPI refractory highgrade intercept {i}"),
            deleted: false,
        });
    }
    for i in 0..25 {
        b1_docs.push(SearchDocSpec {
            doc_id: format!("combo-{i:03}"),
            scope: ngm_fourmile.clone(),
            title: format!("NGM Fourmile Joint Study {i}"),
            body: format!("CANARY_COMBO_SECRET refractory joint valuation {i}"),
            deleted: false,
        });
    }
    let b1_refs: Vec<(&SearchDocSpec, DeltaKind)> =
        b1_docs.iter().map(|d| (d, DeltaKind::Put)).collect();
    let h1 = commit_docs(&mut ledger, &lease, 1, h0, &b1_refs);
    proj.catch_up_with(&ledger, "CELL-SEARCH")
        .expect("catch_up batch 1");

    // -------------------------------------------------------------------------
    // 3. Physical disk-file isolation proof: wall_<Public>.db contains ZERO secret bytes!
    // -------------------------------------------------------------------------
    let pub_db_path = proj
        .projector()
        .wall_db_path(&pub_scope)
        .expect("public wall db path");
    let ngm_db_path = proj
        .projector()
        .wall_db_path(&ngm_scope)
        .expect("ngm wall db path");
    let fm_db_path = proj
        .projector()
        .wall_db_path(&fourmile_scope)
        .expect("fourmile wall db path");
    assert_ne!(pub_db_path, ngm_db_path);
    assert_ne!(pub_db_path, fm_db_path);
    assert_ne!(ngm_db_path, fm_db_path);

    let pub_raw_bytes = std::fs::read(&pub_db_path).expect("read public wall db bytes");
    for canary in [
        b"CANARY_NGM_SECRET".as_slice(),
        b"CANARY_PV_SECRET".as_slice(),
        b"CANARY_FOURMILE_MNPI".as_slice(),
        b"CANARY_COMBO_SECRET".as_slice(),
    ] {
        assert!(
            !pub_raw_bytes.windows(canary.len()).any(|w| w == canary),
            "Public wall DB file MUST NOT contain any cross-wall canary bytes!"
        );
    }

    // -------------------------------------------------------------------------
    // 4. PO-SEC-1 differential non-interference & product-lattice checks
    // -------------------------------------------------------------------------
    let after_pub = proj
        .projector()
        .search(&pub_scope, "refractory")
        .expect("public search after MNPI ingest");
    assert_eq!(
        after_pub, baseline_pub,
        "PO-SEC-1: Public search results, walls_queried, and BLAKE3 digest MUST be bit-identical"
    );

    // Public searching for an MNPI canary yields 0 hits without touching MNPI wall.
    let pub_canary = proj
        .projector()
        .search(&pub_scope, "CANARY_FOURMILE_MNPI")
        .expect("public canary search");
    assert!(pub_canary.hits.is_empty());
    assert_eq!(
        pub_canary.walls_queried,
        BTreeSet::from(["Public".to_string()])
    );

    // NGM clearance sees Public (50) + Venture(ngm) (100) = 150 hits; zero PV, zero Fourmile, zero combo.
    let ngm_hits = proj
        .projector()
        .search(&ngm_scope, "refractory")
        .expect("ngm search");
    assert_eq!(ngm_hits.hits.len(), 150);
    assert_eq!(
        ngm_hits.walls_queried,
        BTreeSet::from(["Public".to_string(), "Venture(ngm)".to_string()])
    );

    // Explicit cross-wall scope requests refuse with exact FMINE-REF-301 / FMINE-REF-302.
    assert_eq!(
        proj.projector()
            .search_in_scope(&ngm_scope, &fourmile_scope, "refractory")
            .unwrap_err()
            .to_refusal()
            .code,
        RefusalCode::MnpiWall301.as_str()
    );
    assert_eq!(
        proj.projector()
            .search_in_scope(&ngm_scope, &pv_scope, "refractory")
            .unwrap_err()
            .to_refusal()
            .code,
        RefusalCode::VentureWall302.as_str()
    );
    assert_eq!(
        proj.projector()
            .search_in_scope(&internal_scope, &ngm_scope, "refractory")
            .unwrap_err()
            .to_refusal()
            .code,
        RefusalCode::VentureWall302.as_str()
    );

    // Per-wall overflow isolation: Mnpi(W-fourmile) (160 > 150) is Withheld while all others stay Current!
    let states = proj.projector().wall_states();
    assert_eq!(states.get("Public"), Some(&WallIndexState::Current));
    assert_eq!(states.get("Venture(ngm)"), Some(&WallIndexState::Current));
    assert_eq!(states.get("Venture(pv)"), Some(&WallIndexState::Current));
    assert_eq!(
        states.get("Venture(ngm)+Mnpi(W-fourmile)"),
        Some(&WallIndexState::Current)
    );
    assert!(matches!(
        states.get("Mnpi(W-fourmile)"),
        Some(WallIndexState::Withheld(_))
    ));
    assert_eq!(
        proj.projector()
            .search(&fourmile_scope, "refractory")
            .unwrap_err()
            .to_refusal()
            .code,
        RefusalCode::StaleAnchor502.as_str()
    );

    // -------------------------------------------------------------------------
    // 5. Reopen from disk + rebuild_wall_index recovery + Projection::rebuild parity
    // -------------------------------------------------------------------------
    drop(proj);
    let reopened_store = WallSearchStore::open(&store_dir, reg.clone())
        .expect("reopen WallSearchStore from disk")
        .with_max_rows_per_wall(200);
    let reopened = Projection::open(reopened_store).expect("reopen Projection");
    assert_eq!(
        reopened
            .projector()
            .search(&ngm_scope, "refractory")
            .unwrap()
            .digest,
        ngm_hits.digest
    );

    // Raising the per-wall cap and calling rebuild_wall_index restores Mnpi(W-fourmile) to Current!
    let mut inner = reopened.into_projector();
    let rebuilt_state = inner
        .rebuild_wall_index(&fourmile_scope)
        .expect("rebuild fourmile index");
    assert_eq!(rebuilt_state, WallIndexState::Current);
    let fm_hits = inner
        .search(&fourmile_scope, "CANARY_FOURMILE_MNPI")
        .expect("fourmile search after rebuild");
    assert_eq!(fm_hits.hits.len(), 160);

    // Full certified Projection::rebuild into a fresh in-memory store matches bit-for-bit!
    let rebuilt_proj = Projection::rebuild(
        &ledger,
        WallSearchStore::open_in_memory(reg.clone())
            .unwrap()
            .with_max_rows_per_wall(200),
    )
    .expect("Projection::rebuild");
    assert_eq!(
        rebuilt_proj
            .projector()
            .search(&ngm_scope, "refractory")
            .unwrap()
            .digest,
        ngm_hits.digest
    );
    assert_eq!(
        rebuilt_proj
            .projector()
            .search(&fourmile_scope, "CANARY_FOURMILE_MNPI")
            .unwrap()
            .digest,
        fm_hits.digest
    );

    // Negative control: corrupt payload rolls back cleanly and never advances high-water mark.
    let marks_before = inner.stored_marks().unwrap();
    let corrupt_batch = DeltaBatch {
        format_version: FMT_LEDGER_V1,
        cell_id: "CELL-SEARCH".to_string(),
        epoch: lease.epoch,
        seq: 2,
        prev_hash: h1,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: "CELL-SEARCH".to_string(),
            ledger_epoch: lease.epoch,
            commit_sequence: 2,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: sha256(b"corrupt-search"),
        },
        deltas: vec![DeltaOp::new(
            doc_key("corrupt-doc"),
            DeltaKind::Put,
            b"BAD-SRCD-FRAME".to_vec(),
        )],
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    };
    let bad_err = inner
        .apply(
            &corrupt_batch,
            &fmine_projection::mark::HighWaterMark {
                applied: 3,
                head: sha256(b"bad-head"),
            },
        )
        .expect_err("corrupt doc payload must fail apply");
    assert_eq!(
        bad_err.to_refusal().code,
        RefusalCode::InputMissingOrUnreadable506.as_str()
    );
    assert_eq!(inner.stored_marks().unwrap(), marks_before);

    // Measure 50 warm wall-scoped FTS5 queries across 385 total docs / 5 walls.
    let mut times_us = Vec::with_capacity(50);
    for _ in 0..50 {
        let t0 = Instant::now();
        let res = inner.search(&ngm_fourmile, "refractory").unwrap();
        times_us.push(t0.elapsed().as_nanos() as f64 / 1_000.0);
        // Public (50) + Venture(ngm) (100) + Mnpi(W-fourmile) (160) + combo (25) = 335 hits (excludes 50 PV hits!)
        assert_eq!(res.hits.len(), 335);
    }
    times_us.sort_by(|a, b| a.total_cmp(b));
    println!(
        "INT-FSEARCH-001 bench docs=385 walls=5 cleared_hits=335 p50_us={:.1} p99_us={:.1} pub_digest={} ngm_digest={}",
        times_us[25],
        times_us[49],
        baseline_pub.digest.to_hex(),
        ngm_hits.digest.to_hex(),
    );
}
