//! Heteroscedastic multi-support block-covariance kriging for joint diamond-core (DD) and blasthole /
//! RC grade-control (BH) conditioning (`BD-316`, plan §13.7).
//!
//! Determinism: BitwisePortable (`+ − × ÷`, `fmine_core::det::sqrt`, `fmine_core::det::exp` via [`Model`],
//! exact algebraic Gauss–Legendre quadrature nodes and weights, Cholesky solves via
//! `fmine_numerics::cholesky_solve`, fixed-order sums and sorts).
//!
//! Solves the multi-support kriging system with per-observation heteroscedastic measurement-error variance
//! $\sigma^2_{\varepsilon,i}$ (from Corebox's Gy FSE, duplicate and CRM error model):
//!
//! $$\sum_j \lambda_j \bigl(\bar{C}(v_i, v_j) + \delta_{ij}\sigma^2_{\varepsilon,i}\bigr) + \mu_1 + \mu_2 d_i = \bar{C}(v_i, V)$$
//!
//! with $\sum_j \lambda_j = 1$ and, under [`BiasMode::FilterBlastholeBias`], $\sum_j \lambda_j d_j = 0$ so any
//! unknown constant blasthole bias $\beta$ cancels exactly when unbiased reference observations are present.
//! Segment-to-segment and segment-to-block covariances $\bar{C}(v_i, v_j)$ are evaluated by product
//! Gauss–Legendre quadrature (`G2`–`G5`).
//!
//! Public functions obey `L-6` (no bare `f64` parameters in `pub fn` signatures).

use fmine_core::det;
use fmine_numerics::cholesky_solve;

use crate::krige::{MAX_DISCRETISATION, MAX_NEIGHBOURS, Search};
use crate::model::{Model, check_ranges, frame};
use crate::{GeostatError, KrigingWeight, Length, Qty, SampleValue, Variance, l3, q3};

/// Exact Gauss–Legendre quadrature order along a 1D drillhole or blasthole segment (`BD-316`, plan §13.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuadratureOrder {
    /// 2-point Gauss–Legendre (exact for polynomials up to degree 3).
    G2,
    /// 3-point Gauss–Legendre (exact for polynomials up to degree 5).
    G3,
    /// 4-point Gauss–Legendre (exact for polynomials up to degree 7).
    G4,
    /// 5-point Gauss–Legendre (exact for polynomials up to degree 9).
    G5,
}

impl QuadratureOrder {
    /// Nodes $t_k \in [-1, 1]$ and probability-normalized weights $w_k > 0$ ($\sum_k w_k = 1$).
    fn nodes_and_weights(self) -> Vec<(f64, f64)> {
        match self {
            Self::G2 => {
                let x = 1.0 / det::sqrt(3.0);
                vec![(-x, 0.5), (x, 0.5)]
            }
            Self::G3 => {
                let x = det::sqrt(3.0 / 5.0);
                vec![(-x, 5.0 / 18.0), (0.0, 8.0 / 18.0), (x, 5.0 / 18.0)]
            }
            Self::G4 => {
                let s = (2.0 / 7.0) * det::sqrt(6.0 / 5.0);
                let x_in = det::sqrt(3.0 / 7.0 - s);
                let x_out = det::sqrt(3.0 / 7.0 + s);
                let r30 = det::sqrt(30.0);
                let w_in = (18.0 + r30) / 72.0;
                let w_out = (18.0 - r30) / 72.0;
                vec![(-x_out, w_out), (-x_in, w_in), (x_in, w_in), (x_out, w_out)]
            }
            Self::G5 => {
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
        }
    }
}

/// Physical support of an observation or kriging target (`INV-014`, `BD-316`, plan §13.7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ObservationSupport {
    /// Point support at `[east_m, north_m, up_m]`.
    Point([Qty<Length>; 3]),
    /// Straight desurveyed drill core composite or blasthole/RC interval integrated by Gauss–Legendre quadrature.
    Segment {
        /// Interval start coordinate `[east_m, north_m, up_m]`.
        start_m: [Qty<Length>; 3],
        /// Interval end coordinate `[east_m, north_m, up_m]`.
        end_m: [Qty<Length>; 3],
        /// 1D Gauss–Legendre quadrature order along the segment.
        order: QuadratureOrder,
    },
    /// Rectangular block centred on `center_m`, of `size_m` along east/north/up, discretised by `points` per axis.
    Block {
        /// Block centre `[east_m, north_m, up_m]`.
        center_m: [Qty<Length>; 3],
        /// Block dimensions `[dx_m, dy_m, dz_m]`.
        size_m: [Qty<Length>; 3],
        /// Equal sub-cell discretisation counts along each axis.
        points: [u32; 3],
    },
}

impl ObservationSupport {
    /// Geometric centre `[east_m, north_m, up_m]` used for neighbourhood search ellipsoid distance.
    #[must_use]
    pub fn center(&self) -> [Qty<Length>; 3] {
        l3(self.center_raw())
    }

    fn center_raw(&self) -> [f64; 3] {
        match *self {
            Self::Point(p) => q3(p),
            Self::Segment { start_m, end_m, .. } => {
                let s = q3(start_m);
                let e = q3(end_m);
                [
                    0.5 * (s[0] + e[0]),
                    0.5 * (s[1] + e[1]),
                    0.5 * (s[2] + e[2]),
                ]
            }
            Self::Block { center_m, .. } => q3(center_m),
        }
    }

    fn quadrature_points(&self, field: &str) -> Result<Vec<([f64; 3], f64)>, GeostatError> {
        match *self {
            Self::Point(p) => {
                let p = q3(p);
                check_point(field, p)?;
                Ok(vec![(p, 1.0)])
            }
            Self::Segment {
                start_m,
                end_m,
                order,
            } => {
                let start_m = q3(start_m);
                let end_m = q3(end_m);
                check_point(&format!("{field}.start_m"), start_m)?;
                check_point(&format!("{field}.end_m"), end_m)?;
                if start_m == end_m {
                    return Err(GeostatError::invalid(
                        field,
                        "segment start_m and end_m coincide; use ObservationSupport::Point for zero-length support",
                    ));
                }
                let nw = order.nodes_and_weights();
                let mut pts = Vec::with_capacity(nw.len());
                for (t, w) in nw {
                    let a = 0.5 * (1.0 - t);
                    let b = 0.5 * (1.0 + t);
                    pts.push((
                        [
                            a * start_m[0] + b * end_m[0],
                            a * start_m[1] + b * end_m[1],
                            a * start_m[2] + b * end_m[2],
                        ],
                        w,
                    ));
                }
                Ok(pts)
            }
            Self::Block {
                center_m,
                size_m,
                points,
            } => {
                let center_m = q3(center_m);
                let size_m = q3(size_m);
                check_point(&format!("{field}.center_m"), center_m)?;
                for (axis, (&size, count)) in ["east", "north", "up"]
                    .iter()
                    .zip(size_m.iter().zip(points))
                {
                    if !(size.is_finite() && size > 0.0) {
                        return Err(GeostatError::invalid(
                            format!("{field}.size_m.{axis}"),
                            format!("{size} must be positive and finite"),
                        ));
                    }
                    if count == 0 {
                        return Err(GeostatError::invalid(
                            format!("{field}.points.{axis}"),
                            "0 discretisation points; at least 1 required",
                        ));
                    }
                }
                let total = points
                    .iter()
                    .try_fold(1_u32, |acc, &n| acc.checked_mul(n))
                    .filter(|&n| n <= MAX_DISCRETISATION)
                    .ok_or_else(|| {
                        GeostatError::invalid(
                            format!("{field}.points"),
                            format!(
                                "{points:?} exceeds {MAX_DISCRETISATION} discretisation points"
                            ),
                        )
                    })?;
                let w = 1.0 / f64::from(total);
                let mut pts = Vec::with_capacity(total as usize);
                for ix in 0..points[0] {
                    let dx =
                        (f64::from(ix) + 0.5) * size_m[0] / f64::from(points[0]) - 0.5 * size_m[0];
                    for iy in 0..points[1] {
                        let dy = (f64::from(iy) + 0.5) * size_m[1] / f64::from(points[1])
                            - 0.5 * size_m[1];
                        for iz in 0..points[2] {
                            let dz = (f64::from(iz) + 0.5) * size_m[2] / f64::from(points[2])
                                - 0.5 * size_m[2];
                            pts.push(([center_m[0] + dx, center_m[1] + dy, center_m[2] + dz], w));
                        }
                    }
                }
                Ok(pts)
            }
        }
    }
}

/// Sampling source class distinguishing reference diamond core from potentially biased grade-control assays
/// (`BD-316`, plan §13.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationSource {
    /// Reference diamond drill core (assumed unbiased reference measurand).
    DiamondCore,
    /// Blasthole cone / drill cuttings (may carry higher measurement error and constant drift bias).
    Blasthole,
    /// Reverse-circulation grade-control interval.
    RcGradeControl,
}

/// One multi-support observation with explicit heteroscedastic measurement-error variance $\sigma^2_{\varepsilon,i}$.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultiSupportObservation {
    /// Physical support of the sample (point, desurveyed segment, or block).
    pub support: ObservationSupport,
    /// Measured value on `support`.
    pub value: Qty<SampleValue>,
    /// Heteroscedastic measurement-error variance $\sigma^2_{\varepsilon,i} \ge 0$ (in value units squared).
    pub error_variance: Qty<Variance>,
    /// Observation source class (DD vs. BH vs. RC).
    pub source: ObservationSource,
}

/// Handling of potential constant blasthole bias relative to unbiased diamond core (`BD-316`, plan §13.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BiasMode {
    /// Single common mean ($\sum_j \lambda_j = 1$; assumes all sources share the same unbiased mean).
    UnbiasedCommonMean,
    /// Adds the blasthole drift constraint $\sum_{j \in \text{BH}} \lambda_j = 0$ so any unknown constant
    /// blasthole bias cancels exactly. Refuses with `FMINE-REF-202` if a neighbourhood contains only
    /// blastholes and no unbiased reference observations.
    FilterBlastholeBias,
}

/// Validated parameters for heteroscedastic multi-support kriging (`BD-316`, plan §13.7).
#[derive(Clone, Debug, PartialEq)]
pub struct MultiSupportParams {
    model: Model,
    search: Search,
    search_frame: [[f64; 3]; 3],
    bias_mode: BiasMode,
}

impl MultiSupportParams {
    /// Validate and construct multi-support kriging parameters.
    ///
    /// # Errors
    /// [`GeostatError::Invalid`] for a zero-sill model, invalid search radii/rotation, `min_samples == 0`,
    /// or `max_samples < max(min_samples, 2)` or `> MAX_NEIGHBOURS`.
    pub fn new(model: Model, search: Search, bias_mode: BiasMode) -> Result<Self, GeostatError> {
        if model.sill_raw() <= 0.0 {
            return Err(GeostatError::invalid(
                "ms.model",
                "a model with no sill has no covariance to krige with",
            ));
        }
        check_ranges("ms.search", &search.radii)?;
        search.rotation.check("ms.search.rotation")?;
        if search.min_samples == 0 {
            return Err(GeostatError::invalid(
                "ms.search.min_samples",
                "0 samples; at least 1 required",
            ));
        }
        if search.max_samples < search.min_samples.max(2) || search.max_samples > MAX_NEIGHBOURS {
            return Err(GeostatError::invalid(
                "ms.search.max_samples",
                format!(
                    "{} samples; must be in [max(2, {}), {MAX_NEIGHBOURS}]",
                    search.max_samples, search.min_samples
                ),
            ));
        }
        Ok(Self {
            search_frame: frame(&search.rotation, &search.radii),
            model,
            search,
            bias_mode,
        })
    }

    /// The underlying point-support covariance model.
    #[must_use]
    pub const fn model(&self) -> &Model {
        &self.model
    }

    /// The search ellipsoid.
    #[must_use]
    pub const fn search(&self) -> &Search {
        &self.search
    }

    /// The blasthole bias handling mode.
    #[must_use]
    pub const fn bias_mode(&self) -> BiasMode {
        self.bias_mode
    }

    fn neighbours(&self, obs: &[MultiSupportObservation], target_center: [f64; 3]) -> Vec<usize> {
        let mut inside: Vec<(f64, usize)> = Vec::new();
        for (i, o) in obs.iter().enumerate() {
            let lag = sub3(o.support.center_raw(), target_center);
            let mut d2 = 0.0;
            for row in &self.search_frame {
                let c = row[0] * lag[0] + row[1] * lag[1] + row[2] * lag[2];
                d2 += c * c;
            }
            if d2 <= 1.0 {
                inside.push((d2, i));
            }
        }
        inside.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        inside.truncate(self.search.max_samples);
        inside.into_iter().map(|(_, i)| i).collect()
    }
}

/// One observation's kriging weight in a multi-support estimate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MultiSupportWeight {
    /// Index of the observation in the input slice.
    pub observation: usize,
    /// Kriging weight $\lambda_i$.
    pub weight: Qty<KrigingWeight>,
}

/// Result of heteroscedastic multi-support kriging at one target support (`BD-316`).
#[derive(Clone, Debug, PartialEq)]
pub enum MultiSupportKriged {
    /// Multi-support kriging estimate, variance, Lagrange multipliers, and weights.
    Estimate {
        /// $\sum_i \lambda_i z_i$.
        value: Qty<SampleValue>,
        /// Kriging variance $\bar{C}(V, V) - \sum_i \lambda_i \bar{C}(v_i, V) - \mu_1$.
        variance: Qty<Variance>,
        /// Unbiasedness Lagrange multiplier $\mu_1$ ($\sum \lambda_i = 1$).
        lagrange_mean: Qty<Variance>,
        /// Blasthole bias Lagrange multiplier $\mu_2$ (`0.0` when inactive or no blastholes present).
        lagrange_bias: Qty<Variance>,
        /// Observation weights, nearest centre first.
        weights: Vec<MultiSupportWeight>,
    },
    /// Fewer than `max(search.min_samples, 2)` observations inside the search ellipsoid.
    Unestimated {
        /// Observations found.
        found: usize,
    },
}

/// Evaluate the support-averaged covariance $\bar{C}(v_a, v_b)$ by product Gauss–Legendre / block quadrature
/// (`BD-316`, plan §13.7).
///
/// For two coincident [`ObservationSupport::Point`] supports, returns the full point sill (including nugget);
/// for all extended supports or distinct points, integrates the nugget-free structured covariance
/// $C_{\text{struct}}(x - x')$.
///
/// # Errors
/// [`GeostatError::Invalid`] if either support contains non-finite coordinates, zero-length segment, or invalid
/// block dimensions/discretisation.
pub fn support_covariance(
    model: &Model,
    a: &ObservationSupport,
    b: &ObservationSupport,
) -> Result<Qty<Variance>, GeostatError> {
    let qa = a.quadrature_points("support_a")?;
    let qb = b.quadrature_points("support_b")?;
    Ok(Qty::new(quadrature_covariance(
        model,
        matches!(a, ObservationSupport::Point(_)),
        &qa,
        matches!(b, ObservationSupport::Point(_)),
        &qb,
    )))
}

fn quadrature_covariance(
    model: &Model,
    a_is_point: bool,
    qa: &[([f64; 3], f64)],
    b_is_point: bool,
    qb: &[([f64; 3], f64)],
) -> f64 {
    if a_is_point && b_is_point && qa[0].0 == qb[0].0 {
        return model.sill_raw();
    }
    let mut sum = 0.0;
    for &(pa, wa) in qa {
        for &(pb, wb) in qb {
            sum += wa * wb * model.structured_covariance(sub3(pa, pb));
        }
    }
    sum
}

/// Joint heteroscedastic multi-support kriging of `observations` onto `target` (`BD-316`, plan §13.7).
///
/// # Errors
/// - [`GeostatError::Invalid`] (`FMINE-REF-109`) for invalid target/observation supports, non-finite values, or
///   negative/non-finite `error_variance`.
/// - [`GeostatError::NotObservable`] (`FMINE-REF-202`) if the covariance matrix is singular, or if
///   [`BiasMode::FilterBlastholeBias`] is requested when the neighbourhood contains only blastholes (making the
///   constant blasthole bias non-identifiable).
pub fn multisupport_krige(
    params: &MultiSupportParams,
    observations: &[MultiSupportObservation],
    target: &ObservationSupport,
) -> Result<MultiSupportKriged, GeostatError> {
    let target_quad = target.quadrature_points("ms.target")?;
    let target_is_point = matches!(target, ObservationSupport::Point(_));

    for (i, obs) in observations.iter().enumerate() {
        let v = obs.value.value();
        let ev = obs.error_variance.value();
        if !v.is_finite() {
            return Err(GeostatError::invalid(
                format!("ms.observations[{i}].value"),
                format!("{v} is not finite"),
            ));
        }
        if !(ev.is_finite() && ev >= 0.0) {
            return Err(GeostatError::invalid(
                format!("ms.observations[{i}].error_variance"),
                format!("{ev} must be finite and non-negative"),
            ));
        }
        // Validate every observation support eagerly so malformed inputs are never silently ignored outside search.
        let _ = obs
            .support
            .quadrature_points(&format!("ms.observations[{i}].support"))?;
    }

    let near = params.neighbours(observations, target.center_raw());
    let n = near.len();
    if n < params.search.min_samples.max(2) {
        return Ok(MultiSupportKriged::Unestimated { found: n });
    }

    let mut near_quads = Vec::with_capacity(n);
    let mut near_is_point = Vec::with_capacity(n);
    let mut max_err_var = 0.0_f64;
    for &idx in &near {
        let obs = &observations[idx];
        near_quads.push(obs.support.quadrature_points("ms.obs")?);
        near_is_point.push(matches!(obs.support, ObservationSupport::Point(_)));
        max_err_var = max_err_var.max(obs.error_variance.value());
    }

    let scale = params.model.sill_raw() + max_err_var;
    if !(scale.is_finite() && scale > 0.0) {
        return Err(GeostatError::NoConvergence {
            detail: "multi-support covariance scale overflowed finite f64 range".to_string(),
        });
    }
    let mut mat = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..=i {
            let mut cov = quadrature_covariance(
                &params.model,
                near_is_point[i],
                &near_quads[i],
                near_is_point[j],
                &near_quads[j],
            );
            if i == j {
                cov += observations[near[i]].error_variance.value();
            }
            let v = cov / scale;
            mat[i * n + j] = v;
            mat[j * n + i] = v;
        }
    }

    let mut rhs = Vec::with_capacity(n);
    for i in 0..n {
        let cov = quadrature_covariance(
            &params.model,
            near_is_point[i],
            &near_quads[i],
            target_is_point,
            &target_quad,
        );
        rhs.push(cov / scale);
    }

    let singular = |e: fmine_evidence::Refusal| {
        GeostatError::not_observable(format!(
            "multi-support kriging covariance matrix of {n} observations is singular: {e}"
        ))
    };
    let a = cholesky_solve(&mat, &rhs, n).map_err(singular)?;
    let ones = vec![1.0; n];
    let b1 = cholesky_solve(&mat, &ones, n).map_err(singular)?;

    let bh_indicator: Vec<f64> = near
        .iter()
        .map(|&idx| {
            if observations[idx].source == ObservationSource::Blasthole {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    let bh_count = bh_indicator.iter().filter(|&&d| d > 0.5).count();

    let (mu1, mu2, lambda) = match params.bias_mode {
        BiasMode::UnbiasedCommonMean => {
            let sum_a = a.iter().fold(0.0, |t, &x| t + x);
            let sum_b1 = b1.iter().fold(0.0, |t, &x| t + x);
            let mu1 = (sum_a - 1.0) / sum_b1;
            let lambda: Vec<f64> = a.iter().zip(&b1).map(|(&ai, &bi)| ai - mu1 * bi).collect();
            (mu1, 0.0, lambda)
        }
        BiasMode::FilterBlastholeBias => {
            if bh_count == 0 {
                // No blastholes in neighbourhood: bias constraint is vacuous; solve standard 1-constraint OK.
                let sum_a = a.iter().fold(0.0, |t, &x| t + x);
                let sum_b1 = b1.iter().fold(0.0, |t, &x| t + x);
                let mu1 = (sum_a - 1.0) / sum_b1;
                let lambda: Vec<f64> = a.iter().zip(&b1).map(|(&ai, &bi)| ai - mu1 * bi).collect();
                (mu1, 0.0, lambda)
            } else if bh_count == n {
                return Err(GeostatError::not_observable(
                    "FilterBlastholeBias requires at least one unbiased reference observation alongside blastholes",
                ));
            } else {
                let b2 = cholesky_solve(&mat, &bh_indicator, n).map_err(singular)?;
                let g11 = b1.iter().fold(0.0, |t, &x| t + x);
                let g12 = b2.iter().fold(0.0, |t, &x| t + x);
                let g22 = bh_indicator
                    .iter()
                    .zip(&b2)
                    .fold(0.0, |t, (&d, &x)| t + d * x);
                let det_g = g11 * g22 - g12 * g12;
                if !(det_g.is_finite() && det_g > 1e-14 * g11 * g22) {
                    return Err(GeostatError::not_observable(
                        "blasthole bias drift system is singular in this neighbourhood",
                    ));
                }
                let r1 = a.iter().fold(0.0, |t, &x| t + x) - 1.0;
                let r2 = bh_indicator
                    .iter()
                    .zip(&a)
                    .fold(0.0, |t, (&d, &x)| t + d * x);
                let mu1 = (g22 * r1 - g12 * r2) / det_g;
                let mu2 = (-g12 * r1 + g11 * r2) / det_g;
                let lambda: Vec<f64> = (0..n).map(|k| a[k] - mu1 * b1[k] - mu2 * b2[k]).collect();
                (mu1, mu2, lambda)
            }
        }
    };

    let c_vv = quadrature_covariance(
        &params.model,
        target_is_point,
        &target_quad,
        target_is_point,
        &target_quad,
    );
    let mut value = 0.0;
    let mut explained = 0.0;
    let mut weights = Vec::with_capacity(n);
    for (k, &idx) in near.iter().enumerate() {
        let w = lambda[k];
        value += w * observations[idx].value.value();
        explained += w * rhs[k];
        weights.push(MultiSupportWeight {
            observation: idx,
            weight: Qty::new(w),
        });
    }

    Ok(MultiSupportKriged::Estimate {
        value: Qty::new(value),
        variance: Qty::new(c_vv - scale * (explained + mu1)),
        lagrange_mean: Qty::new(scale * mu1),
        lagrange_bias: Qty::new(scale * mu2),
        weights,
    })
}

fn check_point(field: &str, p: [f64; 3]) -> Result<(), GeostatError> {
    if p.iter().any(|c| !c.is_finite()) {
        return Err(GeostatError::invalid(field, format!("{p:?} is not finite")));
    }
    Ok(())
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
