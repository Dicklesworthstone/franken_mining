//! SYNTHETIC actual-command regressions for the source-bound sampler/reference audit.
//! Determinism: DeterministicPerIsa

#![cfg(test)]
#![allow(clippy::expect_used)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, OutputFormat, invoke};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{Json, parse};

const TEXT: &str = include_str!("../../../tests/plant/sampler_audit.toml");
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn run(text: &str) -> (Envelope, Json) {
    let root: PathBuf = std::env::temp_dir().join(format!(
        "fmine-sampler-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&root).expect("test directory");
    std::fs::write(root.join("sampler.toml"), text).expect("worksheet");
    let args = [
        "plant",
        "sampler-audit",
        "--input",
        "sampler.toml",
        "--json",
    ]
    .map(str::to_owned);
    let (envelope, format) = invoke(&args, &root);
    assert_eq!(format, OutputFormat::Json);
    assert_eq!(invoke(&args, &root).0.to_json(), envelope.to_json());
    let payload = parse(envelope.payload_json.as_bytes()).expect("valid payload JSON");
    (envelope, payload)
}
fn at<'a>(value: &'a Json, path: &[&str]) -> &'a Json {
    path.iter()
        .fold(value, |value, key| value.get(key).expect(key))
}
fn close(actual: &Json, expected: f64) {
    let actual = actual.f64().expect("finite number");
    assert!(
        (actual - expected).abs() < 2e-10 * expected.abs().max(1e-10),
        "{actual} != {expected}"
    );
}

#[test]
fn sampler_audit_has_a_robot_contract_and_registered_verb() {
    let (docs, _) = invoke(
        &["robot-docs", "--json"].map(str::to_owned),
        std::path::Path::new("."),
    );
    assert_eq!(docs.exit_code, 0);
    let doc = parse(docs.payload_json.as_bytes()).expect("robot documentation");
    assert_eq!(
        at(&doc, &["plant_sampler_audit", "schema"]).as_str(),
        Some("fmine.plant-sampler-audit.v1")
    );

    let (schema, _) = invoke(
        &["robot", "schema", "verbs", "--json"].map(str::to_owned),
        std::path::Path::new("."),
    );
    assert_eq!(schema.exit_code, 0);
    let doc = parse(schema.payload_json.as_bytes()).expect("robot verb schema");
    assert!(
        at(&doc, &["document", "enum"])
            .as_array()
            .expect("registered verbs")
            .iter()
            .any(|verb| verb.as_str() == Some("plant sampler-audit"))
    );
}

#[test]
fn command_retains_the_original_audit_and_exposes_conditional_gls_with_reference_error() {
    let (envelope, value) = run(TEXT);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(at(&value, &["submitted_worksheet"]).as_str(), Some(TEXT));
    assert_eq!(
        at(&value, &["source", "sha256"]).as_str(),
        Some(sha256(TEXT.as_bytes()).to_hex().as_str())
    );
    close(
        at(&value, &["diagnostics", "differential_bias"]),
        9.0 / 4250.0,
    );
    close(
        at(&value, &["diagnostics", "conditional_variance"]),
        149.0 / 34_000_000.0,
    );
    close(at(&value, &["diagnostics", "chi_square"]), 2.0 / 17.0);
    assert_eq!(
        at(&value, &["source_pairs"])
            .as_array()
            .expect("pairs")
            .len(),
        2
    );
    assert_eq!(
        at(&value, &["raw_covariance_fraction2"])
            .as_array()
            .expect("covariance")
            .len(),
        16
    );
    assert_eq!(
        at(&value, &["admitted_claim", "evidence"]).as_str(),
        Some("Assumed")
    );
    assert_eq!(
        at(&value, &["admitted_claim", "confidentiality"]).as_str(),
        Some("Internal")
    );
    assert!(
        envelope
            .no_claim
            .expect("scope")
            .contains("No absolute sampler bias")
    );
    assert!(
        envelope
            .rendered_markdown
            .as_ref()
            .expect("markdown")
            .contains("Sampler differential-bias audit")
    );
    let rendered = parse(envelope.to_json().as_bytes()).expect("envelope");
    for (_, flag) in at(&rendered, &["flags"]).as_object().expect("flags") {
        assert_eq!(flag.as_bool(), Some(false));
    }
    assert!(envelope.certificate.is_none());
}

#[test]
fn failed_constant_bias_model_keeps_source_and_diagnostics_but_has_no_claim() {
    let text = TEXT.replace(
        "global_chi_square_limit = \"10\"",
        "global_chi_square_limit = \"0.01\"",
    );
    let (envelope, value) = run(&text);
    assert_ne!(envelope.exit_code, 0);
    assert_eq!(
        envelope.refusal.as_ref().expect("refusal").code,
        "FMINE-REF-201"
    );
    assert_eq!(
        at(&value, &["submitted_worksheet"]).as_str(),
        Some(text.as_str())
    );
    assert_eq!(at(&value, &["admitted_claim"]), &Json::Null);
    close(at(&value, &["diagnostics", "chi_square"]), 2.0 / 17.0);
    assert_eq!(
        at(&value, &["source_pairs"])
            .as_array()
            .expect("pairs")
            .len(),
        2
    );
}

#[test]
fn command_refuses_implicit_units_and_numerically_invalid_covariance() {
    let (envelope, _) =
        run(&TEXT.replace("assay_unit = \"mass_fraction\"", "assay_unit = \"percent\""));
    assert_ne!(envelope.exit_code, 0);
    assert_eq!(
        envelope.refusal.as_ref().expect("unit refusal").code,
        "FMINE-REF-107"
    );
    let text = TEXT.replace("fraction2 = \"0.000009\"", "fraction2 = \"0\"");
    let (envelope, value) = run(&text);
    assert_eq!(
        envelope.refusal.as_ref().expect("covariance refusal").code,
        "FMINE-REF-207"
    );
    assert_eq!(at(&value, &["diagnostics"]), &Json::Null);
    assert_eq!(at(&value, &["admitted_claim"]), &Json::Null);
    assert_eq!(
        at(&value, &["submitted_worksheet"]).as_str(),
        Some(text.as_str())
    );
}
