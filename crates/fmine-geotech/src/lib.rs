//! Determinism: BitwisePortable
//! Highwall geotechnical kernel (`fmine-geotech`, Layer K2, plan §14; `BD-248`, `BD-305`, `BD-318`):
//! - `cards`: rock-mass strength & classification cards (`WaterBasis` double-count lint, `Q` with
//!   `max(RQD, 10)` floor & tunnel-support domain check, `UCS(Is50)` `k` calibration tagging, and
//!   model-currency review guard `E195`).
//! - `policy`: site-registered Design Acceptance Criteria (`dac_basis ∈ {FoS, PoF, FoSAndPoF}`,
//!   `G-HIGH-2` uncalibrated PoF suppression to UU flip margin, `INV-002` false sign-off flags).
//! - `lem`: 2D limit-equilibrium slope stability (Bishop simplified, Janbu simplified, Fellenius,
//!   closed-form planar metamorphic oracle `GATE-HIGH-01`), exact implicit pore-pressure
//!   sensitivity Jacobian `J_u = [∂FoS_s / ∂u_k]`, real-time VWP delta propagation, and drain VOI.
//! - `tarp`: three-valued TARP obligation automaton (`{NotTriggered, Triggered, Indeterminate}`
//!   where `Indeterminate` escalates identically to `Triggered`, `PO-HIGH-1`/`GATE-HIGH-02`),
//!   antecedent-rainfall triggers (`E394`/`E395`), and coupled VWP + radar inverse-velocity hazard.

/// Phantom dimension marker for Factor of Safety, margin, or linearized delta FoS (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactorOfSafety;

/// Phantom dimension marker for probability (PoF) or empirical coverage in `[0, 1]` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probability;

/// Phantom dimension marker for percentage values in `[0, 100]`, e.g. RQD % (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Percent;

/// Phantom dimension marker for rock strength / point-load stress in MPa (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StressMpa;

/// Phantom dimension marker for pore pressure or effective cohesion in kPa (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PressureKpa;

/// Phantom dimension marker for 2D slice force per unit out-of-plane thickness in kN / m (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForcePerMetre;

/// Phantom dimension marker for plane angle in degrees (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Degrees;

/// Phantom dimension marker for slope FoS pore-pressure sensitivity in 1 / kPa (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FosPerKpa;

/// Phantom dimension marker for cumulative rainfall depth in mm (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Millimetres;

/// Phantom dimension marker for monitoring elapsed time or forecast horizon in hours (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hours;

/// Phantom dimension marker for slope radar displacement velocity in mm / hr (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VelocityMmPerHr;

/// Phantom dimension marker for inverse-velocity OLS slope `d(1/v)/dt` in (hr / mm) / hr (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvVelocitySlope;

pub mod cards;
pub mod lem;
pub mod policy;
pub mod tarp;
