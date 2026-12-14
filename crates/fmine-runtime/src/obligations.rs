//! Determinism: BitwisePortable
//! Durable obligation registry (`OB-*`) and region-close leak guard (`BD-089`, `PO-BED-5`,
//! plan §26.6–§26.7).
//!
//! Tracks the plan's eight obligation families (`OB-SYNC-ACK`, `OB-SEAL`, `OB-POST`, `OB-REVIEW`, `OB-EFFECT`,
//! `OB-LAB`, `OB-TARP`, `OB-COMMIT`) scoped to owning regions. Every state transition (`Opened`, `Resolved`,
//! `Aborted`, `Indeterminate`) is recorded in an append-only journal that replays deterministically. Closing a
//! region while an obligation remains unresolved refuses with [`ObligationError::RegionLeak`] (`PO-BED-5`).
//! A linear [`ObligationLease`] records an indeterminate outcome when dropped without an explicit disposition.
//! [`DurableObligationLease`] exclusively borrows the journal until disposition.
//! [`RotatingObligationStore`] keeps the local `ob_NNNNNN.seg` chain beside the segmented journal.
//!
//! [`ObligationRegistry`] holds the journal in memory. [`DurableObligationRegistry`] writes each transition to a
//! ledger segment through `fmine-ledger`'s `SemanticSegmentWriter` before it counts, so the journal survives a
//! crash and replays on open.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::codec::{Decoder, Encoder};
use fmine_core::hash::{Digest32, blake3_hash, sha256};
use fmine_core::obligation_event::ObligationEvent;
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2, LedgerError};
use fmine_ledger::l0::{CellSnapshot, L0Error, L0Ledger};
use fmine_ledger::segment::{
    SegmentChainInspection, SegmentChainWriter, SegmentInspection, SegmentReader, SegmentState,
    SemanticSegmentWriter, VerifiedSegment,
};
use fmine_ledger::verify::verify_segment;

use crate::region::{REGIONS, RegionKind};

/// The durable obligation families of plan §26.7 (`BD-089`), in the plan's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObligationKind {
    /// A batch is shipped; resolves on an enterprise ack naming `(cell, seq, mmr_root)` (`OB-SYNC-ACK`).
    ObSyncAck,
    /// Chunks are staged; resolves when the root is published or the staged set is aborted (`OB-SEAL`).
    ObSeal,
    /// A posting slot is reserved; resolves on an FA `EntryRef` and certificate digest, or a recorded refusal
    /// (`OB-POST`).
    ObPost,
    /// A Workpaper is prepared; resolves on a human `Reviewed{against}` attestation or a rejection (`OB-REVIEW`).
    ObReview,
    /// An effect is prepared; resolves on a human authority-token decision, then reconciled actuals (`OB-EFFECT`).
    ObEffect,
    /// A sample is dispatched; resolves when the assay is received or the sample is declared lost (`OB-LAB`).
    ObLab,
    /// A trigger is raised; resolves when it is acknowledged and escalated per the TARP (`OB-TARP`).
    ObTarp,
    /// A commitment falls due; resolves on attested evidence of performance or a recorded miss (`OB-COMMIT`).
    ObCommit,
}

impl ObligationKind {
    /// Every family, in the plan's order.
    pub const ALL: [Self; 8] = [
        Self::ObSyncAck,
        Self::ObSeal,
        Self::ObPost,
        Self::ObReview,
        Self::ObEffect,
        Self::ObLab,
        Self::ObTarp,
        Self::ObCommit,
    ];

    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::ObSyncAck => "OB-SYNC-ACK",
            Self::ObSeal => "OB-SEAL",
            Self::ObPost => "OB-POST",
            Self::ObReview => "OB-REVIEW",
            Self::ObEffect => "OB-EFFECT",
            Self::ObLab => "OB-LAB",
            Self::ObTarp => "OB-TARP",
            Self::ObCommit => "OB-COMMIT",
        }
    }

    /// The family with this code, if any.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.code() == code)
    }
}

/// Lifecycle state of one durable obligation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObligationState {
    Open,
    Resolved,
    Aborted,
    /// An effect may have happened; reconcile by the original id before closing the reservation.
    Indeterminate,
}

impl ObligationState {
    /// Both a live operation and an uncertain outcome retain their durable reservation.
    #[must_use]
    pub const fn is_unresolved(self) -> bool {
        matches!(self, Self::Open | Self::Indeterminate)
    }
}

/// Summary counts of obligations by terminal and unresolved state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ObligationCounts {
    pub open: usize,
    pub resolved: usize,
    pub aborted: usize,
    pub indeterminate: usize,
}

/// Durable metadata for one obligation entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObligationRecord {
    pub obligation_id: String,
    pub kind: ObligationKind,
    pub owner_region: RegionKind,
    pub opened_at_ns: i64,
    /// Caller-supplied time of the last accepted transition, including an indeterminate outcome.
    pub last_transition_at_ns: i64,
    pub closed_at_ns: Option<i64>,
    pub state: ObligationState,
    pub resolution_note: Option<String>,
}

/// Append-only journal event written for crash-safe obligation replay (`PO-BED-5`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObligationJournalEvent {
    Opened {
        obligation_id: String,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    },
    Resolved {
        obligation_id: String,
        at_ns: i64,
        note: String,
    },
    Aborted {
        obligation_id: String,
        at_ns: i64,
        reason: String,
    },
    Indeterminate {
        obligation_id: String,
        at_ns: i64,
        reason: String,
    },
}

impl ObligationJournalEvent {
    fn obligation_id(&self) -> &str {
        match self {
            Self::Opened { obligation_id, .. }
            | Self::Resolved { obligation_id, .. }
            | Self::Aborted { obligation_id, .. }
            | Self::Indeterminate { obligation_id, .. } => obligation_id,
        }
    }

    const fn at_ns(&self) -> i64 {
        match self {
            Self::Opened { at_ns, .. }
            | Self::Resolved { at_ns, .. }
            | Self::Aborted { at_ns, .. }
            | Self::Indeterminate { at_ns, .. } => *at_ns,
        }
    }
}

/// Typed errors raised by [`ObligationRegistry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObligationError {
    EmptyId,
    DuplicateId {
        obligation_id: String,
    },
    UnknownId {
        obligation_id: String,
    },
    AlreadyClosed {
        obligation_id: String,
        state: ObligationState,
    },
    TimeWentBack {
        obligation_id: String,
        opened_at_ns: i64,
        at_ns: i64,
    },
    TransitionTimeWentBack {
        obligation_id: String,
        last_transition_at_ns: i64,
        at_ns: i64,
    },
    /// `PO-BED-5`: attempted to close `region` while obligations remained unresolved.
    RegionLeak {
        region: RegionKind,
        open_obligation_ids: Vec<String>,
    },
    /// The ledger segment refused or failed. A refused transition is not recorded; after a persistence error the
    /// handle refuses further writes and the segment must be reopened.
    Store(L0Error),
    /// The segment holds a journal this build cannot replay, or one that disagrees with the ledger's own record of
    /// which obligations are open.
    Journal {
        detail: String,
    },
}

impl fmt::Display for ObligationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyId => write!(f, "obligation_id must be non-empty"),
            Self::DuplicateId { obligation_id } => {
                write!(f, "duplicate obligation_id '{obligation_id}'")
            }
            Self::UnknownId { obligation_id } => {
                write!(f, "unknown obligation_id '{obligation_id}'")
            }
            Self::AlreadyClosed {
                obligation_id,
                state,
            } => write!(
                f,
                "obligation '{obligation_id}' is already closed in state {state:?}"
            ),
            Self::TimeWentBack {
                obligation_id,
                opened_at_ns,
                at_ns,
            } => write!(
                f,
                "obligation '{obligation_id}' transition time {at_ns} precedes opened_at_ns {opened_at_ns}"
            ),
            Self::TransitionTimeWentBack {
                obligation_id,
                last_transition_at_ns,
                at_ns,
            } => write!(
                f,
                "obligation '{obligation_id}' transition time {at_ns} precedes last_transition_at_ns {last_transition_at_ns}"
            ),
            Self::RegionLeak {
                region,
                open_obligation_ids,
            } => write!(
                f,
                "PO-BED-5 leak: cannot close region {:?} with {} open obligation(s): {}",
                region,
                open_obligation_ids.len(),
                open_obligation_ids.join(", ")
            ),
            Self::Store(e) => write!(f, "obligation journal store: {e}"),
            Self::Journal { detail } => write!(f, "obligation journal: {detail}"),
        }
    }
}

impl std::error::Error for ObligationError {}

/// Durable obligation registry enforcing `PO-BED-5` (no region closes with open obligations)
/// and deterministic journal replay after crash (`BD-089`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObligationRegistry {
    records: BTreeMap<String, ObligationRecord>,
    journal: Vec<ObligationJournalEvent>,
}

impl ObligationRegistry {
    /// Construct an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reconstruct registry state deterministically by replaying an append-only journal (`PO-BED-5`).
    pub fn replay(events: &[ObligationJournalEvent]) -> Result<Self, ObligationError> {
        let mut reg = Self::new();
        for ev in events {
            reg.apply_event(ev.clone())?;
        }
        Ok(reg)
    }

    /// Open a new durable obligation owned by `owner_region`.
    pub fn open(
        &mut self,
        obligation_id: impl Into<String>,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<(), ObligationError> {
        self.apply_event(ObligationJournalEvent::Opened {
            obligation_id: obligation_id.into(),
            kind,
            owner_region,
            at_ns,
        })
    }

    /// Reconcile an unresolved obligation as `Resolved`.
    pub fn resolve(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        note: impl Into<String>,
    ) -> Result<(), ObligationError> {
        self.apply_event(ObligationJournalEvent::Resolved {
            obligation_id: obligation_id.to_string(),
            at_ns,
            note: note.into(),
        })
    }

    /// Reconcile an unresolved obligation as explicitly `Aborted` (never silently dropped).
    pub fn abort(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: impl Into<String>,
    ) -> Result<(), ObligationError> {
        self.apply_event(ObligationJournalEvent::Aborted {
            obligation_id: obligation_id.to_string(),
            at_ns,
            reason: reason.into(),
        })
    }

    /// Record uncertainty without closing the reservation or permitting region close.
    pub fn indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: impl Into<String>,
    ) -> Result<(), ObligationError> {
        self.apply_event(ObligationJournalEvent::Indeterminate {
            obligation_id: obligation_id.to_string(),
            at_ns,
            reason: reason.into(),
        })
    }

    /// Record uncertainty for an `Open` obligation only.
    /// Use `indeterminate` to record a subsequent reconciliation attempt.
    pub fn mark_indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: impl Into<String>,
    ) -> Result<(), ObligationError> {
        if let Some(rec) = self.get(obligation_id)
            && rec.state != ObligationState::Open
        {
            return Err(ObligationError::AlreadyClosed {
                obligation_id: obligation_id.to_string(),
                state: rec.state,
            });
        }
        self.indeterminate(obligation_id, at_ns, reason)
    }

    /// Enforce `PO-BED-5`: closing `region` succeeds ONLY when zero obligations owned by `region`
    /// remain unresolved. Returns `Err(ObligationError::RegionLeak)` naming every leaked obligation.
    pub fn check_region_close(&self, region: RegionKind) -> Result<(), ObligationError> {
        let open: Vec<String> = self
            .records
            .values()
            .filter(|r| r.owner_region == region && r.state.is_unresolved())
            .map(|r| r.obligation_id.clone())
            .collect();
        if open.is_empty() {
            Ok(())
        } else {
            Err(ObligationError::RegionLeak {
                region,
                open_obligation_ids: open,
            })
        }
    }

    /// All unresolved obligations, including indeterminate outcomes (for doctor / crash recovery).
    #[must_use]
    pub fn open_obligations(&self) -> Vec<&ObligationRecord> {
        self.records
            .values()
            .filter(|r| r.state.is_unresolved())
            .collect()
    }

    /// Obligations recorded `Indeterminate` and still unresolved.
    #[must_use]
    pub fn indeterminate_obligations(&self) -> Vec<&ObligationRecord> {
        self.records
            .values()
            .filter(|rec| rec.state == ObligationState::Indeterminate)
            .collect()
    }

    /// Counts of obligations by lifecycle state.
    #[must_use]
    pub fn counts(&self) -> ObligationCounts {
        let mut counts = ObligationCounts::default();
        for rec in self.records.values() {
            match rec.state {
                ObligationState::Open => counts.open += 1,
                ObligationState::Resolved => counts.resolved += 1,
                ObligationState::Aborted => counts.aborted += 1,
                ObligationState::Indeterminate => counts.indeterminate += 1,
            }
        }
        counts
    }

    /// The OBCH header carries physical reservations. An indeterminate outcome remains
    /// unresolved in the journal after its physical reservation has been released.
    fn open_state_ids(&self) -> Vec<String> {
        self.records
            .values()
            .filter(|rec| rec.state == ObligationState::Open)
            .map(|rec| rec.obligation_id.clone())
            .collect()
    }

    /// Read-only access to the append-only obligation journal.
    #[must_use]
    pub fn journal(&self) -> &[ObligationJournalEvent] {
        &self.journal
    }

    /// Look up one obligation by id.
    #[must_use]
    pub fn get(&self, obligation_id: &str) -> Option<&ObligationRecord> {
        self.records.get(obligation_id)
    }

    fn apply_event(&mut self, event: ObligationJournalEvent) -> Result<(), ObligationError> {
        let next = self.prepare_event(&event)?;
        self.commit_event(next, event);
        Ok(())
    }

    /// Prepare only the changed record. A durable caller publishes it after the append succeeds,
    /// so a refused resolution preserves the entire prior indeterminate record without rollback.
    fn prepare_event(
        &self,
        event: &ObligationJournalEvent,
    ) -> Result<ObligationRecord, ObligationError> {
        let obligation_id = event.obligation_id();
        let at_ns = event.at_ns();
        if let ObligationJournalEvent::Opened {
            kind, owner_region, ..
        } = event
        {
            if obligation_id.trim().is_empty() {
                return Err(ObligationError::EmptyId);
            }
            if self.records.contains_key(obligation_id) {
                return Err(ObligationError::DuplicateId {
                    obligation_id: obligation_id.to_string(),
                });
            }
            return Ok(ObligationRecord {
                obligation_id: obligation_id.to_string(),
                kind: *kind,
                owner_region: *owner_region,
                opened_at_ns: at_ns,
                last_transition_at_ns: at_ns,
                closed_at_ns: None,
                state: ObligationState::Open,
                resolution_note: None,
            });
        }
        let prior = self
            .records
            .get(obligation_id)
            .ok_or_else(|| ObligationError::UnknownId {
                obligation_id: obligation_id.to_string(),
            })?;
        if !prior.state.is_unresolved() {
            return Err(ObligationError::AlreadyClosed {
                obligation_id: obligation_id.to_string(),
                state: prior.state,
            });
        }
        if at_ns < prior.opened_at_ns {
            return Err(ObligationError::TimeWentBack {
                obligation_id: obligation_id.to_string(),
                opened_at_ns: prior.opened_at_ns,
                at_ns,
            });
        }
        if at_ns < prior.last_transition_at_ns {
            return Err(ObligationError::TransitionTimeWentBack {
                obligation_id: obligation_id.to_string(),
                last_transition_at_ns: prior.last_transition_at_ns,
                at_ns,
            });
        }
        let mut next = prior.clone();
        let (state, note) = match event {
            ObligationJournalEvent::Resolved { note, .. } => (ObligationState::Resolved, note),
            ObligationJournalEvent::Aborted { reason, .. } => (ObligationState::Aborted, reason),
            ObligationJournalEvent::Indeterminate { reason, .. } => {
                (ObligationState::Indeterminate, reason)
            }
            ObligationJournalEvent::Opened { .. } => {
                return Err(ObligationError::DuplicateId {
                    obligation_id: obligation_id.to_string(),
                });
            }
        };
        next.state = state;
        next.last_transition_at_ns = at_ns;
        next.closed_at_ns = (!state.is_unresolved()).then_some(at_ns);
        next.resolution_note = Some(note.clone());
        Ok(next)
    }

    fn commit_event(&mut self, next: ObligationRecord, event: ObligationJournalEvent) {
        self.records.insert(next.obligation_id.clone(), next);
        self.journal.push(event);
    }

    /// Take back the last in-memory transition after a rotating-store append is refused.
    /// `mark_indeterminate` only starts from Open, so the prior state is Open.
    fn undo_last(&mut self) {
        match self.journal.pop() {
            Some(ObligationJournalEvent::Opened { obligation_id, .. }) => {
                self.records.remove(&obligation_id);
            }
            Some(
                ObligationJournalEvent::Resolved { obligation_id, .. }
                | ObligationJournalEvent::Aborted { obligation_id, .. }
                | ObligationJournalEvent::Indeterminate { obligation_id, .. },
            ) => {
                if let Some(rec) = self.records.get_mut(&obligation_id) {
                    rec.state = ObligationState::Open;
                    rec.closed_at_ns = None;
                    rec.resolution_note = None;
                    rec.last_transition_at_ns = rec.opened_at_ns;
                }
            }
            None => {}
        }
    }
}

/// Every batch the registry writes is at this fencing epoch: one node owns its journal's segment.
const JOURNAL_EPOCH: u64 = 1;

/// The ledger key of journal event `index`. Zero-padded, so the keys sort in journal order.
fn event_key(index: usize) -> String {
    format!("ev/{index:016}")
}

/// The ledger obligation key, which the ledger itself reserves and resolves.
fn obligation_key(obligation_id: &str) -> String {
    format!("ob/{obligation_id}")
}

/// A region's stable name in the journal: its variant name.
fn region_name(region: RegionKind) -> String {
    format!("{region:?}")
}

fn region_from_name(name: &str) -> Option<RegionKind> {
    REGIONS
        .iter()
        .map(|spec| spec.kind)
        .find(|kind| region_name(*kind) == name)
}

/// Translate runtime names through the bounded S0 wire codec, preserving legacy v1 bytes.
fn encode_event(event: &ObligationJournalEvent) -> Result<Vec<u8>, ObligationError> {
    let region;
    let wire = match event {
        ObligationJournalEvent::Opened {
            obligation_id,
            kind,
            owner_region,
            at_ns,
        } => {
            region = region_name(*owner_region);
            ObligationEvent::Opened {
                obligation_id,
                kind_code: kind.code(),
                owner_region: &region,
                at_ns: *at_ns,
            }
        }
        ObligationJournalEvent::Resolved {
            obligation_id,
            at_ns,
            note,
        } => ObligationEvent::Resolved {
            obligation_id,
            at_ns: *at_ns,
            note,
        },
        ObligationJournalEvent::Aborted {
            obligation_id,
            at_ns,
            reason,
        } => ObligationEvent::Aborted {
            obligation_id,
            at_ns: *at_ns,
            reason,
        },
        ObligationJournalEvent::Indeterminate {
            obligation_id,
            at_ns,
            reason,
        } => ObligationEvent::Indeterminate {
            obligation_id,
            at_ns: *at_ns,
            reason,
        },
    };
    wire.to_bytes().map_err(|error| ObligationError::Journal {
        detail: error.to_string(),
    })
}

fn decode_event(bytes: &[u8]) -> Result<ObligationJournalEvent, String> {
    let wire = ObligationEvent::from_bytes(bytes).map_err(|error| error.to_string())?;
    Ok(match wire {
        ObligationEvent::Opened {
            obligation_id,
            kind_code,
            owner_region,
            at_ns,
        } => {
            let kind = ObligationKind::from_code(kind_code)
                .ok_or_else(|| format!("unknown obligation family '{kind_code}'"))?;
            let owner_region = region_from_name(owner_region)
                .ok_or_else(|| format!("unknown region '{owner_region}'"))?;
            ObligationJournalEvent::Opened {
                obligation_id: obligation_id.to_string(),
                kind,
                owner_region,
                at_ns,
            }
        }
        ObligationEvent::Resolved {
            obligation_id,
            at_ns,
            note,
        } => ObligationJournalEvent::Resolved {
            obligation_id: obligation_id.to_string(),
            at_ns,
            note: note.to_string(),
        },
        ObligationEvent::Aborted {
            obligation_id,
            at_ns,
            reason,
        } => ObligationJournalEvent::Aborted {
            obligation_id: obligation_id.to_string(),
            at_ns,
            reason: reason.to_string(),
        },
        ObligationEvent::Indeterminate {
            obligation_id,
            at_ns,
            reason,
        } => ObligationJournalEvent::Indeterminate {
            obligation_id: obligation_id.to_string(),
            at_ns,
            reason: reason.to_string(),
        },
    })
}

/// An [`ObligationRegistry`] whose journal lives in one ledger cell's `FMT-SEG-1` log (`BD-089`, `PO-BED-5`).
///
/// Each transition is one ledger batch: a `Put` of the encoded event under `ev/<index>`, with a
/// `ReserveObligation` (opened) or `ResolveObligation` (resolved or aborted) of `ob/<id>`. Indeterminate outcomes
/// add only their event and retain the reservation. The registry checks the transition first and publishes the
/// new record only after the batch is synced. [`Self::open`] replays events and requires the open-obligation set to
/// equal the registry's. The log brings its CRCs, hash chain, exclusive lock and torn-tail refusal: a torn
/// segment does not open until `fmine repair` has run, so a crash never drops an acknowledged transition silently.
/// [`Self::create_segmented`] bounds individual files and preserves the same cell across rotations.
#[derive(Debug)]
pub struct DurableObligationRegistry {
    writer: ObligationStore,
    registry: ObligationRegistry,
    persistence_error: Option<ObligationError>,
}

#[derive(Debug)]
enum ObligationStore {
    Single(Box<SemanticSegmentWriter>),
    Segmented(Box<SegmentChainWriter>),
}

impl ObligationStore {
    fn ledger(&self) -> &L0Ledger {
        match self {
            Self::Single(writer) => writer.ledger(),
            Self::Segmented(writer) => writer.ledger(),
        }
    }

    fn cell_id(&self) -> &str {
        match self {
            Self::Single(writer) => writer.cell_id(),
            Self::Segmented(writer) => writer.cell_id(),
        }
    }

    fn snapshot(&self) -> Result<CellSnapshot, L0Error> {
        match self {
            Self::Single(writer) => writer.snapshot(),
            Self::Segmented(writer) => writer.snapshot(),
        }
    }

    fn append(&mut self, batch: &DeltaBatch) -> Result<Digest32, L0Error> {
        match self {
            Self::Single(writer) => writer.append(batch),
            Self::Segmented(writer) => writer.append(batch),
        }
    }
}

/// Read-only, physically and semantically verified journal state. Inspection never creates a segment.
#[derive(Debug)]
pub struct ObligationInspection {
    pub registry: ObligationRegistry,
    pub head_hash: Digest32,
    pub segments: Vec<VerifiedSegment>,
}

impl DurableObligationRegistry {
    /// Create a new journal segment at `path` for ledger cell `cell_id`.
    pub fn create(path: &Path, cell_id: impl Into<String>) -> Result<Self, ObligationError> {
        let writer =
            SemanticSegmentWriter::create(path, cell_id).map_err(ObligationError::Store)?;
        Ok(Self {
            writer: ObligationStore::Single(Box::new(writer)),
            registry: ObligationRegistry::new(),
            persistence_error: None,
        })
    }

    /// Reopen the journal at `path` and replay it (`PO-BED-5` replay).
    pub fn open(path: &Path) -> Result<Self, ObligationError> {
        let writer = SemanticSegmentWriter::open_append(path).map_err(ObligationError::Store)?;
        Self::from_store(ObligationStore::Single(Box::new(writer)))
    }

    /// Create a bounded, rotating journal in a new directory (`bd-87xv.1`).
    /// `max_segment_bytes` includes headers, frames and the reserved sealing footer.
    pub fn create_segmented(
        directory: &Path,
        cell_id: impl Into<String>,
        max_segment_bytes: u64,
    ) -> Result<Self, ObligationError> {
        let writer = SegmentChainWriter::create(directory, cell_id, max_segment_bytes)
            .map_err(ObligationError::Store)?;
        Ok(Self {
            writer: ObligationStore::Segmented(Box::new(writer)),
            registry: ObligationRegistry::new(),
            persistence_error: None,
        })
    }

    /// Verify and replay every segment before resuming the journal. A corrupt or torn segment refuses.
    pub fn open_segmented(
        directory: &Path,
        max_segment_bytes: u64,
    ) -> Result<Self, ObligationError> {
        let mut registry = ObligationRegistry::new();
        let mut replay_error = None;
        let writer = SegmentChainWriter::open_validated(directory, max_segment_bytes, |snapshot| {
            match Self::replay_snapshot(snapshot) {
                Ok(replayed) => {
                    registry = replayed;
                    Ok(())
                }
                Err(error) => {
                    let detail = error.to_string();
                    replay_error = Some(error);
                    Err(L0Error::ConservationViolation {
                        cell_id: snapshot.cell_id.clone(),
                        detail,
                    })
                }
            }
        });
        if let Some(error) = replay_error {
            return Err(error);
        }
        Ok(Self {
            writer: ObligationStore::Segmented(Box::new(writer.map_err(ObligationError::Store)?)),
            registry,
            persistence_error: None,
        })
    }

    /// Adopt an already-locked chain without reopening it or changing any bytes.
    /// This preserves the exclusive recovery lock through journal replay and writer activation.
    pub fn from_segmented_writer(writer: SegmentChainWriter) -> Result<Self, ObligationError> {
        Self::from_store(ObligationStore::Segmented(Box::new(writer)))
    }

    /// Recovery already validated this registry under the writer's retained exclusive locks.
    /// Publish that exact state without I/O or another fallible replay after clearing the gate.
    pub(crate) fn from_verified_segmented(
        writer: SegmentChainWriter,
        registry: ObligationRegistry,
    ) -> Self {
        Self {
            writer: ObligationStore::Segmented(Box::new(writer)),
            registry,
            persistence_error: None,
        }
    }

    /// Verify the full chain and obligation lifecycle without writing to the journal directory.
    pub fn inspect_segmented(directory: &Path) -> Result<ObligationInspection, ObligationError> {
        let inspected = SegmentChainWriter::inspect(directory).map_err(ObligationError::Store)?;
        Self::inspect_chain(&inspected)
    }

    /// Check obligation semantics in a chain that the caller has already physically verified.
    /// Recovery callers retain the chain's inspection lock while using the returned state.
    pub fn inspect_chain(
        inspected: &SegmentChainInspection,
    ) -> Result<ObligationInspection, ObligationError> {
        let registry = Self::replay_snapshot(&inspected.snapshot)?;
        Ok(ObligationInspection {
            registry,
            head_hash: inspected.snapshot.head_hash,
            segments: inspected.segments.clone(),
        })
    }

    /// Number of physical files in this journal, including its active segment.
    #[must_use]
    pub fn segment_count(&self) -> usize {
        match &self.writer {
            ObligationStore::Single(_) => 1,
            ObligationStore::Segmented(writer) => writer.segment_count(),
        }
    }

    fn from_store(writer: ObligationStore) -> Result<Self, ObligationError> {
        let snapshot = writer.snapshot().map_err(ObligationError::Store)?;
        let registry = Self::replay_snapshot(&snapshot)?;
        Ok(Self {
            writer,
            registry,
            persistence_error: None,
        })
    }

    fn replay_snapshot(snapshot: &CellSnapshot) -> Result<ObligationRegistry, ObligationError> {
        let journal = |detail: String| ObligationError::Journal { detail };
        let mut events = Vec::with_capacity(snapshot.live_keys.len());
        for (index, (key, version)) in snapshot.live_keys.iter().enumerate() {
            if *key != event_key(index) {
                return Err(journal(format!("key '{key}' where event {index} belongs")));
            }
            if version.kind != DeltaKind::Put {
                return Err(journal(format!("event '{key}' was superseded")));
            }
            events
                .push(decode_event(&version.payload).map_err(|e| journal(format!("{key}: {e}")))?);
        }
        let registry = ObligationRegistry::replay(&events)
            .map_err(|e| journal(format!("replay refused: {e}")))?;
        let open: BTreeSet<String> = registry
            .open_obligations()
            .iter()
            .map(|rec| obligation_key(&rec.obligation_id))
            .collect();
        if open != snapshot.open_obligations {
            return Err(journal(format!(
                "the ledger holds open {:?}, the journal {open:?}",
                snapshot.open_obligations
            )));
        }
        Ok(registry)
    }

    /// The replayed registry.
    #[must_use]
    pub const fn registry(&self) -> &ObligationRegistry {
        &self.registry
    }

    /// An uncertain persistence outcome or a failed automatic lease disposition. The first error
    /// remains observable; reopen and replay the journal before attempting another write.
    #[must_use]
    pub const fn persistence_error(&self) -> Option<&ObligationError> {
        self.persistence_error.as_ref()
    }

    pub fn check_persistence(&self) -> Result<(), ObligationError> {
        match &self.persistence_error {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    /// See [`ObligationRegistry::check_region_close`].
    pub fn check_region_close(&self, region: RegionKind) -> Result<(), ObligationError> {
        self.check_persistence()?;
        self.registry.check_region_close(region)
    }

    /// Persist the reservation before returning the unique handle used around the external effect.
    /// Dropping this handle records uncertainty; a hard kill still leaves its prior reservation live.
    pub fn lease(
        &mut self,
        obligation_id: impl Into<String>,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<DurableObligationLease<'_>, ObligationError> {
        let obligation_id = obligation_id.into();
        self.open_obligation(obligation_id.clone(), kind, owner_region, at_ns)?;
        Ok(DurableObligationLease {
            registry: self,
            obligation_id,
            kind,
            last_known_at_ns: at_ns,
            settled: false,
        })
    }

    /// Open an obligation and persist it; see [`ObligationRegistry::open`].
    pub fn open_obligation(
        &mut self,
        obligation_id: impl Into<String>,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<(), ObligationError> {
        self.persist_event(ObligationJournalEvent::Opened {
            obligation_id: obligation_id.into(),
            kind,
            owner_region,
            at_ns,
        })
    }

    /// Resolve an obligation and persist it; see [`ObligationRegistry::resolve`].
    pub fn resolve(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        note: impl Into<String>,
    ) -> Result<(), ObligationError> {
        self.persist_event(ObligationJournalEvent::Resolved {
            obligation_id: obligation_id.to_string(),
            at_ns,
            note: note.into(),
        })
    }

    /// Abort an obligation and persist it; see [`ObligationRegistry::abort`].
    pub fn abort(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: impl Into<String>,
    ) -> Result<(), ObligationError> {
        self.persist_event(ObligationJournalEvent::Aborted {
            obligation_id: obligation_id.to_string(),
            at_ns,
            reason: reason.into(),
        })
    }

    /// Persist an uncertain outcome while retaining its L0 reservation and region leak guard.
    pub fn indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: impl Into<String>,
    ) -> Result<(), ObligationError> {
        self.persist_event(ObligationJournalEvent::Indeterminate {
            obligation_id: obligation_id.to_string(),
            at_ns,
            reason: reason.into(),
        })
    }

    /// Record uncertainty for an `Open` obligation only. See [`ObligationRegistry::mark_indeterminate`].
    pub fn mark_indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: impl Into<String>,
    ) -> Result<(), ObligationError> {
        if let Some(rec) = self.registry.get(obligation_id)
            && rec.state != ObligationState::Open
        {
            return Err(ObligationError::AlreadyClosed {
                obligation_id: obligation_id.to_string(),
                state: rec.state,
            });
        }
        self.indeterminate(obligation_id, at_ns, reason)
    }

    /// Deterministic BLAKE3 digest of this registry's ledger head and event count.
    #[must_use]
    pub fn head_digest(&self) -> Digest32 {
        let cell_id = self.writer.cell_id();
        let head = self
            .writer
            .ledger()
            .head_hash(cell_id)
            .unwrap_or(Digest32([0u8; 32]));
        let mmr = self
            .writer
            .ledger()
            .mmr_root(cell_id)
            .unwrap_or(Digest32([0u8; 32]));
        let mut enc = Encoder::new_frame(*b"OBHD", 1);
        enc.put_str(cell_id);
        enc.put_u64(self.registry.journal.len() as u64);
        enc.put_fixed(head.as_bytes());
        enc.put_fixed(mmr.as_bytes());
        blake3_hash(&enc.finish())
    }

    fn persist_event(&mut self, event: ObligationJournalEvent) -> Result<(), ObligationError> {
        self.check_persistence()?;
        let next = self.registry.prepare_event(&event)?;
        if let Err(error) = self.append_event(&event) {
            // Size/codec refusals happen before append. All other store errors require replay;
            // an unacknowledged frame may already be on disk even though memory stays unchanged.
            if matches!(&error, ObligationError::Store(store) if !matches!(
                store,
                L0Error::Ledger(LedgerError::Codec(_) | LedgerError::InvalidField { .. })
            )) {
                self.remember_persistence_error(error.clone());
            }
            return Err(error);
        }
        self.registry.commit_event(next, event);
        Ok(())
    }

    fn remember_persistence_error(&mut self, error: ObligationError) {
        if self.persistence_error.is_none() {
            self.persistence_error = Some(error);
        }
    }

    fn append_event(&mut self, event: &ObligationJournalEvent) -> Result<(), ObligationError> {
        let index = self.registry.journal.len();
        let cell_id = self.writer.cell_id().to_string();
        let state = self.writer.ledger();
        let seq = state
            .committed_count(&cell_id)
            .map_err(ObligationError::Store)?;
        let prev_hash = state.head_hash(&cell_id).map_err(ObligationError::Store)?;
        let mut deltas = vec![DeltaOp::new(
            event_key(index),
            DeltaKind::Put,
            encode_event(event)?,
        )];
        let obligation_delta = match event {
            ObligationJournalEvent::Opened { .. } => Some(DeltaKind::ReserveObligation),
            ObligationJournalEvent::Resolved { .. } | ObligationJournalEvent::Aborted { .. } => {
                Some(DeltaKind::ResolveObligation)
            }
            ObligationJournalEvent::Indeterminate { .. } => None,
        };
        if let Some(kind) = obligation_delta {
            deltas.push(DeltaOp::new(
                obligation_key(event.obligation_id()),
                kind,
                Vec::new(),
            ));
        }
        deltas.sort();
        let batch = DeltaBatch {
            format_version: FMT_LEDGER_V2,
            cell_id: cell_id.clone(),
            epoch: JOURNAL_EPOCH,
            seq,
            prev_hash,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id,
                ledger_epoch: JOURNAL_EPOCH,
                commit_sequence: seq,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: prev_hash,
            },
            deltas,
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        self.writer
            .append(&batch)
            .map(|_| ())
            .map_err(ObligationError::Store)
    }
}

/// A unique, durable reservation around one effect (`bd-87xv.1`, `PO-BED-5`).
///
/// The registry is exclusively borrowed until the lease is consumed or dropped. `committed`,
/// `aborted` and `indeterminate` consume the lease; only a successful durable disposition disarms
/// its drop guard. An unexpected drop (including panic unwinding) records `Indeterminate` at the
/// last caller-supplied timestamp. No ambient clock is consulted. A failed drop write leaves the
/// prior reservation unresolved and is exposed by [`DurableObligationRegistry::persistence_error`].
/// A process killed before Drop runs also retains the reservation written by `lease`.
#[derive(Debug)]
#[must_use = "an obligation lease must be committed, aborted, or declared indeterminate"]
pub struct DurableObligationLease<'a> {
    registry: &'a mut DurableObligationRegistry,
    obligation_id: String,
    kind: ObligationKind,
    last_known_at_ns: i64,
    settled: bool,
}

impl DurableObligationLease<'_> {
    #[must_use]
    pub fn obligation_id(&self) -> &str {
        &self.obligation_id
    }

    #[must_use]
    pub const fn kind(&self) -> ObligationKind {
        self.kind
    }

    /// Record the effect's confirmed result and release the obligation reservation.
    pub fn committed(mut self, at_ns: i64, note: impl Into<String>) -> Result<(), ObligationError> {
        self.last_known_at_ns = self.last_known_at_ns.max(at_ns);
        let result = self.registry.resolve(&self.obligation_id, at_ns, note);
        self.settled = result.is_ok();
        result
    }

    /// Record a confirmed refusal or cancellation and release the reservation.
    pub fn aborted(mut self, at_ns: i64, reason: impl Into<String>) -> Result<(), ObligationError> {
        self.last_known_at_ns = self.last_known_at_ns.max(at_ns);
        let result = self.registry.abort(&self.obligation_id, at_ns, reason);
        self.settled = result.is_ok();
        result
    }

    /// Record uncertainty. Reconciliation must later resolve or abort the same obligation id.
    pub fn indeterminate(
        mut self,
        at_ns: i64,
        reason: impl Into<String>,
    ) -> Result<(), ObligationError> {
        self.last_known_at_ns = self.last_known_at_ns.max(at_ns);
        let result = self
            .registry
            .indeterminate(&self.obligation_id, at_ns, reason);
        self.settled = result.is_ok();
        result
    }
}

impl Drop for DurableObligationLease<'_> {
    fn drop(&mut self) {
        if !self.settled {
            let result = self.registry.indeterminate(
                &self.obligation_id,
                self.last_known_at_ns,
                "lease dropped without a durable committed, aborted or indeterminate outcome",
            );
            if let Err(error) = result {
                // Drop cannot return a failure. Preserve it in the registry and refuse subsequent
                // operations, including a region close, until the persisted state is reopened.
                self.registry.remember_persistence_error(error);
            }
        }
    }
}

/// Sink abstraction allowing [`ObligationLease`] to enforce linear resolution against an
/// in-memory [`ObligationRegistry`], a single-segment [`DurableObligationRegistry`], a
/// multi-segment [`RotatingObligationStore`], or a shared `Arc<Mutex<S>>`.
pub trait ObligationSink {
    fn sink_open(
        &mut self,
        obligation_id: &str,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<(), ObligationError>;

    fn sink_resolve(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        note: &str,
    ) -> Result<(), ObligationError>;

    fn sink_abort(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError>;

    fn sink_indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError>;
}

impl ObligationSink for ObligationRegistry {
    fn sink_open(
        &mut self,
        obligation_id: &str,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<(), ObligationError> {
        self.open(obligation_id, kind, owner_region, at_ns)
    }

    fn sink_resolve(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        note: &str,
    ) -> Result<(), ObligationError> {
        self.resolve(obligation_id, at_ns, note)
    }

    fn sink_abort(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError> {
        self.abort(obligation_id, at_ns, reason)
    }

    fn sink_indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError> {
        self.mark_indeterminate(obligation_id, at_ns, reason)
    }
}

impl ObligationSink for DurableObligationRegistry {
    fn sink_open(
        &mut self,
        obligation_id: &str,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<(), ObligationError> {
        self.open_obligation(obligation_id, kind, owner_region, at_ns)
    }

    fn sink_resolve(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        note: &str,
    ) -> Result<(), ObligationError> {
        self.resolve(obligation_id, at_ns, note)
    }

    fn sink_abort(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError> {
        self.abort(obligation_id, at_ns, reason)
    }

    fn sink_indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError> {
        self.mark_indeterminate(obligation_id, at_ns, reason)
    }
}

impl<S: ObligationSink> ObligationSink for &mut S {
    fn sink_open(
        &mut self,
        obligation_id: &str,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<(), ObligationError> {
        (**self).sink_open(obligation_id, kind, owner_region, at_ns)
    }

    fn sink_resolve(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        note: &str,
    ) -> Result<(), ObligationError> {
        (**self).sink_resolve(obligation_id, at_ns, note)
    }

    fn sink_abort(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError> {
        (**self).sink_abort(obligation_id, at_ns, reason)
    }

    fn sink_indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError> {
        (**self).sink_indeterminate(obligation_id, at_ns, reason)
    }
}

impl<S: ObligationSink> ObligationSink for Arc<Mutex<S>> {
    fn sink_open(
        &mut self,
        obligation_id: &str,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<(), ObligationError> {
        let mut guard = self.lock().map_err(|_| ObligationError::Journal {
            detail: "obligation sink mutex poisoned".to_string(),
        })?;
        guard.sink_open(obligation_id, kind, owner_region, at_ns)
    }

    fn sink_resolve(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        note: &str,
    ) -> Result<(), ObligationError> {
        let mut guard = self.lock().map_err(|_| ObligationError::Journal {
            detail: "obligation sink mutex poisoned".to_string(),
        })?;
        guard.sink_resolve(obligation_id, at_ns, note)
    }

    fn sink_abort(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError> {
        let mut guard = self.lock().map_err(|_| ObligationError::Journal {
            detail: "obligation sink mutex poisoned".to_string(),
        })?;
        guard.sink_abort(obligation_id, at_ns, reason)
    }

    fn sink_indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError> {
        let mut guard = self.lock().map_err(|_| ObligationError::Journal {
            detail: "obligation sink mutex poisoned".to_string(),
        })?;
        guard.sink_indeterminate(obligation_id, at_ns, reason)
    }
}

/// Linear typestate lease for one open durable obligation (`NB-20.1`, `PO-BED-5`, `INT-AS-001`
/// criterion 4).
///
/// Callers must explicitly consume the lease via [`Self::commit`], [`Self::abort`], or
/// [`Self::mark_indeterminate`]. If the lease is dropped without being explicitly settled (for
/// instance on early `?` return or cancellation unwind), its `Drop` implementation automatically
/// records `ObligationState::Indeterminate` against the backing sink so no obligation is ever
/// silently dropped.
#[must_use = "ObligationLease must be explicitly resolved via commit, abort, or mark_indeterminate"]
pub struct ObligationLease<S: ObligationSink> {
    sink: S,
    obligation_id: String,
    kind: ObligationKind,
    owner_region: RegionKind,
    opened_at_ns: i64,
    settled: bool,
}

impl<S: ObligationSink> ObligationLease<S> {
    /// Open a new durable obligation and return its linear lease guard.
    pub fn open(
        mut sink: S,
        obligation_id: impl Into<String>,
        kind: ObligationKind,
        owner_region: RegionKind,
        opened_at_ns: i64,
    ) -> Result<Self, ObligationError> {
        let obligation_id = obligation_id.into();
        sink.sink_open(&obligation_id, kind, owner_region, opened_at_ns)?;
        Ok(Self {
            sink,
            obligation_id,
            kind,
            owner_region,
            opened_at_ns,
            settled: false,
        })
    }

    #[must_use]
    pub fn obligation_id(&self) -> &str {
        &self.obligation_id
    }

    #[must_use]
    pub const fn kind(&self) -> ObligationKind {
        self.kind
    }

    #[must_use]
    pub const fn owner_region(&self) -> RegionKind {
        self.owner_region
    }

    /// Consume the lease and transition the obligation to `Resolved`.
    pub fn commit(mut self, at_ns: i64, note: impl AsRef<str>) -> Result<(), ObligationError> {
        self.sink
            .sink_resolve(&self.obligation_id, at_ns, note.as_ref())?;
        self.settled = true;
        Ok(())
    }

    /// Consume the lease and transition the obligation to `Aborted`.
    pub fn abort(mut self, at_ns: i64, reason: impl AsRef<str>) -> Result<(), ObligationError> {
        self.sink
            .sink_abort(&self.obligation_id, at_ns, reason.as_ref())?;
        self.settled = true;
        Ok(())
    }

    /// Consume the lease and transition the obligation to `Indeterminate`.
    pub fn mark_indeterminate(
        mut self,
        at_ns: i64,
        reason: impl AsRef<str>,
    ) -> Result<(), ObligationError> {
        self.sink
            .sink_indeterminate(&self.obligation_id, at_ns, reason.as_ref())?;
        self.settled = true;
        Ok(())
    }
}

impl<S: ObligationSink> Drop for ObligationLease<S> {
    fn drop(&mut self) {
        if !self.settled {
            let _ = self.sink.sink_indeterminate(
                &self.obligation_id,
                self.opened_at_ns,
                "obligation lease dropped without explicit resolution (PO-BED-5)",
            );
            self.settled = true;
        }
    }
}

/// Default per-segment byte threshold before rotating to the next `ob_NNNNNN.seg` file (16 MiB).
pub const DEFAULT_MAX_OBLIGATION_SEGMENT_BYTES: u64 = 16 * 1024 * 1024;

/// Minimum allowed rotation threshold (`512` bytes) so deterministic tests can rotate across
/// multiple segments rapidly.
pub const MIN_OBLIGATION_SEGMENT_BYTES: u64 = 512;

const CHAIN_META_KEY: &str = "meta/chain";
const CHAIN_META_TAG: [u8; 4] = *b"OBCH";
const CHAIN_META_VERSION: u16 = 1;
const MAX_CARRIED_OPEN_IDS: usize = 65_536;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ObligationChainMeta {
    base_cell_id: String,
    segment_index: u32,
    prev_segment_root: Digest32,
    start_event_index: u64,
    carried_open_ids: Vec<String>,
}

impl ObligationChainMeta {
    fn encode(&self) -> Result<Vec<u8>, ObligationError> {
        let mut enc = Encoder::new_frame(CHAIN_META_TAG, CHAIN_META_VERSION);
        enc.put_str(&self.base_cell_id);
        enc.put_u32(self.segment_index);
        enc.put_fixed(self.prev_segment_root.as_bytes());
        enc.put_u64(self.start_event_index);
        enc.put_canonical_seq(&self.carried_open_ids, |e, id| e.put_str(id))
            .map_err(|e| ObligationError::Journal {
                detail: format!("failed to encode carried_open_ids: {e}"),
            })?;
        Ok(enc.finish())
    }

    fn decode(bytes: &[u8]) -> Result<Self, ObligationError> {
        let journal = |detail: String| ObligationError::Journal { detail };
        let mut dec = Decoder::open_frame(
            bytes,
            CHAIN_META_TAG,
            CHAIN_META_VERSION,
            CHAIN_META_VERSION,
        )
        .map_err(|e| journal(format!("chain meta frame: {e}")))?;
        let max = bytes.len();
        let base_cell_id = dec
            .get_str(max)
            .map_err(|e| journal(format!("chain meta base_cell_id: {e}")))?
            .to_string();
        let segment_index = dec
            .get_u32()
            .map_err(|e| journal(format!("chain meta segment_index: {e}")))?;
        let prev_segment_root = Digest32(
            dec.get_fixed::<32>()
                .map_err(|e| journal(format!("chain meta prev_segment_root: {e}")))?,
        );
        let start_event_index = dec
            .get_u64()
            .map_err(|e| journal(format!("chain meta start_event_index: {e}")))?;
        let carried_count = dec
            .get_u32()
            .map_err(|e| journal(format!("chain meta carried_count: {e}")))?
            as usize;
        if carried_count > MAX_CARRIED_OPEN_IDS {
            return Err(journal(format!(
                "carried_open_ids count {carried_count} exceeds cap {MAX_CARRIED_OPEN_IDS}"
            )));
        }
        // Pre-allocation OOM guard: each carried string needs at least 5 bytes (4B len + 1B id).
        if carried_count.saturating_mul(5) > dec.remaining() {
            return Err(journal(format!(
                "carried_open_ids count {carried_count} exceeds remaining {} bytes",
                dec.remaining()
            )));
        }
        let mut carried_open_ids: Vec<String> = Vec::with_capacity(carried_count);
        for _ in 0..carried_count {
            let id = dec
                .get_str(max)
                .map_err(|e| journal(format!("chain meta carried id: {e}")))?
                .to_string();
            if let Some(prev) = carried_open_ids.last()
                && prev >= &id
            {
                return Err(journal(
                    "carried_open_ids are not strictly ascending".to_string(),
                ));
            }
            carried_open_ids.push(id);
        }
        dec.finish()
            .map_err(|e| journal(format!("chain meta finish: {e}")))?;
        Ok(Self {
            base_cell_id,
            segment_index,
            prev_segment_root,
            start_event_index,
            carried_open_ids,
        })
    }
}

fn segment_filename(index: u32) -> String {
    format!("ob_{index:06}.seg")
}

fn segment_cell_id(base_cell_id: &str, index: u32) -> String {
    format!("{base_cell_id}#seg={index:06}")
}

fn parse_segment_filename(name: &str) -> Option<u32> {
    let middle = name.strip_prefix("ob_")?.strip_suffix(".seg")?;
    if middle.len() != 6 || !middle.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let idx = middle.parse::<u32>().ok()?;
    (idx >= 1).then_some(idx)
}

fn segment_chain_root(
    segment_index: u32,
    head_hash: Digest32,
    mmr_root: Digest32,
    file_sha256: Digest32,
) -> Digest32 {
    let mut enc = Encoder::new_frame(*b"OBRT", 1);
    enc.put_u32(segment_index);
    enc.put_fixed(head_hash.as_bytes());
    enc.put_fixed(mmr_root.as_bytes());
    enc.put_fixed(file_sha256.as_bytes());
    blake3_hash(&enc.finish())
}

fn compute_store_head_digest(
    base_cell_id: &str,
    segments: &[VerifiedObligationSegment],
    total_events: u64,
) -> Digest32 {
    if segments.is_empty() {
        return Digest32([0u8; 32]);
    }
    let mut enc = Encoder::new_frame(*b"OBSH", 1);
    enc.put_str(base_cell_id);
    enc.put_u32(segments.len() as u32);
    enc.put_u64(total_events);
    for seg in segments {
        enc.put_u32(seg.segment_index);
        enc.put_fixed(seg.chain_root.as_bytes());
    }
    blake3_hash(&enc.finish())
}

/// Read-only verification summary for one `ob_NNNNNN.seg` segment in a [`RotatingObligationStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedObligationSegment {
    pub segment_index: u32,
    pub path: PathBuf,
    pub sealed: bool,
    pub record_count: u64,
    pub event_count: u64,
    pub head_hash: Digest32,
    pub mmr_root: Digest32,
    pub file_sha256: Digest32,
    pub chain_root: Digest32,
}

/// Complete read-only audit result for a rotating obligation WAL directory (`fmine doctor` /
/// `fmined --clearance`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RotatingObligationInspection {
    pub dir: PathBuf,
    pub base_cell_id: String,
    pub segments: Vec<VerifiedObligationSegment>,
    pub registry: ObligationRegistry,
    pub head_digest: Digest32,
}

impl RotatingObligationInspection {
    #[must_use]
    pub fn segment_count(&self) -> u32 {
        self.segments.len() as u32
    }

    #[must_use]
    pub fn total_events(&self) -> u64 {
        self.registry.journal().len() as u64
    }
}

/// Multi-segment rotating durable obligation WAL (`ob_000001.seg..N`, `NB-20.1`, `PO-BED-5`).
///
/// Every closed segment `1..N-1` is sealed with a verified `SEGF` footer and chained into
/// segment `k+1`'s `meta/chain` (`OBCH` v1) via `prev_segment_root = BLAKE3(k, head, mmr, file_sha256)`.
/// Open obligations are explicitly carried forward as `ReserveObligation` deltas in segment `k+1`'s
/// header batch so each `FMT-SEG-1` segment remains independently verifiable by `verify_segment`
/// while cross-segment resolution replays bit-identically across restarts and crashes.
#[derive(Debug)]
pub struct RotatingObligationStore {
    dir: PathBuf,
    base_cell_id: String,
    max_segment_bytes: u64,
    current_index: u32,
    current_path: PathBuf,
    current_segment_events: u64,
    writer: Option<SemanticSegmentWriter>,
    sealed_segments: Vec<VerifiedObligationSegment>,
    registry: ObligationRegistry,
}

impl RotatingObligationStore {
    /// Open an existing rotating obligation WAL directory, or create segment 1 (`ob_000001.seg`)
    /// if the directory is empty or does not yet exist.
    pub fn open_or_create(
        dir: impl AsRef<Path>,
        base_cell_id: impl Into<String>,
        max_segment_bytes: u64,
    ) -> Result<Self, ObligationError> {
        let dir = dir.as_ref();
        let base_cell_id = base_cell_id.into();
        if max_segment_bytes < MIN_OBLIGATION_SEGMENT_BYTES {
            return Err(ObligationError::Journal {
                detail: format!(
                    "max_segment_bytes {max_segment_bytes} below minimum {MIN_OBLIGATION_SEGMENT_BYTES}"
                ),
            });
        }
        if base_cell_id.trim().is_empty() || base_cell_id.trim() != base_cell_id {
            return Err(ObligationError::Journal {
                detail: format!("invalid obligation base_cell_id '{base_cell_id}'"),
            });
        }
        fs::create_dir_all(dir).map_err(|e| ObligationError::Journal {
            detail: format!("failed to create obligations dir '{}': {e}", dir.display()),
        })?;
        let discovered = discover_segment_files(dir)?;
        if discovered.is_empty() {
            Self::create_fresh(dir, base_cell_id, max_segment_bytes)
        } else {
            let store = Self::open(dir, max_segment_bytes)?;
            if store.base_cell_id != base_cell_id {
                return Err(ObligationError::Journal {
                    detail: format!(
                        "obligation store belongs to cell '{}', expected '{base_cell_id}'",
                        store.base_cell_id
                    ),
                });
            }
            Ok(store)
        }
    }

    fn create_fresh(
        dir: &Path,
        base_cell_id: String,
        max_segment_bytes: u64,
    ) -> Result<Self, ObligationError> {
        let seg_path = dir.join(segment_filename(1));
        let mut writer =
            SemanticSegmentWriter::create(&seg_path, segment_cell_id(&base_cell_id, 1))
                .map_err(ObligationError::Store)?;
        let meta = ObligationChainMeta {
            base_cell_id: base_cell_id.clone(),
            segment_index: 1,
            prev_segment_root: Digest32([0u8; 32]),
            start_event_index: 0,
            carried_open_ids: Vec::new(),
        };
        append_chain_header_batch(&mut writer, &meta)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            base_cell_id,
            max_segment_bytes,
            current_index: 1,
            current_path: seg_path,
            current_segment_events: 0,
            writer: Some(writer),
            sealed_segments: Vec::new(),
            registry: ObligationRegistry::new(),
        })
    }

    /// Read-only verification and replay of every `ob_NNNNNN.seg` file in `dir` (`fmine doctor` /
    /// `fmined --clearance`). Refuses gaps, unexpected `.seg` files, 1-byte tampering, broken
    /// `prev_segment_root` links, torn tails, or carried-open mismatches.
    pub fn inspect_dir(dir: &Path) -> Result<RotatingObligationInspection, ObligationError> {
        let discovered = discover_segment_files(dir)?;
        if discovered.is_empty() {
            return Ok(RotatingObligationInspection {
                dir: dir.to_path_buf(),
                base_cell_id: String::new(),
                segments: Vec::new(),
                registry: ObligationRegistry::new(),
                head_digest: Digest32([0u8; 32]),
            });
        }
        let journal = |detail: String| ObligationError::Journal { detail };
        let mut base_cell_id: Option<String> = None;
        let mut expected_prev_root = Digest32([0u8; 32]);
        let mut expected_event_index: u64 = 0;
        let mut registry = ObligationRegistry::new();
        let mut verified_segments = Vec::with_capacity(discovered.len());

        for (pos, (seg_index, seg_path)) in discovered.iter().enumerate() {
            let expected_index = u32::try_from(pos + 1)
                .map_err(|_| journal("obligation segment index overflowed u32".to_string()))?;
            if *seg_index != expected_index {
                return Err(journal(format!(
                    "obligation segment gap: expected ob_{expected_index:06}.seg, found ob_{seg_index:06}.seg"
                )));
            }
            let ver = verify_segment(seg_path).map_err(|e| {
                journal(format!(
                    "segment ob_{seg_index:06}.seg verification failed: {e}"
                ))
            })?;
            if ver.torn_bytes > 0 {
                return Err(journal(format!(
                    "segment ob_{seg_index:06}.seg has {} torn tail byte(s) ({})",
                    ver.torn_bytes,
                    ver.issue.as_deref().unwrap_or("torn tail")
                )));
            }
            let is_last = pos + 1 == discovered.len();
            let sealed = ver.status == "sealed";
            if !is_last && !sealed {
                return Err(journal(format!(
                    "non-final segment ob_{seg_index:06}.seg is '{}' instead of 'sealed'",
                    ver.status
                )));
            }
            let inspection: SegmentInspection = SegmentReader::open(seg_path).map_err(|e| {
                journal(format!(
                    "segment ob_{seg_index:06}.seg inspection failed: {e}"
                ))
            })?;
            if matches!(inspection.state, SegmentState::TornTail { .. }) {
                return Err(journal(format!(
                    "segment ob_{seg_index:06}.seg has torn tail"
                )));
            }
            let snapshot = inspection
                .replay_semantics()
                .map_err(ObligationError::Store)?;
            let meta_ver = snapshot.live_keys.get(CHAIN_META_KEY).ok_or_else(|| {
                journal(format!(
                    "segment ob_{seg_index:06}.seg missing '{CHAIN_META_KEY}' chain header"
                ))
            })?;
            if meta_ver.kind != DeltaKind::Put {
                return Err(journal(format!(
                    "segment ob_{seg_index:06}.seg '{CHAIN_META_KEY}' was superseded"
                )));
            }
            let meta = ObligationChainMeta::decode(&meta_ver.payload)?;
            if meta.segment_index != expected_index {
                return Err(journal(format!(
                    "segment ob_{seg_index:06}.seg meta segment_index {} != {expected_index}",
                    meta.segment_index
                )));
            }
            match &base_cell_id {
                None => base_cell_id = Some(meta.base_cell_id.clone()),
                Some(prev_base) if prev_base != &meta.base_cell_id => {
                    return Err(journal(format!(
                        "segment ob_{seg_index:06}.seg base_cell_id '{}' != '{prev_base}'",
                        meta.base_cell_id
                    )));
                }
                Some(_) => {}
            }
            let expected_cell = segment_cell_id(&meta.base_cell_id, expected_index);
            if ver.cell_id != expected_cell {
                return Err(journal(format!(
                    "segment ob_{seg_index:06}.seg cell_id '{}' != '{expected_cell}'",
                    ver.cell_id
                )));
            }
            if meta.prev_segment_root != expected_prev_root {
                return Err(journal(format!(
                    "segment ob_{seg_index:06}.seg prev_segment_root mismatch: stored {}, expected {expected_prev_root}",
                    meta.prev_segment_root
                )));
            }
            if meta.start_event_index != expected_event_index {
                return Err(journal(format!(
                    "segment ob_{seg_index:06}.seg start_event_index {} != expected {expected_event_index}",
                    meta.start_event_index
                )));
            }
            let expected_carried: Vec<String> = registry.open_state_ids();
            if meta.carried_open_ids != expected_carried {
                return Err(journal(format!(
                    "segment ob_{seg_index:06}.seg carried open obligations {:?} != replayed {expected_carried:?}",
                    meta.carried_open_ids
                )));
            }

            let mut seg_events = 0u64;
            for (key, version) in &snapshot.live_keys {
                if key == CHAIN_META_KEY {
                    continue;
                }
                let expected_key = event_key(expected_event_index as usize);
                if *key != expected_key {
                    return Err(journal(format!(
                        "segment ob_{seg_index:06}.seg unexpected key '{key}' where '{expected_key}' belongs"
                    )));
                }
                if version.kind != DeltaKind::Put {
                    return Err(journal(format!(
                        "segment ob_{seg_index:06}.seg event '{key}' was superseded"
                    )));
                }
                let ev = decode_rotating_event(&version.payload)
                    .map_err(|e| journal(format!("ob_{seg_index:06}.seg {key}: {e}")))?;
                apply_event(&mut registry, &ev)
                    .map_err(|e| journal(format!("ob_{seg_index:06}.seg replay refused: {e}")))?;
                expected_event_index = expected_event_index
                    .checked_add(1)
                    .ok_or_else(|| journal("obligation event index overflow".to_string()))?;
                seg_events += 1;
            }

            let replayed_open: BTreeSet<String> = registry
                .open_state_ids()
                .iter()
                .map(|id| obligation_key(id))
                .collect();
            if replayed_open != snapshot.open_obligations {
                return Err(journal(format!(
                    "segment ob_{seg_index:06}.seg ledger open obligations {:?} != journal {replayed_open:?}",
                    snapshot.open_obligations
                )));
            }

            let chain_root =
                segment_chain_root(expected_index, ver.head_hash, ver.mmr_root, ver.file_sha256);
            expected_prev_root = chain_root;
            verified_segments.push(VerifiedObligationSegment {
                segment_index: expected_index,
                path: seg_path.clone(),
                sealed,
                record_count: ver.record_count,
                event_count: seg_events,
                head_hash: ver.head_hash,
                mmr_root: ver.mmr_root,
                file_sha256: ver.file_sha256,
                chain_root,
            });
        }

        let base = base_cell_id.unwrap_or_default();
        let total_events = registry.journal().len() as u64;
        let head_digest = compute_store_head_digest(&base, &verified_segments, total_events);
        Ok(RotatingObligationInspection {
            dir: dir.to_path_buf(),
            base_cell_id: base,
            segments: verified_segments,
            registry,
            head_digest,
        })
    }

    /// Reopen an existing rotating obligation store at `dir`, verifying every segment and chain
    /// link before acquiring the exclusive write lock on the active segment.
    pub fn open(dir: &Path, max_segment_bytes: u64) -> Result<Self, ObligationError> {
        if max_segment_bytes < MIN_OBLIGATION_SEGMENT_BYTES {
            return Err(ObligationError::Journal {
                detail: format!(
                    "max_segment_bytes {max_segment_bytes} below minimum {MIN_OBLIGATION_SEGMENT_BYTES}"
                ),
            });
        }
        let inspection = Self::inspect_dir(dir)?;
        let Some(last) = inspection.segments.last().cloned() else {
            return Err(ObligationError::Journal {
                detail: format!("no obligation segments found in '{}'", dir.display()),
            });
        };
        if last.sealed {
            // Crash occurred right after sealing segment k and before opening k+1: open k+1 cleanly.
            let next_index =
                last.segment_index
                    .checked_add(1)
                    .ok_or_else(|| ObligationError::Journal {
                        detail: "obligation segment index overflowed u32".to_string(),
                    })?;
            let next_path = dir.join(segment_filename(next_index));
            let mut writer = SemanticSegmentWriter::create(
                &next_path,
                segment_cell_id(&inspection.base_cell_id, next_index),
            )
            .map_err(ObligationError::Store)?;
            let carried: Vec<String> = inspection.registry.open_state_ids();
            let meta = ObligationChainMeta {
                base_cell_id: inspection.base_cell_id.clone(),
                segment_index: next_index,
                prev_segment_root: last.chain_root,
                start_event_index: inspection.registry.journal().len() as u64,
                carried_open_ids: carried,
            };
            append_chain_header_batch(&mut writer, &meta)?;
            Ok(Self {
                dir: dir.to_path_buf(),
                base_cell_id: inspection.base_cell_id,
                max_segment_bytes,
                current_index: next_index,
                current_path: next_path,
                current_segment_events: 0,
                writer: Some(writer),
                sealed_segments: inspection.segments,
                registry: inspection.registry,
            })
        } else {
            let writer =
                SemanticSegmentWriter::open_append(&last.path).map_err(ObligationError::Store)?;
            let sealed_segments = inspection.segments[..inspection.segments.len() - 1].to_vec();
            Ok(Self {
                dir: dir.to_path_buf(),
                base_cell_id: inspection.base_cell_id,
                max_segment_bytes,
                current_index: last.segment_index,
                current_path: last.path,
                current_segment_events: last.event_count,
                writer: Some(writer),
                sealed_segments,
                registry: inspection.registry,
            })
        }
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    #[must_use]
    pub fn base_cell_id(&self) -> &str {
        &self.base_cell_id
    }

    #[must_use]
    pub const fn registry(&self) -> &ObligationRegistry {
        &self.registry
    }

    #[must_use]
    pub const fn segment_count(&self) -> u32 {
        self.current_index
    }

    /// Recomputes the exact verified chain head digest across all sealed + active segments
    /// without acquiring a second conflicting `flock` against the live exclusive writer handle.
    pub fn head_digest(&self) -> Result<Digest32, ObligationError> {
        let writer = self
            .writer
            .as_ref()
            .ok_or_else(|| ObligationError::Journal {
                detail: "obligation store writer is closed after a previous failure".to_string(),
            })?;
        let mut all = self.sealed_segments.clone();
        let cell_id = writer.cell_id();
        let ledger = writer.ledger();
        let head_hash = ledger.head_hash(cell_id).map_err(ObligationError::Store)?;
        let mmr_root = ledger.mmr_root(cell_id).map_err(ObligationError::Store)?;
        let record_count = ledger
            .committed_count(cell_id)
            .map_err(ObligationError::Store)?;
        let raw_bytes = fs::read(&self.current_path).map_err(|e| ObligationError::Journal {
            detail: format!(
                "failed to read active obligation segment '{}': {e}",
                self.current_path.display()
            ),
        })?;
        let file_sha256 = sha256(&raw_bytes);
        let chain_root = segment_chain_root(self.current_index, head_hash, mmr_root, file_sha256);
        all.push(VerifiedObligationSegment {
            segment_index: self.current_index,
            path: self.current_path.clone(),
            sealed: false,
            record_count,
            event_count: self.current_segment_events,
            head_hash,
            mmr_root,
            file_sha256,
            chain_root,
        });
        Ok(compute_store_head_digest(
            &self.base_cell_id,
            &all,
            self.registry.journal().len() as u64,
        ))
    }

    pub fn check_region_close(&self, region: RegionKind) -> Result<(), ObligationError> {
        self.registry.check_region_close(region)
    }

    pub fn open_obligation(
        &mut self,
        obligation_id: impl Into<String>,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<(), ObligationError> {
        let obligation_id = obligation_id.into();
        self.maybe_rotate()?;
        self.registry
            .open(obligation_id.clone(), kind, owner_region, at_ns)?;
        self.persist_last(DeltaKind::ReserveObligation, &obligation_id)
    }

    pub fn resolve(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        note: impl Into<String>,
    ) -> Result<(), ObligationError> {
        self.finish_obligation(ObligationJournalEvent::Resolved {
            obligation_id: obligation_id.to_owned(),
            at_ns,
            note: note.into(),
        })
    }

    pub fn abort(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: impl Into<String>,
    ) -> Result<(), ObligationError> {
        self.finish_obligation(ObligationJournalEvent::Aborted {
            obligation_id: obligation_id.to_owned(),
            at_ns,
            reason: reason.into(),
        })
    }

    // OBCH has already released the physical reservation for an uncertain outcome. Record
    // reconciliation once, preserving the exact prior uncertainty if persistence fails.
    fn finish_obligation(&mut self, event: ObligationJournalEvent) -> Result<(), ObligationError> {
        let next = self.registry.prepare_event(&event)?;
        let release = self
            .registry
            .get(event.obligation_id())
            .is_some_and(|rec| rec.state == ObligationState::Open);
        self.maybe_rotate()?;
        self.append_event(
            self.registry.journal.len(),
            &event,
            release.then_some(DeltaKind::ResolveObligation),
        )?;
        self.registry.commit_event(next, event);
        self.current_segment_events += 1;
        Ok(())
    }

    pub fn mark_indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: impl Into<String>,
    ) -> Result<(), ObligationError> {
        self.maybe_rotate()?;
        self.registry
            .mark_indeterminate(obligation_id, at_ns, reason)?;
        self.persist_last(DeltaKind::ResolveObligation, obligation_id)
    }

    fn maybe_rotate(&mut self) -> Result<(), ObligationError> {
        if self.current_segment_events == 0 {
            return Ok(());
        }
        let len = fs::metadata(&self.current_path)
            .map_err(|e| ObligationError::Journal {
                detail: format!(
                    "failed to stat obligation segment '{}': {e}",
                    self.current_path.display()
                ),
            })?
            .len();
        if len < self.max_segment_bytes {
            return Ok(());
        }
        self.rotate_now()
    }

    /// Seal the active segment and chain a fresh `ob_{N+1:06}.seg` carrying forward all open
    /// obligations and binding `prev_segment_root`. If sealing or successor creation fails, the
    /// active writer handle stays closed (`None`) so no further writes can occur until reopened.
    pub fn rotate_now(&mut self) -> Result<(), ObligationError> {
        let next_index =
            self.current_index
                .checked_add(1)
                .ok_or_else(|| ObligationError::Journal {
                    detail: "obligation segment index overflowed u32".to_string(),
                })?;
        let writer = self.writer.take().ok_or_else(|| ObligationError::Journal {
            detail: "obligation store writer is closed after a previous rotation or I/O failure"
                .to_string(),
        })?;
        let prev_index = self.current_index;
        let prev_path = self.current_path.clone();
        let prev_events = self.current_segment_events;

        let _footer = writer.seal().map_err(ObligationError::Store)?;
        let ver = verify_segment(&prev_path).map_err(|e| ObligationError::Journal {
            detail: format!(
                "sealed segment ob_{prev_index:06}.seg failed post-seal verification: {e}"
            ),
        })?;
        if ver.status != "sealed" || ver.torn_bytes > 0 {
            return Err(ObligationError::Journal {
                detail: format!(
                    "sealed segment ob_{prev_index:06}.seg unexpected status '{}'",
                    ver.status
                ),
            });
        }
        let prev_chain_root =
            segment_chain_root(prev_index, ver.head_hash, ver.mmr_root, ver.file_sha256);

        let next_path = self.dir.join(segment_filename(next_index));
        let mut next_writer = SemanticSegmentWriter::create(
            &next_path,
            segment_cell_id(&self.base_cell_id, next_index),
        )
        .map_err(ObligationError::Store)?;
        let carried: Vec<String> = self.registry.open_state_ids();
        let meta = ObligationChainMeta {
            base_cell_id: self.base_cell_id.clone(),
            segment_index: next_index,
            prev_segment_root: prev_chain_root,
            start_event_index: self.registry.journal().len() as u64,
            carried_open_ids: carried,
        };
        append_chain_header_batch(&mut next_writer, &meta)?;

        self.sealed_segments.push(VerifiedObligationSegment {
            segment_index: prev_index,
            path: prev_path,
            sealed: true,
            record_count: ver.record_count,
            event_count: prev_events,
            head_hash: ver.head_hash,
            mmr_root: ver.mmr_root,
            file_sha256: ver.file_sha256,
            chain_root: prev_chain_root,
        });
        self.current_index = next_index;
        self.current_path = next_path;
        self.current_segment_events = 0;
        self.writer = Some(next_writer);
        Ok(())
    }

    fn persist_last(
        &mut self,
        kind: DeltaKind,
        obligation_id: &str,
    ) -> Result<(), ObligationError> {
        let Some((event, prior)) = self.registry.journal.split_last() else {
            return Err(ObligationError::Journal {
                detail: "no transition to persist".into(),
            });
        };
        debug_assert_eq!(event.obligation_id(), obligation_id);
        let appended = self.append_event(prior.len(), &event.clone(), Some(kind));
        if appended.is_err() {
            self.registry.undo_last();
        } else {
            self.current_segment_events += 1;
        }
        appended
    }

    fn append_event(
        &mut self,
        index: usize,
        event: &ObligationJournalEvent,
        kind: Option<DeltaKind>,
    ) -> Result<(), ObligationError> {
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| ObligationError::Journal {
                detail: "obligation store writer is closed after a previous failure".to_string(),
            })?;
        let cell_id = writer.cell_id().to_string();
        let state = writer.ledger();
        let seq = state
            .committed_count(&cell_id)
            .map_err(ObligationError::Store)?;
        let prev_hash = state.head_hash(&cell_id).map_err(ObligationError::Store)?;
        let mut deltas = vec![DeltaOp::new(
            event_key(index),
            DeltaKind::Put,
            encode_event(event)?,
        )];
        if let Some(kind) = kind {
            deltas.push(DeltaOp::new(
                obligation_key(event.obligation_id()),
                kind,
                Vec::new(),
            ));
        }
        deltas.sort();
        let batch = DeltaBatch {
            format_version: FMT_LEDGER_V2,
            cell_id: cell_id.clone(),
            epoch: JOURNAL_EPOCH,
            seq,
            prev_hash,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id,
                ledger_epoch: JOURNAL_EPOCH,
                commit_sequence: seq,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: prev_hash,
            },
            deltas,
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        writer
            .append(&batch)
            .map(|_| ())
            .map_err(ObligationError::Store)
    }
}

impl ObligationSink for RotatingObligationStore {
    fn sink_open(
        &mut self,
        obligation_id: &str,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<(), ObligationError> {
        self.open_obligation(obligation_id, kind, owner_region, at_ns)
    }

    fn sink_resolve(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        note: &str,
    ) -> Result<(), ObligationError> {
        self.resolve(obligation_id, at_ns, note)
    }

    fn sink_abort(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError> {
        self.abort(obligation_id, at_ns, reason)
    }

    fn sink_indeterminate(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ObligationError> {
        self.mark_indeterminate(obligation_id, at_ns, reason)
    }
}

// FACT. b0794eb9 wrote tag 4 in OBEV/1 in the rotating WAL. Accept that one legacy
// layout here only. New writes and the separate segmented journal use canonical OBEV/2.
fn decode_rotating_event(bytes: &[u8]) -> Result<ObligationJournalEvent, String> {
    decode_event(bytes).or_else(|original| {
        let mut frame = Decoder::open_frame(bytes, *b"OBEV", 1, 1).map_err(|e| e.to_string())?;
        if frame.get_u8().map_err(|e| e.to_string())? != 4 {
            return Err(original);
        }
        let obligation_id = frame.get_str(bytes.len()).map_err(|e| e.to_string())?;
        let at_ns = frame.get_i64().map_err(|e| e.to_string())?;
        let reason = frame.get_str(bytes.len()).map_err(|e| e.to_string())?;
        frame.finish().map_err(|e| e.to_string())?;
        Ok(ObligationJournalEvent::Indeterminate {
            obligation_id: obligation_id.to_owned(),
            at_ns,
            reason: reason.to_owned(),
        })
    })
}

fn apply_event(
    reg: &mut ObligationRegistry,
    ev: &ObligationJournalEvent,
) -> Result<(), ObligationError> {
    match ev {
        ObligationJournalEvent::Opened {
            obligation_id,
            kind,
            owner_region,
            at_ns,
        } => reg.open(obligation_id.clone(), *kind, *owner_region, *at_ns),
        ObligationJournalEvent::Resolved {
            obligation_id,
            at_ns,
            note,
        } => reg.resolve(obligation_id, *at_ns, note.clone()),
        ObligationJournalEvent::Aborted {
            obligation_id,
            at_ns,
            reason,
        } => reg.abort(obligation_id, *at_ns, reason.clone()),
        ObligationJournalEvent::Indeterminate {
            obligation_id,
            at_ns,
            reason,
        } => reg.mark_indeterminate(obligation_id, *at_ns, reason.clone()),
    }
}

fn append_chain_header_batch(
    writer: &mut SemanticSegmentWriter,
    meta: &ObligationChainMeta,
) -> Result<(), ObligationError> {
    let cell_id = writer.cell_id().to_string();
    let state = writer.ledger();
    let seq = state
        .committed_count(&cell_id)
        .map_err(ObligationError::Store)?;
    let prev_hash = state.head_hash(&cell_id).map_err(ObligationError::Store)?;
    let mut deltas = Vec::with_capacity(1 + meta.carried_open_ids.len());
    deltas.push(DeltaOp::new(CHAIN_META_KEY, DeltaKind::Put, meta.encode()?));
    for open_id in &meta.carried_open_ids {
        deltas.push(DeltaOp::new(
            obligation_key(open_id),
            DeltaKind::ReserveObligation,
            Vec::new(),
        ));
    }
    deltas.sort();
    let batch = DeltaBatch {
        format_version: FMT_LEDGER_V2,
        cell_id: cell_id.clone(),
        epoch: JOURNAL_EPOCH,
        seq,
        prev_hash,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id,
            ledger_epoch: JOURNAL_EPOCH,
            commit_sequence: seq,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: prev_hash,
        },
        deltas,
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    };
    writer
        .append(&batch)
        .map(|_| ())
        .map_err(ObligationError::Store)
}

fn discover_segment_files(dir: &Path) -> Result<Vec<(u32, PathBuf)>, ObligationError> {
    let entries = fs::read_dir(dir).map_err(|e| ObligationError::Journal {
        detail: format!("cannot read obligations dir '{}': {e}", dir.display()),
    })?;
    let mut found = Vec::new();
    for entry_res in entries {
        let entry = entry_res.map_err(|e| ObligationError::Journal {
            detail: format!("failed to read obligations dir entry: {e}"),
        })?;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(".seg") {
            continue;
        }
        let Some(idx) = parse_segment_filename(name) else {
            return Err(ObligationError::Journal {
                detail: format!("unexpected obligation segment filename '{name}'"),
            });
        };
        found.push((idx, path));
    }
    found.sort_by_key(|(idx, _)| *idx);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: &str = "CELL-OB(node-1)";

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "fmine-runtime-obligations-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("obligations.fmseg")
    }

    #[test]
    fn test_po_bed_5_durable_journal_replays_after_a_crash() {
        let path = scratch("replay");
        let mut reg = DurableObligationRegistry::create(&path, CELL).unwrap();
        // One obligation of every family, each owned by a different region.
        for (i, kind) in ObligationKind::ALL.into_iter().enumerate() {
            let at = 1_000 + i64::try_from(i).unwrap();
            reg.open_obligation(format!("{}-{i}", kind.code()), kind, REGIONS[i].kind, at)
                .unwrap();
        }
        reg.resolve("OB-SEAL-1", 2_000, "manifest published")
            .unwrap();
        reg.abort("OB-POST-2", 2_100, "reconciled as already_recorded")
            .unwrap();
        let before = reg.registry().clone();
        drop(reg); // The process stops here without closing anything.

        let mut reopened = DurableObligationRegistry::open(&path).unwrap();
        assert_eq!(reopened.registry(), &before);
        assert_eq!(reopened.registry().open_obligations().len(), 6);
        // The region that owns the open OB-SYNC-ACK still refuses to close after the crash.
        assert_eq!(
            reopened.check_region_close(REGIONS[0].kind),
            Err(ObligationError::RegionLeak {
                region: REGIONS[0].kind,
                open_obligation_ids: vec!["OB-SYNC-ACK-0".to_string()],
            })
        );
        reopened.check_region_close(REGIONS[1].kind).unwrap();
        reopened
            .resolve("OB-SYNC-ACK-0", 3_000, "enterprise ack (cell, 7, mmr_root)")
            .unwrap();
        reopened.check_region_close(REGIONS[0].kind).unwrap();
        let after = reopened.registry().clone();
        drop(reopened);

        let again = DurableObligationRegistry::open(&path).unwrap();
        assert_eq!(again.registry(), &after);
        assert_eq!(again.registry().journal().len(), 11);
        assert_eq!(
            again.registry().get("OB-SYNC-ACK-0").unwrap().state,
            ObligationState::Resolved
        );
    }

    #[test]
    fn rotating_journal_replays_every_family_and_resolves_across_segments() {
        let directory = scratch("rotating-replay").with_extension("chain");
        let limit = 2_048;
        let mut registry =
            DurableObligationRegistry::create_segmented(&directory, CELL, limit).unwrap();
        for (index, kind) in ObligationKind::ALL.into_iter().enumerate() {
            registry
                .open_obligation(format!("ob-{index}"), kind, REGIONS[index].kind, 10)
                .unwrap();
        }
        registry.resolve("ob-1", 20, "manifest published").unwrap();
        registry.abort("ob-2", 20, "confirmed refusal").unwrap();
        assert!(registry.segment_count() >= 3);
        let expected = registry.registry().clone();
        drop(registry);

        let inspected = DurableObligationRegistry::inspect_segmented(&directory).unwrap();
        assert_eq!(inspected.registry, expected);
        assert_eq!(inspected.registry.open_obligations().len(), 6);
        for segment in &inspected.segments {
            let bytes = std::fs::read(directory.join(&segment.file_name)).unwrap();
            assert!(bytes.len() as u64 <= limit);
            assert_eq!(segment.blake3_root, fmine_core::blake3_hash(&bytes));
        }
        let inventory: Vec<_> = inspected
            .segments
            .iter()
            .map(|segment| fmine_core::RecoverySegmentHead {
                segment_id: format!("obligations/{}", segment.file_name),
                blake3_root: segment.blake3_root,
            })
            .collect();
        let clearance =
            fmine_core::clearance::RecoveryClearance::new(inventory.clone(), inspected.head_hash)
                .unwrap();
        clearance
            .verify_against_heads(&inventory, inspected.head_hash)
            .unwrap();

        let mut reopened = DurableObligationRegistry::open_segmented(&directory, limit).unwrap();
        assert_eq!(reopened.registry(), &expected);
        assert!(reopened.check_region_close(REGIONS[0].kind).is_err());
        reopened
            .resolve("ob-0", 30, "enterprise ack received")
            .unwrap();
        reopened.check_region_close(REGIONS[0].kind).unwrap();
        let resolved = reopened.registry().clone();
        drop(reopened);
        let after = DurableObligationRegistry::inspect_segmented(&directory).unwrap();
        assert_eq!(after.registry, resolved);
        assert_ne!(after.head_hash, inspected.head_hash);
        assert!(
            clearance
                .verify_against_heads(&inventory, after.head_hash)
                .is_err()
        );
        assert_eq!(
            DurableObligationRegistry::open_segmented(&directory, limit)
                .unwrap()
                .registry(),
            &resolved
        );
    }

    #[test]
    fn rotating_journal_refusals_do_not_change_files_or_registry() {
        let directory = scratch("rotating-refusal").with_extension("chain");
        let mut registry =
            DurableObligationRegistry::create_segmented(&directory, CELL, 2_048).unwrap();
        registry
            .open_obligation(
                "ob-seal",
                ObligationKind::ObSeal,
                RegionKind::ObjectStore,
                10,
            )
            .unwrap();
        let before = registry.registry().clone();
        let count = registry.segment_count();
        assert!(registry.resolve("ob-seal", 9, "premature").is_err());
        assert!(
            registry
                .open_obligation(
                    "x".repeat(fmine_ledger::batch::MAX_KEY_BYTES),
                    ObligationKind::ObLab,
                    RegionKind::ObjectStore,
                    11,
                )
                .is_err()
        );
        assert!(registry.resolve("ob-seal", 12, "x".repeat(4_096)).is_err());
        assert_eq!(registry.segment_count(), count);
        assert_eq!(registry.registry(), &before);
        drop(registry);
        assert_eq!(
            DurableObligationRegistry::inspect_segmented(&directory)
                .unwrap()
                .registry,
            before
        );
    }

    #[test]
    fn rotating_journal_inspection_and_open_refuse_torn_tail_without_repair() {
        let directory = scratch("rotating-torn").with_extension("chain");
        let mut registry =
            DurableObligationRegistry::create_segmented(&directory, CELL, 2_048).unwrap();
        for index in 0..16 {
            registry
                .open_obligation(
                    format!("ob-{index}"),
                    ObligationKind::ObLab,
                    RegionKind::ObjectStore,
                    10,
                )
                .unwrap();
        }
        assert!(registry.segment_count() >= 3);
        drop(registry);
        let inspection = DurableObligationRegistry::inspect_segmented(&directory).unwrap();
        let tail = directory.join(&inspection.segments.last().unwrap().file_name);
        let bytes = std::fs::read(&tail).unwrap();
        let torn = &bytes[..bytes.len() - 5];
        std::fs::write(&tail, torn).unwrap();
        assert!(DurableObligationRegistry::inspect_segmented(&directory).is_err());
        assert!(DurableObligationRegistry::open_segmented(&directory, 2_048).is_err());
        assert_eq!(std::fs::read(&tail).unwrap(), torn);
        assert_eq!(
            std::fs::read_dir(&directory).unwrap().count(),
            inspection.segments.len() + 1
        );
    }

    #[test]
    fn a_refused_transition_is_neither_written_nor_held() {
        let path = scratch("refuse");
        let mut reg = DurableObligationRegistry::create(&path, CELL).unwrap();
        reg.open_obligation(
            "ob-lab-1",
            ObligationKind::ObLab,
            RegionKind::ObjectStore,
            10,
        )
        .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let held = reg.registry().clone();

        assert!(matches!(
            reg.open_obligation(
                "ob-lab-1",
                ObligationKind::ObLab,
                RegionKind::ObjectStore,
                11
            ),
            Err(ObligationError::DuplicateId { .. })
        ));
        assert!(matches!(
            reg.resolve("ob-lab-2", 20, "received"),
            Err(ObligationError::UnknownId { .. })
        ));
        assert!(matches!(
            reg.resolve("ob-lab-1", 5, "received"),
            Err(ObligationError::TimeWentBack { .. })
        ));
        // The ledger refuses an id too long for its key; the registry takes the transition back.
        let long = "x".repeat(fmine_ledger::batch::MAX_KEY_BYTES);
        assert!(matches!(
            reg.open_obligation(
                long.clone(),
                ObligationKind::ObLab,
                RegionKind::ObjectStore,
                30
            ),
            Err(ObligationError::Store(_))
        ));
        assert!(reg.registry().get(&long).is_none());
        assert_eq!(reg.registry(), &held);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        // The handle still writes after a refusal, and the file replays to what it holds.
        reg.resolve("ob-lab-1", 40, "assay received").unwrap();
        let resolved = reg.registry().clone();
        drop(reg);
        assert_eq!(
            DurableObligationRegistry::open(&path).unwrap().registry(),
            &resolved
        );
    }

    #[test]
    fn a_torn_journal_does_not_open() {
        let path = scratch("torn");
        let mut reg = DurableObligationRegistry::create(&path, CELL).unwrap();
        reg.open_obligation(
            "ob-tarp-1",
            ObligationKind::ObTarp,
            RegionKind::ObjectStore,
            10,
        )
        .unwrap();
        reg.resolve("ob-tarp-1", 20, "acknowledged and escalated")
            .unwrap();
        drop(reg);
        // The last record cut short, as a crash during its append leaves it.
        let bytes = std::fs::read(&path).unwrap();
        let torn = &bytes[..bytes.len() - 5];
        std::fs::write(&path, torn).unwrap();
        let err = DurableObligationRegistry::open(&path).unwrap_err();
        assert!(matches!(err, ObligationError::Store(_)), "{err}");
        assert!(err.to_string().contains("torn tail"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), torn);
    }

    #[test]
    fn every_family_region_and_event_round_trips() {
        for kind in ObligationKind::ALL {
            assert_eq!(ObligationKind::from_code(kind.code()), Some(kind));
        }
        assert_eq!(ObligationKind::from_code("OB-SYNC"), None);
        for spec in REGIONS {
            assert_eq!(region_from_name(&region_name(spec.kind)), Some(spec.kind));
        }
        let events = [
            ObligationJournalEvent::Opened {
                obligation_id: "ob-commit-1".to_string(),
                kind: ObligationKind::ObCommit,
                owner_region: RegionKind::FinanceBridge,
                at_ns: -5,
            },
            ObligationJournalEvent::Resolved {
                obligation_id: "ob-commit-1".to_string(),
                at_ns: i64::MAX,
                note: "attested: 12 \u{b5}g/m\u{b3}".to_string(),
            },
            ObligationJournalEvent::Aborted {
                obligation_id: "ob-commit-2".to_string(),
                at_ns: 0,
                reason: String::new(),
            },
            ObligationJournalEvent::Indeterminate {
                obligation_id: "ob-commit-3".to_string(),
                at_ns: 7,
                reason: "confirmation unavailable".to_string(),
            },
        ];
        for event in &events {
            assert_eq!(decode_event(&encode_event(event).unwrap()).unwrap(), *event);
        }
        let mut flipped = encode_event(&events[0]).unwrap();
        flipped[16] ^= 1;
        assert!(decode_event(&flipped).is_err());
    }

    #[test]
    fn only_rotating_wal_reads_legacy_v1_uncertainty() {
        let mut legacy = Encoder::new_frame(*b"OBEV", 1);
        legacy.put_u8(4);
        legacy.put_str("ob-post");
        legacy.put_i64(102);
        legacy.put_str("lost response");
        let mut bytes = legacy.finish();
        assert!(decode_event(&bytes).is_err());
        assert_eq!(
            decode_rotating_event(&bytes).unwrap(),
            ObligationJournalEvent::Indeterminate {
                obligation_id: "ob-post".into(),
                at_ns: 102,
                reason: "lost response".into(),
            }
        );
        bytes[16] ^= 1;
        assert!(decode_rotating_event(&bytes).is_err());
    }

    #[test]
    fn dropped_leases_keep_all_families_reserved_and_reconcile_after_reopen() {
        let directory = scratch("lease-drop").with_extension("chain");
        let mut registry =
            DurableObligationRegistry::create_segmented(&directory, CELL, 2_048).unwrap();
        for (index, kind) in ObligationKind::ALL.into_iter().enumerate() {
            let id = format!("lease-{index}");
            let lease = registry.lease(&id, kind, REGIONS[index].kind, 10).unwrap();
            assert_eq!(lease.obligation_id(), id);
            assert_eq!(lease.kind(), kind);
            // The operation receives its lease only after the reservation has committed to L0/L1.
            assert!(
                lease
                    .registry
                    .writer
                    .snapshot()
                    .unwrap()
                    .open_obligations
                    .contains(&obligation_key(&id))
            );
            drop(lease);
            let record = registry.registry().get(&id).unwrap();
            assert_eq!(record.state, ObligationState::Indeterminate);
            assert_eq!(record.last_transition_at_ns, 10);
            assert_eq!(record.closed_at_ns, None);
            assert!(record.state.is_unresolved());
            assert!(registry.check_region_close(REGIONS[index].kind).is_err());
            registry.check_persistence().unwrap();
        }
        assert!(registry.segment_count() >= 3);
        let expected = registry.registry().clone();
        let reservations = registry.writer.snapshot().unwrap().open_obligations;
        assert_eq!(reservations.len(), ObligationKind::ALL.len());
        drop(registry);
        let inspected = DurableObligationRegistry::inspect_segmented(&directory).unwrap();
        assert_eq!(inspected.registry, expected);
        let mut reopened = DurableObligationRegistry::open_segmented(&directory, 2_048).unwrap();
        assert_eq!(reopened.registry(), &expected);
        assert_eq!(
            reopened.writer.snapshot().unwrap().open_obligations,
            reservations
        );
        for (index, _) in ObligationKind::ALL.into_iter().enumerate() {
            let id = format!("lease-{index}");
            if index % 2 == 0 {
                reopened
                    .resolve(&id, 20, "confirmed by original effect key")
                    .unwrap();
            } else {
                reopened
                    .abort(&id, 20, "confirmed absent by original effect key")
                    .unwrap();
            }
            reopened.check_region_close(REGIONS[index].kind).unwrap();
        }
        assert!(
            reopened
                .writer
                .snapshot()
                .unwrap()
                .open_obligations
                .is_empty()
        );
        let reconciled = reopened.registry().clone();
        drop(reopened);
        assert_eq!(
            DurableObligationRegistry::inspect_segmented(&directory)
                .unwrap()
                .registry,
            reconciled
        );
    }

    #[test]
    fn explicit_lease_outcomes_are_consumed_and_indeterminate_time_is_monotone() {
        let path = scratch("lease-outcomes");
        let mut registry = DurableObligationRegistry::create(&path, CELL).unwrap();
        registry
            .lease(
                "committed",
                ObligationKind::ObSeal,
                RegionKind::ObjectStore,
                10,
            )
            .unwrap()
            .committed(20, "root published")
            .unwrap();
        registry
            .lease(
                "aborted",
                ObligationKind::ObPost,
                RegionKind::FinanceBridge,
                10,
            )
            .unwrap()
            .aborted(20, "confirmed refusal")
            .unwrap();
        registry
            .lease(
                "uncertain",
                ObligationKind::ObSyncAck,
                RegionKind::ObjectStore,
                10,
            )
            .unwrap()
            .indeterminate(20, "ack may have arrived")
            .unwrap();
        assert_eq!(registry.registry().journal().len(), 6);
        assert_eq!(
            registry.registry().get("committed").unwrap().state,
            ObligationState::Resolved
        );
        assert_eq!(
            registry.registry().get("aborted").unwrap().state,
            ObligationState::Aborted
        );
        assert_eq!(
            registry.registry().get("uncertain").unwrap().state,
            ObligationState::Indeterminate
        );
        assert_eq!(registry.registry().open_obligations().len(), 1);
        let before = registry.registry().clone();
        for result in [
            registry.resolve("uncertain", 19, "too early"),
            registry.abort("uncertain", 19, "too early"),
            registry.indeterminate("uncertain", 19, "too early"),
        ] {
            assert!(matches!(
                result,
                Err(ObligationError::TransitionTimeWentBack { .. })
            ));
        }
        assert_eq!(registry.registry(), &before);
        drop(registry);
        let mut reopened = DurableObligationRegistry::open(&path).unwrap();
        assert_eq!(reopened.registry(), &before);
        reopened
            .indeterminate("uncertain", 30, "reconciliation still unavailable")
            .unwrap();
        reopened
            .resolve("uncertain", 40, "enterprise ack confirmed")
            .unwrap();
        assert_eq!(reopened.registry().journal().len(), 8);
        reopened
            .check_region_close(RegionKind::ObjectStore)
            .unwrap();
    }

    #[test]
    fn panic_unwinding_records_uncertainty_before_registry_reopen() {
        let path = scratch("lease-panic");
        let mut registry = DurableObligationRegistry::create(&path, CELL).unwrap();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _lease = registry
                .lease(
                    "in-flight",
                    ObligationKind::ObPost,
                    RegionKind::FinanceBridge,
                    50,
                )
                .unwrap();
            panic!("injected cancellation after effect dispatch");
        }));
        assert!(panicked.is_err());
        registry.check_persistence().unwrap();
        let expected = registry.registry().clone();
        assert_eq!(
            expected.get("in-flight").unwrap().state,
            ObligationState::Indeterminate
        );
        assert_eq!(expected.journal().len(), 2);
        drop(registry);
        let mut reopened = DurableObligationRegistry::open(&path).unwrap();
        assert_eq!(reopened.registry(), &expected);
        assert!(
            reopened
                .check_region_close(RegionKind::FinanceBridge)
                .is_err()
        );
        reopened
            .resolve("in-flight", 60, "confirmed original idempotency key")
            .unwrap();
        reopened
            .check_region_close(RegionKind::FinanceBridge)
            .unwrap();
    }

    #[test]
    fn refused_reconciliation_preserves_prior_uncertainty_exactly() {
        let directory = scratch("lease-refusal").with_extension("chain");
        let mut registry =
            DurableObligationRegistry::create_segmented(&directory, CELL, 2_048).unwrap();
        registry
            .lease(
                "uncertain",
                ObligationKind::ObLab,
                RegionKind::ObjectStore,
                10,
            )
            .unwrap()
            .indeterminate(20, "shipment receipt unknown")
            .unwrap();
        let before = registry.registry().clone();
        let snapshot = registry.writer.snapshot().unwrap();
        let files: BTreeMap<_, _> = std::fs::read_dir(&directory)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let bytes = std::fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect();
        assert!(
            registry
                .resolve("uncertain", 30, "x".repeat(4_096))
                .is_err()
        );
        assert!(registry.abort("uncertain", 30, "x".repeat(4_096)).is_err());
        assert_eq!(registry.registry(), &before);
        assert_eq!(registry.writer.snapshot().unwrap(), snapshot);
        registry.check_persistence().unwrap();
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), files.len());
        for (path, expected) in files {
            assert_eq!(std::fs::read(path).unwrap(), expected);
        }
        drop(registry);
        let mut reopened = DurableObligationRegistry::open_segmented(&directory, 2_048).unwrap();
        assert_eq!(reopened.registry(), &before);
        reopened
            .resolve("uncertain", 30, "assay receipt reconciled")
            .unwrap();
        reopened
            .check_region_close(RegionKind::ObjectStore)
            .unwrap();
    }

    #[test]
    fn refused_lease_completion_still_records_an_indeterminate_outcome() {
        let directory = scratch("lease-failed-complete").with_extension("chain");
        let mut registry =
            DurableObligationRegistry::create_segmented(&directory, CELL, 2_048).unwrap();
        let lease = registry
            .lease(
                "uncertain",
                ObligationKind::ObSeal,
                RegionKind::ObjectStore,
                10,
            )
            .unwrap();
        assert!(lease.committed(25, "x".repeat(4_096)).is_err());
        registry.check_persistence().unwrap();
        let record = registry.registry().get("uncertain").unwrap();
        assert_eq!(record.state, ObligationState::Indeterminate);
        assert_eq!(record.last_transition_at_ns, 25);
        assert_eq!(record.closed_at_ns, None);
        assert_eq!(registry.registry().journal().len(), 2);
        drop(registry);
        let mut reopened = DurableObligationRegistry::open_segmented(&directory, 2_048).unwrap();
        assert_eq!(
            reopened.registry().get("uncertain").unwrap().state,
            ObligationState::Indeterminate
        );
        reopened
            .abort("uncertain", 30, "staged set confirmed unpublished")
            .unwrap();
        reopened
            .check_region_close(RegionKind::ObjectStore)
            .unwrap();
    }

    #[test]
    fn drop_io_failure_is_observable_and_keeps_acknowledged_reservation() {
        let directory = scratch("lease-drop-io").with_extension("chain");
        let moved_directory = directory.with_extension("moved");
        let obstacle = directory.with_extension("obstacle");
        let mut registry =
            DurableObligationRegistry::create_segmented(&directory, CELL, 1_024).unwrap();
        let id = "x".repeat(64);
        let lease = registry
            .lease(&id, ObligationKind::ObPost, RegionKind::FinanceBridge, 10)
            .unwrap();
        let acknowledged = lease.registry.registry().clone();
        let snapshot = lease.registry.writer.snapshot().unwrap();
        // The next event needs rotation. Replacing the directory with a regular file makes the
        // successor lookup fail with a real I/O error while the acknowledged segment stays intact.
        std::fs::rename(&directory, &moved_directory).unwrap();
        std::fs::write(&directory, b"injected I/O obstacle").unwrap();
        drop(lease);
        let failure = registry
            .persistence_error()
            .cloned()
            .expect("drop failure must remain observable");
        assert!(matches!(
            failure,
            ObligationError::Store(L0Error::Ledger(LedgerError::Io { .. }))
        ));
        assert_eq!(registry.registry(), &acknowledged);
        assert_eq!(registry.writer.snapshot().unwrap(), snapshot);
        assert_eq!(
            registry.resolve(&id, 20, "must reopen first"),
            Err(failure.clone())
        );
        assert_eq!(
            registry.check_region_close(RegionKind::FinanceBridge),
            Err(failure)
        );
        drop(registry);
        // Restore the original directory without modifying or deleting its acknowledged bytes.
        std::fs::rename(&directory, &obstacle).unwrap();
        std::fs::rename(&moved_directory, &directory).unwrap();
        let mut reopened = DurableObligationRegistry::open_segmented(&directory, 1_024).unwrap();
        assert_eq!(reopened.registry(), &acknowledged);
        assert!(reopened.registry().get(&id).unwrap().state.is_unresolved());
        assert_eq!(
            reopened.writer.snapshot().unwrap().open_obligations,
            snapshot.open_obligations
        );
        reopened
            .indeterminate(&id, 20, "recovered failed drop")
            .unwrap();
        reopened.resolve(&id, 30, "confirmed original key").unwrap();
        reopened
            .check_region_close(RegionKind::FinanceBridge)
            .unwrap();
    }

    #[test]
    fn test_po_bed_5_obligation_registry_leak_guard_and_crash_replay() {
        let mut reg = ObligationRegistry::new();
        reg.open(
            "ob-seal-001",
            ObligationKind::ObSeal,
            RegionKind::ObjectStore,
            1_000,
        )
        .unwrap();
        reg.open(
            "ob-post-001",
            ObligationKind::ObPost,
            RegionKind::FinanceBridge,
            1_500,
        )
        .unwrap();

        // Closing ObjectStore while ob-seal-001 is still open refuses with PO-BED-5 RegionLeak!
        let leak = reg.check_region_close(RegionKind::ObjectStore).unwrap_err();
        assert_eq!(
            leak,
            ObligationError::RegionLeak {
                region: RegionKind::ObjectStore,
                open_obligation_ids: vec!["ob-seal-001".to_string()],
            }
        );

        // Resolving ob-seal-001 allows ObjectStore to close cleanly; double-resolve refused.
        reg.resolve("ob-seal-001", 2_000, "manifest published")
            .unwrap();
        reg.check_region_close(RegionKind::ObjectStore).unwrap();
        assert!(matches!(
            reg.resolve("ob-seal-001", 2_500, "dup"),
            Err(ObligationError::AlreadyClosed { .. })
        ));

        // Crash & replay from journal preserves exact open/resolved state (ob-post-001 still pending recovery!).
        let replayed = ObligationRegistry::replay(reg.journal()).unwrap();
        assert_eq!(replayed, reg);
        assert_eq!(replayed.open_obligations().len(), 1);
        assert_eq!(replayed.open_obligations()[0].obligation_id, "ob-post-001");

        // Explicit abort closes ob-post-001 cleanly -> FinanceBridge may now close.
        let mut recovered = replayed;
        recovered
            .abort("ob-post-001", 3_000, "reconciled as already_recorded")
            .unwrap();
        recovered
            .check_region_close(RegionKind::FinanceBridge)
            .unwrap();
        assert!(recovered.open_obligations().is_empty());
    }
    #[test]
    fn test_obligation_lease_drop_records_indeterminate_never_silent() {
        let mut reg = ObligationRegistry::new();
        // Explicit commit -> Resolved.
        {
            let lease = ObligationLease::open(
                &mut reg,
                "ob-seal-ok",
                ObligationKind::ObSeal,
                RegionKind::ObjectStore,
                100,
            )
            .unwrap();
            lease.commit(150, "root published").unwrap();
        }
        assert_eq!(
            reg.get("ob-seal-ok").unwrap().state,
            ObligationState::Resolved
        );

        // Dropped without explicit resolution -> automatically recorded as Indeterminate!
        {
            let _leaked_guard = ObligationLease::open(
                &mut reg,
                "ob-post-dropped",
                ObligationKind::ObPost,
                RegionKind::FinanceBridge,
                200,
            )
            .unwrap();
            // early return / scope drop without calling commit/abort!
        }
        let rec = reg.get("ob-post-dropped").unwrap();
        assert_eq!(rec.state, ObligationState::Indeterminate);
        assert!(
            rec.resolution_note
                .as_deref()
                .unwrap_or_default()
                .contains("dropped without explicit resolution")
        );
        assert_eq!(reg.indeterminate_obligations().len(), 1);
        assert_eq!(reg.counts().open, 0);
        assert!(reg.check_region_close(RegionKind::FinanceBridge).is_err());
        assert_eq!(reg.open_obligations().len(), 1);
        // origin/main counts Indeterminate as unresolved; local expected len 0.
        // Journal round-trips the Indeterminate event faithfully.
        let replayed = ObligationRegistry::replay(reg.journal()).unwrap();
        assert_eq!(replayed, reg);
    }

    #[test]
    fn test_rotating_obligation_store_multi_segment_replay_and_tamper_refusals() {
        let dir =
            std::env::temp_dir().join(format!("fmine-runtime-rotating-ob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        // Use MIN_OBLIGATION_SEGMENT_BYTES (512B) so writes naturally rotate across >= 3 segments.
        let mut store = RotatingObligationStore::open_or_create(
            &dir,
            "CELL-OB(site-rot)",
            MIN_OBLIGATION_SEGMENT_BYTES,
        )
        .unwrap();

        // Open an obligation in segment 1 that stays open across rotations and resolves in segment >= 3.
        store
            .open_obligation(
                "ob-long-lab",
                ObligationKind::ObLab,
                RegionKind::ObjectStore,
                100,
            )
            .unwrap();
        for i in 0..10i64 {
            let id = format!("ob-seal-{i:02}");
            store
                .open_obligation(
                    &id,
                    ObligationKind::ObSeal,
                    RegionKind::ObjectStore,
                    200 + i * 10,
                )
                .unwrap();
            store
                .resolve(
                    &id,
                    205 + i * 10,
                    format!("sealed batch {i} with canonical manifest"),
                )
                .unwrap();
        }
        assert!(
            store.segment_count() >= 3,
            "expected >= 3 rotated segments, got {}",
            store.segment_count()
        );

        // Resolve the long-lived obligation originally opened in segment 1 now that we're in segment >= 3.
        store
            .resolve(
                "ob-long-lab",
                9_000,
                "assay returned across segment rotation",
            )
            .unwrap();
        // Exercise ObligationLease drop -> durable Indeterminate persisted across WAL!
        {
            let _dropped = ObligationLease::open(
                &mut store,
                "ob-post-timeout",
                ObligationKind::ObPost,
                RegionKind::FinanceBridge,
                9_100,
            )
            .unwrap();
        }
        let expected_registry = store.registry().clone();
        let expected_head = store.head_digest().unwrap();
        let seg_count = store.segment_count();
        drop(store);

        // 1. Reopen & inspect_dir must replay bit-identically with identical head_digest.
        let inspected = RotatingObligationStore::inspect_dir(&dir).unwrap();
        assert_eq!(inspected.segment_count(), seg_count);
        assert_eq!(inspected.registry, expected_registry);
        assert_eq!(inspected.head_digest, expected_head);
        assert_eq!(inspected.registry.indeterminate_obligations().len(), 1);
        let mut reopened =
            RotatingObligationStore::open(&dir, MIN_OBLIGATION_SEGMENT_BYTES).unwrap();
        assert_eq!(reopened.registry(), &expected_registry);
        assert_eq!(reopened.head_digest().unwrap(), expected_head);
        assert!(
            reopened
                .check_region_close(RegionKind::FinanceBridge)
                .is_err()
        );
        reopened.rotate_now().unwrap();
        assert!(
            reopened
                .resolve("ob-post-timeout", 9_099, "too early")
                .is_err()
        );
        assert_eq!(reopened.registry(), &expected_registry);
        reopened
            .resolve("ob-post-timeout", 9_200, "receipt observed")
            .unwrap();
        let seg_count = reopened.segment_count();
        drop(reopened);
        let reconciled = RotatingObligationStore::inspect_dir(&dir).unwrap();
        reconciled
            .registry
            .check_region_close(RegionKind::FinanceBridge)
            .unwrap();
        assert_eq!(
            reconciled.registry.get("ob-post-timeout").unwrap().state,
            ObligationState::Resolved
        );

        // 2. 1-byte tamper in segment 1 MUST be refused!
        let seg1 = dir.join("ob_000001.seg");
        let seg1_orig = std::fs::read(&seg1).unwrap();
        let mut seg1_tampered = seg1_orig.clone();
        let flip_pos = seg1_tampered.len() / 2;
        seg1_tampered[flip_pos] ^= 0x01;
        std::fs::write(&seg1, &seg1_tampered).unwrap();
        assert!(
            RotatingObligationStore::inspect_dir(&dir).is_err(),
            "1-byte tamper in segment 1 must be refused"
        );
        assert!(RotatingObligationStore::open(&dir, MIN_OBLIGATION_SEGMENT_BYTES).is_err());
        std::fs::write(&seg1, &seg1_orig).unwrap();
        assert!(RotatingObligationStore::inspect_dir(&dir).is_ok());

        // 3. Torn tail in final segment MUST be refused!
        let last_seg = dir.join(segment_filename(seg_count));
        let last_orig = std::fs::read(&last_seg).unwrap();
        std::fs::write(&last_seg, &last_orig[..last_orig.len() - 7]).unwrap();
        let torn_err = RotatingObligationStore::inspect_dir(&dir).unwrap_err();
        assert!(
            torn_err.to_string().contains("torn"),
            "expected torn tail error, got {torn_err}"
        );
        std::fs::write(&last_seg, &last_orig).unwrap();
        assert!(RotatingObligationStore::inspect_dir(&dir).is_ok());

        // 4. Missing interior segment (gap) MUST be refused!
        let seg2 = dir.join("ob_000002.seg");
        let seg2_orig = std::fs::read(&seg2).unwrap();
        std::fs::remove_file(&seg2).unwrap();
        let gap_err = RotatingObligationStore::inspect_dir(&dir).unwrap_err();
        assert!(
            gap_err.to_string().contains("gap"),
            "expected gap error, got {gap_err}"
        );
        std::fs::write(&seg2, &seg2_orig).unwrap();
        assert!(RotatingObligationStore::inspect_dir(&dir).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
