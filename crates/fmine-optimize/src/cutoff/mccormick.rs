//! DESIGN (BD-252, plan §15.5 item 3 & §15.11 `GATE-PUSH-BLEND`): exact rational
//! multi-period stockpile ore-blending comparing fixed-grade binned LPs against an
//! exact McCormick bilinear relaxation upper bound (`z = g·r`, `Q = g·I`), with exact
//! nonlinear homogeneous-mixing replay of the binned schedule and standard MPS export
//! for lab-lane HiGHS oracle parity checks (`≤ 1e-7`; bins vs McCormick `≤ 1%`).
//! Determinism: BitwisePortable

use std::fmt::Write as _;

use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::exact_feas::{LinearMaximumError, MAX_VARIABLES, Rat, maximize_nonnegative};

use super::{arithmetic, compare, domain};

const ZERO: Rat = Rat::from_integer(0);
const ONE: Rat = Rat::from_integer(1);

/// Maximum planning periods admitted in one exact stockpile-blend comparison.
pub const MAX_STOCKPILE_PERIODS: usize = 6;
/// Maximum grade-bin classes admitted in one exact stockpile-blend comparison.
pub const MAX_STOCKPILE_BINS: usize = 12;
/// Maximum mined parcels per period admitted in one exact stockpile-blend comparison.
pub const MAX_PARCELS_PER_PERIOD: usize = 16;

/// One mined ore parcel arriving in a planning period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StockpileParcel {
    /// Contained metal units per dry metric tonne (`>= 0`).
    pub grade: Rat,
    /// Maximum available dry metric tonnes in this period (`>= 0`).
    pub dry_tonnes: Rat,
    /// Variable mining cost per dry metric tonne (`>= 0`, declared currency).
    pub mining_cost_per_dry_tonne: Rat,
}

/// Economic and physical limits for one planning period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockpilePeriod {
    /// Positive present-value discount factor `df_t > 0`.
    pub discount_factor: Rat,
    /// Net selling price per recovered metal unit (`price - selling_cost > 0`).
    pub net_price_per_metal_unit: Rat,
    /// Constant metallurgical recovery fraction in `(0, 1]`.
    pub recovery_fraction: Rat,
    /// Variable milling cost per dry metric tonne (`>= 0`).
    pub milling_cost_per_dry_tonne: Rat,
    /// Variable stockpile rehandle cost per reclaimed dry tonne (`>= 0`).
    pub rehandle_cost_per_dry_tonne: Rat,
    /// Mill throughput capacity in dry metric tonnes (`>= 0`).
    pub mill_dry_tonnes_cap: Rat,
    /// Optional recovered-metal market cap (`>= 0`).
    pub market_metal_cap: Option<Rat>,
    /// Optional minimum mill feed head grade (`>= 0`).
    pub min_mill_head_grade: Option<Rat>,
    /// Optional maximum mill feed head grade (`>= 0`).
    pub max_mill_head_grade: Option<Rat>,
    /// Ore parcels available in this period.
    pub parcels: Vec<StockpileParcel>,
}

/// One fixed grade-bin class `[min_grade, max_grade]` with optional opening stock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StockpileGradeBin {
    /// Inclusive lower grade bound `g_L >= 0`.
    pub min_grade: Rat,
    /// Inclusive upper grade bound `g_U >= g_L`.
    pub max_grade: Rat,
    /// Optional fixed nominal grade in `[min_grade, max_grade]` for the binned LP.
    /// When `None`, the solver uses the exact available-tonnage-weighted average grade
    /// of opening stock and parcels assigned to this bin (or midpoint if empty).
    pub nominal_grade: Option<Rat>,
    /// Opening dry tonnes in this bin before period 0 (`>= 0`).
    pub opening_dry_tonnes: Rat,
    /// Opening grade in `[min_grade, max_grade]` (ignored when `opening_dry_tonnes == 0`).
    pub opening_grade: Rat,
}

/// Complete multi-period stockpile blending problem over `K` grade-bin classes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockpileBlendProblem {
    pub periods: Vec<StockpilePeriod>,
    pub bins: Vec<StockpileGradeBin>,
    /// Total stockpile inventory capacity across all bins (`>= Σ opening_dry_tonnes`).
    pub total_stockpile_capacity: Rat,
}

/// Exact rational LP formulation `max c·x  s.t.  A x <= b, x >= 0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExactLpFormulation {
    pub col_names: Vec<String>,
    pub row_names: Vec<String>,
    pub rows: Vec<Vec<Rat>>,
    pub rhs: Vec<Rat>,
    pub objective: Vec<Rat>,
}

impl ExactLpFormulation {
    /// Render this maximization LP as free-format MPS (`MIN -c·x` s.t. `A x <= b, x >= 0`)
    /// compatible with `scripts/oracle/highs_lp.py` and standard MPS solvers.
    pub fn to_mps(&self, problem_name: &str) -> String {
        fn fmt_rat_decimal(r: Rat) -> String {
            // Print exact decimal when terminating in base 10, else high-precision 17-digit scientific
            // (exact f64 round-trip for HiGHS lab-lane verification).
            if r.den() == 1 {
                return r.num().to_string();
            }
            let num = r.num() as f64;
            let den = r.den() as f64;
            format!("{:.17e}", num / den)
        }

        let mut out = String::new();
        let _ = writeln!(out, "NAME          {problem_name}");
        let _ = writeln!(out, "ROWS");
        let _ = writeln!(out, " N  OBJ");
        for name in &self.row_names {
            let _ = writeln!(out, " L  {name}");
        }
        let _ = writeln!(out, "COLUMNS");
        for (j, col) in self.col_names.iter().enumerate() {
            let mut emitted = false;
            if let Ok(neg_c) = self.objective[j].checked_neg()
                && neg_c != ZERO
            {
                let _ = writeln!(out, "    {col} OBJ {}", fmt_rat_decimal(neg_c));
                emitted = true;
            }
            for (i, row) in self.rows.iter().enumerate() {
                if row[j] != ZERO {
                    let _ = writeln!(
                        out,
                        "    {col} {} {}",
                        self.row_names[i],
                        fmt_rat_decimal(row[j])
                    );
                    emitted = true;
                }
            }
            if !emitted {
                let _ = writeln!(out, "    {col} OBJ 0");
            }
        }
        let _ = writeln!(out, "RHS");
        for (i, &b) in self.rhs.iter().enumerate() {
            if b != ZERO {
                let _ = writeln!(out, "    RHS1 {} {}", self.row_names[i], fmt_rat_decimal(b));
            }
        }
        let _ = writeln!(out, "ENDATA");
        out
    }
}

/// Exact period-by-period tonnage decisions of one schedule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodBlendDecision {
    pub direct_mill_tonnes: Vec<Rat>,
    pub to_stockpile_tonnes: Vec<Rat>,
    pub reclaim_tonnes: Vec<Rat>,
}

/// Exact nonlinear homogeneous-mixing replay outcome for one tonnage schedule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BilinearReplayReport {
    pub exact_npv: Rat,
    pub feasible: bool,
    pub violated_constraints: Vec<String>,
    /// Reclaimed metal `z_{t,k} = g_{t,k} · r_{t,k}` per period and bin under exact mixing.
    pub reclaimed_metal: Vec<Vec<Rat>>,
    /// Closing stockpile tonnes `I_{t,k}` per period and bin.
    pub closing_tonnes: Vec<Vec<Rat>>,
    /// Closing stockpile contained metal `Q_{t,k}` per period and bin.
    pub closing_metal: Vec<Vec<Rat>>,
}

/// Certified comparison between the fixed-grade binned LP (with exact bilinear replay)
/// and the exact McCormick bilinear relaxation upper bound (`GATE-PUSH-BLEND`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockpileBlendComparison {
    /// Nominal grades actually used for each bin in the fixed-grade binned LP.
    pub nominal_bin_grades: Vec<Rat>,
    /// Optimal objective of the fixed-grade binned LP (linear proxy).
    pub binned_lp_objective: Rat,
    /// Exact bilinear-mixing replay of the binned LP's optimal tonnage schedule.
    pub binned_replay: BilinearReplayReport,
    /// Certified global upper bound from the exact rational McCormick relaxation LP.
    pub mccormick_upper_bound: Rat,
    /// Exact gap `mccormick_upper_bound - binned_replay.exact_npv` (`>= 0` when feasible).
    pub absolute_gap: Rat,
    /// Exact relative gap `absolute_gap / mccormick_upper_bound` (`None` when bound `<= 0`).
    pub relative_gap: Option<Rat>,
    /// `true` iff exact replay is feasible, `binned_replay.exact_npv <= mccormick_upper_bound`,
    /// and relative gap is `<= 1/100` (1% `GATE-PUSH-BLEND` threshold).
    pub meets_one_percent_gate: bool,
    pub binned_schedule: Vec<PeriodBlendDecision>,
    pub mccormick_schedule: Vec<PeriodBlendDecision>,
    pub binned_lp: ExactLpFormulation,
    pub mccormick_lp: ExactLpFormulation,
}

fn r_add(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_add(b).map_err(|_| arithmetic())
}

fn r_sub(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_sub(b).map_err(|_| arithmetic())
}

fn r_mul(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_mul(b).map_err(|_| arithmetic())
}

fn r_div(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    a.checked_div(b).map_err(|_| arithmetic())
}

fn r_min(a: Rat, b: Rat) -> Result<Rat, Refusal> {
    if compare(a, b)?.is_le() { Ok(a) } else { Ok(b) }
}

/// Partition `[min_grade, max_grade]` into `bin_count` equal-width contiguous grade bins
/// with zero opening stock, for systematic `K = 1, 2, 4, 8` refinement studies.
///
/// # Errors
/// Refuses invalid bin counts (`0` or `> MAX_STOCKPILE_BINS`), negative grades, or `min > max`.
pub fn uniform_grade_bins(
    min_grade: Rat,
    max_grade: Rat,
    bin_count: usize,
) -> Result<Vec<StockpileGradeBin>, Refusal> {
    if bin_count == 0 || bin_count > MAX_STOCKPILE_BINS {
        return Err(domain("stockpile bin count must be in 1..=12"));
    }
    if min_grade.signum() < 0 || compare(min_grade, max_grade)?.is_gt() {
        return Err(domain(
            "grade bin span requires 0 <= min_grade <= max_grade",
        ));
    }
    let width = r_div(
        r_sub(max_grade, min_grade)?,
        Rat::from_integer(bin_count as i128),
    )?;
    let mut bins = Vec::with_capacity(bin_count);
    for k in 0..bin_count {
        let lo = r_add(min_grade, r_mul(width, Rat::from_integer(k as i128))?)?;
        let hi = if k + 1 == bin_count {
            max_grade
        } else {
            r_add(min_grade, r_mul(width, Rat::from_integer((k + 1) as i128))?)?
        };
        bins.push(StockpileGradeBin {
            min_grade: lo,
            max_grade: hi,
            nominal_grade: None,
            opening_dry_tonnes: ZERO,
            opening_grade: lo,
        });
    }
    Ok(bins)
}

struct ValidatedProblem {
    parcel_bin: Vec<Vec<usize>>,
    nominal_grades: Vec<Rat>,
    opening_metal: Vec<Rat>,
    r_max: Vec<Vec<Rat>>,
    s_max: Vec<Vec<Rat>>,
}

fn validate_problem(problem: &StockpileBlendProblem) -> Result<ValidatedProblem, Refusal> {
    if problem.periods.is_empty() || problem.periods.len() > MAX_STOCKPILE_PERIODS {
        return Err(domain("stockpile blend requires 1 to 6 periods"));
    }
    if problem.bins.is_empty() || problem.bins.len() > MAX_STOCKPILE_BINS {
        return Err(domain("stockpile blend requires 1 to 12 grade bins"));
    }
    if problem.total_stockpile_capacity.signum() < 0 {
        return Err(domain("total stockpile capacity must be nonnegative"));
    }

    let k_count = problem.bins.len();
    let mut total_opening = ZERO;
    let mut opening_metal = Vec::with_capacity(k_count);
    for bin in &problem.bins {
        if bin.min_grade.signum() < 0 || compare(bin.min_grade, bin.max_grade)?.is_gt() {
            return Err(domain(
                "each grade bin requires 0 <= min_grade <= max_grade",
            ));
        }
        if bin.opening_dry_tonnes.signum() < 0 {
            return Err(domain("opening stockpile tonnes must be nonnegative"));
        }
        if bin.opening_dry_tonnes.signum() > 0
            && (compare(bin.opening_grade, bin.min_grade)?.is_lt()
                || compare(bin.opening_grade, bin.max_grade)?.is_gt())
        {
            return Err(domain(
                "opening stockpile grade must lie inside its declared bin interval",
            ));
        }
        if let Some(nom) = bin.nominal_grade
            && (compare(nom, bin.min_grade)?.is_lt() || compare(nom, bin.max_grade)?.is_gt())
        {
            return Err(domain(
                "declared bin nominal grade must lie inside [min_grade, max_grade]",
            ));
        }
        total_opening = r_add(total_opening, bin.opening_dry_tonnes)?;
        let q0 = if bin.opening_dry_tonnes.signum() > 0 {
            r_mul(bin.opening_dry_tonnes, bin.opening_grade)?
        } else {
            ZERO
        };
        opening_metal.push(q0);
    }
    if compare(total_opening, problem.total_stockpile_capacity)?.is_gt() {
        return Err(domain(
            "opening stockpile tonnes exceed total stockpile capacity",
        ));
    }

    let mut parcel_bin = Vec::with_capacity(problem.periods.len());
    let mut bin_avail_tonnes: Vec<Rat> = problem
        .bins
        .iter()
        .map(|bin| bin.opening_dry_tonnes)
        .collect();
    let mut bin_avail_metal = opening_metal.clone();

    for period in &problem.periods {
        if period.discount_factor.signum() <= 0 {
            return Err(domain("period discount factor must be positive"));
        }
        if period.net_price_per_metal_unit.signum() <= 0 {
            return Err(domain("net selling price per metal unit must be positive"));
        }
        if period.recovery_fraction.signum() <= 0 || compare(period.recovery_fraction, ONE)?.is_gt()
        {
            return Err(domain("recovery fraction must lie in (0, 1]"));
        }
        if period.milling_cost_per_dry_tonne.signum() < 0
            || period.rehandle_cost_per_dry_tonne.signum() < 0
            || period.mill_dry_tonnes_cap.signum() < 0
        {
            return Err(domain("period costs and mill capacity must be nonnegative"));
        }
        if let Some(cap) = period.market_metal_cap
            && cap.signum() < 0
        {
            return Err(domain("market metal cap must be nonnegative"));
        }
        if let Some(lo) = period.min_mill_head_grade
            && lo.signum() < 0
        {
            return Err(domain("minimum mill head grade must be nonnegative"));
        }
        if let Some(hi) = period.max_mill_head_grade
            && hi.signum() < 0
        {
            return Err(domain("maximum mill head grade must be nonnegative"));
        }
        if let (Some(lo), Some(hi)) = (period.min_mill_head_grade, period.max_mill_head_grade)
            && compare(lo, hi)?.is_gt()
        {
            return Err(domain(
                "min_mill_head_grade must not exceed max_mill_head_grade",
            ));
        }
        if period.parcels.is_empty() || period.parcels.len() > MAX_PARCELS_PER_PERIOD {
            return Err(domain("each period requires 1 to 16 mined parcels"));
        }

        let mut period_bins = Vec::with_capacity(period.parcels.len());
        for parcel in &period.parcels {
            if parcel.grade.signum() < 0
                || parcel.dry_tonnes.signum() < 0
                || parcel.mining_cost_per_dry_tonne.signum() < 0
            {
                return Err(domain(
                    "parcel grade, tonnage, and mining cost must be nonnegative",
                ));
            }
            // Assign each parcel deterministically to the first bin containing its grade.
            let assigned = problem
                .bins
                .iter()
                .position(|bin| {
                    compare(parcel.grade, bin.min_grade)
                        .map(|o| o.is_ge())
                        .unwrap_or(false)
                        && compare(parcel.grade, bin.max_grade)
                            .map(|o| o.is_le())
                            .unwrap_or(false)
                })
                .ok_or_else(|| {
                    domain("every parcel grade must fall inside a declared stockpile grade bin")
                })?;
            period_bins.push(assigned);
            bin_avail_tonnes[assigned] = r_add(bin_avail_tonnes[assigned], parcel.dry_tonnes)?;
            bin_avail_metal[assigned] = r_add(
                bin_avail_metal[assigned],
                r_mul(parcel.dry_tonnes, parcel.grade)?,
            )?;
        }
        parcel_bin.push(period_bins);
    }

    let two = Rat::from_integer(2);
    let mut nominal_grades = Vec::with_capacity(k_count);
    for k in 0..k_count {
        let bin = problem.bins[k];
        let nom = if let Some(explicit) = bin.nominal_grade {
            explicit
        } else if bin_avail_tonnes[k].signum() > 0 {
            r_div(bin_avail_metal[k], bin_avail_tonnes[k])?
        } else {
            r_div(r_add(bin.min_grade, bin.max_grade)?, two)?
        };
        nominal_grades.push(nom);
    }

    // Tight provably valid per-period per-bin upper bounds R_{max,t,k} and S_{max,t,k}.
    let t_count = problem.periods.len();
    let mut r_max = vec![vec![ZERO; k_count]; t_count];
    let mut s_max = vec![vec![ZERO; k_count]; t_count];
    let mut cumulative_supply: Vec<Rat> = problem
        .bins
        .iter()
        .map(|bin| bin.opening_dry_tonnes)
        .collect();
    for (t, period) in problem.periods.iter().enumerate() {
        for (p, parcel) in period.parcels.iter().enumerate() {
            let k = parcel_bin[t][p];
            cumulative_supply[k] = r_add(cumulative_supply[k], parcel.dry_tonnes)?;
        }
        for k in 0..k_count {
            r_max[t][k] = r_min(period.mill_dry_tonnes_cap, cumulative_supply[k])?;
            s_max[t][k] = r_min(problem.total_stockpile_capacity, cumulative_supply[k])?;
        }
    }

    Ok(ValidatedProblem {
        parcel_bin,
        nominal_grades,
        opening_metal,
        r_max,
        s_max,
    })
}

fn solve_lp(lp: &ExactLpFormulation) -> Result<(Vec<Rat>, Rat), Refusal> {
    if lp.col_names.len() > MAX_VARIABLES || lp.rows.len() > MAX_VARIABLES {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "stockpile blend LP exceeds exact rational solver dimension cap (256)",
        ));
    }
    let solved =
        maximize_nonnegative(&lp.rows, &lp.rhs, &lp.objective).map_err(|err| match err {
            LinearMaximumError::Infeasible => Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "stockpile blend LP is infeasible",
            ),
            LinearMaximumError::Uncertified(msg) => {
                Refusal::new(RefusalCode::NumericalCertificateFailed207, msg)
            }
        })?;
    Ok((solved.variables, solved.objective))
}

struct LpBuilder {
    col_names: Vec<String>,
    row_names: Vec<String>,
    rows: Vec<Vec<Rat>>,
    rhs: Vec<Rat>,
    objective: Vec<Rat>,
}

impl LpBuilder {
    fn new() -> Self {
        Self {
            col_names: Vec::new(),
            row_names: Vec::new(),
            rows: Vec::new(),
            rhs: Vec::new(),
            objective: Vec::new(),
        }
    }

    fn add_col(&mut self, name: String, obj: Rat) -> usize {
        let idx = self.col_names.len();
        self.col_names.push(name);
        self.objective.push(obj);
        idx
    }

    fn add_row(&mut self, name: String, entries: &[(usize, Rat)], rhs: Rat) -> Result<(), Refusal> {
        let mut row = vec![ZERO; self.col_names.len()];
        for &(col, val) in entries {
            row[col] = r_add(row[col], val)?;
        }
        self.row_names.push(name);
        self.rows.push(row);
        self.rhs.push(rhs);
        Ok(())
    }

    fn finish(self) -> ExactLpFormulation {
        ExactLpFormulation {
            col_names: self.col_names,
            row_names: self.row_names,
            rows: self.rows,
            rhs: self.rhs,
            objective: self.objective,
        }
    }
}

struct BuiltLp {
    lp: ExactLpFormulation,
    x_col: Vec<Vec<usize>>,
    s_col: Vec<Vec<usize>>,
    r_col: Vec<Vec<usize>>,
}

fn build_binned_lp(
    problem: &StockpileBlendProblem,
    val: &ValidatedProblem,
) -> Result<BuiltLp, Refusal> {
    let t_count = problem.periods.len();
    let k_count = problem.bins.len();
    let mut b = LpBuilder::new();
    let mut x_col = Vec::with_capacity(t_count);
    let mut s_col = Vec::with_capacity(t_count);
    let mut r_col = Vec::with_capacity(t_count);

    for (t, period) in problem.periods.iter().enumerate() {
        let metal_rev = r_mul(period.net_price_per_metal_unit, period.recovery_fraction)?;
        let mut xt = Vec::with_capacity(period.parcels.len());
        let mut st = Vec::with_capacity(period.parcels.len());
        for (p, parcel) in period.parcels.iter().enumerate() {
            let x_net = r_sub(
                r_sub(
                    r_mul(metal_rev, parcel.grade)?,
                    period.milling_cost_per_dry_tonne,
                )?,
                parcel.mining_cost_per_dry_tonne,
            )?;
            let x_obj = r_mul(period.discount_factor, x_net)?;
            xt.push(b.add_col(format!("X_{t}_{p}"), x_obj));

            let s_obj = r_mul(period.discount_factor, parcel.mining_cost_per_dry_tonne)?
                .checked_neg()
                .map_err(|_| arithmetic())?;
            st.push(b.add_col(format!("S_{t}_{p}"), s_obj));
        }
        let mut rt = Vec::with_capacity(k_count);
        for k in 0..k_count {
            let r_net = r_sub(
                r_sub(
                    r_mul(metal_rev, val.nominal_grades[k])?,
                    period.milling_cost_per_dry_tonne,
                )?,
                period.rehandle_cost_per_dry_tonne,
            )?;
            let r_obj = r_mul(period.discount_factor, r_net)?;
            rt.push(b.add_col(format!("R_{t}_{k}"), r_obj));
        }
        x_col.push(xt);
        s_col.push(st);
        r_col.push(rt);
    }

    let neg_one = Rat::from_integer(-1);
    for (t, period) in problem.periods.iter().enumerate() {
        // Parcel availability: x_{t,p} + s_{t,p} <= A_{t,p}
        for (p, parcel) in period.parcels.iter().enumerate() {
            b.add_row(
                format!("AV_{t}_{p}"),
                &[(x_col[t][p], ONE), (s_col[t][p], ONE)],
                parcel.dry_tonnes,
            )?;
        }
        // Mill tonnage cap: Σ x_{t,p} + Σ r_{t,k} <= M_t
        let mut mill_row = Vec::with_capacity(period.parcels.len() + k_count);
        for &col in &x_col[t] {
            mill_row.push((col, ONE));
        }
        for &col in &r_col[t] {
            mill_row.push((col, ONE));
        }
        b.add_row(format!("MILL_{t}"), &mill_row, period.mill_dry_tonnes_cap)?;

        // Optional market recovered metal cap
        if let Some(cap) = period.market_metal_cap {
            let mut mkt_row = Vec::with_capacity(period.parcels.len() + k_count);
            for (p, parcel) in period.parcels.iter().enumerate() {
                mkt_row.push((x_col[t][p], r_mul(period.recovery_fraction, parcel.grade)?));
            }
            for k in 0..k_count {
                mkt_row.push((
                    r_col[t][k],
                    r_mul(period.recovery_fraction, val.nominal_grades[k])?,
                ));
            }
            b.add_row(format!("MKT_{t}"), &mkt_row, cap)?;
        }

        // Optional minimum mill head grade
        if let Some(g_min) = period.min_mill_head_grade {
            let mut row = Vec::with_capacity(period.parcels.len() + k_count);
            for (p, parcel) in period.parcels.iter().enumerate() {
                row.push((x_col[t][p], r_sub(g_min, parcel.grade)?));
            }
            for k in 0..k_count {
                row.push((r_col[t][k], r_sub(g_min, val.nominal_grades[k])?));
            }
            b.add_row(format!("GMIN_{t}"), &row, ZERO)?;
        }

        // Optional maximum mill head grade
        if let Some(g_max) = period.max_mill_head_grade {
            let mut row = Vec::with_capacity(period.parcels.len() + k_count);
            for (p, parcel) in period.parcels.iter().enumerate() {
                row.push((x_col[t][p], r_sub(parcel.grade, g_max)?));
            }
            for k in 0..k_count {
                row.push((r_col[t][k], r_sub(val.nominal_grades[k], g_max)?));
            }
            b.add_row(format!("GMAX_{t}"), &row, ZERO)?;
        }

        // Per-bin nonnegativity of closing inventory: -ΔI_{t,k} <= I_{0,k}
        let mut total_inv_row = Vec::new();
        let mut total_open = ZERO;
        for k in 0..k_count {
            let mut neg_inv = Vec::new();
            for tau in 0..=t {
                for p in 0..problem.periods[tau].parcels.len() {
                    if val.parcel_bin[tau][p] == k {
                        neg_inv.push((s_col[tau][p], neg_one));
                        total_inv_row.push((s_col[tau][p], ONE));
                    }
                }
                neg_inv.push((r_col[tau][k], ONE));
                total_inv_row.push((r_col[tau][k], neg_one));
            }
            b.add_row(
                format!("INVL_{t}_{k}"),
                &neg_inv,
                problem.bins[k].opening_dry_tonnes,
            )?;
            total_open = r_add(total_open, problem.bins[k].opening_dry_tonnes)?;
        }
        // Global stockpile capacity: Σ_k ΔI_{t,k} <= S_max_total - Σ_k I_{0,k}
        b.add_row(
            format!("SCAP_{t}"),
            &total_inv_row,
            r_sub(problem.total_stockpile_capacity, total_open)?,
        )?;
    }

    Ok(BuiltLp {
        lp: b.finish(),
        x_col,
        s_col,
        r_col,
    })
}

fn build_mccormick_lp(
    problem: &StockpileBlendProblem,
    val: &ValidatedProblem,
) -> Result<BuiltLp, Refusal> {
    let t_count = problem.periods.len();
    let k_count = problem.bins.len();
    let mut b = LpBuilder::new();
    let mut x_col = Vec::with_capacity(t_count);
    let mut s_col = Vec::with_capacity(t_count);
    let mut r_col = Vec::with_capacity(t_count);
    let mut z_col: Vec<Vec<Option<usize>>> = Vec::with_capacity(t_count);
    let mut d_col: Vec<Vec<Option<usize>>> = Vec::with_capacity(t_count);

    for (t, period) in problem.periods.iter().enumerate() {
        let metal_rev = r_mul(period.net_price_per_metal_unit, period.recovery_fraction)?;
        let mut xt = Vec::with_capacity(period.parcels.len());
        let mut st = Vec::with_capacity(period.parcels.len());
        for (p, parcel) in period.parcels.iter().enumerate() {
            let x_net = r_sub(
                r_sub(
                    r_mul(metal_rev, parcel.grade)?,
                    period.milling_cost_per_dry_tonne,
                )?,
                parcel.mining_cost_per_dry_tonne,
            )?;
            let x_obj = r_mul(period.discount_factor, x_net)?;
            xt.push(b.add_col(format!("X_{t}_{p}"), x_obj));

            let s_obj = r_mul(period.discount_factor, parcel.mining_cost_per_dry_tonne)?
                .checked_neg()
                .map_err(|_| arithmetic())?;
            st.push(b.add_col(format!("S_{t}_{p}"), s_obj));
        }

        let mut rt = Vec::with_capacity(k_count);
        let mut zt = Vec::with_capacity(k_count);
        let mut dt = Vec::with_capacity(k_count);
        for k in 0..k_count {
            let bin = problem.bins[k];
            let delta_g = r_sub(bin.max_grade, bin.min_grade)?;
            let active = val.r_max[t][k].signum() > 0 || val.s_max[t][k].signum() > 0;
            if delta_g == ZERO || !active {
                // Exact single-grade (or empty) bin: z_{t,k} == g_L * r_{t,k} with zero relaxation gap.
                let r_net = r_sub(
                    r_sub(
                        r_mul(metal_rev, bin.min_grade)?,
                        period.milling_cost_per_dry_tonne,
                    )?,
                    period.rehandle_cost_per_dry_tonne,
                )?;
                let r_obj = r_mul(period.discount_factor, r_net)?;
                rt.push(b.add_col(format!("R_{t}_{k}"), r_obj));
                zt.push(None);
                dt.push(None);
            } else {
                // Bilinear bin: revenue is df_t * metal_rev * z_{t,k}; milling + rehandle cost on r_{t,k}.
                let r_cost = r_add(
                    period.milling_cost_per_dry_tonne,
                    period.rehandle_cost_per_dry_tonne,
                )?;
                let r_obj = r_mul(period.discount_factor, r_cost)?
                    .checked_neg()
                    .map_err(|_| arithmetic())?;
                rt.push(b.add_col(format!("R_{t}_{k}"), r_obj));
                let z_obj = r_mul(period.discount_factor, metal_rev)?;
                zt.push(Some(b.add_col(format!("Z_{t}_{k}"), z_obj)));
                dt.push(Some(b.add_col(format!("D_{t}_{k}"), ZERO)));
            }
        }
        x_col.push(xt);
        s_col.push(st);
        r_col.push(rt);
        z_col.push(zt);
        d_col.push(dt);
    }

    let neg_one = Rat::from_integer(-1);
    for (t, period) in problem.periods.iter().enumerate() {
        // Parcel availability
        for (p, parcel) in period.parcels.iter().enumerate() {
            b.add_row(
                format!("AV_{t}_{p}"),
                &[(x_col[t][p], ONE), (s_col[t][p], ONE)],
                parcel.dry_tonnes,
            )?;
        }
        // Mill tonnage cap
        let mut mill_row = Vec::with_capacity(period.parcels.len() + k_count);
        for &col in &x_col[t] {
            mill_row.push((col, ONE));
        }
        for &col in &r_col[t] {
            mill_row.push((col, ONE));
        }
        b.add_row(format!("MILL_{t}"), &mill_row, period.mill_dry_tonnes_cap)?;

        // Optional market recovered metal cap
        if let Some(cap) = period.market_metal_cap {
            let mut mkt_row = Vec::with_capacity(period.parcels.len() + k_count);
            for (p, parcel) in period.parcels.iter().enumerate() {
                mkt_row.push((x_col[t][p], r_mul(period.recovery_fraction, parcel.grade)?));
            }
            for k in 0..k_count {
                if let Some(zc) = z_col[t][k] {
                    mkt_row.push((zc, period.recovery_fraction));
                } else {
                    mkt_row.push((
                        r_col[t][k],
                        r_mul(period.recovery_fraction, problem.bins[k].min_grade)?,
                    ));
                }
            }
            b.add_row(format!("MKT_{t}"), &mkt_row, cap)?;
        }

        // Optional minimum mill head grade
        if let Some(g_min) = period.min_mill_head_grade {
            let mut row = Vec::new();
            for (p, parcel) in period.parcels.iter().enumerate() {
                row.push((x_col[t][p], r_sub(g_min, parcel.grade)?));
            }
            for k in 0..k_count {
                if let Some(zc) = z_col[t][k] {
                    row.push((r_col[t][k], g_min));
                    row.push((zc, neg_one));
                } else {
                    row.push((r_col[t][k], r_sub(g_min, problem.bins[k].min_grade)?));
                }
            }
            b.add_row(format!("GMIN_{t}"), &row, ZERO)?;
        }

        // Optional maximum mill head grade
        if let Some(g_max) = period.max_mill_head_grade {
            let mut row = Vec::new();
            for (p, parcel) in period.parcels.iter().enumerate() {
                row.push((x_col[t][p], r_sub(parcel.grade, g_max)?));
            }
            for k in 0..k_count {
                if let Some(zc) = z_col[t][k] {
                    row.push((zc, ONE));
                    row.push((r_col[t][k], g_max.checked_neg().map_err(|_| arithmetic())?));
                } else {
                    row.push((r_col[t][k], r_sub(problem.bins[k].min_grade, g_max)?));
                }
            }
            b.add_row(format!("GMAX_{t}"), &row, ZERO)?;
        }

        // Per-bin inventory & McCormick envelope constraints
        let mut total_inv_row = Vec::new();
        let mut total_open = ZERO;
        for k in 0..k_count {
            let bin = problem.bins[k];
            let g_lo = bin.min_grade;
            let g_hi = bin.max_grade;
            let delta_g = r_sub(g_hi, g_lo)?;
            let i0 = bin.opening_dry_tonnes;
            let q0 = val.opening_metal[k];
            total_open = r_add(total_open, i0)?;

            let mut delta_i = Vec::new();
            let mut neg_delta_i = Vec::new();
            let mut delta_q = Vec::new();
            for tau in 0..=t {
                for (p, parcel) in problem.periods[tau].parcels.iter().enumerate() {
                    if val.parcel_bin[tau][p] == k {
                        delta_i.push((s_col[tau][p], ONE));
                        neg_delta_i.push((s_col[tau][p], neg_one));
                        total_inv_row.push((s_col[tau][p], ONE));
                        delta_q.push((s_col[tau][p], parcel.grade));
                    }
                }
                delta_i.push((r_col[tau][k], neg_one));
                neg_delta_i.push((r_col[tau][k], ONE));
                total_inv_row.push((r_col[tau][k], neg_one));
                if let Some(zc) = z_col[tau][k] {
                    delta_q.push((zc, neg_one));
                } else {
                    delta_q.push((r_col[tau][k], g_lo.checked_neg().map_err(|_| arithmetic())?));
                }
            }

            // I_{t,k} >= 0
            b.add_row(format!("INVL_{t}_{k}"), &neg_delta_i, i0)?;

            let (Some(zc), Some(dc)) = (z_col[t][k], d_col[t][k]) else {
                continue;
            };

            let r_cap = val.r_max[t][k];
            let s_cap = val.s_max[t][k];

            // 0 <= delta_{t,k} <= delta_g
            b.add_row(format!("DHI_{t}_{k}"), &[(dc, ONE)], delta_g)?;

            // Four McCormick inequalities for z_{t,k} = (g_L + delta_{t,k}) * r_{t,k}
            // (z1) -z + g_L r <= 0
            b.add_row(
                format!("MZ1_{t}_{k}"),
                &[(zc, neg_one), (r_col[t][k], g_lo)],
                ZERO,
            )?;
            // (z2) z - g_U r <= 0
            b.add_row(
                format!("MZ2_{t}_{k}"),
                &[
                    (zc, ONE),
                    (r_col[t][k], g_hi.checked_neg().map_err(|_| arithmetic())?),
                ],
                ZERO,
            )?;
            // (z3) -z + g_U r + R_max * delta <= delta_g * R_max
            b.add_row(
                format!("MZ3_{t}_{k}"),
                &[(zc, neg_one), (r_col[t][k], g_hi), (dc, r_cap)],
                r_mul(delta_g, r_cap)?,
            )?;
            // (z4) z - g_L r - R_max * delta <= 0
            b.add_row(
                format!("MZ4_{t}_{k}"),
                &[
                    (zc, ONE),
                    (r_col[t][k], g_lo.checked_neg().map_err(|_| arithmetic())?),
                    (dc, r_cap.checked_neg().map_err(|_| arithmetic())?),
                ],
                ZERO,
            )?;

            // Four McCormick inequalities for Q_{t,k} = (g_L + delta_{t,k}) * I_{t,k}
            // Helper closures to combine linear forms of delta_q and delta_i.
            // (Q1) -ΔQ + g_L ΔI <= Q_0 - g_L I_0
            let mut mq1 = Vec::with_capacity(delta_q.len() + delta_i.len());
            for &(c, v) in &delta_q {
                mq1.push((c, v.checked_neg().map_err(|_| arithmetic())?));
            }
            for &(c, v) in &delta_i {
                mq1.push((c, r_mul(g_lo, v)?));
            }
            b.add_row(format!("MQ1_{t}_{k}"), &mq1, r_sub(q0, r_mul(g_lo, i0)?)?)?;

            // (Q2) ΔQ - g_U ΔI <= g_U I_0 - Q_0
            let mut mq2 = Vec::with_capacity(delta_q.len() + delta_i.len());
            for &(c, v) in &delta_q {
                mq2.push((c, v));
            }
            for &(c, v) in &delta_i {
                mq2.push((c, r_mul(g_hi, v)?.checked_neg().map_err(|_| arithmetic())?));
            }
            b.add_row(format!("MQ2_{t}_{k}"), &mq2, r_sub(r_mul(g_hi, i0)?, q0)?)?;

            // (Q3) -ΔQ + g_U ΔI + S_max * delta <= delta_g * S_max + Q_0 - g_U I_0
            let mut mq3 = Vec::with_capacity(delta_q.len() + delta_i.len() + 1);
            for &(c, v) in &delta_q {
                mq3.push((c, v.checked_neg().map_err(|_| arithmetic())?));
            }
            for &(c, v) in &delta_i {
                mq3.push((c, r_mul(g_hi, v)?));
            }
            mq3.push((dc, s_cap));
            let mq3_rhs = r_sub(r_add(r_mul(delta_g, s_cap)?, q0)?, r_mul(g_hi, i0)?)?;
            b.add_row(format!("MQ3_{t}_{k}"), &mq3, mq3_rhs)?;

            // (Q4) ΔQ - g_L ΔI - S_max * delta <= g_L I_0 - Q_0
            let mut mq4 = Vec::with_capacity(delta_q.len() + delta_i.len() + 1);
            for &(c, v) in &delta_q {
                mq4.push((c, v));
            }
            for &(c, v) in &delta_i {
                mq4.push((c, r_mul(g_lo, v)?.checked_neg().map_err(|_| arithmetic())?));
            }
            mq4.push((dc, s_cap.checked_neg().map_err(|_| arithmetic())?));
            b.add_row(format!("MQ4_{t}_{k}"), &mq4, r_sub(r_mul(g_lo, i0)?, q0)?)?;
        }

        // Global stockpile capacity
        b.add_row(
            format!("SCAP_{t}"),
            &total_inv_row,
            r_sub(problem.total_stockpile_capacity, total_open)?,
        )?;
    }

    Ok(BuiltLp {
        lp: b.finish(),
        x_col,
        s_col,
        r_col,
    })
}

fn extract_schedule(
    vars: &[Rat],
    x_col: &[Vec<usize>],
    s_col: &[Vec<usize>],
    r_col: &[Vec<usize>],
) -> Vec<PeriodBlendDecision> {
    (0..x_col.len())
        .map(|t| PeriodBlendDecision {
            direct_mill_tonnes: x_col[t].iter().map(|&c| vars[c]).collect(),
            to_stockpile_tonnes: s_col[t].iter().map(|&c| vars[c]).collect(),
            reclaim_tonnes: r_col[t].iter().map(|&c| vars[c]).collect(),
        })
        .collect()
}

/// Replay a tonnage schedule through exact nonlinear homogeneous-mixing stockpile equations
/// inside every bin, checking every physical, market, and head-grade constraint.
///
/// # Errors
/// Refuses invalid problem inputs or exact rational overflow.
pub fn replay_exact_bilinear_mixing(
    problem: &StockpileBlendProblem,
    schedule: &[PeriodBlendDecision],
) -> Result<BilinearReplayReport, Refusal> {
    let val = validate_problem(problem)?;
    if schedule.len() != problem.periods.len() {
        return Err(domain(
            "schedule period count must match problem period count",
        ));
    }
    let k_count = problem.bins.len();
    let mut inv_tonnes: Vec<Rat> = problem
        .bins
        .iter()
        .map(|bin| bin.opening_dry_tonnes)
        .collect();
    let mut inv_metal = val.opening_metal.clone();

    let mut exact_npv = ZERO;
    let mut violated = Vec::new();
    let mut reclaimed_metal_all = Vec::with_capacity(problem.periods.len());
    let mut closing_tonnes_all = Vec::with_capacity(problem.periods.len());
    let mut closing_metal_all = Vec::with_capacity(problem.periods.len());

    for (t, (period, dec)) in problem.periods.iter().zip(schedule.iter()).enumerate() {
        if dec.direct_mill_tonnes.len() != period.parcels.len()
            || dec.to_stockpile_tonnes.len() != period.parcels.len()
            || dec.reclaim_tonnes.len() != k_count
        {
            return Err(domain(
                "decision vector lengths must match problem dimensions",
            ));
        }

        let mut direct_tonnes = ZERO;
        let mut direct_metal = ZERO;
        let mut mining_cost = ZERO;
        let mut add_tonnes = vec![ZERO; k_count];
        let mut add_metal = vec![ZERO; k_count];

        for (p, parcel) in period.parcels.iter().enumerate() {
            let x = dec.direct_mill_tonnes[p];
            let s = dec.to_stockpile_tonnes[p];
            if x.signum() < 0 || s.signum() < 0 {
                violated.push(format!("period {t} parcel {p}: negative tonnage"));
            }
            if compare(r_add(x, s)?, parcel.dry_tonnes)?.is_gt() {
                violated.push(format!("period {t} parcel {p}: availability exceeded"));
            }
            direct_tonnes = r_add(direct_tonnes, x)?;
            direct_metal = r_add(direct_metal, r_mul(x, parcel.grade)?)?;
            mining_cost = r_add(
                mining_cost,
                r_mul(r_add(x, s)?, parcel.mining_cost_per_dry_tonne)?,
            )?;
            let k = val.parcel_bin[t][p];
            add_tonnes[k] = r_add(add_tonnes[k], s)?;
            add_metal[k] = r_add(add_metal[k], r_mul(s, parcel.grade)?)?;
        }

        let mut reclaim_tonnes_total = ZERO;
        let mut reclaim_metal_total = ZERO;
        let mut reclaim_metal_t = vec![ZERO; k_count];
        let mut closing_total = ZERO;

        for k in 0..k_count {
            let r = dec.reclaim_tonnes[k];
            if r.signum() < 0 {
                violated.push(format!("period {t} bin {k}: negative reclaim"));
            }
            let pool_tonnes = r_add(inv_tonnes[k], add_tonnes[k])?;
            let pool_metal = r_add(inv_metal[k], add_metal[k])?;
            if compare(r, pool_tonnes)?.is_gt() {
                violated.push(format!(
                    "period {t} bin {k}: reclaim exceeds available stock"
                ));
            }
            let z = if r.signum() > 0 && pool_tonnes.signum() > 0 {
                let pool_grade = r_div(pool_metal, pool_tonnes)?;
                r_mul(pool_grade, r)?
            } else {
                ZERO
            };
            inv_tonnes[k] = r_sub(pool_tonnes, r)?;
            inv_metal[k] = r_sub(pool_metal, z)?;
            reclaim_metal_t[k] = z;
            reclaim_tonnes_total = r_add(reclaim_tonnes_total, r)?;
            reclaim_metal_total = r_add(reclaim_metal_total, z)?;
            closing_total = r_add(closing_total, inv_tonnes[k])?;
        }

        if compare(closing_total, problem.total_stockpile_capacity)?.is_gt() {
            violated.push(format!("period {t}: total stockpile capacity exceeded"));
        }

        let mill_tonnes = r_add(direct_tonnes, reclaim_tonnes_total)?;
        if compare(mill_tonnes, period.mill_dry_tonnes_cap)?.is_gt() {
            violated.push(format!("period {t}: mill capacity exceeded"));
        }

        let feed_metal = r_add(direct_metal, reclaim_metal_total)?;
        let recovered_metal = r_mul(period.recovery_fraction, feed_metal)?;
        if let Some(cap) = period.market_metal_cap
            && compare(recovered_metal, cap)?.is_gt()
        {
            violated.push(format!(
                "period {t}: market metal cap exceeded on exact replay"
            ));
        }
        if let Some(g_min) = period.min_mill_head_grade
            && compare(feed_metal, r_mul(g_min, mill_tonnes)?)?.is_lt()
        {
            violated.push(format!(
                "period {t}: minimum mill head grade violated on exact replay"
            ));
        }
        if let Some(g_max) = period.max_mill_head_grade
            && compare(feed_metal, r_mul(g_max, mill_tonnes)?)?.is_gt()
        {
            violated.push(format!(
                "period {t}: maximum mill head grade violated on exact replay"
            ));
        }

        let revenue = r_mul(period.net_price_per_metal_unit, recovered_metal)?;
        let mill_cost = r_mul(period.milling_cost_per_dry_tonne, mill_tonnes)?;
        let rehandle_cost = r_mul(period.rehandle_cost_per_dry_tonne, reclaim_tonnes_total)?;
        let period_cf = r_sub(
            r_sub(r_sub(revenue, mill_cost)?, rehandle_cost)?,
            mining_cost,
        )?;
        exact_npv = r_add(exact_npv, r_mul(period.discount_factor, period_cf)?)?;

        reclaimed_metal_all.push(reclaim_metal_t);
        closing_tonnes_all.push(inv_tonnes.clone());
        closing_metal_all.push(inv_metal.clone());
    }

    Ok(BilinearReplayReport {
        exact_npv,
        feasible: violated.is_empty(),
        violated_constraints: violated,
        reclaimed_metal: reclaimed_metal_all,
        closing_tonnes: closing_tonnes_all,
        closing_metal: closing_metal_all,
    })
}

/// Solve both the fixed-grade binned LP and the exact McCormick bilinear relaxation LP
/// over the same multi-period stockpile blending problem, replay the binned tonnage
/// schedule through exact nonlinear homogeneous mixing, certify `replay <= McCormick`,
/// and evaluate the `1%` (`1/100`) `GATE-PUSH-BLEND` gap criterion.
///
/// # Errors
/// Refuses invalid physical/economic parameters, LP infeasibility/dimension cap, or
/// exact certificate inconsistency (`FMINE-REF-207`).
pub fn compare_binned_vs_mccormick(
    problem: &StockpileBlendProblem,
) -> Result<StockpileBlendComparison, Refusal> {
    let val = validate_problem(problem)?;
    let built_binned = build_binned_lp(problem, &val)?;
    let (binned_vars, binned_lp_objective) = solve_lp(&built_binned.lp)?;
    let binned_schedule = extract_schedule(
        &binned_vars,
        &built_binned.x_col,
        &built_binned.s_col,
        &built_binned.r_col,
    );
    let binned_replay = replay_exact_bilinear_mixing(problem, &binned_schedule)?;

    let built_mccormick = build_mccormick_lp(problem, &val)?;
    let (mccormick_vars, mccormick_upper_bound) = solve_lp(&built_mccormick.lp)?;
    let mccormick_schedule = extract_schedule(
        &mccormick_vars,
        &built_mccormick.x_col,
        &built_mccormick.s_col,
        &built_mccormick.r_col,
    );

    // Soundness invariant: every feasible bilinear trajectory must lie at or below
    // the exact McCormick upper bound.
    if binned_replay.feasible && compare(binned_replay.exact_npv, mccormick_upper_bound)?.is_gt() {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "feasible exact bilinear replay exceeded McCormick relaxation upper bound",
        ));
    }

    let absolute_gap = r_sub(mccormick_upper_bound, binned_replay.exact_npv)?;
    let relative_gap = if mccormick_upper_bound.signum() > 0 {
        Some(r_div(absolute_gap, mccormick_upper_bound)?)
    } else {
        None
    };
    let one_percent = Rat::new(1, 100).map_err(|_| arithmetic())?;
    let meets_one_percent_gate = binned_replay.feasible
        && absolute_gap.signum() >= 0
        && match relative_gap {
            Some(rel) => compare(rel, one_percent)?.is_le(),
            None => absolute_gap == ZERO,
        };

    Ok(StockpileBlendComparison {
        nominal_bin_grades: val.nominal_grades,
        binned_lp_objective,
        binned_replay,
        mccormick_upper_bound,
        absolute_gap,
        relative_gap,
        meets_one_percent_gate,
        binned_schedule,
        mccormick_schedule,
        binned_lp: built_binned.lp,
        mccormick_lp: built_mccormick.lp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(num: i128, den: i128) -> Rat {
        Rat::new(num, den).expect("valid rational")
    }

    /// Two-period mine-to-mill-with-stockpile benchmark where period 0 has surplus ore
    /// across grades [1.0, 5.0] g/t above mill capacity (100 t) and period 1 reclaims from
    /// stockpile at a lower discount factor (`df_0 = 1`, `df_1 = 9/10`).
    fn multi_period_stockpile_problem(bins: Vec<StockpileGradeBin>) -> StockpileBlendProblem {
        StockpileBlendProblem {
            periods: vec![
                StockpilePeriod {
                    discount_factor: r(1, 1),
                    net_price_per_metal_unit: r(100, 1),
                    recovery_fraction: r(9, 10),
                    milling_cost_per_dry_tonne: r(25, 1),
                    rehandle_cost_per_dry_tonne: r(5, 1),
                    mill_dry_tonnes_cap: r(100, 1),
                    market_metal_cap: None,
                    min_mill_head_grade: None,
                    max_mill_head_grade: None,
                    parcels: vec![
                        StockpileParcel {
                            grade: r(5, 1),
                            dry_tonnes: r(50, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(4, 1),
                            dry_tonnes: r(50, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(3, 1),
                            dry_tonnes: r(40, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(2, 1),
                            dry_tonnes: r(40, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(1, 1),
                            dry_tonnes: r(40, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                    ],
                },
                StockpilePeriod {
                    discount_factor: r(9, 10),
                    net_price_per_metal_unit: r(100, 1),
                    recovery_fraction: r(9, 10),
                    milling_cost_per_dry_tonne: r(25, 1),
                    rehandle_cost_per_dry_tonne: r(5, 1),
                    mill_dry_tonnes_cap: r(100, 1),
                    market_metal_cap: None,
                    min_mill_head_grade: None,
                    max_mill_head_grade: None,
                    parcels: vec![
                        StockpileParcel {
                            grade: r(35, 10),
                            dry_tonnes: r(30, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(15, 10),
                            dry_tonnes: r(30, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                    ],
                },
            ],
            bins,
            total_stockpile_capacity: r(150, 1),
        }
    }

    #[test]
    fn exact_single_grade_bins_have_zero_mccormick_gap() {
        // Every parcel sits in its own exact point-grade bin (delta_g == 0), so
        // bilinear mixing is already linear and the gap is identically 0.
        let bins = vec![
            StockpileGradeBin {
                min_grade: r(1, 1),
                max_grade: r(1, 1),
                nominal_grade: None,
                opening_dry_tonnes: ZERO,
                opening_grade: r(1, 1),
            },
            StockpileGradeBin {
                min_grade: r(15, 10),
                max_grade: r(15, 10),
                nominal_grade: None,
                opening_dry_tonnes: ZERO,
                opening_grade: r(15, 10),
            },
            StockpileGradeBin {
                min_grade: r(2, 1),
                max_grade: r(2, 1),
                nominal_grade: None,
                opening_dry_tonnes: ZERO,
                opening_grade: r(2, 1),
            },
            StockpileGradeBin {
                min_grade: r(3, 1),
                max_grade: r(3, 1),
                nominal_grade: None,
                opening_dry_tonnes: ZERO,
                opening_grade: r(3, 1),
            },
            StockpileGradeBin {
                min_grade: r(35, 10),
                max_grade: r(35, 10),
                nominal_grade: None,
                opening_dry_tonnes: ZERO,
                opening_grade: r(35, 10),
            },
            StockpileGradeBin {
                min_grade: r(4, 1),
                max_grade: r(4, 1),
                nominal_grade: None,
                opening_dry_tonnes: ZERO,
                opening_grade: r(4, 1),
            },
            StockpileGradeBin {
                min_grade: r(5, 1),
                max_grade: r(5, 1),
                nominal_grade: None,
                opening_dry_tonnes: ZERO,
                opening_grade: r(5, 1),
            },
        ];
        let prob = multi_period_stockpile_problem(bins);
        let cmp = compare_binned_vs_mccormick(&prob).expect("comparison");
        assert!(cmp.binned_replay.feasible);
        assert_eq!(cmp.binned_lp_objective, cmp.binned_replay.exact_npv);
        assert_eq!(cmp.mccormick_upper_bound, cmp.binned_replay.exact_npv);
        assert_eq!(cmp.absolute_gap, ZERO);
        assert_eq!(cmp.relative_gap, Some(ZERO));
        assert!(cmp.meets_one_percent_gate);
    }

    #[test]
    fn coarse_bin_exceeds_one_percent_and_refined_bins_close_within_one_percent() {
        // Coarse K = 1 single wide stockpile [1, 5] g/t has large bilinear relaxation slack (> 1%).
        let coarse_bins = uniform_grade_bins(r(1, 1), r(5, 1), 1).expect("k=1");
        let coarse = compare_binned_vs_mccormick(&multi_period_stockpile_problem(coarse_bins))
            .expect("coarse solve");
        assert!(coarse.binned_replay.feasible);
        assert!(
            coarse
                .mccormick_upper_bound
                .checked_cmp(coarse.binned_replay.exact_npv)
                .unwrap()
                .is_gt(),
            "wide bin must show strictly positive McCormick relaxation gap"
        );
        assert!(
            !coarse.meets_one_percent_gate,
            "coarse single bin must honestly fail the 1% gate (got gap {:?})",
            coarse.relative_gap
        );

        // Refined K = 8 uniform bins (width 0.5 g/t) tightly enclose every grade and pass <= 1%.
        let fine_bins = uniform_grade_bins(r(1, 1), r(5, 1), 8).expect("k=8");
        let fine = compare_binned_vs_mccormick(&multi_period_stockpile_problem(fine_bins))
            .expect("fine solve");
        assert!(fine.binned_replay.feasible);
        assert!(
            fine.meets_one_percent_gate,
            "refined 8-bin stockpile must pass <= 1% GATE-PUSH-BLEND (got gap {:?})",
            fine.relative_gap
        );
        assert!(
            fine.relative_gap
                .unwrap()
                .checked_cmp(coarse.relative_gap.unwrap())
                .unwrap()
                .is_lt(),
            "refining grade bins must strictly reduce relative McCormick gap"
        );
    }

    #[test]
    fn opening_stock_and_partial_reclaim_produce_certified_sandwich_within_one_percent() {
        // Two-period schedule with pre-existing opening stock in 4 grade bins and
        // partial reclaim across periods (so closing inventory is nonzero and bilinear
        // mixing is genuinely active in both z = g*r and Q = g*I).
        let mut bins = uniform_grade_bins(r(1, 1), r(5, 1), 4).expect("k=4");
        bins[1].opening_dry_tonnes = r(25, 1);
        bins[1].opening_grade = r(24, 10); // 2.4 g/t inside [2, 3]
        bins[2].opening_dry_tonnes = r(20, 1);
        bins[2].opening_grade = r(36, 10); // 3.6 g/t inside [3, 4]

        let mut prob = multi_period_stockpile_problem(bins);
        prob.periods[0].mill_dry_tonnes_cap = r(90, 1);
        prob.periods[1].mill_dry_tonnes_cap = r(70, 1);

        let cmp = compare_binned_vs_mccormick(&prob).expect("4-bin with opening stock");
        assert!(cmp.binned_replay.feasible);
        assert!(
            cmp.mccormick_upper_bound
                .checked_cmp(cmp.binned_replay.exact_npv)
                .unwrap()
                .is_ge()
        );
        // Check that MPS serialization renders cleanly for external HiGHS oracle intake.
        let mps_binned = cmp.binned_lp.to_mps("BINNED4");
        let mps_mc = cmp.mccormick_lp.to_mps("MCCORM4");
        assert!(mps_binned.contains("NAME          BINNED4"));
        assert!(mps_binned.contains("ENDATA"));
        assert!(mps_mc.contains("NAME          MCCORM4"));
        assert!(mps_mc.contains("ENDATA"));
    }

    #[test]
    fn invalid_stockpile_inputs_refuse_with_109() {
        let bins = uniform_grade_bins(r(2, 1), r(5, 1), 3).expect("bins");
        // Parcel at grade 1.0 falls outside declared [2, 5] bin span.
        let prob = multi_period_stockpile_problem(bins);
        let err = compare_binned_vs_mccormick(&prob).unwrap_err();
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
    }

    #[test]
    fn dense_multi_grade_intra_bin_mixing_tightens_from_k1_to_k4_to_k8() {
        // 10 distinct grades in period 0 + 4 in period 1 spanning [1.0, 5.0] g/t so
        // multiple distinct grades mix inside every active bin at K=1, K=4, and K=8.
        let make = |k: usize| StockpileBlendProblem {
            periods: vec![
                StockpilePeriod {
                    discount_factor: r(1, 1),
                    net_price_per_metal_unit: r(100, 1),
                    recovery_fraction: r(9, 10),
                    milling_cost_per_dry_tonne: r(25, 1),
                    rehandle_cost_per_dry_tonne: r(5, 1),
                    mill_dry_tonnes_cap: r(100, 1),
                    market_metal_cap: None,
                    min_mill_head_grade: None,
                    max_mill_head_grade: None,
                    parcels: vec![
                        StockpileParcel {
                            grade: r(49, 10),
                            dry_tonnes: r(25, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(46, 10),
                            dry_tonnes: r(25, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(42, 10),
                            dry_tonnes: r(25, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(38, 10),
                            dry_tonnes: r(25, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(33, 10),
                            dry_tonnes: r(25, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(29, 10),
                            dry_tonnes: r(25, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(26, 10),
                            dry_tonnes: r(25, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(22, 10),
                            dry_tonnes: r(25, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(17, 10),
                            dry_tonnes: r(25, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(12, 10),
                            dry_tonnes: r(25, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                    ],
                },
                StockpilePeriod {
                    discount_factor: r(9, 10),
                    net_price_per_metal_unit: r(100, 1),
                    recovery_fraction: r(9, 10),
                    milling_cost_per_dry_tonne: r(25, 1),
                    rehandle_cost_per_dry_tonne: r(5, 1),
                    mill_dry_tonnes_cap: r(100, 1),
                    market_metal_cap: None,
                    min_mill_head_grade: None,
                    max_mill_head_grade: None,
                    parcels: vec![
                        StockpileParcel {
                            grade: r(36, 10),
                            dry_tonnes: r(15, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(27, 10),
                            dry_tonnes: r(15, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(19, 10),
                            dry_tonnes: r(15, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                        StockpileParcel {
                            grade: r(13, 10),
                            dry_tonnes: r(15, 1),
                            mining_cost_per_dry_tonne: r(10, 1),
                        },
                    ],
                },
            ],
            bins: uniform_grade_bins(r(1, 1), r(5, 1), k).expect("bins"),
            total_stockpile_capacity: r(180, 1),
        };

        let c1 = compare_binned_vs_mccormick(&make(1)).expect("k=1");
        let c4 = compare_binned_vs_mccormick(&make(4)).expect("k=4");
        let c8 = compare_binned_vs_mccormick(&make(8)).expect("k=8");
        assert!(
            c1.binned_replay.feasible && c4.binned_replay.feasible && c8.binned_replay.feasible
        );
        // Over a 4.0 g/t span [1.0, 5.0], K=1 (4.0 g/t bin) and K=4 (1.0 g/t bins) both exceed 1%,
        // while K=8 (0.5 g/t bins) closes strictly inside the <= 1% GATE-PUSH-BLEND threshold.
        assert!(
            !c1.meets_one_percent_gate,
            "K=1 must fail 1% gate (gap={:?})",
            c1.relative_gap
        );
        assert!(
            !c4.meets_one_percent_gate,
            "K=4 (1.0 g/t wide) exceeds 1% (gap={:?})",
            c4.relative_gap
        );
        assert!(
            c8.meets_one_percent_gate,
            "K=8 (0.5 g/t wide) must pass <= 1% gate (gap={:?})",
            c8.relative_gap
        );
        let g1 = c1.relative_gap.unwrap();
        let g4 = c4.relative_gap.unwrap();
        let g8 = c8.relative_gap.unwrap();
        assert!(
            g8.checked_cmp(g4).unwrap().is_lt(),
            "g8={g8:?} should be < g4={g4:?}"
        );
        assert!(
            g4.checked_cmp(g1).unwrap().is_lt(),
            "g4={g4:?} should be < g1={g1:?}"
        );
    }
}
