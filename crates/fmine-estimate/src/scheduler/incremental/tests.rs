//! Incremental brick controls against full rebuilds (bd-o7rb).
//! Determinism: BitwisePortable
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use super::*;
use fmine_geostat::krige::Search;
use fmine_geostat::model::{Model, Structure};
use fmine_geostat::sim::{BrickGridSpec, GaussianMean, OriginalValue};
use fmine_runtime::budget::Budget;

fn record(id: &str, x: f64, value: f64) -> BrickConditioningRecord {
    BrickConditioningRecord {
        id: id.into(),
        page_id: format!("page-{id}"),
        domain: 1,
        point: ConditioningPoint {
            pos_m: [Qty::new(x), Qty::new(3.5), Qty::new(3.5)],
            value: Qty::new(value),
        },
    }
}

fn fixture() -> BrickSnapshotInput {
    let ranges = Ranges {
        major_m: Qty::new(12.0),
        semi_m: Qty::new(12.0),
        minor_m: Qty::new(12.0),
    };
    BrickSnapshotInput {
        spec: BrickRegenSpec {
            spec_hash: blake3_hash(b"fixed-incremental-recipe"),
            seed_root: 1977,
            partition: 1,
            domain: 1,
            var_group: 0,
            model: Model::new(
                Qty::new(0.1),
                vec![Structure {
                    shape: Shape::Spherical,
                    sill: Qty::new(0.9),
                    ranges,
                    rotation: Rotation::NONE,
                }],
            )
            .unwrap(),
            n_lines: 8,
            search: Search {
                radii: ranges,
                rotation: Rotation::NONE,
                min_samples: 0,
                max_samples: 1,
            },
            prior_mean: GaussianMean(Qty::new(0.0)),
            grid: BrickGridSpec::new([Qty::new(0.0); 3], [Qty::new(1.0); 3]).unwrap(),
        },
        coords: vec![
            BrickCoord::new(0, 0, 0).unwrap(),
            BrickCoord::new(10, 0, 0).unwrap(),
        ],
        conditioning: vec![record("left", 1.5, -0.75), record("right", 81.5, 0.75)],
        transform_values: [0.1, 1.0, 3.0, 7.0].map(Qty::new).to_vec(),
        tails: TailModel::linear(OriginalValue(Qty::new(0.0)), OriginalValue(Qty::new(10.0))),
        summary_meta: SmuSummaryMeta {
            cutoffs: [Qty::new(f64::INFINITY); 4],
            distance_to_data_m: Qty::new(0.0),
            domain_probs: [Qty::new(1.0), Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
            domain_ids: [1, 0, 0, 0],
            soft_contact: false,
        },
        config: BrickTileScheduleConfig {
            tile_bricks: 1,
            realizations: 2,
            cutoffs_gpt: vec![Grade::from_g_per_t(0.5), Grade::from_g_per_t(2.5)],
            dry_bulk_density: Qty::new(2.7),
            budget: None,
        },
        data_vintage: blake3_hash(b"data-before"),
        code_revision: "synthetic-fixed-code".into(),
        support_id: "synthetic-point-core".into(),
        crs: "local-metre-frame".into(),
        dependency_complete: true,
    }
}

fn compare_full(input: &BrickSnapshotInput, snapshot: &BrickSnapshot) {
    let full = build_brick_snapshot(input).unwrap();
    assert_eq!(snapshot.report(), full.report());
    for coord in &input.coords {
        assert_eq!(snapshot.summaries(*coord), full.summaries(*coord));
    }
    // Independent pre-existing scheduler exercises the same physical inputs through its own reduction.
    let prepared = prepare(input).unwrap();
    let reference = crate::scheduler::execute_tiled_brick_schedule(
        &input.spec,
        &input.coords,
        &prepared.points,
        &prepared.transform,
        &input.summary_meta,
        &input.config,
    )
    .unwrap();
    assert_eq!(snapshot.report().cutoffs, reference.cutoffs);
    assert_eq!(
        snapshot.report().realization_merkle_roots,
        reference.realization_merkle_roots
    );
    assert_eq!(snapshot.report().brick_records, reference.brick_records);
}

#[test]
fn entering_and_leaving_nearest_neighbour_matches_full_rebuild_and_preserves_remote_brick() {
    let before = fixture();
    let old = build_brick_snapshot(&before).unwrap();
    let mut after = before.clone();
    after.data_vintage = blake3_hash(b"new-hole");
    after.conditioning.push(record("entering", 4.5, 1.5));
    let changed = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap();
    assert_eq!((changed.rebuilt_bricks, changed.reused_bricks), (1, 1));
    assert_eq!(changed.invalidated[0].coord, before.coords[0]);
    assert!(
        changed.invalidated[0]
            .sample_ids
            .contains(&"entering".into())
    );
    assert!(changed.touched_page_ids.contains(&"page-entering".into()));
    assert_eq!(
        old.summaries(before.coords[1]),
        changed.snapshot.summaries(before.coords[1])
    );
    assert_ne!(old.report().cutoffs, changed.snapshot.report().cutoffs);
    compare_full(&after, &changed.snapshot);
    let restored = update_brick_snapshot(
        &changed.snapshot,
        changed.snapshot.report().anchor_digest,
        &before,
    )
    .unwrap();
    assert_eq!((restored.rebuilt_bricks, restored.reused_bricks), (1, 1));
    assert_eq!(old.report(), restored.snapshot.report());
}

#[test]
fn correction_move_and_domain_transfer_include_deleted_influence() {
    let before = fixture();
    let old = build_brick_snapshot(&before).unwrap();
    for variant in 0..3 {
        let mut after = before.clone();
        after.data_vintage = blake3_hash(&[variant]);
        match variant {
            0 => after.conditioning[0].point.value = Qty::new(2.0),
            1 => after.conditioning[0].point.pos_m[0] = Qty::new(84.5),
            _ => after.conditioning[0].domain = 2,
        }
        let changed = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap();
        assert!(
            changed
                .invalidated
                .iter()
                .any(|x| x.coord == before.coords[0])
        );
        assert!(changed.touched_page_ids.contains(&"page-left".into()));
        compare_full(&after, &changed.snapshot);
    }
}

#[test]
fn removing_last_observation_restores_the_unconditional_field() {
    let mut before = fixture();
    before.coords.truncate(1);
    before.conditioning.truncate(1);
    let old = build_brick_snapshot(&before).unwrap();
    let mut after = before.clone();
    after.data_vintage = blake3_hash(b"withdrawn");
    after.conditioning.clear();
    let changed = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap();
    assert_eq!((changed.rebuilt_bricks, changed.reused_bricks), (1, 0));
    assert!(changed.invalidated[0].sample_ids.contains(&"left".into()));
    assert!(changed.touched_page_ids.contains(&"page-left".into()));
    compare_full(&after, &changed.snapshot);
    let restored = update_brick_snapshot(
        &changed.snapshot,
        changed.snapshot.report().anchor_digest,
        &before,
    )
    .unwrap();
    assert_eq!(restored.snapshot.report(), old.report());
}

#[test]
fn distant_sample_changes_nearest_metadata_even_without_kriging_influence() {
    let mut before = fixture();
    before.coords.truncate(1);
    before.conditioning = vec![record("distant", 40.0, 0.0)];
    let old = build_brick_snapshot(&before).unwrap();
    let mut after = before.clone();
    after.data_vintage = blake3_hash(b"resurveyed");
    after.conditioning[0].point.pos_m[0] = Qty::new(30.0);
    let changed = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap();
    assert_eq!(
        changed.invalidated[0].causes,
        vec!["nearest_data_metadata_changed"]
    );
    assert_eq!(old.report().cutoffs, changed.snapshot.report().cutoffs);
    assert_eq!(
        old.report().realization_merkle_roots,
        changed.snapshot.report().realization_merkle_roots
    );
    assert_ne!(
        old.summaries(before.coords[0]),
        changed.snapshot.summaries(before.coords[0])
    );
    assert_ne!(
        old.report().schedule_digest,
        changed.snapshot.report().schedule_digest
    );
    compare_full(&after, &changed.snapshot);
}

#[test]
fn boundary_and_equal_distance_ties_use_the_same_selection_as_regeneration() {
    let mut before = fixture();
    before.coords.truncate(1);
    before.spec.search.radii = Ranges {
        major_m: Qty::new(1.0),
        semi_m: Qty::new(1.0),
        minor_m: Qty::new(1.0),
    };
    let mut edge = record("edge", 0.5, -1.5);
    edge.point.pos_m = [Qty::new(0.5), Qty::new(0.5), Qty::new(-0.5)];
    before.conditioning = vec![edge];
    let old = build_brick_snapshot(&before).unwrap();
    let mut after = before.clone();
    after.data_vintage = blake3_hash(b"past-the-boundary");
    after.conditioning[0].point.pos_m[2] = Qty::new(-0.500_000_000_000_000_2);
    let changed = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap();
    assert!(
        changed.invalidated[0]
            .causes
            .contains(&"conditioning_neighbourhood_changed".into())
    );
    compare_full(&after, &changed.snapshot);
    let mut tied = fixture();
    tied.conditioning.push(record("aaa", 5.5, -1.0));
    let first = build_brick_snapshot(&tied).unwrap();
    tied.conditioning.reverse();
    tied.coords.reverse();
    let permuted = update_brick_snapshot(&first, first.report().anchor_digest, &tied).unwrap();
    assert_eq!(permuted.rebuilt_bricks, 0);
    assert_eq!(first.report(), permuted.snapshot.report());
    compare_full(&tied, &permuted.snapshot);
}

#[test]
fn changed_global_recipes_and_uncertain_dependencies_force_full_rebuilds() {
    let before = fixture();
    let old = build_brick_snapshot(&before).unwrap();
    for variant in 0..11 {
        let mut after = before.clone();
        match variant {
            0 => {
                after.spec.model =
                    Model::new(Qty::new(0.2), before.spec.model.structures().to_vec()).unwrap()
            }
            1 => after.spec.seed_root += 1,
            2 => after.spec.grid.origin_m[0] = Qty::new(0.1),
            3 => after.spec.search.max_samples = 2,
            4 => after.transform_values[1] = Qty::new(1.2),
            5 => after.summary_meta.domain_probs[0] = Qty::new(0.9),
            6 => after.spec.spec_hash = blake3_hash(b"revised-specification"),
            7 => after.support_id = "changed-support".into(),
            8 => after.code_revision = "changed-code".into(),
            9 => after.dependency_complete = false,
            _ => after.config.dry_bulk_density = Qty::new(3.0),
        }
        let changed = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap();
        assert_eq!(
            (changed.rebuilt_bricks, changed.reused_bricks),
            (2, 0),
            "variant {variant}"
        );
        assert!(!changed.broad_reasons.is_empty());
        compare_full(&after, &changed.snapshot);
    }
}

#[test]
fn soft_contacts_rebuild_the_domain_even_when_nothing_changed() {
    let hard = fixture();
    let mut soft = hard.clone();
    soft.summary_meta.soft_contact = true;
    for (before, after) in [(&soft, &soft), (&soft, &hard), (&hard, &soft)] {
        let old = build_brick_snapshot(before).unwrap();
        let changed = update_brick_snapshot(&old, old.report().anchor_digest, after).unwrap();
        assert_eq!((changed.rebuilt_bricks, changed.reused_bricks), (2, 0));
        assert!(changed.broad_reasons.contains(&"soft_contact".into()));
        compare_full(after, &changed.snapshot);
    }
}

#[test]
fn changed_observations_need_a_new_data_vintage() {
    let before = fixture();
    let old = build_brick_snapshot(&before).unwrap();
    for variant in 0..4 {
        let mut after = before.clone();
        match variant {
            0 => after.conditioning[0].point.value = Qty::new(2.0),
            1 => after.conditioning.push(record("entering", 4.5, 1.5)),
            2 => {
                after.conditioning.pop();
            }
            _ => after.conditioning[0].page_id = "page-corrected-custody".into(),
        }
        let refused = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap_err();
        assert_eq!(
            refused.code,
            RefusalCode::StaleAnchor502.as_str(),
            "variant {variant}"
        );
        // The same observations are admitted once the adapter declares a new cut.
        after.data_vintage = blake3_hash(b"declared-correction");
        let changed = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap();
        compare_full(&after, &changed.snapshot);
    }
    let mut undated = before.clone();
    undated.data_vintage = Digest32([0; 32]);
    for refused in [
        build_brick_snapshot(&undated).unwrap_err(),
        update_brick_snapshot(&old, old.report().anchor_digest, &undated).unwrap_err(),
    ] {
        assert_eq!(refused.code, RefusalCode::StaleAnchor502.as_str());
    }
}

#[test]
fn vintage_page_removal_and_new_brick_keep_complete_snapshot_identity() {
    let before = fixture();
    let old = build_brick_snapshot(&before).unwrap();
    let mut after = before.clone();
    after.data_vintage = blake3_hash(b"later-cut-same-data");
    let changed = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap();
    assert_eq!((changed.rebuilt_bricks, changed.reused_bricks), (0, 2));
    assert_ne!(
        old.report().anchor_digest,
        changed.snapshot.report().anchor_digest
    );
    assert_eq!(
        old.report().schedule_digest,
        changed.snapshot.report().schedule_digest
    );
    after.conditioning[0].page_id = "page-corrected-custody".into();
    after.coords.remove(1);
    after.coords.push(BrickCoord::new(1, 0, 0).unwrap());
    let changed = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap();
    assert_eq!(changed.removed_bricks, vec![before.coords[1]]);
    assert!(
        changed
            .invalidated
            .iter()
            .any(|b| b.causes.contains(&"new_brick".into()))
    );
    for page in ["page-left", "page-right", "page-corrected-custody"] {
        assert!(changed.touched_page_ids.contains(&page.into()));
    }
    assert!(old.summaries(before.coords[1]).is_some());
    assert!(changed.snapshot.summaries(before.coords[1]).is_none());
    compare_full(&after, &changed.snapshot);
}

#[test]
fn corrupted_summaries_contributions_and_hashes_cannot_be_reused() {
    let before = fixture();
    let old = build_brick_snapshot(&before).unwrap();
    for variant in 0..5 {
        let mut corrupt = old.clone();
        let brick = corrupt.bricks.get_mut(&before.coords[0]).unwrap();
        match variant {
            0 => brick.summaries[0].e_type += 1.0,
            1 => brick.accumulation.sum_grade_above[0] = Qty::new(123.0),
            2 => brick.realization_digests[0] = blake3_hash(b"wrong-realization"),
            3 => {
                brick.realization_digests.clear();
            }
            _ => {
                brick.summaries[0].distance_to_data_m += 1.0;
                brick.seal = brick_seal(brick);
            }
        }
        let error =
            update_brick_snapshot(&corrupt, old.report().anchor_digest, &before).unwrap_err();
        assert_eq!(
            error.code,
            RefusalCode::DigestMismatch505.as_str(),
            "variant {variant}"
        );
    }
    let stale = update_brick_snapshot(&old, blake3_hash(b"wrong-reader"), &before).unwrap_err();
    assert_eq!(stale.code, RefusalCode::StaleAnchor502.as_str());
}

#[test]
fn interrupted_update_preserves_old_snapshot_and_retry_matches_full_rebuild() {
    let before = fixture();
    let old = build_brick_snapshot(&before).unwrap();
    let original = old.report().clone();
    let mut after = before.clone();
    after.data_vintage = blake3_hash(b"corrected-values");
    for record in &mut after.conditioning {
        record.point.value = Qty::new(1.5);
    }
    after.config.budget = Some(Budget {
        cost_quota: Some(BRICK_NODES as u64 * u64::from(after.config.realizations)),
        poll_quota: Some(10),
        ..Budget::UNLIMITED
    });
    let err = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap_err();
    assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
    assert_eq!(old.report(), &original);
    after.config.budget = None;
    let retry = update_brick_snapshot(&old, old.report().anchor_digest, &after).unwrap();
    assert_eq!(retry.rebuilt_bricks, 2);
    compare_full(&after, &retry.snapshot);
    after
        .conditioning
        .push(record("outside-invalid", 1.0e300, 0.0));
    assert!(update_brick_snapshot(&old, old.report().anchor_digest, &after).is_err());
    assert!(build_brick_snapshot(&after).is_err());
}
