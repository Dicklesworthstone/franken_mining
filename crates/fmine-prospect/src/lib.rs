//! Lodestar prospectivity & drill-portfolio optimization engine (`BD-315`, plan §11.5(E), §11.7,
//! `PO-LODE-13`, `PO-LODE-15`).
//!
//! Provides two-level Pad → Parent-Collar → Wedge-Daughter tree-matroid submodular drill portfolio
//! optimization with exact Lagrangian pad-activation dual upper bounds (`portfolio`), plus
//! Fourmile surface directional fan vs. 2026 Bullion Hill decline vs. 2027 Goldrush MPD fixtures,
//! Wenban 5/8 double-refractory vs. Silicified single-refractory shadow-value VOI splits, and
//! NGM transfer-price confidentiality wall enforcement (`fourmile`, `E656`–`E658`).
//! Determinism: BitwisePortable

use fmine_evidence::{Refusal, RefusalCode};

pub mod fourmile;
pub mod portfolio;

/// Validated monetary amount in USD millions (`$M`) for L-6 compliance (zero bare `f64` params).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsdM(pub f64);

impl UsdM {
    /// Validate finite non-negative USD millions (`FMINE-REF-109`).
    pub fn validate_non_negative(self) -> Result<f64, Refusal> {
        if !self.0.is_finite() || self.0 < 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("UsdM amount must be finite and >= 0, got {}", self.0),
            ));
        }
        Ok(self.0)
    }

    /// Validate finite strictly positive USD millions (`FMINE-REF-109`).
    pub fn validate_positive(self) -> Result<f64, Refusal> {
        if !self.0.is_finite() || self.0 <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("UsdM amount must be finite and > 0, got {}", self.0),
            ));
        }
        Ok(self.0)
    }

    /// Extract underlying value after validation.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// Validated metal shadow price in USD per troy ounce (`$/oz`) for L-6 compliance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsdPerOz(pub f64);

impl UsdPerOz {
    /// Validate finite non-negative USD/oz shadow value (`FMINE-REF-109`).
    pub fn validate_non_negative(self) -> Result<f64, Refusal> {
        if !self.0.is_finite() || self.0 < 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("UsdPerOz value must be finite and >= 0, got {}", self.0),
            ));
        }
        Ok(self.0)
    }

    /// Extract underlying value after validation.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// Validated probability strictly below `1.0` (`[0, 1)`) enforcing `"Detection is never 1"`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prob(pub f64);

impl Prob {
    /// Validate a hole detection probability in `[0, 1)` (`FMINE-REF-109`, §11.5(D)).
    pub fn validate_detection(self) -> Result<f64, Refusal> {
        if !self.0.is_finite() || self.0 < 0.0 || self.0 >= 1.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "detection probability must be finite and lie in [0, 1) (detection is never 1), got {}",
                    self.0
                ),
            ));
        }
        Ok(self.0)
    }

    /// Extract underlying value after validation.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

pub use fourmile::{
    EvaluationBasis, FOURMILE_EVIDENCE_IDS, FourmileDualBasisProgram, FourmileInterceptAnchor,
    FourmileRefractorySplitReport, build_fourmile_dual_basis_program, build_fourmile_problem,
    evaluate_fourmile_refractory_split, fourmile_intercept_anchors,
};
pub use portfolio::{
    ActivatedPad, ActivatedParent, ActivatedWedge, DepositScenarioTarget, DrillPortfolioProblem,
    ExactPortfolioOptimum, GuaranteedRatioRegime, MAX_BRUTE_FORCE_HOLES, MarginalGainStep,
    OreFeedClass, PadKind, PadSpec, ParentHoleSpec, PortfolioCertificate, PortfolioOptimizerConfig,
    PortfolioStrategy, PosteriorRealization, ProcessingShadowValues, WedgeHoleSpec,
    optimize_drill_portfolio, solve_exact_brute_force,
};
