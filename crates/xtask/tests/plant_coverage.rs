//! SYNTHETIC source-to-command known answers for finite SMU testwork coverage.

#![allow(clippy::expect_used)]

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, invoke};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{self, Json};

const FIXTURE: &str = include_str!("../../../tests/plant/geomet_coverage.toml");
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn workspace(text: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "fmine-plant-coverage-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).expect("synthetic workspace");
    std::fs::write(root.join("coverage.toml"), text).expect("worksheet");
    root
}

fn run(text: &str) -> Envelope {
    let root = workspace(text);
    let command = ["plant", "coverage", "--input", "coverage.toml", "--json"].map(str::to_owned);
    invoke(&command, &root).0
}

fn get<'a>(value: &'a Json, key: &str) -> &'a Json {
    value.get(key).expect(key)
}

fn payload(text: &str) -> Json {
    let envelope = run(text);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    json::parse(envelope.payload_json.as_bytes()).expect("coverage JSON")
}

fn domain(value: &Json) -> &Json {
    &get(get(value, "coverage"), "domains")
        .as_array()
        .expect("domains")[0]
}

#[test]
fn coverage_markdown_shows_exact_band_support_and_excluded_origins() {
    let text = FIXTURE.replace("core-01", "core|raw");
    let root = workspace(&text);
    let args = [
        "plant",
        "coverage",
        "--input",
        "coverage.toml",
        "--format",
        "markdown",
    ]
    .map(str::to_owned);
    let (md, code) = fmine_cli::run(&args, &root);
    assert_eq!(code, 0, "{md}");
    for field in [
        "1000 × 1000 × 500 cm",
        "Au on synthetic-leach",
        "Submitted test rows: 2",
        "Distinct tested origins in range: 1",
        "Outside the SMU range, excluded from coverage — core-02",
        r"| P00-P80 | P0–P80 | `[1/1, 1/1]` | 80/1 | 80/1 | Covered | core\|raw |",
        "| P80-P100 | P80–P100 | `(1/1, 3/1]` | 20/1 | 60/1 | Uncovered (OutsideValidity) | - |",
        "Assumed inputs, internal and uncalibrated",
        &sha256(text.as_bytes()).to_hex(),
    ] {
        assert!(md.contains(field), "missing {field} in {md}");
    }
    assert!(!run(&text).to_json().contains("# Geometallurgical coverage"));
}

#[test]
fn command_reports_exact_band_metal_with_the_complete_source() {
    let value = payload(FIXTURE);
    assert_eq!(get(&value, "submitted_worksheet").as_str(), Some(FIXTURE));
    assert_eq!(
        get(get(&value, "source"), "sha256").as_str(),
        Some(sha256(FIXTURE.as_bytes()).to_hex().as_str())
    );
    assert_eq!(
        get(get(&value, "claim"), "evidence").as_str(),
        Some("Assumed")
    );
    assert_eq!(
        get(get(&value, "claim"), "calibration").as_str(),
        Some("uncalibrated")
    );
    let domain = domain(&value);
    assert_eq!(get(domain, "distinct_tested_samples").u64(), Some(1));
    assert_eq!(
        get(domain, "out_of_smu_range_sample_ids"),
        &Json::Array(vec![Json::String("core-02".into())])
    );
    let bands = get(domain, "bands").as_array().expect("bands");
    assert_eq!(bands.len(), 2);
    let (covered, uncovered) = (&bands[0], &bands[1]);
    assert_eq!(get(covered, "covered").as_bool(), Some(true));
    assert_eq!(get(uncovered, "covered").as_bool(), Some(false));
    assert_eq!(get(uncovered, "lower_inclusive").as_bool(), Some(false));
    for (band, tonnes, metal) in [(covered, "80/1", "80/1"), (uncovered, "20/1", "60/1")] {
        let t = get(band, "dry_tonnes");
        let m = get(band, "contained_metal_grams");
        for point in ["lower", "upper"] {
            assert_eq!(get(t, point).as_str(), Some(tonnes));
            assert_eq!(get(m, point).as_str(), Some(metal));
        }
    }
}

#[test]
fn copies_keep_coverage_constant_and_conflicting_coordinates_refuse() {
    let original = payload(FIXTURE);
    let copied_text = format!(
        "{FIXTURE}\n[[test]]\nid = \"copied-01\"\norigin_id = \"core-01\"\nprimary = \"1.00\"\navailable_ns = 199\n"
    );
    let copied = payload(&copied_text);
    assert_eq!(get(&copied, "submitted_test_count").u64(), Some(3));
    assert_eq!(get(&original, "coverage"), get(&copied, "coverage"));
    assert_ne!(get(&original, "claim"), get(&copied, "claim"));
    let conflict = run(&copied_text.replace("primary = \"1.00\"", "primary = \"3\""));
    assert_eq!(
        conflict.refusal.expect("conflicting origin").code,
        "FMINE-REF-105"
    );
}

#[test]
fn stale_or_incomplete_worksheets_refuse_before_coverage() {
    for (from, to, code) in [
        ("as_of_ns = 200", "as_of_ns = 199", "FMINE-REF-502"),
        (
            "population_available_ns = 100",
            "population_available_ns = 201",
            "FMINE-REF-502",
        ),
        (
            "complete = \"true\"",
            "complete = \"false\"",
            "FMINE-REF-107",
        ),
        ("smu_dz_cm = 500", "smu_dz_cm = 0", "FMINE-REF-107"),
        (
            "dry_tonnes = \"20\"",
            "dry_tonnes = \"-20\"",
            "FMINE-REF-109",
        ),
    ] {
        let edited = FIXTURE.replacen(from, to, 1);
        assert_ne!(edited, FIXTURE);
        let refused = run(&edited);
        assert_eq!(refused.payload_json, "null");
        assert_eq!(refused.refusal.expect("refusal").code, code);
    }
}

#[test]
fn coverage_refuses_impossible_smu_and_test_coordinates() {
    let negative_smu = FIXTURE.replacen("primary = \"1.0\"", "primary = \"-0.01\"", 1);
    let impossible_test = FIXTURE.replacen("primary = \"4\"", "primary = \"1000001\"", 1);
    for (text, location) in [(negative_smu, "smu-a"), (impossible_test, "core-02")] {
        let envelope = run(&text);
        assert_eq!(envelope.payload_json, "null");
        let refusal = envelope.refusal.expect("physical domain refusal");
        assert_eq!(refusal.code, "FMINE-REF-109");
        assert!(refusal.what.contains(location), "{}", refusal.what);
    }
}

#[test]
fn tied_cut_keeps_the_whole_plateau_without_covering_the_next_coordinate() {
    let mut text = FIXTURE
        .split_once("[[smu]]")
        .expect("fixture header")
        .0
        .to_owned();
    for (index, coordinate) in [1, 1, 1, 2, 3, 4, 5, 6, 7, 8].into_iter().enumerate() {
        writeln!(
            text,
            "[[smu]]\nid = \"smu-{index}\"\nprimary = \"{coordinate}\"\ndry_tonnes = \"10\"\ngrade_g_per_t = \"{coordinate}\"\n"
        )
        .expect("write synthetic row");
    }
    text.push_str("[[test]]\nid = \"bench-01\"\norigin_id = \"core-01\"\nprimary = \"1\"\navailable_ns = 200\n");
    let result = payload(&text);
    let bands = get(domain(&result), "bands").as_array().expect("bands");
    assert_eq!(bands.len(), 5);
    assert_eq!(
        get(get(&bands[0], "contained_metal_grams"), "lower").as_str(),
        Some("30/1")
    );
    assert_eq!(
        get(get(&bands[1], "contained_metal_grams"), "lower").as_str(),
        Some("20/1")
    );
    assert_eq!(get(&bands[0], "covered").as_bool(), Some(true));
    assert_eq!(get(&bands[1], "covered").as_bool(), Some(false));
}
