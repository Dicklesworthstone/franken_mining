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

const COMPARISON_WORKSHEET: &str = r#"
schema = "fmine.stock-value.v1"
site = "Synthetic comparison"
element = "Au"
currency = "USD"
ownership = "project_total"
start_ns = 1790812800000000000
end_ns = 1793491200000000000

[[opening]]
id = "pile"
class = "stockpile"
dry_t = "50"
water_t = "0"
contained_kg = "4.000000000001"
opening_usd = "0"

[[valuation]]
account = "pile"
policy_revision = "synthetic-stock-1"
price_basis = "policy_long_term_stockpile"
price_usd_per_kg = "100000000000000.0001"
completion_usd = "0"
selling_usd = "0"
recovery = "scheduled"
reclaim_at_ns = 1793491200000000000
card_id = "synthetic-sulphur@1"
ore_type = "synthetic sulphide"
stot_pct_mean = "100"
stot_pct_sd = "0.1"
sulfide_s_pct_mean = "100"
corg_pct_mean = "1"
exposure_days = "0"
oxidation_rate_per_day = "0.25"
l1_max_stot_pct = "7"
l2_max_stot_pct = "8.5"
recovery_l1 = "0.75"
recovery_l2 = "0.75"
recovery_l3 = "0.75"
oxidation_penalty_per_unit = "1"
"#;

#[test]
fn stock_value_isolates_an_unrepresentable_nrv_change() -> Result<(), Box<dyn std::error::Error>> {
    // DESIGN: Both NRVs fit. The value of the recovery change from 3/4 to 1/10^9 does not.
    let text = format!(
        r#"{COMPARISON_WORKSHEET}
[[reclaim_option]]
id = "near-zero"
account = "pile"
reclaim_at_ns = 1793750399999654400

[[reclaim_option]]
id = "usable"
account = "pile"
reclaim_at_ns = 1793577600000000000
"#
    );
    let input = TempWorksheet(
        std::env::temp_dir().join(format!("fmine-stock-delta-{}.toml", std::process::id())),
    );
    let path = input.0.to_str().ok_or("non-UTF-8 test path")?;
    let args = ["metrics", "stock-value", "--input", path, "--json"];
    fs::write(&input.0, &text)?;
    let output = run(&args)?;
    let report = String::from_utf8(output.stdout)?;
    assert!(output.status.success(), "{report}");
    assert!(report.contains(r#""nrv_minor":"12000000000003000012000000000003/4000000000000""#));
    let report = parse(report.as_bytes())?;
    let options = report
        .get("payload")
        .and_then(|p| p.get("reclaim_options"))
        .and_then(Json::as_array)
        .ok_or("missing options")?;
    let [refused, usable] = options else {
        return Err("expected two ordered alternatives".into());
    };
    assert_refused_option(refused, "near-zero", "FMINE-REF-207");
    let refusal = refused.get("refusal").ok_or("missing refusal")?;
    let reason = refusal
        .get("what")
        .and_then(Json::as_str)
        .ok_or("missing cause")?;
    assert!(reason.starts_with("Numerical certificate failed: cannot represent the NRV change"));
    assert!(reason.ends_with("exact arithmetic overflow"));
    let fix = refusal
        .get("fix")
        .and_then(Json::as_str)
        .ok_or("missing guidance")?;
    assert!(fix.starts_with(
        "For arithmetic errors, check input magnitudes, units and supported precision."
    ));
    let output = run(&[
        "metrics",
        "stock-value",
        "--input",
        path,
        "--format",
        "markdown",
    ])?;
    assert!(output.status.success());
    let markdown = String::from_utf8(output.stdout)?;
    let row = markdown
        .lines()
        .find(|line| line.starts_with("| near-zero |"))
        .ok_or("missing refused Markdown row")?;
    assert!(row.contains(reason) && row.contains(fix), "{row}");
    assert_eq!(usable.get("id").and_then(Json::as_str), Some("usable"));
    assert_eq!(usable.get("status").and_then(Json::as_str), Some("valued"));
    assert_eq!(
        usable.get("delta_nrv_minor").and_then(Json::as_str),
        Some("-4000000000001000004000000000001/4000000000000")
    );

    let (standalone, _) = text
        .split_once("[[reclaim_option]]")
        .ok_or("missing options")?;
    fs::write(
        &input.0,
        standalone.replace(
            "reclaim_at_ns = 1793491200000000000",
            "reclaim_at_ns = 1793750399999654400",
        ),
    )?;
    let output = run(&args)?;
    let report = String::from_utf8(output.stdout)?;
    assert!(output.status.success(), "{report}");
    assert!(
        report.contains(r#""nrv_minor":"4000000000001000004000000000001/1000000000000000000000""#)
    );
    Ok(())
}

#[test]
fn stock_value_recovers_exact_nrv_change_after_intermediate_overflow()
-> Result<(), Box<dyn std::error::Error>> {
    // DESIGN: The change from 3/4 to 5/8 is -1/8 of full proceeds. Both NRVs
    // fit after fixed costs, but cross-multiplying the two reduced amounts overflows.
    let worksheet = COMPARISON_WORKSHEET
        .replace("100000000000000.0001", "750000000000000000000.0001")
        .replace("completion_usd = \"0\"", "completion_usd = \"100\"")
        .replace("selling_usd = \"0\"", "selling_usd = \"20\"");
    let text = format!(
        "{worksheet}\n[[reclaim_option]]\nid = \"twelve-hours-later\"\naccount = \"pile\"\nreclaim_at_ns = 1793534400000000000\n"
    );
    let input = TempWorksheet(std::env::temp_dir().join(format!(
        "fmine-stock-intermediate-{}.toml",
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
    let report = parse(&output.stdout)?;
    let payload = report.get("payload").ok_or("missing payload")?;
    let options = payload
        .get("reclaim_options")
        .and_then(Json::as_array)
        .ok_or("missing options")?;
    let [option] = options else {
        return Err("expected one reclaim option".into());
    };
    assert_eq!(
        option.get("status").and_then(Json::as_str),
        Some("valued"),
        "{option:?}"
    );
    assert_eq!(
        option
            .get("nrv")
            .and_then(|nrv| nrv.get("nrv_minor"))
            .and_then(Json::as_str),
        Some("30000000000007499998080004000000000001/1600000000000")
    );
    assert_eq!(
        option.get("delta_nrv_minor").and_then(Json::as_str),
        Some("-30000000000007500000000004000000000001/8000000000000")
    );
    Ok(())
}
