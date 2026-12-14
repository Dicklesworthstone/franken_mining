//! Invented technical reports exercise the real two-reader admission and durable writer.
//! Source bytes are synthetic controls, not PDF extraction or evidence about an issuer.

#![allow(clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_calib::record::{parse_hex32, parse_utc};
use fmine_claim::forecast_journal::{Entry, Record, validate_chain};
use fmine_cli::decision_journal::{self, Choice, Command as Decision, ForecastSelection};
use fmine_cli::forecast_journal::{Command, execute_with_clock};
use fmine_cli::{CliCommand, Envelope, parse_args};
use fmine_core::{Digest32, hash::sha256};
use fmine_io::forecast::{Journal, encode_hex_field};
use fmine_runtime::{ClockError, WallClock};

const RULE: &str = "technical-report-assumptions/v1";
const REGISTER: &str = "2029-06-02T00:00:00Z";
const FREEZE: &str = "2029-06-03T00:00:00Z";
const START: &str = "2030-01-01T00:00:00Z";
const END: &str = "2031-01-01T00:00:00Z";
const RESOLVE: &str = "2031-02-01T00:00:00Z";
const CUT: &str = "2031-02-02T00:00:00Z";
const SECOND: i64 = 1_000_000_000;
static NEXT: AtomicU64 = AtomicU64::new(0);

struct FixedClock(i64);
impl WallClock for FixedClock {
    fn now_ns(&self) -> Result<i64, ClockError> {
        Ok(self.0)
    }
}
fn ns(value: &str) -> i64 {
    parse_utc(value).expect("fixture UTC") * SECOND
}
fn string_field<'a>(json: &'a str, key: &str) -> &'a str {
    json.split_once(&format!("\"{key}\":\""))
        .unwrap_or_else(|| panic!("missing {key}: {json}"))
        .1
        .split('"')
        .next()
        .expect("scalar string")
}
fn digest(json: &str, key: &str) -> Digest32 {
    Digest32(parse_hex32(string_field(json, key)).expect("canonical digest"))
}
fn assessment(json: &str) -> &str {
    json.split_once("\"assessment\":")
        .expect("assessment")
        .1
        .split_once(",\"checkpoints\":")
        .expect("checkpoint boundary")
        .0
}
fn refused(envelope: &Envelope, code: &str) {
    assert_ne!(envelope.exit_code, 0, "{envelope:?}");
    assert_eq!(
        envelope.refusal.as_ref().expect("typed refusal").code,
        code,
        "{envelope:?}"
    );
}

struct Fixture {
    root: PathBuf,
    path: PathBuf,
    head: Digest32,
    request: usize,
}
impl Fixture {
    fn new(skew: u64) -> Self {
        let root = loop {
            let candidate = std::env::temp_dir().join(format!(
                "fmine-report-assumptions-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&candidate) {
                Ok(()) => break candidate,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!(
                    "cannot reserve report-assumption fixture directory {}: {error}",
                    candidate.display()
                ),
            }
        };
        for dir in ["corpus", "registries/sources", "registries/transcriptions"] {
            fs::create_dir_all(root.join(dir)).expect("fixture directory");
        }
        let mut registry = String::from(
            "schema = \"fmine.sources.v1\"\nissuer = \"synthetic\"\ncorpus_dir = \"corpus\"\nretrieved_utc = \"2031-02-01T00:00:00Z\"\nurl_prefix = \"https://example.invalid/\"\n",
        );
        for (file, kind, date) in [
            ("Technical.pdf", "technical_report", "2029-01-01"),
            ("Point.pdf", "technical_report", "2029-01-01"),
            ("Outcome.pdf", "mda", "2031-01-15"),
        ] {
            let bytes = format!("Invented source control: {file}; not an issuer PDF.");
            fs::write(root.join("corpus").join(file), &bytes).expect("source bytes");
            writeln!(registry, "\n[[document]]\nfile = \"{file}\"\ndir = \"corpus\"\nkind = \"{kind}\"\nurl = \"https://example.invalid/{file}\"\nurl_basis = \"W1 table\"\npublished_at = \"{date}\"\npublished_at_basis = \"FACT: synthetic declared publication\"\npages = 1\nbytes = {}\nsha256 = \"{}\"", bytes.len(), sha256(bytes.as_bytes()).to_hex()).expect("format synthetic document registry");
        }
        registry.push_str("\n[[subject]]\nname = \"Example Mine\"\n");
        fs::write(root.join("registries/sources/synthetic.toml"), registry)
            .expect("write synthetic source registry");
        let mut fixture = Self {
            path: root.join("history.journal"),
            root,
            head: Digest32::default(),
            request: 0,
        };
        fixture.readings("125", "usd_per_oz", "2030FY", false);
        fixture.ok(
            Command::Init {
                journal: fixture.path.clone(),
                cell_id: "synthetic-assumptions".into(),
                clock_skew_ns: skew,
            },
            ns("2029-06-01T00:00:00Z"),
        );
        fixture
    }
    fn readings(&self, outcome: &str, unit: &str, period: &str, disagreement: bool) {
        let mut rows =
            String::from("schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n");
        for (file, token) in [
            ("Technical.pdf", "100 - 120"),
            ("Point.pdf", "110"),
            ("Outcome.pdf", outcome),
        ] {
            let hash = sha256(
                &fs::read(self.root.join("corpus").join(file))
                    .expect("read synthetic document bytes"),
            )
            .to_hex();
            for reader in ["reader-a", "reader-b"] {
                let actual = file == "Outcome.pdf";
                let token = if disagreement && actual && reader == "reader-b" {
                    "126"
                } else {
                    token
                };
                let (unit, period) = if actual {
                    (unit, period)
                } else {
                    ("usd_per_oz", "2030FY")
                };
                writeln!(rows, "\n[[entry]]\ndoc = \"{file}\"\ndoc_sha256 = \"{hash}\"\npage = 1\ntable = \"Invented costs\"\nrow = \"Example Mine\"\ncol = \"Cost\"\ntoken = \"{token}\"\nquantity = \"cost\"\nunit = \"{unit}\"\nbasis = \"100%\"\nperiod = \"{period}\"\nreader = \"{reader}\"").expect("format synthetic reader entry");
            }
        }
        fs::write(
            self.root.join("registries/transcriptions/synthetic.toml"),
            rows,
        )
        .expect("write synthetic transcription registry");
    }
    fn run(&self, command: &Command, at: i64) -> Envelope {
        execute_with_clock(command, &self.root, &FixedClock(at))
    }
    fn ok(&mut self, command: Command, at: i64) -> String {
        let envelope = self.run(&command, at);
        assert_eq!(envelope.exit_code, 0, "{envelope:?}");
        self.head = digest(&envelope.payload_json, "head");
        envelope.payload_json
    }
    fn write(&mut self, text: &str) -> PathBuf {
        let path = self.root.join(format!("request-{}.toml", self.request));
        self.request += 1;
        fs::write(&path, text).expect("fixture declaration");
        path
    }
    fn input(alias: &str, document: &str) -> String {
        format!(
            "schema = \"fmine.report-assumption.v1\"\n[[assumption]]\nid = \"{alias}\"\nissuer = \"synthetic\"\ndocument = \"{document}\"\nquantity = \"cost\"\nsubject = \"Example Mine\"\nperiod = \"2030FY\"\nunit = \"usd_per_oz\"\nbasis = \"100%\"\nphysical_start = \"{START}\"\nphysical_end = \"{END}\"\noutcome_document = \"Outcome.pdf\"\noutcome_quantity = \"cost\"\nauthor_role = \"analyst-role\"\nlane = \"synthetic\"\n"
        )
    }
    fn register(&mut self, alias: &str, document: &str) -> Command {
        let input = self.write(&Self::input(alias, document));
        Command::RegisterAssumption {
            journal: self.path.clone(),
            head: self.head,
            input,
        }
    }
    fn cohort(members: &str) -> String {
        format!(
            "[[cohort]]\nname = \"assumptions\"\nmembers = \"{members}\"\nresolution_rule = \"{RULE}\"\neligible_sources = \"synthetic\"\nalpha = \"0.2\"\nmin_calibration_n = 35\noutcome_lo = \"0\"\noutcome_hi = \"1000\"\n"
        )
    }
    fn freeze(&mut self, text: &str) -> Command {
        let request = self.write(text);
        Command::Freeze {
            journal: self.path.clone(),
            head: self.head,
            request,
        }
    }
    fn resolve(&self, alias: &str) -> Command {
        Command::ResolveAssumption {
            journal: self.path.clone(),
            head: self.head,
            forecast: alias.into(),
        }
    }
    fn inspect(&self) -> String {
        let envelope = self.run(
            &Command::Inspect {
                journal: self.path.clone(),
                head: Some(self.head),
            },
            0,
        );
        assert_eq!(envelope.exit_code, 0, "{envelope:?}");
        envelope.payload_json
    }
    fn refuse(&self, command: &Command, at: i64, code: &str) {
        let before = fs::read(&self.path).expect("journal bytes before refusal");
        refused(&self.run(command, at), code);
        assert_eq!(
            fs::read(&self.path).expect("journal bytes after refusal"),
            before,
            "refusal cannot append history"
        );
        assert_eq!(digest(&self.inspect(), "head"), self.head);
    }
    fn registered(&mut self) {
        let command = self.register("range", "Technical.pdf");
        self.ok(command, ns(REGISTER));
        let command = self.freeze(&Self::cohort("range"));
        self.ok(command, ns(FREEZE));
    }
}

#[test]
fn source_bound_points_and_ranges_freeze_resolve_and_replay_without_invented_probability() {
    let mut f = Fixture::new(0);
    for (verb, flag, value, expected) in [
        (
            "register-assumption",
            "--input",
            "assumption.toml",
            Command::RegisterAssumption {
                journal: f.path.clone(),
                head: f.head,
                input: "assumption.toml".into(),
            },
        ),
        (
            "resolve-assumption",
            "--forecast",
            "range",
            f.resolve("range"),
        ),
    ] {
        let args = [
            "forecast",
            "journal",
            verb,
            "--journal",
            f.path.to_str().expect("fixture journal path is UTF-8"),
            "--head",
            &f.head.to_hex(),
            flag,
            value,
            "--trust-host-clock",
        ]
        .map(str::to_string);
        let (routed, _, root) = parse_args(&args, &f.root).expect("assumption CLI route");
        assert_eq!(routed, CliCommand::ForecastJournal(expected));
        assert_eq!(root, f.root);
    }
    for (alias, document) in [("range", "Technical.pdf"), ("point", "Point.pdf")] {
        let command = f.register(alias, document);
        let saved = f.ok(command, ns(REGISTER));
        let payload = if alias == "range" {
            "\"lo\":100,\"hi\":120,\"nominal\":null"
        } else {
            "\"lo\":110,\"hi\":110,\"nominal\":null"
        };
        assert!(saved.contains(payload), "{saved}");
        assert!(saved.contains("\"probability_level\":null"));
        assert!(saved.contains("reader-a,reader-b"));
        assert!(saved.contains(RULE));
    }
    let command = f.freeze(&Fixture::cohort("range, point"));
    f.ok(command, ns(FREEZE));
    f.ok(f.resolve("range"), ns(RESOLVE));
    let result = f.ok(
        Command::Assess {
            journal: f.path.clone(),
            head: f.head,
            cohort: "assumptions".into(),
            as_of: CUT.into(),
            selector: "first-published".into(),
            expected_digest: None,
        },
        ns(CUT),
    );
    assert!(
        result.contains("\"n_members\":2,\"n_resolved\":1,\"n_unresolved\":1"),
        "{result}"
    );
    assert!(result.contains("Outcome.pdf"));
    assert!(result.contains("\"printed_token\":\"125\""));
    // Descriptive penalty: width 20 + (2 / alpha 0.2) * miss 5 = 70.
    assert!(
        assessment(&result).contains("\"interval_score\":{\"n_scored\":1,\"observed_mean\":70")
    );
    assert!(assessment(&result).contains("\"calibration_flag\":\"descriptive\""));
    let checkpoint = digest(assessment(&result), "digest");
    let report = f.run(
        &Command::Report {
            journal: f.path.clone(),
            head: Some(f.head),
            assessment: checkpoint,
            provenance: None,
            timestamp: None,
        },
        0,
    );
    assert_eq!(report.exit_code, 0, "{report:?}");
    assert_eq!(assessment(&report.payload_json), assessment(&result));
    let retained = f.inspect();
    fs::write(
        f.root.join("corpus/Technical.pdf"),
        "changed after admission",
    )
    .expect("change admitted document to test retained replay");
    fs::write(
        f.root.join("registries/transcriptions/synthetic.toml"),
        "unreadable now",
    )
    .expect("replace current registry with unreadable fixture");
    assert_eq!(
        f.inspect(),
        retained,
        "replay verifies retained admissions, not mutable files"
    );
}

#[test]
fn explicit_multi_year_support_retains_source_period_bounds_and_unstated_probability() {
    let mut f = Fixture::new(0);
    let end = "2032-01-01T00:00:00Z";
    let period = format!("UTC [{START},{end})");
    let readings = f.root.join("registries/transcriptions/synthetic.toml");
    let text = fs::read_to_string(&readings)
        .expect("read multi-year transcription fixture")
        .replace("2030FY", &period);
    fs::write(readings, text).expect("write exact multi-year source period");
    let sources = f.root.join("registries/sources/synthetic.toml");
    let text = fs::read_to_string(&sources)
        .expect("read multi-year publication registry")
        .replace("2031-01-15", "2032-01-15")
        .replace("2031-02-01", "2032-02-01");
    fs::write(sources, text).expect("write later multi-year outcome publication");
    let text = Fixture::input("lom", "Technical.pdf")
        .replace("2030FY", &period)
        .replace(END, end);

    // Keep the source period unchanged while changing only the declared physical end.
    let bad = text.replace(
        &format!("physical_end = \"{end}\""),
        "physical_end = \"2032-01-02T00:00:00Z\"",
    );
    let input = f.write(&bad);
    f.refuse(
        &Command::RegisterAssumption {
            journal: f.path.clone(),
            head: f.head,
            input,
        },
        ns(REGISTER),
        "FMINE-REF-107",
    );
    let input = f.write(&text);
    let admitted = f.ok(
        Command::RegisterAssumption {
            journal: f.path.clone(),
            head: f.head,
            input,
        },
        ns(REGISTER),
    );
    assert!(admitted.contains("\"lo\":100,\"hi\":120,\"nominal\":null"));
    assert!(admitted.contains("\"probability_level\":null"));
    assert!(admitted.contains(&format!("\"period\":\"{period}\"")));
    assert!(admitted.contains(&format!("\"outcome_due_ns\":{}", ns(end))));

    let command = f.freeze(&Fixture::cohort("lom"));
    f.ok(command, ns(FREEZE));
    f.ok(f.resolve("lom"), ns("2032-02-01T00:00:00Z"));
    let cut = "2032-02-02T00:00:00Z";
    let scored = f.ok(
        Command::Assess {
            journal: f.path.clone(),
            head: f.head,
            cohort: "assumptions".into(),
            as_of: cut.into(),
            selector: "first-published".into(),
            expected_digest: None,
        },
        ns(cut),
    );
    assert!(scored.contains("\"n_members\":1,\"n_resolved\":1,\"n_unresolved\":0"));
    assert!(scored.contains("\"published_at\":\"2032-01-15\""));
    assert!(
        assessment(&scored).contains("\"interval_score\":{\"n_scored\":1,\"observed_mean\":70")
    );
    assert!(assessment(&scored).contains("\"calibration_flag\":\"descriptive\""));
}

#[test]
fn source_failures_and_mismatched_declarations_never_append_a_forecast() {
    for case in 0..8 {
        let mut f = Fixture::new(0);
        let mut input = Fixture::input("range", "Technical.pdf");
        match case {
            0 => fs::write(f.root.join("corpus/Technical.pdf"), "altered")
                .expect("alter assumption source bytes"),
            1 => {
                let path = f.root.join("registries/sources/synthetic.toml");
                let text = fs::read_to_string(&path)
                    .expect("read source location fixture")
                    .replacen("\ndir = \"corpus\"\n", "\ndir = \"absent\"\n", 1);
                fs::write(path, text).expect("point source registry at missing document");
            }
            2 => {
                let path = f.root.join("registries/transcriptions/synthetic.toml");
                let text = fs::read_to_string(&path)
                    .expect("read agreement fixture")
                    .replacen("token = \"100 - 120\"", "token = \"100 - 130\"", 1);
                fs::write(path, text).expect("write conflicting source reading");
            }
            3 => input = input.replace("usd_per_oz", "kt"),
            4 => input = input.replace("2030FY", "2031FY"),
            5 => input = input.replace(END, "2030-12-31T00:00:00Z"),
            6 => input.push_str("nominal = \"0.8\"\n"),
            _ => input = input.replace("Technical.pdf", "Outcome.pdf"),
        }
        let input = f.write(&input);
        let command = Command::RegisterAssumption {
            journal: f.path.clone(),
            head: f.head,
            input,
        };
        f.refuse(
            &command,
            ns(REGISTER),
            match case {
                0 => "FMINE-REF-505",
                1 => "FMINE-REF-506",
                2 => "FMINE-REF-202",
                _ => "FMINE-REF-107",
            },
        );
    }
}

#[test]
fn frozen_rule_issuer_and_supplied_outcome_cannot_bypass_source_resolution() {
    let mut f = Fixture::new(0);
    let command = f.register("range", "Technical.pdf");
    f.ok(command, ns(REGISTER));
    for wrong in [
        Fixture::cohort("range").replace(RULE, "supplied"),
        Fixture::cohort("range").replace(
            "eligible_sources = \"synthetic\"",
            "eligible_sources = \"other\"",
        ),
    ] {
        let command = f.freeze(&wrong);
        f.refuse(&command, ns(FREEZE), "FMINE-REF-107");
    }
    let command = f.freeze(&Fixture::cohort("range"));
    f.ok(command, ns(FREEZE));
    let text = format!(
        "[[outcome]]\nforecast = \"range\"\nkind = \"published\"\navailable_at = \"2031-01-16T00:00:00Z\"\nvalue = \"999\"\nsource = \"synthetic\"\nvintage = \"Outcome.pdf\"\nlocator = \"invented\"\nsha256 = \"{}\"\n",
        "a".repeat(64)
    );
    let request = f.write(&text);
    f.refuse(
        &Command::Outcome {
            journal: f.path.clone(),
            head: f.head,
            request,
        },
        ns(RESOLVE),
        "FMINE-REF-107",
    );
    f.ok(f.resolve("range"), ns(RESOLVE));
    f.refuse(&f.resolve("range"), ns(CUT), "FMINE-REF-507");
}

#[test]
fn outcome_bytes_readers_unit_period_and_finite_point_are_checked_against_the_frozen_target() {
    for case in 0..6 {
        let mut f = Fixture::new(0);
        f.registered();
        match case {
            0 => fs::write(f.root.join("corpus/Outcome.pdf"), "altered outcome")
                .expect("alter outcome source bytes"),
            1 => f.readings("125", "kt", "2030FY", false),
            2 => f.readings("125", "usd_per_oz", "2031FY", false),
            3 => f.readings("125", "usd_per_oz", "2030FY", true),
            4 => f.readings("125 - 130", "usd_per_oz", "2030FY", false),
            _ => {
                let path = f.root.join("registries/sources/synthetic.toml");
                let text = fs::read_to_string(&path)
                    .expect("read outcome publication fixture")
                    .replace("2031-01-15", "2030-12-30");
                fs::write(path, text).expect("write premature outcome publication");
            }
        }
        f.refuse(
            &f.resolve("range"),
            ns(RESOLVE),
            match case {
                0 => "FMINE-REF-505",
                3 => "FMINE-REF-202",
                5 => "FMINE-REF-206",
                _ => "FMINE-REF-107",
            },
        );
    }
}

#[test]
fn both_clock_bounds_protect_registration_freeze_and_resolution() {
    let mut f = Fixture::new(2 * SECOND as u64);
    let command = f.register("range", "Technical.pdf");
    f.refuse(&command, ns(START) - SECOND, "FMINE-REF-206");
    f.ok(command, ns(REGISTER));
    let command = f.freeze(&Fixture::cohort("range"));
    f.refuse(&command, ns(START) - SECOND, "FMINE-REF-107");
    f.ok(command, ns(FREEZE));
    f.refuse(
        &f.resolve("range"),
        ns("2031-01-16T00:00:01Z"),
        "FMINE-REF-206",
    );
    f.ok(f.resolve("range"), ns("2031-01-16T00:00:02Z"));
}

fn write_rechained(path: &Path, records: &mut [Record]) -> Digest32 {
    let mut previous = Digest32::default();
    for record in records.iter_mut() {
        record.previous = previous;
        previous = record
            .chain_head()
            .expect("recompute negative fixture head");
    }
    validate_chain(records).expect("negative fixture has a valid byte chain");
    let bytes: Vec<_> = records
        .iter()
        .flat_map(|r| r.to_line().expect("encode negative fixture record"))
        .collect();
    fs::write(path, bytes).expect("write rechained negative fixture");
    previous
}

fn linked_decision(f: &mut Fixture) -> (PathBuf, Decision) {
    let journal = f.root.join("decisions.journal");
    let init = Decision::Init {
        journal: journal.clone(),
        cell_id: "synthetic".into(),
        clock_skew_ns: 10,
    };
    let created = decision_journal::execute_with_clock(&init, &f.root, &FixedClock(ns(FREEZE)));
    let record = Decision::Record {
        journal: journal.clone(),
        expected_head: digest(&created.payload_json, "head"),
        model: f.write(include_str!("../../../tests/decisions/expansion.toml")),
        expected_card_sha256: None,
        decision_id: "expand".into(),
        choice: Choice::ActNow("build".into()),
        rationale: "Compare the frozen cost range".into(),
        code_revision: "a".repeat(40),
        forecasts: Some(ForecastSelection {
            journal: f.path.clone(),
            head: f.head,
            cohorts: vec!["assumptions".into()],
        }),
    };
    (journal, record)
}

#[test]
fn report_obligations_bind_retained_sources_and_reject_copied_labels() {
    let mut f = Fixture::new(0);
    f.registered();
    let registered = f.inspect();
    let model = string_field(&registered, "model_key");
    let source = string_field(&registered, "source_sha256");
    let target = format!(
        "model_key = \"{model}\"\nfamily = \"{RULE}\"\nauthor_role = \"analyst-role\"\ndomain = \"100%\"\nhorizon = \"2030FY\"\nsite = \"Example Mine\"\nquantity = \"cost\"\nunit = \"usd_per_oz\"\noutcome_due = \"{END}\"\n"
    );
    let mut copy = Fixture::new(0);
    let request = copy.write(&format!(
        "[[forecast]]\nid = \"range\"\n{target}kind = \"interval\"\nlo = \"100\"\nhi = \"120\"\n"
    ));
    copy.ok(
        Command::Register {
            journal: copy.path.clone(),
            head: copy.head,
            request,
        },
        ns(REGISTER),
    );
    let freeze = copy.freeze(&Fixture::cohort("range"));
    copy.ok(freeze, ns(FREEZE));

    for (fixture, admitted) in [(&mut f, true), (&mut copy, false)] {
        let (journal, record) = linked_decision(fixture);
        let saved = decision_journal::execute_with_clock(
            &record,
            &fixture.root,
            &FixedClock(ns(START) - 11),
        );
        assert_eq!(saved.exit_code, 0, "{saved:?}");
        let claim = string_field(&saved.payload_json, "claim_id");
        let base = format!(
            "[[obligation]]\ndecision_id = \"expand\"\ncode_revision = \"{}\"\nclaim_id = \"{claim}\"\n{target}",
            "a".repeat(40)
        );
        let read = |text: &str| {
            let path = fixture.root.join("expected.toml");
            fs::write(&path, text).expect("synthetic list");
            let cmd = Decision::ForecastCoverage {
                journal: journal.clone(),
                head: digest(&saved.payload_json, "head"),
                forecast_journal: fixture.path.clone(),
                forecast_head: fixture.head,
                obligations: Some(decision_journal::ObligationList {
                    path,
                    pin: sha256(text.as_bytes()),
                    timestamp: None,
                }),
            };
            decision_journal::execute_with_clock(&cmd, &fixture.root, &FixedClock(0))
        };
        refused(&read(&base), "FMINE-REF-107");
        let required = format!("{base}physical_start = \"{START}\"\n");
        let pinned = format!("{required}assumption_source_sha256 = \"{source}\"\n");
        let out = read(&pinned);
        assert_eq!(out.exit_code, 0, "{out:?}");
        if !admitted {
            assert!(out.payload_json.contains("\"status\":\"missing_forecast\""));
            assert!(!out.payload_json.contains("report_assumption"));
            continue;
        }
        assert!(out.payload_json.contains("\"n_matched\":1"));
        assert!(
            out.payload_json
                .contains("\"source_bytes_reverified\":false")
        );
        assert!(out.payload_json.contains("\"lane\":\"synthetic\""));
        assert!(!out.payload_json.contains("Technical.pdf"));
        for key in [
            "source_claim_id",
            "source_sha256",
            "input_sha256",
            "sources_sha256",
            "transcriptions_sha256",
        ] {
            assert_eq!(
                string_field(&out.payload_json, key),
                string_field(&registered, key)
            );
        }
        assert!(
            out.rendered_markdown
                .as_deref()
                .expect("source table")
                .contains(source)
        );
        assert!(read(&required).payload_json.contains("\"n_matched\":1"));
        let wrong = read(&pinned.replace(source, &"ff".repeat(32)));
        assert!(
            wrong
                .payload_json
                .contains("\"status\":\"assumption_source_mismatch\"")
        );
        assert!(wrong.payload_json.contains("\"n_matched\":0"));
        assert!(wrong.payload_json.contains("\"n_obligations\":1"));
        fs::write(
            fixture.root.join("corpus/Technical.pdf"),
            b"changed synthetic control",
        )
        .expect("changed source");
        assert_eq!(read(&pinned).payload_json, out.payload_json);
    }
}

#[test]
fn decision_links_must_precede_report_support_even_on_legacy_replay() {
    let mut f = Fixture::new(0);
    f.registered();
    let (journal, record) = linked_decision(&mut f);
    let bytes = || {
        (
            fs::read(&journal).expect("choices"),
            fs::read(&f.path).expect("forecasts"),
        )
    };
    let before = bytes();
    for at in [ns(START) - 10, ns(START) + SECOND] {
        refused(
            &decision_journal::execute_with_clock(&record, &f.root, &FixedClock(at)),
            "FMINE-REF-206",
        );
        assert_eq!(bytes(), before);
    }
    let timely = ns(START) - 11;
    let saved = decision_journal::execute_with_clock(&record, &f.root, &FixedClock(timely));
    assert_eq!(saved.exit_code, 0, "{saved:?}");
    let pin = digest(&saved.payload_json, "head");
    let records = Journal::open_read(&journal, Some(pin))
        .expect("linked choice")
        .records()
        .to_vec();
    f.ok(f.resolve("range"), ns(RESOLVE));
    let result = f.ok(
        Command::Assess {
            journal: f.path.clone(),
            head: f.head,
            cohort: "assumptions".into(),
            as_of: CUT.into(),
            selector: "first-published".into(),
            expected_digest: None,
        },
        ns(CUT),
    );
    let score = digest(assessment(&result), "digest");
    let review = |path: &Path, head, error: Option<&str>| {
        for command in [
            Decision::ForecastCoverage {
                obligations: None,
                journal: path.into(),
                head,
                forecast_journal: f.path.clone(),
                forecast_head: f.head,
            },
            Decision::Assess {
                journal: path.into(),
                head,
                decision_id: "expand".into(),
                forecast_journal: f.path.clone(),
                forecast_head: f.head,
                assessments: vec![score],
            },
        ] {
            let read = decision_journal::execute_with_clock(&command, &f.root, &FixedClock(0));
            if let Some(code) = error {
                refused(&read, code);
                assert_eq!(read.payload_json, "null");
            } else {
                assert_eq!(read.exit_code, 0, "{read:?}");
                if matches!(command, Decision::ForecastCoverage { .. }) {
                    assert_eq!(
                        string_field(&read.payload_json, "prospective_until_ns"),
                        ns(START).to_string()
                    );
                    assert_eq!(
                        string_field(&read.payload_json, "outcome_due_ns"),
                        ns(END).to_string()
                    );
                    assert!(!read.payload_json.contains("Technical.pdf"));
                    assert!(
                        read.rendered_markdown
                            .expect("table")
                            .contains(&ns(START).to_string())
                    );
                } else {
                    assert!(read.payload_json.contains(&score.to_hex()));
                }
            }
        }
    };
    review(&journal, pin, None);

    // DESIGN. Reproduce the original v4 encoding with a valid chain. Only the
    // exact historic end is admissible, and only for a strictly timely choice.
    for (cutoff, at, error) in [
        (ns(END), timely, None),
        (ns(END), timely + 1, Some("FMINE-REF-206")),
        (ns(END) - 1, timely, Some("FMINE-REF-505")),
    ] {
        let mut legacy = records.clone();
        let Entry::Operation(op) = &mut legacy[1].entry else {
            panic!("decision operation")
        };
        let field = |t| encode_hex_field(format!("prospective_until_ns = \"{t}\"").as_bytes());
        assert!(op.contains(&field(ns(START))));
        *op = op.replacen(&field(ns(START)), &field(cutoff), 1);
        legacy[1].observed_ns = at;
        let path = f.root.join(format!("legacy-{at}-{cutoff}.journal"));
        review(&path, write_rechained(&path, &mut legacy), error);
    }
}

#[test]
fn replay_requires_v15_for_both_admissions_even_after_the_byte_chain_is_recomputed() {
    let mut f = Fixture::new(0);
    f.registered();
    f.ok(f.resolve("range"), ns(RESOLVE));
    let original = Journal::open_read(&f.path, Some(f.head))
        .expect("reopen admitted source journal")
        .records()
        .to_vec();
    for table in ["assumption_forecast", "assumption_outcome"] {
        for schema in ["schema = \"fmine.forecast-operation.v14\"\n", ""] {
            let mut records = original.clone();
            let text = records
                .iter_mut()
                .find_map(|r| match &mut r.entry {
                    Entry::Operation(text) if text.contains(&format!("[[{table}]]")) => Some(text),
                    _ => None,
                })
                .expect("stored source operation");
            assert!(text.starts_with("schema = \"fmine.forecast-operation.v15\"\n"));
            *text = text.replacen("schema = \"fmine.forecast-operation.v15\"\n", schema, 1);
            let path = f
                .root
                .join(format!("downgraded-{table}-{}.journal", schema.len()));
            let pin = write_rechained(&path, &mut records);
            refused(
                &f.run(
                    &Command::Inspect {
                        journal: path,
                        head: Some(pin),
                    },
                    0,
                ),
                "FMINE-REF-107",
            );
        }
    }
}

/// BD-276 [WP-03]: Loulo-Gounkoto LOM processing-cost (`E249`: `$19.63/t milled`, Table 1-5 p.37,
/// vs 2022 actual `$24.68/t` and plan `$17.49/t` on p.405) and recovered-gold claims (`Table 1-3`
/// p.29, 100% basis: `2023FY = 680`, `2024FY = 680`, `2025FY = 666`, `2026FY = 570` koz) from
/// `Loulo_Gounkoto_Technical_Report_2023.pdf` (dated 2023-03-17, effective 2022-12-31; real corpus
/// sha256 `82d815f5676e9fb64ab0796b2321074d2a6a35b40b5d8d1520648f5bc5106485`), registered, frozen,
/// resolved and scored longitudinally against Barrick's published 2024FY (`723` koz,
/// `Barrick_Q4_2024_Mine_Stats.xlsx:YTD!B17`) and 2025FY (`35` koz post-suspension stub, `E818`,
/// `Barrick_Q4_2025_Mine_Stats.xlsx:YTD!B16`) outcomes through the real `forecast journal` CLI.
///
/// NOTE: Self-contained fixture bytes stand in for the gitignored PDFs (`lane = "synthetic"`),
/// carrying the exact published tokens verified in `planning/corpus/C3_africa_technical_reports.md`
/// and `planning/research/W1_barrick_mine_stats.md`. See
/// `loulo_lom_real_corpus_hashes_and_mine_stats_outcomes_match_registered_bytes` (`#[ignore]`) for
/// raw-byte verification against `corpus_of_input_docs/`.
#[test]
fn loulo_lom_cost_and_recovered_gold_claims_register_freeze_resolve_and_score_longitudinally() {
    let root = loop {
        let candidate = std::env::temp_dir().join(format!(
            "fmine-bd276-loulo-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&candidate) {
            Ok(()) => break candidate,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!(
                "cannot reserve BD-276 Loulo fixture directory {}: {error}",
                candidate.display()
            ),
        }
    };
    for dir in ["corpus", "registries/sources", "registries/transcriptions"] {
        fs::create_dir_all(root.join(dir)).expect("Loulo fixture directory");
    }

    let docs = [
        (
            "Loulo_Gounkoto_Technical_Report_2023.pdf",
            "technical_report",
            "2023-03-17",
            "FACT: Loulo-Gounkoto NI 43-101 report dated 2023-03-17, effective 2022-12-31 (C3 E249, Table 1-3 p.29, Table 1-5 p.37)",
            429_u32,
        ),
        (
            "Barrick_Q4_2024_MD-A.pdf",
            "mda",
            "2025-02-12",
            "FACT: SEC 6-K 0001193125-25-025337 Q4 2024 results carrying FY2024 Loulo-Gounkoto 723 koz (100% basis)",
            147_u32,
        ),
        (
            "Barrick_Q4_2025_MD-A.pdf",
            "mda",
            "2026-02-05",
            "FACT: SEC 6-K 0001193125-26-039501 Q4 2025 results carrying FY2025 Loulo-Gounkoto 35 koz stub (100% basis, E818)",
            140_u32,
        ),
    ];

    let mut source_toml = String::from(
        "schema = \"fmine.sources.v1\"\nissuer = \"barrick\"\ncorpus_dir = \"corpus\"\nretrieved_utc = \"2026-02-06T00:00:00Z\"\nurl_prefix = \"https://example.invalid/\"\n",
    );
    let mut doc_hashes = std::collections::BTreeMap::new();
    for (file, kind, published_at, basis_note, pages) in docs {
        let bytes = format!(
            "Synthetic fixture bytes standing in for {file}; real PDF bytes are gitignored."
        );
        fs::write(root.join("corpus").join(file), &bytes).expect("write placeholder source");
        let hex = sha256(bytes.as_bytes()).to_hex();
        writeln!(
            source_toml,
            "\n[[document]]\nfile = \"{file}\"\ndir = \"corpus\"\nkind = \"{kind}\"\nurl = \"https://example.invalid/{file}\"\nurl_basis = \"W1 table\"\npublished_at = \"{published_at}\"\npublished_at_basis = \"{basis_note}\"\npages = {pages}\nbytes = {}\nsha256 = \"{hex}\"",
            bytes.len()
        )
        .expect("format document row");
        doc_hashes.insert(file, hex);
    }
    source_toml.push_str("\n[[subject]]\nname = \"Loulo-Gounkoto\"\n");
    fs::write(root.join("registries/sources/barrick.toml"), source_toml)
        .expect("write Loulo source registry");

    let lom_prospective_period = "UTC [2024-01-01T00:00:00Z,2038-01-01T00:00:00Z)";
    let lom_retro_period = "UTC [2023-01-01T00:00:00Z,2038-01-01T00:00:00Z)";

    struct LouloEntry<'a> {
        doc: &'a str,
        page: u32,
        table: &'a str,
        row: &'a str,
        col: &'a str,
        token: &'a str,
        quantity: &'a str,
        unit: &'a str,
        basis: &'a str,
        period: &'a str,
    }

    // Two-reader agreed transcriptions carrying exact printed values from Loulo TR 2023 & Q4 MD&As.
    let entries = [
        LouloEntry {
            doc: "Loulo_Gounkoto_Technical_Report_2023.pdf",
            page: 29,
            table: "Table 1-3 LOM Production Schedule",
            row: "Gold Recovered",
            col: "2023",
            token: "680",
            quantity: "loulo_gold_recovered_2023",
            unit: "koz",
            basis: "100%",
            period: "2023FY",
        },
        LouloEntry {
            doc: "Loulo_Gounkoto_Technical_Report_2023.pdf",
            page: 29,
            table: "Table 1-3 LOM Production Schedule",
            row: "Gold Recovered",
            col: "2024",
            token: "680",
            quantity: "loulo_gold_recovered_2024",
            unit: "koz",
            basis: "100%",
            period: "2024FY",
        },
        LouloEntry {
            doc: "Loulo_Gounkoto_Technical_Report_2023.pdf",
            page: 29,
            table: "Table 1-3 LOM Production Schedule",
            row: "Gold Recovered",
            col: "2025",
            token: "666",
            quantity: "loulo_gold_recovered_2025",
            unit: "koz",
            basis: "100%",
            period: "2025FY",
        },
        LouloEntry {
            doc: "Loulo_Gounkoto_Technical_Report_2023.pdf",
            page: 29,
            table: "Table 1-3 LOM Production Schedule",
            row: "Gold Recovered",
            col: "2026",
            token: "570",
            quantity: "loulo_gold_recovered_2026",
            unit: "koz",
            basis: "100%",
            period: "2026FY",
        },
        LouloEntry {
            doc: "Loulo_Gounkoto_Technical_Report_2023.pdf",
            page: 37,
            table: "Table 1-5 LOM Operating Costs",
            row: "Processing",
            col: "LOM 2024-2037",
            token: "19.63",
            quantity: "loulo_lom_processing_cost",
            unit: "usd_per_t_milled",
            basis: "100%",
            period: lom_prospective_period,
        },
        LouloEntry {
            doc: "Loulo_Gounkoto_Technical_Report_2023.pdf",
            page: 37,
            table: "Table 1-5 LOM Operating Costs",
            row: "Processing",
            col: "LOM 2023-2037",
            token: "19.63",
            quantity: "loulo_lom_processing_cost_retro",
            unit: "usd_per_t_milled",
            basis: "100%",
            period: lom_retro_period,
        },
        LouloEntry {
            doc: "Barrick_Q4_2024_MD-A.pdf",
            page: 1,
            table: "Summary of Operations",
            row: "Loulo-Gounkoto",
            col: "2024FY 100%",
            token: "723",
            quantity: "gold_recovered",
            unit: "koz",
            basis: "100%",
            period: "2024FY",
        },
        LouloEntry {
            doc: "Barrick_Q4_2025_MD-A.pdf",
            page: 1,
            table: "Summary of Operations",
            row: "Loulo-Gounkoto",
            col: "2025FY 100%",
            token: "35",
            quantity: "gold_recovered",
            unit: "koz",
            basis: "100%",
            period: "2025FY",
        },
    ];
    let mut trans_toml =
        String::from("schema = \"fmine.transcriptions.v1\"\nissuer = \"barrick\"\n");
    for e in &entries {
        let hash = &doc_hashes[e.doc];
        for reader in ["reader-a", "reader-b"] {
            writeln!(
                trans_toml,
                "\n[[entry]]\ndoc = \"{}\"\ndoc_sha256 = \"{hash}\"\npage = {}\ntable = \"{}\"\nrow = \"{}\"\ncol = \"{}\"\ntoken = \"{}\"\nquantity = \"{}\"\nunit = \"{}\"\nbasis = \"{}\"\nperiod = \"{}\"\nreader = \"{reader}\"",
                e.doc, e.page, e.table, e.row, e.col, e.token, e.quantity, e.unit, e.basis, e.period
            )
            .expect("format transcription entry");
        }
    }
    fs::write(
        root.join("registries/transcriptions/barrick.toml"),
        trans_toml,
    )
    .expect("write Loulo transcription registry");

    let mut f = Fixture {
        path: root.join("loulo.journal"),
        root,
        head: Digest32::default(),
        request: 0,
    };
    f.ok(
        Command::Init {
            journal: f.path.clone(),
            cell_id: "barrick-loulo-lom-assumptions".into(),
            clock_skew_ns: 0,
        },
        ns("2023-03-18T00:00:00Z"),
    );

    let make_req = |id: &str,
                    qty: &str,
                    period: &str,
                    unit: &str,
                    start: &str,
                    end: &str,
                    out_doc: &str,
                    out_qty: &str| {
        format!(
            "schema = \"fmine.report-assumption.v1\"\n[[assumption]]\nid = \"{id}\"\nissuer = \"barrick\"\ndocument = \"Loulo_Gounkoto_Technical_Report_2023.pdf\"\nquantity = \"{qty}\"\nsubject = \"Loulo-Gounkoto\"\nperiod = \"{period}\"\nunit = \"{unit}\"\nbasis = \"100%\"\nphysical_start = \"{start}\"\nphysical_end = \"{end}\"\noutcome_document = \"{out_doc}\"\noutcome_quantity = \"{out_qty}\"\nauthor_role = \"public-lane-analyst\"\nlane = \"synthetic\"\n"
        )
    };

    let register_at = ns("2023-03-19T00:00:00Z");
    let freeze_at = ns("2023-03-20T00:00:00Z");

    // 1. INV-008 guard: the 2023-03-17 report CANNOT prospectively register 2023FY or 2023-2037
    //    because 2023-01-01 already started before publication (FMINE-REF-107).
    for (id, qty, period, unit, start, end, out_doc, out_qty) in [
        (
            "loulo_2023_au_retro",
            "loulo_gold_recovered_2023",
            "2023FY",
            "koz",
            "2023-01-01T00:00:00Z",
            "2024-01-01T00:00:00Z",
            "Barrick_Q4_2024_MD-A.pdf",
            "gold_recovered",
        ),
        (
            "loulo_lom_cost_retro",
            "loulo_lom_processing_cost_retro",
            lom_retro_period,
            "usd_per_t_milled",
            "2023-01-01T00:00:00Z",
            "2038-01-01T00:00:00Z",
            "Barrick_Loulo_LOM_2037_Closeout.pdf",
            "processing_cost",
        ),
    ] {
        let input = f.write(&make_req(
            id, qty, period, unit, start, end, out_doc, out_qty,
        ));
        f.refuse(
            &Command::RegisterAssumption {
                journal: f.path.clone(),
                head: f.head,
                input,
            },
            register_at,
            "FMINE-REF-107",
        );
    }

    // 2. Register prospective Loulo recovered-gold claims (2024FY=680, 2025FY=666, 2026FY=570 koz)
    //    and LOM processing-cost claim ($19.63/t milled, remaining prospective window 2024-2037).
    for (id, qty, period, unit, start, end, out_doc, out_qty, expected_bounds) in [
        (
            "loulo_2024_au",
            "loulo_gold_recovered_2024",
            "2024FY",
            "koz",
            "2024-01-01T00:00:00Z",
            "2025-01-01T00:00:00Z",
            "Barrick_Q4_2024_MD-A.pdf",
            "gold_recovered",
            "\"lo\":680,\"hi\":680,\"nominal\":null",
        ),
        (
            "loulo_2025_au",
            "loulo_gold_recovered_2025",
            "2025FY",
            "koz",
            "2025-01-01T00:00:00Z",
            "2026-01-01T00:00:00Z",
            "Barrick_Q4_2025_MD-A.pdf",
            "gold_recovered",
            "\"lo\":666,\"hi\":666,\"nominal\":null",
        ),
        (
            "loulo_2026_au",
            "loulo_gold_recovered_2026",
            "2026FY",
            "koz",
            "2026-01-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
            "Barrick_Q4_2026_MD-A.pdf",
            "gold_recovered",
            "\"lo\":570,\"hi\":570,\"nominal\":null",
        ),
        (
            "loulo_lom_proc_cost",
            "loulo_lom_processing_cost",
            lom_prospective_period,
            "usd_per_t_milled",
            "2024-01-01T00:00:00Z",
            "2038-01-01T00:00:00Z",
            "Barrick_Loulo_LOM_2037_Closeout.pdf",
            "processing_cost",
            "\"lo\":19.63,\"hi\":19.63,\"nominal\":null",
        ),
    ] {
        let input = f.write(&make_req(
            id, qty, period, unit, start, end, out_doc, out_qty,
        ));
        let saved = f.ok(
            Command::RegisterAssumption {
                journal: f.path.clone(),
                head: f.head,
                input,
            },
            register_at,
        );
        assert!(saved.contains(expected_bounds), "{saved}");
        assert!(saved.contains("\"probability_level\":null"), "{saved}");
        assert!(saved.contains(RULE), "{saved}");
    }

    // Freeze two cohorts before 2024-01-01: recovered gold (koz) and LOM processing cost ($/t).
    let gold_cohort = format!(
        "[[cohort]]\nname = \"loulo_recovered_gold\"\nmembers = \"loulo_2024_au, loulo_2025_au, loulo_2026_au\"\nresolution_rule = \"{RULE}\"\neligible_sources = \"barrick\"\nalpha = \"0.2\"\nmin_calibration_n = 35\noutcome_lo = \"0\"\noutcome_hi = \"2000\"\n"
    );
    let cost_cohort = format!(
        "[[cohort]]\nname = \"loulo_lom_cost\"\nmembers = \"loulo_lom_proc_cost\"\nresolution_rule = \"{RULE}\"\neligible_sources = \"barrick\"\nalpha = \"0.2\"\nmin_calibration_n = 35\noutcome_lo = \"0\"\noutcome_hi = \"200\"\n"
    );
    let cmd = f.freeze(&gold_cohort);
    f.ok(cmd, freeze_at);
    let cmd = f.freeze(&cost_cohort);
    f.ok(cmd, freeze_at);

    // 3. Longitudinal checkpoint 1 (2025-02-14, right after Q4 2024 MD&A published 2025-02-12):
    //    2024FY resolves at 723 koz (+43 koz vs 680); 2025FY cannot resolve before 2026-02-05.
    let resolve_2024_at = ns("2025-02-14T00:00:00Z");
    f.refuse(
        &f.resolve("loulo_2025_au"),
        resolve_2024_at,
        "FMINE-REF-206",
    );
    f.ok(f.resolve("loulo_2024_au"), resolve_2024_at);

    let assess_2025 = f.ok(
        Command::Assess {
            journal: f.path.clone(),
            head: f.head,
            cohort: "loulo_recovered_gold".into(),
            as_of: "2025-02-15T00:00:00Z".into(),
            selector: "first-published".into(),
            expected_digest: None,
        },
        ns("2025-02-15T00:00:00Z"),
    );
    assert!(
        assess_2025.contains("\"n_members\":3,\"n_resolved\":1,\"n_unresolved\":2"),
        "{assess_2025}"
    );
    // Point forecast [680, 680] vs 723 actual at alpha=0.2 => width 0 + (2/0.2)*43 = 430.
    assert!(
        assessment(&assess_2025)
            .contains("\"interval_score\":{\"n_scored\":1,\"observed_mean\":430"),
        "{assess_2025}"
    );
    assert!(
        assessment(&assess_2025).contains("\"calibration_flag\":\"descriptive\""),
        "{assess_2025}"
    );

    // 4. Longitudinal checkpoint 2 (2026-02-07, after Q4 2025 MD&A published 2026-02-05):
    //    2025FY resolves at 35 koz (E818 Mali suspension stub, -631 koz vs 666).
    //    2026FY and LOM processing cost remain honestly unresolved.
    let resolve_2025_at = ns("2026-02-07T00:00:00Z");
    f.ok(f.resolve("loulo_2025_au"), resolve_2025_at);
    f.refuse(
        &f.resolve("loulo_lom_proc_cost"),
        resolve_2025_at,
        "FMINE-REF-201",
    );

    let assess_2026 = f.ok(
        Command::Assess {
            journal: f.path.clone(),
            head: f.head,
            cohort: "loulo_recovered_gold".into(),
            as_of: "2026-02-08T00:00:00Z".into(),
            selector: "first-published".into(),
            expected_digest: None,
        },
        ns("2026-02-08T00:00:00Z"),
    );
    assert!(
        assess_2026.contains("\"n_members\":3,\"n_resolved\":2,\"n_unresolved\":1"),
        "{assess_2026}"
    );
    // Combined mean descriptive interval score: (430 + 6310) / 2 = 3370.
    assert!(
        assessment(&assess_2026)
            .contains("\"interval_score\":{\"n_scored\":2,\"observed_mean\":3370"),
        "{assess_2026}"
    );

    let assess_cost = f.ok(
        Command::Assess {
            journal: f.path.clone(),
            head: f.head,
            cohort: "loulo_lom_cost".into(),
            as_of: "2026-02-08T00:00:00Z".into(),
            selector: "first-published".into(),
            expected_digest: None,
        },
        ns("2026-02-08T00:00:00Z"),
    );
    assert!(
        assess_cost.contains("\"n_members\":1,\"n_resolved\":0,\"n_unresolved\":1"),
        "{assess_cost}"
    );

    // Deterministic retained replay: inspecting the journal reproduces exact head & scores.
    let head_hex = f.head.to_hex();
    assert_eq!(digest(&f.inspect(), "head").to_hex(), head_hex);
    let _ = fs::remove_dir_all(&f.root);
}

/// Real-file corpus verification for BD-276 (`#[ignore]` because `corpus_of_input_docs/` is
/// gitignored and absent on remote RCH workers). Confirms the real `Loulo_Gounkoto_Technical_Report_2023.pdf`
/// sha256 and the exact Loulo-Gounkoto 2023FY/2024FY/2025FY 100%-basis gold production cells in
/// Barrick's Q4 2024 and Q4 2025 Mine Stats workbooks.
#[test]
#[ignore = "requires local gitignored corpus_of_input_docs/ PDFs and Mine Stats workbooks"]
fn loulo_lom_real_corpus_hashes_and_mine_stats_outcomes_match_registered_bytes() {
    use fmine_io::xlsx::{CellValue, Workbook, parse_a1_ref};

    let ws = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf();

    let tr_bytes =
        fs::read(ws.join("corpus_of_input_docs/Loulo_Gounkoto_Technical_Report_2023.pdf"))
            .expect("read Loulo 2023 technical report");
    assert_eq!(
        sha256(&tr_bytes).to_hex(),
        "82d815f5676e9fb64ab0796b2321074d2a6a35b40b5d8d1520648f5bc5106485"
    );

    for (file, cell_ref, expected) in [
        ("Barrick_Q4_2024_Mine_Stats.xlsx", "I17", 683.0_f64),
        ("Barrick_Q4_2024_Mine_Stats.xlsx", "B17", 723.0_f64),
        ("Barrick_Q4_2025_Mine_Stats.xlsx", "I16", 723.0_f64),
        ("Barrick_Q4_2025_Mine_Stats.xlsx", "B16", 35.0_f64),
    ] {
        let path = ws
            .join("corpus_of_input_docs/downloaded/mine_stats")
            .join(file);
        let bytes = fs::read(&path).expect("read Mine Stats workbook");
        let wb = Workbook::from_bytes(file, &bytes).expect("parse xlsx");
        let sheet = wb.sheet("YTD").expect("YTD sheet");
        let (r, c) = parse_a1_ref(cell_ref).expect("valid A1 cell");
        let cell = sheet.cell(r, c).expect("Loulo cell present");
        match cell.value {
            CellValue::Number(v) => assert!((v - expected).abs() < 1e-9, "{file}!{cell_ref}: {v}"),
            ref other => panic!("expected numeric {expected} at {file}!{cell_ref}, got {other:?}"),
        }
    }
}
