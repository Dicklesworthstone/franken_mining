//! Synthetic native-binary controls for `BD-161`. No site or historical issuance claim.

#![cfg(test)]

use fmine_io::omf::json::{Json, parse};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const MODEL: &str = include_str!("../../../tests/recon/hindcast.toml");
const OUTCOMES: &str = include_str!("../../../tests/recon/hindcast_outcomes.toml");
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    dir: PathBuf,
}

impl Fixture {
    fn new(model: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "fmine-hindcast-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("model.toml"), model).unwrap();
        std::fs::write(dir.join("outcomes.toml"), OUTCOMES).unwrap();
        Self { dir }
    }

    fn run(&self, extra: &[&str]) -> (String, i32) {
        let output = Command::new(env!("CARGO_BIN_EXE_fmine"))
            .args(["recon", "hindcast", "--input", "model.toml", "--workspace"])
            .arg(&self.dir)
            .args(extra)
            .output()
            .unwrap();
        (
            String::from_utf8(output.stdout).unwrap(),
            output.status.code().unwrap_or(-1),
        )
    }

    fn freeze(&self) -> String {
        let (json, status) = self.run(&[]);
        assert_eq!(status, 0, "{json}");
        json
    }
}

fn payload(text: &str) -> Json {
    parse(text.as_bytes())
        .unwrap()
        .get("payload")
        .unwrap()
        .clone()
}

fn string<'a>(row: &'a Json, key: &str) -> &'a str {
    row.get(key).and_then(Json::as_str).unwrap()
}

fn number(row: &Json, key: &str) -> f64 {
    row.get(key).and_then(Json::f64).unwrap()
}

fn forecast<'a>(payload: &'a Json, id: &str) -> &'a Json {
    payload
        .get("forecasts")
        .and_then(Json::as_array)
        .unwrap()
        .iter()
        .find(|row| row.get("origin_id").and_then(Json::as_str) == Some(id))
        .unwrap()
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-12 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

#[test]
fn native_hindcast_refits_at_each_cut_with_correct_predictive_noise_and_prior() {
    let fixture = Fixture::new(MODEL);
    let result = fixture.freeze();
    let report = payload(&result);
    let early = forecast(&report, "early");
    let later = forecast(&report, "later");
    // Independent conjugate answers: precision 1 + n, mean sum(y)/(1+n).
    close(number(early, "mean"), 1.0);
    close(number(later, "mean"), 2.0);
    close(number(early, "parameter_variance"), 0.5);
    close(number(later, "parameter_variance"), 1.0 / 3.0);
    close(number(early, "standard_deviation"), 1.5_f64.sqrt());
    close(number(later, "standard_deviation"), (4.0_f64 / 3.0).sqrt());
    close(number(early, "observation_variance"), 1.0);
    assert_eq!(
        early.get("withheld_observations").and_then(Json::u64),
        Some(1)
    );
    assert_eq!(
        later.get("withheld_observations").and_then(Json::u64),
        Some(0)
    );
    let summary = report.get("summary").unwrap();
    assert_eq!(summary.get("paired_outcomes").and_then(Json::u64), Some(0));
    assert_eq!(summary.get("unresolved").and_then(Json::u64), Some(2));
    assert_eq!(
        report.get("uncalibrated").and_then(Json::as_bool),
        Some(true)
    );
    assert_eq!(report.get("issued").and_then(Json::as_bool), Some(false));
    assert_eq!(
        string(report.get("source").unwrap(), "sha256"),
        fmine_core::hash::sha256(MODEL.as_bytes()).to_hex()
    );
    assert_eq!(
        result,
        fixture.freeze(),
        "same input must reproduce the complete envelope"
    );
    let (markdown, status) = fixture.run(&["--format", "markdown"]);
    assert_eq!(status, 0, "{markdown}");
    assert!(!markdown.contains("Outcome worksheet "), "{markdown}");
}

#[test]
fn native_hindcast_future_and_delayed_values_cannot_change_the_early_forecast() {
    let fixture = Fixture::new(MODEL);
    let before = payload(&fixture.freeze());
    std::fs::write(
        fixture.dir.join("model.toml"),
        MODEL.replace("value = \"4\"", "value = \"40\""),
    )
    .unwrap();
    let after = payload(&fixture.freeze());
    assert_eq!(
        string(forecast(&before, "early"), "forecast_digest"),
        string(forecast(&after, "early"), "forecast_digest")
    );
    assert_ne!(
        string(forecast(&before, "later"), "forecast_digest"),
        string(forecast(&after, "later"), "forecast_digest")
    );
    assert_ne!(
        string(before.get("source").unwrap(), "sha256"),
        string(after.get("source").unwrap(), "sha256")
    );
    close(number(forecast(&after, "early"), "mean"), 1.0);

    let start = MODEL
        .find("[[observation]]\nid = \"delayed-assay\"")
        .unwrap();
    let end = start + MODEL[start..].find("[[origin]]").unwrap();
    let purged = format!("{}{}", &MODEL[..start], &MODEL[end..]);
    std::fs::write(fixture.dir.join("model.toml"), purged).unwrap();
    let purged = payload(&fixture.freeze());
    assert_eq!(
        string(forecast(&before, "early"), "forecast_digest"),
        string(forecast(&purged, "early"), "forecast_digest")
    );
    close(number(forecast(&purged, "later"), "mean"), 1.0);
}

#[test]
fn native_hindcast_scores_the_pinned_population_and_keeps_missing_outcomes() {
    let fixture = Fixture::new(MODEL);
    let before = payload(&fixture.freeze());
    let pin = string(&before, "frozen_set_digest");
    let (json, status) = fixture.run(&["--outcomes", "outcomes.toml", "--against-digest", pin]);
    assert_eq!(status, 0, "{json}");
    let report = payload(&json);
    assert_eq!(string(&report, "frozen_set_digest"), pin);
    let summary = report.get("summary").unwrap();
    assert_eq!(summary.get("population").and_then(Json::u64), Some(2));
    assert_eq!(summary.get("paired_outcomes").and_then(Json::u64), Some(1));
    assert_eq!(summary.get("unresolved").and_then(Json::u64), Some(1));
    assert_eq!(
        string(forecast(&report, "later").get("outcome").unwrap(), "status"),
        "unresolved"
    );
    let early = forecast(&report, "early").get("outcome").unwrap();
    assert_eq!(string(early, "status"), "scored");
    let learned = early.get("learned").unwrap();
    // At y = mean, CRPS = sigma (sqrt(2)-1)/sqrt(pi), NLL = log(2*pi*sigma^2)/2.
    let expected = 1.5_f64.sqrt() * (2.0_f64.sqrt() - 1.0) / std::f64::consts::PI.sqrt();
    close(number(learned, "crps"), expected);
    close(
        number(learned, "negative_log_density"),
        (3.0 * std::f64::consts::PI).ln() / 2.0,
    );
    assert_eq!(summary.get("learned_covered").and_then(Json::u64), Some(1));
    assert_eq!(summary.get("prior_covered").and_then(Json::u64), Some(1));
    assert_eq!(
        summary.get("skill_claim").and_then(Json::as_bool),
        Some(false)
    );
    let (markdown, status) = fixture.run(&[
        "--outcomes",
        "outcomes.toml",
        "--against-digest",
        pin,
        "--format",
        "markdown",
    ]);
    assert_eq!(status, 0, "{markdown}");
    assert!(markdown.contains("Scored 1 of 2 frozen origins"));
    let outcome_hash = fmine_core::hash::sha256(OUTCOMES.as_bytes()).to_hex();
    assert_eq!(
        string(report.get("outcome_source").unwrap(), "sha256"),
        outcome_hash
    );
    assert!(markdown.lines().any(|line| {
        line.starts_with("Outcome worksheet ")
            && line.ends_with(&format!("/outcomes.toml (SHA-256 `{outcome_hash}`)."))
    }));
    assert!(
        markdown
            .lines()
            .any(|row| row.starts_with("| later |") && row.contains("| unresolved |"))
    );
}

#[test]
fn native_hindcast_checks_the_pin_before_opening_the_outcome_file() {
    let fixture = Fixture::new(MODEL);
    let before = payload(&fixture.freeze());
    let pin = string(&before, "frozen_set_digest");
    std::fs::write(
        fixture.dir.join("model.toml"),
        MODEL.replace("prior_mean = \"0\"", "prior_mean = \"1\""),
    )
    .unwrap();
    let (json, status) =
        fixture.run(&["--outcomes", "does-not-exist.toml", "--against-digest", pin]);
    assert_ne!(status, 0, "{json}");
    assert!(json.contains("FMINE-REF-507"), "{json}");
    assert!(!json.contains("FMINE-REF-506"), "{json}");
}

#[test]
fn native_hindcast_refuses_post_cut_model_ancestors_and_unknown_rows() {
    let late = MODEL.replacen(
        "kind = \"reference_prior\"\navailable_ns = 1",
        "kind = \"fitted_parameters\"\navailable_ns = 15",
        1,
    );
    let fixture = Fixture::new(&late);
    let (json, status) = fixture.run(&[]);
    assert_ne!(status, 0, "{json}");
    assert!(json.contains("FMINE-REF-110"), "{json}");
    let unknown = format!("{MODEL}\n[[unmodelled_inputs]]\nvalue = 1\n");
    std::fs::write(fixture.dir.join("model.toml"), unknown).unwrap();
    let (json, status) = fixture.run(&[]);
    assert_ne!(status, 0, "{json}");
    assert!(json.contains("unknown table unmodelled_inputs"), "{json}");
}

#[test]
fn native_hindcast_refuses_wrong_outcome_support_units_and_duplicate_members() {
    let fixture = Fixture::new(MODEL);
    let frozen = payload(&fixture.freeze());
    let pin = string(&frozen, "frozen_set_digest");
    let duplicate = OUTCOMES.find("[[outcome]]").unwrap();
    for outcome in [
        OUTCOMES.replace("physical_end_ns = 12", "physical_end_ns = 14"),
        OUTCOMES.replace("dimensionless_residual", "dimensionless_log_ratio"),
        OUTCOMES.replace("origin_id = \"early\"", "origin_id = \"unregistered\""),
        OUTCOMES.replace("available_ns = 13", "available_ns = 11"),
        format!("{OUTCOMES}\n{}", &OUTCOMES[duplicate..]),
    ] {
        std::fs::write(fixture.dir.join("outcomes.toml"), outcome).unwrap();
        let (json, status) = fixture.run(&["--outcomes", "outcomes.toml", "--against-digest", pin]);
        assert_ne!(status, 0, "{json}");
        assert!(!json.contains("\"status\":\"scored\""), "{json}");
    }
}

#[test]
fn native_hindcast_robot_docs_expose_the_real_schema_and_read_only_verb() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new(env!("CARGO_BIN_EXE_fmine"))
        .args(["robot-docs", "--workspace"])
        .arg(root)
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("fmine.recon-hindcast.v1"));
    assert!(text.contains(
        "\"path\":\"recon hindcast\",\"subsystem\":\"Touchstone\",\"mutates_authority\":false"
    ));
}
