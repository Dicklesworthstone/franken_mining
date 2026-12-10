//! One `AppSpec` per role, compiled to a supervisor that decides restarts and escalations (plan §26.7, BD-079).
//!
//! The supervisor decides; it does not execute. The caller reports each start and failure with a time on its own
//! clock, and the supervisor says what restarts, what stops and whether the node may still write. It reads no
//! clock and starts nothing, so lab tests drive it on virtual time.
//!
//! A child's own failures are counted over a sliding window of [`WINDOW_NS`]. The first [`RESTARTS`] in a window
//! restart it with its group, under its parent's [`Supervisor`] strategy. The sync region's one-for-all is per
//! peer (§26.6), so a peer's session restarts with that peer's transfers and no other peer's. The next failure
//! escalates:
//! - a peer session stops with its transfers, and the peer is marked stale. The rest of the node runs on;
//! - a ledger writer stops with every other ledger writer, and the node turns read-only. Writes refuse with
//!   exit 4, and no writer starts again in this process, because its segment may be torn. Leaving read-only mode
//!   takes a new process, after `fmine doctor` verifies the hash chain;
//! - any other child fails its parent in turn. A failure that reaches the process root, which has no strategy,
//!   shuts the node down.
//!
//! A restarted child is a fresh instance under a fresh supervisor, so a restart clears the failure history of every
//! descendant of the children it restarts.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;

use fmine_core::cert::{CertError, RecoveryClearance, VerifiedHeadBinding};
use fmine_core::codec::{CodecError, Decoder, Encoder};
use fmine_core::hash::Digest32;

use crate::region::{Instances, RegionKind, RegionSpec, Role, Supervisor, profile};

/// Restarts allowed per child within [`WINDOW_NS`]. The next failure in the window escalates.
pub const RESTARTS: usize = 5;
/// 60 s.
pub const WINDOW_NS: u64 = 60_000_000_000;

/// One running instance of a region.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Child {
    pub region: RegionKind,
    /// A keyed region's key (`cell`, `source`, `fmt`, `peer` or `root`), or a many-instance region's id.
    pub key: Option<String>,
    /// The peer a peer session or a transfer belongs to.
    pub peer: Option<String>,
}

impl Child {
    /// The single instance of a region.
    #[must_use]
    pub const fn one(region: RegionKind) -> Self {
        Self {
            region,
            key: None,
            peer: None,
        }
    }

    /// An instance of a keyed or many-instance region. A peer session's key is its peer.
    #[must_use]
    pub fn keyed(region: RegionKind, key: &str) -> Self {
        Self {
            region,
            key: Some(key.to_owned()),
            peer: (region == RegionKind::PeerSession).then(|| key.to_owned()),
        }
    }

    /// The transfer of `root` over `peer`'s session.
    #[must_use]
    pub fn transfer(root: &str, peer: &str) -> Self {
        Self {
            region: RegionKind::Transfer,
            key: Some(root.to_owned()),
            peer: Some(peer.to_owned()),
        }
    }
}

/// The regions a node of one role runs, root first and each parent before its children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSpec {
    pub role: Role,
    pub regions: Vec<RegionSpec>,
}

/// Why an `AppSpec` does not compile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecError {
    Empty,
    /// The first region has a parent.
    RootHasParent(RegionKind),
    /// A region after the first has no parent.
    SecondRoot(RegionKind),
    Duplicate(RegionKind),
    /// The region's parent is not listed before it.
    MissingParent(RegionKind),
    /// The region's parent has more than one instance, so a child could not name it.
    KeyedParent(RegionKind),
    /// The named region has children, is not the root, and has no restart strategy.
    NoStrategy(RegionKind),
    /// The region runs only on nodes of another role.
    WrongRole(RegionKind),
}

impl AppSpec {
    /// The plan's tree for `role`.
    #[must_use]
    pub fn for_role(role: Role) -> Self {
        Self {
            role,
            regions: profile(role),
        }
    }

    /// Checks the spec and gives a supervisor with nothing running.
    ///
    /// # Errors
    /// The first [`SpecError`] in region order.
    pub fn compile(&self) -> Result<CompiledSupervisor, SpecError> {
        let root = self.regions.first().ok_or(SpecError::Empty)?;
        if root.parent.is_some() {
            return Err(SpecError::RootHasParent(root.kind));
        }
        for (i, region) in self.regions.iter().enumerate() {
            let before = &self.regions[..i];
            if before.iter().any(|r| r.kind == region.kind) {
                return Err(SpecError::Duplicate(region.kind));
            }
            if region.only.is_some_and(|role| role != self.role) {
                return Err(SpecError::WrongRole(region.kind));
            }
            if i == 0 {
                continue;
            }
            let parent = region.parent.ok_or(SpecError::SecondRoot(region.kind))?;
            let parent = before
                .iter()
                .find(|r| r.kind == parent)
                .ok_or(SpecError::MissingParent(region.kind))?;
            if parent.instances != Instances::One {
                return Err(SpecError::KeyedParent(region.kind));
            }
            if parent.parent.is_some() && parent.supervisor.is_none() {
                return Err(SpecError::NoStrategy(parent.kind));
            }
        }
        Ok(CompiledSupervisor {
            spec: self.clone(),
            running: Vec::new(),
            history: BTreeMap::new(),
            stale: BTreeSet::new(),
            read_only: None,
            stopped: false,
            last_ns: 0,
        })
    }
}

/// What a failure leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// `failed` restarts with its group and every running descendant, listed in start order. After an
    /// escalation, `failed` is the ancestor whose parent's strategy acted.
    Restart {
        failed: Child,
        restarted: Vec<Child>,
    },
    /// The peer's session escalated. It stops with its transfers, and the peer is stale.
    PeerStale { peer: String, stopped: Vec<Child> },
    /// A ledger writer escalated. Every ledger writer stops, and the node refuses writes.
    ReadOnly { cell: String, stopped: Vec<Child> },
    /// The failure reached the process root. Nothing runs.
    Shutdown,
}

/// Why the supervisor refused a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The role's spec has no such region.
    NotInSpec(RegionKind),
    /// The key or the peer does not fit the region.
    Shape(Child),
    AlreadyRunning(Child),
    /// The named parent, or a transfer's peer session, is not running.
    ParentNotRunning(Child),
    NotRunning(Child),
    /// The node is read-only after the writer for `cell` escalated: a write, or a ledger writer's start.
    ReadOnly {
        cell: String,
    },
    /// A time before the last call's.
    TimeWentBack,
    /// The node shut down.
    Stopped,
}

impl Refused {
    /// The robot exit code (§30.1): 4 for a write refused in read-only degraded mode. The others are the caller's
    /// errors and map to its own codes.
    #[must_use]
    pub const fn exit_code(&self) -> Option<u8> {
        match self {
            Self::ReadOnly { .. } => Some(4),
            _ => None,
        }
    }
}

/// A role's supervisor: what runs, each child's recent failures, the stale peers and whether the node is read-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledSupervisor {
    spec: AppSpec,
    /// In start order.
    running: Vec<Child>,
    /// Each child's own failures that restarted it, within the window.
    history: BTreeMap<Child, Vec<u64>>,
    stale: BTreeSet<String>,
    read_only: Option<String>,
    stopped: bool,
    last_ns: u64,
}

impl CompiledSupervisor {
    #[must_use]
    pub fn role(&self) -> Role {
        self.spec.role
    }

    /// The running children, in start order.
    #[must_use]
    pub fn running(&self) -> &[Child] {
        &self.running
    }

    #[must_use]
    pub fn is_stale(&self, peer: &str) -> bool {
        self.stale.contains(peer)
    }

    /// Whether the node may write.
    ///
    /// # Errors
    /// [`Refused::ReadOnly`] (exit 4) after a ledger writer escalated, and [`Refused::Stopped`] after a shutdown.
    pub fn writes(&self) -> Result<(), Refused> {
        if self.stopped {
            return Err(Refused::Stopped);
        }
        match &self.read_only {
            Some(cell) => Err(Refused::ReadOnly { cell: cell.clone() }),
            None => Ok(()),
        }
    }

    fn spec_of(&self, region: RegionKind) -> Result<&RegionSpec, Refused> {
        self.spec
            .regions
            .iter()
            .find(|r| r.kind == region)
            .ok_or(Refused::NotInSpec(region))
    }

    /// Whether `region` lies strictly below `ancestor`.
    fn descends(&self, region: RegionKind, ancestor: RegionKind) -> bool {
        let mut next = self.spec_of(region).ok().and_then(|r| r.parent);
        while let Some(parent) = next {
            if parent == ancestor {
                return true;
            }
            next = self.spec_of(parent).ok().and_then(|r| r.parent);
        }
        false
    }

    fn tick(&mut self, now_ns: u64) -> Result<(), Refused> {
        if self.stopped {
            return Err(Refused::Stopped);
        }
        if now_ns < self.last_ns {
            return Err(Refused::TimeWentBack);
        }
        self.last_ns = now_ns;
        Ok(())
    }

    /// Records `child` as started at `now_ns`. Starting a stale peer's session clears its stale mark.
    ///
    /// # Errors
    /// A [`Refused`] for a region outside the spec, a key or peer that does not fit, a child already running, a
    /// parent or peer session not running, a ledger writer on a read-only node, a time before the last call's,
    /// or a stopped node.
    pub fn start(&mut self, child: Child, now_ns: u64) -> Result<(), Refused> {
        self.tick(now_ns)?;
        let spec = self.spec_of(child.region)?;
        let keyed = !matches!(spec.instances, Instances::One);
        let fits = child.key.is_some() == keyed
            && match child.region {
                RegionKind::PeerSession => child.peer.is_some() && child.peer == child.key,
                RegionKind::Transfer => child.peer.is_some(),
                _ => child.peer.is_none(),
            };
        if !fits {
            return Err(Refused::Shape(child));
        }
        if self.running.contains(&child) {
            return Err(Refused::AlreadyRunning(child));
        }
        let mut needs: Vec<Child> = spec.parent.map(Child::one).into_iter().collect();
        if let (RegionKind::Transfer, Some(peer)) = (child.region, &child.peer) {
            needs.push(Child::keyed(RegionKind::PeerSession, peer));
        }
        if let Some(missing) = needs.into_iter().find(|n| !self.running.contains(n)) {
            return Err(Refused::ParentNotRunning(missing));
        }
        if let (RegionKind::LedgerWriter, Some(cell)) = (child.region, &self.read_only) {
            return Err(Refused::ReadOnly { cell: cell.clone() });
        }
        if let (RegionKind::PeerSession, Some(peer)) = (child.region, &child.peer) {
            self.stale.remove(peer);
        }
        self.running.push(child);
        Ok(())
    }

    /// Reports that `child` failed at `now_ns`, and returns what follows.
    ///
    /// # Errors
    /// [`Refused::NotRunning`], [`Refused::TimeWentBack`] or [`Refused::Stopped`].
    pub fn fail(&mut self, child: &Child, now_ns: u64) -> Result<Outcome, Refused> {
        self.tick(now_ns)?;
        if !self.running.contains(child) {
            return Err(Refused::NotRunning(child.clone()));
        }
        let mut failed = child.clone();
        loop {
            let parent = self.spec_of(failed.region)?.parent;
            let strategy = match parent {
                Some(p) => self.spec_of(p)?.supervisor.map(|s| (p, s)),
                None => None,
            };
            let Some((parent, strategy)) = strategy else {
                self.stopped = true;
                self.running.clear();
                self.history.clear();
                return Ok(Outcome::Shutdown);
            };
            let window = self.history.entry(failed.clone()).or_default();
            window.retain(|&t| now_ns.checked_sub(t).is_some_and(|d| d < WINDOW_NS));
            if window.len() < RESTARTS {
                window.push(now_ns);
                return Ok(self.restart(failed, parent, strategy));
            }
            match (failed.region, &failed.key) {
                (RegionKind::PeerSession, Some(peer)) => {
                    let peer = peer.clone();
                    let stopped = self.stop(|c| c.peer.as_ref() == Some(&peer));
                    self.stale.insert(peer.clone());
                    return Ok(Outcome::PeerStale { peer, stopped });
                }
                (RegionKind::LedgerWriter, Some(cell)) => {
                    let cell = cell.clone();
                    let stopped = self.stop(|c| c.region == RegionKind::LedgerWriter);
                    self.read_only = Some(cell.clone());
                    return Ok(Outcome::ReadOnly { cell, stopped });
                }
                _ => failed = Child::one(parent),
            }
        }
    }

    /// Stops the running children that match, and forgets their failures.
    fn stop(&mut self, matches: impl Fn(&Child) -> bool) -> Vec<Child> {
        let (stopped, kept) = self.running.drain(..).partition(|c| matches(c));
        self.running = kept;
        self.history.retain(|c, _| !matches(c));
        stopped
    }

    fn restart(&mut self, failed: Child, parent: RegionKind, strategy: Supervisor) -> Outcome {
        let siblings: Vec<&Child> = self
            .running
            .iter()
            .filter(|c| {
                self.spec_of(c.region)
                    .is_ok_and(|r| r.parent == Some(parent))
            })
            .collect();
        let group: Vec<Child> = match strategy {
            Supervisor::OneForOne => vec![failed.clone()],
            Supervisor::OneForAll => siblings
                .into_iter()
                .filter(|c| c.peer == failed.peer)
                .cloned()
                .collect(),
            Supervisor::RestForOne => siblings
                .into_iter()
                .skip_while(|&c| *c != failed)
                .cloned()
                .collect(),
        };
        let below = |c: &Child| group.iter().any(|g| self.descends(c.region, g.region));
        let restarted = self
            .running
            .iter()
            .filter(|&c| group.contains(c) || below(c))
            .cloned()
            .collect();
        let cleared: Vec<Child> = self.history.keys().filter(|&c| below(c)).cloned().collect();
        for c in cleared {
            self.history.remove(&c);
        }
        Outcome::Restart { failed, restarted }
    }
}

/// Format tag for on-disk `ReadOnlyAuditRequired` state markers (`FMNE` + `ROAM` v1, `NB-20.1`).
pub const TAG_RO_AUDIT_MARKER: [u8; 4] = *b"ROAM";

/// Current schema version for [`ReadOnlyAuditMarker`].
pub const FMT_RO_AUDIT_MARKER_V1: u16 = 1;

const MAX_MARKER_BYTES: usize = 64 * 1024;
const MAX_MARKER_STR_BYTES: usize = 512;

/// Persisted state of a node's `ReadOnlyAuditRequired` recovery marker (`NB-20.1`, plan §26.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditMarkerState {
    /// Writes are durably latched off across restarts until a matching `fmine doctor` clearance
    /// is verified against live segment and obligation heads.
    AuditRequired {
        failed_cell: String,
        entered_at_ns: u64,
        reason: String,
    },
    /// A previous `AuditRequired` latch was cleared via a verified [`RecoveryClearance`].
    Cleared {
        cleared_cell: String,
        cleared_at_ns: u64,
        clearance_digest: Digest32,
    },
}

/// Typed errors reading, writing, or verifying a [`ReadOnlyAuditMarker`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditMarkerError {
    Codec(CodecError),
    Clearance(CertError),
    InvalidField { field: &'static str, detail: String },
    Io { detail: String },
}

impl From<CodecError> for AuditMarkerError {
    fn from(value: CodecError) -> Self {
        Self::Codec(value)
    }
}

impl From<CertError> for AuditMarkerError {
    fn from(value: CertError) -> Self {
        Self::Clearance(value)
    }
}

impl fmt::Display for AuditMarkerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Codec(e) => write!(f, "read-only audit marker codec error: {e}"),
            Self::Clearance(e) => write!(f, "recovery clearance verification failed: {e}"),
            Self::InvalidField { field, detail } => {
                write!(
                    f,
                    "invalid read-only audit marker field '{field}': {detail}"
                )
            }
            Self::Io { detail } => write!(f, "read-only audit marker I/O error: {detail}"),
        }
    }
}

impl std::error::Error for AuditMarkerError {}

/// Canonical on-disk `FMNE` + `ROAM` v1 persistence marker ensuring `ReadOnlyAuditRequired`
/// survives daemon restarts and can ONLY be cleared by a matching [`RecoveryClearance`] (`NB-20.1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadOnlyAuditMarker {
    pub node_id: String,
    pub state: AuditMarkerState,
}

impl ReadOnlyAuditMarker {
    /// Construct an `AuditRequired` marker latching the node into read-only degraded mode.
    #[must_use]
    pub fn audit_required(
        node_id: impl Into<String>,
        failed_cell: impl Into<String>,
        entered_at_ns: u64,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            node_id: node_id.into(),
            state: AuditMarkerState::AuditRequired {
                failed_cell: failed_cell.into(),
                entered_at_ns,
                reason: reason.into(),
            },
        }
    }

    /// Construct a `Cleared` marker recording the verified clearance digest that unblocked boot.
    #[must_use]
    pub fn cleared(
        node_id: impl Into<String>,
        cleared_cell: impl Into<String>,
        cleared_at_ns: u64,
        clearance_digest: Digest32,
    ) -> Self {
        Self {
            node_id: node_id.into(),
            state: AuditMarkerState::Cleared {
                cleared_cell: cleared_cell.into(),
                cleared_at_ns,
                clearance_digest,
            },
        }
    }

    #[must_use]
    pub const fn is_audit_required(&self) -> bool {
        matches!(self.state, AuditMarkerState::AuditRequired { .. })
    }

    fn validate(&self) -> Result<(), AuditMarkerError> {
        if self.node_id.is_empty()
            || self.node_id.len() > MAX_MARKER_STR_BYTES
            || self.node_id.trim() != self.node_id
        {
            return Err(AuditMarkerError::InvalidField {
                field: "node_id",
                detail: "node_id must be trimmed and 1..=512 bytes".to_string(),
            });
        }
        match &self.state {
            AuditMarkerState::AuditRequired {
                failed_cell,
                reason,
                ..
            } => {
                if failed_cell.is_empty() || failed_cell.len() > MAX_MARKER_STR_BYTES {
                    return Err(AuditMarkerError::InvalidField {
                        field: "failed_cell",
                        detail: "failed_cell must be 1..=512 bytes".to_string(),
                    });
                }
                if reason.len() > MAX_MARKER_STR_BYTES {
                    return Err(AuditMarkerError::InvalidField {
                        field: "reason",
                        detail: "reason exceeds 512 bytes".to_string(),
                    });
                }
            }
            AuditMarkerState::Cleared { cleared_cell, .. } => {
                if cleared_cell.is_empty() || cleared_cell.len() > MAX_MARKER_STR_BYTES {
                    return Err(AuditMarkerError::InvalidField {
                        field: "cleared_cell",
                        detail: "cleared_cell must be 1..=512 bytes".to_string(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Encode into a canonical `FMNE` + `ROAM` v1 + CRC32C frame.
    pub fn to_bytes(&self) -> Result<Vec<u8>, AuditMarkerError> {
        self.validate()?;
        let mut enc = Encoder::new_frame(TAG_RO_AUDIT_MARKER, FMT_RO_AUDIT_MARKER_V1);
        enc.try_put_str(&self.node_id)?;
        match &self.state {
            AuditMarkerState::AuditRequired {
                failed_cell,
                entered_at_ns,
                reason,
            } => {
                enc.put_u8(1);
                enc.try_put_str(failed_cell)?;
                enc.put_u64(*entered_at_ns);
                enc.try_put_str(reason)?;
            }
            AuditMarkerState::Cleared {
                cleared_cell,
                cleared_at_ns,
                clearance_digest,
            } => {
                enc.put_u8(2);
                enc.try_put_str(cleared_cell)?;
                enc.put_u64(*cleared_at_ns);
                enc.put_fixed(clearance_digest.as_bytes());
            }
        }
        Ok(enc.finish())
    }

    /// Decode and CRC32C-verify an `FMNE` + `ROAM` v1 frame.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AuditMarkerError> {
        let mut dec = Decoder::open_frame(
            bytes,
            TAG_RO_AUDIT_MARKER,
            FMT_RO_AUDIT_MARKER_V1,
            FMT_RO_AUDIT_MARKER_V1,
        )?;
        let node_id = dec.get_str(MAX_MARKER_STR_BYTES)?.to_string();
        let state = match dec.get_u8()? {
            1 => {
                let failed_cell = dec.get_str(MAX_MARKER_STR_BYTES)?.to_string();
                let entered_at_ns = dec.get_u64()?;
                let reason = dec.get_str(MAX_MARKER_STR_BYTES)?.to_string();
                AuditMarkerState::AuditRequired {
                    failed_cell,
                    entered_at_ns,
                    reason,
                }
            }
            2 => {
                let cleared_cell = dec.get_str(MAX_MARKER_STR_BYTES)?.to_string();
                let cleared_at_ns = dec.get_u64()?;
                let clearance_digest = Digest32(dec.get_fixed::<32>()?);
                AuditMarkerState::Cleared {
                    cleared_cell,
                    cleared_at_ns,
                    clearance_digest,
                }
            }
            tag => {
                return Err(AuditMarkerError::InvalidField {
                    field: "state_tag",
                    detail: format!("unknown audit marker tag {tag}"),
                });
            }
        };
        dec.finish()?;
        let marker = Self { node_id, state };
        marker.validate()?;
        Ok(marker)
    }

    /// Persist atomically via `<path>.partial` (mode `0600` on Unix) + `sync_all()` + `rename`.
    pub fn write_atomic(&self, path: &Path) -> Result<(), AuditMarkerError> {
        let bytes = self.to_bytes()?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| AuditMarkerError::Io {
                detail: format!("failed to create marker parent dir: {e}"),
            })?;
        }
        let partial = path.with_extension("marker.partial");
        let mut opts = OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&partial).map_err(|e| AuditMarkerError::Io {
            detail: format!("failed to create '{}': {e}", partial.display()),
        })?;
        file.write_all(&bytes).map_err(|e| AuditMarkerError::Io {
            detail: format!("failed to write '{}': {e}", partial.display()),
        })?;
        file.sync_all().map_err(|e| AuditMarkerError::Io {
            detail: format!("failed to sync '{}': {e}", partial.display()),
        })?;
        drop(file);
        fs::rename(&partial, path).map_err(|e| AuditMarkerError::Io {
            detail: format!(
                "failed to atomically rename '{}' -> '{}': {e}",
                partial.display(),
                path.display()
            ),
        })?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Ok(dir_handle) = File::open(parent)
        {
            let _ = dir_handle.sync_all();
        }
        Ok(())
    }

    /// Read and verify the marker if it exists; `Ok(None)` if absent; fails closed on any
    /// corruption or oversized file.
    pub fn read_if_present(path: &Path) -> Result<Option<Self>, AuditMarkerError> {
        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(AuditMarkerError::Io {
                    detail: format!("failed to inspect '{}': {e}", path.display()),
                });
            }
        };
        if !meta.is_file() {
            return Err(AuditMarkerError::Io {
                detail: format!("audit marker '{}' must be a regular file", path.display()),
            });
        }
        if meta.len() > MAX_MARKER_BYTES as u64 {
            return Err(AuditMarkerError::Io {
                detail: format!(
                    "audit marker '{}' length {} exceeds {MAX_MARKER_BYTES}",
                    path.display(),
                    meta.len()
                ),
            });
        }
        let bytes = fs::read(path).map_err(|e| AuditMarkerError::Io {
            detail: format!("failed to read '{}': {e}", path.display()),
        })?;
        Ok(Some(Self::from_bytes(&bytes)?))
    }

    /// Gate recovery out of `ReadOnlyAuditRequired` on exact [`RecoveryClearance`] head match.
    pub fn verify_recovery_clearance(
        &self,
        clearance: &RecoveryClearance,
        live_segments: &[VerifiedHeadBinding],
        live_obligation_head: Digest32,
        live_obligation_segments: u32,
        live_obligation_events: u64,
    ) -> Result<(), AuditMarkerError> {
        clearance.verify_against_heads(
            &self.node_id,
            live_segments,
            live_obligation_head,
            live_obligation_segments,
            live_obligation_events,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
