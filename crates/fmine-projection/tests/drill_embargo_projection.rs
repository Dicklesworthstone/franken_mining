//! End-to-end `PO-CORE-5` (`BD-170`) projection tests on both [`DrillStore`] and
//! [`ShardedDrillStore`]: proves that `hole_records_public(cell, hole, as_of_ns)` joins sibling
//! `RecordKind::ResultEmbargo` rows across single-store and multi-shard fsqlite projections, fails
//! closed for embargoed/pre-release/unlabelled assays, and produces identical public `results`
//! with or without embargoed bonanza assays present in the ledger.

#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use fmine_core::hash::sha256;
use fmine_drill::records::{
    AssayMethod, AssayResult, AssayValue, CertificateRef, Collar, Dispatch, DrillRecord,
    EmbargoStatus, HoleType, Interval, LabCertificate, Logger, Position, PositionMethod,
    QaqcRegime, ResultEmbargo, Sample, SampleType,
};
use fmine_drill::store::{Change, commit};
use fmine_ledger::l0::L0Ledger;
use fmine_projection::drill::DrillStore;
use fmine_projection::drill::sharded::ShardedDrillStore;
use fmine_projection::projection::Projection;
use fmine_units::Qty;

fn build_ledger(include_hidden: bool) -> L0Ledger {
    let mut ledger = L0Ledger::new();
    let lease = ledger.create_cell("cell-proj-emb", "w-1").expect("cell");

    let mut sample_ids = vec!["S-1".to_string()];
    if include_hidden {
        sample_ids.push("S-2".to_string());
        sample_ids.push("S-3".to_string());
    }
    let mut batch0 = vec![
        Change::Put(DrillRecord::Collar(Collar {
            hole_id: "H-1".to_string(),
            hole_type: HoleType::Diamond,
            program: "2026-stepout".to_string(),
            planned: None,
            actual: Some(Position {
                crs: "EPSG:32735".to_string(),
                easting_m: Qty::new(421_000.0),
                northing_m: Qty::new(8_652_000.0),
                elevation_m: Qty::new(1_300.0),
                method: PositionMethod::TotalStation,
                sigma_horizontal_m: Qty::new(0.05),
                sigma_vertical_m: Qty::new(0.1),
            }),
        })),
        Change::Put(DrillRecord::Interval(Interval {
            interval_id: "I-1".to_string(),
            hole_id: "H-1".to_string(),
            from_mm: 0,
            to_mm: 2_000,
            recovery: None,
            lithology: "granodiorite".to_string(),
            alteration: None,
            mineralization: "pyrite".to_string(),
            weathering: "fresh".to_string(),
            logger: Logger::Human {
                logger_id: "geo-1".to_string(),
            },
        })),
        Change::Put(DrillRecord::Sample(Sample {
            sample_id: "S-1".to_string(),
            interval_ids: vec!["I-1".to_string()],
            mass_g: Some(Qty::new(2_500.0)),
            sample_type: SampleType::HalfCore,
            splitter: "saw".to_string(),
            custody: Vec::new(),
        })),
        Change::Put(DrillRecord::LabCertificate(LabCertificate {
            certificate_id: "CERT-1".to_string(),
            lab: "ALS-Reno".to_string(),
            original_sha256: sha256(b"CERT-1"),
            cas_root: sha256(b"cas:CERT-1"),
            media_type: "application/pdf".to_string(),
            issued_at_ns: 1_000,
        })),
        Change::Put(DrillRecord::Dispatch(Dispatch {
            dispatch_id: "D-1".to_string(),
            lab: "ALS-Reno".to_string(),
            sample_ids,
            dispatched_at_ns: 900,
        })),
        Change::Put(DrillRecord::AssayResult(AssayResult {
            result_id: "R-PUB".to_string(),
            sample_id: "S-1".to_string(),
            dispatch_id: "D-1".to_string(),
            analyte: "Au".to_string(),
            method: AssayMethod::FireAssayAas,
            value: AssayValue::Measured {
                mass_fraction: Qty::new(1.5e-6),
            },
            lab: "ALS-Reno".to_string(),
            lab_batch: "B-1".to_string(),
            certificate: CertificateRef::Certificate {
                certificate_id: "CERT-1".to_string(),
            },
            qaqc_regime: QaqcRegime::Current,
            received_at_ns: 1_100,
        })),
        Change::Put(DrillRecord::ResultEmbargo(ResultEmbargo {
            result_id: "R-PUB".to_string(),
            state: EmbargoStatus::Embargoed {
                wall_id: "W-DRILL-26".to_string(),
                since_ns: 1_000,
            },
        })),
    ];

    if include_hidden {
        batch0.push(Change::Put(DrillRecord::Interval(Interval {
            interval_id: "I-2".to_string(),
            hole_id: "H-1".to_string(),
            from_mm: 2_000,
            to_mm: 4_000,
            recovery: None,
            lithology: "granodiorite".to_string(),
            alteration: None,
            mineralization: "bonanza".to_string(),
            weathering: "fresh".to_string(),
            logger: Logger::Human {
                logger_id: "geo-1".to_string(),
            },
        })));
        batch0.push(Change::Put(DrillRecord::Interval(Interval {
            interval_id: "I-3".to_string(),
            hole_id: "H-1".to_string(),
            from_mm: 4_000,
            to_mm: 6_000,
            recovery: None,
            lithology: "granodiorite".to_string(),
            alteration: None,
            mineralization: "unlabelled".to_string(),
            weathering: "fresh".to_string(),
            logger: Logger::Human {
                logger_id: "geo-1".to_string(),
            },
        })));
        batch0.push(Change::Put(DrillRecord::Sample(Sample {
            sample_id: "S-2".to_string(),
            interval_ids: vec!["I-2".to_string()],
            mass_g: Some(Qty::new(2_500.0)),
            sample_type: SampleType::HalfCore,
            splitter: "saw".to_string(),
            custody: Vec::new(),
        })));
        batch0.push(Change::Put(DrillRecord::Sample(Sample {
            sample_id: "S-3".to_string(),
            interval_ids: vec!["I-3".to_string()],
            mass_g: Some(Qty::new(2_500.0)),
            sample_type: SampleType::HalfCore,
            splitter: "saw".to_string(),
            custody: Vec::new(),
        })));
        batch0.push(Change::Put(DrillRecord::AssayResult(AssayResult {
            result_id: "R-EMBARGO".to_string(),
            sample_id: "S-2".to_string(),
            dispatch_id: "D-1".to_string(),
            analyte: "Au".to_string(),
            method: AssayMethod::FireAssayAas,
            value: AssayValue::Measured {
                mass_fraction: Qty::new(45.0e-6),
            },
            lab: "ALS-Reno".to_string(),
            lab_batch: "B-1".to_string(),
            certificate: CertificateRef::Certificate {
                certificate_id: "CERT-1".to_string(),
            },
            qaqc_regime: QaqcRegime::Current,
            received_at_ns: 1_100,
        })));
        batch0.push(Change::Put(DrillRecord::ResultEmbargo(ResultEmbargo {
            result_id: "R-EMBARGO".to_string(),
            state: EmbargoStatus::Embargoed {
                wall_id: "W-DRILL-26".to_string(),
                since_ns: 1_000,
            },
        })));
        batch0.push(Change::Put(DrillRecord::AssayResult(AssayResult {
            result_id: "R-UNLABELLED".to_string(),
            sample_id: "S-3".to_string(),
            dispatch_id: "D-1".to_string(),
            analyte: "Au".to_string(),
            method: AssayMethod::FireAssayAas,
            value: AssayValue::Measured {
                mass_fraction: Qty::new(12.0e-6),
            },
            lab: "ALS-Reno".to_string(),
            lab_batch: "B-1".to_string(),
            certificate: CertificateRef::Certificate {
                certificate_id: "CERT-1".to_string(),
            },
            qaqc_regime: QaqcRegime::Current,
            received_at_ns: 1_100,
        })));
    }
    commit(&mut ledger, &lease, &batch0).expect("batch 0");

    // Batch 1: release ONLY R-PUB at released_at_ns = 2_000.
    commit(
        &mut ledger,
        &lease,
        &[Change::Supersede {
            record: DrillRecord::ResultEmbargo(ResultEmbargo {
                result_id: "R-PUB".to_string(),
                state: EmbargoStatus::Released {
                    wall_id: "W-DRILL-26".to_string(),
                    since_ns: 1_000,
                    public_ref: "NR-2026-08-15".to_string(),
                    released_at_ns: 2_000,
                    released_by_human_id: "vp-exploration".to_string(),
                },
            }),
            reason: "public release".to_string(),
        }],
    )
    .expect("batch 1");

    ledger
}

#[test]
fn test_drill_store_and_sharded_store_hole_records_public_enforce_po_core_5() {
    let clean_ledger = build_ledger(false);
    let mnpi_ledger = build_ledger(true);

    // 1. Single-store DrillStore differential:
    let mut proj_clean =
        Projection::open(DrillStore::open_in_memory().expect("clean")).expect("open");
    proj_clean
        .catch_up_with(&clean_ledger, "cell-proj-emb")
        .expect("catch up clean");

    let mut proj_mnpi =
        Projection::open(DrillStore::open_in_memory().expect("mnpi")).expect("open");
    proj_mnpi
        .catch_up_with(&mnpi_ledger, "cell-proj-emb")
        .expect("catch up mnpi");

    // Pre-release (t = 1_999): ZERO public results on both stores.
    assert!(
        proj_clean
            .projector()
            .hole_records_public("cell-proj-emb", "H-1", 1_999)
            .expect("pre clean")
            .results
            .is_empty()
    );
    assert!(
        proj_mnpi
            .projector()
            .hole_records_public("cell-proj-emb", "H-1", 1_999)
            .expect("pre mnpi")
            .results
            .is_empty()
    );

    // Post-release (t = 2_000): ONLY R-PUB appears, identical across clean vs MNPI ledgers!
    let pub_clean = proj_clean
        .projector()
        .hole_records_public("cell-proj-emb", "H-1", 2_000)
        .expect("post clean");
    let pub_mnpi = proj_mnpi
        .projector()
        .hole_records_public("cell-proj-emb", "H-1", 2_000)
        .expect("post mnpi");
    assert_eq!(pub_clean.results.len(), 1);
    assert_eq!(pub_clean.results[0].result_id, "R-PUB");
    assert_eq!(pub_clean.results, pub_mnpi.results);
    // Unfiltered internal `hole_records` still sees all 3 rows in the MNPI ledger.
    assert_eq!(
        proj_mnpi
            .projector()
            .hole_records("cell-proj-emb", "H-1")
            .expect("all")
            .results
            .len(),
        3
    );

    // 2. ShardedDrillStore (3 shards) enforces identical PO-CORE-5 filtering across shards!
    ShardedDrillStore::with_shards_in_memory(3, |store| {
        let mut sharded = Projection::open(store).expect("open sharded");
        sharded
            .catch_up_with(&mnpi_ledger, "cell-proj-emb")
            .expect("catch up sharded");
        assert!(
            sharded
                .projector()
                .hole_records_public("cell-proj-emb", "H-1", 1_999)
                .expect("sharded pre")
                .results
                .is_empty()
        );
        let sharded_post = sharded
            .projector()
            .hole_records_public("cell-proj-emb", "H-1", 2_000)
            .expect("sharded post");
        assert_eq!(sharded_post.results, pub_clean.results);
    })
    .expect("sharded run");
}
