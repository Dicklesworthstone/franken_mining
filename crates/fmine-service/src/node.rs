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
use fmine_authz::macaroon::{FmKeyRing, decode_macaroon};
#[cfg(not(target_arch = "wasm32"))]
use fmine_authz::wall::compile_clearance;
#[cfg(not(target_arch = "wasm32"))]
use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
use fmine_core::hash::{Digest32, sha256};
#[cfg(not(target_arch = "wasm32"))]
use fmine_evidence::{Refusal, RefusalCode};
use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V2, LedgerError};
use fmine_ledger::cell::{AdmitOutcome, CellLease};
use fmine_ledger::l0::{L0Error, L0Ledger};
use fmine_ledger::segment::SemanticSegmentWriter;
use fmine_object::store::CasStore;
#[cfg(not(target_arch = "wasm32"))]
use fmine_projection::historical_read::{
    AdmittedCellPolicy, HistoricalTraceQuery, HistoricalTraceResponse, execute_historical_trace,
};
#[cfg(not(target_arch = "wasm32"))]
use fmine_projection::lineage::LineageStore;
#[cfg(not(target_arch = "wasm32"))]
use fmine_projection::projection::Projection;
use fmine_runtime::region::{RegionKind, Role};
use fmine_runtime::supervise::{AppSpec, Child, CompiledSupervisor, Outcome};

use crate::config::{NodeConfig, role_name};
use crate::{ServiceError, escape_json};

/// Machine-readable status schema identifier emitted by `fmined`.
pub const STATUS_SCHEMA: &str = "fmine.fmined.status.v1";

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

/// Live `fmined` node state (supervisor + leases + ledger + optional disk persistence).
pub struct FminedNode {
    config: NodeConfig,
    supervisor: CompiledSupervisor,
    mode: NodeMode,
    ledger: L0Ledger,
    known_cells: BTreeSet<String>,
    known_peers: BTreeSet<String>,
    active_leases: BTreeMap<String, CellLease>,
    segment_paths: BTreeMap<String, PathBuf>,
    segment_writers: BTreeMap<String, SemanticSegmentWriter>,
    cas_store: Option<CasStore>,
    restarts_total: u64,
    #[cfg(not(target_arch = "wasm32"))]
    admitted_lineage_cells: BTreeMap<String, AdmittedCellPolicy>,
    #[cfg(not(target_arch = "wasm32"))]
    authz_keyring: Option<(FmKeyRing, LabelRegistry)>,
    #[cfg(not(target_arch = "wasm32"))]
    lineage_projection: Option<Projection<LineageStore>>,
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

        let cas_store = if config.persist_segments {
            fs::create_dir_all(config.data_dir.join("segments")).map_err(|e| ServiceError::Io {
                detail: format!("failed to create segments dir: {e}"),
            })?;
            Some(CasStore::open(config.data_dir.join("cas"))?)
        } else {
            None
        };

        let mut node = Self {
            config: config.clone(),
            supervisor,
            mode: NodeMode::Running,
            ledger: L0Ledger::new(),
            known_cells: BTreeSet::new(),
            known_peers: BTreeSet::new(),
            active_leases: BTreeMap::new(),
            segment_paths: BTreeMap::new(),
            segment_writers: BTreeMap::new(),
            cas_store,
            restarts_total: 0,
            #[cfg(not(target_arch = "wasm32"))]
            admitted_lineage_cells: BTreeMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            authz_keyring: None,
            #[cfg(not(target_arch = "wasm32"))]
            lineage_projection: None,
        };

        for cell in &config.cells {
            node.register_cell(cell, start_ns)?;
        }
        for peer in &config.peers {
            node.start_peer_session(peer, start_ns)?;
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

    /// Registers a local authority cell, reopening a verified unsealed segment when one exists.
    /// DESIGN (BD-119): recovery retains every historical prefix, then persists a restart boundary
    /// and a fresh lease anchored after it before returning write authority. Pre-fix transfers that
    /// never reached disk have unknown epochs; their old acquisition sequence and prior head cannot
    /// match this new lease. Newly issued persistent transfers are always journaled before return.
    pub fn register_cell(&mut self, cell_id: &str, now_ns: u64) -> Result<CellLease, ServiceError> {
        self.ensure_writable()?;
        if cell_id.trim().is_empty() || cell_id.trim() != cell_id {
            return Err(ServiceError::InvalidConfig {
                detail: format!("invalid cell_id '{cell_id}'"),
            });
        }
        if self.known_cells.contains(cell_id) {
            return Err(ServiceError::Ledger(L0Error::DuplicateCell {
                cell_id: cell_id.to_string(),
            }));
        }
        // DESIGN: open and validate under the segment's exclusive lock before exposing any cell.
        let prepared_segment = if self.config.persist_segments {
            let safe_name = sanitize_cell_filename(cell_id);
            let seg_path = self
                .config
                .data_dir
                .join("segments")
                .join(format!("{safe_name}.fmseg"));
            let (writer, resumed) = match fs::symlink_metadata(&seg_path) {
                Ok(metadata) if metadata.is_file() => {
                    (SemanticSegmentWriter::open_append(&seg_path)?, true)
                }
                Ok(_) => {
                    return Err(ServiceError::Io {
                        detail: format!(
                            "segment '{}' must be a regular file, not a symbolic link or directory",
                            seg_path.display()
                        ),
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
            if writer.cell_id() != cell_id {
                return Err(ServiceError::Ledger(
                    LedgerError::ChainContinuity {
                        detail: format!(
                            "segment '{}' holds cell '{}', not requested cell '{cell_id}'",
                            seg_path.display(),
                            writer.cell_id()
                        ),
                    }
                    .into(),
                ));
            }
            let durable_epoch = writer
                .ledger()
                .batches(cell_id)?
                .last()
                .map_or(1, |batch| batch.epoch);
            if resumed && durable_epoch.checked_add(2).is_none() {
                return Err(ServiceError::Ledger(
                    LedgerError::LeaseViolation {
                        detail: "fencing epoch cannot accommodate restart boundary and fresh lease"
                            .to_string(),
                    }
                    .into(),
                ));
            }
            Some((seg_path, writer, resumed))
        } else {
            None
        };
        let child = Child::keyed(RegionKind::LedgerWriter, cell_id);
        self.supervisor.start(child, now_ns)?;
        let resumed = prepared_segment
            .as_ref()
            .is_some_and(|(_, _, resumed)| *resumed);
        let initial_lease = if let Some((_, writer, true)) = &prepared_segment {
            self.ledger.restore_cell_from(writer.ledger(), cell_id)?;
            None
        } else {
            Some(self.ledger.create_cell(cell_id, &self.config.node_id)?)
        };
        if let Some((seg_path, writer, _)) = prepared_segment {
            self.segment_paths.insert(cell_id.to_string(), seg_path);
            self.segment_writers.insert(cell_id.to_string(), writer);
        }
        self.known_cells.insert(cell_id.to_string());
        if resumed {
            let holder = self.config.node_id.clone();
            // DESIGN: the first grant is only a durable restart boundary. The returned grant's
            // acquisition point follows it, fencing actual pre-fix capabilities even if an
            // unpersisted old transfer happened to have the same numerical epoch.
            let _boundary = self.transfer_lease(cell_id, &holder, now_ns)?;
            return self.transfer_lease(cell_id, &holder, now_ns);
        }
        let lease = initial_lease.ok_or_else(|| ServiceError::Protocol {
            detail: "new authority cell lacks its initial lease".to_string(),
        })?;
        self.active_leases
            .insert(cell_id.to_string(), lease.clone());
        Ok(lease)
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
        self.known_peers.insert(peer.to_string());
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
        let _ = now_ns;
        self.ensure_writable()?;
        if new_holder.trim().is_empty() || new_holder.trim() != new_holder {
            return Err(ServiceError::InvalidConfig {
                detail: format!("invalid lease holder '{new_holder}'"),
            });
        }
        let next_lease = self.ledger.transfer_lease(cell_id, new_holder)?;
        if self.segment_writers.contains_key(cell_id)
            && let Err(error) = self.persist_lease(&next_lease)
        {
            self.degrade_writes(cell_id);
            return Err(error);
        }
        self.active_leases
            .insert(cell_id.to_string(), next_lease.clone());
        Ok(next_lease)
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
        // DESIGN: receiver admission is insufficient here: the complete local lease (including
        // acquired_seq/prior_head) and the batch epoch must pass before any durable byte changes.
        self.ledger.check_commit(lease, &batch)?;
        if let Some(writer) = self.segment_writers.get_mut(&cell_id)
            && let Err(error) = writer.append(&batch)
        {
            self.degrade_writes(&cell_id);
            return Err(error.into());
        }
        let digest = match self.ledger.commit(lease, batch) {
            Ok(digest) => digest,
            Err(error) => {
                self.degrade_writes(&cell_id);
                return Err(error.into());
            }
        };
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
        self.ensure_writable()?;
        let lease = self.active_leases.get(cell_id).cloned().ok_or_else(|| {
            ServiceError::Ledger(fmine_ledger::l0::L0Error::UnknownCell {
                cell_id: cell_id.to_string(),
            })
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
            deltas: vec![DeltaOp::new(key, DeltaKind::Put, payload)],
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
            // Quarantined data never enters the authoritative segment. The existing in-memory
            // conflict diagnostic is retained, without claiming durable quarantine storage.
            Err(L0Error::Ledger(LedgerError::EpochRegression { .. })) => {
                return Ok(self.ledger.admit_replica(batch)?);
            }
            Err(error) => return Err(error.into()),
        }
        let cell_id = batch.cell_id.clone();
        if let Some(writer) = self.segment_writers.get_mut(&cell_id)
            && let Err(error) = writer.append(&batch)
        {
            self.degrade_writes(&cell_id);
            return Err(error.into());
        }
        match self.ledger.admit_replica(batch) {
            Ok(outcome) => Ok(outcome),
            Err(error) => {
                self.degrade_writes(&cell_id);
                Err(error.into())
            }
        }
    }

    fn persist_lease(&mut self, lease: &CellLease) -> Result<(), ServiceError> {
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
            deltas: vec![DeltaOp::new("fmined/lease", DeltaKind::TransferLease, payload)],
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        self.ledger.check_commit(lease, &batch)?;
        let writer = self.segment_writers.get_mut(&lease.cell_id).ok_or_else(|| {
            ServiceError::Protocol {
                detail: format!("missing durable writer for lease cell '{}'", lease.cell_id),
            }
        })?;
        writer.append(&batch)?;
        self.ledger.commit(lease, batch)?;
        Ok(())
    }

    // DESIGN: after an uncertain append, no cell may keep accepting writes against an in-memory
    // prefix that could differ from durable state. Reopening verifies before granting a new lease.
    fn degrade_writes(&mut self, cell_id: &str) {
        self.active_leases.clear();
        self.segment_writers.clear();
        self.mode = NodeMode::ReadOnlyDegraded {
            failed_cell: cell_id.to_string(),
        };
    }

    /// Reports a child region failure at virtual timestamp `now_ns` and applies the compiled
    /// supervisor's restart or escalation decision (`BD-079`, plan §26.7).
    pub fn report_failure(&mut self, child: &Child, now_ns: u64) -> Result<Outcome, ServiceError> {
        let outcome = self.supervisor.fail(child, now_ns)?;
        match &outcome {
            Outcome::Restart { .. } => {
                self.restarts_total = self.restarts_total.saturating_add(1);
            }
            Outcome::PeerStale { .. } => {
                // Local authority writers and other peers continue untouched.
            }
            Outcome::ReadOnly { cell, .. } => {
                // Revoke all write leases and drop segment writers immediately so no further bytes
                // can be appended to a potentially torn segment until `fmine doctor` checks chains.
                self.active_leases.clear();
                self.segment_writers.clear();
                self.mode = NodeMode::ReadOnlyDegraded {
                    failed_cell: cell.clone(),
                };
            }
            Outcome::Shutdown => {
                self.active_leases.clear();
                self.segment_writers.clear();
                self.mode = NodeMode::Stopped;
            }
        }
        Ok(outcome)
    }

    /// Gracefully stops the node, releasing leases and closing open segment writers.
    pub fn shutdown(&mut self) {
        self.active_leases.clear();
        self.segment_writers.clear();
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

    /// Attaches a derived [`Projection<LineageStore>`] served by this node (`bd-sa9g`, `BD-126`).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn attach_lineage_projection(&mut self, projection: Projection<LineageStore>) {
        self.lineage_projection = Some(projection);
    }

    /// Catches up the attached [`Projection<LineageStore>`] for `cell_id` from this node's
    /// authoritative [`L0Ledger`]. Separated from read queries so reads never mutate state.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn catch_up_lineage_cell(&mut self, cell_id: &str) -> Result<(), ServiceError> {
        let Some(proj) = self.lineage_projection.as_mut() else {
            return Err(ServiceError::Protocol {
                detail: "no LineageStore projection attached to this fmined node".to_string(),
            });
        };
        proj.catch_up_with(&self.ledger, cell_id)
            .map_err(|e| ServiceError::Protocol {
                detail: format!("lineage projection catch-up failed: {e}"),
            })?;
        Ok(())
    }

    /// Executes an authorized, anchor-verified, strictly read-only historical claim lineage query
    /// (`bd-sa9g`). Takes `&self` so no authority or projection write can occur.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn query_historical_lineage(
        &self,
        query: &HistoricalTraceQuery,
        clearance_token_bytes: Option<&[u8]>,
        now_ns: Option<i64>,
    ) -> Result<HistoricalTraceResponse, Refusal> {
        let clearance = match (clearance_token_bytes, now_ns) {
            (None, None) => Confidentiality::public(),
            (Some(_), None) | (None, Some(_)) => {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "clearance_token and now_ns must be provided together",
                ));
            }
            (Some(bytes), Some(ts)) => {
                let Some((ref keyring, ref labels)) = self.authz_keyring else {
                    return Err(Refusal::new(
                        RefusalCode::MissingHumanToken304,
                        "node has no configured authorization keyring for clearance tokens",
                    ));
                };
                let mac = decode_macaroon(bytes).map_err(|e| e.to_refusal())?;
                let compiled =
                    compile_clearance(keyring, &mac, labels, ts).map_err(|e| e.to_refusal())?;
                compiled.clearance
            }
        };

        let Some(ref proj) = self.lineage_projection else {
            return Err(Refusal::new(
                RefusalCode::SiblingUnavailable503,
                "historical lineage projection is not enabled on this fmined node",
            ));
        };

        execute_historical_trace(
            &self.admitted_lineage_cells,
            &clearance,
            &self.ledger,
            proj,
            query,
        )
    }

    /// Renders a deterministic status JSON snapshot carrying role, mode, running regions, active
    /// leases, stale peers, open obligation count, and mandatory `INV-002` all-false authority flags.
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
        let mut open_obligations_count = 0usize;
        for cell_id in &self.known_cells {
            if let Ok(obs) = self.ledger.open_obligations(cell_id) {
                open_obligations_count = open_obligations_count.saturating_add(obs.len());
            }
        }
        format!(
            "{{\"schema\":\"{STATUS_SCHEMA}\",\"node_id\":\"{}\",\"role\":\"{}\",\"mode\":\"{}\",\"read_only_cell\":{read_only_cell},\"restarts_total\":{},\"running_regions_count\":{},\"running_regions\":[{}],\"stale_peers\":[{}],\"leases\":{leases_json},\"open_obligations_count\":{open_obligations_count},\"flags\":{{\"reserve_disclosure_claim\":false,\"execution_authorized\":false,\"geotechnical_signoff\":false,\"regulatory_compliance_claim\":false}}}}",
            escape_json(&self.config.node_id),
            role_name(self.config.role),
            self.mode.as_str(),
            self.restarts_total,
            running_rows.len(),
            running_rows.join(","),
            stale_rows.join(","),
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
