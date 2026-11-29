//! Known-answer binary replay of the synthetic Bullion worksheet.

use fmine_io::omf::json::{Json, parse};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

struct TempWorksheet(PathBuf);

impl Drop for TempWorksheet {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn run(args: &[&str]) -> std::io::Result<std::process::Output> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    Command::new(env!("CARGO_BIN_EXE_fmine"))
        .current_dir(root)
        .args(args)
        .output()
}

#[test]
fn stock_value_reports_exact_reclaim_headroom_from_bound_worksheet()
-> Result<(), Box<dyn std::error::Error>> {
    let args = [
        "metrics",
        "stock-value",
        "--input",
        "tests/stocks/reclaim_value.toml",
        "--json",
    ];
    let output = run(&args)?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let replay = run(&args)?;
    assert!(replay.status.success());
    assert_eq!(output.stdout, replay.stdout);
    let json = String::from_utf8(output.stdout)?;
    let sha = fmine_core::hash::sha256(include_bytes!("../../../tests/stocks/reclaim_value.toml"));
    // DESIGN: 4 kg at 74% recovery and USD 400/kg, less USD 210 of fixed costs.
    for expected in [
        r#""verb":"metrics stock-value""#,
        r#""minor_per_usd":10000"#,
        r#""element":"Au""#,
        r#""closing_cost_minor":"26700000""#,
        r#""issued_cost_minor":"3300000""#,
        r#""id":"pile","carrying_minor":"9900000""#,
        r#""nrv_minor":"9740000","headroom_minor":"-160000""#,
        r#""nrv_minor":["1017499998/125","1417500002/125"],"headroom_minor":["-220000002/125","180000002/125"]"#,
        r#""expected_fraction":"37/50""#,
        r#""reclaim_at_ns":"1795651200000000000""#,
        r#""id":"earlier","account":"pile","reclaim_at_ns":"1793923200000000000","delta_nrv_minor":"640000""#,
        r#""id":"one-hour-later","account":"pile","reclaim_at_ns":"1795654800000000000","delta_nrv_minor":"-166666/125""#,
        r#""confidentiality":"internal""#,
        &format!(r#""sha256":"{sha}""#),
    ] {
        assert!(json.contains(expected), "missing {expected} in {json}");
    }
    Ok(())
}

#[test]
fn stock_value_markdown_and_robot_docs_expose_the_operator_path()
-> Result<(), Box<dyn std::error::Error>> {
    let report = run(&[
        "metrics",
        "stock-value",
        "--input",
        "tests/stocks/reclaim_value.toml",
        "--format",
        "markdown",
    ])?;
    assert!(report.status.success());
    let report = String::from_utf8(report.stdout)?;
    assert!(report.contains(
        "| pile | 990 | 974 | -16 | -176.0000016 to 144.0000016 | 2026-11-26T00:00:00Z |"
    ));
    assert!(report.contains("| earlier | pile | 2026-11-06T00:00:00Z | 1038 | 64 | 48 |"));
    assert!(report.contains(
        "| one-hour-later | pile | 2026-11-26T01:00:00Z | 973.8666672 | -0.1333328 | -16.1333328 |"
    ));
    assert!(report.contains("Source SHA-256"));
    let docs = run(&["robot-docs", "--json"])?;
    assert!(docs.status.success());
    let docs = String::from_utf8(docs.stdout)?;
    assert!(docs.contains(r#""stock_valuation":{"schema":"fmine.stock-value.v1""#));
    Ok(())
}

#[test]
fn stock_value_preserves_valued_rows_when_options_fail_date_admission()
-> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("../../../tests/stocks/reclaim_value.toml");
    let text = source.replace(
        "[[reclaim_option]]\nid = \"one-hour-later\"",
        concat!(
            "[[reclaim_option]]\nid = \"too-late\"\naccount = \"pile\"\nreclaim_at_ns = 1828051200000000000\n\n",
            "[[reclaim_option]]\nid = \"pre-close\"\naccount = \"pile\"\nreclaim_at_ns = 1793491199999999999\n\n",
            "[[reclaim_option]]\nid = \"one-hour-later\"",
        ),
    );
    assert_ne!(text, source);
    let input = TempWorksheet(std::env::temp_dir().join(format!(
        "fmine-stock-mixed-reclaim-{}.toml",
        std::process::id()
    )));
    fs::write(&input.0, text)?;
    let path = input.0.to_str().ok_or("non-UTF-8 test path")?;
    let output = run(&["metrics", "stock-value", "--input", path, "--json"])?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let result = parse(&output.stdout)?;
    let payload = result.get("payload").ok_or("missing payload")?;
    assert_eq!(
        payload.get("closing_cost_minor").and_then(Json::as_str),
        Some("26700000")
    );
    assert!(
        result
            .get("warnings")
            .and_then(Json::as_array)
            .is_some_and(|warnings| warnings.iter().any(|warning| {
                warning
                    .as_str()
                    .is_some_and(|text| text.contains("2 of 4 reclaim options could not be valued"))
            }))
    );
    let options = payload
        .get("reclaim_options")
        .and_then(Json::as_array)
        .ok_or("missing options")?;
    let [earlier, too_late, pre_close, later] = options else {
        return Err("expected four ordered alternatives".into());
    };
    assert_eq!(
        earlier.get("delta_nrv_minor").and_then(Json::as_str),
        Some("640000")
    );
    assert_eq!(
        later.get("delta_nrv_minor").and_then(Json::as_str),
        Some("-166666/125")
    );
    assert_eq!(later.get("status").and_then(Json::as_str), Some("valued"));
    assert_eq!(
        earlier
            .get("nrv")
            .and_then(|nrv| nrv.get("reclaim_bounds"))
            .and_then(|bounds| bounds.get("carrying_cost_coverage"))
            .and_then(Json::as_str),
        Some("coverage_uncertain")
    );
    let markdown = run(&[
        "metrics",
        "stock-value",
        "--input",
        path,
        "--format",
        "markdown",
    ])?;
    assert!(markdown.status.success());
    let markdown = String::from_utf8(markdown.stdout)?;
    for (refused, id, code) in [
        (too_late, "too-late", "FMINE-REF-109"),
        (pre_close, "pre-close", "FMINE-REF-102"),
    ] {
        assert_refused_option(refused, id, code);
        let refused_row = markdown
            .lines()
            .find(|line| line.starts_with(&format!("| {id} |")))
            .ok_or("missing refused Markdown row")?;
        assert!(refused_row.contains(&format!("| — | — | — | — | Refused ({code})")));
    }
    assert!(markdown.contains("| -112.0000016 to 208.0000016 | Coverage uncertain |"));
    Ok(())
}

fn assert_refused_option(row: &Json, id: &str, code: &str) {
    assert_eq!(row.get("id").and_then(Json::as_str), Some(id));
    assert_eq!(row.get("status").and_then(Json::as_str), Some("refused"));
    assert_eq!(
        row.get("refusal")
            .and_then(|value| value.get("code"))
            .and_then(Json::as_str),
        Some(code)
    );
    assert!(row.get("terms_claim_id").and_then(Json::as_str).is_some());
    for field in ["nrv", "delta_nrv_minor", "claim_id"] {
        assert!(row.get(field).is_none(), "refused option exposes {field}");
    }
}

#[test]
fn stock_value_distinguishes_exact_break_even_from_rounded_point_estimates()
-> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("../../../tests/stocks/reclaim_value.toml");
    let input = TempWorksheet(std::env::temp_dir().join(format!(
        "fmine-stock-break-even-{}.toml",
        std::process::id()
    )));
    let path = input.0.to_str().ok_or("non-UTF-8 test path")?;
    for (fraction, rate, lower, coverage) in [
        ("0.7499999998", "0", "-2/125", "coverage_uncertain"),
        (
            "0.75",
            "0.000000000000000001",
            "-2/125",
            "coverage_uncertain",
        ),
        ("0.75", "0", "0", "covers_carrying_cost"),
    ] {
        let text = source
            .replace(
                "oxidation_rate_per_day = \"0.05\"",
                &format!("oxidation_rate_per_day = \"{rate}\""),
            )
            .replace(
                "recovery_l1 = \"0.9\"",
                &format!("recovery_l1 = \"{fraction}\""),
            )
            .replace(
                "recovery_l2 = \"0.7\"",
                &format!("recovery_l2 = \"{fraction}\""),
            )
            .replace(
                "recovery_l3 = \"0.7\"",
                &format!("recovery_l3 = \"{fraction}\""),
            );
        fs::write(&input.0, text)?;
        let output = run(&["metrics", "stock-value", "--input", path, "--json"])?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        let report = parse(&output.stdout)?;
        let accounts = report
            .get("payload")
            .and_then(|p| p.get("accounts"))
            .and_then(Json::as_array)
            .ok_or("missing accounts")?;
        let nrv = accounts
            .iter()
            .find(|a| a.get("id").and_then(Json::as_str) == Some("pile"))
            .and_then(|a| a.get("nrv"))
            .ok_or("missing pile valuation")?;
        // DESIGN: 4 kg at USD 400/kg needs 75% recovery to pay USD 1,200 including carrying cost.
        // One billionth of recovery moves headroom by USD 0.0000016, or 2/125 of a minor unit.
        assert_eq!(nrv.get("headroom_minor").and_then(Json::as_str), Some("0"));
        let bounds = nrv.get("reclaim_bounds").ok_or("missing recovery bounds")?;
        assert_eq!(
            bounds.get("carrying_cost_coverage").and_then(Json::as_str),
            Some(coverage)
        );
        let headroom = bounds
            .get("headroom_minor")
            .and_then(Json::as_array)
            .ok_or("missing headroom bounds")?;
        assert_eq!(
            headroom.iter().map(Json::as_str).collect::<Vec<_>>(),
            [Some(lower), Some("0")]
        );
    }
    Ok(())
}

#[test]
fn stock_value_keeps_a_valid_close_when_an_option_fails_recovery_precision()
-> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("../../../tests/stocks/reclaim_value.toml");
    let mut text = source
        .replace("recovery_l1 = \"0.9\"", "recovery_l1 = \"0.7600000001\"")
        .replace("recovery_l2 = \"0.7\"", "recovery_l2 = \"0.7600000001\"")
        .replace("recovery_l3 = \"0.7\"", "recovery_l3 = \"0.7600000001\"");
    // DESIGN: At day 375 the exposure age is 380 days. The loss is 0.76, leaving
    // positive recovery of about 1e-10, beneath the half-tick point threshold.
    text.push_str(concat!(
        "\n[[reclaim_option]]\nid = \"subresolution\"\naccount = \"pile\"\n",
        "reclaim_at_ns = 1825891200000000000\n",
    ));
    let input = TempWorksheet(
        std::env::temp_dir().join(format!("fmine-stock-precision-{}.toml", std::process::id())),
    );
    fs::write(&input.0, text)?;
    let path = input.0.to_str().ok_or("non-UTF-8 test path")?;
    let output = run(&["metrics", "stock-value", "--input", path, "--json"])?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let report = parse(&output.stdout)?;
    let payload = report.get("payload").ok_or("missing payload")?;
    assert_eq!(
        payload.get("closing_cost_minor").and_then(Json::as_str),
        Some("26700000")
    );
    let options = payload
        .get("reclaim_options")
        .and_then(Json::as_array)
        .ok_or("missing options")?;
    let [earlier, later, subresolution] = options else {
        return Err("expected three ordered alternatives".into());
    };
    for valued in [earlier, later] {
        assert_eq!(valued.get("status").and_then(Json::as_str), Some("valued"));
        assert!(valued.get("nrv").is_some());
    }
    assert_refused_option(subresolution, "subresolution", "FMINE-REF-207");
    Ok(())
}
