//! DESIGN (BD-331.S7): narrowly admit checked PDF ledger metadata to the emitted citation audit.
//! Arithmetic stays in the typed exact report. Unknown numeric siblings still reach `Audit::walk`.

use std::collections::{BTreeMap, BTreeSet};

use fmine_io::omf::json::Json;
use fmine_registry::sources::is_date;
use fmine_registry::transcriptions::{Decimal, Locator, Token, parse_token_for_unit};

use super::{
    CitationFinding, canonical_u64_num, child_path, contains_unexplained_digit, finding,
    is_canonical_index, non_empty_str, valid_digest,
};

const STATES: [&str; 5] = ["i", "ii", "iii", "iv", "v"];

#[derive(Default)]
pub(super) struct Checked {
    pub(super) numbers: BTreeSet<String>,
    pub(super) state_maps: BTreeSet<String>,
    pub(super) reasons: BTreeSet<String>,
}

struct Check<'a> {
    checked: Checked,
    findings: Vec<CitationFinding>,
    documents: BTreeMap<&'a str, &'a Json>,
    missing_readings: BTreeSet<String>,
    locators: BTreeSet<String>,
    reasons: Vec<(String, &'a str)>,
}

pub(super) fn check(root: &Json, path: &str) -> (Checked, Vec<CitationFinding>) {
    let Some(wrapper) = root.get("pdf_tables") else {
        return (Checked::default(), Vec::new());
    };
    let base = format!("{path}.pdf_tables");
    let Some(ledger) = wrapper.get("ledger").filter(|ledger| {
        wrapper.get("schema").and_then(Json::as_str) == Some("fmine.registered-pdf-ledger.v1")
            && ledger.get("schema").and_then(Json::as_str) == Some("fmine.pdf-table-ledger.v1")
            && ledger.get("gate_eligible").and_then(Json::as_bool) == Some(false)
            && non_empty_str(wrapper, "registry")
            && non_empty_str(ledger, "issuer")
            && [
                "definitions_sha256",
                "transcriptions_sha256",
                "workbook_state_root",
                "digest",
            ]
            .iter()
            .all(|key| {
                wrapper
                    .get(key)
                    .and_then(Json::as_str)
                    .is_some_and(valid_digest)
            })
    }) else {
        return (
            Checked::default(),
            vec![finding(&base, "invalid_pdf_tables", "")],
        );
    };
    let mut audit = Check {
        checked: Checked::default(),
        findings: Vec::new(),
        documents: BTreeMap::new(),
        missing_readings: BTreeSet::new(),
        locators: BTreeSet::new(),
        reasons: Vec::new(),
    };
    let base = format!("{base}.ledger");
    if let Some(documents) = ledger.get("documents").and_then(Json::as_array) {
        for (i, document) in documents.iter().enumerate() {
            let file = document
                .get("file")
                .and_then(Json::as_str)
                .unwrap_or_default();
            if !valid_document(document)
                || !non_empty_str(document, "dir")
                || audit.documents.insert(file, document).is_some()
            {
                audit.flag(
                    &format!("{base}.documents[{i}]"),
                    "invalid_source_metadata",
                    file,
                );
            }
        }
    } else {
        audit.flag(&format!("{base}.documents"), "invalid_sources", "");
    }
    audit.counts(ledger, &base);
    audit.walk(ledger, &base);
    for (path, text) in &audit.reasons {
        if audit.missing_readings.contains(*text)
            || audit.locators.iter().any(|locator| {
                text.strip_prefix(&format!("{locator}: "))
                    .is_some_and(|tail| !contains_unexplained_digit(tail))
            })
        {
            audit.checked.reasons.insert(path.clone());
        }
    }
    (audit.checked, audit.findings)
}

fn valid_document(doc: &Json) -> bool {
    ["file", "kind", "url", "url_basis", "published_at_basis"]
        .iter()
        .all(|key| non_empty_str(doc, key))
        && doc
            .get("published_at")
            .and_then(Json::as_str)
            .is_some_and(is_date)
        && doc
            .get("sha256")
            .and_then(Json::as_str)
            .is_some_and(valid_digest)
        && ["pages", "bytes"].iter().all(|key| {
            doc.get(key)
                .and_then(canonical_u64_num)
                .is_some_and(|n| n > 0)
        })
}

fn array_row(path: &str, name: &str) -> bool {
    path.strip_suffix(']')
        .and_then(|path| path.rsplit_once('['))
        .is_some_and(|(head, index)| head.ends_with(name) && is_canonical_index(index))
}

impl<'a> Check<'a> {
    fn flag(&mut self, path: &str, kind: &'static str, at: &str) {
        self.findings.push(finding(path, kind, at));
    }

    fn counts(&mut self, ledger: &Json, path: &str) {
        let mut counts = BTreeMap::<(&str, &str), u64>::new();
        let mut instances = BTreeSet::new();
        let mut families = BTreeSet::new();
        let Some(rows) = ledger.get("instances").and_then(Json::as_array) else {
            self.flag(path, "invalid_pdf_instances", "");
            return;
        };
        for (i, row) in rows.iter().enumerate() {
            let s = |key| row.get(key).and_then(Json::as_str).unwrap_or_default();
            let (id, doc, family, state) = (s("id"), s("doc"), s("family"), s("state"));
            if id.is_empty()
                || family.is_empty()
                || !STATES.contains(&state)
                || !self.documents.contains_key(doc)
                || !instances.insert((doc, id))
            {
                self.flag(
                    &format!("{path}.instances[{i}]"),
                    "invalid_pdf_instance",
                    id,
                );
                continue;
            }
            families.insert(family);
            *counts.entry((family, state)).or_default() += 1;
        }
        let totals = STATES.map(|state| {
            counts
                .iter()
                .filter(|((_, s), _)| *s == state)
                .map(|(_, n)| n)
                .sum()
        });
        self.count_map(ledger.get("counts"), &format!("{path}.counts"), totals);
        let Some(groups) = ledger.get("by_family").and_then(Json::as_array) else {
            self.flag(&format!("{path}.by_family"), "count_mismatch", "");
            return;
        };
        let mut seen = BTreeSet::new();
        for (i, group) in groups.iter().enumerate() {
            let family = group
                .get("family")
                .and_then(Json::as_str)
                .unwrap_or_default();
            let base = format!("{path}.by_family[{i}]");
            if !families.contains(family) || !seen.insert(family) {
                self.flag(&base, "count_mismatch", family);
            }
            let expected = STATES.map(|state| counts.get(&(family, state)).copied().unwrap_or(0));
            self.count_map(group.get("counts"), &format!("{base}.counts"), expected);
        }
        if seen != families {
            self.flag(&format!("{path}.by_family"), "count_mismatch", "");
        }
    }

    fn count_map(&mut self, value: Option<&Json>, path: &str, expected: [u64; 5]) {
        self.checked.state_maps.insert(path.to_owned());
        for (state, expected) in STATES.into_iter().zip(expected) {
            let next = format!("{path}.{state}");
            if value.and_then(|v| v.get(state)).and_then(canonical_u64_num) == Some(expected) {
                self.checked.numbers.insert(next);
            } else {
                self.flag(&next, "count_mismatch", "");
            }
        }
    }

    fn walk(&mut self, value: &'a Json, path: &str) {
        match value {
            Json::Array(values) => {
                for (i, row) in values.iter().enumerate() {
                    self.walk(row, &format!("{path}[{i}]"));
                }
            }
            Json::Object(fields) => {
                if value.get("file").is_some() && value.get("pages").is_some() {
                    self.document(value, path);
                }
                if value.get("locator").is_some() && value.get("admitted_value").is_some() {
                    self.reading(value, path);
                }
                if array_row(path, ".definitions") {
                    self.definition(value, path);
                }
                if (path.ends_with(".economic_key") || path.ends_with(".declaration"))
                    && ["subject", "item", "metal", "unit", "ownership", "support"]
                        .iter()
                        .all(|key| non_empty_str(value, key))
                    && value
                        .get("reserve_year")
                        .and_then(canonical_u64_num)
                        .is_some_and(|year| (1..=9999).contains(&year))
                {
                    self.checked.numbers.insert(format!("{path}.reserve_year"));
                    if let (Some(quantity), Some(period)) = (
                        value.get("quantity").and_then(Json::as_str),
                        value.get("period").and_then(Json::as_str),
                    ) {
                        self.missing(quantity, period);
                    }
                    if let Some(period) = value.get("deck_period").and_then(Json::as_str) {
                        for key in ["gold_price_quantity", "copper_price_quantity"] {
                            if let Some(quantity) = value.get(key).and_then(Json::as_str) {
                                self.missing(quantity, period);
                            }
                        }
                    }
                }
                for (key, field) in fields {
                    let next = child_path(path, key);
                    if key == "reason"
                        && let Some(text) = field.as_str()
                    {
                        self.reasons.push((next.clone(), text));
                    }
                    self.walk(field, &next);
                }
            }
            _ => {}
        }
    }

    fn document(&mut self, value: &Json, path: &str) {
        let name = value.get("file").and_then(Json::as_str).unwrap_or_default();
        let matches = self.documents.get(name).is_some_and(|registered| {
            valid_document(value)
                && [
                    "sha256",
                    "kind",
                    "published_at",
                    "published_at_basis",
                    "pages",
                    "bytes",
                    "url",
                    "url_basis",
                ]
                .iter()
                .all(|key| value.get(key) == registered.get(key))
                && value
                    .get("dir")
                    .is_none_or(|dir| Some(dir) == registered.get("dir"))
        });
        if matches {
            for key in ["pages", "bytes"] {
                self.checked.numbers.insert(format!("{path}.{key}"));
            }
        } else {
            self.flag(path, "invalid_source_metadata", name);
        }
    }

    fn reading(&mut self, value: &Json, path: &str) {
        let s = |key| value.get(key).and_then(Json::as_str).unwrap_or_default();
        let page = value.get("page").and_then(canonical_u64_num).unwrap_or(0);
        let locator = Locator {
            doc: s("doc").into(),
            page,
            table: s("table").into(),
            row: s("row").into(),
            col: s("col").into(),
        };
        let source_ok = self.documents.get(s("doc")).is_some_and(|doc| {
            doc.get("sha256").and_then(Json::as_str) == Some(s("sha256"))
                && doc
                    .get("pages")
                    .and_then(canonical_u64_num)
                    .is_some_and(|max| page > 0 && page <= max)
        }) && locator.to_string() == s("locator")
            && ["table", "row", "col", "quantity", "unit", "basis", "period"]
                .iter()
                .all(|key| non_empty_str(value, key))
            && value
                .get("readers")
                .and_then(Json::as_array)
                .is_some_and(|readers| {
                    let unique: BTreeSet<_> = readers.iter().filter_map(Json::as_str).collect();
                    unique.len() >= 2
                        && unique.len() == readers.len()
                        && unique.iter().all(|reader| !reader.is_empty())
                });
        if !source_ok {
            self.flag(path, "invalid_source_locator", s("locator"));
            return;
        }
        self.checked.numbers.insert(format!("{path}.page"));
        self.locators.insert(s("locator").to_owned());
        let Ok(token) = parse_token_for_unit(s("token"), s("unit")) else {
            self.flag(path, "invalid_cited_value", s("locator"));
            return;
        };
        let (kind, decimals) = match token {
            Token::Point(d) => ("point", vec![("value", d)]),
            Token::Range(lo, hi) => ("range", vec![("lo", lo), ("hi", hi)]),
            Token::AtMost(d) => ("at_most", vec![("upper", d)]),
            Token::AtLeast(d) => ("at_least", vec![("lower", d)]),
        };
        let Some(admitted) = value.get("admitted_value") else {
            self.flag(path, "invalid_cited_value", s("locator"));
            return;
        };
        if admitted.get("kind").and_then(Json::as_str) != Some(kind) {
            self.flag(path, "invalid_cited_value", s("locator"));
            return;
        }
        for (slot, Decimal { mantissa, scale }) in decimals {
            let decimal = admitted.get(slot);
            let next = format!("{path}.admitted_value.{slot}.scale");
            if decimal
                .and_then(|v| v.get("mantissa"))
                .and_then(Json::as_str)
                == Some(mantissa.to_string().as_str())
                && decimal
                    .and_then(|v| v.get("scale"))
                    .and_then(canonical_u64_num)
                    == Some(u64::from(scale))
            {
                self.checked.numbers.insert(next);
            } else {
                self.flag(&next, "invalid_cited_value", s("locator"));
            }
        }
    }

    fn missing(&mut self, quantity: &str, period: &str) {
        self.missing_readings.extend([
            format!("no agreed reading for quantity {quantity} in {period}"),
            format!("quantity {quantity} in {period} has multiple candidate readings"),
        ]);
    }

    fn definition(&mut self, value: &Json, path: &str) {
        if ![
            "id",
            "doc",
            "family",
            "kind",
            "total",
            "total_period",
            "unit",
            "basis",
        ]
        .iter()
        .all(|key| non_empty_str(value, key))
        {
            return;
        }
        if let (Some(total), Some(period)) = (
            value.get("total").and_then(Json::as_str),
            value.get("total_period").and_then(Json::as_str),
        ) {
            self.missing(total, period);
        }
        if let Some(terms) = value.get("terms").and_then(Json::as_array) {
            for (i, term) in terms.iter().enumerate() {
                if let (Some(quantity), Some(period)) = (
                    term.get("quantity").and_then(Json::as_str),
                    term.get("period").and_then(Json::as_str),
                ) {
                    self.missing(quantity, period);
                    if matches!(term.get("sign"), Some(Json::Number(sign)) if sign == "1" || sign == "-1")
                        && non_empty_str(term, "role")
                    {
                        self.checked
                            .numbers
                            .insert(format!("{path}.terms[{i}].sign"));
                    }
                }
            }
        }
        let kind = value.get("kind").and_then(Json::as_str).unwrap_or_default();
        let expected = match kind {
            "reserve_replacement" => Some(("replacement", 100)),
            "gold_cost_per_sold_oz" => Some(("cost_rate", 1000)),
            "copper_cost_per_sold_lb" => Some(("cost_rate", 1)),
            _ => None,
        };
        if let Some((key, factor)) = expected
            && value
                .get(key)
                .and_then(|v| v.get("factor"))
                .and_then(canonical_u64_num)
                == Some(factor)
        {
            self.checked.numbers.insert(format!("{path}.{key}.factor"));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use fmine_registry::metrics::MetricRegistry;
    use fmine_registry::sources::DocumentRow;
    use fmine_registry::table_identities::{
        IdentityKind, ReserveDeclaration, TableIdentity, TableIdentityRegistry, Term, TermRole,
    };
    use fmine_registry::transcriptions::{Accepted, parse_token};

    use super::*;
    use crate::pdf_tables::PdfTables;

    fn fixture(missing: bool, wrong_basis: bool) -> String {
        let document = DocumentRow {
            file: "invented-2030.pdf".into(),
            dir: "synthetic".into(),
            kind: "mda".into(),
            url: "https://example.test/invented-2030.pdf".into(),
            url_basis: "invented".into(),
            published_at: "2031-02-01".into(),
            published_at_basis: "invented fixture".into(),
            pages: 2,
            bytes: 100,
            sha256: "a".repeat(64),
        };
        let basis = "gold;full;contained";
        let registry = TableIdentityRegistry {
            issuer: "synthetic".into(),
            identities: vec![TableIdentity {
                id: "sum".into(),
                doc: document.file.clone(),
                family: "invented_sum".into(),
                kind: IdentityKind::Sum,
                opening_from: None,
                total: "total".into(),
                total_period: "2030FY".into(),
                unit: "moz".into(),
                basis: basis.into(),
                construction: "rounded_once".into(),
                convention: "closed".into(),
                replacement: None,
                terms: ["part_a", "part_b"]
                    .into_iter()
                    .map(|quantity| Term {
                        quantity: quantity.into(),
                        period: "2030FY".into(),
                        sign: 1,
                        role: TermRole::Member,
                    })
                    .collect(),
            }],
            reserve_rows: vec![ReserveDeclaration {
                id: "reserve".into(),
                doc: document.file.clone(),
                quantity: "total".into(),
                subject: "invented_issuer".into(),
                item: "net_change".into(),
                reserve_year: 2030,
                period: "2030FY".into(),
                metal: "gold".into(),
                unit: "moz".into(),
                ownership: "full".into(),
                support: "contained".into(),
                convention: "closed".into(),
                deck: "unstated".into(),
                deck_period: None,
                deck_basis: None,
                gold_price_quantity: None,
                copper_price_quantity: None,
            }],
            geo_checks: Vec::new(),
            cutoffs: Vec::new(),
        };
        let readings: Vec<_> = [("total", "3.6"), ("part_a", "1.7"), ("part_b", "1.9")]
            .into_iter()
            .filter(|(quantity, _)| !missing || *quantity != "part_b")
            .map(|(quantity, token)| Accepted {
                locator: Locator {
                    doc: document.file.clone(),
                    page: 1,
                    table: "Invented table".into(),
                    row: quantity.into(),
                    col: "2030FY".into(),
                },
                doc_sha256: document.sha256.clone(),
                token: token.into(),
                value: parse_token(token).unwrap(),
                quantity: quantity.into(),
                unit: "moz".into(),
                basis: if wrong_basis && quantity == "part_b" {
                    "different"
                } else {
                    basis
                }
                .into(),
                period: "2030FY".into(),
                readers: vec!["reader_a".into(), "reader_b".into()],
            })
            .collect();
        let report = PdfTables::assess(
            &registry,
            &readings,
            &[document],
            &MetricRegistry::default(),
        );
        let digest = "b".repeat(64);
        format!(
            "{{\"pdf_tables\":{{\"schema\":\"fmine.registered-pdf-ledger.v1\",\"registry\":\"invented.toml\",\"definitions_sha256\":\"{digest}\",\"transcriptions_sha256\":\"{digest}\",\"workbook_state_root\":\"{digest}\",\"pending_readings\":[],\"ledger\":{},\"digest\":\"{digest}\"}}}}",
            report.to_json(),
        )
    }

    #[test]
    fn typed_pdf_reports_and_source_scoped_refusals_are_citable() {
        for (missing, wrong_basis) in [(false, false), (true, false), (false, true)] {
            let json = fixture(missing, wrong_basis);
            assert!(
                super::super::uncited(&json).is_empty(),
                "{:?}",
                super::super::uncited(&json)
            );
            let envelope = format!("{{\"schema_version\":\"fmine.env.v1\",\"payload\":{json}}}");
            assert!(super::super::uncited(&envelope).is_empty());
        }
    }

    #[test]
    fn every_pdf_state_count_and_family_population_is_recomputed() {
        let json = fixture(false, false);
        for (state, before) in [("i", 1), ("ii", 0), ("iii", 0), ("iv", 0), ("v", 0)] {
            let old = format!("\"{state}\":{before}");
            let changed = format!("\"{state}\":{}", before + 1);
            let total = json.replacen(&old, &changed, 1);
            assert!(
                super::super::uncited(&total)
                    .iter()
                    .any(|f| f.kind == "count_mismatch")
            );
            let second = json.match_indices(&old).nth(1).unwrap().0;
            let family = format!(
                "{}{}",
                &json[..second],
                json[second..].replacen(&old, &changed, 1)
            );
            assert!(
                super::super::uncited(&family)
                    .iter()
                    .any(|f| f.kind == "count_mismatch")
            );
        }
        let family = json.replacen(
            "\"by_family\":[{\"family\":\"invented_sum\"",
            "\"by_family\":[{\"family\":\"unknown\"",
            1,
        );
        assert!(
            super::super::uncited(&family)
                .iter()
                .any(|f| f.kind == "count_mismatch")
        );
    }

    #[test]
    fn pdf_source_metadata_is_checked_and_extra_numeric_leaves_still_fail() {
        let json = fixture(false, false);
        for (from, to) in [
            ("\"page\":1", "\"page\":3"),
            ("\"scale\":1", "\"scale\":2"),
            ("\"token\":\"3.6\"", "\"token\":\"4.6\""),
            ("\"bytes\":100", "\"bytes\":999"),
            ("\"scope\":", "\"unexpected_number\":99,\"scope\":"),
            ("\"page\":1", "\"page\":1,\"unexpected_number\":99"),
            ("\"v\":0}", "\"v\":0,\"unexpected_number\":99}"),
            ("\"reason\":\"\"", "\"reason\":\"produced 99 tonnes\""),
            ("fmine.registered-pdf-ledger.v1", "unknown.pdf.schema"),
        ] {
            assert!(json.contains(from), "mutation target {from}");
            let changed = json.replacen(from, to, 1);
            assert!(
                !super::super::uncited(&changed).is_empty(),
                "mutation {from} -> {to}"
            );
        }
        let hash = format!("\"sha256\":\"{}\"", "a".repeat(64));
        let changed = json.replacen(&hash, &format!("\"sha256\":\"{}\"", "c".repeat(64)), 1);
        assert!(!super::super::uncited(&changed).is_empty());
        let outside = format!("{{\"page\":1,{}", &json[1..]);
        assert!(
            super::super::uncited(&outside)
                .iter()
                .any(|f| f.path == "$.page" && f.kind == "uncited_number")
        );
    }
}
