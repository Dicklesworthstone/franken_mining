//! Pushback linear programming (`WP-19`, plan §15.4).
//! Determinism: DeterministicPerIsa (re-exports only; see `pdlp`).
//!
//! - `pdlp` (`BD-251`): restarted primal–dual hybrid gradient for large sparse linear programs, with a dual bound
//!   certified by dual repair and outward rounding (PO-PUSH-4).
//! - `mps` (bd-j2ay): free-format MPS read into, and written from, `pdlp::LpProblem`.
//!
//! `fmine-io`'s OMF schedules (bd-djb7) call `pdlp`. MILP, QP and decomposition are later slices.

/// Unit marker for LP objective values and certified dual bounds in the problem's own units (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectiveValue;

/// Unit marker for LP primal/dual solution coordinates, multipliers, rays, and violations (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LpScalar;

/// Unit marker for PDLP relative stopping tolerances in `(0, 1)` (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tolerance;

/// Unit marker for dimensionless relative KKT residuals and duality gaps (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelativeResidual;

/// Unit marker for PDHG primal–dual step sizes (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepSize;

/// Unit marker for PDHG primal weights (`L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrimalWeight;

pub mod certify;
pub mod mps;
pub mod pdlp;
pub mod presolve;
pub mod rays;
