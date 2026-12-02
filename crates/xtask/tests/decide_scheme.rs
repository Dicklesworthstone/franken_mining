//! End-to-end CLI integration tests for `fmine decide scheme` (`BD-353` / `bd-dvp6`).
//!
//! Exercises the real `fmine_cli::run` pipeline on declared `fmine.scheme-exposure.v1` TOML
//! worksheets and the built-in `--public-circular-2026` (`E605–E608`, `OPEN-BULL-1`) capture.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_cli::{run, verb_catalog};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine-cli-decide-scheme-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn write(&self, name: &str, body: &str) -> PathBuf {
        let p = self.0.join(name);
        fs::write(&p, body).expect("write fixture toml");
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn run_cli(args: &[&str]) -> (u8, String) {
    let owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    let (stdout, code) = run(&owned, &workspace_root());
    (code, stdout)
}

const NO_CLAIM_PREFIX: &str = "Exact mathematical image of a declared scheme formula";

const BS_COD_02_TOML: &str = r#"
schema = "fmine.scheme-exposure.v1"
scheme_id = "synth.bs_cod_02@v1"
role_reviewed_version = "committee-review-2026-v1"

[[component]]
id = "fixed_other"
weight = "3/4"
definition_id = "scorecard.fixed_other"
expected_vintage = "FY2025"
unit = "factor"
direction = "higher_better"
adjustment_policy = "disclosed"
policy_id = "pol.fixed"
policy_locator = "synth:clause-1"
policy_sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
schedule = "fixed"
clause_id = "clause_fixed_075"
payout_factor = "1"

[[component]]
id = "aisc_step"
weight = "1/4"
definition_id = "gold.aisc.usd_per_oz"
expected_vintage = "FY2025"
unit = "USD/oz"
direction = "lower_better"
adjustment_policy = "disclosed"
policy_id = "pol.wgc"
policy_locator = "synth:clause-2"
policy_sha256 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
schedule = "step"
below_first_clause_id = "aisc_miss"
below_first_payout = "0"
floor = "0"
cap = "1"

[[tier]]
component = "aisc_step"
clause_id = "aisc_hit_1500"
threshold = "1500"
op = "at_or_better"
payout_factor = "1"

[[branch]]
component = "aisc_step"
branch_id = "wgc_rounded"
definition_id = "gold.aisc.usd_per_oz"
vintage = "FY2025"
unit = "USD/oz"
lower = "1499.5"
upper = "1500.5"
source_locator = "synth:cell-G22"
"#;

const PIECEWISE_LINEAR_TWO_BRANCH_TOML: &str = r#"
schema = "fmine.scheme-exposure.v1"
scheme_id = "synth.linear_multi_branch@v1"
role_reviewed_version = "committee-review-2026-v2"

[[component]]
id = "geo_linear"
weight = "1"
definition_id = "gold.geo.koz"
expected_vintage = "FY2025"
unit = "koz"
direction = "higher_better"
adjustment_policy = "disclosed"
policy_id = "pol.geo"
policy_locator = "synth:geo-clause"
policy_sha256 = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
schedule = "piecewise_linear"
below_first_clause_id = "geo_below_3000"
below_first_payout = "0"
above_last_clause_id = "geo_above_4000"
above_last_payout = "2"
floor = "0"
cap = "2"

[[knot]]
component = "geo_linear"
clause_id = "geo_threshold_3000"
metric_value = "3000"
payout_factor = "0"

[[knot]]
component = "geo_linear"
clause_id = "geo_target_3500"
metric_value = "3500"
payout_factor = "1"

[[knot]]
component = "geo_linear"
clause_id = "geo_stretch_4000"
metric_value = "4000"
payout_factor = "2"

[[branch]]
component = "geo_linear"
branch_id = "deck_2025"
definition_id = "gold.geo.koz"
vintage = "FY2025"
unit = "koz"
lower = "3450"
upper = "3550"
source_locator = "synth:deck2025"

[[branch]]
component = "geo_linear"
branch_id = "deck_2024"
definition_id = "gold.geo.koz"
vintage = "FY2025"
unit = "koz"
lower = "3900"
upper = "4100"
source_locator = "synth:deck2024"
"#;

#[test]
fn decide_scheme_bs_cod_02_piecewise_linear_public_circular_and_determinism() {
    let tmp = TempDir::new("e2e");
    let bs_path = tmp.write("bs_cod_02.toml", BS_COD_02_TOML);
    let lin_path = tmp.write("linear.toml", PIECEWISE_LINEAR_TWO_BRANCH_TOML);

    // 1. BS-COD-02 discrete two-point image {3/4, 1}, byte-identical reruns, INV-002 flags false.
    let (code1, out1) = run_cli(&[
        "decide",
        "scheme",
        "--input",
        bs_path.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code1, 0, "expected exit 0, got: {out1}");
    assert!(out1.contains("\"verb\":\"decide scheme\""));
    assert!(out1.contains("\"status\":\"ok\""));
    assert!(out1.contains("\"reserve_disclosure_claim\":false"));
    assert!(out1.contains("\"execution_authorized\":false"));
    assert!(out1.contains("\"geotechnical_signoff\":false"));
    assert!(out1.contains("\"regulatory_compliance_claim\":false"));
    assert!(out1.contains("\"schema\":\"fmine.scheme-exposure.v1\""));
    assert!(out1.contains("\"disposition\":\"resolved\""));
    assert!(out1.contains("\"lower\":\"3/4\",\"upper\":\"3/4\",\"is_point\":true"));
    assert!(out1.contains("\"lower\":\"1\",\"upper\":\"1\",\"is_point\":true"));
    assert!(out1.contains("\"clause_id\":\"aisc_hit_1500\""));
    assert!(out1.contains(NO_CLAIM_PREFIX));

    let (code2, out2) = run_cli(&[
        "decide",
        "scheme",
        "--input",
        bs_path.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code2, 0);
    assert_eq!(out1, out2, "reruns must be byte-identical");

    // Markdown view renders the discrete two-point set without collapsing to a midpoint.
    let (md_code, md_out) = run_cli(&[
        "decide",
        "scheme",
        "--input",
        bs_path.to_str().unwrap(),
        "--format",
        "markdown",
    ]);
    assert_eq!(md_code, 0);
    assert!(md_out.contains("# Compensation-formula exposure"));
    assert!(md_out.contains("{3/4, 1}"));
    assert!(md_out.contains(NO_CLAIM_PREFIX));

    // 2. Piecewise-linear multi-branch keeps definition branches separated and capped at 2.
    let (lin_code, lin_out) = run_cli(&[
        "decide",
        "scheme",
        "--input",
        lin_path.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(lin_code, 0, "linear scheme failed: {lin_out}");
    assert!(lin_out.contains("\"branch_id\":\"deck_2025\""));
    assert!(lin_out.contains("\"branch_id\":\"deck_2024\""));
    assert!(lin_out.contains("\"lower\":\"9/10\",\"upper\":\"11/10\""));
    assert!(lin_out.contains("\"lower\":\"9/5\",\"upper\":\"2\""));

    // 3. Built-in --public-circular-2026 emits AmbiguityWarning citing E608 and null overall image.
    let (pub_code, pub_out) = run_cli(&["decide", "scheme", "--public-circular-2026", "--json"]);
    assert_eq!(pub_code, 0, "public circular failed: {pub_out}");
    assert!(pub_out.contains("\"disposition\":\"ambiguity_warning\""));
    assert!(pub_out.contains("\"overall_union_image\":null"));
    assert!(pub_out.contains("E608"));
    assert!(pub_out.contains(NO_CLAIM_PREFIX));
}

#[test]
fn decide_scheme_negative_controls_g_helm_1_vintage_pii_and_usage() {
    let tmp = TempDir::new("neg");

    // 1. G-HELM-1 safety gate refusal (FMINE-REF-109).
    let safety_toml = BS_COD_02_TOML.replace("gold.aisc.usd_per_oz", "site.safety.trifr");
    let safety_p = tmp.write("safety.toml", &safety_toml);
    let (s_code, s_out) = run_cli(&[
        "decide",
        "scheme",
        "--input",
        safety_p.to_str().unwrap(),
        "--json",
    ]);
    assert_ne!(s_code, 0);
    assert!(s_out.contains("FMINE-REF-109"), "got: {s_out}");
    assert!(s_out.contains("G-HELM-1"), "got: {s_out}");

    // 2. Wrong metric vintage on branch -> FMINE-REF-502.
    let stale_toml = BS_COD_02_TOML.replace("\nvintage = \"FY2025\"", "\nvintage = \"FY2024\"");
    assert!(stale_toml.contains("expected_vintage = \"FY2025\""));
    let stale_p = tmp.write("stale.toml", &stale_toml);
    let (v_code, v_out) = run_cli(&[
        "decide",
        "scheme",
        "--input",
        stale_p.to_str().unwrap(),
        "--json",
    ]);
    assert_ne!(v_code, 0);
    assert!(v_out.contains("FMINE-REF-502"), "got: {v_out}");

    // 3. Personal-data field (executive_name / salary) -> FMINE-REF-303.
    let pii_p = tmp.write(
        "pii.toml",
        &format!("{BS_COD_02_TOML}\nexecutive_name = \"Private Person\"\n"),
    );
    let (p_code, p_out) = run_cli(&[
        "decide",
        "scheme",
        "--input",
        pii_p.to_str().unwrap(),
        "--json",
    ]);
    assert_ne!(p_code, 0);
    assert!(p_out.contains("FMINE-REF-303"), "got: {p_out}");
    assert!(!p_out.contains("Private Person"));

    // 4. Usage errors return exit 2 usage_error envelopes.
    let ok_p = tmp.write("ok.toml", BS_COD_02_TOML);
    for bad_args in [
        vec!["decide", "scheme"],
        vec!["decide", "scheme", "--input", ""],
        vec![
            "decide",
            "scheme",
            "--input",
            ok_p.to_str().unwrap(),
            "--public-circular-2026",
        ],
        vec!["decide", "scheme", "--public-circular-2026", "--bogus", "1"],
    ] {
        let (code, out) = run_cli(&bad_args);
        assert_eq!(code, 2, "expected exit 2 for {bad_args:?}, got: {out}");
        assert!(out.contains("\"status\":\"usage_error\""), "got: {out}");
    }
}

#[test]
fn robot_docs_and_verb_catalog_advertise_decide_scheme() {
    let spec = verb_catalog::lookup_verb("decide scheme").expect("decide scheme registered");
    assert_eq!(spec.subsystem, "Helm");
    assert!(!spec.mutates_authority);

    let (code, out) = run_cli(&["robot-docs", "--json"]);
    assert_eq!(code, 0);
    assert!(out.contains("decide scheme (--input <scheme.toml> | --public-circular-2026)"));
    assert!(out.contains("\"scheme_exposure\":{"));
}
