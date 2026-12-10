#![no_main]
//! Fuzz target for `fmine-recon::certificate` `FMNE` (`RCRT` / `RCRB` v1) self-verifying
//! reconciliation certificate decoder (`BD-163`, `PO-PORT-1`, `INV-002`).
//!
//! Input: selector byte selects framing mode:
//! - `0`: raw outer `RCRT` frame bytes -> `ReconciliationCertificate::from_bytes`
//! - `1`: wraps payload in a valid inner `RCRB` v1 frame + computes matching SHA-256 and BLAKE3
//!        digests inside a valid outer `RCRT` v1 frame so mutations penetrate directly into every
//!        field decoder and `INV-002` guard.

use fmine_core::codec::{Encoder, MAGIC_FMNE, crc32c};
use fmine_core::hash::{blake3_hash, sha256};
use fmine_recon::certificate::{FMT_RECON_CERT_V1, ReconciliationCertificate, TAG_RECON_CERT};
use libfuzzer_sys::fuzz_target;

fn wrap_rcrt(inner_body: &[u8]) -> Vec<u8> {
    let mut rcrb = Vec::with_capacity(14 + inner_body.len());
    rcrb.extend_from_slice(&MAGIC_FMNE);
    rcrb.extend_from_slice(b"RCRB");
    rcrb.extend_from_slice(&FMT_RECON_CERT_V1.to_le_bytes());
    rcrb.extend_from_slice(inner_body);
    let inner_crc = crc32c(&rcrb);
    rcrb.extend_from_slice(&inner_crc.to_le_bytes());

    let sha = sha256(&rcrb);
    let b3 = blake3_hash(&rcrb);

    let mut outer = Encoder::new_frame(TAG_RECON_CERT, FMT_RECON_CERT_V1);
    outer.put_bytes(&rcrb);
    outer.put_fixed(sha.as_bytes());
    outer.put_fixed(b3.as_bytes());
    outer.finish()
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, body)) = data.split_first() else {
        return;
    };
    let buf;
    let bytes = if (selector & 1) != 0 {
        buf = wrap_rcrt(body);
        &buf[..]
    } else {
        body
    };

    if let Ok(cert) = ReconciliationCertificate::from_bytes(bytes) {
        assert!(!cert.reserve_disclosure_claim(), "INV-002 must stay false");
        assert!(!cert.execution_authorized(), "INV-002 must stay false");
        assert!(!cert.geotechnical_signoff(), "INV-002 must stay false");
        assert!(
            !cert.regulatory_compliance_claim(),
            "INV-002 must stay false"
        );
        let re = cert.to_bytes();
        let rt = ReconciliationCertificate::from_bytes(&re)
            .expect("re-encoded ReconciliationCertificate must decode cleanly");
        assert_eq!(rt.replay_digest_blake3, cert.replay_digest_blake3);
        assert_eq!(rt.payload_sha256, cert.payload_sha256);
    }
});
