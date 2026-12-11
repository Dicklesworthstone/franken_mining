//! Unit and integration verification for `NB-20.3` (`bd-87xv.3`):
//! 1. `WallPostingIndex` (Elias–Fano + Roaring `FMT-POSTIDX-1` runs) bounded-RAM low-vocab ingest,
//!    wall-local BM25, generational compaction (`garbage_after == 0`), and `preflight_fts5_capacity`
//!    (`FMINE-REF-503`).
//! 2. Generational shadow-swap compaction (`compact_drill_store_shadow`) zeroing `DrillStore`
//!    R-tree/text garbage with exact relational + bbox + text parity vs clean rebuild.
//! 3. Structured drillhole sub-tables (`DrillSubTableStore`) enforcing `INV-016`
//!    `as_of_decision(availability_time)` (`FMINE-REF-108`) and fail-closed `ResultEmbargo` public
//!    filtering (`PO-CORE-5`, `FMINE-REF-301`).
//! 4. Multi-segment `FMT-SEG-1` catch-up (`catch_up_segments`) across rotated segments with gap,
//!    reordering, and cross-cell splice refusals (`FMINE-REF-505`, exit `8`).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_drill::records::{
    Alteration, AssayMethod, AssayResult, AssayValue, BatchFlag, CertificateRef, Collar,
    CustodyEvent, Dispatch, DrillRecord, EmbargoStatus, HoleType, Interval, LabCertificate, Logger,
    Orientation, Position, PositionMethod, QaqcRegime, Recovery, RecoveryMethod, ResultEmbargo,
    RunDirection, Sample, SampleType, Survey, SurveyInstrument,
};
use fmine_drill::store::{Change, commit};
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2, GENESIS_PREV_HASH};
use fmine_ledger::l0::L0Ledger;
use fmine_ledger::segment::SegmentWriter;
use fmine_projection::catchup::catch_up_segments;
use fmine_projection::compact::compact_drill_store_shadow;
use fmine_projection::drill::DrillStore;
use fmine_projection::drill::boxes::Box3;
use fmine_projection::drill_tables::DrillSubTableStore;
use fmine_projection::posting_index::WallPostingIndex;
use fmine_projection::projection::{Projection, ProjectionError, Projector};
use fmine_projection::search::{TEXT_INDEX_MAX_ROWS, preflight_fts5_capacity};
use fmine_units::Qty;

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine_proj_nb20_3_{tag}_{}_{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn make_collar(hole_id: &str, easting: f64) -> Collar {
    Collar {
        hole_id: hole_id.to_string(),
        hole_type: HoleType::Diamond,
        program: "2026-infill".to_string(),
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
            azimuth_deg: Qty::new(90.0),
            dip_deg: Qty::new(-65.0),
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
            percent: Qty::new(97.0),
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
            logger_id: "geo-01".to_string(),
        },
    }
}

#[test]
fn wall_posting_index_low_vocab_streaming_bm25_and_compaction() {
    let dir = TempDir::new("posting");
    let pub_scope = Confidentiality::public();
    let reg = LabelRegistry::new(Vec::<&str>::new(), ["W-MNPI-01"]).expect("register wall");
    let mnpi_wall = reg.wall("W-MNPI-01").expect("lookup wall");
    let mnpi_scope = Confidentiality::mnpi(mnpi_wall);

    // Pre-flight FTS5 capacity guard refuses > TEXT_INDEX_MAX_ROWS with FMINE-REF-503.
    assert!(preflight_fts5_capacity(TEXT_INDEX_MAX_ROWS, TEXT_INDEX_MAX_ROWS).is_ok());
    let refusal = preflight_fts5_capacity(TEXT_INDEX_MAX_ROWS + 1, TEXT_INDEX_MAX_ROWS)
        .expect_err("must refuse above FTS5 safe ceiling");
    assert_eq!(refusal.code, "FMINE-REF-503");

    // Ingest 40,000 low-vocab rows (exact 4 repeated lithology words) in bounded 10k-doc runs.
    let mut pub_idx = WallPostingIndex::open(dir.path(), &pub_scope, 10_000).expect("open pub");
    let mut mnpi_idx = WallPostingIndex::open(dir.path(), &mnpi_scope, 10_000).expect("open mnpi");
    assert_ne!(
        pub_idx.wall_dir(),
        mnpi_idx.wall_dir(),
        "walls must live in physically isolated directories"
    );

    for doc_id in 0..40_000u32 {
        let body = if doc_id % 10 == 0 {
            "basalt quartz pyrite chlorite"
        } else {
            "basalt quartz pyrite shale"
        };
        pub_idx.ingest_doc(doc_id, body).expect("ingest pub");
    }
    pub_idx.flush().expect("flush pub");
    assert_eq!(pub_idx.active_run_count(), 4);
    assert_eq!(pub_idx.live_docs(), 40_000);
    assert_eq!(pub_idx.count_term("basalt"), 40_000);
    assert_eq!(pub_idx.count_term("chlorite"), 4_000);

    let before_mnpi = pub_idx.search_and("basalt chlorite", 10);
    assert_eq!(before_mnpi.total_hits(), 4_000);
    assert!(!before_mnpi.reserve_disclosure_claim());
    assert!(!before_mnpi.execution_authorized());
    assert!(!before_mnpi.geotechnical_signoff());
    assert!(!before_mnpi.regulatory_compliance_claim());

    // Populate MNPI wall heavily with overlapping terms; Public BM25 scores must be bit-identical.
    for doc_id in 0..15_000u32 {
        mnpi_idx
            .ingest_doc(doc_id, "basalt chlorite bonanza_embargo")
            .expect("ingest mnpi");
    }
    mnpi_idx.flush().expect("flush mnpi");
    let after_mnpi = pub_idx.search_and("basalt chlorite", 10);
    assert_eq!(after_mnpi, before_mnpi, "zero cross-wall IDF/hit leakage");
    assert_eq!(pub_idx.search_and("bonanza_embargo", 10).total_hits(), 0);

    // Tombstone 4,000 docs (all chlorite docs), verify garbage tracking & compaction -> 0 garbage.
    for doc_id in (0..40_000u32).step_by(10) {
        pub_idx.tombstone(doc_id);
    }
    assert_eq!(pub_idx.garbage_docs(), 4_000);
    assert!(pub_idx.index_garbage_ratio() > 0.09);

    let report = pub_idx.compact().expect("compact pub");
    println!("{}", report.to_jsonl());
    assert_eq!(report.garbage_before, 4_000);
    assert_eq!(report.garbage_after, 0);
    assert_eq!(report.live_docs, 36_000);
    assert_eq!(pub_idx.active_run_count(), 1);
    assert_eq!(pub_idx.count_term("chlorite"), 0);
    assert_eq!(pub_idx.count_term("basalt"), 36_000);
    assert!(!report.reserve_disclosure_claim());
    assert!(!report.execution_authorized());
    assert!(!report.geotechnical_signoff());
    assert!(!report.regulatory_compliance_claim());

    // Reopen from disk and verify bit-identical Merkle root and query response.
    let reopened = WallPostingIndex::open(dir.path(), &pub_scope, 10_000).expect("reopen pub");
    assert_eq!(reopened.wall_merkle_root(), pub_idx.wall_merkle_root());
    assert_eq!(
        reopened.search_and("basalt shale", 10),
        pub_idx.search_and("basalt shale", 10)
    );
}

#[test]
fn shadow_swap_compaction_zeroes_drill_store_garbage_with_exact_parity() {
    let dir = TempDir::new("compact");
    let cell = "CELL-SITE(compact)";
    let mut ledger = L0Ledger::new();
    let lease = ledger.create_cell(cell, "node-1").expect("create cell");

    // Seed initial collars, surveys, and 12 intervals.
    let mut initial = Vec::new();
    for h in 0..3 {
        let hid = format!("H{h}");
        initial.push(Change::Put(DrillRecord::Collar(make_collar(
            &hid,
            421_000.0 + (h as f64) * 50.0,
        ))));
        initial.push(Change::Put(DrillRecord::Survey(make_survey(&hid, 0, 0))));
        initial.push(Change::Put(DrillRecord::Survey(make_survey(
            &hid, 50_000, 1,
        ))));
        for i in 0..4 {
            let from = (i as u64) * 5_000;
            initial.push(Change::Put(DrillRecord::Interval(make_interval(
                &format!("IV-{h}-{i}"),
                &hid,
                from,
                from + 5_000,
                "BASALT",
            ))));
        }
    }
    commit(&mut ledger, &lease, &initial).expect("commit initial");

    // Apply 15 supersession batches changing collars & relogging intervals to accumulate index garbage.
    for round in 0..15u64 {
        let h = (round % 3) as usize;
        let hid = format!("H{h}");
        let lith = if round % 2 == 0 { "GRANITE" } else { "DIORITE" };
        let changes = vec![
            Change::Supersede {
                record: DrillRecord::Collar(make_collar(
                    &hid,
                    421_000.0 + (h as f64) * 50.0 + (round as f64) * 0.5,
                )),
                reason: format!("resurvey-{round}"),
            },
            Change::Supersede {
                record: DrillRecord::Interval(make_interval(
                    &format!("IV-{h}-0"),
                    &hid,
                    0,
                    5_000,
                    lith,
                )),
                reason: format!("relog-{round}"),
            },
        ];
        commit(&mut ledger, &lease, &changes).expect("commit update");
    }

    let live_path = dir.path().join("drill.db");
    let shadow_dir = dir.path().join("shadow");
    let mut live_proj =
        Projection::open(DrillStore::open(&live_path).expect("open live")).expect("open proj");
    live_proj
        .catch_up(ledger.batches(cell).expect("batches"))
        .expect("catch up live");
    let garbage_before = live_proj.projector().index_garbage();
    assert!(
        garbage_before.stale_boxes > 0 && garbage_before.stale_texts > 0,
        "expected accumulated stale garbage, got {garbage_before:?}"
    );
    drop(live_proj);

    // Run generational shadow-swap compaction.
    let metrics =
        compact_drill_store_shadow(&live_path, &shadow_dir, 1).expect("shadow swap compact");
    println!("{}", metrics.to_jsonl("public"));
    assert_eq!(metrics.garbage_after, 0);
    assert!(metrics.garbage_before > 0);
    assert_eq!(metrics.index_garbage_ratio_after, 0.0);
    assert!(!metrics.reserve_disclosure_claim());
    assert!(!metrics.execution_authorized());
    assert!(!metrics.geotechnical_signoff());
    assert!(!metrics.regulatory_compliance_claim());

    // Build a clean reference DrillStore from scratch and verify bit-identical parity.
    let fresh_path = dir.path().join("fresh.db");
    let mut fresh_proj =
        Projection::open(DrillStore::open(&fresh_path).expect("open fresh")).expect("open proj");
    fresh_proj
        .catch_up(ledger.batches(cell).expect("batches"))
        .expect("catch up fresh");
    fresh_proj
        .into_projector()
        .rebuild_indexes()
        .expect("rebuild fresh");

    let compacted = DrillStore::open(&live_path).expect("reopen compacted");
    let fresh = DrillStore::open(&fresh_path).expect("reopen fresh");
    assert_eq!(compacted.index_garbage().stale_boxes, 0);
    assert_eq!(compacted.index_garbage().stale_texts, 0);
    assert_eq!(
        compacted.stored_marks().unwrap(),
        fresh.stored_marks().unwrap()
    );
    assert_eq!(compacted.holes().unwrap(), fresh.holes().unwrap());
    assert_eq!(compacted.intervals().unwrap(), fresh.intervals().unwrap());

    let query_box = Box3::new(
        [420_900.0, 8_652_000.0, 1_200.0],
        [421_500.0, 8_652_200.0, 1_350.0],
    )
    .expect("valid box");
    assert_eq!(
        compacted.bbox("EPSG:32735", &query_box).unwrap(),
        fresh.bbox("EPSG:32735", &query_box).unwrap()
    );
    assert_eq!(
        compacted.text("GRANITE").unwrap(),
        fresh.text("GRANITE").unwrap()
    );
}

#[test]
fn structured_subtables_enforce_inv016_as_of_decision_and_result_embargo() {
    let cell = "CELL-SITE(subtables)";
    let mut ledger = L0Ledger::new();
    let lease = ledger.create_cell(cell, "node-1").expect("create cell");

    let cert_sha = blake3_hash(b"cert-pdf-bytes");
    let cert_cas = blake3_hash(b"cert-cas-root");

    let batch1 = vec![
        Change::Put(DrillRecord::Collar(make_collar("H1", 421_000.0))),
        Change::Put(DrillRecord::Interval(make_interval(
            "IV-1", "H1", 0, 2_000, "BASALT",
        ))),
        Change::Put(DrillRecord::Sample(Sample {
            sample_id: "S-1".to_string(),
            interval_ids: vec!["IV-1".to_string()],
            mass_g: Some(Qty::new(1_250.0)),
            sample_type: SampleType::HalfCore,
            splitter: "riffle".to_string(),
            custody: vec![CustodyEvent {
                at_ns: 50,
                holder: "core-shack".to_string(),
            }],
        })),
        Change::Put(DrillRecord::Dispatch(Dispatch {
            dispatch_id: "D-1".to_string(),
            lab: "ALS-Perth".to_string(),
            sample_ids: vec!["S-1".to_string()],
            dispatched_at_ns: 80,
        })),
        Change::Put(DrillRecord::LabCertificate(LabCertificate {
            certificate_id: "CERT-1".to_string(),
            lab: "ALS-Perth".to_string(),
            original_sha256: cert_sha,
            cas_root: cert_cas,
            media_type: "application/pdf".to_string(),
            issued_at_ns: 100,
        })),
        Change::Put(DrillRecord::BatchFlag(BatchFlag {
            flag_id: "FLAG-1".to_string(),
            lab: "ALS-Perth".to_string(),
            lab_batch: "LB-01".to_string(),
            finding: "CRM-OREAS-254 > 2s warning".to_string(),
            flagged_at_ns: 105,
        })),
        // Assay 1: available at t=100, released publicly at t=200.
        Change::Put(DrillRecord::AssayResult(AssayResult {
            result_id: "RES-REL".to_string(),
            sample_id: "S-1".to_string(),
            dispatch_id: "D-1".to_string(),
            analyte: "Au".to_string(),
            method: AssayMethod::FireAssayAas,
            value: AssayValue::Measured {
                mass_fraction: Qty::new(2.5e-6),
            },
            lab: "ALS-Perth".to_string(),
            lab_batch: "LB-01".to_string(),
            certificate: CertificateRef::Certificate {
                certificate_id: "CERT-1".to_string(),
            },
            qaqc_regime: QaqcRegime::Current,
            received_at_ns: 100,
        })),
        // Assay 2: available at t=100, still MNPI embargoed.
        Change::Put(DrillRecord::AssayResult(AssayResult {
            result_id: "RES-EMB".to_string(),
            sample_id: "S-1".to_string(),
            dispatch_id: "D-1".to_string(),
            analyte: "Cu".to_string(),
            method: AssayMethod::FourAcidIcpMs,
            value: AssayValue::Measured {
                mass_fraction: Qty::new(1.5e-2),
            },
            lab: "ALS-Perth".to_string(),
            lab_batch: "LB-01".to_string(),
            certificate: CertificateRef::Certificate {
                certificate_id: "CERT-1".to_string(),
            },
            qaqc_regime: QaqcRegime::Current,
            received_at_ns: 100,
        })),
        // Assay 3: future assay available at t=500 (must NEVER appear at t=150 or t=250!).
        Change::Put(DrillRecord::AssayResult(AssayResult {
            result_id: "RES-FUT".to_string(),
            sample_id: "S-1".to_string(),
            dispatch_id: "D-1".to_string(),
            analyte: "Ag".to_string(),
            method: AssayMethod::FourAcidIcpMs,
            value: AssayValue::Measured {
                mass_fraction: Qty::new(5.0e-5),
            },
            lab: "ALS-Perth".to_string(),
            lab_batch: "LB-01".to_string(),
            certificate: CertificateRef::LimsDirectNoCertificate,
            qaqc_regime: QaqcRegime::Current,
            received_at_ns: 500,
        })),
        Change::Put(DrillRecord::ResultEmbargo(ResultEmbargo {
            result_id: "RES-REL".to_string(),
            state: EmbargoStatus::Embargoed {
                wall_id: "W-DRILL-01".to_string(),
                since_ns: 100,
            },
        })),
        Change::Put(DrillRecord::ResultEmbargo(ResultEmbargo {
            result_id: "RES-EMB".to_string(),
            state: EmbargoStatus::Embargoed {
                wall_id: "W-DRILL-01".to_string(),
                since_ns: 100,
            },
        })),
    ];
    commit(&mut ledger, &lease, &batch1).expect("commit structured");
    // Transition RES-REL from Embargoed -> Released (at t=200) via Supersede per BD-170 law.
    let batch2 = vec![Change::Supersede {
        record: DrillRecord::ResultEmbargo(ResultEmbargo {
            result_id: "RES-REL".to_string(),
            state: EmbargoStatus::Released {
                wall_id: "W-DRILL-01".to_string(),
                since_ns: 100,
                public_ref: "NEWS-2026-01".to_string(),
                released_at_ns: 200,
                released_by_human_id: "H-QP-01".to_string(),
            },
        }),
        reason: "public-release-t200".to_string(),
    }];
    commit(&mut ledger, &lease, &batch2).expect("commit embargo release");

    let mut proj = Projection::open(DrillSubTableStore::open_in_memory().expect("open subtables"))
        .expect("proj");
    proj.catch_up(ledger.batches(cell).expect("batches"))
        .expect("catch up subtables");
    let store = proj.projector();

    assert_eq!(store.samples(cell).unwrap().len(), 1);
    assert_eq!(
        store.samples(cell).unwrap()[0].hole_id.as_deref(),
        Some("H1")
    );
    assert_eq!(store.dispatches(cell).unwrap().len(), 1);
    assert_eq!(store.certificates(cell).unwrap().len(), 1);
    assert_eq!(store.qaqc_flags(cell).unwrap().len(), 1);

    // Internal as_of_decision(t=150): sees RES-REL & RES-EMB, excludes future RES-FUT.
    let internal_150 = store
        .assays_as_of_decision(cell, Some("H1"), 150, false)
        .expect("internal 150");
    assert_eq!(internal_150.rows.len(), 2);
    assert_eq!(internal_150.excluded_future_count, 1);
    assert!(!internal_150.reserve_disclosure_claim());
    assert!(!internal_150.execution_authorized());
    assert!(!internal_150.geotechnical_signoff());
    assert!(!internal_150.regulatory_compliance_claim());

    // Direct lookup of future assay MUST refuse with FMINE-REF-108 (INV-016).
    let lookahead = store
        .assay_at_decision(cell, "RES-FUT", 150, false)
        .expect_err("future assay refused");
    assert_eq!(lookahead.code, "FMINE-REF-108");

    // Public as_of_decision(t=150): RES-REL is pre-release (200 > 150) & RES-EMB is embargoed -> 0 rows!
    let public_150 = store
        .assays_as_of_decision(cell, Some("H1"), 150, true)
        .expect("public 150");
    assert_eq!(public_150.rows.len(), 0);
    assert_eq!(public_150.excluded_embargo_count, 2);
    assert_eq!(public_150.excluded_future_count, 1);

    // Direct public lookup of embargoed assay MUST refuse with FMINE-REF-301 (PO-CORE-5).
    let wall_err = store
        .assay_at_decision(cell, "RES-EMB", 250, true)
        .expect_err("embargoed assay refused on public lane");
    assert_eq!(wall_err.code, "FMINE-REF-301");

    // Public as_of_decision(t=250): RES-REL is now released (200 <= 250), RES-EMB stays hidden, RES-FUT stays future!
    let public_250 = store
        .assays_as_of_decision(cell, Some("H1"), 250, true)
        .expect("public 250");
    assert_eq!(public_250.rows.len(), 1);
    assert_eq!(public_250.rows[0].result_id, "RES-REL");
    assert_eq!(public_250.excluded_embargo_count, 1);
    assert_eq!(public_250.excluded_future_count, 1);
}

fn make_plain_batch(cell_id: &str, seq: u64, prev_hash: Digest32) -> DeltaBatch {
    DeltaBatch {
        format_version: FMT_LEDGER_V2,
        cell_id: cell_id.to_string(),
        epoch: 1,
        seq,
        prev_hash,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id: cell_id.to_string(),
            ledger_epoch: 1,
            commit_sequence: seq,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: prev_hash,
        },
        deltas: vec![DeltaOp::new(
            format!("meta/k/{seq}"),
            DeltaKind::Put,
            format!("v-{seq}").into_bytes(),
        )],
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    }
}

#[test]
fn multi_segment_catch_up_spans_rotated_segments_and_refuses_gaps() {
    let dir = TempDir::new("multiseg");
    let cell = "CELL-SITE(multiseg)";

    let seg1_path = dir.path().join("segment_0001.seg");
    let seg2_path = dir.path().join("segment_0002.seg");
    let seg3_path = dir.path().join("segment_0003.seg");
    let other_path = dir.path().join("other_cell.seg");

    // Segment 1: seq 0, 1, 2
    let mut head = GENESIS_PREV_HASH;
    let mut w1 = SegmentWriter::create(&seg1_path, cell, 0, head, Vec::new()).expect("w1");
    for seq in 0..3u64 {
        let b = make_plain_batch(cell, seq, head);
        head = w1.append(&b).expect("append s1");
    }
    let f1 = w1.seal().expect("seal s1");

    // Segment 2: seq 3, 4, 5
    let mut w2 =
        SegmentWriter::create(&seg2_path, cell, 3, f1.head_hash, f1.mmr_peaks.clone()).expect("w2");
    for seq in 3..6u64 {
        let b = make_plain_batch(cell, seq, head);
        head = w2.append(&b).expect("append s2");
    }
    let f2 = w2.seal().expect("seal s2");

    // Segment 3: seq 6, 7, 8
    let mut w3 =
        SegmentWriter::create(&seg3_path, cell, 6, f2.head_hash, f2.mmr_peaks.clone()).expect("w3");
    for seq in 6..9u64 {
        let b = make_plain_batch(cell, seq, head);
        head = w3.append(&b).expect("append s3");
    }
    let _f3 = w3.seal().expect("seal s3");

    // Unrelated cell segment for negative control.
    let mut wo = SegmentWriter::create(
        &other_path,
        "CELL-SITE(other)",
        0,
        GENESIS_PREV_HASH,
        Vec::new(),
    )
    .expect("wo");
    let bo = make_plain_batch("CELL-SITE(other)", 0, GENESIS_PREV_HASH);
    wo.append(&bo).expect("append other");
    let _ = wo.seal().expect("seal other");

    // Positive control: chain all 3 rotated segments cleanly.
    let mut proj = Projection::open(DrillSubTableStore::open_in_memory().expect("open store"))
        .expect("open proj");
    let report = catch_up_segments(&mut proj, &[&seg1_path, &seg2_path, &seg3_path])
        .expect("multi-segment catch-up succeeds");
    println!("{}", report.to_jsonl("public"));
    assert_eq!(report.segments_verified, 3);
    assert_eq!(report.batches_applied, 9);
    assert_eq!(report.batches_skipped, 0);
    assert_eq!(report.final_mark.applied, 9);
    assert_eq!(report.final_mark.head, head);
    assert!(!report.reserve_disclosure_claim());
    assert!(!report.execution_authorized());
    assert!(!report.geotechnical_signoff());
    assert!(!report.regulatory_compliance_claim());

    // Idempotent rerun skips all 9 already-applied batches.
    let rerun = catch_up_segments(&mut proj, &[&seg1_path, &seg2_path, &seg3_path])
        .expect("idempotent rerun");
    assert_eq!(rerun.batches_applied, 0);
    assert_eq!(rerun.batches_skipped, 9);

    // Negative controls: missing middle segment, reordered segments, and cross-cell splice MUST
    // refuse with FMINE-REF-505 (exit 8) without moving projection marks.
    let mut fresh_proj =
        Projection::open(DrillSubTableStore::open_in_memory().expect("open fresh")).expect("proj");
    for bad_chain in [
        vec![&seg1_path, &seg3_path],
        vec![&seg2_path, &seg1_path],
        vec![&seg1_path, &other_path],
    ] {
        let err = catch_up_segments(&mut fresh_proj, &bad_chain)
            .expect_err("broken segment chain must be refused");
        assert!(matches!(err, ProjectionError::ChainBreak { .. }), "{err:?}");
        let r = err.to_refusal();
        assert_eq!(r.code, "FMINE-REF-505");
        assert_eq!(r.exit_code, 8);
        assert_eq!(
            fresh_proj.mark(cell).applied,
            0,
            "marks must not move on refusal"
        );
    }
}

#[test]
fn posting_index_multi_run_updates_and_absent_tombstones_stay_exact() {
    let dir = TempDir::new("postidx_update_reg");
    let pub_scope = Confidentiality::public();
    let mut idx = WallPostingIndex::open(dir.path(), &pub_scope, 2).expect("open");

    // Staged overwrite BEFORE flush must scrub old terms cleanly.
    idx.ingest_doc(1, "granite vein").expect("d1 v1");
    idx.ingest_doc(1, "basalt ore").expect("d1 v2 staged");
    assert_eq!(idx.live_docs(), 1);
    assert_eq!(idx.garbage_docs(), 0);
    assert_eq!(idx.search_and("granite", 10).total_hits(), 0);
    assert_eq!(idx.search_and("basalt", 10).total_hits(), 1);

    // Tombstoning an absent or staged-only doc must NOT under-count live_docs or create phantom garbage.
    idx.tombstone(999);
    assert_eq!(idx.live_docs(), 1);
    assert_eq!(idx.garbage_docs(), 0);

    // Flush run 1 containing doc 1 ("basalt ore") and doc 2 ("quartz vein").
    idx.ingest_doc(2, "quartz vein").expect("d2");
    assert_eq!(idx.active_run_count(), 1);
    assert_eq!(idx.live_docs(), 2);

    // Update doc 1 AFTER flush (superseding run 1's copy without resurrecting "basalt"!).
    idx.ingest_doc(1, "diorite sulfide")
        .expect("d1 v3 post-flush");
    idx.flush().expect("flush run 2");
    assert_eq!(idx.active_run_count(), 2);
    assert_eq!(idx.live_docs(), 2, "updated doc must not be double-counted");
    assert_eq!(idx.garbage_docs(), 1, "superseded run-1 version is garbage");
    assert_eq!(
        idx.search_and("basalt", 10).total_hits(),
        0,
        "old run-1 term must not resurrect"
    );
    assert_eq!(idx.search_and("diorite", 10).total_hits(), 1);
    assert_eq!(idx.count_term("diorite"), 1);
    assert_eq!(idx.count_term("basalt"), 0);

    // Reopen from disk and verify exact persistence of run-epoch superseding!
    drop(idx);
    let mut reopened = WallPostingIndex::open(dir.path(), &pub_scope, 2).expect("reopen");
    assert_eq!(reopened.live_docs(), 2);
    assert_eq!(reopened.garbage_docs(), 1);
    assert_eq!(reopened.search_and("basalt", 10).total_hits(), 0);
    assert_eq!(reopened.search_and("diorite", 10).total_hits(), 1);

    // Compact: old run-1 version disappears completely without polluting doc 1's new terms!
    let rep = reopened.compact().expect("compact");
    assert_eq!(rep.live_docs, 2);
    assert_eq!(rep.garbage_before, 1);
    assert_eq!(rep.garbage_after, 0);
    assert_eq!(reopened.search_and("basalt", 10).total_hits(), 0);
    assert_eq!(reopened.search_and("diorite", 10).total_hits(), 1);
    assert_eq!(reopened.search_and("quartz", 10).total_hits(), 1);
}

#[test]
fn subtables_cascade_late_interval_hole_to_existing_assays() {
    let cell = "CELL-SITE(cascade)";

    let sample_rec = DrillRecord::Sample(Sample {
        sample_id: "S-C1".to_string(),
        interval_ids: vec!["IV-C1".to_string()],
        mass_g: Some(Qty::new(1_000.0)),
        sample_type: SampleType::HalfCore,
        splitter: "riffle".to_string(),
        custody: vec![CustodyEvent {
            at_ns: 50,
            holder: "shack".to_string(),
        }],
    });
    let assay_rec = DrillRecord::AssayResult(AssayResult {
        result_id: "R-C1".to_string(),
        sample_id: "S-C1".to_string(),
        dispatch_id: "D-C1".to_string(),
        analyte: "Au".to_string(),
        method: AssayMethod::FireAssayAas,
        value: AssayValue::Measured {
            mass_fraction: Qty::new(3.0e-6),
        },
        lab: "ALS".to_string(),
        lab_batch: "B1".to_string(),
        certificate: CertificateRef::LimsDirectNoCertificate,
        qaqc_regime: QaqcRegime::Current,
        received_at_ns: 100,
    });
    let interval_rec = DrillRecord::Interval(make_interval("IV-C1", "H-NEW", 0, 2_000, "BASALT"));

    let make_batch = |seq: u64, prev: Digest32, recs: Vec<DrillRecord>| -> DeltaBatch {
        let mut deltas: Vec<DeltaOp> = recs
            .into_iter()
            .map(|r| Change::Put(r).to_op().expect("to_op"))
            .collect();
        deltas.sort();
        DeltaBatch {
            format_version: FMT_LEDGER_V2,
            cell_id: cell.to_string(),
            epoch: 1,
            seq,
            prev_hash: prev,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id: cell.to_string(),
                ledger_epoch: 1,
                commit_sequence: seq,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: prev,
            },
            deltas,
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        }
    };

    // Batch 0 arrives with Sample + Assay before Interval is known: hole_id starts as None.
    let b0 = make_batch(0, GENESIS_PREV_HASH, vec![sample_rec, assay_rec]);
    let b0_digest = b0.batch_digest().expect("b0 digest");
    // Batch 1 arrives with Interval -> must cascade `hole_id = "H-NEW"` into BOTH samples & assays!
    let b1 = make_batch(1, b0_digest, vec![interval_rec]);

    let mut proj =
        Projection::open(DrillSubTableStore::open_in_memory().expect("open")).expect("p");
    proj.feed(&b0).expect("feed b0");
    assert_eq!(
        proj.projector()
            .assays_as_of_decision(cell, Some("H-NEW"), 200, false)
            .expect("before interval")
            .rows
            .len(),
        0
    );
    proj.feed(&b1).expect("feed b1");
    let env = proj
        .projector()
        .assays_as_of_decision(cell, Some("H-NEW"), 200, false)
        .expect("query H-NEW after interval cascade");
    assert_eq!(
        env.rows.len(),
        1,
        "late interval arrival must cascade hole_id to existing drill_assays"
    );
    assert_eq!(env.rows[0].result_id, "R-C1");
}
