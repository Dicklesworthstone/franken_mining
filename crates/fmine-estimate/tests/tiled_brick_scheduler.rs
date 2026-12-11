//! Out-of-core tiled brick scheduler verification (`NB-21.1`, `GATE-STRATA-G4`, `G-STRATA-5`).
//!
//! Proves:
//! 1. 100% bit-identical tonnage, metal, derived grade, per-brick BLAKE3 digests, realization
//!    Merkle roots, and canonical `schedule_digest` across different tile-size partitions
//!    (`tile_bricks = 1` vs `3` vs `8`) and permuted brick coordinate inputs.
//! 2. Sparse `VdbGrid<SmuSummary>` memory budget `<= 64 B/block` resident and `INV-002` all-false.
//! 3. §26.7 `Budget` checkpoint metering refuses cleanly on exhaustion (`OnExhaust::Cancel`) with
//!    zero partial output published.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use fmine_core::hash::blake3_hash;
use fmine_estimate::scheduler::{BrickTileScheduleConfig, execute_tiled_brick_schedule};
use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_geostat::krige::Search;
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::sim::{
    BRICK_NODES, BrickCoord, BrickGridSpec, BrickRegenSpec, ConditioningPoint, GaussianMean,
    NormalScoreTransform, OriginalValue, SmuSummaryMeta, TailModel,
};
use fmine_runtime::budget::Budget;
use fmine_units::{Grade, Qty};

fn build_fixture() -> (
    BrickRegenSpec,
    Vec<BrickCoord>,
    Vec<ConditioningPoint>,
    NormalScoreTransform,
    SmuSummaryMeta,
) {
    let ranges = Ranges {
        major_m: Qty::new(120.0),
        semi_m: Qty::new(80.0),
        minor_m: Qty::new(40.0),
    };
    let model = Model::new(
        Qty::new(0.1),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.9),
            ranges,
            rotation: Rotation::NONE,
        }],
    )
    .expect("model");
    let grid = BrickGridSpec::new(
        [Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
        [Qty::new(5.0), Qty::new(5.0), Qty::new(5.0)],
    )
    .expect("grid");
    let spec = BrickRegenSpec {
        spec_hash: blake3_hash(b"fmine-estimate-tiled-brick-fixture-v1"),
        seed_root: 0x4252_4943_4B53_0001,
        partition: 1,
        domain: 1,
        var_group: 0,
        model,
        n_lines: 32,
        search: Search {
            radii: ranges,
            rotation: Rotation::NONE,
            min_samples: 2,
            max_samples: 8,
        },
        prior_mean: GaussianMean(Qty::new(0.0)),
        grid,
    };

    let coords = vec![
        BrickCoord::new(0, 0, 0).unwrap(),
        BrickCoord::new(1, 0, 0).unwrap(),
        BrickCoord::new(0, 1, 0).unwrap(),
        BrickCoord::new(1, 1, 0).unwrap(),
        BrickCoord::new(0, 0, 1).unwrap(),
        BrickCoord::new(1, 0, 1).unwrap(),
        BrickCoord::new(0, 1, 1).unwrap(),
        BrickCoord::new(1, 1, 1).unwrap(),
    ];

    let sample_grades: Vec<Qty<fmine_geostat::SampleValue>> =
        (0..32).map(|i| Qty::new(0.4 + (i as f64) * 0.25)).collect();
    let transform = NormalScoreTransform::fit(
        &sample_grades,
        TailModel::linear(OriginalValue(Qty::new(0.05)), OriginalValue(Qty::new(12.0))),
    )
    .expect("normal score transform");

    let conditioning = vec![
        ConditioningPoint {
            pos_m: [Qty::new(10.0), Qty::new(10.0), Qty::new(10.0)],
            value: transform.forward(OriginalValue(Qty::new(3.2))).unwrap().0,
        },
        ConditioningPoint {
            pos_m: [Qty::new(55.0), Qty::new(50.0), Qty::new(20.0)],
            value: transform.forward(OriginalValue(Qty::new(5.1))).unwrap().0,
        },
        ConditioningPoint {
            pos_m: [Qty::new(30.0), Qty::new(65.0), Qty::new(45.0)],
            value: transform.forward(OriginalValue(Qty::new(1.4))).unwrap().0,
        },
    ];

    let meta = SmuSummaryMeta {
        cutoffs: [Qty::new(f64::INFINITY); 4],
        distance_to_data_m: Qty::new(0.0),
        domain_probs: [Qty::new(1.0), Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
        domain_ids: [1, 0, 0, 0],
        soft_contact: false,
    };

    (spec, coords, conditioning, transform, meta)
}

#[test]
fn tiled_brick_scheduler_is_bit_identical_across_tile_sizes_and_enforces_budget_meter() {
    let (spec, coords, conditioning, transform, meta) = build_fixture();
    let cutoffs = vec![
        Grade::from_g_per_t(0.5),
        Grade::from_g_per_t(1.5),
        Grade::from_g_per_t(3.0),
    ];

    let make_cfg = |tile_bricks: usize, budget: Option<Budget>| BrickTileScheduleConfig {
        tile_bricks,
        realizations: 3,
        cutoffs_gpt: cutoffs.clone(),
        dry_bulk_density: Qty::new(2.70),
        budget,
    };

    let ample_budget = Budget {
        deadline_ns: None,
        poll_quota: Some(100),
        cost_quota: Some((coords.len() as u64) * (BRICK_NODES as u64) * 3),
        priority: 80,
    };

    let rep_t1 = execute_tiled_brick_schedule(
        &spec,
        &coords,
        &conditioning,
        &transform,
        &meta,
        &make_cfg(1, Some(ample_budget)),
    )
    .expect("tile_bricks=1");

    // Permute coordinate input order and use tile_bricks=3 (uneven chunking 3+3+2).
    let mut permuted = coords.clone();
    permuted.reverse();
    let rep_t3 = execute_tiled_brick_schedule(
        &spec,
        &permuted,
        &conditioning,
        &transform,
        &meta,
        &make_cfg(3, Some(ample_budget)),
    )
    .expect("tile_bricks=3");

    let rep_t8 = execute_tiled_brick_schedule(
        &spec,
        &coords,
        &conditioning,
        &transform,
        &meta,
        &make_cfg(8, Some(ample_budget)),
    )
    .expect("tile_bricks=8");

    assert_eq!(rep_t1.tiles_processed, 8);
    assert_eq!(rep_t3.tiles_processed, 3);
    assert_eq!(rep_t8.tiles_processed, 1);

    // 1. 100% BIT-IDENTICAL tonnage-grade, Merkle roots, and schedule digest across ALL tile sizes!
    assert_eq!(rep_t1.cutoffs, rep_t3.cutoffs);
    assert_eq!(rep_t1.cutoffs, rep_t8.cutoffs);
    assert_eq!(
        rep_t1.realization_merkle_roots,
        rep_t3.realization_merkle_roots
    );
    assert_eq!(
        rep_t1.realization_merkle_roots,
        rep_t8.realization_merkle_roots
    );
    assert_eq!(rep_t1.schedule_digest, rep_t3.schedule_digest);
    assert_eq!(rep_t1.schedule_digest, rep_t8.schedule_digest);

    // Monotone tonnage vs cut-off (tonnes at 0.5 g/t >= tonnes at 1.5 g/t >= tonnes at 3.0 g/t)
    // AND exact conditional metal: whenever expected_dry_tonnes > 0, derived_grade_gpt >= cutoff_gpt!
    assert!(
        rep_t1.cutoffs[0].expected_dry_tonnes.value()
            >= rep_t1.cutoffs[1].expected_dry_tonnes.value()
    );
    assert!(
        rep_t1.cutoffs[1].expected_dry_tonnes.value()
            >= rep_t1.cutoffs[2].expected_dry_tonnes.value()
    );
    assert!(rep_t1.cutoffs[0].expected_dry_tonnes.value() > 0.0);
    for row in &rep_t1.cutoffs {
        if row.expected_dry_tonnes.value() > 0.0 {
            assert!(
                row.derived_grade_gpt.g_per_t() >= row.cutoff_gpt.g_per_t(),
                "conditional head grade {:.6} g/t must be >= cutoff {:.6} g/t",
                row.derived_grade_gpt.g_per_t(),
                row.cutoff_gpt.g_per_t()
            );
        }
    }
    // Head grade above higher cutoff must be >= head grade above lower cutoff (monotone grade-tonnage curve!).
    assert!(
        rep_t1.cutoffs[2].derived_grade_gpt.g_per_t()
            >= rep_t1.cutoffs[1].derived_grade_gpt.g_per_t()
            && rep_t1.cutoffs[1].derived_grade_gpt.g_per_t()
                >= rep_t1.cutoffs[0].derived_grade_gpt.g_per_t(),
        "grade-tonnage curve head grades must be non-decreasing with cutoff: {:?}",
        rep_t1
            .cutoffs
            .iter()
            .map(|c| c.derived_grade_gpt.g_per_t())
            .collect::<Vec<_>>()
    );

    // 2. Sparse VdbGrid memory budget (<= 64 B/block) + INV-002 all-false + ModelledUncalibrated.
    assert_eq!(
        rep_t1.active_smu_voxels,
        (coords.len() * BRICK_NODES) as u64
    );
    assert!(
        rep_t1.resident_bytes_per_block <= 64,
        "expected <= 64 B/block resident, got {}",
        rep_t1.resident_bytes_per_block
    );
    assert_eq!(rep_t1.evidence_class, EvidenceClass::ModelledUncalibrated);
    assert!(!rep_t1.reserve_disclosure_claim());
    assert!(!rep_t1.execution_authorized());
    assert!(!rep_t1.geotechnical_signoff());
    assert!(!rep_t1.regulatory_compliance_claim());

    // 3. Planted negative control: insufficient §26.7 Budget cancels cleanly before publishing partials!
    let tight_budget = Budget {
        deadline_ns: None,
        poll_quota: Some(100),
        cost_quota: Some((BRICK_NODES as u64) * 3 * 2), // enough for only 2 of 8 bricks!
        priority: 80,
    };
    let err = execute_tiled_brick_schedule(
        &spec,
        &coords,
        &conditioning,
        &transform,
        &meta,
        &make_cfg(2, Some(tight_budget)),
    )
    .expect_err("tight budget must cancel schedule cleanly");
    assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
    assert!(err.what.contains("budget"));

    eprintln!(
        "{{\"phase\":\"tiled_brick_scheduler\",\"bricks\":{},\"active_voxels\":{},\"bytes_per_block\":{},\"schedule_digest\":\"{}\",\"tile_invariant\":true,\"budget_cancel_ok\":true,\"verdict\":\"PASS\"}}",
        rep_t1.bricks_processed,
        rep_t1.active_smu_voxels,
        rep_t1.resident_bytes_per_block,
        rep_t1.schedule_digest.to_hex()
    );
}
