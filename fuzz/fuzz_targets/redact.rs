//! Redact-on-ingest PII scrubber and keyed pseudonymizer (`fmine_io::redact`; BD-292, BD-197, PO-PORT-1).
//!
//! Input: selector byte, then UTF-8 text. Checks:
//! - `scrub_free_text` is deterministic and strictly idempotent (`scrub_free_text(scrub(x)) == (scrub(x), 0)`);
//! - `pseudonymize_subject` is deterministic and always emits `psn_<16 lowercase hex>`;
//! - `redact_row_on_ingest` unconditionally replaces personal columns with `REDACTED_MARKER`, preserves
//!   registered physical numeric columns verbatim, and produces idempotent free-text output.
#![no_main]

use fmine_io::dialects::{
    ColumnBasis, ColumnSupport, PiiClass, ResolvedColumn, ResolvedCrs, ResolvedUnit,
};
use fmine_io::redact::{
    REDACTED_MARKER, pseudonymize_subject, redact_row_on_ingest, scrub_free_text,
};
use libfuzzer_sys::fuzz_target;

fn test_columns() -> [ResolvedColumn; 4] {
    [
        ResolvedColumn {
            column_name: "STAKEHOLDER_NAME".to_string(),
            unit: ResolvedUnit::None,
            basis: Some(ColumnBasis::None),
            support: Some(ColumnSupport::None),
            crs: ResolvedCrs::None,
            pii_class: PiiClass::PersonalRedact,
            undeclared_in_dialect: false,
        },
        ResolvedColumn {
            column_name: "NORTH".to_string(),
            unit: ResolvedUnit::Registered("m".to_string()),
            basis: Some(ColumnBasis::None),
            support: Some(ColumnSupport::PointCore),
            crs: ResolvedCrs::Registered("EPSG:32611".to_string()),
            pii_class: PiiClass::None,
            undeclared_in_dialect: false,
        },
        ResolvedColumn {
            column_name: "HOLEID".to_string(),
            unit: ResolvedUnit::None,
            basis: Some(ColumnBasis::None),
            support: Some(ColumnSupport::PointCore),
            crs: ResolvedCrs::None,
            pii_class: PiiClass::None,
            undeclared_in_dialect: false,
        },
        ResolvedColumn {
            column_name: "SUMMARY".to_string(),
            unit: ResolvedUnit::None,
            basis: Some(ColumnBasis::None),
            support: Some(ColumnSupport::None),
            crs: ResolvedCrs::None,
            pii_class: PiiClass::None,
            undeclared_in_dialect: false,
        },
    ]
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    let Ok(text) = std::str::from_utf8(rest) else {
        return;
    };

    // 1. Free-text scrubbing: determinism + strict idempotence.
    let (once, hits1) = scrub_free_text(text);
    assert_eq!(scrub_free_text(text), (once.clone(), hits1));
    let (twice, hits2) = scrub_free_text(&once);
    assert_eq!(twice, once, "scrub_free_text is not idempotent on {text:?}");
    assert_eq!(hits2, 0, "second scrub reported {hits2} hits on {once:?}");

    // 2. Keyed pseudonymizer format and determinism.
    let key = [selector; 32];
    let psn = pseudonymize_subject(&key, text);
    assert_eq!(psn, pseudonymize_subject(&key, text));
    assert_eq!(psn.len(), 20);
    let hex = psn.strip_prefix("psn_").expect("psn_ prefix");
    assert!(
        hex.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "non-hex pseudonym {psn}"
    );

    // 3. Row-level redaction across personal, physical, structured ID, and free-text columns.
    let mut parts = text.splitn(4, '\0');
    let raw_cells = vec![
        parts.next().unwrap_or("").to_string(),
        parts.next().unwrap_or("").to_string(),
        parts.next().unwrap_or("").to_string(),
        parts.next().unwrap_or("").to_string(),
    ];
    let cols = test_columns();
    let opt_key = (selector & 1 != 0).then_some(&key);
    let row = redact_row_on_ingest(0, &cols, &raw_cells, opt_key);
    assert_eq!(row, redact_row_on_ingest(0, &cols, &raw_cells, opt_key));
    assert_eq!(row.cells[0], REDACTED_MARKER);
    assert_eq!(row.cells[1], raw_cells[1]);
    assert_eq!(scrub_free_text(&row.cells[3]), (row.cells[3].clone(), 0));
});
