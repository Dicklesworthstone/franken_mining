#![no_main]
//! Fuzz target for `fmine-drill` Corebox `FMNE` `DRLR` v1 binary record decoder (`BD-163`,
//! `BD-197`, `NB-23.6`, `PO-PORT-1`).
//!
//! Covers all 18 `DrillRecord` variants including `Structure`, `Density`, `GeometTest`, and
//! `GeotechLog`, verifying zero panics on adversarial input and exact canonical round-trip
//! (`decode_version -> encode_version == bytes`) on every admitted frame.
//!
//! Input: selector byte chooses raw frame (`selector & 1 == 0`) vs valid `FMNE` `DRLR` v1
//! CRC32C-wrapped body (`selector & 1 == 1`).

use fmine_core::codec::{MAGIC_FMNE, crc32c};
use fmine_drill::records::{RECORD_TAG, RECORD_VERSION, decode_version, encode_version};
use libfuzzer_sys::fuzz_target;

fn wrap_frame(body: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(14 + body.len());
    buf.extend_from_slice(&MAGIC_FMNE);
    buf.extend_from_slice(&RECORD_TAG);
    buf.extend_from_slice(&RECORD_VERSION.to_le_bytes());
    buf.extend_from_slice(body);
    let crc = crc32c(&buf);
    buf.extend_from_slice(&crc.to_le_bytes());
    buf
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, body)) = data.split_first() else {
        return;
    };
    let buf;
    let bytes = if (selector & 1) != 0 {
        buf = wrap_frame(body);
        &buf[..]
    } else {
        body
    };

    if let Ok(ver) = decode_version(bytes) {
        let re = encode_version(&ver.record, ver.correction.as_deref())
            .expect("decoded DRLR v1 record must re-encode canonically");
        assert_eq!(re, bytes, "DRLR v1 decode->encode must be canonical");
    }
});
