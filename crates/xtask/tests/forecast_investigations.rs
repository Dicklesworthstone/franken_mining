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
            "[[forecast]]" | "[[gold_forecast]]" => Command::Register {
                journal,
                head,
                request,
            },
            "[[cohort]]" => Command::Freeze {
                journal,
                head,
                request,
            },
            "[[outcome]]" | "[[gold_outcome]]" => Command::Outcome {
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

const GOLD_PACK: &str = include_str!("../../../tests/recon/gold_pack.toml");
const REGISTRY: &str = include_str!("../../../registries/ffactors.toml");
const SUPPORT: &str = "Example Ridge / North pit to mill A / project_100_pct / F2_metal_au@v1";

fn gold_journal() -> Journal {
    let journal = Journal::new_at("2023-12-01T00:00:00Z");
    fs::create_dir(journal.root.join("registries")).expect("synthetic registry directory");
    fs::write(journal.root.join("registries/ffactors.toml"), REGISTRY).expect("registry");
    fs::write(journal.root.join("gold_pack.toml"), GOLD_PACK).expect("pack");
    journal
}

fn gold_forecast(q: usize, lo: &str, hi: &str) -> String {
    format!(
        "[[gold_forecast]]\nid = \"q{q}\"\nmodel_key = \"synthetic:F2:q{q}\"\nauthor_role = \"metallurgist\"\nsite = \"Example Ridge\"\nstream = \"North pit to mill A\"\nquarter = \"2024Q{q}\"\nlo = \"{lo}\"\nhi = \"{hi}\"\nnominal = \"0.8\"\n"
    )
}

fn gold_cohort(members: &str) -> String {
    format!(
        "[[cohort]]\nname = \"original\"\nmembers = \"{members}\"\nresolution_rule = \"gold-pack-f2/v1\"\neligible_sources = \"gold-pack\"\nalpha = \"0.2\"\nmonitor_alarm_alpha = \"0.05\"\nmonitor_support = \"{SUPPORT}\"\nmonitor_conditional_null = \"Assume conditional hit probability 0.8 in quarter order\"\nmonitor_order = \"{members}\"\n"
    )
}

fn gold_outcome(q: usize) -> String {
    format!(
        "[[gold_outcome]]\nforecast = \"q{q}\"\ncohort = \"original\"\ninput = \"gold_pack.toml\"\navailable_at = \"2026-01-02T00:00:00Z\"\nvintage = \"original\"\n"
    )
}

fn inspect_gold(journal: &Journal) -> Envelope {
    let result = execute_with_clock(
        &Command::Inspect {
            journal: journal.path.clone(),
            head: Some(journal.head),
        },
        &journal.root,
        &NoClock,
    );
    assert_eq!(result.exit_code, 0, "{result:?}");
    result
}

#[test]
fn gold_exposure_counts_only_consumed_site_quarters_across_streams_and_checkpoints() {
    let mut journal = gold_journal();
    journal.append(&gold_forecast(1, "0.8", "1.1"), "2023-12-02T00:00:00Z");
    journal.append(&gold_forecast(2, "0.8", "1.1"), "2023-12-03T00:00:00Z");
    journal.append(&gold_cohort("q1,q2"), "2023-12-04T00:00:00Z");
    let south = |text: String| {
        text.replace("North pit", "South pit")
            .replace("q1", "south1")
            .replace("original", "south")
    };
    journal.append(
        &south(gold_forecast(1, "0.8", "1.1")),
        "2023-12-05T00:00:00Z",
    );
    journal.append(&south(gold_cohort("q1")), "2023-12-06T00:00:00Z");
    journal.append(&gold_outcome(2), "2026-01-03T00:00:00Z");
    journal.assess("2026-01-04T00:00:00Z");
    let blocked = inspect_gold(&journal).payload_json;
    assert!(blocked.contains(r#""observed_site_quarters":0"#));
    assert!(blocked.contains(r#""logged_per_observed_site_quarter":null"#));
    journal.append(&gold_outcome(1), "2026-01-05T00:00:00Z");
    journal.assess("2026-01-06T00:00:00Z");
    journal.assess("2026-01-07T00:00:00Z");
    fs::write(
        journal.root.join("south.toml"),
        south(GOLD_PACK.to_string()),
    )
    .expect("second stream");
    journal.append(
        &south(gold_outcome(1)).replace("gold_pack.toml", "south.toml"),
        "2026-01-08T00:00:00Z",
    );
    let at = "2026-01-09T00:00:00Z";
    journal.ok(
        Command::Assess {
            journal: journal.path.clone(),
            head: journal.head,
            cohort: "south".into(),
            as_of: at.into(),
            selector: "first-published".into(),
            expected_digest: None,
        },
        at,
    );
    let result = inspect_gold(&journal).payload_json;
    assert!(result.contains(r#""observed_site_quarters":2,"first_crossings":0"#));
    assert!(result.contains(r#""logged_per_observed_site_quarter":"0/2""#));
    assert_eq!(result.matches(r#""review":"no_alarm""#).count(), 3);
}

#[test]
fn gold_registration_and_freeze_refuse_late_or_pooled_exposure() {
    let mut journal = gold_journal();
    let first = gold_forecast(1, "0.8", "1.1");
    let second = gold_forecast(2, "0.8", "1.1");
    for bad in [gold_forecast(1, "1", "1"), gold_forecast(1, "-1", "1")] {
        let command = journal.request(&bad);
        journal.refuse(&command, "2023-12-02T00:00:00Z");
    }
    journal.append(&first, "2023-12-02T00:00:00Z");
    journal.append(&second, "2023-12-03T00:00:00Z");
    for (i, (alternate, expected)) in [
        (
            second.replace("Example Ridge", "Other Ridge"),
            "FMINE-REF-102",
        ),
        (second.replace("North pit", "South pit"), "FMINE-REF-102"),
        (second.replace("2024Q2", "2024Q3"), "FMINE-REF-102"),
        (second.replace("2024Q2", "2024Q1"), "FMINE-REF-102"),
        // Metadata compatibility is checked by the ledger before narrower physical support.
        (forecast("q2", "2024-07-01T00:00:00Z"), "FMINE-REF-109"),
        (second.clone(), "FMINE-REF-109"),
    ]
    .into_iter()
    .enumerate()
    {
        if i == 5 {
            fs::write(
                journal.root.join("registries/ffactors.toml"),
                format!("{REGISTRY}\n# different revision\n"),
            )
            .expect("second registry");
        }
        let alias = format!("alt{i}");
        journal.append(
            &alternate.replace("\"q2\"", &format!("\"{alias}\"")),
            &format!("2023-12-0{}T00:00:00Z", i + 4),
        );
        let mixed = journal.request(&gold_cohort(&format!("q1,{alias}")));
        let refusal = journal.refuse(&mixed, "2023-12-11T00:00:00Z");
        assert_eq!(refusal.refusal.expect("pooling").code, expected, "{alias}");
    }
    for invalid in [
        gold_cohort("q2,q1"),
        gold_cohort("q1,q2").replace("North pit", "South pit"),
        gold_cohort("q1,q2").replace("gold-pack-f2/v1", "anything"),
        gold_cohort("q1,q2").replace("\"gold-pack\"", "\"gold-pack,other\""),
        gold_cohort("q1,q2").replace("alpha = \"0.2\"", "alpha = \"0.1\""),
    ] {
        let command = journal.request(&invalid);
        journal.refuse(&command, "2023-12-11T00:00:00Z");
    }
    for late in [first.replace("\"q1\"", "\"late\""), gold_cohort("q1,q2")] {
        let command = journal.request(&late);
        let refusal = journal.refuse(&command, "2024-01-01T00:00:00Z");
        assert_eq!(refusal.refusal.expect("late").code, "FMINE-REF-206");
    }
    journal.append(&gold_cohort("q1,q2"), "2023-12-12T00:00:00Z");
}

#[test]
fn gold_outcome_requires_matching_closed_source_and_continuous_stock() {
    let mut journal = gold_journal();
    journal.append(&gold_forecast(1, "0.8", "1.1"), "2023-12-02T00:00:00Z");
    journal.append(&gold_forecast(2, "0.8", "1.1"), "2023-12-03T00:00:00Z");
    let at = "2026-01-03T00:00:00Z";
    let request = gold_outcome(1);
    let early = journal.request(&request);
    journal.refuse(&early, at);
    journal.append(&gold_cohort("q1,q2"), "2023-12-05T00:00:00Z");
    for rejected in [
        format!("{request}value = \"1\"\n"),
        format!("{request}retained_hex = \"61\"\n"),
        format!("{request}retained_f2_claim = \"supplied\"\n"),
        request.replace("2026-01-02", "2026-01-04"),
        request.replace("2026-01-02", "2024-04-02"),
        request.replace("cohort = \"original\"", "cohort = \"other\""),
        format!(
            "[[outcome]]\nforecast = \"q1\"\nkind = \"published\"\navailable_at = \"2026-01-02T00:00:00Z\"\nvalue = \"1\"\nsource = \"gold-pack\"\nvintage = \"original\"\nlocator = \"caller\"\nsha256 = \"{}\"\n",
            fmine_core::hash::sha256(GOLD_PACK.as_bytes())
        ),
    ] {
        let command = journal.request(&rejected);
        journal.refuse(&command, at);
    }
    let (head, rest) = GOLD_PACK.split_once("[[quarter]]").expect("first quarter");
    let (first, following) = rest.split_once("[[quarter]]").expect("second quarter");
    let single = format!("{head}[[quarter]]{first}");
    let path = journal.root.join("gold_pack.toml");
    for (bad, expected) in [
        (single.replace("Example Ridge", "Other Ridge"), "site"),
        (single.replace("North pit", "South pit"), "stream"),
        (single.replace("F2_metal_au@v1", "F2_metal_au@v2"), "f2_key"),
        (single.replace("2024Q1", "2024Q2"), "absent"),
        (
            single.replace("closing_au_kg = 220", "closing_au_kg = 1300"),
            "stock-adjusted delivery",
        ),
        (
            single.replace("grade_control_au_kg = 1200", ""),
            "grade_control_au_kg",
        ),
    ] {
        fs::write(&path, bad).expect("invalid pack");
        let command = journal.request(&request);
        let reason = journal
            .refuse(&command, at)
            .refusal
            .expect("worksheet refusal")
            .what;
        assert!(reason.contains(expected), "{reason}");
    }
    fs::write(&path, single).expect("single quarter");
    journal.append(&request, at);
    let retry = journal.request(&request);
    journal.refuse(&retry, "2026-01-04T00:00:00Z");
    let tail = format!("{head}[[quarter]]{following}");
    fs::write(
        &path,
        tail.replacen("opening_au_kg = 220", "opening_au_kg = 219", 1),
    )
    .expect("broken join");
    let command = journal.request(&gold_outcome(2));
    let refusal = journal.refuse(&command, "2026-01-04T00:00:00Z");
    assert!(
        refusal
            .refusal
            .expect("broken join")
            .what
            .contains("across admitted packs")
    );
    fs::write(&path, tail).expect("continuous stock");
    journal.ok(command, "2026-01-04T00:00:00Z");
    let saved = journal.assess("2026-01-05T00:00:00Z");
    assert!(assessment(&saved).contains(r#""n_resolved":2"#));
}

#[test]
fn gold_replay_checks_registry_and_pack_bytes_even_before_the_first_assessment() {
    let mut journal = gold_journal();
    journal.append(&gold_forecast(1, "0.8", "1.1"), "2023-12-02T00:00:00Z");
    journal.append(&gold_cohort("q1"), "2023-12-03T00:00:00Z");
    journal.append(&gold_outcome(1), "2026-01-03T00:00:00Z");
    let saved =
        DurableJournal::open_read(&journal.path, Some(journal.head)).expect("saved journal");
    for (table, original) in [("gold_forecast", REGISTRY), ("gold_outcome", GOLD_PACK)] {
        let mut records = saved.records().to_vec();
        for record in &mut records {
            if let Entry::Operation(request) = &mut record.entry
                && request.contains(&format!("[[{table}]]"))
            {
                let original = fmine_io::forecast::encode_hex_field(original.as_bytes());
                *request = request.replacen(&original, &format!("{original}0a"), 1);
            }
        }
        let path = journal.root.join(format!("changed-{table}.journal"));
        let head = write_chain(&path, &mut records);
        let result = execute_with_clock(
            &Command::Inspect {
                journal: path,
                head: Some(head),
            },
            &journal.root,
            &NoClock,
        );
        assert_eq!(
            result.refusal.expect("changed source").code,
            "FMINE-REF-505",
            "{table}"
        );
    }
}

#[test]
fn gold_f2_links_four_exact_worksheet_cells_to_delivery_and_ratio() {
    use fmine_core::hash::sha256;
    use fmine_io::omf::json::{Json, parse};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let result = fmine_cli::invoke(
        &["recon", "run", "--input", "tests/recon/gold_pack.toml"].map(String::from),
        &root,
    )
    .0;
    assert_eq!(result.exit_code, 0, "{result:?}");
    let doc = parse(result.payload_json.as_bytes()).expect("reconciliation");
    let graph = doc
        .get("quarters")
        .and_then(Json::as_array)
        .expect("quarters")[0]
        .get("f2_claims")
        .expect("Q1 trace");
    for (key, value) in [
        ("evidence", "assumed"),
        ("calibration", "uncalibrated"),
        ("confidentiality", "internal"),
    ] {
        assert_eq!(graph.get(key).and_then(Json::as_str), Some(value));
    }
    let nodes = graph.get("nodes").and_then(Json::as_array).expect("nodes");
    assert_eq!(nodes.len(), 6);
    let worksheet = sha256(GOLD_PACK.as_bytes()).to_hex();
    let registry = sha256(REGISTRY.as_bytes()).to_hex();
    let mut ids = Vec::new();
    // FACT. tests/recon/gold_pack.toml lines 18–21 give 1200 + 100 − 220 = 1080,
    // then 900 / 1080 = 5/6. Neither the model nor the printed 0.8333 is a parent.
    for (i, (key, value, parents)) in [
        ("grade_control_au_kg", "1200/1", vec![]),
        ("opening_au_kg", "100/1", vec![]),
        ("closing_au_kg", "220/1", vec![]),
        ("mill_feed_au_kg", "900/1", vec![]),
        ("delivered_au_kg", "1080/1", vec![0usize, 1, 2]),
        ("F2_metal_au@v1", "5/6", vec![3, 4]),
    ]
    .into_iter()
    .enumerate()
    {
        let node = &nodes[i];
        let field = |k| node.get(k).and_then(Json::as_str).expect("Claim field");
        let id = field("id");
        assert!(id.starts_with("clm_") && !ids.contains(&id));
        assert_eq!(field("key"), key);
        assert_eq!(field("exact"), value);
        let linked = node
            .get("parents")
            .and_then(Json::as_array)
            .expect("parents");
        assert_eq!(linked.len(), parents.len());
        for (link, index) in linked.iter().zip(parents) {
            assert_eq!(link.as_str(), Some(ids[index]));
        }
        if i < 4 {
            assert_eq!(field("artifact"), format!("sha256:{worksheet}"));
            assert_eq!(field("sha256"), worksheet);
            assert_eq!(field("locator"), format!("2024Q1 {key} line {}", i + 18));
        } else {
            assert_eq!(field("artifact"), "registries/ffactors.toml");
            assert_eq!(field("sha256"), registry);
            assert_eq!(field("locator"), "F2_metal_au@v1");
        }
        ids.push(id);
    }
    assert_eq!(graph.get("root").and_then(Json::as_str), Some(ids[5]));
    assert!(
        result
            .rendered_markdown
            .expect("Claim table")
            .contains(&format!("| 2024Q1 | {} | {} |", ids[4], ids[5]))
    );
}

#[test]
fn gold_replay_checks_claim_binding_without_rewriting_legacy_outcomes() {
    use fmine_core::hash::sha256;
    use fmine_io::forecast::encode_hex_field;
    let mut journal = gold_journal();
    journal.append(&gold_forecast(1, "0.8", "1.1"), "2023-12-02T00:00:00Z");
    journal.append(&gold_cohort("q1"), "2023-12-03T00:00:00Z");
    journal.append(&gold_outcome(1), "2026-01-03T00:00:00Z");
    let saved = DurableJournal::open_read(&journal.path, Some(journal.head)).expect("saved");
    for name in ["legacy", "missing", "downgrade", "worksheet", "registry"] {
        let mut records = saved.records().to_vec();
        for record in &mut records {
            let Entry::Operation(request) = &mut record.entry else {
                continue;
            };
            if request.contains("[[gold_outcome]]") {
                assert!(request.contains("fmine.forecast-operation.v21"));
                let (before, _) = request
                    .split_once("retained_f2_claim = ")
                    .expect("writer bound a Claim");
                if matches!(name, "missing" | "legacy") {
                    *request = before.to_string();
                }
                if matches!(name, "legacy" | "downgrade") {
                    *request = request.replacen("operation.v21", "operation.v20", 1);
                }
            }
            // Preserve the exact arithmetic and replace BOTH bytes and their SHA.
            // The outer chain and source checksum alone cannot detect this change.
            let original = match name {
                "worksheet" if request.contains("[[gold_outcome]]") => GOLD_PACK,
                "registry" if request.contains("[[gold_forecast]]") => REGISTRY,
                _ => continue,
            };
            let changed = format!("{original}\n");
            *request = request
                .replace(
                    &sha256(original.as_bytes()).to_hex(),
                    &sha256(changed.as_bytes()).to_hex(),
                )
                .replace(
                    &encode_hex_field(original.as_bytes()),
                    &encode_hex_field(changed.as_bytes()),
                );
        }
        let path = journal.root.join(format!("{name}.journal"));
        let head = write_chain(&path, &mut records);
        let result = execute_with_clock(
            &Command::Inspect {
                journal: path.clone(),
                head: Some(head),
            },
            &journal.root,
            &NoClock,
        );
        if name == "legacy" {
            assert_eq!(result.exit_code, 0, "{result:?}");
            assert!(result.payload_json.contains(r#""v20":2"#));
            assert!(!result.payload_json.contains("f2_claims"));
            journal.path = path;
            journal.head = head;
            let saved = journal.assess("2026-01-05T00:00:00Z");
            assert!(
                assessment(&saved)
                    .contains(r#""locator":"gold_pack.toml 2024Q1 F2_metal_au@v1 line 15""#)
            );
            assert!(assessment(&saved).contains(r#""ratio":"5/6""#));
            let digest = digest_field(assessment(&saved), "digest");
            let later = gold_outcome(1).replace(
                "vintage = \"original\"",
                "vintage = \"later\"\nsupersedes = 1",
            );
            let updated = journal.append(&later, "2026-01-06T00:00:00Z");
            assert!(updated.contains(r#""previous_claim_id":null,"previous_delivered_au_kg":"1080/1","previous_ratio":"5/6","changes":[]"#));
            let report = journal.report(digest);
            assert_eq!(assessment(&report.payload_json), assessment(&saved));
        } else {
            let refusal = result.refusal.expect("invalid claim binding");
            if matches!(name, "worksheet" | "registry") {
                assert_eq!(refusal.code, "FMINE-REF-505", "{name}");
                assert!(refusal.what.contains("F2 Claim"), "{name}: {refusal:?}");
            } else {
                assert!(
                    refusal.what.contains("retained_f2_claim"),
                    "{name}: {refusal:?}"
                );
            }
        }
    }
}

#[test]
fn gold_restatements_distinguish_offsetting_inputs_printed_changes_and_new_bytes() {
    use fmine_io::omf::json::{Json, parse};
    let mut journal = gold_journal();
    journal.append(&gold_forecast(1, "0.8", "1.1"), "2023-12-02T00:00:00Z");
    journal.append(&gold_cohort("q1"), "2023-12-03T00:00:00Z");
    journal.append(&gold_outcome(1), "2026-01-03T00:00:00Z");
    let offset = GOLD_PACK
        .replacen(
            "grade_control_au_kg = 1200",
            "grade_control_au_kg = 1180",
            1,
        )
        .replacen("opening_au_kg = 100", "opening_au_kg = 120", 1);
    let printed = offset.replacen("0.8333", "0.84", 1);
    for (i, contents) in [offset, printed.clone(), format!("{printed}\n")]
        .iter()
        .enumerate()
    {
        fs::write(journal.root.join("gold_pack.toml"), contents).expect("revision");
        let revision = gold_outcome(1).replace(
            "vintage = \"original\"",
            &format!("vintage = \"v{}\"\nsupersedes = {}", i + 2, i + 1),
        );
        let at = format!("2026-01-0{}T00:00:00Z", i + 4);
        if i == 1 {
            let stale = journal.request(&revision.replace("supersedes = 2", "supersedes = 1"));
            journal.refuse(&stale, &at);
        }
        journal.append(&revision, &at);
    }
    let replay = inspect_gold(&journal);
    let doc = parse(replay.payload_json.as_bytes()).expect("reopened");
    let events = doc
        .get("source_admissions")
        .and_then(Json::as_array)
        .expect("events");
    assert_eq!(events.len(), 4);
    let evidence = |i: usize| events[i].get("evidence").expect("admission");
    let root = |i| {
        evidence(i)
            .get("f2_claims")
            .and_then(|g| g.get("root"))
            .expect("root")
    };
    assert!(evidence(0).get("f2_revision").is_none());
    for (i, expected) in [
        r#"[{"field":"grade_control_au_kg","before":"1200/1","after":"1180/1"},{"field":"opening_au_kg","before":"100/1","after":"120/1"}]"#,
        r#"[{"field":"pack_f2_ratio","before":"8333/10000","after":"21/25"}]"#,
        "[]",
    ].iter().enumerate() {
        let current = evidence(i+1);
        let prior = current.get("f2_revision").expect("revision detail");
        assert_eq!(prior.get("supersedes"), events[i].get("event_seq"));
        assert_eq!(prior.get("previous_claim_id"), Some(root(i)));
        assert_ne!(root(i), root(i+1));
        assert_eq!(prior.get("previous_worksheet_sha256"), evidence(i).get("worksheet_sha256"));
        assert_eq!(prior.get("changes"), Some(&parse(expected.as_bytes()).expect("changes")));
        assert_eq!(current.get("ratio").and_then(Json::as_str), Some("5/6"));
        assert_eq!(current.get("reproduced").and_then(Json::as_bool), Some(i == 0));
    }
    let md = replay.rendered_markdown.expect("review");
    assert!(md.contains("Grade control (kg Au) changed from 1200 to 1180"));
    assert!(md.contains("Printed F2 (comparison only) changed from 8333/10000 to 21/25"));
    assert!(md.contains("four mass inputs and printed F2 are unchanged"));
}

#[test]
fn gold_first_alarm_is_actionable_once_across_successive_assessment_cuts() {
    use fmine_io::omf::json::{Json, parse};
    let mut journal = gold_journal();
    for q in 1..=4 {
        let (lo, hi) = if q == 4 {
            ("0.95", "1.05")
        } else {
            ("1.02", "1.08")
        };
        journal.append(
            &gold_forecast(q, lo, hi),
            &format!("2023-12-0{}T00:00:00Z", q + 1),
        );
    }
    journal.append(&gold_cohort("q1,q2,q3,q4"), "2023-12-06T00:00:00Z");
    // INFERENCE. With miss probability 1/5, integrating the likelihood over
    // a uniform prior gives 5^n / (n+1) for n misses, then 125/16 with one hit.
    for (i, expected) in [2.5, 25.0 / 3.0, 125.0 / 4.0, 125.0 / 16.0]
        .into_iter()
        .enumerate()
    {
        let at = |hour| format!("2026-01-0{}T0{hour}:00:00Z", i + 3);
        journal.append(&gold_outcome(i + 1), &at(0));
        let saved = journal.assess(&at(1));
        let doc = parse(assessment(&saved).as_bytes()).expect("assessment");
        let monitor = doc.get("coverage_monitor").expect("monitor");
        assert!(
            (monitor.get("e_value").and_then(Json::f64).expect("e-value") - expected).abs() < 1e-10
        );
        assert_eq!(monitor.get("alarmed").and_then(Json::as_bool), Some(i >= 2));
        let digest = digest_field(assessment(&saved), "digest");
        let request = open(&format!("cut-{i}"), digest).replace("\"cusum\"", "\"coverage\"");
        if i == 2 {
            let opened = journal.append(&request, &at(2));
            assert!(opened.contains(&format!(r#""assessment_digest":"{digest}""#)));
        } else {
            let command = journal.request(&request);
            let refusal = journal
                .refuse(&command, &at(2))
                .refusal
                .expect("refused opening");
            let reason = if i < 2 {
                "no retained alarm"
            } else {
                "already has an investigation case"
            };
            assert!(refusal.what.contains(reason), "{refusal:?}");
        }
    }
    let view = inspect_gold(&journal);
    let doc = parse(view.payload_json.as_bytes()).expect("replay");
    let cases = doc
        .get("investigations")
        .and_then(Json::as_array)
        .expect("cases");
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0].get("id").and_then(Json::as_str), Some("cut-2"));
    assert!(
        view.payload_json
            .contains(r#""observed_site_quarters":4,"first_crossings":1,"pending_reviews":1"#)
    );
}

#[test]
fn gold_coverage_case_retains_first_crossing_after_a_hit_and_restatement() {
    use fmine_io::omf::json::{Json, parse};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for review in [Some("false_alarm_logged"), Some("data_defect"), None] {
        let mut journal = gold_journal();
        for q in 1..=4 {
            let (lo, hi) = if review.is_none() {
                ("0.8", "1.1")
            } else if q < 4 {
                ("1.02", "1.08")
            } else {
                ("0.95", "1.05")
            };
            journal.append(
                &gold_forecast(q, lo, hi),
                &format!("2023-12-0{}T00:00:00Z", q + 1),
            );
        }
        journal.append(&gold_cohort("q1,q2,q3,q4"), "2023-12-06T00:00:00Z");
        fs::write(journal.root.join("registries/ffactors.toml"), "unavailable")
            .expect("retire registry");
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
        let graph = |i: usize| rows[i].get("f2_claims").expect("linked worksheet");
        let root_id = |i: usize| graph(i).get("root").and_then(Json::as_str).expect("root");
        for (i, row) in rows[..4].iter().enumerate() {
            let q = i + 1;
            let f = &row
                .get("factors")
                .and_then(Json::as_array)
                .expect("factors")[1];
            assert_eq!(f.get("key").and_then(Json::as_str), Some("F2_metal_au@v1"));
            let ratio = f.get("ratio").and_then(Json::as_str).expect("ratio");
            assert_eq!(ratio, if q == 1 { "5/6" } else { "1/1" });
            let receipt =
                journal.append(&gold_outcome(q), &format!("2026-01-0{}T00:00:00Z", q + 2));
            assert!(receipt.contains(&format!(r#""worksheet_sha256":"{hash}""#)));
            assert!(receipt.contains(&format!(r#""ratio":"{ratio}""#)));
            let doc = parse(receipt.as_bytes()).expect("outcome");
            let admitted = doc
                .get("source_admissions")
                .and_then(Json::as_array)
                .expect("admissions")
                .iter()
                .filter_map(|a| a.get("evidence"))
                .find(|e| e.get("quarter") == row.get("period"))
                .expect("selected quarter");
            assert_eq!(admitted.get("f2_claims"), Some(graph(i)));
        }
        let saved = journal.assess("2026-01-07T00:00:00Z");
        assert!(saved.contains(r#""v20":4,"v21":4"#));
        let saved_json = parse(saved.as_bytes()).expect("assessment JSON");
        assert_eq!(
            saved_json
                .get("report")
                .and_then(|r| r.get("source_citations"))
                .and_then(Json::as_str),
            Some("per_member_admission_evidence")
        );
        assert!(
            assessment(&saved).contains(r#""calibration":"uncalibrated","site_verified":false"#)
        );
        assert!(assessment(&saved).contains(r#""delivered_au_kg":"1080/1","ratio":"5/6""#));
        assert!(assessment(&saved).contains(&format!(r#""value":{},"citation""#, 5.0 / 6.0)));
        assert!(assessment(&saved).contains(&format!(
            r#""registry_sha256":"{}""#,
            fmine_core::hash::sha256(REGISTRY.as_bytes())
        )));
        let digest = digest_field(assessment(&saved), "digest");
        let request = open("original-f2", digest).replace("\"cusum\"", "\"coverage\"");
        let Some(kind) = review else {
            // INFERENCE. Four hits yield (1/5) / (4/5)^4 = 125/256.
            let control = parse(assessment(&saved).as_bytes()).expect("control");
            let monitor = control.get("coverage_monitor").expect("control monitor");
            assert_eq!(monitor.get("hits").and_then(Json::u64), Some(4));
            assert!(
                (monitor
                    .get("e_value")
                    .and_then(Json::f64)
                    .expect("control e-value")
                    - 125.0 / 256.0)
                    .abs()
                    < 1e-10
            );
            let quiet = inspect_gold(&journal).payload_json;
            assert!(
                quiet.contains(
                    r#""observed_site_quarters":4,"first_crossings":0,"pending_reviews":0"#
                )
            );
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
        };
        // INFERENCE. With p = 4/5, misses give E_1 = 5/2, E_2 = 25/3, E_3 = 125/4 > 20.
        // One subsequent hit reduces E_4 to 125/16. It cannot withdraw the alarm.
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
        assert_eq!(at.get("support").and_then(Json::as_str), Some(SUPPORT));
        assert_eq!(at.get("n_observed").and_then(Json::u64), Some(3));
        let prefix = at
            .get("original_f2")
            .and_then(Json::as_array)
            .expect("alarm prefix");
        assert_eq!(
            prefix.len(),
            3,
            "the subsequent hit did not cause the alarm"
        );
        for (i, original) in prefix.iter().enumerate() {
            assert_eq!(
                original.get("claim_id").and_then(Json::as_str),
                Some(root_id(i))
            );
            assert_eq!(original.get("event_seq").and_then(Json::u64), Some(1));
            assert_eq!(original.get("hit").and_then(Json::as_bool), Some(false));
            assert_eq!(original.get("interval"), at.get("interval"));
            assert_eq!(
                original.get("ratio").and_then(Json::as_str),
                Some(if i == 0 { "5/6" } else { "1/1" })
            );
            assert!(assessment(&saved).contains(&format!("Claim {}", root_id(i))));
        }
        let crossing = trigger.get("member").expect("crossing member");
        assert_eq!(prefix[2].get("forecast_id"), crossing.get("forecast_id"));
        assert_eq!(
            prefix[2].get("event_digest"),
            crossing.get("selected_event").and_then(|e| e.get("digest"))
        );
        assert_ne!(root_id(1), root_id(2), "same ratio from different inputs");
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
        let changed =
            GOLD_PACK.replacen("mill_feed_au_kg = 1050", "mill_feed_au_kg = \"1102.5\"", 1);
        fs::write(journal.root.join("correction.toml"), changed).expect("corrected mill feed");
        let correction = gold_outcome(3)
            .replace("gold_pack.toml", "correction.toml")
            .replace("2026-01-02", "2026-01-10")
            .replace(
                "vintage = \"original\"",
                "vintage = \"correction\"\nsupersedes = 1",
            );
        let receipt = journal.append(&correction, "2026-01-11T00:00:00Z");
        assert!(receipt.contains(r#""ratio":"21/20""#));
        fs::write(journal.root.join("gold_pack.toml"), "unavailable").expect("retire pack");
        fs::write(journal.root.join("correction.toml"), "unavailable").expect("retire correction");
        let inspected = inspect_gold(&journal);
        assert!(inspected.payload_json.contains(r#""observed_site_quarters":4,"first_crossings":1,"pending_reviews":1,"logged_false_alarms":0"#));
        let replay = parse(inspected.payload_json.as_bytes()).expect("inspect");
        assert_eq!(replay.get("investigations"), doc.get("investigations"));
        let md = inspected.rendered_markdown.expect("markdown");
        assert!(md.contains("0 of 3 original observations"));
        assert!(md.contains("31.250000 against a threshold of 20.000000"));
        assert!(md.contains(&format!(
            "q1 event 1. Original F2 5/6 outside [1.02, 1.08]. Claim {}",
            root_id(0)
        )));
        let resolution = resolve("original-f2")
            .replace("false_alarm_logged", kind)
            .replace("a retained false alarm", kind);
        journal.append(&resolution, "2026-01-12T00:00:00Z");
        let at = "2026-01-13T00:00:00Z";
        let updated = journal.ok(
            Command::Assess {
                journal: journal.path.clone(),
                head: journal.head,
                cohort: "original".into(),
                as_of: at.into(),
                selector: "latest-as-of".into(),
                expected_digest: None,
            },
            at,
        );
        assert!(assessment(&updated).contains(r#""ratio":"21/20""#));
        assert!(assessment(&updated).contains(r#""supersedes":1"#));
        let latest = parse(assessment(&updated).as_bytes()).expect("latest assessment");
        let corrected = latest
            .get("members")
            .and_then(Json::as_array)
            .expect("scores")
            .iter()
            .find(|m| m.get("alias").and_then(Json::as_str) == Some("q3"))
            .expect("q3");
        let new_root = corrected
            .get("source_admission")
            .and_then(|a| a.get("f2_claims"))
            .and_then(|g| g.get("root"))
            .and_then(Json::as_str)
            .expect("corrected root");
        assert_ne!(new_root, root_id(2));
        let revision = corrected
            .get("source_admission")
            .and_then(|a| a.get("f2_revision"))
            .expect("revision");
        assert_eq!(revision.get("previous_claim_id"), graph(2).get("root"));
        assert_eq!(
            revision.get("previous_ratio").and_then(Json::as_str),
            Some("1/1")
        );
        assert_eq!(
            revision.get("changes"),
            Some(
                &parse(br#"[{"field":"mill_feed_au_kg","before":"1050/1","after":"2205/2"}]"#)
                    .expect("mill change")
            )
        );
        let original = &latest
            .get("coverage_monitor")
            .and_then(|m| m.get("observations"))
            .and_then(Json::as_array)
            .expect("original monitor")[2];
        assert_eq!(original.get("member"), Some(crossing));
        assert!(
            corrected
                .get("outcome")
                .and_then(|o| o.get("citation"))
                .and_then(|c| c.get("locator"))
                .and_then(Json::as_str)
                .expect("citation")
                .ends_with(new_root)
        );
        let reviewed = inspect_gold(&journal);
        let logged = usize::from(kind == "false_alarm_logged");
        assert!(reviewed.payload_json.contains(&format!(r#""first_crossings":1,"pending_reviews":0,"logged_false_alarms":{logged},"logged_per_observed_site_quarter":"{logged}/4""#)));
        assert!(
            reviewed
                .payload_json
                .contains(&format!(r#""review":"{kind}""#))
        );
        assert!(
            reviewed
                .rendered_markdown
                .expect("review")
                .contains(&format!(
                    "Logged false alarms per observed site-quarter = {logged}/4"
                ))
        );
        let original = journal.report(digest);
        assert!(!original.payload_json.contains("\"gold_coverage\""));
        assert_eq!(assessment(&original.payload_json), assessment(&saved));
        assert_eq!(
            parse(original.payload_json.as_bytes())
                .expect("retrieved")
                .get("report"),
            saved_json.get("report")
        );
        let md = original.rendered_markdown.expect("original worksheet");
        assert!(md.contains("Grade control 1200 + opening 100 − closing 220 = 1080 delivered"));
        assert!(md.contains("Mill feed 900 / delivery 1080 = **5/6**"));
        assert!(md.contains(&format!("F2 Claim {}", root_id(2))));
        assert!(!md.contains("Compared with event"));
        assert!(
            !md.contains("**21/20**"),
            "later evidence leaked into saved report"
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
        (
            "gold-table-required",
            "fmine.forecast-operation.v2",
            "fmine.forecast-operation.v20",
        ),
        (
            "gold-outcome-required",
            "fmine.forecast-operation.v2",
            "fmine.forecast-operation.v21",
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
    let parsed = fmine_io::omf::json::parse(docs.payload_json.as_bytes()).expect("robot docs JSON");
    assert!(parsed.get("forecast_gold").is_some());
    assert!(docs.payload_json.contains("[[gold_forecast]]"));
    assert!(docs.payload_json.contains("[[gold_outcome]]"));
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
