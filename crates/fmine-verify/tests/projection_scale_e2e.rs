//! End-to-end scale, compaction equivalence, cross-wall non-interference, and real OS subprocess
//! `SIGKILL` `ShardedDrillStore` crash-recovery verification (`NB-20.4`, `bd-87xv.4`).
//!
//! Strictly separates §33.1 claim classes:
//! - `Claim: Performance` + `Known answers`: 1,000,000 low-vocabulary intervals (4 repeated
//!   lithology words — exact `fsqlite 0.5.1` FTS5 crash reproducer) ingested in bounded RAM via
//!   `WallPostingIndex` (`FMT-POSTIDX-1`) with bit-identical Merkle root and measured p50/p95/p99
//!   query latency (`<= 50 ms`).
//! - `Claim: Known answers`: 500 seeded update/supersede batches + compaction equivalence against
//!   fresh rebuilds (`index_garbage == 0`).
//! - `INV-007` + `INV-016` + `PO-CORE-5`: 1,000 cross-wall queries proving bit-identical `Public`
//!   BM25 scores & hit counts against a clearance-purged store, plus bitemporal `as_of_decision`
//!   lookahead refusal (`FMINE-REF-108`) and fail-closed `ResultEmbargo` (`FMINE-REF-301`).
//! - Real OS subprocess `SIGKILL` on a 3-shard `ShardedDrillStore` writing across 3 rotated
//!   `FMT-SEG-1` segments, verifying fail-closed `ShardsApart` refusal if split mid-commit and
//!   clean `catch_up_segments` convergence with zero cross-shard divergence.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_drill::records::{
    Alteration, AssayMethod, AssayResult, AssayValue, CertificateRef, Collar, CustodyEvent,
    Dispatch, DrillRecord, EmbargoStatus, HoleType, Interval, Logger, Orientation, Position,
    PositionMethod, QaqcRegime, Recovery, RecoveryMethod, ResultEmbargo, RunDirection, Sample,
    SampleType, Survey, SurveyInstrument,
};
use fmine_drill::store::{Change, commit};
use fmine_ledger::batch::GENESIS_PREV_HASH;
use fmine_ledger::l0::L0Ledger;
use fmine_ledger::segment::SegmentWriter;
use fmine_projection::catchup::catch_up_segments;
use fmine_projection::compact::compact_drill_store_shadow;
use fmine_projection::drill::boxes::Box3;
use fmine_projection::drill::sharded::ShardedDrillStore;
use fmine_projection::drill::{DrillStore, DrillStoreError};
use fmine_projection::drill_tables::DrillSubTableStore;
use fmine_projection::posting_index::WallPostingIndex;
use fmine_projection::projection::{Projection, Projector};
use fmine_units::Qty;

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine_proj_nb20_4_{tag}_{}_{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Deterministic SplitMix64 generator for reproducible seeded workloads.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % (n as u64)) as usize
    }
}

struct JsonlRow<'a> {
    phase: &'a str,
    rows: u64,
    wall: &'a str,
    garbage_before: u64,
    garbage_after: u64,
    p99_ms: f64,
    digest: &'a str,
    verdict: &'a str,
}

fn emit_jsonl(r: &JsonlRow<'_>) {
    println!(
        "{{\"phase\":\"{}\",\"rows\":{},\"wall\":\"{}\",\"garbage_before\":{},\"garbage_after\":{},\"p99_ms\":{:.3},\"digest\":\"{}\",\"verdict\":\"{}\"}}",
        r.phase, r.rows, r.wall, r.garbage_before, r.garbage_after, r.p99_ms, r.digest, r.verdict
    );
}

fn make_collar(hole_id: &str, easting: f64) -> Collar {
    Collar {
        hole_id: hole_id.to_string(),
        hole_type: HoleType::Diamond,
        program: "2026-e2e".to_string(),
        planned: None,
        actual: Some(Position {
            crs: "EPSG:32735".to_string(),
            easting_m: Qty::new(easting),
            northing_m: Qty::new(8_652_100.0),
            elevation_m: Qty::new(1_300.0),
            method: PositionMethod::DifferentialGnss,
            sigma_horizontal_m: Qty::new(0.05),
            sigma_vertical_m: Qty::new(0.10),
        }),
    }
}

fn make_survey(hole_id: &str, depth_mm: u64, idx: usize) -> Survey {
    Survey {
        survey_id: format!("{hole_id}-S{idx}"),
        hole_id: hole_id.to_string(),
        depth_mm,
        instrument: SurveyInstrument::Gyro,
        orientation: Some(Orientation {
            azimuth_deg: Qty::new(85.0),
            dip_deg: Qty::new(-70.0),
            sigma_azimuth_deg: Qty::new(0.5),
            sigma_dip_deg: Qty::new(0.25),
        }),
        magnetic_interference: false,
        run: RunDirection::Out,
    }
}

fn make_interval(id: &str, hole_id: &str, from_mm: u64, to_mm: u64, lith: &str) -> Interval {
    Interval {
        interval_id: id.to_string(),
        hole_id: hole_id.to_string(),
        from_mm,
        to_mm,
        recovery: Some(Recovery {
            percent: Qty::new(98.0),
            method: RecoveryMethod::Length,
        }),
        lithology: lith.to_string(),
        alteration: Some(Alteration {
            kind: "chlorite".to_string(),
            intensity: "moderate".to_string(),
        }),
        mineralization: "pyrite veins".to_string(),
        weathering: "fresh".to_string(),
        logger: Logger::Human {
            logger_id: "geo-e2e".to_string(),
        },
    }
}

/// Unit helper verifying seeded supersede-batch generator determinism before running the 500-batch
/// compaction property test.
#[test]
fn unit_seeded_supersede_batch_generator_is_deterministic() {
    let gen_seq = |seed: u64| -> Vec<(u32, bool)> {
        let mut rng = Rng(seed);
        (0..64)
            .map(|_| (rng.below(1_000) as u32, rng.below(3) == 0))
            .collect()
    };
    assert_eq!(gen_seq(0x2040_BEEF), gen_seq(0x2040_BEEF));
    assert_ne!(gen_seq(0x2040_BEEF), gen_seq(0x2040_CAFE));
}

/// `Claim: Performance` + `Known answers` (kept strictly distinct per §33.1):
/// Ingests `1,000,000` synthetic drillhole intervals sharing ONLY 4 repeated lithology words
/// (`"basalt quartz pyrite chlorite"` — the exact input that crashes `fsqlite 0.5.1` FTS5 between
/// `10^5` and `2.5×10^5` rows), verifies bit-identical Merkle root across runs/reopen, exact
/// recall, INV-002 all-false flags, and p99 query latency `<= 50 ms`.
#[test]
fn low_vocab_one_million_scale_ingest_parity_and_p99_latency() {
    const TOTAL_ROWS: u32 = 1_000_000;
    const FLUSH_CHUNK: usize = 100_000;
    const FOUR_WORD_LITHOLOGY: &str = "basalt quartz pyrite chlorite";

    let dir_a = TempDir::new("scale_1m_a");
    let pub_scope = Confidentiality::public();

    let ingest_t0 = Instant::now();
    let mut idx_a =
        WallPostingIndex::open(dir_a.path(), &pub_scope, FLUSH_CHUNK).expect("open 1M wall A");
    for doc_id in 0..TOTAL_ROWS {
        idx_a
            .ingest_doc(doc_id, FOUR_WORD_LITHOLOGY)
            .expect("ingest 1M low-vocab row");
    }
    idx_a.flush().expect("flush 1M runs");
    let ingest_ms = ingest_t0.elapsed().as_secs_f64() * 1_000.0;

    assert_eq!(idx_a.live_docs(), u64::from(TOTAL_ROWS));
    assert_eq!(idx_a.garbage_docs(), 0);
    assert_eq!(idx_a.active_run_count(), 10);
    assert_eq!(idx_a.count_term("basalt"), u64::from(TOTAL_ROWS));
    assert_eq!(idx_a.count_term("quartz"), u64::from(TOTAL_ROWS));
    assert_eq!(idx_a.count_term("pyrite"), u64::from(TOTAL_ROWS));
    assert_eq!(idx_a.count_term("chlorite"), u64::from(TOTAL_ROWS));
    assert_eq!(idx_a.count_term("unseen_term"), 0);

    // Reopen from disk and verify bit-identical Merkle root.
    let reopened =
        WallPostingIndex::open(dir_a.path(), &pub_scope, FLUSH_CHUNK).expect("reopen 1M wall A");
    assert_eq!(reopened.wall_merkle_root(), idx_a.wall_merkle_root());

    // Re-ingest same stream into an independent directory B and verify bit-identical Merkle root.
    let dir_b = TempDir::new("scale_1m_b");
    let mut idx_b =
        WallPostingIndex::open(dir_b.path(), &pub_scope, FLUSH_CHUNK).expect("open 1M wall B");
    for doc_id in 0..TOTAL_ROWS {
        idx_b
            .ingest_doc(doc_id, FOUR_WORD_LITHOLOGY)
            .expect("ingest B");
    }
    idx_b.flush().expect("flush B");
    assert_eq!(
        idx_a.wall_merkle_root(),
        idx_b.wall_merkle_root(),
        "Merkle root must be bit-identical across independent 1M ingests"
    );

    // Measure 100 conjunctive queries over the 1,000,000-row index (Performance claim: seed=fixed,
    // arch=std::env::consts::ARCH, os=std::env::consts::OS).
    let queries = [
        "basalt chlorite",
        "quartz pyrite",
        "basalt quartz pyrite chlorite",
        "pyrite basalt",
    ];
    let mut latencies_ms = Vec::with_capacity(100);
    for i in 0..100usize {
        let q = queries[i % queries.len()];
        let qt0 = Instant::now();
        let resp = reopened.search_and(q, 20);
        let dt_ms = qt0.elapsed().as_secs_f64() * 1_000.0;
        latencies_ms.push(dt_ms);
        assert_eq!(resp.total_hits(), u64::from(TOTAL_ROWS));
        assert_eq!(resp.hits().len(), 20);
        assert_eq!(resp.hits()[0].doc_id, 0);
        assert_eq!(resp.hits()[19].doc_id, 19);
        assert!(!resp.reserve_disclosure_claim());
        assert!(!resp.execution_authorized());
        assert!(!resp.geotechnical_signoff());
        assert!(!resp.regulatory_compliance_claim());
    }
    latencies_ms.sort_by(f64::total_cmp);
    let p50 = latencies_ms[50];
    let p95 = latencies_ms[95];
    let p99 = latencies_ms[99];
    println!(
        "{{\"perf_claim\":\"1m_low_vocab_wall_posting\",\"arch\":\"{}\",\"os\":\"{}\",\"rows\":{},\"ingest_ms\":{:.2},\"p50_ms\":{:.3},\"p95_ms\":{:.3},\"p99_ms\":{:.3}}}",
        std::env::consts::ARCH,
        std::env::consts::OS,
        TOTAL_ROWS,
        ingest_ms,
        p50,
        p95,
        p99
    );
    let digest_hex = reopened.wall_merkle_root().to_hex();
    emit_jsonl(&JsonlRow {
        phase: "scale_1m_low_vocab",
        rows: u64::from(TOTAL_ROWS),
        wall: "public",
        garbage_before: 0,
        garbage_after: 0,
        p99_ms: p99,
        digest: &digest_hex,
        verdict: if p99 <= 50.0 { "PASS" } else { "FAIL" },
    });
    assert!(
        p99 <= 50.0,
        "1M low-vocab p99 query latency {p99:.3} ms exceeded 50 ms target"
    );
}

/// `Claim: Known answers`:
/// Runs 500 seeded batches of inserts + superseding updates/deletes creating high garbage ratio,
/// runs shadow-swap compaction on both `WallPostingIndex` and `DrillStore`, asserts `garbage == 0`,
/// and verifies 100% bit-identical results vs clean from-scratch rebuilds.
#[test]
fn compaction_equivalence_500_batches_property_test() {
    let dir = TempDir::new("compact_500");
    let pub_scope = Confidentiality::public();
    let vocab = [
        "basalt", "granite", "schist", "diorite", "pyrite", "quartz", "chlorite", "sericite",
    ];
    let mut rng = Rng(0x500B_A7C4_2040);

    // 1. 500 seeded batches of inserts + superseding tombstones on WallPostingIndex
    //    (flush threshold 40 ensures >1,000 superseded versions land in immutable runs before compaction).
    let mut live_idx =
        WallPostingIndex::open(dir.path().join("live"), &pub_scope, 40).expect("open live wall");
    // Ground truth map: logical key -> (current doc_id, body).
    let mut truth: BTreeMap<u32, (u32, String)> = BTreeMap::new();
    let mut next_doc_id = 1u32;

    for _batch in 0..500usize {
        for _op in 0..4usize {
            let logical_key = rng.below(300) as u32;
            let delete = rng.below(5) == 0;
            if let Some((old_id, _)) = truth.remove(&logical_key) {
                live_idx.tombstone(old_id);
            }
            if !delete {
                let w1 = vocab[rng.below(vocab.len())];
                let w2 = vocab[rng.below(vocab.len())];
                let w3 = vocab[rng.below(vocab.len())];
                let body = format!("{w1} {w2} {w3}");
                let doc_id = next_doc_id;
                next_doc_id += 1;
                live_idx.ingest_doc(doc_id, &body).expect("ingest doc");
                truth.insert(logical_key, (doc_id, body));
            }
        }
    }
    live_idx.flush().expect("flush 500 batches");
    assert_eq!(
        live_idx.live_docs(),
        truth.len() as u64,
        "live_docs must equal exact ground truth even before compaction"
    );
    let garbage_before = live_idx.garbage_docs();
    assert!(
        garbage_before > 500,
        "expected substantial garbage before compaction, got {garbage_before}"
    );
    assert!(live_idx.index_garbage_ratio() > 0.5);

    let t0 = Instant::now();
    let report = live_idx.compact().expect("compact 500 batches");
    let compact_ms = t0.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(report.garbage_after, 0);
    assert_eq!(live_idx.garbage_docs(), 0);
    assert_eq!(live_idx.live_docs(), truth.len() as u64);

    // Build clean reference index from ground-truth live docs alone.
    let mut clean_idx =
        WallPostingIndex::open(dir.path().join("clean"), &pub_scope, 10_000).expect("open clean");
    for &(doc_id, ref body) in truth.values() {
        clean_idx.ingest_doc(doc_id, body).expect("ingest clean");
    }
    clean_idx.flush().expect("flush clean");

    for w1 in vocab {
        for w2 in vocab {
            let q = format!("{w1} {w2}");
            let got = live_idx.search_and(&q, 50);
            let want = clean_idx.search_and(&q, 50);
            assert_eq!(
                got.total_hits(),
                want.total_hits(),
                "hit count parity for '{q}'"
            );
            assert_eq!(got.hits(), want.hits(), "bit-identical BM25 hits for '{q}'");
        }
    }

    // 2. On-disk DrillStore shadow-swap compaction equivalence against clean ledger rebuild.
    let cell = "CELL-SITE(compact-500)";
    let mut ledger = L0Ledger::new();
    let lease = ledger.create_cell(cell, "node-1").expect("create cell");
    let mut seed_changes = Vec::new();
    for h in 0..4usize {
        let hid = format!("H{h}");
        seed_changes.push(Change::Put(DrillRecord::Collar(make_collar(
            &hid,
            421_000.0 + (h as f64) * 40.0,
        ))));
        seed_changes.push(Change::Put(DrillRecord::Survey(make_survey(&hid, 0, 0))));
        seed_changes.push(Change::Put(DrillRecord::Survey(make_survey(
            &hid, 40_000, 1,
        ))));
        for i in 0..3usize {
            seed_changes.push(Change::Put(DrillRecord::Interval(make_interval(
                &format!("IV-{h}-{i}"),
                &hid,
                (i as u64) * 5_000,
                ((i + 1) as u64) * 5_000,
                "BASALT",
            ))));
        }
    }
    commit(&mut ledger, &lease, &seed_changes).expect("seed drill");
    for round in 0..24u64 {
        let h = (round % 4) as usize;
        let hid = format!("H{h}");
        let lith = vocab[(round as usize) % vocab.len()].to_ascii_uppercase();
        commit(
            &mut ledger,
            &lease,
            &[
                Change::Supersede {
                    record: DrillRecord::Collar(make_collar(
                        &hid,
                        421_000.0 + (h as f64) * 40.0 + (round as f64) * 0.25,
                    )),
                    reason: format!("move-{round}"),
                },
                Change::Supersede {
                    record: DrillRecord::Interval(make_interval(
                        &format!("IV-{h}-0"),
                        &hid,
                        0,
                        5_000,
                        &lith,
                    )),
                    reason: format!("relog-{round}"),
                },
            ],
        )
        .expect("update drill");
    }

    let live_db = dir.path().join("drill_live.db");
    let shadow_dir = dir.path().join("drill_shadow");
    let mut live_proj =
        Projection::open(DrillStore::open(&live_db).expect("open live")).expect("proj");
    live_proj
        .catch_up(ledger.batches(cell).expect("batches"))
        .expect("catch up live");
    drop(live_proj);

    let d_metrics = compact_drill_store_shadow(&live_db, &shadow_dir, 1).expect("shadow compact");
    assert!(d_metrics.garbage_before > 0);
    assert_eq!(d_metrics.garbage_after, 0);

    let fresh_db = dir.path().join("drill_fresh.db");
    let mut fresh_proj =
        Projection::open(DrillStore::open(&fresh_db).expect("open fresh")).expect("proj");
    fresh_proj
        .catch_up(ledger.batches(cell).expect("batches"))
        .expect("catch up fresh");
    fresh_proj
        .into_projector()
        .rebuild_indexes()
        .expect("rebuild fresh");

    let comp = DrillStore::open(&live_db).expect("reopen comp");
    let fresh = DrillStore::open(&fresh_db).expect("reopen fresh");
    let qbox = Box3::new(
        [420_900.0, 8_652_000.0, 1_200.0],
        [421_500.0, 8_652_200.0, 1_350.0],
    )
    .expect("box");
    assert_eq!(
        comp.bbox("EPSG:32735", &qbox).unwrap(),
        fresh.bbox("EPSG:32735", &qbox).unwrap()
    );
    assert_eq!(comp.text("BASALT").unwrap(), fresh.text("BASALT").unwrap());
    assert_eq!(comp.intervals().unwrap(), fresh.intervals().unwrap());

    let digest_hex = report.merkle_root.to_hex();
    emit_jsonl(&JsonlRow {
        phase: "compaction_500_batches",
        rows: report.live_docs,
        wall: "public",
        garbage_before,
        garbage_after: report.garbage_after,
        p99_ms: compact_ms,
        digest: &digest_hex,
        verdict: "PASS",
    });
}

/// `INV-007` + `INV-016` + `PO-CORE-5`:
/// Populates 3 distinct confidentiality walls (`Public`, `JV_NGM`, `MNPI_Embargo`) with overlapping
/// terms and runs 1,000 generated queries asserting bit-identical `Public` BM25 scores and hit
/// counts against a clearance-purged `Public`-only copy, plus bitemporal `as_of_decision` and
/// `ResultEmbargo` enforcement.
#[test]
fn cross_wall_1000_queries_non_interference_and_bitemporal_inv016() {
    let dir_multi = TempDir::new("walls_multi");
    let dir_purged = TempDir::new("walls_purged");

    let reg = LabelRegistry::new(["JV-NGM"], ["W-MNPI-EMBARGO"]).expect("labels");
    let pub_scope = Confidentiality::public();
    let jv_scope = Confidentiality::venture(reg.venture("JV-NGM").expect("jv"));
    let mnpi_scope = Confidentiality::mnpi(reg.wall("W-MNPI-EMBARGO").expect("wall"));

    let terms = [
        "gold", "copper", "vein", "quartz", "pyrite", "fault", "breccia", "oxide", "sulfide",
        "skarn",
    ];
    let mut rng = Rng(0x1000_0007_CAFE);

    let mut pub_multi =
        WallPostingIndex::open(dir_multi.path(), &pub_scope, 500).expect("open pub multi");
    let mut pub_purged =
        WallPostingIndex::open(dir_purged.path(), &pub_scope, 500).expect("open pub purged");
    let mut jv_idx = WallPostingIndex::open(dir_multi.path(), &jv_scope, 500).expect("open jv");
    let mut mnpi_idx =
        WallPostingIndex::open(dir_multi.path(), &mnpi_scope, 500).expect("open mnpi");

    // Ingest identical 600 Public documents into both multi-wall and clearance-purged stores.
    for doc_id in 0..600u32 {
        let n_words = 2 + rng.below(4);
        let body: String = (0..n_words)
            .map(|_| terms[rng.below(terms.len())])
            .collect::<Vec<_>>()
            .join(" ");
        pub_multi.ingest_doc(doc_id, &body).expect("pub multi");
        pub_purged.ingest_doc(doc_id, &body).expect("pub purged");
    }
    pub_multi.flush().expect("flush pub multi");
    pub_purged.flush().expect("flush pub purged");

    // Heavy overlapping + secret documents inside JV_NGM and MNPI_Embargo walls ONLY in multi-wall store.
    for doc_id in 0..2_000u32 {
        let t1 = terms[rng.below(terms.len())];
        let t2 = terms[rng.below(terms.len())];
        jv_idx
            .ingest_doc(doc_id, &format!("{t1} {t2} jv_ngm_secret_token"))
            .expect("jv ingest");
        mnpi_idx
            .ingest_doc(doc_id, &format!("{t1} {t2} mnpi_embargo_bonanza"))
            .expect("mnpi ingest");
    }
    jv_idx.flush().expect("flush jv");
    mnpi_idx.flush().expect("flush mnpi");

    // Run 1,000 generated queries asserting BIT-IDENTICAL Public answers (zero IDF/hit leakage!).
    let qt0 = Instant::now();
    for q_idx in 0..1_000usize {
        let query = if q_idx % 10 == 0 {
            "mnpi_embargo_bonanza".to_string()
        } else if q_idx % 10 == 1 {
            "jv_ngm_secret_token".to_string()
        } else if q_idx % 2 == 0 {
            terms[rng.below(terms.len())].to_string()
        } else {
            format!(
                "{} {}",
                terms[rng.below(terms.len())],
                terms[rng.below(terms.len())]
            )
        };
        let r_multi = pub_multi.search_and(&query, 15);
        let r_purged = pub_purged.search_and(&query, 15);
        assert_eq!(
            r_multi.total_hits(),
            r_purged.total_hits(),
            "query #{q_idx} '{query}'"
        );
        assert_eq!(r_multi.wall_merkle_root(), r_purged.wall_merkle_root());
        assert_eq!(r_multi.hits().len(), r_purged.hits().len());
        for (a, b) in r_multi.hits().iter().zip(r_purged.hits()) {
            assert_eq!(a.doc_id, b.doc_id);
            assert_eq!(
                a.score.to_bits(),
                b.score.to_bits(),
                "BM25 score drifted on query #{q_idx} '{query}': {} vs {}",
                a.score,
                b.score
            );
        }
        if query.contains("secret") || query.contains("bonanza") {
            assert_eq!(r_multi.total_hits(), 0);
        }
        assert!(!r_multi.reserve_disclosure_claim());
        assert!(!r_multi.execution_authorized());
        assert!(!r_multi.geotechnical_signoff());
        assert!(!r_multi.regulatory_compliance_claim());
    }
    let elapsed_ms = qt0.elapsed().as_secs_f64() * 1_000.0;

    // Bitemporal INV-016 + ResultEmbargo PO-CORE-5 checks on DrillSubTableStore + DrillStore::hole_records_public.
    let cell = "CELL-SITE(non-interference)";
    let mut ledger = L0Ledger::new();
    let lease = ledger.create_cell(cell, "node-1").expect("create cell");
    commit(
        &mut ledger,
        &lease,
        &[
            Change::Put(DrillRecord::Collar(make_collar("H1", 421_000.0))),
            Change::Put(DrillRecord::Interval(make_interval(
                "IV-1", "H1", 0, 2_000, "QUARTZ",
            ))),
            Change::Put(DrillRecord::Sample(Sample {
                sample_id: "S-1".to_string(),
                interval_ids: vec!["IV-1".to_string()],
                mass_g: Some(Qty::new(1_000.0)),
                sample_type: SampleType::HalfCore,
                splitter: "riffle".to_string(),
                custody: vec![CustodyEvent {
                    at_ns: 100,
                    holder: "shack".to_string(),
                }],
            })),
            Change::Put(DrillRecord::Dispatch(Dispatch {
                dispatch_id: "D-1".to_string(),
                lab: "ALS".to_string(),
                sample_ids: vec!["S-1".to_string()],
                dispatched_at_ns: 120,
            })),
            Change::Put(DrillRecord::AssayResult(AssayResult {
                result_id: "R-POST-CUTOFF".to_string(),
                sample_id: "S-1".to_string(),
                dispatch_id: "D-1".to_string(),
                analyte: "Au".to_string(),
                method: AssayMethod::FireAssayAas,
                value: AssayValue::Measured {
                    mass_fraction: Qty::new(9.5e-6),
                },
                lab: "ALS".to_string(),
                lab_batch: "B1".to_string(),
                certificate: CertificateRef::LimsDirectNoCertificate,
                qaqc_regime: QaqcRegime::Current,
                received_at_ns: 1_000,
            })),
            Change::Put(DrillRecord::ResultEmbargo(ResultEmbargo {
                result_id: "R-POST-CUTOFF".to_string(),
                state: EmbargoStatus::Embargoed {
                    wall_id: "W-MNPI-EMBARGO".to_string(),
                    since_ns: 1_000,
                },
            })),
        ],
    )
    .expect("commit assay");

    let mut sub_proj =
        Projection::open(DrillSubTableStore::open_in_memory().expect("sub")).expect("proj");
    sub_proj
        .catch_up(ledger.batches(cell).expect("batches"))
        .expect("catch up sub");
    // Before availability_time (t=500 < 1000): 0 rows and explicit FMINE-REF-108 refusal.
    let env_500 = sub_proj
        .projector()
        .assays_as_of_decision(cell, Some("H1"), 500, false)
        .expect("query 500");
    assert_eq!(env_500.rows.len(), 0);
    assert_eq!(env_500.excluded_future_count, 1);
    assert_eq!(
        sub_proj
            .projector()
            .assay_at_decision(cell, "R-POST-CUTOFF", 500, false)
            .unwrap_err()
            .code,
        "FMINE-REF-108"
    );
    // Even after availability_time (t=2000), ResultEmbargo keeps it out of public DrillStore & subtables.
    let mut drill_proj =
        Projection::open(DrillStore::open_in_memory().expect("drill")).expect("proj");
    drill_proj
        .catch_up(ledger.batches(cell).expect("batches"))
        .expect("catch up drill");
    let pub_hole = drill_proj
        .projector()
        .hole_records_public(cell, "H1", 2_000)
        .expect("public hole records");
    assert!(
        pub_hole.results.is_empty(),
        "embargoed assay must never appear in hole_records_public"
    );

    let digest_hex = pub_multi.wall_merkle_root().to_hex();
    emit_jsonl(&JsonlRow {
        phase: "cross_wall_1000_queries",
        rows: 1_000,
        wall: "public_vs_jv_mnpi",
        garbage_before: 0,
        garbage_after: 0,
        p99_ms: elapsed_ms / 1_000.0,
        digest: &digest_hex,
        verdict: "PASS",
    });
}

fn write_three_rotated_drill_segments(seg_dir: &Path, cell: &str) -> (Vec<PathBuf>, Digest32) {
    let mut ledger = L0Ledger::new();
    let lease = ledger.create_cell(cell, "node-1").expect("create cell");

    // Batch 0: seed 6 collared holes with 2 surveys each.
    let mut seed = Vec::new();
    for h in 0..6usize {
        let hid = format!("H{h}");
        seed.push(Change::Put(DrillRecord::Collar(make_collar(
            &hid,
            421_000.0 + (h as f64) * 30.0,
        ))));
        seed.push(Change::Put(DrillRecord::Survey(make_survey(&hid, 0, 0))));
        seed.push(Change::Put(DrillRecord::Survey(make_survey(
            &hid, 50_000, 1,
        ))));
    }
    commit(&mut ledger, &lease, &seed).expect("seed collars");

    // Batches 1..24: 23 interval batches across the 6 holes (24 batches total -> 3 rotated segments of 8).
    for b in 1..24usize {
        let h = b % 6;
        let hid = format!("H{h}");
        let from = ((b / 6) as u64) * 5_000;
        let iv = make_interval(
            &format!("IV-{b:03}"),
            &hid,
            from,
            from + 5_000,
            if b % 2 == 0 { "BASALT" } else { "GRANITE" },
        );
        commit(
            &mut ledger,
            &lease,
            &[Change::Put(DrillRecord::Interval(iv))],
        )
        .expect("commit interval");
    }

    let batches = ledger.batches(cell).expect("batches");
    assert_eq!(batches.len(), 24);
    let mut paths = Vec::new();
    let mut prev_head = GENESIS_PREV_HASH;
    let mut prev_peaks: Vec<Digest32> = Vec::new();

    for seg_idx in 0..3usize {
        let path = seg_dir.join(format!("segment_{:04}.seg", seg_idx + 1));
        let first_seq = (seg_idx * 8) as u64;
        let mut w = SegmentWriter::create(&path, cell, first_seq, prev_head, prev_peaks.clone())
            .expect("create seg");
        for batch in &batches[seg_idx * 8..(seg_idx + 1) * 8] {
            w.append(batch).expect("append seg");
        }
        let footer = w.seal().expect("seal seg");
        prev_head = footer.head_hash;
        prev_peaks = footer.mmr_peaks;
        paths.push(path);
    }
    (paths, prev_head)
}

/// Helper entrypoint executed inside a real child OS process that gets terminated by `SIGKILL`
/// mid-stream while committing batches into a 3-shard `ShardedDrillStore`.
#[test]
fn subprocess_sigkill_sharded_child_worker() {
    let Ok(shard_dir_str) = std::env::var("FMINE_SHARD_CRASH_DIR") else {
        return;
    };
    let seg_dir = PathBuf::from(
        std::env::var("FMINE_SHARD_CRASH_SEG_DIR").expect("FMINE_SHARD_CRASH_SEG_DIR"),
    );
    let ready_file =
        PathBuf::from(std::env::var("FMINE_SHARD_CRASH_READY").expect("FMINE_SHARD_CRASH_READY"));
    let shard_dir = PathBuf::from(shard_dir_str);
    let seg_paths = [
        seg_dir.join("segment_0001.seg"),
        seg_dir.join("segment_0002.seg"),
        seg_dir.join("segment_0003.seg"),
    ];

    ShardedDrillStore::with_shards_at(&shard_dir, 3, |store| {
        let mut proj = Projection::open(store).expect("child open sharded proj");
        let mut fed = 0u64;
        for seg_path in &seg_paths {
            let reader = fmine_ledger::segment::SegmentReader::open(seg_path).expect("read seg");
            for batch in &reader.batches {
                let _ = proj.feed(batch).expect("child feed batch");
                fed += 1;
                if fed == 4 {
                    std::fs::write(&ready_file, b"ready").expect("write ready marker");
                }
                // Give the parent's real OS `SIGKILL` a deterministic window mid-stream.
                if fed >= 4 {
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        }
    })
    .expect("child sharded store");
}

/// Real OS subprocess `SIGKILL` crash-recovery E2E on a 3-shard `ShardedDrillStore` over 3 rotated
/// `FMT-SEG-1` segments:
/// - Kills the child mid-stream with real `SIGKILL` (`Child::kill`).
/// - Verifies fail-closed `ShardsApart` (`FMINE-REF-502`) if shards split mid-commit.
/// - Runs `catch_up_segments` across all 3 rotated segments and verifies 100% bit-identical
///   convergence (`holes`, `intervals`, `bbox`, `text`, `stored_marks`) vs a clean 3-shard build.
#[test]
fn subprocess_sigkill_sharded_drill_store_crash_recovery_e2e() {
    let dir = TempDir::new("sigkill_sharded");
    let cell = "CELL-SITE(sigkill-sharded)";
    let seg_dir = dir.path().join("segments");
    let shard_dir = dir.path().join("shards_live");
    let clean_dir = dir.path().join("shards_clean");
    let ready_file = dir.path().join("child.ready");
    std::fs::create_dir_all(&seg_dir).expect("mkdir seg_dir");

    let (seg_paths, expected_head) = write_three_rotated_drill_segments(&seg_dir, cell);

    let exe = std::env::current_exe().expect("current_exe");
    let mut child = Command::new(&exe)
        .args([
            "--exact",
            "subprocess_sigkill_sharded_child_worker",
            "--nocapture",
        ])
        .env("FMINE_SHARD_CRASH_DIR", &shard_dir)
        .env("FMINE_SHARD_CRASH_SEG_DIR", &seg_dir)
        .env("FMINE_SHARD_CRASH_READY", &ready_file)
        .spawn()
        .expect("spawn child sharded worker");

    // Wait up to 10s for the child to commit initial batches across shards, then deliver real SIGKILL.
    let wait_start = Instant::now();
    while !ready_file.exists() && wait_start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        ready_file.exists(),
        "child worker did not reach ready marker within 10s"
    );
    std::thread::sleep(Duration::from_millis(40));
    child.kill().expect("deliver OS SIGKILL to child");
    let status = child.wait().expect("reap killed child");
    assert!(
        !status.success(),
        "child must have been terminated by SIGKILL, got {status:?}"
    );

    // Reopen the 3-shard store after SIGKILL, check fail-closed ShardsApart if split, and catch up
    // across all 3 rotated FMT-SEG-1 segments.
    let qbox = Box3::new(
        [420_900.0, 8_652_000.0, 1_200.0],
        [421_500.0, 8_652_200.0, 1_350.0],
    )
    .expect("box");

    let recover_t0 = Instant::now();
    let recovered = ShardedDrillStore::with_shards_at(&shard_dir, 3, |store| {
        // If SIGKILL landed between shard commits, reads MUST fail closed with ShardsApart (FMINE-REF-502).
        if let Err(err) = store.intervals() {
            assert!(
                matches!(err, DrillStoreError::ShardsApart { .. }),
                "unexpected post-SIGKILL error before catch-up: {err:?}"
            );
            assert_eq!(err.to_refusal().code, "FMINE-REF-502");
        }
        let mut proj = Projection::open(store).expect("reopen sharded proj after SIGKILL");
        let report =
            catch_up_segments(&mut proj, &seg_paths).expect("catch_up_segments after SIGKILL");
        assert_eq!(report.segments_verified, 3);
        assert_eq!(report.final_mark.applied, 24);
        assert_eq!(report.final_mark.head, expected_head);
        let s = proj.projector();
        (
            s.stored_marks().expect("marks"),
            s.holes().expect("holes"),
            s.intervals().expect("intervals"),
            s.bbox("EPSG:32735", &qbox).expect("bbox"),
            s.text("BASALT").expect("text"),
        )
    })
    .expect("post-SIGKILL sharded recovery");
    let recover_ms = recover_t0.elapsed().as_secs_f64() * 1_000.0;

    // Compare against a clean 3-shard store built from scratch from the exact same 3 segments.
    let clean = ShardedDrillStore::with_shards_at(&clean_dir, 3, |store| {
        let mut proj = Projection::open(store).expect("open clean sharded proj");
        let report = catch_up_segments(&mut proj, &seg_paths).expect("clean catch_up_segments");
        assert_eq!(report.final_mark.applied, 24);
        let s = proj.projector();
        (
            s.stored_marks().expect("marks"),
            s.holes().expect("holes"),
            s.intervals().expect("intervals"),
            s.bbox("EPSG:32735", &qbox).expect("bbox"),
            s.text("BASALT").expect("text"),
        )
    })
    .expect("clean sharded reference");

    assert_eq!(recovered.0, clean.0, "post-SIGKILL shard marks diverged");
    assert_eq!(recovered.1, clean.1, "post-SIGKILL holes diverged");
    assert_eq!(recovered.2, clean.2, "post-SIGKILL intervals diverged");
    assert_eq!(recovered.3, clean.3, "post-SIGKILL bbox diverged");
    assert_eq!(recovered.4, clean.4, "post-SIGKILL text diverged");

    let digest = blake3_hash(expected_head.as_bytes()).to_hex();
    emit_jsonl(&JsonlRow {
        phase: "sigkill_sharded_recovery",
        rows: recovered.2.len() as u64,
        wall: "sharded_3x",
        garbage_before: 0,
        garbage_after: 0,
        p99_ms: recover_ms,
        digest: &digest,
        verdict: "PASS",
    });
}
