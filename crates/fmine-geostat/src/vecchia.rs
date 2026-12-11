//! Maximin-ordered Vecchia DAG sparse precision Cholesky factor (`NB-21.1`, plan §13.1, §13.5).
//!
//! Determinism: BitwisePortable (IEEE-754 arithmetic, `fmine_core::det::{sqrt, ln, cos}`,
//! `fmine_numerics::cholesky_solve`, and keyed `PhiloxStream`).
//!
//! Given `N` spatial locations and a stationary covariance [`Model`], constructs a Katzfuss–Guinness
//! (2021) maximin ordering `π` (or coarse-to-fine Morton quasi-maximin ordering for `N > 2048`) and
//! sparse upper-triangular Cholesky factor `U` of the precision approximation `Σ⁻¹ ≈ U Uᵀ`, where
//! each ordered node `k` conditions on at most `m` nearest preceding parents in the anisotropic
//! whitened metric:
//! - Diagonal entry: `U_{k,k} = 1 / √d_k`, where `d_k = C(0) − w_kᵀ c_{P(k), k}` is the exact
//!   Simple Kriging conditional variance given parents `P(k)`.
//! - Off-diagonal entries: `U_{p,k} = −w_{k,p} / √d_k` for each `p ∈ P(k)`.
//!
//! Refuses non-SPD / singular covariance matrices with [`GeostatError::NoConvergence`]
//! (`FMINE-REF-207`) and provides an exact dense Cholesky KL-divergence audit oracle
//! `D_KL(N(0, Σ) ‖ N(0, Σ_V))` on control grids (`N <= 512`).

use fmine_core::det;
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_numerics::cholesky_solve;

use crate::model::{Model, frame};
use crate::spatial_index::morton_3d;
use crate::{
    GeostatError, KlDivergence, KrigingWeight, Length, LogLikelihood, PrecisionEntry, Qty,
    SampleValue, Variance, q3,
};

/// Maximum control grid size admitted to exact `O(N³)` dense Cholesky KL-divergence verification.
pub const MAX_DENSE_AUDIT_N: usize = 512;

/// Maximum conditioning parents `m` allowed per Vecchia node.
pub const MAX_VECCHIA_M: usize = 128;

/// Ordering strategy for the Vecchia conditioning DAG.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VecchiaOrdering {
    /// Exact Katzfuss–Guinness (2021) maximin ordering in the whitened metric (`O(N²)`).
    ExactMaximin,
    /// Coarse-to-fine bit-reversed Morton ordering in the whitened metric (`O(N log N)`).
    MortonCoarseToFine,
    /// Automatically selects `ExactMaximin` for `N <= 2048` and `MortonCoarseToFine` above.
    Auto,
}

/// Configuration for [`VecchiaFactor::fit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VecchiaConfig {
    /// Maximum number of preceding conditioning parents `m` per node (`1..=MAX_VECCHIA_M`).
    pub conditioning_m: usize,
    /// Node ordering strategy.
    pub ordering: VecchiaOrdering,
}

impl VecchiaConfig {
    /// Default automatic ordering with `m` conditioning parents.
    #[must_use]
    pub const fn new(conditioning_m: usize) -> Self {
        Self {
            conditioning_m,
            ordering: VecchiaOrdering::Auto,
        }
    }
}

/// One sparse column of the Vecchia upper-triangular precision factor `U` (`Σ⁻¹ ≈ U Uᵀ`) at
/// ordered position `k`.
#[derive(Clone, Debug, PartialEq)]
pub struct VecchiaColumn {
    /// Original point index `π[k]` in the caller's coordinate slice.
    pub original_index: usize,
    /// Ordered parent positions `p < k` in `P(k)` (sorted ascending).
    pub parents: Vec<usize>,
    /// Simple Kriging weights `w_{k,p}` for each parent in `parents`.
    pub weights: Vec<Qty<KrigingWeight>>,
    /// Conditional variance `d_k = C(0) − w_kᵀ c_{P(k), k} > 0`.
    pub cond_variance: Qty<Variance>,
    /// Diagonal precision entry `U_{k,k} = 1 / √d_k`.
    pub diag_u: Qty<PrecisionEntry>,
    /// Off-diagonal precision entries `U_{p,k} = −w_{k,p} / √d_k` aligned with `parents`.
    pub off_diag_u: Vec<Qty<PrecisionEntry>>,
}

/// Exact comparison of a [`VecchiaFactor`] against the dense Cholesky factor `Σ = L Lᵀ`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VecchiaDenseAudit {
    /// Grid size `N`.
    pub n_points: usize,
    /// Conditioning size `m`.
    pub conditioning_m: usize,
    /// Exact KL divergence `D_KL(N(0, Σ) ‖ N(0, Σ_V)) >= 0` in nats.
    pub kl_divergence_nats: Qty<KlDivergence>,
    /// Exact dense log-determinant `ln|Σ|`.
    pub dense_log_det: Qty<LogLikelihood>,
    /// Vecchia approximate log-determinant `ln|Σ_V| = Σ_k ln(d_k)`.
    pub vecchia_log_det: Qty<LogLikelihood>,
    /// Maximum absolute difference between Vecchia implied marginal variance `(Σ_V)_{i,i}` and `C(0)`.
    pub max_marginal_var_diff: Qty<Variance>,
    /// Maximum relative conditioning residual `‖C_{P,P} w_k − c_{P,k}‖_∞ / C(0)`.
    pub max_conditioning_residual: Qty<Variance>,
}

/// Sparse upper-triangular precision Cholesky factor `Σ⁻¹ ≈ U Uᵀ` under a maximin Vecchia DAG.
#[derive(Clone, Debug, PartialEq)]
pub struct VecchiaFactor {
    model: Model,
    conditioning_m: usize,
    ordering_used: VecchiaOrdering,
    whitening_frame: [[f64; 3]; 3],
    points_raw: Vec<[f64; 3]>,
    order: Vec<usize>,
    columns: Vec<VecchiaColumn>,
    log_det_sigma_v: f64,
    max_cond_residual: f64,
}

impl VecchiaFactor {
    /// Fit a Vecchia DAG sparse precision factor over `points` under stationary covariance `model`.
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] (`FMINE-REF-109`): empty points, invalid `m`, zero sill, or
    ///   non-finite coordinates.
    /// - [`GeostatError::NoConvergence`] (`FMINE-REF-207`): non-SPD / singular parent covariance
    ///   matrix or non-positive conditional variance (e.g. duplicate coincident points without nugget).
    pub fn fit(
        model: &Model,
        points: &[[Qty<Length>; 3]],
        cfg: VecchiaConfig,
    ) -> Result<Self, GeostatError> {
        let n = points.len();
        if n == 0 {
            return Err(GeostatError::invalid(
                "vecchia.points",
                "at least one spatial location is required",
            ));
        }
        if cfg.conditioning_m == 0 || cfg.conditioning_m > MAX_VECCHIA_M {
            return Err(GeostatError::invalid(
                "vecchia.conditioning_m",
                format!(
                    "conditioning_m must lie in 1..={MAX_VECCHIA_M}, got {}",
                    cfg.conditioning_m
                ),
            ));
        }
        let sill = model.sill_raw();
        if !sill.is_finite() || sill <= 0.0 {
            return Err(GeostatError::invalid(
                "vecchia.model",
                "model total sill must be strictly positive and finite",
            ));
        }
        let mut raw = Vec::with_capacity(n);
        for (i, &pt) in points.iter().enumerate() {
            let p = q3(pt);
            if p.iter().any(|c| !c.is_finite()) {
                return Err(GeostatError::invalid(
                    format!("vecchia.points[{i}]"),
                    format!("{p:?} is not finite"),
                ));
            }
            raw.push(p);
        }

        // Choose whitening frame from the dominant (largest-sill) nested structure, or identity.
        let whitening_frame = dominant_whitening_frame(model);
        let u_coords: Vec<[f64; 3]> = raw
            .iter()
            .map(|&p| mat_mul_vec(&whitening_frame, p))
            .collect();

        let ordering_used = match cfg.ordering {
            VecchiaOrdering::Auto => {
                if n <= 2048 {
                    VecchiaOrdering::ExactMaximin
                } else {
                    VecchiaOrdering::MortonCoarseToFine
                }
            }
            other => other,
        };

        let order = match ordering_used {
            VecchiaOrdering::ExactMaximin => exact_maximin_order(&u_coords),
            VecchiaOrdering::MortonCoarseToFine | VecchiaOrdering::Auto => {
                morton_coarse_to_fine_order(&u_coords)
            }
        };

        let m = cfg.conditioning_m;
        let mut columns = Vec::with_capacity(n);
        let mut log_det_sigma_v = 0.0_f64;
        let mut max_cond_residual = 0.0_f64;

        // Build sparse precision column k for each node in maximin order.
        // For N <= 2048 we find exact m nearest preceding parents in whitened space; for larger N
        // we inspect a bounded spatial window around the ordered prefix in Morton-refinement order.
        for (k, &orig_k) in order.iter().enumerate() {
            let pk = raw[orig_k];
            let uk = u_coords[orig_k];
            let parent_count = k.min(m);
            let parents: Vec<usize> = if parent_count == 0 {
                Vec::new()
            } else {
                nearest_previous_parents(&u_coords, &order, k, uk, parent_count)
            };

            let p_len = parents.len();
            if p_len == 0 {
                let d_k = sill;
                let inv_sd = 1.0 / det::sqrt(d_k);
                log_det_sigma_v += det::ln(d_k);
                columns.push(VecchiaColumn {
                    original_index: orig_k,
                    parents: Vec::new(),
                    weights: Vec::new(),
                    cond_variance: Qty::new(d_k),
                    diag_u: Qty::new(inv_sd),
                    off_diag_u: Vec::new(),
                });
                continue;
            }

            let mut c_pp = vec![0.0_f64; p_len * p_len];
            let mut c_pk = vec![0.0_f64; p_len];
            for (i, &pi) in parents.iter().enumerate() {
                let pos_i = raw[order[pi]];
                c_pk[i] = point_cov(model, sub(pos_i, pk)) / sill;
                for (j, &pj) in parents.iter().enumerate().take(i + 1) {
                    let pos_j = raw[order[pj]];
                    let cov = point_cov(model, sub(pos_i, pos_j)) / sill;
                    c_pp[i * p_len + j] = cov;
                    c_pp[j * p_len + i] = cov;
                }
            }

            let w = cholesky_solve(&c_pp, &c_pk, p_len).map_err(|e| GeostatError::NoConvergence {
                detail: format!(
                    "vecchia parent covariance non-SPD/singular at ordered node {k} (orig {orig_k}): {e}"
                ),
            })?;

            // Exact conditioning residual diagnostic ‖C_{P,P} w - c_{P,k}‖_∞.
            for i in 0..p_len {
                let mut dot = 0.0_f64;
                for j in 0..p_len {
                    dot += c_pp[i * p_len + j] * w[j];
                }
                let res = (dot - c_pk[i]).abs();
                if res > max_cond_residual {
                    max_cond_residual = res;
                }
            }

            let mut explained = 0.0_f64;
            for i in 0..p_len {
                explained += w[i] * c_pk[i];
            }
            let d_k = sill * (1.0 - explained);
            if !d_k.is_finite() || d_k <= 1e-14 * sill {
                return Err(GeostatError::NoConvergence {
                    detail: format!(
                        "vecchia conditional variance non-positive ({d_k}) at ordered node {k} (orig {orig_k}); covariance is singular or non-SPD"
                    ),
                });
            }

            let inv_sd = 1.0 / det::sqrt(d_k);
            log_det_sigma_v += det::ln(d_k);
            let weights = w.iter().map(|&wi| Qty::new(wi)).collect();
            let off_diag_u = w.iter().map(|&wi| Qty::new(-wi * inv_sd)).collect();
            columns.push(VecchiaColumn {
                original_index: orig_k,
                parents,
                weights,
                cond_variance: Qty::new(d_k),
                diag_u: Qty::new(inv_sd),
                off_diag_u,
            });
        }

        Ok(Self {
            model: model.clone(),
            conditioning_m: m,
            ordering_used,
            whitening_frame,
            points_raw: raw,
            order,
            columns,
            log_det_sigma_v,
            max_cond_residual,
        })
    }

    /// Number of nodes `N` in the Vecchia factor.
    #[must_use]
    pub fn len(&self) -> usize {
        self.columns.len()
    }

    /// Returns `true` when empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    /// Conditioning set size `m`.
    #[must_use]
    pub const fn conditioning_m(&self) -> usize {
        self.conditioning_m
    }

    /// Actual ordering strategy selected.
    #[must_use]
    pub const fn ordering_used(&self) -> VecchiaOrdering {
        self.ordering_used
    }

    /// Ordered node permutation `π`: `order()[k]` is the original index at DAG position `k`.
    #[must_use]
    pub fn order(&self) -> &[usize] {
        &self.order
    }

    /// Sparse precision columns `U` in DAG order.
    #[must_use]
    pub fn columns(&self) -> &[VecchiaColumn] {
        &self.columns
    }

    /// Maximum relative linear-system conditioning residual `max_k ‖C_{P,P} w_k − c_{P,k}‖_∞ / C(0)`.
    #[must_use]
    pub const fn max_conditioning_residual(&self) -> Qty<Variance> {
        Qty::new(self.max_cond_residual)
    }

    /// Vecchia approximate log-determinant `ln|Σ_V| = Σ_k ln(d_k)`.
    #[must_use]
    pub const fn log_det(&self) -> Qty<LogLikelihood> {
        Qty::new(self.log_det_sigma_v)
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

    /// Evaluate the exact Vecchia Gaussian log-likelihood `ℓ(z | μ)` in `O(N m)` time for
    /// observations `values` (in original point order) with stationary prior mean `prior_mean`.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `values.len() != self.len()` or any value/mean is non-finite.
    pub fn log_likelihood(
        &self,
        values: &[Qty<SampleValue>],
        prior_mean: Qty<SampleValue>,
    ) -> Result<Qty<LogLikelihood>, GeostatError> {
        let mu = prior_mean.value();
        if !mu.is_finite() {
            return Err(GeostatError::invalid(
                "vecchia.prior_mean",
                "prior mean must be finite",
            ));
        }
        if values.len() != self.len() {
            return Err(GeostatError::invalid(
                "vecchia.values",
                format!("expected {} values, got {}", self.len(), values.len()),
            ));
        }
        for (i, v) in values.iter().enumerate() {
            if !v.value().is_finite() {
                return Err(GeostatError::invalid(
                    format!("vecchia.values[{i}]"),
                    "observation value must be finite",
                ));
            }
        }
        for (i, v) in values.iter().enumerate() {
            if !v.value().is_finite() {
                return Err(GeostatError::invalid(
                    format!("vecchia.values[{i}]"),
                    "observation value must be finite",
                ));
            }
        }

        // Compute quad = ‖Uᵀ (z − μ)‖₂² in O(N m).
        let mut quad = 0.0_f64;
        for col in &self.columns {
            let z_k = values[col.original_index].value() - mu;
            let mut pred = 0.0_f64;
            for (&p, w) in col.parents.iter().zip(&col.weights) {
                let z_p = values[self.order[p]].value() - mu;
                pred += w.value() * z_p;
            }
            let whitened = (z_k - pred) * col.diag_u.value();
            quad += whitened * whitened;
        }
        let n_f = self.len() as f64;
        let ln_2pi = det::ln(2.0 * std::f64::consts::PI);
        let ll = -0.5 * (n_f * ln_2pi + self.log_det_sigma_v + quad);
        Ok(Qty::new(ll))
    }

    /// Draw one unconditional Gaussian realization `z ~ N(μ, Σ_V)` in `O(N m)` time using a
    /// deterministic counter-based `PhiloxStream`, returned in original point order.
    pub fn simulate_unconditional(
        &self,
        prior_mean: Qty<SampleValue>,
        rng_key: RngKey,
    ) -> Result<Vec<Qty<SampleValue>>, GeostatError> {
        let mu = prior_mean.value();
        if !mu.is_finite() {
            return Err(GeostatError::invalid(
                "vecchia.prior_mean",
                "prior mean must be finite",
            ));
        }
        let mut rng = PhiloxStream::new(rng_key);
        let n = self.len();
        let mut z_ord = vec![0.0_f64; n];
        for (k, col) in self.columns.iter().enumerate() {
            let u1 = rng.next_f64_open01();
            let u2 = rng.next_f64_open01();
            let eps = det::sqrt(-2.0 * det::ln(u1)) * det::cos(2.0 * std::f64::consts::PI * u2);
            let mut pred = 0.0_f64;
            for (&p, w) in col.parents.iter().zip(&col.weights) {
                pred += w.value() * z_ord[p];
            }
            z_ord[k] = pred + det::sqrt(col.cond_variance.value()) * eps;
        }
        let mut out = vec![Qty::new(0.0); n];
        for (k, &orig) in self.order.iter().enumerate() {
            out[orig] = Qty::new(mu + z_ord[k]);
        }
        Ok(out)
    }

    /// Predict Simple Kriging mean and conditional variance at a new `target` conditioning on its
    /// `m` nearest indexed observations in the whitened metric (`O(N + m³)` without index, or
    /// `O(log N + m³)` when paired with [`crate::spatial_index::AnisotropicSpatialIndex`]).
    pub fn predict(
        &self,
        values: &[Qty<SampleValue>],
        prior_mean: Qty<SampleValue>,
        target: [Qty<Length>; 3],
    ) -> Result<(Qty<SampleValue>, Qty<Variance>), GeostatError> {
        let mu = prior_mean.value();
        if !mu.is_finite() {
            return Err(GeostatError::invalid(
                "vecchia.prior_mean",
                "prior mean must be finite",
            ));
        }
        if values.len() != self.len() {
            return Err(GeostatError::invalid(
                "vecchia.values",
                format!("expected {} values, got {}", self.len(), values.len()),
            ));
        }
        for (i, v) in values.iter().enumerate() {
            if !v.value().is_finite() {
                return Err(GeostatError::invalid(
                    format!("vecchia.values[{i}]"),
                    "observation value must be finite",
                ));
            }
        }
        let t_raw = q3(target);
        if t_raw.iter().any(|c| !c.is_finite()) {
            return Err(GeostatError::invalid(
                "vecchia.target",
                "target coordinates must be finite",
            ));
        }
        let t_u = mat_mul_vec(&self.whitening_frame, t_raw);
        let mut dists: Vec<(f64, usize)> = self
            .points_raw
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let u = mat_mul_vec(&self.whitening_frame, p);
                (sq_dist_u(u, t_u), i)
            })
            .collect();
        dists.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let m_eff = self.conditioning_m.min(dists.len());
        let parents: Vec<usize> = dists[..m_eff].iter().map(|&(_, i)| i).collect();

        let sill = self.model.sill_raw();
        let mut c_pp = vec![0.0_f64; m_eff * m_eff];
        let mut c_pt = vec![0.0_f64; m_eff];
        for (i, &pi) in parents.iter().enumerate() {
            c_pt[i] = point_cov(&self.model, sub(self.points_raw[pi], t_raw)) / sill;
            for (j, &pj) in parents.iter().enumerate().take(i + 1) {
                let cov =
                    point_cov(&self.model, sub(self.points_raw[pi], self.points_raw[pj])) / sill;
                c_pp[i * m_eff + j] = cov;
                c_pp[j * m_eff + i] = cov;
            }
        }
        let w = cholesky_solve(&c_pp, &c_pt, m_eff).map_err(|e| GeostatError::NoConvergence {
            detail: format!("vecchia prediction parent covariance singular: {e}"),
        })?;
        let mut pred_delta = 0.0_f64;
        let mut explained = 0.0_f64;
        for (i, &pi) in parents.iter().enumerate() {
            pred_delta += w[i] * (values[pi].value() - mu);
            explained += w[i] * c_pt[i];
        }
        let cond_var = (sill * (1.0 - explained)).max(0.0);
        Ok((Qty::new(mu + pred_delta), Qty::new(cond_var)))
    }

    /// Exact analytical comparison against dense Cholesky `Σ = L Lᵀ` on small control grids
    /// (`N <= MAX_DENSE_AUDIT_N`), computing exact `D_KL(N(0, Σ) ‖ N(0, Σ_V))` and marginal
    /// variance fidelity (`NB-21.1` parity oracle).
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] if `N > MAX_DENSE_AUDIT_N`.
    /// - [`GeostatError::NoConvergence`] (`FMINE-REF-207`) if exact dense `Σ` is not SPD.
    pub fn audit_against_dense_cholesky(&self) -> Result<VecchiaDenseAudit, GeostatError> {
        let n = self.len();
        if n > MAX_DENSE_AUDIT_N {
            return Err(GeostatError::invalid(
                "vecchia.dense_audit",
                format!("N={n} exceeds MAX_DENSE_AUDIT_N ({MAX_DENSE_AUDIT_N})"),
            ));
        }

        // Build exact dense Σ in Vecchia DAG ordering so rows/cols align directly with U.
        let mut sigma = vec![0.0_f64; n * n];
        for i in 0..n {
            let pi = self.points_raw[self.order[i]];
            for j in 0..=i {
                let pj = self.points_raw[self.order[j]];
                let cov = point_cov(&self.model, sub(pi, pj));
                sigma[i * n + j] = cov;
                sigma[j * n + i] = cov;
            }
        }
        let lower_l = dense_cholesky_lower(&sigma, n)?;

        // Dense log|Σ| = 2 Σ_i ln(L_{i,i}).
        let mut dense_log_det = 0.0_f64;
        for i in 0..n {
            dense_log_det += 2.0 * det::ln(lower_l[i * n + i]);
        }

        // Compute tr(Σ_V⁻¹ Σ) = tr(U Uᵀ L Lᵀ) = ‖Uᵀ L‖_F² cleanly in O(N² m).
        // Row k of (Uᵀ L) has entries (Uᵀ L)_{k, j} = Σ_{i ∈ {k} ∪ P(k)} U_{i, k} L_{i, j}
        // (remember L is lower-triangular so L_{i, j} == 0 whenever j > i).
        let mut frob_sq = 0.0_f64;
        for (k, col) in self.columns.iter().enumerate() {
            let u_kk = col.diag_u.value();
            for j in 0..=k {
                let mut acc = u_kk * lower_l[k * n + j];
                for (&p, u_pk) in col.parents.iter().zip(&col.off_diag_u) {
                    if j <= p {
                        acc += u_pk.value() * lower_l[p * n + j];
                    }
                }
                frob_sq += acc * acc;
            }
        }

        let kl = 0.5 * (frob_sq - (n as f64) + self.log_det_sigma_v - dense_log_det);
        let kl_clamped = if kl < 0.0 && kl > -1e-11 { 0.0 } else { kl };

        // Compute Vecchia implied marginal variances diag(Σ_V) via forward substitution of L_V = U⁻ᵀ:
        // Row k of L_V satisfies (L_V)_{k, :} = Σ_{p ∈ P(k)} w_{k,p} (L_V)_{p, :} + √d_k e_kᵀ,
        // and (Σ_V)_{k, k} = ‖(L_V)_{k, :}‖₂².
        let mut l_v = vec![0.0_f64; n * n];
        let sill = self.model.sill_raw();
        let mut max_marginal_var_diff = 0.0_f64;
        for (k, col) in self.columns.iter().enumerate() {
            let sd_k = det::sqrt(col.cond_variance.value());
            l_v[k * n + k] = sd_k;
            for (&p, w) in col.parents.iter().zip(&col.weights) {
                let wv = w.value();
                for j in 0..=p {
                    l_v[k * n + j] += wv * l_v[p * n + j];
                }
            }
            let mut var_k = 0.0_f64;
            for j in 0..=k {
                let val = l_v[k * n + j];
                var_k += val * val;
            }
            let diff = (var_k - sill).abs();
            if diff > max_marginal_var_diff {
                max_marginal_var_diff = diff;
            }
        }

        Ok(VecchiaDenseAudit {
            n_points: n,
            conditioning_m: self.conditioning_m,
            kl_divergence_nats: Qty::new(kl_clamped),
            dense_log_det: Qty::new(dense_log_det),
            vecchia_log_det: Qty::new(self.log_det_sigma_v),
            max_marginal_var_diff: Qty::new(max_marginal_var_diff),
            max_conditioning_residual: Qty::new(self.max_cond_residual),
        })
    }
}

fn dense_cholesky_lower(a: &[f64], n: usize) -> Result<Vec<f64>, GeostatError> {
    let mut l = vec![0.0_f64; n * n];
    for i in 0..n {
        for j in 0..=i {
            let mut sum = a[i * n + j];
            for k in 0..j {
                sum -= l[i * n + k] * l[j * n + k];
            }
            if i == j {
                if !sum.is_finite() || sum <= 1e-15 {
                    return Err(GeostatError::NoConvergence {
                        detail: format!(
                            "dense covariance Cholesky failed at pivot {i} (diag={sum}); matrix is not SPD"
                        ),
                    });
                }
                l[i * n + j] = det::sqrt(sum);
            } else {
                l[i * n + j] = sum / l[j * n + j];
            }
        }
    }
    Ok(l)
}

fn dominant_whitening_frame(model: &Model) -> [[f64; 3]; 3] {
    let mut best_sill = -1.0_f64;
    let mut best_frame = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for s in model.structures() {
        if s.sill.value() > best_sill {
            best_sill = s.sill.value();
            best_frame = frame(&s.rotation, &s.ranges);
        }
    }
    best_frame
}

fn exact_maximin_order(u_coords: &[[f64; 3]]) -> Vec<usize> {
    let n = u_coords.len();
    if n <= 1 {
        return (0..n).collect();
    }
    // Start at point nearest the whitened centroid (deterministic tie-break by index).
    let mut centroid = [0.0_f64; 3];
    for u in u_coords {
        centroid[0] += u[0];
        centroid[1] += u[1];
        centroid[2] += u[2];
    }
    let inv = 1.0 / (n as f64);
    centroid[0] *= inv;
    centroid[1] *= inv;
    centroid[2] *= inv;

    let mut first = 0_usize;
    let mut first_d2 = sq_dist_u(u_coords[0], centroid);
    for (i, &u) in u_coords.iter().enumerate().skip(1) {
        let d2 = sq_dist_u(u, centroid);
        if d2 < first_d2 {
            first_d2 = d2;
            first = i;
        }
    }

    let mut order = Vec::with_capacity(n);
    let mut chosen = vec![false; n];
    let mut min_d2 = vec![f64::INFINITY; n];

    order.push(first);
    chosen[first] = true;
    let mut last_u = u_coords[first];

    for _ in 1..n {
        let mut best_idx = 0_usize;
        let mut best_dist = -1.0_f64;
        for i in 0..n {
            if chosen[i] {
                continue;
            }
            let d2 = sq_dist_u(u_coords[i], last_u);
            if d2 < min_d2[i] {
                min_d2[i] = d2;
            }
            if min_d2[i] > best_dist {
                best_dist = min_d2[i];
                best_idx = i;
            }
        }
        chosen[best_idx] = true;
        order.push(best_idx);
        last_u = u_coords[best_idx];
    }
    order
}

/// `O(N log N)` coarse-to-fine bit-reversed Morton quasi-maximin ordering for large `N`.
fn morton_coarse_to_fine_order(u_coords: &[[f64; 3]]) -> Vec<usize> {
    let mut min_u = [f64::INFINITY; 3];
    let mut max_u = [f64::NEG_INFINITY; 3];
    for u in u_coords {
        for axis in 0..3 {
            if u[axis] < min_u[axis] {
                min_u[axis] = u[axis];
            }
            if u[axis] > max_u[axis] {
                max_u[axis] = u[axis];
            }
        }
    }
    let mut span = [1.0_f64; 3];
    for axis in 0..3 {
        let s = max_u[axis] - min_u[axis];
        if s.is_finite() && s > 0.0 {
            span[axis] = s;
        }
    }
    const MAX_Q: f64 = ((1_u32 << 21) - 1) as f64;
    // Step 1: sort points along the 3D whitened Morton Z-curve to obtain contiguous spatial ranks.
    let mut z_ordered: Vec<(u64, usize)> = u_coords
        .iter()
        .enumerate()
        .map(|(i, u)| {
            let qx = (((u[0] - min_u[0]) / span[0]).clamp(0.0, 1.0) * MAX_Q) as u32;
            let qy = (((u[1] - min_u[1]) / span[1]).clamp(0.0, 1.0) * MAX_Q) as u32;
            let qz = (((u[2] - min_u[2]) / span[2]).clamp(0.0, 1.0) * MAX_Q) as u32;
            (morton_3d(qx, qy, qz), i)
        })
        .collect();
    z_ordered.sort_unstable();
    // Step 2: order by bit-reversed rank `rank.reverse_bits()` (van der Corput sequence over Z-curve
    // ranks) so every prefix spans the full 3D anisotropic domain evenly regardless of grid parity.
    let mut keyed: Vec<(u64, usize)> = z_ordered
        .into_iter()
        .enumerate()
        .map(|(rank, (_, orig_idx))| ((rank as u64).reverse_bits(), orig_idx))
        .collect();
    keyed.sort_unstable();
    keyed.into_iter().map(|(_, i)| i).collect()
}

fn nearest_previous_parents(
    u_coords: &[[f64; 3]],
    order: &[usize],
    k: usize,
    uk: [f64; 3],
    m: usize,
) -> Vec<usize> {
    let mut best: Vec<(f64, usize)> = Vec::with_capacity(m + 1);
    for (p, &orig_p) in order.iter().enumerate().take(k) {
        let d2 = sq_dist_u(u_coords[orig_p], uk);
        if best.len() < m {
            let pos = best
                .binary_search_by(|probe| probe.0.total_cmp(&d2).then_with(|| probe.1.cmp(&p)))
                .unwrap_or_else(|idx| idx);
            best.insert(pos, (d2, p));
        } else if let Some(&(worst_d2, worst_p)) = best.last()
            && d2.total_cmp(&worst_d2).then_with(|| p.cmp(&worst_p)) == std::cmp::Ordering::Less
        {
            best.pop();
            let pos = best
                .binary_search_by(|probe| probe.0.total_cmp(&d2).then_with(|| probe.1.cmp(&p)))
                .unwrap_or_else(|idx| idx);
            best.insert(pos, (d2, p));
        }
    }
    let mut parents: Vec<usize> = best.into_iter().map(|(_, p)| p).collect();
    parents.sort_unstable();
    parents
}

#[inline]
fn point_cov(model: &Model, lag: [f64; 3]) -> f64 {
    if lag == [0.0; 3] {
        model.sill_raw()
    } else {
        model.structured_covariance(lag)
    }
}

#[inline]
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn mat_mul_vec(f: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        f[0][0] * v[0] + f[0][1] * v[1] + f[0][2] * v[2],
        f[1][0] * v[0] + f[1][1] * v[1] + f[1][2] * v[2],
        f[2][0] * v[0] + f[2][1] * v[1] + f[2][2] * v[2],
    ]
}

#[inline]
fn sq_dist_u(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d0 = a[0] - b[0];
    let d1 = a[1] - b[1];
    let d2 = a[2] - b[2];
    d0 * d0 + d1 * d1 + d2 * d2
}
