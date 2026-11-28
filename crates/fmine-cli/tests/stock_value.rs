//! Known-answer binary replay of the synthetic Bullion worksheet.

use std::{path::Path, process::Command};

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
        r#""nrv_minor":["8140000","11340000"],"headroom_minor":["-1760000","1440000"]"#,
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
    assert!(report.contains("| pile | 990 | 974 | -16 | -176 to 144 | 2026-11-26T00:00:00Z |"));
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
