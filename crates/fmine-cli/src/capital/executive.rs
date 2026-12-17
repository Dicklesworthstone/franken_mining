//! DESIGN: dated, source-bound alternatives for a single executive decision.
//! Determinism: Exact
//! Worksheet inputs are declarations, including their claimed availability.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use fmine_core::anchor::SourceAnchor;
use fmine_evidence::Refusal;
use fmine_registry::toml_subset::{TomlDoc, TomlRow};
use fmine_time::CivilDate;
use fmine_units::{Currency, ExactQty, Money};

use super::investment::{Fields, fields, get, invalid};
use crate::{Envelope, json_string as js, worksheet_input};
use worksheet_input::markdown_cell as cell;

mod care;
mod deal;
mod deck;
mod hedge;
mod insurance;
mod permit;

pub(super) const SCHEMA: &str = "fmine.executive-decision.v1";
const BOUNDARY: &str = "Conditional on the submitted worksheet, dated sources and completeness of the declared scope. No calibrated probability, authenticated historical availability, real-world savings, execution authority or sign-off is inferred.";
type Result<T> = std::result::Result<T, Refusal>;

/// Fields common to every decision row include the source locator and the date it became available.
fn row_fields<'a>(row: &'a TomlRow, names: &[&str], as_of: &str) -> Result<Fields<'a>> {
    row_fields_with_optional(row, names, &[], as_of)
}

fn row_fields_with_optional<'a>(
    row: &'a TomlRow,
    names: &[&str],
    optional: &[&str],
    as_of: &str,
) -> Result<Fields<'a>> {
    let mut all = vec!["source", "known_on"];
    all.extend_from_slice(names);
    let f = fields(&row.fields, &all, optional)?;
    if date(&f, "known_on")? > as_of {
        return Err(invalid(format!(
            "line {}: source was unavailable on the decision date",
            row.line
        )));
    }
    Ok(f)
}

fn date<'a>(f: &Fields<'a>, k: &str) -> Result<&'a str> {
    let s = get(f, k)?;
    if !fmine_registry::sources::is_date(s) {
        return Err(invalid(format!("{k} requires a calendar date YYYY-MM-DD")));
    }
    Ok(s)
}

fn day(s: &str) -> Result<i64> {
    let err = || invalid("invalid calendar day");
    // Callers first validate ASCII YYYY-MM-DD with date().
    CivilDate::new(
        s[..4].parse().map_err(|_| err())?,
        s[5..7].parse().map_err(|_| err())?,
        s[8..].parse().map_err(|_| err())?,
    )
    .map(CivilDate::to_epoch_days)
    .map_err(|_| err())
}

// Whole USD or whole declared physical units. At most 16 rows; widening each i64 leaves
// room in i128 for summed cash and for products of two nonnegative inputs.
fn qty(f: &Fields<'_>, k: &str) -> Result<i128> {
    get(f, k)?
        .parse::<i64>()
        .ok()
        .filter(|v| *v >= 0)
        .map(i128::from)
        .ok_or_else(|| {
            invalid(format!(
                "{k} requires a nonnegative whole quantity within i64"
            ))
        })
}

fn flag(f: &Fields<'_>, k: &str) -> Result<bool> {
    match get(f, k)? {
        "yes" => Ok(true),
        "no" => Ok(false),
        _ => Err(invalid(format!("{k} requires yes or no"))),
    }
}

fn table<'a>(doc: &'a TomlDoc, name: &'a str) -> Result<&'a TomlRow> {
    let mut rows = doc.rows_of(name);
    let row = rows
        .next()
        .ok_or_else(|| invalid(format!("missing {name}")))?;
    if rows.next().is_some() {
        return Err(invalid(format!("duplicate {name}")));
    }
    Ok(row)
}

fn tables(doc: &TomlDoc, allowed: &[&str]) -> Result<()> {
    if doc
        .rows
        .iter()
        .any(|r| !allowed.contains(&r.table.as_str()))
    {
        return Err(invalid("unexpected table for the decision type"));
    }
    Ok(())
}

struct Card {
    findings: Vec<String>,
    columns: Vec<&'static str>,
    rows: Vec<Vec<String>>,
    /// Optional mode-specific JSON member, built alongside the human findings.
    detail: Option<(&'static str, String)>,
    calculation_digest: Option<String>,
    journal_actions: Vec<(&'static str, &'static str)>,
}
impl Card {
    fn new(columns: &[&'static str]) -> Self {
        Self {
            findings: Vec::new(),
            columns: columns.to_vec(),
            rows: Vec::new(),
            detail: None,
            calculation_digest: None,
            journal_actions: Vec::new(),
        }
    }
}

pub(super) fn worksheet(
    doc: &TomlDoc,
    text: &str,
    source: &SourceAnchor,
    root: &Path,
    brief: bool,
) -> Result<Envelope> {
    evaluate(doc, text, source, root, brief, None)
}

pub(crate) struct ExecutiveSnapshot {
    pub card: String,
    pub claim_id: String,
    pub not_before_ns: i128,
    pub expires_before_ns: Option<i128>,
}

pub(super) fn journal_snapshot(
    doc: &TomlDoc,
    text: &str,
    source: &SourceAnchor,
    root: &Path,
    action: &str,
) -> Result<ExecutiveSnapshot> {
    use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
    use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, KuKind};
    use fmine_registry::toml_subset::TomlValue;

    let evaluated = evaluate(doc, text, source, root, false, Some(action))?;
    let Some(TomlValue::Str(as_of)) = doc.top_get("as_of").map(|f| &f.value) else {
        return Err(invalid("executive worksheet is missing its decision date"));
    };
    let (metric, domain) = match doc.top_get("decision").map(|f| &f.value) {
        // Existing procurement receipts retain their original identity domain.
        Some(TomlValue::Str(mode)) if mode == "purchase" => (
            "decision.procurement-worksheet/1",
            "procurement-worksheet/v1",
        ),
        Some(TomlValue::Str(mode)) if mode == "operating_review" => {
            ("decision.operating-review/1", "operating-review/v1")
        }
        Some(TomlValue::Str(mode)) if mode == "common_price_deck" => {
            ("decision.common-price-deck/1", "common-price-deck/v1")
        }
        Some(TomlValue::Str(mode)) if mode == "gold_deal" => {
            ("decision.gold-deal/1", "gold-deal/v1")
        }
        _ => {
            return Err(invalid(
                "executive worksheet does not support a journal choice",
            ));
        }
    };
    let expires_before_ns = if domain == "gold-deal/v1" {
        // The dated offer was validated in deal::evaluate. Its last valid day is inclusive.
        let Some(TomlValue::Str(expires)) = table(doc, "offer")?.get("expires").map(|f| &f.value)
        else {
            return Err(invalid("gold deal requires the offer expiry"));
        };
        Some((i128::from(day(expires)?) + 1) * 86_400_000_000_000)
    } else {
        None
    };
    let card = evaluated.to_json();
    let tag = format!("{domain}:{}", fmine_core::hash::sha256(card.as_bytes()));
    // This Claim identifies the retained worksheet calculation. The human choice and
    // rationale are separately supplied by the journal writer.
    let binding = Claim::new(
        metric,
        (),
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownUnknown(KuKind::Parametric),
        KnowledgeState::Estimated,
        Confidentiality::internal(),
        Vec::new(),
        Vec::new(),
        vec![source.clone()],
    );
    Ok(ExecutiveSnapshot {
        card,
        claim_id: binding.claim_id.to_string(),
        not_before_ns: i128::from(day(as_of)?) * 86_400_000_000_000,
        expires_before_ns,
    })
}

fn evaluate(
    doc: &TomlDoc,
    text: &str,
    source: &SourceAnchor,
    root: &Path,
    brief: bool,
    selected_action: Option<&str>,
) -> Result<Envelope> {
    if text.len() > 65536 || doc.rows.is_empty() || doc.rows.len() > 16 {
        return Err(invalid(
            "executive worksheets require 1–16 source rows within 64 KiB",
        ));
    }
    let f = fields(
        &doc.top,
        &[
            "schema",
            "decision",
            "question",
            "owner",
            "as_of",
            "scope",
            "evidence",
            "uncertainty",
            "revisit_if",
        ],
        &[],
    )?;
    let as_of = date(&f, "as_of")?;
    let evidence = get(&f, "evidence")?;
    if !matches!(evidence, "synthetic" | "operator_declared") {
        return Err(invalid("evidence must be synthetic or operator_declared"));
    }
    let mode = get(&f, "decision")?;
    if selected_action.is_some()
        && !matches!(
            mode,
            "purchase" | "operating_review" | "common_price_deck" | "gold_deal"
        )
    {
        return Err(invalid("this executive worksheet has no journal choices"));
    }
    let card = match mode {
        "purchase" => purchase(doc, as_of)?,
        "gold_deal" => deal::evaluate(doc, &f, as_of, source)?,
        "common_price_deck" => deck::compare(doc, as_of, source, root, selected_action.is_none())?,
        "operating_review" => care::compare(doc, as_of)?,
        "hedge_liquidity" => hedge::compare(doc, as_of)?,
        "interruption_indemnity" if evidence == "synthetic" => insurance::evaluate(doc, as_of)?,
        "interruption_indemnity" => {
            return Err(invalid(
                "interruption indemnity requires synthetic evidence",
            ));
        }
        "permit_early_works" if evidence == "synthetic" => permit::evaluate(doc, as_of)?,
        "permit_early_works" => {
            return Err(invalid(
                "the early-works permit worksheet requires synthetic evidence",
            ));
        }
        "rehabilitation" => rehabilitation(doc, as_of)?,
        "tenure" => tenure(doc, as_of)?,
        "group_recovery" => group_recovery(doc, as_of)?,
        "project_estimates" => project_estimates(doc, as_of)?,
        _ => return Err(invalid("unknown executive decision type")),
    };
    if let Some(action) = selected_action {
        let id = if let Some(digest) = &card.calculation_digest {
            let (id, reviewed) = action.split_once('@').ok_or_else(|| {
                invalid("copy a digest-bound action from decide program --json journal_actions")
            })?;
            if reviewed != digest {
                return Err(Refusal::new(
                    fmine_evidence::RefusalCode::DigestMismatch505,
                    "investment comparison differs from the reviewed action. Evaluate the worksheet again before recording",
                ));
            }
            id
        } else {
            action
        };
        if !card
            .journal_actions
            .iter()
            .any(|(offered, _)| *offered == id)
        {
            return Err(invalid(format!(
                "{mode} action {action} is unavailable in the evaluated worksheet"
            )));
        }
    }
    let action_id = |id: &str| match &card.calculation_digest {
        Some(digest) => format!("{id}@{digest}"),
        None => id.to_owned(),
    };
    let array = |v: &[String]| {
        format!(
            "[{}]",
            v.iter().map(|s| js(s)).collect::<Vec<_>>().join(",")
        )
    };
    let columns: Vec<_> = card.columns.iter().map(|s| s.to_string()).collect();
    let mut md = format!(
        "# {}\n\n{} · {} · {} · {}\n\n",
        cell(get(&f, "question")?),
        cell(get(&f, "owner")?),
        as_of,
        cell(get(&f, "scope")?),
        evidence
    );
    for msg in &card.findings {
        let _ = writeln!(md, "- {}", cell(msg));
    }
    // Other worksheets need their alternative rows to convey the decision. The treasury
    // findings already give both cases, the binding dates and the invoice split.
    if !brief || mode != "hedge_liquidity" {
        let _ = writeln!(
            md,
            "\n| {} |\n|{}|",
            columns.join(" | "),
            vec!["---"; columns.len()].join("|")
        );
        for row in &card.rows {
            let _ = writeln!(
                md,
                "| {} |",
                row.iter().map(|s| cell(s)).collect::<Vec<_>>().join(" | ")
            );
        }
    }
    let _ = writeln!(
        md,
        "\nUncertainty: {}. Revisit if: {}.\n\nEvidence: {} (SHA-256 {}).",
        cell(get(&f, "uncertainty")?),
        cell(get(&f, "revisit_if")?),
        cell(&source.artifact_path),
        fmine_core::Digest32(source.artifact_sha256)
    );
    if let Some(digest) = &card.calculation_digest {
        let _ = writeln!(md, "\nInvestment comparison SHA-256: {digest}.");
    }
    if !brief && !card.journal_actions.is_empty() {
        let actions = card
            .journal_actions
            .iter()
            .map(|(id, label)| format!("{label} (`{}`)", action_id(id)))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            md,
            "\nChoices for `decide journal record --action` are {actions}."
        );
    }
    let mut sources = Vec::new();
    for r in &doc.rows {
        let text_field = |key| match r.get(key).map(|f| &f.value) {
            Some(fmine_registry::toml_subset::TomlValue::Str(value)) => Ok(value.as_str()),
            _ => Err(invalid(format!(
                "line {}: missing source evidence {key}",
                r.line
            ))),
        };
        let locator = text_field("source")?;
        let known_on = text_field("known_on")?;
        if !brief {
            let _ = writeln!(
                md,
                "- {} line {} (known {}): {}",
                r.table,
                r.line,
                known_on,
                cell(locator)
            );
        }
        sources.push(format!(
            "{{\"table\":{},\"line\":{},\"known_on\":{},\"locator\":{}}}",
            js(&r.table),
            r.line,
            js(known_on),
            js(locator)
        ));
    }
    let _ = writeln!(md, "\n{BOUNDARY}");
    let detail = card
        .detail
        .as_ref()
        .map_or_else(String::new, |(key, value)| format!(",{}:{value}", js(key)));
    let actions = if card.journal_actions.is_empty() {
        String::new()
    } else {
        let rows = card
            .journal_actions
            .iter()
            .map(|(id, label)| format!(r#"{{"id":{},"label":{}}}"#, js(&action_id(id)), js(label)))
            .collect::<Vec<_>>()
            .join(",");
        format!(",\"journal_actions\":[{rows}]")
    };
    let payload = format!(
        "{{\"mode\":{},\"evidence\":{},\"as_of\":{},\"question\":{},\"owner\":{},\"support\":{},\"evidence_class\":\"assumed\",\"calibrated\":false,\"uncertainty\":{},\"revisit_if\":{},\"source_rows\":[{}],\"findings\":{},\"columns\":{},\"rows\":[{}],\"source\":{},\"worksheet\":{}{detail}{actions}}}",
        js(mode),
        js(evidence),
        js(as_of),
        js(get(&f, "question")?),
        js(get(&f, "owner")?),
        js(get(&f, "scope")?),
        js(get(&f, "uncertainty")?),
        js(get(&f, "revisit_if")?),
        sources.join(","),
        array(&card.findings),
        array(&columns),
        card.rows
            .iter()
            .map(|r| array(r))
            .collect::<Vec<_>>()
            .join(","),
        worksheet_input::source_json(source, text.len()),
        js(text)
    );
    let mut envelope = Envelope::ok("decide program", payload, Vec::new());
    envelope.rendered_markdown = Some(md);
    envelope.no_claim = Some(BOUNDARY);
    Ok(envelope)
}

fn headroom(cash: i128, payment: i128, floor: i128) -> Result<i128> {
    let usd = |n| Money::from_major(Currency::USD, n);
    let (_, slack) = fmine_capital::cash_after_payment(usd(cash), usd(payment), usd(floor))?;
    Ok(slack.minor / Money::SCALE)
}

/// Whole USD are serialized as decimal strings, including zero. An impossible cash
/// limit and a missing live hold credit each remain absent.
struct PurchaseLimits {
    replacement_price: Option<i128>,
    latest_delivery: Option<String>,
    hold_credit: Option<i128>,
    hold_fee: Option<i128>,
    explicit_exercise_price: Option<i128>,
}

impl PurchaseLimits {
    fn json(&self) -> String {
        let usd = |n: Option<i128>| n.map_or_else(|| "null".into(), |v| js(&v.to_string()));
        let exercise_price = self
            .explicit_exercise_price
            .map_or_else(String::new, |price| {
                format!(",\"fixed_exercise_price_usd\":{}", js(&price.to_string()))
            });
        format!(
            "{{\"max_replacement_price_usd\":{},\"latest_on_time_delivery\":{},\"fixed_exercise_credit_usd\":{},\"max_hold_fee_usd\":{}{exercise_price}}}",
            usd(self.replacement_price),
            self.latest_delivery
                .as_deref()
                .map_or_else(|| "null".into(), js),
            usd(self.hold_credit),
            usd(self.hold_fee),
        )
    }
}

fn purchase(doc: &TomlDoc, as_of: &str) -> Result<Card> {
    tables(doc, &["order", "treasury", "schedule", "hold", "wait"])?;
    let order = row_fields_with_optional(
        table(doc, "order")?,
        &[
            "entity",
            "expires",
            "review",
            "price_usd",
            "deposit_usd",
            "total_cancel_usd",
        ],
        &["preserves_slot_through_expiry"],
        as_of,
    )?;
    let fund = row_fields(
        table(doc, "treasury")?,
        &[
            "entity",
            "decision_cash_usd",
            "review_cash_usd",
            "decision_floor_usd",
            "review_floor_usd",
            "other_project",
            "other_due_usd",
        ],
        as_of,
    )?;
    let schedule = row_fields(
        table(doc, "schedule")?,
        &[
            "reserved_delivery",
            "float_days",
            "delay_cost_usd_per_day",
            "milestone",
        ],
        as_of,
    )?;
    let review = date(&order, "review")?;
    let expiry = date(&order, "expires")?;
    let delivery = date(&schedule, "reserved_delivery")?;
    if get(&order, "entity")? != get(&fund, "entity")? || review <= as_of || delivery < review {
        return Err(invalid(
            "require matching paying entity, future review, and delivery on or after review",
        ));
    }
    let price = qty(&order, "price_usd")?;
    let deposit = qty(&order, "deposit_usd")?;
    let cancel = qty(&order, "total_cancel_usd")?;
    if deposit > price {
        return Err(invalid("credited deposit exceeds order price"));
    }
    let now = qty(&fund, "decision_cash_usd")?;
    let later = qty(&fund, "review_cash_usd")?;
    let now_floor = qty(&fund, "decision_floor_usd")?;
    let later_floor = qty(&fund, "review_floor_usd")?;
    let other = qty(&fund, "other_due_usd")?;
    let float = qty(&schedule, "float_days")?;
    let delay_rate = qty(&schedule, "delay_cost_usd_per_day")?;
    let decision_room = headroom(now, 0, now_floor)?;
    let review_room = headroom(later, other, later_floor)?;
    let last_day = i128::from(day(delivery)?) + float;
    // Worksheet dates have four-digit years. An unusually large float permits every
    // representable future delivery; do not wrap or invent a calendar deadline.
    let latest_delivery = if last_day <= i128::from(day("9999-12-31")?) {
        let d = CivilDate::from_epoch_days(
            i64::try_from(last_day).map_err(|_| invalid("delivery calendar overflow"))?,
        );
        Some(format!("{:04}-{:02}-{:02}", d.year, d.month, d.day))
    } else {
        None
    };
    let mut limits = PurchaseLimits {
        replacement_price: (decision_room >= 0 && review_room >= 0).then_some(review_room),
        latest_delivery,
        hold_credit: None,
        hold_fee: None,
        explicit_exercise_price: None,
    };
    let mut c = Card::new(&[
        "Choice / outcome",
        "Pay now USD",
        "Net due at review USD",
        "Total supplier USD",
        "Milestone slip days",
        "Delay exposure USD",
        "Cash slack now USD",
        "Cash slack at review USD",
        "Slack with competing project USD",
    ]);
    c.findings.push(format!("Order deadline {expiry}; engineering review {review}; milestone {}. Cash belongs to {}. Competing project {} needs {other} USD at review.",get(&schedule,"milestone")?,get(&fund,"entity")?,get(&fund,"other_project")?));
    let timing = limits.latest_delivery.as_ref().map_or_else(
        || format!("the {float} days of float extend beyond the worksheet calendar"),
        |date| format!("delivery must be on or before {date}"),
    );
    c.findings.push(match limits.replacement_price {
        Some(cap) => format!("Replacement quote: at most {cap} USD payable at review and {timing}. Both conditions must hold."),
        None => format!("Even a free replacement at review cannot preserve both treasury floors and the competing project. For the schedule, {timing}."),
    });
    let mut paths = Vec::new();
    if as_of <= expiry {
        c.journal_actions.push(("order-now", "Place the order"));
        paths.push(("Order / proceed", deposit, price, Some(0)));
        paths.push(("Order / cancel", deposit, cancel, None));
    } else {
        c.findings
            .push("Order unavailable: quoted order deadline passed.".into());
    }
    if order.contains_key("preserves_slot_through_expiry")
        && flag(&order, "preserves_slot_through_expiry")?
    {
        if review <= expiry {
            c.journal_actions.push((
                "defer-order",
                "Decide on the firm quote at engineering review",
            ));
            paths.push(("Defer order / proceed", 0, price, Some(0)));
            paths.push(("Defer order / cancel", 0, 0, None));
            c.findings.push(format!(
                "The supplier guarantees the quoted price and reserved delivery through {expiry}. At review on {review}, order for {price} USD or decline at zero supplier cost."
            ));
        } else {
            c.findings.push(
                "Deferred order unavailable: the guaranteed quote and delivery slot expire before engineering review."
                    .into(),
            );
        }
    }
    if doc.rows_of("hold").next().is_some() {
        let hold = row_fields_with_optional(
            table(doc, "hold")?,
            &[
                "accept_by",
                "valid_through",
                "fee_usd",
                "credit_on_purchase_usd",
            ],
            &["exercise_price_usd"],
            as_of,
        )?;
        let fee = qty(&hold, "fee_usd")?;
        let credit = qty(&hold, "credit_on_purchase_usd")?;
        let explicit_exercise_price = hold
            .contains_key("exercise_price_usd")
            .then(|| qty(&hold, "exercise_price_usd"))
            .transpose()?;
        // Original worksheets declare that the hold preserves the order price.
        let exercise_price = explicit_exercise_price.unwrap_or(price);
        let accept = date(&hold, "accept_by")?;
        let through = date(&hold, "valid_through")?;
        if credit > fee || credit > exercise_price || through < accept {
            return Err(invalid("invalid slot hold credit or date order"));
        }
        if accept >= as_of && through >= review {
            c.journal_actions
                .push(("hold-slot", "Pay to hold the slot"));
            // On exercise the fee and the net purchase price are due across the two dates.
            // Cancellation costs the fee alone. The net purchase price is nonnegative.
            let net_exercise_price = exercise_price - credit;
            let exercise_total = fee + net_exercise_price;
            let cap = decision_room.min(review_room - net_exercise_price);
            limits.explicit_exercise_price = explicit_exercise_price;
            limits.hold_credit = Some(credit);
            limits.hold_fee = (cap >= credit).then_some(cap);
            if let Some(exercise_price) = explicit_exercise_price {
                c.findings.push(format!(
                    "The hold fixes an exercise price of {exercise_price} USD before its {credit} USD credit."
                ));
            }
            c.findings.push(match limits.hold_fee {
                Some(max_fee) => format!("Maximum affordable hold fee: {max_fee} USD with the exercise credit fixed at {credit} USD. This preserves both treasury floors and the competing project on exercise or cancellation."),
                None => format!("No hold fee consistent with the fixed {credit} USD exercise credit preserves both treasury floors and the competing project."),
            });
            paths.push(("Hold / proceed", fee, exercise_total, Some(0)));
            paths.push(("Hold / cancel", fee, fee, None));
            c.findings.push(format!(
                "Accept hold by {accept}; exercise or release at {review}."
            ));
            if as_of <= expiry {
                let extra = exercise_total - price;
                let saving = cancel - fee;
                let comparison = if extra == 0 && saving == 0 {
                    "Equal supplier cost in both outcomes".into()
                } else if extra <= 0 && saving >= 0 {
                    "Holding costs no more in either outcome".into()
                } else if extra >= 0 && saving < 0 {
                    "Ordering costs no more in either outcome".into()
                } else {
                    let (numerator, denominator, direction) = if extra < 0 {
                        (-extra, -extra - saving, "below")
                    } else {
                        (extra, extra + saving, "above")
                    };
                    let p = ExactQty::new(numerator, denominator)
                        .map_err(|_| invalid("break-even overflow"))?;
                    format!(
                        "Break-even cancellation probability {}/{}; holding costs no more at or {direction} this threshold",
                        p.num(),
                        p.den()
                    )
                };
                c.findings.push(format!("{comparison}. Comparison uses undiscounted supplier costs before liquidity checks."));
            }
        } else {
            c.findings.push("Hold unavailable: acceptance deadline passed or the slot expires before the review.".into());
        }
    } else {
        c.findings
            .push("Hold unavailable: no documented supplier option.".into());
    }
    c.journal_actions.push(("let-lapse", "Let the quote lapse"));
    paths.push(("Lapse / cancel", 0, 0, None));
    if doc.rows_of("wait").next().is_some() {
        let wait = row_fields(
            table(doc, "wait")?,
            &["delivery", "price_usd", "valid_through"],
            as_of,
        )?;
        let arrival = date(&wait, "delivery")?;
        let replacement_price = qty(&wait, "price_usd")?;
        if arrival < review {
            return Err(invalid("unreserved delivery precedes review"));
        }
        if date(&wait, "valid_through")? >= review {
            let slip = (i128::from(day(arrival)?) - last_day).max(0);
            if let Some(cap) = limits.replacement_price {
                let cut = (replacement_price - cap).max(0);
                let mut concessions = Vec::new();
                if cut > 0 {
                    concessions.push(format!("reduce the price by at least {cut} USD"));
                }
                if slip > 0 {
                    let unit = if slip == 1 { "day" } else { "days" };
                    concessions.push(format!("bring delivery forward by at least {slip} {unit}"));
                }
                if !concessions.is_empty() {
                    c.findings.push(format!(
                        "For the current replacement offer to qualify, {}.",
                        concessions.join(" and ")
                    ));
                }
            }
            paths.push(("Lapse / proceed", 0, replacement_price, Some(slip)));
        } else {
            c.findings
                .push("Lapse / proceed unpriced: replacement quote expires before review.".into());
        }
    } else {
        c.findings
            .push("Lapse / proceed unpriced: replacement price or delivery is unknown.".into());
    }
    let mut qualified = Vec::new();
    for (proceed, cancel_label) in [
        ("Order / proceed", "Order / cancel"),
        ("Defer order / proceed", "Defer order / cancel"),
        ("Hold / proceed", "Hold / cancel"),
        ("Lapse / proceed", "Lapse / cancel"),
    ] {
        if let (Some(&(_, upfront, cost, Some(0))), Some(&(_, _, cancelled, None))) = (
            paths.iter().find(|p| p.0 == proceed),
            paths.iter().find(|p| p.0 == cancel_label),
        ) && headroom(now, upfront, now_floor)? >= 0
            && headroom(later, cost.max(cancelled), later_floor)? >= other
        {
            qualified.push((
                proceed.split_once(" / ").map_or(proceed, |v| v.0),
                upfront,
                cancelled,
            ));
        }
    }
    let first = match qualified.iter().map(|v|v.1).min() {
        Some(minimum) => format!("Least cash due today among on-time alternatives that preserve both cash floors and the competing project in both outcomes: {} ({minimum} USD).", qualified.iter().filter(|v|v.1==minimum).map(|v|v.0).collect::<Vec<_>>().join(", ")),
        None => "No fully priced on-time alternative preserves both floors and the competing project in both outcomes.".into(),
    };
    c.findings.insert(0, first);
    if let Some(loss) = qualified.iter().map(|v| v.2).min() {
        let choices = qualified
            .iter()
            .filter(|v| v.2 == loss)
            .map(|v| v.0)
            .collect::<Vec<_>>()
            .join(", ");
        c.findings.insert(1,format!("Smallest total loss if cancelled among the same eligible choices: {choices} ({loss} USD)."));
    }
    for (label, upfront, total, slip) in paths {
        let initial = headroom(now, upfront, now_floor)?;
        let closing = headroom(later, total, later_floor)?;
        let joint = closing - other;
        if initial >= 0 && closing >= 0 && other <= later - later_floor && joint < 0 {
            c.findings.push(format!(
                "{label} displaces {} at review by {} USD.",
                get(&fund, "other_project")?,
                -joint
            ));
        }
        c.rows.push(vec![
            label.into(),
            upfront.to_string(),
            (total - upfront).to_string(),
            total.to_string(),
            slip.map_or_else(|| "not applicable".into(), |days| days.to_string()),
            slip.map_or_else(
                || "not applicable".into(),
                |days| (days * delay_rate).to_string(),
            ),
            initial.to_string(),
            closing.to_string(),
            joint.to_string(),
        ]);
    }
    c.detail = Some(("procurement_limits", limits.json()));
    Ok(c)
}

fn distinct(seen: &mut BTreeSet<String>, id: &str) -> Result<()> {
    if !seen.insert(id.into()) {
        return Err(invalid(format!(
            "duplicate decision alternative or site {id}"
        )));
    }
    Ok(())
}

fn closure_cash(through: &str, mut flows: [Option<(&str, i128)>; 3]) -> (i128, i128) {
    // ISO dates sort in calendar order. At a common date reserve debits before receipts.
    flows.sort_unstable();
    let mut net = 0;
    let mut peak_needed = 0;
    for (_, change) in flows
        .into_iter()
        .flatten()
        .take_while(|(date, _)| *date <= through)
    {
        net += change;
        peak_needed = peak_needed.max(-net);
    }
    (net, peak_needed)
}

fn rehabilitation(doc: &TomlDoc, as_of: &str) -> Result<Card> {
    tables(doc, &["horizon", "package"])?;
    let h = row_fields_with_optional(
        table(doc, "horizon")?,
        &["entity", "through"],
        &["cash_headroom_usd"],
        as_of,
    )?;
    let through = date(&h, "through")?;
    if through < as_of {
        return Err(invalid("comparison horizon precedes decision"));
    }
    let cash_headroom = h
        .contains_key("cash_headroom_usd")
        .then(|| qty(&h, "cash_headroom_usd"))
        .transpose()?;
    let mut headers = vec![
        "Package",
        "Eligibility",
        "Work USD",
        "Earliest release",
        "Net cash USD by horizon",
        "Net credit line USD",
        "Net surety USD",
    ];
    if cash_headroom.is_some() {
        headers.extend(["Cash needed USD", "Funding through horizon"]);
    }
    let mut c = Card::new(&headers);
    let mut seen = BTreeSet::new();
    let mut best: Option<i128> = None;
    let mut leaders = Vec::new();
    for row in doc.rows_of("package") {
        let f = row_fields_with_optional(
            row,
            &[
                "id",
                "entity",
                "eligible",
                "acceptance_condition",
                "work_date",
                "release_date",
                "work_usd",
                "released_cash_usd",
                "reposted_cash_usd",
                "released_line_usd",
                "reposted_line_usd",
                "released_surety_usd",
                "reposted_surety_usd",
                "cash_fee_saving_usd",
            ],
            &["cash_repost_date"],
            as_of,
        )?;
        let id = get(&f, "id")?;
        distinct(&mut seen, id)?;
        let work = date(&f, "work_date")?;
        let release = get(&f, "release_date")?;
        if get(&f, "entity")? != get(&h, "entity")?
            || work < as_of
            || (release != "pending" && date(&f, "release_date")? < work)
        {
            return Err(invalid(
                "rehabilitation requires one entity and prospective work before release",
            ));
        }
        let cash_repost_date = f
            .contains_key("cash_repost_date")
            .then(|| date(&f, "cash_repost_date"))
            .transpose()?;
        if cash_repost_date.is_some_and(|posting| cash_headroom.is_none() || posting < as_of) {
            return Err(invalid(
                "cash_repost_date requires cash_headroom_usd and a date on or after the decision",
            ));
        }
        let cost = qty(&f, "work_usd")?;
        let repost = qty(&f, "reposted_cash_usd")?;
        let release_cash = qty(&f, "released_cash_usd")? + qty(&f, "cash_fee_saving_usd")?
            - if cash_repost_date.is_none() {
                repost
            } else {
                0
            };
        let line = qty(&f, "released_line_usd")? - qty(&f, "reposted_line_usd")?;
        let surety = qty(&f, "released_surety_usd")? - qty(&f, "reposted_surety_usd")?;
        let eligible = flag(&f, "eligible")?;
        let mut r = vec![
            id.into(),
            if eligible {
                "eligible".into()
            } else {
                "ineligible".into()
            },
            cost.to_string(),
            release.into(),
        ];
        let timed_release = (release != "pending").then_some(release);
        let quantified = eligible && (timed_release.is_some() || work > through);
        let released = i128::from(timed_release.is_some_and(|date| date <= through));
        let (net, peak_needed) = closure_cash(
            through,
            [
                Some((work, -cost)),
                cash_repost_date.map(|date| (date, -repost)),
                timed_release.map(|date| (date, release_cash)),
            ],
        );
        if quantified {
            r.extend([
                net.to_string(),
                (released * line).to_string(),
                (released * surety).to_string(),
            ]);
        } else {
            r.extend([
                "unresolved".into(),
                "unresolved".into(),
                "unresolved".into(),
            ]);
        }
        if let Some(headroom) = cash_headroom {
            let funding = if !eligible {
                "ineligible".into()
            } else if !quantified {
                "pending release".into()
            } else if peak_needed > headroom {
                format!("short by {} USD", peak_needed - headroom)
            } else {
                "funded".into()
            };
            r.extend([
                if eligible {
                    peak_needed.to_string()
                } else {
                    "unresolved".into()
                },
                funding,
            ]);
        }
        if quantified && cash_headroom.is_none_or(|headroom| peak_needed <= headroom) {
            if best.is_none_or(|b| net > b) {
                best = Some(net);
                leaders.clear();
            }
            if best == Some(net) {
                leaders.push(id.to_string());
            }
        }
        c.rows.push(r);
        c.findings.push(format!(
            "{id}: acceptance requires {}.",
            get(&f, "acceptance_condition")?
        ));
    }
    if seen.len() < 2 {
        return Err(invalid("compare at least two distinct packages"));
    }
    if let Some(headroom) = cash_headroom {
        c.findings.push(format!("Cash headroom above the floor: {headroom} USD. Reserve same-day debits before receipts. Cash needed for a pending package uses only dated debits and assumes no pending receipt."));
        c.findings.push(match best {
            Some(net) => format!("Highest quantified net cash among funded packages through {through}: {} ({net} USD).", leaders.join(", ")),
            None => format!("No eligible package with resolved cash timing fits the declared headroom through {through}."),
        });
    } else if let Some(net) = best {
        c.findings.push(format!("Highest quantified net cash through {through}: {} ({net} USD). Pending releases remain unresolved. Credit and surety are separate.",leaders.join(", ")));
    }
    Ok(c)
}

fn fraction(n: i128, d: i128) -> Result<String> {
    let v = ExactQty::new(n, d).map_err(|_| invalid("undefined or overflowing ratio"))?;
    Ok(if v.den() == 1 {
        v.num().to_string()
    } else {
        format!("{}/{}", v.num(), v.den())
    })
}

fn dollars(amount: i128) -> String {
    let digits = amount.unsigned_abs().to_string();
    let mut display = String::from(if amount < 0 { "-US$" } else { "US$" });
    for (i, digit) in digits.bytes().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            display.push(',');
        }
        display.push(char::from(digit));
    }
    display
}

fn tenure(doc: &TomlDoc, as_of: &str) -> Result<Card> {
    tables(doc, &["tenement", "alternative"])?;
    let t = row_fields(
        table(doc, "tenement")?,
        &[
            "expiry",
            "linked_rights",
            "option_low_usd",
            "option_high_usd",
            "survey_result",
            "baseline_detection_pct",
            "cover_metres",
            "investigation_metres",
            "sensitive_above_pct",
        ],
        as_of,
    )?;
    let expiry = date(&t, "expiry")?;
    if expiry < as_of {
        return Err(invalid("tenure renewal deadline has passed"));
    }
    let low = qty(&t, "option_low_usd")?;
    let high = qty(&t, "option_high_usd")?;
    let pct = |n| ExactQty::new(n, 100).map_err(|_| invalid("invalid percentage"));
    let threshold = qty(&t, "sensitive_above_pct")?;
    if low > high || threshold > 100 {
        return Err(invalid("invalid option bounds or sensitivity threshold"));
    }
    let q = fmine_explore::absence::effective_detection_q(
        pct(qty(&t, "baseline_detection_pct")?)?,
        ExactQty::from_integer(qty(&t, "cover_metres")?),
        ExactQty::from_integer(qty(&t, "investigation_metres")?),
    )
    .map_err(|_| invalid("invalid survey detection inputs"))?;
    let survey = match get(&t, "survey_result")? {
        "no_detection"
            if q.checked_cmp(pct(threshold)?)
                .map_err(|_| invalid("detection comparison overflow"))?
                .is_gt() =>
        {
            "Sensitive negative within the surveyed footprint"
        }
        "no_detection" => "Survey insufficiently sensitive in the declared cover",
        "unknown" => "Survey result unknown",
        "detection" => "Recorded detection; economic significance unresolved",
        _ => return Err(invalid("unknown survey result")),
    };
    let mut c = Card::new(&[
        "Alternative",
        "Availability",
        "Net value low USD",
        "Net value high USD",
        "Retained share %",
        "Break-even gross option USD including rights loss (low to high)",
    ]);
    c.findings.push(format!("Renewal deadline {expiry}. Linked rights: {}. {survey}; effective detection {}/{} under the declared model.",get(&t,"linked_rights")?,q.num(),q.den()));
    let mut seen = BTreeSet::new();
    let mut intervals = Vec::new();
    for row in doc.rows_of("alternative") {
        let f = row_fields(
            row,
            &[
                "action",
                "available",
                "terms_through",
                "cash_cost_usd",
                "cash_received_usd",
                "retained_pct",
                "linked_loss_low_usd",
                "linked_loss_high_usd",
                "terms",
            ],
            as_of,
        )?;
        let action = get(&f, "action")?;
        distinct(&mut seen, action)?;
        if !matches!(action, "renew" | "farm_out" | "surrender") {
            return Err(invalid("unknown tenure alternative"));
        }
        let cost = qty(&f, "cash_cost_usd")? - qty(&f, "cash_received_usd")?;
        let share = qty(&f, "retained_pct")?;
        let l = qty(&f, "linked_loss_low_usd")?;
        let u = qty(&f, "linked_loss_high_usd")?;
        if share > 100 || l > u || (action == "surrender" && share != 0) {
            return Err(invalid(
                "invalid remaining interest or linked-rights bounds",
            ));
        }
        let terms_through = date(&f, "terms_through")?;
        let available = flag(&f, "available")? && terms_through >= as_of;
        let a = low * share - 100 * (cost + u);
        let b = high * share - 100 * (cost + l);
        if available {
            intervals.push((action, a, b));
        }
        let mut r = vec![
            action.into(),
            if available {
                "available"
            } else {
                "unavailable"
            }
            .into(),
        ];
        if available {
            r.extend([
                fraction(a, 100)?,
                fraction(b, 100)?,
                share.to_string(),
                if share == 0 {
                    "no retained interest".into()
                } else {
                    format!(
                        "{} to {}",
                        fraction((cost + l) * 100, share)?,
                        fraction((cost + u) * 100, share)?
                    )
                },
            ]);
        } else {
            r.extend(["—".into(), "—".into(), "—".into(), "—".into()]);
        }
        c.rows.push(r);
        c.findings.push(format!(
            "{action}: {}. Terms through {}.",
            get(&f, "terms")?,
            date(&f, "terms_through")?
        ));
    }
    if seen.len() != 3 || intervals.is_empty() {
        return Err(invalid(
            "declare renew, farm_out and surrender, with at least one available",
        ));
    }
    for (candidate, _, upper) in &intervals {
        if let Some((better, _, _)) = intervals
            .iter()
            .find(|(id, lower, _)| id != candidate && lower > upper)
        {
            c.findings.push(format!(
                "{candidate} is dominated by {better} over the supplied economic ranges."
            ));
        }
    }
    let robust = intervals.iter().find(|(id, lo, _)| {
        intervals
            .iter()
            .all(|(other, _, hi)| id == other || lo > hi)
    });
    c.findings.push(robust.map_or_else(
        || "The available value ranges overlap; no uniquely separated choice.".into(),
        |(id, _, _)| {
            format!("Only feasible or strictly separated choice across declared ranges: {id}.")
        },
    ));
    Ok(c)
}

struct SiteUplift<'a> {
    id: &'a str,
    act_by: &'a str,
    interest_bp: i128,
    project_units: i128,
}

fn maximum_shared_uplift<'a>(
    prioritized_sites: impl IntoIterator<Item = &'a SiteUplift<'a>>,
    mut project_capacity: i128,
) -> i128 {
    // Every incremental project unit uses one unit of capacity. Moving a unit
    // from a lower interest to an available higher interest cannot reduce the maximum.
    let mut attributable = 0;
    for site in prioritized_sites {
        let admitted = site.project_units.min(project_capacity);
        project_capacity -= admitted;
        attributable += admitted * site.interest_bp;
    }
    attributable
}

struct TargetAllocation<'a> {
    sites: Vec<(&'a SiteUplift<'a>, i128)>,
    project_units: (i128, i128),
}

fn minimum_target_allocation<'a>(
    prioritized_sites: impl IntoIterator<Item = &'a SiteUplift<'a>>,
    mut remaining_attributable: i128,
) -> std::result::Result<TargetAllocation<'a>, i128> {
    let mut plan = TargetAllocation {
        sites: Vec::new(),
        project_units: (0, 1),
    };
    let mut full_project_units = 0;
    for site in prioritized_sites {
        if remaining_attributable == 0 {
            break;
        }
        let contribution = remaining_attributable.min(site.project_units * site.interest_bp);
        if contribution == 0 {
            continue;
        }
        plan.sites.push((site, contribution));
        plan.project_units = (
            full_project_units * site.interest_bp + contribution,
            site.interest_bp,
        );
        remaining_attributable -= contribution;
        // Only the last selected site can be partial. If another site is needed, this one is saturated.
        full_project_units += site.project_units;
    }
    if remaining_attributable == 0 {
        Ok(plan)
    } else {
        Err(remaining_attributable)
    }
}

fn latest_shared_plan<'a>(
    prioritized_sites: &'a [SiteUplift<'a>],
    required_attributable: i128,
    limit: i128,
) -> Option<(&'a str, TargetAllocation<'a>)> {
    if required_attributable == 0 {
        return None;
    }
    let dates: BTreeSet<_> = prioritized_sites
        .iter()
        .filter(|site| site.project_units > 0)
        .map(|site| site.act_by)
        .collect();
    // DESIGN. Eligibility changes only as deadlines expire. At most 15 site dates
    // apply, and filtering the sites preserves their minimum-draw priority order.
    dates.into_iter().rev().find_map(|date| {
        let eligible = prioritized_sites.iter().filter(|site| site.act_by >= date);
        let plan = minimum_target_allocation(eligible, required_attributable).ok()?;
        let (numerator, denominator) = plan.project_units;
        (numerator <= limit * denominator).then_some((date, plan))
    })
}

fn show_shared_wait_window(
    card: &mut Card,
    prioritized_sites: &[SiteUplift<'_>],
    required_attributable: i128,
    limit: i128,
    unit: &str,
) -> Result<String> {
    let Some((date, plan)) = latest_shared_plan(prioritized_sites, required_attributable, limit)
    else {
        return Ok("null".into());
    };
    let (numerator, denominator) = plan.project_units;
    let minimum = fraction(numerator, denominator)?;
    let later_sites = prioritized_sites.iter().filter(|site| site.act_by > date);
    let shortfall = fraction(
        required_attributable - maximum_shared_uplift(later_sites, limit),
        10000,
    )?;
    card.findings.push(format!(
        "At the submitted allowance, the group can wait until {date} to commit to recovery interventions. The minimum shared draw on that date is {minimum} {unit} on a 100%-project basis."
    ));
    card.findings.push(format!(
        "After that date the group is short by {shortfall} {unit} attributable if it has made no commitments."
    ));
    Ok(format!(
        r#"{{"act_by":{},"minimum_project_capacity":{},"shortfall_after_attributable":{}}}"#,
        js(date),
        js(&minimum),
        js(&shortfall)
    ))
}

fn group_allocation_rows(
    card: &mut Card,
    plan: &TargetAllocation<'_>,
    label: &str,
) -> Result<String> {
    let mut allocations = Vec::with_capacity(plan.sites.len());
    for (site, attributable) in &plan.sites {
        let project = fraction(*attributable, site.interest_bp)?;
        let attributable = fraction(*attributable, 10000)?;
        card.findings.push(format!(
            "{} needs {project} project units for {attributable} attributable units in {label}. Act by {}.",
            site.id, site.act_by
        ));
        allocations.push(format!(
            r#"{{"site":{},"project_increment":{},"attributable_increment":{},"act_by":{}}}"#,
            js(site.id),
            js(&project),
            js(&attributable),
            js(site.act_by)
        ));
    }
    Ok(allocations.join(","))
}

fn show_fixed_review(
    card: &mut Card,
    prioritized_sites: &[SiteUplift<'_>],
    required_attributable: i128,
    limit: i128,
    unit: &str,
    review: &str,
) -> Result<String> {
    let eligible = || {
        prioritized_sites
            .iter()
            .filter(|site| site.act_by >= review)
    };
    let available = maximum_shared_uplift(eligible(), limit);
    let gap = fraction((required_attributable - available).max(0), 10000)?;
    let detail = match minimum_target_allocation(eligible(), required_attributable) {
        Err(local_gap) => {
            let ceiling_gap = fraction(local_gap, 10000)?;
            card.findings.push(format!(
                "At the {review} review, remaining site ceilings leave {ceiling_gap} {unit} attributable short even with unlimited shared capacity."
            ));
            if required_attributable - available > local_gap {
                card.findings.push(format!(
                    "At the submitted allowance, the review-date shortfall is {gap} {unit} attributable."
                ));
            }
            format!(
                r#""status":"site_ceilings_insufficient","minimum_project_capacity":null,"minimum_whole_unit_allowance":null,"additional_project_capacity_required":null,"local_ceiling_gap_attributable":{},"allocations":[]"#,
                js(&ceiling_gap)
            )
        }
        Ok(plan) => {
            let (num, den) = plan.project_units;
            let minimum = fraction(num, den)?;
            let extra = (num - limit * den).max(0);
            let extra_text = fraction(extra, den)?;
            let smallest_whole = (num + den - 1) / den;
            let status = if required_attributable == 0 {
                card.findings.push(format!(
                    "The baseline covers the target at the {review} review."
                ));
                "baseline_covers_target"
            } else {
                card.findings.push(format!(
                    "At the {review} review, eligible interventions need {minimum} {unit} of shared capacity on a 100%-project basis."
                ));
                if extra > 0 {
                    card.findings.push(format!(
                        "An additional {extra_text} {unit} of shared capacity would close the {gap} {unit} attributable gap at that review. The smallest sufficient whole-unit allowance is {smallest_whole}."
                    ));
                    "additional_capacity_required"
                } else {
                    "within_allowance"
                }
            };
            let allocations = group_allocation_rows(card, &plan, "the review-date allocation")?;
            format!(
                r#""status":{},"minimum_project_capacity":{},"minimum_whole_unit_allowance":{},"additional_project_capacity_required":{},"local_ceiling_gap_attributable":"0","allocations":[{allocations}]"#,
                js(status),
                js(&minimum),
                js(&smallest_whole.to_string()),
                js(&extra_text)
            )
        }
    };
    Ok(format!(
        r#","review_check":{{"review_date":{},"gap_at_submitted_capacity_attributable":{},{detail}}}"#,
        js(review),
        js(&gap)
    ))
}

fn show_shared_target_plan(
    card: &mut Card,
    prioritized_sites: &[SiteUplift<'_>],
    required_attributable: i128,
    limit: i128,
    unit: &str,
    review: Option<&str>,
) -> Result<()> {
    let detail = match minimum_target_allocation(prioritized_sites, required_attributable) {
        Err(local_gap) => {
            let gap = fraction(local_gap, 10000)?;
            card.findings.push(format!(
                "Even with unlimited shared capacity, dated site ceilings leave {gap} {unit} attributable short of the group target."
            ));
            format!(
                r#""status":"site_ceilings_insufficient","minimum_project_capacity":null,"minimum_whole_unit_allowance":null,"additional_project_capacity_required":null,"decision_by":null,"local_ceiling_gap_attributable":{},"allocations":[]"#,
                js(&gap)
            )
        }
        Ok(plan) => {
            let (numerator, denominator) = plan.project_units;
            let minimum = fraction(numerator, denominator)?;
            let smallest_whole = (numerator + denominator - 1) / denominator;
            let shortfall = (numerator - limit * denominator).max(0);
            let shortfall_text = fraction(shortfall, denominator)?;
            let status = if required_attributable == 0 {
                card.findings.push("Current site plans cover the target. No additional shared capacity or intervention is required.".into());
                "baseline_covers_target"
            } else {
                card.findings.push(format!(
                    "Minimum shared capacity to reach the target is {minimum} {unit} on a 100%-project basis."
                ));
                if shortfall > 0 {
                    card.findings.push(format!(
                        "The submitted allowance needs {shortfall_text} more {unit} to support this allocation."
                    ));
                    if numerator % denominator != 0 {
                        card.findings.push(format!(
                            "The smallest whole-unit allowance that covers it is {smallest_whole} {unit}."
                        ));
                    }
                    "additional_capacity_required"
                } else {
                    "within_allowance"
                }
            };
            let first_deadline = plan.sites.iter().map(|(site, _)| site.act_by).min();
            if let Some(deadline) = first_deadline {
                card.findings.push(format!(
                    "The first intervention in this allocation is due by {deadline}."
                ));
            }
            let allocations = group_allocation_rows(card, &plan, "this allocation")?;
            let decision_by = first_deadline.map_or_else(|| "null".into(), js);
            format!(
                r#""status":{},"minimum_project_capacity":{},"minimum_whole_unit_allowance":{},"additional_project_capacity_required":{},"decision_by":{decision_by},"local_ceiling_gap_attributable":"0","allocations":[{allocations}]"#,
                js(status),
                js(&minimum),
                js(&smallest_whole.to_string()),
                js(&shortfall_text)
            )
        }
    };
    let wait_window =
        show_shared_wait_window(card, prioritized_sites, required_attributable, limit, unit)?;
    let review_check = review
        .map(|review| {
            show_fixed_review(
                card,
                prioritized_sites,
                required_attributable,
                limit,
                unit,
                review,
            )
        })
        .transpose()?
        .unwrap_or_default();
    card.detail = Some((
        "shared_capacity_plan",
        format!(
            r#"{{"unit":{},"submitted_project_capacity":{},"attributable_increase_needed":{},{detail},"wait_window":{wait_window}{review_check}}}"#,
            js(unit),
            js(&limit.to_string()),
            js(&fraction(required_attributable, 10000)?)
        ),
    ));
    Ok(())
}

fn group_recovery(doc: &TomlDoc, as_of: &str) -> Result<Card> {
    tables(doc, &["group", "site"])?;
    let g = row_fields_with_optional(
        table(doc, "group")?,
        &[
            "commodity",
            "unit",
            "through",
            "target",
            "common_capacity_basis",
        ],
        &["shared_incremental_project_capacity", "review_date"],
        as_of,
    )?;
    let through = date(&g, "through")?;
    if through <= as_of {
        return Err(invalid("group recovery needs a remaining future interval"));
    }
    let target = qty(&g, "target")? * 10000;
    let shared_capacity = g
        .contains_key("shared_incremental_project_capacity")
        .then(|| qty(&g, "shared_incremental_project_capacity"))
        .transpose()?;
    let review = g
        .contains_key("review_date")
        .then(|| date(&g, "review_date"))
        .transpose()?;
    if review.is_some_and(|review| review < as_of || review > through || shared_capacity.is_none())
    {
        return Err(invalid(
            "review_date requires a shared capacity allowance and must fall from as_of through the group reporting date",
        ));
    }
    let site_ceiling = if shared_capacity.is_some() {
        "Site maximum attributable before shared limit"
    } else {
        "Admissible maximum attributable"
    };
    let mut c = Card::new(&[
        "Site",
        "Interest bp",
        "Allocated target attributable",
        "Current plan attributable",
        site_ceiling,
        "Decision by",
        "Site constraint",
    ]);
    let (mut goals, mut plan) = (0, 0);
    let mut offsets = Vec::new();
    let mut seen = BTreeSet::new();
    for row in doc.rows_of("site") {
        let f = row_fields(
            row,
            &[
                "id",
                "commodity",
                "unit",
                "through",
                "basis",
                "interest_bp",
                "target",
                "plan",
                "maximum",
                "constraint",
                "act_by",
            ],
            as_of,
        )?;
        let id = get(&f, "id")?;
        distinct(&mut seen, id)?;
        let share = qty(&f, "interest_bp")?;
        if share == 0
            || share > 10000
            || get(&f, "basis")? != "100_percent_project"
            || get(&f, "commodity")? != get(&g, "commodity")?
            || get(&f, "unit")? != get(&g, "unit")?
            || date(&f, "through")? != through
        {
            return Err(invalid(
                "site ownership, commodity, unit and remaining period must match the declared scope",
            ));
        }
        let goal = qty(&f, "target")? * share;
        let base = qty(&f, "plan")?;
        let max = qty(&f, "maximum")?;
        let by = date(&f, "act_by")?;
        if max < base || by > through {
            return Err(invalid(
                "site maximum below plan or action deadline after the reporting interval",
            ));
        }
        let usable = if by < as_of { base } else { max };
        goals += goal;
        plan += base * share;
        offsets.push(SiteUplift {
            id,
            act_by: by,
            interest_bp: share,
            project_units: usable - base,
        });
        c.rows.push(vec![
            id.into(),
            share.to_string(),
            fraction(goal, 10000)?,
            fraction(base * share, 10000)?,
            fraction(usable * share, 10000)?,
            by.into(),
            get(&f, "constraint")?.into(),
        ]);
    }
    if seen.len() < 2 || target != goals {
        return Err(invalid(
            "group target must equal the attributable allocations across at least two distinct sites",
        ));
    }
    let additional = if let Some(limit) = shared_capacity {
        offsets.sort_unstable_by_key(|site| {
            (Reverse(site.interest_bp), Reverse(site.act_by), site.id)
        });
        maximum_shared_uplift(&offsets, limit)
    } else {
        offsets
            .iter()
            .map(|site| site.project_units * site.interest_bp)
            .sum()
    };
    let capacity = plan + additional;
    c.findings.push(format!("{} {} attributable through {through}. Group target {}; current plan {}; remaining net increase needed {}; maximum additional output before deadlines {}.",get(&g,"commodity")?,get(&g,"unit")?,fraction(target,10000)?,fraction(plan,10000)?,fraction((target-plan).max(0),10000)?,fraction(capacity-plan,10000)?));
    if let Some(limit) = shared_capacity {
        c.findings.push(format!(
            "Shared limit above existing site plans: {limit} {} on a 100%-project basis.",
            get(&g, "unit")?
        ));
    }
    c.findings.push(if capacity<target {format!("Even all admitted offsets leave a group shortfall of {}.",fraction(target-capacity,10000)?)} else {"Declared site bounds allow enough aggregate output. This is conditional on the stated simultaneous capacity basis.".into()});
    if let Some(limit) = shared_capacity {
        show_shared_target_plan(
            &mut c,
            &offsets,
            (target - plan).max(0),
            limit,
            get(&g, "unit")?,
            review,
        )?;
    }
    if capacity >= target {
        for site in &offsets {
            let SiteUplift {
                id,
                act_by,
                interest_bp,
                project_units,
            } = site;
            if let Some(limit) = shared_capacity {
                let others = offsets.iter().filter(|other| other.id != *id);
                let without = plan + maximum_shared_uplift(others, limit);
                if without < target {
                    c.findings.push(format!(
                        "{id} is required. Without its uplift, the attributable maximum is {} and the group is short by {}. Decision deadline {act_by}.",
                        fraction(without, 10000)?,
                        fraction(target - without, 10000)?
                    ));
                }
                continue;
            }
            let indispensable = target - (capacity - project_units * interest_bp);
            if indispensable > 0 {
                c.findings.push(format!("{id} must supply at least {} above its baseline even if all other sites reach their bounds. Decision deadline {act_by}.", fraction(indispensable,10000)?));
            }
        }
    }
    c.findings.push(format!(
        "Simultaneous capacity basis: {}.",
        get(&g, "common_capacity_basis")?
    ));
    Ok(c)
}

fn project_estimates(doc: &TomlDoc, as_of: &str) -> Result<Card> {
    tables(doc, &["cohort", "project"])?;
    let cohort = row_fields(
        table(doc, "cohort")?,
        &["holdout", "comparable_scope", "price_basis"],
        as_of,
    )?;
    let held = get(&cohort, "holdout")?;
    let mut seen = BTreeSet::new();
    let mut records = Vec::new();
    for row in doc.rows_of("project") {
        let f = row_fields(
            row,
            &[
                "id",
                "approved_on",
                "approved_usd",
                "status",
                "comparable_actual_usd",
                "scope_bridge",
            ],
            as_of,
        )?;
        let id = get(&f, "id")?;
        distinct(&mut seen, id)?;
        let estimate = qty(&f, "approved_usd")?;
        let approved = date(&f, "approved_on")?;
        let known = date(&f, "known_on")?;
        let status = get(&f, "status")?;
        if estimate == 0 || approved > known {
            return Err(invalid(
                "approval must have a positive baseline and precede source availability",
            ));
        }
        let actual = match status {
            "completed" if known > approved => Some(qty(&f, "comparable_actual_usd")?),
            "cancelled" | "scope_changed" | "unresolved"
                if get(&f, "comparable_actual_usd")? == "unknown" =>
            {
                None
            }
            _ => {
                return Err(invalid(
                    "completed outcomes need a subsequent comparable actual; cancelled, changed or unresolved records require unknown",
                ));
            }
        };
        records.push((
            id,
            approved,
            known,
            estimate,
            actual,
            status,
            get(&f, "scope_bridge")?,
        ));
    }
    let &(_, cut, _, estimate, observed, _, _) = records
        .iter()
        .find(|r| r.0 == held)
        .ok_or_else(|| invalid("holdout absent from cohort"))?;
    if date(&cohort, "known_on")? > cut {
        return Err(invalid(
            "cohort definition was unavailable at holdout approval",
        ));
    }
    if records.iter().any(|r| r.1 > cut) {
        return Err(invalid(
            "holdout must be a latest decision in the supplied cohort",
        ));
    }
    let mut c = Card::new(&[
        "Project",
        "Approved",
        "Outcome available",
        "Approved USD",
        "Comparable actual USD",
        "Status",
        "Use",
        "Scope bridge",
    ]);
    let mut ratios = Vec::new();
    for (id, approved, known, base, actual, status, bridge) in &records {
        let usage = if *id == held {
            "holdout"
        } else if *known >= cut {
            "unavailable before holdout"
        } else if let Some(a) = actual {
            ratios.push((*a, *base));
            "comparable completed"
        } else {
            status
        };
        c.rows.push(vec![
            id.to_string(),
            approved.to_string(),
            known.to_string(),
            base.to_string(),
            actual.map_or_else(|| "unknown".into(), |x| x.to_string()),
            status.to_string(),
            usage.to_string(),
            bridge.to_string(),
        ]);
    }
    c.findings.push(format!("{} approved projects; {} comparable outcomes available strictly before {cut}. Holdout {held}. Price basis {}. Scope {}.",records.len(),ratios.len(),get(&cohort,"price_basis")?,get(&cohort,"comparable_scope")?));
    if ratios.is_empty() {
        c.findings.push("Comparable adjustment unavailable.".into());
    } else {
        // Use the empirical lower median ratio for both odd and even sample sizes.
        ratios.sort_by(|(a, b), (x, y)| (a * y).cmp(&(x * b)));
        let (n, d) = ratios[(ratios.len() - 1) / 2];
        c.findings.push(format!(
            "Lower median actual / approval {}. Holdout original {estimate} USD; adjusted {} USD.",
            fraction(n, d)?,
            fraction(estimate * n, d)?
        ));
        if let Some(actual) = observed {
            let original = (estimate - actual).abs();
            let corrected = (estimate * n - actual * d).abs();
            c.findings.push(format!("Held-out absolute error: original {original} USD; adjusted {} USD. One comparison, uncalibrated.",fraction(corrected,d)?));
        } else {
            c.findings
                .push("Held-out realized error unavailable.".into());
        }
    }
    Ok(c)
}

include!("../../../xtask/testdata/cli/capital_executive_tests.rs");
