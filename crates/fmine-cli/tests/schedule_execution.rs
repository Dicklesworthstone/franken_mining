//! DESIGN (bd-uxg1). Public command behavior against an independently hand-calculated stress case.
#![allow(clippy::unwrap_used)]

use fmine_io::omf::json::{self, Json};
use std::path::Path;

fn run(args: &[&str]) -> (String, u8) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    fmine_cli::run(
        &args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
        root,
    )
}

#[test]
fn execution_router_exposes_paired_reversal_and_retains_deferred_inventory() {
    let args = [
        "plan",
        "execution",
        "--input",
        "tests/planning/schedule_execution.json",
        "--json",
    ];
    let (output, code) = run(&args);
    assert_eq!(code, 0, "{output}");
    assert_eq!((output.clone(), code), run(&args));
    let parsed = json::parse(output.as_bytes()).unwrap();
    let report = parsed.get("payload").unwrap();
    assert_eq!(
        report.get("evidence_class").and_then(Json::as_str),
        Some("Assumed")
    );
    assert_eq!(report.get("scenario_probabilities"), Some(&Json::Null));
    assert_eq!(
        report.get("forecast_registered").and_then(Json::as_bool),
        Some(false)
    );
    let cases = report.get("cases").unwrap().as_array().unwrap();
    assert_eq!(cases.len(), 4);
    let stressed = cases
        .iter()
        .find(|case| {
            case.get("plan_id").and_then(Json::as_str) == Some("higher-grade")
                && case.get("scenario_id").and_then(Json::as_str) == Some("rich-face-unavailable")
        })
        .unwrap();
    for (key, expected) in [
        ("planned_net_value_usd", 1000.0),
        ("executed_net_value_usd", 200.0),
        ("planned_delta_to_baseline_usd", 200.0),
        ("executed_delta_to_baseline_usd", -600.0),
    ] {
        assert_eq!(
            stressed.get(key).and_then(Json::f64),
            Some(expected),
            "{key}"
        );
    }
    assert_eq!(stressed.get("brittle").and_then(Json::as_bool), Some(true));
    assert_eq!(
        stressed.get("movement_kind").and_then(Json::as_str),
        Some("hypothetical")
    );
    let compliance = stressed.get("compliance").unwrap();
    let totals = compliance.get("totals").unwrap();
    for (key, expected) in [
        ("extracted_dry_tonnes", 100.0),
        ("extracted_metal_grams", 50.0),
        ("closing_debt_dry_tonnes", 100.0),
        ("unscheduled_extracted_dry_tonnes", 100.0),
    ] {
        assert_eq!(totals.get(key).and_then(Json::f64), Some(expected), "{key}");
    }
    let original = report.get("declared_input").unwrap();
    assert_eq!(
        original.get("evidence").and_then(Json::as_str),
        Some("synthetic")
    );
    assert!(
        report
            .get("source")
            .unwrap()
            .get("sha256")
            .unwrap()
            .as_str()
            .unwrap()
            .len()
            == 64
    );
    for key in [
        "reserve_disclosure_claim",
        "execution_authorized",
        "geotechnical_signoff",
        "regulatory_compliance_claim",
    ] {
        assert_eq!(report.get(key).and_then(Json::as_bool), Some(false));
    }
    let (markdown, code) = run(&[
        "plan",
        "execution",
        "--input",
        "tests/planning/schedule_execution.json",
        "--format",
        "markdown",
    ]);
    assert_eq!(code, 0);
    assert!(markdown.contains("Brittle"));
    assert!(markdown.contains("hypothetical"));
    let (docs, code) = run(&["robot-docs", "--json"]);
    assert_eq!(code, 0);
    assert!(docs.contains("fmine.schedule-execution.v1"));
}

#[test]
fn execution_router_distinguishes_missing_input_from_bad_usage() {
    for args in [
        vec!["plan", "execution"],
        vec!["plan", "execution", "--input", "--json"],
        vec!["plan", "execution", "--synthetic"],
    ] {
        assert_eq!(run(&args).1, 2);
    }
    let (output, code) = run(&[
        "plan",
        "execution",
        "--input",
        "tests/planning/no-such-execution.json",
        "--json",
    ]);
    assert_eq!(code, 5, "{output}");
    assert!(output.contains("FMINE-REF-506"));
}
