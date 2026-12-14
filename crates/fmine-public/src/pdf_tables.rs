//! DESIGN (BD-331.S7): a separate, source-bound population for declared PDF identities.
//! Determinism: Exact for identities and comparisons; optional cutoff evidence keeps its own class.
//!
//! Callers authenticate document bytes and reader agreement before assessment. Each identity is assessed
//! alone as well as jointly: a conflicting connected component must not accuse every member identity.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fmine_core::hash::sha256;
use fmine_metrics::reserves::{self, ReserveReport, VintageComparison};
use fmine_metrics::roll_forward::{self, SourceCell, TableReport};
use fmine_numerics::exact_feas::{BlameOutcome, Convention, Interval, Outcome, Rat};
use fmine_registry::metrics::MetricRegistry;
use fmine_registry::sources::DocumentRow;
use fmine_registry::table_identities::TableIdentityRegistry;
use fmine_registry::transcriptions::Accepted;

use crate::js;

pub const SCHEMA: &str = "fmine.pdf-table-ledger.v1";
pub const NO_CLAIM: &str = "States describe the declared arithmetic of issuer assertions, not their truth or reserve classification. Correction sets and implied intervals are conditional possibilities, never corrected issuer values. Cross-document equality is conditional on the registered family, quantity, unit, basis and period naming the same quantity; pairwise agreement does not prove joint table feasibility. No rounding convention is inferred or promoted to an explanation. Document-byte authentication and reader agreement are caller obligations; no independent census or real-source acceptance gate is asserted.";
const SCOPE: &str = "counts and by_family cover declared within-document identities only; joint findings and cross-document comparisons are separate populations from these counts and the workbook census";

/// State (ii) requires an evidenced explanation, which this input schema does not supply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Consistent,
    Discrepancy,
    Undecidable,
    Refused,
}

impl State {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Consistent => "i",
            Self::Discrepancy => "iii",
            Self::Undecidable => "iv",
            Self::Refused => "v",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Consistent => 0,
            Self::Discrepancy => 2,
            Self::Undecidable => 3,
            Self::Refused => 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfIdentity {
    pub id: String,
    pub doc: String,
    pub family: String,
    pub state: State,
    pub reason: String,
    /// Complete source readings and independently checked proof for this identity alone.
    pub assessment: TableReport,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ComparisonKey {
    pub family: String,
    pub quantity: String,
    pub unit: String,
    pub basis: String,
    pub period: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfComparison {
    pub key: ComparisonKey,
    pub left_convention: String,
    pub right_convention: String,
    pub state: State,
    pub reason: String,
    /// Locator keys resolve to source cells in `PdfTables::tables`; these are pairwise comparisons.
    pub comparison: VintageComparison,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfTables {
    pub issuer: String,
    pub documents: Vec<DocumentRow>,
    pub instances: Vec<PdfIdentity>,
    pub tables: TableReport,
    pub reserves: ReserveReport,
    pub comparisons: Vec<PdfComparison>,
}

fn classify(report: &TableReport, id: &str) -> (State, String) {
    if let Some(refused) = report
        .refused
        .iter()
        .find(|r| r.identity == id || r.identity == "registry")
    {
        return (State::Refused, refused.reason.clone());
    }
    let checks: Vec<_> = report
        .components
        .iter()
        .filter(|c| c.component.identities.iter().any(|i| i == id))
        .collect();
    let [check] = checks.as_slice() else {
        return (
            State::Refused,
            "no unique checked identity component".into(),
        );
    };
    match &check.component.outcome {
        Outcome::Feasible { .. } => (State::Consistent, String::new()),
        Outcome::Infeasible { .. } if check.certificate_digest.is_some() => (
            State::Discrepancy,
            "the declared identity has a checked conflict; no correction is selected".into(),
        ),
        Outcome::NotRefuted => (
            State::Undecidable,
            "the relaxation was not refuted; an exact feasible witness is still required".into(),
        ),
        Outcome::Indeterminate { reason } => (State::Refused, reason.clone()),
        Outcome::Infeasible { .. } => (
            State::Refused,
            "the conflict lacks a checked certificate digest".into(),
        ),
    }
}

impl PdfTables {
    /// Assess authenticated, reader-agreed inputs without reading files or choosing a true vintage.
    #[must_use]
    pub fn assess(
        registry: &TableIdentityRegistry,
        readings: &[Accepted],
        documents: &[DocumentRow],
        metrics: &MetricRegistry,
    ) -> Self {
        let tables = roll_forward::assess_with_metrics(registry, readings, documents, metrics);
        let invalid = registry.validate(documents).is_err();
        let instances = tables
            .definitions
            .iter()
            .map(|definition| {
                let assessment = if invalid {
                    tables.clone()
                } else {
                    // DESIGN (bd-0tq3). The external equality belongs to the joint solve.
                    // Keep the filing's own opening operand in its standalone arithmetic.
                    let mut local = definition.clone();
                    local.opening_from = None;
                    let single = TableIdentityRegistry {
                        issuer: registry.issuer.clone(),
                        identities: vec![local],
                        reserve_rows: Vec::new(),
                        geo_checks: Vec::new(),
                        cutoffs: Vec::new(),
                    };
                    roll_forward::assess_with_metrics(&single, readings, documents, metrics)
                };
                let (state, reason) = classify(&assessment, &definition.id);
                PdfIdentity {
                    id: definition.id.clone(),
                    doc: definition.doc.clone(),
                    family: definition.family.clone(),
                    state,
                    reason,
                    assessment,
                }
            })
            .collect();
        let selected = registry.quantities_by_document();
        let mut cited_documents: Vec<_> = documents
            .iter()
            .filter(|d| selected.contains_key(&d.file))
            .cloned()
            .collect();
        cited_documents.sort_by_key(document_json);
        let comparisons = if invalid {
            Vec::new()
        } else {
            comparisons(&tables)
        };
        Self {
            issuer: registry.issuer.clone(),
            documents: cited_documents,
            instances,
            tables,
            reserves: reserves::assess(registry, readings, documents),
            comparisons,
        }
    }

    /// Counts in state order i, ii, iii, iv, v. State ii is never manufactured from convention discovery.
    #[must_use]
    pub fn counts(&self) -> [usize; 5] {
        let mut counts = [0; 5];
        for instance in &self.instances {
            counts[instance.state.index()] += 1;
        }
        counts
    }

    fn body(&self) -> String {
        let mut by_family = BTreeMap::<&str, [usize; 5]>::new();
        for instance in &self.instances {
            by_family.entry(&instance.family).or_default()[instance.state.index()] += 1;
        }
        let families = by_family
            .iter()
            .map(|(family, counts)| {
                format!(
                    "{{\"family\":{},\"counts\":{}}}",
                    js(family),
                    counts_json(*counts),
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let instances = self.instances.iter().map(|i| format!(
            "{{\"id\":{},\"doc\":{},\"family\":{},\"state\":{},\"reason\":{},\"assessment\":{}}}",
            js(&i.id), js(&i.doc), js(&i.family), js(i.state.code()), js(&i.reason), i.assessment.to_json(),
        )).collect::<Vec<_>>().join(",");
        format!(
            "\"schema\":{},\"issuer\":{},\"gate_eligible\":false,\"scope\":{},\"documents\":[{}],\"counts\":{},\"by_family\":[{families}],\"instances\":[{instances}],\"joint_assessment\":{},\"issuer_reserves\":{},\"cross_document_checks\":[{}],\"no_claim\":{}",
            js(SCHEMA),
            js(&self.issuer),
            js(SCOPE),
            self.documents
                .iter()
                .map(document_json)
                .collect::<Vec<_>>()
                .join(","),
            counts_json(self.counts()),
            self.tables.to_json(),
            self.reserves.to_json(),
            self.comparisons
                .iter()
                .map(comparison_json)
                .collect::<Vec<_>>()
                .join(","),
            js(NO_CLAIM),
        )
    }

    #[must_use]
    pub fn digest(&self) -> String {
        sha256(format!("fmine.pdf-table-ledger/1\n{{{}}}", self.body()).as_bytes()).to_hex()
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        format!("{{{},\"digest\":{}}}", self.body(), js(&self.digest()))
    }

    #[must_use]
    pub fn to_markdown(&self) -> String {
        let mut out = format!(
            "\n## Declared PDF identity ledger\n\n{NO_CLAIM}\n\n{SCOPE}.\n\nPDF ledger digest: `{}`.\n\n| Identity / document | Family | State | Reason |\n|---|---|---|---|\n",
            self.digest(),
        );
        for i in &self.instances {
            let _ = writeln!(
                out,
                "| {} / {} | {} | ({}) | {} |",
                text(&i.id),
                text(&i.doc),
                text(&i.family),
                i.state.code(),
                text(&i.reason)
            );
        }
        for d in &self.tables.definitions {
            if let Some(prior) = &d.opening_from {
                let (state, reason) = classify(&self.tables, &format!("{}:opening", d.id));
                let _ = writeln!(
                    out,
                    "\nJoint check of the close of `{}` against the opening of `{}` returned ({}). {}",
                    text(prior),
                    text(&d.id),
                    state.code(),
                    text(&reason)
                );
            }
        }
        out.push_str("\n### Source operands\n\n| Locator | Printed token / unit / basis / period | Document SHA-256 |\n|---|---|---|\n");
        for c in &self.tables.cells {
            let r = &c.source;
            let _ = writeln!(
                out,
                "| {} | {} / {} / {} / {} | `{}` |",
                text(&r.locator.to_string()),
                text(&r.token),
                text(&r.unit),
                text(&r.basis),
                text(&r.period),
                text(&r.doc_sha256)
            );
        }
        for check in &self.tables.components {
            if let Some(digest) = &check.certificate_digest {
                let _ = writeln!(
                    out,
                    "\nJoint checked conflict for {}. Certificate: `{}`.",
                    text(&check.component.identities.join(", ")),
                    text(digest)
                );
            }
            if let Some(BlameOutcome::Blamed(blame)) = &check.blame {
                for set in &blame.corrections {
                    let implied = set
                        .implied
                        .iter()
                        .map(|(loc, range)| match range {
                            Ok(range) => format!("{}: {}", text(loc), interval_text(range)),
                            Err(error) => format!("{}: unavailable ({error:?})", text(loc)),
                        })
                        .collect::<Vec<_>>()
                        .join("; ");
                    let _ = writeln!(
                        out,
                        "\nConditional correction alternative ({:?}): {}. Implied ranges: {}.",
                        blame.label,
                        text(&set.cells.join(", ")),
                        implied
                    );
                }
            }
        }
        out.push_str("\n### Cross-document equality checks\n\n| Family / quantity / period | Left / right source | Declared conventions | State / status | Shared interval | Tie point only |\n|---|---|---|---|---|---|\n");
        for c in &self.comparisons {
            let v = &c.comparison;
            let _ = writeln!(
                out,
                "| {} / {} / {} | {} / {} | {} / {} | ({}) {}: {} | {} | {} |",
                text(&c.key.family),
                text(&c.key.quantity),
                text(&c.key.period),
                text(&v.left),
                text(&v.right),
                text(&c.left_convention),
                text(&c.right_convention),
                c.state.code(),
                v.status,
                text(&c.reason),
                v.overlap
                    .as_ref()
                    .map_or_else(|| "unavailable".into(), interval_text),
                v.tie_point_only()
            );
        }
        out.push_str(&self.reserves.to_markdown());
        out
    }
}

fn comparisons(tables: &TableReport) -> Vec<PdfComparison> {
    let mut groups = BTreeMap::<ComparisonKey, BTreeMap<&str, (&SourceCell, &str)>>::new();
    for d in &tables.definitions {
        if tables.refused.iter().any(|r| r.identity == d.id) {
            continue;
        }
        for c in tables.cells.iter().filter(|c| {
            c.source.locator.doc == d.doc
                && ((c.source.quantity == d.total && c.source.period == d.total_period)
                    || d.terms
                        .iter()
                        .any(|t| t.quantity == c.source.quantity && t.period == c.source.period))
        }) {
            let r = &c.source;
            groups
                .entry(ComparisonKey {
                    family: d.family.clone(),
                    quantity: r.quantity.clone(),
                    unit: r.unit.clone(),
                    basis: r.basis.clone(),
                    period: r.period.clone(),
                })
                .or_default()
                .insert(&r.locator.doc, (c, &d.convention));
        }
    }
    let mut comparisons = Vec::new();
    for (key, readings) in groups {
        let rows: Vec<_> = readings.into_values().collect();
        for (n, (left, left_convention)) in rows.iter().enumerate() {
            for (right, right_convention) in rows.iter().skip(n + 1) {
                comparisons.push(compare(
                    key.clone(),
                    left,
                    left_convention,
                    right,
                    right_convention,
                ));
            }
        }
    }
    comparisons
}

fn convention(name: &str) -> Option<Convention> {
    match name {
        "closed" => Some(Convention::Closed),
        "half_up" => Some(Convention::HalfUp),
        "half_down" => Some(Convention::HalfDown),
        "half_even" => Some(Convention::HalfEven),
        "truncate" => Some(Convention::Truncate),
        _ => None,
    }
}

fn compare(
    key: ComparisonKey,
    a: &SourceCell,
    ac: &str,
    b: &SourceCell,
    bc: &str,
) -> PdfComparison {
    let mut result = PdfComparison {
        key,
        left_convention: ac.into(),
        right_convention: bc.into(),
        state: State::Refused,
        reason: String::new(),
        comparison: VintageComparison {
            left: a.source.locator.to_string(),
            right: b.source.locator.to_string(),
            status: "indeterminate",
            overlap: None,
        },
    };
    if [
        &result.key.family,
        &result.key.quantity,
        &result.key.basis,
        &result.key.unit,
    ]
    .iter()
    .any(|s| {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| part.eq_ignore_ascii_case("geo"))
    }) {
        result.state = State::Undecidable;
        result.comparison.status = "price_deck_not_established";
        result.reason =
            "GEO equality requires a cited common price deck; identity keys do not establish it"
                .into();
        return result;
    }
    let overlap = (|| -> Result<Option<Interval>, String> {
        let interval = |c: &SourceCell, name| {
            let convention =
                convention(name).ok_or_else(|| "unknown declared convention".to_string())?;
            let half = c
                .cell
                .step
                .checked_div(Rat::from_integer(2))
                .map_err(|e| e.to_string())?;
            convention
                .interval(c.cell.printed, half)
                .map_err(|e| format!("{e:?}"))
        };
        let (a, b) = (interval(a, ac)?, interval(b, bc)?);
        let lower = a.lo.checked_cmp(b.lo).map_err(|e| e.to_string())?;
        let upper = a.hi.checked_cmp(b.hi).map_err(|e| e.to_string())?;
        let mut common = Interval {
            lo: if lower.is_gt() { a.lo } else { b.lo },
            hi: if upper.is_lt() { a.hi } else { b.hi },
            lo_strict: if lower.is_gt() {
                a.lo_strict
            } else {
                b.lo_strict
            },
            hi_strict: if upper.is_lt() {
                a.hi_strict
            } else {
                b.hi_strict
            },
        };
        if lower.is_eq() {
            common.lo_strict = a.lo_strict || b.lo_strict;
        }
        if upper.is_eq() {
            common.hi_strict = a.hi_strict || b.hi_strict;
        }
        let order = common
            .lo
            .checked_cmp(common.hi)
            .map_err(|e| e.to_string())?;
        Ok(
            (order.is_lt() || (order.is_eq() && !common.lo_strict && !common.hi_strict))
                .then_some(common),
        )
    })();
    match overlap {
        Ok(Some(range)) => {
            result.state = State::Consistent;
            result.comparison.status = if a.cell.printed == b.cell.printed {
                "unchanged"
            } else {
                "rounding_compatible"
            };
            result.comparison.overlap = Some(range);
        }
        Ok(None) => {
            result.state = State::Discrepancy;
            result.comparison.status = "changed";
            result.reason = "no common value under the declared conventions; neither source is selected as correct".into();
        }
        Err(reason) => result.reason = reason,
    }
    result
}

fn counts_json(c: [usize; 5]) -> String {
    format!(
        "{{\"i\":{},\"ii\":{},\"iii\":{},\"iv\":{},\"v\":{}}}",
        c[0], c[1], c[2], c[3], c[4]
    )
}

fn document_json(d: &DocumentRow) -> String {
    format!(
        "{{\"file\":{},\"dir\":{},\"kind\":{},\"url\":{},\"url_basis\":{},\"published_at\":{},\"published_at_basis\":{},\"sha256\":{},\"pages\":{},\"bytes\":{}}}",
        js(&d.file),
        js(&d.dir),
        js(&d.kind),
        js(&d.url),
        js(&d.url_basis),
        js(&d.published_at),
        js(&d.published_at_basis),
        js(&d.sha256),
        d.pages,
        d.bytes
    )
}

fn comparison_json(c: &PdfComparison) -> String {
    let range = c.comparison.overlap.as_ref().map_or_else(|| "null".into(), |r| {
        format!("{{\"lo\":{{\"num\":{},\"den\":{}}},\"hi\":{{\"num\":{},\"den\":{}}},\"lo_strict\":{},\"hi_strict\":{}}}", js(&r.lo.num().to_string()), js(&r.lo.den().to_string()), js(&r.hi.num().to_string()), js(&r.hi.den().to_string()), r.lo_strict, r.hi_strict)
    });
    format!(
        "{{\"family\":{},\"quantity\":{},\"unit\":{},\"basis\":{},\"period\":{},\"left\":{},\"right\":{},\"left_convention\":{},\"right_convention\":{},\"state\":{},\"status\":{},\"tie_point_only\":{},\"overlap\":{},\"reason\":{}}}",
        js(&c.key.family),
        js(&c.key.quantity),
        js(&c.key.unit),
        js(&c.key.basis),
        js(&c.key.period),
        js(&c.comparison.left),
        js(&c.comparison.right),
        js(&c.left_convention),
        js(&c.right_convention),
        js(c.state.code()),
        js(c.comparison.status),
        c.comparison.tie_point_only(),
        range,
        js(&c.reason)
    )
}

fn interval_text(r: &Interval) -> String {
    let rat = |r: Rat| {
        if r.den() == 1 {
            r.num().to_string()
        } else {
            format!("{}/{}", r.num(), r.den())
        }
    };
    format!(
        "{}{}, {}{}",
        if r.lo_strict { '(' } else { '[' },
        rat(r.lo),
        rat(r.hi),
        if r.hi_strict { ')' } else { ']' }
    )
}

fn text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('|', "&#124;")
        .replace('`', "&#96;")
        .replace('[', "&#91;")
        .replace(']', "&#93;")
        .replace('\\', "&#92;")
        .replace(['\n', '\r'], " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_registry::table_identities::{IdentityKind, TableIdentity, Term, TermRole};
    use fmine_registry::transcriptions::{Locator, parse_token};

    fn document(file: &str, hash: char) -> DocumentRow {
        DocumentRow {
            file: file.into(),
            dir: "synthetic".into(),
            kind: "mda".into(),
            url: format!("https://example.test/{file}"),
            url_basis: "invented".into(),
            published_at: "2031-02-01".into(),
            published_at_basis: "invented fixture".into(),
            pages: 2,
            bytes: 100,
            sha256: hash.to_string().repeat(64),
        }
    }

    fn reading(doc: &DocumentRow, quantity: &str, token: &str, basis: &str) -> Accepted {
        Accepted {
            locator: Locator {
                doc: doc.file.clone(),
                page: 1,
                table: "Invented table".into(),
                row: quantity.into(),
                col: "2030".into(),
            },
            doc_sha256: doc.sha256.clone(),
            token: token.into(),
            value: parse_token(token).unwrap(),
            quantity: quantity.into(),
            unit: "Moz".into(),
            basis: basis.into(),
            period: "2030".into(),
            readers: vec!["reader_a".into(), "reader_b".into()],
        }
    }

    fn sum(id: &str, doc: &DocumentRow, members: &[&str], basis: &str) -> TableIdentity {
        TableIdentity {
            id: id.into(),
            doc: doc.file.clone(),
            family: "invented_balance".into(),
            kind: IdentityKind::Sum,
            opening_from: None,
            total: "total".into(),
            total_period: "2030".into(),
            unit: "Moz".into(),
            basis: basis.into(),
            construction: "rounded_once".into(),
            convention: "closed".into(),
            replacement: None,
            terms: members
                .iter()
                .map(|name| Term {
                    quantity: (*name).into(),
                    period: "2030".into(),
                    sign: 1,
                    role: TermRole::Member,
                })
                .collect(),
        }
    }

    fn registry(identities: Vec<TableIdentity>) -> TableIdentityRegistry {
        TableIdentityRegistry {
            issuer: "synthetic".into(),
            identities,
            reserve_rows: Vec::new(),
            geo_checks: Vec::new(),
            cutoffs: Vec::new(),
        }
    }

    fn assess(
        registry: &TableIdentityRegistry,
        readings: &[Accepted],
        documents: &[DocumentRow],
    ) -> PdfTables {
        PdfTables::assess(registry, readings, documents, &MetricRegistry::default())
    }

    #[test]
    fn e692_shaped_conflict_keeps_both_vintages_and_every_singleton_alternative() {
        let docs = [document("original.pdf", 'a'), document("later.pdf", 'b')];
        let basis = "attributable_geo_ex_ad";
        let members = ["year_a", "year_b", "year_c", "year_d", "year_e"];
        let definitions = registry(vec![
            sum("original", &docs[0], &members, basis),
            sum("later", &docs[1], &members, basis),
        ]);
        let mut rows = Vec::new();
        for (doc, last) in [(&docs[0], "6.7"), (&docs[1], "79")] {
            for (name, token) in [
                ("total", "111"),
                ("year_a", "4.2"),
                ("year_b", "8.5"),
                ("year_c", "13"),
                ("year_d", "6.7"),
                ("year_e", last),
            ] {
                rows.push(reading(doc, name, token, basis));
            }
        }
        let report = assess(&definitions, &rows, &docs);
        assert_eq!(report.counts(), [1, 0, 1, 0, 0]);
        let original = report
            .instances
            .iter()
            .find(|i| i.id == "original")
            .unwrap();
        assert_eq!(original.state, State::Discrepancy);
        let Some(BlameOutcome::Blamed(blame)) = &original.assessment.components[0].blame else {
            panic!("checked blame required")
        };
        assert_eq!(blame.corrections.len(), 6);
        let last = rows
            .iter()
            .find(|r| r.locator.doc == "original.pdf" && r.quantity == "year_e")
            .unwrap()
            .locator
            .to_string();
        let correction = blame
            .corrections
            .iter()
            .find(|s| s.cells == [last.clone()])
            .unwrap();
        let range = correction.implied[0].1.as_ref().unwrap();
        assert_eq!(
            (range.lo, range.hi),
            (Rat::new(1549, 20).unwrap(), Rat::new(319, 4).unwrap())
        );
        assert!(
            report
                .comparisons
                .iter()
                .all(|c| c.state == State::Undecidable)
        );
        let changed = rows
            .iter_mut()
            .find(|r| r.locator.doc == "original.pdf" && r.quantity == "year_e")
            .unwrap();
        changed.token = "79".into();
        changed.value = parse_token("79").unwrap();
        assert_eq!(assess(&definitions, &rows, &docs).counts(), [2, 0, 0, 0, 0]);
    }

    #[test]
    fn joint_conflict_does_not_accuse_each_individually_consistent_identity() {
        let doc = document("joint.pdf", 'a');
        let definitions = registry(vec![
            sum("left", &doc, &["a"], "gold"),
            sum("right", &doc, &["b"], "gold"),
        ]);
        let rows =
            [("total", "1"), ("a", "0"), ("b", "2")].map(|(q, v)| reading(&doc, q, v, "gold"));
        let report = assess(&definitions, &rows, &[doc]);
        // Each equality touches a different edge of total's [0.5, 1.5] interval.
        assert_eq!(report.counts(), [2, 0, 0, 0, 0]);
        assert_eq!(report.tables.components.len(), 1);
        assert!(matches!(
            report.tables.components[0].component.outcome,
            Outcome::Infeasible { .. }
        ));
        assert!(report.tables.components[0].certificate_digest.is_some());
        assert!(report.instances.iter().all(|i| matches!(
            i.assessment.components[0].component.outcome,
            Outcome::Feasible { .. }
        )));
    }

    #[test]
    fn filed_balances_keep_individual_verdicts_and_checked_opening_links() {
        let mut docs = [document("earlier.pdf", 'a'), document("later.pdf", 'b')];
        docs[0].published_at = "2030-02-01".into();
        let mut prior = sum("prior", &docs[0], &["opening", "move"], "gold");
        prior.kind = IdentityKind::RollForward;
        prior.total = "stock".into();
        prior.total_period = "2029".into();
        prior.terms[0].role = TermRole::Opening;
        prior.terms[0].period = "2028".into();
        prior.terms[1].role = TermRole::Move;
        prior.terms[1].period = "2029".into();
        let mut later = prior.clone();
        later.id = "later".into();
        later.doc = docs[1].file.clone();
        later.opening_from = Some(prior.id.clone());
        later.total_period = "2030".into();
        later.terms[0].quantity = prior.total.clone();
        later.terms[0].period = prior.total_period.clone();
        later.terms[1].period = later.total_period.clone();
        let definitions = registry(vec![later, prior]);
        definitions.validate(&docs).unwrap();
        let cell = |i: usize, name: &str, period: &str, token: &str| {
            let mut r = reading(&docs[i], name, token, "gold");
            r.period = period.into();
            r.locator.col = period.into();
            r
        };
        let mut rows = [
            cell(0, "opening", "2028", "8"),
            cell(0, "move", "2029", "2"),
            cell(0, "stock", "2029", "10"),
            cell(1, "stock", "2029", "10"),
            cell(1, "move", "2030", "3"),
            cell(1, "stock", "2030", "13"),
        ];
        let agreed = assess(&definitions, &rows, &docs);
        assert_eq!(agreed.counts(), [2, 0, 0, 0, 0]);
        assert_eq!(
            classify(&agreed.tables, "later:opening").0,
            State::Consistent
        );
        rows[3] = cell(1, "stock", "2029", "20");
        rows[5] = cell(1, "stock", "2030", "23");
        let conflict = assess(&definitions, &rows, &docs);
        assert_eq!(conflict.counts(), [2, 0, 0, 0, 0]);
        assert_eq!(
            classify(&conflict.tables, "later:opening").0,
            State::Discrepancy
        );
        assert!(conflict.to_markdown().contains("Joint checked conflict"));
        let missing = assess(&definitions, &rows[1..], &docs);
        assert_eq!(missing.counts(), [1, 0, 0, 0, 1]);
        assert_eq!(classify(&missing.tables, "later:opening").0, State::Refused);
        assert!(
            missing
                .to_markdown()
                .contains("continuity requires both prior and later to bind")
        );
    }

    #[test]
    fn missing_or_unagreed_operand_keeps_its_identity_in_the_denominator() {
        let doc = document("partial.pdf", 'a');
        let definitions = registry(vec![sum("balance", &doc, &["a", "b"], "gold")]);
        let mut rows = vec![
            reading(&doc, "total", "3.0", "gold"),
            reading(&doc, "a", "1.0", "gold"),
        ];
        let report = assess(&definitions, &rows, std::slice::from_ref(&doc));
        assert_eq!(report.counts(), [0, 0, 0, 0, 1]);
        assert!(report.instances[0].reason.contains("no agreed reading"));
        assert_eq!(report.documents.as_slice(), std::slice::from_ref(&doc));
        rows.push(reading(&doc, "b", "2.0", "gold"));
        rows[2].readers.truncate(1);
        assert_eq!(
            assess(&definitions, &rows, std::slice::from_ref(&doc)).instances[0].state,
            State::Refused
        );
        rows[2].readers.push("reader_b".into());
        let complete = assess(&definitions, &rows, &[doc]);
        assert_eq!(complete.counts(), [1, 0, 0, 0, 0]);
        assert_ne!(complete.digest(), report.digest());
    }

    fn ties() -> (TableIdentityRegistry, Vec<Accepted>, Vec<DocumentRow>) {
        let documents = vec![document("deck.pdf", 'a'), document("filing.pdf", 'b')];
        let definitions = registry(
            documents
                .iter()
                .enumerate()
                .map(|(n, d)| {
                    sum(
                        if n == 0 { "deck" } else { "filing" },
                        d,
                        &["open", "depletion", "net", "ad"],
                        "attributable_gold",
                    )
                })
                .collect(),
        );
        let mut rows = Vec::new();
        for (n, doc) in documents.iter().enumerate() {
            for (name, token) in [
                ("total", "85"),
                ("open", "89"),
                ("depletion", if n == 0 { "(3.6)" } else { "(3.7)" }),
                ("net", if n == 0 { "1.7" } else { "1.8" }),
                ("ad", "(2.2)"),
            ] {
                rows.push(reading(doc, name, token, "attributable_gold"));
            }
        }
        (definitions, rows, documents)
    }

    #[test]
    fn signed_cross_document_ties_follow_declared_conventions_without_explanations() {
        let (mut definitions, rows, docs) = ties();
        let report = assess(&definitions, &rows, &docs);
        assert_eq!(report.counts(), [2, 0, 0, 0, 0]);
        for (quantity, point) in [
            ("depletion", Rat::new(-73, 20).unwrap()),
            ("net", Rat::new(7, 4).unwrap()),
        ] {
            let check = report
                .comparisons
                .iter()
                .find(|c| c.key.quantity == quantity)
                .unwrap();
            assert_eq!(check.state, State::Consistent);
            assert!(check.comparison.tie_point_only());
            let range = check.comparison.overlap.unwrap();
            assert_eq!((range.lo, range.hi), (point, point));
        }
        for d in &mut definitions.identities {
            d.convention = "half_up".into();
        }
        let strict = assess(&definitions, &rows, &docs);
        for quantity in ["depletion", "net"] {
            let check = strict
                .comparisons
                .iter()
                .find(|c| c.key.quantity == quantity)
                .unwrap();
            assert_eq!(check.state, State::Discrepancy);
            assert!(check.comparison.overlap.is_none());
            assert!(!check.comparison.tie_point_only());
        }
        assert_eq!(strict.counts()[1], 0);
    }

    #[test]
    fn unrelated_families_are_not_joined_and_reordering_preserves_digest() {
        let (mut definitions, mut rows, mut docs) = ties();
        let before = assess(&definitions, &rows, &docs);
        definitions.identities.reverse();
        for d in &mut definitions.identities {
            d.terms.reverse();
        }
        rows.reverse();
        for r in &mut rows {
            r.readers.reverse();
        }
        docs.reverse();
        let reordered = assess(&definitions, &rows, &docs);
        assert_eq!(before.to_json(), reordered.to_json());
        assert_eq!(before.digest(), reordered.digest());
        definitions.identities[0].family = "unrelated_asset".into();
        let separate = assess(&definitions, &rows, &docs);
        assert!(separate.comparisons.is_empty());
        assert_ne!(separate.digest(), before.digest());
    }

    #[test]
    fn invalid_document_conventions_do_not_become_valid_singletons() {
        let doc = document("invalid.pdf", 'a');
        let mut second = sum("right", &doc, &["a"], "gold");
        second.convention = "half_up".into();
        let definitions = registry(vec![sum("left", &doc, &["a"], "gold"), second]);
        let rows = [
            reading(&doc, "total", "1", "gold"),
            reading(&doc, "a", "1", "gold"),
        ];
        let report = assess(&definitions, &rows, &[doc]);
        assert_eq!(report.counts(), [0, 0, 0, 0, 2]);
        assert!(report.comparisons.is_empty());
        assert!(
            report
                .instances
                .iter()
                .all(|i| i.reason.contains("different tie conventions"))
        );
    }

    #[test]
    fn refused_identity_does_not_borrow_another_familys_sources_for_comparison() {
        let (mut definitions, rows, docs) = ties();
        let mut missing = definitions.identities[0].clone();
        missing.id = "missing".into();
        missing.family = "unbound_family".into();
        missing.terms[0].quantity = "absent".into();
        let mut other = definitions.identities[1].clone();
        other.id = "other".into();
        other.family = "unbound_family".into();
        definitions.identities.extend([missing, other]);
        let report = assess(&definitions, &rows, &docs);
        assert_eq!(report.counts(), [3, 0, 0, 0, 1]);
        assert!(
            report
                .comparisons
                .iter()
                .all(|c| c.key.family == "invented_balance")
        );
    }

    #[test]
    fn geo_metadata_with_delimiters_does_not_establish_a_common_deck() {
        let (mut definitions, mut rows, docs) = ties();
        let basis = "attributable;contained;metal=geo;ex_ad;deck=assumed";
        for d in &mut definitions.identities {
            d.basis = basis.into();
        }
        for row in &mut rows {
            row.basis = basis.into();
        }
        let report = assess(&definitions, &rows, &docs);
        assert_eq!(report.counts(), [2, 0, 0, 0, 0]);
        assert!(!report.comparisons.is_empty());
        assert!(report.comparisons.iter().all(|c| {
            c.state == State::Undecidable
                && c.comparison.status == "price_deck_not_established"
                && c.comparison.overlap.is_none()
        }));
    }
}
