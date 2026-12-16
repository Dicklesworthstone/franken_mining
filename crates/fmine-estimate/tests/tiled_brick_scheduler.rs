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

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::SpatialSupport;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_estimate::scheduler::{
    BrickTileScheduleConfig, DomainCut, DomainSnapshot, RebuildCause, execute_tiled_brick_schedule,
};
use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_geostat::krige::Search;
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::samples::{Sample, SampleSet};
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

fn assays(locations: &[(f64, f64)]) -> SampleSet {
    let samples = locations
        .iter()
        .map(|&(x, grade)| Sample {
            east_m: Qty::new(x),
            north_m: Qty::new(2.5),
            up_m: Qty::new(2.5),
            hole: 0,
            value: Qty::new(grade),
        })
        .collect();
    SampleSet::new(
        "local-m",
        SpatialSupport::PointCore,
        vec!["synthetic".into()],
        samples,
    )
    .unwrap()
}

fn observed(snapshot: &DomainSnapshot<'_>) -> BTreeMap<BrickCoord, Digest32> {
    snapshot
        .report()
        .brick_records
        .iter()
        .map(|r| (r.coord, r.folded_brick_digest))
        .collect()
}

#[test]
fn new_and_removed_neighbours_match_a_clean_rebuild_at_the_boundary() {
    let (mut spec, _, _, transform, meta) = build_fixture();
    spec.search = Search {
        radii: Ranges {
            major_m: Qty::new(5.0),
            semi_m: Qty::new(5.0),
            minor_m: Qty::new(5.0),
        },
        rotation: Rotation::NONE,
        min_samples: 0,
        max_samples: 1,
    };
    let config = BrickTileScheduleConfig {
        tile_bricks: 2,
        realizations: 2,
        cutoffs_gpt: vec![Grade::from_g_per_t(1.0)],
        dry_bulk_density: Qty::new(2.7),
        budget: None,
    };
    let left = BrickCoord::new(0, 0, 0).unwrap();
    let right = BrickCoord::new(10, 0, 0).unwrap();
    let pages = BTreeMap::from([(left, 18), (right, 22)]);
    let prior = assays(&[(402.5, 1.0)]);
    let with_hole = assays(&[(-2.5, 5.1), (402.5, 1.0)]);
    let cut = DomainCut {
        vintage: blake3_hash(b"prior"),
        samples: &prior,
        spec: &spec,
        config: &config,
        meta: &meta,
        transform: &transform,
        local_dependencies_known: true,
    };
    let initial = DomainSnapshot::build(cut, &pages).unwrap();
    let anchor = observed(&initial);
    let next = DomainCut {
        samples: &with_hole,
        vintage: blake3_hash(b"new"),
        ..cut
    };
    let refreshed = initial.refresh(next, &anchor).unwrap();
    assert_eq!(
        refreshed.affected(),
        &BTreeMap::from([(left, RebuildCause::Neighbourhood)])
    );
    assert_eq!(refreshed.touched_pages(), BTreeSet::from([18]));
    assert_eq!(refreshed.report().active_smu_voxels, BRICK_NODES as u64);
    assert_eq!(observed(&refreshed)[&right], anchor[&right]);
    assert_ne!(observed(&refreshed)[&left], anchor[&left]);
    let points = with_hole
        .samples()
        .iter()
        .map(|s| ConditioningPoint {
            pos_m: [s.east_m, s.north_m, s.up_m],
            value: transform.forward(OriginalValue(s.value)).unwrap().0,
        })
        .collect::<Vec<_>>();
    let full =
        execute_tiled_brick_schedule(&spec, &[right, left], &points, &transform, &meta, &config)
            .unwrap();
    assert_eq!(refreshed.report().schedule_digest, full.schedule_digest);
    assert_eq!(
        refreshed.report().realization_merkle_roots,
        full.realization_merkle_roots
    );
    assert_eq!(refreshed.report().cutoffs, full.cutoffs);

    // Correct a value in place. Every selected sample index and distance stays fixed.
    let corrected = assays(&[(-2.5, 1.4), (402.5, 1.0)]);
    let revised = DomainCut {
        samples: &corrected,
        vintage: blake3_hash(b"correction"),
        ..cut
    };
    let fixed = refreshed.refresh(revised, &observed(&refreshed)).unwrap();
    assert_eq!(fixed.affected(), refreshed.affected());
    assert_eq!(fixed.vintage(), revised.vintage);
    assert_ne!(
        fixed.report().schedule_digest,
        refreshed.report().schedule_digest
    );
    assert_eq!(
        fixed.report().schedule_digest,
        DomainSnapshot::build(revised, &pages)
            .unwrap()
            .report()
            .schedule_digest
    );

    let removed = refreshed.refresh(cut, &observed(&refreshed)).unwrap();
    assert_eq!(removed.affected(), refreshed.affected());
    assert_eq!(
        removed.report().schedule_digest,
        initial.report().schedule_digest
    );
    let outside = assays(&[(-2.501, 5.1), (402.5, 1.0)]);
    let distance_only = initial
        .refresh(
            DomainCut {
                samples: &outside,
                ..next
            },
            &anchor,
        )
        .unwrap();
    assert_eq!(
        distance_only.affected(),
        &BTreeMap::from([(left, RebuildCause::NearestDistance)])
    );
    assert_eq!(
        initial.report().schedule_digest,
        distance_only.report().schedule_digest
    );
}

#[test]
fn refit_rebuilds_the_domain_and_cancelled_or_corrupt_updates_keep_the_anchor() {
    let (mut spec, coords, _, transform, meta) = build_fixture();
    spec.n_lines = 8;
    let config = BrickTileScheduleConfig {
        tile_bricks: 1,
        realizations: 1,
        cutoffs_gpt: vec![Grade::from_g_per_t(0.5)],
        dry_bulk_density: Qty::new(2.7),
        budget: None,
    };
    let pages = BTreeMap::from([(coords[0], 1), (coords[1], 1)]);
    let samples = assays(&[(5.0, 1.0), (45.0, 3.0)]);
    let cut = DomainCut {
        vintage: blake3_hash(b"v1"),
        samples: &samples,
        spec: &spec,
        config: &config,
        meta: &meta,
        transform: &transform,
        local_dependencies_known: true,
    };
    let initial = DomainSnapshot::build(cut, &pages).unwrap();
    let anchor = observed(&initial);
    let digest = initial.report().schedule_digest;
    let same = initial.refresh(cut, &anchor).unwrap();
    assert!(same.affected().is_empty());
    assert_eq!(same.report().schedule_digest, digest);
    let mut corrupt = anchor.clone();
    corrupt.insert(coords[1], blake3_hash(b"damaged brick"));
    assert_eq!(
        initial.refresh(cut, &corrupt).err().unwrap().code,
        "FMINE-REF-505"
    );
    let corrected = assays(&[(5.0, 4.0), (45.0, 3.0)]);
    assert_eq!(
        initial
            .refresh(
                DomainCut {
                    samples: &corrected,
                    ..cut
                },
                &anchor
            )
            .err()
            .unwrap()
            .code,
        "FMINE-REF-502"
    );
    let mut refit = spec.clone();
    refit.model = Model::new(
        Qty::new(0.3),
        vec![Structure {
            shape: Shape::Exponential,
            sill: Qty::new(0.7),
            ranges: spec.search.radii,
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let next = DomainCut {
        spec: &refit,
        ..cut
    };
    let tight = BrickTileScheduleConfig {
        budget: Some(Budget {
            deadline_ns: None,
            poll_quota: Some(10),
            cost_quota: Some(BRICK_NODES as u64),
            priority: 80,
        }),
        ..config.clone()
    };
    let failure = initial
        .refresh(
            DomainCut {
                config: &tight,
                ..next
            },
            &anchor,
        )
        .err()
        .unwrap();
    assert!(failure.what.contains("budget") && failure.what.contains("tile 1"));
    assert_eq!(initial.report().schedule_digest, digest);
    assert_eq!(observed(&initial), anchor);
    let rebuilt = initial.refresh(next, &anchor).unwrap();
    assert_eq!(rebuilt.affected().len(), pages.len());
    assert!(
        rebuilt
            .affected()
            .values()
            .all(|c| *c == RebuildCause::ModelOrSpec)
    );
    assert_eq!(rebuilt.touched_pages(), BTreeSet::from([1]));
    assert_ne!(rebuilt.report().schedule_digest, digest);
    let unknown = initial
        .refresh(
            DomainCut {
                local_dependencies_known: false,
                ..cut
            },
            &anchor,
        )
        .unwrap();
    assert_eq!(unknown.affected().len(), pages.len());
    assert!(
        unknown
            .affected()
            .values()
            .all(|c| *c == RebuildCause::UnknownDependencies)
    );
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
