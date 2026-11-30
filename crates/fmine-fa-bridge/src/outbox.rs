//! Durable signed staging for FA-mode Original intents (BD-216).
//! Determinism: Exact

use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use fmine_core::codec::CodecError;
use fmine_core::hash::blake3_hash;
use fmine_core::outbox::{
    FaOutboxIntent, MAX_FA_OUTBOX_BYTES, signed_fa_outbox_bytes, split_signed_fa_outbox,
};
use fmine_registry::books::BookRow;
use fmine_runtime::region::{Cx, FinanceBridgeRegion, Region, RegionKind};

use crate::client::{ExternalPostIntent, FaClientError, external_slot_period};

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
    let path = slot(cx, directory, intent.key)?;
    let frame = intent.encode().map_err(OutboxError::Frame)?;
    let signature = signer.sign(&frame).to_bytes();
    let bytes = signed_fa_outbox_bytes(&signature, &frame);
    let mut options = OpenOptions::new();
    options.read(true).append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(OutboxError::Io)?;
    file.try_lock().map_err(lock_error)?;
    let current = bounded_read(&file)?;
    let suffix = bytes
        .strip_prefix(current.as_slice())
        .ok_or(OutboxError::Conflict)?;
    file.write_all(suffix)
        .and_then(|()| file.sync_all())
        .map_err(OutboxError::Io)?;
    File::open(directory)
        .and_then(|dir| dir.sync_all())
        .map_err(OutboxError::Io)?;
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
    let path = slot(cx, directory, key)?;
    let file = File::open(path).map_err(OutboxError::Io)?;
    file.try_lock_shared().map_err(lock_error)?;
    let bytes = bounded_read(&file)?;
    let (signature, frame) = split_signed_fa_outbox(&bytes).ok_or(OutboxError::Signature)?;
    trusted
        .verify_strict(frame, &Signature::from_bytes(signature))
        .map_err(|_| OutboxError::Signature)?;
    let record = FaOutboxIntent::decode(frame).map_err(OutboxError::Frame)?;
    ExternalPostIntent::from_outbox_frame(book, key, record).map_err(OutboxError::Intent)
}

fn slot(
    cx: &Cx<<FinanceBridgeRegion as Region>::Caps>,
    directory: &Path,
    key: &str,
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
    let path = directory.join(format!("{}.fmout", blake3_hash(key.as_bytes())));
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

fn bounded_read(file: &File) -> Result<Vec<u8>, OutboxError> {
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
    file.take((MAX_FA_OUTBOX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(OutboxError::Io)?;
    if bytes.len() > MAX_FA_OUTBOX_BYTES {
        return Err(OutboxError::Conflict);
    }
    Ok(bytes)
}
