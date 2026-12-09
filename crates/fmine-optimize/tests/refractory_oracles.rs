#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Printed technical-report oracles, exact DP enumeration checks, and guard tests for `BD-306` and
//! `BD-319` (`fmine-optimize::cutoff::refractory` & `plan_cert`, plan §15.6).

use std::collections::BTreeMap;

use fmine_core::plan_cert::{PlanCalibrationStatus, PlanCertificate, PlanHorizon};
use fmine_numerics::exact_feas::Rat;
use fmine_optimize::cutoff::refractory::{
    AutoclaveCampaignRequest, AutoclaveMode, AutoclavePeriodOffer, BlendWindowForm,
    ChemistryParcel, ComplexPlantDest, ComplexSupplyParcel, CostMassBasis,
    CurvatureCorrectionRequest, CurvatureCurveSpec, CurvatureRegime, FixedPointCutoffRequest,
    FourCornersBlockInput, GradeBasis, GradeRecoveryLaw, InterComplexArc,
    InterComplexRoutingRequest, PerBlockPenaltyRule, PoxSplitParcel, PoxSplitScenario,
    PuebloViejoMiningAndTsfCosts, PuebloViejoSulfurCostCard, RefractoryCircuitWindow,
    RefractoryParcel, dilute_block_with_deleterious_attributes, evaluate_block_blend_penalty,
    evaluate_curvature_correction, evaluate_four_corners_roaster,
    solve_autoclave_campaign_schedule, solve_fixed_point_cutoff, solve_inter_complex_routing,
    solve_pueblo_viejo_pox_split, solve_refractory_blend,
};
use fmine_optimize::pitflow::{ClosureProblem, solve as solve_pit};
use fmine_optimize::plan_cert::{PlanCertMetadata, blend_window_form_of, certify_ultimate_pit};

fn q(s: &str) -> Rat {
    Rat::from_decimal_str(s).unwrap()
}

fn assays(pairs: &[(&str, &str)]) -> BTreeMap<String, Rat> {
    pairs.iter().map(|&(k, v)| (k.to_string(), q(v))).collect()
}

#[test]
fn test_bd306_plan_certificate_records_blend_window_form() {
    let problem = ClosureProblem::from_requirements(vec![-2, 5], &[vec![], vec![0]]).unwrap();
    let sol = solve_pit(&problem).unwrap();

    for (form, rule) in [
        (BlendWindowForm::PerBlockPenalty, "trug.sage.co3.e180@v1"),
        (
            BlendWindowForm::ScheduleCap,
            "carlin.goldstrike_roaster.t13_7@v1",
        ),
        (
            BlendWindowForm::HybridPenaltyAndScheduleCap,
            "trug.pit_plus_sched@v1",
        ),
    ] {
        let meta = PlanCertMetadata {
            plan_id: format!("plan_{}", form.as_str()),
            horizon: PlanHorizon::Strategic,
            code_revision: "test-rev".to_string(),
            opt_set_id: "opt-set-1".to_string(),
            currency_code: "USD".to_string(),
            value_scale_denominator: 1,
            saa: None,
            vss: None,
            calibration: PlanCalibrationStatus::Uncalibrated,
            inputs: vec![],
            extra_refusal_codes: vec![],
        }
        .with_blend_window_form(form, rule);

        let cert = certify_ultimate_pit(&meta, &problem, &sol).unwrap();
        let bytes = cert.to_bytes().unwrap();
        let decoded = PlanCertificate::from_bytes(&bytes).unwrap();
        assert_eq!(blend_window_form_of(&decoded), Some(form));
    }
}

#[test]
fn test_bd306_trug_fixed_point_cutoff_e182_and_cortez_unit_trap_e183() {
    // FACT E182 (TRUG Table 14-5): total cost $243.89/t, $1,700/oz, AB495 1.02%, refining $0.38/oz,
    // R(g) = 100.79% - 155.7% * 0.771 / g => g = 5.665 g/t, R = 79.6%.
    let trug = solve_fixed_point_cutoff(&FixedPointCutoffRequest {
        scenario_id: "trug_ug_e182".to_string(),
        total_cost_per_mass_unit: q("243.89"),
        cost_mass_basis: CostMassBasis::MetricTonne,
        metal_price_per_troy_oz: q("1700"),
        royalty_fraction: q("0.0102"),
        refining_cost_per_troy_oz: q("0.38"),
        grade_basis: GradeBasis::GramsPerMetricTonne,
        explicit_mass_conversion: None,
        recovery_law: GradeRecoveryLaw::HyperbolicTcm {
            intercept_fraction: q("1.0079"),
            tcm_slope: q("1.557"),
            tcm_pct: q("0.771"),
            min_recovery: q("0.50"),
            max_recovery: q("0.98"),
        },
    })
    .unwrap();

    assert_eq!(
        trug.balance_residual,
        Rat::from_integer(0),
        "exact rational fixed point must close with zero residual"
    );
    assert!(
        (trug.cutoff_grade.to_f64() - 5.665).abs() < 0.001,
        "TRUG E182 cutoff expected ~5.665 g/t, got {}",
        trug.cutoff_grade.to_f64()
    );
    assert!(
        (trug.recovery_at_cutoff.to_f64() - 0.796).abs() < 0.001,
        "TRUG E182 recovery expected ~79.6%, got {}",
        trug.recovery_at_cutoff.to_f64()
    );

    // FACT E183 ($/t vs $/st unit trap): metric cost + oz/st grade without conversion MUST refuse (FMINE-REF-107).
    let missing_conv = solve_fixed_point_cutoff(&FixedPointCutoffRequest {
        scenario_id: "cortez_missing_conv".to_string(),
        total_cost_per_mass_unit: q("150.00"),
        cost_mass_basis: CostMassBasis::MetricTonne,
        metal_price_per_troy_oz: q("1400"),
        royalty_fraction: q("0"),
        refining_cost_per_troy_oz: q("0"),
        grade_basis: GradeBasis::TroyOzPerShortTon,
        explicit_mass_conversion: None,
        recovery_law: GradeRecoveryLaw::Constant {
            recovery: q("0.82"),
        },
    })
    .unwrap_err();
    assert_eq!(missing_conv.code, "FMINE-REF-107");

    // Supplying explicit Cortez 0.90718 t/st conversion succeeds cleanly and converts $/t -> $/st.
    let cortez = solve_fixed_point_cutoff(&FixedPointCutoffRequest {
        scenario_id: "cortez_e183".to_string(),
        total_cost_per_mass_unit: q("150.00"),
        cost_mass_basis: CostMassBasis::MetricTonne,
        metal_price_per_troy_oz: q("1400"),
        royalty_fraction: q("0"),
        refining_cost_per_troy_oz: q("0"),
        grade_basis: GradeBasis::TroyOzPerShortTon,
        explicit_mass_conversion: Some(q("0.90718")),
        recovery_law: GradeRecoveryLaw::Constant {
            recovery: q("0.82"),
        },
    })
    .unwrap();
    assert_eq!(cortez.cost_in_grade_mass_unit, q("136.077"));
    assert_eq!(cortez.balance_residual, Rat::from_integer(0));
}

#[test]
fn test_bd306_trug_dilution_carrying_deleterious_attributes_e180() {
    // FACT E180: Turquoise Ridge CO3 neutral [3.7%, 4.3%], acid cost > 4.3%, acid credit < 3.7%.
    let rule = PerBlockPenaltyRule::turquoise_ridge_e180_co3(q("8.0"), q("5.0")).unwrap();
    let credit_blk = evaluate_block_blend_penalty(&rule, &assays(&[("CO3_pct", "3.1")])).unwrap();
    assert_eq!(credit_blk.net_cost_per_dry_tonne, q("-3.0"));
    assert_eq!(credit_blk.form, BlendWindowForm::PerBlockPenalty);

    let ore = ChemistryParcel {
        parcel_id: "TRUG_STOPE_101".to_string(),
        dry_tonnes: q("800"),
        grade: q("12.0"),
        deleterious_assays: assays(&[("CO3_pct", "4.0"), ("TCM_pct", "0.60")]),
    };
    let high_carb_wall = ChemistryParcel {
        parcel_id: "TRUG_HANGINGWALL".to_string(),
        dry_tonnes: q("200"),
        grade: q("0.5"),
        deleterious_assays: assays(&[("CO3_pct", "9.0"), ("TCM_pct", "1.60")]),
    };

    let dil = dilute_block_with_deleterious_attributes(&ore, &high_carb_wall, Some(&rule)).unwrap();
    assert_eq!(dil.diluted_tonnes, q("1000"));
    assert_eq!(dil.diluted_grade, q("9.7"));
    assert_eq!(dil.diluted_assays["CO3_pct"], q("5.0"));
    assert_eq!(dil.diluted_assays["TCM_pct"], q("0.80"));
    // Before dilution: CO3=4.0% is inside neutral [3.7%, 4.3%] => $0/t.
    // After dilution: CO3=5.0% exceeds 4.3% by 0.7% => $5.60/t acid penalty!
    assert_eq!(dil.penalty_before.unwrap().net_cost_per_dry_tonne, q("0"));
    assert_eq!(dil.penalty_after.unwrap().net_cost_per_dry_tonne, q("5.6"));

    // Wall-rock omitting a tracked deleterious attribute MUST refuse (FMINE-REF-202), never assume 0.
    let incomplete_wall = ChemistryParcel {
        parcel_id: "WALL_MISSING_TCM".to_string(),
        dry_tonnes: q("200"),
        grade: q("0.5"),
        deleterious_assays: assays(&[("CO3_pct", "9.0")]),
    };
    let err =
        dilute_block_with_deleterious_attributes(&ore, &incomplete_wall, Some(&rule)).unwrap_err();
    assert_eq!(err.code, "FMINE-REF-202");
}

#[test]
fn test_bd319_carlin_two_sided_roaster_and_autoclave_campaign_mode_switching() {
    // 1. Goldstrike Roaster Table 13-7 (SS 0.8-1.8%, CO3 >= 14%, TCM 0.8-1.2%, As <= 1800 ppm).
    // Parcel A alone has SS=2.2% (too hot); Parcel B alone has SS=0.6% (too cold). Optimal blend mixes both!
    let gs_win = RefractoryCircuitWindow::goldstrike_roaster_table_13_7(q("1000")).unwrap();
    let roaster_parcels = vec![
        RefractoryParcel {
            parcel_id: "GS_HIGH_S".to_string(),
            source_class: "leeville_ug".to_string(),
            available_dry_tonnes: q("700"),
            margin_per_dry_tonne: q("120"),
            assays: assays(&[
                ("SS_pct", "2.2"),
                ("CO3_pct", "15.0"),
                ("TCM_pct", "1.0"),
                ("As_ppm", "900"),
            ]),
        },
        RefractoryParcel {
            parcel_id: "GS_LOW_S".to_string(),
            source_class: "meikle_ug".to_string(),
            available_dry_tonnes: q("600"),
            margin_per_dry_tonne: q("70"),
            assays: assays(&[
                ("SS_pct", "0.6"),
                ("CO3_pct", "16.0"),
                ("TCM_pct", "1.0"),
                ("As_ppm", "500"),
            ]),
        },
    ];
    let gs_sol = solve_refractory_blend(&gs_win, &roaster_parcels).unwrap();
    assert_eq!(gs_sol.total_tonnes, q("1000"));
    // Binding upper SS=1.8%: 2.2*x_A + 0.6*(1000 - x_A) = 1800 => 1.6*x_A = 1200 => x_A = 750 capped at 700!
    // Wait: at x_A=700, x_B=300 => SS = (1540+180)/1000 = 1.72% in [0.8%, 1.8%], so x_A=700, x_B=300!
    assert_eq!(gs_sol.selected_tonnes_by_parcel["GS_HIGH_S"], q("700"));
    assert_eq!(gs_sol.selected_tonnes_by_parcel["GS_LOW_S"], q("300"));
    assert_eq!(gs_sol.blended_assays["SS_pct"], q("1.72"));

    // 2. Gold Quarry Roaster Table 13-8 (5 assays including Hg <= 25 ppm).
    let gq_win = RefractoryCircuitWindow::gold_quarry_roaster_table_13_8(q("1000")).unwrap();
    let gq_parcels = vec![
        RefractoryParcel {
            parcel_id: "GQ_HIGH_HG".to_string(),
            source_class: "gold_quarry_op".to_string(),
            available_dry_tonnes: q("500"),
            margin_per_dry_tonne: q("100"),
            assays: assays(&[
                ("SS_pct", "2.0"),
                ("CO3_pct", "12.0"),
                ("TCM_pct", "0.60"),
                ("As_ppm", "1000"),
                ("Hg_ppm", "40"),
            ]),
        },
        RefractoryParcel {
            parcel_id: "GQ_CLEAN".to_string(),
            source_class: "gold_quarry_op".to_string(),
            available_dry_tonnes: q("600"),
            margin_per_dry_tonne: q("60"),
            assays: assays(&[
                ("SS_pct", "2.0"),
                ("CO3_pct", "12.0"),
                ("TCM_pct", "0.60"),
                ("As_ppm", "800"),
                ("Hg_ppm", "10"),
            ]),
        },
    ];
    let gq_sol = solve_refractory_blend(&gq_win, &gq_parcels).unwrap();
    assert_eq!(gq_sol.total_tonnes, q("1000"));
    // Binding Hg <= 25: 40*x_hi + 10*(1000 - x_hi) <= 25000 => 30*x_hi <= 15000 => x_hi = 500, x_cl = 500.
    assert_eq!(gq_sol.selected_tonnes_by_parcel["GQ_HIGH_HG"], q("500"));
    assert_eq!(gq_sol.selected_tonnes_by_parcel["GQ_CLEAN"], q("500"));
    assert_eq!(gq_sol.blended_assays["Hg_ppm"], q("25"));

    // 3. E173 source-dependent preg-rob cap: GS OP capped at <40%, GQ OP capped at <60%.
    let alk_win =
        RefractoryCircuitWindow::goldstrike_autoclave_alkaline_table_13_9(q("1000")).unwrap();
    let preg_parcels = vec![
        RefractoryParcel {
            parcel_id: "GS_PREGROB_45".to_string(),
            source_class: "goldstrike_op".to_string(),
            available_dry_tonnes: q("500"),
            margin_per_dry_tonne: q("200"),
            assays: assays(&[("CO3_pct", "12.0"), ("preg_rob_pct", "45.0")]),
        },
        RefractoryParcel {
            parcel_id: "GQ_PREGROB_50".to_string(),
            source_class: "gold_quarry_op".to_string(),
            available_dry_tonnes: q("500"),
            margin_per_dry_tonne: q("90"),
            assays: assays(&[("CO3_pct", "12.0"), ("preg_rob_pct", "50.0")]),
        },
    ];
    let preg_sol = solve_refractory_blend(&alk_win, &preg_parcels).unwrap();
    assert_eq!(
        preg_sol.selected_tonnes_by_parcel["GS_PREGROB_45"],
        q("0"),
        "E173 must reject 45% preg-rob from goldstrike_op (>= 40%)"
    );
    assert_eq!(
        preg_sol.selected_tonnes_by_parcel["GQ_PREGROB_50"],
        q("500"),
        "E173 must admit 50% preg-rob from gold_quarry_op (< 60%)"
    );

    // 4. Multi-period Goldstrike autoclave Alkaline vs Acid campaign mode-switching DP verified against
    // brute-force 2^4 = 16 enumeration!
    let mk_offer = |pid: &str, alk_margin: &str, acid_margin: &str| AutoclavePeriodOffer {
        period_id: pid.to_string(),
        alkaline_window: RefractoryCircuitWindow::goldstrike_autoclave_alkaline_table_13_9(q(
            "100",
        ))
        .unwrap(),
        acid_window: RefractoryCircuitWindow::goldstrike_autoclave_acid_table_13_10(q("100"))
            .unwrap(),
        alkaline_parcels: vec![RefractoryParcel {
            parcel_id: format!("{pid}_alk"),
            source_class: "goldstrike_op".to_string(),
            available_dry_tonnes: q("100"),
            margin_per_dry_tonne: q(alk_margin),
            assays: assays(&[("CO3_pct", "11.0"), ("preg_rob_pct", "20.0")]),
        }],
        acid_parcels: vec![RefractoryParcel {
            parcel_id: format!("{pid}_acid"),
            source_class: "goldstrike_op".to_string(),
            available_dry_tonnes: q("100"),
            margin_per_dry_tonne: q(acid_margin),
            assays: assays(&[
                ("SS_pct", "2.0"),
                ("CO3_pct", "4.0"),
                ("preg_rob_pct", "20.0"),
            ]),
        }],
        discount_factor: q("1"),
    };
    let req = AutoclaveCampaignRequest {
        plant_id: "goldstrike_autoclave".to_string(),
        initial_mode: AutoclaveMode::Alkaline,
        mode_switch_cost: q("2500"),
        // Period 0: Alk 10,000 vs Acid 11,000 — myopic greedy would stay Alk (1,000 < 2,500 switch),
        // but exact global DP switches early at Period 0 to capture +1,000 for the SAME single switch
        // needed for Periods 1 & 2 (42,000 vs myopic 41,000), then stays Acid in Period 3!
        periods: vec![
            mk_offer("2026Q1", "100", "110"),
            mk_offer("2026Q2", "80", "120"),
            mk_offer("2026Q3", "80", "120"),
            mk_offer("2026Q4", "105", "95"),
        ],
    };
    let sched = solve_autoclave_campaign_schedule(&req).unwrap();

    // Brute-force enumerate all 16 mode trajectories and assert exact global optimality.
    let mut best_brute = Rat::from_integer(-1_000_000_000);
    let alk_c = [q("10000"), q("8000"), q("8000"), q("10500")];
    let acid_c = [q("11000"), q("12000"), q("12000"), q("9500")];
    for mask in 0u32..16 {
        let mut prev = 0u32; // Alkaline
        let mut val = Rat::from_integer(0);
        for t in 0..4 {
            let bit = (mask >> t) & 1;
            let c = if bit == 0 { alk_c[t] } else { acid_c[t] };
            val = val.checked_add(c).unwrap();
            if bit != prev {
                val = val.checked_sub(q("2500")).unwrap();
            }
            prev = bit;
        }
        if val.checked_cmp(best_brute).unwrap().is_gt() {
            best_brute = val;
        }
    }
    assert_eq!(sched.total_discounted_net_value, best_brute);
    assert_eq!(sched.total_discounted_net_value, q("42000"));
    assert_eq!(sched.total_switches, 1);
    assert_eq!(sched.decisions[0].mode, AutoclaveMode::Acid);
    assert_eq!(sched.decisions[1].mode, AutoclaveMode::Acid);
    assert_eq!(sched.decisions[2].mode, AutoclaveMode::Acid);
    assert_eq!(sched.decisions[3].mode, AutoclaveMode::Acid);

    // Second campaign case: Alkaline wins Period 0 (10,000 vs 9,000), so optimal schedule delays
    // the single switch until Period 1 ([Alkaline, Acid, Acid, Acid], 41,000 vs all-Acid 40,000).
    let delayed = solve_autoclave_campaign_schedule(&AutoclaveCampaignRequest {
        plant_id: "goldstrike_autoclave_delayed".to_string(),
        initial_mode: AutoclaveMode::Alkaline,
        mode_switch_cost: q("2500"),
        periods: vec![
            mk_offer("2026Q1", "100", "90"),
            mk_offer("2026Q2", "80", "120"),
            mk_offer("2026Q3", "80", "120"),
            mk_offer("2026Q4", "105", "95"),
        ],
    })
    .unwrap();
    assert_eq!(delayed.total_discounted_net_value, q("41000"));
    assert_eq!(delayed.total_switches, 1);
    assert_eq!(delayed.decisions[0].mode, AutoclaveMode::Alkaline);
    assert_eq!(delayed.decisions[1].mode, AutoclaveMode::Acid);
    assert_eq!(delayed.decisions[2].mode, AutoclaveMode::Acid);
    assert_eq!(delayed.decisions[3].mode, AutoclaveMode::Acid);
}

#[test]
fn test_bd319_four_corners_affine_recovery_e661_and_curvature_correction_e660() {
    // 1. Four Corners roaster affine (Au, As) recovery (FACT E661, Table 13-16):
    // g = 0.25 opt, As = 1000 ppm => T = 0.01821 + 0.03175 - 0.000489 = 0.049471 opt,
    // g_rec = 0.25 - 0.049471 = 0.200529 opt, R = 0.802116.
    let fc = evaluate_four_corners_roaster(&FourCornersBlockInput {
        block_id: "FC_4200_12".to_string(),
        grade_opt: q("0.25"),
        arsenic_ppm: q("1000"),
        valid_grade_min_opt: q("0.05"),
        valid_grade_max_opt: q("1.00"),
        valid_arsenic_max_ppm: q("1800"),
    })
    .unwrap();
    assert_eq!(fc.tail_grade_opt, q("0.049471"));
    assert_eq!(fc.recovered_grade_opt, q("0.200529"));
    assert_eq!(fc.lp_grade_coeff, q("0.873"));
    assert_eq!(fc.lp_arsenic_ppm_coeff, q("-0.00001821"));

    // Out-of-range As (> 1800 ppm) MUST refuse rather than clamp.
    let oob = evaluate_four_corners_roaster(&FourCornersBlockInput {
        block_id: "FC_BAD_AS".to_string(),
        grade_opt: q("0.25"),
        arsenic_ppm: q("2400"),
        valid_grade_min_opt: q("0.05"),
        valid_grade_max_opt: q("1.00"),
        valid_arsenic_max_ppm: q("1800"),
    })
    .unwrap_err();
    assert_eq!(oob.code, "FMINE-REF-109");

    // 2. Goldstrike roaster Table 13-12 curvature correction (FACT E660):
    // Inflection is at g = 2 / 12.94 ≈ 0.15456 opt (~5.30 g/t).
    let curve = CurvatureCurveSpec::goldstrike_roaster_table_13_12_e660().unwrap();

    // Low grade g = 0.10 opt (~3.43 g/t < 5.30 g/t): CONVEX => plug-in UNDERSTATES expected metal!
    let low = evaluate_curvature_correction(&CurvatureCorrectionRequest {
        block_id: "GS_LOW_G".to_string(),
        grade_mean: q("0.10"),
        grade_sd: q("0.02"),
        curve: curve.clone(),
    })
    .unwrap();
    assert_eq!(low.regime, CurvatureRegime::ConvexUnderstatesPlugIn);
    assert!(low.jensen_correction.value() > 0.0);
    // Cross-check against symmetric 2-point realization average 0.5*(f(g-sd) + f(g+sd)) - f(g).
    let f_eval = |g: f64| g * (0.9203 - 0.3736 * (-12.94 * g).exp());
    let mc_low_shift = 0.5 * (f_eval(0.08) + f_eval(0.12)) - f_eval(0.10);
    assert!(
        (low.jensen_correction.value() - mc_low_shift).abs() < 1e-4,
        "2nd-order Jensen ({}) must match realization shift ({})",
        low.jensen_correction.value(),
        mc_low_shift
    );

    // High grade g = 0.25 opt (~8.57 g/t > 5.30 g/t): CONCAVE => plug-in OVERSTATES expected metal!
    let high = evaluate_curvature_correction(&CurvatureCorrectionRequest {
        block_id: "GS_HIGH_G".to_string(),
        grade_mean: q("0.25"),
        grade_sd: q("0.02"),
        curve,
    })
    .unwrap();
    assert_eq!(high.regime, CurvatureRegime::ConcaveOverstatesPlugIn);
    assert!(high.jensen_correction.value() < 0.0);

    // Hyperbolic R(g) = a - b/g => f(g) = a*g - b is strictly linear => exact ZERO Jensen bias!
    let lin = evaluate_curvature_correction(&CurvatureCorrectionRequest {
        block_id: "HYP_LINEAR".to_string(),
        grade_mean: q("6.0"),
        grade_sd: q("1.0"),
        curve: CurvatureCurveSpec::HyperbolicLinearMetal {
            intercept_frac: q("1.0079"),
            tail_offset: q("1.200447"),
        },
    })
    .unwrap();
    assert_eq!(lin.regime, CurvatureRegime::LinearUnbiased);
    assert_eq!(lin.jensen_correction.value(), 0.0);
}

#[test]
fn test_bd319_pueblo_viejo_quartic_sulfur_cost_e664_mining_tsf_e665_and_dynamic_pox_split_e265() {
    // 1. FACT E664 (PV TR Table 15-4 & Table 15-8): S = 0.0904 -> plant $7.30/t + power $7.45/t = $14.76/t.
    let card = PuebloViejoSulfurCostCard::table_15_4_e664().unwrap();
    let res = card.evaluate(q("0.0904")).unwrap();
    assert!(
        (res.plant_cost_usd_per_t.to_f64() - 7.30).abs() < 0.01,
        "PV Table 15-4 plant cost at S=0.0904 expected ~$7.30/t, got {}",
        res.plant_cost_usd_per_t.to_f64()
    );
    assert!(
        (res.power_cost_usd_per_t.to_f64() - 7.45).abs() < 0.01,
        "PV Table 15-4 power cost at S=0.0904 expected ~$7.45/t, got {}",
        res.power_cost_usd_per_t.to_f64()
    );
    let rounded_cents = (res.total_variable_cost_usd_per_t.to_f64() * 100.0).round() / 100.0;
    assert_eq!(
        rounded_cents, 14.76,
        "PV Table 15-8 total variable cost at S=0.0904 must reproduce $14.76/t"
    );

    // G-UNIT-4 guard: passing 9.04 (percent) instead of 0.0904 (fraction) MUST refuse (FMINE-REF-107).
    let pct_err = card.evaluate(q("9.04")).unwrap_err();
    assert_eq!(pct_err.code, "FMINE-REF-107");

    // 2. FACT E665 (Tables 15-2 & 15-5): incremental ore mining -$0.48/t, incremental TSF +$3.71/t.
    let costs = PuebloViejoMiningAndTsfCosts::table_15_2_and_15_5_e665().unwrap();
    assert_eq!(costs.incremental_ore_mining_usd_per_t, q("-0.48"));
    assert_eq!(costs.incremental_ore_tsf_usd_per_t, q("3.71"));

    // 3. FACT E265: Dynamic Direct POX vs Flotation + POX split under autoclave sulphur cap!
    // Low-S parcel prefers Direct POX ($72 vs $64); high-S parcel benefits from Float+POX (mass_pull 0.45,
    // eta_S 0.80) to conserve autoclave solids & sulphur capacity!
    let split = solve_pueblo_viejo_pox_split(&PoxSplitScenario {
        scenario_id: "pv_pox_dynamic_split_e265".to_string(),
        autoclave_sulfur_cap_t: q("80"),
        autoclave_solids_cap_t: q("1000"),
        flotation_feed_cap_t: Some(q("1200")),
        parcels: vec![
            PoxSplitParcel {
                parcel_id: "PV_LOW_S_HG".to_string(),
                available_dry_tonnes: q("600"),
                sulfur_fraction: q("0.05"),
                float_sulfur_recovery_eta_s: q("0.85"),
                float_mass_pull: q("0.45"),
                direct_pox_margin_usd_per_t: q("72"),
                float_pox_margin_usd_per_t: q("64"),
            },
            PoxSplitParcel {
                parcel_id: "PV_HIGH_S_BSD".to_string(),
                available_dry_tonnes: q("800"),
                sulfur_fraction: q("0.0904"),
                float_sulfur_recovery_eta_s: q("0.80"),
                float_mass_pull: q("0.45"),
                direct_pox_margin_usd_per_t: q("50"),
                float_pox_margin_usd_per_t: q("58"),
            },
        ],
    })
    .unwrap();

    assert!(split.total_direct_pox_tonnes.signum() > 0);
    assert!(split.total_float_pox_tonnes.signum() > 0);
    assert!(
        split
            .autoclave_sulfur_used_t
            .checked_cmp(q("80"))
            .unwrap()
            .is_le()
    );
    assert!(
        split.dynamic_split_uplift_usd.signum() > 0,
        "dynamic Direct+Float POX routing must strictly outperform all-Float conservative baseline"
    );
}

#[test]
fn test_bd319_inter_complex_haulage_and_ownership_shadow_toll_e658_e663() {
    let parcels = vec![
        ComplexSupplyParcel {
            parcel_id: "CORTEZ_REF_ORE".to_string(),
            complex_id: "cortez".to_string(),
            ownership_fraction: q("0.615"), // NGM JV
            available_dry_tonnes: q("500"),
        },
        ComplexSupplyParcel {
            parcel_id: "FOURMILE_HG".to_string(),
            complex_id: "fourmile".to_string(),
            ownership_fraction: q("1.0"), // 100% Barrick pre-vend-in (E658)
            available_dry_tonnes: q("400"),
        },
    ];
    let plants = vec![ComplexPlantDest {
        plant_id: "CARLIN_GOLDSTRIKE_ROASTER".to_string(),
        complex_id: "carlin".to_string(),
        ownership_fraction: q("0.615"), // NGM JV
        dry_tonnes_cap: q("700"),
    }];

    // Omitting shadow toll across Fourmile (100%) -> Carlin (61.5%) MUST refuse (FMINE-REF-202).
    let missing_toll = solve_inter_complex_routing(&InterComplexRoutingRequest {
        network_id: "nevada_missing_toll".to_string(),
        parcels: parcels.clone(),
        plants: plants.clone(),
        arcs: vec![
            InterComplexArc {
                arc_id: "cortez_to_carlin_115km".to_string(),
                parcel_id: "CORTEZ_REF_ORE".to_string(),
                plant_id: "CARLIN_GOLDSTRIKE_ROASTER".to_string(),
                distance_km: q("115"),
                pre_haul_margin_usd_per_t: q("120"),
                haul_cost_usd_per_t: q("18"),
                shadow_toll_usd_per_t: None, // Same ownership (0.615 == 0.615): OK
            },
            InterComplexArc {
                arc_id: "fourmile_to_carlin_unpriced_toll".to_string(),
                parcel_id: "FOURMILE_HG".to_string(),
                plant_id: "CARLIN_GOLDSTRIKE_ROASTER".to_string(),
                distance_km: q("115"),
                pre_haul_margin_usd_per_t: q("220"),
                haul_cost_usd_per_t: q("18"),
                shadow_toll_usd_per_t: None, // Ownership mismatch (1.0 != 0.615): REFUSE!
            },
        ],
    })
    .unwrap_err();
    assert_eq!(missing_toll.code, "FMINE-REF-202");

    // With explicit shadow toll ($22/t), Fourmile net margin is $180/t > Cortez $102/t => 400 t Fourmile + 300 t Cortez.
    let res = solve_inter_complex_routing(&InterComplexRoutingRequest {
        network_id: "nevada_ngm_e658_e663".to_string(),
        parcels,
        plants,
        arcs: vec![
            InterComplexArc {
                arc_id: "cortez_to_carlin_115km".to_string(),
                parcel_id: "CORTEZ_REF_ORE".to_string(),
                plant_id: "CARLIN_GOLDSTRIKE_ROASTER".to_string(),
                distance_km: q("115"),
                pre_haul_margin_usd_per_t: q("120"),
                haul_cost_usd_per_t: q("18"),
                shadow_toll_usd_per_t: None,
            },
            InterComplexArc {
                arc_id: "fourmile_to_carlin_tolled".to_string(),
                parcel_id: "FOURMILE_HG".to_string(),
                plant_id: "CARLIN_GOLDSTRIKE_ROASTER".to_string(),
                distance_km: q("115"),
                pre_haul_margin_usd_per_t: q("220"),
                haul_cost_usd_per_t: q("18"),
                shadow_toll_usd_per_t: Some(q("22")),
            },
        ],
    })
    .unwrap();

    assert_eq!(res.total_tonnes_routed, q("700"));
    assert_eq!(res.arc_flows[0].dry_tonnes, q("300"));
    assert!(!res.arc_flows[0].crosses_ownership_boundary);
    assert_eq!(res.arc_flows[1].dry_tonnes, q("400"));
    assert!(res.arc_flows[1].crosses_ownership_boundary);
    assert_eq!(res.total_shadow_toll_usd, q("8800"));
    assert_eq!(res.total_haul_cost_usd, q("12600"));
    // Net = 300 * 102 + 400 * 180 = 30600 + 72000 = 102600.
    assert_eq!(res.total_net_contribution_usd, q("102600"));
}
