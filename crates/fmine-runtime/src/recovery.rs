//! Verified, locked recovery inventories and standalone `CLRN` publication (`bd-87xv.1`).
//!
//! A clearance is an inspection receipt, never an authority token or signature. Keep the returned
//! audit alive while comparing a presented receipt or publishing a new one. Every directory and
//! segment stays shared-locked, excluding both chain writers and offline segment repair.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
#[cfg(not(unix))]
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use fmine_core::clearance::{
    ClearanceError, MAX_CLEARANCE_SEGMENTS, RecoveryClearance, RecoverySegmentHead,
};
use fmine_core::hash::sha256;
use fmine_ledger::l0::L0Error;
use fmine_ledger::segment::{
    SegmentChainInspection, SegmentChainReadGuard, SegmentChainResumeGuard, SegmentChainWriter,
};

use crate::obligations::{DurableObligationRegistry, ObligationError, ObligationRegistry};

#[derive(Debug)]
pub enum RecoveryError {
    Inventory {
        detail: String,
    },
    Ledger(L0Error),
    Obligations(ObligationError),
    UnresolvedObligations {
        obligation_ids: Vec<String>,
    },
    UnresolvedAuthorityObligations {
        cell_id: String,
        obligation_ids: Vec<String>,
    },
    Clearance(ClearanceError),
    Io {
        operation: &'static str,
        detail: String,
    },
}

impl fmt::Display for RecoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inventory { detail } => write!(f, "recovery inventory: {detail}"),
            Self::Ledger(error) => write!(f, "recovery chain: {error}"),
            Self::Obligations(error) => write!(f, "recovery obligations: {error}"),
            Self::UnresolvedObligations { obligation_ids } => write!(
                f,
                "recovery requires zero unresolved obligations; {} remain: {}",
                obligation_ids.len(),
                obligation_ids.join(", ")
            ),
            Self::UnresolvedAuthorityObligations {
                cell_id,
                obligation_ids,
            } => write!(
                f,
                "authority cell {cell_id} has {} unresolved obligations: {}",
                obligation_ids.len(),
                obligation_ids.join(", ")
            ),
            Self::Clearance(error) => write!(f, "{error}"),
            Self::Io { operation, detail } => write!(f, "recovery {operation}: {detail}"),
        }
    }
}

impl std::error::Error for RecoveryError {}

mod sealed {
    pub trait Sealed {}
}

/// A receipt comparison backed by retained physical locks. Implementations are sealed so callers
/// cannot manufacture an audit that bypasses inventory or unresolved-obligation verification.
pub trait VerifiedRecovery: sealed::Sealed {
    fn verify_clearance(&self, presented: &RecoveryClearance) -> Result<(), RecoveryError>;
}

/// An audited inventory exclusively reserved for write resumption.
///
/// Creation and receipt comparison do not mutate any chain. Validate application-specific leases
/// through the guards, persist the supervisor's recovery transition, then consume this value into
/// writers. That handoff performs no I/O and never releases a directory or segment lock.
#[derive(Debug)]
pub struct PreparedRecovery {
    clearance: RecoveryClearance,
    authorities: Vec<SegmentChainResumeGuard>,
    obligations: SegmentChainResumeGuard,
    obligation_registry: ObligationRegistry,
}

impl PreparedRecovery {
    #[must_use]
    pub const fn clearance(&self) -> &RecoveryClearance {
        &self.clearance
    }

    #[must_use]
    pub fn authorities(&self) -> &[SegmentChainResumeGuard] {
        &self.authorities
    }

    #[must_use]
    pub const fn obligations(&self) -> &SegmentChainResumeGuard {
        &self.obligations
    }

    /// Transfer all retained locks to live writers. Sealed-tail successor creation is deferred
    /// until the first fully preflighted append, so this handoff cannot fail after recovery commits.
    #[must_use]
    pub fn into_writers(self) -> (Vec<SegmentChainWriter>, SegmentChainWriter) {
        (
            self.authorities
                .into_iter()
                .map(SegmentChainResumeGuard::resume_without_mutation)
                .collect(),
            self.obligations.resume_without_mutation(),
        )
    }

    /// Adopt the already-replayed obligation registry as well as every writer, without another
    /// fallible replay after the supervisor's recovery transition has been persisted.
    #[must_use]
    pub fn into_runtime_stores(self) -> (Vec<SegmentChainWriter>, DurableObligationRegistry) {
        let authorities = self
            .authorities
            .into_iter()
            .map(SegmentChainResumeGuard::resume_without_mutation)
            .collect();
        let obligations = DurableObligationRegistry::from_verified_segmented(
            self.obligations.resume_without_mutation(),
            self.obligation_registry,
        );
        (authorities, obligations)
    }
}

impl sealed::Sealed for PreparedRecovery {}

impl VerifiedRecovery for PreparedRecovery {
    fn verify_clearance(&self, presented: &RecoveryClearance) -> Result<(), RecoveryError> {
        compare_clearance(&self.clearance, presented)
    }
}

/// A complete verified inventory whose files remain locked through comparison or publication.
#[derive(Debug)]
pub struct RecoveryAudit {
    clearance: RecoveryClearance,
    directories: Vec<PathBuf>,
    _guards: Vec<SegmentChainReadGuard>,
}

impl sealed::Sealed for RecoveryAudit {}

impl VerifiedRecovery for RecoveryAudit {
    fn verify_clearance(&self, presented: &RecoveryClearance) -> Result<(), RecoveryError> {
        compare_clearance(&self.clearance, presented)
    }
}

fn compare_clearance(
    expected: &RecoveryClearance,
    presented: &RecoveryClearance,
) -> Result<(), RecoveryError> {
    presented
        .verify_against_heads(expected.segment_heads(), expected.obligation_head())
        .map_err(RecoveryError::Clearance)
}

impl RecoveryAudit {
    #[must_use]
    pub const fn clearance(&self) -> &RecoveryClearance {
        &self.clearance
    }

    /// Compare all names, exact-byte roots, and the obligation head to the locked live inventory.
    /// Success grants no authority; the embedding supervisor applies its own recovery transition.
    pub fn verify_clearance(&self, presented: &RecoveryClearance) -> Result<(), RecoveryError> {
        presented
            .verify_against_heads(
                self.clearance.segment_heads(),
                self.clearance.obligation_head(),
            )
            .map_err(RecoveryError::Clearance)
    }

    /// Publish a new, mode-0600 standalone receipt without replacing any existing path.
    ///
    /// The `.partial` file uses create_new and is synced before an atomic no-replace rename on
    /// Linux/Android, Apple platforms and Redox. Other platforms atomically publish a hard link and
    /// retain the synced partial. Failures retain any partial as evidence; they never delete files.
    /// No receipt may be written inside an inspected chain, including through a symlinked parent.
    pub fn publish(&self, output: &Path) -> Result<RecoveryClearance, RecoveryError> {
        let name = output
            .file_name()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| inventory_error("clearance output needs a file name"))?;
        let parent = output
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let parent = fs::canonicalize(parent)
            .map_err(|err| io_error("resolve_output_parent", parent, err))?;
        if self
            .directories
            .iter()
            .any(|directory| parent.starts_with(directory))
        {
            return Err(inventory_error(
                "clearance output must be outside every inspected chain directory",
            ));
        }
        let output = parent.join(name);
        require_absent(&output)?;
        let mut partial_name = name.to_os_string();
        partial_name.push(".partial");
        let partial = parent.join(&partial_name);
        require_absent(&partial)?;
        let bytes = self
            .clearance
            .to_bytes()
            .map_err(RecoveryError::Clearance)?;
        #[cfg(unix)]
        let parent_handle = std::fs::File::open(&parent)
            .map_err(|err| io_error("open_output_parent", &parent, err))?;
        #[cfg(unix)]
        let mut file = create_partial_at(&parent_handle, &partial_name)
            .map_err(|err| io_error("create_partial", &partial, err))?;
        #[cfg(not(unix))]
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&partial)
            .map_err(|err| io_error("create_partial", &partial, err))?;
        file.write_all(&bytes)
            .map_err(|err| io_error("write_partial", &partial, err))?;
        file.sync_all()
            .map_err(|err| io_error("sync_partial", &partial, err))?;
        #[cfg(unix)]
        publish_partial_at(&parent_handle, &partial_name, name)
            .map_err(|err| io_error("publish_clearance", &output, err))?;
        #[cfg(not(unix))]
        {
            fs::hard_link(&partial, &output)
                .map_err(|err| io_error("publish_clearance", &output, err))?;
        }
        #[cfg(unix)]
        parent_handle
            .sync_all()
            .map_err(|err| io_error("sync_output_parent", &parent, err))?;
        Ok(self.clearance.clone())
    }
}

/// Both names stay relative to the same pinned directory even if its old path is replaced.
#[cfg(unix)]
fn create_partial_at(parent: &fs::File, name: &std::ffi::OsStr) -> std::io::Result<fs::File> {
    use rustix::fs::{Mode, OFlags};

    rustix::fs::openat(
        parent,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )
    .map(fs::File::from)
    .map_err(Into::into)
}

#[cfg(unix)]
fn publish_partial_at(
    parent: &fs::File,
    partial: &std::ffi::OsStr,
    name: &std::ffi::OsStr,
) -> std::io::Result<()> {
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        target_os = "redox"
    ))]
    {
        rustix::fs::renameat_with(
            parent,
            partial,
            parent,
            name,
            rustix::fs::RenameFlags::NOREPLACE,
        )
        .map_err(Into::into)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        target_os = "redox"
    )))]
    {
        rustix::fs::linkat(parent, partial, parent, name, rustix::fs::AtFlags::empty())
            .map_err(Into::into)
    }
}

/// Inspect every authority chain and exactly one obligation journal, retaining all shared locks.
///
/// Authority IDs are `authority/<SHA256(cell_id)>/<canonical segment name>`; obligation IDs are
/// `obligations/<canonical segment name>`. They survive moving a whole deployment directory while
/// binding its roles, cells and complete physical inventory. Duplicate paths or cells are refused.
/// Callers must supply the deployment's full configured authority-directory list; this function
/// cannot discover an omitted, otherwise unrelated cell elsewhere on the filesystem.
pub fn inspect_recovery(
    authority_directories: &[PathBuf],
    obligations_directory: &Path,
) -> Result<RecoveryAudit, RecoveryError> {
    let (mut directories, obligations_directory) =
        recovery_directories(authority_directories, obligations_directory)?;
    let mut guards = directories
        .iter()
        .map(|directory| {
            SegmentChainWriter::inspect_locked(directory).map_err(RecoveryError::Ledger)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let obligations_guard = SegmentChainWriter::inspect_locked(&obligations_directory)
        .map_err(RecoveryError::Ledger)?;
    let (clearance, _) = clearance_from_inspections(
        guards.iter().map(SegmentChainReadGuard::inspection),
        obligations_guard.inspection(),
    )?;
    guards.push(obligations_guard);
    directories.push(obligations_directory);
    Ok(RecoveryAudit {
        clearance,
        directories,
        _guards: guards,
    })
}

/// Reserve the complete inventory exclusively without changing a byte. A stale receipt can be
/// rejected before any successor, lease, obligation, or recovery-state event is written.
pub fn prepare_recovery(
    authority_directories: &[PathBuf],
    obligations_directory: &Path,
    max_segment_bytes: u64,
) -> Result<PreparedRecovery, RecoveryError> {
    let (directories, obligations_directory) =
        recovery_directories(authority_directories, obligations_directory)?;
    let authorities = directories
        .iter()
        .map(|directory| {
            SegmentChainWriter::prepare_resume(directory, max_segment_bytes)
                .map_err(RecoveryError::Ledger)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let obligations = SegmentChainWriter::prepare_resume(&obligations_directory, max_segment_bytes)
        .map_err(RecoveryError::Ledger)?;
    let (clearance, obligation_registry) = clearance_from_inspections(
        authorities.iter().map(SegmentChainResumeGuard::inspection),
        obligations.inspection(),
    )?;
    Ok(PreparedRecovery {
        clearance,
        authorities,
        obligations,
        obligation_registry,
    })
}

fn recovery_directories(
    authority_directories: &[PathBuf],
    obligations_directory: &Path,
) -> Result<(Vec<PathBuf>, PathBuf), RecoveryError> {
    let obligations_directory = canonical_directory(obligations_directory)?;
    let mut directories = Vec::new();
    let mut unique_paths = BTreeSet::new();
    unique_paths.insert(obligations_directory.clone());
    for directory in authority_directories {
        let directory = canonical_directory(directory)?;
        if !unique_paths.insert(directory.clone()) {
            return Err(inventory_error(
                "authority and obligation chain directories must be distinct and unique",
            ));
        }
        directories.push(directory);
    }
    directories.sort();
    Ok((directories, obligations_directory))
}

fn clearance_from_inspections<'a>(
    authorities: impl IntoIterator<Item = &'a SegmentChainInspection>,
    obligations_inspection: &SegmentChainInspection,
) -> Result<(RecoveryClearance, ObligationRegistry), RecoveryError> {
    let mut heads = Vec::new();
    let mut cells = BTreeSet::new();
    for inspection in authorities {
        if !inspection.snapshot.open_obligations.is_empty() {
            return Err(RecoveryError::UnresolvedAuthorityObligations {
                cell_id: inspection.snapshot.cell_id.clone(),
                obligation_ids: inspection
                    .snapshot
                    .open_obligations
                    .iter()
                    .cloned()
                    .collect(),
            });
        }
        if !cells.insert(inspection.snapshot.cell_id.clone()) {
            return Err(inventory_error(
                "multiple authority directories claim the same cell",
            ));
        }
        let namespace = format!(
            "authority/{}",
            sha256(inspection.snapshot.cell_id.as_bytes()).to_hex()
        );
        add_heads(&mut heads, &namespace, inspection)?;
    }
    if !cells.insert(obligations_inspection.snapshot.cell_id.clone()) {
        return Err(inventory_error(
            "the obligation journal must have its own distinct cell",
        ));
    }
    let obligations = DurableObligationRegistry::inspect_chain(obligations_inspection)
        .map_err(RecoveryError::Obligations)?;
    let unresolved = obligations.registry.open_obligations();
    if !unresolved.is_empty() {
        return Err(RecoveryError::UnresolvedObligations {
            obligation_ids: unresolved
                .iter()
                .map(|record| record.obligation_id.clone())
                .collect(),
        });
    }
    add_heads(&mut heads, "obligations", obligations_inspection)?;
    heads.sort_by(|left, right| left.segment_id.cmp(&right.segment_id));
    let clearance =
        RecoveryClearance::new(heads, obligations.head_hash).map_err(RecoveryError::Clearance)?;
    Ok((clearance, obligations.registry))
}

/// Verify a full inventory and publish its standalone receipt while all inspected files stay locked.
pub fn emit_recovery_clearance(
    authority_directories: &[PathBuf],
    obligations_directory: &Path,
    output: &Path,
) -> Result<RecoveryClearance, RecoveryError> {
    inspect_recovery(authority_directories, obligations_directory)?.publish(output)
}

fn add_heads(
    heads: &mut Vec<RecoverySegmentHead>,
    namespace: &str,
    inspection: &SegmentChainInspection,
) -> Result<(), RecoveryError> {
    let segments = &inspection.segments;
    if heads
        .len()
        .checked_add(segments.len())
        .is_none_or(|count| count > MAX_CLEARANCE_SEGMENTS)
    {
        return Err(inventory_error(
            "complete segment inventory exceeds the clearance format bound",
        ));
    }
    heads.extend(segments.iter().map(|segment| RecoverySegmentHead {
        segment_id: format!("{namespace}/{}", segment.file_name),
        blake3_root: segment.blake3_root,
    }));
    Ok(())
}

fn canonical_directory(path: &Path) -> Result<PathBuf, RecoveryError> {
    let metadata =
        fs::symlink_metadata(path).map_err(|err| io_error("inspect_directory", path, err))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(inventory_error(format!(
            "{} must be a complete chain directory, not a file or symlink",
            path.display()
        )));
    }
    fs::canonicalize(path).map_err(|err| io_error("resolve_directory", path, err))
}

fn require_absent(path: &Path) -> Result<(), RecoveryError> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(inventory_error(format!(
            "{} already exists; clearance publication never overwrites",
            path.display()
        ))),
        Err(err) => Err(io_error("inspect_output", path, err)),
    }
}

fn inventory_error(detail: impl Into<String>) -> RecoveryError {
    RecoveryError::Inventory {
        detail: detail.into(),
    }
}

fn io_error(operation: &'static str, path: &Path, error: std::io::Error) -> RecoveryError {
    RecoveryError::Io {
        operation,
        detail: format!("{}: {error}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::obligations::ObligationKind;
    use crate::region::RegionKind;

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    fn fixture() -> (PathBuf, Vec<PathBuf>, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "fmine-recovery-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let authority = vec![root.join("authority-a"), root.join("authority-b")];
        for (index, directory) in authority.iter().enumerate() {
            SegmentChainWriter::create(directory, format!("CELL-AUTHORITY({index})"), 1024)
                .unwrap();
        }
        let obligations = root.join("obligations");
        let mut journal =
            DurableObligationRegistry::create_segmented(&obligations, "CELL-OBLIGATIONS", 1024)
                .unwrap();
        for index in 0..5 {
            let id = format!("ob/{index}");
            journal
                .open_obligation(
                    &id,
                    ObligationKind::ObSeal,
                    RegionKind::LedgerWriter,
                    index * 2,
                )
                .unwrap();
            journal.resolve(&id, index * 2 + 1, "sealed").unwrap();
        }
        assert!(journal.segment_count() >= 3);
        drop(journal);
        (root, authority, obligations)
    }

    #[test]
    fn complete_inventory_publishes_canonical_receipt_and_holds_every_chain_lock() {
        let (root, authority, obligations) = fixture();
        let audit = inspect_recovery(&authority, &obligations).unwrap();
        assert!(audit.clearance().segment_heads().len() >= 5);
        for directory in authority.iter().chain(std::iter::once(&obligations)) {
            assert!(SegmentChainWriter::open(directory, 1024).is_err());
        }
        let output = root.join("recovery.clrn");
        let receipt = audit.publish(&output).unwrap();
        assert_eq!(
            RecoveryClearance::from_bytes(&fs::read(&output).unwrap()).unwrap(),
            receipt
        );
        audit.verify_clearance(&receipt).unwrap();
        assert!(!receipt.execution_authorized());
        assert!(!receipt.reserve_disclosure_claim());
        assert!(!receipt.geotechnical_signoff());
        assert!(!receipt.regulatory_compliance_claim());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(&output).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let bytes = fs::read(&output).unwrap();
        assert!(audit.publish(&output).is_err());
        assert_eq!(fs::read(output).unwrap(), bytes);
        drop(audit);
        SegmentChainWriter::open(&authority[0], 1024).unwrap();
    }

    #[test]
    fn exclusive_recovery_transfers_every_lock_and_replayed_journal_without_mutation() {
        use crate::degradation::{DegradationState, DurableDegradationGate};
        use fmine_ledger::segment::SegmentWriter;

        let (root, authority, obligations) = fixture();
        SegmentWriter::open_append(&authority[0].join("segment_000001.seg"))
            .unwrap()
            .seal()
            .unwrap();
        let receipt = inspect_recovery(&authority, &obligations)
            .unwrap()
            .clearance()
            .clone();
        let mut gate = DurableDegradationGate::create(&root.join("gate"), "node-a", 4096).unwrap();
        gate.require_audit("writer escalated").unwrap();
        let prepared = prepare_recovery(&authority, &obligations, 1024).unwrap();
        prepared.verify_clearance(&receipt).unwrap();
        let expected_events =
            DurableObligationRegistry::inspect_chain(prepared.obligations().inspection())
                .unwrap()
                .registry
                .journal()
                .to_vec();
        for directory in authority.iter().chain(std::iter::once(&obligations)) {
            assert!(SegmentChainWriter::inspect_locked(directory).is_err());
            assert!(SegmentChainWriter::open(directory, 1024).is_err());
        }
        gate.recover(&prepared, &receipt).unwrap();
        assert_eq!(gate.state(), DegradationState::Running);
        let (writers, mut journal) = prepared.into_runtime_stores();
        assert_eq!(journal.registry().journal(), expected_events);
        assert!(!authority[0].join("segment_000002.seg").exists());
        for directory in authority.iter().chain(std::iter::once(&obligations)) {
            assert!(SegmentChainWriter::inspect_locked(directory).is_err());
            assert!(SegmentChainWriter::open(directory, 1024).is_err());
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|extension| extension == "seg") {
                    let file = std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(path)
                        .unwrap();
                    assert!(matches!(
                        file.try_lock(),
                        Err(std::fs::TryLockError::WouldBlock)
                    ));
                }
            }
        }
        journal
            .lease(
                "after-recovery",
                ObligationKind::ObSeal,
                RegionKind::ObjectStore,
                100,
            )
            .unwrap()
            .committed(101, "sealed")
            .unwrap();
        drop(journal);
        drop(writers);
        let current = inspect_recovery(&authority, &obligations).unwrap();
        assert!(current.verify_clearance(&receipt).is_err());
    }

    #[test]
    fn stale_exclusive_recovery_leaves_gate_and_chain_inventory_unchanged() {
        use crate::degradation::{DegradationState, DurableDegradationGate};

        let (root, authority, obligations) = fixture();
        let old = inspect_recovery(&authority, &obligations)
            .unwrap()
            .clearance()
            .clone();
        let mut journal = DurableObligationRegistry::open_segmented(&obligations, 1024).unwrap();
        journal
            .lease(
                "new-history",
                ObligationKind::ObPost,
                RegionKind::FinanceBridge,
                100,
            )
            .unwrap()
            .aborted(101, "confirmed refusal")
            .unwrap();
        drop(journal);
        let expected = inspect_recovery(&authority, &obligations)
            .unwrap()
            .clearance()
            .clone();
        let mut gate = DurableDegradationGate::create(&root.join("gate"), "node-a", 4096).unwrap();
        gate.require_audit("writer escalated").unwrap();
        let gate_head = gate.head_hash().unwrap();
        let prepared = prepare_recovery(&authority, &obligations, 1024).unwrap();
        assert!(gate.recover(&prepared, &old).is_err());
        assert_eq!(gate.head_hash().unwrap(), gate_head);
        assert_eq!(gate.state(), DegradationState::ReadOnlyAuditRequired);
        drop(prepared);
        assert_eq!(
            inspect_recovery(&authority, &obligations)
                .unwrap()
                .clearance(),
            &expected
        );
    }

    #[test]
    fn no_authority_node_recovers_against_its_complete_obligation_inventory() {
        let (_, _, obligations) = fixture();
        let receipt = inspect_recovery(&[], &obligations)
            .unwrap()
            .clearance()
            .clone();
        assert!(!receipt.segment_heads().is_empty());
        assert!(
            receipt
                .segment_heads()
                .iter()
                .all(|head| head.segment_id.starts_with("obligations/"))
        );
        let prepared = prepare_recovery(&[], &obligations, 1024).unwrap();
        prepared.verify_clearance(&receipt).unwrap();
        let (writers, registry) = prepared.into_runtime_stores();
        assert!(writers.is_empty());
        assert!(registry.registry().open_obligations().is_empty());
    }

    #[test]
    fn omitted_added_or_changed_inventory_and_head_refuse_stale_receipt() {
        let (_, authority, obligations) = fixture();
        let receipt = inspect_recovery(&authority, &obligations)
            .unwrap()
            .clearance()
            .clone();
        let missing = inspect_recovery(&authority[..1], &obligations).unwrap();
        assert!(missing.verify_clearance(&receipt).is_err());
        drop(missing);
        let mut journal = DurableObligationRegistry::open_segmented(&obligations, 1024).unwrap();
        journal
            .open_obligation("new", ObligationKind::ObPost, RegionKind::LedgerWriter, 100)
            .unwrap();
        journal.resolve("new", 101, "posted").unwrap();
        drop(journal);
        let changed = inspect_recovery(&authority, &obligations).unwrap();
        assert!(changed.verify_clearance(&receipt).is_err());
        assert_ne!(
            changed.clearance().obligation_head(),
            receipt.obligation_head()
        );
    }

    #[test]
    fn unresolved_torn_or_duplicate_inputs_emit_nothing() {
        let (root, authority, obligations) = fixture();
        assert!(
            inspect_recovery(&[authority[0].clone(), authority[0].clone()], &obligations).is_err()
        );
        assert!(inspect_recovery(std::slice::from_ref(&obligations), &obligations).is_err());
        let duplicate_cell = root.join("duplicate-obligation-cell");
        DurableObligationRegistry::create_segmented(&duplicate_cell, "CELL-AUTHORITY(0)", 1024)
            .unwrap();
        assert!(matches!(
            inspect_recovery(&authority, &duplicate_cell),
            Err(RecoveryError::Inventory { .. })
        ));
        let mut journal = DurableObligationRegistry::open_segmented(&obligations, 1024).unwrap();
        journal
            .open_obligation(
                "pending",
                ObligationKind::ObLab,
                RegionKind::LedgerWriter,
                100,
            )
            .unwrap();
        drop(journal);
        let output = root.join("refused.clrn");
        assert!(matches!(
            emit_recovery_clearance(&authority, &obligations, &output),
            Err(RecoveryError::UnresolvedObligations { .. })
        ));
        assert!(!output.exists());
        assert!(!root.join("refused.clrn.partial").exists());
        let mut journal = DurableObligationRegistry::open_segmented(&obligations, 1024).unwrap();
        journal.abort("pending", 101, "cancelled").unwrap();
        drop(journal);
        let first = authority[0].join("segment_000001.seg");
        let mut damaged = fs::read(&first).unwrap();
        damaged.extend_from_slice(&[8, 0]);
        fs::write(&first, &damaged).unwrap();
        assert!(emit_recovery_clearance(&authority, &obligations, &output).is_err());
        assert_eq!(fs::read(&first).unwrap(), damaged);
        assert!(!output.exists());
    }

    #[test]
    fn output_inside_chain_or_existing_partial_is_refused_without_changes() {
        let (root, authority, obligations) = fixture();
        let audit = inspect_recovery(&authority, &obligations).unwrap();
        assert!(audit.publish(&authority[0].join("receipt.clrn")).is_err());
        assert!(!authority[0].join("receipt.clrn").exists());
        let output = root.join("existing.clrn");
        let partial = root.join("existing.clrn.partial");
        fs::write(&partial, b"retained evidence").unwrap();
        assert!(audit.publish(&output).is_err());
        assert_eq!(fs::read(&partial).unwrap(), b"retained evidence");
        assert!(!output.exists());
        #[cfg(unix)]
        {
            let alias = root.join("authority-alias");
            std::os::unix::fs::symlink(&authority[0], &alias).unwrap();
            assert!(audit.publish(&alias.join("receipt.clrn")).is_err());
            assert!(!authority[0].join("receipt.clrn").exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn partial_creation_and_publication_stay_with_the_pinned_parent() {
        use std::ffi::OsStr;
        use std::os::unix::fs::{PermissionsExt as _, symlink};

        let (root, authority, _) = fixture();
        let original = root.join("receipts");
        let moved = root.join("moved-receipts");
        fs::create_dir(&original).unwrap();
        let parent = fs::File::open(&original).unwrap();
        fs::rename(&original, &moved).unwrap();
        symlink(&authority[0], &original).unwrap();

        let partial = OsStr::new("recovery.clrn.partial");
        let name = OsStr::new("recovery.clrn");
        let mut file = create_partial_at(&parent, partial).unwrap();
        file.write_all(b"pinned receipt").unwrap();
        file.sync_all().unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert!(create_partial_at(&parent, partial).is_err());
        publish_partial_at(&parent, partial, name).unwrap();
        assert_eq!(fs::read(moved.join(name)).unwrap(), b"pinned receipt");
        assert!(!authority[0].join(partial).exists());
        assert!(!authority[0].join(name).exists());
    }

    #[test]
    fn unresolved_authority_reservation_refuses_even_when_obligation_journal_is_quiescent() {
        use fmine_core::anchor::{FMT_ANCHOR_V1, LedgerAnchor};
        use fmine_ledger::batch::{DeltaBatch, DeltaKind, DeltaOp, FMT_LEDGER_V1};

        let (root, authority, obligations) = fixture();
        let mut writer = SegmentChainWriter::open(&authority[0], 1024).unwrap();
        let snapshot = writer.snapshot().unwrap();
        let batch = DeltaBatch {
            format_version: FMT_LEDGER_V1,
            cell_id: snapshot.cell_id.clone(),
            epoch: 1,
            seq: snapshot.committed_count,
            prev_hash: snapshot.head_hash,
            anchor: LedgerAnchor {
                format_version: FMT_ANCHOR_V1,
                cell_id: snapshot.cell_id.clone(),
                ledger_epoch: 1,
                commit_sequence: snapshot.committed_count,
                adapter_registry_epoch: 1,
                schema_epoch: 1,
                policy_epoch: 1,
                privacy_epoch: 1,
                residency_epoch: 1,
                state_root: snapshot.head_hash,
            },
            deltas: vec![DeltaOp::new(
                "legacy-reservation",
                DeltaKind::ReserveObligation,
                Vec::new(),
            )],
            witnesses: Vec::new(),
            cross_cell_refs: Vec::new(),
        };
        writer.append(&batch).unwrap();
        drop(writer);
        let output = root.join("authority-refused.clrn");
        let error = emit_recovery_clearance(&authority, &obligations, &output).unwrap_err();
        assert!(
            matches!(error, RecoveryError::UnresolvedAuthorityObligations { cell_id, obligation_ids }
            if cell_id == snapshot.cell_id && obligation_ids == vec!["legacy-reservation"])
        );
        assert!(!output.exists());
        assert!(!root.join("authority-refused.clrn.partial").exists());
    }
}
