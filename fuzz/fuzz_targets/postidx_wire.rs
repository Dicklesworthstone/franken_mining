//! `FMT-POSTIDX-1` wall-isolated posting-index run codec decoder (`fmine_array::postidx::PostingRun`;
//! `NB-20.3`, plan §28.5 `L-2`, PO-PORT-1).
//!
//! Input: mode byte, then payload (optionally framed with `fmine_fuzz::shape` so mutations reach inside
//! valid `FMNE` + `PIDX` + CRC-32C frames).
//! Any accepted run must:
//! - decode deterministically on a second call (`PartialEq`);
//! - re-encode byte-for-byte to the accepted frame (`run.to_bytes() == bytes`);
//! - satisfy strict doc_id / term ordering, canonical Elias–Fano/Roaring encoding, and BLAKE3 Merkle
//!   root parity without panicking or over-allocating.
#![no_main]

use fmine_array::postidx::{FMT_POSTIDX_V1, PostingRun, TAG_POSTIDX};
use fmine_fuzz::shape;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let version = if mode / 3 % 2 == 0 {
        FMT_POSTIDX_V1
    } else {
        FMT_POSTIDX_V1 + 1
    };
    let bytes = shape(mode, TAG_POSTIDX, version, rest);
    let first = PostingRun::from_bytes(&bytes);
    assert_eq!(first, PostingRun::from_bytes(&bytes));

    if let Ok(run) = first {
        assert_eq!(
            run.to_bytes(),
            bytes,
            "accepted non-canonical FMT-POSTIDX-1 frame"
        );
        assert_eq!(run.doc_ids().len(), run.doc_lengths().len());
        if let Some(first_term) = run.entries().first() {
            let found = run.find_term(&first_term.term);
            assert_eq!(found, Some(&first_term.postings));
        }
    }
});
