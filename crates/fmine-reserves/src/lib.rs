//! Determinism: BitwisePortable
//!
//! Hallmark resource and reserve register, signed human [`register::CompetentPersonAct`] records,
//! authority-ledger commit law ([`ledger`]), and exact order-independent statement-to-statement
//! roll-forward reconciliation ([`rollforward`]) (`BD-222`, `PO-HALL-2`, plan §24).
//!
//! ## Hard Invariants
//! - `INV-002` / `G-HALL-1`: [`RESERVE_DISCLOSURE_CLAIM`] is hard-wired `false`; FrankenMining
//!   never classifies resources or reserves.
//! - `G-HALL-3`: every [`register::EstimateStatement`] carries a [`register::SnapshotTriple`] and
//!   covering [`register::CompetentPersonAct`] references; public issuer assertions live separately
//!   in [`register::IssuerReserveRow`].
//! - `G-HALL-5`: non-public statements and internal sensitivity blocks never cross a public
//!   renderer boundary (`FMINE-REF-301`).
//! - `PO-HALL-2`: statement-to-statement reconciliations sum exactly in reduced rational arithmetic
//!   (`ExactRatio`) with zero rounding plugs and complete permutation invariance.

pub mod ledger;
pub mod ownership;
pub mod register;
pub mod render;
pub mod replay;
pub mod rollforward;
pub mod support_pack;

use std::fmt;

use fmine_evidence::{Refusal, RefusalCode};
use fmine_ledger::l0::L0Error;

/// Hard-wired non-goal invariant (`INV-002`, `NONGOAL-003`, plan §24.1): FrankenMining NEVER makes
/// a reserve or resource disclosure claim. Humans sign; the software supplies evidence and records.
pub const RESERVE_DISCLOSURE_CLAIM: bool = false;

/// Typed errors emitted by `fmine-reserves`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReservesError {
    /// Outside domain, invalid identifier/date, arithmetic overflow, or malformed input (`FMINE-REF-109`).
    Invalid { field: String, detail: String },
    /// Non-canonical or corrupted `FMNE` frame bytes (`FMINE-REF-505`).
    Corrupt { detail: String },
    /// Exact statement-to-statement reconciliation conservation failure (`PO-HALL-2`, `FMINE-REF-101`).
    Conservation { detail: String },
    /// Unit, metal, deposit, kind, or basis mismatch (`FMINE-REF-105`).
    BasisMismatch { detail: String },
    /// Statement missing snapshot triple or covering `CompetentPersonAct` (`G-HALL-3`, `FMINE-REF-304`).
    MissingCompetentPersonAct { detail: String },
    /// Software attempted to assign or suggest a resource/reserve class (`G-HALL-1`, `FMINE-REF-109`).
    ClassifierForbidden { detail: String },
    /// Non-public statement or internal sensitivity block offered to public renderer (`G-HALL-5`, `FMINE-REF-301`).
    MnpiWall { detail: String },
    /// Preserve the underlying provenance or time-cut refusal.
    Dependency(Refusal),
    /// Authority-ledger refusal (keeps underlying `fmine-ledger` refusal code).
    Ledger(L0Error),
}

impl ReservesError {
    pub(crate) fn invalid(field: &str, detail: impl Into<String>) -> Self {
        Self::Invalid {
            field: field.to_string(),
            detail: detail.into(),
        }
    }

    pub(crate) fn corrupt(detail: impl Into<String>) -> Self {
        Self::Corrupt {
            detail: detail.into(),
        }
    }

    /// Maps this error to its canonical registered [`Refusal`].
    #[must_use]
    pub fn to_refusal(&self) -> Refusal {
        match self {
            Self::Invalid { .. } | Self::ClassifierForbidden { .. } => {
                Refusal::new(RefusalCode::OutsidePhysicalDomain109, self.to_string())
            }
            Self::Corrupt { .. } => Refusal::new(RefusalCode::DigestMismatch505, self.to_string()),
            Self::Conservation { .. } => {
                Refusal::new(RefusalCode::Conservation101, self.to_string())
            }
            Self::BasisMismatch { .. } => {
                Refusal::new(RefusalCode::BasisMismatch105, self.to_string())
            }
            Self::MissingCompetentPersonAct { .. } => {
                Refusal::new(RefusalCode::MissingHumanToken304, self.to_string())
            }
            Self::MnpiWall { .. } => Refusal::new(RefusalCode::MnpiWall301, self.to_string()),
            Self::Dependency(r) => r.clone(),
            Self::Ledger(e) => e.to_refusal(),
        }
    }
}

impl fmt::Display for ReservesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid { field, detail } => write!(f, "{field}: {detail}"),
            Self::Corrupt { detail } => write!(f, "corrupt reserves frame: {detail}"),
            Self::Conservation { detail } => write!(f, "PO-HALL-2 conservation: {detail}"),
            Self::BasisMismatch { detail } => write!(f, "basis mismatch: {detail}"),
            Self::MissingCompetentPersonAct { detail } => write!(f, "G-HALL-3: {detail}"),
            Self::ClassifierForbidden { detail } => write!(f, "G-HALL-1: {detail}"),
            Self::MnpiWall { detail } => write!(f, "G-HALL-5: {detail}"),
            Self::Dependency(r) => f.write_str(&r.what),
            Self::Ledger(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ReservesError {}

impl From<L0Error> for ReservesError {
    fn from(e: L0Error) -> Self {
        Self::Ledger(e)
    }
}
