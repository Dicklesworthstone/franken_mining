//! DESIGN: Read one declared stock worksheet and render the existing Bullion valuation.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_acctpack::{
    NrvCheck, NrvRecovery, NrvTerms, PriceBasis, ReclaimRecovery, SaleableMetal, StockValuation,
    ValuationTerms, value_stocks,
};
use fmine_calib::record::format_utc;
use fmine_claim::{
    AdditivityClass, Claim, ClaimId, Confidentiality, Representation, SpatialSupport,
};
use fmine_core::{anchor::SourceAnchor, hash::sha256};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, Refusal, RefusalCode};
use fmine_flow::balance::ExtensiveQuantities;
use fmine_metalacct::{AccountOpening, Movement, Route, StockBasis, StockClass, StockInput};
use fmine_recon::stockpile::{MetallurgicalStateRequest, SulfurDegradationCard};
use fmine_registry::toml_subset::{TomlField, TomlValue, parse_subset};
use fmine_time::NS_PER_SEC;
use fmine_units::{Currency, ExactQty, Money, Qty};

use crate::{Envelope, NextAction, json_string, worksheet_input};

pub(crate) const VERB: &str = "metrics stock-value";
pub(crate) const USAGE: &str = "metrics stock-value --input <worksheet.toml>";
const SCHEMA: &str = "fmine.stock-value.v1";
const BOUNDARY: &str = "Internal valuation from declared inputs. Modeled recovery is conditional and uncalibrated. Posting authority stays with the controller.";
const SCALE: ExactQty = ExactQty::from_integer(Money::SCALE);
const MAX_RECLAIM_OPTIONS: usize = 32;
pub(crate) const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"schema":"fmine.stock-value.v1","command":"metrics stock-value --input <worksheet.toml>","input":"One UTF-8 TOML worksheet up to 1 MiB. One declared element and USD. UTC Unix nanoseconds are integer timestamps. Quantities, USD and fractions are quoted exact decimals.","fields":["schema","site","element","currency","start_ns","end_ns","ownership"],"ownership":"project_total or attributable with explicit interest fraction; all quantities and costs already use this basis","opening":["id","class","dry_t","water_t","contained_kg","opening_usd"],"movement":["id","route","from","to","at_ns","dry_t","water_t","contained_kg"],"routes":"receipt, transfer or issue; only receipt requires receipt_usd. Preserve posting order for ties.","#,
    r#""valuation":["account","policy_revision","price_basis","price_usd_per_kg","completion_usd","selling_usd","recovery"],"price_basis":"expected_selling or policy_long_term_stockpile","declared_recovery":["recoverable_kg"],"scheduled_recovery":["reclaim_at_ns","card_id","ore_type","stot_pct_mean","stot_pct_sd","sulfide_s_pct_mean","corg_pct_mean","exposure_days","oxidation_rate_per_day","l1_max_stot_pct","l2_max_stot_pct","recovery_l1","recovery_l2","recovery_l3","oxidation_penalty_per_unit"],"#,
    r#""reclaim_option":{"fields":["id","account","reclaim_at_ns"],"rules":"Up to 32 separate options with unique IDs and unique instants per account, each differing from its scheduled baseline. Each option varies that account's time against the same close, card, prices and costs. A date that precedes the close, exceeds the card domain or fails exact valuation or comparison returns status refused without values. Check status on each row."},"output":"Exact amounts with 10,000 minor units per USD, whole custody close before costing, optional NRV, outward-rounded reclaim bounds and carrying-cost coverage, source hash and claim IDs","carrying_cost_coverage":["covers_carrying_cost","below_carrying_cost","coverage_uncertain"],"example":"tests/stocks/reclaim_value.toml"}"#,
);

pub(crate) fn parse(words: &[String]) -> Result<PathBuf, String> {
    match words {
        [group, command, flag, path]
            if group == "metrics"
                && command == "stock-value"
                && flag == "--input"
                && !path.trim().is_empty()
                && !path.starts_with("--") =>
        {
            Ok(path.into())
        }
        _ => Err(USAGE.into()),
    }
}

fn invalid(what: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::UndeclaredUnitBasisOrTz107, what)
}

struct Fields<'a> {
    label: String,
    entries: BTreeMap<&'a str, &'a TomlValue>,
}

impl<'a> Fields<'a> {
    fn new(label: String, entries: &'a [TomlField]) -> Self {
        Self {
            label,
            entries: entries
                .iter()
                .map(|field| (field.key.as_str(), &field.value))
                .collect(),
        }
    }

    fn bad_field(&self, key: &str, expected: &str) -> Refusal {
        invalid(format!("{} requires {key} as {expected}", self.label))
    }

    fn text(&mut self, key: &str) -> Result<&'a str, Refusal> {
        match self.entries.remove(key) {
            Some(TomlValue::Str(text))
                if !text.is_empty()
                    && text.trim() == text
                    && !text.chars().any(char::is_control) =>
            {
                Ok(text)
            }
            _ => Err(self.bad_field(key, "a nonblank quoted string")),
        }
    }

    fn instant(&mut self, key: &str) -> Result<i64, Refusal> {
        match self.entries.remove(key) {
            Some(TomlValue::Int(ns)) => Ok(*ns),
            _ => Err(self.bad_field(key, "an integer UTC Unix nanosecond")),
        }
    }

    fn quantity(&mut self, key: &str) -> Result<ExactQty, Refusal> {
        ExactQty::from_decimal_str(self.text(key)?)
            .map_err(|_| self.bad_field(key, "an exact decimal"))
    }

    fn model_input(&mut self, key: &str, maximum: Option<i128>) -> Result<ExactQty, Refusal> {
        let exact = self.quantity(key)?;
        let projected = exact.to_f64();
        if !projected.is_finite() || exact.signum() < 0 || (exact.signum() != 0 && projected == 0.0)
        {
            return Err(self.bad_field(key, "a representable model parameter"));
        }
        if let Some(maximum) = maximum {
            let order = exact
                .checked_cmp(ExactQty::from_integer(maximum))
                .map_err(|_| self.bad_field(key, "a model parameter within numeric range"))?;
            if order.is_gt() {
                return Err(
                    self.bad_field(key, "a model parameter inside its exact physical bounds")
                );
            }
        }
        Ok(exact)
    }

    fn money(&mut self, key: &str) -> Result<Money, Refusal> {
        let minor = self
            .quantity(key)?
            .checked_mul(SCALE)
            .map_err(|_| self.bad_field(key, "a representable USD amount"))?;
        if minor.den() != 1 || minor.signum() < 0 {
            return Err(self.bad_field(key, "nonnegative USD in exact 0.0001 units"));
        }
        Ok(Money::from_minor(Currency::USD, minor.num()))
    }

    fn masses(&mut self, element: &str) -> Result<ExtensiveQuantities, Refusal> {
        ExtensiveQuantities::new(
            self.quantity("dry_t")?,
            self.quantity("water_t")?,
            BTreeMap::from([(element.into(), self.quantity("contained_kg")?)]),
        )
        .map_err(|error| error.to_refusal())
    }

    fn finish(self) -> Result<(), Refusal> {
        if let Some(key) = self.entries.keys().next() {
            return Err(invalid(format!(
                "{} has unsupported field {key}",
                self.label
            )));
        }
        Ok(())
    }
}

fn stock_class(value: &str) -> Result<StockClass, Refusal> {
    Ok(match value {
        "run_of_mine" => StockClass::RunOfMine,
        "stockpile" => StockClass::Stockpile,
        "heap" => StockClass::Heap,
        "circuit" => StockClass::Circuit,
        "dore" => StockClass::Dore,
        "concentrate" => StockClass::Concentrate,
        "cathode" => StockClass::Cathode,
        "supplies" => StockClass::Supplies,
        _ => return Err(invalid(format!("unknown opening stock class {value}"))),
    })
}

fn recovery(row: &mut Fields<'_>, account: &str) -> Result<NrvRecovery, Refusal> {
    match row.text("recovery")? {
        "declared" => Ok(NrvRecovery::DeclaredKg(row.quantity("recoverable_kg")?)),
        "scheduled" => {
            let stot = row.model_input("stot_pct_mean", Some(100))?;
            let sulfide = row.model_input("sulfide_s_pct_mean", Some(100))?;
            if sulfide
                .checked_cmp(stot)
                .map_err(|_| invalid("sulphur comparison overflows"))?
                .is_gt()
            {
                return Err(invalid("sulphide sulphur cannot exceed total sulphur"));
            }
            Ok(NrvRecovery::AtReclaim(ReclaimRecovery {
                reclaim_at_ns: row.instant("reclaim_at_ns")?,
                metallurgy: MetallurgicalStateRequest {
                    stockpile_id: account.into(),
                    stot_pct_mean: Qty::new(stot.to_f64()),
                    stot_pct_sd: Qty::new(row.model_input("stot_pct_sd", None)?.to_f64()),
                    sulfide_s_pct_mean: Qty::new(sulfide.to_f64()),
                    corg_pct_mean: Qty::new(row.model_input("corg_pct_mean", Some(100))?.to_f64()),
                    exposure_days: Qty::new(row.model_input("exposure_days", None)?.to_f64()),
                    oxidation_rate_per_day: Qty::new(
                        row.model_input("oxidation_rate_per_day", None)?.to_f64(),
                    ),
                    card: SulfurDegradationCard {
                        card_id: row.text("card_id")?.into(),
                        ore_type: row.text("ore_type")?.into(),
                        l1_max_stot_pct: Qty::new(
                            row.model_input("l1_max_stot_pct", Some(100))?.to_f64(),
                        ),
                        l2_max_stot_pct: Qty::new(
                            row.model_input("l2_max_stot_pct", Some(100))?.to_f64(),
                        ),
                        recovery_l1: Qty::new(row.model_input("recovery_l1", Some(1))?.to_f64()),
                        recovery_l2: Qty::new(row.model_input("recovery_l2", Some(1))?.to_f64()),
                        recovery_l3: Qty::new(row.model_input("recovery_l3", Some(1))?.to_f64()),
                        oxidation_penalty_per_unit: Qty::new(
                            row.model_input("oxidation_penalty_per_unit", None)?
                                .to_f64(),
                        ),
                    },
                },
            }))
        }
        _ => Err(invalid("recovery must be declared or scheduled")),
    }
}

fn bound<T>(metric: &str, value: T, tag: &str, source: SourceAnchor, coverage: &str) -> Claim<T> {
    let source = SourceAnchor::new(source.artifact_path, source.artifact_sha256, coverage);
    Claim::new(
        metric,
        value,
        tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        Confidentiality::internal(),
        vec![],
        vec![],
        vec![source],
    )
}

#[derive(Debug)]
struct WorksheetValuation {
    element: String,
    claim: Claim<StockValuation>,
    reclaim_options: Vec<ReclaimOptionResult>,
}

#[derive(Debug)]
struct ReclaimOption {
    id: String,
    account: String,
    at_ns: i64,
    line: usize,
}

#[derive(Debug)]
struct ReclaimOptionValue {
    nrv: NrvCheck,
    delta_nrv_minor: ExactQty,
    claim_id: ClaimId,
}

#[derive(Debug)]
struct ReclaimOptionResult {
    option: ReclaimOption,
    terms_claim_id: ClaimId,
    value: Result<ReclaimOptionValue, Refusal>,
}

fn value_reclaim_options(
    stock: &Claim<StockInput>,
    terms: &Claim<ValuationTerms>,
    baseline: &StockValuation,
    element: &str,
    options: Vec<ReclaimOption>,
    source: &SourceAnchor,
) -> Result<Vec<ReclaimOptionResult>, Refusal> {
    let mut ids = BTreeSet::new();
    let mut instants = BTreeSet::new();
    let mut values = Vec::with_capacity(options.len());
    for option in options {
        if !ids.insert(option.id.clone())
            || !instants.insert((option.account.clone(), option.at_ns))
        {
            return Err(invalid(format!(
                "duplicate reclaim option or account time at line {}",
                option.line
            )));
        }
        let unsupported = || {
            Refusal::new(
                RefusalCode::SupportMismatch102,
                format!(
                    "reclaim option {} requires scheduled baseline recovery for {}",
                    option.id, option.account
                ),
            )
        };
        let mut changed_terms = terms.value.clone();
        let quote = changed_terms
            .nrv_by_account
            .get_mut(&option.account)
            .and_then(|account| account.metals.get_mut(element))
            .ok_or_else(unsupported)?;
        let NrvRecovery::AtReclaim(recovery) = &mut quote.recovery else {
            return Err(unsupported());
        };
        if recovery.reclaim_at_ns == option.at_ns {
            return Err(invalid(format!(
                "reclaim option {} repeats the baseline instant",
                option.id
            )));
        }
        let price_minor_per_kg = ExactQty::from_integer(quote.price_per_kg.minor);
        recovery.reclaim_at_ns = option.at_ns;
        let tag = changed_terms.canonical_tag();
        let changed_terms = bound(
            fmine_acctpack::TERMS_METRIC,
            changed_terms,
            &tag,
            source.clone(),
            &format!(
                "worksheet: valuation terms and reclaim option at line {}",
                option.line
            ),
        );
        let result = match value_stocks(stock, &changed_terms) {
            Ok(result) => result,
            // DESIGN: The baseline has already passed, and the only changed input is this date.
            Err(refusal)
                if [
                    RefusalCode::SupportMismatch102,
                    RefusalCode::OutsidePhysicalDomain109,
                    RefusalCode::NumericalCertificateFailed207,
                ]
                .iter()
                .any(|code| refusal.code == code.spec().code) =>
            {
                values.push(ReclaimOptionResult {
                    option,
                    terms_claim_id: changed_terms.claim_id,
                    value: Err(refusal),
                });
                continue;
            }
            Err(refusal) => return Err(refusal),
        };
        let mut accounts = result.value.accounts;
        let base = baseline
            .accounts
            .get(&option.account)
            .ok_or_else(unsupported)?;
        let changed = accounts.remove(&option.account).ok_or_else(unsupported)?;
        let nrv = changed.nrv.ok_or_else(unsupported)?;
        let base_nrv = base.nrv.as_ref().ok_or_else(unsupported)?;
        if changed.carrying_minor != base.carrying_minor {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "reclaim timing changed carrying cost",
            ));
        }
        let value = nrv
            .nrv_minor
            .checked_sub(base_nrv.nrv_minor)
            .or_else(|overflow| {
                let (Some(recovery), Some(base_recovery)) = (
                    nrv.reclaim_by_element.get(element),
                    base_nrv.reclaim_by_element.get(element),
                ) else {
                    return Err(overflow);
                };
                // DESIGN: Only this element's recovery changes. Cancel fixed costs before
                // multiplying by the unchanged quote to avoid oversized money intermediates.
                recovery
                    .recoverable_kg
                    .checked_sub(base_recovery.recoverable_kg)?
                    .checked_mul(price_minor_per_kg)
            })
            .map(|delta_nrv_minor| ReclaimOptionValue {
                nrv,
                delta_nrv_minor,
                claim_id: result.claim_id,
            })
            .map_err(|error| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("cannot represent the NRV change from the scheduled baseline: {error}"),
                )
            });
        values.push(ReclaimOptionResult {
            option,
            terms_claim_id: changed_terms.claim_id,
            value,
        });
    }
    Ok(values)
}

fn evaluate(text: &str, source: &SourceAnchor) -> Result<WorksheetValuation, Refusal> {
    if sha256(text.as_bytes()).0 != source.artifact_sha256 {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "stock worksheet differs from retained SHA-256",
        ));
    }
    let doc = parse_subset(text).map_err(|error| invalid(error.to_string()))?;
    let mut top = Fields::new("stock worksheet".into(), &doc.top);
    if top.text("schema")? != SCHEMA || top.text("currency")? != "USD" {
        return Err(invalid(
            "stock worksheet requires fmine.stock-value.v1 and USD",
        ));
    }
    let element = top.text("element")?;
    let basis = match top.text("ownership")? {
        "project_total" => StockBasis::ProjectTotal,
        "attributable" => StockBasis::Attributable {
            interest: top.quantity("interest")?,
        },
        _ => return Err(invalid("ownership must be project_total or attributable")),
    };
    let mut stock = StockInput {
        site: top.text("site")?.into(),
        basis,
        start_ns: top.instant("start_ns")?,
        end_ns: top.instant("end_ns")?,
        tracked_elements: BTreeSet::from([element.into()]),
        openings: BTreeMap::new(),
        movements: Vec::new(),
    };
    top.finish()?;
    let mut opening_costs = BTreeMap::new();
    let mut receipt_costs = BTreeMap::new();
    let mut nrv_by_account = BTreeMap::new();
    let mut reclaim_options = Vec::new();
    for section in &doc.rows {
        let mut row = Fields::new(
            format!("{} line {}", section.table, section.line),
            &section.fields,
        );
        match section.table.as_str() {
            "opening" => {
                let id = row.text("id")?;
                let opening = AccountOpening {
                    class: stock_class(row.text("class")?)?,
                    quantity: row.masses(element)?,
                };
                if stock.openings.insert(id.into(), opening).is_some() {
                    return Err(invalid(format!("duplicate opening account {id}")));
                }
                opening_costs.insert(id.into(), row.money("opening_usd")?);
            }
            "movement" => {
                let id = row.text("id")?;
                let from = row.text("from")?.to_owned();
                let to = row.text("to")?.to_owned();
                let route = match row.text("route")? {
                    "receipt" => {
                        if receipt_costs
                            .insert(id.into(), row.money("receipt_usd")?)
                            .is_some()
                        {
                            return Err(invalid(format!("duplicate receipt {id}")));
                        }
                        Route::Receipt {
                            source: from,
                            into: to,
                        }
                    }
                    "transfer" => Route::Transfer { from, into: to },
                    "issue" => Route::Issue {
                        from,
                        destination: to,
                    },
                    _ => return Err(invalid("route must be receipt, transfer or issue")),
                };
                stock.movements.push(Movement {
                    id: id.into(),
                    at_ns: row.instant("at_ns")?,
                    route,
                    quantity: row.masses(element)?,
                });
            }
            "valuation" => {
                let account = row.text("account")?;
                let price_basis = match row.text("price_basis")? {
                    "expected_selling" => PriceBasis::ExpectedSelling,
                    "policy_long_term_stockpile" => PriceBasis::PolicyLongTermStockpile,
                    _ => return Err(invalid("unknown valuation price basis")),
                };
                let quote = SaleableMetal {
                    recovery: recovery(&mut row, account)?,
                    price_per_kg: row.money("price_usd_per_kg")?,
                };
                let terms = NrvTerms {
                    policy_revision: row.text("policy_revision")?.into(),
                    price_basis,
                    metals: BTreeMap::from([(element.into(), quote)]),
                    completion_cost: row.money("completion_usd")?,
                    selling_cost: row.money("selling_usd")?,
                };
                if nrv_by_account.insert(account.into(), terms).is_some() {
                    return Err(invalid(format!("duplicate valuation for {account}")));
                }
            }
            "reclaim_option" => {
                if reclaim_options.len() == MAX_RECLAIM_OPTIONS {
                    return Err(invalid(format!(
                        "at most {MAX_RECLAIM_OPTIONS} reclaim options are supported"
                    )));
                }
                reclaim_options.push(ReclaimOption {
                    id: row.text("id")?.into(),
                    account: row.text("account")?.into(),
                    at_ns: row.instant("reclaim_at_ns")?,
                    line: section.line,
                });
            }
            _ => {
                return Err(invalid(format!(
                    "unsupported stock worksheet section {}",
                    section.table
                )));
            }
        }
        row.finish()?;
    }
    let tag = stock.canonical_tag();
    let stock = bound(
        fmine_metalacct::INPUT_METRIC,
        stock,
        &tag,
        source.clone(),
        "worksheet: physical openings and movements",
    );
    let terms = ValuationTerms {
        stock_source: stock.claim_id,
        currency: Currency::USD,
        opening_costs,
        receipt_costs,
        nrv_by_account,
    };
    let tag = terms.canonical_tag();
    let terms = bound(
        fmine_acctpack::TERMS_METRIC,
        terms,
        &tag,
        source.clone(),
        "worksheet: opening/receipt costs and valuation terms",
    );
    let claim = value_stocks(&stock, &terms)?;
    let reclaim_options = value_reclaim_options(
        &stock,
        &terms,
        &claim.value,
        element,
        reclaim_options,
        source,
    )?;
    Ok(WorksheetValuation {
        element: element.into(),
        claim,
        reclaim_options,
    })
}

fn exact_text(value: ExactQty) -> String {
    if value.den() == 1 {
        value.num().to_string()
    } else {
        format!("{}/{}", value.num(), value.den())
    }
}

fn exact_json(value: ExactQty) -> String {
    json_string(&exact_text(value))
}

fn usd(value: ExactQty) -> String {
    let Ok(amount) = value.checked_div(SCALE) else {
        return format!("{} × 0.0001", exact_text(value));
    };
    let denominator = amount.den().unsigned_abs();
    let mut factors = denominator;
    for prime in [2, 5] {
        while factors.is_multiple_of(prime) {
            factors /= prime;
        }
    }
    if factors != 1 {
        return exact_text(amount);
    }
    let magnitude = amount.num().unsigned_abs();
    let sign = if amount.signum() < 0 { "-" } else { "" };
    let mut text = format!("{sign}{}", magnitude / denominator);
    let mut remainder = magnitude % denominator;
    if remainder != 0 {
        text.push('.');
    }
    while remainder != 0 {
        let Some(shifted) = remainder.checked_mul(10) else {
            return exact_text(amount);
        };
        text.push(char::from(b'0' + (shifted / denominator) as u8));
        remainder = shifted % denominator;
    }
    text
}

fn nrv_json(check: &NrvCheck) -> String {
    let modeled = check.reclaim_by_element.iter().map(|(element, estimate)| {
        format!(r#"{{"element":{},"card_id":{},"reclaim_at_ns":"{}","expected_fraction":{},"fraction_sd":{},"fraction_range":[{},{}],"recoverable_kg":{}}}"#,
            json_string(element), json_string(&estimate.card_id), estimate.reclaim_at_ns,
            exact_json(estimate.expected_fraction), exact_json(estimate.fraction_sd),
            exact_json(estimate.fraction_range[0]), exact_json(estimate.fraction_range[1]), exact_json(estimate.recoverable_kg))
    }).collect::<Vec<_>>().join(",");
    let bounds = check.reclaim_bounds.as_ref().map_or_else(
        || "null".into(),
        |bounds| {
            format!(
                r#"{{"reclaim_at_ns":"{}","nrv_minor":[{},{}],"headroom_minor":[{},{}],"carrying_cost_coverage":"{}"}}"#,
                bounds.reclaim_at_ns,
                exact_json(bounds.nrv_minor[0]),
                exact_json(bounds.nrv_minor[1]),
                exact_json(bounds.headroom_minor[0]),
                exact_json(bounds.headroom_minor[1]),
                carrying_cost_coverage(bounds.headroom_minor).0
            )
        },
    );
    format!(
        r#"{{"policy_revision":{},"price_basis":{},"gross_proceeds_minor":{},"completion_minor":{},"selling_minor":{},"nrv_minor":{},"headroom_minor":{},"cost_minor_per_recoverable_troy_oz":{},"recoveries":[{modeled}],"reclaim_bounds":{bounds}}}"#,
        json_string(&check.policy_revision),
        json_string(match check.price_basis {
            PriceBasis::ExpectedSelling => "expected_selling",
            PriceBasis::PolicyLongTermStockpile => "policy_long_term_stockpile",
        }),
        exact_json(check.gross_proceeds_minor),
        exact_json(check.completion_minor),
        exact_json(check.selling_minor),
        exact_json(check.nrv_minor),
        exact_json(check.headroom_minor),
        check
            .cost_minor_per_recoverable_troy_oz
            .map_or_else(|| "null".into(), exact_json)
    )
}

fn utc_time(ns: i64) -> String {
    let seconds = format_utc(ns.div_euclid(NS_PER_SEC));
    let fraction = ns.rem_euclid(NS_PER_SEC);
    if fraction != 0
        && let Some(prefix) = seconds.strip_suffix('Z')
    {
        return format!("{prefix}.{fraction:09}Z");
    }
    seconds
}

fn headroom_range(check: &NrvCheck) -> String {
    check.reclaim_bounds.as_ref().map_or_else(
        || "—".into(),
        |bounds| {
            format!(
                "{} to {}",
                usd(bounds.headroom_minor[0]),
                usd(bounds.headroom_minor[1])
            )
        },
    )
}

fn carrying_cost_coverage([low, high]: [ExactQty; 2]) -> (&'static str, &'static str) {
    if low.signum() >= 0 {
        ("covers_carrying_cost", "Covers carrying cost")
    } else if high.signum() < 0 {
        ("below_carrying_cost", "Below carrying cost")
    } else {
        ("coverage_uncertain", "Coverage uncertain")
    }
}

fn coverage_text(check: &NrvCheck) -> &'static str {
    check.reclaim_bounds.as_ref().map_or("—", |bounds| {
        carrying_cost_coverage(bounds.headroom_minor).1
    })
}

fn render_reclaim_options(options: &[ReclaimOptionResult], markdown: &mut String) -> String {
    if options.is_empty() {
        return String::new();
    }
    markdown.push_str("\n## Reclaim timing options\n\nAll options use the worksheet’s stock close, prices and costs.\n\n| Option | Account | Reclaim (UTC) | NRV (USD) | NRV change (USD) | Headroom (USD) | Headroom range (USD) | Modeled carrying-cost coverage |\n|---|---|---|---:|---:|---:|---:|---|\n");
    let mut json = Vec::with_capacity(options.len());
    for result in options {
        let option = &result.option;
        let row = format!(
            r#""id":{},"account":{},"reclaim_at_ns":"{}""#,
            json_string(&option.id),
            json_string(&option.account),
            option.at_ns
        );
        let id = worksheet_input::markdown_cell(&option.id);
        let account = worksheet_input::markdown_cell(&option.account);
        let instant = utc_time(option.at_ns);
        let terms_id = json_string(&result.terms_claim_id.to_string());
        let value = match &result.value {
            Ok(value) => value,
            Err(refusal) => {
                let _ = writeln!(
                    markdown,
                    "| {id} | {account} | {instant} | — | — | — | — | Refused ({}) {}. {} |",
                    refusal.code,
                    worksheet_input::markdown_cell(refusal.what.trim_end_matches('.')),
                    worksheet_input::markdown_cell(refusal.fix)
                );
                json.push(format!(r#"{{{row},"status":"refused","terms_claim_id":{terms_id},"refusal":{{"code":{},"what":{},"fix":{}}}}}"#,
                    json_string(refusal.code), json_string(&refusal.what), json_string(refusal.fix)));
                continue;
            }
        };
        let nrv = &value.nrv;
        let _ = writeln!(
            markdown,
            "| {id} | {account} | {instant} | {} | {} | {} | {} | {} |",
            usd(nrv.nrv_minor),
            usd(value.delta_nrv_minor),
            usd(nrv.headroom_minor),
            headroom_range(nrv),
            coverage_text(nrv)
        );
        json.push(format!(r#"{{{row},"delta_nrv_minor":{},"status":"valued","claim_id":{},"terms_claim_id":{terms_id},"nrv":{}}}"#,
            exact_json(value.delta_nrv_minor), json_string(&value.claim_id.to_string()), nrv_json(nrv)));
    }
    format!(",\"reclaim_options\":[{}]", json.join(","))
}

fn render(worksheet: &WorksheetValuation, source: &SourceAnchor, source_bytes: usize) -> Envelope {
    let result = &worksheet.claim;
    let value = &result.value;
    let (ownership, interest) = match value.basis {
        StockBasis::ProjectTotal => ("project_total", None),
        StockBasis::Attributable { interest } => ("attributable", Some(interest)),
    };
    let mut markdown = format!(
        "# Stock valuation for {}\n\nValued element is {}. Ownership is {}{}. The stock close is {}.\n\n| Account | Carrying cost (USD) | NRV (USD) | Headroom (USD) | Reclaim headroom range (USD) | Reclaim (UTC) | Modeled carrying-cost coverage |\n|---|---:|---:|---:|---:|---|---|\n",
        worksheet_input::markdown_cell(&value.site),
        worksheet_input::markdown_cell(&worksheet.element),
        ownership,
        interest.map_or_else(String::new, |i| format!(" at interest {}", exact_text(i))),
        utc_time(value.end_ns)
    );
    let mut accounts = Vec::new();
    for (id, account) in &value.accounts {
        let cell = worksheet_input::markdown_cell(id);
        let carrying = usd(account.carrying_minor);
        let nrv = if let Some(check) = &account.nrv {
            let range = headroom_range(check);
            let reclaim_time = check
                .reclaim_bounds
                .as_ref()
                .map_or_else(|| "—".into(), |bounds| utc_time(bounds.reclaim_at_ns));
            let _ = writeln!(
                &mut markdown,
                "| {cell} | {carrying} | {} | {} | {range} | {reclaim_time} | {} |",
                usd(check.nrv_minor),
                usd(check.headroom_minor),
                coverage_text(check)
            );
            nrv_json(check)
        } else {
            let _ = writeln!(&mut markdown, "| {cell} | {carrying} | — | — | — | — | — |");
            "null".into()
        };
        accounts.push(format!(
            r#"{{"id":{},"carrying_minor":{},"nrv":{nrv}}}"#,
            json_string(id),
            exact_json(account.carrying_minor)
        ));
    }
    let options = render_reclaim_options(&worksheet.reclaim_options, &mut markdown);
    let _ = writeln!(
        &mut markdown,
        "\nClosing cost is USD {}. Issued cost is USD {}.\n\nSource SHA-256 `{}`.\n\n{BOUNDARY}",
        usd(value.closing_cost_minor),
        usd(value.issued_cost_minor),
        fmine_core::Digest32(source.artifact_sha256)
    );
    let parents = result
        .parents
        .iter()
        .map(|id| json_string(&id.to_string()))
        .collect::<Vec<_>>()
        .join(",");
    let payload = format!(
        r#"{{"schema":"{SCHEMA}","site":{},"element":{},"ownership":"{ownership}","interest":{},"start_ns":"{}","end_ns":"{}","currency":"USD","minor_per_usd":10000,"evidence":"assumed","confidentiality":"internal","source":{},"claim_id":{},"parents":[{parents}],"closing_cost_minor":{},"issued_cost_minor":{},"accounts":[{}]{options}}}"#,
        json_string(&value.site),
        json_string(&worksheet.element),
        interest.map_or_else(|| "null".into(), exact_json),
        value.start_ns,
        value.end_ns,
        worksheet_input::source_json(source, source_bytes),
        json_string(&result.claim_id.to_string()),
        exact_json(value.closing_cost_minor),
        exact_json(value.issued_cost_minor),
        accounts.join(",")
    );
    let mut envelope = Envelope::ok(VERB, payload, vec![]);
    let refused = worksheet
        .reclaim_options
        .iter()
        .filter(|row| row.value.is_err())
        .count();
    if refused > 0 {
        envelope.warnings.push(format!(
            "{refused} of {} reclaim options could not be valued. Check each option's status.",
            worksheet.reclaim_options.len()
        ));
    }
    envelope.no_claim = Some(BOUNDARY);
    envelope.rendered_markdown = Some(markdown);
    envelope
}

pub(crate) fn execute(input: &Path, root: &Path) -> Envelope {
    let run = || {
        let (text, source) =
            worksheet_input::read(&root.join(input), "stock worksheet", 1024 * 1024)?;
        Ok(render(&evaluate(&text, &source)?, &source, text.len()))
    };
    let mut envelope = run().unwrap_or_else(|refusal| Envelope::refused(VERB, refusal, vec![]));
    envelope.next_actions.push(NextAction::new(
        "fmine robot-docs",
        "inspect stock valuation worksheet fields and reclaim coverage rules",
    ));
    envelope
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = include_str!("../../../tests/stocks/reclaim_value.toml");

    fn anchor(text: &str) -> SourceAnchor {
        SourceAnchor::new("synthetic.toml", sha256(text.as_bytes()).0, "worksheet")
    }

    #[test]
    fn worksheet_refuses_invalid_price_basis_fields_source_and_model_boundary() {
        for (from, to, expected) in [
            ("currency = \"USD\"", "currency = \"CAD\"", "FMINE-REF-107"),
            (
                "ownership = \"project_total\"",
                "ownership = \"project_total\"\ninterest = \"0.6\"",
                "FMINE-REF-107",
            ),
            (
                "receipt_usd = \"1100\"",
                "receipt_usd = \"1100.00001\"",
                "FMINE-REF-107",
            ),
            (
                "price_usd_per_kg = \"400\"",
                "wet_price = \"400\"",
                "FMINE-REF-107",
            ),
            (
                "recovery_l1 = \"0.9\"",
                "recovery_l1 = \"1.000000000000000001\"",
                "FMINE-REF-107",
            ),
            (
                "reclaim_at_ns = 1795651200000000000",
                "reclaim_at_ns = 1793491199999999999",
                "FMINE-REF-102",
            ),
        ] {
            let changed = SOURCE.replace(from, to);
            assert_ne!(changed, SOURCE);
            assert_eq!(
                evaluate(&changed, &anchor(&changed)).unwrap_err().code,
                expected,
                "{from}"
            );
        }
        let internal_receipt = SOURCE.replace("from = \"pit\"", "from = \"pile\"");
        let refusal = evaluate(&internal_receipt, &anchor(&internal_receipt)).unwrap_err();
        assert_eq!(refusal.code, "FMINE-REF-107");
        assert!(
            refusal
                .what
                .ends_with(": invalid route for movement receive")
        );
        let mutated = format!("{SOURCE}\n# different bytes\n");
        assert_eq!(
            evaluate(&mutated, &anchor(SOURCE)).unwrap_err().code,
            "FMINE-REF-505"
        );
    }

    #[test]
    fn worksheet_supports_cost_only_and_same_basis_declared_valuation() {
        let (scheduled, _) = SOURCE.split_once("[[reclaim_option]]").unwrap();
        let baseline = evaluate(scheduled, &anchor(scheduled)).unwrap();
        let comparison = evaluate(SOURCE, &anchor(SOURCE)).unwrap();
        assert!(baseline.reclaim_options.is_empty());
        assert_eq!(baseline.claim.value, comparison.claim.value);
        assert_eq!(comparison.reclaim_options.len(), 2);
        assert_ne!(
            comparison.reclaim_options[0]
                .value
                .as_ref()
                .unwrap()
                .claim_id,
            comparison.claim.claim_id
        );
        assert_ne!(
            comparison.reclaim_options[0].terms_claim_id,
            comparison.claim.parents[1]
        );
        let (costs, _) = SOURCE.split_once("[[valuation]]").unwrap();
        let cost_only = evaluate(costs, &anchor(costs)).unwrap().claim;
        assert_eq!(
            cost_only.value.closing_cost_minor,
            ExactQty::from_integer(26_700_000)
        );
        assert!(
            cost_only
                .value
                .accounts
                .values()
                .all(|account| account.nrv.is_none())
        );

        let valuation = "[[valuation]]\naccount = \"pile\"\npolicy_revision = \"synthetic\"\nprice_basis = \"expected_selling\"\nprice_usd_per_kg = \"400\"\ncompletion_usd = \"180\"\nselling_usd = \"30\"\nrecovery = \"declared\"\nrecoverable_kg = \"3\"\n";
        let attributable = costs.replace(
            "ownership = \"project_total\"",
            "ownership = \"attributable\"\ninterest = \"0.6\"",
        );
        let text = format!("{attributable}{valuation}");
        let result = evaluate(&text, &anchor(&text)).unwrap().claim;
        assert_eq!(
            result.value.basis,
            StockBasis::Attributable {
                interest: ExactQty::new(3, 5).unwrap()
            }
        );
        let nrv = result.value.accounts["pile"].nrv.as_ref().unwrap();
        assert_eq!(nrv.nrv_minor, ExactQty::from_integer(9_900_000));
        assert!(nrv.reclaim_bounds.is_none());
        assert_eq!(coverage_text(nrv), "—");
        assert_eq!(result.parents.len(), 2);
        assert_eq!(result.anchors.len(), 2);

        let declared_option = format!(
            "{text}\n[[reclaim_option]]\nid = \"unsupported\"\naccount = \"pile\"\nreclaim_at_ns = 1793923200000000000\n"
        );
        assert_eq!(
            evaluate(&declared_option, &anchor(&declared_option))
                .unwrap_err()
                .code,
            "FMINE-REF-102"
        );
    }

    #[test]
    fn modeled_coverage_respects_both_exact_endpoints() {
        let cases = [
            ([-2, -1], "below_carrying_cost"),
            ([-2, 0], "coverage_uncertain"),
            ([-2, 1], "coverage_uncertain"),
            ([0, 0], "covers_carrying_cost"),
            ([0, 1], "covers_carrying_cost"),
        ];
        for (bounds, expected) in cases {
            assert_eq!(
                carrying_cost_coverage(bounds.map(ExactQty::from_integer)).0,
                expected
            );
        }
    }

    #[test]
    fn worksheet_refuses_ambiguous_or_unsupported_reclaim_options() {
        for (from, to, code) in [
            (
                "id = \"one-hour-later\"",
                "id = \"earlier\"",
                "FMINE-REF-107",
            ),
            (
                "1795654800000000000",
                "1793923200000000000",
                "FMINE-REF-107",
            ),
            (
                "1795654800000000000",
                "1795651200000000000",
                "FMINE-REF-107",
            ),
            (
                "1795654800000000000",
                "1795654800000000000\ncompletion_usd = \"0\"",
                "FMINE-REF-107",
            ),
            (
                "id = \"earlier\"\naccount = \"pile\"",
                "id = \"earlier\"\naccount = \"rom\"",
                "FMINE-REF-102",
            ),
        ] {
            let changed = SOURCE.replace(from, to);
            assert_ne!(changed, SOURCE);
            assert_eq!(
                evaluate(&changed, &anchor(&changed)).unwrap_err().code,
                code,
                "{from}"
            );
        }
    }

    #[test]
    fn render_preserves_subsecond_instants_and_exact_signed_money() {
        assert_eq!(utc_time(-1), "1969-12-31T23:59:59.999999999Z");
        assert_eq!(utc_time(1), "1970-01-01T00:00:00.000000001Z");
        assert_eq!(usd(ExactQty::from_integer(-500)), "-0.05");
        assert_eq!(usd(ExactQty::new(10_000, 3).unwrap()), "1/3");
        assert_eq!(
            usd(ExactQty::new(1_217_333_334, 125).unwrap()),
            "973.8666672"
        );
    }
}
