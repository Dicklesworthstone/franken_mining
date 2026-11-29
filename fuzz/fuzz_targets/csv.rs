//! The RFC 4180 CSV parser of the quarantine importer (`fmine_io::quarantine::parse_csv_rows`).
//!
//! Input: the text of a would-be CSV file (bytes that are not UTF-8 are skipped, as the importer refuses them).
//! Rows that are read must stay within the row cap, none may be all empty, and writing them back with every field
//! quoted must read back as the same rows. Every refusal must map to a registered code.
#![no_main]

use fmine_io::quarantine::{MAX_QUARANTINE_ROWS, parse_csv_rows};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let rows = match parse_csv_rows(text) {
        Ok(rows) => rows,
        Err(e) => {
            let _ = e.to_refusal();
            return;
        }
    };
    assert!(rows.len() <= MAX_QUARANTINE_ROWS + 1);
    assert!(rows.iter().all(|r| r.iter().any(|f| !f.is_empty())));
    let mut written = String::new();
    for row in &rows {
        let fields: Vec<String> = row
            .iter()
            .map(|f| format!("\"{}\"", f.replace('"', "\"\"")))
            .collect();
        written.push_str(&fields.join(","));
        written.push_str("\r\n");
    }
    assert_eq!(parse_csv_rows(&written).ok().as_ref(), Some(&rows));
});
