//! SYNTHETIC (bd-o7rb): source-to-command incremental Strata replay and admission checks.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_cli::{Envelope, OutputFormat, invoke, parse_args, run};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{self, Json};

const BEFORE: &str = include_str!("../../../tests/strata/update_before.toml");
const AFTER: &str = include_str!("../../../tests/strata/update_after.toml");
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    root: PathBuf,
    before: String,
    after: String,
}

impl Fixture {
    fn new(before: &str, after: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "fmine-strata-update-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).expect("new fixture directory");
        std::fs::write(root.join("before.toml"), before).expect("before worksheet");
        std::fs::write(root.join("after.toml"), after).expect("after worksheet");
        Self {
            root,
            before: before.into(),
            after: after.into(),
        }
    }

    fn invoke(&self, verify: bool) -> Envelope {
        invoke(&update_args(verify), &self.root).0
    }

    fn assert_unchanged(&self) {
        assert_eq!(
            std::fs::read_to_string(self.root.join("before.toml")).unwrap(),
            self.before
        );
        assert_eq!(
            std::fs::read_to_string(self.root.join("after.toml")).unwrap(),
            self.after
        );
        let mut names = std::fs::read_dir(&self.root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        names.sort();
        assert_eq!(
            names,
            ["after.toml", "before.toml"].map(std::ffi::OsString::from)
        );
    }
}

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn update_args(verify: bool) -> Vec<String> {
    let mut words = args(&[
        "strata",
        "update",
        "--before",
        "before.toml",
        "--after",
        "after.toml",
    ]);
    if verify {
        words.push("--verify-full".into());
    }
    words
}

fn field<'a>(value: &'a Json, path: &[&str]) -> &'a Json {
    path.iter()
        .fold(value, |value, key| value.get(key).expect(key))
}

fn report(envelope: &Envelope) -> Json {
    assert_eq!(
        (envelope.status, envelope.exit_code),
        ("ok", 0),
        "{}",
        envelope.to_json()
    );
    assert_eq!(envelope.verb, "strata update");
    json::parse(envelope.payload_json.as_bytes()).expect("valid report JSON")
}

fn no_authority(envelope: &Envelope) {
    let json = json::parse(envelope.to_json().as_bytes()).expect("valid envelope JSON");
    for flag in [
        "reserve_disclosure_claim",
        "execution_authorized",
        "geotechnical_signoff",
        "regulatory_compliance_claim",
    ] {
        assert_eq!(field(&json, &["flags", flag]).as_bool(), Some(false));
    }
}

#[test]
fn new_hole_rebuilds_one_brick_reuses_the_remote_brick_and_matches_fresh_cli_replay() {
    let fixture = Fixture::new(BEFORE, AFTER);
    let envelope = fixture.invoke(true);
    let payload = report(&envelope);
    assert_eq!(
        field(&payload, &["schema"]).as_str(),
        Some("fmine.strata-update.v1")
    );
    assert_eq!(field(&payload, &["rebuilt_bricks"]).u64(), Some(1));
    assert_eq!(field(&payload, &["reused_bricks"]).u64(), Some(1));
    assert_eq!(
        field(&payload, &["full_rebuild_verified"]).as_bool(),
        Some(true)
    );
    assert_eq!(
        field(&payload, &["evidence_class"]).as_str(),
        Some("modelled_uncalibrated")
    );
    assert!(
        field(&payload, &["broad_reasons"])
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        field(&payload, &["removed_bricks"])
            .as_array()
            .unwrap()
            .is_empty()
    );

    let affected = field(&payload, &["invalidated"]).as_array().unwrap();
    assert_eq!(affected.len(), 1);
    assert_eq!(
        field(&affected[0], &["coord"]),
        &Json::Array(vec![Json::Number("0".into()); 3])
    );
    assert!(
        field(&affected[0], &["causes"])
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str() == Some("conditioning_neighbourhood_changed"))
    );
    for (key, expected) in [
        ("sample_ids", "hole-new/interval-1"),
        ("page_ids", "synthetic-assays/page-new"),
    ] {
        assert!(
            field(&affected[0], &[key])
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str() == Some(expected))
        );
    }
    assert!(
        field(&payload, &["touched_page_ids"])
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str() == Some("synthetic-assays/page-new"))
    );
    for (name, vintage, contents) in [
        ("before_source", "previous_vintage", BEFORE),
        ("after_source", "new_vintage", AFTER),
    ] {
        let digest = sha256(contents.as_bytes()).to_hex();
        assert_eq!(
            field(&payload, &[name, "sha256"]).as_str(),
            Some(digest.as_str())
        );
        assert_eq!(
            field(&payload, &[name, "bytes"]).u64(),
            Some(contents.len() as u64)
        );
        assert_eq!(field(&payload, &[vintage]).as_str(), Some(digest.as_str()));
    }
    assert_ne!(
        field(&payload, &["previous_anchor"]),
        field(&payload, &["snapshot_anchor"])
    );
    assert_eq!(
        envelope.certificate.as_deref(),
        field(&payload, &["snapshot_anchor"]).as_str()
    );
    assert_eq!(
        field(&payload, &["realization_merkle_roots"])
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for row in field(&payload, &["cutoffs"]).as_array().unwrap() {
        let tonnes = field(row, &["expected_dry_tonnes"]).f64().unwrap();
        let metal = field(row, &["expected_metal_grams"]).f64().unwrap();
        let grade = field(row, &["derived_grade_gpt"]).f64().unwrap();
        assert!(tonnes > 0.0 && metal > 0.0);
        assert!(grade >= field(row, &["cutoff_gpt"]).f64().unwrap());
        assert!((grade - metal / tonnes).abs() <= 1e-6);
    }
    no_authority(&envelope);

    let (repeat, format) = invoke(&update_args(true), &fixture.root);
    assert_eq!(format, OutputFormat::Json);
    assert_eq!(envelope.to_json(), repeat.to_json());
    let mut markdown_args = update_args(true);
    markdown_args.extend(args(&["--format", "markdown"]));
    let (markdown, status) = run(&markdown_args, &fixture.root);
    assert_eq!(status, 0);
    assert_eq!(
        Some(markdown.as_str()),
        envelope.rendered_markdown.as_deref()
    );
    for expected in [
        "# Strata incremental update",
        "Rebuilt 1 bricks; reused 1 bricks",
        "bit-identical",
        "reconstructs the before snapshot",
        "not observed disk reads",
    ] {
        assert!(markdown.contains(expected), "missing {expected}");
    }
    for contents in [BEFORE, AFTER] {
        assert!(markdown.contains(&sha256(contents.as_bytes()).to_hex()));
    }

    // Reconstruct the after inventory as a complete baseline through the public CLI itself.
    let fresh_args = args(&[
        "strata",
        "update",
        "--before",
        "after.toml",
        "--after",
        "after.toml",
        "--verify-full",
    ]);
    let fresh = report(&invoke(&fresh_args, &fixture.root).0);
    assert_eq!(field(&fresh, &["rebuilt_bricks"]).u64(), Some(0));
    assert_eq!(field(&fresh, &["reused_bricks"]).u64(), Some(2));
    for key in [
        "snapshot_anchor",
        "schedule_digest",
        "realization_merkle_roots",
        "cutoffs",
    ] {
        assert_eq!(field(&payload, &[key]), field(&fresh, &[key]), "{key}");
    }
    fixture.assert_unchanged();
}

#[test]
fn unrequested_full_verification_stays_unknown_and_discovery_names_the_read_only_command() {
    let fixture = Fixture::new(BEFORE, BEFORE);
    let envelope = fixture.invoke(false);
    let payload = report(&envelope);
    assert_eq!(field(&payload, &["full_rebuild_verified"]), &Json::Null);
    assert_eq!(field(&payload, &["rebuilt_bricks"]).u64(), Some(0));
    assert_eq!(field(&payload, &["reused_bricks"]).u64(), Some(2));
    assert!(
        envelope
            .rendered_markdown
            .as_ref()
            .unwrap()
            .contains("not requested")
    );

    let docs = invoke(&args(&["robot-docs"]), &fixture.root).0;
    assert_eq!(docs.exit_code, 0, "{}", docs.to_json());
    let docs = json::parse(docs.payload_json.as_bytes()).unwrap();
    let entry = field(&docs, &["strata_update"]);
    assert_eq!(
        field(entry, &["input_schema"]).as_str(),
        Some("fmine.strata-bricks.v1")
    );
    assert_eq!(
        field(entry, &["output_schema"]).as_str(),
        Some("fmine.strata-update.v1")
    );
    assert!(
        field(entry, &["limits"])
            .as_str()
            .unwrap()
            .starts_with("Read-only.")
    );
    let schemas = invoke(&args(&["robot", "schema", "verbs"]), &fixture.root).0;
    assert_eq!(schemas.exit_code, 0, "{}", schemas.to_json());
    let schemas = json::parse(schemas.payload_json.as_bytes()).unwrap();
    assert!(
        field(&schemas, &["document", "enum"])
            .as_array()
            .unwrap()
            .iter()
            .any(|verb| verb.as_str() == Some("strata update"))
    );
    fixture.assert_unchanged();
}

#[test]
fn late_assays_unknown_fields_wrong_units_and_invalid_inputs_refuse_without_writing() {
    let cases = [
        (
            AFTER.replace(
                "available_ns = 1_900_050_000_000_000_000",
                "available_ns = 1_900_200_000_000_000_000",
            ),
            "FMINE-REF-108",
        ),
        (
            AFTER.replace(
                "recorded_ns = 1_900_050_000_000_000_001",
                "recorded_ns = 1_900_200_000_000_000_001",
            ),
            "FMINE-REF-108",
        ),
        (
            format!("unrecognized = \"ignored\"\n{AFTER}"),
            "FMINE-REF-105",
        ),
        (
            format!("{AFTER}\n[[unknown_table]]\nfield = \"ignored\"\n"),
            "FMINE-REF-105",
        ),
        (
            AFTER.replace(
                "grade_unit = \"g_per_t\"",
                "grade_unit = \"oz_per_short_ton\"",
            ),
            "FMINE-REF-105",
        ),
        (
            AFTER.replace("coordinate_unit = \"m\"", "coordinate_unit = \"ft\""),
            "FMINE-REF-105",
        ),
        (
            AFTER.replace("x_m = \"7.5\"", "x_m = \"NaN\""),
            "FMINE-REF-105",
        ),
        (
            AFTER.replace("realizations = 2", "realizations = 33"),
            "FMINE-REF-105",
        ),
        (
            AFTER.replace("id = \"hole-new/interval-1\"", "id = \"hole-a/interval-1\""),
            "FMINE-REF-109",
        ),
        (
            BEFORE.replace(
                "as_of_ns = 1_900_000_000_000_000_000",
                "as_of_ns = 1_899_500_000_000_000_000",
            ),
            "FMINE-REF-502",
        ),
    ];
    for (after, code) in cases {
        assert_ne!(after, AFTER, "mutation must change input");
        let fixture = Fixture::new(BEFORE, &after);
        let envelope = fixture.invoke(true);
        assert_eq!(envelope.status, "refused", "{}", envelope.to_json());
        assert_ne!(envelope.exit_code, 0);
        assert_eq!(
            envelope.refusal.as_ref().unwrap().code,
            code,
            "{}",
            envelope.to_json()
        );
        assert!(!envelope.payload_json.contains("\"cutoffs\""));
        assert!(envelope.certificate.is_none());
        no_authority(&envelope);
        fixture.assert_unchanged();
    }
}

#[test]
fn malformed_command_lines_are_usage_errors_before_any_source_read() {
    for words in [
        vec!["strata", "update", "--before", "before.toml"],
        vec![
            "strata", "update", "--before", "a", "--after", "b", "--before", "c",
        ],
        vec![
            "strata",
            "update",
            "--before",
            "a",
            "--after",
            "b",
            "--verify-full",
            "--verify-full",
        ],
        vec![
            "strata",
            "update",
            "--before",
            "a",
            "--after",
            "b",
            "--unknown",
        ],
    ] {
        let words = args(&words);
        assert!(parse_args(&words, Path::new(".")).is_err());
        let envelope = invoke(&words, Path::new(".")).0;
        assert_eq!((envelope.status, envelope.exit_code), ("usage_error", 2));
        assert_eq!(envelope.verb, "strata update");
    }
}
