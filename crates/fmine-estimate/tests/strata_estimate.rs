#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Layer-E verification of Strata `fmine-estimate` (`BD-268` `GATE-STRATA-G3`, `BD-269`
//! `GATE-STRATA-G5`, `INV-002`, `INV-006`, `INV-016`, plan §13.11–13.12).

use fmine_belief::projection::{
    BeliefStaleness, ClassificationBlockMetric, ClassificationSupportInput, GridFrameId,
    RealizationBlockSample, TonnageGradeInput,
};
use fmine_belief::spec::{
    AssayCutCandidate, AttributeSpec, BeliefAdditivity, BeliefSpecInput, CensoredHandling,
    EvidenceCut,
};
use fmine_claim::SpatialSupport;
use fmine_estimate::calibration::{
    GateStrataG3Input, GateStrataG3Verdict, PanelIntervalCheck, evaluate_gate_strata_g3,
};
use fmine_estimate::certificate::{ReplayVerificationInput, SnapshotTriple, verify_qp_replay};
use fmine_estimate::runner::{EstimationRunInput, execute_estimation_run};
use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_time::{Anchor, QuadTemporalStamp, RecordTime, TimeEvidence, ValidTime};
use fmine_units::{Grade, MassFraction, Qty};

fn sample_run_input(t0: i64, cutoff_ns: i64, assay_avail_ns: i64) -> EstimationRunInput {
    let smu = SpatialSupport::SmuBlock {
        dx_cm: 1_000,
        dy_cm: 1_000,
        dz_cm: 1_000,
    };
    let frame = GridFrameId("MINE-LOCAL-UTM".to_string());
    EstimationRunInput {
        run_id: "EST-2026Q4-MAIN".to_string(),
        snapshot: SnapshotTriple {
            data_cut_digest_hex: "11".repeat(32),
            code_rev: "c1fa99a5".to_string(),
            seed_root: 0x57A7_2026,
        },
        belief_spec: BeliefSpecInput {
            domain_id: "DOM-MAIN-AU".to_string(),
            cut: EvidenceCut {
                anchor: Anchor::new([("CELL-ASSAY", 100)]).expect("anchor"),
                valid_time: ValidTime::new(t0, t0 + 86_400_000_000_000).expect("valid"),
                availability_cutoff_ns: cutoff_ns,
                qaqc_policy_hex: "bb".repeat(32),
                exclusion_ids: vec![],
            },
            seed_root: 0x57A7_2026,
            structural_model_ref: "L1-MAIN-V4".to_string(),
            attributes: vec![AttributeSpec {
                attr_id: "Au".to_string(),
                unit_id: "g/t".to_string(),
                measurand_id: "fire_assay_au".to_string(),
                additivity: BeliefAdditivity::MassWeighted,
                censored_handling: CensoredHandling::CensoredLikelihoodModel,
            }],
        },
        assay_candidates: vec![AssayCutCandidate {
            sample_id: "DDH-101-A".to_string(),
            stamp: QuadTemporalStamp::new(
                ValidTime::new(t0, t0 + 1_000).expect("v"),
                t0 + 2_000,
                assay_avail_ns,
                RecordTime::new(
                    "CELL-ASSAY",
                    1,
                    assay_avail_ns + 500,
                    TimeEvidence::HostSynced,
                ),
            )
            .expect("stamp"),
        }],
        tonnage_grade_input: TonnageGradeInput {
            region_id: "MAIN-OREBODY".to_string(),
            expected_support: smu,
            expected_grid_frame: frame.clone(),
            staleness: BeliefStaleness::Fresh,
            realizations: vec![
                vec![RealizationBlockSample {
                    block_id: "B-1".to_string(),
                    support: smu,
                    grid_frame: frame.clone(),
                    dry_tonnes: Qty::new(2_700.0),
                    grade_gpt: Grade::from_g_per_t(3.5),
                }],
                vec![RealizationBlockSample {
                    block_id: "B-1".to_string(),
                    support: smu,
                    grid_frame: frame,
                    dry_tonnes: Qty::new(2_700.0),
                    grade_gpt: Grade::from_g_per_t(3.9),
                }],
            ],
            cutoffs_gpt: vec![Grade::from_g_per_t(1.0), Grade::from_g_per_t(2.5)],
            // Caller tries to self-assert calibrated = true; runner MUST override via G3!
            calibrated: true,
        },
        classification_input: Some(ClassificationSupportInput {
            domain_id: "DOM-MAIN-AU".to_string(),
            max_range_multiple: Qty::new(1.5),
            blocks: vec![ClassificationBlockMetric {
                block_id: "B-1".to_string(),
                kriging_efficiency: Qty::new(0.78),
                slope_of_regression: Qty::new(0.91),
                drill_spacing_over_range: Qty::new(0.40),
                nearest_sample_over_range: Qty::new(0.50),
            }],
        }),
        calibration_gate: None,
    }
}

#[test]
fn estimation_refuses_assays_committed_after_its_evidence_cut() {
    let t0 = 1_700_000_000_000_000_000_i64;
    let mut input = sample_run_input(t0, t0 + 20_000, t0 + 10_000);
    input.assay_candidates[0].stamp = QuadTemporalStamp::new(
        ValidTime::new(t0, t0 + 1_000).expect("physical support"),
        t0 + 2_000,
        t0 + 10_000,
        RecordTime::new("CELL-ASSAY", 101, t0 + 10_500, TimeEvidence::HostSynced),
    )
    .expect("available assay in a later commit");
    let refusal = execute_estimation_run(&input)
        .expect_err("an available assay beyond the record cut must not enter a certificate");
    assert_eq!(refusal.code, RefusalCode::StaleAnchor502.as_str());
}

#[test]
fn estimation_refuses_assays_outside_its_physical_cut() {
    let t0 = 1_700_000_000_000_000_000_i64;
    let mut input = sample_run_input(t0, t0 + 20_000, t0 + 10_000);
    input.belief_spec.cut.valid_time = ValidTime::new(t0 + 1_000, t0 + 5_000).expect("cut");
    let refusal = execute_estimation_run(&input)
        .expect_err("adjacent half-open physical supports must not enter a certificate");
    assert_eq!(refusal.code, RefusalCode::SupportMismatch102.as_str());
}

#[test]
fn estimation_checks_each_cells_anchor_and_inclusive_availability_boundary() {
    let t0 = 1_700_000_000_000_000_000_i64;
    let mut input = sample_run_input(t0, t0 + 20_000, t0 + 20_000);
    input.belief_spec.cut.anchor =
        Anchor::new([("CELL-ASSAY", 100), ("CELL-LAB-B", 7)]).expect("two cells");
    let second_stamp = |seq| {
        QuadTemporalStamp::new(
            ValidTime::instant(t0),
            t0 + 2_000,
            t0 + 20_000,
            RecordTime::new("CELL-LAB-B", seq, t0 + 21_000, TimeEvidence::HostSynced),
        )
        .expect("stamp")
    };
    input.assay_candidates.push(AssayCutCandidate {
        sample_id: "DDH-202-B".to_string(),
        stamp: second_stamp(7),
    });
    let admitted = execute_estimation_run(&input).expect("equality at both cut boundaries");
    assert_eq!(admitted.certificate.admitted_assay_count, 2);

    input.assay_candidates[1].stamp = second_stamp(8);
    let refusal = execute_estimation_run(&input)
        .expect_err("CELL-ASSAY mark 100 must not admit CELL-LAB-B commit 8 at mark 7");
    assert_eq!(refusal.code, RefusalCode::StaleAnchor502.as_str());
    assert!(refusal.what.contains("CELL-LAB-B:8"));

    input.assay_candidates[1].stamp = second_stamp(7);
    input.belief_spec.cut.anchor = Anchor::new([("CELL-ASSAY", 100)]).expect("one cell");
    let refusal = execute_estimation_run(&input)
        .expect_err("a missing cell must be reported as not observable");
    assert_eq!(refusal.code, RefusalCode::NotObservable202.as_str());
}

#[test]
fn estimation_certificate_binds_canonical_per_cell_anchor() {
    let t0 = 1_700_000_000_000_000_000_i64;
    let mut input = sample_run_input(t0, t0 + 20_000, t0 + 10_000);
    input.belief_spec.cut.anchor =
        Anchor::new([("CELL-ASSAY", 100), ("CELL-LAB-B", 7)]).expect("anchor");
    let original = execute_estimation_run(&input).expect("original");
    input.belief_spec.cut.anchor =
        Anchor::new([("CELL-LAB-B", 7), ("CELL-ASSAY", 100)]).expect("permuted anchor");
    assert_eq!(
        original,
        execute_estimation_run(&input).expect("permutation")
    );

    for anchor in [
        Anchor::new([("CELL-ASSAY", 99), ("CELL-LAB-B", 7)]).expect("earlier mark"),
        Anchor::new([("CELL-ASSAY", 100), ("CELL-LAB-C", 7)]).expect("different cell"),
        Anchor::new([("CELL-ASSAY", 100)]).expect("fewer cells"),
    ] {
        input.belief_spec.cut.anchor = anchor;
        let changed = execute_estimation_run(&input).expect("still admits the assay");
        assert_ne!(
            original.belief_spec_digest_hex,
            changed.belief_spec_digest_hex
        );
        assert_ne!(
            original.certificate.certificate_digest_hex,
            changed.certificate.certificate_digest_hex
        );
    }
}

#[test]
fn test_bd268_gate_strata_g3_calibration_pass_and_uncalibrated_fallback() {
    // 1. 50 synthetic panels, 40/50 = 0.80 covered in [0.72, 0.88], F2 recovery err = 0.008 <= 0.02,
    //    post-12p resource bias = 0.012 < 0.02 -> GATE-STRATA-G3 PASS!
    let mut panels_ok = Vec::with_capacity(50);
    for i in 0..50 {
        let covered = i < 40;
        panels_ok.push(PanelIntervalCheck {
            panel_id: format!("P-{i:02}"),
            true_metal_oz: Qty::new(if covered { 1_000.0 } else { 1_300.0 }),
            interval_p10_oz: Qty::new(850.0),
            interval_p90_oz: Qty::new(1_150.0),
        });
    }
    let g3_ok = evaluate_gate_strata_g3(&GateStrataG3Input {
        benchmark_id: "SYNTH-PORPHYRY-G3".to_string(),
        panels: panels_ok,
        injected_f2_bias: Qty::new(0.05),
        recovered_f2_bias: Qty::new(0.042),
        post_12_period_residual_resource_bias: Qty::new(0.012),
    })
    .expect("G3 passes");
    assert_eq!(g3_ok.verdict, GateStrataG3Verdict::Passed);
    assert_eq!(
        g3_ok.resulting_evidence_class,
        EvidenceClass::ModelledCalibrated
    );
    assert!(g3_ok.probabilistic_management_claims_allowed);
    assert!(!g3_ok.reserve_disclosure_claim);

    // 2. Under-dispersed ensemble (25/50 = 0.50 coverage < 0.72) -> FallbackUncalibratedDeclaredOkOnly!
    let mut panels_bad = Vec::with_capacity(50);
    for i in 0..50 {
        panels_bad.push(PanelIntervalCheck {
            panel_id: format!("P-{i:02}"),
            true_metal_oz: Qty::new(if i < 25 { 1_000.0 } else { 1_400.0 }),
            interval_p10_oz: Qty::new(950.0),
            interval_p90_oz: Qty::new(1_050.0),
        });
    }
    let g3_fail = evaluate_gate_strata_g3(&GateStrataG3Input {
        benchmark_id: "SYNTH-UNDERDISPERSED".to_string(),
        panels: panels_bad,
        injected_f2_bias: Qty::new(0.05),
        recovered_f2_bias: Qty::new(0.048),
        post_12_period_residual_resource_bias: Qty::new(0.010),
    })
    .expect("G3 fails honestly");
    assert_eq!(
        g3_fail.verdict,
        GateStrataG3Verdict::FallbackUncalibratedDeclaredOkOnly
    );
    assert_eq!(
        g3_fail.resulting_evidence_class,
        EvidenceClass::ModelledUncalibrated
    );
    assert!(!g3_fail.probabilistic_management_claims_allowed);

    // 3. Fewer than 50 panels refused with OutsidePhysicalDomain109.
    let small_err = evaluate_gate_strata_g3(&GateStrataG3Input {
        benchmark_id: "TOO-FEW".to_string(),
        panels: vec![PanelIntervalCheck {
            panel_id: "P-0".to_string(),
            true_metal_oz: Qty::new(100.0),
            interval_p10_oz: Qty::new(80.0),
            interval_p90_oz: Qty::new(120.0),
        }],
        injected_f2_bias: Qty::new(0.05),
        recovered_f2_bias: Qty::new(0.05),
        post_12_period_residual_resource_bias: Qty::new(0.0),
    })
    .expect_err("< 50 panels must refuse");
    assert_eq!(
        small_err.code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    // Duplicate panel_id inflation must refuse (cannot inflate 50 panels via repeated IDs).
    let dup_panels: Vec<PanelIntervalCheck> = (0..50)
        .map(|_| PanelIntervalCheck {
            panel_id: "DUP-PANEL".to_string(),
            true_metal_oz: Qty::new(100.0),
            interval_p10_oz: Qty::new(80.0),
            interval_p90_oz: Qty::new(120.0),
        })
        .collect();
    let dup_err = evaluate_gate_strata_g3(&GateStrataG3Input {
        benchmark_id: "DUP-IDS".to_string(),
        panels: dup_panels,
        injected_f2_bias: Qty::new(0.05),
        recovered_f2_bias: Qty::new(0.05),
        post_12_period_residual_resource_bias: Qty::new(0.0),
    })
    .expect_err("duplicate panel IDs must refuse");
    assert_eq!(dup_err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
}

#[test]
fn test_bd269_gate_strata_g5_qp_replay_anti_laundering_and_inv_016_lookahead() {
    let t0 = 1_700_000_000_000_000_000_i64;
    let base_in = sample_run_input(t0, t0 + 20_000, t0 + 10_000);

    // 1. Without a passing G3 report, runner overrides caller's `calibrated: true` -> ModelledUncalibrated!
    let run1 = execute_estimation_run(&base_in).expect("run 1");
    let run2 = execute_estimation_run(&base_in).expect("run 2");
    assert!(!run1.calibrated_by_g3);
    assert_eq!(
        run1.certificate.evidence_class,
        EvidenceClass::ModelledUncalibrated
    );
    assert_eq!(
        run1.certificate.tonnage_grade.evidence_class,
        EvidenceClass::ModelledUncalibrated
    );
    assert!(!run1.certificate.reserve_disclosure_claim);

    // 1b. A forged GateStrataG3Report (spoofed digest / verdict) must NOT launder ModelledCalibrated!
    let mut forged_in = base_in.clone();
    forged_in.calibration_gate = Some(fmine_estimate::calibration::GateStrataG3Report {
        benchmark_id: "FORGED".to_string(),
        panel_count: 50,
        covered_panel_count: 40,
        empirical_80pct_coverage: MassFraction::new(0.80).expect("valid fraction"),
        coverage_within_target_band: true,
        f2_bias_recovery_error: Qty::new(0.0),
        f2_bias_check_passed: true,
        resource_bias_check_passed: true,
        verdict: GateStrataG3Verdict::Passed,
        resulting_evidence_class: EvidenceClass::ModelledCalibrated,
        probabilistic_management_claims_allowed: true,
        digest_hex: "00".repeat(32), // forged digest!
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    });
    let forged_run = execute_estimation_run(&forged_in).expect("forged run downgrades");
    assert!(!forged_run.calibrated_by_g3);
    assert_eq!(
        forged_run.certificate.evidence_class,
        EvidenceClass::ModelledUncalibrated
    );

    // 2. GATE-STRATA-G5 independent QP replay matches bit-identically.
    let replay_ok = verify_qp_replay(&ReplayVerificationInput {
        original: run1.certificate.clone(),
        replayed: run2.certificate,
    })
    .expect("QP replay passes");
    assert!(replay_ok.snapshot_matches);
    assert!(replay_ok.digest_matches);

    // 3. Tampered digest refused with FMINE-REF-502.
    let mut tampered = run1.certificate.clone();
    tampered.certificate_digest_hex = "ff".repeat(32);
    let tamper_err = verify_qp_replay(&ReplayVerificationInput {
        original: run1.certificate.clone(),
        replayed: tampered,
    })
    .expect_err("tampered replay must refuse FMINE-REF-502");
    assert_eq!(tamper_err.code, RefusalCode::StaleAnchor502.as_str());

    // 3b. Silent field tampering in `replayed` (keeping old digest string) must ALSO refuse FMINE-REF-502!
    let mut field_tampered = run1.certificate.clone();
    field_tampered.admitted_assay_count += 1;
    let field_err = verify_qp_replay(&ReplayVerificationInput {
        original: run1.certificate,
        replayed: field_tampered,
    })
    .expect_err("mutated replayed payload with unchanged digest string must refuse FMINE-REF-502");
    assert_eq!(field_err.code, RefusalCode::StaleAnchor502.as_str());

    // 4. INV-016 lookahead assay refused with FMINE-REF-108 before projection runs.
    let lookahead_in = sample_run_input(t0, t0 + 20_000, t0 + 50_000);
    let look_err = execute_estimation_run(&lookahead_in)
        .expect_err("lookahead assay must refuse FMINE-REF-108");
    assert_eq!(look_err.code, RefusalCode::AssayLookahead108.as_str());
}
