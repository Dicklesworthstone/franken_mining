//! Determinism: Exact
//! Prospective coverage of simultaneous critical seats under shared absence scenarios (NS-19).
//! Times are whole UTC minutes. A pool is a disjoint group with identical role eligibility
//! and duty limits on one shift. The upstream roster must account for rest across shifts.

use super::domain_err;
use fmine_evidence::{Refusal, RefusalCode};

/// Frozen before approval. Role numbers are positions in each shift's demand vector.
#[derive(Clone, Debug)]
pub struct Plan {
    pub registered_at: u64,
    pub decision_at: u64,
    pub max_age: u64,
    pub max_minutes: u64,
    pub min_rest: u64,
    pub max_nights: u64,
    pub shifts: Vec<Shift>,
}

#[derive(Clone, Debug)]
pub struct Shift {
    pub start: u64,
    pub end: u64,
    pub required: Vec<u64>,
}

#[derive(Clone, Debug)]
pub struct Availability {
    pub observed_at: u64,
    pub as_of: u64,
    /// Positive integer masses. Column i describes the same event in every pool and shift.
    pub weights: Vec<u64>,
    pub pools: Vec<Pool>,
}

#[derive(Clone, Debug)]
pub struct Pool {
    pub start: u64,
    pub count: u64,
    pub rest: u64,
    pub nights: u64,
    /// Exclusive expiry of the earlier of appointment and ticket, zero if ineligible.
    pub expires: Vec<u64>,
    /// Available headcount by scenario, never a separate count for each qualification.
    pub available: Vec<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Warning {
    pub start: u64,
    pub short_even_if_all_present: u64,
    pub excluded_by_hours: u64,
    pub no_valid_role: u64,
    pub worst_missing: u64,
    /// One joint bottleneck in a worst scenario. One-based role numbers.
    pub bottleneck: Vec<usize>,
    pub short_weight: u64,
    /// Each entry tests its role alone. Joint contention can still leave seats open.
    pub isolated_short_weight: Vec<u64>,
    /// Weight of scenarios fully repaired by ONE extra eligible seat of this role.
    pub relief_weight: Vec<u64>,
    pub missing_by_scenario: Vec<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Review {
    pub shifts: Vec<Warning>,
    pub any_short_weight: u64,
    pub total_weight: u64,
}

struct Gap {
    missing: u64,
    witness: usize,
    relief: usize,
}

// Hall's deficiency for role subsets. All seats of a role have the same neighbours,
// so a worst subset can include every seat of each of its roles. An extra specialist
// reduces the gap exactly when its role belongs to EVERY maximally deficient subset.
fn gap(demand: &[u64], supply: &[(usize, u64)], mut isolated: impl FnMut(usize)) -> Gap {
    let mut result = Gap {
        missing: 0,
        witness: 0,
        relief: 0,
    };
    for (mask, &needed) in demand.iter().enumerate().skip(1) {
        let available: u64 = supply
            .iter()
            .filter(|(roles, _)| mask & roles != 0)
            .map(|(_, count)| count)
            .sum();
        let missing = needed.saturating_sub(available);
        if missing > 0 && mask.is_power_of_two() {
            isolated(mask.trailing_zeros() as usize);
        }
        if missing > result.missing {
            result = Gap {
                missing,
                witness: mask,
                relief: mask,
            };
        } else if missing == result.missing {
            result.relief &= mask;
        }
    }
    result
}

fn missing_evidence() -> Refusal {
    Refusal::new(
        RefusalCode::NotObservable202,
        "missing or stale aggregate shift evidence",
    )
}

/// Compare a frozen denominator with exactly one complete set of joint scenarios.
/// No calibration is inferred from a submitted vector of weights.
pub fn review(plan: &Plan, data: &Availability) -> Result<Review, Refusal> {
    if plan.registered_at > data.as_of
        || data.as_of >= plan.decision_at
        || data.observed_at > data.as_of
    {
        return Err(Refusal::new(
            RefusalCode::LateRegistration206,
            "require observation and registration by cutoff before decision",
        ));
    }
    if plan.shifts.is_empty()
        || data.weights.is_empty()
        || data.as_of - data.observed_at > plan.max_age
    {
        return Err(missing_evidence());
    }
    if plan.shifts.len() > 256
        || data.pools.len() > 4096
        || data.weights.len() > 1024
        || data.weights.contains(&0)
        || plan.max_minutes == 0
    {
        return Err(domain_err(
            "invalid shift, pool, joint scenario or hours limits",
        ));
    }
    let total_weight = data
        .weights
        .iter()
        .try_fold(0u64, |a, b| a.checked_add(*b))
        .ok_or_else(|| domain_err("joint weight overflow"))?;
    let mut any = vec![false; data.weights.len()];
    let mut shifts = Vec::new();
    let mut previous_end = plan.decision_at;
    let mut matched = 0;
    let mut work = 0u64;
    for shift in &plan.shifts {
        let roles = shift.required.len();
        if shift.start < previous_end
            || shift.end <= shift.start
            || shift.end - shift.start > plan.max_minutes
            || !(1..=12).contains(&roles)
            || shift.required.iter().any(|&n| n == 0 || n > 1_000_000)
        {
            return Err(domain_err(
                "require ordered non-overlapping shifts within hours limits and 1–12 positive role demands",
            ));
        }
        previous_end = shift.end;
        let mut eligible = Vec::new();
        let mut hours = 0;
        let mut expired = 0;
        let before = matched;
        for pool in data.pools.iter().filter(|p| p.start == shift.start) {
            matched += 1;
            if !(1..=1_000_000).contains(&pool.count)
                || pool.expires.len() != roles
                || pool.available.len() != data.weights.len()
                || pool.available.iter().any(|&n| n > pool.count)
            {
                return Err(domain_err(
                    "pool size, expiry or availability does not match shift and scenarios",
                ));
            }
            let mask = pool.expires.iter().enumerate().fold(0usize, |m, (i, end)| {
                m | (usize::from(*end >= shift.end) << i)
            });
            if pool.rest < plan.min_rest || pool.nights > plan.max_nights {
                hours += pool.count;
            } else if mask == 0 {
                expired += pool.count;
            } else {
                eligible.push((mask, pool));
            }
        }
        if matched == before {
            return Err(missing_evidence());
        }
        work += (1u64 << roles) * (1 + eligible.len() as u64) * (data.weights.len() as u64 + 1);
        if work > 20_000_000 {
            return Err(domain_err(
                "joint roster check exceeds 20 million subset comparisons",
            ));
        }
        let mut demand = vec![0u64];
        for &n in &shift.required {
            demand.extend_from_within(..);
            let half = demand.len() / 2;
            for value in &mut demand[half..] {
                *value += n;
            }
        }
        let mut supply: Vec<_> = eligible.iter().map(|&(mask, p)| (mask, p.count)).collect();
        let baseline = gap(&demand, &supply, |_| {});
        let mut warning = Warning {
            start: shift.start,
            short_even_if_all_present: baseline.missing,
            excluded_by_hours: hours,
            no_valid_role: expired,
            worst_missing: 0,
            bottleneck: Vec::new(),
            short_weight: 0,
            isolated_short_weight: vec![0; roles],
            relief_weight: vec![0; roles],
            missing_by_scenario: Vec::new(),
        };
        for (i, &weight) in data.weights.iter().enumerate() {
            for (slot, (_, pool)) in supply.iter_mut().zip(&eligible) {
                slot.1 = pool.available[i];
            }
            let g = gap(&demand, &supply, |j| {
                warning.isolated_short_weight[j] += weight
            });
            warning.missing_by_scenario.push(g.missing);
            if g.missing == 0 {
                continue;
            }
            any[i] = true;
            warning.short_weight += weight;
            if g.missing > warning.worst_missing {
                warning.worst_missing = g.missing;
                warning.bottleneck = (0..roles)
                    .filter(|j| g.witness & (1 << j) != 0)
                    .map(|j| j + 1)
                    .collect();
            }
            if g.missing == 1 {
                for (j, value) in warning.relief_weight.iter_mut().enumerate() {
                    if g.relief & (1 << j) != 0 {
                        *value += weight;
                    }
                }
            }
        }
        shifts.push(warning);
    }
    if matched != data.pools.len() {
        return Err(domain_err("pool outside the frozen shift set"));
    }
    let any_short_weight = any
        .iter()
        .zip(&data.weights)
        .filter(|(hit, _)| **hit)
        .map(|(_, w)| w)
        .sum();
    Ok(Review {
        shifts,
        any_short_weight,
        total_weight,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> (Plan, Availability) {
        let (roster, _) = super::super::examples::synthetic_inputs();
        let start = 1200;
        let end = 1920;
        let policy = roster.fatigue_policy;
        let plan = Plan {
            registered_at: 900,
            decision_at: 1100,
            max_age: 60,
            max_minutes: (policy.max_shift_hours.value() * 60.0) as u64,
            min_rest: (policy.min_rest_between_shifts_hours.value() * 60.0) as u64,
            max_nights: u64::from(policy.max_consecutive_night_shifts),
            shifts: vec![Shift {
                start,
                end,
                required: vec![1, 1],
            }],
        };
        let data = Availability {
            observed_at: 940,
            as_of: 1000,
            weights: vec![1],
            pools: vec![Pool {
                start,
                count: 1,
                rest: plan.min_rest,
                nights: plan.max_nights,
                expires: vec![end, end],
                available: vec![1],
            }],
        };
        (plan, data)
    }

    #[test]
    fn dual_ticket_cannot_fill_two_posts_and_expiry_is_exclusive() {
        let (mut plan, mut data) = example();
        let result = review(&plan, &data).unwrap();
        let w = &result.shifts[0];
        assert_eq!(w.short_even_if_all_present, 1);
        assert_eq!(w.bottleneck, [1, 2]);
        assert_eq!(w.isolated_short_weight, [0, 0]);
        assert_eq!(w.relief_weight, [1, 1]);
        data.pools[0].expires[1] -= 1;
        let warning = &review(&plan, &data).unwrap().shifts[0];
        assert_eq!(warning.isolated_short_weight, [0, 1]);
        assert_eq!(warning.relief_weight, [0, 1]);
        data.pools[0].expires[0] = 0;
        assert_eq!(review(&plan, &data).unwrap().shifts[0].no_valid_role, 1);
        data.pools[0].rest -= 1;
        assert_eq!(review(&plan, &data).unwrap().shifts[0].excluded_by_hours, 1);
        data.pools[0].rest += 1;
        data.pools[0].nights += 1;
        assert_eq!(review(&plan, &data).unwrap().shifts[0].excluded_by_hours, 1);
        plan.shifts[0].end += 1;
        assert_eq!(review(&plan, &data).unwrap_err().code, "FMINE-REF-109");
    }

    #[test]
    fn same_marginals_different_joint_risk_and_shift_union() {
        let (mut plan, mut data) = example();
        plan.shifts[0].required = vec![1];
        let second = Shift {
            start: 1920,
            end: 2640,
            required: vec![1],
        };
        let p = &mut data.pools[0];
        p.count = 2;
        p.expires = vec![second.end];
        data.weights = vec![1, 1, 1, 1];
        // Independent absences of two interchangeable specialists.
        p.available = vec![2, 1, 1, 0];
        assert_eq!(review(&plan, &data).unwrap().any_short_weight, 1);
        data.pools[0].available = vec![2, 2, 0, 0];
        assert_eq!(review(&plan, &data).unwrap().any_short_weight, 2);
        data.pools.push(Pool {
            start: second.start,
            ..data.pools[0].clone()
        });
        plan.shifts.push(second);
        assert_eq!(review(&plan, &data).unwrap().any_short_weight, 2);
        data.pools[1].available.reverse();
        assert_eq!(review(&plan, &data).unwrap().any_short_weight, 4);
    }

    #[test]
    fn no_silent_shift_or_scenario_loss() {
        let (mut plan, mut data) = example();
        let check = |p: &Plan, d: &Availability| review(p, d).unwrap_err().code;
        data.observed_at -= 1;
        assert_eq!(check(&plan, &data), "FMINE-REF-202");
        data.observed_at += 1;
        plan.registered_at = plan.decision_at;
        assert_eq!(check(&plan, &data), "FMINE-REF-206");
        plan.registered_at = data.as_of;
        data.as_of = plan.decision_at;
        assert_eq!(check(&plan, &data), "FMINE-REF-206");
        data.as_of = plan.registered_at;
        data.weights = vec![u64::MAX, 1];
        assert_eq!(check(&plan, &data), "FMINE-REF-109");
        data.weights = vec![1, 1];
        assert_eq!(check(&plan, &data), "FMINE-REF-109");
        data.weights = vec![0];
        assert_eq!(check(&plan, &data), "FMINE-REF-109");
        data.weights = vec![1];
        data.pools[0].available[0] = 2;
        assert_eq!(check(&plan, &data), "FMINE-REF-109");
        data.pools.clear();
        assert_eq!(check(&plan, &data), "FMINE-REF-202");
        plan.shifts.clear();
        assert_eq!(check(&plan, &data), "FMINE-REF-202");
    }

    // Independent oracle assigns each present worker to at most one remaining seat.
    fn unmatched(workers: &[usize], seats: &[usize]) -> usize {
        let Some((&worker, rest)) = workers.split_first() else {
            return seats.len();
        };
        let mut best = unmatched(rest, seats);
        for (i, seat) in seats.iter().enumerate() {
            if worker & seat != 0 {
                let mut left = seats.to_vec();
                left.remove(i);
                best = best.min(unmatched(rest, &left));
            }
        }
        best
    }

    #[test]
    fn every_three_role_three_worker_assignment_absence_and_relief() {
        let (mut plan, mut data) = example();
        plan.shifts[0].required = vec![2, 1, 1];
        let seats = [1, 1, 2, 4];
        data.weights = (1..=8).collect();
        for bits in 0..512usize {
            let masks = [bits & 7, (bits >> 3) & 7, (bits >> 6) & 7];
            data.pools = masks
                .iter()
                .enumerate()
                .map(|(i, m)| Pool {
                    start: 1200,
                    count: 1,
                    rest: 900,
                    nights: 0,
                    expires: [1, 2, 4]
                        .map(|b| if m & b != 0 { 1920 } else { 0 })
                        .to_vec(),
                    available: (0..8u64).map(|subset| (subset >> i) & 1).collect(),
                })
                .collect();
            let w = &review(&plan, &data).unwrap().shifts[0];
            let mut relief = [0; 3];
            for (subset, &weight) in data.weights.iter().enumerate() {
                let mut workers = Vec::new();
                for (i, &mask) in masks.iter().enumerate() {
                    if subset & (1 << i) != 0 {
                        workers.push(mask);
                    }
                }
                let expected = unmatched(&workers, &seats);
                assert_eq!(w.missing_by_scenario[subset], expected as u64);
                for (i, r) in relief.iter_mut().enumerate() {
                    workers.push(1 << i);
                    if expected > 0 && unmatched(&workers, &seats) == 0 {
                        *r += weight;
                    }
                    workers.pop();
                }
            }
            assert_eq!(w.relief_weight, relief);
        }
    }
}
