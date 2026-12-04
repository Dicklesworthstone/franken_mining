//! Exact joint mining-period/two-route moves and bounded fractional insertions.
//! Determinism: BitwisePortable
//!
//! For one block, a destination pair and a proposed period, every signed
//! resource row bounds one integer route fraction. Their intersection gives
//! the best feasible point on the declared decimal grid without an LP solve.
//! Other blocks retain their periods and routes. This bounded neighborhood
//! can cross a period move that is infeasible at the original route fractions;
//! it does not certify the full joint scheduling optimum. A separate insertion
//! pass admits previously unmined blocks while preserving every existing assignment.

use std::collections::BTreeSet;

use fmine_evidence::Refusal;

use super::super::{PcpspModel, candidate};
use crate::toposort::refuse;

/// Shared bound on precedence scans, period scans and destination-pair rows.
pub const WORK: usize = 262_144;

/// At most this many intervals between sampled third-route shares.
const THIRD_SHARE_INTERVALS: i128 = 100;

/// Optional geometry remains bounded independently of the legacy share samples.
const THIRD_VERTEX_PAIRS: usize = 256;

/// Exact objective numerators and actual work for the joint neighborhood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JointSearch {
    pub before: i128,
    pub after: i128,
    pub rounds: usize,
    pub moves: usize,
    /// Accepted moves that change the mining period.
    pub period_moves: usize,
    /// Accepted moves that change one or more destination fractions.
    pub route_moves: usize,
    pub trials: usize,
    pub work: usize,
    pub work_exhausted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Improvement {
    pub schedule: candidate::SplitSchedule,
    pub checked: candidate::SplitCheck,
    pub search: JointSearch,
}

/// Exact objective numerators and bounded work for adding previously unmined
/// blocks. Existing periods and destination fractions never change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertionSearch {
    pub before: i128,
    pub after: i128,
    pub rounds: usize,
    pub insertions: usize,
    pub three_destination_insertions: usize,
    pub maximum_destinations_per_inserted_block: usize,
    pub trials: usize,
    pub work: usize,
    pub work_exhausted: bool,
}

impl InsertionSearch {
    fn charge(&mut self, budget: usize, amount: usize) -> bool {
        if amount > budget - self.work {
            self.work_exhausted = true;
            return false;
        }
        self.work += amount;
        true
    }
}

/// A checked extension of the original mining set, including the original
/// unchanged when no strictly profitable feasible insertion is found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inserted {
    pub schedule: candidate::SplitSchedule,
    pub checked: candidate::SplitCheck,
    pub search: InsertionSearch,
}

struct Block {
    id: usize,
    routes: Vec<(u32, i64)>,
    value: i128,
    uses: Vec<i128>,
}

struct Move {
    period: usize,
    routes: Vec<(u32, i64)>,
    value: i128,
    uses: Vec<i128>,
    gain: i128,
}

fn bad(detail: &str) -> Refusal {
    refuse(format!("joint period/routes: {detail}"))
}

fn overflow() -> Refusal {
    bad("exact objective or resource arithmetic overflows i128")
}

fn charge(search: &mut JointSearch, budget: usize, work: usize) -> bool {
    if work > budget - search.work {
        search.work_exhausted = true;
        return false;
    }
    search.work += work;
    true
}

fn restrict_fraction(
    lo: &mut i128,
    hi: &mut i128,
    slope: i128,
    rhs: i128,
) -> Result<bool, Refusal> {
    if slope == 0 {
        return Ok(rhs >= 0);
    }
    // Euclidean division floors for a positive divisor and ceils for a
    // negative divisor, exactly the respective inclusive bounds.
    let end = rhs.checked_div_euclid(slope).ok_or_else(overflow)?;
    if slope > 0 {
        *hi = (*hi).min(end);
    } else {
        *lo = (*lo).max(end);
    }
    Ok(lo <= hi)
}

/// Best feasible integer share of `right` when the remaining share goes to
/// `left`. Negative row slopes impose lower bounds; positive slopes impose
/// upper bounds. Endpoints remain inclusive and are never rounded outside.
fn fraction(
    model: &PcpspModel,
    block: usize,
    left: usize,
    right: usize,
    room: &[i128],
    scale: i128,
    minimum_each: i128,
) -> Result<Option<i128>, Refusal> {
    let (mut lo, mut hi) = (minimum_each, scale - minimum_each);
    let start = block * model.destinations();
    for (row, &room) in model.uses.iter().zip(room) {
        let base = i128::from(row[start + left]);
        let slope = i128::from(row[start + right]) - base;
        let rhs = room
            .checked_sub(base.checked_mul(scale).ok_or_else(overflow)?)
            .ok_or_else(overflow)?;
        if !restrict_fraction(&mut lo, &mut hi, slope, rhs)? {
            return Ok(None);
        }
    }
    Ok(Some(
        if model.values[start + right] > model.values[start + left] {
            hi
        } else {
            lo
        },
    ))
}

/// Improve one mined block's period and routing together, keeping the mined
/// set unchanged. Every destination pair (including one whole destination) is
/// considered in ID order. The first pair/period of equal value is retained;
/// an equal-value proposal never replaces the input. The two fractions sum to
/// exactly one at the original scale. Existing allocations with more than two
/// destinations are retained unless a tested pair strictly improves them.
///
/// Both affected periods retain every signed resource limit, and all incoming
/// and outgoing mining precedences remain satisfied. After a successful round,
/// the next round can exploit the capacity it freed. At most [`WORK`] work
/// units and 1,000 rounds run; exhaustion returns the checked incumbent. No
/// block insertion, pair of moving blocks, temporary loss or infeasibility,
/// or three-or-more-route optimization is attempted.
///
/// # Errors
/// Invalid or infeasible starts, invalid factors, more than 1,000 rounds,
/// arithmetic overflow or failed independent final verification refuse.
pub fn improve(
    model: &PcpspModel,
    original: &candidate::SplitSchedule,
    factors: &[i64],
    rounds: usize,
) -> Result<Improvement, Refusal> {
    improve_bounded(model, original, factors, rounds, WORK)
}

fn improve_bounded(
    model: &PcpspModel,
    original: &candidate::SplitSchedule,
    factors: &[i64],
    rounds: usize,
    budget: usize,
) -> Result<Improvement, Refusal> {
    if rounds > 1_000 {
        return Err(bad("rounds must be 0..=1000"));
    }
    let checked = candidate::check(model, original)?;
    if !checked.feasible() {
        return Err(bad("starting schedule is infeasible"));
    }
    let before = checked.discounted_value(factors)?;
    let mut search = JointSearch {
        before,
        after: before,
        rounds: 0,
        moves: 0,
        period_moves: 0,
        route_moves: 0,
        trials: 0,
        work: 0,
        work_exhausted: false,
    };
    if rounds == 0 || original.assignments().is_empty() {
        return Ok(Improvement {
            schedule: original.clone(),
            checked,
            search,
        });
    }
    let scale = i128::from(original.scale());
    let mut periods = vec![None; model.blocks()];
    let mut blocks: Vec<Block> = Vec::new();
    for a in original.assignments() {
        let b = a.block as usize;
        periods[b] = Some(a.period as usize);
        if blocks.last().is_none_or(|block| block.id != b) {
            blocks.push(Block {
                id: b,
                routes: Vec::new(),
                value: 0,
                uses: vec![0; model.resources()],
            });
        }
        let at = b * model.destinations() + a.destination as usize;
        let last = blocks.len() - 1;
        let block = &mut blocks[last];
        block.routes.push((a.destination, a.fraction));
        block.value = block
            .value
            .checked_add(i128::from(model.values[at]) * i128::from(a.fraction))
            .ok_or_else(overflow)?;
        for (used, row) in block.uses.iter_mut().zip(&model.uses) {
            *used = used
                .checked_add(i128::from(row[at]) * i128::from(a.fraction))
                .ok_or_else(overflow)?;
        }
    }
    let mut dependants = vec![Vec::new(); model.blocks()];
    for block in &blocks {
        for &required in &model.requires[block.id] {
            dependants[required as usize].push(block.id);
        }
    }
    let mut used = checked.used.clone();
    'rounds: for _ in 0..rounds {
        search.rounds += 1;
        let mut changed = false;
        for block in &mut blocks {
            let b = block.id;
            let scan = 1_usize
                .saturating_add(model.requires[b].len())
                .saturating_add(dependants[b].len())
                .saturating_add(model.resources());
            if !charge(&mut search, budget, scan) {
                break 'rounds;
            }
            let from = periods[b].ok_or_else(|| bad("mined block lost its period"))?;
            let old_value = block
                .value
                .checked_mul(i128::from(factors[from]))
                .ok_or_else(overflow)?;
            let (mut first, mut last) = (0, model.periods() - 1);
            for &required in &model.requires[b] {
                if required as usize != b {
                    first = first.max(
                        periods[required as usize]
                            .ok_or_else(|| bad("mined predecessor lost its period"))?,
                    );
                }
            }
            for &dependent in &dependants[b] {
                if dependent != b {
                    last = last.min(
                        periods[dependent].ok_or_else(|| bad("mined dependant lost its period"))?,
                    );
                }
            }
            let mut vacated_ok = true;
            for (r, &amount) in block.uses.iter().enumerate() {
                if used[r][from].checked_sub(amount).ok_or_else(overflow)?
                    > i128::from(model.limits[r][from]) * scale
                {
                    vacated_ok = false;
                }
            }
            let mut best: Option<Move> = None;
            'periods: for (to, &factor) in factors.iter().enumerate().take(last + 1).skip(first) {
                if !charge(&mut search, budget, model.resources().saturating_add(1)) {
                    break;
                }
                if to != from && !vacated_ok {
                    continue;
                }
                let room = model
                    .limits
                    .iter()
                    .enumerate()
                    .map(|(r, limits)| {
                        let other = if to == from {
                            used[r][to]
                                .checked_sub(block.uses[r])
                                .ok_or_else(overflow)?
                        } else {
                            used[r][to]
                        };
                        (i128::from(limits[to]) * scale)
                            .checked_sub(other)
                            .ok_or_else(overflow)
                    })
                    .collect::<Result<Vec<_>, Refusal>>()?;
                let at = b * model.destinations();
                for left in 0..model.destinations() {
                    for right in left..model.destinations() {
                        if !charge(&mut search, budget, model.resources().saturating_add(1)) {
                            break 'periods;
                        }
                        search.trials += 1;
                        let Some(x) = fraction(model, b, left, right, &room, scale, 0)? else {
                            continue;
                        };
                        let value = (i128::from(model.values[at + left]) * (scale - x))
                            .checked_add(i128::from(model.values[at + right]) * x)
                            .ok_or_else(overflow)?;
                        let gain = value
                            .checked_mul(i128::from(factor))
                            .and_then(|v| v.checked_sub(old_value))
                            .ok_or_else(overflow)?;
                        if gain <= best.as_ref().map_or(0, |m| m.gain) {
                            continue;
                        }
                        let mut routes = Vec::with_capacity(2);
                        for (d, q) in [(left, scale - x), (right, x)] {
                            if q > 0 {
                                routes.push((d as u32, i64::try_from(q).map_err(|_| overflow())?));
                            }
                        }
                        let uses = model
                            .uses
                            .iter()
                            .map(|row| {
                                (i128::from(row[at + left]) * (scale - x))
                                    .checked_add(i128::from(row[at + right]) * x)
                                    .ok_or_else(overflow)
                            })
                            .collect::<Result<Vec<_>, Refusal>>()?;
                        best = Some(Move {
                            period: to,
                            routes,
                            value,
                            uses,
                            gain,
                        });
                    }
                }
            }
            if let Some(next) = best {
                for (r, row) in used.iter_mut().enumerate() {
                    row[from] = row[from].checked_sub(block.uses[r]).ok_or_else(overflow)?;
                    row[next.period] = row[next.period]
                        .checked_add(next.uses[r])
                        .ok_or_else(overflow)?;
                }
                search.after = search.after.checked_add(next.gain).ok_or_else(overflow)?;
                search.moves += 1;
                search.period_moves += usize::from(next.period != from);
                search.route_moves += usize::from(next.routes != block.routes);
                periods[b] = Some(next.period);
                block.routes = next.routes;
                block.value = next.value;
                block.uses = next.uses;
                changed = true;
            }
            if search.work_exhausted {
                break 'rounds;
            }
        }
        if !changed {
            break;
        }
    }
    let mut assignments = Vec::new();
    for block in &blocks {
        let period = periods[block.id].ok_or_else(|| bad("output block lost its period"))?;
        for &(destination, fraction) in &block.routes {
            assignments.push(candidate::DestinationShare {
                block: block.id as u32,
                destination,
                period: period as u32,
                fraction,
            });
        }
    }
    let schedule = candidate::SplitSchedule::new(model, assignments, original.share_decimals())?;
    let checked = candidate::check(model, &schedule)?;
    if !checked.feasible()
        || checked.used != used
        || checked.discounted_value(factors)? != search.after
        || search.after < search.before
    {
        return Err(bad("independent feasibility or value recomputation failed"));
    }
    Ok(Improvement {
        schedule,
        checked,
        search,
    })
}

/// Add profitable unmined blocks, including blocks feasible only when split
/// among three destinations. Every new block is mined completely in one period;
/// its fractions sum to exactly one on the original decimal grid.
/// Existing assignments remain unchanged, including any larger splits.
///
/// Blocks are visited in ID order. All required blocks must already be mined
/// by the proposed period (a self arc is harmless). Every period and destination
/// pair is considered in ID order, and only a strict positive exact gain is
/// retained. Equal gains keep the first proposal. If pair insertion stalls,
/// the same round tries three destinations. It first proposes adjacent grid
/// shares at up to 256 intersections of distinct resource/positivity boundaries,
/// then samples the last destination's necessary share interval at up to 101
/// grid points (including endpoints). The other two shares are optimized exactly
/// for every proposal; no rounded intersection is accepted without checking all
/// rows. Optional intersections whose arithmetic cannot fit i128 are skipped.
/// The legacy sample work is reserved before geometric proposals, and these
/// bounded proposals do not solve the entire two-dimensional integer problem.
/// Later rounds may revisit blocks unlocked by an earlier insertion.
/// Nontrivial precedence cycles, loss-making prerequisites and coordinated
/// block insertion are outside this neighborhood.
///
/// Every signed resource limit remains feasible after each insertion. At most
/// [`WORK`] block scans, precedence scans, period scans and destination-pair
/// row units, and at most 1,000 rounds, are used. Exhaustion retains all complete
/// checked gains. This bounded neighborhood supplies no optimality claim.
///
/// # Errors
/// Invalid or infeasible starts, invalid factors, more than 1,000 rounds,
/// arithmetic overflow or failed independent final verification refuse.
pub fn insert(
    model: &PcpspModel,
    original: &candidate::SplitSchedule,
    factors: &[i64],
    rounds: usize,
) -> Result<Inserted, Refusal> {
    insert_bounded(model, original, factors, rounds, WORK)
}

fn reduced_boundary(row: [i128; 3]) -> [i128; 3] {
    let mut divisor = 0_u128;
    for coordinate in row {
        let mut other = coordinate.unsigned_abs();
        while other != 0 {
            let remainder = divisor % other;
            divisor = other;
            other = remainder;
        }
    }
    match i128::try_from(divisor) {
        Ok(divisor) if divisor > 1 => row.map(|coordinate| coordinate / divisor),
        _ => row,
    }
}

/// For a*y+b*z=c and d*y+e*z=f, propose floor/ceil of z on the integer share
/// grid. These are hints only: parallel lines and unrepresentable intermediate
/// products yield no proposal, leaving the checked sampled fallback available.
fn intersection_shares(first: [i128; 3], second: [i128; 3]) -> Option<[i128; 2]> {
    let [a, b, c] = reduced_boundary(first);
    let [d, e, f] = reduced_boundary(second);
    let mut denominator = a.checked_mul(e)?.checked_sub(d.checked_mul(b)?)?;
    let mut numerator = a.checked_mul(f)?.checked_sub(d.checked_mul(c)?)?;
    if denominator < 0 {
        denominator = denominator.checked_neg()?;
        numerator = numerator.checked_neg()?;
    }
    let lower = numerator.checked_div_euclid(denominator)?;
    let upper = if numerator.checked_rem_euclid(denominator)? == 0 {
        lower
    } else {
        lower.checked_add(1)?
    };
    Some([lower, upper])
}

fn three_destination_trials(
    model: &PcpspModel,
    block: usize,
    room: &[i128],
    scale: i128,
    search: &mut InsertionSearch,
    budget: usize,
    mut consider: impl FnMut(&[(usize, i128)]) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    let start = block * model.destinations();
    let mut pair_room = vec![0; room.len()];
    for left in 0..model.destinations() {
        for right in left + 1..model.destinations() {
            'third: for third in right + 1..model.destinations() {
                if !search.charge(budget, room.len() + 1) {
                    return Ok(());
                }
                let (mut lo, mut hi) = (1, scale - 2);
                for (row, &room) in model.uses.iter().zip(room) {
                    // Even assigning the remaining share entirely to the
                    // cheaper route in this row must leave the row feasible.
                    let base = i128::from(row[start + left].min(row[start + right]));
                    let slope = i128::from(row[start + third]) - base;
                    let rhs = room.checked_sub(base * scale).ok_or_else(overflow)?;
                    if !restrict_fraction(&mut lo, &mut hi, slope, rhs)? {
                        continue 'third;
                    }
                }
                let steps = (hi - lo).min(THIRD_SHARE_INTERVALS);
                let trial_work = 3 * room.len() + 1;
                // Optional geometry cannot spend the work needed by the original
                // sampler. A private limit never marks global work exhaustion.
                let sample_work = (steps as usize + 1).saturating_mul(trial_work);
                let geometry_budget = budget.saturating_sub(sample_work);
                let mut proposals = BTreeSet::new();
                let setup_work = room.len().saturating_add(3);
                if setup_work <= geometry_budget.saturating_sub(search.work) {
                    if !search.charge(budget, setup_work) {
                        return Ok(());
                    }
                    let mut boundaries = Vec::with_capacity(room.len() + 3);
                    let mut distinct = BTreeSet::new();
                    for (row, &room) in model.uses.iter().zip(room) {
                        let base = i128::from(row[start + left]);
                        if let Some(rhs) = base.checked_mul(scale).and_then(|v| room.checked_sub(v))
                        {
                            let boundary = reduced_boundary([
                                i128::from(row[start + right]) - base,
                                i128::from(row[start + third]) - base,
                                rhs,
                            ]);
                            if distinct.insert(boundary) {
                                boundaries.push(boundary);
                            }
                        }
                    }
                    for boundary in [[-1, 0, -1], [0, -1, -1], [1, 1, scale - 1]] {
                        if distinct.insert(boundary) {
                            boundaries.push(boundary);
                        }
                    }
                    let mut pairs = 0;
                    'vertices: for (i, &first) in boundaries.iter().enumerate() {
                        for &second in &boundaries[i + 1..] {
                            if pairs == THIRD_VERTEX_PAIRS || search.work >= geometry_budget {
                                break 'vertices;
                            }
                            if !search.charge(budget, 1) {
                                return Ok(());
                            }
                            pairs += 1;
                            if let Some(shares) = intersection_shares(first, second) {
                                proposals
                                    .extend(shares.into_iter().filter(|&z| lo <= z && z <= hi));
                            }
                        }
                    }
                }
                let mut tried = BTreeSet::new();
                let mut try_share = |z, search: &mut InsertionSearch| -> Result<bool, Refusal> {
                    if !tried.insert(z) {
                        return Ok(true);
                    }
                    if !search.charge(budget, trial_work) {
                        return Ok(false);
                    }
                    search.trials += 1;
                    for ((out, &room), row) in pair_room.iter_mut().zip(room).zip(&model.uses) {
                        *out = room
                            .checked_sub(i128::from(row[start + third]) * z)
                            .ok_or_else(overflow)?;
                    }
                    if let Some(x) = fraction(model, block, left, right, &pair_room, scale - z, 1)?
                    {
                        consider(&[(left, scale - z - x), (right, x), (third, z)])?;
                    }
                    Ok(true)
                };
                for z in proposals {
                    if trial_work > geometry_budget.saturating_sub(search.work) {
                        break;
                    }
                    if !try_share(z, search)? {
                        return Ok(());
                    }
                }
                for step in 0..=steps {
                    let z = lo + (hi - lo) * step / steps.max(1);
                    if !try_share(z, search)? {
                        return Ok(());
                    }
                }
            }
        }
    }
    Ok(())
}

fn insert_bounded(
    model: &PcpspModel,
    original: &candidate::SplitSchedule,
    factors: &[i64],
    rounds: usize,
    budget: usize,
) -> Result<Inserted, Refusal> {
    if rounds > 1_000 {
        return Err(bad("insertion rounds must be 0..=1000"));
    }
    let checked = candidate::check(model, original)?;
    if !checked.feasible() {
        return Err(bad("insertion starting schedule is infeasible"));
    }
    let before = checked.discounted_value(factors)?;
    let scale = i128::from(original.scale());
    let max_destinations = if scale == 1 {
        1
    } else {
        model.destinations().min(3)
    };
    let mut search = InsertionSearch {
        before,
        after: before,
        rounds: 0,
        insertions: 0,
        three_destination_insertions: 0,
        maximum_destinations_per_inserted_block: max_destinations,
        trials: 0,
        work: 0,
        work_exhausted: false,
    };
    if rounds == 0 || checked.mined == model.blocks() {
        return Ok(Inserted {
            schedule: original.clone(),
            checked,
            search,
        });
    }
    let original_mined = checked.mined;
    let mut periods = vec![None; model.blocks()];
    let mut assignments = original.assignments().to_vec();
    for a in &assignments {
        periods[a.block as usize] = Some(a.period as usize);
    }
    let mut used = checked.used;
    let mut try_three = false;
    'rounds: while search.rounds < rounds || try_three {
        search.rounds += usize::from(!try_three);
        let mut changed = false;
        for b in 0..model.blocks() {
            if !search.charge(budget, 1) {
                break 'rounds;
            }
            if periods[b].is_some() {
                continue;
            }
            if !search.charge(budget, model.requires[b].len()) {
                break 'rounds;
            }
            let mut first = 0;
            let mut ready = true;
            for &required in &model.requires[b] {
                if required as usize == b {
                    continue;
                }
                if let Some(period) = periods[required as usize] {
                    first = first.max(period);
                } else {
                    ready = false;
                    break;
                }
            }
            if !ready {
                continue;
            }
            let mut best: Option<Move> = None;
            'periods: for (to, &factor) in factors.iter().enumerate().skip(first) {
                if !search.charge(budget, model.resources().saturating_add(1)) {
                    break;
                }
                let room = model
                    .limits
                    .iter()
                    .enumerate()
                    .map(|(r, limits)| {
                        (i128::from(limits[to]) * scale)
                            .checked_sub(used[r][to])
                            .ok_or_else(overflow)
                    })
                    .collect::<Result<Vec<_>, Refusal>>()?;
                let at = b * model.destinations();
                let mut consider = |allocation: &[(usize, i128)]| -> Result<(), Refusal> {
                    let weighted = |row: &[i64]| {
                        allocation.iter().try_fold(0_i128, |total, &(d, q)| {
                            total
                                .checked_add(i128::from(row[at + d]) * q)
                                .ok_or_else(overflow)
                        })
                    };
                    let value = weighted(&model.values)?;
                    let gain = value.checked_mul(i128::from(factor)).ok_or_else(overflow)?;
                    if gain > best.as_ref().map_or(0, |m| m.gain) {
                        let routes = allocation
                            .iter()
                            .filter(|&&(_, q)| q > 0)
                            .map(|&(d, q)| {
                                Ok((d as u32, i64::try_from(q).map_err(|_| overflow())?))
                            })
                            .collect::<Result<_, Refusal>>()?;
                        let uses = model
                            .uses
                            .iter()
                            .map(|row| weighted(row))
                            .collect::<Result<_, _>>()?;
                        best = Some(Move {
                            period: to,
                            routes,
                            value,
                            uses,
                            gain,
                        });
                    }
                    Ok(())
                };
                if try_three {
                    three_destination_trials(
                        model,
                        b,
                        &room,
                        scale,
                        &mut search,
                        budget,
                        consider,
                    )?;
                    if search.work_exhausted {
                        break 'periods;
                    }
                } else {
                    for left in 0..model.destinations() {
                        for right in left..model.destinations() {
                            if !search.charge(budget, model.resources().saturating_add(1)) {
                                break 'periods;
                            }
                            search.trials += 1;
                            if let Some(x) = fraction(model, b, left, right, &room, scale, 0)? {
                                consider(&[(left, scale - x), (right, x)])?;
                            }
                        }
                    }
                }
            }
            if let Some(next) = best {
                for (r, row) in used.iter_mut().enumerate() {
                    row[next.period] = row[next.period]
                        .checked_add(next.uses[r])
                        .ok_or_else(overflow)?;
                }
                search.after = search.after.checked_add(next.gain).ok_or_else(overflow)?;
                search.insertions += 1;
                search.three_destination_insertions += usize::from(next.routes.len() == 3);
                periods[b] = Some(next.period);
                for (destination, fraction) in next.routes {
                    assignments.push(candidate::DestinationShare {
                        block: b as u32,
                        destination,
                        period: next.period as u32,
                        fraction,
                    });
                }
                changed = true;
                if original_mined + search.insertions == model.blocks() {
                    break 'rounds;
                }
            }
            if search.work_exhausted {
                break 'rounds;
            }
        }
        if changed {
            try_three = false;
        } else if !try_three && max_destinations == 3 {
            try_three = true;
        } else {
            break;
        }
    }
    let schedule = candidate::SplitSchedule::new(model, assignments, original.share_decimals())?;
    let checked = candidate::check(model, &schedule)?;
    if !checked.feasible()
        || checked.used != used
        || checked.mined != original_mined + search.insertions
        || checked.discounted_value(factors)? != search.after
        || search.after < search.before
    {
        return Err(bad(
            "independent insertion feasibility or value recomputation failed",
        ));
    }
    Ok(Inserted {
        schedule,
        checked,
        search,
    })
}

#[cfg(test)]
mod tests;
