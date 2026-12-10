//! Determinism: BitwisePortable
//!
//! Core `fmined` node state machine (`BD-119`, plan §26.6–§26.7, §30.3):
//! compiles the role's `AppSpec` into `CompiledSupervisor`, starts the role-appropriate region
//! tree in topological parent-before-child order, holds single-writer cell leases with monotonic
//! fencing epochs (`PO-BED-1`), optionally persists `FMT-SEG-1` segments and `FMT-CAS-1` objects,
//! and enforces read-only degraded mode (exit `4`) when a ledger writer escalates.
//!
//! All state transitions accept an explicit virtual timestamp `now_ns: u64` and read no ambient
//! wall clock, enabling deterministic virtual-time daemon lab tests.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Mutex;

#[cfg(not(target_arch = "wasm32"))]
use fmine_authz::macaroon::{FmKeyRing, PrincipalKind, decode_macaroon};
#[cfg(not(target_arch = "wasm32"))]
use fmine_authz::wall::{
    AccessAction, AccessDecision, AccessLog, BoundaryOutput, CompiledClearance, DisclosureCalendar,
    NonInterferenceObject, NonInterferenceRequest, NonInterferenceVerdict, VerbDeterminism,
    check_wall_non_interference, compile_clearance,
};
#[cfg(not(target_arch = "wasm32"))]
use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::cert::{RecoveryClearance, VerifiedHeadBinding};
use fmine_core::hash::{Digest32, sha256};
#[cfg(not(target_arch = "wasm32"))]
use fmine_evidence::{Refusal, RefusalCode};
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2, LedgerError};
use fmine_ledger::cell::{AdmitOutcome, CellLease};
use fmine_ledger::l0::{L0Error, L0Ledger};
use fmine_ledger::segment::SemanticSegmentWriter;
use fmine_ledger::verify::verify_segment;
use fmine_object::store::CasStore;
#[cfg(not(target_arch = "wasm32"))]
use fmine_projection::historical_read::{
    AdmittedCellPolicy, HistoricalTraceQuery, HistoricalTraceResponse, execute_historical_trace,
};
#[cfg(not(target_arch = "wasm32"))]
use fmine_projection::lineage::{LineageNodeSpec, LineageStore};
#[cfg(not(target_arch = "wasm32"))]
use fmine_projection::mark::{HighWaterMark, Status};
#[cfg(not(target_arch = "wasm32"))]
use fmine_projection::projection::Projection;
use fmine_runtime::budget::Meter;
use fmine_runtime::obligations::{
    ObligationJournalEvent, ObligationKind, ObligationRegistry, RotatingObligationStore,
};
use fmine_runtime::region::{
    LedgerWriterRegion, RegionHost, RegionKind, Role, default_budget_params,
};
use fmine_runtime::supervise::{
    AppSpec, AuditMarkerState, Child, CompiledSupervisor, Outcome, ReadOnlyAuditMarker,
};
use fmine_sync::version_vector::{CellWatermark, LagReport, VersionVector, detect_lag};
use fmine_telemetry::backpressure::{
    BoundedIngestEdge, ContinuityReceipt, DropReason, IngestBatchOutcome, IngestPolicy,
};
use fmine_telemetry::segment::TelemetrySample;

use crate::config::{NodeConfig, role_name};
use crate::{ServiceError, escape_json};

/// Machine-readable status schema identifier emitted by `fmined`.
pub const STATUS_SCHEMA: &str = "fmine.fmined.status.v1";
/// Canonical filename of the persisted `ReadOnlyAuditRequired` state marker under `<data_dir>`.
pub const READ_ONLY_AUDIT_MARKER_FILE: &str = "read_only_audit_required.marker";
const LEASE_RECORD_KEY: &str = "fmined/lease";

/// One open `OB-LAB` obligation whose turnaround SLA deadline has passed as of `as_of_ns` (`NB-23.6`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverdueLabObligation {
    pub obligation_id: String,
    pub opened_at_ns: i64,
    pub deadline_ns: i64,
    pub overdue_ns: i64,
}

/// Operational mode of a running `fmined` node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeMode {
    Running,
    /// Entered permanently for this process when a `LedgerWriter` escalates (exit `4` on writes).
    ReadOnlyDegraded {
        failed_cell: String,
    },
    Stopped,
}

impl NodeMode {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::ReadOnlyDegraded { .. } => "read_only_degraded",
            Self::Stopped => "stopped",
        }
    }
}

/// Receipt emitted after a durable commit into a leased cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitReceipt {
    pub cell_id: String,
    pub epoch: u64,
    pub seq: u64,
    pub batch_digest: Digest32,
    pub mmr_root: Digest32,
}

/// Snapshot of one projected lineage node materialized for `BD-348` wall-crossing non-interference
/// evaluation across [`FminedNode`]'s admitted cells.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallCrossingLineageNode {
    pub cell_id: String,
    pub seq: u64,
    pub spec: LineageNodeSpec,
}

/// Live `fmined` node state (supervisor + region host + leases + rotating obligation WAL +
/// ledger + optional disk persistence).
pub struct FminedNode {
    config: NodeConfig,
    supervisor: CompiledSupervisor,
    region_host: RegionHost,
    mode: NodeMode,
    ledger: L0Ledger,
    known_cells: BTreeSet<String>,
    known_peers: BTreeSet<String>,
    active_leases: BTreeMap<String, CellLease>,
    segment_paths: BTreeMap<String, PathBuf>,
    segment_writers: BTreeMap<String, SemanticSegmentWriter>,
    obligation_store: Option<RotatingObligationStore>,
    in_memory_obligations: ObligationRegistry,
    audit_marker_path: Option<PathBuf>,
    last_clearance_digest: Option<Digest32>,
    last_now_ns: u64,
    cas_store: Option<CasStore>,
    restarts_total: u64,
    telemetry_edge: Option<BoundedIngestEdge>,
    telemetry_sealed_segments: u64,
    telemetry_receipts: Vec<ContinuityReceipt>,
    #[cfg(not(target_arch = "wasm32"))]
    admitted_lineage_cells: BTreeMap<String, AdmittedCellPolicy>,
    #[cfg(not(target_arch = "wasm32"))]
    authz_keyring: Option<(FmKeyRing, LabelRegistry)>,
    #[cfg(not(target_arch = "wasm32"))]
    disclosure_calendar: Option<(DisclosureCalendar, String)>,
    #[cfg(not(target_arch = "wasm32"))]
    access_log: Mutex<AccessLog>,
    #[cfg(not(target_arch = "wasm32"))]
    lineage_db_path: Option<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    lineage_open_marks: BTreeMap<String, HighWaterMark>,
}

impl FminedNode {
    /// Boots a `fmined` node for `config.role` at `start_ns`, compiling its `AppSpec`, starting
    /// its role-specific supervision tree, acquiring leases for `config.cells`, and registering
    /// `config.peers` under `SyncRegion`.
    pub fn boot(config: NodeConfig, start_ns: u64) -> Result<Self, ServiceError> {
        config.validate()?;
        let spec = AppSpec::for_role(config.role);
        let mut supervisor = spec.compile()?;

        // Boot core regions in topological parent-before-child order per plan §26.6.
        let base_regions: &[RegionKind] = match config.role {
            Role::Site => &[
                RegionKind::Process,
                RegionKind::Node,
                RegionKind::Authority,
                RegionKind::ObjectStore,
                RegionKind::Ingest,
                RegionKind::Compute,
                RegionKind::Law,
                RegionKind::Projection,
                RegionKind::Sync,
                RegionKind::Effect,
                RegionKind::Operations,
            ],
            Role::Enterprise => &[
                RegionKind::Process,
                RegionKind::Node,
                RegionKind::Authority,
                RegionKind::ObjectStore,
                RegionKind::Compute,
                RegionKind::Law,
                RegionKind::Projection,
                RegionKind::Sync,
                RegionKind::FinanceBridge,
                RegionKind::Effect,
                RegionKind::Operations,
            ],
            Role::Regional | Role::Relay => &[
                RegionKind::Process,
                RegionKind::Node,
                RegionKind::Authority,
                RegionKind::ObjectStore,
                RegionKind::Compute,
                RegionKind::Law,
                RegionKind::Projection,
                RegionKind::Sync,
                RegionKind::Effect,
                RegionKind::Operations,
            ],
        };
        for &region in base_regions {
            supervisor.start(Child::one(region), start_ns)?;
        }

        let mut region_host =
            RegionHost::for_role(config.role, &default_budget_params()).map_err(|e| {
                ServiceError::InvalidConfig {
                    detail: format!("default budget table failed: {e:?}"),
                }
            })?;
        open_base_region_scopes(&mut region_host, config.role, start_ns)?;

        let mut initial_mode = NodeMode::Running;
        let mut last_clearance_digest: Option<Digest32> = None;
        let audit_marker_path = if config.persist_segments {
            Some(config.data_dir.join(READ_ONLY_AUDIT_MARKER_FILE))
        } else {
            None
        };

        if let Some(ref marker_path) = audit_marker_path {
            let marker = ReadOnlyAuditMarker::read_if_present(marker_path).map_err(|e| {
                ServiceError::ClearanceInvalid {
                    detail: format!(
                        "read-only audit marker '{}' is corrupt or unreadable: {e}",
                        marker_path.display()
                    ),
                }
            })?;
            match marker {
                Some(m) if m.is_audit_required() => {
                    if m.node_id != config.node_id {
                        return Err(ServiceError::ClearanceInvalid {
                            detail: format!(
                                "audit marker belongs to node '{}', cannot boot as '{}'",
                                m.node_id, config.node_id
                            ),
                        });
                    }
                    let failed_cell = match &m.state {
                        AuditMarkerState::AuditRequired { failed_cell, .. } => failed_cell.clone(),
                        AuditMarkerState::Cleared { .. } => String::new(),
                    };
                    if let Some(ref clrn_path) = config.clearance_path {
                        let clrn = load_clearance_file(clrn_path)?;
                        let live_segs =
                            collect_live_segment_bindings(&config.data_dir.join("segments"))?;
                        let (ob_head, ob_segs, ob_events) =
                            inspect_live_obligation_dir(&config.data_dir.join("obligations"))?;
                        m.verify_recovery_clearance(
                            &clrn, &live_segs, ob_head, ob_segs, ob_events,
                        )?;
                        ReadOnlyAuditMarker::cleared(
                            &config.node_id,
                            &failed_cell,
                            start_ns,
                            clrn.clearance_digest,
                        )
                        .write_atomic(marker_path)?;
                        last_clearance_digest = Some(clrn.clearance_digest);
                    } else {
                        initial_mode = NodeMode::ReadOnlyDegraded { failed_cell };
                    }
                }
                _ => {
                    if let Some(ref clrn_path) = config.clearance_path {
                        let clrn = load_clearance_file(clrn_path)?;
                        let live_segs =
                            collect_live_segment_bindings(&config.data_dir.join("segments"))?;
                        let (ob_head, ob_segs, ob_events) =
                            inspect_live_obligation_dir(&config.data_dir.join("obligations"))?;
                        clrn.verify_against_heads(
                            &config.node_id,
                            &live_segs,
                            ob_head,
                            ob_segs,
                            ob_events,
                        )
                        .map_err(|e| ServiceError::ClearanceInvalid {
                            detail: e.to_string(),
                        })?;
                        last_clearance_digest = Some(clrn.clearance_digest);
                    }
                }
            }
        } else if let Some(ref clrn_path) = config.clearance_path {
            let clrn = load_clearance_file(clrn_path)?;
            clrn.verify_against_heads(&config.node_id, &[], Digest32([0u8; 32]), 0, 0)
                .map_err(|e| ServiceError::ClearanceInvalid {
                    detail: e.to_string(),
                })?;
            last_clearance_digest = Some(clrn.clearance_digest);
        }

        let (cas_store, obligation_store) = if config.persist_segments {
            fs::create_dir_all(config.data_dir.join("segments")).map_err(|e| ServiceError::Io {
                detail: format!("failed to create segments dir: {e}"),
            })?;
            let cas = Some(CasStore::open(config.data_dir.join("cas"))?);
            let ob_store = if initial_mode == NodeMode::Running {
                Some(RotatingObligationStore::open_or_create(
                    config.data_dir.join("obligations"),
                    "CELL-OB(node-wal)",
                    config.obligation_max_segment_bytes,
                )?)
            } else {
                None
            };
            (cas, ob_store)
        } else {
            (None, None)
        };

        let mut node = Self {
            config: config.clone(),
            supervisor,
            region_host,
            mode: initial_mode,
            ledger: L0Ledger::new(),
            known_cells: BTreeSet::new(),
            known_peers: BTreeSet::new(),
            active_leases: BTreeMap::new(),
            segment_paths: BTreeMap::new(),
            segment_writers: BTreeMap::new(),
            obligation_store,
            in_memory_obligations: ObligationRegistry::new(),
            audit_marker_path,
            last_clearance_digest,
            last_now_ns: start_ns,
            cas_store,
            restarts_total: 0,
            telemetry_edge: None,
            telemetry_sealed_segments: 0,
            telemetry_receipts: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            admitted_lineage_cells: BTreeMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            authz_keyring: None,
            #[cfg(not(target_arch = "wasm32"))]
            disclosure_calendar: None,
            #[cfg(not(target_arch = "wasm32"))]
            access_log: Mutex::new(AccessLog::new()),
            #[cfg(not(target_arch = "wasm32"))]
            lineage_db_path: None,
            #[cfg(not(target_arch = "wasm32"))]
            lineage_open_marks: BTreeMap::new(),
        };

        if node.mode == NodeMode::Running {
            for cell in &config.cells {
                node.register_cell(cell, start_ns)?;
            }
            for peer in &config.peers {
                node.start_peer_session(peer, start_ns)?;
            }
            if let Some(policy) = config.telemetry_policy {
                node.enable_telemetry_ingest(policy)?;
            }
        } else {
            for cell in &config.cells {
                node.known_cells.insert(cell.clone());
            }
            for peer in &config.peers {
                node.known_peers.insert(peer.clone());
            }
        }

        Ok(node)
    }

    #[must_use]
    pub fn node_id(&self) -> &str {
        &self.config.node_id
    }

    #[must_use]
    pub fn role(&self) -> Role {
        self.config.role
    }

    #[must_use]
    pub fn config(&self) -> &NodeConfig {
        &self.config
    }

    #[must_use]
    pub fn mode(&self) -> &NodeMode {
        &self.mode
    }

    #[must_use]
    pub fn supervisor(&self) -> &CompiledSupervisor {
        &self.supervisor
    }

    #[must_use]
    pub fn active_leases(&self) -> &BTreeMap<String, CellLease> {
        &self.active_leases
    }

    #[must_use]
    pub fn ledger(&self) -> &L0Ledger {
        &self.ledger
    }

    #[must_use]
    pub fn cas_store(&self) -> Option<&CasStore> {
        self.cas_store.as_ref()
    }

    #[must_use]
    pub fn segment_path(&self, cell_id: &str) -> Option<&Path> {
        self.segment_paths.get(cell_id).map(PathBuf::as_path)
    }

    #[must_use]
    pub fn restarts_total(&self) -> u64 {
        self.restarts_total
    }

    #[must_use]
    pub fn region_host(&self) -> &RegionHost {
        &self.region_host
    }

    /// Read-only view of the durable obligation registry (persisted `RotatingObligationStore` when
    /// `persist_segments = true`, in-memory `ObligationRegistry` otherwise).
    #[must_use]
    pub fn durable_obligations(&self) -> &ObligationRegistry {
        match &self.obligation_store {
            Some(store) => store.registry(),
            None => &self.in_memory_obligations,
        }
    }

    /// Number of rotating obligation WAL segments currently persisted (`0` if in-memory or degraded).
    #[must_use]
    pub fn obligation_segment_count(&self) -> u32 {
        self.obligation_store
            .as_ref()
            .map_or(0, RotatingObligationStore::segment_count)
    }

    /// Verified BLAKE3 head digest of the rotating obligation WAL (`Digest32([0; 32])` when empty/in-memory).
    #[must_use]
    pub fn obligation_head_digest(&self) -> Digest32 {
        self.obligation_store
            .as_ref()
            .and_then(|s| s.head_digest().ok())
            .unwrap_or(Digest32([0u8; 32]))
    }

    /// Clearance digest that unlocked the most recent `ReadOnlyAuditRequired` recovery, if any.
    #[must_use]
    pub fn last_clearance_digest(&self) -> Option<Digest32> {
        self.last_clearance_digest
    }

    /// Open a durable obligation (`OB-SEAL`, `OB-SYNC-ACK`, `OB-POST`, `OB-LAB`, etc.) in the
    /// node's rotating WAL (or in-memory journal when `--in-memory`). Refuses in read-only mode.
    pub fn open_durable_obligation(
        &mut self,
        obligation_id: &str,
        kind: ObligationKind,
        owner_region: RegionKind,
        at_ns: i64,
    ) -> Result<(), ServiceError> {
        self.ensure_writable()?;
        if let Some(store) = self.obligation_store.as_mut() {
            store.open_obligation(obligation_id, kind, owner_region, at_ns)?;
        } else {
            self.in_memory_obligations
                .open(obligation_id, kind, owner_region, at_ns)?;
        }
        Ok(())
    }

    /// Resolve an open durable obligation (`PO-BED-5`).
    pub fn resolve_durable_obligation(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        note: &str,
    ) -> Result<(), ServiceError> {
        self.ensure_writable()?;
        if let Some(store) = self.obligation_store.as_mut() {
            store.resolve(obligation_id, at_ns, note)?;
        } else {
            self.in_memory_obligations
                .resolve(obligation_id, at_ns, note)?;
        }
        Ok(())
    }

    /// Explicitly abort an open durable obligation (`PO-BED-5`).
    pub fn abort_durable_obligation(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ServiceError> {
        self.ensure_writable()?;
        if let Some(store) = self.obligation_store.as_mut() {
            store.abort(obligation_id, at_ns, reason)?;
        } else {
            self.in_memory_obligations
                .abort(obligation_id, at_ns, reason)?;
        }
        Ok(())
    }

    /// Mark an open durable obligation as `Indeterminate` requiring reconciliation (`PO-BED-5`).
    pub fn mark_indeterminate_obligation(
        &mut self,
        obligation_id: &str,
        at_ns: i64,
        reason: &str,
    ) -> Result<(), ServiceError> {
        self.ensure_writable()?;
        if let Some(store) = self.obligation_store.as_mut() {
            store.mark_indeterminate(obligation_id, at_ns, reason)?;
        } else {
            self.in_memory_obligations
                .mark_indeterminate(obligation_id, at_ns, reason)?;
        }
        Ok(())
    }

    /// Convenience helper opening a domain `OB-SEAL` obligation owned by `ObjectStoreRegion`.
    pub fn open_seal_obligation(&mut self, id: &str, at_ns: i64) -> Result<(), ServiceError> {
        self.open_durable_obligation(id, ObligationKind::ObSeal, RegionKind::ObjectStore, at_ns)
    }

    /// Convenience helper opening a domain `OB-SYNC-ACK` obligation owned by `PeerSessionRegion`.
    pub fn open_sync_obligation(&mut self, id: &str, at_ns: i64) -> Result<(), ServiceError> {
        self.open_durable_obligation(
            id,
            ObligationKind::ObSyncAck,
            RegionKind::PeerSession,
            at_ns,
        )
    }

    /// Convenience helper opening a domain `OB-POST` obligation owned by `FinanceBridgeRegion`.
    pub fn open_post_obligation(&mut self, id: &str, at_ns: i64) -> Result<(), ServiceError> {
        self.open_durable_obligation(id, ObligationKind::ObPost, RegionKind::FinanceBridge, at_ns)
    }

    /// Convenience helper opening a domain `OB-LAB` obligation owned by `IngestRegion` (on Site
    /// nodes) or `ObjectStoreRegion` otherwise.
    pub fn open_lab_obligation(&mut self, id: &str, at_ns: i64) -> Result<(), ServiceError> {
        let region = if self.config.role == Role::Site {
            RegionKind::Ingest
        } else {
            RegionKind::ObjectStore
        };
        self.open_durable_obligation(id, ObligationKind::ObLab, region, at_ns)
    }

    /// Commits a sequence of pure domain [`ObligationJournalEvent`]s (for example `OB-LAB`
    /// transitions emitted by `fmine_drill::lab::LabBook::apply_strict`) into this node's
    /// durable rotating obligation WAL (`PO-BED-5`, `NB-23.6`). Refuses writes when read-only.
    pub fn apply_obligation_journal_events(
        &mut self,
        events: &[ObligationJournalEvent],
    ) -> Result<usize, ServiceError> {
        self.ensure_writable()?;
        let mut applied = 0_usize;
        for event in events {
            match event {
                ObligationJournalEvent::Opened {
                    obligation_id,
                    kind,
                    owner_region,
                    at_ns,
                } => {
                    self.open_durable_obligation(obligation_id, *kind, *owner_region, *at_ns)?;
                }
                ObligationJournalEvent::Resolved {
                    obligation_id,
                    at_ns,
                    note,
                } => {
                    self.resolve_durable_obligation(obligation_id, *at_ns, note)?;
                }
                ObligationJournalEvent::Aborted {
                    obligation_id,
                    at_ns,
                    reason,
                } => {
                    self.abort_durable_obligation(obligation_id, *at_ns, reason)?;
                }
                ObligationJournalEvent::Indeterminate {
                    obligation_id,
                    at_ns,
                    reason,
                } => {
                    self.mark_indeterminate_obligation(obligation_id, *at_ns, reason)?;
                }
            }
            applied += 1;
        }
        Ok(applied)
    }

    /// Pure, clock-free inspection of open `OB-LAB` obligations in this node's durable WAL
    /// whose turnaround SLA (`turnaround_sla_hours`) has passed as of caller-supplied `as_of_ns`.
    pub fn overdue_lab_obligations(
        &self,
        turnaround_sla_hours: u32,
        as_of_ns: i64,
    ) -> Result<Vec<OverdueLabObligation>, ServiceError> {
        const NS_PER_HOUR: i64 = 3_600_000_000_000;
        if turnaround_sla_hours == 0 {
            return Err(ServiceError::InvalidConfig {
                detail: "turnaround_sla_hours must be >= 1".to_string(),
            });
        }
        let sla_ns = i64::from(turnaround_sla_hours)
            .checked_mul(NS_PER_HOUR)
            .ok_or_else(|| ServiceError::InvalidConfig {
                detail: "turnaround SLA nanoseconds overflow".to_string(),
            })?;
        let mut overdue = Vec::new();
        for rec in self.durable_obligations().open_obligations() {
            if rec.kind != ObligationKind::ObLab {
                continue;
            }
            let deadline_ns = rec.opened_at_ns.checked_add(sla_ns).ok_or_else(|| {
                ServiceError::InvalidConfig {
                    detail: format!("OB-LAB deadline overflow for '{}'", rec.obligation_id),
                }
            })?;
            if as_of_ns > deadline_ns {
                overdue.push(OverdueLabObligation {
                    obligation_id: rec.obligation_id.clone(),
                    opened_at_ns: rec.opened_at_ns,
                    deadline_ns,
                    overdue_ns: as_of_ns.saturating_sub(deadline_ns),
                });
            }
        }
        overdue.sort_by(|a, b| a.obligation_id.cmp(&b.obligation_id));
        Ok(overdue)
    }

    /// Close a region scope in [`RegionHost`], enforcing zero unclosed children and zero leaked
    /// open obligations (`PO-BED-5`, `INT-AS-001` criterion 2).
    pub fn close_region_scope(&mut self, scope_id: &str, now_ns: u64) -> Result<(), ServiceError> {
        let obs = match &self.obligation_store {
            Some(store) => store.registry(),
            None => &self.in_memory_obligations,
        };
        self.region_host
            .close_scope(scope_id, Some(obs), now_ns)
            .map_err(ServiceError::from)
    }

    /// Ensures the node is currently permitted to accept authority writes; refuses with exit `4`
    /// (`ServiceError::ReadOnlyDegraded`) after a `LedgerWriter` escalation, or `ServiceError::Stopped`
    /// after shutdown.
    pub fn ensure_writable(&self) -> Result<(), ServiceError> {
        match &self.mode {
            NodeMode::Stopped => return Err(ServiceError::Stopped),
            NodeMode::ReadOnlyDegraded { failed_cell } => {
                return Err(ServiceError::ReadOnlyDegraded {
                    failed_cell: failed_cell.clone(),
                });
            }
            NodeMode::Running => {}
        }
        self.supervisor.writes().map_err(ServiceError::from)
    }

    /// Registers a local authority cell under a new or recovered writer lease.
    /// A persistent cell replays its unsealed segment under the exclusive writer lock.
    pub fn register_cell(&mut self, cell_id: &str, now_ns: u64) -> Result<CellLease, ServiceError> {
        self.ensure_writable()?;
        if cell_id.trim().is_empty() || cell_id.trim() != cell_id {
            return Err(ServiceError::InvalidConfig {
                detail: format!("invalid cell_id '{cell_id}'"),
            });
        }
        if self.known_cells.contains(cell_id) {
            return Err(L0Error::DuplicateCell {
                cell_id: cell_id.to_string(),
            }
            .into());
        }
        // Prepare segment writer on disk BEFORE mutating supervisor/ledger state so an I/O failure
        // leaves no half-registered cell behind.
        let prepared_segment = if self.config.persist_segments {
            let safe_name = sanitize_cell_filename(cell_id);
            let seg_path = self
                .config
                .data_dir
                .join("segments")
                .join(format!("{safe_name}.fmseg"));
            let (writer, recovered) = match fs::symlink_metadata(&seg_path) {
                Ok(meta) if meta.is_file() => {
                    let writer = SemanticSegmentWriter::open_append(&seg_path)?;
                    self.check_recovered_writer(&writer, cell_id)?;
                    (writer, true)
                }
                Ok(_) => {
                    return Err(ServiceError::Io {
                        detail: format!("segment '{}' must be a regular file", seg_path.display()),
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    (SemanticSegmentWriter::create(&seg_path, cell_id)?, false)
                }
                Err(error) => {
                    return Err(ServiceError::Io {
                        detail: format!("cannot inspect segment '{}': {error}", seg_path.display()),
                    });
                }
            };
            Some((seg_path, writer, recovered))
        } else {
            None
        };
        let child = Child::keyed(RegionKind::LedgerWriter, cell_id);
        self.supervisor.start(child, now_ns)?;
        let writer_scope = format!("writer:{cell_id}");
        if !self.region_host.is_scope_open(&writer_scope) {
            self.region_host.open_scope(
                writer_scope,
                RegionKind::LedgerWriter,
                Some("authority"),
                now_ns,
            )?;
        }
        self.last_now_ns = now_ns;
        if let Some((seg_path, writer, recovered)) = prepared_segment {
            if recovered {
                self.ledger.restore_cell_from(writer.ledger(), cell_id)?;
            }
            self.segment_paths.insert(cell_id.to_string(), seg_path);
            self.segment_writers.insert(cell_id.to_string(), writer);
            if recovered {
                self.known_cells.insert(cell_id.to_string());
                let holder = self.config.node_id.clone();
                // DESIGN. The first grant advances the durable acquisition point. The second
                // cannot match a legacy grant made at the old head or a partially recovered lease.
                self.transfer_lease(cell_id, &holder, now_ns)?;
                return self.transfer_lease(cell_id, &holder, now_ns);
            }
        }
        let lease = self.ledger.create_cell(cell_id, &self.config.node_id)?;
        self.known_cells.insert(cell_id.to_string());
        self.active_leases
            .insert(cell_id.to_string(), lease.clone());
        Ok(lease)
    }

    fn check_recovered_writer(
        &self,
        writer: &SemanticSegmentWriter,
        cell_id: &str,
    ) -> Result<(), ServiceError> {
        if writer.cell_id() != cell_id {
            return Err(L0Error::from(LedgerError::ChainContinuity {
                detail: format!(
                    "segment holds cell '{}', expected '{cell_id}'",
                    writer.cell_id()
                ),
            })
            .into());
        }
        let batches = writer.ledger().batches(cell_id)?;
        if batches
            .last()
            .is_some_and(|batch| batch.epoch > u64::MAX - 2)
        {
            return Err(L0Error::from(LedgerError::LeaseViolation {
                detail: "fencing epoch cannot accommodate both restart grants".to_string(),
            })
            .into());
        }
        if let Some(lease) = batches.iter().rev().find_map(recorded_lease).transpose()?
            && lease.holder_id != self.config.node_id
        {
            return Err(L0Error::from(LedgerError::LeaseViolation {
                detail: format!(
                    "cell '{cell_id}' has a durable grant for '{}'",
                    lease.holder_id
                ),
            })
            .into());
        }
        Ok(())
    }

    /// Starts a supervised `PeerSession{peer}` child under `SyncRegion`.
    pub fn start_peer_session(&mut self, peer: &str, now_ns: u64) -> Result<(), ServiceError> {
        if self.mode == NodeMode::Stopped {
            return Err(ServiceError::Stopped);
        }
        if peer.trim().is_empty() || peer.trim() != peer {
            return Err(ServiceError::InvalidConfig {
                detail: format!("invalid peer_id '{peer}'"),
            });
        }
        self.supervisor
            .start(Child::keyed(RegionKind::PeerSession, peer), now_ns)?;
        let peer_scope = format!("peer:{peer}");
        if !self.region_host.is_scope_open(&peer_scope) {
            self.region_host.open_scope(
                peer_scope,
                RegionKind::PeerSession,
                Some("sync"),
                now_ns,
            )?;
        }
        self.known_peers.insert(peer.to_string());
        self.last_now_ns = now_ns;
        Ok(())
    }

    /// Starts a supervised `Transfer{root}` child under `PeerSession{peer}`.
    pub fn start_transfer(
        &mut self,
        root_id: &str,
        peer: &str,
        now_ns: u64,
    ) -> Result<(), ServiceError> {
        if self.mode == NodeMode::Stopped {
            return Err(ServiceError::Stopped);
        }
        self.supervisor
            .start(Child::transfer(root_id, peer), now_ns)?;
        let xfer_scope = format!("xfer:{root_id}@{peer}");
        let peer_scope = format!("peer:{peer}");
        if !self.region_host.is_scope_open(&xfer_scope) {
            self.region_host.open_scope(
                xfer_scope,
                RegionKind::Transfer,
                Some(&peer_scope),
                now_ns,
            )?;
        }
        self.last_now_ns = now_ns;
        Ok(())
    }

    /// Transfers a cell's single-writer lease to `new_holder`, monotonically advancing its fencing
    /// epoch (`PO-BED-1`). Refuses with exit `4` when the node is in read-only degraded mode.
    pub fn transfer_lease(
        &mut self,
        cell_id: &str,
        new_holder: &str,
        now_ns: u64,
    ) -> Result<CellLease, ServiceError> {
        self.ensure_writable()?;
        if new_holder.trim().is_empty() || new_holder.trim() != new_holder {
            return Err(ServiceError::InvalidConfig {
                detail: format!("invalid lease holder '{new_holder}'"),
            });
        }
        let next_lease = self.ledger.transfer_lease(cell_id, new_holder)?;
        if self.segment_writers.contains_key(cell_id)
            && let Err(error) = self.persist_lease(&next_lease, now_ns)
        {
            self.degrade_writes(cell_id);
            return Err(error);
        }
        self.active_leases
            .insert(cell_id.to_string(), next_lease.clone());
        Ok(next_lease)
    }

    /// Commits a pre-constructed [`DeltaBatch`] inside [`RegionHost`]'s `LedgerWriterRegion`
    /// scope metered by `meter` (`NB-20.1`, §26.7). If `meter` exhausts (`OnExhaust::RefuseBatch`,
    /// exit `6`), refuses BEFORE mutating either the ledger or any disk segment.
    pub fn commit_batch_metered(
        &mut self,
        lease: &CellLease,
        batch: DeltaBatch,
        meter: &mut Meter,
        now_ns: u64,
    ) -> Result<CommitReceipt, ServiceError> {
        self.ensure_writable()?;
        let scope_id = format!("writer:{}", batch.cell_id);
        self.region_host.run_in_meter::<LedgerWriterRegion, (), _>(
            &scope_id,
            meter,
            now_ns,
            None,
            |_cx, _m| Ok(()),
        )?;
        self.commit_batch(lease, batch, now_ns)
    }

    /// Commits a pre-constructed [`DeltaBatch`] under an explicit caller-supplied [`CellLease`].
    /// Enforces read-only degraded mode (exit `4`), `PO-BED-1` single-writer epoch fencing, L0
    /// append-only semantics, and optional L1 `FMT-SEG-1` segment persistence.
    pub fn commit_batch(
        &mut self,
        lease: &CellLease,
        batch: DeltaBatch,
        now_ns: u64,
    ) -> Result<CommitReceipt, ServiceError> {
        let _ = now_ns;
        self.ensure_writable()?;
        let cell_id = batch.cell_id.clone();
        let seq = batch.seq;
        let epoch = batch.epoch;
        self.ledger.check_commit(lease, &batch)?;
        if let Some(grant) = recorded_lease(&batch).transpose()?
            && &grant != lease
        {
            return Err(L0Error::from(LedgerError::LeaseViolation {
                detail: format!("persisted grant differs from the held lease for '{cell_id}'"),
            })
            .into());
        }
        if let Some(writer) = self.segment_writers.get_mut(&cell_id)
            && let Err(error) = writer.append(&batch)
        {
            self.degrade_writes(&cell_id);
            return Err(error.into());
        }
        let digest = self
            .ledger
            .commit(lease, batch)
            .inspect_err(|_| self.degrade_writes(&cell_id))?;
        let mmr_root = self.ledger.mmr_root(&cell_id)?;
        Ok(CommitReceipt {
            cell_id,
            epoch,
            seq,
            batch_digest: digest,
            mmr_root,
        })
    }

    /// Builds and commits a single `DeltaKind::Put` batch into `cell_id` using this node's active
    /// [`CellLease`]. Refuses with exit `4` in read-only degraded mode.
    pub fn commit_put(
        &mut self,
        cell_id: &str,
        key: &str,
        payload: Vec<u8>,
        now_ns: u64,
    ) -> Result<CommitReceipt, ServiceError> {
        self.commit_single_delta(cell_id, key, DeltaKind::Put, payload, now_ns)
    }

    /// Reserves a durable obligation (`OB-*`, plan §26.7) in `cell_id` using this node's active
    /// [`CellLease`]. Refuses with exit `4` in read-only degraded mode.
    pub fn commit_reserve_obligation(
        &mut self,
        cell_id: &str,
        obligation_id: &str,
        payload: Vec<u8>,
        now_ns: u64,
    ) -> Result<CommitReceipt, ServiceError> {
        if obligation_id.trim().is_empty() || obligation_id.trim() != obligation_id {
            return Err(ServiceError::InvalidConfig {
                detail: format!("invalid obligation_id '{obligation_id}'"),
            });
        }
        self.commit_single_delta(
            cell_id,
            obligation_id,
            DeltaKind::ReserveObligation,
            payload,
            now_ns,
        )
    }

    /// Resolves a previously reserved durable obligation in `cell_id` using this node's active
    /// [`CellLease`]. Refuses with exit `4` in read-only degraded mode.
    pub fn commit_resolve_obligation(
        &mut self,
        cell_id: &str,
        obligation_id: &str,
        payload: Vec<u8>,
        now_ns: u64,
    ) -> Result<CommitReceipt, ServiceError> {
        if obligation_id.trim().is_empty() || obligation_id.trim() != obligation_id {
            return Err(ServiceError::InvalidConfig {
                detail: format!("invalid obligation_id '{obligation_id}'"),
            });
        }
        self.commit_single_delta(
            cell_id,
            obligation_id,
            DeltaKind::ResolveObligation,
            payload,
            now_ns,
        )
    }

    fn commit_single_delta(
        &mut self,
        cell_id: &str,
        key: &str,
        kind: DeltaKind,
        payload: Vec<u8>,
        now_ns: u64,
    ) -> Result<CommitReceipt, ServiceError> {
        self.ensure_writable()?;
        let lease = self
            .active_leases
            .get(cell_id)
            .filter(|lease| lease.holder_id == self.config.node_id)
            .cloned()
            .ok_or_else(|| {
                if self.known_cells.contains(cell_id) {
                    L0Error::from(LedgerError::LeaseViolation {
                        detail: format!(
                            "node '{}' has no local writer grant for '{cell_id}'",
                            self.config.node_id
                        ),
                    })
                } else {
                    L0Error::UnknownCell {
                        cell_id: cell_id.to_string(),
                    }
                }
            })?;
        let seq = self.ledger.committed_count(cell_id)?;
        let prev_hash = self.ledger.head_hash(cell_id)?;
        let batch = DeltaBatch {
            format_version: FMT_LEDGER_V2,
            cell_id: cell_id.to_string(),
            epoch: lease.epoch,
            seq,
            prev_hash,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id: cell_id.to_string(),
                ledger_epoch: lease.epoch,
                commit_sequence: seq,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: sha256(&payload),
            },
            deltas: vec![DeltaOp::new(key, kind, payload)],
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        self.commit_batch(&lease, batch, now_ns)
    }

    /// Admits a replicated batch; lower-epoch split-brain batches are quarantined (`F6`) without
    /// mutating the authoritative head (`PO-BED-1`).
    pub fn admit_replica(
        &mut self,
        batch: DeltaBatch,
        now_ns: u64,
    ) -> Result<AdmitOutcome, ServiceError> {
        let _ = now_ns;
        self.ensure_writable()?;
        match self.ledger.check_replica(&batch) {
            Ok(()) => {}
            Err(L0Error::Ledger(LedgerError::EpochRegression { .. })) => {
                return Ok(self.ledger.admit_replica(batch)?);
            }
            Err(error) => return Err(error.into()),
        }
        let cell_id = batch.cell_id.clone();
        let epoch = batch.epoch;
        let _ = recorded_lease(&batch).transpose()?;
        if let Some(writer) = self.segment_writers.get_mut(&cell_id)
            && let Err(error) = writer.append(&batch)
        {
            self.degrade_writes(&cell_id);
            return Err(error.into());
        }
        let outcome = self
            .ledger
            .admit_replica(batch)
            .inspect_err(|_| self.degrade_writes(&cell_id))?;
        if self
            .active_leases
            .get(&cell_id)
            .is_some_and(|lease| lease.epoch < epoch)
        {
            self.active_leases.remove(&cell_id);
        }
        Ok(outcome)
    }

    fn persist_lease(&mut self, lease: &CellLease, now_ns: u64) -> Result<(), ServiceError> {
        let payload = lease.to_bytes().map_err(L0Error::from)?;
        let mut anchor = self
            .ledger
            .batches(&lease.cell_id)?
            .last()
            .map(|batch| batch.anchor.clone())
            .unwrap_or_else(|| LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id: lease.cell_id.clone(),
                ledger_epoch: lease.epoch,
                commit_sequence: lease.acquired_seq,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: sha256(&payload),
            });
        anchor.ledger_epoch = lease.epoch;
        anchor.commit_sequence = lease.acquired_seq;
        anchor.state_root = sha256(&payload);
        let batch = DeltaBatch {
            format_version: FMT_LEDGER_V2,
            cell_id: lease.cell_id.clone(),
            epoch: lease.epoch,
            seq: lease.acquired_seq,
            prev_hash: lease.prior_head,
            anchor,
            deltas: vec![DeltaOp::new(
                LEASE_RECORD_KEY,
                DeltaKind::TransferLease,
                payload,
            )],
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        self.commit_batch(lease, batch, now_ns)?;
        Ok(())
    }

    // DESIGN. An uncertain append may separate the in-memory index from disk. Fence all writes,
    // cancel ledger writer scopes, release segment and obligation locks so `fmine doctor` can
    // verify the durable prefix, and persist `read_only_audit_required.marker` atomically so
    // `ReadOnlyAuditRequired` survives restart until a matching `RecoveryClearance` is verified.
    fn degrade_writes(&mut self, cell_id: &str) {
        self.active_leases.clear();
        self.segment_writers.clear();
        self.obligation_store = None;
        let writer_scopes: Vec<String> = self
            .region_host
            .active_scope_ids()
            .into_iter()
            .filter(|id| id.starts_with("writer:"))
            .collect();
        for scope in writer_scopes {
            let _ = self.region_host.cancel_scope(&scope, self.last_now_ns);
        }
        self.mode = NodeMode::ReadOnlyDegraded {
            failed_cell: cell_id.to_string(),
        };
        if let Some(ref marker_path) = self.audit_marker_path {
            let marker = ReadOnlyAuditMarker::audit_required(
                &self.config.node_id,
                cell_id,
                self.last_now_ns,
                "ledger writer escalation or uncertain segment append",
            );
            let _ = marker.write_atomic(marker_path);
        }
    }

    /// Reports a child region failure at virtual timestamp `now_ns` and applies the compiled
    /// supervisor's restart or escalation decision (`BD-079`, plan §26.7).
    pub fn report_failure(&mut self, child: &Child, now_ns: u64) -> Result<Outcome, ServiceError> {
        if self.mode == NodeMode::Stopped {
            return Err(ServiceError::Stopped);
        }
        self.last_now_ns = now_ns;
        let outcome = self.supervisor.fail(child, now_ns)?;
        match &outcome {
            Outcome::Restart { .. } => {
                self.restarts_total = self.restarts_total.saturating_add(1);
            }
            Outcome::PeerStale { peer, .. } => {
                // Cancel and drain only the failed peer's scope and transfers; local writers run on.
                let _ = self
                    .region_host
                    .cancel_scope(&format!("peer:{peer}"), now_ns);
            }
            Outcome::ReadOnly { cell, .. } => {
                // Revoke all write leases and drop segment writers immediately so no further bytes
                // can be appended to a potentially torn segment until `fmine doctor` checks chains.
                self.degrade_writes(cell);
            }
            Outcome::Shutdown => {
                self.active_leases.clear();
                self.segment_writers.clear();
                self.obligation_store = None;
                let _ = self.region_host.cancel_scope("node", now_ns);
                self.mode = NodeMode::Stopped;
            }
        }
        Ok(outcome)
    }

    /// Gracefully stops the node, releasing leases, closing open segment writers, and draining
    /// active [`RegionHost`] scopes.
    pub fn shutdown(&mut self) {
        self.active_leases.clear();
        self.segment_writers.clear();
        self.obligation_store = None;
        let _ = self.region_host.cancel_scope("node", self.last_now_ns);
        self.mode = NodeMode::Stopped;
    }

    /// Admits one authority cell for pinned read-only historical lineage queries with its fixed
    /// server-enforced [`Confidentiality`] wall label (`bd-sa9g`, `INV-007`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn admit_lineage_cell(
        &mut self,
        cell_id: impl Into<String>,
        confidentiality: Confidentiality,
    ) {
        let cell_id = cell_id.into();
        self.admitted_lineage_cells.insert(
            cell_id.clone(),
            AdmittedCellPolicy {
                cell_id,
                confidentiality,
            },
        );
    }

    /// Installs this node's server-side [`FmKeyRing`] and [`LabelRegistry`] used to verify
    /// caller-supplied `FMT-MAC-1` clearance macaroons (`bd-sa9g`, `S3(b)`, `S3(c)`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_authz_keyring(&mut self, keyring: FmKeyRing, labels: LabelRegistry) {
        self.authz_keyring = Some((keyring, labels));
    }

    /// Installs this node's validated issuer [`DisclosureCalendar`] (`BD-348`, `bd-rxeb`) used to
    /// derive `t_pub` (the last public-filing cut at or before `now_ns`) for public recipients.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_disclosure_calendar(
        &mut self,
        calendar: DisclosureCalendar,
        issuer: impl Into<String>,
    ) -> Result<(), Refusal> {
        let issuer = issuer.into();
        if issuer.is_empty()
            || issuer.len() > 128
            || issuer.trim() != issuer
            || issuer.chars().any(char::is_control)
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "disclosure_calendar issuer must be a trimmed non-empty string (<= 128 bytes, no control chars)",
            ));
        }
        self.disclosure_calendar = Some((calendar, issuer));
        Ok(())
    }

    /// Returns the installed [`DisclosureCalendar`] and issuer name, if configured.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn disclosure_calendar(&self) -> Option<(&DisclosureCalendar, &str)> {
        self.disclosure_calendar
            .as_ref()
            .map(|(cal, issuer)| (cal, issuer.as_str()))
    }

    /// Returns a cloned snapshot of this node's internal hash-chained [`AccessLog`] (`§31.1`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn access_log_snapshot(&self) -> Result<AccessLog, Refusal> {
        let guard = self.access_log.lock().map_err(|_| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmined access log lock poisoned",
            )
        })?;
        Ok(guard.clone())
    }

    /// Verifies every hash link in this node's internal [`AccessLog`] (`§31.1`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn verify_access_log_chain(&self) -> Result<bool, Refusal> {
        let guard = self.access_log.lock().map_err(|_| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmined access log lock poisoned",
            )
        })?;
        Ok(guard.verify_chain())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn resolve_compiled_clearance(
        &self,
        clearance_token_bytes: Option<&[u8]>,
        now_ns: Option<i64>,
    ) -> Result<CompiledClearance, Refusal> {
        match (clearance_token_bytes, now_ns) {
            (None, _) => Ok(CompiledClearance {
                principal_kind: PrincipalKind::Agent,
                principal_id: "anonymous-public".to_string(),
                clearance: Confidentiality::public(),
                can_release_mnpi: false,
                can_cross_venture: false,
            }),
            (Some(_), None) => Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "clearance_token and now_ns must be provided together",
            )),
            (Some(bytes), Some(ts)) => {
                let Some((ref keyring, ref labels)) = self.authz_keyring else {
                    return Err(Refusal::new(
                        RefusalCode::MissingHumanToken304,
                        "node has no configured authorization keyring for clearance tokens",
                    ));
                };
                let mac = decode_macaroon(bytes).map_err(|e| e.to_refusal())?;
                compile_clearance(keyring, &mac, labels, ts).map_err(|e| e.to_refusal())
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn parse_refusal_code(code: &str) -> RefusalCode {
        RefusalCode::ALL
            .iter()
            .copied()
            .find(|rc| rc.as_str() == code)
            .unwrap_or(RefusalCode::OutsidePhysicalDomain109)
    }

    /// Attaches a durable on-disk [`LineageStore`] projection path served by this node (`bd-sa9g`,
    /// `BD-126`). Validates the store immediately and snapshots its open marks while keeping
    /// [`FminedNode`] `Send` without detached threads.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn attach_lineage_projection_at(
        &mut self,
        db_path: impl Into<PathBuf>,
    ) -> Result<(), ServiceError> {
        let path = db_path.into();
        let store = LineageStore::open(&path).map_err(|e| ServiceError::Protocol {
            detail: format!("failed to open LineageStore '{}': {e}", path.display()),
        })?;
        let proj = Projection::open(store).map_err(|e| ServiceError::Protocol {
            detail: format!("failed to open lineage projection: {e}"),
        })?;
        self.lineage_open_marks = proj.anchor().marks.clone();
        self.lineage_db_path = Some(path);
        Ok(())
    }

    /// Catches up the attached [`LineageStore`] projection for `cell_id` from this node's
    /// authoritative [`L0Ledger`]. Separated from read queries so reads never mutate state.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn catch_up_lineage_cell(&mut self, cell_id: &str) -> Result<(), ServiceError> {
        let Some(ref path) = self.lineage_db_path else {
            return Err(ServiceError::Protocol {
                detail: "no LineageStore projection attached to this fmined node".to_string(),
            });
        };
        let store = LineageStore::open(path).map_err(|e| ServiceError::Protocol {
            detail: format!("failed to open LineageStore '{}': {e}", path.display()),
        })?;
        let mut proj = Projection::open(store).map_err(|e| ServiceError::Protocol {
            detail: format!("failed to open lineage projection: {e}"),
        })?;
        if proj.anchor().marks.get(cell_id) != self.lineage_open_marks.get(cell_id) {
            return Err(ServiceError::Protocol {
                detail: format!("persisted lineage mark for '{cell_id}' diverged out of band"),
            });
        }
        proj.catch_up_with(&self.ledger, cell_id)
            .map_err(|e| ServiceError::Protocol {
                detail: format!("lineage projection catch-up failed: {e}"),
            })?;
        self.lineage_open_marks = proj.anchor().marks.clone();
        Ok(())
    }

    /// Executes an authorized, anchor-verified, strictly read-only historical claim lineage query
    /// (`bd-sa9g`). Takes `&self` so no authority write can occur; remains available in
    /// `NodeMode::ReadOnlyDegraded` and refuses only when `NodeMode::Stopped`. Records every
    /// allowed read and wall refusal into the node's internal hash-chained [`AccessLog`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn query_historical_lineage(
        &self,
        query: &HistoricalTraceQuery,
        clearance_token_bytes: Option<&[u8]>,
        now_ns: Option<i64>,
    ) -> Result<HistoricalTraceResponse, Refusal> {
        if self.mode == NodeMode::Stopped {
            return Err(Refusal::new(
                RefusalCode::SiblingUnavailable503,
                "fmined node has shut down",
            ));
        }
        if clearance_token_bytes.is_none() && now_ns.is_some() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "clearance_token and now_ns must be provided together",
            ));
        }
        let compiled = self.resolve_compiled_clearance(clearance_token_bytes, now_ns)?;
        let clearance = &compiled.clearance;

        let Some(ref path) = self.lineage_db_path else {
            return Err(Refusal::new(
                RefusalCode::SiblingUnavailable503,
                "historical lineage projection is not enabled on this fmined node",
            ));
        };
        let store = LineageStore::open(path)
            .map_err(|e| Refusal::new(RefusalCode::InputMissingOrUnreadable506, e.to_string()))?;
        let proj = Projection::open(store).map_err(|e| e.to_refusal())?;

        // Run the full fail-closed barrier (syntax -> wall admission -> clearance -> anchor ->
        // persisted marks -> status -> Q3) BEFORE inspecting this node's open-mark cache so
        // cross-wall callers never observe whether a walled cell exists or changed.
        let outcome = execute_historical_trace(
            &self.admitted_lineage_cells,
            clearance,
            &self.ledger,
            &proj,
            query,
        )
        .and_then(|response| {
            if proj.anchor().marks.get(&query.cell_id)
                != self.lineage_open_marks.get(&query.cell_id)
            {
                return Err(Refusal::new(
                    RefusalCode::DigestMismatch505,
                    "persisted lineage projection mark diverged from fmined open mark",
                ));
            }
            Ok(response)
        });

        let (walls, ventures) = self.admitted_lineage_cells.get(&query.cell_id).map_or_else(
            || (Vec::new(), Vec::new()),
            |policy| {
                (
                    policy
                        .confidentiality
                        .walls()
                        .map(|w| w.as_str().to_string())
                        .collect(),
                    policy
                        .confidentiality
                        .ventures()
                        .map(|v| v.as_str().to_string())
                        .collect(),
                )
            },
        );
        let decision = match &outcome {
            Ok(_) => AccessDecision::Allowed,
            Err(r) => AccessDecision::Refused(Self::parse_refusal_code(r.code)),
        };
        {
            let mut log = self.access_log.lock().map_err(|_| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "fmined access log lock poisoned",
                )
            })?;
            log.record(
                now_ns.unwrap_or(0),
                &compiled,
                AccessAction::ReadObject,
                format!("historical-trace:{}:{}", query.cell_id, query.root_id),
                walls,
                ventures,
                decision,
            );
        }
        outcome
    }

    /// Runs the `BD-348` (`bd-rxeb`) wall-crossing non-interference check over a read-only snapshot
    /// of every admitted lineage cell in this node's attached [`LineageStore`].
    ///
    /// Materializes a fresh full view and a freshly purged view restricted to objects visible to
    /// the caller's clearance at `(now_ns, t_pub)` (where `t_pub` comes from the node's installed
    /// [`DisclosureCalendar`] for `Public` recipients), runs `eval` on both, and allows the output
    /// to cross ONLY if both digests match identically. Any minimal hidden influencing nodes are
    /// recorded exclusively in this node's internal hash-chained [`AccessLog`], never in the
    /// outbound `Refusal` or `BoundaryCheckRecord`.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_wall_crossing_lineage<F>(
        &self,
        verb: &str,
        determinism: VerbDeterminism,
        recipient_id: &str,
        clearance_token_bytes: Option<&[u8]>,
        now_ns: i64,
        public_filing_cells: &BTreeSet<String>,
        eval: F,
    ) -> Result<NonInterferenceVerdict, Refusal>
    where
        F: Fn(&[&NonInterferenceObject<WallCrossingLineageNode>]) -> BoundaryOutput,
    {
        if self.mode == NodeMode::Stopped {
            return Err(Refusal::new(
                RefusalCode::SiblingUnavailable503,
                "fmined node has shut down",
            ));
        }
        let valid_token = |s: &str| {
            !s.is_empty() && s.len() <= 128 && s.trim() == s && !s.chars().any(char::is_control)
        };
        if !valid_token(verb) || !valid_token(recipient_id) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "wall-crossing verb and recipient_id must be trimmed non-empty strings (<= 128 bytes, no control chars)",
            ));
        }
        let compiled = self.resolve_compiled_clearance(clearance_token_bytes, Some(now_ns))?;
        let t_pub_ns = if compiled.clearance.is_public() {
            self.disclosure_calendar
                .as_ref()
                .and_then(|(cal, issuer)| cal.last_public_filing_ns(issuer, now_ns))
        } else {
            None
        };

        let Some(ref path) = self.lineage_db_path else {
            return Err(Refusal::new(
                RefusalCode::SiblingUnavailable503,
                "historical lineage projection is not enabled on this fmined node",
            ));
        };
        let store = LineageStore::open(path)
            .map_err(|e| Refusal::new(RefusalCode::InputMissingOrUnreadable506, e.to_string()))?;
        let proj = Projection::open(store).map_err(|e| e.to_refusal())?;

        // Fail closed if any admitted cell's persisted mark diverged out-of-band OR lags the
        // authoritative L0Ledger (prevents stale-projection MNPI bypass without naming which cell).
        let mut objects: Vec<NonInterferenceObject<WallCrossingLineageNode>> = Vec::new();
        for (cell_id, policy) in &self.admitted_lineage_cells {
            if proj.anchor().marks.get(cell_id) != self.lineage_open_marks.get(cell_id) {
                return Err(Refusal::new(
                    RefusalCode::DigestMismatch505,
                    "persisted lineage projection mark diverged from fmined open mark",
                ));
            }
            match proj
                .status(&self.ledger, cell_id)
                .map_err(|e| e.to_refusal())?
            {
                Status::Current => {}
                Status::Behind { .. } => {
                    return Err(Refusal::new(
                        RefusalCode::StaleAnchor502,
                        "lineage projection lags authoritative ledger; catch up admitted cells before wall-crossing evaluation",
                    ));
                }
                Status::Diverged => {
                    return Err(Refusal::new(
                        RefusalCode::DigestMismatch505,
                        "lineage projection diverged from authoritative ledger",
                    ));
                }
            }
            let is_public_filing =
                policy.confidentiality.is_public() && public_filing_cells.contains(cell_id);
            let latest_nodes = proj.answer(|s| s.cell_latest_nodes(cell_id)).value;
            for (spec, seq) in latest_nodes {
                let object_id = format!("{cell_id}::{}", spec.node_id);
                let available_at_ns = spec.available_at_ns;
                objects.push(NonInterferenceObject {
                    object_id,
                    label: policy.confidentiality.clone(),
                    disclosure: None,
                    available_at_ns,
                    is_public_filing,
                    payload: WallCrossingLineageNode {
                        cell_id: cell_id.clone(),
                        seq,
                        spec,
                    },
                });
            }
        }

        let ni_req = NonInterferenceRequest {
            verb,
            determinism,
            recipient_id,
            clearance: &compiled,
            now_ns,
            t_pub_ns,
        };
        let mut log = self.access_log.lock().map_err(|_| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "fmined access log lock poisoned",
            )
        })?;
        Ok(check_wall_non_interference(
            &objects, &ni_req, &mut log, eval,
        ))
    }

    /// Builds this node's canonical [`VersionVector`] (`fmine-sync`, `BD-102`) across all known
    /// authority cells at explicit contact timestamp `contact_ns`.
    #[must_use]
    pub fn version_vector(&self, contact_ns: i64) -> VersionVector {
        let mut vv = VersionVector::new();
        // DESIGN. The ledger retains its fencing epoch after local write authority is lost.
        for (cell_id, authority) in self.ledger.cell_authorities() {
            vv.upsert(CellWatermark {
                cell_id: cell_id.to_owned(),
                epoch: authority.highest_seen_epoch(),
                commit_seq: authority.next_seq(),
                mmr_root: authority.mmr_root(),
                last_contact_ns: contact_ns,
            });
        }
        vv
    }

    /// Compares this node's live [`VersionVector`] against a remote peer's vector at explicit
    /// `now_ns` with staleness bound `stale_threshold_ns` (`BD-102`, `F1`/`F6`).
    #[must_use]
    pub fn sync_lag_report(
        &self,
        remote: &VersionVector,
        now_ns: i64,
        stale_threshold_ns: i64,
    ) -> LagReport {
        let local = self.version_vector(now_ns);
        detect_lag(&local, remote, now_ns, stale_threshold_ns)
    }

    /// Enables bounded site telemetry ingest (`fmine-telemetry`, `PO-BED-7`) inside `Role::Site`'s
    /// `Ingest` region. DESIGN. An identical policy retries setup without replacing the active edge.
    pub fn enable_telemetry_ingest(&mut self, policy: IngestPolicy) -> Result<(), ServiceError> {
        self.ensure_writable()?;
        if self.config.role != Role::Site {
            return Err(ServiceError::InvalidConfig {
                detail: format!(
                    "telemetry ingest requires role 'site' (got '{}', §26.6 role isolation)",
                    role_name(self.config.role)
                ),
            });
        }
        if let Some(edge) = &self.telemetry_edge {
            if edge.policy() == &policy {
                return Ok(());
            }
            return Err(ServiceError::InvalidConfig {
                detail: "telemetry policy is already bound to the active ingest session".into(),
            });
        }
        self.telemetry_edge = Some(BoundedIngestEdge::new(policy)?);
        Ok(())
    }

    /// Submits a telemetry sample batch to the node's `BoundedIngestEdge`, enforcing exact
    /// conservation (`admitted + dropped == offered`) and recording any sealed segments and
    /// `ContinuityReceipt`s. Refuses when read-only degraded, stopped, or ingest is not enabled.
    pub fn ingest_telemetry_batch(
        &mut self,
        batch: &[TelemetrySample],
    ) -> Result<IngestBatchOutcome, ServiceError> {
        self.ensure_writable()?;
        let Some(edge) = self.telemetry_edge.as_mut() else {
            return Err(ServiceError::InvalidConfig {
                detail: "telemetry ingest edge is not enabled on this node".to_string(),
            });
        };
        let outcome = edge.ingest_batch(batch)?;
        self.telemetry_sealed_segments = self
            .telemetry_sealed_segments
            .saturating_add(outcome.sealed_segments.len() as u64);
        if let Some(receipt) = &outcome.continuity_receipt {
            self.telemetry_receipts.push(receipt.clone());
        }
        Ok(outcome)
    }

    /// Read-only access to all continuity receipts emitted during telemetry backpressure.
    #[must_use]
    pub fn telemetry_receipts(&self) -> &[ContinuityReceipt] {
        &self.telemetry_receipts
    }

    /// Renders this node's live [`VersionVector`] plus canonical `VVER` wire frame hex & digest.
    #[must_use]
    pub fn version_vector_json(&self, contact_ns: i64) -> String {
        let vv = self.version_vector(contact_ns);
        let wire = vv.to_bytes();
        let digest = sha256(&wire).to_hex();
        let wire_hex: String = wire.iter().map(|b| format!("{b:02x}")).collect();
        let rows: Vec<String> = vv
            .cells
            .values()
            .map(|wm| {
                format!(
                    "{{\"cell_id\":\"{}\",\"epoch\":{},\"commit_seq\":{},\"mmr_root\":\"{}\",\"last_contact_ns\":{}}}",
                    escape_json(&wm.cell_id),
                    wm.epoch,
                    wm.commit_seq,
                    wm.mmr_root,
                    wm.last_contact_ns,
                )
            })
            .collect();
        format!(
            "{{\"vver_sha256\":\"{digest}\",\"vver_hex\":\"{wire_hex}\",\"cells\":[{}]}}",
            rows.join(",")
        )
    }

    /// Renders deterministic JSON status for the site telemetry ingest edge (`PO-BED-7`).
    #[must_use]
    pub fn telemetry_status_json(&self) -> String {
        match &self.telemetry_edge {
            None => "{\"enabled\":false}".to_string(),
            Some(edge) => {
                let policy = edge.policy();
                let last_drop_reason = match self.telemetry_receipts.last().map(|r| r.drop_reason) {
                    None => "null",
                    Some(DropReason::QueueOverloadDownsampled) => "\"overload_downsampled\"",
                    Some(DropReason::QueueHardLimitRejected) => "\"hard_limit_rejected\"",
                };
                format!(
                    "{{\"enabled\":true,\"site_id\":\"{}\",\"capacity_samples\":{},\"last_batch_offered\":{},\"total_batches\":{},\"total_offered\":{},\"total_admitted\":{},\"total_dropped\":{},\"sealed_segments\":{},\"continuity_receipts\":{},\"raw_ring_len\":{},\"raw_ring_capacity\":{},\"last_drop_reason\":{last_drop_reason}}}",
                    escape_json(&policy.site_id),
                    policy.max_batch_admit_samples,
                    edge.last_batch_offered(),
                    edge.total_batches(),
                    edge.total_offered(),
                    edge.total_admitted(),
                    edge.total_dropped(),
                    self.telemetry_sealed_segments,
                    self.telemetry_receipts.len(),
                    edge.raw_ring().len(),
                    policy.ring_capacity_samples,
                )
            }
        }
    }

    /// Renders a deterministic status JSON snapshot carrying role, mode, running regions, active
    /// leases, stale peers, open obligation count, version-vector digest, telemetry summary, and
    /// mandatory `INV-002` all-false authority flags.
    #[must_use]
    pub fn status_json(&self) -> String {
        let read_only_cell = match &self.mode {
            NodeMode::ReadOnlyDegraded { failed_cell } => {
                format!("\"{}\"", escape_json(failed_cell))
            }
            _ => "null".to_string(),
        };
        let running_rows: Vec<String> = self
            .supervisor
            .running()
            .iter()
            .map(|c| {
                let label = match (&c.key, &c.peer) {
                    (Some(k), Some(p)) if c.region == RegionKind::Transfer => {
                        format!("{:?}({k}@{p})", c.region)
                    }
                    (Some(k), _) => format!("{:?}({k})", c.region),
                    (None, _) => format!("{:?}", c.region),
                };
                format!("\"{}\"", escape_json(&label))
            })
            .collect();
        let leases_json = self.leases_json();
        let vv_digest = sha256(&self.version_vector(0).to_bytes()).to_hex();
        let telemetry_json = self.telemetry_status_json();
        let mut stale_peers: BTreeSet<&str> = BTreeSet::new();
        for peer in &self.known_peers {
            if self.supervisor.is_stale(peer) {
                stale_peers.insert(peer.as_str());
            }
        }
        let stale_rows: Vec<String> = stale_peers
            .iter()
            .map(|p| format!("\"{}\"", escape_json(p)))
            .collect();
        let mut open_obligations_rows: Vec<String> = Vec::new();
        for (cell_id, _) in self.ledger.cell_authorities() {
            if let Ok(obs) = self.ledger.open_obligations(cell_id) {
                for ob_id in obs {
                    open_obligations_rows.push(format!(
                        "{{\"cell_id\":\"{}\",\"obligation_id\":\"{}\"}}",
                        escape_json(cell_id),
                        escape_json(ob_id),
                    ));
                }
            }
        }
        for ob in self.durable_obligations().open_obligations() {
            open_obligations_rows.push(format!(
                "{{\"cell_id\":\"CELL-OB({})\",\"obligation_id\":\"{}\",\"kind\":\"{}\",\"region\":\"{:?}\"}}",
                escape_json(&self.config.node_id),
                escape_json(&ob.obligation_id),
                ob.kind.code(),
                ob.owner_region,
            ));
        }
        let open_obligations_count = open_obligations_rows.len();
        let ob_counts = self.durable_obligations().counts();
        let ob_wal_segments = self.obligation_segment_count();
        let ob_wal_events = self.durable_obligations().journal().len();
        let ob_wal_head = self.obligation_head_digest().to_hex();
        let last_clearance_json = self
            .last_clearance_digest
            .map_or_else(|| "null".to_string(), |d| format!("\"{}\"", d.to_hex()));
        format!(
            "{{\"schema\":\"{STATUS_SCHEMA}\",\"node_id\":\"{}\",\"role\":\"{}\",\"mode\":\"{}\",\"read_only_cell\":{read_only_cell},\"restarts_total\":{},\"running_regions_count\":{},\"running_regions\":[{}],\"region_host_active_scopes\":{},\"stale_peers\":[{}],\"leases\":{leases_json},\"open_obligations_count\":{open_obligations_count},\"open_obligations\":[{}],\"obligation_wal\":{{\"segments\":{ob_wal_segments},\"events\":{ob_wal_events},\"open\":{},\"indeterminate\":{},\"head_digest\":\"{ob_wal_head}\"}},\"last_clearance_digest\":{last_clearance_json},\"version_vector_sha256\":\"{vv_digest}\",\"telemetry\":{telemetry_json},\"flags\":{{\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":false}}}}",
            escape_json(&self.config.node_id),
            role_name(self.config.role),
            self.mode.as_str(),
            self.restarts_total,
            running_rows.len(),
            running_rows.join(","),
            self.region_host.active_count(),
            stale_rows.join(","),
            open_obligations_rows.join(","),
            ob_counts.open,
            ob_counts.indeterminate,
        )
    }

    /// Renders deterministic JSON array of active cell leases and their ledger heads.
    #[must_use]
    pub fn leases_json(&self) -> String {
        let rows: Vec<String> = self
            .active_leases
            .values()
            .map(|lease| {
                let committed = self
                    .ledger
                    .committed_count(&lease.cell_id)
                    .unwrap_or_default();
                let head = self
                    .ledger
                    .head_hash(&lease.cell_id)
                    .map(|h| h.to_hex())
                    .unwrap_or_default();
                let mmr = self
                    .ledger
                    .mmr_root(&lease.cell_id)
                    .map(|h| h.to_hex())
                    .unwrap_or_default();
                format!(
                    "{{\"cell_id\":\"{}\",\"epoch\":{},\"holder_id\":\"{}\",\"committed_count\":{committed},\"head_hash\":\"{head}\",\"mmr_root\":\"{mmr}\"}}",
                    escape_json(&lease.cell_id),
                    lease.epoch,
                    escape_json(&lease.holder_id),
                )
            })
            .collect();
        format!("[{}]", rows.join(","))
    }
}

fn recorded_lease(batch: &DeltaBatch) -> Option<Result<CellLease, L0Error>> {
    let mut grants = batch
        .deltas
        .iter()
        .filter(|delta| delta.kind == DeltaKind::TransferLease && delta.key == LEASE_RECORD_KEY);
    let grant = grants.next()?;
    if grants.next().is_some() {
        return Some(Err(LedgerError::ChainContinuity {
            detail: format!(
                "multiple persisted grants in one batch for '{}'",
                batch.cell_id
            ),
        }
        .into()));
    }
    Some(
        CellLease::from_bytes(&grant.payload)
            .and_then(|lease| {
                if lease.cell_id != batch.cell_id
                    || lease.epoch != batch.epoch
                    || lease.acquired_seq != batch.seq
                    || lease.prior_head != batch.prev_hash
                {
                    return Err(LedgerError::ChainContinuity {
                        detail: format!(
                            "persisted grant does not match its batch for '{}'",
                            batch.cell_id
                        ),
                    });
                }
                Ok(lease)
            })
            .map_err(L0Error::from),
    )
}

fn sanitize_cell_filename(cell_id: &str) -> String {
    let mut out: String = cell_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    // Append short hash suffix so distinct cell IDs that collide under punctuation sanitization
    // (e.g. `CELL-A/B` vs `CELL-A_B`) always map to distinct segment filenames.
    let tag = &sha256(cell_id.as_bytes()).to_hex()[..8];
    out.push('_');
    out.push_str(tag);
    out
}

fn open_base_region_scopes(
    host: &mut RegionHost,
    role: Role,
    start_ns: u64,
) -> Result<(), ServiceError> {
    host.open_scope("node", RegionKind::Node, None, start_ns)?;
    host.open_scope("authority", RegionKind::Authority, Some("node"), start_ns)?;
    host.open_scope(
        "object_store",
        RegionKind::ObjectStore,
        Some("authority"),
        start_ns,
    )?;
    if role == Role::Site {
        host.open_scope("ingest", RegionKind::Ingest, Some("node"), start_ns)?;
    }
    host.open_scope("compute", RegionKind::Compute, Some("node"), start_ns)?;
    host.open_scope("law", RegionKind::Law, Some("compute"), start_ns)?;
    host.open_scope("projection", RegionKind::Projection, Some("node"), start_ns)?;
    host.open_scope("sync", RegionKind::Sync, Some("node"), start_ns)?;
    if role == Role::Enterprise {
        host.open_scope(
            "finance_bridge",
            RegionKind::FinanceBridge,
            Some("node"),
            start_ns,
        )?;
    }
    host.open_scope("effect", RegionKind::Effect, Some("node"), start_ns)?;
    host.open_scope("operations", RegionKind::Operations, Some("node"), start_ns)?;
    Ok(())
}

fn load_clearance_file(path: &Path) -> Result<RecoveryClearance, ServiceError> {
    let meta = fs::symlink_metadata(path).map_err(|e| ServiceError::ClearanceInvalid {
        detail: format!("cannot inspect clearance '{}': {e}", path.display()),
    })?;
    if !meta.is_file() {
        return Err(ServiceError::ClearanceInvalid {
            detail: format!("clearance '{}' must be a regular file", path.display()),
        });
    }
    if meta.len() > fmine_core::codec::MAX_FRAME_BYTES as u64 {
        return Err(ServiceError::ClearanceInvalid {
            detail: format!("clearance '{}' exceeds maximum frame bytes", path.display()),
        });
    }
    let bytes = fs::read(path).map_err(|e| ServiceError::ClearanceInvalid {
        detail: format!("cannot read clearance '{}': {e}", path.display()),
    })?;
    RecoveryClearance::from_bytes(&bytes).map_err(|e| ServiceError::ClearanceInvalid {
        detail: format!("invalid clearance '{}': {e}", path.display()),
    })
}

fn collect_live_segment_bindings(seg_dir: &Path) -> Result<Vec<VerifiedHeadBinding>, ServiceError> {
    if !seg_dir.exists() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(seg_dir).map_err(|e| ServiceError::ClearanceInvalid {
        detail: format!("cannot read segments dir '{}': {e}", seg_dir.display()),
    })?;
    let mut paths = Vec::new();
    for entry_res in entries {
        let entry = entry_res.map_err(|e| ServiceError::ClearanceInvalid {
            detail: format!("failed reading segments dir entry: {e}"),
        })?;
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("fmseg") {
            paths.push(p);
        }
    }
    paths.sort();
    let mut bindings = Vec::with_capacity(paths.len());
    for p in paths {
        let ver = verify_segment(&p).map_err(|e| ServiceError::ClearanceInvalid {
            detail: format!("segment '{}' failed verification: {e}", p.display()),
        })?;
        if ver.torn_bytes > 0 {
            return Err(ServiceError::ClearanceInvalid {
                detail: format!(
                    "segment '{}' has {} torn tail bytes; run fmine repair before recovery",
                    p.display(),
                    ver.torn_bytes
                ),
            });
        }
        bindings.push(VerifiedHeadBinding::new(
            ver.cell_id,
            ver.record_count,
            ver.head_hash,
            ver.mmr_root,
            ver.file_sha256,
        ));
    }
    bindings.sort();
    Ok(bindings)
}

fn inspect_live_obligation_dir(ob_dir: &Path) -> Result<(Digest32, u32, u64), ServiceError> {
    if !ob_dir.exists() {
        return Ok((Digest32([0u8; 32]), 0, 0));
    }
    let inspected = RotatingObligationStore::inspect_dir(ob_dir).map_err(|e| {
        ServiceError::ClearanceInvalid {
            detail: format!(
                "obligations dir '{}' failed verification: {e}",
                ob_dir.display()
            ),
        }
    })?;
    Ok((
        inspected.head_digest,
        inspected.segment_count(),
        inspected.total_events(),
    ))
}
