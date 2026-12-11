//! Compositional Aitchison Isometric Log-Ratio (ILR), Switzer–Green Minimum/Maximum Autocorrelation
//! Factors (MAF), Barnett–Deutsch Projection Pursuit Multivariate Transform (PPMT), and mandatory
//! `G-STRATA-11` multi-element physical-space regularization (`NB-21.2`, plan §13.4, `INV-005`,
//! `INV-010`, `INV-014`).
//!
//! Determinism: BitwisePortable (`+ − × ÷`, `fmine_core::det::{exp, ln, sqrt, sin_cos, norm_cdf}`,
//! keyed `PhiloxStream`, canonical `total_cmp` row sorting for bit-identical permutation invariance,
//! deterministic cyclic Jacobi eigensolver with canonical eigenvector signs).
//!
//! Public functions and structs obey `L-6` (zero bare physical `f64` parameters or fields) and
//! `INV-002` (all four authority flags permanently `false`).

use fmine_core::det;
use fmine_core::rand::{PhiloxStream, RngKey};

use crate::multisupport::QuadratureOrder;
use crate::sim::ValueSpace;
use crate::{
    Autocorrelation, ContainedMetal, Dry, DryBulkDensity, GeostatError, IlrCoordinate, Length,
    MafFactor, Mass, MatrixEntry, NormalScoreUnit, PpmtIndex, Qty, RelativeError, SampleValue,
    Variance, VarianceRatio, Volume,
};

/// Maximum multivariate dimension `D` admitted by dense Jacobi / Cholesky decompositions.
pub const MAX_MULTIVAR_DIM: usize = 64;

/// Maximum PPMT projection pursuit iterations admitted.
pub const MAX_PPMT_ITERATIONS: usize = 256;

/// One lagged multi-element sample pair `(x_head, x_tail)` at lag `h₀` for [`MafTransform::fit_from_pairs`].
pub type LaggedSamplePair = (Vec<Qty<SampleValue>>, Vec<Qty<SampleValue>>);

/// One 3D Gauss–Legendre sub-cell offset relative to block centre and its volume weight (`m³`).
pub type SubCellQuadraturePoint = ([Qty<Length>; 3], Qty<Volume>);

/// Maximum candidate directions scanned per PPMT iteration.
pub const MAX_PPMT_DIRECTIONS: usize = 2_048;

// ---------------------------------------------------------------------------
// Deterministic dense symmetric linear algebra (`BitwisePortable`)
// ---------------------------------------------------------------------------

/// Validate symmetry and compute lower-triangular Cholesky `A = L Lᵀ`.
/// Refuses non-SPD matrices with [`GeostatError::NoConvergence`] (`FMINE-REF-207`).
fn cholesky_lower(a: &[f64], p: usize, label: &str) -> Result<Vec<f64>, GeostatError> {
    if p == 0 || p > MAX_MULTIVAR_DIM || a.len() != p * p {
        return Err(GeostatError::invalid(
            label,
            format!("invalid matrix shape p={p}, len={}", a.len()),
        ));
    }
    let mut max_abs = 0.0_f64;
    for &v in a {
        if !v.is_finite() {
            return Err(GeostatError::invalid(label, "non-finite matrix entry"));
        }
        max_abs = max_abs.max(v.abs());
    }
    let sym_tol = 1e-9 * max_abs.max(1.0);
    for i in 0..p {
        for j in (i + 1)..p {
            let diff = (a[i * p + j] - a[j * p + i]).abs();
            if diff > sym_tol {
                return Err(GeostatError::invalid(
                    label,
                    format!(
                        "matrix is not symmetric at ({i},{j}): {} vs {}",
                        a[i * p + j],
                        a[j * p + i]
                    ),
                ));
            }
        }
    }
    let mut l = vec![0.0_f64; p * p];
    let diag_tol = 1e-13 * max_abs.max(1.0);
    for i in 0..p {
        for j in 0..=i {
            let mut sum = 0.5 * (a[i * p + j] + a[j * p + i]);
            for k in 0..j {
                sum -= l[i * p + k] * l[j * p + k];
            }
            if i == j {
                if !sum.is_finite() || sum <= diag_tol {
                    return Err(GeostatError::NoConvergence {
                        detail: format!(
                            "{label}: covariance matrix is not symmetric positive-definite at pivot {i} (diag={sum:.3e})"
                        ),
                    });
                }
                l[i * p + j] = det::sqrt(sum);
            } else {
                l[i * p + j] = sum / l[j * p + j];
            }
        }
    }
    Ok(l)
}

/// Invert a nonsingular lower-triangular matrix `L` by forward substitution (`L · L⁻¹ = I`).
fn invert_lower_triangular(l: &[f64], p: usize) -> Vec<f64> {
    let mut inv = vec![0.0_f64; p * p];
    for col in 0..p {
        for row in col..p {
            let mut sum = if row == col { 1.0 } else { 0.0 };
            for k in col..row {
                sum -= l[row * p + k] * inv[k * p + col];
            }
            inv[row * p + col] = sum / l[row * p + row];
        }
    }
    inv
}

/// Deterministic cyclic symmetric Jacobi eigendecomposition `A = Q Λ Qᵀ` (`p × p`).
///
/// Returns `(eigenvalues_ascending, Q_row_major)` where columns `k` of `Q` are orthonormal
/// eigenvectors with canonical positive sign on their largest-magnitude component.
fn jacobi_symmetric_eigen(
    a_in: &[f64],
    p: usize,
    label: &str,
) -> Result<(Vec<f64>, Vec<f64>), GeostatError> {
    if p == 0 || p > MAX_MULTIVAR_DIM || a_in.len() != p * p {
        return Err(GeostatError::invalid(
            label,
            format!("invalid matrix shape p={p}, len={}", a_in.len()),
        ));
    }
    let mut a = vec![0.0_f64; p * p];
    let mut scale = 0.0_f64;
    for i in 0..p {
        for j in 0..p {
            let v = 0.5 * (a_in[i * p + j] + a_in[j * p + i]);
            if !v.is_finite() {
                return Err(GeostatError::invalid(label, "non-finite matrix entry"));
            }
            a[i * p + j] = v;
            scale = scale.max(v.abs());
        }
    }

    let mut q = vec![0.0_f64; p * p];
    for i in 0..p {
        q[i * p + i] = 1.0;
    }

    let off_tol = 1e-14 * scale.max(1.0);
    let max_sweeps = 200usize;
    let mut converged = false;

    for _ in 0..max_sweeps {
        let mut max_off = 0.0_f64;
        for i in 0..p {
            for j in (i + 1)..p {
                max_off = max_off.max(a[i * p + j].abs());
            }
        }
        if max_off <= off_tol {
            converged = true;
            break;
        }
        for i in 0..p {
            for j in (i + 1)..p {
                let aij = a[i * p + j];
                if aij.abs() <= off_tol * 0.1 {
                    continue;
                }
                let aii = a[i * p + i];
                let ajj = a[j * p + j];
                let tau = (ajj - aii) / (2.0 * aij);
                let t = if tau >= 0.0 {
                    1.0 / (tau + det::sqrt(1.0 + tau * tau))
                } else {
                    -1.0 / (-tau + det::sqrt(1.0 + tau * tau))
                };
                let c = 1.0 / det::sqrt(1.0 + t * t);
                let s = t * c;

                a[i * p + i] = aii - t * aij;
                a[j * p + j] = ajj + t * aij;
                a[i * p + j] = 0.0;
                a[j * p + i] = 0.0;

                for k in 0..p {
                    if k != i && k != j {
                        let aki = a[k * p + i];
                        let akj = a[k * p + j];
                        let nki = c * aki - s * akj;
                        let nkj = s * aki + c * akj;
                        a[k * p + i] = nki;
                        a[i * p + k] = nki;
                        a[k * p + j] = nkj;
                        a[j * p + k] = nkj;
                    }
                }
                for k in 0..p {
                    let qki = q[k * p + i];
                    let qkj = q[k * p + j];
                    q[k * p + i] = c * qki - s * qkj;
                    q[k * p + j] = s * qki + c * qkj;
                }
            }
        }
    }

    if !converged {
        return Err(GeostatError::NoConvergence {
            detail: format!("{label}: symmetric Jacobi eigensolver did not converge"),
        });
    }

    // Sort eigenpairs ascending by eigenvalue and canonicalize eigenvector signs.
    let mut order: Vec<usize> = (0..p).collect();
    order.sort_by(|&i, &j| {
        a[i * p + i]
            .total_cmp(&a[j * p + j])
            .then_with(|| i.cmp(&j))
    });

    let mut evals = Vec::with_capacity(p);
    let mut q_sorted = vec![0.0_f64; p * p];
    for (new_col, &old_col) in order.iter().enumerate() {
        evals.push(a[old_col * p + old_col]);
        // Find largest-magnitude component (tie-break by smallest row index) for canonical sign.
        let mut best_row = 0usize;
        let mut best_abs = -1.0_f64;
        for row in 0..p {
            let v = q[row * p + old_col].abs();
            if v > best_abs {
                best_abs = v;
                best_row = row;
            }
        }
        let sign = if q[best_row * p + old_col] < 0.0 {
            -1.0
        } else {
            1.0
        };
        for row in 0..p {
            q_sorted[row * p + new_col] = sign * q[row * p + old_col];
        }
    }

    // Verify eigen-residual ‖A_sym Q − Q Λ‖_∞.
    let mut max_res = 0.0_f64;
    for i in 0..p {
        for k in 0..p {
            let mut aq = 0.0_f64;
            for j in 0..p {
                let sym = 0.5 * (a_in[i * p + j] + a_in[j * p + i]);
                aq += sym * q_sorted[j * p + k];
            }
            let ql = q_sorted[i * p + k] * evals[k];
            max_res = max_res.max((aq - ql).abs());
        }
    }
    if max_res > 1e-8 * scale.max(1.0) {
        return Err(GeostatError::NoConvergence {
            detail: format!(
                "{label}: eigendecomposition residual {max_res:.3e} exceeded tolerance"
            ),
        });
    }

    Ok((evals, q_sorted))
}

/// Canonical lexicographic comparator for multivariate sample rows (`INV-010` permutation invariance).
fn cmp_row(a: &[f64], b: &[f64]) -> std::cmp::Ordering {
    for (&x, &y) in a.iter().zip(b.iter()) {
        let o = x.total_cmp(&y);
        if o != std::cmp::Ordering::Equal {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

// ---------------------------------------------------------------------------
// 1. Aitchison Isometric Log-Ratio (ILR) Compositional Transform
// ---------------------------------------------------------------------------

/// Component membership sign in a Sequential Binary Partition (SBP) balance row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SbpSign {
    /// Component in the numerator group (`+1`).
    Plus,
    /// Component in the denominator group (`-1`).
    Minus,
    /// Component excluded from this balance (`0`).
    Zero,
}

/// Explicit policy for zero / below-detection compositional components in [`IlrTransform`].
#[derive(Clone, Debug, PartialEq)]
pub enum CensoredDetectionPolicy {
    /// Refuse any component `<= 0` with [`GeostatError::Invalid`] (`FMINE-REF-109`).
    Refuse,
    /// Martín-Fernández (2003) multiplicative zero/censored replacement: non-negative components
    /// `<= detection_limits[j]` are replaced by `replacement_fraction * detection_limits[j]` and
    /// detected components are rescaled to preserve closure and detected subcompositional ratios.
    /// Strictly negative values (`< 0`) remain refused (`FMINE-REF-109`).
    MultiplicativeReplacement {
        /// Strictly positive detection limit per component `j = 0..D` (same units as closure constant).
        detection_limits: Vec<Qty<SampleValue>>,
        /// Multiplier `δ ∈ (0, 1)` applied to each detection limit (typically `0.5` or `0.65`).
        replacement_fraction: Qty<VarianceRatio>,
    },
}

/// Aitchison Isometric Log-Ratio (ILR) transform mapping the open simplex `Δ^D` to `ℝ^{D−1}`
/// (`NB-21.2`, plan §13.4).
#[derive(Clone, Debug, PartialEq)]
pub struct IlrTransform {
    dim: usize,
    closure_constant: f64,
    /// Orthonormal `(D-1) × D` contrast matrix `Ψ` (`Ψ Ψᵀ = I_{D-1}`, `Ψ 1_D = 0`).
    basis: Vec<Vec<f64>>,
    censored: CensoredDetectionPolicy,
}

impl IlrTransform {
    /// Construct an ILR transform using the canonical orthonormal Helmert contrast matrix for `dim >= 2`
    /// components summing to `closure_constant > 0` (e.g. `1.0` for fractions, `100.0` for `%`).
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] (`FMINE-REF-109`) for `dim < 2`, `dim > MAX_MULTIVAR_DIM`,
    /// non-positive `closure_constant`, or invalid [`CensoredDetectionPolicy`].
    pub fn helmert(
        dim: usize,
        closure_constant: Qty<SampleValue>,
        censored: CensoredDetectionPolicy,
    ) -> Result<Self, GeostatError> {
        if !(2..=MAX_MULTIVAR_DIM).contains(&dim) {
            return Err(GeostatError::invalid(
                "ilr.dim",
                format!("dim={dim} must lie in 2..={MAX_MULTIVAR_DIM}"),
            ));
        }
        let mut basis = Vec::with_capacity(dim - 1);
        for i in 0..(dim - 1) {
            let k = (i + 1) as f64;
            let denom = det::sqrt(k * (k + 1.0));
            let mut row = vec![0.0_f64; dim];
            for slot in row.iter_mut().take(i + 1) {
                *slot = 1.0 / denom;
            }
            row[i + 1] = -k / denom;
            basis.push(row);
        }
        Self::from_validated_basis(dim, closure_constant, basis, censored)
    }

    /// Construct an ILR transform from a user-declared Sequential Binary Partition (SBP) sign table
    /// (`(D − 1)` rows of length `D`), verifying exact orthonormality (`Ψ Ψᵀ = I_{D−1}`, `Ψ 1_D = 0`).
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] (`FMINE-REF-109`) if rows are malformed, empty, or non-orthonormal.
    pub fn from_sbp(
        sbp: &[Vec<SbpSign>],
        closure_constant: Qty<SampleValue>,
        censored: CensoredDetectionPolicy,
    ) -> Result<Self, GeostatError> {
        if sbp.is_empty() {
            return Err(GeostatError::invalid(
                "ilr.sbp",
                "SBP requires at least 1 balance row (D >= 2)",
            ));
        }
        let dim = sbp.len() + 1;
        if dim > MAX_MULTIVAR_DIM {
            return Err(GeostatError::invalid(
                "ilr.sbp",
                format!("dim={dim} exceeds MAX_MULTIVAR_DIM={MAX_MULTIVAR_DIM}"),
            ));
        }
        let mut basis = Vec::with_capacity(sbp.len());
        for (row_idx, signs) in sbp.iter().enumerate() {
            if signs.len() != dim {
                return Err(GeostatError::invalid(
                    format!("ilr.sbp[{row_idx}]"),
                    format!("expected {dim} columns, got {}", signs.len()),
                ));
            }
            let r = signs.iter().filter(|&&s| s == SbpSign::Plus).count();
            let s = signs.iter().filter(|&&s| s == SbpSign::Minus).count();
            if r == 0 || s == 0 {
                return Err(GeostatError::invalid(
                    format!("ilr.sbp[{row_idx}]"),
                    "every SBP balance row requires at least one Plus and one Minus component",
                ));
            }
            let rf = r as f64;
            let sf = s as f64;
            let pos_w = det::sqrt(sf / (rf * (rf + sf)));
            let neg_w = -det::sqrt(rf / (sf * (rf + sf)));
            let row: Vec<f64> = signs
                .iter()
                .map(|&sgn| match sgn {
                    SbpSign::Plus => pos_w,
                    SbpSign::Minus => neg_w,
                    SbpSign::Zero => 0.0,
                })
                .collect();
            basis.push(row);
        }
        Self::from_validated_basis(dim, closure_constant, basis, censored)
    }

    fn from_validated_basis(
        dim: usize,
        closure_constant: Qty<SampleValue>,
        basis: Vec<Vec<f64>>,
        censored: CensoredDetectionPolicy,
    ) -> Result<Self, GeostatError> {
        let kappa = closure_constant.value();
        if !(kappa.is_finite() && kappa > 0.0) {
            return Err(GeostatError::invalid(
                "ilr.closure_constant",
                format!("{kappa} must be positive and finite"),
            ));
        }
        if let CensoredDetectionPolicy::MultiplicativeReplacement {
            detection_limits,
            replacement_fraction,
        } = &censored
        {
            if detection_limits.len() != dim {
                return Err(GeostatError::invalid(
                    "ilr.censored.detection_limits",
                    format!(
                        "expected {dim} detection limits, got {}",
                        detection_limits.len()
                    ),
                ));
            }
            let frac = replacement_fraction.value();
            if !(frac.is_finite() && frac > 0.0 && frac < 1.0) {
                return Err(GeostatError::invalid(
                    "ilr.censored.replacement_fraction",
                    format!("{frac} must lie strictly in (0, 1)"),
                ));
            }
            for (j, dl) in detection_limits.iter().enumerate() {
                let v = dl.value();
                if !(v.is_finite() && v > 0.0 && v < kappa) {
                    return Err(GeostatError::invalid(
                        format!("ilr.censored.detection_limits[{j}]"),
                        format!("{v} must lie strictly in (0, {kappa})"),
                    ));
                }
            }
        }
        // Verify exact orthonormality Ψ Ψᵀ = I_{D-1} and Ψ 1_D = 0.
        for (i, ri) in basis.iter().enumerate() {
            let sum: f64 = ri.iter().sum();
            if sum.abs() > 1e-10 {
                return Err(GeostatError::invalid(
                    format!("ilr.basis[{i}]"),
                    format!("contrast row sum {sum:.3e} != 0"),
                ));
            }
            for (j, rj) in basis.iter().enumerate() {
                let dot: f64 = ri.iter().zip(rj.iter()).map(|(a, b)| a * b).sum();
                let target = if i == j { 1.0 } else { 0.0 };
                if (dot - target).abs() > 1e-10 {
                    return Err(GeostatError::invalid(
                        format!("ilr.basis[{i},{j}]"),
                        format!("basis is not orthonormal: dot={dot:.6e} vs {target}"),
                    ));
                }
            }
        }
        Ok(Self {
            dim,
            closure_constant: kappa,
            basis,
            censored,
        })
    }

    /// Number of simplex components `D >= 2`.
    #[must_use]
    pub const fn dimension(&self) -> usize {
        self.dim
    }

    /// Closure sum constant `κ > 0`.
    #[must_use]
    pub const fn closure_constant(&self) -> Qty<SampleValue> {
        Qty::new(self.closure_constant)
    }

    /// Orthonormal `(D − 1) × D` basis matrix `Ψ`.
    #[must_use]
    pub fn basis_matrix(&self) -> Vec<Vec<Qty<MatrixEntry>>> {
        self.basis
            .iter()
            .map(|r| r.iter().copied().map(Qty::new).collect())
            .collect()
    }

    /// Close a positive composition to `self.closure_constant` (`x_j ← κ · x_j / Σ x_k`), applying
    /// [`CensoredDetectionPolicy`] if zero/censored entries are present.
    fn prepare_closed(&self, composition: &[Qty<SampleValue>]) -> Result<Vec<f64>, GeostatError> {
        if composition.len() != self.dim {
            return Err(GeostatError::invalid(
                "ilr.composition",
                format!(
                    "expected {} components, got {}",
                    self.dim,
                    composition.len()
                ),
            ));
        }
        let mut raw = Vec::with_capacity(self.dim);
        for (j, c) in composition.iter().enumerate() {
            let v = c.value();
            if !v.is_finite() {
                return Err(GeostatError::invalid(
                    format!("ilr.composition[{j}]"),
                    "not finite",
                ));
            }
            if v < 0.0 {
                return Err(GeostatError::invalid(
                    format!("ilr.composition[{j}]"),
                    format!("negative compositional component {v} is outside physical simplex"),
                ));
            }
            raw.push(v);
        }

        match &self.censored {
            CensoredDetectionPolicy::Refuse => {
                let mut sum = 0.0_f64;
                for (j, &v) in raw.iter().enumerate() {
                    if v <= 0.0 {
                        return Err(GeostatError::invalid(
                            format!("ilr.composition[{j}]"),
                            format!(
                                "zero/non-positive component {v} refused under CensoredDetectionPolicy::Refuse"
                            ),
                        ));
                    }
                    sum += v;
                }
                if !(sum.is_finite() && sum > 0.0) {
                    return Err(GeostatError::invalid(
                        "ilr.composition",
                        "composition sum must be positive and finite",
                    ));
                }
                Ok(raw
                    .into_iter()
                    .map(|v| self.closure_constant * v / sum)
                    .collect())
            }
            CensoredDetectionPolicy::MultiplicativeReplacement {
                detection_limits,
                replacement_fraction,
            } => {
                let frac = replacement_fraction.value();
                let mut closed = vec![0.0_f64; self.dim];
                let mut is_cens = vec![false; self.dim];
                let mut cens_sum = 0.0_f64;
                let mut pos_sum = 0.0_f64;
                for j in 0..self.dim {
                    let dl = detection_limits[j].value();
                    if raw[j] <= dl {
                        let repl = frac * dl;
                        is_cens[j] = true;
                        closed[j] = repl;
                        cens_sum += repl;
                    } else {
                        pos_sum += raw[j];
                    }
                }
                if pos_sum <= 0.0 || cens_sum >= self.closure_constant {
                    return Err(GeostatError::invalid(
                        "ilr.composition",
                        "all components censored or replacement sum >= closure constant",
                    ));
                }
                let rem = self.closure_constant - cens_sum;
                for j in 0..self.dim {
                    if !is_cens[j] {
                        closed[j] = rem * raw[j] / pos_sum;
                    }
                }
                Ok(closed)
            }
        }
    }

    /// Forward ILR transform `z = Ψ · ln(clo(x)) ∈ ℝ^{D−1}`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] (`FMINE-REF-109`) on dimension mismatch, non-finite inputs, or
    /// negative/zero components violating `CensoredDetectionPolicy`.
    pub fn forward(
        &self,
        composition: &[Qty<SampleValue>],
    ) -> Result<Vec<Qty<IlrCoordinate>>, GeostatError> {
        let closed = self.prepare_closed(composition)?;
        let logs: Vec<f64> = closed.iter().map(|&v| det::ln(v)).collect();
        let mean_log = logs.iter().sum::<f64>() / (self.dim as f64);
        let clr: Vec<f64> = logs.into_iter().map(|lv| lv - mean_log).collect();

        let mut coords = Vec::with_capacity(self.dim - 1);
        for row in &self.basis {
            let dot: f64 = row.iter().zip(clr.iter()).map(|(a, b)| a * b).sum();
            coords.push(Qty::new(dot));
        }
        Ok(coords)
    }

    /// Inverse ILR transform `x = clo_κ(exp(Ψᵀ z)) ∈ Δ^D` via overflow-safe shifted softmax.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] (`FMINE-REF-109`) on dimension mismatch or non-finite coordinates.
    pub fn inverse(
        &self,
        coords: &[Qty<IlrCoordinate>],
    ) -> Result<Vec<Qty<SampleValue>>, GeostatError> {
        if coords.len() != self.dim - 1 {
            return Err(GeostatError::invalid(
                "ilr.coords",
                format!(
                    "expected {} ILR coordinates, got {}",
                    self.dim - 1,
                    coords.len()
                ),
            ));
        }
        let mut clr = vec![0.0_f64; self.dim];
        for (i, c) in coords.iter().enumerate() {
            let v = c.value();
            if !v.is_finite() {
                return Err(GeostatError::invalid(
                    format!("ilr.coords[{i}]"),
                    "not finite",
                ));
            }
            for (j, slot) in clr.iter_mut().enumerate() {
                *slot += self.basis[i][j] * v;
            }
        }
        let max_clr = clr.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let mut exp_vals = Vec::with_capacity(self.dim);
        let mut sum_exp = 0.0_f64;
        for u in clr {
            let e = det::exp(u - max_clr);
            sum_exp += e;
            exp_vals.push(e);
        }
        if !(sum_exp.is_finite() && sum_exp > 0.0) {
            return Err(GeostatError::NoConvergence {
                detail: "ILR inverse softmax normalization failed".to_string(),
            });
        }
        Ok(exp_vals
            .into_iter()
            .map(|e| Qty::new(self.closure_constant * e / sum_exp))
            .collect())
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

// ---------------------------------------------------------------------------
// 2. Switzer–Green Minimum/Maximum Autocorrelation Factors (MAF)
// ---------------------------------------------------------------------------

/// Switzer–Green (1984) Minimum/Maximum Autocorrelation Factors simultaneously diagonalizing
/// lag-0 covariance `C(0)` (`Wᵀ C(0) W = I`) and lag-`h₀` cross-covariance `C(h₀)`
/// (`Wᵀ C(h₀) W = diag(1 − λ_k)`) (`NB-21.2`).
#[derive(Clone, Debug, PartialEq)]
pub struct MafTransform {
    dim: usize,
    mean: Vec<f64>,
    /// Loading matrix `W = L⁻ᵀ Q` (`p × p` row-major); forward is `f = Wᵀ (x − μ)`.
    w: Vec<f64>,
    /// Reconstruction matrix `A = L Q` (`p × p` row-major); inverse is `x = μ + A f`.
    inv_map: Vec<f64>,
    /// Lag-`h₀` factor autocorrelations `1 − λ_k` (descending: factor 0 is most spatially continuous).
    autocorrelations: Vec<f64>,
    /// Certified lag-0 diagonalization error `‖Wᵀ C(0) W − I‖_∞`.
    lag0_diag_err: f64,
    /// Certified lag-`h₀` off-diagonal residual `max_{i != j} |(Wᵀ C(h₀) W)_{ij}|`.
    lagh_offdiag_err: f64,
}

impl MafTransform {
    /// Fit Switzer–Green MAF from explicit mean vector `μ`, symmetric SPD lag-0 covariance `C(0)`,
    /// and symmetric lag-`h₀` cross-covariance `C(h₀)` (both `p × p` row-major).
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] (`FMINE-REF-109`) on shape mismatch, `p < 2`, or non-finite entries.
    /// - [`GeostatError::NoConvergence`] (`FMINE-REF-207`) if `C(0)` is not SPD or simultaneous
    ///   diagonalization fails certification.
    pub fn fit_from_covariances(
        mean: &[Qty<SampleValue>],
        lag0_cov: &[Qty<Variance>],
        lagh_cov: &[Qty<Variance>],
    ) -> Result<Self, GeostatError> {
        let p = mean.len();
        if !(2..=MAX_MULTIVAR_DIM).contains(&p) {
            return Err(GeostatError::invalid(
                "maf.mean",
                format!("dimension p={p} must lie in 2..={MAX_MULTIVAR_DIM}"),
            ));
        }
        if lag0_cov.len() != p * p || lagh_cov.len() != p * p {
            return Err(GeostatError::invalid(
                "maf.covariance",
                format!(
                    "expected {} entries for {p}x{p} matrices, got lag0={}, lagh={}",
                    p * p,
                    lag0_cov.len(),
                    lagh_cov.len()
                ),
            ));
        }
        let mut mu = Vec::with_capacity(p);
        for (i, m) in mean.iter().enumerate() {
            let v = m.value();
            if !v.is_finite() {
                return Err(GeostatError::invalid(
                    format!("maf.mean[{i}]"),
                    "not finite",
                ));
            }
            mu.push(v);
        }
        let c0: Vec<f64> = lag0_cov.iter().map(|v| v.value()).collect();
        let ch_raw: Vec<f64> = lagh_cov.iter().map(|v| v.value()).collect();
        for &v in &ch_raw {
            if !v.is_finite() {
                return Err(GeostatError::invalid("maf.lagh_cov", "non-finite entry"));
            }
        }
        let mut ch = vec![0.0_f64; p * p];
        for i in 0..p {
            for j in 0..p {
                ch[i * p + j] = 0.5 * (ch_raw[i * p + j] + ch_raw[j * p + i]);
            }
        }

        // Step 1: Cholesky whitening C(0) = L Lᵀ.
        let l = cholesky_lower(&c0, p, "maf.lag0_cov")?;
        let l_inv = invert_lower_triangular(&l, p);

        // Step 2: Form whitened increment B = I − L⁻¹ C(h₀) L⁻ᵀ = L⁻¹ (C(0) − C(h₀)) L⁻ᵀ.
        let mut tmp = vec![0.0_f64; p * p];
        for i in 0..p {
            for j in 0..p {
                let mut sum = 0.0_f64;
                for k in 0..p {
                    sum += l_inv[i * p + k] * ch[k * p + j];
                }
                tmp[i * p + j] = sum;
            }
        }
        let mut b = vec![0.0_f64; p * p];
        for i in 0..p {
            for j in 0..p {
                let mut sum = 0.0_f64;
                for k in 0..p {
                    sum += tmp[i * p + k] * l_inv[j * p + k];
                }
                b[i * p + j] = (if i == j { 1.0 } else { 0.0 }) - sum;
            }
        }

        // Step 3: Deterministic symmetric Jacobi eigendecomposition B = Q Λ Qᵀ.
        let (evals, q) = jacobi_symmetric_eigen(&b, p, "maf.whitened_increment")?;

        // Step 4: Loading matrix W = L⁻ᵀ Q and inverse map A = L Q.
        let mut w = vec![0.0_f64; p * p];
        let mut inv_map = vec![0.0_f64; p * p];
        for i in 0..p {
            for j in 0..p {
                let mut sw = 0.0_f64;
                let mut sa = 0.0_f64;
                for k in 0..p {
                    sw += l_inv[k * p + i] * q[k * p + j];
                    sa += l[i * p + k] * q[k * p + j];
                }
                w[i * p + j] = sw;
                inv_map[i * p + j] = sa;
            }
        }

        // Step 5: Certify BOTH simultaneous diagonalizations Wᵀ C(0) W = I and Wᵀ C(h₀) W = diag.
        let mut lag0_diag_err = 0.0_f64;
        let mut lagh_offdiag_err = 0.0_f64;
        let mut c0_scale = 1.0_f64;
        for &v in &c0 {
            c0_scale = c0_scale.max(v.abs());
        }
        for i in 0..p {
            for j in 0..p {
                let mut g0 = 0.0_f64;
                let mut gh = 0.0_f64;
                for r in 0..p {
                    let wir = w[r * p + i];
                    for c in 0..p {
                        let wjc = w[c * p + j];
                        g0 += wir * c0[r * p + c] * wjc;
                        gh += wir * ch[r * p + c] * wjc;
                    }
                }
                let target0 = if i == j { 1.0 } else { 0.0 };
                lag0_diag_err = lag0_diag_err.max((g0 - target0).abs());
                if i != j {
                    lagh_offdiag_err = lagh_offdiag_err.max(gh.abs());
                }
            }
        }
        let cert_tol = 1e-8 * c0_scale;
        if lag0_diag_err > cert_tol || lagh_offdiag_err > cert_tol {
            return Err(GeostatError::NoConvergence {
                detail: format!(
                    "MAF simultaneous diagonalization failed certification: lag0_err={lag0_diag_err:.3e}, lagh_offdiag={lagh_offdiag_err:.3e}"
                ),
            });
        }

        let autocorrelations = evals.into_iter().map(|lam| 1.0 - lam).collect();
        Ok(Self {
            dim: p,
            mean: mu,
            w,
            inv_map,
            autocorrelations,
            lag0_diag_err,
            lagh_offdiag_err,
        })
    }

    /// Fit Switzer–Green MAF directly from lagged sample pairs `(x_head, x_tail)` at lag `h₀`.
    ///
    /// Canonically sorts pairs before moment accumulation, guaranteeing **100% bit-identical**
    /// permutation invariance (`INV-010`).
    ///
    /// # Errors
    /// Propagates validation and [`Self::fit_from_covariances`] errors.
    pub fn fit_from_pairs(pairs: &[LaggedSamplePair]) -> Result<Self, GeostatError> {
        if pairs.len() < 4 {
            return Err(GeostatError::invalid(
                "maf.pairs",
                format!("{} pairs; at least 4 required", pairs.len()),
            ));
        }
        let p = pairs[0].0.len();
        if !(2..=MAX_MULTIVAR_DIM).contains(&p) {
            return Err(GeostatError::invalid(
                "maf.pairs",
                format!("dimension p={p} must lie in 2..={MAX_MULTIVAR_DIM}"),
            ));
        }
        let mut raw_pairs: Vec<(Vec<f64>, Vec<f64>)> = Vec::with_capacity(pairs.len());
        for (idx, (h, t)) in pairs.iter().enumerate() {
            if h.len() != p || t.len() != p {
                return Err(GeostatError::invalid(
                    format!("maf.pairs[{idx}]"),
                    format!("expected length {p}, got ({}, {})", h.len(), t.len()),
                ));
            }
            let hv: Vec<f64> = h.iter().map(|v| v.value()).collect();
            let tv: Vec<f64> = t.iter().map(|v| v.value()).collect();
            if hv.iter().any(|v| !v.is_finite()) || tv.iter().any(|v| !v.is_finite()) {
                return Err(GeostatError::invalid(
                    format!("maf.pairs[{idx}]"),
                    "non-finite pair entry",
                ));
            }
            raw_pairs.push((hv, tv));
        }

        // Canonical sort for bit-identical permutation invariance (INV-010).
        raw_pairs.sort_by(|a, b| cmp_row(&a.0, &b.0).then_with(|| cmp_row(&a.1, &b.1)));

        let n = raw_pairs.len() as f64;
        let mut mean = vec![0.0_f64; p];
        for (h, t) in &raw_pairs {
            for j in 0..p {
                mean[j] += 0.5 * (h[j] + t[j]);
            }
        }
        for slot in &mut mean {
            *slot /= n;
        }

        let mut c0 = vec![0.0_f64; p * p];
        let mut ch = vec![0.0_f64; p * p];
        for (h, t) in &raw_pairs {
            for i in 0..p {
                let dhi = h[i] - mean[i];
                let dti = t[i] - mean[i];
                for j in 0..p {
                    let dhj = h[j] - mean[j];
                    let dtj = t[j] - mean[j];
                    c0[i * p + j] += 0.5 * (dhi * dhj + dti * dtj);
                    ch[i * p + j] += 0.5 * (dhi * dtj + dti * dhj);
                }
            }
        }
        for slot in &mut c0 {
            *slot /= n;
        }
        for slot in &mut ch {
            *slot /= n;
        }

        let mean_q: Vec<Qty<SampleValue>> = mean.into_iter().map(Qty::new).collect();
        let c0_q: Vec<Qty<Variance>> = c0.into_iter().map(Qty::new).collect();
        let ch_q: Vec<Qty<Variance>> = ch.into_iter().map(Qty::new).collect();
        Self::fit_from_covariances(&mean_q, &c0_q, &ch_q)
    }

    /// Number of multivariate dimensions `p >= 2`.
    #[must_use]
    pub const fn dimension(&self) -> usize {
        self.dim
    }

    /// Lag-`h₀` autocorrelation eigenvalues `1 − λ_k` (descending order).
    #[must_use]
    pub fn autocorrelations(&self) -> Vec<Qty<Autocorrelation>> {
        self.autocorrelations
            .iter()
            .copied()
            .map(Qty::new)
            .collect()
    }

    /// Certified lag-0 diagonalization error `‖Wᵀ C(0) W − I‖_∞`.
    #[must_use]
    pub const fn lag0_diag_err(&self) -> Qty<Variance> {
        Qty::new(self.lag0_diag_err)
    }

    /// Certified lag-`h₀` off-diagonal residual `max_{i != j} |(Wᵀ C(h₀) W)_{ij}|`.
    #[must_use]
    pub const fn lagh_offdiag_err(&self) -> Qty<Variance> {
        Qty::new(self.lagh_offdiag_err)
    }

    /// MAF loading matrix `W` (`p × p`, row-major rows).
    #[must_use]
    pub fn loadings(&self) -> Vec<Vec<Qty<MatrixEntry>>> {
        (0..self.dim)
            .map(|r| {
                (0..self.dim)
                    .map(|c| Qty::new(self.w[r * self.dim + c]))
                    .collect()
            })
            .collect()
    }

    /// Forward MAF projection `f = Wᵀ (x − μ)`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] on dimension mismatch or non-finite entry.
    pub fn forward(&self, x: &[Qty<SampleValue>]) -> Result<Vec<Qty<MafFactor>>, GeostatError> {
        if x.len() != self.dim {
            return Err(GeostatError::invalid(
                "maf.x",
                format!("expected {} values, got {}", self.dim, x.len()),
            ));
        }
        let mut centered = Vec::with_capacity(self.dim);
        for (i, v) in x.iter().enumerate() {
            let xv = v.value();
            if !xv.is_finite() {
                return Err(GeostatError::invalid(format!("maf.x[{i}]"), "not finite"));
            }
            centered.push(xv - self.mean[i]);
        }
        let mut factors = Vec::with_capacity(self.dim);
        for k in 0..self.dim {
            let mut sum = 0.0_f64;
            for (r, &cr) in centered.iter().enumerate() {
                sum += self.w[r * self.dim + k] * cr;
            }
            factors.push(Qty::new(sum));
        }
        Ok(factors)
    }

    /// Exact inverse MAF reconstruction `x = μ + L Q f`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] on dimension mismatch or non-finite factor.
    pub fn inverse(
        &self,
        factors: &[Qty<MafFactor>],
    ) -> Result<Vec<Qty<SampleValue>>, GeostatError> {
        if factors.len() != self.dim {
            return Err(GeostatError::invalid(
                "maf.factors",
                format!("expected {} factors, got {}", self.dim, factors.len()),
            ));
        }
        let mut fv = Vec::with_capacity(self.dim);
        for (i, f) in factors.iter().enumerate() {
            let val = f.value();
            if !val.is_finite() {
                return Err(GeostatError::invalid(
                    format!("maf.factors[{i}]"),
                    "not finite",
                ));
            }
            fv.push(val);
        }
        let mut out = Vec::with_capacity(self.dim);
        for i in 0..self.dim {
            let mut sum = self.mean[i];
            for (k, &fk) in fv.iter().enumerate() {
                sum += self.inv_map[i * self.dim + k] * fk;
            }
            out.push(Qty::new(sum));
        }
        Ok(out)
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

// ---------------------------------------------------------------------------
// 3. Barnett–Deutsch Projection Pursuit Multivariate Transform (PPMT)
// ---------------------------------------------------------------------------

/// Configuration for Barnett–Deutsch Projection Pursuit Multivariate Transform ([`PpmtTransform::fit`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PpmtConfig {
    /// Maximum projection-pursuit iterations (`1..=MAX_PPMT_ITERATIONS`).
    pub max_iterations: usize,
    /// Stopping threshold on directional Friedman–Tukey non-Gaussianity index `I_FT(θ*) > 0`.
    pub target_index_tol: Qty<PpmtIndex>,
    /// Number of seeded Philox random directions scanned per iteration (`8..=MAX_PPMT_DIRECTIONS`).
    pub candidate_directions: usize,
    /// Keyed `PhiloxStream` root for `BitwisePortable` projection search.
    pub rng_key: RngKey,
}

impl PpmtConfig {
    /// Standard deterministic PPMT configuration with a caller-supplied [`RngKey`].
    #[must_use]
    pub const fn standard(rng_key: RngKey) -> Self {
        Self {
            max_iterations: 32,
            target_index_tol: Qty::new(1e-3),
            candidate_directions: 96,
            rng_key,
        }
    }
}

/// Exact continuous piecewise-linear 1D Hazen normal-score bijection on `ℝ` used inside each
/// [`PpmtStepRecord`], with exact 0-ULP boundary continuity at the extreme training scores and
/// well-conditioned unit-scaled linear tail extension so repeated PPMT inversions are exact to
/// machine precision across all of `ℝ^p`.
#[derive(Clone, Debug, PartialEq)]
struct PpmtMarginalMap {
    /// Strictly ascending unique or piecewise sorted empirical values `z_0 <= ... <= z_{n-1}`.
    sorted_values: Vec<f64>,
    /// Strictly ascending Hazen normal scores `y_k = Φ^{-1}((k + 0.5) / n)`.
    scores: Vec<f64>,
    /// Positive tail scale `dz / dy` used outside `[z_0, z_{n-1}]`.
    tail_scale: f64,
}

impl PpmtMarginalMap {
    fn fit(values: &[f64]) -> Result<Self, GeostatError> {
        if values.len() < 2 {
            return Err(GeostatError::invalid(
                "ppmt.marginal",
                "at least 2 values required",
            ));
        }
        let mut sorted = values.to_vec();
        sorted.sort_by(f64::total_cmp);
        let n = sorted.len();
        let nf = n as f64;
        let scores: Vec<f64> = (0..n)
            .map(|k| det::norm_ppf((k as f64 + 0.5) / nf))
            .collect();
        let mean = sorted.iter().sum::<f64>() / nf;
        let var = sorted.iter().map(|&v| (v - mean) * (v - mean)).sum::<f64>() / nf;
        let tail_scale = det::sqrt(var).max(1e-6);
        Ok(Self {
            sorted_values: sorted,
            scores,
            tail_scale,
        })
    }

    fn forward(&self, z: f64) -> f64 {
        let n = self.sorted_values.len();
        let z0 = self.sorted_values[0];
        let zn = self.sorted_values[n - 1];
        if z < z0 {
            return self.scores[0] + (z - z0) / self.tail_scale;
        }
        if z > zn {
            return self.scores[n - 1] + (z - zn) / self.tail_scale;
        }
        let lo = self.sorted_values.partition_point(|&v| v < z);
        if lo < n && self.sorted_values[lo] == z {
            let hi = self.sorted_values.partition_point(|&v| v <= z) - 1;
            return 0.5 * (self.scores[lo] + self.scores[hi]);
        }
        let i0 = lo - 1;
        let i1 = lo;
        let frac = (z - self.sorted_values[i0]) / (self.sorted_values[i1] - self.sorted_values[i0]);
        self.scores[i0] + frac * (self.scores[i1] - self.scores[i0])
    }

    fn inverse(&self, y: f64) -> f64 {
        let n = self.scores.len();
        let y0 = self.scores[0];
        let yn = self.scores[n - 1];
        if y <= y0 {
            return self.sorted_values[0] + (y - y0) * self.tail_scale;
        }
        if y >= yn {
            return self.sorted_values[n - 1] + (y - yn) * self.tail_scale;
        }
        let hi = self.scores.partition_point(|&s| s < y);
        if self.scores[hi] == y {
            return self.sorted_values[hi];
        }
        let lo = hi - 1;
        let frac = (y - self.scores[lo]) / (self.scores[hi] - self.scores[lo]);
        self.sorted_values[lo] + frac * (self.sorted_values[hi] - self.sorted_values[lo])
    }
}

/// One invertible step recorded in the [`PpmtTransform`] ledger.
#[derive(Clone, Debug, PartialEq)]
pub struct PpmtStepRecord {
    /// 1-based iteration index.
    pub iteration: usize,
    /// Unit projection vector `θ_m ∈ S^{p-1}`.
    pub direction: Vec<Qty<MatrixEntry>>,
    /// Friedman–Tukey non-Gaussianity index along `θ_m` before 1D normal-score update.
    pub index_before: Qty<PpmtIndex>,
    /// Friedman–Tukey non-Gaussianity index along `θ_m` after 1D normal-score update.
    pub index_after: Qty<PpmtIndex>,
    /// Invertible 1D Hazen normal-score bijection along `θ_m`.
    marginal: PpmtMarginalMap,
}

/// Barnett–Deutsch (2014) Projection Pursuit Multivariate Transform with exact whitening,
/// deterministic seeded Philox projection search, Friedman–Tukey Legendre Gaussianity index, and
/// invertible transform ledger (`NB-21.2`).
#[derive(Clone, Debug, PartialEq)]
pub struct PpmtTransform {
    dim: usize,
    mean: Vec<f64>,
    /// Symmetric whitening matrix `S = V D^{-1/2} Vᵀ` (`p × p`).
    whiten: Vec<f64>,
    /// Symmetric unwhitening matrix `S⁻¹ = V D^{1/2} Vᵀ` (`p × p`).
    unwhiten: Vec<f64>,
    /// Initial maximum Friedman–Tukey index after data sphereing.
    initial_max_index: f64,
    /// Final maximum Friedman–Tukey index after projection pursuit.
    final_max_index: f64,
    /// Whether `final_max_index <= target_index_tol` was reached within `max_iterations`.
    converged: bool,
    /// Invertible transform ledger replayed forward / reversed on inverse.
    steps: Vec<PpmtStepRecord>,
}

/// Friedman–Tukey Legendre-polynomial non-Gaussianity index `I_FT(θ)` along unit direction `theta`:
/// `I_FT(θ) = Σ_{k=1..=6} ((2k + 1) / 2) · (mean_i P_k(2 Φ(θ · u_i) − 1))² >= 0`.
fn friedman_tukey_index(points: &[Vec<f64>], theta: &[f64]) -> f64 {
    let n = points.len() as f64;
    let mut s = [0.0_f64; 6];
    for u in points {
        let mut proj = 0.0_f64;
        for (uj, tj) in u.iter().zip(theta.iter()) {
            proj += uj * tj;
        }
        let r = (2.0 * det::norm_cdf(proj) - 1.0).clamp(-1.0, 1.0);
        let p1 = r;
        let p2 = 0.5 * (3.0 * r * r - 1.0);
        let p3 = 0.5 * (5.0 * r * r * r - 3.0 * r);
        let r2 = r * r;
        let r4 = r2 * r2;
        let p4 = 0.125 * (35.0 * r4 - 30.0 * r2 + 3.0);
        let p5 = 0.125 * (63.0 * r4 * r - 70.0 * r2 * r + 15.0 * r);
        let p6 = 0.0625 * (231.0 * r4 * r2 - 315.0 * r4 + 105.0 * r2 - 5.0);
        s[0] += p1;
        s[1] += p2;
        s[2] += p3;
        s[3] += p4;
        s[4] += p5;
        s[5] += p6;
    }
    let mut idx = 0.0_f64;
    for (k, &sk) in s.iter().enumerate() {
        let m = sk / n;
        let weight = 0.5 * (2 * (k + 1) + 1) as f64;
        idx += weight * m * m;
    }
    idx
}

fn normalize_unit(v: &mut [f64]) -> bool {
    let norm_sq: f64 = v.iter().map(|x| x * x).sum();
    if !(norm_sq.is_finite() && norm_sq > 1e-24) {
        return false;
    }
    let inv = 1.0 / det::sqrt(norm_sq);
    for slot in v.iter_mut() {
        *slot *= inv;
    }
    // Canonical sign: first non-negligible coordinate positive.
    for &x in v.iter() {
        if x.abs() > 1e-12 {
            if x < 0.0 {
                for slot in v.iter_mut() {
                    *slot = -*slot;
                }
            }
            break;
        }
    }
    true
}

fn search_max_nongaussian_direction(
    points: &[Vec<f64>],
    p: usize,
    candidate_directions: usize,
    rng: &mut PhiloxStream,
) -> (Vec<f64>, f64) {
    let mut best_theta = vec![0.0_f64; p];
    best_theta[0] = 1.0;
    let mut best_idx = friedman_tukey_index(points, &best_theta);

    let mut consider = |mut cand: Vec<f64>| {
        if normalize_unit(&mut cand) {
            let idx = friedman_tukey_index(points, &cand);
            if idx > best_idx {
                best_idx = idx;
                best_theta = cand;
            }
        }
    };

    // 1. Coordinate axes and pairwise ±45° diagonals (guarantees deterministic axis coverage).
    for i in 0..p {
        let mut e = vec![0.0_f64; p];
        e[i] = 1.0;
        consider(e);
        for j in (i + 1)..p {
            let mut dp = vec![0.0_f64; p];
            dp[i] = 1.0;
            dp[j] = 1.0;
            consider(dp);
            let mut dm = vec![0.0_f64; p];
            dm[i] = 1.0;
            dm[j] = -1.0;
            consider(dm);
        }
    }

    // 2. Seeded Philox isotropic unit directions on S^{p-1}.
    for _ in 0..candidate_directions {
        let cand: Vec<f64> = (0..p).map(|_| rng.next_normal()).collect();
        consider(cand);
    }

    // 3. Deterministic Givens rotation refinement on S^{p-1} around best_theta.
    for &step in &[0.25_f64, 0.125, 0.0625, 0.03125] {
        let (sin_s, cos_s) = det::sin_cos(step);
        for i in 0..p {
            for j in (i + 1)..p {
                for sign in [1.0_f64, -1.0_f64] {
                    let mut rot = best_theta.clone();
                    let s = sign * sin_s;
                    let ti = rot[i];
                    let tj = rot[j];
                    rot[i] = cos_s * ti - s * tj;
                    rot[j] = s * ti + cos_s * tj;
                    if normalize_unit(&mut rot) {
                        let idx = friedman_tukey_index(points, &rot);
                        if idx > best_idx {
                            best_idx = idx;
                            best_theta = rot;
                        }
                    }
                }
            }
        }
    }

    (best_theta, best_idx)
}

impl PpmtTransform {
    /// Fit a deterministic Barnett–Deutsch PPMT model on `samples` (`N` rows × `p` variables).
    ///
    /// Canonically sorts sample rows before moment estimation and projection pursuit so arbitrary
    /// row permutations produce **100% bit-identical** transforms (`INV-010`).
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] (`FMINE-REF-109`) for invalid dimensions, too few samples
    ///   (`N < max(16, 4p)`), non-finite values, or invalid `PpmtConfig`.
    /// - [`GeostatError::NoConvergence`] (`FMINE-REF-207`) if sample covariance is not SPD.
    pub fn fit(
        samples: &[Vec<Qty<SampleValue>>],
        config: PpmtConfig,
    ) -> Result<Self, GeostatError> {
        if samples.is_empty() {
            return Err(GeostatError::invalid("ppmt.samples", "empty sample set"));
        }
        let p = samples[0].len();
        if !(2..=MAX_MULTIVAR_DIM).contains(&p) {
            return Err(GeostatError::invalid(
                "ppmt.dim",
                format!("dimension p={p} must lie in 2..={MAX_MULTIVAR_DIM}"),
            ));
        }
        let min_n = (4 * p).max(16);
        if samples.len() < min_n {
            return Err(GeostatError::invalid(
                "ppmt.samples",
                format!(
                    "{} samples; at least {min_n} required for p={p}",
                    samples.len()
                ),
            ));
        }
        if config.max_iterations == 0 || config.max_iterations > MAX_PPMT_ITERATIONS {
            return Err(GeostatError::invalid(
                "ppmt.config.max_iterations",
                format!("must lie in 1..={MAX_PPMT_ITERATIONS}"),
            ));
        }
        if !(8..=MAX_PPMT_DIRECTIONS).contains(&config.candidate_directions) {
            return Err(GeostatError::invalid(
                "ppmt.config.candidate_directions",
                format!("must lie in 8..={MAX_PPMT_DIRECTIONS}"),
            ));
        }
        let tol = config.target_index_tol.value();
        if !(tol.is_finite() && tol > 0.0) {
            return Err(GeostatError::invalid(
                "ppmt.config.target_index_tol",
                format!("{tol} must be positive and finite"),
            ));
        }

        let mut rows: Vec<Vec<f64>> = Vec::with_capacity(samples.len());
        for (i, row) in samples.iter().enumerate() {
            if row.len() != p {
                return Err(GeostatError::invalid(
                    format!("ppmt.samples[{i}]"),
                    format!("expected {p} variables, got {}", row.len()),
                ));
            }
            let vals: Vec<f64> = row.iter().map(|v| v.value()).collect();
            if vals.iter().any(|v| !v.is_finite()) {
                return Err(GeostatError::invalid(
                    format!("ppmt.samples[{i}]"),
                    "non-finite sample value",
                ));
            }
            rows.push(vals);
        }

        // Canonical sort for bit-identical permutation invariance (INV-010).
        rows.sort_by(|a, b| cmp_row(a, b));

        let n = rows.len() as f64;
        let mut mean = vec![0.0_f64; p];
        for r in &rows {
            for (m, &rv) in mean.iter_mut().zip(r.iter()) {
                *m += rv;
            }
        }
        for slot in &mut mean {
            *slot /= n;
        }

        let mut cov = vec![0.0_f64; p * p];
        for r in &rows {
            for i in 0..p {
                let di = r[i] - mean[i];
                for j in 0..p {
                    cov[i * p + j] += di * (r[j] - mean[j]);
                }
            }
        }
        for slot in &mut cov {
            *slot /= n;
        }

        // Verify SPD via Cholesky and compute symmetric whitening S = V D^{-1/2} Vᵀ.
        let _ = cholesky_lower(&cov, p, "ppmt.covariance")?;
        let (evals, v) = jacobi_symmetric_eigen(&cov, p, "ppmt.covariance")?;
        let mut whiten = vec![0.0_f64; p * p];
        let mut unwhiten = vec![0.0_f64; p * p];
        for k in 0..p {
            if evals[k] <= 1e-13 {
                return Err(GeostatError::NoConvergence {
                    detail: format!(
                        "ppmt.covariance eigenvalue {k} ({:.3e}) is not strictly positive",
                        evals[k]
                    ),
                });
            }
            let s_pos = det::sqrt(evals[k]);
            let s_inv = 1.0 / s_pos;
            for i in 0..p {
                for j in 0..p {
                    let vij = v[i * p + k] * v[j * p + k];
                    whiten[i * p + j] += s_inv * vij;
                    unwhiten[i * p + j] += s_pos * vij;
                }
            }
        }

        // Whiten all rows: u_i = S (x_i - μ).
        let mut u_rows: Vec<Vec<f64>> = rows
            .iter()
            .map(|r| {
                let mut u = vec![0.0_f64; p];
                for (i, slot) in u.iter_mut().enumerate() {
                    let mut sum = 0.0_f64;
                    for j in 0..p {
                        sum += whiten[i * p + j] * (r[j] - mean[j]);
                    }
                    *slot = sum;
                }
                u
            })
            .collect();

        let mut rng = PhiloxStream::new(config.rng_key);
        let (mut theta, mut cur_idx) =
            search_max_nongaussian_direction(&u_rows, p, config.candidate_directions, &mut rng);
        let initial_max_index = cur_idx;
        let mut steps = Vec::new();
        let mut converged = cur_idx <= tol;

        for iter in 1..=config.max_iterations {
            if cur_idx <= tol {
                converged = true;
                break;
            }
            let mut proj: Vec<f64> = Vec::with_capacity(u_rows.len());
            for u in &u_rows {
                let t: f64 = u.iter().zip(theta.iter()).map(|(a, b)| a * b).sum();
                proj.push(t);
            }
            let marginal = PpmtMarginalMap::fit(&proj)?;

            for (u, &t_old) in u_rows.iter_mut().zip(proj.iter()) {
                let t_new = marginal.forward(t_old);
                let delta = t_new - t_old;
                for (uj, &tj) in u.iter_mut().zip(theta.iter()) {
                    *uj += delta * tj;
                }
            }
            let index_after = friedman_tukey_index(&u_rows, &theta);
            steps.push(PpmtStepRecord {
                iteration: iter,
                direction: theta.iter().copied().map(Qty::new).collect(),
                index_before: Qty::new(cur_idx),
                index_after: Qty::new(index_after),
                marginal,
            });

            let (next_theta, next_idx) =
                search_max_nongaussian_direction(&u_rows, p, config.candidate_directions, &mut rng);
            theta = next_theta;
            cur_idx = next_idx;
            if cur_idx <= tol {
                converged = true;
                break;
            }
        }

        Ok(Self {
            dim: p,
            mean,
            whiten,
            unwhiten,
            initial_max_index,
            final_max_index: cur_idx,
            converged,
            steps,
        })
    }

    /// Number of multivariate dimensions `p >= 2`.
    #[must_use]
    pub const fn dimension(&self) -> usize {
        self.dim
    }

    /// Initial maximum directional Friedman–Tukey index immediately after whitening.
    #[must_use]
    pub const fn initial_max_index(&self) -> Qty<PpmtIndex> {
        Qty::new(self.initial_max_index)
    }

    /// Final maximum directional Friedman–Tukey index after projection pursuit.
    #[must_use]
    pub const fn final_max_index(&self) -> Qty<PpmtIndex> {
        Qty::new(self.final_max_index)
    }

    /// Whether the target Gaussianity tolerance was met within `max_iterations`.
    #[must_use]
    pub const fn converged(&self) -> bool {
        self.converged
    }

    /// Invertible projection-pursuit ledger steps.
    #[must_use]
    pub fn steps(&self) -> &[PpmtStepRecord] {
        &self.steps
    }

    /// Forward PPMT map from physical vector `x ∈ ℝ^p` to approximately independent standard normal
    /// scores `z ∈ ℝ^p`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] on dimension mismatch, non-finite inputs, or out-of-tail-bounds
    /// projection.
    pub fn forward(
        &self,
        x: &[Qty<SampleValue>],
    ) -> Result<Vec<Qty<NormalScoreUnit>>, GeostatError> {
        if x.len() != self.dim {
            return Err(GeostatError::invalid(
                "ppmt.x",
                format!("expected {} values, got {}", self.dim, x.len()),
            ));
        }
        let mut centered = Vec::with_capacity(self.dim);
        for (i, v) in x.iter().enumerate() {
            let xv = v.value();
            if !xv.is_finite() {
                return Err(GeostatError::invalid(format!("ppmt.x[{i}]"), "not finite"));
            }
            centered.push(xv - self.mean[i]);
        }
        let mut u = vec![0.0_f64; self.dim];
        for (i, slot) in u.iter_mut().enumerate() {
            let mut sum = 0.0_f64;
            for j in 0..self.dim {
                sum += self.whiten[i * self.dim + j] * centered[j];
            }
            *slot = sum;
        }
        for step in &self.steps {
            let t_old: f64 = u
                .iter()
                .zip(step.direction.iter())
                .map(|(a, b)| a * b.value())
                .sum();
            let t_new = step.marginal.forward(t_old);
            let delta = t_new - t_old;
            for (uj, tj) in u.iter_mut().zip(step.direction.iter()) {
                *uj += delta * tj.value();
            }
        }
        Ok(u.into_iter().map(Qty::new).collect())
    }

    /// Exact inverse PPMT map replaying the transform ledger in reverse and unwhitening to `ℝ^p`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] on dimension mismatch or non-finite scores.
    pub fn inverse(
        &self,
        scores: &[Qty<NormalScoreUnit>],
    ) -> Result<Vec<Qty<SampleValue>>, GeostatError> {
        if scores.len() != self.dim {
            return Err(GeostatError::invalid(
                "ppmt.scores",
                format!("expected {} scores, got {}", self.dim, scores.len()),
            ));
        }
        let mut u = Vec::with_capacity(self.dim);
        for (i, s) in scores.iter().enumerate() {
            let v = s.value();
            if !v.is_finite() {
                return Err(GeostatError::invalid(
                    format!("ppmt.scores[{i}]"),
                    "not finite",
                ));
            }
            u.push(v);
        }
        for step in self.steps.iter().rev() {
            let t_new: f64 = u
                .iter()
                .zip(step.direction.iter())
                .map(|(a, b)| a * b.value())
                .sum();
            let t_old = step.marginal.inverse(t_new);
            let delta = t_old - t_new;
            for (uj, tj) in u.iter_mut().zip(step.direction.iter()) {
                *uj += delta * tj.value();
            }
        }
        let mut out = Vec::with_capacity(self.dim);
        for i in 0..self.dim {
            let mut sum = self.mean[i];
            for (j, &uj) in u.iter().enumerate() {
                sum += self.unwhiten[i * self.dim + j] * uj;
            }
            out.push(Qty::new(sum));
        }
        Ok(out)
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

// ---------------------------------------------------------------------------
// 4. Mandatory `G-STRATA-11` Multi-Element Physical-Space Regularization
// ---------------------------------------------------------------------------

/// One fine-support multi-element sub-cell node in physical space (`G-STRATA-11`).
#[derive(Clone, Debug, PartialEq)]
pub struct MultiElementSubCell {
    /// Sub-cell volume weight `w_q > 0`, m³.
    pub volume_m3: Qty<Volume>,
    /// Dry bulk density `ρ(x_q) > 0`, t/m³.
    pub dry_density_t_per_m3: Qty<DryBulkDensity>,
    /// Multi-element physical concentrations `c_{q,e}` (e.g. `[Cu, Au, S, Fe, gangue]`).
    pub concentrations: Vec<Qty<SampleValue>>,
}

/// Multi-element block regularized in physical space (`G-STRATA-11`, `INV-005`).
#[derive(Clone, Debug, PartialEq)]
pub struct MultiElementRegularizedBlock {
    /// Total volume `V = Σ_q w_q`, m³.
    pub total_volume_m3: Qty<Volume>,
    /// Total dry mass `M_V = Σ_q w_q ρ_q`, t.
    pub dry_mass_t: Qty<Mass, Dry>,
    /// Volume-weighted mean dry bulk density `M_V / V`, t/m³.
    pub mean_density_t_per_m3: Qty<DryBulkDensity>,
    /// Per-element contained metal/component mass `Q_{V,e} = Σ_q w_q ρ_q c_{q,e}`.
    pub contained_metals: Vec<Qty<ContainedMetal>>,
    /// Per-element dry-mass-weighted mean concentration `g_{V,e} = Q_{V,e} / M_V`.
    pub mean_concentrations: Vec<Qty<SampleValue>>,
    /// Relative closure conservation residual `|Σ_e Q_{V,e} − κ M_V| / (κ M_V)` when `expected_closure = Some(κ)`.
    pub element_mass_closure_rel_err: Option<Qty<RelativeError>>,
}

impl MultiElementRegularizedBlock {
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

/// Exact 3D product Gauss–Legendre sub-cell node offsets (relative to block centre) and volume
/// weights summing strictly to `dx · dy · dz`, for `G-STRATA-11` physical-space regularization.
///
/// # Errors
/// [`GeostatError::Invalid`] if any block edge is non-positive or non-finite.
pub fn gauss_legendre_subcell_volumes(
    block_size_m: [Qty<Length>; 3],
    order: QuadratureOrder,
) -> Result<Vec<SubCellQuadraturePoint>, GeostatError> {
    let dims = [
        block_size_m[0].value(),
        block_size_m[1].value(),
        block_size_m[2].value(),
    ];
    for (ax, &d) in dims.iter().enumerate() {
        if !(d.is_finite() && d > 0.0) {
            return Err(GeostatError::invalid(
                format!("multivar.block_size_m[{ax}]"),
                format!("{d} must be positive and finite"),
            ));
        }
    }
    let nw: Vec<(f64, f64)> = match order {
        QuadratureOrder::G2 => {
            let x = 1.0 / det::sqrt(3.0);
            vec![(-x, 0.5), (x, 0.5)]
        }
        QuadratureOrder::G3 => {
            let x = det::sqrt(3.0 / 5.0);
            vec![(-x, 5.0 / 18.0), (0.0, 8.0 / 18.0), (x, 5.0 / 18.0)]
        }
        QuadratureOrder::G4 => {
            let s = (2.0 / 7.0) * det::sqrt(6.0 / 5.0);
            let x_in = det::sqrt(3.0 / 7.0 - s);
            let x_out = det::sqrt(3.0 / 7.0 + s);
            let r30 = det::sqrt(30.0);
            let w_in = (18.0 + r30) / 72.0;
            let w_out = (18.0 - r30) / 72.0;
            vec![(-x_out, w_out), (-x_in, w_in), (x_in, w_in), (x_out, w_out)]
        }
        QuadratureOrder::G5 => {
            let s = 2.0 * det::sqrt(10.0 / 7.0);
            let x_in = det::sqrt(5.0 - s) / 3.0;
            let x_out = det::sqrt(5.0 + s) / 3.0;
            let r70 = det::sqrt(70.0);
            let w_mid = 64.0 / 225.0;
            let w_in = (322.0 + 13.0 * r70) / 1800.0;
            let w_out = (322.0 - 13.0 * r70) / 1800.0;
            vec![
                (-x_out, w_out),
                (-x_in, w_in),
                (0.0, w_mid),
                (x_in, w_in),
                (x_out, w_out),
            ]
        }
    };
    let vol_total = dims[0] * dims[1] * dims[2];
    let mut out = Vec::with_capacity(nw.len() * nw.len() * nw.len());
    for &(tx, wx) in &nw {
        for &(ty, wy) in &nw {
            for &(tz, wz) in &nw {
                out.push((
                    [
                        Qty::new(0.5 * tx * dims[0]),
                        Qty::new(0.5 * ty * dims[1]),
                        Qty::new(0.5 * tz * dims[2]),
                    ],
                    Qty::new(vol_total * wx * wy * wz),
                ));
            }
        }
    }
    Ok(out)
}

/// Regularize multi-element fine-support sub-cells into one SMU block (`G-STRATA-11`, `INV-005`,
/// `INV-014`).
///
/// - Refuses any `space != ValueSpace::Physical` with [`GeostatError::NonAdditiveAverage`]
///   (`FMINE-REF-103`) because ILR, MAF, PPMT, and normal scores are non-additive across supports.
/// - When `expected_closure = Some(κ)` (full simplex composition), certifies BOTH per-subcell
///   closure and block-level element mass conservation `|Σ_e Q_{V,e} − κ M_V| / (κ M_V) <= tol`,
///   refusing violations with [`GeostatError::ConservationFailure`] (`FMINE-REF-101`).
///
/// # Errors
/// - [`GeostatError::NonAdditiveAverage`] (`FMINE-REF-103`) if `space != ValueSpace::Physical`.
/// - [`GeostatError::Invalid`] (`FMINE-REF-109`) on empty subcells, inconsistent dimensions, or
///   non-positive volumes/densities.
/// - [`GeostatError::ConservationFailure`] (`FMINE-REF-101`) if simplex closure conservation fails.
pub fn regularize_multielement_subcells(
    space: ValueSpace,
    subcells: &[MultiElementSubCell],
    expected_closure: Option<Qty<SampleValue>>,
    conservation_tol: Qty<RelativeError>,
) -> Result<MultiElementRegularizedBlock, GeostatError> {
    if space != ValueSpace::Physical {
        return Err(GeostatError::non_additive_average(format!(
            "G-STRATA-11: cannot average multi-element sub-cells in {space:?} space; back-transform every sub-cell to Physical space before mass-weighted accumulation"
        )));
    }
    if subcells.is_empty() {
        return Err(GeostatError::invalid(
            "multivar.regularize.subcells",
            "at least one sub-cell is required",
        ));
    }
    let tol = conservation_tol.value();
    if !(tol.is_finite() && tol >= 0.0) {
        return Err(GeostatError::invalid(
            "multivar.regularize.conservation_tol",
            format!("{tol} must be finite and non-negative"),
        ));
    }
    if let Some(kappa) = expected_closure {
        let kv = kappa.value();
        if !(kv.is_finite() && kv > 0.0) {
            return Err(GeostatError::invalid(
                "multivar.regularize.expected_closure",
                format!("{kv} must be positive and finite"),
            ));
        }
    }

    let dim = subcells[0].concentrations.len();
    if dim == 0 || dim > MAX_MULTIVAR_DIM {
        return Err(GeostatError::invalid(
            "multivar.regularize.concentrations",
            format!("element count {dim} must lie in 1..={MAX_MULTIVAR_DIM}"),
        ));
    }

    let mut total_vol = 0.0_f64;
    let mut dry_mass = 0.0_f64;
    let mut metals = vec![0.0_f64; dim];

    for (q, cell) in subcells.iter().enumerate() {
        let vol = cell.volume_m3.value();
        let rho = cell.dry_density_t_per_m3.value();
        if !(vol.is_finite() && vol > 0.0) {
            return Err(GeostatError::invalid(
                format!("multivar.regularize.subcells[{q}].volume_m3"),
                format!("{vol} must be positive and finite"),
            ));
        }
        if !(rho.is_finite() && rho > 0.0) {
            return Err(GeostatError::invalid(
                format!("multivar.regularize.subcells[{q}].dry_density_t_per_m3"),
                format!("{rho} must be positive and finite"),
            ));
        }
        if cell.concentrations.len() != dim {
            return Err(GeostatError::invalid(
                format!("multivar.regularize.subcells[{q}].concentrations"),
                format!("expected {dim} elements, got {}", cell.concentrations.len()),
            ));
        }
        let mass = vol * rho;
        total_vol += vol;
        dry_mass += mass;
        let mut cell_sum = 0.0_f64;
        for (e, c) in cell.concentrations.iter().enumerate() {
            let cv = c.value();
            if !cv.is_finite() {
                return Err(GeostatError::invalid(
                    format!("multivar.regularize.subcells[{q}].concentrations[{e}]"),
                    "not finite",
                ));
            }
            cell_sum += cv;
            metals[e] += mass * cv;
        }
        if let Some(kappa) = expected_closure {
            let kv = kappa.value();
            let err = (cell_sum - kv).abs() / kv;
            if err > tol {
                return Err(GeostatError::conservation_failure(format!(
                    "G-STRATA-11 sub-cell {q} composition sum {cell_sum} violates closure {kv} (rel_err={err:.3e} > tol={tol:.3e})"
                )));
            }
        }
    }

    if !(total_vol.is_finite() && dry_mass.is_finite() && dry_mass > 0.0) {
        return Err(GeostatError::NoConvergence {
            detail: "multi-element regularization accumulation overflowed finite f64 range"
                .to_string(),
        });
    }

    let element_mass_closure_rel_err = if let Some(kappa) = expected_closure {
        let kv = kappa.value();
        let metal_sum: f64 = metals.iter().sum();
        let target = kv * dry_mass;
        let rel_err = (metal_sum - target).abs() / target;
        if rel_err > tol {
            return Err(GeostatError::conservation_failure(format!(
                "G-STRATA-11 regularized element mass sum {metal_sum} violates κ·M_V={target} (rel_err={rel_err:.3e} > tol={tol:.3e})"
            )));
        }
        Some(Qty::new(rel_err))
    } else {
        None
    };

    let mean_concentrations = metals.iter().map(|&q| Qty::new(q / dry_mass)).collect();
    let contained_metals = metals.into_iter().map(Qty::new).collect();

    Ok(MultiElementRegularizedBlock {
        total_volume_m3: Qty::new(total_vol),
        dry_mass_t: Qty::new(dry_mass),
        mean_density_t_per_m3: Qty::new(dry_mass / total_vol),
        contained_metals,
        mean_concentrations,
        element_mass_closure_rel_err,
    })
}

/// Back-transform every fine-support ILR sub-cell node to physical simplex concentrations BEFORE
/// density-weighted SMU accumulation (`G-STRATA-11`, `INV-005`).
///
/// # Errors
/// Propagates validation, ILR inverse, and conservation errors.
pub fn back_transform_ilr_and_regularize(
    ilr: &IlrTransform,
    volumes_m3: &[Qty<Volume>],
    dry_densities: &[Qty<DryBulkDensity>],
    ilr_nodes: &[Vec<Qty<IlrCoordinate>>],
    conservation_tol: Qty<RelativeError>,
) -> Result<MultiElementRegularizedBlock, GeostatError> {
    if volumes_m3.len() != dry_densities.len() || volumes_m3.len() != ilr_nodes.len() {
        return Err(GeostatError::invalid(
            "multivar.back_transform_ilr",
            "volumes_m3, dry_densities, and ilr_nodes must have equal length",
        ));
    }
    let mut subcells = Vec::with_capacity(ilr_nodes.len());
    for ((&vol, &rho), coords) in volumes_m3
        .iter()
        .zip(dry_densities.iter())
        .zip(ilr_nodes.iter())
    {
        let concentrations = ilr.inverse(coords)?;
        subcells.push(MultiElementSubCell {
            volume_m3: vol,
            dry_density_t_per_m3: rho,
            concentrations,
        });
    }
    regularize_multielement_subcells(
        ValueSpace::Physical,
        &subcells,
        Some(ilr.closure_constant()),
        conservation_tol,
    )
}

/// Back-transform every fine-support MAF sub-cell node to physical concentrations BEFORE
/// density-weighted SMU accumulation (`G-STRATA-11`, `INV-005`).
///
/// # Errors
/// Propagates validation, MAF inverse, and conservation errors.
pub fn back_transform_maf_and_regularize(
    maf: &MafTransform,
    volumes_m3: &[Qty<Volume>],
    dry_densities: &[Qty<DryBulkDensity>],
    maf_nodes: &[Vec<Qty<MafFactor>>],
    expected_closure: Option<Qty<SampleValue>>,
    conservation_tol: Qty<RelativeError>,
) -> Result<MultiElementRegularizedBlock, GeostatError> {
    if volumes_m3.len() != dry_densities.len() || volumes_m3.len() != maf_nodes.len() {
        return Err(GeostatError::invalid(
            "multivar.back_transform_maf",
            "volumes_m3, dry_densities, and maf_nodes must have equal length",
        ));
    }
    let mut subcells = Vec::with_capacity(maf_nodes.len());
    for ((&vol, &rho), factors) in volumes_m3
        .iter()
        .zip(dry_densities.iter())
        .zip(maf_nodes.iter())
    {
        let concentrations = maf.inverse(factors)?;
        subcells.push(MultiElementSubCell {
            volume_m3: vol,
            dry_density_t_per_m3: rho,
            concentrations,
        });
    }
    regularize_multielement_subcells(
        ValueSpace::Physical,
        &subcells,
        expected_closure,
        conservation_tol,
    )
}

/// Back-transform every fine-support PPMT sub-cell node to physical concentrations BEFORE
/// density-weighted SMU accumulation (`G-STRATA-11`, `INV-005`).
///
/// # Errors
/// Propagates validation, PPMT inverse, and conservation errors.
pub fn back_transform_ppmt_and_regularize(
    ppmt: &PpmtTransform,
    volumes_m3: &[Qty<Volume>],
    dry_densities: &[Qty<DryBulkDensity>],
    ppmt_nodes: &[Vec<Qty<NormalScoreUnit>>],
    expected_closure: Option<Qty<SampleValue>>,
    conservation_tol: Qty<RelativeError>,
) -> Result<MultiElementRegularizedBlock, GeostatError> {
    if volumes_m3.len() != dry_densities.len() || volumes_m3.len() != ppmt_nodes.len() {
        return Err(GeostatError::invalid(
            "multivar.back_transform_ppmt",
            "volumes_m3, dry_densities, and ppmt_nodes must have equal length",
        ));
    }
    let mut subcells = Vec::with_capacity(ppmt_nodes.len());
    for ((&vol, &rho), scores) in volumes_m3
        .iter()
        .zip(dry_densities.iter())
        .zip(ppmt_nodes.iter())
    {
        let concentrations = ppmt.inverse(scores)?;
        subcells.push(MultiElementSubCell {
            volume_m3: vol,
            dry_density_t_per_m3: rho,
            concentrations,
        });
    }
    regularize_multielement_subcells(
        ValueSpace::Physical,
        &subcells,
        expected_closure,
        conservation_tol,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_jacobi_symmetric_eigen_recovers_exact_spectrum() {
        let a = [4.0, 1.0, 0.5, 1.0, 3.0, -0.2, 0.5, -0.2, 2.0];
        let (evals, q) = jacobi_symmetric_eigen(&a, 3, "test").expect("jacobi");
        assert!(evals[0] <= evals[1] && evals[1] <= evals[2]);
        let trace_in = a[0] + a[4] + a[8];
        let trace_out: f64 = evals.iter().sum();
        assert!((trace_in - trace_out).abs() < 1e-12);
        // Orthonormality Qᵀ Q = I.
        for i in 0..3 {
            for j in 0..3 {
                let dot: f64 = (0..3).map(|k| q[k * 3 + i] * q[k * 3 + j]).sum();
                let target = if i == j { 1.0 } else { 0.0 };
                assert!((dot - target).abs() < 1e-12);
            }
        }
    }
}
