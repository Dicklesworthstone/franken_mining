//! SYNTHETIC finite-SMU coverage-to-decision integration and actual CLI parity.
//! Determinism: Exact

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, OutputFormat, invoke};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{Json, parse};

const COVERAGE: &str = include_str!("../../../tests/plant/geomet_coverage.toml");
const POLICY: &str = include_str!("../../../tests/decisions/geomet_coverage_bounds.toml");
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn inputs(coverage: &str, policy: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "fmine-coverage-bounds-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    ));
    std::fs::create_dir_all(&root).expect("synthetic fixture directory");
    std::fs::write(root.join("coverage.toml"), coverage).expect("coverage source");
    std::fs::write(root.join("policy.toml"), policy).expect("policy source");
    root
}

fn args() -> [String; 6] {
    [
        "decide",
        "coverage-bounds",
        "--coverage",
        "coverage.toml",
        "--input",
        "policy.toml",
    ]
    .map(str::to_owned)
}

fn run(coverage: &str, policy: &str) -> Envelope {
    let (result, format) = invoke(&args(), &inputs(coverage, policy));
    assert_eq!(format, OutputFormat::Json);
    result
}

fn payload(envelope: &Envelope) -> Json {
    assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
    parse(envelope.payload_json.as_bytes()).expect("valid JSON")
}

fn at<'a>(value: &'a Json, path: &[&str]) -> &'a Json {
    path.iter()
        .fold(value, |value, key| value.get(key).expect(key))
}

fn fraction(value: &Json, path: &[&str], expected: &str) {
    assert_eq!(at(value, path).as_str(), Some(expected));
}

#[test]
fn covered_smu_population_derives_the_tonne_trap_and_decisive_test() {
    let envelope = run(COVERAGE, POLICY);
    let value = payload(&envelope);
    let result = at(&value, &["card", "result", "value"]);
    fraction(result, &["untested_metal_fraction", "lower"], "3/7");
    fraction(result, &["untested_metal_fraction", "upper"], "3/7");
    fraction(result, &["recovery", "lower"], "24/35");
    fraction(result, &["recovery", "upper"], "9/10");
    fraction(result, &["stability"], "unstable");
    fraction(result, &["proceed_condition", "value"], "47/60");
    fraction(result, &["proceed_condition", "comparison"], ">=");
    fraction(result, &["stop_condition", "value"], "47/60");
    fraction(result, &["stop_condition", "comparison"], "<");
    assert_eq!(
        at(result, &["vertices"])
            .as_array()
            .expect("endpoint witnesses")
            .len(),
        8
    );
    assert_eq!(
        at(&value, &["weights_are_point_values"]).as_bool(),
        Some(true)
    );

    let coverage = at(&value, &["coverage"]);
    fraction(coverage, &["submitted_worksheet"], COVERAGE);
    fraction(
        coverage,
        &["result", "total_contained_grams", "numerator"],
        "140",
    );
    fraction(
        coverage,
        &["result", "uncovered_contained_grams", "numerator"],
        "60",
    );
    let input = at(&value, &["card", "inputs"]);
    fraction(&value, &["submitted_policy"], POLICY);
    assert!(
        at(input, &["parents"])
            .as_array()
            .expect("parents")
            .contains(at(coverage, &["admitted_claim", "id"]))
    );
    let digests: BTreeSet<_> = at(input, &["anchors"])
        .as_array()
        .expect("anchors")
        .iter()
        .map(|a| at(a, &["sha256"]).as_str().expect("digest"))
        .collect();
    let expected: BTreeSet<_> = [
        sha256(COVERAGE.as_bytes()).to_hex(),
        sha256(POLICY.as_bytes()).to_hex(),
    ]
    .into_iter()
    .collect();
    assert_eq!(digests, expected.iter().map(String::as_str).collect());
    fraction(input, &["evidence"], "assumed");
    fraction(input, &["confidentiality"], "Internal");
    assert!(
        at(input, &["value", "additivity_basis"])
            .as_str()
            .expect("basis")
            .contains("Covered-band recovery transfer assumption")
    );
    let rendered = parse(envelope.to_json().as_bytes()).expect("envelope JSON");
    for (_, flag) in at(&rendered, &["flags"]).as_object().expect("flags") {
        assert_eq!(flag.as_bool(), Some(false));
    }
    assert!(envelope.certificate.is_none());
}

#[test]
fn publication_copy_changes_provenance_but_not_coverage_bounds_or_test_conditions() {
    let (_, sample) = COVERAGE.split_once("[[sample]]").expect("sample");
    let copy = sample.replace("id = \"lab-01\"", "id = \"lab-01-copy\"");
    let copied = format!("{COVERAGE}\n[[sample]]{copy}");
    let original = payload(&run(COVERAGE, POLICY));
    let duplicate = payload(&run(&copied, POLICY));
    assert_eq!(
        at(&original, &["coverage", "result"]),
        at(&duplicate, &["coverage", "result"])
    );
    assert_eq!(
        at(&original, &["card", "result", "value"]),
        at(&duplicate, &["card", "result", "value"])
    );
    assert_ne!(
        at(&original, &["coverage_source", "sha256"]),
        at(&duplicate, &["coverage_source", "sha256"])
    );
    assert_ne!(
        at(&original, &["card_sha256"]),
        at(&duplicate, &["card_sha256"])
    );
}

#[test]
fn empty_testwork_leaves_all_ore_untested_without_an_invented_test_interval() {
    let (population, _) = COVERAGE.split_once("[[sample]]").expect("sample");
    let value = payload(&run(population, POLICY));
    assert_eq!(
        at(&value, &["coverage", "result", "tested_recovery"]),
        &Json::Null
    );
    assert_eq!(
        at(&value, &["tested_stratum_has_metal"]).as_bool(),
        Some(false)
    );
    fraction(
        &value,
        &["tested_recovery_basis"],
        "inactive_physical_range_no_testwork",
    );
    assert!(
        at(&value, &["card", "inputs", "value", "additivity_basis"])
            .as_str()
            .expect("basis")
            .contains("inactive physical placeholder")
    );
    let result = at(&value, &["card", "result", "value"]);
    fraction(result, &["untested_metal_fraction", "lower"], "1/1");
    fraction(result, &["recovery", "lower"], "2/5");
    fraction(result, &["recovery", "upper"], "9/10");
    fraction(result, &["proceed_condition", "value"], "17/20");
}

#[test]
fn complete_coverage_has_zero_untested_weight_and_stable_proceed() {
    let (_, sample) = COVERAGE.split_once("[[sample]]").expect("sample");
    let second = sample
        .replace("lab-01", "lab-02")
        .replace("physical-core-01", "physical-core-02")
        .replace("primary = \"1\"", "primary = \"3\"");
    let value = payload(&run(&format!("{COVERAGE}\n[[sample]]{second}"), POLICY));
    let result = at(&value, &["card", "result", "value"]);
    fraction(result, &["untested_metal_fraction", "lower"], "0/1");
    fraction(result, &["recovery", "lower"], "9/10");
    fraction(result, &["stability"], "stable_proceed");
}

#[test]
fn tonnes_change_metal_weights_without_changing_count_percentile_membership() {
    let changed = COVERAGE
        .replace("dry_tonnes = \"80\"", "dry_tonnes = \"1\"")
        .replace("dry_tonnes = \"20\"", "dry_tonnes = \"9\"");
    let value = payload(&run(&changed, POLICY));
    fraction(
        &value,
        &[
            "card",
            "result",
            "value",
            "untested_metal_fraction",
            "lower",
        ],
        "27/28",
    );
    assert_eq!(
        at(&value, &["coverage", "result", "covered_smus"]).u64(),
        Some(1)
    );
    assert_eq!(
        at(&value, &["coverage", "result", "uncovered_smus"]).u64(),
        Some(1)
    );
    let original = payload(&run(COVERAGE, POLICY));
    let bands = |v: &Json| {
        at(v, &["coverage", "result", "bands"])
            .as_array()
            .expect("bands")
            .to_vec()
    };
    for (a, b) in bands(&original).iter().zip(bands(&value).iter()) {
        for field in [
            "target_percentiles",
            "lower",
            "upper",
            "smu_ids",
            "sample_origins",
            "covered",
        ] {
            assert_eq!(a.get(field), b.get(field));
        }
    }
}

#[test]
fn wrong_population_route_metal_interactions_and_undefined_metal_weights_refuse() {
    for (policy, code) in [
        (
            POLICY.replace("coverage_revision = \"v1\"", "coverage_revision = \"v2\""),
            "FMINE-REF-105",
        ),
        (
            POLICY.replace("metal = \"Au\"", "metal = \"Cu\""),
            "FMINE-REF-105",
        ),
        (
            POLICY.replace(
                "route = \"synthetic-roast-and-leach\"",
                "route = \"different-route\"",
            ),
            "FMINE-REF-105",
        ),
        (
            format!("{POLICY}\n[[interaction]]\nkind = \"preg-robbing\"\n"),
            "FMINE-REF-103",
        ),
        (
            POLICY.replace("untested_lower = \"0.4\"", "untested_lower = \"1.1\""),
            "FMINE-REF-109",
        ),
        (
            format!("{POLICY}\n[[weights]]\nlower = \"0\"\nupper = \"0\"\n"),
            "FMINE-REF-506",
        ),
    ] {
        let refused = run(COVERAGE, &policy);
        assert_eq!(refused.refusal.expect("refusal").code, code);
    }
    let empty = COVERAGE
        .replace("grade_g_per_t = \"1\"", "grade_g_per_t = \"0\"")
        .replace("grade_g_per_t = \"3\"", "grade_g_per_t = \"0\"");
    assert_eq!(
        run(&empty, POLICY)
            .refusal
            .expect("undefined metal weight")
            .code,
        "FMINE-REF-109"
    );
    let no_uu = POLICY.split_once("[[uu]]").expect("UU").0;
    assert_eq!(
        run(COVERAGE, no_uu).refusal.expect("missing UU").code,
        "FMINE-REF-204"
    );
}

#[test]
fn actual_binary_matches_library_json_and_markdown() {
    let root = inputs(COVERAGE, POLICY);
    let expected = invoke(&args(), &root).0;
    assert_eq!(expected.exit_code, 0, "{}", expected.to_json());
    let executable = std::env::current_exe().expect("test executable");
    let binary = std::env::var_os("FMINE_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            executable
                .ancestors()
                .find(|p| p.file_name().is_some_and(|n| n == "deps" || n == "build"))
                .and_then(Path::parent)
                .expect("Cargo profile")
                .join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
        });
    for (format, rendered) in [
        ("json", expected.to_json()),
        (
            "markdown",
            expected.rendered_markdown.clone().expect("Markdown"),
        ),
    ] {
        let output = Command::new(&binary)
            .args(args())
            .args(["--format", format, "--workspace"])
            .arg(&root)
            .output()
            .expect("real CLI");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).expect("UTF-8"),
            format!("{rendered}\n")
        );
    }
}
