//! Determinism: BitwisePortable
//! DESIGN (bd-xoot, NS-11). Revisions belong to a metal within a deck. All
//! metals in one economic domain share the reserve basis, including credits.
//! Only dependency receipts are evaluated here. No reserve or accounting values.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use fmine_claim::{
    AdditivityClass, Claim, ClaimDag, ClaimId, Confidentiality, Representation, SpatialSupport,
};
use fmine_core::{anchor::SourceAnchor, hash::sha256};
use fmine_econ::price_deck::{Commodity, PriceDeck, PricePoint, PriceUnit};
use fmine_evidence::{
    EpistemicStatus, EvidenceClass, KnowledgeState, KuKind, Refusal, RefusalCode,
};
use fmine_registry::toml_subset::{TomlDoc, TomlRow};
use fmine_units::{Currency, Money};

use crate::ReservesError as Error;
use crate::register::{
    CompetentPersonAct, DateYmd, EstimateStatement, ExactRatio, StatementKind,
    check_allowed_fields, escape_json, escape_md_cell, opt_str, parse_date_ymd, parse_exact_ratio,
    req_int, req_str,
};

fn mismatch(detail: &str) -> Error {
    Error::BasisMismatch {
        detail: detail.into(),
    }
}

struct Revision {
    deck: PriceDeck,
    unit: String,
    price: String,
    fx_date: Option<DateYmd>,
    effective: DateYmd,
    available: DateYmd,
}

impl Revision {
    fn parse(row: &TomlRow, deck_id: &str) -> Result<(&'static str, Self), Error> {
        let fields = &row.fields;
        check_allowed_fields(
            "price_revision",
            fields,
            &[
                "deck_id",
                "metal",
                "revision",
                "effective_date",
                "available_date",
                "currency",
                "unit",
                "price",
                "fx_date",
            ],
        )?;
        let get = |key| req_str(fields, "price_revision", key);
        if get("deck_id")? != deck_id || get("currency")? != "USD" {
            return Err(mismatch(
                "use the statement deck and USD prices without implicit FX",
            ));
        }
        let effective = parse_date_ymd("price_revision.effective_date", get("effective_date")?)?;
        let available = parse_date_ymd("price_revision.available_date", get("available_date")?)?;
        let fx_date = opt_str(fields, "price_revision", "fx_date")?
            .map(|s| parse_date_ymd("price_revision.fx_date", s))
            .transpose()?;
        if fx_date.is_some_and(|date| date != effective) {
            return Err(mismatch("the FX date must match the price effective date"));
        }
        let commodity = match get("metal")? {
            "Au" => Commodity::Au,
            "Ag" => Commodity::Ag,
            "Cu" => Commodity::Cu,
            "Sn" => Commodity::Sn,
            _ => return Err(mismatch("unsupported price metal")),
        };
        let unit = get("unit")?;
        let denominator = match unit {
            "toz" => PriceUnit::PerTroyOz,
            "lb" => PriceUnit::PerAvdpLb,
            "t" => PriceUnit::PerMetricTonne,
            _ => return Err(mismatch("price unit must be toz, lb or t")),
        };
        let price = parse_exact_ratio("price_revision.price", get("price")?)?;
        let minor = price.checked_mul(ExactRatio::from_int(Money::SCALE)?)?;
        if minor.den() != 1 {
            return Err(mismatch("USD price is not exact at the money scale"));
        }
        let revision = u32::try_from(req_int(fields, "price_revision", "revision")?)
            .map_err(|_| Error::invalid("price_revision.revision", "expected a positive u32"))?;
        let point = PricePoint::new(
            commodity,
            denominator,
            Money::from_minor(Currency::USD, minor.num()),
        )
        .map_err(|e| Error::Dependency(e.to_refusal()))?;
        let deck = PriceDeck::build(
            deck_id,
            revision,
            effective.to_string(),
            Currency::USD,
            vec![point],
            None,
        )
        .map_err(|e| Error::Dependency(e.to_refusal()))?;
        let n = point.price.minor;
        let decimal = format!("{}.{:04}", n / Money::SCALE, n % Money::SCALE);
        Ok((
            commodity.symbol(),
            Self {
                deck,
                unit: unit.into(),
                price: decimal.trim_end_matches('0').trim_end_matches('.').into(),
                fx_date,
                effective,
                available,
            },
        ))
    }

    fn json(&self) -> String {
        format!(
            r#"{{"revision":{},"effective_date":"{}","available_date":"{}","fx_date":{},"currency":"USD","unit":"{}","price":"{}","component_sha256":"{}"}}"#,
            self.deck.version,
            self.effective,
            self.available,
            self.fx_date
                .map_or_else(|| "null".to_string(), |d| format!("\"{d}\"")),
            self.unit,
            self.price,
            self.deck.deck_digest
        )
    }
}

// Anchor each node to its own immutable inputs. A worksheet hash here would
// let a later copper quote change an earlier, independent gold review.
fn insert(
    dag: &mut ClaimDag,
    metric: &str,
    tag: &str,
    parents: Vec<ClaimId>,
    anchor: &SourceAnchor,
    label: &Confidentiality,
) -> Result<ClaimId, Error> {
    let claim = Claim::new(
        metric,
        tag,
        tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownUnknown(KuKind::Parametric),
        KnowledgeState::Estimated,
        label.clone(),
        vec![],
        parents,
        vec![anchor.clone()],
    );
    dag.insert(&claim).map_err(Error::Dependency)?;
    Ok(claim.claim_id)
}

const INPUTS: [(&str, &str); 4] = [
    (
        "reserve_inputs",
        "QP reviews cut-offs and the economic basis before reissuing reserve inputs",
    ),
    (
        "dda_basis",
        "Controller refreshes the depletion basis after QP review",
    ),
    (
        "impairment_headroom",
        "Finance reruns headroom with the reviewed plan",
    ),
    (
        "tier_one_screen",
        "Portfolio committee reruns the Tier One screen",
    ),
];

pub(super) type Inputs = BTreeMap<String, BTreeMap<&'static str, Result<ClaimId, Refusal>>>;

impl super::RenderWorksheetReport {
    /// Return the price dependency ID at the review cut for reserve_inputs,
    /// dda_basis, impairment_headroom or tier_one_screen. This checks only
    /// the stated price assumptions. It cannot approve the underlying value.
    pub fn price_dependency(&self, domain: &str, input: &str) -> Result<ClaimId, Refusal> {
        self.price_inputs
            .get(domain)
            .and_then(|inputs| inputs.get(input))
            .cloned()
            .unwrap_or_else(|| {
                Err(Refusal::new(
                    RefusalCode::NoClaimInDomain201,
                    format!("no reviewed price dependency for {domain}/{input}"),
                ))
            })
    }
}

pub(super) fn evaluate(
    doc: &TomlDoc,
    statement: &EstimateStatement,
    acts: &BTreeMap<String, CompetentPersonAct>,
    basis: &str,
    price_as_of: Option<&str>,
) -> Result<(Inputs, String, String), Error> {
    if statement.kind != StatementKind::Reserve {
        return Err(mismatch("price review requires a reserve statement"));
    }
    let date = |key| parse_date_ymd(key, req_str(&doc.top, "render.top", key)?);
    let horizon = date("price_as_of")?;
    let cut = price_as_of
        .map(|day| parse_date_ymd("price_as_of", day))
        .transpose()?
        .unwrap_or(horizon);
    if cut > horizon {
        return Err(Error::Dependency(Refusal::new(
            RefusalCode::TemporalConeViolation110,
            format!("price replay cannot extend past the worksheet review date {horizon}"),
        )));
    }
    let received = date("statement_available")?;
    if received > cut
        || received < statement.effective_date
        || statement.cp_acts.iter().any(|id| acts[id].date > received)
    {
        return Err(Error::Dependency(Refusal::new(
            RefusalCode::TemporalConeViolation110,
            "review requires the effective statement and all cited CP acts by the declared availability date",
        )));
    }
    let fallback = opt_str(&doc.top, "render.top", "price_fallback")?.unwrap_or("none");
    if !matches!(fallback, "none" | "statement_only") {
        return Err(mismatch(
            "only statement_only is permitted for historical comparison",
        ));
    }

    let mut domains: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for row in &statement.rows {
        let metals = domains.entry(&row.domain).or_default();
        metals.insert(&row.metal);
        metals.extend(row.co_metals.iter().map(|c| c.metal.as_str()));
    }
    for cutoff in &statement.cutoffs {
        domains
            .get_mut(cutoff.domain.as_str())
            .ok_or_else(|| mismatch("unknown cut-off domain"))?
            .insert(&cutoff.metal);
    }
    let required: BTreeSet<_> = domains.values().flatten().copied().collect();
    let mut history = BTreeMap::<_, BTreeMap<_, _>>::new();
    for row in doc.rows_of("price_revision") {
        let (metal, revision) = Revision::parse(row, &statement.price_deck_ref)?;
        if !required.contains(metal)
            || history
                .entry(metal)
                .or_default()
                .insert(revision.deck.version, revision)
                .is_some()
        {
            return Err(mismatch(
                "price metal absent from the statement or duplicate metal revision",
            ));
        }
    }

    let mut dag = ClaimDag::new();
    let label = statement.mnpi.join(&Confidentiality::internal());
    let statement_hash = sha256(&statement.canonical_bytes()?);
    let anchor = SourceAnchor::new("ESTM", statement_hash.0, &statement.statement_id);
    let mut sources = BTreeMap::new();
    let mut prices = Vec::new();
    let mut md = format!(
        "\n## Internal price review as of {cut}\n\nAssumed prices for deck **{}**. The original statement stays unchanged.\n\n",
        escape_md_cell(&statement.price_deck_ref)
    );
    for metal in required {
        let revisions = history
            .get(metal)
            .ok_or_else(|| mismatch("missing statement metal price"))?;
        let base = revisions
            .get(&1)
            .ok_or_else(|| mismatch("revision 1 must bind the statement price"))?;
        if base.effective > statement.effective_date || base.available > received {
            return Err(Error::Dependency(Refusal::new(
                RefusalCode::TemporalConeViolation110,
                "the original price was not effective or available to the statement",
            )));
        }
        let mut current = base;
        for revision in revisions.values() {
            if revision.available <= cut && revision.effective <= cut {
                if revision.unit != base.unit {
                    return Err(mismatch("pricing denominator changed across revisions"));
                }
                current = revision;
            }
        }
        let mut record = |p: &Revision| {
            insert(
                &mut dag,
                "price_deck.component",
                &p.json(),
                vec![],
                &SourceAnchor::new("PDEC", p.deck.deck_digest.0, metal),
                &label,
            )
        };
        let old = record(base)?;
        let new = record(current)?;
        if old != new {
            dag.invalidate_and_propagate(old, Some(new));
        }
        sources.insert(metal, (old, base.fx_date, current.fx_date));
        prices.push(format!(
            r#"{{"metal":"{metal}","original":{},"as_of":{},"original_id":"{old}","as_of_id":"{new}"}}"#,
            base.json(), current.json()
        ));
        let _ = writeln!(
            md,
            "- {metal} · USD/{} · {} (v{}) → {} (v{}, effective {}, available {})",
            base.unit,
            base.price,
            base.deck.version,
            current.price,
            current.deck.version,
            current.effective,
            current.available
        );
    }

    let mut reads = Inputs::new();
    let mut results = Vec::new();
    for (domain, metals) in domains {
        let names = metals.iter().copied().collect::<Vec<_>>().join(" + ");
        let mut original_fx = BTreeSet::new();
        let mut current_fx = BTreeSet::new();
        let mut parents = Vec::new();
        for metal in metals {
            let (id, original, current) = sources[metal];
            parents.push(id);
            original_fx.extend(original);
            current_fx.extend(current);
        }
        if original_fx.len() > 1 || current_fx.len() > 1 {
            return Err(mismatch("mixed FX dates in one economic domain"));
        }
        let parent_ids = parents
            .iter()
            .map(|id| format!("\"{id}\""))
            .collect::<Vec<_>>()
            .join(",");
        let tag = format!("{basis}/{received}/{domain}");
        let root = insert(&mut dag, INPUTS[0].0, &tag, parents, &anchor, &label)?;
        let mut inputs = Vec::new();
        let _ = writeln!(
            md,
            "\n**{}** · {names} → reserve inputs → DD&A, impairment headroom, Tier One\n",
            escape_md_cell(domain)
        );
        if dag.is_stale(root) {
            md.push_str("**Stale. Hold all four inputs pending review.**\n\n");
        }
        for (key, action) in INPUTS {
            let id = if key == INPUTS[0].0 {
                root
            } else {
                insert(&mut dag, key, &tag, vec![root], &anchor, &label)?
            };
            let read = if dag.is_stale(id) {
                let mut refusal = Refusal::new(
                    RefusalCode::StaleAnchor502,
                    format!("{domain}/{key} depends on a superseded price"),
                );
                refusal.fix = action;
                Err(refusal)
            } else {
                Ok(id)
            };
            let status = if let Err(r) = &read {
                let _ = writeln!(md, "- {action}. ({})", r.code);
                format!(
                    r#""current_id":null,"refusal":{{"code":"{}","what":"{}","fix":"{}"}}"#,
                    r.code,
                    escape_json(&r.what),
                    r.fix
                )
            } else {
                format!(r#""current_id":"{id}","refusal":null"#)
            };
            reads.entry(domain.into()).or_default().insert(key, read);
            let links = if id == root {
                parent_ids.clone()
            } else {
                format!("\"{root}\"")
            };
            inputs.push(format!(
                r#""{key}":{{"original_id":"{id}","parent_ids":[{links}],{status}}}"#
            ));
        }
        if !dag.is_stale(root) {
            md.push_str("No price revision affects these inputs.\n");
        }
        results.push(format!(
            r#"{{"domain":"{}","price_dependencies":"{names}","stale":{},"inputs":{{{}}}}}"#,
            escape_json(domain),
            dag.is_stale(root),
            inputs.join(",")
        ));
    }
    if fallback == "statement_only" {
        md.push_str("\nDeclared fallback keeps the original statement for comparison only.\n");
    }
    md.push_str("\nOnly price dependencies were checked. No classification, valuation or accounting entry was made.\n");
    let json = format!(
        r#"{{"as_of":"{cut}","statement_available":"{received}","statement_sha256":"{statement_hash}","scope":"price_dependencies_only","evidence":"assumed","fallback":"{fallback}","prices":[{}],"domains":[{}]}}"#,
        prices.join(","),
        results.join(",")
    );
    Ok((reads, json, md))
}

#[cfg(test)]
mod tests {
    use super::super::{
        RenderWorksheetReport, evaluate_render_worksheet, evaluate_render_worksheet_at,
    };

    const CASE: &str = include_str!("../../../../tests/decisions/reserve_price_change.toml");

    fn run(text: &str) -> RenderWorksheetReport {
        evaluate_render_worksheet(text).expect("synthetic price review")
    }

    #[test]
    fn replay_can_narrow_the_declared_review_window_only() {
        let replay = |day| evaluate_render_worksheet_at(CASE, Some(day));
        let received = replay("2026-02-05").expect("statement available");
        assert_eq!(received.json.matches(r#""refusal":null"#).count(), 8);
        assert!(!received.markdown.contains("1550"));
        assert_eq!(replay("2026-03-10").expect("declared cut"), run(CASE));
        for day in ["2026-02-04", "2026-03-11"] {
            assert_eq!(
                replay(day).expect_err("outside review").to_refusal().code,
                "FMINE-REF-110"
            );
        }
    }

    #[test]
    fn revised_gold_stops_four_reads_without_changing_copper_or_the_statement() {
        let (prior, _) = CASE
            .rsplit_once("[[price_revision]]")
            .expect("last revision");
        let old = run(prior);
        let new = run(CASE);
        assert_eq!(old.table, new.table);
        for (key, _) in super::INPUTS {
            let copper = old.price_dependency("copper", key).expect("copper");
            assert_eq!(new.price_dependency("copper", key), Ok(copper));
            assert_ne!(
                old.price_dependency("gold-silver", key).expect("gold"),
                copper
            );
            assert_eq!(
                new.price_dependency("gold-silver", key)
                    .expect_err("stale")
                    .code,
                "FMINE-REF-502"
            );
        }
        assert_eq!(
            new.price_dependency("missing", "dda_basis")
                .expect_err("unknown")
                .code,
            "FMINE-REF-201"
        );
        assert_eq!(old.json.matches(r#""refusal":null"#).count(), 8);
        assert_eq!(new.json.matches(r#""current_id":null"#).count(), 4);
        assert_eq!(new.json.matches(r#""code":"FMINE-REF-502""#).count(), 4);
        for key in [
            "reserve_inputs",
            "dda_basis",
            "impairment_headroom",
            "tier_one_screen",
        ] {
            assert!(
                new.json
                    .contains(&format!("gold-silver/{key} depends on a superseded price"))
            );
        }
        assert!(new.markdown.contains("Ag + Au → reserve inputs"));
        assert!(new.markdown.contains("QP reviews cut-offs"));
        assert!(!new.reserve_disclosure_claim());
        let revised_silver = CASE.replace(
            "metal = \"Au\"\nrevision = 2",
            "metal = \"Ag\"\nrevision = 2",
        );
        assert_eq!(
            run(&revised_silver)
                .json
                .matches(r#""current_id":null"#)
                .count(),
            4
        );
    }

    #[test]
    fn time_cut_excludes_late_or_future_revisions_and_a_new_version_matters_at_the_same_price() {
        let before = CASE.replace(
            "price_as_of = \"2026-03-10\"",
            "price_as_of = \"2026-03-09\"",
        );
        let (then, _) = before.rsplit_once("[[price_revision]]").expect("revision");
        assert_eq!(run(&before), run(then));
        let future = CASE.replace("2026-03-01", "2026-04-01");
        assert_eq!(
            run(&future),
            run(future
                .rsplit_once("[[price_revision]]")
                .expect("revision")
                .0)
        );
        let same = run(&CASE.replace("1550", "1700"));
        assert!(same.markdown.contains("1700 (v1) → 1700 (v2"));
        assert_eq!(same.json.matches(r#""current_id":null"#).count(), 4);
        assert!(same.markdown.contains("comparison only"));
        let no_fallback = run(&CASE.replace("price_fallback = \"statement_only\"", ""));
        assert!(!no_fallback.markdown.contains("Declared fallback"));
        assert_eq!(no_fallback.json.matches(r#""current_id":null"#).count(), 4);
    }

    #[test]
    fn baseline_order_and_precision_are_canonical_and_a_missing_review_gives_no_clearance() {
        let (prior, change) = CASE.rsplit_once("[[price_revision]]").expect("revision");
        let (head, first) = prior.split_once("[[price_revision]]").expect("baseline");
        let reordered = format!("{head}[[price_revision]]{change}\n[[price_revision]]{first}");
        let new = run(CASE);
        assert_eq!(new, run(&reordered));
        assert_eq!(new, run(&CASE.replace("3.75", "15/4")));
        assert!(new.markdown.contains("USD/lb · 3.75"));
        let original = head
            .lines()
            .filter(|s| {
                !s.starts_with("price_as_of")
                    && !s.starts_with("price_fallback")
                    && !s.starts_with("statement_available")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let unreviewed = run(&original);
        assert_eq!(unreviewed.table, new.table);
        assert!(!unreviewed.json.contains("price_review"));
        assert_eq!(
            evaluate_render_worksheet_at(&original, Some("2026-03-09"))
                .expect_err("missing review")
                .to_refusal()
                .code,
            "FMINE-REF-105"
        );
        assert_eq!(
            unreviewed
                .price_dependency("copper", "reserve_inputs")
                .expect_err("unreviewed")
                .code,
            "FMINE-REF-201"
        );
        let mixed = CASE.replace("price = \"22\"", "price = \"22\"\nfx_date = \"2025-12-01\"");
        let bad = format!("{mixed}\nfx_date = \"2026-03-01\"");
        assert_eq!(
            evaluate_render_worksheet(&bad)
                .expect_err("different dates")
                .to_refusal()
                .code,
            "FMINE-REF-105"
        );
        let changed_unit = CASE.replace(
            "unit = \"toz\"\nprice = \"1550\"",
            "unit = \"lb\"\nprice = \"1550\"",
        );
        assert_eq!(
            evaluate_render_worksheet(&changed_unit)
                .expect_err("unit changed")
                .to_refusal()
                .code,
            "FMINE-REF-105"
        );
    }

    #[test]
    fn incompatible_or_ambiguous_inputs_are_refused_before_reuse() {
        for (bad, code) in [
            (format!("{CASE}\nfx_date = \"2026-02-28\""), "105"),
            (CASE.replace("revision = 2", "revision = 1"), "105"),
            (
                CASE.replace("currency = \"USD\"", "currency = \"CAD\""),
                "105",
            ),
            (
                CASE.replace("deck_id = \"study-usd\"", "deck_id = \"other\""),
                "105",
            ),
            (CASE.replace("1550", "1550.00001"), "105"),
            (CASE.replace("statement_only", "use_stale_price"), "105"),
            (CASE.replace("2026-02-05", "2026-02-03"), "110"),
            (CASE.replace("2026-02-05", "2026-04-02"), "110"),
            (
                CASE.replace("lane = \"internal\"", "lane = \"public\""),
                "301",
            ),
            (
                CASE.replace("cp_acts = \"demo-review\"", "cp_acts = \"absent\""),
                "304",
            ),
        ] {
            let refusal = evaluate_render_worksheet(&bad)
                .expect_err("refuse")
                .to_refusal();
            assert_eq!(
                refusal.code,
                format!("FMINE-REF-{code}"),
                "{}",
                refusal.what
            );
        }
    }
}
