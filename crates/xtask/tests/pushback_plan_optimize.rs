//! Cross-crate integration tests wiring `fmine-plan::blend` (`K3`, `BD-306`/`BD-319`, plan §15.6)
//! directly into `fmine-optimize::toposort::plan_blend` (`E`, `BD-250`/`BD-253`, plan §15.4) and
//! `FMT-PCERT-1` `PlanCertificate` sealing.

use fmine_core::plan_cert::{PlanCalibrationStatus, PlanCertificate, PlanHorizon};
use fmine_evidence::RefusalCode;
use fmine_optimize::cutoff::refractory::BlendWindowForm as CertBlendWindowForm;
use fmine_optimize::plan_cert::{PlanCertMetadata, blend_window_form_of};
use fmine_optimize::toposort::plan_blend::{
    BlendBlock, BlendScheduleRequest, solve_and_certify_blend_schedule,
};
use fmine_plan::blend::{
    DeleteriousAttributes, DilutionMixInput, ElementWindowSpec,
    apply_dilution_preserving_attributes,
};
use fmine_units::{Dry, Mass, Qty};

fn default_meta(plan_id: &str) -> PlanCertMetadata {
    PlanCertMetadata {
        plan_id: plan_id.to_string(),
        horizon: PlanHorizon::Tactical,
        code_revision: "wave16-pushback-blend".to_string(),
        opt_set_id: "carlin-goldstrike-roaster-v1".to_string(),
        currency_code: "USD".to_string(),
        value_scale_denominator: 1,
        saa: None,
        vss: None,
        calibration: PlanCalibrationStatus::Uncalibrated,
        inputs: Vec::new(),
        extra_refusal_codes: Vec::new(),
    }
}

#[test]
fn test_pushback_carlin_two_sided_blend_schedule_with_dilution_and_pcert_sealing() {
    // 1. Apply attribute-carrying dilution (TRUG/Carlin BD-306) to a donor block before scheduling.
    let diluted_donor = apply_dilution_preserving_attributes(&DilutionMixInput {
        parcel_id: "BLK-0-DONOR".to_string(),
        ore_tonnes: Qty::<Mass, Dry>::new(900.0),
        ore_au_gpt: Qty::new(6.2),
        ore_attrs: DeleteriousAttributes {
            sulfide_sulfur_pct: Qty::new(1.0),
            co3_pct: Qty::new(17.5),
            tcm_pct: Qty::new(1.0),
            arsenic_ppm: Qty::new(900.0),
            mercury_ppm: Qty::new(8.0),
            preg_rob_index: Qty::new(5.0),
        },
        dilution_tonnes: Qty::<Mass, Dry>::new(100.0),
        dilution_au_gpt: Qty::new(0.2),
        dilution_attrs: DeleteriousAttributes {
            sulfide_sulfur_pct: Qty::new(1.0),
            co3_pct: Qty::new(22.5), // high-carbonate wallrock dilution shifts CO3 up to 18.0%
            tcm_pct: Qty::new(1.0),
            arsenic_ppm: Qty::new(900.0),
            mercury_ppm: Qty::new(8.0),
            preg_rob_index: Qty::new(5.0),
        },
    })
    .unwrap();
    assert!((diluted_donor.total_tonnes.value() - 1_000.0).abs() < 1e-9);
    assert!((diluted_donor.diluted_attrs.co3_pct.value() - 18.0).abs() < 1e-9);

    // 2. Construct a 3-block precedence DAG over 2 periods under Carlin Goldstrike Roaster windows:
    //    - Block 0 (overlying carbonate-rich donor): individually within all 4 Goldstrike windows.
    //    - Block 1 (high-value refractory borrower, requires Block 0): individually BREACHES
    //      SS (2.0% > 1.8%), CO3 (12.5% < 14.0%), and As (2000 > 1800 ppm), so it can ONLY be
    //      mined in the same period when blended with Block 0 (blended SS=1.5%, CO3=15.25%,
    //      TCM=1.0%, As=1450 ppm -> all 4 Goldstrike windows satisfied!).
    //    - Block 2 (period-1 clean refractory block, requires Block 0): fits period 1 tonnage cap.
    let blocks = vec![
        BlendBlock {
            block_id: diluted_donor.parcel_id.clone(),
            value: 40_000,
            tonnes: diluted_donor.total_tonnes,
            attrs: diluted_donor.diluted_attrs,
        },
        BlendBlock {
            block_id: "BLK-1-BORROWER".to_string(),
            value: 150_000,
            tonnes: Qty::<Mass, Dry>::new(1_000.0),
            attrs: DeleteriousAttributes {
                sulfide_sulfur_pct: Qty::new(2.0), // > 1.8% alone; 1.5% with BLK-0
                co3_pct: Qty::new(12.5),           // < 14.0% alone; 15.25% with BLK-0
                tcm_pct: Qty::new(1.0),            // in [0.8, 1.2]
                arsenic_ppm: Qty::new(2_000.0),    // > 1800 alone; 1450 with BLK-0
                mercury_ppm: Qty::new(12.0),
                preg_rob_index: Qty::new(8.0),
            },
        },
        BlendBlock {
            block_id: "BLK-2-PERIOD1".to_string(),
            value: 80_000,
            tonnes: Qty::<Mass, Dry>::new(1_000.0),
            attrs: DeleteriousAttributes {
                sulfide_sulfur_pct: Qty::new(1.3),
                co3_pct: Qty::new(15.5),
                tcm_pct: Qty::new(0.95),
                arsenic_ppm: Qty::new(1_100.0),
                mercury_ppm: Qty::new(10.0),
                preg_rob_index: Qty::new(4.0),
            },
        },
    ];

    let req = BlendScheduleRequest {
        circuit_id: "carlin_goldstrike_roaster".to_string(),
        periods: 2,
        blocks,
        requires: vec![(1, 0), (2, 0)],
        period_tonnage_caps: vec![
            Qty::<Mass, Dry>::new(2_000.0),
            Qty::<Mass, Dry>::new(2_000.0),
        ],
        windows: ElementWindowSpec::carlin_goldstrike_roaster_windows(),
        discount_rate_scaled: 1_000, // 10%
        discount_rate_scale: 10_000,
        tonnage_scale: 1_000,
        blend_scale: 10_000,
        search_rounds: 20,
        lagrangian_steps: 64,
    };

    let outcome = solve_and_certify_blend_schedule(&req, &default_meta("PLAN-CARLIN-001")).unwrap();

    // All 3 blocks mined: BLK-0 + BLK-1 blended in period 0 (2,000 t cap), BLK-2 in period 1.
    assert!(outcome.check.feasible());
    assert_eq!(outcome.check.mined, 3);
    assert_eq!(outcome.schedule, vec![Some(0), Some(0), Some(1)]);
    assert!(outcome.discounted_value > 0);
    assert!(outcome.lagrangian.bound >= outcome.discounted_value);

    // Every non-empty period independently verified by fmine-plan::blend::evaluate_two_sided_blend_window.
    assert_eq!(outcome.period_blends.len(), 2);
    for pb in &outcome.period_blends {
        assert!(pb.report.all_windows_satisfied);
        assert!(!pb.report.reserve_disclosure_claim);
        assert!(!pb.report.execution_authorized);
        assert!(!pb.report.regulatory_compliance_claim);
    }

    // Sealed FMT-PCERT-1 PlanCertificate verifies offline and carries BlendWindowForm::ScheduleCap.
    outcome.certificate.verify().unwrap();
    let cert_bytes = outcome.certificate.to_bytes().unwrap();
    let cert_rt = PlanCertificate::from_bytes(&cert_bytes).unwrap();
    assert_eq!(cert_rt, outcome.certificate);
    assert_eq!(
        blend_window_form_of(&cert_rt),
        Some(CertBlendWindowForm::ScheduleCap)
    );
    assert!(!cert_rt.reserve_disclosure_claim);
    assert!(!cert_rt.execution_authorized);
    assert!(!cert_rt.geotechnical_signoff);
    assert!(!cert_rt.regulatory_compliance_claim);
}

#[test]
fn test_pushback_blend_never_mines_unblendable_breaching_blocks_and_refuses_bad_windows() {
    // Only breaching blocks available (SS = 2.5% > 1.8% Goldstrike cap): must mine 0 blocks rather
    // than silently violating the stoichiometric window.
    let breaching_block = BlendBlock {
        block_id: "BLK-BREACH".to_string(),
        value: 500_000,
        tonnes: Qty::<Mass, Dry>::new(1_000.0),
        attrs: DeleteriousAttributes {
            sulfide_sulfur_pct: Qty::new(2.5), // breaches max 1.8%
            co3_pct: Qty::new(15.0),
            tcm_pct: Qty::new(1.0),
            arsenic_ppm: Qty::new(1_000.0),
            mercury_ppm: Qty::new(5.0),
            preg_rob_index: Qty::new(2.0),
        },
    };
    let req = BlendScheduleRequest {
        circuit_id: "carlin_goldstrike_roaster".to_string(),
        periods: 1,
        blocks: vec![breaching_block.clone()],
        requires: Vec::new(),
        period_tonnage_caps: vec![Qty::<Mass, Dry>::new(2_000.0)],
        windows: ElementWindowSpec::carlin_goldstrike_roaster_windows(),
        discount_rate_scaled: 1_000,
        discount_rate_scale: 10_000,
        tonnage_scale: 1_000,
        blend_scale: 10_000,
        search_rounds: 10,
        lagrangian_steps: 32,
    };
    let outcome = solve_and_certify_blend_schedule(&req, &default_meta("PLAN-BREACH-001")).unwrap();
    assert!(outcome.check.feasible());
    assert_eq!(outcome.check.mined, 0);
    assert_eq!(outcome.discounted_value, 0);
    assert!(outcome.period_blends.is_empty());
    outcome.certificate.verify().unwrap();

    // Inverted window (min > max) refuses with FMINE-REF-109.
    let mut bad_req = req;
    bad_req.windows = vec![ElementWindowSpec {
        element: "SS".to_string(),
        unit: "wt%".to_string(),
        min_inclusive: Some(Qty::new(2.0)),
        max_inclusive: Some(Qty::new(1.0)),
    }];
    let err = solve_and_certify_blend_schedule(&bad_req, &default_meta("PLAN-BAD")).unwrap_err();
    assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.spec().code);
}
