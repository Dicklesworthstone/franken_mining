//! DESIGN (BD-329.S2): audit citations in emitted JSON independently of typed report construction.
//! This checks structure, internal references and counts over submitted records.

use std::collections::{BTreeMap, BTreeSet};

use fmine_io::omf::json::{self, Json};
use fmine_io::xlsx::{col_index_to_letters, parse_a1_ref};
use fmine_registry::transcriptions::Locator;
use fmine_units::ExactQty;

use super::{
    ALTERNATE_FOOTING_RECORDS, ALTERNATE_RATE_RECORDS, CONSISTENCY_CP95_HI, CONSISTENCY_CP95_LO,
    CONSISTENCY_RATE, CitationFinding, HIDDEN_COUNTS, IDENTITY_GROUPS, INSTANCE_COUNT,
    ONE_CELL_STATES, RELAXED_RECORDS, REPORT_COUNT, RULES, RULES_VERSION, WATERFALL_BAR_RULES_LEN,
    WATERFALL_RULES, WATERFALL_RULES_VERSIONS, WORKBOOK_COUNT, WORKBOOK_COUNTS, WorkbookCount,
    file_selector, identity_group_selector, split_file_selector, split_workbook_locator,
};
use crate::aisc::IdentityFamily;
use crate::{HIDDEN_SCOPE, STATE_CODES, js};

mod consistency;
mod pdf_tables;
mod recovery;
mod summaries;

pub(super) use summaries::parse_share_mismatch_reason;

/// Bound input allocation before parsing, with room for the complete 2026Q3 Barrick envelope.
pub const MAX_CITATION_JSON_BYTES: usize = 128 * 1024 * 1024;

/// Strict canonical positive decimal string (`"4"`, never `"+4"`, `"04"` or `"0"`).
pub(super) fn canonical_pos_u64(value: &Json) -> Option<u64> {
    let s = value.as_str()?;
    let n = s.parse::<u64>().ok()?;
    (n > 0 && n.to_string() == s).then_some(n)
}

/// Find uncited numeric leaves, invalid cited-number objects and digits hidden in explanatory prose.
///
/// An fmine.env.v1 envelope is audited at its required object payload; envelope metadata is outside
/// this contract. Otherwise the input is the payload itself. Paths refer to the supplied document.
/// Extracted citations use workbook locators (file:sheet!A1) and a matching sources digest. Derived
/// citations name a registered rule, its version and nonempty source locators. ledger.instance_count
/// instead counts declared identity records by family, state or construction outcome, or from a
/// checked member list.
/// report.record_count counts the declared diagnostic records in a named population.
/// Workbook counts bind to a declared file digest or aggregate the declared source rows.
/// No bytes outside this JSON are read or authenticated.
#[must_use]
pub fn uncited(text: &str) -> Vec<CitationFinding> {
    match parse_document(text) {
        Ok(root) => match payload(&root) {
            Ok((value, path)) => findings_with_verb(value, path, envelope_verb(&root)),
            Err(error) => vec![error],
        },
        Err(error) => vec![error],
    }
}

pub(super) fn envelope_verb(root: &Json) -> Option<&str> {
    (root.get("schema_version").and_then(Json::as_str) == Some("fmine.env.v1"))
        .then(|| root.get("verb").and_then(Json::as_str))
        .flatten()
}

pub(super) fn parse_document(text: &str) -> Result<Json, CitationFinding> {
    if text.len() > MAX_CITATION_JSON_BYTES {
        return Err(finding("$", "input_too_large", ""));
    }
    json::parse(text.as_bytes()).map_err(|detail| finding("$", "malformed_json", &detail))
}

pub(super) fn payload(root: &Json) -> Result<(&Json, &'static str), CitationFinding> {
    if root.get("schema_version").and_then(Json::as_str) == Some("fmine.env.v1") {
        match root.get("payload") {
            Some(payload @ Json::Object(_)) => Ok((payload, "$.payload")),
            _ => Err(finding("$.payload", "invalid_envelope_payload", "")),
        }
    } else if matches!(root, Json::Object(_)) {
        Ok((root, "$"))
    } else if matches!(root, Json::Number(_)) {
        Err(finding("$", "uncited_number", ""))
    } else {
        Err(finding("$", "invalid_citation_payload", ""))
    }
}

pub(super) fn findings(payload: &Json, path: &str) -> Vec<CitationFinding> {
    findings_with_verb(payload, path, None)
}

pub(super) fn findings_with_verb(
    payload: &Json,
    path: &str,
    verb: Option<&str>,
) -> Vec<CitationFinding> {
    let (pdf_tables, pdf_findings) = pdf_tables::check(payload, path);
    let mut audit = Audit {
        root: payload,
        verb,
        sources: BTreeMap::new(),
        documents: BTreeMap::new(),
        recovery_values: BTreeSet::new(),
        ms_stats: None,
        vintage_cache: BTreeMap::new(),
        pdf_tables,
        findings: pdf_findings,
    };
    audit.read_sources(path);
    if let Some(section) = payload.get("recovery").filter(|v| !matches!(v, Json::Null)) {
        let base = format!("{path}.recovery");
        if let Some(checked) = recovery::checked_values(section, &base, &audit.sources) {
            audit.recovery_values = checked;
        } else {
            audit.flag(&base, "invalid_recovery_citations", "");
        }
    }
    audit.check_identity_groups(path);
    audit.check_construction_counts(path);
    audit.check_diagnostic_counts(path);
    audit.check_consistency(path);
    if let Some(extraction) = payload.get("extraction") {
        let path = format!("{path}.extraction");
        audit.check_count_scope(extraction, &path, "workbooks", WORKBOOK_COUNT, "sources");
        for count in WORKBOOK_COUNTS.iter().filter(|count| count.summed) {
            audit.check_count_scope(extraction, &path, count.field, count.rule, "sources");
        }
    }
    audit.walk(payload, path);
    audit.findings.sort();
    audit.findings.dedup();
    audit.findings
}

pub(super) fn finding(path: &str, kind: &'static str, at: &str) -> CitationFinding {
    CitationFinding {
        path: path.to_owned(),
        kind,
        at: at.to_owned(),
    }
}

/// Use bracketed JSON strings for keys that would otherwise make a path ambiguous.
pub(super) fn child_path(path: &str, key: &str) -> String {
    if !key.is_empty()
        && key
            .bytes()
            .enumerate()
            .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit()))
    {
        format!("{path}.{key}")
    } else {
        format!("{path}[{}]", js(key))
    }
}

struct Audit<'a> {
    root: &'a Json,
    /// Envelope `verb` when auditing an `fmine.env.v1` wrapper (enables strict closed-list metadata
    /// verification for `doctor` and `robot-docs` without loosening assurance payload checks).
    verb: Option<&'a str>,
    sources: BTreeMap<&'a str, &'a str>,
    /// Escaped document names map to their digest and declared page count.
    documents: BTreeMap<String, (&'a str, u64)>,
    // Only these exact leaf paths have already passed the recovery-specific citation checks.
    recovery_values: BTreeSet<String>,
    ms_stats: Option<Option<BTreeMap<&'a str, summaries::FileClaimStats>>>,
    vintage_cache: BTreeMap<&'static str, Option<summaries::RecomputedVintages>>,
    pdf_tables: pdf_tables::Checked,
    findings: Vec<CitationFinding>,
}

fn is_ledger_state_counts(path: &str) -> bool {
    if matches!(
        path,
        "$.hidden_scope.by_state" | "$.payload.hidden_scope.by_state"
    ) {
        return true;
    }
    let ledger = path
        .strip_prefix("$.payload.identity_ledger.")
        .or_else(|| path.strip_prefix("$.identity_ledger."));
    ledger == Some("totals")
        || ledger
            .and_then(|path| path.strip_prefix("by_family."))
            .is_some_and(|name| {
                IdentityFamily::ALL
                    .iter()
                    .any(|family| family.as_str() == name)
            })
}

impl<'a> Audit<'a> {
    // DESIGN (bd-xh5p). Check the two diagnostic populations against their
    // submitted members. This does not authenticate the host filesystem.
    fn doctor_population(&mut self, section: &Json, path: &str) {
        let budgets = path == "$.payload.budgets";
        let (members, count) = if budgets {
            ("crate_loc", "crates_checked")
        } else {
            ("manifest_paths", "manifests")
        };
        let mut seen = BTreeSet::new();
        let mut total = Some(0u64);
        let Some(rows) = section.get(members).and_then(Json::as_array) else {
            self.flag(&format!("{path}.{members}"), "invalid_metadata_value", "");
            return;
        };
        let present = section.get("present");
        if !(present == Some(&Json::Bool(true))
            || (rows.is_empty() && present == Some(&Json::Bool(false))))
            || (budgets && section.get("telemetry_only") != Some(&Json::Bool(true)))
        {
            self.flag(&format!("{path}.{members}"), "invalid_metadata_value", "");
        }
        for (i, row) in rows.iter().enumerate() {
            let valid = if budgets {
                let loc = row.get("actual_loc").and_then(canonical_u64_num);
                total = total.and_then(|sum| sum.checked_add(loc?));
                loc.is_some()
                    && row.get("crate").and_then(Json::as_str).is_some_and(|name| {
                        !name.is_empty()
                            && name
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                            && seen.insert(name)
                    })
            } else {
                row.as_str().is_some_and(|name| {
                    name.split('/').next_back() == Some("manifest.toml")
                        && !name.contains(['\\', ':', '\0'])
                        && name.split('/').all(|s| !matches!(s, "" | "." | ".."))
                        && seen.insert(name)
                })
            };
            if !valid {
                self.flag(
                    &format!("{path}.{members}[{i}]"),
                    "invalid_metadata_value",
                    "",
                );
            }
        }
        if section.get(count).and_then(canonical_u64_num) != Some(seen.len() as u64) {
            self.flag(&format!("{path}.{count}"), "count_mismatch", "");
        }
        if budgets
            && (total.is_none()
                || section.get("total_actual_loc").and_then(canonical_u64_num) != total)
        {
            self.flag(&format!("{path}.total_actual_loc"), "count_mismatch", "");
        }
    }

    fn flag(&mut self, path: &str, kind: &'static str, at: &str) {
        self.findings.push(finding(path, kind, at));
    }

    fn read_sources(&mut self, path: &str) {
        let Some(sources) = self.root.get("sources") else {
            return;
        };
        let path = format!("{path}.sources");
        let Some(rows) = sources.as_array() else {
            self.flag(&path, "invalid_sources", "");
            return;
        };
        for (i, row) in rows.iter().enumerate() {
            let at = row.get("file").and_then(Json::as_str).unwrap_or_default();
            let digest = row.get("sha256").and_then(Json::as_str).unwrap_or_default();
            if at.is_empty() || !valid_digest(digest) {
                self.flag(&format!("{path}[{i}]"), "invalid_source", at);
            } else if self.sources.insert(at, digest).is_some() {
                self.flag(&format!("{path}[{i}]"), "duplicate_source", at);
            }
            let is_company_figures =
                self.root.get("schema").and_then(Json::as_str) == Some(crate::figures::SCHEMA);
            if is_company_figures {
                if let Some(bytes) = row.get("bytes")
                    && canonical_pos_u64(bytes).is_none()
                {
                    self.flag(&format!("{path}[{i}].bytes"), "invalid_source_bytes", at);
                }
            } else {
                let selector = file_selector(at, digest);
                for count in &WORKBOOK_COUNTS {
                    self.check_count_scope(
                        row,
                        &format!("{path}[{i}]"),
                        count.field,
                        count.rule,
                        &selector,
                    );
                }
            }
            if let Some(pages) = row.get("pages") {
                if !is_company_figures {
                    self.flag(&format!("{path}[{i}].pages"), "invalid_document_pages", at);
                } else {
                    match canonical_pos_u64(pages) {
                        Some(pages) if !at.is_empty() => {
                            let escaped = Locator::format_citation(at, "");
                            self.documents.entry(escaped).or_insert((digest, pages));
                        }
                        Some(_) => {}
                        None => {
                            self.flag(&format!("{path}[{i}].pages"), "invalid_document_pages", at);
                        }
                    }
                }
            }
        }
        self.read_embedded_pdf_documents(&path);
    }

    fn read_embedded_pdf_documents(&mut self, sources_path: &str) {
        let root = self.root;
        if root.get("schema").and_then(Json::as_str) == Some(crate::figures::SCHEMA) {
            return;
        }
        let Some(rr) = root.get("reserve_replacement") else {
            return;
        };
        if rr.get("schema").and_then(Json::as_str) != Some("fmine.reserve-replacement.report.v1") {
            return;
        }
        let Some(series) = rr
            .get("checks")
            .and_then(|c| c.get("series"))
            .and_then(Json::as_array)
        else {
            return;
        };
        let mut register = |doc: &'a Json, doc_path: &str| {
            let (Some(file), Some(digest), Some(pages)) = (
                doc.get("file")
                    .and_then(Json::as_str)
                    .filter(|s| !s.is_empty()),
                doc.get("sha256")
                    .and_then(Json::as_str)
                    .filter(|s| valid_digest(s)),
                doc.get("pages")
                    .and_then(canonical_u64_num)
                    .filter(|&p| p > 0),
            ) else {
                return;
            };
            let escaped = Locator::format_citation(file, "");
            if let Some(&(prev_digest, prev_pages)) = self.documents.get(&escaped) {
                if !prev_digest.eq_ignore_ascii_case(digest) || prev_pages != pages {
                    self.flag(doc_path, "source_digest_mismatch", file);
                }
            } else {
                self.documents.insert(escaped, (digest, pages));
            }
        };
        let base = sources_path
            .strip_suffix(".sources")
            .unwrap_or(sources_path);
        for (i, s) in series.iter().enumerate() {
            if let Some(docs) = s.get("documents").and_then(Json::as_array) {
                for (j, d) in docs.iter().enumerate() {
                    register(
                        d,
                        &format!("{base}.reserve_replacement.checks.series[{i}].documents[{j}]"),
                    );
                }
            }
            if let Some(d) = s
                .get("headline")
                .and_then(|h| h.get("reading"))
                .and_then(|r| r.get("document"))
            {
                register(
                    d,
                    &format!(
                        "{base}.reserve_replacement.checks.series[{i}].headline.reading.document"
                    ),
                );
            }
        }
    }

    fn check_count_scope(
        &mut self,
        row: &Json,
        path: &str,
        field: &str,
        rule: &str,
        selector: &str,
    ) {
        if let Some(count) = row.get(field)
            && scoped_count(count, rule, selector).is_none()
        {
            self.flag(&child_path(path, field), "invalid_count_scope", selector);
        }
    }

    fn check_identity_groups(&mut self, path: &str) {
        let Some(ledger) = self.root.get("identity_ledger") else {
            return;
        };
        for (section, state) in IDENTITY_GROUPS {
            let Some(groups) = ledger.get(section) else {
                continue;
            };
            let path = format!("{path}.identity_ledger.{section}");
            let Some(groups) = groups.as_array() else {
                self.flag(&path, "invalid_identity_groups", "");
                continue;
            };
            let mut observed = Vec::new();
            for (index, group) in groups.iter().enumerate() {
                let selector = identity_group_selector(section, index);
                let path = format!("{path}[{index}]");
                if group
                    .get("count")
                    .and_then(|count| scoped_count(count, INSTANCE_COUNT, &selector))
                    .is_none()
                {
                    self.flag(&format!("{path}.count"), "invalid_count_scope", &selector);
                }
                let members_path = format!("{path}.instances");
                let Some(members) = group
                    .get("instances")
                    .and_then(Json::as_array)
                    .filter(|members| !members.is_empty())
                else {
                    self.flag(&members_path, "invalid_identity_group_members", "");
                    continue;
                };
                for (i, member) in members.iter().enumerate() {
                    let at = member.as_str().unwrap_or_default();
                    let member_path = format!("{members_path}[{i}]");
                    if let Some((at, family)) = at.rsplit_once(':').filter(|(_, family)| {
                        IdentityFamily::ALL.iter().any(|f| f.as_str() == *family)
                    }) {
                        let _ = self.source(at, &member_path);
                        observed.push((at, family));
                    } else {
                        self.flag(&member_path, "invalid_identity_group_member", at);
                    }
                }
            }
            let expected = self
                .root
                .get("instances")
                .and_then(Json::as_array)
                .and_then(|rows| {
                    rows.iter()
                        .filter(|row| row.get("state").and_then(Json::as_str) == Some(state))
                        .map(|row| Some((row.get("at")?.as_str()?, row.get("family")?.as_str()?)))
                        .collect::<Option<Vec<_>>>()
                });
            observed.sort_unstable();
            if expected.is_none_or(|mut expected| {
                expected.sort_unstable();
                expected != observed
            }) {
                self.flag(&path, "identity_group_membership_mismatch", state);
            }
        }
    }

    fn check_construction_counts(&mut self, path: &str) {
        let Some(ledger) = self.root.get("identity_ledger") else {
            return;
        };
        let path = format!("{path}.identity_ledger");
        self.check_count_scope(
            ledger,
            &path,
            "relaxation_only",
            INSTANCE_COUNT,
            RELAXED_RECORDS,
        );
        if let Some(alternate) = ledger.get("alternate_construction") {
            let path = format!("{path}.alternate_construction");
            if alternate.get("construction").and_then(Json::as_str) != Some("rounded_once")
                || alternate.get("scored").and_then(Json::as_bool) != Some(false)
            {
                self.flag(&path, "invalid_rounding_construction", "");
            }
            self.check_count_scope(
                alternate,
                &path,
                "footing_consistent",
                INSTANCE_COUNT,
                ALTERNATE_FOOTING_RECORDS,
            );
            self.check_count_scope(
                alternate,
                &path,
                "rate_consistent_of_declared_consistent",
                INSTANCE_COUNT,
                ALTERNATE_RATE_RECORDS,
            );
        }
    }

    fn check_diagnostic_counts(&mut self, path: &str) {
        if let Some(report) = self.root.get("one_cell_cos") {
            let path = format!("{path}.one_cell_cos");
            self.require_report_count(report, &path, "columns", "one_cell_cos.records");
            for state in ONE_CELL_STATES {
                self.require_report_count(
                    report,
                    &path,
                    state,
                    &format!("one_cell_cos.records[state={state}]"),
                );
            }
            let failures = |rows: &'a Json, only_failed: bool| -> Option<BTreeSet<_>> {
                rows.as_array()?
                    .iter()
                    .filter(|row| {
                        !only_failed || row.get("state").and_then(Json::as_str) == Some("fail")
                    })
                    .map(|row| {
                        Some((
                            self.report_sheet(row)?,
                            row.get("column")?.as_str()?,
                            row.get("subject")?.as_str()?,
                        ))
                    })
                    .collect()
            };
            let observed = report.get("failing").and_then(|rows| {
                failures(rows, false)
                    .filter(|keys| rows.as_array().is_some_and(|rows| rows.len() == keys.len()))
            });
            let expected = report.get("records").and_then(|rows| failures(rows, true));
            if observed.is_none() || observed != expected {
                self.flag(
                    &format!("{path}.failing"),
                    "invalid_one_cell_failures",
                    "one_cell_cos.records[state=fail]",
                );
            }
        }
        if let Some(report) = self.root.get("hidden_scope") {
            let path = format!("{path}.hidden_scope");
            for (field, population) in HIDDEN_COUNTS {
                self.require_report_count(
                    report,
                    &path,
                    field,
                    &format!("hidden_scope.{population}"),
                );
            }
            if report.get("counted").and_then(Json::as_bool) != Some(false)
                || report.get("scope").and_then(Json::as_str) != Some(HIDDEN_SCOPE)
            {
                self.flag(&path, "invalid_hidden_scope", "");
            }
            if let Some(totals) = report.get("by_state") {
                for state in STATE_CODES {
                    self.require_report_count(
                        totals,
                        &format!("{path}.by_state"),
                        state,
                        &format!("hidden_scope.records[state={state}]"),
                    );
                }
            } else {
                self.flag(
                    &format!("{path}.by_state"),
                    "invalid_count_scope",
                    "hidden_scope.records",
                );
            }
        }
    }

    fn require_report_count(&mut self, report: &Json, path: &str, field: &str, selector: &str) {
        if report
            .get(field)
            .and_then(|count| scoped_count(count, REPORT_COUNT, selector))
            .is_none()
        {
            self.flag(&child_path(path, field), "invalid_count_scope", selector);
        }
    }

    fn report_sheet(&self, row: &'a Json) -> Option<(&'a str, &'a str)> {
        let file = row.get("file")?.as_str()?;
        let sheet = row.get("sheet")?.as_str()?;
        (self.sources.contains_key(file) && !sheet.is_empty()).then_some((file, sheet))
    }

    fn selected_report_count(&self, selector: &str) -> Option<usize> {
        let (path, selected) = match selector.split_once("[state=") {
            Some((path, state)) => (path, Some(state.strip_suffix(']')?)),
            None => (selector, None),
        };
        let (section, population) = path.split_once('.')?;
        let report = self.root.get(section)?;
        let states = match path {
            "one_cell_cos.records" => ONE_CELL_STATES.as_slice(),
            "hidden_scope.records" => STATE_CODES.as_slice(),
            "hidden_scope.tables"
            | "hidden_scope.unregistered_header_records"
            | "hidden_scope.table_refusal_records" => &[],
            _ => return None,
        };
        if selected.is_some_and(|state| !states.contains(&state)) {
            return None;
        }
        let mut keys = BTreeSet::new();
        let mut count = 0;
        for row in report.get(population)?.as_array()? {
            let sheet = self.report_sheet(row)?;
            let (cell, family) = match path {
                "one_cell_cos.records" => {
                    let column = row.get("column")?.as_str()?;
                    if row.get("subject")?.as_str()?.is_empty()
                        || !column.bytes().all(|b| b.is_ascii_uppercase())
                        || parse_a1_ref(&format!("{column}1")).is_none()
                    {
                        return None;
                    }
                    (column, "")
                }
                "hidden_scope.records" | "hidden_scope.unregistered_header_records" => {
                    let cell = row.get("cell")?.as_str()?;
                    let (row_number, column) = parse_a1_ref(cell)?;
                    if format!("{}{row_number}", col_index_to_letters(column)) != cell
                        || !report
                            .get("tables")?
                            .as_array()?
                            .iter()
                            .any(|table| self.report_sheet(table) == Some(sheet))
                    {
                        return None;
                    }
                    let family = if population == "records" {
                        let family = row.get("family")?.as_str()?;
                        if !IdentityFamily::ALL.iter().any(|f| f.as_str() == family) {
                            return None;
                        }
                        family
                    } else {
                        ""
                    };
                    (cell, family)
                }
                _ => ("", ""),
            };
            let state = if states.is_empty() {
                ""
            } else {
                row.get("state")?
                    .as_str()
                    .filter(|state| states.contains(state))?
            };
            if !keys.insert((sheet, cell, family)) {
                return None;
            }
            count += usize::from(selected.is_none_or(|selected| selected == state));
        }
        Some(count)
    }

    fn walk(&mut self, value: &Json, path: &str) {
        if path.ends_with(".within_vintage") && self.is_checked_consistency_statistics(path) {
            return;
        }
        match value {
            Json::Number(_) if self.pdf_tables.numbers.contains(path) => {}
            Json::Number(_) => self.flag(path, "uncited_number", ""),
            Json::Array(values) => {
                for (i, value) in values.iter().enumerate() {
                    self.walk(value, &format!("{path}[{i}]"));
                }
            }
            Json::Object(fields) => {
                if self.verb == Some("doctor")
                    && matches!(path, "$.payload.budgets" | "$.payload.forecasts")
                {
                    self.doctor_population(value, path);
                }
                // DESIGN (BD-329.S1): in these state maps, v identifies a refusal count.
                let has_value = value.get("v").is_some()
                    && !is_ledger_state_counts(path)
                    && !summaries::is_mine_stats_ledger_family(path)
                    && !self.pdf_tables.state_maps.contains(path);
                if has_value && !self.recovery_values.contains(path) {
                    self.citation(value, path);
                }
                for (key, field) in fields {
                    let next = child_path(path, key);
                    // Company quotations carry their own checked document population and digest.
                    // Keep that explicit source scope separate from the parent workbook ledger.
                    if key == "company_figures"
                        && field.get("schema").and_then(Json::as_str)
                            == Some(crate::figures::SCHEMA)
                    {
                        self.findings.extend(findings(field, &next));
                        continue;
                    }
                    if has_value && key == "v" && matches!(field, Json::Number(_)) {
                        continue;
                    }
                    if has_value && key == "interval" && is_waterfall_bar_citation(value) {
                        if !valid_interval(value.get("v"), field) {
                            self.flag(&next, "invalid_citation_interval", "");
                        }
                        continue;
                    }
                    if key == "counts"
                        && matches!(
                            next.as_str(),
                            "$.waterfall.counts" | "$.payload.waterfall.counts"
                        )
                        && self.check_waterfall_counts(value, field, &next)
                    {
                        continue;
                    }
                    if matches!(path, "$.published_cutoffs" | "$.payload.published_cutoffs")
                        && self.check_published_cutoff_count(value, key, field, &next)
                    {
                        continue;
                    }
                    if matches!(
                        path,
                        "$.cross_vintage_ledger.aisc"
                            | "$.payload.cross_vintage_ledger.aisc"
                            | "$.cross_vintage_ledger.mine_stats"
                            | "$.payload.cross_vintage_ledger.mine_stats"
                    ) && self.check_cross_vintage_summary(value, key, field, &next)
                    {
                        continue;
                    }
                    if self.root.get("schema").and_then(Json::as_str)
                        == Some("fmine.challenge_packets.v1")
                        && key == "count"
                        && matches!(next.as_str(), "$.count" | "$.payload.count")
                    {
                        let Some(got) = canonical_u64_num(field) else {
                            self.flag(&next, "count_mismatch", "");
                            continue;
                        };
                        let want = self
                            .root
                            .get("packets")
                            .and_then(Json::as_array)
                            .map(|rows| rows.len() as u64);
                        if want != Some(got) {
                            self.flag(&next, "count_mismatch", "");
                        }
                        continue;
                    }
                    if key == "occurrence"
                        && self.is_keyed_occurrence_owner(path, value, fields, field)
                    {
                        continue;
                    }
                    if key == "page" && is_sources_row_reconciliation(path, value, fields) {
                        continue;
                    }
                    if self.check_diagnostic_envelope_field(value, path, key, field, &next) {
                        continue;
                    }
                    if self.check_source_cutoffs_field(value, path, key, field, &next) {
                        continue;
                    }
                    if self.check_summary_field(value, path, key, field, &next) {
                        continue;
                    }
                    if matches!(
                        key.as_str(),
                        "reason" | "why" | "no_claim" | "rule_text" | "missing_fact"
                    ) && field.as_str().is_some_and(|text| {
                        let robot_docs_guard = self.verb == Some("robot-docs")
                            && next == "$.payload.scheme_exposure.no_claim"
                            && !contains_unexplained_digit(&text.replace("(G-HELM-1)", ""));
                        !robot_docs_guard
                            && contains_unexplained_digit(text)
                            && !self.pdf_tables.reasons.contains(&next)
                            && !(key == "reason"
                                && self.is_verified_prose_reason(value, path, text))
                    }) {
                        self.flag(&next, "number_in_prose", "");
                    }
                    self.walk(field, &next);
                }
            }
            Json::Null | Json::Bool(_) | Json::String(_) => {}
        }
    }

    fn citation(&mut self, object: &Json, path: &str) {
        if !matches!(object.get("v"), Some(Json::Number(_))) {
            self.flag(&format!("{path}.v"), "invalid_cited_value", "");
        }
        let extracted = object.get("at").is_some() || object.get("sha256").is_some();
        let derived = ["rule", "rules_version", "in", "of"]
            .iter()
            .any(|key| object.get(key).is_some());
        match (extracted, derived) {
            (true, true) => self.flag(path, "mixed_citation_modes", ""),
            (true, false) => {
                let at = object.get("at").and_then(Json::as_str).unwrap_or_default();
                let source = self.source(at, &format!("{path}.at"));
                let digest = object.get("sha256").and_then(Json::as_str);
                if !digest.is_some_and(valid_digest) {
                    self.flag(&format!("{path}.sha256"), "invalid_source_digest", at);
                } else if let Some(source) = source
                    && digest != Some(source)
                {
                    self.flag(&format!("{path}.sha256"), "source_digest_mismatch", at);
                }
            }
            (false, true) => self.derivation(object, path),
            (false, false) => self.flag(&format!("{path}.v"), "uncited_number", ""),
        }
    }

    fn source(&mut self, at: &str, path: &str) -> Option<&'a str> {
        if let Some((file, address)) = at.split_once(':')
            && let Some((digest, pages)) = self.documents.get(&format!("{file}:")).copied()
        {
            let valid = address
                .strip_prefix('p')
                .and_then(|s| s.split_once(':'))
                .and_then(|(page, rest)| Some((page.parse::<u64>().ok()?, page, rest)))
                .is_some_and(|(page, printed, rest)| {
                    page > 0
                        && page <= pages
                        && page.to_string() == printed
                        && rest.split_once(':').is_some_and(|(table, rest)| {
                            !table.is_empty()
                                && rest.split_once('/').is_some_and(|(row, column)| {
                                    !row.is_empty() && !column.is_empty()
                                })
                        })
                        && !address.chars().any(char::is_control)
                });
            if valid {
                return Some(digest);
            }
            self.flag(path, "invalid_source_locator", at);
            return None;
        }
        let Some((file, _, cell)) = split_workbook_locator(at) else {
            self.flag(path, "invalid_source_locator", at);
            return None;
        };
        if !cell
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            || parse_a1_ref(cell).is_none()
        {
            self.flag(path, "invalid_source_locator", at);
            return None;
        }
        match self.sources.get(file).copied() {
            Some(digest) => Some(digest),
            None => {
                self.flag(path, "unregistered_source", at);
                None
            }
        }
    }

    fn derivation(&mut self, object: &Json, path: &str) {
        let rule = object.get("rule").and_then(Json::as_str);
        let version = object.get("rules_version").and_then(Json::as_str);
        let workbook_count = WORKBOOK_COUNTS
            .iter()
            .find(|count| Some(count.rule) == rule);
        let is_waterfall = rule.is_some_and(|rule| WATERFALL_RULES.contains(&rule));
        let known_ledger = workbook_count.is_some()
            || rule == Some(WORKBOOK_COUNT)
            || rule.is_some_and(|rule| RULES.contains(&rule));
        if !known_ledger && !is_waterfall {
            self.flag(&format!("{path}.rule"), "unknown_rule", "");
        }
        let version_ok = if is_waterfall {
            version.is_some_and(|v| WATERFALL_RULES_VERSIONS.contains(&v))
        } else {
            version == Some(RULES_VERSION)
        };
        if !version_ok {
            self.flag(
                &format!("{path}.rules_version"),
                "unknown_rules_version",
                "",
            );
        }
        if matches!(
            rule,
            Some(CONSISTENCY_RATE | CONSISTENCY_CP95_LO | CONSISTENCY_CP95_HI)
        ) {
            self.flag(path, "unscoped_consistency_statistic", "");
            return;
        }
        if matches!(rule, Some(INSTANCE_COUNT | REPORT_COUNT)) {
            if object.get("in").is_some() {
                self.flag(path, "mixed_citation_modes", "");
            }
            match object
                .get("of")
                .and_then(Json::as_str)
                .and_then(|selector| {
                    if rule == Some(REPORT_COUNT) {
                        self.selected_report_count(selector)
                    } else {
                        self.selected_count(selector)
                    }
                }) {
                Some(count) if object.get("v").and_then(Json::u64) == u64::try_from(count).ok() => {
                }
                Some(_) => self.flag(&format!("{path}.v"), "count_mismatch", ""),
                None => self.flag(&format!("{path}.of"), "invalid_count_selector", ""),
            }
            return;
        }
        if workbook_count.is_some() || rule == Some(WORKBOOK_COUNT) {
            self.workbook_count(object, path, workbook_count);
            return;
        }
        if object.get("of").is_some() {
            self.flag(&format!("{path}.of"), "unexpected_count_selector", "");
        }
        match object.get("in").and_then(Json::as_array) {
            Some(inputs) if !inputs.is_empty() => {
                for (i, input) in inputs.iter().enumerate() {
                    let _ = self.source(
                        input.as_str().unwrap_or_default(),
                        &format!("{path}.in[{i}]"),
                    );
                }
            }
            _ => self.flag(&format!("{path}.in"), "missing_derivation_inputs", ""),
        }
    }

    fn workbook_count(&mut self, object: &Json, path: &str, count: Option<&WorkbookCount>) {
        if object.get("in").is_some() {
            self.flag(path, "mixed_citation_modes", "");
        }
        let selector = object.get("of").and_then(Json::as_str).unwrap_or_default();
        let value = object.get("v").and_then(Json::u64);
        if selector == "sources" {
            match self.workbook_total(count) {
                Some(expected) if Some(expected) == value => {}
                Some(_) => self.flag(&format!("{path}.v"), "count_mismatch", selector),
                None => self.flag(&format!("{path}.of"), "invalid_count_selector", selector),
            }
        } else if count.is_none()
            || !split_file_selector(selector)
                .is_some_and(|(file, sha)| self.sources.get(file).copied() == Some(sha))
        {
            self.flag(&format!("{path}.of"), "invalid_count_selector", selector);
        } else if value.is_none() {
            self.flag(&format!("{path}.v"), "invalid_count_value", selector);
        }
    }

    fn workbook_total(&self, count: Option<&WorkbookCount>) -> Option<u64> {
        let rows = self.root.get("sources")?.as_array()?;
        let Some(count) = count else {
            return Some(rows.len() as u64);
        };
        if !count.summed {
            return None;
        }
        rows.iter().try_fold(0_u64, |sum, row| {
            let selector = file_selector(row.get("file")?.as_str()?, row.get("sha256")?.as_str()?);
            let value = scoped_count(row.get(count.field)?, count.rule, &selector)?;
            sum.checked_add(value)
        })
    }

    fn selected_count(&self, selector: &str) -> Option<usize> {
        if let Some(group) = selector.strip_prefix("identity_ledger.") {
            let (section, index) = group.strip_suffix("].instances")?.split_once('[')?;
            let index = index.parse::<usize>().ok()?;
            if !IDENTITY_GROUPS.iter().any(|(key, _)| *key == section)
                || selector != identity_group_selector(section, index)
            {
                return None;
            }
            return Some(
                self.root
                    .get("identity_ledger")?
                    .get(section)?
                    .as_array()?
                    .get(index)?
                    .get("instances")?
                    .as_array()?
                    .len(),
            );
        }
        let rows = self.root.get("instances")?.as_array()?;
        if matches!(
            selector,
            ALTERNATE_FOOTING_RECORDS | ALTERNATE_RATE_RECORDS | RELAXED_RECORDS
        ) {
            return self.selected_construction_count(rows, selector);
        }
        let mut family = None;
        let mut state = None;
        if selector != "instances" {
            let selector = selector.strip_prefix("instances[")?.strip_suffix(']')?;
            for filter in selector.split(',') {
                match filter.split_once('=')? {
                    ("family", value)
                        if family.is_none()
                            && IdentityFamily::ALL.iter().any(|f| f.as_str() == value) =>
                    {
                        family = Some(value);
                    }
                    ("state", value)
                        if state.is_none()
                            && ["i", "ii", "iii", "iv", "v", "np"].contains(&value) =>
                    {
                        state = Some(value);
                    }
                    _ => return None,
                }
            }
        }
        let mut count = 0;
        for row in rows {
            let row_family = row.get("family")?.as_str()?;
            let row_state = row.get("state")?.as_str()?;
            if !IdentityFamily::ALL.iter().any(|f| f.as_str() == row_family)
                || !["i", "ii", "iii", "iv", "v", "np"].contains(&row_state)
            {
                return None;
            }
            let matches_family = family.is_none_or(|family| row_family == family);
            let matches_state = state.is_none_or(|state| row_state == state);
            count += usize::from(matches_family && matches_state);
        }
        Some(count)
    }

    fn selected_construction_count(&self, rows: &[Json], selector: &str) -> Option<usize> {
        rows.iter().try_fold(0, |count, row| {
            let (file, _, cell) = split_workbook_locator(row.get("at")?.as_str()?)?;
            if !self.sources.contains_key(file) || parse_a1_ref(cell).is_none() {
                return None;
            }
            let family = row.get("family")?.as_str()?;
            let family = IdentityFamily::ALL
                .into_iter()
                .find(|f| f.as_str() == family)?;
            let state = row.get("state")?.as_str()?;
            let alternate = match (row.get("alternate_consistent")?, state) {
                (Json::Bool(value), "i") => *value,
                (Json::Bool(value), "iii") if family.is_footing() => *value,
                (Json::Null, "ii" | "iv" | "v" | "np") => false,
                _ => return None,
            };
            let relaxed = row.get("relaxation_only")?.as_bool()?;
            if relaxed && (state != "i" || family != IdentityFamily::CosPerOunce) {
                return None;
            }
            let selected = match selector {
                ALTERNATE_FOOTING_RECORDS => family.is_footing() && alternate,
                ALTERNATE_RATE_RECORDS => !family.is_footing() && state == "i" && alternate,
                RELAXED_RECORDS => relaxed,
                _ => return None,
            };
            Some(count + usize::from(selected))
        })
    }
    fn is_keyed_occurrence_owner(
        &self,
        path: &str,
        object: &Json,
        fields: &[(String, Json)],
        occurrence: &Json,
    ) -> bool {
        if canonical_u64_num(occurrence).is_none() {
            return false;
        }
        if is_disclosure_scope_path(path)
            && fields.len() == 6
            && ["line", "period_from", "period_to", "subject", "unit"]
                .into_iter()
                .all(|key| non_empty_str(object, key))
        {
            return true;
        }
        let Some(at) = object.get("at").and_then(Json::as_str) else {
            return false;
        };
        let Some((file, _, cell)) = split_workbook_locator(at) else {
            return false;
        };
        let Some(expected_sha) = self.sources.get(file).copied() else {
            return false;
        };
        cell.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && parse_a1_ref(cell).is_some()
            && object
                .get("sha256")
                .and_then(Json::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case(expected_sha))
            && [
                "claim_id", "issuer", "subject", "period", "vintage", "line", "unit",
            ]
            .into_iter()
            .all(|key| non_empty_str(object, key))
    }

    fn check_waterfall_counts(&mut self, wf: &Json, counts: &Json, path: &str) -> bool {
        let (Some(pairs), Json::Object(fields)) =
            (wf.get("pairs").and_then(Json::as_array), counts)
        else {
            return false;
        };
        let keys = [
            "pairs",
            "lmdi",
            "additive_fallback",
            "refused",
            "gold_site_pairs",
            "copper_site_pairs",
            "region_pairs",
            "company_pairs",
            "bars",
            "sign_not_determined",
        ];
        if fields.len() != keys.len() {
            return false;
        }
        let mut exp = [0_u64; 10];
        exp[0] = pairs.len() as u64;
        for p in pairs {
            let k = match p.get("kind").and_then(Json::as_str) {
                Some("lmdi") => 1,
                Some("additive_fallback") => 2,
                Some("refused") => 3,
                _ => return false,
            };
            let s = match p.get("scope").and_then(Json::as_str) {
                Some("gold_site") => 4,
                Some("copper_site") => 5,
                Some("region") => 6,
                Some("company") => 7,
                _ => return false,
            };
            exp[k] += 1;
            exp[s] += 1;
            for b in p.get("bars").and_then(Json::as_array).unwrap_or(&[]) {
                exp[8] += 1;
                exp[9] +=
                    u64::from(b.get("sign_not_determined").and_then(Json::as_bool) == Some(true));
            }
        }
        let mut got = [0_u64; 10];
        for (slot, key) in got.iter_mut().zip(keys) {
            let Some(v) = counts.get(key).and_then(canonical_u64_num) else {
                return false;
            };
            *slot = v;
        }
        for ((key, actual), want) in keys.into_iter().zip(got).zip(exp) {
            if actual != want {
                self.flag(&format!("{path}.{key}"), "count_mismatch", "");
            }
        }
        true
    }

    fn check_published_cutoff_count(
        &mut self,
        pc: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        if !matches!(
            key,
            "cases" | "reproduced" | "within_input_rounding" | "conflict"
        ) {
            return false;
        }
        let (Some(rows), Some(got)) = (
            pc.get("rows").and_then(Json::as_array),
            canonical_u64_num(field),
        ) else {
            return false;
        };
        let want = if key == "cases" {
            rows.len()
        } else {
            rows.iter()
                .filter(|r| r.get("state").and_then(Json::as_str) == Some(key))
                .count()
        } as u64;
        if got != want {
            self.flag(path, "count_mismatch", "");
        }
        true
    }

    fn check_cross_vintage_summary(
        &mut self,
        ledger: &Json,
        key: &str,
        field: &Json,
        path: &str,
    ) -> bool {
        if !matches!(
            key,
            "comparisons"
                | "instances"
                | "excluded"
                | "ii_stated"
                | "ii_reconstructed"
                | "by_state"
        ) {
            return false;
        }
        let Some(entries) = ledger.get("entries").and_then(Json::as_array) else {
            return false;
        };
        let (mut states, mut excluded, mut ii_stated, mut ii_reconstructed) =
            ([0_u64; 5], 0_u64, 0_u64, 0_u64);
        for entry in entries {
            match entry.get("state") {
                Some(Json::String(s)) => {
                    let idx = match s.as_str() {
                        "i" => 0,
                        "ii" => {
                            match entry.get("explanation").and_then(Json::as_str) {
                                Some("stated") => ii_stated += 1,
                                Some("reconstructed") => ii_reconstructed += 1,
                                _ => return false,
                            }
                            1
                        }
                        "iii" => 2,
                        "iv" => 3,
                        "v" => 4,
                        _ => return false,
                    };
                    states[idx] += 1;
                }
                Some(Json::Null) => excluded += 1,
                _ => return false,
            }
        }
        if key == "by_state" {
            let Json::Object(map) = field else {
                return false;
            };
            let labels = ["i", "ii", "iii", "iv", "v"];
            if map.len() != labels.len() {
                return false;
            }
            let mut got = [0_u64; 5];
            for (slot, label) in got.iter_mut().zip(labels) {
                let Some(v) = field.get(label).and_then(canonical_u64_num) else {
                    return false;
                };
                *slot = v;
            }
            for ((label, actual), want) in labels.into_iter().zip(got).zip(states) {
                if actual != want {
                    self.flag(&format!("{path}.{label}"), "count_mismatch", "");
                }
            }
            return true;
        }
        let Some(got) = canonical_u64_num(field) else {
            return false;
        };
        let want = match key {
            "comparisons" => entries.len() as u64,
            "instances" => states.iter().sum(),
            "excluded" => excluded,
            "ii_stated" => ii_stated,
            "ii_reconstructed" => ii_reconstructed,
            _ => return false,
        };
        if got != want {
            self.flag(path, "count_mismatch", "");
        }
        true
    }

    /// Strict closed-list non-figure metadata checks for `doctor` and `robot-docs` envelopes
    /// (`bd-sjrh.2` / `BD-329.S2`). Any unlisted numeric key (e.g. injected `"rogue": 1637`)
    /// returns `false` and is flagged as `uncited_number` at its exact JSON path.
    fn check_diagnostic_envelope_field(
        &mut self,
        parent: &Json,
        parent_path: &str,
        key: &str,
        field: &Json,
        next: &str,
    ) -> bool {
        match self.verb {
            Some("doctor") => {
                if key == "actual_loc"
                    && parent_path
                        .strip_prefix("$.payload.budgets.crate_loc[")
                        .and_then(|s| s.strip_suffix(']'))
                        .is_some_and(is_canonical_index)
                {
                    return canonical_u64_num(field).is_some();
                }
                if next == "$.payload.findings_count" {
                    let Some(got) = canonical_u64_num(field) else {
                        return false;
                    };
                    let Some(arr) = self.root.get("findings").and_then(Json::as_array) else {
                        self.flag(next, "count_mismatch", "");
                        return true;
                    };
                    if got != arr.len() as u64 {
                        self.flag(next, "count_mismatch", "");
                    }
                    return true;
                }
                if matches!(
                    next,
                    "$.payload.units_count"
                        | "$.payload.crs_count"
                        | "$.payload.refusals_count"
                        | "$.payload.verbs_count"
                        | "$.payload.budgets.crates_checked"
                        | "$.payload.budgets.total_actual_loc"
                        | "$.payload.forecasts.manifests"
                        | "$.payload.lifts.entries"
                        | "$.payload.pins.foundations"
                        | "$.payload.forecasts.rules_files"
                        | "$.payload.forecasts.tsr_proofs"
                        | "$.payload.forecasts.records"
                ) {
                    return canonical_u64_num(field).is_some();
                }
                if let Some(idx) = parent_path
                    .strip_prefix("$.payload.issuers[")
                    .and_then(|s| s.strip_suffix(']'))
                    && is_canonical_index(idx)
                    && matches!(
                        key,
                        "sources_registered" | "sources_present" | "sources_verified"
                    )
                {
                    let Some(got) = canonical_u64_num(field) else {
                        return false;
                    };
                    let want = match parent.get("sources").and_then(Json::as_array) {
                        Some(rows) => match key {
                            "sources_registered" => rows.len() as u64,
                            "sources_present" => rows
                                .iter()
                                .filter(|r| r.get("present") == Some(&Json::Bool(true)))
                                .count() as u64,
                            "sources_verified" => rows
                                .iter()
                                .filter(|r| {
                                    r.get("present") == Some(&Json::Bool(true))
                                        && r.get("bytes_ok") == Some(&Json::Bool(true))
                                        && r.get("digest_ok") == Some(&Json::Bool(true))
                                })
                                .count() as u64,
                            _ => return false,
                        },
                        None => 0,
                    };
                    if got != want {
                        self.flag(next, "count_mismatch", "");
                    }
                    return true;
                }
                false
            }
            Some("robot-docs") => {
                if let Some(idx) = parent_path
                    .strip_prefix("$.payload.refusals[")
                    .and_then(|s| s.strip_suffix(']'))
                    && is_canonical_index(idx)
                    && key == "exit_code"
                {
                    match canonical_u64_num(field) {
                        Some(code) if (1..=9).contains(&code) => return true,
                        _ => {
                            self.flag(next, "invalid_metadata_value", "");
                            return true;
                        }
                    }
                }
                if matches!(
                    next,
                    "$.payload.forecast_spatial_monitor.limits.bytes"
                        | "$.payload.forecast_spatial_monitor.limits.observations"
                        | "$.payload.recon_hindcast.limits.bytes"
                        | "$.payload.recon_hindcast.limits.observations"
                        | "$.payload.recon_hindcast.limits.origins"
                        | "$.payload.recon_hindcast.limits.parameters"
                ) {
                    match canonical_u64_num(field) {
                        Some(n) if n >= 1 => return true,
                        _ => {
                            self.flag(next, "invalid_metadata_value", "");
                            return true;
                        }
                    }
                }
                false
            }
            _ => false,
        }
    }

    /// Strict structural metadata validation for `source_cutoffs` (`fmine.source-cutoffs.v1`)
    /// inside an `assure public` envelope (`bd-sjrh.2`). Economic/physical cutoff quantities are
    /// serialized as exact rational strings; only document/page/solver-iteration metadata are numbers.
    fn check_source_cutoffs_field(
        &mut self,
        parent: &Json,
        parent_path: &str,
        key: &str,
        field: &Json,
        next: &str,
    ) -> bool {
        let Some(sc) = self.root.get("source_cutoffs") else {
            return false;
        };
        if sc.get("schema").and_then(Json::as_str) != Some("fmine.source-cutoffs.v1") {
            return false;
        }
        let rel = parent_path
            .strip_prefix("$.payload.source_cutoffs.")
            .or_else(|| parent_path.strip_prefix("$.source_cutoffs."));
        let Some(rel) = rel else {
            return false;
        };
        let Some(after_rows) = rel.strip_prefix("rows[") else {
            return false;
        };
        let Some((row_idx, tail)) = after_rows.split_once(']') else {
            return false;
        };
        if !is_canonical_index(row_idx) {
            return false;
        }
        let Ok(row_i) = row_idx.parse::<usize>() else {
            return false;
        };
        let Some(row_obj) = sc
            .get("rows")
            .and_then(Json::as_array)
            .and_then(|arr| arr.get(row_i))
        else {
            return false;
        };
        if let Some(doc_idx) = tail
            .strip_prefix(".documents[")
            .and_then(|s| s.strip_suffix(']'))
            && is_canonical_index(doc_idx)
        {
            let has_doc = non_empty_str(parent, "file")
                && parent
                    .get("sha256")
                    .and_then(Json::as_str)
                    .is_some_and(is_hex64);
            return has_doc
                && match key {
                    "pages" => canonical_u64_num(field).is_some_and(|p| p >= 1),
                    "bytes" => canonical_u64_num(field).is_some(),
                    _ => false,
                };
        }
        if let Some(ev_idx) = tail
            .strip_prefix(".evidence[")
            .and_then(|s| s.strip_suffix(']'))
            && is_canonical_index(ev_idx)
            && key == "page"
        {
            let Some(page) = canonical_u64_num(field).filter(|&p| p >= 1) else {
                return false;
            };
            let (Some(doc_name), Some(sha), Some(locator)) = (
                parent.get("doc").and_then(Json::as_str),
                parent.get("sha256").and_then(Json::as_str),
                parent.get("locator").and_then(Json::as_str),
            ) else {
                return false;
            };
            let Some(doc_entry) =
                row_obj
                    .get("documents")
                    .and_then(Json::as_array)
                    .and_then(|docs| {
                        docs.iter()
                            .find(|d| d.get("file").and_then(Json::as_str) == Some(doc_name))
                    })
            else {
                return false;
            };
            let max_pages = doc_entry
                .get("pages")
                .and_then(canonical_u64_num)
                .unwrap_or(0);
            let doc_sha = doc_entry
                .get("sha256")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if !sha.eq_ignore_ascii_case(doc_sha) {
                self.flag(
                    &format!("{}.sha256", next.trim_end_matches(".page")),
                    "source_digest_mismatch",
                    doc_name,
                );
            }
            let prefix = format!("{doc_name}:p{page}:");
            if page > max_pages || !locator.starts_with(&prefix) {
                self.flag(next, "invalid_source_locator", locator);
            }
            return true;
        }
        if let Some(after_ev) = tail.strip_prefix(".evidence[")
            && let Some((ev_idx_s, ev_tail)) = after_ev.split_once(']')
            && is_canonical_index(ev_idx_s)
            && key == "scale"
            && let Some(slot) = ev_tail.strip_prefix(".admitted_value.")
            && matches!(slot, "value" | "lo" | "hi" | "upper" | "lower")
        {
            let Ok(ev_idx) = ev_idx_s.parse::<usize>() else {
                return false;
            };
            let Some(ev_obj) = row_obj
                .get("evidence")
                .and_then(Json::as_array)
                .and_then(|arr| arr.get(ev_idx))
            else {
                return false;
            };
            return self.check_admitted_decimal_scale(ev_obj, slot, parent, field, next);
        }
        if matches!(tail, ".result" | ".claims.derived.value") {
            return match key {
                "page" => {
                    non_empty_str(parent, "document")
                        && canonical_u64_num(field).is_some_and(|p| p >= 1)
                }
                "solver_iterations" => canonical_u64_num(field).is_some(),
                _ => false,
            };
        }
        false
    }

    pub(super) fn check_admitted_decimal_scale(
        &mut self,
        source_obj: &Json,
        slot: &str,
        decimal_obj: &Json,
        field: &Json,
        path: &str,
    ) -> bool {
        let Some(scale_u64) = canonical_u64_num(field).filter(|&s| s <= 18) else {
            return false;
        };
        let Ok(scale) = u32::try_from(scale_u64) else {
            return false;
        };
        let Some(mantissa_s) = decimal_obj.get("mantissa").and_then(Json::as_str) else {
            return false;
        };
        let Ok(mantissa) = mantissa_s.parse::<i128>() else {
            return false;
        };
        let Some(token) = source_obj.get("token").and_then(Json::as_str) else {
            return false;
        };
        if slot == "value" {
            match summaries::parse_decimal_exact(token) {
                Some((tm, ts)) if summaries::decimals_equal(tm, ts, mantissa, scale) => {}
                _ => self.flag(path, "invalid_cited_value", token),
            }
        }
        true
    }
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn is_canonical_index(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'))
}

pub(super) fn canonical_u64_num(value: &Json) -> Option<u64> {
    let Json::Number(s) = value else {
        return None;
    };
    is_canonical_index(s).then(|| s.parse::<u64>().ok())?
}

pub(super) fn non_empty_str(object: &Json, key: &str) -> bool {
    object
        .get(key)
        .and_then(Json::as_str)
        .is_some_and(|s| !s.is_empty())
}

fn is_disclosure_scope_path(path: &str) -> bool {
    let Some(prefix) = path.strip_suffix("].scope") else {
        return false;
    };
    let Some((head, idx)) = prefix.rsplit_once('[') else {
        return false;
    };
    is_canonical_index(idx)
        && (head.ends_with(".disclosures") || head.ends_with(".verified_scopes"))
}

fn is_sources_row_reconciliation(path: &str, object: &Json, fields: &[(String, Json)]) -> bool {
    let rel = path
        .strip_prefix("$.payload.")
        .or_else(|| path.strip_prefix("$."))
        .unwrap_or_default();
    let Some(idx) = rel
        .strip_prefix("sources[")
        .and_then(|s| s.strip_suffix("].filed_reconciliation"))
    else {
        return false;
    };
    is_canonical_index(idx)
        && fields.len() == 4
        && non_empty_str(object, "pdf_url")
        && object
            .get("pdf_sha256")
            .and_then(Json::as_str)
            .is_some_and(valid_digest)
        && (matches!(object.get("accession"), Some(Json::Null))
            || non_empty_str(object, "accession"))
        && object
            .get("page")
            .and_then(canonical_u64_num)
            .is_some_and(|page| page > 0)
}

fn is_waterfall_bar_citation(object: &Json) -> bool {
    object
        .get("rule")
        .and_then(Json::as_str)
        .is_some_and(|rule| WATERFALL_RULES[..WATERFALL_BAR_RULES_LEN].contains(&rule))
        && object
            .get("rules_version")
            .and_then(Json::as_str)
            .is_some_and(|version| WATERFALL_RULES_VERSIONS.contains(&version))
}

fn le_num(a: &str, b: &str) -> bool {
    if let (Ok(x), Ok(y)) = (ExactQty::from_decimal_str(a), ExactQty::from_decimal_str(b))
        && let Ok(ord) = x.checked_cmp(y)
    {
        return ord != std::cmp::Ordering::Greater;
    }
    matches!((a.parse::<f64>(), b.parse::<f64>()), (Ok(x), Ok(y)) if x.is_finite() && y.is_finite() && x <= y)
}

fn valid_interval(point: Option<&Json>, value: &Json) -> bool {
    let (Some(Json::Number(v)), Some([Json::Number(lo), Json::Number(hi)])) =
        (point, value.as_array())
    else {
        return false;
    };
    le_num(lo, v) && le_num(v, hi)
}

fn scoped_count(count: &Json, rule: &str, selector: &str) -> Option<u64> {
    if count.get("rule")?.as_str()? != rule
        || count.get("of")?.as_str()? != selector
        || count.get("rules_version")?.as_str()? != RULES_VERSION
    {
        return None;
    }
    count.get("v")?.u64()
}

pub(super) fn valid_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn contains_unexplained_digit(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '-')
        .any(|token| {
            let evidence = token.strip_prefix('E');
            let review = token.strip_prefix("R7-C");
            let allowed = evidence.or(review).is_some_and(|digits| {
                digits.len() == 3 && digits.bytes().all(|b| b.is_ascii_digit())
            });
            !allowed && token.chars().any(char::is_numeric)
        })
}

include!("../../../xtask/testdata/public_citation_output_unit_tests.rs");
