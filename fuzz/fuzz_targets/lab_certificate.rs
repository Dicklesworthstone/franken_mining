//! Lab certificate CAS ingest and digest/media-type verification (`fmine_io::lab_certificate`; BD-171, BD-197,
//! PO-PORT-1).
//!
//! Input: selector byte, then up to three NUL-delimited UTF-8 header fields (`certificate_id`, `lab`,
//! `media_type`) followed by raw certificate bytes (capped at 256 KiB per iteration). Uses a single per-process
//! scratch directory wiped after each iteration so disk usage stays O(1). Verifies:
//! - empty bytes refuse with `CertificateError::Empty`;
//! - a 1-bit-corrupted stated SHA-256 refuses with `CertificateError::DigestMismatch` without publishing;
//! - every accepted certificate verifies back to its exact byte length, re-ingests idempotently to the same CAS
//!   root, and refuses a tampered digest or media type.
#![no_main]

use std::path::PathBuf;
use std::sync::OnceLock;

use fmine_core::hash::sha256;
use fmine_evidence::RefusalCode;
use fmine_io::lab_certificate::{
    CertificateError, CertificateOriginal, ingest_certificate, verify_certificate,
};
use fmine_object::store::CasStore;
use libfuzzer_sys::fuzz_target;

const MAX_FUZZ_CERT_BYTES: usize = 256 * 1024;

fn scratch_dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        std::env::temp_dir().join(format!("fmine-fuzz-lab-cert-{}", std::process::id()))
    })
}

fn take_cstr(slice: &[u8]) -> (&str, &[u8]) {
    let split = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    let head = std::str::from_utf8(&slice[..split]).unwrap_or("invalid");
    let tail = if split < slice.len() {
        &slice[split + 1..]
    } else {
        &[]
    };
    (head, tail)
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    let (cert_id, rest) = take_cstr(rest);
    let (lab, rest) = take_cstr(rest);
    let (media_type, bytes) = take_cstr(rest);
    let bytes = &bytes[..bytes.len().min(MAX_FUZZ_CERT_BYTES)];

    let dir = scratch_dir();
    let _ = std::fs::remove_dir_all(dir);
    let Ok(store) = CasStore::open(dir) else {
        return;
    };

    let actual_digest = sha256(bytes);
    let mut wrong_digest = actual_digest;
    wrong_digest.0[0] ^= 1;

    let stated = match selector % 3 {
        0 => None,
        1 => Some(actual_digest),
        _ => Some(wrong_digest),
    };
    let issued_at_ns = i64::from(selector) * 1_000_000_000;
    let original = CertificateOriginal {
        certificate_id: cert_id,
        lab,
        media_type,
        issued_at_ns,
        bytes,
        stated_sha256: stated,
    };

    match ingest_certificate(&store, &original) {
        Ok(ingested) => {
            assert!(!bytes.is_empty());
            assert_ne!(selector % 3, 2, "mismatched stated_sha256 must be refused");
            assert_eq!(ingested.total_bytes, bytes.len() as u64);
            assert_eq!(
                verify_certificate(&store, &ingested.record),
                Ok(bytes.len() as u64)
            );

            // Idempotent re-ingest produces identical record and CAS root.
            let again = ingest_certificate(&store, &original).expect("re-ingest must succeed");
            assert_eq!(again.record, ingested.record);

            // Tampered record digest is refused.
            let mut bad_digest_rec = ingested.record.clone();
            bad_digest_rec.original_sha256.0[0] ^= 1;
            assert!(matches!(
                verify_certificate(&store, &bad_digest_rec),
                Err(CertificateError::DigestMismatch { .. })
            ));

            // Tampered media type is refused.
            let mut bad_media_rec = ingested.record;
            bad_media_rec.media_type.push_str("+tampered");
            assert!(matches!(
                verify_certificate(&store, &bad_media_rec),
                Err(CertificateError::MediaTypeMismatch { .. })
            ));
        }
        Err(err) => {
            if bytes.is_empty() {
                assert!(matches!(err, CertificateError::Empty { .. }));
            } else if selector % 3 == 2 {
                assert!(matches!(err, CertificateError::DigestMismatch { .. }));
            }
            let refusal = err.to_refusal();
            assert!(
                RefusalCode::parse(refusal.code).is_some(),
                "unregistered refusal code {}",
                refusal.code
            );
        }
    }

    let _ = std::fs::remove_dir_all(dir);
});
