//! Corebox `NB-23.6` tests:
//! 1. `DRLR` v1 sibling `RecordKind` (`Structure = 15`, `Density = 16`, `GeometTest = 17`,
//!    `GeotechLog = 18`) canonical round-trip, v1 binary compatibility, `INV-002`, quad-temporal
//!    validation, and hostile OOM-count negative controls.
//! 2. `Density` wet/dry mixing refusal (`FMINE-REF-105`) and `GeotechLog` non-additive unweighted
//!    averaging refusal (`FMINE-REF-103`) vs exact length-weighted RQD.
//! 3. Pure K1 `OB-LAB` turnaround SLA evaluation, indexed `FMINE-REF-507` conflict refusal
//!    (`LabBook::apply_strict`), and `RotatingObligationStore` persistence round-trip.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_core::codec::Encoder;
use fmine_drill::lab::{
    LabBook, LabConflict, LabError, NS_PER_HOUR, ObLabSlaStatus, evaluate_ob_lab_turnaround,
    obligation_id,
};
use fmine_drill::records::{
    self, AssayResult, DensityBasis, DensityMeasurement, DensityMethod, DrillError, DrillRecord,
    GeometTest, GeotechLog, RECORD_TAG, RECORD_VERSION, RecordKind, RecordQuadTimestamp,
    SampleLoss, StructureMeasurement, check_density_basis_compatible, convert_wet_density_to_dry,
    decode_version, encode_version, length_weighted_rqd, refuse_unweighted_geotech_average,
    validate_geotech_aggregation,
};
use fmine_drill::store::{Change, commit};
use fmine_evidence::RefusalCode;
use fmine_ledger::l0::L0Ledger;
use fmine_runtime::obligations::{
    MIN_OBLIGATION_SEGMENT_BYTES, ObligationJournalEvent, RotatingObligationStore,
};
use fmine_units::Qty;

#[allow(dead_code)]
#[path = "common/fixtures.rs"]
mod fixtures;

use fixtures::{collar, dispatch, interval, loss, result, sample};

const T0: i64 = 1_790_000_000_000_000_000;

fn stamp(offset_h: i64) -> RecordQuadTimestamp {
    let base = T0 + offset_h * NS_PER_HOUR;
    RecordQuadTimestamp {
        physical_valid_start_ns: base,
        physical_valid_end_ns: base + NS_PER_HOUR,
        collection_time_ns: base + 10,
        availability_time_ns: base + 2 * NS_PER_HOUR,
        record_time_ns: base + NS_PER_HOUR,
    }
}

fn sample_structure() -> StructureMeasurement {
    StructureMeasurement {
        structure_id: "STR-001".to_string(),
        hole_id: "H1".to_string(),
        depth_mm: 42_500,
        alpha_deg: Some(Qty::new(35.0)),
        beta_deg: Some(Qty::new(142.5)),
        dip_deg: Qty::new(62.0),
        dip_direction_deg: Qty::new(215.0),
        structure_kind: "vein".to_string(),
        domain: "OXIDE".to_string(),
        stamp: stamp(0),
    }
}

fn sample_density(
    id: &str,
    basis: DensityBasis,
    rho: f64,
    moisture: Option<f64>,
) -> DensityMeasurement {
    DensityMeasurement {
        density_id: id.to_string(),
        hole_id: "H1".to_string(),
        from_mm: 10_000,
        to_mm: 12_000,
        basis,
        method: DensityMethod::ArchimedesWax,
        bulk_density_t_m3: Qty::new(rho),
        moisture_pct: moisture.map(Qty::new),
        domain: "FRESH".to_string(),
        stamp: stamp(1),
    }
}

fn sample_geomet() -> GeometTest {
    GeometTest {
        geomet_id: "GEO-001".to_string(),
        hole_id: "H1".to_string(),
        interval_ids: vec!["H1-I1".to_string(), "H1-I2".to_string()],
        test_method: "Bond_Ball_Mill".to_string(),
        lab: "MET-LAB-1".to_string(),
        bond_work_index_kwh_t: Some(Qty::new(15.4)),
        rod_work_index_kwh_t: Some(Qty::new(13.8)),
        a_times_b: Some(Qty::new(42.5)),
        recovery_pct: Some(Qty::new(91.2)),
        stamp: stamp(2),
    }
}

fn sample_geotech(
    id: &str,
    from_mm: u64,
    to_mm: u64,
    rqd: f64,
    q: Option<f64>,
    rmr: Option<f64>,
) -> GeotechLog {
    GeotechLog {
        geotech_id: id.to_string(),
        hole_id: "H1".to_string(),
        from_mm,
        to_mm,
        rqd_pct: Some(Qty::new(rqd)),
        q_value: q.map(Qty::new),
        rmr: rmr.map(Qty::new),
        domain: "HW-FAULT".to_string(),
        stamp: stamp(3),
    }
}

#[test]
fn drlr_v1_new_sibling_kinds_round_trip_preserve_v1_compat_and_refuse_hostile_oom() {
    let existing = [
        DrillRecord::Collar(collar("H1")),
        DrillRecord::Interval(interval("H1-I1", "H1", 0, 2_000)),
    ];
    let new_records = [
        DrillRecord::Structure(sample_structure()),
        DrillRecord::Density(sample_density("DEN-001", DensityBasis::Dry, 2.74, None)),
        DrillRecord::GeometTest(sample_geomet()),
        DrillRecord::GeotechLog(sample_geotech(
            "GTC-001",
            0,
            2_000,
            78.5,
            Some(12.4),
            Some(64.0),
        )),
    ];

    // All existing + new records encode as DRLR v1, decode bit-identically, and enforce INV-002.
    for rec in existing.iter().chain(new_records.iter()) {
        assert!(!rec.reserve_disclosure_claim());
        assert!(!rec.execution_authorized());
        assert!(!rec.geotechnical_signoff());
        assert!(!rec.regulatory_compliance_claim());

        let bytes = encode_version(rec, None).expect("valid DRLR v1 encode");
        assert_eq!(&bytes[4..8], &RECORD_TAG);
        let decoded = decode_version(&bytes).expect("valid DRLR v1 decode");
        assert_eq!(decoded.record, *rec);
        assert!(decoded.correction.is_none());

        let corr_bytes = encode_version(rec, Some("qa correction")).expect("correction encode");
        let corr_dec = decode_version(&corr_bytes).expect("correction decode");
        assert_eq!(corr_dec.record, *rec);
        assert_eq!(corr_dec.correction.as_deref(), Some("qa correction"));

        // Trailing garbage byte must be refused as Corrupt (FMINE-REF-505).
        let mut trailing = bytes.clone();
        trailing.push(0x00);
        let err = decode_version(&trailing).expect_err("trailing byte must refuse");
        assert_eq!(
            err.to_refusal().code,
            RefusalCode::DigestMismatch505.as_str()
        );
    }

    // Verify exact sibling tags and lookup codes.
    assert_eq!(
        RecordKind::from_code("structure"),
        Some(RecordKind::Structure)
    );
    assert_eq!(RecordKind::from_code("density"), Some(RecordKind::Density));
    assert_eq!(
        RecordKind::from_code("geomet"),
        Some(RecordKind::GeometTest)
    );
    assert_eq!(
        RecordKind::from_code("geotech"),
        Some(RecordKind::GeotechLog)
    );

    // Quad-temporal G-TIME-2 observability guard.
    let s = sample_structure();
    assert!(
        !s.stamp
            .is_observable_as_of(s.stamp.availability_time_ns - 1)
    );
    assert!(s.stamp.is_observable_as_of(s.stamp.availability_time_ns));

    // Invalid quad-temporal ordering (availability before collection) is refused with FMINE-REF-109.
    let mut bad_stamp = s.clone();
    bad_stamp.stamp.availability_time_ns = bad_stamp.stamp.collection_time_ns - 1;
    let err = DrillRecord::Structure(bad_stamp)
        .validate()
        .expect_err("availability before collection must refuse");
    assert_eq!(
        err.to_refusal().code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // Hostile OOM-count negative control #1: GeometTest claiming u32::MAX interval_ids in tiny frame.
    let mut hostile_seq = Encoder::new_frame(RECORD_TAG, RECORD_VERSION);
    hostile_seq.put_u8(17); // RecordKind::GeometTest
    hostile_seq.put_str("GEO-OOM");
    hostile_seq.put_str("H1");
    hostile_seq.put_u32(u32::MAX); // hostile OOM list count!
    let hostile_seq_bytes = hostile_seq.finish();
    let err = decode_version(&hostile_seq_bytes).expect_err("hostile OOM seq count must refuse");
    assert!(matches!(err, DrillError::Corrupt { .. }));
    assert_eq!(
        err.to_refusal().code,
        RefusalCode::DigestMismatch505.as_str()
    );

    // Hostile OOM-count negative control #2: Structure claiming u32::MAX string length in tiny frame.
    let mut hostile_str = Encoder::new_frame(RECORD_TAG, RECORD_VERSION);
    hostile_str.put_u8(15); // RecordKind::Structure
    hostile_str.put_u32(u32::MAX); // hostile string length!
    let hostile_str_bytes = hostile_str.finish();
    let err = decode_version(&hostile_str_bytes).expect_err("hostile OOM str len must refuse");
    assert!(matches!(err, DrillError::Corrupt { .. }));
    assert_eq!(
        err.to_refusal().code,
        RefusalCode::DigestMismatch505.as_str()
    );

    eprintln!(
        "{{\"suite\":\"corebox_drlr_v1\",\"records_round_tripped\":{},\"oom_controls_refused\":2,\"inv_002_all_false\":true}}",
        existing.len() + new_records.len()
    );
}

#[test]
fn density_basis_and_geotech_non_additivity_guards_and_drill_law_enforcement() {
    // 1. Density wet/dry mixing refuses with FMINE-REF-105 (INV-014).
    let wet = sample_density("DEN-W1", DensityBasis::Wet, 2.80, Some(5.0));
    let dry = sample_density("DEN-D1", DensityBasis::Dry, 2.66, None);
    let mix_err = check_density_basis_compatible(&[wet.clone(), dry.clone()])
        .expect_err("wet + dry mix must refuse");
    assert_eq!(
        mix_err.to_refusal().code,
        RefusalCode::BasisMismatch105.as_str()
    );
    assert_eq!(
        check_density_basis_compatible(std::slice::from_ref(&dry)).expect("pure dry ok"),
        DensityBasis::Dry
    );

    // Explicit wet -> dry conversion using declared moisture_pct succeeds; missing moisture refuses.
    let converted = convert_wet_density_to_dry(&wet).expect("wet with moisture converts");
    assert!((converted.value() - 2.66).abs() < 1e-12);
    let wet_no_moist = sample_density("DEN-W2", DensityBasis::Wet, 2.80, None);
    let no_moist_err = convert_wet_density_to_dry(&wet_no_moist)
        .expect_err("wet without moisture must refuse conversion");
    assert_eq!(
        no_moist_err.to_refusal().code,
        RefusalCode::BasisMismatch105.as_str()
    );

    // 2. GeotechLog unweighted averaging & non-additive Q/RMR averaging refuse with FMINE-REF-103.
    let g1 = sample_geotech("G1", 0, 2_000, 60.0, Some(4.0), Some(55.0));
    let g2 = sample_geotech("G2", 2_000, 6_000, 90.0, Some(20.0), Some(75.0));
    assert_eq!(
        refuse_unweighted_geotech_average("RQD")
            .expect_err("unweighted RQD refused")
            .to_refusal()
            .code,
        RefusalCode::NonAdditiveAverage103.as_str()
    );
    assert_eq!(
        validate_geotech_aggregation(&[g1.clone(), g2.clone()], "rqd", false)
            .expect_err("unweighted RQD refused")
            .to_refusal()
            .code,
        RefusalCode::NonAdditiveAverage103.as_str()
    );
    assert_eq!(
        validate_geotech_aggregation(&[g1.clone(), g2.clone()], "rmr", true)
            .expect_err("even length-weighted RMR refused")
            .to_refusal()
            .code,
        RefusalCode::NonAdditiveAverage103.as_str()
    );
    assert_eq!(
        validate_geotech_aggregation(&[g1.clone(), g2.clone()], "q", true)
            .expect_err("even length-weighted Q refused")
            .to_refusal()
            .code,
        RefusalCode::NonAdditiveAverage103.as_str()
    );

    // Exact length-weighted RQD: (2m * 60% + 4m * 90%) / 6m = 480 / 6 = 80% (unweighted control = 75%).
    let rqd_weighted = length_weighted_rqd(&[g1.clone(), g2.clone()]).expect("length-weighted RQD");
    assert!((rqd_weighted.value() - 80.0).abs() < 1e-12);
    assert!((rqd_weighted.value() - 75.0).abs() > 4.9);

    // 3. Commit-time drill_law enforces hole & interval integrity for all 4 new kinds.
    let mut ledger = L0Ledger::new();
    let lease = ledger.create_cell("CELL-SITE(corebox)", "node-1").unwrap();
    commit(
        &mut ledger,
        &lease,
        &[
            Change::Put(DrillRecord::Collar(collar("H1"))),
            Change::Put(DrillRecord::Collar(collar("H2"))),
            Change::Put(DrillRecord::Interval(interval("H1-I1", "H1", 0, 2_000))),
            Change::Put(DrillRecord::Interval(interval("H1-I2", "H1", 2_000, 4_000))),
            Change::Put(DrillRecord::Interval(interval("H2-I1", "H2", 0, 2_000))),
            Change::Put(DrillRecord::Structure(sample_structure())),
            Change::Put(DrillRecord::Density(dry)),
            Change::Put(DrillRecord::GeometTest(sample_geomet())),
            Change::Put(DrillRecord::GeotechLog(g1)),
        ],
    )
    .expect("valid new record types commit cleanly");

    // Negative control: GeometTest referencing an interval from hole H2 while declaring hole H1 must refuse.
    let mut bad_geomet = sample_geomet();
    bad_geomet.geomet_id = "GEO-BAD".to_string();
    bad_geomet.interval_ids = vec!["H2-I1".to_string()];
    let err = commit(
        &mut ledger,
        &lease,
        &[Change::Put(DrillRecord::GeometTest(bad_geomet))],
    )
    .expect_err("cross-hole geomet interval must refuse");
    assert_eq!(err.to_refusal().code, RefusalCode::Conservation101.as_str());

    // Negative control: Supersede moving Structure to another hole must refuse.
    let mut moved = sample_structure();
    moved.hole_id = "H2".to_string();
    let err = commit(
        &mut ledger,
        &lease,
        &[Change::Supersede {
            record: DrillRecord::Structure(moved),
            reason: "bad hole move".to_string(),
        }],
    )
    .expect_err("moving structure hole_id on supersede must refuse");
    assert_eq!(err.to_refusal().code, RefusalCode::Conservation101.as_str());
}

fn temp_wal_dir(label: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "fmine-ob-lab-sla-{label}-{}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn ob_lab_turnaround_sla_indexed_507_conflict_refusal_and_rotating_wal_roundtrip() {
    // Pure quad-temporal turnaround SLA helper (zero ambient clock per L-3).
    let disp_stamp = stamp(0);
    let on_time = evaluate_ob_lab_turnaround(
        &disp_stamp,
        48,
        disp_stamp.collection_time_ns + 24 * NS_PER_HOUR,
    )
    .expect("on time");
    assert_eq!(
        on_time,
        ObLabSlaStatus::OnTime {
            remaining_ns: 24 * NS_PER_HOUR
        }
    );
    let overdue = evaluate_ob_lab_turnaround(
        &disp_stamp,
        48,
        disp_stamp.collection_time_ns + 60 * NS_PER_HOUR,
    )
    .expect("overdue");
    assert_eq!(
        overdue,
        ObLabSlaStatus::Overdue {
            overdue_ns: 12 * NS_PER_HOUR
        }
    );
    let bad_sla = evaluate_ob_lab_turnaround(&disp_stamp, 0, disp_stamp.collection_time_ns + 1)
        .expect_err("0h SLA must refuse");
    assert_eq!(
        bad_sla.to_refusal().code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // Build cell batches with 3 samples dispatched at SENT.
    let mut ledger = L0Ledger::new();
    let lease = ledger.create_cell("CELL-SITE(sla)", "node-1").unwrap();
    let sent = 1_790_000_400_000_000_000_i64;
    commit(
        &mut ledger,
        &lease,
        &[
            Change::Put(DrillRecord::Collar(collar("H1"))),
            Change::Put(DrillRecord::Interval(interval("H1-I1", "H1", 0, 2_000))),
            Change::Put(DrillRecord::Sample(sample("S-1", &["H1-I1"]))),
            Change::Put(DrillRecord::Sample(sample("S-2", &["H1-I1"]))),
            Change::Put(DrillRecord::Sample(sample("S-3", &["H1-I1"]))),
            Change::Put(DrillRecord::Dispatch(dispatch(
                "D-10",
                "LAB-A",
                &["S-1", "S-2", "S-3"],
            ))),
        ],
    )
    .unwrap();
    // S-1 resolves within 24h (on time); S-2 is declared lost at 36h; S-3 remains open!
    commit(
        &mut ledger,
        &lease,
        &[
            Change::Put(DrillRecord::AssayResult(AssayResult {
                received_at_ns: sent + 24 * NS_PER_HOUR,
                ..result("R-1", "S-1", "D-10", "LAB-A", None)
            })),
            Change::Put(DrillRecord::SampleLoss(SampleLoss {
                declared_at_ns: sent + 36 * NS_PER_HOUR,
                ..loss("L-2", "D-10", "S-2")
            })),
        ],
    )
    .unwrap();
    // Batch 2 attempts contradictory loss-after-result on S-1 and result-after-loss on S-2.
    commit(
        &mut ledger,
        &lease,
        &[Change::Put(DrillRecord::SampleLoss(SampleLoss {
            declared_at_ns: sent + 40 * NS_PER_HOUR,
            ..loss("L-CONFLICT-1", "D-10", "S-1")
        }))],
    )
    .unwrap();

    let batches = ledger.batches("CELL-SITE(sla)").unwrap();
    let mut strict_book = LabBook::new();
    let t0 = strict_book
        .apply_strict(&batches[0])
        .expect("batch 0 strict");
    let t1 = strict_book
        .apply_strict(&batches[1])
        .expect("batch 1 strict");
    assert_eq!(t0.len(), 3);
    assert_eq!(t1.len(), 2);

    // Batch 2 MUST be refused atomically with FMINE-REF-507 (FrozenRecordMutation507)!
    let applied_before = strict_book.applied();
    let err = strict_book
        .apply_strict(&batches[2])
        .expect_err("loss-after-result must refuse in strict mode");
    assert!(matches!(
        err,
        LabError::ConflictRefused(LabConflict::LossAfterResult { .. })
    ));
    assert_eq!(
        err.to_refusal().code,
        RefusalCode::FrozenRecordMutation507.as_str()
    );
    assert_eq!(strict_book.applied(), applied_before);

    // Non-strict book indexes conflicts by (dispatch_id, sample_id) and emits FMINE-REF-507 refusal.
    let audit_book = LabBook::from_batches(batches.iter()).unwrap();
    assert_eq!(audit_book.conflicts_for("D-10", "S-1").len(), 1);
    assert_eq!(
        audit_book
            .conflict_refusal("D-10", "S-1")
            .expect("indexed refusal")
            .code,
        RefusalCode::FrozenRecordMutation507.as_str()
    );

    // Turnaround SLA evaluation at sent + 72h against a 48h SLA: S-3 is 24h overdue!
    let evals = strict_book
        .evaluate_turnaround_sla(48, sent + 72 * NS_PER_HOUR)
        .expect("SLA eval");
    assert_eq!(evals.len(), 3);
    let overdue = strict_book
        .overdue_obligations(48, sent + 72 * NS_PER_HOUR)
        .expect("overdue query");
    assert_eq!(overdue.len(), 1);
    assert_eq!(overdue[0].obligation_id, obligation_id("D-10", "S-3"));
    assert_eq!(
        overdue[0].status,
        ObLabSlaStatus::Overdue {
            overdue_ns: 24 * NS_PER_HOUR
        }
    );

    // Persist pure K1 transitions into RotatingObligationStore (bd-87xv.1) and verify replay!
    let wal_dir = temp_wal_dir("roundtrip");
    let mut store = RotatingObligationStore::open_or_create(
        &wal_dir,
        "CELL-OB(lab-sla)",
        MIN_OBLIGATION_SEGMENT_BYTES,
    )
    .unwrap();
    for tr in t0.iter().chain(t1.iter()) {
        match tr.to_journal_event() {
            ObligationJournalEvent::Opened {
                obligation_id,
                kind,
                owner_region,
                at_ns,
            } => store
                .open_obligation(&obligation_id, kind, owner_region, at_ns)
                .unwrap(),
            ObligationJournalEvent::Resolved {
                obligation_id,
                at_ns,
                note,
            } => store.resolve(&obligation_id, at_ns, &note).unwrap(),
            ObligationJournalEvent::Aborted {
                obligation_id,
                at_ns,
                reason,
            } => store.abort(&obligation_id, at_ns, &reason).unwrap(),
            ObligationJournalEvent::Indeterminate { .. } => unreachable!(),
        }
    }
    let expected_head = store.head_digest().unwrap();
    drop(store);

    let inspected = RotatingObligationStore::inspect_dir(&wal_dir).unwrap();
    assert_eq!(inspected.head_digest, expected_head);
    assert_eq!(inspected.registry.open_obligations().len(), 1);
    assert_eq!(
        inspected.registry.open_obligations()[0].obligation_id,
        obligation_id("D-10", "S-3")
    );
    assert!(inspected.segment_count() >= 1);

    eprintln!(
        "{{\"suite\":\"ob_lab_sla_and_wal\",\"transitions_persisted\":{},\"overdue_count\":{},\"segments\":{},\"strict_507_refused\":true}}",
        t0.len() + t1.len(),
        overdue.len(),
        inspected.segment_count()
    );
}
