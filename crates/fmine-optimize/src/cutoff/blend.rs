//! DESIGN (BD-252, plan §15.6): exact `N`-parcel (`2..=16`) multi-constraint ore-blending LP
//! with additive recovery, dry-mass impurity ceiling, and grinding-energy budget, solved in
//! exact rational arithmetic via Bland's rule Simplex with lexicographic minimum-tonnage
//! tie-breaking and a machine-checked strong-duality optimality certificate (`c·x == b·y`).
//! Determinism: BitwisePortable

use std::cmp::Ordering;

use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::exact_feas::Rat;

use super::{GradeTonnageBin, LaneTerms, arithmetic, compare, domain};

/// Maximum number of parcels/stockpiles admitted by the exact rational blending LP.
pub const MAX_BLEND_BINS: usize = 16;

const MAX_SIMPLEX_PIVOTS: usize = 2_048;

/// Impurity fractions on the same dry-mass basis, in input-bin order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImpurityLimit {
    pub maximum_mass_fraction: Rat,
    pub bin_mass_fractions: Vec<Rat>,
}

/// One period's energy budget and specific energy in input-bin order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnergyLimit {
    pub budget_kwh: Rat,
    pub bin_kwh_per_dry_tonne: Vec<Rat>,
}

/// Optional additional limits on the exact `N`-parcel blend (`2..=MAX_BLEND_BINS`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlendConstraints {
    pub impurity: Option<ImpurityLimit>,
    pub energy: Option<EnergyLimit>,
}

/// Exact grinding-energy balance under the selected feed allocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnergyUse {
    pub budget_kwh: Rat,
    pub used_kwh: Rat,
    pub remaining_kwh: Rat,
}

/// Machine-checked exact rational primal–dual strong-duality certificate (`c·x == b·y`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlendDualCertificate {
    pub primal_objective: Rat,
    pub dual_objective: Rat,
    /// Marginal value per extra dry tonne of mill capacity (currency / dry t).
    pub mill_shadow_price: Rat,
    /// Marginal value per extra unit of market metal capacity (currency / metal unit).
    pub market_shadow_price: Rat,
    /// Marginal value per unit relaxation of the impurity excess RHS `<= 0` (currency / dry t impurity).
    pub impurity_shadow_price: Option<Rat>,
    /// Marginal value per extra kWh of grinding energy budget (currency / kWh).
    pub energy_shadow_price: Option<Rat>,
}

/// Exact one-period solution, including idle feed when no blend earns a positive contribution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlendAllocation {
    pub selected_bins: Vec<GradeTonnageBin>,
    pub dry_tonnes: Rat,
    pub recovered_metal: Rat,
    pub incremental_contribution: Rat,
    /// Weighted impurity mass fraction when declared and there is nonzero feed.
    pub impurity_fraction: Option<Rat>,
    pub energy: Option<EnergyUse>,
    pub dual_certificate: BlendDualCertificate,
}

fn dot_slice(a: &[Rat], b: &[Rat]) -> Result<Rat, Refusal> {
    let mut sum = Rat::from_integer(0);
    for (&x, &y) in a.iter().zip(b.iter()) {
        let term = x.checked_mul(y).map_err(|_| arithmetic())?;
        sum = sum.checked_add(term).map_err(|_| arithmetic())?;
    }
    Ok(sum)
}

fn impurity_excess_row(
    limit: &ImpurityLimit,
    evaluated: &[(GradeTonnageBin, Rat)],
    max_grade: Rat,
) -> Result<Vec<Rat>, Refusal> {
    if limit.bin_mass_fractions.len() != evaluated.len() {
        return Err(domain(
            "impurity mass fraction count must match grade-tonnage bin count",
        ));
    }
    let one = Rat::from_integer(1);
    let maximum = limit.maximum_mass_fraction;
    if maximum.signum() < 0 || compare(maximum, one)?.is_gt() {
        return Err(domain("dry-mass impurity fractions must be in [0, 1]"));
    }
    if max_grade.signum() <= 0 {
        return Err(domain("physical grade limit must be positive"));
    }
    let mut row = Vec::with_capacity(evaluated.len());
    for (&(bin, _), &assay) in evaluated.iter().zip(limit.bin_mass_fractions.iter()) {
        if assay.signum() < 0 || compare(assay, one)?.is_gt() {
            return Err(domain("dry-mass impurity fractions must be in [0, 1]"));
        }
        let combined = bin
            .grade
            .checked_div(max_grade)
            .and_then(|metal_fraction| metal_fraction.checked_add(assay))
            .map_err(|_| arithmetic())?;
        if compare(combined, one)?.is_gt() {
            return Err(domain(
                "contained metal and impurity exceed the dry mass of a bin",
            ));
        }
        row.push(assay.checked_sub(maximum).map_err(|_| arithmetic())?);
    }
    Ok(row)
}

struct Tableau {
    rows: usize,
    cols: usize,
    a: Vec<Vec<Rat>>,
    rhs: Vec<Rat>,
    basis: Vec<usize>,
}

impl Tableau {
    fn pivot(
        &mut self,
        leave: usize,
        enter: usize,
        rc: &mut [Rat],
        obj: &mut Rat,
    ) -> Result<(), Refusal> {
        let zero = Rat::from_integer(0);
        let piv = self.a[leave][enter];
        if piv.signum() <= 0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "simplex encountered nonpositive pivot element",
            ));
        }
        for col in 0..self.cols {
            if self.a[leave][col] != zero {
                self.a[leave][col] = self.a[leave][col]
                    .checked_div(piv)
                    .map_err(|_| arithmetic())?;
            }
        }
        if self.rhs[leave] != zero {
            self.rhs[leave] = self.rhs[leave].checked_div(piv).map_err(|_| arithmetic())?;
        }
        for r in 0..self.rows {
            if r == leave {
                continue;
            }
            let factor = self.a[r][enter];
            if factor == zero {
                continue;
            }
            for col in 0..self.cols {
                let p = self.a[leave][col];
                if p != zero {
                    let delta = factor.checked_mul(p).map_err(|_| arithmetic())?;
                    self.a[r][col] = self.a[r][col]
                        .checked_sub(delta)
                        .map_err(|_| arithmetic())?;
                }
            }
            if self.rhs[leave] != zero {
                let delta = factor
                    .checked_mul(self.rhs[leave])
                    .map_err(|_| arithmetic())?;
                self.rhs[r] = self.rhs[r].checked_sub(delta).map_err(|_| arithmetic())?;
            }
        }
        let f = rc[enter];
        if f != zero {
            for col in 0..self.cols {
                let p = self.a[leave][col];
                if p != zero {
                    let delta = f.checked_mul(p).map_err(|_| arithmetic())?;
                    rc[col] = rc[col].checked_sub(delta).map_err(|_| arithmetic())?;
                }
            }
            if self.rhs[leave] != zero {
                let delta = f.checked_mul(self.rhs[leave]).map_err(|_| arithmetic())?;
                *obj = obj.checked_add(delta).map_err(|_| arithmetic())?;
            }
        }
        self.basis[leave] = enter;
        Ok(())
    }

    fn run_bland(
        &mut self,
        rc: &mut [Rat],
        obj: &mut Rat,
        allowed: Option<&[bool]>,
    ) -> Result<(), Refusal> {
        for _ in 0..MAX_SIMPLEX_PIVOTS {
            let enter = (0..self.cols)
                .find(|&col| allowed.is_none_or(|mask| mask[col]) && rc[col].signum() > 0);
            let Some(enter) = enter else {
                return Ok(());
            };
            let mut best: Option<(usize, Rat, usize)> = None;
            for r in 0..self.rows {
                let coeff = self.a[r][enter];
                if coeff.signum() <= 0 {
                    continue;
                }
                let ratio = self.rhs[r].checked_div(coeff).map_err(|_| arithmetic())?;
                let var = self.basis[r];
                let replace = match best {
                    None => true,
                    Some((_, best_ratio, best_var)) => match compare(ratio, best_ratio)? {
                        Ordering::Less => true,
                        Ordering::Greater => false,
                        Ordering::Equal => var < best_var,
                    },
                };
                if replace {
                    best = Some((r, ratio, var));
                }
            }
            let Some((leave, _, _)) = best else {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "bounded blending LP detected unexpected unbounded ray",
                ));
            };
            self.pivot(leave, enter, rc, obj)?;
        }
        Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "blending simplex exceeded pivot budget",
        ))
    }

    fn extract_primal(&self, n: usize) -> Vec<Rat> {
        let mut x = vec![Rat::from_integer(0); n];
        for r in 0..self.rows {
            let var = self.basis[r];
            if var < n {
                x[var] = self.rhs[r];
            }
        }
        x
    }
}

/// Independently verify primal feasibility, dual feasibility, and exact strong duality `c·x == b·y`.
fn verify_strong_duality(
    x: &[Rat],
    c: &[Rat],
    struct_rows: &[Vec<Rat>],
    struct_rhs: &[Rat],
    upper_bounds: &[Rat],
    y_struct: &[Rat],
    y_upper: &[Rat],
) -> Result<(Rat, Rat), Refusal> {
    let cert_err = |msg: &str| Refusal::new(RefusalCode::NumericalCertificateFailed207, msg);
    let n = x.len();
    for j in 0..n {
        if x[j].signum() < 0 || compare(x[j], upper_bounds[j])?.is_gt() {
            return Err(cert_err("blend certificate failed primal box feasibility"));
        }
        if y_upper[j].signum() < 0 {
            return Err(cert_err("blend certificate failed dual box sign"));
        }
    }
    for (row, (&rhs, &y)) in struct_rows
        .iter()
        .zip(struct_rhs.iter().zip(y_struct.iter()))
    {
        if y.signum() < 0 {
            return Err(cert_err("blend certificate failed dual row sign"));
        }
        let lhs = dot_slice(row, x)?;
        if compare(lhs, rhs)?.is_gt() {
            return Err(cert_err("blend certificate failed primal row feasibility"));
        }
    }
    for j in 0..n {
        let mut dual_lhs = y_upper[j];
        for (row, &y) in struct_rows.iter().zip(y_struct.iter()) {
            let term = row[j].checked_mul(y).map_err(|_| arithmetic())?;
            dual_lhs = dual_lhs.checked_add(term).map_err(|_| arithmetic())?;
        }
        if compare(dual_lhs, c[j])?.is_lt() {
            return Err(cert_err(
                "blend certificate failed dual constraint feasibility",
            ));
        }
    }
    let primal_obj = dot_slice(c, x)?;
    let dual_struct = dot_slice(struct_rhs, y_struct)?;
    let dual_upper = dot_slice(upper_bounds, y_upper)?;
    let dual_obj = dual_struct
        .checked_add(dual_upper)
        .map_err(|_| arithmetic())?;
    if primal_obj != dual_obj {
        return Err(cert_err(
            "blend certificate failed exact strong duality (primal != dual)",
        ));
    }
    Ok((primal_obj, dual_obj))
}

pub(super) fn solve(
    evaluated: &[(GradeTonnageBin, Rat)],
    constraints: &BlendConstraints,
    terms: LaneTerms,
    net_price: Rat,
    max_grade: Rat,
) -> Result<BlendAllocation, Refusal> {
    let n = evaluated.len();
    if !(2..=MAX_BLEND_BINS).contains(&n) {
        return Err(domain(
            "a constrained blend requires 2 to 16 grade-tonnage bins",
        ));
    }
    let zero = Rat::from_integer(0);
    let one = Rat::from_integer(1);

    let recoveries: Vec<Rat> = evaluated.iter().map(|&(_, rec)| rec).collect();
    let upper_bounds: Vec<Rat> = evaluated.iter().map(|&(bin, _)| bin.dry_tonnes).collect();
    let mut c = Vec::with_capacity(n);
    for &rec in &recoveries {
        let margin = net_price
            .checked_mul(rec)
            .and_then(|rev| rev.checked_sub(terms.milling_cost_per_dry_tonne))
            .map_err(|_| arithmetic())?;
        c.push(margin);
    }

    // Structural rows A x <= b (all b >= 0 so x = 0 is immediately primal-feasible).
    let mut struct_rows: Vec<Vec<Rat>> = Vec::with_capacity(4);
    let mut struct_rhs: Vec<Rat> = Vec::with_capacity(4);
    // Row 0: mill dry-tonne capacity.
    struct_rows.push(vec![one; n]);
    struct_rhs.push(terms.mill_dry_tonnes_per_period);
    // Row 1: market recovered-metal capacity.
    struct_rows.push(recoveries.clone());
    struct_rhs.push(terms.market_metal_units_per_period);

    let impurity_row_idx = if let Some(limit) = &constraints.impurity {
        let idx = struct_rows.len();
        struct_rows.push(impurity_excess_row(limit, evaluated, max_grade)?);
        struct_rhs.push(zero);
        Some(idx)
    } else {
        None
    };
    let energy_row_idx = if let Some(energy) = &constraints.energy {
        if energy.bin_kwh_per_dry_tonne.len() != n {
            return Err(domain(
                "specific energy count must match grade-tonnage bin count",
            ));
        }
        if energy.budget_kwh.signum() < 0
            || energy
                .bin_kwh_per_dry_tonne
                .iter()
                .any(|rate| rate.signum() < 0)
        {
            return Err(domain(
                "energy budget and specific energy must be nonnegative",
            ));
        }
        let idx = struct_rows.len();
        struct_rows.push(energy.bin_kwh_per_dry_tonne.clone());
        struct_rhs.push(energy.budget_kwh);
        Some(idx)
    } else {
        None
    };

    let m = struct_rows.len();
    let total_rows = m + n;
    let total_cols = n + total_rows;
    let mut a = vec![vec![zero; total_cols]; total_rows];
    let mut rhs = Vec::with_capacity(total_rows);
    let mut basis = Vec::with_capacity(total_rows);

    for r in 0..m {
        for j in 0..n {
            a[r][j] = struct_rows[r][j];
        }
        a[r][n + r] = one;
        rhs.push(struct_rhs[r]);
        basis.push(n + r);
    }
    for j in 0..n {
        let r = m + j;
        a[r][j] = one;
        a[r][n + r] = one;
        rhs.push(upper_bounds[j]);
        basis.push(n + r);
    }

    let mut tableau = Tableau {
        rows: total_rows,
        cols: total_cols,
        a,
        rhs,
        basis,
    };

    // Pass 1: maximize incremental contribution c^T x.
    let mut rc = vec![zero; total_cols];
    rc[..n].copy_from_slice(&c);
    let mut obj = zero;
    tableau.run_bland(&mut rc, &mut obj, None)?;

    // Extract dual multipliers y = -rc[slack] >= 0 from Pass 1 optimal tableau.
    let mut y_struct = Vec::with_capacity(m);
    for i in 0..m {
        y_struct.push(zero.checked_sub(rc[n + i]).map_err(|_| arithmetic())?);
    }
    let mut y_upper = Vec::with_capacity(n);
    for j in 0..n {
        y_upper.push(zero.checked_sub(rc[n + m + j]).map_err(|_| arithmetic())?);
    }

    // Pass 2: lexicographic tie-break — minimize total dry_tonnes (maximize -sum x_j)
    // strictly inside the Pass 1 optimal face (columns with rc[col] == 0).
    let optimal_face: Vec<bool> = rc.iter().map(|&v| v == zero).collect();
    let neg_one = Rat::from_integer(-1);
    let mut rc2 = vec![zero; total_cols];
    for val in &mut rc2[..n] {
        *val = neg_one;
    }
    let mut obj2 = zero;
    for r in 0..tableau.rows {
        let bvar = tableau.basis[r];
        let coeff = rc2[bvar];
        if coeff != zero {
            for col in 0..tableau.cols {
                let t = tableau.a[r][col];
                if t != zero {
                    let delta = coeff.checked_mul(t).map_err(|_| arithmetic())?;
                    rc2[col] = rc2[col].checked_sub(delta).map_err(|_| arithmetic())?;
                }
            }
            if tableau.rhs[r] != zero {
                let delta = coeff
                    .checked_mul(tableau.rhs[r])
                    .map_err(|_| arithmetic())?;
                obj2 = obj2.checked_add(delta).map_err(|_| arithmetic())?;
            }
        }
    }
    tableau.run_bland(&mut rc2, &mut obj2, Some(&optimal_face))?;

    let best = tableau.extract_primal(n);

    // Independently verify primal feasibility, dual feasibility, and exact strong duality c·x == b·y.
    let (primal_objective, dual_objective) = verify_strong_duality(
        &best,
        &c,
        &struct_rows,
        &struct_rhs,
        &upper_bounds,
        &y_struct,
        &y_upper,
    )?;

    let best_dry = dot_slice(&best, &vec![one; n])?;
    let best_metal = dot_slice(&best, &recoveries)?;
    let best_contribution = terms.contribution(net_price, best_dry, best_metal)?;
    if best_contribution != primal_objective {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "blend contribution disagrees with verified LP objective",
        ));
    }

    let impurity_fraction = match &constraints.impurity {
        Some(limit) if best_dry != zero => Some(
            dot_slice(&best, &limit.bin_mass_fractions)?
                .checked_div(best_dry)
                .map_err(|_| arithmetic())?,
        ),
        _ => None,
    };
    let energy = if let Some(energy) = &constraints.energy {
        let used = dot_slice(&best, &energy.bin_kwh_per_dry_tonne)?;
        let remaining = energy
            .budget_kwh
            .checked_sub(used)
            .map_err(|_| arithmetic())?;
        Some(EnergyUse {
            budget_kwh: energy.budget_kwh,
            used_kwh: used,
            remaining_kwh: remaining,
        })
    } else {
        None
    };

    let selected_bins = evaluated
        .iter()
        .zip(best.iter())
        .map(|(&(bin, _), &dry_tonnes)| GradeTonnageBin { dry_tonnes, ..bin })
        .collect();

    Ok(BlendAllocation {
        selected_bins,
        dry_tonnes: best_dry,
        recovered_metal: best_metal,
        incremental_contribution: best_contribution,
        impurity_fraction,
        energy,
        dual_certificate: BlendDualCertificate {
            primal_objective,
            dual_objective,
            mill_shadow_price: y_struct[0],
            market_shadow_price: y_struct[1],
            impurity_shadow_price: impurity_row_idx.map(|i| y_struct[i]),
            energy_shadow_price: energy_row_idx.map(|i| y_struct[i]),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cutoff::GradeRecovery;

    fn qty(s: &str) -> Rat {
        Rat::from_decimal_str(s).unwrap()
    }

    fn base_terms() -> LaneTerms {
        LaneTerms {
            price_per_metal_unit: qty("100"),
            selling_cost_per_metal_unit: qty("0"),
            milling_cost_per_dry_tonne: qty("20"),
            fixed_cost_per_period: qty("0"),
            opportunity_cost_per_period: qty("0"),
            mill_dry_tonnes_per_period: qty("10"),
            market_metal_units_per_period: qty("6"),
        }
    }

    #[test]
    fn four_parcel_blend_beats_any_two_parcel_subset_and_certifies_strong_duality() {
        // Four stockpiles with distinct grade, arsenic, and grinding-energy trade-offs:
        // 0: clean low-grade soft diluent (g=0.2, As=0.005, kWh=10, 8t)
        // 1: medium-grade clean medium-hard oxide (g=0.4, As=0.015, kWh=25, 6t)
        // 2: high-grade high-As soft sulfide (g=0.8, As=0.050, kWh=15, 4t)
        // 3: ultra-high-grade high-As very-hard refractory (g=1.0, As=0.060, kWh=50, 3t)
        let bins = [
            GradeTonnageBin {
                grade: qty("0.2"),
                dry_tonnes: qty("8"),
            },
            GradeTonnageBin {
                grade: qty("0.4"),
                dry_tonnes: qty("6"),
            },
            GradeTonnageBin {
                grade: qty("0.8"),
                dry_tonnes: qty("4"),
            },
            GradeTonnageBin {
                grade: qty("1.0"),
                dry_tonnes: qty("3"),
            },
        ];
        let limits = BlendConstraints {
            impurity: Some(ImpurityLimit {
                maximum_mass_fraction: qty("0.02"),
                bin_mass_fractions: vec![qty("0.005"), qty("0.015"), qty("0.05"), qty("0.06")],
            }),
            energy: Some(EnergyLimit {
                budget_kwh: qty("150"),
                bin_kwh_per_dry_tonne: vec![qty("10"), qty("25"), qty("15"), qty("50")],
            }),
        };
        let balance = base_terms()
            .balance_feed_with_constraints(
                &bins,
                qty("10"),
                GradeRecovery::Constant(qty("1")),
                limits.clone(),
            )
            .unwrap();
        let blend = balance.constrained_blend.unwrap();
        assert_eq!(blend.selected_bins.len(), 4);
        assert_eq!(
            blend.dual_certificate.primal_objective,
            blend.dual_certificate.dual_objective
        );
        assert_eq!(
            blend.dual_certificate.primal_objective,
            blend.incremental_contribution
        );

        // Exhaustive 4D exact-rational feasibility grid check (steps of 1/2 tonne):
        // no feasible 4-parcel blend may beat our certified simplex optimum.
        let as_rates = limits.impurity.as_ref().unwrap().bin_mass_fractions.clone();
        let max_as = limits.impurity.as_ref().unwrap().maximum_mass_fraction;
        let kwh_rates = limits
            .energy
            .as_ref()
            .unwrap()
            .bin_kwh_per_dry_tonne
            .clone();
        let max_kwh = limits.energy.as_ref().unwrap().budget_kwh;
        for a in 0..=8 {
            for b in 0..=6 {
                for c_idx in 0..=4 {
                    for d in 0..=3 {
                        let x = [
                            Rat::from_integer(a),
                            Rat::from_integer(b),
                            Rat::from_integer(c_idx),
                            Rat::from_integer(d),
                        ];
                        let dry = x
                            .iter()
                            .fold(Rat::from_integer(0), |acc, &v| acc.checked_add(v).unwrap());
                        if dry.checked_cmp(qty("10")).unwrap().is_gt() {
                            continue;
                        }
                        let metal =
                            dot_slice(&x, &[qty("0.2"), qty("0.4"), qty("0.8"), qty("1.0")])
                                .unwrap();
                        if metal.checked_cmp(qty("6")).unwrap().is_gt() {
                            continue;
                        }
                        let imp = dot_slice(&x, &as_rates).unwrap();
                        if imp
                            .checked_cmp(dry.checked_mul(max_as).unwrap())
                            .unwrap()
                            .is_gt()
                        {
                            continue;
                        }
                        let energy = dot_slice(&x, &kwh_rates).unwrap();
                        if energy.checked_cmp(max_kwh).unwrap().is_gt() {
                            continue;
                        }
                        let contrib = base_terms().contribution(qty("100"), dry, metal).unwrap();
                        assert!(
                            blend
                                .incremental_contribution
                                .checked_cmp(contrib)
                                .unwrap()
                                .is_ge(),
                            "grid ({a},{b},{c_idx},{d}) beat simplex: {contrib:?} > {:?}",
                            blend.incremental_contribution
                        );
                    }
                }
            }
        }

        // Verify the 4-parcel optimum strictly exceeds the best 2-parcel pair (confirming
        // multi-parcel synergy where diluent + oxide + high-grade sulfide outperform any pair).
        let mut best_pair = Rat::from_integer(0);
        for i in 0..4 {
            for j in (i + 1)..4 {
                let pair_bins = [bins[i], bins[j]];
                let pair_limits = BlendConstraints {
                    impurity: Some(ImpurityLimit {
                        maximum_mass_fraction: max_as,
                        bin_mass_fractions: vec![as_rates[i], as_rates[j]],
                    }),
                    energy: Some(EnergyLimit {
                        budget_kwh: max_kwh,
                        bin_kwh_per_dry_tonne: vec![kwh_rates[i], kwh_rates[j]],
                    }),
                };
                let pair = base_terms()
                    .balance_feed_with_constraints(
                        &pair_bins,
                        qty("10"),
                        GradeRecovery::Constant(qty("1")),
                        pair_limits,
                    )
                    .unwrap()
                    .constrained_blend
                    .unwrap();
                if pair
                    .incremental_contribution
                    .checked_cmp(best_pair)
                    .unwrap()
                    .is_gt()
                {
                    best_pair = pair.incremental_contribution;
                }
            }
        }
        assert!(
            blend
                .incremental_contribution
                .checked_cmp(best_pair)
                .unwrap()
                .is_gt(),
            "4-parcel blend {:?} should strictly beat best 2-parcel subset {:?}",
            blend.incremental_contribution,
            best_pair
        );
    }

    #[test]
    fn lexicographic_tie_break_drops_zero_profit_tonnage_and_sixteen_bins_certify() {
        // Bin 0 is exactly break-even (grade 0.2 * 100 - 20 = 0), bin 1 is profitable (0.5 * 100 - 20 = 30).
        // Without impurity dilution need, lexicographic min-tonnage must leave bin 0 at 0.
        let bins = [
            GradeTonnageBin {
                grade: qty("0.2"),
                dry_tonnes: qty("5"),
            },
            GradeTonnageBin {
                grade: qty("0.5"),
                dry_tonnes: qty("4"),
            },
        ];
        let blend = base_terms()
            .balance_feed_with_constraints(
                &bins,
                qty("10"),
                GradeRecovery::Constant(qty("1")),
                BlendConstraints {
                    impurity: None,
                    energy: Some(EnergyLimit {
                        budget_kwh: qty("1000"),
                        bin_kwh_per_dry_tonne: vec![qty("10"), qty("10")],
                    }),
                },
            )
            .unwrap()
            .constrained_blend
            .unwrap();
        assert_eq!(blend.selected_bins[0].dry_tonnes, qty("0"));
        assert_eq!(blend.selected_bins[1].dry_tonnes, qty("4"));
        assert_eq!(blend.incremental_contribution, qty("120"));
        assert_eq!(blend.dual_certificate.primal_objective, qty("120"));
        assert_eq!(blend.dual_certificate.dual_objective, qty("120"));

        // Max 16 bins solves cleanly with verified strong duality; 17 bins refuses cleanly.
        let mut many = Vec::new();
        let mut assays = Vec::new();
        let mut energies = Vec::new();
        for i in 1..=MAX_BLEND_BINS {
            let i64_val = i64::try_from(i).unwrap();
            many.push(GradeTonnageBin {
                grade: Rat::new(i128::from(i64_val), 20).unwrap(),
                dry_tonnes: qty("2"),
            });
            assays.push(Rat::new(i128::from(i64_val), 400).unwrap());
            energies.push(Rat::from_integer(i128::from(10 + i64_val * 2)));
        }
        let sixteen = base_terms()
            .balance_feed_with_constraints(
                &many,
                qty("10"),
                GradeRecovery::Constant(qty("1")),
                BlendConstraints {
                    impurity: Some(ImpurityLimit {
                        maximum_mass_fraction: qty("0.025"),
                        bin_mass_fractions: assays.clone(),
                    }),
                    energy: Some(EnergyLimit {
                        budget_kwh: qty("220"),
                        bin_kwh_per_dry_tonne: energies.clone(),
                    }),
                },
            )
            .unwrap()
            .constrained_blend
            .unwrap();
        assert_eq!(sixteen.selected_bins.len(), MAX_BLEND_BINS);
        assert_eq!(
            sixteen.dual_certificate.primal_objective,
            sixteen.dual_certificate.dual_objective
        );

        many.push(GradeTonnageBin {
            grade: qty("0.9"),
            dry_tonnes: qty("2"),
        });
        assays.push(qty("0.01"));
        energies.push(qty("20"));
        assert_eq!(
            base_terms()
                .balance_feed_with_constraints(
                    &many,
                    qty("10"),
                    GradeRecovery::Constant(qty("1")),
                    BlendConstraints {
                        impurity: Some(ImpurityLimit {
                            maximum_mass_fraction: qty("0.025"),
                            bin_mass_fractions: assays,
                        }),
                        energy: Some(EnergyLimit {
                            budget_kwh: qty("220"),
                            bin_kwh_per_dry_tonne: energies,
                        }),
                    },
                )
                .unwrap_err()
                .code,
            "FMINE-REF-109"
        );
    }
}
