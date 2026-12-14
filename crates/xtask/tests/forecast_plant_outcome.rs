//! Synthetic raw observations exercise plant forecast admission, scoring and immutable replay.
//! No fixture is a real plant measurement, independent source audit or external clock proof.
#![cfg(test)]
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_calib::record::{format_utc, parse_hex32, parse_utc};
use fmine_claim::forecast_journal::{Entry, Record};
use fmine_cli::forecast_journal::{Command, execute_with_clock};
use fmine_cli::{CliCommand, Envelope};
use fmine_core::{Digest32, hash::sha256};
use fmine_io::forecast::Journal;
use fmine_io::omf::json::{Json, parse};
use fmine_runtime::{ClockError, WallClock};

const NS: i64 = 1_000_000_000;
const HOUR: i64 = 3_600 * NS;
const RULE: &str = "plant-two-product-recovery/v1";
const PRODUCTION_RULE: &str = "plant-two-product-production/v1";

struct Clock(i64);
impl WallClock for Clock {
    fn now_ns(&self) -> Result<i64, ClockError> {
        Ok(self.0)
    }
}
struct NoClock;
impl WallClock for NoClock {
    fn now_ns(&self) -> Result<i64, ClockError> {
        panic!("read-only replay and pre-admission refusals must not sample time")
    }
}

fn field<'a>(value: &'a Json, path: &[&str]) -> &'a Json {
    path.iter()
        .fold(value, |value, key| value.get(key).expect(key))
}

fn binary() -> PathBuf {
    if let Some(path) = std::env::var_os("FMINE_TEST_BINARY") {
        return PathBuf::from(path);
    }
    let executable = std::env::current_exe().unwrap();
    let profile = executable
        .ancestors()
        .find(|path| path.ends_with("debug") || path.ends_with("release"))
        .expect("Cargo profile directory; set FMINE_TEST_BINARY for another layout");
    profile.join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
}

fn utc(ns: i64) -> String {
    format_utc(ns / NS)
}

fn material(role: &str, dry: &str, assay: &str, start: i64) -> String {
    material_period(role, dry, assay, start, start + HOUR)
}

fn material_period(role: &str, dry: &str, assay: &str, start: i64, end: i64) -> String {
    format!(
        "# retained-observation-marker-{role}\nschema = \"fmine.plant-material.v1\"\nboundary = \"synthetic-plant/v1\"\nmaterial = \"{role}\"\nstart_ns = \"{start}\"\nend_ns = \"{end}\"\nassay_basis = \"total_element/all_non_water_dry_matter\"\nwhole_material_support = \"true\"\n\n[[mass]]\nrole = \"dry\"\nvalue = \"{dry}\"\nunit = \"kg\"\n\n[[mass]]\nrole = \"water\"\nvalue = \"0\"\nunit = \"kg\"\n\n[[assay]]\nelement = \"Au\"\nmeasurand = \"total-Au/all-phases\"\nvalue = \"{assay}\"\nunit = \"g_per_t\"\n",
    )
}

struct Fixture {
    root: PathBuf,
    head: Digest32,
    start: i64,
}

impl Fixture {
    fn new(target: &str) -> Self {
        Self::with_dry_basis(target, "total-non-water-dry-matter/v1")
    }

    fn with_dry_basis(target: &str, dry_basis: &str) -> Self {
        Self::with_sources(
            target,
            dry_basis,
            include_str!("../../../tests/plant/production_joint.toml"),
            HOUR,
        )
    }

    fn with_sources(target: &str, dry_basis: &str, production: &str, duration: i64) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = loop {
            let path = std::env::temp_dir().join(format!(
                "fmine-plant-outcome-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("synthetic directory: {error}"),
            }
        };
        let start = parse_utc("2030-01-02T00:00:00Z").unwrap() * NS;
        for (name, text) in [
            ("production", production),
            (
                "grinding",
                include_str!("../../../tests/plant/grinding_joint.toml"),
            ),
            (
                "recovery",
                include_str!("../../../tests/plant/production_recovery.toml"),
            ),
        ] {
            let text = text
                .replace("start_ns = \"0\"", &format!("start_ns = \"{start}\""))
                .replace(
                    "end_ns = \"3600000000000\"",
                    &format!("end_ns = \"{}\"", start + duration),
                )
                .replace("total-non-water-dry-matter/v1", dry_basis);
            fs::write(root.join(format!("{name}.toml")), text).unwrap();
        }
        let initialized = execute_with_clock(
            &Command::Init {
                journal: "journal".into(),
                cell_id: "synthetic-plant".into(),
                clock_skew_ns: NS as u64,
            },
            &root,
            &Clock(start - 60 * NS),
        );
        assert_eq!(initialized.exit_code, 0, "{}", initialized.to_json());
        let mut result = Self {
            root,
            head: Digest32::default(),
            start,
        };
        result.update_head(&initialized);
        result.ok(
            "register-plant",
            &[
                "--input",
                "production.toml",
                "--grinding",
                "grinding.toml",
                "--recovery",
                "recovery.toml",
                "--id",
                "prediction",
                "--target",
                target,
                "--author-role",
                "synthetic-model-role",
                "--time-basis",
                "utc-unix-ns",
            ],
            start - 50 * NS,
        );
        result.freeze("monthly", "prediction", RULE, start - 40 * NS);
        fs::create_dir(result.root.join("observations")).unwrap();
        for (role, dry, assay) in [
            ("feed", "1000", "10"),
            ("concentrate", "100", "80"),
            ("tailings", "900", "20/9"),
        ] {
            fs::write(
                result.root.join(format!("observations/{role}.toml")),
                material_period(role, dry, assay, start, start + duration),
            )
            .unwrap();
        }
        fs::write(result.root.join("observations/observation.toml"), format!(
            "schema = \"fmine.plant-recovery-observation.v1\"\n\n[[observation]]\nsource = \"synthetic:plant-balance\"\nvintage = \"first-hour\"\navailable_at = \"{}\"\ncircuit = \"synthetic-ball-mill\"\nblend = \"synthetic-shift-blend\"\nmaterial_domain = \"invented-ore-domain\"\ndry_basis = \"total-non-water-dry-matter/v1\"\nelement = \"Au\"\nmeasurand = \"total-Au/all-phases\"\nbalance_basis = \"complete-two-product/no-inventory-change\"\nfeed = \"feed.toml\"\nconcentrate = \"concentrate.toml\"\ntailings = \"tailings.toml\"\n",
            utc(start + duration + NS),
        )).unwrap();
        result
    }

    fn command(&self, verb: &str, options: &[&str]) -> Command {
        let mut args = vec![
            "forecast".into(),
            "journal".into(),
            verb.into(),
            "--journal".into(),
            "journal".into(),
            "--head".into(),
            self.head.to_hex(),
        ];
        args.extend(options.iter().map(|value| value.to_string()));
        if !matches!(
            verb,
            "report" | "inspect" | "compare" | "verify-plant" | "explain-plant-change"
        ) {
            args.push("--trust-host-clock".into());
        }
        let (command, _, _) = fmine_cli::parse_args(&args, &self.root).unwrap();
        let CliCommand::ForecastJournal(command) = command else {
            panic!("forecast command parser route")
        };
        command
    }

    fn update_head(&mut self, result: &Envelope) {
        let payload = parse(result.payload_json.as_bytes()).unwrap();
        self.head = Digest32(parse_hex32(field(&payload, &["head"]).as_str().unwrap()).unwrap());
    }

    fn ok(&mut self, verb: &str, options: &[&str], at: i64) -> Json {
        let command = self.command(verb, options);
        let result = execute_with_clock(&command, &self.root, &Clock(at));
        assert_eq!(result.exit_code, 0, "{verb}: {}", result.to_json());
        self.update_head(&result);
        parse(result.payload_json.as_bytes()).unwrap()
    }

    fn freeze(&mut self, name: &str, members: &str, rule: &str, at: i64) {
        let path = self.cohort_request(name, members, rule);
        self.ok("freeze", &["--request", &path], at);
    }

    fn cohort_request(&self, name: &str, members: &str, rule: &str) -> String {
        let path = format!("cohort-{name}.toml");
        fs::write(self.root.join(&path), format!(
            "[[cohort]]\nname = \"{name}\"\nmembers = \"{members}\"\nresolution_rule = \"{rule}\"\neligible_sources = \"synthetic:plant-balance\"\nalpha = \"0.2\"\n"
        )).unwrap();
        path
    }

    fn resolve(&self, cohort: &str, alias: &str) -> Command {
        self.command(
            "resolve-plant",
            &[
                "--cohort",
                cohort,
                "--forecast",
                alias,
                "--input",
                "observations/observation.toml",
            ],
        )
    }

    fn refuse(&self, command: &Command, clock: &dyn WallClock) -> Envelope {
        let before = fs::read(self.root.join("journal")).unwrap();
        let result = execute_with_clock(command, &self.root, clock);
        assert_ne!(
            result.exit_code,
            0,
            "unexpected admission: {}",
            result.to_json()
        );
        assert!(result.refusal.is_some());
        assert_eq!(fs::read(self.root.join("journal")).unwrap(), before);
        assert_eq!(
            Journal::open_read(&self.root.join("journal"), Some(self.head))
                .unwrap()
                .head(),
            self.head
        );
        result
    }

    fn change(&self, path: &str, from: &str, to: &str) {
        let path = self.root.join(path);
        let original = fs::read_to_string(&path).unwrap();
        assert!(original.contains(from), "{from}");
        fs::write(path, original.replace(from, to)).unwrap();
    }

    fn production_observation(&mut self) {
        self.change(
            "observations/observation.toml",
            "fmine.plant-recovery-observation.v1",
            "fmine.plant-production-observation.v1",
        );
        self.freeze(
            "production",
            "prediction",
            PRODUCTION_RULE,
            self.start - 30 * NS,
        );
    }

    fn native_reader(&self, args: &[&str]) -> Json {
        let output = Process::new(binary())
            .current_dir(&self.root)
            .args(["forecast", "journal"])
            .args(args)
            .args([
                "--journal",
                "journal",
                "--head",
                &self.head.to_hex(),
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        parse(&output.stdout).unwrap()
    }
}

#[test]
fn raw_plant_recovery_is_exact_scored_and_replayed_without_current_sources_or_clock() {
    let mut fixture = Fixture::new("recovery");
    let before = fs::read(fixture.root.join("journal")).unwrap();
    let result = execute_with_clock(
        &fixture.resolve("monthly", "prediction"),
        &fixture.root,
        &Clock(fixture.start + HOUR + 3 * NS),
    );
    assert_eq!(result.exit_code, 0, "{}", result.to_json());
    fixture.update_head(&result);
    assert!(
        fs::read(fixture.root.join("journal"))
            .unwrap()
            .starts_with(&before)
    );
    let payload = parse(result.payload_json.as_bytes()).unwrap();
    assert_eq!(
        field(&payload, &["operation_version_counts", "v14"]).u64(),
        Some(1)
    );
    assert_eq!(
        field(&payload, &["operation_version_counts", "v16"]).u64(),
        Some(1)
    );
    let admissions = field(&payload, &["source_admissions"]).as_array().unwrap();
    assert_eq!(admissions.len(), 1);
    let evidence = field(&admissions[0], &["evidence"]);
    assert_eq!(
        field(evidence, &["basis"]).as_str(),
        Some("source_derived_unverified")
    );
    assert_eq!(
        field(evidence, &["observation", "exact_value", "numerator"]).as_str(),
        Some("4")
    );
    assert_eq!(
        field(evidence, &["observation", "exact_value", "denominator"]).as_str(),
        Some("5")
    );
    assert_eq!(
        field(evidence, &["observation", "feed_metal_kg", "denominator"]).as_str(),
        Some("100")
    );
    assert_eq!(
        field(
            evidence,
            &["observation", "concentrate_metal_kg", "denominator"]
        )
        .as_str(),
        Some("125")
    );
    assert_eq!(field(evidence, &["observation", "value"]).f64(), Some(0.8));
    for role in ["feed", "concentrate", "tailings"] {
        let original =
            fs::read_to_string(fixture.root.join(format!("observations/{role}.toml"))).unwrap();
        assert_eq!(
            field(
                evidence,
                &["observation", "sources", role, "submitted_worksheet"]
            )
            .as_str(),
            Some(original.as_str()),
        );
        assert_eq!(
            field(evidence, &["observation", "sources", role, "sha256"]).as_str(),
            Some(sha256(original.as_bytes()).to_hex().as_str()),
        );
    }
    let markdown = result.rendered_markdown.as_ref().unwrap();
    assert!(markdown.contains("Exact recovery: 4/5"));
    assert!(markdown.contains("source_derived_unverified"));
    assert!(markdown.contains("retained-observation-marker-feed"));
    fixture.refuse(&fixture.resolve("monthly", "prediction"), &NoClock);

    let cut = utc(fixture.start + HOUR + 4 * NS);
    let assessed = fixture.ok(
        "assess",
        &["--cohort", "monthly", "--as-of", &cut],
        fixture.start + HOUR + 6 * NS,
    );
    let report = field(&assessed, &["report"]);
    let summary = field(report, &["assessment", "summary"]);
    assert_eq!(field(summary, &["n_members"]).u64(), Some(1));
    assert_eq!(field(summary, &["n_resolved"]).u64(), Some(1));
    // E|X-.8| - E|X-X'|/2 for equal atoms .9 and .6 = .15 - .075 = 3/40.
    let loss = field(summary, &["crps", "observed_mean"]).f64().unwrap();
    assert!((loss - 3.0 / 40.0).abs() < 1e-12, "{loss}");
    let members = field(report, &["assessment", "members"])
        .as_array()
        .unwrap();
    assert_eq!(field(&members[0], &["source_admission"]), evidence);
    let digest = field(report, &["assessment", "digest"])
        .as_str()
        .unwrap()
        .to_string();
    for source in [
        "production.toml",
        "grinding.toml",
        "recovery.toml",
        "observations/observation.toml",
        "observations/feed.toml",
        "observations/concentrate.toml",
        "observations/tailings.toml",
    ] {
        fs::write(fixture.root.join(source), "changed after admission").unwrap();
    }
    let retained = fs::read(fixture.root.join("journal")).unwrap();
    let retrieved = execute_with_clock(
        &fixture.command("report", &["--assessment", &digest]),
        &fixture.root,
        &NoClock,
    );
    assert_eq!(retrieved.exit_code, 0, "{}", retrieved.to_json());
    let reopened = parse(retrieved.payload_json.as_bytes()).unwrap();
    assert_eq!(field(&reopened, &["report"]), report);
    assert_eq!(fs::read(fixture.root.join("journal")).unwrap(), retained);
}

#[test]
fn identical_physical_observation_keeps_identical_citations_for_two_frozen_models() {
    let mut fixture = Fixture::new("recovery");
    fixture.ok(
        "register-plant",
        &[
            "--input",
            "production.toml",
            "--grinding",
            "grinding.toml",
            "--recovery",
            "recovery.toml",
            "--id",
            "other-model",
            "--target",
            "recovery",
            "--author-role",
            "other-model-role",
            "--time-basis",
            "utc-unix-ns",
        ],
        fixture.start - 30 * NS,
    );
    fixture.freeze("other", "other-model", RULE, fixture.start - 20 * NS);
    for (cohort, alias, second) in [("monthly", "prediction", 3), ("other", "other-model", 4)] {
        let result = execute_with_clock(
            &fixture.resolve(cohort, alias),
            &fixture.root,
            &Clock(fixture.start + HOUR + second * NS),
        );
        assert_eq!(result.exit_code, 0, "{}", result.to_json());
        fixture.update_head(&result);
    }
    let cut = utc(fixture.start + HOUR + 5 * NS);
    let mut digests = Vec::new();
    for name in ["monthly", "other"] {
        let assessment = fixture.ok(
            "assess",
            &["--cohort", name, "--as-of", &cut],
            fixture.start + HOUR + 7 * NS,
        );
        digests.push(
            field(&assessment, &["report", "assessment", "digest"])
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let compared = execute_with_clock(
        &fixture.command(
            "compare",
            &[
                "--left",
                &digests[0],
                "--right",
                &digests[1],
                "--targets",
                "supplied",
                "--score",
                "crps",
            ],
        ),
        &fixture.root,
        &NoClock,
    );
    assert_eq!(compared.exit_code, 0, "{}", compared.to_json());
    let compared = parse(compared.payload_json.as_bytes()).unwrap();
    assert_eq!(field(&compared, &["comparison", "n_paired"]).u64(), Some(1));
    assert_eq!(
        field(&compared, &["comparison", "n_unmatched"]).u64(),
        Some(0)
    );
}

#[test]
fn closed_material_balance_resolves_three_exact_production_targets_and_scores_after_replay() {
    for (target, unit, calculation, numerator, denominator, scalar) in [
        (
            "dry-tonnes",
            "dry_metric_tonnes",
            "feed-dry-kg/1000",
            "3",
            "2",
            1.5,
        ),
        ("contained-metal", "kg", "feed-metal-kg", "3", "200", 0.015),
        (
            "recovered-metal",
            "kg",
            "concentrate-metal-kg",
            "3",
            "250",
            0.012,
        ),
    ] {
        let mut fixture = Fixture::new(target);
        fixture.production_observation();
        for (role, dry, assay) in [
            ("feed", "1500", "10"),
            ("concentrate", "150", "80"),
            ("tailings", "1350", "20/9"),
        ] {
            fs::write(
                fixture.root.join(format!("observations/{role}.toml")),
                material(role, dry, assay, fixture.start),
            )
            .unwrap();
        }
        let admission = fixture.resolve("production", "prediction");
        let end = fixture.start + HOUR;
        fixture.refuse(&fixture.resolve("monthly", "prediction"), &NoClock);
        fixture.refuse(&admission, &Clock(end + 2 * NS - 1));
        let resolved = execute_with_clock(&admission, &fixture.root, &Clock(end + 2 * NS));
        assert_eq!(resolved.exit_code, 0, "{}", resolved.to_json());
        fixture.update_head(&resolved);
        let payload = parse(resolved.payload_json.as_bytes()).unwrap();
        assert_eq!(
            field(&payload, &["operation_version_counts", "v17"]).u64(),
            Some(1)
        );
        let evidence = field(&payload, &["source_admissions"]).as_array().unwrap();
        assert_eq!(evidence.len(), 1);
        let evidence = field(&evidence[0], &["evidence"]);
        let observation = field(evidence, &["observation"]);
        for (name, value) in [
            ("target", target),
            ("unit", unit),
            ("calculation", calculation),
            ("source_class", "source_derived_unverified"),
        ] {
            assert_eq!(field(observation, &[name]).as_str(), Some(value));
        }
        assert_eq!(
            field(observation, &["exact_value", "numerator"]).as_str(),
            Some(numerator)
        );
        assert_eq!(
            field(observation, &["exact_value", "denominator"]).as_str(),
            Some(denominator)
        );
        assert_eq!(field(observation, &["value"]).f64(), Some(scalar));
        let markdown = resolved.rendered_markdown.unwrap();
        assert!(markdown.contains(&format!("Exact amount: {numerator}/{denominator} ({unit})")));
        fixture.refuse(&fixture.resolve("production", "prediction"), &NoClock);

        for path in ["observation", "feed", "concentrate", "tailings"] {
            fs::write(
                fixture.root.join(format!("observations/{path}.toml")),
                "edited after append",
            )
            .unwrap();
        }
        let report = fixture.ok(
            "assess",
            &["--cohort", "production", "--as-of", &utc(end + 3 * NS)],
            end + 5 * NS,
        );
        let assessment = field(&report, &["report", "assessment"]);
        let summary = field(assessment, &["summary"]);
        assert_eq!(field(summary, &["n_members"]).u64(), Some(1));
        assert_eq!(field(summary, &["n_resolved"]).u64(), Some(1));
        assert!(
            field(summary, &["crps", "observed_mean"])
                .f64()
                .is_some_and(f64::is_finite)
        );
        let member = &field(assessment, &["members"]).as_array().unwrap()[0];
        assert_eq!(field(member, &["source_admission"]), evidence);
        let digest = field(assessment, &["digest"]).as_str().unwrap();
        let reopened = Process::new(binary())
            .current_dir(&fixture.root)
            .args([
                "forecast",
                "journal",
                "report",
                "--journal",
                "journal",
                "--head",
                &fixture.head.to_hex(),
                "--assessment",
                digest,
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            reopened.status.success(),
            "{}",
            String::from_utf8_lossy(&reopened.stdout)
        );
        let reopened = parse(&reopened.stdout).unwrap();
        assert_eq!(
            field(&reopened, &["payload", "report", "assessment"]),
            assessment
        );
    }
}

#[test]
fn production_admission_refuses_capacity_substitution_wrong_scope_and_mutated_operations() {
    for target in ["throughput", "recovery"] {
        let fixture = Fixture::new(target);
        let request = fixture.cohort_request("production", "prediction", PRODUCTION_RULE);
        fixture.refuse(
            &fixture.command("freeze", &["--request", &request]),
            &Clock(fixture.start - 30 * NS),
        );
        fixture.change(
            "observations/observation.toml",
            "fmine.plant-recovery-observation.v1",
            "fmine.plant-production-observation.v1",
        );
        fixture.refuse(&fixture.resolve("monthly", "prediction"), &NoClock);
    }
    let mut fixture = Fixture::new("recovered-metal");
    fixture.production_observation();
    fs::write(fixture.root.join("supplied.toml"), format!(
        "[[outcome]]\nforecast = \"prediction\"\nkind = \"published\"\navailable_at = \"{}\"\nvalue = \"0.008\"\nsource = \"synthetic:plant-balance\"\nvintage = \"fake\"\nlocator = \"unverified value\"\nsha256 = \"{}\"\n",
        utc(fixture.start + HOUR + NS), Digest32::default().to_hex(),
    )).unwrap();
    let supplied = fixture.refuse(
        &fixture.command("outcome", &["--request", "supplied.toml"]),
        &Clock(fixture.start + HOUR + 3 * NS),
    );
    assert_eq!(supplied.refusal.unwrap().code, "FMINE-REF-105");
    let feed = "observations/feed.toml";
    fixture.change(feed, "synthetic-plant/v1", "other-plant/v1");
    fixture.refuse(&fixture.resolve("production", "prediction"), &NoClock);
    fixture.change(feed, "other-plant/v1", "synthetic-plant/v1");
    fixture.change(feed, "value = \"10\"", "value = \"11\"");
    fixture.refuse(&fixture.resolve("production", "prediction"), &NoClock);
    fixture.change(feed, "value = \"11\"", "value = \"10\"");

    let result = execute_with_clock(
        &fixture.resolve("production", "prediction"),
        &fixture.root,
        &Clock(fixture.start + HOUR + 3 * NS),
    );
    assert_eq!(result.exit_code, 0, "{}", result.to_json());
    fixture.update_head(&result);
    let records = Journal::open_read(&fixture.root.join("journal"), Some(fixture.head))
        .unwrap()
        .records()
        .to_vec();
    for (name, replacements) in [
        (
            "old-op",
            vec![
                (
                    "fmine.forecast-operation.v17",
                    "fmine.forecast-operation.v16",
                ),
                ("[[plant_production_outcome]]", "[[plant_outcome]]"),
            ],
        ),
        (
            "wrong-target",
            vec![(
                r#"\"target\":\"recovered-metal\""#,
                r#"\"target\":\"contained-metal\""#,
            )],
        ),
        (
            "wrong-unit",
            vec![(r#"\"unit\":\"kg\""#, r#"\"unit\":\"g\""#)],
        ),
    ] {
        let mut copy = records.clone();
        let Entry::Operation(operation) = &mut copy.last_mut().unwrap().entry else {
            panic!("plant production operation")
        };
        for (from, to) in replacements {
            assert!(operation.contains(from), "{name} requires {from}");
            *operation = operation.replacen(from, to, 1);
        }
        let head = rewrite_history(&fixture.root, name, copy);
        let result = execute_with_clock(
            &Command::Inspect {
                journal: name.into(),
                head: Some(head),
            },
            &fixture.root,
            &NoClock,
        );
        assert_ne!(result.exit_code, 0, "{name}: {}", result.to_json());
    }
}

#[test]
fn stockpile_dispute_blocks_supply_cost_and_journal_without_rewriting_the_shift() {
    // DESIGN. Two 100 dry t lots at 1 and 4 g/t, then a 100 t reclaim.
    // From 125 wet t × 0.8 and 100 t on the belt, the closing mass is
    // 100 dry t for every split. Retaining either entire lot gives 100 or
    // 400 grams. Issuing 250 grams is one feasible intermediate split.
    let mut shift = String::from(
        r#"
[[stockpile]]
site = "synthetic-plant/v1"
pile = "synthetic-shift-blend"
element = "Au"
from_ns = 10
to_ns = 20
decision_ns = 30
receipt_ns = 12
reclaim_ns = 15
policy = "synthetic-tolerance-v1"
tolerance_dry_t = "1"
max_dispatch_offset_t = "1"
opening_g_per_t = "1"
receipt_g_per_t = "4"
cutoff_g_per_t = "2"
"#,
    );
    for (channel, boundary, root, from, to, wet, moisture) in [
        (
            "opening",
            "synthetic-shift-blend",
            "survey",
            10,
            10,
            100,
            "0",
        ),
        ("receipt", "receipt", "trucks", 10, 20, 125, "0.2"),
        ("reclaim", "reclaim", "trucks", 10, 20, 125, "0.2"),
        ("belt", "reclaim", "belt", 10, 20, 100, "0"),
        (
            "closing",
            "synthetic-shift-blend",
            "survey",
            20,
            20,
            100,
            "0",
        ),
    ] {
        shift.push_str(&format!(
            r#"
[[reading]]
id = "{channel}"
channel = "{channel}"
site = "synthetic-plant/v1"
boundary = "{boundary}"
roots = "{root}"
from_ns = {from}
to_ns = {to}
collected_ns = {to}
available_ns = 21
recorded_ns = 21
wet_t = "{wet}"
moisture = "{moisture}"
error_dry_t = "0"
"#
        ));
    }
    let stock = r#"schema = "fmine.stock-value.v1"
site = "synthetic-plant/v1"
element = "Au"
currency = "USD"
ownership = "project_total"
start_ns = 10
end_ns = 20
[[opening]]
id = "synthetic-shift-blend"
class = "stockpile"
dry_t = "100"
water_t = "0"
contained_kg = "0.1"
opening_usd = "1000"
[[movement]]
id = "haul"
route = "receipt"
from = "pit"
to = "synthetic-shift-blend"
at_ns = 12
dry_t = "100"
water_t = "25"
contained_kg = "0.4"
receipt_usd = "2000"
[[movement]]
id = "feed"
route = "issue"
from = "synthetic-shift-blend"
to = "mill"
at_ns = 15
dry_t = "100"
water_t = "25"
contained_kg = "0.25"
"#;
    let production = include_str!("../../../tests/plant/production_supply_limited.toml").replace(
        "SYNTHETIC 100 dry metric tonnes of the named blend available before this scheduled shift in each state","NS-10");
    let fixture = Fixture::with_sources(
        "period-throughput",
        "total-non-water-dry-matter/v1",
        &format!("{production}{shift}"),
        HOUR,
    );
    let saved = fs::read_to_string(fixture.root.join("production.toml")).unwrap();
    let coupling = saved.strip_suffix(&shift).unwrap();
    let journal = fs::read(fixture.root.join("journal")).unwrap();
    let verify = || fixture.native_reader(&["verify-plant", "--forecast", "prediction"]);
    let prior = verify();
    let invoke = |is_plant: bool, evidence: &str, expected: i32| {
        let prefix = if is_plant { coupling } else { stock };
        fs::write(
            fixture.root.join("candidate.toml"),
            format!("{prefix}{evidence}"),
        )
        .unwrap();
        let mut command = Process::new(binary());
        if is_plant {
            command.args([
                "plant",
                "production",
                "--grinding",
                "grinding.toml",
                "--recovery",
                "recovery.toml",
            ]);
        } else {
            command.args(["metrics", "stock-value"]);
        }
        let out = command
            .current_dir(&fixture.root)
            .args(["--input", "candidate.toml", "--json"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(expected),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        parse(&out.stdout).unwrap()
    };
    let book = invoke(false, &shift, 0);
    assert_eq!(
        field(&book, &["payload", "closing_cost_minor"]).as_str(),
        Some("15000000")
    );
    let report = |json: &Json| field(json, &["payload", "stockpile"]).clone();
    let base = report(&book);
    assert_eq!(base, report(&invoke(true, &shift, 0)));
    assert_eq!(field(&base, &["closing_dry_t"]).as_str(), Some("100/1"));
    assert_eq!(field(&base, &["evidence"]).as_str(), Some("assumed"));
    for key in [
        "dispatch_minus_survey_t",
        "belt_minus_survey_t",
        "dispatch_minus_belt_reclaim_t",
    ] {
        assert_eq!(field(&base, &[key]).as_str(), Some("0/1"));
    }
    assert_eq!(field(&base, &["routing_ambiguous"]).as_bool(), Some(true));
    let witnesses = field(&base, &["margin_extrema"]).as_array().unwrap();
    assert_eq!(
        witnesses
            .iter()
            .map(|w| field(w, &["contained_g"]).as_str().unwrap())
            .collect::<Vec<_>>(),
        ["100/1", "400/1"]
    );
    let last = shift.rsplit_once("[[reading]]").unwrap().1;
    let disputed = shift.replace(last, &last.replace("wet_t = \"100\"", "wet_t = \"103\""));
    let missing = shift.replacen("moisture = \"0.2\"", "", 1);
    let copied = shift.replace("roots = \"belt\"", "roots = \"belt,trucks\"");
    let correlated = invoke(true, &copied, 3);
    assert_eq!(
        field(&correlated, &["refusal", "code"]).as_str(),
        Some("FMINE-REF-104")
    );
    assert!(
        field(&correlated, &["refusal", "what"])
            .as_str()
            .unwrap()
            .contains("trucks")
    );
    let same_route = shift.replace("cutoff_g_per_t = \"2\"", "cutoff_g_per_t = \"0.9\"");
    for plant in [false, true] {
        let clear = report(&invoke(plant, &same_route, 0));
        assert_eq!(field(&clear, &["routing_ambiguous"]).as_bool(), Some(false));
    }
    // A receipt after reclaim cannot supply the opening draw. The only
    // remaining lot then grades 4 g/t, excluding the 1 g/t supply state.
    let reversed = shift.replace("receipt_ns = 12", "receipt_ns = 17");
    assert_eq!(
        field(&invoke(true, &reversed, 3), &["refusal", "code"]).as_str(),
        Some("FMINE-REF-101")
    );
    let mut case = None;
    for plant in [false, true] {
        let denied = invoke(plant, &disputed, 3);
        assert_eq!(denied, invoke(plant, &disputed, 3));
        assert_eq!(
            field(&denied, &["refusal", "code"]).as_str(),
            Some("FMINE-REF-101")
        );
        let why = field(&denied, &["refusal", "what"]).as_str().unwrap();
        assert!(why.contains("INV-STOCK:") && why.contains("-3"), "{why}");
        assert_eq!(case.get_or_insert_with(|| why.to_owned()), why);
        assert_eq!(
            field(&invoke(plant, &missing, 3), &["refusal", "code"]).as_str(),
            Some("FMINE-REF-107")
        );
    }
    fs::write(
        fixture.root.join("production.toml"),
        format!("{coupling}{disputed}"),
    )
    .unwrap();
    let registration = fixture.command(
        "register-plant",
        &[
            "--input",
            "production.toml",
            "--grinding",
            "grinding.toml",
            "--recovery",
            "recovery.toml",
            "--id",
            "disputed",
            "--target",
            "period-throughput",
            "--author-role",
            "synthetic-model-role",
            "--time-basis",
            "utc-unix-ns",
        ],
    );
    let refused = fixture.refuse(&registration, &NoClock);
    assert_eq!(refused.refusal.unwrap().code, "FMINE-REF-101");
    let clock = fixture.start - 20 * NS;
    let future = shift.replace("decision_ns = 30", &format!("decision_ns = {clock}"));
    fs::write(
        fixture.root.join("production.toml"),
        format!("{coupling}{future}"),
    )
    .unwrap();
    let late = fixture.refuse(&registration, &Clock(clock));
    assert_eq!(late.refusal.unwrap().code, "FMINE-REF-206");
    let corrected = format!(
        "{disputed}[[reading]]{}",
        last.replace(
            "id = \"closing\"",
            "id = \"revision\"\nsupersedes = \"closing\""
        )
        .replace("_ns = 21", "_ns = 30")
    );
    let early = corrected.replace("decision_ns = 30", "decision_ns = 29");
    invoke(true, &early, 3);
    let revised = report(&invoke(true, &corrected, 0));
    assert_eq!(revised, report(&invoke(false, &corrected, 0)));
    assert_ne!(field(&base, &["digest"]), field(&revised, &["digest"]));
    for key in [
        "OpeningSurvey",
        "DispatchReceipt",
        "DispatchReclaim",
        "BeltReclaim",
        "ClosingSurvey",
    ] {
        let source = |report: &Json| field(report, &["reading_sha256", key]).clone();
        assert_eq!(source(&base) == source(&revised), key != "ClosingSurvey");
    }
    assert_eq!(verify(), prior);
    assert_eq!(fs::read(fixture.root.join("journal")).unwrap(), journal);
    let closing = |report: &Json| {
        field(report, &["reading_sha256", "ClosingSurvey"])
            .as_str()
            .unwrap()
            .to_owned()
    };
    eprintln!(
        "FACT bd-bud6 synthetic assumed closing survey SHA-256 {} -> {}, unchanged journal head {}, exit {} {}",
        closing(&base),
        closing(&revised),
        fixture.head,
        refused.exit_code,
        case.unwrap()
    );
}

#[test]
fn elapsed_period_throughput_forecasts_and_scores_the_same_feed_basis() {
    let production = include_str!("../../../tests/plant/production_supply_limited.toml");
    let mut fixture = Fixture::with_sources(
        "period-throughput",
        "total-non-water-dry-matter/v1",
        production,
        2 * HOUR,
    );
    let inspected = execute_with_clock(&fixture.command("inspect", &[]), &fixture.root, &NoClock);
    assert_eq!(inspected.exit_code, 0, "{}", inspected.to_json());
    let payload = parse(inspected.payload_json.as_bytes()).unwrap();
    let forecast = &field(&payload, &["forecasts"]).as_array().unwrap()[0];
    assert_eq!(
        field(forecast, &["metadata", "quantity"]).as_str(),
        Some("dry_feed_tonnes_per_elapsed_utc_hour")
    );
    assert_eq!(
        field(forecast, &["metadata", "unit"]).as_str(),
        Some("dry_metric_tonnes_per_hour")
    );
    // The supplied blend can process only 80 or 100 t in its single scheduled hour.
    // The frozen output basis is the full two hours, giving 40 or 50 t/h.
    let rates = field(forecast, &["payload", "samples"]).as_array().unwrap();
    assert_eq!(
        rates.iter().map(Json::f64).collect::<Vec<_>>(),
        [Some(40.0), Some(50.0)]
    );

    let register = fixture.command(
        "register-plant",
        &[
            "--input",
            "production.toml",
            "--grinding",
            "grinding.toml",
            "--recovery",
            "recovery.toml",
            "--id",
            "impossible-schedule",
            "--target",
            "period-throughput",
            "--author-role",
            "synthetic",
            "--time-basis",
            "utc-unix-ns",
        ],
    );
    fixture.change(
        "production.toml",
        "scheduled_hours = \"1\"",
        "scheduled_hours = \"20000000000000001/10000000000000000\"",
    );
    let refusal = fixture.refuse(&register, &NoClock);
    let refusal = refusal.refusal.unwrap();
    assert_eq!(refusal.code, "FMINE-REF-109");
    assert!(refusal.what.contains("hours within its physical interval"));
    fixture.production_observation();
    let end = fixture.start + 2 * HOUR;
    for (role, dry, assay) in [
        ("feed", "90000", "10"),
        ("concentrate", "9000", "80"),
        ("tailings", "81000", "20/9"),
    ] {
        fs::write(
            fixture.root.join(format!("observations/{role}.toml")),
            material_period(role, dry, assay, fixture.start, end),
        )
        .unwrap();
    }
    let result = execute_with_clock(
        &fixture.resolve("production", "prediction"),
        &fixture.root,
        &Clock(end + 2 * NS),
    );
    assert_eq!(result.exit_code, 0, "{}", result.to_json());
    fixture.update_head(&result);
    let payload = parse(result.payload_json.as_bytes()).unwrap();
    let admission = &field(&payload, &["source_admissions"]).as_array().unwrap()[0];
    let observation = field(admission, &["evidence", "observation"]);
    assert_eq!(
        field(observation, &["exact_value", "numerator"]).as_str(),
        Some("45")
    );
    assert_eq!(
        field(observation, &["exact_value", "denominator"]).as_str(),
        Some("1")
    );
    assert_eq!(
        field(observation, &["calculation"]).as_str(),
        Some("feed-dry-kg/1000/elapsed-utc-hours")
    );

    for source in [
        "observations/observation.toml",
        "observations/feed.toml",
        "observations/concentrate.toml",
        "observations/tailings.toml",
        "production.toml",
    ] {
        fs::write(fixture.root.join(source), "edited after append").unwrap();
    }
    let assessed = fixture.ok(
        "assess",
        &["--cohort", "production", "--as-of", &utc(end + 3 * NS)],
        end + 5 * NS,
    );
    let assessment = field(&assessed, &["report", "assessment"]);
    let stats = field(assessment, &["summary"]);
    assert_eq!(field(stats, &["n_resolved"]).u64(), Some(1));
    // At 45 t/h: E|X-y| = 5 and half the expected forecast-forecast separation is 2.5.
    assert_eq!(field(stats, &["crps", "observed_mean"]).f64(), Some(2.5));
    let run = |args: &[&str]| {
        let result = Process::new(binary())
            .current_dir(&fixture.root)
            .args(["forecast", "journal"])
            .args(args)
            .args([
                "--journal",
                "journal",
                "--head",
                &fixture.head.to_hex(),
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        parse(&result.stdout).unwrap()
    };
    let reopened = run(&[
        "report",
        "--assessment",
        field(assessment, &["digest"]).as_str().unwrap(),
    ]);
    assert_eq!(
        field(&reopened, &["payload", "report", "assessment"]),
        assessment
    );
    run(&["verify-plant", "--forecast", "prediction"]);
}

#[test]
fn head_grade_preserves_the_element_and_scores_the_original_dry_feed() {
    let production = include_str!("../../../tests/plant/production_supply_limited.toml");
    let mut fixture = Fixture::with_sources(
        "head-grade",
        "total-non-water-dry-matter/v1",
        production,
        HOUR,
    );
    let inspected = fixture.native_reader(&["inspect"]);
    let forecast = &field(&inspected, &["payload", "forecasts"])
        .as_array()
        .unwrap()[0];
    assert_eq!(
        field(forecast, &["metadata", "quantity"]).as_str(),
        Some("dry_feed_head_grade:Au")
    );
    assert_eq!(
        field(forecast, &["metadata", "unit"]).as_str(),
        Some("g_per_dry_t")
    );
    let grades = field(forecast, &["payload", "samples"]).as_array().unwrap();
    assert_eq!(
        grades.iter().map(Json::f64).collect::<Vec<_>>(),
        [Some(4.0), Some(1.0)]
    );

    // Leave the hard scenario intact. Zero feed is undefined even in only one weighted scenario.
    fixture.change(
        "production.toml",
        "available_dry_tonnes = \"100\"\n\n[[scenario]]",
        "available_dry_tonnes = \"0\"\n\n[[scenario]]",
    );
    let register = fixture.command(
        "register-plant",
        &[
            "--input",
            "production.toml",
            "--grinding",
            "grinding.toml",
            "--recovery",
            "recovery.toml",
            "--id",
            "partly-idle-grade",
            "--target",
            "head-grade",
            "--author-role",
            "synthetic",
            "--time-basis",
            "utc-unix-ns",
        ],
    );
    let refusal = fixture.refuse(&register, &NoClock).refusal.unwrap();
    assert_eq!(refusal.code, "FMINE-REF-109");
    assert!(refusal.what.contains("soft with zero processed dry feed"));

    fixture.production_observation();
    let descriptor = "observations/observation.toml";
    let original = fs::read_to_string(fixture.root.join(descriptor)).unwrap();
    fs::write(fixture.root.join(descriptor), original.replace("Au", "Cu")).unwrap();
    let refusal = fixture
        .refuse(&fixture.resolve("production", "prediction"), &NoClock)
        .refusal
        .unwrap();
    assert_eq!(refusal.code, "FMINE-REF-102");
    fs::write(fixture.root.join(descriptor), original).unwrap();

    // 2.5 g of feed gold in 1 t. Concentrate and tails contain 2 and 0.5 g, respectively.
    for (role, dry, assay) in [
        ("feed", "1000", "5/2"),
        ("concentrate", "100", "20"),
        ("tailings", "900", "5/9"),
    ] {
        fs::write(
            fixture.root.join(format!("observations/{role}.toml")),
            material(role, dry, assay, fixture.start),
        )
        .unwrap();
    }
    let end = fixture.start + HOUR;
    let result = execute_with_clock(
        &fixture.resolve("production", "prediction"),
        &fixture.root,
        &Clock(end + 2 * NS),
    );
    assert_eq!(result.exit_code, 0, "{}", result.to_json());
    fixture.update_head(&result);
    let payload = parse(result.payload_json.as_bytes()).unwrap();
    let admission = &field(&payload, &["source_admissions"]).as_array().unwrap()[0];
    let observation = field(admission, &["evidence", "observation"]);
    assert_eq!(field(observation, &["unit"]).as_str(), Some("g_per_dry_t"));
    assert_eq!(
        field(observation, &["exact_value", "numerator"]).as_str(),
        Some("5")
    );
    assert_eq!(
        field(observation, &["exact_value", "denominator"]).as_str(),
        Some("2")
    );

    for file in [
        "production.toml",
        "observations/observation.toml",
        "observations/feed.toml",
        "observations/concentrate.toml",
        "observations/tailings.toml",
    ] {
        fs::write(fixture.root.join(file), "edited after head-grade admission").unwrap();
    }
    let report = fixture.ok(
        "assess",
        &["--cohort", "production", "--as-of", &utc(end + 3 * NS)],
        end + 5 * NS,
    );
    let assessment = field(&report, &["report", "assessment"]);
    let summary = field(assessment, &["summary"]);
    assert_eq!(field(summary, &["n_resolved"]).u64(), Some(1));
    // Equal weights at 1 and 4 around 2.5 give CRPS 1.5 - 0.75.
    assert_eq!(field(summary, &["crps", "observed_mean"]).f64(), Some(0.75));
    let digest = field(assessment, &["digest"]).as_str().unwrap();
    let reopened = fixture.native_reader(&["report", "--assessment", digest]);
    assert_eq!(
        field(&reopened, &["payload", "report", "assessment"]),
        assessment
    );
    fixture.native_reader(&["verify-plant", "--forecast", "prediction"]);
}

#[test]
fn exact_plant_change_accounts_for_tonnage_grade_and_recovery_from_pinned_source() {
    let mut fixture = Fixture::new("recovered-metal");
    fixture.production_observation();
    let earlier = fixture.start;
    let later = earlier + HOUR;
    let end = later + HOUR;
    for file in ["production.toml", "grinding.toml", "recovery.toml"] {
        fixture.change(
            file,
            &format!("end_ns = \"{later}\""),
            &format!("end_ns = \"{end}\""),
        );
        fixture.change(
            file,
            &format!("start_ns = \"{earlier}\""),
            &format!("start_ns = \"{later}\""),
        );
    }
    for (alias, clock, rule) in [
        ("later", -28, PRODUCTION_RULE),
        ("zero-metal", -24, PRODUCTION_RULE),
        ("manual", -20, "synthetic-manual"),
    ] {
        fixture.ok(
            "register-plant",
            &[
                "--input",
                "production.toml",
                "--grinding",
                "grinding.toml",
                "--recovery",
                "recovery.toml",
                "--id",
                alias,
                "--target",
                "recovered-metal",
                "--author-role",
                alias,
                "--time-basis",
                "utc-unix-ns",
            ],
            earlier + clock * NS,
        );
        fixture.freeze(alias, alias, rule, earlier + (clock + 2) * NS);
    }
    let read = |fixture: &Fixture, baseline, current| {
        fixture.command(
            "explain-plant-change",
            &["--baseline", baseline, "--current", current],
        )
    };
    let unresolved = fixture.refuse(&read(&fixture, "prediction", "later"), &NoClock);
    assert!(
        unresolved
            .refusal
            .unwrap()
            .what
            .contains("source-resolved recovered-metal outcome")
    );
    let base = fixture.ok(
        "resolve-plant",
        &[
            "--cohort",
            "production",
            "--forecast",
            "prediction",
            "--input",
            "observations/observation.toml",
        ],
        later + 2 * NS,
    );
    let base_pin = fixture.head;
    fixture.change(
        "observations/observation.toml",
        &utc(later + NS),
        &utc(end + NS),
    );
    fixture.change("observations/observation.toml", "first-hour", "second-hour");
    for (role, dry, grade) in [
        ("feed", "2000", "20"),
        ("concentrate", "100", "200"),
        ("tailings", "1900", "200/19"),
    ] {
        fs::write(
            fixture.root.join(format!("observations/{role}.toml")),
            material_period(role, dry, grade, later, end),
        )
        .unwrap();
    }
    let current = fixture.ok(
        "resolve-plant",
        &[
            "--cohort",
            "later",
            "--forecast",
            "later",
            "--input",
            "observations/observation.toml",
        ],
        end + 2 * NS,
    );
    fixture.change("observations/observation.toml", "second-hour", "zero-metal");
    for (role, dry) in [
        ("feed", "2000"),
        ("concentrate", "100"),
        ("tailings", "1900"),
    ] {
        fs::write(
            fixture.root.join(format!("observations/{role}.toml")),
            material_period(role, dry, "0", later, end),
        )
        .unwrap();
    }
    fixture.ok(
        "resolve-plant",
        &[
            "--cohort",
            "zero-metal",
            "--forecast",
            "zero-metal",
            "--input",
            "observations/observation.toml",
        ],
        end + 4 * NS,
    );
    fs::write(fixture.root.join("supplied.toml"), format!(
        "[[outcome]]\nforecast = \"manual\"\nkind = \"published\"\navailable_at = \"{}\"\nvalue = \"0.020\"\nsource = \"synthetic:plant-balance\"\nvintage = \"manual\"\nlocator = \"supplied scalar\"\nsha256 = \"{}\"\n",
        utc(end + NS), sha256(b"synthetic scalar").to_hex(),
    )).unwrap();
    fixture.ok("outcome", &["--request", "supplied.toml"], end + 5 * NS);
    fixture.refuse(&read(&fixture, "prediction", "manual"), &NoClock);
    let wrong_order = fixture.refuse(&read(&fixture, "later", "prediction"), &NoClock);
    assert_eq!(wrong_order.refusal.unwrap().code, "FMINE-REF-102");
    let no_grade = fixture.refuse(&read(&fixture, "prediction", "zero-metal"), &NoClock);
    assert_eq!(no_grade.refusal.unwrap().code, "FMINE-REF-109");
    let stale = Command::ExplainPlantChange {
        journal: "journal".into(),
        head: base_pin,
        baseline: "prediction".into(),
        current: "later".into(),
        duration_adjusted: false,
    };
    fixture.refuse(&stale, &NoClock);

    for file in [
        "production.toml",
        "observations/observation.toml",
        "observations/feed.toml",
        "observations/concentrate.toml",
        "observations/tailings.toml",
    ] {
        fs::write(fixture.root.join(file), "edited after change evidence").unwrap();
    }
    let before = fs::read(fixture.root.join("journal")).unwrap();
    let explained = execute_with_clock(
        &read(&fixture, "prediction", "later"),
        &fixture.root,
        &NoClock,
    );
    assert_eq!(explained.exit_code, 0, "{}", explained.to_json());
    let payload = parse(explained.payload_json.as_bytes()).unwrap();
    let shown = fixture.native_reader(&[
        "explain-plant-change",
        "--baseline",
        "prediction",
        "--current",
        "later",
    ]);
    assert_eq!(field(&shown, &["payload"]), &payload);
    assert_eq!(
        field(&payload, &["baseline", "recovered_kg"]).as_str(),
        Some("1/125")
    );
    assert_eq!(
        field(&payload, &["current", "recovered_kg"]).as_str(),
        Some("1/50")
    );
    assert_eq!(
        field(&payload, &["baseline", "head_grade_g_per_dry_t"]).as_str(),
        Some("10")
    );
    assert_eq!(
        field(&payload, &["current", "head_grade_g_per_dry_t"]).as_str(),
        Some("20")
    );
    assert_eq!(field(&payload, &["change_kg"]).as_str(), Some("3/250"));
    for (driver, answer) in [
        ("dry_tonnes", "19/2000"),
        ("head_grade", "19/2000"),
        ("recovery", "-7/1000"),
    ] {
        assert_eq!(
            field(&payload, &["effects_kg", driver]).as_str(),
            Some(answer)
        );
    }
    let source_hash = |payload: &Json| {
        let admissions = field(payload, &["source_admissions"]).as_array().unwrap();
        field(
            admissions.last().unwrap(),
            &["evidence", "observation_sha256"],
        )
        .clone()
    };
    assert_eq!(
        *field(&payload, &["baseline", "evidence_sha256"]),
        source_hash(&base)
    );
    let new_admissions = field(&current, &["source_admissions"]).as_array().unwrap();
    let later_id = field(&payload, &["current", "forecast_id"]);
    let later_evidence = new_admissions
        .iter()
        .find(|entry| field(entry, &["forecast_id"]) == later_id)
        .unwrap();
    assert_eq!(
        field(&payload, &["current", "evidence_sha256"]),
        field(later_evidence, &["evidence", "observation_sha256"])
    );
    assert!(
        explained
            .rendered_markdown
            .unwrap()
            .contains("| **Total change** | **3/250** |")
    );
    let equal_duration = fixture.native_reader(&[
        "explain-plant-change",
        "--baseline",
        "prediction",
        "--current",
        "later",
        "--duration-adjusted",
    ]);
    let effects = field(&payload, &["effects_kg"]);
    let adjusted = field(&equal_duration, &["payload", "effects_kg"]);
    assert_eq!(field(adjusted, &["elapsed_hours"]).as_str(), Some("0"));
    for (original, adjusted_key) in [
        ("dry_tonnes", "dry_tonnes_per_elapsed_hour"),
        ("head_grade", "head_grade"),
        ("recovery", "recovery"),
    ] {
        assert_eq!(
            field(effects, &[original]),
            field(adjusted, &[adjusted_key])
        );
    }
    assert_eq!(fs::read(fixture.root.join("journal")).unwrap(), before);
}

#[test]
fn plant_change_separates_calendar_hours_from_realized_feed_rate() {
    let baseline_hours = 28 * 24;
    let current_hours = 31 * 24;
    let mut fixture = Fixture::with_sources(
        "recovered-metal",
        "total-non-water-dry-matter/v1",
        include_str!("../../../tests/plant/production_joint.toml"),
        baseline_hours * HOUR,
    );
    fixture.production_observation();
    let start = fixture.start;
    let middle = start + baseline_hours * HOUR;
    let end = middle + current_hours * HOUR;
    for file in ["production.toml", "grinding.toml", "recovery.toml"] {
        fixture.change(
            file,
            &format!("end_ns = \"{middle}\""),
            &format!("end_ns = \"{end}\""),
        );
        fixture.change(
            file,
            &format!("start_ns = \"{start}\""),
            &format!("start_ns = \"{middle}\""),
        );
    }
    fixture.ok(
        "register-plant",
        &[
            "--input",
            "production.toml",
            "--grinding",
            "grinding.toml",
            "--recovery",
            "recovery.toml",
            "--id",
            "later",
            "--target",
            "recovered-metal",
            "--author-role",
            "synthetic-model-role",
            "--time-basis",
            "utc-unix-ns",
        ],
        start - 28 * NS,
    );
    fixture.freeze("later", "later", PRODUCTION_RULE, start - 26 * NS);
    let baseline = execute_with_clock(
        &fixture.resolve("production", "prediction"),
        &fixture.root,
        &Clock(middle + 2 * NS),
    );
    assert_eq!(baseline.exit_code, 0, "{}", baseline.to_json());
    fixture.update_head(&baseline);
    let baseline_source = parse(baseline.payload_json.as_bytes()).unwrap();
    fixture.change(
        "observations/observation.toml",
        &utc(middle + NS),
        &utc(end + NS),
    );
    fixture.change(
        "observations/observation.toml",
        "first-hour",
        "later-period",
    );
    for (role, dry, grade) in [
        ("feed", "2000", "20"),
        ("concentrate", "100", "200"),
        ("tailings", "1900", "200/19"),
    ] {
        fs::write(
            fixture.root.join(format!("observations/{role}.toml")),
            material_period(role, dry, grade, middle, end),
        )
        .unwrap();
    }
    let current = execute_with_clock(
        &fixture.resolve("later", "later"),
        &fixture.root,
        &Clock(end + 2 * NS),
    );
    assert_eq!(current.exit_code, 0, "{}", current.to_json());
    fixture.update_head(&current);
    let current_source = parse(current.payload_json.as_bytes()).unwrap();

    let options = ["--baseline", "prediction", "--current", "later"];
    let default = fixture.command("explain-plant-change", &options);
    let unequal = fixture.refuse(&default, &NoClock).refusal.unwrap();
    assert_eq!(unequal.code, "FMINE-REF-102");
    assert!(unequal.what.contains("equal UTC duration"));
    for file in [
        "production.toml",
        "grinding.toml",
        "recovery.toml",
        "observations/observation.toml",
        "observations/feed.toml",
        "observations/concentrate.toml",
        "observations/tailings.toml",
    ] {
        fs::write(
            fixture.root.join(file),
            "edited after the original observations",
        )
        .unwrap();
    }
    let before = fs::read(fixture.root.join("journal")).unwrap();
    let shown = fixture.native_reader(&[
        "explain-plant-change",
        "--baseline",
        "prediction",
        "--current",
        "later",
        "--duration-adjusted",
    ]);
    let payload = field(&shown, &["payload"]);
    assert_eq!(
        field(payload, &["schema"]).as_str(),
        Some("fmine.plant-change.duration-adjusted.v1")
    );
    for (period, hours, rate, prior) in [
        ("baseline", "672", "1/672", &baseline_source),
        ("current", "744", "1/372", &current_source),
    ] {
        assert_eq!(
            field(payload, &[period, "elapsed_hours"]).as_str(),
            Some(hours)
        );
        assert_eq!(
            field(payload, &[period, "dry_tonnes_per_elapsed_hour"]).as_str(),
            Some(rate)
        );
        let admissions = field(prior, &["source_admissions"]).as_array().unwrap();
        let id = field(payload, &[period, "forecast_id"]);
        let admission = admissions
            .iter()
            .find(|entry| field(entry, &["forecast_id"]) == id)
            .unwrap();
        assert_eq!(
            field(payload, &[period, "evidence_sha256"]),
            field(admission, &["evidence", "observation_sha256"])
        );
    }
    // FACT: Exact known answers from enumerating the 24 paths between the four observed factors.
    for (driver, answer) in [
        ("elapsed_hours", "5009/3472000"),
        ("dry_tonnes_per_elapsed_hour", "1123/138880"),
        ("head_grade", "32659/3472000"),
        ("recovery", "-24079/3472000"),
    ] {
        assert_eq!(
            field(payload, &["effects_kg", driver]).as_str(),
            Some(answer)
        );
    }
    assert_eq!(field(payload, &["change_kg"]).as_str(), Some("3/250"));
    let adjusted = fixture.command(
        "explain-plant-change",
        &[
            "--baseline",
            "prediction",
            "--current",
            "later",
            "--duration-adjusted",
        ],
    );
    let report = execute_with_clock(&adjusted, &fixture.root, &NoClock);
    assert_eq!(report.exit_code, 0, "{}", report.to_json());
    assert_eq!(&parse(report.payload_json.as_bytes()).unwrap(), payload);
    let markdown = report.rendered_markdown.unwrap();
    assert!(markdown.contains("| Elapsed hours | 5009/3472000 |"));
    assert!(markdown.contains("| Dry tonnes per elapsed hour | 1123/138880 |"));
    assert!(markdown.contains("including downtime and idle time"));
    let reversed = fixture.command(
        "explain-plant-change",
        &[
            "--baseline",
            "later",
            "--current",
            "prediction",
            "--duration-adjusted",
        ],
    );
    assert_eq!(
        fixture.refuse(&reversed, &NoClock).refusal.unwrap().code,
        "FMINE-REF-102"
    );
    assert_eq!(fs::read(fixture.root.join("journal")).unwrap(), before);
}

#[test]
fn plant_observation_admission_refuses_incompatible_or_incomplete_sources_atomically() {
    for (path, from, to) in [
        (
            "observations/observation.toml",
            "synthetic-ball-mill",
            "another-circuit",
        ),
        (
            "observations/observation.toml",
            "synthetic-shift-blend",
            "another-blend",
        ),
        (
            "observations/observation.toml",
            "invented-ore-domain",
            "another-domain",
        ),
        (
            "observations/observation.toml",
            "total-non-water-dry-matter/v1",
            "wet",
        ),
        (
            "observations/observation.toml",
            "synthetic:plant-balance",
            "ineligible-source",
        ),
        (
            "observations/observation.toml",
            "complete-two-product/no-inventory-change",
            "unknown-inventory",
        ),
        (
            "observations/observation.toml",
            "element = \"Au\"",
            "element = \"Cu\"",
        ),
        (
            "observations/feed.toml",
            "synthetic-plant/v1",
            "another-boundary",
        ),
        ("observations/feed.toml", "unit = \"kg\"", "unit = \"lb\""),
        (
            "observations/concentrate.toml",
            "value = \"100\"",
            "value = \"101\"",
        ),
        (
            "observations/concentrate.toml",
            "value = \"80\"",
            "value = \"79\"",
        ),
        (
            "observations/tailings.toml",
            "material = \"tailings\"",
            "material = \"feed\"",
        ),
        (
            "observations/tailings.toml",
            "element = \"Au\"",
            "element = \"Cu\"",
        ),
        (
            "observations/observation.toml",
            "feed = \"feed.toml\"",
            "feed = \"unavailable.toml\"",
        ),
    ] {
        let fixture = Fixture::new("recovery");
        fixture.change(path, from, to);
        fixture.refuse(&fixture.resolve("monthly", "prediction"), &NoClock);
    }
    for target in [
        "throughput",
        "dry-tonnes",
        "contained-metal",
        "recovered-metal",
    ] {
        let fixture = Fixture::new(target);
        fixture.refuse(&fixture.resolve("monthly", "prediction"), &NoClock);
    }
    let fixture = Fixture::with_dry_basis("recovery", "another-declared-dry-basis");
    fixture.change(
        "observations/observation.toml",
        "total-non-water-dry-matter/v1",
        "another-declared-dry-basis",
    );
    fixture.refuse(&fixture.resolve("monthly", "prediction"), &NoClock);
    let mut fixture = Fixture::new("recovery");
    fixture.freeze(
        "wrong-rule",
        "prediction",
        "arbitrary-supplied-rule",
        fixture.start - 30 * NS,
    );
    fixture.refuse(&fixture.resolve("wrong-rule", "prediction"), &NoClock);
    fixture.refuse(&fixture.resolve("absent", "prediction"), &NoClock);
    fixture.change(
        "observations/feed.toml",
        &format!("start_ns = \"{}\"", fixture.start),
        &format!("start_ns = \"{}\"", fixture.start + NS),
    );
    fixture.refuse(&fixture.resolve("monthly", "prediction"), &NoClock);

    let fixture = Fixture::new("recovery");
    for (role, dry) in [
        ("feed", "1000"),
        ("concentrate", "100"),
        ("tailings", "900"),
    ] {
        fs::write(
            fixture.root.join(format!("observations/{role}.toml")),
            material(role, dry, "0", fixture.start),
        )
        .unwrap();
    }
    fixture.refuse(&fixture.resolve("monthly", "prediction"), &NoClock);

    let fixture = Fixture::new("recovery");
    // Each source remains below 64 KiB; the combined operation must still refuse without truncation.
    for role in ["feed", "concentrate", "tailings"] {
        let path = fixture.root.join(format!("observations/{role}.toml"));
        let text = fs::read_to_string(&path).unwrap();
        fs::write(path, format!("{text}\n#{}\n", "padding".repeat(4500))).unwrap();
    }
    fixture.refuse(&fixture.resolve("monthly", "prediction"), &NoClock);
}

#[test]
fn observation_availability_respects_physical_end_and_the_earliest_writer_clock() {
    let fixture = Fixture::new("recovery");
    fixture.refuse(
        &fixture.resolve("monthly", "prediction"),
        &Clock(fixture.start + HOUR + NS), // lower bound is physical end, before declared availability.
    );
    fixture.change(
        "observations/observation.toml",
        &utc(fixture.start + HOUR + NS),
        &utc(fixture.start + HOUR),
    );
    fixture.refuse(&fixture.resolve("monthly", "prediction"), &NoClock);
}

fn rewrite_history(root: &Path, name: &str, mut records: Vec<Record>) -> Digest32 {
    let mut previous = Digest32::default();
    let mut bytes = Vec::new();
    for record in &mut records {
        record.previous = previous;
        bytes.extend(record.to_line().unwrap());
        previous = record.chain_head().unwrap();
    }
    fs::write(root.join(name), bytes).unwrap();
    previous
}

#[test]
fn recomputation_rejects_semantic_tampering_even_with_a_valid_rebuilt_journal_chain() {
    let mut fixture = Fixture::new("recovery");
    let result = execute_with_clock(
        &fixture.resolve("monthly", "prediction"),
        &fixture.root,
        &Clock(fixture.start + HOUR + 3 * NS),
    );
    assert_eq!(result.exit_code, 0, "{}", result.to_json());
    fixture.update_head(&result);
    let records = Journal::open_read(&fixture.root.join("journal"), Some(fixture.head))
        .unwrap()
        .records()
        .to_vec();
    let source = fs::read_to_string(fixture.root.join("observations/feed.toml")).unwrap();
    let changed = source.replace(
        "retained-observation-marker-feed",
        "mutatedx-observation-marker-feed",
    );
    assert_eq!(source.len(), changed.len());
    for (i, mutation) in [
        "version2",
        "version14",
        "legacy",
        "wrong-table",
        "scalar",
        "forecast-id",
        "cohort-digest",
        "source",
        "source-and-hash",
    ]
    .into_iter()
    .enumerate()
    {
        let mut copy = records.clone();
        let Entry::Operation(operation) = &mut copy.last_mut().unwrap().entry else {
            panic!("source-derived outcome operation")
        };
        *operation = match mutation {
            "version2" => operation.replace(
                "fmine.forecast-operation.v16",
                "fmine.forecast-operation.v2",
            ),
            "version14" => operation.replace(
                "fmine.forecast-operation.v16",
                "fmine.forecast-operation.v14",
            ),
            "legacy" => operation.replacen("schema = \"fmine.forecast-operation.v16\"\n", "", 1),
            "wrong-table" => operation.replace("[[plant_outcome]]", "[[outcome]]"),
            "scalar" => operation.replace(
                &format!("value_bits = \"{:016x}\"", 0.8_f64.to_bits()),
                &format!("value_bits = \"{:016x}\"", 0.9_f64.to_bits()),
            ),
            "forecast-id" | "cohort-digest" => {
                let key = if mutation == "forecast-id" {
                    "forecast_id"
                } else {
                    "cohort_digest"
                };
                let line = operation
                    .lines()
                    .find(|line| line.starts_with(&format!("{key} = ")))
                    .unwrap();
                operation.replacen(
                    line,
                    &format!("{key} = \"{}\"", Digest32::default().to_hex()),
                    1,
                )
            }
            "source" => operation.replace(
                "retained-observation-marker-feed",
                "mutatedx-observation-marker-feed",
            ),
            "source-and-hash" => operation
                .replace(
                    "retained-observation-marker-feed",
                    "mutatedx-observation-marker-feed",
                )
                .replacen(
                    &sha256(source.as_bytes()).to_hex(),
                    &sha256(changed.as_bytes()).to_hex(),
                    1,
                ),
            _ => unreachable!(),
        };
        let name = format!("tampered-{i}");
        let head = rewrite_history(&fixture.root, &name, copy);
        let before = fs::read(fixture.root.join(&name)).unwrap();
        let result = execute_with_clock(
            &Command::Inspect {
                journal: name.clone().into(),
                head: Some(head),
            },
            &fixture.root,
            &NoClock,
        );
        assert_ne!(result.exit_code, 0, "{mutation}: {}", result.to_json());
        assert_eq!(fs::read(fixture.root.join(name)).unwrap(), before);
    }
}
