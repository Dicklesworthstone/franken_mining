//! Bounded, directory-locked chains of unchanged `FMT-SEG-1` files.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};

use fmine_core::hash::{Digest32, blake3_hash};

use super::{
    FMT_SEG_V1, LockedFile, MAX_SEGMENT_BYTES, SegmentFooter, SegmentHeader, SegmentState,
    SegmentWriter, inspect_segment_bytes, read_bounded, sync_parent_dir,
};
use crate::batch::{DeltaBatch, GENESIS_PREV_HASH, LedgerError, Witness};
use crate::cell::AdmitOutcome;
use crate::l0::{CellSnapshot, L0Error, L0Ledger};

/// Default physical bound, including the header, every length prefix, and the sealed footer.
pub const DEFAULT_CHAIN_SEGMENT_BYTES: u64 = 16 * 1024 * 1024;

const LOCK_FILE: &str = ".chain.lock";
// u32 length + FMNE/tag/version/CRC + four u64s + two digests + u32 peak count.
const FOOTER_FIXED_FRAMED_BYTES: u64 = 4 + 14 + 4 * 8 + 2 * 32 + 4;

/// Exact bytes and structural head of one successfully verified file, in chain order.
/// The BLAKE3 root is for external recovery receipts; the unchanged v1 header links SHA-256 heads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedSegment {
    pub file_name: String,
    pub blake3_root: Digest32,
    pub first_seq: u64,
    pub record_count: u64,
    pub head_hash: Digest32,
    pub sealed: bool,
}

/// Read-only replay of the entire contiguous chain, including its global semantic state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentChainInspection {
    pub snapshot: CellSnapshot,
    pub segments: Vec<VerifiedSegment>,
}

/// Verified read view that keeps the directory shared-locked until dropped.
/// Hold every participating chain's guard while comparing or publishing a recovery inventory.
#[derive(Debug)]
pub struct SegmentChainReadGuard {
    inspection: SegmentChainInspection,
    ledger: L0Ledger,
    _segment_locks: Vec<LockedFile>,
    _directory_lock: LockedFile,
}

impl SegmentChainReadGuard {
    #[must_use]
    pub const fn inspection(&self) -> &SegmentChainInspection {
        &self.inspection
    }

    /// Verified history, retained under the same locks as the physical inventory.
    #[must_use]
    pub const fn ledger(&self) -> &L0Ledger {
        &self.ledger
    }
}

/// A verified chain reserved for writing, without any recovery mutation yet.
///
/// Unlike a shared inspection, this guard can become a writer without releasing the directory
/// lock. Acquire every participating guard and validate the complete inventory before resuming
/// any of them. Dropping an unused guard leaves even a sealed tail byte-for-byte unchanged.
#[derive(Debug)]
pub struct SegmentChainResumeGuard {
    inspection: SegmentChainInspection,
    scanned: ScannedChain,
    directory: PathBuf,
    max_segment_bytes: u64,
    _directory_lock: LockedFile,
}

impl SegmentChainResumeGuard {
    #[must_use]
    pub const fn inspection(&self) -> &SegmentChainInspection {
        &self.inspection
    }

    #[must_use]
    pub const fn ledger(&self) -> &L0Ledger {
        &self.scanned.ledger
    }

    /// The chain directory reserved by this guard, for deployment-specific role validation.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// Resume under the already-held exclusive lock, creating a successor only if required.
    pub fn resume(self) -> Result<SegmentChainWriter, L0Error> {
        let mut writer = self.resume_without_mutation();
        if let Some(footer) = &writer.pending_footer {
            let next_seq = writer.ledger.committed_count(&writer.cell_id)?;
            let header = successor_header(&writer.cell_id, next_seq, footer);
            let header_bytes = framed_header_bytes(&header)?;
            require_capacity(header_bytes, 0, writer.max_segment_bytes)?;
            let segment_count = next_index(writer.segment_count)?;
            writer.writer = Some(create_segment(&writer.directory, segment_count, &header)?);
            writer.pending_footer = None;
            writer.segment_count = segment_count;
            writer.active_segment_bytes = header_bytes;
        }
        Ok(writer)
    }

    /// Become a writer without I/O, allocation, or releasing any verified file or directory lock.
    /// A sealed tail remains sealed; only a subsequently admitted append creates its successor.
    /// This infallible handoff lets recovery persist its clearance decision before taking writers.
    #[must_use]
    pub fn resume_without_mutation(self) -> SegmentChainWriter {
        let Self {
            scanned,
            directory,
            max_segment_bytes,
            _directory_lock,
            ..
        } = self;
        SegmentChainWriter {
            writer: scanned.writer,
            pending_footer: scanned.tail_footer,
            ledger: scanned.ledger,
            directory,
            cell_id: scanned.cell_id,
            segment_count: scanned.segments.len(),
            active_segment_bytes: scanned.tail_bytes,
            max_segment_bytes,
            failed_commit: false,
            _segment_locks: scanned.segment_locks,
            _directory_lock,
        }
    }
}

/// A semantic writer that rotates bounded files without discarding its L0 index.
///
/// Files are named `segment_000001.seg`, `segment_000002.seg`, and so on. A separate
/// `.chain.lock` stays exclusively locked across every seal and successor creation.
/// Opening replays from genesis and never truncates or repairs damaged evidence. A clean
/// sealed tail can be resumed, including a crash between syncing a footer and creating its
/// successor. An uncertain storage failure poisons this handle until it is dropped and reopened.
///
/// Like `SemanticSegmentWriter`, this performs receiver-style semantic admission; the embedding
/// authority authenticates its lease and supplies any additional application law. All tools that
/// mutate a chain must honor its directory lock; standalone segment repair must run offline.
#[derive(Debug)]
pub struct SegmentChainWriter {
    writer: Option<SegmentWriter>,
    /// A verified sealed tail whose successor has not been created yet.
    pending_footer: Option<SegmentFooter>,
    ledger: L0Ledger,
    directory: PathBuf,
    cell_id: String,
    segment_count: usize,
    active_segment_bytes: u64,
    max_segment_bytes: u64,
    failed_commit: bool,
    // Fields drop in declaration order: release every file before the directory lock.
    _segment_locks: Vec<LockedFile>,
    _directory_lock: LockedFile,
}

impl SegmentChainWriter {
    /// Create a new directory and genesis file. Existing directories and files are never reused.
    pub fn create(
        directory: &Path,
        cell_id: impl Into<String>,
        max_segment_bytes: u64,
    ) -> Result<Self, L0Error> {
        validate_bound(max_segment_bytes)?;
        let cell_id = cell_id.into();
        let mut ledger = L0Ledger::new();
        ledger.create_cell(&cell_id, "segment-chain-replay")?;
        let header = SegmentHeader {
            format_version: FMT_SEG_V1,
            cell_id: cell_id.clone(),
            first_seq: 0,
            prev_segment_head: GENESIS_PREV_HASH,
            prev_mmr_peaks: Vec::new(),
        };
        let header_bytes = framed_header_bytes(&header)?;
        require_capacity(header_bytes, 0, max_segment_bytes)?;
        fs::create_dir(directory).map_err(|err| io_error("create_chain", directory, err))?;
        sync_parent_dir(directory)?;
        let lock_path = directory.join(LOCK_FILE);
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let raw = options
            .open(&lock_path)
            .map_err(|err| io_error("create_chain_lock", &lock_path, err))?;
        let directory_lock = LockedFile::acquire(raw, true)?;
        sync_parent_dir(&lock_path)?;
        let writer = create_segment(directory, 1, &header)?;
        Ok(Self {
            writer: Some(writer),
            pending_footer: None,
            ledger,
            directory: directory.to_path_buf(),
            cell_id,
            segment_count: 1,
            active_segment_bytes: header_bytes,
            max_segment_bytes,
            failed_commit: false,
            _segment_locks: Vec::new(),
            _directory_lock: directory_lock,
        })
    }

    /// Replay and resume an existing chain under its exclusive directory lock.
    pub fn open(directory: &Path, max_segment_bytes: u64) -> Result<Self, L0Error> {
        Self::open_validated(directory, max_segment_bytes, |_| Ok(()))
    }

    /// Run the embedding authority's replay check before any recovery mutation.
    ///
    /// The callback runs after physical and semantic verification, under the same directory lock
    /// as the returned writer, and before creating a successor for a clean sealed tail. A refusal
    /// therefore leaves even a crash-at-rotation journal byte-for-byte unchanged.
    pub fn open_validated<F>(
        directory: &Path,
        max_segment_bytes: u64,
        validate: F,
    ) -> Result<Self, L0Error>
    where
        F: FnOnce(&CellSnapshot) -> Result<(), L0Error>,
    {
        let prepared = Self::prepare_resume(directory, max_segment_bytes)?;
        validate(&prepared.inspection.snapshot)?;
        prepared.resume()
    }

    /// Verify and exclusively reserve a chain without creating files or appending records.
    pub fn prepare_resume(
        directory: &Path,
        max_segment_bytes: u64,
    ) -> Result<SegmentChainResumeGuard, L0Error> {
        validate_bound(max_segment_bytes)?;
        let directory_lock = lock_directory(directory, true)?;
        let scanned = scan_chain(directory, max_segment_bytes, true)?;
        let snapshot = scanned.ledger.as_of_seq(
            &scanned.cell_id,
            scanned.ledger.committed_count(&scanned.cell_id)?,
        )?;
        Ok(SegmentChainResumeGuard {
            inspection: SegmentChainInspection {
                snapshot,
                segments: scanned.segments.clone(),
            },
            scanned,
            directory: directory.to_path_buf(),
            max_segment_bytes,
            _directory_lock: directory_lock,
        })
    }

    /// Verify without creating a successor or changing any bytes. Refuses a live exclusive writer.
    pub fn inspect(directory: &Path) -> Result<SegmentChainInspection, L0Error> {
        Ok(Self::inspect_locked(directory)?.inspection)
    }

    /// Verify while retaining the shared directory lock for a multi-chain inspection transaction.
    pub fn inspect_locked(directory: &Path) -> Result<SegmentChainReadGuard, L0Error> {
        let directory_lock = lock_directory(directory, false)?;
        let scanned = scan_chain(directory, MAX_SEGMENT_BYTES, false)?;
        let inspection = SegmentChainInspection {
            snapshot: scanned.ledger.as_of_seq(
                &scanned.cell_id,
                scanned.ledger.committed_count(&scanned.cell_id)?,
            )?,
            segments: scanned.segments,
        };
        Ok(SegmentChainReadGuard {
            inspection,
            ledger: scanned.ledger,
            _segment_locks: scanned.segment_locks,
            _directory_lock: directory_lock,
        })
    }

    #[must_use]
    pub const fn ledger(&self) -> &L0Ledger {
        &self.ledger
    }

    #[must_use]
    pub fn cell_id(&self) -> &str {
        &self.cell_id
    }

    pub fn snapshot(&self) -> Result<CellSnapshot, L0Error> {
        self.ledger
            .as_of_seq(&self.cell_id, self.ledger.committed_count(&self.cell_id)?)
    }

    pub fn key_witness(&self, key: &str) -> Result<Witness, L0Error> {
        self.ledger.key_witness(&self.cell_id, key)
    }

    pub fn head_hash(&self) -> Result<Digest32, L0Error> {
        self.ledger.head_hash(&self.cell_id)
    }

    #[must_use]
    pub const fn segment_count(&self) -> usize {
        self.segment_count
    }

    #[must_use]
    pub fn active_segment_path(&self) -> PathBuf {
        self.directory.join(segment_name(self.segment_count))
    }

    #[must_use]
    pub const fn active_segment_bytes(&self) -> u64 {
        self.active_segment_bytes
    }

    #[must_use]
    pub const fn max_segment_bytes(&self) -> u64 {
        self.max_segment_bytes
    }

    pub fn append(&mut self, batch: &DeltaBatch) -> Result<Digest32, L0Error> {
        self.append_with_law(batch, |_, _| Ok(()))
    }

    /// Check semantics, the caller's law, and capacity before sealing or appending any file.
    pub fn append_with_law<F>(&mut self, batch: &DeltaBatch, check: F) -> Result<Digest32, L0Error>
    where
        F: FnOnce(&L0Ledger, &DeltaBatch) -> Result<(), String>,
    {
        self.check_commit_state()?;
        self.ledger.check_replica(batch)?;
        check(&self.ledger, batch).map_err(|detail| L0Error::ConservationViolation {
            cell_id: batch.cell_id.clone(),
            detail,
        })?;
        let batch_bytes = batch.to_bytes()?.len() as u64 + 4;
        let next_header = if let Some(footer) = &self.pending_footer {
            let next_seq = self.ledger.committed_count(&self.cell_id)?;
            if batch.cell_id != self.cell_id
                || batch.seq != next_seq
                || batch.prev_hash != footer.head_hash
                || batch.epoch < footer.last_epoch
            {
                return Err(chain_error("batch does not continue the sealed segment head").into());
            }
            next_seq
                .checked_add(1)
                .ok_or_else(|| chain_error("sequence overflow"))?;
            Some(successor_header(&self.cell_id, next_seq, footer))
        } else {
            let writer = self.active_writer()?;
            if batch.cell_id != writer.header.cell_id
                || batch.seq != writer.next_seq
                || batch.prev_hash != writer.head_hash
                || batch.epoch < writer.last_epoch
            {
                return Err(chain_error("batch does not continue the active segment head").into());
            }
            writer
                .next_seq
                .checked_add(1)
                .ok_or_else(|| chain_error("sequence overflow"))?;
            let next_count = writer
                .record_count
                .checked_add(1)
                .ok_or_else(|| chain_error("record count overflow"))?;
            if fits(
                self.active_segment_bytes,
                batch_bytes,
                next_count,
                self.max_segment_bytes,
            ) {
                None
            } else {
                Some(SegmentHeader {
                    format_version: FMT_SEG_V1,
                    cell_id: self.cell_id.clone(),
                    first_seq: writer.next_seq,
                    prev_segment_head: writer.head_hash,
                    prev_mmr_peaks: writer
                        .mmr
                        .peaks_at(writer.mmr.len())
                        .map_err(L0Error::from)?,
                })
            }
        };
        if let Some(next_header) = next_header {
            let next_segment = next_index(self.segment_count)?;
            let header_bytes = framed_header_bytes(&next_header)?;
            if !fits(header_bytes, batch_bytes, 1, self.max_segment_bytes) {
                return Err(size_error(format!(
                    "batch needs {} bytes plus a {}-byte header and {}-byte footer; segment bound is {}",
                    batch_bytes, header_bytes, footer_bytes(1), self.max_segment_bytes
                )).into());
            }
            // Check before sealing; create_new still protects against a non-cooperating racer.
            let successor = self.directory.join(segment_name(next_segment));
            match fs::symlink_metadata(&successor) {
                Ok(_) => return Err(chain_error("successor segment path already exists").into()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(io_error("inspect_successor", &successor, err).into()),
            }
            self.failed_commit = true;
            if let Some(old_writer) = self.writer.as_mut() {
                old_writer.seal_in_place()?;
                let old_writer = self
                    .writer
                    .take()
                    .ok_or_else(|| chain_error("missing sealed segment"))?;
                // Move its original locked descriptor; never unlock and reopen audited evidence.
                self._segment_locks.push(old_writer.file);
            }
            self.writer = Some(create_segment(&self.directory, next_segment, &next_header)?);
            self.pending_footer = None;
            self.segment_count = next_segment;
            self.active_segment_bytes = header_bytes;
            // Leave failed_commit set through append: any uncertain rotation or write needs reopen.
        }
        self.failed_commit = true;
        let writer = self
            .writer
            .as_mut()
            .ok_or_else(|| chain_error("missing active segment"))?;
        let digest = writer.append(batch)?;
        match self.ledger.admit_replica(batch.clone())? {
            AdmitOutcome::Committed { batch_digest, .. } if batch_digest == digest => {
                self.active_segment_bytes += batch_bytes;
                self.failed_commit = false;
                Ok(digest)
            }
            _ => Err(
                chain_error("durable append disagrees with preflight semantic admission").into(),
            ),
        }
    }

    fn active_writer(&self) -> Result<&SegmentWriter, L0Error> {
        self.writer
            .as_ref()
            .ok_or_else(|| chain_error("missing active segment").into())
    }

    fn check_commit_state(&self) -> Result<(), L0Error> {
        if self.failed_commit || (self.writer.is_none() == self.pending_footer.is_none()) {
            return Err(LedgerError::Io {
                operation: "resume_after_failed_commit",
                detail: "chain write or rotation had an uncertain outcome; drop this handle and reopen the verified chain".to_string(),
            }.into());
        }
        Ok(())
    }
}

#[derive(Debug)]
struct ScannedChain {
    ledger: L0Ledger,
    cell_id: String,
    segments: Vec<VerifiedSegment>,
    writer: Option<SegmentWriter>,
    tail_footer: Option<SegmentFooter>,
    tail_bytes: u64,
    segment_locks: Vec<LockedFile>,
}

fn scan_chain(directory: &Path, bound: u64, writable_tail: bool) -> Result<ScannedChain, L0Error> {
    let paths = segment_paths(directory)?;
    let mut ledger = L0Ledger::new();
    let mut cell_id = String::new();
    let mut segments = Vec::with_capacity(paths.len());
    let mut expected_seq = 0;
    let mut expected_head = GENESIS_PREV_HASH;
    let mut expected_peaks = Vec::new();
    let mut tail_writer = None;
    let mut tail_footer = None;
    let mut tail_bytes = 0;
    let mut segment_locks = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        let final_segment = index + 1 == paths.len();
        require_regular_file(path)?;
        let raw = OpenOptions::new()
            .read(true)
            .write(writable_tail && final_segment)
            .open(path)
            .map_err(|err| io_error("open_chain_segment", path, err))?;
        let mut file = LockedFile::acquire(raw, writable_tail && final_segment)?;
        let bytes = read_bounded(file.file_mut(), path)?;
        if bytes.len() as u64 > bound {
            return Err(size_error(format!(
                "{} exceeds configured segment bound {bound}",
                path.display()
            ))
            .into());
        }
        let inspected = inspect_segment_bytes(&bytes)?;
        if index == 0 {
            cell_id = inspected.header.cell_id.clone();
            ledger.create_cell(&cell_id, "segment-chain-replay")?;
        }
        if inspected.header.cell_id != cell_id
            || inspected.header.first_seq != expected_seq
            || inspected.header.prev_segment_head != expected_head
            || inspected.header.prev_mmr_peaks != expected_peaks
        {
            return Err(chain_error(format!(
                "{} does not continue the verified cell, sequence, SHA-256 head and MMR peaks",
                path.display()
            ))
            .into());
        }
        let sealed = matches!(inspected.state, SegmentState::Sealed(_));
        match &inspected.state {
            SegmentState::TornTail {
                torn_offset,
                reason,
                ..
            } => {
                return Err(LedgerError::InteriorCorruption {
                    offset: *torn_offset,
                    detail: format!(
                        "{} has a torn tail ({reason}); offline repair is required",
                        path.display()
                    ),
                }
                .into());
            }
            SegmentState::OpenUnsealed if !final_segment => {
                return Err(chain_error(format!(
                    "non-final segment {} is unsealed",
                    path.display()
                ))
                .into());
            }
            SegmentState::Sealed(_) | SegmentState::OpenUnsealed => {}
        }
        let record_count = inspected.batches.len() as u64;
        expected_seq = expected_seq
            .checked_add(record_count)
            .ok_or_else(|| chain_error("sequence overflow"))?;
        // A single global ledger checks obligations, keys, witnesses and epochs across boundaries.
        // Each inspected batch is moved once; the accumulated history is never cloned per segment.
        for (batch, expected_digest) in inspected.batches.into_iter().zip(inspected.batch_digests) {
            ledger.check_replica(&batch)?;
            match ledger.admit_replica(batch)? {
                AdmitOutcome::Committed { batch_digest, .. } if batch_digest == expected_digest => {
                }
                _ => {
                    return Err(
                        chain_error("chain replay was not a committed semantic append").into(),
                    );
                }
            }
        }
        expected_head = inspected.head_hash;
        segments.push(VerifiedSegment {
            file_name: segment_name(index + 1),
            blake3_root: blake3_hash(&bytes),
            first_seq: inspected.header.first_seq,
            record_count,
            head_hash: inspected.head_hash,
            sealed,
        });
        if let SegmentState::Sealed(footer) = inspected.state {
            expected_peaks = footer.mmr_peaks.clone();
            if final_segment {
                tail_footer = Some(footer);
            }
            segment_locks.push(file);
        } else if final_segment && writable_tail {
            require_capacity(bytes.len() as u64, record_count, bound)?;
            file.file_mut()
                .seek(SeekFrom::End(0))
                .map_err(|err| io_error("seek_chain_tail", path, err))?;
            tail_writer = Some(SegmentWriter {
                file,
                header: inspected.header,
                next_seq: expected_seq,
                head_hash: inspected.head_hash,
                last_epoch: inspected.last_epoch,
                record_count,
                mmr: inspected.mmr,
                sealed: false,
                failed_write: false,
            });
        } else {
            segment_locks.push(file);
        }
        if final_segment {
            tail_bytes = bytes.len() as u64;
        }
    }
    Ok(ScannedChain {
        ledger,
        cell_id,
        segments,
        writer: tail_writer,
        tail_footer,
        tail_bytes,
        segment_locks,
    })
}

fn segment_paths(directory: &Path) -> Result<Vec<PathBuf>, LedgerError> {
    let mut ordered = BTreeMap::new();
    let entries =
        fs::read_dir(directory).map_err(|err| io_error("read_chain_directory", directory, err))?;
    for entry in entries {
        let entry = entry.map_err(|err| io_error("read_chain_entry", directory, err))?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| chain_error("non-UTF-8 entry in chain directory"))?;
        if name == LOCK_FILE {
            continue;
        }
        let index = name
            .strip_prefix("segment_")
            .and_then(|value| value.strip_suffix(".seg"))
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|index| *index > 0 && segment_name(*index) == name)
            .ok_or_else(|| chain_error(format!("unexpected chain directory entry '{name}'")))?;
        ordered.insert(index, entry.path());
    }
    if ordered.is_empty() {
        return Err(chain_error("chain has no genesis segment"));
    }
    for (offset, index) in ordered.keys().enumerate() {
        if *index != offset + 1 {
            return Err(chain_error(format!(
                "missing segment {} before segment {index}",
                offset + 1
            )));
        }
    }
    Ok(ordered.into_values().collect())
}

fn lock_directory(directory: &Path, exclusive: bool) -> Result<LockedFile, LedgerError> {
    let metadata = fs::symlink_metadata(directory)
        .map_err(|err| io_error("inspect_chain_directory", directory, err))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(chain_error("chain directory must be a real directory"));
    }
    let lock_path = directory.join(LOCK_FILE);
    require_regular_file(&lock_path)?;
    let raw = OpenOptions::new()
        .read(true)
        .write(exclusive)
        .open(&lock_path)
        .map_err(|err| io_error("open_chain_lock", &lock_path, err))?;
    LockedFile::acquire(raw, exclusive)
}

fn require_regular_file(path: &Path) -> Result<(), LedgerError> {
    let metadata =
        fs::symlink_metadata(path).map_err(|err| io_error("inspect_chain_file", path, err))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(chain_error(format!(
            "{} is not a regular chain file",
            path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if metadata.nlink() != 1 {
            return Err(chain_error(format!(
                "{} must not be hard-linked",
                path.display()
            )));
        }
    }
    Ok(())
}

fn create_segment(
    directory: &Path,
    index: usize,
    header: &SegmentHeader,
) -> Result<SegmentWriter, LedgerError> {
    SegmentWriter::create(
        &directory.join(segment_name(index)),
        header.cell_id.clone(),
        header.first_seq,
        header.prev_segment_head,
        header.prev_mmr_peaks.clone(),
    )
}

fn successor_header(cell_id: &str, next_seq: u64, footer: &SegmentFooter) -> SegmentHeader {
    SegmentHeader {
        format_version: FMT_SEG_V1,
        cell_id: cell_id.to_string(),
        first_seq: next_seq,
        prev_segment_head: footer.head_hash,
        prev_mmr_peaks: footer.mmr_peaks.clone(),
    }
}

fn segment_name(index: usize) -> String {
    format!("segment_{index:06}.seg")
}

fn next_index(index: usize) -> Result<usize, LedgerError> {
    index
        .checked_add(1)
        .ok_or_else(|| chain_error("segment index overflow"))
}

fn framed_header_bytes(header: &SegmentHeader) -> Result<u64, LedgerError> {
    Ok(header.to_bytes()?.len() as u64 + 4)
}

fn footer_bytes(records: u64) -> u64 {
    FOOTER_FIXED_FRAMED_BYTES + u64::from(records.count_ones()) * 32
}

fn fits(existing: u64, batch: u64, records: u64, bound: u64) -> bool {
    existing
        .checked_add(batch)
        .and_then(|size| size.checked_add(footer_bytes(records)))
        .is_some_and(|size| size <= bound)
}

fn require_capacity(bytes: u64, records: u64, bound: u64) -> Result<(), LedgerError> {
    if !fits(bytes, 0, records, bound) {
        return Err(size_error(format!(
            "{bytes} bytes plus its reserved footer exceed segment bound {bound}"
        )));
    }
    Ok(())
}

fn validate_bound(bound: u64) -> Result<(), LedgerError> {
    if bound == 0 || bound > MAX_SEGMENT_BYTES {
        return Err(size_error(format!(
            "segment bound must be in 1..={MAX_SEGMENT_BYTES}, got {bound}"
        )));
    }
    Ok(())
}

fn size_error(detail: impl Into<String>) -> LedgerError {
    LedgerError::InvalidField {
        field: "segment.size",
        detail: detail.into(),
    }
}

fn chain_error(detail: impl Into<String>) -> LedgerError {
    LedgerError::ChainContinuity {
        detail: detail.into(),
    }
}

fn io_error(operation: &'static str, path: &Path, err: std::io::Error) -> LedgerError {
    LedgerError::Io {
        operation,
        detail: format!("{}: {err}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::batch::{DeltaKind, DeltaOp, tests::sample_batch};
    use crate::segment::SegmentReader;

    const BOUND: u64 = 1024;
    const CELL: &str = "CELL-CHAIN(test)";
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    fn scratch(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "fmine-chain-{label}-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn batch(
        cell: &str,
        epoch: u64,
        seq: u64,
        head: Digest32,
        key: &str,
        kind: DeltaKind,
        payload_bytes: usize,
    ) -> DeltaBatch {
        let mut batch = sample_batch(cell, epoch, seq, head);
        batch.deltas = vec![DeltaOp::new(key, kind, vec![b'x'; payload_bytes])];
        batch.witnesses.clear();
        batch.cross_cell_refs.clear();
        batch
    }

    fn next_batch(writer: &SegmentChainWriter, key: &str, kind: DeltaKind) -> DeltaBatch {
        batch(
            writer.cell_id(),
            1,
            writer.ledger().committed_count(writer.cell_id()).unwrap(),
            writer.head_hash().unwrap(),
            key,
            kind,
            192,
        )
    }

    fn populated(label: &str, cell: &str) -> PathBuf {
        let directory = scratch(label);
        let mut writer = SegmentChainWriter::create(&directory, cell, BOUND).unwrap();
        for index in 0..8 {
            let event = next_batch(&writer, &format!("key/{index}"), DeltaKind::Put);
            writer.append(&event).unwrap();
        }
        assert!(writer.segment_count() >= 3);
        directory
    }

    fn directory_bytes(directory: &Path) -> BTreeMap<String, Vec<u8>> {
        fs::read_dir(directory)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (
                    entry.file_name().to_str().unwrap().to_string(),
                    fs::read(entry.path()).unwrap(),
                )
            })
            .collect()
    }

    fn copy_fixture(label: &str, files: &BTreeMap<String, Vec<u8>>) -> PathBuf {
        let directory = scratch(label);
        fs::create_dir(&directory).unwrap();
        for (name, bytes) in files {
            fs::write(directory.join(name), bytes).unwrap();
        }
        directory
    }

    fn sealed_fixture(label: &str) -> PathBuf {
        let directory = populated(label, CELL);
        let mut writer = SegmentChainWriter::open(&directory, BOUND).unwrap();
        writer.writer.take().unwrap().seal().unwrap();
        directory
    }

    fn assert_file_mutators_excluded(directory: &Path) {
        for entry in fs::read_dir(directory).unwrap() {
            let raw = OpenOptions::new()
                .read(true)
                .write(true)
                .open(entry.unwrap().path())
                .unwrap();
            assert!(matches!(
                raw.try_lock(),
                Err(std::fs::TryLockError::WouldBlock)
            ));
        }
        assert!(SegmentChainWriter::open(directory, BOUND).is_err());
        assert!(SegmentChainWriter::inspect(directory).is_err());
    }

    fn assert_refused_unchanged(directory: &Path) {
        let before = directory_bytes(directory);
        assert!(SegmentChainWriter::open(directory, BOUND).is_err());
        assert!(SegmentChainWriter::inspect(directory).is_err());
        assert_eq!(directory_bytes(directory), before);
    }

    #[test]
    fn rotates_replays_and_resolves_obligations_across_at_least_three_segments() {
        let directory = scratch("semantic-replay");
        let mut writer = SegmentChainWriter::create(&directory, CELL, BOUND).unwrap();
        writer
            .append(&next_batch(
                &writer,
                "ob/persist",
                DeltaKind::ReserveObligation,
            ))
            .unwrap();
        for index in 0..9 {
            writer
                .append(&next_batch(
                    &writer,
                    &format!("key/{index}"),
                    DeltaKind::Put,
                ))
                .unwrap();
        }
        assert!(writer.segment_count() >= 3);
        assert!(
            writer
                .ledger()
                .open_obligations(CELL)
                .unwrap()
                .contains("ob/persist")
        );
        let before = writer.snapshot().unwrap();
        let count = writer.segment_count();
        drop(writer);

        let inspected = SegmentChainWriter::inspect(&directory).unwrap();
        assert_eq!(inspected.snapshot, before);
        assert_eq!(inspected.segments.len(), count);
        let mut previous = None;
        for (index, verified) in inspected.segments.iter().enumerate() {
            let path = directory.join(&verified.file_name);
            let bytes = fs::read(&path).unwrap();
            assert!(bytes.len() as u64 <= BOUND);
            assert_eq!(verified.blake3_root, blake3_hash(&bytes));
            let segment = SegmentReader::open(&path).unwrap();
            if let Some(footer) = previous.take() {
                let footer: SegmentFooter = footer;
                assert_eq!(segment.header.prev_segment_head, footer.head_hash);
                assert_eq!(segment.header.prev_mmr_peaks, footer.mmr_peaks);
            }
            if index + 1 < count {
                assert!(verified.sealed);
                if let SegmentState::Sealed(footer) = segment.state {
                    previous = Some(footer);
                } else {
                    panic!("non-final segment is not sealed");
                }
            }
        }
        let mut writer = SegmentChainWriter::open(&directory, BOUND).unwrap();
        assert_eq!(writer.snapshot().unwrap(), before);
        writer
            .append(&next_batch(
                &writer,
                "ob/persist",
                DeltaKind::ResolveObligation,
            ))
            .unwrap();
        writer
            .append(&next_batch(&writer, "key/continued", DeltaKind::Put))
            .unwrap();
        assert!(writer.ledger().open_obligations(CELL).unwrap().is_empty());
        let after = writer.snapshot().unwrap();
        assert_eq!(after.committed_count, before.committed_count + 2);
        drop(writer);
        assert_eq!(
            SegmentChainWriter::inspect(&directory).unwrap().snapshot,
            after
        );
    }

    #[test]
    fn oversize_semantic_and_law_refusals_do_not_rotate_or_mutate() {
        let directory = populated("refusals", CELL);
        let mut writer = SegmentChainWriter::open(&directory, BOUND).unwrap();
        let before = directory_bytes(&directory);
        let snapshot = writer.snapshot().unwrap();
        let mut oversized = next_batch(&writer, "oversized", DeltaKind::Put);
        oversized.deltas = vec![DeltaOp::new(
            "oversized",
            DeltaKind::Put,
            vec![0; BOUND as usize],
        )];
        assert!(writer.append(&oversized).is_err());
        assert_eq!(directory_bytes(&directory), before);
        assert!(
            writer
                .append(&next_batch(&writer, "key/0", DeltaKind::Put))
                .is_err()
        );
        assert_eq!(directory_bytes(&directory), before);
        let valid = next_batch(&writer, "valid", DeltaKind::Put);
        assert!(
            writer
                .append_with_law(&valid, |_, _| Err("application law refused".to_string()))
                .is_err()
        );
        assert_eq!(directory_bytes(&directory), before);
        assert_eq!(writer.snapshot().unwrap(), snapshot);
        writer.append(&valid).unwrap();
        assert!(writer.append(&valid).is_err());
        writer
            .append(&next_batch(&writer, "after-retry", DeltaKind::Put))
            .unwrap();
    }

    #[test]
    fn directory_lock_excludes_writers_and_inspection_across_rotation() {
        let directory = scratch("exclusive-lock");
        let mut writer = SegmentChainWriter::create(&directory, CELL, BOUND).unwrap();
        assert!(SegmentChainWriter::create(&directory, CELL, BOUND).is_err());
        for index in 0..6 {
            writer
                .append(&next_batch(
                    &writer,
                    &format!("key/{index}"),
                    DeltaKind::Put,
                ))
                .unwrap();
            assert!(SegmentChainWriter::open(&directory, BOUND).is_err());
            assert!(SegmentChainWriter::inspect(&directory).is_err());
        }
        assert!(writer.segment_count() >= 3);
        drop(writer);
        SegmentChainWriter::open(&directory, BOUND).unwrap();
    }

    #[test]
    fn retained_inspection_guard_blocks_both_chain_and_standalone_file_mutators() {
        let directory = populated("inspection-locks", CELL);
        let guard = SegmentChainWriter::inspect_locked(&directory).unwrap();
        assert!(SegmentChainWriter::open(&directory, BOUND).is_err());
        for segment in &guard.inspection().segments {
            let raw = OpenOptions::new()
                .read(true)
                .write(true)
                .open(directory.join(&segment.file_name))
                .unwrap();
            assert!(matches!(
                raw.try_lock(),
                Err(std::fs::TryLockError::WouldBlock)
            ));
        }
        let last_path = directory.join(&guard.inspection().segments.last().unwrap().file_name);
        assert!(SegmentWriter::open_append(&last_path).is_err());
        drop(guard);
        SegmentWriter::open_append(&last_path).unwrap();
        SegmentChainWriter::open(&directory, BOUND).unwrap();
    }

    #[test]
    fn missing_reordered_foreign_and_noncanonical_files_refuse_unchanged() {
        let valid = populated("original", CELL);
        let files = directory_bytes(&valid);
        let mut missing = files.clone();
        missing.remove(&segment_name(2));
        assert_refused_unchanged(&copy_fixture("missing", &missing));
        let mut reordered = files.clone();
        reordered.insert(segment_name(1), files[&segment_name(2)].clone());
        reordered.insert(segment_name(2), files[&segment_name(1)].clone());
        assert_refused_unchanged(&copy_fixture("reordered", &reordered));
        let foreign = populated("foreign-origin", "CELL-CHAIN(foreign)");
        let mut wrong_cell = files.clone();
        wrong_cell.insert(
            segment_name(2),
            fs::read(foreign.join(segment_name(2))).unwrap(),
        );
        assert_refused_unchanged(&copy_fixture("wrong-cell", &wrong_cell));
        let mut unexpected = files;
        unexpected.insert("segment_1.seg".to_string(), Vec::new());
        assert_refused_unchanged(&copy_fixture("noncanonical", &unexpected));
    }

    #[test]
    fn corrupted_sealed_segment_and_torn_tail_refuse_without_repair() {
        let valid = populated("tamper-origin", CELL);
        let files = directory_bytes(&valid);
        let mut corrupt = files.clone();
        let first = corrupt.get_mut(&segment_name(1)).unwrap();
        first[40] ^= 1;
        assert_refused_unchanged(&copy_fixture("corrupt-old", &corrupt));
        let last_name = files
            .keys()
            .filter(|name| name.ends_with(".seg"))
            .last()
            .unwrap();
        let mut torn = files.clone();
        torn.get_mut(last_name).unwrap().extend_from_slice(&[12, 0]);
        assert_refused_unchanged(&copy_fixture("torn-tail", &torn));
        let mut old_torn = files.clone();
        let first = old_torn.get_mut(&segment_name(1)).unwrap();
        first.truncate(first.len() - 2);
        assert_refused_unchanged(&copy_fixture("old-torn", &old_torn));
        // A whole verified batch prefix without the footer is still forbidden before a successor.
        let mut unsealed = files;
        let first = unsealed.get_mut(&segment_name(1)).unwrap();
        let inspected = inspect_segment_bytes(first).unwrap();
        let footer = match inspected.state {
            SegmentState::Sealed(footer) => footer,
            _ => panic!("fixture has a sealed first segment"),
        };
        first.truncate(first.len() - footer.to_bytes().unwrap().len() - 4);
        assert_refused_unchanged(&copy_fixture("unsealed-middle", &unsealed));
    }

    #[test]
    fn successor_header_mmr_and_head_must_match_previous_seal() {
        let valid = populated("link-origin", CELL);
        let files = directory_bytes(&valid);
        for mmr in [false, true] {
            let mut changed = files.clone();
            let bytes = changed.get_mut(&segment_name(2)).unwrap();
            let mut inspected = inspect_segment_bytes(bytes).unwrap();
            let header_len = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
            if mmr {
                inspected.header.prev_mmr_peaks[0] = GENESIS_PREV_HASH;
            } else {
                inspected.header.prev_segment_head = fmine_core::hash::sha256(b"wrong predecessor");
            }
            let header = inspected.header.to_bytes().unwrap();
            assert_eq!(header.len(), header_len);
            bytes[4..4 + header_len].copy_from_slice(&header);
            assert_refused_unchanged(&copy_fixture("bad-link", &changed));
        }
    }

    #[test]
    fn clean_sealed_crash_boundary_resumes_only_after_application_validation() {
        let directory = populated("sealed-boundary", CELL);
        let mut writer = SegmentChainWriter::open(&directory, BOUND).unwrap();
        let before_snapshot = writer.snapshot().unwrap();
        let count = writer.segment_count();
        writer.writer.take().unwrap().seal().unwrap();
        drop(writer);
        let sealed = directory_bytes(&directory);
        assert!(
            SegmentChainWriter::inspect(&directory)
                .unwrap()
                .segments
                .last()
                .unwrap()
                .sealed
        );
        let rejected = SegmentChainWriter::open_validated(&directory, BOUND, |_| {
            Err(L0Error::ConservationViolation {
                cell_id: CELL.to_string(),
                detail: "invalid application state".to_string(),
            })
        });
        assert!(rejected.is_err());
        assert_eq!(directory_bytes(&directory), sealed);
        let mut resumed = SegmentChainWriter::open_validated(&directory, BOUND, |snapshot| {
            assert_eq!(snapshot, &before_snapshot);
            Ok(())
        })
        .unwrap();
        assert_eq!(resumed.segment_count(), count + 1);
        for (name, bytes) in &sealed {
            assert_eq!(&fs::read(directory.join(name)).unwrap(), bytes);
        }
        resumed
            .append(&next_batch(&resumed, "key/after-crash", DeltaKind::Put))
            .unwrap();
        drop(resumed);
        assert_eq!(
            SegmentChainWriter::inspect(&directory)
                .unwrap()
                .snapshot
                .committed_count,
            before_snapshot.committed_count + 1
        );
    }

    #[test]
    fn deferred_resume_drop_and_refusals_preserve_sealed_inventory_under_every_lock() {
        let directory = sealed_fixture("deferred-refusals");
        let sealed = directory_bytes(&directory);
        let prepared = SegmentChainWriter::prepare_resume(&directory, BOUND).unwrap();
        let before = prepared.inspection().clone();
        assert!(before.segments.last().unwrap().sealed);
        assert_file_mutators_excluded(&directory);
        drop(prepared);
        assert_eq!(directory_bytes(&directory), sealed);

        let prepared = SegmentChainWriter::prepare_resume(&directory, BOUND).unwrap();
        let mut writer = prepared.resume_without_mutation();
        assert_eq!(writer.snapshot().unwrap(), before.snapshot);
        assert_eq!(writer.segment_count(), before.segments.len());
        assert_eq!(directory_bytes(&directory), sealed);
        assert_file_mutators_excluded(&directory);
        let valid = next_batch(&writer, "after-clearance", DeltaKind::Put);
        assert!(
            writer
                .append_with_law(&valid, |_, _| Err("application refusal".into()))
                .is_err()
        );
        assert!(
            writer
                .append(&next_batch(&writer, "key/0", DeltaKind::Put))
                .is_err()
        );
        let mut stale = valid.clone();
        stale.seq -= 1;
        stale.anchor.commit_sequence = stale.seq;
        assert!(writer.append(&stale).is_err());
        let mut oversized = valid.clone();
        oversized.deltas = vec![DeltaOp::new(
            "too-large",
            DeltaKind::Put,
            vec![0; BOUND as usize],
        )];
        assert!(writer.append(&oversized).is_err());
        assert_eq!(writer.snapshot().unwrap(), before.snapshot);
        assert_eq!(writer.segment_count(), before.segments.len());
        assert_eq!(directory_bytes(&directory), sealed);
        assert_file_mutators_excluded(&directory);
        drop(writer);
        assert_eq!(directory_bytes(&directory), sealed);
        assert_eq!(SegmentChainWriter::inspect(&directory).unwrap(), before);
    }

    #[test]
    fn deferred_resume_creates_successor_only_after_admission_and_retains_rotated_locks() {
        let directory = sealed_fixture("deferred-append");
        let sealed = directory_bytes(&directory);
        let prepared = SegmentChainWriter::prepare_resume(&directory, BOUND).unwrap();
        let before = prepared.inspection().clone();
        let mut writer = prepared.resume_without_mutation();
        let first = next_batch(&writer, "first-after-clearance", DeltaKind::Put);
        writer
            .append_with_law(&first, |ledger, _| {
                assert_eq!(directory_bytes(&directory), sealed);
                assert_eq!(
                    ledger.committed_count(CELL).unwrap(),
                    before.snapshot.committed_count
                );
                assert_file_mutators_excluded(&directory);
                Ok(())
            })
            .unwrap();
        assert_eq!(writer.segment_count(), before.segments.len() + 1);
        for (name, bytes) in &sealed {
            assert_eq!(&fs::read(directory.join(name)).unwrap(), bytes);
        }
        assert_file_mutators_excluded(&directory);
        writer
            .append(&next_batch(
                &writer,
                "second-after-clearance",
                DeltaKind::Put,
            ))
            .unwrap();
        assert_eq!(writer.segment_count(), before.segments.len() + 2);
        assert_file_mutators_excluded(&directory);
        let expected = writer.snapshot().unwrap();
        assert_eq!(
            expected.committed_count,
            before.snapshot.committed_count + 2
        );
        drop(writer);
        let replayed = SegmentChainWriter::inspect(&directory).unwrap();
        assert_eq!(replayed.snapshot, expected);
        for segment in replayed.segments {
            assert!(
                fs::metadata(directory.join(segment.file_name))
                    .unwrap()
                    .len()
                    <= BOUND
            );
        }
    }

    #[test]
    fn deferred_successor_io_failure_poisons_without_releasing_verified_file_locks() {
        let directory = sealed_fixture("deferred-io");
        let sealed = directory_bytes(&directory);
        let prepared = SegmentChainWriter::prepare_resume(&directory, BOUND).unwrap();
        let before = prepared.inspection().clone();
        let mut writer = prepared.resume_without_mutation();
        let event = next_batch(&writer, "after-clearance", DeltaKind::Put);
        writer.directory = scratch("missing-deferred-parent");
        assert!(matches!(
            writer.append(&event),
            Err(L0Error::Ledger(LedgerError::Io { .. }))
        ));
        assert!(writer.append(&event).is_err());
        assert_eq!(writer.snapshot().unwrap(), before.snapshot);
        assert_eq!(writer.segment_count(), before.segments.len());
        assert_eq!(directory_bytes(&directory), sealed);
        assert_file_mutators_excluded(&directory);
        drop(writer);
        assert_eq!(SegmentChainWriter::inspect(&directory).unwrap(), before);
        let mut reopened = SegmentChainWriter::prepare_resume(&directory, BOUND)
            .unwrap()
            .resume_without_mutation();
        reopened.append(&event).unwrap();
        assert_eq!(
            reopened.snapshot().unwrap().committed_count,
            before.snapshot.committed_count + 1
        );
    }

    #[test]
    fn semantic_epoch_regression_is_rejected_across_valid_physical_segments() {
        let directory = scratch("epoch-boundary");
        let mut writer = SegmentChainWriter::create(&directory, CELL, BOUND).unwrap();
        let first = batch(CELL, 2, 0, GENESIS_PREV_HASH, "a", DeltaKind::Put, 32);
        writer.append(&first).unwrap();
        let footer = writer.writer.take().unwrap().seal().unwrap();
        drop(writer);
        let header = successor_header(CELL, 1, &footer);
        let mut raw = create_segment(&directory, 2, &header).unwrap();
        let stale = batch(CELL, 1, 1, footer.head_hash, "b", DeltaKind::Put, 32);
        raw.append(&stale).unwrap();
        drop(raw);
        assert_refused_unchanged(&directory);
    }

    #[test]
    fn uncertain_append_poison_requires_reopen_and_preserves_semantic_head() {
        let directory = scratch("failed-write");
        let mut writer = SegmentChainWriter::create(&directory, CELL, BOUND).unwrap();
        let snapshot = writer.snapshot().unwrap();
        let path = writer.active_segment_path();
        let read_only = std::fs::File::open(&path).unwrap();
        // Replace just this test handle's descriptor, retaining the exclusive directory lock.
        writer.writer.as_mut().unwrap().file = LockedFile(read_only);
        let event = next_batch(&writer, "failed", DeltaKind::Put);
        assert!(writer.append(&event).is_err());
        assert!(writer.append(&event).is_err());
        assert_eq!(writer.snapshot().unwrap(), snapshot);
        drop(writer);
        let mut reopened = SegmentChainWriter::open(&directory, BOUND).unwrap();
        reopened.append(&event).unwrap();
    }

    #[test]
    fn failed_seal_or_successor_creation_poison_handle_and_resume_verified_boundary() {
        for fail_successor in [false, true] {
            let directory = scratch("failed-rotation");
            let mut writer = SegmentChainWriter::create(&directory, CELL, BOUND).unwrap();
            writer
                .append(&next_batch(&writer, "first", DeltaKind::Put))
                .unwrap();
            let snapshot = writer.snapshot().unwrap();
            let event = next_batch(&writer, "after-rotation", DeltaKind::Put);
            assert!(!fits(
                writer.active_segment_bytes(),
                event.to_bytes().unwrap().len() as u64 + 4,
                2,
                BOUND,
            ));
            if fail_successor {
                // A missing successor parent causes a real create_new failure after the old seal.
                // Keep all original evidence and its directory lock in place for later recovery.
                writer.directory = scratch("missing-successor-parent");
            } else {
                let read_only = std::fs::File::open(writer.active_segment_path()).unwrap();
                writer.writer.as_mut().unwrap().file = LockedFile(read_only);
            }
            assert!(writer.append(&event).is_err());
            assert!(writer.append(&event).is_err());
            assert_eq!(writer.snapshot().unwrap(), snapshot);
            assert!(SegmentChainWriter::open(&directory, BOUND).is_err());
            drop(writer);
            let inspected = SegmentChainWriter::inspect(&directory).unwrap();
            assert_eq!(inspected.snapshot, snapshot);
            assert_eq!(inspected.segments.len(), 1);
            assert_eq!(inspected.segments[0].sealed, fail_successor);
            let mut resumed = SegmentChainWriter::open(&directory, BOUND).unwrap();
            resumed.append(&event).unwrap();
            assert_eq!(resumed.snapshot().unwrap().committed_count, 2);
        }
    }

    #[test]
    fn footer_reservation_includes_exact_peak_count_at_each_rotation() {
        let directory = scratch("footer-reservation");
        let mut writer = SegmentChainWriter::create(&directory, CELL, 4096).unwrap();
        for index in 0..20 {
            writer
                .append(&next_batch(
                    &writer,
                    &format!("key/{index}"),
                    DeltaKind::Put,
                ))
                .unwrap();
            let active = writer.writer.as_ref().unwrap();
            let footer = SegmentFooter {
                format_version: FMT_SEG_V1,
                record_count: active.record_count,
                first_seq: active.header.first_seq,
                last_seq: active.next_seq - 1,
                last_epoch: active.last_epoch,
                head_hash: active.head_hash,
                mmr_root: active.mmr.root(),
                mmr_peaks: active.mmr.peaks_at(active.mmr.len()).unwrap(),
            };
            assert_eq!(
                footer.to_bytes().unwrap().len() as u64 + 4,
                footer_bytes(active.record_count)
            );
            assert!(writer.active_segment_bytes() + footer_bytes(active.record_count) <= 4096);
        }
    }
}
