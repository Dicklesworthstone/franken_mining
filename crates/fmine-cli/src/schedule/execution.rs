//! DESIGN (bd-uxg1, plan §15.8). Paired conditional execution stress tests of declared plans.
//! Determinism: BitwisePortable
//! There is no fitted distribution, forecast registration or mine authority.

use std::{fmt::Write as _, path::Path};

use fmine_core::anchor::SourceAnchor;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::omf::json::{self, Json};
use fmine_plan::stochastic::{
    compliance::{BlockDue, PlannedBlock},
    execution::{
        ExecutionBlock, ExecutionInput, ExecutionPlan, ExecutionReport, ExecutionScenario,
        MAX_BLOCKS, MAX_PLANS, MAX_SCENARIOS, crew, evaluate_execution,
    },
};

use super::compliance::{
    self, anchor, array, boolean, label, obj, object, quantity, rows, strings, text, timestamp,
};
use crate::{Envelope, NextAction, json_string as j, worksheet_input};

pub const VERB: &str = "plan execution";
pub const USAGE: &str = "plan execution --input <schedule-execution.json>";
const SCHEMA: &str = "fmine.schedule-execution.v1";
const NO_CLAIM: &str = "Conditional execution stress tests on shared declared block inventories and named scenarios. Movements and their timestamps are hypothetical model outputs. Scenarios have no fitted probability or frequency weight; no expected-value, VSS, forecast registration, calibrated interval, reserve, safety sign-off or execution authority is established. Net USD values are explicit homogeneous block contributions for this period, with no implied recovery, fixed costs, discounting or accounting certification. A source hash binds assumptions, not their accuracy.";
pub const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"schema":"fmine.schedule-execution.v1","example":"tests/planning/schedule_execution.json","#,
    r#""input":"A bounded 4 MiB JSON worksheet: study_id, site_id, pit_id, element, evidence synthetic|assumed, mass_basis dry_metric_tonne, metal_basis contained_gram, ownership_basis 100_percent_project, currency USD, value_basis period_block_net_contribution, decision_cutoff_ns, period_start_ns and period_end_ns. All dates are exact integer UTC nanoseconds; quantities retain their input decimal value or refuse.","#,
    r#""blocks":"Shared remaining inventories: block_id, due backlog|unscheduled, is_waste, face_available, dry_tonnes, planned_metal_grams, predecessors, net_value_usd, crew_role (string or null), adjacent_substitutes. Each candidate marks its target blocks current without counting opening backlog twice. Adjacency and homogeneous per-block net values are declarations, not geometric or economic validation.","#,
    r#""plans":"Unique plan_id, is_baseline, approved_at_ns, available_at_ns and ordered block_order. Exactly one baseline. Plans must be approved and available by the decision cut, before the execution period. Every candidate is evaluated from the same opening inventory.","#,
    r#""scenarios":"Unique scenario_id, available_at_ns, attainable_fraction in [0,1], unavailable_faces (block IDs), unavailable_crew_roles. Each named scenario is paired across every plan; it caps each block's extraction, honors predecessors and availability, and tries declared adjacent substitutes in their listed order. A substitute remains real finite inventory and never clears the missed target's sequence debt.","#,
    r#""crew_offer":"Optional. See tests/planning/crew_offer.json. One qualified role with available_at_ns, regular_hours, extra_hours, fee_usd and block_hours [{block_id, hours}] covering exactly that role's inventories. The fixed incremental fee is paid once even when idle. Compare each expanded plan after the fee with the best regular plan in each scenario. No relief from closures, prerequisites or unavailable roles.","#,
    r#""output":"Each plan/scenario case retains hypothetical movements, exact physical/debt balances, metal, blockages, planned and executed net USD contributions, and paired deltas against the same-scenario baseline. brittle means a candidate strictly beats the baseline without execution and strictly loses under that scenario. No probability, aggregate winner or calibrated forecast is inferred."}"#,
);

fn bad(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::UndeclaredUnitBasisOrTz107, detail)
}

fn labels(value: &Json, key: &str, limit: usize) -> Result<Vec<String>, Refusal> {
    rows(value, key, limit)?
        .iter()
        .map(|v| {
            v.as_str()
                .filter(|s| label(s))
                .map(str::to_owned)
                .ok_or_else(|| bad(format!("{key} requires printable identifiers")))
        })
        .collect()
}

fn row_source(source: &SourceAnchor, field: &str, index: usize) -> SourceAnchor {
    SourceAnchor::new(
        source.artifact_path.clone(),
        source.artifact_sha256,
        format!("$.{field}[{index}]"),
    )
}

fn parse(value: &Json, source: &SourceAnchor) -> Result<ExecutionInput, Refusal> {
    object(
        value,
        &[
            "schema",
            "study_id",
            "site_id",
            "pit_id",
            "element",
            "evidence",
            "mass_basis",
            "metal_basis",
            "ownership_basis",
            "currency",
            "value_basis",
            "decision_cutoff_ns",
            "period_start_ns",
            "period_end_ns",
            "blocks",
            "plans",
            "scenarios",
            "crew_offer",
        ],
    )?;
    if text(value, "schema")? != SCHEMA {
        return Err(bad(format!("expected {SCHEMA}")));
    }
    if !matches!(text(value, "evidence")?, "synthetic" | "assumed") {
        return Err(bad(
            "execution assumptions must be labelled synthetic or assumed",
        ));
    }
    for (field, required) in [
        ("mass_basis", "dry_metric_tonne"),
        ("metal_basis", "contained_gram"),
        ("ownership_basis", "100_percent_project"),
        ("currency", "USD"),
        ("value_basis", "period_block_net_contribution"),
    ] {
        if text(value, field)? != required {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!("{field} must be {required}; no implicit conversion"),
            ));
        }
    }
    let mut blocks = Vec::new();
    for block in rows(value, "blocks", MAX_BLOCKS)? {
        object(
            block,
            &[
                "block_id",
                "due",
                "is_waste",
                "face_available",
                "dry_tonnes",
                "planned_metal_grams",
                "predecessors",
                "net_value_usd",
                "crew_role",
                "adjacent_substitutes",
            ],
        )?;
        let due = match text(block, "due")? {
            "backlog" => BlockDue::Backlog,
            "unscheduled" => BlockDue::Unscheduled,
            _ => return Err(bad("shared block due must be backlog or unscheduled")),
        };
        let crew_role = match block.get("crew_role") {
            Some(Json::Null) => None,
            Some(_) => Some(text(block, "crew_role")?.to_owned()),
            None => return Err(bad("crew_role requires an explicit identifier or null")),
        };
        blocks.push(ExecutionBlock {
            block: PlannedBlock {
                block_id: text(block, "block_id")?.into(),
                due,
                is_waste: boolean(block, "is_waste")?,
                face_available: boolean(block, "face_available")?,
                dry_tonnes: quantity(block, "dry_tonnes")?,
                planned_metal_grams: quantity(block, "planned_metal_grams")?,
                predecessors: labels(block, "predecessors", MAX_BLOCKS)?,
            },
            net_value_usd: quantity(block, "net_value_usd")?,
            crew_role,
            adjacent_substitutes: labels(block, "adjacent_substitutes", MAX_BLOCKS)?,
        });
    }
    let mut plans = Vec::new();
    for (index, plan) in rows(value, "plans", MAX_PLANS)?.iter().enumerate() {
        object(
            plan,
            &[
                "plan_id",
                "is_baseline",
                "approved_at_ns",
                "available_at_ns",
                "block_order",
            ],
        )?;
        plans.push(ExecutionPlan {
            plan_id: text(plan, "plan_id")?.into(),
            is_baseline: boolean(plan, "is_baseline")?,
            approved_at_ns: timestamp(plan, "approved_at_ns")?,
            available_at_ns: timestamp(plan, "available_at_ns")?,
            source: row_source(source, "plans", index),
            block_order: labels(plan, "block_order", MAX_BLOCKS)?,
        });
    }
    let mut scenarios = Vec::new();
    for (index, scenario) in rows(value, "scenarios", MAX_SCENARIOS)?.iter().enumerate() {
        object(
            scenario,
            &[
                "scenario_id",
                "available_at_ns",
                "attainable_fraction",
                "unavailable_faces",
                "unavailable_crew_roles",
            ],
        )?;
        scenarios.push(ExecutionScenario {
            scenario_id: text(scenario, "scenario_id")?.into(),
            available_at_ns: timestamp(scenario, "available_at_ns")?,
            source: row_source(source, "scenarios", index),
            attainable_fraction: quantity(scenario, "attainable_fraction")?,
            unavailable_faces: labels(scenario, "unavailable_faces", MAX_BLOCKS)?,
            unavailable_crew_roles: labels(scenario, "unavailable_crew_roles", MAX_BLOCKS)?,
        });
    }
    Ok(ExecutionInput {
        study_id: text(value, "study_id")?.into(),
        site_id: text(value, "site_id")?.into(),
        pit_id: text(value, "pit_id")?.into(),
        element: text(value, "element")?.into(),
        decision_cutoff_ns: timestamp(value, "decision_cutoff_ns")?,
        period_start_ns: timestamp(value, "period_start_ns")?,
        period_end_ns: timestamp(value, "period_end_ns")?,
        source: source.clone(),
        blocks,
        plans,
        scenarios,
    })
}

fn parse_offer(value: &Json, source: &SourceAnchor) -> Result<crew::Offer, Refusal> {
    object(
        value,
        &[
            "role",
            "available_at_ns",
            "regular_hours",
            "extra_hours",
            "fee_usd",
            "block_hours",
        ],
    )?;
    let mut block_hours = std::collections::BTreeMap::new();
    for row in rows(value, "block_hours", MAX_BLOCKS)? {
        object(row, &["block_id", "hours"])?;
        let id = text(row, "block_id")?;
        if block_hours
            .insert(id.into(), quantity(row, "hours")?)
            .is_some()
        {
            return Err(bad(format!("duplicate crew hours for block {id}")));
        }
    }
    Ok(crew::Offer {
        role: text(value, "role")?.into(),
        available_at_ns: timestamp(value, "available_at_ns")?,
        source: SourceAnchor::new(
            source.artifact_path.clone(),
            source.artifact_sha256,
            "$.crew_offer",
        ),
        regular_hours: quantity(value, "regular_hours")?,
        extra_hours: quantity(value, "extra_hours")?,
        fee_usd: quantity(value, "fee_usd")?,
        block_hours,
    })
}

fn cases_json(report: &ExecutionReport, evidence: &str) -> String {
    array(report.cases.iter().map(|case| {
        let blockages = array(case.blockages.iter().map(|b| {
            obj(&[
                ("target_block_id", j(&b.target_block_id)),
                ("block_id", j(&b.block_id)),
                ("unavailable_face", b.unavailable_face.to_string()),
                (
                    "unavailable_crew_role",
                    b.unavailable_crew_role
                        .as_deref()
                        .map_or_else(|| "null".into(), j),
                ),
                (
                    "unfinished_predecessors",
                    strings(&b.unfinished_predecessors),
                ),
            ])
        }));
        let mut fields = vec![
            ("plan_id", j(&case.plan_id)),
            ("scenario_id", j(&case.scenario_id)),
            ("movement_kind", j("hypothetical")),
            (
                "planned_net_value_usd",
                case.planned_net_value_usd.value().to_string(),
            ),
            (
                "executed_net_value_usd",
                case.executed_net_value_usd.value().to_string(),
            ),
            (
                "planned_delta_to_baseline_usd",
                case.planned_delta_to_baseline_usd.value().to_string(),
            ),
            (
                "executed_delta_to_baseline_usd",
                case.executed_delta_to_baseline_usd.value().to_string(),
            ),
            ("brittle", case.brittle.to_string()),
            ("blockages", blockages),
            (
                "compliance",
                compliance::render(&case.compliance, evidence).payload_json,
            ),
        ];
        if let Some(usage) = &case.crew_usage {
            fields.push(("crew_hours_used", usage.used_hours.value().to_string()));
            fields.push((
                "crew_limited_blocks",
                array(usage.limited_blocks.iter().map(|id| j(id))),
            ));
        }
        obj(&fields)
    }))
}

fn offer_json(r: &crew::Report, evidence: &str) -> String {
    let comparisons = array(r.comparisons.iter().map(|c| {
        obj(&[
            ("plan_id", j(&c.plan_id)),
            ("scenario_id", j(&c.scenario_id)),
            ("best_regular_plan_id", j(&c.best_regular_plan_id)),
            ("best_regular_usd", c.best_regular_usd.value().to_string()),
            (
                "same_plan_gain_usd",
                c.same_plan_gain_usd.value().to_string(),
            ),
            (
                "break_even_fee_usd",
                c.break_even_fee_usd
                    .map_or_else(|| "null".into(), |x| x.value().to_string()),
            ),
            ("after_fee_usd", c.after_fee_usd.value().to_string()),
            (
                "margin_vs_best_regular_usd",
                c.margin_vs_best_regular_usd.value().to_string(),
            ),
        ])
    }));
    obj(&[
        ("source", anchor(&r.offer.source)),
        ("regular_digest", j(&r.regular.digest_hex)),
        ("expanded_digest", j(&r.expanded.digest_hex)),
        ("expanded_cases", cases_json(&r.expanded, evidence)),
        ("comparisons", comparisons),
    ])
}

fn render(
    report: &ExecutionReport,
    declared: &str,
    evidence: &str,
    offer: Option<&crew::Report>,
) -> Envelope {
    let digest = offer.map_or(&report.digest_hex, |r| &r.digest_hex);
    let sources = |plans: bool| {
        if plans {
            array(
                report
                    .input
                    .plans
                    .iter()
                    .map(|p| obj(&[("plan_id", j(&p.plan_id)), ("source", anchor(&p.source))])),
            )
        } else {
            array(report.input.scenarios.iter().map(|s| {
                obj(&[
                    ("scenario_id", j(&s.scenario_id)),
                    ("source", anchor(&s.source)),
                ])
            }))
        }
    };
    let mut fields = vec![
        ("schema", j("fmine.schedule-execution-report.v1")),
        ("study_id", j(&report.input.study_id)),
        ("baseline_plan_id", j(&report.baseline_plan_id)),
        ("declared_evidence", j(evidence)),
        ("evidence_class", j("Assumed")),
        ("calibration", j("uncalibrated")),
        ("scenario_probabilities", "null".into()),
        ("forecast_registered", "false".into()),
        ("currency", j("USD")),
        ("value_basis", j("period_block_net_contribution")),
        ("source", anchor(&report.input.source)),
        ("digest", j(digest)),
        ("plan_sources", sources(true)),
        ("scenario_sources", sources(false)),
        ("declared_input", declared.into()),
        ("cases", cases_json(report, evidence)),
        ("reserve_disclosure_claim", "false".into()),
        ("execution_authorized", "false".into()),
        ("geotechnical_signoff", "false".into()),
        ("regulatory_compliance_claim", "false".into()),
    ];
    let mut markdown = format!(
        "# Conditional plan execution\n\nStudy **{}**. Baseline **{}**.\n\n{}\n\n",
        worksheet_input::markdown_cell(&report.input.study_id),
        worksheet_input::markdown_cell(&report.baseline_plan_id),
        NO_CLAIM
    );
    if let Some(r) = offer {
        fields.push(("crew_offer", offer_json(r, evidence)));
        let o = &r.offer;
        let cell = worksheet_input::markdown_cell;
        let _ = writeln!(
            markdown,
            "## Extra coverage for {}\n\nThe quote adds {} hours to {} regular hours for a fixed USD {}, payable even if unused. Each comparison uses the highest regular contribution in that scenario. A dash means even free coverage falls short.\n\n| Scenario | Expanded plan | Best regular plan | Best regular USD | Same-plan gain USD | Break-even fee USD | After fee USD | Margin USD | Debt after coverage (dry t) |\n|---|---|---|---:|---:|---:|---:|---:|---:|",
            cell(&o.role),
            o.extra_hours.value(),
            o.regular_hours.value(),
            o.fee_usd.value()
        );
        for (c, expanded) in r.comparisons.iter().zip(&r.expanded.cases) {
            let _ = writeln!(
                markdown,
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                cell(&c.scenario_id),
                cell(&c.plan_id),
                cell(&c.best_regular_plan_id),
                c.best_regular_usd.value(),
                c.same_plan_gain_usd.value(),
                c.break_even_fee_usd
                    .map_or_else(|| "—".into(), |x| x.value().to_string()),
                c.after_fee_usd.value(),
                c.margin_vs_best_regular_usd.value(),
                expanded.compliance.closing_debt_dry_tonnes.value()
            );
        }
        markdown.push_str("\n## Regular roster\n\n");
    }
    markdown.push_str("| Plan | Scenario | Planned USD | Executed USD | Paired executed delta USD | Closing debt (dry t) | Brittle |\n|---|---|---:|---:|---:|---:|---|\n");
    for case in &report.cases {
        let _ = writeln!(
            markdown,
            "| {} | {} | {} | {} | {} | {} | {} |",
            worksheet_input::markdown_cell(&case.plan_id),
            worksheet_input::markdown_cell(&case.scenario_id),
            case.planned_net_value_usd.value(),
            case.executed_net_value_usd.value(),
            case.executed_delta_to_baseline_usd.value(),
            case.compliance.closing_debt_dry_tonnes.value(),
            case.brittle,
        );
    }
    let _ = writeln!(markdown, "\nResult digest: {digest}.");
    let mut env = Envelope::ok(
        VERB,
        obj(&fields),
        vec![NextAction::new(
            "fmine robot-docs",
            "Inspect the conditional execution worksheet contract.",
        )],
    );
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(markdown);
    env
}

fn assess(input_text: &str, source: &SourceAnchor) -> Result<Envelope, Refusal> {
    let value = json::parse(input_text.as_bytes()).map_err(bad)?;
    let input = parse(&value, source)?;
    let evidence = text(&value, "evidence")?;
    if let Some(quote) = value.get("crew_offer") {
        let offer = crew::compare(&input, &parse_offer(quote, source)?)?;
        Ok(render(&offer.regular, input_text, evidence, Some(&offer)))
    } else {
        Ok(render(
            &evaluate_execution(&input)?,
            input_text,
            evidence,
            None,
        ))
    }
}

pub fn execute(path: &Path, root: &Path) -> Envelope {
    worksheet_input::read(&root.join(path), "schedule execution", 4 * 1024 * 1024)
        .and_then(|(input, source)| assess(&input, &source))
        .unwrap_or_else(|r| Envelope::refused(VERB, r, Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_core::sha256;

    const EXAMPLE: &str = include_str!("../../../../tests/planning/schedule_execution.json");

    fn run(input: &str) -> Result<Json, Refusal> {
        let source = SourceAnchor::new("synthetic.json", sha256(input.as_bytes()).0, "worksheet");
        let env = assess(input, &source)?;
        Ok(json::parse(env.payload_json.as_bytes()).unwrap())
    }

    #[test]
    fn conditional_execution_retains_all_inputs_and_source_bound_assumptions() {
        let report = run(EXAMPLE).unwrap();
        assert_eq!(report, run(EXAMPLE).unwrap());
        assert_eq!(
            report.get("declared_input").unwrap(),
            &json::parse(EXAMPLE.as_bytes()).unwrap()
        );
        for (group, field, prefix) in [
            ("plan_sources", "plan_id", "$.plans["),
            ("scenario_sources", "scenario_id", "$.scenarios["),
        ] {
            let rows = report.get(group).unwrap().as_array().unwrap();
            assert_eq!(rows.len(), 2);
            for row in rows {
                assert!(row.get(field).unwrap().as_str().is_some());
                let source = row.get("source").unwrap();
                assert_eq!(
                    source.get("sha256").unwrap().as_str(),
                    Some(sha256(EXAMPLE.as_bytes()).to_hex().as_str())
                );
                assert!(
                    source
                        .get("locator")
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .starts_with(prefix)
                );
            }
        }
        let changed =
            run(&EXAMPLE.replace("\"net_value_usd\": 200", "\"net_value_usd\": 150")).unwrap();
        assert_ne!(report.get("digest"), changed.get("digest"));
    }

    #[test]
    fn shift_quote_refuses_ambiguous_costs_and_unavailable_or_unmatched_hours() {
        let input = include_str!("../../../../tests/planning/crew_offer.json");
        for (from, to, code) in [
            (
                "1893452400000000000",
                "1893456000000000001",
                "FMINE-REF-108",
            ),
            (
                "\"fee_usd\": 75000",
                "\"fee_usd\": 75000.0000000000001",
                "FMINE-REF-207",
            ),
            ("\"extra_hours\": 4", "\"extra_hours\": 0", "FMINE-REF-109"),
            (
                "\"regular_hours\": 8",
                "\"regular_hours\": -1",
                "FMINE-REF-109",
            ),
            (
                "\"steady\", \"hours\"",
                "\"rich\", \"hours\"",
                "FMINE-REF-107",
            ),
            (
                "\"steady\", \"hours\"",
                "\"bench\", \"hours\"",
                "FMINE-REF-109",
            ),
            ("\"fee_usd\"", "\"quoted_price\"", "FMINE-REF-107"),
        ] {
            assert_eq!(
                run(&input.replacen(from, to, 1)).unwrap_err().code,
                code,
                "{from}"
            );
        }
    }

    #[test]
    fn execution_refuses_lookahead_ambiguous_baseline_and_false_precision() {
        for (changed, code) in [
            (
                EXAMPLE.replace("\"currency\": \"USD\"", "\"currency\": \"CAD\""),
                "FMINE-REF-105",
            ),
            (
                EXAMPLE.replace("\"available_at_ns\": 85", "\"available_at_ns\": 91"),
                "FMINE-REF-108",
            ),
            (
                EXAMPLE.replace("\"is_baseline\": false", "\"is_baseline\": true"),
                "FMINE-REF-109",
            ),
            (
                EXAMPLE.replace(
                    "\"attainable_fraction\": 1",
                    "\"attainable_fraction\": 1.000000000000000001",
                ),
                "FMINE-REF-207",
            ),
            (
                EXAMPLE.replace("\"evidence\": \"synthetic\"", "\"evidence\": \"measured\""),
                "FMINE-REF-107",
            ),
        ] {
            assert_eq!(run(&changed).unwrap_err().code, code);
        }
    }
}
