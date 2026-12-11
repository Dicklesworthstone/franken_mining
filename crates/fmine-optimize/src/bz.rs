//! Bienstock–Zuckerberg (2010) partition-refinement LP decomposition over certified Hochbaum
//! pseudoflow (`pitflow`) for CPIT and PCPSP mine schedules (`NB-22.2`, plan §15.4).
//!
//! Determinism: BitwisePortable (IEEE-754 `+ − × ÷`, `mul_add`, `next_up`/`next_down` EFT
//! outward rounding, exact `i64`/`i128` `pitflow::solve` + `pitflow::verify`, and `BTreeMap`/
//! `BTreeSet` canonical ordering; zero `fmine-lp` dependency so Layer `E` stays `L-1` clean).
//!
//! Because `fmine-optimize` and `fmine-lp` are both Layer `E` crates with no `E → E` edge, the
//! Restricted Master Problem (RMP) LP solver is injected through [`RmpLpOracle`]. V/U adapters
//! (`fmine-io`, `fmine-cli`) supply `fmine-lp` while unit/oracle tests can inject either `fmine-lp`
//! or a reference solver with zero topology churn.

use std::collections::{BTreeMap, BTreeSet};

use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::sparse::{Coo, Csr};
use fmine_units::Qty;

use crate::pitflow::minelib::MAX_DECIMALS;
use crate::pitflow::{
    ABS_VALUE_SUM_LIMIT, ClosureProblem, solve as pitflow_solve, verify as pitflow_verify,
};
use crate::toposort::ScheduleProblem;
use crate::toposort::cpit::RATE_SCALE;
use crate::toposort::lp::{self as cpit_lp, Lagrangian, LpBound, LpCost, Shares};
use crate::toposort::pcpsp::{self, PcpspModel};
use crate::toposort::search::{DISCOUNT_SCALE, discount_factors};

/// Unit marker for discounted LP objectives and certified BZ upper/lower bounds (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BzObjective;

/// Unit marker for dimensionless BZ relative optimality gaps and tolerances (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BzGap;

/// Unit marker for RMP primal/dual vector entries crossing [`RmpLpOracle`] (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BzScalar;

const EFT_PRODUCT_MIN: f64 = 1.0e-289;
const MAX_BZ_ITERATIONS: usize = 2_048;
const PRICE_INT_CAP: f64 = 4_611_686_018_427_387_904.0;

fn refuse(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, detail)
}

fn id(x: usize) -> Result<u32, Refusal> {
    u32::try_from(x).map_err(|_| refuse(format!("bz: index {x} overflows u32")))
}

/// Exact IEEE-754 power of two `2^exp` for `-1022 <= exp <= 1023` without `f64::powi` (`PO-NUM-2`).
#[inline]
fn pow2(exp: i32) -> f64 {
    let biased = (1023_i32 + exp.clamp(-1022, 1023)) as u64;
    f64::from_bits(biased << 52)
}

/// Largest `f64` not above `a * b` (error-free transformation outward rounding).
#[inline]
fn mul_lo(a: f64, b: f64) -> f64 {
    if a == 0.0 || b == 0.0 {
        return 0.0;
    }
    let p = a * b;
    if p == f64::INFINITY {
        return f64::MAX;
    }
    if !p.is_finite() || p.abs() < EFT_PRODUCT_MIN {
        return p.next_down();
    }
    if a.mul_add(b, -p) < 0.0 {
        p.next_down()
    } else {
        p
    }
}

/// Smallest `f64` not below `a * b`.
#[inline]
fn mul_hi(a: f64, b: f64) -> f64 {
    -mul_lo(-a, b)
}

#[inline]
fn sum_error(a: f64, b: f64, s: f64) -> Option<f64> {
    let bb = s - a;
    let t = (a - (s - bb)) + (b - bb);
    t.is_finite().then_some(t)
}

/// Largest `f64` not above `a + b`.
#[inline]
fn add_lo(a: f64, b: f64) -> f64 {
    let s = a + b;
    if s == f64::INFINITY {
        return f64::MAX;
    }
    if !s.is_finite() {
        return s;
    }
    match sum_error(a, b, s) {
        Some(t) if t >= 0.0 => s,
        _ => s.next_down(),
    }
}

/// Smallest `f64` not below `a + b`.
#[inline]
fn add_hi(a: f64, b: f64) -> f64 {
    -add_lo(-a, -b)
}

/// Smallest `f64` not below `a / b`, for `b > 0`.
#[inline]
fn div_hi(a: f64, b: f64) -> f64 {
    let q = a / b;
    if !q.is_finite() || a == 0.0 {
        return q;
    }
    if q.abs() < EFT_PRODUCT_MIN || a.abs() < EFT_PRODUCT_MIN {
        return q.next_up();
    }
    if q.mul_add(b, -a) < 0.0 {
        q.next_up()
    } else {
        q
    }
}

/// Largest `f64` not above `a / b`, for `b > 0`.
#[inline]
fn div_lo(a: f64, b: f64) -> f64 {
    -div_hi(-a, b)
}

/// `base^exp` by repeated squaring (exact parity with `toposort::lp::relaxation`).
fn power(mut base: f64, mut exp: usize) -> f64 {
    let mut product = 1.0;
    loop {
        if exp & 1 == 1 {
            product *= base;
        }
        exp >>= 1;
        if exp == 0 {
            return product;
        }
        base *= base;
    }
}

fn float_factors(
    rate: i64,
    rate_scale: i64,
    decimals: u32,
    periods: usize,
) -> Result<(Vec<f64>, f64), Refusal> {
    if rate < 0 || rate_scale <= 0 {
        return Err(refuse(format!(
            "bz: invalid discount rate {rate}/{rate_scale}"
        )));
    }
    if decimals > MAX_DECIMALS {
        return Err(refuse(format!(
            "bz: decimals {decimals} exceeds maximum {MAX_DECIMALS}"
        )));
    }
    let r = rate as f64 / rate_scale as f64;
    let scale = (0..decimals).fold(1.0_f64, |s, _| s * 10.0);
    Ok((
        (0..periods).map(|t| 1.0 / power(1.0 + r, t)).collect(),
        scale,
    ))
}

/// Aggregated Restricted Master Problem (`min cost·x s.t. row_lo <= matrix·x <= row_hi, col_lo <= x <= col_hi`)
/// handed by the BZ engine to an injected [`RmpLpOracle`].
#[derive(Debug, Clone, PartialEq)]
pub struct RmpProblem {
    /// Objective cost vector (minimization: negative discounted profit).
    pub cost: Vec<Qty<LpCost>>,
    /// Sparse constraint matrix in CSR format.
    pub matrix: Csr,
    /// Row lower bounds (`-∞` when unbounded below).
    pub row_lo: Vec<Qty<LpBound>>,
    /// Row upper bounds (`+∞` when unbounded above).
    pub row_hi: Vec<Qty<LpBound>>,
    /// Column lower bounds (`0.0`).
    pub col_lo: Vec<Qty<LpBound>>,
    /// Column upper bounds (`1.0`).
    pub col_hi: Vec<Qty<LpBound>>,
    /// Starting row index of the `resources * periods` side-constraint block inside `matrix`.
    pub resource_row_start: usize,
    /// Number of side-constraint rows (`resources * periods`, ordered by `r * periods + t`).
    pub resource_row_count: usize,
}

impl RmpProblem {
    /// Number of constraint rows.
    #[must_use]
    pub fn rows(&self) -> usize {
        self.row_lo.len()
    }

    /// Number of variables.
    #[must_use]
    pub fn cols(&self) -> usize {
        self.cost.len()
    }
}

/// Solution returned by an [`RmpLpOracle`] for one [`RmpProblem`].
#[derive(Debug, Clone, PartialEq)]
pub struct RmpDualSolution {
    /// Primal aggregate variable values `x ∈ [0, 1]`.
    pub primal_x: Vec<Qty<BzScalar>>,
    /// Row dual multipliers `y` for minimization (`y_i <= 0` for `<=` resource rows).
    pub dual_y: Vec<Qty<BzScalar>>,
    /// Optional certified outward lower bound on the minimization objective `min cost·x`.
    pub safe_dual_bound: Option<Qty<LpCost>>,
    /// Whether the LP oracle reported convergence within its stopping tolerance.
    pub optimal: bool,
}

/// Layer-`E` LP oracle seam decoupling Bienstock–Zuckerberg from concrete LP solver crates (`L-1`).
pub trait RmpLpOracle {
    /// Solve the aggregated Restricted Master Problem `rmp`.
    ///
    /// # Errors
    /// Returns `FMINE-REF-207` on invalid dimensions, infeasibility, unboundedness, or solver failure.
    fn solve_rmp(&self, rmp: &RmpProblem) -> Result<RmpDualSolution, Refusal>;
}

/// Tuning parameters for Bienstock–Zuckerberg partition refinement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BzConfig {
    /// Target relative optimality gap `(U - L) / (1 + max(|L|, |U|))` in `(0, 1)`.
    pub tolerance: Qty<BzGap>,
    /// Maximum BZ partition-refinement iterations (`1..=2048`).
    pub max_iterations: usize,
}

impl Default for BzConfig {
    fn default() -> Self {
        Self {
            tolerance: Qty::new(1e-6),
            max_iterations: 128,
        }
    }
}

impl BzConfig {
    fn validate(&self) -> Result<(), Refusal> {
        let tol = self.tolerance.value();
        if !tol.is_finite() || tol <= 0.0 || tol >= 1.0 {
            return Err(refuse(format!("bz: tolerance {tol} must lie in (0, 1)")));
        }
        if self.max_iterations == 0 || self.max_iterations > MAX_BZ_ITERATIONS {
            return Err(refuse(format!(
                "bz: max_iterations {} must lie in 1..={MAX_BZ_ITERATIONS}",
                self.max_iterations
            )));
        }
        Ok(())
    }
}

/// Convergence telemetry emitted for each Bienstock–Zuckerberg iteration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BzIterationRecord {
    pub iteration: usize,
    pub partition_cells: usize,
    pub rmp_cols: usize,
    pub rmp_rows: usize,
    /// Valid primal lower bound from the lifted RMP solution (profit maximization).
    pub primal_lb: Qty<BzObjective>,
    /// Current iteration's outward-interval certified Lagrangian upper bound (profit maximization).
    pub iter_dual_ub_lo: Qty<BzObjective>,
    pub iter_dual_ub_hi: Qty<BzObjective>,
    /// Optional RMP safe dual upper bound (`-rmp_sol.safe_dual_bound`, profit maximization).
    pub rmp_dual_ub: Option<Qty<BzObjective>>,
    /// Pricing reduced-cost gap `(iter_dual_ub_hi - primal_lb).max(0.0)` at current `π`.
    pub pricing_reduced_cost: Qty<BzObjective>,
    /// Monotonically non-increasing best certified upper bound across iterations `0..=iteration`.
    pub best_dual_ub_hi: Qty<BzObjective>,
    /// Relative optimality gap `(best_dual_ub_hi - primal_lb) / (1 + max(|primal_lb|, |best_dual_ub_hi|))`.
    pub relative_gap: Qty<BzGap>,
    /// Number of partition cells split by the certified `pitflow` pricing closure.
    pub cells_split: usize,
}

/// Certified Bienstock–Zuckerberg solution for a CPIT [`ScheduleProblem`].
#[derive(Debug, Clone, PartialEq)]
pub struct BzCpitSolution {
    /// Precedence- and capacity-feasible fractional LP shares `w[b][t]`.
    pub shares: Shares,
    /// Certified primal LP objective (maximization, in model decimal units).
    pub primal_objective: Qty<BzObjective>,
    /// Best outward-interval certified Lagrangian dual upper bound `[lo, hi]` (`hi >= z*_LP`).
    pub safe_dual_upper_lo: Qty<BzObjective>,
    pub safe_dual_upper_hi: Qty<BzObjective>,
    /// Final certified relative optimality gap `(safe_dual_upper_hi - primal_objective) / (1 + scale)`.
    pub relative_gap: Qty<BzGap>,
    /// Whether BZ terminated within `config.tolerance` (or exact zero-split closure optimality).
    pub converged: bool,
    /// Final partition cell count `|P|`.
    pub final_partition_cells: usize,
    /// Per-iteration monotone convergence trace.
    pub history: Vec<BzIterationRecord>,
    /// Independently replayed exact `i128` full-model Lagrangian certificate at the best BZ prices.
    pub exact_lagrangian: Lagrangian,
}

impl BzCpitSolution {
    /// INV-002: optimization outputs never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Certified Bienstock–Zuckerberg solution for a multi-destination [`PcpspModel`].
#[derive(Debug, Clone, PartialEq)]
pub struct BzPcpspSolution {
    /// Scoped block indices solved by BZ (`pcpsp::lp::scope`).
    pub scoped_blocks: Vec<usize>,
    /// Precedence- and capacity-feasible fractional LP solution over every model block.
    pub lp_solution: pcpsp::lp::Solution,
    /// Certified primal LP objective (maximization, in model decimal units).
    pub primal_objective: Qty<BzObjective>,
    /// Best outward-interval certified Lagrangian dual upper bound `[lo, hi]` (`hi >= z*_LP`).
    pub safe_dual_upper_lo: Qty<BzObjective>,
    pub safe_dual_upper_hi: Qty<BzObjective>,
    /// Final certified relative optimality gap.
    pub relative_gap: Qty<BzGap>,
    /// Whether BZ terminated within `config.tolerance` (or exact zero-split closure optimality).
    pub converged: bool,
    /// Final partition cell count `|P|`.
    pub final_partition_cells: usize,
    /// Per-iteration monotone convergence trace.
    pub history: Vec<BzIterationRecord>,
    /// Independently replayed exact `i128` full-model Lagrangian certificate at the best BZ prices.
    pub exact_lagrangian: Lagrangian,
}

impl BzPcpspSolution {
    /// INV-002: optimization outputs never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: optimization outputs never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Time-expanded precedence graph in CSR form ready for certified `pitflow::solve` + `verify`.
struct TimeExpandedDag {
    offsets: Vec<usize>,
    targets: Vec<u32>,
}

fn build_time_expanded_dag(
    n_blocks: usize,
    periods: usize,
    requires: &[Vec<u32>],
) -> Result<TimeExpandedDag, Refusal> {
    let nodes = n_blocks
        .checked_mul(periods)
        .ok_or_else(|| refuse("bz: block * period count overflows usize"))?;
    let arc_sum: usize = requires.iter().map(Vec::len).sum();
    let total_arcs = arc_sum
        .checked_mul(periods)
        .and_then(|a| a.checked_add(nodes))
        .ok_or_else(|| refuse("bz: time-expanded arc count overflows usize"))?;
    let mut offsets = Vec::with_capacity(nodes + 1);
    offsets.push(0);
    let mut targets = Vec::with_capacity(total_arcs);
    for t in 0..periods {
        for (i, reqs) in requires.iter().enumerate() {
            for &q in reqs {
                targets.push(id(t * n_blocks + q as usize)?);
            }
            if t + 1 < periods {
                targets.push(id((t + 1) * n_blocks + i)?);
            }
            offsets.push(targets.len());
        }
    }
    Ok(TimeExpandedDag { offsets, targets })
}

/// Certified pricing output from one exact Hochbaum `pitflow` call.
struct PricingResult {
    /// Optimal closed subset indicator over time-expanded nodes `t * n + i`.
    in_closure: Vec<bool>,
    /// Optimal destination index per `(t * n + i)` (`0` for single-destination CPIT).
    best_dest: Vec<u32>,
    /// Outward lower enclosure of `U(π)` (in model decimal units).
    dual_ub_lo: f64,
    /// Outward upper enclosure of `U(π)` (`dual_ub_hi >= z*_LP` guaranteed!).
    dual_ub_hi: f64,
}

/// Computes outward-rounded `pitflow` weights, invokes `pitflow::solve` + `pitflow::verify`,
/// and returns both the exact optimal closure and an outward-directed interval `[lo, hi]`
/// enclosing `U(π) = Σ π_{r,t} cap_{r,t} + max_{S closed} w̃(S; π)`.
#[allow(clippy::too_many_arguments)]
fn price_via_pitflow(
    n_blocks: usize,
    periods: usize,
    destinations: usize,
    resources: usize,
    dag: &TimeExpandedDag,
    // `profit_table[i][d][t]` returns `(val_lo, val_hi)` for `value[i][d] * f_t / scale`.
    profit_table: &[Vec<Vec<(f64, f64)>>],
    // `use_table[r][i][d]` is `(u_lo, u_hi)` enclosing `use[r][i][d] / scale`.
    use_table: &[Vec<Vec<(f64, f64)>>],
    // `cap_table[r][t]` is `(c_lo, c_hi)` enclosing `limit[r][t] / scale`.
    cap_table: &[Vec<(f64, f64)>],
    pi: &[Vec<f64>],
) -> Result<PricingResult, Refusal> {
    let nodes = n_blocks * periods;
    if nodes == 0 {
        return Ok(PricingResult {
            in_closure: Vec::new(),
            best_dest: Vec::new(),
            dual_ub_lo: 0.0,
            dual_ub_hi: 0.0,
        });
    }

    // For each `(i, t)`, choose `d* = argmax_d (profit[i][d][t] - Σ_r pi[r][t] * use[r][i][d])`
    // while enclosing `max_d` rigorously by `[max_d lo_d, max_d hi_d]` so overlapping intervals
    // can never understate the upper bound or overstate the lower bound.
    let mut best_dest = vec![0_u32; nodes];
    let mut node_w_lo = vec![0.0_f64; nodes];
    let mut node_w_hi = vec![0.0_f64; nodes];

    for i in 0..n_blocks {
        let mut next_lo = 0.0_f64;
        let mut next_hi = 0.0_f64;
        for t in (0..periods).rev() {
            let mut chosen_d = 0usize;
            let mut chosen_mid = f64::NEG_INFINITY;
            let mut max_lo = f64::NEG_INFINITY;
            let mut max_hi = f64::NEG_INFINITY;
            for d in 0..destinations {
                let (mut lo, mut hi) = profit_table[i][d][t];
                for r in 0..resources {
                    let (u_lo, u_hi) = use_table[r][i][d];
                    if u_lo != 0.0 || u_hi != 0.0 {
                        let p = pi[r][t];
                        // Since `p >= 0`, `p * u ∈ [mul_lo(p, u_lo), mul_hi(p, u_hi)]` for any sign of `u`.
                        lo = add_lo(lo, -mul_hi(p, u_hi));
                        hi = add_hi(hi, -mul_lo(p, u_lo));
                    }
                }
                if lo > max_lo {
                    max_lo = lo;
                }
                if hi > max_hi {
                    max_hi = hi;
                }
                let mid = 0.5 * (lo + hi);
                if mid > chosen_mid {
                    chosen_mid = mid;
                    chosen_d = d;
                }
            }
            let node = t * n_blocks + i;
            best_dest[node] = u32::try_from(chosen_d)
                .map_err(|_| refuse("bz: destination index overflows u32"))?;
            // Node weight in "by" variables is `v*(i, t) - v*(i, t+1)`:
            // its upper bound is `max_hi - next_lo`, its lower bound is `max_lo - next_hi`.
            node_w_lo[node] = add_lo(max_lo, -next_hi);
            node_w_hi[node] = add_hi(max_hi, -next_lo);
            next_lo = max_lo;
            next_hi = max_hi;
        }
    }

    // Choose a power-of-two scaling factor `S = 2^k` so integer weights fit safely within
    // `pitflow`'s `ABS_VALUE_SUM_LIMIT` while preserving maximum precision (`~10^12`).
    let sum_abs: f64 = node_w_hi
        .iter()
        .zip(&node_w_lo)
        .map(|(hi, lo)| hi.abs().max(lo.abs()))
        .sum();
    let max_sum_budget = (ABS_VALUE_SUM_LIMIT as f64) * 0.25;
    let scale_pow: f64 = if sum_abs <= 0.0 {
        1.0
    } else {
        // Choose power of two `2^exp` with `sum_abs * 2^exp <= max_sum_budget` and `exp <= 36`.
        let mut exp: i32 = 36;
        while exp > -60 {
            let s = pow2(exp);
            // Account for `+1` ceiling slack per node when checking `ABS_VALUE_SUM_LIMIT`.
            if sum_abs * s + (nodes as f64) * 2.0 < max_sum_budget {
                break;
            }
            exp -= 1;
        }
        pow2(exp)
    };

    // Ceiling-rounded integer weights: `w_int[u] / scale_pow >= node_w_hi[u] >= exact weight`.
    // Therefore `pitflow_opt / scale_pow >= max_{S closed} exact_weight(S)` holds strictly!
    let mut w_int = Vec::with_capacity(nodes);
    let mut sum_int_abs: i128 = 0;
    for &wh in &node_w_hi {
        let scaled = mul_hi(wh, scale_pow).ceil();
        if !scaled.is_finite() || scaled.abs() > (i64::MAX as f64) * 0.5 {
            return Err(refuse(format!(
                "bz pricing: scaled closure weight {scaled} outside i64 range"
            )));
        }
        let wi = scaled as i64;
        sum_int_abs = sum_int_abs
            .checked_add(i128::from(wi).abs())
            .ok_or_else(|| refuse("bz pricing: weight sum overflow"))?;
        w_int.push(wi);
    }
    if sum_int_abs >= ABS_VALUE_SUM_LIMIT {
        return Err(refuse(
            "bz pricing: integer closure weights exceeded pitflow ABS_VALUE_SUM_LIMIT",
        ));
    }

    let closure_problem = ClosureProblem::new(w_int, dag.offsets.clone(), dag.targets.clone())?;
    let pit = pitflow_solve(&closure_problem)?;
    let verified_val = pitflow_verify(&closure_problem, pit.in_pit(), pit.arc_flow())?;
    if verified_val != pit.value() {
        return Err(refuse(format!(
            "bz pricing: pitflow certificate mismatch ({verified_val} != {})",
            pit.value()
        )));
    }

    // Outward upper bound on `max_{S closed} w̃(S; π)` from exact integer `verified_val / scale_pow`.
    let closure_hi = div_hi(verified_val as f64, scale_pow);
    // Outward lower bound on `w̃(S*; π)` evaluated on the chosen closure `S*` using `node_w_lo`.
    let mut closure_lo = 0.0_f64;
    for (&on, &wl) in pit.in_pit().iter().zip(&node_w_lo) {
        if on {
            closure_lo = add_lo(closure_lo, wl);
        }
    }

    // Add `Σ_{r, t} pi[r][t] * cap[r][t]` with outward rounding (`p >= 0`).
    let mut cap_lo = 0.0_f64;
    let mut cap_hi = 0.0_f64;
    for r in 0..resources {
        for t in 0..periods {
            let p = pi[r][t];
            let (c_lo, c_hi) = cap_table[r][t];
            if p != 0.0 && (c_lo != 0.0 || c_hi != 0.0) {
                cap_lo = add_lo(cap_lo, mul_lo(p, c_lo));
                cap_hi = add_hi(cap_hi, mul_hi(p, c_hi));
            }
        }
    }

    let dual_ub_lo = add_lo(closure_lo, cap_lo);
    let dual_ub_hi = add_hi(closure_hi, cap_hi);
    if !dual_ub_lo.is_finite() || !dual_ub_hi.is_finite() || dual_ub_lo > dual_ub_hi {
        return Err(refuse(format!(
            "bz pricing: invalid outward dual interval [{dual_ub_lo}, {dual_ub_hi}]"
        )));
    }

    Ok(PricingResult {
        in_closure: pit.in_pit().to_vec(),
        best_dest,
        dual_ub_lo,
        dual_ub_hi,
    })
}

/// Refines a partition `cell_of[node] -> cell_id` in-place using per-node split keys `(in_closure, dest)`.
/// Returns `(new_cell_count, cells_split)`.
fn refine_partition(cell_of: &mut [usize], keys: &[(bool, u32)]) -> (usize, usize) {
    let mut by_cell: BTreeMap<usize, BTreeMap<(bool, u32), Vec<usize>>> = BTreeMap::new();
    for (node, (&c, &k)) in cell_of.iter().zip(keys).enumerate() {
        by_cell
            .entry(c)
            .or_default()
            .entry(k)
            .or_default()
            .push(node);
    }
    let mut next_id = 0usize;
    let mut cells_split = 0usize;
    for (_old_c, groups) in by_cell {
        if groups.len() > 1 {
            cells_split += 1;
        }
        for (_k, nodes) in groups {
            for node in nodes {
                cell_of[node] = next_id;
            }
            next_id += 1;
        }
    }
    (next_id, cells_split)
}

/// Validates oracle output dimensions and finiteness.
fn validate_rmp_solution(rmp: &RmpProblem, sol: &RmpDualSolution) -> Result<(), Refusal> {
    if sol.primal_x.len() != rmp.cols() {
        return Err(refuse(format!(
            "bz oracle: returned {} primal values for {} RMP columns",
            sol.primal_x.len(),
            rmp.cols()
        )));
    }
    if sol.dual_y.len() != rmp.rows() {
        return Err(refuse(format!(
            "bz oracle: returned {} dual multipliers for {} RMP rows",
            sol.dual_y.len(),
            rmp.rows()
        )));
    }
    if let Some(j) = sol.primal_x.iter().position(|v| !v.value().is_finite()) {
        return Err(refuse(format!(
            "bz oracle: non-finite primal value at column {j}"
        )));
    }
    if let Some(i) = sol.dual_y.iter().position(|v| !v.value().is_finite()) {
        return Err(refuse(format!(
            "bz oracle: non-finite dual multiplier at row {i}"
        )));
    }
    Ok(())
}

/// Converts unscaled LP shadow prices `pi[r][t]` (in `1 / 10^decimals` units) into non-negative
/// integer `i64` prices scaled by `DISCOUNT_SCALE` for exact `i128` full-model `lagrangian_value`.
fn to_integer_lagrangian_prices(pi: &[Vec<f64>]) -> Vec<Vec<i64>> {
    let scale = DISCOUNT_SCALE as f64;
    pi.iter()
        .map(|row| {
            row.iter()
                .map(|&p| {
                    let scaled = (p.max(0.0) * scale).round();
                    if !scaled.is_finite() || scaled <= 0.0 {
                        0_i64
                    } else if scaled >= PRICE_INT_CAP {
                        PRICE_INT_CAP as i64
                    } else {
                        scaled as i64
                    }
                })
                .collect()
        })
        .collect()
}

/// Solves a CPIT [`ScheduleProblem`] LP relaxation via Bienstock–Zuckerberg partition refinement
/// over certified Hochbaum `pitflow`, returning lifted fractional shares, outward-interval safe
/// dual upper bounds, and an independently replayed exact `i128` [`Lagrangian`] certificate.
///
/// # Errors
/// `FMINE-REF-207` on invalid config/discount/decimals, oracle failure, or certificate failure.
pub fn solve_cpit_bz(
    problem: &ScheduleProblem,
    rate: i64,
    rate_scale: i64,
    decimals: u32,
    oracle: &dyn RmpLpOracle,
    config: &BzConfig,
) -> Result<BzCpitSolution, Refusal> {
    config.validate()?;
    let blocks = problem.blocks();
    let n = blocks.node_count();
    let periods = problem.periods();
    let resources = problem.resources();
    let (f_vec, scale) = float_factors(rate, rate_scale, decimals, periods)?;
    let int_factors = discount_factors(rate, rate_scale, periods)?;

    let nodes = n
        .checked_mul(periods)
        .ok_or_else(|| refuse("bz cpit: blocks * periods overflow"))?;
    let requires: Vec<Vec<u32>> = (0..n)
        .map(|b| blocks.requires(b).unwrap_or(&[]).to_vec())
        .collect();
    let dag = build_time_expanded_dag(n, periods, &requires)?;

    // Build outward-bounded profit, use, and cap tables.
    let mut profit_table = vec![vec![vec![(0.0, 0.0); periods]; 1]; n];
    for (b, &w) in blocks.weights().iter().enumerate() {
        let p_lo = div_lo(w as f64, scale);
        let p_hi = div_hi(w as f64, scale);
        for t in 0..periods {
            let f = f_vec[t];
            profit_table[b][0][t] = (mul_lo(p_lo, f), mul_hi(p_hi, f));
        }
    }
    let mut use_table = vec![vec![vec![(0.0_f64, 0.0_f64); 1]; n]; resources];
    let mut use_mid = vec![vec![0.0_f64; n]; resources];
    let mut cap_table = vec![vec![(0.0_f64, 0.0_f64); periods]; resources];
    let mut cap_mid = vec![vec![0.0_f64; periods]; resources];
    for r in 0..resources {
        let u_slice = problem.usage(r).unwrap_or(&[]);
        for (b, &u) in u_slice.iter().enumerate() {
            let uf = u as f64;
            use_table[r][b][0] = (div_lo(uf, scale), div_hi(uf, scale));
            use_mid[r][b] = uf / scale;
        }
        let c_slice = problem.limits(r).unwrap_or(&[]);
        for (t, &c) in c_slice.iter().enumerate() {
            let cf = c as f64;
            cap_table[r][t] = (div_lo(cf, scale), div_hi(cf, scale));
            cap_mid[r][t] = cf / scale;
        }
    }

    // Edge case: 0 blocks.
    if nodes == 0 {
        let zero_prices = vec![vec![0_i64; periods]; resources];
        let lag = cpit_lp::lagrangian_value(problem, &int_factors, &zero_prices)?;
        return Ok(BzCpitSolution {
            shares: Shares::new(0, periods, Vec::new())?,
            primal_objective: Qty::new(0.0),
            safe_dual_upper_lo: Qty::new(0.0),
            safe_dual_upper_hi: Qty::new(0.0),
            relative_gap: Qty::new(0.0),
            converged: true,
            final_partition_cells: 0,
            history: Vec::new(),
            exact_lagrangian: Lagrangian {
                bound: lag.bound,
                prices: zero_prices,
                history: vec![lag.bound],
            },
        });
    }

    // Initialize partition P_0 = {V}, immediately refined once by the zero-price pitflow closure S*(0)
    // so the very first RMP contains the exact unconstrained pit optimum!
    let mut cell_of = vec![0usize; nodes];
    let zero_pi = vec![vec![0.0_f64; periods]; resources];
    let init_price = price_via_pitflow(
        n,
        periods,
        1,
        resources,
        &dag,
        &profit_table,
        &use_table,
        &cap_table,
        &zero_pi,
    )?;
    let init_keys: Vec<(bool, u32)> = init_price.in_closure.iter().map(|&b| (b, 0)).collect();
    let (mut num_cells, _) = refine_partition(&mut cell_of, &init_keys);

    let empty_feasible = cap_mid.iter().flatten().all(|&c| c >= 0.0);
    let mut best_ub_lo = init_price.dual_ub_lo;
    let mut best_ub_hi = init_price.dual_ub_hi;
    let mut best_pi = zero_pi;
    let mut has_feasible_primal = empty_feasible;
    let mut best_primal_lb = if empty_feasible {
        0.0_f64
    } else {
        f64::NEG_INFINITY
    };
    let mut best_w = vec![0.0_f64; nodes];
    let mut history = Vec::new();
    let mut converged = false;
    let tol = config.tolerance.value();

    // Precompute per-node "by" objective profit `c_by[node] = (w_b / scale) * (f_t - f_{t+1})`.
    let mut c_by = vec![0.0_f64; nodes];
    for (b, &w) in blocks.weights().iter().enumerate() {
        let profit = w as f64 / scale;
        for t in 0..periods {
            let next = f_vec.get(t + 1).map_or(0.0, |f| profit * f);
            c_by[t * n + b] = profit * f_vec[t] - next;
        }
    }

    for iter in 0..config.max_iterations {
        // 1. Build aggregated RMP over current partition `cell_of`.
        let mut prec_edges: BTreeSet<(usize, usize)> = BTreeSet::new();
        for t in 0..periods {
            for (b, reqs) in requires.iter().enumerate() {
                let u = t * n + b;
                let cu = cell_of[u];
                for &q in reqs {
                    let v = t * n + q as usize;
                    let cv = cell_of[v];
                    if cu != cv {
                        prec_edges.insert((cu, cv));
                    }
                }
                if t + 1 < periods {
                    let v = (t + 1) * n + b;
                    let cv = cell_of[v];
                    if cu != cv {
                        prec_edges.insert((cu, cv));
                    }
                }
            }
        }
        let n_prec = prec_edges.len();
        let n_res_rows = resources * periods;
        let total_rows = n_prec + n_res_rows;

        let mut coo = Coo::new(total_rows, num_cells)
            .map_err(|e| refuse(format!("bz cpit rmp matrix: {e}")))?;
        let mut row_lo = Vec::with_capacity(total_rows);
        let mut row_hi = Vec::with_capacity(total_rows);

        for (row_idx, &(cu, cv)) in prec_edges.iter().enumerate() {
            coo.push(row_idx, cu, 1.0)
                .map_err(|e| refuse(format!("bz cpit rmp prec: {e}")))?;
            coo.push(row_idx, cv, -1.0)
                .map_err(|e| refuse(format!("bz cpit rmp prec: {e}")))?;
            row_lo.push(Qty::new(f64::NEG_INFINITY));
            row_hi.push(Qty::new(0.0));
        }

        // Resource rows: for each `(r, t)`, accumulate coefficient per cell `c`.
        for r in 0..resources {
            for t in 0..periods {
                let row_idx = n_prec + r * periods + t;
                let mut cell_coeff: BTreeMap<usize, f64> = BTreeMap::new();
                for b in 0..n {
                    let u = use_mid[r][b];
                    if u == 0.0 {
                        continue;
                    }
                    let c_curr = cell_of[t * n + b];
                    *cell_coeff.entry(c_curr).or_insert(0.0) += u;
                    if t > 0 {
                        let c_prev = cell_of[(t - 1) * n + b];
                        *cell_coeff.entry(c_prev).or_insert(0.0) -= u;
                    }
                }
                for (c, val) in cell_coeff {
                    if val != 0.0 {
                        coo.push(row_idx, c, val)
                            .map_err(|e| refuse(format!("bz cpit rmp res: {e}")))?;
                    }
                }
                row_lo.push(Qty::new(f64::NEG_INFINITY));
                row_hi.push(Qty::new(cap_mid[r][t]));
            }
        }

        let mut agg_cost = vec![0.0_f64; num_cells];
        for (node, &c) in cell_of.iter().enumerate() {
            agg_cost[c] -= c_by[node];
        }

        let rmp = RmpProblem {
            cost: agg_cost.into_iter().map(Qty::new).collect(),
            matrix: coo.assemble(),
            row_lo,
            row_hi,
            col_lo: vec![Qty::new(0.0); num_cells],
            col_hi: vec![Qty::new(1.0); num_cells],
            resource_row_start: n_prec,
            resource_row_count: n_res_rows,
        };

        // 2. Solve RMP via injected oracle.
        let rmp_sol = oracle.solve_rmp(&rmp)?;
        validate_rmp_solution(&rmp, &rmp_sol)?;

        // Lift `λ` into full `w[t * n + b] ∈ [0, 1]` and compute exact primal objective.
        let mut w_cand = vec![0.0_f64; nodes];
        for (node, &c) in cell_of.iter().enumerate() {
            w_cand[node] = rmp_sol.primal_x[c].value().clamp(0.0, 1.0);
        }
        let mut primal_lb = 0.0_f64;
        for (node, &wv) in w_cand.iter().enumerate() {
            primal_lb += c_by[node] * wv;
        }
        // Check lifted feasibility tolerance (bounds + precedence + resources) before promoting primal LB.
        let mut max_viol = 0.0_f64;
        for v in &rmp_sol.primal_x {
            let xv = v.value();
            if xv < 0.0 && -xv > max_viol {
                max_viol = -xv;
            }
            if xv > 1.0 && (xv - 1.0) > max_viol {
                max_viol = xv - 1.0;
            }
        }
        for &(cu, cv) in &prec_edges {
            let d = rmp_sol.primal_x[cu].value() - rmp_sol.primal_x[cv].value();
            if d > max_viol {
                max_viol = d;
            }
        }
        for r in 0..resources {
            for t in 0..periods {
                let mut used = 0.0_f64;
                for b in 0..n {
                    let u = use_mid[r][b];
                    if u != 0.0 {
                        let dw =
                            w_cand[t * n + b] - if t > 0 { w_cand[(t - 1) * n + b] } else { 0.0 };
                        used += u * dw;
                    }
                }
                let viol = (used - cap_mid[r][t]) / (1.0 + cap_mid[r][t].abs());
                if viol > max_viol {
                    max_viol = viol;
                }
            }
        }
        if max_viol <= 1e-4 && (!has_feasible_primal || primal_lb >= best_primal_lb) {
            has_feasible_primal = true;
            best_primal_lb = primal_lb;
            best_w.clone_from(&w_cand);
        }

        // 3. Extract non-negative resource shadow prices `π[r][t] = (-y_row).max(0.0)` and price
        //    globally using certified Hochbaum `pitflow`.
        let mut pi = vec![vec![0.0_f64; periods]; resources];
        for r in 0..resources {
            for t in 0..periods {
                let y_val = rmp_sol.dual_y[n_prec + r * periods + t].value();
                pi[r][t] = (-y_val).max(0.0);
            }
        }
        let priced = price_via_pitflow(
            n,
            periods,
            1,
            resources,
            &dag,
            &profit_table,
            &use_table,
            &cap_table,
            &pi,
        )?;
        if priced.dual_ub_hi < best_ub_hi {
            best_ub_hi = priced.dual_ub_hi;
            best_ub_lo = priced.dual_ub_lo;
            best_pi = pi;
        }

        let effective_lb = if has_feasible_primal {
            best_primal_lb
        } else {
            0.0
        };
        let denom = 1.0 + effective_lb.abs().max(best_ub_hi.abs());
        let rel_gap = if has_feasible_primal {
            (best_ub_hi - best_primal_lb).max(0.0) / denom
        } else {
            1.0
        };
        let pricing_rc = if has_feasible_primal {
            (priced.dual_ub_hi - best_primal_lb).max(0.0)
        } else {
            priced.dual_ub_hi.max(0.0)
        };
        let rmp_dual_ub = rmp_sol
            .safe_dual_bound
            .filter(|b| b.value().is_finite())
            .map(|b| Qty::new(-b.value()));

        // 4. Refine partition by certified `pitflow` closure S*(π).
        let split_keys: Vec<(bool, u32)> = priced.in_closure.iter().map(|&b| (b, 0)).collect();
        let (next_cells, cells_split) = refine_partition(&mut cell_of, &split_keys);

        history.push(BzIterationRecord {
            iteration: iter,
            partition_cells: num_cells,
            rmp_cols: rmp.cols(),
            rmp_rows: rmp.rows(),
            primal_lb: Qty::new(effective_lb),
            iter_dual_ub_lo: Qty::new(priced.dual_ub_lo),
            iter_dual_ub_hi: Qty::new(priced.dual_ub_hi),
            rmp_dual_ub,
            pricing_reduced_cost: Qty::new(pricing_rc),
            best_dual_ub_hi: Qty::new(best_ub_hi),
            relative_gap: Qty::new(rel_gap),
            cells_split,
        });

        num_cells = next_cells;
        if has_feasible_primal && rel_gap <= tol {
            converged = true;
            break;
        }
        if cells_split == 0 {
            break;
        }
    }

    if !has_feasible_primal {
        return Err(refuse(
            "bz cpit: RMP oracle did not return a primal-feasible lifted solution",
        ));
    }

    // Replay best BZ dual prices in exact `i128` arithmetic over the full model (`INV-005`/`PO-PUSH-4`).
    let int_prices = to_integer_lagrangian_prices(&best_pi);
    let exact_val = cpit_lp::lagrangian_value(problem, &int_factors, &int_prices)?;
    let exact_lagrangian = Lagrangian {
        bound: exact_val.bound,
        prices: int_prices,
        history: vec![exact_val.bound],
    };

    let final_gap =
        (best_ub_hi - best_primal_lb).max(0.0) / (1.0 + best_primal_lb.abs().max(best_ub_hi.abs()));

    Ok(BzCpitSolution {
        shares: Shares::new(n, periods, best_w)?,
        primal_objective: Qty::new(best_primal_lb),
        safe_dual_upper_lo: Qty::new(best_ub_lo),
        safe_dual_upper_hi: Qty::new(best_ub_hi),
        relative_gap: Qty::new(final_gap),
        converged,
        final_partition_cells: num_cells,
        history,
        exact_lagrangian,
    })
}

/// Solves a multi-destination [`PcpspModel`] LP relaxation via Bienstock–Zuckerberg partition
/// refinement over certified Hochbaum `pitflow`, returning a lifted [`pcpsp::lp::Solution`],
/// outward-interval safe dual upper bounds, and an independently replayed exact `i128` full-model
/// [`Lagrangian`] certificate.
///
/// # Errors
/// `FMINE-REF-207` on invalid config/decimals, oracle failure, or certificate failure.
pub fn solve_pcpsp_bz(
    model: &PcpspModel,
    decimals: u32,
    oracle: &dyn RmpLpOracle,
    config: &BzConfig,
) -> Result<BzPcpspSolution, Refusal> {
    config.validate()?;
    let scope = pcpsp::lp::scope(model)?;
    let blocks = &scope.blocks;
    let n = blocks.len();
    let periods = model.periods();
    let dn = model.destinations();
    let resources = model.resources();
    let (f_vec, scale) = float_factors(model.discount_rate, RATE_SCALE, decimals, periods)?;
    let int_factors = discount_factors(model.discount_rate, RATE_SCALE, periods)?;
    let all_blocks: Vec<usize> = (0..model.blocks()).collect();

    let nodes = n
        .checked_mul(periods)
        .ok_or_else(|| refuse("bz pcpsp: blocks * periods overflow"))?;
    if nodes == 0 {
        let zero_prices = vec![vec![0_i64; periods]; resources];
        let lag = pcpsp::lp::lagrangian_value(model, &all_blocks, &int_factors, &zero_prices)?;
        let lp_solution = pcpsp::lp::Solution::new(model, &[], &[])?;
        return Ok(BzPcpspSolution {
            scoped_blocks: Vec::new(),
            lp_solution,
            primal_objective: Qty::new(0.0),
            safe_dual_upper_lo: Qty::new(0.0),
            safe_dual_upper_hi: Qty::new(0.0),
            relative_gap: Qty::new(0.0),
            converged: true,
            final_partition_cells: 0,
            history: Vec::new(),
            exact_lagrangian: Lagrangian {
                bound: lag.bound,
                prices: zero_prices,
                history: vec![lag.bound],
            },
        });
    }

    let mut block_to_col = vec![None; model.blocks()];
    for (i, &b) in blocks.iter().enumerate() {
        block_to_col[b] = Some(i);
    }
    let mut requires = Vec::with_capacity(n);
    for &b in blocks {
        let mut reqs = Vec::new();
        for &q in model.requires(b).unwrap_or(&[]) {
            let qi = block_to_col
                .get(q as usize)
                .copied()
                .flatten()
                .ok_or_else(|| {
                    refuse(format!(
                        "bz pcpsp: block {b} requires out-of-scope block {q}"
                    ))
                })?;
            reqs.push(id(qi)?);
        }
        requires.push(reqs);
    }
    let dag = build_time_expanded_dag(n, periods, &requires)?;

    // Build outward-bounded profit, use, and cap tables over scoped blocks.
    let mut profit_table = vec![vec![vec![(0.0, 0.0); periods]; dn]; n];
    let mut profit_mid = vec![vec![vec![0.0_f64; periods]; dn]; n];
    for (i, &b) in blocks.iter().enumerate() {
        for d in 0..dn {
            let v = model.value(b, d).unwrap_or(0) as f64;
            let p_lo = div_lo(v, scale);
            let p_hi = div_hi(v, scale);
            let p_mid = v / scale;
            for t in 0..periods {
                let f = f_vec[t];
                profit_table[i][d][t] = (mul_lo(p_lo, f), mul_hi(p_hi, f));
                profit_mid[i][d][t] = p_mid * f;
            }
        }
    }
    let mut use_table = vec![vec![vec![(0.0_f64, 0.0_f64); dn]; n]; resources];
    let mut use_mid = vec![vec![vec![0.0_f64; dn]; n]; resources];
    let mut cap_table = vec![vec![(0.0_f64, 0.0_f64); periods]; resources];
    let mut cap_mid = vec![vec![0.0_f64; periods]; resources];
    for r in 0..resources {
        for (i, &b) in blocks.iter().enumerate() {
            for d in 0..dn {
                if let Some(u) = model.uses(r, b, d) {
                    let uf = u as f64;
                    use_table[r][i][d] = (div_lo(uf, scale), div_hi(uf, scale));
                    use_mid[r][i][d] = uf / scale;
                }
            }
        }
        let caps = model.limits(r).unwrap_or(&[]);
        for (t, &c) in caps.iter().enumerate() {
            let cf = c as f64;
            cap_table[r][t] = (div_lo(cf, scale), div_hi(cf, scale));
            cap_mid[r][t] = cf / scale;
        }
    }

    // Initial partition refined by zero-price pitflow closure & best destination.
    let mut cell_of = vec![0usize; nodes];
    let zero_pi = vec![vec![0.0_f64; periods]; resources];
    let init_price = price_via_pitflow(
        n,
        periods,
        dn,
        resources,
        &dag,
        &profit_table,
        &use_table,
        &cap_table,
        &zero_pi,
    )?;
    let init_keys: Vec<(bool, u32)> = init_price
        .in_closure
        .iter()
        .zip(&init_price.best_dest)
        .map(|(&on, &d)| (on, d))
        .collect();
    let (mut num_cells, _) = refine_partition(&mut cell_of, &init_keys);

    let empty_feasible = cap_mid.iter().flatten().all(|&c| c >= 0.0);
    let mut best_ub_lo = init_price.dual_ub_lo;
    let mut best_ub_hi = init_price.dual_ub_hi;
    let mut best_pi = zero_pi;
    let mut has_feasible_primal = empty_feasible;
    let mut best_primal_lb = if empty_feasible {
        0.0_f64
    } else {
        f64::NEG_INFINITY
    };
    let mut best_full_x = vec![0.0_f64; nodes * (1 + dn)];
    let mut history = Vec::new();
    let mut converged = false;
    let tol = config.tolerance.value();

    for iter in 0..config.max_iterations {
        // 1. Build aggregated PCPSP RMP over current partition:
        //    - columns `0..num_cells`: aggregate cumulative mining shares `λ_c ∈ [0, 1]`.
        //    - columns `num_cells + g*dn + d`: destination share `y_{g, d} ∈ [0, 1]` for each
        //      active per-period transition group `g = (t, p_prev, p_curr)` with `p_prev != Some(p_curr)`.
        let mut prec_edges: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut group_map: BTreeMap<(usize, Option<usize>, usize), usize> = BTreeMap::new();
        let mut groups: Vec<(Option<usize>, usize)> = Vec::new();
        // Map each `(i, t)` with `p_prev != Some(p_curr)` to its transition group index `g`.
        let mut node_group: Vec<Option<usize>> = vec![None; nodes];

        for t in 0..periods {
            for (i, reqs) in requires.iter().enumerate() {
                let u = t * n + i;
                let cu = cell_of[u];
                for &q in reqs {
                    let v = t * n + q as usize;
                    let cv = cell_of[v];
                    if cu != cv {
                        prec_edges.insert((cu, cv));
                    }
                }
                if t + 1 < periods {
                    let v = (t + 1) * n + i;
                    let cv = cell_of[v];
                    if cu != cv {
                        prec_edges.insert((cu, cv));
                    }
                }
                let p_prev = if t == 0 {
                    None
                } else {
                    Some(cell_of[(t - 1) * n + i])
                };
                if p_prev != Some(cu) {
                    let g_idx = *group_map.entry((t, p_prev, cu)).or_insert_with(|| {
                        let id_g = groups.len();
                        groups.push((p_prev, cu));
                        id_g
                    });
                    node_group[u] = Some(g_idx);
                }
            }
        }

        let n_groups = groups.len();
        let n_cols = num_cells + n_groups * dn;
        let n_prec = prec_edges.len();
        let n_link = n_groups;
        let n_res_rows = resources * periods;
        let total_rows = n_prec + n_link + n_res_rows;

        let mut coo = Coo::new(total_rows, n_cols)
            .map_err(|e| refuse(format!("bz pcpsp rmp matrix: {e}")))?;
        let mut row_lo = Vec::with_capacity(total_rows);
        let mut row_hi = Vec::with_capacity(total_rows);

        // Precedence rows: `λ_cu - λ_cv <= 0`.
        for (row_idx, &(cu, cv)) in prec_edges.iter().enumerate() {
            coo.push(row_idx, cu, 1.0)
                .map_err(|e| refuse(format!("bz pcpsp prec: {e}")))?;
            coo.push(row_idx, cv, -1.0)
                .map_err(|e| refuse(format!("bz pcpsp prec: {e}")))?;
            row_lo.push(Qty::new(f64::NEG_INFINITY));
            row_hi.push(Qty::new(0.0));
        }

        // Destination linking equality rows: `Σ_d y_{g, d} - λ_curr + λ_prev = 0`.
        for (g, &(p_prev, p_curr)) in groups.iter().enumerate() {
            let row_idx = n_prec + g;
            for d in 0..dn {
                coo.push(row_idx, num_cells + g * dn + d, 1.0)
                    .map_err(|e| refuse(format!("bz pcpsp link y: {e}")))?;
            }
            coo.push(row_idx, p_curr, -1.0)
                .map_err(|e| refuse(format!("bz pcpsp link curr: {e}")))?;
            if let Some(pp) = p_prev {
                coo.push(row_idx, pp, 1.0)
                    .map_err(|e| refuse(format!("bz pcpsp link prev: {e}")))?;
            }
            row_lo.push(Qty::new(0.0));
            row_hi.push(Qty::new(0.0));
        }

        // Resource rows: `Σ_{i, d} use[r][i][d] * y_{g(i,t), d} <= cap[r][t]`.
        let res_start = n_prec + n_link;
        for r in 0..resources {
            for t in 0..periods {
                let row_idx = res_start + r * periods + t;
                let mut col_coeff: BTreeMap<usize, f64> = BTreeMap::new();
                for (i, uses_i) in use_mid[r].iter().enumerate().take(n) {
                    let Some(g) = node_group[t * n + i] else {
                        continue;
                    };
                    for (d, &u) in uses_i.iter().enumerate().take(dn) {
                        if u != 0.0 {
                            *col_coeff.entry(num_cells + g * dn + d).or_insert(0.0) += u;
                        }
                    }
                }
                for (col, val) in col_coeff {
                    if val != 0.0 {
                        coo.push(row_idx, col, val)
                            .map_err(|e| refuse(format!("bz pcpsp res: {e}")))?;
                    }
                }
                row_lo.push(Qty::new(f64::NEG_INFINITY));
                row_hi.push(Qty::new(cap_mid[r][t]));
            }
        }

        // Aggregated cost on `y_{g, d}` variables.
        let mut agg_cost = vec![0.0_f64; n_cols];
        for t in 0..periods {
            for i in 0..n {
                let Some(g) = node_group[t * n + i] else {
                    continue;
                };
                for d in 0..dn {
                    agg_cost[num_cells + g * dn + d] -= profit_mid[i][d][t];
                }
            }
        }

        let rmp = RmpProblem {
            cost: agg_cost.into_iter().map(Qty::new).collect(),
            matrix: coo.assemble(),
            row_lo,
            row_hi,
            col_lo: vec![Qty::new(0.0); n_cols],
            col_hi: vec![Qty::new(1.0); n_cols],
            resource_row_start: res_start,
            resource_row_count: n_res_rows,
        };

        // 2. Solve RMP via injected oracle.
        let rmp_sol = oracle.solve_rmp(&rmp)?;
        validate_rmp_solution(&rmp, &rmp_sol)?;

        // Lift `(λ, y)` into full scoped PCPSP LP vector (`w[t*n+i]`, `y[nodes + (t*n+i)*dn + d]`).
        let mut full_x = vec![0.0_f64; nodes * (1 + dn)];
        let mut primal_lb = 0.0_f64;
        for t in 0..periods {
            for (i, profit_i) in profit_mid.iter().enumerate().take(n) {
                let u = t * n + i;
                full_x[u] = rmp_sol.primal_x[cell_of[u]].value().clamp(0.0, 1.0);
                if let Some(g) = node_group[u] {
                    for (d, profit_id) in profit_i.iter().enumerate().take(dn) {
                        let yv = rmp_sol.primal_x[num_cells + g * dn + d]
                            .value()
                            .clamp(0.0, 1.0);
                        full_x[nodes + u * dn + d] = yv;
                        primal_lb += profit_id[t] * yv;
                    }
                }
            }
        }

        // Verify lifted feasibility (bounds + precedence + link + resources) before promoting primal LB.
        let mut max_viol = 0.0_f64;
        for v in &rmp_sol.primal_x {
            let xv = v.value();
            if xv < 0.0 && -xv > max_viol {
                max_viol = -xv;
            }
            if xv > 1.0 && (xv - 1.0) > max_viol {
                max_viol = xv - 1.0;
            }
        }
        for &(cu, cv) in &prec_edges {
            let d = rmp_sol.primal_x[cu].value() - rmp_sol.primal_x[cv].value();
            if d > max_viol {
                max_viol = d;
            }
        }
        for (g, &(p_prev, p_curr)) in groups.iter().enumerate() {
            let sum_y: f64 = (0..dn)
                .map(|d| rmp_sol.primal_x[num_cells + g * dn + d].value())
                .sum();
            let dw = rmp_sol.primal_x[p_curr].value()
                - p_prev.map_or(0.0, |pp| rmp_sol.primal_x[pp].value());
            let v = (sum_y - dw).abs();
            if v > max_viol {
                max_viol = v;
            }
        }
        for (r, (use_r, cap_r)) in use_mid.iter().zip(&cap_mid).enumerate().take(resources) {
            let _ = r;
            for (t, &cap_rt) in cap_r.iter().enumerate().take(periods) {
                let mut used = 0.0_f64;
                for (i, use_ri) in use_r.iter().enumerate().take(n) {
                    let u = t * n + i;
                    for (d, &u_val) in use_ri.iter().enumerate().take(dn) {
                        used += u_val * full_x[nodes + u * dn + d];
                    }
                }
                let viol = (used - cap_rt) / (1.0 + cap_rt.abs());
                if viol > max_viol {
                    max_viol = viol;
                }
            }
        }
        if max_viol <= 1e-4 && (!has_feasible_primal || primal_lb >= best_primal_lb) {
            has_feasible_primal = true;
            best_primal_lb = primal_lb;
            best_full_x.clone_from(&full_x);
        }

        // 3. Extract non-negative resource shadow prices `π[r][t]` and price via certified `pitflow`.
        let mut pi = vec![vec![0.0_f64; periods]; resources];
        for r in 0..resources {
            for t in 0..periods {
                let y_val = rmp_sol.dual_y[res_start + r * periods + t].value();
                pi[r][t] = (-y_val).max(0.0);
            }
        }
        let priced = price_via_pitflow(
            n,
            periods,
            dn,
            resources,
            &dag,
            &profit_table,
            &use_table,
            &cap_table,
            &pi,
        )?;
        if priced.dual_ub_hi < best_ub_hi {
            best_ub_hi = priced.dual_ub_hi;
            best_ub_lo = priced.dual_ub_lo;
            best_pi = pi;
        }

        let effective_lb = if has_feasible_primal {
            best_primal_lb
        } else {
            0.0
        };
        let denom = 1.0 + effective_lb.abs().max(best_ub_hi.abs());
        let rel_gap = if has_feasible_primal {
            (best_ub_hi - best_primal_lb).max(0.0) / denom
        } else {
            1.0
        };
        let pricing_rc = if has_feasible_primal {
            (priced.dual_ub_hi - best_primal_lb).max(0.0)
        } else {
            priced.dual_ub_hi.max(0.0)
        };
        let rmp_dual_ub = rmp_sol
            .safe_dual_bound
            .filter(|b| b.value().is_finite())
            .map(|b| Qty::new(-b.value()));

        // 4. Refine partition by `(in_closure, best_dest)`.
        let split_keys: Vec<(bool, u32)> = priced
            .in_closure
            .iter()
            .zip(&priced.best_dest)
            .map(|(&on, &d)| (on, d))
            .collect();
        let (next_cells, cells_split) = refine_partition(&mut cell_of, &split_keys);

        history.push(BzIterationRecord {
            iteration: iter,
            partition_cells: num_cells,
            rmp_cols: rmp.cols(),
            rmp_rows: rmp.rows(),
            primal_lb: Qty::new(effective_lb),
            iter_dual_ub_lo: Qty::new(priced.dual_ub_lo),
            iter_dual_ub_hi: Qty::new(priced.dual_ub_hi),
            rmp_dual_ub,
            pricing_reduced_cost: Qty::new(pricing_rc),
            best_dual_ub_hi: Qty::new(best_ub_hi),
            relative_gap: Qty::new(rel_gap),
            cells_split,
        });

        num_cells = next_cells;
        if has_feasible_primal && rel_gap <= tol {
            converged = true;
            break;
        }
        if cells_split == 0 {
            break;
        }
    }

    if !has_feasible_primal {
        return Err(refuse(
            "bz pcpsp: RMP oracle did not return a primal-feasible lifted solution",
        ));
    }

    // Replay best BZ dual prices in exact `i128` arithmetic over ALL blocks of the model!
    let int_prices = to_integer_lagrangian_prices(&best_pi);
    let exact_val = pcpsp::lp::lagrangian_value(model, &all_blocks, &int_factors, &int_prices)?;
    let exact_lagrangian = Lagrangian {
        bound: exact_val.bound,
        prices: int_prices,
        history: vec![exact_val.bound],
    };

    let lp_solution = pcpsp::lp::Solution::new(model, blocks, &best_full_x)?;
    let final_gap =
        (best_ub_hi - best_primal_lb).max(0.0) / (1.0 + best_primal_lb.abs().max(best_ub_hi.abs()));

    Ok(BzPcpspSolution {
        scoped_blocks: scope.blocks,
        lp_solution,
        primal_objective: Qty::new(best_primal_lb),
        safe_dual_upper_lo: Qty::new(best_ub_lo),
        safe_dual_upper_hi: Qty::new(best_ub_hi),
        relative_gap: Qty::new(final_gap),
        converged,
        final_partition_cells: num_cells,
        history,
        exact_lagrangian,
    })
}
