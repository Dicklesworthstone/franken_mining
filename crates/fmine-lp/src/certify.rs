//! Neumaier–Shcherbina outward-directed interval safe dual bounds and exact `i128` rational dual
//! verification (`NB-22.1`, PO-PUSH-4, plan §15.4).
//! Determinism: BitwisePortable (IEEE `+ − × ÷`, `mul_add`, `next_up`/`next_down`, and exact
//! `i128` rational arithmetic in fixed index order; zero platform rounding-mode calls, zero
//! transcendental calls).
//!
//! For any row multipliers `y` and any feasible `x` of
//! `minimise c·x subject to row_lo ≤ A x ≤ row_hi, col_lo ≤ x ≤ col_hi`:
//! - [`certified_dual_interval`] encloses the exact Lagrangian dual value `L(y)` in a guaranteed
//!   outward interval `[lo, hi]` with `lo ≤ L(y) ≤ hi` and `lo ≤ c·x*`. No floating-point
//!   cancellation can ever forge an invalid lower bound.
//! - [`certify_rational_dual_bound`] verifies weak duality in exact zero-rounding `ℚ` over `i128`
//!   checked rationals, refusing any arithmetic overflow with `FMINE-REF-207`.

use std::cmp::Ordering;

use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::Qty;

use crate::pdlp::LpProblem;
use crate::pdlp::bound::{certify_interval, check_multipliers, div_hi, div_lo};
use crate::{LpScalar, ObjectiveValue};

fn refuse(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NumericalCertificateFailed207, detail)
}

/// Outward-directed interval enclosure `[lo, hi]` of a certified Lagrangian dual bound `L(y)`.
///
/// `lo` is a mathematically valid lower bound on `min c·x` over every feasible `x`; `hi` is an
/// outward upper enclosure of the evaluated Lagrangian `L(y)`, so `lo ≤ L(y) ≤ hi`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SafeDualInterval {
    lo: Qty<ObjectiveValue>,
    hi: Qty<ObjectiveValue>,
    repaired_rows: usize,
    implied_columns: usize,
    exact_rational_verified: bool,
}

impl SafeDualInterval {
    /// Certified lower bound: no feasible `x` has `c·x` below `lo()`.
    #[must_use]
    pub const fn lo(&self) -> Qty<ObjectiveValue> {
        self.lo
    }

    /// Outward upper enclosure of the evaluated Lagrangian `L(y)` (`lo() ≤ L(y) ≤ hi()`).
    #[must_use]
    pub const fn hi(&self) -> Qty<ObjectiveValue> {
        self.hi
    }

    /// Outward width `hi − lo ≥ 0` measuring floating-point enclosure slack on `L(y)`.
    #[must_use]
    pub fn width(&self) -> Qty<ObjectiveValue> {
        Qty::new((self.hi.value() - self.lo.value()).max(0.0))
    }

    /// Count of multipliers repaired to zero because their sign required an infinite row bound.
    #[must_use]
    pub const fn repaired_rows(&self) -> usize {
        self.repaired_rows
    }

    /// Count of open columns whose reduced-cost term used a row-implied bound.
    #[must_use]
    pub const fn implied_columns(&self) -> usize {
        self.implied_columns
    }

    /// `true` iff this interval was lifted from an exact `i128` rational dual proof.
    #[must_use]
    pub const fn exact_rational_verified(&self) -> bool {
        self.exact_rational_verified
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

/// Certifies the outward-directed interval `[lo, hi]` enclosing `L(y)` for `problem`.
///
/// Returns `Ok(None)` when an open column's reduced cost points toward an infinite bound with no
/// finite implied bound (or when the outward enclosure is non-finite).
///
/// # Errors
/// `FMINE-REF-207` when `y` does not hold one finite value per row of `problem`.
pub fn certified_dual_interval(
    problem: &LpProblem,
    y: &[Qty<LpScalar>],
) -> Result<Option<SafeDualInterval>, Refusal> {
    let raw: Vec<f64> = y.iter().map(|v| v.value()).collect();
    check_multipliers(problem, &raw)?;
    Ok(
        certify_interval(problem, false, &raw, &mut None).map(|(lo, hi, repaired, implied)| {
            SafeDualInterval {
                lo: Qty::new(lo),
                hi: Qty::new(hi),
                repaired_rows: repaired,
                implied_columns: implied,
                exact_rational_verified: false,
            }
        }),
    )
}

/// Exact reduced rational number `num / den` (`den > 0`, `gcd(|num|, den) = 1`) backed by checked
/// `i128` arithmetic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rational {
    num: i128,
    den: i128,
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Exact 256-bit unsigned product `(hi, lo)` of two `u128` integers for overflow-free comparison.
fn mul_u128_wide(a: u128, b: u128) -> (u128, u128) {
    let a_lo = a & 0xFFFF_FFFF_FFFF_FFFF;
    let a_hi = a >> 64;
    let b_lo = b & 0xFFFF_FFFF_FFFF_FFFF;
    let b_hi = b >> 64;

    let p0 = a_lo * b_lo;
    let p1 = a_lo * b_hi;
    let p2 = a_hi * b_lo;
    let p3 = a_hi * b_hi;

    let mid = (p0 >> 64) + (p1 & 0xFFFF_FFFF_FFFF_FFFF) + (p2 & 0xFFFF_FFFF_FFFF_FFFF);
    let lo = (p0 & 0xFFFF_FFFF_FFFF_FFFF) | (mid << 64);
    let hi = p3 + (p1 >> 64) + (p2 >> 64) + (mid >> 64);
    (hi, lo)
}

impl Rational {
    /// Constructs a canonical reduced rational `num / den`.
    ///
    /// # Errors
    /// `FMINE-REF-207` when `den == 0` or normalizing `i128::MIN` overflows.
    pub fn new(num: i128, den: i128) -> Result<Self, Refusal> {
        if den == 0 {
            return Err(refuse("rational denominator is zero"));
        }
        if num == 0 {
            return Ok(Self { num: 0, den: 1 });
        }
        let neg = (num < 0) ^ (den < 0);
        let na = num.unsigned_abs();
        let da = den.unsigned_abs();
        let g = gcd_u128(na, da);
        let rn = na / g;
        let rd = da / g;
        let den_i =
            i128::try_from(rd).map_err(|_| refuse("rational denominator overflowed i128"))?;
        let num_i = if neg {
            if rn == (i128::MAX as u128) + 1 {
                i128::MIN
            } else {
                let pos =
                    i128::try_from(rn).map_err(|_| refuse("rational numerator overflowed i128"))?;
                -pos
            }
        } else {
            i128::try_from(rn).map_err(|_| refuse("rational numerator overflowed i128"))?
        };
        Ok(Self {
            num: num_i,
            den: den_i,
        })
    }

    /// Exact integer as a rational (`n / 1`).
    #[must_use]
    pub const fn from_int(n: i128) -> Self {
        Self { num: n, den: 1 }
    }

    /// Exact additive identity `0 / 1`.
    #[must_use]
    pub const fn zero() -> Self {
        Self { num: 0, den: 1 }
    }

    /// Signed numerator.
    #[must_use]
    pub const fn num(&self) -> i128 {
        self.num
    }

    /// Strictly positive denominator.
    #[must_use]
    pub const fn den(&self) -> i128 {
        self.den
    }

    /// `true` iff `self > 0`.
    #[must_use]
    pub const fn is_positive(&self) -> bool {
        self.num > 0
    }

    /// `true` iff `self < 0`.
    #[must_use]
    pub const fn is_negative(&self) -> bool {
        self.num < 0
    }

    /// `true` iff `self == 0`.
    #[must_use]
    pub const fn is_zero(&self) -> bool {
        self.num == 0
    }

    /// Checked negation.
    ///
    /// # Errors
    /// `FMINE-REF-207` on `i128::MIN` negation overflow.
    pub fn checked_neg(self) -> Result<Self, Refusal> {
        let num = self
            .num
            .checked_neg()
            .ok_or_else(|| refuse("rational negation overflowed i128"))?;
        Ok(Self { num, den: self.den })
    }

    /// Checked addition with pre-reduction by `gcd(den_a, den_b)`.
    ///
    /// # Errors
    /// `FMINE-REF-207` on `i128` overflow.
    pub fn checked_add(self, rhs: Self) -> Result<Self, Refusal> {
        if self.num == 0 {
            return Ok(rhs);
        }
        if rhs.num == 0 {
            return Ok(self);
        }
        let g = gcd_u128(self.den.unsigned_abs(), rhs.den.unsigned_abs());
        let g_i = i128::try_from(g).map_err(|_| refuse("rational gcd overflowed i128"))?;
        let d1 = self.den / g_i;
        let d2 = rhs.den / g_i;
        let lhs_term = self
            .num
            .checked_mul(d2)
            .ok_or_else(|| refuse("rational add numerator lhs overflowed i128"))?;
        let rhs_term = rhs
            .num
            .checked_mul(d1)
            .ok_or_else(|| refuse("rational add numerator rhs overflowed i128"))?;
        let num = lhs_term
            .checked_add(rhs_term)
            .ok_or_else(|| refuse("rational add numerator sum overflowed i128"))?;
        let den = self
            .den
            .checked_mul(d2)
            .ok_or_else(|| refuse("rational add denominator overflowed i128"))?;
        Self::new(num, den)
    }

    /// Checked subtraction.
    ///
    /// # Errors
    /// `FMINE-REF-207` on `i128` overflow.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, Refusal> {
        self.checked_add(rhs.checked_neg()?)
    }

    /// Checked multiplication with cross-cancellation before multiplying.
    ///
    /// # Errors
    /// `FMINE-REF-207` on `i128` overflow.
    pub fn checked_mul(self, rhs: Self) -> Result<Self, Refusal> {
        if self.num == 0 || rhs.num == 0 {
            return Ok(Self::zero());
        }
        let g1 = gcd_u128(self.num.unsigned_abs(), rhs.den.unsigned_abs());
        let g2 = gcd_u128(rhs.num.unsigned_abs(), self.den.unsigned_abs());
        let g1_i = i128::try_from(g1).map_err(|_| refuse("rational mul gcd overflowed i128"))?;
        let g2_i = i128::try_from(g2).map_err(|_| refuse("rational mul gcd overflowed i128"))?;
        let n1 = self.num / g1_i;
        let d2 = rhs.den / g1_i;
        let n2 = rhs.num / g2_i;
        let d1 = self.den / g2_i;
        let num = n1
            .checked_mul(n2)
            .ok_or_else(|| refuse("rational mul numerator overflowed i128"))?;
        let den = d1
            .checked_mul(d2)
            .ok_or_else(|| refuse("rational mul denominator overflowed i128"))?;
        Self::new(num, den)
    }

    /// Outward IEEE-754 enclosure `(lo, hi)` guaranteeing `lo ≤ num / den ≤ hi`.
    #[must_use]
    pub fn outward_f64_bounds(self) -> (Qty<ObjectiveValue>, Qty<ObjectiveValue>) {
        if self.num == 0 {
            return (Qty::new(0.0), Qty::new(0.0));
        }
        const EXACT_INT_LIMIT: u128 = 1u128 << 53;
        let na = self.num.unsigned_abs();
        let da = self.den.unsigned_abs();
        let nf = na as f64;
        let df = da as f64;
        let (n_lo, n_hi) = if na <= EXACT_INT_LIMIT {
            (nf, nf)
        } else {
            (nf.next_down().max(0.0), nf.next_up())
        };
        let (d_lo, d_hi) = if da <= EXACT_INT_LIMIT {
            (df, df)
        } else {
            (df.next_down().max(f64::MIN_POSITIVE), df.next_up())
        };
        let pos_lo = div_lo(n_lo, d_hi);
        let pos_hi = div_hi(n_hi, d_lo);
        if self.num < 0 {
            (Qty::new(-pos_hi), Qty::new(-pos_lo))
        } else {
            (Qty::new(pos_lo), Qty::new(pos_hi))
        }
    }
}

impl Ord for Rational {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.num.cmp(&0), other.num.cmp(&0)) {
            (Ordering::Less, Ordering::Equal | Ordering::Greater) => Ordering::Less,
            (Ordering::Equal, Ordering::Greater) => Ordering::Less,
            (Ordering::Greater, Ordering::Equal | Ordering::Less) => Ordering::Greater,
            (Ordering::Equal, Ordering::Less) => Ordering::Greater,
            (Ordering::Equal, Ordering::Equal) => Ordering::Equal,
            (Ordering::Greater, Ordering::Greater) => {
                let lhs = mul_u128_wide(self.num.unsigned_abs(), other.den.unsigned_abs());
                let rhs = mul_u128_wide(other.num.unsigned_abs(), self.den.unsigned_abs());
                lhs.cmp(&rhs)
            }
            (Ordering::Less, Ordering::Less) => {
                let lhs = mul_u128_wide(self.num.unsigned_abs(), other.den.unsigned_abs());
                let rhs = mul_u128_wide(other.num.unsigned_abs(), self.den.unsigned_abs());
                rhs.cmp(&lhs)
            }
        }
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Extended rational bound (`−∞`, finite `Rational`, or `+∞`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RationalBound {
    NegInf,
    Finite(Rational),
    PosInf,
}

impl Ord for RationalBound {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::NegInf, Self::NegInf) | (Self::PosInf, Self::PosInf) => Ordering::Equal,
            (Self::NegInf, _) | (_, Self::PosInf) => Ordering::Less,
            (Self::PosInf, _) | (_, Self::NegInf) => Ordering::Greater,
            (Self::Finite(a), Self::Finite(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for RationalBound {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Exact rational linear program `min c·x s.t. row_lo ≤ A x ≤ row_hi, col_lo ≤ x ≤ col_hi`.
#[derive(Debug, Clone)]
pub struct RationalLp {
    c: Vec<Rational>,
    rows: Vec<Vec<(usize, Rational)>>,
    row_lo: Vec<RationalBound>,
    row_hi: Vec<RationalBound>,
    col_lo: Vec<RationalBound>,
    col_hi: Vec<RationalBound>,
}

impl RationalLp {
    /// Validates dimensions, column indices, and bound ordering.
    ///
    /// # Errors
    /// `FMINE-REF-207` when lengths disagree, a column index is out of range, or `lo > hi`.
    pub fn new(
        c: Vec<Rational>,
        rows: Vec<Vec<(usize, Rational)>>,
        row_lo: Vec<RationalBound>,
        row_hi: Vec<RationalBound>,
        col_lo: Vec<RationalBound>,
        col_hi: Vec<RationalBound>,
    ) -> Result<Self, Refusal> {
        let m = rows.len();
        let n = c.len();
        if row_lo.len() != m || row_hi.len() != m {
            return Err(refuse(format!(
                "rational LP row bounds ({}, {}) do not match {m} rows",
                row_lo.len(),
                row_hi.len()
            )));
        }
        if col_lo.len() != n || col_hi.len() != n {
            return Err(refuse(format!(
                "rational LP column bounds ({}, {}) do not match {n} columns",
                col_lo.len(),
                col_hi.len()
            )));
        }
        for (i, (&lo, &hi)) in row_lo.iter().zip(&row_hi).enumerate() {
            if lo > hi || lo == RationalBound::PosInf || hi == RationalBound::NegInf {
                return Err(refuse(format!("rational LP row {i} has invalid bounds")));
            }
        }
        for (j, (&lo, &hi)) in col_lo.iter().zip(&col_hi).enumerate() {
            if lo > hi || lo == RationalBound::PosInf || hi == RationalBound::NegInf {
                return Err(refuse(format!("rational LP column {j} has invalid bounds")));
            }
        }
        for (i, row) in rows.iter().enumerate() {
            for &(j, _) in row {
                if j >= n {
                    return Err(refuse(format!(
                        "rational LP row {i} references out-of-range column {j} (ncols={n})"
                    )));
                }
            }
        }
        Ok(Self {
            c,
            rows,
            row_lo,
            row_hi,
            col_lo,
            col_hi,
        })
    }

    /// Number of constraint rows.
    #[must_use]
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    /// Number of variables.
    #[must_use]
    pub fn cols(&self) -> usize {
        self.c.len()
    }
}

/// Exact zero-rounding rational dual lower bound verified over `ℚ`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RationalDualBound {
    value: Rational,
    repaired_rows: usize,
}

impl RationalDualBound {
    /// Exact rational lower bound: `value() ≤ c·x` for every feasible `x` over `ℚ`.
    #[must_use]
    pub const fn value(&self) -> Rational {
        self.value
    }

    /// Multipliers repaired to `0` because their sign needed an infinite row bound.
    #[must_use]
    pub const fn repaired_rows(&self) -> usize {
        self.repaired_rows
    }

    /// Lifts the exact rational bound into a [`SafeDualInterval`] via outward IEEE-754 rounding.
    #[must_use]
    pub fn as_safe_interval(&self) -> SafeDualInterval {
        let (lo, hi) = self.value.outward_f64_bounds();
        SafeDualInterval {
            lo,
            hi,
            repaired_rows: self.repaired_rows,
            implied_columns: 0,
            exact_rational_verified: true,
        }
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

/// Certifies an exact `i128` rational dual bound `L(y) ≤ min c·x` with zero rounding error.
///
/// Returns `Ok(None)` when a non-zero reduced cost meets an infinite column bound.
///
/// # Errors
/// `FMINE-REF-207` when `y.len() != lp.rows()` or any checked `i128` rational operation overflows.
pub fn certify_rational_dual_bound(
    lp: &RationalLp,
    y: &[Rational],
) -> Result<Option<RationalDualBound>, Refusal> {
    if y.len() != lp.rows() {
        return Err(refuse(format!(
            "{} rational multipliers for {} rows",
            y.len(),
            lp.rows()
        )));
    }
    let mut repaired_rows = 0usize;
    let mut ys = Vec::with_capacity(y.len());
    let mut total = Rational::zero();
    for ((&yi, &lo), &hi) in y.iter().zip(&lp.row_lo).zip(&lp.row_hi) {
        let active = if yi.is_positive() {
            lo
        } else if yi.is_negative() {
            hi
        } else {
            RationalBound::Finite(Rational::zero())
        };
        match active {
            RationalBound::Finite(side) => {
                ys.push(yi);
                let term = yi.checked_mul(side)?;
                total = total.checked_add(term)?;
            }
            RationalBound::NegInf | RationalBound::PosInf => {
                repaired_rows += 1;
                ys.push(Rational::zero());
            }
        }
    }

    let mut reduced = lp.c.clone();
    for (i, row) in lp.rows.iter().enumerate() {
        let yi = ys[i];
        if yi.is_zero() {
            continue;
        }
        for &(j, aij) in row {
            let prod = aij.checked_mul(yi)?;
            reduced[j] = reduced[j].checked_sub(prod)?;
        }
    }

    for j in 0..lp.cols() {
        let rj = reduced[j];
        if rj.is_zero() {
            continue;
        }
        let end = if rj.is_positive() {
            lp.col_lo[j]
        } else {
            lp.col_hi[j]
        };
        match end {
            RationalBound::Finite(bound) => {
                let term = rj.checked_mul(bound)?;
                total = total.checked_add(term)?;
            }
            RationalBound::NegInf | RationalBound::PosInf => return Ok(None),
        }
    }

    Ok(Some(RationalDualBound {
        value: total,
        repaired_rows,
    }))
}
