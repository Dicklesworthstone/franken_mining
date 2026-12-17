//! DESIGN (bd-uxg1). Exercise the public router on a hand-calculated period worksheet.
#![allow(clippy::unwrap_used)]

use fmine_io::omf::json::{self, Json};
use std::path::Path;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn run(args: &[&str]) -> (String, u8) {
    fmine_cli::run(
        &args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
        root(),
    )
}

#[test]
fn router_exposes_source_bound_compliance_and_robot_contract() {
    let args = [
        "plan",
        "compliance",
        "--input",
        "tests/planning/schedule_compliance.json",
        "--json",
    ];
    let (output, code) = run(&args);
    assert_eq!(code, 0, "{output}");
    assert_eq!((output.clone(), code), run(&args));
    let parsed = json::parse(output.as_bytes()).unwrap();
    assert_eq!(
        parsed.get("verb").and_then(Json::as_str),
        Some("plan compliance")
    );
    let payload = parsed.get("payload").unwrap();
    assert_eq!(
        payload
            .get("totals")
            .unwrap()
            .get("closing_debt_dry_tonnes")
            .and_then(Json::f64),
        Some(55.0)
    );
    let (markdown, code) = run(&[
        "plan",
        "compliance",
        "--input",
        "tests/planning/schedule_compliance.json",
        "--format",
        "markdown",
    ]);
    assert_eq!(code, 0);
    assert!(markdown.contains("Spatial compliance"));
    assert!(markdown.contains("stripping debt"));
    let (docs, code) = run(&["robot-docs", "--json"]);
    assert_eq!(code, 0);
    assert!(docs.contains("plan compliance --input"));
    assert!(docs.contains("fmine.schedule-compliance.v1"));
    let registry = include_str!("../../../registries/verbs.toml");
    assert!(registry.contains("path = \"plan compliance\""));
}

#[test]
fn router_keeps_usage_and_missing_source_failures_distinct() {
    for args in [
        vec!["plan", "compliance"],
        vec!["plan", "compliance", "--synthetic"],
        vec!["plan", "compliance", "--input", "--json"],
    ] {
        let (output, code) = run(&args);
        assert_eq!(code, 2, "{output}");
    }
    let (output, code) = run(&[
        "plan",
        "compliance",
        "--input",
        "tests/planning/no-such-compliance.json",
        "--json",
    ]);
    assert_eq!(code, 5, "{output}");
    assert!(output.contains("FMINE-REF-506"));
}
