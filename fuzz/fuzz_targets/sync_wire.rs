//! `fmine-sync` network replication wire decoders (`BD-102`..`BD-106`, `PO-PORT-1`):
//! - `SYNM` (`WantHaveManifest::from_bytes`, `diff_manifest`);
//! - `VVER` (`VersionVector::from_bytes`, `detect_lag`);
//! - `SCER` (`SyncCert::from_bytes`, `verify_prefix_consistency`);
//! - `OBSR` (`ObSealReceipt::from_bytes`, `remaining_chunks`).
//!
//! Every accepted wire frame must decode identically twice, re-encode byte-for-byte identically,
//! and uphold its structural invariants without OOM or panic.
#![no_main]

use std::collections::BTreeSet;

use fmine_fuzz::shape;
use fmine_object::cas::MAX_CHUNK_BYTES;
use fmine_sync::manifest::{TAG_SYNC_MANIFEST, WantHaveManifest, diff_manifest};
use fmine_sync::receipt::{ObSealReceipt, TAG_OB_SEAL_RECEIPT, TransferPhase};
use fmine_sync::sync_cert::{SyncCert, TAG_SYNC_CERT};
use fmine_sync::version_vector::{CellLagStatus, TAG_VERSION_VECTOR, VersionVector, detect_lag};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let kind = mode & 0x03;
    let shape_mode = mode >> 2;
    match kind {
        0 => {
            let bytes = shape(shape_mode, TAG_SYNC_MANIFEST, 1, rest);
            let first = WantHaveManifest::from_bytes(&bytes);
            assert_eq!(first, WantHaveManifest::from_bytes(&bytes));
            if let Ok(m) = first {
                assert_eq!(m.to_bytes(), bytes, "non-canonical SYNM frame accepted");
                assert!(m.chunk_size > 0 && (m.chunk_size as usize) <= MAX_CHUNK_BYTES);
                let req = diff_manifest(&m, &BTreeSet::new());
                assert_eq!(req.missing_chunks.len(), m.chunks.len());
            }
        }
        1 => {
            let bytes = shape(shape_mode, TAG_VERSION_VECTOR, 1, rest);
            let first = VersionVector::from_bytes(&bytes);
            assert_eq!(first, VersionVector::from_bytes(&bytes));
            if let Ok(vv) = first {
                assert_eq!(vv.to_bytes(), bytes, "non-canonical VVER frame accepted");
                let report = detect_lag(&vv, &vv, 0, i64::MAX);
                assert!(
                    report
                        .per_cell
                        .values()
                        .all(|s| matches!(s, CellLagStatus::InSync))
                );
            }
        }
        2 => {
            let bytes = shape(shape_mode, TAG_SYNC_CERT, 1, rest);
            let first = SyncCert::from_bytes(&bytes);
            assert_eq!(first, SyncCert::from_bytes(&bytes));
            if let Ok(sc) = first {
                assert_eq!(sc.to_bytes(), bytes, "non-canonical SCER frame accepted");
                assert!(sc.epoch >= 1 && sc.to_seq >= sc.from_seq);
                let _ = sc.verify_prefix_consistency();
            }
        }
        _ => {
            let bytes = shape(shape_mode, TAG_OB_SEAL_RECEIPT, 1, rest);
            let first = ObSealReceipt::from_bytes(&bytes);
            assert_eq!(first, ObSealReceipt::from_bytes(&bytes));
            if let Ok(r) = first {
                assert_eq!(
                    r.to_bytes().expect("accepted OBSR must re-encode"),
                    bytes,
                    "non-canonical OBSR frame accepted"
                );
                let rem = r.remaining_chunks();
                if r.phase == TransferPhase::Finalized {
                    assert!(rem.is_empty());
                }
            }
        }
    }
});
