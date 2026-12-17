//! DESIGN (bd-84gk): public-only gold deal terms on the dated executive worksheet.
//! Determinism: Exact (the UU exposure is descriptive metadata).

use super::super::investment::number;
use super::*;
use fmine_capital::recourse::deal::{Scenario, Terms, compare};
use fmine_claim::{
    AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport, UuTerm,
};
use fmine_core::{codec::Encoder, hash::sha256};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, KuKind};
use std::collections::BTreeMap;

fn value(f: &Fields<'_>, name: &str) -> Result<ExactQty> {
    number(get(f, name)?).map_err(|_| invalid(format!("{name} requires an exact decimal or n/d")))
}

fn display(q: ExactQty) -> String {
    if q.den() == 1 {
        dollars(q.num())
    } else {
        format!("US$ {}/{}", q.num(), q.den())
    }
}

fn ratio(q: ExactQty) -> String {
    // Show a percentage only when the display calculation fits. Keep the exact
    // fraction for very large inputs and use the unrounded quantity in all decisions.
    if let Some(scaled) = q
        .num()
        .checked_mul(10_000)
        .and_then(|n| n.checked_add(q.den() / 2))
        && q.signum() >= 0
    {
        let n = scaled / q.den();
        return format!("{}.{:02}% ({}/{})", n / 100, n % 100, q.num(), q.den());
    }
    format!("{}/{}", q.num(), q.den())
}

fn implied(rate: Option<ExactQty>) -> String {
    match rate {
        None => "unidentified (zero sensitivity to inferred ounces)".into(),
        Some(q) if q.num() > q.den() => format!("{} (above 100%)", ratio(q)),
        Some(q) if q.signum() < 0 => format!("{} (already covered at zero conversion)", ratio(q)),
        Some(q) => ratio(q),
    }
}

pub(super) fn evaluate(
    doc: &TomlDoc,
    top: &Fields<'_>,
    as_of: &str,
    source: &SourceAnchor,
) -> Result<Card> {
    tables(doc, &["offer", "resource", "screen", "scenario"])?;
    let offer = row_fields(
        table(doc, "offer")?,
        &[
            "basis",
            "insider_list",
            "expires",
            "review",
            "discount_factor",
            "buy_usd",
            "stake_fraction",
            "stake_usd",
            "earn_fraction",
            "fee_usd",
            "strike_usd",
            "opening_room_usd",
        ],
        as_of,
    )?;
    if get(&offer, "basis")? != "public_only" || get(&offer, "insider_list")? != "none" {
        return Err(invalid(
            "gold deals require a public-only basis and no insider-list membership",
        ));
    }
    let review = date(&offer, "review")?;
    if date(&offer, "expires")? < as_of || review <= date(&offer, "expires")? {
        return Err(invalid(
            "offer expired or exercise review is not after the acceptance deadline",
        ));
    }
    let resource = row_fields(
        table(doc, "resource")?,
        &[
            "indicated_oz",
            "inferred_oz",
            "haircut_retained",
            "indicated_conversion",
            "downside_usd_m",
        ],
        as_of,
    )?;
    let screen = row_fields(
        table(doc, "screen")?,
        &[
            "version",
            "gold_usd_per_oz",
            "min_life_years",
            "min_annual_oz",
            "max_cost_percentile",
        ],
        as_of,
    )?;
    let deck = value(&screen, "gold_usd_per_oz")?;
    let mut states = BTreeMap::new();
    for row in doc.rows_of("scenario") {
        let f = row_fields(
            row,
            &[
                "id",
                "signal",
                "weight",
                "inferred_conversion",
                "development",
                "net_usd_per_oz",
                "other_cost_usd",
                "review_room_usd",
                "life_years",
                "annual_oz",
                "cost_percentile",
                "gold_usd_per_oz",
            ],
            as_of,
        )?;
        let id = get(&f, "id")?;
        if deck.signum() <= 0 || value(&f, "gold_usd_per_oz")? != deck {
            return Err(invalid(format!(
                "scenario {id} requires the common positive gold price deck"
            )));
        }
        let state = Scenario {
            signal: get(&f, "signal")?.into(),
            weight: value(&f, "weight")?,
            inferred_conversion: value(&f, "inferred_conversion")?,
            development: value(&f, "development")?,
            usd_per_oz: value(&f, "net_usd_per_oz")?,
            other_cost_usd: value(&f, "other_cost_usd")?,
            review_room_usd: value(&f, "review_room_usd")?,
            life_years: value(&f, "life_years")?,
            annual_oz: value(&f, "annual_oz")?,
            cost_percentile: value(&f, "cost_percentile")?,
        };
        if states.insert(id.to_owned(), state).is_some() {
            return Err(invalid(format!("duplicate scenario {id}")));
        }
    }
    let terms = Terms {
        indicated_oz: value(&resource, "indicated_oz")?,
        inferred_oz: value(&resource, "inferred_oz")?,
        haircut_retained: value(&resource, "haircut_retained")?,
        indicated_conversion: value(&resource, "indicated_conversion")?,
        review_discount_factor: value(&offer, "discount_factor")?,
        buy_usd: value(&offer, "buy_usd")?,
        stake_fraction: value(&offer, "stake_fraction")?,
        stake_usd: value(&offer, "stake_usd")?,
        earn_fraction: value(&offer, "earn_fraction")?,
        fee_usd: value(&offer, "fee_usd")?,
        strike_usd: value(&offer, "strike_usd")?,
        opening_room_usd: value(&offer, "opening_room_usd")?,
        min_life_years: value(&screen, "min_life_years")?,
        min_annual_oz: value(&screen, "min_annual_oz")?,
        max_cost_percentile: value(&screen, "max_cost_percentile")?,
        states,
    };
    let unknown = UuTerm {
        scenario_id: "omitted-gold-risk".into(),
        description: get(top, "uncertainty")?.into(),
        trigger_indicator: get(top, "revisit_if")?.into(),
        downside_exposure_usd_m: value(&resource, "downside_usd_m")?.to_f64(),
    };
    let tag = terms.canonical_tag();
    let input = Claim::new(
        "capital.gold-terms/1",
        terms,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownUnknown(KuKind::Parametric),
        KnowledgeState::Estimated,
        Confidentiality::internal(),
        vec![unknown],
        vec![],
        vec![SourceAnchor::new(
            &source.artifact_path,
            source.artifact_sha256,
            "public gold deal worksheet",
        )],
    );
    let claim = compare(&input)?;
    let result = &claim.value;
    let json = result.to_json();
    let mut seal = Encoder::new_frame(*b"GOLD", 1);
    seal.put_fixed(&source.artifact_sha256);
    seal.put_str(&json);
    let digest = sha256(&seal.finish()).to_hex();
    let mut card = Card::new(&[
        "Alternative",
        "Quoted upfront",
        "Expected PV net",
        "Expected loss",
        "Worst net",
        "Cash slack",
        "Max competitive upfront",
    ]);
    let t = &input.value;
    for a in &result.choices {
        let funded = a.funding_slack_usd.signum() >= 0;
        let limit = if a.id == "walk" {
            "n/a".into()
        } else {
            a.max_upfront_usd.map_or_else(|| "none".into(), display)
        };
        card.rows.push(vec![
            if funded {
                a.label.into()
            } else {
                format!("{} (unfunded)", a.label)
            },
            match a.id {
                "buy" => display(t.buy_usd),
                "stake" => display(t.stake_usd),
                "earn" => display(t.fee_usd),
                _ => dollars(0),
            },
            display(a.expected_usd),
            display(a.expected_loss_usd),
            display(a.worst_usd),
            display(a.funding_slack_usd),
            limit,
        ]);
        if funded {
            card.journal_actions.push((a.id, a.label));
            match a.margin_usd {
                Some(margin) if margin.signum() > 0 => card.findings.push(format!(
                    "{} leads the next funded alternative by {} in expected present value.",
                    a.label,
                    display(margin)
                )),
                Some(margin) if margin.signum() == 0 => card.findings.push(format!(
                    "{} ties for highest funded expected value.",
                    a.label
                )),
                None => card
                    .findings
                    .push(format!("{} is the only funded choice.", a.label)),
                _ => {}
            }
        }
    }
    card.findings.push(format!("The offer expires {}. The stake buys {} now. The earn-in fee buys the right to pay {} for {} at review.",
        date(&offer,"expires")?,ratio(t.stake_fraction),display(t.strike_usd),ratio(t.earn_fraction)));
    card.findings.push(format!("At the quoted prices, break-even inferred conversion is {} for the purchase and {} for the stake. All other scenario inputs stay fixed.",
        implied(result.buy_implied_conversion),implied(result.stake_implied_conversion)));
    if let Some(info) = result.information_value_usd {
        card.findings.push(format!("The drilling signal adds {} versus deciding blind under the same earn-in terms. This is already in the earn-in value.",display(info)));
        for (signal, b) in &result.branches {
            let action = if b.exercise {
                "exercise"
            } else if b.exercise_room_usd.signum() < 0 {
                "lapse (cash shortfall)"
            } else {
                "lapse"
            };
            card.findings.push(format!("On {review} after {signal}, the modeled action is {action}. Conditional exercise gain today is {} and cash slack on exercise is {}.",
                display(b.conditional_gain_usd),display(b.exercise_room_usd)));
        }
    }
    if let Some(sweep) = &result.sensitivity {
        let rival = |id| {
            result
                .choices
                .iter()
                .find(|a| Some(a.id) == id)
                .map_or_else(String::new, |a| format!(" against {}", a.label))
        };
        let range = match &sweep.interval {
            Some(band) => format!("The earn-in matches or beats all funded alternatives from {}{} through {}{}.",
                ratio(band.low),rival(band.low_rival),ratio(band.high),rival(band.high_rival)),
            None => "No exercise probability makes the earn-in competitive with all funded alternatives.".into(),
        };
        card.findings.push(format!("Exercise cases carry {} of the assumed probability. {range} This changes only the balance between exercise and lapse cases.",ratio(sweep.weight)));
    }
    card.findings.push(format!("Gold screen {} at {}/oz has matching scenario weight {}. This is a conditional screen, with no reserve or Tier One classification.",
        get(&screen,"version")?,display(deck),ratio(result.screen_weight)));
    card.findings.push("The maximum upfront price keeps pace with the best other funded offer and preserves cash at both dates. Expected loss averages only the negative part across all states.".into());
    card.detail = Some((
        "deal",
        format!(
            r#"{{"digest":{},"input_claim":{},"result_claim":{},"result":{json}}}"#,
            js(&digest),
            js(&input.claim_id.to_string()),
            js(&claim.claim_id.to_string())
        ),
    ));
    card.calculation_digest = Some(digest);
    Ok(card)
}
