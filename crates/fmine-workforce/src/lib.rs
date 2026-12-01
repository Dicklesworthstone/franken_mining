//! Determinism: BitwisePortable
//! Muster workforce & critical-control kernel (`fmine-workforce`, Layer K2, plan §19; `BD-249`,
//! `GATE-MUST-02`, `PO-MUST-1`, `G-MUST-1`..`G-MUST-6`, `INV-002`):
//! - `ccv`: Critical Control Verification evidence state across `>= 3` Material Unwanted Events
//!   (MUEs) with site-attested freshness policies and anti-Goodhart `G-MUST-6` Beta-binomial /
//!   e-process suppression auditing (`GB-43`).
//! - `roster`: deterministic hard competency, statutory-appointment, and agreement hours/rest
//!   feasibility checker (`G-MUST-3`, `G-MUST-4`; strictly pseudonymous, zero PII or leaderboards).

pub mod ccv;
pub mod roster;
