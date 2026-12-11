//! Modified Ruiz L∞ + Pock–Chambolle equilibration and deterministic outward-rounded presolve
//! with exact postsolve (`NB-22.1`, plan §15.4).
//! Determinism: BitwisePortable (IEEE `+ − × ÷`, `sqrt`, `mul_add`, `next_up`/`next_down` in
//! fixed row/column order; zero transcendental calls).
//!
//! - [`equilibrate`] applies `k` rounds of Ruiz L∞ row/column diagonal scaling followed optionally
//!   by one Pock–Chambolle α = 1 L1 pass, reporting before/after matrix entry condition ratios and
//!   providing exact primal/dual unscaling.
//! - [`presolve`] removes empty and free rows, runs outward-rounded singleton and multi-row bound
//!   propagation with derivation-trace Farkas proof extraction on contradiction, eliminates fixed
//!   variables originating from explicit or singleton bounds, and preserves exact dual recovery
//!   on dropped singleton rows.

use fmine_evidence::{Refusal, RefusalCode};
use fmine_numerics::sparse::Coo;
use fmine_units::Qty;

use crate::pdlp::bound::{Implied, add_hi, add_lo, div_hi, div_lo, mul_hi, mul_lo};
use crate::pdlp::{LpProblem, PdlpOptions, PdlpSolution, PdlpStatus};
use crate::rays::{FarkasCertificate, certify_farkas_raw, certify_unboundedness_raw};
use crate::{LpScalar, ObjectiveValue, RelativeResidual};

const MAX_RUIZ_ROUNDS: usize = 64;
const PRESOLVE_ROUNDS: usize = 16;

fn refuse(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, detail)
}

fn inverse_root(v: f64) -> f64 {
    if v > 0.0 { 1.0 / v.sqrt() } else { 1.0 }
}

fn matrix_condition_ratio(problem: &LpProblem) -> f64 {
    let mut min_abs = f64::INFINITY;
    let mut max_abs = 0.0f64;
    for r in 0..problem.rows() {
        let (_, vals) = problem.a.row(r);
        for &v in vals {
            let a = v.abs();
            if a > 0.0 {
                min_abs = min_abs.min(a);
                max_abs = max_abs.max(a);
            }
        }
    }
    if max_abs > 0.0 && min_abs.is_finite() && min_abs > 0.0 {
        max_abs / min_abs
    } else {
        1.0
    }
}

/// Equilibrated LP `K = D_r A D_c`, diagonal scale vectors, and before/after condition ratios.
#[derive(Debug, Clone)]
pub struct EquilibrationSummary {
    ruiz_rounds: usize,
    pock_chambolle: bool,
    initial_condition_ratio: Qty<RelativeResidual>,
    equilibrated_condition_ratio: Qty<RelativeResidual>,
    row_scales: Vec<Qty<LpScalar>>,
    col_scales: Vec<Qty<LpScalar>>,
    scaled: LpProblem,
}

impl EquilibrationSummary {
    /// Ruiz L∞ rounds executed before optional Pock–Chambolle scaling.
    #[must_use]
    pub const fn ruiz_rounds(&self) -> usize {
        self.ruiz_rounds
    }

    /// Whether a Pock–Chambolle α = 1 round ran after Ruiz L∞ scaling.
    #[must_use]
    pub const fn pock_chambolle(&self) -> bool {
        self.pock_chambolle
    }

    /// `max(|A_ij| > 0) / min(|A_ij| > 0)` prior to equilibration (`1.0` when trivial).
    #[must_use]
    pub const fn initial_condition_ratio(&self) -> Qty<RelativeResidual> {
        self.initial_condition_ratio
    }

    /// `max(|K_ij| > 0) / min(|K_ij| > 0)` after equilibration (`1.0` when trivial).
    #[must_use]
    pub const fn equilibrated_condition_ratio(&self) -> Qty<RelativeResidual> {
        self.equilibrated_condition_ratio
    }

    /// Row diagonal scale factors `D_r`.
    #[must_use]
    pub fn row_scales(&self) -> &[Qty<LpScalar>] {
        &self.row_scales
    }

    /// Column diagonal scale factors `D_c`.
    #[must_use]
    pub fn col_scales(&self) -> &[Qty<LpScalar>] {
        &self.col_scales
    }

    /// Equilibrated problem ready for solving.
    #[must_use]
    pub const fn scaled_problem(&self) -> &LpProblem {
        &self.scaled
    }

    /// Maps scaled primal coordinates `x̃` back to original units `x = D_c x̃`.
    ///
    /// # Errors
    /// `FMINE-REF-207` when `x_tilde.len() != col_scales.len()` or any value is non-finite.
    pub fn unscale_primal(&self, x_tilde: &[Qty<LpScalar>]) -> Result<Vec<Qty<LpScalar>>, Refusal> {
        if x_tilde.len() != self.col_scales.len() {
            return Err(refuse(format!(
                "{} scaled primal entries for {} columns",
                x_tilde.len(),
                self.col_scales.len()
            )));
        }
        let mut out = Vec::with_capacity(x_tilde.len());
        for (j, (x, d)) in x_tilde.iter().zip(&self.col_scales).enumerate() {
            let v = x.value() * d.value();
            if !v.is_finite() {
                return Err(refuse(format!("unscaled primal coordinate {j} is {v}")));
            }
            out.push(Qty::new(v));
        }
        Ok(out)
    }

    /// Maps scaled dual multipliers `ỹ` back to original units `y = D_r ỹ`.
    ///
    /// # Errors
    /// `FMINE-REF-207` when `y_tilde.len() != row_scales.len()` or any value is non-finite.
    pub fn unscale_dual(&self, y_tilde: &[Qty<LpScalar>]) -> Result<Vec<Qty<LpScalar>>, Refusal> {
        if y_tilde.len() != self.row_scales.len() {
            return Err(refuse(format!(
                "{} scaled dual entries for {} rows",
                y_tilde.len(),
                self.row_scales.len()
            )));
        }
        let mut out = Vec::with_capacity(y_tilde.len());
        for (i, (y, d)) in y_tilde.iter().zip(&self.row_scales).enumerate() {
            let v = y.value() * d.value();
            if !v.is_finite() {
                return Err(refuse(format!("unscaled dual multiplier {i} is {v}")));
            }
            out.push(Qty::new(v));
        }
        Ok(out)
    }

    /// INV-002: solver diagnostics never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: solver diagnostics never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: solver diagnostics never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: solver diagnostics never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Applies `ruiz_rounds` rounds of L∞ Ruiz row/column equilibration followed optionally by one
/// Pock–Chambolle α = 1 L1 equilibration pass.
///
/// # Errors
/// `FMINE-REF-207` when `ruiz_rounds > 64` or scaling produces non-finite bounds/coefficients.
pub fn equilibrate(
    problem: &LpProblem,
    ruiz_rounds: usize,
    pock_chambolle: bool,
) -> Result<EquilibrationSummary, Refusal> {
    if ruiz_rounds > MAX_RUIZ_ROUNDS {
        return Err(refuse(format!(
            "ruiz_rounds {ruiz_rounds} exceeds maximum {MAX_RUIZ_ROUNDS}"
        )));
    }
    let initial_condition_ratio = matrix_condition_ratio(problem);
    let (m, n) = (problem.rows(), problem.cols());
    let mut k = problem.a.clone();
    let mut dr = vec![1.0f64; m];
    let mut dc = vec![1.0f64; n];

    let total_rounds = ruiz_rounds + usize::from(pock_chambolle);
    for round in 0..total_rounds {
        let pock = pock_chambolle && round == ruiz_rounds;
        let mut rn = vec![0.0f64; m];
        let mut cn = vec![0.0f64; n];
        for (r, rv) in rn.iter_mut().enumerate() {
            let (cols, vals) = k.row(r);
            for (&j, &v) in cols.iter().zip(vals) {
                let a = v.abs();
                let cj = &mut cn[j as usize];
                if pock {
                    *rv += a;
                    *cj += a;
                } else {
                    *rv = rv.max(a);
                    *cj = cj.max(a);
                }
            }
        }
        let rs: Vec<f64> = rn.iter().map(|&v| inverse_root(v)).collect();
        let cs: Vec<f64> = cn.iter().map(|&v| inverse_root(v)).collect();
        for (r, &s) in rs.iter().enumerate() {
            for e in k.ptr[r]..k.ptr[r + 1] {
                let j = k.idx[e] as usize;
                k.val[e] *= s * cs[j];
            }
        }
        for (d, s) in dr.iter_mut().zip(&rs) {
            *d *= s;
        }
        for (d, s) in dc.iter_mut().zip(&cs) {
            *d *= s;
        }
    }

    let mut coo = Coo::new(m, n)
        .map_err(|e| refuse(format!("failed to construct equilibrated matrix: {e}")))?;
    for r in 0..m {
        let (cols, vals) = k.row(r);
        for (&j, &v) in cols.iter().zip(vals) {
            if v != 0.0 {
                coo.push(r, j as usize, v)
                    .map_err(|e| refuse(format!("equilibrated entry ({r}, {j}) rejected: {e}")))?;
            }
        }
    }
    let csr = coo.assemble();
    let c: Vec<f64> = problem.c.iter().zip(&dc).map(|(c, d)| c * d).collect();
    let row_lo: Vec<f64> = problem.row_lo.iter().zip(&dr).map(|(b, d)| b * d).collect();
    let row_hi: Vec<f64> = problem.row_hi.iter().zip(&dr).map(|(b, d)| b * d).collect();
    let col_lo: Vec<f64> = problem.col_lo.iter().zip(&dc).map(|(b, d)| b / d).collect();
    let col_hi: Vec<f64> = problem.col_hi.iter().zip(&dc).map(|(b, d)| b / d).collect();
    let scaled = LpProblem::new(c, &csr, row_lo, row_hi, col_lo, col_hi)?;
    let equilibrated_condition_ratio = matrix_condition_ratio(&scaled);

    Ok(EquilibrationSummary {
        ruiz_rounds,
        pock_chambolle,
        initial_condition_ratio: Qty::new(initial_condition_ratio),
        equilibrated_condition_ratio: Qty::new(equilibrated_condition_ratio),
        row_scales: dr.into_iter().map(Qty::new).collect(),
        col_scales: dc.into_iter().map(Qty::new).collect(),
        scaled,
    })
}

/// Which terms of a row's activity sum were left out because their column bound is infinite.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    None,
    One(usize),
    Many,
}

impl Open {
    fn with(self, j: usize) -> Self {
        match self {
            Self::None => Self::One(j),
            _ => Self::Many,
        }
    }

    fn others(self, total: f64, j: usize, own: f64, down: bool) -> Option<f64> {
        match self {
            Self::None if down => Some(add_lo(total, -own)),
            Self::None => Some(add_hi(total, -own)),
            Self::One(k) if k == j => Some(total),
            _ => None,
        }
    }
}

/// Recorded outward bound tightening step for reverse-topological Farkas ray reconstruction.
#[derive(Clone)]
struct Derivation {
    /// Original row that produced this bound.
    row: usize,
    /// `true` if the column's upper bound was tightened (`r_col < 0` demand), `false` if lower bound (`r_col > 0` demand).
    is_upper: bool,
    /// Coefficient `a_{row, col}` (non-zero).
    coeff: f64,
    /// Dependent columns in `row` (`k != col`): `(k, a_{row, k}, dep_step_idx)` where `dep_step_idx`
    /// captures the exact `trace` index that produced the bound of `k` consumed by this step (`None`
    /// if `k`'s original bound was used).
    deps: Vec<(usize, f64, Option<usize>)>,
}

/// A singleton row absorbed into column bounds, stored for exact reverse dual postsolve.
#[derive(Debug, Clone)]
struct DroppedSingleton {
    row: usize,
    col: usize,
    coeff: f64,
    tightened_lo: bool,
    tightened_hi: bool,
}

/// Provenance of a column bound so we only substitute fixed columns whose exact bounds do not
/// drop dual ownership of non-singleton rows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BoundKind {
    Original,
    Singleton,
    MultiRow,
}

/// Reconstructs an original-problem Farkas multiplier vector `y` by walking the recorded
/// derivation DAG in exact reverse topological order (`step_demand`), preserving multi-round
/// derivation chains even when a column's bound was tightened multiple times, then verifies it
/// strictly with [`certify_farkas_raw`].
fn synthesize_and_certify_farkas(
    original: &LpProblem,
    trace: &[Derivation],
    lo_deriv: &[Option<usize>],
    hi_deriv: &[Option<usize>],
    seed_rows: &[(usize, f64)],
    seed_col_demands: &[(usize, f64)],
) -> Option<FarkasCertificate> {
    let m = original.rows();
    let n = original.cols();
    let mut y = vec![0.0f64; m];
    // Per-step reduced-cost demand propagated strictly backwards along recorded derivation edges.
    let mut step_demand = vec![0.0f64; trace.len()];
    let mut seed_demand = vec![0.0f64; n];

    for &(row, mult) in seed_rows {
        if !mult.is_finite() {
            return None;
        }
        y[row] += mult;
        let (cols, vals) = original.a.row(row);
        for (&k, &a) in cols.iter().zip(vals) {
            seed_demand[k as usize] -= a * mult;
        }
    }
    for &(col, d) in seed_col_demands {
        seed_demand[col] += d;
    }
    // Route initial reduced-cost demands to the active derivation step currently owning each bound.
    for (col, &dk) in seed_demand.iter().enumerate() {
        if dk < 0.0
            && let Some(step_idx) = hi_deriv[col]
        {
            step_demand[step_idx] += dk;
        } else if dk > 0.0
            && let Some(step_idx) = lo_deriv[col]
        {
            step_demand[step_idx] += dk;
        }
    }

    // Walk derivations strictly backwards so every dependency edge `(dep_step < step_idx)` resolves.
    for (step_idx, step) in trace.iter().enumerate().rev() {
        let dk = step_demand[step_idx];
        let matches = if step.is_upper { dk < 0.0 } else { dk > 0.0 };
        if !matches {
            continue;
        }
        // Adding `mult` to `y[step.row]` shifts `r[step.col]` by `-step.coeff * mult`.
        // We want `dk - step.coeff * mult = 0` ⇒ `mult = dk / step.coeff`.
        let mult = dk / step.coeff;
        if !mult.is_finite() {
            return None;
        }
        // Respect row sign constraints.
        if (mult > 0.0 && original.row_lo[step.row] == f64::NEG_INFINITY)
            || (mult < 0.0 && original.row_hi[step.row] == f64::INFINITY)
        {
            continue;
        }
        y[step.row] += mult;
        for &(dep_col, dep_a, dep_step) in &step.deps {
            let delta = -dep_a * mult;
            if let Some(prev_idx) = dep_step {
                step_demand[prev_idx] += delta;
            } else {
                let _ = dep_col;
            }
        }
    }

    if y.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let max_y = y.iter().fold(0.0f64, |acc, &v| acc.max(v.abs()));
    if max_y > 0.0 && max_y.is_finite() {
        for v in &mut y {
            *v /= max_y;
        }
    } else {
        return None;
    }
    let mut implied: Implied = None;
    certify_farkas_raw(original, &y, &mut implied).map(
        |(ray, lo, hi, repaired, implied_cols, shifted)| {
            // Re-run via public constructor helper fields through internal certifier.
            FarkasCertificate::from_verified(ray, lo, hi, repaired, implied_cols, shifted)
        },
    )
}

/// Reduced LP produced by [`presolve`] together with exact primal/dual postsolve maps.
#[derive(Debug, Clone)]
pub struct PresolvedLp {
    orig_rows: usize,
    orig_cols: usize,
    kept_rows: Vec<usize>,
    kept_cols: Vec<usize>,
    fixed_values: Vec<(usize, f64)>,
    dropped_singletons: Vec<DroppedSingleton>,
    objective_offset: Qty<ObjectiveValue>,
    tightened_bounds: usize,
    removed_rows: usize,
    fixed_cols: usize,
    reduced: LpProblem,
}

impl PresolvedLp {
    /// Reduced linear program after presolve.
    #[must_use]
    pub const fn reduced(&self) -> &LpProblem {
        &self.reduced
    }

    /// Constant objective contribution `Σ c_j x_j` from eliminated fixed columns.
    #[must_use]
    pub const fn objective_offset(&self) -> Qty<ObjectiveValue> {
        self.objective_offset
    }

    /// Number of column bounds strictly tightened during presolve.
    #[must_use]
    pub const fn tightened_bounds(&self) -> usize {
        self.tightened_bounds
    }

    /// Number of empty, free, or singleton rows eliminated during presolve.
    #[must_use]
    pub const fn removed_rows(&self) -> usize {
        self.removed_rows
    }

    /// Number of fixed columns eliminated during presolve.
    #[must_use]
    pub const fn fixed_cols(&self) -> usize {
        self.fixed_cols
    }

    /// Maps a reduced primal solution back to the original problem's column ordering.
    ///
    /// # Errors
    /// `FMINE-REF-207` when `reduced_x.len() != self.reduced.cols()`.
    pub fn postsolve_primal(
        &self,
        reduced_x: &[Qty<LpScalar>],
    ) -> Result<Vec<Qty<LpScalar>>, Refusal> {
        if reduced_x.len() != self.kept_cols.len() {
            return Err(refuse(format!(
                "{} reduced primal entries for {} kept columns",
                reduced_x.len(),
                self.kept_cols.len()
            )));
        }
        let mut out = vec![Qty::new(0.0); self.orig_cols];
        for (&orig_j, &val) in self.kept_cols.iter().zip(reduced_x) {
            out[orig_j] = val;
        }
        for &(orig_j, fixed) in &self.fixed_values {
            out[orig_j] = Qty::new(fixed);
        }
        Ok(out)
    }

    /// Maps reduced dual multipliers back to the original problem and recovers exact multipliers
    /// for every dropped singleton row in reverse elimination order.
    ///
    /// # Errors
    /// `FMINE-REF-207` when dimensions do not match `original` or `self.reduced`.
    pub fn postsolve_dual(
        &self,
        original: &LpProblem,
        reduced_y: &[Qty<LpScalar>],
    ) -> Result<Vec<Qty<LpScalar>>, Refusal> {
        if original.rows() != self.orig_rows || original.cols() != self.orig_cols {
            return Err(refuse(
                "original LP dimensions do not match PresolvedLp metadata",
            ));
        }
        if reduced_y.len() != self.kept_rows.len() {
            return Err(refuse(format!(
                "{} reduced dual multipliers for {} kept rows",
                reduced_y.len(),
                self.kept_rows.len()
            )));
        }
        let mut y = vec![0.0f64; self.orig_rows];
        for (&orig_i, &val) in self.kept_rows.iter().zip(reduced_y) {
            y[orig_i] = val.value();
        }
        // Recover dual multipliers on dropped singleton rows in reverse order so any reduced cost
        // absorbed by a singleton-tightened bound is returned to its owning constraint row.
        for s in self.dropped_singletons.iter().rev() {
            let (rows, vals) = original.at.row(s.col);
            let mut rj = original.c[s.col];
            for (&i, &a) in rows.iter().zip(vals) {
                rj -= a * y[i as usize];
            }
            let needs_recovery = (rj < 0.0 && s.tightened_hi) || (rj > 0.0 && s.tightened_lo);
            if !needs_recovery || s.coeff == 0.0 {
                continue;
            }
            let cand = rj / s.coeff;
            if !cand.is_finite() {
                continue;
            }
            let valid_sign = !(cand > 0.0 && original.row_lo[s.row] == f64::NEG_INFINITY)
                && !(cand < 0.0 && original.row_hi[s.row] == f64::INFINITY);
            if valid_sign {
                y[s.row] = cand;
            }
        }
        Ok(y.into_iter().map(Qty::new).collect())
    }

    /// INV-002: presolve outputs never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: presolve outputs never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: presolve outputs never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: presolve outputs never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Result of deterministic LP presolve.
#[derive(Debug, Clone)]
pub enum PresolveOutcome {
    /// Problem reduced cleanly with exact primal/dual postsolve mapping.
    Reduced(Box<PresolvedLp>),
    /// Problem proved infeasible during presolve with an original-problem outward Farkas proof.
    Infeasible(FarkasCertificate),
}

/// Runs deterministic outward-rounded presolve on `problem`.
///
/// # Errors
/// `FMINE-REF-207` when building the reduced matrix fails.
pub fn presolve(problem: &LpProblem) -> Result<PresolveOutcome, Refusal> {
    let m = problem.rows();
    let n = problem.cols();
    let mut col_lo = problem.col_lo.clone();
    let mut col_hi = problem.col_hi.clone();
    let mut row_lo = problem.row_lo.clone();
    let mut row_hi = problem.row_hi.clone();
    let mut lo_kind = vec![BoundKind::Original; n];
    let mut hi_kind = vec![BoundKind::Original; n];
    let mut lo_deriv: Vec<Option<usize>> = vec![None; n];
    let mut hi_deriv: Vec<Option<usize>> = vec![None; n];
    let mut trace: Vec<Derivation> = Vec::new();

    let mut col_fixed: Vec<Option<f64>> = vec![None; n];
    let mut row_dropped = vec![false; m];
    let mut dropped_singletons: Vec<DroppedSingleton> = Vec::new();
    let mut fixed_values: Vec<(usize, f64)> = Vec::new();
    let mut objective_offset = 0.0f64;
    let mut tightened_bounds = 0usize;

    // Pass 0: drop free rows and check empty rows immediately.
    for r in 0..m {
        if row_lo[r] == f64::NEG_INFINITY && row_hi[r] == f64::INFINITY {
            row_dropped[r] = true;
            continue;
        }
        let (_, vals) = problem.a.row(r);
        let has_nz = vals.iter().any(|&v| v != 0.0);
        if !has_nz {
            if row_lo[r] > 0.0 {
                if let Some(cert) = synthesize_and_certify_farkas(
                    problem,
                    &trace,
                    &lo_deriv,
                    &hi_deriv,
                    &[(r, 1.0)],
                    &[],
                ) {
                    return Ok(PresolveOutcome::Infeasible(cert));
                }
                // Never drop an infeasible empty row if synthesis could not certify it.
                continue;
            }
            if row_hi[r] < 0.0 {
                if let Some(cert) = synthesize_and_certify_farkas(
                    problem,
                    &trace,
                    &lo_deriv,
                    &hi_deriv,
                    &[(r, -1.0)],
                    &[],
                ) {
                    return Ok(PresolveOutcome::Infeasible(cert));
                }
                // Never drop an infeasible empty row if synthesis could not certify it.
                continue;
            }
            row_dropped[r] = true;
        }
    }

    for _round in 0..PRESOLVE_ROUNDS {
        let mut changed = false;

        // 1. Eliminate newly fixed columns whose exact bounds came only from original bounds or
        //    dropped singleton rows (never dropping dual ownership of a multi-column row).
        for j in 0..n {
            if col_fixed[j].is_some() {
                continue;
            }
            if col_lo[j].is_finite()
                && col_lo[j] == col_hi[j]
                && lo_kind[j] != BoundKind::MultiRow
                && hi_kind[j] != BoundKind::MultiRow
            {
                let v = col_lo[j];
                let obj_term = problem.c[j] * v;
                let new_obj_offset = objective_offset + obj_term;
                if !obj_term.is_finite() || !new_obj_offset.is_finite() {
                    continue;
                }
                let (rows, vals) = problem.at.row(j);
                let mut safe_sub = true;
                for (&r, &a) in rows.iter().zip(vals) {
                    let r = r as usize;
                    if row_dropped[r] || a == 0.0 {
                        continue;
                    }
                    let shift_lo = mul_lo(a, v);
                    let shift_hi = mul_hi(a, v);
                    if !shift_lo.is_finite() || !shift_hi.is_finite() {
                        safe_sub = false;
                        break;
                    }
                    let new_lo = if row_lo[r].is_finite() {
                        add_lo(row_lo[r], -shift_hi)
                    } else {
                        row_lo[r]
                    };
                    let new_hi = if row_hi[r].is_finite() {
                        add_hi(row_hi[r], -shift_lo)
                    } else {
                        row_hi[r]
                    };
                    if (row_lo[r].is_finite() && !new_lo.is_finite())
                        || (row_hi[r].is_finite() && !new_hi.is_finite())
                        || new_lo > new_hi
                    {
                        safe_sub = false;
                        break;
                    }
                }
                if !safe_sub {
                    continue;
                }
                for (&r, &a) in rows.iter().zip(vals) {
                    let r = r as usize;
                    if row_dropped[r] || a == 0.0 {
                        continue;
                    }
                    let shift_lo = mul_lo(a, v);
                    let shift_hi = mul_hi(a, v);
                    if row_lo[r].is_finite() {
                        row_lo[r] = add_lo(row_lo[r], -shift_hi);
                    }
                    if row_hi[r].is_finite() {
                        row_hi[r] = add_hi(row_hi[r], -shift_lo);
                    }
                }
                objective_offset = new_obj_offset;
                col_fixed[j] = Some(v);
                fixed_values.push((j, v));
                changed = true;
            }
        }

        // 2. Scan active rows for empty rows, singleton tightening, and outward multi-row
        //    implied-bound propagation.
        for r in 0..m {
            if row_dropped[r] {
                continue;
            }
            let rlo = row_lo[r];
            let rhi = row_hi[r];
            let (cols, vals) = problem.a.row(r);

            let mut active_count = 0usize;
            let mut single_col = 0usize;
            let mut single_a = 0.0f64;
            let (mut least, mut most) = (0.0f64, 0.0f64);
            let (mut least_open, mut most_open) = (Open::None, Open::None);

            for (&j, &a) in cols.iter().zip(vals) {
                let j = j as usize;
                if a == 0.0 || col_fixed[j].is_some() {
                    continue;
                }
                active_count += 1;
                single_col = j;
                single_a = a;
                let (at_least, at_most) = if a > 0.0 {
                    (col_lo[j], col_hi[j])
                } else {
                    (col_hi[j], col_lo[j])
                };
                if at_least.is_finite() {
                    least = add_lo(least, mul_lo(a, at_least));
                } else {
                    least_open = least_open.with(j);
                }
                if at_most.is_finite() {
                    most = add_hi(most, mul_hi(a, at_most));
                } else {
                    most_open = most_open.with(j);
                }
            }

            if active_count == 0 {
                if rlo > 0.0 {
                    if let Some(cert) = synthesize_and_certify_farkas(
                        problem,
                        &trace,
                        &lo_deriv,
                        &hi_deriv,
                        &[(r, 1.0)],
                        &[],
                    ) {
                        return Ok(PresolveOutcome::Infeasible(cert));
                    }
                    // Never drop an infeasible row if Farkas synthesis could not certify it.
                    continue;
                }
                if rhi < 0.0 {
                    if let Some(cert) = synthesize_and_certify_farkas(
                        problem,
                        &trace,
                        &lo_deriv,
                        &hi_deriv,
                        &[(r, -1.0)],
                        &[],
                    ) {
                        return Ok(PresolveOutcome::Infeasible(cert));
                    }
                    // Never drop an infeasible row if Farkas synthesis could not certify it.
                    continue;
                }
                row_dropped[r] = true;
                changed = true;
                continue;
            }

            // Row-level activity contradiction check.
            if rhi.is_finite()
                && least_open == Open::None
                && least > rhi
                && let Some(cert) = synthesize_and_certify_farkas(
                    problem,
                    &trace,
                    &lo_deriv,
                    &hi_deriv,
                    &[(r, -1.0)],
                    &[],
                )
            {
                return Ok(PresolveOutcome::Infeasible(cert));
            }
            if rlo.is_finite()
                && most_open == Open::None
                && most < rlo
                && let Some(cert) = synthesize_and_certify_farkas(
                    problem,
                    &trace,
                    &lo_deriv,
                    &hi_deriv,
                    &[(r, 1.0)],
                    &[],
                )
            {
                return Ok(PresolveOutcome::Infeasible(cert));
            }

            // Singleton row: absorb into column bounds and drop row with exact dual recovery.
            if active_count == 1 {
                let (new_l, new_u) = if single_a > 0.0 {
                    (
                        if rlo.is_finite() {
                            div_lo(rlo, single_a)
                        } else {
                            f64::NEG_INFINITY
                        },
                        if rhi.is_finite() {
                            div_hi(rhi, single_a)
                        } else {
                            f64::INFINITY
                        },
                    )
                } else {
                    (
                        if rhi.is_finite() {
                            div_lo(-rhi, -single_a)
                        } else {
                            f64::NEG_INFINITY
                        },
                        if rlo.is_finite() {
                            div_hi(-rlo, -single_a)
                        } else {
                            f64::INFINITY
                        },
                    )
                };

                if new_l > col_hi[single_col] || new_u < col_lo[single_col] || new_l > new_u {
                    let seed_mult = if new_l > col_hi[single_col] {
                        1.0 / single_a
                    } else {
                        -1.0 / single_a
                    };
                    if let Some(cert) = synthesize_and_certify_farkas(
                        problem,
                        &trace,
                        &lo_deriv,
                        &hi_deriv,
                        &[(r, seed_mult)],
                        &[],
                    ) {
                        return Ok(PresolveOutcome::Infeasible(cert));
                    }
                    continue;
                }

                // Collect fixed-column dependencies on this row for exact Farkas DAG back-substitution.
                let deps_for = |is_upper_bound: bool| -> Vec<(usize, f64, Option<usize>)> {
                    cols.iter()
                        .zip(vals)
                        .filter_map(|(&k, &a)| {
                            let k = k as usize;
                            if k == single_col || a == 0.0 {
                                return None;
                            }
                            let use_upper = if is_upper_bound {
                                (single_a > 0.0) ^ (a > 0.0)
                            } else {
                                (single_a > 0.0) == (a > 0.0)
                            };
                            let dep_step = if use_upper { hi_deriv[k] } else { lo_deriv[k] };
                            Some((k, a, dep_step))
                        })
                        .collect()
                };

                let mut tightened_lo = false;
                let mut tightened_hi = false;
                let need_lo = new_l.is_finite() && new_l > col_lo[single_col];
                let need_hi = new_u.is_finite() && new_u < col_hi[single_col];
                let deps_lo = if need_lo { deps_for(false) } else { Vec::new() };
                let deps_hi = if need_hi { deps_for(true) } else { Vec::new() };
                if need_lo {
                    col_lo[single_col] = new_l;
                    lo_kind[single_col] = BoundKind::Singleton;
                    let idx = trace.len();
                    trace.push(Derivation {
                        row: r,
                        is_upper: false,
                        coeff: single_a,
                        deps: deps_lo,
                    });
                    lo_deriv[single_col] = Some(idx);
                    tightened_bounds += 1;
                    tightened_lo = true;
                }
                if need_hi {
                    col_hi[single_col] = new_u;
                    hi_kind[single_col] = BoundKind::Singleton;
                    let idx = trace.len();
                    trace.push(Derivation {
                        row: r,
                        is_upper: true,
                        coeff: single_a,
                        deps: deps_hi,
                    });
                    hi_deriv[single_col] = Some(idx);
                    tightened_bounds += 1;
                    tightened_hi = true;
                }
                // Only drop the singleton row if no inexact rounding weakened its original bound
                // beyond what `[col_lo, col_hi]` enforces (exact singletons or strictly tightened).
                let row_enforced_lo = !rlo.is_finite()
                    || if single_a > 0.0 {
                        mul_lo(single_a, col_lo[single_col]) >= rlo
                    } else {
                        mul_lo(single_a, col_hi[single_col]) >= rlo
                    };
                let row_enforced_hi = !rhi.is_finite()
                    || if single_a > 0.0 {
                        mul_hi(single_a, col_hi[single_col]) <= rhi
                    } else {
                        mul_hi(single_a, col_lo[single_col]) <= rhi
                    };
                if row_enforced_lo && row_enforced_hi {
                    row_dropped[r] = true;
                    dropped_singletons.push(DroppedSingleton {
                        row: r,
                        col: single_col,
                        coeff: single_a,
                        tightened_lo,
                        tightened_hi,
                    });
                    changed = true;
                } else if tightened_lo || tightened_hi {
                    changed = true;
                }
                continue;
            }

            // Multi-column row: outward implied-bound propagation (keep row for exact duals).
            for (&j, &a) in cols.iter().zip(vals) {
                let j = j as usize;
                if a == 0.0 || col_fixed[j].is_some() {
                    continue;
                }
                let (at_least, at_most) = if a > 0.0 {
                    (col_lo[j], col_hi[j])
                } else {
                    (col_hi[j], col_lo[j])
                };
                let others_least = least_open.others(least, j, mul_hi(a, at_least), true);
                let others_most = most_open.others(most, j, mul_lo(a, at_most), false);
                let (up, down) = if a > 0.0 {
                    (
                        others_least
                            .filter(|_| rhi.is_finite())
                            .map(|s| div_hi(add_hi(rhi, -s), a)),
                        others_most
                            .filter(|_| rlo.is_finite())
                            .map(|s| div_lo(add_lo(rlo, -s), a)),
                    )
                } else {
                    (
                        others_most
                            .filter(|_| rlo.is_finite())
                            .map(|s| div_hi(add_hi(s, -rlo), -a)),
                        others_least
                            .filter(|_| rhi.is_finite())
                            .map(|s| div_lo(add_lo(s, -rhi), -a)),
                    )
                };

                if let Some(u) = up.filter(|u| u.is_finite()) {
                    if u < col_lo[j] {
                        let seed_mult = -1.0 / a;
                        if let Some(cert) = synthesize_and_certify_farkas(
                            problem,
                            &trace,
                            &lo_deriv,
                            &hi_deriv,
                            &[(r, seed_mult)],
                            &[],
                        ) {
                            return Ok(PresolveOutcome::Infeasible(cert));
                        }
                    } else if col_hi[j].is_infinite()
                        || u < col_hi[j] - 1e-12 * (1.0 + col_hi[j].abs())
                    {
                        let deps: Vec<(usize, f64, Option<usize>)> = cols
                            .iter()
                            .zip(vals)
                            .filter_map(|(&k, &ak)| {
                                let k = k as usize;
                                if k == j || ak == 0.0 {
                                    return None;
                                }
                                let use_upper = (a > 0.0) ^ (ak > 0.0);
                                let dep_step = if use_upper { hi_deriv[k] } else { lo_deriv[k] };
                                Some((k, ak, dep_step))
                            })
                            .collect();
                        col_hi[j] = u;
                        hi_kind[j] = BoundKind::MultiRow;
                        let idx = trace.len();
                        trace.push(Derivation {
                            row: r,
                            is_upper: true,
                            coeff: a,
                            deps,
                        });
                        hi_deriv[j] = Some(idx);
                        tightened_bounds += 1;
                        changed = true;
                    }
                }
                if let Some(l) = down.filter(|l| l.is_finite()) {
                    if l > col_hi[j] {
                        let seed_mult = 1.0 / a;
                        if let Some(cert) = synthesize_and_certify_farkas(
                            problem,
                            &trace,
                            &lo_deriv,
                            &hi_deriv,
                            &[(r, seed_mult)],
                            &[],
                        ) {
                            return Ok(PresolveOutcome::Infeasible(cert));
                        }
                    } else if col_lo[j].is_infinite()
                        || l > col_lo[j] + 1e-12 * (1.0 + col_lo[j].abs())
                    {
                        let deps: Vec<(usize, f64, Option<usize>)> = cols
                            .iter()
                            .zip(vals)
                            .filter_map(|(&k, &ak)| {
                                let k = k as usize;
                                if k == j || ak == 0.0 {
                                    return None;
                                }
                                let use_upper = (a > 0.0) == (ak > 0.0);
                                let dep_step = if use_upper { hi_deriv[k] } else { lo_deriv[k] };
                                Some((k, ak, dep_step))
                            })
                            .collect();
                        col_lo[j] = l;
                        lo_kind[j] = BoundKind::MultiRow;
                        let idx = trace.len();
                        trace.push(Derivation {
                            row: r,
                            is_upper: false,
                            coeff: a,
                            deps,
                        });
                        lo_deriv[j] = Some(idx);
                        tightened_bounds += 1;
                        changed = true;
                    }
                }
            }
        }

        if !changed {
            break;
        }
    }

    // Build reduced LP from surviving rows and unfixed columns.
    let kept_rows: Vec<usize> = (0..m).filter(|&r| !row_dropped[r]).collect();
    let kept_cols: Vec<usize> = (0..n).filter(|&j| col_fixed[j].is_none()).collect();
    let mut col_map = vec![usize::MAX; n];
    for (new_j, &orig_j) in kept_cols.iter().enumerate() {
        col_map[orig_j] = new_j;
    }

    let mut coo = Coo::new(kept_rows.len(), kept_cols.len())
        .map_err(|e| refuse(format!("failed to construct reduced matrix: {e}")))?;
    let mut red_row_lo = Vec::with_capacity(kept_rows.len());
    let mut red_row_hi = Vec::with_capacity(kept_rows.len());
    for (new_r, &orig_r) in kept_rows.iter().enumerate() {
        red_row_lo.push(row_lo[orig_r]);
        red_row_hi.push(row_hi[orig_r]);
        let (cols, vals) = problem.a.row(orig_r);
        for (&orig_j, &a) in cols.iter().zip(vals) {
            let new_j = col_map[orig_j as usize];
            if new_j != usize::MAX && a != 0.0 {
                coo.push(new_r, new_j, a).map_err(|e| {
                    refuse(format!("reduced entry ({new_r}, {new_j}) rejected: {e}"))
                })?;
            }
        }
    }
    let csr = coo.assemble();
    let red_c: Vec<f64> = kept_cols.iter().map(|&j| problem.c[j]).collect();
    let red_col_lo: Vec<f64> = kept_cols.iter().map(|&j| col_lo[j]).collect();
    let red_col_hi: Vec<f64> = kept_cols.iter().map(|&j| col_hi[j]).collect();
    let reduced = LpProblem::new(red_c, &csr, red_row_lo, red_row_hi, red_col_lo, red_col_hi)?;

    let removed_rows = m - kept_rows.len();
    let fixed_cols = fixed_values.len();

    Ok(PresolveOutcome::Reduced(Box::new(PresolvedLp {
        orig_rows: m,
        orig_cols: n,
        kept_rows,
        kept_cols,
        fixed_values,
        dropped_singletons,
        objective_offset: Qty::new(objective_offset),
        tightened_bounds,
        removed_rows,
        fixed_cols,
        reduced,
    })))
}

/// Runs deterministic [`presolve`] followed by Halpern restarted PDHG ([`crate::pdlp::solve_rpdhg`]),
/// postsolving both primal and dual solutions and certifying every bound or ray strictly against
/// the original `problem`.
///
/// # Errors
/// `FMINE-REF-207` for invalid solver options or worker thread failure.
pub fn solve_presolved(
    problem: &LpProblem,
    options: &PdlpOptions,
) -> Result<PdlpSolution, Refusal> {
    let tol = options.tolerance.value();
    if !(tol > 0.0 && tol < 1.0) {
        return Err(refuse(format!("tolerance {tol} is outside (0, 1)")));
    }
    if options.max_iterations == 0 {
        return Err(refuse("max_iterations is 0"));
    }

    match presolve(problem)? {
        PresolveOutcome::Infeasible(cert) => {
            let ray: Vec<f64> = cert.ray().iter().map(|v| v.value()).collect();
            PdlpSolution::from_presolve_infeasible(problem, ray)
        }
        PresolveOutcome::Reduced(presolved) => {
            // Closed-form box solution when all rows were eliminated, OR when all columns were
            // eliminated AND every surviving empty row contains 0.0.
            let surviving_empty_rows_feasible = presolved.reduced.cols() == 0
                && presolved
                    .reduced
                    .row_lo
                    .iter()
                    .zip(&presolved.reduced.row_hi)
                    .all(|(&lo, &hi)| lo <= 0.0 && 0.0 <= hi);
            if presolved.reduced.rows() == 0 || surviving_empty_rows_feasible {
                let mut x_red = Vec::with_capacity(presolved.reduced.cols());
                for j in 0..presolved.reduced.cols() {
                    let cj = presolved.reduced.c[j];
                    let l = presolved.reduced.col_lo[j];
                    let u = presolved.reduced.col_hi[j];
                    if cj < 0.0 {
                        if u.is_infinite() {
                            let mut d = vec![0.0f64; problem.cols()];
                            d[presolved.kept_cols[j]] = 1.0;
                            if let Some((cert_ray, _, _, _, _)) =
                                certify_unboundedness_raw(problem, &d, true)
                            {
                                return PdlpSolution::from_presolve_unbounded(problem, cert_ray);
                            }
                            return crate::pdlp::solve_rpdhg(problem, options);
                        }
                        x_red.push(Qty::new(u));
                    } else if cj > 0.0 {
                        if l.is_infinite() {
                            let mut d = vec![0.0f64; problem.cols()];
                            d[presolved.kept_cols[j]] = -1.0;
                            if let Some((cert_ray, _, _, _, _)) =
                                certify_unboundedness_raw(problem, &d, true)
                            {
                                return PdlpSolution::from_presolve_unbounded(problem, cert_ray);
                            }
                            return crate::pdlp::solve_rpdhg(problem, options);
                        }
                        x_red.push(Qty::new(l));
                    } else {
                        x_red.push(Qty::new(0.0f64.max(l).min(u)));
                    }
                }
                let x_orig = presolved.postsolve_primal(&x_red)?;
                let y_red = vec![Qty::new(0.0); presolved.reduced.rows()];
                let y_orig = presolved.postsolve_dual(problem, &y_red)?;
                let candidate = PdlpSolution::from_presolve_point(
                    problem,
                    PdlpStatus::Optimal,
                    x_orig,
                    y_orig.clone(),
                    y_orig,
                    0,
                    0,
                )?;
                let pr = candidate.progress();
                let pobj = pr.primal_objective.value();
                let dobj = pr.dual_objective.value();
                let strict_gap = (pobj - dobj).abs() / (1.0 + pobj.abs().max(dobj.abs()));
                if pr.relative_primal_residual.value() <= tol
                    && pr.relative_dual_residual.value() <= tol
                    && strict_gap <= tol
                {
                    return Ok(candidate);
                }
                return crate::pdlp::solve_rpdhg(problem, options);
            }
            if presolved.reduced.cols() == 0 {
                // Surviving empty row(s) do not contain 0.0 -> infeasible; solve original directly.
                return crate::pdlp::solve_rpdhg(problem, options);
            }

            let sol = crate::pdlp::solve_rpdhg(&presolved.reduced, options)?;
            match sol.status() {
                PdlpStatus::Infeasible => {
                    if let Some(red_ray) = sol.infeasibility_ray() {
                        let mut orig_ray = vec![0.0f64; problem.rows()];
                        for (&orig_i, val) in presolved.kept_rows.iter().zip(red_ray) {
                            orig_ray[orig_i] = val.value();
                        }
                        let mut implied: Implied = None;
                        if let Some((cert_ray, _, _, _, _, _)) =
                            certify_farkas_raw(problem, &orig_ray, &mut implied)
                        {
                            return PdlpSolution::from_presolve_infeasible(problem, cert_ray);
                        }
                    }
                    // Fallback to direct solve on original problem so every certificate is strict.
                    crate::pdlp::solve_rpdhg(problem, options)
                }
                PdlpStatus::Unbounded => {
                    if let Some(red_ray) = sol.unbounded_ray() {
                        let mut orig_d = vec![0.0f64; problem.cols()];
                        for (&orig_j, val) in presolved.kept_cols.iter().zip(red_ray) {
                            orig_d[orig_j] = val.value();
                        }
                        if let Some((cert_ray, _, _, _, _)) =
                            certify_unboundedness_raw(problem, &orig_d, true)
                        {
                            return PdlpSolution::from_presolve_unbounded(problem, cert_ray);
                        }
                    }
                    crate::pdlp::solve_rpdhg(problem, options)
                }
                status @ (PdlpStatus::Optimal
                | PdlpStatus::IterationLimit
                | PdlpStatus::Stopped) => {
                    let x_orig = presolved.postsolve_primal(sol.x())?;
                    let y_orig = presolved.postsolve_dual(problem, sol.y())?;
                    let best_y_orig = presolved.postsolve_dual(problem, sol.bound_multipliers())?;
                    let candidate = PdlpSolution::from_presolve_point(
                        problem,
                        status,
                        x_orig,
                        y_orig,
                        best_y_orig,
                        sol.progress().iterations,
                        sol.progress().restarts,
                    )?;
                    if status == PdlpStatus::Optimal {
                        let pr = candidate.progress();
                        let pobj = pr.primal_objective.value();
                        let dobj = pr.dual_objective.value();
                        let strict_gap = (pobj - dobj).abs() / (1.0 + pobj.abs().max(dobj.abs()));
                        if pr.relative_primal_residual.value() > tol
                            || pr.relative_dual_residual.value() > tol
                            || strict_gap > tol
                        {
                            return crate::pdlp::solve_rpdhg(problem, options);
                        }
                    }
                    Ok(candidate)
                }
            }
        }
    }
}
