//! Check saved citations against the exact declarations in an issuer's local workbook registry.
//! Determinism: Exact (whole and fractional amounts use the stored decimal or the Excel display rule).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fmine_core::Digest32;
use fmine_evidence::Refusal;
use fmine_io::omf::json::Json;
use fmine_io::xlsx::{CellValue, ExtractedCell, Sheet};
use fmine_registry::transcriptions::{Accepted, Agreement, Locator, Token};
use fmine_units::ExactQty;

use super::output::{
    child_path, finding, findings, is_canonical_index, parse_document, parse_share_mismatch_reason,
    payload,
};
use super::validation::{Sources, resolve};
use super::{
    COMPONENT_SUM, COUNT, CitationFinding, HIDDEN_COUNTS, INSTANCE_COUNT, RATE_INTERVAL, RESIDUAL,
    RULES_VERSION, WATERFALL_RULES, WATERFALL_RULES_VERSIONS, WORKBOOK_COUNT, WORKBOOK_COUNTS,
    WorkbookCount, split_file_selector,
};
use crate::aisc::{self, OperandRole, OperandValue};
use crate::load_registered_sources;
use crate::sources::{IssuerProfile, SourceKind};

/// Registered workbook and PDF metadata from an [`IssuerProfile`] used to prevent forged PDF rows.
#[derive(Debug, Default)]
pub(super) struct RegisteredCatalog<'a> {
    pub workbooks: BTreeSet<&'a str>,
    pub documents: BTreeMap<&'a str, (&'a str, u64, u64)>,
    pub recovery: Option<Json>,
    pub reserve_replacement: Option<Option<Json>>,
    pub source_cutoffs: Option<Option<Json>>,
    pub headlines: Option<Agreement>,
    pub checked_quotes: BTreeSet<String>,
}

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
/// its citation explicitly names the stored decimal. Equation rules use visible whole displayed
/// inputs under `m0-ledger/1`. Census rules use the authenticated workbooks and their byte lengths.
/// Equations do not establish operand membership or accounting roles.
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
    let known_workbooks: Vec<String> = profile
        .sources
        .iter()
        .map(|row| row.file_name.clone())
        .collect();
    profile
        .sources
        .retain(|row| files.contains(row.file_name.as_str()));
    let books = if profile.sources.is_empty() {
        Vec::new()
    } else {
        load_registered_sources(&profile, root)?
    };
    let mut catalog = RegisteredCatalog {
        workbooks: known_workbooks.iter().map(String::as_str).collect(),
        documents: profile
            .documents
            .iter()
            .map(|doc| {
                (
                    doc.file.as_str(),
                    (doc.sha256.as_str(), doc.pages, doc.bytes),
                )
            })
            .collect(),
        ..Default::default()
    };
    audit.check_sections(value, path, &profile, root, &mut catalog)?;
    let mut registered = Sources::new();
    for source in &books {
        registered.insert(source.file_name.as_str(), source);
        audit.workbooks.insert(
            source.file_name.clone(),
            Digest32(source.workbook.sha256).to_hex(),
        );
    }
    audit_value_with_loaded(value, path, rows, &registered, &catalog, &mut audit);
    Ok(audit)
}

pub(super) fn audit_value_with_loaded(
    value: &Json,
    path: &str,
    rows: &[Json],
    registered: &Sources<'_>,
    catalog: &RegisteredCatalog<'_>,
    audit: &mut WorkbookCitationAudit,
) {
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
    audit.check_diagnostic_sheets(value, path, &index);
    audit.check_registered_documents_and_share_reasons(value, path, &index, catalog);
    audit.walk(value, path, &index, catalog, index.len() == rows.len());
    audit.findings.sort();
    audit.findings.dedup();
}

/// FACT (BD-330.S1). The Circular qualifies the gold headline as approximate.
/// The rounded GEO headline uses a different basis and a different page.
fn matches_headline(profile: &IssuerProfile, row: &Json, r: &Accepted) -> Option<bool> {
    let (page, basis, metal, qualification, prefix, column) = match r.quantity.as_str() {
        "rr_gold_headline" => (
            47,
            "attributable_gold_ex_ad",
            "gold",
            "approximate",
            "close to ",
            "three-year rolling average, close to (%)",
        ),
        "rr_geo_headline" => (
            48,
            "attributable_geo_ex_ad",
            "gold_equivalent_at_reserve_prices",
            "rounded",
            "",
            "past three years, attributable GEO (%)",
        ),
        _ => return None,
    };
    let doc = profile.documents.iter().find(|d| d.file == r.locator.doc)?;
    let value = row.get("value")?;
    let label = row.get("label")?;
    let filed = row.get("filed_page")?;
    let Token::Point(point) = r.value else {
        return None;
    };
    let Json::Number(n) = value.get("v")? else {
        return None;
    };
    let at = r.locator.to_string();
    Some(
        profile.issuer == "barrick"
            && doc.file == "Barrick_InformationCircular_2026.pdf"
            && doc.kind == "information_circular"
            && r.locator.page == page
            && r.locator.table == "Non-Financial Performance Measures"
            && r.locator.row == "Reserve Replacement (net of depletion)"
            && r.locator.col == column
            && r.basis == basis
            && r.unit == "percent"
            && r.period == "2023-2025"
            && point.scale == 0
            && n == &point.mantissa.to_string()
            && value.as_object()?.len() == 3
            && value.get("at")?.as_str()? == at
            && value.get("sha256")?.as_str()? == r.doc_sha256
            && filed.get("doc_id")?.as_str()? == doc.file
            && filed.get("at")?.as_str()? == at
            && filed.get("sha256")?.as_str()? == doc.sha256
            && filed.get("url")?.as_str()? == doc.url
            && filed.get("published_at")?.as_str()? == doc.published_at
            && filed.get("page_or_section")?.as_str()?
                == format!("p. {} (PDF p. {page})", page - 6)
            && row.get("evidence")?.as_str()? == "quoted"
            && row.get("qualification")?.as_str()? == qualification
            && row.get("as_printed")?.as_str()? == format!("{prefix}{}%", r.token)
            && label.get("period")?.as_str()? == r.period
            && label.get("window")?.as_str()? == "three years ended December 31, 2025"
            && label.get("basis")?.as_str()?
                == "reserve replacement excluding acquisitions and divestments"
            && label.get("metal_coverage")?.as_str()? == metal
            && label.get("denominator")?.as_str()? == "depletion"
            && label.get("ownership_basis")?.as_str()? == "attributable"
            && label.get("currency")? == &Json::Null
            && label.get("unit")?.as_str()? == r.unit,
    )
}

/// DESIGN (bd-7pjq). Flat quotations can carry just a PDF catalog. Only the four
/// independently checked document fields may appear below each series.
fn reserve_documents_only(section: &Json) -> bool {
    fn only_array<'a>(object: &'a Json, key: &str) -> Option<&'a [Json]> {
        let [(name, value)] = object.as_object()? else {
            return None;
        };
        value.as_array().filter(|a| name == key && !a.is_empty())
    }
    let Some(checks) = section.get("checks") else {
        return false;
    };
    let document = |d: &Json| {
        d.as_object().is_some_and(|fields| fields.len() == 4)
            && d.get("file").and_then(Json::as_str).is_some()
            && d.get("sha256").and_then(Json::as_str).is_some()
            && d.get("pages").and_then(Json::u64).is_some()
            && d.get("bytes").and_then(Json::u64).is_some()
    };
    section.get("schema").and_then(Json::as_str) == Some("fmine.reserve-replacement.report.v1")
        && section.as_object().is_some_and(|fields| fields.len() == 2)
        && only_array(checks, "series").is_some_and(|series| {
            series
                .iter()
                .all(|s| only_array(s, "documents").is_some_and(|docs| docs.iter().all(document)))
        })
}

impl WorkbookCitationAudit {
    /// DESIGN (bd-gss5). The assurance appendix is unbounded. Rebuild it from registered
    /// readings and first-release workbook Claims, never from the submitted fit or digest.
    pub(super) fn check_sections(
        &mut self,
        payload: &Json,
        path: &str,
        profile: &IssuerProfile,
        root: &Path,
        catalog: &mut RegisteredCatalog<'_>,
    ) -> Result<(), Refusal> {
        // DESIGN (BD-330.S1). Cache authenticated inputs across lines, never a previous
        // record's verdict. Only the exact cited value in a flat quotation is a PDF reading.
        catalog.checked_quotes.clear();
        let ids = ["rr_gold_headline", "rr_geo_headline"];
        for key in ["company_figures", "filed_company_figures"] {
            let Some(rows) = payload.get(key).and_then(Json::as_array) else {
                continue;
            };
            for (i, row) in rows.iter().enumerate() {
                let Some(id) = row
                    .get("id")
                    .and_then(Json::as_str)
                    .filter(|id| ids.contains(id))
                else {
                    continue;
                };
                if catalog.headlines.is_none() {
                    catalog.headlines = Some(
                        crate::transcribe::load_transcription_prefixes_for_period(
                            profile,
                            root,
                            &ids,
                            "2023-2025",
                            None,
                        )?
                        .map(|r| r.agreement)
                        .unwrap_or_default(),
                    );
                }
                let at = format!("{path}.{key}[{i}].value");
                if catalog.headlines.as_ref().is_some_and(|a| {
                    a.is_complete_for_prefix(id)
                        && a.accepted.iter().any(|r| {
                            r.quantity == id && matches_headline(profile, row, r) == Some(true)
                        })
                }) {
                    catalog.checked_quotes.insert(at);
                } else {
                    self.findings.push(finding(&at, "filed_quote_mismatch", id));
                }
            }
        }
        let parse_section = |json: String| {
            fmine_io::omf::json::parse(json.as_bytes()).map_err(|detail| {
                Refusal::new(fmine_evidence::RefusalCode::UncitedOutput508, detail)
            })
        };
        // DESIGN (bd-7pjq, bd-oqh9). Both appendices use the same authenticated readings.
        // Cache only trusted reconstructions, including absence. Compare every submitted record.
        let reserve = payload.get("reserve_replacement").filter(|r| {
            payload.get("through").is_some()
                || payload.get("schema").is_some()
                || !reserve_documents_only(r)
        });
        let cutoffs = payload.get("source_cutoffs");
        let need_reserve = reserve.is_some() && catalog.reserve_replacement.is_none();
        let need_cutoffs = cutoffs.is_some() && catalog.source_cutoffs.is_none();
        if need_reserve || need_cutoffs {
            let readings = crate::transcribe::load_transcription_report_all_periods(profile, root)?;
            if need_reserve {
                let appendix =
                    crate::transcribe::reserve::in_assurance(root, profile, readings.as_ref())?;
                catalog.reserve_replacement =
                    Some(appendix.map(|a| parse_section(a.to_json())).transpose()?);
            }
            if need_cutoffs {
                let appendix =
                    crate::transcribe::load_cutoff_appendix(root, profile, readings.as_ref())?;
                catalog.source_cutoffs = Some(
                    appendix
                        .map(|a| parse_section(a.report.to_json()))
                        .transpose()?,
                );
            }
        }
        let expected_reserve = catalog
            .reserve_replacement
            .as_ref()
            .and_then(Option::as_ref);
        if let Some(actual) = reserve
            && (expected_reserve != Some(actual)
                || payload.get("through").is_some_and(|v| *v != Json::Null))
        {
            self.findings.push(finding(
                &format!("{path}.reserve_replacement"),
                "reserve_replacement_mismatch",
                "",
            ));
        }
        if let Some(actual) = cutoffs
            && catalog.source_cutoffs.as_ref().and_then(Option::as_ref) != Some(actual)
        {
            self.findings.push(finding(
                &format!("{path}.source_cutoffs"),
                "source_cutoffs_mismatch",
                "",
            ));
        }
        let expected = &mut catalog.recovery;
        let Some(actual) = payload.get("recovery").filter(|v| !matches!(v, Json::Null)) else {
            return Ok(());
        };
        if expected.is_none() {
            let report = crate::recovery::run_public(root, &profile.issuer, None)?;
            *expected = Some(parse_section(report.to_json())?);
        }
        if expected.as_ref() != Some(actual) {
            self.findings.push(finding(
                &format!("{path}.recovery"),
                "recovery_replay_mismatch",
                "",
            ));
        }
        Ok(())
    }

    /// DESIGN (BD-329.S1). The authenticated workbook determines the visibility of each cited sheet.
    fn check_diagnostic_sheets(&mut self, payload: &Json, path: &str, books: &Sources<'_>) {
        let hidden_records = HIDDEN_COUNTS.map(|(_, population)| population);
        for (section, populations, hidden) in [
            ("one_cell_cos", ["records"].as_slice(), false),
            ("hidden_scope", hidden_records.as_slice(), true),
        ] {
            for population in populations {
                let Some(rows) = payload
                    .get(section)
                    .and_then(|scope| scope.get(population))
                    .and_then(Json::as_array)
                else {
                    continue;
                };
                for (i, row) in rows.iter().enumerate() {
                    let Some(book) = row
                        .get("file")
                        .and_then(Json::as_str)
                        .and_then(|file| books.get(file))
                    else {
                        continue;
                    };
                    let Some(sheet) = row.get("sheet").and_then(Json::as_str) else {
                        continue;
                    };
                    let allowed = if hidden {
                        &book.workbook.hidden_sheets
                    } else {
                        &book.workbook.sheets
                    };
                    if !allowed.iter().any(|candidate| candidate.name == sheet) {
                        self.findings.push(finding(
                            &format!("{path}.{section}.{population}[{i}].sheet"),
                            "diagnostic_sheet_scope_mismatch",
                            sheet,
                        ));
                    }
                }
            }
        }
    }

    /// Authenticate registered PDF document rows in `reserve_replacement` and `transcriptions`, and
    /// cross-check printed share percentages embedded in `waterfall.pairs[*].reason` (`bd-sjrh.2`).
    fn check_registered_documents_and_share_reasons(
        &mut self,
        payload: &Json,
        path: &str,
        books: &Sources<'_>,
        catalog: &RegisteredCatalog<'_>,
    ) {
        if let Some(series) = payload
            .get("reserve_replacement")
            .and_then(|r| r.get("checks"))
            .and_then(|c| c.get("series"))
            .and_then(Json::as_array)
        {
            for (si, s) in series.iter().enumerate() {
                for (di, doc) in s
                    .get("documents")
                    .and_then(Json::as_array)
                    .unwrap_or(&[])
                    .iter()
                    .enumerate()
                {
                    let Some(file) = doc.get("file").and_then(Json::as_str) else {
                        continue;
                    };
                    let dpath =
                        format!("{path}.reserve_replacement.checks.series[{si}].documents[{di}]");
                    match catalog.documents.get(file).copied() {
                        None => self.findings.push(finding(
                            &format!("{dpath}.file"),
                            "unregistered_document",
                            file,
                        )),
                        Some((sha, pages, bytes)) => {
                            if !doc
                                .get("sha256")
                                .and_then(Json::as_str)
                                .is_some_and(|s| s.eq_ignore_ascii_case(sha))
                            {
                                self.findings.push(finding(
                                    &format!("{dpath}.sha256"),
                                    "registered_digest_mismatch",
                                    file,
                                ));
                            }
                            if doc.get("pages").and_then(Json::u64) != Some(pages) {
                                self.findings.push(finding(
                                    &format!("{dpath}.pages"),
                                    "count_mismatch",
                                    file,
                                ));
                            }
                            if doc.get("bytes").and_then(Json::u64) != Some(bytes) {
                                self.findings.push(finding(
                                    &format!("{dpath}.bytes"),
                                    "count_mismatch",
                                    file,
                                ));
                            }
                        }
                    }
                }
            }
        }
        if let Some(docs) = payload
            .get("transcriptions")
            .and_then(|t| t.get("documents"))
            .and_then(Json::as_array)
        {
            for (di, doc) in docs.iter().enumerate() {
                let Some(file) = doc.get("file").and_then(Json::as_str) else {
                    continue;
                };
                let dpath = format!("{path}.transcriptions.documents[{di}]");
                match catalog.documents.get(file).copied() {
                    None => self.findings.push(finding(
                        &format!("{dpath}.file"),
                        "unregistered_document",
                        file,
                    )),
                    Some((sha, _, _)) => {
                        if !doc
                            .get("sha256")
                            .and_then(Json::as_str)
                            .is_some_and(|s| s.eq_ignore_ascii_case(sha))
                        {
                            self.findings.push(finding(
                                &format!("{dpath}.sha256"),
                                "registered_digest_mismatch",
                                file,
                            ));
                        }
                    }
                }
            }
        }
        if let Some(pairs) = payload
            .get("waterfall")
            .and_then(|w| w.get("pairs"))
            .and_then(Json::as_array)
        {
            for (pi, pair) in pairs.iter().enumerate() {
                let Some(reason) = pair.get("reason").and_then(Json::as_str) else {
                    continue;
                };
                let Some((sheet_name, cell_ref, pct, _, _)) = parse_share_mismatch_reason(reason)
                else {
                    continue;
                };
                let from_q = pair.get("from").and_then(Json::as_str);
                let to_q = pair.get("to").and_then(Json::as_str);
                let needle = format!("{pct}%");
                let mut saw_candidate_book = false;
                let mut matched_cell = false;
                let Some((row_idx, col_idx)) = fmine_io::xlsx::parse_a1_ref(cell_ref) else {
                    continue;
                };
                for source in books.values() {
                    if source.kind != SourceKind::MineStats {
                        continue;
                    }
                    let q = source.quarter.as_str();
                    if Some(q) != from_q && Some(q) != to_q {
                        continue;
                    }
                    saw_candidate_book = true;
                    if let Some(sheet) =
                        source.workbook.sheets.iter().find(|s| s.name == sheet_name)
                        && let Some(cell) = sheet.cell(row_idx, col_idx)
                        && let CellValue::Text(t) = &cell.value
                        && t.contains(&needle)
                    {
                        matched_cell = true;
                        break;
                    }
                }
                if saw_candidate_book && !matched_cell {
                    self.findings.push(finding(
                        &format!("{path}.waterfall.pairs[{pi}].reason"),
                        "source_value_mismatch",
                        &format!("{sheet_name}!{cell_ref}"),
                    ));
                }
            }
        }
    }

    fn walk(
        &mut self,
        value: &Json,
        path: &str,
        books: &Sources<'_>,
        catalog: &RegisteredCatalog<'_>,
        all_sources_verified: bool,
    ) {
        self.walk_scoped(
            value,
            path,
            books,
            catalog,
            all_sources_verified,
            &BTreeSet::new(),
        );
    }

    fn walk_scoped(
        &mut self,
        value: &Json,
        path: &str,
        books: &Sources<'_>,
        catalog: &RegisteredCatalog<'_>,
        all_sources_verified: bool,
        pdf_docs: &BTreeSet<String>,
    ) {
        match value {
            Json::Object(fields) => {
                if let Some(Json::Number(submitted)) = value.get("v") {
                    if let Some(at) = value.get("at").and_then(Json::as_str) {
                        let is_declared_pdf = at
                            .split_once(':')
                            .is_some_and(|(file, _)| pdf_docs.contains(&format!("{file}:")));
                        if !is_declared_pdf && !catalog.checked_quotes.contains(path) {
                            match verify_number(books, at, value, path, submitted) {
                                Ok(()) => self.matching_cell_values += 1,
                                Err((field, kind)) => {
                                    self.findings
                                        .push(finding(&child_path(path, field), kind, at))
                                }
                            }
                        }
                    } else if value.get("rule").and_then(Json::as_str) != Some(INSTANCE_COUNT) {
                        match verify_derivation(books, all_sources_verified, value, path, submitted)
                        {
                            Ok(true) => self.matching_derivations += 1,
                            Ok(false) => {}
                            Err(error) => self.findings.push(error),
                        }
                    }
                }
                for (key, child) in fields {
                    let next = child_path(path, key);
                    if key == "company_figures"
                        && child.get("schema").and_then(Json::as_str)
                            == Some(crate::figures::SCHEMA)
                    {
                        let docs = self.company_pdf_docs(child, &next, books, catalog);
                        self.walk_scoped(child, &next, books, catalog, all_sources_verified, &docs);
                    } else {
                        self.walk_scoped(
                            child,
                            &next,
                            books,
                            catalog,
                            all_sources_verified,
                            pdf_docs,
                        );
                    }
                }
            }
            Json::Array(values) => {
                for (i, child) in values.iter().enumerate() {
                    self.walk_scoped(
                        child,
                        &format!("{path}[{i}]"),
                        books,
                        catalog,
                        all_sources_verified,
                        pdf_docs,
                    );
                }
            }
            _ => {}
        }
    }

    fn company_pdf_docs(
        &mut self,
        object: &Json,
        path: &str,
        books: &Sources<'_>,
        catalog: &RegisteredCatalog<'_>,
    ) -> BTreeSet<String> {
        let mut docs = BTreeSet::new();
        let rows = object
            .get("sources")
            .and_then(Json::as_array)
            .unwrap_or(&[]);
        for (i, row) in rows.iter().enumerate() {
            let Some(pages) = row.get("pages") else {
                continue;
            };
            let Some(file) = row
                .get("file")
                .and_then(Json::as_str)
                .filter(|f| !f.is_empty())
            else {
                continue;
            };
            if books.contains_key(file) || catalog.workbooks.contains(file) {
                self.findings.push(finding(
                    &format!("{path}.sources[{i}].pages"),
                    "invalid_document_pages",
                    file,
                ));
                continue;
            }
            let Some(&(doc_sha, doc_pages, doc_bytes)) = catalog.documents.get(file) else {
                self.findings.push(finding(
                    &format!("{path}.sources[{i}].file"),
                    "unregistered_source",
                    file,
                ));
                continue;
            };
            let mut ok = true;
            if !row
                .get("sha256")
                .and_then(Json::as_str)
                .is_some_and(|d| d.eq_ignore_ascii_case(doc_sha))
            {
                self.findings.push(finding(
                    &format!("{path}.sources[{i}].sha256"),
                    "registered_digest_mismatch",
                    file,
                ));
                ok = false;
            }
            if super::output::canonical_pos_u64(pages) != Some(doc_pages) {
                self.findings.push(finding(
                    &format!("{path}.sources[{i}].pages"),
                    "invalid_document_pages",
                    file,
                ));
                ok = false;
            }
            if let Some(bytes) = row.get("bytes")
                && super::output::canonical_pos_u64(bytes) != Some(doc_bytes)
            {
                self.findings.push(finding(
                    &format!("{path}.sources[{i}].bytes"),
                    "invalid_source_bytes",
                    file,
                ));
                ok = false;
            }
            if ok {
                docs.insert(Locator::format_citation(file, ""));
            }
        }
        docs
    }
}

fn verify_workbook_count(
    books: &Sources<'_>,
    all_sources_verified: bool,
    object: &Json,
    path: &str,
    count: Option<&WorkbookCount>,
) -> Result<bool, CitationFinding> {
    let Some(selector) = object.get("of").and_then(Json::as_str) else {
        return Ok(false);
    };
    if object.get("in").is_some() {
        return Ok(false);
    }
    let actual = if selector == "sources" && all_sources_verified {
        match count {
            None => Some(books.len() as u64),
            Some(count) if count.summed => books
                .values()
                .try_fold(0_u64, |sum, source| sum.checked_add((count.value)(source))),
            _ => None,
        }
    } else {
        split_file_selector(selector).and_then(|(file, digest)| {
            let source = books.get(file)?;
            let actual_digest = Digest32(source.workbook.sha256).to_hex();
            digest
                .eq_ignore_ascii_case(&actual_digest)
                .then_some((count?.value)(source))
        })
    };
    match actual {
        Some(value) if object.get("v").and_then(Json::u64) == Some(value) => Ok(true),
        Some(_) => Err(finding(&format!("{path}.v"), "count_mismatch", selector)),
        None => Ok(false),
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
    all_sources_verified: bool,
    object: &Json,
    path: &str,
    submitted: &str,
) -> Result<bool, CitationFinding> {
    let Some(rule) = object.get("rule").and_then(Json::as_str) else {
        return Ok(false);
    };
    let version = object.get("rules_version").and_then(Json::as_str);
    if WATERFALL_RULES.contains(&rule)
        && version.is_some_and(|v| WATERFALL_RULES_VERSIONS.contains(&v))
    {
        let inputs = object.get("in").and_then(Json::as_array).unwrap_or(&[]);
        if inputs.is_empty() {
            return Err(finding(
                &format!("{path}.in"),
                "invalid_derivation_arity",
                "",
            ));
        }
        for (i, input) in inputs.iter().enumerate() {
            let at = input.as_str().unwrap_or_default();
            let input_path = format!("{path}.in[{i}]");
            let (_, sheet, row, col) =
                resolve(books, at, false).map_err(|kind| finding(&input_path, kind, at))?;
            if sheet.cell(row, col).is_none() {
                return Err(finding(&input_path, "missing_source_cell", at));
            }
        }
        return Ok(false);
    }
    if version != Some(RULES_VERSION) {
        return Ok(false);
    }
    let count = WORKBOOK_COUNTS.iter().find(|count| count.rule == rule);
    if rule == WORKBOOK_COUNT || count.is_some() {
        return verify_workbook_count(books, all_sources_verified, object, path, count);
    }
    if !matches!(rule, COMPONENT_SUM | RESIDUAL | RATE_INTERVAL | COUNT) {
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
    let include_hidden = is_hidden_scope_exception(path);
    for (i, input) in inputs.iter().enumerate() {
        let at = input.as_str().unwrap_or_default();
        let input_path = format!("{path}.in[{i}]");
        let (source, sheet, row, col) =
            resolve(books, at, include_hidden).map_err(|kind| finding(&input_path, kind, at))?;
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

fn is_hidden_scope_exception(path: &str) -> bool {
    let path = path
        .strip_prefix("$.payload.")
        .or_else(|| path.strip_prefix("$."))
        .unwrap_or_default();
    path.strip_prefix("hidden_scope.exceptions[")
        .and_then(|rest| rest.split_once("]."))
        .is_some_and(|(index, _)| is_canonical_index(index))
}

fn indexed_suffix<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let (index, rest) = path.strip_prefix(prefix)?.split_once(']')?;
    is_canonical_index(index).then_some(rest)
}

// DESIGN (bd-p45y). Challenge drafts retain original AISC operands directly and inside
// each appearance of a transition. An arbitrary descendant of a packet is not an operand.
fn packet_operand(path: &str) -> bool {
    if indexed_suffix(path, ".operands[") == Some(".cited")
        || indexed_suffix(path, ".other_printed_evidence.operands[") == Some(".cited")
    {
        return true;
    }
    let Some(evidence) =
        indexed_suffix(path, ".findings[").and_then(|p| p.strip_prefix(".ledger_evidence"))
    else {
        return false;
    };
    let identity = [
        ".current.identity",
        ".previous.identity",
        ".first_registered.identity",
    ]
    .into_iter()
    .find_map(|prefix| evidence.strip_prefix(prefix))
    .or_else(|| {
        indexed_suffix(evidence, ".earliest_registered_assertions[")?.strip_prefix(".identity")
    })
    .unwrap_or(evidence);
    indexed_suffix(identity, ".cited.operands[") == Some("")
}

fn is_aisc_identity_operand(path: &str) -> bool {
    let path = path
        .strip_prefix("$.payload.")
        .or_else(|| path.strip_prefix("$."))
        .unwrap_or_default();
    if let Some(packet) = indexed_suffix(path, "packets[") {
        return packet_operand(packet);
    }
    [
        "instances[",
        "identity_ledger.exceptions[",
        "hidden_scope.exceptions[",
    ]
    .into_iter()
    .any(|prefix| {
        path.strip_prefix(prefix)
            .and_then(|path| path.split_once("].cited.operands["))
            .is_some_and(|(instance, operand)| {
                is_canonical_index(instance)
                    && operand.strip_suffix(']').is_some_and(is_canonical_index)
            })
    })
}

fn verify_number(
    books: &Sources<'_>,
    at: &str,
    citation: &Json,
    path: &str,
    submitted: &str,
) -> Result<(), (&'static str, &'static str)> {
    let include_hidden = is_hidden_scope_exception(path);
    let (source, sheet, row, col) =
        resolve(books, at, include_hidden).map_err(|kind| ("at", kind))?;
    let digest = Digest32(source.workbook.sha256).to_hex();
    if !citation
        .get("sha256")
        .and_then(Json::as_str)
        .is_some_and(|supplied| supplied.eq_ignore_ascii_case(&digest))
    {
        return Err(("sha256", "registered_digest_mismatch"));
    }
    let cell = sheet.cell(row, col).ok_or(("at", "missing_source_cell"))?;
    let identity_operand =
        source.kind == SourceKind::AiscReconciliation && is_aisc_identity_operand(path);
    compare_cell(
        cell,
        citation.get("value_basis"),
        identity_operand,
        submitted,
    )
}

fn compare_cell(
    cell: &ExtractedCell,
    basis: Option<&Json>,
    identity_operand: bool,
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
            // DESIGN (bd-sjrh.1): the AISC ledger uses numeric zero even when its format shows a token.
            if shown.token.is_some()
                && (!identity_operand
                    || basis.is_some()
                    || ExactQty::from_decimal_str(stored) != Ok(ExactQty::from_integer(0)))
            {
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

#[test]
fn packet_operands_replay_stored_zero_only_at_exact_aisc_paths() {
    let source = tests::arithmetic_source();
    let books = Sources::from([(source.file_name.as_str(), &source)]);
    let digest = Digest32(source.workbook.sha256).to_hex();
    let at = "arithmetic.xlsx:Figures!A6";
    let citation = fmine_io::omf::json::parse(
        format!(r#"{{"at":"{at}","sha256":"{digest}","v":0}}"#).as_bytes(),
    )
    .unwrap();
    for path in [
        "$.packets[0].operands[1].cited",
        "$.payload.packets[2].other_printed_evidence.operands[0].cited",
        "$.payload.packets[100].findings[0].ledger_evidence.cited.operands[1]",
        "$.packets[0].findings[0].ledger_evidence.current.identity.cited.operands[10]",
        "$.packets[0].findings[0].ledger_evidence.previous.identity.cited.operands[3]",
        "$.packets[0].findings[1].ledger_evidence.first_registered.identity.cited.operands[0]",
        "$.packets[0].findings[1].ledger_evidence.earliest_registered_assertions[1].identity.cited.operands[0]",
    ] {
        assert_eq!(
            verify_number(&books, at, &citation, path, "0"),
            Ok(()),
            "{path}"
        );
        assert_eq!(
            verify_number(&books, at, &citation, path, "1"),
            Err(("v", "source_value_mismatch"))
        );
        for other in [
            format!("{path}.other"),
            path.replace("packets[", "packets[00"),
            path.replace("operands", "figures"),
        ] {
            assert_eq!(
                verify_number(&books, at, &citation, &other, "0"),
                Err(("at", "source_displays_token"))
            );
        }
    }
}

#[test]
fn packet_order_does_not_reorder_subtraction_or_division() {
    let mut report = crate::run_synthetic_assurance(&[]).unwrap();
    let books = report
        .sources
        .iter()
        .map(|s| (s.file_name.as_str(), s))
        .collect();
    let mut checked = BTreeSet::new();
    for instance in &mut report.instances {
        instance
            .operands
            .sort_by_key(|o| (super::locator(o), o.role.as_str()));
        for (name, cited) in super::derived(instance) {
            let mut object = fmine_io::omf::json::parse(cited.to_json().as_bytes()).unwrap();
            if let Json::Object(fields) = &mut object {
                fields.push(("name".into(), Json::String(name.into())));
            }
            let audit = tests::audit_equation(&books, &object);
            assert_eq!(audit.findings, vec![], "{} {name}", instance.subject);
            assert_eq!(audit.matching_derivations, 1);
            checked.insert(name);
        }
    }
    assert_eq!(
        checked,
        BTreeSet::from(["component_sum", "residual", "k", "range_lo", "range_hi"])
    );
}

include!("../../../xtask/testdata/public_citation_workbooks_unit_tests.rs");
