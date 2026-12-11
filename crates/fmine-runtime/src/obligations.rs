//! Determinism: BitwisePortable
//! Durable obligation registry (`OB-*`) and region-close leak guard (`BD-089`, `PO-BED-5`,
//! plan §26.6–§26.7).
//!
//! Tracks the plan's eight obligation families (`OB-SYNC-ACK`, `OB-SEAL`, `OB-POST`, `OB-REVIEW`, `OB-EFFECT`,
//! `OB-LAB`, `OB-TARP`, `OB-COMMIT`) scoped to owning regions. Every state transition (`Opened`, `Resolved`,
//! `Aborted`, `Indeterminate`) is recorded in an append-only journal that replays deterministically. Closing a
//! region while an obligation remains unresolved refuses with [`ObligationError::RegionLeak`] (`PO-BED-5`).
//! A linear [`ObligationLease`] records an indeterminate outcome when dropped without an explicit disposition.
//!
//! [`ObligationRegistry`] holds the journal in memory. [`DurableObligationRegistry`] writes each transition to a
//! ledger segment through `fmine-ledger`'s `SemanticSegmentWriter` before it counts, so the journal survives a
//! crash and replays on open.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::hash::Digest32;
use fmine_core::obligation_event::ObligationEvent;
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2, LedgerError};
use fmine_ledger::l0::{CellSnapshot, L0Error, L0Ledger};
use fmine_ledger::segment::{
    SegmentChainInspection, SegmentChainWriter, SemanticSegmentWriter, VerifiedSegment,
};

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
    ) -> Result<ObligationLease<'_>, ObligationError> {
        let obligation_id = obligation_id.into();
        self.open_obligation(obligation_id.clone(), kind, owner_region, at_ns)?;
        Ok(ObligationLease {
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
pub struct ObligationLease<'a> {
    registry: &'a mut DurableObligationRegistry,
    obligation_id: String,
    kind: ObligationKind,
    last_known_at_ns: i64,
    settled: bool,
}

impl ObligationLease<'_> {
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

impl Drop for ObligationLease<'_> {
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
            fmine_core::RecoveryClearance::new(inventory.clone(), inspected.head_hash).unwrap();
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
}
