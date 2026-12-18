//! End-to-end integration tests for the 11 read-only domain CLI slices linking the 14 previously
//! unlinked domain crates (`bd-9vsu` / `NB-12`):
//! `fmine-geotech`, `fmine-tailings`, `fmine-workforce`, `fmine-ops`, `fmine-blast`, `fmine-plan`,
//! `fmine-materials`, `fmine-geostat`, `fmine-belief`, `fmine-estimate`, `fmine-infer`,
//! `fmine-prospect`, `fmine-view` (+ `fmine-geom`), and `fmine-fa-bridge`.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn fmine_bin() -> PathBuf {
    if let Ok(path) = std::env::var("CARGO_BIN_EXE_fmine") {
        let p = PathBuf::from(path);
        if p.exists() {
            return p;
        }
    }
    let bin_name = if cfg!(windows) { "fmine.exe" } else { "fmine" };
    let exe = std::env::current_exe().expect("current test exe");
    exe.ancestors()
        .skip(1)
        .take(6)
        .map(|dir| dir.join(bin_name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| {
            unreachable!(
                "sibling {bin_name} binary not found in ancestors of {}; build `-p fmine-cli --bin fmine` first",
                exe.display()
            )
        })
}

struct TempWorksheet {
    path: PathBuf,
}

impl TempWorksheet {
    fn new(name: &str, body: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine_domain_slices_e2e_{}_{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join(name);
        std::fs::write(&path, body).expect("write worksheet");
        Self { path }
    }
}

impl Drop for TempWorksheet {
    fn drop(&mut self) {
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
    }
}

fn run_fmine(args: &[&str]) -> (i32, String, String) {
    let root = workspace_root();
    let out = Command::new(fmine_bin())
        .arg("--workspace")
        .arg(&root)
        .arg("--json")
        .args(args)
        .output()
        .expect("spawn fmine");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn workforce_joint_risk_and_relief_use_the_frozen_shift_set() {
    let plan = "repro/muster/plan.toml";
    let availability = "repro/muster/availability.toml";
    let run = |p: &str, a: &str| run_fmine(&["workforce", "roster", "--risk", p, "--input", a]);
    let (exit, out, err) = run(plan, availability);
    assert_eq!(exit, 0, "{out} {err}");
    assert_eq!(out, run(plan, availability).1);
    assert_inv002_all_false(&out, "aggregate roster");
    let compact = out.replace(' ', "");
    for result in [
        r#""schema":"fmine.crew-risk.v1""#,
        r#""eligible_shifts":2,"weights":[6,2,1,1],"total_weight":10,"any_short_weight":4"#,
        r#""calibrated":false,"probability":null,"probability_refusal":"FMINE-REF-205""#,
        r#""short_weight":4,"isolated_short_weight":[1,2],"relief_weight":[2,3],"missing_by_scenario":[0,1,1,2]"#,
        r#""excluded_by_hours":1,"no_valid_role":1,"worst_missing":1,"bottleneck":[2]"#,
        r#""short_weight":3,"isolated_short_weight":[0,3],"relief_weight":[0,3],"missing_by_scenario":[0,1,0,1]"#,
    ] {
        assert!(compact.contains(result), "missing {result} in {out}");
    }
    let a = std::fs::read_to_string(workspace_root().join(availability)).unwrap();
    let p = std::fs::read_to_string(workspace_root().join(plan)).unwrap();
    for body in [&a, &p] {
        assert!(out.contains(&fmine_core::hash::sha256(body.as_bytes()).to_hex()));
    }
    let changed = TempWorksheet::new("changed.toml", &p.replace("1,1", "1,2"));
    let (exit, msg, _) = run(changed.path.to_str().unwrap(), availability);
    assert_ne!(exit, 0);
    assert!(msg.contains("FMINE-REF-105"));
    for (case, code) in [
        (a.replace("observed_at = 940", "observed_at = 939"), "202"),
        (a.replace("as_of = 1000", "as_of = 1100"), "206"),
        (a.replace("start = 1920", "start = 2000"), "202"),
        (a.replace("synthetic", "unreviewed"), "301"),
        (
            format!("{a}\n[[seat]]\nseat_token = \"DO_NOT_ECHO\"\n"),
            "301",
        ),
        (format!("{a}\nperson = \"DO_NOT_ECHO\"\n"), "301"),
        (a.replace("6,2,1,1", "DO_NOT_ECHO"), "105"),
    ] {
        let input = TempWorksheet::new("case.toml", &case);
        let (exit, msg, err) = run(plan, input.path.to_str().unwrap());
        assert_ne!(exit, 0);
        assert!(msg.contains(&format!("FMINE-REF-{code}")), "{msg} {err}");
        assert!(!msg.contains("DO_NOT_ECHO") && !err.contains("DO_NOT_ECHO"));
        assert!(!msg.contains("any_short_weight"));
    }
}

fn assert_inv002_all_false(stdout: &str, label: &str) {
    for flag in [
        "\"reserve_disclosure_claim\":false",
        "\"execution_authorized\":false",
        "\"geotechnical_signoff\":false",
        "\"regulatory_compliance_claim\":false",
    ] {
        assert!(
            stdout.contains(flag),
            "{label}: missing INV-002 pinned flag {flag} in:\n{stdout}"
        );
    }
    assert!(
        !stdout.contains("\"reserve_disclosure_claim\":true")
            && !stdout.contains("\"execution_authorized\":true")
            && !stdout.contains("\"geotechnical_signoff\":true")
            && !stdout.contains("\"regulatory_compliance_claim\":true"),
        "{label}: INV-002 violation (a flag was true) in:\n{stdout}"
    );
}

#[test]
fn all_11_domain_slices_synthetic_deterministic_and_inv002() {
    let cases: &[(&[&str], &str, &[&str])] = &[
        (
            &["geotech", "tarp", "--synthetic"],
            "geotech tarp",
            &[
                "\"schema\":\"fmine.geotech-tarp.v1\"",
                "\"state\":\"not_triggered\"",
                "\"method\":\"bishop_simplified\"",
                "\"jacobian_dfos_du\":[",
            ],
        ),
        (
            &["tailings", "gistm", "--synthetic"],
            "tailings gistm",
            &[
                "\"schema\":\"fmine.tailings-gistm.v1\"",
                "\"draft_capped_cells\":1",
                "\"is_liquefaction_criterion\":false",
            ],
        ),
        (
            &["workforce", "roster", "--synthetic"],
            "workforce roster",
            &[
                "\"schema\":\"fmine.workforce-roster.v1\"",
                "\"state\":\"feasible\"",
                "\"verified_current_count\":",
            ],
        ),
        (
            &["ops", "haul", "--synthetic"],
            "ops haul",
            &[
                "\"schema\":\"fmine.ops-haul.v1\"",
                "\"calendar_oee\":",
                "\"match_factor\":",
                "\"scored_loads\":",
            ],
        ),
        (
            &["ops", "blast", "--synthetic"],
            "ops blast",
            &[
                "\"schema\":\"fmine.ops-blast.v1\"",
                "\"x50_mm\":",
                "\"p80_mm\":",
                "\"max_charge_per_delay_kg\":",
            ],
        ),
        (
            &["plan", "refractory", "--synthetic"],
            "plan refractory",
            &[
                "\"schema\":\"fmine.plan-refractory.v1\"",
                "\"recovery_fraction\":",
                "\"total_float_pox_variable_cost_usd_per_t\":",
                "\"best_stochastic_plan_id\":\"STOCH-ROBUST\"",
            ],
        ),
        (
            &["strata", "krige", "--synthetic"],
            "strata krige",
            &[
                "\"schema\":\"fmine.strata-krige.v1\"",
                "\"status\":\"estimated\"",
                "\"seal_digest\":",
                "\"card_id\":\"CARD-UCS-IS50-SYN\"",
            ],
        ),
        (
            &["strata", "estimate", "--synthetic"],
            "strata estimate",
            &[
                "\"schema\":\"fmine.strata-estimate.v1\"",
                "\"snapshot_matches\":true",
                "\"digest_matches\":true",
            ],
        ),
        (
            &["explore", "portfolio", "--synthetic"],
            "explore portfolio",
            &[
                "\"schema\":\"fmine.explore-portfolio.v1\"",
                "\"evaluation_basis\":\"public\"",
                "\"sampler\":\"hmc_nuts_poisson_gamma\"",
                "\"verdict\":\"certified\"",
                "\"submodularity_verified\":true",
                "\"detection_probability\":",
                "\"posterior_mean_hazard\":",
            ],
        ),
        (
            &["view", "export", "--synthetic"],
            "view export",
            &[
                "\"schema\":\"fmine.view-export.v1\"",
                "\"active_voxels\":8",
                "\"version\":2",
                "\"viewer_html\":{",
            ],
        ),
        (
            &["acct", "check", "--synthetic"],
            "acct check",
            &[
                "\"schema\":\"fmine.acct-check.v1\"",
                "\"a1_passed\":true",
                "\"fa_acc_04_within_limit\":true",
                "\"fmt_post_1_roundtrip_verified\":true",
                "\"basis\":\"simulated\"",
                "\"i2_accounting_identity_holds\":true",
                "\"i2_closed\":true",
            ],
        ),
    ];

    for (args, verb, needles) in cases {
        let (code1, out1, err1) = run_fmine(args);
        assert_eq!(
            code1, 0,
            "{verb} run 1 failed (exit {code1}): stdout={out1}\nstderr={err1}"
        );
        let (code2, out2, err2) = run_fmine(args);
        assert_eq!(code2, 0, "{verb} run 2 failed: stderr={err2}");
        assert_eq!(out1, out2, "{verb} must be byte-identical across reruns");
        assert!(
            out1.contains(&format!("\"verb\":\"{verb}\"")),
            "{verb}: wrong verb field in {out1}"
        );
        assert!(
            out1.contains("\"status\":\"ok\""),
            "{verb}: expected ok status in {out1}"
        );
        assert!(
            out1.contains("\"no_claim\":"),
            "{verb}: missing no_claim line in {out1}"
        );
        assert_inv002_all_false(&out1, verb);
        if matches!(*verb, "ops blast" | "tailings gistm") {
            let json = fmine_io::omf::json::parse(out1.as_bytes()).expect("valid JSON");
            let payload = json.get("payload").expect("domain payload");
            let flags = json.get("flags").unwrap().as_object().unwrap();
            assert_eq!(flags.len(), 4);
            for (name, flag) in flags {
                assert_eq!(flag.as_bool(), Some(false), "{verb}.{name}");
                assert_eq!(payload.get(name), Some(flag), "{verb}.{name}");
            }
        }
        for needle in *needles {
            assert!(
                out1.contains(needle),
                "{verb}: missing expected token {needle} in:\n{out1}"
            );
        }
    }
}

#[test]
fn worksheet_positive_and_typed_refusal_controls() {
    // 1. Positive geotech worksheet + triggered TARP stream.
    let ws_geo = TempWorksheet::new(
        "geo.toml",
        r#"
schema = "fmine.geotech-tarp.v1"
domain_id = "TEST-WALL-W1"

[[stream]]
stream_id = "RADAR-W1"
max_staleness_seconds = 3600
level1_threshold = "2.0"
level2_threshold = "5.0"
level3_threshold = "10.0"
reading_state = "observed"
value = "6.2"
age_seconds = 600
"#,
    );
    let (code, out, err) =
        run_fmine(&["geotech", "tarp", "--input", ws_geo.path.to_str().unwrap()]);
    assert_eq!(code, 0, "geo worksheet failed: {out} {err}");
    assert!(out.contains("\"mode\":\"worksheet\""));
    assert!(out.contains("\"state\":\"triggered\""));
    assert!(out.contains("\"level\":\"level_2\""));
    assert_inv002_all_false(&out, "geotech worksheet");

    // 2. Negative control: plan refractory MUST refuse weight_percent sulfur (FMINE-REF-105).
    let ws_pv_bad = TempWorksheet::new(
        "pv_bad.toml",
        r#"
schema = "fmine.plan-refractory.v1"
block_id = "BLK-1"
grade_opt = "0.14"
arsenic_ppm = "350"
parcel_id = "PV-BAD"
total_sulfur_value = "9.04"
sulfur_basis = "weight_percent"
power_price_usd_per_kwh = "0.07912"
ore_mining_cost_usd_per_t = "3.20"
waste_mining_cost_usd_per_t = "3.68"
ore_tsf_sustaining_usd_per_t = "5.96"
waste_tsf_sustaining_usd_per_t = "2.25"
"#,
    );
    let (code, out, _) = run_fmine(&[
        "plan",
        "refractory",
        "--input",
        ws_pv_bad.path.to_str().unwrap(),
    ]);
    assert_ne!(code, 0, "weight_percent sulfur must be refused");
    assert!(
        out.contains("FMINE-REF-105"),
        "expected FMINE-REF-105 in {out}"
    );

    // 3. Negative control: ops haul MUST refuse loading_time OEE basis (FMINE-REF-105).
    let ws_haul_bad = TempWorksheet::new(
        "haul_bad.toml",
        r#"
schema = "fmine.ops-haul.v1"
fleet_id = "F-BAD"
oee_basis = "loading_time"
calendar_hours = "720"
available_hours = "600"
utilized_hours = "500"
productive_hours = "450"
performance_rate_factor = "0.9"
quality_factor = "0.98"
num_trucks = 6
num_loaders = 1
mean_load_min = "2.5"
load_cv = "0.25"
mean_travel_min = "20.0"
travel_cv = "0.25"
payload_tonnes = "220"
shift_duration_min = "600"
warmup_min = "60"
num_shifts = 2
seed_root = 7
"#,
    );
    let (code, out, _) = run_fmine(&["ops", "haul", "--input", ws_haul_bad.path.to_str().unwrap()]);
    assert_ne!(code, 0, "loading_time OEE must be refused");
    assert!(
        out.contains("FMINE-REF-105"),
        "expected FMINE-REF-105 in {out}"
    );

    // 4. Negative control: strata estimate MUST refuse assay arriving after availability_cutoff_ns (INV-016 / FMINE-REF-108).
    let ws_est_bad = TempWorksheet::new(
        "est_bad.toml",
        r#"
schema = "fmine.strata-estimate.v1"
run_id = "R-BAD"
domain_id = "D-1"
seed_root = 11
availability_cutoff_ns = 1760000001000000000
assay_availability_ns = 1760000009000000000
cutoffs_gpt_csv = "1.0,2.0"

[[block]]
realization = 0
block_id = "B1"
dry_tonnes = "1000"
grade_gpt = "2.5"
"#,
    );
    let (code, out, _) = run_fmine(&[
        "strata",
        "estimate",
        "--input",
        ws_est_bad.path.to_str().unwrap(),
    ]);
    assert_ne!(
        code, 0,
        "future assay after availability cut must be refused"
    );
    assert!(
        out.contains("FMINE-REF-108"),
        "expected FMINE-REF-108 in {out}"
    );

    // 5. Negative control: acct check MUST refuse bridge_post on an erp:sap book (rule I3).
    let ws_acct_bad = TempWorksheet::new(
        "acct_bad.toml",
        r#"
schema = "fmine.acct-check.v1"
book_id = "sap-book"
site_id = "ngm"
period = "2026-P12"
effective_date = "2026-12-08"
ledger_of_record = "erp:sap"
trunk_channel = "bridge_post"
currency = "USD"
decimals = 2

[[movement]]
movement_id = "M1"
debit_account = "1410"
credit_account = "5100"
amount_minor = 50000
"#,
    );
    let (code, out, _) = run_fmine(&[
        "acct",
        "check",
        "--input",
        ws_acct_bad.path.to_str().unwrap(),
    ]);
    assert_ne!(
        code, 0,
        "bridge_post on erp:sap book must be refused by I3 trunk guard"
    );
    assert!(
        out.contains("FMINE-REF-101") && out.contains("rule I3"),
        "{out}"
    );
    assert!(
        out.contains("\"status\":\"refused\""),
        "expected refusal envelope in {out}"
    );

    // 6. Positive acct worksheet with SAP delta showing non-closed I2 match.
    let ws_acct_ok = TempWorksheet::new(
        "acct_ok.toml",
        r#"
schema = "fmine.acct-check.v1"
book_id = "fa-book"
site_id = "syn01"
period = "2026-P12"
effective_date = "2026-12-08"
ledger_of_record = "fa"
trunk_channel = "bridge_post"
currency = "USD"
decimals = 2
sap_delta_minor = 100

[[movement]]
movement_id = "M1"
debit_account = "1410"
credit_account = "5100"
amount_minor = 50000
"#,
    );
    let (code, out, err) = run_fmine(&[
        "acct",
        "check",
        "--input",
        ws_acct_ok.path.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "acct worksheet failed: {out} {err}");
    assert!(
        out.contains("\"i2_closed\":false"),
        "SAP mismatch must mark i2_closed=false: {out}"
    );
    assert!(out.contains("\"i2_accounting_identity_holds\":true"));
    assert_inv002_all_false(&out, "acct worksheet");

    // 7. Wrong schema refused cleanly with FMINE-REF-105.
    let ws_wrong = TempWorksheet::new("wrong.toml", "schema = \"fmine.wrong.v99\"\n");
    let (code, out, _) = run_fmine(&["view", "export", "--input", ws_wrong.path.to_str().unwrap()]);
    assert_ne!(code, 0);
    assert!(out.contains("FMINE-REF-105"));
}

#[test]
fn acct_survey_true_up_with_missing_reference_requires_controller_review() {
    use fmine_io::omf::json::parse;

    let path = "tests/metrics/erp_review.toml";
    let check = |file: &str| {
        let (code, out, err) = run_fmine(&["acct", "check", "--input", file]);
        assert_eq!(code, 0, "{out} {err}");
        assert_inv002_all_false(&out, "survey");
        let envelope = parse(out.trim().as_bytes()).unwrap();
        let payload = envelope.get("payload").unwrap();
        assert_eq!(
            payload.get("evidence_class").unwrap().as_str(),
            Some("synthetic")
        );
        let report = payload.get("erp_match").unwrap();
        assert_eq!(report.get("i2_closed").unwrap().as_bool(), Some(false));
        report
            .get("proposals")
            .unwrap()
            .as_array()
            .unwrap()
            .to_vec()
    };
    let proposals = check(path);
    assert_eq!(proposals.len(), 1);
    assert_eq!(
        proposals[0].get("doc_ref").unwrap().as_str(),
        Some("100063")
    );
    assert_eq!(
        proposals[0].get("requires_human_review").unwrap().as_bool(),
        Some(true)
    );
    let markdown = Command::new(fmine_bin())
        .current_dir(workspace_root())
        .args(["acct", "check", "--input", path, "--format", "markdown"])
        .output()
        .unwrap();
    assert!(markdown.status.success());
    let text = String::from_utf8(markdown.stdout).unwrap();
    assert!(
        text.contains("Controller review required") && text.contains("100063"),
        "{text}"
    );
    assert!(
        text.contains(
            proposals[0]
                .get("candidate_token")
                .unwrap()
                .as_str()
                .unwrap()
        )
    );

    let input = std::fs::read_to_string(workspace_root().join(path)).unwrap();
    let changed = TempWorksheet::new(
        "changed.toml",
        &input.replace("amount_minor = 41200000", "amount_minor = 41200001"),
    );
    assert!(check(changed.path.to_str().unwrap()).is_empty());
}

#[test]
fn acct_reconciles_every_split_and_keeps_native_erp_entries_separate() {
    use fmine_io::omf::json::{Json, parse};
    use std::fmt::Write;

    let mut worksheet = r#"schema = "fmine.acct-check.v1"
book_id = "sap-book"
site_id = "syn01"
company_code = "1000"
period = "2026-P12"
effective_date = "2026-12-08"
ledger_of_record = "erp:sap"
trunk_channel = "erp_mirror"
fm_doc_type = "ZFM"
granularity = "per_movement_slice"
currency = "USD"
decimals = 2
"#
    .to_string();
    // DESIGN. 96 detail rows exceed the wire limit. Each cost center fits in one part.
    for (cc, amount) in [("A", 100), ("B", 200)] {
        for i in 0..24 {
            writeln!(
                worksheet,
                r#"
[[movement]]
movement_id = "{cc}-{i}"
cost_center = "{cc}"
debit_account = "1410"
credit_account = "5100"
amount_minor = {amount}"#
            )
            .unwrap();
        }
    }
    let run = |body: &str, expected| {
        let ws = TempWorksheet::new("erp.toml", body);
        let (code, out, err) = run_fmine(&["acct", "check", "--input", ws.path.to_str().unwrap()]);
        assert_eq!(code, expected, "{out} {err}");
        assert_inv002_all_false(&out, "acct ERP");
        parse(out.trim().as_bytes()).unwrap()
    };
    fn field<'a>(value: &'a Json, path: &[&str]) -> &'a Json {
        path.iter().fold(value, |v, k| v.get(k).unwrap())
    }
    fn matched(value: &Json) -> &Json {
        field(value, &["payload", "erp_match"])
    }
    let prep = run(&worksheet, 0);
    let batches = field(&prep, &["payload", "merkle_fold", "batches"])
        .as_array()
        .unwrap();
    assert_eq!(batches.len(), 2);
    assert_eq!(
        field(matched(&prep), &["basis"]).as_str(),
        Some("no_extract")
    );
    assert_eq!(
        field(matched(&prep), &["by_state", "unposted"]).u64(),
        Some(2)
    );
    assert_eq!(field(matched(&prep), &["i2_closed"]).as_bool(), Some(false));
    let a = batches[0].get("origin_token").unwrap().as_str().unwrap();
    let b = batches[1].get("origin_token").unwrap().as_str().unwrap();
    assert_ne!(a, b);
    // Only the correlation tokens come from preparation. Enter amounts and accounts independently.
    let document = |id: &str, token: &str, amount: i64| {
        let mut rows = String::new();
        for (account, signed) in [("1410", amount), ("5100", -amount)] {
            writeln!(
                rows,
                r#"
[[sap_line]]
book_id = "sap-book"
company_code = "1000"
period = "2026-P12"
currency = "USD"
doc_ref = "{id}"
doc_type = "ZFM"
token = "{token}"
account = "{account}"
signed_minor = {signed}"#
            )
            .unwrap();
        }
        rows
    };
    let first = worksheet.clone() + &document("D1", a, 2400);
    let missing = run(&first, 0);
    assert_eq!(
        field(matched(&missing), &["by_state", "unposted"]).u64(),
        Some(1)
    );
    assert_eq!(
        field(matched(&missing), &["i2_closed"]).as_bool(),
        Some(false)
    );
    let second = document("D2", b, 4800);
    let native = document("D3", "", 7).replace("ZFM", "SA");
    let full = format!("{first}{second}{native}");
    let ok = run(&full, 0);
    let report = matched(&ok);
    assert_eq!(field(report, &["basis"]).as_str(), Some("declared"));
    assert_eq!(field(report, &["workpaper_count"]).u64(), Some(2));
    assert_eq!(field(report, &["sap_line_count"]).u64(), Some(6));
    assert_eq!(field(report, &["by_state", "matched"]).u64(), Some(2));
    assert_eq!(field(report, &["i2_closed"]).as_bool(), Some(true));
    assert_eq!(
        field(report, &["erp_by_account_minor", "1410"]).as_str(),
        Some("7207")
    );
    assert_eq!(
        field(report, &["erp_by_account_minor", "5100"]).as_str(),
        Some("-7207")
    );
    let reordered = run(&format!("{first}{native}{second}"), 0);
    assert_eq!(ok.get("certificate"), reordered.get("certificate"));
    assert_ne!(
        field(&ok, &["payload", "source", "sha256"]),
        field(&reordered, &["payload", "source", "sha256"])
    );

    let edited = run(&full.replace("4800", "4801"), 0);
    assert_ne!(ok.get("certificate"), edited.get("certificate"));
    assert_eq!(
        field(matched(&edited), &["i2_closed"]).as_bool(),
        Some(false)
    );
    let exception = field(matched(&edited), &["items"])
        .as_array()
        .unwrap()
        .iter()
        .find(|item| field(item, &["token"]).as_str() == Some(b))
        .unwrap();
    assert_eq!(
        field(exception, &["state"]).as_str(),
        Some("amount_differs")
    );
    assert_eq!(
        field(exception, &["doc_refs"]).as_array().unwrap()[0].as_str(),
        Some("D2")
    );
    assert_eq!(
        field(exception, &["residual_minor", "1410"]).as_str(),
        Some("-1")
    );
    assert_eq!(
        field(exception, &["residual_minor", "5100"]).as_str(),
        Some("1")
    );

    let duplicate = run(&format!("{full}{}", document("D4", b, 4800)), 0);
    assert_eq!(
        field(matched(&duplicate), &["by_state", "duplicate"]).u64(),
        Some(1)
    );
    let stripped = run(&full.replace(b, ""), 0);
    assert_eq!(
        field(matched(&stripped), &["i2_closed"]).as_bool(),
        Some(false)
    );
    assert_eq!(
        field(matched(&stripped), &["by_state", "doc_type_without_token"]).u64(),
        Some(1)
    );
    for bad in [
        second.replacen("4800", "4801", 1),
        second.replace("1000", "2000"),
        second.replace("P12", "P11"),
        second.replace("sap-book", "other"),
        second.replace("USD", "CAD"),
        second.replace("token =", "reversed_doc_ref ="),
    ] {
        let refused = run(&format!("{first}{bad}"), 3);
        assert_eq!(refused.get("certificate"), Some(&Json::Null));
    }
    run(&full.replace("decimals = 2", "decimals = 4"), 3);
    run(
        &full.replace("decimals = 2", "decimals = 2\nsap_delta_minor = 0"),
        3,
    );
}

#[test]
fn doctor_counts_require_scoped_distinct_members() {
    use fmine_public::citation::uncited;
    let good = r#"{"schema_version":"fmine.env.v1","verb":"doctor","payload":{
        "budgets":{"present":true,"telemetry_only":true,"crates_checked":2,"total_actual_loc":11,
        "crate_loc":[{"crate":"one","actual_loc":6},{"crate":"two","actual_loc":5}]},
        "forecasts":{"present":true,"manifests":2,"manifest_paths":["a/manifest.toml","b/manifest.toml"]}}}"#;
    let empty = r#"{"schema_version":"fmine.env.v1","verb":"doctor","payload":{
        "budgets":{"present":false,"telemetry_only":true,"crates_checked":0,"total_actual_loc":0,"crate_loc":[]},
        "forecasts":{"present":false,"manifests":0,"manifest_paths":[]}}}"#;
    for clean in [good, empty] {
        assert_eq!(uncited(clean), []);
    }
    for (from, to, path) in [
        ("loc\":11", "loc\":12", "budgets.total_actual_loc"),
        ("loc\":6", "loc\":5", "budgets.total_actual_loc"),
        ("checked\":2", "checked\":1", "budgets.crates_checked"),
        ("\"two\"", "\"one\"", "budgets.crate_loc[1]"),
        (
            "loc\":6",
            "loc\":18446744073709551615",
            "budgets.total_actual_loc",
        ),
        (
            "loc\":6",
            "loc\":6,\"rogue\":9",
            "budgets.crate_loc[0].rogue",
        ),
        ("manifests\":2", "manifests\":3", "forecasts.manifests"),
        ("b/manifest", "a/manifest", "forecasts.manifest_paths[1]"),
        ("b/manifest", "../manifest", "forecasts.manifest_paths[1]"),
        ("manifest_paths", "files", "forecasts.manifest_paths"),
        ("forecasts", "outside", "outside.manifests"),
        ("budgets", "outside", "outside.total_actual_loc"),
        ("doctor", "assure public", "budgets.crate_loc[0].actual_loc"),
    ] {
        let findings = uncited(&good.replacen(from, to, 1));
        assert!(
            findings
                .iter()
                .any(|f| f.path == format!("$.payload.{path}")),
            "{from}: {findings:?}"
        );
    }
    assert!(!uncited(&empty.replace("manifests\":0", "manifests\":1")).is_empty());
}

#[test]
fn assure_public_pre_emission_citation_gate_refuses_injected_uncited_numbers() {
    let root = workspace_root();
    let clean = fmine_cli::execute_command(&fmine_cli::CliCommand::AssureSynthetic, &root);
    assert_eq!(
        clean.exit_code, 0,
        "clean synthetic assure failed: {:?}",
        clean.refusal
    );
    assert_eq!(clean.status, "ok");

    // Injecting `"rogue":1637` at the payload root refuses with FMINE-REF-508 (exit 8) naming `$.payload.rogue`.
    let mut rogue = clean.clone();
    assert!(rogue.payload_json.ends_with('}'));
    rogue.payload_json.pop();
    rogue.payload_json.push_str(",\"rogue\":1637}");
    let refused_rogue = fmine_cli::enforce_cited_assurance_envelope(rogue);
    assert_eq!(refused_rogue.exit_code, 8);
    assert_eq!(refused_rogue.status, "refused");
    let r = refused_rogue.refusal.expect("expected refusal");
    assert_eq!(r.code, "FMINE-REF-508");
    assert!(
        r.what.contains("$.payload.rogue"),
        "unexpected refusal message: {}",
        r.what
    );

    // Injecting a naked number inside `exceptions[0]` refuses with FMINE-REF-508 naming the exact path.
    let mut exc = clean;
    let needle = "\"exceptions\":[{";
    assert!(
        exc.payload_json.contains(needle),
        "expected exceptions[0] in synthetic payload"
    );
    exc.payload_json = exc
        .payload_json
        .replacen(needle, "\"exceptions\":[{\"injected\":42,", 1);
    let refused_exc = fmine_cli::enforce_cited_assurance_envelope(exc);
    assert_eq!(refused_exc.exit_code, 8);
    let r2 = refused_exc.refusal.expect("expected refusal");
    assert_eq!(r2.code, "FMINE-REF-508");
    assert!(
        r2.what
            .contains("$.payload.identity_ledger.exceptions[0].injected"),
        "unexpected refusal message: {}",
        r2.what
    );

    // Negative controls covering all bd-sjrh.2 / bd-sjrh acceptance items:
    // (a) cited object missing sha256; (b) unregistered file in `at`; (c) unknown rule;
    // (d) digit in `reason`; (e) dropping `in` from a derived number.
    let valid_sha = "1".repeat(64);
    let base_sources = format!("[{{\"file\":\"Book.xlsx\",\"sha256\":\"{valid_sha}\"}}]");
    for (label, json, expected_substr) in [
        (
            "missing_sha256",
            format!("{{\"sources\":{base_sources},\"x\":{{\"v\":10,\"at\":\"Book.xlsx:S1!A1\"}}}}"),
            "$.x",
        ),
        (
            "unregistered_file",
            format!(
                "{{\"sources\":{base_sources},\"x\":{{\"v\":10,\"at\":\"Ghost.xlsx:S1!A1\",\"sha256\":\"{valid_sha}\"}}}}"
            ),
            "$.x",
        ),
        (
            "unknown_rule",
            format!(
                "{{\"sources\":{base_sources},\"x\":{{\"v\":10,\"rule\":\"bogus.rule\",\"rules_version\":\"m0-ledger/1\",\"in\":[\"Book.xlsx:S1!A1\"]}}}}"
            ),
            "$.x",
        ),
        (
            "digit_in_reason",
            format!("{{\"sources\":{base_sources},\"reason\":\"off by 42 ounces\"}}"),
            "$.reason",
        ),
        (
            "dropped_in_derived",
            format!(
                "{{\"sources\":{base_sources},\"x\":{{\"v\":10,\"rule\":\"aisc.footing.component_sum\",\"rules_version\":\"m0-ledger/1\"}}}}"
            ),
            "$.x",
        ),
    ] {
        let findings = fmine_public::citation::uncited(&json);
        assert!(
            findings.iter().any(|f| f.path.starts_with(expected_substr)),
            "{label}: expected finding under {expected_substr}, got {findings:?}"
        );
    }

    // `doctor` and `robot-docs` pass uncited() cleanly, and reject injected rogue numbers or tampered metadata.
    let (d_code, d_out, d_err) = run_fmine(&["doctor"]);
    assert_eq!(d_code, 0, "doctor failed: {d_err}");
    assert_inv002_all_false(&d_out, "doctor");
    let d_findings = fmine_public::citation::uncited(&d_out);
    assert!(
        d_findings.is_empty(),
        "doctor should have 0 citation findings, got: {d_findings:?}"
    );
    let d_rogue = d_out.replacen("\"payload\":{", "\"payload\":{\"rogue\":1637,", 1);
    assert!(
        fmine_public::citation::uncited(&d_rogue)
            .iter()
            .any(|f| f.path == "$.payload.rogue"),
        "tampered doctor missing $.payload.rogue finding"
    );
    let fc_key = "\"findings_count\":";
    let fc_pos = d_out.find(fc_key).expect("doctor findings_count");
    let fc_val_start = fc_pos + fc_key.len();
    let fc_val_end = fc_val_start
        + d_out[fc_val_start..]
            .find(',')
            .expect("comma after findings_count");
    let d_bad_count = format!("{}999999{}", &d_out[..fc_val_start], &d_out[fc_val_end..]);
    assert!(
        fmine_public::citation::uncited(&d_bad_count)
            .iter()
            .any(|f| f.path == "$.payload.findings_count" && f.kind == "count_mismatch"),
        "tampered doctor findings_count must fail with count_mismatch"
    );

    // `source_cutoffs` (`fmine.source-cutoffs.v1`) admits verified page/bytes/scale/iteration metadata and refuses rogue numbers or scale tampering.
    let sc_ok = format!(
        "{{\"sources\":[],\"source_cutoffs\":{{\"schema\":\"fmine.source-cutoffs.v1\",\"gate_eligible\":false,\"rows\":[{{\"id\":\"c1\",\"documents\":[{{\"file\":\"R.pdf\",\"sha256\":\"{valid_sha}\",\"pages\":40,\"bytes\":1234}}],\"evidence\":[{{\"locator\":\"R.pdf:p12:T1:r/c\",\"doc\":\"R.pdf\",\"sha256\":\"{valid_sha}\",\"page\":12,\"token\":\"0.5\",\"admitted_value\":{{\"kind\":\"point\",\"value\":{{\"mantissa\":\"5\",\"scale\":1}}}}}}],\"result\":{{\"document\":\"R.pdf\",\"page\":12,\"solver_iterations\":4,\"published\":\"0.5\"}}}}]}}}}",
    );
    assert!(
        fmine_public::citation::uncited(&sc_ok).is_empty(),
        "valid source_cutoffs failed: {:?}",
        fmine_public::citation::uncited(&sc_ok)
    );
    let sc_bad_scale = sc_ok.replacen("\"scale\":1", "\"scale\":2", 1);
    assert!(
        fmine_public::citation::uncited(&sc_bad_scale)
            .iter()
            .any(
                |f| f.path == "$.source_cutoffs.rows[0].evidence[0].admitted_value.value.scale"
                    && f.kind == "invalid_cited_value"
            ),
        "tampered source_cutoffs decimal scale must fail with invalid_cited_value"
    );
    let sc_bad = sc_ok.replacen(
        "\"solver_iterations\":4",
        "\"solver_iterations\":4,\"rogue\":99",
        1,
    );
    assert!(
        fmine_public::citation::uncited(&sc_bad)
            .iter()
            .any(|f| f.path == "$.source_cutoffs.rows[0].result.rogue"),
        "tampered source_cutoffs rogue field must fail"
    );

    let (r_code, r_out, r_err) = run_fmine(&["robot-docs"]);
    assert_eq!(r_code, 0, "robot-docs failed: {r_err}");
    assert_inv002_all_false(&r_out, "robot-docs");
    let r_findings = fmine_public::citation::uncited(&r_out);
    assert!(
        r_findings.is_empty(),
        "robot-docs should have 0 citation findings, got: {r_findings:?}"
    );
    let r_rogue = r_out.replacen("\"payload\":{", "\"payload\":{\"rogue\":1637,", 1);
    assert!(
        fmine_public::citation::uncited(&r_rogue)
            .iter()
            .any(|f| f.path == "$.payload.rogue"),
        "tampered robot-docs missing $.payload.rogue finding"
    );
    let r_bad_exit = r_out.replacen("\"exit_code\":3", "\"exit_code\":99", 1);
    assert!(
        fmine_public::citation::uncited(&r_bad_exit)
            .iter()
            .any(|f| f.kind == "invalid_metadata_value"),
        "tampered robot-docs refusal exit_code=99 must fail"
    );

    // `assure challenges --synthetic` carries its verified `sources` manifest, passes the
    // pre-emission BD-329 citation gate with 0 findings, and rejects tampered count / rogue / sha256.
    let (c_code, c_out, c_err) = run_fmine(&["assure", "challenges", "--synthetic"]);
    assert_eq!(c_code, 0, "assure challenges --synthetic failed: {c_err}");
    assert_inv002_all_false(&c_out, "assure challenges");
    assert!(
        c_out.contains("\"schema\":\"fmine.challenge_packets.v1\""),
        "missing challenge_packets schema"
    );
    let c_findings = fmine_public::citation::uncited(&c_out);
    assert!(
        c_findings.is_empty(),
        "assure challenges --synthetic should have 0 citation findings, got {} (first: {:?})",
        c_findings.len(),
        c_findings.first()
    );
    // The original ten Q1 packets remain. Zero Q2 sales block all three per-ounce rates.
    let envelope = fmine_io::omf::json::parse(c_out.as_bytes()).unwrap();
    let payload = envelope.get("payload").unwrap();
    let packets = payload.get("packets").unwrap().as_array().unwrap();
    let mut blocked = Vec::new();
    for packet in packets {
        if packet.get("subject").unwrap().as_str() == Some("Zero Site") {
            assert_eq!(packet.get("kind").unwrap().as_str(), Some("input_refused"));
            blocked.push(packet.get("family").unwrap().as_str().unwrap());
        }
    }
    blocked.sort_unstable();
    assert_eq!(blocked, ["aisc_per_oz", "cos_per_oz", "tcc_per_oz"]);
    assert_eq!(packets.len(), 10 + blocked.len());
    let count = format!("\"count\":{},\"packets\":", packets.len());
    let c_bad_count = c_out.replacen(&count, "\"count\":999,\"packets\":", 1);
    assert_ne!(c_bad_count, c_out);
    assert!(
        fmine_public::citation::uncited(&c_bad_count)
            .iter()
            .any(|f| f.path == "$.payload.count" && f.kind == "count_mismatch"),
        "tampered challenge packet count must fail with count_mismatch"
    );
    let c_rogue = c_out.replacen("\"payload\":{", "\"payload\":{\"rogue\":99,", 1);
    assert!(
        fmine_public::citation::uncited(&c_rogue)
            .iter()
            .any(|f| f.path == "$.payload.rogue" && f.kind == "uncited_number"),
        "injected rogue number in challenge envelope must fail"
    );
    let bad_sha = "f".repeat(64);
    for source in ["Synthetic_AISC.xlsx", "2031_aisc.xlsx"] {
        let key = format!("\"file\":\"{source}\",\"sha256\":\"");
        let start = c_out.find(&key).expect("challenge source manifest") + key.len();
        let mut c_bad_sha = c_out.clone();
        c_bad_sha.replace_range(start..start + 64, &bad_sha);
        assert!(
            fmine_public::citation::uncited(&c_bad_sha)
                .iter()
                .any(|f| f.kind == "source_digest_mismatch"),
            "tampered digest of {source} must fail with source_digest_mismatch"
        );
    }

    // PO-ADIT-1 envelope contract on refused assure call: all four INV-002 false flags + required envelope fields.
    let (bad_code, bad_out, _) = run_fmine(&["assure", "public", "--issuer", "unknown_issuer_xyz"]);
    assert_eq!(bad_code, 2);
    assert_inv002_all_false(&bad_out, "assure usage_error");
    for field in [
        "\"schema_version\":\"fmine.env.v1\"",
        "\"certificate\":",
        "\"warnings\":",
        "\"next_actions\":[",
        "\"payload\":",
        "\"refusal\":",
    ] {
        assert!(bad_out.contains(field), "missing {field} in {bad_out}");
    }
}
