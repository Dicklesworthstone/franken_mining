//! Layer-`V` integration test verifying `fmine-io::omf::pit::PdlpRmpOracle` (`fmine-lp`
//! `solve_presolved` injected into `fmine-optimize::bz` with zero `E → E` edge!) on CPIT and
//! PCPSP mine schedules (`NB-22.2`).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use fmine_core::plan_cert::{PlanCalibrationStatus, PlanCertificate, PlanHorizon};
use fmine_io::omf::pit::PdlpRmpOracle;
use fmine_lp::pdlp::{LpProblem, PdlpOptions, solve as solve_raw_pdlp};
use fmine_lp::presolve::solve_presolved;
use fmine_optimize::bz::{BzConfig, solve_cpit_bz, solve_pcpsp_bz};
use fmine_optimize::pitflow::{ClosureProblem, minelib::Rounding};
use fmine_optimize::plan_cert::PlanCertMetadata;
use fmine_optimize::polish::{
    certify_bz_cpit_plan, certify_bz_pcpsp_plan, polish_cpit_from_bz, polish_pcpsp_from_bz,
};
use fmine_optimize::toposort::ScheduleProblem;
use fmine_optimize::toposort::lp::relaxation as cpit_relaxation;
use fmine_optimize::toposort::pcpsp::{self, lp as pcpsp_lp, planning};
use fmine_units::Qty;

fn cert_meta(plan_id: &str, denom: u128) -> PlanCertMetadata {
    PlanCertMetadata {
        plan_id: plan_id.to_string(),
        horizon: PlanHorizon::Strategic,
        code_revision: "nb22-2-io-test".to_string(),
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

#[test]
fn pdlp_rmp_oracle_matches_full_cpit_lp_within_1e6_and_seals_plancert() {
    // 10-block, 4-period multi-bench CPIT problem with nontrivial precedence & two resources.
    let weights = vec![-5_i64, -4, -3, 8, 14, 16, 22, 28, 35, 50];
    let requires = vec![
        vec![],
        vec![],
        vec![],
        vec![],
        vec![0, 1],
        vec![1, 2],
        vec![2, 3],
        vec![4, 5],
        vec![5, 6],
        vec![7, 8],
    ];
    let blocks = ClosureProblem::from_requirements(weights, &requires).expect("closure");
    let usage = vec![
        vec![10, 10, 10, 10, 10, 10, 10, 10, 10, 10],
        vec![0, 0, 0, 10, 10, 10, 10, 10, 10, 10],
    ];
    let limits = vec![vec![30, 30, 30, 30], vec![20, 20, 20, 20]];
    let problem = ScheduleProblem::new(blocks, 4, usage, limits).expect("schedule problem");

    // Reference full LP relaxation via `fmine-lp::presolve::solve_presolved`.
    let rel = cpit_relaxation(&problem, 10, 100, 0).expect("cpit relaxation");
    let raw_lp = LpProblem::new(
        rel.cost.into_iter().map(Qty::value).collect(),
        &rel.matrix,
        rel.row_lo.into_iter().map(Qty::value).collect(),
        rel.row_hi.into_iter().map(Qty::value).collect(),
        rel.col_lo.into_iter().map(Qty::value).collect(),
        rel.col_hi.into_iter().map(Qty::value).collect(),
    )
    .expect("lp problem");
    let pdlp_opts = PdlpOptions {
        tolerance: Qty::new(1e-8),
        max_iterations: 200_000,
        threads: 1,
    };
    let raw_sol = solve_presolved(&raw_lp, &pdlp_opts).expect("raw presolved lp");
    let raw_opt = -raw_sol.progress().primal_objective.value();

    // Solve via Bienstock–Zuckerberg using `PdlpRmpOracle`.
    let oracle = PdlpRmpOracle::new(pdlp_opts);
    let bz = solve_cpit_bz(
        &problem,
        10,
        100,
        0,
        &oracle,
        &BzConfig {
            tolerance: Qty::new(1e-6),
            max_iterations: 64,
        },
    )
    .expect("bz cpit");

    assert!(bz.converged, "BZ failed to converge: {:?}", bz.history);
    let rel_err = (bz.primal_objective.value() - raw_opt).abs() / (1.0 + raw_opt.abs());
    assert!(
        rel_err <= 1e-6,
        "BZ primal {} vs raw LP {} rel_err={rel_err}",
        bz.primal_objective.value(),
        raw_opt
    );
    assert!(
        bz.safe_dual_upper_hi.value() >= raw_opt - 1e-6,
        "safe dual upper {} fell below raw LP optimum {raw_opt}",
        bz.safe_dual_upper_hi.value()
    );

    let polished = polish_cpit_from_bz(&problem, [10, 100], &bz, 20, None).expect("polish");
    let cert = certify_bz_cpit_plan(&cert_meta("io-cpit-bz", 1), &problem, [10, 100], &polished)
        .expect("certify");
    let decoded = PlanCertificate::from_bytes(&cert.to_bytes().expect("to_bytes"))
        .expect("decode FMT-PCERT-1");
    assert_eq!(decoded.certificate_digest, cert.certificate_digest);
    assert!(!decoded.execution_authorized);
}

#[test]
fn pdlp_rmp_oracle_matches_full_pcpsp_lp_within_1e6_and_seals_plancert() {
    let pcpsp_text = "\
NAME: io_pcpsp_bz
TYPE: PCPSP
NBLOCKS: 4
NPERIODS: 3
NDESTINATIONS: 2
NRESOURCE_SIDE_CONSTRAINTS: 2
NGENERAL_SIDE_CONSTRAINTS: 0
DISCOUNT_RATE: 0.1
OBJECTIVE_FUNCTION:
0 5 -1
1 22 -2
2 16 -1
3 38 -3
RESOURCE_CONSTRAINT_LIMITS:
0 0 L 20
0 1 L 20
0 2 L 20
1 0 L 12
1 1 L 12
1 2 L 12
RESOURCE_CONSTRAINT_COEFFICIENTS:
0 0 0 10
0 1 0 10
1 0 0 10
1 1 0 10
2 0 0 10
2 1 0 10
3 0 0 10
3 1 0 10
0 0 1 10
1 0 1 10
2 0 1 10
3 0 1 10
";
    let prec_text = "0 0\n1 1 0\n2 1 0\n3 2 1 2\n";
    let model = pcpsp::parse(pcpsp_text, prec_text, 2, Rounding::Refuse, 2).expect("parse");

    let scope = pcpsp_lp::scope(&model).expect("scope");
    let rel = pcpsp_lp::relaxation(&model, &scope.blocks, 2).expect("relaxation");
    let raw_lp = LpProblem::new(
        rel.cost.into_iter().map(Qty::value).collect(),
        &rel.matrix,
        rel.row_lo.into_iter().map(Qty::value).collect(),
        rel.row_hi.into_iter().map(Qty::value).collect(),
        rel.col_lo.into_iter().map(Qty::value).collect(),
        rel.col_hi.into_iter().map(Qty::value).collect(),
    )
    .expect("lp");
    let pdlp_opts = PdlpOptions {
        tolerance: Qty::new(1e-8),
        max_iterations: 200_000,
        threads: 1,
    };
    let raw_sol = solve_raw_pdlp(&raw_lp, &pdlp_opts).expect("raw pdlp");
    let raw_opt = -raw_sol.progress().primal_objective.value();

    let oracle = PdlpRmpOracle::new(pdlp_opts);
    let bz = solve_pcpsp_bz(
        &model,
        2,
        &oracle,
        &BzConfig {
            tolerance: Qty::new(1e-6),
            max_iterations: 64,
        },
    )
    .expect("bz pcpsp");
    assert!(bz.converged, "PCPSP BZ did not converge: {:?}", bz.history);
    let rel_err = (bz.primal_objective.value() - raw_opt).abs() / (1.0 + raw_opt.abs());
    assert!(
        rel_err <= 1e-6,
        "PCPSP BZ primal {} vs raw LP {} rel_err={rel_err}",
        bz.primal_objective.value(),
        raw_opt
    );

    let polished = polish_pcpsp_from_bz(&model, planning::Options::default(), None, &bz, None)
        .expect("polish pcpsp");
    let cert = certify_bz_pcpsp_plan(&cert_meta("io-pcpsp-bz", 100), &model, &polished)
        .expect("certify pcpsp");
    let decoded = PlanCertificate::from_bytes(&cert.to_bytes().expect("to_bytes"))
        .expect("decode FMT-PCERT-1");
    assert_eq!(decoded.certificate_digest, cert.certificate_digest);
    assert!(!decoded.reserve_disclosure_claim);
}
