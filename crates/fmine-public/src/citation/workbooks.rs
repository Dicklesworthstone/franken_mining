//! Check saved citations against the exact declarations in an issuer's local workbook registry.
//! Determinism: Exact (whole and fractional amounts use the stored decimal or the Excel display rule).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fmine_core::Digest32;
use fmine_evidence::Refusal;
use fmine_io::omf::json::Json;
use fmine_io::xlsx::ExtractedCell;
use fmine_units::ExactQty;

use super::output::{child_path, finding, findings, parse_document, payload};
use super::validation::{Sources, resolve};
use super::{CitationFinding, INSTANCE_COUNT};
use crate::load_registered_sources;
use crate::sources::IssuerProfile;

/// Files verified by the loader, extracted numbers that match the cell, and structural or workbook findings.
#[derive(Debug, Default)]
pub struct WorkbookCitationAudit {
    pub workbooks: BTreeMap<String, String>,
    pub matching_cell_values: usize,
    pub findings: Vec<CitationFinding>,
}

/// Only a registered filename selects a local path. The loader checks length and SHA-256 before parsing.
/// An extracted value is the displayed numeric magnitude (percentages in percentage points), unless
/// its citation explicitly names the stored decimal. Derivation inputs must resolve to visible cells.
pub fn audit_workbook_citations(
    text: &str,
    mut profile: IssuerProfile,
    root: &Path,
) -> Result<WorkbookCitationAudit, Refusal> {
    crate::refuse_if_salted(root)?;
    let mut audit = WorkbookCitationAudit::default();
    let parsed = parse_document(text);
    let (value, path) = match parsed.as_ref().map_err(Clone::clone).and_then(payload) {
        Ok(parts) => parts,
        Err(error) => {
            audit.findings.push(error);
            return Ok(audit);
        }
    };
    audit.findings = findings(value, path);
    let rows = value.get("sources").and_then(Json::as_array).unwrap_or(&[]);
    let files: BTreeSet<_> = rows
        .iter()
        .filter_map(|row| row.get("file")?.as_str())
        .collect();
    profile
        .sources
        .retain(|row| files.contains(row.file_name.as_str()));
    let books = if profile.sources.is_empty() {
        Vec::new()
    } else {
        load_registered_sources(&profile, root)?
    };
    let mut index = Sources::new();
    for source in &books {
        index.insert(source.file_name.as_str(), source);
        audit.workbooks.insert(
            source.file_name.clone(),
            Digest32(source.workbook.sha256).to_hex(),
        );
    }
    for (i, row) in rows.iter().enumerate() {
        let Some(file) = row.get("file").and_then(Json::as_str) else {
            continue;
        };
        let source_path = format!("{path}.sources[{i}]");
        match audit.workbooks.get(file) {
            None => audit.findings.push(finding(
                &format!("{source_path}.file"),
                "unregistered_workbook",
                file,
            )),
            Some(digest)
                if !row
                    .get("sha256")
                    .and_then(Json::as_str)
                    .is_some_and(|d| d.eq_ignore_ascii_case(digest)) =>
            {
                audit.findings.push(finding(
                    &format!("{source_path}.sha256"),
                    "registered_digest_mismatch",
                    file,
                ));
            }
            Some(_) => {}
        }
    }
    audit.walk(value, path, &index);
    audit.findings.sort();
    audit.findings.dedup();
    Ok(audit)
}

impl WorkbookCitationAudit {
    fn walk(&mut self, value: &Json, path: &str, books: &Sources<'_>) {
        match value {
            Json::Object(fields) => {
                if let Some(Json::Number(submitted)) = value.get("v") {
                    if let Some(at) = value.get("at").and_then(Json::as_str) {
                        match verify_number(books, at, value.get("value_basis"), submitted) {
                            Ok(()) => self.matching_cell_values += 1,
                            Err((field, kind)) => {
                                self.findings
                                    .push(finding(&child_path(path, field), kind, at))
                            }
                        }
                    } else if value.get("rule").and_then(Json::as_str) != Some(INSTANCE_COUNT)
                        && let Some(inputs) = value.get("in").and_then(Json::as_array)
                    {
                        for (i, input) in inputs.iter().enumerate() {
                            if let Some(at) = input.as_str()
                                && let Err(kind) = cell(books, at)
                            {
                                self.findings
                                    .push(finding(&format!("{path}.in[{i}]"), kind, at));
                            }
                        }
                    }
                }
                for (key, child) in fields {
                    self.walk(child, &child_path(path, key), books);
                }
            }
            Json::Array(values) => {
                for (i, child) in values.iter().enumerate() {
                    self.walk(child, &format!("{path}[{i}]"), books);
                }
            }
            _ => {}
        }
    }
}

fn cell<'a>(books: &Sources<'a>, at: &str) -> Result<&'a ExtractedCell, &'static str> {
    let (_, sheet, row, col) = resolve(books, at, false)?;
    sheet.cell(row, col).ok_or("missing_source_cell")
}

fn verify_number(
    books: &Sources<'_>,
    at: &str,
    basis: Option<&Json>,
    submitted: &str,
) -> Result<(), (&'static str, &'static str)> {
    let cell = cell(books, at).map_err(|kind| ("at", kind))?;
    compare_cell(cell, basis, submitted)
}

fn compare_cell(
    cell: &ExtractedCell,
    basis: Option<&Json>,
    submitted: &str,
) -> Result<(), (&'static str, &'static str)> {
    let stored = cell
        .number_text
        .as_deref()
        .ok_or(("at", "non_numeric_source_cell"))?;
    let actual = match basis.map(Json::as_str) {
        None | Some(Some("displayed")) => {
            let shown = cell
                .displayed()
                .and_then(Result::ok)
                .ok_or(("at", "source_display_unavailable"))?;
            if shown.token.is_some() {
                return Err(("at", "source_displays_token"));
            }
            let denominator = 10_i128
                .checked_pow(u32::from(shown.d))
                .ok_or(("v", "numeric_range_unsupported"))?;
            ExactQty::new(shown.scaled, denominator)
        }
        Some(Some("stored")) => ExactQty::from_decimal_str(stored),
        _ => return Err(("value_basis", "unknown_value_basis")),
    }
    .map_err(|_| ("v", "numeric_range_unsupported"))?;
    let submitted =
        ExactQty::from_decimal_str(submitted).map_err(|_| ("v", "numeric_range_unsupported"))?;
    if submitted == actual {
        Ok(())
    } else {
        Err(("v", "source_value_mismatch"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_io::xlsx::{
        MinimalCell, MinimalSheet, MinimalStyles, Workbook, build_minimal_xlsx_styled,
    };

    #[test]
    fn displayed_percentage_and_zero_token_preserve_the_printed_basis() {
        let bytes = build_minimal_xlsx_styled(
            &[MinimalSheet {
                name: "Figures".into(),
                hidden: false,
                cells: vec![
                    (
                        "A1".into(),
                        MinimalCell::Styled {
                            raw: "0.27".into(),
                            xf: 1,
                        },
                    ),
                    (
                        "A2".into(),
                        MinimalCell::Styled {
                            raw: "0".into(),
                            xf: 2,
                        },
                    ),
                ],
            }],
            Some(&MinimalStyles {
                num_fmts: vec![(164, r#"0;(0);"-""#.into())],
                xfs: vec![0, 9, 164],
            }),
        );
        let workbook = Workbook::from_bytes("figure.xlsx", &bytes).unwrap();
        let sheet = workbook.sheet("Figures").unwrap();
        let percent = sheet.cell(1, 1).unwrap();
        let dash = sheet.cell(2, 1).unwrap();
        let stored = Json::String("stored".into());
        assert_eq!(compare_cell(percent, None, "27"), Ok(()));
        assert_eq!(compare_cell(percent, Some(&stored), "0.27"), Ok(()));
        assert_eq!(
            compare_cell(dash, None, "0"),
            Err(("at", "source_displays_token"))
        );
        assert_eq!(compare_cell(dash, Some(&stored), "0"), Ok(()));
    }
}
