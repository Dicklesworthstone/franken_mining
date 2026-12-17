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
fn execution_prices_extra_hours_against_the_best_regular_plan_including_substitutes() {
    let input = "tests/planning/crew_offer.json";
    let (out, code) = run(&["plan", "execution", "--input", input, "--json"]);
    assert_eq!(code, 0, "{out}");
    let envelope = json::parse(out.as_bytes()).unwrap();
    let p = envelope.get("payload").unwrap();
    let offer = p.get("crew_offer").unwrap();
    let source = offer.get("source").unwrap();
    assert_eq!(
        source.get("locator").and_then(Json::as_str),
        Some("$.crew_offer")
    );
    assert_eq!(source.get("sha256"), p.get("source").unwrap().get("sha256"));
    assert_ne!(offer.get("regular_digest"), offer.get("expanded_digest"));
    let old = p.get("cases").unwrap().as_array().unwrap();
    let expanded = offer.get("expanded_cases").unwrap().as_array().unwrap();
    let comparisons = offer.get("comparisons").unwrap().as_array().unwrap();
    assert_eq!((old.len(), expanded.len(), comparisons.len()), (4, 4, 4));
    let amount = |row: &Json, key| row.get(key).and_then(Json::f64).unwrap();
    for ((a, b), c) in old.iter().zip(expanded).zip(comparisons) {
        for key in ["plan_id", "scenario_id"] {
            assert_eq!(a.get(key), b.get(key));
            assert_eq!(a.get(key), c.get(key));
        }
        assert_eq!(
            c.get("best_regular_plan_id").and_then(Json::as_str),
            Some("steady")
        );
        assert_eq!(amount(c, "best_regular_usd"), 340000.0);
        assert_eq!(
            amount(b, "executed_net_value_usd") - amount(c, "after_fee_usd"),
            75000.0
        );
    }
    // Four regular hours pay for stripping. Four more recover half the ore.
    // A separate bench adds 100k until the expanded shift can mine all the rich ore.
    assert_eq!(old[0].get("plan_id").and_then(Json::as_str), Some("push"));
    assert_eq!(amount(&old[0], "crew_hours_used"), 8.0);
    assert_eq!(
        old[0]
            .get("crew_limited_blocks")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .as_str(),
        Some("rich")
    );
    assert_eq!(amount(&old[0], "executed_net_value_usd"), 300000.0);
    assert_eq!(old[0].get("brittle").and_then(Json::as_bool), Some(true));
    assert_eq!(amount(&expanded[0], "crew_hours_used"), 12.0);
    assert_eq!(amount(&expanded[0], "executed_net_value_usd"), 440000.0);
    for (row, debt, grams) in [
        (&old[0], 4000.0, 8800.0),
        (&expanded[0], 0.0, 12800.0),
        (&expanded[2], 8000.0, 2400.0),
    ] {
        let totals = row.get("compliance").unwrap().get("totals").unwrap();
        assert_eq!(amount(totals, "closing_debt_dry_tonnes"), debt);
        assert_eq!(amount(totals, "extracted_metal_grams"), grams);
    }
    let clear = &comparisons[0];
    assert_eq!(amount(clear, "same_plan_gain_usd"), 140000.0);
    assert_eq!(amount(clear, "break_even_fee_usd"), 100000.0);
    assert_eq!(amount(clear, "margin_vs_best_regular_usd"), 25000.0);
    let closed = &comparisons[2];
    assert_eq!(amount(closed, "same_plan_gain_usd"), 0.0);
    assert_eq!(closed.get("break_even_fee_usd"), Some(&Json::Null));
    assert_eq!(amount(closed, "after_fee_usd"), -15000.0);
    assert_eq!(amount(closed, "margin_vs_best_regular_usd"), -355000.0);
    assert_eq!(p.get("scenario_probabilities"), Some(&Json::Null));
    assert_eq!(p.get("execution_authorized"), Some(&Json::Bool(false)));
    let (md, code) = run(&[
        "plan",
        "execution",
        "--input",
        input,
        "--format",
        "markdown",
    ]);
    assert_eq!(code, 0);
    assert!(
        md.contains("| clear | push | steady | 340000 | 140000 | 100000 | 365000 | 25000 | 0 |"),
        "{md}"
    );
    assert!(md.contains(
        "| rich-face-closed | push | steady | 340000 | 0 | — | -15000 | -355000 | 8000 |"
    ));
    assert!(md.contains(p.get("digest").unwrap().as_str().unwrap()));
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
