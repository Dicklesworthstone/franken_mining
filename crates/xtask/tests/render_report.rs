//! End-to-end tests for `xtask render-report` over `fmine-report` + `fmine-public`
//! (`BD-123`, `BD-124`, `bd-072`, `bd-265`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_evidence::RefusalCode;
use fmine_report::REPORT_NO_CLAIM_BANNER;
use xtask::report::{parse_render_report_args, run_render_report};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "fmine-xtask-report-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn extract_json_str<'a>(line: &'a str, key: &str) -> &'a str {
    let needle = format!("\"{key}\":\"");
    let start = line.find(&needle).expect("key present") + needle.len();
    let end = line[start..].find('"').expect("closing quote") + start;
    &line[start..end]
}

#[test]
fn render_report_from_spec_g_exec_suppression_order_invariance_and_verify() {
    let tmp = TempDir::new("spec");
    let sha_a = "1".repeat(64);
    let sha_b = "2".repeat(64);
    let cert_a = "a".repeat(64);
    let cert_b = "b".repeat(64);

    let spec_order_1 = format!(
        r#"schema = "fmine.report-spec.v1"
title = "Synthetic Board Pack Verification"
subtitle = "Deterministic FD-FMD-00 plain-Markdown proof"
lane_label = "public"
issuer_disclaimer = "Synthetic inputs only; no affiliation implied."
reader_clearance = "public"

[[anchor]]
label = "wb-q2"
anchor_id = "anc_q2"
sha256_hex = "{sha_a}"
locator = "2026Q2:Summary!B12"

[[anchor]]
label = "wb-q1"
anchor_id = "anc_q1"
sha256_hex = "{sha_b}"
locator = "2026Q1:Summary!B12"

[[certificate]]
label = "assure-cert"
cert_id = "FMT-CERT-1"
digest_hex = "{cert_a}"
determinism_class = "Exact"

[[certificate]]
label = "plan-cert"
cert_id = "FMT-PCERT-1"
digest_hex = "{cert_b}"
determinism_class = "BitwisePortable"

[[section]]
section_id = "sec-main"
heading = "Key Claims"
summary = "Checked Claim rows including G-EXEC suppression for Unknown state."

[[claim]]
section_id = "sec-main"
metric_key = "site.aisc_2026q2"
value_text = "1450"
unit = "USD/oz sold"
evidence_class = "measured"
epistemic_status = "known_known"
knowledge_state = "known"
confidentiality = "public"
anchor_path = "wb_q2.xlsx"
anchor_sha256 = "{sha_a}"
anchor_locator = "Summary!B12"

[[claim]]
section_id = "sec-main"
metric_key = "site.unknown_piezo"
value_text = "999999"
unit = "kPa"
evidence_class = "assumed"
epistemic_status = "unmodelled_budget"
knowledge_state = "unknown"
confidentiality = "public"
anchor_path = "wb_q2.xlsx"
anchor_sha256 = "{sha_a}"
anchor_locator = "TSF!C4"

[[note]]
section_id = "sec-main"
text = "All numbers remain anchored and non-authoritative."
"#
    );

    // Permuted anchor & certificate ordering MUST produce identical Markdown bytes & digests (BD-124).
    let spec_order_2 = format!(
        r#"schema = "fmine.report-spec.v1"
title = "Synthetic Board Pack Verification"
subtitle = "Deterministic FD-FMD-00 plain-Markdown proof"
lane_label = "public"
issuer_disclaimer = "Synthetic inputs only; no affiliation implied."
reader_clearance = "public"

[[anchor]]
label = "wb-q1"
anchor_id = "anc_q1"
sha256_hex = "{sha_b}"
locator = "2026Q1:Summary!B12"

[[anchor]]
label = "wb-q2"
anchor_id = "anc_q2"
sha256_hex = "{sha_a}"
locator = "2026Q2:Summary!B12"

[[certificate]]
label = "plan-cert"
cert_id = "FMT-PCERT-1"
digest_hex = "{cert_b}"
determinism_class = "BitwisePortable"

[[certificate]]
label = "assure-cert"
cert_id = "FMT-CERT-1"
digest_hex = "{cert_a}"
determinism_class = "Exact"

[[section]]
section_id = "sec-main"
heading = "Key Claims"
summary = "Checked Claim rows including G-EXEC suppression for Unknown state."

[[claim]]
section_id = "sec-main"
metric_key = "site.unknown_piezo"
value_text = "999999"
unit = "kPa"
evidence_class = "assumed"
epistemic_status = "unmodelled_budget"
knowledge_state = "unknown"
confidentiality = "public"
anchor_path = "wb_q2.xlsx"
anchor_sha256 = "{sha_a}"
anchor_locator = "TSF!C4"

[[claim]]
section_id = "sec-main"
metric_key = "site.aisc_2026q2"
value_text = "1450"
unit = "USD/oz sold"
evidence_class = "measured"
epistemic_status = "known_known"
knowledge_state = "known"
confidentiality = "public"
anchor_path = "wb_q2.xlsx"
anchor_sha256 = "{sha_a}"
anchor_locator = "Summary!B12"

[[note]]
section_id = "sec-main"
text = "All numbers remain anchored and non-authoritative."
"#
    );

    let p1 = tmp.0.join("spec1.toml");
    let p2 = tmp.0.join("spec2.toml");
    fs::write(&p1, &spec_order_1).unwrap();
    fs::write(&p2, &spec_order_2).unwrap();

    let out_md_1 = tmp.0.join("out/report1.md");
    let meta_1 = tmp.0.join("out/report1.meta.json");
    let out_md_2 = tmp.0.join("out/report2.md");

    let cmd1 = parse_render_report_args(&argv(&[
        "from-spec",
        "--spec",
        p1.to_str().unwrap(),
        "--out",
        out_md_1.to_str().unwrap(),
        "--meta-out",
        meta_1.to_str().unwrap(),
        "--json",
    ]))
    .expect("parse from-spec 1");
    let json1 = run_render_report(&tmp.0, &cmd1).expect("render 1 succeeds");

    let cmd2 = parse_render_report_args(&argv(&[
        "from-spec",
        "--spec",
        p2.to_str().unwrap(),
        "--out",
        out_md_2.to_str().unwrap(),
        "--json",
    ]))
    .expect("parse from-spec 2");
    let json2 = run_render_report(&tmp.0, &cmd2).expect("render 2 succeeds");

    assert_eq!(
        json1, json2,
        "input permutation must preserve metadata JSON"
    );
    let md1 = fs::read_to_string(&out_md_1).unwrap();
    let md2 = fs::read_to_string(&out_md_2).unwrap();
    assert_eq!(
        md1, md2,
        "input permutation must preserve exact Markdown bytes"
    );

    assert!(md1.contains(REPORT_NO_CLAIM_BANNER));
    assert!(md1.contains("`reserve_disclosure_claim` | `false`"));
    assert!(md1.contains("`execution_authorized` | `false`"));
    assert!(md1.contains("`geotechnical_signoff` | `false`"));
    assert!(md1.contains("`regulatory_compliance_claim` | `false`"));
    assert!(
        !md1.contains("999999"),
        "G-EXEC must suppress numeric display for Unknown claim: {md1}"
    );
    assert!(json1.contains("\"suppressed_claim_count\":1"));

    // Verify rendered Markdown passes against recorded SHA-256 + BLAKE3 digests.
    let sha_out = extract_json_str(&json1, "markdown_sha256");
    let b3_out = extract_json_str(&json1, "markdown_blake3");
    let verify_cmd = parse_render_report_args(&argv(&[
        "verify",
        "--file",
        out_md_1.to_str().unwrap(),
        "--sha256",
        sha_out,
        "--blake3",
        b3_out,
        "--json",
    ]))
    .unwrap();
    let verify_out = run_render_report(&tmp.0, &verify_cmd).expect("verify succeeds");
    assert!(verify_out.contains("\"verified\":true"));

    // Single-byte tamper refuses with FMINE-REF-505.
    let tampered = tmp.0.join("out/tampered.md");
    fs::write(&tampered, md1.replacen("1450", "1451", 1)).unwrap();
    let tamper_cmd = parse_render_report_args(&argv(&[
        "verify",
        "--file",
        tampered.to_str().unwrap(),
        "--sha256",
        sha_out,
        "--blake3",
        b3_out,
    ]))
    .unwrap();
    let tamper_err = run_render_report(&tmp.0, &tamper_cmd).expect_err("tamper must refuse");
    assert_eq!(tamper_err.code, RefusalCode::DigestMismatch505.as_str());

    // Negative controls:
    // 1. MNPI claim under public reader clearance refuses (FMINE-REF-301).
    let mnpi_spec = tmp.0.join("mnpi.toml");
    fs::write(
        &mnpi_spec,
        spec_order_1.replacen(
            "confidentiality = \"public\"",
            "confidentiality = \"mnpi:W-EMB\"",
            1,
        ),
    )
    .unwrap();
    let mnpi_err = run_render_report(
        &tmp.0,
        &parse_render_report_args(&argv(&["from-spec", "--spec", mnpi_spec.to_str().unwrap()]))
            .unwrap(),
    )
    .expect_err("MNPI claim must refuse for public reader");
    assert_eq!(mnpi_err.code, RefusalCode::MnpiWall301.as_str());

    // 2. Protected dir (.beads) refuses --out (FMINE-REF-301).
    let prot_err = run_render_report(
        &tmp.0,
        &parse_render_report_args(&argv(&[
            "from-spec",
            "--spec",
            p1.to_str().unwrap(),
            "--out",
            tmp.0.join(".beads/report.md").to_str().unwrap(),
        ]))
        .unwrap(),
    )
    .expect_err("writing into .beads must refuse");
    assert_eq!(prot_err.code, RefusalCode::MnpiWall301.as_str());

    // 3. Overwriting existing --out refuses (FMINE-REF-507).
    let overwrite_err =
        run_render_report(&tmp.0, &cmd1).expect_err("overwriting existing report must refuse");
    assert_eq!(
        overwrite_err.code,
        RefusalCode::FrozenRecordMutation507.as_str()
    );
}

#[test]
fn render_report_public_m0_synthetic_byte_identical_and_salted_workspace_refusal() {
    let tmp = TempDir::new("m0");
    let out_md = tmp.0.join("m0_synth.md");
    let out_meta = tmp.0.join("m0_synth.meta.json");

    let cmd = parse_render_report_args(&argv(&[
        "public-m0",
        "--synthetic",
        "--out",
        out_md.to_str().unwrap(),
        "--meta-out",
        out_meta.to_str().unwrap(),
        "--json",
    ]))
    .expect("parse public-m0 synthetic");
    let meta1 = run_render_report(&tmp.0, &cmd).expect("public-m0 synthetic succeeds");

    // Second run without --out proves byte-identical metadata & digests (BD-072).
    let cmd_rerun = parse_render_report_args(&argv(&["public-m0", "--synthetic", "--json"]))
        .expect("parse rerun");
    let meta2 = run_render_report(&tmp.0, &cmd_rerun).expect("rerun succeeds");
    assert_eq!(meta1, meta2, "M0 synthetic report must be byte-identical");

    let md = fs::read_to_string(&out_md).unwrap();
    assert!(md.contains("# M0 Public-Lane Assurance Report"));
    let args = argv(&["report", "public", "--synthetic", "--json"]);
    let (cli, _) = fmine_cli::invoke(&args, &tmp.0);
    assert_eq!(cli.exit_code, 0);
    assert_eq!(cli.rendered_markdown.as_deref(), Some(md.as_str()));
    let (assurance, _) = fmine_cli::invoke(&argv(&["assure", "public", "--synthetic"]), &tmp.0);
    assert_eq!(assurance.exit_code, 0);
    assert!(md.contains(assurance.anchor_id.as_deref().unwrap()));
    assert!(md.contains(assurance.certificate.as_deref().unwrap()));
    assert!(md.contains("AISC discrepancies"));
    assert!(md.contains("AISC undecidable identities"));
    assert!(md.contains("No gate verdict"));
    assert!(meta1.contains("\"suppressed_claim_count\":0"));
    assert!(md.contains(REPORT_NO_CLAIM_BANNER));
    assert!(md.contains("## Anchors"));
    assert!(md.contains("## Certificates"));
    assert!(md.contains("`reserve_disclosure_claim` | `false`"));

    // Verify rendered M0 file passes cryptographic digest check.
    let sha_hex = extract_json_str(&meta1, "markdown_sha256");
    let b3_hex = extract_json_str(&meta1, "markdown_blake3");
    let vcmd = parse_render_report_args(&argv(&[
        "verify",
        "--file",
        out_md.to_str().unwrap(),
        "--sha256",
        sha_hex,
        "--blake3",
        b3_hex,
    ]))
    .unwrap();
    let vout = run_render_report(&tmp.0, &vcmd).expect("m0 verify passes");
    assert!(vout.contains("render-report verify: PASS"));

    // RISK-32 / BD-357.S2: salted workspace refuses public-m0 --issuer with FMINE-REF-301.
    let salted_ws = TempDir::new("salted");
    fs::write(
        salted_ws.0.join("review-packet.toml"),
        "packet = \"salted\"\nround_id = \"r-test\"\n",
    )
    .unwrap();
    let pub_cmd = parse_render_report_args(&argv(&["public-m0", "--issuer", "barrick"])).unwrap();
    let salt_err = run_render_report(&salted_ws.0, &pub_cmd)
        .expect_err("salted workspace must refuse public-m0 --issuer");
    assert_eq!(salt_err.code, RefusalCode::MnpiWall301.as_str());

    let demo = parse_render_report_args(&argv(&[
        "public-m0",
        "--synthetic",
        "--out",
        "demo.md",
        "--meta-out",
        "demo.json",
    ]))
    .unwrap();
    for marker in ["salted", "invalid"] {
        fs::write(
            salted_ws.0.join("review-packet.toml"),
            format!("packet = \"{marker}\"\n"),
        )
        .unwrap();
        let err = run_render_report(&salted_ws.0, &demo).unwrap_err();
        assert_eq!(err.code, RefusalCode::MnpiWall301.as_str());
        assert!(!salted_ws.0.join("demo.md").exists());
        assert!(!salted_ws.0.join("demo.json").exists());
    }
}

#[test]
fn cli_report_public_synthetic_is_byte_identical_and_enforces_guards() {
    let tmp = TempDir::new("cli_report_public");
    let args: Vec<String> = ["report", "public", "--synthetic", "--json"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let (cmd, fmt, root) = fmine_cli::parse_args(&args, &tmp.0).expect("parse report public");
    assert_eq!(fmt, fmine_cli::OutputFormat::Json);
    let env1 = fmine_cli::execute_command(&cmd, &root);
    let env2 = fmine_cli::execute_command(&cmd, &root);
    assert_eq!(env1.exit_code, 0, "env={}", env1.to_json());
    assert_eq!(
        env1.to_json(),
        env2.to_json(),
        "rerun must be byte-identical"
    );
    let json = env1.to_json();
    assert!(json.contains("\"verb\":\"report public\""), "{json}");
    assert!(
        json.contains("\"schema\":\"fmine.report-public-m0.v1\""),
        "{json}"
    );
    assert!(json.contains("\"suppressed_claim_count\":0"), "{json}");
    assert!(
        json.contains("\"reserve_disclosure_claim\":false"),
        "{json}"
    );
    assert!(json.contains("\"execution_authorized\":false"), "{json}");
    assert!(json.contains("\"geotechnical_signoff\":false"), "{json}");
    assert!(
        json.contains("\"regulatory_compliance_claim\":false"),
        "{json}"
    );
    let md = env1
        .rendered_markdown
        .as_deref()
        .expect("rendered_markdown");
    assert!(md.contains("# M0 Public-Lane Assurance Report"));
    assert!(md.contains(REPORT_NO_CLAIM_BANNER));
    assert!(
        !md.contains("numeric value is suppressed"),
        "exact ledger counts must stay visible: {md}"
    );

    // Planted negative 1: --synthetic + --through refuses at parse.
    let bad: Vec<String> = ["report", "public", "--synthetic", "--through", "2026Q2"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    assert!(fmine_cli::parse_args(&bad, &tmp.0).is_err());

    // Planted negative 2: salted workspace refuses report public --issuer with FMINE-REF-301.
    let salted = TempDir::new("cli_report_salted");
    fs::write(
        salted.0.join("review-packet.toml"),
        "packet = \"salted\"\nround_id = \"r-cli\"\n",
    )
    .unwrap();
    let issuer_args: Vec<String> = ["report", "public", "--issuer", "barrick", "--json"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let (icmd, _, iroot) = fmine_cli::parse_args(&issuer_args, &salted.0).expect("parse salted");
    let denied = fmine_cli::execute_command(&icmd, &iroot);
    assert_eq!(denied.exit_code, 7, "{}", denied.to_json());
    assert_eq!(
        denied.refusal.as_ref().map(|r| r.code),
        Some(RefusalCode::MnpiWall301.as_str())
    );
}
