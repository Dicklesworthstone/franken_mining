//! Bounded PDLP guidance for exact production scheduling. The LP point only
//! supplies ranks and release periods; its objective never certifies the plan.
//! Determinism: DeterministicPerIsa

use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::omf::pit::PdlpRmpOracle;
use fmine_lp::pdlp::{self, LpProblem, PdlpOptions, PdlpStatus};
use fmine_optimize::bz::{BzConfig, BzPcpspSolution, solve_pcpsp_bz};
use fmine_optimize::toposort::pcpsp::{PcpspModel, lp, planning::GuidanceSearch};

pub(super) const DEFAULT_ITERATIONS: usize = 100_000;
pub(super) const MAX_ITERATIONS: usize = 1_000_000;
pub(super) const DEFAULT_BZ_ITERATIONS: usize = 128;
pub(super) const MAX_BZ_ITERATIONS: usize = 2_048;
const MAX_COLUMNS: u128 = 1_000_000;
const MAX_ROWS: u128 = 2_000_000;
const MAX_ENTRIES: u128 = 8_000_000;
const TOLERANCE: f64 = 1e-6;

pub(super) struct Guidance {
    pub solution: lp::Solution,
    status: &'static str,
    iterations: u64,
    limit: usize,
    scoped_blocks: usize,
    signed_scope: bool,
    columns: usize,
    rows: usize,
    entries: usize,
}

fn refuse(detail: &str) -> Refusal {
    Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        format!("plan schedule LP guidance: {detail}"),
    )
}

/// Refuse oversized expansions before allocating the sparse relaxation. The
/// entry count includes repeated precedence entries, so it is conservative if
/// assembly combines duplicates. Full-model shares are bounded separately.
fn dimensions(model: &PcpspModel, blocks: &[usize]) -> Result<(), Refusal> {
    let (n, t, d) = (
        blocks.len() as u128,
        model.periods() as u128,
        model.destinations() as u128,
    );
    let arcs: u128 = blocks
        .iter()
        .map(|&b| model.requires(b).map_or(0, <[u32]>::len) as u128)
        .sum();
    let rows = arcs * t + n * (t - 1) + n * t + model.resources() as u128 * t;
    if n * t * (1 + d) > MAX_COLUMNS || model.blocks() as u128 * t > MAX_COLUMNS || rows > MAX_ROWS
    {
        return Err(refuse(
            "work budget exceeded: at most 1000000 columns/full-model block-period cells and 2000000 rows",
        ));
    }
    let mut resource_entries = 0_u128;
    for r in 0..model.resources() {
        for &b in blocks {
            for destination in 0..model.destinations() {
                resource_entries +=
                    u128::from(model.uses(r, b, destination).is_some_and(|q| q != 0));
            }
        }
    }
    let entries =
        2 * arcs * t + 2 * n * (t - 1) + n * (d + 1) + n * (t - 1) * (d + 2) + resource_entries * t;
    if entries > MAX_ENTRIES {
        return Err(refuse(
            "work budget exceeded: at most 8000000 sparse entries",
        ));
    }
    Ok(())
}

pub(super) fn solve(
    model: &PcpspModel,
    decimals: u32,
    iterations: usize,
) -> Result<Guidance, Refusal> {
    if !(1..=MAX_ITERATIONS).contains(&iterations) {
        return Err(refuse("iterations must be 1..=1000000"));
    }
    let scope = lp::scope(model)?;
    dimensions(model, &scope.blocks)?;
    let mut guidance = Guidance {
        solution: lp::Solution::new(model, &[], &[])?,
        status: "empty_scope",
        iterations: 0,
        limit: iterations,
        scoped_blocks: scope.blocks.len(),
        signed_scope: scope.whole,
        columns: 0,
        rows: 0,
        entries: 0,
    };
    if scope.blocks.is_empty() {
        return Ok(guidance);
    }
    let r = lp::relaxation(model, &scope.blocks, decimals)?;
    let cost: Vec<f64> = r.cost.into_iter().map(fmine_units::Qty::value).collect();
    let row_lo: Vec<f64> = r.row_lo.into_iter().map(fmine_units::Qty::value).collect();
    let row_hi: Vec<f64> = r.row_hi.into_iter().map(fmine_units::Qty::value).collect();
    let col_lo: Vec<f64> = r.col_lo.into_iter().map(fmine_units::Qty::value).collect();
    let col_hi: Vec<f64> = r.col_hi.into_iter().map(fmine_units::Qty::value).collect();
    let problem = LpProblem::new(cost, &r.matrix, row_lo, row_hi, col_lo, col_hi)?;
    guidance.columns = problem.cols();
    guidance.rows = problem.rows();
    guidance.entries = problem.nnz();
    let solved = pdlp::solve(
        &problem,
        &PdlpOptions {
            tolerance: fmine_units::Qty::new(TOLERANCE),
            max_iterations: iterations as u64,
            threads: 1,
        },
    )?;
    guidance.status = match solved.status() {
        PdlpStatus::Optimal => "optimal",
        PdlpStatus::IterationLimit => "iteration_limit",
        PdlpStatus::Stopped => "stopped",
        PdlpStatus::Infeasible => {
            return Err(refuse(
                "LP solver reported infeasibility although the empty schedule satisfies every admitted row",
            ));
        }
        PdlpStatus::Unbounded => {
            return Err(refuse(
                "LP solver reported unboundedness although every block share variable is bounded in [0, 1]",
            ));
        }
    };
    guidance.iterations = solved.progress().iterations;
    let x_raw: Vec<f64> = solved.x().iter().map(|v| v.value()).collect();
    guidance.solution = lp::Solution::new(model, &scope.blocks, &x_raw)?;
    Ok(guidance)
}

impl Guidance {
    pub(super) fn json(&self, search: &GuidanceSearch, denominator: i128) -> String {
        format!(
            ",\"lp_guidance\":{{\"method\":\"pdlp_advisory_shares\",\"status\":\"{}\",\"iterations\":{},\"iteration_limit\":{},\"tolerance\":0.000001,\"threads\":1,\"scoped_blocks\":{},\"all_blocks_for_signed_resources\":{},\"columns\":{},\"rows\":{},\"nonzeros\":{},\"column_limit\":{MAX_COLUMNS},\"row_limit\":{MAX_ROWS},\"entry_limit\":{MAX_ENTRIES},\"starts\":{},\"searched_starts\":{},\"polished_seeds\":{},\"best_guided_value\":{},\"lp_objective_used_as_certificate\":false}}",
            self.status,
            self.iterations,
            self.limit,
            self.scoped_blocks,
            self.signed_scope,
            self.columns,
            self.rows,
            self.entries,
            search.starts,
            search.searched,
            search.polished,
            super::ratio(search.best_numerator, denominator)
        )
    }

    pub(super) fn markdown(&self, search: &GuidanceSearch) -> String {
        format!(
            "\nLP guidance: `{}` after {} of {} allowed iterations; {} generated starts, {} distinct searches and {} fractional seeds. LP shares are advisory, including at the iteration limit; every admitted schedule is checked exactly and the reported bound comes from full-model Lagrangian replay.\n",
            self.status,
            self.iterations,
            self.limit,
            search.starts,
            search.searched,
            search.polished
        )
    }
}

pub(super) struct BzRun {
    pub solution: BzPcpspSolution,
    lp_limit: usize,
    bz_limit: usize,
}

pub(super) fn solve_bz(
    model: &PcpspModel,
    decimals: u32,
    lp_iterations: usize,
    bz_iterations: usize,
) -> Result<BzRun, Refusal> {
    if !(1..=MAX_ITERATIONS).contains(&lp_iterations) {
        return Err(refuse("lp-iterations must be 1..=1000000"));
    }
    if !(1..=MAX_BZ_ITERATIONS).contains(&bz_iterations) {
        return Err(refuse("bz-iterations must be 1..=2048"));
    }
    let scope = lp::scope(model)?;
    let cells = (scope.blocks.len() as u128) * (model.periods() as u128);
    if cells > MAX_COLUMNS {
        return Err(refuse(
            "work budget exceeded: at most 1000000 scoped block-period cells for BZ",
        ));
    }
    let oracle = PdlpRmpOracle::new(PdlpOptions {
        tolerance: fmine_units::Qty::new(TOLERANCE),
        max_iterations: lp_iterations as u64,
        threads: 1,
    });
    let config = BzConfig {
        tolerance: fmine_units::Qty::new(TOLERANCE),
        max_iterations: bz_iterations,
    };
    let solution = solve_pcpsp_bz(model, decimals, &oracle, &config)?;
    Ok(BzRun {
        solution,
        lp_limit: lp_iterations,
        bz_limit: bz_iterations,
    })
}

fn fmt_f64(v: f64) -> String {
    if v.is_finite() {
        format!("{v:.12}")
    } else {
        "null".into()
    }
}

impl BzRun {
    pub(super) fn json(
        &self,
        bz_bound_used: bool,
        primal_polished: f64,
        certified_gap: f64,
    ) -> String {
        let history_json = self
            .solution
            .history
            .iter()
            .map(|h| {
                let rmp_dual = h
                    .rmp_dual_ub
                    .map_or_else(|| "null".to_string(), |v| fmt_f64(v.value()));
                format!(
                    "{{\"solver\":\"bz\",\"bz_iter\":{},\"partition_size\":{},\"rmp_cols\":{},\"rmp_rows\":{},\"rmp_dual\":{rmp_dual},\"pricing_rc\":{},\"primal_lb\":{},\"dual_ub_lo\":{},\"dual_ub_hi\":{},\"best_dual_ub_hi\":{},\"relative_gap\":{},\"cells_split\":{}}}",
                    h.iteration,
                    h.partition_cells,
                    h.rmp_cols,
                    h.rmp_rows,
                    fmt_f64(h.pricing_reduced_cost.value()),
                    fmt_f64(h.primal_lb.value()),
                    fmt_f64(h.iter_dual_ub_lo.value()),
                    fmt_f64(h.iter_dual_ub_hi.value()),
                    fmt_f64(h.best_dual_ub_hi.value()),
                    fmt_f64(h.relative_gap.value()),
                    h.cells_split,
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            ",\"bz_decomposition\":{{\"solver\":\"bz\",\"converged\":{},\"iterations\":{},\"iteration_limit\":{},\"lp_iteration_limit\":{},\"tolerance\":0.000001,\"scoped_blocks\":{},\"final_partition_cells\":{},\"primal_objective\":{},\"safe_dual_upper_lo\":{},\"safe_dual_upper_hi\":{},\"relative_gap\":{},\"bz_bound_used\":{},\"primal_polished\":{},\"certified_gap\":{},\"verdict\":\"PASS\",\"reserve_disclosure_claim\":{},\"execution_authorized\":{},\"geotechnical_signoff\":{},\"regulatory_compliance_claim\":{},\"history\":[{history_json}]}}",
            self.solution.converged,
            self.solution.history.len(),
            self.bz_limit,
            self.lp_limit,
            self.solution.scoped_blocks.len(),
            self.solution.final_partition_cells,
            fmt_f64(self.solution.primal_objective.value()),
            fmt_f64(self.solution.safe_dual_upper_lo.value()),
            fmt_f64(self.solution.safe_dual_upper_hi.value()),
            fmt_f64(self.solution.relative_gap.value()),
            bz_bound_used,
            fmt_f64(primal_polished),
            fmt_f64(certified_gap),
            self.solution.reserve_disclosure_claim(),
            self.solution.execution_authorized(),
            self.solution.geotechnical_signoff(),
            self.solution.regulatory_compliance_claim(),
        )
    }

    pub(super) fn markdown(&self, bz_bound_used: bool) -> String {
        format!(
            "\nBienstock–Zuckerberg decomposition: converged={} after {} of {} iterations (final partition {} cells, LP RMP limit {} iters); outward safe dual upper bound [{:.6}, {:.6}] vs lifted LP primal {:.6} (rel gap {:.3e}); BZ full-model integer Lagrangian bound selected: {}.\n",
            self.solution.converged,
            self.solution.history.len(),
            self.bz_limit,
            self.solution.final_partition_cells,
            self.lp_limit,
            self.solution.safe_dual_upper_lo.value(),
            self.solution.safe_dual_upper_hi.value(),
            self.solution.primal_objective.value(),
            self.solution.relative_gap.value(),
            bz_bound_used,
        )
    }
}
