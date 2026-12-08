use std::path::Path;

use fmine_core::hash::sha256;

const EXAMPLE: &str = include_str!("../../../tests/recon/matched_cohorts.toml");

#[test]
fn matched_cohort_command_reports_hidden_grade_loss_and_boundary_control() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut args = [
        "recon",
        "run",
        "--input",
        "tests/recon/matched_cohorts.toml",
    ]
    .map(String::from)
    .to_vec();
    let (json, status) = fmine_cli::run(&args, &root);
    assert_eq!(status, 0, "{json}");
    assert!(json.contains(&format!("\"sha256\":\"{}\"", sha256(EXAMPLE.as_bytes()))));
    assert!(json.contains("\"review_count\":2"));
    assert!(json.contains("\"dry_tonnes_delta\":\"200/1\",\"contained_metal_kg_delta\":\"2500/1\",\"tonnes_ratio\":null,\"grade_ratio\":null,\"metal_ratio\":null,\"finding\":\"unplanned_movement\",\"review\":true"));
    assert!(json.contains("\"tonnes_ratio\":\"6/5\",\"grade_ratio\":\"5/6\",\"metal_ratio\":\"1/1\",\"finding\":\"masked_within_metal_tolerance\""));
    assert!(json.contains("\"tonnes_ratio\":\"19/20\",\"grade_ratio\":\"1/1\",\"metal_ratio\":\"19/20\",\"finding\":\"within_tolerance\""));
    for split in [
        r#""metal_split":{"status":"computed","from_dry_tonnes_kg":"5500/3","from_grade_kg":"-5500/3"}"#,
        r#""metal_split":{"status":"computed","from_dry_tonnes_kg":"-500/1","from_grade_kg":"0/1"}"#,
        r#""metal_split":{"status":"undefined_grade","from_dry_tonnes_kg":null,"from_grade_kg":null}"#,
    ] {
        assert!(json.contains(split), "{json}");
    }
    args.extend(["--format".into(), "markdown".into()]);
    let (report, status) = fmine_cli::run(&args, &root);
    assert_eq!(status, 0, "{report}");
    assert!(report.contains("120.00% | 83.33% | 100.00% | masked within metal tolerance"));
    assert!(report.contains("2 of 3 cohorts need review"));
    assert!(
        report.contains("unplanned movement | 200/1 | 2500/1 | undefined grade | undefined grade")
    );
    assert!(report.contains("masked within metal tolerance | 200/1 | 0/1 | 5500/3 | -5500/3"));
    assert!(report.contains(&sha256(EXAMPLE.as_bytes()).to_string()));
}

mod posterior_controls {
    use fmine_core::hash::sha256;
    use fmine_io::omf::json::{Json, parse};
    use std::path::Path;
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    const MODEL: &str = include_str!("../../../tests/recon/bias_power.toml");
    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn run(model: &str, format: &str) -> (i32, String) {
        let root = std::env::temp_dir().join(format!(
            "fmine-power-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("balance.toml"), model).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_fmine"))
            .args(["recon", "run", "--input", "balance.toml", "--workspace"])
            .arg(&root)
            .args(["--format", format])
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(root);
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8(output.stdout).unwrap(),
        )
    }
    fn number(row: &Json, key: &str) -> f64 {
        row.get(key).and_then(Json::f64).unwrap()
    }

    #[test]
    fn bias_power_scenarios_report_independent_quarter_and_common_mode_control() {
        let (code, output) = run(MODEL, "json");
        assert_eq!(code, 0, "{output}");
        let doc = parse(output.as_bytes()).unwrap();
        let payload = doc.get("payload").unwrap();
        assert_eq!(
            payload
                .get("balance")
                .unwrap()
                .get("disposition")
                .unwrap()
                .as_str(),
            Some("admit")
        );
        assert_eq!(
            payload
                .get("source")
                .unwrap()
                .get("sha256")
                .unwrap()
                .as_str()
                .unwrap(),
            sha256(MODEL.as_bytes()).to_string()
        );
        let rows = payload.get("bias_scenarios").unwrap().as_array().unwrap();
        assert_eq!(rows.len(), 3);
        // Independent oracle for one Gaussian conservation residual with variance 20² + 30².
        // Under shift d the two-sided global test is |N(sqrt(P) d / sqrt(1300), 1)| > 1.959964.
        for (row, (id, lambda, power)) in rows.iter().zip([
            ("receipt-month", 25.0 / 13.0, 0.2836589513991861),
            ("receipt-quarter", 75.0 / 13.0, 0.670746764634415),
            ("shared-bias", 0.0, 0.05),
        ]) {
            assert_eq!(row.get("id").unwrap().as_str(), Some(id));
            assert!((number(row, "global_noncentrality") - lambda).abs() < 1e-10);
            assert!((number(row, "global_power") - power).abs() < 2e-5);
            let tests = row
                .get("measurement_tests")
                .and_then(Json::as_array)
                .unwrap();
            assert_eq!(tests.len(), 2);
            assert!(tests.iter().all(|t| number(t, "power") < power));
        }
        let shift = &rows[1].get("shifts").unwrap().as_array().unwrap()[0];
        assert_eq!(number(shift, "channel_delta"), 50.0);
        let (code, markdown) = run(MODEL, "markdown");
        assert_eq!(code, 0, "{markdown}");
        assert!(markdown.contains("67.07% over 3 independent period(s)"));
        assert!(markdown.contains("Global rejection probability 5.00%"));
        assert!(markdown.contains("percent_of_observed"));
    }

    #[test]
    fn bias_power_refuses_wrong_variables_duplicates_and_overflow() {
        let cases = [
            (
                MODEL.replace("receipt:5\"", "missing:5\""),
                "unknown variable",
            ),
            (
                MODEL.replace("receipt:5\"", "receipt:3,receipt:2\""),
                "duplicate variable",
            ),
            (
                MODEL.replace("receipt-quarter", "receipt-month"),
                "duplicate bias_scenario",
            ),
            (
                MODEL.replace("independent_periods = \"3\"", "independent_periods = \"0\""),
                "must be >= 1",
            ),
            (
                MODEL.replace("observed = \"1000\"", "observed = \"0\""),
                "zero observed basis",
            ),
            (
                MODEL.replace("receipt:5\"", "receipt:1e200\""),
                "FMINE-REF-207",
            ),
        ];
        for (model, reason) in cases {
            let (code, msg) = run(&model, "json");
            assert_ne!(code, 0, "{msg}");
            assert!(msg.contains(reason), "{reason}: {msg}");
        }
        // Compatibility of worksheets without prospective scenarios.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let old = std::fs::read_to_string(root.join("tests/recon/posterior_gb24.toml")).unwrap();
        let (code, msg) = run(&old, "json");
        assert_eq!(code, 0, "{msg}");
        assert!(msg.contains("\"bias_scenarios\":[]"));
    }
    #[test]
    fn weak_denominators_and_mixed_channels_withhold_only_affected_factors_and_block_close() {
        let base = MODEL.split("[[bias_scenario]]").next().unwrap();
        let model = format!(
            r#"{base}
[[variable]]
id = "small"
channel = "dry_mass"
observed = "1"
std_dev = "1"
[[variable]]
id = "water"
channel = "water_mass"
observed = "4"
std_dev = "1"
[[f_factor]]
registry_key = "site:transferred"
definition_version = "v1"
numerator = "receipt"
denominator = "dispatch"
[[f_factor]]
registry_key = "site:weak"
definition_version = "v1"
numerator = "receipt"
denominator = "small"
"#
        );
        let bad_units = r#"
[[f_factor]]
registry_key = "site:mixed"
definition_version = "v1"
numerator = "water"
denominator = "dispatch"
"#;
        let mixed = format!("{model}{bad_units}");
        let (code, msg) = run(&mixed, "json");
        assert_eq!(code, 0, "{msg}");
        let report = parse(msg.as_bytes()).unwrap();
        let payload = report.get("payload").unwrap();
        assert_eq!(payload.get("review_target_digest"), Some(&Json::Null));
        assert_eq!(
            payload.get("factor_interval_method").unwrap().as_str(),
            Some("fieller_gaussian_contrast")
        );
        let factors = payload.get("f_factors").unwrap().as_array().unwrap();
        assert_eq!(factors.len(), 1);
        assert!((number(&factors[0], "mean") - 1.0).abs() < 1e-12);
        let withheld = payload.get("refused_factors").unwrap().as_array().unwrap();
        assert_eq!(withheld.len(), 2);
        assert_eq!(
            withheld[0].get("refusal_code").unwrap().as_str(),
            Some("FMINE-REF-202")
        );
        assert_eq!(
            withheld[1].get("refusal_code").unwrap().as_str(),
            Some("FMINE-REF-107")
        );
        let (_, md) = run(&mixed, "markdown");
        assert!(md.contains("90.00%") && md.contains("site:weak") && md.contains("site:mixed"));
        let (code, msg) = run(
            &model.replace("confidence_level = \"0.90\"", "confidence_level = \"0.50\""),
            "json",
        );
        assert_eq!(code, 0, "{msg}");
        let lower_confidence = parse(msg.as_bytes()).unwrap();
        let accepted = lower_confidence.get("payload").unwrap();
        assert_eq!(
            accepted.get("f_factors").unwrap().as_array().unwrap().len(),
            2
        );
        assert!(
            accepted
                .get("review_target_digest")
                .and_then(Json::as_str)
                .is_some()
        );
        let dir =
            std::env::temp_dir().join(format!("fmine-withheld-factor-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("worksheet.toml"), &mixed).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_fmine"))
            .args([
                "recon",
                "close",
                "--input",
                "worksheet.toml",
                "--out-dir",
                "close",
                "--allow-draft",
                "--workspace",
            ])
            .arg(&dir)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8(output.stdout)
                .unwrap()
                .contains("FMINE-REF-202")
        );
        assert!(!dir.join("close").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
