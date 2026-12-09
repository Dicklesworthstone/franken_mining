//! DESIGN (BD-252, plan §15.6): Ken Lane's exact pairwise balancing cut-offs
//! (`mine_mill`, `mine_market`, `mill_market`) and exact single-period optimal
//! cut-off policy over a declared grade-tonnage population.
//! Determinism: BitwisePortable
//!
//! Objective (Lane 1988): for a deposit increment of fixed mined mass `T_m = Σ t_i`,
//! selecting ore tonnage `T_h` with recovered metal `Q_k` takes duration
//! `τ = max(T_m / M, T_h / H, Q_k / K)` and yields increment economic value
//! `V = (p - s)·Q_k - c_h·T_h - c_m·T_m - (F + O)·τ`.
//!
//! Because `s_net > 0` and `market_margin = s_net - (F + O) / K > 0`, `V` is strictly
//! increasing in `Q_k` at every fixed `T_h`. Thus the global optimum over the full
//! hypercube `0 <= x_i <= t_i` always lies on the highest-grade-first frontier
//! `s in [0, T_m]`. Along that frontier `Q_k(s)` is piecewise-linear and concave, so
//! `V(s) = min(V_m(s), V_h(s), V_k(s))` is piecewise-linear and concave, attaining its
//! exact global maximum at a bin boundary or pairwise balancing intersection.

use std::cmp::Ordering;

use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::exact_feas::Rat;

use super::{
    GradeAllocation, GradeBoundary, GradeRecovery, GradeTonnageBin, LaneTerms, MAX_GRADE_BINS,
    arithmetic, compare, domain, validate_constant,
};

/// Mine-stage parameters required alongside [`LaneTerms`] for Lane balancing cut-offs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MineStage {
    pub mine_dry_tonnes_per_period: Rat,
    pub mining_cost_per_dry_tonne: Rat,
}

/// Reason a pairwise stage-balancing cut-off cannot be realized on the declared population.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnattainableBalance {
    /// Mill capacity exceeds mine capacity (`H > M`), so the mill cannot fill before the mine.
    MillExceedsMine,
    /// Total recoverable metal in the increment is strictly below `T_m · K / M`.
    MetalBelowMineMarketRatio,
    /// Even the highest-grade bin has recovered grade strictly below `K / H`.
    HighestGradeBelowMillMarketRatio,
    /// Even milling 100% of the increment has average recovered grade strictly above `K / H`.
    AverageGradeAboveMillMarketRatio,
}

/// Exact crossing point of a pairwise stage-balancing condition over the grade-tonnage population.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BalancingCutoff {
    /// Both stages saturate simultaneously at this exact boundary bin and selected share in `(0, 1]`.
    AtBoundary(GradeBoundary),
    /// The declared grade-tonnage population cannot simultaneously saturate this stage pair.
    Unattainable(UnattainableBalance),
}

/// Pairwise stage-balancing cut-offs (`g_mh`, `g_mk`, `g_hk`) on one declared population.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneBalancingCutoffs {
    pub mine_mill: BalancingCutoff,
    pub mine_market: BalancingCutoff,
    pub mill_market: BalancingCutoff,
}

/// Which stage capacities determine the increment duration `τ = max(T_m / M, T_h / H, Q_k / K)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BindingStages {
    pub mine: bool,
    pub mill: bool,
    pub market: bool,
}

/// Exact single-period Lane policy optimizing increment economic value over all feasible cut-offs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneOptimalPolicy {
    pub balancing: LaneBalancingCutoffs,
    pub total_mined_dry_tonnes: Rat,
    pub selected_ore: GradeAllocation,
    pub waste_dry_tonnes: Rat,
    pub duration_periods: Rat,
    pub binding_stages: BindingStages,
    /// Exact Lane increment value `(p - s)·Q_k - c_h·T_h - c_m·T_m - (F + O)·τ`.
    pub increment_value: Rat,
    /// Equivalent cash flow per period `increment_value / duration_periods`.
    pub value_per_period: Rat,
    /// Equivalent value per mined dry tonne `increment_value / total_mined_dry_tonnes`.
    pub value_per_mined_tonne: Rat,
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    ore: GradeAllocation,
    duration: Rat,
    binding: BindingStages,
    value: Rat,
}

fn check_mine_stage(mine: MineStage) -> Result<(), Refusal> {
    if mine.mine_dry_tonnes_per_period.signum() <= 0 {
        return Err(domain("mine capacity must be positive"));
    }
    if mine.mining_cost_per_dry_tonne.signum() < 0 {
        return Err(domain("mining cost must be nonnegative"));
    }
    Ok(())
}

struct EvaluatedBins {
    bins: Vec<(GradeTonnageBin, Rat)>,
    total_tonnes: Rat,
    total_metal: Rat,
}

/// Validate and evaluate bins in ascending grade order, returning evaluated `(bin, recovered_grade)`
/// entries plus total mined dry tonnes and total recoverable metal.
fn evaluate_bins(
    bins: &[GradeTonnageBin],
    max_grade: Rat,
    recovery: GradeRecovery<'_>,
) -> Result<EvaluatedBins, Refusal> {
    if !(1..=MAX_GRADE_BINS).contains(&bins.len()) {
        return Err(domain("grade-tonnage inventory requires 1 to 128 bins"));
    }
    if let GradeRecovery::Constant(fraction) = recovery {
        validate_constant(fraction)?;
    }
    let zero = Rat::from_integer(0);
    let mut total_tonnes = zero;
    let mut total_metal = zero;
    let mut previous = None;
    let mut evaluated = Vec::with_capacity(bins.len());
    for &bin in bins {
        if bin.dry_tonnes.signum() <= 0
            || bin.grade.signum() < 0
            || compare(bin.grade, max_grade)?.is_gt()
        {
            return Err(domain(
                "grade-tonnage bins require positive dry tonnes and a physical grade",
            ));
        }
        if let Some(prev) = previous
            && !compare(bin.grade, prev)?.is_gt()
        {
            return Err(domain(
                "Lane balancing requires strictly increasing grade-tonnage bins",
            ));
        }
        previous = Some(bin.grade);
        let recovered = match recovery {
            GradeRecovery::Constant(fraction) => {
                bin.grade.checked_mul(fraction).map_err(|_| arithmetic())?
            }
            GradeRecovery::Curve(curve) => curve.recovered_grade(bin.grade)?,
        };
        total_tonnes = total_tonnes
            .checked_add(bin.dry_tonnes)
            .map_err(|_| arithmetic())?;
        total_metal = recovered
            .checked_mul(bin.dry_tonnes)
            .and_then(|metal| total_metal.checked_add(metal))
            .map_err(|_| arithmetic())?;
        evaluated.push((bin, recovered));
    }
    Ok(EvaluatedBins {
        bins: evaluated,
        total_tonnes,
        total_metal,
    })
}

/// Find the exact highest-grade-first allocation reaching `target_ore` dry tonnes (`0 < target <= T_m`).
fn allocate_to_tonnes(
    evaluated: &[(GradeTonnageBin, Rat)],
    target_ore: Rat,
) -> Result<GradeAllocation, Refusal> {
    let zero = Rat::from_integer(0);
    let mut dry = zero;
    let mut metal = zero;
    let mut boundary = None;
    for &(bin, recovered) in evaluated.iter().rev() {
        let slack = target_ore.checked_sub(dry).map_err(|_| arithmetic())?;
        if slack.signum() <= 0 {
            break;
        }
        let take = if compare(bin.dry_tonnes, slack)?.is_gt() {
            slack
        } else {
            bin.dry_tonnes
        };
        dry = dry.checked_add(take).map_err(|_| arithmetic())?;
        metal = take
            .checked_mul(recovered)
            .and_then(|m| metal.checked_add(m))
            .map_err(|_| arithmetic())?;
        boundary = Some(GradeBoundary {
            grade: bin.grade,
            fraction: take.checked_div(bin.dry_tonnes).map_err(|_| arithmetic())?,
        });
        if take != bin.dry_tonnes {
            break;
        }
    }
    Ok(GradeAllocation {
        dry_tonnes: dry,
        recovered_metal: metal,
        boundary,
    })
}

/// Find the exact highest-grade-first allocation reaching `target_metal` recovered metal
/// (`0 < target_metal <= total_metal`).
fn allocate_to_metal(
    evaluated: &[(GradeTonnageBin, Rat)],
    target_metal: Rat,
) -> Result<GradeAllocation, Refusal> {
    let zero = Rat::from_integer(0);
    let mut dry = zero;
    let mut metal = zero;
    let mut boundary = None;
    for &(bin, recovered) in evaluated.iter().rev() {
        let slack = target_metal.checked_sub(metal).map_err(|_| arithmetic())?;
        if slack.signum() <= 0 {
            break;
        }
        let bin_metal = bin
            .dry_tonnes
            .checked_mul(recovered)
            .map_err(|_| arithmetic())?;
        let take = if compare(bin_metal, slack)?.is_gt() {
            slack.checked_div(recovered).map_err(|_| arithmetic())?
        } else {
            bin.dry_tonnes
        };
        dry = dry.checked_add(take).map_err(|_| arithmetic())?;
        metal = take
            .checked_mul(recovered)
            .and_then(|m| metal.checked_add(m))
            .map_err(|_| arithmetic())?;
        boundary = Some(GradeBoundary {
            grade: bin.grade,
            fraction: take.checked_div(bin.dry_tonnes).map_err(|_| arithmetic())?,
        });
        if compare(bin_metal, slack)?.is_ge() {
            break;
        }
    }
    Ok(GradeAllocation {
        dry_tonnes: dry,
        recovered_metal: metal,
        boundary,
    })
}

/// Find the exact highest-grade-first allocation where `H · Q_k(s) == K · s` (`s > 0`), i.e.,
/// average recovered grade equals `K / H`.
fn solve_mill_market(
    evaluated: &[(GradeTonnageBin, Rat)],
    mill_cap: Rat,
    market_cap: Rat,
    total_tonnes: Rat,
    total_metal: Rat,
) -> Result<(BalancingCutoff, Option<GradeAllocation>), Refusal> {
    let Some(&(_, top_recovered)) = evaluated.last() else {
        return Err(domain("grade-tonnage inventory cannot be empty"));
    };
    let ratio = market_cap.checked_div(mill_cap).map_err(|_| arithmetic())?;
    if compare(top_recovered, ratio)?.is_lt() {
        return Ok((
            BalancingCutoff::Unattainable(UnattainableBalance::HighestGradeBelowMillMarketRatio),
            None,
        ));
    }
    let avg_recovered = total_metal
        .checked_div(total_tonnes)
        .map_err(|_| arithmetic())?;
    if compare(avg_recovered, ratio)?.is_gt() {
        return Ok((
            BalancingCutoff::Unattainable(UnattainableBalance::AverageGradeAboveMillMarketRatio),
            None,
        ));
    }
    let zero = Rat::from_integer(0);
    let mut dry = zero;
    let mut metal = zero;
    for &(bin, recovered) in evaluated.iter().rev() {
        let bin_metal = bin
            .dry_tonnes
            .checked_mul(recovered)
            .map_err(|_| arithmetic())?;
        let next_dry = dry.checked_add(bin.dry_tonnes).map_err(|_| arithmetic())?;
        let next_metal = metal.checked_add(bin_metal).map_err(|_| arithmetic())?;
        // f(s) = H · Q_k(s) - K · s starts >= 0 and decreases monotonically once r_i < K / H.
        let next_excess = mill_cap
            .checked_mul(next_metal)
            .and_then(|lhs| lhs.checked_sub(market_cap.checked_mul(next_dry)?))
            .map_err(|_| arithmetic())?;
        match next_excess.signum().cmp(&0) {
            Ordering::Greater => {
                dry = next_dry;
                metal = next_metal;
            }
            Ordering::Equal => {
                let boundary = GradeBoundary {
                    grade: bin.grade,
                    fraction: Rat::from_integer(1),
                };
                return Ok((
                    BalancingCutoff::AtBoundary(boundary),
                    Some(GradeAllocation {
                        dry_tonnes: next_dry,
                        recovered_metal: next_metal,
                        boundary: Some(boundary),
                    }),
                ));
            }
            Ordering::Less => {
                // Crossing occurs strictly inside this bin:
                // H · (metal + r_i · take) = K · (dry + take)
                // => take · (K - H · r_i) = H · metal - K · dry.
                let excess_prev = mill_cap
                    .checked_mul(metal)
                    .and_then(|lhs| lhs.checked_sub(market_cap.checked_mul(dry)?))
                    .map_err(|_| arithmetic())?;
                let denom = market_cap
                    .checked_sub(mill_cap.checked_mul(recovered).map_err(|_| arithmetic())?)
                    .map_err(|_| arithmetic())?;
                if denom.signum() <= 0 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "mill-market balancing denominator failed monotonicity invariant",
                    ));
                }
                let take = excess_prev.checked_div(denom).map_err(|_| arithmetic())?;
                let sel_dry = dry.checked_add(take).map_err(|_| arithmetic())?;
                let sel_metal = take
                    .checked_mul(recovered)
                    .and_then(|m| metal.checked_add(m))
                    .map_err(|_| arithmetic())?;
                let boundary = GradeBoundary {
                    grade: bin.grade,
                    fraction: take.checked_div(bin.dry_tonnes).map_err(|_| arithmetic())?,
                };
                return Ok((
                    BalancingCutoff::AtBoundary(boundary),
                    Some(GradeAllocation {
                        dry_tonnes: sel_dry,
                        recovered_metal: sel_metal,
                        boundary: Some(boundary),
                    }),
                ));
            }
        }
    }
    Err(Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        "mill-market balancing failed to bracket root inside declared bins",
    ))
}

fn evaluate_candidate(
    terms: LaneTerms,
    mine: MineStage,
    net_price: Rat,
    overhead: Rat,
    total_mined: Rat,
    ore: GradeAllocation,
) -> Result<Candidate, Refusal> {
    let t_mine = total_mined
        .checked_div(mine.mine_dry_tonnes_per_period)
        .map_err(|_| arithmetic())?;
    let t_mill = ore
        .dry_tonnes
        .checked_div(terms.mill_dry_tonnes_per_period)
        .map_err(|_| arithmetic())?;
    let t_market = ore
        .recovered_metal
        .checked_div(terms.market_metal_units_per_period)
        .map_err(|_| arithmetic())?;

    let mut duration = t_mine;
    if compare(t_mill, duration)?.is_gt() {
        duration = t_mill;
    }
    if compare(t_market, duration)?.is_gt() {
        duration = t_market;
    }
    let binding = BindingStages {
        mine: t_mine == duration,
        mill: t_mill == duration,
        market: t_market == duration,
    };
    let ore_contribution = terms.contribution(net_price, ore.dry_tonnes, ore.recovered_metal)?;
    let mining_spend = mine
        .mining_cost_per_dry_tonne
        .checked_mul(total_mined)
        .map_err(|_| arithmetic())?;
    let time_charge = overhead.checked_mul(duration).map_err(|_| arithmetic())?;
    let value = ore_contribution
        .checked_sub(mining_spend)
        .and_then(|v| v.checked_sub(time_charge))
        .map_err(|_| arithmetic())?;
    Ok(Candidate {
        ore,
        duration,
        binding,
        value,
    })
}

fn better_candidate(lhs: &Candidate, rhs: &Candidate) -> Result<bool, Refusal> {
    match compare(lhs.value, rhs.value)? {
        Ordering::Greater => Ok(true),
        Ordering::Less => Ok(false),
        Ordering::Equal => match compare(lhs.duration, rhs.duration)? {
            Ordering::Less => Ok(true),
            Ordering::Greater => Ok(false),
            Ordering::Equal => Ok(compare(lhs.ore.dry_tonnes, rhs.ore.dry_tonnes)?.is_lt()),
        },
    }
}

/// Solve all three exact Lane balancing cut-offs and the exact global-optimum single-period policy.
pub(super) fn solve_lane_policy(
    terms: LaneTerms,
    mine: MineStage,
    bins: &[GradeTonnageBin],
    max_grade: Rat,
    recovery: GradeRecovery<'_>,
) -> Result<LaneOptimalPolicy, Refusal> {
    check_mine_stage(mine)?;
    // Enforce all standard Lane economic domain invariants (including positive market margin).
    let net_price = terms.net_price()?;
    let overhead = terms
        .fixed_cost_per_period
        .checked_add(terms.opportunity_cost_per_period)
        .map_err(|_| arithmetic())?;
    let market_margin = overhead
        .checked_div(terms.market_metal_units_per_period)
        .and_then(|charge| net_price.checked_sub(charge))
        .map_err(|_| arithmetic())?;
    if market_margin.signum() <= 0 {
        return Err(domain(
            "market-limited net metal margin must be positive after period charges",
        ));
    }

    let EvaluatedBins {
        bins: evaluated,
        total_tonnes: total_mined,
        total_metal,
    } = evaluate_bins(bins, max_grade, recovery)?;
    let zero = Rat::from_integer(0);

    // 1. Mine-Mill balancing: T_h / H = T_m / M => T_h = T_m * H / M.
    let (mine_mill, mine_mill_alloc) = if compare(
        terms.mill_dry_tonnes_per_period,
        mine.mine_dry_tonnes_per_period,
    )?
    .is_gt()
    {
        (
            BalancingCutoff::Unattainable(UnattainableBalance::MillExceedsMine),
            None,
        )
    } else {
        let target_ore = total_mined
            .checked_mul(terms.mill_dry_tonnes_per_period)
            .and_then(|num| num.checked_div(mine.mine_dry_tonnes_per_period))
            .map_err(|_| arithmetic())?;
        let alloc = allocate_to_tonnes(&evaluated, target_ore)?;
        let boundary = alloc.boundary.ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "mine-mill balancing produced empty allocation",
            )
        })?;
        (BalancingCutoff::AtBoundary(boundary), Some(alloc))
    };

    // 2. Mine-Market balancing: Q_k / K = T_m / M => Q_k = T_m * K / M.
    let target_metal = total_mined
        .checked_mul(terms.market_metal_units_per_period)
        .and_then(|num| num.checked_div(mine.mine_dry_tonnes_per_period))
        .map_err(|_| arithmetic())?;
    let (mine_market, mine_market_alloc) = if compare(target_metal, total_metal)?.is_gt() {
        (
            BalancingCutoff::Unattainable(UnattainableBalance::MetalBelowMineMarketRatio),
            None,
        )
    } else {
        let alloc = allocate_to_metal(&evaluated, target_metal)?;
        let boundary = alloc.boundary.ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "mine-market balancing produced empty allocation",
            )
        })?;
        (BalancingCutoff::AtBoundary(boundary), Some(alloc))
    };

    // 3. Mill-Market balancing: Q_k / K = T_h / H.
    let (mill_market, mill_market_alloc) = solve_mill_market(
        &evaluated,
        terms.mill_dry_tonnes_per_period,
        terms.market_metal_units_per_period,
        total_mined,
        total_metal,
    )?;

    // Candidate set: all bin boundaries (including zero-ore waste-only policy) plus all
    // attainable pairwise balancing intersections. By piecewise-linear concavity of
    // V(s) = min(V_m(s), V_h(s), V_k(s)), this finite set contains the exact global maximum.
    let mut candidates = Vec::with_capacity(evaluated.len() + 4);
    candidates.push(GradeAllocation {
        dry_tonnes: zero,
        recovered_metal: zero,
        boundary: None,
    });
    let mut prefix_dry = zero;
    let mut prefix_metal = zero;
    for &(bin, recovered) in evaluated.iter().rev() {
        prefix_dry = prefix_dry
            .checked_add(bin.dry_tonnes)
            .map_err(|_| arithmetic())?;
        prefix_metal = bin
            .dry_tonnes
            .checked_mul(recovered)
            .and_then(|m| prefix_metal.checked_add(m))
            .map_err(|_| arithmetic())?;
        candidates.push(GradeAllocation {
            dry_tonnes: prefix_dry,
            recovered_metal: prefix_metal,
            boundary: Some(GradeBoundary {
                grade: bin.grade,
                fraction: Rat::from_integer(1),
            }),
        });
    }
    for extra in [mine_mill_alloc, mine_market_alloc, mill_market_alloc]
        .into_iter()
        .flatten()
    {
        candidates.push(extra);
    }

    let mut best =
        evaluate_candidate(terms, mine, net_price, overhead, total_mined, candidates[0])?;
    for alloc in candidates.into_iter().skip(1) {
        let cand = evaluate_candidate(terms, mine, net_price, overhead, total_mined, alloc)?;
        if better_candidate(&cand, &best)? {
            best = cand;
        }
    }

    let waste_dry_tonnes = total_mined
        .checked_sub(best.ore.dry_tonnes)
        .map_err(|_| arithmetic())?;
    let value_per_period = best
        .value
        .checked_div(best.duration)
        .map_err(|_| arithmetic())?;
    let value_per_mined_tonne = best
        .value
        .checked_div(total_mined)
        .map_err(|_| arithmetic())?;

    Ok(LaneOptimalPolicy {
        balancing: LaneBalancingCutoffs {
            mine_mill,
            mine_market,
            mill_market,
        },
        total_mined_dry_tonnes: total_mined,
        selected_ore: best.ore,
        waste_dry_tonnes,
        duration_periods: best.duration,
        binding_stages: best.binding,
        increment_value: best.value,
        value_per_period,
        value_per_mined_tonne,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cutoff::RecoveryCurve;

    fn qty(s: &str) -> Rat {
        Rat::from_decimal_str(s).unwrap()
    }

    fn base_terms() -> LaneTerms {
        LaneTerms {
            price_per_metal_unit: qty("100"),
            selling_cost_per_metal_unit: qty("0"),
            milling_cost_per_dry_tonne: qty("20"),
            fixed_cost_per_period: qty("30"),
            opportunity_cost_per_period: qty("30"),
            mill_dry_tonnes_per_period: qty("10"),
            market_metal_units_per_period: qty("10"),
        }
    }

    /// Independent exact multi-dimensional value evaluator for ANY arbitrary bin vector `x_i in [0, t_i]`.
    fn independent_value(
        terms: LaneTerms,
        mine: MineStage,
        bins: &[GradeTonnageBin],
        recovered: &[Rat],
        selected: &[Rat],
    ) -> Rat {
        let zero = Rat::from_integer(0);
        let total_mined = bins
            .iter()
            .fold(zero, |acc, b| acc.checked_add(b.dry_tonnes).unwrap());
        let mut ore = zero;
        let mut metal = zero;
        for (&x, &r) in selected.iter().zip(recovered.iter()) {
            ore = ore.checked_add(x).unwrap();
            metal = metal.checked_add(x.checked_mul(r).unwrap()).unwrap();
        }
        let t_mine = total_mined
            .checked_div(mine.mine_dry_tonnes_per_period)
            .unwrap();
        let t_mill = ore.checked_div(terms.mill_dry_tonnes_per_period).unwrap();
        let t_market = metal
            .checked_div(terms.market_metal_units_per_period)
            .unwrap();
        let mut tau = t_mine;
        if t_mill.checked_cmp(tau).unwrap().is_gt() {
            tau = t_mill;
        }
        if t_market.checked_cmp(tau).unwrap().is_gt() {
            tau = t_market;
        }
        let net_price = terms
            .price_per_metal_unit
            .checked_sub(terms.selling_cost_per_metal_unit)
            .unwrap();
        let overhead = terms
            .fixed_cost_per_period
            .checked_add(terms.opportunity_cost_per_period)
            .unwrap();
        net_price
            .checked_mul(metal)
            .unwrap()
            .checked_sub(terms.milling_cost_per_dry_tonne.checked_mul(ore).unwrap())
            .unwrap()
            .checked_sub(
                mine.mining_cost_per_dry_tonne
                    .checked_mul(total_mined)
                    .unwrap(),
            )
            .unwrap()
            .checked_sub(overhead.checked_mul(tau).unwrap())
            .unwrap()
    }

    #[test]
    fn all_six_lane_regimes_reproduce_exact_known_answers() {
        let bins = [
            GradeTonnageBin {
                grade: qty("0.1"),
                dry_tonnes: qty("10"),
            },
            GradeTonnageBin {
                grade: qty("0.25"),
                dry_tonnes: qty("10"),
            },
            GradeTonnageBin {
                grade: qty("0.5"),
                dry_tonnes: qty("10"),
            },
            GradeTonnageBin {
                grade: qty("1.0"),
                dry_tonnes: qty("10"),
            },
        ];
        // Recovery = 1.0 so recovered grade == grade; T_m = 40.
        // Limiting cut-offs for base_terms (s_net=100, c_h=20, F+O=60, H=10, K=10):
        // g_m = 20/100 = 0.20, g_h = (20 + 6)/100 = 0.26, g_k = 20/(100 - 6) = 10/47 ~= 0.2128.
        let rec = GradeRecovery::Constant(qty("1"));
        let max_g = qty("10");

        // 1. Mine-limited: M = 10 (tau_mine = 4), H = 10 (max ore 40), K = 10 (max metal 40).
        //    g_m = 0.20 selects bins 0.25, 0.5, 1.0 -> ore=30, metal=17.5, tau=max(4, 3, 1.75)=4 (mine only).
        let mine_only = base_terms()
            .optimize_lane_policy(
                MineStage {
                    mine_dry_tonnes_per_period: qty("10"),
                    mining_cost_per_dry_tonne: qty("5"),
                },
                &bins,
                max_g,
                rec,
            )
            .unwrap();
        assert_eq!(
            mine_only.binding_stages,
            BindingStages {
                mine: true,
                mill: false,
                market: false
            }
        );
        assert_eq!(mine_only.selected_ore.dry_tonnes, qty("30"));
        assert_eq!(mine_only.selected_ore.recovered_metal, qty("17.5"));
        assert_eq!(mine_only.duration_periods, qty("4"));
        // V = 100*17.5 - 20*30 - 5*40 - 60*4 = 1750 - 600 - 200 - 240 = 710.
        assert_eq!(mine_only.increment_value, qty("710"));

        // 2. Mine-mill balanced: M = 16 (tau_mine = 2.5), H = 10 (T_h_bal = 25), K = 10 (Q_bal = 25).
        //    At s=25: bin 1.0 (10t) + bin 0.5 (10t) + 50% of bin 0.25 (5t) -> metal=16.25, tau=2.5 (mine+mill).
        //    Bin 0.25 sits strictly between g_m=0.20 and g_h=0.26, so mine-mill balance IS optimal!
        let mine_mill = base_terms()
            .optimize_lane_policy(
                MineStage {
                    mine_dry_tonnes_per_period: qty("16"),
                    mining_cost_per_dry_tonne: qty("5"),
                },
                &bins,
                max_g,
                rec,
            )
            .unwrap();
        assert_eq!(
            mine_mill.balancing.mine_mill,
            BalancingCutoff::AtBoundary(GradeBoundary {
                grade: qty("0.25"),
                fraction: qty("0.5")
            })
        );
        assert_eq!(
            mine_mill.binding_stages,
            BindingStages {
                mine: true,
                mill: true,
                market: false
            }
        );
        assert_eq!(mine_mill.selected_ore.dry_tonnes, qty("25"));
        assert_eq!(mine_mill.selected_ore.recovered_metal, qty("16.25"));
        assert_eq!(mine_mill.duration_periods, qty("2.5"));
        // V = 100*16.25 - 20*25 - 5*40 - 60*2.5 = 1625 - 500 - 200 - 150 = 775.
        assert_eq!(mine_mill.increment_value, qty("775"));

        // 3. Mill-limited: M = 100 (tau_mine = 0.4), H = 10, K = 10.
        //    g_h = 0.26 selects bins 0.5, 1.0 -> ore=20, metal=15, tau=max(0.4, 2.0, 1.5)=2.0 (mill only).
        let mill_only = base_terms()
            .optimize_lane_policy(
                MineStage {
                    mine_dry_tonnes_per_period: qty("100"),
                    mining_cost_per_dry_tonne: qty("5"),
                },
                &bins,
                max_g,
                rec,
            )
            .unwrap();
        assert_eq!(
            mill_only.binding_stages,
            BindingStages {
                mine: false,
                mill: true,
                market: false
            }
        );
        assert_eq!(mill_only.selected_ore.dry_tonnes, qty("20"));
        assert_eq!(mill_only.duration_periods, qty("2"));
        // V = 100*15 - 20*20 - 5*40 - 60*2 = 1500 - 400 - 200 - 120 = 780.
        assert_eq!(mill_only.increment_value, qty("780"));

        // 4. Market-limited: M = 100, H = 50, K = 5 -> g_h = 21.2/100 = 0.212, g_k = 20/(100-12) = 5/22 ~= 0.2273.
        //    Selects 0.25, 0.5, 1.0 -> ore=30 (t_mill=0.6), metal=17.5 (t_market=3.5) -> market only!
        let market_terms = LaneTerms {
            mill_dry_tonnes_per_period: qty("50"),
            market_metal_units_per_period: qty("5"),
            ..base_terms()
        };
        let market_only = market_terms
            .optimize_lane_policy(
                MineStage {
                    mine_dry_tonnes_per_period: qty("100"),
                    mining_cost_per_dry_tonne: qty("5"),
                },
                &bins,
                max_g,
                rec,
            )
            .unwrap();
        assert_eq!(
            market_only.binding_stages,
            BindingStages {
                mine: false,
                mill: false,
                market: true
            }
        );
        assert_eq!(market_only.selected_ore.dry_tonnes, qty("30"));
        assert_eq!(market_only.duration_periods, qty("3.5"));

        // 5. Mine-market balanced: M = 20 (tau_mine=2), H = 50 (huge mill), K = 8 (Q_bal = 40*8/20 = 16).
        //    g_m = 0.20 < 0.25, g_k = 20/(100 - 60/8) = 20/92.5 = 8/37 ~= 0.2162; wait: make F+O=200 so
        //    g_k = 20/(100 - 25) = 4/15 ~= 0.2667 > 0.25 > g_m = 0.20!
        //    Then bin 0.25 sits strictly between g_m and g_k, so Q_k = 16 (10 + 5 + 4t of bin 0.25) balances mine+market!
        let mmk_terms = LaneTerms {
            fixed_cost_per_period: qty("100"),
            opportunity_cost_per_period: qty("100"),
            mill_dry_tonnes_per_period: qty("50"),
            market_metal_units_per_period: qty("8"),
            ..base_terms()
        };
        let mine_market = mmk_terms
            .optimize_lane_policy(
                MineStage {
                    mine_dry_tonnes_per_period: qty("20"),
                    mining_cost_per_dry_tonne: qty("5"),
                },
                &bins,
                max_g,
                rec,
            )
            .unwrap();
        assert_eq!(
            mine_market.balancing.mine_market,
            BalancingCutoff::AtBoundary(GradeBoundary {
                grade: qty("0.25"),
                fraction: qty("0.4")
            })
        );
        assert_eq!(
            mine_market.binding_stages,
            BindingStages {
                mine: true,
                mill: false,
                market: true
            }
        );
        assert_eq!(mine_market.selected_ore.dry_tonnes, qty("24"));
        assert_eq!(mine_market.selected_ore.recovered_metal, qty("16"));
        assert_eq!(mine_market.duration_periods, qty("2"));

        // 6. Mill-market balanced: M = 100 (tau_mine=0.3), H = 10, K = 8.8 (K/H = 0.88),
        //    F+O = 480, c_h = 25, s_net = 100 => g_k = 25/(100 - 480/8.8) = 0.55 < 0.68 < g_h = 0.73.
        //    Crossing inside bin 0.68: 10*(10 + 0.68*t) = 8.8*(10 + t) => 12 = 2*t => t = 6 (fraction 0.6).
        let hk_bins = [
            GradeTonnageBin {
                grade: qty("0.2"),
                dry_tonnes: qty("10"),
            },
            GradeTonnageBin {
                grade: qty("0.68"),
                dry_tonnes: qty("10"),
            },
            GradeTonnageBin {
                grade: qty("1.0"),
                dry_tonnes: qty("10"),
            },
        ];
        let hk_terms = LaneTerms {
            price_per_metal_unit: qty("100"),
            selling_cost_per_metal_unit: qty("0"),
            milling_cost_per_dry_tonne: qty("25"),
            fixed_cost_per_period: qty("240"),
            opportunity_cost_per_period: qty("240"),
            mill_dry_tonnes_per_period: qty("10"),
            market_metal_units_per_period: qty("8.8"),
        };
        let mill_market = hk_terms
            .optimize_lane_policy(
                MineStage {
                    mine_dry_tonnes_per_period: qty("100"),
                    mining_cost_per_dry_tonne: qty("5"),
                },
                &hk_bins,
                max_g,
                rec,
            )
            .unwrap();
        assert_eq!(
            mill_market.balancing.mill_market,
            BalancingCutoff::AtBoundary(GradeBoundary {
                grade: qty("0.68"),
                fraction: qty("0.6")
            })
        );
        assert_eq!(
            mill_market.binding_stages,
            BindingStages {
                mine: false,
                mill: true,
                market: true
            }
        );
        assert_eq!(mill_market.selected_ore.dry_tonnes, qty("16"));
        assert_eq!(mill_market.selected_ore.recovered_metal, qty("14.08"));
        assert_eq!(mill_market.duration_periods, qty("1.6"));
    }

    #[test]
    fn exhaustive_multidimensional_grid_oracle_never_beats_lane_policy() {
        let curve = RecoveryCurve::new(
            &[
                (qty("0.1"), qty("0.5")),
                (qty("0.5"), qty("0.8")),
                (qty("1.2"), qty("0.9")),
            ],
            qty("10"),
        )
        .unwrap();
        let bins = [
            GradeTonnageBin {
                grade: qty("0.15"),
                dry_tonnes: qty("6"),
            },
            GradeTonnageBin {
                grade: qty("0.45"),
                dry_tonnes: qty("8"),
            },
            GradeTonnageBin {
                grade: qty("0.95"),
                dry_tonnes: qty("5"),
            },
        ];
        let recovered: Vec<Rat> = bins
            .iter()
            .map(|b| curve.recovered_grade(b.grade).unwrap())
            .collect();
        let scenarios = [
            (
                LaneTerms {
                    price_per_metal_unit: qty("100"),
                    selling_cost_per_metal_unit: qty("5"),
                    milling_cost_per_dry_tonne: qty("22"),
                    fixed_cost_per_period: qty("80"),
                    opportunity_cost_per_period: qty("70"),
                    mill_dry_tonnes_per_period: qty("10"),
                    market_metal_units_per_period: qty("6"),
                },
                MineStage {
                    mine_dry_tonnes_per_period: qty("19"),
                    mining_cost_per_dry_tonne: qty("4"),
                },
            ),
            (
                LaneTerms {
                    price_per_metal_unit: qty("100"),
                    selling_cost_per_metal_unit: qty("5"),
                    milling_cost_per_dry_tonne: qty("22"),
                    fixed_cost_per_period: qty("80"),
                    opportunity_cost_per_period: qty("70"),
                    mill_dry_tonnes_per_period: qty("25"),
                    market_metal_units_per_period: qty("5"),
                },
                MineStage {
                    mine_dry_tonnes_per_period: qty("15"),
                    mining_cost_per_dry_tonne: qty("4"),
                },
            ),
            (
                LaneTerms {
                    price_per_metal_unit: qty("100"),
                    selling_cost_per_metal_unit: qty("5"),
                    milling_cost_per_dry_tonne: qty("22"),
                    fixed_cost_per_period: qty("120"),
                    opportunity_cost_per_period: qty("120"),
                    mill_dry_tonnes_per_period: qty("10"),
                    market_metal_units_per_period: qty("7"),
                },
                MineStage {
                    mine_dry_tonnes_per_period: qty("80"),
                    mining_cost_per_dry_tonne: qty("4"),
                },
            ),
        ];

        for (terms, mine) in scenarios {
            let policy = terms
                .optimize_lane_policy(mine, &bins, qty("10"), GradeRecovery::Curve(&curve))
                .unwrap();
            // Exhaustively test every 3D fractional split in {0, 1/4, 1/2, 3/4, 1}^3 (125 non-nested points).
            for a in 0..=4 {
                for b in 0..=4 {
                    for c in 0..=4 {
                        let sel = [
                            bins[0]
                                .dry_tonnes
                                .checked_mul(Rat::new(a, 4).unwrap())
                                .unwrap(),
                            bins[1]
                                .dry_tonnes
                                .checked_mul(Rat::new(b, 4).unwrap())
                                .unwrap(),
                            bins[2]
                                .dry_tonnes
                                .checked_mul(Rat::new(c, 4).unwrap())
                                .unwrap(),
                        ];
                        let val = independent_value(terms, mine, &bins, &recovered, &sel);
                        assert!(
                            policy.increment_value.checked_cmp(val).unwrap().is_ge(),
                            "grid point ({a}/4,{b}/4,{c}/4) beat policy: {val:?} > {:?}",
                            policy.increment_value
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn unattainable_balances_and_invalid_mine_stage_refuse_honestly() {
        let bins = [GradeTonnageBin {
            grade: qty("0.1"),
            dry_tonnes: qty("10"),
        }];
        let terms = LaneTerms {
            price_per_metal_unit: qty("100"),
            selling_cost_per_metal_unit: qty("0"),
            milling_cost_per_dry_tonne: qty("25"),
            fixed_cost_per_period: qty("10"),
            opportunity_cost_per_period: qty("0"),
            mill_dry_tonnes_per_period: qty("20"),
            market_metal_units_per_period: qty("10"),
        };
        // H=20 > M=10 => MillExceedsMine; T_m*K/M = 10 > total_metal=1 => MetalBelowMineMarketRatio;
        // top_recovered=0.1 < K/H=0.5 => HighestGradeBelowMillMarketRatio; grade 0.1 < g_m=0.25 => mill 0 ore!
        let policy = terms
            .optimize_lane_policy(
                MineStage {
                    mine_dry_tonnes_per_period: qty("10"),
                    mining_cost_per_dry_tonne: qty("3"),
                },
                &bins,
                qty("10"),
                GradeRecovery::Constant(qty("1")),
            )
            .unwrap();
        assert_eq!(
            policy.balancing.mine_mill,
            BalancingCutoff::Unattainable(UnattainableBalance::MillExceedsMine)
        );
        assert_eq!(
            policy.balancing.mine_market,
            BalancingCutoff::Unattainable(UnattainableBalance::MetalBelowMineMarketRatio)
        );
        assert_eq!(
            policy.balancing.mill_market,
            BalancingCutoff::Unattainable(UnattainableBalance::HighestGradeBelowMillMarketRatio)
        );
        assert_eq!(policy.selected_ore.dry_tonnes, qty("0"));
        assert_eq!(policy.selected_ore.boundary, None);
        assert_eq!(policy.waste_dry_tonnes, qty("10"));
        assert_eq!(policy.increment_value, qty("-40"));

        // Invalid mine stage inputs refuse with FMINE-REF-109.
        assert_eq!(
            terms
                .optimize_lane_policy(
                    MineStage {
                        mine_dry_tonnes_per_period: qty("0"),
                        mining_cost_per_dry_tonne: qty("0"),
                    },
                    &bins,
                    qty("10"),
                    GradeRecovery::Constant(qty("1")),
                )
                .unwrap_err()
                .code,
            "FMINE-REF-109"
        );
        assert_eq!(
            terms
                .optimize_lane_policy(
                    MineStage {
                        mine_dry_tonnes_per_period: qty("10"),
                        mining_cost_per_dry_tonne: qty("-1"),
                    },
                    &bins,
                    qty("10"),
                    GradeRecovery::Constant(qty("1")),
                )
                .unwrap_err()
                .code,
            "FMINE-REF-109"
        );
    }
}
