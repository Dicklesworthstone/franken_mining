//! Typed slope validation statistics (`GB-11`, `E354`, `E355`, `E358`) and `Estimator::Luc` validity domain
//! (`E353`, `BD-298`, plan §13.1 & §13.3).
//!
//! Determinism: BitwisePortable (`+ − × ÷` and `fmine_core::det::sqrt`; every sum runs in slice order).
//!
//! Public functions obey `L-6` (no bare `f64` parameters in `pub fn` signatures).

use fmine_core::det;

use crate::GeostatError;
use crate::model::Model;

/// Wrapper for constructing a typed slope or threshold value without exposing bare `f64` parameters (`L-6`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlopeScalar(pub f64);

/// Cut-off grade threshold in physical units (same units as `ValidationPair::truth` and `estimate`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradeCutoff(pub f64);

/// Distance in metres (used for data spacing, variogram range, and panel distance checks in `LucDomainMetrics`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceM(pub f64);

/// True-on-estimate regression slope $b = \operatorname{Cov}(Z, Z^*) / \operatorname{Var}(Z^*)$ (`GB-11`, `E354`).
///
/// Distinct from [`RmaSlope`] at the type level so a Reduced Major Axis slope cannot be compared against a
/// regression-slope threshold (`E354`, `E355`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegressionSlope(f64);

impl RegressionSlope {
    /// Construct a validated regression slope.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `raw` is not finite.
    pub fn new(raw: SlopeScalar) -> Result<Self, GeostatError> {
        if !raw.0.is_finite() {
            return Err(GeostatError::invalid(
                "validation.regression_slope",
                format!("{} is not finite", raw.0),
            ));
        }
        Ok(Self(raw.0))
    }

    /// Underlying numeric slope $b$.
    #[must_use]
    pub const fn value(self) -> f64 {
        self.0
    }
}

/// Reduced Major Axis (RMA) slope $\operatorname{sign}(\operatorname{Cov}(Z, Z^*)) \cdot \sigma_Z / \sigma_{Z^*}$
/// (`E354`, `E355`).
///
/// An estimator that restores SMU variance (e.g. LUC or a single realization) has $|\text{RMA}| \approx 1$ even
/// when local correlation $\rho(Z, Z^*)$ is poor and true regression slope $b = \rho \cdot \sigma_Z / \sigma_{Z^*}$
/// has collapsed. Comparing an [`RmaSlope`] against a [`RegressionSlopeThreshold`] is therefore rejected at compile
/// time and by [`check_slope_against_regression_threshold`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RmaSlope(f64);

impl RmaSlope {
    /// Construct a validated RMA slope.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `raw` is not finite.
    pub fn new(raw: SlopeScalar) -> Result<Self, GeostatError> {
        if !raw.0.is_finite() {
            return Err(GeostatError::invalid(
                "validation.rma_slope",
                format!("{} is not finite", raw.0),
            ));
        }
        Ok(Self(raw.0))
    }

    /// Underlying numeric RMA slope.
    #[must_use]
    pub const fn value(self) -> f64 {
        self.0
    }
}

/// Tagged union of the two slope kinds (`plan §13.3`: `slope { kind: RegressionTrueOnEstimate | Rma }`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TypedSlope {
    /// Conditional-bias regression slope of truth $Z$ on estimate $Z^*$.
    RegressionTrueOnEstimate(RegressionSlope),
    /// Reduced Major Axis slope $\operatorname{sign}(\operatorname{Cov}) \cdot \sigma_Z / \sigma_{Z^*}$.
    Rma(RmaSlope),
}

/// Minimum acceptable true-on-estimate regression slope threshold (`GB-11` default `0.95`).
///
/// Accepts ONLY [`RegressionSlope`]; comparing an [`RmaSlope`] fails to compile (`BD-298`, `E354`, `E355`):
///
/// ```
/// use fmine_geostat::validate::{RegressionSlope, RegressionSlopeThreshold, SlopeScalar};
///
/// let threshold = RegressionSlopeThreshold::GB11_DEFAULT;
/// let b = RegressionSlope::new(SlopeScalar(0.96)).unwrap();
/// assert!(threshold.is_met_by(b));
/// ```
///
/// Passing an [`RmaSlope`] is a compile-time error:
///
/// ```compile_fail
/// use fmine_geostat::validate::{RegressionSlopeThreshold, RmaSlope, SlopeScalar};
///
/// let threshold = RegressionSlopeThreshold::GB11_DEFAULT;
/// let rma = RmaSlope::new(SlopeScalar(1.0)).unwrap();
/// let _ = threshold.is_met_by(rma);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegressionSlopeThreshold(f64);

impl RegressionSlopeThreshold {
    /// Plan §13.1 `GB-11` flip threshold ($b \ge 0.95$).
    pub const GB11_DEFAULT: Self = Self(0.95);

    /// Construct a validated regression-slope threshold (strictly positive and finite).
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `min_slope` is not finite or `<= 0`.
    pub fn new(min_slope: SlopeScalar) -> Result<Self, GeostatError> {
        if !(min_slope.0.is_finite() && min_slope.0 > 0.0) {
            return Err(GeostatError::invalid(
                "validation.min_regression_slope",
                format!("{} must be positive and finite", min_slope.0),
            ));
        }
        Ok(Self(min_slope.0))
    }

    /// Underlying threshold value.
    #[must_use]
    pub const fn min_value(self) -> f64 {
        self.0
    }

    /// Returns `true` iff `slope >= self` (accepts ONLY [`RegressionSlope`]).
    #[must_use]
    pub fn is_met_by(self, slope: RegressionSlope) -> bool {
        slope.value() >= self.0
    }
}

/// Runtime validation lint (`BD-298`, `E354`, `E355`): refuses comparing an [`RmaSlope`] against a
/// [`RegressionSlopeThreshold`].
///
/// # Errors
/// [`GeostatError::Invalid`] (`FMINE-REF-109`) when `slope` is [`TypedSlope::Rma`].
pub fn check_slope_against_regression_threshold(
    slope: TypedSlope,
    threshold: RegressionSlopeThreshold,
) -> Result<bool, GeostatError> {
    match slope {
        TypedSlope::RegressionTrueOnEstimate(b) => Ok(threshold.is_met_by(b)),
        TypedSlope::Rma(rma) => Err(GeostatError::invalid(
            "validation.slope",
            format!(
                "refused RMA-vs-regression comparison: RMA slope ({:.4}) cannot be tested against regression-slope threshold ({:.4}) (E354, E355)",
                rma.value(),
                threshold.min_value()
            ),
        )),
    }
}

/// One paired block/panel observation of truth $Z$ (e.g. grade control or synthetic truth) and estimate $Z^*$.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValidationPair {
    /// True grade/value $Z$ on the block support.
    pub truth: f64,
    /// Estimated grade/value $Z^*$ on the same support.
    pub estimate: f64,
    /// Dry mass weight of the block, t (must be strictly positive and finite; `1.0` for equal-mass blocks).
    pub mass_t: f64,
}

/// Grade–tonnage deviation at one registered cut-off grade (`BD-298`, plan §13.1 & §13.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutoffDeviation {
    /// Registered cut-off threshold.
    pub cutoff: GradeCutoff,
    /// Total mass of blocks with `truth >= cutoff`, t.
    pub true_tonnes: f64,
    /// Total mass of blocks with `estimate >= cutoff`, t.
    pub estimated_tonnes: f64,
    /// Relative tonnage error `(estimated - true) / true`; `None` when `true_tonnes == 0`.
    pub tonnage_rel_error: Option<f64>,
    /// True contained metal in blocks with `truth >= cutoff`.
    pub true_metal: f64,
    /// Estimated contained metal in blocks with `estimate >= cutoff`.
    pub estimated_metal: f64,
    /// Relative metal error `(estimated - true) / true`; `None` when `true_metal == 0`.
    pub metal_rel_error: Option<f64>,
    /// True mass-weighted mean grade of blocks with `truth >= cutoff`.
    pub true_mean_grade_above: Option<f64>,
    /// Estimated mass-weighted mean grade of blocks with `estimate >= cutoff`.
    pub estimated_mean_grade_above: Option<f64>,
    /// Information-effect truth: true contained metal inside blocks selected by `estimate >= cutoff`.
    pub selected_true_metal: f64,
    /// Information-effect delivered grade: true mass-weighted grade of blocks selected by `estimate >= cutoff`.
    pub selected_true_grade: Option<f64>,
}

/// Mass-weighted validation statistics of an estimator against truth (`BD-298`, plan §13.3).
#[derive(Clone, Debug, PartialEq)]
pub struct ValidationStats {
    /// Number of paired blocks.
    pub count: usize,
    /// Total dry mass $\sum m_i$, t.
    pub total_mass_t: f64,
    /// Mass-weighted mean truth $\bar{Z}$.
    pub mean_truth: f64,
    /// Mass-weighted mean estimate $\bar{Z}^*$.
    pub mean_estimate: f64,
    /// Mean estimation bias $\bar{Z}^* - \bar{Z}$.
    pub mean_bias: f64,
    /// Relative bias $(\bar{Z}^* - \bar{Z}) / \bar{Z}$; `None` when $\bar{Z} == 0$.
    pub relative_bias: Option<f64>,
    /// Mass-weighted standard deviation of truth $\sigma_Z$.
    pub std_truth: f64,
    /// Mass-weighted standard deviation of estimate $\sigma_{Z^*}$.
    pub std_estimate: f64,
    /// True-on-estimate regression slope $b = \operatorname{Cov}(Z, Z^*) / \operatorname{Var}(Z^*)$.
    pub slope_regression: RegressionSlope,
    /// Reduced Major Axis slope $\operatorname{sign}(\operatorname{Cov}) \cdot \sigma_Z / \sigma_{Z^*}$.
    pub slope_rma: RmaSlope,
    /// Pearson correlation $\rho(Z, Z^*) = \operatorname{Cov}(Z, Z^*) / (\sigma_Z \sigma_{Z^*})$.
    pub rho: f64,
    /// Estimate-to-truth dispersion ratio $\sigma_{Z^*} / \sigma_Z$ (`< 1` indicates smoothing).
    pub variance_ratio: f64,
    /// Kriging efficiency against known truth, $KE = 1 - \operatorname{MSE}(Z, Z^*) / \operatorname{Var}(Z)$.
    pub kriging_efficiency: f64,
    /// Grade–tonnage and information-effect deviations at each registered cut-off.
    pub cutoff_deviations: Vec<CutoffDeviation>,
}

/// Policy thresholds for the `GB-11` adequacy flip test (plan §13.1 & §13.3, `BD-298`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValidationPolicy {
    /// Minimum true-on-estimate regression slope $b$ (default `0.95` per `GB-11`).
    pub min_regression_slope: RegressionSlopeThreshold,
    /// Minimum Pearson correlation $\rho(Z, Z^*)$ (must be in `(0, 1]`).
    pub min_rho: f64,
    /// Minimum dispersion ratio $\sigma_{Z^*} / \sigma_Z$ (flags excessive smoothing such as `0.45` in `E358`).
    pub min_variance_ratio: f64,
    /// Maximum dispersion ratio $\sigma_{Z^*} / \sigma_Z$ (flags over-dispersion).
    pub max_variance_ratio: f64,
    /// Maximum allowed absolute relative tonnage error at any registered cut-off.
    pub max_cutoff_tonnage_rel_error: f64,
    /// Maximum allowed absolute relative metal error at any registered cut-off.
    pub max_cutoff_metal_rel_error: f64,
}

impl ValidationPolicy {
    /// Standard `GB-11` adequacy policy (`b >= 0.95`, `rho >= 0.75`, `0.75 <= sigma_Z*/sigma_Z <= 1.15`,
    /// cut-off tonnage & metal error `<= 10%`).
    pub const GB11_STANDARD: Self = Self {
        min_regression_slope: RegressionSlopeThreshold::GB11_DEFAULT,
        min_rho: 0.75,
        min_variance_ratio: 0.75,
        max_variance_ratio: 1.15,
        max_cutoff_tonnage_rel_error: 0.10,
        max_cutoff_metal_rel_error: 0.10,
    };

    /// Validate policy bounds.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if any threshold lies outside its valid domain.
    pub fn check(&self) -> Result<(), GeostatError> {
        if !(self.min_rho.is_finite() && self.min_rho > 0.0 && self.min_rho <= 1.0) {
            return Err(GeostatError::invalid(
                "validation.policy.min_rho",
                format!("{} must be in (0, 1]", self.min_rho),
            ));
        }
        if !(self.min_variance_ratio.is_finite()
            && self.max_variance_ratio.is_finite()
            && self.min_variance_ratio > 0.0
            && self.min_variance_ratio <= self.max_variance_ratio)
        {
            return Err(GeostatError::invalid(
                "validation.policy.variance_ratio",
                format!(
                    "range [{}, {}] must satisfy 0 < min <= max",
                    self.min_variance_ratio, self.max_variance_ratio
                ),
            ));
        }
        for (name, v) in [
            (
                "validation.policy.max_cutoff_tonnage_rel_error",
                self.max_cutoff_tonnage_rel_error,
            ),
            (
                "validation.policy.max_cutoff_metal_rel_error",
                self.max_cutoff_metal_rel_error,
            ),
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(GeostatError::invalid(
                    name,
                    format!("{v} must be finite and non-negative"),
                ));
            }
        }
        Ok(())
    }
}

/// Specific reason a kriged or single-realization estimate failed the `GB-11` adequacy check.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ValidationFailureReason {
    /// Regression slope $b$ fell below policy minimum.
    RegressionSlopeBelowThreshold { actual: f64, minimum: f64 },
    /// Local correlation $\rho(Z, Z^*)$ fell below policy minimum ("slope alone is not enough", `E357`, `E358`).
    CorrelationBelowThreshold { actual: f64, minimum: f64 },
    /// Dispersion ratio $\sigma_{Z^*} / \sigma_Z$ outside policy bounds (smoothing or over-dispersion).
    VarianceRatioOutOfRange { actual: f64, min: f64, max: f64 },
    /// Tonnage above cut-off deviated by more than the policy tolerance (or true tonnes were zero while
    /// estimated tonnes were positive).
    CutoffTonnageDeviationExceeded {
        cutoff: f64,
        rel_error: f64,
        max_allowed: f64,
    },
    /// Contained metal above cut-off deviated by more than the policy tolerance.
    CutoffMetalDeviationExceeded {
        cutoff: f64,
        rel_error: f64,
        max_allowed: f64,
    },
}

/// Adequacy verdict for an estimator on a domain (`GB-11`, `BD-298`).
#[derive(Clone, Debug, PartialEq)]
pub enum ValidationVerdict {
    /// Regression slope, correlation, dispersion ratio, and cut-off grade–tonnage all meet policy.
    Adequate,
    /// One or more `GB-11` criteria failed; simulation / change-of-support modelling is required.
    Inadequate {
        /// Every failed criterion, in deterministic check order.
        reasons: Vec<ValidationFailureReason>,
    },
}

impl ValidationStats {
    /// Compute exact mass-weighted validation statistics over paired `(truth, estimate, mass_t)` blocks and
    /// registered `cutoffs`.
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] if fewer than 2 pairs are provided, any value is non-finite, any `mass_t <= 0`,
    ///   or any cutoff is non-finite.
    /// - [`GeostatError::NotObservable`] if either truth or estimate has zero variance (slope and $\rho$ undefined).
    pub fn compute(
        pairs: &[ValidationPair],
        cutoffs: &[GradeCutoff],
    ) -> Result<Self, GeostatError> {
        if pairs.len() < 2 {
            return Err(GeostatError::invalid(
                "validation.pairs",
                format!("{} pairs; at least 2 required", pairs.len()),
            ));
        }
        for (i, p) in pairs.iter().enumerate() {
            if !p.truth.is_finite() {
                return Err(GeostatError::invalid(
                    format!("validation.pairs[{i}].truth"),
                    format!("{} is not finite", p.truth),
                ));
            }
            if !p.estimate.is_finite() {
                return Err(GeostatError::invalid(
                    format!("validation.pairs[{i}].estimate"),
                    format!("{} is not finite", p.estimate),
                ));
            }
            if !(p.mass_t.is_finite() && p.mass_t > 0.0) {
                return Err(GeostatError::invalid(
                    format!("validation.pairs[{i}].mass_t"),
                    format!("{} must be positive and finite", p.mass_t),
                ));
            }
        }
        for (i, c) in cutoffs.iter().enumerate() {
            if !c.0.is_finite() {
                return Err(GeostatError::invalid(
                    format!("validation.cutoffs[{i}]"),
                    format!("{} is not finite", c.0),
                ));
            }
        }

        let mut total_mass_t = 0.0;
        let mut sum_z = 0.0;
        let mut sum_zhat = 0.0;
        for p in pairs {
            total_mass_t += p.mass_t;
            sum_z += p.mass_t * p.truth;
            sum_zhat += p.mass_t * p.estimate;
        }
        let mean_truth = sum_z / total_mass_t;
        let mean_estimate = sum_zhat / total_mass_t;
        let mean_bias = mean_estimate - mean_truth;
        let relative_bias = if mean_truth == 0.0 {
            None
        } else {
            Some(mean_bias / mean_truth)
        };

        let mut var_z_num = 0.0;
        let mut var_zhat_num = 0.0;
        let mut cov_num = 0.0;
        let mut mse_num = 0.0;
        for p in pairs {
            let dz = p.truth - mean_truth;
            let dzhat = p.estimate - mean_estimate;
            let err = p.estimate - p.truth;
            var_z_num += p.mass_t * dz * dz;
            var_zhat_num += p.mass_t * dzhat * dzhat;
            cov_num += p.mass_t * dz * dzhat;
            mse_num += p.mass_t * err * err;
        }

        let var_z = var_z_num / total_mass_t;
        let var_zhat = var_zhat_num / total_mass_t;
        let cov = cov_num / total_mass_t;
        let mse = mse_num / total_mass_t;

        if !(total_mass_t.is_finite()
            && mean_truth.is_finite()
            && mean_estimate.is_finite()
            && var_z.is_finite()
            && var_zhat.is_finite()
            && cov.is_finite()
            && mse.is_finite())
        {
            return Err(GeostatError::NoConvergence {
                detail: "validation moment accumulation overflowed finite f64 range".to_string(),
            });
        }
        if var_z <= 0.0 {
            return Err(GeostatError::not_observable(
                "true block values have zero variance; correlation and variance ratio are undefined",
            ));
        }
        if var_zhat <= 0.0 {
            return Err(GeostatError::not_observable(
                "estimated block values have zero variance; regression slope, RMA slope and correlation are undefined",
            ));
        }

        let std_truth = det::sqrt(var_z);
        let std_estimate = det::sqrt(var_zhat);
        let std_prod = std_truth * std_estimate;
        if !(std_prod.is_finite() && std_prod > 0.0) {
            return Err(GeostatError::NoConvergence {
                detail:
                    "validation standard-deviation product underflowed or overflowed finite range"
                        .to_string(),
            });
        }
        let slope_regression = RegressionSlope(cov / var_zhat);
        let rma_sign = if cov < 0.0 { -1.0 } else { 1.0 };
        let slope_rma = RmaSlope(rma_sign * (std_truth / std_estimate));
        let rho = (cov / std_prod).clamp(-1.0, 1.0);
        let variance_ratio = std_estimate / std_truth;
        let kriging_efficiency = 1.0 - mse / var_z;

        let mut cutoff_deviations = Vec::with_capacity(cutoffs.len());
        for &cutoff in cutoffs {
            let mut true_tonnes = 0.0;
            let mut estimated_tonnes = 0.0;
            let mut true_metal = 0.0;
            let mut estimated_metal = 0.0;
            let mut selected_true_metal = 0.0;

            for p in pairs {
                if p.truth >= cutoff.0 {
                    true_tonnes += p.mass_t;
                    true_metal += p.mass_t * p.truth;
                }
                if p.estimate >= cutoff.0 {
                    estimated_tonnes += p.mass_t;
                    estimated_metal += p.mass_t * p.estimate;
                    selected_true_metal += p.mass_t * p.truth;
                }
            }

            let tonnage_rel_error = if true_tonnes > 0.0 {
                Some((estimated_tonnes - true_tonnes) / true_tonnes)
            } else {
                None
            };
            let metal_rel_error = if true_metal != 0.0 {
                Some((estimated_metal - true_metal) / true_metal)
            } else {
                None
            };
            let true_mean_grade_above = if true_tonnes > 0.0 {
                Some(true_metal / true_tonnes)
            } else {
                None
            };
            let estimated_mean_grade_above = if estimated_tonnes > 0.0 {
                Some(estimated_metal / estimated_tonnes)
            } else {
                None
            };
            let selected_true_grade = if estimated_tonnes > 0.0 {
                Some(selected_true_metal / estimated_tonnes)
            } else {
                None
            };

            cutoff_deviations.push(CutoffDeviation {
                cutoff,
                true_tonnes,
                estimated_tonnes,
                tonnage_rel_error,
                true_metal,
                estimated_metal,
                metal_rel_error,
                true_mean_grade_above,
                estimated_mean_grade_above,
                selected_true_metal,
                selected_true_grade,
            });
        }

        Ok(Self {
            count: pairs.len(),
            total_mass_t,
            mean_truth,
            mean_estimate,
            mean_bias,
            relative_bias,
            std_truth,
            std_estimate,
            slope_regression,
            slope_rma,
            rho,
            variance_ratio,
            kriging_efficiency,
            cutoff_deviations,
        })
    }

    /// Evaluate the `GB-11` adequacy flip criteria against `policy`.
    ///
    /// Explicitly checks slope $b$, correlation $\rho(Z, Z^*)$, dispersion ratio $\sigma_{Z^*}/\sigma_Z$, and
    /// grade–tonnage deviations at every registered cut-off so that high slope alone cannot hide smoothing or
    /// poor local correlation (`E357`, `E358`).
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if `policy` itself has invalid bounds.
    pub fn evaluate(&self, policy: &ValidationPolicy) -> Result<ValidationVerdict, GeostatError> {
        policy.check()?;
        let mut reasons = Vec::new();

        if !policy.min_regression_slope.is_met_by(self.slope_regression) {
            reasons.push(ValidationFailureReason::RegressionSlopeBelowThreshold {
                actual: self.slope_regression.value(),
                minimum: policy.min_regression_slope.min_value(),
            });
        }
        if self.rho < policy.min_rho {
            reasons.push(ValidationFailureReason::CorrelationBelowThreshold {
                actual: self.rho,
                minimum: policy.min_rho,
            });
        }
        if self.variance_ratio < policy.min_variance_ratio
            || self.variance_ratio > policy.max_variance_ratio
        {
            reasons.push(ValidationFailureReason::VarianceRatioOutOfRange {
                actual: self.variance_ratio,
                min: policy.min_variance_ratio,
                max: policy.max_variance_ratio,
            });
        }
        for dev in &self.cutoff_deviations {
            match dev.tonnage_rel_error {
                Some(err) if err.abs() > policy.max_cutoff_tonnage_rel_error => {
                    reasons.push(ValidationFailureReason::CutoffTonnageDeviationExceeded {
                        cutoff: dev.cutoff.0,
                        rel_error: err,
                        max_allowed: policy.max_cutoff_tonnage_rel_error,
                    });
                }
                None if dev.estimated_tonnes > 0.0 => {
                    reasons.push(ValidationFailureReason::CutoffTonnageDeviationExceeded {
                        cutoff: dev.cutoff.0,
                        rel_error: f64::INFINITY,
                        max_allowed: policy.max_cutoff_tonnage_rel_error,
                    });
                }
                _ => {}
            }
            match dev.metal_rel_error {
                Some(err) if err.abs() > policy.max_cutoff_metal_rel_error => {
                    reasons.push(ValidationFailureReason::CutoffMetalDeviationExceeded {
                        cutoff: dev.cutoff.0,
                        rel_error: err,
                        max_allowed: policy.max_cutoff_metal_rel_error,
                    });
                }
                None if dev.estimated_metal != 0.0 => {
                    reasons.push(ValidationFailureReason::CutoffMetalDeviationExceeded {
                        cutoff: dev.cutoff.0,
                        rel_error: f64::INFINITY,
                        max_allowed: policy.max_cutoff_metal_rel_error,
                    });
                }
                _ => {}
            }
        }

        if reasons.is_empty() {
            Ok(ValidationVerdict::Adequate)
        } else {
            Ok(ValidationVerdict::Inadequate { reasons })
        }
    }
}

/// Estimator family descriptor (plan §13.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EstimatorKind {
    /// Declared ordinary kriging (`BD-238`).
    DeclaredOk,
    /// Simple kriging (`BD-239`).
    Sk,
    /// E-type mean of conditional simulations.
    Etype,
    /// Localised Uniform Conditioning (`E352`, `E353`; governed by [`LucValidityDomain`]).
    Luc,
    /// Uniform Conditioning (panel-scale recoverable resource parity path).
    Uc,
    /// Discrete Gaussian Model (change-of-support parity path).
    Dgm,
}

/// Validity domain for `Estimator::Luc` (`BD-298`, plan §13.3, Abzalov 2006 `E353`).
///
/// LUC is valid only in low-nugget domains whose drill spacing is tight relative to the variogram range,
/// whose conditioning data are close to the panel, and that do not suffer a panel border effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LucValidityDomain {
    /// Maximum allowed nugget-to-total-sill ratio $c_0 / C(0) \in (0, 1)$.
    pub max_nugget_sill_ratio: f64,
    /// Maximum allowed ratio of nominal drill spacing to effective variogram range.
    pub max_spacing_to_range_ratio: f64,
    /// Maximum allowed ratio of data-to-panel distance to effective variogram range.
    pub max_panel_distance_ratio: f64,
    /// Whether panels flagged with a border effect are admitted (default `false`).
    pub allow_border_effect: bool,
}

impl LucValidityDomain {
    /// Default Abzalov (2006) `E353` validity domain for Localised Uniform Conditioning.
    pub const ABZALOV_DEFAULT: Self = Self {
        max_nugget_sill_ratio: 0.35,
        max_spacing_to_range_ratio: 0.75,
        max_panel_distance_ratio: 1.0,
        allow_border_effect: false,
    };

    /// Validate domain thresholds.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if any ratio bound is outside its valid domain.
    pub fn check_bounds(&self) -> Result<(), GeostatError> {
        if !(self.max_nugget_sill_ratio.is_finite()
            && self.max_nugget_sill_ratio >= 0.0
            && self.max_nugget_sill_ratio < 1.0)
        {
            return Err(GeostatError::invalid(
                "luc.validity.max_nugget_sill_ratio",
                format!("{} must be in [0, 1)", self.max_nugget_sill_ratio),
            ));
        }
        for (name, v) in [
            (
                "luc.validity.max_spacing_to_range_ratio",
                self.max_spacing_to_range_ratio,
            ),
            (
                "luc.validity.max_panel_distance_ratio",
                self.max_panel_distance_ratio,
            ),
        ] {
            if !(v.is_finite() && v > 0.0) {
                return Err(GeostatError::invalid(
                    name,
                    format!("{v} must be positive and finite"),
                ));
            }
        }
        Ok(())
    }

    /// Evaluate whether `metrics` lie inside this `Estimator::Luc` validity domain (`E353`).
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if either the domain thresholds or `metrics` contain non-finite or
    /// out-of-range values.
    pub fn evaluate(&self, metrics: &LucDomainMetrics) -> Result<ValidityVerdict, GeostatError> {
        self.check_bounds()?;
        metrics.check()?;

        let mut violations = Vec::new();
        if metrics.nugget_sill_ratio > self.max_nugget_sill_ratio {
            violations.push(LucViolation::HighNuggetRatio {
                actual: metrics.nugget_sill_ratio,
                max_allowed: self.max_nugget_sill_ratio,
            });
        }
        if metrics.spacing_to_range_ratio > self.max_spacing_to_range_ratio {
            violations.push(LucViolation::SparseDataRelativeToRange {
                actual: metrics.spacing_to_range_ratio,
                max_allowed: self.max_spacing_to_range_ratio,
            });
        }
        if metrics.panel_distance_ratio > self.max_panel_distance_ratio {
            violations.push(LucViolation::RemoteDataFromPanel {
                actual: metrics.panel_distance_ratio,
                max_allowed: self.max_panel_distance_ratio,
            });
        }
        if metrics.border_effect && !self.allow_border_effect {
            violations.push(LucViolation::BorderEffectPresent);
        }

        if violations.is_empty() {
            Ok(ValidityVerdict::InsideValidity)
        } else {
            Ok(ValidityVerdict::OutsideValidity { violations })
        }
    }

    /// Strict gate: returns `Ok(())` inside validity, or refuses with [`GeostatError::OutsideValidity`]
    /// (`FMINE-REF-203`) outside validity.
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] if thresholds or metrics are invalid.
    /// - [`GeostatError::OutsideValidity`] (`FMINE-REF-203`) if any LUC validity condition fails.
    pub fn require_valid(&self, metrics: &LucDomainMetrics) -> Result<(), GeostatError> {
        match self.evaluate(metrics)? {
            ValidityVerdict::InsideValidity => Ok(()),
            ValidityVerdict::OutsideValidity { violations } => {
                let summary: Vec<String> = violations
                    .iter()
                    .map(|v| match v {
                        LucViolation::HighNuggetRatio {
                            actual,
                            max_allowed,
                        } => {
                            format!("nugget/sill {actual:.3} > {max_allowed:.3}")
                        }
                        LucViolation::SparseDataRelativeToRange {
                            actual,
                            max_allowed,
                        } => {
                            format!("spacing/range {actual:.3} > {max_allowed:.3}")
                        }
                        LucViolation::RemoteDataFromPanel {
                            actual,
                            max_allowed,
                        } => {
                            format!("panel_distance/range {actual:.3} > {max_allowed:.3}")
                        }
                        LucViolation::BorderEffectPresent => {
                            "panel border effect present".to_string()
                        }
                    })
                    .collect();
                Err(GeostatError::outside_validity(format!(
                    "Estimator::Luc outside ValidityDomain (E353): {}",
                    summary.join("; ")
                )))
            }
        }
    }
}

/// Measured domain and panel geometry indicators for `Estimator::Luc` (`E353`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LucDomainMetrics {
    /// Nugget-to-total-sill ratio $c_0 / C(0) \in [0, 1]$.
    pub nugget_sill_ratio: f64,
    /// Ratio of nominal drill spacing to effective variogram range (`>= 0`).
    pub spacing_to_range_ratio: f64,
    /// Ratio of data-to-panel distance to effective variogram range (`>= 0`).
    pub panel_distance_ratio: f64,
    /// `true` when the panel sits on a domain boundary / extrapolation fringe (border effect).
    pub border_effect: bool,
}

impl LucDomainMetrics {
    /// Derive [`LucDomainMetrics`] directly from a fitted variogram [`Model`] and measured spacing/panel distances.
    ///
    /// Uses the sill-weighted geometric-mean anisotropic range across the model's nested structures as the
    /// conservative effective range (refusing a pure-nugget model with `NotObservable`, since LUC requires
    /// structured continuity).
    ///
    /// # Errors
    /// - [`GeostatError::Invalid`] for zero-sill model or negative/non-finite distances.
    /// - [`GeostatError::NotObservable`] if the model has no positive-sill nested structures (pure nugget).
    pub fn from_model(
        model: &Model,
        data_spacing: DistanceM,
        data_to_panel: DistanceM,
        border_effect: bool,
    ) -> Result<Self, GeostatError> {
        let total_sill = model.sill();
        if !(total_sill.is_finite() && total_sill > 0.0) {
            return Err(GeostatError::invalid(
                "luc.model",
                "model has zero total sill",
            ));
        }
        if !(data_spacing.0.is_finite() && data_spacing.0 >= 0.0) {
            return Err(GeostatError::invalid(
                "luc.data_spacing",
                format!("{} must be finite and non-negative", data_spacing.0),
            ));
        }
        if !(data_to_panel.0.is_finite() && data_to_panel.0 >= 0.0) {
            return Err(GeostatError::invalid(
                "luc.data_to_panel",
                format!("{} must be finite and non-negative", data_to_panel.0),
            ));
        }
        let mut struct_sill = 0.0;
        let mut weighted_range = 0.0;
        for s in model.structures() {
            if s.sill > 0.0 {
                struct_sill += s.sill;
                // Conservative effective range: geometric mean of the three anisotropic ranges.
                let eff = det::exp(
                    (det::ln(s.ranges.major_m)
                        + det::ln(s.ranges.semi_m)
                        + det::ln(s.ranges.minor_m))
                        / 3.0,
                );
                weighted_range += s.sill * eff;
            }
        }
        if struct_sill <= 0.0 {
            return Err(GeostatError::not_observable(
                "pure-nugget model has no structured variogram range for Estimator::Luc",
            ));
        }
        let effective_range = weighted_range / struct_sill;
        Ok(Self {
            nugget_sill_ratio: model.nugget() / total_sill,
            spacing_to_range_ratio: data_spacing.0 / effective_range,
            panel_distance_ratio: data_to_panel.0 / effective_range,
            border_effect,
        })
    }

    fn check(&self) -> Result<(), GeostatError> {
        if !(self.nugget_sill_ratio.is_finite() && (0.0..=1.0).contains(&self.nugget_sill_ratio)) {
            return Err(GeostatError::invalid(
                "luc.metrics.nugget_sill_ratio",
                format!("{} must be in [0, 1]", self.nugget_sill_ratio),
            ));
        }
        for (name, v) in [
            (
                "luc.metrics.spacing_to_range_ratio",
                self.spacing_to_range_ratio,
            ),
            (
                "luc.metrics.panel_distance_ratio",
                self.panel_distance_ratio,
            ),
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(GeostatError::invalid(
                    name,
                    format!("{v} must be finite and non-negative"),
                ));
            }
        }
        Ok(())
    }
}

/// Specific `Estimator::Luc` validity violation (`E353`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LucViolation {
    /// Nugget-to-sill ratio exceeds the low-nugget ceiling.
    HighNuggetRatio { actual: f64, max_allowed: f64 },
    /// Drill spacing is too sparse relative to the variogram range.
    SparseDataRelativeToRange { actual: f64, max_allowed: f64 },
    /// Conditioning data are too remote from the target panel.
    RemoteDataFromPanel { actual: f64, max_allowed: f64 },
    /// Panel exhibits a domain border effect.
    BorderEffectPresent,
}

/// Validity verdict for `Estimator::Luc` (plan §13.3: renders `OutsideValidity` outside its domain).
#[derive(Clone, Debug, PartialEq)]
pub enum ValidityVerdict {
    /// All LUC validity-domain preconditions hold.
    InsideValidity,
    /// One or more LUC validity-domain preconditions failed (`OutsideValidity`).
    OutsideValidity {
        /// Violated bounds in deterministic check order.
        violations: Vec<LucViolation>,
    },
}
