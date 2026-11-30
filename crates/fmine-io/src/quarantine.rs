//! Determinism: Exact
//!
//! Quarantine-on-import pipeline and structured import reports (`BD-185`, plan §32.1).
//!
//! Pipeline:
//! 1. Store raw original bytes in `FMT-CAS-1` (`CasStore`, root-last) so every admitted record and
//!    every rejected row cites `source_cas_root` and `source_sha256`.
//! 2. Enforce byte and row budgets while parsing pure-Rust RFC 4180 CSV.
//! 3. Resolve every header column through `registries/io_dialects.toml` (`PO-PORT-3`), keeping
//!    undeclared or unknown units explicitly `UNREGISTERED_UNIT` (`FMINE-REF-107`).
//! 4. Redact personal columns & inline PII on ingest (`BD-292`, §31.2).
//! 5. Classify every data row into admitted or quarantined — nothing is silently dropped, and every
//!    [`RejectedRow`] carries its 1-based row number, column, raw value, registered `FMINE-REF-*`
//!    code, explanation, and fix.

use std::collections::BTreeSet;
use std::fmt;

use fmine_core::codec::Encoder;
use fmine_core::hash::{Digest32, sha256};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_object::cas::{CasError, CasManifest, DEFAULT_CHUNK_BYTES};
use fmine_object::store::CasStore;
use fmine_units::UNREGISTERED_UNIT;

use crate::dialects::{DialectError, IoDialectRegistry, ResolvedColumn, ResolvedUnit};
use crate::redact::{REDACTED_MARKER, RedactionSummary, redact_row_on_ingest, scrub_free_text};
use crate::xlsx::{CellValue, Workbook};

/// Hard quarantine byte cap (32 MiB) preventing unbounded allocation on adversarial inputs (`PO-PORT-1`).
pub const MAX_QUARANTINE_BYTES: usize = 32 * 1024 * 1024;
/// Hard quarantine row cap (250,000 rows per import batch).
pub const MAX_QUARANTINE_ROWS: usize = 250_000;

/// Where an importer keeps the original bytes before it parses them (step 1): one `FMT-CAS-1` object,
/// published root-last, whose manifest every report cites. Sealed: [`CasStore`] is the only store in a
/// product build. The `fuzzing` feature, enabled only by the fuzz workspace, adds [`DigestOnlyStore`].
pub trait SourceStore: sealed::Sealed {
    /// Persists `bytes` as one object of `media_type` and returns its published manifest.
    fn persist_source(&self, media_type: &str, bytes: &[u8]) -> Result<CasManifest, CasError>;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for fmine_object::store::CasStore {}
    #[cfg(feature = "fuzzing")]
    impl Sealed for super::DigestOnlyStore {}
}

impl SourceStore for CasStore {
    fn persist_source(&self, media_type: &str, bytes: &[u8]) -> Result<CasManifest, CasError> {
        let staged = self.stage_object(media_type, bytes, DEFAULT_CHUNK_BYTES)?;
        self.publish_staged(&staged)
    }
}

/// Computes the manifest a [`CasStore`] would publish for the same bytes, writing nothing. For fuzz
/// targets only: through a real store, a 24 h run would write one object per novel input.
#[cfg(feature = "fuzzing")]
#[derive(Clone, Copy, Debug, Default)]
pub struct DigestOnlyStore;

#[cfg(feature = "fuzzing")]
impl SourceStore for DigestOnlyStore {
    fn persist_source(&self, media_type: &str, bytes: &[u8]) -> Result<CasManifest, CasError> {
        digest_only_manifest(media_type, bytes)
    }
}

/// The manifest `CasStore::stage_object` builds before it writes anything; the tests hold it equal
/// to the one `CasStore` publishes.
#[cfg(any(test, feature = "fuzzing"))]
fn digest_only_manifest(media_type: &str, bytes: &[u8]) -> Result<CasManifest, CasError> {
    let refs = fmine_object::cas::chunk_bytes(bytes, DEFAULT_CHUNK_BYTES)?
        .into_iter()
        .map(|(r, _)| r)
        .collect();
    CasManifest::from_chunks(media_type, DEFAULT_CHUNK_BYTES as u32, refs)
}

/// One admitted row leaving quarantine (with any PII already redacted on ingest).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmittedRow {
    pub row_index: usize,
    pub cells: Vec<String>,
    pub redactions: RedactionSummary,
    pub subject_pseudonym: Option<String>,
}

/// One rejected/quarantined row with a structured explanation (nothing silently dropped, §32.1).
/// Unvalidated text stays in the original CAS object; rejection diagnostics redact it on export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedRow {
    pub row_index: usize,
    pub column: String,
    pub raw_value: String,
    pub code: &'static str,
    pub explanation: String,
    pub fix: &'static str,
}

/// Complete deterministic import report binding the CAS-ingested source bytes, resolved columns,
/// admitted rows, and every rejected row with its explanation (`BD-185`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub dialect_id: String,
    pub source_cas_root: Digest32,
    pub source_sha256: String,
    pub source_bytes: u64,
    pub resolved_columns: Vec<ResolvedColumn>,
    pub unregistered_columns: Vec<String>,
    pub total_data_rows: usize,
    pub admitted_rows: Vec<AdmittedRow>,
    pub rejected_rows: Vec<RejectedRow>,
    pub total_columns_redacted: usize,
    pub total_inline_pii_scrubbed: usize,
    pub report_digest: Digest32,
}

/// Errors that abort quarantine import before per-row classification (e.g. budget overrun, CAS failure).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuarantineError {
    ByteBudgetExceeded { actual: usize, limit: usize },
    RowBudgetExceeded { limit: usize },
    CsvSyntax { line: usize, detail: String },
    XlsxParse { detail: String },
    SheetNotFound { sheet: String },
    EmptyInput,
    Dialect(DialectError),
    Cas(CasError),
}

impl QuarantineError {
    #[must_use]
    pub fn to_refusal(&self) -> Refusal {
        match self {
            Self::Cas(e) => e.to_refusal(),
            _ => Refusal::new(
                RefusalCode::SourceCellUnusable208,
                scrub_free_text(&self.to_string()).0,
            ),
        }
    }
}

impl fmt::Display for QuarantineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ByteBudgetExceeded { actual, limit } => {
                write!(
                    f,
                    "import size {actual} bytes exceeds quarantine budget {limit}"
                )
            }
            Self::RowBudgetExceeded { limit } => {
                write!(f, "import row count exceeds quarantine budget {limit}")
            }
            Self::CsvSyntax { line, detail } => {
                write!(f, "CSV syntax error at line {line}: {detail}")
            }
            Self::XlsxParse { detail } => {
                write!(f, "XLSX parse error: {detail}")
            }
            Self::SheetNotFound { sheet } => {
                write!(f, "visible worksheet '{sheet}' not found in workbook")
            }
            Self::EmptyInput => write!(f, "import contains no header row"),
            Self::Dialect(e) => write!(f, "dialect error: {e}"),
            Self::Cas(e) => write!(f, "CAS quarantine error: {e}"),
        }
    }
}

impl std::error::Error for QuarantineError {}

/// Runs the §32.1 quarantine-on-import pipeline over raw CSV bytes, persisting the original bytes
/// into `store` (`FMT-CAS-1`, root-last) and returning an [`ImportReport`] explaining every rejection.
#[allow(clippy::too_many_arguments)]
pub fn import_csv_through_quarantine(
    store: &impl SourceStore,
    dialects: &IoDialectRegistry,
    dialect_id: &str,
    raw_bytes: &[u8],
    registered_units: &BTreeSet<String>,
    registered_crs: &BTreeSet<String>,
    privacy_officer_key: Option<&[u8; 32]>,
) -> Result<ImportReport, QuarantineError> {
    if raw_bytes.len() > MAX_QUARANTINE_BYTES {
        return Err(QuarantineError::ByteBudgetExceeded {
            actual: raw_bytes.len(),
            limit: MAX_QUARANTINE_BYTES,
        });
    }

    // Step 1: persist immutable original bytes into FMT-CAS-1 BEFORE parsing.
    let source_sha256 = sha256(raw_bytes).to_hex();
    let manifest = store
        .persist_source("text/csv", raw_bytes)
        .map_err(QuarantineError::Cas)?;

    // Step 2: decode UTF-8 (stripping a leading UTF-8 BOM if present while retaining exact raw bytes
    // in FMT-CAS-1) and parse RFC 4180 CSV under row budget.
    let text = std::str::from_utf8(raw_bytes).map_err(|_| QuarantineError::CsvSyntax {
        line: 1,
        detail: "invalid UTF-8 bytes".to_string(),
    })?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let rows = parse_csv_rows(text)?;
    let Some((header_row, data_rows)) = rows.split_first() else {
        return Err(QuarantineError::EmptyInput);
    };
    let numbered_rows: Vec<(usize, Vec<String>)> = data_rows
        .iter()
        .enumerate()
        .map(|(idx, row)| (idx + 2, row.clone()))
        .collect();

    classify_tabular_rows(
        dialects,
        dialect_id,
        manifest.root_digest,
        source_sha256,
        manifest.total_bytes,
        header_row,
        &numbered_rows,
        registered_units,
        registered_crs,
        privacy_officer_key,
    )
}

/// Runs the §32.1 quarantine-on-import pipeline over raw `.xlsx` workbook bytes (`BD-187`),
/// persisting the original workbook bytes into `store` (`FMT-CAS-1`, root-last) and classifying
/// every row of the named visible worksheet (or the first visible worksheet when `sheet_name` is
/// `None`) through the exact same dialect/validation/redaction pipeline as CSV.
#[allow(clippy::too_many_arguments)]
pub fn import_xlsx_sheet_through_quarantine(
    store: &impl SourceStore,
    dialects: &IoDialectRegistry,
    dialect_id: &str,
    raw_bytes: &[u8],
    sheet_name: Option<&str>,
    registered_units: &BTreeSet<String>,
    registered_crs: &BTreeSet<String>,
    privacy_officer_key: Option<&[u8; 32]>,
) -> Result<ImportReport, QuarantineError> {
    if raw_bytes.len() > MAX_QUARANTINE_BYTES {
        return Err(QuarantineError::ByteBudgetExceeded {
            actual: raw_bytes.len(),
            limit: MAX_QUARANTINE_BYTES,
        });
    }

    // Step 1: persist immutable original .xlsx bytes into FMT-CAS-1 BEFORE parsing.
    let source_sha256 = sha256(raw_bytes).to_hex();
    let manifest = store
        .persist_source(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            raw_bytes,
        )
        .map_err(QuarantineError::Cas)?;

    // Step 2: parse workbook via own pure-Rust OOXML reader (no fp-io; BD-187).
    let wb = Workbook::from_bytes("quarantine.xlsx", raw_bytes).map_err(|e| {
        QuarantineError::XlsxParse {
            detail: e.to_string(),
        }
    })?;
    let sheet = match sheet_name {
        Some(name) => wb.sheets.iter().find(|s| s.name == name).ok_or_else(|| {
            QuarantineError::SheetNotFound {
                sheet: name.to_string(),
            }
        })?,
        None => wb.sheets.first().ok_or(QuarantineError::EmptyInput)?,
    };

    // Group non-empty rows by 1-based worksheet row number (BTreeMap keeps deterministic row order).
    let mut rows_by_num: std::collections::BTreeMap<u32, Vec<(u32, String)>> =
        std::collections::BTreeMap::new();
    for (&(r, c), cell) in &sheet.cells_by_coord {
        let rendered = match &cell.value {
            CellValue::Number(v) => cell.number_text.clone().unwrap_or_else(|| format!("{v}")),
            CellValue::Placeholder(s) | CellValue::FormulaError(s) | CellValue::Text(s) => {
                s.clone()
            }
        };
        rows_by_num.entry(r).or_default().push((c, rendered));
    }

    let mut row_iter = rows_by_num.into_iter();
    let Some((_hdr_row_num, hdr_cells)) = row_iter.next() else {
        return Err(QuarantineError::EmptyInput);
    };
    let header_width = hdr_cells
        .iter()
        .map(|(c, _)| *c as usize)
        .max()
        .unwrap_or(0);
    if header_width == 0 {
        return Err(QuarantineError::EmptyInput);
    }
    let mut header_row = vec![String::new(); header_width];
    for (c, val) in hdr_cells {
        if let Some(slot) = header_row.get_mut((c as usize).saturating_sub(1)) {
            *slot = val;
        }
    }

    let mut numbered_rows = Vec::new();
    for (row_num, cells) in row_iter {
        if numbered_rows.len() >= MAX_QUARANTINE_ROWS {
            return Err(QuarantineError::RowBudgetExceeded {
                limit: MAX_QUARANTINE_ROWS,
            });
        }
        let max_col = cells.iter().map(|(c, _)| *c as usize).max().unwrap_or(0);
        let row_width = max_col.max(header_width);
        let mut row_vec = vec![String::new(); row_width];
        for (c, val) in cells {
            if let Some(slot) = row_vec.get_mut((c as usize).saturating_sub(1)) {
                *slot = val;
            }
        }
        numbered_rows.push((row_num as usize, row_vec));
    }

    classify_tabular_rows(
        dialects,
        dialect_id,
        manifest.root_digest,
        source_sha256,
        manifest.total_bytes,
        &header_row,
        &numbered_rows,
        registered_units,
        registered_crs,
        privacy_officer_key,
    )
}

#[allow(clippy::too_many_arguments)]
fn classify_tabular_rows(
    dialects: &IoDialectRegistry,
    dialect_id: &str,
    source_cas_root: Digest32,
    source_sha256: String,
    source_bytes: u64,
    header_row: &[String],
    data_rows: &[(usize, Vec<String>)],
    registered_units: &BTreeSet<String>,
    registered_crs: &BTreeSet<String>,
    privacy_officer_key: Option<&[u8; 32]>,
) -> Result<ImportReport, QuarantineError> {
    // Step 3: resolve every header column via io_dialects.toml (Undeclared -> UNREGISTERED).
    let resolved_columns = dialects
        .resolve_headers(dialect_id, header_row, registered_units, registered_crs)
        .map_err(QuarantineError::Dialect)?;
    let unregistered_columns: Vec<String> = resolved_columns
        .iter()
        .filter(|c| {
            c.undeclared_in_dialect
                || matches!(c.unit, ResolvedUnit::Unregistered { .. })
                || c.registration_refusal().is_some()
        })
        .map(|c| c.column_name.clone())
        .collect();

    let mut admitted_rows = Vec::new();
    let mut rejected_rows = Vec::new();
    let mut total_columns_redacted = 0usize;
    let mut total_inline_pii_scrubbed = 0usize;

    // Step 4 & 5: validate each row against dialect rules, redact PII on ingest, never drop silently.
    for (row_index_ref, raw_row) in data_rows {
        let row_index = *row_index_ref;
        if raw_row.len() != header_row.len() {
            let r = Refusal::new(
                RefusalCode::SourceCellUnusable208,
                format!(
                    "expected {} columns, found {}",
                    header_row.len(),
                    raw_row.len()
                ),
            );
            rejected_rows.push(RejectedRow {
                row_index,
                column: "<row>".to_string(),
                // With a width mismatch even the alignment of personal columns is unknown.
                raw_value: REDACTED_MARKER.to_string(),
                code: r.code,
                explanation: r.what,
                fix: r.fix,
            });
            continue;
        }

        // Validate physical/numeric columns (any column with a registered physical unit) and catch
        // Excel formula error residues (`#REF!`, `#DIV/0!`, `#VALUE!`, `#N/A`, `#NAME?`).
        let mut row_rejection: Option<RejectedRow> = None;
        for (col_idx, cell) in raw_row.iter().enumerate() {
            let col = &resolved_columns[col_idx];
            let trimmed = cell.trim();

            if is_formula_error(trimmed) {
                let r = Refusal::new(
                    RefusalCode::SourceCellUnusable208,
                    format!(
                        "formula error residue '{trimmed}' in column '{}'",
                        col.column_name
                    ),
                );
                row_rejection = Some(RejectedRow {
                    row_index,
                    column: col.column_name.clone(),
                    raw_value: trimmed.to_string(),
                    code: r.code,
                    explanation: r.what,
                    fix: r.fix,
                });
                break;
            }

            if let ResolvedUnit::Registered(unit_code) = &col.unit {
                if trimmed.is_empty()
                    || is_placeholder_token(trimmed)
                    || (matches!(
                        unit_code.as_str(),
                        "g_per_t" | "wt_pct" | "oz_per_st" | "mass_fraction"
                    ) && is_censored_below_dl(trimmed))
                {
                    continue;
                }
                match parse_strict_decimal(trimmed) {
                    Some(val) => {
                        if !val.is_finite() {
                            let r = Refusal::new(
                                RefusalCode::OutsidePhysicalDomain109,
                                format!("non-finite numeric value in '{}'", col.column_name),
                            );
                            row_rejection = Some(RejectedRow {
                                row_index,
                                column: col.column_name.clone(),
                                raw_value: trimmed.to_string(),
                                code: r.code,
                                explanation: r.what,
                                fix: r.fix,
                            });
                            break;
                        }
                        if matches!(
                            unit_code.as_str(),
                            "g_per_t" | "wt_pct" | "t" | "kt" | "Mt" | "oz_t"
                        ) && val < 0.0
                        {
                            let r = Refusal::new(
                                RefusalCode::OutsidePhysicalDomain109,
                                format!(
                                    "negative physical quantity '{trimmed}' ({unit_code}) in column '{}'",
                                    col.column_name
                                ),
                            );
                            row_rejection = Some(RejectedRow {
                                row_index,
                                column: col.column_name.clone(),
                                raw_value: trimmed.to_string(),
                                code: r.code,
                                explanation: r.what,
                                fix: r.fix,
                            });
                            break;
                        }
                    }
                    None => {
                        let r = Refusal::new(
                            RefusalCode::SourceCellUnusable208,
                            format!(
                                "non-numeric or malformed decimal token in physical column '{}' ({unit_code}); inspect the original source row",
                                col.column_name
                            ),
                        );
                        row_rejection = Some(RejectedRow {
                            row_index,
                            column: col.column_name.clone(),
                            raw_value: REDACTED_MARKER.to_string(),
                            code: r.code,
                            explanation: r.what,
                            fix: r.fix,
                        });
                        break;
                    }
                }
            } else if let ResolvedUnit::Unregistered { declared } = &col.unit
                && !trimmed.is_empty()
                && !is_placeholder_token(trimmed)
                && parse_strict_decimal(trimmed).is_some()
            {
                let r = Refusal::new(
                    RefusalCode::UndeclaredUnitBasisOrTz107,
                    format!(
                        "numeric value in undeclared/unregistered column '{}' ({UNREGISTERED_UNIT}, declared '{declared}'); inspect the original source row",
                        col.column_name
                    ),
                );
                row_rejection = Some(RejectedRow {
                    row_index,
                    column: col.column_name.clone(),
                    raw_value: REDACTED_MARKER.to_string(),
                    code: r.code,
                    explanation: r.what,
                    fix: r.fix,
                });
                break;
            }
        }

        if let Some(rej) = row_rejection {
            rejected_rows.push(rej);
        } else {
            let redacted =
                redact_row_on_ingest(row_index, &resolved_columns, raw_row, privacy_officer_key);
            total_columns_redacted += redacted.summary.columns_redacted;
            total_inline_pii_scrubbed += redacted.summary.inline_tokens_scrubbed;
            admitted_rows.push(AdmittedRow {
                row_index,
                cells: redacted.cells,
                redactions: redacted.summary,
                subject_pseudonym: redacted.subject_pseudonym,
            });
        }
    }

    // Header text can itself contain contact details. Failure paths get the same inline redaction
    // as admitted text; the immutable source remains available at the row locator in CAS.
    for rejection in &mut rejected_rows {
        rejection.column = scrub_free_text(&rejection.column).0;
        rejection.explanation = scrub_free_text(&rejection.explanation).0;
    }

    let report_digest = compute_report_digest(
        dialect_id,
        &source_cas_root,
        &source_sha256,
        admitted_rows.len(),
        &rejected_rows,
    );

    Ok(ImportReport {
        dialect_id: dialect_id.to_string(),
        source_cas_root,
        source_sha256,
        source_bytes,
        resolved_columns,
        unregistered_columns,
        total_data_rows: data_rows.len(),
        admitted_rows,
        rejected_rows,
        total_columns_redacted,
        total_inline_pii_scrubbed,
        report_digest,
    })
}

fn is_formula_error(s: &str) -> bool {
    matches!(
        s,
        "#REF!" | "#DIV/0!" | "#VALUE!" | "#NAME?" | "#N/A" | "#NUM!" | "#NULL!"
    )
}

fn is_placeholder_token(s: &str) -> bool {
    matches!(
        s,
        "-" | "—" | "N/A" | "n/a" | "NA" | "<DL" | "BDL" | "NS" | "NSS" | "SNR" | "IS"
    )
}

/// Returns `true` for left-censored below-detection-limit assay tokens such as `<0.005` or `<0.01`,
/// where the numeric limit after `<` is strictly positive and finite.
fn is_censored_below_dl(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('<') else {
        return false;
    };
    let rest = rest.trim();
    if rest.starts_with('-') || rest.starts_with('+') {
        return false;
    }
    parse_strict_decimal(rest).is_some_and(|v| v.is_finite() && v > 0.0)
}

/// DESIGN (BD-188): a comma is a grouping separator only in the integer part, with three digits
/// in every group after the first. A decimal comma is never inferred from an export.
pub(crate) fn normalize_decimal(s: &str) -> Option<String> {
    let body = s
        .strip_prefix('-')
        .or_else(|| s.strip_prefix('+'))
        .unwrap_or(s);
    let (integer, fraction) = body.split_once('.').unwrap_or((body, ""));
    if !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if integer.contains(',') {
        let mut groups = integer.split(',');
        let first = groups.next()?;
        if first.is_empty()
            || first.len() > 3
            || !first.bytes().all(|b| b.is_ascii_digit())
            || !groups.all(|group| group.len() == 3 && group.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
    } else if !integer.bytes().all(|b| b.is_ascii_digit())
        || (integer.is_empty() && fraction.is_empty())
    {
        return None;
    }
    Some(s.replace(',', ""))
}

fn parse_strict_decimal(s: &str) -> Option<f64> {
    normalize_decimal(s)?.parse::<f64>().ok()
}

/// Pure-Rust RFC 4180 CSV parser bounded by [`MAX_QUARANTINE_ROWS`]: the decoder step of
/// [`import_csv_through_quarantine`], public so the `csv` fuzz target can run it without a CAS store.
/// Rows whose fields are all empty are skipped; a quote opens a quoted field only at a field's start.
pub fn parse_csv_rows(text: &str) -> Result<Vec<Vec<String>>, QuarantineError> {
    let mut rows = Vec::new();
    let mut current_row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut field_quoted = false;
    let mut line_no = 1usize;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                if ch == '\n' {
                    line_no += 1;
                }
                field.push(ch);
            }
        } else {
            match ch {
                ',' => {
                    current_row.push(std::mem::take(&mut field));
                    field_quoted = false;
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    current_row.push(std::mem::take(&mut field));
                    field_quoted = false;
                    if !current_row.iter().all(|c| c.is_empty()) {
                        rows.push(std::mem::take(&mut current_row));
                        if rows.len() > MAX_QUARANTINE_ROWS + 1 {
                            return Err(QuarantineError::RowBudgetExceeded {
                                limit: MAX_QUARANTINE_ROWS,
                            });
                        }
                    } else {
                        current_row.clear();
                    }
                    line_no += 1;
                }
                '\n' => {
                    current_row.push(std::mem::take(&mut field));
                    field_quoted = false;
                    if !current_row.iter().all(|c| c.is_empty()) {
                        rows.push(std::mem::take(&mut current_row));
                        if rows.len() > MAX_QUARANTINE_ROWS + 1 {
                            return Err(QuarantineError::RowBudgetExceeded {
                                limit: MAX_QUARANTINE_ROWS,
                            });
                        }
                    } else {
                        current_row.clear();
                    }
                    line_no += 1;
                }
                _ if field_quoted => {
                    return Err(QuarantineError::CsvSyntax {
                        line: line_no,
                        detail: "unexpected character after closing quote".to_string(),
                    });
                }
                '"' if field.is_empty() => {
                    in_quotes = true;
                    field_quoted = true;
                }
                other => field.push(other),
            }
        }
    }

    if in_quotes {
        return Err(QuarantineError::CsvSyntax {
            line: line_no,
            detail: "unterminated quoted field".to_string(),
        });
    }
    if !field.is_empty() || !current_row.is_empty() {
        current_row.push(field);
        if !current_row.iter().all(|c| c.is_empty()) {
            rows.push(current_row);
            if rows.len() > MAX_QUARANTINE_ROWS + 1 {
                return Err(QuarantineError::RowBudgetExceeded {
                    limit: MAX_QUARANTINE_ROWS,
                });
            }
        }
    }
    Ok(rows)
}

fn compute_report_digest(
    dialect_id: &str,
    cas_root: &Digest32,
    sha256_hex: &str,
    admitted: usize,
    rejected: &[RejectedRow],
) -> Digest32 {
    let mut enc = Encoder::new_frame(*b"IMPR", 1);
    enc.put_str(dialect_id);
    enc.put_fixed(&cas_root.0);
    enc.put_str(sha256_hex);
    enc.put_u64(admitted as u64);
    enc.put_u64(rejected.len() as u64);
    for r in rejected {
        enc.put_u64(r.row_index as u64);
        enc.put_str(&r.column);
        enc.put_str(&r.raw_value);
        enc.put_str(r.code);
        enc.put_str(&r.explanation);
    }
    sha256(&enc.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_registry::RegistryCatalog;
    use std::fs;
    use std::path::PathBuf;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root")
            .to_path_buf()
    }

    #[test]
    fn test_decimal_grouping_is_validated_before_numeric_conversion() {
        for (raw, expected) in [
            ("1,234.5", 1234.5),
            ("-1,000", -1000.0),
            ("+12,345,678.25", 12_345_678.25),
            ("500000", 500_000.0),
            (".5", 0.5),
            ("1.", 1.0),
        ] {
            assert_eq!(parse_strict_decimal(raw), Some(expected), "{raw}");
        }
        for raw in [
            "1,25",
            "1,,250",
            ",125",
            "125,",
            "1234,567",
            "1,234.5,0",
            "1.2.3",
            "1e3",
        ] {
            assert_eq!(parse_strict_decimal(raw), None, "{raw}");
        }
        assert!(is_censored_below_dl("<1,234.5"));
        assert!(!is_censored_below_dl("<1,25"));
    }

    #[test]
    fn test_malformed_decimals_refuse_and_rejected_rows_keep_personal_text_in_cas() {
        let root = workspace_root();
        let catalog = RegistryCatalog::load_from_root(&root).expect("catalog");
        let units = catalog.unit_symbols.iter().cloned().collect();
        let crs = catalog.crs_codes.iter().cloned().collect();
        let dialects = IoDialectRegistry::load_from_root(&root).expect("dialects");
        let dir = std::env::temp_dir().join(format!(
            "fmine-io-quarantine-rejection-redaction-{}",
            std::process::id()
        ));
        let store = CasStore::open(&dir).expect("open cas");
        let csv = b"HOLEID,EAST,NORTH,RL,MAXDEPTH,GEOLOGIST,UNDECLARED\n\
D1,\"500,000\",\"4,500,000\",1500,100,SYNTHETIC_PERSON,\n\
D2,\"1,25\",4500000,1500,100,SYNTHETIC_PERSON,\n\
D3,private@example.test,4500000,1500,100,SYNTHETIC_PERSON,\n\
D4,500000,4500000,1500,100,SYNTHETIC_PERSON,,private@example.test\n\
D5,500000,4500000,1500,100,SYNTHETIC_PERSON,123456789\n";
        let report = import_csv_through_quarantine(
            &store,
            &dialects,
            "acquire_collar_v1",
            csv,
            &units,
            &crs,
            None,
        )
        .expect("row-specific report");
        assert_eq!(report.total_data_rows, 5);
        assert_eq!(report.admitted_rows.len(), 1);
        assert_eq!(report.admitted_rows[0].cells[1], "500,000");
        assert_eq!(report.admitted_rows[0].cells[2], "4,500,000");
        assert_eq!(report.rejected_rows.len(), 4);
        assert_eq!(report.rejected_rows[0].row_index, 3);
        assert_eq!(report.rejected_rows[0].column, "EAST");
        assert_eq!(report.rejected_rows[0].code, "FMINE-REF-208");
        assert_eq!(report.rejected_rows[3].code, "FMINE-REF-107");
        assert!(
            report
                .rejected_rows
                .iter()
                .all(|row| row.raw_value == REDACTED_MARKER)
        );
        let exported = format!("{report:?}");
        for private_text in ["SYNTHETIC_PERSON", "private@example.test", "123456789"] {
            assert!(!exported.contains(private_text), "{private_text}");
        }
        let missing_sheet = QuarantineError::SheetNotFound {
            sheet: "private@example.test".into(),
        }
        .to_refusal();
        assert!(!missing_sheet.what.contains("private@example.test"));
        assert_eq!(
            store.read_object(&report.source_cas_root).expect("source"),
            csv
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The fuzz targets' `DigestOnlyStore` cites the root a real import would publish: the same
    /// manifest for empty input, one byte, one chunk exactly and one byte past it.
    #[test]
    fn test_digest_only_manifest_equals_the_published_manifest() {
        let dir = std::env::temp_dir().join(format!("fmine-io-digest-only-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = CasStore::open(&dir).expect("open cas");
        for len in [0, 1, DEFAULT_CHUNK_BYTES, DEFAULT_CHUNK_BYTES + 1] {
            let bytes: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            assert_eq!(
                digest_only_manifest("text/csv", &bytes),
                store.persist_source("text/csv", &bytes),
                "{len} bytes"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// BD-185 done-when: rejected rows are explained with exact row index, column, raw value,
    /// registered FMINE-REF code and fix; original bytes live in CAS; nothing is silently dropped.
    #[test]
    fn test_quarantine_import_explains_every_rejected_row_and_pins_cas_root() {
        let root = workspace_root();
        let catalog = RegistryCatalog::load_from_root(&root).expect("catalog");
        let reg_units: BTreeSet<String> = catalog.unit_symbols.iter().cloned().collect();
        let reg_crs: BTreeSet<String> = catalog.crs_codes.iter().cloned().collect();
        let dialects = IoDialectRegistry::load_from_root(&root).expect("dialects");

        let dir = std::env::temp_dir().join(format!("fmine-io-quarantine-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = CasStore::open(&dir).expect("open cas");

        // 6 data rows: 2 valid (1 with <DL placeholder), 4 distinct defect classes:
        // row 4: negative Au grade (FMINE-REF-109)
        // row 5: Excel #REF! residue (FMINE-REF-208)
        // row 6: non-numeric garbage in Cu column (FMINE-REF-208)
        // row 7: short column count (FMINE-REF-208)
        let csv = b"HOLEID,FROM,TO,AU_GPT,CU_PCT\n\
DDH-01,0.0,1.5,2.45,0.82\n\
DDH-01,1.5,3.0,<DL,0.40\n\
DDH-01,3.0,4.5,-1.20,0.50\n\
DDH-01,4.5,6.0,#REF!,0.50\n\
DDH-01,6.0,7.5,1.10,BAD_NUM\n\
DDH-01,7.5,9.0\n";

        let report = import_csv_through_quarantine(
            &store,
            &dialects,
            "acquire_assay_v1",
            csv,
            &reg_units,
            &reg_crs,
            None,
        )
        .expect("import report");

        assert_eq!(report.total_data_rows, 6);
        assert_eq!(report.admitted_rows.len(), 2);
        assert_eq!(report.rejected_rows.len(), 4);
        assert_eq!(
            report.admitted_rows.len() + report.rejected_rows.len(),
            report.total_data_rows
        );
        // Original bytes stored in CAS match bit-for-bit.
        assert_eq!(
            store
                .read_object(&report.source_cas_root)
                .expect("cas bytes"),
            csv
        );

        assert_eq!(report.rejected_rows[0].row_index, 4);
        assert_eq!(report.rejected_rows[0].column, "AU_GPT");
        assert_eq!(report.rejected_rows[0].code, "FMINE-REF-109");

        assert_eq!(report.rejected_rows[1].row_index, 5);
        assert_eq!(report.rejected_rows[1].column, "AU_GPT");
        assert_eq!(report.rejected_rows[1].code, "FMINE-REF-208");

        assert_eq!(report.rejected_rows[2].row_index, 6);
        assert_eq!(report.rejected_rows[2].column, "CU_PCT");
        assert_eq!(report.rejected_rows[2].code, "FMINE-REF-208");

        assert_eq!(report.rejected_rows[3].row_index, 7);
        assert_eq!(report.rejected_rows[3].column, "<row>");
        assert_eq!(report.rejected_rows[3].code, "FMINE-REF-208");

        // Re-running on identical bytes yields the exact same CAS root and report digest.
        let report2 = import_csv_through_quarantine(
            &store,
            &dialects,
            "acquire_assay_v1",
            csv,
            &reg_units,
            &reg_crs,
            None,
        )
        .expect("rerun");
        assert_eq!(report2.source_cas_root, report.source_cas_root);
        assert_eq!(report2.report_digest, report.report_digest);

        let _ = fs::remove_dir_all(&dir);
    }

    /// BD-187 done-when: own CSV and Excel (.xlsx) readers achieve exact fixture parity over
    /// valid numeric cells, `<DL` placeholders, negative physical quantities (`FMINE-REF-109`),
    /// formula error residues (`#REF!`, `FMINE-REF-208`), non-numeric tokens (`FMINE-REF-208`),
    /// and column-count mismatches (`FMINE-REF-208`).
    #[test]
    fn test_csv_and_xlsx_quarantine_fixture_parity() {
        use crate::xlsx::{MinimalCell, MinimalSheet, build_minimal_xlsx};

        let root = workspace_root();
        let catalog = RegistryCatalog::load_from_root(&root).expect("catalog");
        let reg_units: BTreeSet<String> = catalog.unit_symbols.iter().cloned().collect();
        let reg_crs: BTreeSet<String> = catalog.crs_codes.iter().cloned().collect();
        let dialects = IoDialectRegistry::load_from_root(&root).expect("dialects");

        let dir =
            std::env::temp_dir().join(format!("fmine-io-csv-xlsx-parity-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = CasStore::open(&dir).expect("open cas");

        let csv = b"HOLEID,FROM,TO,AU_GPT,CU_PCT\n\
DDH-01,0,1.5,2.45,0.82\n\
DDH-01,1.5,3,<DL,0.4\n\
DDH-01,3,4.5,-1.2,0.5\n\
DDH-01,4.5,6,#REF!,0.5\n\
DDH-01,6,7.5,1.1,BAD_NUM\n\
DDH-01,7.5,9,1.2,0.3,EXTRA\n";

        let xlsx_bytes = build_minimal_xlsx(&[MinimalSheet {
            name: "Assays".to_string(),
            hidden: false,
            cells: vec![
                ("A1".to_string(), MinimalCell::Text("HOLEID".to_string())),
                ("B1".to_string(), MinimalCell::Text("FROM".to_string())),
                ("C1".to_string(), MinimalCell::Text("TO".to_string())),
                ("D1".to_string(), MinimalCell::Text("AU_GPT".to_string())),
                ("E1".to_string(), MinimalCell::Text("CU_PCT".to_string())),
                // Row 2: valid numeric row
                ("A2".to_string(), MinimalCell::Text("DDH-01".to_string())),
                ("B2".to_string(), MinimalCell::Number(0.0)),
                ("C2".to_string(), MinimalCell::Number(1.5)),
                ("D2".to_string(), MinimalCell::Number(2.45)),
                ("E2".to_string(), MinimalCell::Number(0.82)),
                // Row 3: <DL placeholder
                ("A3".to_string(), MinimalCell::Text("DDH-01".to_string())),
                ("B3".to_string(), MinimalCell::Number(1.5)),
                ("C3".to_string(), MinimalCell::Number(3.0)),
                ("D3".to_string(), MinimalCell::Text("<DL".to_string())),
                ("E3".to_string(), MinimalCell::Number(0.4)),
                // Row 4: negative Au grade (FMINE-REF-109)
                ("A4".to_string(), MinimalCell::Text("DDH-01".to_string())),
                ("B4".to_string(), MinimalCell::Number(3.0)),
                ("C4".to_string(), MinimalCell::Number(4.5)),
                ("D4".to_string(), MinimalCell::Number(-1.2)),
                ("E4".to_string(), MinimalCell::Number(0.5)),
                // Row 5: Excel formula error (#REF!, FMINE-REF-208)
                ("A5".to_string(), MinimalCell::Text("DDH-01".to_string())),
                ("B5".to_string(), MinimalCell::Number(4.5)),
                ("C5".to_string(), MinimalCell::Number(6.0)),
                ("D5".to_string(), MinimalCell::Error("#REF!".to_string())),
                ("E5".to_string(), MinimalCell::Number(0.5)),
                // Row 6: non-numeric token in Cu column (FMINE-REF-208)
                ("A6".to_string(), MinimalCell::Text("DDH-01".to_string())),
                ("B6".to_string(), MinimalCell::Number(6.0)),
                ("C6".to_string(), MinimalCell::Number(7.5)),
                ("D6".to_string(), MinimalCell::Number(1.1)),
                ("E6".to_string(), MinimalCell::Text("BAD_NUM".to_string())),
                // Row 7: extra column overflow (FMINE-REF-208)
                ("A7".to_string(), MinimalCell::Text("DDH-01".to_string())),
                ("B7".to_string(), MinimalCell::Number(7.5)),
                ("C7".to_string(), MinimalCell::Number(9.0)),
                ("D7".to_string(), MinimalCell::Number(1.2)),
                ("E7".to_string(), MinimalCell::Number(0.3)),
                ("F7".to_string(), MinimalCell::Text("EXTRA".to_string())),
            ],
        }]);

        let csv_report = import_csv_through_quarantine(
            &store,
            &dialects,
            "acquire_assay_v1",
            csv,
            &reg_units,
            &reg_crs,
            None,
        )
        .expect("csv import");

        let xlsx_report = import_xlsx_sheet_through_quarantine(
            &store,
            &dialects,
            "acquire_assay_v1",
            &xlsx_bytes,
            Some("Assays"),
            &reg_units,
            &reg_crs,
            None,
        )
        .expect("xlsx import");

        assert_eq!(xlsx_report.resolved_columns, csv_report.resolved_columns);
        assert_eq!(
            xlsx_report.unregistered_columns,
            csv_report.unregistered_columns
        );
        assert_eq!(xlsx_report.total_data_rows, csv_report.total_data_rows);
        assert_eq!(xlsx_report.admitted_rows, csv_report.admitted_rows);
        assert_eq!(xlsx_report.rejected_rows, csv_report.rejected_rows);
        assert_eq!(xlsx_report.admitted_rows.len(), 2);
        assert_eq!(xlsx_report.rejected_rows.len(), 4);
        assert_eq!(
            store
                .read_object(&xlsx_report.source_cas_root)
                .expect("xlsx cas bytes"),
            xlsx_bytes
        );

        // Missing worksheet name is refused explicitly.
        let missing = import_xlsx_sheet_through_quarantine(
            &store,
            &dialects,
            "acquire_assay_v1",
            &xlsx_bytes,
            Some("NoSuchSheet"),
            &reg_units,
            &reg_crs,
            None,
        )
        .expect_err("missing sheet must refuse");
        assert!(matches!(missing, QuarantineError::SheetNotFound { .. }));

        let _ = fs::remove_dir_all(&dir);
    }
}
