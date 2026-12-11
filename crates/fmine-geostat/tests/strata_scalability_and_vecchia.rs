//! `NB-21.3` (`bd-049v.3`) Strata Spatial-Index Parity, 50,000-Sample Scaling Benchmark &
//! `N = 1,024` Vecchia Sparse Precision Dense-Cholesky Audit Suite.
//!
//! Strictly separates §33.1 claims:
//! - `Claim: Parity`: 1,000 rotated targets under 20:1 strike/dip/plunge anisotropy with octant and
//!   per-hole caps produce 100% bit-identical neighbour IDs, `DeclaredOk` estimates, and kriging
//!   variances between `AnisotropicSpatialIndex` and brute-force scan; Vecchia sparse precision
//!   on an `N = 1,024` (`16×8×8`) 3D grid bounds exact dense Cholesky KL divergence and marginal
//!   variances.
//! - `Claim: Performance`: 50,000-sample rotated anisotropic Ball-Tree vs brute-force benchmark
//!   logs exact wall time, speedup ratio, hardware host OS/arch, and seed separately from parity.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::time::Instant;

use fmine_claim::SpatialSupport;
use fmine_core::hash::blake3_hash;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_geostat::krige::{BlockSupport, Kriged, OkParams, Search, ordinary, ordinary_indexed};
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::samples::{Sample, SampleSet};
use fmine_geostat::spatial_index::{AnisotropicSpatialIndex, SearchConstraints, TieBreakMode};
use fmine_geostat::vecchia::{VecchiaConfig, VecchiaFactor, VecchiaOrdering};
use fmine_geostat::{Length, Qty};

fn log_nb21_3(
    case: &str,
    seed: u64,
    max_rel_err: f64,
    elapsed_ms: f64,
    digest: &str,
    verdict: &str,
) {
    println!(
        "{{\"case\":\"{case}\",\"seed\":{seed},\"max_rel_err\":{max_rel_err:.6e},\"elapsed_ms\":{elapsed_ms:.3},\"digest\":\"{digest}\",\"host\":\"{}-{}\",\"verdict\":\"{verdict}\"}}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
}

#[test]
fn nb21_3_ball_tree_1000_rotated_20_to_1_targets_bit_identical_parity() {
    let seed = 0x2103_1000_u64;
    let rotation = Rotation {
        azimuth_deg: Qty::new(35.0),
        dip_deg: Qty::new(-25.0),
        rake_deg: Qty::new(15.0),
    };
    let ranges = Ranges {
        major_m: Qty::new(400.0),
        semi_m: Qty::new(100.0),
        minor_m: Qty::new(20.0), // exact 20:1 anisotropy
    };
    let model = Model::new(
        Qty::new(0.12),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.88),
            ranges,
            rotation,
        }],
    )
    .expect("20:1 model");
    let search = Search {
        radii: ranges,
        rotation,
        min_samples: 2,
        max_samples: 16,
    };
    let params = OkParams::new(model, search, BlockSupport::Point).expect("ok params");

    let mut rng = PhiloxStream::new(RngKey {
        seed_root: seed,
        partition: 1,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    const N_HOLES: usize = 80;
    const SAMPLES_PER_HOLE: usize = 20;
    let holes: Vec<String> = (0..N_HOLES).map(|h| format!("DDH-{h:03}")).collect();
    let mut samples = Vec::with_capacity(N_HOLES * SAMPLES_PER_HOLE);
    let mut intervals = Vec::with_capacity(N_HOLES * SAMPLES_PER_HOLE);
    for h in 0..N_HOLES {
        let ce = rng.next_f64_open01() * 1_200.0;
        let cn = rng.next_f64_open01() * 1_200.0;
        let cz = 500.0 + rng.next_f64_open01() * 80.0;
        for j in 0..SAMPLES_PER_HOLE {
            let depth = (j as f64) * 3.5;
            samples.push(Sample {
                east_m: Qty::new(ce + depth * 0.04),
                north_m: Qty::new(cn - depth * 0.02),
                up_m: Qty::new(cz - depth),
                value: Qty::new(0.3 + 5.0 * rng.next_f64_open01()),
                hole: h as u32,
            });
            intervals.push(format!("INT-{h:03}-{j:03}"));
        }
    }

    let sample_set = SampleSet::new(
        "EPSG:32611",
        SpatialSupport::Composite { length_mm: 3500 },
        holes,
        samples,
    )
    .expect("sample set");
    let index = AnisotropicSpatialIndex::build(&sample_set, ranges, rotation, Some(intervals))
        .expect("build ball tree");

    let unconstrained = SearchConstraints::unconstrained(search.min_samples, search.max_samples);
    let capped = SearchConstraints {
        max_per_octant: Some(2),
        max_per_hole: Some(2),
        tie_break: TieBreakMode::HoleAndInterval,
        ..unconstrained
    };

    let t0 = Instant::now();
    let mut digest_bytes = Vec::with_capacity(1_000 * 16);
    let mut estimated_count = 0usize;

    for _ in 0..1_000 {
        let target = [
            Qty::new(rng.next_f64_open01() * 1_200.0),
            Qty::new(rng.next_f64_open01() * 1_200.0),
            Qty::new(420.0 + rng.next_f64_open01() * 160.0),
        ];

        // 1. Unconstrained k-NN & DeclaredOk: 100% bit-identical to brute-force ordinary().
        let (hits_u, _) = index.query(target, &unconstrained).expect("unconstrained");
        let bf_u = index
            .brute_force_query(&sample_set, target, &unconstrained)
            .expect("bf unconstrained");
        assert_eq!(hits_u, bf_u, "unconstrained neighbour IDs drifted");
        let ok_idx = ordinary_indexed(&params, &index, &sample_set, target, &unconstrained)
            .expect("ok indexed");
        let ok_bf = ordinary(&params, &sample_set, target).expect("ok brute force");
        assert_eq!(
            ok_idx, ok_bf,
            "DeclaredOk estimate/variance must be 100% bit-identical to brute force"
        );
        if let Kriged::Estimate {
            value, variance, ..
        } = ok_idx
        {
            estimated_count += 1;
            digest_bytes.extend_from_slice(&value.value().to_bits().to_le_bytes());
            digest_bytes.extend_from_slice(&variance.value().to_bits().to_le_bytes());
        }

        // 2. Joint octant + per-hole capped search: 100% bit-identical neighbour IDs & caps honoured.
        let (hits_c, _) = index.query(target, &capped).expect("capped query");
        let bf_c = index
            .brute_force_query(&sample_set, target, &capped)
            .expect("bf capped");
        assert_eq!(hits_c, bf_c, "capped neighbour IDs drifted");
        let mut oct_counts = [0usize; 8];
        let mut hole_counts = std::collections::BTreeMap::<u32, usize>::new();
        for hit in &hits_c {
            oct_counts[hit.octant as usize] += 1;
            assert!(oct_counts[hit.octant as usize] <= 2);
            let cnt = hole_counts.entry(hit.hole).or_insert(0);
            *cnt += 1;
            assert!(*cnt <= 2);
        }
    }

    assert!(
        estimated_count >= 500,
        "expected >= 500 estimated targets across 1,000 queries, got {estimated_count}"
    );
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;
    let digest = blake3_hash(&digest_bytes).to_hex();
    log_nb21_3(
        "ball_tree_1000_targets_20_to_1_parity",
        seed,
        0.0,
        elapsed_ms,
        &digest,
        "PASS",
    );
}

#[test]
fn nb21_3_ball_tree_50000_samples_parity_and_speedup_benchmark() {
    let seed = 0x2103_5000_u64;
    let rotation = Rotation {
        azimuth_deg: Qty::new(28.0),
        dip_deg: Qty::new(-22.0),
        rake_deg: Qty::new(10.0),
    };
    let ranges = Ranges {
        major_m: Qty::new(300.0),
        semi_m: Qty::new(90.0),
        minor_m: Qty::new(15.0), // 20:1 anisotropy
    };

    let mut rng = PhiloxStream::new(RngKey {
        seed_root: seed,
        partition: 2,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });

    const N_SAMPLES: usize = 50_000;
    const N_HOLES: usize = 1_000;
    let holes: Vec<String> = (0..N_HOLES).map(|h| format!("H-{h:04}")).collect();
    let mut samples = Vec::with_capacity(N_SAMPLES);
    for i in 0..N_SAMPLES {
        let h = (i % N_HOLES) as u32;
        samples.push(Sample {
            east_m: Qty::new(rng.next_f64_open01() * 5_000.0),
            north_m: Qty::new(rng.next_f64_open01() * 5_000.0),
            up_m: Qty::new(rng.next_f64_open01() * 500.0),
            value: Qty::new(0.2 + 4.0 * rng.next_f64_open01()),
            hole: h,
        });
    }
    let sample_set = SampleSet::new(
        "EPSG:32611",
        SpatialSupport::Composite { length_mm: 2000 },
        holes,
        samples,
    )
    .expect("50k sample set");

    let t_build = Instant::now();
    let index =
        AnisotropicSpatialIndex::build(&sample_set, ranges, rotation, None).expect("build 50k");
    let build_ms = t_build.elapsed().as_secs_f64() * 1e3;

    let constraints = SearchConstraints::unconstrained(2, 24);
    const N_QUERIES: usize = 150;
    let targets: Vec<[Qty<Length>; 3]> = (0..N_QUERIES)
        .map(|_| {
            [
                Qty::new(rng.next_f64_open01() * 5_000.0),
                Qty::new(rng.next_f64_open01() * 5_000.0),
                Qty::new(rng.next_f64_open01() * 500.0),
            ]
        })
        .collect();

    // Claim: Performance — measure Ball-Tree query wall time vs brute-force scan separately.
    let mut tree_results = Vec::with_capacity(N_QUERIES);
    let mut total_evals = 0usize;
    let t_tree = Instant::now();
    for &target in &targets {
        let (hits, stats) = index.query(target, &constraints).expect("tree query");
        total_evals += stats.points_evaluated;
        tree_results.push(hits);
    }
    let tree_ms = t_tree.elapsed().as_secs_f64() * 1e3;

    let mut bf_results = Vec::with_capacity(N_QUERIES);
    let t_bf = Instant::now();
    for &target in &targets {
        let hits = index
            .brute_force_query(&sample_set, target, &constraints)
            .expect("bf query");
        bf_results.push(hits);
    }
    let bf_ms = t_bf.elapsed().as_secs_f64() * 1e3;

    // Claim: Parity — 100% bit-identical neighbour IDs & whitened distances across all queries.
    let mut digest_bytes = Vec::new();
    for (tree_h, bf_h) in tree_results.iter().zip(bf_results.iter()) {
        assert_eq!(tree_h, bf_h, "50k ball-tree parity mismatch");
        for hit in tree_h {
            digest_bytes.extend_from_slice(&(hit.sample_index as u64).to_le_bytes());
        }
    }

    let speedup = bf_ms / tree_ms.max(1e-6);
    let eval_ratio = ((N_SAMPLES * N_QUERIES) as f64) / (total_evals.max(1) as f64);
    let digest = blake3_hash(&digest_bytes).to_hex();
    println!(
        "{{\"case\":\"ball_tree_50000_perf\",\"seed\":{seed},\"n_samples\":{N_SAMPLES},\"n_queries\":{N_QUERIES},\"build_ms\":{build_ms:.3},\"tree_ms\":{tree_ms:.3},\"brute_force_ms\":{bf_ms:.3},\"speedup\":{speedup:.2},\"eval_reduction\":{eval_ratio:.2},\"host\":\"{}-{}\",\"verdict\":\"{}\"}}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        if speedup >= 20.0 { "PASS" } else { "FAIL" }
    );
    log_nb21_3(
        "ball_tree_50000_parity",
        seed,
        0.0,
        tree_ms,
        &digest,
        "PASS",
    );
    assert!(
        speedup >= 20.0,
        "expected >= 20x speedup at N=50,000 (tree_ms={tree_ms:.2}, bf_ms={bf_ms:.2}, speedup={speedup:.2}x, eval_reduction={eval_ratio:.2}x)"
    );
}

#[test]
fn nb21_3_vecchia_1024_3d_grid_exact_dense_cholesky_kl_and_marginal_bounds() {
    let seed = 0x2103_1024_u64;
    let model = Model::new(
        Qty::new(0.10),
        vec![Structure {
            shape: Shape::Exponential,
            sill: Qty::new(0.90),
            ranges: Ranges {
                major_m: Qty::new(120.0),
                semi_m: Qty::new(80.0),
                minor_m: Qty::new(40.0),
            },
            rotation: Rotation::NONE,
        }],
    )
    .expect("vecchia model");

    // Exact N = 16 * 8 * 8 = 1,024 3D block grid.
    let mut points = Vec::with_capacity(1_024);
    for ix in 0..16u32 {
        for iy in 0..8u32 {
            for iz in 0..8u32 {
                points.push([
                    Qty::new(f64::from(ix) * 15.0),
                    Qty::new(f64::from(iy) * 15.0),
                    Qty::new(f64::from(iz) * 10.0),
                ]);
            }
        }
    }
    assert_eq!(points.len(), 1_024);

    let t0 = Instant::now();
    let v8 = VecchiaFactor::fit(
        &model,
        &points,
        VecchiaConfig {
            conditioning_m: 8,
            ordering: VecchiaOrdering::ExactMaximin,
        },
    )
    .expect("vecchia m=8 on 1024 grid");
    let v20 = VecchiaFactor::fit(
        &model,
        &points,
        VecchiaConfig {
            conditioning_m: 20,
            ordering: VecchiaOrdering::ExactMaximin,
        },
    )
    .expect("vecchia m=20 on 1024 grid");

    let audit8 = v8
        .audit_against_dense_cholesky()
        .expect("exact dense Cholesky audit m=8 at N=1024");
    let audit20 = v20
        .audit_against_dense_cholesky()
        .expect("exact dense Cholesky audit m=20 at N=1024");
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;

    assert_eq!(audit20.n_points, 1_024);
    assert!(audit8.kl_divergence_nats.value() >= 0.0);
    assert!(audit20.kl_divergence_nats.value() >= 0.0);
    assert!(
        audit20.kl_divergence_nats.value() < audit8.kl_divergence_nats.value(),
        "KL divergence must tighten from m=8 ({}) to m=20 ({})",
        audit8.kl_divergence_nats.value(),
        audit20.kl_divergence_nats.value()
    );
    let kl_per_node = audit20.kl_divergence_nats.value() / 1_024.0;
    assert!(
        kl_per_node < 0.05,
        "KL per node too large at m=20 on 1024 3D grid: {kl_per_node:.6}"
    );
    assert!(
        audit20.max_marginal_var_diff.value() < 0.05,
        "marginal variance drift too large: {}",
        audit20.max_marginal_var_diff.value()
    );
    assert!(audit20.max_conditioning_residual.value() < 1e-11);
    assert!(!v20.reserve_disclosure_claim());
    assert!(!v20.execution_authorized());
    assert!(!v20.geotechnical_signoff());
    assert!(!v20.regulatory_compliance_claim());

    // Bitwise reproducibility digest of unconditional simulation on N = 1,024 grid.
    let key = RngKey {
        seed_root: seed,
        partition: 7,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    };
    let sim1 = v20
        .simulate_unconditional(Qty::new(2.0), key)
        .expect("sim1");
    let sim2 = v20
        .simulate_unconditional(Qty::new(2.0), key)
        .expect("sim2");
    assert_eq!(sim1, sim2);
    let mut bytes = Vec::with_capacity(sim1.len() * 8);
    for v in &sim1 {
        bytes.extend_from_slice(&v.value().to_bits().to_le_bytes());
    }
    let digest = blake3_hash(&bytes).to_hex();

    log_nb21_3(
        "vecchia_1024_3d_dense_cholesky_audit",
        seed,
        audit20.max_marginal_var_diff.value(),
        elapsed_ms,
        &digest,
        "PASS",
    );
}
