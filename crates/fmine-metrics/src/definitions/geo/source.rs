//! Cited production GEO from one agreed filing population and two declared price decks.
//! Determinism: Exact
//!
//! The caller verifies document bytes and complete reader agreement. This pure adapter checks semantic
//! bindings and retains printed tokens and precision. Declared oz/koz/Moz and lb/klb/Mlb scales convert
//! exactly; ownership, currencies and different mass units never convert. Results use displayed points.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use fmine_claim::{Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::{Encoder, anchor::SourceAnchor, blake3_hash};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, Refusal, RefusalCode};
use fmine_registry::sources::DocumentRow;
use fmine_registry::transcriptions::{Accepted, Locator, Token, parse_token};
use fmine_units::{Currency, ExactQty};

use super::{DeckKey, GeoInput, GeoReceipt, GeoValue, Metal, PriceDeck, Scope, bad, exact, named};
use crate::definitions::declared::{self, js, qty};
use crate::guidance::{Ownership, Period};

pub mod rounding;

pub const SCHEMA: &str = "fmine.production-geo.filing.v1";
pub const INTERPRETATION: &str = "Exact arithmetic on displayed point values in one registered filing, with explicit decimal unit scaling. Scope, ownership, included metals and both price policies are reader-agreed cited interpretations. Printed precision is retained, not propagated into an unrounded reconstruction. No independent population completeness, calibration or disclosure authority is established.";

const REQUIRED: &[&str] = &[
    "subject",
    "ownership",
    "basis",
    "population",
    "currency",
    "metals",
    "reference_deck",
    "reference_version",
    "reference_basis",
    "comparison_deck",
    "comparison_version",
    "comparison_basis",
    "definition_page",
    "definition_table",
    "definition_row",
    "definition_col",
];
const ROLES: &[&str] = &[
    "gold_produced",
    "copper_produced",
    "silver_produced",
    "reference_gold_price",
    "reference_copper_price",
    "reference_silver_price",
    "comparison_gold_price",
    "comparison_copper_price",
    "comparison_silver_price",
];

#[must_use]
pub fn valid_series(series: &str) -> bool {
    !series.is_empty()
        && series.len() <= 128
        && series
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

#[must_use]
pub fn quantities(series: &str) -> Vec<String> {
    ROLES
        .iter()
        .map(|role| format!("{series}_{role}"))
        .collect()
}

#[must_use]
pub fn period(text: &str) -> Option<Period> {
    declared::period(text)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Context {
    scope: Scope,
    metals: Vec<Metal>,
    reference: DeckKey,
    reference_basis: String,
    comparison: DeckKey,
    comparison_basis: String,
}

fn fields(row: &Accepted) -> Result<BTreeMap<&str, &str>, Refusal> {
    let mut fields = BTreeMap::new();
    for part in row.basis.split(';') {
        let (key, value) = part.split_once('=').ok_or_else(|| {
            bad(
                RefusalCode::BasisMismatch105,
                "source basis requires semicolon-separated key=value fields",
            )
        })?;
        if (!REQUIRED.contains(&key) && key != "ownership_share")
            || !named(key)
            || !named(value)
            || fields.insert(key, value).is_some()
        {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "unknown, empty or duplicate GEO source field",
            ));
        }
    }
    if REQUIRED.iter().any(|key| !fields.contains_key(key)) {
        return Err(bad(
            RefusalCode::BasisMismatch105,
            "incomplete cited GEO scope or price-deck definition",
        ));
    }
    Ok(fields)
}

fn get<'a>(fields: &BTreeMap<&str, &'a str>, name: &str) -> Result<&'a str, Refusal> {
    fields
        .get(name)
        .copied()
        .ok_or_else(|| bad(RefusalCode::BasisMismatch105, "missing GEO source field"))
}

fn context(
    issuer: &str,
    period: Period,
    fields: &BTreeMap<&str, &str>,
) -> Result<Context, Refusal> {
    let currency = {
        use Currency::*;
        [
            USD, CAD, AUD, ZAR, PKR, CLP, PEN, ARS, TZS, XAF, CDF, ZMW, PGK, DOP, SAR, EUR, JPY,
        ]
        .into_iter()
        .find(|c| format!("{c:?}") == fields["currency"])
        .ok_or_else(|| {
            bad(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                "unsupported currency; no implicit FX",
            )
        })?
    };
    let ownership = match (fields["ownership"], fields.get("ownership_share")) {
        ("full", None) => Ownership::Full,
        ("attributable", Some(share)) => Ownership::Attributable {
            share: declared::quantity(share).ok_or_else(|| {
                bad(
                    RefusalCode::BasisMismatch105,
                    "ownership share requires an exact decimal or rational",
                )
            })?,
        },
        _ => {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "full ownership forbids a share; attributable ownership requires one",
            ));
        }
    };
    let mut metals = fields["metals"]
        .split(',')
        .map(|name| {
            Metal::ALL
                .into_iter()
                .find(|m| m.name() == name)
                .ok_or_else(|| {
                    bad(
                        RefusalCode::BasisMismatch105,
                        "metal population must name gold, copper or silver",
                    )
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    metals.sort();
    if metals.is_empty() || metals.windows(2).any(|p| p[0] == p[1]) {
        return Err(bad(
            RefusalCode::BasisMismatch105,
            "nonempty unique metal population required",
        ));
    }
    Ok(Context {
        scope: Scope {
            issuer: issuer.into(),
            subject: fields["subject"].into(),
            period,
            ownership,
            basis: fields["basis"].into(),
            population: fields["population"].into(),
            currency,
        },
        metals,
        reference: DeckKey {
            id: fields["reference_deck"].into(),
            version: fields["reference_version"].into(),
        },
        reference_basis: fields["reference_basis"].into(),
        comparison: DeckKey {
            id: fields["comparison_deck"].into(),
            version: fields["comparison_version"].into(),
        },
        comparison_basis: fields["comparison_basis"].into(),
    })
}

fn source_digest(text: &str) -> Result<[u8; 32], Refusal> {
    if text.len() != 64
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(bad(
            RefusalCode::DigestMismatch505,
            "registered document needs a lowercase SHA-256",
        ));
    }
    let mut bytes = [0; 32];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
            .map_err(|_| bad(RefusalCode::DigestMismatch505, "invalid document SHA-256"))?;
    }
    if bytes == [0; 32] {
        return Err(bad(
            RefusalCode::DigestMismatch505,
            "missing source SHA-256",
        ));
    }
    Ok(bytes)
}

fn source_claim(scope: &Scope, value: GeoValue, anchors: Vec<SourceAnchor>) -> Claim<GeoInput> {
    let input = GeoInput {
        scope: scope.clone(),
        value,
    };
    let tag = input.canonical_tag();
    let additivity = input.additivity();
    if scope.issuer == "synthetic" {
        return declared::source_claim(
            super::INPUT_METRIC,
            input,
            &tag,
            additivity,
            Vec::new(),
            anchors,
        );
    }
    Claim::new(
        super::INPUT_METRIC,
        input,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        additivity,
        EvidenceClass::ISSUER,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        Confidentiality::public(),
        Vec::new(),
        Vec::new(),
        anchors,
    )
}

fn period_close(period: Period) -> Result<String, Refusal> {
    if period.year == 0
        || period.year > 9999
        || period.first_month == 0
        || period.first_month > period.last_month
        || period.last_month > 12
    {
        return Err(bad(
            RefusalCode::SupportMismatch102,
            "valid calendar reporting period required",
        ));
    }
    let leap = period.year.is_multiple_of(4)
        && (!period.year.is_multiple_of(100) || period.year.is_multiple_of(400));
    let last = match period.last_month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    Ok(format!(
        "{:04}-{:02}-{last:02}",
        period.year, period.last_month
    ))
}

fn normalization(
    role: &str,
    unit: &str,
    currency: Currency,
) -> Result<(String, ExactQty), Refusal> {
    let metal = if role.contains("copper") {
        Metal::Copper
    } else if role.contains("silver") {
        Metal::Silver
    } else {
        Metal::Gold
    };
    if role.ends_with("_produced") {
        let scale = match (metal, unit) {
            (Metal::Gold | Metal::Silver, "oz") | (Metal::Copper, "lb") => 1,
            (Metal::Gold | Metal::Silver, "koz") | (Metal::Copper, "klb") => 1_000,
            (Metal::Gold | Metal::Silver, "Moz") | (Metal::Copper, "Mlb") => 1_000_000,
            _ => {
                return Err(bad(
                    RefusalCode::UndeclaredUnitBasisOrTz107,
                    "gold/silver production requires oz/koz/Moz and copper lb/klb/Mlb",
                ));
            }
        };
        Ok((metal.unit().into(), ExactQty::from_integer(scale)))
    } else {
        let expected = format!("{currency:?}/{}", metal.unit());
        if unit != expected {
            return Err(bad(
                RefusalCode::UndeclaredUnitBasisOrTz107,
                "price unit must match the stated currency and metal denominator",
            ));
        }
        Ok((expected, ExactQty::from_integer(1)))
    }
}

#[derive(Debug)]
struct Reading {
    accepted: Accepted,
    printed_step: ExactQty,
    scale: ExactQty,
    normalized_unit: String,
    normalized_amount: ExactQty,
    normalized_step: ExactQty,
}

/// Immutable arithmetic receipt, agreeing source readings and their complete binding digest.
#[derive(Debug)]
pub struct Report {
    receipt: GeoReceipt,
    readings: Vec<Reading>,
    document: DocumentRow,
    digest: String,
}

/// Evaluate a complete selected series. Quantity keys use the nine documented role suffixes.
/// Declared decimal quantity scales are exact; price units remain currency/oz or currency/lb.
/// Missing roles never become zero. Unselected metals are outside the declared population.
pub fn evaluate(
    issuer: &str,
    series: &str,
    period: Period,
    document: &DocumentRow,
    rows: &[Accepted],
) -> Result<Report, Refusal> {
    if !named(issuer) || !valid_series(series) || rows.is_empty() || rows.len() > ROLES.len() {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            "named issuer, series and bounded source readings required",
        ));
    }
    if !matches!(
        document.kind.as_str(),
        "mda" | "aif" | "partner_filing" | "information_circular"
    ) || !fmine_registry::sources::is_date(&document.published_at)
        || !document.published_at_basis.starts_with("FACT: ")
        || document.published_at_basis.len() <= 6
        || document.bytes == 0
        || document.pages == 0
        || [
            &document.file,
            &document.dir,
            &document.url,
            &document.url_basis,
        ]
        .iter()
        .any(|s| !named(s))
    {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            "registered financial filing with FACT publication evidence required",
        ));
    }
    if document.published_at < period_close(period)? {
        return Err(bad(
            RefusalCode::AssayLookahead108,
            "actual-production filing precedes the reporting close",
        ));
    }
    let sha = source_digest(&document.sha256)?;
    let path = format!("{}/{}", document.dir, document.file);
    let prefix = format!("{series}_");
    let mut rows = rows.to_vec();
    rows.sort_by(|a, b| (&a.quantity, &a.locator).cmp(&(&b.quantity, &b.locator)));
    let mut readings = Vec::with_capacity(rows.len());
    let mut common = None;
    let mut observed = BTreeMap::new();
    let mut locations = BTreeSet::new();
    let mut definition_anchors = BTreeSet::new();
    for mut row in rows {
        let role = row
            .quantity
            .strip_prefix(&prefix)
            .filter(|role| ROLES.contains(role))
            .ok_or_else(|| {
                bad(
                    RefusalCode::BasisMismatch105,
                    "reading is outside the selected GEO series",
                )
            })?;
        if row.locator.doc != document.file
            || row.doc_sha256 != document.sha256
            || row.locator.page == 0
            || row.locator.page > document.pages
            || [&row.locator.table, &row.locator.row, &row.locator.col]
                .iter()
                .any(|s| !named(s))
            || !locations.insert(row.locator.clone())
            || parse_token(&row.token).ok() != Some(row.value)
        {
            return Err(bad(
                RefusalCode::FrozenRecordMutation507,
                "reading differs from its source or reuses a numeric locator",
            ));
        }
        row.readers.sort();
        if row.readers.len() < 2
            || row.readers.windows(2).any(|p| p[0] == p[1])
            || row.readers.iter().any(|reader| !named(reader))
        {
            return Err(bad(
                RefusalCode::NotObservable202,
                "two distinct agreeing readers required",
            ));
        }
        if declared::period(&row.period) != Some(period) {
            return Err(bad(
                RefusalCode::SupportMismatch102,
                "reading period differs from the selected reporting window",
            ));
        }
        let fields = fields(&row)?;
        let ctx = context(issuer, period, &fields)?;
        if common.as_ref().is_some_and(|prior| prior != &ctx) {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "readings disagree on physical scope, metal population or deck definitions",
            ));
        }
        let page = get(&fields, "definition_page")?
            .parse::<u64>()
            .ok()
            .filter(|p| *p > 0 && *p <= document.pages)
            .ok_or_else(|| {
                bad(
                    RefusalCode::NoClaimInDomain201,
                    "definition citation is outside the selected filing",
                )
            })?;
        let definition = Locator {
            doc: document.file.clone(),
            page,
            table: get(&fields, "definition_table")?.into(),
            row: get(&fields, "definition_row")?.into(),
            col: get(&fields, "definition_col")?.into(),
        };
        let definition_anchor = SourceAnchor::new(&path, sha, definition.to_string());
        definition_anchors.insert(definition_anchor.clone());
        let Token::Point(point) = row.value else {
            return Err(bad(
                RefusalCode::SourceCellUnusable208,
                "production and deck prices require exact displayed point tokens",
            ));
        };
        let denominator = 10_i128.checked_pow(point.scale).ok_or_else(|| {
            bad(
                RefusalCode::NumericalCertificateFailed207,
                "printed precision overflows",
            )
        })?;
        let amount = exact(ExactQty::new(point.mantissa, denominator))?;
        let printed_step = exact(ExactQty::new(1, denominator))?;
        let (normalized_unit, scale) = normalization(role, &row.unit, ctx.scope.currency)?;
        let normalized_amount = exact(amount.checked_mul(scale))?;
        let normalized_step = exact(printed_step.checked_mul(scale))?;
        let mut anchors = vec![
            SourceAnchor::new(&path, sha, row.locator.to_string()),
            definition_anchor,
        ];
        anchors.sort();
        anchors.dedup();
        if observed
            .insert(role.to_owned(), (normalized_amount, anchors))
            .is_some()
        {
            return Err(bad(
                RefusalCode::BasisMismatch105,
                "duplicate GEO source role",
            ));
        }
        readings.push(Reading {
            accepted: row,
            printed_step,
            scale,
            normalized_unit,
            normalized_amount,
            normalized_step,
        });
        common = Some(ctx);
    }
    let ctx = common.ok_or_else(|| {
        bad(
            RefusalCode::NoClaimInDomain201,
            "missing GEO source context",
        )
    })?;
    let mut expected = BTreeSet::new();
    for metal in &ctx.metals {
        expected.insert(format!("{}_produced", metal.name()));
    }
    for deck in ["reference", "comparison"] {
        for metal in Metal::ALL
            .into_iter()
            .filter(|m| *m == Metal::Gold || ctx.metals.contains(m))
        {
            expected.insert(format!("{deck}_{}_price", metal.name()));
        }
    }
    if observed.keys().cloned().collect::<BTreeSet<_>>() != expected {
        return Err(bad(
            RefusalCode::NoClaimInDomain201,
            "complete declared metal population and both decks are required, with no extra roles",
        ));
    }
    let read = |role: &str| {
        observed.get(role).ok_or_else(|| {
            bad(
                RefusalCode::NoClaimInDomain201,
                "missing selected GEO operand",
            )
        })
    };
    let mut inputs = vec![source_claim(
        &ctx.scope,
        GeoValue::Population {
            metals: ctx.metals.clone(),
            reference: ctx.reference.clone(),
        },
        definition_anchors.into_iter().collect(),
    )];
    for metal in &ctx.metals {
        let (amount, anchors) = read(&format!("{}_produced", metal.name()))?;
        inputs.push(source_claim(
            &ctx.scope,
            GeoValue::Quantity {
                metal: *metal,
                unit: metal.unit().into(),
                amount: *amount,
            },
            anchors.clone(),
        ));
    }
    for (slot, key, basis) in [
        ("reference", &ctx.reference, &ctx.reference_basis),
        ("comparison", &ctx.comparison, &ctx.comparison_basis),
    ] {
        let (gold, gold_anchors) = read(&format!("{slot}_gold_price"))?;
        let mut anchors = gold_anchors.clone();
        let mut price = |metal: Metal| -> Result<Option<ExactQty>, Refusal> {
            if !ctx.metals.contains(&metal) {
                return Ok(None);
            }
            let (amount, source) = read(&format!("{slot}_{}_price", metal.name()))?;
            anchors.extend(source.iter().cloned());
            Ok(Some(*amount))
        };
        let copper = price(Metal::Copper)?;
        let silver = price(Metal::Silver)?;
        anchors.sort();
        anchors.dedup();
        inputs.push(source_claim(
            &ctx.scope,
            GeoValue::Deck(PriceDeck {
                key: key.clone(),
                basis: basis.clone(),
                currency: ctx.scope.currency,
                gold_per_oz: *gold,
                copper_per_lb: copper,
                silver_per_oz: silver,
            }),
            anchors,
        ));
    }
    let receipt = super::evaluate(&inputs)?;
    let mut report = Report {
        receipt,
        readings,
        document: document.clone(),
        digest: String::new(),
    };
    let mut enc = Encoder::new_frame(*b"GEOS", 1);
    enc.put_str(series);
    enc.put_str(&report.source_json());
    enc.put_str(&report.readings_json());
    enc.put_str(&report.receipt.to_json());
    report.digest = blake3_hash(&enc.finish()).to_hex();
    Ok(report)
}

impl Report {
    #[must_use]
    pub fn receipt(&self) -> &GeoReceipt {
        &self.receipt
    }

    #[must_use]
    pub fn digest(&self) -> &str {
        &self.digest
    }

    fn source_json(&self) -> String {
        let d = &self.document;
        format!(
            "{{\"file\":{},\"dir\":{},\"kind\":{},\"url\":{},\"url_basis\":{},\"sha256\":{},\"bytes\":{},\"pages\":{},\"published_at\":{},\"published_at_basis\":{}}}",
            js(&d.file),
            js(&d.dir),
            js(&d.kind),
            js(&d.url),
            js(&d.url_basis),
            js(&d.sha256),
            d.bytes,
            d.pages,
            js(&d.published_at),
            js(&d.published_at_basis),
        )
    }

    fn readings_json(&self) -> String {
        declared::join_json(&self.readings, |reading| {
            let row = &reading.accepted;
            format!(
                "{{\"quantity\":{},\"raw_token\":{},\"printed_step\":{},\"unit\":{},\"scale\":{},\"normalized_unit\":{},\"normalized_amount\":{},\"normalized_step\":{},\"basis\":{},\"period\":{},\"at\":{},\"sha256\":{},\"readers\":[{}]}}",
                js(&row.quantity),
                js(&row.token),
                js(&qty(reading.printed_step)),
                js(&row.unit),
                js(&qty(reading.scale)),
                js(&reading.normalized_unit),
                js(&qty(reading.normalized_amount)),
                js(&qty(reading.normalized_step)),
                js(&row.basis),
                js(&row.period),
                js(&row.locator.to_string()),
                js(&row.doc_sha256),
                declared::join_json(&row.readers, |r| js(r)),
            )
        })
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        format!(
            "{{\"schema\":{},\"digest\":{},\"interpretation\":{},\"source\":{},\"readings\":[{}],\"receipt\":{}}}",
            js(SCHEMA),
            js(&self.digest),
            js(INTERPRETATION),
            self.source_json(),
            self.readings_json(),
            self.receipt.to_json(),
        )
    }

    #[must_use]
    pub fn to_markdown(&self) -> String {
        let clean = |s: &str| {
            s.replace('\\', "\\\\")
                .replace('|', "\\|")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let mut output = format!("{INTERPRETATION}\n\n{}", self.receipt.to_markdown());
        output.push_str("\n## Agreeing filing readings\n\n| Quantity | Printed token | Printed step | Unit | Scale | Normalized amount | Normalized step | Normalized unit | Source | Readers |\n|---|---:|---:|---|---:|---:|---:|---|---|---|\n");
        for reading in &self.readings {
            let row = &reading.accepted;
            let _ = writeln!(
                output,
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                clean(&row.quantity),
                clean(&row.token),
                qty(reading.printed_step),
                clean(&row.unit),
                qty(reading.scale),
                qty(reading.normalized_amount),
                qty(reading.normalized_step),
                clean(&reading.normalized_unit),
                clean(&row.locator.to_string()),
                clean(&row.readers.join(", ")),
            );
        }
        let _ = writeln!(
            output,
            "\nFiling SHA-256: {}. Source binding digest: {}.",
            self.document.sha256, self.digest
        );
        output
    }
}

#[cfg(test)]
mod tests;
