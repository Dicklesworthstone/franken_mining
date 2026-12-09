#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-T verification of `BD-246` (WP-18): B6 Brenner pass discriminating experiments
//! (`T6-1` AHS token DES vs smooth staffed haulage; `T6-2` live 8-tank CSTR RTD deconvolution
//! vs shift-paired regression), guards (`G-CRUC-6`, `G-FREE-11`, `G-MUST-6`), and Galaxy-Brain
//! reference cards (`GB-40`..`GB-43`, plan §16.11, §17.5, §17.10, §18.3, §18.6, §18.8, §19.5, §19.9).

use fmine_evidence::RefusalCode;
use fmine_gen::b6_brenner::{
    AhsTokenHaulConfig, B6_VERDICT_REGISTER, BrennerVerdict, CcvAuditInput, CcvEvidenceState,
    ClosureActivityLine, ClosureInventoryKind, ClosureInventoryNode, SuppressionAlarm,
    TsfBbarRaiseInput, TsfBbarTarpState, enforce_g_cruc_6_tonnage_mcf,
    enforce_g_free_11_closure_completeness, evaluate_ahs_analytic, evaluate_gb42_tsf_bbar_raise,
    evaluate_gb43_g_must_6_ccv_audit, run_t6_1_ahs_des, run_t6_2_rtd_vs_shift_pairing,
};
use fmine_plant::measurements::sampler::{
    McfCheckInOutInput, P754TrainingStatus, PlantCapacityRecord,
};
use fmine_units::Qty;

fn assert_close(actual: f64, expected: f64, tol: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{label}: actual={actual:.6} expected={expected:.6} tol={tol}"
    );
}

#[test]
fn test_bd246_t6_1_gb40_ahs_token_des_vs_smooth_staffed_haulage_and_flip() {
    // Kinematics helper: 15s clear + 10 m/s / (2 * 1.0 m/s^2) = 5s brake + 2s comms = 22s = 11/30 min.
    let s_kin =
        AhsTokenHaulConfig::token_service_from_kinematics(0.25, 10.0, 1.0, 2.0 / 60.0).unwrap();
    assert_close(s_kin, 11.0 / 30.0, 1e-12, "GB-40 s kinematics");

    let cfg = AhsTokenHaulConfig::gb40_carlin_single_lane(0xB640_2026);
    let analytic = evaluate_ahs_analytic(&cfg).expect("GB-40 analytic");
    assert_close(
        analytic.arrival_rate_per_min,
        1.666_667,
        1e-4,
        "GB-40 lambda",
    );
    assert_close(analytic.per_lane_utilization, 0.611_111, 1e-3, "GB-40 rho");
    assert_close(analytic.wait_per_pass_min, 0.3601, 2e-3, "GB-40 W/pass");
    assert_close(analytic.wait_per_cycle_min, 0.7202, 3e-3, "GB-40 2W/cycle");
    assert_close(analytic.lv_delay_per_cycle_min, 1.05, 1e-12, "GB-40 dT_LV");
    assert_close(analytic.effective_cycle_min, 25.7702, 3e-3, "GB-40 T_eff");
    assert_close(
        analytic.capacity_change_fraction,
        -0.0687,
        2e-3,
        "GB-40 capacity change",
    );
    assert_close(analytic.annual_loss_mt, 3.778, 0.05, "GB-40 Mt/yr loss");
    assert_eq!(analytic.smooth_staffed_delay_min, 0.0);

    // Run T6-1 closed-loop DES and verify bitwise determinism across two runs.
    let des_a = run_t6_1_ahs_des(&cfg).expect("T6-1 DES run A");
    let des_b = run_t6_1_ahs_des(&cfg).expect("T6-1 DES run B");
    assert_eq!(
        des_a, des_b,
        "T6-1 DES must be BitwisePortable deterministic"
    );
    assert!(des_a.ahs_shift_tonnes_p10 <= des_a.ahs_shift_tonnes_p50);
    assert!(des_a.ahs_shift_tonnes_p50 <= des_a.ahs_shift_tonnes_p90);
    // Smooth staffed-haulage model predicts 0 delay and systematically over-predicts shift tonnes!
    assert!(
        des_a.ahs_shift_tonnes_p90 < des_a.smooth_shift_tonnes,
        "smooth staffed haulage ({:.0} t) must sit above AHS P90 ({:.0} t)",
        des_a.smooth_shift_tonnes,
        des_a.ahs_shift_tonnes_p90
    );
    assert!(
        des_a.ahs_mean_token_wait_per_cycle_min > 0.30,
        "single-lane AHS must exhibit material token queue wait; got {:.3} min/cycle",
        des_a.ahs_mean_token_wait_per_cycle_min
    );
    assert!(
        des_a.ahs_mean_lv_delay_per_cycle_min > 0.70,
        "unscheduled LV geo-fence intrusions must add ~1 min/cycle; got {:.3}",
        des_a.ahs_mean_lv_delay_per_cycle_min
    );
    assert!(
        des_a.des_capacity_change_fraction < -0.045 && des_a.des_capacity_change_fraction > -0.095,
        "DES capacity loss {:.4} must bracket GB-40 analytic -0.0687",
        des_a.des_capacity_change_fraction
    );

    // GB-40 Flip: second lane (c = 2) + scheduled grader/LV windows cutting LV rate 80%.
    let flip_cfg = AhsTokenHaulConfig::gb40_carlin_widened_flip(0xB640_2026);
    let flip_des = run_t6_1_ahs_des(&flip_cfg).expect("T6-1 flip DES");
    assert_close(
        flip_des.analytic.per_lane_utilization,
        0.3056,
        1e-3,
        "GB-40 flip rho",
    );
    assert!(
        flip_des.analytic.wait_per_pass_min < 0.03,
        "c=2 Lee-Longton wait must be ~0.02 min/pass; got {:.4}",
        flip_des.analytic.wait_per_pass_min
    );
    assert_close(
        flip_des.analytic.lv_delay_per_cycle_min,
        0.21,
        1e-12,
        "GB-40 flip dT_LV (-80%)",
    );
    assert!(
        flip_des.ahs_mean_token_wait_per_cycle_min < 0.15 * des_a.ahs_mean_token_wait_per_cycle_min,
        "c=2 widening must collapse DES token wait by >85%"
    );
    assert!(
        flip_des.ahs_mean_shift_tonnes > des_a.ahs_mean_shift_tonnes * 1.04,
        "widening + LV windows must recover shift tonnage"
    );

    // Unstable utilization rho >= 1.0 refuses with FMINE-REF-109.
    let mut unstable = cfg;
    unstable.fleet_trucks = 70;
    let err = evaluate_ahs_analytic(&unstable).expect_err("rho >= 1 must refuse");
    assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
}

#[test]
fn test_bd246_t6_2_gb41_live_rtd_deconvolution_and_g_cruc_6_tautological_mcf() {
    // T6-2 & GB-41: live fmine-plant::rtd 8-tank CSTR cascade vs naive shift pairing.
    let rpt_a = run_t6_2_rtd_vs_shift_pairing().expect("T6-2 RTD report");
    let rpt_b = run_t6_2_rtd_vs_shift_pairing().expect("T6-2 RTD repeat");
    assert_eq!(rpt_a, rpt_b, "T6-2 RTD report must be deterministic");

    assert_close(rpt_a.impulse_exit_12h_prob, 0.0511, 2e-3, "GB-41 P(T<=12h)");
    assert_close(
        rpt_a.impulse_exit_12h_to_36h_prob,
        0.8594,
        5e-3,
        "GB-41 P(12<T<=36h)",
    );

    let expected_tails = [0.366, 0.549, 0.714, 0.504];
    let expected_naive = [0.9593, 0.8170, 0.7620, 0.8320];
    for i in 0..4 {
        assert_close(
            rpt_a.shift_tail_grades_gpt[i],
            expected_tails[i],
            1e-3,
            "GB-41 shift tail g/t",
        );
        assert_close(
            rpt_a.shift_paired_recoveries[i],
            expected_naive[i],
            1e-3,
            "GB-41 naive shift-paired recovery",
        );
        assert_close(
            rpt_a.rtd_deconvolved_recoveries[i],
            0.88,
            1e-12,
            "GB-41 RTD lag-aligned flat 88%",
        );
    }
    assert!(
        rpt_a.shift_paired_ols_slope > 0.02,
        "naive shift pairing must invent a steep spurious grade-recovery slope; got {:.4}",
        rpt_a.shift_paired_ols_slope
    );
    assert!(
        rpt_a.rtd_deconvolved_ols_slope.abs() < 1e-12,
        "RTD deconvolution must recover zero grade-recovery slope; got {:.3e}",
        rpt_a.rtd_deconvolved_ols_slope
    );
    assert!(rpt_a.shift_paired_rmse > 0.075);
    assert!(rpt_a.rtd_deconvolved_rmse < 1e-12);
    // GB-41 flip: monthly aggregation (30 d >> 24 h) shrinks boundary bias to near zero.
    assert!(
        rpt_a.monthly_aggregate_recovery_error < 1e-3,
        "monthly aggregation flip error must be <0.1 pp; got {:.5}",
        rpt_a.monthly_aggregate_recovery_error
    );

    // G-CRUC-6 (Loulo C3 §3.12): shared flowmeter refuses identified tonnage-bias claim with FMINE-REF-104.
    let loulo_shared = McfCheckInOutInput {
        site_id: "LOULO-SYNTH".to_string(),
        period_label: "2026Q2".to_string(),
        check_in_feed_metal: Qty::new(150_000.0),
        check_out_accounted_metal: Qty::new(150_000.0),
        produced_metal: Qty::new(138_000.0),
        plant_feed_flowmeter_id: "FM-MILL-01".to_string(),
        tonnage_mcf_flowmeter_id: "FM-MILL-01".to_string(),
        capacity: PlantCapacityRecord {
            site_id: "LOULO-SYNTH".to_string(),
            nameplate_mtpa: Qty::new(4.8),
            demonstrated_mtpa: Qty::new(5.1),
            target_mtpa: None,
            peak_mtpa: None,
        },
        p754_training: P754TrainingStatus::AppliedWithoutFormalTraining,
    };
    let advisory = enforce_g_cruc_6_tonnage_mcf(&loulo_shared, false).expect("advisory passes");
    assert!(advisory.shared_flowmeter_bias_blind);
    assert!(
        advisory
            .flowmeter_warning
            .as_deref()
            .is_some_and(|w| w.contains("cannot detect flowmeter bias"))
    );
    let refused = enforce_g_cruc_6_tonnage_mcf(&loulo_shared, true)
        .expect_err("G-CRUC-6 must refuse tautological tonnage-bias claim");
    assert_eq!(
        refused.code,
        RefusalCode::NonIdentifiableAttribution104.as_str()
    );
    assert!(refused.what.contains("TautologicalTonnageMcf"));

    // Independent Kibali-style check-in/check-out (+2.6% unaccounted gain, E210) passes cleanly.
    let kibali_indep = McfCheckInOutInput {
        site_id: "KIBALI-SYNTH".to_string(),
        period_label: "2025FY".to_string(),
        check_in_feed_metal: Qty::new(700_000.0),
        check_out_accounted_metal: Qty::new(718_200.0),
        produced_metal: Qty::new(650_000.0),
        plant_feed_flowmeter_id: "FM-SAG-FEED".to_string(),
        tonnage_mcf_flowmeter_id: "WT-MINE-TRUCK-SCALE".to_string(),
        capacity: PlantCapacityRecord {
            site_id: "KIBALI-SYNTH".to_string(),
            nameplate_mtpa: Qty::new(7.2),
            demonstrated_mtpa: Qty::new(8.1),
            target_mtpa: None,
            peak_mtpa: None,
        },
        p754_training: P754TrainingStatus::FormalTrainingCompleted,
    };
    let kibali_rpt =
        enforce_g_cruc_6_tonnage_mcf(&kibali_indep, true).expect("distinct flowmeters allowed");
    assert!(!kibali_rpt.shared_flowmeter_bias_blind);
    assert_close(
        kibali_rpt.unaccounted_gain_fraction.value(),
        0.026,
        1e-6,
        "E210 +2.6%",
    );
}

#[test]
fn test_bd246_gb42_tsf_bbar_raise_and_g_free_11_closure_completeness() {
    // GB-42 measured contractive raise (B_bar = 0.72).
    let measured = TsfBbarRaiseInput::gb42_measured_raise();
    let rpt = evaluate_gb42_tsf_bbar_raise(&measured).expect("GB-42 measured");
    assert_close(rpt.delta_sigma_v_kpa, 90.0, 1e-12, "GB-42 dSigma_v");
    assert_close(
        rpt.drained_sigma_v_eff_kpa,
        365.0,
        1e-12,
        "GB-42 drained sigma'",
    );
    assert_close(rpt.drained_tau_f_kpa, 194.074, 0.1, "GB-42 drained tau_f");
    assert_close(rpt.drained_fos, 1.7328, 0.01, "GB-42 drained FoS");
    assert_close(rpt.delta_u_kpa, 64.8, 1e-12, "GB-42 du");
    assert_close(rpt.excess_head_m, 6.606, 0.05, "GB-42 excess head m");
    assert_close(
        rpt.undrained_sigma_v_eff_kpa,
        300.2,
        1e-12,
        "GB-42 undrained sigma'",
    );
    assert_close(rpt.undrained_fos, 1.4252, 0.01, "GB-42 undrained FoS");
    assert_close(rpt.liquefied_su_kpa, 22.0, 1e-12, "GB-42 liquefied s_u");
    assert_close(
        rpt.scenario_liquefied_fos,
        0.9337,
        0.01,
        "GB-42 40% liquefied FoS",
    );
    assert_eq!(rpt.tarp_state, TsfBbarTarpState::Triggered);
    assert!(!rpt.is_liquefaction_prediction);
    assert!(!rpt.geotechnical_signoff);
    assert!(!rpt.regulatory_compliance_claim);

    // GB-42 flip: slowed rate of rise keeps B_bar = 0.25 -> FoS = 1.63 >= 1.50.
    let flip = evaluate_gb42_tsf_bbar_raise(&TsfBbarRaiseInput::gb42_slowed_raise_flip())
        .expect("GB-42 flip");
    assert_close(flip.undrained_fos, 1.626, 0.01, "GB-42 flip FoS");
    assert_eq!(flip.tarp_state, TsfBbarTarpState::NotTriggered);
    assert!(!flip.geotechnical_signoff);

    // G-FREE-2: stale or missing piezometer telemetry refuses with FMINE-REF-404 (never drained fallback).
    let mut stale = measured.clone();
    stale.piezometer_age_hours = 36.0;
    assert_eq!(
        evaluate_gb42_tsf_bbar_raise(&stale).unwrap_err().code,
        RefusalCode::StaleTsfInstrumentation404.as_str()
    );
    let mut missing = measured;
    missing.measured_b_bar = None;
    assert_eq!(
        evaluate_gb42_tsf_bbar_raise(&missing).unwrap_err().code,
        RefusalCode::StaleTsfInstrumentation404.as_str()
    );

    // G-FREE-11: Veladero flasked mercury (E285) omitted from closure plan -> FMINE-REF-201 refusal.
    let inventory = vec![
        ClosureInventoryNode {
            node_id: "VEL-VLF-PAD-01".to_string(),
            kind: ClosureInventoryKind::EngineeredStructure,
            substance_or_structure: "Valley-leach facility embankment & cover".to_string(),
            source_citation: "Veladero_TR_2025:E280".to_string(),
        },
        ClosureInventoryNode {
            node_id: "VEL-HG-FLASKS-01".to_string(),
            kind: ClosureInventoryKind::HazardousByproduct,
            substance_or_structure: "Stored flasked elemental mercury".to_string(),
            source_citation: "Veladero_TR_2025:E285".to_string(),
        },
    ];
    let partial_aro = vec![ClosureActivityLine {
        line_id: "ARO-VEL-001".to_string(),
        covered_node_id: "VEL-VLF-PAD-01".to_string(),
        activity_description: "VLF rinsing, regrading and soil cover".to_string(),
    }];
    let ref_err =
        enforce_g_free_11_closure_completeness("VELADERO-SYNTH", &inventory, &partial_aro)
            .expect_err("unmapped flasked Hg must fail G-FREE-11");
    assert_eq!(ref_err.code, RefusalCode::NoClaimInDomain201.as_str());
    assert!(ref_err.what.contains("UnmappedClosureInventory"));
    assert!(ref_err.what.contains("VEL-HG-FLASKS-01"));

    // Positive control: adding an explicit ARO line for flasked Hg passes completeness check.
    let mut complete_aro = partial_aro;
    complete_aro.push(ClosureActivityLine {
        line_id: "ARO-VEL-002".to_string(),
        covered_node_id: "VEL-HG-FLASKS-01".to_string(),
        activity_description: "Stabilization and authorized final disposal of flasked Hg"
            .to_string(),
    });
    let receipt =
        enforce_g_free_11_closure_completeness("VELADERO-SYNTH", &inventory, &complete_aro)
            .expect("mapped inventory passes G-FREE-11");
    assert_eq!(receipt.mapped_node_count, 2);
    assert!(!receipt.regulatory_compliance_claim);
    assert!(!receipt.geotechnical_signoff);
}

#[test]
fn test_bd246_gb43_g_must_6_ccv_anti_goodhart_audit_and_verdict_register() {
    // GB-43 suppressed campaign: n = 300, X = 0 vs audit m = 30, k = 3.
    let suppressed = CcvAuditInput::gb43_suppressed_campaign();
    let rpt = evaluate_gb43_g_must_6_ccv_audit(&suppressed).expect("GB-43 suppressed");
    assert_close(rpt.audit_mle_p, 0.10, 1e-12, "GB-43 audit MLE");
    assert_close(rpt.jeffreys_ci_lo, 0.0369, 1e-3, "GB-43 Jeffreys 90% lo");
    assert_close(rpt.jeffreys_ci_hi, 0.2171, 1e-3, "GB-43 Jeffreys 90% hi");
    assert!(
        rpt.p_zero_at_lower_bound > 1.0e-5 && rpt.p_zero_at_lower_bound < 1.5e-5,
        "P(X=0 | p_lo) expected ~1.2e-5; got {:.3e}",
        rpt.p_zero_at_lower_bound
    );
    assert!(
        rpt.p_zero_at_mle > 1.5e-14 && rpt.p_zero_at_mle < 2.2e-14,
        "P(X=0 | p_hat=10%) expected ~1.9e-14; got {:.3e}",
        rpt.p_zero_at_mle
    );
    assert!(
        rpt.e_value_conservative > 2.4e4 && rpt.e_value_conservative < 3.0e4,
        "conservative E expected ~2.7e4 >> 20; got {:.3e}",
        rpt.e_value_conservative
    );
    assert_close(
        rpt.qp_upper_95,
        0.00994,
        2e-4,
        "GB-43 95% upper bound on qp",
    );
    assert!(rpt.q_upper_at_mle.unwrap() < 0.10);
    assert!(rpt.q_upper_at_lower_bound.unwrap() < 0.27);
    assert_eq!(
        rpt.evidence_state,
        CcvEvidenceState::Conflicted(SuppressionAlarm::TickAndFlickSuppressionAlarm)
    );
    assert!(
        !rpt.verified_current,
        "G-MUST-6 must NEVER emit verified-current"
    );
    assert!(!rpt.regulatory_compliance_claim);
    let case = rpt.investigation_case.expect("must open InvestigationCase");
    assert!(case.case_id.starts_with("INV-CCV-"));
    assert!(case.reasons.len() >= 2);

    // GB-43 flip: m = 50, k = 0 audit + healthy entropy + valid timestamps -> Corroborated.
    let flip_in = CcvAuditInput::gb43_corroborated_flip();
    let flip = evaluate_gb43_g_must_6_ccv_audit(&flip_in).expect("GB-43 flip");
    assert_eq!(flip.evidence_state, CcvEvidenceState::Corroborated);
    assert!(flip.investigation_case.is_none());
    assert!(flip.p_zero_at_lower_bound > flip_in.alpha);
    assert!(flip.e_value_conservative < flip.ville_threshold);

    // Entropy collapse alone triggers G-MUST-6 even when audit finds k = 0.
    let mut collapsed = flip_in;
    collapsed.answer_signature_counts = vec![300];
    let ent_rpt = evaluate_gb43_g_must_6_ccv_audit(&collapsed).expect("entropy collapse");
    assert_eq!(ent_rpt.answer_entropy_bits, 0.0);
    assert_eq!(
        ent_rpt.evidence_state,
        CcvEvidenceState::Conflicted(SuppressionAlarm::TickAndFlickSuppressionAlarm)
    );
    assert!(ent_rpt.investigation_case.is_some());

    // B6 Brenner Verdict Register completeness: 17 hypotheses across B6-SQ1..B6-SQ4.
    assert_eq!(B6_VERDICT_REGISTER.len(), 17);
    let killed = B6_VERDICT_REGISTER
        .iter()
        .filter(|r| r.verdict == BrennerVerdict::Kill)
        .count();
    let adopted = B6_VERDICT_REGISTER
        .iter()
        .filter(|r| r.verdict == BrennerVerdict::SurviveAdopted)
        .count();
    let merged = B6_VERDICT_REGISTER
        .iter()
        .filter(|r| r.verdict == BrennerVerdict::SurviveMerged)
        .count();
    assert_eq!(killed, 8);
    assert_eq!(adopted, 4);
    assert_eq!(merged, 4);
}
