//! DESIGN (BD-225, §22.1): bind complete forecast cohorts to a choice, then read their saved scores.
//! This connection supplies no automatic decision, model provenance or evaluation of decision quality.
//! Determinism: DeterministicPerIsa (exact references, inherited forecast score replay).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmine_core::{ObjectId, id::PrefixKind};
use fmine_registry::toml_subset::{TomlField, TomlValue, parse_subset};

use super::{
    Digest32, Envelope, Journal, Refusal, RefusalCode, Snapshot, clean, digest, integrity, invalid,
    js, take,
};
use crate::forecast::live::decisions::{self, CohortReference, Commitments};

pub(super) const NO_CLAIM: &str = "A prospective decision's explicitly selected frozen forecast cohorts and their saved assessments. Complete memberships, scoring rules and the original choice remain unchanged. Scores describe the registered predictions, not the quality or causal effect of the decision. Relevance to the decision is an operator declaration; no automatic payoff mapping, independent model provenance, calibrated probabilities, human sign-off, execution authority or external time proof is supplied. Chronology uses the journals' operator-declared host-clock uncertainty bounds.";

/// Explicit complete cohorts from one currently pinned forecast history. Admission verifies their
/// identities and chronology while holding the history's shared lock through the decision append.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForecastSelection {
    pub journal: PathBuf,
    pub head: Digest32,
    pub cohorts: Vec<String>,
}

impl ForecastSelection {
    pub(super) fn parse(fields: &mut BTreeMap<String, String>) -> Result<Option<Self>, String> {
        if ![
            "--forecast-journal",
            "--forecast-head",
            "--forecast-cohorts",
        ]
        .iter()
        .any(|key| fields.contains_key(*key))
        {
            return Ok(None);
        }
        Ok(Some(Self {
            journal: PathBuf::from(take(fields, "--forecast-journal")?),
            head: digest(&take(fields, "--forecast-head")?)?,
            cohorts: names(&take(fields, "--forecast-cohorts")?, 32)?,
        }))
    }
}

pub(super) fn names(value: &str, limit: usize) -> Result<Vec<String>, String> {
    let mut values = value
        .split(',')
        .map(str::trim)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if values.is_empty() || values.len() > limit || values.iter().any(|value| !clean(value, 256)) {
        return Err(format!(
            "expected one through {limit} nonempty bounded comma-separated identifiers"
        ));
    }
    values.sort();
    if values.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("duplicate identifier in a complete selection".into());
    }
    Ok(values)
}

#[derive(Debug, Clone)]
pub(super) struct ForecastLinks {
    journal_path: String,
    pub(super) commitments: Commitments,
}

impl ForecastLinks {
    pub(super) fn admit(
        selection: &ForecastSelection,
        root: &Path,
    ) -> Result<(Journal, Self), Refusal> {
        let journal_path = selection
            .journal
            .to_str()
            .filter(|path| clean(path, 4096))
            .ok_or_else(|| {
                invalid("forecast journal path must be bounded UTF-8 without control characters")
            })?
            .to_owned();
        let (journal, commitments) = decisions::admit(
            &root.join(&selection.journal),
            selection.head,
            &selection.cohorts,
        )?;
        let links = Self {
            journal_path,
            commitments,
        };
        links.validate()?;
        Ok((journal, links))
    }

    fn validate(&self) -> Result<(), Refusal> {
        let c = &self.commitments;
        if !clean(&self.journal_path, 4096)
            || !clean(&c.cell_id, 256)
            || c.head == Digest32::default()
            || c.sequence == 0
            || c.latest_ns < 0
            || c.cohorts.is_empty()
            || c.cohorts.len() > 32
        {
            return Err(integrity("invalid retained forecast journal commitment"));
        }
        for cohort in &c.cohorts {
            if !clean(&cohort.name, 256)
                || cohort.name.contains(',')
                || cohort.digest == Digest32::default()
                || cohort.frozen_at_ns < 0
                || cohort.frozen_at_ns > c.latest_ns
                || cohort.prospective_until_ns <= cohort.frozen_at_ns
                || cohort.members.is_empty()
                || cohort.members.len() > 4096
                || cohort
                    .members
                    .iter()
                    .any(|member| member.kind != PrefixKind::Forecast)
                || cohort.members.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return Err(integrity("invalid retained complete forecast cohort"));
            }
        }
        if c.cohorts
            .windows(2)
            .any(|pair| pair[0].name >= pair[1].name)
        {
            return Err(integrity(
                "retained forecast cohorts must be distinct and canonically ordered",
            ));
        }
        Ok(())
    }

    pub(super) fn validate_at(&self, earliest_ns: i64, latest_ns: i64) -> Result<(), Refusal> {
        self.validate()?;
        if self.commitments.latest_ns >= earliest_ns
            || self
                .commitments
                .cohorts
                .iter()
                .any(|cohort| latest_ns >= cohort.prospective_until_ns)
        {
            return Err(Refusal::new(
                RefusalCode::LateRegistration206,
                "decision forecast commitments must precede the decision's earliest possible time, and its latest possible time must precede every outcome deadline and physical support start",
            ));
        }
        Ok(())
    }

    pub(super) fn encode(&self) -> Result<String, Refusal> {
        self.validate()?;
        let c = &self.commitments;
        let mut out = String::new();
        let mut field = |key: &str, value: &str| {
            let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
            let _ = writeln!(out, "{key} = \"{escaped}\"");
        };
        field("journal_path", &self.journal_path);
        field("cell_id", &c.cell_id);
        field("head", &c.head.to_hex());
        field("sequence", &c.sequence.to_string());
        field("latest_ns", &c.latest_ns.to_string());
        for cohort in &c.cohorts {
            let _ = writeln!(out, "[[cohort]]");
            for (key, value) in [
                ("name", cohort.name.clone()),
                ("digest", cohort.digest.to_hex()),
                ("frozen_at_ns", cohort.frozen_at_ns.to_string()),
                (
                    "prospective_until_ns",
                    cohort.prospective_until_ns.to_string(),
                ),
                (
                    "members",
                    cohort
                        .members
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(","),
                ),
            ] {
                let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
                let _ = writeln!(out, "{key} = \"{escaped}\"");
            }
        }
        Ok(out)
    }

    pub(super) fn decode(text: &str) -> Result<Self, Refusal> {
        fn fields(fields: Vec<TomlField>) -> Result<BTreeMap<String, String>, Refusal> {
            fields
                .into_iter()
                .map(|field| match field.value {
                    TomlValue::Str(value) => Ok((field.key, value)),
                    _ => Err(integrity(
                        "retained forecast reference fields must be strings",
                    )),
                })
                .collect()
        }
        fn number<T: std::str::FromStr>(
            fields: &mut BTreeMap<String, String>,
            key: &str,
        ) -> Result<T, Refusal> {
            take(fields, key)
                .map_err(integrity)?
                .parse()
                .map_err(|_| integrity(format!("invalid retained forecast {key}")))
        }
        let doc = parse_subset(text).map_err(|error| integrity(error.to_string()))?;
        let mut top = fields(doc.top)?;
        let journal_path = take(&mut top, "journal_path").map_err(integrity)?;
        let mut commitments = Commitments {
            cell_id: take(&mut top, "cell_id").map_err(integrity)?,
            head: digest(&take(&mut top, "head").map_err(integrity)?).map_err(integrity)?,
            sequence: number(&mut top, "sequence")?,
            latest_ns: number(&mut top, "latest_ns")?,
            cohorts: Vec::new(),
        };
        if !top.is_empty() {
            return Err(integrity("unknown retained forecast reference field"));
        }
        for row in doc.rows {
            if row.table != "cohort" {
                return Err(integrity("unknown retained forecast reference table"));
            }
            let mut row = fields(row.fields)?;
            commitments.cohorts.push(CohortReference {
                name: take(&mut row, "name").map_err(integrity)?,
                digest: digest(&take(&mut row, "digest").map_err(integrity)?).map_err(integrity)?,
                frozen_at_ns: number(&mut row, "frozen_at_ns")?,
                prospective_until_ns: number(&mut row, "prospective_until_ns")?,
                members: take(&mut row, "members")
                    .map_err(integrity)?
                    .split(',')
                    .map(|value| {
                        value
                            .parse::<ObjectId>()
                            .map_err(|error| integrity(error.to_string()))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            });
            if !row.is_empty() {
                return Err(integrity("unknown retained forecast cohort field"));
            }
        }
        let result = Self {
            journal_path,
            commitments,
        };
        if result.encode()? != text {
            return Err(integrity("noncanonical retained forecast commitments"));
        }
        Ok(result)
    }

    pub(super) fn json(&self) -> String {
        let c = &self.commitments;
        let cohorts = c
            .cohorts
            .iter()
            .map(cohort_json)
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{{\"journal_path\":{},\"cell_id\":{},\"prefix_head\":{},\"prefix_sequence\":{},\"prefix_latest_ns\":{},\"cohorts\":[{cohorts}]}}",
            js(&self.journal_path),
            js(&c.cell_id),
            js(&c.head.to_hex()),
            c.sequence,
            js(&c.latest_ns.to_string())
        )
    }
}

fn cohort_json(cohort: &CohortReference) -> String {
    format!(
        "{{\"name\":{},\"digest\":{},\"frozen_at_ns\":{},\"prospective_until_ns\":{},\"members\":[{}]}}",
        js(&cohort.name),
        js(&cohort.digest.to_hex()),
        js(&cohort.frozen_at_ns.to_string()),
        js(&cohort.prospective_until_ns.to_string()),
        cohort
            .members
            .iter()
            .map(|member| js(&member.to_string()))
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// DESIGN (bd-2u9x.1). Start with all retained choices, including those with no
/// forecast selection. Count a shared member only once per decision.
pub(super) fn coverage(
    journal: &Journal,
    history: &super::History,
    forecast_path: &Path,
    forecast_head: Digest32,
    obligations: Option<&super::ObligationList>,
    root: &Path,
) -> Result<Envelope, Refusal> {
    const SCOPE: &str = "Local pinned journals only. A verified link checks the declared cohorts and clock bounds. A decision without a link has unknown eligibility. No signed population, external time proof, completeness verdict, score or execution authority.";
    let scope = if obligations.is_some_and(|list| list.timestamp.is_some()) {
        "The timestamp covers only the supplied list and retained decision prefix under caller-selected roots. The full journals may include later records. No author identity, verified host clock, eligibility, completeness, score or execution authority."
    } else {
        SCOPE
    };
    let forecasts = Journal::open_read(forecast_path, Some(forecast_head))?;
    // DESIGN. Genesis alone has no operation to distinguish the two FJR1 protocols.
    if forecasts.records().len() == 1 && forecasts.header().cell_id.starts_with(super::CELL_PREFIX)
    {
        return Err(integrity("expected forecasts, found a decision journal"));
    }
    let mut checks = Vec::new();
    let mut usage = BTreeMap::<ObjectId, usize>::new();
    let mut unlinked = 0;
    let mut choices = Vec::new();
    let mut markdown = format!(
        "# Forecast coverage of recorded decisions\n\n{scope}\n\nDecision head `{}`\n\nForecast head `{forecast_head}`\n\n| Decision sequence | Link | Distinct forecasts | Record head |\n|---|---|---|\n",
        journal.head()
    );
    for (record, snapshot) in journal.records().iter().skip(1).zip(&history.snapshots) {
        let (lower, upper) = record.time_bounds(journal.header())?;
        let head = record.chain_head()?;
        let mut members = BTreeSet::new();
        let (status, prefix) = if let Some(links) = &snapshot.forecasts {
            let c = &links.commitments;
            checks.push((c, upper));
            let mut cohorts = Vec::new();
            for cohort in &c.cohorts {
                members.extend(cohort.members.iter().copied());
                cohorts.push(js(&cohort.digest.to_hex()));
            }
            (
                "verified",
                format!(
                    r#"{{"head":"{}","sequence":{},"latest_ns":"{}","cohort_digests":[{}]}}"#,
                    c.head,
                    c.sequence,
                    c.latest_ns,
                    cohorts.join(",")
                ),
            )
        } else {
            unlinked += 1;
            ("unlinked", "null".to_owned())
        };
        for id in &members {
            *usage.entry(*id).or_default() += 1;
        }
        let _ = writeln!(
            markdown,
            "| {} | {status} | {} | `{head}` |",
            record.sequence,
            members.len()
        );
        let ids = members
            .iter()
            .map(|id| js(&id.to_string()))
            .collect::<Vec<_>>()
            .join(",");
        choices.push(format!(
            r#"{{"sequence":{},"record_head":"{head}","claim_id":{},"declared_code_revision":{},"time_bounds_ns":["{lower}","{upper}"],"status":"{status}","prefix":{prefix},"forecast_ids":[{ids}]}}"#,
            record.sequence, js(&snapshot.claim_id), js(&snapshot.code_revision)
        ));
    }
    let mut rows = Vec::new();
    let mut unused = 0;
    let registrations = decisions::registrations(&forecasts, checks)?;
    let obligations = match obligations {
        Some(list) => super::obligations::compare(
            list,
            root,
            journal,
            history,
            &registrations,
            &mut markdown,
        )?,
        None => String::new(),
    };
    markdown.push_str(
        "\n| Forecast | Decisions | Decision before (Unix ns) | Latest event | First publication digest |\n|---|---|---|---|---|\n",
    );
    for r in registrations {
        let n = usage.remove(&r.id).unwrap_or_default();
        unused += usize::from(n == 0);
        let _ = writeln!(
            markdown,
            "| `{}` | {n} | {} | {} | {} |",
            r.id,
            r.prospective_until_ns,
            r.status,
            r.first_published
                .as_ref()
                .map_or_else(|| "—".to_owned(), |p| p.digest.to_hex())
        );
        let first = r.first_published.map_or_else(
            || "null".to_owned(),
            |p| {
                format!(
                    r#"{{"digest":"{}","available_ns":"{}","recorded_ns":"{}"}}"#,
                    p.digest, p.available_ns, p.recorded_ns
                )
            },
        );
        let last = r
            .last_event
            .map_or_else(|| "null".to_owned(), |d| js(&d.to_hex()));
        rows.push(format!(
            r#"{{"forecast_id":"{}","n_decisions":{n},"registered_ns":"{}","prospective_until_ns":"{}","outcome_due_ns":"{}","latest_event":"{}","latest_event_digest":{last},"first_published":{first}}}"#,
            r.id, r.registered_ns, r.prospective_until_ns, r.due_ns, r.status
        ));
    }
    if !usage.is_empty() {
        return Err(integrity(
            "committed forecast absent from the registration population",
        ));
    }
    let _ = writeln!(
        markdown,
        "\nUnlinked decisions {unlinked} of {}. Unreferenced registrations {unused} of {}.",
        choices.len(),
        rows.len()
    );
    let mut envelope = Envelope::ok(
        "decide journal show",
        format!(
            r#"{{"schema":"fmine.decision-forecast-coverage.v1","read_only":true,"decision_journal_head":"{}","forecast_journal_head":"{forecast_head}","n_decisions":{},"n_unlinked_decisions":{unlinked},"n_registrations":{},"n_unreferenced_registrations":{unused},"decisions":[{}],"registrations":[{}]{obligations}}}"#,
            journal.head(),
            choices.len(),
            rows.len(),
            choices.join(","),
            rows.join(",")
        ),
        Vec::new(),
    );
    envelope.no_claim = Some(scope);
    envelope.rendered_markdown = Some(markdown);
    Ok(envelope)
}

pub(super) fn review(
    journal: &Journal,
    snapshot: &Snapshot,
    decision_record_head: Digest32,
    decision_latest_ns: i64,
    forecast_path: &Path,
    forecast_head: Digest32,
    selected: &[Digest32],
) -> Result<Envelope, Refusal> {
    let links = snapshot.forecasts.as_ref().ok_or_else(|| invalid(
        "this decision has no prospectively committed forecasts; links cannot be attached after recording"))?;
    let (assessments, table) = decisions::assessments(
        forecast_path,
        forecast_head,
        &links.commitments,
        decision_latest_ns,
        selected,
    )?;
    let mut rows = Vec::new();
    let mut missing = 0;
    let mut markdown = format!(
        "# Forecast outcomes for decision {}\n\n{NO_CLAIM}\n\nOriginal choice: {}.\n\nRationale: {}\n\nDecision record head: `{decision_record_head}`. Forecast head: `{forecast_head}`.\n",
        snapshot.decision_id,
        snapshot.choice.description(),
        snapshot.rationale
    );
    markdown.push_str(&table);
    for cohort in &links.commitments.cohorts {
        let selected = assessments
            .iter()
            .filter(|assessment| assessment.cohort == cohort.digest)
            .map(|assessment| assessment.report.as_str())
            .collect::<Vec<_>>();
        let state = if selected.is_empty() {
            missing += 1;
            "no_assessment_selected"
        } else {
            "saved_assessments"
        };
        rows.push(format!(
            "{{\"cohort\":{},\"status\":{},\"assessments\":[{}]}}",
            cohort_json(cohort),
            js(state),
            selected.join(",")
        ));
        let _ = writeln!(
            markdown,
            "\n## {}\n\nCohort `{}`; {} committed predictions. Status: `{state}`.\n",
            cohort.name,
            cohort.digest,
            cohort.members.len()
        );
        for report in selected {
            let _ = writeln!(markdown, "```json\n{report}\n```\n");
        }
    }
    let mut envelope = Envelope::ok(
        "decide journal assess",
        format!(
            "{{\"schema\":\"fmine.decision-assessment.v1\",\"read_only\":true,\"decision_journal_head\":{},\"decision_record_head\":{},\"forecast_journal_head\":{},\"prefix_verified\":true,\"decision\":{},\"n_committed_cohorts\":{},\"n_selected_assessments\":{},\"n_cohorts_without_selected_assessment\":{missing},\"forecasts\":[{}]}}",
            js(&journal.head().to_hex()),
            js(&decision_record_head.to_hex()),
            js(&forecast_head.to_hex()),
            snapshot.json()?,
            links.commitments.cohorts.len(),
            assessments.len(),
            rows.join(",")
        ),
        Vec::new(),
    );
    envelope.no_claim = Some(NO_CLAIM);
    envelope.rendered_markdown = Some(markdown);
    Ok(envelope)
}
