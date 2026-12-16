//! DESIGN (BD-343, §10.1): read-only replay of supplied forecast records through the calibration kernel.
//! File order preserves its chronology and assessment seals. This adapter neither obtains authority times
//! nor verifies citations or RFC3161 evidence; the separate forecast-record verifier owns external time proof.

use std::collections::BTreeMap;
use std::path::Path;

use fmine_calib::ledger::binding::{
    PublicMetric, PublicOwnership, PublicPeriod, PublicResolutionPolicy, PublicVintagePolicy,
};
use fmine_calib::record::{format_utc, parse_hex32, parse_utc};
use fmine_calib::{
    Assessment, AssessmentPolicy, CalibrationFlag, Cohort, CohortSpec, CoverageMonitorAssessment,
    CoverageMonitorPolicy, CoverageSummary, ForecastLedger, ForecastPayload, MemberAssessment,
    MemberOutcome, MissingReason, OutcomeCitation, OutcomeKind, OutcomeSelector, Qty, ScoreSummary,
};
use fmine_core::hash::{Digest32, sha256};
use fmine_core::id::ObjectId;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_registry::toml_subset::{TomlField, TomlRow, TomlValue, parse_subset};
use fmine_units::ExactQty;

use crate::json_string as js;

pub mod assumption;
pub(crate) mod comparison;
mod correction;
mod cusum;
mod diagnostics;
pub(crate) mod gold;
mod investigation;
pub mod live;
pub mod plant;
pub(crate) mod provenance;
pub mod record_build;
pub mod record_check;
pub mod record_score;
mod record_sources;
mod segments;
mod source;

const SCHEMA: &str = "fmine.forecast-ledger.v1";
pub const DISTRIBUTIONS_JSON: &str = r#"{"kinds":["gaussian","interval","quantiles","bernoulli","empirical","weighted_empirical"],"empirical":{"samples":"Quoted comma-separated finite numbers, from one through 4096 samples; the live journal also limits each operation to 64 KiB","weights":"Uniform; repeated samples retain their probability mass","quantiles":"Inverse empirical CDF without interpolation","scoring":"CRPS and central interval score; mixed Gaussian/empirical cohorts retain a common CRPS denominator","identity":"Original sample order is frozen; reordering keeps the distribution scores but changes its record identity","scope":"Univariate predictive distribution; no joint realization join or calibration claim","example":"tests/forecasts/empirical_synthetic.toml"},"weighted_empirical":{"samples":"Quoted comma-separated finite values; one through 4096 atoms","weights":"Matching quoted comma-separated positive exact decimal or numerator/denominator probabilities summing to exactly one; never normalized or replaced by member counts","quantiles":"Inverse exact weighted CDF without interpolation; alpha is interpreted as the exact rational represented by its canonical shortest decimal spelling","scoring":"Full-distribution CRPS, central interval score and unresolved-outcome completion bounds; descriptive only","identity":"Supplied atom order, value bits and reduced exact weights are frozen","journal":"Opt-in operation v13; earlier operation versions retain their original meanings"}}"#;
pub const COVERAGE_MONITOR_JSON: &str = r#"{"cohort_fields":["monitor_alarm_alpha","monitor_support","monitor_conditional_null","monitor_order"],"declaration":"All four fields are required together; monitor_order is the comma-separated complete permutation of forecast aliases","null":"Exact conditional P(interval hit | past) = 1-alpha at the declared support; not a claim that marginal coverage or effective sample size establishes this assumption","payloads":"Gaussian, explicitly probability-bearing intervals and exact central quantiles; Bernoulli and empirical forecasts refuse","sequence":"Original publications only; stop at the first unresolved member and retain deferred counts even under latest-as-of scoring","evidence":"Finite log evidence, running maximum, first alarm, original values, citations and event digests; an alarm does not recalibrate","journal":"Monitor freezes use operation v5 and retain the existing bounded host-clock policy"}"#;
pub const EVENT_LOG_JSON: &str = r#"{"cohort_field":"event_log_floor","declaration":"A quoted finite probability strictly between zero and 0.5, frozen before outcomes in an all-Bernoulli cohort","loss":"-ln(max(P(observed outcome), probability_floor)) in nats; the forecast probability is unchanged","interpretation":"The explicit floor caps extreme losses and removes strict propriety in the floored tails; the unchanged proper Brier score is also reported","missing":"Every unresolved member contributes both possible binary losses to whole-cohort completion bounds; no missing outcome leaves the denominator","journal":"Opt-in freezes use operation v5; omission preserves existing record identities and output","scope":"Descriptive scoring, not a calibration claim; continuous coverage monitoring cannot be enabled on the same cohort"}"#;
pub const METADATA_JSON: &str = segments::ROBOT_DOCS_JSON;
pub const DIAGNOSTICS_JSON: &str = diagnostics::ROBOT_DOCS_JSON;
pub const CUSUM_MONITOR_JSON: &str = cusum::ROBOT_DOCS_JSON;
pub const CORRECTION_JSON: &str = correction::ROBOT_DOCS_JSON;
pub const CORRECTION_REGISTRATION_JSON: &str = correction::registration::ROBOT_DOCS_JSON;
pub const INVESTIGATION_JSON: &str = investigation::ROBOT_DOCS_JSON;

const MONITOR_FIELDS: [&str; 4] = [
    "monitor_alarm_alpha",
    "monitor_support",
    "monitor_conditional_null",
    "monitor_order",
];

#[derive(Debug)]
pub(super) struct AssessmentFailure {
    pub refusal: Refusal,
    pub diagnostics: Option<String>,
}

impl From<Refusal> for AssessmentFailure {
    fn from(refusal: Refusal) -> Self {
        Self {
            refusal,
            diagnostics: None,
        }
    }
}

pub(super) fn assess(
    path: &Path,
    cohort: &str,
    as_of: &str,
    selector: &str,
    provenance_path: Option<&Path>,
) -> Result<String, AssessmentFailure> {
    let bytes = std::fs::read(path).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("forecast transcript {}: {e}", path.display()),
        )
    })?;
    let text =
        std::str::from_utf8(&bytes).map_err(|_| invalid("forecast transcript must be UTF-8"))?;
    let mut replay = Replay::parse(text)?;
    let report = replay.assessment(cohort, time(as_of)?, selection(selector)?)?;
    if let Some(path) = provenance_path {
        replay.temporal_validation = Some(provenance::verify(path, &replay, &report)?);
    }
    replay.render(&report, sha256(&bytes)).map_err(Into::into)
}

#[derive(Debug)]
struct Checkpoint {
    cohort: String,
    as_of_ns: i64,
    selector: OutcomeSelector,
    digest: Digest32,
    expected: Option<Digest32>,
    flag: CalibrationFlag,
    resolved: usize,
    members: usize,
}

impl Checkpoint {
    fn binding(&self) -> &'static str {
        if self.expected.is_some() {
            "persisted_checkpoint"
        } else {
            "legacy_unbound"
        }
    }
}

#[derive(Debug, Default)]
struct Replay {
    lane: String,
    ledger: ForecastLedger,
    forecasts: BTreeMap<String, ObjectId>,
    aliases: BTreeMap<ObjectId, String>,
    cohorts: BTreeMap<String, Digest32>,
    checkpoints: Vec<Checkpoint>,
    temporal_validation: Option<String>,
    /// Recorded byte-verified admissions, keyed by the immutable outcome event.
    source_admissions: BTreeMap<(ObjectId, u64), live::SourceAdmission>,
    /// Replayed v9 plant registrations retain an earlier bound for prospective cohort membership.
    plant_registration_starts: BTreeMap<ObjectId, i64>,
    /// Optional scope interpretation is demanded only by new source-derived plant outcome operations.
    plant_outcome_scopes: BTreeMap<ObjectId, Result<plant::outcome::TargetScope, Refusal>>,
    plant_outcome_admissions: BTreeMap<(ObjectId, u64), plant::outcome::Admission>,
    gold_targets: BTreeMap<ObjectId, gold::Target>,
    gold_admissions: BTreeMap<(ObjectId, u64), gold::Admission>,
    /// First bound checkpoint per consumed original observation, independent of later revisions.
    gold_exposure: BTreeMap<ObjectId, gold::Exposure>,
    /// Prefix-verified raw/correction/corrected lineage, retained independently of later outcomes.
    correction_admissions: BTreeMap<ObjectId, correction::registration::Admission>,
    /// Source-bound technical-report assumptions; supplied outcomes cannot bypass their resolution rule.
    assumption_admissions: BTreeMap<ObjectId, assumption::Admission>,
    assumption_outcomes: BTreeMap<ObjectId, String>,
    /// Cases retain the original alarm and explicit resolution, independent of later model assessments.
    investigations: fmine_calib::ledger::investigation::InvestigationLedger,
    /// DESIGN. Derived at case opening on each replay, never read from an investigation request.
    coverage_alarms: BTreeMap<String, investigation::CoverageAlarm>,
}

impl Replay {
    fn alias(&self, id: ObjectId) -> &str {
        self.aliases.get(&id).map_or("unknown", String::as_str)
    }

    fn parse(text: &str) -> Result<Self, Refusal> {
        let doc = parse_subset(text).map_err(|e| invalid(e.to_string()))?;
        if doc.top.len() != 2
            || !matches!(doc.top_get("schema").map(|f| &f.value), Some(TomlValue::Str(s)) if s == SCHEMA)
        {
            return Err(invalid(format!(
                "top-level fields must be schema = \"{SCHEMA}\" and lane = \"synthetic\" or \"supplied\""
            )));
        }
        let lane = match doc.top_get("lane").map(|f| &f.value) {
            Some(TomlValue::Str(s)) if s == "synthetic" || s == "supplied" => s.clone(),
            _ => {
                return Err(invalid(
                    "lane must be synthetic or supplied; a caller cannot assert verified public evidence",
                ));
            }
        };
        let mut replay = Self {
            lane,
            ..Self::default()
        };
        for row in &doc.rows {
            // Deliberately do not sort: sorting would turn an attempted backdate into an accepted history.
            let result = match row.table.as_str() {
                "forecast" => replay.forecast(Row(row)),
                "cohort" => replay.cohort(Row(row)),
                "outcome" => replay.outcome(Row(row)),
                "assessment" => replay.checkpoint(Row(row)),
                other => Err(invalid(format!("unknown table {other:?}"))),
            };
            result.map_err(|mut e| {
                e.what = format!("line {} [[{}]]: {}", row.line, row.table, e.what);
                e
            })?;
        }
        Ok(replay)
    }

    fn forecast(&mut self, row: Row<'_>) -> Result<(), Refusal> {
        self.forecast_at(row, None)
    }

    fn forecast_at(&mut self, row: Row<'_>, observed_ns: Option<i64>) -> Result<(), Refusal> {
        let kind = row.string("kind")?;
        let payload_fields: &[&str] = match kind {
            "gaussian" => &["mean", "std_dev"],
            "interval" => &["lo", "hi", "nominal"],
            "quantiles" => &["levels", "values"],
            "bernoulli" => &["probability"],
            "empirical" => &["samples"],
            "weighted_empirical" => &["samples", "weights"],
            _ => return Err(invalid(format!("unknown forecast kind {kind:?}"))),
        };
        row.allowed(
            &[
                "id",
                "model_key",
                "registered_at",
                "outcome_due",
                "kind",
                "family",
                "author_role",
                "domain",
                "horizon",
                "site",
                "quantity",
                "unit",
            ],
            payload_fields,
        )?;
        let metadata = segments::parse(&row)?;
        let alias = identifier(row.string("id")?)?;
        if self.forecasts.contains_key(alias) {
            return Err(Refusal::new(
                RefusalCode::FrozenRecordMutation507,
                format!("duplicate forecast alias {alias:?}"),
            ));
        }
        let payload = match kind {
            "gaussian" => ForecastPayload::Gaussian {
                mean: Qty::new(row.number("mean")?),
                std_dev: Qty::new(row.number("std_dev")?),
            },
            "interval" => ForecastPayload::Interval {
                lo: Qty::new(row.number("lo")?),
                hi: Qty::new(row.number("hi")?),
                nominal: row.optional_number("nominal")?.map(Qty::new),
            },
            "quantiles" => ForecastPayload::Quantiles {
                levels: row.numbers("levels")?.into_iter().map(Qty::new).collect(),
                values: row.numbers("values")?.into_iter().map(Qty::new).collect(),
            },
            "bernoulli" => ForecastPayload::Bernoulli {
                probability: Qty::new(row.number("probability")?),
            },
            "empirical" => ForecastPayload::Empirical {
                samples: row.numbers("samples")?.into_iter().map(Qty::new).collect(),
            },
            "weighted_empirical" => ForecastPayload::WeightedEmpirical {
                samples: row.numbers("samples")?.into_iter().map(Qty::new).collect(),
                weights: row.exact_weights()?,
            },
            _ => return Err(invalid("unsupported forecast kind")),
        };
        let model = row.string("model_key")?;
        let registered = row.assigned_time("registered_at", observed_ns)?;
        let due = row.time("outcome_due")?;
        let id = match metadata {
            Some(metadata) => self
                .ledger
                .register_payload_with_metadata(model, registered, due, payload, metadata)?,
            None => self
                .ledger
                .register_payload(model, registered, due, payload)?,
        };
        self.forecasts.insert(alias.to_string(), id);
        self.aliases.insert(id, alias.to_string());
        Ok(())
    }

    fn cohort(&mut self, row: Row<'_>) -> Result<(), Refusal> {
        self.cohort_at(row, None)
    }

    fn cohort_at(&mut self, row: Row<'_>, observed_ns: Option<i64>) -> Result<(), Refusal> {
        let monitor_fields: Vec<_> = MONITOR_FIELDS
            .iter()
            .chain(&cusum::FIELDS)
            .copied()
            .collect();
        row.allowed(
            &[
                "name",
                "frozen_at",
                "members",
                "resolution_rule",
                "eligible_sources",
                "alpha",
                "min_calibration_n",
                "rho_low",
                "rho_high",
                "outcome_lo",
                "outcome_hi",
                "gaussian_crps_bounds",
                "event_log_floor",
                "public_issuer",
                "public_metric",
                "public_period",
                "public_ownership",
                "public_members",
                "public_vintages",
            ],
            &monitor_fields,
        )?;
        let mut policy = AssessmentPolicy::default();
        if let Some(alpha) = row.optional_number("alpha")? {
            policy.alpha = Qty::new(alpha);
        }
        if let Some(n) = row.optional_integer("min_calibration_n")? {
            policy.min_calibration_n = usize::try_from(n)
                .map_err(|_| invalid("min_calibration_n must be nonnegative and fit usize"))?;
        }
        policy.correlation_range = (
            row.optional_number("rho_low")?
                .map_or(policy.correlation_range.0, Qty::new),
            row.optional_number("rho_high")?
                .map_or(policy.correlation_range.1, Qty::new),
        );
        policy.outcome_bounds = match (
            row.optional_number("outcome_lo")?,
            row.optional_number("outcome_hi")?,
        ) {
            (Some(lo), Some(hi)) => Some((Qty::new(lo), Qty::new(hi))),
            (None, None) => None,
            _ => {
                return Err(invalid(
                    "outcome_lo and outcome_hi must be supplied together",
                ));
            }
        };
        policy.gaussian_crps_bounds = match row.optional_string("gaussian_crps_bounds")? {
            None => false,
            Some("registered-domain") => true,
            Some(_) => {
                return Err(invalid(
                    "gaussian_crps_bounds must be the quoted mode registered-domain, or omitted",
                ));
            }
        };
        policy.event_log_floor = row.optional_number("event_log_floor")?.map(Qty::new);
        if MONITOR_FIELDS.iter().any(|key| row.0.get(key).is_some()) {
            policy.coverage_monitor = Some(CoverageMonitorPolicy {
                alarm_alpha: Qty::new(row.number("monitor_alarm_alpha")?),
                support: row.string("monitor_support")?.to_string(),
                conditional_null: row.string("monitor_conditional_null")?.to_string(),
                order: row
                    .identifiers("monitor_order")?
                    .into_iter()
                    .map(|alias| self.forecast_id(&alias))
                    .collect::<Result<Vec<_>, _>>()?,
            });
        }
        policy.cusum_monitor = cusum::parse(&row, self)?;
        let name = row.string("name")?.to_string();
        let members = row
            .identifiers("members")?
            .into_iter()
            .map(|alias| self.forecast_id(&alias))
            .collect::<Result<Vec<_>, _>>()?;
        let resolution_rule = self.resolution_rule(&row)?;
        let digest = self.ledger.freeze_cohort(CohortSpec {
            name: name.clone(),
            frozen_at_ns: row.assigned_time("frozen_at", observed_ns)?,
            members,
            resolution_rule,
            eligible_sources: row.identifiers("eligible_sources")?,
            policy,
        })?;
        self.cohorts.insert(name, digest);
        Ok(())
    }

    fn resolution_rule(&self, row: &Row<'_>) -> Result<String, Refusal> {
        let rule = row.string("resolution_rule")?;
        let fields = [
            "public_issuer",
            "public_metric",
            "public_period",
            "public_ownership",
            "public_members",
            "public_vintages",
        ];
        if !fields.iter().any(|key| row.0.get(key).is_some()) {
            if rule == "registered-public-cell" {
                return Err(invalid(
                    "registered-public-cell requires all public target fields",
                ));
            }
            return Ok(rule.to_string());
        }
        if rule != "registered-public-cell" {
            return Err(invalid(
                "public target fields require resolution_rule = registered-public-cell",
            ));
        }
        let mut members = BTreeMap::new();
        for entry in row.string("public_members")?.split(',') {
            let (alias, subject) = entry
                .trim()
                .split_once('=')
                .ok_or_else(|| invalid("public_members needs forecast-alias=subject pairs"))?;
            let forecast = self.forecast_id(alias.trim())?;
            if members
                .insert(forecast, subject.trim().to_string())
                .is_some()
            {
                return Err(invalid("duplicate public forecast binding"));
            }
        }
        PublicResolutionPolicy {
            issuer: row.string("public_issuer")?.to_string(),
            metric: PublicMetric::parse(row.string("public_metric")?)?,
            period: PublicPeriod::parse(row.string("public_period")?)?,
            ownership: PublicOwnership::parse(row.string("public_ownership")?)?,
            members,
        }
        .to_resolution_rule_with_vintages(PublicVintagePolicy::parse(
            row.optional_string("public_vintages")?
                .unwrap_or("original_only"),
        )?)
    }

    fn public_policy(
        &self,
        cohort: &str,
        forecast: ObjectId,
    ) -> Result<PublicResolutionPolicy, Refusal> {
        self.public_policy_with_vintages(cohort, forecast)
            .map(|(policy, _)| policy)
    }

    fn public_policy_with_vintages(
        &self,
        cohort: &str,
        forecast: ObjectId,
    ) -> Result<(PublicResolutionPolicy, PublicVintagePolicy), Refusal> {
        let cohort_id = self
            .cohorts
            .get(cohort)
            .ok_or_else(|| absent(format!("unknown cohort {cohort:?}")))?;
        let cohort = self
            .ledger
            .cohort(*cohort_id)
            .ok_or_else(|| absent("frozen cohort missing"))?;
        let (policy, vintages) = PublicResolutionPolicy::parse_resolution_rule_with_vintages(
            &cohort.spec.resolution_rule,
        )?
        .ok_or_else(|| invalid("cohort has no frozen public source-resolution policy"))?;
        if !policy.members.contains_key(&forecast) {
            return Err(invalid(
                "forecast is outside the frozen public source population",
            ));
        }
        Ok((policy, vintages))
    }

    fn public_bound(&self, forecast: ObjectId) -> Result<bool, Refusal> {
        if self.assumption_admissions.contains_key(&forecast) {
            return Ok(true);
        }
        if self
            .correction_admissions
            .get(&forecast)
            .is_some_and(|admission| admission.public_bound())
        {
            return Ok(true);
        }
        for id in self.cohorts.values() {
            let cohort = self
                .ledger
                .cohort(*id)
                .ok_or_else(|| absent("frozen cohort missing"))?;
            if PublicResolutionPolicy::parse_resolution_rule(&cohort.spec.resolution_rule)?
                .is_some_and(|policy| policy.members.contains_key(&forecast))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn outcome(&mut self, row: Row<'_>) -> Result<(), Refusal> {
        self.outcome_at(row, None)
    }

    fn outcome_at(&mut self, row: Row<'_>, observed_ns: Option<i64>) -> Result<(), Refusal> {
        let id = self.forecast_id(row.string("forecast")?)?;
        if self.gold_targets.contains_key(&id) {
            return Err(invalid(
                "a quarterly gold forecast requires [[gold_outcome]] and its source pack",
            ));
        }
        if self.assumption_admissions.contains_key(&id) {
            return Err(invalid(
                "a report assumption requires forecast journal resolve-assumption; caller-supplied outcomes cannot replace its frozen source selector",
            ));
        }
        if self.public_bound(id)? {
            return Err(invalid(
                "this forecast has a frozen public target; use forecast journal resolve or restate, not caller-supplied outcomes",
            ));
        }
        let kind = row.string("kind")?;
        let extra: &[&str] = match kind {
            "published" => &["value", "source", "vintage", "locator", "sha256"],
            "restated" => &[
                "value",
                "source",
                "vintage",
                "locator",
                "sha256",
                "supersedes",
            ],
            "missing" => &["reason"],
            _ => return Err(invalid(format!("unknown outcome kind {kind:?}"))),
        };
        row.allowed(&["forecast", "available_at", "recorded_at", "kind"], extra)?;
        let value = match kind {
            "missing" => OutcomeKind::Missing {
                reason: missing(row.string("reason")?)?,
            },
            _ => {
                let value = Qty::new(row.number("value")?);
                let citation = OutcomeCitation {
                    source: identifier(row.string("source")?)?.to_string(),
                    vintage: row.string("vintage")?.to_string(),
                    locator: row.string("locator")?.to_string(),
                    sha256: hex(row.string("sha256")?)?.0,
                };
                if kind == "published" {
                    OutcomeKind::Published { value, citation }
                } else {
                    let seq = row
                        .optional_integer("supersedes")?
                        .ok_or_else(|| invalid("restatement needs supersedes"))?;
                    OutcomeKind::Restated {
                        value,
                        citation,
                        supersedes: u64::try_from(seq)
                            .map_err(|_| invalid("supersedes must be a positive integer"))?,
                    }
                }
            }
        };
        self.ledger.append_outcome(
            id,
            row.time("available_at")?,
            row.assigned_time("recorded_at", observed_ns)?,
            value,
        )?;
        Ok(())
    }

    fn checkpoint(&mut self, row: Row<'_>) -> Result<(), Refusal> {
        self.checkpoint_report(row).map(|_| ())
    }

    fn checkpoint_report(&mut self, row: Row<'_>) -> Result<Assessment, Refusal> {
        row.allowed(&["cohort", "as_of", "selector", "expected_digest"], &[])?;
        let cohort = row.string("cohort")?;
        let as_of_ns = row.time("as_of")?;
        let selector = selection(row.string("selector")?)?;
        let expected = row
            .optional_string("expected_digest")?
            .map(hex)
            .transpose()?;
        let report = self.assessment(cohort, as_of_ns, selector)?;
        if expected.is_some_and(|digest| digest != report.digest) {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                format!(
                    "assessment checkpoint expected {}, replay produced {}",
                    expected.map_or_else(String::new, |d| d.to_hex()),
                    report.digest
                ),
            ));
        }
        if expected.is_some()
            && let Some(monitor) = &report.coverage_monitor
        {
            gold::record_exposure(self, monitor, report.digest);
        }
        self.checkpoints.push(Checkpoint {
            cohort: cohort.to_string(),
            as_of_ns,
            selector,
            digest: report.digest,
            expected,
            flag: report.summary.flag,
            resolved: report.summary.n_resolved,
            members: report.summary.n_members,
        });
        Ok(report)
    }

    fn forecast_id(&self, alias: &str) -> Result<ObjectId, Refusal> {
        self.forecasts
            .get(alias)
            .copied()
            .ok_or_else(|| absent(format!("unknown forecast alias {alias:?}")))
    }

    fn assessment(
        &mut self,
        name: &str,
        as_of_ns: i64,
        selector: OutcomeSelector,
    ) -> Result<Assessment, Refusal> {
        let cohort = self
            .cohorts
            .get(name)
            .copied()
            .ok_or_else(|| absent(format!("unknown cohort {name:?}")))?;
        self.ledger.assess(cohort, as_of_ns, selector).cloned()
    }

    fn render(&self, report: &Assessment, transcript: Digest32) -> Result<String, Refusal> {
        self.render_origin(
            report,
            transcript,
            "transcript_sha256",
            "read_only_replay",
            "supplied_not_verified",
            None,
        )
    }

    fn render_origin(
        &self,
        report: &Assessment,
        identity: Digest32,
        identity_key: &str,
        mode: &str,
        authority_times: &str,
        checkpoint_count: Option<usize>,
    ) -> Result<String, Refusal> {
        let cohort = self
            .ledger
            .cohort(report.cohort)
            .ok_or_else(|| absent("assessment cohort missing"))?;
        let members = report
            .per_member
            .iter()
            .map(|m| self.member_json(m))
            .collect::<Result<Vec<_>, _>>()?
            .join(",");
        let checkpoints = self.checkpoints.iter().take(checkpoint_count.unwrap_or(self.checkpoints.len())).map(|c| format!(
            "{{\"cohort\":{},\"as_of\":{},\"selector\":{},\"digest\":{},\"expected_digest_matched\":{}}}",
            js(&c.cohort), utc(c.as_of_ns), js(selector_name(c.selector)), js(&c.digest.to_hex()),
            if c.expected.is_some() { "true" } else { "null" },
        )).collect::<Vec<_>>().join(",");
        let monitor = report
            .coverage_monitor
            .as_ref()
            .map(|monitor| {
                self.coverage_monitor_json(monitor)
                    .map(|value| format!(",\"coverage_monitor\":{value}"))
            })
            .transpose()?
            .unwrap_or_default();
        let segments = segments::assessment_json(self, report)?;
        let diagnostics = diagnostics::assessment_json(self, report)?;
        let cusum = cusum::assessment_json(self, report)?;
        Ok(format!(
            "{{\"schema\":\"fmine.forecast-assessment.v1\",\"mode\":{},\"lane\":{},{identity_key}:{},\"authority_times\":{},\"source_citations\":{},\"external_time_proof\":\"not_verified\",\"temporal_validation\":{},\"cohort\":{},\"assessment\":{{\"as_of\":{},\"selector\":{},\"digest\":{},\"summary\":{},\"members\":[{}]{monitor}{cusum}{segments}{diagnostics}}},\"checkpoints\":[{}]}}",
            js(mode),
            js(&self.lane),
            js(&identity.to_hex()),
            js(authority_times),
            js(
                if report
                    .per_member
                    .iter()
                    .any(|member| member.selected_event.is_some_and(|(seq, _)| {
                        let event = (member.forecast_id, seq);
                        self.source_admissions.contains_key(&event)
                            || self.plant_outcome_admissions.contains_key(&event)
                            || self.gold_admissions.contains_key(&event)
                    }))
                {
                    "per_member_admission_evidence"
                } else {
                    "supplied_not_verified"
                }
            ),
            self.temporal_validation
                .as_deref()
                .unwrap_or(provenance::NOT_CHECKED),
            cohort_json(cohort),
            utc(report.as_of_ns),
            js(selector_name(report.selector)),
            js(&report.digest.to_hex()),
            summary_json(report),
            members,
            checkpoints,
            identity_key = js(identity_key),
        ))
    }

    fn coverage_monitor_json(
        &self,
        monitor: &CoverageMonitorAssessment,
    ) -> Result<String, Refusal> {
        let observations = monitor
            .observations
            .iter()
            .map(|observation| {
                self.member_json(&observation.member).map(|member| {
                    format!(
                        "{{\"member\":{member},\"interval\":{},\"hit\":{}}}",
                        pair(observation.interval),
                        observation.hit,
                    )
                })
            })
            .collect::<Result<Vec<_>, _>>()?
            .join(",");
        let blocked = monitor
            .blocked_by
            .as_ref()
            .map(|member| self.member_json(member))
            .transpose()?
            .unwrap_or_else(|| "null".into());
        let s = monitor.snapshot;
        Ok(format!(
            "{{\"policy\":{},\"null_probability\":{},\"selector\":\"first-published\",\"null_kind\":\"exact_conditional_point_null\",\"assumption_verified\":false,\"n_observed\":{},\"hits\":{},\"log_e_value\":{},\"max_log_e_value\":{},\"log_threshold\":{},\"e_value\":{},\"max_e_value\":{},\"threshold\":{},\"first_crossing\":{},\"alarmed\":{},\"blocked_by\":{blocked},\"n_deferred\":{},\"n_deferred_resolved\":{},\"observations\":[{observations}]}}",
            monitor_policy_json(&monitor.policy),
            monitor.null_probability.value(),
            s.n,
            s.hits,
            s.log_e_value,
            s.max_log_e_value,
            s.log_threshold,
            optional_number(s.e_value()),
            optional_number(s.max_e_value()),
            optional_number(s.threshold()),
            s.first_crossing
                .map_or_else(|| "null".into(), |n| n.to_string()),
            s.alarmed(),
            monitor.n_deferred,
            monitor.n_deferred_resolved,
        ))
    }

    fn member_json(&self, member: &MemberAssessment) -> Result<String, Refusal> {
        let record = self
            .ledger
            .forecast(member.forecast_id)
            .ok_or_else(|| absent("assessment member missing"))?;
        let alias = self
            .aliases
            .get(&member.forecast_id)
            .ok_or_else(|| absent("assessment member alias missing"))?;
        let selected = if let Some((seq, digest)) = member.selected_event {
            let event = self
                .ledger
                .outcomes(member.forecast_id)
                .iter()
                .find(|e| e.seq == seq && e.digest == digest)
                .ok_or_else(|| absent("selected outcome event missing"))?;
            let (kind, supersedes) = match event.kind {
                OutcomeKind::Published { .. } => ("published", "null".to_string()),
                OutcomeKind::Restated { supersedes, .. } => ("restated", supersedes.to_string()),
                OutcomeKind::Missing { .. } => ("missing", "null".to_string()),
            };
            format!(
                "{{\"seq\":{seq},\"digest\":{},\"previous_digest\":{},\"kind\":{},\"supersedes\":{supersedes},\"available_at\":{},\"recorded_at\":{}}}",
                js(&digest.to_hex()),
                js(&event.previous_digest.to_hex()),
                js(kind),
                utc(event.availability_time_ns),
                utc(event.record_time_ns)
            )
        } else {
            "null".to_string()
        };
        let outcome = match &member.outcome {
            MemberOutcome::Resolved {
                value, citation, ..
            } => format!(
                "{{\"status\":\"resolved\",\"value\":{},\"citation\":{{\"source\":{},\"vintage\":{},\"locator\":{},\"sha256\":{}}}}}",
                value.value(),
                js(&citation.source),
                js(&citation.vintage),
                js(&citation.locator),
                js(&Digest32(citation.sha256).to_hex())
            ),
            MemberOutcome::Unresolved { reason } => format!(
                "{{\"status\":\"unresolved\",\"reason\":{}}}",
                js(missing_name(*reason))
            ),
        };
        let admission = member
            .selected_event
            .and_then(|(seq, _)| {
                self.source_admissions
                    .get(&(member.forecast_id, seq))
                    .map(live::SourceAdmission::to_json)
                    .or_else(|| {
                        self.plant_outcome_admissions
                            .get(&(member.forecast_id, seq))
                            .map(|admission| admission.json().to_string())
                    })
                    .or_else(|| {
                        self.gold_admissions
                            .get(&(member.forecast_id, seq))
                            .map(gold::Admission::json)
                    })
            })
            .unwrap_or_else(|| "null".to_string());
        let metadata = segments::metadata_field(record.metadata.as_ref());
        let correction = self
            .correction_admissions
            .get(&member.forecast_id)
            .map_or_else(String::new, |admission| {
                format!(",\"correction\":{}", admission.compact_json())
            });
        Ok(format!(
            "{{\"alias\":{},\"forecast_id\":{},\"model_key\":{},\"registered_at\":{},\"outcome_due\":{},\"payload\":{}{metadata},\"selected_event\":{selected},\"outcome\":{outcome},\"source_admission\":{admission}{correction}}}",
            js(alias),
            js(&record.forecast_id.to_string()),
            js(&record.model_key),
            utc(record.registered_ns),
            utc(record.freeze_time_ns),
            payload_json(&record.payload)
        ))
    }
}

struct Row<'a>(&'a TomlRow);

impl<'a> Row<'a> {
    fn allowed(&self, common: &[&str], extra: &[&str]) -> Result<(), Refusal> {
        for field in &self.0.fields {
            if !common.contains(&field.key.as_str()) && !extra.contains(&field.key.as_str()) {
                return Err(invalid(format!(
                    "line {}: unknown field {:?}",
                    field.line, field.key
                )));
            }
        }
        Ok(())
    }
    fn optional_string(&self, key: &str) -> Result<Option<&'a str>, Refusal> {
        match self.0.get(key) {
            Some(TomlField {
                value: TomlValue::Str(s),
                ..
            }) if !s.trim().is_empty() => Ok(Some(s)),
            Some(_) => Err(invalid(format!("{key} must be a nonempty quoted string"))),
            None => Ok(None),
        }
    }
    fn string(&self, key: &str) -> Result<&'a str, Refusal> {
        self.optional_string(key)?
            .ok_or_else(|| invalid(format!("missing {key}")))
    }
    fn optional_integer(&self, key: &str) -> Result<Option<i64>, Refusal> {
        match self.0.get(key) {
            Some(TomlField {
                value: TomlValue::Int(n),
                ..
            }) => Ok(Some(*n)),
            Some(_) => Err(invalid(format!("{key} must be an integer"))),
            None => Ok(None),
        }
    }
    fn number(&self, key: &str) -> Result<f64, Refusal> {
        number(self.string(key)?)
    }
    fn optional_number(&self, key: &str) -> Result<Option<f64>, Refusal> {
        self.optional_string(key)?.map(number).transpose()
    }
    fn time(&self, key: &str) -> Result<i64, Refusal> {
        time(self.string(key)?)
    }
    fn assigned_time(&self, key: &str, observed_ns: Option<i64>) -> Result<i64, Refusal> {
        match observed_ns {
            Some(_) if self.0.get(key).is_some() => Err(invalid(format!(
                "live journal requests cannot supply {key}; the writer assigns its observed clock time"
            ))),
            Some(now) => Ok(now),
            None => self.time(key),
        }
    }
    fn numbers(&self, key: &str) -> Result<Vec<f64>, Refusal> {
        self.string(key)?
            .split(',')
            .map(|s| number(s.trim()))
            .collect()
    }
    fn exact_weights(&self) -> Result<Vec<ExactQty>, Refusal> {
        self.string("weights")?
            .split(',')
            .map(|text| {
                let text = text.trim();
                if let Some((num, den)) = text.split_once('/') {
                    let num = num
                        .parse::<i128>()
                        .map_err(|_| invalid("invalid weight numerator"))?;
                    let den = den
                        .parse::<i128>()
                        .map_err(|_| invalid("invalid weight denominator"))?;
                    ExactQty::new(num, den)
                } else {
                    ExactQty::from_decimal_str(text)
                }
                .map_err(|error| {
                    invalid(format!("invalid exact forecast weight {text:?}: {error}"))
                })
            })
            .collect()
    }
    fn identifiers(&self, key: &str) -> Result<Vec<String>, Refusal> {
        self.string(key)?
            .split(',')
            .map(|s| identifier(s.trim()).map(str::to_string))
            .collect()
    }
}

fn invalid(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::UndeclaredUnitBasisOrTz107, detail)
}
fn absent(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::NoClaimInDomain201, detail)
}
fn identifier(s: &str) -> Result<&str, Refusal> {
    if s.is_empty()
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
    {
        Err(invalid(format!(
            "identifier {s:?} must contain only ASCII letters, digits, _, ., :, or -"
        )))
    } else {
        Ok(s)
    }
}
fn number(s: &str) -> Result<f64, Refusal> {
    s.parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| {
            invalid(format!(
                "{s:?} must be a finite floating-point number in a quoted string"
            ))
        })
}
fn hex(s: &str) -> Result<Digest32, Refusal> {
    parse_hex32(s)
        .map(Digest32)
        .ok_or_else(|| invalid("digest must contain exactly 64 hexadecimal characters"))
}
fn time(s: &str) -> Result<i64, Refusal> {
    parse_utc(s)
        .and_then(|n| n.checked_mul(1_000_000_000))
        .ok_or_else(|| {
            invalid(format!(
                "{s:?} must be YYYY-MM-DDTHH:MM:SSZ within the signed nanosecond range"
            ))
        })
}
fn selection(s: &str) -> Result<OutcomeSelector, Refusal> {
    match s {
        "first-published" => Ok(OutcomeSelector::FirstPublished),
        "latest-as-of" => Ok(OutcomeSelector::LatestAsOf),
        _ => Err(invalid("selector must be first-published or latest-as-of")),
    }
}
fn selector_name(s: OutcomeSelector) -> &'static str {
    match s {
        OutcomeSelector::FirstPublished => "first-published",
        OutcomeSelector::LatestAsOf => "latest-as-of",
    }
}
fn missing(s: &str) -> Result<MissingReason, Refusal> {
    match s {
        "pending" => Ok(MissingReason::Pending),
        "not_published" => Ok(MissingReason::NotPublished),
        "withdrawn" => Ok(MissingReason::Withdrawn),
        "definition_changed" => Ok(MissingReason::DefinitionChanged),
        "divested" => Ok(MissingReason::Divested),
        "overdue" => Ok(MissingReason::Overdue),
        _ => Err(invalid(format!("unknown missing reason {s:?}"))),
    }
}
fn missing_name(s: MissingReason) -> &'static str {
    match s {
        MissingReason::Pending => "pending",
        MissingReason::NotPublished => "not_published",
        MissingReason::Withdrawn => "withdrawn",
        MissingReason::DefinitionChanged => "definition_changed",
        MissingReason::Divested => "divested",
        MissingReason::Overdue => "overdue",
    }
}
fn utc(ns: i64) -> String {
    js(&utc_text(ns))
}
fn utc_text(ns: i64) -> String {
    let text = format_utc(ns.div_euclid(1_000_000_000));
    let nanos = ns.rem_euclid(1_000_000_000);
    if nanos == 0 {
        text
    } else {
        format!("{}.{nanos:09}Z", text.trim_end_matches('Z'))
    }
}
fn display_or<T: ToString>(value: Option<T>, missing: &str) -> String {
    value.map_or_else(|| missing.to_string(), |value| value.to_string())
}

fn optional_number(n: Option<f64>) -> String {
    display_or(n, "null")
}
fn pair<U: Copy>((lo, hi): (Qty<U>, Qty<U>)) -> String {
    format!("[{},{}]", lo.value(), hi.value())
}

fn coverage_json(coverage: Option<CoverageSummary>) -> String {
    coverage.map_or_else(
        || "null".into(),
        |coverage| {
            format!(
                "{{\"inside\":{},\"observed_fraction\":{},\"whole_cohort\":{}}}",
                coverage.inside,
                optional_number(coverage.observed_fraction.map(Qty::value)),
                pair(coverage.whole_cohort),
            )
        },
    )
}

fn unresolved_json(reasons: &BTreeMap<MissingReason, usize>) -> String {
    reasons
        .iter()
        .map(|(reason, n)| format!("{}:{n}", js(missing_name(*reason))))
        .collect::<Vec<_>>()
        .join(",")
}

fn cohort_json(cohort: &Cohort) -> String {
    let spec = &cohort.spec;
    let p = &spec.policy;
    let public = PublicResolutionPolicy::parse_resolution_rule_with_vintages(&spec.resolution_rule)
        .ok().flatten().map_or_else(|| "null".into(), |(policy, vintages)| format!(
            "{{\"issuer\":{},\"metric\":{},\"unit\":{},\"period\":{},\"ownership\":{},\"outcome_selector\":{},\"members\":[{}]}}",
            js(&policy.issuer), js(policy.metric.as_str()), js(policy.metric.unit()),
            js(&policy.period.label()), js(&policy.ownership.label()),
            js(match vintages {
                PublicVintagePolicy::OriginalOnly => "original_release_only",
                PublicVintagePolicy::RegisteredComparatives => "original_then_registered_comparatives",
            }),
            policy.members.iter().map(|(id, subject)| format!("{{\"forecast_id\":{},\"subject\":{}}}", js(&id.to_string()), js(subject))).collect::<Vec<_>>().join(","),
        ));
    let monitor = p
        .coverage_monitor
        .as_ref()
        .map_or_else(String::new, |policy| {
            format!(",\"coverage_monitor\":{}", monitor_policy_json(policy))
        });
    let event_log = p.event_log_floor.map_or_else(String::new, |floor| {
        format!(",\"event_log_floor\":{}", floor.value())
    });
    let cusum = p.cusum_monitor.as_ref().map_or_else(String::new, |policy| {
        format!(",\"cusum_monitor\":{}", cusum::policy_json(policy))
    });
    let gaussian_bounds = if p.gaussian_crps_bounds {
        ",\"gaussian_crps_bounds\":\"registered-domain\""
    } else {
        ""
    };
    format!(
        "{{\"name\":{},\"digest\":{},\"frozen_at\":{},\"resolution_rule\":{},\"public_resolution\":{public},\"eligible_sources\":[{}],\"policy\":{{\"alpha\":{},\"min_calibration_n\":{},\"correlation_range\":{},\"outcome_bounds\":{}{monitor}{cusum}{event_log}{gaussian_bounds}}}}}",
        js(&spec.name),
        js(&cohort.digest.to_hex()),
        utc(spec.frozen_at_ns),
        js(&spec.resolution_rule),
        spec.eligible_sources
            .iter()
            .map(|s| js(s))
            .collect::<Vec<_>>()
            .join(","),
        p.alpha.value(),
        p.min_calibration_n,
        pair(p.correlation_range),
        p.outcome_bounds.map_or_else(|| "null".to_string(), pair)
    )
}

fn monitor_policy_json(policy: &CoverageMonitorPolicy) -> String {
    format!(
        "{{\"alarm_alpha\":{},\"support\":{},\"conditional_null\":{},\"order\":[{}]}}",
        policy.alarm_alpha.value(),
        js(&policy.support),
        js(&policy.conditional_null),
        policy
            .order
            .iter()
            .map(|id| js(&id.to_string()))
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn payload_json(payload: &ForecastPayload) -> String {
    fn array<U: Copy>(v: &[Qty<U>]) -> String {
        v.iter()
            .map(|x| x.value().to_string())
            .collect::<Vec<_>>()
            .join(",")
    }
    match payload {
        ForecastPayload::Gaussian { mean, std_dev } => {
            format!(
                "{{\"kind\":\"gaussian\",\"mean\":{},\"std_dev\":{}}}",
                mean.value(),
                std_dev.value()
            )
        }
        ForecastPayload::Interval { lo, hi, nominal } => format!(
            "{{\"kind\":\"interval\",\"lo\":{},\"hi\":{},\"nominal\":{}}}",
            lo.value(),
            hi.value(),
            optional_number(nominal.map(Qty::value))
        ),
        ForecastPayload::Quantiles { levels, values } => format!(
            "{{\"kind\":\"quantiles\",\"levels\":[{}],\"values\":[{}]}}",
            array(levels),
            array(values)
        ),
        ForecastPayload::Bernoulli { probability } => {
            format!(
                "{{\"kind\":\"bernoulli\",\"probability\":{}}}",
                probability.value()
            )
        }
        ForecastPayload::Empirical { samples } => format!(
            "{{\"kind\":\"empirical\",\"weight_kind\":\"uniform\",\"quantile_rule\":\"inverse_ecdf\",\"samples\":[{}]}}",
            array(samples)
        ),
        ForecastPayload::WeightedEmpirical { samples, weights } => format!(
            "{{\"kind\":\"weighted_empirical\",\"weight_kind\":\"exact_probability\",\"quantile_rule\":\"inverse_exact_cdf_decimal_alpha\",\"samples\":[{}],\"weights\":[{}]}}",
            array(samples),
            weights
                .iter()
                .map(|weight| js(&format!("{}/{}", weight.num(), weight.den())))
                .collect::<Vec<_>>()
                .join(","),
        ),
    }
}

fn score_json(score: Option<ScoreSummary>) -> String {
    score.map_or_else(|| "null".to_string(), |s| format!(
        "{{\"n_scored\":{},\"observed_mean\":{},\"whole_cohort\":{{\"lower\":{},\"upper\":{},\"upper_unbounded\":{}}}}}",
        s.n_scored, optional_number(s.observed_mean.map(Qty::value)), s.whole_cohort.lower.value(), optional_number(s.whole_cohort.upper.map(Qty::value)), s.whole_cohort.upper.is_none()))
}

fn summary_json(report: &Assessment) -> String {
    let s = &report.summary;
    let event_log = s.event_log.map_or_else(String::new, |log| {
        format!(
            ",\"event_log\":{{\"probability_floor\":{},\"units\":\"nats\",\"loss_kind\":\"capped_negative_log_probability\",\"strictly_proper\":false,\"score\":{}}}",
            log.probability_floor.value(), score_json(Some(log.score)),
        )
    });
    let coverage = coverage_json(s.coverage);
    let reasons = unresolved_json(&s.unresolved_by_reason);
    format!(
        "{{\"n_members\":{},\"n_resolved\":{},\"n_unresolved\":{},\"unresolved_by_reason\":{{{reasons}}},\"bounds_kind\":\"whole_cohort_completion_bounds_not_confidence_intervals\",\"coverage\":{coverage},\"crps\":{},\"interval_score\":{},\"brier\":{}{event_log},\"effective_n\":{{\"lower\":{},\"upper\":{},\"correlation_range\":{}}},\"mean_standardized_bias\":{},\"calibration_flag\":{}}}",
        s.n_members,
        s.n_resolved,
        s.n_unresolved,
        score_json(s.crps),
        score_json(s.interval_score),
        score_json(s.brier),
        s.effective_n.lower.value(),
        s.effective_n.upper.value(),
        pair(s.effective_n.correlation_range),
        optional_number(s.mean_standardized_bias.map(Qty::value)),
        js(s.flag.as_str())
    )
}

#[cfg(test)]
#[path = "../../xtask/testdata/forecast_replay_controls.rs"]
mod tests;
