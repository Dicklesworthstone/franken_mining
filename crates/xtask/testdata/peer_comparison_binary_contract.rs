// Cargo supplies the executable path for the fmine-cli integration target in every profile.
include!("peer_comparison_fixture.rs");

#[test]
fn produced_cost_peer_binary_renders_basis_and_the_complete_mixed_basis_refusal() {
    let binary = env!("CARGO_BIN_EXE_fmine");
    for metric in [Metric::CopperC1, Metric::GoldTcc] {
        let fixture = Fixture::new_metric(metric);
        for issuer in ISSUERS {
            fixture.change_rows(issuer, "denominator=sold", "denominator=produced");
        }
        let result = fixture.ok();
        let markdown = result.rendered_markdown.as_ref().unwrap();
        assert!(markdown.contains("- denominator: produced"));
        assert!(markdown.contains(metric.unit()));
        for (format, expected) in [
            ("json", result.to_json()),
            ("markdown", markdown.to_string()),
        ] {
            let output = std::process::Command::new(binary)
                .args(fixture.args())
                .args(["--format", format, "--workspace"])
                .arg(&fixture.root)
                .output()
                .unwrap();
            assert_eq!(
                output.status.code(),
                Some(0),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                format!("{expected}\n")
            );
        }
        fixture.change_rows("peer_d", "denominator=produced", "denominator=sold");
        let refused = fixture.invoke();
        assert_eq!(refused.refusal.as_ref().unwrap().code, "FMINE-REF-105");
        let output = std::process::Command::new(binary)
            .args(fixture.args())
            .arg("--workspace")
            .arg(&fixture.root)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(i32::from(refused.exit_code)));
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{}\n", refused.to_json())
        );
    }
}

#[test]
fn copper_peer_binary_matches_library_json_markdown_and_refusals() {
    let binary = env!("CARGO_BIN_EXE_fmine");
    for metric in [
        Metric::CopperProduction,
        Metric::CopperC1,
        Metric::CopperAisc,
    ] {
        let fixture = Fixture::new_metric(metric);
        let result = fixture.ok();
        for (format, expected) in [
            ("json", result.to_json()),
            ("markdown", result.rendered_markdown.unwrap()),
        ] {
            let output = std::process::Command::new(binary)
                .args(fixture.args())
                .args(["--format", format, "--workspace"])
                .arg(&fixture.root)
                .output()
                .unwrap();
            assert_eq!(
                output.status.code(),
                Some(0),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                format!("{expected}\n")
            );
        }
        fixture.change_rows("peer_d", "metal=copper", "metal=gold");
        let refused = fixture.invoke();
        let output = std::process::Command::new(binary)
            .args(fixture.args())
            .arg("--workspace")
            .arg(&fixture.root)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(i32::from(refused.exit_code)));
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{}\n", refused.to_json())
        );
    }
}

#[test]
fn capital_peer_binary_preserves_amounts_and_refuses_changed_timing() {
    let binary = env!("CARGO_BIN_EXE_fmine");
    for metric in [
        Metric::CapexTotal,
        Metric::CapexSustaining,
        Metric::CapexProject,
    ] {
        let fixture = Fixture::new_metric(metric);
        fixture.write_rows("peer_a", "-1.25", &["reader_a", "reader_b"]);
        let result = fixture.ok();
        for (format, expected) in [
            ("json", result.to_json()),
            ("markdown", result.rendered_markdown.unwrap()),
        ] {
            let output = std::process::Command::new(binary)
                .args(fixture.args())
                .args(["--format", format, "--workspace"])
                .arg(&fixture.root)
                .output()
                .unwrap();
            assert_eq!(
                output.status.code(),
                Some(0),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                format!("{expected}\n")
            );
        }
        fixture.change_rows("peer_d", "timing=cash", "timing=accrual");
        let refused = fixture.invoke();
        assert_ne!(refused.exit_code, 0);
        let output = std::process::Command::new(binary)
            .args(fixture.args())
            .arg("--workspace")
            .arg(&fixture.root)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(i32::from(refused.exit_code)));
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{}\n", refused.to_json())
        );
    }
}

#[test]
fn e2e_compare_script_runs_synthetic_claims_ranks_and_refusals_against_binary() {
    struct RemoveOnDrop(PathBuf);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    let binary = env!("CARGO_BIN_EXE_fmine");
    let workspace_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root");
    let script = workspace_root.join("scripts/e2e/compare.sh");
    let log_guard = RemoveOnDrop(std::env::temp_dir().join(format!(
        "fmine-compare-e2e-log-{}-{}.ndjson",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let output = std::process::Command::new("bash")
        .arg(&script)
        .env("FMINE_BIN", binary)
        .env("FMINE_COMPARE_LOG", &log_guard.0)
        .output()
        .expect("execute scripts/e2e/compare.sh");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let log_text = fs::read_to_string(&log_guard.0).unwrap_or_default();
    assert!(
        output.status.success(),
        "scripts/e2e/compare.sh failed: status={:?}\nstdout={stdout}\nstderr={stderr}",
        output.status.code()
    );
    assert!(
        stdout.contains("\"script\":\"scripts/e2e/compare.sh\"")
            && stdout.contains("\"status\":\"ok\""),
        "unexpected summary stdout: {stdout}"
    );
    let ndjson_lines: Vec<&str> = log_text.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(
        ndjson_lines.len(),
        10,
        "expected 4 peer_rank + 4 claim_check + 2 refusal_check NDJSON lines, got:\n{log_text}"
    );
    assert!(log_text.contains("\"verdict\": \"indeterminate\""));
    assert!(log_text.contains("\"verdict\": \"supported\""));
    assert!(log_text.contains("\"verdict\": \"unsupported\""));
    assert!(log_text.contains("\"refusal_code\": \"FMINE-REF-105\""));
    assert!(log_text.contains("\"refusal_code\": \"FMINE-REF-104\""));
}
