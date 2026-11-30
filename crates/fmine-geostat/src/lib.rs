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
//! - [`validate`]: typed regression vs. RMA slope validation (`GB-11`, `E354`, `E355`, `E358`), grade–tonnage
//!   deviations at cut-offs, and `Estimator::Luc` validity domain (`E353`).
#![forbid(unsafe_code)]

pub mod error;
pub mod experimental;
pub mod fit;
pub mod krige;
pub mod model;
pub mod multisupport;
pub mod samples;
pub mod sim;
pub mod validate;

pub use error::GeostatError;
