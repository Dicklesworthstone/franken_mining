//! Thinned marked Cox point process on a 2D SPDE–Matérn($\nu = 1$) GMRF with Laplace / INLA-lite
//! Newton certification (`PO-LODE-4`), NUTS district fallback, spliced lognormal–GPD marks (`GB-05`),
//! Manski partial-identification bounds (`GATE-LODE-P4`), polygon decision queries (`PO-LODE-2`,
//! `PO-LODE-3`, `GB-03`, `GATE-LODE-P6`), and typed Bayesian search updates (`PO-LODE-6`, `GB-02`)
//! (`BD-233`, plan §11.3–§11.9).
//! Determinism: DeterministicPerIsa

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::det;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::rand::{PhiloxStream, RngKey};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_explore::model::{CoverageConfidence, Ingredient};
use fmine_explore::posterior_grid::{
    AbsenceCode as GridAbsenceCode, CovarianceEntry, SearchMode as GridSearchMode,
    SpatialIntensityGrid, TargetPosteriorCell,
};
use fmine_numerics::sparse::direct::{
    DirectOrdering, Inertia, LdltFactor, LdltOptions, SymbolicLdlt,
};
use fmine_units::{Length, Mass, Qty};

use crate::ad::{LogDensity, Real};
use crate::nuts::{NutsConfig, NutsResult, sample_nuts};
use crate::spde::{
    Polygon2D, RegularMesh2D, SpdeParams, apply_q_matrix_free_raw, assemble_q_plus_diag_csr_raw,
    canon_f64_bits, diag_q_exact_raw, dot, half_quadratic_form_q_raw,
    sample_laplace_posterior_pcg_raw, sample_laplace_posterior_with_factor_raw,
    solve_hessian_pcg_raw,
};
use crate::{
    Area, AreaFraction, ContainedMetal, ExpectedCount, GradeValue, Hazard, Intensity, Precision,
    Probability, Scalar, Tolerance,
};

/// Minimum area-weighted fraction of effort at `CoverageConfidence >= Medium` required by
/// `GATE-LODE-P4` before emitting an unguarded absolute probability (§11.10).
pub const GATE_LODE_P4_MIN_DIGITIZED_FRACTION: Qty<AreaFraction> = Qty::new(0.60);

/// Area fraction of unknown-effort (`A4`) ground within a polygon above which Manski bounds are
/// mandatory (§11.5(A)).
pub const MANSKI_UNKNOWN_AREA_THRESHOLD: Qty<AreaFraction> = Qty::new(0.10);

/// Maximum log-intensity exponent permitted in any trial Newton evaluation before line-search
/// backtracking rejects the step (prevents `exp` overflow without clamping the model).
const MAX_SAFE_LOG_INTENSITY: f64 = 500.0;

/// Upper bound on expected deposits per single Monte Carlo draw inside compound Cox mark
/// simulation (guards against runaway exponential draws causing unbounded loops).
const MAX_COMPOUND_COX_EXPECTED_DEPOSITS: f64 = 10_000.0;

/// Partition tag `"COXM"` (`0x434F_584D`) for compound Cox mark Monte Carlo streams.
const COX_MARK_PARTITION: u32 = 0x434F_584D;
/// Partition tag `"COXI"` (`0x434F_5849`) for Laplace-guided importance resampling streams.
const COX_IS_PARTITION: u32 = 0x434F_5849;

// ---------------------------------------------------------------------------
// Numerically stable elementary helpers (BitwisePortable det::* math)
// ---------------------------------------------------------------------------

/// Stable log-logistic $\log \sigma(z) = -\log(1 + e^{-z})$ without overflow.
#[inline]
fn log_sigmoid(z: f64) -> f64 {
    if z >= 0.0 {
        -det::ln(1.0 + det::exp(-z))
    } else {
        z - det::ln(1.0 + det::exp(z))
    }
}

/// Stable detection probability $\pi(H) = 1 - e^{-H}$ for cumulative hazard $H \ge 0$.
///
/// Uses exact 4-term Taylor expansion for small $H < 10^{-5}$ to prevent catastrophic cancellation.
pub fn detection_probability_from_hazard(hazard: Real) -> Result<Qty<Probability>, Refusal> {
    let h = hazard.validate()?.raw();
    if h < 0.0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("cumulative detection hazard must be non-negative, got {h}"),
        ));
    }
    Ok(Qty::new(pi_from_hazard_unchecked(h)))
}

#[inline]
fn pi_from_hazard_unchecked(h: f64) -> f64 {
    if h == 0.0 {
        0.0
    } else if h < 1.0e-5 {
        h * (1.0 - h * (0.5 - h * ((1.0 / 6.0) - h * (1.0 / 24.0))))
    } else {
        1.0 - det::exp(-h)
    }
}

/// Standard normal CDF $\Phi(z) = \frac{1}{2}(1 + \text{erf}(z / \sqrt{2}))$.
#[inline]
fn std_normal_cdf(z: f64) -> f64 {
    0.5 * (1.0 + det::erf(z / det::sqrt(2.0)))
}

// ---------------------------------------------------------------------------
// Mineral-systems noisy-AND prior (§11.4, §11.5(A))
// ---------------------------------------------------------------------------

/// One mineral-systems ingredient proxy layer $p_i(s) = \text{logistic}(z_i(s))$ across all nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct IngredientProxy {
    pub ingredient: Ingredient,
    /// Linear predictor $\gamma_{k,i,\tau}^T z_i(s)$ at each mesh node.
    pub log_odds_per_node: Vec<Qty<Scalar>>,
}

/// Mineral-systems noisy-AND log-intensity prior:
/// $\mu(s) = \alpha + \sum_i \log \text{logistic}(\gamma_i^T z_i(s))$ (§11.4).
///
/// Cover NEVER enters $\mu(s)$: cover enters detection $q_j(\text{cover}, \text{DOI})$ only.
#[derive(Debug, Clone, PartialEq)]
pub struct MineralSystemsPrior {
    /// Baseline log-intensity intercept $\alpha_{k,\tau}$ (per unit area).
    pub baseline_log_intensity: Qty<Scalar>,
    /// Mineral-systems ingredient proxy layers (source, pathway, trap, preservation, ...).
    pub ingredients: Vec<IngredientProxy>,
}

impl MineralSystemsPrior {
    /// Construct a flat constant log-intensity prior with no ingredient layers.
    pub fn constant(baseline_log_intensity: Real) -> Result<Self, Refusal> {
        Ok(Self {
            baseline_log_intensity: baseline_log_intensity.validate()?.get(),
            ingredients: Vec::new(),
        })
    }

    /// Construct a mineral-systems noisy-AND prior with named ingredient layers.
    pub fn with_ingredients(
        baseline_log_intensity: Real,
        ingredients: Vec<IngredientProxy>,
    ) -> Result<Self, Refusal> {
        let base = baseline_log_intensity.validate()?.get();
        Ok(Self {
            baseline_log_intensity: base,
            ingredients,
        })
    }

    pub(crate) fn evaluate_log_offset_raw(&self, n_nodes: usize) -> Result<Vec<f64>, Refusal> {
        let base = self.baseline_log_intensity.value();
        if !base.is_finite() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "baseline_log_intensity must be finite",
            ));
        }
        let mut mu = vec![base; n_nodes];
        let mut seen_ingredients = BTreeSet::new();
        for layer in &self.ingredients {
            if !seen_ingredients.insert(layer.ingredient) {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "duplicate mineral-systems ingredient {:?}",
                        layer.ingredient
                    ),
                ));
            }
            if layer.log_odds_per_node.len() != n_nodes {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "ingredient {:?} has {} nodes, expected {n_nodes}",
                        layer.ingredient,
                        layer.log_odds_per_node.len()
                    ),
                ));
            }
            for (idx, z_qty) in layer.log_odds_per_node.iter().enumerate() {
                let z = z_qty.value();
                if !z.is_finite() {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!(
                            "ingredient {:?} has non-finite log-odds at node {idx}",
                            layer.ingredient
                        ),
                    ));
                }
                mu[idx] += log_sigmoid(z);
            }
        }
        Ok(mu)
    }

    /// Validate dimensions and finite predictors against `n_nodes`, returning the per-node prior
    /// log-intensity offset $\mu_i = \alpha + \sum_m \log p_m(s_i)$.
    pub fn evaluate_log_offset(&self, n_nodes: usize) -> Result<Vec<Qty<Scalar>>, Refusal> {
        Ok(self
            .evaluate_log_offset_raw(n_nodes)?
            .into_iter()
            .map(Qty::new)
            .collect())
    }

    /// Area-weighted limiting ingredient $\arg\min_m \bar{p}_m(A)$ over a polygon's `(node, weight)`
    /// pairs (§11.5(A): "the trap proxy is the binding constraint here").
    #[must_use]
    pub fn limiting_ingredient_in_region(
        &self,
        weights: &[(usize, Qty<Area>)],
    ) -> Option<Ingredient> {
        if self.ingredients.is_empty() || weights.is_empty() {
            return None;
        }
        let mut total_w = 0.0_f64;
        for &(_, w) in weights {
            total_w += w.value();
        }
        if total_w <= 0.0 {
            return None;
        }
        // Aggregate per Ingredient in BTreeMap order for deterministic tie-breaking.
        let mut scores: BTreeMap<Ingredient, f64> = BTreeMap::new();
        for layer in &self.ingredients {
            let mut mean_p = 0.0_f64;
            for &(idx, w) in weights {
                let p = det::exp(log_sigmoid(layer.log_odds_per_node[idx].value()));
                mean_p += w.value() * p;
            }
            mean_p /= total_w;
            scores
                .entry(layer.ingredient)
                .and_modify(|cur| {
                    if mean_p < *cur {
                        *cur = mean_p;
                    }
                })
                .or_insert(mean_p);
        }
        let mut best: Option<(Ingredient, f64)> = None;
        for (ing, score) in scores {
            match best {
                None => best = Some((ing, score)),
                Some((_, best_score)) if score < best_score => best = Some((ing, score)),
                _ => {}
            }
        }
        best.map(|(ing, _)| ing)
    }
}

// ---------------------------------------------------------------------------
// Per-node thinning effort & observation field (§11.3, §11.4, GB-01)
// ---------------------------------------------------------------------------

/// Exploration effort, absence-coverage confidence, and observed thinned deposit count at one mesh
/// node (`BD-233`, plan §11.3–§11.4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeObservation {
    /// Cumulative recorded detection hazard $H_i = \sum_j e_{i,j} q_j(\text{cover}_i, \text{DOI}_j) \ge 0$.
    /// Zero for `A0NotLooked` and `A1LookedInsensitive` (cover thicker than DOI).
    pub cumulative_hazard: Qty<Hazard>,
    /// Digitization confidence for this cell's historical effort (`GATE-LODE-P4`).
    /// `Low` or `Unknown` activates `A4EffortSuspectedUnrecorded` Manski bounds.
    pub coverage: CoverageConfidence,
    /// Era-typical upper detection probability $\pi_{\text{era\_max}} \in [0, 1]$ for suspected
    /// unrecorded effort (`A4`). Must be `0.0` for `High`/`Medium` and strictly in `(0, 1]` for
    /// `Low`/`Unknown`.
    pub manski_era_pi_max: Qty<Probability>,
    /// Count of observed (discovered) deposits attributed to this mesh node.
    pub observed_deposits: u64,
}

impl NodeObservation {
    /// Validate physical/probability bounds without clamping.
    pub fn validate(&self, node_idx: usize) -> Result<(), Refusal> {
        let hazard = self.cumulative_hazard.value();
        let pi_max = self.manski_era_pi_max.value();
        if !hazard.is_finite() || hazard < 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("node {node_idx}: cumulative_hazard must be finite and >= 0, got {hazard}"),
            ));
        }
        if !pi_max.is_finite() || !(0.0..=1.0).contains(&pi_max) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("node {node_idx}: manski_era_pi_max must lie in [0, 1], got {pi_max}"),
            ));
        }
        match self.coverage {
            CoverageConfidence::High | CoverageConfidence::Medium => {
                if pi_max != 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!(
                            "node {node_idx}: manski_era_pi_max must be 0.0 when coverage is {:?}",
                            self.coverage
                        ),
                    ));
                }
            }
            CoverageConfidence::Low | CoverageConfidence::Unknown => {
                if pi_max <= 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::OutsidePhysicalDomain109,
                        format!(
                            "node {node_idx}: A4 coverage {:?} requires manski_era_pi_max in (0, 1]",
                            self.coverage
                        ),
                    ));
                }
            }
        }
        if self.observed_deposits > 0 && hazard == 0.0 && pi_max == 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "node {node_idx}: observed_deposits={} requires positive detection hazard or A4 unrecorded effort",
                    self.observed_deposits
                ),
            ));
        }
        Ok(())
    }

    #[inline]
    pub(crate) fn pi_lower_raw(&self) -> f64 {
        pi_from_hazard_unchecked(self.cumulative_hazard.value())
    }

    #[inline]
    pub(crate) fn pi_upper_raw(&self) -> f64 {
        let pi_lo = self.pi_lower_raw();
        match self.coverage {
            CoverageConfidence::High | CoverageConfidence::Medium => pi_lo,
            CoverageConfidence::Low | CoverageConfidence::Unknown => {
                1.0 - (1.0 - pi_lo) * (1.0 - self.manski_era_pi_max.value())
            }
        }
    }

    /// Lower-bound detection probability from recorded effort alone: $\pi_{\text{lo}} = 1 - e^{-H}$.
    #[must_use]
    pub fn pi_lower(&self) -> Qty<Probability> {
        Qty::new(self.pi_lower_raw())
    }

    /// Upper-bound detection probability admitting suspected unrecorded effort (`A4`):
    /// $\pi_{\text{hi}} = 1 - (1 - \pi_{\text{lo}})(1 - \pi_{\text{era\_max}})$.
    #[must_use]
    pub fn pi_upper(&self) -> Qty<Probability> {
        Qty::new(self.pi_upper_raw())
    }
}

/// Complete specification of a 2D SPDE–GMRF thinned Cox point-process model (`BD-233`, plan §11.4).
#[derive(Debug, Clone, PartialEq)]
pub struct ThinnedCoxModel {
    pub mesh: RegularMesh2D,
    pub spde: SpdeParams,
    pub prior: MineralSystemsPrior,
    /// Per-node observation & thinning records in canonical row-major mesh order (`len == mesh.n_nodes()`).
    pub observations: Vec<NodeObservation>,
}

impl ThinnedCoxModel {
    pub(crate) fn validate_raw(&self) -> Result<Vec<f64>, Refusal> {
        self.mesh.validate()?;
        self.spde.validate()?;
        let n = self.mesh.n_nodes();
        if self.observations.len() != n {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "observations length {} != mesh.n_nodes() {n}",
                    self.observations.len()
                ),
            ));
        }
        let mu = self.prior.evaluate_log_offset_raw(n)?;
        for (idx, obs) in self.observations.iter().enumerate() {
            obs.validate(idx)?;
        }
        Ok(mu)
    }

    /// Validate mesh, SPDE hyperparameters, mineral-systems prior, and per-node observations.
    pub fn validate(&self) -> Result<Vec<Qty<Scalar>>, Refusal> {
        Ok(self.validate_raw()?.into_iter().map(Qty::new).collect())
    }

    /// Area-weighted fraction of mesh domain with effort coverage `>= Medium` (`GATE-LODE-P4`).
    #[must_use]
    pub fn digitized_effort_fraction(&self) -> Qty<AreaFraction> {
        let mut covered = 0.0_f64;
        let mut total = 0.0_f64;
        for iy in 0..self.mesh.ny {
            for ix in 0..self.mesh.nx {
                let idx = self.mesh.node_index(ix, iy);
                let area = self.mesh.node_area_raw(ix, iy);
                total += area;
                if matches!(
                    self.observations[idx].coverage,
                    CoverageConfidence::High | CoverageConfidence::Medium
                ) {
                    covered += area;
                }
            }
        }
        Qty::new(if total == 0.0 { 0.0 } else { covered / total })
    }
}

// ---------------------------------------------------------------------------
// Spliced Lognormal–GPD heavy-tailed marks & economic filter (§11.4, GB-05)
// ---------------------------------------------------------------------------

/// Heavy-tailed spliced lognormal body + Generalized Pareto tail distribution for deposit tonnage
/// (`§11.4`, `GB-05`).
///
/// - For $T \le u$: $\log T \sim \mathcal{N}(\mu, \sigma^2)$ with splice body probability
///   $p_{\text{body}} = \Phi((\ln u - \mu)/\sigma)$.
/// - For $T > u$: $T = u + Y$ with $Y \sim \text{GPD}(\xi, \beta)$, $0 \le \xi < 1$, $\beta > 0$.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplicedLognormalGpd {
    pub mu_log_tonnes: Qty<Scalar>,
    pub sigma_log_tonnes: Qty<Scalar>,
    pub splice_threshold_tonnes: Qty<Mass>,
    pub gpd_xi: Qty<Scalar>,
    pub gpd_beta: Qty<Mass>,
}

impl SplicedLognormalGpd {
    /// Validate and construct a spliced lognormal–GPD tonnage distribution.
    ///
    /// Refuses $\xi \ge 1$ (infinite mean) or non-positive scale/threshold parameters (`FMINE-REF-109`).
    pub fn new(
        mu_log_tonnes: Real,
        sigma_log_tonnes: Real,
        splice_threshold_tonnes: Real,
        gpd_xi: Real,
        gpd_beta: Real,
    ) -> Result<Self, Refusal> {
        let mu = mu_log_tonnes.validate()?.raw();
        let sigma = sigma_log_tonnes.validate()?.raw();
        let u = splice_threshold_tonnes.validate()?.raw();
        let xi = gpd_xi.validate()?.raw();
        let beta = gpd_beta.validate()?.raw();
        if sigma <= 0.0 || u <= 0.0 || beta <= 0.0 || !(0.0..1.0).contains(&xi) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "SplicedLognormalGpd requires sigma>0, threshold>0, beta>0, xi in [0,1); got sigma={sigma}, u={u}, beta={beta}, xi={xi}"
                ),
            ));
        }
        Ok(Self {
            mu_log_tonnes: Qty::new(mu),
            sigma_log_tonnes: Qty::new(sigma),
            splice_threshold_tonnes: Qty::new(u),
            gpd_xi: Qty::new(xi),
            gpd_beta: Qty::new(beta),
        })
    }

    /// Validate an existing [`SplicedLognormalGpd`] (guards against struct-literal bypass of `new`).
    pub fn validate(&self) -> Result<(), Refusal> {
        let mu = self.mu_log_tonnes.value();
        let sigma = self.sigma_log_tonnes.value();
        let u = self.splice_threshold_tonnes.value();
        let xi = self.gpd_xi.value();
        let beta = self.gpd_beta.value();
        if !(mu.is_finite()
            && sigma.is_finite()
            && sigma > 0.0
            && u.is_finite()
            && u > 0.0
            && xi.is_finite()
            && (0.0..1.0).contains(&xi)
            && beta.is_finite()
            && beta > 0.0)
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "SplicedLognormalGpd requires finite mu, sigma>0, threshold>0, beta>0, xi in [0,1); got mu={mu}, sigma={sigma}, u={u}, beta={beta}, xi={xi}"
                ),
            ));
        }
        Ok(())
    }

    #[inline]
    fn body_probability_raw(&self) -> f64 {
        let z = (det::ln(self.splice_threshold_tonnes.value()) - self.mu_log_tonnes.value())
            / self.sigma_log_tonnes.value();
        std_normal_cdf(z)
    }

    /// Probability mass in the lognormal body $T \le u$: $p_{\text{body}} = \Phi((\ln u - \mu)/\sigma)$.
    #[must_use]
    pub fn body_probability(&self) -> Qty<Probability> {
        Qty::new(self.body_probability_raw())
    }

    /// Exact analytical expectation $\mathbb{E}[T]$ combining the exact right-truncated lognormal
    /// body expectation and the exact GPD tail expectation $u + \beta / (1 - \xi)$ (`GB-05`).
    #[must_use]
    pub fn exact_mean_tonnes(&self) -> Qty<Mass> {
        let mu = self.mu_log_tonnes.value();
        let sigma = self.sigma_log_tonnes.value();
        let u = self.splice_threshold_tonnes.value();
        let xi = self.gpd_xi.value();
        let beta = self.gpd_beta.value();
        let z_u = (det::ln(u) - mu) / sigma;
        let p_body = std_normal_cdf(z_u);
        let p_tail = 1.0 - p_body;
        // E[T * 1_{T <= u}] = exp(mu + 0.5 * sigma^2) * Phi(z_u - sigma)
        let body_contrib = det::exp(mu + 0.5 * sigma * sigma) * std_normal_cdf(z_u - sigma);
        let tail_mean = u + beta / (1.0 - xi);
        Qty::new(body_contrib + p_tail * tail_mean)
    }

    /// Exact inverse-CDF evaluation at $q \in (0, 1)$.
    pub fn quantile(&self, q: Real) -> Result<Qty<Mass>, Refusal> {
        self.validate()?;
        let p = q.validate()?.raw();
        if p <= 0.0 || p >= 1.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("quantile probability must lie in (0, 1), got {p}"),
            ));
        }
        let val = self.quantile_unchecked(p);
        if !val.is_finite() || val < 0.0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("SplicedLognormalGpd quantile at p={p} overflowed to {val}"),
            ));
        }
        Ok(Qty::new(val))
    }

    #[inline]
    fn quantile_unchecked(&self, p: f64) -> f64 {
        let mu = self.mu_log_tonnes.value();
        let sigma = self.sigma_log_tonnes.value();
        let u = self.splice_threshold_tonnes.value();
        let xi = self.gpd_xi.value();
        let beta = self.gpd_beta.value();
        let p_body = self.body_probability_raw();
        if p < p_body {
            det::exp(mu + sigma * det::norm_ppf(p))
        } else {
            let tail_mass = (1.0 - p_body).max(1.0e-15);
            let u_tail = ((p - p_body) / tail_mass).clamp(0.0, 1.0 - 1.0e-15);
            if xi < 1.0e-12 {
                u - beta * det::ln(1.0 - u_tail)
            } else {
                // (1 - u_tail)^(-xi) = exp(-xi * ln(1 - u_tail))
                let pow_term = det::exp(-xi * det::ln(1.0 - u_tail));
                u + (beta / xi) * (pow_term - 1.0)
            }
        }
    }
}

/// Deposit mark generative model: spliced lognormal–GPD tonnage, conditional grade given tonnage,
/// uniform depth in `[0, max_depth_m]`, and post-discovery tonnage growth factor (§11.4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradeTonnageMarkModel {
    pub tonnage: SplicedLognormalGpd,
    /// Marginal log-grade mean $\mu_G$.
    pub log_grade_mean: Qty<Scalar>,
    /// Marginal log-grade standard deviation $\sigma_G > 0$.
    pub log_grade_sd: Qty<Scalar>,
    /// Linear correlation $\rho_{GT} \in (-1, 1)$ between $\log G$ and standardized $\log T$.
    pub grade_tonnage_corr: Qty<Scalar>,
    /// Maximum deposit depth $z_{\max} > 0$ (meters).
    pub max_depth_m: Qty<Length>,
    /// Post-discovery tonnage growth factor $\ge 1.0$ (observed = true × growth, §11.4).
    pub post_discovery_growth: Qty<Scalar>,
}

impl GradeTonnageMarkModel {
    /// Validate mark parameters without clamping.
    pub fn validate(&self) -> Result<(), Refusal> {
        self.tonnage.validate()?;
        let lgm = self.log_grade_mean.value();
        let lgs = self.log_grade_sd.value();
        let corr = self.grade_tonnage_corr.value();
        let depth = self.max_depth_m.value();
        let growth = self.post_discovery_growth.value();
        if !(lgm.is_finite()
            && lgs.is_finite()
            && lgs > 0.0
            && corr.is_finite()
            && corr > -1.0
            && corr < 1.0
            && depth.is_finite()
            && depth > 0.0
            && growth.is_finite()
            && growth >= 1.0)
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "GradeTonnageMarkModel parameters out of physical domain",
            ));
        }
        Ok(())
    }
}

/// Versioned economic-mark filter $M_{\text{econ}}(\text{deck})$ (§11.5(A)).
#[derive(Debug, Clone, PartialEq)]
pub struct EconomicMarkFilter {
    pub deck_id: String,
    pub min_contained_metal: Qty<ContainedMetal>,
    pub min_grade: Qty<GradeValue>,
    pub max_depth_m: Qty<Length>,
}

impl EconomicMarkFilter {
    /// Validate economic filter thresholds.
    pub fn validate(&self) -> Result<(), Refusal> {
        let min_m = self.min_contained_metal.value();
        let min_g = self.min_grade.value();
        let max_d = self.max_depth_m.value();
        if self.deck_id.trim().is_empty()
            || !min_m.is_finite()
            || min_m < 0.0
            || !min_g.is_finite()
            || min_g < 0.0
            || !max_d.is_finite()
            || max_d <= 0.0
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "EconomicMarkFilter requires non-empty deck_id, finite non-negative thresholds, max_depth_m > 0",
            ));
        }
        Ok(())
    }
}

/// Explicit Tier-One size definition (issuer vs industry definitions MUST NEVER be mixed; R6 §1.3).
#[derive(Debug, Clone, PartialEq)]
pub struct TierOneDefinition {
    pub definition_id: String,
    pub min_contained_metal: Qty<ContainedMetal>,
}

impl TierOneDefinition {
    /// Validate Tier-One threshold and explicit definition identifier.
    pub fn validate(&self) -> Result<(), Refusal> {
        let min_m = self.min_contained_metal.value();
        if self.definition_id.trim().is_empty() || !min_m.is_finite() || min_m <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "TierOneDefinition requires non-empty definition_id and min_contained_metal > 0",
            ));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Laplace / INLA-lite Newton solver & LaplaceCertificate (PO-LODE-4, GATE-LODE-P6)
// ---------------------------------------------------------------------------

/// Linear solver backend for Newton steps on $H(w) = Q + \text{diag}(a \odot \pi \odot e^{\mu+w})$.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaplaceBackend {
    /// Supernodal multifrontal AMD LDLᵀ (`fmine_numerics::sparse::direct::SymbolicLdlt`) with
    /// symbolic reuse across Newton iterations and exact Sylvester inertia (`PO-LODE-4`).
    DirectLdlt,
    /// Matrix-free Jacobi-preconditioned Conjugate Gradient in $O(N)$ memory (`GATE-LODE-P6` scale
    /// up to $10^6+$ nodes).
    MatrixFreePcg,
}

impl LaplaceBackend {
    #[must_use]
    const fn tag(self) -> u8 {
        match self {
            Self::DirectLdlt => 1,
            Self::MatrixFreePcg => 2,
        }
    }
}

/// Solver parameters for the SPDE–Cox Laplace mode finder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaplaceConfig {
    pub backend: LaplaceBackend,
    pub grad_inf_tol: Qty<Tolerance>,
    pub max_newton_iters: usize,
    pub max_line_search_steps: usize,
    pub pcg_rel_tol: Qty<Tolerance>,
    pub pcg_max_iters: usize,
}

impl Default for LaplaceConfig {
    fn default() -> Self {
        Self {
            backend: LaplaceBackend::DirectLdlt,
            grad_inf_tol: Qty::new(1.0e-8),
            max_newton_iters: 50,
            max_line_search_steps: 40,
            pcg_rel_tol: Qty::new(1.0e-9),
            pcg_max_iters: 2000,
        }
    }
}

impl LaplaceConfig {
    /// Preset for large-scale 2D grids (up to $10^6$ nodes, `GATE-LODE-P6`) using matrix-free PCG.
    #[must_use]
    pub fn matrix_free_large_scale() -> Self {
        Self {
            backend: LaplaceBackend::MatrixFreePcg,
            grad_inf_tol: Qty::new(1.0e-6),
            max_newton_iters: 30,
            max_line_search_steps: 40,
            pcg_rel_tol: Qty::new(1.0e-7),
            pcg_max_iters: 1500,
        }
    }

    /// Validate solver tolerances and iteration limits.
    pub fn validate(&self) -> Result<(), Refusal> {
        let gtol = self.grad_inf_tol.value();
        let ptol = self.pcg_rel_tol.value();
        if !(gtol.is_finite()
            && gtol > 0.0
            && self.max_newton_iters > 0
            && self.max_line_search_steps > 0
            && ptol.is_finite()
            && ptol > 0.0
            && self.pcg_max_iters > 0)
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "invalid LaplaceConfig tolerances or iteration limits",
            ));
        }
        Ok(())
    }
}

/// Certification record emitted by every SPDE–Cox Laplace fit (`PO-LODE-4`, plan §11.10).
///
/// Records `‖∇‖∞ < tol`, Sylvester inertia `(positive, negative)` when `DirectLdlt` is used,
/// the exact analytic SPD spectral lower bound $\lambda_{\min}(H) \ge \tau^2 \kappa^4 \min_i a_i$,
/// and a canonical `LPCE` v1 BLAKE3 digest.
#[derive(Debug, Clone, PartialEq)]
pub struct LaplaceCertificate {
    pub n_nodes: usize,
    pub iterations: usize,
    pub grad_inf_norm: Qty<Scalar>,
    pub log_posterior_at_mode: Qty<Scalar>,
    pub newton_step_inf_norm: Qty<Scalar>,
    /// Exact Sylvester inertia `(positive, negative)` of $H(w^*)$ under `DirectLdlt`.
    pub ldlt_inertia: Option<(usize, usize)>,
    /// True iff `DirectLdlt` certified `(positive == n_nodes, negative == 0)` OR `MatrixFreePcg`
    /// certified `min_spectral_lower_bound > 0` with strictly positive CG curvatures.
    pub all_pivots_positive: bool,
    pub min_spectral_lower_bound: Qty<Precision>,
    pub backend: LaplaceBackend,
    pub converged: bool,
    pub certificate_digest: Digest32,
}

impl LaplaceCertificate {
    /// Fail-closed `PO-LODE-4` check refusing any uncertified or non-SPD Laplace fit (`FMINE-REF-207`).
    pub fn require_certified(&self, grad_tol: Real) -> Result<(), Refusal> {
        let tol = grad_tol.validate()?.raw();
        let g_inf = self.grad_inf_norm.value();
        if !self.converged || !self.all_pivots_positive || !g_inf.is_finite() || g_inf >= tol {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "PO-LODE-4 LaplaceCertificate failed: converged={}, all_pivots_positive={}, grad_inf={g_inf:.3e} (tol={tol:.3e})",
                    self.converged, self.all_pivots_positive
                ),
            ));
        }
        if let Some((pos, neg)) = self.ldlt_inertia
            && (pos != self.n_nodes || neg != 0)
        {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "PO-LODE-4 LDLT inertia ({pos}, {neg}) is not strictly positive definite for n={}",
                    self.n_nodes
                ),
            ));
        }
        Ok(())
    }
}

/// Fitted SPDE–GMRF thinned Cox Laplace posterior with retained Hessian factor/preconditioner for
/// exact Perturb-and-Map posterior sampling and fast polygon queries (`BD-233`).
#[derive(Debug, Clone)]
pub struct CoxLaplaceFit {
    pub mesh: RegularMesh2D,
    pub spde: SpdeParams,
    pub prior: MineralSystemsPrior,
    pub prior_offset: Vec<Qty<Scalar>>,
    pub pi_lo: Vec<Qty<Probability>>,
    pub pi_hi: Vec<Qty<Probability>>,
    pub coverage: Vec<CoverageConfidence>,
    pub observed_deposits: Vec<u64>,
    /// Unique global maximum a posteriori latent field $w^*$.
    pub mode_w: Vec<Qty<Scalar>>,
    /// Poisson Hessian diagonal $d_i = a_i \pi_i \exp(\mu_i + w^*_i) \ge 0$ at mode.
    pub hessian_diag_add: Vec<Qty<Precision>>,
    pub digitized_effort_fraction: Qty<AreaFraction>,
    pub certificate: LaplaceCertificate,
    h_factor: Option<LdltFactor>,
    q_diag: Option<Vec<f64>>,
    pcg_rel_tol: f64,
    pcg_max_iters: usize,
}

impl CoxLaplaceFit {
    fn sample_latent_posterior_raw(
        &self,
        mode_raw: &[f64],
        diag_raw: &[f64],
        seed_root: u64,
        realization: u64,
    ) -> Result<Vec<f64>, Refusal> {
        if let Some(fac) = &self.h_factor {
            sample_laplace_posterior_with_factor_raw(
                &self.mesh,
                &self.spde,
                mode_raw,
                diag_raw,
                fac,
                seed_root,
                realization,
            )
        } else if let Some(qd) = &self.q_diag {
            sample_laplace_posterior_pcg_raw(
                &self.mesh,
                &self.spde,
                mode_raw,
                diag_raw,
                qd,
                seed_root,
                realization,
                Real::new(Qty::new(self.pcg_rel_tol)),
                self.pcg_max_iters,
            )
        } else {
            Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "CoxLaplaceFit missing both direct LDLT factor and PCG diagonal preconditioner",
            ))
        }
    }

    /// Draw one posterior latent-field realization $w \sim \mathcal{N}(w^*, H(w^*)^{-1})$ via exact
    /// Papandreou–Yuille Perturb-and-Map reusing the retained Hessian factor (or matrix-free PCG).
    pub fn sample_latent_posterior(
        &self,
        seed_root: u64,
        realization: u64,
    ) -> Result<Vec<Qty<Scalar>>, Refusal> {
        let mode_raw: Vec<f64> = self.mode_w.iter().map(|v| v.value()).collect();
        let diag_raw: Vec<f64> = self.hessian_diag_add.iter().map(|v| v.value()).collect();
        let draw =
            self.sample_latent_posterior_raw(&mode_raw, &diag_raw, seed_root, realization)?;
        Ok(draw.into_iter().map(Qty::new).collect())
    }

    /// Evaluate the exact unnormalized SPDE–Cox log-posterior $\ell_{\text{post}}(w)$ at latent
    /// field `w`.
    pub fn log_posterior_at(&self, w: &[Qty<Scalar>]) -> Result<Qty<Scalar>, Refusal> {
        let n = self.mesh.n_nodes();
        if w.len() != n {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("log_posterior_at expected length {n}, got {}", w.len()),
            ));
        }
        let areas = self.mesh.lump_mass_diag_raw();
        let mu_raw: Vec<f64> = self.prior_offset.iter().map(|v| v.value()).collect();
        let pi_raw: Vec<f64> = self.pi_lo.iter().map(|v| v.value()).collect();
        let w_raw: Vec<f64> = w.iter().map(|v| v.value()).collect();
        let mut tmp = vec![0.0_f64; n];
        let lp = eval_cox_log_posterior(
            &self.mesh,
            &self.spde,
            &areas,
            &mu_raw,
            &pi_raw,
            &self.observed_deposits,
            &w_raw,
            &mut tmp,
            None,
            None,
            None,
        )?;
        Ok(Qty::new(lp))
    }

    /// Draw `n_draws` exact importance-corrected posterior latent fields from `n_proposals`
    /// Perturb-and-Map Laplace Gaussian proposals (`BD-233`, `BD-234`), returning
    /// `(draws, kish_ess_ratio)` where `kish_ess_ratio = ESS / n_proposals in (0, 1]`.
    ///
    /// Exact log importance weight cancels the Gaussian quadratic term identically:
    /// $\log \omega_m = \ell_{\text{post}}(w^{(m)}) + \frac{1}{2}(w^{(m)} - w^*)^T H(w^*)(w^{(m)} - w^*)$.
    #[allow(clippy::type_complexity)]
    pub fn sample_importance_weighted_posterior(
        &self,
        n_proposals: usize,
        n_draws: usize,
        seed_root: u64,
    ) -> Result<(Vec<Vec<Qty<Scalar>>>, Qty<Scalar>), Refusal> {
        if n_proposals == 0 || n_draws == 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "sample_importance_weighted_posterior requires n_proposals >= 1 and n_draws >= 1",
            ));
        }
        let n = self.mesh.n_nodes();
        let areas = self.mesh.lump_mass_diag_raw();
        let mu_raw: Vec<f64> = self.prior_offset.iter().map(|v| v.value()).collect();
        let pi_raw: Vec<f64> = self.pi_lo.iter().map(|v| v.value()).collect();
        let mode_raw: Vec<f64> = self.mode_w.iter().map(|v| v.value()).collect();
        let diag_raw: Vec<f64> = self.hessian_diag_add.iter().map(|v| v.value()).collect();
        let mut tmp = vec![0.0_f64; n];
        let mut diff = vec![0.0_f64; n];
        let mut proposals = Vec::with_capacity(n_proposals);
        let mut log_weights = Vec::with_capacity(n_proposals);
        let mut max_lw = f64::NEG_INFINITY;

        for m in 0..n_proposals {
            let w_m =
                self.sample_latent_posterior_raw(&mode_raw, &diag_raw, seed_root, m as u64)?;
            let lp_target = eval_cox_log_posterior(
                &self.mesh,
                &self.spde,
                &areas,
                &mu_raw,
                &pi_raw,
                &self.observed_deposits,
                &w_m,
                &mut tmp,
                None,
                None,
                None,
            )?;
            for i in 0..n {
                diff[i] = w_m[i] - mode_raw[i];
            }
            let quad_q = half_quadratic_form_q_raw(&self.mesh, &self.spde, &diff, &mut tmp)?;
            let mut quad_d = 0.0_f64;
            for i in 0..n {
                quad_d += 0.5 * diag_raw[i] * diff[i] * diff[i];
            }
            let lw = lp_target + quad_q + quad_d;
            if !lw.is_finite() {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("importance weight became non-finite at proposal {m}"),
                ));
            }
            if lw > max_lw {
                max_lw = lw;
            }
            proposals.push(w_m);
            log_weights.push(lw);
        }

        let mut weights = Vec::with_capacity(n_proposals);
        let mut sum_w = 0.0_f64;
        for &lw in &log_weights {
            let w = det::exp(lw - max_lw);
            weights.push(w);
            sum_w += w;
        }
        if !sum_w.is_finite() || sum_w <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "importance weights normalization failed",
            ));
        }
        let mut sum_sq = 0.0_f64;
        for w in &mut weights {
            *w /= sum_w;
            sum_sq += (*w) * (*w);
        }
        let ess = 1.0 / sum_sq;
        let ess_ratio = ess / (n_proposals as f64);

        // Deterministic systematic resampling on keyed PhiloxStream.
        let mut rng = PhiloxStream::new(RngKey {
            seed_root,
            partition: COX_IS_PARTITION,
            domain: 0,
            var_group: 0,
            realization: 0,
            brick: 0,
        });
        let u0 = ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
        let step = 1.0 / (n_draws as f64);
        let mut out = Vec::with_capacity(n_draws);
        let mut cdf = weights[0];
        let mut idx = 0usize;
        for k in 0..n_draws {
            let threshold = (u0 + (k as f64)) * step;
            while threshold > cdf && idx + 1 < n_proposals {
                idx += 1;
                cdf += weights[idx];
            }
            out.push(proposals[idx].iter().copied().map(Qty::new).collect());
        }
        Ok((out, Qty::new(ess_ratio)))
    }

    /// Per-node mode intensity $\lambda^*(s_i) = \exp(\mu_i + w^*_i)$.
    #[must_use]
    pub fn mode_intensity(&self) -> Vec<Qty<Intensity>> {
        self.prior_offset
            .iter()
            .zip(self.mode_w.iter())
            .map(|(m, w)| Qty::new(det::exp(m.value() + w.value())))
            .collect()
    }

    /// Per-node undiscovered mode intensity $\lambda_{\text{undisc}}^*(s_i) = \lambda^*(s_i)(1 - \pi_{\text{lo}, i})$.
    #[must_use]
    pub fn mode_undiscovered_intensity(&self) -> Vec<Qty<Intensity>> {
        self.prior_offset
            .iter()
            .zip(self.mode_w.iter())
            .zip(self.pi_lo.iter())
            .map(|((m, w), pi)| Qty::new(det::exp(m.value() + w.value()) * (1.0 - pi.value())))
            .collect()
    }

    /// Export this certified SPDE–Cox Laplace posterior into a Layer-`K1` [`SpatialIntensityGrid`]
    /// for downstream sequential POMDP VOI optimization in `fmine-prospect` with zero `E -> E`
    /// dependency (`NB-23.4`, `bd-s7mp.4`, `L-1`).
    ///
    /// - Enforces `PO-LODE-4` (`LaplaceCertificate::require_certified`, `FMINE-REF-207`).
    /// - When `DirectLdlt` was retained and `n_nodes <= 64`, extracts the exact dense inverse
    ///   Laplace Hessian columns `H^{-1} e_j` for exact posterior variances and symmetric
    ///   off-diagonal covariances. For larger grids or matrix-free PCG, emits the exact diagonal
    ///   precision lower-bound variance `1 / (Q_{ii} + d_i)`.
    pub fn to_posterior_grid(
        &self,
        grid_id: &str,
        search_mode: GridSearchMode,
    ) -> Result<SpatialIntensityGrid, Refusal> {
        self.certificate
            .require_certified(Real::new(Qty::new(1.0e-4)))?;
        let n = self.mesh.n_nodes();
        if n == 0
            || self.prior_offset.len() != n
            || self.mode_w.len() != n
            || self.pi_lo.len() != n
            || self.pi_hi.len() != n
            || self.coverage.len() != n
            || self.observed_deposits.len() != n
            || self.hessian_diag_add.len() != n
        {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "CoxLaplaceFit internal node vectors have inconsistent lengths",
            ));
        }

        // Compute Laplace posterior variance diagonal and (for small DirectLdlt grids) exact off-diagonals.
        let mut diag_vars = vec![0.0_f64; n];
        let mut off_diag = Vec::new();
        if let Some(fac) = &self.h_factor
            && n <= 64
        {
            let mut cols = Vec::with_capacity(n);
            let mut rhs = vec![0.0_f64; n];
            for j in 0..n {
                rhs[j] = 1.0;
                let col = fac.solve(&rhs).map_err(|e| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("LDLT inverse-Hessian column {j} solve failed: {e}"),
                    )
                })?;
                rhs[j] = 0.0;
                if col.len() != n || !col[j].is_finite() || col[j] <= 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!(
                            "non-positive or non-finite Laplace posterior variance at node {j}"
                        ),
                    ));
                }
                diag_vars[j] = col[j];
                cols.push(col);
            }
            for a in 0..n {
                for b in (a + 1)..n {
                    let sym = 0.5 * (cols[a][b] + cols[b][a]);
                    if !sym.is_finite() {
                        return Err(Refusal::new(
                            RefusalCode::NumericalCertificateFailed207,
                            format!("non-finite Laplace posterior covariance ({a}, {b})"),
                        ));
                    }
                    if sym.abs() > 1.0e-12 {
                        off_diag.push(CovarianceEntry {
                            cell_a: a,
                            cell_b: b,
                            cov_log_intensity: Qty::new(sym),
                        });
                    }
                }
            }
        } else {
            let q_diag = match &self.q_diag {
                Some(qd) if qd.len() == n => qd.clone(),
                _ => diag_q_exact_raw(&self.mesh, &self.spde),
            };
            for i in 0..n {
                let h_ii = q_diag[i] + self.hessian_diag_add[i].value();
                if !h_ii.is_finite() || h_ii <= 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("non-positive Hessian diagonal {h_ii} at node {i}"),
                    ));
                }
                diag_vars[i] = 1.0 / h_ii;
            }
        }

        let ox = self.mesh.origin_x.value();
        let oy = self.mesh.origin_y.value();
        let hx = self.mesh.hx.value();
        let hy = self.mesh.hy.value();
        let mut expected_counts = vec![0.0_f64; n];
        let mut sum_expected = 0.0_f64;
        for iy in 0..self.mesh.ny {
            for ix in 0..self.mesh.nx {
                let idx = self.mesh.node_index(ix, iy);
                let area = self.mesh.node_area_raw(ix, iy);
                let eta = self.prior_offset[idx].value() + self.mode_w[idx].value();
                let pi_lo = self.pi_lo[idx].value();
                let e_undisc = area * (1.0 - pi_lo) * det::exp(eta);
                if !e_undisc.is_finite() || e_undisc < 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("invalid expected undiscovered count {e_undisc} at node {idx}"),
                    ));
                }
                expected_counts[idx] = e_undisc;
                sum_expected += e_undisc;
            }
        }

        let mut cells = Vec::with_capacity(n);
        for iy in 0..self.mesh.ny {
            for ix in 0..self.mesh.nx {
                let idx = self.mesh.node_index(ix, iy);
                let area = self.mesh.node_area_raw(ix, iy);
                let eta = self.prior_offset[idx].value() + self.mode_w[idx].value();
                let pi_lo = self.pi_lo[idx].value();
                let pi_hi = self.pi_hi[idx].value();
                let e_undisc = expected_counts[idx];
                let prior_prob = match search_mode {
                    GridSearchMode::CoxRegional => pi_from_hazard_unchecked(e_undisc),
                    GridSearchMode::SingleTarget => {
                        if sum_expected > 0.0 {
                            e_undisc / sum_expected
                        } else {
                            0.0
                        }
                    }
                };
                // Canonical §11.3 precedence (matching `fmine_explore::absence::assess_site`):
                // an observed occurrence (`A3`) always takes precedence over `A4` unrecorded-effort suspicion.
                let absence_class = if self.observed_deposits[idx] > 0 {
                    GridAbsenceCode::A3FoundSubEconomic
                } else {
                    match self.coverage[idx] {
                        CoverageConfidence::Low | CoverageConfidence::Unknown => {
                            GridAbsenceCode::A4EffortSuspectedUnrecorded
                        }
                        CoverageConfidence::High | CoverageConfidence::Medium => {
                            if pi_lo > 0.0 {
                                GridAbsenceCode::A2LookedSensitiveNothing
                            } else {
                                GridAbsenceCode::A0NotLooked
                            }
                        }
                    }
                };
                cells.push(TargetPosteriorCell {
                    target_id: format!("cell-{ix}-{iy}"),
                    cell_index: idx,
                    x_m: Qty::new(ox + (ix as f64) * hx),
                    y_m: Qty::new(oy + (iy as f64) * hy),
                    cell_area_m2: Qty::new(area),
                    mode_log_intensity: Qty::new(eta),
                    expected_undiscovered_count: Qty::new(e_undisc),
                    prior_presence_prob: Qty::new(prior_prob),
                    laplace_log_intensity_var: Qty::new(diag_vars[idx]),
                    absence_class,
                    manski_pi_lo: Qty::new(pi_lo),
                    manski_pi_hi: Qty::new(pi_hi),
                    observed_deposits: self.observed_deposits[idx],
                });
            }
        }

        let grid = SpatialIntensityGrid {
            grid_id: grid_id.to_string(),
            crs: self.mesh.crs,
            search_mode,
            digitized_effort_fraction: Qty::new(self.digitized_effort_fraction.value()),
            source_certificate_digest: self.certificate.certificate_digest,
            evidence_class: EvidenceClass::ModelledUncalibrated,
            cells,
            off_diagonal_covariances: off_diag,
        };
        grid.validate()?;
        Ok(grid)
    }
}

/// Evaluate the strictly concave SPDE–Cox log-posterior $\ell_{\text{post}}(w)$ and optionally its
/// gradient $\nabla \ell_{\text{post}}(w)$ and Poisson Hessian diagonal $d_i$.
#[allow(clippy::too_many_arguments)]
fn eval_cox_log_posterior(
    mesh: &RegularMesh2D,
    spde: &SpdeParams,
    areas: &[f64],
    mu: &[f64],
    pi: &[f64],
    y: &[u64],
    w: &[f64],
    tmp: &mut [f64],
    qw_out: Option<&mut [f64]>,
    grad_out: Option<&mut [f64]>,
    mut diag_out: Option<&mut [f64]>,
) -> Result<f64, Refusal> {
    let n = mesh.n_nodes();
    let mut lik = 0.0_f64;
    for i in 0..n {
        let eta = mu[i] + w[i];
        if !eta.is_finite() || eta > MAX_SAFE_LOG_INTENSITY {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("log-intensity eta[{i}]={eta} exceeded safe domain"),
            ));
        }
        let lam = det::exp(eta);
        let rate = areas[i] * pi[i] * lam;
        lik += (y[i] as f64) * eta - rate;
        if let Some(diag) = diag_out.as_deref_mut() {
            diag[i] = rate;
        }
    }
    let quad = half_quadratic_form_q_raw(mesh, spde, w, tmp)?;
    let obj = lik - quad;
    if !obj.is_finite() {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "SPDE–Cox log-posterior became non-finite",
        ));
    }
    if let (Some(qw), Some(grad), Some(diag)) = (qw_out, grad_out, diag_out.as_deref()) {
        apply_q_matrix_free_raw(mesh, spde, w, tmp, qw)?;
        for i in 0..n {
            grad[i] = (y[i] as f64) - diag[i] - qw[i];
        }
    }
    Ok(obj)
}

fn inf_norm(v: &[f64]) -> f64 {
    let mut m = 0.0_f64;
    for &x in v {
        let a = x.abs();
        if a > m {
            m = a;
        }
    }
    m
}

/// Fit the unique global Laplace mode of a 2D SPDE–GMRF thinned Cox process using damped Newton
/// with Armijo backtracking line search (`PO-LODE-4`, `GATE-LODE-P6`).
///
/// - Under `LaplaceBackend::DirectLdlt`: runs [`SymbolicLdlt::analyze`] once with `DirectOrdering::Amd`,
///   reuses the symbolic factorization across every Newton step, and certifies strict positive
///   definiteness via Sylvester [`Inertia`].
/// - Under `LaplaceBackend::MatrixFreePcg`: runs matrix-free Jacobi-PCG in $O(N)$ memory, enabling
///   $10^6$-node 2D Laplace fits (`GATE-LODE-P6`).
pub fn fit_cox_laplace(
    model: &ThinnedCoxModel,
    config: &LaplaceConfig,
) -> Result<CoxLaplaceFit, Refusal> {
    config.validate()?;
    let grad_inf_tol = config.grad_inf_tol.value();
    let pcg_rel_tol = config.pcg_rel_tol.value();
    let mu = model.validate_raw()?;
    let n = model.mesh.n_nodes();
    let areas = model.mesh.lump_mass_diag_raw();
    let mut pi_lo = Vec::with_capacity(n);
    let mut pi_hi = Vec::with_capacity(n);
    let mut coverage = Vec::with_capacity(n);
    let mut y = Vec::with_capacity(n);
    for obs in &model.observations {
        pi_lo.push(obs.pi_lower_raw());
        pi_hi.push(obs.pi_upper_raw());
        coverage.push(obs.coverage);
        y.push(obs.observed_deposits);
    }
    let digitized_effort_fraction = model.digitized_effort_fraction();
    let min_spectral_lb = model.spde.spectral_lower_bound(&model.mesh).value();

    // Precompute symbolic LDLT pattern (once) or exact Q diagonal (once).
    let symbolic_ldlt = match config.backend {
        LaplaceBackend::DirectLdlt => {
            let q_csr = assemble_q_plus_diag_csr_raw(&model.mesh, &model.spde, None)?;
            Some(
                SymbolicLdlt::analyze(&q_csr, DirectOrdering::Amd).map_err(|e| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("SPDE Hessian symbolic LDLT failed: {e}"),
                    )
                })?,
            )
        }
        LaplaceBackend::MatrixFreePcg => None,
    };
    let q_diag = match config.backend {
        LaplaceBackend::DirectLdlt => None,
        LaplaceBackend::MatrixFreePcg => Some(diag_q_exact_raw(&model.mesh, &model.spde)),
    };

    let mut w = vec![0.0_f64; n];
    let mut w_trial = vec![0.0_f64; n];
    let mut tmp = vec![0.0_f64; n];
    let mut qw = vec![0.0_f64; n];
    let mut grad = vec![0.0_f64; n];
    let mut diag = vec![0.0_f64; n];
    let mut grad_trial = vec![0.0_f64; n];
    let mut diag_trial = vec![0.0_f64; n];

    let mut obj = eval_cox_log_posterior(
        &model.mesh,
        &model.spde,
        &areas,
        &mu,
        &pi_lo,
        &y,
        &w,
        &mut tmp,
        Some(&mut qw),
        Some(&mut grad),
        Some(&mut diag),
    )?;
    let mut g_inf = inf_norm(&grad);
    let mut step_inf = 0.0_f64;
    let mut iters_taken = 0usize;
    let mut final_factor: Option<LdltFactor> = None;

    for iter in 0..=config.max_newton_iters {
        // Factor or prepare solve at current iterate.
        if g_inf < grad_inf_tol {
            iters_taken = iter;
            if let Some(sym) = &symbolic_ldlt {
                let h_csr = assemble_q_plus_diag_csr_raw(&model.mesh, &model.spde, Some(&diag))?;
                let fac = sym.factor(&h_csr, &LdltOptions::default()).map_err(|e| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("SPDE Hessian final LDLT failed: {e}"),
                    )
                })?;
                if fac.inertia()
                    != (Inertia {
                        positive: n,
                        negative: 0,
                    })
                {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!(
                            "PO-LODE-4 violated: Hessian LDLT inertia {:?} != ({n}, 0)",
                            fac.inertia()
                        ),
                    ));
                }
                final_factor = Some(fac);
            }
            break;
        }
        if iter == config.max_newton_iters {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "SPDE–Cox Newton failed to converge in {} iterations (grad_inf={g_inf:.3e} >= tol={grad_inf_tol:.3e})",
                    config.max_newton_iters
                ),
            ));
        }

        let delta = match config.backend {
            LaplaceBackend::DirectLdlt => {
                let sym = symbolic_ldlt.as_ref().ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "missing symbolic LDLT",
                    )
                })?;
                let h_csr = assemble_q_plus_diag_csr_raw(&model.mesh, &model.spde, Some(&diag))?;
                let fac = sym.factor(&h_csr, &LdltOptions::default()).map_err(|e| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("SPDE Hessian LDLT failed at Newton iter {iter}: {e}"),
                    )
                })?;
                if fac.inertia()
                    != (Inertia {
                        positive: n,
                        negative: 0,
                    })
                {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!(
                            "PO-LODE-4 violated at Newton iter {iter}: inertia {:?}",
                            fac.inertia()
                        ),
                    ));
                }
                fac.solve(&grad).map_err(|e| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("SPDE Hessian LDLT solve failed at Newton iter {iter}: {e}"),
                    )
                })?
            }
            LaplaceBackend::MatrixFreePcg => {
                let qd = q_diag.as_ref().ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "missing PCG diagonal",
                    )
                })?;
                // Eisenstat–Walker forcing bounded below by config.pcg_rel_tol so early Newton steps
                // do not over-solve while final steps achieve full quadratic accuracy.
                let forcing = (0.1 * g_inf).clamp(pcg_rel_tol, 1.0e-3);
                let (sol, _) = solve_hessian_pcg_raw(
                    &model.mesh,
                    &model.spde,
                    &diag,
                    qd,
                    &grad,
                    Real::new(Qty::new(forcing)),
                    config.pcg_max_iters,
                )?;
                sol
            }
        };

        let slope = dot(&grad, &delta);
        if !slope.is_finite() || slope <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("Newton direction not ascending at iter {iter}: g^T d = {slope}"),
            ));
        }

        // Backtracking Armijo line search on strictly concave log-posterior, with near-mode
        // gradient-reduction acceptance when the expected objective gain lies below f64 ULP noise
        // (~32 * eps * (1 + |obj|)), preventing floating-point rounding stalls near sqrt(eps).
        const ARMIJO_C1: f64 = 1.0e-4;
        let obj_ulp_band = 32.0 * f64::EPSILON * (1.0 + obj.abs());
        let mut alpha = 1.0_f64;
        let mut accepted = false;
        let mut new_obj = obj;
        for _ in 0..config.max_line_search_steps {
            for i in 0..n {
                w_trial[i] = w[i] + alpha * delta[i];
            }
            if alpha * slope <= obj_ulp_band {
                if let Ok(trial_obj) = eval_cox_log_posterior(
                    &model.mesh,
                    &model.spde,
                    &areas,
                    &mu,
                    &pi_lo,
                    &y,
                    &w_trial,
                    &mut tmp,
                    Some(&mut qw),
                    Some(&mut grad_trial),
                    Some(&mut diag_trial),
                ) && trial_obj >= obj - obj_ulp_band
                    && inf_norm(&grad_trial) < g_inf
                {
                    new_obj = trial_obj;
                    accepted = true;
                    break;
                }
            } else if let Ok(trial_obj) = eval_cox_log_posterior(
                &model.mesh,
                &model.spde,
                &areas,
                &mu,
                &pi_lo,
                &y,
                &w_trial,
                &mut tmp,
                None,
                None,
                None,
            ) && trial_obj >= obj + ARMIJO_C1 * alpha * slope
            {
                new_obj = trial_obj;
                accepted = true;
                break;
            }
            alpha *= 0.5;
        }
        if !accepted {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "Armijo line search failed at Newton iter {iter} (grad_inf={g_inf:.3e}, slope={slope:.3e})"
                ),
            ));
        }
        w.copy_from_slice(&w_trial);
        step_inf = alpha * inf_norm(&delta);
        obj = eval_cox_log_posterior(
            &model.mesh,
            &model.spde,
            &areas,
            &mu,
            &pi_lo,
            &y,
            &w,
            &mut tmp,
            Some(&mut qw),
            Some(&mut grad),
            Some(&mut diag),
        )?;
        debug_assert!(new_obj.is_finite());
        g_inf = inf_norm(&grad);
    }

    let ldlt_inertia = final_factor
        .as_ref()
        .map(|f| (f.inertia().positive, f.inertia().negative));
    let all_pivots_positive = match ldlt_inertia {
        Some((pos, neg)) => pos == n && neg == 0,
        None => min_spectral_lb > 0.0,
    };

    let mut enc = Encoder::new_frame(*b"LPCE", 1);
    enc.put_fixed(&model.mesh.digest().0);
    enc.put_u64(canon_f64_bits(model.spde.range_m.value()));
    enc.put_u64(canon_f64_bits(model.spde.marginal_sd.value()));
    enc.put_u8(config.backend.tag());
    enc.put_u64(n as u64);
    enc.put_u64(iters_taken as u64);
    enc.put_u64(canon_f64_bits(g_inf));
    enc.put_u64(canon_f64_bits(obj));
    enc.put_u64(canon_f64_bits(step_inf));
    enc.put_u8(u8::from(all_pivots_positive));
    if let Some((pos, neg)) = ldlt_inertia {
        enc.put_u8(1);
        enc.put_u64(pos as u64);
        enc.put_u64(neg as u64);
    } else {
        enc.put_u8(0);
    }
    enc.put_u64(canon_f64_bits(min_spectral_lb));
    for &wi in &w {
        enc.put_u64(canon_f64_bits(wi));
    }
    let certificate_digest = blake3_hash(&enc.finish());

    let certificate = LaplaceCertificate {
        n_nodes: n,
        iterations: iters_taken,
        grad_inf_norm: Qty::new(g_inf),
        log_posterior_at_mode: Qty::new(obj),
        newton_step_inf_norm: Qty::new(step_inf),
        ldlt_inertia,
        all_pivots_positive,
        min_spectral_lower_bound: Qty::new(min_spectral_lb),
        backend: config.backend,
        converged: true,
        certificate_digest,
    };
    certificate.require_certified(Real::new(Qty::new(grad_inf_tol)))?;

    Ok(CoxLaplaceFit {
        mesh: model.mesh.clone(),
        spde: model.spde,
        prior: model.prior.clone(),
        prior_offset: mu.into_iter().map(Qty::new).collect(),
        pi_lo: pi_lo.into_iter().map(Qty::new).collect(),
        pi_hi: pi_hi.into_iter().map(Qty::new).collect(),
        coverage,
        observed_deposits: y,
        mode_w: w.into_iter().map(Qty::new).collect(),
        hessian_diag_add: diag.into_iter().map(Qty::new).collect(),
        digitized_effort_fraction,
        certificate,
        h_factor: final_factor,
        q_diag,
        pcg_rel_tol,
        pcg_max_iters: config.pcg_max_iters,
    })
}

// ---------------------------------------------------------------------------
// NUTS district-scale MCMC fallback (§11.4, PO-LODE-4 fallback)
// ---------------------------------------------------------------------------

/// `LogDensity` adapter exposing the exact SPDE–GMRF thinned Cox latent posterior to
/// [`crate::nuts::sample_nuts`] for small/district meshes (§11.4, `PO-LODE-4` fallback).
pub struct CoxLatentLogDensity {
    mesh: RegularMesh2D,
    spde: SpdeParams,
    areas: Vec<f64>,
    mu: Vec<f64>,
    pi_lo: Vec<f64>,
    y: Vec<u64>,
}

impl CoxLatentLogDensity {
    /// Construct a validated `LogDensity` target from a [`ThinnedCoxModel`].
    pub fn from_model(model: &ThinnedCoxModel) -> Result<Self, Refusal> {
        let mu = model.validate_raw()?;
        let areas = model.mesh.lump_mass_diag_raw();
        let pi_lo = model
            .observations
            .iter()
            .map(NodeObservation::pi_lower_raw)
            .collect();
        let y = model
            .observations
            .iter()
            .map(|o| o.observed_deposits)
            .collect();
        Ok(Self {
            mesh: model.mesh.clone(),
            spde: model.spde,
            areas,
            mu,
            pi_lo,
            y,
        })
    }
}

impl LogDensity for CoxLatentLogDensity {
    fn dim(&self) -> usize {
        self.mesh.n_nodes()
    }

    fn param_names(&self) -> Vec<String> {
        (0..self.mesh.n_nodes())
            .map(|i| format!("w[{i}]"))
            .collect()
    }

    fn log_density_and_grad(
        &self,
        w: &[Qty<Scalar>],
    ) -> Result<(Qty<Scalar>, Vec<Qty<Scalar>>), Refusal> {
        let n = self.mesh.n_nodes();
        if w.len() != n {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("CoxLatentLogDensity expected dim {n}, got {}", w.len()),
            ));
        }
        let w_raw: Vec<f64> = w.iter().map(|v| v.value()).collect();
        let mut tmp = vec![0.0_f64; n];
        let mut qw = vec![0.0_f64; n];
        let mut grad = vec![0.0_f64; n];
        let mut diag = vec![0.0_f64; n];
        let lp = eval_cox_log_posterior(
            &self.mesh,
            &self.spde,
            &self.areas,
            &self.mu,
            &self.pi_lo,
            &self.y,
            &w_raw,
            &mut tmp,
            Some(&mut qw),
            Some(&mut grad),
            Some(&mut diag),
        )?;
        Ok((Qty::new(lp), grad.into_iter().map(Qty::new).collect()))
    }
}

/// Run the district-scale NUTS fallback over the exact SPDE–GMRF thinned Cox latent posterior
/// (`§11.4`, `PO-LODE-4` fallback), returning certified posterior chains and `RhatEssCertificate`.
pub fn fit_cox_nuts(
    model: &ThinnedCoxModel,
    initial_positions: &[Vec<Qty<Scalar>>],
    config: &NutsConfig,
) -> Result<NutsResult, Refusal> {
    let target = CoxLatentLogDensity::from_model(model)?;
    sample_nuts(&target, initial_positions, config)
}

// ---------------------------------------------------------------------------
// Polygon decision queries (§11.5(A)-(B), PO-LODE-2, PO-LODE-3, GB-03, GATE-LODE-P4/P6)
// ---------------------------------------------------------------------------

/// Configuration for a polygon decision query over a fitted [`CoxLaplaceFit`].
#[derive(Debug, Clone, PartialEq)]
pub struct PolygonQueryConfig {
    /// Number of Perturb-and-Map posterior draws used to evaluate
    /// $P(N \ge 1) = 1 - \mathbb{E}_{\text{post}}[\exp(-\Lambda_{\text{undisc}}(A))]$ (`GB-03`).
    /// `0` evaluates at the Laplace mode only (sub-millisecond at $10^6$ nodes).
    pub n_posterior_draws: usize,
    pub seed_root: u64,
    /// When `true`, refuses an unguarded point probability if `GATE-LODE-P4` (< 60% digitized effort
    /// at coverage >= Medium) fails (`FMINE-REF-109` / `NoClaimInDomain`).
    pub enforce_gate_lode_p4: bool,
    /// Optional mark model + economic filter for `§11.5(B)` compound Cox contained-metal distribution.
    pub mark_model: Option<GradeTonnageMarkModel>,
    pub economic_filter: Option<EconomicMarkFilter>,
    pub tier_one: Option<TierOneDefinition>,
}

impl Default for PolygonQueryConfig {
    fn default() -> Self {
        Self {
            n_posterior_draws: 0,
            seed_root: 0x4C4F_4445_5354_4152,
            enforce_gate_lode_p4: false,
            mark_model: None,
            economic_filter: None,
            tier_one: None,
        }
    }
}

/// Summary of compound Cox undiscovered contained metal $\sum T_n G_n$ (`§11.5(B)`, `GB-05`).
#[derive(Debug, Clone, PartialEq)]
pub struct ContainedMetalSummary {
    pub deck_id: String,
    pub tier_one_definition_id: Option<String>,
    pub n_draws: usize,
    pub mean_contained_metal: Qty<ContainedMetal>,
    pub p10_contained_metal: Qty<ContainedMetal>,
    pub p50_contained_metal: Qty<ContainedMetal>,
    pub p90_contained_metal: Qty<ContainedMetal>,
    pub prob_at_least_one_tier_one: Option<Qty<Probability>>,
    pub economic_mark_pass_rate: Qty<Probability>,
}

/// Decision report for a polygon query $A$ (`§11.5(A)-(B)`, `PO-LODE-2`, `PO-LODE-3`, `GB-03`).
#[derive(Debug, Clone, PartialEq)]
pub struct PolygonDecisionReport {
    pub polygon_area: Qty<Area>,
    pub n_intersecting_nodes: usize,
    /// Expected observed discoveries in $A$ at the Laplace mode: $\sum_{i \in A} a_i \lambda_i \pi_i$.
    pub expected_n_obs_at_mode: Qty<ExpectedCount>,
    /// Expected undiscovered deposits in $A$ at the Laplace mode: $\sum_{i \in A} a_i \lambda_i (1 - \pi_i)$.
    pub expected_n_undisc_at_mode: Qty<ExpectedCount>,
    /// Total expected deposits in $A$ at the Laplace mode: $\sum_{i \in A} a_i \lambda_i$.
    /// Satisfies `PO-LODE-2`: `expected_n_obs_at_mode + expected_n_undisc_at_mode == expected_n_total_at_mode`.
    pub expected_n_total_at_mode: Qty<ExpectedCount>,
    /// `GB-03`: $P(N_{\text{undisc}}(A) \ge 1) = 1 - \mathbb{E}_{\text{post}}[\exp(-\Lambda_{\text{undisc}}(A))]$
    /// (expectation strictly OUTSIDE the exponential).
    pub prob_at_least_one_undisc: Qty<Probability>,
    pub prob_p10: Qty<Probability>,
    pub prob_p50: Qty<Probability>,
    pub prob_p90: Qty<Probability>,
    /// Area fraction of $A$ with `CoverageConfidence ∈ {Low, Unknown}` (`A4`).
    pub unknown_effort_area_fraction: Qty<AreaFraction>,
    /// Explicit Manski interval `[p_lo, p_hi]` on $P(N_{\text{undisc}}(A) \ge 1)$ whenever `A4`
    /// unknown-effort cells intersect $A$ (mandatory when `unknown_effort_area_fraction > 0.10`).
    pub manski_prob_bounds: Option<(Qty<Probability>, Qty<Probability>)>,
    pub gate_lode_p4_passed: bool,
    /// Mineral-systems binding constraint $\arg\min_m \bar{p}_m(A)$ (§11.5(A)).
    pub limiting_ingredient: Option<Ingredient>,
    pub contained_metal: Option<ContainedMetalSummary>,
    pub report_digest: Digest32,
}

fn sorted_quantile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = q * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    if lo == hi {
        sorted[lo]
    } else {
        let frac = pos - (lo as f64);
        sorted[lo] + frac * (sorted[hi] - sorted[lo])
    }
}

/// Deterministic Poisson sampler keyed by a [`PhiloxStream`] (exact Knuth algorithm for $\lambda < 30$,
/// Atkinson / Ahrens-Dieter normal-rejection approximation avoided via chunked exact Knuth sums of
/// independent $\text{Poisson}(\lambda / k)$ with $\lambda / k \le 25$, which is 100% exact by
/// Poisson additivity!).
fn sample_poisson_exact(rng: &mut PhiloxStream, lambda: f64) -> u64 {
    if lambda <= 0.0 {
        return 0;
    }
    let chunks = ((lambda / 25.0).ceil() as u64).max(1);
    let sub_lambda = lambda / (chunks as f64);
    let limit = det::exp(-sub_lambda);
    let mut total = 0u64;
    for _ in 0..chunks {
        let mut k = 0u64;
        let mut p = 1.0_f64;
        loop {
            let u = ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
            p *= u;
            if p <= limit {
                break;
            }
            k += 1;
        }
        total = total.saturating_add(k);
    }
    total
}

/// Query a 2D polygon $A$ against a fitted [`CoxLaplaceFit`] (`§11.5(A)-(B)`, `PO-LODE-2`,
/// `PO-LODE-3`, `GB-03`, `GATE-LODE-P4`, `GATE-LODE-P6`).
pub fn query_polygon(
    fit: &CoxLaplaceFit,
    polygon: &Polygon2D,
    config: &PolygonQueryConfig,
) -> Result<PolygonDecisionReport, Refusal> {
    if config.mark_model.is_some() != config.economic_filter.is_some() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "PolygonQueryConfig requires mark_model and economic_filter to be provided together",
        ));
    }
    if config.tier_one.is_some() && config.mark_model.is_none() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "PolygonQueryConfig tier_one requires both mark_model and economic_filter",
        ));
    }
    if config.mark_model.is_some() && config.n_posterior_draws == 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "PolygonQueryConfig with mark_model requires n_posterior_draws >= 1",
        ));
    }
    if let Some(m) = &config.mark_model {
        m.validate()?;
    }
    if let Some(f) = &config.economic_filter {
        f.validate()?;
    }
    if let Some(t) = &config.tier_one {
        t.validate()?;
    }
    let gate_p4 =
        fit.digitized_effort_fraction.value() >= GATE_LODE_P4_MIN_DIGITIZED_FRACTION.value();
    if config.enforce_gate_lode_p4 && !gate_p4 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "GATE-LODE-P4 refused absolute probability: digitized effort fraction {:.3} < {:.2} (NoClaimInDomain)",
                fit.digitized_effort_fraction.value(),
                GATE_LODE_P4_MIN_DIGITIZED_FRACTION.value()
            ),
        ));
    }

    let weights = fit.mesh.polygon_node_weights(polygon)?;
    let mut poly_area = 0.0_f64;
    let mut unknown_area = 0.0_f64;
    let mut n_obs_mode = 0.0_f64;
    let mut n_undisc_mode = 0.0_f64;
    let mut n_undisc_pi_hi_mode = 0.0_f64;
    let mut n_total_mode = 0.0_f64;

    for &(idx, w_qty) in &weights {
        let w_area = w_qty.value();
        poly_area += w_area;
        if matches!(
            fit.coverage[idx],
            CoverageConfidence::Low | CoverageConfidence::Unknown
        ) {
            unknown_area += w_area;
        }
        let lam = det::exp(fit.prior_offset[idx].value() + fit.mode_w[idx].value());
        let cell_total = w_area * lam;
        let pi_lo = fit.pi_lo[idx].value();
        let pi_hi = fit.pi_hi[idx].value();
        n_total_mode += cell_total;
        n_obs_mode += cell_total * pi_lo;
        n_undisc_mode += cell_total * (1.0 - pi_lo);
        n_undisc_pi_hi_mode += cell_total * (1.0 - pi_hi);
    }
    let unknown_frac = if poly_area > 0.0 {
        unknown_area / poly_area
    } else {
        0.0
    };

    // Posterior ensemble for GB-03 (expectation OUTSIDE the exponential) and Manski bounds.
    let (prob_mean, prob_p10, prob_p50, prob_p90, manski_bounds, undisc_draws) = if config
        .n_posterior_draws
        == 0
    {
        let p_hi = 1.0 - det::exp(-n_undisc_mode);
        let p_lo = 1.0 - det::exp(-n_undisc_pi_hi_mode);
        let manski = if unknown_area > 0.0 {
            Some((p_lo.min(p_hi), p_hi.max(p_lo)))
        } else {
            None
        };
        (p_hi, p_hi, p_hi, p_hi, manski, vec![n_undisc_mode])
    } else {
        let mode_raw: Vec<f64> = fit.mode_w.iter().map(|v| v.value()).collect();
        let diag_raw: Vec<f64> = fit.hessian_diag_add.iter().map(|v| v.value()).collect();
        let mut probs_hi = Vec::with_capacity(config.n_posterior_draws);
        let mut sum_surv_hi = 0.0_f64;
        let mut sum_surv_lo = 0.0_f64;
        let mut lambda_draws = Vec::with_capacity(config.n_posterior_draws);

        for r in 0..config.n_posterior_draws {
            let w_draw =
                fit.sample_latent_posterior_raw(&mode_raw, &diag_raw, config.seed_root, r as u64)?;
            let mut lam_undisc_hi = 0.0_f64;
            let mut lam_undisc_lo = 0.0_f64;
            for &(idx, w_qty) in &weights {
                let w_area = w_qty.value();
                let eta = fit.prior_offset[idx].value() + w_draw[idx];
                if !eta.is_finite() || eta > MAX_SAFE_LOG_INTENSITY {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!("posterior draw {r} node {idx} log-intensity {eta} overflowed"),
                    ));
                }
                let lam = det::exp(eta);
                lam_undisc_hi += w_area * lam * (1.0 - fit.pi_lo[idx].value());
                lam_undisc_lo += w_area * lam * (1.0 - fit.pi_hi[idx].value());
            }
            lambda_draws.push(lam_undisc_hi);
            let surv_hi = det::exp(-lam_undisc_hi);
            let surv_lo = det::exp(-lam_undisc_lo);
            sum_surv_hi += surv_hi;
            sum_surv_lo += surv_lo;
            probs_hi.push(1.0 - surv_hi);
        }
        let denom = config.n_posterior_draws as f64;
        let p_mean_hi = 1.0 - (sum_surv_hi / denom);
        let p_mean_lo = 1.0 - (sum_surv_lo / denom);
        probs_hi.sort_by(|a, b| a.total_cmp(b));
        let p10 = sorted_quantile(&probs_hi, 0.10);
        let p50 = sorted_quantile(&probs_hi, 0.50);
        let p90 = sorted_quantile(&probs_hi, 0.90);
        let manski = if unknown_area > 0.0 || unknown_frac > MANSKI_UNKNOWN_AREA_THRESHOLD.value() {
            Some((p_mean_lo.min(p_mean_hi), p_mean_hi.max(p_mean_lo)))
        } else {
            None
        };
        (p_mean_hi, p10, p50, p90, manski, lambda_draws)
    };

    // Optional compound Cox contained-metal Monte Carlo (§11.5(B)).
    let contained_metal = if let (Some(mark), Some(filter)) =
        (&config.mark_model, &config.economic_filter)
    {
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: config.seed_root,
            partition: COX_MARK_PARTITION,
            domain: 0,
            var_group: 0,
            realization: 0,
            brick: 0,
        });
        let n_draws = undisc_draws.len();
        let mut metals = Vec::with_capacity(n_draws);
        let mut tier_one_hits = 0usize;
        let mut total_sampled_deposits = 0u64;
        let mut econ_passed_deposits = 0u64;
        let corr = mark.grade_tonnage_corr.value();
        let sqrt_one_minus_r2 = det::sqrt(1.0 - corr * corr);
        let mu_t = mark.tonnage.mu_log_tonnes.value();
        let sd_t = mark.tonnage.sigma_log_tonnes.value();
        let mu_g = mark.log_grade_mean.value();
        let sd_g = mark.log_grade_sd.value();
        let mark_max_depth = mark.max_depth_m.value();
        let min_metal = filter.min_contained_metal.value();
        let min_grade = filter.min_grade.value();
        let filter_max_depth = filter.max_depth_m.value();

        for &lam_u in &undisc_draws {
            if !lam_u.is_finite() || lam_u > MAX_COMPOUND_COX_EXPECTED_DEPOSITS {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!(
                        "compound Cox expected undiscovered count {lam_u:.3e} exceeds safe simulation cap ({MAX_COMPOUND_COX_EXPECTED_DEPOSITS})"
                    ),
                ));
            }
            let count = sample_poisson_exact(&mut rng, lam_u);
            let mut sum_metal = 0.0_f64;
            let mut has_tier_one = false;
            for _ in 0..count {
                total_sampled_deposits += 1;
                let u_t = ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
                let u_g = ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
                let u_z = ((rng.next_u64() >> 11) as f64 + 0.5) * (1.0 / ((1u64 << 53) as f64));
                let tonnes = mark.tonnage.quantile(Real::new(Qty::new(u_t)))?.value();
                let z_t = (det::ln(tonnes) - mu_t) / sd_t;
                let z_g = corr * z_t + sqrt_one_minus_r2 * det::norm_ppf(u_g);
                let grade = det::exp(mu_g + sd_g * z_g);
                let depth = u_z * mark_max_depth;
                let metal = tonnes * grade;
                if !grade.is_finite() || !metal.is_finite() {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "compound Cox mark draw overflowed f64",
                    ));
                }
                if metal >= min_metal && grade >= min_grade && depth <= filter_max_depth {
                    econ_passed_deposits += 1;
                    sum_metal += metal;
                    if !sum_metal.is_finite() {
                        return Err(Refusal::new(
                            RefusalCode::NumericalCertificateFailed207,
                            "compound Cox accumulated contained metal overflowed f64",
                        ));
                    }
                    if let Some(t1) = &config.tier_one
                        && metal >= t1.min_contained_metal.value()
                    {
                        has_tier_one = true;
                    }
                }
            }
            if has_tier_one {
                tier_one_hits += 1;
            }
            metals.push(sum_metal);
        }
        let mean_metal = metals.iter().sum::<f64>() / (n_draws as f64);
        if !mean_metal.is_finite() {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "compound Cox mean contained metal overflowed f64",
            ));
        }
        metals.sort_by(|a, b| a.total_cmp(b));
        let pass_rate = if total_sampled_deposits == 0 {
            0.0
        } else {
            (econ_passed_deposits as f64) / (total_sampled_deposits as f64)
        };
        Some(ContainedMetalSummary {
            deck_id: filter.deck_id.clone(),
            tier_one_definition_id: config.tier_one.as_ref().map(|t| t.definition_id.clone()),
            n_draws,
            mean_contained_metal: Qty::new(mean_metal),
            p10_contained_metal: Qty::new(sorted_quantile(&metals, 0.10)),
            p50_contained_metal: Qty::new(sorted_quantile(&metals, 0.50)),
            p90_contained_metal: Qty::new(sorted_quantile(&metals, 0.90)),
            prob_at_least_one_tier_one: config
                .tier_one
                .as_ref()
                .map(|_| Qty::new((tier_one_hits as f64) / (n_draws as f64))),
            economic_mark_pass_rate: Qty::new(pass_rate),
        })
    } else {
        None
    };

    let limiting_ingredient = fit.prior.limiting_ingredient_in_region(&weights);

    let mut enc = Encoder::new_frame(*b"PGQR", 1);
    enc.put_fixed(&fit.certificate.certificate_digest.0);
    enc.put_u64(canon_f64_bits(poly_area));
    enc.put_u64(weights.len() as u64);
    enc.put_u64(canon_f64_bits(n_obs_mode));
    enc.put_u64(canon_f64_bits(n_undisc_mode));
    enc.put_u64(canon_f64_bits(n_total_mode));
    enc.put_u64(canon_f64_bits(prob_mean));
    enc.put_u64(canon_f64_bits(prob_p10));
    enc.put_u64(canon_f64_bits(prob_p50));
    enc.put_u64(canon_f64_bits(prob_p90));
    enc.put_u64(canon_f64_bits(unknown_frac));
    enc.put_u8(u8::from(gate_p4));
    if let Some((lo, hi)) = manski_bounds {
        enc.put_u8(1);
        enc.put_u64(canon_f64_bits(lo));
        enc.put_u64(canon_f64_bits(hi));
    } else {
        enc.put_u8(0);
    }
    if let Some(ing) = limiting_ingredient {
        enc.put_u8(1);
        let ing_tag: u8 = match ing {
            Ingredient::Source => 1,
            Ingredient::Energy => 2,
            Ingredient::Pathway => 3,
            Ingredient::Trap => 4,
            Ingredient::Preservation => 5,
            Ingredient::Cover => 6,
        };
        enc.put_u8(ing_tag);
    } else {
        enc.put_u8(0);
    }
    if let Some(ref cm) = contained_metal {
        enc.put_u8(1);
        enc.put_str(&cm.deck_id);
        if let Some(ref tid) = cm.tier_one_definition_id {
            enc.put_u8(1);
            enc.put_str(tid);
        } else {
            enc.put_u8(0);
        }
        enc.put_u64(cm.n_draws as u64);
        enc.put_u64(canon_f64_bits(cm.mean_contained_metal.value()));
        enc.put_u64(canon_f64_bits(cm.p10_contained_metal.value()));
        enc.put_u64(canon_f64_bits(cm.p50_contained_metal.value()));
        enc.put_u64(canon_f64_bits(cm.p90_contained_metal.value()));
        if let Some(p_t1) = cm.prob_at_least_one_tier_one {
            enc.put_u8(1);
            enc.put_u64(canon_f64_bits(p_t1.value()));
        } else {
            enc.put_u8(0);
        }
        enc.put_u64(canon_f64_bits(cm.economic_mark_pass_rate.value()));
    } else {
        enc.put_u8(0);
    }
    let report_digest = blake3_hash(&enc.finish());

    Ok(PolygonDecisionReport {
        polygon_area: Qty::new(poly_area),
        n_intersecting_nodes: weights.len(),
        expected_n_obs_at_mode: Qty::new(n_obs_mode),
        expected_n_undisc_at_mode: Qty::new(n_undisc_mode),
        expected_n_total_at_mode: Qty::new(n_total_mode),
        prob_at_least_one_undisc: Qty::new(prob_mean),
        prob_p10: Qty::new(prob_p10),
        prob_p50: Qty::new(prob_p50),
        prob_p90: Qty::new(prob_p90),
        unknown_effort_area_fraction: Qty::new(unknown_frac),
        manski_prob_bounds: manski_bounds.map(|(lo, hi)| (Qty::new(lo), Qty::new(hi))),
        gate_lode_p4_passed: gate_p4,
        limiting_ingredient,
        contained_metal,
        report_digest,
    })
}

// ---------------------------------------------------------------------------
// Typed Bayesian search after negative drilling (§11.5(D), PO-LODE-6, GB-02)
// ---------------------------------------------------------------------------

/// Typed Bayesian search mode separating regional Cox updates from single-target Koopman updates
/// (§11.5(D), `PO-LODE-6`, `GB-02`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SearchMode {
    /// Regional/district mode: unknown number of deposits.
    /// Negative drilling shrinks the drilled cell's undiscovered intensity
    /// $\Lambda' = \Lambda \prod_h (1 - d_h)$ with **zero** upward renormalization elsewhere.
    Cox,
    /// Single-target mode: one causative body is asserted to exist (`anomaly_exists_prob` in `(0, 1]`).
    /// Koopman update $p'_i = p_i (1 - d_i) / (1 - \sum_j p_j d_j)$ preserves total probability mass
    /// (`PO-LODE-6`) and shifts mass elsewhere by $1 / (1 - \sum p_j d_j)$.
    SingleTarget {
        anomaly_exists_prob: Qty<Probability>,
    },
}

/// Discrete prior/posterior hypothesis over per-hole detection probability $d_h \in [0, 1)$
/// (`GB-02` AF447 check: e.g., 50/50 on `{0.35, 0.15}`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectionHypothesis {
    pub weight: Qty<Probability>,
    /// Per-hole detection probability $d_h \in [0, 1)$. Detection is NEVER 1 (§11.5(D)).
    pub hole_detection_prob: Qty<Probability>,
}

/// Negative drill program evaluated against a target cell (`GB-02`, §11.5(D)).
#[derive(Debug, Clone, PartialEq)]
pub struct NegativeDrillSpec {
    pub target_cell: usize,
    pub dry_hole_count: u32,
    /// Discrete distribution over per-hole detection probability $d_h \in [0, 1)$ (weights sum to 1).
    pub detection_hypotheses: Vec<DetectionHypothesis>,
}

/// Append-only search update artifact (`§11.5(D)`, `PO-LODE-6`, `GB-02`).
#[derive(Debug, Clone, PartialEq)]
pub struct SearchUpdate {
    pub mode: SearchMode,
    pub target_cell: usize,
    /// Prior cell values (intensities $\Lambda_i$ for `Cox`, probabilities $p_i$ for `SingleTarget`).
    pub before: Vec<Qty<Scalar>>,
    /// Posterior cell values after negative drilling (marginalized over detection hypotheses).
    pub after: Vec<Qty<Scalar>>,
    /// Prior probability $P(\ge 1 \text{ in target})$ before drilling.
    pub target_prob_before: Qty<Probability>,
    /// Posterior probability $P(\ge 1 \text{ in target})$ after negative drilling.
    pub target_prob_after: Qty<Probability>,
    /// Total probability mass shifted to cells other than `target_cell`.
    /// Identically `0.0` under `SearchMode::Cox`; strictly positive under `SearchMode::SingleTarget`
    /// when `d > 0` and other cells hold positive mass.
    pub mass_moved_elsewhere: Qty<Probability>,
    /// Posterior weights on each detection hypothesis after observing `dry_hole_count` dry holes
    /// (Bayesian updating of the AF447 detection model, `GB-02`).
    pub detection_posterior_weights: Vec<Qty<Probability>>,
    pub update_digest: Digest32,
}

/// Apply a typed Bayesian search update after observing dry holes at `spec.target_cell`
/// (`§11.5(D)`, `PO-LODE-6`, `GB-02`).
///
/// - Enforces `"Detection is never 1"` (`d_h < 1.0`) and `d_h >= 0.0` (`FMINE-REF-109`).
/// - Under `SearchMode::Cox`, `before` holds cell undiscovered intensities $\Lambda_i \ge 0$;
///   drilling updates ONLY `target_cell` and moves `0.0` mass elsewhere.
/// - Under `SearchMode::SingleTarget`, `before` holds cell probabilities $p_i \ge 0$ summing to
///   `anomaly_exists_prob` (or `1.0`), applying Koopman's exact formula
///   $p'_i = p_i (1 - D_i) / (1 - \sum_j p_j D_j)$ with exact total mass conservation (`PO-LODE-6`).
pub fn apply_negative_drill_update(
    mode: SearchMode,
    before: &[Qty<Scalar>],
    spec: &NegativeDrillSpec,
) -> Result<SearchUpdate, Refusal> {
    if before.is_empty() || spec.target_cell >= before.len() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "invalid target_cell {} for {} cells",
                spec.target_cell,
                before.len()
            ),
        ));
    }
    let before_raw: Vec<f64> = before.iter().map(|v| v.value()).collect();
    if before_raw.iter().any(|&v| !v.is_finite() || v < 0.0) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "before vector must contain finite non-negative values",
        ));
    }
    if spec.detection_hypotheses.is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "detection_hypotheses must not be empty",
        ));
    }
    let mut weight_sum = 0.0_f64;
    for (idx, h) in spec.detection_hypotheses.iter().enumerate() {
        let hw = h.weight.value();
        let hdp = h.hole_detection_prob.value();
        if !hw.is_finite() || hw <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("detection hypothesis {idx} weight must be finite and > 0"),
            ));
        }
        if !hdp.is_finite() || !(0.0..1.0).contains(&hdp) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "detection hypothesis {idx}: hole_detection_prob {hdp} must lie in [0, 1) (detection is never 1)"
                ),
            ));
        }
        weight_sum += hw;
    }
    if (weight_sum - 1.0).abs() > 1.0e-9 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("detection_hypotheses weights must sum to 1.0, got {weight_sum}"),
        ));
    }

    let n = before_raw.len();
    let t = spec.target_cell;
    let mut after = vec![0.0_f64; n];
    let mut post_hyp_weights = vec![0.0_f64; spec.detection_hypotheses.len()];
    let target_prob_before: f64;
    let target_prob_after: f64;
    let mass_moved_elsewhere: f64;

    match mode {
        SearchMode::Cox => {
            let lam0 = before_raw[t];
            target_prob_before = 1.0 - det::exp(-lam0);
            // Exact log-sum-exp Bayesian posterior over detection hypotheses h:
            // log P(dry | d_h) = -lam0 * D_prog(d_h), preventing underflow even at large lam0.
            let mut miss_probs = Vec::with_capacity(spec.detection_hypotheses.len());
            let mut log_w_liks = Vec::with_capacity(spec.detection_hypotheses.len());
            let mut max_log_w_lik = f64::NEG_INFINITY;
            for h in &spec.detection_hypotheses {
                let miss = pow_u32(1.0 - h.hole_detection_prob.value(), spec.dry_hole_count);
                let d_prog = 1.0 - miss;
                let log_wl = det::ln(h.weight.value()) - lam0 * d_prog;
                if log_wl > max_log_w_lik {
                    max_log_w_lik = log_wl;
                }
                miss_probs.push(miss);
                log_w_liks.push(log_wl);
            }
            let mut evidence_scaled = 0.0_f64;
            let mut unnorm = Vec::with_capacity(spec.detection_hypotheses.len());
            for &lwl in &log_w_liks {
                let u = det::exp(lwl - max_log_w_lik);
                unnorm.push(u);
                evidence_scaled += u;
            }
            if !evidence_scaled.is_finite() || evidence_scaled <= 0.0 {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "Cox negative-drill evidence normalization underflowed",
                ));
            }
            let mut p_after = 0.0_f64;
            let mut lam_after_mean = 0.0_f64;
            for i in 0..spec.detection_hypotheses.len() {
                let wp = unnorm[i] / evidence_scaled;
                post_hyp_weights[i] = wp;
                let lam_h = lam0 * miss_probs[i];
                lam_after_mean += wp * lam_h;
                p_after += wp * (1.0 - det::exp(-lam_h));
            }
            after.copy_from_slice(&before_raw);
            after[t] = lam_after_mean;
            target_prob_after = p_after;
            mass_moved_elsewhere = 0.0;
        }
        SearchMode::SingleTarget {
            anomaly_exists_prob,
        } => {
            let aep = anomaly_exists_prob.value();
            if !aep.is_finite() || aep <= 0.0 || aep > 1.0 {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("SingleTarget anomaly_exists_prob must lie in (0, 1], got {aep}"),
                ));
            }
            let sum_before: f64 = before_raw.iter().sum();
            if (sum_before - aep).abs() > 1.0e-9 {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "SingleTarget cell probabilities sum to {sum_before}, expected anomaly_exists_prob={aep}"
                    ),
                ));
            }
            let p_t = before_raw[t];
            target_prob_before = p_t;
            // Given hypothesis h, miss probability m_h = (1 - d_h)^k and program detection D_h = 1 - m_h.
            // Likelihood of dry program written without cancellation: P(dry | h) = (1 - p_t) + p_t * m_h.
            let mut evidence_z = 0.0_f64;
            let mut miss_probs = Vec::with_capacity(spec.detection_hypotheses.len());
            let mut liks = Vec::with_capacity(spec.detection_hypotheses.len());
            for h in &spec.detection_hypotheses {
                let miss = pow_u32(1.0 - h.hole_detection_prob.value(), spec.dry_hole_count);
                let lik = (1.0 - p_t) + p_t * miss;
                if !lik.is_finite() || lik <= 0.0 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "SingleTarget dry-program likelihood underflowed to zero",
                    ));
                }
                miss_probs.push(miss);
                liks.push(lik);
                evidence_z += h.weight.value() * lik;
            }
            if !evidence_z.is_finite() || evidence_z <= 0.0 {
                return Err(Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "SingleTarget evidence normalization underflowed",
                ));
            }
            for (i, h) in spec.detection_hypotheses.iter().enumerate() {
                let wp = (h.weight.value() * liks[i]) / evidence_z;
                post_hyp_weights[i] = wp;
                let denom = liks[i];
                for cell in 0..n {
                    let updated = if cell == t {
                        before_raw[cell] * miss_probs[i] / denom
                    } else {
                        before_raw[cell] / denom
                    };
                    after[cell] += wp * updated;
                }
            }
            target_prob_after = after[t];
            let mut moved = 0.0_f64;
            for cell in 0..n {
                if cell != t {
                    moved += after[cell] - before_raw[cell];
                }
            }
            mass_moved_elsewhere = moved;
        }
    }

    let mut enc = Encoder::new_frame(*b"SRCH", 1);
    match mode {
        SearchMode::Cox => enc.put_u8(1),
        SearchMode::SingleTarget {
            anomaly_exists_prob,
        } => {
            enc.put_u8(2);
            enc.put_u64(canon_f64_bits(anomaly_exists_prob.value()));
        }
    }
    enc.put_u64(t as u64);
    enc.put_u32(spec.dry_hole_count);
    enc.put_u64(n as u64);
    for &b in &before_raw {
        enc.put_u64(canon_f64_bits(b));
    }
    for &a in &after {
        enc.put_u64(canon_f64_bits(a));
    }
    enc.put_u64(canon_f64_bits(target_prob_before));
    enc.put_u64(canon_f64_bits(target_prob_after));
    enc.put_u64(canon_f64_bits(mass_moved_elsewhere));
    enc.put_u64(spec.detection_hypotheses.len() as u64);
    for (h, &wp) in spec
        .detection_hypotheses
        .iter()
        .zip(post_hyp_weights.iter())
    {
        enc.put_u64(canon_f64_bits(h.weight.value()));
        enc.put_u64(canon_f64_bits(h.hole_detection_prob.value()));
        enc.put_u64(canon_f64_bits(wp));
    }
    let update_digest = blake3_hash(&enc.finish());

    Ok(SearchUpdate {
        mode,
        target_cell: t,
        before: before.to_vec(),
        after: after.into_iter().map(Qty::new).collect(),
        target_prob_before: Qty::new(target_prob_before),
        target_prob_after: Qty::new(target_prob_after),
        mass_moved_elsewhere: Qty::new(mass_moved_elsewhere),
        detection_posterior_weights: post_hyp_weights.into_iter().map(Qty::new).collect(),
        update_digest,
    })
}

#[inline]
fn pow_u32(mut base: f64, mut exp: u32) -> f64 {
    let mut acc = 1.0_f64;
    while exp > 0 {
        if exp & 1 == 1 {
            acc *= base;
        }
        base *= base;
        exp >>= 1;
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_crs::CrsId;

    #[test]
    fn cox_laplace_fit_exports_exact_k1_posterior_grid_and_refuses_uncertified() {
        let mesh = RegularMesh2D::new(
            CrsId::NGM_UTM11N,
            Real::new(Qty::new(500_000.0)),
            Real::new(Qty::new(4_500_000.0)),
            3,
            2,
            Real::new(Qty::new(1_000.0)),
            Real::new(Qty::new(1_000.0)),
        )
        .expect("mesh");
        let spde =
            SpdeParams::new(Real::new(Qty::new(2_500.0)), Real::new(Qty::new(0.8))).expect("spde");
        let prior = MineralSystemsPrior::constant(Real::new(Qty::new(-14.5))).expect("prior");
        let observations = vec![
            NodeObservation {
                cumulative_hazard: Qty::new(0.0),
                coverage: CoverageConfidence::High,
                manski_era_pi_max: Qty::new(0.0),
                observed_deposits: 0,
            },
            NodeObservation {
                cumulative_hazard: Qty::new(0.8),
                coverage: CoverageConfidence::High,
                manski_era_pi_max: Qty::new(0.0),
                observed_deposits: 0,
            },
            NodeObservation {
                cumulative_hazard: Qty::new(1.2),
                coverage: CoverageConfidence::High,
                manski_era_pi_max: Qty::new(0.0),
                observed_deposits: 1,
            },
            NodeObservation {
                cumulative_hazard: Qty::new(0.2),
                coverage: CoverageConfidence::Unknown,
                manski_era_pi_max: Qty::new(0.45),
                observed_deposits: 0,
            },
            NodeObservation {
                cumulative_hazard: Qty::new(0.0),
                coverage: CoverageConfidence::Medium,
                manski_era_pi_max: Qty::new(0.0),
                observed_deposits: 0,
            },
            NodeObservation {
                cumulative_hazard: Qty::new(0.6),
                coverage: CoverageConfidence::High,
                manski_era_pi_max: Qty::new(0.0),
                observed_deposits: 0,
            },
        ];
        let model = ThinnedCoxModel {
            mesh,
            spde,
            prior,
            observations,
        };
        let mut fit = fit_cox_laplace(&model, &LaplaceConfig::default()).expect("fit");

        let cox_grid = fit
            .to_posterior_grid("CARLIN-3X2", GridSearchMode::CoxRegional)
            .expect("cox grid");
        assert_eq!(cox_grid.cell_count(), 6);
        assert_eq!(
            cox_grid.cells[0].absence_class,
            GridAbsenceCode::A0NotLooked
        );
        assert_eq!(
            cox_grid.cells[1].absence_class,
            GridAbsenceCode::A2LookedSensitiveNothing
        );
        assert_eq!(
            cox_grid.cells[2].absence_class,
            GridAbsenceCode::A3FoundSubEconomic
        );
        assert_eq!(
            cox_grid.cells[3].absence_class,
            GridAbsenceCode::A4EffortSuspectedUnrecorded
        );
        // Exact H^{-1} extraction populates positive diagonal variances and spatial off-diagonals.
        for c in &cox_grid.cells {
            assert!(c.laplace_log_intensity_var.value() > 0.0);
        }
        assert!(
            !cox_grid.off_diagonal_covariances.is_empty(),
            "SPDE spatial field must produce non-zero off-diagonal Laplace covariances"
        );
        assert_eq!(
            cox_grid.source_certificate_digest,
            fit.certificate.certificate_digest
        );

        let st_grid = fit
            .to_posterior_grid("CARLIN-3X2-ST", GridSearchMode::SingleTarget)
            .expect("single-target grid");
        let sum_p: f64 = st_grid
            .cells
            .iter()
            .map(|c| c.prior_presence_prob.value())
            .sum();
        assert!((sum_p - 1.0).abs() <= 1.0e-12);

        // Uncertified fit must be refused fail-closed with FMINE-REF-207.
        fit.certificate.converged = false;
        let err = fit
            .to_posterior_grid("BAD-FIT", GridSearchMode::CoxRegional)
            .unwrap_err();
        assert_eq!(
            err.code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );

        // Canonical §11.3 precedence: observed deposit under Low/Unknown coverage classifies as A3, not A4.
        fit.certificate.converged = true;
        fit.observed_deposits[3] = 1;
        let prec_grid = fit
            .to_posterior_grid("CARLIN-A3-PREC", GridSearchMode::CoxRegional)
            .expect("precedence grid");
        assert_eq!(
            prec_grid.cells[3].absence_class,
            GridAbsenceCode::A3FoundSubEconomic
        );
    }
}
