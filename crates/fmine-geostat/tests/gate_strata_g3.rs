//! GATE-STRATA-G3 (`BD-268`, `PO-STRATA-6`, plan §13.8): synthetic-truth calibration proof for
//! Strata conditional simulation (`sgs_simulate` and `turning_bands_simulate`) with `G-STRATA-11`
//! physical-space sub-cell metal regularization.
//!
//! Verifies:
//! 1. Nominal 80% panel-metal predictive intervals cover within `[0.72, 0.88]` over `>= 50`
//!    independent 3D synthetic panels (100 panels for SGS; 64 panels for Turning Bands), plus
//!    50% interval coverage and 10-bin Talts et al. (2018) SBC rank-histogram uniformity.
//! 2. Planted miscalibrated controls (variance-shrunk kriging proxy and `G-STRATA-11`-violating
//!    pre-back-transform normal-score averaging) fail the gate.
//! 3. Bitwise-identical replay on keyed `PhiloxStream`s (`BitwisePortable`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fmine_core::det;
use fmine_core::rand::RngKey;
use fmine_geostat::krige::Search;
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::sim::{
    ConditioningPoint, GaussianMean, SgsConfig, SkParams, SubCellNode, TurningBandsConfig,
    ValueSpace, regularize_subcells, sgs_simulate, simple_krige, turning_bands_simulate,
};
use fmine_geostat::{GeostatError, Length, NormalScoreUnit, Qty};

const MU_LOG_GRADE: f64 = 0.5;
const SIGMA_LOG_GRADE: f64 = 0.6;
const SUBCELL_VOLUME_M3: f64 = 500.0; // 10m x 10m x 5m SMU sub-cell (8 per 20x20x10m panel)
const SUBCELL_DENSITY_T_M3: f64 = 2.60;

type Coord3 = [Qty<Length>; 3];

fn pt(p: [f64; 3]) -> Coord3 {
    [Qty::new(p[0]), Qty::new(p[1]), Qty::new(p[2])]
}

fn panel_geometry() -> ([Coord3; 4], [Coord3; 8]) {
    // 4 drillhole composites at the corners of a 20m x 20m x 10m panel.
    let drills = [
        pt([-10.0, -10.0, 0.0]),
        pt([10.0, -10.0, 0.0]),
        pt([-10.0, 10.0, 0.0]),
        pt([10.0, 10.0, 0.0]),
    ];
    // 2 x 2 x 2 = 8 SMU sub-cell centroids inside the panel.
    let subcells = [
        pt([-5.0, -5.0, -2.5]),
        pt([5.0, -5.0, -2.5]),
        pt([-5.0, 5.0, -2.5]),
        pt([5.0, 5.0, -2.5]),
        pt([-5.0, -5.0, 2.5]),
        pt([5.0, -5.0, 2.5]),
        pt([-5.0, 5.0, 2.5]),
        pt([5.0, 5.0, 2.5]),
    ];
    (drills, subcells)
}

fn physical_panel_metal(normal_scores: &[Qty<NormalScoreUnit>]) -> f64 {
    let nodes: Vec<SubCellNode> = normal_scores
        .iter()
        .map(|&y| SubCellNode {
            volume_m3: Qty::new(SUBCELL_VOLUME_M3),
            dry_density_t_per_m3: Qty::new(SUBCELL_DENSITY_T_M3),
            grade: Qty::new(det::exp(MU_LOG_GRADE + SIGMA_LOG_GRADE * y.value())),
        })
        .collect();
    regularize_subcells(ValueSpace::Physical, &nodes)
        .expect("physical-space regularization must succeed")
        .contained_metal
        .value()
}

fn naive_transformed_space_panel_metal(normal_scores: &[Qty<NormalScoreUnit>]) -> f64 {
    let mean_y = normal_scores.iter().map(|y| y.value()).sum::<f64>() / normal_scores.len() as f64;
    let total_mass = SUBCELL_VOLUME_M3 * SUBCELL_DENSITY_T_M3 * normal_scores.len() as f64;
    total_mass * det::exp(MU_LOG_GRADE + SIGMA_LOG_GRADE * mean_y)
}

fn rng_key(partition: u32, realization: u32) -> RngKey {
    RngKey {
        seed_root: 0x6A7E_57A3,
        partition,
        domain: 1,
        var_group: 1,
        realization,
        brick: 0,
    }
}

fn spherical_model() -> Model {
    Model::new(
        Qty::new(0.05),
        vec![Structure {
            shape: Shape::Spherical,
            sill: Qty::new(0.95),
            ranges: Ranges {
                major_m: Qty::new(30.0),
                semi_m: Qty::new(30.0),
                minor_m: Qty::new(30.0),
            },
            rotation: Rotation::NONE,
        }],
    )
    .expect("valid isotropic spherical variogram")
}

fn full_search() -> Search {
    Search {
        radii: Ranges {
            major_m: Qty::new(200.0),
            semi_m: Qty::new(200.0),
            minor_m: Qty::new(200.0),
        },
        rotation: Rotation::NONE,
        min_samples: 0,
        max_samples: 32,
    }
}

#[test]
fn test_gate_strata_g3_sgs_80pct_panel_metal_coverage_over_100_panels() {
    let model = spherical_model();
    let sk =
        SkParams::new(model, full_search(), GaussianMean(Qty::new(0.0))).expect("valid SkParams");
    let (drills, subcells) = panel_geometry();
    let mut joint_coords = Vec::with_capacity(12);
    joint_coords.extend_from_slice(&drills);
    joint_coords.extend_from_slice(&subcells);

    // G-STRATA-11 negative guard: averaging normal scores directly must refuse with FMINE-REF-103.
    let probe_nodes: Vec<SubCellNode> = (0..8)
        .map(|i| SubCellNode {
            volume_m3: Qty::new(SUBCELL_VOLUME_M3),
            dry_density_t_per_m3: Qty::new(SUBCELL_DENSITY_T_M3),
            grade: Qty::new(f64::from(i) * 0.2),
        })
        .collect();
    let err = regularize_subcells(ValueSpace::NormalScore, &probe_nodes).unwrap_err();
    assert!(matches!(err, GeostatError::NonAdditiveAverage { .. }));
    assert_eq!(err.to_refusal().code, "FMINE-REF-103");

    let n_panels: u32 = 100;
    let n_reals: u32 = 99; // L = 99 -> rank in 0..=99, exact 10 equal-width SBC bins!
    let mut covered_80 = 0usize;
    let mut covered_50 = 0usize;
    let mut shrunk_covered_80 = 0usize;
    let mut rank_bins = [0usize; 10];
    let mut true_metal_sum = 0.0_f64;
    let mut sgs_mean_metal_sum = 0.0_f64;
    let mut jensen_biased_metal_sum = 0.0_f64;
    let mut panel0_ensemble_first: Option<Vec<f64>> = None;

    for p in 0..n_panels {
        // Draw exact joint truth (4 drillholes + 8 SMU sub-cells) from N(0, Sigma_12x12).
        let truth_cfg = SgsConfig {
            sk: sk.clone(),
            rng_key: rng_key(1, p),
        };
        let truth = sgs_simulate(&truth_cfg, &[], &joint_coords).expect("truth draw");
        let true_metal = physical_panel_metal(&truth.values[4..12]);
        true_metal_sum += true_metal;

        // Reveal ONLY the 4 drillhole composites to Strata.
        let conditioning: Vec<ConditioningPoint> = (0..4)
            .map(|j| ConditioningPoint {
                pos_m: drills[j],
                value: truth.values[j],
            })
            .collect();

        // Draw R = 99 conditional SGS realizations and regularize each in physical space.
        let mut ensemble_metal = Vec::with_capacity(n_reals as usize);
        let mut ensemble_jensen_metal = Vec::with_capacity(n_reals as usize);
        for r in 0..n_reals {
            let sim_cfg = SgsConfig {
                sk: sk.clone(),
                rng_key: rng_key(2, p * 1_000 + r),
            };
            let sim = sgs_simulate(&sim_cfg, &conditioning, &subcells).expect("cond SGS");
            ensemble_metal.push(physical_panel_metal(&sim.values));
            ensemble_jensen_metal.push(naive_transformed_space_panel_metal(&sim.values));
        }

        let sgs_mean = ensemble_metal.iter().sum::<f64>() / f64::from(n_reals);
        let jensen_mean = ensemble_jensen_metal.iter().sum::<f64>() / f64::from(n_reals);
        sgs_mean_metal_sum += sgs_mean;
        jensen_biased_metal_sum += jensen_mean;

        ensemble_metal.sort_by(f64::total_cmp);
        if p == 0 {
            panel0_ensemble_first = Some(ensemble_metal.clone());
        }

        // Exact SBC rank statistic r = #{M_j < M_true} in {0, ..., 99}.
        let rank = ensemble_metal.iter().filter(|&&m| m < true_metal).count();
        rank_bins[(rank / 10).min(9)] += 1;

        // With L = 99, central 80% interval is [M_(9), M_(89)] (exact theoretical prob = 80/100).
        let lo80 = ensemble_metal[9];
        let hi80 = ensemble_metal[89];
        if true_metal >= lo80 && true_metal <= hi80 {
            covered_80 += 1;
        }
        // Central 50% interval is [M_(24), M_(74)] (exact theoretical prob = 50/100).
        if true_metal >= ensemble_metal[24] && true_metal <= ensemble_metal[74] {
            covered_50 += 1;
        }

        // Planted miscalibrated control: under-dispersed kriging proxy (0.30x interval width
        // around ensemble median) must FAIL GATE-STRATA-G3 coverage!
        let median = ensemble_metal[49];
        let shrunk_lo = median - 0.30 * (median - lo80);
        let shrunk_hi = median + 0.30 * (hi80 - median);
        if true_metal >= shrunk_lo && true_metal <= shrunk_hi {
            shrunk_covered_80 += 1;
        }
    }

    let cov80 = covered_80 as f64 / f64::from(n_panels);
    let cov50 = covered_50 as f64 / f64::from(n_panels);
    let shrunk_cov80 = shrunk_covered_80 as f64 / f64::from(n_panels);

    // GATE-STRATA-G3 core criterion: 80% panel-metal coverage strictly inside [0.72, 0.88].
    assert!(
        (0.72..=0.88).contains(&cov80),
        "GATE-STRATA-G3 SGS 80% coverage = {cov80:.3} ({covered_80}/{n_panels}) outside [0.72, 0.88]"
    );
    assert!(
        (0.38..=0.62).contains(&cov50),
        "SGS 50% coverage = {cov50:.3} ({covered_50}/{n_panels}) outside [0.38, 0.62]"
    );

    // 10-bin SBC rank-histogram Pearson chi-square (df = 9; critical value at alpha = 0.01 is 21.666).
    let expected = f64::from(n_panels) / 10.0;
    let chi2: f64 = rank_bins
        .iter()
        .map(|&obs| {
            let diff = obs as f64 - expected;
            diff * diff / expected
        })
        .sum();
    assert!(
        chi2 < 21.666,
        "SBC rank histogram rejected uniformity: chi2={chi2:.3}, bins={rank_bins:?}"
    );

    // Physical-space SGS ensemble mean is unbiased for total panel metal across 100 panels,
    // whereas pre-back-transform normal-score averaging under-predicts by Jensen's inequality.
    let sgs_rel_err = (sgs_mean_metal_sum - true_metal_sum).abs() / true_metal_sum;
    assert!(
        sgs_rel_err < 0.05,
        "physical-space SGS total metal rel_err = {sgs_rel_err:.4}"
    );
    assert!(
        jensen_biased_metal_sum < true_metal_sum * 0.96,
        "expected Jensen downward bias from normal-score averaging: jensen={jensen_biased_metal_sum:.1} vs true={true_metal_sum:.1}"
    );

    // Planted under-dispersed control MUST fail GATE-STRATA-G3 (< 0.72).
    assert!(
        shrunk_cov80 < 0.60,
        "planted under-dispersed control unexpectedly passed: shrunk_cov80={shrunk_cov80:.3}"
    );

    // Bitwise-identical replay of panel 0.
    let truth0 = sgs_simulate(
        &SgsConfig {
            sk: sk.clone(),
            rng_key: rng_key(1, 0),
        },
        &[],
        &joint_coords,
    )
    .expect("truth0 replay");
    let cond0: Vec<ConditioningPoint> = (0..4)
        .map(|j| ConditioningPoint {
            pos_m: drills[j],
            value: truth0.values[j],
        })
        .collect();
    let mut replay0: Vec<f64> = (0..n_reals)
        .map(|r| {
            let sim = sgs_simulate(
                &SgsConfig {
                    sk: sk.clone(),
                    rng_key: rng_key(2, r),
                },
                &cond0,
                &subcells,
            )
            .expect("replay cond SGS");
            physical_panel_metal(&sim.values)
        })
        .collect();
    replay0.sort_by(f64::total_cmp);
    assert_eq!(
        panel0_ensemble_first.as_deref(),
        Some(replay0.as_slice()),
        "panel 0 SGS ensemble must replay bit-identically"
    );

    // Sanity check: Simple Kriging point estimate alone has zero conditional spread (confirms why
    // full conditional simulation is required for calibrated panel-metal intervals).
    let sk_pt = simple_krige(&sk, &cond0, subcells[0]).expect("SK estimate");
    assert!(
        matches!(sk_pt, fmine_geostat::sim::SkResult::Estimate { variance, .. } if variance.value() > 0.1)
    );
}

#[test]
fn test_gate_strata_g3_turning_bands_80pct_panel_metal_coverage_over_64_panels() {
    let model = Model::new(
        Qty::new(0.05),
        vec![Structure {
            shape: Shape::Exponential,
            sill: Qty::new(0.95),
            ranges: Ranges {
                major_m: Qty::new(40.0),
                semi_m: Qty::new(25.0),
                minor_m: Qty::new(15.0),
            },
            rotation: Rotation {
                azimuth_deg: Qty::new(25.0),
                dip_deg: Qty::new(-10.0),
                rake_deg: Qty::new(0.0),
            },
        }],
    )
    .expect("valid anisotropic exponential model");
    let sk = SkParams::new(model.clone(), full_search(), GaussianMean(Qty::new(0.0)))
        .expect("valid SkParams");
    let (drills, subcells) = panel_geometry();
    let mut joint_coords = Vec::with_capacity(12);
    joint_coords.extend_from_slice(&drills);
    joint_coords.extend_from_slice(&subcells);

    let n_panels: u32 = 64; // >= 50 panels required by GATE-STRATA-G3
    let n_reals: u32 = 99;
    let mut covered_80 = 0usize;

    for p in 0..n_panels {
        let truth = sgs_simulate(
            &SgsConfig {
                sk: sk.clone(),
                rng_key: rng_key(11, p),
            },
            &[],
            &joint_coords,
        )
        .expect("truth draw");
        let true_metal = physical_panel_metal(&truth.values[4..12]);

        let conditioning: Vec<ConditioningPoint> = (0..4)
            .map(|j| ConditioningPoint {
                pos_m: drills[j],
                value: truth.values[j],
            })
            .collect();

        let mut ensemble_metal = Vec::with_capacity(n_reals as usize);
        let search = full_search();
        for r in 0..n_reals {
            let tb_cfg = TurningBandsConfig::new(
                model.clone(),
                128,
                pt([0.0, 0.0, 0.0]),
                rng_key(12, p * 1_000 + r),
            )
            .expect("valid TurningBandsConfig");
            let sim = turning_bands_simulate(
                &tb_cfg,
                &search,
                GaussianMean(Qty::new(0.0)),
                &conditioning,
                &subcells,
            )
            .expect("conditioned turning bands");
            ensemble_metal.push(physical_panel_metal(&sim.values));
        }
        ensemble_metal.sort_by(f64::total_cmp);
        if true_metal >= ensemble_metal[9] && true_metal <= ensemble_metal[89] {
            covered_80 += 1;
        }
    }

    let cov80 = covered_80 as f64 / f64::from(n_panels);
    assert!(
        (0.72..=0.88).contains(&cov80),
        "GATE-STRATA-G3 Turning-Bands 80% coverage = {cov80:.3} ({covered_80}/{n_panels}) outside [0.72, 0.88]"
    );
}
