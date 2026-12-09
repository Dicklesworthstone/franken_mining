//! Proof-obligation, brute-force oracle (`PO-LODE-15`), submodularity (`PO-LODE-13`),
//! Fourmile refractory VOI split (`E656`–`E657`), and NGM transfer-price wall (`E658`, §11.7)
//! integration tests for `BD-315` (`fmine-prospect`).

use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::RefusalCode;
use fmine_prospect::{
    DepositScenarioTarget, DrillPortfolioProblem, EvaluationBasis, FOURMILE_EVIDENCE_IDS,
    GuaranteedRatioRegime, MAX_BRUTE_FORCE_HOLES, OreFeedClass, PadKind, PadSpec, ParentHoleSpec,
    PortfolioOptimizerConfig, PosteriorRealization, Prob, ProcessingShadowValues, UsdM, UsdPerOz,
    WedgeHoleSpec, build_fourmile_dual_basis_program, build_fourmile_problem,
    evaluate_fourmile_refractory_split, fourmile_intercept_anchors, optimize_drill_portfolio,
    solve_exact_brute_force,
};
use fmine_units::Qty;

fn usdm(v: f64) -> UsdM {
    UsdM(Qty::new(v))
}

fn usd_oz(v: f64) -> UsdPerOz {
    UsdPerOz(Qty::new(v))
}

fn next_unit(rng: &mut PhiloxStream) -> f64 {
    ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64))
}

/// Deterministically generate a synthetic 2-level Pad → Parent → Wedge tree with `<= 14` holes.
fn random_pad_tree(
    seed_root: u64,
    instance: u32,
    zero_setup_modular: bool,
) -> (DrillPortfolioProblem, f64) {
    let mut rng = PhiloxStream::new(RngKey {
        seed_root,
        partition: 0x5452_4545,
        domain: 0,
        var_group: 0,
        realization: instance,
        brick: 0,
    });
    let n_targets = 3 + ((rng.next_u64() as usize) % 4); // 3..=6 targets
    let n_pads = 2 + ((rng.next_u64() as usize) % 2); // 2..=3 pads

    let mut pads = Vec::with_capacity(n_pads);
    let mut total_all_cost = 0.0_f64;

    for p in 0..n_pads {
        let pad_setup = if zero_setup_modular {
            0.0
        } else {
            0.5 + 3.5 * next_unit(&mut rng)
        };
        total_all_cost += pad_setup;
        let n_parents = 2;
        let max_parents = if zero_setup_modular || !rng.next_u64().is_multiple_of(3) {
            None
        } else {
            Some(1)
        };
        let mut parents = Vec::with_capacity(n_parents);
        for w in 0..n_parents {
            let parent_setup = if zero_setup_modular {
                0.0
            } else {
                0.2 + 1.5 * next_unit(&mut rng)
            };
            total_all_cost += parent_setup;
            let n_wedges = 2;
            let max_wedges = if zero_setup_modular || !rng.next_u64().is_multiple_of(4) {
                None
            } else {
                Some(1)
            };
            let mut wedges = Vec::with_capacity(n_wedges);
            for h in 0..n_wedges {
                let inc_cost = 0.25 + 1.25 * next_unit(&mut rng);
                total_all_cost += inc_cost;
                let mut probs = Vec::with_capacity(n_targets);
                for _ in 0..n_targets {
                    // Sparse-to-moderate detection probabilities strictly in [0, 0.85).
                    let d = if next_unit(&mut rng) < 0.35 {
                        0.0
                    } else {
                        0.10 + 0.70 * next_unit(&mut rng)
                    };
                    probs.push(Qty::new(d));
                }
                wedges.push(WedgeHoleSpec {
                    hole_id: format!("P{p}-W{w}-H{h}"),
                    incremental_cost_usd_m: Qty::new(inc_cost),
                    detection_probs: probs,
                });
            }
            parents.push(ParentHoleSpec {
                parent_id: format!("P{p}-W{w}"),
                setup_cost_usd_m: Qty::new(parent_setup),
                max_wedges,
                wedges,
            });
        }
        pads.push(PadSpec {
            pad_id: format!("PAD-{p}"),
            kind: match p % 3 {
                0 => PadKind::SurfacePad,
                1 => PadKind::UndergroundDeclineBay,
                _ => PadKind::UndergroundDriftStation,
            },
            earliest_year: 2026 + (p as u16 % 2),
            setup_cost_usd_m: Qty::new(pad_setup),
            max_parents,
            parents,
        });
    }

    let n_realizations = 3;
    let mut raw_w = Vec::with_capacity(n_realizations);
    let mut sum_w = 0.0_f64;
    for _ in 0..n_realizations {
        let w = 0.2 + next_unit(&mut rng);
        raw_w.push(w);
        sum_w += w;
    }
    let mut realizations = Vec::with_capacity(n_realizations);
    for w in raw_w {
        let mut targets = Vec::with_capacity(n_targets);
        for t in 0..n_targets {
            let feed = match t % 3 {
                0 => OreFeedClass::OxideCil,
                1 => OreFeedClass::SingleRefractoryRoasterOrAutoclave,
                _ => OreFeedClass::DoubleRefractoryRoasterOnly,
            };
            targets.push(DepositScenarioTarget {
                target_idx: t,
                ore_feed: feed,
                contained_oz_k: Qty::new(100.0 + 900.0 * next_unit(&mut rng)),
                deal_net_share: Qty::new(0.5 + 0.5 * next_unit(&mut rng)),
            });
        }
        realizations.push(PosteriorRealization {
            weight: Qty::new(w / sum_w),
            targets,
        });
    }

    let shadows = ProcessingShadowValues {
        roaster_binding: true,
        oxide_value_per_oz_usd: Qty::new(500.0),
        single_refractory_value_per_oz_usd: Qty::new(450.0),
        double_refractory_value_per_oz_usd: Qty::new(280.0),
    };
    let budget_frac = 0.20 + 0.65 * next_unit(&mut rng);
    let budget = total_all_cost * budget_frac;

    (
        DrillPortfolioProblem {
            n_targets,
            shadow_values: shadows,
            pads,
            realizations,
        },
        budget,
    )
}

#[test]
fn test_po_lode_15_fixed_charge_pad_trees_vs_brute_force() {
    let cfg = PortfolioOptimizerConfig {
        seed_root: 0x315_0001,
        submodularity_spot_checks: 32,
    };
    let mut worst_ratio_to_opt = 1.0_f64;
    let mut max_dual_tightness = 0.0_f64;

    for inst in 0..40u32 {
        let (problem, budget) = random_pad_tree(0x0BD3_1501, inst, false);
        let exact = solve_exact_brute_force(&problem, usdm(budget)).expect("exact brute force");
        let cert = optimize_drill_portfolio(&problem, usdm(budget), &cfg).expect("optimize");

        assert_eq!(
            cert.guaranteed_ratio_regime,
            GuaranteedRatioRegime::FixedChargeDataDependentBoundOnly
        );
        assert!(cert.submodularity_verified);
        assert_eq!(cert.submodularity_checks_run, 32);
        assert!(
            cert.total_cost_usd_m.value() <= budget + 1.0e-12,
            "inst {inst}: total_cost {} exceeded budget {budget}",
            cert.total_cost_usd_m.value()
        );
        let recomposed_cost = cert.pad_setup_cost_usd_m.value()
            + cert.parent_setup_cost_usd_m.value()
            + cert.wedge_incremental_cost_usd_m.value();
        assert!(
            (recomposed_cost - cert.total_cost_usd_m.value()).abs() < 1.0e-12,
            "inst {inst}: cost decomposition mismatch"
        );

        // PO-LODE-15 core inequalities: F(S_hat) <= OPT <= upper_bound_usd_m.
        assert!(
            cert.expected_value_usd_m.value() <= exact.optimal_value_usd_m.value() + 1.0e-10,
            "inst {inst}: F(S_hat)={} exceeded brute-force OPT={}",
            cert.expected_value_usd_m.value(),
            exact.optimal_value_usd_m.value()
        );
        assert!(
            cert.upper_bound_usd_m.value() + 1.0e-10 >= exact.optimal_value_usd_m.value(),
            "PO-LODE-15 VIOLATION inst {inst}: upper_bound={} < brute-force OPT={} (F={})",
            cert.upper_bound_usd_m.value(),
            exact.optimal_value_usd_m.value(),
            cert.expected_value_usd_m.value()
        );

        if exact.optimal_value_usd_m.value() > 0.0 {
            let ratio = cert.expected_value_usd_m.value() / exact.optimal_value_usd_m.value();
            if ratio < worst_ratio_to_opt {
                worst_ratio_to_opt = ratio;
            }
            let bound_over_opt = cert.upper_bound_usd_m.value() / exact.optimal_value_usd_m.value();
            if bound_over_opt > max_dual_tightness {
                max_dual_tightness = bound_over_opt;
            }
        }
    }
    assert!(
        worst_ratio_to_opt > 0.65,
        "unexpectedly weak bundle-greedy ratio across 40 fixed-charge trees: {worst_ratio_to_opt:.4}"
    );
    assert!(max_dual_tightness >= 1.0 - 1.0e-10);
}

#[test]
fn test_po_lode_15_zero_setup_modular_knapsack_guarantee_vs_brute_force() {
    let half_one_minus_inv_e = 0.5 * (1.0 - (-1.0_f64).exp());
    let cfg = PortfolioOptimizerConfig::default();

    for inst in 0..40u32 {
        let (problem, budget) = random_pad_tree(0x0BD3_1502, inst, true);
        let exact = solve_exact_brute_force(&problem, usdm(budget)).expect("exact brute force");
        let cert = optimize_drill_portfolio(&problem, usdm(budget), &cfg).expect("optimize");

        assert_eq!(
            cert.guaranteed_ratio_regime,
            GuaranteedRatioRegime::ModularKnapsackHalfOneMinusInvE
        );
        assert!(cert.submodularity_verified);
        assert!(
            cert.expected_value_usd_m.value() <= exact.optimal_value_usd_m.value() + 1.0e-10,
            "inst {inst}: F(S_hat) exceeded OPT"
        );
        assert!(
            cert.upper_bound_usd_m.value() + 1.0e-10 >= exact.optimal_value_usd_m.value(),
            "PO-LODE-15 modular inst {inst}: upper_bound={} < OPT={}",
            cert.upper_bound_usd_m.value(),
            exact.optimal_value_usd_m.value()
        );
        // PO-LODE-15 modular knapsack guarantee: F(S_hat) >= ((1 - 1/e)/2) * OPT.
        assert!(
            cert.expected_value_usd_m.value() + 1.0e-10
                >= half_one_minus_inv_e * exact.optimal_value_usd_m.value(),
            "PO-LODE-15 modular ratio failed on inst {inst}: F={} vs bound={}",
            cert.expected_value_usd_m.value(),
            half_one_minus_inv_e * exact.optimal_value_usd_m.value()
        );
    }
}

#[test]
fn test_adversarial_knapsack_trap_rescued_by_fallback() {
    // Classic knapsack trap (budget = 10.0):
    // - Hole A: cost 1.0, value 1.2 (ratio 1.2 -> picked first by pure cost-benefit greedy, leaving rem 9.0)
    // - Hole B: cost 10.0, value 9.5 (ratio 0.95 -> blocked after Hole A, but 8x better alone!)
    let shadows =
        ProcessingShadowValues::new(false, usd_oz(1000.0), usd_oz(1000.0), usd_oz(1000.0))
            .expect("shadows");
    let problem = DrillPortfolioProblem {
        n_targets: 2,
        shadow_values: shadows,
        pads: vec![PadSpec {
            pad_id: "PAD-TRAP".to_string(),
            kind: PadKind::SurfacePad,
            earliest_year: 2026,
            setup_cost_usd_m: Qty::new(0.0),
            max_parents: None,
            parents: vec![ParentHoleSpec {
                parent_id: "PARENT-TRAP".to_string(),
                setup_cost_usd_m: Qty::new(0.0),
                max_wedges: None,
                wedges: vec![
                    WedgeHoleSpec {
                        hole_id: "HOLE-TINY-TRAP".to_string(),
                        incremental_cost_usd_m: Qty::new(1.0),
                        detection_probs: vec![Qty::new(0.12), Qty::new(0.0)],
                    },
                    WedgeHoleSpec {
                        hole_id: "HOLE-BIG-WINNER".to_string(),
                        incremental_cost_usd_m: Qty::new(10.0),
                        detection_probs: vec![Qty::new(0.0), Qty::new(0.95)],
                    },
                ],
            }],
        }],
        realizations: vec![PosteriorRealization {
            weight: Qty::new(1.0),
            targets: vec![
                DepositScenarioTarget {
                    target_idx: 0,
                    ore_feed: OreFeedClass::OxideCil,
                    contained_oz_k: Qty::new(10.0), // $10M value -> Hole A gains $1.2M
                    deal_net_share: Qty::new(1.0),
                },
                DepositScenarioTarget {
                    target_idx: 1,
                    ore_feed: OreFeedClass::OxideCil,
                    contained_oz_k: Qty::new(10.0), // $10M value -> Hole B gains $9.5M
                    deal_net_share: Qty::new(1.0),
                },
            ],
        }],
    };
    let exact = solve_exact_brute_force(&problem, usdm(10.0)).expect("exact");
    let cert = optimize_drill_portfolio(&problem, usdm(10.0), &PortfolioOptimizerConfig::default())
        .expect("optimize");

    assert_eq!(exact.optimal_hole_ids, vec!["HOLE-BIG-WINNER"]);
    assert_eq!(cert.selected_hole_ids(), vec!["HOLE-BIG-WINNER"]);
    assert!(
        (cert.expected_value_usd_m.value() - exact.optimal_value_usd_m.value()).abs() < 1.0e-12
    );
    assert!(cert.upper_bound_usd_m.value() + 1.0e-12 >= exact.optimal_value_usd_m.value());
}

#[test]
fn test_fourmile_surface_vs_bullion_hill_vs_goldrush_mpd_and_brute_force() {
    // Verify FACT E656 intercept anchors.
    assert_eq!(FOURMILE_EVIDENCE_IDS, ["E656", "E657", "E658"]);
    let anchors = fourmile_intercept_anchors();
    assert_eq!(anchors[0].hole_id, "FM24-200D");
    assert_eq!(
        anchors[0].ore_feed,
        OreFeedClass::DoubleRefractoryRoasterOnly
    );
    assert!((anchors[0].grade_g_per_t.value() - 16.25).abs() < 1.0e-12);
    assert_eq!(anchors[1].hole_id, "FM24-209D");
    assert_eq!(
        anchors[1].ore_feed,
        OreFeedClass::SingleRefractoryRoasterOrAutoclave
    );
    assert!((anchors[1].grade_g_per_t.value() - 47.07).abs() < 1.0e-12);
    assert_eq!(anchors[2].hole_id, "FM25-260DW1");
    assert!(anchors[2].is_directional_daughter);

    let shadows = ProcessingShadowValues::new(true, usd_oz(480.0), usd_oz(460.0), usd_oz(260.0))
        .expect("binding roaster shadows");
    let problem = build_fourmile_problem(shadows, false).expect("fourmile problem");
    assert_eq!(problem.total_holes(), 12);
    let cfg = PortfolioOptimizerConfig::default();

    // Budget tier 1 ($3.0M): underground setups ($3.2M / $5.0M) unaffordable -> surface directional fan wins.
    let cert_surf = optimize_drill_portfolio(&problem, usdm(3.0), &cfg).expect("surface budget");
    let exact_surf = solve_exact_brute_force(&problem, usdm(3.0)).expect("exact surface");
    assert_eq!(
        cert_surf.activated_pad_ids(),
        vec!["PAD-FOURMILE-SURF-2026"]
    );
    assert!(
        (cert_surf.expected_value_usd_m.value() - exact_surf.optimal_value_usd_m.value()).abs()
            < 1.0e-10
    );
    assert!(
        cert_surf.upper_bound_usd_m.value() + 1.0e-10 >= exact_surf.optimal_value_usd_m.value()
    );

    // Budget tier 2 ($5.5M): 2026 Bullion Hill decline bay replaces deep surface fans.
    let cert_bh = optimize_drill_portfolio(&problem, usdm(5.5), &cfg).expect("bullion hill budget");
    let exact_bh = solve_exact_brute_force(&problem, usdm(5.5)).expect("exact bullion hill");
    assert!(
        cert_bh
            .activated_pad_ids()
            .contains(&"PAD-BULLION-HILL-DECLINE-2026".to_string()),
        "expected Bullion Hill decline pad at $5.5M, got {:?}",
        cert_bh.activated_pad_ids()
    );
    assert!(cert_bh.expected_value_usd_m.value() <= exact_bh.optimal_value_usd_m.value() + 1.0e-10);
    assert!(cert_bh.upper_bound_usd_m.value() + 1.0e-10 >= exact_bh.optimal_value_usd_m.value());

    // Budget tier 3 ($7.0M): 2027 Goldrush MPD drift station replaces deep surface fans (E657).
    let cert_mpd =
        optimize_drill_portfolio(&problem, usdm(7.0), &cfg).expect("goldrush mpd budget");
    let exact_mpd = solve_exact_brute_force(&problem, usdm(7.0)).expect("exact goldrush mpd");
    assert!(
        cert_mpd
            .activated_pad_ids()
            .contains(&"PAD-GOLDRUSH-MPD-2027".to_string()),
        "expected Goldrush MPD pad at $7.0M, got {:?}",
        cert_mpd.activated_pad_ids()
    );
    assert!(
        cert_mpd.expected_value_usd_m.value() <= exact_mpd.optimal_value_usd_m.value() + 1.0e-10
    );
    assert!(cert_mpd.upper_bound_usd_m.value() + 1.0e-10 >= exact_mpd.optimal_value_usd_m.value());
    assert!(
        cert_mpd.expected_value_usd_m.value() > cert_bh.expected_value_usd_m.value()
            && cert_bh.expected_value_usd_m.value() > cert_surf.expected_value_usd_m.value(),
        "expected value must increase monotonically across budget tiers"
    );

    // Bitwise determinism of PRTC v1 certificate digest across repeated runs.
    let cert_mpd_repeat =
        optimize_drill_portfolio(&problem, usdm(7.0), &cfg).expect("repeat goldrush mpd");
    assert_eq!(
        cert_mpd.certificate_digest,
        cert_mpd_repeat.certificate_digest
    );
    assert_ne!(cert_mpd.certificate_digest, cert_bh.certificate_digest);
}

#[test]
fn test_fourmile_wenban_double_vs_silicified_single_refractory_voi_split() {
    let cfg = PortfolioOptimizerConfig::default();

    // At $3.0M only one surface parent fan fits ($0.40 pad + $1.40/$1.50 parent + 2 wedges):
    // - Unconstrained roaster ($400/oz both): Wenban 5/8 Double Refractory wins (larger nominal koz).
    // - Binding NGM roaster ($460/oz Single Refractory vs $260/oz Double Refractory):
    //   Silicified Single Refractory (FM24-209D / FM25-260DW1) flips to top priority (§11.7).
    let split = evaluate_fourmile_refractory_split(
        usdm(3.0),
        usd_oz(400.0),
        usd_oz(460.0),
        usd_oz(260.0),
        &cfg,
    )
    .expect("fourmile refractory split");

    assert!(
        split.portfolio_flipped_under_roaster_constraint,
        "binding roaster capacity must flip Fourmile hole selection from Wenban 5/8 to Silicified"
    );
    assert!(
        split
            .unconstrained_roaster
            .selected_hole_ids()
            .contains(&"FM24-200D".to_string()),
        "unconstrained roaster should prioritize Wenban 5/8 FM24-200D, got {:?}",
        split.unconstrained_roaster.selected_hole_ids()
    );
    assert!(
        split
            .binding_roaster
            .selected_hole_ids()
            .contains(&"FM24-209D".to_string())
            && split
                .binding_roaster
                .selected_hole_ids()
                .contains(&"FM25-260DW1".to_string()),
        "binding roaster should prioritize Silicified FM24-209D + FM25-260DW1, got {:?}",
        split.binding_roaster.selected_hole_ids()
    );
    assert!(
        split.binding_single_refractory_share.value() > 0.85
            && split.unconstrained_single_refractory_share.value() < 0.25,
        "expected decisive single-refractory value share flip: unconstrained={:.3}, binding={:.3}",
        split.unconstrained_single_refractory_share.value(),
        split.binding_single_refractory_share.value()
    );
}

#[test]
fn test_fourmile_dual_basis_ngm_transfer_price_wall_and_refusals() {
    let reg = LabelRegistry::new(["NGM"], ["W-FOURMILE-VENDIN"]).expect("label registry");
    let ngm_venture = reg.venture("NGM").expect("NGM venture");
    let fourmile_wall = reg.wall("W-FOURMILE-VENDIN").expect("Fourmile wall");

    let shadows = ProcessingShadowValues::new(true, usd_oz(480.0), usd_oz(460.0), usd_oz(260.0))
        .expect("shadows");
    let dual = build_fourmile_dual_basis_program(
        usdm(7.0),
        shadows,
        fourmile_wall.clone(),
        &PortfolioOptimizerConfig::default(),
    )
    .expect("dual basis program");

    let public_reader = Confidentiality::public();
    let ngm_partner_reader = Confidentiality::venture(ngm_venture);
    let wall_cleared_reader = Confidentiality::mnpi(fourmile_wall);

    // Public reader & NGM partner can read strictly Public basis.
    let pub_cert = dual
        .export_certificate(EvaluationBasis::Public, &public_reader)
        .expect("public reader sees Public basis");
    let ngm_pub_cert = dual
        .export_certificate(EvaluationBasis::Public, &ngm_partner_reader)
        .expect("NGM partner sees Public basis");
    assert_eq!(pub_cert.certificate_digest, ngm_pub_cert.certificate_digest);

    // BOTH Public reader AND NGM JV-partner reader MUST be refused (FMINE-REF-301) on Full basis
    // AND on Full-minus-Public delta (§11.7, E658).
    assert_eq!(
        dual.export_certificate(EvaluationBasis::Full, &public_reader)
            .expect_err("public reader blocked from Full")
            .code,
        RefusalCode::MnpiWall301.as_str()
    );
    assert_eq!(
        dual.export_certificate(EvaluationBasis::Full, &ngm_partner_reader)
            .expect_err("NGM partner blocked from walled Fourmile transfer-price valuation")
            .code,
        RefusalCode::MnpiWall301.as_str()
    );
    assert_eq!(
        dual.export_claim(EvaluationBasis::Full, &ngm_partner_reader)
            .expect_err("NGM partner blocked from Full Claim")
            .code,
        RefusalCode::MnpiWall301.as_str()
    );
    assert_eq!(
        dual.export_basis_delta(&public_reader)
            .expect_err("public reader blocked from basis delta")
            .code,
        RefusalCode::MnpiWall301.as_str()
    );
    assert_eq!(
        dual.export_basis_delta(&ngm_partner_reader)
            .expect_err("NGM partner blocked from basis delta")
            .code,
        RefusalCode::MnpiWall301.as_str()
    );

    // Wall-cleared internal reader accesses Full certificate, Full claim, and Full-Public delta.
    let full_cert = dual
        .export_certificate(EvaluationBasis::Full, &wall_cleared_reader)
        .expect("wall-cleared reader accesses Full");
    let pub_claim = dual
        .export_claim(EvaluationBasis::Public, &public_reader)
        .expect("public claim");
    let full_claim = dual
        .export_claim(EvaluationBasis::Full, &wall_cleared_reader)
        .expect("full claim");
    let delta_claim = dual
        .export_basis_delta(&wall_cleared_reader)
        .expect("wall-cleared reader accesses basis delta");
    pub_claim.check_id().expect("public claim id valid");
    full_claim.check_id().expect("full claim id valid");
    delta_claim.check_id().expect("delta claim id valid");
    assert_eq!(
        delta_claim.parents,
        vec![pub_claim.claim_id, full_claim.claim_id]
    );
    assert!(
        full_cert.expected_value_usd_m.value() > pub_cert.expected_value_usd_m.value(),
        "unreleased deep-silicified shift increases Full expected value"
    );
    assert!(
        (delta_claim.value
            - (full_cert.expected_value_usd_m.value() - pub_cert.expected_value_usd_m.value()))
        .abs()
            < 1.0e-12
    );

    // Refuses submodularity_spot_checks == 0 (PO-LODE-13 honesty guard).
    assert_eq!(
        optimize_drill_portfolio(
            &build_fourmile_problem(shadows, false).expect("base"),
            usdm(5.0),
            &PortfolioOptimizerConfig {
                submodularity_spot_checks: 0,
                ..PortfolioOptimizerConfig::default()
            }
        )
        .expect_err("submodularity_spot_checks==0 must refuse")
        .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // Fail-closed domain refusals (FMINE-REF-109).
    assert_eq!(
        Prob(Qty::new(1.0))
            .validate_detection()
            .expect_err("d=1.0 must refuse")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    assert_eq!(
        ProcessingShadowValues::new(true, usd_oz(400.0), usd_oz(300.0), usd_oz(350.0))
            .expect_err("roaster_binding with single<=double must refuse")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );
    let mut bad_prob = build_fourmile_problem(shadows, false).expect("base");
    bad_prob.pads[0].parents[0].wedges[0].detection_probs[0] = Qty::new(1.0);
    assert_eq!(
        optimize_drill_portfolio(&bad_prob, usdm(5.0), &PortfolioOptimizerConfig::default())
            .expect_err("detection_prob==1.0 must refuse")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // Brute-force guard refuses > MAX_BRUTE_FORCE_HOLES (21 holes).
    let mut wedges_21 = Vec::new();
    for i in 0..=MAX_BRUTE_FORCE_HOLES {
        wedges_21.push(WedgeHoleSpec {
            hole_id: format!("H-{i}"),
            incremental_cost_usd_m: Qty::new(1.0),
            detection_probs: vec![Qty::new(0.2)],
        });
    }
    let big_prob = DrillPortfolioProblem {
        n_targets: 1,
        shadow_values: shadows,
        pads: vec![PadSpec {
            pad_id: "PAD-BIG".to_string(),
            kind: PadKind::SurfacePad,
            earliest_year: 2026,
            setup_cost_usd_m: Qty::new(0.0),
            max_parents: None,
            parents: vec![ParentHoleSpec {
                parent_id: "PARENT-BIG".to_string(),
                setup_cost_usd_m: Qty::new(0.0),
                max_wedges: None,
                wedges: wedges_21,
            }],
        }],
        realizations: vec![PosteriorRealization {
            weight: Qty::new(1.0),
            targets: vec![DepositScenarioTarget {
                target_idx: 0,
                ore_feed: OreFeedClass::OxideCil,
                contained_oz_k: Qty::new(100.0),
                deal_net_share: Qty::new(1.0),
            }],
        }],
    };
    assert_eq!(
        solve_exact_brute_force(&big_prob, usdm(5.0))
            .expect_err("21 holes must refuse brute force")
            .code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // Zero budget produces valid empty portfolio with 0 upper bound.
    let zero_cert = optimize_drill_portfolio(
        &build_fourmile_problem(shadows, false).expect("base"),
        usdm(0.0),
        &PortfolioOptimizerConfig::default(),
    )
    .expect("zero budget");
    assert!(zero_cert.selected_hole_ids().is_empty());
    assert_eq!(zero_cert.expected_value_usd_m.value(), 0.0);
    assert_eq!(zero_cert.upper_bound_usd_m.value(), 0.0);
}

#[test]
fn test_fresh_eyes_regressions_knife_edge_budget_extreme_dual_and_zero_gain_holes() {
    // 1. Knife-edge floating-point budget (0.1 + 0.2 == 0.30000000000000004 > 0.3) must NOT
    //    abort greedy early when another strictly smaller hole fits inside the remaining budget.
    let shadows =
        ProcessingShadowValues::new(false, usd_oz(1000.0), usd_oz(1000.0), usd_oz(1000.0))
            .expect("shadows");
    let knife_problem = DrillPortfolioProblem {
        n_targets: 3,
        shadow_values: shadows,
        pads: vec![PadSpec {
            pad_id: "PAD-KNIFE".to_string(),
            kind: PadKind::SurfacePad,
            earliest_year: 2026,
            setup_cost_usd_m: Qty::new(0.0),
            max_parents: None,
            parents: vec![ParentHoleSpec {
                parent_id: "PARENT-KNIFE".to_string(),
                setup_cost_usd_m: Qty::new(0.0),
                max_wedges: None,
                wedges: vec![
                    WedgeHoleSpec {
                        hole_id: "H-FIRST".to_string(),
                        incremental_cost_usd_m: Qty::new(0.1),
                        detection_probs: vec![Qty::new(0.8), Qty::new(0.0), Qty::new(0.0)],
                    },
                    WedgeHoleSpec {
                        hole_id: "H-KNIFE-OVERSHOOT".to_string(),
                        incremental_cost_usd_m: Qty::new(0.2),
                        detection_probs: vec![Qty::new(0.0), Qty::new(0.7), Qty::new(0.0)],
                    },
                    WedgeHoleSpec {
                        hole_id: "H-SMALL-FITS".to_string(),
                        incremental_cost_usd_m: Qty::new(0.15),
                        detection_probs: vec![Qty::new(0.0), Qty::new(0.0), Qty::new(0.5)],
                    },
                    // Zero-gain hole exercises early-exit branch cleanly.
                    WedgeHoleSpec {
                        hole_id: "H-ZERO-GAIN".to_string(),
                        incremental_cost_usd_m: Qty::new(0.05),
                        detection_probs: vec![Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
                    },
                ],
            }],
        }],
        realizations: vec![PosteriorRealization {
            weight: Qty::new(1.0),
            targets: vec![
                DepositScenarioTarget {
                    target_idx: 0,
                    ore_feed: OreFeedClass::OxideCil,
                    contained_oz_k: Qty::new(10.0),
                    deal_net_share: Qty::new(1.0),
                },
                DepositScenarioTarget {
                    target_idx: 1,
                    ore_feed: OreFeedClass::OxideCil,
                    contained_oz_k: Qty::new(10.0),
                    deal_net_share: Qty::new(1.0),
                },
                DepositScenarioTarget {
                    target_idx: 2,
                    ore_feed: OreFeedClass::OxideCil,
                    contained_oz_k: Qty::new(10.0),
                    deal_net_share: Qty::new(1.0),
                },
            ],
        }],
    };
    let cert = optimize_drill_portfolio(
        &knife_problem,
        usdm(0.3),
        &PortfolioOptimizerConfig::default(),
    )
    .expect("knife-edge budget");
    let exact = solve_exact_brute_force(&knife_problem, usdm(0.3)).expect("exact knife-edge");
    assert!(cert.total_cost_usd_m.value() <= 0.3);
    assert_eq!(cert.selected_hole_ids(), vec!["H-FIRST", "H-SMALL-FITS"]);
    assert!(
        (cert.expected_value_usd_m.value() - exact.optimal_value_usd_m.value()).abs() < 1.0e-12
    );
    assert!(cert.upper_bound_usd_m.value() + 1.0e-12 >= exact.optimal_value_usd_m.value());

    // 2. Extreme scale where delta_h / c_h overflows f64 (1e200 / 1e-150 = inf) MUST still
    //    succeed cleanly using the exact convex upper bracket L(0) / budget!
    let extreme_problem = DrillPortfolioProblem {
        n_targets: 1,
        shadow_values: shadows,
        pads: vec![PadSpec {
            pad_id: "PAD-EXTREME".to_string(),
            kind: PadKind::SurfacePad,
            earliest_year: 2026,
            setup_cost_usd_m: Qty::new(1.0),
            max_parents: None,
            parents: vec![ParentHoleSpec {
                parent_id: "PARENT-EXTREME".to_string(),
                setup_cost_usd_m: Qty::new(0.0),
                max_wedges: None,
                wedges: vec![
                    WedgeHoleSpec {
                        hole_id: "H-TINY-COST".to_string(),
                        incremental_cost_usd_m: Qty::new(1.0e-150),
                        detection_probs: vec![Qty::new(0.5)],
                    },
                    WedgeHoleSpec {
                        hole_id: "H-SECOND".to_string(),
                        incremental_cost_usd_m: Qty::new(2.0),
                        detection_probs: vec![Qty::new(0.5)],
                    },
                ],
            }],
        }],
        realizations: vec![PosteriorRealization {
            weight: Qty::new(1.0),
            targets: vec![DepositScenarioTarget {
                target_idx: 0,
                ore_feed: OreFeedClass::OxideCil,
                contained_oz_k: Qty::new(1.0e200),
                deal_net_share: Qty::new(1.0),
            }],
        }],
    };
    let ext_cert = optimize_drill_portfolio(
        &extreme_problem,
        usdm(1.5),
        &PortfolioOptimizerConfig::default(),
    )
    .expect("convex bracket L(0)/B avoids ratio overflow");
    let ext_exact = solve_exact_brute_force(&extreme_problem, usdm(1.5)).expect("exact extreme");
    assert!(
        (ext_cert.expected_value_usd_m.value() - ext_exact.optimal_value_usd_m.value()).abs()
            <= 1.0e188
    );
    assert!(
        ext_cert.upper_bound_usd_m.value()
            >= ext_exact.optimal_value_usd_m.value() * (1.0 - 1.0e-12)
    );
    assert!(ext_cert.upper_bound_usd_m.value().is_finite());
}
