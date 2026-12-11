//! Layer-`E` unit and integration tests for Bienstock–Zuckerberg partition refinement over certified
//! Hochbaum `pitflow` (`fmine-optimize::bz`) and TopoSort primal polishing + `FMT-PCERT-1` sealing
//! (`fmine-optimize::polish`, `NB-22.2`).
//!
//! Notice: zero `fmine-lp` dependency here — proves the `L-1` `RmpLpOracle` seam cleanly.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use fmine_core::plan_cert::{PlanCalibrationStatus, PlanCertificate, PlanHorizon};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_optimize::bz::{
    BzConfig, RmpDualSolution, RmpLpOracle, RmpProblem, solve_cpit_bz, solve_pcpsp_bz,
};
use fmine_optimize::pitflow::{ClosureProblem, minelib::Rounding};
use fmine_optimize::plan_cert::PlanCertMetadata;
use fmine_optimize::polish::{
    BlockBlendParcel, BlockBlendSpec, certify_bz_cpit_plan, certify_bz_pcpsp_plan,
    polish_cpit_from_bz, polish_pcpsp_from_bz,
};
use fmine_optimize::toposort::pcpsp::{self, planning};
use fmine_optimize::toposort::{ScheduleProblem, check};
use fmine_plan::blend::{BlendWindowForm, DeleteriousAttributes, ElementWindowSpec};
use fmine_units::Qty;

/// Self-contained exact two-phase Bland's-rule simplex oracle for small RMPs (`<= 256` rows/cols),
/// proving `RmpLpOracle` works in Layer `E` with zero dependency on `fmine-lp`.
struct ExactSimplexOracle;

impl ExactSimplexOracle {
    fn pivot(tab: &mut [Vec<f64>], basis: &mut [usize], pivot_row: usize, pivot_col: usize) {
        let rows = tab.len();
        let cols = tab[0].len();
        let pv = tab[pivot_row][pivot_col];
        for cell in tab[pivot_row].iter_mut().take(cols) {
            *cell /= pv;
        }
        for r in 0..rows {
            if r == pivot_row {
                continue;
            }
            let factor = tab[r][pivot_col];
            if factor.abs() > 0.0 {
                for c in 0..cols {
                    tab[r][c] -= factor * tab[pivot_row][c];
                }
            }
        }
        basis[pivot_row] = pivot_col;
    }

    fn run_simplex(
        tab: &mut [Vec<f64>],
        basis: &mut [usize],
        n_vars: usize,
    ) -> Result<(), Refusal> {
        let m = basis.len();
        let rhs_col = n_vars;
        for _ in 0..50_000 {
            // Bland's rule: lowest index with strictly negative reduced cost (`min` problem).
            let mut enter = None;
            for (j, &rc) in tab[m].iter().enumerate().take(n_vars) {
                if rc < -1e-10 {
                    enter = Some(j);
                    break;
                }
            }
            let Some(col) = enter else {
                return Ok(());
            };
            let mut leave = None;
            let mut best_ratio = f64::INFINITY;
            for r in 0..m {
                let a = tab[r][col];
                if a > 1e-11 {
                    let ratio = (tab[r][rhs_col] / a).max(0.0);
                    let better = match leave {
                        None => true,
                        Some(prev) => {
                            ratio < best_ratio - 1e-12
                                || ((ratio - best_ratio).abs() <= 1e-12 && basis[r] < basis[prev])
                        }
                    };
                    if better {
                        best_ratio = ratio;
                        leave = Some(r);
                    }
                }
            }
            let Some(row) = leave else {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "test simplex oracle: unbounded RMP",
                ));
            };
            Self::pivot(tab, basis, row, col);
        }
        Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "test simplex oracle: iteration cap reached",
        ))
    }
}

impl RmpLpOracle for ExactSimplexOracle {
    fn solve_rmp(&self, rmp: &RmpProblem) -> Result<RmpDualSolution, Refusal> {
        let n_x = rmp.cols();
        let m_orig = rmp.rows();

        // Constraints:
        //   - Original rows `0..m_orig`: either `<= b` (finite `row_hi`, `-∞` `row_lo`)
        //     or `= b` (`row_lo == row_hi`).
        //   - Box upper bounds `x_j <= 1.0` for `j in 0..n_x`.
        enum RowKind {
            Le,
            Eq,
        }
        let mut row_coeffs: Vec<Vec<(usize, f64)>> = Vec::new();
        let mut row_rhs: Vec<f64> = Vec::new();
        let mut row_kinds: Vec<RowKind> = Vec::new();
        let mut row_sign: Vec<f64> = Vec::new(); // +1 if kept, -1 if negated

        for r in 0..m_orig {
            let lo = rmp.row_lo[r].value();
            let hi = rmp.row_hi[r].value();
            let (cols, vals) = rmp.matrix.row(r).unwrap_or((&[], &[]));
            if (lo - hi).abs() <= 1e-12 && lo.is_finite() {
                let sign = if hi < 0.0 { -1.0 } else { 1.0 };
                let entries = cols
                    .iter()
                    .zip(vals)
                    .map(|(&c, &v)| (c, sign * v))
                    .collect();
                row_coeffs.push(entries);
                row_rhs.push(sign * hi);
                row_kinds.push(RowKind::Eq);
                row_sign.push(sign);
            } else if hi.is_finite() && lo == f64::NEG_INFINITY {
                let entries = cols.iter().zip(vals).map(|(&c, &v)| (c, v)).collect();
                row_coeffs.push(entries);
                row_rhs.push(hi);
                row_kinds.push(RowKind::Le);
                row_sign.push(1.0);
            } else {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("test simplex oracle: unsupported row bounds [{lo}, {hi}]"),
                ));
            }
        }
        for (j, col_hi) in rmp.col_hi.iter().enumerate().take(n_x) {
            row_coeffs.push(vec![(j, 1.0)]);
            row_rhs.push(col_hi.value());
            row_kinds.push(RowKind::Le);
            row_sign.push(1.0);
        }

        let m = row_coeffs.len();
        // Assign slack/surplus and artificial columns.
        let mut slack_col: Vec<Option<usize>> = vec![None; m];
        let mut art_col: Vec<Option<usize>> = vec![None; m];
        let mut next_col = n_x;
        for r in 0..m {
            match row_kinds[r] {
                RowKind::Le => {
                    slack_col[r] = Some(next_col);
                    next_col += 1;
                    if row_rhs[r] < -1e-12 {
                        art_col[r] = Some(next_col);
                        next_col += 1;
                    }
                }
                RowKind::Eq => {
                    art_col[r] = Some(next_col);
                    next_col += 1;
                }
            }
        }
        let n_total = next_col;
        let mut tab = vec![vec![0.0_f64; n_total + 1]; m + 1];
        let mut basis = vec![0usize; m];

        for r in 0..m {
            let neg_le = matches!(row_kinds[r], RowKind::Le) && row_rhs[r] < -1e-12;
            let mult = if neg_le { -1.0 } else { 1.0 };
            for &(j, v) in &row_coeffs[r] {
                tab[r][j] += mult * v;
            }
            tab[r][n_total] = mult * row_rhs[r];
            if let Some(sc) = slack_col[r] {
                tab[r][sc] = mult;
            }
            if let Some(ac) = art_col[r] {
                tab[r][ac] = 1.0;
                basis[r] = ac;
            } else if let Some(sc) = slack_col[r] {
                basis[r] = sc;
            }
        }

        // Phase I: minimize sum of artificial variables.
        let has_art = art_col.iter().any(Option::is_some);
        if has_art {
            for &ac in art_col.iter().take(m).flatten() {
                tab[m][ac] = 1.0;
            }
            // Eliminate basic artificial columns from objective row.
            for r in 0..m {
                if art_col[r].is_some() {
                    for c in 0..=n_total {
                        tab[m][c] -= tab[r][c];
                    }
                }
            }
            Self::run_simplex(&mut tab, &mut basis, n_total)?;
            let phase1_val = -tab[m][n_total];
            if phase1_val > 1e-7 {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("test simplex oracle: infeasible RMP (phase1={phase1_val})"),
                ));
            }
            // Pivot out any remaining degenerate basic artificial variables if possible.
            for r in 0..m {
                if art_col.contains(&Some(basis[r]))
                    && let Some(col) = (0..n_total)
                        .find(|&j| !art_col.contains(&Some(j)) && tab[r][j].abs() > 1e-10)
                {
                    Self::pivot(&mut tab, &mut basis, r, col);
                }
            }
        }

        // Phase II: install true RMP cost vector `c` (artificial variables kept locked with huge penalty).
        tab[m].fill(0.0);
        for j in 0..n_x {
            tab[m][j] = rmp.cost[j].value();
        }
        for ac in art_col.iter().flatten() {
            tab[m][*ac] = 1e9;
        }
        // Eliminate basic variables from Phase II objective row.
        for r in 0..m {
            let bcol = basis[r];
            let cb = tab[m][bcol];
            if cb.abs() > 0.0 {
                for c in 0..=n_total {
                    tab[m][c] -= cb * tab[r][c];
                }
            }
        }
        // Run Phase II over non-artificial columns only (keep `n_total` width, lock artificials).
        // Because artificials have cost `1e9` and zero basic values, standard Phase II won't enter them.
        Self::run_simplex(&mut tab, &mut basis, n_total)?;

        // Extract primal `x`.
        let mut x = vec![0.0_f64; n_x];
        for r in 0..m {
            if basis[r] < n_x {
                x[basis[r]] = tab[r][n_total].clamp(0.0, 1.0);
            }
        }

        // Extract row dual multipliers `y_i` matching `fmine-lp` convention:
        // For `a·x + s_i = b` (`<=` row, `s_i` coeff +1): reduced cost `c_bar(s_i) = -y_i >= 0` -> `y_i = -tab[m][s_i] <= 0`.
        // For negated `<=` row (`-a·x - s_i + a_i = -b`): `s_i` coeff -1 -> `y_i = tab[m][s_i]`.
        // For `=` row (`sign*a·x + a_i = sign*b`): `tab[m][a_i] = 1e9 - y_eq` -> `y_orig = sign * (1e9 - tab[m][a_i])`.
        let mut y = vec![0.0_f64; m_orig];
        for r in 0..m_orig {
            y[r] = match row_kinds[r] {
                RowKind::Le => {
                    let sc = slack_col[r].expect("Le row has slack");
                    if row_rhs[r] < -1e-12 {
                        tab[m][sc]
                    } else {
                        -tab[m][sc]
                    }
                }
                RowKind::Eq => {
                    let ac = art_col[r].expect("Eq row has artificial");
                    row_sign[r] * (1e9 - tab[m][ac])
                }
            };
        }
        let opt_obj = -tab[m][n_total];

        Ok(RmpDualSolution {
            primal_x: x.into_iter().map(Qty::new).collect(),
            dual_y: y.into_iter().map(Qty::new).collect(),
            safe_dual_bound: Some(Qty::new(opt_obj)),
            optimal: true,
        })
    }
}

fn demo_meta(plan_id: &str, denom: u128) -> PlanCertMetadata {
    PlanCertMetadata {
        plan_id: plan_id.to_string(),
        horizon: PlanHorizon::Strategic,
        code_revision: "bz-test-rev".to_string(),
        opt_set_id: "deterministic-bz".to_string(),
        currency_code: "USD".to_string(),
        value_scale_denominator: denom,
        saa: None,
        vss: None,
        calibration: PlanCalibrationStatus::Uncalibrated,
        inputs: Vec::new(),
        extra_refusal_codes: Vec::new(),
    }
}

fn demo_attrs(ss: f64, co3: f64, tcm: f64, ars: f64) -> DeleteriousAttributes {
    DeleteriousAttributes {
        sulfide_sulfur_pct: Qty::new(ss),
        co3_pct: Qty::new(co3),
        tcm_pct: Qty::new(tcm),
        arsenic_ppm: Qty::new(ars),
        mercury_ppm: Qty::new(2.0),
        preg_rob_index: Qty::new(0.1),
    }
}

#[test]
fn cpit_bz_partition_refinement_monotone_and_exact_polish_and_certificate() {
    // 6-block, 3-period CPIT problem with cone precedence & tight per-period capacity:
    // Top bench: blocks 0 (waste -4), 1 (waste -3), 2 (ore +10)
    // Middle bench: block 3 (ore +25, requires 0, 1), block 4 (ore +18, requires 1, 2)
    // Bottom bench: block 5 (high-grade +40, requires 3, 4)
    let weights = vec![-4_i64, -3, 10, 25, 18, 40];
    let requires = vec![vec![], vec![], vec![], vec![0, 1], vec![1, 2], vec![3, 4]];
    let blocks = ClosureProblem::from_requirements(weights, &requires).expect("closure");
    // Resource 0: mining tonnage (each block = 10t, limit 25t/period)
    // Resource 1: mill tonnage (ore blocks 2..5 use 10t, limit 15t/period)
    let usage = vec![vec![10, 10, 10, 10, 10, 10], vec![0, 0, 10, 10, 10, 10]];
    let limits = vec![vec![25, 25, 25], vec![15, 15, 15]];
    let problem = ScheduleProblem::new(blocks, 3, usage, limits).expect("cpit problem");

    let oracle = ExactSimplexOracle;
    let config = BzConfig {
        tolerance: Qty::new(1e-6),
        max_iterations: 64,
    };
    let bz = solve_cpit_bz(&problem, 10, 100, 0, &oracle, &config).expect("bz solve");

    assert!(
        bz.converged,
        "BZ must converge within 1e-6: {:?}",
        bz.history
    );
    assert!(bz.relative_gap.value() <= 1e-6);
    assert!(bz.safe_dual_upper_lo.value() <= bz.safe_dual_upper_hi.value());
    assert!(
        bz.primal_objective.value() <= bz.safe_dual_upper_hi.value() + 1e-9,
        "primal {} exceeded safe dual upper {}",
        bz.primal_objective.value(),
        bz.safe_dual_upper_hi.value()
    );
    assert!(bz.primal_objective.value() > 40.0);
    // Monotone non-increasing certified dual upper bound across iterations.
    for w in bz.history.windows(2) {
        assert!(
            w[1].best_dual_ub_hi.value() <= w[0].best_dual_ub_hi.value() + 1e-12,
            "BZ best_dual_ub_hi rose from {} to {}",
            w[0].best_dual_ub_hi.value(),
            w[1].best_dual_ub_hi.value()
        );
    }
    // INV-002 all-false.
    assert!(!bz.reserve_disclosure_claim());
    assert!(!bz.execution_authorized());
    assert!(!bz.geotechnical_signoff());
    assert!(!bz.regulatory_compliance_claim());

    // TopoSort primal polishing + FMT-PCERT-1 PlanCertificate sealing & offline round-trip.
    let polished =
        polish_cpit_from_bz(&problem, [10, 100], &bz, 20, None).expect("polish cpit from bz");
    assert!(polished.checked.feasible());
    assert!(
        check(&problem, &polished.schedule)
            .expect("recheck")
            .feasible()
    );
    assert!(polished.primal_scaled > 0);
    assert!(polished.gap_scaled >= 0);
    assert!(!polished.reserve_disclosure_claim());
    assert!(!polished.execution_authorized());

    let cert = certify_bz_cpit_plan(
        &demo_meta("cpit-bz-test", 1),
        &problem,
        [10, 100],
        &polished,
    )
    .expect("certify bz cpit");
    let wire = cert.to_bytes().expect("to_bytes");
    let decoded = PlanCertificate::from_bytes(&wire).expect("offline decode FMT-PCERT-1");
    assert_eq!(decoded.certificate_digest, cert.certificate_digest);
    assert!(!decoded.reserve_disclosure_claim);
    assert!(!decoded.execution_authorized);
    assert!(!decoded.geotechnical_signoff);
    assert!(!decoded.regulatory_compliance_claim);
}

#[test]
fn pcpsp_bz_with_negative_blend_row_and_stoichiometric_polish_and_refusal_controls() {
    // 3-block, 2-period, 2-destination PCPSP with signed blending row (resource 1):
    //   dest 0 = mill/roaster, dest 1 = waste/stockpile
    //   block 0: carbonate donor (mill value +4, waste -1; tonnage 10; blend credit -10 at mill)
    //   block 1: high-grade sulfidic ore (requires 0; mill value +30, waste -2; tonnage 10; blend +10 at mill)
    //   block 2: secondary ore (requires 0; mill value +18, waste -1; tonnage 10; blend +5 at mill)
    // Limits: resource 0 (tonnage) <= 20/period; resource 1 (blend balance) <= 0/period.
    let pcpsp_text = "\
NAME: bz_blend_demo
TYPE: PCPSP
NBLOCKS: 3
NPERIODS: 2
NDESTINATIONS: 2
NRESOURCE_SIDE_CONSTRAINTS: 2
NGENERAL_SIDE_CONSTRAINTS: 0
DISCOUNT_RATE: 0.1
OBJECTIVE_FUNCTION:
0 4 -1
1 30 -2
2 18 -1
RESOURCE_CONSTRAINT_LIMITS:
0 0 L 20
0 1 L 20
1 0 L 0
1 1 L 0
RESOURCE_CONSTRAINT_COEFFICIENTS:
0 0 0 10
0 1 0 10
1 0 0 10
1 1 0 10
2 0 0 10
2 1 0 10
0 0 1 -10
1 0 1 10
2 0 1 5
";
    let prec_text = "0 0\n1 1 0\n2 1 0\n";
    let model = pcpsp::parse(pcpsp_text, prec_text, 2, Rounding::Refuse, 2).expect("parse pcpsp");

    let oracle = ExactSimplexOracle;
    let config = BzConfig {
        tolerance: Qty::new(1e-6),
        max_iterations: 64,
    };
    let bz = solve_pcpsp_bz(&model, 2, &oracle, &config).expect("pcpsp bz solve");
    assert!(bz.converged, "PCPSP BZ must converge: {:?}", bz.history);
    assert!(bz.relative_gap.value() <= 1e-6);
    assert!(bz.primal_objective.value() > 20.0);
    assert!(bz.primal_objective.value() <= bz.safe_dual_upper_hi.value() + 1e-9);
    for w in bz.history.windows(2) {
        assert!(w[1].best_dual_ub_hi.value() <= w[0].best_dual_ub_hi.value() + 1e-12);
    }
    assert!(!bz.reserve_disclosure_claim());
    assert!(!bz.execution_authorized());

    // Passing Carlin Goldstrike roaster two-sided stoichiometric blend window (`fmine-plan::blend`).
    let valid_blend = BlockBlendSpec {
        circuit_id: "goldstrike-roaster".to_string(),
        blend_form: BlendWindowForm::HardScheduleCap,
        destination_filter: Some(0),
        blocks: vec![
            Some(BlockBlendParcel {
                parcel_id: "B0-carb".to_string(),
                tonnes: Qty::new(1000.0),
                attrs: demo_attrs(1.1, 18.0, 0.9, 600.0),
            }),
            Some(BlockBlendParcel {
                parcel_id: "B1-ore".to_string(),
                tonnes: Qty::new(1000.0),
                attrs: demo_attrs(1.5, 14.5, 1.0, 900.0),
            }),
            Some(BlockBlendParcel {
                parcel_id: "B2-ore".to_string(),
                tonnes: Qty::new(1000.0),
                attrs: demo_attrs(1.3, 15.0, 1.0, 700.0),
            }),
        ],
        windows: ElementWindowSpec::carlin_goldstrike_roaster_windows(),
    };

    let polished = polish_pcpsp_from_bz(
        &model,
        planning::Options::default(),
        None,
        &bz,
        Some(&valid_blend),
    )
    .expect("polish pcpsp with valid blend");
    assert!(polished.plan.checked.feasible());
    assert!(polished.plan.discounted_numerator > 0);
    assert!(polished.plan.gap_numerator >= 0);
    assert!(
        polished
            .blend_audit
            .as_ref()
            .expect("blend audit")
            .all_periods_satisfied
    );

    let cert = certify_bz_pcpsp_plan(&demo_meta("pcpsp-bz-test", 100), &model, &polished)
        .expect("certify bz pcpsp");
    let decoded = PlanCertificate::from_bytes(&cert.to_bytes().expect("to_bytes"))
        .expect("decode FMT-PCERT-1");
    assert_eq!(decoded.certificate_digest, cert.certificate_digest);
    assert!(!decoded.reserve_disclosure_claim);
    assert!(!decoded.execution_authorized);

    // Planted negative control 1: arsenic 5000 ppm violates Goldstrike max 1800 ppm -> FMINE-REF-109.
    let mut bad_blend = valid_blend.clone();
    for b in bad_blend.blocks.iter_mut().flatten() {
        b.attrs.arsenic_ppm = Qty::new(5_000.0);
    }
    let blend_err = polish_pcpsp_from_bz(
        &model,
        planning::Options::default(),
        None,
        &bz,
        Some(&bad_blend),
    )
    .expect_err("violated blend window must refuse");
    assert_eq!(
        blend_err.code,
        RefusalCode::OutsidePhysicalDomain109.as_str()
    );

    // Planted negative control 2: invalid BzConfig tolerance -> FMINE-REF-207.
    let bad_cfg = BzConfig {
        tolerance: Qty::new(0.0),
        max_iterations: 10,
    };
    let cfg_err = solve_pcpsp_bz(&model, 2, &oracle, &bad_cfg).expect_err("zero tol must refuse");
    assert_eq!(
        cfg_err.code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );

    // Planted negative control 3: NaN oracle dual -> FMINE-REF-207.
    struct BadOracle;
    impl RmpLpOracle for BadOracle {
        fn solve_rmp(&self, rmp: &RmpProblem) -> Result<RmpDualSolution, Refusal> {
            Ok(RmpDualSolution {
                primal_x: vec![Qty::new(0.0); rmp.cols()],
                dual_y: vec![Qty::new(f64::NAN); rmp.rows()],
                safe_dual_bound: None,
                optimal: false,
            })
        }
    }
    let oracle_err = solve_pcpsp_bz(&model, 2, &BadOracle, &config)
        .expect_err("NaN dual from oracle must refuse");
    assert_eq!(
        oracle_err.code,
        RefusalCode::NumericalCertificateFailed207.as_str()
    );
}
