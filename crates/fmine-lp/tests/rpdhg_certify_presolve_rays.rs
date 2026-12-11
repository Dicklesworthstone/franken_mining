//! Comprehensive verification for `NB-22.1` (`bd-vlhi.1`):
//! 1. Modified Ruiz L∞ + Pock–Chambolle α = 1 equilibration on 10¹² mixed-unit mining constraints.
//! 2. Deterministic presolve (empty/free/singleton rows, fixed variables, multi-row outward bound
//!    propagation, derivation-trace Farkas proof extraction) + exact primal/dual postsolve.
//! 3. Halpern-anchored restarted PDHG (`solve_rpdhg`) hitting ≤ 1e-4 certified gap on degenerate
//!    precedence+capacity CPIT-shaped schedules.
//! 4. Neumaier–Shcherbina outward-directed `[lo, hi]` safe dual intervals over 1,000 ill-conditioned
//!    LPs + exact `i128` rational dual verification & `FMINE-REF-207` overflow refusal.
//! 5. Farkas infeasibility rays (including open-column shift & presolve contradiction proofs) and
//!    primal unboundedness rays (inequality & equality-row recession cones) terminating well before
//!    `max_iterations`, with negative controls on feasible bounded LPs.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::time::Instant;

use common::{Dense, Rng, random_cpit};
use fmine_lp::certify::{
    Rational, RationalBound, RationalLp, certified_dual_interval, certify_rational_dual_bound,
};
use fmine_lp::pdlp::{
    LpProblem, PdlpOptions, PdlpStatus, certified_bound, certified_infeasibility, solve,
    solve_rpdhg,
};
use fmine_lp::presolve::{PresolveOutcome, equilibrate, presolve, solve_presolved};
use fmine_lp::rays::{certified_farkas_ray, certified_unboundedness};
use fmine_lp::{LpScalar, Tolerance};
use fmine_numerics::sparse::{Coo, Csr};
use fmine_units::Qty;

fn csr(rows: usize, cols: usize, entries: &[(usize, usize, f64)]) -> Csr {
    let mut coo = Coo::new(rows, cols).expect("valid COO dims");
    for &(r, c, v) in entries {
        coo.push(r, c, v).expect("valid COO entry");
    }
    coo.assemble()
}

struct LogRow<'a> {
    instance: &'a str,
    status: &'a str,
    iters: u64,
    primal_obj: f64,
    safe_dual_lo: f64,
    safe_dual_hi: f64,
    certified_gap: f64,
    elapsed_ms: u64,
    verdict: &'a str,
}

fn log_jsonl(row: &LogRow<'_>) {
    println!(
        "{{\"instance\":\"{}\",\"status\":\"{}\",\"iters\":{},\"primal_obj\":{:.6e},\"safe_dual_lo\":{:.6e},\"safe_dual_hi\":{:.6e},\"certified_gap\":{:.6e},\"elapsed_ms\":{},\"verdict\":\"{}\"}}",
        row.instance,
        row.status,
        row.iters,
        row.primal_obj,
        row.safe_dual_lo,
        row.safe_dual_hi,
        row.certified_gap,
        row.elapsed_ms,
        row.verdict
    );
}

#[test]
fn ruiz_pock_chambolle_equilibration_cures_mixed_unit_mining_lp() {
    // Mixed-unit mining blend LP spanning 12+ orders of magnitude:
    // - x0: bulk ore mined [0, 10] (scaled in 1e7 tonnes/unit)
    // - x1: high-grade ore [0, 10]
    // - Row 0 (tonnes, 1e7 scale): 2e7 x0 + 1e7 x1 <= 1.2e8
    // - Row 1 (grade g/t, 1e-3 scale): 1e-3 x0 + 4e-3 x1 >= 1.5e-2
    // - Row 2 (haulage capex, 1e9 scale): 1e9 x0 + 2e9 x1 <= 1.5e10
    // Objective (minimize negative NPV in $): -3e6 x0 - 5e6 x1.
    let a = csr(
        3,
        2,
        &[
            (0, 0, 2.0e7),
            (0, 1, 1.0e7),
            (1, 0, 1.0e-3),
            (1, 1, 4.0e-3),
            (2, 0, 1.0e9),
            (2, 1, 2.0e9),
        ],
    );
    let lp = LpProblem::new(
        vec![-3.0e6, -5.0e6],
        &a,
        vec![f64::NEG_INFINITY, 1.5e-2, f64::NEG_INFINITY],
        vec![1.2e8, f64::INFINITY, 1.5e10],
        vec![0.0, 0.0],
        vec![10.0, 10.0],
    )
    .expect("valid mixed-unit LP");

    let eq = equilibrate(&lp, 10, true).expect("equilibration succeeds");
    assert!(!eq.reserve_disclosure_claim());
    assert!(!eq.execution_authorized());
    assert!(!eq.geotechnical_signoff());
    assert!(!eq.regulatory_compliance_claim());

    let before = eq.initial_condition_ratio().value();
    let after = eq.equilibrated_condition_ratio().value();
    assert!(
        before >= 1.0e12,
        "expected >= 1e12 initial ratio, got {before:.3e}"
    );
    assert!(
        after <= 10.0,
        "expected Ruiz+Pock-Chambolle condition ratio <= 10, got {after:.3e}"
    );

    // Solve both original and explicitly equilibrated LP; unscaled optima must match exactly.
    let opts = PdlpOptions {
        tolerance: Qty::new(1e-8),
        max_iterations: 200_000,
        threads: 1,
    };
    let s_orig = solve_rpdhg(&lp, &opts).expect("orig solve");
    let s_scaled = solve_rpdhg(eq.scaled_problem(), &opts).expect("scaled solve");
    assert_eq!(s_orig.status(), PdlpStatus::Optimal);
    assert_eq!(s_scaled.status(), PdlpStatus::Optimal);

    let x_unscaled = eq.unscale_primal(s_scaled.x()).expect("unscale primal");
    let y_unscaled = eq.unscale_dual(s_scaled.y()).expect("unscale dual");
    let x_raw: Vec<f64> = x_unscaled.iter().map(|v| v.value()).collect();
    let obj_unscaled = lp.objective(&x_raw).expect("objective").value();
    let obj_orig = s_orig.progress().primal_objective.value();
    // Exact feasible optimum is at (x0=3, x1=6) => c·x* = -39_000_000.0.
    let exact_opt = lp.objective(&[3.0, 6.0]).expect("exact opt").value();
    assert!((exact_opt - (-39_000_000.0)).abs() < 1e-9);
    assert!(lp.max_violation(&[3.0, 6.0]).expect("exact feas").value() <= 1e-12);

    let rel_diff = (obj_unscaled - obj_orig).abs() / (1.0 + obj_orig.abs());
    assert!(
        rel_diff < 1e-6,
        "unscaled objective {obj_unscaled} vs orig {obj_orig} (rel_diff={rel_diff:.3e})"
    );
    assert!(
        (obj_unscaled - exact_opt).abs() / exact_opt.abs() < 1e-6,
        "unscaled objective {obj_unscaled} vs exact {exact_opt}"
    );
    let interval = certified_dual_interval(&lp, &y_unscaled)
        .expect("certify unscaled dual")
        .expect("finite dual interval");
    // Outward-rounded safe dual bound must strictly lower-bound the true feasible optimum
    // (never an approximate slightly-infeasible PDHG iterate) and sit within 1e-6 relative.
    assert!(
        interval.lo().value() <= exact_opt,
        "safe dual lo {} exceeded exact feasible optimum {exact_opt}",
        interval.lo().value()
    );
    assert!(
        (exact_opt - interval.lo().value()) / exact_opt.abs() < 1e-6,
        "safe dual lo {} too far below exact optimum {exact_opt}",
        interval.lo().value()
    );
    assert!(interval.lo().value() <= interval.hi().value());

    // Negative control: invalid ruiz_rounds > 64 refused cleanly with FMINE-REF-207.
    let err = equilibrate(&lp, 65, true).expect_err("excessive rounds refused");
    assert_eq!(err.code, "FMINE-REF-207");
}

#[test]
fn presolve_reduces_singletons_fixed_cols_and_proves_infeasibility() {
    // 1. Feasible LP with free row, empty row, fixed variable x2=2, and active singleton row 2*x0 <= 6
    //    on an open-above column x0 >= 0.
    //    min -x0 - 2*x1 + 5*x2
    //    s.t. Row 0 (free):   x0 + x1 in (-inf, +inf)
    //         Row 1 (empty):  0 in [-1, 1]
    //         Row 2 (single): 2*x0 <= 6  => x0 <= 3 (active!)
    //         Row 3 (multi):  x0 + x1 + x2 <= 7  => with x2=2, x0 + x1 <= 5
    //         Bounds: x0 in [0, +inf), x1 in [0, +inf), x2 in [2, 2].
    //    Exact optimum: x0 = 0, x1 = 5, x2 = 2 => -2*5 + 5*2 = 0.0 (or check x0 = 3, x1 = 2 => -3 - 4 + 10 = 3).
    //    Wait: c = [-3, -1, 5] so x0 = 3 (singleton ACTIVE!), x1 = 2, x2 = 2 => -9 - 2 + 10 = -1.0!
    let a = csr(
        4,
        3,
        &[
            (0, 0, 1.0),
            (0, 1, 1.0),
            (2, 0, 2.0),
            (3, 0, 1.0),
            (3, 1, 1.0),
            (3, 2, 1.0),
        ],
    );
    let lp = LpProblem::new(
        vec![-3.0, -1.0, 5.0],
        &a,
        vec![
            f64::NEG_INFINITY,
            -1.0,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        vec![f64::INFINITY, 1.0, 6.0, 7.0],
        vec![0.0, 0.0, 2.0],
        vec![f64::INFINITY, f64::INFINITY, 2.0],
    )
    .expect("valid presolve LP");

    let outcome = presolve(&lp).expect("presolve succeeds");
    let PresolveOutcome::Reduced(red) = outcome else {
        panic!("expected feasible reduced LP");
    };
    assert!(!red.reserve_disclosure_claim());
    assert!(!red.execution_authorized());
    assert!(!red.geotechnical_signoff());
    assert!(!red.regulatory_compliance_claim());
    assert_eq!(red.fixed_cols(), 1, "x2 must be eliminated");
    assert_eq!(
        red.removed_rows(),
        3,
        "free + empty + singleton rows dropped"
    );
    assert!(
        red.tightened_bounds() >= 2,
        "x0 singleton and x1 implied upper bound tightened"
    );
    assert!((red.objective_offset().value() - 10.0).abs() < 1e-12);

    let opts = PdlpOptions {
        tolerance: Qty::new(1e-8),
        max_iterations: 50_000,
        threads: 1,
    };
    let sol = solve_presolved(&lp, &opts).expect("solve_presolved");
    assert_eq!(sol.status(), PdlpStatus::Optimal);
    let x_vals: Vec<f64> = sol.x().iter().map(|v| v.value()).collect();
    assert!((x_vals[0] - 3.0).abs() < 1e-5, "x0={}", x_vals[0]);
    assert!((x_vals[1] - 2.0).abs() < 1e-5, "x1={}", x_vals[1]);
    assert!((x_vals[2] - 2.0).abs() < 1e-12, "x2={}", x_vals[2]);
    let obj = lp.objective(&x_vals).expect("obj").value();
    assert!((obj - (-1.0)).abs() < 1e-5, "obj={obj}");
    // Original-problem certified dual bound MUST recover the dropped singleton row's dual (-1.0)
    // and certify tightly at -1.0!
    let bound = sol.bound().expect("original-problem certified bound");
    assert!(
        bound.value().value() <= -1.0 + 1e-9 && bound.value().value() >= -1.0 - 1e-4,
        "bound={}",
        bound.value().value()
    );
    let interval = sol
        .certified_interval(&lp)
        .expect("safe dual interval")
        .expect("finite interval");
    assert!(interval.lo().value() <= -1.0 + 1e-9);
    assert!(interval.lo().value() <= interval.hi().value());

    // 2. Multi-row chain infeasibility discovered in 0 PDHG iterations with an original-LP Farkas proof:
    //    x0 >= 0, x1 >= 0 (both open above!)
    //    Row 0: x0 + x1 <= 1   => implies x0 <= 1
    //    Row 1: x0 >= 2        => contradicts x0 <= 1!
    let a_inf = csr(2, 2, &[(0, 0, 1.0), (0, 1, 1.0), (1, 0, 1.0)]);
    let lp_inf = LpProblem::new(
        vec![1.0, 1.0],
        &a_inf,
        vec![f64::NEG_INFINITY, 2.0],
        vec![1.0, f64::INFINITY],
        vec![0.0, 0.0],
        vec![f64::INFINITY, f64::INFINITY],
    )
    .expect("valid infeasible LP");
    let PresolveOutcome::Infeasible(cert) = presolve(&lp_inf).expect("presolve inf") else {
        panic!("expected presolve to prove infeasibility via derivation trace");
    };
    assert!(cert.bound_on_zero().value() > 0.0);
    assert!(!cert.reserve_disclosure_claim());
    assert!(!cert.execution_authorized());
    assert!(!cert.geotechnical_signoff());
    assert!(!cert.regulatory_compliance_claim());
    let raw_ray: Vec<f64> = cert.ray().iter().map(|v| v.value()).collect();
    assert!(
        certified_infeasibility(&lp_inf, &raw_ray)
            .expect("verify ray")
            .is_some()
    );
    let sol_inf = solve_presolved(&lp_inf, &opts).expect("solve_presolved inf");
    assert_eq!(sol_inf.status(), PdlpStatus::Infeasible);
    assert_eq!(sol_inf.progress().iterations, 0);
}

#[test]
fn halpern_rpdhg_hits_1e4_certified_gap_on_degenerate_cpit_schedules() {
    let mut rng = Rng(0x5EED_2210_C017);
    let opts = PdlpOptions {
        tolerance: Qty::new(1e-4),
        max_iterations: 200_000,
        threads: 1,
    };
    let tight_opts = PdlpOptions {
        tolerance: Qty::new(1e-7),
        max_iterations: 200_000,
        threads: 1,
    };

    // 10 synthetic MineLib-shaped CPIT LP relaxations (precedence + monotonicity + capacity rows)
    // spanning multiple geometries.
    let geometries = [
        (4, 3, 3),
        (5, 3, 4),
        (6, 3, 3),
        (5, 4, 3),
        (6, 4, 4),
        (7, 3, 4),
        (6, 4, 5),
        (8, 3, 4),
        (7, 4, 4),
        (8, 4, 4),
    ];

    for (idx, &(w, d, p)) in geometries.iter().enumerate() {
        let lp = random_cpit(&mut rng, w, d, p);
        let t0 = Instant::now();
        let sol = solve_rpdhg(&lp, &opts).expect("rPDHG solve");
        let elapsed_ms = t0.elapsed().as_millis() as u64;
        assert_eq!(
            sol.status(),
            PdlpStatus::Optimal,
            "CPIT #{idx} ({w}x{d}x{p}) did not converge: {:?}",
            sol.progress()
        );
        assert!(!sol.reserve_disclosure_claim());
        assert!(!sol.execution_authorized());
        assert!(!sol.geotechnical_signoff());
        assert!(!sol.regulatory_compliance_claim());

        let interval = sol
            .certified_interval(&lp)
            .expect("interval check")
            .expect("boxed CPIT always certifies");
        assert!(interval.lo().value() <= interval.hi().value());

        // Compare against high-precision reference solve of the same instance to measure true gap.
        let ref_sol = solve_rpdhg(&lp, &tight_opts).expect("reference solve");
        assert_eq!(ref_sol.status(), PdlpStatus::Optimal);
        let ref_obj = ref_sol.progress().primal_objective.value();
        let cert_lo = interval.lo().value();
        // Certified lower bound must never exceed true minimum (within reference tol 1e-6).
        assert!(
            cert_lo <= ref_obj + 1e-5 * (1.0 + ref_obj.abs()),
            "CPIT #{idx}: certified lo {cert_lo} exceeded ref opt {ref_obj}"
        );
        let cert_gap = (ref_obj - cert_lo).max(0.0) / (1.0 + ref_obj.abs());
        log_jsonl(&LogRow {
            instance: &format!("synthetic_cpit_{idx}_{w}x{d}x{p}"),
            status: "optimal",
            iters: sol.progress().iterations,
            primal_obj: sol.progress().primal_objective.value(),
            safe_dual_lo: interval.lo().value(),
            safe_dual_hi: interval.hi().value(),
            certified_gap: cert_gap,
            elapsed_ms,
            verdict: if cert_gap <= 1e-4 { "PASS" } else { "FAIL" },
        });
        assert!(
            cert_gap <= 1e-4,
            "CPIT #{idx}: certified gap {cert_gap:.3e} exceeded 1e-4 threshold (pobj={}, cert_lo={cert_lo}, ref={ref_obj})",
            sol.progress().primal_objective.value()
        );
        // Verify reported primal-vs-certified gap at default 1e-4 stopping tolerance is tight.
        let pobj = sol.progress().primal_objective.value();
        let self_gap = (pobj - cert_lo).abs() / (1.0 + pobj.abs().max(cert_lo.abs()));
        assert!(
            self_gap <= 2e-4,
            "CPIT #{idx}: self gap {self_gap:.3e} too wide at default 1e-4"
        );
    }
}

#[test]
fn outward_interval_safe_duals_hold_across_1000_ill_conditioned_lps_and_exact_rationals() {
    let mut rng = Rng(0xBAD_C0FF_EE22_1001);
    let mut certified_count = 0usize;

    for idx in 0..1_000usize {
        // Build a 2..=3-variable bounded LP with ill-conditioned coefficients spanning 1e-4..1e5.
        let n = 2 + (rng.below(2) as usize);
        let m = 2 + (rng.below(2) as usize);
        let scale_exp = (rng.below(9) as i32) - 4;
        let scale = 10.0f64.powi(scale_exp);
        let l: Vec<f64> = (0..n).map(|_| -(rng.below(4) as f64)).collect();
        let u: Vec<f64> = (0..n).map(|j| l[j] + 1.0 + (rng.below(5) as f64)).collect();
        let x0: Vec<f64> = (0..n).map(|j| rng.uniform(l[j], u[j])).collect();
        let c: Vec<f64> = (0..n).map(|_| (rng.uniform(-5.0, 5.0)) * scale).collect();
        let a: Vec<Vec<f64>> = (0..m)
            .map(|_| {
                (0..n)
                    .map(|_| {
                        let row_scale = 10.0f64.powi((rng.below(7) as i32) - 3);
                        rng.uniform(-3.0, 3.0) * row_scale
                    })
                    .collect()
            })
            .collect();
        let mut lo = Vec::with_capacity(m);
        let mut hi = Vec::with_capacity(m);
        for row in &a {
            let ax0: f64 = row.iter().zip(&x0).map(|(ai, xi)| ai * xi).sum();
            let slack = rng.uniform(0.1, 2.0) * (1.0 + ax0.abs() * 0.05);
            match rng.below(3) {
                0 => {
                    lo.push(f64::NEG_INFINITY);
                    hi.push(ax0 + slack);
                }
                1 => {
                    lo.push(ax0 - slack);
                    hi.push(f64::INFINITY);
                }
                _ => {
                    lo.push(ax0 - slack);
                    hi.push(ax0 + slack);
                }
            }
        }
        let dense = Dense { c, a, lo, hi, l, u };
        let Some(opt) = dense.vertex_optimum() else {
            continue;
        };
        let lp = dense.problem();
        // Adversarial multiplier scales from 1e-6 to 1e6 including cancellation-prone mixes.
        let y_scale = 10.0f64.powi((rng.below(13) as i32) - 6);
        let y: Vec<Qty<LpScalar>> = (0..m)
            .map(|_| Qty::new(rng.uniform(-2.0, 2.0) * y_scale))
            .collect();
        let interval = certified_dual_interval(&lp, &y)
            .expect("valid multipliers")
            .expect("boxed LP always certifies");
        assert!(
            interval.lo().value() <= interval.hi().value(),
            "LP #{idx}: lo {} > hi {}",
            interval.lo().value(),
            interval.hi().value()
        );
        // Allow tiny vertex-solver dense Gaussian elimination noise (1e-9 relative), while
        // outward bound must hold unconditionally against the feasible point x0 as well.
        let cx0: f64 = dense.c.iter().zip(&x0).map(|(ci, xi)| ci * xi).sum();
        assert!(
            interval.lo().value() <= cx0 + 1e-11 * (1.0 + cx0.abs()),
            "LP #{idx}: safe dual lo {} exceeded feasible c·x0 {cx0}",
            interval.lo().value()
        );
        assert!(
            interval.lo().value() <= opt + 1e-7 * (1.0 + opt.abs()),
            "LP #{idx}: safe dual lo {} exceeded vertex optimum {opt}",
            interval.lo().value()
        );
        certified_count += 1;
    }
    assert!(
        certified_count >= 950,
        "expected >= 950 certified ill-conditioned LPs, got {certified_count}"
    );

    // Exact i128 rational dual bound verification:
    // min -x0 - x1 s.t. x0 + 2*x1 <= 4, 3*x0 + x1 <= 6, 0 <= x0, x1 <= 10.
    // Exact optimum is -14/5 at (8/5, 6/5); exact duals y = (-2/5, -1/5) give EXACT -14/5!
    let r = |n: i128, d: i128| Rational::new(n, d).expect("valid rational");
    let rlp = RationalLp::new(
        vec![Rational::from_int(-1), Rational::from_int(-1)],
        vec![
            vec![(0, Rational::from_int(1)), (1, Rational::from_int(2))],
            vec![(0, Rational::from_int(3)), (1, Rational::from_int(1))],
        ],
        vec![RationalBound::NegInf, RationalBound::NegInf],
        vec![
            RationalBound::Finite(Rational::from_int(4)),
            RationalBound::Finite(Rational::from_int(6)),
        ],
        vec![
            RationalBound::Finite(Rational::zero()),
            RationalBound::Finite(Rational::zero()),
        ],
        vec![
            RationalBound::Finite(Rational::from_int(10)),
            RationalBound::Finite(Rational::from_int(10)),
        ],
    )
    .expect("valid rational LP");
    let rb = certify_rational_dual_bound(&rlp, &[r(-2, 5), r(-1, 5)])
        .expect("rational dual succeeds")
        .expect("finite rational bound");
    assert_eq!(rb.value(), r(-14, 5));
    assert_eq!(rb.repaired_rows(), 0);
    assert!(!rb.reserve_disclosure_claim());
    assert!(!rb.execution_authorized());
    assert!(!rb.geotechnical_signoff());
    assert!(!rb.regulatory_compliance_claim());
    let lifted = rb.as_safe_interval();
    assert!(lifted.exact_rational_verified());
    assert!(lifted.lo().value() <= -2.8 && lifted.hi().value() >= -2.8);

    // Negative control: i128 overflow in rational arithmetic refuses cleanly with FMINE-REF-207.
    let huge = Rational::new(i128::MAX / 2, 1).expect("huge rational");
    let overflow_err = huge
        .checked_mul(huge)
        .expect_err("i128 overflow must refuse");
    assert_eq!(overflow_err.code, "FMINE-REF-207");
    let div_zero_err = Rational::new(1, 0).expect_err("zero den must refuse");
    assert_eq!(div_zero_err.code, "FMINE-REF-207");
}

#[test]
fn planted_unbounded_and_open_column_infeasible_lps_certify_early() {
    let opts = PdlpOptions {
        tolerance: Qty::new(1e-6),
        max_iterations: 50_000,
        threads: 1,
    };

    // 1. Simple inequality-constrained unbounded LP: min -x0 s.t. x0 >= 1, x0 >= 0.
    let lp_unb_1 = LpProblem::new(
        vec![-1.0],
        &csr(1, 1, &[(0, 0, 1.0)]),
        vec![1.0],
        vec![f64::INFINITY],
        vec![0.0],
        vec![f64::INFINITY],
    )
    .expect("unbounded LP 1");
    let t0 = Instant::now();
    let s1 = solve(&lp_unb_1, &opts).expect("solve unb 1");
    assert_eq!(s1.status(), PdlpStatus::Unbounded);
    assert!(
        s1.progress().iterations <= 256,
        "expected early termination, got {} iters",
        s1.progress().iterations
    );
    let ray1 = s1.unbounded_ray().expect("unbounded ray 1");
    let cert1 = certified_unboundedness(&lp_unb_1, ray1)
        .expect("check ray 1")
        .expect("re-certify ray 1");
    assert!(cert1.objective_rate_hi().value() < 0.0);
    assert!(!cert1.reserve_disclosure_claim());
    assert!(!cert1.execution_authorized());
    assert!(!cert1.geotechnical_signoff());
    assert!(!cert1.regulatory_compliance_claim());
    log_jsonl(&LogRow {
        instance: "planted_unbounded_ineq",
        status: "unbounded",
        iters: s1.progress().iterations,
        primal_obj: s1.progress().primal_objective.value(),
        safe_dual_lo: f64::NEG_INFINITY,
        safe_dual_hi: f64::NEG_INFINITY,
        certified_gap: 0.0,
        elapsed_ms: t0.elapsed().as_millis() as u64,
        verdict: "PASS",
    });

    // 2. Coupled equality-row unbounded LP:
    //    min -3*x0 + x1 s.t. x0 - 2*x1 = 0, x0 + x1 >= 3, x0 >= 0, x1 >= 0.
    //    Recession cone is d = (2, 1) * t with c·d = -5 < 0!
    //    Requires equality-row polishing + strict outward EFT verification.
    let lp_unb_eq = LpProblem::new(
        vec![-3.0, 1.0],
        &csr(2, 2, &[(0, 0, 1.0), (0, 1, -2.0), (1, 0, 1.0), (1, 1, 1.0)]),
        vec![0.0, 3.0],
        vec![0.0, f64::INFINITY],
        vec![0.0, 0.0],
        vec![f64::INFINITY, f64::INFINITY],
    )
    .expect("unbounded equality LP");
    let t1 = Instant::now();
    let s_eq = solve_rpdhg(&lp_unb_eq, &opts).expect("solve unb eq");
    assert_eq!(s_eq.status(), PdlpStatus::Unbounded);
    assert!(
        s_eq.progress().iterations <= 512,
        "expected early equality unbounded detection, got {} iters",
        s_eq.progress().iterations
    );
    let ray_eq = s_eq.unbounded_ray().expect("equality unbounded ray");
    let cert_eq = certified_unboundedness(&lp_unb_eq, ray_eq)
        .expect("check eq ray")
        .expect("strictly re-certified equality ray");
    assert!(cert_eq.objective_rate_hi().value() < 0.0);
    log_jsonl(&LogRow {
        instance: "planted_unbounded_equality",
        status: "unbounded",
        iters: s_eq.progress().iterations,
        primal_obj: s_eq.progress().primal_objective.value(),
        safe_dual_lo: f64::NEG_INFINITY,
        safe_dual_hi: f64::NEG_INFINITY,
        certified_gap: 0.0,
        elapsed_ms: t1.elapsed().as_millis() as u64,
        verdict: "PASS",
    });

    // 3. Open-column infeasible LP (all columns open above, mirroring BOX1/EX72A/KLEIN1 structure):
    //    x0, x1, x2 >= 0 (open above)
    //    Row 0: x0 + x1 <= 2
    //    Row 1: x1 + x2 <= 2
    //    Row 2: x0 + 2*x1 + x2 >= 5  (impossible since Row0 + Row1 => x0 + 2*x1 + x2 <= 4!)
    let lp_open_inf = LpProblem::new(
        vec![1.0, 2.0, 3.0],
        &csr(
            3,
            3,
            &[
                (0, 0, 1.0),
                (0, 1, 1.0),
                (1, 1, 1.0),
                (1, 2, 1.0),
                (2, 0, 1.0),
                (2, 1, 2.0),
                (2, 2, 1.0),
            ],
        ),
        vec![f64::NEG_INFINITY, f64::NEG_INFINITY, 5.0],
        vec![2.0, 2.0, f64::INFINITY],
        vec![0.0, 0.0, 0.0],
        vec![f64::INFINITY, f64::INFINITY, f64::INFINITY],
    )
    .expect("open-column infeasible LP");
    let t2 = Instant::now();
    let s_inf = solve_rpdhg(&lp_open_inf, &opts).expect("solve open inf");
    assert_eq!(s_inf.status(), PdlpStatus::Infeasible);
    assert!(
        s_inf.progress().iterations < 5_000,
        "expected fast Farkas detection, got {} iters",
        s_inf.progress().iterations
    );
    let ray_inf = s_inf.infeasibility_ray().expect("farkas ray");
    let cert_inf = certified_farkas_ray(&lp_open_inf, ray_inf)
        .expect("check farkas")
        .expect("re-certified farkas");
    assert!(cert_inf.bound_on_zero().value() > 0.0);
    // Also test that zero-cost open-column shifting rescues a slightly perturbed Farkas ray:
    // y = [-1.0, -1.0, 1.0 + 1e-10] has r_0 = -1e-10 < 0 on open-above x0!
    let noisy_y = vec![
        Qty::<LpScalar>::new(-1.0),
        Qty::new(-1.0),
        Qty::new(1.0 + 1e-10),
    ];
    let rescued = certified_farkas_ray(&lp_open_inf, &noisy_y)
        .expect("check noisy farkas")
        .expect("open-column shift rescues noisy Farkas ray");
    assert!(rescued.bound_on_zero().value() > 0.0);
    log_jsonl(&LogRow {
        instance: "open_column_infeasible",
        status: "infeasible",
        iters: s_inf.progress().iterations,
        primal_obj: s_inf.progress().primal_objective.value(),
        safe_dual_lo: rescued.bound_on_zero().value(),
        safe_dual_hi: rescued.bound_on_zero_hi().value(),
        certified_gap: 0.0,
        elapsed_ms: t2.elapsed().as_millis() as u64,
        verdict: "PASS",
    });

    // 4. Planted negative control: a bounded feasible LP must NEVER certify as unbounded or infeasible
    //    for any candidate direction or multiplier vector.
    let lp_feas = LpProblem::new(
        vec![-1.0, -1.0],
        &csr(2, 2, &[(0, 0, 1.0), (0, 1, 2.0), (1, 0, 3.0), (1, 1, 1.0)]),
        vec![f64::NEG_INFINITY, f64::NEG_INFINITY],
        vec![4.0, 6.0],
        vec![0.0, 0.0],
        vec![f64::INFINITY, f64::INFINITY],
    )
    .expect("feasible bounded LP");
    let mut rng = Rng(0xDEAD_BEEF_0022);
    for _ in 0..200 {
        let d = [
            Qty::<LpScalar>::new(rng.uniform(-5.0, 5.0)),
            Qty::new(rng.uniform(-5.0, 5.0)),
        ];
        assert_eq!(
            certified_unboundedness(&lp_feas, &d).expect("valid dir"),
            None,
            "bounded feasible LP must never certify unboundedness for {d:?}"
        );
        let y = [
            Qty::<LpScalar>::new(rng.uniform(-5.0, 5.0)),
            Qty::new(rng.uniform(-5.0, 5.0)),
        ];
        assert_eq!(
            certified_farkas_ray(&lp_feas, &y).expect("valid y"),
            None,
            "feasible LP must never certify Farkas infeasibility for {y:?}"
        );
    }
    // Check tolerance validation refusal FMINE-REF-207 on solve_rpdhg & solve_presolved.
    let bad_opts = PdlpOptions {
        tolerance: Qty::<Tolerance>::new(1.5),
        max_iterations: 100,
        threads: 1,
    };
    assert_eq!(
        solve_rpdhg(&lp_feas, &bad_opts).unwrap_err().code,
        "FMINE-REF-207"
    );
    assert_eq!(
        solve_presolved(&lp_feas, &bad_opts).unwrap_err().code,
        "FMINE-REF-207"
    );
    // Non-finite direction refuses cleanly with FMINE-REF-207.
    assert_eq!(
        certified_unboundedness(&lp_feas, &[Qty::new(f64::NAN), Qty::new(1.0)])
            .unwrap_err()
            .code,
        "FMINE-REF-207"
    );
    // Silence unused import check when compiling with default features.
    let _ = certified_bound(&lp_feas, &[-0.4, -0.2]).expect("bound ok");
}

#[test]
fn presolve_fresh_eyes_regressions_infeasible_empty_rows_and_multi_round_farkas() {
    let opts = PdlpOptions {
        tolerance: Qty::new(1e-6),
        max_iterations: 20_000,
        threads: 1,
    };

    // 1. Infeasible empty row (0*x >= 1) with an open column MUST NEVER be dropped silently.
    let lp_empty_inf = LpProblem::new(
        vec![1.0],
        &csr(1, 1, &[]),
        vec![1.0],
        vec![f64::INFINITY],
        vec![0.0],
        vec![f64::INFINITY],
    )
    .expect("empty infeasible LP");
    match presolve(&lp_empty_inf).expect("presolve empty inf") {
        PresolveOutcome::Infeasible(cert) => {
            assert!(cert.bound_on_zero().value() > 0.0);
        }
        PresolveOutcome::Reduced(red) => {
            assert_eq!(
                red.reduced().rows(),
                1,
                "infeasible empty row must not be dropped"
            );
        }
    }
    let sol_empty = solve_presolved(&lp_empty_inf, &opts).expect("solve_presolved empty inf");
    assert_eq!(sol_empty.status(), PdlpStatus::Infeasible);

    // 2. Fixed column with all variables eliminated leaving a contradicted row MUST NOT return Optimal!
    let lp_fixed_inf = LpProblem::new(
        vec![1.0],
        &csr(1, 1, &[(0, 0, 1.0)]),
        vec![5.0],
        vec![f64::INFINITY],
        vec![2.0],
        vec![2.0],
    )
    .expect("fixed infeasible LP");
    let sol_fixed = solve_presolved(&lp_fixed_inf, &opts).expect("solve_presolved fixed inf");
    assert_eq!(sol_fixed.status(), PdlpStatus::Infeasible);
    let ray = sol_fixed.infeasibility_ray().expect("farkas ray");
    assert!(
        certified_farkas_ray(&lp_fixed_inf, ray)
            .expect("cert check")
            .is_some()
    );

    // 3. Multi-round bound re-tightening Farkas DAG:
    //    x0 >= 0, x1 >= 0, x2 >= 0 (all open above!)
    //    Row 0: x0 <= 10         (step 0: x0_hi = 10)
    //    Row 1: x1 - x0 <= 1     (step 1: x1_hi = 11, depends on step 0!)
    //    Row 2: x0 <= 4          (step 2: re-tightens x0_hi = 4! Overwrites hi_deriv[0]!)
    //    Row 3: x2 - x1 <= 1     (step 3: x2_hi = 12, depends on step 1 -> step 0!)
    //    Row 4: x2 >= 20         (contradicts x2_hi = 12!)
    //    Under the old flat `hi_deriv` check, step 1's dependency on step 0 was lost when step 2
    //    overwrote `hi_deriv[0]`. With exact DAG `step_demand`, presolve proves infeasibility!
    let lp_multi = LpProblem::new(
        vec![1.0, 1.0, 1.0],
        &csr(
            5,
            3,
            &[
                (0, 0, 1.0),
                (1, 1, 1.0),
                (1, 0, -1.0),
                (2, 0, 1.0),
                (3, 2, 1.0),
                (3, 1, -1.0),
                (4, 2, 1.0),
            ],
        ),
        vec![
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            20.0,
        ],
        vec![10.0, 1.0, 4.0, 1.0, f64::INFINITY],
        vec![0.0, 0.0, 0.0],
        vec![f64::INFINITY, f64::INFINITY, f64::INFINITY],
    )
    .expect("multi-round infeasible LP");
    match presolve(&lp_multi).expect("presolve multi-round") {
        PresolveOutcome::Infeasible(cert) => {
            assert!(cert.bound_on_zero().value() > 0.0);
            let verified = certified_farkas_ray(&lp_multi, cert.ray())
                .expect("verify ray")
                .expect("strict Farkas proof");
            assert!(verified.bound_on_zero().value() > 0.0);
        }
        PresolveOutcome::Reduced(_) => {
            panic!("multi-round DAG presolve should certify infeasibility directly");
        }
    }

    // 4. Extreme-bound fixed variable must never cause LpProblem::new overflow refusal.
    let lp_extreme = LpProblem::new(
        vec![1.0, 1.0],
        &csr(1, 2, &[(0, 0, -1.0), (0, 1, 1.0)]),
        vec![f64::NEG_INFINITY],
        vec![1e308],
        vec![1e308, 0.0],
        vec![1e308, 10.0],
    )
    .expect("extreme bound LP");
    assert!(
        presolve(&lp_extreme).is_ok(),
        "extreme fixed-column shift must skip unsafe substitution instead of overflowing to inf"
    );
}
