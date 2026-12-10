//! Determinism: BitwisePortable
//! Strata Layer-E estimation-run orchestration and certificates (`fmine-estimate`, plan §13):
//! - `calibration`: `GATE-STRATA-G3` synthetic-truth panel calibration gate (`BD-268`).
//! - `certificate`: `SnapshotTriple`, `EstimationCertificate`, and `GATE-STRATA-G5` independent
//!   QP replay verifier (`BD-269`).
//! - `runner`: orchestrated `execute_estimation_run` combining `fmine-belief` cuts, projections,
//!   and calibration flags into a signed-format `EstimationCertificate`.

pub mod calibration;
pub mod certificate;
pub mod runner;
pub mod scheduler;
