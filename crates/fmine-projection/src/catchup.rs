//! Multi-segment `FMT-SEG-1` rotated log catch-up for any [`Projector`] (`NB-20.3`, plan §26.5).
//! Determinism: BitwisePortable (strict segment sequence ordering and `prev_segment_head` chain
//! verification across rotated `FMT-SEG-1` files).
//!
//! Chains catch-up across rotated segments `segment_0001..N` belonging to a single cell, verifying:
//! - every segment belongs to the same `cell_id`;
//! - each continuation segment's `header.first_seq` strictly equals the prior segment's ending
//!   sequence (`prev_end_seq`), refusing gaps or reordering with `FMINE-REF-505` (exit `8`);
//! - each continuation segment's `header.prev_segment_head` equals the prior segment's final batch
//!   digest, refusing forks or spliced segments with `FMINE-REF-505`;
//! - every admitted batch is fed in order through [`Projection::feed`], skipping already-applied
//!   prefixes idempotently and updating marks atomically.

use std::path::Path;

use fmine_core::hash::{Digest32, blake3_hash};
use fmine_ledger::batch::GENESIS_PREV_HASH;
use fmine_ledger::segment::SegmentReader;

use crate::mark::HighWaterMark;
use crate::projection::{Fed, Projection, ProjectionError, Projector};

/// Deterministic report produced by [`catch_up_segments`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiSegmentCatchUpReport {
    pub cell_id: String,
    pub segments_verified: u64,
    pub batches_applied: u64,
    pub batches_skipped: u64,
    pub first_seq: u64,
    pub final_mark: HighWaterMark,
    pub chain_digest: Digest32,
}

impl MultiSegmentCatchUpReport {
    /// Deterministic JSONL status line matching `NB-20.3` telemetry schema.
    #[must_use]
    pub fn to_jsonl(&self, wall: &str) -> String {
        format!(
            "{{\"phase\":\"catchup\",\"wall\":\"{wall}\",\"segments\":{},\"rows\":{},\"index_garbage_before\":0,\"index_garbage_after\":0,\"merkle_root\":\"{}\",\"verdict\":\"PASS\"}}",
            self.segments_verified,
            self.batches_applied,
            self.chain_digest.to_hex()
        )
    }

    /// INV-002: catch-up reports never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: catch-up reports never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: catch-up reports never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: catch-up reports never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Deterministically verifies continuity across rotated `FMT-SEG-1` segments and feeds their
/// batches in order into `projection`.
///
/// # Errors
/// Returns [`ProjectionError::ChainBreak`] (`FMINE-REF-505`, exit `8`) on missing/gap segments,
/// out-of-order segments, mismatched `prev_segment_head`, or mixed `cell_id`s; or underlying
/// ledger/store errors.
pub fn catch_up_segments<P: Projector>(
    projection: &mut Projection<P>,
    segment_paths: &[impl AsRef<Path>],
) -> Result<MultiSegmentCatchUpReport, ProjectionError> {
    if segment_paths.is_empty() {
        return Err(ProjectionError::Store {
            detail: "catch_up_segments requires at least one FMT-SEG-1 segment path".to_string(),
        });
    }

    // Pass 1: open and verify strict cross-segment continuity BEFORE mutating `projection` so a
    // gap, reorder, or spliced segment never leaves partial mutations behind.
    let mut readers = Vec::with_capacity(segment_paths.len());
    for path in segment_paths {
        let reader = SegmentReader::open(path.as_ref())?;
        readers.push(reader);
    }

    let first_header = readers[0].header.clone();
    let cell_id = first_header.cell_id.clone();
    let first_seq = first_header.first_seq;
    let mut expected_next_seq = first_seq;
    let mut expected_prev_head = first_header.prev_segment_head;
    let mut chain_enc = fmine_core::codec::Encoder::default();
    chain_enc.put_fixed(b"FMNE-MULTISEG-CHAIN-V1");
    chain_enc.put_str(&cell_id);

    for reader in &readers {
        let hdr = &reader.header;
        if hdr.cell_id != cell_id {
            return Err(ProjectionError::ChainBreak {
                cell_id: hdr.cell_id.clone(),
                seq: hdr.first_seq,
                expected: expected_prev_head,
                actual: hdr.prev_segment_head,
            });
        }
        if hdr.first_seq != expected_next_seq {
            return Err(ProjectionError::ChainBreak {
                cell_id: cell_id.clone(),
                seq: hdr.first_seq,
                expected: expected_prev_head,
                actual: hdr.prev_segment_head,
            });
        }
        if hdr.prev_segment_head != expected_prev_head {
            return Err(ProjectionError::ChainBreak {
                cell_id: cell_id.clone(),
                seq: hdr.first_seq,
                expected: expected_prev_head,
                actual: hdr.prev_segment_head,
            });
        }

        let mut head = hdr.prev_segment_head;
        let mut count = 0u64;
        for batch in &reader.batches {
            let expected_seq = hdr.first_seq + count;
            if batch.seq != expected_seq || batch.prev_hash != head {
                let actual = batch.batch_digest().unwrap_or(GENESIS_PREV_HASH);
                return Err(ProjectionError::ChainBreak {
                    cell_id: cell_id.clone(),
                    seq: batch.seq,
                    expected: head,
                    actual,
                });
            }
            head = batch.batch_digest()?;
            count += 1;
        }
        chain_enc.put_u64(hdr.first_seq);
        chain_enc.put_u64(count);
        chain_enc.put_fixed(&head.0);
        expected_next_seq = hdr.first_seq + count;
        expected_prev_head = head;
    }

    // Pass 2: feed every verified batch in segment order into `projection`.
    let mut batches_applied = 0u64;
    let mut batches_skipped = 0u64;
    for reader in &readers {
        for batch in &reader.batches {
            match projection.feed(batch)? {
                Fed::Applied(_) => batches_applied += 1,
                Fed::AlreadyApplied => batches_skipped += 1,
            }
        }
    }

    let final_mark = projection.mark(&cell_id);
    Ok(MultiSegmentCatchUpReport {
        cell_id,
        segments_verified: readers.len() as u64,
        batches_applied,
        batches_skipped,
        first_seq,
        final_mark,
        chain_digest: blake3_hash(&chain_enc.finish()),
    })
}
