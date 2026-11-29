//! Synthetic native-binary controls for `BD-161`. No site or historical issuance claim.

#![cfg(test)]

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

fn string<'a>(text: &'a str, key: &str) -> &'a str {
    text.split_once(&format!("\"{key}\":\""))
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap()
}

fn number(text: &str, key: &str) -> f64 {
    text.split_once(&format!("\"{key}\":"))
        .unwrap()
        .1
        .split([',', '}'])
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn forecast<'a>(text: &'a str, id: &str) -> &'a str {
    text.split_once(&format!("\"origin_id\":\"{id}\""))
        .unwrap()
        .1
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
    let early = forecast(&result, "early");
    let later = forecast(&result, "later");
    // Independent conjugate answers: precision 1 + n, mean sum(y)/(1+n).
    close(number(early, "mean"), 1.0);
    close(number(later, "mean"), 2.0);
    close(number(early, "parameter_variance"), 0.5);
    close(number(later, "parameter_variance"), 1.0 / 3.0);
    close(number(early, "standard_deviation"), 1.5_f64.sqrt());
    close(number(later, "standard_deviation"), (4.0_f64 / 3.0).sqrt());
    close(number(early, "observation_variance"), 1.0);
    assert!(early.contains("\"withheld_observations\":1"), "{result}");
    assert!(later.contains("\"withheld_observations\":0"), "{result}");
    assert!(result.contains("\"paired_outcomes\":0,\"unresolved\":2"));
    assert!(result.contains("\"uncalibrated\":true,\"issued\":false"));
    assert!(result.contains(&fmine_core::hash::sha256(MODEL.as_bytes()).to_hex()));
    assert_eq!(
        result,
        fixture.freeze(),
        "same input must reproduce the complete envelope"
    );
}

#[test]
fn native_hindcast_future_and_delayed_values_cannot_change_the_early_forecast() {
    let fixture = Fixture::new(MODEL);
    let before = fixture.freeze();
    std::fs::write(
        fixture.dir.join("model.toml"),
        MODEL.replace("value = \"4\"", "value = \"40\""),
    )
    .unwrap();
    let after = fixture.freeze();
    assert_eq!(
        string(forecast(&before, "early"), "forecast_digest"),
        string(forecast(&after, "early"), "forecast_digest")
    );
    assert_ne!(
        string(forecast(&before, "later"), "forecast_digest"),
        string(forecast(&after, "later"), "forecast_digest")
    );
    assert_ne!(string(&before, "sha256"), string(&after, "sha256"));
    close(number(forecast(&after, "early"), "mean"), 1.0);

    let start = MODEL
        .find("[[observation]]\nid = \"delayed-assay\"")
        .unwrap();
    let end = start + MODEL[start..].find("[[origin]]").unwrap();
    let purged = format!("{}{}", &MODEL[..start], &MODEL[end..]);
    std::fs::write(fixture.dir.join("model.toml"), purged).unwrap();
    let purged = fixture.freeze();
    assert_eq!(
        string(forecast(&before, "early"), "forecast_digest"),
        string(forecast(&purged, "early"), "forecast_digest")
    );
    close(number(forecast(&purged, "later"), "mean"), 1.0);
}

#[test]
fn native_hindcast_scores_the_pinned_population_and_keeps_missing_outcomes() {
    let fixture = Fixture::new(MODEL);
    let before = fixture.freeze();
    let pin = string(&before, "frozen_set_digest");
    let (json, status) = fixture.run(&["--outcomes", "outcomes.toml", "--against-digest", pin]);
    assert_eq!(status, 0, "{json}");
    assert_eq!(string(&json, "frozen_set_digest"), pin);
    assert!(json.contains("\"paired_outcomes\":1,\"unresolved\":1"));
    assert!(forecast(&json, "later").contains("\"outcome\":{\"status\":\"unresolved\"}"));
    // At y = mean, CRPS = sigma (sqrt(2)-1)/sqrt(pi), NLL = log(2*pi*sigma^2)/2.
    let expected = 1.5_f64.sqrt() * (2.0_f64.sqrt() - 1.0) / std::f64::consts::PI.sqrt();
    close(number(&json, "crps"), expected);
    close(
        number(&json, "negative_log_density"),
        (3.0 * std::f64::consts::PI).ln() / 2.0,
    );
    assert!(json.contains("\"learned_covered\":1,\"prior_covered\":1"));
    assert!(json.contains("\"skill_claim\":false"));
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
    assert!(markdown.contains("following-sampler-audit") || markdown.contains("| later |"));
    assert!(markdown.contains("unresolved"));
}

#[test]
fn native_hindcast_checks_the_pin_before_opening_the_outcome_file() {
    let fixture = Fixture::new(MODEL);
    let before = fixture.freeze();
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
    let frozen = fixture.freeze();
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
