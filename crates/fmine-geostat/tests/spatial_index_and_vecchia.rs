//! Strata `NB-21.1` verification suite:
//! 1. Rotated 20:1 anisotropic Morton/Ball-Tree bit-identical parity vs brute-force scan across
//!    unconstrained `k`-NN, octant caps, per-hole caps, and permutation-invariant tie-breaking.
//! 2. Maximin-ordered Vecchia DAG sparse precision Cholesky exact parity vs dense Cholesky
//!    (`D_KL`, `ln|Σ|`, marginal variance, log-likelihood), non-SPD refusal (`FMINE-REF-207`),
//!    and large-N `MortonCoarseToFine` scaling.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeMap;

use fmine_claim::SpatialSupport;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::RefusalCode;
use fmine_geostat::krige::{BlockSupport, Kriged, OkParams, Search, ordinary, ordinary_indexed};
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::samples::{Sample, SampleSet};
use fmine_geostat::spatial_index::{AnisotropicSpatialIndex, SearchConstraints, TieBreakMode};
use fmine_geostat::vecchia::{VecchiaConfig, VecchiaFactor, VecchiaOrdering};
use fmine_geostat::{GeostatError, Qty};

fn rotated_20_to_1_model_and_search() -> (Model, Search) {
    let rotation = Rotation {
        azimuth_deg: Qty::new(37.0),
        dip_deg: Qty::new(-28.0),
        rake_deg: Qty::new(14.0),
    };
    let ranges = Ranges {
        major_m: Qty::new(400.0),
        semi_m: Qty::new(80.0),
        minor_m: Qty::new(20.0),
    };
    let model = Model::new(
        Qty::new(0.15),
        vec![
            Structure {
                shape: Shape::Spherical,
                sill: Qty::new(0.55),
                ranges,
                rotation,
            },
            Structure {
                shape: Shape::Exponential,
                sill: Qty::new(0.30),
                ranges: Ranges {
                    major_m: Qty::new(200.0),
                    semi_m: Qty::new(40.0),
                    minor_m: Qty::new(10.0),
                },
                rotation,
            },
        ],
    )
    .expect("valid 20:1 anisotropic model");
    let search = Search {
        radii: ranges,
        rotation,
        min_samples: 2,
        max_samples: 16,
    };
    (model, search)
}

#[test]
fn anisotropic_20_to_1_ball_tree_matches_brute_force_bit_for_bit_with_caps_and_tie_breaks() {
    let (model, search) = rotated_20_to_1_model_and_search();
    let params = OkParams::new(model, search, BlockSupport::Point).expect("ok params");

    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0x5354_5241_5441_2101,
        partition: 1,
        domain: 1,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    const N_HOLES: usize = 60;
    const SAMPLES_PER_HOLE: usize = 20;
    let holes: Vec<String> = (0..N_HOLES).map(|h| format!("DDH-{h:03}")).collect();
    let mut samples = Vec::with_capacity(N_HOLES * SAMPLES_PER_HOLE);
    let mut interval_ids = Vec::with_capacity(N_HOLES * SAMPLES_PER_HOLE);

    for h in 0..N_HOLES {
        let collar_e = rng.next_f64_open01() * 1_000.0;
        let collar_n = rng.next_f64_open01() * 1_000.0;
        let collar_z = 500.0 + rng.next_f64_open01() * 60.0;
        for j in 0..SAMPLES_PER_HOLE {
            let depth = (j as f64) * 4.0;
            let grade = 0.5 + 4.0 * rng.next_f64_open01();
            samples.push(Sample {
                east_m: Qty::new(collar_e + depth * 0.05),
                north_m: Qty::new(collar_n - depth * 0.03),
                up_m: Qty::new(collar_z - depth),
                value: Qty::new(grade),
                hole: h as u32,
            });
            interval_ids.push(format!("IV-{h:03}-{j:03}"));
        }
    }

    let sample_set = SampleSet::new(
        "EPSG:32611",
        SpatialSupport::Composite { length_mm: 4000 },
        holes.clone(),
        samples.clone(),
    )
    .expect("sample set");

    let index = AnisotropicSpatialIndex::build(
        &sample_set,
        search.radii,
        search.rotation,
        Some(interval_ids.clone()),
    )
    .expect("build ball tree");
    assert_eq!(index.len(), samples.len());

    const N_TARGETS: usize = 100;
    let mut total_pruned = 0_usize;
    let mut total_evals = 0_usize;
    let mut max_abs_diff = 0.0_f64;

    let unconstrained = SearchConstraints::unconstrained(search.min_samples, search.max_samples);
    let octant_cap = SearchConstraints {
        max_per_octant: Some(2),
        ..unconstrained
    };
    let hole_cap = SearchConstraints {
        max_per_hole: Some(2),
        ..unconstrained
    };
    let joint_caps = SearchConstraints {
        max_per_octant: Some(3),
        max_per_hole: Some(2),
        tie_break: TieBreakMode::HoleAndInterval,
        ..unconstrained
    };

    for _ in 0..N_TARGETS {
        let target = [
            Qty::new(rng.next_f64_open01() * 1_000.0),
            Qty::new(rng.next_f64_open01() * 1_000.0),
            Qty::new(420.0 + rng.next_f64_open01() * 140.0),
        ];

        // 1. Unconstrained k-NN: bit-identical neighbour list AND bit-identical DeclaredOk kriging!
        let (hits_tree, stats) = index.query(target, &unconstrained).expect("tree query");
        let hits_bf = index
            .brute_force_query(&sample_set, target, &unconstrained)
            .expect("bf query");
        assert_eq!(
            hits_tree, hits_bf,
            "unconstrained k-NN must be bit-identical"
        );
        total_pruned += stats.nodes_pruned;
        total_evals += stats.points_evaluated;

        let ok_bf = ordinary(&params, &sample_set, target).expect("bf ok");
        let ok_idx =
            ordinary_indexed(&params, &index, &sample_set, target, &unconstrained).expect("idx ok");
        assert_eq!(
            ok_idx, ok_bf,
            "indexed DeclaredOk must be 100% bit-identical to brute-force ordinary()"
        );
        if let (Kriged::Estimate { value: v1, .. }, Kriged::Estimate { value: v2, .. }) =
            (&ok_idx, &ok_bf)
        {
            let diff = (v1.value() - v2.value()).abs();
            if diff > max_abs_diff {
                max_abs_diff = diff;
            }
        }

        // 2. Octant-capped search: bit-identical to brute force and obeys <= 2 per octant.
        let (oct_tree, _) = index.query(target, &octant_cap).expect("oct tree");
        let oct_bf = index
            .brute_force_query(&sample_set, target, &octant_cap)
            .expect("oct bf");
        assert_eq!(oct_tree, oct_bf);
        let mut oct_counts = [0_usize; 8];
        for h in &oct_tree {
            oct_counts[usize::from(h.octant)] += 1;
            assert!(oct_counts[usize::from(h.octant)] <= 2);
        }

        // 3. Per-hole-capped search: bit-identical to brute force and obeys <= 2 per hole.
        let (hole_tree, _) = index.query(target, &hole_cap).expect("hole tree");
        let hole_bf = index
            .brute_force_query(&sample_set, target, &hole_cap)
            .expect("hole bf");
        assert_eq!(hole_tree, hole_bf);
        let mut hcounts: BTreeMap<u32, usize> = BTreeMap::new();
        for h in &hole_tree {
            let c = hcounts.entry(h.hole).or_insert(0);
            *c += 1;
            assert!(*c <= 2);
        }

        // 4. Joint octant + per-hole caps with HoleAndInterval tie-break.
        let (joint_tree, _) = index.query(target, &joint_caps).expect("joint tree");
        let joint_bf = index
            .brute_force_query(&sample_set, target, &joint_caps)
            .expect("joint bf");
        assert_eq!(joint_tree, joint_bf);
    }

    assert!(
        total_pruned > 0,
        "ball tree must prune subtrees on 1200-point 20:1 grid"
    );
    assert!(
        total_evals < N_TARGETS * samples.len(),
        "ball tree must evaluate strictly fewer points than brute force: evals={total_evals} vs {}",
        N_TARGETS * samples.len()
    );

    // 5. Permutation invariance under exact distance ties with TieBreakMode::HoleAndInterval.
    let tie_holes = vec!["H-B".to_string(), "H-A".to_string()];
    let tie_samples = vec![
        Sample {
            east_m: Qty::new(10.0),
            north_m: Qty::new(0.0),
            up_m: Qty::new(0.0),
            value: Qty::new(2.0),
            hole: 0,
        },
        Sample {
            east_m: Qty::new(-10.0),
            north_m: Qty::new(0.0),
            up_m: Qty::new(0.0),
            value: Qty::new(4.0),
            hole: 1,
        },
    ];
    let tie_ivs = vec!["IV-2".to_string(), "IV-1".to_string()];
    let ss_a = SampleSet::new(
        "EPSG:32611",
        SpatialSupport::PointCore,
        tie_holes.clone(),
        tie_samples.clone(),
    )
    .unwrap();
    let ss_b = SampleSet::new(
        "EPSG:32611",
        SpatialSupport::PointCore,
        tie_holes,
        vec![tie_samples[1], tie_samples[0]],
    )
    .unwrap();
    let idx_a = AnisotropicSpatialIndex::build(
        &ss_a,
        Ranges {
            major_m: Qty::new(50.0),
            semi_m: Qty::new(50.0),
            minor_m: Qty::new(50.0),
        },
        Rotation::NONE,
        Some(tie_ivs.clone()),
    )
    .unwrap();
    let idx_b = AnisotropicSpatialIndex::build(
        &ss_b,
        Ranges {
            major_m: Qty::new(50.0),
            semi_m: Qty::new(50.0),
            minor_m: Qty::new(50.0),
        },
        Rotation::NONE,
        Some(vec![tie_ivs[1].clone(), tie_ivs[0].clone()]),
    )
    .unwrap();
    let tie_c = SearchConstraints {
        tie_break: TieBreakMode::HoleAndInterval,
        ..SearchConstraints::unconstrained(1, 1)
    };
    let origin = [Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)];
    let (hit_a, _) = idx_a.query(origin, &tie_c).unwrap();
    let (hit_b, _) = idx_b.query(origin, &tie_c).unwrap();
    assert_eq!(ss_a.holes()[hit_a[0].hole as usize], "H-A");
    assert_eq!(ss_b.holes()[hit_b[0].hole as usize], "H-A");

    eprintln!(
        "{{\"phase\":\"ball_tree_parity\",\"n_samples\":{},\"n_targets\":{N_TARGETS},\"vecchia_m\":0,\"max_abs_diff\":{max_abs_diff},\"nodes_pruned\":{total_pruned},\"points_evaluated\":{total_evals},\"verdict\":\"PASS\"}}",
        samples.len()
    );
}

#[test]
fn vecchia_maximin_sparse_cholesky_matches_dense_oracle_and_refuses_non_spd() {
    let (model, _) = rotated_20_to_1_model_and_search();

    // 6x6x3 = 108 point anisotropic 3D control grid.
    let mut points = Vec::with_capacity(108);
    for ix in 0..6 {
        for iy in 0..6 {
            for iz in 0..3 {
                points.push([
                    Qty::new(f64::from(ix) * 35.0),
                    Qty::new(f64::from(iy) * 20.0),
                    Qty::new(f64::from(iz) * 8.0),
                ]);
            }
        }
    }

    let v8 = VecchiaFactor::fit(&model, &points, VecchiaConfig::new(8)).expect("m=8");
    let v20 = VecchiaFactor::fit(&model, &points, VecchiaConfig::new(20)).expect("m=20");
    let v_full = VecchiaFactor::fit(&model, &points, VecchiaConfig::new(107)).expect("m=N-1");
    assert_eq!(v8.ordering_used(), VecchiaOrdering::ExactMaximin);
    assert!(!v8.reserve_disclosure_claim());
    assert!(!v8.execution_authorized());
    assert!(!v8.geotechnical_signoff());
    assert!(!v8.regulatory_compliance_claim());

    let audit8 = v8.audit_against_dense_cholesky().expect("audit m=8");
    let audit20 = v20.audit_against_dense_cholesky().expect("audit m=20");
    let audit_full = v_full.audit_against_dense_cholesky().expect("audit m=N-1");

    // 1. Exact dense Cholesky parity when m = N - 1: D_KL == 0, ln|Σ_V| == ln|Σ|, var diff == 0!
    assert!(
        audit_full.kl_divergence_nats.value() < 1e-11,
        "full Vecchia must equal dense Cholesky: KL={}",
        audit_full.kl_divergence_nats.value()
    );
    assert!(
        (audit_full.vecchia_log_det.value() - audit_full.dense_log_det.value()).abs() < 1e-11,
        "full Vecchia log-det must equal dense log-det"
    );
    assert!(
        audit_full.max_marginal_var_diff.value() < 1e-11,
        "full Vecchia marginal variance must equal sill exactly"
    );

    // 2. Monotone KL improvement with larger conditioning set m, and tight accuracy at m = 20.
    assert!(
        audit20.kl_divergence_nats.value() <= audit8.kl_divergence_nats.value() + 1e-12,
        "KL should decrease from m=8 ({}) to m=20 ({})",
        audit8.kl_divergence_nats.value(),
        audit20.kl_divergence_nats.value()
    );
    assert!(
        audit20.kl_divergence_nats.value() < 0.25,
        "Vecchia m=20 KL too large: {}",
        audit20.kl_divergence_nats.value()
    );
    assert!(
        audit20.max_marginal_var_diff.value() < 0.02 * model.sill().value(),
        "Vecchia m=20 marginal variance drift too large: {}",
        audit20.max_marginal_var_diff.value()
    );
    assert!(audit20.max_conditioning_residual.value() < 1e-12);

    // 3. Bitwise-deterministic simulation + log-likelihood + prediction round-trip.
    let key = RngKey {
        seed_root: 0x5645_4343_4849_4101,
        partition: 3,
        domain: 1,
        var_group: 0,
        realization: 0,
        brick: 0,
    };
    let sim_a = v20.simulate_unconditional(Qty::new(2.5), key).unwrap();
    let sim_b = v20.simulate_unconditional(Qty::new(2.5), key).unwrap();
    assert_eq!(sim_a, sim_b, "Vecchia simulation must be BitwisePortable");
    let ll20 = v20.log_likelihood(&sim_a, Qty::new(2.5)).unwrap();
    let ll_full = v_full.log_likelihood(&sim_a, Qty::new(2.5)).unwrap();
    assert!(ll20.value().is_finite() && ll_full.value().is_finite());
    assert!(
        (ll20.value() - ll_full.value()).abs() < 2.0,
        "m=20 log-likelihood ({}) should closely track exact dense ({})",
        ll20.value(),
        ll_full.value()
    );

    // Prediction at an observed datum with positive nugget reduces variance below sill.
    let (pred_mean, pred_var) = v20
        .predict(&sim_a, Qty::new(2.5), points[0])
        .expect("predict");
    assert!(pred_mean.value().is_finite());
    assert!(pred_var.value() >= 0.0 && pred_var.value() < model.sill().value());

    // 4. Planted negative control: coincident points with ZERO nugget -> non-SPD refusal FMINE-REF-207!
    let zero_nugget = Model::new(
        Qty::new(0.0),
        vec![Structure {
            shape: Shape::Gaussian,
            sill: Qty::new(1.0),
            ranges: Ranges {
                major_m: Qty::new(50.0),
                semi_m: Qty::new(50.0),
                minor_m: Qty::new(50.0),
            },
            rotation: Rotation::NONE,
        }],
    )
    .unwrap();
    let singular_pts = vec![
        [Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
        [Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
        [Qty::new(10.0), Qty::new(0.0), Qty::new(0.0)],
    ];
    let err = VecchiaFactor::fit(&zero_nugget, &singular_pts, VecchiaConfig::new(2))
        .expect_err("coincident points with zero nugget must refuse as non-SPD");
    assert!(matches!(err, GeostatError::NoConvergence { .. }));
    assert_eq!(
        err.to_refusal().code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );

    // 5. Scaling check: N = 2400 (> 2048) automatically selects MortonCoarseToFine and completes cleanly!
    let mut large_pts = Vec::with_capacity(2400);
    for ix in 0..20 {
        for iy in 0..20 {
            for iz in 0..6 {
                large_pts.push([
                    Qty::new(f64::from(ix) * 25.0),
                    Qty::new(f64::from(iy) * 25.0),
                    Qty::new(f64::from(iz) * 10.0),
                ]);
            }
        }
    }
    let v_large = VecchiaFactor::fit(&model, &large_pts, VecchiaConfig::new(10)).expect("N=2400");
    assert_eq!(v_large.ordering_used(), VecchiaOrdering::MortonCoarseToFine);
    assert_eq!(v_large.len(), 2400);
    assert!(v_large.max_conditioning_residual().value() < 1e-12);

    eprintln!(
        "{{\"phase\":\"vecchia_dense_audit\",\"n_samples\":{},\"n_targets\":1,\"vecchia_m\":20,\"max_abs_diff\":{},\"kl_div\":{},\"full_kl_div\":{},\"large_n\":{},\"verdict\":\"PASS\"}}",
        points.len(),
        audit20.max_marginal_var_diff.value(),
        audit20.kl_divergence_nats.value(),
        audit_full.kl_divergence_nats.value(),
        v_large.len()
    );

    // 6. Fresh-eyes regression: VecchiaFactor::predict must refuse NaN observation values cleanly.
    let mut bad_vals = sim_a.clone();
    bad_vals[0] = Qty::new(f64::NAN);
    assert!(
        v20.predict(&bad_vals, Qty::new(2.5), points[0]).is_err(),
        "predict must reject non-finite observation values"
    );
}

#[test]
fn utm_scale_anisotropic_ball_tree_has_zero_false_pruning() {
    // Realistic Nevada/Andes UTM coordinates (~500 km E, 4,500 km N) with 20:1 rotated anisotropy
    // and 1 m minor range where uncentered `F*x - F*t` would lose ~1e-9 precision!
    let origin = [523_456.78, 4_512_345.67, 1_842.5];
    let radii = Ranges {
        major_m: Qty::new(20.0),
        semi_m: Qty::new(10.0),
        minor_m: Qty::new(1.0),
    };
    let rotation = Rotation {
        azimuth_deg: Qty::new(37.5),
        dip_deg: Qty::new(-28.0),
        rake_deg: Qty::new(14.0),
    };

    let holes: Vec<String> = (0..20).map(|h| format!("UTM-{h:02}")).collect();
    let mut samples = Vec::with_capacity(600);
    for i in 0..600usize {
        let f = i as f64;
        let dx = (f * 0.73).sin() * 45.0 + (i % 15) as f64 * 1.5;
        let dy = (f * 1.19).cos() * 35.0 + ((i / 15) % 10) as f64 * 1.2;
        let dz = (f * 2.31).sin() * 4.0;
        samples.push(Sample {
            east_m: Qty::new(origin[0] + dx),
            north_m: Qty::new(origin[1] + dy),
            up_m: Qty::new(origin[2] + dz),
            value: Qty::new(1.0 + (f * 0.17).sin().abs()),
            hole: (i % 20) as u32,
        });
    }
    let ss = SampleSet::new(
        "EPSG:32611",
        SpatialSupport::Composite { length_mm: 2000 },
        holes,
        samples,
    )
    .expect("utm samples");
    let idx = AnisotropicSpatialIndex::build(&ss, radii, rotation, None).expect("utm index");
    let constraints = SearchConstraints::unconstrained(2, 16);

    for t in 0..80usize {
        let tf = t as f64;
        let target = [
            Qty::new(origin[0] + (tf * 0.91).cos() * 30.0),
            Qty::new(origin[1] + (tf * 1.37).sin() * 25.0),
            Qty::new(origin[2] + (tf * 0.63).sin() * 2.5),
        ];
        let (fast, _) = idx.query(target, &constraints).expect("fast query");
        let brute = idx
            .brute_force_query(&ss, target, &constraints)
            .expect("brute query");
        assert_eq!(
            fast, brute,
            "UTM target {t} mismatch between ball-tree and brute force"
        );
    }
}
