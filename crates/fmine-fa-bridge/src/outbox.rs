//! Durable staging for signed FA-mode Originals and their reviewed plans (BD-216).
//! Determinism: Exact

use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use fmine_core::codec::CodecError;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_core::outbox::{
    FaOutboxIntent, MAX_FA_OUTBOX_BYTES, signed_fa_outbox_bytes, split_signed_fa_outbox,
};
use fmine_registry::books::BookRow;
use fmine_runtime::region::{Cx, FinanceBridgeRegion, Region, RegionKind};

use crate::client::{
    CommitReceipt, DryRunPlan, EntryReadback, ExternalPostIntent, FaClientError, FaDaemon,
    MAX_REPLY_BYTES, external_slot_period,
};

#[derive(Debug)]
pub enum OutboxError {
    Io(io::Error),
    Frame(CodecError),
    Intent(FaClientError),
    InvalidPath,
    Busy,
    Signature,
    Conflict,
}

impl fmt::Display for OutboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "outbox I/O: {error}"),
            Self::Frame(error) => write!(f, "outbox frame: {error}"),
            Self::Intent(error) => write!(f, "outbox intent: {error}"),
            Self::InvalidPath => {
                f.write_str("outbox requires a finance region and trusted local directory")
            }
            Self::Busy => f.write_str("outbox slot is locked; retry the same key"),
            Self::Signature => f.write_str("outbox record signature is absent or invalid"),
            Self::Conflict => f.write_str("outbox slot contains conflicting or oversized bytes"),
        }
    }
}

impl std::error::Error for OutboxError {}

/// Stage an exact Original in an existing operator-controlled Unix directory.
/// An exact retry completes a matching prefix or syncs the existing record.
pub fn stage_original(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    directory: &Path,
    book: &BookRow,
    draft: &ExternalPostIntent,
    signer: &SigningKey,
) -> Result<PathBuf, OutboxError> {
    let intent = draft.outbox_frame(book).map_err(OutboxError::Intent)?;
    let path = slot(cx, directory, &intent_name(intent.key))?;
    let frame = intent.encode().map_err(OutboxError::Frame)?;
    let signature = signer.sign(&frame).to_bytes();
    let bytes = signed_fa_outbox_bytes(&signature, &frame);
    append_record(directory, &path, &bytes, MAX_FA_OUTBOX_BYTES)?;
    Ok(path)
}

/// Reload a signed Original using the caller's independently trusted verification key.
pub fn load_original(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    directory: &Path,
    book: &BookRow,
    key: &str,
    trusted: &VerifyingKey,
) -> Result<ExternalPostIntent, OutboxError> {
    external_slot_period(book, key).map_err(OutboxError::Intent)?;
    let path = slot(cx, directory, &intent_name(key))?;
    let bytes = read_record(&path, MAX_FA_OUTBOX_BYTES)?;
    let (signature, frame) = split_signed_fa_outbox(&bytes).ok_or(OutboxError::Signature)?;
    trusted
        .verify_strict(frame, &Signature::from_bytes(signature))
        .map_err(|_| OutboxError::Signature)?;
    let record = FaOutboxIntent::decode(frame).map_err(OutboxError::Frame)?;
    ExternalPostIntent::from_outbox_frame(book, key, record).map_err(OutboxError::Intent)
}

/// Retain the exact reviewed response beside its signed Original before submission.
/// A newly reviewed plan gets its own checkpoint path under the same idempotency key.
pub fn stage_reviewed_plan(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    directory: &Path,
    book: &BookRow,
    key: &str,
    trusted: &VerifyingKey,
    plan: &DryRunPlan,
    approved_checkpoint: Digest32,
) -> Result<PathBuf, OutboxError> {
    let draft = load_original(cx, directory, book, key, trusted)?;
    let response = plan.response_bytes();
    draft
        .restore_plan(book, response, approved_checkpoint)
        .map_err(OutboxError::Intent)?;
    let path = slot(cx, directory, &plan_name(key, approved_checkpoint))?;
    append_record(directory, &path, response, MAX_REPLY_BYTES)?;
    Ok(path)
}

/// Restore a signed Original and its reviewed response without invoking FA.
/// The approval must come from trusted review state, independently of the outbox files.
pub fn load_reviewed_plan(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    directory: &Path,
    book: &BookRow,
    key: &str,
    trusted: &VerifyingKey,
    approved_checkpoint: Digest32,
) -> Result<(ExternalPostIntent, DryRunPlan), OutboxError> {
    let draft = load_original(cx, directory, book, key, trusted)?;
    let path = slot(cx, directory, &plan_name(key, approved_checkpoint))?;
    let response = read_record(&path, MAX_REPLY_BYTES)?;
    let plan = draft
        .restore_plan(book, &response, approved_checkpoint)
        .map_err(OutboxError::Intent)?;
    Ok((draft, plan))
}

/// A same-key replay either observes the proposal already on the trunk or verifies a commit receipt.
#[derive(Debug, PartialEq, Eq)]
pub enum ReplayOutcome {
    /// The matching entry is present. This observation does not identify what published it.
    Existing(EntryReadback),
    /// FA acknowledged the exact reviewed submission, possibly as a native idempotent replay.
    Submitted(CommitReceipt),
}

/// Recover a signed Original, then reconcile it with FA before an explicit replay.
/// `approved_checkpoint` is an independently trusted approval for the exact retained bytes.
/// An absent entry leads to at most one exact submission. FA checks current authority and
/// plan freshness. Readback refusal or uncertainty aborts the attempt without a write.
pub fn replay_reviewed_plan(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    directory: &Path,
    book: &BookRow,
    key: &str,
    trusted: &VerifyingKey,
    approved_checkpoint: Digest32,
    daemon: &FaDaemon<'_>,
) -> Result<ReplayOutcome, OutboxError> {
    let (draft, plan) = load_reviewed_plan(cx, directory, book, key, trusted, approved_checkpoint)?;
    let observation = draft
        .read_back_via(cx, daemon, book, &plan)
        .map_err(OutboxError::Intent)?;
    if observation.entry.is_some() {
        return Ok(ReplayOutcome::Existing(observation));
    }
    draft
        .commit_reviewed_via(cx, daemon, book, &plan, approved_checkpoint)
        .map(ReplayOutcome::Submitted)
        .map_err(OutboxError::Intent)
}

/// One independently approved checkpoint for an Original's existing idempotency key.
#[derive(Debug, Clone, Copy)]
pub struct ReviewedReplay<'a> {
    pub key: &'a str,
    pub approved_checkpoint: Digest32,
}

/// Failed position and all confirmed outcomes before it, in caller order.
#[derive(Debug)]
pub struct ReplayBatchFailure {
    pub failed_at: usize,
    pub completed: Vec<ReplayOutcome>,
    pub error: OutboxError,
}

impl fmt::Display for ReplayBatchFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "outbox replay item {} failed after {} confirmed outcomes: {}",
            self.failed_at,
            self.completed.len(),
            self.error
        )
    }
}

impl std::error::Error for ReplayBatchFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// Replay explicit approvals for one book in the order supplied by the caller.
/// A duplicate or foreign key refuses before the first attempt. A later failure
/// stops the pass and returns the confirmed prefix. An unconfirmed submission
/// can be reconciled on the next pass using the same key and checkpoint.
pub fn replay_reviewed_batch(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    directory: &Path,
    book: &BookRow,
    trusted: &VerifyingKey,
    daemon: &FaDaemon<'_>,
    approvals: &[ReviewedReplay<'_>],
) -> Result<Vec<ReplayOutcome>, ReplayBatchFailure> {
    let mut keys = BTreeSet::new();
    for (failed_at, approval) in approvals.iter().enumerate() {
        let validation = external_slot_period(book, approval.key).and_then(|_| {
            keys.insert(approval.key)
                .then_some(())
                .ok_or(FaClientError::InvalidInput(
                    "reviewed replay batch repeats an idempotency key",
                ))
        });
        if let Err(error) = validation {
            return Err(ReplayBatchFailure {
                failed_at,
                completed: Vec::new(),
                error: OutboxError::Intent(error),
            });
        }
    }

    let mut completed = Vec::with_capacity(approvals.len());
    for approval in approvals {
        match replay_reviewed_plan(
            cx,
            directory,
            book,
            approval.key,
            trusted,
            approval.approved_checkpoint,
            daemon,
        ) {
            Ok(outcome) => completed.push(outcome),
            Err(error) => {
                return Err(ReplayBatchFailure {
                    failed_at: completed.len(),
                    completed,
                    error,
                });
            }
        }
    }
    Ok(completed)
}

fn intent_name(key: &str) -> String {
    format!("{}.fmout", blake3_hash(key.as_bytes()))
}

fn plan_name(key: &str, checkpoint: Digest32) -> String {
    format!("{}.{checkpoint}.fmplan", blake3_hash(key.as_bytes()))
}

// DESIGN (BD-216): a child forked before exec can keep the open file description alive.
// Release its advisory lock explicitly when this read or append ends.
struct LockedRecord(File);

impl LockedRecord {
    fn acquire(file: File, exclusive: bool) -> Result<Self, OutboxError> {
        if exclusive {
            file.try_lock()
        } else {
            file.try_lock_shared()
        }
        .map_err(lock_error)?;
        Ok(Self(file))
    }
}

impl Drop for LockedRecord {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn append_record(
    directory: &Path,
    path: &Path,
    bytes: &[u8],
    limit: usize,
) -> Result<(), OutboxError> {
    if bytes.len() > limit {
        return Err(OutboxError::Conflict);
    }
    let mut options = OpenOptions::new();
    options.read(true).append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(OutboxError::Io)?;
    let mut record = LockedRecord::acquire(file, true)?;
    let current = bounded_read(&record.0, limit)?;
    let suffix = bytes
        .strip_prefix(current.as_slice())
        .ok_or(OutboxError::Conflict)?;
    record
        .0
        .write_all(suffix)
        .and_then(|()| record.0.sync_all())
        .map_err(OutboxError::Io)?;
    File::open(directory)
        .and_then(|dir| dir.sync_all())
        .map_err(OutboxError::Io)?;
    Ok(())
}

fn read_record(path: &Path, limit: usize) -> Result<Vec<u8>, OutboxError> {
    let file = File::open(path).map_err(OutboxError::Io)?;
    let record = LockedRecord::acquire(file, false)?;
    bounded_read(&record.0, limit)
}

fn slot(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    directory: &Path,
    name: &str,
) -> Result<PathBuf, OutboxError> {
    if !cfg!(unix) {
        return Err(OutboxError::Io(io::ErrorKind::Unsupported.into()));
    }
    if cx.region() != RegionKind::FinanceBridge
        || !directory.is_absolute()
        || !fs::symlink_metadata(directory)
            .map_err(OutboxError::Io)?
            .is_dir()
    {
        return Err(OutboxError::InvalidPath);
    }
    let path = directory.join(name);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if !metadata.is_file() => return Err(OutboxError::InvalidPath),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(OutboxError::Io(error)),
    }
    Ok(path)
}

fn lock_error(error: TryLockError) -> OutboxError {
    match error {
        TryLockError::WouldBlock => OutboxError::Busy,
        TryLockError::Error(error) => OutboxError::Io(error),
    }
}

fn bounded_read(file: &File, limit: usize) -> Result<Vec<u8>, OutboxError> {
    let metadata = file.metadata().map_err(OutboxError::Io)?;
    if !metadata.is_file() {
        return Err(OutboxError::InvalidPath);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if metadata.nlink() != 1 {
            return Err(OutboxError::InvalidPath);
        }
    }
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(OutboxError::Io)?;
    if bytes.len() > limit {
        return Err(OutboxError::Conflict);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn record_locks_end_with_the_guard_even_when_a_descriptor_is_inherited() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("fmine-record-lock-{}-{nonce}", std::process::id()));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_file(&self.0);
            }
        }
        File::create_new(&path).unwrap();
        let _cleanup = Cleanup(path.clone());

        for exclusive in [false, true] {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            let record = LockedRecord::acquire(file, exclusive).unwrap();
            // DESIGN (BD-216): a clone and a forked child both share the original file description.
            let inherited = record.0.try_clone().unwrap();
            let competitor = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap();
            assert!(matches!(
                competitor.try_lock(),
                Err(TryLockError::WouldBlock)
            ));
            drop(record);
            competitor.try_lock().unwrap();
            competitor.unlock().unwrap();
            drop(inherited);
        }
    }

    #[cfg(unix)]
    #[test]
    fn append_record_rejects_oversized_payload_without_creating_or_poisoning_slot() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("fmine-outbox-limit-{}-{nonce}", std::process::id()));
        struct CleanupDir(PathBuf);
        impl Drop for CleanupDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        fs::create_dir(&dir).unwrap();
        let _cleanup = CleanupDir(dir.clone());
        let fresh = dir.join("fresh.fmout");
        assert!(matches!(
            append_record(&dir, &fresh, &[1, 2, 3, 4, 5], 4),
            Err(OutboxError::Conflict)
        ));
        assert!(!fresh.exists(), "oversized payload must not create slot");
        let existing = dir.join("existing.fmout");
        append_record(&dir, &existing, &[1, 2], 4).unwrap();
        assert!(matches!(
            append_record(&dir, &existing, &[1, 2, 3, 4, 5], 4),
            Err(OutboxError::Conflict)
        ));
        assert_eq!(fs::read(&existing).unwrap(), vec![1, 2]);
    }
}
