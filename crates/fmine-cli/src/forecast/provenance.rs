//! DESIGN (BD-344): check supplied ancestry at each forecast's registration, never at its later scoring date.
//! This adapter checks metadata; it does not independently establish times or rerun a forecast generator.

use std::collections::BTreeMap;
use std::path::Path;

use fmine_claim::dag::{Availability, ConeCut, ConeError, NodeKind, TemporalGraph, TemporalNode};
use fmine_core::hash::sha256;
use fmine_core::id::ObjectId;
use fmine_time::{Anchor, QuadTemporalStamp, RecordTime, TimeEvidence, ValidTime};

use super::{
    Assessment, AssessmentFailure, Refusal, RefusalCode, Replay, Row, invalid, js, parse_subset,
    utc,
};

pub(super) const NOT_CHECKED: &str = "{\"status\":\"not_checked\",\"reason\":\"No provenance bundle was supplied\",\"generator_replay\":\"not_performed\"}";
const SCHEMA: &str = "fmine.forecast-provenance.v1";

struct Binding {
    forecast_id: ObjectId,
    anchor: String,
}

struct Bundle {
    lane: String,
    graph: TemporalGraph,
    observation_stamps: BTreeMap<ObjectId, QuadTemporalStamp>,
    anchors: BTreeMap<String, Anchor>,
    bindings: BTreeMap<String, Binding>,
}

impl Bundle {
    fn parse(text: &str) -> Result<Self, Refusal> {
        let doc = parse_subset(text).map_err(|e| invalid(e.to_string()))?;
        let top = |key: &str| match doc.top_get(key).map(|f| &f.value) {
            Some(super::TomlValue::Str(s)) => Some(s.as_str()),
            _ => None,
        };
        if doc.top.len() != 2 || top("schema") != Some(SCHEMA) {
            return Err(invalid(format!(
                "provenance requires schema = {SCHEMA:?} and lane"
            )));
        }
        let lane = top("lane")
            .filter(|s| matches!(*s, "synthetic" | "supplied"))
            .ok_or_else(|| invalid("provenance lane must be synthetic or supplied"))?
            .to_string();
        let mut nodes = Vec::new();
        let mut observation_stamps = BTreeMap::new();
        let mut marks: BTreeMap<String, Vec<(String, u64)>> = BTreeMap::new();
        let mut bindings = BTreeMap::new();
        for entry in &doc.rows {
            let row = Row(entry);
            let result = match entry.table.as_str() {
                "node" => node(entry).map(|(node, stamp)| {
                    if let Some(stamp) = stamp {
                        observation_stamps.insert(node.id, stamp);
                    }
                    nodes.push(node);
                }),
                "anchor" => (|| {
                    row.allowed(&["id", "cell", "seq"], &[])?;
                    let id = super::identifier(row.string("id")?)?;
                    let cell = row.string("cell")?;
                    marks
                        .entry(id.to_string())
                        .or_default()
                        .push((cell.to_string(), sequence(&row)?));
                    Ok(())
                })(),
                "binding" => (|| {
                    row.allowed(&["forecast", "forecast_id", "anchor"], &[])?;
                    let alias = super::identifier(row.string("forecast")?)?;
                    let binding = Binding {
                        forecast_id: object_id(row.string("forecast_id")?)?,
                        anchor: super::identifier(row.string("anchor")?)?.to_string(),
                    };
                    if bindings.insert(alias.to_string(), binding).is_some() {
                        return Err(invalid(format!(
                            "duplicate provenance binding for {alias:?}"
                        )));
                    }
                    Ok(())
                })(),
                _ => Err(invalid(format!(
                    "unknown provenance table {:?}",
                    entry.table
                ))),
            };
            result.map_err(|mut e| {
                e.what = format!("line {} [[{}]]: {}", entry.line, entry.table, e.what);
                e
            })?;
        }
        let anchors = marks
            .into_iter()
            .map(|(id, marks)| {
                Anchor::new(marks)
                    .map(|anchor| (id, anchor))
                    .map_err(|e| invalid(e.to_string()))
            })
            .collect::<Result<_, _>>()?;
        let graph = TemporalGraph::new(nodes).map_err(|e| e.refusal())?;
        Ok(Self {
            lane,
            graph,
            observation_stamps,
            anchors,
            bindings,
        })
    }

    fn verify(
        &self,
        replay: &Replay,
        report: &Assessment,
        input_sha: &str,
    ) -> Result<String, AssessmentFailure> {
        if self.lane != replay.lane {
            return Err(invalid("forecast and provenance lanes must agree").into());
        }
        // Reject a stale or mistyped binding even when it names another cohort in this transcript.
        for (alias, binding) in &self.bindings {
            if replay.forecasts.get(alias) != Some(&binding.forecast_id) {
                return Err(temporal(format!(
                    "provenance binding {alias:?} does not name its frozen forecast ID"
                ))
                .into());
            }
        }
        let mut checked = Vec::new();
        for member in &report.per_member {
            let record = replay
                .ledger
                .forecast(member.forecast_id)
                .ok_or_else(|| invalid("assessment forecast missing"))?;
            let alias = replay
                .aliases
                .get(&member.forecast_id)
                .ok_or_else(|| invalid("assessment alias missing"))?;
            let binding = self.bindings.get(alias).ok_or_else(|| {
                temporal(format!(
                    "forecast {alias:?} has no provenance binding; every cohort member is required"
                ))
            })?;
            let anchor = self.anchors.get(&binding.anchor).ok_or_else(|| {
                temporal(format!(
                    "forecast {alias:?} names absent anchor {:?}",
                    binding.anchor
                ))
            })?;
            let root = member.forecast_id;
            if let Some(node) = self.graph.node(&root)
                && (node.kind != NodeKind::Forecast
                    || node.parents.is_empty()
                    || !matches!(node.availability, Availability::Derived { performed_at: Some(t), .. } if t == record.registered_ns))
            {
                return Err(temporal(format!("forecast {alias:?}: root {root} must be a derived Forecast with declared input parents and performed_at equal to registered_at")).into());
            }
            let cut = ConeCut {
                decision_ns: record.registered_ns,
                anchor: anchor.clone(),
            };
            let cone = self
                .graph
                .check(root, &cut)
                .map_err(|e| failure(alias, root, record.registered_ns, e))?;
            let nodes = cone
                .nodes()
                .iter()
                .map(|id| js(&id.to_string()))
                .collect::<Vec<_>>()
                .join(",");
            let observations = cone
                .nodes()
                .iter()
                .filter_map(|id| {
                    let node = self.graph.node(id)?;
                    if node.kind != NodeKind::Observation
                        || !matches!(node.availability, Availability::Source { .. })
                    {
                        return None;
                    }
                    let stamp = self
                        .observation_stamps
                        .get(id)
                        .map_or_else(|| "null".into(), stamp_json);
                    Some(format!(
                        "{{\"id\":{},\"stamp\":{stamp}}}",
                        js(&id.to_string())
                    ))
                })
                .collect::<Vec<_>>()
                .join(",");
            checked.push(format!(
                "{{\"forecast\":{},\"forecast_id\":{},\"decision_cut\":{},\"anchor\":{},\"cone_digest\":{},\"nodes\":[{}],\"source_observations\":[{}]}}",
                js(alias), js(&root.to_string()), utc(record.registered_ns), js(&binding.anchor), js(&cone.digest().to_hex()), nodes, observations
            ));
        }
        Ok(format!(
            "{{\"status\":\"checked\",\"scope\":\"declared_ancestry_at_registration\",\"provenance_sha256\":{},\"time_evidence\":\"supplied_not_verified\",\"generator_replay\":\"not_performed\",\"forecasts\":[{}]}}",
            js(input_sha),
            checked.join(",")
        ))
    }
}

pub(super) fn verify(
    path: &Path,
    replay: &Replay,
    report: &Assessment,
) -> Result<String, AssessmentFailure> {
    let bytes = std::fs::read(path).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("forecast provenance {}: {e}", path.display()),
        )
    })?;
    let text =
        std::str::from_utf8(&bytes).map_err(|_| invalid("forecast provenance must be UTF-8"))?;
    Bundle::parse(text)?.verify(replay, report, &sha256(&bytes).to_hex())
}

/// Provenance must preserve a live registration's exact nanoseconds. The journal's frozen request
/// grammar remains unchanged; only supplied provenance timestamps admit fractional seconds.
fn timestamp(text: &str) -> Result<i64, Refusal> {
    let Some((whole, fraction)) = text.split_once('.') else {
        return super::time(text);
    };
    let invalid_time = || {
        invalid(format!(
            "{text:?} must be UTC with 1..=9 fractional second digits within the signed nanosecond range"
        ))
    };
    let fraction = fraction
        .strip_suffix('Z')
        .filter(|digits| {
            (1..=9).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
        })
        .ok_or_else(invalid_time)?;
    let seconds = super::parse_utc(&format!("{whole}Z")).ok_or_else(invalid_time)?;
    let mut nanos = fraction
        .bytes()
        .fold(0_i128, |n, byte| n * 10 + i128::from(byte - b'0'));
    for _ in fraction.len()..9 {
        nanos *= 10;
    }
    i64::try_from(i128::from(seconds) * 1_000_000_000 + nanos).map_err(|_| invalid_time())
}

fn stamp_json(stamp: &QuadTemporalStamp) -> String {
    let valid = stamp.physical_valid_time();
    let record = stamp.record_time();
    format!(
        "{{\"physical_valid_from\":{},\"physical_valid_through\":{},\"collected_at\":{},\"available_at\":{},\"recorded_at\":{},\"record_cell\":{},\"seq\":{}}}",
        utc(valid.start_ns),
        utc(valid.end_ns),
        utc(stamp.collection_time()),
        utc(stamp.availability_time()),
        utc(record.wall_ns()),
        js(record.cell()),
        record.seq()
    )
}

pub(crate) fn node(
    entry: &fmine_registry::toml_subset::TomlRow,
) -> Result<(TemporalNode, Option<QuadTemporalStamp>), Refusal> {
    let row = &Row(entry);
    row.allowed(
        &[
            "id",
            "kind",
            "parents",
            "origin",
            "available_at",
            "performed_at",
            "physical_valid_from",
            "physical_valid_through",
            "collected_at",
            "record_cell",
            "seq",
            "recorded_at",
        ],
        &[],
    )?;
    let id = object_id(row.string("id")?)?;
    let kind = match row.string("kind")? {
        "observation" => NodeKind::Observation,
        "attested_interpretation" => NodeKind::AttestedInterpretation,
        "fitted_parameters" => NodeKind::FittedParameters,
        "correlation_card" => NodeKind::CorrelationCard,
        "exclusion_act" => NodeKind::ExclusionAct,
        "price_deck" => NodeKind::PriceDeck,
        "registry_row" => NodeKind::RegistryRow,
        "reference_prior" => NodeKind::ReferencePrior,
        "claim" => NodeKind::Claim,
        "forecast" => NodeKind::Forecast,
        "decision" => NodeKind::Decision,
        "recipe" => NodeKind::Recipe,
        other => return Err(invalid(format!("unknown temporal node kind {other:?}"))),
    };
    let parents = row
        .optional_string("parents")?
        .map(|s| s.split(',').map(|s| object_id(s.trim())).collect())
        .transpose()?
        .unwrap_or_default();
    let available_at = row
        .optional_string("available_at")?
        .map(timestamp)
        .transpose()?;
    let performed_at = row
        .optional_string("performed_at")?
        .map(timestamp)
        .transpose()?;
    let availability = match row.string("origin")? {
        "source" if performed_at.is_none() => Availability::Source { available_at },
        "derived" => Availability::Derived {
            performed_at,
            declared_available_at: available_at,
        },
        _ => {
            return Err(invalid(
                "origin must be source without performed_at, or derived",
            ));
        }
    };
    let cell = row.optional_string("record_cell")?;
    let seq = row.optional_integer("seq")?;
    let recorded_at = row
        .optional_string("recorded_at")?
        .map(timestamp)
        .transpose()?;
    let recorded_at = match (cell, seq, recorded_at) {
        (None, None, None) => None,
        (Some(cell), Some(_), Some(at)) => Some(RecordTime::new(
            cell,
            sequence(row)?,
            at,
            TimeEvidence::OfflineUncertain,
        )),
        _ => {
            return Err(invalid(
                "record_cell, seq and recorded_at must be supplied together",
            ));
        }
    };
    let physical_from = row.optional_string("physical_valid_from")?;
    let physical_through = row.optional_string("physical_valid_through")?;
    let collection = row.optional_string("collected_at")?;
    let is_source_observation =
        kind == NodeKind::Observation && matches!(availability, Availability::Source { .. });
    let stamp = match (physical_from, physical_through, collection) {
        (None, None, None) => None,
        (Some(from), Some(through), Some(collected)) if is_source_observation => {
            let at = available_at
                .ok_or_else(|| temporal("a stamped observation requires available_at".into()))?;
            let record = recorded_at.as_ref().ok_or_else(|| {
                temporal("a stamped observation requires ledger record metadata".into())
            })?;
            let valid = ValidTime::new(timestamp(from)?, timestamp(through)?)
                .map_err(|e| temporal(e.to_string()))?;
            let stamp = QuadTemporalStamp::new(valid, timestamp(collected)?, at, record.clone())
                .map_err(|e| temporal(e.to_string()))?;
            Some(stamp)
        }
        _ => {
            return Err(temporal(
                "physical_valid_from, physical_valid_through and collected_at belong together on a source observation".into(),
            ));
        }
    };
    Ok((
        TemporalNode {
            id,
            kind,
            parents,
            availability,
            recorded_at,
        },
        stamp,
    ))
}

fn object_id(text: &str) -> Result<ObjectId, Refusal> {
    text.parse()
        .map_err(|e| invalid(format!("invalid provenance object ID {text:?}: {e}")))
}

fn sequence(row: &Row<'_>) -> Result<u64, Refusal> {
    row.optional_integer("seq")?
        .and_then(|n| u64::try_from(n).ok())
        .ok_or_else(|| invalid("seq must be a nonnegative integer"))
}

fn temporal(message: String) -> Refusal {
    Refusal::new(RefusalCode::TemporalConeViolation110, message)
}

fn failure(alias: &str, root: ObjectId, cut: i64, error: ConeError) -> AssessmentFailure {
    let frontier = if let ConeError::Violation(violation) = &error {
        violation.frontier().iter().map(|v| {
            let path = v.path.iter().map(|id| js(&id.to_string())).collect::<Vec<_>>().join(",");
            format!(
                "{{\"node\":{},\"kind\":{},\"available_at\":{},\"record_cell\":{},\"record_seq\":{},\"after_cut\":{},\"after_anchor\":{},\"path\":[{}]}}",
                js(&v.node.to_string()), js(&format!("{:?}", v.kind)), utc(v.available_at),
                js(v.recorded_at.cell()), v.recorded_at.seq(), v.after_cut, v.after_anchor, path
            )
        }).collect::<Vec<_>>().join(",")
    } else {
        String::new()
    };
    AssessmentFailure {
        diagnostics: Some(format!(
            "{{\"temporal_validation\":{{\"status\":\"refused\",\"forecast\":{},\"root\":{},\"decision_cut\":{},\"detail\":{},\"frontier\":[{}],\"generator_replay\":\"not_performed\"}}}}",
            js(alias),
            js(&root.to_string()),
            utc(cut),
            js(&error.to_string()),
            frontier
        )),
        refusal: error.refusal(),
    }
}

include!("../../../xtask/testdata/forecast/provenance_controls.rs");
