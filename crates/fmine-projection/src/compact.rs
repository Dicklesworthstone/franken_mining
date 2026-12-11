//! Generational shadow-swap index compaction for `DrillStore` (`NB-20.3`, plan §27.4).
//! Determinism: BitwisePortable (sorted table copy, deterministic BLAKE3 parity digest, atomic
//! shadow-file `sync_all` + `rename` swap).
//!
//! Eliminates accumulated append-only R-tree and FTS5 `index_garbage` without blocking concurrent
//! readers on the live database:
//! 1. Opens the live `DrillStore` and computes its canonical `(records, intervals, BLAKE3)` parity
//!    snapshot and high-water-mark [`Anchor`].
//! 2. Copies live relational tables into a new sidecar shadow database in `shadow_dir` and invokes
//!    [`DrillStore::rebuild_indexes`] so `stale_boxes == 0` and `stale_texts == 0`.
//! 3. Verifies 100% row count, interval count, anchor, and BLAKE3 digest parity between live and
//!    shadow stores (refusing with `FMINE-REF-505` on any discrepancy before touching the live
//!    file).
//! 4. Calls `sync_all` on the shadow database and parent directory and atomically replaces the live
//!    database path via `std::fs::rename`.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use fmine_core::hash::Digest32;
use fmine_evidence::{Refusal, RefusalCode};

use crate::drill::DrillStore;
use crate::mark::Anchor;
use crate::projection::Projector;

fn refuse_io(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::InputMissingOrUnreadable506, detail)
}

fn refuse_parity(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::DigestMismatch505, detail)
}

/// Verified metrics emitted after a generational shadow-swap compaction of a [`DrillStore`].
#[derive(Debug, Clone, PartialEq)]
pub struct CompactionMetrics {
    pub generation: u64,
    pub live_records: u64,
    pub live_intervals: u64,
    pub garbage_before: u64,
    pub garbage_after: u64,
    pub index_garbage_ratio_before: f64,
    pub index_garbage_ratio_after: f64,
    pub anchor: Anchor,
    pub parity_digest: Digest32,
}

impl CompactionMetrics {
    /// Deterministic JSONL status record matching `NB-20.3` telemetry schema.
    #[must_use]
    pub fn to_jsonl(&self, wall: &str) -> String {
        format!(
            "{{\"phase\":\"compact\",\"wall\":\"{wall}\",\"segments\":1,\"rows\":{},\"index_garbage_before\":{},\"index_garbage_after\":{},\"merkle_root\":\"{}\",\"verdict\":\"PASS\"}}",
            self.live_intervals,
            self.garbage_before,
            self.garbage_after,
            self.parity_digest.to_hex()
        )
    }

    /// INV-002: compaction metrics never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: compaction metrics never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: compaction metrics never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: compaction metrics never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Computes `garbage / (live + garbage)` in `[0.0, 1.0]` (`0.0` when both are zero).
#[must_use]
pub fn index_garbage_ratio(live_rows: u64, garbage_rows: u64) -> f64 {
    let denom = live_rows.saturating_add(garbage_rows);
    if denom == 0 {
        0.0
    } else {
        garbage_rows as f64 / denom as f64
    }
}

/// Rebuilds the on-disk [`DrillStore`] at `live_db_path` inside `shadow_dir`, verifies exact
/// relational and anchor BLAKE3 parity, calls `sync_all`, and atomically swaps via `rename`.
///
/// # Errors
/// Returns `FMINE-REF-506` on SQLite/filesystem errors or `FMINE-REF-505` if shadow parity
/// verification fails (leaving `live_db_path` untouched).
pub fn compact_drill_store_shadow(
    live_db_path: &Path,
    shadow_dir: &Path,
    generation: u64,
) -> Result<CompactionMetrics, Refusal> {
    if !live_db_path.exists() {
        return Err(refuse_io(format!(
            "live drill store {} does not exist",
            live_db_path.display()
        )));
    }
    fs::create_dir_all(shadow_dir)
        .map_err(|e| refuse_io(format!("create shadow dir {}: {e}", shadow_dir.display())))?;

    let live =
        DrillStore::open(live_db_path).map_err(|e| refuse_io(format!("open live store: {e}")))?;
    let g_before = live.index_garbage();
    let garbage_before = g_before.stale_boxes.saturating_add(g_before.stale_texts);
    let marks_before = live
        .stored_marks()
        .map_err(|e| refuse_io(format!("read live marks: {e}")))?;
    let (live_records, live_intervals, digest_before) = live
        .live_parity_snapshot()
        .map_err(|e| refuse_io(format!("snapshot live store: {e}")))?;
    let ratio_before = index_garbage_ratio(live_intervals, garbage_before);

    // Allocate a strictly fresh shadow file path so a leftover file from a prior crashed
    // compaction attempt can never contaminate the new generation's tables or marks.
    let mut shadow_path = shadow_dir.join(format!("drill.shadow.gen_{generation:06}.db"));
    if shadow_path.exists() {
        let mut attempt = 1u64;
        loop {
            let candidate =
                shadow_dir.join(format!("drill.shadow.gen_{generation:06}.{attempt}.db"));
            if !candidate.exists() {
                shadow_path = candidate;
                break;
            }
            attempt = attempt.saturating_add(1);
        }
    }
    let mut shadow = DrillStore::open(&shadow_path)
        .map_err(|e| refuse_io(format!("open shadow store {}: {e}", shadow_path.display())))?;
    live.copy_live_tables_into(&mut shadow)
        .map_err(|e| refuse_io(format!("copy live tables to shadow: {e}")))?;
    shadow
        .rebuild_indexes()
        .map_err(|e| refuse_io(format!("rebuild shadow indexes: {e}")))?;

    let g_after = shadow.index_garbage();
    let garbage_after = g_after.stale_boxes.saturating_add(g_after.stale_texts);
    if garbage_after != 0 {
        return Err(refuse_parity(format!(
            "shadow store retained {garbage_after} index garbage rows after rebuild"
        )));
    }
    let marks_after = shadow
        .stored_marks()
        .map_err(|e| refuse_io(format!("read shadow marks: {e}")))?;
    let (shadow_records, shadow_intervals, digest_after) = shadow
        .live_parity_snapshot()
        .map_err(|e| refuse_io(format!("snapshot shadow store: {e}")))?;
    if marks_before != marks_after
        || live_records != shadow_records
        || live_intervals != shadow_intervals
        || digest_before != digest_after
    {
        return Err(refuse_parity(format!(
            "shadow compaction parity mismatch (records {live_records} vs {shadow_records}, \
             intervals {live_intervals} vs {shadow_intervals}, digest {} vs {})",
            digest_before.to_hex(),
            digest_after.to_hex()
        )));
    }

    // Flush shadow WAL frames into `shadow_path` so the compacted database is self-contained.
    shadow
        .checkpoint_truncate()
        .map_err(|e| refuse_io(format!("checkpoint shadow db: {e}")))?;

    drop(shadow);
    drop(live);

    // Fsync the verified shadow file (and its WAL sidecar if present) before atomic swap.
    let f =
        File::open(&shadow_path).map_err(|e| refuse_io(format!("open shadow for sync: {e}")))?;
    f.sync_all()
        .map_err(|e| refuse_io(format!("sync shadow db: {e}")))?;
    drop(f);

    let shadow_wal = sidecar_path(&shadow_path, "-wal");
    let live_wal = sidecar_path(live_db_path, "-wal");
    let shadow_shm = sidecar_path(&shadow_path, "-shm");
    let live_shm = sidecar_path(live_db_path, "-shm");

    if shadow_wal.exists()
        && let Ok(wf) = File::open(&shadow_wal)
    {
        let _ = wf.sync_all();
    }

    fs::rename(&shadow_path, live_db_path).map_err(|e| {
        refuse_io(format!(
            "atomic swap {} -> {}: {e}",
            shadow_path.display(),
            live_db_path.display()
        ))
    })?;
    sync_sidecar_swap(&shadow_wal, &live_wal)?;
    sync_sidecar_swap(&shadow_shm, &live_shm)?;
    if let Some(parent) = live_db_path.parent()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }

    // Re-open swapped file to confirm readable zero-garbage, bit-identical post-swap parity.
    let verified = DrillStore::open(live_db_path)
        .map_err(|e| refuse_io(format!("re-open swapped store: {e}")))?;
    let vg = verified.index_garbage();
    let post_garbage = vg.stale_boxes.saturating_add(vg.stale_texts);
    if post_garbage != 0 {
        return Err(refuse_parity(format!(
            "post-swap store reported {post_garbage} garbage rows"
        )));
    }
    let (post_records, post_intervals, post_digest) = verified
        .live_parity_snapshot()
        .map_err(|e| refuse_io(format!("snapshot post-swap store: {e}")))?;
    if post_records != live_records
        || post_intervals != live_intervals
        || post_digest != digest_after
    {
        return Err(refuse_parity(format!(
            "post-swap parity mismatch (records {post_records} vs {live_records}, \
             intervals {post_intervals} vs {live_intervals}, digest {} vs {})",
            post_digest.to_hex(),
            digest_after.to_hex()
        )));
    }

    Ok(CompactionMetrics {
        generation,
        live_records,
        live_intervals,
        garbage_before,
        garbage_after: post_garbage,
        index_garbage_ratio_before: ratio_before,
        index_garbage_ratio_after: index_garbage_ratio(live_intervals, post_garbage),
        anchor: Anchor { marks: marks_after },
        parity_digest: digest_after,
    })
}

fn sidecar_path(db_path: &Path, suffix: &str) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn sync_sidecar_swap(shadow_sidecar: &Path, live_sidecar: &Path) -> Result<(), Refusal> {
    if shadow_sidecar.exists() {
        fs::rename(shadow_sidecar, live_sidecar).map_err(|e| {
            refuse_io(format!(
                "swap sidecar {} -> {}: {e}",
                shadow_sidecar.display(),
                live_sidecar.display()
            ))
        })?;
    } else if live_sidecar.exists() {
        let tmp = sidecar_path(live_sidecar, ".empty.tmp");
        let mut f = File::create(&tmp)
            .map_err(|e| refuse_io(format!("create empty sidecar {}: {e}", tmp.display())))?;
        f.write_all(&[])
            .map_err(|e| refuse_io(format!("write empty sidecar {}: {e}", tmp.display())))?;
        f.sync_all()
            .map_err(|e| refuse_io(format!("sync empty sidecar {}: {e}", tmp.display())))?;
        drop(f);
        fs::rename(&tmp, live_sidecar).map_err(|e| {
            refuse_io(format!(
                "clear stale sidecar {}: {e}",
                live_sidecar.display()
            ))
        })?;
    }
    Ok(())
}
