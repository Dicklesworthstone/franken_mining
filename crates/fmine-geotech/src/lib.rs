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

pub mod cards;
pub mod lem;
pub mod policy;
pub mod tarp;
