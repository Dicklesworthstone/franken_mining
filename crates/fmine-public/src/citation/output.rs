//! DESIGN (BD-329.S2): audit citations in emitted JSON independently of typed report construction.
//! This checks payload structure and internal references, not source authenticity or derived arithmetic.

use std::collections::BTreeMap;

use fmine_io::omf::json::{self, Json};
use fmine_io::xlsx::parse_a1_ref;
use fmine_registry::transcriptions::Locator;

use super::{CitationFinding, INSTANCE_COUNT, RULES, RULES_VERSION};
use crate::aisc::IdentityFamily;
use crate::js;

/// Bound input allocation before the depth-bounded JSON parser runs.
pub const MAX_CITATION_JSON_BYTES: usize = 32 * 1024 * 1024;

/// Find uncited numeric leaves, invalid cited-number objects and digits hidden in explanatory prose.
///
/// An fmine.env.v1 envelope is audited at its required object payload; envelope metadata is outside
/// this contract. Otherwise the input is the payload itself. Paths refer to the supplied document.
/// Extracted citations use workbook locators (file:sheet!A1) and a matching sources digest. Derived
/// citations name a registered rule, its version and nonempty source locators. ledger.instance_count
/// instead checks an exact count of instances, optionally filtered by canonical family and state.
/// A valid selector may produce zero records. No bytes outside this JSON are read or authenticated.
#[must_use]
pub fn uncited(text: &str) -> Vec<CitationFinding> {
    match parse_document(text) {
        Ok(root) => match payload(&root) {
            Ok((value, path)) => findings(value, path),
            Err(error) => vec![error],
        },
        Err(error) => vec![error],
    }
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
    let mut audit = Audit {
        root: payload,
        sources: BTreeMap::new(),
        documents: BTreeMap::new(),
        findings: Vec::new(),
    };
    audit.read_sources(path);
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
    sources: BTreeMap<&'a str, &'a str>,
    /// Escaped document names map to their digest and declared page count.
    documents: BTreeMap<String, (&'a str, u64)>,
    findings: Vec<CitationFinding>,
}

impl<'a> Audit<'a> {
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
            if let Some(pages) = row.get("pages") {
                match pages.as_str().and_then(|s| s.parse::<u64>().ok()) {
                    Some(pages) if pages > 0 => {
                        let escaped = Locator::format_citation(at, "");
                        self.documents.insert(escaped, (digest, pages));
                    }
                    _ => self.flag(&format!("{path}[{i}].pages"), "invalid_document_pages", at),
                }
            }
        }
    }

    fn walk(&mut self, value: &Json, path: &str) {
        match value {
            Json::Number(_) => self.flag(path, "uncited_number", ""),
            Json::Array(values) => {
                for (i, value) in values.iter().enumerate() {
                    self.walk(value, &format!("{path}[{i}]"));
                }
            }
            Json::Object(fields) => {
                let has_value = value.get("v").is_some();
                if has_value {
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
                    if matches!(
                        key.as_str(),
                        "reason" | "why" | "no_claim" | "rule_text" | "missing_fact"
                    ) && field.as_str().is_some_and(contains_unexplained_digit)
                    {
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
        let Some((file, address)) = at.split_once(':') else {
            self.flag(path, "invalid_source_locator", at);
            return None;
        };
        if let Some((digest, pages)) = self.documents.get(&format!("{file}:")).copied() {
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
        let valid = address.rsplit_once('!').is_some_and(|(sheet, cell)| {
            !sheet.is_empty()
                && cell
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && parse_a1_ref(cell).is_some()
        });
        if file.is_empty() || !valid {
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
        if !rule.is_some_and(|rule| RULES.contains(&rule)) {
            self.flag(&format!("{path}.rule"), "unknown_rule", "");
        }
        if object.get("rules_version").and_then(Json::as_str) != Some(RULES_VERSION) {
            self.flag(
                &format!("{path}.rules_version"),
                "unknown_rules_version",
                "",
            );
        }
        if rule == Some(INSTANCE_COUNT) {
            if object.get("in").is_some() {
                self.flag(path, "mixed_citation_modes", "");
            }
            match object
                .get("of")
                .and_then(Json::as_str)
                .and_then(|selector| self.selected_count(selector))
            {
                Some(count) if object.get("v").and_then(Json::u64) == u64::try_from(count).ok() => {
                }
                Some(_) => self.flag(&format!("{path}.v"), "count_mismatch", ""),
                None => self.flag(&format!("{path}.of"), "invalid_count_selector", ""),
            }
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

    fn selected_count(&self, selector: &str) -> Option<usize> {
        let rows = self.root.get("instances")?.as_array()?;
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
}

fn valid_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn contains_unexplained_digit(text: &str) -> bool {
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
