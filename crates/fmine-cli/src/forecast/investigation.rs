//! DESIGN (BD-051, plan §10.5): durable responses to saved original-publication monitor alarms.
//! Cases record declared responsibility and human review; they neither authenticate a reviewer nor retrain.

use std::fmt::Write as _;
use std::path::Path;

use fmine_calib::ledger::investigation::{
    InvestigationTrigger, MonitorKind, OpenCase, ResolutionKind, ResolveCase,
};
use fmine_calib::spatial::{self, SpatialMonitorKind};
use fmine_calib::{Assessment, ForecastValue, Qty};
use fmine_claim::forecast_journal::MAX_OPERATION_BYTES;
use fmine_core::{Digest32, anchor::SourceAnchor};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_io::forecast::{decode_hex_field, encode_hex_field};
use fmine_numerics::eproc::coverage::{BernoulliCoverageProcess, CoverageSnapshot};

use super::{Replay, Row, hex, invalid, js, live, parse_subset, utc};

pub(super) const ROBOT_DOCS_JSON: &str = r#"{"schema":"fmine.forecast-investigations.v1","commands":["forecast journal investigate","forecast journal resolve-investigation","forecast journal rearm-investigation"],"writer":"Each takes --journal, --head, --request and --trust-host-clock. The writer assigns all event times; requests cannot backdate them.","open_table":"investigation","open_fields":["id","assessment","monitor","owner_role","deadline","hypotheses","probes"],"source":"assessment is the exact digest of an already persisted, result-bound assessment in this journal. monitor is coverage or cusum. The original first crossing and outcome event are derived from that assessment, including when its descriptive scores use restatements. A repeated original alarm cannot open another case.","spatial_open_table":"spatial_investigation","spatial_fields":["id","input","as_of_ns","monitor","owner_role","deadline","hypotheses","probes"],"spatial_source":"input names a spatial-monitor worksheet. as_of_ns is a nonnegative integer UTC nanosecond cutoff, at or before the writer's earliest clock bound. monitor is spatial_location or spatial_dispersion. The selected null's first threshold crossing is calculated from the retained exact worksheet; source SHA-256 and assessment digest are checked on replay. Renaming the source, changing formatting or appending later observations cannot reopen the same semantic alarm prefix. Sources and times remain Assumed/Internal declarations, not authenticated or independently preregistered evidence.","spatial_limits":"Worksheet at most 32 KiB; complete hex-encoded evidence and case declarations must fit the 64 KiB operation limit. No truncation. Replay performs no source-file reads and refuses numerical digest drift. Spatial rearming is unavailable until prospective spatial registration exists; a forecast cohort cannot substitute.","declarations":"deadline is a future UTC instant. hypotheses is a pipe-separated list of at least two HYP-labelled competing explanations; probes is a pipe-separated list in the owner's declared priority order. No expected-loss reduction or VOI ranking is computed or independently verified.","resolution_table":"investigation_resolution","resolution_fields":["id","kind","human_review","human_role","rationale","evidence"],"resolution_kinds":["hypothesis_added","recalibrated","data_defect","false_alarm_logged"],"review":"human_review must explicitly be human. This records an unverified role declaration and cited explanation, not authentication, permission or proof that a corrective action occurred. It does not amend any forecast or clear an alarm.","rearm_table":"investigation_rearm","rearm_fields":["id","cohort"],"rearm":"After resolution, link a distinct newly frozen prospective cohort with the same monitor kind and no recorded outcomes. Original monitoring history and calibration flags are never reset.","read":"forecast journal inspect exposes retained cases, original alarm evidence, resolutions, successor cohorts and digests without sampling time. Old journal operation bytes and saved assessment digests remain unchanged; forecast transitions use operation v18 and spatial openings use v19."}"#;

/// DESIGN (bd-1k70.1). A later hit can pull the final statistic below the alarm threshold.
/// Reconstruct only the original prefix that triggered the review, independent of restatements.
#[derive(Debug)]
pub(super) struct CoverageAlarm {
    cut_ns: i64,
    support: String,
    conditional_null: String,
    probability: f64,
    interval: (Qty<ForecastValue>, Qty<ForecastValue>),
    hit: bool,
    snapshot: CoverageSnapshot,
    originals: Vec<OriginalF2>,
}

/// DESIGN. Link to the exact (forecast, sequence) admission, never the latest vintage.
#[derive(Debug)]
struct OriginalF2 {
    id: super::ObjectId,
    seq: u64,
    digest: Digest32,
    claim: Option<fmine_claim::ClaimId>,
    ratio: String,
    interval: (Qty<ForecastValue>, Qty<ForecastValue>),
    hit: bool,
}

impl CoverageAlarm {
    fn from_report(report: &Assessment, state: &Replay) -> Result<Self, Refusal> {
        let coverage = report
            .coverage_monitor
            .as_ref()
            .ok_or_else(|| invalid("coverage alarm requires a frozen monitor"))?;
        let probability = coverage.null_probability.value();
        let mut process =
            BernoulliCoverageProcess::new(probability, coverage.policy.alarm_alpha.value())
                .map_err(|e| invalid(e.to_string()))?;
        let mut originals = Vec::new();
        for observation in &coverage.observations {
            let id = observation.member.forecast_id;
            if state.gold_targets.contains_key(&id) {
                let (seq, digest) = observation
                    .member
                    .selected_event
                    .ok_or_else(|| invalid("missing original F2 event"))?;
                let admission = state
                    .gold_admissions
                    .get(&(id, seq))
                    .ok_or_else(|| invalid("missing original F2 worksheet"))?;
                originals.push(OriginalF2 {
                    id,
                    seq,
                    digest,
                    claim: admission.claim,
                    ratio: crate::recon::fraction(admission.ratio),
                    interval: observation.interval,
                    hit: observation.hit,
                });
            }
            let snapshot = process
                .observe(observation.hit)
                .map_err(|e| invalid(e.to_string()))?;
            if snapshot.alarmed() {
                if snapshot.first_crossing != coverage.snapshot.first_crossing {
                    return Err(invalid("original coverage crossing changed during replay"));
                }
                return Ok(Self {
                    cut_ns: report.as_of_ns,
                    support: coverage.policy.support.clone(),
                    conditional_null: coverage.policy.conditional_null.clone(),
                    probability,
                    interval: observation.interval,
                    hit: observation.hit,
                    snapshot,
                    originals,
                });
            }
        }
        Err(invalid("coverage monitor has no retained alarm"))
    }

    fn json(&self) -> String {
        let s = self.snapshot;
        let mut prefix = String::new();
        if !self.originals.is_empty() {
            let links = self.originals.iter().map(|o| format!(
                r#"{{"forecast_id":"{}","event_seq":{},"event_digest":"{}","claim_id":{},"ratio":{},"interval":{},"hit":{}}}"#,
                o.id, o.seq, o.digest, o.claim.map_or_else(|| "null".into(), |id| js(&id.to_string())),
                js(&o.ratio), super::pair(o.interval), o.hit,
            )).collect::<Vec<_>>().join(",");
            prefix = format!(",\"original_f2\":[{links}]");
        }
        format!(
            r#"{{"assessment_cut_ns":{},"support":{},"conditional_null":{},"assumption_verified":false,"null_probability":{},"interval":{},"hit":{},"n_observed":{},"hits":{},"log_e_value":{},"log_threshold":{},"e_value":{},"threshold":{}{prefix}}}"#,
            self.cut_ns,
            js(&self.support),
            js(&self.conditional_null),
            self.probability,
            super::pair(self.interval),
            self.hit,
            s.n,
            s.hits,
            s.log_e_value,
            s.log_threshold,
            super::optional_number(s.e_value()),
            super::optional_number(s.threshold()),
        )
    }

    fn markdown(&self, state: &Replay) -> String {
        use crate::guidance::text;
        let s = self.snapshot;
        let evidence = match (s.e_value(), s.threshold()) {
            (Some(value), Some(threshold)) => {
                format!("The e-value reached {value:.6} against a threshold of {threshold:.6}.")
            }
            _ => format!(
                "Log evidence {} reached the log threshold {}.",
                s.log_e_value, s.log_threshold
            ),
        };
        let mut description = format!(
            "At first crossing, {} of {} original observations fell inside their intervals. The crossing observation {} [{}, {}]. {evidence} The assessment uses evidence available by {} for {}. The assumed conditional hit probability of {} is unverified ({}).",
            s.hits,
            s.n,
            if self.hit {
                "fell inside"
            } else {
                "fell outside"
            },
            self.interval.0.value(),
            self.interval.1.value(),
            super::utc_text(self.cut_ns),
            text(&self.support),
            self.probability,
            text(&self.conditional_null),
        );
        for o in &self.originals {
            let claim = o
                .claim
                .map_or_else(|| "unbound (v20)".into(), |id| id.to_string());
            let _ = write!(
                description,
                "\n\n- {} event {}. Original F2 {} {} [{}, {}]. Claim {claim}.",
                text(state.alias(o.id)),
                o.seq,
                o.ratio,
                if o.hit { "inside" } else { "outside" },
                o.interval.0.value(),
                o.interval.1.value()
            );
        }
        description
    }
}

fn declarations(row: &Row<'_>, key: &str) -> Result<Vec<String>, Refusal> {
    let values: Vec<_> = row.string(key)?.split('|').map(str::trim).collect();
    if values.iter().any(|value| value.is_empty()) {
        return Err(invalid(format!(
            "{key} must not contain an empty declaration"
        )));
    }
    Ok(values.into_iter().map(str::to_string).collect())
}

const OPEN_FIELDS: &[&str] = &[
    "id",
    "monitor",
    "owner_role",
    "deadline",
    "hypotheses",
    "probes",
];

fn opening(row: &Row<'_>, opened_ns: i64) -> Result<OpenCase, Refusal> {
    Ok(OpenCase {
        case_id: row.string("id")?.into(),
        owner_role: row.string("owner_role")?.into(),
        deadline_ns: row.time("deadline")?,
        opened_ns,
        hypotheses: declarations(row, "hypotheses")?,
        probes: declarations(row, "probes")?,
    })
}

fn cutoff(row: &Row<'_>) -> Result<i64, Refusal> {
    row.optional_integer("as_of_ns")?
        .filter(|cut| *cut >= 0)
        .ok_or_else(|| invalid("as_of_ns must be nonnegative UTC Unix nanoseconds"))
}

/// Admission retains the exact worksheet; reopening never consults the mutable input path.
pub(super) fn prepare(root: &Path, request: &Path) -> Result<(String, &'static str), Refusal> {
    let request = live::read_request(&root.join(request))?;
    let doc = parse_subset(&request).map_err(|error| invalid(error.to_string()))?;
    if !doc.top.is_empty() || doc.rows.len() != 1 {
        return Err(invalid(
            "investigation request needs one table and no top-level fields",
        ));
    }
    if doc.rows[0].table == "investigation" {
        return Ok((request, "investigation"));
    }
    if doc.rows[0].table != "spatial_investigation" {
        return Err(invalid(
            "expected investigation or spatial_investigation request",
        ));
    }
    let row = Row(&doc.rows[0]);
    row.allowed(OPEN_FIELDS, &["input", "as_of_ns"])?;
    let cut = cutoff(&row)?;
    let monitor = SpatialMonitorKind::parse(row.string("monitor")?)?;
    let (worksheet, source) = crate::worksheet_input::read(
        &root.join(row.string("input")?),
        "spatial monitor worksheet",
        (MAX_OPERATION_BYTES / 2) as u64,
    )?;
    let receipt = spatial::evaluate_as_of(&worksheet, source.clone(), cut)?;
    receipt.alarm_trigger(monitor)?;
    let mut stored = String::from("[[spatial_investigation]]\n");
    for field in OPEN_FIELDS {
        let value = live::toml_string(row.string(field)?)?;
        let _ = writeln!(stored, "{field} = {value}");
    }
    let _ = writeln!(stored, "as_of_ns = {cut}");
    for (key, value) in [
        ("source_path", source.artifact_path),
        ("source_sha256", Digest32(source.artifact_sha256).to_hex()),
        ("source_locator", source.locator),
        ("worksheet_hex", encode_hex_field(worksheet.as_bytes())),
        ("assessment_digest", receipt.digest().into()),
    ] {
        let _ = writeln!(stored, "{key} = {}", live::toml_string(&value)?);
    }
    if stored.len() > MAX_OPERATION_BYTES {
        return Err(invalid(
            "complete spatial evidence exceeds the journal operation limit; observations are never truncated",
        ));
    }
    Ok((stored, "spatial_investigation"))
}

fn apply_spatial(
    state: &mut Replay,
    row: Row<'_>,
    lower_ns: i64,
    upper_ns: i64,
) -> Result<(), Refusal> {
    row.allowed(
        OPEN_FIELDS,
        &[
            "as_of_ns",
            "source_path",
            "source_sha256",
            "source_locator",
            "worksheet_hex",
            "assessment_digest",
        ],
    )?;
    let cut = cutoff(&row)?;
    if cut > lower_ns {
        return Err(Refusal::new(
            RefusalCode::LateRegistration206,
            "spatial evidence cut exceeds the writer's earliest possible time",
        ));
    }
    let worksheet = decode_hex_field(row.string("worksheet_hex")?)
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(|| {
            invalid("retained spatial worksheet must be canonical hex of UTF-8 bytes")
        })?;
    let source = SourceAnchor::new(
        row.string("source_path")?,
        hex(row.string("source_sha256")?)?.0,
        row.string("source_locator")?,
    );
    let receipt = spatial::evaluate_as_of(&worksheet, source, cut)?;
    if receipt.digest_bytes() != hex(row.string("assessment_digest")?)? {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "retained spatial assessment differs from source replay; history is not reinterpreted",
        ));
    }
    state.investigations.open_spatial(
        &receipt,
        SpatialMonitorKind::parse(row.string("monitor")?)?,
        opening(&row, upper_ns)?,
    )?;
    Ok(())
}

pub(super) fn apply(
    state: &mut Replay,
    row: Row<'_>,
    lower_ns: i64,
    upper_ns: i64,
) -> Result<(), Refusal> {
    match row.0.table.as_str() {
        "spatial_investigation" => apply_spatial(state, row, lower_ns, upper_ns)?,
        "investigation" => {
            row.allowed(
                &[
                    "id",
                    "assessment",
                    "monitor",
                    "owner_role",
                    "deadline",
                    "hypotheses",
                    "probes",
                ],
                &[],
            )?;
            let digest = hex(row.string("assessment")?)?;
            if !live::digest_is_bound(state, digest) {
                return Err(invalid(
                    "an investigation requires a persisted, result-bound assessment",
                ));
            }
            let report = live::persisted_report(state, digest)?;
            if report.as_of_ns > lower_ns {
                return Err(invalid(
                    "investigation evidence cut exceeds the writer's earliest time",
                ));
            }
            let monitor = MonitorKind::parse(row.string("monitor")?)?;
            let case = state
                .investigations
                .open(&report, monitor, opening(&row, upper_ns)?)?;
            if monitor == MonitorKind::Coverage {
                let id = case.case_id.clone();
                let alarm = CoverageAlarm::from_report(&report, state)?;
                state.coverage_alarms.insert(id, alarm);
            }
        }
        "investigation_resolution" => {
            row.allowed(
                &[
                    "id",
                    "kind",
                    "human_review",
                    "human_role",
                    "rationale",
                    "evidence",
                ],
                &[],
            )?;
            if row.string("human_review")? != "human" {
                return Err(invalid(
                    "case resolution requires an explicit human-review declaration",
                ));
            }
            state.investigations.resolve(
                row.string("id")?,
                ResolveCase {
                    kind: ResolutionKind::parse(row.string("kind")?)?,
                    human_role: row.string("human_role")?.into(),
                    rationale: row.string("rationale")?.into(),
                    evidence: row.string("evidence")?.into(),
                    recorded_ns: upper_ns,
                },
            )?;
        }
        "investigation_rearm" => {
            row.allowed(&["id", "cohort"], &[])?;
            let name = row.string("cohort")?;
            let cohort = state.cohorts.get(name).copied().ok_or_else(|| {
                invalid("investigation successor cohort is not frozen in this journal")
            })?;
            // Physical-interval forecasts must remain prospective at rearm as well as at freeze.
            // Their ordinary outcome deadline is later than the beginning of the measured interval.
            super::assumption::validate_cohort(state, name, upper_ns)?;
            let members = &state
                .ledger
                .cohort(cohort)
                .ok_or_else(|| invalid("investigation successor cohort is missing"))?
                .spec
                .members;
            if members.iter().any(|id| {
                state
                    .plant_registration_starts
                    .get(id)
                    .is_some_and(|start| upper_ns >= *start)
            }) {
                return Err(invalid(
                    "investigation rearm must precede every plant physical interval's start",
                ));
            }
            state
                .investigations
                .rearm(row.string("id")?, &state.ledger, cohort, upper_ns)?;
        }
        _ => return Err(invalid("unknown investigation operation")),
    }
    Ok(())
}

/// Optional projection preserves the output of journals that contain no investigation operations.
pub(super) fn json_field(state: &Replay, recorded_ns: i64) -> Result<String, Refusal> {
    let mut cases = Vec::new();
    for case in state.investigations.iter() {
        let resolution = case.resolution.as_ref().map_or_else(|| "null".into(), |resolution| {
            format!(
                "{{\"kind\":{},\"human_role\":{},\"human_identity_verified\":false,\"rationale\":{},\"evidence\":{},\"recorded_ns\":{},\"digest\":{}}}",
                js(resolution.kind.as_str()), js(&resolution.human_role), js(&resolution.rationale),
                js(&resolution.evidence), resolution.recorded_ns, js(&resolution.digest.to_hex()),
            )
        });
        let rearm = case.rearm.as_ref().map_or_else(
            || "null".into(),
            |rearm| {
                format!(
                    "{{\"cohort\":{},\"recorded_ns\":{},\"digest\":{}}}",
                    js(&rearm.cohort.to_hex()),
                    rearm.recorded_ns,
                    js(&rearm.digest.to_hex())
                )
            },
        );
        let strings =
            |values: &[String]| values.iter().map(|v| js(v)).collect::<Vec<_>>().join(",");
        let trigger = match &case.trigger {
            InvestigationTrigger::Forecast(trigger) => {
                let evidence = if trigger.monitor == MonitorKind::Coverage {
                    let alarm = state
                        .coverage_alarms
                        .get(&case.case_id)
                        .ok_or_else(|| invalid("coverage case missing original alarm evidence"))?;
                    format!(",\"at_first_crossing\":{}", alarm.json())
                } else {
                    String::new()
                };
                format!(
                    "{{\"cohort\":{},\"monitor\":{},\"first_crossing\":{},\"member\":{}{evidence}}}",
                    js(&trigger.cohort.to_hex()),
                    js(trigger.monitor.as_str()),
                    trigger.first_crossing,
                    state.member_json(&trigger.member)?,
                )
            }
            InvestigationTrigger::Spatial(trigger) => trigger.to_json(),
        };
        cases.push(format!(
            "{{\"id\":{},\"state\":{},\"owner_role\":{},\"opened_ns\":{},\"deadline_ns\":{},\"overdue_at_recorded_time\":{},\"assessment_digest\":{},\"opening_digest\":{},\"digest\":{},\"trigger\":{trigger},\"hypotheses\":[{}],\"probes_in_declared_order\":[{}],\"probe_ranking_verified\":false,\"resolution\":{resolution},\"rearm\":{rearm}}}",
            js(&case.case_id), js(case.state()), js(&case.owner_role), case.opened_ns, case.deadline_ns,
            case.is_overdue(recorded_ns), js(&case.assessment_digest.to_hex()), js(&case.opening_digest.to_hex()),
            js(&case.digest.to_hex()),
            strings(&case.hypotheses), strings(&case.probes),
        ));
    }
    Ok(if cases.is_empty() {
        String::new()
    } else {
        format!(",\"investigations\":[{}]", cases.join(","))
    })
}

pub(super) fn markdown(state: &Replay, recorded_ns: i64) -> String {
    use crate::guidance::text;
    let mut out = String::new();
    for case in state.investigations.iter() {
        if out.is_empty() {
            out.push_str("\n## Monitor investigations\n\nOriginal alarm evidence is retained. Hypotheses, probe order and human-review roles are supplied declarations; neither diagnosis nor reviewer identity is verified. A resolution does not clear an alarm or recalibrate a model.\n");
        }
        let trigger = match &case.trigger {
            InvestigationTrigger::Forecast(trigger) => {
                let event = trigger
                    .member
                    .selected_event
                    .map_or_else(|| "none".into(), |(_, digest)| digest.to_hex());
                let evidence = state
                    .coverage_alarms
                    .get(&case.case_id)
                    .map_or_else(String::new, |alarm| format!(" {}", alarm.markdown(state)));
                format!(
                    "{} alarm at original observation {}; forecast {}; event {event}.{evidence}",
                    trigger.monitor.as_str(),
                    trigger.first_crossing,
                    text(state.alias(trigger.member.forecast_id)),
                )
            }
            InvestigationTrigger::Spatial(trigger) => {
                let crossing = trigger.crossing();
                let observation = &crossing.value.observation;
                format!(
                    "{} alarm at observation {} (sequence {}); declared availability {} ns; evidence cut {} ns. Crossing Claim: {}. Source locator: {}. Semantic prefix: {}. Evidence remains Assumed/Internal; observation authenticity, model calibration and prospective registration are not verified.",
                    trigger.monitor().as_str(),
                    text(&observation.id),
                    crossing.value.sequence,
                    observation.available_ns,
                    trigger.cutoff_ns(),
                    crossing.claim_id,
                    text(&observation.declared_locator),
                    trigger.prefix_digest(),
                )
            }
        };
        let _ = writeln!(
            out,
            "\n### {} — {}\n\nOwner: {}. Deadline: {}. Overdue at the journal's last recorded time: {}.\n\nSaved assessment: {}. {trigger}\n\nOpening digest: {}. Current case digest: {}.\n\nCompeting explanations:",
            text(&case.case_id),
            case.state(),
            text(&case.owner_role),
            utc(case.deadline_ns),
            case.is_overdue(recorded_ns),
            case.assessment_digest,
            case.opening_digest,
            case.digest
        );
        out.push('\n');
        for hypothesis in &case.hypotheses {
            let _ = writeln!(out, "- {}", text(hypothesis));
        }
        out.push_str("\nProbes in declared priority order (VOI not verified):\n\n");
        for (i, probe) in case.probes.iter().enumerate() {
            let _ = writeln!(out, "{}. {}", i + 1, text(probe));
        }
        if let Some(resolution) = &case.resolution {
            let _ = writeln!(
                out,
                "\nResolution: {}. Declared human role: {}. Rationale: {}. Evidence: {}. Recorded at {}.\n",
                resolution.kind.as_str(),
                text(&resolution.human_role),
                text(&resolution.rationale),
                text(&resolution.evidence),
                utc(resolution.recorded_ns)
            );
        }
        if let Some(rearm) = &case.rearm {
            let _ = writeln!(
                out,
                "\nRearmed through new prospective cohort {} at {}; the old monitor is unchanged.\n",
                rearm.cohort,
                utc(rearm.recorded_ns)
            );
        }
    }
    out
}
