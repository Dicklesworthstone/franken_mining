//! DESIGN: source-bound coupling of admitted grinding and recovery populations.
//! The worksheet declares the physical bridge and preserves every simultaneous state.
//! Determinism: DeterministicPerIsa

use super::{
    ProductionInputs, ProductionReceipt, ProductionScenario, ProductionSupply, SupplyScenario,
};
use crate::cards::{RecoveryScope, ensemble::RecoveryEnsembleReceipt};
use crate::grinding::{GrindingReceipt, GrindingScope};
use fmine_claim::{AdditivityClass, Claim, Confidentiality, Representation, SpatialSupport};
use fmine_core::{anchor::SourceAnchor, hash::sha256};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, Refusal, RefusalCode};
use fmine_registry::toml_subset::{TomlField, TomlRow, TomlValue, parse_subset};
use fmine_time::ValidTime;
use fmine_units::ExactQty;
use std::collections::BTreeMap;

pub const SCHEMA: &str = "fmine.plant-production.v1";
pub const SUPPLY_SCHEMA: &str = "fmine.plant-production.v2";
pub const MAX_BYTES: u64 = 1024 * 1024;
pub const NO_CLAIM: &str = "Conditional production from explicitly coupled grinding, grade, exposure and recovery scenarios. Probabilities, physical scope, coupling and model applicability remain declared, Assumed, Internal and uncalibrated. Scheduled hours include downtime through the grinding utilization exactly once. No physical blending rule, circuit feedback, inventory timing, payable-metal conversion, calibrated forecast or operating authorization is established.";
pub const ROBOT_DOCS_JSON: &str = concat!(
    "{\"schema\":\"fmine.plant-production.v1\",",
    "\"command\":\"plant production --input <coupling.toml> --grinding <grinding.toml> --recovery <recovery.toml>\",",
    "\"input\":\"Three regular UTF-8 files, each at most 1 MiB; each exact source is SHA-256 bound before evaluation\",",
    "\"fields\":[\"schema\",\"boundary\",\"circuit\",\"blend\",\"material_domain\",\"dry_basis\",\"element\",\"start_ns\",\"end_ns\",\"grade_unit\",\"duration_unit\",\"coupling_basis\",\"grade_coordinate\",\"product_size_coordinate\"],",
    "\"scenario_rows\":[\"id\",\"weight\",\"grade_g_per_dry_t\",\"scheduled_hours\"],",
    "\"units\":\"grade_unit=g_per_dry_t; duration_unit=hours; outputs dry metric tonnes and elemental kg; no unit or ownership conversion is inferred\",",
    "\"population\":\"Every grinding, recovery and production member must have the same unique id and exact positive probability; populations must match completely, without resampling or normalization\",",
    "\"coupling\":\"The explicit basis links the named grinding blend to the named recovery material domain and dry state; circuit and physical interval must match. Recovery grade and P80 coordinates are required and checked against the production grade and grinding product size\",",
    "\"duration\":\"Scheduled hours lie between zero and the physical interval duration; utilization is already included in grinding throughput and is not multiplied again\",",
    "\"values\":\"Quoted trimmed strings; exact decimals or n/d with positive denominator for weights, grades and hours; signed integer nanoseconds for times\",",
    "\"output\":\"Retains three submitted worksheets, source identities, admitted parent receipts, every coupled row, typed distributions and Claim ancestry; invalid members refuse the complete calculation\",",
    "\"quantiles\":\"Inverse CDF under exact supplied weights, without interpolation; descriptive conditional distribution, not confidence or calibration\",",
    "\"examples\":[\"tests/plant/production_joint.toml\",\"tests/plant/grinding_joint.toml\",\"tests/plant/production_recovery.toml\"],",
    "\"supply_limited\":{\"schema\":\"fmine.plant-production.v2\",",
    "\"additional_fields\":[\"supply_basis\",\"supply_unit\",\"supply_timing\",\"curtailment_policy\"],",
    "\"additional_scenario_field\":\"available_dry_tonnes\",",
    "\"declarations\":\"supply_unit=dry_metric_tonnes; supply_timing=available_at_start; curtailment_policy=reduce_exposure_at_declared_operating_point\",",
    "\"calculation\":\"Within each shared state, processed dry tonnes are the minimum of declared available feed and grinding throughput times scheduled hours. Feed is present before processing starts; curtailment shortens exposure at unchanged operating throughput, utilization, grade, P80 and recovery\",",
    "\"output\":\"Operating throughput retains its v1 capacity meaning. Each scenario separately exposes available and capacity tonnes, processed tonnes, unused feed/capacity, used scheduled hours, effective throughput over scheduled exposure and the binding constraint. No arrival curve, storage model or downstream bottleneck is inferred\",",
    "\"compatibility\":\"V1 input, result and receipt encodings retain their original meaning and bytes; v2 emits a separate result schema and receipt frame\",",
    "\"stockpile\":\"With supply_basis NS-10 append one stockpile and its reading rows. Every scenario must use that admitted source quantity and a feasible grade at that quantity.\",",
    "\"example\":\"tests/plant/production_supply_limited.toml\"}}"
);

type Fields<'a> = BTreeMap<&'a str, (&'a str, usize)>;

fn bad(line: usize, detail: impl AsRef<str>) -> Refusal {
    Refusal::new(
        RefusalCode::InputMissingOrUnreadable506,
        format!(
            "plant production worksheet line {line}: {}",
            detail.as_ref()
        ),
    )
}

fn fields<'a>(
    input: &'a [TomlField],
    required: &[&str],
    line: usize,
) -> Result<Fields<'a>, Refusal> {
    let mut result = BTreeMap::new();
    for field in input {
        if !required.contains(&field.key.as_str()) {
            return Err(bad(field.line, format!("unsupported field {}", field.key)));
        }
        let TomlValue::Str(value) = &field.value else {
            return Err(bad(field.line, "values must be quoted strings"));
        };
        if value.is_empty()
            || value.trim() != value
            || value.len() > 4096
            || value.chars().any(char::is_control)
        {
            return Err(bad(
                field.line,
                "expected nonempty trimmed text within 4096 bytes",
            ));
        }
        result.insert(field.key.as_str(), (value.as_str(), field.line));
    }
    for key in required {
        if !result.contains_key(key) {
            return Err(bad(line, format!("missing {key}")));
        }
    }
    Ok(result)
}

fn get<'a>(fields: &Fields<'a>, key: &str) -> Result<(&'a str, usize), Refusal> {
    fields
        .get(key)
        .copied()
        .ok_or_else(|| bad(1, format!("missing {key}")))
}

fn exact(value: (&str, usize)) -> Result<ExactQty, Refusal> {
    let invalid = || {
        bad(
            value.1,
            "expected an exact decimal or n/d with positive denominator",
        )
    };
    if let Some((n, d)) = value.0.split_once('/') {
        let n = n.parse::<i128>().map_err(|_| invalid())?;
        let d = d.parse::<i128>().map_err(|_| invalid())?;
        if d <= 0 {
            return Err(invalid());
        }
        return ExactQty::new(n, d).map_err(|_| invalid());
    }
    let digits = value.0.strip_prefix('-').unwrap_or(value.0);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
        || (digits.contains('.') && fraction.is_empty())
    {
        return Err(invalid());
    }
    ExactQty::from_decimal_str(value.0).map_err(|_| invalid())
}

fn time(value: (&str, usize)) -> Result<i64, Refusal> {
    value
        .0
        .parse()
        .map_err(|_| bad(value.1, "expected signed integer nanoseconds"))
}

/// Immutable source and production receipt; failed admission never constructs this value.
pub struct WorksheetResult {
    submitted: String,
    source: SourceAnchor,
    receipt: ProductionReceipt,
}

impl WorksheetResult {
    pub fn receipt(&self) -> &ProductionReceipt {
        &self.receipt
    }
    pub fn to_json(&self) -> String {
        super::render::worksheet_json(&self.submitted, &self.source, &self.receipt)
    }
    pub fn to_markdown(&self) -> String {
        super::render::worksheet_markdown(&self.receipt)
    }
}

/// Parse the coupling declaration and evaluate the complete paired populations.
/// Both model receipts must already have been admitted by their original owners.
pub fn evaluate(
    text: &str,
    source: &SourceAnchor,
    grinding: &GrindingReceipt,
    recovery: &RecoveryEnsembleReceipt,
) -> Result<WorksheetResult, Refusal> {
    evaluate_with_stockpile(text, source, grinding, recovery, |_, _, _| {
        Err(bad(1, "NS-10 requires stockpile admission"))
    })
}

/// DESIGN. The caller provides the cross-domain stockpile admission.
/// Retain the complete original worksheet through admission and replay.
pub fn evaluate_with_stockpile(
    text: &str,
    source: &SourceAnchor,
    grinding: &GrindingReceipt,
    recovery: &RecoveryEnsembleReceipt,
    admit: impl FnOnce(&[TomlRow], &ProductionInputs, &ProductionSupply) -> Result<(), Refusal>,
) -> Result<WorksheetResult, Refusal> {
    if text.len() as u64 > MAX_BYTES {
        return Err(bad(1, "worksheet exceeds 1 MiB"));
    }
    if sha256(text.as_bytes()).0 != source.artifact_sha256 {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "plant production worksheet differs from source SHA-256",
        ));
    }
    let doc = parse_subset(text).map_err(|e| bad(e.line, e.reason))?;
    let supply_limited = matches!(doc.top_get("schema").map(|f| &f.value), Some(TomlValue::Str(s)) if s == SUPPLY_SCHEMA);
    let mut top_fields = vec![
        "boundary",
        "circuit",
        "blend",
        "material_domain",
        "dry_basis",
        "element",
        "start_ns",
        "end_ns",
        "coupling_basis",
        "grade_coordinate",
        "product_size_coordinate",
    ];
    let schema = if supply_limited {
        SUPPLY_SCHEMA
    } else {
        SCHEMA
    };
    let mut required = vec![
        ("schema", schema),
        ("grade_unit", "g_per_dry_t"),
        ("duration_unit", "hours"),
    ];
    if supply_limited {
        top_fields.push("supply_basis");
        required.extend([
            ("supply_unit", "dry_metric_tonnes"),
            ("supply_timing", "available_at_start"),
            (
                "curtailment_policy",
                "reduce_exposure_at_declared_operating_point",
            ),
        ]);
    }
    top_fields.extend(required.iter().map(|&(key, _)| key));
    let top = fields(&doc.top, &top_fields, 1)?;
    for (key, expected) in required {
        let value = get(&top, key)?;
        if value.0 != expected {
            return Err(bad(value.1, format!("{key} must be {expected}")));
        }
    }
    let (rows, extra) = doc.rows.split_at(
        doc.rows
            .iter()
            .take_while(|r| r.table == "scenario")
            .count(),
    );
    if rows.is_empty() || rows.len() > 256 {
        return Err(bad(1, "requires 1..256 complete scenario rows"));
    }
    let ns10 = supply_limited && get(&top, "supply_basis")?.0 == "NS-10";
    if !ns10 && !extra.is_empty() {
        return Err(bad(1, "unexpected rows after production scenarios"));
    }
    let interval = ValidTime {
        start_ns: time(get(&top, "start_ns")?)?,
        end_ns: time(get(&top, "end_ns")?)?,
    };
    let circuit = get(&top, "circuit")?.0.to_owned();
    let mut scenarios = Vec::with_capacity(rows.len());
    let mut supplied = Vec::new();
    let mut row_fields = vec!["id", "weight", "grade_g_per_dry_t", "scheduled_hours"];
    if supply_limited {
        row_fields.push("available_dry_tonnes");
    }
    for row in rows {
        let values = fields(&row.fields, &row_fields, row.line)?;
        scenarios.push(ProductionScenario {
            id: get(&values, "id")?.0.to_owned(),
            weight: exact(get(&values, "weight")?)?,
            grade_g_per_dry_t: exact(get(&values, "grade_g_per_dry_t")?)?,
            scheduled_hours: exact(get(&values, "scheduled_hours")?)?,
        });
        if supply_limited {
            supplied.push(SupplyScenario {
                id: get(&values, "id")?.0.to_owned(),
                weight: exact(get(&values, "weight")?)?,
                available_dry_tonnes: exact(get(&values, "available_dry_tonnes")?)?,
            });
        }
    }
    let value = ProductionInputs {
        grinding_scope: GrindingScope {
            boundary: get(&top, "boundary")?.0.to_owned(),
            circuit: circuit.clone(),
            blend: get(&top, "blend")?.0.to_owned(),
            interval,
        },
        recovery_scope: RecoveryScope {
            circuit,
            material_domain: get(&top, "material_domain")?.0.to_owned(),
            dry_basis: get(&top, "dry_basis")?.0.to_owned(),
            element: get(&top, "element")?.0.to_owned(),
        },
        coupling_basis: get(&top, "coupling_basis")?.0.to_owned(),
        grade_coordinate: get(&top, "grade_coordinate")?.0.to_owned(),
        product_size_coordinate: get(&top, "product_size_coordinate")?.0.to_owned(),
        scenarios,
    };
    let tag = value.canonical_tag();
    let inputs = bound(super::INPUT_METRIC, value, &tag, source);
    let receipt = if supply_limited {
        let value = ProductionSupply {
            grinding_scope: inputs.value.grinding_scope.clone(),
            recovery_scope: inputs.value.recovery_scope.clone(),
            supply_basis: get(&top, "supply_basis")?.0.to_owned(),
            available_at_start: true,
            unchanged_operating_point: true,
            scenarios: supplied,
        };
        let tag = value.canonical_tag();
        if ns10 {
            admit(extra, &inputs.value, &value)?;
        }
        let supply = bound(super::SUPPLY_METRIC, value, &tag, source);
        super::evaluate_supply_limited(grinding, recovery, &inputs, &supply)?
    } else {
        super::evaluate(grinding, recovery, &inputs)?
    };
    Ok(WorksheetResult {
        submitted: text.to_owned(),
        source: source.clone(),
        receipt,
    })
}

fn bound<T>(key: &str, value: T, tag: &str, source: &SourceAnchor) -> Claim<T> {
    Claim::new(
        key,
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
        vec![source.clone()],
    )
}
