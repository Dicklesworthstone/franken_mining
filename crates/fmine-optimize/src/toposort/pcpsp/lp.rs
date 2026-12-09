//! Determinism: BitwisePortable (IEEE `f64` `+ − × ÷` and comparisons, as in [`crate::toposort::lp`]; the pit in
//! `i64`). The schedules are checked in `i128`.
//!
//! PCPSP schedules from an LP relaxation (`bd-ubzs`), as [`crate::toposort::lp`] gives them for a
//! [`crate::toposort::ScheduleProblem`]. This crate formulates and reads; the caller solves.
//!
//! 1. [`scope`]: the blocks the LP needs. They are the ultimate pit `P` under each block's most valuable destination,
//!    `w_b = max_d value[b][d]`, from [`crate::pitflow::solve`] with its certificate checked by
//!    [`crate::pitflow::verify`]. That leaves the LP's optimum, and the schedule problem's, unchanged. For a closed set
//!    `T`, `T ∪ P` is closed, so `w(T \ P) ≤ 0`. Summed by parts, a schedule is worth `Σ_t (f_t − f_{t+1}) u(T_t)`,
//!    where `T_t` is what is mined by period `t`, `u_b ≤ w_b` is the value at the destinations used and `f` falls
//!    (`f_T = 0`). Cutting every `T_t` down to `T_t ∩ P` therefore never lowers the value, and with uses non-negative
//!    and limits upper it stays feasible. The LP's by-period shares are mixtures of closed sets (their level sets),
//!    so the same holds there, and a bound on the smaller LP bounds the whole instance. With a negative use (w23's
//!    blending rows), a block outside `P` can make the room that lets ore be milled, so cutting `T_t` down can break a
//!    limit; the scope is then every block.
//! 2. [`relaxation`]: over the scope's blocks, column `i` being block `blocks[i]`. The "by" shares `w[i][t]` are at
//!    `t·n + i`, as in [`crate::toposort::lp`]. After them, `y[i][d][t]`, the share of the block sent to destination
//!    `d` in period `t`, is at `n·T + (t·n + i)·D + d`, with `Σ_d y[i][d][t] = w[i][t] − w[i][t − 1]`. Limits apply
//!    to `Σ_{i,d} use[r][b][d] · y[i][d][t]`. The value is `Σ value[b][d] · y[i][d][t] · f_t`, `f_t = 1 / (1 + rate)^t`
//!    from period 0, at the model's rate, and the cost is its negative. Values, uses and limits are back in units:
//!    the model's integers divided by `10^decimals`.
//! 3. [`Solution`] reads a solution back over every block; a block outside the scope is never mined. Each block goes
//!    whole to the destination the LP sends most of it to, the lowest of equals. A block the LP sends less than
//!    10⁻⁹ of in all goes to its most valuable destination, the lowest of equals.
//! 4. [`starts`] and [`incumbent`] are [`crate::toposort::lp`]'s, with [`super::greedy`], [`super::greedy_from`] and
//!    [`super::improve`].
//! 5. [`lagrangian_bound`] (`bd-6rf8`; plan §15.11's `lag` fallback for KILL-PUSH-BZ and KILL-PUSH-PDLP) is
//!    [`crate::toposort::lp::lagrangian_bound`] for PCPSP, exact in `i128` and without an LP solver. The limits move
//!    into the objective at prices `μ[r][t] ≥ 0`. Then the share of a block mined in a period is worth most sent
//!    whole to one destination, the one maximising `value[b][d] · F_t − Σ_r use[r][b][d] · μ[r][t]`. Call that
//!    maximum `v[b][t]`. What is left is CPIT's closure on the time-expanded graph, node `(t, b)` weighing
//!    `v[b][t] − v[b][t + 1]` (`v[b][T] = 0`).
//!    - The bound is at least the discounted value at `F` of every schedule, including one that splits blocks between
//!      destinations. So it bounds PCPSP's own optimum as well as [`super::improve`]'s whole-block schedules.
//!    - Over [`scope`]'s blocks it bounds the whole instance, for the reason [`scope`] gives: cutting a schedule down
//!      to the pit never lowers its value at falling factors and keeps it within the limits.
//!    - At its minimum over the prices it is the LP relaxation's optimum at `F`, since for fixed prices the
//!      destination shares drop out and the closure polytope is integral.

use std::cmp::Reverse;

use fmine_evidence::Refusal;
use fmine_numerics::sparse::Coo;
use fmine_units::Qty;

use crate::toposort::lp::MiningShare;

use super::{PcpspImprovement, PcpspModel, greedy, greedy_from, improve};
use crate::pitflow::{ClosureProblem, solve, verify};
use crate::toposort::cpit::RATE_SCALE;
use crate::toposort::lp::{
    Lagrangian, LagrangianValue, Priced, Relaxation, Shares, THRESHOLDS, bound, count, factors,
    first_best, put, value_at,
};
use crate::toposort::refuse;

/// A block the LP sends less than this of in all goes to its most valuable destination.
const SENT: f64 = 1e-9;

/// The blocks [`relaxation`] needs (see the module notes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    /// The blocks in the LP, in id order. Column `i` of [`relaxation`] is block `blocks[i]`.
    pub blocks: Vec<usize>,
    /// How many blocks the ultimate pit has.
    pub pit_blocks: usize,
    /// The ultimate pit's value at each block's most valuable destination, checked by its certificate.
    pub pit_value: i64,
    /// Whether the LP has every block because a use is negative.
    pub whole: bool,
}

/// The LP's blocks: the ultimate pit under each block's most valuable destination, or every block when a use is
/// negative (see the module notes).
///
/// # Errors
/// `FMINE-REF-207` (proposed) when a block has no destination, as [`crate::pitflow::solve`] and
/// [`crate::pitflow::verify`] refuse, or, as a defect, when the certificate's value is not the pit's.
pub fn scope(model: &PcpspModel) -> Result<Scope, Refusal> {
    let (n, dn) = (model.blocks(), model.destinations());
    let best = (0..n)
        .map(|b| {
            (0..dn)
                .filter_map(|d| model.value(b, d))
                .max()
                .ok_or_else(|| refuse(format!("pcpsp lp: block {b} has no destination")))
        })
        .collect::<Result<Vec<i64>, Refusal>>()?;
    let requires: Vec<Vec<u32>> = (0..n)
        .map(|b| model.requires(b).unwrap_or(&[]).to_vec())
        .collect();
    let closure = ClosureProblem::from_requirements(best, &requires)?;
    let pit = solve(&closure)?;
    let certified = verify(&closure, pit.in_pit(), pit.arc_flow())?;
    if certified != pit.value() {
        return Err(refuse(format!(
            "pcpsp lp: defect, the pit's certificate is worth {certified}, not its {}",
            pit.value()
        )));
    }
    let in_pit: Vec<usize> = (0..n).filter(|&b| pit.in_pit()[b]).collect();
    let negative = (0..model.resources())
        .any(|r| (0..n).any(|b| (0..dn).any(|d| model.uses(r, b, d).is_some_and(|q| q < 0))));
    Ok(Scope {
        pit_blocks: in_pit.len(),
        pit_value: pit.value(),
        whole: negative,
        blocks: if negative { (0..n).collect() } else { in_pit },
    })
}

/// Each block's column among `blocks`, which must be in increasing id order and within the model.
fn columns(model: &PcpspModel, blocks: &[usize]) -> Result<Vec<Option<usize>>, Refusal> {
    let n = model.blocks();
    if blocks.windows(2).any(|w| w[0] >= w[1]) || blocks.last().is_some_and(|&b| b >= n) {
        return Err(refuse(format!(
            "pcpsp lp: the LP's blocks are not in increasing order among the model's {n}"
        )));
    }
    let mut index = vec![None; n];
    for (i, &b) in blocks.iter().enumerate() {
        index[b] = Some(i);
    }
    Ok(index)
}

/// The relaxation over `blocks` (see the module notes), at the model's own discount rate. The model's values are at
/// `10^decimals` per unit, the places [`super::parse`] scaled them at. Uses and limits are divided by the same: that
/// scales each resource row alike, so the LP's solutions and value are the same whatever places they were read at.
/// `blocks` is normally [`scope`]'s.
///
/// # Errors
/// `FMINE-REF-207` (proposed) when `blocks` is not in increasing order within the model, when a block in it requires
/// one that is not, when the model's rate is negative, when `decimals` is above
/// [`crate::pitflow::minelib::MAX_DECIMALS`], or when the LP's size does not fit `usize`.
pub fn relaxation(
    model: &PcpspModel,
    blocks: &[usize],
    decimals: u32,
) -> Result<Relaxation, Refusal> {
    let index = columns(model, blocks)?;
    let (n, periods, dn) = (blocks.len(), model.periods(), model.destinations());
    let (factor, scale) = factors(model.discount_rate, RATE_SCALE, decimals, periods)?;
    let too_big = || refuse(format!("pcpsp lp: {n} blocks over {periods} periods"));
    let by = count(&[(n, periods)]).ok_or_else(too_big)?;
    let all = count(&[(by, 1 + dn)]).ok_or_else(too_big)?;
    let w = |i: usize, t: usize| t * n + i;
    let y = |i: usize, d: usize, t: usize| by + (t * n + i) * dn + d;
    let arcs: usize = blocks
        .iter()
        .map(|&b| model.requires(b).map_or(0, <[u32]>::len))
        .sum();
    let rows = count(&[
        (arcs, periods),
        (n, periods - 1),
        (n, periods),
        (model.resources(), periods),
    ])
    .ok_or_else(too_big)?;
    let mut coo = Coo::new(rows, all).map_err(|e| refuse(format!("pcpsp lp: {e}")))?;
    let (mut lo, mut hi) = (Vec::with_capacity(rows), Vec::with_capacity(rows));
    let mut r = 0;
    for t in 0..periods {
        for (i, &b) in blocks.iter().enumerate() {
            for &q in model.requires(b).unwrap_or(&[]) {
                let qi = index[q as usize].ok_or_else(|| {
                    refuse(format!(
                        "pcpsp lp: block {b} requires block {q}, which is not among the LP's blocks"
                    ))
                })?;
                put(&mut coo, r, w(i, t), 1.0)?;
                put(&mut coo, r, w(qi, t), -1.0)?;
                lo.push(f64::NEG_INFINITY);
                hi.push(0.0);
                r += 1;
            }
        }
    }
    for t in 1..periods {
        for i in 0..n {
            put(&mut coo, r, w(i, t - 1), 1.0)?;
            put(&mut coo, r, w(i, t), -1.0)?;
            lo.push(f64::NEG_INFINITY);
            hi.push(0.0);
            r += 1;
        }
    }
    for t in 0..periods {
        for i in 0..n {
            for d in 0..dn {
                put(&mut coo, r, y(i, d, t), 1.0)?;
            }
            put(&mut coo, r, w(i, t), -1.0)?;
            if t > 0 {
                put(&mut coo, r, w(i, t - 1), 1.0)?;
            }
            lo.push(0.0);
            hi.push(0.0);
            r += 1;
        }
    }
    for res in 0..model.resources() {
        for (t, &cap) in model.limits(res).unwrap_or(&[]).iter().enumerate() {
            for (i, &b) in blocks.iter().enumerate() {
                for d in 0..dn {
                    if let Some(q) = model.uses(res, b, d).filter(|&q| q != 0) {
                        put(&mut coo, r, y(i, d, t), q as f64 / scale)?;
                    }
                }
            }
            lo.push(f64::NEG_INFINITY);
            hi.push(cap as f64 / scale);
            r += 1;
        }
    }
    let mut cost = vec![0.0; all];
    for (t, &f) in factor.iter().enumerate() {
        for (i, &b) in blocks.iter().enumerate() {
            for d in 0..dn {
                if let Some(v) = model.value(b, d) {
                    cost[y(i, d, t)] = -(v as f64 / scale) * f;
                }
            }
        }
    }
    Ok(Relaxation {
        cost: cost.into_iter().map(Qty::new).collect(),
        matrix: coo.assemble(),
        row_lo: lo.into_iter().map(Qty::new).collect(),
        row_hi: hi.into_iter().map(Qty::new).collect(),
        col_lo: vec![Qty::new(0.0); all],
        col_hi: vec![Qty::new(1.0); all],
    })
}

/// An LP solution read back over every block: its by-period shares and each block's destination.
#[derive(Debug, Clone, PartialEq)]
pub struct Solution {
    shares: Shares,
    destination: Vec<u32>,
}

impl Solution {
    /// Reads `x`, [`relaxation`]'s columns over `blocks` (see the module notes).
    ///
    /// # Errors
    /// `FMINE-REF-207` (proposed) when `blocks` is not in increasing order within the model, when `x` does not have
    /// one value per column, or when a value is not a number in `[0, 1]`.
    pub fn new(model: &PcpspModel, blocks: &[usize], x: &[f64]) -> Result<Self, Refusal> {
        let index = columns(model, blocks)?;
        let (n, periods, dn) = (model.blocks(), model.periods(), model.destinations());
        let lp = blocks.len();
        let too_big = || refuse(format!("pcpsp lp: {lp} blocks over {periods} periods"));
        let by = count(&[(lp, periods)]).ok_or_else(too_big)?;
        let all = count(&[(by, 1 + dn)]).ok_or_else(too_big)?;
        if x.len() != all {
            return Err(refuse(format!(
                "pcpsp lp: {} values for the {all} columns of {lp} blocks",
                x.len()
            )));
        }
        if let Some(c) = x.iter().position(|v| !(0.0..=1.0).contains(v)) {
            return Err(refuse(format!(
                "pcpsp lp: column {c} is {}, not in [0, 1]",
                x[c]
            )));
        }
        let mut shares = vec![0.0; count(&[(n, periods)]).ok_or_else(too_big)?];
        for t in 0..periods {
            for (i, &b) in blocks.iter().enumerate() {
                shares[t * n + b] = x[t * lp + i];
            }
        }
        let shares = Shares::new(n, periods, shares)?;
        let destination = (0..n)
            .map(|b| {
                let mass = |d: usize| -> f64 {
                    index[b].map_or(0.0, |i| {
                        (0..periods).map(|t| x[by + (t * lp + i) * dn + d]).sum()
                    })
                };
                let d = if (0..dn).map(mass).sum::<f64>() > SENT {
                    (0..dn).max_by(|&a, &c| mass(a).total_cmp(&mass(c)).then(c.cmp(&a)))
                } else {
                    (0..dn).max_by_key(|&d| (model.value(b, d), Reverse(d)))
                };
                d.and_then(|d| u32::try_from(d).ok())
                    .ok_or_else(|| refuse(format!("pcpsp lp: block {b} has no destination")))
            })
            .collect::<Result<Vec<u32>, Refusal>>()?;
        Ok(Self {
            shares,
            destination,
        })
    }

    /// The by-period shares over every block.
    #[must_use]
    pub fn shares(&self) -> &Shares {
        &self.shares
    }

    /// Each block's destination.
    #[must_use]
    pub fn destinations(&self) -> &[u32] {
        &self.destination
    }
}

/// One of [`starts`]'s schedules.
#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    /// The final share below which a block was left out, one of [`THRESHOLDS`].
    pub threshold: Qty<MiningShare>,
    /// Whether each block was released at its LP median period ([`super::greedy_from`]).
    pub released: bool,
    /// The schedule.
    pub schedule: Vec<Option<u32>>,
    /// Each block's destination, the solution's except for blocks that fell back. With it, the schedule passes
    /// [`crate::toposort::check`].
    pub destination: Vec<u32>,
}

/// TopoSort's six schedules from an LP solution, as [`crate::toposort::lp::starts`], each block trying its
/// solution's destination first.
///
/// # Errors
/// `FMINE-REF-207` (proposed) when `solution` does not have `model`'s blocks and periods, or as [`super::greedy`]
/// refuses.
pub fn starts(model: &PcpspModel, solution: &Solution) -> Result<Vec<Start>, Refusal> {
    let shares = solution.shares();
    if shares.blocks() != model.blocks() || shares.periods() != model.periods() {
        return Err(refuse(format!(
            "pcpsp lp: a solution for {} blocks over {} periods, for a model of {} over {}",
            shares.blocks(),
            shares.periods(),
            model.blocks(),
            model.periods()
        )));
    }
    let medians = shares.medians();
    let mut out = Vec::with_capacity(2 * THRESHOLDS.len());
    for threshold in THRESHOLDS {
        let rank = shares.ranks(threshold);
        for released in [false, true] {
            let (schedule, destination) = if released {
                greedy_from(model, &rank, solution.destinations(), &medians)?
            } else {
                greedy(model, &rank, solution.destinations())?
            };
            out.push(Start {
                threshold: Qty::new(threshold),
                released,
                schedule,
                destination,
            });
        }
    }
    Ok(out)
}

/// What [`incumbent`] returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incumbent {
    /// [`super::improve`]'s result from each start, in the starts' order.
    pub searched: Vec<PcpspImprovement>,
    /// The index in `searched` of the first with the highest discounted value.
    pub best: usize,
}

impl Incumbent {
    /// The best of the searched schedules.
    #[must_use]
    pub fn chosen(&self) -> Option<&PcpspImprovement> {
        self.searched.get(self.best)
    }
}

/// Each start searched by [`super::improve`], with `factors` and `max_rounds` as it takes them, and the best.
///
/// # Errors
/// `FMINE-REF-207` (proposed) when there are no starts, or as [`super::improve`] refuses.
pub fn incumbent(
    model: &PcpspModel,
    starts: &[Start],
    factors: &[i64],
    max_rounds: usize,
) -> Result<Incumbent, Refusal> {
    let searched = starts
        .iter()
        .map(|s| improve(model, &s.schedule, &s.destination, factors, max_rounds))
        .collect::<Result<Vec<_>, _>>()?;
    let best = first_best(searched.iter().map(|i| i.after))
        .ok_or_else(|| refuse("pcpsp lp: no starts to search".to_string()))?;
    Ok(Incumbent { searched, best })
}

/// The Lagrangian bound's view of `model` over `blocks`: column `i` is block `blocks[i]`.
fn priced<'a>(
    model: &'a PcpspModel,
    blocks: &[usize],
    factors: &[i64],
) -> Result<Priced<'a>, Refusal> {
    let index = columns(model, blocks)?;
    // The pit-reduction proof uses nonnegative falling factors. On the complete
    // model no reduction is used, so weak duality permits arbitrary factors.
    if blocks.len() < model.blocks()
        && (factors.iter().any(|&factor| factor < 0)
            || factors.windows(2).any(|pair| pair[0] < pair[1]))
    {
        return Err(refuse(
            "pcpsp lagrangian: a reduced block scope requires non-negative, non-increasing discount factors; use every model block for other factors".to_string(),
        ));
    }
    let requires = blocks
        .iter()
        .map(|&b| {
            model
                .requires(b)
                .unwrap_or(&[])
                .iter()
                .map(|&q| {
                    index
                        .get(q as usize)
                        .copied()
                        .flatten()
                        .and_then(|c| u32::try_from(c).ok())
                        .ok_or_else(|| {
                            refuse(format!(
                                "pcpsp lagrangian: block {b} requires block {q}, which is not among the bound's blocks"
                            ))
                        })
                })
                .collect::<Result<Vec<u32>, Refusal>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let dn = model.destinations();
    Ok(Priced {
        periods: model.periods(),
        destinations: dn,
        slot: blocks.iter().map(|&b| b * dn).collect(),
        values: &model.values,
        uses: model.uses.iter().map(Vec::as_slice).collect(),
        limits: model.limits.iter().map(Vec::as_slice).collect(),
        requires,
    })
}

/// The bound at `prices` over `blocks`, normally [`scope`]'s (see the module notes): one row per resource, one price
/// per period, each at least 0, in units of the discounted value a unit of the resource. The schedule and
/// destinations are over every block of the model; a block outside `blocks` is never scheduled.
/// A reduced scope requires non-negative, non-increasing factors, including ties and zeros. With every model
/// block present, arbitrary integer factors are permitted because no pit reduction is needed.
///
/// # Errors
/// `FMINE-REF-207` (proposed) when `blocks` is not in increasing order within the model or a block in it requires one
/// that is not, when a reduced scope uses negative or increasing factors, and as
/// [`crate::toposort::lp::lagrangian_value`] refuses.
pub fn lagrangian_value(
    model: &PcpspModel,
    blocks: &[usize],
    factors: &[i64],
    prices: &[Vec<i64>],
) -> Result<LagrangianValue, Refusal> {
    let v = value_at(&priced(model, blocks, factors)?, factors, prices)?;
    let n = model.blocks();
    let (mut schedule, mut destination) = (vec![None; n], vec![None; n]);
    for (i, &b) in blocks.iter().enumerate() {
        if let (Some(s), Some(d)) = (schedule.get_mut(b), destination.get_mut(b)) {
            *s = v.schedule.get(i).copied().flatten();
            *d = v.destination.get(i).copied().flatten();
        }
    }
    Ok(LagrangianValue {
        schedule,
        destination,
        ..v
    })
}

/// The least bound over at most `steps` closures over `blocks`, normally [`scope`]'s, the prices moved as
/// [`crate::toposort::lp::lagrangian_bound`] moves them.
///
/// # Errors
/// As [`lagrangian_value`], and `FMINE-REF-207` (proposed) when `steps` is 0.
pub fn lagrangian_bound(
    model: &PcpspModel,
    blocks: &[usize],
    factors: &[i64],
    target: i128,
    steps: usize,
) -> Result<Lagrangian, Refusal> {
    bound(&priced(model, blocks, factors)?, factors, target, steps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pitflow::minelib::Rounding;
    use crate::toposort::check;
    use crate::toposort::pcpsp::parse;
    use crate::toposort::search::discount_factors;

    // Two waste blocks over one ore block, as in `pcpsp`'s tiny pair, and a lone waste block 3 that nothing requires.
    // Destination 0 is the dump and 1 the mill. Resource 0 is mining, two blocks a period at either destination;
    // resource 1 is the mill, one block a period. Values are at one place: block 2 is worth −2 dumped, 9.5 milled.
    fn pair(mill_use_of_block_3: &str) -> PcpspModel {
        let text = format!(
            "NAME: lp\nTYPE: PCPSP\nNBLOCKS: 4\nNPERIODS: 2\nNDESTINATIONS: 2\nNRESOURCE_SIDE_CONSTRAINTS: 2\nNGENERAL_SIDE_CONSTRAINTS: 0\nDISCOUNT_RATE: 0.25\nRESOURCE_CONSTRAINT_LIMITS:\n0 0 L 2\n0 1 L 2\n1 0 L 1\n1 1 L 1\nOBJECTIVE_FUNCTION:\n0 -1 -3\n1 -1 -3\n2 -2 9.5\n3 -1 -2\nRESOURCE_CONSTRAINT_COEFFICIENTS:\n0 0 0 1\n0 1 0 1\n0 1 1 1\n1 0 0 1\n1 1 0 1\n1 1 1 1\n2 0 0 1\n2 1 0 1\n2 1 1 1\n3 0 0 1\n3 1 0 1\n3 1 1 {mill_use_of_block_3}\nEOF\n"
        );
        parse(&text, "0 0\n1 0\n2 2 0 1\n3 0\n", 1, Rounding::Refuse, 0).unwrap()
    }

    /// Block 0 dumped in period 0; block 1 half dumped in each period; block 2 half milled in each.
    fn x() -> Vec<f64> {
        let mut x = vec![1.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        // y[i][d][t] at 6 + (3t + i)·2 + d.
        x.extend([1.0, 0.0, 0.5, 0.0, 0.0, 0.5]);
        x.extend([0.0, 0.0, 0.5, 0.0, 0.0, 0.5]);
        x
    }

    #[test]
    fn the_scope_is_the_pit_unless_a_use_is_negative() {
        let s = scope(&pair("1")).unwrap();
        // Block 3 is worth −1 at best and nothing requires it; the pit is worth −1 − 1 + 9.5 at one place.
        assert_eq!(
            s,
            Scope {
                blocks: vec![0, 1, 2],
                pit_blocks: 3,
                pit_value: 75,
                whole: false
            }
        );
        let s = scope(&pair("-1")).unwrap();
        assert_eq!(
            (s.blocks, s.pit_blocks, s.whole),
            (vec![0, 1, 2, 3], 3, true)
        );
    }

    #[test]
    fn the_relaxation_over_the_pit_has_each_row_and_cost() {
        let m = pair("1");
        // Values at one place; the uses were read at none, and dividing them by 10 too scales each resource row alike.
        let r = relaxation(&m, &[0, 1, 2], 1).unwrap();
        // 3 blocks × 2 periods × (1 + 2) columns; rows: 2 arcs × 2, 3 monotone, 6 balances, 2 resources × 2.
        assert_eq!((r.matrix.nrows(), r.matrix.ncols()), (17, 18));
        let row = |i: usize| {
            let (cols, vals) = r.matrix.row(i).unwrap();
            cols.iter()
                .copied()
                .zip(vals.iter().copied())
                .collect::<Vec<_>>()
        };
        // Block 2 requires blocks 0 and 1, in period 0 and then 1.
        assert_eq!(row(0), [(0, -1.0), (2, 1.0)]);
        assert_eq!(row(3), [(4, -1.0), (5, 1.0)]);
        // Block 0's balance in period 1: y[0][0][1] + y[0][1][1] = w[0][1] − w[0][0].
        assert_eq!(row(10), [(0, 1.0), (3, -1.0), (12, 1.0), (13, 1.0)]);
        assert_eq!((r.row_lo[10].value(), r.row_hi[10].value()), (0.0, 0.0));
        // Mining in period 0 and the mill in period 0, at a tenth.
        assert_eq!(row(13), (6..12).map(|c| (c, 0.1)).collect::<Vec<_>>());
        assert_eq!(row(15), [(7, 0.1), (9, 0.1), (11, 0.1)]);
        assert_eq!((r.row_hi[13].value(), r.row_hi[15].value()), (0.2, 0.1));
        // Block 2 milled: 9.5 in period 0, 9.5 · 0.8 in period 1; the by shares cost nothing.
        assert_eq!((r.cost[11].value(), r.cost[17].value()), (-9.5, -9.5 * 0.8));
        assert_eq!(
            r.cost[..6].iter().map(|v| v.value()).collect::<Vec<_>>(),
            vec![0.0; 6]
        );
        assert_eq!(
            r.col_hi.iter().map(|v| v.value()).collect::<Vec<_>>(),
            vec![1.0; 18]
        );
    }

    #[test]
    fn the_relaxation_refuses_blocks_that_are_not_closed_or_in_order() {
        let m = pair("1");
        for (blocks, why) in [
            (&[2][..], "block 2 requires block 0"),
            (&[1, 0][..], "not in increasing order"),
            (&[0, 0][..], "not in increasing order"),
            (&[0, 4][..], "not in increasing order"),
        ] {
            let e = relaxation(&m, blocks, 1).unwrap_err();
            assert!(e.to_string().contains(why), "{blocks:?}: {e}");
        }
        let e = relaxation(&m, &[0, 1, 2], 10).unwrap_err();
        assert!(e.to_string().contains("10 decimal places"), "{e}");
    }

    #[test]
    fn the_solution_sends_each_block_where_the_lp_sends_most_of_it() {
        let m = pair("1");
        let s = Solution::new(&m, &[0, 1, 2], &x()).unwrap();
        // Block 3 is outside the LP: never mined, and sent to its most valuable destination, the dump.
        assert_eq!(s.destinations(), [0, 0, 1, 0]);
        assert_eq!(s.shares().share(3, 1).map(Qty::value), Some(0.0));
        assert_eq!(s.shares().share(1, 0).map(Qty::value), Some(0.5));
        assert_eq!(s.shares().medians(), [0, 0, 0, 1]);
        // Block 1 half to each: the lower destination.
        let mut tied = x();
        tied[9] = 0.5;
        tied[14] = 0.0;
        assert_eq!(
            Solution::new(&m, &[0, 1, 2], &tied).unwrap().destinations(),
            [0, 0, 1, 0]
        );
        // Block 1 sent mostly to the mill.
        tied[9] = 0.6;
        tied[8] = 0.4;
        assert_eq!(
            Solution::new(&m, &[0, 1, 2], &tied).unwrap().destinations(),
            [0, 1, 1, 0]
        );
    }

    #[test]
    fn the_solution_refuses_what_is_not_a_share_in_range() {
        let m = pair("1");
        for (x, why) in [
            (vec![0.0; 17], "17 values for the 18 columns"),
            ([vec![1.5], vec![0.0; 17]].concat(), "column 0 is 1.5"),
            ([vec![0.0; 17], vec![f64::NAN]].concat(), "column 17 is NaN"),
        ] {
            let e = Solution::new(&m, &[0, 1, 2], &x).unwrap_err();
            assert!(e.to_string().contains(why), "{e}");
        }
    }

    #[test]
    fn starts_and_the_incumbent_on_the_small_pair() {
        let m = pair("1");
        let s = Solution::new(&m, &[0, 1, 2], &x()).unwrap();
        let starts = starts(&m, &s).unwrap();
        assert_eq!(starts.len(), 6);
        for st in &starts {
            // Blocks 0 and 1 fill period 0's mining; the ore follows in period 1, to the mill. Block 3 has no rank.
            assert_eq!(st.schedule, [Some(0), Some(0), Some(1), None]);
            assert_eq!(st.destination, [0, 0, 1, 0]);
            let p = m.with_destinations(&st.destination).unwrap();
            assert!(check(&p, &st.schedule).unwrap().feasible());
        }
        let factors = discount_factors(m.discount_rate, RATE_SCALE, 2).unwrap();
        let i = incumbent(&m, &starts, &factors, 10).unwrap();
        assert_eq!(i.best, 0);
        let best = i.chosen().unwrap();
        // **Later**, in reverse Kahn order, sends waste block 1 to period 1 beside the ore, which has room for it.
        // Block 0 then finds period 1 full, and the cone of the ore with block 1 does not fit in period 0.
        assert_eq!(best.schedule, [Some(0), Some(1), Some(1), None]);
        assert_eq!(best.destination, [0, 0, 1, 0]);
        assert!(best.after > best.before);
        let e = incumbent(&m, &[], &factors, 10).unwrap_err();
        assert!(e.to_string().contains("no starts"), "{e}");
    }

    #[test]
    fn the_pcpsp_lagrangian_bound_of_the_small_pair_reaches_its_lp_optimum_by_hand() {
        let m = pair("1");
        let pit = [0, 1, 2];
        let f = discount_factors(m.discount_rate, RATE_SCALE, 2).unwrap();
        let (f0, f1) = (i128::from(f[0]), i128::from(f[1]));
        // Values at one place: blocks 0 and 1 dumped at −10, block 2 milled at 95. At zero prices the closure mines the
        // whole pit in period 0, one block over the mining limit.
        let v = lagrangian_value(&m, &pit, &f, &[vec![0, 0], vec![0, 0]]).unwrap();
        assert_eq!(
            (v.bound, v.shift, v.used.clone()),
            (75 * f0, 0, vec![vec![3, 0], vec![1, 0]])
        );
        assert_eq!(v.schedule, [Some(0), Some(0), Some(0), None]);
        assert_eq!(v.destination, [Some(0), Some(0), Some(1), None]);
        // The LP mines two thirds of each pit block in period 0 and the rest in period 1: 75·F1 + 50·(F0 − F1) =
        // 50·F0 + 25·F1. The best whole-block schedule, waste block 1 put off beside the ore, is −10·F0 + 85·F1. Mining
        // at 25·(F0 − F1) in period 0 makes the pit worth 75·F1 in either period, and the prices add 2 × 25·(F0 − F1).
        let lp = 50 * f0 + 25 * f1;
        let best = -10 * f0 + 85 * f1;
        assert!(best < lp);
        let mu = i64::try_from(25 * (f0 - f1)).unwrap();
        let at = |mining: [i64; 2], mill: [i64; 2]| {
            lagrangian_value(&m, &pit, &f, &[mining.to_vec(), mill.to_vec()])
                .unwrap()
                .bound
        };
        assert_eq!(at([mu, 0], [0, 0]), lp);
        for (mining, mill) in [
            ([mu / 2, 0], [0, 0]),
            ([2 * mu, 0], [0, 0]),
            ([mu, mu], [0, 0]),
            ([mu, 0], [mu, 0]),
            ([0, 0], [4 * mu, 0]),
        ] {
            let b = at(mining, mill);
            assert!(
                b >= lp,
                "prices {mining:?} {mill:?}: {b} below the LP's {lp}"
            );
        }

        let run = lagrangian_bound(&m, &pit, &f, best, 200).unwrap();
        println!(
            r#"{{"test":"pcpsp_lagrangian_small","bound":{},"lp":{lp},"steps":{},"prices":{:?},"over":{}}}"#,
            run.bound,
            run.history.len(),
            run.prices,
            (run.bound - lp) as f64 / lp as f64
        );
        assert_eq!(run.history[0], 75 * f0);
        assert!(run.history.iter().all(|&b| b >= lp), "{:?}", run.history);
        assert_eq!(Some(&run.bound), run.history.iter().min());
        assert!(
            (run.bound - lp) as f64 <= 1e-4 * lp as f64,
            "{} against {lp}",
            run.bound
        );
        assert_eq!(
            lagrangian_value(&m, &pit, &f, &run.prices).unwrap().bound,
            run.bound
        );
    }

    #[test]
    fn inactive_zero_price_blend_row_cannot_dampen_the_capacity_price_step() {
        let m = parse(
            r#"NAME: inactive-blend-credit
TYPE: PCPSP
NBLOCKS: 1
NPERIODS: 1
NDESTINATIONS: 2
NRESOURCE_SIDE_CONSTRAINTS: 2
NGENERAL_SIDE_CONSTRAINTS: 0
DISCOUNT_RATE: 0
RESOURCE_CONSTRAINT_LIMITS:
0 0 L 1
1 0 L 0
OBJECTIVE_FUNCTION:
0 0 10
RESOURCE_CONSTRAINT_COEFFICIENTS:
0 1 0 2
0 1 1 -1000000
EOF"#,
            "0 0\n",
            0,
            Rounding::Refuse,
            0,
        )
        .unwrap();
        let factors = discount_factors(0, 1, 1).unwrap();
        let factor = factors[0];
        // The profitable route consumes two units per block against one unit of
        // capacity. A half share reaches 5; a price of 5 per unit bounds it.
        // The blend credit is slack and its price starts at the lower bound.
        let optimum = 5 * i128::from(factor);
        let run = lagrangian_bound(&m, &[0], &factors, optimum, 2).unwrap();
        assert_eq!(run.history, [10 * i128::from(factor), optimum]);
        assert_eq!(run.prices, [vec![5 * factor], vec![0]]);
        assert_eq!(
            lagrangian_value(&m, &[0], &factors, &run.prices)
                .unwrap()
                .bound,
            optimum
        );
    }

    /// The best discounted value at `f` over every schedule of `m`, each block whole at one destination in one period
    /// or left out, found by trying them all. Requirements and limits are checked here, not by [`check`].
    fn best_by_enumeration(m: &PcpspModel, f: &[i64]) -> i128 {
        let (n, periods, dn) = (m.blocks(), m.periods(), m.destinations());
        let options = 1 + periods * dn;
        let mut best = i128::MIN;
        let mut at: Vec<Option<(usize, usize)>> = vec![None; n];
        for code in 0..options.pow(n as u32) {
            let mut c = code;
            for slot in &mut at {
                let k = c % options;
                c /= options;
                *slot = (k > 0).then(|| ((k - 1) / dn, (k - 1) % dn));
            }
            let required = (0..n).all(|b| {
                at[b].is_none_or(|(t, _)| {
                    m.requires(b)
                        .unwrap()
                        .iter()
                        .all(|&q| at[q as usize].is_some_and(|(tq, _)| tq <= t))
                })
            });
            let within = (0..m.resources()).all(|r| {
                (0..periods).all(|t| {
                    let used: i64 = (0..n)
                        .filter_map(|b| {
                            at[b]
                                .filter(|&(tb, _)| tb == t)
                                .map(|(_, d)| m.uses(r, b, d).unwrap())
                        })
                        .sum();
                    used <= m.limits(r).unwrap()[t]
                })
            });
            if required && within {
                let value: i128 = (0..n)
                    .filter_map(|b| {
                        at[b].map(|(t, d)| i128::from(m.value(b, d).unwrap()) * i128::from(f[t]))
                    })
                    .sum();
                best = best.max(value);
            }
        }
        best
    }

    #[test]
    fn every_pcpsp_lagrangian_step_bounds_the_best_schedule_found_by_enumeration() {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = |m: u64| {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            (z ^ (z >> 31)) % m
        };
        let (mut cases, mut tight, mut negative, mut single) = (0, 0, 0, 0);
        for case in 0..150 {
            let n = 2 + next(3) as usize;
            let periods = 1 + next(2) as usize;
            let dn = 1 + next(3) as usize;
            let resources = 1 + next(2) as usize;
            let with_negative = next(4) == 0;
            let mut text = format!(
                "NAME: e\nTYPE: PCPSP\nNBLOCKS: {n}\nNPERIODS: {periods}\nNDESTINATIONS: {dn}\nNRESOURCE_SIDE_CONSTRAINTS: {resources}\nNGENERAL_SIDE_CONSTRAINTS: 0\nDISCOUNT_RATE: 0.1\nRESOURCE_CONSTRAINT_LIMITS:\n"
            );
            for r in 0..resources {
                for t in 0..periods {
                    text += &format!("{r} {t} L {}\n", next(5));
                }
            }
            text += "OBJECTIVE_FUNCTION:\n";
            for b in 0..n {
                text += &b.to_string();
                for _ in 0..dn {
                    text += &format!(" {}", next(15) as i64 - 6);
                }
                text += "\n";
            }
            text += "RESOURCE_CONSTRAINT_COEFFICIENTS:\n";
            for b in 0..n {
                for d in 0..dn {
                    for r in 0..resources {
                        let q = if with_negative && next(3) == 0 {
                            -(1 + next(2) as i64)
                        } else {
                            next(4) as i64
                        };
                        if q != 0 {
                            text += &format!("{b} {d} {r} {q}\n");
                        }
                    }
                }
            }
            text += "EOF\n";
            let prec: String = (0..n)
                .map(|b| {
                    let required: Vec<usize> = (0..b).filter(|_| next(3) == 0).collect();
                    let list: String = required.iter().map(|q| format!(" {q}")).collect();
                    format!("{b} {}{list}\n", required.len())
                })
                .collect();
            let m = parse(&text, &prec, 0, Rounding::Refuse, 0).unwrap();
            let f = discount_factors(m.discount_rate, RATE_SCALE, periods).unwrap();
            let opt = best_by_enumeration(&m, &f);
            let s = scope(&m).unwrap();
            let all: Vec<usize> = (0..n).collect();
            for blocks in [&s.blocks, &all] {
                let run = lagrangian_bound(&m, blocks, &f, opt, 40).unwrap();
                assert!(
                    run.history.iter().all(|&b| b >= opt),
                    "case {case} over {blocks:?}: {:?} below {opt}",
                    run.history
                );
                assert_eq!(Some(&run.bound), run.history.iter().min());
                tight += usize::from(run.bound == opt);
            }
            // With one destination the model is a ScheduleProblem, and the bound is CPIT's at any prices.
            if dn == 1 {
                let p = m.with_destinations(&vec![0; n]).unwrap();
                let some: Vec<Vec<i64>> = (0..resources)
                    .map(|_| (0..periods).map(|_| next(8) as i64 * (f[0] / 4)).collect())
                    .collect();
                for prices in [vec![vec![0; periods]; resources], some] {
                    assert_eq!(
                        lagrangian_value(&m, &all, &f, &prices).unwrap(),
                        crate::toposort::lp::lagrangian_value(&p, &f, &prices).unwrap(),
                        "case {case} at {prices:?}"
                    );
                }
                single += 1;
            }
            cases += 1;
            negative += usize::from(s.whole);
        }
        println!(
            r#"{{"test":"pcpsp_lagrangian_enumeration","cases":{cases},"runs":{},"bound_equals_best":{tight},"negative_uses":{negative},"one_destination":{single}}}"#,
            2 * cases
        );
        assert!(negative > 0 && single > 0, "{negative} {single}");
    }

    #[test]
    fn reduced_pit_bounds_require_nonnegative_nonincreasing_factors() {
        // The static pit excludes both blocks: waste costs 10 and its ore earns 9.
        // With increasing factors, mining waste first and ore later instead earns
        // -10 * 1 + 9 * 2 = 8. A negative factor makes the waste itself profitable.
        let m = parse(
            "NAME: scope-domain\nTYPE: PCPSP\nNBLOCKS: 2\nNPERIODS: 2\nNDESTINATIONS: 1\nNRESOURCE_SIDE_CONSTRAINTS: 1\nNGENERAL_SIDE_CONSTRAINTS: 0\nDISCOUNT_RATE: 0\nRESOURCE_CONSTRAINT_LIMITS:\n0 0 L 1\n0 1 L 1\nOBJECTIVE_FUNCTION:\n0 -10\n1 9\nRESOURCE_CONSTRAINT_COEFFICIENTS:\n0 0 0 1\n1 0 0 1\nEOF\n",
            "0 0\n1 1 0\n",
            0,
            Rounding::Refuse,
            0,
        )
        .unwrap();
        let reduced = scope(&m).unwrap();
        assert!(reduced.blocks.is_empty());
        assert_eq!(reduced.pit_value, 0);
        let all = [0, 1];
        let prices = [vec![0, 0]];
        let cpit = m.with_destinations(&[0, 0]).unwrap();
        for (f, optimum) in [([1, 2], 8), ([-1, -2], 20), ([-2, -1], 20)] {
            assert_eq!(best_by_enumeration(&m, &f), optimum);
            for error in [
                lagrangian_value(&m, &reduced.blocks, &f, &prices).unwrap_err(),
                lagrangian_bound(&m, &reduced.blocks, &f, optimum, 20).unwrap_err(),
            ] {
                assert!(
                    error.to_string().contains("non-negative, non-increasing"),
                    "{error}"
                );
            }
            // No pit reduction is used on the complete model, so weak duality
            // still applies for arbitrary factors and matches the CPIT kernel.
            let full = lagrangian_value(&m, &all, &f, &prices).unwrap();
            assert_eq!(full.bound, optimum);
            assert_eq!(
                full,
                crate::toposort::lp::lagrangian_value(&cpit, &f, &prices).unwrap()
            );
            let run = lagrangian_bound(&m, &all, &f, optimum, 20).unwrap();
            assert_eq!(run.bound, optimum);
            assert!(run.history.iter().all(|&bound| bound >= optimum));
        }
        for f in [[0, 0], [1, 1], [2, 1], [2, 0]] {
            let optimum = best_by_enumeration(&m, &f);
            let value = lagrangian_value(&m, &reduced.blocks, &f, &prices).unwrap();
            assert_eq!(value.bound, optimum);
            assert_eq!(
                lagrangian_bound(&m, &reduced.blocks, &f, optimum, 20)
                    .unwrap()
                    .bound,
                optimum
            );
        }
    }

    #[test]
    fn the_pcpsp_lagrangian_bound_refuses_wrong_blocks_factors_prices_and_steps() {
        let m = pair("1");
        let f = discount_factors(m.discount_rate, RATE_SCALE, 2).unwrap();
        let zero = [vec![0, 0], vec![0, 0]];
        let pit = [0, 1, 2];
        for (e, why) in [
            (
                lagrangian_value(&m, &[2], &f, &zero).unwrap_err(),
                "block 2 requires block 0, which is not among the bound's blocks",
            ),
            (
                lagrangian_value(&m, &[1, 0], &f, &zero).unwrap_err(),
                "not in increasing order",
            ),
            (
                lagrangian_value(&m, &[0, 4], &f, &zero).unwrap_err(),
                "not in increasing order",
            ),
            (
                lagrangian_value(&m, &pit, &f[..1], &zero).unwrap_err(),
                "1 discount factors for 2 periods",
            ),
            (
                lagrangian_value(&m, &pit, &f, &zero[..1]).unwrap_err(),
                "2 rows of 2 non-negative prices",
            ),
            (
                lagrangian_value(&m, &pit, &f, &[vec![0, 0], vec![0, -1]]).unwrap_err(),
                "non-negative prices",
            ),
            (
                lagrangian_bound(&m, &pit, &f, 0, 0).unwrap_err(),
                "at least one step",
            ),
            (
                lagrangian_bound(&m, &[2], &f, 0, 5).unwrap_err(),
                "which is not among the bound's blocks",
            ),
        ] {
            assert!(e.to_string().contains(why), "{e}");
        }
    }
}
