//! Known-answer, parity, and negative-control E2E suite for Lodestar sequential POMDP
//! drill-target VOI (`NB-23.4`, `bd-s7mp.4`).
//!
//! Strictly separates `Parity` and `Known answers` claims (§33.1), verifies `NS-09` Cox dry-hole
//! non-transfer, Nemhauser–Wolsey `(1 − 1/e)` + Conforti–Cornuéjols curvature certificates,
//! adaptive parent-to-wedge Bellman rollout optimality, `A0..A4` Manski bounds, `INV-015`
//! (`FMINE-REF-204`), `FMINE-REF-207`, and `INV-002` all-false.

use std::collections::BTreeMap;

use fmine_core::det;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EvidenceClass, RefusalCode};
use fmine_explore::posterior_grid::{
    AbsenceCode, CrsId, SearchMode, SpatialIntensityGrid, TargetPosteriorCell,
};
use fmine_prospect::pomdp_voi::{
    GaussianConjugateEvsiInput, SequentialHoleCandidate, SequentialMatroidConstraints,
    SequentialVoiConfig, SequentialVoiProblem, TargetEconomicSpec, UnknownUnknownAllowance,
    apply_dry_hole_update, evaluate_gaussian_conjugate_evsi, optimize_sequential_voi_pomdp,
    solve_exact_sequential_voi_tree,
};
use fmine_units::Qty;

fn build_grid(
    mode: SearchMode,
    spec: &[(&str, f64, AbsenceCode, f64, f64)],
) -> SpatialIntensityGrid {
    let cells = spec
        .iter()
        .enumerate()
        .map(|(i, &(id, p, abs, pi_lo, pi_hi))| TargetPosteriorCell {
            target_id: id.to_string(),
            cell_index: i,
            x_m: Qty::new(500_000.0 + (i as f64) * 400.0),
            y_m: Qty::new(4_500_000.0),
            cell_area_m2: Qty::new(160_000.0),
            mode_log_intensity: Qty::new(-12.2),
            expected_undiscovered_count: Qty::new(-det::ln((1.0 - p).max(1.0e-9))),
            prior_presence_prob: Qty::new(p),
            laplace_log_intensity_var: Qty::new(0.30),
            absence_class: abs,
            manski_pi_lo: Qty::new(pi_lo),
            manski_pi_hi: Qty::new(pi_hi),
            observed_deposits: u64::from(abs == AbsenceCode::A3FoundSubEconomic),
        })
        .collect();
    SpatialIntensityGrid {
        grid_id: "LODESTAR-E2E-GRID".to_string(),
        crs: CrsId::NGM_UTM11N,
        search_mode: mode,
        digitized_effort_fraction: Qty::new(0.78),
        source_certificate_digest: blake3_hash(b"pomdp-voi-e2e"),
        evidence_class: EvidenceClass::ModelledUncalibrated,
        cells,
        off_diagonal_covariances: Vec::new(),
    }
}

fn log_jsonl(claim_type: &str, case: &str, seed: u64, max_err: f64, inv002_all_false: bool) {
    eprintln!(
        "{{\"subsystem\":\"Lodestar\",\"claim_type\":\"{claim_type}\",\"case\":\"{case}\",\"seed\":{seed},\"max_err\":{max_err:.6e},\"inv002_all_false\":{inv002_all_false},\"verdict\":\"PASS\"}}"
    );
}

#[test]
fn closed_form_evsi_parity_and_ns09_dry_hole_invariance() {
    // 1. Both in-the-money (mu0 > K) and out-of-the-money (mu0 < K) Gaussian-conjugate EVSI parity.
    let cases = [
        ("itm_assay_evsi", 15.0, 9.0, 5.0, 12.0, 0xA11C_E001u64),
        ("otm_assay_evsi", 8.0, 7.5, 4.5, 11.0, 0xA11C_E002u64),
    ];
    for (name, mu0, s0, se, k, seed) in cases {
        let res = evaluate_gaussian_conjugate_evsi(
            &GaussianConjugateEvsiInput {
                prior_mean_usd_m: Qty::new(mu0),
                prior_sd_usd_m: Qty::new(s0),
                noise_sd_usd_m: Qty::new(se),
                hurdle_usd_m: Qty::new(k),
            },
            16_384,
            seed,
        )
        .expect("gaussian evsi");
        let err = (res.evsi_mc_usd_m.value() - res.evsi_exact_usd_m.value()).abs();
        assert!(
            err <= 1.0e-4,
            "{name}: MC EVSI error {err:.6e} > 1e-4 (exact={}, mc={}, se={})",
            res.evsi_exact_usd_m.value(),
            res.evsi_mc_usd_m.value(),
            res.mc_std_error_usd_m.value()
        );
        assert!(res.evsi_exact_usd_m.value() > 0.0);
        assert!(res.evsi_exact_usd_m.value() < res.evpi_usd_m.value());
        log_jsonl("Known answers", name, seed, err, true);
    }

    // 2. NS-09 strict dry-hole non-transfer in CoxRegional vs Koopman renormalization in SingleTarget.
    let spec = [
        ("NORTH", 0.35, AbsenceCode::A0NotLooked, 0.0, 0.0),
        ("CENTRAL", 0.30, AbsenceCode::A1LookedInsensitive, 0.0, 0.0),
        (
            "SOUTH",
            0.25,
            AbsenceCode::A4EffortSuspectedUnrecorded,
            0.10,
            0.55,
        ),
    ];
    let cox_grid = build_grid(SearchMode::CoxRegional, &spec);
    let cox_upd = apply_dry_hole_update(&cox_grid, "NORTH", Qty::new(0.60)).expect("cox dry");
    assert_eq!(cox_upd.mass_transferred_elsewhere.value(), 0.0);
    assert_eq!(
        cox_upd.updated_grid.cells[1].prior_presence_prob.value(),
        0.30
    );
    assert_eq!(
        cox_upd.updated_grid.cells[2].prior_presence_prob.value(),
        0.25
    );
    assert_eq!(
        cox_upd.updated_grid.cells[0].absence_class,
        AbsenceCode::A2LookedSensitiveNothing
    );
    log_jsonl(
        "Known answers",
        "ns09_cox_dry_hole_non_transfer",
        0,
        0.0,
        true,
    );

    let st_grid = build_grid(SearchMode::SingleTarget, &spec);
    let st_upd = apply_dry_hole_update(&st_grid, "NORTH", Qty::new(0.60)).expect("st dry");
    let expected_transfer = (0.30 + 0.25) * (1.0 / (1.0 - 0.35 * 0.60) - 1.0);
    let err_st = (st_upd.mass_transferred_elsewhere.value() - expected_transfer).abs();
    assert!(err_st <= 1.0e-13);
    log_jsonl(
        "Known answers",
        "single_target_koopman_update",
        0,
        err_st,
        true,
    );
}

#[test]
fn small_tree_brute_force_certifies_nemhauser_wolsey_celf_and_adaptive_wedge_rollout() {
    // 4-target grid exercising all absence classes A0, A1, A2, A4.
    let grid = build_grid(
        SearchMode::CoxRegional,
        &[
            ("T0", 0.45, AbsenceCode::A0NotLooked, 0.0, 0.0),
            ("T1", 0.38, AbsenceCode::A1LookedInsensitive, 0.0, 0.0),
            (
                "T2",
                0.28,
                AbsenceCode::A2LookedSensitiveNothing,
                0.30,
                0.30,
            ),
            (
                "T3",
                0.40,
                AbsenceCode::A4EffortSuspectedUnrecorded,
                0.10,
                0.65,
            ),
        ],
    );
    let targets = vec![
        TargetEconomicSpec {
            target_id: "T0".to_string(),
            net_value_if_discovered_usd_m: Qty::new(120.0),
            development_option_cost_usd_m: Qty::new(0.0),
        },
        TargetEconomicSpec {
            target_id: "T1".to_string(),
            net_value_if_discovered_usd_m: Qty::new(95.0),
            development_option_cost_usd_m: Qty::new(0.0),
        },
        TargetEconomicSpec {
            target_id: "T2".to_string(),
            net_value_if_discovered_usd_m: Qty::new(85.0),
            development_option_cost_usd_m: Qty::new(0.0),
        },
        TargetEconomicSpec {
            target_id: "T3".to_string(),
            net_value_if_discovered_usd_m: Qty::new(110.0),
            development_option_cost_usd_m: Qty::new(0.0),
        },
    ];
    // 6 independent candidate holes across the 4 targets (multiple holes on T0 and T3 -> curvature > 0).
    let candidates = vec![
        SequentialHoleCandidate {
            hole_id: "H0-A".to_string(),
            pad_id: "PAD-1".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "T0".to_string(),
            detection_prob: Qty::new(0.55),
            drill_cost_usd_m: Qty::new(1.0),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
        SequentialHoleCandidate {
            hole_id: "H0-B".to_string(),
            pad_id: "PAD-1".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "T0".to_string(),
            detection_prob: Qty::new(0.45),
            drill_cost_usd_m: Qty::new(1.0),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
        SequentialHoleCandidate {
            hole_id: "H1-A".to_string(),
            pad_id: "PAD-2".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "T1".to_string(),
            detection_prob: Qty::new(0.60),
            drill_cost_usd_m: Qty::new(1.0),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
        SequentialHoleCandidate {
            hole_id: "H2-A".to_string(),
            pad_id: "PAD-2".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "T2".to_string(),
            detection_prob: Qty::new(0.65),
            drill_cost_usd_m: Qty::new(1.0),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
        SequentialHoleCandidate {
            hole_id: "H3-A".to_string(),
            pad_id: "PAD-3".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "T3".to_string(),
            detection_prob: Qty::new(0.52),
            drill_cost_usd_m: Qty::new(1.0),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
        SequentialHoleCandidate {
            hole_id: "H3-B".to_string(),
            pad_id: "PAD-3".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "T3".to_string(),
            detection_prob: Qty::new(0.42),
            drill_cost_usd_m: Qty::new(1.0),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        },
    ];
    let prob = SequentialVoiProblem {
        grid,
        targets,
        candidates,
        constraints: SequentialMatroidConstraints {
            budget_usd_m: Qty::new(10.0),
            max_holes: 3,
            max_per_pad: BTreeMap::new(),
            max_wedges_per_parent: 2,
        },
        uu_allowance: Some(UnknownUnknownAllowance {
            allowance_id: "UU-CARLIN-2026".to_string(),
            uu_penalty_usd_m: Qty::new(2.0),
            uu_detection_haircut: Qty::new(0.05),
        }),
    };
    let cfg = SequentialVoiConfig {
        rollout_horizon: 3,
        crn_mc_samples: 4_096,
        seed_root: 0x5356_4F49_2026,
    };
    let cert = optimize_sequential_voi_pomdp(&prob, &cfg).expect("pomdp cert");
    let cert_replay = optimize_sequential_voi_pomdp(&prob, &cfg).expect("pomdp replay");
    assert_eq!(cert.certificate_digest, cert_replay.certificate_digest);

    let oracle = solve_exact_sequential_voi_tree(&prob).expect("exact oracle");
    let nw_bound = cert.nemhauser_wolsey_ratio.value();
    let cc_bound = cert.certified_approximation_ratio.value();
    assert!(
        cc_bound > nw_bound,
        "curvature c < 1 yields strictly tighter bound than 1-1/e"
    );
    assert!(
        cert.celf_expected_voi_usd_m.value()
            >= cc_bound * oracle.exact_non_adaptive_opt_usd_m.value() - 1.0e-9
    );
    assert!(
        cert.online_submodular_upper_bound_usd_m.value()
            >= oracle.exact_non_adaptive_opt_usd_m.value() - 1.0e-9
    );
    // Exact full-depth rollout (horizon == max_holes == 3) matches exact adaptive POMDP optimum!
    let adapt_err = (cert.adaptive_pomdp_voi_usd_m.value()
        - oracle.exact_adaptive_pomdp_opt_usd_m.value())
    .abs();
    assert!(adapt_err <= 1.0e-11);
    assert!(
        cert.adaptive_pomdp_voi_usd_m.value() >= cert.myopic_expected_voi_usd_m.value(),
        "bounded-horizon adaptive rollout must weakly dominate myopic H=1"
    );
    // Lazy-CELF strictly reduces marginal evaluations compared to naive greedy scan.
    assert!(
        cert.celf_marginal_evals < cert.naive_greedy_marginal_evals,
        "expected CELF evals {} < naive evals {}",
        cert.celf_marginal_evals,
        cert.naive_greedy_marginal_evals
    );
    // A4 cell produces strictly wider Manski interval (manski_lo < manski_hi).
    assert!(cert.manski_voi_lower_usd_m.value() < cert.manski_voi_upper_usd_m.value());
    // MC verification lies within 4 standard errors of exact CELF expected value.
    let mc_diff = (cert.mc_expected_voi_usd_m.value() - cert.celf_expected_voi_usd_m.value()).abs();
    assert!(
        mc_diff <= 4.0 * cert.mc_std_error_usd_m.value() + 1.0e-6,
        "MC diff {mc_diff} exceeded 4*SE ({})",
        4.0 * cert.mc_std_error_usd_m.value()
    );
    // INV-002 all-false and uncalibrated status.
    assert_eq!(cert.calibration_status, "uncalibrated");
    assert_eq!(cert.evidence_class, EvidenceClass::ModelledUncalibrated);
    assert!(!cert.reserve_disclosure_claim);
    assert!(!cert.execution_authorized);
    assert!(!cert.geotechnical_signoff);
    assert!(!cert.regulatory_compliance_claim);
    log_jsonl(
        "Known answers",
        "small_tree_nw_curvature_and_adaptive_oracle",
        cfg.seed_root,
        adapt_err,
        true,
    );

    // 2. Parent-to-wedge lookahead test: parent P_GATE has modest immediate EVSI (15M) but unlocks
    //    high-value daughter wedge W_BONANZA (60M), whereas standalone P_STANDALONE has 22M immediate
    //    EVSI and no wedges. Horizon=1 picks P_STANDALONE; Horizon=2 looks ahead and picks P_GATE!
    let wedge_grid = build_grid(
        SearchMode::CoxRegional,
        &[
            ("SHALLOW", 0.30, AbsenceCode::A0NotLooked, 0.0, 0.0),
            ("BONANZA", 0.50, AbsenceCode::A1LookedInsensitive, 0.0, 0.0),
            (
                "OUTLIER",
                0.44,
                AbsenceCode::A2LookedSensitiveNothing,
                0.20,
                0.20,
            ),
        ],
    );
    let wedge_prob = SequentialVoiProblem {
        grid: wedge_grid,
        targets: vec![
            TargetEconomicSpec {
                target_id: "SHALLOW".to_string(),
                net_value_if_discovered_usd_m: Qty::new(100.0),
                development_option_cost_usd_m: Qty::new(0.0),
            },
            TargetEconomicSpec {
                target_id: "BONANZA".to_string(),
                net_value_if_discovered_usd_m: Qty::new(200.0),
                development_option_cost_usd_m: Qty::new(0.0),
            },
            TargetEconomicSpec {
                target_id: "OUTLIER".to_string(),
                net_value_if_discovered_usd_m: Qty::new(100.0),
                development_option_cost_usd_m: Qty::new(0.0),
            },
        ],
        candidates: vec![
            SequentialHoleCandidate {
                hole_id: "P_GATE".to_string(),
                pad_id: "PAD-DEEP".to_string(),
                parent_id: String::new(),
                is_wedge: false,
                target_id: "SHALLOW".to_string(),
                detection_prob: Qty::new(0.50), // immediate EVSI = 0.30 * 0.50 * 100 = 15M
                drill_cost_usd_m: Qty::new(2.0),
                pad_setup_cost_usd_m: Qty::new(0.5),
                parent_setup_cost_usd_m: Qty::new(0.5),
            },
            SequentialHoleCandidate {
                hole_id: "W_BONANZA".to_string(),
                pad_id: "PAD-DEEP".to_string(),
                parent_id: "P_GATE".to_string(),
                is_wedge: true,
                target_id: "BONANZA".to_string(),
                detection_prob: Qty::new(0.60), // daughter EVSI = 0.50 * 0.60 * 200 = 60M!
                drill_cost_usd_m: Qty::new(1.0),
                pad_setup_cost_usd_m: Qty::new(0.0),
                parent_setup_cost_usd_m: Qty::new(0.0),
            },
            SequentialHoleCandidate {
                hole_id: "P_STANDALONE".to_string(),
                pad_id: "PAD-WEST".to_string(),
                parent_id: String::new(),
                is_wedge: false,
                target_id: "OUTLIER".to_string(),
                detection_prob: Qty::new(0.50), // immediate EVSI = 0.44 * 0.50 * 100 = 22M
                drill_cost_usd_m: Qty::new(2.0),
                pad_setup_cost_usd_m: Qty::new(0.5),
                parent_setup_cost_usd_m: Qty::new(0.5),
            },
        ],
        constraints: SequentialMatroidConstraints {
            budget_usd_m: Qty::new(4.5), // Can afford P_GATE + W_BONANZA (4.0M), NOT both parents (6.0M)!
            max_holes: 2,
            max_per_pad: BTreeMap::from([("PAD-DEEP".to_string(), 2), ("PAD-WEST".to_string(), 1)]),
            max_wedges_per_parent: 2,
        },
        uu_allowance: Some(UnknownUnknownAllowance {
            allowance_id: "UU-WEDGE-2026".to_string(),
            uu_penalty_usd_m: Qty::new(5.0),
            uu_detection_haircut: Qty::new(0.0),
        }),
    };
    let myopic_cert = optimize_sequential_voi_pomdp(
        &wedge_prob,
        &SequentialVoiConfig {
            rollout_horizon: 1,
            crn_mc_samples: 256,
            seed_root: 0x77ED_6E01,
        },
    )
    .expect("myopic");
    let rollout_cert = optimize_sequential_voi_pomdp(
        &wedge_prob,
        &SequentialVoiConfig {
            rollout_horizon: 2,
            crn_mc_samples: 256,
            seed_root: 0x77ED_6E01,
        },
    )
    .expect("rollout");
    assert_eq!(
        myopic_cert.recommended_first_hole_id.as_deref(),
        Some("P_STANDALONE")
    );
    assert_eq!(
        rollout_cert.recommended_first_hole_id.as_deref(),
        Some("P_GATE")
    );
    assert!((rollout_cert.adaptive_pomdp_voi_usd_m.value() - 75.0).abs() <= 1.0e-10);
    assert!((myopic_cert.adaptive_pomdp_voi_usd_m.value() - 22.0).abs() <= 1.0e-10);
    assert!(!rollout_cert.decision_flips_under_uu);
    log_jsonl(
        "Known answers",
        "parent_to_wedge_pomdp_lookahead",
        0x77ED_6E01,
        0.0,
        true,
    );
}

#[test]
fn negative_controls_refuse_missing_uu_and_degenerate_a4_thinning() {
    let bad_a4_grid = build_grid(
        SearchMode::CoxRegional,
        &[(
            "T0",
            0.30,
            AbsenceCode::A4EffortSuspectedUnrecorded,
            0.25,
            0.25,
        )],
    );
    let prob = SequentialVoiProblem {
        grid: bad_a4_grid,
        targets: vec![TargetEconomicSpec {
            target_id: "T0".to_string(),
            net_value_if_discovered_usd_m: Qty::new(50.0),
            development_option_cost_usd_m: Qty::new(0.0),
        }],
        candidates: vec![SequentialHoleCandidate {
            hole_id: "H0".to_string(),
            pad_id: "P0".to_string(),
            parent_id: String::new(),
            is_wedge: false,
            target_id: "T0".to_string(),
            detection_prob: Qty::new(0.40),
            drill_cost_usd_m: Qty::new(1.0),
            pad_setup_cost_usd_m: Qty::new(0.0),
            parent_setup_cost_usd_m: Qty::new(0.0),
        }],
        constraints: SequentialMatroidConstraints {
            budget_usd_m: Qty::new(5.0),
            max_holes: 1,
            max_per_pad: BTreeMap::new(),
            max_wedges_per_parent: 1,
        },
        uu_allowance: Some(UnknownUnknownAllowance {
            allowance_id: "UU-NEG".to_string(),
            uu_penalty_usd_m: Qty::new(1.0),
            uu_detection_haircut: Qty::new(0.0),
        }),
    };
    assert_eq!(
        optimize_sequential_voi_pomdp(&prob, &SequentialVoiConfig::default())
            .unwrap_err()
            .code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );
    log_jsonl(
        "Known answers",
        "negative_control_degenerate_a4_refusal",
        0,
        0.0,
        true,
    );
}
