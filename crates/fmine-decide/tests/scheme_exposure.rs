#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Known-answer, exhaustive rational-grid, metamorphic, negative, and public-capture tests for
//! `BD-353` (`fmine-decide::bounds::scheme`, `BS-COD-02`, `E605–E608`).

use std::collections::BTreeMap;

use fmine_decide::bounds::scheme::{
    AdjustmentPolicy, AdmittedMetricBranch, ComponentOutcome, ImagePiece, LinearKnot,
    MetricDirection, MetricRef, PayoutSchedule, SchemeComponent, SchemeDisposition,
    SchemeEvalInput, SchemeSpec, StepTier, ThresholdOp, evaluate_scheme_exposure,
    public_circular_2026_aisc_ambiguity_spec,
};
use fmine_numerics::exact_feas::Rat;

fn q(s: &str) -> Rat {
    Rat::from_decimal_str(s).unwrap()
}

fn disclosed(id: &str) -> AdjustmentPolicy {
    AdjustmentPolicy::Disclosed {
        policy_id: id.to_string(),
        locator: "synthetic://schedule/v1#clause-1".to_string(),
        source_sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            .to_string(),
    }
}

#[test]
fn test_bd353_bs_cod_02_known_answer_two_point_set_never_midpoint() {
    // INFERENCE (BS-COD-02): Fixed components contribute 0.75. One component of weight 0.25 pays
    // 0 below normalised achievement 0.90 and 1 at or above (>=). Admitted achievement is [0.89, 0.91].
    // Exact image MUST be the two-point discrete set {0.75, 1.00}, NOT a single point 1.00 or [0.75, 1.00]!
    let spec = SchemeSpec {
        scheme_id: "synth.bs_cod_02@v1".to_string(),
        role_reviewed_version: "v1-reviewed".to_string(),
        components: vec![
            SchemeComponent {
                component_id: "fixed_other".to_string(),
                weight: q("0.75"),
                metric: MetricRef {
                    definition_id: "fixed.composite".to_string(),
                    expected_vintage: "FY2025".to_string(),
                    unit: "ratio".to_string(),
                    adjustment_policy: disclosed("fixed_none"),
                },
                direction: MetricDirection::HigherBetter,
                schedule: PayoutSchedule::Fixed {
                    clause_id: "clause_fixed_75".to_string(),
                    payout_factor: q("1"),
                },
            },
            SchemeComponent {
                component_id: "step_metric".to_string(),
                weight: q("0.25"),
                metric: MetricRef {
                    definition_id: "norm.achievement".to_string(),
                    expected_vintage: "FY2025".to_string(),
                    unit: "ratio".to_string(),
                    adjustment_policy: disclosed("disclosed_bridge"),
                },
                direction: MetricDirection::HigherBetter,
                schedule: PayoutSchedule::Step {
                    below_first_clause_id: "below_90".to_string(),
                    below_first_payout: q("0"),
                    tiers: vec![StepTier {
                        clause_id: "ge_90_cliff".to_string(),
                        threshold: q("0.90"),
                        op: ThresholdOp::AtOrBetter,
                        payout_factor: q("1"),
                    }],
                    floor: q("0"),
                    cap: q("1"),
                },
            },
        ],
    };

    let mut branches = BTreeMap::new();
    branches.insert(
        "step_metric".to_string(),
        vec![AdmittedMetricBranch {
            branch_id: "rounding_band".to_string(),
            definition_id: "norm.achievement".to_string(),
            vintage: "FY2025".to_string(),
            unit: "ratio".to_string(),
            lower: q("0.89"),
            upper: q("0.91"),
            source_locator: "synth://table1#r1".to_string(),
        }],
    );

    let eval = evaluate_scheme_exposure(
        &spec,
        &SchemeEvalInput {
            branches_by_component: branches,
        },
    )
    .unwrap();

    assert_eq!(eval.disposition, SchemeDisposition::Resolved);
    assert_eq!(eval.combined_branches.len(), 1);
    let img = &eval.combined_branches[0].scheme_image;
    assert!(
        !img.is_single_point(),
        "range straddling threshold must NEVER collapse to a point"
    );
    assert_eq!(
        img.pieces(),
        &[
            ImagePiece {
                lower: q("0.75"),
                upper: q("0.75"),
            },
            ImagePiece {
                lower: q("1.00"),
                upper: q("1.00"),
            },
        ],
        "exact image must be the discrete two-point set {{0.75, 1.00}}"
    );
    assert_eq!(eval.combined_branches[0].crossed_breakpoints.len(), 1);
    assert_eq!(
        eval.combined_branches[0].crossed_breakpoints[0].clause_id,
        "ge_90_cliff"
    );

    // Structured NDJSON logs must include {component, branch, interval, breakpoints_crossed, image}.
    let ndjson = eval.render_logs_ndjson();
    assert!(ndjson.contains("\"component\":\"step_metric\""));
    assert!(ndjson.contains("\"breakpoints_crossed\":\"ge_90_cliff\""));
    assert!(ndjson.contains("3/4") || ndjson.contains("1/4"));
}

#[test]
fn test_bd353_ties_ge_vs_gt_lower_is_better_and_exhaustive_rational_grid() {
    // Test >= vs > at exact tie points, lower-is-better AISC, non-monotone linear kinks, and
    // compare exact interval images against independent point-by-point evaluation on a dense grid.
    for (op, expected_at_tie) in [
        (ThresholdOp::AtOrBetter, q("1")),
        (ThresholdOp::StrictlyBetter, q("0")),
    ] {
        let spec = SchemeSpec {
            scheme_id: "synth.tie_check@v1".to_string(),
            role_reviewed_version: "v1".to_string(),
            components: vec![SchemeComponent {
                component_id: "aisc".to_string(),
                weight: q("1"),
                metric: MetricRef {
                    definition_id: "aisc.gold".to_string(),
                    expected_vintage: "FY2025".to_string(),
                    unit: "USD/oz".to_string(),
                    adjustment_policy: disclosed("aisc_policy"),
                },
                direction: MetricDirection::LowerBetter,
                schedule: PayoutSchedule::Step {
                    below_first_clause_id: "above_1400".to_string(),
                    below_first_payout: q("0"),
                    tiers: vec![StepTier {
                        clause_id: "at_1400".to_string(),
                        threshold: q("1400"),
                        op,
                        payout_factor: q("1"),
                    }],
                    floor: q("0"),
                    cap: q("2"),
                },
            }],
        };
        let mut branches = BTreeMap::new();
        branches.insert(
            "aisc".to_string(),
            vec![AdmittedMetricBranch {
                branch_id: "exact_tie".to_string(),
                definition_id: "aisc.gold".to_string(),
                vintage: "FY2025".to_string(),
                unit: "USD/oz".to_string(),
                lower: q("1400"),
                upper: q("1400"),
                source_locator: "synth://aisc".to_string(),
            }],
        );
        let eval = evaluate_scheme_exposure(
            &spec,
            &SchemeEvalInput {
                branches_by_component: branches,
            },
        )
        .unwrap();
        assert_eq!(
            eval.combined_branches[0].scheme_image.pieces(),
            &[ImagePiece {
                lower: expected_at_tie,
                upper: expected_at_tie,
            }]
        );
    }

    // Exhaustive rational grid over a non-monotone capped piecewise-linear lower-is-better schedule:
    // Knots (worse -> better AISC): 1600 -> 0.0, 1500 -> 1.8 (capped at 1.5!), 1400 -> 0.8 (non-monotone dip!), 1300 -> 2.0 (capped at 1.5!).
    let spec = SchemeSpec {
        scheme_id: "synth.nonmonotone_aisc@v1".to_string(),
        role_reviewed_version: "v1".to_string(),
        components: vec![SchemeComponent {
            component_id: "aisc".to_string(),
            weight: q("1"),
            metric: MetricRef {
                definition_id: "aisc.gold".to_string(),
                expected_vintage: "FY2025".to_string(),
                unit: "USD/oz".to_string(),
                adjustment_policy: disclosed("aisc_policy"),
            },
            direction: MetricDirection::LowerBetter,
            schedule: PayoutSchedule::PiecewiseLinear {
                below_first_clause_id: "worse_1600".to_string(),
                below_first_payout: q("0.1"),
                above_last_clause_id: "better_1300".to_string(),
                above_last_payout: q("1.5"),
                knots: vec![
                    LinearKnot {
                        clause_id: "k1600".to_string(),
                        metric_value: q("1600"),
                        payout_factor: q("0.0"),
                    },
                    LinearKnot {
                        clause_id: "k1500".to_string(),
                        metric_value: q("1500"),
                        payout_factor: q("1.8"),
                    },
                    LinearKnot {
                        clause_id: "k1400".to_string(),
                        metric_value: q("1400"),
                        payout_factor: q("0.8"),
                    },
                    LinearKnot {
                        clause_id: "k1300".to_string(),
                        metric_value: q("1300"),
                        payout_factor: q("2.0"),
                    },
                ],
                floor: q("0.2"),
                cap: q("1.5"),
            },
        }],
    };

    // Independent oracle function f_oracle(x) for any exact rational x.
    let f_oracle = |x: Rat| -> Rat {
        let raw = if x.checked_cmp(q("1600")).unwrap().is_gt() {
            q("0.1")
        } else if x.checked_cmp(q("1500")).unwrap().is_ge() {
            // 1600 -> 0.0, 1500 -> 1.8
            let frac = q("1600")
                .checked_sub(x)
                .unwrap()
                .checked_div(q("100"))
                .unwrap();
            frac.checked_mul(q("1.8")).unwrap()
        } else if x.checked_cmp(q("1400")).unwrap().is_ge() {
            // 1500 -> 1.8, 1400 -> 0.8
            let frac = q("1500")
                .checked_sub(x)
                .unwrap()
                .checked_div(q("100"))
                .unwrap();
            q("1.8").checked_sub(frac).unwrap()
        } else if x.checked_cmp(q("1300")).unwrap().is_ge() {
            // 1400 -> 0.8, 1300 -> 2.0
            let frac = q("1400")
                .checked_sub(x)
                .unwrap()
                .checked_div(q("100"))
                .unwrap();
            q("0.8")
                .checked_add(frac.checked_mul(q("1.2")).unwrap())
                .unwrap()
        } else {
            q("1.5")
        };
        let lo = if raw.checked_cmp(q("0.2")).unwrap().is_lt() {
            q("0.2")
        } else {
            raw
        };
        if lo.checked_cmp(q("1.5")).unwrap().is_gt() {
            q("1.5")
        } else {
            lo
        }
    };

    // Check every interval [a, b] on a 25-unit grid from 1250 to 1650!
    let grid: Vec<Rat> = (0..=16)
        .map(|i| Rat::from_integer(1_250 + i * 25))
        .collect();
    for (ia, &a) in grid.iter().enumerate() {
        for &b in &grid[ia..] {
            let mut branches = BTreeMap::new();
            branches.insert(
                "aisc".to_string(),
                vec![AdmittedMetricBranch {
                    branch_id: "g".to_string(),
                    definition_id: "aisc.gold".to_string(),
                    vintage: "FY2025".to_string(),
                    unit: "USD/oz".to_string(),
                    lower: a,
                    upper: b,
                    source_locator: "grid".to_string(),
                }],
            );
            let eval = evaluate_scheme_exposure(
                &spec,
                &SchemeEvalInput {
                    branches_by_component: branches,
                },
            )
            .unwrap();
            let img = &eval.combined_branches[0].scheme_image;
            // Every sample point x in [a, b] on a 5-unit fine subgrid must lie in `img`!
            let mut x = a;
            while x.checked_cmp(b).unwrap().is_le() {
                let y = f_oracle(x);
                let in_img = img.pieces().iter().any(|p| {
                    p.lower.checked_cmp(y).unwrap().is_le()
                        && y.checked_cmp(p.upper).unwrap().is_le()
                });
                assert!(
                    in_img,
                    "oracle value f({x:?}) = {y:?} missing from image {img:?} for [{a:?}, {b:?}]"
                );
                x = x.checked_add(Rat::from_integer(5)).unwrap();
            }
        }
    }
}

#[test]
fn test_bd353_metamorphic_unit_scale_invariance_and_narrowing_monotonicity() {
    // 1. Unit-change invariance: $/oz expressed in cents/oz (x100) must yield bit-identical image pieces!
    let make_spec = |unit: &str, scale: i128| {
        let s = Rat::from_integer(scale);
        SchemeSpec {
            scheme_id: format!("synth.scale_{scale}@v1"),
            role_reviewed_version: "v1".to_string(),
            components: vec![SchemeComponent {
                component_id: "aisc".to_string(),
                weight: q("0.5"),
                metric: MetricRef {
                    definition_id: "aisc.gold".to_string(),
                    expected_vintage: "FY2025".to_string(),
                    unit: unit.to_string(),
                    adjustment_policy: disclosed("p1"),
                },
                direction: MetricDirection::LowerBetter,
                schedule: PayoutSchedule::PiecewiseLinear {
                    below_first_clause_id: "below".to_string(),
                    below_first_payout: q("0"),
                    above_last_clause_id: "above".to_string(),
                    above_last_payout: q("2"),
                    knots: vec![
                        LinearKnot {
                            clause_id: "k1".to_string(),
                            metric_value: q("1565").checked_mul(s).unwrap(),
                            payout_factor: q("0"),
                        },
                        LinearKnot {
                            clause_id: "k2".to_string(),
                            metric_value: q("1423").checked_mul(s).unwrap(),
                            payout_factor: q("1"),
                        },
                        LinearKnot {
                            clause_id: "k3".to_string(),
                            metric_value: q("1352").checked_mul(s).unwrap(),
                            payout_factor: q("2"),
                        },
                    ],
                    floor: q("0"),
                    cap: q("2"),
                },
            }],
        }
    };

    let run_one = |unit: &str, scale: i128, lo: Rat, hi: Rat| {
        let s = Rat::from_integer(scale);
        let mut branches = BTreeMap::new();
        branches.insert(
            "aisc".to_string(),
            vec![AdmittedMetricBranch {
                branch_id: "b1".to_string(),
                definition_id: "aisc.gold".to_string(),
                vintage: "FY2025".to_string(),
                unit: unit.to_string(),
                lower: lo.checked_mul(s).unwrap(),
                upper: hi.checked_mul(s).unwrap(),
                source_locator: "synth".to_string(),
            }],
        );
        evaluate_scheme_exposure(
            &make_spec(unit, scale),
            &SchemeEvalInput {
                branches_by_component: branches,
            },
        )
        .unwrap()
    };

    let usd = run_one("USD/oz", 1, q("1380"), q("1490"));
    let cents = run_one("cents/oz", 100, q("1380"), q("1490"));
    assert_eq!(
        usd.combined_branches[0].scheme_image, cents.combined_branches[0].scheme_image,
        "pure unit scaling $/oz -> cents/oz must preserve exact image"
    );

    // 2. Narrowing input NEVER enlarges the image!
    let wide = run_one("USD/oz", 1, q("1340"), q("1580"));
    for (lo, hi) in [
        ("1340", "1500"),
        ("1400", "1580"),
        ("1410", "1440"),
        ("1423", "1423"),
        ("1352", "1355"),
    ] {
        let narrow = run_one("USD/oz", 1, q(lo), q(hi));
        assert!(
            narrow.combined_branches[0]
                .scheme_image
                .is_subset_of(&wide.combined_branches[0].scheme_image)
                .unwrap(),
            "narrowed interval [{lo}, {hi}] must be a subset of wide image"
        );
    }
}

#[test]
fn test_bd353_negative_guards_and_2026_circular_aisc_ambiguity_warning_e608() {
    // 1. Public 2026 Circular gold AISC capture (E605-E608): unresolved $1,637 -> $1,423 bridge
    // MUST yield AmbiguityWarning naming E608 and emit NO combined factor!
    let pub_spec = public_circular_2026_aisc_ambiguity_spec().unwrap();
    let pub_eval = evaluate_scheme_exposure(
        &pub_spec,
        &SchemeEvalInput {
            branches_by_component: BTreeMap::new(),
        },
    )
    .unwrap();
    assert_eq!(pub_eval.disposition, SchemeDisposition::AmbiguityWarning);
    assert!(pub_eval.combined_branches.is_empty());
    assert!(pub_eval.overall_union_image.is_none());
    assert_eq!(pub_eval.ambiguity_warnings.len(), 1);
    assert!(pub_eval.ambiguity_warnings[0].contains("E608"));
    assert!(matches!(
        &pub_eval.components[0],
        ComponentOutcome::Unresolved { component_id, .. } if component_id == "gold_aisc"
    ));

    // 2. Wrong metric vintage MUST refuse (FMINE-REF-502).
    let base_spec = SchemeSpec {
        scheme_id: "synth.vintage_check@v1".to_string(),
        role_reviewed_version: "v1".to_string(),
        components: vec![SchemeComponent {
            component_id: "geo".to_string(),
            weight: q("0.25"),
            metric: MetricRef {
                definition_id: "geo.koz.reserve_deck_1500_325".to_string(),
                expected_vintage: "FY2025-final".to_string(),
                unit: "koz".to_string(),
                adjustment_policy: disclosed("e606_reserve_deck"),
            },
            direction: MetricDirection::HigherBetter,
            schedule: PayoutSchedule::Step {
                below_first_clause_id: "below".to_string(),
                below_first_payout: q("0"),
                tiers: vec![StepTier {
                    clause_id: "target".to_string(),
                    threshold: q("4000"),
                    op: ThresholdOp::AtOrBetter,
                    payout_factor: q("1"),
                }],
                floor: q("0"),
                cap: q("2"),
            },
        }],
    };
    let mut wrong_vintage = BTreeMap::new();
    wrong_vintage.insert(
        "geo".to_string(),
        vec![AdmittedMetricBranch {
            branch_id: "stale".to_string(),
            definition_id: "geo.koz.reserve_deck_1500_325".to_string(),
            vintage: "FY2024-stale".to_string(),
            unit: "koz".to_string(),
            lower: q("4100"),
            upper: q("4100"),
            source_locator: "synth".to_string(),
        }],
    );
    let err = evaluate_scheme_exposure(
        &base_spec,
        &SchemeEvalInput {
            branches_by_component: wrong_vintage,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, "FMINE-REF-502");

    // 3. Safety / critical-control gate MUST refuse under G-HELM-1 (FMINE-REF-109).
    let safety_spec = SchemeSpec {
        scheme_id: "synth.bad_safety_pricing@v1".to_string(),
        role_reviewed_version: "v1".to_string(),
        components: vec![SchemeComponent {
            component_id: "safety_trifr".to_string(),
            weight: q("0.10"),
            metric: MetricRef {
                definition_id: "safety.trifr".to_string(),
                expected_vintage: "FY2025".to_string(),
                unit: "rate".to_string(),
                adjustment_policy: disclosed("none"),
            },
            direction: MetricDirection::LowerBetter,
            schedule: PayoutSchedule::Fixed {
                clause_id: "c1".to_string(),
                payout_factor: q("1"),
            },
        }],
    };
    let safety_err = evaluate_scheme_exposure(
        &safety_spec,
        &SchemeEvalInput {
            branches_by_component: BTreeMap::new(),
        },
    )
    .unwrap_err();
    assert_eq!(safety_err.code, "FMINE-REF-109");
}
