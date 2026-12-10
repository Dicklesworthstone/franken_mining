//! `FMT-MAC-1` first-party capability macaroon decoder (`fmine_authz::macaroon::decode_macaroon`;
//! BD-092, S3(b)/S3(c), PO-PORT-1).
//!
//! Input: mode byte, then payload framed via `fmine_fuzz::shape` onto `FMNE` + `MAC1` + CRC-32C.
//! Every accepted macaroon must:
//! - decode identically on a second call;
//! - never carry an all-zero signature (`S3(b)`);
//! - re-encode via `encode_macaroon` to a frame that decodes back identically (and byte-identical
//!   when decoded from v1);
//! - survive `FmKeyRing::verify` without panicking.
#![no_main]

use fmine_authz::macaroon::{
    FmKeyRing, KeyId, MAC_FORMAT_MAGIC, SecretKey, decode_macaroon, encode_macaroon, is_all_zero,
};
use fmine_fuzz::shape;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    let version = if (mode / 3) % 2 == 0 { 1 } else { 0 };
    let bytes = shape(mode, MAC_FORMAT_MAGIC, version, rest);
    let first = decode_macaroon(&bytes);
    assert_eq!(first, decode_macaroon(&bytes));

    if let Ok(mac) = first {
        assert!(
            !is_all_zero(&mac.signature),
            "S3(b) zero signature admitted"
        );
        let re = encode_macaroon(&mac).expect("accepted macaroon must re-encode");
        assert_eq!(decode_macaroon(&re), Ok(mac.clone()));
        if bytes.len() >= 10 && bytes[8..10] == 1u16.to_le_bytes() {
            assert_eq!(re, bytes, "accepted non-canonical FMT-MAC-1 v1 frame");
        }
        let ring = FmKeyRing::new(
            KeyId::new("k-fuzz").expect("valid auth key id"),
            SecretKey::from_bytes([0x42; 32], "auth").expect("valid auth key"),
            KeyId::new("k-enc").expect("valid enc key id"),
            SecretKey::from_bytes([0x24; 32], "enc").expect("valid enc key"),
        )
        .expect("valid test keyring");
        let _ = ring.verify(&mac);
    }
});
