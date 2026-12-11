//! DESIGN (bd-87xv.1): persistent, node-bound degradation and audited recovery.
//! Determinism: BitwisePortable
//!
//! Keep this handle alive for the daemon lifetime. Its exclusive chain lock excludes another
//! owner of the same gate. A clean process shutdown merely drops the handle: it must not erase
//! an audit requirement or manufacture a fatal shutdown event. This coordination journal is
//! separate from the authority and obligation chains inspected by `CLRN` recovery audits.

use std::fmt;
use std::fs;
use std::path::Path;

use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::clearance::RecoveryClearance;
use fmine_core::degradation::{DegradationAction, DegradationCodecError, DegradationEvent};
use fmine_core::hash::{Digest32, sha256};
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2, LedgerError};
use fmine_ledger::l0::{CellSnapshot, L0Error};
use fmine_ledger::segment::SegmentChainWriter;

use crate::recovery::{RecoveryError, VerifiedRecovery};

pub use fmine_core::degradation::DegradationState;

const JOURNAL_EPOCH: u64 = 1;

#[derive(Debug)]
pub enum DegradationError {
    Codec(DegradationCodecError),
    Store(L0Error),
    Recovery(RecoveryError),
    Journal { detail: String },
    Poisoned { state: DegradationState },
}

impl fmt::Display for DegradationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Codec(error) => write!(f, "{error}"),
            Self::Store(error) => write!(f, "degradation journal: {error}"),
            Self::Recovery(error) => write!(f, "degradation recovery refused: {error}"),
            Self::Journal { detail } => write!(f, "invalid degradation journal: {detail}"),
            Self::Poisoned { state } => write!(
                f,
                "degradation persistence failed; last acknowledged state is {state}; reopen required"
            ),
        }
    }
}

impl std::error::Error for DegradationError {}

/// Durable local write gate; only verified recovery may lower a persisted severity.
#[derive(Debug)]
pub struct DurableDegradationGate {
    writer: SegmentChainWriter,
    last_event: DegradationEvent,
    event_count: u64,
    persistence_error: Option<L0Error>,
}

impl DurableDegradationGate {
    /// Create a new journal directory and sync its mandatory initialization record.
    /// The parent must already exist. Failure preserves any created files as evidence.
    pub fn create(
        directory: &Path,
        node_id: impl Into<String>,
        max_segment_bytes: u64,
    ) -> Result<Self, DegradationError> {
        let initial = DegradationEvent::new(
            node_id,
            0,
            DegradationState::Running,
            DegradationAction::Initialized,
        )
        .map_err(DegradationError::Codec)?;
        let mut writer =
            SegmentChainWriter::create(directory, cell_id(initial.node_id()), max_segment_bytes)
                .map_err(DegradationError::Store)?;
        append_event(&mut writer, &initial)?;
        Ok(Self {
            writer,
            last_event: initial,
            event_count: 1,
            persistence_error: None,
        })
    }

    /// Replay the complete history under the exclusive lock before permitting any write.
    /// Empty, torn, foreign-node or semantically invalid journals refuse without repair.
    pub fn open(
        directory: &Path,
        node_id: impl Into<String>,
        max_segment_bytes: u64,
    ) -> Result<Self, DegradationError> {
        let initial = DegradationEvent::new(
            node_id,
            0,
            DegradationState::Running,
            DegradationAction::Initialized,
        )
        .map_err(DegradationError::Codec)?;
        let mut replayed = None;
        let mut replay_error = None;
        let writer =
            SegmentChainWriter::open_validated(
                directory,
                max_segment_bytes,
                |snapshot| match replay(snapshot, initial.node_id()) {
                    Ok(event) => {
                        replayed = Some((event, snapshot.committed_count));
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
                },
            );
        if let Some(error) = replay_error {
            return Err(error);
        }
        let writer = writer.map_err(DegradationError::Store)?;
        let (last_event, event_count) =
            replayed.ok_or_else(|| journal_error("replay did not run"))?;
        Ok(Self {
            writer,
            last_event,
            event_count,
            persistence_error: None,
        })
    }

    /// Create only when the directory is absent; an existing invalid journal never resets.
    pub fn open_or_create(
        directory: &Path,
        node_id: impl Into<String>,
        max_segment_bytes: u64,
    ) -> Result<Self, DegradationError> {
        let node_id = node_id.into();
        match fs::symlink_metadata(directory) {
            Ok(_) => Self::open(directory, node_id, max_segment_bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Self::create(directory, node_id, max_segment_bytes)
            }
            Err(error) => Err(DegradationError::Store(L0Error::Ledger(LedgerError::Io {
                operation: "stat_degradation_directory",
                detail: format!("{}: {error}", directory.display()),
            }))),
        }
    }

    /// Last acknowledged durable severity. Check `is_writable` to include persistence failures.
    #[must_use]
    pub const fn state(&self) -> DegradationState {
        self.last_event.state()
    }

    #[must_use]
    pub const fn is_writable(&self) -> bool {
        !self.is_poisoned() && self.state().is_writable()
    }

    #[must_use]
    pub const fn is_poisoned(&self) -> bool {
        self.persistence_error.is_some()
    }

    /// The first failed persistence operation remains observable until this handle is dropped.
    #[must_use]
    pub const fn persistence_error(&self) -> Option<&L0Error> {
        self.persistence_error.as_ref()
    }

    #[must_use]
    pub fn node_id(&self) -> &str {
        self.last_event.node_id()
    }

    #[must_use]
    pub const fn event_count(&self) -> u64 {
        self.event_count
    }

    #[must_use]
    pub const fn last_event(&self) -> &DegradationEvent {
        &self.last_event
    }

    pub fn head_hash(&self) -> Result<Digest32, DegradationError> {
        self.writer.head_hash().map_err(DegradationError::Store)
    }

    /// Record a stale peer without revoking otherwise valid local authority.
    pub fn record_peer_stale(
        &mut self,
        peer_id: impl Into<String>,
    ) -> Result<(), DegradationError> {
        self.append_action(DegradationAction::PeerStale {
            peer_id: peer_id.into(),
        })
    }

    /// Persist an audit requirement before acknowledging the transition.
    pub fn require_audit(&mut self, reason: impl Into<String>) -> Result<(), DegradationError> {
        self.append_action(DegradationAction::AuditRequired {
            reason: reason.into(),
        })
    }

    /// Persist fatal degradation. Ordinary graceful daemon shutdown must only drop this handle.
    pub fn shutdown(&mut self, reason: impl Into<String>) -> Result<(), DegradationError> {
        self.append_action(DegradationAction::Shutdown {
            reason: reason.into(),
        })
    }

    /// Verify against the locked live authority/obligation inventory, then durably reopen the gate.
    ///
    /// The caller supplies the node's complete authority inventory to `inspect_recovery`. The
    /// coordination chain itself is excluded, so appending this recovery does not stale the receipt.
    /// The embedding daemon must also prevent an unlocked inventory change before its next effect.
    pub fn recover<R: VerifiedRecovery>(
        &mut self,
        audit: &R,
        clearance: &RecoveryClearance,
    ) -> Result<(), DegradationError> {
        self.check_persistence()?;
        audit
            .verify_clearance(clearance)
            .map_err(DegradationError::Recovery)?;
        self.append_action(DegradationAction::Recovered {
            clearance_digest: clearance.clearance_digest(),
        })
    }

    fn check_persistence(&self) -> Result<(), DegradationError> {
        if self.is_poisoned() {
            Err(DegradationError::Poisoned {
                state: self.state(),
            })
        } else {
            Ok(())
        }
    }

    fn append_action(&mut self, action: DegradationAction) -> Result<(), DegradationError> {
        self.check_persistence()?;
        let event = DegradationEvent::new(self.node_id(), self.event_count, self.state(), action)
            .map_err(DegradationError::Codec)?;
        let Some(next_count) = self.event_count.checked_add(1) else {
            let error = L0Error::ConservationViolation {
                cell_id: self.writer.cell_id().to_string(),
                detail: "degradation event count exhausted".into(),
            };
            self.persistence_error = Some(error.clone());
            return Err(DegradationError::Store(error));
        };
        if let Err(error) = append_event(&mut self.writer, &event) {
            if let DegradationError::Store(store) = &error {
                self.persistence_error = Some(store.clone());
            }
            return Err(error);
        }
        self.last_event = event;
        self.event_count = next_count;
        Ok(())
    }
}

fn cell_id(node_id: &str) -> String {
    format!(
        "CELL-RUNTIME-DEGRADATION({})",
        sha256(node_id.as_bytes()).to_hex()
    )
}

fn event_key(sequence: u64) -> String {
    format!("state/{sequence:020}")
}

fn journal_error(detail: impl Into<String>) -> DegradationError {
    DegradationError::Journal {
        detail: detail.into(),
    }
}

fn replay(snapshot: &CellSnapshot, node_id: &str) -> Result<DegradationEvent, DegradationError> {
    if snapshot.cell_id != cell_id(node_id) {
        return Err(journal_error("node ID does not match the journal cell"));
    }
    if snapshot.committed_count == 0 || snapshot.live_keys.is_empty() {
        return Err(journal_error("missing durable initialization event"));
    }
    if snapshot.head_epoch != JOURNAL_EPOCH || !snapshot.open_obligations.is_empty() {
        return Err(journal_error(
            "unexpected epoch or obligations in coordination journal",
        ));
    }
    let count = u64::try_from(snapshot.live_keys.len())
        .map_err(|_| journal_error("event count cannot be represented"))?;
    if count != snapshot.committed_count {
        return Err(journal_error(
            "journal must contain exactly one immutable event per commit",
        ));
    }
    let mut prior = DegradationState::Running;
    let mut last_event = None;
    for (index, (key, version)) in snapshot.live_keys.iter().enumerate() {
        let sequence = u64::try_from(index).map_err(|_| journal_error("sequence overflow"))?;
        if *key != event_key(sequence)
            || version.kind != DeltaKind::Put
            || version.seq != sequence
            || version.epoch != JOURNAL_EPOCH
        {
            return Err(journal_error(format!(
                "invalid event key, operation or sequence at {key}"
            )));
        }
        let event =
            DegradationEvent::from_bytes(&version.payload).map_err(DegradationError::Codec)?;
        if event.node_id() != node_id
            || event.sequence() != sequence
            || event.prior_state() != prior
        {
            return Err(journal_error(format!(
                "node, sequence or prior-state mismatch at {key}"
            )));
        }
        prior = event.state();
        last_event = Some(event);
    }
    last_event.ok_or_else(|| journal_error("missing initialization event"))
}

fn append_event(
    writer: &mut SegmentChainWriter,
    event: &DegradationEvent,
) -> Result<(), DegradationError> {
    let cell_id = writer.cell_id().to_string();
    let sequence = writer
        .ledger()
        .committed_count(&cell_id)
        .map_err(DegradationError::Store)?;
    if sequence != event.sequence() {
        return Err(DegradationError::Store(L0Error::ConservationViolation {
            cell_id,
            detail: "degradation event does not follow the durable head".into(),
        }));
    }
    let prev_hash = writer.head_hash().map_err(DegradationError::Store)?;
    let batch = DeltaBatch {
        format_version: FMT_LEDGER_V2,
        cell_id: cell_id.clone(),
        epoch: JOURNAL_EPOCH,
        seq: sequence,
        prev_hash,
        anchor: LedgerAnchor {
            format_version: FMT_ANCHOR_V1,
            cell_id,
            ledger_epoch: JOURNAL_EPOCH,
            commit_sequence: sequence,
            adapter_registry_epoch: 1,
            schema_epoch: 1,
            policy_epoch: 1,
            privacy_epoch: 1,
            residency_epoch: 1,
            state_root: prev_hash,
        },
        deltas: vec![DeltaOp::new(
            event_key(sequence),
            DeltaKind::Put,
            event.to_bytes().map_err(DegradationError::Codec)?,
        )],
        witnesses: Vec::new(),
        cross_cell_refs: Vec::new(),
    };
    writer
        .append(&batch)
        .map(|_| ())
        .map_err(DegradationError::Store)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::obligations::{DurableObligationRegistry, ObligationKind};
    use crate::recovery::inspect_recovery;
    use crate::region::RegionKind;

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    fn directory() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "fmine-degradation-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&root).unwrap();
        root
    }

    fn recovery_inventory(root: &Path) -> (Vec<PathBuf>, PathBuf) {
        let authority = root.join("authority");
        SegmentChainWriter::create(&authority, "CELL-AUTHORITY", 4096).unwrap();
        let obligations = root.join("obligations");
        DurableObligationRegistry::create_segmented(&obligations, "CELL-OBLIGATIONS", 4096)
            .unwrap();
        (vec![authority], obligations)
    }

    #[test]
    fn restart_preserves_peer_stale_and_audit_requirement_across_clean_drop() {
        let path = directory().join("degradation");
        let mut gate = DurableDegradationGate::open_or_create(&path, "node-a", 4096).unwrap();
        assert_eq!(gate.state(), DegradationState::Running);
        assert_eq!(gate.event_count(), 1);
        gate.record_peer_stale("peer-a").unwrap();
        assert!(gate.is_writable());
        drop(gate);
        let mut gate = DurableDegradationGate::open_or_create(&path, "node-a", 4096).unwrap();
        assert_eq!(gate.state(), DegradationState::PeerStale);
        assert!(gate.is_writable());
        gate.require_audit("uncertain authority commit").unwrap();
        let head = gate.head_hash().unwrap();
        drop(gate);
        let gate = DurableDegradationGate::open(&path, "node-a", 4096).unwrap();
        assert_eq!(gate.state(), DegradationState::ReadOnlyAuditRequired);
        assert_eq!(gate.event_count(), 3);
        assert_eq!(gate.head_hash().unwrap(), head);
        assert!(!gate.is_writable());
        assert!(!gate.is_poisoned());
    }

    #[test]
    fn severity_is_monotone_through_rotation_and_fatal_shutdown_survives_restart() {
        let path = directory().join("degradation");
        let mut gate = DurableDegradationGate::create(&path, "node-a", 1024).unwrap();
        gate.require_audit("reconcile the obligation log").unwrap();
        for index in 0..6 {
            gate.record_peer_stale(format!("peer-{index}")).unwrap();
            assert_eq!(gate.state(), DegradationState::ReadOnlyAuditRequired);
            assert!(!gate.is_writable());
        }
        gate.shutdown("audit cannot establish a valid inventory")
            .unwrap();
        gate.require_audit("a lower severity report cannot clear shutdown")
            .unwrap();
        assert_eq!(gate.state(), DegradationState::Shutdown);
        assert!(gate.writer.segment_count() >= 3);
        let count = gate.event_count();
        drop(gate);
        let gate = DurableDegradationGate::open(&path, "node-a", 1024).unwrap();
        assert_eq!(gate.state(), DegradationState::Shutdown);
        assert_eq!(gate.event_count(), count);
        assert!(!gate.is_writable());
    }

    #[test]
    fn stale_clearance_cannot_change_gate_but_locked_current_clearance_recovers_durably() {
        let root = directory();
        let (authority, obligations) = recovery_inventory(&root);
        let path = root.join("degradation");
        let mut gate = DurableDegradationGate::create(&path, "node-a", 4096).unwrap();
        gate.shutdown("manual reconciliation required").unwrap();
        let stale = inspect_recovery(&authority, &obligations)
            .unwrap()
            .clearance()
            .clone();
        let mut journal = DurableObligationRegistry::open_segmented(&obligations, 4096).unwrap();
        journal
            .open_obligation("new", ObligationKind::ObSeal, RegionKind::LedgerWriter, 1)
            .unwrap();
        journal.resolve("new", 2, "verified").unwrap();
        drop(journal);
        let audit = inspect_recovery(&authority, &obligations).unwrap();
        let head = gate.head_hash().unwrap();
        let count = gate.event_count();
        assert!(matches!(
            gate.recover(&audit, &stale),
            Err(DegradationError::Recovery(_))
        ));
        assert_eq!(gate.state(), DegradationState::Shutdown);
        assert_eq!(gate.head_hash().unwrap(), head);
        assert_eq!(gate.event_count(), count);
        assert!(!gate.is_writable());
        gate.recover(&audit, audit.clearance()).unwrap();
        assert_eq!(gate.state(), DegradationState::Running);
        assert!(gate.is_writable());
        assert!(
            matches!(gate.last_event().action(), DegradationAction::Recovered {
            clearance_digest
        } if *clearance_digest == audit.clearance().clearance_digest())
        );
        // Recovery changes only the coordination journal; the held receipt remains current.
        audit.verify_clearance(audit.clearance()).unwrap();
        drop(gate);
        let gate = DurableDegradationGate::open(&path, "node-a", 4096).unwrap();
        assert_eq!(gate.state(), DegradationState::Running);
        assert_eq!(gate.event_count(), count + 1);
        assert!(gate.is_writable());
    }

    #[test]
    fn writer_lock_and_node_binding_exclude_a_second_owner() {
        let path = directory().join("degradation");
        let gate = DurableDegradationGate::create(&path, "node-a", 4096).unwrap();
        assert!(matches!(
            DurableDegradationGate::open(&path, "node-a", 4096),
            Err(DegradationError::Store(_))
        ));
        drop(gate);
        let bytes = fs::read(path.join("segment_000001.seg")).unwrap();
        assert!(matches!(
            DurableDegradationGate::open(&path, "node-b", 4096),
            Err(DegradationError::Journal { .. })
        ));
        assert_eq!(fs::read(path.join("segment_000001.seg")).unwrap(), bytes);
        let gate = DurableDegradationGate::open(&path, "node-a", 4096).unwrap();
        assert_eq!(gate.node_id(), "node-a");
    }

    #[test]
    fn missing_initialization_or_truncated_history_refuses_without_repair() {
        let root = directory();
        let empty = root.join("empty");
        SegmentChainWriter::create(&empty, cell_id("node-a"), 4096).unwrap();
        let empty_bytes = fs::read(empty.join("segment_000001.seg")).unwrap();
        assert!(matches!(
            DurableDegradationGate::open_or_create(&empty, "node-a", 4096),
            Err(DegradationError::Journal { .. })
        ));
        assert_eq!(
            fs::read(empty.join("segment_000001.seg")).unwrap(),
            empty_bytes
        );

        let path = root.join("truncated");
        let mut gate = DurableDegradationGate::create(&path, "node-a", 4096).unwrap();
        gate.require_audit("fault persists after restart").unwrap();
        let file = gate.writer.active_segment_path();
        drop(gate);
        let mut bytes = fs::read(&file).unwrap();
        bytes.truncate(bytes.len() - 5);
        fs::write(&file, &bytes).unwrap();
        assert!(matches!(
            DurableDegradationGate::open_or_create(&path, "node-a", 4096),
            Err(DegradationError::Store(_))
        ));
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }

    #[test]
    fn persistence_refusal_keeps_acknowledged_state_and_poison_blocks_further_writes() {
        let path = directory().join("degradation");
        let mut gate = DurableDegradationGate::create(&path, "node-a", 1024).unwrap();
        let head = gate.head_hash().unwrap();
        // A codec-valid event cannot fit the configured physical segment bound.
        assert!(matches!(
            gate.require_audit("x".repeat(4096)),
            Err(DegradationError::Store(_))
        ));
        assert_eq!(gate.state(), DegradationState::Running);
        assert_eq!(gate.head_hash().unwrap(), head);
        assert_eq!(gate.event_count(), 1);
        assert!(gate.persistence_error().is_some());
        assert!(gate.is_poisoned());
        assert!(!gate.is_writable());
        assert!(matches!(
            gate.record_peer_stale("peer-a"),
            Err(DegradationError::Poisoned { .. })
        ));
    }
}
