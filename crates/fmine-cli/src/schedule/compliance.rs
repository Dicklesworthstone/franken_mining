//! DESIGN (bd-uxg1). Source-bound period schedule execution from declared block movements.
//! Determinism: BitwisePortable
//! No fitted forecast or operational authority is inferred.

use std::{fmt::Write as _, path::Path};

use fmine_core::{Digest32, anchor::SourceAnchor};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::omf::json::{self, Json};
use fmine_plan::stochastic::compliance::{
    BlockDue, BlockMovement, ComplianceInput, ComplianceReport, PlannedBlock, evaluate_compliance,
};
use fmine_units::{ExactQty, Qty};

use crate::{Envelope, NextAction, json_string as j, worksheet_input};

pub const VERB: &str = "plan compliance";
pub const USAGE: &str = "plan compliance --input <schedule-compliance.json>";
const SCHEMA: &str = "fmine.schedule-compliance.v1";
const NO_CLAIM: &str = "Conditional arithmetic on a declared approved schedule and supplied movements assumed to cover the whole period. The review cut establishes temporal admissibility; source hashes bind the worksheet and do not verify approval, completeness or mine observations. No fitted compliance probability, forecast registration, calibrated interval, grade reconciliation, safety sign-off or execution authority is established.";
pub const ROBOT_DOCS_JSON: &str = concat!(
    r#"{"schema":"fmine.schedule-compliance.v1","example":"tests/planning/schedule_compliance.json","#,
    r#""input":"A bounded 4 MiB JSON worksheet with schedule_id, site_id, pit_id, element, evidence (synthetic or assumed), mass_basis dry_metric_tonne, metal_basis contained_gram and ownership_basis 100_percent_project. Quantities are finite JSON numbers; timestamps are exact integer UTC nanoseconds.","#,
    r#""time":"Supply decision_cutoff_ns, approved_at_ns, schedule_available_at_ns, period_start_ns, period_end_ns (exclusive) and observed_as_of_ns. The schedule must be available and approved by the decision cut before the period. Each movement at_ns lies inside the period and available_at_ns is no later than the observation cut. A complete-period observation cut is required.","#,
    r#""blocks":"Remaining inventory at period start: unique block_id, due (current, backlog or unscheduled), is_waste, face_available, dry_tonnes, planned_metal_grams, predecessors. Each block is assigned once. Predecessors name listed blocks whose remaining inventory must finish strictly before extraction; omit predecessors completed before the period.","#,
    r#""movements":"Unique movement_id, block_id, at_ns, available_at_ns, dry_tonnes and contained_metal_grams. Partial extraction is permitted; cumulative dry tonnes above remaining block inventory refuse. Simultaneous moves cannot manufacture predecessor order.","#,
    r#""output":"Distinct spatial, volume, contained-metal and sequence ratios; current, backlog and unscheduled extraction; opening, cleared, new, closing and stripping debt; unavailable-face and sequence findings. Canonical inputs, source hashes and a digest are retained. Zero planned metal or no extraction produces null for the corresponding ratio. No binomial trials are inferred from tonnes."}"#,
);

fn bad(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::UndeclaredUnitBasisOrTz107, detail)
}

pub(super) fn object(value: &Json, allowed: &[&str]) -> Result<(), Refusal> {
    let fields = value
        .as_object()
        .ok_or_else(|| bad("expected a worksheet object"))?;
    if let Some((key, _)) = fields
        .iter()
        .find(|(key, _)| !allowed.contains(&key.as_str()))
    {
        return Err(bad(format!("unknown schedule worksheet field {key}")));
    }
    Ok(())
}

pub(super) fn label(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.len() <= 128
        && !value.chars().any(char::is_control)
}

pub(super) fn text<'a>(value: &'a Json, key: &str) -> Result<&'a str, Refusal> {
    value
        .get(key)
        .and_then(Json::as_str)
        .filter(|s| label(s))
        .ok_or_else(|| {
            bad(format!(
                "{key} requires a nonempty printable label of at most 128 bytes"
            ))
        })
}

pub(super) fn timestamp(value: &Json, key: &str) -> Result<i64, Refusal> {
    value
        .get(key)
        .and_then(Json::i64)
        .ok_or_else(|| bad(format!("{key} requires integer UTC nanoseconds within i64")))
}

pub(super) fn quantity<D, B, R>(value: &Json, key: &str) -> Result<Qty<D, B, R>, Refusal> {
    let token = value
        .get(key)
        .ok_or_else(|| bad(format!("missing {key}")))?;
    let Json::Number(raw) = token else {
        return Err(bad(format!(
            "{key} requires a JSON number in the declared basis"
        )));
    };
    let number = token
        .f64()
        .ok_or_else(|| bad(format!("{key} requires a finite JSON number")))?;
    let exact = |text: &str| {
        ExactQty::from_decimal_str(text).map_err(|error| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!("{key}: {error}"),
            )
        })
    };
    if exact(raw)? != exact(&number.to_string())? {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            format!("{key} cannot preserve its decimal value in the schedule quantity interface"),
        ));
    }
    Ok(Qty::new(number))
}

pub(super) fn boolean(value: &Json, key: &str) -> Result<bool, Refusal> {
    value
        .get(key)
        .and_then(Json::as_bool)
        .ok_or_else(|| bad(format!("{key} requires true or false")))
}

pub(super) fn rows<'a>(value: &'a Json, key: &str, limit: usize) -> Result<&'a [Json], Refusal> {
    value
        .get(key)
        .and_then(Json::as_array)
        .filter(|r| r.len() <= limit)
        .ok_or_else(|| bad(format!("{key} requires an array of at most {limit} rows")))
}

fn due_name(due: BlockDue) -> &'static str {
    match due {
        BlockDue::Current => "current",
        BlockDue::Backlog => "backlog",
        BlockDue::Unscheduled => "unscheduled",
    }
}

fn parse(value: &Json, source: &SourceAnchor) -> Result<ComplianceInput, Refusal> {
    object(
        value,
        &[
            "schema",
            "schedule_id",
            "site_id",
            "pit_id",
            "element",
            "evidence",
            "mass_basis",
            "metal_basis",
            "ownership_basis",
            "period_start_ns",
            "period_end_ns",
            "decision_cutoff_ns",
            "approved_at_ns",
            "schedule_available_at_ns",
            "observed_as_of_ns",
            "blocks",
            "movements",
        ],
    )?;
    if text(value, "schema")? != SCHEMA {
        return Err(bad(format!("expected {SCHEMA}")));
    }
    if !matches!(text(value, "evidence")?, "synthetic" | "assumed") {
        return Err(bad(
            "worksheet evidence must be synthetic or assumed; bytes do not authenticate mine observations",
        ));
    }
    for (field, required) in [
        ("mass_basis", "dry_metric_tonne"),
        ("metal_basis", "contained_gram"),
        ("ownership_basis", "100_percent_project"),
    ] {
        if text(value, field)? != required {
            return Err(Refusal::new(
                RefusalCode::BasisMismatch105,
                format!("{field} must be {required}; no implicit conversion"),
            ));
        }
    }
    let mut blocks = Vec::new();
    for block in rows(value, "blocks", 10_000)? {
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
            ],
        )?;
        let due = match text(block, "due")? {
            "current" => BlockDue::Current,
            "backlog" => BlockDue::Backlog,
            "unscheduled" => BlockDue::Unscheduled,
            _ => return Err(bad("block due must be current, backlog or unscheduled")),
        };
        let predecessors = rows(block, "predecessors", 10_000)?
            .iter()
            .map(|p| {
                p.as_str()
                    .filter(|s| label(s))
                    .map(str::to_owned)
                    .ok_or_else(|| bad("predecessors requires block identifiers"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        blocks.push(PlannedBlock {
            block_id: text(block, "block_id")?.into(),
            due,
            is_waste: boolean(block, "is_waste")?,
            face_available: boolean(block, "face_available")?,
            dry_tonnes: quantity(block, "dry_tonnes")?,
            planned_metal_grams: quantity(block, "planned_metal_grams")?,
            predecessors,
        });
    }
    let mut movements = Vec::new();
    for (index, movement) in rows(value, "movements", 100_000)?.iter().enumerate() {
        object(
            movement,
            &[
                "movement_id",
                "block_id",
                "at_ns",
                "available_at_ns",
                "dry_tonnes",
                "contained_metal_grams",
            ],
        )?;
        movements.push(BlockMovement {
            movement_id: text(movement, "movement_id")?.into(),
            block_id: text(movement, "block_id")?.into(),
            at_ns: timestamp(movement, "at_ns")?,
            available_at_ns: timestamp(movement, "available_at_ns")?,
            dry_tonnes: quantity(movement, "dry_tonnes")?,
            contained_metal_grams: quantity(movement, "contained_metal_grams")?,
            source: SourceAnchor::new(
                source.artifact_path.clone(),
                source.artifact_sha256,
                format!("$.movements[{index}]"),
            ),
        });
    }
    Ok(ComplianceInput {
        schedule_id: text(value, "schedule_id")?.into(),
        site_id: text(value, "site_id")?.into(),
        pit_id: text(value, "pit_id")?.into(),
        element: text(value, "element")?.into(),
        period_start_ns: timestamp(value, "period_start_ns")?,
        period_end_ns: timestamp(value, "period_end_ns")?,
        decision_cutoff_ns: timestamp(value, "decision_cutoff_ns")?,
        approved_at_ns: timestamp(value, "approved_at_ns")?,
        schedule_available_at_ns: timestamp(value, "schedule_available_at_ns")?,
        observed_as_of_ns: timestamp(value, "observed_as_of_ns")?,
        source: source.clone(),
        blocks,
        movements,
    })
}

pub(super) fn obj(fields: &[(&str, String)]) -> String {
    format!(
        "{{{}}}",
        fields
            .iter()
            .map(|(k, v)| format!("{}:{v}", j(k)))
            .collect::<Vec<_>>()
            .join(",")
    )
}

pub(super) fn array(items: impl Iterator<Item = String>) -> String {
    let mut result = String::from("[");
    for (index, item) in items.enumerate() {
        if index != 0 {
            result.push(',');
        }
        result.push_str(&item);
    }
    result.push(']');
    result
}

pub(super) fn strings(values: &[String]) -> String {
    array(values.iter().map(|v| j(v)))
}

pub(super) fn anchor(source: &SourceAnchor) -> String {
    obj(&[
        ("path", j(&source.artifact_path)),
        ("sha256", j(&Digest32(source.artifact_sha256).to_hex())),
        ("locator", j(&source.locator)),
    ])
}

fn optional<D, B, R>(value: Option<Qty<D, B, R>>) -> String {
    value.map_or_else(|| "null".into(), |q| q.value().to_string())
}

pub(super) fn render(report: &ComplianceReport, evidence: &str) -> Envelope {
    let input = &report.input;
    let amounts = [
        ("planned_dry_tonnes", report.planned_dry_tonnes),
        ("extracted_dry_tonnes", report.extracted_dry_tonnes),
        (
            "scheduled_extracted_dry_tonnes",
            report.scheduled_extracted_dry_tonnes,
        ),
        (
            "backlog_extracted_dry_tonnes",
            report.backlog_extracted_dry_tonnes,
        ),
        (
            "unscheduled_extracted_dry_tonnes",
            report.unscheduled_extracted_dry_tonnes,
        ),
        ("opening_debt_dry_tonnes", report.opening_debt_dry_tonnes),
        ("cleared_debt_dry_tonnes", report.cleared_debt_dry_tonnes),
        ("new_debt_dry_tonnes", report.new_debt_dry_tonnes),
        ("closing_debt_dry_tonnes", report.closing_debt_dry_tonnes),
        (
            "closing_stripping_debt_dry_tonnes",
            report.closing_stripping_debt_dry_tonnes,
        ),
        (
            "out_of_sequence_dry_tonnes",
            report.out_of_sequence_dry_tonnes,
        ),
        (
            "unavailable_face_dry_tonnes",
            report.unavailable_face_dry_tonnes,
        ),
    ];
    let mut totals = amounts
        .iter()
        .map(|(k, v)| (*k, v.value().to_string()))
        .collect::<Vec<_>>();
    totals.push((
        "planned_metal_grams",
        report.planned_metal_grams.value().to_string(),
    ));
    totals.push((
        "extracted_metal_grams",
        report.extracted_metal_grams.value().to_string(),
    ));
    let blocks = array(report.blocks.iter().map(|b| {
        obj(&[
            ("block_id", j(&b.block_id)),
            ("due", j(due_name(b.due))),
            ("is_waste", b.is_waste.to_string()),
            (
                "available_dry_tonnes",
                b.available_dry_tonnes.value().to_string(),
            ),
            (
                "extracted_dry_tonnes",
                b.extracted_dry_tonnes.value().to_string(),
            ),
            (
                "extracted_metal_grams",
                b.extracted_metal_grams.value().to_string(),
            ),
            (
                "remaining_dry_tonnes",
                b.remaining_dry_tonnes.value().to_string(),
            ),
            (
                "closing_debt_dry_tonnes",
                b.closing_debt_dry_tonnes.value().to_string(),
            ),
        ])
    }));
    let declared = array(input.blocks.iter().map(|b| {
        obj(&[
            ("block_id", j(&b.block_id)),
            ("due", j(due_name(b.due))),
            ("is_waste", b.is_waste.to_string()),
            ("face_available", b.face_available.to_string()),
            ("dry_tonnes", b.dry_tonnes.value().to_string()),
            (
                "planned_metal_grams",
                b.planned_metal_grams.value().to_string(),
            ),
            ("predecessors", strings(&b.predecessors)),
        ])
    }));
    let movements = array(input.movements.iter().map(|m| {
        obj(&[
            ("movement_id", j(&m.movement_id)),
            ("block_id", j(&m.block_id)),
            ("at_ns", m.at_ns.to_string()),
            ("available_at_ns", m.available_at_ns.to_string()),
            ("dry_tonnes", m.dry_tonnes.value().to_string()),
            (
                "contained_metal_grams",
                m.contained_metal_grams.value().to_string(),
            ),
            ("source", anchor(&m.source)),
        ])
    }));
    let violations = array(report.sequence_violations.iter().map(|v| {
        obj(&[
            ("movement_id", j(&v.movement_id)),
            ("block_id", j(&v.block_id)),
            (
                "unfinished_predecessors",
                strings(&v.unfinished_predecessors),
            ),
        ])
    }));
    let ratios = obj(&[
        ("spatial", report.spatial_compliance.value().to_string()),
        ("volume", report.volume_compliance.value().to_string()),
        ("metal", optional(report.metal_compliance)),
        ("sequence", optional(report.sequence_compliance)),
    ]);
    let payload = obj(&[
        ("schema", j("fmine.schedule-compliance-report.v1")),
        ("schedule_id", j(&input.schedule_id)),
        ("site_id", j(&input.site_id)),
        ("pit_id", j(&input.pit_id)),
        ("element", j(&input.element)),
        ("mass_basis", j("dry_metric_tonne")),
        ("metal_basis", j("contained_gram")),
        ("ownership_basis", j("100_percent_project")),
        ("declared_evidence", j(evidence)),
        ("evidence_class", j("Assumed")),
        ("calibration", j("uncalibrated")),
        ("uncertainty", j("not_estimated")),
        ("period_start_ns", input.period_start_ns.to_string()),
        ("period_end_ns", input.period_end_ns.to_string()),
        ("decision_cutoff_ns", input.decision_cutoff_ns.to_string()),
        ("approved_at_ns", input.approved_at_ns.to_string()),
        (
            "schedule_available_at_ns",
            input.schedule_available_at_ns.to_string(),
        ),
        ("observed_as_of_ns", input.observed_as_of_ns.to_string()),
        ("source", anchor(&input.source)),
        ("digest", j(&report.digest_hex)),
        ("totals", obj(&totals)),
        ("ratios", ratios),
        ("blocks", blocks),
        ("declared_blocks", declared),
        ("movements", movements),
        ("sequence_violations", violations),
        (
            "unavailable_face_movement_ids",
            strings(&report.unavailable_face_movement_ids),
        ),
        ("reserve_disclosure_claim", "false".into()),
        ("execution_authorized", "false".into()),
        ("geotechnical_signoff", "false".into()),
        ("regulatory_compliance_claim", "false".into()),
    ]);
    let mut markdown = format!(
        "# Schedule compliance\n\nSchedule **{}**, site **{}**, pit **{}**.\n\n{}\n\n| Quantity | Dry metric tonnes |\n|---|---:|\n",
        worksheet_input::markdown_cell(&input.schedule_id),
        worksheet_input::markdown_cell(&input.site_id),
        worksheet_input::markdown_cell(&input.pit_id),
        NO_CLAIM
    );
    for (key, amount) in amounts {
        let _ = writeln!(
            markdown,
            "| {} | {} |",
            key.replace('_', " "),
            amount.value()
        );
    }
    let _ = writeln!(
        markdown,
        "\nSpatial compliance: **{:.2}%**. Volume compliance: **{:.2}%**.\n\nContained {}: {} g planned, {} g extracted. Metal ratio: {}. Sequence ratio: {}.\n\nSequence violations: {}. Unavailable-face movements: {}.\n\nSource SHA-256: {}. Result digest: {}.",
        100.0 * report.spatial_compliance.value(),
        100.0 * report.volume_compliance.value(),
        worksheet_input::markdown_cell(&input.element),
        report.planned_metal_grams.value(),
        report.extracted_metal_grams.value(),
        optional(report.metal_compliance),
        optional(report.sequence_compliance),
        report.sequence_violations.len(),
        report.unavailable_face_movement_ids.len(),
        Digest32(input.source.artifact_sha256),
        report.digest_hex
    );
    let mut env = Envelope::ok(
        VERB,
        payload,
        vec![NextAction::new(
            "fmine robot-docs",
            "Inspect the schedule-compliance worksheet contract.",
        )],
    );
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(markdown);
    env
}

fn assess(input_text: &str, source: &SourceAnchor) -> Result<Envelope, Refusal> {
    let value = json::parse(input_text.as_bytes()).map_err(bad)?;
    let input = parse(&value, source)?;
    let result = evaluate_compliance(&input)?;
    Ok(render(&result, text(&value, "evidence")?))
}

pub fn execute(path: &Path, root: &Path) -> Envelope {
    let result = worksheet_input::read(&root.join(path), "schedule compliance", 4 * 1024 * 1024)
        .and_then(|(text, source)| assess(&text, &source));
    result.unwrap_or_else(|r| Envelope::refused(VERB, r, Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmine_core::sha256;

    const EXAMPLE: &str = include_str!("../../../../tests/planning/schedule_compliance.json");

    fn run(input: &str) -> Result<Json, Refusal> {
        let source = SourceAnchor::new("synthetic.json", sha256(input.as_bytes()).0, "worksheet");
        let env = assess(input, &source)?;
        assert!(env.refusal.is_none());
        Ok(json::parse(env.payload_json.as_bytes()).unwrap())
    }

    fn number(value: &Json, group: &str, key: &str) -> f64 {
        value.get(group).unwrap().get(key).unwrap().f64().unwrap()
    }

    #[test]
    fn declared_movements_expose_spatial_shortfall_and_carry_stripping_debt_once() {
        let result = run(EXAMPLE).unwrap();
        for (key, expected) in [
            ("planned_dry_tonnes", 120.0),
            ("extracted_dry_tonnes", 115.0),
            ("scheduled_extracted_dry_tonnes", 70.0),
            ("backlog_extracted_dry_tonnes", 5.0),
            ("unscheduled_extracted_dry_tonnes", 40.0),
            ("opening_debt_dry_tonnes", 10.0),
            ("cleared_debt_dry_tonnes", 5.0),
            ("new_debt_dry_tonnes", 50.0),
            ("closing_debt_dry_tonnes", 55.0),
            ("closing_stripping_debt_dry_tonnes", 15.0),
            ("out_of_sequence_dry_tonnes", 60.0),
            ("unavailable_face_dry_tonnes", 40.0),
            ("planned_metal_grams", 200.0),
            ("extracted_metal_grams", 140.0),
        ] {
            assert_eq!(number(&result, "totals", key), expected, "{key}");
        }
        for (key, expected) in [
            ("spatial", 70.0 / 120.0),
            ("volume", 115.0 / 120.0),
            ("metal", 0.7),
            ("sequence", 55.0 / 115.0),
        ] {
            assert!(
                (number(&result, "ratios", key) - expected).abs() < 1e-12,
                "{key}"
            );
        }
        let violations = result
            .get("sequence_violations")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(
            violations[0].get("movement_id").unwrap().as_str(),
            Some("ore-1")
        );
        let movements = result.get("movements").unwrap().as_array().unwrap();
        assert_eq!(movements.len(), 4);
        let expected_hash = sha256(EXAMPLE.as_bytes()).to_hex();
        for movement in movements {
            let source = movement.get("source").unwrap();
            assert_eq!(
                source.get("sha256").unwrap().as_str(),
                Some(expected_hash.as_str())
            );
            assert!(
                source
                    .get("locator")
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .starts_with("$.movements[")
            );
        }
        assert_eq!(
            result.get("evidence_class").unwrap().as_str(),
            Some("Assumed")
        );
        for key in [
            "reserve_disclosure_claim",
            "execution_authorized",
            "geotechnical_signoff",
            "regulatory_compliance_claim",
        ] {
            assert_eq!(result.get(key).unwrap().as_bool(), Some(false));
        }
    }

    #[test]
    fn source_edit_changes_digest_and_basis_time_inventory_faults_refuse() {
        let first = run(EXAMPLE).unwrap();
        assert_eq!(first, run(EXAMPLE).unwrap());
        let changed = run(&EXAMPLE.replace(
            "\"contained_metal_grams\": 120",
            "\"contained_metal_grams\": 90",
        ))
        .unwrap();
        assert_ne!(first.get("digest"), changed.get("digest"));
        assert_eq!(number(&changed, "totals", "extracted_metal_grams"), 110.0);
        for changed in [
            EXAMPLE.replace("dry_metric_tonne", "wet_metric_tonne"),
            EXAMPLE.replace("contained_gram", "recovered_gram"),
            EXAMPLE.replace("100_percent_project", "attributable"),
            EXAMPLE.replace("\"approved_at_ns\": 80", "\"approved_at_ns\": 95"),
            EXAMPLE.replace("\"observed_as_of_ns\": 210", "\"observed_as_of_ns\": 190"),
            EXAMPLE.replace("\"available_at_ns\": 150", "\"available_at_ns\": 220"),
            EXAMPLE.replace("\"dry_tonnes\": 60", "\"dry_tonnes\": 101"),
            EXAMPLE.replace("\"movement_id\": \"old-1\"", "\"movement_id\": \"ore-1\""),
            EXAMPLE.replace("\"evidence\": \"synthetic\"", "\"evidence\": \"measured\""),
            EXAMPLE.replace("\"face_available\": true", "\"face_availability\": true"),
        ] {
            assert!(run(&changed).is_err(), "must refuse {changed}");
        }
    }

    #[test]
    fn input_decimal_precision_is_checked_before_binary_conversion() {
        let exponent = run(&EXAMPLE.replace("\"dry_tonnes\": 100", "\"dry_tonnes\": 1e2")).unwrap();
        assert_eq!(number(&exponent, "totals", "planned_dry_tonnes"), 120.0);
        for replacement in ["100.000000000000000001", "9007199254740993"] {
            let text = EXAMPLE.replace(
                "\"dry_tonnes\": 100",
                &format!("\"dry_tonnes\": {replacement}"),
            );
            assert_eq!(run(&text).unwrap_err().code, "FMINE-REF-207");
        }
    }
}
