#![no_main]
//! Fuzz target for `fmine-telemetry` `FMNE` (`TELS` v1) wire decoder and `CELL-TEL` -> `FMT-COL-1`
//! columnar chunk export (`BD-242`, `BD-310`, `PO-PORT-1`).
//!
//! Input: first byte selects mode:
//! - `0`: raw `TELS` bytes -> `TelemetrySegment::from_bytes`
//! - `1`: wraps payload in a valid `FMNE` (`TELS`, v1) frame with real CRC32C -> `from_bytes`
//! - `2`: synthesizes a valid multi-signal `TelemetrySegment` from fuzz bytes, verifies canonical
//!        `to_bytes`/`from_bytes` round-trip and `to_columnar_chunk` (`FMT-COL-1`) round-trip.

use fmine_array::col::ColumnarIntervalChunk;
use fmine_core::codec::{MAGIC_FMNE, crc32c};
use fmine_telemetry::segment::{
    DEFAULT_MAX_SEGMENT_BYTES, FMT_TEL_V1, SealReason, SegmentLogBuilder, SegmentPolicy,
    TAG_TELEMETRY_SEGMENT, TelemetrySample, TelemetrySegment,
};
use libfuzzer_sys::fuzz_target;

fn wrap_tels(body: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(14 + body.len());
    buf.extend_from_slice(&MAGIC_FMNE);
    buf.extend_from_slice(&TAG_TELEMETRY_SEGMENT);
    buf.extend_from_slice(&FMT_TEL_V1.to_le_bytes());
    buf.extend_from_slice(body);
    let crc = crc32c(&buf);
    buf.extend_from_slice(&crc.to_le_bytes());
    buf
}

fn check_decoded(seg: &TelemetrySegment, orig_bytes: &[u8]) {
    seg.verify_root()
        .expect("decoded TelemetrySegment must pass verify_root");
    let re = seg
        .to_bytes()
        .expect("decoded TelemetrySegment must re-encode canonically");
    assert_eq!(re, orig_bytes, "TELS decode->encode must be canonical");
    if let Ok(chunk) = seg.to_columnar_chunk() {
        let col_bytes = chunk.to_bytes();
        let col_rt = ColumnarIntervalChunk::from_bytes(&col_bytes)
            .expect("CELL-TEL FMT-COL-1 export must round-trip cleanly");
        assert_eq!(col_rt, chunk);
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, body)) = data.split_first() else {
        return;
    };
    match mode % 3 {
        0 => {
            if let Ok(seg) = TelemetrySegment::from_bytes(body) {
                check_decoded(&seg, body);
            }
        }
        1 => {
            let framed = wrap_tels(body);
            if let Ok(seg) = TelemetrySegment::from_bytes(&framed) {
                check_decoded(&seg, &framed);
            }
        }
        _ => {
            // Structured sample synthesis so mutations reach TELS + FMT-COL-1 round-trips deeply.
            let mut builder = match SegmentLogBuilder::new(SegmentPolicy {
                site_id: "fuzz_site".to_string(),
                seal_interval_ns: 60_000_000_000,
                max_segment_samples: 256,
                max_segment_bytes: DEFAULT_MAX_SEGMENT_BYTES,
            }) {
                Ok(b) => b,
                Err(_) => return,
            };
            let mut prev_ts = [0_u64; 4];
            let mut scales = [None::<i8>; 4];
            for rec in body.chunks_exact(14).take(64) {
                let slot = (rec[0] & 3) as usize;
                let sig_id = u32::from(rec[0] & 3) + 1;
                let dt_ms = u64::from(u16::from_le_bytes([rec[1], rec[2]]));
                let ts = prev_ts[slot].saturating_add(dt_ms.saturating_mul(1_000_000));
                prev_ts[slot] = ts;
                let val = i64::from_le_bytes([
                    rec[3], rec[4], rec[5], rec[6], rec[7], rec[8], rec[9], rec[10],
                ]);
                let raw_scale = (rec[11] as i8).rem_euclid(25) - 12;
                let scale = *scales[slot].get_or_insert(raw_scale);
                let q = u16::from_le_bytes([rec[12], rec[13]]);
                let sample = TelemetrySample {
                    signal_id: sig_id,
                    timestamp_ns: ts,
                    value_scaled: val,
                    scale_exp10: scale,
                    quality_flags: q,
                };
                if let Ok(sealed) = builder.push(sample) {
                    for seg in sealed {
                        if let Ok(bytes) = seg.to_bytes() {
                            let rt = TelemetrySegment::from_bytes(&bytes)
                                .expect("sealed TELS segment must decode");
                            check_decoded(&rt, &bytes);
                        }
                    }
                }
            }
            if let Ok(Some(seg)) = builder.seal_open(SealReason::ExplicitFlush)
                && let Ok(bytes) = seg.to_bytes()
            {
                let rt =
                    TelemetrySegment::from_bytes(&bytes).expect("flushed TELS segment must decode");
                check_decoded(&rt, &bytes);
            }
        }
    }
});
