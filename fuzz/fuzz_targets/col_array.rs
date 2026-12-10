//! `FMT-COL-1` 64-byte aligned columnar interval chunk decoder and sweep-line compositor
//! (`fmine_array::col::ColumnarIntervalChunk`; BD-310, §29.4, PO-PORT-1).
//!
//! Input: mode byte, then payload (optionally framed with `fmine_fuzz::shape` so mutations reach inside valid
//! `FMNE` + `COL1` + CRC-32C frames).
//! Any accepted chunk must:
//! - decode identically on a second call (`PartialEq` reflexivity & determinism);
//! - re-encode byte-for-byte to the accepted frame (`chunk.to_bytes() == bytes`);
//! - respect length, zone-map, and validity-bitmap invariants;
//! - execute `composite_chunk_into` deterministically without panicking (including non-positive and tight
//!   buffer lengths).
#![no_main]

use fmine_array::col::{ColumnarIntervalChunk, FMT_COL_V1, HoleComposite, TAG_COL_CHUNK};
use fmine_fuzz::shape;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let version = if mode / 3 % 2 == 0 {
        FMT_COL_V1
    } else {
        FMT_COL_V1 + 1
    };
    let bytes = shape(mode, TAG_COL_CHUNK, version, rest);
    let first = ColumnarIntervalChunk::from_bytes(&bytes);
    assert_eq!(first, ColumnarIntervalChunk::from_bytes(&bytes));

    if let Ok(chunk) = first {
        assert_eq!(
            chunk.to_bytes(),
            bytes,
            "accepted non-canonical FMT-COL-1 frame"
        );
        assert_eq!(chunk.from_mm_slice().len(), chunk.len());
        assert_eq!(chunk.to_mm_slice().len(), chunk.len());
        assert_eq!(chunk.packed_measurand_qualifiers().len(), chunk.len());
        let zm = chunk.zone_map();
        assert!(zm.min_depth_mm <= zm.max_depth_mm);

        if chunk.len() <= 256 {
            let target_mm = match mode % 5 {
                0 => 1_000,
                1 => 2_000,
                2 => 500,
                3 => 0,
                _ => -100,
            };
            let mut out1 = vec![HoleComposite::default(); 256];
            let mut out2 = vec![HoleComposite::default(); 256];
            let r1 = chunk.composite_chunk_into(target_mm, &mut out1);
            let r2 = chunk.composite_chunk_into(target_mm, &mut out2);
            assert_eq!(r1, r2);
            if let Ok(written) = r1 {
                assert!(written <= out1.len());
                assert_eq!(out1[..written], out2[..written]);
            }
        }
    }
});
