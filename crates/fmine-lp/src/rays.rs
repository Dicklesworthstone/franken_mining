//! Outward-interval Farkas infeasibility rays and primal unboundedness (dual-infeasibility)
//! recession rays (`NB-22.1`, plan §15.4).
//! Determinism: BitwisePortable (IEEE `+ − × ÷`, `mul_add`, `next_up`/`next_down` in fixed index
//! order; zero transcendental calls).
//!
//! Both ray certificates are mathematically verified by outward-directed IEEE-754 EFT arithmetic:
//! - [`certified_farkas_ray`] proves `0·x ≥ bound_on_zero_lo > 0` for every point `x` meeting the
//!   rows and column bounds, so no feasible point exists.
//! - [`certified_unboundedness`] proves `d ∈ rec(X)` (every finite column bound and finite row
//!   side holds under outward rounding for all `t ≥ 0`) and `c·d ≤ objective_rate_hi < 0`, so no
//!   finite dual lower bound exists and every feasible point descends to `−∞` along `d`.

use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::Qty;

use crate::pdlp::LpProblem;
use crate::pdlp::bound::{
    Implied, add_hi, add_lo, certify_interval, check_multipliers, mul_hi, mul_lo,
    shift_for_farkas_open_columns,
};
use crate::{LpScalar, ObjectiveValue};

fn refuse(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, detail)
}

/// Outward-interval verified Farkas proof of primal infeasibility (`bᵀy > 0`, `−Aᵀy` in dual cone).
#[derive(Debug, Clone, PartialEq)]
pub struct FarkasCertificate {
    ray: Vec<Qty<LpScalar>>,
    bound_on_zero_lo: Qty<ObjectiveValue>,
    bound_on_zero_hi: Qty<ObjectiveValue>,
    repaired_rows: usize,
    implied_columns: usize,
    shifted_open_columns: bool,
}

impl FarkasCertificate {
    pub(crate) fn from_verified(
        ray: Vec<f64>,
        bound_on_zero_lo: f64,
        bound_on_zero_hi: f64,
        repaired_rows: usize,
        implied_columns: usize,
        shifted_open_columns: bool,
    ) -> Self {
        Self {
            ray: ray.into_iter().map(Qty::new).collect(),
            bound_on_zero_lo: Qty::new(bound_on_zero_lo),
            bound_on_zero_hi: Qty::new(bound_on_zero_hi),
            repaired_rows,
            implied_columns,
            shifted_open_columns,
        }
    }

    /// Certified row multipliers `y`, one per row of the LP.
    #[must_use]
    pub fn ray(&self) -> &[Qty<LpScalar>] {
        &self.ray
    }

    /// Outward lower bound on `0·x` over the feasible set, strictly positive (`> 0`).
    #[must_use]
    pub const fn bound_on_zero(&self) -> Qty<ObjectiveValue> {
        self.bound_on_zero_lo
    }

    /// Outward upper enclosure of the Farkas bound on `0·x`.
    #[must_use]
    pub const fn bound_on_zero_hi(&self) -> Qty<ObjectiveValue> {
        self.bound_on_zero_hi
    }

    /// Multipliers zeroed because their sign needed an infinite row bound.
    #[must_use]
    pub const fn repaired_rows(&self) -> usize {
        self.repaired_rows
    }

    /// Open columns bounded via outward row-implied bounds during certification.
    #[must_use]
    pub const fn implied_columns(&self) -> usize {
        self.implied_columns
    }

    /// `true` iff open-column zero-cost multiplier shifting was required before certification.
    #[must_use]
    pub const fn shifted_open_columns(&self) -> bool {
        self.shifted_open_columns
    }

    /// INV-002: solver certificates never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: solver certificates never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: solver certificates never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: solver certificates never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Outward-interval verified primal recession ray proving dual infeasibility / unboundedness
/// (`d ∈ rec(X)` and `c·d < 0`).
#[derive(Debug, Clone, PartialEq)]
pub struct PrimalRayCertificate {
    ray: Vec<Qty<LpScalar>>,
    objective_rate_lo: Qty<ObjectiveValue>,
    objective_rate_hi: Qty<ObjectiveValue>,
    repaired_columns: usize,
    polished_equality_rows: usize,
}

impl PrimalRayCertificate {
    /// Certified primal recession direction `d`, one coordinate per column.
    #[must_use]
    pub fn ray(&self) -> &[Qty<LpScalar>] {
        &self.ray
    }

    /// Outward lower enclosure of `c·d`.
    #[must_use]
    pub const fn objective_rate_lo(&self) -> Qty<ObjectiveValue> {
        self.objective_rate_lo
    }

    /// Outward upper enclosure of `c·d`, strictly negative (`< 0`).
    #[must_use]
    pub const fn objective_rate_hi(&self) -> Qty<ObjectiveValue> {
        self.objective_rate_hi
    }

    /// Coordinates zeroed because their sign pointed into a finite column bound.
    #[must_use]
    pub const fn repaired_columns(&self) -> usize {
        self.repaired_columns
    }

    /// Equality rows polished before strict outward verification.
    #[must_use]
    pub const fn polished_equality_rows(&self) -> usize {
        self.polished_equality_rows
    }

    /// INV-002: solver certificates never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: solver certificates never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: solver certificates never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: solver certificates never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Certifies `y` (or its zero-cost open-column shift) as an outward-verified Farkas proof of
/// primal infeasibility.
///
/// # Errors
/// `FMINE-REF-207` when `y` does not hold one finite value per row of `problem`.
pub fn certified_farkas_ray(
    problem: &LpProblem,
    y: &[Qty<LpScalar>],
) -> Result<Option<FarkasCertificate>, Refusal> {
    let raw: Vec<f64> = y.iter().map(|v| v.value()).collect();
    check_multipliers(problem, &raw)?;
    let mut implied: Implied = None;
    Ok(certify_farkas_raw(problem, &raw, &mut implied).map(
        |(ray, lo, hi, repaired, implied_cols, shifted)| FarkasCertificate {
            ray: ray.into_iter().map(Qty::new).collect(),
            bound_on_zero_lo: Qty::new(lo),
            bound_on_zero_hi: Qty::new(hi),
            repaired_rows: repaired,
            implied_columns: implied_cols,
            shifted_open_columns: shifted,
        },
    ))
}

/// Internal raw Farkas certifier sharing `implied` bounds across solver evaluations.
pub(crate) fn certify_farkas_raw(
    problem: &LpProblem,
    y: &[f64],
    implied: &mut Implied,
) -> Option<(Vec<f64>, f64, f64, usize, usize, bool)> {
    if let Some((lo, hi, repaired, implied_cols)) = certify_interval(problem, true, y, implied)
        && lo > 0.0
    {
        return Some((y.to_vec(), lo, hi, repaired, implied_cols, false));
    }
    if let Some(shifted) = shift_for_farkas_open_columns(problem, y)
        && let Some((lo, hi, repaired, implied_cols)) =
            certify_interval(problem, true, &shifted, implied)
        && lo > 0.0
    {
        return Some((shifted, lo, hi, repaired, implied_cols, true));
    }
    None
}

fn check_primal_direction(problem: &LpProblem, d: &[f64]) -> Result<(), Refusal> {
    if d.len() != problem.cols() {
        return Err(refuse(format!(
            "{} direction entries for {} columns",
            d.len(),
            problem.cols()
        )));
    }
    if let Some(j) = d.iter().position(|v| !v.is_finite()) {
        return Err(refuse(format!("direction entry {j} is {}", d[j])));
    }
    Ok(())
}

/// Repairs coordinates of `d` onto the exact column recession cone (`d_j ≥ 0` if `col_lo[j]` is
/// finite; `d_j ≤ 0` if `col_hi[j]` is finite).
fn repair_column_recession(problem: &LpProblem, d: &[f64]) -> (Vec<f64>, usize) {
    let mut repaired = 0usize;
    let mut out = Vec::with_capacity(d.len());
    for ((&dj, &lo), &hi) in d.iter().zip(&problem.col_lo).zip(&problem.col_hi) {
        let forbidden_pos = dj > 0.0 && hi.is_finite();
        let forbidden_neg = dj < 0.0 && lo.is_finite();
        if forbidden_pos || forbidden_neg {
            repaired += 1;
            out.push(0.0);
        } else {
            out.push(dj);
        }
    }
    (out, repaired)
}

/// Strict outward-interval verifier for a column-repaired recession direction `ds`.
fn verify_strict_recession(problem: &LpProblem, ds: &[f64]) -> Option<(f64, f64)> {
    // 1. Verify objective slope `c·ds` has strictly negative outward upper bound `cd_hi < 0`.
    let mut cd_lo = 0.0f64;
    let mut cd_hi = 0.0f64;
    for (&cj, &dj) in problem.c.iter().zip(ds) {
        if cj != 0.0 && dj != 0.0 {
            cd_lo = add_lo(cd_lo, mul_lo(cj, dj));
            cd_hi = add_hi(cd_hi, mul_hi(cj, dj));
        }
    }
    if !(cd_lo.is_finite() && cd_hi.is_finite()) || cd_hi >= 0.0 {
        return None;
    }

    // 2. Verify every row `i` stays inside its recession cone under outward EFT intervals.
    for i in 0..problem.rows() {
        let rlo = problem.row_lo[i];
        let rhi = problem.row_hi[i];
        if !rlo.is_finite() && !rhi.is_finite() {
            continue;
        }
        let (cols, vals) = problem.a.row(i);
        let mut ad_lo = 0.0f64;
        let mut ad_hi = 0.0f64;
        for (&j, &a) in cols.iter().zip(vals) {
            let dj = ds[j as usize];
            if a != 0.0 && dj != 0.0 {
                ad_lo = add_lo(ad_lo, mul_lo(a, dj));
                ad_hi = add_hi(ad_hi, mul_hi(a, dj));
            }
        }
        if !(ad_lo.is_finite() && ad_hi.is_finite()) {
            return None;
        }
        if rhi.is_finite() && ad_hi > 0.0 {
            return None;
        }
        if rlo.is_finite() && ad_lo < 0.0 {
            return None;
        }
    }
    Some((cd_lo, cd_hi))
}

/// Heuristic cleaner for noisy PDHG primal rays: normalizes `ds`, zeros sub-1e-12 dust, and
/// attempts a single exact coordinate solve per equality row without touching locked columns.
/// Output is strictly a candidate and MUST pass [`verify_strict_recession`].
fn polish_primal_recession(problem: &LpProblem, ds: &[f64]) -> Option<(Vec<f64>, usize)> {
    let max_abs = ds.iter().fold(0.0f64, |acc, &v| acc.max(v.abs()));
    if !(max_abs.is_finite() && max_abs > 0.0) {
        return None;
    }
    let cutoff = 1e-12;
    let mut cand: Vec<f64> = ds
        .iter()
        .map(|&v| {
            let scaled = v / max_abs;
            if scaled.abs() <= cutoff { 0.0 } else { scaled }
        })
        .collect();
    let mut locked = vec![false; problem.cols()];
    let mut polished = 0usize;

    for i in 0..problem.rows() {
        let rlo = problem.row_lo[i];
        let rhi = problem.row_hi[i];
        if !(rlo.is_finite() && rhi.is_finite() && rlo == rhi) {
            continue;
        }
        let (cols, vals) = problem.a.row(i);
        let mut ad_lo = 0.0f64;
        let mut ad_hi = 0.0f64;
        for (&j, &a) in cols.iter().zip(vals) {
            let dj = cand[j as usize];
            if a != 0.0 && dj != 0.0 {
                ad_lo = add_lo(ad_lo, mul_lo(a, dj));
                ad_hi = add_hi(ad_hi, mul_hi(a, dj));
            }
        }
        if ad_lo >= 0.0 && ad_hi <= 0.0 {
            for &j in cols {
                if cand[j as usize] != 0.0 {
                    locked[j as usize] = true;
                }
            }
            continue;
        }
        // Pick an unlocked non-zero column in this equality row with largest |a_ij| to absorb
        // floating-point drift exactly.
        let mut pivot: Option<(usize, f64)> = None;
        for (&j, &a) in cols.iter().zip(vals) {
            let j = j as usize;
            if a == 0.0 || locked[j] || cand[j] == 0.0 {
                continue;
            }
            if pivot.is_none_or(|(_, best_a)| a.abs() > best_a.abs()) {
                pivot = Some((j, a));
            }
        }
        let Some((pj, pa)) = pivot else {
            continue;
        };
        let mut other_sum = 0.0f64;
        for (&j, &a) in cols.iter().zip(vals) {
            let j = j as usize;
            if j != pj && a != 0.0 && cand[j] != 0.0 {
                other_sum += a * cand[j];
            }
        }
        let new_val = -other_sum / pa;
        let ok_bounds = new_val.is_finite()
            && !(new_val > 0.0 && problem.col_hi[pj].is_finite())
            && !(new_val < 0.0 && problem.col_lo[pj].is_finite());
        if ok_bounds {
            cand[pj] = new_val;
            polished += 1;
            for &j in cols {
                if cand[j as usize] != 0.0 {
                    locked[j as usize] = true;
                }
            }
        }
    }
    Some((cand, polished))
}

/// Strictly certifies `d` as an outward-interval verified primal recession ray (`d ∈ rec(X)` and
/// `c·d < 0`).
///
/// Coordinates pointing into a finite column bound are repaired to `0.0` before verification.
/// Returns `Ok(None)` whenever any row recession bound fails or `c·d` is not strictly negative
/// under outward rounding.
///
/// # Errors
/// `FMINE-REF-207` when `d` does not hold one finite value per column of `problem`.
pub fn certified_unboundedness(
    problem: &LpProblem,
    d: &[Qty<LpScalar>],
) -> Result<Option<PrimalRayCertificate>, Refusal> {
    let raw: Vec<f64> = d.iter().map(|v| v.value()).collect();
    check_primal_direction(problem, &raw)?;
    Ok(certify_unboundedness_raw(problem, &raw, false).map(
        |(ray, cd_lo, cd_hi, repaired, polished)| PrimalRayCertificate {
            ray: ray.into_iter().map(Qty::new).collect(),
            objective_rate_lo: Qty::new(cd_lo),
            objective_rate_hi: Qty::new(cd_hi),
            repaired_columns: repaired,
            polished_equality_rows: polished,
        },
    ))
}

/// Internal raw primal recession ray certifier used by the solver engine.
pub(crate) fn certify_unboundedness_raw(
    problem: &LpProblem,
    d: &[f64],
    allow_polish: bool,
) -> Option<(Vec<f64>, f64, f64, usize, usize)> {
    let (ds, repaired) = repair_column_recession(problem, d);
    if let Some((cd_lo, cd_hi)) = verify_strict_recession(problem, &ds) {
        return Some((ds, cd_lo, cd_hi, repaired, 0));
    }
    if allow_polish
        && let Some((polished, count)) = polish_primal_recession(problem, &ds)
        && let Some((cd_lo, cd_hi)) = verify_strict_recession(problem, &polished)
    {
        return Some((polished, cd_lo, cd_hi, repaired, count));
    }
    None
}
