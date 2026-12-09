//! Declared, row-addressed inputs for rolling reconciliation hindcasts (`BD-161`).
//! Determinism: Exact
//! Row identities are derived from their own sorted fields.

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::dag::{Availability, ConeCut, NodeKind, TemporalGraph, TemporalNode};
use fmine_core::{
    Encoder,
    id::{ObjectId, PrefixKind},
};
use fmine_evidence::Refusal;
use fmine_recon::bias::hindcast::{
    DatedBiasObservation, HindcastModel, HindcastOrigin, PredictionTarget,
};
use fmine_recon::bias::{
    BiasObservation, HierarchicalGroupPrior, NodeBiasSpec, StandaloneNodePrior,
};
use fmine_registry::toml_subset::{TomlField, TomlRow, TomlValue, parse_subset};
use fmine_time::{Anchor, QuadTemporalStamp, RecordTime, TimeEvidence, ValidTime};
use fmine_units::Qty;

use super::super::posterior::{
    check_keys, domain_err, get_field, input_err, opt_str, parse_bias_target, parse_bool_field,
    parse_mining_source, parse_terms, req_f64, req_str,
};

pub(super) const SCHEMA: &str = "fmine.recon-hindcast.v1";
const CELL: &str = "declared-recon-hindcast";

pub(super) struct Input {
    pub case_id: String,
    pub target_unit: String,
    pub material_boundary: String,
    pub model: HindcastModel,
    pub observations: Vec<DatedBiasObservation>,
    pub origins: Vec<HindcastOrigin>,
    pub graph: TemporalGraph,
}

fn ns(fields: &[TomlField], key: &str) -> Result<i64, Refusal> {
    match get_field(fields, key) {
        Some(TomlValue::Int(value)) if *value >= 0 => Ok(*value),
        _ => Err(input_err(format!(
            "{key} requires nonnegative integer UTC Unix nanoseconds"
        ))),
    }
}

fn sequence(fields: &[TomlField], key: &str) -> Result<u64, Refusal> {
    ns(fields, key).map(|value| value as u64)
}

fn window(fields: &[TomlField]) -> Result<ValidTime, Refusal> {
    ValidTime::new(
        ns(fields, "physical_start_ns")?,
        ns(fields, "physical_end_ns")?,
    )
    .map_err(|error| domain_err(error.to_string()))
}

fn record(fields: &[TomlField], prefix: &str) -> Result<RecordTime, Refusal> {
    Ok(RecordTime::new(
        CELL,
        sequence(fields, &format!("{prefix}record_seq"))?,
        ns(fields, &format!("{prefix}recorded_ns"))?,
        TimeEvidence::OfflineUncertain,
    ))
}

fn strings(fields: &[TomlField], key: &str) -> Result<Vec<String>, Refusal> {
    let Some(text) = opt_str(fields, key)? else {
        return Ok(Vec::new());
    };
    let mut names = BTreeSet::new();
    for name in text.split(',').map(str::trim) {
        if name.is_empty() || !names.insert(name.to_owned()) {
            return Err(input_err(format!(
                "{key} has an empty or repeated dependency"
            )));
        }
    }
    Ok(names.into_iter().collect())
}

fn encode_fields(encoder: &mut Encoder, fields: &[TomlField]) {
    let fields: BTreeMap<_, _> = fields.iter().map(|f| (&f.key, &f.value)).collect();
    encoder.put_u64(fields.len() as u64);
    for (key, value) in fields {
        encoder.put_str(key);
        match value {
            TomlValue::Str(text) => {
                encoder.put_u8(0);
                encoder.put_str(text);
            }
            TomlValue::Int(value) => {
                encoder.put_u8(1);
                encoder.put_i64(*value);
            }
        }
    }
}

fn row_id(case: &str, table: &str, fields: &[TomlField]) -> ObjectId {
    let mut encoder = Encoder::new_frame(*b"RHIN", 1);
    encoder.put_str(SCHEMA);
    encoder.put_str(case);
    encoder.put_str(table);
    encode_fields(&mut encoder, fields);
    ObjectId::from_canonical_bytes(PrefixKind::Evidence, &encoder.finish())
}

fn parents(
    fields: &[TomlField],
    ids: &BTreeMap<String, ObjectId>,
) -> Result<Vec<ObjectId>, Refusal> {
    strings(fields, "dependencies")?
        .into_iter()
        .map(|name| {
            ids.get(&name)
                .copied()
                .ok_or_else(|| input_err(format!("unknown dependency {name}")))
        })
        .collect()
}

fn node(
    id: ObjectId,
    kind: NodeKind,
    available: i64,
    recorded: RecordTime,
    parents: Vec<ObjectId>,
) -> TemporalNode {
    let availability = if parents.is_empty() {
        Availability::Source {
            available_at: Some(available),
        }
    } else {
        Availability::Derived {
            performed_at: Some(available),
            declared_available_at: Some(available),
        }
    };
    TemporalNode {
        id,
        kind,
        parents,
        availability,
        recorded_at: Some(recorded),
    }
}

fn dependency_kind(value: &str) -> Result<NodeKind, Refusal> {
    match value {
        "observation" => Ok(NodeKind::Observation),
        "fitted_parameters" => Ok(NodeKind::FittedParameters),
        "reference_prior" => Ok(NodeKind::ReferencePrior),
        "exclusion_act" => Ok(NodeKind::ExclusionAct),
        "registry_row" => Ok(NodeKind::RegistryRow),
        "price_deck" => Ok(NodeKind::PriceDeck),
        "recipe" => Ok(NodeKind::Recipe),
        _ => Err(input_err(format!("unsupported dependency kind {value}"))),
    }
}

pub(super) fn parse(text: &str) -> Result<Input, Refusal> {
    let doc = parse_subset(text).map_err(|e| input_err(e.to_string()))?;
    check_keys(
        &doc.top,
        &[
            "schema",
            "case_id",
            "target_unit",
            "material_boundary",
            "confidence_level",
            "model_available_ns",
            "model_recorded_ns",
            "model_record_seq",
        ],
        &["dependencies", "surprise_alarm_active"],
    )?;
    if req_str(&doc.top, "schema")? != SCHEMA {
        return Err(input_err(format!("expected {SCHEMA}")));
    }
    let case_id = req_str(&doc.top, "case_id")?.to_owned();
    let target_unit = req_str(&doc.top, "target_unit")?.to_owned();
    if !matches!(
        target_unit.as_str(),
        "dimensionless_log_ratio" | "dimensionless_residual"
    ) {
        return Err(domain_err(
            "target_unit must be dimensionless_log_ratio or dimensionless_residual; no implicit conversions",
        ));
    }
    let material_boundary = req_str(&doc.top, "material_boundary")?.to_owned();
    if doc.rows.len() > 8192 {
        return Err(input_err("hindcast worksheet exceeds 8192 rows"));
    }
    for row in &doc.rows {
        if !matches!(
            row.table.as_str(),
            "group" | "node" | "observation" | "origin" | "dependency"
        ) {
            return Err(input_err(format!(
                "unknown table {} at line {}",
                row.table, row.line
            )));
        }
    }
    let mut dependency_ids = BTreeMap::new();
    for row in doc.rows_of("dependency") {
        check_keys(
            &row.fields,
            &["id", "kind", "available_ns", "recorded_ns", "record_seq"],
            &["dependencies"],
        )?;
        let name = req_str(&row.fields, "id")?;
        if dependency_ids
            .insert(name.to_owned(), row_id(&case_id, "dependency", &row.fields))
            .is_some()
        {
            return Err(input_err(format!("duplicate dependency {name}")));
        }
    }
    let mut graph_nodes = Vec::new();
    for row in doc.rows_of("dependency") {
        graph_nodes.push(node(
            row_id(&case_id, "dependency", &row.fields),
            dependency_kind(req_str(&row.fields, "kind")?)?,
            ns(&row.fields, "available_ns")?,
            record(&row.fields, "")?,
            parents(&row.fields, &dependency_ids)?,
        ));
    }
    let mut groups = Vec::new();
    let mut nodes = Vec::new();
    for row in doc.rows_of("group") {
        let f = &row.fields;
        check_keys(
            f,
            &[
                "id",
                "source",
                "target",
                "hyper_mean",
                "hyper_sd",
                "between_node_sd",
            ],
            &[],
        )?;
        groups.push(HierarchicalGroupPrior {
            group_id: req_str(f, "id")?.to_owned(),
            source: parse_mining_source(req_str(f, "source")?)?,
            target: parse_bias_target(req_str(f, "target")?)?,
            hyper_mean: Qty::new(req_f64(f, "hyper_mean")?),
            hyper_sd: Qty::new(req_f64(f, "hyper_sd")?),
            between_node_sd: Qty::new(req_f64(f, "between_node_sd")?),
            refclass_id: None,
        });
    }
    for row in doc.rows_of("node") {
        let f = &row.fields;
        check_keys(
            f,
            &["id", "source", "target"],
            &["group", "prior_mean", "prior_sd"],
        )?;
        let group_id = opt_str(f, "group")?.map(str::to_owned);
        let standalone_prior = if group_id.is_some() {
            if get_field(f, "prior_mean").is_some() || get_field(f, "prior_sd").is_some() {
                return Err(input_err(
                    "a pooled node cannot also declare a standalone prior",
                ));
            }
            None
        } else {
            Some(StandaloneNodePrior {
                mean: Qty::new(req_f64(f, "prior_mean")?),
                std_dev: Qty::new(req_f64(f, "prior_sd")?),
            })
        };
        nodes.push(NodeBiasSpec {
            node_id: req_str(f, "id")?.to_owned(),
            source: parse_mining_source(req_str(f, "source")?)?,
            target: parse_bias_target(req_str(f, "target")?)?,
            group_id,
            standalone_prior,
            refclass_id: None,
        });
    }
    // DESIGN: the common model includes only policy and prior rows. Later observations/origins cannot
    // change its identity; supplied ancestor edges are still checked at every historical cut.
    let mut canonical = Encoder::new_frame(*b"RHMD", 1);
    canonical.put_str(SCHEMA);
    encode_fields(&mut canonical, &doc.top);
    let mut prior_rows: Vec<&TomlRow> = doc
        .rows
        .iter()
        .filter(|r| matches!(r.table.as_str(), "group" | "node"))
        .collect();
    prior_rows.sort_by_key(|r| {
        (
            r.table.as_str(),
            r.get("id").map(|f| match &f.value {
                TomlValue::Str(s) => s.as_str(),
                _ => "",
            }),
        )
    });
    for row in prior_rows {
        canonical.put_str(&row.table);
        encode_fields(&mut canonical, &row.fields);
    }
    let model_root = ObjectId::from_canonical_bytes(PrefixKind::Model, &canonical.finish());
    graph_nodes.push(node(
        model_root,
        NodeKind::ReferencePrior,
        ns(&doc.top, "model_available_ns")?,
        record(&doc.top, "model_")?,
        parents(&doc.top, &dependency_ids)?,
    ));
    let model = HindcastModel {
        root: model_root,
        confidence_level: Qty::new(req_f64(&doc.top, "confidence_level")?),
        surprise_alarm_active: parse_bool_field(&doc.top, "surprise_alarm_active", Some(false))?,
        groups,
        nodes,
    };
    let mut observations = Vec::new();
    for row in doc.rows_of("observation") {
        let f = &row.fields;
        check_keys(
            f,
            &[
                "id",
                "period_index",
                "physical_start_ns",
                "physical_end_ns",
                "collection_ns",
                "available_ns",
                "recorded_ns",
                "record_seq",
                "terms",
                "value",
                "sd",
            ],
            &["dependencies"],
        )?;
        let root = row_id(&case_id, "observation", f);
        let stamp = QuadTemporalStamp::new(
            window(f)?,
            ns(f, "collection_ns")?,
            ns(f, "available_ns")?,
            record(f, "")?,
        )
        .map_err(|error| domain_err(error.to_string()))?;
        graph_nodes.push(node(
            root,
            NodeKind::Observation,
            stamp.availability_time(),
            stamp.record_time().clone(),
            parents(f, &dependency_ids)?,
        ));
        observations.push(DatedBiasObservation {
            root,
            stamp,
            observation: BiasObservation {
                label: req_str(f, "id")?.to_owned(),
                period_index: u32::try_from(sequence(f, "period_index")?)
                    .map_err(|_| input_err("period_index exceeds u32"))?,
                terms: parse_terms(req_str(f, "terms")?, "terms")?
                    .into_iter()
                    .map(|(k, v)| (k, Qty::new(v)))
                    .collect(),
                observed: Qty::new(req_f64(f, "value")?),
                obs_sd: Qty::new(req_f64(f, "sd")?),
            },
        });
    }
    let mut origins = Vec::new();
    for row in doc.rows_of("origin") {
        let f = &row.fields;
        check_keys(
            f,
            &[
                "id",
                "cut_ns",
                "anchor_seq",
                "target_id",
                "physical_start_ns",
                "physical_end_ns",
                "target_available_ns",
                "target_recorded_ns",
                "target_record_seq",
                "terms",
                "observation_sd",
            ],
            &["dependencies"],
        )?;
        let root = row_id(&case_id, "origin", f);
        graph_nodes.push(node(
            root,
            NodeKind::Recipe,
            ns(f, "target_available_ns")?,
            record(f, "target_")?,
            parents(f, &dependency_ids)?,
        ));
        origins.push(HindcastOrigin {
            id: req_str(f, "id")?.to_owned(),
            cut: ConeCut {
                decision_ns: ns(f, "cut_ns")?,
                anchor: Anchor::new([(CELL, sequence(f, "anchor_seq")?)])
                    .map_err(|error| domain_err(error.to_string()))?,
            },
            target: PredictionTarget {
                id: req_str(f, "target_id")?.to_owned(),
                root,
                physical_window: window(f)?,
                terms: parse_terms(req_str(f, "terms")?, "terms")?
                    .into_iter()
                    .map(|(k, v)| (k, Qty::new(v)))
                    .collect(),
                observation_sd: Qty::new(req_f64(f, "observation_sd")?),
            },
        });
    }
    let graph = TemporalGraph::new(graph_nodes).map_err(|error| error.refusal())?;
    Ok(Input {
        case_id,
        target_unit,
        material_boundary,
        model,
        observations,
        origins,
        graph,
    })
}

pub(super) struct Outcome {
    pub target_id: String,
    pub physical_window: ValidTime,
    pub available_ns: i64,
    pub value: f64,
}

pub(super) fn outcomes(text: &str, input: &Input) -> Result<BTreeMap<String, Outcome>, Refusal> {
    let doc = parse_subset(text).map_err(|error| input_err(error.to_string()))?;
    check_keys(
        &doc.top,
        &["schema", "case_id", "target_unit", "material_boundary"],
        &[],
    )?;
    if req_str(&doc.top, "schema")? != "fmine.recon-hindcast-outcomes.v1" {
        return Err(input_err("expected fmine.recon-hindcast-outcomes.v1"));
    }
    for (key, expected) in [
        ("case_id", &input.case_id),
        ("target_unit", &input.target_unit),
        ("material_boundary", &input.material_boundary),
    ] {
        if req_str(&doc.top, key)? != expected {
            return Err(domain_err(format!(
                "outcome {key} differs from frozen request"
            )));
        }
    }
    if doc.rows.len() > input.origins.len() {
        return Err(input_err("more outcomes than frozen origins"));
    }
    let mut result = BTreeMap::new();
    for row in &doc.rows {
        if row.table != "outcome" {
            return Err(input_err(format!("unknown outcome table {}", row.table)));
        }
        let f = &row.fields;
        check_keys(
            f,
            &[
                "origin_id",
                "target_id",
                "physical_start_ns",
                "physical_end_ns",
                "available_ns",
                "value",
            ],
            &[],
        )?;
        let id = req_str(f, "origin_id")?;
        let origin = input
            .origins
            .iter()
            .find(|o| o.id == id)
            .ok_or_else(|| input_err(format!("unknown outcome origin {id}")))?;
        let outcome = Outcome {
            target_id: req_str(f, "target_id")?.to_owned(),
            physical_window: window(f)?,
            available_ns: ns(f, "available_ns")?,
            value: req_f64(f, "value")?,
        };
        if outcome.target_id != origin.target.id
            || outcome.physical_window != origin.target.physical_window
        {
            return Err(domain_err(format!(
                "outcome {id} does not match the frozen target and physical window"
            )));
        }
        if outcome.available_ns < outcome.physical_window.end_ns {
            return Err(domain_err(format!(
                "outcome {id} was declared available before its physical window ended"
            )));
        }
        if result.insert(id.to_owned(), outcome).is_some() {
            return Err(input_err(format!("duplicate outcome for {id}")));
        }
    }
    Ok(result)
}
