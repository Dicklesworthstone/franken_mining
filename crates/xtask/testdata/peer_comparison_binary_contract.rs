// Cargo supplies the executable path for the fmine-cli integration target in every profile.
include!("peer_comparison_fixture.rs");

#[test]
fn produced_cost_peer_binary_preserves_basis_and_refuses_mixed_sales() {
    let binary = env!("CARGO_BIN_EXE_fmine");
    for metric in [
        Metric::Aisc,
        Metric::GoldTcc,
        Metric::CopperC1,
        Metric::CopperAisc,
    ] {
        let fixture = Fixture::new_metric(metric);
        for issuer in ISSUERS {
            fixture.change_rows(issuer, "denominator=sold", "denominator=produced");
        }
        let result = fixture.ok();
        assert!(result.payload_json.contains("\"denominator\":\"produced\""));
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
