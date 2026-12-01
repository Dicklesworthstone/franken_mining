#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-K3 verification of Headframe `fmine-ops` (`BD-307`, `BD-320`, plan §16.3–16.8;
//! `G-HEAD-5` `FMINE-REF-401`, `G-HEAD-7` `FMINE-REF-504`, `E231–E238`, `E668–E669`, `INV-002`).

use fmine_evidence::RefusalCode;
use fmine_ops::ahs::{
    AhsSafetyBubbleInput, AhsTokenHaulConfig, evaluate_ahs_analytic, evaluate_safety_bubble,
    run_ahs_token_des,
};
use fmine_ops::backfill::{
    BackfillQaState, DilutionLookupRequest, DilutionMatrixEntry, ExposedWallType,
    FillAgeStrengthPoint, FillStrengthCurve, GroundReactivityClass, ReactiveGroundInput,
    SecondaryStopeBlastInput, SequenceStage, StopeType, evaluate_reactive_ground_charge_clearance,
    evaluate_secondary_stope_blast_clearance, lookup_planned_dilution,
};
use fmine_ops::energy::{
    EnergyEnvelopeInput, PowerSupplyTier, PowerTierKind, evaluate_energy_envelope,
};
use fmine_ops::hoist::{
    ShaftHoistCapacityInput, VentilationRequirementInput, evaluate_shaft_hoist_capacity,
    evaluate_ventilation_evidence,
};

#[test]
fn test_bd307_bd320_loulo_paste_degradation_g_head_7_fmine_ref_504_and_dilution_matrix() {
    // Loulo 3.5% binder non-monotone paste curve (E233): 2.65 MPa @ 56 d -> 1.10 MPa @ 112 d!
    let loulo_curve = FillStrengthCurve {
        mix_id: "LOULO-PASTE-3.5PCT-E233".to_string(),
        binder_percent: 3.5,
        checkpoints: vec![
            FillAgeStrengthPoint {
                age_days: 7.0,
                ucs_mpa: 0.45,
            },
            FillAgeStrengthPoint {
                age_days: 28.0,
                ucs_mpa: 1.60,
            },
            FillAgeStrengthPoint {
                age_days: 56.0,
                ucs_mpa: 2.65,
            },
            FillAgeStrengthPoint {
                age_days: 112.0,
                ucs_mpa: 1.10,
            },
        ],
    };

    // 1. At 56 d (2.65 MPa >= 1.50 MPa design) with validated QA -> cleared (still flags late degradation!).
    let ok_56d = evaluate_secondary_stope_blast_clearance(&SecondaryStopeBlastInput {
        stope_id: "SEC-ST-402".to_string(),
        adjacent_primary_stope_id: "PRI-ST-401".to_string(),
        fill_curve: loulo_curve.clone(),
        qa_state: BackfillQaState::Validated,
        blast_age_days: 56.0,
        exposed_wall_height_m: 30.0,
        exposed_span_m: 15.0,
        exposed_face_count: 1,
        ucs_design_mpa: 1.50,
    })
    .expect("56d passes");
    assert!((ok_56d.evaluated_strength_mpa - 2.65).abs() < 1e-12);
    assert!(ok_56d.late_age_degradation_detected);
    assert!(!ok_56d.execution_authorized);
    assert!(!ok_56d.geotechnical_signoff);

    // 2. Early-age uncured at 14 d (< 1.50 MPa) -> G-HEAD-7 FMINE-REF-504!
    let err_early = evaluate_secondary_stope_blast_clearance(&SecondaryStopeBlastInput {
        stope_id: "SEC-ST-402".to_string(),
        adjacent_primary_stope_id: "PRI-ST-401".to_string(),
        fill_curve: loulo_curve.clone(),
        qa_state: BackfillQaState::Validated,
        blast_age_days: 14.0,
        exposed_wall_height_m: 30.0,
        exposed_span_m: 15.0,
        exposed_face_count: 1,
        ucs_design_mpa: 1.50,
    })
    .expect_err("early uncured must refuse FMINE-REF-504");
    assert_eq!(err_early.code, RefusalCode::UncuredBackfill504.as_str());

    // 3. Late-age sulphate degradation at 112 d (1.10 MPa < 1.50 MPa) -> G-HEAD-7 FMINE-REF-504!
    let err_degraded = evaluate_secondary_stope_blast_clearance(&SecondaryStopeBlastInput {
        stope_id: "SEC-ST-402".to_string(),
        adjacent_primary_stope_id: "PRI-ST-401".to_string(),
        fill_curve: loulo_curve.clone(),
        qa_state: BackfillQaState::Validated,
        blast_age_days: 112.0,
        exposed_wall_height_m: 30.0,
        exposed_span_m: 15.0,
        exposed_face_count: 1,
        ucs_design_mpa: 1.50,
    })
    .expect_err("late-age degraded fill must refuse FMINE-REF-504");
    assert_eq!(err_degraded.code, RefusalCode::UncuredBackfill504.as_str());

    // 4. Missing cylinder/binder QA even at 56 d -> FMINE-REF-504!
    let err_qa = evaluate_secondary_stope_blast_clearance(&SecondaryStopeBlastInput {
        stope_id: "SEC-ST-402".to_string(),
        adjacent_primary_stope_id: "PRI-ST-401".to_string(),
        fill_curve: loulo_curve,
        qa_state: BackfillQaState::Missing,
        blast_age_days: 56.0,
        exposed_wall_height_m: 30.0,
        exposed_span_m: 15.0,
        exposed_face_count: 1,
        ucs_design_mpa: 1.50,
    })
    .expect_err("missing QA must refuse FMINE-REF-504");
    assert_eq!(err_qa.code, RefusalCode::UncuredBackfill504.as_str());

    // 5. Kibali DilutionMatrix (E235: 2.0-2.5% per paste wall exposed).
    let matrix = vec![DilutionMatrixEntry {
        stope_type: StopeType::TransversePrimarySecondary,
        sequence: SequenceStage::Secondary,
        wall: ExposedWallType::PasteBackfill,
        n_exposures: 2,
        planned_dilution_fraction: 0.045, // 2.25% per paste wall x 2 walls
        citation: "Kibali_TR:E235".to_string(),
    }];
    let dil = lookup_planned_dilution(&DilutionLookupRequest {
        stope_type: StopeType::TransversePrimarySecondary,
        sequence: SequenceStage::Secondary,
        wall: ExposedWallType::PasteBackfill,
        n_exposures: 2,
        matrix,
    })
    .expect("dilution lookup");
    assert!((dil.planned_dilution_fraction - 0.045).abs() < 1e-12);

    // 6. G-HEAD-5 FMINE-REF-401: unknown reactivity or elevated temperature blocks ANFO plan.
    let rg_err = evaluate_reactive_ground_charge_clearance(&ReactiveGroundInput {
        pattern_id: "PAT-PYR-01".to_string(),
        domain_id: "DOM-PYRITE".to_string(),
        reactivity_class: GroundReactivityClass::Unknown,
        uses_inhibited_explosive: false,
        measured_ground_temp_c: Some(42.0),
        max_permitted_temp_c: 55.0,
    })
    .expect_err("unknown reactivity must refuse FMINE-REF-401");
    assert_eq!(rg_err.code, RefusalCode::UnknownReactiveGround401.as_str());
}

#[test]
fn test_bd307_kibali_hoist_factors_and_drc_wa_ventilation_standard() {
    // Kibali hoist (E231-E232): 34 skips/h x 14.8 t x 8760 h x 0.90 = 3.9672288 Mt (3.97 Mt) vs
    // stated 3.2 Mtpa -> implied additional factor = 0.806608 (≈ 0.81); 2028 demand 3.5 Mt/yr
    // triggers hoist upgrade dependency!
    let hoist = evaluate_shaft_hoist_capacity(&ShaftHoistCapacityInput {
        site_id: "KIBALI-SYNTH".to_string(),
        shaft_id: "KCD-SHAFT-1".to_string(),
        skip_payload_tonnes: 14.8,
        skip_cycle_time_seconds: 3_600.0 / 34.0,
        availability_fraction: 0.90,
        utilisation_fraction: 1.0,
        fill_factor: 1.0,
        calendar_hours_per_year: 8_760.0,
        stated_annual_capacity_mtpa: Some(3.2),
        scheduled_annual_demand_mtpa: 3.5,
        registered_upgrade_project_id: Some("CAPEX-KIB-HOIST-2028".to_string()),
    })
    .expect("Kibali hoist");
    assert!((hoist.effective_annual_mtpa - 3.967_228_8).abs() < 1e-6);
    assert!((hoist.implied_additional_factor.unwrap() - (3.2 / 3.967_228_8)).abs() < 1e-6);
    assert!(hoist.requires_hoist_upgrade_dependency);
    assert!(hoist.upgrade_dependency_registered);
    assert!(!hoist.execution_authorized);

    // Kibali ventilation (E237-E238): DRC jurisdiction adopting Western Australian regulations,
    // explicit 0.05 m3/s per kW diesel dilution; missing unit basis refuses FMINE-REF-107.
    let vent = evaluate_ventilation_evidence(&VentilationRequirementInput {
        site_id: "KIBALI-SYNTH".to_string(),
        jurisdiction: "DRC".to_string(),
        adopted_standard: "Western Australia Mine Safety & Inspection Regulations".to_string(),
        diesel_dilution_unit_basis: "m3_per_s_per_kw".to_string(),
        diesel_dilution_rate: 0.05,
        active_diesel_fleet_kw: 12_000.0,
        installed_primary_airflow_m3_per_s: 700.0,
    })
    .expect("ventilation");
    assert!((vent.required_diesel_airflow_m3_per_s - 600.0).abs() < 1e-9);
    assert!(vent.meets_adopted_standard_airflow);
    assert!(!vent.regulatory_compliance_claim);

    let unit_err = evaluate_ventilation_evidence(&VentilationRequirementInput {
        site_id: "KIBALI-SYNTH".to_string(),
        jurisdiction: "DRC".to_string(),
        adopted_standard: "WA".to_string(),
        diesel_dilution_unit_basis: String::new(),
        diesel_dilution_rate: 0.05,
        active_diesel_fleet_kw: 12_000.0,
        installed_primary_airflow_m3_per_s: 700.0,
    })
    .expect_err("undeclared unit basis must refuse FMINE-REF-107");
    assert_eq!(
        unit_err.code,
        RefusalCode::UndeclaredUnitBasisOrTz107.as_str()
    );
}

#[test]
fn test_bd320_lumwana_and_kibali_energy_envelope_fixtures() {
    // 1. Lumwana expansion (E668): weak-grid reactive power curtails active MW without STATCOM;
    //    adding STATCOM eliminates reactive curtailment!
    let lumwana_tiers = vec![
        PowerSupplyTier {
            tier_id: "ZESCO-330KV".to_string(),
            kind: PowerTierKind::GridOrPoolImport,
            available_mw: 110.0,
            marginal_cost_usd_per_mwh: 85.0,
            co2_kg_per_mwh: 120.0,
        },
        PowerSupplyTier {
            tier_id: "SAPP-IMPORT-45PCT".to_string(),
            kind: PowerTierKind::GridOrPoolImport,
            available_mw: 90.0,
            marginal_cost_usd_per_mwh: 115.0,
            co2_kg_per_mwh: 450.0,
        },
        PowerSupplyTier {
            tier_id: "EMERG-GEN-31.5MW".to_string(),
            kind: PowerTierKind::EmergencyOrDieselPeaking,
            available_mw: 31.5,
            marginal_cost_usd_per_mwh: 260.0,
            co2_kg_per_mwh: 720.0,
        },
    ];
    let no_statcom = evaluate_energy_envelope(&EnergyEnvelopeInput {
        site_id: "LUMWANA-E668-SYNTH".to_string(),
        period_label: "2028Q1-NO-STATCOM".to_string(),
        period_hours: 24.0,
        active_demand_mw: 180.0,
        reactive_demand_mvar: 140.0,
        statcom_compensation_mvar: 0.0,
        apparent_power_ceiling_mva: 200.0, // sqrt(200^2 - 140^2) = 142.83 MW < 180 MW!
        baseline_spinning_reserve_gens: 6,
        with_bess_spinning_reserve_gens: 2,
        supply_tiers: lumwana_tiers.clone(),
    })
    .expect("Lumwana no STATCOM");
    assert!(no_statcom.reactive_induced_curtailment_mw > 35.0);
    assert!(
        (no_statcom.dispatched_active_mw + no_statcom.curtailed_active_mw - 180.0).abs() < 1e-9
    );

    let with_statcom = evaluate_energy_envelope(&EnergyEnvelopeInput {
        site_id: "LUMWANA-E668-SYNTH".to_string(),
        period_label: "2028Q1-STATCOM".to_string(),
        period_hours: 24.0,
        active_demand_mw: 180.0,
        reactive_demand_mvar: 140.0,
        statcom_compensation_mvar: 110.0, // Q_net = 30 MVAr -> P_max = 197.7 MW >= 180 MW!
        apparent_power_ceiling_mva: 200.0,
        baseline_spinning_reserve_gens: 6,
        with_bess_spinning_reserve_gens: 2,
        supply_tiers: lumwana_tiers,
    })
    .expect("Lumwana STATCOM");
    assert!(with_statcom.curtailed_active_mw < 1e-9);
    assert!(with_statcom.effective_power_factor > 0.98);

    // 2. Kibali dry-season merit order (E669): 3 hydro + 16 MW solar + BESS (9 -> 4 gens) + 32 MW diesel.
    let kibali = evaluate_energy_envelope(&EnergyEnvelopeInput {
        site_id: "KIBALI-E669-SYNTH".to_string(),
        period_label: "2026-DRY-SEASON".to_string(),
        period_hours: 24.0,
        active_demand_mw: 48.0,
        reactive_demand_mvar: 12.0,
        statcom_compensation_mvar: 6.0,
        apparent_power_ceiling_mva: 65.0,
        baseline_spinning_reserve_gens: 9,
        with_bess_spinning_reserve_gens: 4,
        supply_tiers: vec![
            PowerSupplyTier {
                tier_id: "HYDRO-NZORO2-AMBARAU-AZAMBI".to_string(),
                kind: PowerTierKind::RunOfRiverHydro,
                available_mw: 30.0, // dry-season derated from 42.8 MW peak
                marginal_cost_usd_per_mwh: 18.0,
                co2_kg_per_mwh: 0.0,
            },
            PowerSupplyTier {
                tier_id: "SOLAR-PV-16MW-AVG".to_string(),
                kind: PowerTierKind::SolarPv,
                available_mw: 10.8,
                marginal_cost_usd_per_mwh: 22.0,
                co2_kg_per_mwh: 0.0,
            },
            PowerSupplyTier {
                tier_id: "DIESEL-32MW-PEAKING".to_string(),
                kind: PowerTierKind::EmergencyOrDieselPeaking,
                available_mw: 32.0,
                marginal_cost_usd_per_mwh: 245.0,
                co2_kg_per_mwh: 700.0,
            },
        ],
    })
    .expect("Kibali dry season");
    assert!(kibali.curtailed_active_mw < 1e-9);
    assert!((kibali.renewable_energy_share - (40.8 / 48.0)).abs() < 1e-9); // 85.0%!
    assert_eq!(
        kibali.marginal_tier_id.as_deref(),
        Some("DIESEL-32MW-PEAKING")
    );
    assert_eq!(kibali.marginal_cost_usd_per_mwh, Some(245.0));
    assert_eq!(kibali.spinning_reserve_gens_saved, 5);
    assert!(!kibali.execution_authorized);
}

#[test]
fn test_bd320_carlin_and_cortez_frontrunner_ahs_bubble_and_token_des() {
    // 1. FrontRunner safety-bubble kinematics -> exact GB-40 token service time (22 s = 11/30 min).
    let bubble = evaluate_safety_bubble(&AhsSafetyBubbleInput {
        cruise_speed_m_per_s: 11.0,
        braking_decel_m_per_s2: 1.1,
        comms_latency_s: 2.0,
        intersection_clearance_s: 15.0,
        static_buffer_m: 15.0,
    })
    .expect("kinematics valid");
    assert!((bubble.braking_time_s - 5.0).abs() < 1e-12);
    assert!((bubble.token_service_min - (11.0 / 30.0)).abs() < 1e-12);
    assert!((bubble.stopping_distance_m - 55.0).abs() < 1e-12);
    assert!((bubble.min_safety_bubble_m - 92.0).abs() < 1e-12);
    assert!(!bubble.execution_authorized);
    assert!(!bubble.regulatory_compliance_claim);

    // 2. Carlin 40-truck single-lane AHS vs widened c=2 + scheduled LV window flip (GB-40).
    let carlin_base = AhsTokenHaulConfig::carlin_single_lane(0xCA41_0001);
    let carlin_flip = AhsTokenHaulConfig::carlin_widened_flip(0xCA41_0001);
    let r_base = run_ahs_token_des(&carlin_base).expect("Carlin base DES");
    let r_base_repeat = run_ahs_token_des(&carlin_base).expect("Carlin repeat DES");
    assert_eq!(r_base.digest_hex, r_base_repeat.digest_hex);
    assert!(!r_base.execution_authorized);
    assert!((r_base.analytic.per_lane_utilization - (11.0 / 18.0)).abs() < 1e-9);
    assert!((r_base.analytic.effective_cycle_min - 25.770_449_275_362_32).abs() < 0.02);
    assert!(r_base.des_capacity_change_fraction < -0.04);
    assert!(r_base.smooth_overprediction_fraction > 0.04);

    let r_flip = run_ahs_token_des(&carlin_flip).expect("Carlin widened DES");
    assert!(r_flip.analytic.wait_per_pass_min < 0.03);
    assert!(r_flip.ahs_mean_shift_tonnes > r_base.ahs_mean_shift_tonnes * 1.04);
    assert!(r_flip.ahs_mean_token_wait_per_cycle_min < r_base.ahs_mean_token_wait_per_cycle_min);

    // 3. Cortez steep-ramp single-lane vs widened passing-bay flip.
    let cortez_base = run_ahs_token_des(&AhsTokenHaulConfig::cortez_ramp_single_lane(0xC047_0001))
        .expect("Cortez base DES");
    let cortez_flip = run_ahs_token_des(&AhsTokenHaulConfig::cortez_ramp_widened_flip(0xC047_0001))
        .expect("Cortez flip DES");
    assert!(cortez_base.des_capacity_change_fraction < -0.05);
    assert!(cortez_flip.ahs_mean_shift_tonnes > cortez_base.ahs_mean_shift_tonnes * 1.05);

    // 4. Unstable intersection (rho >= 1.0) refused with OutsidePhysicalDomain109.
    let mut unstable = carlin_base;
    unstable.fleet_trucks = 70;
    let err = evaluate_ahs_analytic(&unstable).expect_err("rho >= 1 must refuse");
    assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
}
