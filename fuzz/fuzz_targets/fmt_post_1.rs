//! `FMT-POST-1` Merkle-folded financial posting batch decoder (`fmine_fa_bridge::merkle_fold`;
//! BD-217, PO-PORT-1).
//!
//! Every accepted batch must decode identically twice, verify via `verify_folded_batch`,
//! re-encode byte-for-byte via `encode_fmt_post_1`, and serialize cleanly (or refuse cleanly)
//! via `to_fa_subledger_json`.
#![no_main]

use fmine_fa_bridge::merkle_fold::{
    FMT_POST_1_TAG, FMT_POST_1_VERSION, decode_fmt_post_1, encode_fmt_post_1, verify_folded_batch,
};
use fmine_fuzz::shape;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let bytes = shape(mode, FMT_POST_1_TAG, FMT_POST_1_VERSION, rest);
    let first = decode_fmt_post_1(&bytes);
    assert_eq!(first, decode_fmt_post_1(&bytes));

    if let Ok(batch) = first {
        let digest = verify_folded_batch(&batch).expect("decoded batch must verify");
        assert_eq!(digest, batch.batch_digest);
        assert_eq!(
            encode_fmt_post_1(&batch).expect("accepted FMT-POST-1 must re-encode"),
            bytes,
            "non-canonical FMT-POST-1 frame accepted"
        );
        let _ = batch.to_fa_subledger_json();
    }
});
