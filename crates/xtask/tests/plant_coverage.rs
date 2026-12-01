//! SYNTHETIC finite-population coverage, independent count/tonne/metal answers and live CLI guards.
//! Determinism: Exact

#![cfg(test)]
#![allow(clippy::expect_used)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, OutputFormat, invoke};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{Json, parse};

const TEXT: &str = include_str!("../../../tests/plant/geomet_coverage.toml");
const CARD: &str = include_str!("../../../tests/plant/geomet_recovery.toml");
const MULTIVARIABLE_CARD: &str = include_str!("../../../tests/plant/recovery_card.toml");
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn scratch() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "fmine-geomet-coverage-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    ));
    std::fs::create_dir_all(&path).expect("test directory");
    path
}
fn at<'a>(value: &'a Json, path: &[&str]) -> &'a Json {
    path.iter()
        .fold(value, |value, key| value.get(key).expect(key))
}
fn array(value: &Json) -> &[Json] {
    value.as_array().expect("array")
}
fn exact(value: &Json, numerator: &str, denominator: &str) {
    assert_eq!(at(value, &["numerator"]).as_str(), Some(numerator));
    assert_eq!(at(value, &["denominator"]).as_str(), Some(denominator));
}
fn changed(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "mutation must target submitted bytes");
    text.replacen(from, to, 1)
}
fn evaluate(text: &str) -> (Envelope, Json) {
    let root = scratch();
    std::fs::write(root.join("coverage.toml"), text).expect("worksheet");
    let args = ["plant", "coverage", "--input", "coverage.toml", "--json"].map(str::to_owned);
    let (envelope, format) = invoke(&args, &root);
    assert_eq!(format, OutputFormat::Json);
    assert_eq!(
        invoke(&args, &root).0.to_json(),
        envelope.to_json(),
        "repeat exact source bytes"
    );
    let value = parse(envelope.payload_json.as_bytes()).expect("valid JSON payload");
    (envelope, value)
}
fn refused(text: &str) -> Json {
    let (envelope, value) = evaluate(text);
    assert_ne!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert!(envelope.refusal.is_some());
    assert_eq!(at(&value, &["submitted_worksheet"]).as_str(), Some(text));
    assert_eq!(at(&value, &["result"]), &Json::Null);
    assert_eq!(at(&value, &["admitted_claim"]), &Json::Null);
    assert_eq!(at(&value, &["receipt_digest"]), &Json::Null);
    value
}

#[test]
fn actual_command_separates_count_tonnes_and_metal_and_retains_original_tokens() {
    let (envelope, value) = evaluate(TEXT);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(
        at(&value, &["schema"]).as_str(),
        Some("fmine.geomet-coverage-result.v1")
    );
    assert_eq!(at(&value, &["submitted_worksheet"]).as_str(), Some(TEXT));
    assert_eq!(
        at(&value, &["source", "sha256"]).as_str(),
        Some(sha256(TEXT.as_bytes()).to_hex().as_str())
    );
    let report = at(&value, &["result"]);
    assert_eq!(at(report, &["total_smus"]).i64(), Some(2));
    assert_eq!(at(report, &["covered_smus"]).i64(), Some(1));
    assert_eq!(at(report, &["uncovered_smus"]).i64(), Some(1));
    assert_eq!(at(report, &["unique_test_origins"]).i64(), Some(1));
    exact(at(report, &["total_dry_tonnes"]), "100", "1");
    exact(at(report, &["covered_dry_tonnes"]), "80", "1");
    exact(at(report, &["total_contained_grams"]), "140", "1");
    exact(at(report, &["covered_contained_grams"]), "80", "1");
    exact(at(report, &["uncovered_contained_grams"]), "60", "1");
    exact(at(report, &["tested_recovery", "lower"]), "9", "10");
    exact(at(report, &["tested_recovery", "upper"]), "9", "10");
    let bands = array(at(report, &["bands"]));
    assert_eq!(bands.len(), 2, "tied quantile cut values coalesce");
    assert_eq!(at(&bands[0], &["covered"]).as_bool(), Some(true));
    assert_eq!(at(&bands[1], &["covered"]).as_bool(), Some(false));
    assert_eq!(at(&bands[0], &["lower_inclusive"]).as_bool(), Some(true));
    assert_eq!(at(&bands[1], &["lower_inclusive"]).as_bool(), Some(false));
    assert_eq!(
        array(at(report, &["missing_target_percentiles"]))
            .iter()
            .map(Json::i64)
            .collect::<Vec<_>>(),
        vec![Some(75), Some(95)]
    );
    let declarations = array(at(&value, &["declarations"]));
    assert_eq!(declarations.len(), 4);
    assert_eq!(
        at(&declarations[1], &["tokens", "primary", "raw"]).as_str(),
        Some("1.000")
    );
    assert_eq!(
        at(&declarations[3], &["tokens", "recovery_upper", "raw"]).as_str(),
        Some("0.900")
    );
    for declaration in declarations {
        assert!(
            at(declaration, &["source", "locator"])
                .as_str()
                .expect("locator")
                .contains("line/")
        );
    }
    for key in ["source_claim", "admitted_claim"] {
        assert_eq!(at(&value, &[key, "evidence"]).as_str(), Some("Assumed"));
        assert_eq!(
            at(&value, &[key, "confidentiality"]).as_str(),
            Some("Internal")
        );
        assert_eq!(
            at(&value, &[key, "calibration"]).as_str(),
            Some("uncalibrated")
        );
    }
    assert_eq!(array(at(&value, &["source_claim", "sources"])).len(), 4);
    let full = parse(envelope.to_json().as_bytes()).expect("envelope JSON");
    for (_, flag) in at(&full, &["flags"]).as_object().expect("flags") {
        assert_eq!(flag.as_bool(), Some(false));
    }
    assert!(envelope.no_claim.expect("scope").contains("equal-support"));
    let markdown = envelope.rendered_markdown.expect("rendered report");
    assert!(markdown.contains("Percentile bands"));
    assert!(markdown.contains("| 75 | missing |"));
    assert!(markdown.contains("| Contained Au grams | 140 | 80 | 60 |"));
}

#[test]
fn physical_replicates_do_not_fill_gaps_or_change_sparse_sample_targets() {
    let mut text = TEXT.to_owned();
    for n in 2..=10 {
        text.push_str(&format!(
            "\n[[sample]]\nid = \"lab-{n:02}\"\norigin_id = \"physical-core-01\"\nprimary = \"1\"\nrecovery_lower = \"0.9\"\nrecovery_upper = \"0.9\"\navailable_ns = \"3\"\nsupport = \"point_core\"\n",
        ));
    }
    let (envelope, repeated) = evaluate(&text);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    let (_, original) = evaluate(TEXT);
    assert_eq!(at(&repeated, &["result"]), at(&original, &["result"]));
    assert_eq!(
        array(at(&repeated, &["samples"])).len(),
        10,
        "replicates remain in source"
    );
    let conflict = changed(
        &text,
        "id = \"lab-02\"\norigin_id = \"physical-core-01\"\nprimary = \"1\"",
        "id = \"lab-02\"\norigin_id = \"physical-core-01\"\nprimary = \"3\"",
    );
    refused(&conflict);
}

#[test]
fn changing_physical_mass_preserves_count_bands_but_changes_exact_metal_exposure() {
    let text = changed(TEXT, "dry_tonnes = \"80\"", "dry_tonnes = \"8000\"");
    let (envelope, value) = evaluate(&text);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    let report = at(&value, &["result"]);
    assert_eq!(at(report, &["covered_smus"]).i64(), Some(1));
    assert_eq!(array(at(report, &["bands"])).len(), 2);
    exact(at(report, &["covered_contained_grams"]), "8000", "1");
    exact(at(report, &["uncovered_contained_grams"]), "60", "1");
    assert_eq!(
        array(at(report, &["missing_target_percentiles"]))
            .iter()
            .map(Json::i64)
            .collect::<Vec<_>>(),
        vec![Some(75), Some(95)]
    );
}

#[test]
fn untimed_incomplete_or_incompatible_inputs_never_become_coverage() {
    for (from, to) in [
        ("complete = \"true\"", "complete = \"false\""),
        (
            "mass_unit = \"dry_metric_tonnes\"",
            "mass_unit = \"wet_tonnes\"",
        ),
        ("grade_unit = \"g_per_dry_t\"", "grade_unit = \"percent\""),
        (
            "percentile_basis = \"equal_count_fixed_support\"",
            "percentile_basis = \"tonnage\"",
        ),
        ("smu_dx_cm = \"1000\"", "smu_dx_cm = \"0\""),
        ("available_ns = \"3\"", "available_ns = \"6\""),
        (
            "population_available_ns = \"0\"",
            "population_available_ns = \"6\"",
        ),
        ("dry_tonnes = \"20\"", "dry_tonnes = \"-20\""),
        ("recovery_upper = \"0.900\"", "recovery_upper = \"1.01\""),
        ("support = \"point_core\"", "support = \"smu_block\""),
        ("id = \"smu-high\"", "id = \"smu-low\""),
    ] {
        refused(&changed(TEXT, from, to));
    }
    let no_samples = TEXT
        .split("\n[[sample]]")
        .next()
        .expect("population header");
    let (envelope, value) = evaluate(no_samples);
    assert_eq!(
        envelope.exit_code,
        0,
        "absence is reported: {}",
        envelope.to_json()
    );
    assert_eq!(at(&value, &["result", "covered_smus"]).i64(), Some(0));
    assert_eq!(at(&value, &["result", "tested_recovery"]), &Json::Null);
    assert_eq!(
        array(at(&value, &["result", "missing_target_percentiles"])).len(),
        5
    );
}

fn gated(card: &str, coverage: &str, use_gate: bool) -> (Envelope, Json) {
    let root = scratch();
    std::fs::write(root.join("card.toml"), card).expect("recovery card");
    std::fs::write(root.join("coverage.toml"), coverage).expect("coverage worksheet");
    let mut args = vec!["plant", "recovery", "--input", "card.toml"];
    if use_gate {
        args.extend(["--coverage", "coverage.toml"]);
    }
    args.push("--json");
    let (envelope, format) = invoke(
        &args.into_iter().map(str::to_owned).collect::<Vec<_>>(),
        &root,
    );
    assert_eq!(format, OutputFormat::Json);
    let value = parse(envelope.payload_json.as_bytes()).expect("recovery JSON");
    (envelope, value)
}

#[test]
fn optional_recovery_gate_refuses_untested_band_inside_the_original_card_box() {
    let covered = changed(CARD, "value = \"1.000\"", "value = \"1\"");
    let (envelope, value) = gated(&covered, TEXT, true);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(
        at(&value, &["schema"]).as_str(),
        Some("fmine.plant-recovery-coverage.v1")
    );
    assert_eq!(
        at(&value, &["coverage", "submitted_worksheet"]).as_str(),
        Some(TEXT)
    );
    assert_eq!(
        at(&value, &["recovery", "submitted_worksheet"]).as_str(),
        Some(covered.as_str())
    );
    assert_ne!(
        at(&value, &["recovery", "evaluation", "admitted_claim"]),
        &Json::Null
    );
    let untested = changed(CARD, "value = \"1.000\"", "value = \"3\"");
    assert_eq!(
        gated(&untested, TEXT, false).0.exit_code,
        0,
        "the original validity box admits this input"
    );
    let (envelope, value) = gated(&untested, TEXT, true);
    assert_ne!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(
        envelope.refusal.as_ref().expect("refusal").code,
        "FMINE-REF-203"
    );
    assert_eq!(
        at(&value, &["recovery", "evaluation", "admitted_claim"]),
        &Json::Null
    );
    assert_eq!(
        at(&value, &["coverage", "submitted_worksheet"]).as_str(),
        Some(TEXT)
    );
    assert_eq!(
        at(&value, &["recovery", "submitted_worksheet"]).as_str(),
        Some(untested.as_str())
    );
    let just_above_cut = changed(CARD, "value = \"1.000\"", "value = \"1000001/1000000\"");
    assert_eq!(gated(&just_above_cut, TEXT, false).0.exit_code, 0);
    assert_eq!(
        gated(&just_above_cut, TEXT, true)
            .0
            .refusal
            .as_ref()
            .expect("exact band edge refusal")
            .code,
        "FMINE-REF-203"
    );
    let retrospective = changed(&covered, "start_ns = \"10\"", "start_ns = \"4\"");
    assert_ne!(
        gated(&retrospective, TEXT, true).0.exit_code,
        0,
        "future evidence cannot qualify an earlier processing interval"
    );
    let multiple = changed(
        MULTIVARIABLE_CARD,
        "id = \"invented-test-work\"",
        "id = \"invented-geomet-test-work\"",
    );
    assert_ne!(
        gated(&multiple, TEXT, true).0.exit_code,
        0,
        "one-variable coverage cannot qualify a multivariable card"
    );
}

#[test]
fn explicit_cli_flags_and_robot_docs_expose_the_actual_coverage_route() {
    let root = scratch();
    let (docs, _) = invoke(&["robot-docs".into(), "--json".into()], &root);
    let value = parse(docs.payload_json.as_bytes()).expect("robot docs");
    assert_eq!(
        at(&value, &["plant_coverage", "schema"]).as_str(),
        Some("fmine.geomet-coverage.v1")
    );
    for words in [
        vec!["plant", "coverage", "coverage.toml", "--json"],
        vec!["plant", "recovery", "--coverage", "coverage.toml", "--json"],
        vec![
            "plant",
            "recovery",
            "--input",
            "card.toml",
            "--input",
            "coverage.toml",
            "--json",
        ],
    ] {
        let (envelope, _) = invoke(
            &words.into_iter().map(str::to_owned).collect::<Vec<_>>(),
            &root,
        );
        assert_eq!(envelope.status, "usage_error");
    }
}
