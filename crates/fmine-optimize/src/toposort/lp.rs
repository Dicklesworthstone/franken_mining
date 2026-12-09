//! Determinism: BitwisePortable (IEEE `f64` `+ − × ÷`, `round` and comparisons; the discount power is taken by
//! repeated squaring, the product order `powi` uses, without a libm call). The schedules are checked in `i128`.
//!
//! Schedules from an LP relaxation (plan §15.4 row `fmine-optimize::toposort`, feasible incumbents from LP solutions;
//! `bd-ubzs`). This crate formulates the relaxation and reads its solution but does not solve it, since it does not
//! depend on `fmine-lp`: [`Relaxation`]'s parts are what `fmine_lp::pdlp::LpProblem::new` takes. PCPSP's version is
//! [`super::pcpsp::lp`].
//!
//! 1. [`relaxation`]: the LP in "by" variables `w[b][t]`, the share of block `b` mined by period `t`, at column
//!    `t·n + b`, each in `[0, 1]`. Its rows are `w[b][t] ≤ w[q][t]` for each block `b` and block `q` it requires,
//!    `w[b][t − 1] ≤ w[b][t]`, and, for each resource and period, `Σ_b use[b] · (w[b][t] − w[b][t − 1]) ≤ limit[t]`.
//!    It maximises `Σ_{b,t} (value[b] · f_t − value[b] · f_{t+1}) · w[b][t]`, with `f_t = 1 / (1 + rate)^t` counted
//!    from period 0 and `f_T = 0`; the cost is the negative, a minimisation. Values, uses and limits are back in
//!    units: the problem's integers divided by `10^decimals`, the places they were scaled at.
//! 2. [`Shares`] holds a solution's `w`. It refuses a share that is not a number in `[0, 1]` rather than clamp it.
//! 3. [`starts`]: TopoSort's six schedules. A block is ranked by its LP expected period, `Σ_t (1 − w[b][t])` at 10⁹
//!    to the period, and left out when the LP has mined less than a threshold of it by the last period: 10⁻⁶, 0.5 or
//!    0.9 ([`THRESHOLDS`]). Each threshold gives [`super::greedy`]'s schedule, and [`super::greedy_from`]'s with each
//!    block released at its LP median period (`bd-wife`): the first period by which the LP has mined half of it, or
//!    the last. The LP mines a required block at least as fast as the block itself, so no block's median comes before
//!    that of a block it requires.
//! 4. [`incumbent`] runs [`super::search::improve`] on each start and takes the first with the highest discounted
//!    value.
//! 5. [`lagrangian_bound`] (`bd-oq7d`, plan §15.4 row `fmine-optimize::lag`) bounds the same problem from above,
//!    exactly and without an LP solver. The limits are moved into the objective at prices `μ[r][t] ≥ 0` a unit.
//!    What is left is a maximum closure on the time-expanded graph: node `t·n + b` stands for `w[b][t]`, and it
//!    requires `t·n + q` for each block `q` that `b` requires, and `(t + 1)·n + b`. The node weighs
//!    `value[b] · (F_t − F_{t+1}) − Σ_r use[r][b] · (μ[r][t] − μ[r][t+1])`, with `F` the search's integer discount
//!    factors (`super::search::discount_factors`) and `F_T = μ[r][T] = 0`. Then `pitflow` closure plus
//!    `Σ μ[r][t] · limit[r][t]` is at least every schedule's discounted value at `F`, in `i128`, for any prices.
//!    This is weak duality, in the objective [`super::search::improve`] maximises.
//!    - Weights past `pitflow`'s 2⁶² guard are divided by the least power of two that brings them under it, rounded
//!      up, so the bound stays valid. It loosens by at most one unit of that power per node.
//!    - The prices follow Polyak subgradient steps toward a level (`bd-6rf8`; `bd-oq7d` aimed at the target and
//!      halved its steps). The level is a margin below the least bound found, and never below the target, such as
//!      the incumbent's value. The margin starts at the first bound's distance to the target and halves after
//!      [`STALL`] steps without a better bound. Every iterate's bound is valid; the least is kept.
//!    - Each resource's slack is measured in units of its largest limit, so a resource counted in larger units does
//!      not take the whole step. The step's direction adds [`DEFLECT`] times the last direction's part against it,
//!      as Camerini, Fratta and Maffioli's deflected subgradient does, so that consecutive steps zigzag less.
//!    - At its minimum over the prices the bound equals the LP relaxation's optimum, since the closure polytope is
//!      integral. No step rule here is proved to reach it.
//!    - PCPSP's bound (`bd-6rf8`, [`super::pcpsp::lp::lagrangian_bound`]) is the same closure. Each block in each
//!      period is valued at its destination worth most at the prices, and the node weighs that value less the next
//!      period's.

use fmine_evidence::Refusal;
use fmine_numerics::sparse::{Coo, Csr};
use fmine_units::Qty;

/// Unit marker for LP relaxation objective cost coefficients (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LpCost;

/// Unit marker for LP relaxation row and column bounds (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LpBound;

/// Unit marker for dimensionless cumulative block mining share in `[0, 1]` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MiningShare;

/// Unit marker for expected number of scheduling periods before a block is mined (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpectedPeriods;

use super::search::{Improvement, improve};
use super::{MAX_PERIODS, ScheduleProblem, greedy, greedy_from, id, refuse};
use crate::pitflow::minelib::MAX_DECIMALS;
use crate::pitflow::{ABS_VALUE_SUM_LIMIT, ClosureProblem, solve};

/// The final shares below which [`starts`] leaves a block out, one pair of schedules each.
pub const THRESHOLDS: [f64; 3] = [1e-6, 0.5, 0.9];

/// The share by which a block's LP median period is counted.
const MEDIAN: f64 = 0.5;

/// Ranks are the LP expected period at this many to the period.
const RANK_SCALE: f64 = 1e9;

/// An LP as a minimisation: `cost · x` subject to `row_lo ≤ matrix · x ≤ row_hi` and `col_lo ≤ x ≤ col_hi`.
#[derive(Debug, Clone, PartialEq)]
pub struct Relaxation {
    /// One cost per column.
    pub cost: Vec<Qty<LpCost>>,
    /// The constraint matrix.
    pub matrix: Csr,
    /// Each row's lower bound; `-∞` when it has none.
    pub row_lo: Vec<Qty<LpBound>>,
    /// Each row's upper bound.
    pub row_hi: Vec<Qty<LpBound>>,
    /// Each column's lower bound.
    pub col_lo: Vec<Qty<LpBound>>,
    /// Each column's upper bound.
    pub col_hi: Vec<Qty<LpBound>>,
}

/// `base^exp` by repeated squaring, in the product order of `powi` (compiler-builtins' `__powidf2`), so the costs
/// are those `powi` would give.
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

/// `f_t = 1 / (1 + rate)^t` for each period, the rate being `rate / rate_scale`, and `10^decimals`.
pub(super) fn factors(
    rate: i64,
    rate_scale: i64,
    decimals: u32,
    periods: usize,
) -> Result<(Vec<f64>, f64), Refusal> {
    if rate < 0 || rate_scale <= 0 {
        return Err(refuse(format!(
            "toposort lp: discount rate {rate} / {rate_scale}; a rate of at least 0 over a scale above 0"
        )));
    }
    if decimals > MAX_DECIMALS {
        return Err(refuse(format!(
            "toposort lp: {decimals} decimal places; at most {MAX_DECIMALS}"
        )));
    }
    let rate = rate as f64 / rate_scale as f64;
    // Exact: 10⁹ is far below 2⁵³.
    let scale = (0..decimals).fold(1.0, |s, _| s * 10.0);
    Ok((
        (0..periods).map(|t| 1.0 / power(1.0 + rate, t)).collect(),
        scale,
    ))
}

/// `Σ a · b` over the pairs, or `None` on overflow.
pub(super) fn count(terms: &[(usize, usize)]) -> Option<usize> {
    terms
        .iter()
        .try_fold(0_usize, |sum, &(a, b)| sum.checked_add(a.checked_mul(b)?))
}

/// One staged entry, refused if it falls outside the matrix.
pub(super) fn put(coo: &mut Coo, row: usize, col: usize, val: f64) -> Result<(), Refusal> {
    coo.push(row, col, val)
        .map_err(|e| refuse(format!("toposort lp: {e}")))
}

/// The relaxation of `problem` (see the module notes). The discount rate per period is `rate / rate_scale`, as for
/// [`super::search::discount_factors`], and the problem's values are at `10^decimals` per unit, as
/// [`super::cpit::parse`] scales them. Uses and limits are divided by the same: that scales each resource row alike,
/// so the LP's solutions and value are the same whatever places they were read at.
///
/// # Errors
/// `FMINE-REF-207` (proposed) when `rate` is negative, `rate_scale` is not above 0 or `decimals` is above
/// [`MAX_DECIMALS`], or when the LP's size does not fit `usize`.
pub fn relaxation(
    problem: &ScheduleProblem,
    rate: i64,
    rate_scale: i64,
    decimals: u32,
) -> Result<Relaxation, Refusal> {
    let blocks = problem.blocks();
    let (n, periods) = (blocks.node_count(), problem.periods());
    let (factor, scale) = factors(rate, rate_scale, decimals, periods)?;
    let col = |b: usize, t: usize| t * n + b;
    let arcs: usize = (0..n)
        .map(|b| blocks.requires(b).map_or(0, <[u32]>::len))
        .sum();
    let too_big = || refuse(format!("toposort lp: {n} blocks over {periods} periods"));
    let columns = count(&[(n, periods)]).ok_or_else(too_big)?;
    let rows = count(&[
        (arcs, periods),
        (n, periods - 1),
        (problem.resources(), periods),
    ])
    .ok_or_else(too_big)?;
    let mut coo = Coo::new(rows, columns).map_err(|e| refuse(format!("toposort lp: {e}")))?;
    let (mut lo, mut hi) = (Vec::with_capacity(rows), Vec::with_capacity(rows));
    let mut r = 0;
    for t in 0..periods {
        for b in 0..n {
            for &q in blocks.requires(b).unwrap_or(&[]) {
                put(&mut coo, r, col(b, t), 1.0)?;
                put(&mut coo, r, col(q as usize, t), -1.0)?;
                lo.push(f64::NEG_INFINITY);
                hi.push(0.0);
                r += 1;
            }
        }
    }
    for t in 1..periods {
        for b in 0..n {
            put(&mut coo, r, col(b, t - 1), 1.0)?;
            put(&mut coo, r, col(b, t), -1.0)?;
            lo.push(f64::NEG_INFINITY);
            hi.push(0.0);
            r += 1;
        }
    }
    for res in 0..problem.resources() {
        let (uses, caps) = (
            problem.usage(res).unwrap_or(&[]),
            problem.limits(res).unwrap_or(&[]),
        );
        for (t, &cap) in caps.iter().enumerate() {
            for (b, &q) in uses.iter().enumerate().filter(|(_, q)| **q != 0) {
                let q = q as f64 / scale;
                put(&mut coo, r, col(b, t), q)?;
                if t > 0 {
                    put(&mut coo, r, col(b, t - 1), -q)?;
                }
            }
            lo.push(f64::NEG_INFINITY);
            hi.push(cap as f64 / scale);
            r += 1;
        }
    }
    let mut cost = vec![0.0; columns];
    for (b, &w) in blocks.weights().iter().enumerate() {
        let profit = w as f64 / scale;
        for t in 0..periods {
            let next = factor.get(t + 1).map_or(0.0, |f| profit * f);
            cost[col(b, t)] = -(profit * factor[t] - next);
        }
    }
    Ok(Relaxation {
        cost: cost.into_iter().map(Qty::new).collect(),
        matrix: coo.assemble(),
        row_lo: lo.into_iter().map(Qty::new).collect(),
        row_hi: hi.into_iter().map(Qty::new).collect(),
        col_lo: vec![Qty::new(0.0); columns],
        col_hi: vec![Qty::new(1.0); columns],
    })
}

/// An LP solution's by-period shares: how much of each block the LP has mined by each period.
#[derive(Debug, Clone, PartialEq)]
pub struct Shares {
    blocks: usize,
    periods: u32,
    by: Vec<f64>,
}

impl Shares {
    /// `by[t · blocks + b]` is the share of block `b` mined by period `t`, the layout of [`relaxation`]'s columns.
    ///
    /// # Errors
    /// `FMINE-REF-207` (proposed) when there are no periods or more than [`MAX_PERIODS`], when `by` does not have one
    /// share per block and period, or when a share is not a number in `[0, 1]`.
    pub fn new(blocks: usize, periods: usize, by: Vec<f64>) -> Result<Self, Refusal> {
        if periods == 0 || periods > MAX_PERIODS {
            return Err(refuse(format!(
                "toposort lp: {periods} periods; at least 1 and at most {MAX_PERIODS}"
            )));
        }
        if blocks.checked_mul(periods) != Some(by.len()) {
            return Err(refuse(format!(
                "toposort lp: {} shares for {blocks} blocks over {periods} periods",
                by.len()
            )));
        }
        if let Some(i) = by.iter().position(|s| !(0.0..=1.0).contains(s)) {
            return Err(refuse(format!(
                "toposort lp: block {}'s share by period {} is {}, not in [0, 1]",
                i % blocks,
                i / blocks,
                by[i]
            )));
        }
        let periods = u32::try_from(periods)
            .map_err(|_| refuse(format!("toposort lp: {periods} periods do not fit u32")))?;
        Ok(Self {
            blocks,
            periods,
            by,
        })
    }

    /// The blocks.
    #[must_use]
    pub fn blocks(&self) -> usize {
        self.blocks
    }

    /// The periods.
    #[must_use]
    pub fn periods(&self) -> usize {
        self.periods as usize
    }

    /// The share of block `b` mined by period `t`, if both exist.
    #[must_use]
    pub fn share(&self, b: usize, t: usize) -> Option<Qty<MiningShare>> {
        if b >= self.blocks {
            return None;
        }
        self.by
            .get(t.checked_mul(self.blocks)?.checked_add(b)?)
            .copied()
            .map(Qty::new)
    }

    fn at(&self, b: usize, t: u32) -> f64 {
        self.by[t as usize * self.blocks + b]
    }

    /// Block `b`'s LP expected number of periods before it is mined, `Σ_t (1 − w[b][t])`.
    #[must_use]
    pub fn expected(&self, b: usize) -> Option<Qty<ExpectedPeriods>> {
        (b < self.blocks).then(|| Qty::new((0..self.periods).map(|t| 1.0 - self.at(b, t)).sum()))
    }

    /// Each block's rank for [`super::greedy`], its expected period at 10⁹ to the period, or `None` when the LP has
    /// mined less than `threshold` of it by the last period. Crate-only: [`starts`] takes its thresholds from
    /// [`THRESHOLDS`], and a public `f64` threshold would need an L-6 exception.
    #[must_use]
    pub(crate) fn ranks(&self, threshold: f64) -> Vec<Option<i64>> {
        let last = self.periods - 1;
        (0..self.blocks)
            .map(|b| {
                (self.at(b, last) >= threshold).then(|| {
                    let expected: f64 = (0..self.periods).map(|t| 1.0 - self.at(b, t)).sum();
                    (expected * RANK_SCALE).round() as i64
                })
            })
            .collect()
    }

    /// Each block's LP median period: the first by which the LP has mined half of it, or the last.
    #[must_use]
    pub fn medians(&self) -> Vec<u32> {
        (0..self.blocks)
            .map(|b| {
                (0..self.periods)
                    .find(|&t| self.at(b, t) >= MEDIAN)
                    .unwrap_or(self.periods - 1)
            })
            .collect()
    }
}

/// One of [`starts`]'s schedules.
#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    /// The final share below which a block was left out, one of [`THRESHOLDS`].
    pub threshold: Qty<MiningShare>,
    /// Whether each block was released at its LP median period ([`super::greedy_from`]).
    pub released: bool,
    /// The schedule. It passes [`super::check`].
    pub schedule: Vec<Option<u32>>,
}

/// TopoSort's six schedules from an LP solution (see the module notes): for each of [`THRESHOLDS`], the earliest
/// placement and then the one released at the LP medians.
///
/// # Errors
/// `FMINE-REF-207` (proposed) when `shares` does not have `problem`'s blocks and periods, or as [`super::greedy`]
/// refuses.
pub fn starts(problem: &ScheduleProblem, shares: &Shares) -> Result<Vec<Start>, Refusal> {
    let n = problem.blocks().node_count();
    if shares.blocks() != n || shares.periods() != problem.periods() {
        return Err(refuse(format!(
            "toposort lp: shares for {} blocks over {} periods, for a problem of {n} over {}",
            shares.blocks(),
            shares.periods(),
            problem.periods()
        )));
    }
    let medians = shares.medians();
    let mut out = Vec::with_capacity(2 * THRESHOLDS.len());
    for threshold in THRESHOLDS {
        let rank = shares.ranks(threshold);
        for released in [false, true] {
            let schedule = if released {
                greedy_from(problem, &rank, &medians)?
            } else {
                greedy(problem, &rank)?
            };
            out.push(Start {
                threshold: Qty::new(threshold),
                released,
                schedule,
            });
        }
    }
    Ok(out)
}

/// The index of the first highest of `values`, if there is one.
pub(super) fn first_best(values: impl IntoIterator<Item = i128>) -> Option<usize> {
    let mut best: Option<(usize, i128)> = None;
    for (i, v) in values.into_iter().enumerate() {
        if best.is_none_or(|(_, b)| v > b) {
            best = Some((i, v));
        }
    }
    best.map(|(i, _)| i)
}

/// What [`incumbent`] returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incumbent {
    /// [`super::search::improve`]'s result from each start, in the starts' order.
    pub searched: Vec<Improvement>,
    /// The index in `searched` of the first with the highest discounted value.
    pub best: usize,
}

impl Incumbent {
    /// The best of the searched schedules.
    #[must_use]
    pub fn schedule(&self) -> &[Option<u32>] {
        self.searched
            .get(self.best)
            .map_or(&[], |i| i.schedule.as_slice())
    }
}

/// Each start searched by [`super::search::improve`], with `factors` and `max_rounds` as it takes them, and the best.
///
/// # Errors
/// `FMINE-REF-207` (proposed) when there are no starts, or as [`super::search::improve`] refuses.
pub fn incumbent(
    problem: &ScheduleProblem,
    starts: &[Start],
    factors: &[i64],
    max_rounds: usize,
) -> Result<Incumbent, Refusal> {
    let searched = starts
        .iter()
        .map(|s| improve(problem, &s.schedule, factors, max_rounds))
        .collect::<Result<Vec<_>, _>>()?;
    let best = first_best(searched.iter().map(|i| i.after))
        .ok_or_else(|| refuse("toposort lp: no starts to search".to_string()))?;
    Ok(Incumbent { searched, best })
}

/// [`lagrangian_bound`]'s steps without a better bound before it halves the margin its steps aim below the best.
pub const STALL: usize = 5;

/// Prices at or above this stop [`lagrangian_bound`]: its steps have run away.
const PRICE_LIMIT: f64 = 4_611_686_018_427_387_904.0;

/// How strongly [`lagrangian_bound`] deflects a step's direction from the last one when they turn against each other:
/// the last direction is added at `DEFLECT` times the share of it the new subgradient opposes.
pub const DEFLECT: f64 = 1.5;

/// What the closure at one set of prices gives ([`lagrangian_value`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LagrangianValue {
    /// At least every schedule's discounted value at the factors.
    pub bound: i128,
    /// The power of two the closure's weights were divided by, rounded up; 0 when they fit `pitflow`'s guard.
    pub shift: u32,
    /// The closure as a schedule: each block's first period in it, or `None`. It keeps every requirement, but not
    /// necessarily every limit.
    pub schedule: Vec<Option<u32>>,
    /// Each scheduled block's destination: the one worth most at the prices in its period, the lowest of equals.
    /// A [`ScheduleProblem`]'s blocks have one destination, 0.
    pub destination: Vec<Option<u32>>,
    /// `used[r][t]`: how much of resource `r` the schedule uses in period `t`, at those destinations.
    pub used: Vec<Vec<i128>>,
}

/// What [`lagrangian_bound`] returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lagrangian {
    /// The least bound found.
    pub bound: i128,
    /// The prices that gave it, one per resource and period.
    pub prices: Vec<Vec<i64>>,
    /// Each step's bound in order, the first at zero prices.
    pub history: Vec<i128>,
}

/// What the Lagrangian bound reads of a schedule problem, over its columns: a [`ScheduleProblem`]'s blocks, or the
/// blocks of a PCPSP model that [`super::pcpsp::lp`] passes. Column `i` at destination `d` is slot `slot[i] + d` of
/// `values` and of each row of `uses`.
pub(crate) struct Priced<'a> {
    pub(crate) periods: usize,
    pub(crate) destinations: usize,
    pub(crate) slot: Vec<usize>,
    pub(crate) values: &'a [i64],
    pub(crate) uses: Vec<&'a [i64]>,
    pub(crate) limits: Vec<&'a [i64]>,
    /// The columns each column requires.
    pub(crate) requires: Vec<Vec<u32>>,
}

impl<'a> Priced<'a> {
    fn of(problem: &'a ScheduleProblem) -> Self {
        let blocks = problem.blocks();
        let n = blocks.node_count();
        let rows = 0..problem.resources();
        Self {
            periods: problem.periods(),
            destinations: 1,
            slot: (0..n).collect(),
            values: blocks.weights(),
            uses: rows
                .clone()
                .map(|r| problem.usage(r).unwrap_or(&[]))
                .collect(),
            limits: rows.map(|r| problem.limits(r).unwrap_or(&[])).collect(),
            requires: (0..n)
                .map(|b| blocks.requires(b).unwrap_or(&[]).to_vec())
                .collect(),
        }
    }
}

/// The time-expanded graph's arcs (see the module notes) in `pitflow`'s CSR form.
struct Expanded {
    offsets: Vec<usize>,
    targets: Vec<u32>,
}

fn expanded(p: &Priced) -> Result<Expanded, Refusal> {
    let (n, periods) = (p.slot.len(), p.periods);
    let arc_count: usize = p.requires.iter().map(Vec::len).sum();
    let too_many = || {
        refuse(format!(
            "lagrangian: {n} blocks and {arc_count} arcs over {periods} periods are too many nodes or arcs"
        ))
    };
    let nodes = n.checked_mul(periods).ok_or_else(too_many)?;
    let arcs = arc_count
        .checked_mul(periods)
        .and_then(|a| a.checked_add(nodes))
        .ok_or_else(too_many)?;
    let mut offsets = Vec::with_capacity(nodes + 1);
    offsets.push(0);
    let mut targets = Vec::with_capacity(arcs);
    for t in 0..periods {
        for (i, required) in p.requires.iter().enumerate() {
            for &q in required {
                targets.push(id(t * n + q as usize)?);
            }
            if t + 1 < periods {
                targets.push(id((t + 1) * n + i)?);
            }
            offsets.push(targets.len());
        }
    }
    Ok(Expanded { offsets, targets })
}

fn overflow() -> Refusal {
    refuse("lagrangian: a closure weight or the bound overflows i128".to_string())
}

/// `⌈w / 2^k⌉`.
fn ceil_shift(w: i128, k: u32) -> Option<i128> {
    w.checked_neg().map(|m| -(m >> k))
}

/// The value in period `t` of the column at slot `s`, at its destination worth most at `prices`, and that
/// destination, the lowest of equals: `max_d value · f − Σ_r use · μ[r][t]`.
fn priced(
    p: &Priced,
    f: i64,
    prices: &[Vec<i64>],
    t: usize,
    s: usize,
) -> Result<(i128, usize), Refusal> {
    let mut best: Option<(i128, usize)> = None;
    for d in 0..p.destinations {
        let at = s + d;
        let v = i128::from(p.values.get(at).copied().unwrap_or(0));
        let mut w = v.checked_mul(i128::from(f)).ok_or_else(overflow)?;
        for (row, uses) in prices.iter().zip(&p.uses) {
            let mu = i128::from(row.get(t).copied().unwrap_or(0));
            let q = i128::from(uses.get(at).copied().unwrap_or(0));
            w = q
                .checked_mul(mu)
                .and_then(|x| w.checked_sub(x))
                .ok_or_else(overflow)?;
        }
        if best.is_none_or(|(b, _)| w > b) {
            best = Some((w, d));
        }
    }
    best.ok_or_else(|| refuse("lagrangian: a block has no destination".to_string()))
}

/// The bound at `prices`, on the graph `graph` of `p`. The caller has checked the factors and prices.
fn evaluate(
    p: &Priced,
    factors: &[i64],
    graph: &Expanded,
    prices: &[Vec<i64>],
) -> Result<LagrangianValue, Refusal> {
    let (n, periods) = (p.slot.len(), p.periods);
    // Node `t·n + i` weighs column `i`'s priced value in period `t` less its value in period `t + 1` (0 past the
    // last), so a closure that first takes the column in period `t` sums to its value there.
    let mut weights = vec![0_i128; graph.offsets.len().saturating_sub(1)];
    let mut later = vec![0_i128; n];
    for ((t, &f), row) in factors
        .iter()
        .enumerate()
        .zip(weights.chunks_mut(n.max(1)))
        .rev()
    {
        for ((w, next), &s) in row.iter_mut().zip(later.iter_mut()).zip(&p.slot) {
            let (now, _) = priced(p, f, prices, t, s)?;
            *w = now.checked_sub(*next).ok_or_else(overflow)?;
            *next = now;
        }
    }
    // The least power of two that brings the weights under pitflow's guard: no less than the top bit's excess.
    let top = weights
        .iter()
        .map(|w| 128 - w.unsigned_abs().leading_zeros())
        .max()
        .unwrap_or(0);
    let mut shift = top.saturating_sub(62);
    let small = loop {
        let scaled: Option<Vec<i128>> = weights.iter().map(|&w| ceil_shift(w, shift)).collect();
        let fits = scaled.filter(|s| {
            s.iter()
                .try_fold(0_i128, |a, x| a.checked_add(x.abs()))
                .is_some_and(|sum| sum < ABS_VALUE_SUM_LIMIT)
        });
        if let Some(s) = fits {
            break s;
        }
        shift += 1;
        if shift > 126 {
            return Err(overflow());
        }
    };
    let small = small
        .into_iter()
        .map(|w| i64::try_from(w).map_err(|_| overflow()))
        .collect::<Result<Vec<_>, _>>()?;
    let closure = solve(&ClosureProblem::new(
        small,
        graph.offsets.clone(),
        graph.targets.clone(),
    )?)?;
    let mut bound = i128::from(closure.value())
        .checked_mul(1_i128 << shift)
        .ok_or_else(overflow)?;
    for (row, limits) in prices.iter().zip(&p.limits) {
        for (&mu, &c) in row.iter().zip(*limits) {
            bound = i128::from(mu)
                .checked_mul(i128::from(c))
                .and_then(|x| bound.checked_add(x))
                .ok_or_else(overflow)?;
        }
    }
    let mut schedule = vec![None; n];
    for (node, _) in closure.in_pit().iter().enumerate().filter(|&(_, &on)| on) {
        let (t, b) = (node / n.max(1), node % n.max(1));
        if let Some(slot @ None) = schedule.get_mut(b) {
            *slot = Some(id(t)?);
        }
    }
    let mut destination = vec![None; n];
    let mut used = vec![vec![0_i128; periods]; p.uses.len()];
    for ((at, to), &s) in schedule.iter().zip(destination.iter_mut()).zip(&p.slot) {
        let Some(t) = at.map(|t| t as usize) else {
            continue;
        };
        let f = factors.get(t).copied().unwrap_or(0);
        let (_, d) = priced(p, f, prices, t, s)?;
        *to = Some(id(d)?);
        for (row, uses) in used.iter_mut().zip(&p.uses) {
            if let Some(u) = row.get_mut(t) {
                *u += i128::from(uses.get(s + d).copied().unwrap_or(0));
            }
        }
    }
    Ok(LagrangianValue {
        bound,
        shift,
        schedule,
        destination,
        used,
    })
}

fn check_factors(periods: usize, factors: &[i64]) -> Result<(), Refusal> {
    if factors.len() == periods {
        Ok(())
    } else {
        Err(refuse(format!(
            "lagrangian: {} discount factors for {periods} periods",
            factors.len()
        )))
    }
}

/// The bound at `prices` (see the module notes): one row per resource, one price per period, each at least 0, in
/// units of the discounted value a unit of the resource.
///
/// # Errors
/// `FMINE-REF-207` (proposed) when `factors` is not one per period or `prices` not one non-negative price per
/// resource and period; when a weight or the bound overflows `i128`, or there are too many nodes or arcs for
/// `pitflow`; and as `pitflow::solve` refuses.
pub fn lagrangian_value(
    problem: &ScheduleProblem,
    factors: &[i64],
    prices: &[Vec<i64>],
) -> Result<LagrangianValue, Refusal> {
    value_at(&Priced::of(problem), factors, prices)
}

/// [`lagrangian_value`] over `p`'s columns.
pub(crate) fn value_at(
    p: &Priced,
    factors: &[i64],
    prices: &[Vec<i64>],
) -> Result<LagrangianValue, Refusal> {
    check_factors(p.periods, factors)?;
    let periods = p.periods;
    let shaped = prices.len() == p.limits.len()
        && prices
            .iter()
            .all(|row| row.len() == periods && row.iter().all(|&mu| mu >= 0));
    if !shaped {
        return Err(refuse(format!(
            "lagrangian: prices must be {} rows of {periods} non-negative prices, one per resource and period",
            p.limits.len()
        )));
    }
    evaluate(p, factors, &expanded(p)?, prices)
}

/// The least bound over at most `steps` closures, the prices moved by subgradient steps from zero (see the module
/// notes). `target` steers the steps. It should be a schedule's value, such as the incumbent's; a bound at or below
/// it ends the run, and when the schedule is feasible that bound proves it best. Steps that drive a price to 2⁶²
/// also end the run.
///
/// # Errors
/// `FMINE-REF-207` (proposed) when `steps` is 0, and as [`lagrangian_value`] refuses.
pub fn lagrangian_bound(
    problem: &ScheduleProblem,
    factors: &[i64],
    target: i128,
    steps: usize,
) -> Result<Lagrangian, Refusal> {
    bound(&Priced::of(problem), factors, target, steps)
}

/// [`lagrangian_bound`] over `p`'s columns.
pub(crate) fn bound(
    p: &Priced,
    factors: &[i64],
    target: i128,
    steps: usize,
) -> Result<Lagrangian, Refusal> {
    check_factors(p.periods, factors)?;
    if steps == 0 {
        return Err(refuse(
            "lagrangian: the bound needs at least one step".to_string(),
        ));
    }
    let graph = expanded(p)?;
    let limits = &p.limits;
    let mut prices = vec![vec![0.0_f64; p.periods]; limits.len()];
    // The steps aim at a level `margin` below the least bound, and never below `target`. The margin starts at the
    // first bound's distance to the target and halves after STALL steps without a better bound.
    let (mut margin, mut stall) = (None::<f64>, 0_usize);
    // Each resource's scale: its largest limit, and at least 1.
    let scale: Vec<f64> = limits
        .iter()
        .map(|row| row.iter().copied().max().unwrap_or(0).max(1) as f64)
        .collect();
    let mut direction: Option<Vec<Vec<f64>>> = None;
    let mut history = Vec::with_capacity(steps);
    let mut best: Option<(i128, Vec<Vec<i64>>)> = None;
    // DESIGN (bd-6rf8): A slack row at zero price cannot move farther down.
    // Exclude that outward direction before sizing a multi-destination step:
    // a large signed blending credit would otherwise drown out binding rows.
    // Retain the single-destination price trajectory and its CPIT parity.
    let project = |price: f64, gradient: f64| {
        if p.destinations > 1 && price == 0.0 {
            gradient.min(0.0)
        } else {
            gradient
        }
    };
    for _ in 0..steps {
        if prices
            .iter()
            .flatten()
            .any(|&mu| mu.is_nan() || mu >= PRICE_LIMIT)
        {
            break;
        }
        let at: Vec<Vec<i64>> = prices
            .iter()
            .map(|row| row.iter().map(|&mu| mu.round() as i64).collect())
            .collect();
        let v = evaluate(p, factors, &graph, &at)?;
        history.push(v.bound);
        match &best {
            Some((b, _)) if v.bound >= *b => {
                stall += 1;
                if stall >= STALL {
                    margin = margin.map(|m| m / 2.0);
                    stall = 0;
                }
            }
            _ => {
                best = Some((v.bound, at));
                stall = 0;
            }
        }
        let least = best.as_ref().map_or(v.bound, |(b, _)| *b);
        let above = least.saturating_sub(target);
        if above <= 0 {
            break;
        }
        let margin = *margin.get_or_insert(above as f64);
        // C − used is a subgradient of the bound in the prices; the bound falls along its negative. Each resource's
        // slack is taken per unit of its scale, and the step's direction is deflected from the last one where they
        // turn against each other.
        let slack: Vec<Vec<f64>> = limits
            .iter()
            .zip(&v.used)
            .zip(&scale)
            .zip(&prices)
            .map(|(((caps, used), &s), prices)| {
                caps.iter()
                    .zip(used)
                    .zip(prices)
                    .map(|((&c, &u), &mu)| project(mu, (i128::from(c) - u) as f64 / s))
                    .collect()
            })
            .collect();
        let dot = |a: &[Vec<f64>], b: &[Vec<f64>]| -> f64 {
            a.iter()
                .flatten()
                .zip(b.iter().flatten())
                .map(|(x, y)| x * y)
                .sum()
        };
        let beta = direction.as_ref().map_or(0.0, |d| {
            let dd = dot(d, d);
            if dd > 0.0 {
                (-DEFLECT * dot(&slack, d) / dd).max(0.0)
            } else {
                0.0
            }
        });
        let mut d = slack;
        if let Some(prev) = &direction {
            for ((g, &previous), &mu) in d
                .iter_mut()
                .flatten()
                .zip(prev.iter().flatten())
                .zip(prices.iter().flatten())
            {
                // Deflection can point a row back out of the price domain.
                *g = project(mu, *g + beta * previous);
            }
        }
        let norm = dot(&d, &d);
        if norm <= 0.0 || margin < 1.0 {
            break;
        }
        // This bound less the level: its excess over the least bound, plus the margin or what is left above the
        // target.
        let gap = v.bound.saturating_sub(least) as f64 + margin.min(above as f64);
        let step = gap / norm;
        for ((row, g), &s) in prices.iter_mut().zip(&d).zip(&scale) {
            for (mu, &gi) in row.iter_mut().zip(g) {
                *mu = (*mu - step * gi / s).max(0.0);
            }
        }
        direction = Some(d);
    }
    let (bound, prices) = best.ok_or_else(|| refuse("lagrangian: no step ran".to_string()))?;
    Ok(Lagrangian {
        bound,
        prices,
        history,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitflow::ClosureProblem;
    use crate::toposort::check;
    use crate::toposort::search::discount_factors;

    /// Three blocks over two periods: block 2 (value 5) requires block 0 (value −1); block 1 (value 3) stands alone.
    /// One resource, a use of 1 per block, at most 2 per period.
    fn small() -> ScheduleProblem {
        let blocks =
            ClosureProblem::from_requirements(vec![-1, 3, 5], &[vec![], vec![], vec![0]]).unwrap();
        ScheduleProblem::new(blocks, 2, vec![vec![1, 1, 1]], vec![vec![2, 2]]).unwrap()
    }

    #[test]
    fn power_matches_powi_bit_for_bit() {
        for rate in [0.0, 0.08, 0.1, 0.15, 1.0 / 3.0, 0.123_456_789] {
            for t in 0..200_usize {
                let expected = (1.0_f64 + rate).powi(t as i32);
                assert_eq!(
                    power(1.0 + rate, t).to_bits(),
                    expected.to_bits(),
                    "rate {rate}, t {t}"
                );
            }
        }
    }

    #[test]
    fn the_relaxation_of_a_small_case_has_each_row_and_cost() {
        // A rate of 1/4 per period, the integers in whole units.
        let r = relaxation(&small(), 1, 4, 0).unwrap();
        // Columns w[b][t] at t·3 + b; rows: one arc per period (2), monotone (3), the resource per period (2).
        assert_eq!((r.matrix.nrows(), r.matrix.ncols()), (7, 6));
        let row = |i: usize| {
            let (cols, vals) = r.matrix.row(i).unwrap();
            cols.iter()
                .copied()
                .zip(vals.iter().copied())
                .collect::<Vec<_>>()
        };
        assert_eq!(row(0), [(0, -1.0), (2, 1.0)]);
        assert_eq!(row(1), [(3, -1.0), (5, 1.0)]);
        assert_eq!(row(2), [(0, 1.0), (3, -1.0)]);
        assert_eq!(row(4), [(2, 1.0), (5, -1.0)]);
        assert_eq!(row(5), [(0, 1.0), (1, 1.0), (2, 1.0)]);
        assert_eq!(
            row(6),
            [
                (0, -1.0),
                (1, -1.0),
                (2, -1.0),
                (3, 1.0),
                (4, 1.0),
                (5, 1.0)
            ]
        );
        assert_eq!(
            r.row_lo.iter().map(|v| v.value()).collect::<Vec<_>>(),
            [f64::NEG_INFINITY; 7]
        );
        assert_eq!(
            r.row_hi.iter().map(|v| v.value()).collect::<Vec<_>>(),
            [0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 2.0]
        );
        // f = [1, 0.8]: period 0 earns v·(1 − 0.8) for being mined by then, period 1 earns v·0.8.
        let expected = [0.2, -0.6, -1.0, 0.8, -2.4, -4.0];
        for (c, e) in r.cost.iter().zip(expected) {
            assert!((c.value() - e).abs() < 1e-15, "{:?}", r.cost);
        }
        assert_eq!(
            (
                r.col_lo.iter().map(|v| v.value()).collect::<Vec<_>>(),
                r.col_hi.iter().map(|v| v.value()).collect::<Vec<_>>()
            ),
            (vec![0.0; 6], vec![1.0; 6])
        );
        // At one decimal place the integers are tenths: limits and costs a tenth as large, the matrix unchanged
        // except for the uses.
        let tenths = relaxation(&small(), 1, 4, 1).unwrap();
        assert_eq!(
            (tenths.row_hi[5].value(), tenths.row_hi[6].value()),
            (0.2, 0.2)
        );
        assert_eq!(tenths.matrix.get(5, 0), Some(0.1));
        assert!(
            (tenths.cost[5].value() - -0.4).abs() < 1e-15,
            "{:?}",
            tenths.cost
        );
    }

    #[test]
    fn the_relaxation_refuses_a_bad_rate_or_places() {
        for (rate, rate_scale, decimals, why) in [
            (-1, 4, 0, "discount rate -1 / 4"),
            (1, 0, 0, "discount rate 1 / 0"),
            (1, -4, 0, "discount rate 1 / -4"),
            (1, 4, MAX_DECIMALS + 1, "10 decimal places"),
        ] {
            let e = relaxation(&small(), rate, rate_scale, decimals).unwrap_err();
            assert!(e.to_string().contains(why), "{e}");
        }
    }

    #[test]
    fn shares_refuse_what_is_not_a_share_in_range() {
        assert!(Shares::new(2, 1, vec![0.0, 1.0]).is_ok());
        for (blocks, periods, by, why) in [
            (2, 1, vec![0.0], "1 shares for 2 blocks"),
            (2, 0, vec![], "0 periods"),
            (
                1,
                2,
                vec![0.5, f64::NAN],
                "block 0's share by period 1 is NaN",
            ),
            (2, 1, vec![0.0, 1.0 + 1e-12], "block 1's share by period 0"),
            (2, 1, vec![-1e-300, 0.0], "block 0's share by period 0"),
        ] {
            let e = Shares::new(blocks, periods, by).unwrap_err();
            assert!(e.to_string().contains(why), "{e}");
        }
    }

    #[test]
    fn ranks_and_medians_follow_the_lp() {
        // Block 0 is mined by period 0, block 1 half by period 1, block 2 a tenth by period 2, block 3 never.
        let s = Shares::new(
            4,
            3,
            vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.5, 0.0, 0.0, 1.0, 0.75, 0.1, 0.0],
        )
        .unwrap();
        assert_eq!(s.expected(1).map(Qty::value), Some(1.75));
        assert_eq!(s.expected(4), None);
        assert_eq!(s.share(2, 2).map(Qty::value), Some(0.1));
        assert_eq!(s.share(0, 3), None);
        assert_eq!(s.medians(), [0, 1, 2, 2]);
        assert_eq!(
            s.ranks(1e-6),
            [Some(0), Some(1_750_000_000), Some(2_900_000_000), None]
        );
        assert_eq!(s.ranks(0.5), [Some(0), Some(1_750_000_000), None, None]);
        assert_eq!(s.ranks(0.9), [Some(0), None, None, None]);
    }

    #[test]
    fn starts_and_the_incumbent_on_a_small_case() {
        let p = small();
        // The LP mines block 0 and half of blocks 1 and 2 in period 0, the rest in period 1. Blocks 1 and 2 tie on
        // rank, and every median is period 0.
        let s = Shares::new(3, 2, vec![1.0, 0.5, 0.5, 1.0, 1.0, 1.0]).unwrap();
        assert_eq!(s.medians(), [0, 0, 0]);
        let starts = starts(&p, &s).unwrap();
        assert_eq!(starts.len(), 6);
        let labels: Vec<(f64, bool)> = starts
            .iter()
            .map(|s| (s.threshold.value(), s.released))
            .collect();
        assert_eq!(
            labels,
            [
                (1e-6, false),
                (1e-6, true),
                (0.5, false),
                (0.5, true),
                (0.9, false),
                (0.9, true)
            ]
        );
        for s in &starts {
            assert!(check(&p, &s.schedule).unwrap().feasible());
            // Block 0 goes first, then block 1 on the tie by id; they fill period 0, and block 2 waits for period 1.
            assert_eq!(s.schedule, [Some(0), Some(0), Some(1)]);
        }
        let factors = discount_factors(1, 4, 2).unwrap();
        let i = incumbent(&p, &starts, &factors, 10).unwrap();
        assert_eq!(i.searched.len(), 6);
        assert_eq!(i.best, 0);
        // Block 2 before block 1 is worth more: 5 + (−1) now and 3 later beats 3 + (−1) now and 5 later.
        assert_eq!(i.schedule(), [Some(0), Some(1), Some(0)]);
        assert!(i.searched.iter().all(|x| x.after >= x.before));
    }

    #[test]
    fn the_incumbent_is_the_first_of_the_best() {
        assert_eq!(first_best([3, 7, 7, 1]), Some(1));
        assert_eq!(first_best([-5]), Some(0));
        assert_eq!(first_best(Vec::<i128>::new()), None);
        let p = small();
        let e = incumbent(&p, &[], &discount_factors(1, 4, 2).unwrap(), 10).unwrap_err();
        assert!(e.to_string().contains("no starts"), "{e}");
        let wrong = Shares::new(2, 2, vec![0.0; 4]).unwrap();
        let e = starts(&p, &wrong).unwrap_err();
        assert!(e.to_string().contains("shares for 2 blocks"), "{e}");
    }

    #[test]
    fn the_lagrangian_bound_of_a_small_case_reaches_its_lp_optimum_by_hand() {
        let p = small();
        let f = discount_factors(1, 4, 2).unwrap();
        let (f0, f1) = (i128::from(f[0]), i128::from(f[1]));
        let d = f0 - f1;
        // At zero prices the closure mines all three blocks in period 0.
        let v = lagrangian_value(&p, &f, &[vec![0, 0]]).unwrap();
        assert_eq!(
            (v.bound, v.shift, v.schedule.clone(), v.used.clone()),
            (7 * f0, 0, vec![Some(0); 3], vec![vec![3, 0]])
        );
        assert_eq!(v.destination, [Some(0); 3]);
        // The LP mines half of blocks 0 and 2 with all of block 1 in period 0: 7·F1 + 5·D = 5·F0 + 2·F1, above the
        // best schedule's 4·F0 + 3·F1 (blocks 0 and 2, then 1). A price of 2·D on period 0 reaches it: there block 1
        // weighs D, blocks 0 and 2 together 0, and the prices add 2 × 2·D.
        let lp = 5 * f0 + 2 * f1;
        let best = 4 * f0 + 3 * f1;
        let d64 = i64::try_from(2 * d).unwrap();
        assert_eq!(lagrangian_value(&p, &f, &[vec![d64, 0]]).unwrap().bound, lp);
        for (p0, p1) in [(0, 0), (d64 / 2, 0), (d64, 0), (d64 * 2, 0), (d64, d64 / 4)] {
            let b = lagrangian_value(&p, &f, &[vec![p0, p1]]).unwrap().bound;
            assert!(b >= lp, "prices ({p0}, {p1}): {b} below the LP's {lp}");
        }

        let run = lagrangian_bound(&p, &f, best, 100).unwrap();
        println!(
            r#"{{"test":"lagrangian_small","bound":{},"lp":{lp},"steps":{},"prices":{:?},"over":{}}}"#,
            run.bound,
            run.history.len(),
            run.prices,
            (run.bound - lp) as f64 / lp as f64
        );
        assert_eq!(run.history[0], 7 * f0);
        assert!(run.history.iter().all(|&b| b >= lp), "{:?}", run.history);
        assert_eq!(Some(&run.bound), run.history.iter().min());
        assert!(
            (run.bound - lp) as f64 <= 1e-4 * lp as f64,
            "{} against {lp}",
            run.bound
        );
        assert_eq!(
            lagrangian_value(&p, &f, &run.prices).unwrap().bound,
            run.bound
        );
    }

    #[test]
    fn lagrangian_weights_past_the_guard_are_shifted_and_still_bound() {
        // The small case at 2^20 times the values: the weights' absolute values sum to about 2^63, past the guard, so
        // they are shifted, each rounded up.
        let blocks = ClosureProblem::from_requirements(
            vec![-(1 << 20), 3 << 20, 5 << 20],
            &[vec![], vec![], vec![0]],
        )
        .unwrap();
        let p = ScheduleProblem::new(blocks, 2, vec![vec![1, 1, 1]], vec![vec![2, 2]]).unwrap();
        let f = discount_factors(1, 4, 2).unwrap();
        let (f0, f1) = (i128::from(f[0]), i128::from(f[1]));
        let price = i64::try_from((2 * (f0 - f1)) << 20).unwrap();
        let exact = (5 * f0 + 2 * f1) << 20;
        let v = lagrangian_value(&p, &f, &[vec![price, 0]]).unwrap();
        assert!(v.shift > 0, "{v:?}");
        // Six nodes, each up by less than one unit of 2^shift.
        assert!(
            v.bound >= exact && v.bound <= exact + (6 << v.shift),
            "{} against {exact} at shift {}",
            v.bound,
            v.shift
        );
    }

    #[test]
    fn every_lagrangian_step_bounds_the_best_schedule_found_by_enumeration() {
        use crate::toposort::search::discounted_value;

        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |m: u64| {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            (z ^ (z >> 31)) % m
        };
        let (mut cases, mut tight) = (0, 0);
        for _ in 0..200 {
            let n = 2 + next(4) as usize;
            let periods = 1 + next(3) as usize;
            let values: Vec<i64> = (0..n).map(|_| next(15) as i64 - 5).collect();
            let requires: Vec<Vec<u32>> = (0..n)
                .map(|b| (0..b as u32).filter(|_| next(3) == 0).collect())
                .collect();
            let blocks = ClosureProblem::from_requirements(values, &requires).unwrap();
            let uses: Vec<i64> = (0..n).map(|_| 1 + next(3) as i64).collect();
            let limits: Vec<i64> = (0..periods).map(|_| 1 + next(6) as i64).collect();
            let p = ScheduleProblem::new(blocks, periods, vec![uses], vec![limits]).unwrap();
            let f = discount_factors(1, 10, periods).unwrap();
            // Every schedule, each block in a period or left out.
            let mut opt = i128::MIN;
            let mut schedule = vec![None; n];
            for code in 0..(periods + 1).pow(n as u32) {
                let mut c = code;
                for slot in &mut schedule {
                    let k = c % (periods + 1);
                    c /= periods + 1;
                    *slot = (k < periods).then_some(k as u32);
                }
                if check(&p, &schedule).unwrap().feasible() {
                    opt = opt.max(discounted_value(&p, &schedule, &f).unwrap());
                }
            }
            let run = lagrangian_bound(&p, &f, opt, 40).unwrap();
            assert!(
                run.history.iter().all(|&b| b >= opt),
                "case {cases}: {:?} below {opt}",
                run.history
            );
            assert_eq!(Some(&run.bound), run.history.iter().min());
            cases += 1;
            tight += usize::from(run.bound == opt);
        }
        println!(
            r#"{{"test":"lagrangian_enumeration","cases":{cases},"bound_equals_best":{tight}}}"#
        );
    }

    #[test]
    fn the_lagrangian_bound_refuses_wrong_factors_prices_and_steps() {
        let p = small();
        let f = discount_factors(1, 4, 2).unwrap();
        for (e, why) in [
            (
                lagrangian_value(&p, &f[..1], &[vec![0, 0]]).unwrap_err(),
                "1 discount factors for 2 periods",
            ),
            (
                lagrangian_value(&p, &f, &[vec![0]]).unwrap_err(),
                "1 rows of 2 non-negative prices",
            ),
            (
                lagrangian_value(&p, &f, &[vec![0, 0], vec![0, 0]]).unwrap_err(),
                "1 rows of 2 non-negative prices",
            ),
            (
                lagrangian_value(&p, &f, &[vec![0, -1]]).unwrap_err(),
                "non-negative prices",
            ),
            (
                lagrangian_bound(&p, &f, 0, 0).unwrap_err(),
                "at least one step",
            ),
            (
                lagrangian_bound(&p, &f[..1], 0, 5).unwrap_err(),
                "1 discount factors for 2 periods",
            ),
        ] {
            assert!(e.to_string().contains(why), "{e}");
        }
    }
}
