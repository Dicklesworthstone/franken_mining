//! Pure-Rust ZIP Central Directory reader, RFC 1951 DEFLATE inflater, and stored-ZIP writer
//! (`fmine_io::zip_inflate`; BD-073, BD-197, PO-PORT-1).
//!
//! Input: selector byte, then payload.
//! - Bit 0 == 0: raw untrusted archive bytes passed to `read_zip_entries`. Any accepted archive must decode
//!   deterministically, stay within `MAX_ENTRY_BYTES` and `MAX_ARCHIVE_BYTES`, and (when compact) round-trip
//!   byte-for-byte through `write_stored_zip` -> `read_zip_entries`.
//! - Bit 0 == 1: payload split on `0xFF` into `(name, body)` pairs (up to 32 unique UTF-8 names) packed with
//!   `write_stored_zip`. `read_zip_entries` must recover the exact map, and duplicating an entry name must be
//!   refused as `ZipError::InvalidArchive` (no duplicate-name smuggling).
#![no_main]

use std::collections::BTreeMap;

use fmine_io::zip_inflate::{
    MAX_ARCHIVE_BYTES, MAX_ENTRY_BYTES, ZipError, read_zip_entries, write_stored_zip,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    if selector & 1 == 0 {
        let first = read_zip_entries(rest);
        assert_eq!(first, read_zip_entries(rest));
        if let Ok(entries) = first {
            let mut total = 0usize;
            for bytes in entries.values() {
                assert!(bytes.len() <= MAX_ENTRY_BYTES);
                total = total.saturating_add(bytes.len());
            }
            assert!(total <= MAX_ARCHIVE_BYTES);
            if total <= (1 << 20) && entries.len() <= 256 {
                let pairs: Vec<(&str, &[u8])> = entries
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_slice()))
                    .collect();
                let packed = write_stored_zip(&pairs);
                assert_eq!(read_zip_entries(&packed), Ok(entries));
            }
        }
    } else {
        let mut expected: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut parts = rest.split(|&b| b == 0xFF);
        while expected.len() < 32 {
            let Some(raw_name) = parts.next() else {
                break;
            };
            let body = parts.next().unwrap_or(&[]);
            let Ok(name) = std::str::from_utf8(raw_name) else {
                continue;
            };
            if name.len() > usize::from(u16::MAX) || body.len() > (1 << 18) {
                continue;
            }
            expected
                .entry(name.to_string())
                .or_insert_with(|| body.to_vec());
        }
        let pairs: Vec<(&str, &[u8])> = expected
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        let packed = write_stored_zip(&pairs);
        assert_eq!(read_zip_entries(&packed).as_ref(), Ok(&expected));
        if let Some(&first_pair) = pairs.first() {
            let mut dup = pairs.clone();
            dup.push(first_pair);
            let bad = write_stored_zip(&dup);
            assert!(matches!(
                read_zip_entries(&bad),
                Err(ZipError::InvalidArchive(_))
            ));
        }
    }
});
