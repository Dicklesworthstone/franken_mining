//! CSV dialects parity with a pinned outside implementation (`BD-198`, `GATE-PORT-01`, plan §32.1–§32.2):
//! Python 3.15 stdlib `csv.reader(..., strict=True)` parsed nine CSV fixtures spanning every CSV dialect
//! registered in `registries/io_dialects.toml` plus RFC 4180 edge cases (CRLF/LF/CR-only, quoted commas,
//! doubled quotes, embedded newlines, UTF-8 BOM, no trailing newline, empty quoted fields, blank separator
//! rows, and strict post-quote / unterminated-quote refusals).
//!
//! `fixtures/fmine-io/python_csv_dialects.txt` holds both the raw bytes and Python's exact parsed rows
//! (capture record beside it). Every valid case must match Python cell-for-cell AND succeed through
//! `import_csv_through_quarantine` with `registries/io_dialects.toml`, pinning exact raw bytes (including
//! BOM) in `FMT-CAS-1`, preserving `UNREGISTERED` columns, and redacting every PII column on ingest.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use fmine_core::hash::sha256;
use fmine_io::dialects::{ColumnBasis, IoDialectRegistry, ResolvedCrs};
use fmine_io::quarantine::{
    MAX_QUARANTINE_ROWS, QuarantineError, import_csv_through_quarantine, parse_csv_rows,
};
use fmine_io::redact::REDACTED_MARKER;
use fmine_object::store::CasStore;
use fmine_registry::RegistryCatalog;

const FIXTURE: &str = include_str!("../../../fixtures/fmine-io/python_csv_dialects.txt");
const RECORD: &str =
    include_str!("../../../fixtures/fmine-io/python_csv_dialects.txt.capture.toml");

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("fmine-io-csv-oracle-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct CsvCase {
    name: String,
    dialect: String,
    raw: Vec<u8>,
    expect: String,
    want_rows: Vec<Vec<String>>,
}

fn unhex(text: &str) -> Vec<u8> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => panic!("not a lower-case hex digit: {c}"),
    };
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    assert!(rest.is_empty(), "odd hex length");
    pairs
        .iter()
        .map(|&[h, l]| digit(h) << 4 | digit(l))
        .collect()
}

fn parse_cases() -> Vec<CsvCase> {
    let mut lines = FIXTURE.lines().filter(|l| !l.starts_with('#'));
    let mut out = Vec::new();
    while let Some(head) = lines.next() {
        let parts: Vec<&str> = head.split(' ').collect();
        assert_eq!(parts[0], "csv", "expected csv header, got {parts:?}");
        let name = parts[1].to_string();
        let dialect = parts[2].to_string();
        let byte_len: usize = parts[3].parse().expect("byte len");
        let mut hex = String::new();
        while hex.len() < 2 * byte_len {
            hex.push_str(lines.next().expect("hex line"));
        }
        let raw = unhex(&hex);
        assert_eq!(raw.len(), byte_len, "{name} byte length");
        let expect = lines
            .next()
            .expect("expect line")
            .strip_prefix("expect ")
            .expect("expect prefix")
            .to_string();
        let mut want_rows = Vec::new();
        for line in lines.by_ref() {
            if line == "end" {
                break;
            }
            if let Some(rest) = line.strip_prefix("rows ") {
                let _count: usize = rest.parse().expect("row count");
            } else if let Some(rest) = line.strip_prefix("row ") {
                let mut toks = rest.split(' ');
                let ncols: usize = toks.next().expect("ncols").parse().expect("ncols u");
                let mut row = Vec::with_capacity(ncols);
                for tok in toks {
                    if tok == "-" {
                        row.push(String::new());
                    } else {
                        row.push(String::from_utf8(unhex(tok)).expect("utf8 cell"));
                    }
                }
                assert_eq!(row.len(), ncols, "{name} column count");
                want_rows.push(row);
            } else if line.starts_with("py_error ") {
                // Recorded Python csv.Error explanation; exact refusal variant checked below.
            } else {
                panic!("{name}: unexpected fixture line `{line}`");
            }
        }
        out.push(CsvCase {
            name,
            dialect,
            raw,
            expect,
            want_rows,
        });
    }
    out
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates")
        .parent()
        .expect("root")
        .to_path_buf()
}

#[test]
fn csv_dialects_match_python_stdlib_oracle_and_quarantine_semantics() {
    // 1. Verify pinned oracle fixture digest against its §33.2 capture record.
    let expected_digest = RECORD
        .lines()
        .find_map(|l| l.strip_prefix("outputs_digest = \"sha256:"))
        .and_then(|l| l.strip_suffix('"'))
        .expect("outputs_digest in capture record");
    assert_eq!(
        sha256(FIXTURE.as_bytes()).to_hex(),
        expected_digest,
        "CSV oracle fixture changed without updating python_csv_dialects.txt.capture.toml"
    );

    let root = workspace_root();
    let catalog = RegistryCatalog::load_from_root(&root).expect("load registry catalog");
    let reg_units: BTreeSet<String> = catalog.unit_symbols.iter().cloned().collect();
    let reg_crs: BTreeSet<String> = catalog.crs_codes.iter().cloned().collect();
    let dialects = IoDialectRegistry::load_from_root(&root).expect("load io_dialects");

    let tmp = TempDir::new("all-dialects");
    let store = CasStore::open(tmp.path()).expect("open cas");

    let cases = parse_cases();
    assert_eq!(cases.len(), 9);

    let mut covered_dialects = BTreeSet::new();
    let mut accepted_cases = 0usize;
    let mut refused_cases = 0usize;
    let mut total_cells_matched = 0usize;

    for case in &cases {
        let text = std::str::from_utf8(&case.raw).expect("valid utf8 fixture");
        let stripped = text.strip_prefix('\u{FEFF}').unwrap_or(text);

        if case.expect == "err_syntax" {
            let err = parse_csv_rows(stripped).expect_err(&format!(
                "{}: strict RFC 4180 syntax error must refuse",
                case.name
            ));
            assert!(
                matches!(err, QuarantineError::CsvSyntax { .. }),
                "{}: expected CsvSyntax, got {err:?}",
                case.name
            );
            assert_eq!(err.to_refusal().code, "FMINE-REF-208");

            let imp_err = import_csv_through_quarantine(
                &store,
                &dialects,
                &case.dialect,
                &case.raw,
                &reg_units,
                &reg_crs,
                None,
            )
            .expect_err("quarantine import must refuse malformed CSV syntax");
            assert!(matches!(imp_err, QuarantineError::CsvSyntax { .. }));
            refused_cases += 1;
            continue;
        }

        // Exact cell-for-cell parity with Python 3.15 stdlib csv.reader(strict=True).
        let got_rows = parse_csv_rows(stripped)
            .unwrap_or_else(|e| panic!("{}: parse_csv_rows failed: {e:?}", case.name));
        assert_eq!(
            got_rows, case.want_rows,
            "{}: CSV rows disagree with Python stdlib csv.reader(strict=True)",
            case.name
        );
        total_cells_matched += got_rows.iter().map(Vec::len).sum::<usize>();

        // Full quarantine-on-import verification through registries/io_dialects.toml + FMT-CAS-1.
        let report = import_csv_through_quarantine(
            &store,
            &dialects,
            &case.dialect,
            &case.raw,
            &reg_units,
            &reg_crs,
            None,
        )
        .unwrap_or_else(|e| panic!("{}: quarantine import failed: {e:?}", case.name));

        // Original bytes (including UTF-8 BOM when present) are preserved verbatim in CAS.
        assert_eq!(
            store
                .read_object(&report.source_cas_root)
                .expect("read CAS source"),
            case.raw,
            "{}: CAS bytes must match original input verbatim",
            case.name
        );
        assert_eq!(report.total_data_rows, case.want_rows.len() - 1);
        assert_eq!(
            report.admitted_rows.len() + report.rejected_rows.len(),
            report.total_data_rows,
            "{}: nothing may be silently dropped",
            case.name
        );
        assert!(
            report.rejected_rows.is_empty(),
            "{}: expected all synthetic dialect rows admitted, got rejections: {:?}",
            case.name,
            report.rejected_rows
        );

        // Dialect-specific invariants: BOM transparency, UNREGISTERED preservation, PII redaction.
        let col_map: BTreeMap<&str, _> = report
            .resolved_columns
            .iter()
            .map(|c| (c.column_name.as_str(), c))
            .collect();
        match case.name.as_str() {
            "acquire_collar_v1_utf8_bom_thousands" => {
                // UTF-8 BOM stripped before header lookup so HOLEID resolves cleanly (not UNREGISTERED!).
                assert!(
                    !col_map["HOLEID"].undeclared_in_dialect,
                    "UTF-8 BOM must not turn column 0 HOLEID into UNREGISTERED"
                );
                assert_eq!(
                    col_map["EAST"].crs,
                    ResolvedCrs::Registered("EPSG:32611".to_string())
                );
                assert_eq!(report.unregistered_columns, vec!["UNDECLARED_COL"]);
                assert!(report.total_columns_redacted >= 2);
                let debug_dump = format!("{report:?}");
                assert!(!debug_dump.contains("SYNTHETIC_GEO"));
            }
            "acquire_assay_v1_crlf_quotes" => {
                assert_eq!(report.unregistered_columns, vec!["EXTRA_NOTES"]);
                assert_eq!(got_rows[2][11], "line1\nline2");
                assert_eq!(report.admitted_rows[0].cells[5], "S-1001,A");
                assert_eq!(report.admitted_rows[0].cells[9], "FA50 \"fire assay\"");
                // Quarantine ingest scrubs free-text cells through `scrub_free_text`,
                // normalizing embedded newlines to spaces while keeping exact raw bytes in CAS.
                assert_eq!(report.admitted_rows[1].cells[11], "line1 line2");
                let debug_dump = format!("{report:?}");
                assert!(!debug_dump.contains("SYNTHETIC_CONTACT"));
            }
            "esia_stakeholder_v1_pii_redact" => {
                // All 4 personal_redact columns redacted on ingest across both rows.
                assert_eq!(report.total_columns_redacted, 8);
                for row in &report.admitted_rows {
                    assert_eq!(row.cells[1], REDACTED_MARKER);
                    assert_eq!(row.cells[2], REDACTED_MARKER);
                    assert_eq!(row.cells[3], REDACTED_MARKER);
                    assert_eq!(row.cells[4], REDACTED_MARKER);
                }
                let debug_dump = format!("{report:?}");
                for secret in [
                    "SYNTHETIC_NAME",
                    "SYNTHETIC, TWO",
                    "+1-555-0100",
                    "synthetic@example.test",
                    "two@example.test",
                    "18.92,-70.18",
                ] {
                    assert!(
                        !debug_dump.contains(secret),
                        "PII leaked in ESIA report: {secret}"
                    );
                }
            }
            "met_balance_shift_v1_wet_dry_basis" => {
                assert_eq!(col_map["DRY_TONNES"].basis, Some(ColumnBasis::Dry));
                assert_eq!(col_map["MOISTURE_PCT"].basis, Some(ColumnBasis::Wet));
                assert_eq!(col_map["HEAD_CU_PCT"].basis, Some(ColumnBasis::Dry));
                assert_eq!(report.unregistered_columns, vec!["SHIFT_NOTE"]);
            }
            _ => {}
        }

        covered_dialects.insert(case.dialect.clone());
        accepted_cases += 1;
    }

    // Verify all 6 CSV dialects registered in registries/io_dialects.toml were exercised.
    let expected_csv_dialects: BTreeSet<String> = [
        "acquire_assay_v1",
        "acquire_collar_v1",
        "acquire_survey_v1",
        "datamine_string_v1",
        "met_balance_shift_v1",
        "esia_stakeholder_v1",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(covered_dialects, expected_csv_dialects);
    assert_eq!((accepted_cases, refused_cases), (7, 2));
    assert!(total_cells_matched >= 100, "{total_cells_matched}");
}

#[test]
fn parse_csv_rows_enforces_row_budget_on_final_eof_row_without_trailing_newline() {
    // Regression test for EOF off-by-one: MAX_QUARANTINE_ROWS + 1 rows (header + 250,000 data rows)
    // is admitted; adding 1 more row WITHOUT a trailing newline MUST refuse with RowBudgetExceeded.
    let mut exact = String::with_capacity((MAX_QUARANTINE_ROWS + 2) * 2);
    for i in 0..=MAX_QUARANTINE_ROWS {
        if i > 0 {
            exact.push('\n');
        }
        exact.push('x');
    }
    let ok_rows = parse_csv_rows(&exact).expect("header + MAX_QUARANTINE_ROWS rows allowed");
    assert_eq!(ok_rows.len(), MAX_QUARANTINE_ROWS + 1);

    let mut over_eof = exact;
    over_eof.push_str("\nx"); // No trailing newline on row MAX_QUARANTINE_ROWS + 2
    let err = parse_csv_rows(&over_eof).expect_err("row past MAX_QUARANTINE_ROWS at EOF must fail");
    assert_eq!(
        err,
        QuarantineError::RowBudgetExceeded {
            limit: MAX_QUARANTINE_ROWS
        }
    );
    assert_eq!(err.to_refusal().code, "FMINE-REF-208");
}
