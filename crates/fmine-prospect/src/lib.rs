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
use fmine_units::Qty;

pub mod fourmile;
pub mod pomdp_voi;
pub mod portfolio;

/// Unit marker for monetary amounts in USD millions (`$M`, `L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsdMillion;

/// Unit marker for metal shadow prices in USD per troy ounce (`$/oz`, `L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsdPerOzUnit;

/// Unit marker for drill-hole target detection probability strictly in `[0, 1)` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectionProb;

/// Unit marker for reported drill-intercept gold grade in `g/t` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GramsPerTonne;

/// Unit marker for contained gold endowment in thousands of troy ounces (`koz`, `L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThousandTroyOz;

/// Unit marker for dimensionless economic shares and optimality gap ratios in `[0, 1]` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueShare;

/// Unit marker for posterior realization weights summing to `1.0` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PosteriorWeight;

/// Unit marker for Lagrangian tree-knapsack shadow price multiplier `λ* >= 0` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DualMultiplier;

/// Unit marker for submodularity diminishing-returns spot-check residual (`$M`, `L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubmodularityViolation;

/// Validated monetary amount in USD millions (`$M`) for L-6 compliance (zero bare `f64` params/fields).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsdM(pub Qty<UsdMillion>);

impl UsdM {
    /// Validate finite non-negative USD millions (`FMINE-REF-109`).
    pub fn validate_non_negative(self) -> Result<Qty<UsdMillion>, Refusal> {
        let v = self.0.value();
        if !v.is_finite() || v < 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("UsdM amount must be finite and >= 0, got {v}"),
            ));
        }
        Ok(self.0)
    }

    /// Validate finite strictly positive USD millions (`FMINE-REF-109`).
    pub fn validate_positive(self) -> Result<Qty<UsdMillion>, Refusal> {
        let v = self.0.value();
        if !v.is_finite() || v <= 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("UsdM amount must be finite and > 0, got {v}"),
            ));
        }
        Ok(self.0)
    }

    /// Extract underlying typed quantity.
    #[must_use]
    pub const fn get(self) -> Qty<UsdMillion> {
        self.0
    }
}

/// Validated metal shadow price in USD per troy ounce (`$/oz`) for L-6 compliance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsdPerOz(pub Qty<UsdPerOzUnit>);

impl UsdPerOz {
    /// Validate finite non-negative USD/oz shadow value (`FMINE-REF-109`).
    pub fn validate_non_negative(self) -> Result<Qty<UsdPerOzUnit>, Refusal> {
        let v = self.0.value();
        if !v.is_finite() || v < 0.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("UsdPerOz value must be finite and >= 0, got {v}"),
            ));
        }
        Ok(self.0)
    }

    /// Extract underlying typed quantity.
    #[must_use]
    pub const fn get(self) -> Qty<UsdPerOzUnit> {
        self.0
    }
}

/// Validated probability strictly below `1.0` (`[0, 1)`) enforcing `"Detection is never 1"`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prob(pub Qty<DetectionProb>);

impl Prob {
    /// Validate a hole detection probability in `[0, 1)` (`FMINE-REF-109`, §11.5(D)).
    pub fn validate_detection(self) -> Result<Qty<DetectionProb>, Refusal> {
        let v = self.0.value();
        if !v.is_finite() || v < 0.0 || v >= 1.0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!(
                    "detection probability must be finite and lie in [0, 1) (detection is never 1), got {v}"
                ),
            ));
        }
        Ok(self.0)
    }

    /// Extract underlying typed quantity.
    #[must_use]
    pub const fn get(self) -> Qty<DetectionProb> {
        self.0
    }
}

pub use fourmile::{
    EvaluationBasis, FOURMILE_EVIDENCE_IDS, FourmileDualBasisProgram, FourmileInterceptAnchor,
    FourmileRefractorySplitReport, build_fourmile_dual_basis_program, build_fourmile_problem,
    evaluate_fourmile_refractory_split, fourmile_intercept_anchors,
};
pub use pomdp_voi::{
    ApproxRatioUnit, CurvatureUnit, DryHoleBeliefUpdate, ExactSequentialVoiOracle,
    GaussianConjugateEvsiInput, GaussianConjugateEvsiResult, MAX_EXACT_TREE_CANDIDATES,
    MAX_EXACT_TREE_HORIZON, MAX_ROLLOUT_HORIZON, SequentialHoleCandidate,
    SequentialMatroidConstraints, SequentialStepRecord, SequentialVoiCertificate,
    SequentialVoiConfig, SequentialVoiProblem, StdErrorUsdM, TargetEconomicSpec,
    UnknownUnknownAllowance, apply_dry_hole_update, evaluate_gaussian_conjugate_evsi,
    optimize_sequential_voi_pomdp, solve_exact_sequential_voi_tree,
};
pub use portfolio::{
    ActivatedPad, ActivatedParent, ActivatedWedge, DepositScenarioTarget, DrillPortfolioProblem,
    ExactPortfolioOptimum, GuaranteedRatioRegime, MAX_BRUTE_FORCE_HOLES, MarginalGainStep,
    OreFeedClass, PadKind, PadSpec, ParentHoleSpec, PortfolioCertificate, PortfolioOptimizerConfig,
    PortfolioStrategy, PosteriorRealization, ProcessingShadowValues, WedgeHoleSpec,
    optimize_drill_portfolio, solve_exact_brute_force,
};
