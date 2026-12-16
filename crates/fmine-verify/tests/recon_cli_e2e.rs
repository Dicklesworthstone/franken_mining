//! End-to-end tests for `BD-162` (`fmine recon run` matched-cohort + posterior, `fmine recon close`
//! attested period close verified offline by `fmine-verify cert --inputs-dir`) and `BD-174`
//! (`fmine drill verify-index` technical-report data-verification index skeleton).

use std::fs;
use std::path::{Path, PathBuf};

use fmine_recon::certificate::{
    AttestationStatus, ReconciliationCertificate, ReconciliationCertificateRequest,
};
use fmine_verify::run_cli as run_verify_cli;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn extract_json_str(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = json.find(&needle)? + needle.len();
    let rest = &json[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[test]
fn missing_bias_observations_never_imply_separate_attribution() {
    let root = workspace_root();
    let work = std::env::temp_dir().join(format!("fmine_prior_{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let _guard = TempDirGuard(work.clone());
    let base = include_str!("../../../tests/recon/posterior_gb24.toml");
    let (none, _) = base.split_once("[[bias_node]]").unwrap();
    let (prior, _) = base.split_once("[[bias_obs]]").unwrap();
    let direct = r#"
[[bias_obs]]
label = "gc_check"
terms = "b_gc:1"
observed = "0"
obs_sd = "0.01"
"#;
    let partial = format!("{prior}{direct}");
    let full = format!("{partial}{}", direct.replace("gc", "mill"));
    for (model, status, names) in [
        (none, "no_model", ""),
        (prior, "prior_only", r#""b_gc","b_mill""#),
        (base, "unresolved", r#""b_gc","b_mill""#),
        (&partial, "partially_identifiable", r#""b_mill""#),
        (&full, "fully_identifiable", ""),
    ] {
        let path = work.join(format!("{status}.toml"));
        fs::write(&path, model).unwrap();
        let render = |format| {
            let (out, code) = fmine_cli::run(
                &[
                    "recon",
                    "run",
                    "--input",
                    path.to_str().unwrap(),
                    "--format",
                    format,
                ]
                .map(str::to_owned),
                &root,
            );
            assert_eq!(code, 0, "{out}");
            out
        };
        let json = render("json");
        assert!(
            json.contains(&format!(r#""attribution_status":"{status}""#)),
            "{json}"
        );
        assert!(json.contains(&format!(r#""withheld_parameters":[{names}]"#)));
        assert!(json.contains(r#""disposition":"admit""#));
        let md = render("markdown");
        assert_eq!(md.contains("FMINE-REF-104"), !names.is_empty(), "{md}");
        if status == "prior_only" {
            assert!(json.contains(r#""refused_pairs":[]"#));
            assert!(json.contains(r#""attribution_refusal_code":"FMINE-REF-104""#));
            assert!(md.contains("No bias observations were supplied"));
        }
    }
}

#[test]
fn refused_pairs_choose_only_separating_measurements() {
    let root = workspace_root();
    let work = std::env::temp_dir().join(format!("fmine_pair_{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let _guard = TempDirGuard(work.clone());
    let base = include_str!("../../../tests/recon/posterior_gb24.toml");
    let preview = |name: &str, worksheet: &str| {
        let path = work.join(name);
        fs::write(&path, worksheet).unwrap();
        fmine_cli::run(
            &["recon", "run", "--input", path.to_str().unwrap(), "--json"].map(str::to_owned),
            &root,
        )
    };
    let run = |name: &str, worksheet: &str| {
        let (out, code) = preview(name, worksheet);
        assert_eq!(code, 0, "{out}");
        out
    };
    let (model, audit) = base.split_once("[[voi_candidate]]").unwrap();
    let repeat = r#"
[[voi_candidate]]
id = "repeat_gap"
kind = "check_assay_round_robin"
description = "Measure the same difference again"
terms = "b_gc:1,b_mill:-1"
obs_sd = "0.015"
cost_usd = "0"
"#;
    let refused = run("repeat.toml", &format!("{model}{repeat}"));
    assert!(
        refused.contains("\"separating_measurement\":null"),
        "{refused}"
    );
    assert!(refused.contains("\"refusal_code\":\"FMINE-REF-104\""));
    assert!(refused.contains("\"selection\":\"no_resolving_candidate\""));
    assert!(refused.contains("\"net_voi_usd\":null"));
    let no_price = model.replace("unit_error_value_usd = \"20000000\"", "");
    let absent = run("none.toml", &no_price);
    assert!(absent.contains("\"selection\":\"no_candidates\""));
    assert!(absent.contains("\"cost_usd\":null"));
    let (error, code) = preview(
        "missing.toml",
        &format!("{no_price}[[voi_candidate]]{audit}"),
    );
    assert_ne!(code, 0);
    assert!(error.contains("unit_error_value_usd"));
    for id in ["none_declared", "none_resolving"] {
        let (error, code) = preview(
            &format!("{id}.toml"),
            &base.replace("mill_stopped_belt_audit", id),
        );
        assert_ne!(code, 0);
        assert!(error.contains("reserved voi_candidate"));
    }
    let unprofitable = run("zero.toml", &base.replace("\"20000000\"", "\"0\""));
    assert!(unprofitable.contains("\"selection\":\"lowest_cost_nonpositive_net\""));
    assert!(unprofitable.contains("\"net_voi_usd\":-50000"));
    let noisy = run("noisy.toml", &base.replace("\"0.015\"", "\"1.0\""));
    assert!(noisy.contains("\"post_rank\":2"));
    assert!(noisy.contains("\"selection\":\"no_resolving_candidate\""));

    // Synthetic alternatives. A less precise audit clears both guards at lower cost.
    let cheap = r#"
[[voi_candidate]]
id = "small_audit"
kind = "sampler_audit"
description = "Independent sampler check"
terms = "b_mill:1"
obs_sd = "0.03"
cost_usd = "10000"
"#;
    let alternatives = format!("{base}{repeat}{cheap}");
    let out = run("choice.toml", &alternatives);
    assert_eq!(
        extract_json_str(&out, "separating_measurement").as_deref(),
        Some("small_audit")
    );
    assert!(out.contains(r#""measurement_voi":[{"id":"mill_stopped_belt_audit""#));
    assert!(out.contains(r#""selection":"lowest_cost","cost_usd":10000"#));
    assert!(out.contains(r#""variance_reduction_fraction":{"b_gc":0.44491585"#));
    // Cost ties favor higher net value, then stable ID, independent of worksheet order.
    let equal_cost = run("net.toml", &alternatives.replace("\"50000\"", "\"10000\""));
    assert_eq!(
        extract_json_str(&equal_cost, "separating_measurement").as_deref(),
        Some("mill_stopped_belt_audit")
    );
    let twin = cheap.replace("small_audit", "another_audit");
    for (name, rows) in [
        ("ab", format!("{twin}{cheap}")),
        ("ba", format!("{cheap}{twin}")),
    ] {
        let tied = run(&format!("{name}.toml"), &format!("{model}{rows}"));
        assert_eq!(
            extract_json_str(&tied, "separating_measurement").as_deref(),
            Some("another_audit")
        );
    }

    // Two independent pairs. No single audit identifies the whole model.
    let (_, bias) = model.split_once("[[bias_node]]").unwrap();
    let second = format!("[[bias_node]]{bias}{cheap}")
        .replace("b_gc", "c_gc")
        .replace("b_mill", "c_mill")
        .replace("f2_monthly_gap", "second_gap")
        .replace("small_audit", "second_audit");
    let combined = format!("{alternatives}{second}");
    let multi = run("multi.toml", &combined);
    assert!(!multi.contains("\"resolves_identifiability\":true"));
    assert!(
        multi.contains(r#""identifiable_after":["c_gc","c_mill"]"#),
        "{multi}"
    );
    assert_eq!(
        multi.matches("\"refusal_code\":\"FMINE-REF-104\"").count(),
        2
    );
    let review = extract_json_str(&multi, "review_target_digest").unwrap();
    let changed = run("repriced.toml", &combined.replace("\"10000\"", "\"60000\""));
    let changed_digest = extract_json_str(&changed, "review_target_digest").unwrap();
    assert_ne!(review, changed_digest);
    let close_dir = work.join("sealed");
    let close = |input: &str| {
        fmine_cli::run(
            &[
                "recon",
                "close",
                "--input",
                work.join(input).to_str().unwrap(),
                "--out-dir",
                close_dir.to_str().unwrap(),
                "--reviewer-role",
                "Synthetic reviewer",
                "--against-digest",
                &review,
                "--json",
            ]
            .map(str::to_owned),
            &root,
        )
    };
    let (stale, code) = close("repriced.toml");
    assert_eq!(code, 8, "{stale}");
    assert!(stale.contains("FMINE-REF-505") && !close_dir.exists());
    let (closed, code) = close("multi.toml");
    assert_eq!(code, 0, "{closed}");
    let digest = extract_json_str(&closed, "fmt_cert_digest").unwrap();
    let (replayed, code) = fmine_cli::run(
        &[
            "recon",
            "run",
            "--replay-close",
            close_dir.to_str().unwrap(),
            "--expected-cert-digest",
            &digest,
            "--json",
        ]
        .map(str::to_owned),
        &root,
    );
    assert_eq!(code, 0, "{replayed}");
    assert_eq!(
        extract_json_str(&replayed, "review_target_digest"),
        Some(review)
    );
    assert!(replayed.contains(r#""status":"reviewed_against""#));
    assert!(replayed.contains(r#""reviewer_identity_verified":false"#));
    let md = fs::read_to_string(close_dir.join("recon_certificate.md")).unwrap();
    assert!(md.contains(r"b\_gc 44.5%, b\_mill 59.9%"), "{md}");
    let raw = fs::read(close_dir.join("recon_certificate.rcrt")).unwrap();
    let cert = ReconciliationCertificate::from_bytes(&raw).unwrap();
    assert!(!cert.execution_authorized());
    let pairs = &cert.identifiability.refused_pairs;
    assert_eq!(pairs.len(), 2);
    for (prefix, id) in [("b", "small_audit"), ("c", "second_audit")] {
        let pair = pairs
            .iter()
            .find(|p| p.first == format!("{prefix}_gc"))
            .unwrap();
        assert_eq!(pair.second, format!("{prefix}_mill"));
        assert_eq!(pair.separating_measurement, id);
        let formula = format!("+0.7071*{prefix}_gc -0.7071*{prefix}_mill");
        assert_eq!(pair.determined_contrast, formula);
        // INFERENCE. From the GB-24 worksheet, v = 0.05² - 0.05⁴/(2·0.05² + 0.02²),
        // c = 0.05² - v. Conditioning the mill with noise s = 0.03 gives marginal
        // variances v - c²/(v+s²) and v - v²/(v+s²). Sum the SD decreases, multiply
        // by sqrt(2/pi) · $20M and subtract the single $10k cost.
        assert!((pair.net_voi_usd.value() - 353_375.92).abs() < 0.005);
        let row = format!(r#""determined_contrast":"{formula}","separating_measurement":"{id}""#);
        assert!(multi.contains(&row) && closed.contains(&row));
        assert!(replayed.contains(&row));
        let md_formula = format!(r"+0.7071\*{prefix}\_gc -0.7071\*{prefix}\_mill");
        let md_id = id.replace('_', r"\_");
        assert!(
            md.contains(&format!(
                "| {md_formula} | {md_id} | 10000.00 | 353375.92 |"
            )),
            "{md}"
        );
    }
    let (result, code) = run_verify_cli(
        &[
            "cert",
            close_dir.join("recon_certificate.cert").to_str().unwrap(),
            "--inputs-dir",
            close_dir.join("inputs").to_str().unwrap(),
        ]
        .map(str::to_owned),
    );
    assert_eq!(code, 0, "{result}");
    assert!(result.contains("\"status\":\"verified\""));
}

#[test]
fn review_is_bound_to_the_previewed_revision_without_editing_the_worksheet() {
    let root = workspace_root();
    let work = std::env::temp_dir().join(format!("fmine_rev_{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let _guard = TempDirGuard(work.clone());
    let path = work.join("period close.toml");
    let bytes = include_bytes!("../../../tests/recon/posterior_gb24.toml");
    fs::write(&path, bytes).unwrap();
    let run = |args: &[&str]| {
        fmine_cli::run(
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &root,
        )
    };
    let preview = |label: &str| {
        run(&[
            "recon",
            "run",
            "--input",
            path.to_str().unwrap(),
            "--code-revision",
            label,
            "--json",
        ])
    };
    let (out, code) = preview("build A");
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("period close.toml' --code-revision 'build A'"));
    let review = extract_json_str(&out, "review_target_digest").unwrap();
    let (other, code) = preview("build B");
    assert_eq!(code, 0, "{other}");
    assert_ne!(
        review,
        extract_json_str(&other, "review_target_digest").unwrap()
    );
    assert_eq!(
        extract_json_str(&out, "linear_digest_blake3"),
        extract_json_str(&other, "linear_digest_blake3")
    );
    let dir = work.join("sealed close");
    let close = |label: &str| {
        run(&[
            "recon",
            "close",
            "--input",
            path.to_str().unwrap(),
            "--code-revision",
            label,
            "--out-dir",
            dir.to_str().unwrap(),
            "--reviewer-role",
            "Synthetic reviewer",
            "--against-digest",
            &review,
            "--json",
        ])
    };
    let (stale, code) = close("build B");
    assert_eq!(code, 8, "{stale}");
    assert!(!dir.exists());
    let (ok, code) = close("build A");
    assert_eq!(code, 0, "{ok}");
    assert!(ok.contains("sealed close' --expected-cert-digest"));
    let (again, code) = run(&[
        "recon",
        "run",
        "--replay-close",
        dir.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(code, 0, "{again}");
    assert_eq!(
        extract_json_str(&again, "review_target_digest"),
        Some(review)
    );
    assert_eq!(
        extract_json_str(&again, "code_revision").as_deref(),
        Some("build A")
    );
    assert_eq!(fs::read(path).unwrap().as_slice(), bytes);
    assert_ne!(
        run(&[
            "recon",
            "run",
            "--input",
            "tests/recon/gold_pack.toml",
            "--code-revision",
            "build A",
            "--json"
        ])
        .1,
        0
    );
    assert_eq!(
        run(&[
            "recon",
            "run",
            "--replay-close",
            ".",
            "--code-revision",
            "build A",
            "--json"
        ])
        .1,
        2
    );
}

#[test]
fn portable_close_recomputes_the_worksheet_even_when_both_records_agree() {
    let root = workspace_root();
    let work = std::env::temp_dir().join(format!("fmine_replay_{}", std::process::id()));
    fs::create_dir(&work).unwrap();
    let _guard = TempDirGuard(work.clone());
    let issued = work.join("issued");
    let (close, code) = fmine_cli::run(
        &[
            "recon",
            "close",
            "--input",
            "tests/recon/posterior_gb24.toml",
            "--out-dir",
            issued.to_str().unwrap(),
            "--allow-draft",
            "--code-revision",
            "synthetic-revision",
            "--json",
        ]
        .map(str::to_owned),
        &root,
    );
    assert_eq!(code, 0, "{close}");
    let pin = extract_json_str(&close, "fmt_cert_digest").unwrap();
    assert!(
        close.contains("--replay-close")
            && close.contains(&format!("--expected-cert-digest {pin}"))
    );
    let raw = fs::read(issued.join("recon_certificate.rcrt")).unwrap();
    let cert = ReconciliationCertificate::from_bytes(&raw).unwrap();
    let fmt = fs::read(issued.join("recon_certificate.cert")).unwrap();
    let locator = &cert.inputs[0].locator;
    let input = fs::read(issued.join("inputs").join(locator)).unwrap();
    // The recipient has only the records and the copied input. The original
    // worksheet path, the Markdown report and the issuer's workspace are absent.
    let copy = |name: &str, rcrt: &[u8], outer: &[u8], worksheet: &[u8]| {
        let dir = work.join(name);
        fs::create_dir_all(dir.join("inputs")).unwrap();
        fs::write(dir.join("recon_certificate.rcrt"), rcrt).unwrap();
        fs::write(dir.join("recon_certificate.cert"), outer).unwrap();
        fs::write(dir.join("inputs").join(locator), worksheet).unwrap();
        dir
    };
    let replay = |dir: &Path, extra: &[&str]| {
        let mut args = vec!["recon", "run", "--replay-close", "."];
        args.extend_from_slice(extra);
        fmine_cli::run(
            &args.into_iter().map(str::to_owned).collect::<Vec<_>>(),
            dir,
        )
    };
    let dir = copy("portable close", &raw, &fmt, &input);
    let args = ["--expected-cert-digest", pin.as_str(), "--json"];
    let (out, code) = replay(&dir, &args);
    assert_eq!(code, 0, "{out}");
    assert_eq!(replay(&dir, &args).0, out);
    assert!(out.contains(
        r#""integrity":"verified","calculation":"reproduced","expected_cert_digest":"matched""#
    ));
    assert!(out.contains(r#""status":"draft_unreviewed""#));
    assert!(out.contains(r#""recorded_code_revision":"synthetic-revision""#));
    assert_eq!(extract_json_str(&out, "fmt_cert_digest"), Some(pin));
    let (md, code) = replay(&dir, &["--format", "markdown"]);
    assert_eq!(code, 0, "{md}");
    assert!(md.contains("No independent certificate digest was supplied"));
    assert!(md.contains(r"mill\_stopped\_belt\_audit") && md.contains("FMINE-REF-104"));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    assert_eq!(fs::read(dir.join("recon_certificate.rcrt")).unwrap(), raw);
    assert_eq!(fs::read(dir.join("recon_certificate.cert")).unwrap(), fmt);
    assert_eq!(fs::read(dir.join("inputs").join(locator)).unwrap(), input);
    let incomplete = work.join("incomplete");
    fs::create_dir_all(incomplete.join("inputs")).unwrap();
    fs::write(incomplete.join("recon_certificate.rcrt"), &raw).unwrap();
    fs::write(incomplete.join("recon_certificate.cert"), &fmt).unwrap();
    let (missing, code) = replay(&incomplete, &["--json"]);
    assert_eq!(code, 5, "{missing}");
    assert!(missing.contains("FMINE-REF-506") && !missing.contains("reproduced"));
    assert!(
        fs::read_dir(incomplete.join("inputs"))
            .unwrap()
            .next()
            .is_none()
    );
    let refused = |dir: &Path, args: &[&str], reason: &str| {
        let (out, code) = replay(dir, args);
        assert_eq!(code, 8, "{out}");
        assert!(
            out.contains("FMINE-REF-505") && out.contains(reason),
            "{out}"
        );
        assert!(!out.contains("reproduced"));
    };
    refused(
        &dir,
        &["--expected-cert-digest", &"0".repeat(64), "--json"],
        "different close",
    );
    refused(
        &dir,
        &["--expected-cert-digest", "bad", "--json"],
        "64 hexadecimal",
    );
    let mut changed = input.clone();
    changed.push(b'\n');
    refused(
        &copy("changed", &raw, &fmt, &changed),
        &["--json"],
        "worksheet SHA-256",
    );
    let mut broken = raw.clone();
    broken[0] ^= 1;
    refused(
        &copy("broken", &broken, &fmt, &input),
        &["--json"],
        "invalid RCRT",
    );

    // A valid pair of newly sealed records can still disagree with the worksheet.
    let mut request = ReconciliationCertificateRequest {
        period_id: cert.period_id.clone(),
        site_id: cert.site_id.clone(),
        evidence_cut_id: cert.evidence_cut_id.clone(),
        error_model_version: cert.error_model_version.clone(),
        code_revision: cert.code_revision.clone(),
        determinism_class: cert.determinism_class,
        seed_root: cert.seed_root,
        ledger_anchor: cert.ledger_anchor.clone(),
        inputs: cert.inputs.clone(),
        parity_notes: cert.parity_notes.clone(),
        balance: cert.balance.clone(),
        posteriors: cert.posteriors.clone(),
        identifiability: cert.identifiability.clone(),
        forecast_scores: cert.forecast_scores.clone(),
        attestation: AttestationStatus::ReviewedAgainst {
            reviewer_role: "Synthetic reviewer".into(),
            against_digest_hex: "0".repeat(64),
        },
        require_admitted_balance: true,
    };
    let stale = ReconciliationCertificate::build(request.clone()).unwrap();
    let stale_fmt = stale.to_fmt_cert_1().unwrap().to_bytes().unwrap();
    refused(
        &copy("swapped", &raw, &stale_fmt, &input),
        &["--json"],
        "FMT-CERT-1 does not match",
    );
    refused(
        &copy("stale", &stale.to_bytes(), &stale_fmt, &input),
        &["--json"],
        "recorded review",
    );
    request.attestation = AttestationStatus::DraftUnreviewed;
    request.identifiability.refused_pairs[0].net_voi_usd = fmine_units::Qty::new(1.0);
    let altered = ReconciliationCertificate::build(request).unwrap();
    let altered_fmt = altered.to_fmt_cert_1().unwrap().to_bytes().unwrap();
    let wrong = copy("arithmetic", &altered.to_bytes(), &altered_fmt, &input);
    let (_, code) = run_verify_cli(
        &[
            "cert",
            wrong.join("recon_certificate.cert").to_str().unwrap(),
            "--inputs-dir",
            wrong.join("inputs").to_str().unwrap(),
        ]
        .map(str::to_owned),
    );
    assert_eq!(code, 0, "the independent file integrity check must succeed");
    refused(&wrong, &["--json"], "recalculated close differs");
}

#[test]
fn test_bd162_recon_run_and_attested_close_verified_by_fmine_verify() {
    let root = workspace_root();
    let work = std::env::temp_dir().join(format!("fmine_bd162_e2e_{}", std::process::id()));
    let _guard = TempDirGuard(work.clone());
    fs::create_dir_all(&work).expect("create temp dir");

    // 1. Existing matched-cohort `fmine recon run` remains green and backwards-compatible.
    let (mc_out, mc_code) = fmine_cli::run(
        &[
            "recon".to_string(),
            "run".to_string(),
            "--input".to_string(),
            "tests/recon/matched_cohorts.toml".to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_eq!(mc_code, 0, "matched-cohort recon run failed: {mc_out}");
    assert!(mc_out.contains("fmine.matched-cohort-result.v1"));

    // 2. Posterior `fmine recon run` on GB-24 + GB-25 fixture computes exact WLS + F2 + VOI and
    //    emits a replay-stable `review_target_digest` without writing files.
    let (run_a, code_a) = fmine_cli::run(
        &[
            "recon".to_string(),
            "run".to_string(),
            "--input".to_string(),
            "tests/recon/posterior_gb24.toml".to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_eq!(code_a, 0, "posterior recon run failed: {run_a}");
    assert!(run_a.contains("fmine.recon-posterior-result.v1"));
    assert!(run_a.contains("\"disposition\":\"admit\""));
    assert!(run_a.contains("\"refusal_code\":\"FMINE-REF-104\""));
    assert!(run_a.contains("mill_stopped_belt_audit"));
    assert!(run_a.contains("\"reserve_disclosure_claim\":false"));

    let (run_b, code_b) = fmine_cli::run(
        &[
            "recon".to_string(),
            "run".to_string(),
            "--input".to_string(),
            "tests/recon/posterior_gb24.toml".to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_eq!(code_b, 0);
    assert_eq!(run_a, run_b, "posterior recon run must be byte-identical");

    let review_digest =
        extract_json_str(&run_a, "review_target_digest").expect("review_target_digest in JSON");
    assert_eq!(review_digest.len(), 64);

    // 3. `fmine recon close` with stale/wrong `--against-digest` refuses with FMINE-REF-505 (exit 8)
    //    and writes ZERO files.
    let bad_digest_dir = work.join("close_bad_digest");
    let (bad_out, bad_code) = fmine_cli::run(
        &[
            "recon".to_string(),
            "close".to_string(),
            "--input".to_string(),
            "tests/recon/posterior_gb24.toml".to_string(),
            "--out-dir".to_string(),
            bad_digest_dir.to_string_lossy().to_string(),
            "--reviewer-role".to_string(),
            "Site Metallurgical Accountant".to_string(),
            "--against-digest".to_string(),
            "0".repeat(64),
            "--json".to_string(),
        ],
        &root,
    );
    assert_eq!(bad_code, 8, "stale digest must exit 8: {bad_out}");
    assert!(bad_out.contains("FMINE-REF-505"));
    assert!(
        !bad_digest_dir.exists(),
        "refused close must write no files"
    );

    // 4. `fmine recon close` with exact reviewed digest seals RCRT + FMT-CERT-1 + input closure.
    let close_dir = work.join("close_ok");
    let (close_out, close_code) = fmine_cli::run(
        &[
            "recon".to_string(),
            "close".to_string(),
            "--input".to_string(),
            "tests/recon/posterior_gb24.toml".to_string(),
            "--out-dir".to_string(),
            close_dir.to_string_lossy().to_string(),
            "--reviewer-role".to_string(),
            "Site Metallurgical Accountant".to_string(),
            "--against-digest".to_string(),
            review_digest.clone(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_eq!(close_code, 0, "attested recon close failed: {close_out}");
    assert!(close_out.contains("fmine.recon-close-result.v1"));
    assert!(close_out.contains("\"status\":\"reviewed_against\""));

    let rcrt_path = close_dir.join("recon_certificate.rcrt");
    let cert_path = close_dir.join("recon_certificate.cert");
    let inputs_dir = close_dir.join("inputs");
    assert!(rcrt_path.exists());
    assert!(cert_path.exists());
    assert!(close_dir.join("recon_certificate.md").exists());

    // Decode RCRT directly and confirm attestation & INV-002 flags.
    let decoded = ReconciliationCertificate::from_bytes(&fs::read(&rcrt_path).expect("read rcrt"))
        .expect("decode RCRT");
    assert!(!decoded.reserve_disclosure_claim());
    assert!(!decoded.execution_authorized());
    assert!(!decoded.geotechnical_signoff());
    assert!(!decoded.regulatory_compliance_claim());
    assert_eq!(
        decoded.attestation,
        AttestationStatus::ReviewedAgainst {
            reviewer_role: "Site Metallurgical Accountant".to_string(),
            against_digest_hex: review_digest.clone(),
        }
    );

    // 5. Offline `fmine-verify cert <cert> --inputs-dir <inputs>` exits 0!
    let (ver_ok, ver_code) = run_verify_cli(&[
        "cert".to_string(),
        cert_path.to_string_lossy().to_string(),
        "--inputs-dir".to_string(),
        inputs_dir.to_string_lossy().to_string(),
    ]);
    assert_eq!(
        ver_code, 0,
        "fmine-verify must accept closed cert: {ver_ok}"
    );
    assert!(ver_ok.contains("\"status\":\"verified\""));
    assert!(ver_ok.contains("\"subject_kind\":\"touchstone_reconciliation\""));

    // 6. Append-only protection: re-closing into the same --out-dir refuses.
    let (dup_out, dup_code) = fmine_cli::run(
        &[
            "recon".to_string(),
            "close".to_string(),
            "--input".to_string(),
            "tests/recon/posterior_gb24.toml".to_string(),
            "--out-dir".to_string(),
            close_dir.to_string_lossy().to_string(),
            "--reviewer-role".to_string(),
            "Site Metallurgical Accountant".to_string(),
            "--against-digest".to_string(),
            review_digest,
            "--json".to_string(),
        ],
        &root,
    );
    assert_ne!(dup_code, 0, "overwrite must refuse: {dup_out}");
    assert!(dup_out.contains("FMINE-REF-506"));

    // 7. Single-bit tamper of the sealed FMT-CERT-1 exits 8 (FMINE-REF-505).
    let tampered_path = work.join("tampered.cert");
    let mut bytes = fs::read(&cert_path).expect("read cert");
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x01;
    fs::write(&tampered_path, &bytes).expect("write tampered");
    let (ver_bad, ver_bad_code) = run_verify_cli(&[
        "cert".to_string(),
        tampered_path.to_string_lossy().to_string(),
    ]);
    assert_eq!(ver_bad_code, 8, "tampered cert must exit 8: {ver_bad}");
    assert!(ver_bad.contains("FMINE-REF-505"));

    // 8. INV-005 gross-error period: `recon close` refuses with FMINE-REF-101 (exit 3) and writes ZERO files.
    let bad_meas_toml = fs::read_to_string(root.join("tests/recon/posterior_gb24.toml"))
        .expect("read fixture")
        .replace("observed = \"1000000\"", "observed = \"1250000\""); // +250kt gross error (> 7 sigma)!
    let ge_input = work.join("gross_error.toml");
    fs::write(&ge_input, &bad_meas_toml).expect("write gross error input");
    let ge_out_dir = work.join("close_gross_error");
    let (ge_out, ge_code) = fmine_cli::run(
        &[
            "recon".to_string(),
            "close".to_string(),
            "--input".to_string(),
            ge_input.to_string_lossy().to_string(),
            "--out-dir".to_string(),
            ge_out_dir.to_string_lossy().to_string(),
            "--allow-draft".to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_eq!(
        ge_code, 3,
        "gross-error close must exit 3 (FMINE-REF-101): {ge_out}"
    );
    assert!(ge_out.contains("FMINE-REF-101"));
    assert!(
        !ge_out_dir.exists(),
        "gross-error refusal must write zero files"
    );

    // 9. Guard G-TOUCH-1: direct grade channel refuses with FMINE-REF-103.
    let grade_toml = fs::read_to_string(root.join("tests/recon/posterior_gb24.toml"))
        .expect("read fixture")
        .replacen("channel = \"dry_mass\"", "channel = \"grade\"", 1);
    let grade_input = work.join("grade_refuse.toml");
    fs::write(&grade_input, &grade_toml).expect("write grade input");
    let (gr_out, gr_code) = fmine_cli::run(
        &[
            "recon".to_string(),
            "run".to_string(),
            "--input".to_string(),
            grade_input.to_string_lossy().to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_ne!(gr_code, 0);
    assert!(
        gr_out.contains("FMINE-REF-103"),
        "G-TOUCH-1 must return FMINE-REF-103: {gr_out}"
    );

    // 10. Guard G-TOUCH-4: empty F-factor definition_version refuses with FMINE-REF-107.
    let no_ver_toml = fs::read_to_string(root.join("tests/recon/posterior_gb24.toml"))
        .expect("read fixture")
        .replace("definition_version = \"v1.0\"", "definition_version = \"\"");
    let no_ver_input = work.join("no_ff_ver.toml");
    fs::write(&no_ver_input, &no_ver_toml).expect("write no_ver input");
    let (nv_out, nv_code) = fmine_cli::run(
        &[
            "recon".to_string(),
            "run".to_string(),
            "--input".to_string(),
            no_ver_input.to_string_lossy().to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_ne!(nv_code, 0);
    assert!(
        nv_out.contains("FMINE-REF-107"),
        "G-TOUCH-4 must return FMINE-REF-107: {nv_out}"
    );

    // 11. Duplicate terms in a constraint, period_index overflow, and long site/period filenames.
    let base_recon =
        fs::read_to_string(root.join("tests/recon/posterior_gb24.toml")).expect("read fixture");
    let dup_terms_toml = base_recon.replace(
        "terms = \"truck_tonnes:1,mill_tonnes:-1,stockpile_delta:-1\"",
        "terms = \"truck_tonnes:1,truck_tonnes:-1,mill_tonnes:-1\"",
    );
    assert_ne!(dup_terms_toml, base_recon, "fixture replacement must apply");
    let dup_terms_path = work.join("dup_terms.toml");
    fs::write(&dup_terms_path, &dup_terms_toml).expect("write dup_terms");
    let (dt_out, dt_code) = fmine_cli::run(
        &[
            "recon".to_string(),
            "run".to_string(),
            "--input".to_string(),
            dup_terms_path.to_string_lossy().to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_ne!(dt_code, 0, "duplicate terms must refuse: {dt_out}");
    assert!(dt_out.contains("FMINE-REF-506"));

    // period_index exceeding u32::MAX must refuse cleanly (no silent `as u32` truncation).
    let overflow_period_toml = base_recon.replace(
        "label = \"f2_monthly_gap\"",
        "label = \"f2_monthly_gap\"\nperiod_index = \"4294967296\"",
    );
    assert_ne!(overflow_period_toml, base_recon);
    let op_path = work.join("overflow_period.toml");
    fs::write(&op_path, &overflow_period_toml).expect("write overflow_period");
    let (op_out, op_code) = fmine_cli::run(
        &[
            "recon".to_string(),
            "run".to_string(),
            "--input".to_string(),
            op_path.to_string_lossy().to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_ne!(op_code, 0, "period_index > u32::MAX must refuse: {op_out}");
    assert!(op_out.contains("FMINE-REF-506"));

    // Long site and period names produce a bounded input_locator that closes & verifies cleanly.
    let long_site = "S".repeat(200);
    let long_period = "P".repeat(200);
    let long_toml = base_recon
        .replace(
            "site = \"synthetic_cu_au_01\"",
            &format!("site = \"{long_site}\""),
        )
        .replace(
            "period = \"2026Q1\"",
            &format!("period = \"{long_period}\""),
        );
    assert_ne!(long_toml, base_recon);
    let long_path = work.join("long_names.toml");
    fs::write(&long_path, &long_toml).expect("write long_names");
    let long_close_dir = work.join("close_long_names");
    let (lc_out, lc_code) = fmine_cli::run(
        &[
            "recon".to_string(),
            "close".to_string(),
            "--input".to_string(),
            long_path.to_string_lossy().to_string(),
            "--out-dir".to_string(),
            long_close_dir.to_string_lossy().to_string(),
            "--allow-draft".to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_eq!(lc_code, 0, "long site/period close must succeed: {lc_out}");
    let (lv_out, lv_code) = run_verify_cli(&[
        "cert".to_string(),
        long_close_dir
            .join("recon_certificate.cert")
            .to_string_lossy()
            .to_string(),
        "--inputs-dir".to_string(),
        long_close_dir.join("inputs").to_string_lossy().to_string(),
    ]);
    assert_eq!(
        lv_code, 0,
        "fmine-verify must verify bounded long-name cert: {lv_out}"
    );
}

#[test]
fn test_bd174_cli_drill_verify_index_renders_deterministically() {
    let root = workspace_root();
    let (json_a, code_a) = fmine_cli::run(
        &[
            "drill".to_string(),
            "verify-index".to_string(),
            "--input".to_string(),
            "tests/drill/data_verification_index.toml".to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_eq!(code_a, 0, "drill verify-index --json failed: {json_a}");
    assert!(json_a.contains("fmine.data-verification-index-result.v1"));
    assert!(json_a.contains("DRAFT STANDARD"));
    assert!(json_a.contains("GAP-RULES-ONLY-2010-2015-LEGACY"));
    assert!(json_a.contains("GAP-DENSITY-LAB-CHECK-E382"));
    assert!(json_a.contains("GAP-DENSITY-GRID-E383"));
    assert!(json_a.contains("FIND-E164-DQO"));
    assert!(json_a.contains("\"reserve_disclosure_claim\":false"));

    let (json_b, code_b) = fmine_cli::run(
        &[
            "drill".to_string(),
            "verify-index".to_string(),
            "--input".to_string(),
            "tests/drill/data_verification_index.toml".to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_eq!(code_b, 0);
    assert_eq!(json_a, json_b, "drill verify-index must be byte-identical");

    let (human, code_h) = fmine_cli::run(
        &[
            "drill".to_string(),
            "verify-index".to_string(),
            "--input".to_string(),
            "tests/drill/data_verification_index.toml".to_string(),
            "--format".to_string(),
            "markdown".to_string(),
        ],
        &root,
    );
    assert_eq!(code_h, 0, "drill verify-index human render failed: {human}");
    assert!(human.contains("## Item 10"));
    assert!(human.contains("## Item 11"));
    assert!(human.contains("## Item 12"));
    assert!(human.contains("## Item 14"));
    assert!(human.contains("DRAFT STANDARD — NOT IN FORCE"));
    assert!(human.contains("FIND-E164-DQO"));
    assert!(human.contains("ALS-Primary"));

    // Underflowing float token ("1e-400") and duplicate original_refs must refuse cleanly.
    let work = std::env::temp_dir().join(format!("fmine_bd174_e2e_{}", std::process::id()));
    let _guard = TempDirGuard(work.clone());
    fs::create_dir_all(&work).expect("create temp dir");

    let base = fs::read_to_string(root.join("tests/drill/data_verification_index.toml"))
        .expect("read verify-index fixture");
    let underflow_toml = base.replace("cv_avr_pct = \"6.4\"", "cv_avr_pct = \"1e-400\"");
    assert_ne!(underflow_toml, base, "cv_avr_pct replacement must apply");
    let uf_path = work.join("underflow.toml");
    fs::write(&uf_path, &underflow_toml).expect("write underflow");
    let (uf_out, uf_code) = fmine_cli::run(
        &[
            "drill".to_string(),
            "verify-index".to_string(),
            "--input".to_string(),
            uf_path.to_string_lossy().to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_ne!(uf_code, 0, "underflowing float must refuse: {uf_out}");
    assert!(uf_out.contains("FMINE-REF-208"), "got: {uf_out}");

    let dup_ref_toml = base.replace(
        "original_refs = \"CERT-ALS-2026-001,SURV-GYRO-2026\"",
        "original_refs = \"CERT-ALS-2026-001,CERT-ALS-2026-001\"",
    );
    assert_ne!(dup_ref_toml, base, "original_refs replacement must apply");
    let dr_path = work.join("dup_ref.toml");
    fs::write(&dr_path, &dup_ref_toml).expect("write dup_ref");
    let (dr_out, dr_code) = fmine_cli::run(
        &[
            "drill".to_string(),
            "verify-index".to_string(),
            "--input".to_string(),
            dr_path.to_string_lossy().to_string(),
            "--json".to_string(),
        ],
        &root,
    );
    assert_ne!(dr_code, 0, "duplicate original_refs must refuse: {dr_out}");
    assert!(dr_out.contains("FMINE-REF-208"), "got: {dr_out}");
}
