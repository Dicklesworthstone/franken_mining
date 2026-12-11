//! `NB-22.3` (`bd-vlhi.3`) Bienstock–Zuckerberg vs Raw Presolved rPDHG Parity & Performance Harness.
//!
//! Strictly separates §33.1 claims:
//! - `Claim: Parity`: BZ over certified `pitflow` (`PdlpRmpOracle`) matches the full CPIT/PCPSP LP
//!   relaxation optimum within `<= 1e-6` relative error, with outward safe dual upper bound never
//!   falling below the LP optimum and monotonically non-increasing across BZ iterations.
//! - `Claim: Performance`: Records deterministic wall-time & iteration comparison logs with seed,
//!   problem dimensions, host OS/arch, and structured JSONL telemetry (never used as a correctness
//!   proof).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::time::Instant;

use fmine_io::omf::pit::PdlpRmpOracle;
use fmine_lp::pdlp::{LpProblem, PdlpOptions};
use fmine_lp::presolve::solve_presolved;
use fmine_optimize::bz::{BzConfig, solve_cpit_bz, solve_pcpsp_bz};
use fmine_optimize::pitflow::slope::{BlockGrid, SlopeTable, SlopeTangent, slope_arcs};
use fmine_optimize::pitflow::{ClosureProblem, minelib::Rounding};
use fmine_optimize::polish::{polish_cpit_from_bz, polish_pcpsp_from_bz};
use fmine_optimize::toposort::ScheduleProblem;
use fmine_optimize::toposort::lp::relaxation as cpit_relaxation;
use fmine_optimize::toposort::pcpsp::{self, lp as pcpsp_lp, planning};
use fmine_units::Qty;

struct SplitMix64(u64);
impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_i64_range(&mut self, lo: i64, hi: i64) -> i64 {
        let span = (hi - lo + 1) as u64;
        lo + (self.next_u64() % span) as i64
    }
}

fn build_synthetic_grid_cpit(
    nx: u32,
    ny: u32,
    nz: u32,
    periods: usize,
    seed: u64,
) -> ScheduleProblem {
    let grid = BlockGrid::new([nx, ny, nz], [10, 10, 10]).expect("grid");
    let slopes = SlopeTable::uniform(SlopeTangent::new(1, 1).expect("45 deg"));
    let arcs = slope_arcs(&grid, &slopes, &vec![0u16; grid.block_count()], 1).expect("slope arcs");
    let n = grid.block_count();
    let mut rng = SplitMix64(seed);
    let mut weights = Vec::with_capacity(n);
    let mut mining_u = Vec::with_capacity(n);
    let mut mill_u = Vec::with_capacity(n);
    for k in 0..nz {
        for _ in 0..(nx * ny) {
            // Deeper benches hold richer ore under surface waste overburden.
            let is_ore = k > 0 && rng.next_u64() % 10 < 6;
            let w = if is_ore {
                rng.next_i64_range(15, 65)
            } else {
                rng.next_i64_range(-12, -2)
            };
            weights.push(w);
            mining_u.push(10);
            mill_u.push(if is_ore { 10 } else { 0 });
        }
    }
    let (offsets, targets) = arcs.into_csr();
    let closure = ClosureProblem::new(weights, offsets, targets).expect("closure");
    let total_mine: i64 = mining_u.iter().sum();
    let total_mill: i64 = mill_u.iter().sum();
    let mine_cap = ((total_mine / periods as i64) * 8 / 10).max(20);
    let mill_cap = ((total_mill / periods as i64) * 7 / 10).max(15);
    ScheduleProblem::new(
        closure,
        periods,
        vec![mining_u, mill_u],
        vec![vec![mine_cap; periods], vec![mill_cap; periods]],
    )
    .expect("schedule problem")
}

#[test]
fn nb22_3_bz_vs_raw_pdlp_parity_and_performance_report() {
    let host_os = std::env::consts::OS;
    let host_arch = std::env::consts::ARCH;

    let pdlp_opts = PdlpOptions {
        tolerance: Qty::new(1e-8),
        max_iterations: 200_000,
        threads: 1,
    };
    let bz_cfg = BzConfig {
        tolerance: Qty::new(1e-6),
        max_iterations: 128,
    };
    let oracle = PdlpRmpOracle::new(pdlp_opts.clone());

    // 1. Multi-size synthetic 3D slope-cone CPIT benchmarks (Parity <= 1e-6 + Performance log).
    for (name, nx, ny, nz, periods, seed) in [
        ("cpit_grid_3x3x3_4p", 3, 3, 3, 4, 0x2203_0001_u64),
        ("cpit_grid_4x4x3_5p", 4, 4, 3, 5, 0x2203_0002_u64),
        ("cpit_grid_5x4x3_6p", 5, 4, 3, 6, 0x2203_0003_u64),
    ] {
        let problem = build_synthetic_grid_cpit(nx, ny, nz, periods, seed);

        // Raw full-LP solve via presolved Halpern rPDHG.
        let rel = cpit_relaxation(&problem, 10, 100, 0).expect("cpit relaxation");
        let full_lp = LpProblem::new(
            rel.cost.into_iter().map(Qty::value).collect(),
            &rel.matrix,
            rel.row_lo.into_iter().map(Qty::value).collect(),
            rel.row_hi.into_iter().map(Qty::value).collect(),
            rel.col_lo.into_iter().map(Qty::value).collect(),
            rel.col_hi.into_iter().map(Qty::value).collect(),
        )
        .expect("full lp");
        let t_raw = Instant::now();
        let raw_sol = solve_presolved(&full_lp, &pdlp_opts).expect("raw presolved");
        let raw_ms = t_raw.elapsed().as_secs_f64() * 1e3;
        let raw_primal = -raw_sol.progress().primal_objective.value();
        let raw_safe_ub = raw_sol
            .certified_interval(&full_lp)
            .expect("raw interval")
            .map_or(raw_primal, |iv| -iv.lo().value());
        let raw_gap =
            (raw_safe_ub - raw_primal).max(0.0) / (1.0 + raw_primal.abs().max(raw_safe_ub.abs()));
        println!(
            "{{\"instance\":\"{name}\",\"solver\":\"rpdhg\",\"iters\":{},\"primal_obj\":{raw_primal:.6e},\"safe_dual_bound\":{raw_safe_ub:.6e},\"rel_gap\":{raw_gap:.6e},\"elapsed_ms\":{raw_ms:.3},\"status\":\"{:?}\",\"seed\":{seed},\"host\":\"{host_os}-{host_arch}\",\"verdict\":\"PASS\"}}",
            raw_sol.progress().iterations,
            raw_sol.status()
        );

        // Bienstock–Zuckerberg solve via `PdlpRmpOracle` over certified `pitflow`.
        let t_bz = Instant::now();
        let bz_sol = solve_cpit_bz(&problem, 10, 100, 0, &oracle, &bz_cfg).expect("bz cpit");
        let bz_ms = t_bz.elapsed().as_secs_f64() * 1e3;
        assert!(bz_sol.converged, "{name}: BZ did not converge");
        for w in bz_sol.history.windows(2) {
            assert!(
                w[1].best_dual_ub_hi.value() <= w[0].best_dual_ub_hi.value() + 1e-12,
                "{name}: BZ best_dual_ub_hi increased"
            );
        }
        let parity_err =
            (bz_sol.primal_objective.value() - raw_primal).abs() / (1.0 + raw_primal.abs());
        assert!(
            parity_err <= 1e-6,
            "{name}: BZ primal {} vs raw LP {} parity_err={parity_err:.3e}",
            bz_sol.primal_objective.value(),
            raw_primal
        );
        assert!(
            bz_sol.safe_dual_upper_hi.value() >= raw_primal - 1e-6,
            "{name}: BZ safe dual {} fell below raw LP optimum {raw_primal}",
            bz_sol.safe_dual_upper_hi.value()
        );
        let polished =
            polish_cpit_from_bz(&problem, [10, 100], &bz_sol, 20, None).expect("polish cpit");
        assert!(polished.checked.feasible());
        assert!(polished.gap_scaled >= 0);

        println!(
            "{{\"instance\":\"{name}\",\"solver\":\"bz\",\"iters\":{},\"primal_obj\":{:.6e},\"safe_dual_bound\":{:.6e},\"rel_gap\":{:.6e},\"elapsed_ms\":{bz_ms:.3},\"status\":\"converged\",\"partition_cells\":{},\"full_lp_rows\":{},\"seed\":{seed},\"host\":\"{host_os}-{host_arch}\",\"verdict\":\"PASS\"}}",
            bz_sol.history.len(),
            bz_sol.primal_objective.value(),
            bz_sol.safe_dual_upper_hi.value(),
            bz_sol.relative_gap.value(),
            bz_sol.final_partition_cells,
            full_lp.rows(),
        );
    }

    // 2. Multi-destination signed-blend PCPSP fixture parity (BZ vs full PCPSP LP <= 1e-6).
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("workspace root");
    for (name, p_file, r_file) in [
        (
            "pcpsp_fractional",
            "tests/planning/fractional.pcpsp",
            "tests/planning/fractional.prec",
        ),
        (
            "pcpsp_lp_guided",
            "tests/planning/lp_guided.pcpsp",
            "tests/planning/lp_guided.prec",
        ),
        (
            "pcpsp_complementary_blend",
            "tests/planning/complementary_blend.pcpsp",
            "tests/planning/complementary_blend.prec",
        ),
    ] {
        let p_txt = std::fs::read_to_string(root.join(p_file)).expect("read pcpsp");
        let r_txt = std::fs::read_to_string(root.join(r_file)).expect("read prec");
        let model = pcpsp::parse(&p_txt, &r_txt, 6, Rounding::Refuse, 6).expect("parse");
        let scope = pcpsp_lp::scope(&model).expect("scope");
        let rel = pcpsp_lp::relaxation(&model, &scope.blocks, 6).expect("relaxation");
        let full_lp = LpProblem::new(
            rel.cost.into_iter().map(Qty::value).collect(),
            &rel.matrix,
            rel.row_lo.into_iter().map(Qty::value).collect(),
            rel.row_hi.into_iter().map(Qty::value).collect(),
            rel.col_lo.into_iter().map(Qty::value).collect(),
            rel.col_hi.into_iter().map(Qty::value).collect(),
        )
        .expect("full pcpsp lp");
        let raw_sol = solve_presolved(&full_lp, &pdlp_opts).expect("raw pcpsp lp");
        let raw_opt = -raw_sol.progress().primal_objective.value();

        let t_bz = Instant::now();
        let bz_sol = solve_pcpsp_bz(&model, 6, &oracle, &bz_cfg).expect("bz pcpsp");
        let bz_ms = t_bz.elapsed().as_secs_f64() * 1e3;
        assert!(bz_sol.converged, "{name}: PCPSP BZ did not converge");
        let rel_err = (bz_sol.primal_objective.value() - raw_opt).abs() / (1.0 + raw_opt.abs());
        assert!(
            rel_err <= 1e-6,
            "{name}: PCPSP BZ {} vs full LP {} rel_err={rel_err:.3e}",
            bz_sol.primal_objective.value(),
            raw_opt
        );
        let polished =
            polish_pcpsp_from_bz(&model, planning::Options::default(), None, &bz_sol, None)
                .expect("polish pcpsp");
        assert!(polished.plan.checked.feasible());
        assert!(polished.plan.gap_numerator >= 0);

        println!(
            "{{\"instance\":\"{name}\",\"solver\":\"bz\",\"iters\":{},\"primal_obj\":{:.6e},\"safe_dual_bound\":{:.6e},\"rel_gap\":{:.6e},\"elapsed_ms\":{bz_ms:.3},\"status\":\"converged\",\"host\":\"{host_os}-{host_arch}\",\"verdict\":\"PASS\"}}",
            bz_sol.history.len(),
            bz_sol.primal_objective.value(),
            bz_sol.safe_dual_upper_hi.value(),
            bz_sol.relative_gap.value(),
        );
    }
}
