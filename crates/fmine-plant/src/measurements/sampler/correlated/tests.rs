//! SYNTHETIC independent two-pair GLS answers, source identity and refusal controls.
//! Determinism: DeterministicPerIsa

use super::*;
use fmine_core::hash::sha256;

const TEXT: &str = include_str!("../../../../../../tests/plant/sampler_audit.toml");

fn source(text: &str) -> SourceAnchor {
    SourceAnchor::new(
        "synthetic/sampler.toml",
        sha256(text.as_bytes()).0,
        "complete worksheet",
    )
}
fn run(text: &str) -> SamplerAuditReceipt {
    evaluate(text, &source(text)).expect("source admission")
}
fn changed(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "mutation must target real input");
    text.replacen(from, to, 1)
}
fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 2e-10 * expected.abs().max(1e-10),
        "{actual} != {expected}"
    );
}
fn q(n: i128, d: i128) -> ExactQty {
    ExactQty::new(n, d).expect("literal rational")
}

#[test]
fn full_reference_and_cross_lot_covariance_match_independent_gls_answer() {
    let receipt = run(TEXT);
    assert!(receipt.refusal().is_none());
    let s = receipt.diagnostics().expect("diagnostics");
    // The raw 4x4 covariance yields C = 10^-6 [[9/2, 7/2], [7/2, 11]].
    // Analytic GLS weights are (15/17, 2/17), variance det(C)/(C00+C11-2C01).
    close(s.differential_bias.value(), 9.0 / 4250.0);
    close(s.conditional_variance.value(), 149.0 / 34_000_000.0);
    close(
        s.conditional_standard_error.value(),
        (149.0_f64 / 34_000_000.0).sqrt(),
    );
    close(s.chi_square.value(), 2.0 / 17.0);
    assert_eq!(s.degrees_of_freedom, 1);
    for (actual, expected) in s
        .difference_covariance
        .iter()
        .zip([4.5e-6, 3.5e-6, 3.5e-6, 11e-6])
    {
        close(actual.value(), expected);
    }
    assert_eq!(s.descriptive_mean, q(1, 400));
    assert_eq!(s.descriptive_sample_variance, q(1, 2_000_000));
    assert_eq!(s.pairs[0].exact_difference, q(1, 500));
    assert_eq!(s.pairs[1].exact_difference, q(3, 1000));
    close(s.pairs[0].residual.value(), -1.0 / 8500.0);
    close(s.pairs[1].residual.value(), 3.0 / 3400.0);
    let claim = receipt.claim().expect("admitted conditional claim");
    assert_eq!(claim.evidence, fmine_evidence::EvidenceClass::Assumed);
    assert_eq!(claim.state, fmine_evidence::KnowledgeState::Estimated);
    assert_eq!(claim.parents, vec![receipt.input().claim_id]);
    assert_eq!(claim.confidentiality().to_string(), "Internal");
    assert_eq!(receipt.digest(), run(TEXT).digest());
    assert!(receipt.to_markdown().contains("Conditional standard error"));
}

#[test]
fn shared_reference_uncertainty_changes_bias_and_does_not_average_away() {
    let text = changed(TEXT, "fraction2 = \"0.000003\"", "fraction2 = \"0\"");
    let unshared = run(&text);
    let shared = run(TEXT);
    let u = unshared.diagnostics().expect("unshared");
    let s = shared.diagnostics().expect("shared");
    // Removing only Cov(reference_a, reference_b) gives C01 = 0.5e-6.
    close(u.differential_bias.value(), 33.0 / 14_500.0);
    close(u.conditional_variance.value(), 197.0 / 58_000_000.0);
    assert!(s.conditional_variance.value() > u.conditional_variance.value());
    assert_ne!(shared.digest(), unshared.digest());
}

#[test]
fn valid_correlated_gls_weights_can_put_the_offset_outside_the_observed_range() {
    let mut text = TEXT.to_owned();
    for (left, right, before, after) in [
        ("lot-a/sampler", "lot-a/sampler", "0.000001", "0.0000005"),
        ("lot-a/sampler", "lot-a/reference", "0.00000025", "0"),
        ("lot-a/sampler", "lot-b/sampler", "0.0000005", "0.00000075"),
        (
            "lot-a/reference",
            "lot-a/reference",
            "0.000004",
            "0.0000005",
        ),
        (
            "lot-a/reference",
            "lot-b/reference",
            "0.000003",
            "0.00000075",
        ),
        ("lot-b/sampler", "lot-b/sampler", "0.000004", "0.000002"),
        ("lot-b/sampler", "lot-b/reference", "0.000001", "0"),
        ("lot-b/reference", "lot-b/reference", "0.000009", "0.000002"),
    ] {
        text = changed(
            &text,
            &format!("left = \"{left}\"\nright = \"{right}\"\nfraction2 = \"{before}\""),
            &format!("left = \"{left}\"\nright = \"{right}\"\nfraction2 = \"{after}\""),
        );
    }
    let receipt = run(&text);
    assert!(receipt.refusal().is_none());
    let s = receipt.diagnostics().expect("correlated fit");
    // C=10^-6 [[1, 1.5], [1.5, 4]], weights=(1.25,-0.25). Both
    // underlying same-role 2x2 raw covariance blocks have determinant 7/16.
    close(s.differential_bias.value(), 7.0 / 4000.0);
    close(s.conditional_variance.value(), 7.0 / 8_000_000.0);
    close(s.chi_square.value(), 0.5);
    assert!(s.differential_bias.value() < s.pairs[0].exact_difference.to_f64());
}

#[test]
fn a_signed_constant_offset_is_detected_without_changing_the_original_assays() {
    for (a, b, offset) in [("0.030", "0.040", 0.02), ("0.005", "0.015", -0.005)] {
        let text = changed(
            &changed(
                TEXT,
                "sampler_value = \"0.012\"",
                &format!("sampler_value = \"{a}\""),
            ),
            "sampler_value = \"0.023\"",
            &format!("sampler_value = \"{b}\""),
        );
        let receipt = run(&text);
        let s = receipt.diagnostics().expect("diagnostics");
        close(s.differential_bias.value(), offset);
        assert!(s.chi_square.value() < 1e-20);
        assert!(receipt.refusal().is_none());
        assert_eq!(s.descriptive_sample_variance, ZERO);
        assert_eq!(
            receipt.input().value.pairs[0].sampler,
            ExactQty::from_decimal_str(a).expect("literal")
        );
        assert!(receipt.to_json().contains(&quoted(&text)));
        if offset > 0.0 {
            assert!(s.conditional_normal_95_interval[0].value() > 0.0);
        } else {
            assert!(s.conditional_normal_95_interval[1].value() < 0.0);
        }
    }
}

#[test]
fn statistical_failure_retains_every_pair_without_an_admitted_bias_claim() {
    let text = changed(
        TEXT,
        "global_chi_square_limit = \"10\"",
        "global_chi_square_limit = \"0.01\"",
    );
    let receipt = run(&text);
    assert_eq!(
        receipt.refusal().expect("model misfit").code,
        "FMINE-REF-201"
    );
    assert!(receipt.claim().is_none());
    let s = receipt
        .diagnostics()
        .expect("failed-model diagnostics retained");
    close(s.chi_square.value(), 2.0 / 17.0);
    assert_eq!(s.pairs.len(), 2);
    assert!(receipt.to_json().contains("\"admitted_claim\":null"));
    assert!(receipt.to_markdown().contains("Refused FMINE-REF-201"));
}

#[test]
fn singular_or_indefinite_raw_covariance_refuses_even_when_differences_could_fit() {
    let cases = [
        changed(TEXT, "fraction2 = \"0.000009\"", "fraction2 = \"0\""),
        // Excess negative within-pair covariance makes difference variance positive,
        // but the underlying raw measurement covariance is indefinite.
        changed(
            TEXT,
            "fraction2 = \"0.00000025\"",
            "fraction2 = \"-0.00001\"",
        ),
    ];
    for text in cases {
        let receipt = run(&text);
        assert_eq!(
            receipt.refusal().expect("bad covariance").code,
            "FMINE-REF-207"
        );
        assert!(receipt.claim().is_none());
        assert!(receipt.diagnostics().is_none());
        assert!(receipt.to_json().contains(&quoted(&text)));
    }
}

#[test]
fn unrepresentable_difference_precision_refuses_instead_of_erasing_the_observation() {
    let text = changed(
        TEXT,
        "sampler_value = \"0.012\"",
        "sampler_value = \"0.01000000000000000000000000000001\"",
    );
    let receipt = run(&text);
    assert_eq!(
        receipt.refusal().expect("conversion range").code,
        "FMINE-REF-207"
    );
    assert!(receipt.diagnostics().is_none());
    assert!(receipt.claim().is_none());
    assert_ne!(
        receipt.input().value.pairs[0].sampler,
        receipt.input().value.pairs[0].reference
    );
}

#[test]
fn no_undeclared_covariance_or_reused_measurement_is_admitted() {
    let cases = [
        changed(
            TEXT,
            "[[covariance]]\nleft = \"lot-a/sampler\"\nright = \"lot-b/reference\"\nfraction2 = \"0\"",
            "",
        ),
        format!(
            "{TEXT}\n[[covariance]]\nleft = \"lot-a/sampler\"\nright = \"lot-b/reference\"\nfraction2 = \"0\"\n"
        ),
        changed(
            TEXT,
            "right = \"lot-b/reference\"",
            "right = \"unknown/reference\"",
        ),
        changed(TEXT, "id = \"lot-b\"", "id = \"lot-a\""),
        changed(TEXT, "synthetic:lot-b/sampler", "synthetic:lot-a/sampler"),
    ];
    for text in cases {
        let error = evaluate(&text, &source(&text))
            .err()
            .expect("invalid declarations");
        assert_eq!(error.code, "FMINE-REF-506", "{error:?}");
    }
}

#[test]
fn physical_support_units_and_reference_identity_cannot_be_assumed() {
    for (from, to, code) in [
        (
            "same_physical_lot_pairs = \"true\"",
            "same_physical_lot_pairs = \"false\"",
            "FMINE-REF-201",
        ),
        (
            "known_gaussian_error_covariance = \"true\"",
            "known_gaussian_error_covariance = \"false\"",
            "FMINE-REF-201",
        ),
        (
            "assay_unit = \"mass_fraction\"",
            "assay_unit = \"percent\"",
            "FMINE-REF-107",
        ),
        (
            "reference = \"matched-reference-protocol\"",
            "reference = \"cross-stream-sampler\"",
            "FMINE-REF-104",
        ),
        (
            "sampler_value = \"0.012\"",
            "sampler_value = \"-0.012\"",
            "FMINE-REF-109",
        ),
        (
            "sampler_value = \"0.012\"",
            "sampler_value = \"1.012\"",
            "FMINE-REF-109",
        ),
        ("end_ns = \"10\"", "end_ns = \"-1\"", "FMINE-REF-506"),
    ] {
        let text = changed(TEXT, from, to);
        assert_eq!(
            evaluate(&text, &source(&text)).err().expect("refusal").code,
            code
        );
    }
}

#[test]
fn submitted_bytes_and_metadata_bind_identity_while_pair_order_preserves_the_math() {
    let original = run(TEXT);
    let mut source_mismatch = source(TEXT);
    source_mismatch.artifact_sha256[0] ^= 1;
    assert_eq!(
        evaluate(TEXT, &source_mismatch)
            .err()
            .expect("source mismatch")
            .code,
        "FMINE-REF-505"
    );
    let altered = changed(
        TEXT,
        "synthetic:lot-a/reference",
        "synthetic:lot-a/reference-revision-2",
    );
    let altered = run(&altered);
    assert_eq!(original.diagnostics(), altered.diagnostics());
    assert_ne!(original.digest(), altered.digest());
    let first = TEXT.find("[[pair]]").expect("first pair");
    let second = TEXT[first + 1..].find("[[pair]]").expect("second pair") + first + 1;
    let covariance = TEXT.find("[[covariance]]").expect("covariance");
    let reordered = format!(
        "{}{}{}{}",
        &TEXT[..first],
        &TEXT[second..covariance],
        &TEXT[first..second],
        &TEXT[covariance..]
    );
    assert_eq!(original.diagnostics(), run(&reordered).diagnostics());
    assert_ne!(original.digest(), run(&reordered).digest());
}

#[test]
fn impossible_fitted_fraction_is_retained_but_never_admitted_even_with_a_loose_policy() {
    let mut text = TEXT.to_owned();
    for (left, right, before, after) in [
        ("lot-a/sampler", "lot-a/sampler", "0.000001", "0.0000005"),
        ("lot-a/sampler", "lot-a/reference", "0.00000025", "0"),
        ("lot-a/sampler", "lot-b/sampler", "0.0000005", "0.00000075"),
        (
            "lot-a/reference",
            "lot-a/reference",
            "0.000004",
            "0.0000005",
        ),
        (
            "lot-a/reference",
            "lot-b/reference",
            "0.000003",
            "0.00000075",
        ),
        ("lot-b/sampler", "lot-b/sampler", "0.000004", "0.000002"),
        ("lot-b/sampler", "lot-b/reference", "0.000001", "0"),
        ("lot-b/reference", "lot-b/reference", "0.000009", "0.000002"),
    ] {
        text = changed(
            &text,
            &format!("left = \"{left}\"\nright = \"{right}\"\nfraction2 = \"{before}\""),
            &format!("left = \"{left}\"\nright = \"{right}\"\nfraction2 = \"{after}\""),
        );
    }
    for (from, to) in [
        ("sampler_value = \"0.012\"", "sampler_value = \"0.9\""),
        ("reference_value = \"0.010\"", "reference_value = \"0.1\""),
        ("sampler_value = \"0.023\"", "sampler_value = \"0.1\""),
        ("reference_value = \"0.020\"", "reference_value = \"0.9\""),
        (
            "global_chi_square_limit = \"10\"",
            "global_chi_square_limit = \"2000000\"",
        ),
    ] {
        text = changed(&text, from, to);
    }
    let receipt = run(&text);
    assert_eq!(
        receipt.refusal().expect("physical domain").code,
        "FMINE-REF-109"
    );
    assert!(receipt.claim().is_none());
    let s = receipt.diagnostics().expect("unclamped diagnostics");
    close(s.differential_bias.value(), 1.2);
    close(s.chi_square.value(), 1_280_000.0);
}

fn independent_population(count: usize) -> String {
    let top = &TEXT[..TEXT.find("[[pair]]").expect("pair")];
    let mut text = top.to_owned();
    for i in 0..count {
        let _ = write!(
            text,
            "\n[[pair]]\nid = \"lot-{i:02}\"\nstart_ns = \"{i}\"\nend_ns = \"{}\"\nsampler_value = \"0.02\"\nreference_value = \"0.01\"\nsampler_source = \"synthetic:{i}/sampler\"\nreference_source = \"synthetic:{i}/reference\"\n",
            i + 1
        );
    }
    let keys: Vec<_> = (0..count)
        .flat_map(|i| {
            [
                format!("lot-{i:02}/sampler"),
                format!("lot-{i:02}/reference"),
            ]
        })
        .collect();
    for i in 0..keys.len() {
        for j in i..keys.len() {
            let _ = write!(
                text,
                "\n[[covariance]]\nleft = \"{}\"\nright = \"{}\"\nfraction2 = \"{}\"\n",
                keys[i],
                keys[j],
                if i == j { "0.000001" } else { "0" }
            );
        }
    }
    text
}

#[test]
fn independent_equal_precision_populations_match_closed_form_through_the_limit() {
    for n in [2, 7, MAX_PAIRS] {
        let text = independent_population(n);
        let receipt = run(&text);
        assert!(receipt.refusal().is_none(), "{:?}", receipt.refusal());
        let s = receipt.diagnostics().expect("result");
        close(s.differential_bias.value(), 0.01);
        close(s.conditional_variance.value(), 2e-6 / n as f64);
        assert_eq!(s.degrees_of_freedom, n - 1);
        assert!(s.chi_square.value() < 1e-20);
    }
    let text = independent_population(MAX_PAIRS + 1);
    assert_eq!(
        evaluate(&text, &source(&text))
            .err()
            .expect("bounded work")
            .code,
        "FMINE-REF-506"
    );
}
