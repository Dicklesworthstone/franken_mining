//! DESIGN (BD-064/BD-333): exact cost bridges over two admitted gold or copper worksheets.
//! The complete original receipts retain Assumed/Internal evidence and every excluded input.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_core::{Encoder, blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_metrics::definitions::claims::{CostReceipt, CostValue, Treatment};
use fmine_metrics::definitions::{CostUnit, worksheet};
use fmine_metrics::guidance::{Ownership, Period};
use fmine_metrics::lmdi::waterfall::copper::{self, Metric, SalesUnit};
use fmine_metrics::lmdi::waterfall::{GoldCostPeriod, decompose_gold_costs};
use fmine_metrics::lmdi::{Bar, BarPoint, BasisTag, PrintedQty};
use fmine_numerics::exact_feas::Rat;
use fmine_registry::metrics::{MetricFamily, MetricRegistry};
use fmine_units::UnitsError;

use crate::worksheet_input::{markdown_cell as text, read, source_json};
use crate::{Envelope, NextAction, json_string as js};

pub const USAGE: &str = "metrics waterfall --from-worksheet <file.toml> --to-worksheet <file.toml> --definition <registered-cost-id>";
pub const ROBOT_DOCS_JSON: &str = r#"{"command":"metrics waterfall --from-worksheet <file.toml> --to-worksheet <file.toml> --definition <registered-cost-id>","schema":"fmine.copper-waterfall.worksheets.v1","gold_schema":"fmine.gold-waterfall.worksheets.v1","inputs":"Two fmine.cost-worksheet.v1 files using ounces_sold for gold or pounds_sold for copper and the workspace metric registry. Each file is regular UTF-8 and at most 4 MiB.","definition":"Registered CashCost or AllInCost in USD/oz for gold or USD/lb for copper. Both receipts bind the same definition tag.","scope":"Identical issuer, subject, ownership, accounting basis and primary-metal allocation. Periods increase chronologically and have equal length with no overlap.","arithmetic":"Signed included USD contributions and reciprocal sold quantities. The symmetric additive split closes exactly and retains signed costs and deductions.","population":"Every included item and treatment must match across periods. Supply an explicit zero for a counted component with zero cost. Excluded inputs remain visible in both receipts.","units":"Gold rates and effects use USD/oz and copper rates and effects use USD/lb. Denominators use sold units.","evidence":"Both full source-bound cost receipts, worksheet and registry hashes, result digest, every bar dependency and false authority flags. Evidence stays Assumed, Internal and uncalibrated.","limits":"Worksheet decimals are exact declarations. Enclosures describe numerical rounding. The bridge is descriptive accounting arithmetic. Reported-rate fields remain null and physical factors are unavailable in this mode."}"#;

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const COMPONENT_GROUPING: &str = "Each component is the exact sum of signed numerator_usd contributions with the same registered item and treatment in its original receipt. All underlying project, sales and cost Claims remain in that receipt. Excluded inputs stay visible there; no absent included component is filled with zero.";
type Result<T> = std::result::Result<T, Refusal>;

struct BridgeFormat {
    metal: &'static str,
    denominator: CostUnit,
    schema: &'static str,
    mode: &'static str,
    rate_unit: &'static str,
    rate_rule: &'static str,
    rules_version: &'static str,
    magic: [u8; 4],
    no_claim: &'static str,
}

const GOLD: BridgeFormat = BridgeFormat {
    metal: "gold",
    denominator: CostUnit::GoldOunceSold,
    schema: "fmine.gold-waterfall.worksheets.v1",
    mode: "declared_gold_cost_worksheets",
    rate_unit: "usd_per_oz",
    rate_rule: "gold.waterfall.rate_reconciliation",
    rules_version: "gold-additive-waterfall/1",
    magic: *b"GWFL",
    no_claim: "Exact descriptive gold accounting bridge conditional on two declared complete cost populations and one registered definition. Inputs remain Assumed, Internal and uncalibrated. The effects describe arithmetic changes in supplied costs and sold volume.",
};

const COPPER: BridgeFormat = BridgeFormat {
    metal: "copper",
    denominator: CostUnit::CopperPoundSold,
    schema: "fmine.copper-waterfall.worksheets.v1",
    mode: "declared_copper_cost_worksheets",
    rate_unit: "usd_per_lb",
    rate_rule: "copper.waterfall.rate_reconciliation",
    rules_version: copper::RULES_VERSION,
    magic: *b"CWFL",
    no_claim: "Exact descriptive copper accounting bridge conditional on two declared complete cost populations and one registered definition. Inputs remain Assumed, Internal and uncalibrated. No issuer-source authentication, causal attribution, calibrated uncertainty, disclosure eligibility or operating authorization is supplied.",
};

#[derive(Clone, Copy)]
enum WorksheetMetric {
    Gold,
    Copper(Metric),
}

impl WorksheetMetric {
    fn format(self) -> &'static BridgeFormat {
        match self {
            Self::Gold => &GOLD,
            Self::Copper(_) => &COPPER,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub from: PathBuf,
    pub to: PathBuf,
    pub definition: String,
}

pub fn selected(args: &[String]) -> bool {
    args.iter()
        .any(|value| matches!(value.as_str(), "--from-worksheet" | "--to-worksheet"))
}

/// Common output and workspace flags are removed by the main router.
pub fn parse(args: &[String]) -> std::result::Result<Command, String> {
    if args.first().map(String::as_str) != Some("metrics")
        || args.get(1).map(String::as_str) != Some("waterfall")
    {
        return Err(USAGE.into());
    }
    let mut fields = BTreeMap::new();
    let mut index = 2;
    while index < args.len() {
        let flag = args[index].as_str();
        if !matches!(flag, "--from-worksheet" | "--to-worksheet" | "--definition") {
            return Err(format!(
                "worksheet waterfall: unknown or mixed-mode option {flag}; {USAGE}"
            ));
        }
        let value = args
            .get(index + 1)
            .filter(|value| {
                !value.is_empty()
                    && value.trim() == value.as_str()
                    && !value.starts_with("--")
                    && !value.chars().any(char::is_control)
            })
            .ok_or_else(|| format!("worksheet waterfall: missing or invalid value for {flag}"))?;
        if fields.insert(flag, value).is_some() {
            return Err(format!("worksheet waterfall: duplicate {flag}"));
        }
        index += 2;
    }
    let get = |name| {
        fields
            .get(name)
            .map(|value| value.as_str())
            .ok_or_else(|| format!("worksheet waterfall requires {name}"))
    };
    let from = PathBuf::from(get("--from-worksheet")?);
    let to = PathBuf::from(get("--to-worksheet")?);
    if from == to {
        return Err("worksheet waterfall requires two distinct period worksheets".into());
    }
    Ok(Command {
        from,
        to,
        definition: get("--definition")?.into(),
    })
}

fn basis(detail: &str) -> Refusal {
    Refusal::new(RefusalCode::BasisMismatch105, detail)
}

fn exact<T>(value: std::result::Result<T, UnitsError>) -> Result<T> {
    value.map_err(|_| {
        Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "worksheet waterfall exact arithmetic capacity exceeded",
        )
    })
}

fn rat(value: Rat) -> String {
    if value.den() == 1 {
        value.num().to_string()
    } else {
        format!("{}/{}", value.num(), value.den())
    }
}

fn compatible(first: &CostReceipt, second: &CostReceipt, denominator: CostUnit) -> Result<()> {
    let (a, b) = (first.summary(), second.summary());
    if a.unit != denominator
        || b.unit != denominator
        || a.scope.issuer != b.scope.issuer
        || a.scope.subject != b.scope.subject
        || a.scope.ownership != b.scope.ownership
        || a.scope.basis != b.scope.basis
        || a.definition_tag != b.definition_tag
        || a.primary_metal_share != b.primary_metal_share
    {
        return Err(basis(
            "worksheet waterfall requires the same sold units, issuer, subject, ownership, accounting definition and allocation",
        ));
    }
    let (a, b) = (a.scope.period, b.scope.period);
    if (a.year, a.last_month) >= (b.year, b.first_month)
        || a.last_month - a.first_month != b.last_month - b.first_month
    {
        return Err(basis(
            "worksheet waterfall requires increasing nonoverlapping periods of equal duration",
        ));
    }
    Ok(())
}

struct WorksheetPeriod {
    cost: PrintedQty,
    lines: Vec<(String, PrintedQty)>,
    sold: PrintedQty,
    basis: BasisTag,
}

impl WorksheetPeriod {
    fn gold(&self) -> GoldCostPeriod<'_> {
        GoldCostPeriod {
            cost_musd: &self.cost,
            lines_musd: &self.lines,
            sold_koz: &self.sold,
            basis: &self.basis,
        }
    }

    fn copper(self, metric: Metric, definition: &str) -> copper::Period {
        copper::Period {
            metric,
            definition: definition.into(),
            cost: self.cost,
            lines: self.lines,
            sold: self.sold,
            sold_unit: SalesUnit::Pounds,
            reported_rate: None,
            basis: self.basis,
        }
    }
}

fn period(receipt: &CostReceipt) -> Result<WorksheetPeriod> {
    let s = receipt.summary();
    let million = Rat::from_integer(1_000_000);
    let q = |value, at| PrintedQty {
        value,
        half_step: Rat::from_integer(0),
        at,
    };
    let (sold, sold_field, divisor) = receipt
        .inputs()
        .iter()
        .find_map(|input| match (s.unit, &input.value.value) {
            (CostUnit::GoldOunceSold, CostValue::SoldOunces(_)) => {
                Some((input, "ounces_sold", Rat::from_integer(1_000)))
            }
            (CostUnit::CopperPoundSold, CostValue::SoldPounds(_)) => {
                Some((input, "pounds_sold", Rat::from_integer(1)))
            }
            _ => None,
        })
        .ok_or_else(|| basis("admitted cost worksheet has no matching sold-quantity Claim"))?;
    let mut grouped = BTreeMap::new();
    for line in s
        .contributions
        .iter()
        .filter(|line| line.treatment != Treatment::Excluded)
    {
        let total = grouped
            .entry((line.item.as_str(), line.treatment.as_str()))
            .or_insert(Rat::from_integer(0));
        *total = exact(total.checked_add(line.numerator_usd))?;
    }
    let lines = grouped
        .into_iter()
        .map(|((item, treatment), total)| {
            Ok((
                format!("{item}:{treatment}"),
                q(
                    exact(total.checked_div(million))?,
                    format!(
                        "claim:{}:sum_contributions[item={},treatment={}]",
                        receipt.claim().claim_id,
                        js(item),
                        js(treatment),
                    ),
                ),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(WorksheetPeriod {
        cost: q(
            exact(s.numerator_usd.checked_div(million))?,
            format!("claim:{}:numerator_usd", receipt.claim().claim_id),
        ),
        lines,
        sold: q(
            exact(s.quantity.checked_div(divisor))?,
            format!("claim:{}:{sold_field}", sold.claim_id),
        ),
        basis: match s.scope.ownership {
            Ownership::Full => BasisTag::Consolidated100,
            Ownership::Attributable { share } => BasisTag::Attributable { share },
        },
    })
}

fn metric(registry: &MetricRegistry, definition: &str) -> Result<WorksheetMetric> {
    let definition = registry
        .definition(definition)
        .ok_or_else(|| basis("worksheet waterfall definition is unregistered"))?;
    match (definition.family, definition.unit.as_str()) {
        (MetricFamily::CashCost | MetricFamily::AllInCost, "USD/oz") => Ok(WorksheetMetric::Gold),
        (MetricFamily::CashCost, "USD/lb") => Ok(WorksheetMetric::Copper(Metric::C1)),
        (MetricFamily::AllInCost, "USD/lb") => Ok(WorksheetMetric::Copper(Metric::Aisc)),
        _ => Err(basis(
            "worksheet waterfall requires a registered gold or copper cost definition in USD/oz or USD/lb",
        )),
    }
}

struct WorksheetBridge {
    bars: Vec<Bar>,
    rate_0: Rat,
    rate_1: Rat,
    total_delta: Rat,
    inputs: Vec<String>,
}

fn bridge(
    first: &CostReceipt,
    second: &CostReceipt,
    metric: WorksheetMetric,
) -> Result<WorksheetBridge> {
    let definition = &first.summary().definition_tag;
    let (first, second) = (period(first)?, period(second)?);
    Ok(match metric {
        WorksheetMetric::Gold => {
            let gold = decompose_gold_costs(first.gold(), second.gold())?;
            WorksheetBridge {
                bars: gold.bars,
                rate_0: gold.rate_0,
                rate_1: gold.rate_1,
                total_delta: gold.total_delta,
                inputs: gold.inputs,
            }
        }
        WorksheetMetric::Copper(metric) => {
            let copper = copper::decompose(
                &first.copper(metric, definition),
                &second.copper(metric, definition),
            )?;
            WorksheetBridge {
                bars: copper.bars,
                rate_0: copper.rates.rate_0,
                rate_1: copper.rates.rate_1,
                total_delta: copper.rates.total_delta,
                inputs: copper.rates.inputs,
            }
        }
    })
}

fn bridge_json(bridge: &WorksheetBridge, format: &BridgeFormat) -> Result<String> {
    let bars = bridge
        .bars
        .iter()
        .map(|bar| {
            let BarPoint::Exact(point) = bar.point else {
                return Err(basis("worksheet additive bar lost its exact rational point"));
            };
            let inputs = bar
                .inputs
                .iter()
                .map(|value| js(value))
                .collect::<Vec<_>>()
                .join(",");
            Ok(format!(
                "{{\"id\":{},\"value\":{},\"unit\":{},\"rule\":{},\"numeric_enclosure\":[{},{}],\"sign_not_determined\":{},\"inputs\":[{inputs}]}}",
                js(&bar.id),
                js(&rat(point)),
                js(format.rate_unit),
                js(bar.rule),
                bar.enclosure[0].value(),
                bar.enclosure[1].value(),
                bar.sign_not_determined,
            ))
        })
        .collect::<Result<Vec<_>>>()?
        .join(",");
    let inputs = bridge
        .inputs
        .iter()
        .map(|value| js(value))
        .collect::<Vec<_>>()
        .join(",");
    Ok(format!(
        "{{\"rate_0\":{},\"rate_1\":{},\"total_delta\":{},\"unit\":{},\"rule\":{},\"inputs\":[{inputs}],\"reported_rate_0\":null,\"reported_rate_1\":null,\"reported_rate_gap_0\":null,\"reported_rate_gap_1\":null,\"reported_rate_gap\":null,\"bars\":[{bars}]}}",
        js(&rat(bridge.rate_0)),
        js(&rat(bridge.rate_1)),
        js(&rat(bridge.total_delta)),
        js(format.rate_unit),
        js(format.rate_rule),
    ))
}

fn markdown(
    first: &CostReceipt,
    second: &CostReceipt,
    bridge: &WorksheetBridge,
    digest: &str,
    format: &BridgeFormat,
) -> Result<String> {
    let s = first.summary();
    let metal = format.metal;
    let rate_unit = format.denominator.rate_unit();
    let period_label = |period: Period| {
        format!(
            "{:04}-{:02} through {:04}-{:02}",
            period.year, period.first_month, period.year, period.last_month
        )
    };
    let mut out = format!(
        "# Declared {metal} cost waterfall\n\n{} / {} under {}.\n\n{} → {}.\n\nRecomputed rate {} to {} {rate_unit}. Change {} {rate_unit}.\n\nDigest {}.\n\nBoth source worksheets remain Assumed, Internal and uncalibrated. Decimal inputs are exact declarations. Numerical enclosures are not observation uncertainty or confidence intervals. Reported-rate comparisons require an independent reported rate.\n\n{COMPONENT_GROUPING}\n\n| Component | Change {rate_unit} | Numeric enclosure {rate_unit} | Sign |\n|---|---:|---|---|\n",
        text(&s.scope.issuer),
        text(&s.scope.subject),
        text(&s.definition),
        period_label(s.scope.period),
        period_label(second.summary().scope.period),
        rat(bridge.rate_0),
        rat(bridge.rate_1),
        rat(bridge.total_delta),
        text(digest),
    );
    for bar in &bridge.bars {
        let BarPoint::Exact(point) = bar.point else {
            return Err(basis(
                "worksheet additive bar lost its exact rational point",
            ));
        };
        let _ = writeln!(
            out,
            "| {} | {} | {} to {} | {} |",
            text(&bar.id),
            rat(point),
            bar.enclosure[0].value(),
            bar.enclosure[1].value(),
            if bar.sign_not_determined {
                "not determined"
            } else {
                "determined"
            },
        );
    }
    out.push_str("\n## Original period receipt\n\n");
    out.push_str(&first.to_markdown());
    out.push_str("\n## Later period receipt\n\n");
    out.push_str(&second.to_markdown());
    let _ = writeln!(out, "\n{}", format.no_claim);
    Ok(out)
}

pub fn execute(command: &Command, root: &Path) -> Envelope {
    let run = || -> Result<Envelope> {
        let (metrics_text, metrics_source) = read(
            &root.join("registries/metrics.toml"),
            "worksheet waterfall metric registry",
            MAX_BYTES,
        )?;
        let registry = MetricRegistry::parse(&metrics_text)
            .map_err(|error| basis(&format!("worksheet waterfall registry: {error}")))?;
        let selected_metric = metric(&registry, &command.definition)?;
        let format = selected_metric.format();
        let (first_text, first_source) =
            read(&root.join(&command.from), "first cost worksheet", MAX_BYTES)?;
        let (second_text, second_source) =
            read(&root.join(&command.to), "later cost worksheet", MAX_BYTES)?;
        let first = worksheet::evaluate(
            &first_text,
            first_source.clone(),
            &metrics_text,
            metrics_source.clone(),
            &command.definition,
        )?;
        let second = worksheet::evaluate(
            &second_text,
            second_source.clone(),
            &metrics_text,
            metrics_source.clone(),
            &command.definition,
        )?;
        compatible(&first, &second, format.denominator)?;
        let bridge = bridge(&first, &second, selected_metric)?;
        let rendered_bridge = bridge_json(&bridge, format)?;
        let mut frame = Encoder::new_frame(format.magic, 1);
        frame.put_str(format.rules_version);
        frame.put_str(COMPONENT_GROUPING);
        frame.put_str(first.digest());
        frame.put_str(second.digest());
        frame.put_str(&rendered_bridge);
        let digest = blake3_hash(&frame.finish()).to_hex();
        let payload = format!(
            "{{\"schema\":{},\"mode\":{},\"rules_version\":{},\"component_grouping\":{},\"unit\":{},\"waterfall_digest\":{},\"sources\":[{},{}],\"registry\":{},\"from_receipt\":{},\"to_receipt\":{},\"bridge\":{rendered_bridge}}}",
            js(format.schema),
            js(format.mode),
            js(format.rules_version),
            js(COMPONENT_GROUPING),
            js(format.rate_unit),
            js(&digest),
            source_json(&first_source, first_text.len()),
            source_json(&second_source, second_text.len()),
            source_json(&metrics_source, metrics_text.len()),
            first.to_json(),
            second.to_json(),
        );
        let mut envelope = Envelope::ok(
            "metrics waterfall",
            payload,
            vec![NextAction::new(
                "fmine robot-docs",
                format!("inspect the {} worksheet waterfall contract", format.metal),
            )],
        );
        envelope.no_claim = Some(format.no_claim);
        envelope.warnings.push(
            "Source costs, completeness, classification and timing are declared, not independently authenticated."
                .into(),
        );
        envelope.rendered_markdown = Some(markdown(&first, &second, &bridge, &digest, format)?);
        Ok(envelope)
    };
    run().unwrap_or_else(|refusal| {
        Envelope::refused(
            "metrics waterfall",
            refusal,
            vec![NextAction::new(
                "fmine robot-docs",
                "inspect the cost worksheet waterfall contract",
            )],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(tail: &[&str]) -> Vec<String> {
        ["metrics", "waterfall"]
            .into_iter()
            .chain(tail.iter().copied())
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn parses_two_declared_worksheets_without_public_mode_options() {
        let input = args(&[
            "--to-worksheet",
            "later period.toml",
            "--from-worksheet",
            "first.toml",
            "--definition",
            "c1.copper@barrick-q2-2026",
        ]);
        assert!(selected(&input));
        assert_eq!(
            parse(&input).unwrap(),
            Command {
                from: "first.toml".into(),
                to: "later period.toml".into(),
                definition: "c1.copper@barrick-q2-2026".into(),
            }
        );
        assert!(!selected(&args(&[
            "--issuer", "barrick", "--from", "2030Q4", "--to", "2031Q1",
        ])));
    }

    #[test]
    fn missing_duplicate_same_file_and_mixed_mode_arguments_are_usage_errors() {
        for tail in [
            vec!["--from-worksheet", "a.toml"],
            vec!["--from-worksheet"],
            vec![
                "--from-worksheet",
                "a.toml",
                "--to-worksheet",
                "a.toml",
                "--definition",
                "c1.copper@barrick-q2-2026",
            ],
            vec![
                "--from-worksheet",
                "a.toml",
                "--to-worksheet",
                "b.toml",
                "--definition",
                "c1.copper@barrick-q2-2026",
                "--definition",
                "other",
            ],
            vec![
                "--from-worksheet",
                "a.toml",
                "--to-worksheet",
                "b.toml",
                "--definition",
                "c1.copper@barrick-q2-2026",
                "--issuer",
                "barrick",
            ],
            vec![
                "--from-worksheet",
                "a.toml",
                "--to-worksheet",
                "b.toml",
                "--definition",
                "c1.copper@barrick-q2-2026",
                "--metric",
                "tcc",
            ],
            vec![
                "--from-worksheet",
                "a.toml",
                "--to-worksheet",
                " b.toml ",
                "--definition",
                "c1.copper@barrick-q2-2026",
            ],
        ] {
            assert!(parse(&args(&tail)).is_err(), "accepted {tail:?}");
        }
    }
}
