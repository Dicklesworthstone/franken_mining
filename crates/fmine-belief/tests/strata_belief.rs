#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-K3 verification of Strata `fmine-belief` (plan §13.3–§13.11; `G-STRATA-1..11`,
//! `INV-002`, `INV-005`, `INV-014`, `INV-016`, local cubic-RBF implicit contacts).

use fmine_belief::implicit::{
    CsgEnvelopeInput, CsgOp, ImplicitQueryPoint, ImplicitRbfInput, RbfControlPoint,
    evaluate_csg_envelope, evaluate_implicit_rbf, fit_implicit_rbf,
};
use fmine_belief::projection::{
    BeliefStaleness, ClassificationBlockMetric, ClassificationSupportInput, GridFrameId,
    RealizationBlockSample, TonnageGradeInput, build_classification_support_pack,
    build_tonnage_grade_certificate,
};
use fmine_belief::realization::{
    BrickIntegrityState, BrickRegenCheckInput, RegularizeBlockInput, SubCellSample, TransformSpace,
    audit_brick_regeneration, regularize_physical_block,
};
use fmine_belief::spec::{
    AssayCutCandidate, AttributeSpec, BeliefAdditivity, BeliefSpecInput, CensoredHandling,
    EvidenceCut, InterceptConflictInput, ParticleEssInput, check_additivity_aggregation,
    check_as_of_decision_assays, check_censored_handling, evaluate_intercept_conflict,
    evaluate_particle_ess, hash_belief_spec,
};
use fmine_claim::SpatialSupport;
use fmine_core::hash::blake3_hash;
use fmine_evidence::RefusalCode;
use fmine_time::{Anchor, QuadTemporalStamp, RecordTime, TimeEvidence, ValidTime};
use fmine_units::{Grade, Qty};

#[test]
fn belief_spec_identity_binds_attribute_aggregation_and_censoring_rules() {
    let mut input = BeliefSpecInput {
        domain_id: "DOM-TEST".to_string(),
        cut: EvidenceCut {
            anchor: Anchor::new([("CELL-ASSAY", 42)]).expect("anchor"),
            valid_time: ValidTime::new(0, 100).expect("period"),
            availability_cutoff_ns: 100,
            qaqc_policy_hex: "aa".repeat(32),
            exclusion_ids: vec![],
        },
        seed_root: 1,
        structural_model_ref: "MODEL-1".to_string(),
        attributes: vec![AttributeSpec {
            attr_id: "Au".to_string(),
            unit_id: "g/t".to_string(),
            measurand_id: "gold_grade".to_string(),
            additivity: BeliefAdditivity::MassWeighted,
            censored_handling: CensoredHandling::CensoredLikelihoodModel,
        }],
    };
    let mut digests = std::collections::BTreeSet::new();
    for additivity in [
        BeliefAdditivity::Extensive,
        BeliefAdditivity::MassWeighted,
        BeliefAdditivity::VolumeWeighted,
        BeliefAdditivity::NonAdditive {
            blend_rule_id: None,
        },
        BeliefAdditivity::NonAdditive {
            blend_rule_id: Some("blend-A".to_string()),
        },
        BeliefAdditivity::NonAdditive {
            blend_rule_id: Some("blend-B".to_string()),
        },
        BeliefAdditivity::Ordinal,
        BeliefAdditivity::Categorical,
    ] {
        input.attributes[0].additivity = additivity;
        assert!(
            digests.insert(hash_belief_spec(&input).expect("specification").digest_hex),
            "different aggregation semantics must have distinct specification identities"
        );
    }
    input.attributes[0].censored_handling = CensoredHandling::ConstantSubstitution;
    assert_eq!(
        hash_belief_spec(&input)
            .expect_err("unsupported censoring treatment must refuse before hashing")
            .code,
        RefusalCode::NotObservable202.as_str()
    );
}

#[test]
fn test_g_strata_1_8_9_10_and_inv_016_as_of_decision_guards() {
    let t0 = 1_700_000_000_000_000_000_i64;
    let cut = EvidenceCut {
        anchor: Anchor::new([("CELL-ASSAY", 42)]).expect("anchor"),
        valid_time: ValidTime::new(t0, t0 + 86_400_000_000_000).expect("valid"),
        availability_cutoff_ns: t0 + 10_000,
        qaqc_policy_hex: "aa".repeat(32),
        exclusion_ids: vec!["EXCL-01".to_string()],
    };
    let good_assay = AssayCutCandidate {
        sample_id: "DH-01-10M".to_string(),
        stamp: QuadTemporalStamp::new(
            ValidTime::new(t0, t0 + 1_000).expect("v"),
            t0 + 2_000,
            t0 + 9_000,
            RecordTime::new("CELL-ASSAY", 1, t0 + 9_500, TimeEvidence::HostSynced),
        )
        .expect("good stamp"),
    };
    let future_assay = AssayCutCandidate {
        sample_id: "DH-02-FUTURE".to_string(),
        stamp: QuadTemporalStamp::new(
            ValidTime::new(t0, t0 + 1_000).expect("v"),
            t0 + 2_000,
            t0 + 50_000, // after cutoff!
            RecordTime::new("CELL-ASSAY", 2, t0 + 55_000, TimeEvidence::HostSynced),
        )
        .expect("future stamp"),
    };
    assert_eq!(
        check_as_of_decision_assays(&cut, std::slice::from_ref(&good_assay)).expect("ok"),
        1
    );
    let look_err = check_as_of_decision_assays(&cut, &[good_assay, future_assay])
        .expect_err("INV-016 lookahead must refuse");
    assert_eq!(look_err.code, RefusalCode::AssayLookahead108.as_str());

    // G-STRATA-1: NonAdditive without blend rule refused; with blend rule admitted.
    let bad_attr = AttributeSpec {
        attr_id: "BWi".to_string(),
        unit_id: "kWh/t".to_string(),
        measurand_id: "bond_work_index".to_string(),
        additivity: BeliefAdditivity::NonAdditive {
            blend_rule_id: None,
        },
        censored_handling: CensoredHandling::CensoredLikelihoodModel,
    };
    assert_eq!(
        check_additivity_aggregation(&bad_attr)
            .expect_err("must refuse")
            .code,
        RefusalCode::NonAdditiveAverage103.as_str()
    );
    let good_attr = AttributeSpec {
        attr_id: "Au".to_string(),
        unit_id: "g/t".to_string(),
        measurand_id: "fire_assay_au".to_string(),
        additivity: BeliefAdditivity::MassWeighted,
        censored_handling: CensoredHandling::CensoredLikelihoodModel,
    };
    check_additivity_aggregation(&good_attr).expect("mass-weighted allowed");

    // G-STRATA-10: constant below-detection substitution refused.
    let bad_cens = AttributeSpec {
        censored_handling: CensoredHandling::ConstantSubstitution,
        ..good_attr.clone()
    };
    assert_eq!(
        check_censored_handling(&bad_cens)
            .expect_err("must refuse")
            .code,
        RefusalCode::NotObservable202.as_str()
    );

    // Deterministic SpecHash.
    let spec_in = BeliefSpecInput {
        domain_id: "DOM-BRECCIA-01".to_string(),
        cut,
        seed_root: 0x57A7_0001,
        structural_model_ref: "L1-CONTACT-V3".to_string(),
        attributes: vec![good_attr],
    };
    let h1 = hash_belief_spec(&spec_in).expect("hash 1");
    let h2 = hash_belief_spec(&spec_in).expect("hash 2");
    assert_eq!(h1.spec_hash, h2.spec_hash);
    assert!(!h1.reserve_disclosure_claim);

    // G-STRATA-8: uniform weights -> ESS = N (healthy); collapsed weights -> HyperDegenerate.
    let ess_ok = evaluate_particle_ess(&ParticleEssInput {
        domain_id: "DOM-BRECCIA-01".to_string(),
        unnormalized_weights: vec![Qty::new(1.0); 10],
        min_ess_fraction: Qty::new(0.30),
    })
    .expect("ESS healthy");
    assert!((ess_ok.ess.value() - 10.0).abs() < 1e-12);
    assert!(!ess_ok.hyper_degenerate);

    let ess_bad = evaluate_particle_ess(&ParticleEssInput {
        domain_id: "DOM-BRECCIA-01".to_string(),
        unnormalized_weights: [100.0, 0.1, 0.1, 0.1, 0.1, 0.1, 0.1, 0.1, 0.1, 0.1]
            .into_iter()
            .map(Qty::new)
            .collect(),
        min_ess_fraction: Qty::new(0.30),
    })
    .expect("ESS degenerate");
    assert!(ess_bad.ess.value() < 1.1);
    assert!(ess_bad.hyper_degenerate);

    // G-STRATA-9: intercept contradiction flags volume Conflicted.
    let conf = evaluate_intercept_conflict(&InterceptConflictInput {
        volume_id: "VOL-HW-02".to_string(),
        hole_id: "DDH-204".to_string(),
        predicted_contact_signed_distance_m: Qty::new(14.5),
        tolerance_m: Qty::new(5.0),
    })
    .expect("conflict check");
    assert!(conf.volume_conflicted);
    assert!(conf.requires_human_reinterpretation);
}

#[test]
fn test_implicit_cubic_rbf_exact_contact_and_csg_design_envelopes() {
    // Exact planar contact oracle: f(x, y, z) = z - 100.0 (zero at z=100, positive above).
    let pts = vec![
        RbfControlPoint {
            x_m: Qty::new(0.0),
            y_m: Qty::new(0.0),
            z_m: Qty::new(100.0),
            signed_value: Qty::new(0.0),
        },
        RbfControlPoint {
            x_m: Qty::new(50.0),
            y_m: Qty::new(0.0),
            z_m: Qty::new(100.0),
            signed_value: Qty::new(0.0),
        },
        RbfControlPoint {
            x_m: Qty::new(0.0),
            y_m: Qty::new(50.0),
            z_m: Qty::new(100.0),
            signed_value: Qty::new(0.0),
        },
        RbfControlPoint {
            x_m: Qty::new(50.0),
            y_m: Qty::new(50.0),
            z_m: Qty::new(100.0),
            signed_value: Qty::new(0.0),
        },
        RbfControlPoint {
            x_m: Qty::new(25.0),
            y_m: Qty::new(25.0),
            z_m: Qty::new(120.0),
            signed_value: Qty::new(20.0),
        },
        RbfControlPoint {
            x_m: Qty::new(25.0),
            y_m: Qty::new(25.0),
            z_m: Qty::new(80.0),
            signed_value: Qty::new(-20.0),
        },
    ];
    let model = fit_implicit_rbf(&ImplicitRbfInput {
        surface_id: "CONTACT-FAULT-PLANE".to_string(),
        control_points: pts,
        smoothing_lambda: Qty::new(0.0),
    })
    .expect("RBF fits exactly");
    assert!(model.max_control_residual.value() < 1e-9);

    let q_above = evaluate_implicit_rbf(
        &model,
        &ImplicitQueryPoint {
            x_m: Qty::new(20.0),
            y_m: Qty::new(30.0),
            z_m: Qty::new(115.0),
            soft_contact_bandwidth_m: Qty::new(5.0),
        },
    )
    .expect("eval above");
    assert!((q_above.signed_distance_m.value() - 15.0).abs() < 1e-8);
    assert!(q_above.inside_domain);
    assert!(q_above.soft_blend_weight.value() > 0.95);

    let q_on = evaluate_implicit_rbf(
        &model,
        &ImplicitQueryPoint {
            x_m: Qty::new(25.0),
            y_m: Qty::new(25.0),
            z_m: Qty::new(100.0),
            soft_contact_bandwidth_m: Qty::new(5.0),
        },
    )
    .expect("eval on contact");
    assert!(q_on.signed_distance_m.value().abs() < 1e-8);
    assert!((q_on.soft_blend_weight.value() - 0.5).abs() < 1e-8);

    // CSG design envelopes: SmoothUnion strictly <= HardUnion near boundary.
    let hard = evaluate_csg_envelope(&CsgEnvelopeInput {
        op: CsgOp::HardUnion,
        sdf_a_m: Qty::new(1.0),
        sdf_b_m: Qty::new(1.5),
        smooth_radius_m: Qty::new(4.0),
    })
    .expect("hard union");
    let smooth = evaluate_csg_envelope(&CsgEnvelopeInput {
        op: CsgOp::SmoothUnion,
        sdf_a_m: Qty::new(1.0),
        sdf_b_m: Qty::new(1.5),
        smooth_radius_m: Qty::new(4.0),
    })
    .expect("smooth union");
    assert!(smooth.combined_sdf_m.value() < hard.combined_sdf_m.value());
}

#[test]
fn test_g_strata_4_5_11_physical_regularization_and_tonnage_grade_certificate() {
    // 1. G-STRATA-11: averaging in NormalScore/ILR/PPMT refuses with FMINE-REF-103.
    let cells = vec![
        // Dense massive sulphide sub-cell (rho = 4.2 t/m^3, 10 g/t)
        SubCellSample {
            volume_m3: Qty::new(100.0),
            dry_density_t_per_m3: Qty::new(4.2),
            grade_gpt: Grade::from_g_per_t(10.0),
        },
        // Light oxide host rock sub-cell (rho = 2.1 t/m^3, 1 g/t)
        SubCellSample {
            volume_m3: Qty::new(100.0),
            dry_density_t_per_m3: Qty::new(2.1),
            grade_gpt: Grade::from_g_per_t(1.0),
        },
    ];
    let err_ns = regularize_physical_block(&RegularizeBlockInput {
        block_id: "SMU-101".to_string(),
        space: TransformSpace::NormalScore,
        sub_cells: cells.clone(),
    })
    .expect_err("NormalScore averaging must refuse FMINE-REF-103");
    assert_eq!(err_ns.code, RefusalCode::NonAdditiveAverage103.as_str());

    // Exact density-weighted grade = (420*10 + 210*1) / 630 = 4410 / 630 = 7.0 g/t (vs biased 5.5 g/t!).
    let reg = regularize_physical_block(&RegularizeBlockInput {
        block_id: "SMU-101".to_string(),
        space: TransformSpace::PhysicalSpace,
        sub_cells: cells,
    })
    .expect("physical regularization valid");
    assert!((reg.total_dry_mass_t.value() - 630.0).abs() < 1e-12);
    assert!((reg.density_weighted_grade_gpt.g_per_t() - 7.0).abs() < 1e-12);
    assert!((reg.naive_unweighted_grade_gpt.g_per_t() - 5.5).abs() < 1e-12);
    assert!(reg.conservation.within_1e9_tolerance);

    // 2. G-STRATA-5 brick regeneration integrity audit.
    let bytes = b"canonical-8x8x8-brick-payload".to_vec();
    let expected_hex = blake3_hash(&bytes).to_hex();
    let ok_brick = audit_brick_regeneration(&BrickRegenCheckInput {
        brick_id: "BRICK-0-0-0".to_string(),
        expected_receipt_digest_hex: expected_hex.clone(),
        regenerated_bytes: bytes,
    })
    .expect("brick matches");
    assert_eq!(ok_brick.state, BrickIntegrityState::VerifiedMatch);

    let corrupt_err = audit_brick_regeneration(&BrickRegenCheckInput {
        brick_id: "BRICK-0-0-0".to_string(),
        expected_receipt_digest_hex: expected_hex,
        regenerated_bytes: b"tampered-brick-payload".to_vec(),
    })
    .expect_err("tampered brick must refuse FMINE-REF-502");
    assert_eq!(corrupt_err.code, RefusalCode::StaleAnchor502.as_str());

    // 3. TonnageGradeCertificate (INV-014, G-STRATA-2, G-STRATA-3, G-STRATA-6) + ClassificationSupportPack (G-STRATA-7).
    let smu = SpatialSupport::SmuBlock {
        dx_cm: 1_000,
        dy_cm: 1_000,
        dz_cm: 1_000,
    };
    let frame = GridFrameId("MINE-GRID-LOCAL".to_string());
    let cert = build_tonnage_grade_certificate(&TonnageGradeInput {
        region_id: "PANEL-NORTH-1".to_string(),
        expected_support: smu,
        expected_grid_frame: frame.clone(),
        staleness: BeliefStaleness::Fresh,
        realizations: vec![
            vec![
                RealizationBlockSample {
                    block_id: "B1".to_string(),
                    support: smu,
                    grid_frame: frame.clone(),
                    dry_tonnes: Qty::new(1_000.0),
                    grade_gpt: Grade::from_g_per_t(4.0),
                },
                RealizationBlockSample {
                    block_id: "B2".to_string(),
                    support: smu,
                    grid_frame: frame.clone(),
                    dry_tonnes: Qty::new(3_000.0),
                    grade_gpt: Grade::from_g_per_t(2.0),
                },
            ],
            vec![
                RealizationBlockSample {
                    block_id: "B1".to_string(),
                    support: smu,
                    grid_frame: frame.clone(),
                    dry_tonnes: Qty::new(1_000.0),
                    grade_gpt: Grade::from_g_per_t(4.4),
                },
                RealizationBlockSample {
                    block_id: "B2".to_string(),
                    support: smu,
                    grid_frame: frame,
                    dry_tonnes: Qty::new(3_000.0),
                    grade_gpt: Grade::from_g_per_t(2.2),
                },
            ],
        ],
        cutoffs_gpt: vec![Grade::from_g_per_t(1.0), Grade::from_g_per_t(3.0)],
        calibrated: false,
    })
    .expect("certificate valid");
    assert_eq!(cert.rows.len(), 2);
    // At 1.0 g/t cutoff, all 4,000 t included; derived grade = (4000*1 + 6000 + 4400 + 6600)/8000 = 2.625 g/t!
    assert!((cert.rows[0].derived_grade_gpt.g_per_t() - 2.625).abs() < 1e-12);
    assert!(!cert.reserve_disclosure_claim);

    let pack = build_classification_support_pack(&ClassificationSupportInput {
        domain_id: "DOM-BRECCIA-01".to_string(),
        max_range_multiple: Qty::new(1.5),
        blocks: vec![
            ClassificationBlockMetric {
                block_id: "IN-1".to_string(),
                kriging_efficiency: Qty::new(0.72),
                slope_of_regression: Qty::new(0.88),
                drill_spacing_over_range: Qty::new(0.45),
                nearest_sample_over_range: Qty::new(0.60),
            },
            ClassificationBlockMetric {
                block_id: "EXTRAP-1".to_string(),
                kriging_efficiency: Qty::new(0.05),
                slope_of_regression: Qty::new(0.20),
                drill_spacing_over_range: Qty::new(2.40),
                nearest_sample_over_range: Qty::new(2.10), // > 1.5 -> Extrapolated & excluded!
            },
        ],
    })
    .expect("pack valid");
    assert_eq!(pack.included_blocks, 1);
    assert_eq!(pack.extrapolated_block_ids, vec!["EXTRAP-1".to_string()]);
    assert!((pack.mean_kriging_efficiency_included.unwrap().value() - 0.72).abs() < 1e-12);
    assert!(!pack.assigns_resource_class);
    assert!(!pack.reserve_disclosure_claim);
}
