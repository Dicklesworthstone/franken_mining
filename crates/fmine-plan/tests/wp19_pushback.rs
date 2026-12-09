#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-K3 verification of Pushback `fmine-plan` (`BD-306`, `BD-319`, plan §15.6;
//! Carlin `Tables 13-7..13-16`, Pueblo Viejo `Tables 15-2..15-8`, Turquoise Ridge `E180`/`E182`,
//! Cortez `E183`, inter-complex tolling `E658`/`E663`).

use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_plan::blend::{
    BlendWindowForm, DeleteriousAttributes, DilutionMixInput, ElementWindowSpec,
    RefractoryFeedParcel, TrugCo3PenaltyInput, TwoSidedBlendInput,
    apply_dilution_preserving_attributes, evaluate_trug_co3_penalty,
    evaluate_two_sided_blend_window,
};
use fmine_plan::cutoff::{
    FixedPointCutoffInput, LaneCutoffInput, MassBasis, RecoveryCurveModel, evaluate_lane_cutoffs,
    solve_fixed_point_cutoff,
};
use fmine_plan::refractory::{
    AutoclaveCampaignInput, AutoclaveMode, AutoclavePeriodFeed, CurvatureCorrectionInput,
    FourCornersInput, GradeMomentsOpt, evaluate_four_corners_roaster,
    evaluate_roaster_curvature_correction, optimize_autoclave_campaign_modes,
};
use fmine_plan::routes::{
    InterComplexArcInput, PoxRouteParcel, PoxRouteSplitInput, PuebloViejoCostInput, SulfurBasis,
    evaluate_inter_complex_arc, evaluate_pueblo_viejo_float_pox_cost,
    optimize_pueblo_viejo_pox_route_split,
};
use fmine_plan::stochastic::{CandidateLomPlan, StochasticLomInput, evaluate_stochastic_lom};
use fmine_units::Qty;

#[test]
fn test_bd306_trug_co3_penalty_dilution_attributes_and_fixed_point_cutoff() {
    // 1. TRUG dilution fixture: 0 g/t hanging-wall carbonate waste still carries high CO3 & As!
    let diluted = apply_dilution_preserving_attributes(&DilutionMixInput {
        parcel_id: "TRUG-ST-101".to_string(),
        ore_tonnes: Qty::new(1_000.0),
        ore_au_gpt: Qty::new(10.0),
        ore_attrs: DeleteriousAttributes {
            sulfide_sulfur_pct: Qty::new(1.5),
            co3_pct: Qty::new(3.6),
            tcm_pct: Qty::new(0.6),
            arsenic_ppm: Qty::new(600.0),
            mercury_ppm: Qty::new(8.0),
            preg_rob_index: Qty::new(5.0),
        },
        dilution_tonnes: Qty::new(250.0), // 20% dilution of total
        dilution_au_gpt: Qty::new(0.0),
        dilution_attrs: DeleteriousAttributes {
            sulfide_sulfur_pct: Qty::new(0.5),
            co3_pct: Qty::new(11.6), // high-carbonate wall rock pushes CO3 from 3.6% -> 5.2%!
            tcm_pct: Qty::new(0.2),
            arsenic_ppm: Qty::new(1_600.0),
            mercury_ppm: Qty::new(12.0),
            preg_rob_index: Qty::new(2.0),
        },
    })
    .expect("TRUG dilution valid");
    assert!((diluted.total_tonnes.value() - 1_250.0).abs() < 1e-12);
    assert!((diluted.diluted_au_gpt.value() - 8.0).abs() < 1e-12);
    assert!((diluted.diluted_attrs.co3_pct.value() - 5.2).abs() < 1e-12);
    assert!((diluted.diluted_attrs.arsenic_ppm.value() - 800.0).abs() < 1e-12);
    assert!(diluted.co3_shift_pct.value() > 1.5);

    // 2. Turquoise Ridge CO3 linearised per-block penalty vs credit (E180: <3.7% credit, >4.3% cost).
    let pen = evaluate_trug_co3_penalty(&TrugCo3PenaltyInput {
        block_id: "TRUG-ST-101".to_string(),
        co3_pct: diluted.diluted_attrs.co3_pct,
        credit_below_co3_pct: Qty::new(3.7),
        penalty_above_co3_pct: Qty::new(4.3),
        acid_cost_usd_per_t_per_pct: Qty::new(3.50),
        acid_credit_usd_per_t_per_pct: Qty::new(2.00),
    })
    .expect("CO3 penalty valid");
    assert_eq!(pen.blend_form, BlendWindowForm::PerBlockLinearizedPenalty);
    assert!((pen.signed_cost_adjustment_usd_per_t.value() - (0.9 * 3.50)).abs() < 1e-12);

    let cred = evaluate_trug_co3_penalty(&TrugCo3PenaltyInput {
        block_id: "TRUG-LOW-CO3".to_string(),
        co3_pct: Qty::new(3.2),
        credit_below_co3_pct: Qty::new(3.7),
        penalty_above_co3_pct: Qty::new(4.3),
        acid_cost_usd_per_t_per_pct: Qty::new(3.50),
        acid_credit_usd_per_t_per_pct: Qty::new(2.00),
    })
    .expect("CO3 credit valid");
    assert!((cred.signed_cost_adjustment_usd_per_t.value() + 1.0).abs() < 1e-12);

    // 3. Fixed-point cut-off with grade-dependent R(g): reproduces TRUG 5.665 g/t at R = 79.6% (E182)
    //    and converts explicit $/st <-> $/t without silent mixing (E183).
    //    Using R(g) = 0.85 - 0.3059 / g -> at g = 5.665 g/t, R = 0.79600...
    let trug_co = solve_fixed_point_cutoff(&FixedPointCutoffInput {
        site_label: "TURQUOISE-RIDGE-UG-E182".to_string(),
        cost_mass_basis: MassBasis::MetricTonne,
        total_cost_usd_per_mass_unit: Qty::new(202.98),
        metal_price_usd_per_oz: Qty::new(1_400.0),
        refining_cost_usd_per_oz: Qty::new(0.0),
        royalty_fraction: Qty::new(0.0),
        payable_fraction: Qty::new(1.0),
        recovery_model: RecoveryCurveModel::Hyperbolic {
            a: Qty::new(0.85),
            b_gpt: Qty::new(0.3059),
        },
        initial_guess_gpt: Qty::new(4.0),
        tolerance_gpt: Qty::new(1e-10),
        max_iterations: 100,
    })
    .expect("fixed-point converges");
    assert!((trug_co.cutoff_grade_gpt.value() - 5.665).abs() < 0.01);
    assert!((trug_co.recovery_at_cutoff.value() - 0.796).abs() < 0.002);
    assert!(
        (trug_co.cost_usd_per_short_ton.value()
            - trug_co.cost_usd_per_metric_tonne.value() * 0.907_184_74)
            .abs()
            < 1e-9
    );

    // 4. Lane's three cut-offs: g_mill > g_mine whenever (f + F) > 0.
    let lane = evaluate_lane_cutoffs(&LaneCutoffInput {
        processing_cost_usd_per_t: Qty::new(45.0),
        metal_price_usd_per_oz: Qty::new(2_500.0),
        selling_cost_usd_per_oz: Qty::new(20.0),
        recovery: Qty::new(0.88),
        fixed_cost_usd_per_yr: Qty::new(80_000_000.0),
        discount_rate: Qty::new(0.08),
        remaining_npv_usd: Qty::new(1_500_000_000.0),
        mill_capacity_t_per_yr: Qty::new(5_000_000.0),
        market_capacity_oz_per_yr: Qty::new(1_000_000.0),
    })
    .expect("Lane cutoffs valid");
    assert!(lane.g_mill_gpt.value() > lane.g_mine_gpt.value());
    assert!(lane.g_market_gpt.value() > lane.g_mine_gpt.value());
    assert!((lane.mill_opportunity_dual_usd_per_t.value() - 40.0).abs() < 1e-9);
}

#[test]
fn test_bd319_carlin_refractory_windows_four_corners_curvature_and_autoclave_dp() {
    // 1. Goldstrike Roaster two-sided windows (Table 13-7, E172): blending high-SS + low-SS meets [0.8, 1.8]%!
    let gs_blend = evaluate_two_sided_blend_window(&TwoSidedBlendInput {
        circuit_id: "CARLIN-GOLDSTRIKE-ROASTER-T13-7".to_string(),
        blend_form: BlendWindowForm::HardScheduleCap,
        parcels: vec![
            RefractoryFeedParcel {
                parcel_id: "HIGH-SS-ORE".to_string(),
                tonnes: Qty::new(500.0),
                attrs: DeleteriousAttributes {
                    sulfide_sulfur_pct: Qty::new(2.2),
                    co3_pct: Qty::new(16.0),
                    tcm_pct: Qty::new(1.1),
                    arsenic_ppm: Qty::new(1_400.0),
                    mercury_ppm: Qty::new(10.0),
                    preg_rob_index: Qty::new(4.0),
                },
            },
            RefractoryFeedParcel {
                parcel_id: "LOW-SS-ORE".to_string(),
                tonnes: Qty::new(500.0),
                attrs: DeleteriousAttributes {
                    sulfide_sulfur_pct: Qty::new(0.6),
                    co3_pct: Qty::new(15.0),
                    tcm_pct: Qty::new(0.8),
                    arsenic_ppm: Qty::new(900.0),
                    mercury_ppm: Qty::new(6.0),
                    preg_rob_index: Qty::new(2.0),
                },
            },
        ],
        windows: ElementWindowSpec::carlin_goldstrike_roaster_windows(),
    })
    .expect("Goldstrike blend valid");
    assert!(gs_blend.all_windows_satisfied);
    assert!((gs_blend.element_statuses[0].blended_value.value() - 1.4).abs() < 1e-12); // SS = 1.4% in [0.8, 1.8]%

    // Fuel starvation (SS = 0.5% < 0.8% lower bound) is flagged!
    let starved = evaluate_two_sided_blend_window(&TwoSidedBlendInput {
        circuit_id: "CARLIN-GOLDSTRIKE-STARVED".to_string(),
        blend_form: BlendWindowForm::HardScheduleCap,
        parcels: vec![RefractoryFeedParcel {
            parcel_id: "STARVED-ORE".to_string(),
            tonnes: Qty::new(1_000.0),
            attrs: DeleteriousAttributes {
                sulfide_sulfur_pct: Qty::new(0.5),
                co3_pct: Qty::new(16.0),
                tcm_pct: Qty::new(0.95),
                arsenic_ppm: Qty::new(800.0),
                mercury_ppm: Qty::new(5.0),
                preg_rob_index: Qty::new(1.0),
            },
        }],
        windows: ElementWindowSpec::carlin_goldstrike_roaster_windows(),
    })
    .expect("starved evaluates");
    assert!(!starved.all_windows_satisfied);
    assert!(!starved.element_statuses[0].within_window);

    // 2. Four Corners affine (g, As) recovery (Table 13-16, E661).
    let fc = evaluate_four_corners_roaster(&FourCornersInput {
        block_id: "FC-BLK-01".to_string(),
        grade_opt: Qty::new(0.20),
        arsenic_ppm: Qty::new(500.0),
    })
    .expect("Four Corners valid");
    let expected_t = 1.821e-5 * 500.0 + 0.127 * 0.20 - 4.890e-4;
    assert!((fc.tail_grade_opt.value() - expected_t).abs() < 1e-12);
    assert!((fc.recovered_grade_opt.value() - (0.20 - expected_t)).abs() < 1e-12);

    // 3. Goldstrike roaster 2nd-order Jensen curvature correction (Table 13-12, E660):
    //    Inflection at 2 / 12.94 = 0.15456 opt ≈ 5.30 g/t: convex below, concave above!
    let low_g =
        evaluate_roaster_curvature_correction(&CurvatureCorrectionInput::goldstrike_roaster(
            "LOW-GRADE",
            GradeMomentsOpt {
                mean_grade_opt: Qty::new(0.08), // ~2.74 g/t < 5.30 g/t -> convex -> plug-in understates recovery!
                grade_std_opt: Qty::new(0.03),
            },
        ))
        .expect("low grade curvature");
    assert!((low_g.inflection_grade_gpt.value() - 5.299).abs() < 0.01);
    assert!(low_g.second_derivative_f2.value() > 0.0);
    assert!(low_g.jensen_correction_opt.value() > 0.0);
    assert!(low_g.plug_in_understates_recovery);

    let high_g =
        evaluate_roaster_curvature_correction(&CurvatureCorrectionInput::goldstrike_roaster(
            "HIGH-GRADE",
            GradeMomentsOpt {
                mean_grade_opt: Qty::new(0.30), // ~10.29 g/t > 5.30 g/t -> concave -> plug-in overstates recovery!
                grade_std_opt: Qty::new(0.05),
            },
        ))
        .expect("high grade curvature");
    assert!(high_g.second_derivative_f2.value() < 0.0);
    assert!(high_g.jensen_correction_opt.value() < 0.0);
    assert!(!high_g.plug_in_understates_recovery);

    // 4. Goldstrike autoclave campaign mode-switching DP (Tables 13-9..13-14, E659):
    //    Acidic gives +8.09 pp recovery when feed allows, unless switching cost outweighs a 1-period dip.
    let camp = optimize_autoclave_campaign_modes(&AutoclaveCampaignInput {
        circuit_id: "GOLDSTRIKE-AUTOCLAVE".to_string(),
        initial_mode: AutoclaveMode::Alkaline,
        metal_price_usd_per_oz: Qty::new(2_500.0),
        acidic_recovery_uplift: Qty::new(0.0809),
        mode_switch_cost_usd: Qty::new(2_000_000.0),
        periods: vec![
            AutoclavePeriodFeed {
                period_id: "2027Q1".to_string(),
                tonnes: Qty::new(500_000.0),
                grade_opt: Qty::new(0.15),
                sulfide_sulfur_pct: Qty::new(2.0),
                co3_pct: Qty::new(10.0), // > 8% -> Alkaline only
                alkaline_recovery_fraction: Qty::new(0.78),
                alkaline_cost_usd_per_t: Qty::new(38.0),
                acidic_cost_usd_per_t: Qty::new(42.0),
                flexible_feed_chemistry: false,
            },
            AutoclavePeriodFeed {
                period_id: "2027Q2".to_string(),
                tonnes: Qty::new(500_000.0),
                grade_opt: Qty::new(0.18),
                sulfide_sulfur_pct: Qty::new(2.1),
                co3_pct: Qty::new(5.5), // < 8% & SS < 2.8% -> Acidic only!
                alkaline_recovery_fraction: Qty::new(0.78),
                alkaline_cost_usd_per_t: Qty::new(38.0),
                acidic_cost_usd_per_t: Qty::new(42.0),
                flexible_feed_chemistry: false,
            },
            AutoclavePeriodFeed {
                period_id: "2027Q3".to_string(),
                tonnes: Qty::new(500_000.0),
                grade_opt: Qty::new(0.18),
                sulfide_sulfur_pct: Qty::new(2.1),
                co3_pct: Qty::new(5.5),
                alkaline_recovery_fraction: Qty::new(0.78),
                alkaline_cost_usd_per_t: Qty::new(38.0),
                acidic_cost_usd_per_t: Qty::new(42.0),
                flexible_feed_chemistry: false,
            },
        ],
    })
    .expect("campaign DP valid");
    assert_eq!(camp.switch_count, 1);
    assert_eq!(camp.decisions[0].mode, AutoclaveMode::Alkaline);
    assert_eq!(camp.decisions[1].mode, AutoclaveMode::Acidic);
    assert!((camp.decisions[1].recovery_fraction.value() - 0.8609).abs() < 1e-12);
    assert!(!camp.reserve_disclosure_claim);
}

#[test]
fn test_bd319_pueblo_viejo_table_15_4_cost_pox_route_split_and_inter_complex_tolling() {
    // 1. Pueblo Viejo Table 15-4 / Table 15-8 exact oracle (E664):
    //    At S = 0.0904 and P = 0.07912 $/kWh: plant $7.30 + power $7.45 = $14.76/t!
    let pv_cost = evaluate_pueblo_viejo_float_pox_cost(&PuebloViejoCostInput {
        parcel_id: "PV-LOM-AVG-S0904".to_string(),
        total_sulfur_value: Qty::new(0.0904),
        sulfur_basis: SulfurBasis::MassFraction,
        power_price_usd_per_kwh: Qty::new(0.07912),
        ore_mining_cost_usd_per_t: Qty::new(3.20),
        waste_mining_cost_usd_per_t: Qty::new(3.68),
        ore_tsf_sustaining_usd_per_t: Qty::new(5.96),
        waste_tsf_sustaining_usd_per_t: Qty::new(2.25),
    })
    .expect("Table 15-4 valid");
    assert!((pv_cost.plant_variable_cost_usd_per_t.value() - 7.3036).abs() < 0.01);
    assert!((pv_cost.power_variable_cost_usd_per_t.value() - 7.4530).abs() < 0.01);
    assert!((pv_cost.total_float_pox_variable_cost_usd_per_t.value() - 14.76).abs() < 0.01);
    assert!((pv_cost.incremental_ore_mining_cost_usd_per_t.value() + 0.48).abs() < 1e-12);
    assert!((pv_cost.incremental_tsf_sustaining_usd_per_t.value() - 3.71).abs() < 1e-12);

    // G-UNIT-4: passing 9.04 as WeightPercent refuses with FMINE-REF-105!
    let unit_err = evaluate_pueblo_viejo_float_pox_cost(&PuebloViejoCostInput {
        parcel_id: "PV-BAD-PERCENT".to_string(),
        total_sulfur_value: Qty::new(9.04),
        sulfur_basis: SulfurBasis::WeightPercent,
        power_price_usd_per_kwh: Qty::new(0.07912),
        ore_mining_cost_usd_per_t: Qty::new(3.20),
        waste_mining_cost_usd_per_t: Qty::new(3.68),
        ore_tsf_sustaining_usd_per_t: Qty::new(5.96),
        waste_tsf_sustaining_usd_per_t: Qty::new(2.25),
    })
    .expect_err("WeightPercent sulfur must refuse FMINE-REF-105");
    assert_eq!(unit_err.code, RefusalCode::BasisMismatch105.as_str());

    // 2. Dynamic Direct POX vs Flotation+POX route split under binding autoclave Cap_S:
    //    P1 upgrade slope (110 - 80) / (0.06 - 0.042) = $1,666.67/t S beats P2 float slope
    //    50 / 0.06 = $833.33/t S -> exact global optimum puts all 1 Mt of P1 on Direct POX (60 kt S)
    //    and 666.67 kt of P2 on Float+POX (40 kt S), yielding exact +$15.0M uplift and KKT dual
    //    lambda_S = $833.3333/t S!
    let split = optimize_pueblo_viejo_pox_route_split(&PoxRouteSplitInput {
        period_id: "PV-2029".to_string(),
        autoclave_sulfur_capacity_tonnes: Qty::new(100_000.0),
        parcels: vec![
            PoxRouteParcel {
                parcel_id: "P1-HIGH-AU-LOW-S".to_string(),
                tonnes: Qty::new(1_000_000.0),
                sulfur_fraction: Qty::new(0.06),
                float_sulfur_reporting_fraction: Qty::new(0.70),
                direct_pox_margin_usd_per_t: Qty::new(110.0), // cheaper & higher recovery than float
                float_pox_margin_usd_per_t: Qty::new(80.0),
            },
            PoxRouteParcel {
                parcel_id: "P2-MED-AU-HIGH-S".to_string(),
                tonnes: Qty::new(1_000_000.0),
                sulfur_fraction: Qty::new(0.12),
                float_sulfur_reporting_fraction: Qty::new(0.50), // float halves autoclave sulfur load!
                direct_pox_margin_usd_per_t: Qty::new(55.0),
                float_pox_margin_usd_per_t: Qty::new(50.0),
            },
        ],
    })
    .expect("route split valid");
    assert!((split.total_sulfur_used_tonnes.value() - 100_000.0).abs() < 1e-6);
    assert!((split.dynamic_split_uplift_usd.value() - 15_000_000.0).abs() < 1.0);
    assert!((split.sulfur_shadow_price_usd_per_t_s.value() - (50.0 / 0.06)).abs() < 1e-6);
    assert!((split.allocations[0].direct_pox_tonnes.value() - 1_000_000.0).abs() < 1e-6);
    assert!(split.allocations[0].float_pox_tonnes.value().abs() < 1e-6);
    assert!((split.allocations[1].float_pox_tonnes.value() - (40_000.0 / 0.06)).abs() < 1e-3);
    // Exact conservation per parcel (INV-005).
    for a in &split.allocations {
        assert!(
            (a.direct_pox_tonnes.value() + a.float_pox_tonnes.value() + a.rejected_tonnes.value()
                - 1_000_000.0)
                .abs()
                < 1e-6
        );
    }

    // 3. Inter-complex haulage & JV shadow tolling (E658, E663): Fourmile 100% -> NGM Goldstrike 61.5%.
    let arc = evaluate_inter_complex_arc(&InterComplexArcInput {
        arc_id: "FOURMILE-TO-GOLDSTRIKE-E658".to_string(),
        source_complex: "Fourmile (100% Barrick)".to_string(),
        destination_plant: "NGM Goldstrike Roaster (61.5% Barrick)".to_string(),
        haul_distance_km: Qty::new(115.0),
        haul_cost_usd_per_t_km: Qty::new(0.12),
        tonnes: Qty::new(500_000.0),
        plant_net_value_usd_per_t: Qty::new(320.0),
        source_ownership_fraction: Qty::new(1.0),
        destination_ownership_fraction: Qty::new(0.615),
        shadow_toll_usd_per_t: Qty::new(25.0),
    })
    .expect("inter-complex arc valid");
    assert!(arc.ownership_boundary_crossed);
    assert!((arc.haul_cost_usd_per_t.value() - 13.8).abs() < 1e-12);
    // Net JV toll transfer = 500k * $25 * (1.0 - 0.615) = $4,812,500
    assert!((arc.net_jv_toll_transfer_usd.value() - 4_812_500.0).abs() < 1e-6);
    assert!(
        (arc.owner_attributable_margin_usd.value()
            - (arc.project_100pct_margin_usd.value() - 4_812_500.0))
            .abs()
            < 1e-6
    );
    assert!(!arc.reserve_disclosure_claim);
}

#[test]
fn test_bd270_stochastic_lom_vss_and_evpi_with_paired_cis() {
    // 20 calibrated Strata realizations: deterministic mean-model plan suffers severe downside
    // mill-starvation recourse penalties on low-grade realizations, whereas the stochastic
    // pre-strip/stockpile-buffered plan gives statistically positive VSS > 0 with tight 95% CI,
    // and an aggressive high-grade plan wins on top realizations (so EVPI > 0)!
    let mut det_cfs = Vec::with_capacity(20);
    let mut stoch_cfs = Vec::with_capacity(20);
    let mut aggr_cfs = Vec::with_capacity(20);
    for w in 0..20 {
        let low_grade_regime = w < 10;
        let noise = ((w % 5) as f64 - 2.0) * 1_500_000.0;
        if low_grade_regime {
            det_cfs.push(vec![
                Qty::new(35_000_000.0 + noise),
                Qty::new(30_000_000.0),
                Qty::new(28_000_000.0),
            ]);
            stoch_cfs.push(vec![
                Qty::new(56_000_000.0 + noise),
                Qty::new(54_000_000.0),
                Qty::new(52_000_000.0),
            ]);
            aggr_cfs.push(vec![
                Qty::new(20_000_000.0 + noise),
                Qty::new(22_000_000.0),
                Qty::new(20_000_000.0),
            ]);
        } else {
            det_cfs.push(vec![
                Qty::new(70_000_000.0 + noise),
                Qty::new(68_000_000.0),
                Qty::new(65_000_000.0),
            ]);
            stoch_cfs.push(vec![
                Qty::new(67_000_000.0 + noise),
                Qty::new(66_000_000.0),
                Qty::new(64_000_000.0),
            ]);
            aggr_cfs.push(vec![
                Qty::new(88_000_000.0 + noise),
                Qty::new(85_000_000.0),
                Qty::new(82_000_000.0),
            ]);
        }
    }

    let rep = evaluate_stochastic_lom(&StochasticLomInput {
        study_id: "LOM-2027-STOCH-M6".to_string(),
        discount_rate: Qty::new(0.08),
        reconciliation_calibrated: true,
        candidate_plans: vec![
            CandidateLomPlan {
                plan_id: "DET-MEAN-PLAN".to_string(),
                is_deterministic_mean_plan: true,
                realization_period_cashflows_usd: det_cfs.clone(),
            },
            CandidateLomPlan {
                plan_id: "STOCH-BUFFERED-PLAN".to_string(),
                is_deterministic_mean_plan: false,
                realization_period_cashflows_usd: stoch_cfs.clone(),
            },
            CandidateLomPlan {
                plan_id: "AGGR-HIGHGRADE-PLAN".to_string(),
                is_deterministic_mean_plan: false,
                realization_period_cashflows_usd: aggr_cfs.clone(),
            },
        ],
    })
    .expect("stochastic LOM valid");

    // Birge-Louveaux inequalities: EEV <= RP <= WS!
    assert_eq!(rep.deterministic_plan_id, "DET-MEAN-PLAN");
    assert_eq!(rep.best_stochastic_plan_id, "STOCH-BUFFERED-PLAN");
    assert!(rep.eev_usd.value() < rep.rp_usd.value());
    assert!(rep.rp_usd.value() < rep.ws_usd.value());
    assert!((rep.vss.mean_usd.value() - (rep.rp_usd.value() - rep.eev_usd.value())).abs() < 1e-4);
    assert!((rep.evpi.mean_usd.value() - (rep.ws_usd.value() - rep.rp_usd.value())).abs() < 1e-4);
    assert!(rep.vss_statistically_positive_95);
    assert!(rep.vss.ci95_low_usd.value() > 0.0);
    assert!(rep.evpi.mean_usd.value() > 0.0);
    assert_eq!(rep.evidence_class, EvidenceClass::ModelledCalibrated);
    assert!(!rep.reserve_disclosure_claim);
    assert!(!rep.execution_authorized);

    // Uncalibrated realizations -> stays ModelledUncalibrated (INV-006).
    let uncal = evaluate_stochastic_lom(&StochasticLomInput {
        study_id: "LOM-2027-UNCAL".to_string(),
        discount_rate: Qty::new(0.08),
        reconciliation_calibrated: false,
        candidate_plans: vec![
            CandidateLomPlan {
                plan_id: "DET-MEAN-PLAN".to_string(),
                is_deterministic_mean_plan: true,
                realization_period_cashflows_usd: det_cfs,
            },
            CandidateLomPlan {
                plan_id: "STOCH-BUFFERED-PLAN".to_string(),
                is_deterministic_mean_plan: false,
                realization_period_cashflows_usd: stoch_cfs,
            },
        ],
    })
    .expect("uncalibrated evaluates");
    assert_eq!(uncal.evidence_class, EvidenceClass::ModelledUncalibrated);
}
