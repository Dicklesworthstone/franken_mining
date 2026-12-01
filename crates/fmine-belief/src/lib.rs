//! Determinism: BitwisePortable
//! Strata subsurface belief ledger (`fmine-belief`, Layer K3, plan §13):
//! - `spec`: `BeliefSpec`, `EvidenceCut` (`INV-016` `as_of_decision`), and `G-STRATA-1/8/9/10` guards.
//! - `implicit`: local polyharmonic-cubic RBF implicit geological contacts & hard/smooth CSG envelopes.
//! - `realization`: density-weighted physical-space sub-cell regularization (`G-STRATA-4/11`) and
//!   brick regeneration digest auditing (`G-STRATA-5`).
//! - `projection`: multi-realization `TonnageGradeCertificate` (`INV-014`, `G-STRATA-2/3/6`) and
//!   `ClassificationSupportPack` (`G-STRATA-7`, `INV-002`).

pub mod implicit;
pub mod projection;
pub mod realization;
pub mod spec;
