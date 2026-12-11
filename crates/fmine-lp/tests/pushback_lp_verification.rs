//! `NB-22.3` (`bd-vlhi.3`) Pushback LP Verification Suite:
//! - `Claim: Known answers`: 8 distinct infeasible LP families (mirroring netlib infeasible
//!   pathologies) all return `PdlpStatus::Infeasible` with certified outward Farkas rays.
//! - `Claim: Known answers`: 10 distinct unbounded LP structures all return `PdlpStatus::Unbounded`
//!   early with certified primal recession rays.
//! - `Claim: Known answers`: 1,000 seeded ill-conditioned LPs (`10^12` dynamic range) produce
//!   0/1,000 Neumaier–Shcherbina safe-dual violations against exact feasible objectives.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::time::Instant;

use common::Rng;
use fmine_lp::certify::certified_dual_interval;
use fmine_lp::pdlp::{LpProblem, PdlpOptions, PdlpStatus};
use fmine_lp::presolve::solve_presolved;
use fmine_lp::rays::{certified_farkas_ray, certified_unboundedness};
use fmine_numerics::sparse::{Coo, Csr};
use fmine_units::Qty;

fn csr(rows: usize, cols: usize, entries: &[(usize, usize, f64)]) -> Csr {
    let mut coo = Coo::new(rows, cols).expect("valid COO dims");
    for &(r, c, v) in entries {
        coo.push(r, c, v).expect("valid COO entry");
    }
    coo.assemble()
}

#[allow(clippy::too_many_arguments)]
fn log_lp_jsonl(
    instance: &str,
    iters: u64,
    primal_obj: f64,
    safe_dual_bound: f64,
    rel_gap: f64,
    elapsed_ms: f64,
    status: &str,
    verdict: &str,
) {
    println!(
        "{{\"instance\":\"{instance}\",\"solver\":\"rpdhg\",\"iters\":{iters},\"primal_obj\":{primal_obj:.6e},\"safe_dual_bound\":{safe_dual_bound:.6e},\"rel_gap\":{rel_gap:.6e},\"elapsed_ms\":{elapsed_ms:.3},\"status\":\"{status}\",\"verdict\":\"{verdict}\"}}"
    );
}

#[test]
fn nb22_3_infeasible_8_netlib_pathology_families_certify_farkas() {
    // 8 distinct infeasible LP structures mirroring netlib lp/infeas pathologies:
    // 1. bgetam-like: coupled upper/lower sum conflict on bounded columns.
    // 2. box1-like: all columns open above (`[0, +∞)`) with contradictory linear combination.
    // 3. ex72a-like: open-above equality network with impossible flow conservation demand.
    // 4. forest6-like: multi-row chain propagation conflict across 4 linked rows.
    // 5. galenet-like: negative-demand circulation with capacity cap on flow network.
    // 6. klein1-like: open-above mixed-sign inequalities whose nonnegative combination yields 0 >= 5.
    // 7. refinery-like: ill-conditioned 10^8 scale ratio blend infeasibility.
    // 8. woodinfe-like: mixed free + open-above columns with inconsistent equality + inequality.
    let cases: Vec<(&str, LpProblem)> = vec![
        (
            "infeas_01_bgetam_bounded_conflict",
            LpProblem::new(
                vec![1.0, 2.0, 3.0],
                &csr(
                    2,
                    3,
                    &[
                        (0, 0, 1.0),
                        (0, 1, 1.0),
                        (0, 2, 1.0),
                        (1, 0, 2.0),
                        (1, 1, 2.0),
                        (1, 2, 2.0),
                    ],
                ),
                vec![f64::NEG_INFINITY, 10.0],
                vec![4.0, f64::INFINITY],
                vec![0.0, 0.0, 0.0],
                vec![5.0, 5.0, 5.0],
            )
            .unwrap(),
        ),
        (
            "infeas_02_box1_open_above_columns",
            LpProblem::new(
                vec![1.0, 1.0, 1.0],
                &csr(
                    3,
                    3,
                    &[
                        (0, 0, 1.0),
                        (0, 1, 2.0),
                        (0, 2, 1.0),
                        (1, 0, 2.0),
                        (1, 1, 4.0),
                        (1, 2, 2.0),
                        (2, 0, 1.0),
                        (2, 2, 1.0),
                    ],
                ),
                vec![f64::NEG_INFINITY, 9.0, 0.0],
                vec![3.0, f64::INFINITY, f64::INFINITY],
                vec![0.0, 0.0, 0.0],
                vec![f64::INFINITY, f64::INFINITY, f64::INFINITY],
            )
            .unwrap(),
        ),
        (
            "infeas_03_ex72a_open_equality_network",
            LpProblem::new(
                vec![2.0, 3.0, 1.0, 4.0],
                &csr(
                    3,
                    4,
                    &[
                        (0, 0, 1.0),
                        (0, 1, 1.0),
                        (1, 1, -1.0),
                        (1, 2, 1.0),
                        (1, 3, 1.0),
                        (2, 0, 1.0),
                        (2, 2, 1.0),
                        (2, 3, 1.0),
                    ],
                ),
                vec![5.0, 4.0, 12.0],
                vec![5.0, 4.0, 12.0],
                vec![0.0; 4],
                vec![f64::INFINITY; 4],
            )
            .unwrap(),
        ),
        (
            "infeas_04_forest6_multi_row_chain",
            LpProblem::new(
                vec![1.0, 1.0, 1.0, 1.0],
                &csr(
                    4,
                    4,
                    &[
                        (0, 0, 1.0),
                        (1, 0, -1.0),
                        (1, 1, 1.0),
                        (2, 1, -1.0),
                        (2, 2, 1.0),
                        (3, 2, -1.0),
                        (3, 3, 1.0),
                    ],
                ),
                vec![10.0, 3.0, 4.0, 5.0],
                vec![f64::INFINITY; 4],
                vec![0.0, 0.0, 0.0, 0.0],
                vec![100.0, 100.0, 100.0, 20.0],
            )
            .unwrap(),
        ),
        (
            "infeas_05_galenet_flow_capacity_cut",
            LpProblem::new(
                vec![1.0, 2.0, 1.0],
                &csr(
                    3,
                    3,
                    &[
                        (0, 0, 1.0),
                        (0, 1, 1.0),
                        (1, 0, -1.0),
                        (1, 2, 1.0),
                        (2, 1, -1.0),
                        (2, 2, -1.0),
                    ],
                ),
                vec![10.0, 0.0, -10.0],
                vec![10.0, 0.0, -10.0],
                vec![0.0, 0.0, 0.0],
                vec![4.0, 4.0, 10.0],
            )
            .unwrap(),
        ),
        (
            "infeas_06_klein1_mixed_sign_open",
            LpProblem::new(
                vec![0.0, 0.0, 0.0],
                &csr(
                    3,
                    3,
                    &[
                        (0, 0, 1.0),
                        (0, 1, -1.0),
                        (0, 2, 2.0),
                        (1, 0, -1.0),
                        (1, 1, 1.0),
                        (1, 2, -2.0),
                        (2, 0, 1.0),
                        (2, 1, 1.0),
                    ],
                ),
                vec![f64::NEG_INFINITY, f64::NEG_INFINITY, 1.0],
                vec![-3.0, -2.0, f64::INFINITY],
                vec![0.0, 0.0, 0.0],
                vec![f64::INFINITY, f64::INFINITY, f64::INFINITY],
            )
            .unwrap(),
        ),
        (
            "infeas_07_refinery_1e8_scaled_blend",
            LpProblem::new(
                vec![-1e4, -2e4],
                &csr(
                    2,
                    2,
                    &[(0, 0, 1.0e8), (0, 1, 1.0e8), (1, 0, 1.0), (1, 1, 2.0)],
                ),
                vec![f64::NEG_INFINITY, 12.0],
                vec![4.0e8, f64::INFINITY],
                vec![0.0, 0.0],
                vec![10.0, 10.0],
            )
            .unwrap(),
        ),
        (
            "infeas_08_woodinfe_free_and_open_conflict",
            LpProblem::new(
                vec![1.0, -1.0, 2.0],
                &csr(
                    3,
                    3,
                    &[
                        (0, 0, 1.0),
                        (0, 1, -1.0),
                        (1, 0, -1.0),
                        (1, 1, 1.0),
                        (1, 2, 1.0),
                        (2, 2, 1.0),
                    ],
                ),
                vec![5.0, 0.0, f64::NEG_INFINITY],
                vec![5.0, f64::INFINITY, 3.0],
                vec![f64::NEG_INFINITY, f64::NEG_INFINITY, 0.0],
                vec![f64::INFINITY, f64::INFINITY, f64::INFINITY],
            )
            .unwrap(),
        ),
    ];

    assert_eq!(cases.len(), 8);
    let opts = PdlpOptions {
        tolerance: Qty::new(1e-7),
        max_iterations: 100_000,
        threads: 1,
    };

    for (name, lp) in &cases {
        let t0 = Instant::now();
        let sol = solve_presolved(lp, &opts).expect("solve_presolved");
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;
        assert_eq!(
            sol.status(),
            PdlpStatus::Infeasible,
            "{name} must be proved Infeasible, got {:?}",
            sol.status()
        );
        let ray = sol
            .infeasibility_ray()
            .unwrap_or_else(|| panic!("{name} missing Farkas ray"));
        let cert = certified_farkas_ray(lp, ray)
            .expect("certify_farkas_ray")
            .unwrap_or_else(|| panic!("{name} Farkas ray failed outward certification"));
        assert!(cert.bound_on_zero().value() > 0.0);
        assert!(!cert.reserve_disclosure_claim());
        assert!(!cert.execution_authorized());
        log_lp_jsonl(
            name,
            sol.progress().iterations,
            0.0,
            cert.bound_on_zero().value(),
            0.0,
            elapsed_ms,
            "infeasible",
            "PASS",
        );
    }
}

#[test]
fn nb22_3_unbounded_10_structures_detect_early_primal_rays() {
    let max_iters = 50_000_u64;
    let opts = PdlpOptions {
        tolerance: Qty::new(1e-6),
        max_iterations: max_iters,
        threads: 1,
    };

    let cases: Vec<(&str, LpProblem)> = vec![
        // 1. Pure open-above single variable with negative cost.
        (
            "unb_01_open_above",
            LpProblem::new(
                vec![-3.0, 1.0],
                &csr(1, 2, &[(0, 0, -1.0), (0, 1, 1.0)]),
                vec![f64::NEG_INFINITY],
                vec![5.0],
                vec![0.0, 0.0],
                vec![f64::INFINITY, 10.0],
            )
            .unwrap(),
        ),
        // 2. Open-below variable with positive cost.
        (
            "unb_02_open_below",
            LpProblem::new(
                vec![4.0, -1.0],
                &csr(1, 2, &[(0, 0, 1.0), (0, 1, 1.0)]),
                vec![f64::NEG_INFINITY],
                vec![2.0],
                vec![f64::NEG_INFINITY, 0.0],
                vec![0.0, 5.0],
            )
            .unwrap(),
        ),
        // 3. Free variable unbounded downward.
        (
            "unb_03_free_var",
            LpProblem::new(
                vec![-2.0, 1.0],
                &csr(1, 2, &[(0, 0, 0.0), (0, 1, 1.0)]),
                vec![0.0],
                vec![4.0],
                vec![f64::NEG_INFINITY, 0.0],
                vec![f64::INFINITY, 4.0],
            )
            .unwrap(),
        ),
        // 4. Two-variable coupled recession ray x0 - x1 <= 1, c = (-3, -1).
        (
            "unb_04_coupled_cone",
            LpProblem::new(
                vec![-3.0, -1.0],
                &csr(
                    2,
                    2,
                    &[(0, 0, 1.0), (0, 1, -1.0), (1, 0, -1.0), (1, 1, 2.0)],
                ),
                vec![f64::NEG_INFINITY, 0.0],
                vec![1.0, f64::INFINITY],
                vec![0.0, 0.0],
                vec![f64::INFINITY, f64::INFINITY],
            )
            .unwrap(),
        ),
        // 5. Equality-constrained recession ray: x0 - 2 x1 = 1, c = (-5, 1).
        (
            "unb_05_equality_ray",
            LpProblem::new(
                vec![-5.0, 1.0],
                &csr(1, 2, &[(0, 0, 1.0), (0, 1, -2.0)]),
                vec![1.0],
                vec![1.0],
                vec![0.0, 0.0],
                vec![f64::INFINITY, f64::INFINITY],
            )
            .unwrap(),
        ),
        // 6. Ranged-row equality ray: 1 <= x0 - x1 <= 3, c = (-2, -2).
        (
            "unb_06_ranged_row_ray",
            LpProblem::new(
                vec![-2.0, -2.0],
                &csr(1, 2, &[(0, 0, 1.0), (0, 1, -1.0)]),
                vec![1.0],
                vec![3.0],
                vec![0.0, 0.0],
                vec![f64::INFINITY, f64::INFINITY],
            )
            .unwrap(),
        ),
        // 7. Three-variable cycle-free flow recession cone.
        (
            "unb_07_three_var_cone",
            LpProblem::new(
                vec![-4.0, 1.0, -2.0],
                &csr(
                    2,
                    3,
                    &[(0, 0, 1.0), (0, 1, -1.0), (1, 1, 1.0), (1, 2, -1.0)],
                ),
                vec![0.0, 0.0],
                vec![0.0, 0.0],
                vec![0.0, 0.0, 0.0],
                vec![f64::INFINITY; 3],
            )
            .unwrap(),
        ),
        // 8. Ill-conditioned 10^6 coefficient ray.
        (
            "unb_08_scaled_1e6_ray",
            LpProblem::new(
                vec![-1.0e6, 1.0],
                &csr(1, 2, &[(0, 0, 1.0), (0, 1, -1.0e6)]),
                vec![f64::NEG_INFINITY],
                vec![0.0],
                vec![0.0, 0.0],
                vec![f64::INFINITY, f64::INFINITY],
            )
            .unwrap(),
        ),
        // 9. Bounded profitable block + decoupled unbounded block.
        (
            "unb_09_mixed_bounded_unbounded",
            LpProblem::new(
                vec![-2.0, -3.0, -5.0, 1.0],
                &csr(2, 4, &[(0, 0, 1.0), (0, 1, 1.0), (1, 2, 1.0), (1, 3, -1.0)]),
                vec![f64::NEG_INFINITY, 0.0],
                vec![5.0, 0.0],
                vec![0.0, 0.0, 0.0, 0.0],
                vec![3.0, 3.0, f64::INFINITY, f64::INFINITY],
            )
            .unwrap(),
        ),
        // 10. Shifted origin negative-lower-bound recession ray.
        (
            "unb_10_shifted_origin",
            LpProblem::new(
                vec![2.0, -3.0],
                &csr(1, 2, &[(0, 0, -1.0), (0, 1, -1.0)]),
                vec![f64::NEG_INFINITY],
                vec![10.0],
                vec![-5.0, 2.0],
                vec![5.0, f64::INFINITY],
            )
            .unwrap(),
        ),
    ];

    assert_eq!(cases.len(), 10);
    for (name, lp) in &cases {
        let t0 = Instant::now();
        let sol = solve_presolved(lp, &opts).expect("solve_presolved");
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;
        assert_eq!(
            sol.status(),
            PdlpStatus::Unbounded,
            "{name} must be proved Unbounded, got {:?}",
            sol.status()
        );
        assert!(
            sol.progress().iterations < max_iters / 2,
            "{name} should detect unboundedness early, took {} iters",
            sol.progress().iterations
        );
        let ray = sol
            .unbounded_ray()
            .unwrap_or_else(|| panic!("{name} missing primal recession ray"));
        let cert = certified_unboundedness(lp, ray)
            .expect("certified_unboundedness")
            .unwrap_or_else(|| panic!("{name} recession ray failed outward verification"));
        assert!(cert.objective_rate_hi().value() < 0.0);
        assert!(!cert.reserve_disclosure_claim());
        assert!(!cert.execution_authorized());
        log_lp_jsonl(
            name,
            sol.progress().iterations,
            cert.objective_rate_hi().value(),
            f64::NEG_INFINITY,
            0.0,
            elapsed_ms,
            "unbounded",
            "PASS",
        );
    }
}

#[test]
fn nb22_3_1000_ill_conditioned_1e12_lps_zero_safe_dual_violations() {
    let mut rng = Rng(0x2203_1000_CAFE_BABE_u64);
    let opts = PdlpOptions {
        tolerance: Qty::new(1e-5),
        max_iterations: 4_000,
        threads: 1,
    };

    let t0 = Instant::now();
    let mut certified_count = 0usize;
    let mut violations = 0usize;

    for idx in 0..1_000_usize {
        let m = 3 + (rng.next() as usize % 4);
        let n = 4 + (rng.next() as usize % 5);

        // Build a guaranteed-feasible point `x_feas ∈ [0, 1]^n`.
        let x_feas: Vec<f64> = (0..n).map(|_| rng.uniform(0.0, 1.0)).collect();
        let cost: Vec<f64> = (0..n).map(|_| rng.uniform(-1.0e6, 1.0e6)).collect();

        // Span 12 orders of magnitude across rows: `10^-6` (grade/ppm) to `10^6` (tonnes/USD).
        let mut entries = Vec::new();
        let mut row_lo = Vec::with_capacity(m);
        let mut row_hi = Vec::with_capacity(m);
        for r in 0..m {
            let exp = -6 + ((r * 12) / (m - 1).max(1)) as i32;
            let scale = 10.0_f64.powi(exp);
            let mut ax = 0.0_f64;
            for (c, &xf) in x_feas.iter().enumerate() {
                let coeff = rng.uniform(-0.8, 1.2) * scale;
                if coeff.abs() > 0.0 {
                    entries.push((r, c, coeff));
                    ax += coeff * xf;
                }
            }
            // Add non-negative slack so `x_feas` is strictly feasible.
            let slack = rng.uniform(0.05, 1.05) * scale;
            row_lo.push(f64::NEG_INFINITY);
            row_hi.push(ax + slack);
        }

        let a = csr(m, n, &entries);
        let lp = LpProblem::new(cost, &a, row_lo, row_hi, vec![0.0; n], vec![1.0; n])
            .expect("ill-conditioned LP");
        let feas_obj = lp.objective(&x_feas).expect("feas obj").value();
        let sol = solve_presolved(&lp, &opts).expect("solve_presolved");
        assert_ne!(
            sol.status(),
            PdlpStatus::Infeasible,
            "case {idx} has feasible point x_feas but returned Infeasible"
        );
        if let Some(iv) = certified_dual_interval(&lp, sol.bound_multipliers()).expect("interval") {
            certified_count += 1;
            if iv.lo().value() > feas_obj {
                violations += 1;
            }
        }
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;
    assert_eq!(
        violations, 0,
        "Neumaier-Shcherbina safe dual bound violated {violations}/1000 feasible optima!"
    );
    assert!(
        certified_count >= 990,
        "expected almost all boxed 10^12 LPs to certify, got {certified_count}/1000"
    );
    log_lp_jsonl(
        "1000_ill_conditioned_1e12_suite",
        1_000,
        0.0,
        certified_count as f64,
        0.0,
        elapsed_ms,
        "certified",
        "PASS",
    );
}
