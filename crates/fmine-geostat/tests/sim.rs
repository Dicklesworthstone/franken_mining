//! Integration tests for SGS & Turning-Bands simulation (`BD-239`), regenerate-don't-store bricks
//! and compact SMU summaries (`BD-240`, `G-STRATA-5`), `G-STRATA-11` physical-space regularization,
//! and soft-contact CRN blending (`BD-317`, `GB-12`).

use fmine_core::det;
use fmine_core::hash::blake3_hash;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_geostat::krige::Search;
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::sim::{
    BRICK_NODES, BrickCoord, BrickGridSpec, BrickRegenSpec, ConditioningPoint, CrossCorrelation,
    GaussianMean, NormalScore, NormalScoreTransform, OriginalValue, SgsConfig, SignedDistanceM,
    SkParams, SkResult, SmuSummary, SmuSummaryMeta, SoftContactSpec, SparseBrickSummaryGrid,
    SubCellNode, TailModel, TransformedSubCell, TransitionWidthM, TurningBandsConfig,
    TurningBandsField, ValueSpace, back_transform_and_regularize, background_rng_key,
    blend_soft_contact, blend_soft_contact_fields, brick_merkle_root, regenerate_brick,
    regularize_subcells, sgs_simulate, simple_krige, strata_bg_partition, summarize_smu_ensemble,
    turning_bands_simulate, verify_brick_regeneration,
};
use fmine_geostat::{GeostatError, Length, Qty};

fn pt(p: [f64; 3]) -> [Qty<Length>; 3] {
    [Qty::new(p[0]), Qty::new(p[1]), Qty::new(p[2])]
}

fn iso_ranges(r: f64) -> Ranges {
    Ranges {
        major_m: Qty::new(r),
        semi_m: Qty::new(r),
        minor_m: Qty::new(r),
    }
}

fn default_search(radius: f64) -> Search {
    Search {
        radii: iso_ranges(radius),
        rotation: Rotation::NONE,
        min_samples: 0,
        max_samples: 24,
    }
}

fn base_key(realization: u32) -> RngKey {
    RngKey {
        seed_root: 0x51A7_A001,
        partition: 1,
        domain: 7,
        var_group: 1,
        realization,
        brick: 0,
    }
}

#[test]
fn test_normal_score_roundtrip_monotone_and_tails() {
    let values = [0.15, 0.40, 0.40, 0.85, 1.30, 2.10, 3.80, 6.50, 12.0].map(Qty::new);
    let tails = TailModel::linear(OriginalValue(Qty::new(0.0)), OriginalValue(Qty::new(20.0)));
    let nst = NormalScoreTransform::fit(&values, tails).unwrap();

    // Training normal scores are symmetric around 0 with unit-scale dispersion.
    let scores = nst.training_scores();
    let mean = scores.iter().map(|s| s.value()).sum::<f64>() / scores.len() as f64;
    assert!(mean.abs() < 1e-12, "symmetric Hazen scores mean = {mean}");

    // Strict monotonicity of back-transform across [-4, +4].
    let mut prev = f64::NEG_INFINITY;
    for step in -80..=80 {
        let y = f64::from(step) * 0.05;
        let z = nst
            .back_transform(NormalScore(Qty::new(y)))
            .unwrap()
            .0
            .value();
        assert!(
            z >= prev && (0.0..=20.0).contains(&z),
            "non-monotone or out-of-bounds back-transform at y={y}: z={z}, prev={prev}"
        );
        prev = z;
    }

    // Round-trip at distinct interior values.
    for &v in &[0.15, 0.85, 1.30, 2.10, 3.80, 6.50, 12.0] {
        let y = nst.forward(OriginalValue(Qty::new(v))).unwrap();
        let back = nst.back_transform(y).unwrap().0.value();
        assert!((back - v).abs() < 1e-10, "v={v}, back={back}");
    }

    // Out-of-tail-bounds forward is refused (FMINE-REF-109).
    let err = nst.forward(OriginalValue(Qty::new(-0.1))).unwrap_err();
    assert_eq!(err.to_refusal().code, "FMINE-REF-109");
    let err = nst.forward(OriginalValue(Qty::new(25.0))).unwrap_err();
    assert_eq!(err.to_refusal().code, "FMINE-REF-109");
}

#[test]
fn test_g_strata_11_refuses_transformed_space_averaging_and_proves_jensen_gap() {
    let subcells = [
        SubCellNode {
            volume_m3: Qty::new(10.0),
            dry_density_t_per_m3: Qty::new(2.6),
            grade: Qty::new(0.4),
        },
        SubCellNode {
            volume_m3: Qty::new(10.0),
            dry_density_t_per_m3: Qty::new(4.2),
            grade: Qty::new(5.0),
        },
    ];

    // G-STRATA-11: averaging in any transformed space is refused with FMINE-REF-103.
    for space in [
        ValueSpace::NormalScore,
        ValueSpace::Ilr,
        ValueSpace::Maf,
        ValueSpace::Ppmt,
    ] {
        let err = regularize_subcells(space, &subcells).unwrap_err();
        assert!(matches!(err, GeostatError::NonAdditiveAverage { .. }));
        assert_eq!(err.to_refusal().code, "FMINE-REF-103");
    }

    // Physical-space regularization is mass-conservative and density-weighted (not arithmetic mean 2.7).
    let block = regularize_subcells(ValueSpace::Physical, &subcells).unwrap();
    let want_mass = 10.0 * 2.6 + 10.0 * 4.2; // 68 t
    let want_metal = 10.0 * 2.6 * 0.4 + 10.0 * 4.2 * 5.0; // 220.4
    assert!((block.dry_mass_t.value() - want_mass).abs() < 1e-12);
    assert!((block.contained_metal.value() - want_metal).abs() < 1e-12);
    assert!((block.mean_grade.value() - want_metal / want_mass).abs() < 1e-12);
    assert!((block.mean_grade.value() - 2.7).abs() > 0.5);

    // Strongly right-skewed grade anamorphosis demonstrates Jensen's inequality gap when averaging
    // in normal-score space vs back-transforming first (G-STRATA-11).
    let grade_samples = [0.05, 0.10, 0.20, 0.40, 0.80, 1.60, 4.00, 10.0, 25.0].map(Qty::new);
    let density_samples = [2.4, 2.5, 2.6, 2.7, 2.8, 3.0, 3.3, 3.7, 4.2].map(Qty::new);
    let g_tr = NormalScoreTransform::fit(
        &grade_samples,
        TailModel::linear(OriginalValue(Qty::new(0.0)), OriginalValue(Qty::new(40.0))),
    )
    .unwrap();
    let d_tr = NormalScoreTransform::fit(
        &density_samples,
        TailModel::linear(OriginalValue(Qty::new(2.0)), OriginalValue(Qty::new(5.0))),
    )
    .unwrap();

    let nodes = [
        TransformedSubCell {
            volume_m3: Qty::new(15.625),
            density_score: NormalScore(Qty::new(-1.2)),
            grade_score: NormalScore(Qty::new(-1.2)),
        },
        TransformedSubCell {
            volume_m3: Qty::new(15.625),
            density_score: NormalScore(Qty::new(1.2)),
            grade_score: NormalScore(Qty::new(1.2)),
        },
    ];
    let phys_block = back_transform_and_regularize(&g_tr, &d_tr, &nodes).unwrap();
    // Naive normal-score average would be y = 0.0 -> back-transformed median ~0.80 g/t, grossly understating true block grade!
    let naive_y_avg = g_tr
        .back_transform(NormalScore(Qty::new(0.0)))
        .unwrap()
        .0
        .value();
    assert!(
        phys_block.mean_grade.value() > naive_y_avg * 4.0,
        "physical regularized grade ({:.3}) must exceed naive score-average grade ({:.3}) by Jensen's gap",
        phys_block.mean_grade.value(),
        naive_y_avg
    );
}

#[test]
fn test_sgs_honours_hard_data_and_converges_to_sk_moments() {
    let model = Model::new(
        Qty::new(0.15),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.85),
            ranges: iso_ranges(40.0),
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let sk = SkParams::new(model, default_search(100.0), GaussianMean(Qty::new(0.0))).unwrap();

    let conditioning = [
        ConditioningPoint {
            pos_m: pt([0.0, 0.0, 0.0]),
            value: Qty::new(1.8),
        },
        ConditioningPoint {
            pos_m: pt([30.0, 0.0, 0.0]),
            value: Qty::new(-0.9),
        },
        ConditioningPoint {
            pos_m: pt([15.0, 25.0, 0.0]),
            value: Qty::new(0.4),
        },
    ];
    let targets = [
        pt([0.0, 0.0, 0.0]), // exact datum -> must be honoured to 0 error even with nugget!
        pt([15.0, 5.0, 0.0]), // interior point
        pt([10.0, 12.0, 0.0]), // interior point
        pt([25.0, 15.0, 0.0]), // near edge
    ];

    // Bitwise-identical replay for identical RngKey.
    let cfg0 = SgsConfig {
        sk: sk.clone(),
        rng_key: base_key(0),
    };
    let run_a = sgs_simulate(&cfg0, &conditioning, &targets).unwrap();
    let run_b = sgs_simulate(&cfg0, &conditioning, &targets).unwrap();
    assert_eq!(run_a, run_b);
    assert_eq!(run_a.digest, run_b.digest);

    // Distinct realization ID gives distinct values.
    let cfg1 = SgsConfig {
        sk: sk.clone(),
        rng_key: base_key(1),
    };
    let run_1 = sgs_simulate(&cfg1, &conditioning, &targets).unwrap();
    assert_ne!(run_a.digest, run_1.digest);

    // Exact SK reference at each target.
    let sk_refs: Vec<(f64, f64)> = targets
        .iter()
        .map(|&t| match simple_krige(&sk, &conditioning, t).unwrap() {
            SkResult::Estimate {
                value, variance, ..
            } => (value.value(), variance.value().max(0.0)),
            SkResult::Unestimated { .. } => unreachable!(),
        })
        .collect();

    // Ensemble convergence over R = 400 independent realizations.
    let r_count = 400u32;
    let mut sums = vec![0.0; targets.len()];
    let mut sum_sq = vec![0.0; targets.len()];
    for r in 0..r_count {
        let cfg = SgsConfig {
            sk: sk.clone(),
            rng_key: base_key(r),
        };
        let res = sgs_simulate(&cfg, &conditioning, &targets).unwrap();
        // Hard datum at targets[0] is honoured bit-exactly in every single realization!
        assert_eq!(res.values[0].value(), 1.8);
        for (k, &v) in res.values.iter().enumerate() {
            sums[k] += v.value();
            sum_sq[k] += v.value() * v.value();
        }
    }

    for k in 1..targets.len() {
        let emp_mean = sums[k] / f64::from(r_count);
        let emp_var = sum_sq[k] / f64::from(r_count) - emp_mean * emp_mean;
        let (sk_mean, sk_var) = sk_refs[k];
        assert!(
            (emp_mean - sk_mean).abs() < 0.14,
            "target {k}: SGS ensemble mean {emp_mean:.4} vs SK {sk_mean:.4}"
        );
        assert!(
            (emp_var - sk_var).abs() < 0.16,
            "target {k}: SGS ensemble var {emp_var:.4} vs SK {sk_var:.4}"
        );
    }
}

#[test]
fn test_turning_bands_reproduces_spherical_exponential_gaussian_anisotropic_covariances() {
    let models = [
        (
            "spherical_aniso",
            Model::new(
                Qty::new(0.10),
                vec![Structure {
                    shape: Shape::Spherical,
                    sill: Qty::new(0.90),
                    ranges: Ranges {
                        major_m: Qty::new(60.0),
                        semi_m: Qty::new(30.0),
                        minor_m: Qty::new(15.0),
                    },
                    rotation: Rotation {
                        azimuth_deg: Qty::new(35.0),
                        dip_deg: Qty::new(-15.0),
                        rake_deg: Qty::new(10.0),
                    },
                }],
            )
            .unwrap(),
        ),
        (
            "exponential_iso",
            Model::new(
                Qty::new(0.0),
                vec![Structure {
                    shape: Shape::Exponential,
                    sill: Qty::new(1.0),
                    ranges: iso_ranges(50.0),
                    rotation: Rotation::NONE,
                }],
            )
            .unwrap(),
        ),
        (
            "gaussian_nested",
            Model::new(
                Qty::new(0.05),
                vec![
                    Structure {
                        shape: Shape::Gaussian,
                        sill: Qty::new(0.65),
                        ranges: iso_ranges(40.0),
                        rotation: Rotation::NONE,
                    },
                    Structure {
                        shape: Shape::Spherical,
                        sill: Qty::new(0.30),
                        ranges: iso_ranges(20.0),
                        rotation: Rotation::NONE,
                    },
                ],
            )
            .unwrap(),
        ),
    ];

    let origin = [500_000.0, 4_500_000.0, 1_200.0]; // Realistic UTM coordinates!
    let lags = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [25.0, 15.0, -5.0],
        [0.0, 40.0, 0.0],
        [80.0, 0.0, 0.0],
    ];
    let n_realizations = 400u32;

    for (name, model) in models {
        let mut cov_acc = vec![0.0; lags.len()];
        let mut mean_acc = 0.0;
        for r in 0..n_realizations {
            let cfg = TurningBandsConfig::new(model.clone(), 128, pt(origin), base_key(r)).unwrap();
            let field = TurningBandsField::new(&cfg).unwrap();
            let z0 = field.eval_unconditional(pt(origin)).unwrap().value();
            mean_acc += z0;
            for (k, &lag) in lags.iter().enumerate() {
                let p = pt([origin[0] + lag[0], origin[1] + lag[1], origin[2] + lag[2]]);
                let zp = field.eval_unconditional(p).unwrap().value();
                cov_acc[k] += z0 * zp;
            }
        }
        let emp_mean = mean_acc / f64::from(n_realizations);
        assert!(
            emp_mean.abs() < 0.14,
            "{name}: unconditional mean {emp_mean:.4} drifted from 0"
        );
        for (k, &lag) in lags.iter().enumerate() {
            let emp_cov = cov_acc[k] / f64::from(n_realizations);
            let want_cov = model.covariance(pt(lag)).value();
            assert!(
                (emp_cov - want_cov).abs() < 0.14,
                "{name} lag {lag:?}: empirical cov {emp_cov:.4} vs theoretical {want_cov:.4}"
            );
        }
    }
}

#[test]
fn test_turning_bands_conditional_honours_data_and_matches_sk_moments() {
    let model = Model::new(
        Qty::new(0.20),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.80),
            ranges: iso_ranges(45.0),
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let search = default_search(120.0);
    let sk = SkParams::new(model.clone(), search, GaussianMean(Qty::new(0.0))).unwrap();

    let conditioning = [
        ConditioningPoint {
            pos_m: pt([10.0, 10.0, 0.0]),
            value: Qty::new(1.5),
        },
        ConditioningPoint {
            pos_m: pt([40.0, 10.0, 0.0]),
            value: Qty::new(-1.1),
        },
        ConditioningPoint {
            pos_m: pt([25.0, 35.0, 0.0]),
            value: Qty::new(0.6),
        },
    ];
    let targets = [
        pt([10.0, 10.0, 0.0]), // exact hard datum
        pt([25.0, 15.0, 0.0]), // interior
        pt([32.0, 22.0, 0.0]), // interior
    ];

    let sk_refs: Vec<(f64, f64)> = targets
        .iter()
        .map(|&t| match simple_krige(&sk, &conditioning, t).unwrap() {
            SkResult::Estimate {
                value, variance, ..
            } => (value.value(), variance.value().max(0.0)),
            SkResult::Unestimated { .. } => unreachable!(),
        })
        .collect();

    let r_count = 350u32;
    let mut sums = vec![0.0; targets.len()];
    let mut sum_sq = vec![0.0; targets.len()];
    for r in 0..r_count {
        let cfg = TurningBandsConfig::new(model.clone(), 128, pt([0.0; 3]), base_key(r)).unwrap();
        let res = turning_bands_simulate(
            &cfg,
            &search,
            GaussianMean(Qty::new(0.0)),
            &conditioning,
            &targets,
        )
        .unwrap();
        // Exact data honouring even with 20% nugget!
        assert!(
            (res.values[0].value() - 1.5).abs() < 1e-12,
            "hard datum mismatch: {}",
            res.values[0].value()
        );
        for (k, &v) in res.values.iter().enumerate() {
            sums[k] += v.value();
            sum_sq[k] += v.value() * v.value();
        }
    }

    for k in 1..targets.len() {
        let emp_mean = sums[k] / f64::from(r_count);
        let emp_var = sum_sq[k] / f64::from(r_count) - emp_mean * emp_mean;
        let (sk_mean, sk_var) = sk_refs[k];
        assert!(
            (emp_mean - sk_mean).abs() < 0.14,
            "TB target {k}: mean {emp_mean:.4} vs SK {sk_mean:.4}"
        );
        assert!(
            (emp_var - sk_var).abs() < 0.16,
            "TB target {k}: var {emp_var:.4} vs SK {sk_var:.4}"
        );
    }
}

#[test]
fn test_brick_regeneration_is_bitwise_identical_continuous_across_faces_and_enforces_g_strata_5() {
    // Storage budget check (plan §13.5, BD-240): <= 64 B per SMU block.
    assert!(std::mem::size_of::<SmuSummary>() <= 64);

    let model = Model::new(
        Qty::new(0.0),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(1.0),
            ranges: iso_ranges(40.0),
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let spec = BrickRegenSpec {
        spec_hash: blake3_hash(b"test-belief-spec-v1"),
        seed_root: 0xBEEF_CAFE,
        partition: 1,
        domain: 2,
        var_group: 1,
        model,
        n_lines: 128,
        search: default_search(80.0),
        prior_mean: GaussianMean(Qty::new(0.0)),
        grid: BrickGridSpec::new(pt([1000.0, 2000.0, 100.0]), pt([2.5, 2.5, 2.5])).unwrap(),
    };
    let conditioning = [ConditioningPoint {
        pos_m: pt([1010.0, 2010.0, 110.0]),
        value: Qty::new(0.75),
    }];

    let c0 = BrickCoord::new(0, 0, 0).unwrap();
    let c1 = BrickCoord::new(1, 0, 0).unwrap();

    // Bit-identical independent regeneration.
    let b0_a = regenerate_brick(&spec, 42, c0, &conditioning).unwrap();
    let b0_b = regenerate_brick(&spec, 42, c0, &conditioning).unwrap();
    assert_eq!(b0_a.values.len(), BRICK_NODES);
    assert_eq!(b0_a, b0_b);
    verify_brick_regeneration(b0_a.digest, &b0_b).unwrap();

    // G-STRATA-5: tampering a single node value is refused with FMINE-REF-505.
    let mut tampered = b0_a.clone();
    tampered.values[123] = Qty::new(tampered.values[123].value() + 1e-9);
    let err = verify_brick_regeneration(b0_a.digest, &tampered).unwrap_err();
    assert!(matches!(err, GeostatError::DigestMismatch { .. }));
    assert_eq!(err.to_refusal().code, "FMINE-REF-505");

    // G-STRATA-5: mismatched expected digest against an intact brick is also refused.
    let b1 = regenerate_brick(&spec, 42, c1, &conditioning).unwrap();
    let err = verify_brick_regeneration(b0_a.digest, &b1).unwrap_err();
    assert_eq!(err.to_refusal().code, "FMINE-REF-505");

    // Merkle root is order-independent and tamper-sensitive.
    let root_ab = brick_merkle_root(&[(c0, b0_a.digest), (c1, b1.digest)]);
    let root_ba = brick_merkle_root(&[(c1, b1.digest), (c0, b0_a.digest)]);
    assert_eq!(root_ab, root_ba);
    let root_only_a = brick_merkle_root(&[(c0, b0_a.digest)]);
    assert_ne!(root_ab, root_only_a);

    // Continuity across shared face between brick (0,0,0) ix=7 and brick (1,0,0) ix=0 (spacing 2.5 m, range 40 m):
    // theoretical correlation is 1 - 1.5*(2.5/40) + 0.5*(2.5/40)^3 ≈ 0.906!
    let mut sum_xy = 0.0;
    let mut sum_x2 = 0.0;
    let mut sum_y2 = 0.0;
    for r in 0..80u32 {
        let left = regenerate_brick(&spec, r, c0, &[]).unwrap();
        let right = regenerate_brick(&spec, r, c1, &[]).unwrap();
        for iy in 0..8 {
            for iz in 0..8 {
                let x = left.values[7 * 64 + iy * 8 + iz].value();
                let y = right.values[iy * 8 + iz].value();
                sum_xy += x * y;
                sum_x2 += x * x;
                sum_y2 += y * y;
            }
        }
    }
    let face_corr = sum_xy / det::sqrt(sum_x2 * sum_y2);
    assert!(
        face_corr > 0.85,
        "adjacent bricks must be continuous across shared face (got corr = {face_corr:.4}, expected ~0.91)"
    );

    // Compact SMU summary accuracy check.
    let ensemble = [0.2, 0.5, 0.9, 1.1, 1.5, 2.0, 2.5, 3.0, 4.0, 6.0].map(Qty::new);
    let meta = SmuSummaryMeta {
        cutoffs: [0.5, 1.0, 2.0, 5.0].map(Qty::new),
        distance_to_data_m: Qty::new(12.5),
        domain_probs: [0.75, 0.25, 0.0, 0.0].map(Qty::new),
        domain_ids: [1, 2, 0, 0],
        soft_contact: true,
    };
    let summary = summarize_smu_ensemble(&ensemble, &meta).unwrap();
    assert!((f64::from(summary.e_type) - 2.17).abs() < 1e-4);
    assert!((f64::from(summary.prob_above_cutoffs[0]) - 0.8).abs() < 1e-5);
    assert!((f64::from(summary.prob_above_cutoffs[1]) - 0.7).abs() < 1e-5);
    assert!((f64::from(summary.prob_above_cutoffs[2]) - 0.4).abs() < 1e-5);
    assert!((f64::from(summary.prob_above_cutoffs[3]) - 0.1).abs() < 1e-5);
    assert_eq!(summary.realization_count, 10);
    assert_eq!(summary.flags, 3);
}

#[test]
fn test_soft_contact_preserves_unit_variance_and_bd317_5m_shift_correlation_ge_090() {
    // Verify background stream key is domain-agnostic ("strata_bg", domain = 0).
    let bg_key = background_rng_key(99, 3, 12, 0);
    assert_eq!(bg_key.partition, strata_bg_partition());
    assert_eq!(bg_key.domain, 0);

    // 1. Unit-variance preservation proof across signed distances for correlated standard normals (rho_ab = 0.6).
    let rho_ab = 0.60;
    let spec = SoftContactSpec::new(
        TransitionWidthM(Qty::new(10.0)),
        CrossCorrelation(Qty::new(rho_ab)),
    )
    .unwrap();
    let mut rng = PhiloxStream::new(bg_key);
    let n_draws = 4_000usize;
    let sqrt_comp = det::sqrt(1.0 - rho_ab * rho_ab);
    let mut za = Vec::with_capacity(n_draws);
    let mut zb = Vec::with_capacity(n_draws);
    for _ in 0..n_draws {
        let u1 = rng.next_normal();
        let u2 = rng.next_normal();
        za.push(Qty::new(u1));
        zb.push(Qty::new(rho_ab * u1 + sqrt_comp * u2));
    }
    for &phi in &[-30.0, -5.0, 0.0, 5.0, 30.0] {
        let phis = vec![Qty::new(phi); n_draws];
        let blended = blend_soft_contact_fields(&za, &zb, &phis, &spec).unwrap();
        let mean = blended.iter().map(|v| v.value()).sum::<f64>() / n_draws as f64;
        let var = blended
            .iter()
            .map(|&v| (v.value() - mean) * (v.value() - mean))
            .sum::<f64>()
            / n_draws as f64;
        assert!(
            (var - 1.0).abs() < 0.08,
            "soft-contact variance at phi={phi} m drifted from 1.0: got {var:.4}"
        );
    }

    // 2. BD-317 acceptance test: 5 m L1 contact shift across a 3D panel straddling x = 0 preserves
    // paired realization correlation rho >= 0.90 when keyed on the domain-agnostic background stream.
    let model_a = Model::new(
        Qty::new(0.05),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.95),
            ranges: Ranges {
                major_m: Qty::new(60.0),
                semi_m: Qty::new(45.0),
                minor_m: Qty::new(30.0),
            },
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let model_b = Model::new(
        Qty::new(0.10),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.90),
            ranges: Ranges {
                major_m: Qty::new(50.0),
                semi_m: Qty::new(40.0),
                minor_m: Qty::new(25.0),
            },
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();

    // 4x4x4 panel of 2.5 m sub-cells spanning x in [-30, +30] m across the contact x = 0 -> x = 5 m.
    let mut coords = Vec::new();
    for ix in -6..6 {
        for iy in 0..4 {
            for iz in 0..2 {
                coords.push(pt([
                    (f64::from(ix) + 0.5) * 5.0,
                    (f64::from(iy) + 0.5) * 5.0,
                    (f64::from(iz) + 0.5) * 5.0,
                ]));
            }
        }
    }
    let phi_before: Vec<_> = coords.iter().map(|c| c[0]).collect();
    let phi_after: Vec<_> = coords
        .iter()
        .map(|c| Qty::new(c[0].value() - 5.0))
        .collect(); // 5 m contact shift!

    let blend_spec = SoftContactSpec::new(
        TransitionWidthM(Qty::new(8.0)),
        CrossCorrelation(Qty::new(0.95)),
    )
    .unwrap();
    let r_count = 160u32;
    let mut metal_before = Vec::with_capacity(r_count as usize);
    let mut metal_after = Vec::with_capacity(r_count as usize);

    for r in 0..r_count {
        // Shared domain-agnostic background Philox key ("strata_bg", domain = 0) drives BOTH domains!
        let bg = background_rng_key(0xBD31_7001, 1, r, 0);
        let cfg_a = TurningBandsConfig::new(model_a.clone(), 96, pt([0.0; 3]), bg).unwrap();
        let cfg_b = TurningBandsConfig::new(model_b.clone(), 96, pt([0.0; 3]), bg).unwrap();
        let field_a = TurningBandsField::new(&cfg_a).unwrap();
        let field_b = TurningBandsField::new(&cfg_b).unwrap();

        let vals_a: Vec<_> = coords
            .iter()
            .map(|&p| field_a.eval_unconditional(p).unwrap())
            .collect();
        let vals_b: Vec<_> = coords
            .iter()
            .map(|&p| field_b.eval_unconditional(p).unwrap())
            .collect();

        let z_before =
            blend_soft_contact_fields(&vals_a, &vals_b, &phi_before, &blend_spec).unwrap();
        let z_after = blend_soft_contact_fields(&vals_a, &vals_b, &phi_after, &blend_spec).unwrap();

        // Lognormal back-transform to physical metal (g/t) and sum across the panel.
        let m_before: f64 = z_before.iter().map(|&z| det::exp(0.5 * z.value())).sum();
        let m_after: f64 = z_after.iter().map(|&z| det::exp(0.5 * z.value())).sum();
        metal_before.push(m_before);
        metal_after.push(m_after);
    }

    let mean_b = metal_before.iter().sum::<f64>() / f64::from(r_count);
    let mean_a = metal_after.iter().sum::<f64>() / f64::from(r_count);
    let mut cov = 0.0;
    let mut var_b = 0.0;
    let mut var_a = 0.0;
    for (&mb, &ma) in metal_before.iter().zip(&metal_after) {
        let db = mb - mean_b;
        let da = ma - mean_a;
        cov += db * da;
        var_b += db * db;
        var_a += da * da;
    }
    let paired_rho = cov / det::sqrt(var_b * var_a);
    assert!(
        paired_rho >= 0.90,
        "BD-317 requires paired realization correlation >= 0.90 across a 5 m contact shift, got {paired_rho:.4}"
    );
}

#[test]
fn test_simulation_refusals_cover_domain_and_singularity() {
    let model = Model::new(
        Qty::new(0.1),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.9),
            ranges: iso_ranges(30.0),
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let sk = SkParams::new(
        model.clone(),
        default_search(60.0),
        GaussianMean(Qty::new(0.0)),
    )
    .unwrap();
    let cfg = SgsConfig {
        sk,
        rng_key: base_key(0),
    };

    // Duplicate targets are refused with FMINE-REF-109.
    let err = sgs_simulate(&cfg, &[], &[pt([1.0, 2.0, 3.0]), pt([1.0, 2.0, 3.0])]).unwrap_err();
    assert_eq!(err.to_refusal().code, "FMINE-REF-109");

    // Duplicate conditioning data at a target are refused as singular (FMINE-REF-202).
    let dup_cond = [
        ConditioningPoint {
            pos_m: pt([1.0, 2.0, 3.0]),
            value: Qty::new(0.5),
        },
        ConditioningPoint {
            pos_m: pt([1.0, 2.0, 3.0]),
            value: Qty::new(0.7),
        },
    ];
    let err = sgs_simulate(&cfg, &dup_cond, &[pt([1.0, 2.0, 3.0])]).unwrap_err();
    assert_eq!(err.to_refusal().code, "FMINE-REF-202");

    // Invalid turning-bands line count, non-finite prior_mean with conditioning, invalid search with empty
    // conditioning, and anti-correlated soft-contact rho = -1.0 refused.
    assert_eq!(
        TurningBandsConfig::new(model.clone(), 0, pt([0.0; 3]), base_key(0))
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );
    let valid_tb = TurningBandsConfig::new(model, 32, pt([0.0; 3]), base_key(0)).unwrap();
    assert_eq!(
        turning_bands_simulate(
            &valid_tb,
            &default_search(50.0),
            GaussianMean(Qty::new(f64::NAN)),
            &[ConditioningPoint {
                pos_m: pt([0.0, 0.0, 0.0]),
                value: Qty::new(1.0),
            }],
            &[pt([5.0, 0.0, 0.0])],
        )
        .unwrap_err()
        .to_refusal()
        .code,
        "FMINE-REF-109"
    );
    let bad_search = Search {
        radii: iso_ranges(50.0),
        rotation: Rotation::NONE,
        min_samples: 0,
        max_samples: 0,
    };
    assert_eq!(
        turning_bands_simulate(
            &valid_tb,
            &bad_search,
            GaussianMean(Qty::new(0.0)),
            &[],
            &[pt([5.0, 0.0, 0.0])],
        )
        .unwrap_err()
        .to_refusal()
        .code,
        "FMINE-REF-109"
    );
    assert_eq!(
        SoftContactSpec::new(
            TransitionWidthM(Qty::new(5.0)),
            CrossCorrelation(Qty::new(-1.0))
        )
        .unwrap_err()
        .to_refusal()
        .code,
        "FMINE-REF-109"
    );
    assert_eq!(
        blend_soft_contact(
            NormalScore(Qty::new(0.0)),
            NormalScore(Qty::new(0.0)),
            SignedDistanceM(Qty::new(f64::NAN)),
            &SoftContactSpec::new(
                TransitionWidthM(Qty::new(5.0)),
                CrossCorrelation(Qty::new(0.5))
            )
            .unwrap()
        )
        .unwrap_err()
        .to_refusal()
        .code,
        "FMINE-REF-109"
    );
    assert_eq!(
        BrickCoord::new(2_000_000, 0, 0)
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );
    // Domain probabilities summing above 1.0 are refused.
    let bad_meta = SmuSummaryMeta {
        cutoffs: [0.5, 1.0, 2.0, 5.0].map(Qty::new),
        distance_to_data_m: Qty::new(10.0),
        domain_probs: [0.7, 0.6, 0.0, 0.0].map(Qty::new),
        domain_ids: [1, 2, 0, 0],
        soft_contact: false,
    };
    assert_eq!(
        summarize_smu_ensemble(&[1.0, 2.0].map(Qty::new), &bad_meta)
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-109"
    );
}

#[test]
fn test_bitwise_portable_golden_digests_sgs_turning_bands_and_bricks() {
    // Pinned BitwisePortable golden digests (BD-239): verified bit-identical in debug and release on
    // aarch64-apple-darwin (`xtask check-det` enforces zero std transcendentals) and pinned for
    // cross-architecture verification on x86_64-unknown-linux-gnu.
    let model = Model::new(
        Qty::new(0.08),
        vec![
            Structure {
                shape: Shape::Spherical,
                sill: Qty::new(0.42),
                ranges: Ranges {
                    major_m: Qty::new(65.0),
                    semi_m: Qty::new(35.0),
                    minor_m: Qty::new(18.0),
                },
                rotation: Rotation {
                    azimuth_deg: Qty::new(32.5),
                    dip_deg: Qty::new(-18.0),
                    rake_deg: Qty::new(11.0),
                },
            },
            Structure {
                shape: Shape::Exponential,
                sill: Qty::new(0.30),
                ranges: iso_ranges(45.0),
                rotation: Rotation::NONE,
            },
            Structure {
                shape: Shape::Gaussian,
                sill: Qty::new(0.20),
                ranges: iso_ranges(28.0),
                rotation: Rotation::NONE,
            },
        ],
    )
    .unwrap();

    let conditioning = [
        ConditioningPoint {
            pos_m: pt([500_000.0, 4_500_000.0, 1_200.0]),
            value: Qty::new(1.45),
        },
        ConditioningPoint {
            pos_m: pt([500_032.0, 4_500_014.0, 1_194.0]),
            value: Qty::new(-0.85),
        },
        ConditioningPoint {
            pos_m: pt([500_015.0, 4_500_040.0, 1_208.0]),
            value: Qty::new(0.32),
        },
        ConditioningPoint {
            pos_m: pt([500_048.0, 4_500_031.0, 1_189.0]),
            value: Qty::new(-1.12),
        },
    ];
    let targets = [
        pt([500_000.0, 4_500_000.0, 1_200.0]),
        pt([500_010.0, 4_500_005.0, 1_198.0]),
        pt([500_022.0, 4_500_019.0, 1_195.0]),
        pt([500_038.0, 4_500_027.0, 1_202.0]),
        pt([500_005.0, 4_500_033.0, 1_206.0]),
        pt([500_044.0, 4_500_008.0, 1_191.0]),
        pt([500_019.0, 4_500_048.0, 1_211.0]),
        pt([500_055.0, 4_500_042.0, 1_185.0]),
    ];

    let search = Search {
        radii: Ranges {
            major_m: Qty::new(120.0),
            semi_m: Qty::new(90.0),
            minor_m: Qty::new(60.0),
        },
        rotation: Rotation {
            azimuth_deg: Qty::new(32.5),
            dip_deg: Qty::new(-18.0),
            rake_deg: Qty::new(11.0),
        },
        min_samples: 0,
        max_samples: 16,
    };

    let sk = SkParams::new(model.clone(), search, GaussianMean(Qty::new(0.0))).unwrap();
    let sgs = sgs_simulate(
        &SgsConfig {
            sk,
            rng_key: base_key(17),
        },
        &conditioning,
        &targets,
    )
    .unwrap();

    let tb_cfg = TurningBandsConfig::new(
        model.clone(),
        64,
        pt([500_000.0, 4_500_000.0, 1_200.0]),
        base_key(17),
    )
    .unwrap();
    let tb = turning_bands_simulate(
        &tb_cfg,
        &search,
        GaussianMean(Qty::new(0.0)),
        &conditioning,
        &targets,
    )
    .unwrap();

    let brick_spec = BrickRegenSpec {
        spec_hash: blake3_hash(b"bd239-golden-belief-spec-v1"),
        seed_root: 0x51A7_A239,
        partition: 1,
        domain: 7,
        var_group: 1,
        model,
        n_lines: 64,
        search,
        prior_mean: GaussianMean(Qty::new(0.0)),
        grid: BrickGridSpec::new(pt([500_000.0, 4_500_000.0, 1_180.0]), pt([5.0, 5.0, 5.0]))
            .unwrap(),
    };
    let c0 = BrickCoord::new(0, 0, 0).unwrap();
    let c1 = BrickCoord::new(1, 0, 0).unwrap();
    let b0 = regenerate_brick(&brick_spec, 17, c0, &conditioning).unwrap();
    let b1 = regenerate_brick(&brick_spec, 17, c1, &conditioning).unwrap();
    let merkle = brick_merkle_root(&[(c0, b0.digest), (c1, b1.digest)]);

    assert_eq!(
        sgs.digest.to_hex(),
        "f5ed3eb54e641f8448c8e1f615e8170d682bbbe031501fe690fb9fc83c4b50c6",
        "SGS BitwisePortable golden digest drifted"
    );
    assert_eq!(
        tb.digest.to_hex(),
        "e2c99a4642dba92115e4c989b80a18729c137541dd38ed68ff4a10b9478db4aa",
        "Turning-Bands BitwisePortable golden digest drifted"
    );
    assert_eq!(
        merkle.to_hex(),
        "7142557a987e8ca93c6d9e3b4328541d18d0604b01cce4ba03eddf4020285b20",
        "Brick Merkle root BitwisePortable golden digest drifted"
    );
}

#[test]
fn test_vdb_sparse_brick_summary_grid_leaf_alignment_budget_and_g_strata_5() {
    let model = Model::new(
        Qty::new(0.05),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.95),
            ranges: iso_ranges(50.0),
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let conditioning = vec![
        ConditioningPoint {
            pos_m: pt([15.0, 15.0, 15.0]),
            value: Qty::new(0.8),
        },
        ConditioningPoint {
            pos_m: pt([55.0, 25.0, 20.0]),
            value: Qty::new(-0.5),
        },
    ];
    let search = Search {
        radii: iso_ranges(120.0),
        rotation: Rotation::NONE,
        min_samples: 1,
        max_samples: 8,
    };
    let grid = BrickGridSpec::new(pt([0.0, 0.0, 0.0]), pt([5.0, 5.0, 5.0])).unwrap();
    let spec_hash = blake3_hash(b"bd240-vdb-sparse-brick-spec-v1");
    let spec = BrickRegenSpec {
        spec_hash,
        seed_root: 0xBD24_0001,
        partition: 1,
        domain: 3,
        var_group: 1,
        model,
        n_lines: 32,
        search,
        prior_mean: GaussianMean(Qty::new(0.0)),
        grid,
    };

    // Monotone physical-space grade samples for normal-score back-transform.
    let samples: Vec<_> = (1..=32).map(|k| Qty::new(0.25 * f64::from(k))).collect();
    let tails = TailModel::linear(OriginalValue(Qty::new(0.0)), OriginalValue(Qty::new(10.0)));
    let nst = NormalScoreTransform::fit(&samples, tails).unwrap();
    let meta = SmuSummaryMeta {
        cutoffs: [
            Qty::new(1.0),
            Qty::new(2.0),
            Qty::new(4.0),
            Qty::new(f64::INFINITY),
        ],
        distance_to_data_m: Qty::new(0.0),
        domain_probs: [Qty::new(1.0), Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
        domain_ids: [3, 0, 0, 0],
        soft_contact: false,
    };

    let mut store = SparseBrickSummaryGrid::new(spec_hash, grid).unwrap();
    let active_coords = [
        BrickCoord::new(0, 0, 0).unwrap(),
        BrickCoord::new(1, 0, 0).unwrap(),
        BrickCoord::new(-1, 0, -1).unwrap(),
    ];
    for &c in &active_coords {
        let _ = store
            .populate_brick(&spec, c, 4, &conditioning, &nst, &meta)
            .unwrap();
    }

    // 1. Exact 1-to-1 leaf alignment: 3 active 8x8x8 bricks => 3 VdbGrid leaves, 1536 active voxels.
    assert_eq!(store.active_brick_count(), 3);
    assert_eq!(store.active_voxel_count(), (3 * BRICK_NODES) as u64);
    let stats = store.memory_stats();
    assert_eq!(stats.leaves, 3);
    assert_eq!(stats.active, 1_536);
    assert!(
        stats.bytes_per_active.value() <= 64.0,
        "VdbGrid resident summary bytes/active {:.2} exceeded 64 B/block budget",
        stats.bytes_per_active.value()
    );

    // 2. Unpopulated air/waste brick stays absent (0 wasted leaves); negative brick voxel is present.
    assert!(store.get_summary([16, 0, 0]).is_none());
    let neg_summary = store
        .get_summary([-8, 0, -8])
        .expect("negative brick (-1,0,-1) origin voxel must be active");
    assert_eq!(neg_summary.realization_count, 4);
    assert_eq!(neg_summary.flags & 1, 1);
    assert!(neg_summary.p10_metal <= neg_summary.p50_metal);
    assert!(neg_summary.p50_metal <= neg_summary.p90_metal);
    assert!(neg_summary.distance_to_data_m > 0.0);

    // 3. On-demand regeneration verifies G-STRATA-5 identically and matches brick_merkle_root.
    let mut direct_pairs = Vec::new();
    for &c in &active_coords {
        let regen = store
            .regenerate_verified_brick(&spec, 2, c, &conditioning)
            .unwrap();
        assert_eq!(regen.values.len(), BRICK_NODES);
        direct_pairs.push((c, regen.digest));
    }
    assert_eq!(
        store.merkle_root_for_realization(2),
        brick_merkle_root(&direct_pairs)
    );

    // 4. Tampered seed or mismatched spec_hash refuses with G-STRATA-5 (FMINE-REF-505).
    let mut tampered_seed = spec.clone();
    tampered_seed.seed_root ^= 1;
    let err_seed = store
        .regenerate_verified_brick(&tampered_seed, 2, active_coords[0], &conditioning)
        .unwrap_err();
    assert_eq!(err_seed.to_refusal().code, "FMINE-REF-505");

    let mut tampered_hash = spec;
    tampered_hash.spec_hash = blake3_hash(b"wrong-spec-hash");
    let err_hash = store
        .regenerate_verified_brick(&tampered_hash, 2, active_coords[0], &conditioning)
        .unwrap_err();
    assert_eq!(err_hash.to_refusal().code, "FMINE-REF-505");

    // Unpopulated brick refuses with Invalid.
    let err_missing = store
        .regenerate_verified_brick(
            &tampered_seed,
            0,
            BrickCoord::new(5, 5, 5).unwrap(),
            &conditioning,
        )
        .unwrap_err();
    assert!(matches!(err_missing, GeostatError::Invalid { .. }));
}
