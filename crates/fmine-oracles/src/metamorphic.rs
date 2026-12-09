//! Determinism: BitwisePortable
//! Cross-crate metamorphic relations and `INV-010` bitwise replay determinism suite (plan §33).

use fmine_belief::spec::{ParticleEssInput, evaluate_particle_ess};
use fmine_blast::fragmentation::{SwebrecInput, evaluate_swebrec};
use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::Refusal;
use fmine_ops::asbuilt::{ClosedMeshVolumeInput, Point3D, TriFace, evaluate_closed_mesh_volume};
use fmine_ops::haul::{LoadHaulFleetConfig, evaluate_fleet_queue_bounds};
use fmine_plan::cutoff::{
    FixedPointCutoffInput, METRIC_TONNES_PER_SHORT_TON, MassBasis, RecoveryCurveModel,
    solve_fixed_point_cutoff,
};
use fmine_plan::stochastic::{CandidateLomPlan, StochasticLomInput, evaluate_stochastic_lom};
use fmine_units::Qty;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetamorphicCheckRow {
    pub relation_id: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetamorphicSuiteReport {
    pub rows: Vec<MetamorphicCheckRow>,
    pub all_passed: bool,
    pub digest_hex: String,
}

fn cube_mesh(ox: f64, oy: f64, oz: f64, side: f64) -> ClosedMeshVolumeInput {
    let verts = vec![
        Point3D {
            x_m: Qty::new(ox),
            y_m: Qty::new(oy),
            z_m: Qty::new(oz),
        },
        Point3D {
            x_m: Qty::new(ox + side),
            y_m: Qty::new(oy),
            z_m: Qty::new(oz),
        },
        Point3D {
            x_m: Qty::new(ox + side),
            y_m: Qty::new(oy + side),
            z_m: Qty::new(oz),
        },
        Point3D {
            x_m: Qty::new(ox),
            y_m: Qty::new(oy + side),
            z_m: Qty::new(oz),
        },
        Point3D {
            x_m: Qty::new(ox),
            y_m: Qty::new(oy),
            z_m: Qty::new(oz + side),
        },
        Point3D {
            x_m: Qty::new(ox + side),
            y_m: Qty::new(oy),
            z_m: Qty::new(oz + side),
        },
        Point3D {
            x_m: Qty::new(ox + side),
            y_m: Qty::new(oy + side),
            z_m: Qty::new(oz + side),
        },
        Point3D {
            x_m: Qty::new(ox),
            y_m: Qty::new(oy + side),
            z_m: Qty::new(oz + side),
        },
    ];
    let faces = vec![
        TriFace {
            i0: 0,
            i1: 3,
            i2: 2,
        },
        TriFace {
            i0: 0,
            i1: 2,
            i2: 1,
        },
        TriFace {
            i0: 4,
            i1: 5,
            i2: 6,
        },
        TriFace {
            i0: 4,
            i1: 6,
            i2: 7,
        },
        TriFace {
            i0: 0,
            i1: 1,
            i2: 5,
        },
        TriFace {
            i0: 0,
            i1: 5,
            i2: 4,
        },
        TriFace {
            i0: 2,
            i1: 3,
            i2: 7,
        },
        TriFace {
            i0: 2,
            i1: 7,
            i2: 6,
        },
        TriFace {
            i0: 3,
            i1: 0,
            i2: 4,
        },
        TriFace {
            i0: 3,
            i1: 4,
            i2: 7,
        },
        TriFace {
            i0: 1,
            i1: 2,
            i2: 6,
        },
        TriFace {
            i0: 1,
            i1: 6,
            i2: 5,
        },
    ];
    ClosedMeshVolumeInput {
        solid_id: "META-CUBE".to_string(),
        vertices: verts,
        faces,
    }
}

/// Run cross-crate metamorphic invariances (unit basis, translation, scaling, monotonicity).
pub fn run_metamorphic_suite() -> Result<MetamorphicSuiteReport, Refusal> {
    let mut rows = Vec::new();

    // 1. MetricTonne vs ShortTon cut-off unit-basis equivalence (E183).
    let cost_t = 120.0;
    let c_mt = solve_fixed_point_cutoff(&FixedPointCutoffInput {
        site_label: "META-MT".to_string(),
        cost_mass_basis: MassBasis::MetricTonne,
        total_cost_usd_per_mass_unit: Qty::new(cost_t),
        metal_price_usd_per_oz: Qty::new(2_000.0),
        refining_cost_usd_per_oz: Qty::new(10.0),
        royalty_fraction: Qty::new(0.03),
        payable_fraction: Qty::new(0.99),
        recovery_model: RecoveryCurveModel::ExponentialSaturation {
            a: Qty::new(0.92),
            b: Qty::new(0.35),
            k_per_gpt: Qty::new(0.40),
        },
        initial_guess_gpt: Qty::new(2.0),
        tolerance_gpt: Qty::new(1e-11),
        max_iterations: 100,
    })?;
    let c_st = solve_fixed_point_cutoff(&FixedPointCutoffInput {
        site_label: "META-ST".to_string(),
        cost_mass_basis: MassBasis::ShortTon,
        total_cost_usd_per_mass_unit: Qty::new(cost_t * METRIC_TONNES_PER_SHORT_TON),
        metal_price_usd_per_oz: Qty::new(2_000.0),
        refining_cost_usd_per_oz: Qty::new(10.0),
        royalty_fraction: Qty::new(0.03),
        payable_fraction: Qty::new(0.99),
        recovery_model: RecoveryCurveModel::ExponentialSaturation {
            a: Qty::new(0.92),
            b: Qty::new(0.35),
            k_per_gpt: Qty::new(0.40),
        },
        initial_guess_gpt: Qty::new(2.0),
        tolerance_gpt: Qty::new(1e-11),
        max_iterations: 100,
    })?;
    let unit_ok = (c_mt.cutoff_grade_gpt.value() - c_st.cutoff_grade_gpt.value()).abs() < 1e-10;
    rows.push(MetamorphicCheckRow {
        relation_id: "META-PLAN-UNIT-BASIS-CUTOFF".to_string(),
        passed: unit_ok,
        detail: format!(
            "delta_gpt={:.3e}",
            (c_mt.cutoff_grade_gpt.value() - c_st.cutoff_grade_gpt.value()).abs()
        ),
    });

    // 2. Closed-mesh divergence volume is invariant under 10^6 m UTM translation (BD-254).
    let v_origin = evaluate_closed_mesh_volume(&cube_mesh(0.0, 0.0, 0.0, 12.0))?;
    let v_utm = evaluate_closed_mesh_volume(&cube_mesh(650_000.0, 4_850_000.0, 1_450.0, 12.0))?;
    let trans_ok = (v_origin.volume_m3.value() - v_utm.volume_m3.value()).abs() < 1e-9;
    rows.push(MetamorphicCheckRow {
        relation_id: "META-OPS-MESH-UTM-TRANSLATION".to_string(),
        passed: trans_ok,
        detail: format!(
            "delta_m3={:.3e}",
            (v_origin.volume_m3.value() - v_utm.volume_m3.value()).abs()
        ),
    });

    // 3. Particle ESS is invariant under positive weight rescaling w -> 7.5 * w (G-STRATA-8).
    let w_base = [1.0, 2.5, 0.7, 4.2, 1.8];
    let w_scaled: Vec<_> = w_base.iter().map(|&w| Qty::new(w * 7.5)).collect();
    let e1 = evaluate_particle_ess(&ParticleEssInput {
        domain_id: "D1".to_string(),
        unnormalized_weights: w_base.into_iter().map(Qty::new).collect(),
        min_ess_fraction: Qty::new(0.30),
    })?;
    let e2 = evaluate_particle_ess(&ParticleEssInput {
        domain_id: "D1".to_string(),
        unnormalized_weights: w_scaled,
        min_ess_fraction: Qty::new(0.30),
    })?;
    let ess_ok = (e1.ess.value() - e2.ess.value()).abs() < 1e-12;
    rows.push(MetamorphicCheckRow {
        relation_id: "META-STRATA-ESS-SCALE-INVARIANCE".to_string(),
        passed: ess_ok,
        detail: format!("delta_ess={:.3e}", (e1.ess.value() - e2.ess.value()).abs()),
    });

    // 4. Swebrec CDF is strictly monotone non-decreasing across sieve sizes (fmine-blast).
    let sw = evaluate_swebrec(&SwebrecInput {
        domain_id: "META-SW".to_string(),
        x50_mm: Qty::new(180.0),
        x_max_mm: Qty::new(1_000.0),
        undulation_b: Qty::new(2.1),
        eval_sizes_mm: vec![
            Qty::new(5.0),
            Qty::new(20.0),
            Qty::new(80.0),
            Qty::new(180.0),
            Qty::new(400.0),
            Qty::new(850.0),
        ],
        domain_calibrated: false,
    })?;
    let sw_mono = sw
        .passing_curve
        .windows(2)
        .all(|w| w[0].1.value() < w[1].1.value());
    rows.push(MetamorphicCheckRow {
        relation_id: "META-BLAST-SWEBREC-MONOTONE".to_string(),
        passed: sw_mono,
        detail: format!("points={}", sw.passing_curve.len()),
    });

    // 5. GB-17 queue wait increases monotonically with fleet size N (fmine-ops::haul).
    let q8 = evaluate_fleet_queue_bounds(&LoadHaulFleetConfig::gb17_single_shovel(8, 1))?;
    let q10 = evaluate_fleet_queue_bounds(&LoadHaulFleetConfig::gb17_single_shovel(10, 1))?;
    let q14 = evaluate_fleet_queue_bounds(&LoadHaulFleetConfig::gb17_single_shovel(14, 1))?;
    let q_mono = q8.finite_source_mean_queue_min.value() < q10.finite_source_mean_queue_min.value()
        && q10.finite_source_mean_queue_min.value() < q14.finite_source_mean_queue_min.value();
    rows.push(MetamorphicCheckRow {
        relation_id: "META-OPS-QUEUE-MONOTONE-FLEET".to_string(),
        passed: q_mono,
        detail: format!(
            "W8={:.2}<W10={:.2}<W14={:.2}",
            q8.finite_source_mean_queue_min.value(),
            q10.finite_source_mean_queue_min.value(),
            q14.finite_source_mean_queue_min.value()
        ),
    });

    // 6. Stochastic LOM positive cash-flow scaling scales VSS & EVPI linearly (BD-270).
    let base_slom = evaluate_stochastic_lom(&StochasticLomInput {
        study_id: "META-SLOM".to_string(),
        discount_rate: Qty::new(0.08),
        reconciliation_calibrated: true,
        candidate_plans: vec![
            CandidateLomPlan {
                plan_id: "DET".to_string(),
                is_deterministic_mean_plan: true,
                realization_period_cashflows_usd: vec![vec![Qty::new(10.0)], vec![Qty::new(30.0)]],
            },
            CandidateLomPlan {
                plan_id: "STOCH".to_string(),
                is_deterministic_mean_plan: false,
                realization_period_cashflows_usd: vec![vec![Qty::new(20.0)], vec![Qty::new(26.0)]],
            },
        ],
    })?;
    let scaled_slom = evaluate_stochastic_lom(&StochasticLomInput {
        study_id: "META-SLOM".to_string(),
        discount_rate: Qty::new(0.08),
        reconciliation_calibrated: true,
        candidate_plans: vec![
            CandidateLomPlan {
                plan_id: "DET".to_string(),
                is_deterministic_mean_plan: true,
                realization_period_cashflows_usd: vec![vec![Qty::new(50.0)], vec![Qty::new(150.0)]],
            },
            CandidateLomPlan {
                plan_id: "STOCH".to_string(),
                is_deterministic_mean_plan: false,
                realization_period_cashflows_usd: vec![
                    vec![Qty::new(100.0)],
                    vec![Qty::new(130.0)],
                ],
            },
        ],
    })?;
    let scale_ok = (scaled_slom.vss.mean_usd.value() - 5.0 * base_slom.vss.mean_usd.value()).abs()
        < 1e-10
        && (scaled_slom.evpi.mean_usd.value() - 5.0 * base_slom.evpi.mean_usd.value()).abs()
            < 1e-10;
    rows.push(MetamorphicCheckRow {
        relation_id: "META-PLAN-STOCHASTIC-HOMOGENEITY".to_string(),
        passed: scale_ok,
        detail: format!(
            "vss_ratio={:.6}",
            scaled_slom.vss.mean_usd.value() / base_slom.vss.mean_usd.value()
        ),
    });

    let all_passed = rows.iter().all(|r| r.passed);
    let mut enc = Encoder::new_frame(*b"META", 1);
    enc.put_u64(rows.len() as u64);
    for r in &rows {
        enc.put_str(&r.relation_id);
        enc.put_u8(u8::from(r.passed));
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(MetamorphicSuiteReport {
        rows,
        all_passed,
        digest_hex,
    })
}
