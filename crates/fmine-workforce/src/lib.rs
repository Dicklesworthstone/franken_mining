//! Determinism: BitwisePortable
//! Muster workforce & critical-control kernel (`fmine-workforce`, Layer K2, plan §19; `BD-249`,
//! `GATE-MUST-02`, `PO-MUST-1`, `G-MUST-1`..`G-MUST-6`, `INV-002`, `NB-23.3`):
//! - `ccv`: Critical Control Verification evidence state across `>= 3` Material Unwanted Events
//!   (MUEs) with site-attested freshness policies and anti-Goodhart `G-MUST-6` Beta-binomial /
//!   e-process suppression auditing (`GB-43`).
//! - `roster`: deterministic hard competency, statutory-appointment, and agreement hours/rest
//!   feasibility checker (`G-MUST-3`, `G-MUST-4`; strictly pseudonymous, zero PII or leaderboards).
//! - `productivity`: Callaway & Sant'Anna (2021) staggered-rollout doubly-robust DiD `ATT(g, t)`
//!   with seeded `Philox4x32-10` uniform simultaneous multiplier bootstrap (`§19.6`, `NB-23.3`).
//! - `eb_shrinkage`: Hierarchical Empirical-Bayes / James–Stein covariate-adjusted crew
//!   productivity shrinkage over strictly pseudonymous crew tokens (`§19.6`, `G-MUST-1`, `NB-23.3`).

/// Phantom dimension marker for crew/unit productivity outcomes (e.g. tonnes/shift, m/shift; `L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProductivityUnit;

/// Phantom dimension marker for operational covariates (haul distance, rock hardness, availability; `L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CovariateUnit;

/// Phantom dimension marker for squared productivity variance components (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VarianceUnit;

/// Phantom dimension marker for Empirical-Bayes shrinkage weight `B ∈ [0, 1]` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShrinkageWeight;

/// Phantom dimension marker for logistic propensity score `p ∈ (0, 1)` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PropensityScore;

/// Phantom dimension marker for simultaneous multiplier-bootstrap critical value `c_{1-α}` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CriticalValue;

pub mod ccv;
pub mod eb_shrinkage;
pub mod productivity;
pub mod roster;
