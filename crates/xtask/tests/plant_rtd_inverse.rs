//! SYNTHETIC command checks with a separately derived one-tank inverse.
//! Determinism: DeterministicPerIsa

#![cfg(test)]
#![allow(clippy::expect_used)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, OutputFormat, invoke};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{Json, parse};

const TEXT: &str = include_str!("../../../tests/plant/rtd_inverse.toml");
const MEASURED_OPENING: &str = include_str!("../../../tests/plant/rtd_inverse_opening.toml");
const UNMEASURED_OPENING: &str =
    include_str!("../../../tests/plant/rtd_inverse_unmeasured_opening.toml");
const MIXED_OPENING: &str = include_str!("../../../tests/plant/rtd_inverse_mixed_opening.toml");
const CARLIN_SPIKE_INVERSE: &str =
    include_str!("../../../tests/plant/rtd_carlin_goldstrike_grade_spike_inverse.toml");
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn scratch() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "fmine-rtd-inverse-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    ));
    std::fs::create_dir_all(&path).expect("test directory");
    path
}
fn evaluate(text: &str) -> (Envelope, Json) {
    let root = scratch();
    std::fs::write(root.join("inverse.toml"), text).expect("worksheet");
    let args = ["plant", "rtd-infer", "--input", "inverse.toml", "--json"].map(str::to_owned);
    let (envelope, format) = invoke(&args, &root);
    assert_eq!(format, OutputFormat::Json);
    assert_eq!(
        invoke(&args, &root).0.to_json(),
        envelope.to_json(),
        "deterministic rerun"
    );
    let value = parse(envelope.payload_json.as_bytes()).expect("valid result JSON");
    (envelope, value)
}
fn at<'a>(value: &'a Json, path: &[&str]) -> &'a Json {
    path.iter().fold(value, |v, key| v.get(key).expect(key))
}
fn array(value: &Json) -> &[Json] {
    value.as_array().expect("array")
}
fn number(value: &Json) -> f64 {
    value.f64().expect("finite number")
}
fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 2e-9 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}
fn index(value: &Json, key: &str) -> usize {
    array(at(value, &["coordinate_order"]))
        .iter()
        .position(|row| at(row, &["key"]).as_str() == Some(key))
        .expect("coordinate")
}
fn estimate(value: &Json, key: &str) -> f64 {
    number(&array(at(value, &["result", "estimates_kg"]))[index(value, key)])
}
fn covariance(value: &Json, left: &str, right: &str) -> f64 {
    let n = array(at(value, &["coordinate_order"])).len();
    number(
        &array(at(value, &["result", "posterior_covariance_kg2"]))
            [index(value, left) * n + index(value, right)],
    )
}
fn changed(text: &str, old: &str, new: &str) -> String {
    assert!(text.contains(old), "mutation must target real bytes");
    text.replacen(old, new, 1)
}
fn refused(text: &str, code: &str) -> (Envelope, Json) {
    let (envelope, value) = evaluate(text);
    assert_ne!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(
        envelope.refusal.as_ref().expect("refusal").code,
        code,
        "{}",
        envelope.to_json()
    );
    assert_eq!(at(&value, &["submitted_worksheet"]).as_str(), Some(text));
    assert_eq!(at(&value, &["admitted_claim"]), &Json::Null);
    (envelope, value)
}

#[test]
fn command_recovers_missing_feeds_with_analytic_joint_covariance_and_no_redundancy() {
    let (envelope, value) = evaluate(TEXT);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(
        at(&value, &["schema"]).as_str(),
        Some("fmine.plant-rtd-inverse-result.v1")
    );
    assert_eq!(
        at(&value, &["source", "sha256"]).as_str(),
        Some(sha256(TEXT.as_bytes()).to_hex().as_str())
    );
    assert_eq!(at(&value, &["submitted_worksheet"]).as_str(), Some(TEXT));
    assert_eq!(at(&value, &["measured_coordinate_count"]).i64(), Some(2));
    assert_eq!(array(at(&value, &["coordinate_order"])).len(), 4);
    close(estimate(&value, "feed/0/1000000000"), 2.0);
    close(estimate(&value, "feed/1000000000/2000000000"), 4.0);
    let h = (-1.0_f64).exp();
    let k = (1.0 - h).powi(2);
    let response = array(at(&value, &["result", "response_matrix"]));
    for (actual, expected) in response.iter().zip([h, 0.0, k, h]) {
        close(number(actual), expected);
    }
    // H^-1 diag(.01,.04) H^-T: an independently reduced triangular solve.
    close(
        covariance(&value, "feed/0/1000000000", "feed/0/1000000000"),
        0.01 / h.powi(2),
    );
    close(
        covariance(&value, "feed/0/1000000000", "feed/1000000000/2000000000"),
        -0.01 * k / h.powi(3),
    );
    close(
        covariance(
            &value,
            "feed/1000000000/2000000000",
            "feed/1000000000/2000000000",
        ),
        0.01 * k.powi(2) / h.powi(4) + 0.04 / h.powi(2),
    );
    let intervals = array(at(&value, &["result", "intervals"]));
    close(number(at(&intervals[0], &["opening_outlet_kg"])), 1.0 - h);
    close(
        number(at(&intervals[1], &["opening_outlet_kg"])),
        h * (1.0 - h),
    );
    close(
        number(at(&intervals[1], &["closing_inventory_kg"])),
        4.0 - 2.0 * h - h * h,
    );
    for row in intervals {
        close(
            number(at(row, &["fitted_outlet_kg"])),
            number(at(row, &["predicted_outlet_kg"])),
        );
        close(number(at(row, &["conservation_residual_kg"])), 0.0);
    }
    assert_eq!(
        at(&value, &["result", "gross_error", "status"]).as_str(),
        Some("no_redundancy")
    );
    assert_eq!(
        at(&value, &["result", "gross_error", "chi_square"]),
        &Json::Null
    );
    assert_eq!(
        at(&value, &["admitted_claim", "evidence"]).as_str(),
        Some("Assumed")
    );
    assert_eq!(
        at(&value, &["admitted_claim", "confidentiality"]).as_str(),
        Some("Internal")
    );
    for c in array(at(&value, &["source_inputs"])) {
        assert_eq!(at(c, &["feed_kg_exact"]), &Json::Null);
        assert!(!array(at(c, &["claim", "sources"])).is_empty());
    }
    let full = parse(envelope.to_json().as_bytes()).expect("envelope");
    for (_, flag) in at(&full, &["flags"]).as_object().expect("flags") {
        assert_eq!(flag.as_bool(), Some(false));
    }
    let markdown = envelope.rendered_markdown.expect("markdown");
    assert!(markdown.contains("Unmeasured, inferred"));
    assert!(markdown.contains("this is not a passed test"));
}

#[test]
fn measured_opening_command_propagates_all_stock_flow_correlations() {
    let (envelope, value) = evaluate(MEASURED_OPENING);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(
        at(&value, &["schema"]).as_str(),
        Some("fmine.plant-rtd-inverse-result.v2")
    );
    assert_eq!(
        at(&value, &["error_model", "opening_treatment"]).as_str(),
        Some("measured")
    );
    assert_eq!(at(&value, &["measured_coordinate_count"]).i64(), Some(3));
    assert_eq!(array(at(&value, &["coordinate_order"])).len(), 5);
    close(estimate(&value, "opening/1"), 2.0);
    close(estimate(&value, "feed/0/1000000000"), 10.0);
    close(estimate(&value, "feed/1000000000/2000000000"), 4.0);

    // Independent inverse: [F0,F1] = H^-1 ([O0,O1]-G*S).
    // T propagates the entire correlated [S,O0,O1] covariance, including signed cross terms.
    let a = (-1.0_f64).exp();
    let g = 1.0 - a;
    let t = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [-g / a, 1.0 / a, 0.0],
        [-g + g.powi(3) / a.powi(2), -g.powi(2) / a.powi(2), 1.0 / a],
    ];
    let v = [[0.25, 0.02, -0.03], [0.02, 0.04, 0.01], [-0.03, 0.01, 0.09]];
    let keys = [
        "opening/1",
        "outlet/0/1000000000",
        "outlet/1000000000/2000000000",
        "feed/0/1000000000",
        "feed/1000000000/2000000000",
    ];
    for (i, left) in keys.iter().enumerate() {
        for (j, right) in keys.iter().enumerate() {
            let expected = (0..3)
                .map(|k| (0..3).map(|l| t[i][k] * v[k][l] * t[j][l]).sum::<f64>())
                .sum();
            close(covariance(&value, left, right), expected);
        }
    }
    let response = array(at(&value, &["result", "opening_response_matrix"]));
    close(number(&response[0]), g);
    close(number(&response[1]), a * g);
    assert_eq!(
        at(&value, &["result", "opening_response_matrix_columns"]).i64(),
        Some(1)
    );
    assert_eq!(
        at(&value, &["result", "gross_error", "status"]).as_str(),
        Some("no_redundancy")
    );
    let opening_coordinate = &array(at(&value, &["coordinate_order"]))[0];
    assert_eq!(
        at(opening_coordinate, &["source_claim_id"]),
        at(&value, &["opening", "id"])
    );
    assert_eq!(
        at(&value, &["source", "sha256"]).as_str(),
        Some(sha256(MEASURED_OPENING.as_bytes()).to_hex().as_str())
    );
    assert!(
        envelope
            .rendered_markdown
            .as_ref()
            .expect("markdown")
            .contains("Measured opening stocks")
    );

    let changed_covariance = changed(
        MEASURED_OPENING,
        "right = \"opening/1\"\nkg2 = \"0.25\"",
        "right = \"opening/1\"\nkg2 = \"0.5\"",
    );
    let (other_envelope, other) = evaluate(&changed_covariance);
    assert_eq!(other_envelope.exit_code, 0, "{}", other_envelope.to_json());
    close(estimate(&other, "feed/0/1000000000"), 10.0);
    assert!(covariance(&other, keys[3], keys[3]) > covariance(&value, keys[3], keys[3]));
    assert_ne!(
        at(&other, &["receipt_digest"]),
        at(&value, &["receipt_digest"])
    );
}

#[test]
fn measured_opening_requires_its_explicit_policy_and_complete_covariance() {
    let missing_pair = changed(
        MEASURED_OPENING,
        "[[covariance]]\nleft = \"opening/1\"\nright = \"outlet/0/1000000000\"\nkg2 = \"0.02\"",
        "",
    );
    refused(&missing_pair, "FMINE-REF-506");
    refused(
        &changed(
            MEASURED_OPENING,
            "opening_treatment = \"measured\"",
            "opening_treatment = \"fixed\"",
        ),
        "FMINE-REF-506",
    );
    refused(
        &changed(
            MEASURED_OPENING,
            "fixed_transport = \"true\"",
            "fixed_transport = \"false\"",
        ),
        "FMINE-REF-109",
    );
    refused(
        &changed(
            MEASURED_OPENING,
            "fmine.plant-rtd-inverse.v2",
            "fmine.plant-rtd-inverse.v1",
        ),
        "FMINE-REF-506",
    );
    refused(
        &changed(
            MEASURED_OPENING,
            "left = \"opening/1\"",
            "left = \"opening/dead\"",
        ),
        "FMINE-REF-506",
    );
    refused(
        &changed(
            MEASURED_OPENING,
            "element_kg = \"2\"",
            "element_kg = \"unmeasured\"",
        ),
        "FMINE-REF-506",
    );
    let missing_policy = changed(MEASURED_OPENING, "opening_treatment = \"measured\"", "");
    refused(&missing_policy, "FMINE-REF-506");
}

#[test]
fn mixed_opening_command_keeps_measured_and_inferred_stock_sources_distinct() {
    let (envelope, value) = evaluate(MIXED_OPENING);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(
        at(&value, &["schema"]).as_str(),
        Some("fmine.plant-rtd-inverse-result.v4")
    );
    assert_eq!(
        at(&value, &["error_model", "opening_treatment"]).as_str(),
        Some("mixed")
    );
    assert_eq!(at(&value, &["measured_coordinate_count"]).i64(), Some(4));
    assert_eq!(array(at(&value, &["coordinate_order"])).len(), 6);
    assert_eq!(
        array(at(&value, &["error_model", "covariance_kg2"])).len(),
        16
    );
    assert_eq!(
        array(at(&value, &["result", "posterior_covariance_kg2"])).len(),
        36
    );
    close(estimate(&value, "opening/1"), 2.0);
    close(estimate(&value, "opening/2"), 3.0);
    close(estimate(&value, "feed/0/1000000000"), 10.0);
    close(estimate(&value, "feed/1000000000/2000000000"), 4.0);
    let coords = array(at(&value, &["coordinate_order"]));
    let inferred = &coords[index(&value, "opening/1")];
    let measured = &coords[index(&value, "opening/2")];
    assert_eq!(at(inferred, &["source_claim_id"]), &Json::Null);
    assert_eq!(
        at(inferred, &["declaration_claim_id"]),
        at(&value, &["opening", "id"])
    );
    assert_eq!(at(inferred, &["unmeasured"]).as_bool(), Some(true));
    assert_eq!(
        at(measured, &["source_claim_id"]),
        at(&value, &["opening", "id"])
    );
    assert_eq!(at(measured, &["unmeasured"]).as_bool(), Some(false));
    assert!(
        array(at(&value, &["admitted_claim", "parents"])).contains(at(&value, &["opening", "id"]))
    );
    assert_eq!(
        at(&value, &["submitted_worksheet"]).as_str(),
        Some(MIXED_OPENING)
    );
    assert_eq!(
        at(&value, &["source", "sha256"]).as_str(),
        Some(sha256(MIXED_OPENING.as_bytes()).to_hex().as_str())
    );
    assert_eq!(
        at(&value, &["result", "gross_error", "status"]).as_str(),
        Some("no_redundancy")
    );
    let markdown = envelope.rendered_markdown.expect("markdown");
    assert!(markdown.contains("Measured and unmeasured opening stocks"));
    assert!(markdown.contains("Unmeasured, inferred"));
    assert!(markdown.contains("this is not a passed test"));
    let changed_stock = changed(MIXED_OPENING, "element_kg = \"3\"", "element_kg = \"3.1\"");
    let (other_envelope, other) = evaluate(&changed_stock);
    assert_eq!(other_envelope.exit_code, 0, "{}", other_envelope.to_json());
    assert_ne!(
        at(&value, &["receipt_digest"]),
        at(&other, &["receipt_digest"])
    );
    assert_ne!(estimate(&value, "opening/1"), estimate(&other, "opening/1"));
    assert_ne!(
        at(&value, &["opening", "id"]),
        at(&other, &["opening", "id"])
    );
}

#[test]
fn mixed_opening_requires_each_tank_and_covariance_only_for_genuine_observations() {
    for text in [
        changed(
            MIXED_OPENING,
            "opening_treatment = \"mixed\"",
            "opening_treatment = \"measured\"",
        ),
        changed(
            MIXED_OPENING,
            "fmine.plant-rtd-inverse.v4",
            "fmine.plant-rtd-inverse.v2",
        ),
        changed(
            MIXED_OPENING,
            "[[opening]]\ntank = \"1\"\nelement_kg = \"unmeasured\"",
            "",
        ),
        changed(
            MIXED_OPENING,
            "tank = \"1\"\nelement_kg = \"unmeasured\"",
            "tank = \"1\"\nelement_kg = \"unmeasured\"\ndry_kg = \"0\"",
        ),
        changed(
            MIXED_OPENING,
            "[[covariance]]\nleft = \"opening/2\"\nright = \"outlet/0/1000000000\"\nkg2 = \"-0.02\"",
            "",
        ),
        changed(
            MIXED_OPENING,
            "left = \"opening/2\"",
            "left = \"opening/1\"",
        ),
        changed(
            MIXED_OPENING,
            "tank = \"dead\"\ndry_kg = \"0\"\nwater_kg = \"0\"\nelement_kg = \"0\"",
            "tank = \"dead\"\nelement_kg = \"unmeasured\"",
        ),
    ] {
        refused(&text, "FMINE-REF-506");
    }
    refused(
        &changed(
            MIXED_OPENING,
            "fixed_transport = \"true\"",
            "fixed_transport = \"false\"",
        ),
        "FMINE-REF-109",
    );
    refused(
        &changed(
            MIXED_OPENING,
            "element_kg = \"unmeasured\"",
            "element_kg = \"0\"\ndry_kg = \"0\"\nwater_kg = \"0\"",
        ),
        "FMINE-REF-105",
    );
    refused(
        &changed(
            MIXED_OPENING,
            "tank = \"2\"\ndry_kg = \"100\"\nwater_kg = \"100\"\nelement_kg = \"3\"",
            "tank = \"2\"\nelement_kg = \"unmeasured\"",
        ),
        "FMINE-REF-105",
    );
    let negative = changed(
        MIXED_OPENING,
        "outlet_kg = \"3.461227146943173396697046714\"",
        "outlet_kg = \"0\"",
    );
    let (_, negative) = refused(&negative, "FMINE-REF-109");
    assert!(estimate(&negative, "opening/1") < 0.0);
    assert!(at(&negative, &["receipt_digest"]).as_str().is_some());
    let (_, rank_deficient) = refused(
        &changed(
            MIXED_OPENING,
            "bypass_fraction = \"0\"",
            "bypass_fraction = \"1\"",
        ),
        "FMINE-REF-104",
    );
    assert_eq!(at(&rank_deficient, &["result"]), &Json::Null);
    assert_eq!(at(&rank_deficient, &["receipt_digest"]), &Json::Null);
}

fn measured_first_feed(value: &str) -> String {
    let mut text = changed(
        TEXT,
        "feed_kg = \"unmeasured\"",
        &format!("feed_kg = \"{value}\""),
    );
    text.push_str(concat!(
        "\n[[covariance]]\nleft = \"feed/0/1000000000\"\nright = \"feed/0/1000000000\"\nkg2 = \"0.04\"\n",
        "\n[[covariance]]\nleft = \"feed/0/1000000000\"\nright = \"outlet/0/1000000000\"\nkg2 = \"0\"\n",
        "\n[[covariance]]\nleft = \"feed/0/1000000000\"\nright = \"outlet/1000000000/2000000000\"\nkg2 = \"0\"\n",
    ));
    text
}

#[test]
fn genuine_feed_observation_creates_a_redundant_error_test_and_changes_the_posterior() {
    let (envelope, value) = evaluate(&measured_first_feed("2.2"));
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    let h = (-1.0_f64).exp();
    let k = (1.0 - h).powi(2);
    let precision = 25.0 + 100.0 * h * h;
    let f1 = (55.0 + 200.0 * h * h) / precision;
    let f2 = (2.0 + h + h * h - h * (1.0 - h) - k * f1) / h;
    close(estimate(&value, "feed/0/1000000000"), f1);
    close(estimate(&value, "feed/1000000000/2000000000"), f2);
    close(
        covariance(&value, "feed/0/1000000000", "feed/0/1000000000"),
        1.0 / precision,
    );
    close(
        covariance(&value, "feed/0/1000000000", "feed/1000000000/2000000000"),
        -k / h / precision,
    );
    let expected_chi = (f1 - 2.2).powi(2) / 0.04 + (h * (f1 - 2.0)).powi(2) / 0.01;
    close(
        number(at(&value, &["result", "gross_error", "chi_square"])),
        expected_chi,
    );
    assert_eq!(
        at(&value, &["result", "gross_error", "degrees_of_freedom"]).i64(),
        Some(1)
    );
    assert_ne!(
        at(&value, &["result", "measured_adjustments_kg"]),
        &Json::Null
    );
}

#[test]
fn cross_period_measurement_covariance_is_preserved_in_inferred_feed_uncertainty() {
    let text = changed(
        TEXT,
        "right = \"outlet/1000000000/2000000000\"\nkg2 = \"0\"",
        "right = \"outlet/1000000000/2000000000\"\nkg2 = \"0.005\"",
    );
    let (envelope, value) = evaluate(&text);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    close(estimate(&value, "feed/0/1000000000"), 2.0);
    close(estimate(&value, "feed/1000000000/2000000000"), 4.0);
    let h = (-1.0_f64).exp();
    let k = (1.0 - h).powi(2);
    close(
        covariance(&value, "feed/0/1000000000", "feed/1000000000/2000000000"),
        0.005 / h.powi(2) - 0.01 * k / h.powi(3),
    );
    close(
        covariance(
            &value,
            "feed/1000000000/2000000000",
            "feed/1000000000/2000000000",
        ),
        0.01 * k.powi(2) / h.powi(4) + 0.04 / h.powi(2) - 2.0 * k * 0.005 / h.powi(3),
    );
}

#[test]
fn gross_error_and_negative_mass_retain_rejected_diagnostics_without_admitted_claim() {
    let (envelope, gross) = refused(&measured_first_feed("5"), "FMINE-REF-101");
    assert!(number(at(&gross, &["result", "gross_error", "chi_square"])) > 10.0);
    assert!(at(&gross, &["receipt_digest"]).as_str().is_some());
    assert_eq!(array(at(&gross, &["source_inputs"])).len(), 2);
    assert!(
        envelope
            .rendered_markdown
            .expect("diagnostic markdown")
            .contains("Rejected")
    );
    let text = changed(
        TEXT,
        "outlet_kg = \"1.36787944117144232159552377\"",
        "outlet_kg = \"0.1\"",
    );
    let (_, negative) = refused(&text, "FMINE-REF-109");
    assert!(
        estimate(&negative, "feed/0/1000000000") < 0.0,
        "negative fit must remain visible, never clamped"
    );
    assert!(at(&negative, &["receipt_digest"]).as_str().is_some());
}

#[test]
fn strict_schema_requires_observations_full_covariance_and_explicit_conditional_assumptions() {
    for text in [
        changed(TEXT, "feed_kg = \"unmeasured\"\n", ""),
        changed(TEXT, "kg2 = \"0\"", "variance = \"0\""),
        changed(
            TEXT,
            "right = \"outlet/0/1000000000\"",
            "right = \"feed/0/1000000000\"",
        ),
        changed(
            TEXT,
            "\n[[covariance]]\nleft = \"outlet/0/1000000000\"\nright = \"outlet/1000000000/2000000000\"\nkg2 = \"0\"\n",
            "\n",
        ),
    ] {
        let (_, value) = refused(&text, "FMINE-REF-506");
        assert_eq!(at(&value, &["result"]), &Json::Null);
        assert_eq!(at(&value, &["receipt_digest"]), &Json::Null);
    }
    refused(
        &changed(
            TEXT,
            "mass_basis = \"kg-total/all-phases/full-physical-boundary\"",
            "mass_basis = \"wet-tonnes\"",
        ),
        "FMINE-REF-107",
    );
    let (envelope, value) = evaluate(&changed(
        TEXT,
        "fixed_transport_and_opening = \"true\"",
        "fixed_transport_and_opening = \"false\"",
    ));
    assert_ne!(envelope.exit_code, 0);
    assert_eq!(at(&value, &["admitted_claim"]), &Json::Null);
    let (envelope, value) = evaluate(&changed(TEXT, "kg2 = \"0\"", "kg2 = \"0.1\""));
    assert_ne!(envelope.exit_code, 0, "indefinite covariance must refuse");
    assert_eq!(at(&value, &["admitted_claim"]), &Json::Null);
}

#[test]
fn throughput_time_and_source_identity_are_preserved_by_the_command() {
    let (_, base) = evaluate(TEXT);
    let stretched = TEXT
        .replace("2000000000", "4000000000")
        .replace("1000000000", "2000000000");
    let (envelope, value) = evaluate(&stretched);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    close(estimate(&value, "feed/0/2000000000"), 2.0);
    close(estimate(&value, "feed/2000000000/4000000000"), 4.0);
    assert_eq!(
        at(&base, &["result", "posterior_covariance_kg2"]),
        at(&value, &["result", "posterior_covariance_kg2"])
    );
    assert_ne!(
        at(&base, &["receipt_digest"]),
        at(&value, &["receipt_digest"])
    );
    let root = scratch();
    let (docs, _) = invoke(&["robot-docs".into(), "--json".into()], &root);
    assert_eq!(docs.exit_code, 0);
    assert!(docs.payload_json.contains("plant rtd-infer"));
    assert!(docs.payload_json.contains("fmine.plant-rtd-inverse.v1"));
}

#[test]
fn unmeasured_opening_command_recovers_stock_and_feed_with_full_correlated_covariance() {
    let (envelope, value) = evaluate(UNMEASURED_OPENING);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(
        at(&value, &["schema"]).as_str(),
        Some("fmine.plant-rtd-inverse-result.v3")
    );
    assert_eq!(
        at(&value, &["error_model", "opening_treatment"]).as_str(),
        Some("unmeasured")
    );
    assert_eq!(at(&value, &["measured_coordinate_count"]).i64(), Some(3));
    close(estimate(&value, "opening/1"), 2.0);
    close(estimate(&value, "feed/1000000000/2000000000"), 4.0);
    let a = (-1.0_f64).exp();
    let g = 1.0 - a;
    let t = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [2.0 - 1.0 / a, -1.0, 1.0 / a],
        [-a / g, 1.0 / g, 0.0],
    ];
    let v = [
        [0.04, 0.01, -0.005],
        [0.01, 0.09, 0.02],
        [-0.005, 0.02, 0.16],
    ];
    let keys = [
        "feed/0/1000000000",
        "outlet/0/1000000000",
        "outlet/1000000000/2000000000",
        "feed/1000000000/2000000000",
        "opening/1",
    ];
    for (i, left) in keys.iter().enumerate() {
        for (j, right) in keys.iter().enumerate() {
            let expected: f64 = (0..3)
                .map(|k| (0..3).map(|l| t[i][k] * v[k][l] * t[j][l]).sum::<f64>())
                .sum();
            close(covariance(&value, left, right), expected);
        }
    }
    let coordinate = &array(at(&value, &["coordinate_order"]))[index(&value, "opening/1")];
    assert_eq!(at(coordinate, &["source_claim_id"]), &Json::Null);
    assert_eq!(
        at(coordinate, &["declaration_claim_id"]),
        at(&value, &["opening", "id"])
    );
    assert_eq!(at(coordinate, &["unmeasured"]).as_bool(), Some(true));
    assert_eq!(array(at(&value, &["result", "observed_kg"])).len(), 3);
    assert_eq!(
        array(at(&value, &["error_model", "covariance_kg2"])).len(),
        9
    );
    assert_eq!(
        at(&value, &["result", "gross_error", "status"]).as_str(),
        Some("no_redundancy")
    );
    assert_eq!(
        at(&value, &["source", "sha256"]).as_str(),
        Some(sha256(UNMEASURED_OPENING.as_bytes()).to_hex().as_str())
    );
    assert_eq!(
        at(&value, &["admitted_claim", "evidence"]).as_str(),
        Some("Assumed")
    );
    assert_eq!(
        at(&value, &["admitted_claim", "confidentiality"]).as_str(),
        Some("Internal")
    );
    let markdown = envelope.rendered_markdown.expect("Markdown");
    assert!(markdown.contains("## Unmeasured opening stocks"));
    assert!(markdown.contains("Unmeasured, inferred"));
    assert!(
        envelope
            .no_claim
            .expect("boundary")
            .contains("no active-stock amount")
    );
}

#[test]
fn unmeasured_opening_command_refuses_fabricated_observations_and_retains_negative_diagnostics() {
    refused(
        &format!(
            "{UNMEASURED_OPENING}\n[[opening]]\ntank = \"1\"\ndry_kg = \"10\"\nwater_kg = \"20\"\nelement_kg = \"0\"\n"
        ),
        "FMINE-REF-506",
    );
    refused(
        &changed(
            UNMEASURED_OPENING,
            "left = \"feed/0/1000000000\"",
            "left = \"opening/1\"",
        ),
        "FMINE-REF-506",
    );
    refused(
        &changed(
            UNMEASURED_OPENING,
            "opening_ns = \"0\"",
            "opening_ns = \"1\"",
        ),
        "FMINE-REF-102",
    );
    let negative = changed(
        UNMEASURED_OPENING,
        "outlet_kg = \"4.943035529371538572764190161\"",
        "outlet_kg = \"0\"",
    );
    let (_, value) = refused(&negative, "FMINE-REF-109");
    assert!(estimate(&value, "opening/1") < 0.0);
    assert!(at(&value, &["receipt_digest"]).as_str().is_some());
    assert_eq!(
        at(&value, &["schema"]).as_str(),
        Some("fmine.plant-rtd-inverse-result.v3")
    );
    // With complete bypass, outlet values carry no information about initial tank stocks.
    refused(
        &changed(
            UNMEASURED_OPENING,
            "bypass_fraction = \"0\"",
            "bypass_fraction = \"1\"",
        ),
        "FMINE-REF-104",
    );
}

#[test]
fn carlin_goldstrike_inverse_deconvolves_unmeasured_grade_spike_across_availability_upsets() {
    let (envelope, value) = evaluate(CARLIN_SPIKE_INVERSE);
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    assert_eq!(
        at(&value, &["schema"]).as_str(),
        Some("fmine.plant-rtd-inverse-result.v1")
    );
    // Recover all 6 exact unmeasured shift feeds including the 3x head-grade spike (0.486 kg)
    // and the 50% / 75% (<90% availability) upset shifts under 5% bypass and 10% dead volume.
    let expected_feeds = [
        ("feed/0/43200000000000", 0.162),
        ("feed/43200000000000/86400000000000", 0.486),
        ("feed/86400000000000/129600000000000", 0.081),
        ("feed/129600000000000/172800000000000", 0.1215),
        ("feed/172800000000000/216000000000000", 0.162),
        ("feed/216000000000000/259200000000000", 0.162),
    ];
    for (key, truth) in expected_feeds {
        close(estimate(&value, key), truth);
        // Every deconvolved feed has strictly positive posterior variance (uncertainty preserved).
        assert!(covariance(&value, key, key) > 0.0, "zero variance on {key}");
    }
    // 1. Gross sensor bias (+0.001 kg on Shift 1 with tight variance kg2 = 1e-9 -> chi2 > 12
    //    while keeping every fitted mass physically positive) trips FMINE-REF-101 rather than laundering bad data.
    let biased_chi2 = changed(
        &CARLIN_SPIKE_INVERSE.replace("kg2 = \"0.0001\"", "kg2 = \"0.000000001\""),
        "start_ns = \"0\"\nend_ns = \"43200000000000\"\nslurry_volume_m3 = \"108\"\nfeed_kg = \"unmeasured\"",
        "start_ns = \"0\"\nend_ns = \"43200000000000\"\nslurry_volume_m3 = \"108\"\nfeed_kg = \"0.163\"",
    ) + "\n[[covariance]]\nleft = \"feed/0/43200000000000\"\nright = \"feed/0/43200000000000\"\nkg2 = \"0.000000001\"\n"
        + "[[covariance]]\nleft = \"feed/0/43200000000000\"\nright = \"outlet/0/43200000000000\"\nkg2 = \"0\"\n"
        + "[[covariance]]\nleft = \"feed/0/43200000000000\"\nright = \"outlet/43200000000000/86400000000000\"\nkg2 = \"0\"\n"
        + "[[covariance]]\nleft = \"feed/0/43200000000000\"\nright = \"outlet/86400000000000/129600000000000\"\nkg2 = \"0\"\n"
        + "[[covariance]]\nleft = \"feed/0/43200000000000\"\nright = \"outlet/129600000000000/172800000000000\"\nkg2 = \"0\"\n"
        + "[[covariance]]\nleft = \"feed/0/43200000000000\"\nright = \"outlet/172800000000000/216000000000000\"\nkg2 = \"0\"\n"
        + "[[covariance]]\nleft = \"feed/0/43200000000000\"\nright = \"outlet/216000000000000/259200000000000\"\nkg2 = \"0\"\n";
    let (_, rejected_chi2) = refused(&biased_chi2, "FMINE-REF-101");
    assert!(number(at(&rejected_chi2, &["result", "gross_error", "chi_square"])) > 12.0);

    // 2. Extreme under-reporting of the Shift 2 spike (0.162 instead of 0.486 kg) drives an inferred
    //    feed negative; the solver refuses FMINE-REF-109 instead of clamping negative mass.
    let biased_neg = changed(
        CARLIN_SPIKE_INVERSE,
        "start_ns = \"43200000000000\"\nend_ns = \"86400000000000\"\nslurry_volume_m3 = \"108\"\nfeed_kg = \"unmeasured\"",
        "start_ns = \"43200000000000\"\nend_ns = \"86400000000000\"\nslurry_volume_m3 = \"108\"\nfeed_kg = \"0.162\"",
    ) + "\n[[covariance]]\nleft = \"feed/43200000000000/86400000000000\"\nright = \"feed/43200000000000/86400000000000\"\nkg2 = \"0.0001\"\n"
        + "[[covariance]]\nleft = \"feed/43200000000000/86400000000000\"\nright = \"outlet/0/43200000000000\"\nkg2 = \"0\"\n"
        + "[[covariance]]\nleft = \"feed/43200000000000/86400000000000\"\nright = \"outlet/43200000000000/86400000000000\"\nkg2 = \"0\"\n"
        + "[[covariance]]\nleft = \"feed/43200000000000/86400000000000\"\nright = \"outlet/86400000000000/129600000000000\"\nkg2 = \"0\"\n"
        + "[[covariance]]\nleft = \"feed/43200000000000/86400000000000\"\nright = \"outlet/129600000000000/172800000000000\"\nkg2 = \"0\"\n"
        + "[[covariance]]\nleft = \"feed/43200000000000/86400000000000\"\nright = \"outlet/172800000000000/216000000000000\"\nkg2 = \"0\"\n"
        + "[[covariance]]\nleft = \"feed/43200000000000/86400000000000\"\nright = \"outlet/216000000000000/259200000000000\"\nkg2 = \"0\"\n";
    let _ = refused(&biased_neg, "FMINE-REF-109");
}
