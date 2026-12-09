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
                "\"submodularity_verified\":true",
                "\"detection_probability\":",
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
}
