//! Cross-crate source-registry parity and actual-binary mirror acceptance checks.
//! Separate process tests avoid inheriting journal locks from reliance unit tests.
#![cfg(test)]

use fmine_public::sources::load_issuer_profile;
use std::path::PathBuf;
use std::process::Command;

mod kibali {
    use super::*;
    use fmine_core::hash::sha256;
    use fmine_io::omf::json::{self, Json};
    use fmine_io::xlsx::{MinimalCell, MinimalSheet, build_minimal_xlsx};
    use std::fs;
    use std::path::Path;

    // FACT. Independent prints from the registered QTD B/C/D cells and 6-K quarter
    // column (repro/barrick/jv_review.py). The small workbooks below are synthetic.
    const CASES: [(&str, &str, u32, u32, u32); 7] = [
        ("2025Q1", "March 31", 141, 63, 67),
        ("2025Q2", "June 30", 166, 75, 69),
        ("2025Q3", "September 30", 191, 86, 84),
        ("2025Q4", "December 31", 176, 79, 78),
        ("2026Q1", "March 31", 129, 58, 69),
        ("2026Q2", "June 30", 168, 76, 71),
        ("2026Q3", "September 30", 203, 91, 93),
    ];

    fn fixture(index: usize, change: &str) -> PathBuf {
        let (release, month, full, produced, sold) = CASES[index];
        let year = &release[..4];
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("kibali-{}-{index}-{change}", std::process::id()));
        let registry = root.join("registries/sources");
        fs::create_dir_all(&registry).unwrap();
        fs::create_dir_all(root.join("corpus")).unwrap();
        let profile = |issuer: &str| {
            format!(
                "schema = \"fmine.sources.v1\"\nissuer = \"{issuer}\"\ncorpus_dir = \"corpus\"\n\
             retrieved_utc = \"synthetic\"\nurl_prefix = \"https://example.invalid/\"\n\
             [[subject]]\nname = \"Kibali\"\n"
            )
        };
        let text = |s: &str| MinimalCell::Text(s.into());
        let row = if release == "2026Q3" { 16 } else { 17 };
        let mut sheet = MinimalSheet {
            name: "QTD".into(),
            hidden: false,
            cells: vec![
                (
                    "A3".into(),
                    text(&format!("For the three months ended {month},")),
                ),
                ("B3".into(), MinimalCell::Number(year.parse().unwrap())),
                ("B4".into(), text("Gold produced (000s ozs 100% basis)")),
                (
                    "C4".into(),
                    text("Gold produced (000s ozs attributable share)"),
                ),
                ("D4".into(), text("Gold sold (000s ozs attributable share)")),
                (
                    format!("A{row}"),
                    text(if change == "interest" {
                        "Kibali (50%)"
                    } else {
                        "Kibali (45%)"
                    }),
                ),
                (format!("B{row}"), MinimalCell::Number(full.into())),
                (format!("C{row}"), MinimalCell::Number(produced.into())),
                (format!("D{row}"), MinimalCell::Number(sold.into())),
            ],
        };
        if change.starts_with("jv-") {
            sheet.cells.extend([
                ("A9".into(), text("Nevada Gold Mines LLC (61.5%)2")),
                ("B9".into(), MinimalCell::Number(1000.0)),
                ("C9".into(), MinimalCell::Number(615.0)),
                ("D9".into(), MinimalCell::Number(615.0)),
                ("A12".into(), text("Pueblo Viejo (60%)")),
                ("B12".into(), MinimalCell::Number(200.0)),
                ("C12".into(), MinimalCell::Number(120.0)),
                ("D12".into(), MinimalCell::Number(121.0)),
                (
                    "A31".into(),
                    text("2 Our 61.5% interest in Carlin, Cortez, Turquoise Ridge and Phoenix."),
                ),
            ]);
            if index == 3 {
                sheet.name = "YTD".into();
                sheet.cells[0].1 = text("For the twelve months ended December 31,");
            }
        }
        let book = build_minimal_xlsx(&[sheet]);
        let workbook = format!(
            "{}[[source]]\nfile = \"Stats.xlsx\"\nkind = \"mine_stats\"\nquarter = \"{release}\"\n\
             path = \"Stats.xlsx\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\n\
             published_at = \"2026-11-09\"\npublished_at_basis = \"INFERENCE: fixture date\"\n",
            profile("barrick"),
            book.len(),
            sha256(&book).to_hex()
        );
        fs::write(registry.join("barrick.toml"), workbook).unwrap();
        if change != "missing" {
            fs::write(root.join("corpus/Stats.xlsx"), book).unwrap();
        }
        let filler = "<table><tr><td>Other</td></tr></table>";
        let table = |metric: &str, value: u32| {
            format!(
                "<table><tr><td></td></tr><tr><td rowspan=\"5\"><font>G</font><font>old {metric} (000 ounces)</font></td><td></td><td>Quarter</td></tr>\
            <tr><td></td><td>ended</td></tr><tr><td></td><td>{}</td></tr><tr><td></td><td>{year}</td></tr>\
            <tr><td></td></tr><tr><td></td></tr><tr><td>Subtotal</td><td></td><td>999</td></tr>\
            <tr><td>Kibali - Attributable 45%<font>(1)</font></td><td></td><td>{value}</td><td>999</td></tr></table>",
                &month[..3]
            )
        };
        let mut html = format!(
            "{}{}{}{}<table><tr><td hidden></td></tr></table>",
            filler.repeat(if matches!(index, 1 | 2) { 3 } else { 4 }),
            table(
                "production",
                if change == "conflict" { 1 } else { produced }
            ),
            filler.repeat(2),
            table("sold", sold)
        );
        if index == 0 {
            let spacer = if change == "nonempty" { "91" } else { "" };
            html = html.replacen(filler, &format!(
                r#"<table><tr><td style="display: none;" rowspan="1" colspan="7">{spacer}</td></tr></table>"#
            ), 1);
        }
        html = match change {
            "hidden" => html.replace("<td>91", "<td hidden>91"),
            "year" => html.replace(">2026<", ">2025<"),
            "duplicate" => html.replace("Subtotal", "Kibali - Attributable 45% (1)"),
            "partner" => html.replace("45%", "40%"),
            "unit" => html.replace("000 ounces", "kg"),
            "placeholder" => html.replace(">91<", ">—<"),
            _ => html,
        };
        let partner = format!(
            "{}[[html]]\nfile = \"annual.htm\"\nrelease = \"{release}\"\nurl = \"https://example.invalid/annual.htm\"\n\
             url_basis = \"W1 table\"\npublished_at = \"2026-11-09\"\npublished_at_basis = \"FACT: SEC 20-F fixture\"\n\
             bytes = 1\nsha256 = \"{}\"\n[[html]]\nfile = \"quarter.htm\"\nrelease = \"{release}\"\n\
             url = \"https://example.invalid/quarter.htm\"\nurl_basis = \"W1 table\"\npublished_at = \"2026-11-10\"\n\
             published_at_basis = \"FACT: SEC 6-K fixture\"\nbytes = {}\nsha256 = \"{}\"\n",
            profile("anglogold_ashanti"),
            sha256(b"x").to_hex(),
            html.len(),
            sha256(html.as_bytes()).to_hex()
        );
        fs::write(registry.join("anglogold_ashanti.toml"), partner).unwrap();
        if change == "tampered" {
            html = html.replace("hidden></td>", "hiddEn></td>");
        }
        if change != "absent" {
            fs::write(root.join("corpus/quarter.htm"), html).unwrap();
        }
        root
    }

    fn run(root: &Path, period: &str, metric: &str, cut: &str) -> fmine_cli::Envelope {
        filed(root, "kibali", period, metric, cut)
    }

    fn filed(
        root: &Path,
        asset: &str,
        period: &str,
        metric: &str,
        cut: &str,
    ) -> fmine_cli::Envelope {
        let args = [
            "mirror", "--asset", asset, "--period", period, "--as-of", cut, "--metric", metric,
        ];
        fmine_cli::invoke(&args.map(String::from), root).0
    }

    // DESIGN. Deliberately different prior-year values and empty XHTML cells.
    // Off-by-one selection would give either a false match or a different conflict.
    fn newmont(annual: bool, change: &str) -> PathBuf {
        let index = if annual { 3 } else { 0 };
        let root = fixture(index, &format!("jv-{change}"));
        let (release, month, ..) = CASES[index];
        let (form, span, n) = if annual {
            ("10-K", "Year", 74)
        } else {
            ("10-Q", "Three Months", 63)
        };
        let mut tables = vec!["<table><tr><td/></tr></table>".to_string(); 76];
        tables[13].push_str(
            "Attributable gold ounces sold excludes ounces related to the Pueblo Viejo mine.",
        );
        tables[n - 1] = format!(
            "<table><tr><td colspan=\"3\" style=\"display:none\"/></tr><tr><td/><td>Gold or Other Metals Produced</td></tr>\
             <tr><td>{span} Ended {month},</td><td>2025</td></tr>\
             <tr><td>Gold</td><td>(ounces in thousands)</td></tr>\
             <tr><td>NGM</td><td colspan=\"2\">385</td><td>999</td></tr>\
             <tr><td>Attributable gold from equity method investments (12)</td><td>(ounces in thousands)</td></tr>\
             <tr><td>Pueblo Viejo (40%)</td><td>80</td></tr></table>"
        );
        if annual {
            tables[22] = "<table><tr><td/></tr><tr><td>NGM, Nevada, U.S. (38.5% owned) proportionate consolidation Carlin Cortez Turquoise Ridge Phoenix Long Canyon</td></tr></table>".into();
            tables[24] = format!(
                "<table><tr><td/></tr><tr><td/><td>Mining and Production Detail (1)</td></tr>\
                <tr><td>Year Ended December 31, 2025</td>{}<td>Ounces Produced</td><td/><td>Ounces Sold</td></tr>\
                <tr>{}<td>Consolidated</td></tr><tr><td>NGM</td>{}<td>385</td><td/><td/><td>1,006</td></tr></table>\
                All amounts are reported in thousands unless otherwise noted.",
                "<td/>".repeat(8),
                "<td/>".repeat(19),
                "<td/>".repeat(26)
            );
        } else {
            tables[66].push_str("38.5% interest in NGM");
            tables[75] = format!(
                "<table><tr><td/></tr><tr><td>Three Months Ended March 31, 2025</td>{}<td>Ounces (000) Sold</td></tr>\
                 <tr><td>Gold</td></tr><tr><td>NGM</td>{}<td>388</td><td>385</td></tr></table>",
                "<td/>".repeat(16),
                "<td/>".repeat(24)
            );
        }
        let doc = tables.concat();
        let doc = match change {
            "units" => doc.replace("ounces in thousands", "kilograms"),
            "hidden" => doc.replace("colspan=\"2\"", "hidden"),
            "concealed" => doc.replace(
                "style=\"display:none\"/>",
                "style=\"display:none\">385</td>",
            ),
            "interest" => doc.replace("38.5%", "40%"),
            "mismatch" => doc.replace(">385</td><td/>", ">384</td><td/>"),
            "note" => doc.replace("All amounts", "Some amounts"),
            _ => doc,
        };
        let profile = format!(
            "schema = \"fmine.sources.v1\"\nissuer = \"newmont\"\ncorpus_dir = \"corpus\"\n\
             retrieved_utc = \"synthetic\"\nurl_prefix = \"https://example.invalid/\"\n\
             [[subject]]\nname = \"NGM\"\n[[subject]]\nname = \"Pueblo Viejo\"\n\
             [[html]]\nfile = \"nem.htm\"\nrelease = \"{release}\"\nurl = \"https://example.invalid/nem.htm\"\n\
             url_basis = \"W1 table\"\npublished_at = \"2026-11-10\"\npublished_at_basis = \"FACT: SEC {form} fixture\"\n\
             bytes = {}\nsha256 = \"{}\"\n",
            doc.len(),
            sha256(doc.as_bytes()).to_hex()
        );
        fs::write(root.join("registries/sources/newmont.toml"), profile).unwrap();
        fs::write(root.join("corpus/nem.htm"), doc).unwrap();
        root
    }

    #[test]
    fn newmont_respects_years_shares_scope_and_sales_exclusion() {
        for (annual, period, at, raw) in [
            (true, "2025", "t25 r5 c31", "1,006"),
            (false, "2025Q1", "t76 r4 c26", "388"),
        ] {
            let root = newmont(annual, "valid");
            let compare = |asset, metric| filed(&root, asset, period, metric, "2026-11-10");
            for (asset, share) in [("ngm", "38.5%"), ("pueblo-viejo", "40%")] {
                let result = compare(asset, "production");
                assert_eq!(result.exit_code, 0, "{:?}", result.refusal);
                let md = result.rendered_markdown.unwrap();
                assert!(md.contains("Consistent") && md.contains(share), "{md}");
                assert!(md.contains(if asset == "ngm" {
                    "Long Canyon"
                } else {
                    "equity method"
                }));
            }
            let sold = compare("ngm", "sold");
            let md = sold.rendered_markdown.unwrap();
            assert!(
                md.contains(at) && md.contains(raw) && md.contains("exclusion certificate"),
                "{md}"
            );
            let missing = compare("pueblo-viejo", "sold").refusal.unwrap();
            assert_eq!(missing.code, "FMINE-REF-201");
            assert!(missing.what.contains("nem.htm after t14"));
            let refusal = |period, cut| {
                filed(&root, "ngm", period, "production", cut)
                    .refusal
                    .unwrap()
                    .code
            };
            assert_eq!(refusal(period, "2026-11-09"), "FMINE-REF-108");
            assert_eq!(refusal("2025Q4", "2026-11-10"), "FMINE-REF-201");
            assert_eq!(refusal("2026Q3", "2026-11-10"), "FMINE-REF-104");
        }
    }

    #[test]
    fn newmont_malformed_or_unconfirmed_footing_cannot_produce_a_conflict() {
        for (annual, case, code) in [
            (false, "units", "208"),
            (false, "hidden", "208"),
            (false, "concealed", "208"),
            (false, "interest", "104"),
            (true, "mismatch", "208"),
            (true, "note", "208"),
        ] {
            let root = newmont(annual, case);
            let env = filed(
                &root,
                "ngm",
                if annual { "2025FY" } else { "2025Q1" },
                "sold",
                "2026-11-10",
            );
            assert_eq!(
                env.refusal.unwrap().code,
                format!("FMINE-REF-{code}"),
                "{case}"
            );
        }
    }

    fn check(root: &Path, index: usize, cut: &str) {
        let (period, _, full, production, sold) = CASES[index];
        for (metric, value) in [("production", production), ("sold", sold)] {
            let env = run(root, period, metric, cut);
            assert_eq!(env.exit_code, 0, "{period} {metric} {:?}", env.refusal);
            assert_eq!(
                env.payload_json,
                run(root, period, metric, cut).payload_json
            );
            let p = json::parse(env.payload_json.as_bytes()).unwrap();
            assert_eq!(p.get("gate_eligible"), Some(&Json::Bool(false)));
            assert_eq!(
                p.get("reading_mode").and_then(Json::as_str),
                Some("automated")
            );
            assert_eq!(
                p.get("verdict")
                    .unwrap()
                    .get("status")
                    .and_then(Json::as_str),
                Some("consistent")
            );
            let sources = p.get("sources").unwrap().as_array().unwrap();
            let prints: Vec<_> = sources
                .iter()
                .map(|s| s.get("printed_koz").unwrap().u64().unwrap())
                .collect();
            let expected = if metric == "sold" {
                vec![value, value]
            } else {
                vec![full, value, value]
            };
            assert_eq!(
                prints,
                expected.into_iter().map(u64::from).collect::<Vec<_>>()
            );
            let md = env.rendered_markdown.unwrap();
            if period == "2026Q3" {
                // INFERENCE. Intersect 203 ± 1/2 with (91 ± 1/2) / (9/20).
                // Sold has no project print, so both bounds come from 93 ± 1/2.
                let interval = if metric == "production" {
                    "[405/2, 610/3] koz"
                } else {
                    "[1850/9, 1870/9] koz"
                };
                assert!(md.contains(interval), "{md}");
            }
            for s in sources {
                let source = s.get("source").unwrap();
                assert_eq!(
                    s.get("raw_token").unwrap().as_str().unwrap(),
                    s.get("printed_koz").unwrap().u64().unwrap().to_string()
                );
                for key in ["sha256", "locator"] {
                    assert!(md.contains(source.get(key).unwrap().as_str().unwrap()));
                }
            }
            assert!(md.contains("45% attributable") && md.contains("SOKIMO"));
            assert!(
                env.payload_json
                    .contains(r#""share":{"num":"9","den":"20"}"#)
            );
            assert!(!env.payload_json.contains("readers"));
        }
    }

    #[test]
    fn quarterly_layouts_reach_exact_comparator() {
        for index in 0..CASES.len() {
            check(&fixture(index, "valid"), index, "2026-11-10");
        }
    }

    #[test]
    fn partial_selectors_never_fall_back_to_automated_evidence() {
        let root = fixture(6, "selectors");
        for extra in [
            "--left-issuer barrick",
            "--right-document quarter.htm",
            "--metric aisc",
        ] {
            let args = format!("mirror --asset kibali --period 2026Q3 --as-of 2026-11-10 {extra}");
            let args: Vec<_> = args.split_whitespace().map(String::from).collect();
            assert_ne!(fmine_cli::invoke(&args, &root).0.exit_code, 0);
        }
        for unsupported in ["2025FY", "2026H1", "2026Q4"] {
            assert_eq!(
                run(&root, unsupported, "sold", "2027-02-01")
                    .refusal
                    .unwrap()
                    .code,
                "FMINE-REF-201"
            );
        }
    }

    #[test]
    #[ignore = "requires all seven registered Mine Stats and AngloGold Ashanti 6-K source pairs"]
    fn original_filing_quarters_match_independent_readings() {
        for index in 0..CASES.len() {
            check(&workspace_root(), index, "2026-12-15");
        }
    }

    #[test]
    fn conflict_is_evidence_but_unusable_sources_are_refused() {
        let invoke = |name, cut| run(&fixture(6, name), "2026Q3", "production", cut);
        let cut = "2026-11-10";
        let conflict = invoke("conflict", cut);
        assert_eq!(conflict.exit_code, 0, "{:?}", conflict.refusal);
        assert!(conflict.payload_json.contains(r#""status":"conflict""#));
        assert!(conflict.payload_json.contains("certificate_digest"));
        for (name, code) in [
            ("hidden", "208"),
            ("partner", "208"),
            ("interest", "208"),
            ("year", "208"),
            ("unit", "208"),
            ("placeholder", "208"),
            ("duplicate", "104"),
            ("missing", "506"),
        ] {
            assert_eq!(
                invoke(name, cut).refusal.unwrap().code,
                format!("FMINE-REF-{code}"),
                "{name}"
            );
        }
        for (case, cause) in [("absent", "FMINE-REF-506"), ("tampered", "FMINE-REF-505")] {
            let refusal = invoke(case, cut).refusal.unwrap();
            assert_eq!(refusal.code, "FMINE-REF-502");
            assert!(refusal.what.contains("quarter.htm") && refusal.what.contains(cause));
        }
        assert_eq!(
            invoke("missing", "2026-11-09").refusal.unwrap().code,
            "FMINE-REF-108"
        );
        let header = run(&fixture(0, "nonempty"), "2025Q1", "production", cut);
        assert_eq!(header.refusal.unwrap().code, "FMINE-REF-208");
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn executable() -> PathBuf {
    std::env::var_os("FMINE_TEST_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let executable = std::env::current_exe().expect("test executable");
            executable
                .ancestors()
                .find(|p| p.file_name().is_some_and(|n| n == "deps" || n == "build"))
                .and_then(std::path::Path::parent)
                .expect("build directory")
                .join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
        })
}

#[test]
fn test_fetch_list_equals_registry() {
    let root = workspace_root();
    let out = Command::new("bash")
        .arg(root.join("repro").join("barrick").join("fetch.sh"))
        .arg("--list")
        .env("FMINE_WORKSPACE", &root)
        .output()
        .expect("run fetch.sh --list");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let want: String = load_issuer_profile(&root, "barrick")
        .expect("registry")
        .sources
        .iter()
        .map(|s| {
            format!(
                "{}\t{}\t{}\t{}\n",
                s.file_name, s.url, s.bytes, s.sha256_hex
            )
        })
        .collect();
    assert_eq!(String::from_utf8_lossy(&out.stdout), want);
}

#[test]
fn source_bound_matrix_passes_independent_python_oracle() {
    let output = Command::new("python3")
        .arg("-I")
        .arg(workspace_root().join("crates/xtask/testdata/mirror_oracle.py"))
        .arg("--binary")
        .arg(executable())
        .output()
        .expect("run T-layer mirror source matrix against the real executable");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn source_bound_cost_mirrors_preserve_exact_bridges_and_reject_missing_evidence() {
    let output = Command::new("python3")
        .arg("-I")
        .arg(workspace_root().join("crates/xtask/testdata/mirror_cost_oracle.py"))
        .arg("--binary")
        .arg(executable())
        .output()
        .expect("run source-bound cost mirror cases against the actual executable");
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn synthetic_binary_emits_readable_markdown() {
    let output = Command::new(executable())
        .args(["mirror", "--synthetic", "--format", "markdown"])
        .output()
        .expect("run mirror executable");
    assert!(output.status.success(), "{:?}", output);
    let markdown = String::from_utf8(output.stdout).expect("mirror emits UTF-8");
    // The source matrix checks synthetic JSON and every authority/evidence flag independently.
    for expected in ["Alpha.pdf", "Beta.pdf", "615", "385", "invented-mine"] {
        assert!(
            markdown.contains(expected),
            "missing {expected}: {markdown}"
        );
    }
}
