#![allow(clippy::expect_used, clippy::unwrap_used)]
//! Unified M0 full-surface truth-coherence & planted-negative E2E verification suite
//! (`NB-19.5`, `bd-c36z.5`, gating `bd-e6vz` and `bd-074`).
//!
//! Claim types (§33.1):
//! - `Parity`: clean-tree multi-surface checks (`fmine doctor`, `fmine assure public --synthetic`,
//!   `xtask check-int-honesty`, `xtask check-docs-drift`, `xtask check-loc-includes` ratchet).
//! - `Known answers`: 4 planted negative controls MUST each fail closed.

use std::fs;
use std::path::{Path, PathBuf};

use fmine_core::hash::sha256;

struct TempGuard(PathBuf);
impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn temp_dir(tag: &str) -> TempGuard {
    let p = std::env::temp_dir().join(format!(
        "fmine-m0-truth-coherence-{tag}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).expect("mkdir temp");
    TempGuard(p)
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn jsonl_record(
    check: &str,
    mode: &str,
    exit_code: i32,
    expected_exit: i32,
    digest_payload: &[u8],
) -> String {
    let verdict = if exit_code == expected_exit {
        "PASS"
    } else {
        "FAIL"
    };
    let digest = sha256(digest_payload).to_hex();
    format!(
        "{{\"check\":\"{}\",\"mode\":\"{}\",\"exit_code\":{},\"expected_exit\":{},\"digest\":\"{}\",\"verdict\":\"{}\"}}",
        escape_json(check),
        escape_json(mode),
        exit_code,
        expected_exit,
        digest,
        verdict
    )
}

fn assert_inv002_all_false(envelope_json: &str, label: &str) {
    for flag in [
        "\"reserve_disclosure_claim\":false",
        "\"execution_authorized\":false",
        "\"geotechnical_signoff\":false",
        "\"regulatory_compliance_claim\":false",
    ] {
        assert!(
            envelope_json.contains(flag),
            "{label} missing INV-002 flag {flag}: {envelope_json}"
        );
    }
}

#[test]
fn unit_jsonl_record_format_is_deterministic_and_valid_json() {
    let a = jsonl_record("doctor", "positive", 0, 0, b"payload");
    let b = jsonl_record("doctor", "positive", 0, 0, b"payload");
    assert_eq!(a, b);
    assert!(a.contains("\"verdict\":\"PASS\""));
    fmine_io::omf::json::parse(a.as_bytes()).expect("valid JSONL line");

    let fail = jsonl_record("neg", "negative_control", 0, 2, b"bad");
    assert!(fail.contains("\"verdict\":\"FAIL\""));
    fmine_io::omf::json::parse(fail.as_bytes()).expect("valid JSONL line");
}

#[test]
fn m0_full_surface_truth_coherence_positive_and_four_planted_negative_controls() {
    let root = workspace_root();
    let mut logs = Vec::new();

    // -------------------------------------------------------------------------
    // 1. CLEAN-TREE POSITIVE CHECKS
    // -------------------------------------------------------------------------
    let (doc_out, doc_code) = fmine_cli::run(&["--json".into(), "doctor".into()], &root);
    assert_eq!(doc_code, 0, "doctor failed: {doc_out}");
    assert_inv002_all_false(&doc_out, "fmine doctor");
    assert!(doc_out.contains("\"telemetry_only\":true"), "{doc_out}");
    assert!(
        !doc_out.contains("budget:"),
        "retired LOC budgets must never emit findings: {doc_out}"
    );
    if root
        .join("corpus_of_input_docs/downloaded/mine_stats/Barrick_Q3_2026_Mine_Stats.xlsx")
        .is_file()
    {
        assert!(doc_out.contains("\"healthy\":true"), "{doc_out}");
        assert!(doc_out.contains("\"findings_count\":0"), "{doc_out}");
    }
    logs.push(jsonl_record(
        "fmine_doctor",
        "positive",
        i32::from(doc_code),
        0,
        doc_out.as_bytes(),
    ));

    let (syn_out, syn_code) = fmine_cli::run(
        &[
            "--json".into(),
            "assure".into(),
            "public".into(),
            "--synthetic".into(),
        ],
        &root,
    );
    assert_eq!(syn_code, 0, "assure public --synthetic failed: {syn_out}");
    assert_inv002_all_false(&syn_out, "fmine assure public --synthetic");
    logs.push(jsonl_record(
        "fmine_assure_synthetic",
        "positive",
        i32::from(syn_code),
        0,
        syn_out.as_bytes(),
    ));

    let int_rep = xtask::int_as::check_int_honesty(&root).expect("check-int-honesty pass");
    assert_eq!(int_rep.violations, 0);
    logs.push(jsonl_record(
        "xtask_check_int_honesty",
        "positive",
        0,
        0,
        int_rep.log_line().as_bytes(),
    ));

    let drift_rep = xtask::contracts::check_docs_drift(&root).expect("check-docs-drift pass");
    assert_eq!(drift_rep.violations, 0);
    assert_eq!(drift_rep.crate_count, 60);
    let catalog = xtask::verbs::check_verbs(&root).expect("CLI registry parity");
    let manifest = fs::read_to_string(root.join("fuzz/Cargo.toml")).expect("fuzz manifest");
    assert_eq!(drift_rep.verb_count, catalog.rows);
    assert_eq!(
        drift_rep.fuzz_targets,
        manifest.lines().filter(|l| l.trim() == "[[bin]]").count()
    );
    logs.push(jsonl_record(
        "xtask_check_docs_drift",
        "positive",
        0,
        0,
        drift_rep.log_line().as_bytes(),
    ));

    let ratchet_rep = xtask::loc::check_loc_includes_ratchet(&root).expect("ratchet pass");
    assert!(ratchet_rep.audit.total_files <= ratchet_rep.max_total_files);
    assert!(ratchet_rep.audit.total_external_loc <= ratchet_rep.max_total_external_loc);
    logs.push(jsonl_record(
        "xtask_check_loc_includes_ratchet",
        "positive",
        0,
        0,
        ratchet_rep.log_line().as_bytes(),
    ));

    // -------------------------------------------------------------------------
    // 2. FOUR PLANTED NEGATIVE CONTROLS (ALL MUST FAIL CLOSED)
    // -------------------------------------------------------------------------

    // Neg 1: 1-byte registered workbook tamper flips `fmine doctor` healthy -> false.
    let g_wb = temp_dir("neg_workbook");
    fs::create_dir_all(g_wb.0.join("registries")).expect("mkdir reg");
    for file in [
        "units.toml",
        "crs.toml",
        "refusals.toml",
        "verbs.toml",
        "calendars.toml",
        "workspace_topology.toml",
    ] {
        fs::copy(
            root.join("registries").join(file),
            g_wb.0.join("registries").join(file),
        )
        .expect("copy reg");
    }
    fs::write(
        g_wb.0.join("franken-stack.lock"),
        "[[foundation]]\nname = \"asupersync\"\npin = \"=0.6.2\"\n",
    )
    .expect("stack");
    fs::write(g_wb.0.join("registries/loc_budget.toml"), "").expect("budget");
    fs::write(g_wb.0.join("registries/lifts.toml"), "").expect("lifts");
    fmine_public::synthetic::write_issuer_workspace(&g_wb.0).expect("synthetic ws");
    let profile = fmine_public::sources::load_issuer_profile(&g_wb.0, "synthetic").expect("prof");
    let wb_path = g_wb
        .0
        .join(&profile.corpus_dir)
        .join(&profile.sources[0].file_name);
    let mut wb_bytes = fs::read(&wb_path).expect("read wb");
    wb_bytes[0] ^= 0x01;
    fs::write(&wb_path, &wb_bytes).expect("tamper wb");
    let (neg_doc_out, _) = fmine_cli::run(&["--json".into(), "doctor".into()], &g_wb.0);
    assert!(neg_doc_out.contains("\"healthy\":false"), "{neg_doc_out}");
    assert!(neg_doc_out.contains("\"digest_ok\":false"), "{neg_doc_out}");
    logs.push(jsonl_record(
        "neg_workbook_1byte_tamper",
        "negative_control",
        1,
        1,
        neg_doc_out.as_bytes(),
    ));

    // Neg 2: Fake INT-FTUI-001 PASS without frankentui in Cargo.lock fails check-int-honesty.
    let g_int = temp_dir("neg_int_honesty");
    fs::create_dir_all(g_int.0.join("docs/delivery")).expect("mkdir");
    fs::write(
        g_int.0.join("franken-stack.lock"),
        "[[foundation]]\nname = \"frankentui\"\nposture = \"consume\"\nadmission_gate = \"INT-FTUI-001\"\nconfined_to = [\"fmine-tui\"]\n",
    )
    .expect("stack");
    fs::write(
        g_int.0.join("Cargo.lock"),
        "[[package]]\nname = \"fmine-tui\"\n",
    )
    .expect("lock");
    fs::write(
        g_int.0.join("docs/delivery/INT-FTUI-001.md"),
        "# INT-FTUI-001\nVerdict: PASS\n",
    )
    .expect("fake pass");
    let int_err = xtask::int_as::check_int_honesty(&g_int.0).expect_err("must fail closed");
    logs.push(jsonl_record(
        "neg_fake_int_ftui_pass",
        "negative_control",
        2,
        2,
        int_err.join(";").as_bytes(),
    ));

    // Neg 3: Deleted .github/workflows/blind-binary.yml run instruction fails check-docs-drift.
    let g_doc = temp_dir("neg_docs_drift");
    fs::create_dir_all(g_doc.0.join("registries")).expect("reg");
    fs::create_dir_all(g_doc.0.join("fuzz/fuzz_targets")).expect("fuzz");
    fs::create_dir_all(g_doc.0.join("repro/barrick")).expect("barrick");
    fs::create_dir_all(g_doc.0.join("docs/security")).expect("sec");
    fs::write(
        g_doc.0.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/a\"]\n",
    )
    .expect("cargo");
    fs::write(
        g_doc.0.join("registries/verbs.toml"),
        "schema_version = 1\n[[verb]]\npath = \"doctor\"\n",
    )
    .expect("verbs");
    fs::write(g_doc.0.join("fuzz/fuzz_targets/f.rs"), "").expect("fuzz");
    fs::write(
        g_doc.0.join("README.md"),
        "The workspace has `1` member crates, registers `1` verbs, and contains `1` compiling libFuzzer targets.\n",
    )
    .expect("readme");
    fs::write(g_doc.0.join("AGENTS.md"), "Use /dsr.\n").expect("agents");
    fs::write(
        g_doc.0.join("repro/barrick/README.md"),
        "Run `.github/workflows/blind-binary.yml` by hand.\n",
    )
    .expect("drift");
    fs::write(
        g_doc.0.join("docs/security/THREAT-MODEL-M0.md"),
        "Has **1 registered verbs** and **1** compiling libFuzzer targets.\n",
    )
    .expect("threat");
    let doc_err = xtask::contracts::check_docs_drift(&g_doc.0).expect_err("must fail closed");
    logs.push(jsonl_record(
        "neg_deleted_workflow_doc_drift",
        "negative_control",
        2,
        2,
        doc_err.join(";").as_bytes(),
    ));

    // Neg 4: Extra exiled include!() file fails check-loc-includes ratchet.
    let g_inc = temp_dir("neg_loc_includes");
    fs::create_dir_all(g_inc.0.join("registries")).expect("reg");
    fs::create_dir_all(g_inc.0.join("crates/alpha/tests")).expect("alpha");
    fs::create_dir_all(g_inc.0.join("crates/xtask/testdata")).expect("ext");
    fs::write(
        g_inc.0.join("registries/loc_budget.toml"),
        "[[crate]]\nname = \"alpha\"\nplanned_loc = 100\nceiling_loc = 115\n",
    )
    .expect("budget");
    fs::write(
        g_inc.0.join("registries/loc_includes_ratchet.toml"),
        "schema_version = 1\nmax_total_files = 0\nmax_total_external_loc = 0\n",
    )
    .expect("ratchet");
    fs::write(
        g_inc.0.join("crates/xtask/testdata/exiled.rs"),
        "fn exiled() {}\n",
    )
    .expect("exiled");
    fs::write(
        g_inc.0.join("crates/alpha/tests/t.rs"),
        "include!(\"../../xtask/testdata/exiled.rs\");\n",
    )
    .expect("include");
    let inc_err = xtask::loc::check_loc_includes_ratchet(&g_inc.0).expect_err("must fail closed");
    logs.push(jsonl_record(
        "neg_exiled_include_regression",
        "negative_control",
        2,
        2,
        inc_err.join(";").as_bytes(),
    ));

    // Verify every single structured JSONL line parses cleanly and reports PASS.
    assert_eq!(logs.len(), 9);
    for line in &logs {
        assert!(line.contains("\"verdict\":\"PASS\""), "{line}");
        fmine_io::omf::json::parse(line.as_bytes()).expect("valid JSONL line");
    }
}
