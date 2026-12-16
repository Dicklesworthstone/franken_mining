#![cfg(test)]

//! BD-340: real-binary source scenarios and typed library/binary rendering parity.
//! The standard-library Python oracle retains the invented PDF fixtures and every negative case.

#![allow(clippy::expect_used)]

#[cfg(test)]
mod tests {
    use fmine_cli::OutputFormat;
    use std::path::PathBuf;
    use std::process::Command;

    // Cargo exposes CARGO_BIN_EXE only to the binary-owning package. Workspace test runs build fmine;
    // an isolated T run can name that already-built executable explicitly. Never build or skip here.
    fn binary() -> PathBuf {
        if let Some(path) = std::env::var_os("FMINE_TEST_BINARY") {
            return PathBuf::from(path);
        }
        let executable = std::env::current_exe().expect("current T executable");
        let profile = executable
            .ancestors()
            .find(|path| {
                path.file_name()
                    .is_some_and(|name| name == "deps" || name == "build")
            })
            .and_then(std::path::Path::parent)
            .expect("Cargo profile directory; set FMINE_TEST_BINARY for another layout");
        profile.join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
    }

    fn oracle() -> Command {
        let mut command = Command::new("python3");
        command
            .arg("-I")
            .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/table_oracle.py"))
            .arg(binary());
        command
    }

    #[test]
    fn shared_ounces_are_cited_and_leave_the_authoritative_ledger_unchanged() {
        use fmine_io::omf::json::{self, Json};
        let run = |format| {
            let output = Command::new(binary())
                .args(["check", "tables", "--synthetic", "--format", format])
                .output()
                .expect("run check tables");
            assert!(output.status.success(), "{output:?}");
            output.stdout
        };
        let original = fmine_public::synthetic::demo_assurance().expect("ledger");
        let raw = String::from_utf8(run("json")).expect("command output");
        assert!(raw.contains(&format!("\"assurance\":{}", original.to_json())));
        let result = json::parse(raw.as_bytes()).expect("command JSON");
        let payload = result.get("payload").expect("payload");
        assert_eq!(
            payload.get("assurance"),
            Some(&json::parse(original.to_json().as_bytes()).expect("original"))
        );
        let columns = payload
            .get("shared_ounces")
            .and_then(|d| d.get("columns"))
            .and_then(Json::as_array)
            .expect("columns");
        assert_eq!(columns.len(), original.one_cell.len());
        let column = |id| {
            columns
                .iter()
                .find(|c| {
                    c.get("file").and_then(Json::as_str) == Some("Synthetic_AISC.xlsx")
                        && c.get("column").and_then(Json::as_str) == Some(id)
                })
                .expect("visible column")
        };
        for (id, status) in [
            ("B", "fits_printed"),
            ("D", "no_common_volume"),
            ("E", "not_assessed"),
            ("F", "not_assessed"),
            ("K", "fits_printed"),
            ("L", "no_common_volume"),
            ("M", "not_assessed"),
        ] {
            let row = column(id);
            assert_eq!(
                row.get("status").and_then(Json::as_str),
                Some(status),
                "{id}: {row:?}"
            );
            assert_eq!(row.get("sheet").and_then(Json::as_str), Some("Q1 2030"));
            if status == "not_assessed" {
                assert!(row.get("reason").and_then(Json::as_str).is_some());
                assert!(row.get("implied_range_koz").is_none());
            }
        }
        let k = column("K");
        let printed = k.get("printed_range_koz").expect("display rounding");
        assert_eq!(printed.get("lower").and_then(Json::as_str), Some("299/2"));
        assert_eq!(printed.get("upper").and_then(Json::as_str), Some("301/2"));
        assert_eq!(
            printed.get("upper_inclusive").and_then(Json::as_bool),
            Some(true)
        );
        assert_eq!(k.get("joint_only").and_then(Json::as_bool), Some(false));
        assert_eq!(column("D").get("implied_range_koz"), Some(&Json::Null));
        let sha = original
            .sources
            .iter()
            .find(|s| s.file_name == "Synthetic_AISC.xlsx")
            .expect("synthetic source")
            .workbook
            .sha256;
        assert_eq!(
            k.get("sha256").and_then(Json::as_str),
            Some(fmine_core::Digest32(sha).to_hex().as_str())
        );
        assert_eq!(k.get("ounces_cell").and_then(Json::as_str), Some("K13"));
        let rates = k
            .get("rates")
            .and_then(Json::as_array)
            .expect("rate inputs");
        assert_eq!(
            rates
                .iter()
                .map(|r| r.get("multiplier").and_then(Json::as_str))
                .collect::<Vec<_>>(),
            [Some("3/4"), Some("1/1"), Some("1/1")]
        );
        let md = String::from_utf8(run("markdown")).expect("brief");
        assert!(md.contains("K13 / Site H (K5/K14, K8/K15, K11/K16)"));
        assert!(md.contains("No volume fits all three rates"));
    }

    #[test]
    fn source_scenarios_pass_the_standard_library_python_oracle() {
        let output = oracle().output().expect("execute table source scenarios");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    #[ignore = "requires the registered E692/E698 PDFs and agreed movement and price readings"]
    fn published_movements_keep_both_vintages_and_select_only_the_latest_filing() {
        use fmine_io::omf::json::{self, Json};

        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (recipe, cut, states, current, tokens) in [
            (
                "e692_geo_totals",
                "2026-02-05",
                ["iii", "i"],
                &["e692_later_filing"][..],
                &[("6.7", 77), ("79", 71)][..],
            ),
            (
                "e698_roll_forwards",
                "2026-04-16",
                ["i", "i"],
                &["e698_filed_depletion", "e698_filed_net"][..],
                &[("(3.7)", 71), ("1.8", 71), ("(3.6)", 14), ("1.7", 14)][..],
            ),
        ] {
            let output = Command::new(binary())
                .current_dir(&root)
                .args(["--json", "check", "tables", "--issuer", "barrick"])
                .arg("--definitions")
                .arg(format!("repro/barrick/{recipe}.toml"))
                .args(["--as-of", cut])
                .output()
                .expect("run fmine");
            let body = String::from_utf8_lossy(&output.stdout);
            assert!(output.status.success(), "{body}");
            let report = json::parse(&output.stdout).unwrap();
            let payload = report.get("payload").unwrap();
            let verified = payload.get("source_bytes_verified").and_then(Json::as_bool);
            assert_eq!(verified, Some(true));
            let register = payload.get("issuer_reserves").unwrap();
            let list = |key| register.get(key).and_then(Json::as_array).unwrap();
            assert!(list("refused").is_empty());
            assert_eq!(list("rows").len(), tokens.len());
            for (row, &(token, page)) in list("rows").iter().zip(tokens) {
                let reading = row.get("source").unwrap().get("reading").unwrap();
                assert_eq!(reading.get("token").and_then(Json::as_str), Some(token));
                assert_eq!(reading.get("page").and_then(Json::u64), Some(page));
                assert!(reading.get("readers").unwrap().as_array().unwrap().len() >= 2);
            }
            let strings = |rows: &[Json], field: &str| {
                rows.iter()
                    .map(|r| r.get(field).unwrap().as_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
            };
            let findings = payload.get("pdf_tables").unwrap().as_array().unwrap();
            assert_eq!(strings(findings, "state"), states);
            assert_eq!(strings(list("selections"), "current_id"), current);
            let pairs = list("comparisons");
            assert_eq!(pairs.len(), current.len());
            let (tie, expected) = match recipe {
                "e698_roll_forwards" => (true, "rounding_compatible"),
                _ => (false, "changed"),
            };
            for pair in pairs {
                assert_eq!(pair.get("status").and_then(Json::as_str), Some(expected));
                assert_eq!(pair.get("tie_point_only"), Some(&Json::Bool(tie)));
            }
        }
    }

    #[test]
    fn exact_library_and_binary_json_markdown_remain_identical() {
        let fixture = oracle()
            .arg("--fixture-only")
            .output()
            .expect("create invented fixture");
        assert!(
            fixture.status.success(),
            "{}",
            String::from_utf8_lossy(&fixture.stderr)
        );
        let root = PathBuf::from(
            String::from_utf8(fixture.stdout)
                .expect("fixture path is UTF-8")
                .trim(),
        );
        let args = [
            "check",
            "tables",
            "--issuer",
            "table_test",
            "--definitions",
            "table-identities.toml",
        ]
        .map(str::to_owned);
        let (expected, format) = fmine_cli::invoke(&args, &root);
        assert_eq!(format, OutputFormat::Json);
        assert_eq!(expected.exit_code, 0, "{}", expected.to_json());
        assert!(expected.refusal.is_none());
        assert_eq!(
            expected.to_json(),
            fmine_cli::invoke(&args, &root).0.to_json()
        );
        for (format, expected_text) in [
            ("json", expected.to_json()),
            (
                "markdown",
                expected.rendered_markdown.clone().expect("table Markdown"),
            ),
        ] {
            let output = Command::new(binary())
                .args(&args)
                .args(["--format", format, "--workspace"])
                .arg(&root)
                .output()
                .expect("execute exact real-binary rendering");
            assert_eq!(output.status.code(), Some(0));
            assert_eq!(
                String::from_utf8(output.stdout).expect("rendering is UTF-8"),
                format!("{expected_text}\n")
            );
        }
    }
}
