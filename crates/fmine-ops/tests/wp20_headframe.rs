#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-K3 verification of Headframe `fmine-ops` (`BD-307`, `BD-320`, plan §16.3–16.8;
//! `G-HEAD-5` `FMINE-REF-401`, `G-HEAD-7` `FMINE-REF-504`, `E231–E238`, `E668–E669`, `INV-002`).

use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_ops::ahs::{
    AhsSafetyBubbleInput, AhsTokenHaulConfig, evaluate_ahs_analytic, evaluate_safety_bubble,
    run_ahs_token_des,
};
use fmine_ops::asbuilt::{
    ClosedMeshVolumeInput, Point3D, SurfaceDtmEpoch, SurfaceVolumeInput, SwellBulkingInput,
    TriFace, evaluate_closed_mesh_volume, evaluate_surface_to_surface_volume,
    evaluate_swell_bulking_tonnes,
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
use fmine_ops::haul::{
    GateHead02CalibrationInput, GmgTimeUsageInput, LoadHaulFleetConfig, OeeTimeBasis,
    evaluate_fleet_queue_bounds, evaluate_gate_head_02_calibration, evaluate_gmg_time_usage,
    run_load_and_haul_des,
};
use fmine_ops::hoist::{
    ShaftHoistCapacityInput, VentilationRequirementInput, evaluate_shaft_hoist_capacity,
    evaluate_ventilation_evidence,
};
use fmine_time::{QuadTemporalStamp, RecordTime, TimeEvidence, ValidTime};
use fmine_units::Qty;

#[test]
fn test_bd307_bd320_loulo_paste_degradation_g_head_7_fmine_ref_504_and_dilution_matrix() {
    // Loulo 3.5% binder non-monotone paste curve (E233): 2.65 MPa @ 56 d -> 1.10 MPa @ 112 d!
    let loulo_curve = FillStrengthCurve {
        mix_id: "LOULO-PASTE-3.5PCT-E233".to_string(),
        binder_percent: Qty::new(3.5),
        checkpoints: vec![
            FillAgeStrengthPoint {
                age_days: Qty::new(7.0),
                ucs_mpa: Qty::new(0.45),
            },
            FillAgeStrengthPoint {
                age_days: Qty::new(28.0),
                ucs_mpa: Qty::new(1.60),
            },
            FillAgeStrengthPoint {
                age_days: Qty::new(56.0),
                ucs_mpa: Qty::new(2.65),
            },
            FillAgeStrengthPoint {
                age_days: Qty::new(112.0),
                ucs_mpa: Qty::new(1.10),
            },
        ],
    };

    // 1. At 56 d (2.65 MPa >= 1.50 MPa design) with validated QA -> cleared (still flags late degradation!).
    let ok_56d = evaluate_secondary_stope_blast_clearance(&SecondaryStopeBlastInput {
        stope_id: "SEC-ST-402".to_string(),
        adjacent_primary_stope_id: "PRI-ST-401".to_string(),
        fill_curve: loulo_curve.clone(),
        qa_state: BackfillQaState::Validated,
        blast_age_days: Qty::new(56.0),
        exposed_wall_height_m: Qty::new(30.0),
        exposed_span_m: Qty::new(15.0),
        exposed_face_count: 1,
        ucs_design_mpa: Qty::new(1.50),
    })
    .expect("56d passes");
    assert!((ok_56d.evaluated_strength_mpa.value() - 2.65).abs() < 1e-12);
    assert!(ok_56d.late_age_degradation_detected);
    assert!(!ok_56d.execution_authorized);
    assert!(!ok_56d.geotechnical_signoff);

    // 2. Early-age uncured at 14 d (< 1.50 MPa) -> G-HEAD-7 FMINE-REF-504!
    let err_early = evaluate_secondary_stope_blast_clearance(&SecondaryStopeBlastInput {
        stope_id: "SEC-ST-402".to_string(),
        adjacent_primary_stope_id: "PRI-ST-401".to_string(),
        fill_curve: loulo_curve.clone(),
        qa_state: BackfillQaState::Validated,
        blast_age_days: Qty::new(14.0),
        exposed_wall_height_m: Qty::new(30.0),
        exposed_span_m: Qty::new(15.0),
        exposed_face_count: 1,
        ucs_design_mpa: Qty::new(1.50),
    })
    .expect_err("early uncured must refuse FMINE-REF-504");
    assert_eq!(err_early.code, RefusalCode::UncuredBackfill504.as_str());

    // 3. Late-age sulphate degradation at 112 d (1.10 MPa < 1.50 MPa) -> G-HEAD-7 FMINE-REF-504!
    let err_degraded = evaluate_secondary_stope_blast_clearance(&SecondaryStopeBlastInput {
        stope_id: "SEC-ST-402".to_string(),
        adjacent_primary_stope_id: "PRI-ST-401".to_string(),
        fill_curve: loulo_curve.clone(),
        qa_state: BackfillQaState::Validated,
        blast_age_days: Qty::new(112.0),
        exposed_wall_height_m: Qty::new(30.0),
        exposed_span_m: Qty::new(15.0),
        exposed_face_count: 1,
        ucs_design_mpa: Qty::new(1.50),
    })
    .expect_err("late-age degraded fill must refuse FMINE-REF-504");
    assert_eq!(err_degraded.code, RefusalCode::UncuredBackfill504.as_str());

    // 4. Missing cylinder/binder QA even at 56 d -> FMINE-REF-504!
    let err_qa = evaluate_secondary_stope_blast_clearance(&SecondaryStopeBlastInput {
        stope_id: "SEC-ST-402".to_string(),
        adjacent_primary_stope_id: "PRI-ST-401".to_string(),
        fill_curve: loulo_curve,
        qa_state: BackfillQaState::Missing,
        blast_age_days: Qty::new(56.0),
        exposed_wall_height_m: Qty::new(30.0),
        exposed_span_m: Qty::new(15.0),
        exposed_face_count: 1,
        ucs_design_mpa: Qty::new(1.50),
    })
    .expect_err("missing QA must refuse FMINE-REF-504");
    assert_eq!(err_qa.code, RefusalCode::UncuredBackfill504.as_str());

    // 5. Kibali DilutionMatrix (E235: 2.0-2.5% per paste wall exposed).
    let matrix = vec![DilutionMatrixEntry {
        stope_type: StopeType::TransversePrimarySecondary,
        sequence: SequenceStage::Secondary,
        wall: ExposedWallType::PasteBackfill,
        n_exposures: 2,
        planned_dilution_fraction: Qty::new(0.045), // 2.25% per paste wall x 2 walls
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
    assert!((dil.planned_dilution_fraction.value() - 0.045).abs() < 1e-12);

    // 6. G-HEAD-5 FMINE-REF-401: unknown reactivity or elevated temperature blocks ANFO plan.
    let rg_err = evaluate_reactive_ground_charge_clearance(&ReactiveGroundInput {
        pattern_id: "PAT-PYR-01".to_string(),
        domain_id: "DOM-PYRITE".to_string(),
        reactivity_class: GroundReactivityClass::Unknown,
        uses_inhibited_explosive: false,
        measured_ground_temp_c: Some(Qty::new(42.0)),
        max_permitted_temp_c: Qty::new(55.0),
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
        skip_payload_tonnes: Qty::new(14.8),
        skip_cycle_time_seconds: Qty::new(3_600.0 / 34.0),
        availability_fraction: Qty::new(0.90),
        utilisation_fraction: Qty::new(1.0),
        fill_factor: Qty::new(1.0),
        calendar_hours_per_year: Qty::new(8_760.0),
        stated_annual_capacity_mtpa: Some(Qty::new(3.2)),
        scheduled_annual_demand_mtpa: Qty::new(3.5),
        registered_upgrade_project_id: Some("CAPEX-KIB-HOIST-2028".to_string()),
    })
    .expect("Kibali hoist");
    assert!((hoist.effective_annual_mtpa.value() - 3.967_228_8).abs() < 1e-6);
    assert!((hoist.implied_additional_factor.unwrap().value() - (3.2 / 3.967_228_8)).abs() < 1e-6);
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
        diesel_dilution_rate: Qty::new(0.05),
        active_diesel_fleet_kw: Qty::new(12_000.0),
        installed_primary_airflow_m3_per_s: Qty::new(700.0),
    })
    .expect("ventilation");
    assert!((vent.required_diesel_airflow_m3_per_s.value() - 600.0).abs() < 1e-9);
    assert!(vent.meets_adopted_standard_airflow);
    assert!(!vent.regulatory_compliance_claim);

    let unit_err = evaluate_ventilation_evidence(&VentilationRequirementInput {
        site_id: "KIBALI-SYNTH".to_string(),
        jurisdiction: "DRC".to_string(),
        adopted_standard: "WA".to_string(),
        diesel_dilution_unit_basis: String::new(),
        diesel_dilution_rate: Qty::new(0.05),
        active_diesel_fleet_kw: Qty::new(12_000.0),
        installed_primary_airflow_m3_per_s: Qty::new(700.0),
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
            available_mw: Qty::new(110.0),
            marginal_cost_usd_per_mwh: Qty::new(85.0),
            co2_kg_per_mwh: Qty::new(120.0),
        },
        PowerSupplyTier {
            tier_id: "SAPP-IMPORT-45PCT".to_string(),
            kind: PowerTierKind::GridOrPoolImport,
            available_mw: Qty::new(90.0),
            marginal_cost_usd_per_mwh: Qty::new(115.0),
            co2_kg_per_mwh: Qty::new(450.0),
        },
        PowerSupplyTier {
            tier_id: "EMERG-GEN-31.5MW".to_string(),
            kind: PowerTierKind::EmergencyOrDieselPeaking,
            available_mw: Qty::new(31.5),
            marginal_cost_usd_per_mwh: Qty::new(260.0),
            co2_kg_per_mwh: Qty::new(720.0),
        },
    ];
    let no_statcom = evaluate_energy_envelope(&EnergyEnvelopeInput {
        site_id: "LUMWANA-E668-SYNTH".to_string(),
        period_label: "2028Q1-NO-STATCOM".to_string(),
        period_hours: Qty::new(24.0),
        active_demand_mw: Qty::new(180.0),
        reactive_demand_mvar: Qty::new(140.0),
        statcom_compensation_mvar: Qty::new(0.0),
        apparent_power_ceiling_mva: Qty::new(200.0), // sqrt(200^2 - 140^2) = 142.83 MW < 180 MW!
        baseline_spinning_reserve_gens: 6,
        with_bess_spinning_reserve_gens: 2,
        supply_tiers: lumwana_tiers.clone(),
    })
    .expect("Lumwana no STATCOM");
    assert!(no_statcom.reactive_induced_curtailment_mw.value() > 35.0);
    assert!(
        (no_statcom.dispatched_active_mw.value() + no_statcom.curtailed_active_mw.value() - 180.0)
            .abs()
            < 1e-9
    );

    let with_statcom = evaluate_energy_envelope(&EnergyEnvelopeInput {
        site_id: "LUMWANA-E668-SYNTH".to_string(),
        period_label: "2028Q1-STATCOM".to_string(),
        period_hours: Qty::new(24.0),
        active_demand_mw: Qty::new(180.0),
        reactive_demand_mvar: Qty::new(140.0),
        statcom_compensation_mvar: Qty::new(110.0), // Q_net = 30 MVAr -> P_max = 197.7 MW >= 180 MW!
        apparent_power_ceiling_mva: Qty::new(200.0),
        baseline_spinning_reserve_gens: 6,
        with_bess_spinning_reserve_gens: 2,
        supply_tiers: lumwana_tiers,
    })
    .expect("Lumwana STATCOM");
    assert!(with_statcom.curtailed_active_mw.value() < 1e-9);
    assert!(with_statcom.effective_power_factor.value() > 0.98);

    // 2. Kibali dry-season merit order (E669): 3 hydro + 16 MW solar + BESS (9 -> 4 gens) + 32 MW diesel.
    let kibali = evaluate_energy_envelope(&EnergyEnvelopeInput {
        site_id: "KIBALI-E669-SYNTH".to_string(),
        period_label: "2026-DRY-SEASON".to_string(),
        period_hours: Qty::new(24.0),
        active_demand_mw: Qty::new(48.0),
        reactive_demand_mvar: Qty::new(12.0),
        statcom_compensation_mvar: Qty::new(6.0),
        apparent_power_ceiling_mva: Qty::new(65.0),
        baseline_spinning_reserve_gens: 9,
        with_bess_spinning_reserve_gens: 4,
        supply_tiers: vec![
            PowerSupplyTier {
                tier_id: "HYDRO-NZORO2-AMBARAU-AZAMBI".to_string(),
                kind: PowerTierKind::RunOfRiverHydro,
                available_mw: Qty::new(30.0), // dry-season derated from 42.8 MW peak
                marginal_cost_usd_per_mwh: Qty::new(18.0),
                co2_kg_per_mwh: Qty::new(0.0),
            },
            PowerSupplyTier {
                tier_id: "SOLAR-PV-16MW-AVG".to_string(),
                kind: PowerTierKind::SolarPv,
                available_mw: Qty::new(10.8),
                marginal_cost_usd_per_mwh: Qty::new(22.0),
                co2_kg_per_mwh: Qty::new(0.0),
            },
            PowerSupplyTier {
                tier_id: "DIESEL-32MW-PEAKING".to_string(),
                kind: PowerTierKind::EmergencyOrDieselPeaking,
                available_mw: Qty::new(32.0),
                marginal_cost_usd_per_mwh: Qty::new(245.0),
                co2_kg_per_mwh: Qty::new(700.0),
            },
        ],
    })
    .expect("Kibali dry season");
    assert!(kibali.curtailed_active_mw.value() < 1e-9);
    assert!((kibali.renewable_energy_share.value() - (40.8 / 48.0)).abs() < 1e-9); // 85.0%!
    assert_eq!(
        kibali.marginal_tier_id.as_deref(),
        Some("DIESEL-32MW-PEAKING")
    );
    assert_eq!(kibali.marginal_cost_usd_per_mwh, Some(Qty::new(245.0)));
    assert_eq!(kibali.spinning_reserve_gens_saved, 5);
    assert!(!kibali.execution_authorized);
}

#[test]
fn ahs_safety_bubble_recovers_representable_distances_without_squaring_speed() {
    for speed in [1e155, 1e308] {
        let bubble = evaluate_safety_bubble(&AhsSafetyBubbleInput {
            cruise_speed_m_per_s: Qty::new(speed),
            braking_decel_m_per_s2: Qty::new(speed),
            comms_latency_s: Qty::new(0.0),
            intersection_clearance_s: Qty::new(15.0),
            static_buffer_m: Qty::new(0.0),
        })
        .unwrap();
        assert_eq!(bubble.braking_time_s.value(), 0.5);
        assert_eq!(bubble.stopping_distance_m.value(), speed / 2.0);
        assert_eq!(bubble.min_safety_bubble_m.value(), speed / 2.0);
        assert_eq!(bubble.token_service_min.value(), 15.5 / 60.0);
        assert!(!bubble.execution_authorized);
        assert!(!bubble.regulatory_compliance_claim);
    }
}

#[test]
fn ahs_safety_bubble_refuses_unrepresentable_spacing() {
    for (speed, deceleration, latency, buffer) in [
        (1e155, 1.0, 0.0, 0.0),
        (1e155, 1e155, 1e155, 0.0),
        (1e308, 1e308, 0.5, 1e308),
        (1e-200, 1.0, 0.0, 0.0),
    ] {
        let err = evaluate_safety_bubble(&AhsSafetyBubbleInput {
            cruise_speed_m_per_s: Qty::new(speed),
            braking_decel_m_per_s2: Qty::new(deceleration),
            comms_latency_s: Qty::new(latency),
            intersection_clearance_s: Qty::new(15.0),
            static_buffer_m: Qty::new(buffer),
        })
        .unwrap_err();
        assert_eq!(
            err.code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );
    }
}

#[test]
fn test_bd320_carlin_and_cortez_frontrunner_ahs_bubble_and_token_des() {
    // 1. FrontRunner safety-bubble kinematics -> exact GB-40 token service time (22 s = 11/30 min).
    let bubble = evaluate_safety_bubble(&AhsSafetyBubbleInput {
        cruise_speed_m_per_s: Qty::new(11.0),
        braking_decel_m_per_s2: Qty::new(1.1),
        comms_latency_s: Qty::new(2.0),
        intersection_clearance_s: Qty::new(15.0),
        static_buffer_m: Qty::new(15.0),
    })
    .expect("kinematics valid");
    assert!((bubble.braking_time_s.value() - 5.0).abs() < 1e-12);
    assert!((bubble.token_service_min.value() - (11.0 / 30.0)).abs() < 1e-12);
    assert!((bubble.stopping_distance_m.value() - 55.0).abs() < 1e-12);
    assert!((bubble.min_safety_bubble_m.value() - 92.0).abs() < 1e-12);
    assert!(!bubble.execution_authorized);
    assert!(!bubble.regulatory_compliance_claim);

    // 2. Carlin 40-truck single-lane AHS vs widened c=2 + scheduled LV window flip (GB-40).
    let carlin_base = AhsTokenHaulConfig::carlin_single_lane(0xCA41_0001);
    let carlin_flip = AhsTokenHaulConfig::carlin_widened_flip(0xCA41_0001);
    let r_base = run_ahs_token_des(&carlin_base).expect("Carlin base DES");
    let r_base_repeat = run_ahs_token_des(&carlin_base).expect("Carlin repeat DES");
    assert_eq!(r_base.digest_hex, r_base_repeat.digest_hex);
    assert!(!r_base.execution_authorized);
    assert!((r_base.analytic.per_lane_utilization.value() - (11.0 / 18.0)).abs() < 1e-9);
    assert!((r_base.analytic.effective_cycle_min.value() - 25.770_449_275_362_32).abs() < 0.02);
    assert!(r_base.des_capacity_change_fraction.value() < -0.04);
    assert!(r_base.smooth_overprediction_fraction.value() > 0.04);

    let r_flip = run_ahs_token_des(&carlin_flip).expect("Carlin widened DES");
    assert!(r_flip.analytic.wait_per_pass_min.value() < 0.03);
    assert!(r_flip.ahs_mean_shift_tonnes.value() > r_base.ahs_mean_shift_tonnes.value() * 1.04);
    assert!(
        r_flip.ahs_mean_token_wait_per_cycle_min.value()
            < r_base.ahs_mean_token_wait_per_cycle_min.value()
    );

    // 3. Cortez steep-ramp single-lane vs widened passing-bay flip.
    let cortez_base = run_ahs_token_des(&AhsTokenHaulConfig::cortez_ramp_single_lane(0xC047_0001))
        .expect("Cortez base DES");
    let cortez_flip = run_ahs_token_des(&AhsTokenHaulConfig::cortez_ramp_widened_flip(0xC047_0001))
        .expect("Cortez flip DES");
    assert!(cortez_base.des_capacity_change_fraction.value() < -0.05);
    assert!(
        cortez_flip.ahs_mean_shift_tonnes.value()
            > cortez_base.ahs_mean_shift_tonnes.value() * 1.05
    );

    // 4. Unstable intersection (rho >= 1.0) refused with OutsidePhysicalDomain109.
    let mut unstable = carlin_base;
    unstable.fleet_trucks = 70;
    let err = evaluate_ahs_analytic(&unstable).expect_err("rho >= 1 must refuse");
    assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
}

#[test]
fn test_bd254_asbuilt_survey_epochs_closed_mesh_divergence_and_swell_bulking() {
    let t0 = 1_700_000_000_000_000_000_i64;
    let t1 = t0 + 86_400_000_000_000_i64 * 30;
    let stamp0 = QuadTemporalStamp::new(
        ValidTime::new(t0, t0 + 3_600_000_000_000).expect("valid t0"),
        t0 + 1_000,
        t0 + 2_000,
        RecordTime::new("CELL-SURV", 1, t0 + 3_000, TimeEvidence::HostSynced),
    )
    .expect("stamp0");
    let stamp1 = QuadTemporalStamp::new(
        ValidTime::new(t1, t1 + 3_600_000_000_000).expect("valid t1"),
        t1 + 1_000,
        t1 + 2_000,
        RecordTime::new("CELL-SURV", 2, t1 + 3_000, TimeEvidence::HostSynced),
    )
    .expect("stamp1");

    // 1. Exact known-answer DTM bench cut: 10 x 10 grid of 5m x 5m cells = 2,500 m^2,
    //    uniform 10 m bench cut -> exact 25,000 m^3 nominal cut, enclosed by [min, max]!
    let prior = SurfaceDtmEpoch {
        epoch_id: "EOM-2026-09".to_string(),
        stamp: stamp0,
        nx: 10,
        ny: 10,
        cell_dx_m: Qty::new(5.0),
        cell_dy_m: Qty::new(5.0),
        elevations_m: vec![Qty::new(1_200.0); 100],
        vertical_sigma_m: vec![Qty::new(0.05); 100],
    };
    let current = SurfaceDtmEpoch {
        epoch_id: "EOM-2026-10".to_string(),
        stamp: stamp1,
        nx: 10,
        ny: 10,
        cell_dx_m: Qty::new(5.0),
        cell_dy_m: Qty::new(5.0),
        elevations_m: vec![Qty::new(1_190.0); 100],
        vertical_sigma_m: vec![Qty::new(0.05); 100],
    };
    let vol = evaluate_surface_to_surface_volume(&SurfaceVolumeInput {
        polygon_id: "BENCH-1190-NORTH".to_string(),
        prior_epoch: prior,
        current_epoch: current,
        enclosure_sigma_multiplier: Qty::new(2.0),
    })
    .expect("DTM volume valid");
    assert!((vol.cut_volume_nominal_m3.value() - 25_000.0).abs() < 1e-9);
    assert!(vol.fill_volume_nominal_m3.value().abs() < 1e-12);
    assert!(vol.cut_volume_min_m3.value() < 25_000.0 && vol.cut_volume_max_m3.value() > 25_000.0);
    assert!(!vol.execution_authorized);
    assert!(!vol.reserve_disclosure_claim);

    // 2. Exact closed-mesh divergence-theorem volume on a 40m x 20m x 10m bench prism
    //    shifted into UTM coordinates (500_000, 4_500_000, 1_200) -> exact 8,000 m^3 & 2,800 m^2!
    let ox = 500_000.0;
    let oy = 4_500_000.0;
    let oz = 1_200.0;
    let verts = vec![
        Point3D {
            x_m: Qty::new(ox),
            y_m: Qty::new(oy),
            z_m: Qty::new(oz),
        },
        Point3D {
            x_m: Qty::new(ox + 40.0),
            y_m: Qty::new(oy),
            z_m: Qty::new(oz),
        },
        Point3D {
            x_m: Qty::new(ox + 40.0),
            y_m: Qty::new(oy + 20.0),
            z_m: Qty::new(oz),
        },
        Point3D {
            x_m: Qty::new(ox),
            y_m: Qty::new(oy + 20.0),
            z_m: Qty::new(oz),
        },
        Point3D {
            x_m: Qty::new(ox),
            y_m: Qty::new(oy),
            z_m: Qty::new(oz + 10.0),
        },
        Point3D {
            x_m: Qty::new(ox + 40.0),
            y_m: Qty::new(oy),
            z_m: Qty::new(oz + 10.0),
        },
        Point3D {
            x_m: Qty::new(ox + 40.0),
            y_m: Qty::new(oy + 20.0),
            z_m: Qty::new(oz + 10.0),
        },
        Point3D {
            x_m: Qty::new(ox),
            y_m: Qty::new(oy + 20.0),
            z_m: Qty::new(oz + 10.0),
        },
    ];
    let faces = vec![
        // Bottom (z = oz, normal -z)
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
        // Top (z = oz + 10, normal +z)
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
        // Front (y = oy, normal -y)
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
        // Back (y = oy + 20, normal +y)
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
        // Left (x = ox, normal -x)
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
        // Right (x = ox + 40, normal +x)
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
    let mesh = evaluate_closed_mesh_volume(&ClosedMeshVolumeInput {
        solid_id: "BENCH-PRISM-UTM".to_string(),
        vertices: verts.clone(),
        faces: faces.clone(),
    })
    .expect("watertight prism valid");
    assert!(mesh.watertight_manifold);
    assert!((mesh.volume_m3.value() - 8_000.0).abs() < 1e-9);
    assert!((mesh.surface_area_m2.value() - 2_800.0).abs() < 1e-9);

    // Open mesh (missing 1 face) MUST refuse with OutsidePhysicalDomain109!
    let open_err = evaluate_closed_mesh_volume(&ClosedMeshVolumeInput {
        solid_id: "OPEN-PRISM".to_string(),
        vertices: verts,
        faces: faces[..11].to_vec(),
    })
    .expect_err("open mesh must refuse");
    assert_eq!(
        open_err.code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // 3. Explicit uncertain swell/bulking conversion (§16.2).
    let swell = evaluate_swell_bulking_tonnes(&SwellBulkingInput {
        domain_id: "OXIDE-MUCKPILE".to_string(),
        loose_volume_lcm: Qty::new(130_000.0),
        loose_volume_sigma_lcm: Qty::new(2_600.0),
        in_situ_dry_density_t_per_bcm: Qty::new(2.70),
        density_sigma_t_per_bcm: Qty::new(0.05),
        swell_factor_lcm_per_bcm: Qty::new(1.30),
        swell_factor_sigma: Qty::new(0.04),
    })
    .expect("swell valid");
    assert!((swell.bank_volume_bcm.value() - 100_000.0).abs() < 1e-6);
    assert!((swell.dry_tonnes_nominal.value() - 270_000.0).abs() < 1e-6);
    assert!((swell.unswelled_overstatement_tonnes.value() - 81_000.0).abs() < 1e-6);
    assert!(swell.dry_tonnes_sigma.value() > 5_000.0);
}

#[test]
fn test_bd255_gb17_match_factor_finite_queue_g_head_2_and_gate_head_02() {
    // 1. G-HEAD-2 GMG time-usage: CalendarTime passes; LoadingTime refuses FMINE-REF-105;
    //    Undeclared refuses FMINE-REF-107.
    let gmg = evaluate_gmg_time_usage(&GmgTimeUsageInput {
        fleet_id: "TRUCK-930E".to_string(),
        oee_basis: OeeTimeBasis::CalendarTime,
        calendar_hours: Qty::new(720.0),
        available_hours: Qty::new(689.04), // 95.7% availability
        utilized_hours: Qty::new(202.32),  // 28.1% utilization (plan §16.4 R7 §6.3!)
        productive_hours: Qty::new(180.0),
        performance_rate_factor: Qty::new(0.92),
        quality_factor: Qty::new(0.98),
    })
    .expect("CalendarTime OEE valid");
    assert!((gmg.availability.value() - 0.957).abs() < 1e-4);
    assert!((gmg.asset_utilization_of_calendar.value() - 0.281).abs() < 1e-4);
    assert!(gmg.calendar_oee.value() < 0.25);

    let err_load = evaluate_gmg_time_usage(&GmgTimeUsageInput {
        fleet_id: "TRUCK-930E".to_string(),
        oee_basis: OeeTimeBasis::LoadingTime,
        calendar_hours: Qty::new(720.0),
        available_hours: Qty::new(689.0),
        utilized_hours: Qty::new(202.0),
        productive_hours: Qty::new(180.0),
        performance_rate_factor: Qty::new(0.92),
        quality_factor: Qty::new(0.98),
    })
    .expect_err("LoadingTime OEE must refuse FMINE-REF-105");
    assert_eq!(err_load.code, RefusalCode::BasisMismatch105.as_str());

    let err_undec = evaluate_gmg_time_usage(&GmgTimeUsageInput {
        fleet_id: "TRUCK-930E".to_string(),
        oee_basis: OeeTimeBasis::Undeclared,
        calendar_hours: Qty::new(720.0),
        available_hours: Qty::new(689.0),
        utilized_hours: Qty::new(202.0),
        productive_hours: Qty::new(180.0),
        performance_rate_factor: Qty::new(0.92),
        quality_factor: Qty::new(0.98),
    })
    .expect_err("Undeclared OEE must refuse FMINE-REF-107");
    assert_eq!(
        err_undec.code,
        RefusalCode::UndeclaredUnitBasisOrTz107.as_str()
    );

    // 2. Exact GB-17 oracle (plan §16.11):
    //    t_load = 2.5 min, t_travel = 22.5 min -> N=10 gives MF=1.00, det=24.0 loads/h,
    //    finite-source U ≈ 0.832, 20.0 loads/h, queue ≈ 5.1 min; N=12 gives U ≈ 0.917, 22.0 loads/h!
    let cfg10 = LoadHaulFleetConfig::gb17_single_shovel(10, 0x6B17_0010);
    let b10 = evaluate_fleet_queue_bounds(&cfg10).expect("GB-17 N=10");
    assert!((b10.match_factor.value() - 1.0).abs() < 1e-12);
    assert!((b10.deterministic_loads_per_hour.value() - 24.0).abs() < 1e-9);
    assert!((b10.finite_source_loader_utilization.value() - 0.832).abs() < 0.005);
    assert!((b10.finite_source_loads_per_hour.value() - 20.0).abs() < 0.15);
    assert!((b10.finite_source_mean_queue_min.value() - 5.1).abs() < 0.2);

    let cfg12 = LoadHaulFleetConfig::gb17_single_shovel(12, 0x6B17_0012);
    let b12 = evaluate_fleet_queue_bounds(&cfg12).expect("GB-17 N=12");
    assert!((b12.finite_source_loader_utilization.value() - 0.917).abs() < 0.005);
    assert!((b12.finite_source_loads_per_hour.value() - 22.0).abs() < 0.15);
    assert!(
        b12.finite_source_loads_per_truck_hour.value()
            < b10.finite_source_loads_per_truck_hour.value()
    );

    // 3. GB-17 sandwich theorem: DES with CV = 0.25 sits strictly BETWEEN the exponential
    //    finite-source floor (20.0 loads/h) and deterministic MF ceiling (24.0 loads/h)!
    let des = run_load_and_haul_des(&cfg10).expect("DES N=10");
    let des_repeat = run_load_and_haul_des(&cfg10).expect("DES repeat");
    assert_eq!(des.digest_hex, des_repeat.digest_hex);
    assert_eq!(des.evidence_class, EvidenceClass::ModelledUncalibrated);
    assert!(des.des_loads_per_hour.value() > b10.finite_source_loads_per_hour.value());
    assert!(des.des_loads_per_hour.value() < b10.deterministic_loads_per_hour.value());

    // 4. GATE-HEAD-02 calibration: well-matched actual shifts pass and upgrade to ModelledCalibrated;
    //    biased shifts (+15%) fail and stay ModelledUncalibrated!
    let mut synthetic_actuals = Vec::with_capacity(20);
    let span = des.shift_tonnes_p90.value() - des.shift_tonnes_p10.value();
    for i in 0..20 {
        // Spread evenly across [p10 - 0.15*span, p90 + 0.15*span] -> ~80% inside [p10, p90], median == p50.
        let frac = (i as f64) / 19.0;
        let v = (des.shift_tonnes_p10.value() - 0.12 * span) + frac * (1.24 * span);
        synthetic_actuals.push(Qty::new(v));
    }
    let cal_ok = evaluate_gate_head_02_calibration(&GateHead02CalibrationInput {
        fleet_id: cfg10.fleet_id.clone(),
        des_report: des.clone(),
        observed_shift_tonnes: synthetic_actuals.clone(),
    })
    .expect("calibration runs");
    assert!(cal_ok.gate_head_02_passed);
    assert_eq!(
        cal_ok.resulting_evidence_class,
        EvidenceClass::ModelledCalibrated
    );

    let biased_actuals: Vec<_> = synthetic_actuals
        .iter()
        .map(|v| Qty::new(v.value() * 1.15))
        .collect();
    let cal_fail = evaluate_gate_head_02_calibration(&GateHead02CalibrationInput {
        fleet_id: cfg10.fleet_id,
        des_report: des,
        observed_shift_tonnes: biased_actuals,
    })
    .expect("biased calibration runs");
    assert!(!cal_fail.gate_head_02_passed);
    assert_eq!(
        cal_fail.resulting_evidence_class,
        EvidenceClass::ModelledUncalibrated
    );
}
