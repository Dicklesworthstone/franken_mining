#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-K2 verification of Highwall `fmine-geotech` (`BD-248`, `BD-305`, `BD-318`,
//! `GATE-HIGH-01`, `GATE-HIGH-02`, `PO-HIGH-1`, `G-HIGH-1`..`G-HIGH-5`, `INV-002`).

use fmine_claim::AdditivityClass;
use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_geotech::cards::{
    ExcavationDomain, ModelCurrencyInput, ModelCurrencyStatus, QCardInput, StrengthCardInput,
    UcsFromIs50Input, WaterBasis, evaluate_model_currency, evaluate_q_card, evaluate_ucs_from_is50,
    lint_water_basis_for_lem,
};
use fmine_geotech::lem::{
    LemMethod, LemSectionInput, PiezometerUncertainty, PorePressureProvenance, SliceSpec,
    VwpDeltaInput, propagate_vwp_deltas, rank_drain_and_piezometer_voi, solve_lem_section,
    solve_planar_closed_form,
};
use fmine_geotech::policy::{
    AcceptanceVerdict, DacBasis, HighwallAcceptancePolicy, SectorStabilityInput,
    evaluate_acceptance_policy,
};
use fmine_geotech::tarp::{
    AntecedentRainfallObservation, CalibrationTrackRecord, CoupledHazardInput, CoupledHazardState,
    CreepDecelerationClaim, RadarVelocityPoint, StreamReadingState, TarpEvaluationInput, TarpLevel,
    TarpState, TarpStreamObservation, evaluate_coupled_vwp_radar_hazard, evaluate_tarp,
};
use fmine_units::Qty;

#[test]
fn test_bd305_cards_water_double_count_q_floor_ucs_and_model_currency() {
    // 1. Water double-count lint fires on AsLogged or non-unit Jw with explicit pore pressure.
    let wet = StrengthCardInput {
        card_id: "RMR-SAPROLITE-01".to_string(),
        water_basis: WaterBasis::AsLogged,
        q_jw: Some(Qty::new(0.66)),
        lem_has_explicit_pore_pressure: true,
    };
    let err = lint_water_basis_for_lem(&wet).expect_err("AsLogged with explicit u must fail");
    assert_eq!(err.code, RefusalCode::BasisMismatch105.as_str());
    assert!(err.what.contains("water double-counted"));

    let bad_jw = StrengthCardInput {
        card_id: "Q-BASALT-01".to_string(),
        water_basis: WaterBasis::DryNormalised,
        q_jw: Some(Qty::new(0.66)),
        lem_has_explicit_pore_pressure: true,
    };
    assert_eq!(
        lint_water_basis_for_lem(&bad_jw).unwrap_err().code,
        RefusalCode::BasisMismatch105.as_str()
    );

    let dry = StrengthCardInput {
        card_id: "RMR-DRY-01".to_string(),
        water_basis: WaterBasis::DryNormalised,
        q_jw: Some(Qty::new(1.0)),
        lem_has_explicit_pore_pressure: true,
    };
    lint_water_basis_for_lem(&dry).expect("DryNormalised with Jw=1 passes");

    // 2. Q card: RQD < 10 floored at 10 (E397); open-pit use without calibration refuses (G-HIGH-3).
    let q_tunnel = QCardInput {
        domain_id: "UG-FAULT-ZONE".to_string(),
        excavation_domain: ExcavationDomain::TunnelSupport,
        site_calibration_ref: None,
        rqd_percent: Qty::new(3.0),
        jn: Qty::new(9.0),
        jr: Qty::new(1.5),
        ja: Qty::new(2.0),
        jw: Qty::new(1.0),
        srf: Qty::new(2.5),
    };
    let q_rpt = evaluate_q_card(&q_tunnel).expect("tunnel Q succeeds");
    assert!(q_rpt.rqd_floor_applied);
    assert!((q_rpt.rqd_effective_percent.value() - 10.0).abs() < 1e-12);
    assert!((q_rpt.q_value.value() - (10.0 / 9.0) * (1.5 / 2.0) * (1.0 / 2.5)).abs() < 1e-12);
    assert_eq!(q_rpt.additivity, AdditivityClass::NonAdditive);
    assert!(!q_rpt.sole_design_input_allowed);
    assert!(!q_rpt.geotechnical_signoff);

    let mut q_open_pit = q_tunnel;
    q_open_pit.excavation_domain = ExcavationDomain::OpenPitSlope;
    assert_eq!(
        evaluate_q_card(&q_open_pit).unwrap_err().code,
        RefusalCode::OutsideAoa203.as_str()
    );
    q_open_pit.site_calibration_ref = Some("SITE-CAL-2026-01".to_string());
    let q_pit_cal = evaluate_q_card(&q_open_pit).expect("site-calibrated open-pit Q passes");
    assert_eq!(q_pit_cal.evidence_class, EvidenceClass::ModelledCalibrated);

    // 3. UCS(Is50) card: textbook prior k=20 ±20% is Assumed (E396); out-of-box refuses (G-HIGH-3).
    let ucs_prior = UcsFromIs50Input {
        domain_id: "DOM-GRANODIORITE".to_string(),
        is50_mpa: Qty::new(4.0),
        k_factor: Qty::new(20.0),
        rel_error_fraction: Qty::new(0.20),
        min_is50_mpa: Qty::new(0.5),
        max_is50_mpa: Qty::new(10.0),
        domain_calibration_ref: None,
    };
    let ucs_rpt = evaluate_ucs_from_is50(&ucs_prior).expect("in-box prior");
    assert!((ucs_rpt.ucs_point_mpa.value() - 80.0).abs() < 1e-12);
    assert!((ucs_rpt.ucs_lo_mpa.value() - 64.0).abs() < 1e-12);
    assert!((ucs_rpt.ucs_hi_mpa.value() - 96.0).abs() < 1e-12);
    assert_eq!(ucs_rpt.evidence_class, EvidenceClass::Assumed);

    let mut ucs_oob = ucs_prior;
    ucs_oob.is50_mpa = Qty::new(15.0);
    assert_eq!(
        evaluate_ucs_from_is50(&ucs_oob).unwrap_err().code,
        RefusalCode::OutsideAoa203.as_str()
    );

    // 4. Carlin GQ7CN (E195) stale/unreviewed design check.
    let gq7cn = ModelCurrencyInput {
        sector_id: "CARLIN-GQ7CN-SYNTH".to_string(),
        geology_model_year: 2008,
        stability_analysis_year: 2018,
        current_year: 2024,
        max_model_age_years: 3,
        independently_reviewed: false,
    };
    let cur = evaluate_model_currency(&gq7cn).expect("model currency");
    assert_eq!(cur.status, ModelCurrencyStatus::StaleOrUnreviewed);
    assert_eq!(cur.findings.len(), 3);
    assert!(!cur.geotechnical_signoff);
}

#[test]
fn test_bd305_highwall_acceptance_policy_dac_basis_and_g_high_2() {
    // Kibali CTSF3 static > 1.5, pseudo-static > 1.1 (E215): FoS-only policy keeps PoF advisory.
    let kibali_ctsf3 = HighwallAcceptancePolicy {
        site_id: "KIBALI-SYNTH".to_string(),
        sector_class: "CTSF3".to_string(),
        dac_basis: DacBasis::FoS,
        min_fos_static: Some(Qty::new(1.5)),
        min_fos_pseudostatic: Some(Qty::new(1.1)),
        pof_threshold: None,
        citation: "E215".to_string(),
    };
    let ev = SectorStabilityInput {
        sector_id: "SEC-NORTH".to_string(),
        fos_static: Qty::new(1.62),
        fos_pseudostatic: Some(Qty::new(1.18)),
        candidate_pof: Some(Qty::new(0.03)),
        inputs_calibrated: true,
        uu_flip_margin_note: "FoS reaches 1.0 if r_u > 0.38".to_string(),
    };
    let rpt = evaluate_acceptance_policy(&kibali_ctsf3, &ev).expect("FoS policy");
    assert_eq!(rpt.verdict, AcceptanceVerdict::MeetsRegisteredPolicy);
    assert!(rpt.pof_is_advisory_evidence_only);
    assert_eq!(rpt.stated_pof.map(Qty::value), Some(0.03));
    assert!(!rpt.geotechnical_signoff);
    assert!(!rpt.regulatory_compliance_claim);

    // G-HIGH-2: uncalibrated PoF is suppressed on FoS+PoF policy -> IndeterminateUncalibratedPof.
    let joint_policy = HighwallAcceptancePolicy {
        site_id: "SYNTH-PIT".to_string(),
        sector_class: "OVERALL-HIGH".to_string(),
        dac_basis: DacBasis::FoSAndPoF,
        min_fos_static: Some(Qty::new(1.3)),
        min_fos_pseudostatic: None,
        pof_threshold: Some(Qty::new(0.05)),
        citation: "ReadStacey2009".to_string(),
    };
    let uncal = SectorStabilityInput {
        sector_id: "SEC-EAST".to_string(),
        fos_static: Qty::new(1.45),
        fos_pseudostatic: None,
        candidate_pof: Some(Qty::new(0.02)),
        inputs_calibrated: false,
        uu_flip_margin_note: "reaches FoS 1.0 if pore pressure rises +45 kPa".to_string(),
    };
    let uncal_rpt = evaluate_acceptance_policy(&joint_policy, &uncal).expect("G-HIGH-2");
    assert_eq!(uncal_rpt.stated_pof, None);
    assert_eq!(
        uncal_rpt.verdict,
        AcceptanceVerdict::IndeterminateUncalibratedPof
    );
}

#[test]
fn test_gate_high_01_planar_slide_metamorphic_and_bd318_bishop_jacobian_vs_fd() {
    // 1. GATE-HIGH-01 metamorphic test: single planar slip surface (alpha = 32 deg, c' = 18 kPa,
    //    phi' = 29 deg) split into 5 unequal slices with varying pore pressures -> Bishop, Janbu,
    //    and Fellenius ALL reproduce exact closed-form planar FoS to < 1e-11 (E393).
    let planar_slices = vec![
        SliceSpec {
            width_m: Qty::new(4.0),
            weight_kn_per_m: Qty::new(420.0),
            base_angle_deg: Qty::new(32.0),
            cohesion_kpa: Qty::new(18.0),
            phi_prime_deg: Qty::new(29.0),
            piezometer_weights: vec![Qty::new(1.0), Qty::new(0.0)],
        },
        SliceSpec {
            width_m: Qty::new(5.5),
            weight_kn_per_m: Qty::new(780.0),
            base_angle_deg: Qty::new(32.0),
            cohesion_kpa: Qty::new(18.0),
            phi_prime_deg: Qty::new(29.0),
            piezometer_weights: vec![Qty::new(0.6), Qty::new(0.4)],
        },
        SliceSpec {
            width_m: Qty::new(6.0),
            weight_kn_per_m: Qty::new(950.0),
            base_angle_deg: Qty::new(32.0),
            cohesion_kpa: Qty::new(18.0),
            phi_prime_deg: Qty::new(29.0),
            piezometer_weights: vec![Qty::new(0.3), Qty::new(0.7)],
        },
        SliceSpec {
            width_m: Qty::new(4.5),
            weight_kn_per_m: Qty::new(610.0),
            base_angle_deg: Qty::new(32.0),
            cohesion_kpa: Qty::new(18.0),
            phi_prime_deg: Qty::new(29.0),
            piezometer_weights: vec![Qty::new(0.1), Qty::new(0.9)],
        },
        SliceSpec {
            width_m: Qty::new(3.0),
            weight_kn_per_m: Qty::new(260.0),
            base_angle_deg: Qty::new(32.0),
            cohesion_kpa: Qty::new(18.0),
            phi_prime_deg: Qty::new(29.0),
            piezometer_weights: vec![Qty::new(0.0), Qty::new(1.0)],
        },
    ];
    let mk_planar = |method: LemMethod| LemSectionInput {
        sector_id: "PLANAR-METAMORPHIC-E393".to_string(),
        method,
        pore_pressure_provenance: PorePressureProvenance::PiezometerEvidence {
            stream_ids: vec!["VWP-1".to_string(), "VWP-2".to_string()],
        },
        strength_card: Some(StrengthCardInput {
            card_id: "CARD-DRY".to_string(),
            water_basis: WaterBasis::DryNormalised,
            q_jw: Some(Qty::new(1.0)),
            lem_has_explicit_pore_pressure: true,
        }),
        piezometer_ids: vec!["VWP-1".to_string(), "VWP-2".to_string()],
        piezometer_u_kpa: vec![Qty::new(35.0), Qty::new(52.0)],
        slices: planar_slices.clone(),
    };
    let exact = solve_planar_closed_form(&mk_planar(LemMethod::BishopSimplified))
        .expect("exact")
        .value();
    for method in [
        LemMethod::BishopSimplified,
        LemMethod::JanbuSimplified,
        LemMethod::FelleniusOrdinary,
    ] {
        let solved = solve_lem_section(&mk_planar(method)).expect("planar solve");
        assert!(
            (solved.fos.value() - exact).abs() < 1e-11,
            "{method:?} FoS {:.12} != exact planar {:.12}",
            solved.fos.value(),
            exact
        );
    }

    // G-HIGH-1: missing pore-pressure provenance refuses with FMINE-REF-202.
    let mut missing_prov = mk_planar(LemMethod::BishopSimplified);
    missing_prov.pore_pressure_provenance = PorePressureProvenance::Missing;
    assert_eq!(
        solve_lem_section(&missing_prov).unwrap_err().code,
        RefusalCode::NotObservable202.as_str()
    );

    // 2. BD-318: Curved circular slip surface (varying base angles -6 deg .. +48 deg) with 3 VWPs.
    //    Verify analytical implicit Bishop J_u matches central finite differences to < 1e-7 relative
    //    (10x tighter than BD-318's 1e-6 criterion!) and differs materially from naive explicit form.
    let curved = LemSectionInput {
        sector_id: "HIGHWALL-CURVED-BD318".to_string(),
        method: LemMethod::BishopSimplified,
        pore_pressure_provenance: PorePressureProvenance::PiezometerEvidence {
            stream_ids: vec![
                "VWP-TOE".to_string(),
                "VWP-MID".to_string(),
                "VWP-CREST".to_string(),
            ],
        },
        strength_card: None,
        piezometer_ids: vec![
            "VWP-TOE".to_string(),
            "VWP-MID".to_string(),
            "VWP-CREST".to_string(),
        ],
        piezometer_u_kpa: vec![Qty::new(40.0), Qty::new(85.0), Qty::new(60.0)],
        slices: vec![
            SliceSpec {
                width_m: Qty::new(8.0),
                weight_kn_per_m: Qty::new(1_100.0),
                base_angle_deg: Qty::new(-6.0),
                cohesion_kpa: Qty::new(25.0),
                phi_prime_deg: Qty::new(31.0),
                piezometer_weights: vec![Qty::new(0.9), Qty::new(0.1), Qty::new(0.0)],
            },
            SliceSpec {
                width_m: Qty::new(9.0),
                weight_kn_per_m: Qty::new(2_350.0),
                base_angle_deg: Qty::new(8.0),
                cohesion_kpa: Qty::new(25.0),
                phi_prime_deg: Qty::new(31.0),
                piezometer_weights: vec![Qty::new(0.5), Qty::new(0.5), Qty::new(0.0)],
            },
            SliceSpec {
                width_m: Qty::new(10.0),
                weight_kn_per_m: Qty::new(3_400.0),
                base_angle_deg: Qty::new(21.0),
                cohesion_kpa: Qty::new(22.0),
                phi_prime_deg: Qty::new(30.0),
                piezometer_weights: vec![Qty::new(0.1), Qty::new(0.7), Qty::new(0.2)],
            },
            SliceSpec {
                width_m: Qty::new(10.0),
                weight_kn_per_m: Qty::new(3_150.0),
                base_angle_deg: Qty::new(34.0),
                cohesion_kpa: Qty::new(22.0),
                phi_prime_deg: Qty::new(30.0),
                piezometer_weights: vec![Qty::new(0.0), Qty::new(0.4), Qty::new(0.6)],
            },
            SliceSpec {
                width_m: Qty::new(8.0),
                weight_kn_per_m: Qty::new(1_850.0),
                base_angle_deg: Qty::new(48.0),
                cohesion_kpa: Qty::new(20.0),
                phi_prime_deg: Qty::new(28.0),
                piezometer_weights: vec![Qty::new(0.0), Qty::new(0.1), Qty::new(0.9)],
            },
        ],
    };
    let base = solve_lem_section(&curved).expect("curved Bishop");
    assert!(base.fos.value() > 1.0 && base.fos.value() < 2.5);
    assert!(!base.geotechnical_signoff);

    let h = 1e-4_f64;
    for k in 0..3 {
        let mut plus = curved.clone();
        plus.piezometer_u_kpa[k] = Qty::new(plus.piezometer_u_kpa[k].value() + h);
        let mut minus = curved.clone();
        minus.piezometer_u_kpa[k] = Qty::new(minus.piezometer_u_kpa[k].value() - h);
        let f_plus = solve_lem_section(&plus).expect("plus").fos.value();
        let f_minus = solve_lem_section(&minus).expect("minus").fos.value();
        let fd = (f_plus - f_minus) / (2.0 * h);
        let analytic = base.jacobian_dfos_du[k].value();
        let rel_err = (analytic - fd).abs() / fd.abs();
        assert!(
            rel_err < 1e-7,
            "J_u[{k}] relative error {rel_err:.3e} >= 1e-7 (analytic={analytic:.9e}, fd={fd:.9e})"
        );
        // Implicit m_alpha(F) denominator term increases |J_u| materially over naive explicit form.
        assert!(
            analytic.abs() > base.naive_explicit_dfos_du[k].value().abs() * 1.08,
            "implicit Jacobian must exceed naive explicit form by >8% (plan §14.5)"
        );
    }

    // Real-time VWP delta propagation & drain VOI ranking (BD-318 / GB-39).
    let small_prop = propagate_vwp_deltas(&VwpDeltaInput {
        baseline: base.clone(),
        delta_u_kpa: vec![Qty::new(1.0), Qty::new(2.0), Qty::new(1.0)],
    })
    .expect("small delta");
    assert!(!small_prop.requires_full_resolve);

    let big_prop = propagate_vwp_deltas(&VwpDeltaInput {
        baseline: base.clone(),
        delta_u_kpa: vec![Qty::new(15.0), Qty::new(25.0), Qty::new(15.0)],
    })
    .expect("big delta");
    assert!(big_prop.requires_full_resolve);
    assert!(big_prop.linearized_delta_fos.value() < -0.02);

    let ranked = rank_drain_and_piezometer_voi(&PiezometerUncertainty {
        baseline: base,
        sigma_u_kpa: vec![Qty::new(10.0), Qty::new(25.0), Qty::new(12.0)],
    })
    .expect("VOI rank");
    assert_eq!(ranked[0].piezometer_id, "VWP-MID");
    assert!(
        ranked[0].fos_uncertainty_contribution.value()
            > ranked[1].fos_uncertainty_contribution.value()
    );
}

#[test]
fn test_bd248_gate_high_02_tarp_automaton_and_bd318_coupled_vwp_radar_hazard() {
    let mk_stream = |id: &str, reading: StreamReadingState| TarpStreamObservation {
        stream_id: id.to_string(),
        max_staleness_seconds: 3_600,
        level1_threshold: Qty::new(10.0),
        level2_threshold: Qty::new(25.0),
        level3_threshold: Qty::new(50.0),
        trigger_below_threshold: false,
        reading,
    };

    // 1. Exhaustive GATE-HIGH-02 / PO-HIGH-1 scenarios: Indeterminate NEVER maps to NotTriggered.
    let scenarios = [
        (
            "fresh-normal",
            vec![mk_stream(
                "VWP-1",
                StreamReadingState::Observed {
                    value: Qty::new(4.0),
                    age_seconds: 600,
                },
            )],
            TarpState::NotTriggered,
            TarpLevel::Normal,
            false,
        ),
        (
            "level2-triggered",
            vec![mk_stream(
                "VWP-1",
                StreamReadingState::Observed {
                    value: Qty::new(30.0),
                    age_seconds: 120,
                },
            )],
            TarpState::Triggered,
            TarpLevel::Level2,
            true,
        ),
        (
            "stale-past-bound",
            vec![mk_stream(
                "VWP-1",
                StreamReadingState::Observed {
                    value: Qty::new(2.0),
                    age_seconds: 7_200,
                },
            )],
            TarpState::Indeterminate,
            TarpLevel::Level1,
            true,
        ),
        (
            "missing-offline",
            vec![mk_stream(
                "VWP-1",
                StreamReadingState::MissingOrOffline {
                    reason: "telemetry outage".to_string(),
                },
            )],
            TarpState::Indeterminate,
            TarpLevel::Level1,
            true,
        ),
        (
            "conflicted-sensors",
            vec![mk_stream(
                "VWP-1",
                StreamReadingState::Conflicted {
                    values: vec![Qty::new(5.0), Qty::new(42.0)],
                    detail: "redundant gauges diverge".to_string(),
                },
            )],
            TarpState::Indeterminate,
            TarpLevel::Level1,
            true,
        ),
    ];

    for (label, streams, exp_state, exp_level, exp_escalate) in scenarios {
        let rpt = evaluate_tarp(&TarpEvaluationInput {
            domain_id: format!("DOMAIN-{label}"),
            streams,
            antecedent_rainfall: None,
            creep_claim: None,
        })
        .expect("TARP evaluate");
        assert_eq!(rpt.state, exp_state, "{label}");
        assert_eq!(rpt.level, exp_level, "{label}");
        assert_eq!(rpt.escalates_notification, exp_escalate, "{label}");
        assert_eq!(rpt.obligation.is_some(), exp_escalate, "{label}");
        assert!(!rpt.execution_authorized);
        assert!(!rpt.geotechnical_signoff);
        if exp_state == TarpState::Indeterminate {
            assert_eq!(
                rpt.obligation.as_ref().and_then(|o| o.refusal_code),
                Some(RefusalCode::StaleTsfInstrumentation404.as_str())
            );
        }
    }

    // Antecedent 60-day rainfall trigger (BD-305, E394) & Vaiont creep guard (E395).
    let rain_rpt = evaluate_tarp(&TarpEvaluationInput {
        domain_id: "DOMAIN-RAIN".to_string(),
        streams: vec![mk_stream(
            "VWP-1",
            StreamReadingState::Observed {
                value: Qty::new(3.0),
                age_seconds: 300,
            },
        )],
        antecedent_rainfall: Some(AntecedentRainfallObservation {
            window_days: 60,
            cumulative_mm: Some(Qty::new(265.0)),
            age_seconds: 300,
            max_staleness_seconds: 3_600,
            level1_mm: Qty::new(150.0),
            level2_mm: Qty::new(240.0),
            level3_mm: Qty::new(350.0),
        }),
        creep_claim: None,
    })
    .expect("antecedent rainfall");
    assert_eq!(rain_rpt.state, TarpState::Triggered);
    assert_eq!(rain_rpt.level, TarpLevel::Level2);

    let vaiont_err = evaluate_tarp(&TarpEvaluationInput {
        domain_id: "DOMAIN-VAIONT".to_string(),
        streams: vec![mk_stream(
            "PRISM-1",
            StreamReadingState::Observed {
                value: Qty::new(3.0),
                age_seconds: 300,
            },
        )],
        antecedent_rainfall: None,
        creep_claim: Some(CreepDecelerationClaim {
            assumed_deceleration: true,
            registered_forecast_id: None,
        }),
    })
    .expect_err("unregistered creep-will-stabilise must refuse");
    assert_eq!(
        vaiont_err.code,
        RefusalCode::CalibrationRequired205.as_str()
    );

    // 2. BD-318 Joint VWP + Radar Inverse-Velocity Hazard Automaton & G-HIGH-4 calibration guard.
    //    Exact synthetic 1/v(t) = 1.0 - 0.1 * t -> reaches 0 at t = 10.0 h (2.0 h past t = 8.0 h).
    let radar = vec![
        RadarVelocityPoint {
            time_hours: Qty::new(0.0),
            velocity_mm_per_hr: Qty::new(1.0 / 1.0),
        },
        RadarVelocityPoint {
            time_hours: Qty::new(4.0),
            velocity_mm_per_hr: Qty::new(1.0 / 0.6),
        },
        RadarVelocityPoint {
            time_hours: Qty::new(8.0),
            velocity_mm_per_hr: Qty::new(1.0 / 0.2),
        },
    ];
    let uncal_hazard = CoupledHazardInput {
        sector_id: "SEC-WEST-WALL".to_string(),
        vwp_delta_u_kpa: Some(Qty::new(28.0)),
        vwp_age_seconds: 600,
        vwp_max_staleness_seconds: 3_600,
        vwp_tarp_step_kpa: Qty::new(20.0),
        drain_flow_drop_fraction: Some(Qty::new(0.10)),
        drain_drop_threshold: Some(Qty::new(0.30)),
        radar_points: radar,
        radar_age_seconds: 300,
        radar_max_staleness_seconds: 3_600,
        emit_inverse_velocity_tof: true,
        calibration_record: None,
    };
    assert_eq!(
        evaluate_coupled_vwp_radar_hazard(&uncal_hazard)
            .unwrap_err()
            .code,
        RefusalCode::CalibrationRequired205.as_str()
    );

    let mut cal_hazard = uncal_hazard;
    cal_hazard.calibration_record = Some(CalibrationTrackRecord {
        ledger_cohort_id: "HIGHWALL-INV-VEL-COHORT-2026".to_string(),
        scored_events: 14,
        empirical_coverage_80: Qty::new(0.785),
    });
    let hz = evaluate_coupled_vwp_radar_hazard(&cal_hazard).expect("coupled precursor");
    assert_eq!(hz.state, CoupledHazardState::HydroMechanicalPrecursorAlert);
    assert!(hz.escalates_notification);
    assert!(hz.vwp_or_drain_triggered);
    assert!(hz.radar_accelerating);
    assert!((hz.projected_tof_horizon_hours.unwrap().value() - 2.0).abs() < 1e-9);
    assert!(!hz.execution_authorized);
    assert!(!hz.geotechnical_signoff);

    // Stale VWP forces IndeterminateStaleOrMissing with escalation + FMINE-REF-404.
    let mut stale_hz = cal_hazard;
    stale_hz.vwp_age_seconds = 10_000;
    let stale_out = evaluate_coupled_vwp_radar_hazard(&stale_hz).expect("stale coupled");
    assert_eq!(
        stale_out.state,
        CoupledHazardState::IndeterminateStaleOrMissing
    );
    assert!(stale_out.escalates_notification);
    assert_eq!(
        stale_out.refusal_code,
        Some(RefusalCode::StaleTsfInstrumentation404.as_str())
    );
}
