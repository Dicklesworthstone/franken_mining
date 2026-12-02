//! Check saved citations against the exact declarations in an issuer's local workbook registry.
//! Determinism: Exact (whole and fractional amounts use the stored decimal or the Excel display rule).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fmine_core::Digest32;
use fmine_evidence::Refusal;
use fmine_io::omf::json::Json;
use fmine_io::xlsx::{CellValue, ExtractedCell, Sheet};
use fmine_units::ExactQty;

use super::output::{child_path, finding, findings, parse_document, payload};
use super::validation::{Sources, resolve};
use super::{
    COMPONENT_SUM, COUNT, CitationFinding, INSTANCE_COUNT, RATE_INTERVAL, RESIDUAL, RULES_VERSION,
};
use crate::aisc::{self, OperandRole, OperandValue};
use crate::load_registered_sources;
use crate::sources::IssuerProfile;

/// Files verified by the loader, extracted numbers that match the cell, and structural or workbook findings.
#[derive(Debug, Default)]
pub struct WorkbookCitationAudit {
    pub workbooks: BTreeMap<String, String>,
    pub matching_cell_values: usize,
    /// Saved calculations replayed from the registered displayed inputs, separately from extracts.
    pub matching_derivations: usize,
    pub findings: Vec<CitationFinding>,
}

/// Only a registered filename selects a local path. The loader checks length and SHA-256 before parsing.
/// An extracted value is the displayed numeric magnitude (percentages in percentage points), unless
/// its citation explicitly names the stored decimal. The four workbook rules replay their supplied
/// equation from visible whole displayed inputs under `m0-ledger/1`; this does not prove that the
/// supplied input population is complete or that the cells have the asserted accounting roles.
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
    let mut registered = Sources::new();
    for source in &books {
        registered.insert(source.file_name.as_str(), source);
        audit.workbooks.insert(
            source.file_name.clone(),
            Digest32(source.workbook.sha256).to_hex(),
        );
    }
    let mut index = Sources::new();
    for (i, row) in rows.iter().enumerate() {
        let Some(file) = row.get("file").and_then(Json::as_str) else {
            continue;
        };
        let source_path = format!("{path}.sources[{i}]");
        match registered.get(file) {
            None => audit.findings.push(finding(
                &format!("{source_path}.file"),
                "unregistered_workbook",
                file,
            )),
            Some(source)
                if !row.get("sha256").and_then(Json::as_str).is_some_and(|d| {
                    d.eq_ignore_ascii_case(&Digest32(source.workbook.sha256).to_hex())
                }) =>
            {
                audit.findings.push(finding(
                    &format!("{source_path}.sha256"),
                    "registered_digest_mismatch",
                    file,
                ));
            }
            Some(source) => {
                index.insert(file, *source);
            }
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
                        match verify_number(books, at, value, submitted) {
                            Ok(()) => self.matching_cell_values += 1,
                            Err((field, kind)) => {
                                self.findings
                                    .push(finding(&child_path(path, field), kind, at))
                            }
                        }
                    } else if value.get("rule").and_then(Json::as_str) != Some(INSTANCE_COUNT) {
                        match verify_derivation(books, value, path, submitted) {
                            Ok(true) => self.matching_derivations += 1,
                            Ok(false) => {}
                            Err(error) => self.findings.push(error),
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

/// The source table's declared rule uses whole displayed amounts, including a formatted numeric zero.
/// A literal placeholder contributes zero to a sum and nothing to the numeric-cell count. Text,
/// formula errors, absent cells and undisplayable numbers cannot silently become zero.
fn whole_input(sheet: &Sheet, row: u32, col: u32) -> Result<Option<i64>, &'static str> {
    let source = sheet.cell(row, col).ok_or("missing_source_cell")?;
    match &source.value {
        CellValue::Placeholder(_) => Ok(None),
        CellValue::Number(_) => {
            match aisc::operand_at("", sheet, row, col, OperandRole::Line).value {
                OperandValue::Int(value) => Ok(Some(value)),
                _ => Err("derivation_display_unsupported"),
            }
        }
        CellValue::Text(_) | CellValue::FormulaError(_) => Err("non_numeric_derivation_input"),
    }
}

/// Replay the existing ordered citation format without changing historical rule versions or output:
/// residual inputs start with the total; rate inputs start with ounces, then numerator, then counted
/// lines. A two-input rate counts the numerator itself. `name` selects its outward-rounded endpoint.
fn verify_derivation(
    books: &Sources<'_>,
    object: &Json,
    path: &str,
    submitted: &str,
) -> Result<bool, CitationFinding> {
    let Some(rule @ (COMPONENT_SUM | RESIDUAL | RATE_INTERVAL | COUNT)) =
        object.get("rule").and_then(Json::as_str)
    else {
        // The structural audit reports unregistered rules and versions; never count them as replayed.
        return Ok(false);
    };
    if object.get("rules_version").and_then(Json::as_str) != Some(RULES_VERSION) {
        return Ok(false);
    }
    if !matches!(
        object.get("value_basis").map(Json::as_str),
        None | Some(Some("displayed"))
    ) {
        return Err(finding(
            &format!("{path}.value_basis"),
            "derivation_basis_unsupported",
            "",
        ));
    }
    let inputs = object.get("in").and_then(Json::as_array).unwrap_or(&[]);
    let minimum = if matches!(rule, RESIDUAL | RATE_INTERVAL) {
        2
    } else {
        1
    };
    if inputs.len() < minimum {
        return Err(finding(
            &format!("{path}.in"),
            "invalid_derivation_arity",
            "",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut values = Vec::with_capacity(inputs.len());
    for (i, input) in inputs.iter().enumerate() {
        let at = input.as_str().unwrap_or_default();
        let input_path = format!("{path}.in[{i}]");
        let (source, sheet, row, col) =
            resolve(books, at, false).map_err(|kind| finding(&input_path, kind, at))?;
        if !seen.insert((source.file_name.as_str(), sheet.name.as_str(), row, col)) {
            return Err(finding(&input_path, "duplicate_derivation_input", at));
        }
        values.push(whole_input(sheet, row, col).map_err(|kind| finding(&input_path, kind, at))?);
    }
    let invalid_number = |kind| finding(&format!("{path}.v"), kind, "");
    let numeric = |i: usize| {
        values[i].ok_or_else(|| {
            finding(
                &format!("{path}.in[{i}]"),
                "numeric_derivation_input_required",
                inputs[i].as_str().unwrap_or_default(),
            )
        })
    };
    let sum = |values: &[Option<i64>]| {
        values
            .iter()
            .try_fold(0_i128, |sum, v| sum.checked_add(i128::from(v.unwrap_or(0))))
            .ok_or_else(|| invalid_number("numeric_range_unsupported"))
    };
    let actual = match rule {
        COMPONENT_SUM => ExactQty::from_integer(sum(&values)?),
        RESIDUAL => ExactQty::from_integer(
            i128::from(numeric(0)?)
                .checked_sub(sum(&values[1..])?)
                .ok_or_else(|| invalid_number("numeric_range_unsupported"))?,
        ),
        COUNT => ExactQty::from_integer(values.iter().filter(|v| v.is_some()).count() as i128),
        RATE_INTERVAL => {
            let upper = match object.get("name").and_then(Json::as_str) {
                Some("range_lo") => false,
                Some("range_hi") => true,
                _ => {
                    return Err(finding(
                        &format!("{path}.name"),
                        "unknown_rate_endpoint",
                        "",
                    ));
                }
            };
            let q = numeric(0)?;
            let n = numeric(1)?;
            let k = if values.len() == 2 {
                1
            } else {
                i64::try_from(values[2..].iter().filter(|v| v.is_some()).count())
                    .map_err(|_| invalid_number("numeric_range_unsupported"))?
            };
            let range = aisc::rate_range(n, k, q)
                .map_err(|_| invalid_number("derivation_domain_unsupported"))?;
            let endpoint = if upper { range.hi } else { range.lo };
            let scaled = ExactQty::new(endpoint.num(), endpoint.den())
                .and_then(|v| v.checked_mul(ExactQty::from_integer(1000)))
                .map_err(|_| invalid_number("numeric_range_unsupported"))?;
            let floor = scaled.num().div_euclid(scaled.den());
            let milli = if upper && scaled.num().rem_euclid(scaled.den()) != 0 {
                floor
                    .checked_add(1)
                    .ok_or_else(|| invalid_number("numeric_range_unsupported"))?
            } else {
                floor
            };
            ExactQty::new(milli, 1000).map_err(|_| invalid_number("numeric_range_unsupported"))?
        }
        _ => return Ok(false),
    };
    let supplied = ExactQty::from_decimal_str(submitted)
        .map_err(|_| invalid_number("numeric_range_unsupported"))?;
    if supplied == actual {
        Ok(true)
    } else {
        Err(invalid_number("derived_value_mismatch"))
    }
}

fn verify_number(
    books: &Sources<'_>,
    at: &str,
    citation: &Json,
    submitted: &str,
) -> Result<(), (&'static str, &'static str)> {
    let (source, sheet, row, col) = resolve(books, at, false).map_err(|kind| ("at", kind))?;
    let digest = Digest32(source.workbook.sha256).to_hex();
    if !citation
        .get("sha256")
        .and_then(Json::as_str)
        .is_some_and(|supplied| supplied.eq_ignore_ascii_case(&digest))
    {
        return Err(("sha256", "registered_digest_mismatch"));
    }
    let cell = sheet.cell(row, col).ok_or(("at", "missing_source_cell"))?;
    compare_cell(cell, citation.get("value_basis"), submitted)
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
    use fmine_io::omf::json;
    use fmine_io::xlsx::{
        MinimalCell, MinimalSheet, MinimalStyles, Workbook, build_minimal_xlsx_styled,
    };

    fn arithmetic_source() -> crate::LoadedSource {
        let number = |cell: &str, raw: &str, xf| {
            (
                cell.into(),
                MinimalCell::Styled {
                    raw: raw.into(),
                    xf,
                },
            )
        };
        let bytes = build_minimal_xlsx_styled(
            &[MinimalSheet {
                name: "Figures".into(),
                hidden: false,
                cells: vec![
                    number("A1", "79", 0),
                    number("A2", "68", 0),
                    number("A3", "-3", 0),
                    ("A4".into(), MinimalCell::Text("-".into())),
                    number("A5", "100.4", 1),
                    number("A6", "0", 2),
                    number("A7", "0.5", 0),
                    ("A8".into(), MinimalCell::Text("label".into())),
                    ("A9".into(), MinimalCell::Error("#REF!".into())),
                    number("A10", "9007199254740992", 0),
                    number("A11", "0.27", 3),
                    number("A12", "0", 0),
                    number("A13", "-79", 0),
                ],
            }],
            Some(&MinimalStyles {
                num_fmts: vec![(164, r#"0;(0);"-""#.into())],
                xfs: vec![0, 1, 164, 9],
            }),
        );
        crate::load_synthetic(vec![(
            "arithmetic.xlsx",
            crate::sources::SourceKind::AiscReconciliation,
            "2030Q1",
            bytes,
        )])
        .unwrap()
        .remove(0)
    }

    fn equation(rule: &str, submitted: &str, inputs: &[&str], name: Option<&str>) -> Json {
        let inputs = inputs
            .iter()
            .map(|at| crate::js(&format!("arithmetic.xlsx:Figures!{at}")))
            .collect::<Vec<_>>()
            .join(",");
        let name = name.map_or(String::new(), |name| {
            format!(r#", "name":{}"#, crate::js(name))
        });
        json::parse(
            format!(
                r#"{{"v":{submitted},"rule":"{rule}","rules_version":"m0-ledger/1","in":[{inputs}]{name}}}"#
            )
            .as_bytes(),
        )
        .unwrap()
    }

    fn audit_equation(books: &Sources<'_>, object: &Json) -> WorkbookCitationAudit {
        let mut audit = WorkbookCitationAudit::default();
        audit.walk(object, "$.calculation", books);
        audit
    }

    #[test]
    fn saved_calculations_replay_displayed_arithmetic_instead_of_only_resolving_inputs() {
        let source = arithmetic_source();
        let books = Sources::from([(source.file_name.as_str(), &source)]);
        for (rule, correct, forged, inputs, name) in [
            (COMPONENT_SUM, "97", "98", &['5', '3', '4', '6'][..], None),
            (RESIDUAL, "-18", "-17", &['1', '5', '3', '4', '6'][..], None),
            (COUNT, "3", "4", &['5', '3', '4', '6'][..], None),
            (
                RATE_INTERVAL,
                "1145.985",
                "1145.986",
                &['2', '1'][..],
                Some("range_lo"),
            ),
            (
                RATE_INTERVAL,
                "1177.778",
                "1177.777",
                &['2', '1'][..],
                Some("range_hi"),
            ),
        ] {
            let inputs = inputs.iter().map(|n| format!("A{n}")).collect::<Vec<_>>();
            let inputs = inputs.iter().map(String::as_str).collect::<Vec<_>>();
            let good = audit_equation(&books, &equation(rule, correct, &inputs, name));
            assert!(good.findings.is_empty(), "{rule}: {:?}", good.findings);
            assert_eq!(good.matching_derivations, 1);
            let bad = audit_equation(&books, &equation(rule, forged, &inputs, name));
            assert_eq!(bad.matching_derivations, 0);
            assert_eq!(
                bad.findings,
                vec![finding("$.calculation.v", "derived_value_mismatch", "")],
                "a forged {rule} cannot pass merely because its input cells exist"
            );
        }
    }

    #[test]
    fn rate_endpoints_retain_signed_bounds_and_count_only_numeric_lines() {
        let source = arithmetic_source();
        let books = Sources::from([(source.file_name.as_str(), &source)]);
        // Independent bounds: 78,000/68.5 and 80,000/67.5. The literal dash has zero width;
        // the two numeric lines (including a numeric zero displayed as a dash) each add half a unit.
        for (inputs, lo, hi) in [
            (&["A2", "A1", "A3", "A4", "A6"][..], "1138.686", "1185.186"),
            (&["A2", "A13"][..], "-1177.778", "-1145.985"),
        ] {
            for (value, name) in [(lo, "range_lo"), (hi, "range_hi")] {
                let result =
                    audit_equation(&books, &equation(RATE_INTERVAL, value, inputs, Some(name)));
                assert!(result.findings.is_empty(), "{:?}", result.findings);
                assert_eq!(result.matching_derivations, 1);
            }
        }
    }

    #[test]
    fn malformed_equations_and_inadmissible_source_cells_never_become_zero() {
        let source = arithmetic_source();
        let books = Sources::from([(source.file_name.as_str(), &source)]);
        let cases = [
            (
                RESIDUAL,
                "0",
                &["A1"][..],
                None,
                "in",
                "invalid_derivation_arity",
            ),
            (
                RATE_INTERVAL,
                "0",
                &["A2"][..],
                Some("range_lo"),
                "in",
                "invalid_derivation_arity",
            ),
            (
                COMPONENT_SUM,
                "200",
                &["A5", "A5"][..],
                None,
                "in[1]",
                "duplicate_derivation_input",
            ),
            (
                RESIDUAL,
                "-79",
                &["A4", "A1"][..],
                None,
                "in[0]",
                "numeric_derivation_input_required",
            ),
            (
                RATE_INTERVAL,
                "1145.985",
                &["A1", "A2"][..],
                Some("range_lo"),
                "v",
                "derived_value_mismatch",
            ),
            (
                RATE_INTERVAL,
                "1145.985",
                &["A2", "A1"][..],
                None,
                "name",
                "unknown_rate_endpoint",
            ),
            (
                RATE_INTERVAL,
                "0",
                &["A12", "A1"][..],
                Some("range_lo"),
                "v",
                "derivation_domain_unsupported",
            ),
            (
                COMPONENT_SUM,
                "0",
                &["A7"][..],
                None,
                "in[0]",
                "derivation_display_unsupported",
            ),
            (
                COMPONENT_SUM,
                "0",
                &["A8"][..],
                None,
                "in[0]",
                "non_numeric_derivation_input",
            ),
            (
                COUNT,
                "0",
                &["A9"][..],
                None,
                "in[0]",
                "non_numeric_derivation_input",
            ),
            (
                COMPONENT_SUM,
                "0",
                &["A10"][..],
                None,
                "in[0]",
                "derivation_display_unsupported",
            ),
            (
                COUNT,
                "1",
                &["A11"][..],
                None,
                "in[0]",
                "derivation_display_unsupported",
            ),
            (
                COMPONENT_SUM,
                "0",
                &["A99"][..],
                None,
                "in[0]",
                "missing_source_cell",
            ),
            (
                COMPONENT_SUM,
                "1e300",
                &["A1"][..],
                None,
                "v",
                "numeric_range_unsupported",
            ),
        ];
        for (rule, value, inputs, name, field, kind) in cases {
            let result = audit_equation(&books, &equation(rule, value, inputs, name));
            assert_eq!(result.matching_derivations, 0);
            assert_eq!(result.findings.len(), 1, "{rule}: {:?}", result.findings);
            assert_eq!(result.findings[0].path, format!("$.calculation.{field}"));
            assert_eq!(result.findings[0].kind, kind);
        }
        let mut object = equation(COMPONENT_SUM, "100.4", &["A5"], None);
        if let Json::Object(fields) = &mut object {
            fields.push(("value_basis".into(), Json::String("stored".into())));
        }
        assert_eq!(
            audit_equation(&books, &object).findings,
            vec![finding(
                "$.calculation.value_basis",
                "derivation_basis_unsupported",
                ""
            )]
        );
        let mut duplicate = equation(COUNT, "2", &["A1", "A1"], None);
        if let Json::Object(fields) = &mut duplicate {
            let (_, Json::Array(inputs)) = fields.iter_mut().find(|(key, _)| key == "in").unwrap()
            else {
                panic!("input array");
            };
            inputs[1] = Json::String("arithmetic.xlsx:figures!A1".into());
        }
        assert_eq!(
            audit_equation(&books, &duplicate).findings[0].kind,
            "duplicate_derivation_input",
            "a sheet-name alias does not create another numeric line"
        );
    }

    #[test]
    fn every_existing_synthetic_ledger_derivation_replays_from_its_original_inputs() {
        let report = crate::run_synthetic_assurance(&[]).unwrap();
        let books = report
            .sources
            .iter()
            .map(|source| (source.file_name.as_str(), source))
            .collect();
        let mut checked = 0;
        let mut rules = BTreeSet::new();
        for instance in &report.instances {
            for (name, cited) in super::super::derived(instance) {
                let mut object = json::parse(cited.to_json().as_bytes()).unwrap();
                rules.insert(
                    object
                        .get("rule")
                        .and_then(Json::as_str)
                        .unwrap()
                        .to_string(),
                );
                if let Json::Object(fields) = &mut object {
                    fields.push(("name".into(), Json::String(name.into())));
                }
                let result = audit_equation(&books, &object);
                assert!(
                    result.findings.is_empty(),
                    "{} {name}: {:?}",
                    instance.subject,
                    result.findings
                );
                assert_eq!(result.matching_derivations, 1);
                checked += 1;
            }
        }
        assert!(
            checked > 0,
            "exercise the complete generated derivation population"
        );
        assert_eq!(
            rules,
            BTreeSet::from([
                COMPONENT_SUM.to_string(),
                RESIDUAL.to_string(),
                COUNT.to_string(),
                RATE_INTERVAL.to_string(),
            ])
        );
    }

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
