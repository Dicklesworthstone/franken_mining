//! Known-answer, drift-monitor, check-in/check-out MCF, and refusal tests for AMIRA P754
//! sampler bias & precision models (`BD-178`, plan §17.5; E210, E239, C3 §3.12).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fmine_core::det;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::RefusalCode;
use fmine_plant::measurements::sampler::{
    DriftCheckObservation, McfCheckInOutInput, P754CoverageFactor, P754TrainingStatus,
    PlantCapacityRecord, PrecisionComponent, SamplerBiasPair, SamplerBiasTestRequest,
    SamplerDriftRequest, StreamPrecisionSpec, evaluate_mcf_check_in_out,
    evaluate_paired_sampler_bias, evaluate_stream_precision, run_sampler_drift_monitor,
};
use fmine_units::Qty;

#[test]
fn test_p754_stream_precision_known_answer_variance_shares_and_voi_flag() {
    // Exact Pythagorean quadruple: (0.003, 0.004, 0.0, 0.0) -> combined SD = 0.005 ->
    // 2-sigma achieved precision = 0.010 (1.0%), vs policy target 0.015 (1.5%) -> MEETS TARGET.
    let clean = evaluate_stream_precision(&StreamPrecisionSpec {
        stream_id: "plant-feed-au".into(),
        measurand: "Au_dry".into(),
        mass_rel_sd: Qty::new(0.003),
        sampling_rel_sd: Qty::new(0.004),
        prep_rel_sd: Qty::new(0.0),
        analytical_rel_sd: Qty::new(0.0),
        target_rel_precision: Qty::new(0.015),
        coverage_factor: P754CoverageFactor::TwoSigma,
    })
    .unwrap();
    assert!((clean.combined_rel_sd.value() - 0.005).abs() < 1e-15);
    assert!((clean.achieved_rel_precision.value() - 0.010).abs() < 1e-15);
    assert!(clean.meets_target);
    assert_eq!(clean.precision_gap.value(), 0.0);
    assert!(!clean.voi_candidate);
    assert!((clean.mass_variance_share.value() - 0.36).abs() < 1e-12);
    assert!((clean.sampling_variance_share.value() - 0.64).abs() < 1e-12);
    assert_eq!(clean.dominant_component, PrecisionComponent::Sampling);

    // Coarse-gold head sampler exceeding 2% target: (0.005, 0.018, 0.006, 0.004) ->
    // var = 2.5e-5 + 32.4e-5 + 3.6e-5 + 1.6e-5 = 40.1e-5, SD = sqrt(4.01e-4) ≈ 0.02002498 ->
    // 2-sigma ≈ 4.005% > 2.0% target -> flags VOI upgrade candidate!
    let coarse = evaluate_stream_precision(&StreamPrecisionSpec {
        stream_id: "gravity-head-au".into(),
        measurand: "Au_dry".into(),
        mass_rel_sd: Qty::new(0.005),
        sampling_rel_sd: Qty::new(0.018),
        prep_rel_sd: Qty::new(0.006),
        analytical_rel_sd: Qty::new(0.004),
        target_rel_precision: Qty::new(0.02),
        coverage_factor: P754CoverageFactor::TwoSigma,
    })
    .unwrap();
    assert!(!coarse.meets_target);
    assert!(coarse.voi_candidate);
    assert!((coarse.achieved_rel_precision.value() - 2.0 * det::sqrt(4.01e-4)).abs() < 1e-14);
    assert!(
        (coarse.precision_gap.value() - (coarse.achieved_rel_precision.value() - 0.02)).abs()
            < 1e-14
    );
    assert_eq!(coarse.dominant_component, PrecisionComponent::Sampling);
    let share_sum = coarse.mass_variance_share.value()
        + coarse.sampling_variance_share.value()
        + coarse.prep_variance_share.value()
        + coarse.analytical_variance_share.value();
    assert!((share_sum - 1.0).abs() < 1e-14);
}

#[test]
fn test_paired_sampler_bias_known_answer_detects_5pct_bias_and_clears_unbiased() {
    // Routine cutter biased by +5% relative to stopped-belt reference across 12 pairs.
    let diffs = [
        0.042, 0.058, 0.049, 0.053, 0.046, 0.055, 0.051, 0.047, 0.054, 0.048, 0.052, 0.045,
    ];
    let pairs: Vec<SamplerBiasPair> = diffs
        .iter()
        .enumerate()
        .map(|(i, &d)| SamplerBiasPair {
            pair_id: format!("cut-{i:02}"),
            routine_value: Qty::new(2.0 * (1.0 + d)),
            reference_value: Qty::new(2.0),
        })
        .collect();
    let biased = evaluate_paired_sampler_bias(&SamplerBiasTestRequest {
        sampler_id: "primary-feed-cutter".into(),
        measurand: "Au_g_per_t".into(),
        alpha: Qty::new(0.05),
        pairs,
    })
    .unwrap();
    assert!((biased.mean_rel_bias.value() - 0.05).abs() < 1e-12);
    assert!(biased.bias_detected);
    assert!(biased.opens_investigation_case);
    assert!(biased.bias_ci_lower.value() > 0.04 && biased.bias_ci_upper.value() < 0.06);

    // Zero-mean symmetric pairs -> no bias detected.
    let zero_diffs = [-0.015, 0.015, -0.008, 0.008, -0.012, 0.012, -0.005, 0.005];
    let clean_pairs: Vec<SamplerBiasPair> = zero_diffs
        .iter()
        .enumerate()
        .map(|(i, &d)| SamplerBiasPair {
            pair_id: format!("clean-{i:02}"),
            routine_value: Qty::new(100.0 * (1.0 + d)),
            reference_value: Qty::new(100.0),
        })
        .collect();
    let unbiased = evaluate_paired_sampler_bias(&SamplerBiasTestRequest {
        sampler_id: "primary-feed-cutter".into(),
        measurand: "Au_g_per_t".into(),
        alpha: Qty::new(0.05),
        pairs: clean_pairs,
    })
    .unwrap();
    assert!(unbiased.mean_rel_bias.value().abs() < 1e-14);
    assert!(!unbiased.bias_detected);
    assert!(!unbiased.opens_investigation_case);
    assert!(unbiased.bias_ci_lower.value() < 0.0 && unbiased.bias_ci_upper.value() > 0.0);
}

#[test]
fn test_sampler_eproc_drift_monitor_catches_weightometer_drift_and_stays_quiet_under_null() {
    let mut stream = PhiloxStream::new(RngKey {
        seed_root: 0x178E_9001,
        partition: 1,
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    let mut next_z = || {
        let u = ((stream.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
        det::norm_ppf(u)
    };

    // 1. Clean null run (40 periods of N(0, 1) standardized checks, alpha = 0.01 -> Ville threshold 100).
    let clean_obs: Vec<DriftCheckObservation> = (0..40)
        .map(|t| DriftCheckObservation {
            period_label: format!("shift-{t:02}"),
            observed_value: Qty::new(1000.0 + 10.0 * next_z()),
            expected_value: Qty::new(1000.0),
            expected_sd: Qty::new(10.0),
        })
        .collect();
    let null_rep = run_sampler_drift_monitor(&SamplerDriftRequest {
        instrument_id: "belt-weightometer-01".into(),
        alpha: Qty::new(0.01),
        observations: clean_obs,
    })
    .unwrap();
    assert_eq!(null_rep.total_observations, 40);
    assert_eq!(null_rep.steps.len(), 40); // zero dropped measurements!
    assert!(!null_rep.alarm_triggered);
    assert!(!null_rep.opens_investigation_case);
    assert!(null_rep.first_alarm_step.is_none());

    // 2. Planted +1.5-sigma sustained weightometer drift starting at step 10 -> MUST alarm & open InvestigationCase.
    let drift_obs: Vec<DriftCheckObservation> = (0..50)
        .map(|t| {
            let drift = if t >= 10 { 15.0 } else { 0.0 };
            DriftCheckObservation {
                period_label: format!("shift-{t:02}"),
                observed_value: Qty::new(1000.0 + drift + 10.0 * next_z()),
                expected_value: Qty::new(1000.0),
                expected_sd: Qty::new(10.0),
            }
        })
        .collect();
    let drift_rep = run_sampler_drift_monitor(&SamplerDriftRequest {
        instrument_id: "belt-weightometer-01".into(),
        alpha: Qty::new(0.01),
        observations: drift_obs,
    })
    .unwrap();
    assert_eq!(drift_rep.total_observations, 50);
    assert_eq!(drift_rep.steps.len(), 50); // every step retained, never dropped
    assert!(drift_rep.alarm_triggered);
    assert!(drift_rep.opens_investigation_case);
    assert!(drift_rep.max_wealth.value() >= 100.0);
    assert!(drift_rep.first_alarm_step.is_some_and(|s| s >= 10));
}

#[test]
fn test_mcf_check_in_out_reproduces_kibali_e210_e239_and_loulo_shared_flowmeter_warning() {
    // Kibali 2025 (FACT, E210 & E239): check-out 2.6% above check-in; design 7.2, target 8.2, peak 8.5 Mtpa.
    let kibali = evaluate_mcf_check_in_out(&McfCheckInOutInput {
        site_id: "kibali-demo".into(),
        period_label: "FY2025".into(),
        check_in_feed_metal: Qty::new(1_000_000.0),
        check_out_accounted_metal: Qty::new(1_026_000.0),
        produced_metal: Qty::new(900_000.0),
        plant_feed_flowmeter_id: "mill-belt-weightometer-A".into(),
        tonnage_mcf_flowmeter_id: "independent-dispatch-truck-scales".into(),
        capacity: PlantCapacityRecord {
            site_id: "kibali-demo".into(),
            nameplate_mtpa: Qty::new(7.2),
            demonstrated_mtpa: Qty::new(8.2),
            target_mtpa: Some(Qty::new(8.2)),
            peak_mtpa: Some(Qty::new(8.5)),
        },
        p754_training: P754TrainingStatus::FormalTrainingCompleted,
    })
    .unwrap();
    assert!((kibali.unaccounted_gain_fraction.value() - 0.026).abs() < 1e-14);
    assert!((kibali.mcf_in.value() - 0.90).abs() < 1e-14);
    assert!((kibali.mcf_out.value() - (900_000.0 / 1_026_000.0)).abs() < 1e-14);
    assert!(!kibali.shared_flowmeter_bias_blind);
    assert!(kibali.flowmeter_warning.is_none());
    assert_eq!(kibali.capacity.nameplate_mtpa.value(), 7.2);
    assert_eq!(kibali.capacity.demonstrated_mtpa.value(), 8.2);
    assert_eq!(kibali.capacity.peak_mtpa.map(Qty::value), Some(8.5));

    // Loulo pattern (plan §17.5, C3 §3.12): shared flowmeter -> bias-blindness warning;
    // P754 applied without formal training recorded neutrally as an assurance input.
    let loulo = evaluate_mcf_check_in_out(&McfCheckInOutInput {
        site_id: "loulo-demo".into(),
        period_label: "FY2025".into(),
        check_in_feed_metal: Qty::new(500_000.0),
        check_out_accounted_metal: Qty::new(500_000.0),
        produced_metal: Qty::new(465_000.0),
        plant_feed_flowmeter_id: "plant-feed-flowmeter-01".into(),
        tonnage_mcf_flowmeter_id: "plant-feed-flowmeter-01".into(),
        capacity: PlantCapacityRecord {
            site_id: "loulo-demo".into(),
            nameplate_mtpa: Qty::new(4.8),
            demonstrated_mtpa: Qty::new(5.1),
            target_mtpa: None,
            peak_mtpa: None,
        },
        p754_training: P754TrainingStatus::AppliedWithoutFormalTraining,
    })
    .unwrap();
    assert!(loulo.shared_flowmeter_bias_blind);
    assert!(
        loulo
            .flowmeter_warning
            .as_deref()
            .is_some_and(|w| w.contains("cannot detect flowmeter bias"))
    );
    assert_eq!(
        loulo.p754_training,
        P754TrainingStatus::AppliedWithoutFormalTraining
    );
}

#[test]
fn test_sampler_models_refuse_invalid_domains_and_insufficient_observations() {
    let bad_sd = evaluate_stream_precision(&StreamPrecisionSpec {
        stream_id: "s1".into(),
        measurand: "Au".into(),
        mass_rel_sd: Qty::new(-0.01),
        sampling_rel_sd: Qty::new(0.01),
        prep_rel_sd: Qty::new(0.0),
        analytical_rel_sd: Qty::new(0.0),
        target_rel_precision: Qty::new(0.02),
        coverage_factor: P754CoverageFactor::TwoSigma,
    })
    .unwrap_err();
    assert_eq!(
        bad_sd.code,
        RefusalCode::OutsidePhysicalDomain109.spec().code
    );

    let too_few_pairs = evaluate_paired_sampler_bias(&SamplerBiasTestRequest {
        sampler_id: "s1".into(),
        measurand: "Au".into(),
        alpha: Qty::new(0.05),
        pairs: vec![SamplerBiasPair {
            pair_id: "p1".into(),
            routine_value: Qty::new(1.0),
            reference_value: Qty::new(1.0),
        }],
    })
    .unwrap_err();
    assert_eq!(
        too_few_pairs.code,
        RefusalCode::NotObservable202.spec().code
    );

    let empty_drift = run_sampler_drift_monitor(&SamplerDriftRequest {
        instrument_id: "w1".into(),
        alpha: Qty::new(0.01),
        observations: vec![],
    })
    .unwrap_err();
    assert_eq!(empty_drift.code, RefusalCode::NotObservable202.spec().code);
}
