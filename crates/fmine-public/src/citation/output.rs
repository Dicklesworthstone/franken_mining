//! DESIGN (BD-329.S2): audit citations in emitted JSON independently of typed report construction.
//! This checks payload structure and internal references, not source authenticity or derived arithmetic.

use std::collections::BTreeMap;

use fmine_io::omf::json::{self, Json};
use fmine_io::xlsx::parse_a1_ref;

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

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_core::rand::{PhiloxStream, RngKey};

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn payload(fields: &str) -> String {
        format!("{{\"sources\":[{{\"file\":\"Synthetic.xlsx\",\"sha256\":\"{SHA}\"}}],{fields}}}")
    }

    fn extracted(value: &str) -> String {
        format!("{{\"v\":{value},\"at\":\"Synthetic.xlsx:Q1 2030!C8\",\"sha256\":\"{SHA}\"}}")
    }

    fn paths(text: &str) -> Vec<(String, &'static str)> {
        uncited(text)
            .into_iter()
            .map(|f| (f.path, f.kind))
            .collect()
    }

    #[test]
    fn extracted_and_derived_negative_exponent_values_keep_citations() {
        let text = payload(&format!(
            "\"printed\":{},\"computed\":{{\"v\":-2.5e-3,\"rule\":\"aisc.footing.residual\",\"rules_version\":\"m0-ledger/1\",\"in\":[\"Synthetic.xlsx:Q1 2030!C8\"]}},\"reason\":\"See E822 and R7-C038\",\"text\":\"é\\\"\\\\\\uD83D\\uDE80\"",
            extracted("350")
        ));
        assert_eq!(uncited(&text), []);
    }

    #[test]
    fn uncited_numbers_keep_exact_nested_and_escaped_paths() {
        assert_eq!(
            paths(
                r#"{"rogue":1637,"identity_ledger":{"exceptions":[{"amount":2}]},"a.b":[-2.5e-3]}"#
            ),
            vec![
                (
                    "$.identity_ledger.exceptions[0].amount".into(),
                    "uncited_number"
                ),
                ("$.rogue".into(), "uncited_number"),
                ("$[\"a.b\"][0]".into(), "uncited_number"),
            ]
        );
        assert_eq!(paths("12"), vec![("$".into(), "uncited_number")]);
    }

    #[test]
    fn missing_digest_unregistered_source_and_digest_mismatch_refuse() {
        for (citation, path, kind) in [
            (
                r#"{"v":1,"at":"Synthetic.xlsx:Q1 2030!C8"}"#.to_owned(),
                "$.x.sha256",
                "invalid_source_digest",
            ),
            (
                extracted("1").replace("Synthetic.xlsx:", "Unknown.xlsx:"),
                "$.x.at",
                "unregistered_source",
            ),
            (
                extracted("1").replace(SHA, &"a".repeat(64)),
                "$.x.sha256",
                "source_digest_mismatch",
            ),
            (
                extracted("1").replace("Q1 2030!C8", "not-a-cell"),
                "$.x.at",
                "invalid_source_locator",
            ),
        ] {
            assert_eq!(
                paths(&payload(&format!("\"x\":{citation}"))),
                vec![(path.into(), kind)]
            );
        }
    }

    #[test]
    fn missing_inputs_unknown_rule_version_and_mixed_modes_refuse() {
        let base = r#"{"v":1,"rule":"aisc.footing.residual","rules_version":"m0-ledger/1","in":["Synthetic.xlsx:Q1 2030!C8"]}"#;
        for (citation, path, kind) in [
            (
                base.replace(",\"in\":[\"Synthetic.xlsx:Q1 2030!C8\"]", ""),
                "$.x.in",
                "missing_derivation_inputs",
            ),
            (
                base.replace("aisc.footing.residual", "invented"),
                "$.x.rule",
                "unknown_rule",
            ),
            (
                base.replace("m0-ledger/1", "m0-ledger/999"),
                "$.x.rules_version",
                "unknown_rules_version",
            ),
            (
                base.replace("\"v\":1", "\"v\":1,\"at\":\"Synthetic.xlsx:Q1 2030!C8\""),
                "$.x",
                "mixed_citation_modes",
            ),
        ] {
            assert_eq!(
                paths(&payload(&format!("\"x\":{citation}"))),
                vec![(path.into(), kind)]
            );
        }
    }

    #[test]
    fn instance_selectors_check_exact_counts_including_zero() {
        let make = |value, selector| {
            format!(
                "{{\"instances\":[{{\"family\":\"tcc_footing\",\"state\":\"i\"}},{{\"family\":\"aisc_footing\",\"state\":\"iii\"}}],\"n\":{{\"v\":{value},\"rule\":\"ledger.instance_count\",\"rules_version\":\"m0-ledger/1\",\"of\":\"{selector}\"}}}}"
            )
        };
        for (value, selector) in [
            (2, "instances"),
            (1, "instances[state=i]"),
            (0, "instances[family=tcc_footing,state=iii]"),
        ] {
            assert_eq!(uncited(&make(value, selector)), []);
        }
        assert_eq!(
            paths(&make(2, "instances[state=i]")),
            vec![("$.n.v".into(), "count_mismatch")]
        );
        for selector in [
            "instances[]",
            "missing",
            "instances[state=imagined]",
            "instances[state=i,state=iii]",
            "instances[subject=mine]",
        ] {
            assert_eq!(
                paths(&make(0, selector)),
                vec![("$.n.of".into(), "invalid_count_selector")]
            );
        }
    }

    #[test]
    fn malformed_json_duplicate_sources_and_prose_digits_are_findings() {
        for text in [r#"{"a":01}"#, r#"{"a":1,"a":2}"#, r#"{"a":"\uD800"}"#] {
            assert_eq!(paths(text), vec![("$".into(), "malformed_json")]);
        }
        let text = format!(
            "{{\"sources\":[{{\"file\":\"f\",\"sha256\":\"{SHA}\"}},{{\"file\":\"f\",\"sha256\":\"{SHA}\"}}]}}"
        );
        assert_eq!(
            paths(&text),
            vec![("$.sources[1]".into(), "duplicate_source")]
        );
        assert_eq!(
            paths(
                r#"{"reason":"value 10","why":"E8223","missing_fact":"R7-C038x","rule_text":"E822 R7-C038","no_claim":"No assertion"}"#
            ),
            vec![
                ("$.missing_fact".into(), "number_in_prose"),
                ("$.reason".into(), "number_in_prose"),
                ("$.why".into(), "number_in_prose"),
            ]
        );
    }

    #[test]
    fn envelope_audits_payload_without_misclassifying_protocol_exit_code() {
        assert_eq!(
            paths(r#"{"schema_version":"fmine.env.v1","exit_code":0,"payload":{"rogue":1}}"#),
            vec![("$.payload.rogue".into(), "uncited_number")]
        );
        assert_eq!(
            paths(r#"{"schema_version":"fmine.env.v1","payload":null}"#),
            vec![("$.payload".into(), "invalid_envelope_payload")]
        );
        assert_eq!(
            uncited(r#"{"schema_version":"fmine.env.v1","exit_code":0,"payload":{}}"#),
            []
        );
    }

    #[test]
    fn malformed_citations_and_missing_populations_never_pass() {
        for text in [
            payload(
                "\"x\":{\"v\":\"1\",\"at\":\"Synthetic.xlsx:Q1 2030!C8\",\"sha256\":\"invalid\"}",
            ),
            payload(
                "\"x\":{\"v\":1,\"rule\":\"aisc.footing.residual\",\"rules_version\":\"m0-ledger/1\",\"in\":[]}",
            ),
            payload(
                "\"x\":{\"v\":1,\"rule\":\"aisc.footing.residual\",\"rules_version\":\"m0-ledger/1\",\"in\":[\"Unknown.xlsx:Q1 2030!C8\"]}",
            ),
            payload(
                "\"x\":{\"v\":0,\"rule\":\"ledger.instance_count\",\"rules_version\":\"m0-ledger/1\",\"of\":\"instances\"}",
            ),
            payload(
                "\"instances\":[{}],\"x\":{\"v\":0,\"rule\":\"ledger.instance_count\",\"rules_version\":\"m0-ledger/1\",\"of\":\"instances[state=i]\"}",
            ),
            r#"{"sources":{},"x":{"v":1,"at":"file:sheet!A1","sha256":"invalid"}}"#.into(),
        ] {
            assert!(!uncited(&text).is_empty(), "{text}");
        }
        let text = " ".repeat(MAX_CITATION_JSON_BYTES + 1);
        assert_eq!(paths(&text), vec![("$".into(), "input_too_large")]);
    }

    #[test]
    fn seeded_mixed_trees_find_only_injected_numeric_leaves() {
        let mut rng = PhiloxStream::new(RngKey {
            seed_root: 329,
            partition: 0,
            domain: 0,
            var_group: 0,
            realization: 0,
            brick: 0,
        });
        for _ in 0..10_000 {
            let mut values = Vec::new();
            let mut expected = Vec::new();
            for index in 0..8 {
                if rng.next_u64() & 1 == 0 {
                    values.push(extracted("-2.5e-3"));
                } else {
                    values.push(r#"{"nested":[7]}"#.into());
                    expected.push((format!("$.values[{index}].nested[0]"), "uncited_number"));
                }
            }
            assert_eq!(
                paths(&payload(&format!("\"values\":[{}]", values.join(",")))),
                expected
            );
        }
    }
}
