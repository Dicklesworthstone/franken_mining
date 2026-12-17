//! Synthetic decision choices retain the exact comparison rather than reevaluating mutable inputs.
//! These tests exercise local history only, with invented clocks and explicitly declared code identities.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_claim::forecast_journal::Entry;
use fmine_cli::decision_journal::{
    Choice, Command, ForecastSelection, PolicySelection, execute_with_clock,
};
use fmine_cli::forecast_journal::{
    Command as ForecastCommand, execute_with_clock as forecast_with_clock,
};
use fmine_cli::{CliCommand, Envelope, OutputFormat, execute_command, parse_args};
use fmine_core::hash::{Digest32, sha256};
use fmine_io::forecast::Journal;
use fmine_io::omf::json::{Json, parse as parse_json};
use fmine_registry::toml_subset::{TomlValue, parse_subset};
use fmine_runtime::{ClockError, WallClock};

#[path = "decision_journal/stage_review.rs"]
mod stage_review;
#[path = "decision_journal/staged_capital.rs"]
mod staged_capital;

static NEXT: AtomicU64 = AtomicU64::new(0);
const MODEL: &str = include_str!("../../../tests/decisions/expansion.toml");
const INFORMATION: &str = include_str!("../../../tests/decisions/metallurgical_test.toml");
const CONSTRAINED: &str = include_str!("../../../tests/decisions/constrained_testwork.toml");
const SHIFT_FEED: &str = include_str!("../../../tests/decisions/stockpile_holdback.toml");
const PURCHASE: &str = include_str!("../../../tests/capital/executive_purchase.toml");
const OPERATING_REVIEW: &str = include_str!("../../../tests/capital/executive_care.toml");
const INVESTMENT_PORTFOLIO: &str =
    include_str!("../../../tests/capital/production_investments.toml");
const KPI_PORTFOLIO: &str = include_str!("../../../tests/capital/kpi_constraints.toml");
const HINDCAST_APPROVAL: &str = include_str!("../../../tests/capital/hindcast_approval.toml");
const HINDCAST_OUTCOME: &str = include_str!("../../../tests/capital/hindcast_outcome.toml");
const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

const CAPITAL_BASE: &str = r#"schema = "fmine.capital-program.v1"
model_key = "journal-capital"
question = "Which synthetic capital bundle should be retained?"
currency = "USD"
valuation_basis = "Synthetic net USD; capital is already included"
budget = "100"
tail_mass = "1/2"
max_tail_loss = "0"
payoff_convention = "additive_net_delta_nav"
reference_class_basis = "Unadjusted synthetic assumptions"

[[state]]
id = "good"
weight = "3/4"

[[state]]
id = "bad"
weight = "1/4"

[[candidate]]
id = "risky"
label = "Synthetic state-sensitive investment"
cost = "100"
reference_class_basis = "Unadjusted synthetic assumptions"

[[payoff]]
candidate = "risky"
state = "good"
value = "20"

[[payoff]]
candidate = "risky"
state = "bad"
value = "-12"

[[uu]]
id = "omitted"
description = "An omitted regime changes these synthetic returns"
trigger = "Observed returns leave the supplied support"
downside_usd_m = "1"
"#;

const CAPITAL_SAFE: &str = r#"
[[candidate]]
id = "safe"
label = "Synthetic constant-return investment"
cost = "100"
reference_class_basis = "Unadjusted synthetic assumptions"

[[payoff]]
candidate = "safe"
state = "good"
value = "8"

[[payoff]]
candidate = "safe"
state = "bad"
value = "8"
"#;

const CAPITAL_STRESS: &str = r#"
[[robustness]]
method = "wasserstein_1"
radius = "1/4"
metric_basis = "Synthetic unit distance between the two states"
radius_basis = "Declared stress only; no calibrated coverage"

[[transport_distance]]
from = "good"
to = "good"
value = "0/1"

[[transport_distance]]
from = "good"
to = "bad"
value = "1/1"

[[transport_distance]]
from = "bad"
to = "good"
value = "1/1"

[[transport_distance]]
from = "bad"
to = "bad"
value = "0/1"
"#;

fn binary() -> PathBuf {
    if let Some(path) = std::env::var_os("FMINE_TEST_BINARY") {
        return PathBuf::from(path);
    }
    let executable = std::env::current_exe().expect("current T executable");
    let profile = executable
        .ancestors()
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name == "deps" || name == "build")
        })
        .and_then(Path::parent)
        .expect("Cargo profile directory; set FMINE_TEST_BINARY for another layout");
    profile.join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
}

struct Clock(i64);
impl WallClock for Clock {
    fn now_ns(&self) -> Result<i64, ClockError> {
        Ok(self.0)
    }
}

struct NoClock;
impl WallClock for NoClock {
    fn now_ns(&self) -> Result<i64, ClockError> {
        panic!("read-only history must not observe a clock")
    }
}

fn field<'a>(value: &'a str, key: &str) -> &'a str {
    value
        .split_once(&format!("\"{key}\":\""))
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap()
}

fn head(envelope: &Envelope) -> Digest32 {
    Digest32(fmine_calib::record::parse_hex32(field(&envelope.payload_json, "head")).unwrap())
}

fn successful(envelope: Envelope) -> Envelope {
    assert_eq!(envelope.exit_code, 0, "{envelope:?}");
    for flag in [
        "reserve_disclosure_claim",
        "execution_authorized",
        "geotechnical_signoff",
        "regulatory_compliance_claim",
    ] {
        assert!(envelope.to_json().contains(&format!("\"{flag}\":false")));
    }
    envelope
}

fn hindcast_cli(f: &Fixture, args: &[&str]) -> Envelope {
    let args: Vec<_> = ["decide", "hindcast"]
        .into_iter()
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect();
    fmine_cli::invoke(&args, &f.root).0
}

fn hindcast_freeze(f: &Fixture) -> Envelope {
    successful(hindcast_cli(f, &["freeze", "model.toml"]))
}

fn hindcast_recorded_score(f: &Fixture, head: Digest32, id: &str, outcome: &str) -> Envelope {
    hindcast_cli(
        f,
        &[
            "score-recorded",
            "decisions.journal",
            "--head",
            &head.to_hex(),
            "--decision",
            id,
            "--outcome",
            outcome,
        ],
    )
}

fn hindcast_time(utc: &str) -> i64 {
    fmine_calib::record::parse_utc(utc).unwrap() * fmine_time::NS_PER_SEC
}

#[test]
fn hindcast_scores_the_retained_approval_at_the_selected_record() {
    let f = Fixture::new();
    let other = head(&successful(execute_with_clock(
        &f.record(f.initial, "other-decision", "smaller"),
        &f.root,
        &Clock(200),
    )));
    fs::write(&f.model, HINDCAST_APPROVAL).unwrap();
    let outcome_path = f.root.join("outcome.toml");
    fs::write(&outcome_path, HINDCAST_OUTCOME).unwrap();
    let freeze = hindcast_freeze(&f);
    let approval_digest = field(&freeze.payload_json, "approval_digest");
    let action = format!("stage_with_recourse@{approval_digest}");
    let frozen_card = parse_json(freeze.payload_json.as_bytes()).unwrap();
    assert!(
        frozen_card
            .get("journal_actions")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|choice| choice.as_str() == Some(action.as_str()))
    );
    let cut = hindcast_time("2023-02-24T15:00:00Z");
    let first = head(&successful(execute_with_clock(
        &f.record(other, "approval-one", &action),
        &f.root,
        &Clock(cut + 10),
    )));
    let second = head(&successful(execute_with_clock(
        &f.record(
            first,
            "approval-two",
            &format!("defer_or_pass@{approval_digest}"),
        ),
        &f.root,
        &Clock(cut + 30),
    )));
    fs::write(&f.model, "edited since approval").unwrap();
    let bytes = fs::read(&f.journal).unwrap();
    let score = successful(hindcast_recorded_score(
        &f,
        second,
        "approval-one",
        "outcome.toml",
    ));
    let score_json = parse_json(score.payload_json.as_bytes()).unwrap();
    let registration = score_json.get("registration").unwrap();
    assert_eq!(field(&score.payload_json, "mode"), "score-recorded");
    assert_eq!(
        field(&score.payload_json, "approval_digest"),
        approval_digest
    );
    assert_eq!(field(&score.payload_json, "recorded_action"), action);
    assert_eq!(field(&score.payload_json, "journal_head"), second.to_hex());
    assert_eq!(field(&score.payload_json, "record_head"), first.to_hex());
    assert_eq!(
        field(&score.payload_json, "h7d_advantage_usd_per_share"),
        "2/5"
    );
    assert_eq!(
        score_json.get("approval_source"),
        frozen_card.get("approval_source")
    );
    let times = registration
        .get("time_bounds_ns")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(times[0].as_str(), Some(cut.to_string().as_str()));
    assert_eq!(times[1].as_str(), Some((cut + 20).to_string().as_str()));
    let repeat = successful(hindcast_recorded_score(
        &f,
        second,
        "approval-one",
        "outcome.toml",
    ));
    assert_eq!(score.to_json(), repeat.to_json());
    let stale = hindcast_recorded_score(&f, first, "approval-one", "missing.toml");
    assert_eq!(stale.refusal.unwrap().code, "FMINE-REF-502");
    let missing = hindcast_recorded_score(&f, second, "absent", "missing.toml");
    assert!(
        missing
            .refusal
            .unwrap()
            .what
            .contains("decision id is absent")
    );
    let unrelated = hindcast_recorded_score(&f, second, "other-decision", "missing.toml");
    assert!(
        unrelated
            .refusal
            .unwrap()
            .what
            .contains("does not retain a capital hindcast")
    );
    fs::write(
        outcome_path,
        HINDCAST_OUTCOME.replace("north-basin-expansion", "another-case"),
    )
    .unwrap();
    let wrong = hindcast_recorded_score(&f, second, "approval-one", "outcome.toml");
    assert!(
        wrong
            .refusal
            .unwrap()
            .what
            .contains("outcome case_id differs")
    );
    assert_eq!(fs::read(&f.journal).unwrap(), bytes);
}

#[test]
fn observed_capital_closeout_scores_only_the_retained_action() {
    const OBSERVED: &str = include_str!("../../../tests/capital/hindcast_observed_outcome.toml");
    let f = Fixture::new();
    fs::write(&f.model, HINDCAST_APPROVAL).unwrap();
    let frozen = hindcast_freeze(&f);
    let pin = field(&frozen.payload_json, "approval_digest");
    let path = f.root.join("observed.toml");
    fs::write(&path, OBSERVED).unwrap();
    let unfrozen = hindcast_cli(
        &f,
        &[
            "score",
            "model.toml",
            "--outcome",
            "observed.toml",
            "--approval-digest",
            pin,
        ],
    );
    assert_eq!(unfrozen.refusal.unwrap().code, "FMINE-REF-105");
    let action = format!("stage_with_recourse@{pin}");
    let cut = hindcast_time("2023-02-24T15:00:00Z");
    let registered = head(&successful(execute_with_clock(
        &f.record(f.initial, "chosen", &action),
        &f.root,
        &Clock(cut + 10),
    )));
    let at_resolution = head(&successful(execute_with_clock(
        &f.record(registered, "too-late", &action),
        &f.root,
        &Clock(hindcast_time("2025-11-20T12:00:00Z") - 10),
    )));
    let score = |id| hindcast_recorded_score(&f, at_resolution, id, "observed.toml");
    assert_eq!(score("too-late").refusal.unwrap().code, "FMINE-REF-108");
    fs::write(&f.model, "changed after registration").unwrap();
    let report = successful(score("chosen"));
    assert!(
        report
            .rendered_markdown
            .as_ref()
            .unwrap()
            .contains("Observed minus expected was -179/500")
    );
    let json = parse_json(report.payload_json.as_bytes()).unwrap();
    let result = json.get("score").unwrap();
    for (key, value) in [
        ("basis", "observed_recorded_action"),
        ("action", "stage_with_recourse"),
        ("expected_delta_nav_usd_per_share", "129/500"),
        ("observed_delta_nav_usd_per_share", "-1/10"),
        ("observed_minus_expected_usd_per_share", "-179/500"),
    ] {
        assert_eq!(result.get(key).and_then(Json::as_str), Some(value));
    }
    for key in [
        "h7a_regret_usd_per_share",
        "h7d_regret_usd_per_share",
        "capex_multiple",
        "schedule_slip_months",
    ] {
        assert_eq!(result.get(key), Some(&Json::Null));
    }
    let with_measures = OBSERVED.replace(
        "observed_nav_usd_m",
        "capex_usd_m = \"0\"\nschedule_slip_months = \"-2\"\nobserved_nav_usd_m",
    );
    fs::write(&path, with_measures).unwrap();
    let updated = successful(score("chosen"));
    assert_eq!(field(&updated.payload_json, "capex_multiple"), "0");
    assert_ne!(
        field(&updated.payload_json, "outcome_digest"),
        field(&report.payload_json, "outcome_digest")
    );
    fs::write(
        &path,
        OBSERVED.replace("stage_with_recourse", "approve_full"),
    )
    .unwrap();
    assert_eq!(score("chosen").refusal.unwrap().code, "FMINE-REF-105");
    fs::write(
        &path,
        OBSERVED.replace("[[evidence]]", "full_nav_usd_m = \"0\"\n[[evidence]]"),
    )
    .unwrap();
    assert_eq!(score("chosen").refusal.unwrap().code, "FMINE-REF-105");
}

#[test]
fn journal_replays_the_approval_time_cone_from_retained_bytes() {
    const TRACED: &str = include_str!("../../../tests/capital/hindcast_approval_ancestry.toml");
    let f = Fixture::new();
    fs::write(&f.model, TRACED).unwrap();
    let freeze = hindcast_freeze(&f);
    let pin = field(&freeze.payload_json, "approval_digest");
    let record = f.record(f.initial, "traced", &format!("approve_full@{pin}"));
    let cut = hindcast_time("2023-02-24T15:00:00Z");
    fs::write(&f.model, TRACED.replace("seq = 8", "seq = 7")).unwrap();
    f.refuses_without_append(&record, cut + 10, "FMINE-REF-507");
    fs::write(&f.model, TRACED).unwrap();
    let head = head(&successful(execute_with_clock(
        &record,
        &f.root,
        &Clock(cut + 10),
    )));
    fs::write(&f.model, "replaced after approval").unwrap();
    fs::write(f.root.join("outcome.toml"), HINDCAST_OUTCOME).unwrap();
    let result = successful(hindcast_recorded_score(&f, head, "traced", "outcome.toml"));
    assert_eq!(field(&result.payload_json, "approval_digest"), pin);
    let freeze = parse_json(freeze.payload_json.as_bytes()).unwrap();
    let scored = parse_json(result.payload_json.as_bytes()).unwrap();
    assert_eq!(freeze.get("ancestry"), scored.get("ancestry"));
    assert!(
        scored
            .get("ancestry")
            .unwrap()
            .get("evidence_roots")
            .is_some()
    );
}

#[test]
fn hindcast_requires_a_reviewed_pin_and_a_strict_pre_resolution_write() {
    let f = Fixture::new();
    fs::write(&f.model, HINDCAST_APPROVAL).unwrap();
    fs::write(f.root.join("outcome.toml"), HINDCAST_OUTCOME).unwrap();
    let freeze = hindcast_freeze(&f);
    let action = format!(
        "approve_full@{}",
        field(&freeze.payload_json, "approval_digest")
    );
    let record = f.record(f.initial, "approval", &action);
    let cut = hindcast_time("2023-02-24T15:00:00Z");
    let resolved = hindcast_time("2025-11-20T12:00:00Z");
    f.refuses_without_append(&record, cut + 9, "FMINE-REF-108");
    let fake_pin = f.record(
        f.initial,
        "approval",
        &format!("approve_full@{}", "0".repeat(64)),
    );
    f.refuses_without_append(&fake_pin, cut + 10, "FMINE-REF-507");
    let unpinned = f.record(f.initial, "approval", "approve_full");
    f.refuses_without_append(&unpinned, cut + 10, "FMINE-REF-105");
    let before = head(&successful(execute_with_clock(
        &record,
        &f.root,
        &Clock(resolved - 11),
    )));
    let at = head(&successful(execute_with_clock(
        &f.record(before, "equal-bound", &action),
        &f.root,
        &Clock(resolved - 10),
    )));
    let after = head(&successful(execute_with_clock(
        &f.record(at, "after-bound", &action),
        &f.root,
        &Clock(resolved + 1),
    )));
    let bytes = fs::read(&f.journal).unwrap();
    successful(hindcast_recorded_score(
        &f,
        after,
        "approval",
        "outcome.toml",
    ));
    for id in ["equal-bound", "after-bound"] {
        let status = hindcast_recorded_score(&f, after, id, "outcome.toml");
        assert_eq!(status.refusal.unwrap().code, "FMINE-REF-108");
    }
    assert_eq!(fs::read(&f.journal).unwrap(), bytes);
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Fixture {
    root: PathBuf,
    journal: PathBuf,
    model: PathBuf,
    initial: Digest32,
}

impl Fixture {
    fn new() -> Self {
        let root = loop {
            let candidate = std::env::temp_dir().join(format!(
                "fmine-decision-journal-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&candidate) {
                Ok(()) => break candidate,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create synthetic decision fixture: {error}"),
            }
        };
        let journal = root.join("decisions.journal");
        let model = root.join("model.toml");
        fs::write(&model, MODEL).unwrap();
        let created = successful(execute_with_clock(
            &Command::Init {
                journal: journal.clone(),
                cell_id: "synthetic-decisions".into(),
                clock_skew_ns: 10,
            },
            &root,
            &Clock(100),
        ));
        assert!(created.payload_json.contains("\"n_decisions\":0"));
        Self {
            root,
            journal,
            model,
            initial: head(&created),
        }
    }

    fn record(&self, expected_head: Digest32, id: &str, action: &str) -> Command {
        Command::Record {
            journal: self.journal.clone(),
            expected_head,
            model: self.model.clone(),
            expected_card_sha256: None,
            decision_id: id.into(),
            choice: Choice::ActNow(action.into()),
            rationale: "Keep this explicit choice beside every compared alternative".into(),
            code_revision: REVISION.into(),
            forecasts: None,
        }
    }

    fn information(
        &self,
        expected_head: Digest32,
        id: &str,
        option_id: &str,
        policy: PolicySelection,
    ) -> Command {
        let mut command = self.record(expected_head, id, "unused");
        if let Command::Record { choice, .. } = &mut command {
            *choice = Choice::InformationOption {
                option_id: option_id.into(),
                policy,
            };
        }
        command
    }

    fn show(&self, pin: Option<Digest32>) -> Envelope {
        execute_with_clock(
            &Command::Show {
                journal: self.journal.clone(),
                head: pin,
            },
            &self.root,
            &NoClock,
        )
    }

    fn refuses_without_append(&self, command: &Command, time: i64, code: &str) {
        let before = fs::read(&self.journal).unwrap();
        let envelope = execute_with_clock(command, &self.root, &Clock(time));
        assert_ne!(envelope.exit_code, 0, "{envelope:?}");
        assert_eq!(
            envelope.refusal.as_ref().unwrap().code,
            code,
            "{envelope:?}"
        );
        assert_eq!(fs::read(&self.journal).unwrap(), before);
    }
}

fn operation_fields(f: &Fixture, pin: Digest32, sequence: usize) -> Vec<(String, String)> {
    let saved = Journal::open_read(&f.journal, Some(pin)).unwrap();
    let Entry::Operation(operation) = &saved.records()[sequence].entry else {
        panic!("operation")
    };
    parse_subset(operation)
        .unwrap()
        .top
        .into_iter()
        .map(|field| {
            let TomlValue::Str(value) = field.value else {
                panic!("string field")
            };
            (field.key, value)
        })
        .collect()
}

fn retained_policy(f: &Fixture, pin: Digest32, sequence: usize) -> String {
    let fields = operation_fields(f, pin, sequence);
    let policy = if let Some((_, value)) = fields.iter().find(|(key, _)| key == "policy_json") {
        value.clone()
    } else {
        let value = &fields
            .iter()
            .find(|(key, _)| key == "policy_hex")
            .unwrap()
            .1;
        let bytes: Vec<u8> = (0..value.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&value[index..index + 2], 16).unwrap())
            .collect();
        String::from_utf8(bytes).unwrap()
    };
    assert_eq!(
        fields
            .iter()
            .find(|(key, _)| key == "policy_sha256")
            .unwrap()
            .1,
        sha256(policy.as_bytes()).to_hex()
    );
    policy
}

#[test]
fn information_policy_and_exact_costs_survive_mixed_v1_v3_history_and_source_edits() {
    let f = Fixture::new();
    let first = successful(execute_with_clock(
        &f.record(f.initial, "earlier-action", "hold"),
        &f.root,
        &Clock(200),
    ));
    let first_head = head(&first);
    let old_fields = operation_fields(&f, first_head, 1);
    assert_eq!(
        old_fields[0],
        ("schema".into(), "fmine.decision-operation.v1".into())
    );
    assert_eq!(old_fields[2], ("action".into(), "hold".into()));
    fs::write(&f.model, INFORMATION).unwrap();
    let next = successful(execute_with_clock(
        &f.information(
            first_head,
            "buy-testwork",
            "met_test",
            PolicySelection::ExpectedValue,
        ),
        &f.root,
        &Clock(300),
    ));
    let pin = head(&next);
    assert_eq!(operation_fields(&f, pin, 1), old_fields);
    let policy = retained_policy(&f, pin, 2);
    for expected in [
        "\"nominal_mean\":\"131200000/1\"",
        "\"test_cost\":\"6000000/1\"",
        "\"delay_cost\":\"3800000/1\"",
        "\"total_cost\":\"9800000/1\"",
        "\"nominal_loss_probability\":\"49/100\"",
        "\"signal_id\":\"high\",\"probability\":\"57/100\",\"action_id\":\"build\"",
        "\"signal_id\":\"low\",\"probability\":\"43/100\",\"action_id\":\"hold\"",
        "\"option_claim_id\":",
        "\"card_claim_id\":",
    ] {
        assert!(policy.contains(expected), "missing {expected}: {policy}");
    }
    let before = successful(f.show(Some(pin)));
    assert!(
        before
            .payload_json
            .contains("\"schema\":\"fmine.decision-journal.v2\"")
    );
    assert!(before.payload_json.contains("\"selected_action\":\"hold\""));
    assert!(
        before
            .payload_json
            .contains("\"selected_information_option\":\"met_test\"")
    );
    assert!(before.payload_json.contains("\"n_decisions\":2"));
    assert!(before.rendered_markdown.as_ref().unwrap().contains(&policy));
    fs::write(&f.model, "the original source is no longer available").unwrap();
    let after = successful(f.show(Some(pin)));
    assert_eq!(before.payload_json, after.payload_json);
    assert_eq!(before.rendered_markdown, after.rendered_markdown);
}

#[test]
fn legacy_v2_policy_bytes_reopen_and_accept_compact_v3_choices() {
    let f = Fixture::new();
    let model = INFORMATION.replace(
        "label = \"Metallurgical testwork\"",
        r#"label = "Metallurgical \"testwork\" \\ comparison""#,
    );
    fs::write(&f.model, model).unwrap();
    let saved = successful(execute_with_clock(
        &f.information(
            f.initial,
            "legacy-testwork",
            "met_test",
            PolicySelection::ExpectedValue,
        ),
        &f.root,
        &Clock(200),
    ));
    let policy = retained_policy(&f, head(&saved), 1);
    let fields = operation_fields(&f, head(&saved), 1);
    let mut operation = String::new();
    for (key, value) in fields {
        let (key, value) = match key.as_str() {
            "schema" => (key, "fmine.decision-operation.v2".into()),
            "policy_json" => ("policy_hex".into(), hex(value.as_bytes())),
            "card_json" => ("card_hex".into(), hex(value.as_bytes())),
            _ => (key, value),
        };
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
        operation.push_str(&format!("{key} = \"{escaped}\"\n"));
    }
    assert!(operation.len() <= fmine_io::forecast::MAX_REQUEST_BYTES);
    let journal = Journal::open_read(&f.journal, Some(head(&saved))).unwrap();
    let mut records = journal.records().to_vec();
    drop(journal);
    records[1].entry = Entry::Operation(operation);
    let legacy_head = records[1].chain_head().unwrap();
    let legacy_bytes: Vec<_> = records.iter().flat_map(|r| r.to_line().unwrap()).collect();
    fs::write(&f.journal, &legacy_bytes).unwrap();
    successful(f.show(Some(legacy_head)));
    assert_eq!(retained_policy(&f, legacy_head, 1), policy);
    let legacy_fields = operation_fields(&f, legacy_head, 1);
    let appended = successful(execute_with_clock(
        &f.information(
            legacy_head,
            "compact-testwork",
            "met_test",
            PolicySelection::ExpectedValue,
        ),
        &f.root,
        &Clock(300),
    ));
    let pin = head(&appended);
    assert!(fs::read(&f.journal).unwrap().starts_with(&legacy_bytes));
    assert_eq!(operation_fields(&f, pin, 1), legacy_fields);
    assert_eq!(
        operation_fields(&f, pin, 2)[0],
        ("schema".into(), "fmine.decision-operation.v3".into())
    );
    assert_eq!(retained_policy(&f, pin, 2), policy);
    successful(f.show(Some(pin)));
}

#[test]
fn downside_optimized_selection_retains_its_distinct_policy_and_declared_screen() {
    let f = Fixture::new();
    fs::write(&f.model, CONSTRAINED).unwrap();
    let fixed = successful(execute_with_clock(
        &f.information(
            f.initial,
            "fixed",
            "testwork",
            PolicySelection::ExpectedValue,
        ),
        &f.root,
        &Clock(200),
    ));
    let fields = operation_fields(&f, head(&fixed), 1);
    assert_eq!(
        fields[0],
        ("schema".into(), "fmine.decision-operation.v3".into())
    );
    assert!(fields.iter().any(|(key, _)| key == "card_json"));
    assert!(fields.iter().any(|(key, _)| key == "policy_json"));
    assert!(!fields.iter().any(|(key, _)| key == "card_hex"));
    assert!(!fields.iter().any(|(key, _)| key == "policy_hex"));
    let fixed_policy = retained_policy(&f, head(&fixed), 1);
    assert!(fixed_policy.contains("\"nominal_mean\":\"34/1\""));
    assert!(
        fixed_policy
            .contains("\"signal_id\":\"medium\",\"probability\":\"19/100\",\"action_id\":\"act\"")
    );
    let optimized = successful(execute_with_clock(
        &f.information(
            head(&fixed),
            "constrained",
            "testwork",
            PolicySelection::DownsideOptimized,
        ),
        &f.root,
        &Clock(300),
    ));
    let policy = retained_policy(&f, head(&optimized), 2);
    for expected in [
        "\"policy_selection\":\"downside-optimized\"",
        "\"nominal_mean\":\"57/2\"",
        "\"total_cost\":\"1/1\"",
        "\"screen\":\"nominal\"",
        "\"nominal_breach_probability\":\"1/100\"",
        "\"screened_breach_probability\":\"1/100\"",
        "\"signal_id\":\"medium\",\"action_id\":\"hold\"",
        "\"signal_id\":\"strong\",\"action_id\":\"act\"",
    ] {
        assert!(policy.contains(expected), "missing {expected}: {policy}");
    }
    assert_ne!(policy, fixed_policy);
    successful(f.show(Some(head(&optimized))));
}

#[test]
fn expected_value_selection_keeps_posterior_ties_and_unreachable_signals() {
    let f = Fixture::new();
    let tied = INFORMATION
        .replace("300000000.0000", "0.0000")
        .replace("-200000000.0000", "0.0000");
    let tied = format!(
        "{tied}\n[[signal]]\noption = \"met_test\"\nid = \"unreachable\"\n\n[[likelihood]]\noption = \"met_test\"\nstate = \"high\"\nsignal = \"unreachable\"\nprobability = \"0/1\"\n\n[[likelihood]]\noption = \"met_test\"\nstate = \"low\"\nsignal = \"unreachable\"\nprobability = \"0/1\"\n"
    );
    fs::write(&f.model, tied).unwrap();
    let saved = successful(execute_with_clock(
        &f.information(
            f.initial,
            "tied-test",
            "met_test",
            PolicySelection::ExpectedValue,
        ),
        &f.root,
        &Clock(200),
    ));
    let policy = retained_policy(&f, head(&saved), 1);
    assert!(policy.contains("\"posterior_best_actions\":[\"build\",\"hold\"]"));
    assert!(policy.contains("\"nominal_mean\":\"-9800000/1\""));
    assert!(policy.contains("\"signal_id\":\"unreachable\",\"probability\":\"0/1\",\"action_id\":null,\"posterior_best_actions\":[]"));
}

#[test]
fn missing_options_unavailable_policies_and_corrupt_policy_artifacts_refuse() {
    let f = Fixture::new();
    let command = f.information(
        f.initial,
        "test",
        "met_test",
        PolicySelection::ExpectedValue,
    );
    f.refuses_without_append(&command, 200, "FMINE-REF-107");
    fs::write(&f.model, INFORMATION).unwrap();
    f.refuses_without_append(
        &f.information(
            f.initial,
            "missing",
            "unknown",
            PolicySelection::ExpectedValue,
        ),
        200,
        "FMINE-REF-107",
    );
    f.refuses_without_append(
        &f.information(
            f.initial,
            "unconfigured",
            "met_test",
            PolicySelection::DownsideOptimized,
        ),
        200,
        "FMINE-REF-107",
    );
    let no_feasible = CONSTRAINED
        .replace("floor = \"-10\"", "floor = \"0\"")
        .replace(
            "max_breach_probability = \"1/20\"",
            "max_breach_probability = \"0/1\"",
        );
    fs::write(&f.model, no_feasible).unwrap();
    f.refuses_without_append(
        &f.information(
            f.initial,
            "infeasible",
            "testwork",
            PolicySelection::DownsideOptimized,
        ),
        200,
        "FMINE-REF-107",
    );
    fs::write(&f.model, INFORMATION).unwrap();
    let saved = successful(execute_with_clock(&command, &f.root, &Clock(200)));
    let journal = Journal::open_read(&f.journal, Some(head(&saved))).unwrap();
    let mut records = journal.records().to_vec();
    drop(journal);
    let Entry::Operation(operation) = &mut records[1].entry else {
        panic!("operation")
    };
    let parsed = parse_subset(operation).unwrap();
    let TomlValue::Str(old) = &parsed.top_get("policy_sha256").unwrap().value else {
        panic!("digest")
    };
    *operation = operation.replace(old, &"a".repeat(64));
    let path = f.root.join("corrupt-policy.journal");
    let bytes: Vec<_> = records.iter().flat_map(|r| r.to_line().unwrap()).collect();
    fs::write(&path, bytes).unwrap();
    let result = execute_with_clock(
        &Command::Show {
            journal: path,
            head: Some(records[1].chain_head().unwrap()),
        },
        &f.root,
        &NoClock,
    );
    assert_eq!(result.refusal.unwrap().code, "FMINE-REF-505");
}

#[test]
fn exact_model_and_card_survive_source_changes_and_choices_append() {
    let f = Fixture::new();
    let comparison = successful(execute_command(
        &CliCommand::DecideCard {
            model: f.model.clone(),
        },
        &f.root,
    ));
    let expected_card = comparison
        .payload_json
        .split_once(",\"card\":")
        .unwrap()
        .1
        .strip_suffix('}')
        .unwrap()
        .to_owned();
    let expected_digest = sha256(expected_card.as_bytes());
    assert_eq!(
        field(&comparison.payload_json, "card_sha256"),
        expected_digest.to_hex()
    );
    let mut command = f.record(f.initial, "choice-one", "smaller");
    let Command::Record {
        expected_card_sha256,
        ..
    } = &mut command
    else {
        panic!("expected a journal record command");
    };
    *expected_card_sha256 = Some(expected_digest);
    let first = successful(execute_with_clock(&command, &f.root, &Clock(200)));
    let first_head = head(&first);
    assert!(
        first
            .payload_json
            .contains("\"time_bounds_ns\":[\"190\",\"210\"]")
    );
    assert!(
        first
            .payload_json
            .contains("\"selected_action\":\"smaller\"")
    );
    assert!(
        first
            .payload_json
            .contains(&sha256(expected_card.as_bytes()).to_hex())
    );
    let saved = Journal::open_read(&f.journal, Some(first_head)).unwrap();
    let Entry::Operation(operation) = &saved.records()[1].entry else {
        panic!("operation")
    };
    let parsed = parse_subset(operation).unwrap();
    assert_eq!(
        parsed.top_get("model_hex").unwrap().value,
        TomlValue::Str(hex(MODEL.as_bytes()))
    );
    assert_eq!(
        parsed.top_get("card_hex").unwrap().value,
        TomlValue::Str(hex(expected_card.as_bytes()))
    );
    assert_eq!(
        parsed.top_get("claim_id").unwrap().value,
        TomlValue::Str(field(&expected_card, "id").into())
    );
    drop(saved);
    let before = successful(f.show(Some(first_head)));
    fs::write(&f.model, "This is no longer a decision model").unwrap();
    let after = successful(f.show(Some(first_head)));
    assert_eq!(before.payload_json, after.payload_json);
    assert_eq!(before.rendered_markdown, after.rendered_markdown);
    assert!(after.payload_json.contains("\"final_head_pinned\":true"));
    fs::write(&f.model, MODEL).unwrap();
    let second = successful(execute_with_clock(
        &f.record(first_head, "choice-two", "hold"),
        &f.root,
        &Clock(300),
    ));
    let final_report = successful(f.show(Some(head(&second))));
    assert!(final_report.payload_json.contains("\"n_decisions\":2"));
    assert!(
        final_report
            .payload_json
            .contains("\"selected_action\":\"smaller\"")
    );
    assert!(
        final_report
            .payload_json
            .contains("\"selected_action\":\"hold\"")
    );
    assert!(
        final_report
            .no_claim
            .unwrap()
            .contains("not a new evaluation")
    );
}

#[test]
fn stale_heads_duplicate_ids_and_invalid_choices_never_append() {
    let f = Fixture::new();
    let first = successful(execute_with_clock(
        &f.record(f.initial, "choice-one", "build"),
        &f.root,
        &Clock(200),
    ));
    let pin = head(&first);
    f.refuses_without_append(
        &f.record(f.initial, "choice-two", "hold"),
        300,
        "FMINE-REF-502",
    );
    f.refuses_without_append(&f.record(pin, "choice-one", "hold"), 300, "FMINE-REF-507");
    f.refuses_without_append(
        &f.record(pin, "choice-two", "unknown"),
        300,
        "FMINE-REF-107",
    );
    let mut bad_reason = f.record(pin, "choice-two", "build");
    if let Command::Record { rationale, .. } = &mut bad_reason {
        *rationale = " ".into();
    }
    f.refuses_without_append(&bad_reason, 300, "FMINE-REF-107");
    let mut bad_revision = f.record(pin, "choice-two", "build");
    if let Command::Record { code_revision, .. } = &mut bad_revision {
        *code_revision = "main".into();
    }
    f.refuses_without_append(&bad_revision, 300, "FMINE-REF-107");
    f.refuses_without_append(&f.record(pin, "choice-two", "hold"), 199, "FMINE-REF-502");
    successful(f.show(Some(pin)));
}

#[test]
fn oversized_or_invalid_models_refuse_before_append() {
    let f = Fixture::new();
    let command = f.record(f.initial, "choice", "build");
    fs::write(&f.model, format!("{MODEL}\n# {}\n", "x".repeat(40_000))).unwrap();
    f.refuses_without_append(&command, 200, "FMINE-REF-107");
    fs::write(&f.model, "not a model").unwrap();
    let before = fs::read(&f.journal).unwrap();
    assert_ne!(
        execute_with_clock(&command, &f.root, &Clock(200)).exit_code,
        0
    );
    assert_eq!(fs::read(&f.journal).unwrap(), before);
}

#[test]
fn retained_content_digest_corruption_and_truncated_prefixes_refuse() {
    let f = Fixture::new();
    let first = successful(execute_with_clock(
        &f.record(f.initial, "choice", "build"),
        &f.root,
        &Clock(200),
    ));
    let pin = head(&first);
    let saved = Journal::open_read(&f.journal, Some(pin)).unwrap();
    let records = saved.records().to_vec();
    drop(saved);

    let prefix = f.root.join("prefix.journal");
    fs::write(&prefix, records[0].to_line().unwrap()).unwrap();
    let check = |path: &Path, head| {
        execute_with_clock(
            &Command::Show {
                journal: path.into(),
                head,
            },
            &f.root,
            &NoClock,
        )
    };
    assert_ne!(check(&prefix, Some(pin)).exit_code, 0);
    let unpinned = successful(check(&prefix, None));
    assert!(!unpinned.warnings.is_empty());

    let broken = f.root.join("truncated.journal");
    let bytes = fs::read(&f.journal).unwrap();
    fs::write(&broken, &bytes[..bytes.len() - 1]).unwrap();
    assert_ne!(check(&broken, None).exit_code, 0);

    let changed = f.root.join("changed.journal");
    let mut last = records[1].clone();
    let Entry::Operation(operation) = &mut last.entry else {
        panic!("operation")
    };
    let parsed = parse_subset(operation).unwrap();
    let TomlValue::Str(old_digest) = &parsed.top_get("card_sha256").unwrap().value else {
        panic!("digest")
    };
    *operation = operation.replace(old_digest, &"a".repeat(64));
    let mut bytes = records[0].to_line().unwrap();
    bytes.extend(last.to_line().unwrap());
    fs::write(&changed, bytes).unwrap();
    let refusal = check(&changed, Some(last.chain_head().unwrap()));
    assert_eq!(refusal.refusal.unwrap().code, "FMINE-REF-505");
}

#[test]
fn another_journal_protocol_and_existing_init_path_are_refused() {
    let f = Fixture::new();
    let other = f.root.join("forecasts.journal");
    let journal = Journal::create(&other, "forecast-cell", 10, &Clock(100)).unwrap();
    let pin = journal.head();
    drop(journal);
    let result = execute_with_clock(
        &Command::Show {
            journal: other,
            head: Some(pin),
        },
        &f.root,
        &NoClock,
    );
    assert_eq!(result.refusal.unwrap().code, "FMINE-REF-505");
    f.refuses_without_append(
        &Command::Init {
            journal: f.journal.clone(),
            cell_id: "replacement".into(),
            clock_skew_ns: 0,
        },
        200,
        "FMINE-REF-506",
    );
}

#[test]
fn independently_retained_head_rejects_a_self_consistently_rewritten_card() {
    let f = Fixture::new();
    let first = successful(execute_with_clock(
        &f.record(f.initial, "choice", "build"),
        &f.root,
        &Clock(200),
    ));
    let pin = head(&first);
    // Rebuild a complete alternative history through the real writer, so every Claim, card,
    // content and journal hash is valid. It is nevertheless not the independently pinned history.
    let replacement = Fixture::new();
    assert_eq!(replacement.initial, f.initial);
    let altered = MODEL.replace("Which invented", "Changed invented");
    assert_ne!(altered, MODEL);
    fs::write(&replacement.model, altered).unwrap();
    let rebuilt = successful(execute_with_clock(
        &replacement.record(replacement.initial, "choice", "build"),
        &replacement.root,
        &Clock(200),
    ));
    assert_ne!(head(&rebuilt), pin);
    let forged = f.root.join("rewritten.journal");
    fs::write(&forged, fs::read(&replacement.journal).unwrap()).unwrap();
    let check = |head| {
        execute_with_clock(
            &Command::Show {
                journal: forged.clone(),
                head,
            },
            &f.root,
            &NoClock,
        )
    };
    let refused = check(Some(pin));
    assert_eq!(refused.refusal.unwrap().code, "FMINE-REF-502");
    let unpinned = successful(check(None));
    assert!(
        unpinned
            .warnings
            .iter()
            .any(|w| w.contains("whole-history rewriting"))
    );
    assert!(
        unpinned
            .no_claim
            .unwrap()
            .contains("not independent evaluation provenance")
    );
}

#[test]
fn cli_requires_explicit_mutation_policy_and_registers_all_operations() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let parse = |words: &[&str]| {
        parse_args(
            &words.iter().map(|s| (*s).to_string()).collect::<Vec<_>>(),
            &root,
        )
    };
    let (command, format, _) = parse(&[
        "decide",
        "journal",
        "show",
        "--journal",
        "history",
        "--format",
        "markdown",
    ])
    .unwrap();
    assert!(matches!(
        command,
        CliCommand::DecisionJournal(Command::Show { head: None, .. })
    ));
    assert_eq!(format, OutputFormat::Markdown);
    assert!(
        parse(&[
            "decide",
            "journal",
            "init",
            "--journal",
            "history",
            "--cell",
            "test"
        ])
        .is_err()
    );
    assert!(
        parse(&[
            "decide",
            "journal",
            "show",
            "--journal",
            "history",
            "--reason",
            "unused"
        ])
        .is_err()
    );
    assert!(
        parse(&[
            "decide",
            "journal",
            "record",
            "--journal",
            "history",
            "--expected-head",
            &"0".repeat(64),
            "--model",
            "model.toml",
            "--decision",
            "decision",
            "--reason",
            "why",
            "--code-revision",
            REVISION,
            "--trust-host-clock"
        ])
        .is_err()
    );
    let initial = "0".repeat(64);
    let base = vec![
        "decide",
        "journal",
        "record",
        "--journal",
        "history",
        "--expected-head",
        &initial,
        "--model",
        "model.toml",
        "--decision",
        "decision",
        "--reason",
        "buy the declared information policy",
        "--code-revision",
        REVISION,
        "--trust-host-clock",
    ];
    let mut information = base.clone();
    information.extend([
        "--information-option",
        "met_test",
        "--policy",
        "expected-value",
    ]);
    let (parsed, _, _) = parse(&information).unwrap();
    assert!(matches!(
        parsed,
        CliCommand::DecisionJournal(Command::Record {
            choice: Choice::InformationOption {
                policy: PolicySelection::ExpectedValue,
                ..
            },
            ..
        })
    ));
    for choices in [
        vec![
            "--action",
            "build",
            "--information-option",
            "met_test",
            "--policy",
            "expected-value",
        ],
        vec!["--information-option", "met_test"],
        vec![
            "--information-option",
            "met_test",
            "--policy",
            "choose-for-me",
        ],
        vec!["--action", "build", "--policy", "expected-value"],
    ] {
        let mut args = base.clone();
        args.extend(choices);
        assert!(parse(&args).is_err());
    }
    let registry = include_str!("../../../registries/verbs.toml");
    let docs = successful(execute_command(&CliCommand::RobotDocs, &root));
    for verb in [
        "decide journal init",
        "decide journal record",
        "decide journal show",
        "decide journal assess",
    ] {
        assert!(registry.contains(&format!("path = \"{verb}\"")));
        assert!(docs.payload_json.contains(verb));
    }
}

fn json_field<'a>(value: &'a Json, keys: &[&str]) -> &'a Json {
    keys.iter().fold(value, |value, key| {
        value
            .get(key)
            .unwrap_or_else(|| panic!("missing {key}: {value:?}"))
    })
}

fn copy_investment_sources(root: &Path, investment: &str) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let input = fs::read_to_string(repo.join(investment)).unwrap();
    let doc = parse_subset(&input).unwrap();
    // Reuse only the fixture's explicitly declared relative dependencies.
    let copy = |name: &str| {
        let dest = root.join(name);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::copy(repo.join(name), dest).unwrap();
    };
    copy(investment);
    for row in doc.rows_of("bundle") {
        for field in &row.fields {
            if matches!(
                field.key.as_str(),
                "input" | "grinding" | "recovery" | "terms"
            ) && let TomlValue::Str(name) = &field.value
            {
                copy(name);
            }
        }
    }
}

#[test]
fn source_portfolio_journal_binds_the_review_and_reopens_after_leaf_edits() {
    let f = Fixture::new();
    let investment = "tests/decisions/production_investment.toml";
    copy_investment_sources(&f.root, investment);
    fs::write(&f.model, INVESTMENT_PORTFOLIO).unwrap();
    let run = |args: &[&str]| {
        let output = Process::new(binary())
            .args(args)
            .args(["--workspace", f.root.to_str().unwrap(), "--json"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        parse_json(&output.stdout).unwrap()
    };
    let model = f.model.to_str().unwrap();
    let journal = f.journal.to_str().unwrap();
    let reviewed = run(&["decide", "program", model]);
    let payload = json_field(&reviewed, &["payload"]);
    let digest = json_field(payload, &["digest"]).as_str().unwrap();
    let actions = json_field(payload, &["journal_actions"])
        .as_array()
        .unwrap();
    let ids: Vec<_> = actions
        .iter()
        .map(|row| json_field(row, &["bundle_id"]).as_str().unwrap())
        .collect();
    assert_eq!(ids, ["bundle_00", "bundle_01", "bundle_02"]);
    let action = json_field(&actions[1], &["id"]).as_str().unwrap();
    assert_eq!(action, format!("bundle_01@{digest}"));
    let program = json_field(payload, &["program"]);
    let summary = json_field(program, &["summary"]);
    assert_eq!(
        json_field(summary, &["feasible_winners"])
            .as_array()
            .unwrap()[0]
            .as_str(),
        Some("bundle_02")
    );
    f.refuses_without_append(
        &f.record(f.initial, "impossible", &format!("bundle_03@{digest}")),
        200,
        "FMINE-REF-105",
    );

    // The same bundle is risk-rejected after imposing the explicit zero tail-loss cap.
    fs::write(
        &f.model,
        INVESTMENT_PORTFOLIO.replace(
            "tail_mass = \"1/2\"",
            "tail_mass = \"1/2\"\nmax_tail_loss = \"0\"",
        ),
    )
    .unwrap();
    let screened = run(&["decide", "program", model]);
    let new_digest = json_field(&screened, &["payload", "digest"])
        .as_str()
        .unwrap();
    let admitted = json_field(&screened, &["payload", "journal_actions"])
        .as_array()
        .unwrap();
    assert_eq!(admitted.len(), 2);
    assert!(
        !admitted
            .iter()
            .any(|row| json_field(row, &["bundle_id"]).as_str() == Some("bundle_01"))
    );
    f.refuses_without_append(
        &f.record(
            f.initial,
            "risk-rejected",
            &format!("bundle_01@{new_digest}"),
        ),
        200,
        "FMINE-REF-105",
    );
    fs::write(&f.model, INVESTMENT_PORTFOLIO).unwrap();

    let leaf = f.root.join("tests/decisions/production_valuation.toml");
    let original = fs::read_to_string(&leaf).unwrap();
    fs::write(
        &leaf,
        format!("{original}\n# reviewed leaf bytes changed\n"),
    )
    .unwrap();
    f.refuses_without_append(
        &f.record(f.initial, "stale-leaf", action),
        200,
        "FMINE-REF-505",
    );
    fs::write(&leaf, original).unwrap();
    let recorded = run(&[
        "decide",
        "journal",
        "record",
        "--journal",
        journal,
        "--expected-head",
        &f.initial.to_hex(),
        "--model",
        model,
        "--decision",
        "portfolio-review",
        "--action",
        action,
        "--reason",
        "Retain the higher-power option with its explicit tail exposure",
        "--code-revision",
        REVISION,
        "--trust-host-clock",
    ]);
    let pin = json_field(&recorded, &["payload", "head"])
        .as_str()
        .unwrap();

    fs::write(leaf, "no source receipt can be recomputed from this\n").unwrap();
    let shown = run(&[
        "decide",
        "journal",
        "show",
        "--journal",
        journal,
        "--head",
        pin,
    ]);
    assert_eq!(
        json_field(&shown, &["payload", "final_head_pinned"]).as_bool(),
        Some(true)
    );
    let decisions = json_field(&shown, &["payload", "decisions"])
        .as_array()
        .unwrap();
    assert_eq!(decisions.len(), 1);
    let snapshot = json_field(&decisions[0], &["snapshot"]);
    assert_eq!(
        json_field(snapshot, &["selected_action"]).as_str(),
        Some(action)
    );
    assert_eq!(
        json_field(snapshot, &["model", "content"]).as_str(),
        Some(INVESTMENT_PORTFOLIO)
    );
    assert_eq!(
        json_field(snapshot, &["claim_id"]),
        json_field(program, &["claim", "id"])
    );
    let artifact_bytes = json_field(snapshot, &["artifact", "content"])
        .as_str()
        .unwrap();
    assert_eq!(
        json_field(snapshot, &["artifact", "sha256"]).as_str(),
        Some(sha256(artifact_bytes.as_bytes()).to_hex().as_str())
    );
    let artifact = parse_json(artifact_bytes.as_bytes()).unwrap();
    assert_eq!(
        json_field(&artifact, &["selected_bundle"]).as_str(),
        Some("bundle_01")
    );
    assert_eq!(
        json_field(&artifact, &["comparison_digest"]).as_str(),
        Some(digest)
    );
    assert_eq!(
        json_field(&artifact, &["program_digest"]),
        json_field(program, &["digest"])
    );
    assert_eq!(json_field(&artifact, &["summary"]), summary);
    assert_eq!(
        json_field(&artifact, &["candidate_sources"]),
        json_field(payload, &["candidate_sources"])
    );
    let receipts = json_field(&artifact, &["source_receipt_digests"])
        .as_array()
        .unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(
        json_field(&receipts[0], &["investment_manifest"]).as_str(),
        Some(investment)
    );
    assert!(artifact_bytes.len() < 65_536);
}

#[test]
fn kpi_portfolio_journal_pins_the_full_comparison_and_admits_only_feasible_bundles() {
    let f = Fixture::new();
    fs::write(&f.model, KPI_PORTFOLIO).unwrap();
    let run = |args: &[&str]| {
        let output = Process::new(binary())
            .args(args)
            .args(["--workspace", f.root.to_str().unwrap(), "--json"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let model = f.model.to_str().unwrap();
    let journal = f.journal.to_str().unwrap();
    let preview_bytes = run(&["decide", "program", model]);
    let preview = parse_json(preview_bytes.as_bytes()).unwrap();
    let program = json_field(&preview, &["payload", "program"]);
    let digest = json_field(program, &["digest"]).as_str().unwrap();
    let actions = json_field(&preview, &["payload", "journal_actions"])
        .as_array()
        .unwrap();
    assert_eq!(actions.len(), 2);
    let hold = json_field(&actions[0], &["id"]).as_str().unwrap();
    let efficient = json_field(&actions[1], &["id"]).as_str().unwrap();
    assert_eq!(hold, format!("bundle_00@{digest}"));
    assert_eq!(efficient, format!("bundle_01@{digest}"));
    assert!(
        json_field(&actions[0], &["candidates"])
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        json_field(&actions[1], &["candidates"]).as_array().unwrap()[0].as_str(),
        Some("efficient")
    );
    assert_eq!(
        json_field(program, &["summary", "opportunity_cost"]).as_str(),
        Some("20/1")
    );
    for invalid in [format!("bundle_02@{digest}"), format!("bundle_03@{digest}")] {
        f.refuses_without_append(
            &f.record(f.initial, "ineligible-kpi", &invalid),
            200,
            "FMINE-REF-105",
        );
    }

    // A cap below every bundle's KPI value excludes hold cash as well.
    fs::write(
        &f.model,
        KPI_PORTFOLIO.replace("limit = \"3/2\"", "limit = \"1/2\""),
    )
    .unwrap();
    let empty = parse_json(run(&["decide", "program", model]).as_bytes()).unwrap();
    assert!(
        json_field(&empty, &["payload", "journal_actions"])
            .as_array()
            .unwrap()
            .is_empty()
    );
    let empty_digest = json_field(&empty, &["payload", "program", "digest"])
        .as_str()
        .unwrap();
    f.refuses_without_append(
        &f.record(f.initial, "empty-kpi", &format!("bundle_00@{empty_digest}")),
        200,
        "FMINE-REF-105",
    );
    fs::write(&f.model, KPI_PORTFOLIO).unwrap();

    let mut pin = f.initial.to_hex();
    for (action, decision, reason) in [
        (
            hold,
            "hold-cash",
            "Keep cash available under the reviewed constraints",
        ),
        (
            efficient,
            "efficient-program",
            "Select the efficient program under the reviewed AISC cap",
        ),
    ] {
        let record = run(&[
            "decide",
            "journal",
            "record",
            "--journal",
            journal,
            "--expected-head",
            &pin,
            "--model",
            model,
            "--decision",
            decision,
            "--action",
            action,
            "--reason",
            reason,
            "--code-revision",
            REVISION,
            "--trust-host-clock",
        ]);
        let record = parse_json(record.as_bytes()).unwrap();
        pin = json_field(&record, &["payload", "head"])
            .as_str()
            .unwrap()
            .to_owned();
    }
    let revised = KPI_PORTFOLIO.replace("limit = \"3/2\"", "limit = \"2/1\"");
    fs::write(&f.model, revised).unwrap();
    let revised = parse_json(run(&["decide", "program", model]).as_bytes()).unwrap();
    assert!(
        json_field(&revised, &["payload", "journal_actions"])
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { json_field(row, &["bundle_id"]).as_str() == Some("bundle_02") })
    );
    let pinned = Digest32(fmine_calib::record::parse_hex32(&pin).unwrap());
    f.refuses_without_append(
        &f.record(pinned, "stale-kpi", efficient),
        200,
        "FMINE-REF-505",
    );

    fs::write(&f.model, "the live KPI worksheet has been replaced\n").unwrap();
    let shown = parse_json(
        run(&[
            "decide",
            "journal",
            "show",
            "--journal",
            journal,
            "--head",
            &pin,
        ])
        .as_bytes(),
    )
    .unwrap();
    assert_eq!(
        json_field(&shown, &["payload", "final_head_pinned"]).as_bool(),
        Some(true)
    );
    let decisions = json_field(&shown, &["payload", "decisions"])
        .as_array()
        .unwrap();
    assert_eq!(decisions.len(), 2);
    for (row, action) in decisions.iter().zip([hold, efficient]) {
        let snapshot = json_field(row, &["snapshot"]);
        assert_eq!(
            json_field(snapshot, &["selected_action"]).as_str(),
            Some(action)
        );
        assert_eq!(
            json_field(snapshot, &["model", "content"]).as_str(),
            Some(KPI_PORTFOLIO)
        );
        assert_eq!(
            json_field(snapshot, &["claim_id"]),
            json_field(program, &["claim", "id"])
        );
        assert_eq!(
            json_field(snapshot, &["artifact", "content"]).as_str(),
            Some(preview_bytes.trim_end())
        );
    }
}

#[test]
fn common_deck_journal_preserves_rank_reversal_and_refuses_revised_sources() {
    let f = Fixture::new();
    let investment = "tests/decisions/sponsor_power_investment.toml";
    copy_investment_sources(&f.root, investment);
    let deck = include_str!("../../../tests/capital/executive_deck.toml").replace("2030-", "2024-");
    fs::write(&f.model, &deck).unwrap();
    let run = |args: &[&str]| {
        let result = Process::new(binary())
            .args(args)
            .args(["--workspace", f.root.to_str().unwrap(), "--json"])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        String::from_utf8(result.stdout).unwrap()
    };
    let model = f.model.to_str().unwrap();
    let journal = f.journal.to_str().unwrap();
    let preview_bytes = run(&["decide", "program", model]);
    let preview = parse_json(preview_bytes.as_bytes()).unwrap();
    let payload = json_field(&preview, &["payload"]);
    let comparison = json_field(payload, &["price_deck"]);
    let digest = json_field(comparison, &["digest"]).as_str().unwrap();
    assert_eq!(
        json_field(comparison, &["common_first_minus_second_usd"]).as_str(),
        Some("4538/5")
    );
    assert_eq!(
        json_field(comparison, &["submitted_first_minus_second_usd"]).as_str(),
        Some("-23326/5")
    );
    let actions = json_field(payload, &["journal_actions"])
        .as_array()
        .unwrap();
    assert_eq!(actions.len(), 3);
    for (entry, id) in actions
        .iter()
        .zip(["first-candidate", "second-candidate", "hold-cash"])
    {
        assert_eq!(
            json_field(entry, &["id"]).as_str(),
            Some(format!("{id}@{digest}").as_str())
        );
    }
    let action = json_field(&actions[1], &["id"]).as_str().unwrap();
    for invalid in ["second-candidate".into(), format!("unlisted@{digest}")] {
        f.refuses_without_append(
            &f.record(f.initial, "unlisted", &invalid),
            200,
            "FMINE-REF-105",
        );
    }

    let result = run(&[
        "decide",
        "journal",
        "record",
        "--journal",
        journal,
        "--expected-head",
        &f.initial.to_hex(),
        "--model",
        model,
        "--decision",
        "higher-power",
        "--action",
        action,
        "--reason",
        "Preserve the higher-power option under the reviewed assumptions",
        "--code-revision",
        REVISION,
        "--trust-host-clock",
    ]);
    let result = parse_json(result.as_bytes()).unwrap();
    let pin = json_field(&result, &["payload", "head"]).as_str().unwrap();
    let pin_digest = Digest32(fmine_calib::record::parse_hex32(pin).unwrap());
    let decisions = json_field(&result, &["payload", "decisions"])
        .as_array()
        .unwrap();
    let snapshot = json_field(&decisions[0], &["snapshot"]);
    assert_eq!(
        json_field(snapshot, &["selected_action"]).as_str(),
        Some(action)
    );
    assert_eq!(
        json_field(snapshot, &["model", "content"]).as_str(),
        Some(deck.as_str())
    );
    let evidence = json_field(snapshot, &["artifact", "content"])
        .as_str()
        .unwrap();
    assert!(evidence.len() < 65_536 && preview_bytes.len() > 65_536);
    let saved = parse_json(evidence.as_bytes()).unwrap();
    let saved = json_field(&saved, &["payload", "price_deck"]);
    assert!(saved.get("source_calculations").is_none());
    for field in [
        "digest",
        "candidates",
        "common_winners",
        "submitted_winners",
        "project_order_reversed",
    ] {
        assert_eq!(
            json_field(saved, &[field]),
            json_field(comparison, &[field])
        );
    }
    let receipts = json_field(saved, &["source_receipts"]).as_array().unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(
        json_field(&receipts[0], &["investment"]).as_str(),
        Some(investment)
    );
    let (_, source_bytes) = preview_bytes
        .split_once(&format!(
            r#","source_calculations":[{{"investment":"{investment}","submitted":"#
        ))
        .unwrap();
    let (submitted, common) = source_bytes.split_once(r#","common_deck":"#).unwrap();
    let (common, _) = common.rsplit_once(r#"}],"digest":"#).unwrap();
    for (field, bytes) in [
        ("submitted_sha256", submitted),
        ("common_deck_sha256", common),
    ] {
        assert_eq!(
            json_field(&receipts[0], &[field]).as_str(),
            Some(sha256(bytes.as_bytes()).to_hex().as_str())
        );
    }

    fs::write(&f.model, deck.replacen("50000", "51000", 1)).unwrap();
    f.refuses_without_append(
        &f.record(pin_digest, "revised-price", action),
        200,
        "FMINE-REF-505",
    );
    fs::write(&f.model, &deck).unwrap();
    let leaf = f.root.join("tests/decisions/sponsor_power_terms.toml");
    let terms = fs::read_to_string(&leaf).unwrap();
    fs::write(&leaf, terms.replace("65000", "66000")).unwrap();
    f.refuses_without_append(
        &f.record(pin_digest, "revised-source", action),
        200,
        "FMINE-REF-505",
    );
    fs::write(&leaf, "invalid replacement").unwrap();

    let replay = run(&[
        "decide",
        "journal",
        "show",
        "--journal",
        journal,
        "--head",
        pin,
    ]);
    let replay = parse_json(replay.as_bytes()).unwrap();
    assert_eq!(
        json_field(&replay, &["payload", "decisions"]).as_array(),
        Some(decisions)
    );
}

#[test]
fn procurement_choice_pins_the_complete_comparison_and_survives_revised_terms() {
    assert_procurement_choice_replays(
        PURCHASE.replace("2030-", "2024-"),
        "hold-slot",
        &["order-now", "hold-slot", "let-lapse"],
        "Hold the delivery slot through engineering review and preserve the substation budget",
        "fee_usd = \"250000\"",
        "fee_usd = \"550000\"",
    );
}

#[test]
fn procurement_deferral_replays_the_original_supplier_guarantee() {
    let submitted = PURCHASE.replace("2030-", "2024-").replace(
        "expires = \"2024-03-08\"",
        "expires = \"2024-03-22\"\npreserves_slot_through_expiry = \"yes\"",
    );
    assert_procurement_choice_replays(
        submitted,
        "defer-order",
        &["order-now", "defer-order", "hold-slot", "let-lapse"],
        "Wait for engineering because the supplier guarantees the price and delivery",
        "preserves_slot_through_expiry = \"yes\"",
        "preserves_slot_through_expiry = \"no\"",
    );
}

fn assert_procurement_choice_replays(
    submitted: String,
    action: &str,
    expected_ids: &[&str],
    reason: &str,
    prior_term: &str,
    changed_term: &str,
) {
    let f = Fixture::new();
    let older = successful(execute_with_clock(
        &f.record(f.initial, "earlier-action", "hold"),
        &f.root,
        &Clock(200),
    ));
    let prior = head(&older);
    let old_bytes = operation_fields(&f, prior, 1);
    fs::write(&f.model, &submitted).unwrap();
    let run = |args: &[&str]| {
        let result = Process::new(binary())
            .args(args)
            .args(["--workspace", f.root.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        String::from_utf8(result.stdout).unwrap()
    };
    let model = f.model.to_str().unwrap();
    let ledger = f.journal.to_str().unwrap();
    let card = run(&["decide", "program", model, "--json"]);
    let original = parse_json(card.as_bytes()).unwrap();
    let eligible = json_field(&original, &["payload", "journal_actions"])
        .as_array()
        .unwrap();
    let ids: Vec<_> = eligible
        .iter()
        .map(|row| row.get("id").unwrap().as_str().unwrap())
        .collect();
    assert_eq!(ids, expected_ids);

    let recorded = run(&[
        "decide",
        "journal",
        "record",
        "--journal",
        ledger,
        "--expected-head",
        &prior.to_hex(),
        "--model",
        model,
        "--decision",
        "drive-delivery",
        "--action",
        action,
        "--reason",
        reason,
        "--code-revision",
        REVISION,
        "--trust-host-clock",
        "--json",
    ]);
    let result = parse_json(recorded.as_bytes()).unwrap();
    let decisions = json_field(&result, &["payload", "decisions"])
        .as_array()
        .unwrap();
    let choice = json_field(&decisions[1], &["snapshot"]);
    assert_eq!(
        json_field(choice, &["selected_action"]).as_str(),
        Some(action)
    );
    assert_eq!(json_field(choice, &["rationale"]).as_str(), Some(reason));
    assert_eq!(
        json_field(choice, &["model", "content"]).as_str(),
        Some(submitted.as_str())
    );
    let saved = json_field(choice, &["artifact", "content"])
        .as_str()
        .unwrap();
    assert_eq!(saved, card.trim_end());
    assert_eq!(parse_json(saved.as_bytes()).unwrap(), original);
    assert_eq!(
        json_field(choice, &["artifact", "sha256"]).as_str(),
        Some(sha256(saved.as_bytes()).to_hex().as_str())
    );
    let pin = json_field(&result, &["payload", "head"]).as_str().unwrap();
    let pin_digest = Digest32(fmine_calib::record::parse_hex32(pin).unwrap());
    assert_eq!(operation_fields(&f, pin_digest, 1), old_bytes);

    fs::write(&f.model, submitted.replace(prior_term, changed_term)).unwrap();
    assert_ne!(run(&["decide", "program", model, "--json"]), card);
    let show = run(&[
        "decide",
        "journal",
        "show",
        "--journal",
        ledger,
        "--head",
        pin,
        "--json",
    ]);
    let replay = parse_json(show.as_bytes()).unwrap();
    assert_eq!(
        json_field(&replay, &["payload", "decisions"]),
        json_field(&result, &["payload", "decisions"])
    );
}

#[test]
fn procurement_record_refuses_unavailable_choices_and_future_dates_before_append() {
    let f = Fixture::new();
    fs::write(&f.model, PURCHASE).unwrap();
    let day = fmine_time::CivilDate::new(2030, 3, 8)
        .unwrap()
        .to_epoch_days();
    let first_possible = day * 86_400_000_000_000;
    let hold = f.record(f.initial, "reserve-drive", "hold-slot");
    // Header skew is ±10 ns. Even if the observed time is on March 8,
    // an earliest bound on March 7 cannot support a March 8 worksheet.
    f.refuses_without_append(&hold, first_possible + 9, "FMINE-REF-107");
    f.refuses_without_append(
        &f.record(f.initial, "unknown", "approve"),
        first_possible + 10,
        "FMINE-REF-105",
    );
    f.refuses_without_append(
        &f.record(f.initial, "undeclared-reservation", "defer-order"),
        first_possible + 10,
        "FMINE-REF-105",
    );
    fs::write(
        &f.model,
        PURCHASE.replace("known_on = \"2030-03-07\"", "known_on = \"2030-03-09\""),
    )
    .unwrap();
    f.refuses_without_append(&hold, first_possible + 10, "FMINE-REF-105");
    fs::write(
        &f.model,
        include_str!("../../../tests/capital/executive_care.toml"),
    )
    .unwrap();
    f.refuses_without_append(&hold, first_possible + 10, "FMINE-REF-105");
    let expired = PURCHASE
        .replace("expires = \"2030-03-08\"", "expires = \"2030-03-07\"")
        .replace("accept_by = \"2030-03-08\"", "accept_by = \"2030-03-07\"");
    fs::write(&f.model, expired).unwrap();
    for unavailable in ["hold-slot", "order-now"] {
        f.refuses_without_append(
            &f.record(f.initial, "expired", unavailable),
            first_possible + 10,
            "FMINE-REF-105",
        );
    }
    let lapse = successful(execute_with_clock(
        &f.record(f.initial, "lapse", "let-lapse"),
        &f.root,
        &Clock(first_possible + 10),
    ));
    assert!(
        lapse
            .payload_json
            .contains("\"selected_action\":\"let-lapse\"")
    );
}

const GOLD_DEAL: &str = include_str!("../../../tests/capital/executive_deal.toml");

fn deal_report(f: &Fixture, terms: &str) -> Envelope {
    fs::write(&f.model, terms).unwrap();
    fmine_cli::invoke(
        &[
            "decide".into(),
            "program".into(),
            f.model.display().to_string(),
            "--json".into(),
        ],
        &f.root,
    )
    .0
}

fn deal_payload(f: &Fixture, terms: &str) -> Json {
    parse_json(successful(deal_report(f, terms)).payload_json.as_bytes()).unwrap()
}

fn deal_choice<'a>(p: &'a Json, id: &str) -> &'a Json {
    json_field(p, &["deal", "result", "alternatives"])
        .as_array()
        .unwrap()
        .iter()
        .find(|a| json_field(a, &["id"]).as_str() == Some(id))
        .unwrap()
}

#[test]
fn gold_deal_negotiation_limits_switch_at_the_last_competitive_dollar() {
    let f = Fixture::new();
    // The stake is worth 1.28m net. Without it, a fee of 50.4m ties walking.
    for (model, key, current, limit, act, rival) in [
        (
            GOLD_DEAL.to_string(),
            "fee_usd",
            35_000_000,
            49_120_000,
            "earn",
            "stake",
        ),
        (
            GOLD_DEAL.replace("70000000", "90000000"),
            "fee_usd",
            35_000_000,
            50_400_000,
            "earn",
            "walk",
        ),
        (
            GOLD_DEAL.to_string(),
            "buy_usd",
            450_000_000,
            341_000_000,
            "buy",
            "earn",
        ),
        (
            GOLD_DEAL.to_string(),
            "stake_usd",
            70_000_000,
            55_880_000,
            "stake",
            "earn",
        ),
    ] {
        for delta in [-1, 0, 1] {
            let submitted = model.replace(
                &format!("{key} = \"{current}\""),
                &format!("{key} = \"{}\"", limit + delta),
            );
            let p = deal_payload(&f, &submitted);
            let a = deal_choice(&p, act);
            assert_eq!(
                json_field(a, &["max_competitive_upfront_usd"]).as_str(),
                Some(format!("{limit}/1").as_str())
            );
            for (id, margin) in [(act, -delta), (rival, delta)] {
                assert_eq!(
                    json_field(deal_choice(&p, id), &["margin_vs_best_funded_other_usd"]).as_str(),
                    Some(format!("{margin}/1").as_str()),
                    "{key} {delta} {id}"
                );
            }
        }
    }
    // At 195m of treasury room a 35m fee leaves exactly the 160m strike.
    // One more dollar strands the right even though the fee itself is affordable.
    let constrained = GOLD_DEAL.replacen(
        "review_room_usd = \"500000000\"",
        "review_room_usd = \"195000000\"",
        1,
    );
    for (fee, net) in [("35000000", "15400000/1"), ("35000001", "-35000001/1")] {
        let p = deal_payload(&f, &constrained.replace("35000000", fee));
        let earn = deal_choice(&p, "earn");
        assert_eq!(json_field(earn, &["expected_usd"]).as_str(), Some(net));
        assert_eq!(
            json_field(earn, &["max_competitive_upfront_usd"]).as_str(),
            Some("35000000/1")
        );
        assert_eq!(
            json_field(deal_choice(&p, "buy"), &["funded"]).as_bool(),
            Some(false)
        );
    }
}

#[test]
fn gold_deal_drilling_can_lose_at_either_end_of_the_success_range() {
    let f = Fixture::new();
    // Earn-in earns -35 + 126p, purchase -136 + 306p. Against walking the
    // lower threshold is 35/126. Against purchase the upper is 101/180.
    let model = GOLD_DEAL.replace("450000000", "370000000");
    for (numerator, competitor, margin) in [
        (49, "walk", "-700000/1"),
        (50, "walk", "0/1"),
        (101, "buy", "0/1"),
        (102, "buy", "-1000000/1"),
    ] {
        let submitted = model
            .replace("2/5", &format!("{numerator}/180"))
            .replace("3/5", &format!("{}/180", 180 - numerator));
        let p = deal_payload(&f, &submitted);
        let band = json_field(&p, &["deal", "result", "exercise_weight_sensitivity"]);
        for (key, answer) in [
            ("low", "5/18"),
            ("high", "101/180"),
            ("low_rival", "walk"),
            ("high_rival", "buy"),
        ] {
            assert_eq!(json_field(band, &[key]).as_str(), Some(answer));
        }
        assert_eq!(
            json_field(
                deal_choice(&p, "earn"),
                &["margin_vs_best_funded_other_usd"]
            )
            .as_str(),
            Some(margin)
        );
        let opposite = margin.trim_start_matches('-');
        assert_eq!(
            json_field(
                deal_choice(&p, competitor),
                &["margin_vs_best_funded_other_usd"]
            )
            .as_str(),
            Some(opposite)
        );
    }
    let dominated = deal_payload(&f, &model.replace("370000000", "200000000"));
    let band = json_field(
        &dominated,
        &["deal", "result", "exercise_weight_sensitivity"],
    );
    assert_eq!(json_field(band, &["competitive"]), &Json::Bool(false));
    let pooled = deal_payload(&f, &model.replace("negative", "positive"));
    assert_eq!(
        json_field(&pooled, &["deal", "result", "exercise_weight_sensitivity"]),
        &Json::Null
    );
}

#[test]
fn gold_deal_drilling_sees_only_the_signal_and_preserves_joint_cost_tails() {
    let f = Fixture::new();
    let pooled = deal_payload(&f, &GOLD_DEAL.replace("negative", "positive"));
    assert_eq!(
        json_field(&pooled, &["deal", "result", "information_value_usd"]).as_str(),
        Some("0/1")
    );
    // Under one signal both cases exercise, including the loss in the weak state.
    let earn = deal_choice(&pooled, "earn");
    assert_eq!(
        json_field(earn, &["expected_usd"]).as_str(),
        Some("-800000/1")
    );
    assert_eq!(
        json_field(earn, &["worst_usd"]).as_str(),
        Some("-62000000/1")
    );
    let equal = GOLD_DEAL.replace("2/5", "1/2").replace("3/5", "1/2");
    // Identical marginal costs and mean buyout value. The signal can capture the upside
    // only if the USD 400m burden falls on the other state.
    for (good, bad, net) in [
        ("400000000", "0", "-35000000/1"),
        ("0", "400000000", "30700000/1"),
    ] {
        let submitted = equal.replace("12000000", good).replace("28000000", bad);
        let p = deal_payload(&f, &submitted);
        assert_eq!(
            json_field(deal_choice(&p, "buy"), &["expected_usd"]).as_str(),
            Some("-225000000/1")
        );
        assert_eq!(
            json_field(deal_choice(&p, "earn"), &["expected_usd"]).as_str(),
            Some(net)
        );
    }
}

#[test]
fn gold_deal_refuses_late_mixed_or_duplicate_evidence_and_keeps_impossible_prices_visible() {
    let f = Fixture::new();
    for (old, new, reason) in [
        ("2030-03-04", "2030-03-09", "unavailable"),
        ("2030-03-05", "2030-03-09", "unavailable"),
        ("2030-03-12", "2030-03-07", "expired"),
        ("public_only", "private", "public-only"),
        (
            "insider_list = \"none\"",
            "insider_list = \"inside\"",
            "insider-list",
        ),
        ("1500", "1700", "common positive gold price"),
        ("weak", "strong", "duplicate scenario"),
        ("3/5", "1/5", "sum to one"),
        ("0.75", "1.2", "invalid gold quantities"),
    ] {
        let refused = deal_report(&f, &GOLD_DEAL.replacen(old, new, 1));
        assert_ne!(refused.exit_code, 0, "accepted {old} -> {new}");
        assert!(
            refused.to_json().contains(reason),
            "{old} -> {new}: {refused:?}"
        );
    }
    let expensive = deal_payload(&f, &GOLD_DEAL.replace("450000000", "700000000"));
    assert!(
        expensive
            .get("findings")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|msg| msg.as_str().unwrap().contains("above 100%"))
    );
    let flat = deal_payload(&f, &GOLD_DEAL.replace("30000000", "0"));
    assert_eq!(
        json_field(&flat, &["deal", "result", "buy_implied_conversion"]),
        &Json::Null
    );
}

#[test]
fn gold_deal_journal_binds_the_offer_clock_alternatives_and_replayed_payoffs() {
    let f = Fixture::new();
    let start = fmine_time::CivilDate::new(2030, 3, 8)
        .unwrap()
        .to_epoch_days()
        * 86_400_000_000_000;
    let end = start + 5 * 86_400_000_000_000;
    let original = deal_payload(&f, GOLD_DEAL);
    let digest = json_field(&original, &["deal", "digest"]).as_str().unwrap();
    let action = format!("earn@{digest}");
    let cmd = f.record(f.initial, "drill", &action);
    f.refuses_without_append(&cmd, start + 9, "FMINE-REF-107");
    f.refuses_without_append(&cmd, end - 10, "FMINE-REF-107");
    f.refuses_without_append(
        &f.record(f.initial, "drill", "earn"),
        start + 10,
        "FMINE-REF-105",
    );
    let revised = GOLD_DEAL.replace("35000000", "35000001");
    fs::write(&f.model, &revised).unwrap();
    f.refuses_without_append(&cmd, start + 10, "FMINE-REF-505");
    let tight = deal_payload(&f, &GOLD_DEAL.replace("500000000", "30000000"));
    assert_eq!(
        json_field(&tight, &["journal_actions"])
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let blocked = format!(
        "earn@{}",
        json_field(&tight, &["deal", "digest"]).as_str().unwrap()
    );
    f.refuses_without_append(
        &f.record(f.initial, "drill", &blocked),
        start + 10,
        "FMINE-REF-105",
    );
    fs::write(&f.model, GOLD_DEAL).unwrap();
    let recorded = successful(execute_with_clock(&cmd, &f.root, &Clock(end - 11)));
    fs::write(&f.model, revised).unwrap();
    let shown = successful(f.show(Some(head(&recorded))));
    let replay = parse_json(shown.payload_json.as_bytes()).unwrap();
    let snapshot = json_field(
        &json_field(&replay, &["decisions"]).as_array().unwrap()[0],
        &["snapshot"],
    );
    assert_eq!(
        json_field(snapshot, &["selected_action"]).as_str(),
        Some(action.as_str())
    );
    assert_eq!(
        json_field(snapshot, &["model", "content"]).as_str(),
        Some(GOLD_DEAL)
    );
    let saved = parse_json(
        json_field(snapshot, &["artifact", "content"])
            .as_str()
            .unwrap()
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(json_field(&saved, &["payload"]), &original);
}

#[test]
fn operating_choices_retain_actual_start_and_full_comparison_after_source_changes() {
    for (state, actions) in [
        (
            "operating",
            ["operating:continue", "operating:suspend", "operating:close"],
        ),
        ("care", ["care:restart", "care:remain", "care:close"]),
    ] {
        let f = Fixture::new();
        let submitted = OPERATING_REVIEW.replace("2030-", "2024-").replace(
            "starting_state = \"operating\"",
            &format!("starting_state = \"{state}\""),
        );
        fs::write(&f.model, &submitted).unwrap();
        let run = |args: &[&str]| {
            let output = Process::new(binary())
                .args(args)
                .args(["--workspace", f.root.to_str().unwrap()])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            String::from_utf8(output.stdout).unwrap()
        };
        let model = f.model.to_str().unwrap();
        let journal = f.journal.to_str().unwrap();
        let comparison = run(&["decide", "program", model, "--json"]);
        let original = parse_json(comparison.as_bytes()).unwrap();
        let available: Vec<_> = json_field(&original, &["payload", "journal_actions"])
            .as_array()
            .unwrap()
            .iter()
            .map(|row| json_field(row, &["id"]).as_str().unwrap())
            .collect();
        assert_eq!(available, actions);
        assert_eq!(
            json_field(
                &original,
                &["payload", "operating_review", "starting_state"]
            )
            .as_str(),
            Some(state)
        );
        let mut pin = f.initial.to_hex();
        let mut retained = Vec::new();
        for action in actions {
            // All funded choices are recordable, including lower-ranked suspension/restart.
            let record = run(&[
                "decide",
                "journal",
                "record",
                "--journal",
                journal,
                "--expected-head",
                &pin,
                "--model",
                model,
                "--decision",
                action,
                "--action",
                action,
                "--reason",
                "Retain this explicit operating commitment",
                "--code-revision",
                REVISION,
                "--trust-host-clock",
                "--json",
            ]);
            let result = parse_json(record.as_bytes()).unwrap();
            let decisions = json_field(&result, &["payload", "decisions"])
                .as_array()
                .unwrap();
            let snapshot = json_field(decisions.last().unwrap(), &["snapshot"]);
            assert_eq!(
                json_field(snapshot, &["selected_action"]).as_str(),
                Some(action)
            );
            assert_eq!(
                json_field(snapshot, &["model", "content"]).as_str(),
                Some(submitted.as_str())
            );
            assert_eq!(
                json_field(snapshot, &["model", "sha256"]).as_str(),
                Some(sha256(submitted.as_bytes()).to_hex().as_str())
            );
            let saved = json_field(snapshot, &["artifact", "content"])
                .as_str()
                .unwrap();
            assert_eq!(saved, comparison.trim_end());
            assert_eq!(
                json_field(snapshot, &["artifact", "sha256"]).as_str(),
                Some(sha256(saved.as_bytes()).to_hex().as_str())
            );
            pin = json_field(&result, &["payload", "head"])
                .as_str()
                .unwrap()
                .into();
            retained = decisions.to_vec();
        }
        let history = fs::read(&f.journal).unwrap();
        fs::write(&f.model, submitted.replace("\"11000\"", "\"18000\"")).unwrap();
        assert_ne!(run(&["decide", "program", model, "--json"]), comparison);
        // Replay also succeeds when the mutable source no longer parses.
        fs::write(&f.model, "subsequent source is unavailable").unwrap();
        let show = run(&[
            "decide",
            "journal",
            "show",
            "--journal",
            journal,
            "--head",
            &pin,
            "--json",
        ]);
        let shown = parse_json(show.as_bytes()).unwrap();
        assert_eq!(
            json_field(&shown, &["payload", "decisions"]).as_array(),
            Some(retained.as_slice())
        );
        assert_eq!(fs::read(&f.journal).unwrap(), history);
    }
}

#[test]
fn operating_record_refuses_counterfactual_unavailable_unfunded_and_future_choices_atomically() {
    let f = Fixture::new();
    fs::write(&f.model, OPERATING_REVIEW).unwrap();
    let date = fmine_time::CivilDate::new(2030, 3, 31)
        .unwrap()
        .to_epoch_days()
        * 86_400_000_000_000;
    let time = date + 10; // The fixture clock's earliest bound is exactly the decision date.
    f.refuses_without_append(
        &f.record(f.initial, "premature", "operating:continue"),
        date + 9,
        "FMINE-REF-107",
    );
    for action in [
        "continue",
        "operating:approve",
        "care:restart",
        "care:remain",
        "care:close",
    ] {
        f.refuses_without_append(
            &f.record(f.initial, "invalid", action),
            time,
            "FMINE-REF-105",
        );
    }
    let care = OPERATING_REVIEW.replace(
        "starting_state = \"operating\"",
        "starting_state = \"care\"",
    );
    fs::write(&f.model, &care).unwrap();
    for action in ["operating:continue", "operating:suspend", "operating:close"] {
        f.refuses_without_append(
            &f.record(f.initial, "counterfactual", action),
            time,
            "FMINE-REF-105",
        );
    }
    let low_cash = care.replace(
        "opening_cash_usd = \"10000000\"",
        "opening_cash_usd = \"7000000\"",
    );
    fs::write(&f.model, low_cash).unwrap();
    for action in ["care:restart", "care:close"] {
        f.refuses_without_append(
            &f.record(f.initial, "unfunded", action),
            time,
            "FMINE-REF-105",
        );
    }
    let (before, restart) = care.split_once("[[route]]\nroute = \"restart\"\n").unwrap();
    let (_, after) = restart.split_once("\n[[route]]").unwrap();
    let unavailable = format!(
        "{before}[[unavailable]]\nroute = \"restart\"\nbasis_id = \"NB-NICKEL-Q2-PARENT\"\nsource = \"Invented restart review\"\nknown_on = \"2030-03-30\"\nreason = \"Restart quote withdrawn\"\n\n[[route]]{after}"
    );
    fs::write(&f.model, unavailable).unwrap();
    f.refuses_without_append(
        &f.record(f.initial, "unavailable", "care:restart"),
        time,
        "FMINE-REF-105",
    );
    let (comparison, _) = fmine_cli::invoke(
        &[
            "decide".into(),
            "program".into(),
            f.model.display().to_string(),
        ],
        &f.root,
    );
    let comparison = successful(comparison);
    let parsed = parse_json(comparison.payload_json.as_bytes()).unwrap();
    let available: Vec<_> = json_field(&parsed, &["journal_actions"])
        .as_array()
        .unwrap()
        .iter()
        .map(|row| json_field(row, &["id"]).as_str().unwrap())
        .collect();
    assert_eq!(available, ["care:remain", "care:close"]);
    fs::write(
        &f.model,
        care.replace("known_on = \"2030-03-30\"", "known_on = \"2030-04-01\""),
    )
    .unwrap();
    f.refuses_without_append(
        &f.record(f.initial, "future-source", "care:remain"),
        time,
        "FMINE-REF-105",
    );
    fs::write(&f.model, care.replace("starting_state = \"care\"\n", "")).unwrap();
    f.refuses_without_append(
        &f.record(f.initial, "missing-state", "care:remain"),
        time,
        "FMINE-REF-105",
    );
}

#[test]
fn feed_choices_replay_the_original_comparison_and_keep_refusals_atomic() {
    let f = Fixture::new();
    fs::write(&f.model, SHIFT_FEED).unwrap();
    let (envelope, _) = fmine_cli::invoke(
        &[
            "decide".into(),
            "recovery-bounds".into(),
            f.model.display().to_string(),
        ],
        &f.root,
    );
    let comparison = successful(envelope);
    let json = parse_json(comparison.payload_json.as_bytes()).unwrap();
    let original_card = json.get("card").unwrap();
    for action in ["hold", "hold-back:", "hold-back:no-such-lot"] {
        f.refuses_without_append(
            &f.record(f.initial, "unknown", action),
            200,
            "FMINE-REF-107",
        );
    }
    f.refuses_without_append(
        &f.information(
            f.initial,
            "bad-policy",
            "base-stockpile",
            PolicySelection::ExpectedValue,
        ),
        200,
        "FMINE-REF-506",
    );
    let mut pin = f.initial;
    let actions: Vec<_> = json
        .get("feed_journal_actions")
        .expect("recovery CLI lists exact whole-feed actions")
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row.get("action").unwrap().as_str().unwrap())
        .collect();
    assert_eq!(
        actions,
        [
            "all-feed",
            "hold-back:base-stockpile",
            "hold-back:high-grade-pocket",
            "hold-back:marginal-pad",
        ]
    );
    let markdown = comparison.rendered_markdown.as_ref().unwrap();
    for action in &actions {
        assert!(markdown.contains(&format!("`{action}`")));
    }
    for (i, action) in actions.iter().enumerate() {
        let recorded = successful(execute_with_clock(
            &f.record(pin, &format!("shift-{i}"), action),
            &f.root,
            &Clock(210 + 100 * i as i64),
        ));
        pin = head(&recorded);
    }
    fs::write(
        &f.model,
        include_str!("../../../tests/decisions/untested_ore.toml"),
    )
    .unwrap();
    f.refuses_without_append(&f.record(pin, "no-lots", "all-feed"), 600, "FMINE-REF-107");
    fs::write(
        &f.model,
        format!("{SHIFT_FEED}\n[[interaction]]\nkind = \"clay\"\n"),
    )
    .unwrap();
    f.refuses_without_append(&f.record(pin, "invalid", "all-feed"), 600, "FMINE-REF-103");
    let shown = successful(f.show(Some(pin)));
    let replay = parse_json(shown.payload_json.as_bytes()).unwrap();
    let rows = replay.get("decisions").unwrap().as_array().unwrap();
    assert_eq!(rows.len(), actions.len());
    for (row, action) in rows.iter().zip(actions) {
        let row = row.get("snapshot").unwrap();
        assert_eq!(row.get("selected_action").unwrap().as_str(), Some(action));
        assert_eq!(
            row.get("claim_id").unwrap(),
            json_field(original_card, &["result", "id"])
        );
        assert_eq!(
            json_field(row, &["model", "content"]).as_str(),
            Some(SHIFT_FEED)
        );
        let bytes = json_field(row, &["artifact", "content"]).as_str().unwrap();
        assert!(
            comparison
                .payload_json
                .ends_with(&format!(",\"card\":{bytes}}}"))
        );
        assert_eq!(&parse_json(bytes.as_bytes()).unwrap(), original_card);
        assert_eq!(
            json_field(row, &["artifact", "sha256"]).as_str().unwrap(),
            sha256(bytes.as_bytes()).to_hex()
        );
    }
}

#[test]
fn whole_feed_actions_respect_the_decision_journal_id_boundary() {
    const ACTION_LIMIT: usize = 256; // Documented CLI limit, independent of the implementation.
    let f = Fixture::new();
    let max_id_bytes = ACTION_LIMIT - "hold-back:".len();
    let fits = "a".repeat(max_id_bytes);
    let too_long = "b".repeat(max_id_bytes + 1);
    let worksheet = SHIFT_FEED
        .replace("high-grade-pocket", &fits)
        .replace("marginal-pad", &too_long);
    fs::write(&f.model, &worksheet).unwrap();
    let (envelope, _) = fmine_cli::invoke(
        &[
            "decide".into(),
            "recovery-bounds".into(),
            f.model.display().to_string(),
        ],
        &f.root,
    );
    let comparison = successful(envelope);
    let payload = parse_json(comparison.payload_json.as_bytes()).unwrap();
    let choices = json_field(&payload, &["feed_journal_actions"])
        .as_array()
        .unwrap();
    let action_for = |lot: &str| {
        let row = choices
            .iter()
            .find(|row| json_field(row, &["held_back"]).as_str() == Some(lot))
            .expect("every evaluated lot has a choice row");
        json_field(row, &["action"])
    };
    let action = action_for(&fits).as_str().unwrap();
    assert_eq!(action, format!("hold-back:{fits}"));
    assert_eq!(action.len(), ACTION_LIMIT);
    assert_eq!(action_for(&too_long), &Json::Null);
    let markdown = comparison.rendered_markdown.as_ref().unwrap();
    assert!(markdown.contains("Action ID exceeds the journal limit"));
    assert!(!markdown.contains(&format!("`hold-back:{too_long}`")));
    f.refuses_without_append(
        &f.record(f.initial, "too-long", &format!("hold-back:{too_long}")),
        180,
        "FMINE-REF-107",
    );
    successful(execute_with_clock(
        &f.record(f.initial, "at-limit", action),
        &f.root,
        &Clock(210),
    ));
}

#[test]
fn recovery_record_pins_the_reviewed_card_even_when_the_action_stays_valid() {
    let f = Fixture::new();
    fs::write(&f.model, SHIFT_FEED).unwrap();
    let invoke = |args: &[&str]| {
        let args = args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        fmine_cli::invoke(&args, &f.root).0
    };
    let model = f.model.to_str().unwrap();
    let journal = f.journal.to_str().unwrap();
    let read_card = || {
        let envelope = successful(invoke(&["decide", "recovery-bounds", model]));
        let payload = parse_json(envelope.payload_json.as_bytes()).unwrap();
        (envelope, payload)
    };
    let (reviewed, original) = read_card();
    let original_pin = json_field(&original, &["card_sha256"]).as_str().unwrap();
    assert!(reviewed.rendered_markdown.unwrap().contains(original_pin));
    let action = "hold-back:high-grade-pocket";
    let contains_action = |card: &Json| {
        json_field(card, &["feed_journal_actions"])
            .as_array()
            .unwrap()
            .iter()
            .any(|row| json_field(row, &["action"]).as_str() == Some(action))
    };
    assert!(contains_action(&original));

    let revised = SHIFT_FEED.replace("threshold = \"0.85\"", "threshold = \"0.75\"");
    fs::write(&f.model, revised).unwrap();
    let (_, current) = read_card();
    assert!(contains_action(&current));
    let current_pin = json_field(&current, &["card_sha256"]).as_str().unwrap();
    assert_ne!(original_pin, current_pin);
    let record = |pin: &str| {
        invoke(&[
            "decide",
            "journal",
            "record",
            "--journal",
            journal,
            "--expected-head",
            &f.initial.to_hex(),
            "--model",
            model,
            "--expected-card-sha256",
            pin,
            "--decision",
            "reviewed-shift",
            "--action",
            action,
            "--reason",
            "Record the reviewed comparison",
            "--code-revision",
            REVISION,
            "--trust-host-clock",
        ])
    };
    let before = fs::read(&f.journal).unwrap();
    assert_eq!(record("not-a-digest").exit_code, 2);
    let stale = record(original_pin);
    assert_eq!(stale.refusal.unwrap().code, "FMINE-REF-505");
    assert_eq!(fs::read(&f.journal).unwrap(), before);

    let recorded = successful(record(current_pin));
    let replay = successful(f.show(Some(head(&recorded))));
    let payload = parse_json(replay.payload_json.as_bytes()).unwrap();
    let decisions = json_field(&payload, &["decisions"]).as_array().unwrap();
    assert_eq!(decisions.len(), 1);
    let artifact = json_field(&decisions[0], &["snapshot", "artifact"]);
    let bytes = json_field(artifact, &["content"]).as_str().unwrap();
    assert_eq!(
        json_field(artifact, &["sha256"]).as_str(),
        Some(current_pin)
    );
    assert_eq!(sha256(bytes.as_bytes()).to_hex(), current_pin);
    assert_eq!(
        parse_json(bytes.as_bytes()).unwrap(),
        *json_field(&current, &["card"])
    );
}

#[test]
fn native_partial_holdback_records_the_exact_action_and_replays_after_the_worksheet_changes() {
    let f = Fixture::new();
    let original = format!(
        "{SHIFT_FEED}\n[[partial_holdback]]\nlot = \"high-grade-pocket\"\nbasis = \"proportional_same_grade\"\n"
    );
    fs::write(&f.model, &original).unwrap();
    let run = |args: &[&str]| {
        let output = Process::new(binary())
            .args(args)
            .args(["--workspace", f.root.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let model = f.model.to_str().unwrap();
    let journal = f.journal.to_str().unwrap();
    let card = parse_json(run(&["decide", "recovery-bounds", model, "--json"]).as_bytes()).unwrap();
    let original_card = json_field(&card, &["payload", "card"]);
    let action = json_field(&card, &["payload", "partial_holdback_action"])
        .as_str()
        .unwrap();
    assert_eq!(action, "hold-back-partial:high-grade-pocket:71/72");
    assert!(
        run(&["decide", "recovery-bounds", model, "--format", "markdown"])
            .contains(&format!("`decide journal record --action {action}`"))
    );
    f.refuses_without_append(
        &f.record(
            f.initial,
            "wrong-lot",
            "hold-back-partial:marginal-pad:71/72",
        ),
        180,
        "FMINE-REF-107",
    );

    let rationale = "Meet the synthetic recovery target while retaining part of the pocket";
    let recorded = run(&[
        "decide",
        "journal",
        "record",
        "--journal",
        journal,
        "--expected-head",
        &f.initial.to_hex(),
        "--model",
        model,
        "--decision",
        "shift-split",
        "--action",
        action,
        "--reason",
        rationale,
        "--code-revision",
        REVISION,
        "--trust-host-clock",
        "--json",
    ]);
    let record = parse_json(recorded.as_bytes()).unwrap();
    let digest = json_field(&record, &["payload", "head"]).as_str().unwrap();
    let pin = Digest32(fmine_calib::record::parse_hex32(digest).unwrap());
    let revised = original.replace("threshold = \"0.85\"", "threshold = \"0.75\"");
    fs::write(&f.model, revised).unwrap();
    let revised =
        parse_json(run(&["decide", "recovery-bounds", model, "--json"]).as_bytes()).unwrap();
    assert_eq!(
        json_field(&revised, &["payload", "partial_holdback_action"]).as_str(),
        Some("hold-back-partial:high-grade-pocket:33/56")
    );
    f.refuses_without_append(&f.record(pin, "stale-action", action), 200, "FMINE-REF-107");

    let shown = run(&[
        "decide",
        "journal",
        "show",
        "--journal",
        journal,
        "--head",
        digest,
        "--json",
    ]);
    let replay = parse_json(shown.as_bytes()).unwrap();
    assert_eq!(
        json_field(&replay, &["payload", "final_head_pinned"]).as_bool(),
        Some(true)
    );
    let decisions = json_field(&replay, &["payload", "decisions"])
        .as_array()
        .unwrap();
    assert_eq!(decisions.len(), 1);
    let snapshot = json_field(&decisions[0], &["snapshot"]);
    assert_eq!(
        json_field(snapshot, &["selected_action"]).as_str(),
        Some(action)
    );
    assert_eq!(
        json_field(snapshot, &["rationale"]).as_str(),
        Some(rationale)
    );
    assert_eq!(
        json_field(snapshot, &["claim_id"]),
        json_field(original_card, &["result", "id"])
    );
    assert_eq!(
        json_field(snapshot, &["model", "content"]).as_str(),
        Some(original.as_str())
    );
    let card_bytes = json_field(snapshot, &["artifact", "content"])
        .as_str()
        .unwrap();
    assert_eq!(&parse_json(card_bytes.as_bytes()).unwrap(), original_card);
    assert_eq!(
        json_field(snapshot, &["artifact", "sha256"]).as_str(),
        Some(sha256(card_bytes.as_bytes()).to_hex().as_str())
    );
}

#[test]
fn native_holdback_comparison_replays_an_evaluated_nonpreferred_split() {
    let f = Fixture::new();
    let original = format!(
        "{}\n[[partial_holdback]]\nlot = \"marginal-pad\"\nbasis = \"proportional_same_grade\"\n\n[[partial_holdback]]\nlot = \"high-grade-pocket\"\nbasis = \"proportional_same_grade\"\n",
        SHIFT_FEED.replace("threshold = \"0.85\"", "threshold = \"0.675\""),
    );
    fs::write(&f.model, &original).unwrap();
    let run = |args: &[&str]| {
        let output = Process::new(binary())
            .args(args)
            .args(["--workspace", f.root.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        parse_json(&output.stdout).unwrap()
    };
    let model = f.model.to_str().unwrap();
    let journal = f.journal.to_str().unwrap();
    let report = run(&["decide", "recovery-bounds", model, "--json"]);
    let card = json_field(&report, &["payload", "card"]);
    let options = json_field(card, &["result", "value", "partial_holdback_comparison"]);
    assert_eq!(
        json_field(options, &["preferred_lots"]).as_array().unwrap()[0].as_str(),
        Some("marginal-pad")
    );
    let selected = &json_field(options, &["options"]).as_array().unwrap()[0];
    let action = json_field(selected, &["journal_action"]).as_str().unwrap();
    assert_eq!(action, "hold-back-partial:high-grade-pocket:9/88");
    f.refuses_without_append(
        &f.record(
            f.initial,
            "wrong-fraction",
            "hold-back-partial:high-grade-pocket:10/88",
        ),
        180,
        "FMINE-REF-107",
    );
    let record = run(&[
        "decide",
        "journal",
        "record",
        "--journal",
        journal,
        "--expected-head",
        &f.initial.to_hex(),
        "--model",
        model,
        "--decision",
        "shift-comparison",
        "--action",
        action,
        "--reason",
        "Synthetic selection considers the separate ore-handling window.",
        "--code-revision",
        REVISION,
        "--trust-host-clock",
        "--json",
    ]);
    let head = json_field(&record, &["payload", "head"]).as_str().unwrap();
    fs::write(&f.model, "source edited after recording").unwrap();
    let shown = run(&[
        "decide",
        "journal",
        "show",
        "--journal",
        journal,
        "--head",
        head,
        "--json",
    ]);
    let entries = json_field(&shown, &["payload", "decisions"])
        .as_array()
        .unwrap();
    assert_eq!(entries.len(), 1);
    let snapshot = json_field(&entries[0], &["snapshot"]);
    assert_eq!(
        json_field(snapshot, &["selected_action"]).as_str(),
        Some(action)
    );
    assert_eq!(
        json_field(snapshot, &["model", "content"]).as_str(),
        Some(original.as_str())
    );
    let retained = json_field(snapshot, &["artifact", "content"])
        .as_str()
        .unwrap();
    assert_eq!(&parse_json(retained.as_bytes()).unwrap(), card);
}

#[test]
fn partial_holdback_admission_requires_a_recordable_proper_fraction() {
    let f = Fixture::new();
    let base = format!(
        "{SHIFT_FEED}\n[[partial_holdback]]\nlot = \"high-grade-pocket\"\nbasis = \"proportional_same_grade\"\n"
    );
    let long_id = "p".repeat(240);
    for (worksheet, action) in [
        (
            SHIFT_FEED.to_string(),
            "hold-back-partial:high-grade-pocket:71/72".into(),
        ),
        (
            base.replace("0.85", "0.1"),
            "hold-back-partial:high-grade-pocket:0/1".into(),
        ),
        (
            base.replace("0.85", "47/55"),
            "hold-back-partial:high-grade-pocket:1/1".into(),
        ),
        (
            base.replace("0.85", "0.99"),
            "hold-back-partial:high-grade-pocket:71/72".into(),
        ),
        (
            base.replace("high-grade-pocket", &long_id),
            format!("hold-back-partial:{long_id}:71/72"),
        ),
    ] {
        fs::write(&f.model, worksheet).unwrap();
        let (envelope, _) = fmine_cli::invoke(
            &[
                "decide".into(),
                "recovery-bounds".into(),
                f.model.display().to_string(),
            ],
            &f.root,
        );
        let envelope = successful(envelope);
        assert!(
            parse_json(envelope.payload_json.as_bytes())
                .unwrap()
                .get("partial_holdback_action")
                .is_none()
        );
        f.refuses_without_append(
            &f.record(f.initial, "inadmissible-split", &action),
            180,
            "FMINE-REF-107",
        );
    }
    fs::write(&f.model, base).unwrap();
    f.refuses_without_append(
        &f.record(
            f.initial,
            "noncanonical",
            "hold-back-partial:high-grade-pocket:142/144",
        ),
        180,
        "FMINE-REF-107",
    );
}

struct Predictions {
    root: PathBuf,
    journal: PathBuf,
    head: Digest32,
    requests: usize,
}

#[test]
fn compact_feed_record_keeps_an_old_prefix_and_refuses_an_over_capacity_shift() {
    let f = Fixture::new();
    let first = successful(execute_with_clock(
        &f.record(f.initial, "old", "hold"),
        &f.root,
        &Clock(200),
    ));
    let first_head = head(&first);
    let first_bytes = fs::read(&f.journal).unwrap();
    let (header, rows) = SHIFT_FEED.split_once("[[parcel]]").unwrap();
    let (parcels, rest) = rows.split_once("[[recovery]]").unwrap();
    let lots: Vec<_> = parcels.split("[[parcel]]").collect();
    let shift = |count: usize| {
        let mut text = header.to_owned();
        for i in 0..count {
            text.push_str("[[parcel]]");
            text.push_str(&lots[i % lots.len()].replacen("id = \"", &format!("id = \"{i}-"), 1));
        }
        format!("{text}[[recovery]]{rest}")
    };
    let eight = shift(8);
    fs::write(&f.model, &eight).unwrap();
    let saved = successful(execute_with_clock(
        &f.record(first_head, "eight-lots", "hold-back:2-high-grade-pocket"),
        &f.root,
        &Clock(300),
    ));
    let pin = head(&saved);
    assert!(fs::read(&f.journal).unwrap().starts_with(&first_bytes));
    assert_eq!(
        operation_fields(&f, pin, 1)[0].1,
        "fmine.decision-operation.v1"
    );
    let fields = operation_fields(&f, pin, 2);
    assert_eq!(fields[0].1, "fmine.decision-operation.v5");
    let card = &fields.iter().find(|(key, _)| key == "card_json").unwrap().1;
    assert!(card.len() * 2 > fmine_io::forecast::MAX_REQUEST_BYTES);
    assert!(!fields.iter().any(|(key, _)| key == "card_hex"));
    fs::write(&f.model, shift(30)).unwrap();
    f.refuses_without_append(
        &f.record(pin, "too-large", "all-feed"),
        400,
        "FMINE-REF-107",
    );
    let shown = successful(f.show(Some(pin)));
    let contents = parse_json(shown.payload_json.as_bytes()).unwrap();
    let row = &contents.get("decisions").unwrap().as_array().unwrap()[1];
    assert_eq!(
        json_field(row, &["snapshot", "model", "content"]).as_str(),
        Some(eight.as_str())
    );
    assert_eq!(
        json_field(row, &["snapshot", "artifact", "content"]).as_str(),
        Some(card.as_str())
    );
}

impl Predictions {
    fn new(root: &Path, name: &str) -> Self {
        let journal = root.join(format!("{name}.forecast"));
        let created = successful(forecast_with_clock(
            &ForecastCommand::Init {
                journal: journal.clone(),
                cell_id: name.into(),
                clock_skew_ns: 10,
            },
            root,
            &Clock(100),
        ));
        let mut predictions = Self {
            root: root.to_path_buf(),
            journal,
            head: head(&created),
            requests: 0,
        };
        for (index, alias) in ["f1", "f2", "f3"].iter().enumerate() {
            predictions.append(&format!(
                "[[forecast]]\nid = \"{alias}\"\nmodel_key = \"synthetic:{alias}\"\noutcome_due = \"1970-01-01T00:00:01Z\"\nkind = \"weighted_empirical\"\nsamples = \"0,4\"\nweights = \"1/4,3/4\"\n"), 200 + index as i64 * 100);
        }
        for (at, name, members) in [(500, "primary", "f1,f2"), (600, "secondary", "f3")] {
            predictions.append(&format!(
                "[[cohort]]\nname = \"{name}\"\nmembers = \"{members}\"\nresolution_rule = \"Invented complete observations\"\neligible_sources = \"synthetic:issuer\"\nalpha = \"0.2\"\noutcome_lo = \"0\"\noutcome_hi = \"4\"\n"), at);
        }
        predictions
    }

    fn append(&mut self, text: &str, at: i64) -> Json {
        let request = self
            .journal
            .with_extension(format!("request{}.toml", self.requests));
        self.requests += 1;
        fs::write(&request, text).unwrap();
        let command = match text.lines().next().unwrap() {
            "[[forecast]]" => ForecastCommand::Register {
                journal: self.journal.clone(),
                head: self.head,
                request,
            },
            "[[cohort]]" => ForecastCommand::Freeze {
                journal: self.journal.clone(),
                head: self.head,
                request,
            },
            "[[outcome]]" => ForecastCommand::Outcome {
                journal: self.journal.clone(),
                head: self.head,
                request,
            },
            _ => panic!("unknown synthetic request"),
        };
        self.execute(command, at)
    }

    fn execute(&mut self, command: ForecastCommand, at: i64) -> Json {
        let envelope = successful(forecast_with_clock(&command, &self.root, &Clock(at)));
        self.head = head(&envelope);
        parse_json(envelope.payload_json.as_bytes()).unwrap()
    }

    fn selection(&self, cohorts: &[&str]) -> ForecastSelection {
        ForecastSelection {
            journal: self.journal.clone(),
            head: self.head,
            cohorts: cohorts.iter().map(|s| (*s).into()).collect(),
        }
    }

    fn publish(&mut self) {
        self.append(&format!(
            "[[outcome]]\nforecast = \"f1\"\nkind = \"published\"\navailable_at = \"1970-01-01T00:00:02Z\"\nvalue = \"1\"\nsource = \"synthetic:issuer\"\nvintage = \"invented-original\"\nlocator = \"Synthetic!A1\"\nsha256 = \"{}\"\n", "ab".repeat(32)), 2_000_000_020);
        self.append("[[outcome]]\nforecast = \"f2\"\nkind = \"missing\"\navailable_at = \"1970-01-01T00:00:02Z\"\nreason = \"not_published\"\n", 2_000_000_040);
    }

    fn assess(&mut self, cohort: &str, cut: &str, at: i64) -> (Digest32, Json) {
        let report = self.execute(
            ForecastCommand::Assess {
                journal: self.journal.clone(),
                head: self.head,
                cohort: cohort.into(),
                as_of: cut.into(),
                selector: "first-published".into(),
                expected_digest: None,
            },
            at,
        );
        let digest = Digest32(
            fmine_calib::record::parse_hex32(
                json_field(&report, &["report", "assessment", "digest"])
                    .as_str()
                    .unwrap(),
            )
            .unwrap(),
        );
        (digest, report)
    }
}

fn linked_record(f: &Fixture, selection: ForecastSelection) -> Command {
    let mut command = f.record(f.initial, "prospective-choice", "build");
    let Command::Record { forecasts, .. } = &mut command else {
        panic!("record")
    };
    *forecasts = Some(selection);
    command
}

fn decision_review(
    f: &Fixture,
    decision_head: Digest32,
    p: &Predictions,
    assessments: Vec<Digest32>,
) -> Command {
    Command::Assess {
        journal: f.journal.clone(),
        head: decision_head,
        decision_id: "prospective-choice".into(),
        forecast_journal: p.journal.clone(),
        forecast_head: p.head,
        assessments,
    }
}

#[test]
fn a_feed_decision_keeps_its_frozen_forecasts_and_reads_the_saved_assessment() {
    let f = Fixture::new();
    let mut p = Predictions::new(&f.root, "shift-forecasts");
    fs::write(&f.model, SHIFT_FEED).unwrap();
    let mut command = linked_record(&f, p.selection(&["primary"]));
    let Command::Record { choice, .. } = &mut command else {
        panic!("record")
    };
    *choice = Choice::ActNow("hold-back:high-grade-pocket".into());
    let recorded = successful(execute_with_clock(&command, &f.root, &Clock(1_000)));
    let pinned_decision = head(&recorded);
    let frozen_forecasts = p.head;
    p.publish();
    let (assessment, _) = p.assess("primary", "1970-01-01T00:00:03Z", 4_000_000_000);
    fs::write(&f.model, MODEL).unwrap();
    let before = (fs::read(&f.journal).unwrap(), fs::read(&p.journal).unwrap());
    let review = successful(execute_with_clock(
        &decision_review(&f, pinned_decision, &p, vec![assessment]),
        &f.root,
        &NoClock,
    ));
    let result = parse_json(review.payload_json.as_bytes()).unwrap();
    assert_eq!(
        json_field(&result, &["decision", "selected_action"]).as_str(),
        Some("hold-back:high-grade-pocket")
    );
    assert_eq!(
        json_field(&result, &["decision", "model", "content"]).as_str(),
        Some(SHIFT_FEED)
    );
    assert!(review.payload_json.contains(&frozen_forecasts.to_hex()));
    assert!(review.payload_json.contains(&assessment.to_hex()));
    assert_eq!(
        json_field(&result, &["n_selected_assessments"]).u64(),
        Some(1)
    );
    assert_eq!(
        before,
        (fs::read(&f.journal).unwrap(), fs::read(&p.journal).unwrap())
    );
}

#[test]
fn decision_review_lists_selected_verdicts_in_saved_order_before_the_reports() {
    let f = Fixture::new();
    let mut p = Predictions::new(&f.root, "shift-predictions");
    let decision = successful(execute_with_clock(
        &linked_record(&f, p.selection(&["primary", "secondary"])),
        &f.root,
        &Clock(1_000),
    ));
    let (pending, _) = p.assess("primary", "1970-01-01T00:00:01Z", 1_500_000_000);
    p.publish();
    let (updated, _) = p.assess("primary", "1970-01-01T00:00:03Z", 4_000_000_000);
    let (unused, _) = p.assess("secondary", "1970-01-01T00:00:03Z", 4_000_000_020);
    let (duplicate, _) = p.assess("primary", "1970-01-01T00:00:01Z", 4_000_000_040);
    assert_eq!(pending, duplicate);
    let bytes = (fs::read(&f.journal).unwrap(), fs::read(&p.journal).unwrap());
    let reviewed = successful(execute_with_clock(
        &decision_review(&f, head(&decision), &p, vec![updated, pending]),
        &f.root,
        &NoClock,
    ));
    let markdown = reviewed.rendered_markdown.unwrap();
    let (overview, _) = markdown
        .split_once("\n## primary\n")
        .expect("overview before details");
    let rows: Vec<_> = overview
        .lines()
        .filter(|line| line.starts_with("| primary |"))
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].contains(&format!("first-published | unscored | 0 / 2 | `{pending}`")));
    assert!(rows[1].contains(&format!(
        "first-published | descriptive | 1 / 2 | `{updated}`"
    )));
    assert!(!overview.contains(&unused.to_hex()));
    assert!(
        markdown
            .split_once("\n## secondary\n")
            .unwrap()
            .1
            .contains("no_assessment_selected")
    );
    assert_eq!(
        bytes,
        (fs::read(&f.journal).unwrap(), fs::read(&p.journal).unwrap())
    );
}

#[test]
fn decision_forecasts_retain_complete_members_and_retrieve_saved_weighted_scores() {
    struct LockedForecast<'a>(&'a Predictions);
    impl WallClock for LockedForecast<'_> {
        fn now_ns(&self) -> Result<i64, ClockError> {
            assert!(Journal::open_write(&self.0.journal, self.0.head).is_err());
            Ok(1_000)
        }
    }
    let f = Fixture::new();
    let mut p = Predictions::new(&f.root, "predictions");
    let forecast_prefix = p.head;
    let recorded = successful(execute_with_clock(
        &linked_record(&f, p.selection(&["secondary", "primary"])),
        &f.root,
        &LockedForecast(&p),
    ));
    let decision_head = head(&recorded);
    assert_eq!(
        operation_fields(&f, decision_head, 1)[0].1,
        "fmine.decision-operation.v4"
    );
    let shown = successful(f.show(Some(decision_head)));
    assert!(shown.payload_json.contains(&forecast_prefix.to_hex()));
    assert!(shown.payload_json.contains("fmine.decision-journal.v3"));
    let decision_json = parse_json(shown.payload_json.as_bytes()).unwrap();
    let snapshot = json_field(&decision_json, &["decisions"])
        .as_array()
        .unwrap()[0]
        .get("snapshot")
        .unwrap();
    let cohorts = json_field(snapshot, &["forecast_commitments", "cohorts"])
        .as_array()
        .unwrap();
    assert_eq!(cohorts.len(), 2);
    assert_eq!(
        cohorts[0].get("members").unwrap().as_array().unwrap().len(),
        2
    );
    assert_eq!(
        cohorts[1].get("members").unwrap().as_array().unwrap().len(),
        1
    );

    p.publish();
    let (assessment, original) = p.assess("primary", "1970-01-01T00:00:03Z", 4_000_000_000);
    fs::write(&f.model, "the reviewed model is no longer present here").unwrap();
    let decision_bytes = fs::read(&f.journal).unwrap();
    let forecast_bytes = fs::read(&p.journal).unwrap();
    let command = decision_review(&f, decision_head, &p, vec![assessment]);
    let reviewed = successful(execute_with_clock(&command, &f.root, &NoClock));
    assert_eq!(fs::read(&f.journal).unwrap(), decision_bytes);
    assert_eq!(fs::read(&p.journal).unwrap(), forecast_bytes);
    let review = parse_json(reviewed.payload_json.as_bytes()).unwrap();
    assert_eq!(review.get("read_only"), Some(&Json::Bool(true)));
    assert_eq!(review.get("decision"), Some(snapshot));
    assert_eq!(
        review
            .get("n_cohorts_without_selected_assessment")
            .unwrap()
            .u64(),
        Some(1)
    );
    let rows = review.get("forecasts").unwrap().as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let saved = &rows[0].get("assessments").unwrap().as_array().unwrap()[0];
    assert_eq!(saved, original.get("report").unwrap());
    let scores = json_field(saved, &["assessment", "summary"]);
    assert_eq!(scores.get("n_members").unwrap().u64(), Some(2));
    assert_eq!(scores.get("n_resolved").unwrap().u64(), Some(1));
    assert_eq!(scores.get("n_unresolved").unwrap().u64(), Some(1));
    // Independent discrete CRPS: .25*1 + .75*3 - .25*.75*4 = 1.75.
    assert_eq!(
        json_field(scores, &["crps", "observed_mean"]).f64(),
        Some(1.75)
    );
    assert_eq!(
        json_field(scores, &["crps", "whole_cohort", "lower"]).f64(),
        Some(1.0)
    );
    assert_eq!(
        json_field(scores, &["crps", "whole_cohort", "upper"]).f64(),
        Some(2.0)
    );
    assert_eq!(
        rows[1].get("status").unwrap().as_str(),
        Some("no_assessment_selected")
    );
    assert!(reviewed.rendered_markdown.unwrap().contains("secondary"));
    assert_eq!(
        successful(f.show(Some(decision_head))).payload_json,
        shown.payload_json
    );

    let assert_known_scores = |report: &Json| {
        let summary = json_field(report, &["assessment", "summary"]);
        assert_eq!(summary.get("n_members").unwrap().u64(), Some(2));
        assert_eq!(summary.get("n_resolved").unwrap().u64(), Some(1));
        assert_eq!(summary.get("n_unresolved").unwrap().u64(), Some(1));
        assert_eq!(
            json_field(summary, &["crps", "observed_mean"]).f64(),
            Some(1.75)
        );
        assert_eq!(
            json_field(summary, &["crps", "whole_cohort", "lower"]).f64(),
            Some(1.0)
        );
        assert_eq!(
            json_field(summary, &["crps", "whole_cohort", "upper"]).f64(),
            Some(2.0)
        );
    };
    for format in ["json", "markdown"] {
        let output = Process::new(binary())
            .args(["decide", "journal", "assess", "--journal"])
            .arg(&f.journal)
            .args([
                "--head",
                &decision_head.to_hex(),
                "--decision",
                "prospective-choice",
                "--forecast-journal",
            ])
            .arg(&p.journal)
            .args([
                "--forecast-head",
                &p.head.to_hex(),
                "--assessments",
                &assessment.to_hex(),
                "--format",
                format,
                "--workspace",
            ])
            .arg(&f.root)
            .output()
            .expect("execute actual decision forecast review");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{format}: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(fs::read(&f.journal).unwrap(), decision_bytes);
        assert_eq!(fs::read(&p.journal).unwrap(), forecast_bytes);
        if format == "json" {
            let envelope = parse_json(&output.stdout).unwrap();
            let payload = envelope.get("payload").unwrap();
            assert_eq!(payload.get("read_only"), Some(&Json::Bool(true)));
            assert_eq!(
                json_field(payload, &["decision", "selected_action"]).as_str(),
                Some("build")
            );
            assert_eq!(payload.get("n_committed_cohorts").unwrap().u64(), Some(2));
            assert_eq!(
                payload
                    .get("n_cohorts_without_selected_assessment")
                    .unwrap()
                    .u64(),
                Some(1)
            );
            let rows = payload.get("forecasts").unwrap().as_array().unwrap();
            assert_eq!(rows.len(), 2);
            assert_known_scores(&rows[0].get("assessments").unwrap().as_array().unwrap()[0]);
            assert_eq!(
                json_field(&rows[1], &["cohort", "name"]).as_str(),
                Some("secondary")
            );
            assert_eq!(
                rows[1].get("status").unwrap().as_str(),
                Some("no_assessment_selected")
            );
            assert!(
                rows[1]
                    .get("assessments")
                    .unwrap()
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
        } else {
            let markdown = String::from_utf8(output.stdout).unwrap();
            assert!(markdown.contains("# Forecast outcomes for decision prospective-choice"));
            assert!(markdown.contains(&format!("| primary | 1970-01-01T00:00:03Z | first-published | descriptive | 1 / 2 | `{assessment}` | persisted_checkpoint |")));
            let secondary = markdown.split_once("\n## secondary\n").unwrap().1;
            assert!(secondary.contains("Status: `no_assessment_selected`."));
            let report = markdown
                .split_once("```json\n")
                .unwrap()
                .1
                .split_once("\n```")
                .unwrap()
                .0;
            assert_known_scores(&parse_json(report.as_bytes()).unwrap());
        }
    }
}

#[test]
fn coverage_distinguishes_empty_forecasts_from_decision_genesis() {
    let f = Fixture::new();
    let compare = |forecast_journal, forecast_head| {
        execute_with_clock(
            &Command::ForecastCoverage {
                obligations: None,
                journal: f.journal.clone(),
                head: f.initial,
                forecast_journal,
                forecast_head,
            },
            &f.root,
            &NoClock,
        )
    };
    let mistaken = compare(f.journal.clone(), f.initial);
    assert_eq!(mistaken.refusal.unwrap().code, "FMINE-REF-505");
    assert_eq!(mistaken.payload_json, "null");
    let forecast = f.root.join("empty.forecast");
    let pin = Journal::create(&forecast, "synthetic-forecasts", 10, &Clock(100))
        .unwrap()
        .head();
    let empty = successful(compare(forecast, pin));
    let doc = parse_json(empty.payload_json.as_bytes()).unwrap();
    assert_eq!(doc.get("n_decisions").unwrap().u64(), Some(0));
    assert_eq!(doc.get("n_registrations").unwrap().u64(), Some(0));
}

#[test]
fn pinned_coverage_starts_from_every_choice_and_preserves_original_publications() {
    let f = Fixture::new();
    let mut p = Predictions::new(&f.root, "coverage");
    let coverage = |head, predictions: &Predictions| Command::ForecastCoverage {
        obligations: None,
        journal: f.journal.clone(),
        head,
        forecast_journal: predictions.journal.clone(),
        forecast_head: predictions.head,
    };
    let read = |pin, p: &Predictions| {
        let env = successful(execute_with_clock(&coverage(pin, p), &f.root, &NoClock));
        assert!(!env.payload_json.contains("rationale"));
        assert!(!env.payload_json.contains("model.toml"));
        parse_json(env.payload_json.as_bytes()).unwrap()
    };
    let empty = read(f.initial, &p);
    assert_eq!(empty.get("n_decisions").unwrap().u64(), Some(0));
    assert_eq!(
        empty.get("n_unreferenced_registrations").unwrap().u64(),
        Some(3)
    );
    let record = |pin, name, selection, at| {
        let mut cmd = f.record(pin, name, "build");
        let Command::Record { forecasts, .. } = &mut cmd else {
            panic!("record")
        };
        *forecasts = selection;
        head(&successful(execute_with_clock(&cmd, &f.root, &Clock(at))))
    };
    let prefix = p.head;
    let pin = record(f.initial, "one", Some(p.selection(&["primary"])), 1_000);
    let pin = record(pin, "no-forecasts", None, 1_050);
    let earlier = record(pin, "same-prefix", Some(p.selection(&["primary"])), 1_100);
    p.append("[[cohort]]\nname = \"overlap\"\nmembers = \"f1\"\nresolution_rule = \"Additional view\"\neligible_sources = \"synthetic:issuer\"\nalpha = \"0.2\"\noutcome_lo = \"0\"\noutcome_hi = \"4\"\n", 1_200);
    let pin = record(
        earlier,
        "later",
        Some(p.selection(&["primary", "overlap"])),
        1_300,
    );
    let before = read(pin, &p);
    assert_eq!(before.get("n_unlinked_decisions").unwrap().u64(), Some(1));
    assert_eq!(
        before.get("n_unreferenced_registrations").unwrap().u64(),
        Some(1)
    );
    let choices = before.get("decisions").unwrap().as_array().unwrap();
    assert_eq!(choices.len(), 4);
    assert_eq!(choices[1].get("status").unwrap().as_str(), Some("unlinked"));
    assert_eq!(
        choices[1]
            .get("forecast_ids")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        json_field(&choices[0], &["prefix", "head"]).as_str(),
        Some(prefix.to_hex().as_str())
    );
    assert_eq!(
        json_field(&choices[3], &["prefix", "head"]).as_str(),
        Some(p.head.to_hex().as_str())
    );
    assert_eq!(
        choices[3]
            .get("forecast_ids")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let stale = coverage(pin, &p);
    p.publish();
    for bad in [
        stale,
        coverage(earlier, &p),
        coverage(pin, &Predictions::new(&f.root, "other")),
    ] {
        let refused = execute_with_clock(&bad, &f.root, &NoClock);
        assert_ne!(refused.exit_code, 0);
        assert_eq!(refused.payload_json, "null");
    }
    let published = read(pin, &p);
    let row = |doc: &Json, status: &str| {
        doc.get("registrations")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r.get("latest_event").unwrap().as_str() == Some(status))
            .unwrap()
            .clone()
    };
    let original = row(&published, "published");
    assert_eq!(original.get("n_decisions").unwrap().u64(), Some(3));
    assert_eq!(
        row(&published, "missing").get("n_decisions").unwrap().u64(),
        Some(3)
    );
    assert_eq!(
        row(&published, "no_outcome")
            .get("n_decisions")
            .unwrap()
            .u64(),
        Some(0)
    );
    p.append(&format!("[[outcome]]\nforecast = \"f1\"\nkind = \"restated\"\nsupersedes = 1\navailable_at = \"1970-01-01T00:00:03Z\"\nvalue = \"2\"\nsource = \"synthetic:issuer\"\nvintage = \"revision\"\nlocator = \"Synthetic!B1\"\nsha256 = \"{}\"\n","cd".repeat(32)), 3_000_000_020);
    let bytes = || (fs::read(&p.journal).unwrap(), fs::read(&f.journal).unwrap());
    let unchanged = bytes();
    let revised = read(pin, &p);
    assert_eq!(revised.get("decisions"), before.get("decisions"));
    let now = row(&revised, "restated");
    assert_eq!(now.get("first_published"), original.get("first_published"));
    assert_eq!(
        json_field(&now, &["first_published", "digest"]),
        original.get("latest_event_digest").unwrap()
    );
    assert_ne!(
        now.get("latest_event_digest"),
        original.get("latest_event_digest")
    );
    for format in ["json", "markdown"] {
        let output = Process::new(binary())
            .args(["decide", "journal", "show", "--journal"])
            .arg(&f.journal)
            .args(["--head", &pin.to_hex(), "--forecast-journal"])
            .arg(&p.journal)
            .args(["--forecast-head", &p.head.to_hex(), "--format", format])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        if format == "json" {
            assert_eq!(
                parse_json(&output.stdout).unwrap().get("payload"),
                Some(&revised)
            );
        } else {
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(text.contains("Unlinked decisions 1 of 4"));
            assert!(text.contains("restated"));
            assert!(text.contains("Unreferenced registrations 1 of 3"));
        }
    }
    assert_eq!(bytes(), unchanged);
}

#[test]
fn plant_obligations_require_the_retained_admission_and_exact_physical_start() {
    let f = Fixture::new();
    let mut p = Predictions::new(&f.root, "plant-obligations");
    for (file, input) in [
        (
            "production",
            include_str!("../../../tests/plant/production_joint.toml"),
        ),
        (
            "grinding",
            include_str!("../../../tests/plant/grinding_joint.toml"),
        ),
        (
            "recovery",
            include_str!("../../../tests/plant/production_recovery.toml"),
        ),
    ] {
        fs::write(
            f.root.join(format!("{file}.toml")),
            input
                .replace("start_ns = \"0\"", "start_ns = \"1000000000\"")
                .replace("end_ns = \"3600000000000\"", "end_ns = \"3601000000000\""),
        )
        .unwrap();
    }
    let args = format!(
        "forecast journal register-plant --journal plant-obligations.forecast --head {} \
         --input production.toml --grinding grinding.toml --recovery recovery.toml \
         --id real --target throughput --author-role process --time-basis utc-unix-ns --trust-host-clock",
        p.head
    ).split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    let CliCommand::ForecastJournal(register) = parse_args(&args, &f.root).unwrap().0 else {
        panic!("expected register-plant")
    };
    let registered = p.execute(register, 700);
    let receipt = json_field(&registered, &["plant_admission", "receipt_digest"])
        .as_str()
        .unwrap();
    let target = format!(
        r#"model_key = "plant-production:throughput:{receipt}"
family = "conditional-plant-production-weighted/2"
author_role = "process"
domain = "synthetic-ball-mill/synthetic-shift-blend"
horizon = "UTC [1970-01-01T00:00:01Z,1970-01-01T01:00:01Z)"
site = "synthetic-plant/v1"
quantity = "dry_feed_throughput"
unit = "dry_metric_tonnes_per_hour"
outcome_due = "1970-01-01T01:00:01Z"
"#
    );
    p.append(
        &format!("[[forecast]]\nid = \"copy\"\n{target}kind = \"empirical\"\nsamples = \"200\"\n"),
        800,
    );
    p.append("[[cohort]]\nname = \"plant\"\nmembers = \"real,copy\"\nresolution_rule = \"Observed feed\"\neligible_sources = \"synthetic:meter\"\nalpha = \"0.2\"\n", 900);
    let saved = successful(execute_with_clock(
        &linked_record(&f, p.selection(&["plant"])),
        &f.root,
        &Clock(1200),
    ));
    let preview = successful(execute_command(
        &CliCommand::DecideCard {
            model: f.model.clone(),
        },
        &f.root,
    ));
    let claim = field(
        preview.payload_json.split_once(",\"card\":").unwrap().1,
        "id",
    );
    let read = |support: &str| {
        let text = format!(
            "[[obligation]]\ndecision_id = \"prospective-choice\"\ncode_revision = \"{REVISION}\"\nclaim_id = \"{claim}\"\n{target}{support}"
        );
        let path = f.root.join(sha256(text.as_bytes()).to_hex());
        fs::write(&path, &text).unwrap();
        execute_with_clock(
            &Command::ForecastCoverage {
                journal: f.journal.clone(),
                head: head(&saved),
                forecast_journal: p.journal.clone(),
                forecast_head: p.head,
                obligations: Some(fmine_cli::decision_journal::ObligationList {
                    path,
                    pin: sha256(text.as_bytes()),
                    timestamp: None,
                }),
            },
            &f.root,
            &NoClock,
        )
    };
    let good = successful(read("physical_start = \"1970-01-01T00:00:01Z\"\n"));
    let report = parse_json(good.payload_json.as_bytes()).unwrap();
    assert_eq!(
        json_field(&report, &["obligations", "n_matched"]).u64(),
        Some(1)
    );
    let wrong = successful(read("physical_start = \"1970-01-01T00:00:02Z\"\n"));
    assert!(
        wrong
            .payload_json
            .contains("\"status\":\"missing_forecast\"")
    );
    // Without the start the generic copy used to earn credit up to the later outcome deadline.
    assert_eq!(read("").refusal.unwrap().code, "FMINE-REF-107");
}

#[test]
fn separately_pinned_obligations_keep_absent_choices_and_reject_substitute_targets() {
    let f = Fixture::new();
    let preview = successful(execute_command(
        &CliCommand::DecideCard {
            model: f.model.clone(),
        },
        &f.root,
    ));
    let claim = field(
        preview.payload_json.split_once(",\"card\":").unwrap().1,
        "id",
    );
    let target = r#"model_key = "synthetic:mill"
family = "throughput"
author_role = "synthetic-role"
domain = "dry"
horizon = "day"
site = "private-label"
quantity = "ore"
unit = "t"
outcome_due = "1970-01-01T00:00:01Z"
"#;
    let obligation = |id: &str| {
        format!(
            "[[obligation]]\ndecision_id = \"{id}\"\ncode_revision = \"{REVISION}\"\nclaim_id = \"{claim}\"\n{target}"
        )
    };
    let first = obligation("prospective-choice");
    let second = obligation("second-choice").replace("private-label", "second-site");
    let list = format!("{first}{second}");
    let file = f.root.join("expected.toml");
    fs::write(&file, &list).unwrap();
    let pin = sha256(list.as_bytes());

    let mut p = Predictions::new(&f.root, "obligations");
    let register = |alias: &str, site: &str| {
        format!(
            "[[forecast]]\nid = \"{alias}\"\n{}kind = \"empirical\"\nsamples = \"2\"\n",
            target.replace("private-label", site)
        )
    };
    let freeze = |name: &str, members: &str| {
        format!(
            "[[cohort]]\nname = \"{name}\"\nmembers = \"{members}\"\nresolution_rule = \"Full day\"\neligible_sources = \"synthetic:issuer\"\nalpha = \"0.2\"\noutcome_lo = \"0\"\noutcome_hi = \"4\"\n"
        )
    };
    p.append(&register("a", "private-label"), 700);
    p.append(&freeze("one", "a"), 900);
    p.append(&freeze("same", "a"), 1000);
    let saved = successful(execute_with_clock(
        &linked_record(&f, p.selection(&["one", "same"])),
        &f.root,
        &Clock(1200),
    ));
    let choice = head(&saved);
    let forecast_journal = p.journal.clone();
    let read = |text: &str, head, forecast_head| {
        let path = f.root.join(sha256(text.as_bytes()).to_hex());
        fs::write(&path, text).unwrap();
        execute_with_clock(
            &Command::ForecastCoverage {
                journal: f.journal.clone(),
                head,
                forecast_journal: forecast_journal.clone(),
                forecast_head,
                obligations: Some(fmine_cli::decision_journal::ObligationList {
                    path,
                    pin: sha256(text.as_bytes()),
                    timestamp: None,
                }),
            },
            &f.root,
            &NoClock,
        )
    };
    let report = |text: &str, head, forecast_head| {
        let out = successful(read(text, head, forecast_head));
        assert!(!out.payload_json.contains("private-label"));
        assert!(!out.payload_json.contains("second-choice"));
        parse_json(out.payload_json.as_bytes())
            .unwrap()
            .get("obligations")
            .unwrap()
            .clone()
    };
    let initial = report(&list, choice, p.head);
    let status = |doc: &Json, i: usize| {
        doc.get("rows").unwrap().as_array().unwrap()[i]
            .get("status")
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(
        initial.get("sha256").unwrap().as_str(),
        Some(pin.to_hex().as_str())
    );
    assert_eq!(initial.get("n_obligations").unwrap().u64(), Some(2));
    assert_eq!(initial.get("n_matched").unwrap().u64(), Some(1));
    assert_eq!(initial.get("n_unresolved_matched").unwrap().u64(), Some(1));
    assert_eq!(
        initial.get("first_gap_line").unwrap().u64(),
        Some(first.lines().count() as u64 + 1)
    );
    assert_eq!(status(&initial, 0), "matched");
    assert_eq!(status(&initial, 1), "missing_decision");
    let complete = report(&first, choice, p.head);
    assert_eq!(complete.get("n_matched"), complete.get("n_obligations"));
    assert_eq!(complete.get("first_gap_line"), Some(&Json::Null));
    for (original, replacement, expected) in [
        ("private-label", "another-site", "missing_forecast"),
        ("day", "month", "missing_forecast"),
        (REVISION, &"b".repeat(40), "revision_mismatch"),
        (claim, &format!("clm_{}", "f".repeat(32)), "claim_mismatch"),
    ] {
        assert_eq!(
            status(
                &report(&first.replace(original, replacement), choice, p.head),
                0
            ),
            expected
        );
    }
    for bad in [
        String::new(),
        first.repeat(2),
        format!("{first}extra = 1\n"),
    ] {
        assert_eq!(
            read(&bad, choice, p.head).refusal.unwrap().code,
            "FMINE-REF-107"
        );
    }

    let native = |format: &str, expected: Digest32| {
        Process::new(binary())
            .args(["decide", "journal", "show", "--journal"])
            .arg(&f.journal)
            .args(["--head", &choice.to_hex(), "--forecast-journal"])
            .arg(&p.journal)
            .args(["--forecast-head", &p.head.to_hex(), "--obligations"])
            .arg(&file)
            .args([
                "--obligations-sha256",
                &expected.to_hex(),
                "--format",
                format,
            ])
            .output()
            .unwrap()
    };
    let json = native("json", pin);
    assert!(
        json.status.success(),
        "{}",
        String::from_utf8_lossy(&json.stdout)
    );
    assert_eq!(
        json_field(
            &parse_json(&json.stdout).unwrap(),
            &["payload", "obligations"]
        ),
        &initial
    );
    let md = String::from_utf8(native("markdown", pin).stdout).unwrap();
    assert!(md.contains("Matched 1 of 2") && md.contains("missing_decision"));
    let wrong = native("json", sha256(first.as_bytes()));
    assert!(!wrong.status.success());
    assert!(
        String::from_utf8(wrong.stdout)
            .unwrap()
            .contains("FMINE-REF-505")
    );

    // DESIGN. Both the second choice and its site were absent at the original cut.
    // Adding two independent IDs with identical target and value cannot repair it.
    p.append(&register("b", "second-site"), 1300);
    p.append(&register("c", "second-site"), 1400);
    p.append(&freeze("both", "b,c"), 1500);
    assert_eq!(report(&list, choice, p.head), initial);
    let mut next = f.record(choice, "second-choice", "build");
    let Command::Record { forecasts, .. } = &mut next else {
        panic!("record")
    };
    *forecasts = Some(p.selection(&["both"]));
    let latest = head(&successful(execute_with_clock(
        &next,
        &f.root,
        &Clock(1600),
    )));
    let duplicate = report(&list, latest, p.head);
    assert_eq!(status(&duplicate, 1), "duplicate_forecast");
    assert_eq!(duplicate.get("n_matched"), initial.get("n_matched"));
    p.append(&format!("[[outcome]]\nforecast = \"a\"\nkind = \"published\"\navailable_at = \"1970-01-01T00:00:02Z\"\nvalue = \"2\"\nsource = \"synthetic:issuer\"\nvintage = \"original\"\nlocator = \"Synthetic!B1\"\nsha256 = \"{}\"\n","ab".repeat(32)), 2_000_000_020);
    let published = report(&list, latest, p.head);
    assert_eq!(
        published.get("n_unresolved_matched").unwrap().u64(),
        Some(0)
    );
    p.append(&format!("[[outcome]]\nforecast = \"a\"\nkind = \"restated\"\nsupersedes = 1\navailable_at = \"1970-01-01T00:00:03Z\"\nvalue = \"3\"\nsource = \"synthetic:issuer\"\nvintage = \"revision\"\nlocator = \"Synthetic!B1\"\nsha256 = \"{}\"\n","cd".repeat(32)), 3_000_000_020);
    let revised = report(&list, latest, p.head);
    for key in ["n_obligations", "n_matched", "sha256", "first_gap_line"] {
        assert_eq!(revised.get(key), initial.get(key));
    }
    assert_eq!(status(&revised, 1), "duplicate_forecast");
}

#[test]
fn decision_forecast_admission_enforces_clock_bounds_frozen_members_and_current_head() {
    let f = Fixture::new();
    let mut p = Predictions::new(&f.root, "prospective");
    let selection = p.selection(&["primary"]);
    let original = fs::read(&f.journal).unwrap();
    for at in [500, 620, 999_999_990, 1_000_000_000] {
        let result = execute_with_clock(&linked_record(&f, selection.clone()), &f.root, &Clock(at));
        assert_ne!(result.exit_code, 0, "{at}: {}", result.to_json());
        assert_eq!(fs::read(&f.journal).unwrap(), original);
    }
    for cohorts in [vec![], vec!["primary", "primary"], vec!["unknown"]] {
        let result = execute_with_clock(
            &linked_record(&f, p.selection(&cohorts)),
            &f.root,
            &Clock(1_000),
        );
        assert_ne!(result.exit_code, 0);
        assert_eq!(fs::read(&f.journal).unwrap(), original);
    }
    p.append("[[forecast]]\nid = \"later\"\nmodel_key = \"synthetic:later\"\noutcome_due = \"1970-01-01T00:00:01Z\"\nkind = \"empirical\"\nsamples = \"1\"\n", 700);
    let stale = execute_with_clock(&linked_record(&f, selection), &f.root, &NoClock);
    assert_ne!(stale.exit_code, 0);
    assert_eq!(fs::read(&f.journal).unwrap(), original);
    p.publish();
    let resolved = execute_with_clock(
        &linked_record(&f, p.selection(&["primary"])),
        &f.root,
        &NoClock,
    );
    assert_ne!(resolved.exit_code, 0);
    assert!(
        resolved
            .refusal
            .unwrap()
            .what
            .contains("recorded member outcome")
    );
    assert_eq!(fs::read(&f.journal).unwrap(), original);
}

#[test]
fn decision_review_rejects_uncommitted_unsaved_duplicate_and_different_history_scores() {
    let f = Fixture::new();
    let mut p = Predictions::new(&f.root, "linked");
    let recorded = successful(execute_with_clock(
        &linked_record(&f, p.selection(&["primary"])),
        &f.root,
        &Clock(1_000),
    ));
    let pin = head(&recorded);
    p.publish();
    let (primary, _) = p.assess("primary", "1970-01-01T00:00:03Z", 4_000_000_000);
    let (secondary, _) = p.assess("secondary", "1970-01-01T00:00:03Z", 4_000_000_020);
    let bytes = fs::read(&f.journal).unwrap();
    for digests in [
        vec![secondary],
        vec![Digest32([9; 32])],
        vec![primary, primary],
        vec![],
    ] {
        let rejected =
            execute_with_clock(&decision_review(&f, pin, &p, digests), &f.root, &NoClock);
        assert_ne!(rejected.exit_code, 0);
        assert_eq!(fs::read(&f.journal).unwrap(), bytes);
    }
    let other = Predictions::new(&f.root, "same-labels-other-history");
    let rejected = execute_with_clock(
        &decision_review(&f, pin, &other, vec![primary]),
        &f.root,
        &NoClock,
    );
    assert_ne!(rejected.exit_code, 0);
    assert!(rejected.refusal.unwrap().what.contains("prefix"));
    successful(execute_with_clock(
        &decision_review(&f, pin, &p, vec![primary]),
        &f.root,
        &NoClock,
    ));
}

#[test]
fn decision_review_requires_a_persisted_score_digest_and_original_complete_membership() {
    let f = Fixture::new();
    let mut p = Predictions::new(&f.root, "integrity");
    let recorded = successful(execute_with_clock(
        &linked_record(&f, p.selection(&["primary"])),
        &f.root,
        &Clock(1_000),
    ));
    let pin = head(&recorded);
    p.publish();
    let (assessment, _) = p.assess("primary", "1970-01-01T00:00:03Z", 4_000_000_000);

    // Legacy checkpoints replay, but an omitted original result digest does not certify a saved score.
    let mut forecast = Journal::open_write(&p.journal, p.head).unwrap();
    forecast.append("[[assessment]]\ncohort = \"primary\"\nas_of = \"1970-01-01T00:00:05Z\"\nselector = \"first-published\"\n", &Clock(6_000_000_000), |_, _| Ok(())).unwrap();
    p.head = forecast.head();
    drop(forecast);
    let inspected = successful(forecast_with_clock(
        &ForecastCommand::Inspect {
            journal: p.journal.clone(),
            head: Some(p.head),
        },
        &f.root,
        &NoClock,
    ));
    let inspected = parse_json(inspected.payload_json.as_bytes()).unwrap();
    let last = inspected
        .get("assessments")
        .unwrap()
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    let unbound = Digest32(
        fmine_calib::record::parse_hex32(last.get("digest").unwrap().as_str().unwrap()).unwrap(),
    );
    let rejected = execute_with_clock(
        &decision_review(&f, pin, &p, vec![unbound]),
        &f.root,
        &NoClock,
    );
    assert_ne!(rejected.exit_code, 0);
    assert!(
        rejected
            .refusal
            .unwrap()
            .what
            .contains("persisted result digest")
    );

    // Even a separately pinned, rehashed decision copy cannot replace its committed member population.
    let fields = operation_fields(&f, pin, 1);
    let mut edited = String::new();
    for (key, mut value) in fields {
        if key == "forecast_commitments_hex" {
            let bytes = (0..value.len())
                .step_by(2)
                .map(|index| u8::from_str_radix(&value[index..index + 2], 16).unwrap())
                .collect::<Vec<_>>();
            let text = String::from_utf8(bytes).unwrap();
            let members = text
                .lines()
                .find(|line| line.starts_with("members = "))
                .unwrap();
            let member = members
                .strip_prefix("members = \"")
                .unwrap()
                .split(',')
                .next()
                .unwrap();
            value = hex(text
                .replace(members, &format!("members = \"{member}\""))
                .as_bytes());
        }
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
        edited.push_str(&format!("{key} = \"{escaped}\"\n"));
    }
    let source = Journal::open_read(&f.journal, Some(pin)).unwrap();
    let mut records = source.records().to_vec();
    drop(source);
    records[1].entry = Entry::Operation(edited);
    let altered_pin = records[1].chain_head().unwrap();
    let altered = f.root.join("altered-decision.journal");
    fs::write(
        &altered,
        records
            .iter()
            .flat_map(|record| record.to_line().unwrap())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let coverage = Command::ForecastCoverage {
        obligations: None,
        journal: altered.clone(),
        head: altered_pin,
        forecast_journal: p.journal.clone(),
        forecast_head: p.head,
    };
    let refused = execute_with_clock(&coverage, &f.root, &NoClock);
    assert!(
        refused
            .refusal
            .unwrap()
            .what
            .contains("complete membership")
    );
    let mut command = decision_review(&f, pin, &p, vec![assessment]);
    let Command::Assess { journal, head, .. } = &mut command else {
        panic!("assess")
    };
    *journal = altered;
    *head = altered_pin;
    let rejected = execute_with_clock(&command, &f.root, &NoClock);
    assert_ne!(rejected.exit_code, 0);
    assert!(
        rejected
            .refusal
            .unwrap()
            .what
            .contains("complete membership")
    );
    successful(execute_with_clock(
        &decision_review(&f, pin, &p, vec![assessment]),
        &f.root,
        &NoClock,
    ));
}

#[test]
fn linked_information_choice_keeps_old_decision_bytes_and_original_policy() {
    let f = Fixture::new();
    let p = Predictions::new(&f.root, "information");
    let old = successful(execute_with_clock(
        &f.record(f.initial, "original-action", "hold"),
        &f.root,
        &Clock(200),
    ));
    let old_bytes = fs::read(&f.journal).unwrap();
    fs::write(&f.model, INFORMATION).unwrap();
    let mut command = f.information(
        head(&old),
        "buy-testwork",
        "met_test",
        PolicySelection::ExpectedValue,
    );
    let Command::Record { forecasts, .. } = &mut command else {
        panic!("record")
    };
    *forecasts = Some(p.selection(&["primary"]));
    let saved = successful(execute_with_clock(&command, &f.root, &Clock(1_000)));
    assert!(fs::read(&f.journal).unwrap().starts_with(&old_bytes));
    assert_eq!(
        operation_fields(&f, head(&saved), 1)[0].1,
        "fmine.decision-operation.v1"
    );
    assert_eq!(
        operation_fields(&f, head(&saved), 2)[0].1,
        "fmine.decision-operation.v4"
    );
    let policy = retained_policy(&f, head(&saved), 2);
    assert!(policy.contains("\"nominal_mean\":\"131200000/1\""));
    assert!(policy.contains("\"total_cost\":\"9800000/1\""));
    successful(f.show(Some(head(&saved))));
    let mut review = decision_review(&f, head(&saved), &p, vec![Digest32([9; 32])]);
    let Command::Assess { decision_id, .. } = &mut review else {
        panic!("assess")
    };
    *decision_id = "original-action".into();
    let refusal = execute_with_clock(&review, &f.root, &NoClock);
    assert_ne!(refusal.exit_code, 0);
    assert!(
        refusal
            .refusal
            .unwrap()
            .what
            .contains("cannot be attached after recording")
    );
}

#[test]
fn decision_forecast_cli_requires_complete_pins_and_read_only_review() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pin = "ab".repeat(32);
    let base = [
        "decide",
        "journal",
        "assess",
        "--journal",
        "choices",
        "--head",
        &pin,
        "--decision",
        "choice",
        "--forecast-journal",
        "predictions",
        "--forecast-head",
        &pin,
        "--assessments",
        &pin,
    ];
    let args = base.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let mut show = args[..7].to_vec();
    show[2] = "show".into();
    show.extend_from_slice(&args[9..13]);
    assert!(matches!(
        parse_args(&show, &root).unwrap().0,
        CliCommand::DecisionJournal(Command::ForecastCoverage { .. })
    ));
    for flag in ["--head", "--forecast-head", "--forecast-journal"] {
        let mut omitted = show.clone();
        let position = omitted.iter().position(|value| value == flag).unwrap();
        omitted.drain(position..position + 2);
        assert!(parse_args(&omitted, &root).is_err());
    }
    let (command, _, _) = parse_args(&args, &root).unwrap();
    assert!(matches!(
        command,
        CliCommand::DecisionJournal(Command::Assess { .. })
    ));
    for flag in ["--head", "--forecast-head", "--assessments"] {
        let mut omitted = args.clone();
        let position = omitted.iter().position(|value| value == flag).unwrap();
        omitted.drain(position..position + 2);
        assert!(parse_args(&omitted, &root).is_err());
    }
    let mut clock = args.clone();
    clock.push("--trust-host-clock".into());
    assert!(parse_args(&clock, &root).is_err());
    let record = [
        "decide",
        "journal",
        "record",
        "--journal",
        "choices",
        "--expected-head",
        &pin,
        "--model",
        "model.toml",
        "--decision",
        "choice",
        "--action",
        "hold",
        "--reason",
        "why",
        "--code-revision",
        REVISION,
        "--trust-host-clock",
        "--forecast-journal",
        "predictions",
        "--forecast-head",
        &pin,
        "--forecast-cohorts",
        "primary,secondary",
    ];
    let args = record.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert!(matches!(
        parse_args(&args, &root).unwrap().0,
        CliCommand::DecisionJournal(Command::Record {
            forecasts: Some(_),
            ..
        })
    ));
    for flag in [
        "--forecast-head",
        "--forecast-cohorts",
        "--forecast-journal",
    ] {
        let mut omitted = args.clone();
        let position = omitted.iter().position(|value| value == flag).unwrap();
        omitted.drain(position..position + 2);
        assert!(parse_args(&omitted, &root).is_err());
    }
}

#[test]
fn capital_bundle_choice_retains_complete_comparison_and_lower_ranked_human_choice() {
    let f = Fixture::new();
    let earlier = successful(execute_with_clock(
        &f.record(f.initial, "earlier-action", "hold"),
        &f.root,
        &Clock(200),
    ));
    let prior = head(&earlier);
    let old_fields = operation_fields(&f, prior, 1);
    let submitted = format!("{CAPITAL_BASE}{CAPITAL_SAFE}");
    fs::write(&f.model, &submitted).unwrap();
    let run = |args: &[&str]| {
        let output = Process::new(binary())
            .args(args)
            .args(["--workspace", f.root.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let model = f.model.to_str().unwrap();
    let ledger = f.journal.to_str().unwrap();
    let comparison = run(&["decide", "program", model, "--json"]);
    let original = parse_json(comparison.as_bytes()).unwrap();
    let actions: Vec<_> = json_field(&original, &["payload", "journal_actions"])
        .as_array()
        .unwrap()
        .iter()
        .map(|row| json_field(row, &["id"]).as_str().unwrap())
        .collect();
    assert_eq!(actions, ["bundle_00", "bundle_01", "bundle_02"]);
    // Independent known answer: risky mean = 3/4*20 - 1/4*12 = 12; safe = 8.
    let winners = json_field(
        &original,
        &["payload", "program", "summary", "feasible_winners"],
    )
    .as_array()
    .unwrap();
    assert_eq!(winners.len(), 1);
    assert_eq!(winners[0].as_str(), Some("bundle_01"));
    let recorded = run(&[
        "decide",
        "journal",
        "record",
        "--journal",
        ledger,
        "--expected-head",
        &prior.to_hex(),
        "--model",
        model,
        "--decision",
        "committee-capital-choice",
        "--action",
        "bundle_02",
        "--reason",
        "Prefer the lower-ranked constant-return bundle under this declared model",
        "--code-revision",
        REVISION,
        "--trust-host-clock",
        "--json",
    ]);
    let result = parse_json(recorded.as_bytes()).unwrap();
    let retained = json_field(&result, &["payload", "decisions"])
        .as_array()
        .unwrap()
        .to_vec();
    let snapshot = json_field(retained.last().unwrap(), &["snapshot"]);
    assert_eq!(
        json_field(snapshot, &["selected_action"]).as_str(),
        Some("bundle_02")
    );
    assert_eq!(
        json_field(snapshot, &["model", "content"]).as_str(),
        Some(submitted.as_str())
    );
    assert_eq!(
        json_field(snapshot, &["model", "sha256"]).as_str(),
        Some(sha256(submitted.as_bytes()).to_hex().as_str())
    );
    let saved = json_field(snapshot, &["artifact", "content"])
        .as_str()
        .unwrap();
    assert_eq!(saved, comparison.trim_end());
    assert_eq!(
        json_field(snapshot, &["artifact", "sha256"]).as_str(),
        Some(sha256(saved.as_bytes()).to_hex().as_str())
    );
    assert_eq!(
        json_field(snapshot, &["claim_id"]),
        json_field(&original, &["payload", "program", "claim", "id"])
    );
    assert_eq!(
        json_field(
            &parse_json(saved.as_bytes()).unwrap(),
            &["payload", "program", "summary", "choices"]
        )
        .as_array()
        .unwrap()
        .len(),
        4
    );
    let pin = Digest32(
        fmine_calib::record::parse_hex32(
            json_field(&result, &["payload", "head"]).as_str().unwrap(),
        )
        .unwrap(),
    );
    assert_eq!(operation_fields(&f, pin, 1), old_fields);
    fs::write(
        &f.model,
        submitted.replace("value = \"8\"", "value = \"9\""),
    )
    .unwrap();
    assert_ne!(run(&["decide", "program", model, "--json"]), comparison);
    fs::write(&f.model, "the source is no longer a capital model").unwrap();
    let replay = successful(f.show(Some(pin)));
    let replay = parse_json(replay.payload_json.as_bytes()).unwrap();
    assert_eq!(
        json_field(&replay, &["decisions"]).as_array().unwrap(),
        retained.as_slice()
    );
}

#[test]
fn capital_choice_replays_exact_card_in_a_deep_workspace() {
    let f = Fixture::new();
    let deep = f.root.join("portfolio-review-".repeat(12));
    fs::create_dir(&deep).unwrap();
    let earlier = successful(execute_with_clock(
        &f.record(f.initial, "earlier-action", "hold"),
        &deep,
        &Clock(200),
    ));
    let prior = head(&earlier);
    let old_fields = operation_fields(&f, prior, 1);
    assert!(
        old_fields
            .iter()
            .any(|(key, value)| { key == "model_path" && value == f.model.to_str().unwrap() })
    );
    assert_eq!(old_fields[0].1, "fmine.decision-operation.v1");
    let prefix = fs::read(&f.journal).unwrap();
    let model = deep.join("model.toml");
    let submitted = format!("{CAPITAL_BASE}{CAPITAL_STRESS}");
    fs::write(&model, &submitted).unwrap();

    let run = |workspace: &Path, args: &[&str]| {
        let output = Process::new(binary())
            .args(args)
            .arg("--workspace")
            .arg(workspace)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let recorded = run(
        &deep,
        &[
            "decide",
            "journal",
            "record",
            "--journal",
            f.journal.to_str().unwrap(),
            "--expected-head",
            &prior.to_hex(),
            "--model",
            model.to_str().unwrap(),
            "--decision",
            "deep-capital-review",
            "--action",
            "bundle_00",
            "--reason",
            "Retain cash under the stated robust tail constraint",
            "--code-revision",
            REVISION,
            "--trust-host-clock",
            "--json",
        ],
    );
    let output = parse_json(recorded.as_bytes()).unwrap();
    let records = json_field(&output, &["payload", "decisions"])
        .as_array()
        .unwrap();
    assert_eq!(records.len(), 2);
    let snapshot = json_field(&records[1], &["snapshot"]);
    assert_eq!(
        json_field(snapshot, &["selected_action"]).as_str(),
        Some("bundle_00")
    );
    assert_eq!(
        json_field(snapshot, &["model", "path"]).as_str(),
        model.to_str()
    );
    assert_eq!(
        json_field(snapshot, &["model", "content"]).as_str(),
        Some(submitted.as_str())
    );
    assert_eq!(
        json_field(snapshot, &["model", "sha256"]).as_str(),
        Some(sha256(submitted.as_bytes()).to_hex().as_str())
    );

    let comparison = run(&deep, &["decide", "program", "model.toml", "--json"]);
    assert_eq!(
        json_field(snapshot, &["artifact", "content"]).as_str(),
        Some(comparison.trim_end())
    );

    let pin = Digest32(
        fmine_calib::record::parse_hex32(
            json_field(&output, &["payload", "head"]).as_str().unwrap(),
        )
        .unwrap(),
    );
    assert_eq!(operation_fields(&f, pin, 1), old_fields);
    let fields = operation_fields(&f, pin, 2);
    assert_eq!(fields[0].1, "fmine.decision-operation.v6");
    assert!(fields.iter().any(|(key, _)| key == "card_lz4_hex"));
    let saved = Journal::open_read(&f.journal, Some(pin)).unwrap();
    let mut last = saved.records()[2].clone();
    drop(saved);
    let Entry::Operation(operation) = &mut last.entry else {
        panic!("retained compressed operation");
    };
    let (_, card_digest) = fields.iter().find(|(key, _)| key == "card_sha256").unwrap();
    *operation = operation.replacen(card_digest, &"a".repeat(64), 1);
    let corrupt = deep.join("altered-card-digest.journal");
    let mut rebuilt = prefix.clone();
    rebuilt.extend(last.to_line().unwrap());
    fs::write(&corrupt, rebuilt).unwrap();
    let result = execute_with_clock(
        &Command::Show {
            journal: corrupt,
            head: Some(last.chain_head().unwrap()),
        },
        &deep,
        &NoClock,
    );
    let refusal = result.refusal.unwrap();
    assert_eq!(refusal.code, "FMINE-REF-505");
    assert!(refusal.what.contains("retained card_sha256 differs"));
    assert!(fs::read(&f.journal).unwrap().starts_with(&prefix));
    fs::write(&model, "the live worksheet has been replaced").unwrap();
    let replay = successful(f.show(Some(pin)));
    let replay = parse_json(replay.payload_json.as_bytes()).unwrap();
    assert_eq!(
        json_field(&replay, &["decisions"]).as_array().unwrap(),
        records
    );
}

#[test]
fn capital_bundle_journal_enforces_declared_limits_without_inventing_a_policy() {
    let f = Fixture::new();
    let submitted = format!("{CAPITAL_BASE}{CAPITAL_SAFE}");
    fs::write(&f.model, &submitted).unwrap();
    for action in ["bundle_ff", "bundle_03"] {
        // The first id is absent; the second spends 200 against the 100 budget.
        f.refuses_without_append(
            &f.record(f.initial, "invalid-bundle", action),
            300,
            "FMINE-REF-105",
        );
    }
    let downside = CAPITAL_BASE.replace("value = \"-12\"", "value = \"-24\"");
    fs::write(&f.model, downside).unwrap();
    // Worst half: (-24/4 + 20/4) / (1/2) = -2, so signed loss 2 exceeds zero.
    f.refuses_without_append(
        &f.record(f.initial, "tail-breach", "bundle_01"),
        300,
        "FMINE-REF-105",
    );
    let liquidity = format!(
        r#"{CAPITAL_BASE}
[[funding]]
cash_period = "2030-01-01/2030-12-31"
cash_basis = "Synthetic cash envelope before the selected investment"
minimum_cash = "10"

[[available_cash]]
state = "good"
value = "100"

[[available_cash]]
state = "bad"
value = "100"

[[cash_requirement]]
candidate = "risky"
state = "good"
value = "80"

[[cash_requirement]]
candidate = "risky"
state = "bad"
value = "95"
"#
    );
    fs::write(&f.model, liquidity).unwrap();
    f.refuses_without_append(
        &f.record(f.initial, "cash-breach", "bundle_01"),
        300,
        "FMINE-REF-105",
    );
    for needs_reviewed_id in [
        KPI_PORTFOLIO,
        include_str!("../../../tests/capital/staged_permit.toml"),
    ] {
        fs::write(&f.model, needs_reviewed_id).unwrap();
        f.refuses_without_append(
            &f.record(f.initial, "policy-not-a-bundle", "bundle_00"),
            300,
            "FMINE-REF-105",
        );
    }
    let stressed = format!("{CAPITAL_BASE}{CAPITAL_STRESS}");
    fs::write(&f.model, stressed).unwrap();
    // The nominally winning bundle passes the nominal tail limit, but moving a quarter of
    // probability to bad makes its worst-half signed loss 12. Hold passes at equality.
    f.refuses_without_append(
        &f.record(f.initial, "robust-tail-breach", "bundle_01"),
        300,
        "FMINE-REF-105",
    );
    let held = successful(execute_with_clock(
        &f.record(f.initial, "retain-cash", "bundle_00"),
        &f.root,
        &Clock(300),
    ));
    let record = parse_json(held.payload_json.as_bytes()).unwrap();
    let snapshot = json_field(&record, &["decisions"]).as_array().unwrap();
    let artifact = json_field(&snapshot[0], &["snapshot", "artifact", "content"])
        .as_str()
        .unwrap();
    let artifact = parse_json(artifact.as_bytes()).unwrap();
    let available = json_field(&artifact, &["payload", "journal_actions"])
        .as_array()
        .unwrap();
    assert_eq!(available.len(), 1);
    assert_eq!(
        json_field(&available[0], &["id"]).as_str(),
        Some("bundle_00")
    );
    assert!(
        json_field(&artifact, &["payload", "program", "summary", "robustness"])
            .get("robust_tail_rejections")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id.as_str() == Some("bundle_01"))
    );
}

#[test]
fn capital_bundle_journal_refuses_oversize_complete_receipts_without_append() {
    let f = Fixture::new();
    let submitted = format!(
        "{CAPITAL_BASE}#{}\n",
        "x".repeat(32_000 - CAPITAL_BASE.len() - 2)
    );
    assert_eq!(submitted.len(), 32_000);
    fs::write(&f.model, submitted).unwrap();
    let before = fs::read(&f.journal).unwrap();
    let result = execute_with_clock(
        &f.record(f.initial, "oversize-comparison", "bundle_00"),
        &f.root,
        &Clock(300),
    );
    assert_ne!(result.exit_code, 0);
    assert_eq!(result.refusal.as_ref().unwrap().code, "FMINE-REF-107");
    assert!(
        result
            .refusal
            .as_ref()
            .unwrap()
            .what
            .contains("65536-byte journal operation limit")
    );
    assert_eq!(fs::read(&f.journal).unwrap(), before);
    successful(f.show(Some(f.initial)));
}
