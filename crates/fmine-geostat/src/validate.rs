//! Typed slope validation statistics (`GB-11`, `E354`, `E355`, `E358`) and `Estimator::Luc` validity domain
//! (`E353`, `BD-298`, plan §13.1 & §13.3).
//!
//! Determinism: BitwisePortable (`+ − × ÷` and `fmine_core::det::sqrt`; every sum runs in slice order).
//!
//! Public functions obey `L-6` (no bare `f64` parameters in `pub fn` signatures).

use fmine_core::det;

use crate::model::Model;
use crate::{
    ContainedMetal, Correlation, Dry, GeostatError, KrigingEfficiency, Length, Mass, Qty,
    RelativeError, SampleValue, SlopeUnit, VarianceRatio,
};

/// Wrapper for constructing a typed slope or threshold value without exposing bare `f64` parameters (`L-6`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlopeScalar(pub Qty<SlopeUnit>);

/// Cut-off grade threshold in physical units (same units as `ValidationPair::truth` and `estimate`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradeCutoff(pub Qty<SampleValue>);

/// Distance in metres (used for data spacing, variogram range, and panel distance checks in `LucDomainMetrics`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DistanceM(pub Qty<Length>);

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
        let v = raw.0.value();
        if !v.is_finite() {
            return Err(GeostatError::invalid(
                "validation.regression_slope",
                format!("{v} is not finite"),
            ));
        }
        Ok(Self(v))
    }

    /// Underlying numeric slope $b$.
    #[must_use]
    pub const fn value(self) -> Qty<SlopeUnit> {
        Qty::new(self.0)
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
        let v = raw.0.value();
        if !v.is_finite() {
            return Err(GeostatError::invalid(
                "validation.rma_slope",
                format!("{v} is not finite"),
            ));
        }
        Ok(Self(v))
    }

    /// Underlying numeric RMA slope.
    #[must_use]
    pub const fn value(self) -> Qty<SlopeUnit> {
        Qty::new(self.0)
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
/// use fmine_geostat::Qty;
/// use fmine_geostat::validate::{RegressionSlope, RegressionSlopeThreshold, SlopeScalar};
///
/// let threshold = RegressionSlopeThreshold::GB11_DEFAULT;
/// let b = RegressionSlope::new(SlopeScalar(Qty::new(0.96))).unwrap();
/// assert!(threshold.is_met_by(b));
/// ```
///
/// Passing an [`RmaSlope`] is a compile-time error:
///
/// ```compile_fail
/// use fmine_geostat::Qty;
/// use fmine_geostat::validate::{RegressionSlopeThreshold, RmaSlope, SlopeScalar};
///
/// let threshold = RegressionSlopeThreshold::GB11_DEFAULT;
/// let rma = RmaSlope::new(SlopeScalar(Qty::new(1.0))).unwrap();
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
        let v = min_slope.0.value();
        if !(v.is_finite() && v > 0.0) {
            return Err(GeostatError::invalid(
                "validation.min_regression_slope",
                format!("{v} must be positive and finite"),
            ));
        }
        Ok(Self(v))
    }

    /// Underlying threshold value.
    #[must_use]
    pub const fn min_value(self) -> Qty<SlopeUnit> {
        Qty::new(self.0)
    }

    /// Returns `true` iff `slope >= self` (accepts ONLY [`RegressionSlope`]).
    #[must_use]
    pub fn is_met_by(self, slope: RegressionSlope) -> bool {
        slope.0 >= self.0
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
                rma.0, threshold.0
            ),
        )),
    }
}

/// One paired block/panel observation of truth $Z$ (e.g. grade control or synthetic truth) and estimate $Z^*$.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValidationPair {
    /// True grade/value $Z$ on the block support.
    pub truth: Qty<SampleValue>,
    /// Estimated grade/value $Z^*$ on the same support.
    pub estimate: Qty<SampleValue>,
    /// Dry mass weight of the block, t (must be strictly positive and finite; `1.0` for equal-mass blocks).
    pub mass_t: Qty<Mass, Dry>,
}

/// Grade–tonnage deviation at one registered cut-off grade (`BD-298`, plan §13.1 & §13.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutoffDeviation {
    /// Registered cut-off threshold.
    pub cutoff: GradeCutoff,
    /// Total mass of blocks with `truth >= cutoff`, t.
    pub true_tonnes: Qty<Mass, Dry>,
    /// Total mass of blocks with `estimate >= cutoff`, t.
    pub estimated_tonnes: Qty<Mass, Dry>,
    /// Relative tonnage error `(estimated - true) / true`; `None` when `true_tonnes == 0`.
    pub tonnage_rel_error: Option<Qty<RelativeError>>,
    /// True contained metal in blocks with `truth >= cutoff`.
    pub true_metal: Qty<ContainedMetal>,
    /// Estimated contained metal in blocks with `estimate >= cutoff`.
    pub estimated_metal: Qty<ContainedMetal>,
    /// Relative metal error `(estimated - true) / true`; `None` when `true_metal == 0`.
    pub metal_rel_error: Option<Qty<RelativeError>>,
    /// True mass-weighted mean grade of blocks with `truth >= cutoff`.
    pub true_mean_grade_above: Option<Qty<SampleValue>>,
    /// Estimated mass-weighted mean grade of blocks with `estimate >= cutoff`.
    pub estimated_mean_grade_above: Option<Qty<SampleValue>>,
    /// Information-effect truth: true contained metal inside blocks selected by `estimate >= cutoff`.
    pub selected_true_metal: Qty<ContainedMetal>,
    /// Information-effect delivered grade: true mass-weighted grade of blocks selected by `estimate >= cutoff`.
    pub selected_true_grade: Option<Qty<SampleValue>>,
}

/// Mass-weighted validation statistics of an estimator against truth (`BD-298`, plan §13.3).
#[derive(Clone, Debug, PartialEq)]
pub struct ValidationStats {
    /// Number of paired blocks.
    pub count: usize,
    /// Total dry mass $\sum m_i$, t.
    pub total_mass_t: Qty<Mass, Dry>,
    /// Mass-weighted mean truth $\bar{Z}$.
    pub mean_truth: Qty<SampleValue>,
    /// Mass-weighted mean estimate $\bar{Z}^*$.
    pub mean_estimate: Qty<SampleValue>,
    /// Mean estimation bias $\bar{Z}^* - \bar{Z}$.
    pub mean_bias: Qty<SampleValue>,
    /// Relative bias $(\bar{Z}^* - \bar{Z}) / \bar{Z}$; `None` when $\bar{Z} == 0$.
    pub relative_bias: Option<Qty<RelativeError>>,
    /// Mass-weighted standard deviation of truth $\sigma_Z$.
    pub std_truth: Qty<SampleValue>,
    /// Mass-weighted standard deviation of estimate $\sigma_{Z^*}$.
    pub std_estimate: Qty<SampleValue>,
    /// True-on-estimate regression slope $b = \operatorname{Cov}(Z, Z^*) / \operatorname{Var}(Z^*)$.
    pub slope_regression: RegressionSlope,
    /// Reduced Major Axis slope $\operatorname{sign}(\operatorname{Cov}) \cdot \sigma_Z / \sigma_{Z^*}$.
    pub slope_rma: RmaSlope,
    /// Pearson correlation $\rho(Z, Z^*) = \operatorname{Cov}(Z, Z^*) / (\sigma_Z \sigma_{Z^*})$.
    pub rho: Qty<Correlation>,
    /// Estimate-to-truth dispersion ratio $\sigma_{Z^*} / \sigma_Z$ (`< 1` indicates smoothing).
    pub variance_ratio: Qty<VarianceRatio>,
    /// Kriging efficiency against known truth, $KE = 1 - \operatorname{MSE}(Z, Z^*) / \operatorname{Var}(Z)$.
    pub kriging_efficiency: Qty<KrigingEfficiency>,
    /// Grade–tonnage and information-effect deviations at each registered cut-off.
    pub cutoff_deviations: Vec<CutoffDeviation>,
}

/// Policy thresholds for the `GB-11` adequacy flip test (plan §13.1 & §13.3, `BD-298`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValidationPolicy {
    /// Minimum true-on-estimate regression slope $b$ (default `0.95` per `GB-11`).
    pub min_regression_slope: RegressionSlopeThreshold,
    /// Minimum Pearson correlation $\rho(Z, Z^*)$ (must be in `(0, 1]`).
    pub min_rho: Qty<Correlation>,
    /// Minimum dispersion ratio $\sigma_{Z^*} / \sigma_Z$ (flags excessive smoothing such as `0.45` in `E358`).
    pub min_variance_ratio: Qty<VarianceRatio>,
    /// Maximum dispersion ratio $\sigma_{Z^*} / \sigma_Z$ (flags over-dispersion).
    pub max_variance_ratio: Qty<VarianceRatio>,
    /// Maximum allowed absolute relative tonnage error at any registered cut-off.
    pub max_cutoff_tonnage_rel_error: Qty<RelativeError>,
    /// Maximum allowed absolute relative metal error at any registered cut-off.
    pub max_cutoff_metal_rel_error: Qty<RelativeError>,
}

impl ValidationPolicy {
    /// Standard `GB-11` adequacy policy (`b >= 0.95`, `rho >= 0.75`, `0.75 <= sigma_Z*/sigma_Z <= 1.15`,
    /// cut-off tonnage & metal error `<= 10%`).
    pub const GB11_STANDARD: Self = Self {
        min_regression_slope: RegressionSlopeThreshold::GB11_DEFAULT,
        min_rho: Qty::new(0.75),
        min_variance_ratio: Qty::new(0.75),
        max_variance_ratio: Qty::new(1.15),
        max_cutoff_tonnage_rel_error: Qty::new(0.10),
        max_cutoff_metal_rel_error: Qty::new(0.10),
    };

    /// Validate policy bounds.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if any threshold lies outside its valid domain.
    pub fn check(&self) -> Result<(), GeostatError> {
        let min_rho = self.min_rho.value();
        let min_vr = self.min_variance_ratio.value();
        let max_vr = self.max_variance_ratio.value();
        if !(min_rho.is_finite() && min_rho > 0.0 && min_rho <= 1.0) {
            return Err(GeostatError::invalid(
                "validation.policy.min_rho",
                format!("{min_rho} must be in (0, 1]"),
            ));
        }
        if !(min_vr.is_finite() && max_vr.is_finite() && min_vr > 0.0 && min_vr <= max_vr) {
            return Err(GeostatError::invalid(
                "validation.policy.variance_ratio",
                format!("range [{min_vr}, {max_vr}] must satisfy 0 < min <= max"),
            ));
        }
        for (name, v) in [
            (
                "validation.policy.max_cutoff_tonnage_rel_error",
                self.max_cutoff_tonnage_rel_error.value(),
            ),
            (
                "validation.policy.max_cutoff_metal_rel_error",
                self.max_cutoff_metal_rel_error.value(),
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
    RegressionSlopeBelowThreshold {
        actual: Qty<SlopeUnit>,
        minimum: Qty<SlopeUnit>,
    },
    /// Local correlation $\rho(Z, Z^*)$ fell below policy minimum ("slope alone is not enough", `E357`, `E358`).
    CorrelationBelowThreshold {
        actual: Qty<Correlation>,
        minimum: Qty<Correlation>,
    },
    /// Dispersion ratio $\sigma_{Z^*} / \sigma_Z$ outside policy bounds (smoothing or over-dispersion).
    VarianceRatioOutOfRange {
        actual: Qty<VarianceRatio>,
        min: Qty<VarianceRatio>,
        max: Qty<VarianceRatio>,
    },
    /// Tonnage above cut-off deviated by more than the policy tolerance (or true tonnes were zero while
    /// estimated tonnes were positive).
    CutoffTonnageDeviationExceeded {
        cutoff: Qty<SampleValue>,
        rel_error: Qty<RelativeError>,
        max_allowed: Qty<RelativeError>,
    },
    /// Contained metal above cut-off deviated by more than the policy tolerance.
    CutoffMetalDeviationExceeded {
        cutoff: Qty<SampleValue>,
        rel_error: Qty<RelativeError>,
        max_allowed: Qty<RelativeError>,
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
            let truth = p.truth.value();
            let estimate = p.estimate.value();
            let mass_t = p.mass_t.value();
            if !truth.is_finite() {
                return Err(GeostatError::invalid(
                    format!("validation.pairs[{i}].truth"),
                    format!("{truth} is not finite"),
                ));
            }
            if !estimate.is_finite() {
                return Err(GeostatError::invalid(
                    format!("validation.pairs[{i}].estimate"),
                    format!("{estimate} is not finite"),
                ));
            }
            if !(mass_t.is_finite() && mass_t > 0.0) {
                return Err(GeostatError::invalid(
                    format!("validation.pairs[{i}].mass_t"),
                    format!("{mass_t} must be positive and finite"),
                ));
            }
        }
        for (i, c) in cutoffs.iter().enumerate() {
            let cv = c.0.value();
            if !cv.is_finite() {
                return Err(GeostatError::invalid(
                    format!("validation.cutoffs[{i}]"),
                    format!("{cv} is not finite"),
                ));
            }
        }

        let mut total_mass_t = 0.0;
        let mut sum_z = 0.0;
        let mut sum_zhat = 0.0;
        for p in pairs {
            let m = p.mass_t.value();
            total_mass_t += m;
            sum_z += m * p.truth.value();
            sum_zhat += m * p.estimate.value();
        }
        let mean_truth = sum_z / total_mass_t;
        let mean_estimate = sum_zhat / total_mass_t;
        let mean_bias = mean_estimate - mean_truth;
        let relative_bias = if mean_truth == 0.0 {
            None
        } else {
            Some(Qty::new(mean_bias / mean_truth))
        };

        let mut var_z_num = 0.0;
        let mut var_zhat_num = 0.0;
        let mut cov_num = 0.0;
        let mut mse_num = 0.0;
        for p in pairs {
            let m = p.mass_t.value();
            let truth = p.truth.value();
            let estimate = p.estimate.value();
            let dz = truth - mean_truth;
            let dzhat = estimate - mean_estimate;
            let err = estimate - truth;
            var_z_num += m * dz * dz;
            var_zhat_num += m * dzhat * dzhat;
            cov_num += m * dz * dzhat;
            mse_num += m * err * err;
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
            let cv = cutoff.0.value();
            let mut true_tonnes = 0.0;
            let mut estimated_tonnes = 0.0;
            let mut true_metal = 0.0;
            let mut estimated_metal = 0.0;
            let mut selected_true_metal = 0.0;

            for p in pairs {
                let m = p.mass_t.value();
                let truth = p.truth.value();
                let estimate = p.estimate.value();
                if truth >= cv {
                    true_tonnes += m;
                    true_metal += m * truth;
                }
                if estimate >= cv {
                    estimated_tonnes += m;
                    estimated_metal += m * estimate;
                    selected_true_metal += m * truth;
                }
            }

            let tonnage_rel_error = if true_tonnes > 0.0 {
                Some(Qty::new((estimated_tonnes - true_tonnes) / true_tonnes))
            } else {
                None
            };
            let metal_rel_error = if true_metal != 0.0 {
                Some(Qty::new((estimated_metal - true_metal) / true_metal))
            } else {
                None
            };
            let true_mean_grade_above = if true_tonnes > 0.0 {
                Some(Qty::new(true_metal / true_tonnes))
            } else {
                None
            };
            let estimated_mean_grade_above = if estimated_tonnes > 0.0 {
                Some(Qty::new(estimated_metal / estimated_tonnes))
            } else {
                None
            };
            let selected_true_grade = if estimated_tonnes > 0.0 {
                Some(Qty::new(selected_true_metal / estimated_tonnes))
            } else {
                None
            };

            cutoff_deviations.push(CutoffDeviation {
                cutoff,
                true_tonnes: Qty::new(true_tonnes),
                estimated_tonnes: Qty::new(estimated_tonnes),
                tonnage_rel_error,
                true_metal: Qty::new(true_metal),
                estimated_metal: Qty::new(estimated_metal),
                metal_rel_error,
                true_mean_grade_above,
                estimated_mean_grade_above,
                selected_true_metal: Qty::new(selected_true_metal),
                selected_true_grade,
            });
        }

        Ok(Self {
            count: pairs.len(),
            total_mass_t: Qty::new(total_mass_t),
            mean_truth: Qty::new(mean_truth),
            mean_estimate: Qty::new(mean_estimate),
            mean_bias: Qty::new(mean_bias),
            relative_bias,
            std_truth: Qty::new(std_truth),
            std_estimate: Qty::new(std_estimate),
            slope_regression,
            slope_rma,
            rho: Qty::new(rho),
            variance_ratio: Qty::new(variance_ratio),
            kriging_efficiency: Qty::new(kriging_efficiency),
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
        if self.rho.value() < policy.min_rho.value() {
            reasons.push(ValidationFailureReason::CorrelationBelowThreshold {
                actual: self.rho,
                minimum: policy.min_rho,
            });
        }
        if self.variance_ratio.value() < policy.min_variance_ratio.value()
            || self.variance_ratio.value() > policy.max_variance_ratio.value()
        {
            reasons.push(ValidationFailureReason::VarianceRatioOutOfRange {
                actual: self.variance_ratio,
                min: policy.min_variance_ratio,
                max: policy.max_variance_ratio,
            });
        }
        for dev in &self.cutoff_deviations {
            match dev.tonnage_rel_error {
                Some(err) if err.value().abs() > policy.max_cutoff_tonnage_rel_error.value() => {
                    reasons.push(ValidationFailureReason::CutoffTonnageDeviationExceeded {
                        cutoff: dev.cutoff.0,
                        rel_error: err,
                        max_allowed: policy.max_cutoff_tonnage_rel_error,
                    });
                }
                None if dev.estimated_tonnes.value() > 0.0 => {
                    reasons.push(ValidationFailureReason::CutoffTonnageDeviationExceeded {
                        cutoff: dev.cutoff.0,
                        rel_error: Qty::new(f64::INFINITY),
                        max_allowed: policy.max_cutoff_tonnage_rel_error,
                    });
                }
                _ => {}
            }
            match dev.metal_rel_error {
                Some(err) if err.value().abs() > policy.max_cutoff_metal_rel_error.value() => {
                    reasons.push(ValidationFailureReason::CutoffMetalDeviationExceeded {
                        cutoff: dev.cutoff.0,
                        rel_error: err,
                        max_allowed: policy.max_cutoff_metal_rel_error,
                    });
                }
                None if dev.estimated_metal.value() != 0.0 => {
                    reasons.push(ValidationFailureReason::CutoffMetalDeviationExceeded {
                        cutoff: dev.cutoff.0,
                        rel_error: Qty::new(f64::INFINITY),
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
    pub max_nugget_sill_ratio: Qty<VarianceRatio>,
    /// Maximum allowed ratio of nominal drill spacing to effective variogram range.
    pub max_spacing_to_range_ratio: Qty<VarianceRatio>,
    /// Maximum allowed ratio of data-to-panel distance to effective variogram range.
    pub max_panel_distance_ratio: Qty<VarianceRatio>,
    /// Whether panels flagged with a border effect are admitted (default `false`).
    pub allow_border_effect: bool,
}

impl LucValidityDomain {
    /// Default Abzalov (2006) `E353` validity domain for Localised Uniform Conditioning.
    pub const ABZALOV_DEFAULT: Self = Self {
        max_nugget_sill_ratio: Qty::new(0.35),
        max_spacing_to_range_ratio: Qty::new(0.75),
        max_panel_distance_ratio: Qty::new(1.0),
        allow_border_effect: false,
    };

    /// Validate domain thresholds.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] if any ratio bound is outside its valid domain.
    pub fn check_bounds(&self) -> Result<(), GeostatError> {
        let max_nsr = self.max_nugget_sill_ratio.value();
        if !(max_nsr.is_finite() && (0.0..1.0).contains(&max_nsr)) {
            return Err(GeostatError::invalid(
                "luc.validity.max_nugget_sill_ratio",
                format!("{max_nsr} must be in [0, 1)"),
            ));
        }
        for (name, v) in [
            (
                "luc.validity.max_spacing_to_range_ratio",
                self.max_spacing_to_range_ratio.value(),
            ),
            (
                "luc.validity.max_panel_distance_ratio",
                self.max_panel_distance_ratio.value(),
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
        if metrics.nugget_sill_ratio.value() > self.max_nugget_sill_ratio.value() {
            violations.push(LucViolation::HighNuggetRatio {
                actual: metrics.nugget_sill_ratio,
                max_allowed: self.max_nugget_sill_ratio,
            });
        }
        if metrics.spacing_to_range_ratio.value() > self.max_spacing_to_range_ratio.value() {
            violations.push(LucViolation::SparseDataRelativeToRange {
                actual: metrics.spacing_to_range_ratio,
                max_allowed: self.max_spacing_to_range_ratio,
            });
        }
        if metrics.panel_distance_ratio.value() > self.max_panel_distance_ratio.value() {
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
                            format!(
                                "nugget/sill {:.3} > {:.3}",
                                actual.value(),
                                max_allowed.value()
                            )
                        }
                        LucViolation::SparseDataRelativeToRange {
                            actual,
                            max_allowed,
                        } => {
                            format!(
                                "spacing/range {:.3} > {:.3}",
                                actual.value(),
                                max_allowed.value()
                            )
                        }
                        LucViolation::RemoteDataFromPanel {
                            actual,
                            max_allowed,
                        } => {
                            format!(
                                "panel_distance/range {:.3} > {:.3}",
                                actual.value(),
                                max_allowed.value()
                            )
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
    pub nugget_sill_ratio: Qty<VarianceRatio>,
    /// Ratio of nominal drill spacing to effective variogram range (`>= 0`).
    pub spacing_to_range_ratio: Qty<VarianceRatio>,
    /// Ratio of data-to-panel distance to effective variogram range (`>= 0`).
    pub panel_distance_ratio: Qty<VarianceRatio>,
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
        let total_sill = model.sill_raw();
        if !(total_sill.is_finite() && total_sill > 0.0) {
            return Err(GeostatError::invalid(
                "luc.model",
                "model has zero total sill",
            ));
        }
        let ds = data_spacing.0.value();
        let dp = data_to_panel.0.value();
        if !(ds.is_finite() && ds >= 0.0) {
            return Err(GeostatError::invalid(
                "luc.data_spacing",
                format!("{ds} must be finite and non-negative"),
            ));
        }
        if !(dp.is_finite() && dp >= 0.0) {
            return Err(GeostatError::invalid(
                "luc.data_to_panel",
                format!("{dp} must be finite and non-negative"),
            ));
        }
        let mut struct_sill = 0.0;
        let mut weighted_range = 0.0;
        for s in model.structures() {
            let sill = s.sill.value();
            if sill > 0.0 {
                struct_sill += sill;
                // Conservative effective range: geometric mean of the three anisotropic ranges.
                let eff = det::exp(
                    (det::ln(s.ranges.major_m.value())
                        + det::ln(s.ranges.semi_m.value())
                        + det::ln(s.ranges.minor_m.value()))
                        / 3.0,
                );
                weighted_range += sill * eff;
            }
        }
        if struct_sill <= 0.0 {
            return Err(GeostatError::not_observable(
                "pure-nugget model has no structured variogram range for Estimator::Luc",
            ));
        }
        let effective_range = weighted_range / struct_sill;
        Ok(Self {
            nugget_sill_ratio: Qty::new(model.nugget().value() / total_sill),
            spacing_to_range_ratio: Qty::new(ds / effective_range),
            panel_distance_ratio: Qty::new(dp / effective_range),
            border_effect,
        })
    }

    fn check(&self) -> Result<(), GeostatError> {
        let nsr = self.nugget_sill_ratio.value();
        if !(nsr.is_finite() && (0.0..=1.0).contains(&nsr)) {
            return Err(GeostatError::invalid(
                "luc.metrics.nugget_sill_ratio",
                format!("{nsr} must be in [0, 1]"),
            ));
        }
        for (name, v) in [
            (
                "luc.metrics.spacing_to_range_ratio",
                self.spacing_to_range_ratio.value(),
            ),
            (
                "luc.metrics.panel_distance_ratio",
                self.panel_distance_ratio.value(),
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
    HighNuggetRatio {
        actual: Qty<VarianceRatio>,
        max_allowed: Qty<VarianceRatio>,
    },
    /// Drill spacing is too sparse relative to the variogram range.
    SparseDataRelativeToRange {
        actual: Qty<VarianceRatio>,
        max_allowed: Qty<VarianceRatio>,
    },
    /// Conditioning data are too remote from the target panel.
    RemoteDataFromPanel {
        actual: Qty<VarianceRatio>,
        max_allowed: Qty<VarianceRatio>,
    },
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
