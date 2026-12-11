//! Strata variography, kriging, conditional simulation and validation (`BD-237`, `BD-238`, `BD-239`, `BD-240`,
//! `BD-298`, `BD-317`, plan §13 and WP-16): experimental variograms of drill composites, nested anisotropic
//! variogram models, weighted least-squares fitting, ordinary kriging (`DeclaredOk`), keyed-stream SGS and
//! turning-bands conditional simulation, regenerate-don't-store voxel bricks with compact SMU summaries,
//! soft-contact CRN blending, and typed slope / `Estimator::Luc` validation.
//!
//! Determinism: BitwisePortable (`+ − × ÷`, `sqrt` and `floor`; `exp`, `ln`, `sin_cos`, `cos`, `norm_cdf`,
//! `norm_ppf` through `fmine_core::det`; counter-based `PhiloxStream` keyed by `RngKey`; every sum runs in a
//! fixed order).
//!
//! - [`samples`]: points and values of one support in one CRS, from composites on desurveyed traces (`INV-014`).
//! - [`experimental`]: directional experimental semivariograms with lag, angle and bandwidth tolerances.
//! - [`model`]: a nugget plus spherical, exponential and Gaussian structures, each with a GSLIB rotation.
//! - [`fit`]: the fit. Sills are exact non-negative least squares; ranges come from Nelder–Mead over their
//!   logarithms.
//! - [`krige`]: ordinary kriging of points and discretised blocks, the declared estimator `DeclaredOk`.
//! - [`multisupport`]: heteroscedastic multi-support block-covariance kriging for joint DD + BH conditioning
//!   with product Gauss–Legendre quadrature and blasthole bias filtering (`BD-316`, plan §13.7).
//! - [`sim`]: normal-score transform, `G-STRATA-11` physical-space regularization, Simple Kriging, keyed-stream
//!   SGS and 3D continuous Turning-Bands simulation, `8×8×8` regenerate-don't-store bricks (`G-STRATA-5`),
//!   `<= 64 B` SMU summaries, and variance-preserving soft-contact CRN blending (`BD-317`).
//! - [`cos`]: exact Hermite Discrete Gaussian Model (DGM), Uniform Conditioning (UC), and
//!   Localized UC (LUC) with mandatory `E029` conditional-bias and information-effect certificates
//!   (`NB-21.2`, plan §1.1 `E029`, §13.3).
//! - [`multivar`]: compositional Aitchison Isometric Log-Ratio (ILR), Switzer–Green MAF,
//!   Barnett–Deutsch PPMT, and mandatory `G-STRATA-11` multi-element physical-space regularization
//!   (`NB-21.2`, plan §13.4).
//! - [`validate`]: typed regression vs. RMA slope validation (`GB-11`, `E354`, `E355`, `E358`), grade–tonnage
//!   deviations at cut-offs, and `Estimator::Luc` validity domain (`E353`).
#![forbid(unsafe_code)]

pub mod cos;
pub mod error;
pub mod experimental;
pub mod fit;
pub mod krige;
pub mod model;
pub mod multisupport;
pub mod multivar;
pub mod samples;
pub mod sim;
pub mod spatial_index;
pub mod validate;
pub mod vecchia;

pub use error::GeostatError;
pub use fmine_drill::{Degrees, Probability, RelativeError, UnitComponent};
pub use fmine_units::{Dry, Length, Mass, Qty, Volume};

/// Phantom marker for a spatial sample, grade, cut-off, or estimate in one caller-declared unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleValue;

/// Phantom marker for semivariance, sill, nugget, covariance, Lagrange multiplier, or error variance
/// (in sample value units squared).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variance;

/// Phantom marker for a dimensionless unit-sill variogram shape value in `[0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitSemivariance;

/// Phantom marker for a dimensionless linear kriging weight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KrigingWeight;

/// Phantom marker for a dimensionless multiplicative range-search bound factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeReachFactor;

/// Phantom marker for a weighted least-squares variogram fit objective (`Variance²`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FitObjective;

/// Phantom marker for dry bulk density in tonnes per cubic metre (`t/m³`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DryBulkDensity;

/// Phantom marker for contained metal (`dry tonnes × grade` in the caller's grade unit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainedMetal;

/// Phantom marker for a dimensionless GSLIB power-law tail extrapolation exponent (`> 0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TailPower;

/// Phantom marker for a standard normal-score value in Gaussian N(0, 1) space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NormalScoreUnit;

/// Phantom marker for a dimensionless Pearson or cross-domain correlation in `[-1, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Correlation;

/// Phantom marker for a dimensionless dispersion, nugget-to-sill, spacing-to-range, or distance ratio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VarianceRatio;

/// Phantom marker for dimensionless kriging efficiency `KE = 1 - MSE / Var(Z)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KrigingEfficiency;

/// Phantom marker for a dimensionless regression or RMA slope scalar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlopeUnit;

/// Phantom marker for dimensionless distance in the whitened variogram ellipsoid metric `u = L⁻¹ R x`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WhitenedDistance;

/// Phantom marker for Gaussian log-likelihood or log-determinant in nats (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogLikelihood;

/// Phantom marker for non-negative Kullback–Leibler divergence in nats (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KlDivergence;

/// Phantom marker for sparse precision Cholesky factor entries `U_{i,j}` (`1 / √Variance`, `L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrecisionEntry;

/// Phantom marker for an orthonormal probabilists' Hermite anamorphosis coefficient `ψ_p` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HermiteCoeff;

/// Phantom marker for a dimensionless Discrete Gaussian Model support-change correlation `r ∈ (0, 1]` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SupportChangeFactor;

/// Phantom marker for an orthonormal Aitchison Isometric Log-Ratio (ILR) coordinate in `ℝ^{D−1}` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IlrCoordinate;

/// Phantom marker for a Switzer–Green Minimum/Maximum Autocorrelation Factor (MAF) score (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MafFactor;

/// Phantom marker for a non-negative Friedman–Tukey projection pursuit non-Gaussianity index (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PpmtIndex;

/// Phantom marker for a dimensionless lag-`h` spatial autocorrelation eigenvalue `1 − λ_k` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Autocorrelation;

/// Phantom marker for a dimensionless orthogonal/whitening matrix entry (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatrixEntry;

#[inline]
pub(crate) const fn q3(v: [Qty<Length>; 3]) -> [f64; 3] {
    [v[0].value(), v[1].value(), v[2].value()]
}

#[inline]
pub(crate) const fn l3(v: [f64; 3]) -> [Qty<Length>; 3] {
    [Qty::new(v[0]), Qty::new(v[1]), Qty::new(v[2])]
}
