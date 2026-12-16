//! Synthetic acceptance for explicit investigation of a retained monitor alarm.
//! Invented clocks, roles and evidence do not authenticate a human or establish a causal diagnosis.

#![cfg(test)]
#![allow(clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_calib::record::{parse_hex32, parse_utc};
use fmine_claim::forecast_journal::{Entry, Record, validate_chain};
use fmine_cli::Envelope;
use fmine_cli::forecast_journal::{Command, execute_with_clock};
use fmine_core::hash::Digest32;
use fmine_io::forecast::Journal as DurableJournal;
use fmine_runtime::{ClockError, WallClock};

const SECOND: i64 = 1_000_000_000;
const CUT: &str = "2031-01-10T00:00:00Z";
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Clock(i64);
impl WallClock for Clock {
    fn now_ns(&self) -> Result<i64, ClockError> {
        Ok(self.0)
    }
}

struct NoClock;
impl WallClock for NoClock {
    fn now_ns(&self) -> Result<i64, ClockError> {
        panic!("historical inspection must not sample a clock")
    }
}

fn ns(text: &str) -> i64 {
    parse_utc(text).expect("synthetic UTC") * SECOND
}

fn digest_field(json: &str, field: &str) -> Digest32 {
    let value = json
        .split_once(&format!("\"{field}\":\""))
        .unwrap_or_else(|| panic!("missing {field}: {json}"))
        .1
        .split('"')
        .next()
        .expect("string field");
    Digest32(parse_hex32(value).expect("canonical digest"))
}

fn assessment(json: &str) -> &str {
    json.split_once("\"assessment\":")
        .expect("assessment")
        .1
        .split_once(",\"checkpoints\":")
        .expect("checkpoints")
        .0
}

struct Journal {
    root: PathBuf,
    path: PathBuf,
    head: Digest32,
    requests: usize,
}

impl Journal {
    fn new() -> Self {
        Self::new_at("2030-01-01T00:00:00Z")
    }

    fn new_at(at: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "fmine-investigations-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("fresh test directory");
        let path = root.join("forecasts.journal");
        let mut journal = Self {
            root,
            path,
            head: Digest32::default(),
            requests: 0,
        };
        journal.ok(
            Command::Init {
                journal: journal.path.clone(),
                cell_id: "synthetic-investigation-cell".into(),
                clock_skew_ns: 0,
            },
            at,
        );
        journal
    }

    fn ok(&mut self, command: Command, at: &str) -> String {
        let result = execute_with_clock(&command, &self.root, &Clock(ns(at)));
        assert_eq!(result.exit_code, 0, "{result:?}");
        self.head = digest_field(&result.payload_json, "head");
        result.payload_json
    }

    fn request(&mut self, text: &str) -> Command {
        let request = self.root.join(format!("request-{}.toml", self.requests));
        self.requests += 1;
        fs::write(&request, text).expect("synthetic request");
        let journal = self.path.clone();
        let head = self.head;
        match text.lines().next().expect("table") {
            "[[forecast]]" => Command::Register {
                journal,
                head,
                request,
            },
            "[[cohort]]" => Command::Freeze {
                journal,
                head,
                request,
            },
            "[[outcome]]" => Command::Outcome {
                journal,
                head,
                request,
            },
            "[[investigation]]" | "[[spatial_investigation]]" => Command::Investigate {
                journal,
                head,
                request,
            },
            "[[investigation_resolution]]" => Command::ResolveInvestigation {
                journal,
                head,
                request,
            },
            "[[investigation_rearm]]" => Command::RearmInvestigation {
                journal,
                head,
                request,
            },
            table => panic!("unexpected table {table}"),
        }
    }

    fn append(&mut self, text: &str, at: &str) -> String {
        let request = self.request(text);
        self.ok(request, at)
    }

    fn refuse(&self, command: &Command, at: &str) -> Envelope {
        let before = fs::read(&self.path).expect("before refusal");
        let result = execute_with_clock(command, &self.root, &Clock(ns(at)));
        assert_ne!(result.exit_code, 0, "{result:?}");
        assert!(result.refusal.is_some(), "{result:?}");
        assert_eq!(before, fs::read(&self.path).expect("after refusal"));
        result
    }

    fn report(&self, digest: Digest32) -> Envelope {
        let result = execute_with_clock(
            &Command::Report {
                journal: self.path.clone(),
                head: Some(self.head),
                assessment: digest,
                provenance: None,
                timestamp: None,
            },
            &self.root,
            &NoClock,
        );
        assert_eq!(result.exit_code, 0, "{result:?}");
        result
    }

    fn assess(&mut self, at: &str) -> String {
        self.ok(
            Command::Assess {
                journal: self.path.clone(),
                head: self.head,
                cohort: "original".into(),
                as_of: at.into(),
                selector: "first-published".into(),
                expected_digest: None,
            },
            at,
        )
    }
}

fn forecast(alias: &str, due: &str) -> String {
    format!(
        "[[forecast]]\nid = \"{alias}\"\nmodel_key = \"synthetic:gaussian\"\noutcome_due = \"{due}\"\nkind = \"gaussian\"\nmean = \"0\"\nstd_dev = \"1\"\n"
    )
}

fn cohort(name: &str, member: &str) -> String {
    format!(
        "[[cohort]]\nname = \"{name}\"\nmembers = \"{member}\"\nresolution_rule = \"Synthetic annual output\"\neligible_sources = \"synthetic:issuer\"\nalpha = \"0.2\"\nmin_calibration_n = 35\nrho_low = \"0\"\nrho_high = \"0.5\"\noutcome_lo = \"-10\"\noutcome_hi = \"10\"\ncusum_reference_value = \"0.5\"\ncusum_threshold = \"2\"\ncusum_support = \"Synthetic annual output\"\ncusum_reference_assumption = \"Declared Gaussian residual reference\"\ncusum_tuning_basis = \"Illustrative only; no ARL validation\"\ncusum_order = \"{member}\"\n"
    )
}

fn seeded(value: i32) -> (Journal, String, Digest32) {
    let mut journal = Journal::new();
    journal.append(
        &forecast("first", "2030-12-31T00:00:00Z"),
        "2030-01-02T00:00:00Z",
    );
    journal.append(&cohort("original", "first"), "2030-01-03T00:00:00Z");
    journal.append(
        &format!(
            "[[outcome]]\nforecast = \"first\"\nkind = \"published\"\navailable_at = \"2031-01-02T00:00:00Z\"\nvalue = \"{value}\"\nsource = \"synthetic:issuer\"\nvintage = \"original\"\nlocator = \"Synthetic!A1\"\nsha256 = \"{}\"\n",
            "11".repeat(32)
        ),
        "2031-01-03T00:00:00Z",
    );
    let saved = journal.assess(CUT);
    let digest = digest_field(assessment(&saved), "digest");
    (journal, saved, digest)
}

fn open(id: &str, digest: Digest32) -> String {
    format!(
        "[[investigation]]\nid = \"{id}\"\nassessment = \"{}\"\nmonitor = \"cusum\"\nowner_role = \"model-reviewer\"\ndeadline = \"2031-01-20T00:00:00Z\"\nhypotheses = \"HYP-1: Input measurement bias|HYP-2: Model location drift\"\nprobes = \"Check source measurements|Compare an independent sample\"\n",
        digest.to_hex()
    )
}

fn resolve(id: &str) -> String {
    format!(
        "[[investigation_resolution]]\nid = \"{id}\"\nkind = \"false_alarm_logged\"\nhuman_review = \"human\"\nhuman_role = \"review-committee\"\nrationale = \"Synthetic review records a retained false alarm\"\nevidence = \"synthetic:review-note-1\"\n"
    )
}

fn rearm(id: &str, cohort: &str) -> String {
    format!("[[investigation_rearm]]\nid = \"{id}\"\ncohort = \"{cohort}\"\n")
}

#[test]
fn gold_coverage_case_retains_first_crossing_after_a_hit_and_restatement() {
    use fmine_io::omf::json::{Json, parse};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for control in [false, true] {
        let mut journal = Journal::new_at("2023-12-01T00:00:00Z");
        let support = "Example Ridge / North pit to mill A / project_100_pct / F2_metal_au@v1";
        for (i, due) in ["2024-04-01", "2024-07-01", "2024-10-01", "2025-01-01"]
            .iter()
            .enumerate()
        {
            let q = i + 1;
            let (lo, hi) = if control {
                ("0.8", "1.1")
            } else if q < 4 {
                ("1.02", "1.08")
            } else {
                ("0.95", "1.05")
            };
            journal.append(&format!(
                "[[forecast]]\nid = \"q{q}\"\nmodel_key = \"synthetic:F2:q{q}\"\noutcome_due = \"{due}T00:00:00Z\"\nkind = \"interval\"\nlo = \"{lo}\"\nhi = \"{hi}\"\nnominal = \"0.8\"\n"
            ), &format!("2023-12-0{}T00:00:00Z", q+1));
        }
        journal.append(&format!(
            "[[cohort]]\nname = \"original\"\nmembers = \"q1,q2,q3,q4\"\nresolution_rule = \"Original quarterly mill feed over stock-adjusted delivery\"\neligible_sources = \"synthetic:pack\"\nalpha = \"0.2\"\nmonitor_alarm_alpha = \"0.05\"\nmonitor_support = \"{support}\"\nmonitor_conditional_null = \"Assume conditional hit probability 0.8 in quarter order\"\nmonitor_order = \"q1,q2,q3,q4\"\n"
        ), "2023-12-06T00:00:00Z");
        // DESIGN. The entire invented pack is supplied at one later cut. Check the exact ratios
        // before converting to the journal's declared binary64 observations.
        let (json, status) = fmine_cli::run(
            &[
                "recon",
                "run",
                "--input",
                "tests/recon/gold_pack.toml",
                "--json",
            ]
            .map(String::from),
            &root,
        );
        assert_eq!(status, 0, "{json}");
        let pack = parse(json.as_bytes()).expect("pack");
        let p = pack.get("payload").expect("payload");
        let hash = p
            .get("source")
            .and_then(|s| s.get("sha256"))
            .and_then(Json::as_str)
            .expect("source hash");
        let rows = p
            .get("quarters")
            .and_then(Json::as_array)
            .expect("quarters");
        for (i, row) in rows[..4].iter().enumerate() {
            let q = i + 1;
            let f = &row
                .get("factors")
                .and_then(Json::as_array)
                .expect("factors")[1];
            assert_eq!(f.get("key").and_then(Json::as_str), Some("F2_metal_au@v1"));
            let ratio = f.get("ratio").and_then(Json::as_str).expect("ratio");
            assert_eq!(ratio, if q == 1 { "5/6" } else { "1/1" });
            let (n, d) = ratio.split_once('/').expect("fraction");
            let value = n.parse::<f64>().expect("n") / d.parse::<f64>().expect("d");
            journal.append(&format!(
                "[[outcome]]\nforecast = \"q{q}\"\nkind = \"published\"\navailable_at = \"2026-01-02T00:00:00Z\"\nvalue = \"{value}\"\nsource = \"synthetic:pack\"\nvintage = \"original\"\nlocator = \"gold_pack.toml 2024Q{q} F2_metal_au@v1\"\nsha256 = \"{hash}\"\n"
            ), &format!("2026-01-0{}T00:00:00Z", q+2));
        }
        let saved = journal.assess("2026-01-07T00:00:00Z");
        let digest = digest_field(assessment(&saved), "digest");
        let request = open("original-f2", digest).replace("\"cusum\"", "\"coverage\"");
        if control {
            let command = journal.request(&request);
            let result = journal.refuse(&command, "2026-01-08T00:00:00Z");
            assert!(
                result
                    .refusal
                    .expect("refusal")
                    .what
                    .contains("no retained alarm")
            );
            continue;
        }
        // INFERENCE. With p = 4/5, misses give E_1 = 5/2, E_2 = 25/3, E_3 = 125/4 > 20.
        // One subsequent hit reduces E_4 to 125/16. It cannot withdraw the alarm.
        let saved_json = parse(saved.as_bytes()).expect("assessment JSON");
        let current = saved_json
            .get("report")
            .and_then(|report| report.get("assessment"))
            .and_then(|a| a.get("coverage_monitor"))
            .and_then(|m| m.get("e_value"))
            .and_then(Json::f64)
            .expect("current evidence");
        assert!((current - 125.0 / 16.0).abs() < 1e-10);
        let opened = journal.append(&request, "2026-01-08T00:00:00Z");
        let doc = parse(opened.as_bytes()).expect("opened");
        let cases = doc
            .get("investigations")
            .and_then(Json::as_array)
            .expect("cases");
        assert_eq!(cases.len(), 1);
        let case = &cases[0];
        assert_eq!(
            case.get("owner_role").and_then(Json::as_str),
            Some("model-reviewer")
        );
        assert_eq!(case.get("state").and_then(Json::as_str), Some("open"));
        let trigger = case.get("trigger").expect("trigger");
        let at = trigger.get("at_first_crossing").expect("frozen evidence");
        assert_eq!(
            at.get("interval"),
            Some(&parse(b"[1.02,1.08]").expect("interval"))
        );
        assert_eq!(
            at.get("assumption_verified").and_then(Json::as_bool),
            Some(false)
        );
        assert_eq!(at.get("support").and_then(Json::as_str), Some(support));
        assert_eq!(at.get("n_observed").and_then(Json::u64), Some(3));
        assert_eq!(at.get("hits").and_then(Json::u64), Some(0));
        assert_eq!(at.get("hit").and_then(Json::as_bool), Some(false));
        assert_eq!(
            at.get("assessment_cut_ns").and_then(Json::i64),
            Some(ns("2026-01-07T00:00:00Z"))
        );
        for (key, expected) in [
            ("threshold", 20.0),
            ("e_value", 125.0 / 4.0),
            ("null_probability", 0.8),
        ] {
            assert!((at.get(key).and_then(Json::f64).expect(key) - expected).abs() < 1e-10);
        }
        assert!(opened.contains("gold_pack.toml 2024Q3 F2_metal_au@v1"));
        let duplicate = journal.request(&request.replace("original-f2", "retry"));
        journal.refuse(&duplicate, "2026-01-09T00:00:00Z");
        journal.append(&format!(
            "[[outcome]]\nforecast = \"q3\"\nkind = \"restated\"\navailable_at = \"2026-01-10T00:00:00Z\"\nvalue = \"1.05\"\nsource = \"synthetic:pack\"\nvintage = \"correction\"\nlocator = \"Synthetic correction Q3\"\nsha256 = \"{}\"\nsupersedes = 1\n",
            fmine_core::hash::sha256(b"synthetic Q3 correction 1.05")
        ), "2026-01-11T00:00:00Z");
        let inspected = execute_with_clock(
            &Command::Inspect {
                journal: journal.path.clone(),
                head: Some(journal.head),
            },
            &journal.root,
            &NoClock,
        );
        let replay = parse(inspected.payload_json.as_bytes()).expect("inspect");
        assert_eq!(replay.get("investigations"), doc.get("investigations"));
        let md = inspected.rendered_markdown.expect("markdown");
        assert!(md.contains("0 of 3 original observations"));
        assert!(md.contains("31.250000 against a threshold of 20.000000"));
        assert_eq!(
            assessment(&journal.report(digest).payload_json),
            assessment(&saved)
        );
    }
}

#[test]
fn cusum_alarm_opens_resolves_and_rearms_without_erasing_saved_evidence() {
    let (mut journal, original, digest) = seeded(3);
    // Independent recurrence: max(0, 0 + 3 - .5) = 2.5 >= threshold 2.
    assert!(original.contains("\"upper\":2.5,\"lower\":0,"));
    assert!(original.contains("\"first_crossing\":1,\"alarmed\":true"));
    let prefix = fs::read(&journal.path).expect("original prefix");
    let opened = journal.append(&open("case-1", digest), "2031-01-11T00:00:00Z");
    assert!(opened.contains("\"state\":\"open\""), "{opened}");
    assert!(opened.contains(&digest.to_hex()), "{opened}");
    assert!(opened.contains("HYP-1: Input measurement bias"));
    assert!(opened.contains("Check source measurements"));
    let resolved = journal.append(&resolve("case-1"), "2031-01-12T00:00:00Z");
    assert!(resolved.contains("\"state\":\"resolved\""), "{resolved}");
    assert!(resolved.contains("false_alarm_logged"));
    journal.append(
        &forecast("next", "2031-12-31T00:00:00Z"),
        "2031-01-13T00:00:00Z",
    );
    journal.append(&cohort("future", "next"), "2031-01-14T00:00:00Z");
    let rearmed = journal.append(&rearm("case-1", "future"), "2031-01-15T00:00:00Z");
    assert!(rearmed.contains("\"state\":\"rearmed\""), "{rearmed}");
    assert!(rearmed.contains("\"v18\":3"), "{rearmed}");
    assert!(
        fs::read(&journal.path)
            .expect("extended journal")
            .starts_with(&prefix)
    );
    let report = journal.report(digest);
    assert_eq!(assessment(&report.payload_json), assessment(&original));
    assert_eq!(report.to_json(), journal.report(digest).to_json());
    let before = fs::read(&journal.path).expect("before inspect");
    let inspected = execute_with_clock(
        &Command::Inspect {
            journal: journal.path.clone(),
            head: Some(journal.head),
        },
        &journal.root,
        &NoClock,
    );
    assert_eq!(inspected.exit_code, 0, "{inspected:?}");
    assert!(inspected.payload_json.contains("\"state\":\"rearmed\""));
    assert_eq!(before, fs::read(&journal.path).expect("after inspect"));
}

#[test]
fn opening_requires_a_saved_alarm_exact_monitor_and_future_deadline() {
    let (mut calm, _, no_alarm) = seeded(0);
    let command = calm.request(&open("quiet", no_alarm));
    calm.refuse(&command, "2031-01-11T00:00:00Z");
    let (mut journal, _, digest) = seeded(3);
    let valid = open("case-1", digest);
    for bad in [
        open("case-1", Digest32([9; 32])),
        valid.replace("monitor = \"cusum\"", "monitor = \"coverage\""),
        valid.replace("2031-01-20T00:00:00Z", "2031-01-11T00:00:00Z"),
        valid.replace("owner_role = \"model-reviewer\"", "owner_role = \"\""),
        format!("{valid}opened_at = \"2030-01-01T00:00:00Z\"\n"),
    ] {
        let command = journal.request(&bad);
        journal.refuse(&command, "2031-01-11T00:00:00Z");
    }
    let opened = journal.append(&valid, "2031-01-11T00:00:00Z");
    assert!(opened.contains("\"v18\":1"));
}

#[test]
fn another_assessment_cannot_reopen_the_same_original_crossing_and_stale_heads_are_atomic() {
    let (mut journal, _, digest) = seeded(3);
    let stale = journal.request(&open("stale", digest));
    journal.append(&open("case-1", digest), "2031-01-11T00:00:00Z");
    let result = journal.refuse(&stale, "2031-01-12T00:00:00Z");
    assert_eq!(result.refusal.expect("stale refusal").code, "FMINE-REF-502");
    let later = journal.assess("2031-01-12T00:00:00Z");
    let new_digest = digest_field(assessment(&later), "digest");
    assert_ne!(
        digest, new_digest,
        "the cut changed, the original crossing did not"
    );
    let duplicate = journal.request(&open("case-2", new_digest));
    journal.refuse(&duplicate, "2031-01-13T00:00:00Z");
}

#[test]
fn resolution_needs_explicit_human_review_and_rearm_needs_a_new_prospective_cohort() {
    let (mut journal, _, digest) = seeded(3);
    journal.append(&open("case-1", digest), "2031-01-11T00:00:00Z");
    let premature = journal.request(&rearm("case-1", "original"));
    journal.refuse(&premature, "2031-01-12T00:00:00Z");
    for bad in [
        resolve("case-1").replace("human_review = \"human\"", "human_review = \"agent\""),
        resolve("case-1").replace("human_review = \"human\"\n", ""),
        resolve("case-1").replace("kind = \"false_alarm_logged\"", "kind = \"silent_retrain\""),
        resolve("case-1").replace("evidence = \"synthetic:review-note-1\"", "evidence = \"\""),
        resolve("missing"),
    ] {
        let command = journal.request(&bad);
        journal.refuse(&command, "2031-01-12T00:00:00Z");
    }
    journal.append(
        &forecast("pre", "2031-12-31T00:00:00Z"),
        "2031-01-12T00:00:00Z",
    );
    journal.append(&cohort("pre-resolution", "pre"), "2031-01-13T00:00:00Z");
    journal.append(&resolve("case-1"), "2031-01-14T00:00:00Z");
    for bad in [
        resolve("case-1"),
        rearm("case-1", "original"),
        rearm("case-1", "pre-resolution"),
    ] {
        let command = journal.request(&bad);
        journal.refuse(&command, "2031-01-15T00:00:00Z");
    }
    journal.append(
        &forecast("next", "2031-12-31T00:00:00Z"),
        "2031-01-16T00:00:00Z",
    );
    journal.append(&cohort("future", "next"), "2031-01-17T00:00:00Z");
    journal.append(&rearm("case-1", "future"), "2031-01-18T00:00:00Z");
    let repeated = journal.request(&rearm("case-1", "future"));
    journal.refuse(&repeated, "2031-01-19T00:00:00Z");
}

fn write_chain(path: &Path, records: &mut [Record]) -> Digest32 {
    let mut head = Digest32::default();
    for record in records.iter_mut() {
        record.previous = head;
        head = record.chain_head().expect("synthetic frame digest");
    }
    validate_chain(records).expect("valid byte chain before semantic replay");
    let bytes: Vec<_> = records
        .iter()
        .flat_map(|record| record.to_line().expect("frame"))
        .collect();
    fs::write(path, bytes).expect("synthetic mutation");
    head
}

#[test]
fn semantic_replay_rejects_schema_downgrades_and_unrelated_upgrades_after_rechaining() {
    let (mut journal, _, digest) = seeded(3);
    journal.append(&open("case-1", digest), "2031-01-11T00:00:00Z");
    let snapshot =
        DurableJournal::open_read(&journal.path, Some(journal.head)).expect("saved journal");
    for (name, from, to) in [
        (
            "downgrade",
            "fmine.forecast-operation.v18",
            "fmine.forecast-operation.v2",
        ),
        (
            "upgrade",
            "fmine.forecast-operation.v2",
            "fmine.forecast-operation.v18",
        ),
        (
            "unknown",
            "fmine.forecast-operation.v18",
            "fmine.forecast-operation.v999",
        ),
    ] {
        let mut records = snapshot.records().to_vec();
        for record in &mut records {
            if let Entry::Operation(request) = &mut record.entry {
                *request = request.replacen(from, to, 1);
            }
        }
        let path = journal.root.join(format!("{name}.journal"));
        let head = write_chain(&path, &mut records);
        let refused = execute_with_clock(
            &Command::Inspect {
                journal: path,
                head: Some(head),
            },
            &journal.root,
            &NoClock,
        );
        assert_ne!(refused.exit_code, 0, "{name}: {refused:?}");
        assert_eq!(
            refused.refusal.expect("semantic refusal").code,
            "FMINE-REF-107"
        );
    }
}

#[test]
fn investigation_verbs_are_registered_and_require_explicit_clock_and_request_flags() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let head = "ab".repeat(32);
    let docs = fmine_cli::invoke(&["robot-docs".into()], &root).0;
    assert_eq!(docs.exit_code, 0);
    for verb in [
        "investigate",
        "resolve-investigation",
        "rearm-investigation",
    ] {
        let args: Vec<String> = [
            "forecast",
            "journal",
            verb,
            "--journal",
            "forecast.journal",
            "--head",
            &head,
            "--request",
            "request.toml",
            "--trust-host-clock",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert!(fmine_cli::parse_args(&args, &root).is_ok(), "{verb}");
        assert!(
            docs.payload_json
                .contains(&format!("forecast journal {verb}")),
            "{verb}"
        );
        let mut without_clock = args.clone();
        without_clock.pop();
        assert!(fmine_cli::parse_args(&without_clock, &root).is_err());
        let mut extra = args;
        extra.extend(["--recorded-at".into(), "2025-01-01T00:00:00Z".into()]);
        assert!(fmine_cli::parse_args(&extra, &root).is_err());
    }
}

fn spatial_input(count: usize) -> String {
    let mut input = String::from(
        "schema = \"fmine.spatial-monitor.v1\"\nmodel_id = \"synthetic-front\"\ntarget_unit = \"g/t\"\ncoordinate_frame = \"local-metre-grid\"\nsupport = \"mining_polygon\"\nnugget_var = \"0.25\"\nsill_var = \"0.75\"\nrange_m = \"30\"\nmax_neighbors = 4\nalpha = \"0.05\"\nregistered_ns = 10\n",
    );
    for index in 0..count {
        input.push_str(&format!(
            "\n[[observation]]\nid = \"polygon-{index}\"\navailable_ns = {}\nprediction_registered_ns = 20\nx_m = \"{}\"\ny_m = \"0\"\nz_m = \"0\"\nprior_mean = \"5\"\nobserved_value = \"11\"\ntarget_unit = \"g/t\"\ncoordinate_frame = \"local-metre-grid\"\nsupport = \"mining_polygon\"\nlocator = \"synthetic:polygon-{index}\"\n",
            index + 30, index * 10_000,
        ));
    }
    input
}

fn spatial_open(id: &str, input: &str, cut: i64) -> String {
    format!(
        "[[spatial_investigation]]\nid = \"{id}\"\ninput = \"{input}\"\nas_of_ns = {cut}\nmonitor = \"spatial_location\"\nowner_role = \"geology-reviewer\"\ndeadline = \"2031-01-20T00:00:00Z\"\nhypotheses = \"HYP-MODEL: Location or covariance drift|HYP-MEASURE: Sample preparation changed\"\nprobes = \"Review retained sample split|Check model support\"\n"
    )
}

#[test]
fn spatial_alarm_is_durable_resolvable_and_replays_without_mutable_source_files() {
    let mut journal = Journal::new();
    let worksheet = spatial_input(40);
    let source = journal.root.join("front.toml");
    fs::write(&source, &worksheet).expect("source worksheet");
    let opened = journal.append(
        &spatial_open("spatial-1", "front.toml", 69),
        "2031-01-11T00:00:00Z",
    );
    for expected in [
        "\"v19\":1",
        "\"kind\":\"spatial\"",
        "\"monitor\":\"spatial_location\"",
        "\"state\":\"open\"",
        "\"prospective_registration_verified\":false",
        "\"evidence\":\"Assumed\"",
        "HYP-MODEL: Location or covariance drift",
        "synthetic:polygon-",
    ] {
        assert!(opened.contains(expected), "missing {expected}: {opened}");
    }
    let opening_digest = digest_field(&opened, "opening_digest");
    let inspect = Command::Inspect {
        journal: journal.path.clone(),
        head: Some(journal.head),
    };
    let original = execute_with_clock(&inspect, &journal.root, &NoClock);
    assert_eq!(original.exit_code, 0, "{original:?}");
    // Retain the source under another name; history must not consult its old path on reopen.
    fs::rename(&source, journal.root.join("retained-front.toml")).expect("move source");
    let repeated = execute_with_clock(&inspect, &journal.root, &NoClock);
    assert_eq!(original.payload_json, repeated.payload_json);
    assert_eq!(original.rendered_markdown, repeated.rendered_markdown);
    let resolved = journal.append(&resolve("spatial-1"), "2031-01-12T00:00:00Z");
    assert!(resolved.contains("\"state\":\"resolved\""));
    assert_eq!(digest_field(&resolved, "opening_digest"), opening_digest);
    assert!(resolved.contains("\"v18\":1,\"v19\":1"));

    fs::write(journal.root.join("extended.toml"), spatial_input(45)).expect("extended worksheet");
    let duplicate = journal.request(&spatial_open("spatial-2", "extended.toml", 74));
    assert_eq!(
        journal
            .refuse(&duplicate, "2031-01-13T00:00:00Z")
            .refusal
            .expect("duplicate")
            .code,
        "FMINE-REF-507"
    );
}

#[test]
fn spatial_investigation_refuses_absent_alarms_future_cuts_and_unretained_evidence() {
    let mut journal = Journal::new();
    let worksheet = spatial_input(40);
    let source_hash = fmine_core::hash::sha256(worksheet.as_bytes());
    fs::write(journal.root.join("front.toml"), worksheet).expect("source");
    for request in [
        spatial_open("case", "front.toml", 30),
        spatial_open("case", "front.toml", ns("2032-01-01T00:00:00Z")),
        spatial_open("case", "missing.toml", 69),
        spatial_open("case", "front.toml", 69).replace("spatial_location", "cusum"),
        spatial_open("case", "front.toml", 69).replace("as_of_ns = 69", "as_of_ns = -1"),
        format!(
            "{}assessment_digest = \"{}\"\n",
            spatial_open("case", "front.toml", 69),
            "ab".repeat(32)
        ),
    ] {
        let command = journal.request(&request);
        journal.refuse(&command, "2031-01-11T00:00:00Z");
    }
    let opened = journal.append(
        &spatial_open("case", "front.toml", 69),
        "2031-01-11T00:00:00Z",
    );
    assert!(
        opened.contains("\"state\":\"open\""),
        "failed requests reserve no identity"
    );
    let snapshot =
        DurableJournal::open_read(&journal.path, Some(journal.head)).expect("saved history");
    for (name, from, to, code) in [
        (
            "version",
            "fmine.forecast-operation.v19".to_string(),
            "fmine.forecast-operation.v18".to_string(),
            "FMINE-REF-107",
        ),
        (
            "receipt",
            format!(
                "assessment_digest = \"{}\"",
                digest_field(&opened, "assessment_digest")
            ),
            format!("assessment_digest = \"{}\"", "ab".repeat(32)),
            "FMINE-REF-505",
        ),
        (
            "source",
            format!("source_sha256 = \"{source_hash}\""),
            format!("source_sha256 = \"{}\"", "cd".repeat(32)),
            "FMINE-REF-505",
        ),
    ] {
        let mut records = snapshot.records().to_vec();
        let operation = records
            .iter_mut()
            .find_map(|record| match &mut record.entry {
                Entry::Operation(value) => Some(value),
                _ => None,
            })
            .expect("spatial operation");
        assert!(operation.contains(&from), "mutation target {name}");
        *operation = operation.replacen(&from, &to, 1);
        let path = journal.root.join(format!("spatial-{name}.journal"));
        let head = write_chain(&path, &mut records);
        let refused = execute_with_clock(
            &Command::Inspect {
                journal: path,
                head: Some(head),
            },
            &journal.root,
            &NoClock,
        );
        assert_ne!(refused.exit_code, 0, "altered {name} admitted: {refused:?}");
        assert_eq!(refused.refusal.expect("typed refusal").code, code, "{name}");
    }
}
