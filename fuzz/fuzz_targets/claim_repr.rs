#![no_main]
//! Fuzz target for `fmine-claim::representation` `FMNE` binary decoders (`DIST` v1 and `REPR` v1,
//! `PO-PORT-1`).
//!
//! Input: selector byte chooses target (`kind = selector & 1`: 0 = `DistSpec`, 1 = `ClaimRepresentation`)
//! and framing (`raw = selector & 2`: 0 = raw frame, 2 = wrapped with valid `FMNE` header + CRC32C).

use fmine_claim::representation::{
    ClaimRepresentation, DistSpec, FMT_REPR_V1, TAG_DIST_SPEC, TAG_REPRESENTATION,
};
use fmine_core::codec::{MAGIC_FMNE, crc32c};
use libfuzzer_sys::fuzz_target;

fn wrap_frame(tag: [u8; 4], body: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(14 + body.len());
    buf.extend_from_slice(&MAGIC_FMNE);
    buf.extend_from_slice(&tag);
    buf.extend_from_slice(&FMT_REPR_V1.to_le_bytes());
    buf.extend_from_slice(body);
    let crc = crc32c(&buf);
    buf.extend_from_slice(&crc.to_le_bytes());
    buf
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, body)) = data.split_first() else {
        return;
    };
    let is_repr = (selector & 1) != 0;
    let frame_it = (selector & 2) != 0;
    let buf;
    let bytes = if frame_it {
        let tag = if is_repr {
            TAG_REPRESENTATION
        } else {
            TAG_DIST_SPEC
        };
        buf = wrap_frame(tag, body);
        &buf[..]
    } else {
        body
    };

    if is_repr {
        if let Ok(repr) = ClaimRepresentation::from_bytes(bytes) {
            repr.validate()
                .expect("decoded ClaimRepresentation must satisfy validate()");
            let re = repr
                .to_bytes()
                .expect("decoded ClaimRepresentation must re-encode");
            let rt = ClaimRepresentation::from_bytes(&re)
                .expect("re-encoded ClaimRepresentation must decode");
            assert_eq!(rt, repr);
        }
    } else if let Ok(dist) = DistSpec::from_bytes(bytes) {
        dist.validate()
            .expect("decoded DistSpec must satisfy validate()");
        let re = dist.to_bytes().expect("decoded DistSpec must re-encode");
        let rt = DistSpec::from_bytes(&re).expect("re-encoded DistSpec must decode");
        assert_eq!(rt, dist);
        let _ = dist.mean();
        let _ = dist.quantile(0.5);
    }
});
