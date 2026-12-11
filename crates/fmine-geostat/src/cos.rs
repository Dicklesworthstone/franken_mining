//! Exact Hermite Discrete Gaussian Model (DGM), Uniform Conditioning (UC), and Localized Uniform
//! Conditioning (LUC) with mandatory `E029` Conditional-Bias & Information-Effect diagnostic
//! certificates (`NB-21.2`, plan §1.1 `E029`, §13.1, §13.3).
//!
//! Determinism: BitwisePortable (`+ − × ÷`, `fmine_core::det::{exp, ln, sqrt, hypot, norm_cdf,
//! norm_ppf, powi}`, fixed-order sums and `total_cmp` sorts).
//!
//! Public functions and structs obey `L-6` (zero bare physical `f64` parameters or fields) and
//! `INV-002` (all four authority flags permanently `false`).

use crate::model::Model;
use crate::sim::{NormalScore, NormalScoreTransform, OriginalValue};
use crate::validate::{
    GradeCutoff, RegressionSlope, RegressionSlopeThreshold, RmaSlope, SlopeScalar, ValidationStats,
};
use crate::{
    ContainedMetal, Correlation, Dry, GeostatError, HermiteCoeff, KrigingEfficiency, Length, Mass,
    NormalScoreUnit, Probability, Qty, RelativeError, SampleValue, SupportChangeFactor, Variance,
    VarianceRatio,
};
use fmine_core::det;

/// Maximum Hermite expansion order `P` admitted (binomial coefficients `C(48, 24) < 2^53` are exact
/// in IEEE-754 `f64`).
pub const MAX_HERMITE_ORDER: usize = 48;

/// Maximum Gauss–Hermite quadrature order `n` admitted.
pub const MAX_QUADRATURE_NODES: usize = 128;

/// Maximum safeguarded Newton–bisection iterations for support-change and anamorphosis inversion.
const MAX_ROOT_ITERS: usize = 200;

/// Exact `1 / √(2π)` for the standard Gaussian density `g(y) = (1 / √(2π)) exp(-y² / 2)`.
const INV_SQRT_2PI: f64 = 0.398_942_280_401_432_7;

/// Standard Gaussian density `g(y) = (1 / √(2π)) exp(-y² / 2)` (`BitwisePortable`).
#[inline]
fn std_normal_pdf(y: f64) -> f64 {
    INV_SQRT_2PI * det::exp(-0.5 * y * y)
}

/// Evaluate orthonormal probabilists' Hermite polynomials `H_0(y) ..= H_order(y)` where
/// `H_p(y) = He_p(y) / √(p!)` satisfies `E[H_p(Y) H_q(Y)] = δ_{pq}` for `Y ~ N(0, 1)`.
fn eval_hermite_basis(y: f64, order: usize) -> Vec<f64> {
    let mut h = Vec::with_capacity(order + 1);
    h.push(1.0);
    if order == 0 {
        return h;
    }
    h.push(y);
    for p in 2..=order {
        let prev = h[p - 1];
        let prev2 = h[p - 2];
        let val = (y * prev - det::sqrt((p - 1) as f64) * prev2) / det::sqrt(p as f64);
        h.push(val);
    }
    h
}

/// Evaluate `(Φ(y), Φ'(y))` for Hermite series `Φ(y) = Σ_{p=0..=P} ψ_p H_p(y)` using
/// `d/dy H_p(y) = √p H_{p-1}(y)`.
fn eval_series_and_deriv(coeffs: &[f64], y: f64) -> (f64, f64) {
    let order = coeffs.len().saturating_sub(1);
    let h = eval_hermite_basis(y, order);
    let mut val = 0.0;
    let mut deriv = 0.0;
    for (p, &psi) in coeffs.iter().enumerate() {
        val += psi * h[p];
        if p >= 1 {
            deriv += psi * det::sqrt(p as f64) * h[p - 1];
        }
    }
    (val, deriv)
}

/// Exact Golub–Welsch Gauss–Hermite quadrature nodes `y_k` and probability weights `w_k`
/// (`Σ w_k = 1`) with respect to standard Gaussian measure `g(y) dy`, computed via deterministic
/// implicit-shift symmetric tridiagonal QL (`tql2`) on the probabilists' Jacobi matrix
/// (`d_i = 0`, `e_i = √(i + 1)`).
fn gauss_hermite_rule(n: usize) -> Result<Vec<(f64, f64)>, GeostatError> {
    if !(2..=MAX_QUADRATURE_NODES).contains(&n) {
        return Err(GeostatError::invalid(
            "cos.quadrature_nodes",
            format!("quadrature_nodes={n} must lie in 2..={MAX_QUADRATURE_NODES}"),
        ));
    }
    let mut d = vec![0.0_f64; n];
    let mut e = vec![0.0_f64; n];
    for (i, slot) in e.iter_mut().take(n - 1).enumerate() {
        *slot = det::sqrt((i + 1) as f64);
    }
    // First row of the eigenvector matrix Q; Golub–Welsch weights are w_k = Q_{0,k}^2.
    let mut z0 = vec![0.0_f64; n];
    z0[0] = 1.0;

    for l in 0..n {
        let mut iter = 0usize;
        loop {
            let mut m = l;
            while m + 1 < n {
                let scale = d[m].abs() + d[m + 1].abs();
                if e[m].abs() <= f64::EPSILON * scale.max(1.0) {
                    break;
                }
                m += 1;
            }
            if m == l {
                break;
            }
            iter += 1;
            if iter > 80 {
                return Err(GeostatError::NoConvergence {
                    detail: format!(
                        "Gauss-Hermite tridiagonal QL did not converge at eigenvalue {l} (n={n})"
                    ),
                });
            }

            let g0 = (d[l + 1] - d[l]) / (2.0 * e[l]);
            let r0 = det::hypot(g0, 1.0);
            let denom = g0 + if g0 >= 0.0 { r0 } else { -r0 };
            let mut g = d[m] - d[l] + e[l] / denom;
            let mut s = 1.0_f64;
            let mut c = 1.0_f64;
            let mut p = 0.0_f64;
            let mut broke_zero = false;

            for i in (l..m).rev() {
                let f = s * e[i];
                let b = c * e[i];
                let r = det::hypot(f, g);
                e[i + 1] = r;
                if r == 0.0 {
                    d[i + 1] -= p;
                    e[m] = 0.0;
                    broke_zero = true;
                    break;
                }
                s = f / r;
                c = g / r;
                g = d[i + 1] - p;
                let r2 = (d[i] - g) * s + 2.0 * c * b;
                p = s * r2;
                d[i + 1] = g + p;
                g = c * r2 - b;

                let fz = z0[i + 1];
                z0[i + 1] = s * z0[i] + c * fz;
                z0[i] = c * z0[i] - s * fz;
            }

            if !broke_zero {
                d[l] -= p;
                e[l] = g;
                e[m] = 0.0;
            }
        }
    }

    let mut pairs: Vec<(f64, f64)> = d
        .into_iter()
        .zip(z0)
        .map(|(node, v0)| (node, v0 * v0))
        .collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));

    let w_sum: f64 = pairs.iter().map(|&(_, w)| w).sum();
    if !(w_sum.is_finite() && w_sum > 0.0) {
        return Err(GeostatError::NoConvergence {
            detail: "Gauss-Hermite quadrature weights failed normalization".to_string(),
        });
    }
    for (_, w) in &mut pairs {
        *w /= w_sum;
    }
    Ok(pairs)
}

/// Precompute `√C(p, k)` for `0 <= k <= p <= order` using exact Pascal recurrence (`p <= 48`).
fn sqrt_binomial_table(order: usize) -> Vec<Vec<f64>> {
    let mut binom = vec![vec![0.0_f64; order + 1]; order + 1];
    for p in 0..=order {
        binom[p][0] = 1.0;
        binom[p][p] = 1.0;
        for k in 1..p {
            binom[p][k] = binom[p - 1][k - 1] + binom[p - 1][k];
        }
    }
    let mut table = vec![vec![0.0_f64; order + 1]; order + 1];
    for p in 0..=order {
        for k in 0..=p {
            table[p][k] = det::sqrt(binom[p][k]);
        }
    }
    table
}

/// Exact incomplete standard Gaussian integral `I_k(u_c) = ∫_{u_c}^{+∞} H_k(u) g(u) du` for
/// `k = 0..=order`:
/// - `I_0(u_c) = 1 - Φ(u_c)`
/// - `I_k(u_c) = H_{k-1}(u_c) g(u_c) / √k` for `k >= 1`.
fn incomplete_hermite_integrals(u_c: f64, order: usize) -> Vec<f64> {
    let mut out = vec![0.0_f64; order + 1];
    if u_c.is_infinite() {
        out[0] = if u_c.is_sign_negative() { 1.0 } else { 0.0 };
        return out;
    }
    out[0] = (1.0 - det::norm_cdf(u_c)).clamp(0.0, 1.0);
    if order == 0 {
        return out;
    }
    let g = std_normal_pdf(u_c);
    if g == 0.0 {
        return out;
    }
    let h = eval_hermite_basis(u_c, order - 1);
    for k in 1..=order {
        out[k] = h[k - 1] * g / det::sqrt(k as f64);
    }
    out
}

/// Exact Hermite polynomial Gaussian anamorphosis `Φ(y) = Σ_{p=0..=P} ψ_p H_p(y)` on a declared
/// spatial support (`NB-21.2`).
#[derive(Clone, Debug, PartialEq)]
pub struct HermiteAnamorphosis {
    coeffs: Vec<f64>,
    point_variance: f64,
    total_l2_norm_sq: f64,
    tail_l2_residual: f64,
    quadrature_nodes: usize,
    mono_lo: f64,
    mono_hi: f64,
}

impl HermiteAnamorphosis {
    /// Fit a point-support Hermite anamorphosis of order `order` (`1..=MAX_HERMITE_ORDER`) to an
    /// arbitrary deterministic physical back-transform `f(y)` via exact `quadrature_nodes`-point
    /// Gauss–Hermite quadrature (`quadrature_nodes >= max(8, order + 2)`).
    ///
    /// Computes the exact Parseval L² truncation tail residual
    /// `‖Φ − Φ_P‖_{L²} = √max(0, ‖Φ‖²_{L²} − Σ_{p=0..=P} ψ_p²)`.
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] (`FMINE-REF-109`) for invalid `order`, `quadrature_nodes`, or
    ///   non-finite evaluations.
    /// - [`GeostatError::NoConvergence`] (`FMINE-REF-207`) if quadrature fails or fitted variance is
    ///   non-positive.
    pub fn fit_quadrature<F>(
        order: usize,
        quadrature_nodes: usize,
        mut f: F,
    ) -> Result<Self, GeostatError>
    where
        F: FnMut(NormalScore) -> Result<OriginalValue, GeostatError>,
    {
        if order == 0 || order > MAX_HERMITE_ORDER {
            return Err(GeostatError::invalid(
                "cos.hermite_order",
                format!("order={order} must lie in 1..={MAX_HERMITE_ORDER}"),
            ));
        }
        let min_quad = (order + 2).max(8);
        if !(min_quad..=MAX_QUADRATURE_NODES).contains(&quadrature_nodes) {
            return Err(GeostatError::invalid(
                "cos.quadrature_nodes",
                format!(
                    "quadrature_nodes={quadrature_nodes} must lie in {min_quad}..={MAX_QUADRATURE_NODES} for order={order}"
                ),
            ));
        }

        let rule = gauss_hermite_rule(quadrature_nodes)?;
        let mut coeffs = vec![0.0_f64; order + 1];
        let mut total_l2_norm_sq = 0.0_f64;

        for (y, w) in rule {
            let z = f(NormalScore(Qty::new(y)))?.0.value();
            if !z.is_finite() {
                return Err(GeostatError::invalid(
                    "cos.anamorphosis.value",
                    format!("non-finite value {z} at Gauss-Hermite node y={y}"),
                ));
            }
            total_l2_norm_sq += w * z * z;
            let h = eval_hermite_basis(y, order);
            for p in 0..=order {
                coeffs[p] += w * z * h[p];
            }
        }

        Self::build_validated(coeffs, Some(total_l2_norm_sq), quadrature_nodes)
    }

    /// Fit a point-support Hermite anamorphosis directly from an empirical [`NormalScoreTransform`].
    ///
    /// # Errors
    /// Propagates [`Self::fit_quadrature`] errors.
    pub fn fit_from_nscore(
        nscore: &NormalScoreTransform,
        order: usize,
        quadrature_nodes: usize,
    ) -> Result<Self, GeostatError> {
        Self::fit_quadrature(order, quadrature_nodes, |y| nscore.back_transform(y))
    }

    /// Construct an anamorphosis directly from orthonormal Hermite coefficients `ψ_0 ..= ψ_P`.
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] if `coeffs.len() < 2`, `coeffs.len() - 1 > MAX_HERMITE_ORDER`,
    ///   or any value is non-finite.
    /// - [`GeostatError::NoConvergence`] (`FMINE-REF-207`) if total variance `Σ_{p>=1} ψ_p² <= 0`.
    pub fn from_coefficients(
        coeffs: &[Qty<HermiteCoeff>],
        total_l2_norm_sq: Option<Qty<Variance>>,
    ) -> Result<Self, GeostatError> {
        if coeffs.len() < 2 || coeffs.len() - 1 > MAX_HERMITE_ORDER {
            return Err(GeostatError::invalid(
                "cos.coeffs",
                format!(
                    "expected 2..={} coefficients, got {}",
                    MAX_HERMITE_ORDER + 1,
                    coeffs.len()
                ),
            ));
        }
        let raw: Vec<f64> = coeffs.iter().map(|c| c.value()).collect();
        let total = total_l2_norm_sq.map(Qty::value);
        let quad = (coeffs.len() * 2 + 8).clamp(32, MAX_QUADRATURE_NODES);
        Self::build_validated(raw, total, quad)
    }

    fn build_validated(
        coeffs: Vec<f64>,
        total_l2_norm_sq: Option<f64>,
        quadrature_nodes: usize,
    ) -> Result<Self, GeostatError> {
        for (p, &c) in coeffs.iter().enumerate() {
            if !c.is_finite() {
                return Err(GeostatError::invalid(
                    format!("cos.coeffs[{p}]"),
                    format!("coefficient {c} is not finite"),
                ));
            }
        }
        let point_variance: f64 = coeffs.iter().skip(1).map(|&c| c * c).sum();
        if !(point_variance.is_finite() && point_variance > 0.0) {
            return Err(GeostatError::NoConvergence {
                detail: format!(
                    "Hermite anamorphosis has non-positive or non-finite variance ({point_variance})"
                ),
            });
        }
        let trunc_norm_sq = coeffs[0] * coeffs[0] + point_variance;
        let total_sq = match total_l2_norm_sq {
            Some(v) if v.is_finite() && v >= 0.0 => v.max(trunc_norm_sq),
            Some(v) => {
                return Err(GeostatError::invalid(
                    "cos.total_l2_norm_sq",
                    format!("{v} must be finite and non-negative"),
                ));
            }
            None => trunc_norm_sq,
        };
        let tail_l2_residual = det::sqrt((total_sq - trunc_norm_sq).max(0.0));
        let (mono_lo, mono_hi) = compute_monotone_interval(&coeffs);

        Ok(Self {
            coeffs,
            point_variance,
            total_l2_norm_sq: total_sq,
            tail_l2_residual,
            quadrature_nodes,
            mono_lo,
            mono_hi,
        })
    }

    /// Polynomial order `P >= 1`.
    #[must_use]
    pub fn order(&self) -> usize {
        self.coeffs.len() - 1
    }

    /// Gauss–Hermite quadrature nodes used during fitting.
    #[must_use]
    pub const fn quadrature_nodes(&self) -> usize {
        self.quadrature_nodes
    }

    /// Orthonormal Hermite coefficients `ψ_0 ..= ψ_P`.
    #[must_use]
    pub fn coefficients(&self) -> Vec<Qty<HermiteCoeff>> {
        self.coeffs.iter().copied().map(Qty::new).collect()
    }

    /// Unconditional mean `E[Z] = ψ_0`.
    #[must_use]
    pub fn mean(&self) -> Qty<SampleValue> {
        Qty::new(self.coeffs[0])
    }

    /// Support variance `Var(Z) = Σ_{p=1..=P} ψ_p²`.
    #[must_use]
    pub const fn variance(&self) -> Qty<Variance> {
        Qty::new(self.point_variance)
    }

    /// Certified L² truncation tail residual `‖Φ − Φ_P‖_{L²}`.
    #[must_use]
    pub const fn tail_l2_residual(&self) -> Qty<SampleValue> {
        Qty::new(self.tail_l2_residual)
    }

    /// Practical monotone domain `[y_lo, y_hi]` on which `Φ'(y) > 0` around `y = 0`.
    #[must_use]
    pub const fn monotone_domain(&self) -> (NormalScore, NormalScore) {
        (
            NormalScore(Qty::new(self.mono_lo)),
            NormalScore(Qty::new(self.mono_hi)),
        )
    }

    /// Evaluate `Φ(y) = Σ_{p=0..=P} ψ_p H_p(y)`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `y` is non-finite.
    pub fn evaluate(&self, y: NormalScore) -> Result<OriginalValue, GeostatError> {
        let yv = y.0.value();
        if !yv.is_finite() {
            return Err(GeostatError::invalid("cos.y", "not finite"));
        }
        let (val, _) = eval_series_and_deriv(&self.coeffs, yv);
        if !val.is_finite() {
            return Err(GeostatError::NoConvergence {
                detail: format!("anamorphosis evaluation overflowed at y={yv}"),
            });
        }
        Ok(OriginalValue(Qty::new(val)))
    }

    /// Invert `Φ(y) = z` on the monotone domain `[mono_lo, mono_hi]` via safeguarded
    /// Newton–bisection.
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] if `z` is non-finite.
    /// - [`GeostatError::OutsideValidity`] (`FMINE-REF-203`) if `z` lies outside `[Φ(mono_lo), Φ(mono_hi)]`.
    /// - [`GeostatError::NoConvergence`] (`FMINE-REF-207`) if safeguarded Newton fails to converge.
    pub fn invert(&self, z: OriginalValue) -> Result<NormalScore, GeostatError> {
        let zv = z.0.value();
        if !zv.is_finite() {
            return Err(GeostatError::invalid("cos.z", "not finite"));
        }
        let (z_lo, _) = eval_series_and_deriv(&self.coeffs, self.mono_lo);
        let (z_hi, _) = eval_series_and_deriv(&self.coeffs, self.mono_hi);
        let scale = 1.0 + z_lo.abs().max(z_hi.abs()).max(zv.abs());
        if zv < z_lo - 1e-12 * scale || zv > z_hi + 1e-12 * scale {
            return Err(GeostatError::outside_validity(format!(
                "value {zv} lies outside monotone anamorphosis range [{z_lo}, {z_hi}] on [{}, {}]",
                self.mono_lo, self.mono_hi
            )));
        }
        if zv <= z_lo {
            return Ok(NormalScore(Qty::new(self.mono_lo)));
        }
        if zv >= z_hi {
            return Ok(NormalScore(Qty::new(self.mono_hi)));
        }

        let mut lo = self.mono_lo;
        let mut hi = self.mono_hi;
        let mut y = 0.5 * (lo + hi);
        let tol = 1e-13 * scale;

        for _ in 0..MAX_ROOT_ITERS {
            let (val, deriv) = eval_series_and_deriv(&self.coeffs, y);
            let diff = val - zv;
            if diff.abs() <= tol || (hi - lo) <= 1e-13 {
                return Ok(NormalScore(Qty::new(y)));
            }
            if diff < 0.0 {
                lo = y;
            } else {
                hi = y;
            }
            let cand = if deriv.is_finite() && deriv > 1e-15 {
                y - diff / deriv
            } else {
                f64::NAN
            };
            y = if cand.is_finite() && cand > lo && cand < hi {
                cand
            } else {
                0.5 * (lo + hi)
            };
        }
        Err(GeostatError::NoConvergence {
            detail: format!("anamorphosis inversion did not converge for z={zv}"),
        })
    }

    /// Apply a Discrete Gaussian Model support-change factor `r ∈ (0, 1]`, producing block
    /// anamorphosis coefficients `ψ_{v,p} = ψ_p · r^p`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `r` is outside `(0, 1]`.
    pub fn with_support_factor(&self, r: Qty<SupportChangeFactor>) -> Result<Self, GeostatError> {
        let rv = r.value();
        if !(rv.is_finite() && rv > 0.0 && rv <= 1.0) {
            return Err(GeostatError::invalid(
                "cos.r_factor",
                format!("support factor {rv} must lie in (0, 1]"),
            ));
        }
        let mut scaled = Vec::with_capacity(self.coeffs.len());
        for (p, &psi) in self.coeffs.iter().enumerate() {
            let rp = det::powi(rv, p as i32);
            scaled.push(psi * rp);
        }
        let var_v: f64 = scaled.iter().skip(1).map(|&c| c * c).sum();
        let total_v_sq = scaled[0] * scaled[0] + var_v;
        Self::build_validated(scaled, Some(total_v_sq), self.quadrature_nodes)
    }
}

/// Scan outward from `y = 0` at fine steps to find the largest practical interval `[lo, hi] ⊆ [-8, 8]`
/// on which `Φ'(y) > 0` (preserving exact inversion even for high-order empirical Hermite polynomials).
fn compute_monotone_interval(coeffs: &[f64]) -> (f64, f64) {
    let (_, d0) = eval_series_and_deriv(coeffs, 0.0);
    if !(d0.is_finite() && d0 > 0.0) {
        return (0.0, 0.0);
    }
    let step = 0.05_f64;
    let max_steps = 160usize; // 160 * 0.05 = 8.0
    let mut hi = 0.0_f64;
    for k in 1..=max_steps {
        let y = (k as f64) * step;
        let (_, d) = eval_series_and_deriv(coeffs, y);
        if d.is_finite() && d > 0.0 {
            hi = y;
        } else {
            break;
        }
    }
    let mut lo = 0.0_f64;
    for k in 1..=max_steps {
        let y = -(k as f64) * step;
        let (_, d) = eval_series_and_deriv(coeffs, y);
        if d.is_finite() && d > 0.0 {
            lo = y;
        } else {
            break;
        }
    }
    (lo, hi)
}

/// Exact Discrete Gaussian Model (DGM) change-of-support solution (`NB-21.2`).
#[derive(Clone, Debug, PartialEq)]
pub struct DgmChangeOfSupport {
    /// Point-support Hermite anamorphosis `Φ(y)`.
    pub point_anamorphosis: HermiteAnamorphosis,
    /// Block-support Hermite anamorphosis `Φ_v(y) = Σ_p ψ_p r^p H_p(y)`.
    pub block_anamorphosis: HermiteAnamorphosis,
    /// Solved support-change correlation `r ∈ (0, 1]`.
    pub r_factor: Qty<SupportChangeFactor>,
    /// Target block dispersion variance `C̄(v, v)`.
    pub target_block_variance: Qty<Variance>,
    /// Achieved Hermite variance residual `|Σ_{p>=1} ψ_p² r^{2p} − C̄(v, v)|`.
    pub variance_residual: Qty<Variance>,
    /// Iterations spent in safeguarded Newton–bisection.
    pub newton_iterations: usize,
    /// Verified Cartier's relation maximum absolute error `max_k |E[Z(x) | Y_v = y_k] − Φ_v(y_k)|`.
    pub cartier_max_abs_err: Qty<SampleValue>,
    /// Verified Cartier's relation L² error `√E[(E[Z(x) | Y_v] − Z_v)²]`.
    pub cartier_l2_err: Qty<SampleValue>,
}

impl DgmChangeOfSupport {
    /// Solve for the exact DGM support-change correlation `r ∈ (0, 1]` satisfying
    /// `Σ_{p=1..=P} ψ_p² r^{2p} = block_dispersion_var` via safeguarded Newton–bisection and verify
    /// Cartier's relation `E[Z(x) | Z_v] = Z_v` via Gauss–Hermite quadrature.
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] (`FMINE-REF-109`) if `block_dispersion_var` is non-positive or non-finite.
    /// - [`GeostatError::NoConvergence`] (`FMINE-REF-207`) if `block_dispersion_var > point.variance()`
    ///   beyond rounding slack (impossible dispersion variance) or Newton–bisection fails to converge.
    pub fn solve(
        point: &HermiteAnamorphosis,
        block_dispersion_var: Qty<Variance>,
    ) -> Result<Self, GeostatError> {
        let target_var = block_dispersion_var.value();
        if !(target_var.is_finite() && target_var > 0.0) {
            return Err(GeostatError::invalid(
                "dgm.block_dispersion_var",
                format!("{target_var} must be positive and finite"),
            ));
        }
        let point_var = point.point_variance;
        if target_var > point_var * (1.0 + 1e-12) {
            return Err(GeostatError::NoConvergence {
                detail: format!(
                    "impossible block dispersion variance {target_var} exceeds point variance {point_var}"
                ),
            });
        }

        let (r, iters) = if target_var >= point_var * (1.0 - 1e-15) {
            (1.0, 0)
        } else {
            solve_dgm_r_factor(&point.coeffs, target_var, point_var)?
        };

        let block_anamorphosis = point.with_support_factor(Qty::new(r))?;
        let variance_residual = (block_anamorphosis.point_variance - target_var).abs();

        // Numerically verify Cartier's relation E[Z(x) | Y_v = y_k] = Φ_v(y_k) using Gauss-Hermite
        // conditional integration over Y(x) = r Y_v + √(1 - r²) ε.
        let (cartier_max_abs_err, cartier_l2_err) =
            verify_cartier_relation(point, &block_anamorphosis, r)?;

        Ok(Self {
            point_anamorphosis: point.clone(),
            block_anamorphosis,
            r_factor: Qty::new(r),
            target_block_variance: Qty::new(target_var),
            variance_residual: Qty::new(variance_residual),
            newton_iterations: iters,
            cartier_max_abs_err: Qty::new(cartier_max_abs_err),
            cartier_l2_err: Qty::new(cartier_l2_err),
        })
    }

    /// Compute block dispersion variance `C̄(v, v)` from a variogram [`Model`] over a rectangular
    /// block `block_size_m` via sub-cell midpoint quadrature (nugget-free block covariance matching
    /// `OkParams::block_covariance`) and solve for `r ∈ (0, 1]`.
    ///
    /// # Errors
    /// Propagates validation and DGM solver errors.
    pub fn solve_from_model(
        point: &HermiteAnamorphosis,
        model: &Model,
        block_size_m: [Qty<Length>; 3],
        discretisation: [u32; 3],
    ) -> Result<Self, GeostatError> {
        let block_var = block_dispersion_covariance(model, block_size_m, discretisation)?;
        Self::solve(point, block_var)
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Compute nugget-free block dispersion variance `C̄(v, v)` for a rectangular block under `model`.
pub fn block_dispersion_covariance(
    model: &Model,
    block_size_m: [Qty<Length>; 3],
    discretisation: [u32; 3],
) -> Result<Qty<Variance>, GeostatError> {
    let dims = [
        block_size_m[0].value(),
        block_size_m[1].value(),
        block_size_m[2].value(),
    ];
    for (ax, &d) in dims.iter().enumerate() {
        if !(d.is_finite() && d > 0.0) {
            return Err(GeostatError::invalid(
                format!("dgm.block_size_m[{ax}]"),
                format!("{d} must be positive and finite"),
            ));
        }
    }
    let mut total_pts = 1usize;
    for (ax, &n) in discretisation.iter().enumerate() {
        if n == 0 || n > 16 {
            return Err(GeostatError::invalid(
                format!("dgm.discretisation[{ax}]"),
                format!("{n} must lie in 1..=16"),
            ));
        }
        total_pts = total_pts.saturating_mul(n as usize);
    }
    if total_pts > 1_000 {
        return Err(GeostatError::invalid(
            "dgm.discretisation",
            format!("{total_pts} points exceeds maximum 1000"),
        ));
    }

    let mut pts = Vec::with_capacity(total_pts);
    for ix in 0..discretisation[0] {
        let x = ((f64::from(ix) + 0.5) / f64::from(discretisation[0]) - 0.5) * dims[0];
        for iy in 0..discretisation[1] {
            let y = ((f64::from(iy) + 0.5) / f64::from(discretisation[1]) - 0.5) * dims[1];
            for iz in 0..discretisation[2] {
                let z = ((f64::from(iz) + 0.5) / f64::from(discretisation[2]) - 0.5) * dims[2];
                pts.push([x, y, z]);
            }
        }
    }

    let nugget = model.nugget().value();
    let total_sill = model.sill_raw();
    let struct_sill = total_sill - nugget;
    if !(struct_sill.is_finite() && struct_sill > 0.0) {
        return Err(GeostatError::NoConvergence {
            detail: "pure-nugget variogram model has zero structured block covariance".to_string(),
        });
    }

    let mut sum = 0.0_f64;
    for p_i in &pts {
        for p_j in &pts {
            let dx = Qty::new(p_i[0] - p_j[0]);
            let dy = Qty::new(p_i[1] - p_j[1]);
            let dz = Qty::new(p_i[2] - p_j[2]);
            let h_zero = dx.value() == 0.0 && dy.value() == 0.0 && dz.value() == 0.0;
            let cov = if h_zero {
                struct_sill
            } else {
                model.covariance([dx, dy, dz]).value()
            };
            sum += cov;
        }
    }
    let nf = total_pts as f64;
    Ok(Qty::new(sum / (nf * nf)))
}

fn solve_dgm_r_factor(
    coeffs: &[f64],
    target_var: f64,
    point_var: f64,
) -> Result<(f64, usize), GeostatError> {
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    let mut r = det::sqrt((target_var / point_var).clamp(1e-12, 1.0));
    let tol = 1e-14 * point_var.max(1.0);

    for iter in 1..=MAX_ROOT_ITERS {
        let mut f_val = -target_var;
        let mut f_der = 0.0_f64;
        let mut r_pow = r; // r^{2p - 1}
        for (p, &psi) in coeffs.iter().enumerate().skip(1) {
            let psi2 = psi * psi;
            let r_2p = r_pow * r;
            f_val += psi2 * r_2p;
            f_der += (2.0 * p as f64) * psi2 * r_pow;
            r_pow = r_2p * r;
        }
        if f_val.abs() <= tol || (hi - lo) <= 1e-14 {
            return Ok((r, iter));
        }
        if f_val < 0.0 {
            lo = r;
        } else {
            hi = r;
        }
        let cand = if f_der.is_finite() && f_der > 1e-30 {
            r - f_val / f_der
        } else {
            f64::NAN
        };
        r = if cand.is_finite() && cand > lo && cand < hi {
            cand
        } else {
            0.5 * (lo + hi)
        };
    }

    Err(GeostatError::NoConvergence {
        detail: format!("DGM support-change solver did not converge for target_var={target_var}"),
    })
}

fn verify_cartier_relation(
    point: &HermiteAnamorphosis,
    block: &HermiteAnamorphosis,
    r: f64,
) -> Result<(f64, f64), GeostatError> {
    let n_check = (point.order() + 4).clamp(16, 40);
    let rule = gauss_hermite_rule(n_check)?;
    let s = det::sqrt((1.0 - r * r).max(0.0));
    let mut max_abs = 0.0_f64;
    let mut l2_sq = 0.0_f64;

    for &(y_v, w_v) in &rule {
        let (phi_v, _) = eval_series_and_deriv(&block.coeffs, y_v);
        let mut cond_expect = 0.0_f64;
        for &(eps, w_e) in &rule {
            let y_x = r * y_v + s * eps;
            let (phi_x, _) = eval_series_and_deriv(&point.coeffs, y_x);
            cond_expect += w_e * phi_x;
        }
        let err = (cond_expect - phi_v).abs();
        if err > max_abs {
            max_abs = err;
        }
        l2_sq += w_v * err * err;
    }

    Ok((max_abs, det::sqrt(l2_sq)))
}

/// Recoverable SMU grade–tonnage result at one cut-off under Uniform Conditioning (`NB-21.2`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UcCutoffRow {
    /// Cut-off grade `z_c`.
    pub cutoff: GradeCutoff,
    /// Conditional SMU Gaussian threshold `u_c = (y_c − ρ y*) / √(1 − ρ²)`.
    pub u_threshold: Qty<NormalScoreUnit>,
    /// Proportion of panel mass above cut-off `p(z_c | Z_V*) ∈ [0, 1]`.
    pub proportion_above: Qty<Probability>,
    /// Recoverable dry tonnes `T(z_c | Z_V*) = T_panel · p(z_c | Z_V*)`.
    pub recoverable_tonnes: Qty<Mass, Dry>,
    /// Recoverable contained metal `Q(z_c | Z_V*) = T_panel · E[Z_v 1_{Z_v >= z_c} | Z_V*]`.
    pub recoverable_metal: Qty<ContainedMetal>,
    /// Mean grade above cut-off `Q / T`; `None` when `T == 0`.
    pub recoverable_grade: Option<Qty<SampleValue>>,
}

/// Input for Uniform Conditioning (`uniform_conditioning`) on one panel `V`.
#[derive(Clone, Debug, PartialEq)]
pub struct UcPanelInput {
    /// Variance of the panel estimator `Var(Z_V*)` (`0 < Var(Z_V*) <= Var(Z_v)`).
    pub panel_estimator_variance: Qty<Variance>,
    /// Kriged panel estimate `Z_V*`.
    pub panel_estimate: Qty<SampleValue>,
    /// Total panel dry mass `T_panel > 0`, t.
    pub panel_tonnes: Qty<Mass, Dry>,
    /// Grade cut-offs `z_c` at which to integrate recoverable SMU tonnage and metal.
    pub cutoffs: Vec<GradeCutoff>,
}

/// Output of Uniform Conditioning (`uniform_conditioning`) on one panel `V` (`NB-21.2`).
#[derive(Clone, Debug, PartialEq)]
pub struct UcPanelResult {
    /// Kriged panel estimate `Z_V*`.
    pub panel_estimate: Qty<SampleValue>,
    /// Total panel dry mass `T_panel`, t.
    pub panel_tonnes: Qty<Mass, Dry>,
    /// SMU support-change correlation `r`.
    pub smu_r: Qty<SupportChangeFactor>,
    /// Panel estimator support-change correlation `S <= r`.
    pub panel_s: Qty<SupportChangeFactor>,
    /// SMU-to-panel-estimate Gaussian correlation `ρ = S / r ∈ (0, 1]`.
    pub smu_panel_correlation: Qty<Correlation>,
    /// Gaussian image `y* = Φ_{V*}^{-1}(Z_V*)`.
    pub panel_gaussian_score: NormalScore,
    /// Analytical zero-cutoff conservation residual `|M(-∞) − Z_V*|`.
    pub unconditional_mean_residual: Qty<SampleValue>,
    /// Recoverable grade–tonnage table at each requested cut-off.
    pub rows: Vec<UcCutoffRow>,
    /// Internal SMU Hermite coefficients (`ψ_{v,p} = ψ_p r^p`) retained for LUC class integration.
    smu_coeffs: Vec<f64>,
}

impl UcPanelResult {
    /// Evaluate analytical UC partial metal expectation `E[Z_v 1_{U >= u_c} | Y_V* = y*]` at a
    /// standard-normal conditional threshold `u_c` (`u_c = -∞` yields `Z_V*`, `+∞` yields `0`).
    fn partial_metal_expectation(&self, u_c: f64, sqrt_binom: &[Vec<f64>]) -> f64 {
        let order = self.smu_coeffs.len() - 1;
        let rho = self.smu_panel_correlation.value();
        let s_y = det::sqrt((1.0 - rho * rho).max(0.0));
        let y_star = self.panel_gaussian_score.0.value();
        let h_y = eval_hermite_basis(y_star, order);
        let integ = incomplete_hermite_integrals(u_c, order);

        let mut rho_pows = vec![1.0_f64; order + 1];
        let mut sy_pows = vec![1.0_f64; order + 1];
        for p in 1..=order {
            rho_pows[p] = rho_pows[p - 1] * rho;
            sy_pows[p] = sy_pows[p - 1] * s_y;
        }

        let mut total = 0.0_f64;
        for (p, &psi_v) in self.smu_coeffs.iter().enumerate() {
            let mut inner = 0.0_f64;
            for k in 0..=p {
                inner += sqrt_binom[p][k] * rho_pows[p - k] * sy_pows[k] * h_y[p - k] * integ[k];
            }
            total += psi_v * inner;
        }
        total
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Run exact analytical Hermite Uniform Conditioning (UC) on one panel `V` (`NB-21.2`).
///
/// Computes exact SMU recoverable tonnage `T(z_c | Z_V*)` and contained metal `Q(z_c | Z_V*)` using
/// the orthonormal Hermite addition formula `H_p(ρ y* + s_y u)` and closed-form incomplete Gaussian
/// integrals `∫_{u_c}^∞ H_k(u) g(u) du`.
///
/// # Errors
/// - [`GeostatError::Invalid`] (`FMINE-REF-109`) for non-positive panel tonnage, non-finite inputs,
///   or `panel_estimator_variance <= 0`.
/// - [`GeostatError::NoConvergence`] (`FMINE-REF-207`) if `panel_estimator_variance > Var(Z_v)`.
/// - [`GeostatError::OutsideValidity`] (`FMINE-REF-203`) if `panel_estimate` lies outside the
///   monotone panel anamorphosis domain.
pub fn uniform_conditioning(
    smu_dgm: &DgmChangeOfSupport,
    input: &UcPanelInput,
) -> Result<UcPanelResult, GeostatError> {
    let panel_tonnes = input.panel_tonnes.value();
    if !(panel_tonnes.is_finite() && panel_tonnes > 0.0) {
        return Err(GeostatError::invalid(
            "uc.panel_tonnes",
            format!("{panel_tonnes} must be positive and finite"),
        ));
    }
    let panel_var = input.panel_estimator_variance.value();
    if !(panel_var.is_finite() && panel_var > 0.0) {
        return Err(GeostatError::invalid(
            "uc.panel_estimator_variance",
            format!("{panel_var} must be positive and finite"),
        ));
    }
    let smu_var = smu_dgm.block_anamorphosis.point_variance;
    if panel_var > smu_var * (1.0 + 1e-12) {
        return Err(GeostatError::NoConvergence {
            detail: format!(
                "panel estimator variance {panel_var} exceeds SMU dispersion variance {smu_var}"
            ),
        });
    }
    if !input.panel_estimate.value().is_finite() {
        return Err(GeostatError::invalid(
            "uc.panel_estimate",
            "panel estimate is not finite",
        ));
    }
    for (i, c) in input.cutoffs.iter().enumerate() {
        if !c.0.value().is_finite() {
            return Err(GeostatError::invalid(
                format!("uc.cutoffs[{i}]"),
                "cutoff is not finite",
            ));
        }
    }

    let panel_dgm = DgmChangeOfSupport::solve(&smu_dgm.point_anamorphosis, Qty::new(panel_var))?;
    let smu_r = smu_dgm.r_factor.value();
    let panel_s = panel_dgm.r_factor.value();
    let rho = (panel_s / smu_r).clamp(0.0, 1.0);
    let s_y = det::sqrt((1.0 - rho * rho).max(0.0));
    let y_star = panel_dgm
        .block_anamorphosis
        .invert(OriginalValue(input.panel_estimate))?;

    let order = smu_dgm.block_anamorphosis.order();
    let sqrt_binom = sqrt_binomial_table(order);
    let mut result = UcPanelResult {
        panel_estimate: input.panel_estimate,
        panel_tonnes: input.panel_tonnes,
        smu_r: Qty::new(smu_r),
        panel_s: Qty::new(panel_s),
        smu_panel_correlation: Qty::new(rho),
        panel_gaussian_score: y_star,
        unconditional_mean_residual: Qty::new(0.0),
        rows: Vec::with_capacity(input.cutoffs.len()),
        smu_coeffs: smu_dgm.block_anamorphosis.coeffs.clone(),
    };

    let uncond = result.partial_metal_expectation(f64::NEG_INFINITY, &sqrt_binom);
    result.unconditional_mean_residual = Qty::new((uncond - input.panel_estimate.value()).abs());

    let (smu_z_lo, _) = eval_series_and_deriv(
        &smu_dgm.block_anamorphosis.coeffs,
        smu_dgm.block_anamorphosis.mono_lo,
    );
    let (smu_z_hi, _) = eval_series_and_deriv(
        &smu_dgm.block_anamorphosis.coeffs,
        smu_dgm.block_anamorphosis.mono_hi,
    );

    for &cutoff in &input.cutoffs {
        let z_c = cutoff.0.value();
        let row = if s_y <= 1e-12 {
            // Degenerate zero within-panel SMU dispersion: all SMUs equal Z_V*.
            let above = input.panel_estimate.value() >= z_c;
            let prop = if above { 1.0 } else { 0.0 };
            let tonnes = panel_tonnes * prop;
            let metal = tonnes * input.panel_estimate.value();
            UcCutoffRow {
                cutoff,
                u_threshold: Qty::new(if above {
                    f64::NEG_INFINITY
                } else {
                    f64::INFINITY
                }),
                proportion_above: Qty::new(prop),
                recoverable_tonnes: Qty::new(tonnes),
                recoverable_metal: Qty::new(metal),
                recoverable_grade: above.then_some(input.panel_estimate),
            }
        } else if z_c <= smu_z_lo {
            let tonnes = panel_tonnes;
            let metal = panel_tonnes * uncond;
            UcCutoffRow {
                cutoff,
                u_threshold: Qty::new(f64::NEG_INFINITY),
                proportion_above: Qty::new(1.0),
                recoverable_tonnes: Qty::new(tonnes),
                recoverable_metal: Qty::new(metal),
                recoverable_grade: Some(Qty::new(uncond)),
            }
        } else if z_c >= smu_z_hi {
            UcCutoffRow {
                cutoff,
                u_threshold: Qty::new(f64::INFINITY),
                proportion_above: Qty::new(0.0),
                recoverable_tonnes: Qty::new(0.0),
                recoverable_metal: Qty::new(0.0),
                recoverable_grade: None,
            }
        } else {
            let y_c = smu_dgm
                .block_anamorphosis
                .invert(OriginalValue(cutoff.0))?
                .0
                .value();
            let u_c = (y_c - rho * y_star.0.value()) / s_y;
            let prop = (1.0 - det::norm_cdf(u_c)).clamp(0.0, 1.0);
            let m_exp = result.partial_metal_expectation(u_c, &sqrt_binom);
            let tonnes = panel_tonnes * prop;
            let metal = panel_tonnes * m_exp;
            let grade = if tonnes > 0.0 {
                Some(Qty::new(metal / tonnes))
            } else {
                None
            };
            UcCutoffRow {
                cutoff,
                u_threshold: Qty::new(u_c),
                proportion_above: Qty::new(prop),
                recoverable_tonnes: Qty::new(tonnes),
                recoverable_metal: Qty::new(metal),
                recoverable_grade: grade,
            }
        };
        result.rows.push(row);
    }

    Ok(result)
}

/// Ranking input for one SMU inside a panel localized by [`localize_uc`] (`NB-21.2`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LucSmuRankInput {
    /// Stable SMU identifier (used for canonical tie-breaking).
    pub smu_id: u32,
    /// SMU dry mass `m_i > 0`, t (sum over SMUs in panel must match `panel_tonnes`).
    pub mass_t: Qty<Mass, Dry>,
    /// Auxiliary ranking grade/score (e.g., SMU ordinary kriging estimate) ordering SMUs inside the panel.
    pub rank_score: Qty<SampleValue>,
}

/// Kriging and dispersion inputs required to compute the mandatory `E029`
/// [`ConditionalBiasCertificate`] alongside every LUC output (`NB-21.2`, plan §1.1 `E029`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LucDiagnosticInput {
    /// SMU kriging error variance `σ²_K(v) >= 0`.
    pub smu_kriging_variance: Qty<Variance>,
    /// True panel dispersion variance `Var(Z_V) >= Var(Z_V*)` (used for information-effect factor).
    pub panel_true_variance: Qty<Variance>,
    /// Optional direct empirical/simulated local correlation `ρ(Z_v, Z_LUC) ∈ [-1, 1]`.
    /// When `None`, estimated conservatively from Kriging Efficiency `√max(0, KE)`.
    pub local_correlation_override: Option<Qty<Correlation>>,
    /// Minimum acceptable true-on-estimate regression slope threshold (default `GB-11` `0.95`).
    pub min_regression_slope: RegressionSlopeThreshold,
    /// Minimum acceptable Kriging Efficiency before emitting an `E029` warning (e.g. `0.50`).
    pub min_kriging_efficiency: Qty<KrigingEfficiency>,
}

/// Mandatory `E029` Conditional-Bias & Information-Effect diagnostic certificate attached to every
/// Localized Uniform Conditioning (LUC) output (`NB-21.2`, plan §1.1 `E029`, `E354`, `E355`).
#[derive(Clone, Debug, PartialEq)]
pub struct ConditionalBiasCertificate {
    /// SMU Kriging Efficiency `KE = 1 − σ²_K(v) / Var(Z_v)`.
    pub kriging_efficiency: Qty<KrigingEfficiency>,
    /// Predicted true-on-LUC regression slope `b = ρ_local · (σ_v / σ_LUC)`.
    pub slope_of_regression: RegressionSlope,
    /// Reduced Major Axis slope `σ_v / σ_LUC` (typically `≈ 1.0` for LUC even when `b ≪ 1`, exposing
    /// the `E354`/`E355`/`E029` conditional-bias illusion).
    pub rma_slope: RmaSlope,
    /// Local SMU correlation `ρ(Z_v, Z_LUC)`.
    pub local_correlation: Qty<Correlation>,
    /// Panel information-effect smoothing factor `σ(Z_V*) / σ(Z_V) ∈ (0, 1]`.
    pub information_effect_factor: Qty<VarianceRatio>,
    /// Declared regression-slope threshold checked against [`Self::slope_of_regression`].
    pub regression_slope_threshold: RegressionSlopeThreshold,
    /// Declared minimum Kriging Efficiency threshold.
    pub min_kriging_efficiency: Qty<KrigingEfficiency>,
    /// `true` whenever predicted SMU regression slope falls below threshold OR `KE` falls below
    /// `min_kriging_efficiency` (Plan §1.1 `E029` warning).
    pub e029_conditional_bias_warning: bool,
    /// Human-readable audit note explaining the conditional-bias & information-effect verdict.
    pub e029_diagnostic: String,
}

impl ConditionalBiasCertificate {
    /// Build a [`ConditionalBiasCertificate`] directly from paired truth-vs-LUC [`ValidationStats`].
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `information_effect_factor` or `min_kriging_efficiency` is
    /// outside its valid domain.
    pub fn from_validation_stats(
        stats: &ValidationStats,
        information_effect_factor: Qty<VarianceRatio>,
        min_regression_slope: RegressionSlopeThreshold,
        min_kriging_efficiency: Qty<KrigingEfficiency>,
    ) -> Result<Self, GeostatError> {
        let ief = information_effect_factor.value();
        if !(ief.is_finite() && ief > 0.0 && ief <= 1.0 + 1e-12) {
            return Err(GeostatError::invalid(
                "luc.information_effect_factor",
                format!("{ief} must lie in (0, 1]"),
            ));
        }
        let min_ke = min_kriging_efficiency.value();
        if !min_ke.is_finite() {
            return Err(GeostatError::invalid(
                "luc.min_kriging_efficiency",
                "not finite",
            ));
        }
        let slope_ok = min_regression_slope.is_met_by(stats.slope_regression);
        let ke_ok = stats.kriging_efficiency.value() >= min_ke;
        let warning = !(slope_ok && ke_ok);
        let diagnostic = format_e029_diagnostic(
            warning,
            stats.slope_regression.value().value(),
            stats.slope_rma.value().value(),
            stats.kriging_efficiency.value(),
            min_regression_slope.min_value().value(),
            min_ke,
        );
        Ok(Self {
            kriging_efficiency: stats.kriging_efficiency,
            slope_of_regression: stats.slope_regression,
            rma_slope: stats.slope_rma,
            local_correlation: stats.rho,
            information_effect_factor: Qty::new(ief.min(1.0)),
            regression_slope_threshold: min_regression_slope,
            min_kriging_efficiency,
            e029_conditional_bias_warning: warning,
            e029_diagnostic: diagnostic,
        })
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

fn format_e029_diagnostic(
    warning: bool,
    b: f64,
    rma: f64,
    ke: f64,
    min_b: f64,
    min_ke: f64,
) -> String {
    if warning {
        format!(
            "E029 conditional-bias alert: predicted SMU regression slope b={b:.4} (threshold {min_b:.4}) and KE={ke:.4} (threshold {min_ke:.4}) indicate severe local conditional bias despite RMA slope={rma:.4}; do not treat localized SMU grades as unbiased dig-line truth"
        )
    } else {
        format!(
            "LUC conditional-bias check within declared thresholds: regression slope b={b:.4} >= {min_b:.4}, KE={ke:.4} >= {min_ke:.4}, RMA={rma:.4}"
        )
    }
}

/// One localized SMU produced by [`localize_uc`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LucSmuEstimate {
    /// Original SMU identifier.
    pub smu_id: u32,
    /// Ascending rank position `0..M` inside the panel.
    pub rank: usize,
    /// SMU dry mass `m_i`, t.
    pub mass_t: Qty<Mass, Dry>,
    /// Cumulative lower probability quantile `p_{k-1} ∈ [0, 1)`.
    pub quantile_lo: Qty<Probability>,
    /// Cumulative upper probability quantile `p_k ∈ (0, 1]`.
    pub quantile_hi: Qty<Probability>,
    /// Localized SMU grade equal to the exact UC class mean over `[p_{k-1}, p_k]`.
    pub localized_grade: Qty<SampleValue>,
    /// Localized SMU contained metal `m_i · z_i`.
    pub localized_metal: Qty<ContainedMetal>,
}

/// Output of Localized Uniform Conditioning ([`localize_uc`]) on one panel `V` (`NB-21.2`).
#[derive(Clone, Debug, PartialEq)]
pub struct LucPanelResult {
    /// Localized SMU estimates sorted by ascending `smu_id`.
    pub smus: Vec<LucSmuEstimate>,
    /// Total localized dry mass `Σ m_i`, t (matches `uc.panel_tonnes`).
    pub total_mass_t: Qty<Mass, Dry>,
    /// Total localized contained metal `Σ m_i z_i` (matches `uc.panel_tonnes * uc.panel_estimate`).
    pub total_metal: Qty<ContainedMetal>,
    /// Relative tonnage balance error `|Σ m_i − T_panel| / T_panel`.
    pub mass_conservation_rel_err: Qty<RelativeError>,
    /// Relative metal balance error `|Σ m_i z_i − T_panel · Z_V*| / max(1, |T_panel · Z_V*|)`.
    pub metal_conservation_rel_err: Qty<RelativeError>,
    /// Mandatory `E029` conditional-bias & information-effect diagnostic certificate.
    pub conditional_bias: ConditionalBiasCertificate,
}

impl LucPanelResult {
    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// `INV-002`: always `false`.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Localize a Uniform Conditioning panel distribution ([`UcPanelResult`]) onto ranked SMUs with
/// exact panel mass/metal conservation (`INV-005`) and mandatory `E029` [`ConditionalBiasCertificate`]
/// (`NB-21.2`).
///
/// # Errors
/// - [`GeostatError::Invalid`] (`FMINE-REF-109`) for empty SMUs, duplicate `smu_id`, non-positive
///   mass, non-finite rank/variance inputs, or `panel_true_variance < panel_est_var`.
/// - [`GeostatError::ConservationFailure`] (`FMINE-REF-101`) if `Σ smu.mass_t` differs from
///   `uc.panel_tonnes` beyond `1e-9` relative or metal balance fails beyond `1e-7` relative.
pub fn localize_uc(
    smu_dgm: &DgmChangeOfSupport,
    uc: &UcPanelResult,
    smu_ranks: &[LucSmuRankInput],
    diag: &LucDiagnosticInput,
) -> Result<LucPanelResult, GeostatError> {
    if smu_ranks.is_empty() {
        return Err(GeostatError::invalid(
            "luc.smu_ranks",
            "at least one SMU is required",
        ));
    }
    let smu_kv = diag.smu_kriging_variance.value();
    if !(smu_kv.is_finite() && smu_kv >= 0.0) {
        return Err(GeostatError::invalid(
            "luc.diag.smu_kriging_variance",
            format!("{smu_kv} must be finite and non-negative"),
        ));
    }
    let panel_true_var = diag.panel_true_variance.value();
    if !(panel_true_var.is_finite() && panel_true_var > 0.0) {
        return Err(GeostatError::invalid(
            "luc.diag.panel_true_variance",
            format!("{panel_true_var} must be positive and finite"),
        ));
    }
    if !diag.min_kriging_efficiency.value().is_finite() {
        return Err(GeostatError::invalid(
            "luc.diag.min_kriging_efficiency",
            "not finite",
        ));
    }
    if let Some(rho_ov) = diag.local_correlation_override {
        let rv = rho_ov.value();
        if !(rv.is_finite() && (-1.0..=1.0).contains(&rv)) {
            return Err(GeostatError::invalid(
                "luc.diag.local_correlation_override",
                format!("{rv} must lie in [-1, 1]"),
            ));
        }
    }

    let mut total_mass = 0.0_f64;
    let mut seen_ids = std::collections::BTreeSet::new();
    for (i, s) in smu_ranks.iter().enumerate() {
        let m = s.mass_t.value();
        let rk = s.rank_score.value();
        if !(m.is_finite() && m > 0.0) {
            return Err(GeostatError::invalid(
                format!("luc.smu_ranks[{i}].mass_t"),
                format!("{m} must be positive and finite"),
            ));
        }
        if !rk.is_finite() {
            return Err(GeostatError::invalid(
                format!("luc.smu_ranks[{i}].rank_score"),
                "not finite",
            ));
        }
        if !seen_ids.insert(s.smu_id) {
            return Err(GeostatError::invalid(
                format!("luc.smu_ranks[{i}].smu_id"),
                format!("duplicate smu_id {}", s.smu_id),
            ));
        }
        total_mass += m;
    }

    let panel_tonnes = uc.panel_tonnes.value();
    let mass_rel_err = (total_mass - panel_tonnes).abs() / panel_tonnes.max(1e-30);
    if mass_rel_err > 1e-9 {
        return Err(GeostatError::conservation_failure(format!(
            "LUC SMU mass sum {total_mass} does not equal panel tonnage {panel_tonnes} (rel_err={mass_rel_err:.3e})"
        )));
    }

    // Canonical rank ordering: ascending rank_score, breaking ties by ascending smu_id.
    let mut ranked: Vec<LucSmuRankInput> = smu_ranks.to_vec();
    ranked.sort_by(|a, b| {
        a.rank_score
            .value()
            .total_cmp(&b.rank_score.value())
            .then_with(|| a.smu_id.cmp(&b.smu_id))
    });

    let order = uc.smu_coeffs.len() - 1;
    let sqrt_binom = sqrt_binomial_table(order);
    let mut smus = Vec::with_capacity(ranked.len());
    let mut cum_mass = 0.0_f64;
    let mut total_metal = 0.0_f64;
    let mut prev_m_expect = uc.partial_metal_expectation(f64::NEG_INFINITY, &sqrt_binom);

    for (rank, smu) in ranked.iter().enumerate() {
        let p_lo = (cum_mass / total_mass).clamp(0.0, 1.0);
        cum_mass += smu.mass_t.value();
        let is_last = rank + 1 == ranked.len();
        let p_hi = if is_last {
            1.0
        } else {
            (cum_mass / total_mass).clamp(p_lo, 1.0)
        };
        let dp = p_hi - p_lo;

        let next_m_expect = if is_last || p_hi >= 1.0 - 1e-15 {
            0.0
        } else {
            let u_hi = det::norm_ppf(p_hi);
            uc.partial_metal_expectation(u_hi, &sqrt_binom)
        };

        let class_grade = if dp > 0.0 {
            (prev_m_expect - next_m_expect) / dp
        } else {
            uc.panel_estimate.value()
        };
        prev_m_expect = next_m_expect;

        let metal = smu.mass_t.value() * class_grade;
        total_metal += metal;
        smus.push(LucSmuEstimate {
            smu_id: smu.smu_id,
            rank,
            mass_t: smu.mass_t,
            quantile_lo: Qty::new(p_lo),
            quantile_hi: Qty::new(p_hi),
            localized_grade: Qty::new(class_grade),
            localized_metal: Qty::new(metal),
        });
    }

    let expected_panel_metal = panel_tonnes * uc.panel_estimate.value();
    let metal_rel_err = (total_metal - expected_panel_metal).abs()
        / expected_panel_metal.abs().max(panel_tonnes).max(1.0);
    if metal_rel_err > 1e-7 {
        return Err(GeostatError::conservation_failure(format!(
            "LUC metal balance {total_metal} drifted from panel metal {expected_panel_metal} (rel_err={metal_rel_err:.3e})"
        )));
    }

    // Compute mass-weighted LUC SMU dispersion and mandatory E029 conditional-bias diagnostics.
    let mean_luc = total_metal / total_mass;
    let var_luc = smus
        .iter()
        .map(|s| {
            let d = s.localized_grade.value() - mean_luc;
            s.mass_t.value() * d * d
        })
        .sum::<f64>()
        / total_mass;
    let smu_var = smu_dgm.block_anamorphosis.point_variance;
    let ke = 1.0 - smu_kv / smu_var;
    let local_corr = diag
        .local_correlation_override
        .map_or_else(|| det::sqrt(ke.clamp(0.0, 1.0)), Qty::value);

    // Panel estimator variance implied by `uc.panel_s`.
    let panel_s = uc.panel_s.value();
    let panel_est_var: f64 = smu_dgm
        .point_anamorphosis
        .coeffs
        .iter()
        .enumerate()
        .skip(1)
        .map(|(p, &psi)| {
            let sp = det::powi(panel_s, p as i32);
            (psi * sp) * (psi * sp)
        })
        .sum();
    if panel_est_var > panel_true_var * (1.0 + 1e-9) {
        return Err(GeostatError::invalid(
            "luc.diag.panel_true_variance",
            format!(
                "panel_true_variance {panel_true_var} is below panel estimator variance {panel_est_var}"
            ),
        ));
    }
    let info_effect = det::sqrt((panel_est_var / panel_true_var).clamp(0.0, 1.0));

    // Compute exact conditional within-panel variance Var(Z_v | Y_V* = y*) via Gauss-Hermite so
    // proportional-effect heteroscedasticity in skewed/lognormal panels cancels cleanly when
    // computing the finite-M discretization ratio. By the law of total variance across panels,
    // Var_domain(Z_LUC) = Var(Z_V*) + (Var(Z_v) - Var(Z_V*)) * (var_luc / var_cond_exact) ≈ Var(Z_v),
    // so RMA = σ_v / σ_LUC ≈ 1.0 while true regression slope collapses to b = ρ_local · RMA
    // whenever local SMU correlation ρ_local degrades (Plan §1.1 E029, E354, E355).
    let sigma_v = det::sqrt(smu_var);
    let rho = uc.smu_panel_correlation.value();
    let s_y = det::sqrt((1.0 - rho * rho).max(0.0));
    let y_star = uc.panel_gaussian_score.0.value();
    let cond_rule = gauss_hermite_rule((order + 4).clamp(16, 40))?;
    let mut e_z2 = 0.0_f64;
    let mut e_z = 0.0_f64;
    for &(eps, w_e) in &cond_rule {
        let (zv, _) = eval_series_and_deriv(&uc.smu_coeffs, rho * y_star + s_y * eps);
        e_z += w_e * zv;
        e_z2 += w_e * zv * zv;
    }
    let var_cond_exact = (e_z2 - e_z * e_z).max(0.0);
    let disc_ratio = if var_cond_exact > 1e-24 {
        (var_luc / var_cond_exact).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let var_luc_domain = panel_est_var + (smu_var - panel_est_var).max(0.0) * disc_ratio;
    let sigma_luc = if var_luc_domain > 1e-24 {
        det::sqrt(var_luc_domain)
    } else {
        sigma_v
    };
    let rma_raw = sigma_v / sigma_luc;
    let b_raw = local_corr * rma_raw;
    let slope_of_regression = RegressionSlope::new(SlopeScalar(Qty::new(b_raw)))?;
    let rma_slope = RmaSlope::new(SlopeScalar(Qty::new(rma_raw)))?;

    let slope_ok = diag.min_regression_slope.is_met_by(slope_of_regression);
    let ke_ok = ke >= diag.min_kriging_efficiency.value();
    let warning = !(slope_ok && ke_ok);
    let e029_diagnostic = format_e029_diagnostic(
        warning,
        b_raw,
        rma_raw,
        ke,
        diag.min_regression_slope.min_value().value(),
        diag.min_kriging_efficiency.value(),
    );

    smus.sort_by_key(|s| s.smu_id);

    Ok(LucPanelResult {
        smus,
        total_mass_t: Qty::new(total_mass),
        total_metal: Qty::new(total_metal),
        mass_conservation_rel_err: Qty::new(mass_rel_err),
        metal_conservation_rel_err: Qty::new(metal_rel_err),
        conditional_bias: ConditionalBiasCertificate {
            kriging_efficiency: Qty::new(ke),
            slope_of_regression,
            rma_slope,
            local_correlation: Qty::new(local_corr),
            information_effect_factor: Qty::new(info_effect),
            regression_slope_threshold: diag.min_regression_slope,
            min_kriging_efficiency: diag.min_kriging_efficiency,
            e029_conditional_bias_warning: warning,
            e029_diagnostic,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gauss_hermite_orthonormality_and_moments() {
        let rule = gauss_hermite_rule(32).expect("32-node Gauss-Hermite");
        assert_eq!(rule.len(), 32);
        let w_sum: f64 = rule.iter().map(|&(_, w)| w).sum();
        assert!((w_sum - 1.0).abs() < 1e-14);
        let m2: f64 = rule.iter().map(|&(y, w)| w * y * y).sum();
        let m4: f64 = rule.iter().map(|&(y, w)| w * y * y * y * y).sum();
        assert!((m2 - 1.0).abs() < 1e-13, "m2={m2}");
        assert!((m4 - 3.0).abs() < 1e-12, "m4={m4}");

        // Check exact orthonormality E[H_p(Y) H_q(Y)] = δ_{pq} up to order 12.
        for p in 0..=12 {
            for q in 0..=12 {
                let mut ip = 0.0;
                for &(y, w) in &rule {
                    let h = eval_hermite_basis(y, 12);
                    ip += w * h[p] * h[q];
                }
                let expected = if p == q { 1.0 } else { 0.0 };
                assert!(
                    (ip - expected).abs() < 1e-12,
                    "p={p}, q={q}: ip={ip} vs {expected}"
                );
            }
        }
    }

    #[test]
    fn test_incomplete_hermite_integrals_match_numerical_quadrature() {
        // Cross-check exact closed-form I_k(u_c) against direct midpoint integration on [u_c, 10].
        for &u_c in &[-1.5_f64, 0.0, 0.75, 2.0] {
            let exact = incomplete_hermite_integrals(u_c, 6);
            let n = 8_000usize;
            let hi = 10.0_f64;
            let h_step = (hi - u_c) / n as f64;
            let mut num = [0.0_f64; 7];
            for i in 0..n {
                let u = u_c + (i as f64 + 0.5) * h_step;
                let g = std_normal_pdf(u) * h_step;
                let basis = eval_hermite_basis(u, 6);
                for k in 0..=6 {
                    num[k] += basis[k] * g;
                }
            }
            for k in 0..=6 {
                assert!(
                    (exact[k] - num[k]).abs() < 1e-6,
                    "u_c={u_c}, k={k}: exact={} vs num={}",
                    exact[k],
                    num[k]
                );
            }
        }
    }
}
