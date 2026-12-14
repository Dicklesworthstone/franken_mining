//! DESIGN (BD-225, §22.1): verified forecast references for a decision and saved score retrieval.
//! The original journal prefix, complete cohort membership and frozen rules retain their identities.
//! Determinism: DeterministicPerIsa (inherited forecast replay and scoring).

use std::collections::BTreeSet;
use std::path::Path;

use crate::forecast::{Row, assumption, hex, plant, segments};
use fmine_calib::ledger::OutcomeKind;
use fmine_calib::ledger::segments::ForecastSegment;
use fmine_core::ObjectId;
use fmine_registry::toml_subset::TomlRow;

use super::{
    Digest32, Entry, Journal, Refusal, RefusalCode, Replay, absent, apply, digest_is_bound,
    invalid, late, persisted_report, proof::registration_deadline, replay, version_counts,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CohortReference {
    pub name: String,
    pub digest: Digest32,
    pub frozen_at_ns: i64,
    /// DESIGN. Earliest outcome deadline or physical start across the frozen cohort.
    pub prospective_until_ns: i64,
    pub members: Vec<ObjectId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Commitments {
    pub cell_id: String,
    pub head: Digest32,
    pub sequence: u64,
    pub latest_ns: i64,
    pub cohorts: Vec<CohortReference>,
}

pub(crate) struct SavedAssessment {
    pub cohort: Digest32,
    pub digest: Digest32,
    pub report: String,
}

fn integrity(detail: &str) -> Refusal {
    Refusal::new(RefusalCode::DigestMismatch505, detail)
}

fn references(state: &Replay, names: &[String]) -> Result<Vec<CohortReference>, Refusal> {
    if names.is_empty() || names.len() > 32 {
        return Err(invalid(
            "a decision needs one through 32 frozen forecast cohorts",
        ));
    }
    let mut names = names.to_vec();
    names.sort();
    if names.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(invalid("a decision cannot repeat a forecast cohort"));
    }
    names
        .into_iter()
        .map(|name| {
            let digest = state.cohorts.get(&name).copied().ok_or_else(|| {
                absent(format!("decision forecast cohort {name:?} is not frozen"))
            })?;
            let cohort = state
                .ledger
                .cohort(digest)
                .ok_or_else(|| absent("decision forecast cohort is unavailable"))?;
            let mut prospective_until_ns = i64::MAX;
            for member in &cohort.spec.members {
                let forecast = state
                    .ledger
                    .forecast(*member)
                    .ok_or_else(|| absent("decision forecast member is unavailable"))?;
                if !state.ledger.outcomes(*member).is_empty() {
                    return Err(late(
                        "decision forecast commitments must precede every recorded member outcome",
                    ));
                }
                prospective_until_ns =
                    prospective_until_ns.min(registration_deadline(state, forecast));
            }
            Ok(CohortReference {
                name,
                digest,
                frozen_at_ns: cohort.spec.frozen_at_ns,
                prospective_until_ns,
                members: cohort.spec.members.clone(),
            })
        })
        .collect()
}

/// Keep the shared journal lock alive through the decision append. This prevents an outcome append
/// between verification of the requested final head and admission of the decision.
pub(crate) fn admit(
    path: &Path,
    head: Digest32,
    names: &[String],
) -> Result<(Journal, Commitments), Refusal> {
    let journal = Journal::open_read(path, Some(head))?;
    let state = replay(&journal)?;
    let last = journal
        .records()
        .last()
        .ok_or_else(|| absent("decision forecast journal is empty"))?;
    let commitments = Commitments {
        cell_id: journal.header().cell_id.clone(),
        head,
        sequence: last.sequence,
        latest_ns: last.time_bounds(journal.header())?.1,
        cohorts: references(&state, names)?,
    };
    Ok((journal, commitments))
}

/// DESIGN (bd-2u9x.1). Verify each decision at its own prefix, before later outcomes
/// enter the replay. Decisions can share a prefix or refer to prefixes out of order.
fn verified_replay(
    journal: &Journal,
    mut checks: Vec<(&Commitments, i64)>,
) -> Result<Replay, Refusal> {
    checks.sort_by_key(|(c, _)| c.sequence);
    let mut state = Replay {
        lane: "supplied".into(),
        ..Replay::default()
    };
    let mut next = 1;
    for (commitments, decision_latest_ns) in checks {
        let position = usize::try_from(commitments.sequence)
            .map_err(|_| invalid("decision forecast prefix sequence exceeds capacity"))?;
        let prefix = journal
            .records()
            .get(position)
            .filter(|record| matches!(record.entry, Entry::Operation(_)))
            .ok_or_else(|| absent("decision forecast prefix is absent from this history"))?;
        if journal.header().cell_id != commitments.cell_id
            || prefix.chain_head()? != commitments.head
            || prefix.time_bounds(journal.header())?.1 != commitments.latest_ns
        {
            return Err(integrity(
                "decision forecast prefix does not match the retained commitment",
            ));
        }
        for record in &journal.records()[next..position + 1] {
            apply(&mut state, record, journal.header(), None)?;
        }
        next = position + 1;
        let names = commitments
            .cohorts
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>();
        let mut verified = references(&state, &names)?;
        for (actual, stored) in verified.iter_mut().zip(&commitments.cohorts) {
            if decision_latest_ns >= actual.prospective_until_ns {
                return Err(late(
                    "decision clock reaches a frozen member's prospective cutoff",
                ));
            }
            // DESIGN (bd-2u9x.2). Earlier v4 writers retained the earliest period end
            // for report-only cohorts. Accept that exact encoding only after checking
            // the original decision against the independently replayed physical start.
            if actual.prospective_until_ns != stored.prospective_until_ns
                && actual
                    .members
                    .iter()
                    .filter_map(|id| state.assumption_admissions.get(id))
                    .map(|a| a.end)
                    .min()
                    == Some(stored.prospective_until_ns)
            {
                actual.prospective_until_ns = stored.prospective_until_ns;
            }
        }
        if verified != commitments.cohorts {
            return Err(integrity(
                "decision forecast cohorts differ from their retained identities or complete membership",
            ));
        }
    }
    for record in &journal.records()[next..] {
        apply(&mut state, record, journal.header(), None)?;
    }
    Ok(state)
}

pub(crate) struct Publication {
    pub digest: Digest32,
    pub available_ns: i64,
    pub recorded_ns: i64,
}

/// DESIGN (bd-2u9x.3). Match a declared target without requiring a registration
/// ID, which cannot exist yet when the obligation precedes the registration.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Target {
    segment: ForecastSegment,
    due_ns: i64,
    pub cutoff_ns: i64,
    report_claim: Option<ObjectId>,
    plant_receipt: bool,
}

impl Target {
    pub(crate) fn expected(row: &TomlRow) -> Result<(Self, Option<Digest32>), Refusal> {
        let row = Row(row);
        row.allowed(
            &[
                "decision_id",
                "code_revision",
                "claim_id",
                "model_key",
                "outcome_due",
                "physical_start",
                "assumption_source_sha256",
            ],
            &segments::FIELDS,
        )?;
        let metadata = segments::parse(&row)?.ok_or_else(|| invalid("missing forecast segment"))?;
        metadata.validate()?;
        let model_key = row.string("model_key")?.to_owned();
        let due_ns = row.time("outcome_due")?;
        let cutoff_ns = if row.0.get("physical_start").is_some() {
            let start = row.time("physical_start")?;
            if start >= due_ns {
                return Err(invalid("physical start must precede the outcome deadline"));
            }
            start
        } else {
            due_ns
        };
        let plant_receipt =
            plant::requires_plant_receipt(&model_key, &metadata.family, cutoff_ns < due_ns)?;
        let source = row
            .optional_string("assumption_source_sha256")?
            .map(hex)
            .transpose()?;
        // DESIGN. A copied model label is not an admission. The other side of
        // this join obtains its Claim only from the retained report operation.
        let report_claim = match model_key.strip_prefix("technical-report:") {
            Some(id) if metadata.family == assumption::RULE && cutoff_ns < due_ns => Some(
                id.parse::<ObjectId>()
                    .ok()
                    .filter(|id| id.kind == fmine_core::id::PrefixKind::Claim)
                    .ok_or_else(|| invalid("invalid report source Claim"))?,
            ),
            None if metadata.family != assumption::RULE && source.is_none() => None,
            _ => {
                return Err(invalid(
                    "report obligations require a source Claim, report family and physical start",
                ));
            }
        };
        Ok((
            Self {
                segment: ForecastSegment {
                    model_key,
                    metadata,
                },
                due_ns,
                cutoff_ns,
                report_claim,
                plant_receipt,
            },
            source,
        ))
    }
}

pub(crate) struct Registration {
    pub id: ObjectId,
    pub registered_ns: i64,
    pub prospective_until_ns: i64,
    pub target: Option<Target>,
    pub report: Option<assumption::ReportPins>,
    pub due_ns: i64,
    pub first_published: Option<Publication>,
    pub last_event: Option<Digest32>,
    pub status: &'static str,
}

pub(crate) fn registrations(
    journal: &Journal,
    checks: Vec<(&Commitments, i64)>,
) -> Result<Vec<Registration>, Refusal> {
    let state = verified_replay(journal, checks)?;
    state
        .aliases
        .keys()
        .map(|&id| {
            let forecast = state
                .ledger
                .forecast(id)
                .ok_or_else(|| absent("missing forecast registration"))?;
            let events = state.ledger.outcomes(id);
            let first = events
                .iter()
                .find(|event| matches!(event.kind, OutcomeKind::Published { .. }));
            let status = match events.last().map(|event| &event.kind) {
                None => "no_outcome",
                Some(OutcomeKind::Missing { .. }) => "missing",
                Some(OutcomeKind::Published { .. }) => "published",
                Some(OutcomeKind::Restated { .. }) => "restated",
            };
            let prospective_until_ns = registration_deadline(&state, forecast);
            let report = state
                .assumption_admissions
                .get(&id)
                .map(assumption::Admission::decision_pins)
                .transpose()?;
            Ok(Registration {
                id,
                registered_ns: forecast.registered_ns,
                prospective_until_ns,
                target: forecast.metadata.as_ref().map(|metadata| Target {
                    segment: ForecastSegment {
                        model_key: forecast.model_key.clone(),
                        metadata: metadata.clone(),
                    },
                    due_ns: forecast.freeze_time_ns,
                    cutoff_ns: prospective_until_ns,
                    report_claim: report.as_ref().map(|p| p.claim),
                    // Only replay of a plant admission binds the model's receipt
                    // digest and complete physical scope to the frozen projection.
                    plant_receipt: state
                        .plant_outcome_scopes
                        .get(&id)
                        .is_some_and(Result::is_ok),
                }),
                report,
                due_ns: forecast.freeze_time_ns,
                first_published: first.map(|event| Publication {
                    digest: event.digest,
                    available_ns: event.availability_time_ns,
                    recorded_ns: event.record_time_ns,
                }),
                last_event: events.last().map(|event| event.digest),
                status,
            })
        })
        .collect()
}

/// A fresh same-named cohort in another history cannot substitute for the original predictions.
pub(crate) fn assessments(
    path: &Path,
    head: Digest32,
    commitments: &Commitments,
    decision_latest_ns: i64,
    selected: &[Digest32],
) -> Result<(Vec<SavedAssessment>, String), Refusal> {
    if selected.is_empty() || selected.len() > 64 {
        return Err(invalid("select one through 64 saved forecast assessments"));
    }
    let journal = Journal::open_read(path, Some(head))?;
    let mut state = verified_replay(&journal, vec![(commitments, decision_latest_ns)])?;
    let cohort_ids: BTreeSet<_> = commitments.cohorts.iter().map(|c| c.digest).collect();
    let mut seen = BTreeSet::new();
    let mut reports = Vec::new();
    for digest in selected {
        if !seen.insert(*digest) {
            return Err(invalid("a saved assessment cannot be selected twice"));
        }
        let assessment = persisted_report(&mut state, *digest)?;
        if !digest_is_bound(&state, *digest) {
            return Err(invalid(
                "decision review requires a saved assessment with a persisted result digest",
            ));
        }
        if !cohort_ids.contains(&assessment.cohort) {
            return Err(invalid(
                "selected assessment was not among the decision's frozen forecast commitments",
            ));
        }
        let origin = version_counts(journal.records(), &state, Some(*digest))?
            .report_origin
            .ok_or_else(|| absent("saved decision assessment has no journal origin"))?;
        reports.push(SavedAssessment {
            cohort: assessment.cohort,
            digest: *digest,
            report: origin.render(&state, &assessment)?,
        });
    }
    reports.sort_by_key(|report| (report.cohort, report.digest));
    let table =
        super::checkpoint_table(state.checkpoints.iter().filter(|c| seen.remove(&c.digest)));
    Ok((reports, table))
}
