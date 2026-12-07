//! BD-062: declared production-GEO CLI, source binding, typed failures and actual binary parity.
//! The GB-27 fixture is invented arithmetic, not a real issuer production report or price declaration.

#![cfg(test)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_cli::{Envelope, OutputFormat, invoke};
use fmine_core::hash::sha256;

const EXAMPLE: &str = include_str!("production_geo.toml");
static NEXT: AtomicU64 = AtomicU64::new(0);

fn root() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "fmine-production-geo-cli-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    path
}

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}

fn run(root: &Path, text: &str) -> Envelope {
    fs::write(root.join("worksheet.toml"), text).unwrap();
    let (output, format) = invoke(
        &args(&["metrics", "geo", "--input", "worksheet.toml"]),
        root,
    );
    assert_eq!(format, OutputFormat::Json);
    output
}

fn string_field<'a>(json: &'a str, name: &str) -> &'a str {
    json.split_once(&format!("\"{name}\":\""))
        .unwrap_or_else(|| panic!("missing {name}: {json}"))
        .1
        .split('"')
        .next()
        .unwrap()
}

fn binary() -> PathBuf {
    if let Some(path) = std::env::var_os("FMINE_TEST_BINARY") {
        return PathBuf::from(path);
    }
    let executable = std::env::current_exe().unwrap();
    let profile = executable
        .ancestors()
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name == "deps" || name == "build")
        })
        .and_then(Path::parent)
        .expect("Cargo profile directory; set FMINE_TEST_BINARY for another layout");
    profile.join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn geo_cli_reproduces_the_declared_price_effect_with_bound_sources_and_no_authority() {
    let root = root();
    let output = run(&root, EXAMPLE);
    assert_eq!(output.exit_code, 0, "{}", output.to_json());
    assert_eq!(output.verb, "metrics geo");
    let json = output.to_json();
    for expected in [
        "\"total_geo_oz\":\"3860000\"",
        "\"total_geo_oz\":\"3640000\"",
        "\"difference_from_reference_oz\":\"-220000\"",
        "\"geo_oz\":\"660000\"",
        "\"geo_oz\":\"440000\"",
        "\"metals_outside_declared_population\":[\"silver\"]",
        "\"calibration\":\"not_established\"",
        "population.metals",
        "quantity.unit",
        "deck.gold_price_per_oz",
        "\"reserve_disclosure_claim\":false",
        "\"execution_authorized\":false",
        "\"geotechnical_signoff\":false",
        "\"regulatory_compliance_claim\":false",
    ] {
        assert!(json.contains(expected), "missing {expected}: {json}");
    }
    assert!(json.contains(&sha256(EXAMPLE.as_bytes()).to_hex()));
    assert!(output.anchor_id.is_none() && output.certificate.is_none());
    assert!(output.no_claim.unwrap().contains("price-ratio basis only"));
    assert_eq!(
        fs::read(root.join("worksheet.toml")).unwrap(),
        EXAMPLE.as_bytes()
    );
    assert_eq!(json, run(&root, EXAMPLE).to_json());
    let call = args(&["metrics", "geo", "--input", "worksheet.toml"]);
    for (format, expected) in [
        ("json", json),
        ("markdown", output.rendered_markdown.unwrap()),
    ] {
        let result = Command::new(binary())
            .args(&call)
            .args(["--format", format, "--workspace"])
            .arg(&root)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(0), "{:?}", result.stderr);
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!("{expected}\n")
        );
    }
}

#[test]
fn geo_cli_rejects_ambiguous_options_and_unreadable_or_oversized_inputs() {
    let root = root();
    for options in [
        vec!["metrics", "geo"],
        vec!["metrics", "geo", "--input"],
        vec!["metrics", "geo", "--input", "--format", "json"],
        vec!["metrics", "geo", "--input", "a", "--input", "b"],
        vec!["metrics", "geo", "--input", "a", "--definition", "anything"],
        vec!["metrics", "geo", "a"],
    ] {
        let output = invoke(&args(&options), &root).0;
        assert_eq!(output.exit_code, 2, "{options:?}: {}", output.to_json());
    }
    fs::write(root.join("invalid.toml"), [0xff]).unwrap();
    fs::write(root.join("large.toml"), vec![b' '; 1_048_577]).unwrap();
    for path in ["missing.toml", ".", "invalid.toml", "large.toml"] {
        let output = invoke(&args(&["metrics", "geo", "--input", path]), &root).0;
        assert_ne!(output.exit_code, 0);
        let refusal = output.refusal.unwrap();
        assert_eq!(refusal.code, "FMINE-REF-506");
        assert!(refusal.what.contains("GEO worksheet input"));
        assert!(!output.payload_json.contains("total_geo_oz"));
    }
}

#[test]
fn geo_cli_preserves_refusals_and_rebinds_every_source_mutation() {
    let root = root();
    let original = run(&root, EXAMPLE);
    assert_eq!(original.exit_code, 0, "{}", original.to_json());
    let changed_comment = run(
        &root,
        &(EXAMPLE.to_string() + "\n# New declared-file vintage\n"),
    );
    assert_eq!(changed_comment.exit_code, 0);
    assert_ne!(
        string_field(&original.payload_json, "digest"),
        string_field(&changed_comment.payload_json, "digest")
    );
    assert_ne!(
        string_field(&original.payload_json, "sha256"),
        string_field(&changed_comment.payload_json, "sha256")
    );
    assert!(
        changed_comment
            .payload_json
            .contains("\"total_geo_oz\":\"3640000\"")
    );
    let changed_price = run(
        &root,
        &EXAMPLE.replace(
            "gold_price_per_oz = \"4500\"",
            "gold_price_per_oz = \"9000\"",
        ),
    );
    assert_eq!(changed_price.exit_code, 0, "{}", changed_price.to_json());
    assert!(
        changed_price
            .payload_json
            .contains("\"total_geo_oz\":\"3420000\"")
    );
    assert!(
        changed_price
            .payload_json
            .contains("\"difference_from_reference_oz\":\"-440000\"")
    );
    let silver_without_price = EXAMPLE.replace(
        "metals = \"gold,copper\"",
        "metals = \"gold,copper,silver\"",
    ) + "\n[[quantity]]\nmetal = \"silver\"\nunit = \"oz\"\namount = \"100\"\n";
    for (text, code) in [
        (
            EXAMPLE.replace("unit = \"lb\"", "unit = \"kt\""),
            "FMINE-REF-107",
        ),
        (
            EXAMPLE.replace("gold_price_per_oz = \"3000\"", "gold_price_per_oz = \"0\""),
            "FMINE-REF-109",
        ),
        (silver_without_price, "FMINE-REF-201"),
    ] {
        let output = run(&root, &text);
        assert_ne!(output.exit_code, 0, "{text}");
        assert_eq!(output.refusal.unwrap().code, code);
        assert!(!output.payload_json.contains("total_geo_oz"));
    }
}

// These are invented byte-verification and reader-role fixtures, not published filings or human reviews.
const FILING: &str = "Production.pdf";
const FILING_BYTES: &[u8] = b"%PDF-1.7 Invented GEO statement; not a parsed issuer document.";
const FILING_BASIS: &str = "subject=example_mine;ownership=full;basis=reported production;population=declared gold and copper;currency=USD;metals=gold,copper;reference_deck=budget;reference_version=2032-v1;reference_basis=budget prices;comparison_deck=realized;comparison_version=2032-FY;comparison_basis=realized prices;definition_page=2;definition_table=Definitions;definition_row=Production GEO;definition_col=Basis";

#[derive(Clone)]
struct FilingRow {
    quantity: String,
    row: String,
    col: String,
    token: String,
    unit: String,
    basis: String,
    period: String,
    reader: String,
}

fn filing_rows() -> Vec<FilingRow> {
    let mut rows = Vec::new();
    for (role, token, unit) in [
        ("gold_produced", "3200", "koz"),
        ("copper_produced", "440", "Mlb"),
        ("reference_gold_price", "3000", "USD/oz"),
        ("reference_copper_price", "4.50", "USD/lb"),
        ("comparison_gold_price", "4500", "USD/oz"),
        ("comparison_copper_price", "4.50", "USD/lb"),
    ] {
        for reader in ["synthetic_reader_a", "synthetic_reader_b"] {
            rows.push(FilingRow {
                quantity: format!("geo_example_{role}"),
                row: role.into(),
                col: "2032".into(),
                token: token.into(),
                unit: unit.into(),
                basis: FILING_BASIS.into(),
                period: "2032FY".into(),
                reader: reader.into(),
            });
        }
    }
    rows
}

struct FilingFixture {
    root: PathBuf,
    issuer: &'static str,
}

impl FilingFixture {
    fn new(issuer: &'static str, document_present: bool) -> Self {
        let root = root();
        for directory in ["docs", "registries/sources", "registries/transcriptions"] {
            fs::create_dir_all(root.join(directory)).unwrap();
        }
        if document_present {
            fs::write(root.join("docs").join(FILING), FILING_BYTES).unwrap();
        }
        fs::write(
            root.join(format!("registries/sources/{issuer}.toml")),
            format!(
                "schema = \"fmine.sources.v1\"\nissuer = \"{issuer}\"\ncorpus_dir = \"docs\"\n\
                 retrieved_utc = \"2033-02-01T00:00:00Z\"\nurl_prefix = \"https://example.invalid/\"\n\
                 [[subject]]\nname = \"Invented GEO Issuer\"\n\
                 [[document]]\nfile = \"{FILING}\"\nkind = \"mda\"\nurl = \"https://example.invalid/{FILING}\"\n\
                 url_basis = \"W1 table\"\npublished_at = \"2033-02-01\"\n\
                 published_at_basis = \"FACT: invented test publication only\"\n\
                 pages = 3\nbytes = {}\nsha256 = \"{}\"\n",
                FILING_BYTES.len(),
                sha256(FILING_BYTES).to_hex()
            ),
        )
        .unwrap();
        let fixture = Self { root, issuer };
        fixture.write_readings(&filing_rows());
        fixture
    }

    fn write_readings(&self, rows: &[FilingRow]) {
        let mut text = format!(
            "schema = \"fmine.transcriptions.v1\"\nissuer = \"{}\"\n",
            self.issuer
        );
        for row in rows {
            write!(
                text,
                "\n[[entry]]\ndoc = \"{FILING}\"\ndoc_sha256 = \"{}\"\npage = 1\n\
                 table = \"Invented production and prices\"\nrow = \"{}\"\ncol = \"{}\"\n\
                 token = \"{}\"\nquantity = \"{}\"\nunit = \"{}\"\nbasis = \"{}\"\n\
                 period = \"{}\"\nreader = \"{}\"\n",
                sha256(FILING_BYTES).to_hex(),
                row.row,
                row.col,
                row.token,
                row.quantity,
                row.unit,
                row.basis,
                row.period,
                row.reader
            )
            .unwrap();
        }
        fs::write(
            self.root
                .join(format!("registries/transcriptions/{}.toml", self.issuer)),
            text,
        )
        .unwrap();
    }

    fn command(&self) -> Vec<String> {
        args(&[
            "metrics",
            "geo",
            "--issuer",
            self.issuer,
            "--document",
            FILING,
            "--series",
            "geo_example",
            "--period",
            "2032FY",
            "--as-of",
            "2033-02-01",
        ])
    }

    fn run(&self) -> Envelope {
        invoke(&self.command(), &self.root).0
    }
}

fn assert_filing_refusal(output: Envelope, code: &str) {
    assert_ne!(output.exit_code, 0, "{}", output.to_json());
    assert_eq!(output.refusal.as_ref().unwrap().code, code);
    assert!(!output.payload_json.contains("total_geo_oz"));
}

#[test]
fn filing_geo_authenticates_readings_and_reproduces_gb27_through_the_binary() {
    let fixture = FilingFixture::new("synthetic", true);
    let output = fixture.run();
    assert_eq!(output.exit_code, 0, "{}", output.to_json());
    let json = output.to_json();
    for expected in [
        "\"schema\":\"fmine.production-geo.filing.v1\"",
        "\"mode\":\"registered_filing\"",
        "\"total_geo_oz\":\"3860000\"",
        "\"total_geo_oz\":\"3640000\"",
        "\"difference_from_reference_oz\":\"-220000\"",
        "\"raw_token\":\"4.50\"",
        "\"printed_step\":\"1/100\"",
        "\"scale\":\"1000000\"",
        "\"normalized_amount\":\"440000000\"",
        "synthetic_reader_a",
        "synthetic_reader_b",
        "definition_table=Definitions",
        "Synthetic filing example with invented inputs.",
        "\"reserve_disclosure_claim\":false",
        "\"execution_authorized\":false",
        "\"geotechnical_signoff\":false",
        "\"regulatory_compliance_claim\":false",
    ] {
        assert!(json.contains(expected), "missing {expected}: {json}");
    }
    assert!(json.contains(&sha256(FILING_BYTES).to_hex()));
    assert_eq!(json, fixture.run().to_json());
    for (format, expected) in [
        ("json", json),
        ("markdown", output.rendered_markdown.unwrap()),
    ] {
        let result = Command::new(binary())
            .args(fixture.command())
            .args(["--format", format, "--workspace"])
            .arg(&fixture.root)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(0), "{:?}", result.stderr);
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!("{expected}\n")
        );
    }
}

#[test]
fn filing_geo_is_order_stable_and_binds_original_precision_and_changed_values() {
    let fixture = FilingFixture::new("geo_fixture", true);
    let original = fixture.run();
    assert_eq!(original.exit_code, 0, "{}", original.to_json());
    let mut rows = filing_rows();
    rows.reverse();
    fixture.write_readings(&rows);
    assert_eq!(original.to_json(), fixture.run().to_json());
    for row in &mut rows {
        if row.quantity == "geo_example_gold_produced" {
            row.token = "3200.0".into();
        }
    }
    fixture.write_readings(&rows);
    let precision = fixture.run();
    assert_eq!(precision.exit_code, 0, "{}", precision.to_json());
    assert_ne!(
        string_field(&original.payload_json, "digest"),
        string_field(&precision.payload_json, "digest")
    );
    assert!(
        precision
            .payload_json
            .contains("\"total_geo_oz\":\"3860000\"")
    );
    for row in &mut rows {
        if row.quantity == "geo_example_comparison_gold_price" {
            row.token = "9000".into();
        }
    }
    fixture.write_readings(&rows);
    let changed = fixture.run();
    assert_eq!(changed.exit_code, 0, "{}", changed.to_json());
    assert!(
        changed
            .payload_json
            .contains("\"total_geo_oz\":\"3420000\"")
    );
    assert!(
        changed
            .payload_json
            .contains("\"difference_from_reference_oz\":\"-440000\"")
    );
}

#[test]
fn filing_geo_refuses_absent_altered_future_or_unselected_evidence() {
    let missing = FilingFixture::new("synthetic", false);
    let output = missing.run();
    assert!(output.refusal.as_ref().unwrap().what.contains(FILING));
    assert_filing_refusal(output, "FMINE-REF-506");

    let fixture = FilingFixture::new("synthetic", true);
    for (flag, value, code) in [
        ("--document", "Other.pdf", "FMINE-REF-201"),
        ("--as-of", "2033-01-31", "FMINE-REF-108"),
        ("--period", "2031FY", "FMINE-REF-201"),
        ("--series", "missing_series", "FMINE-REF-201"),
    ] {
        let mut command = fixture.command();
        let index = command.iter().position(|word| word == flag).unwrap();
        command[index + 1] = value.into();
        assert_filing_refusal(invoke(&command, &fixture.root).0, code);
    }
    let mut bytes = FILING_BYTES.to_vec();
    bytes[15] ^= 1;
    fs::write(fixture.root.join("docs").join(FILING), bytes).unwrap();
    assert_filing_refusal(fixture.run(), "FMINE-REF-505");
}

#[test]
fn filing_geo_cannot_scope_away_a_reader_disagreement() {
    let fixture = FilingFixture::new("synthetic", true);
    for kind in 0..6 {
        let mut rows = filing_rows();
        match kind {
            0 => rows.truncate(rows.len() - 1),
            1 => rows[0].token = "3199".into(),
            2 => rows[0].period = "2031FY".into(),
            3 => rows[0].quantity = "unrelated_quantity".into(),
            4 => rows[0].unit = "oz".into(),
            _ => {
                rows[0].basis = rows[0]
                    .basis
                    .replace("ownership=full", "ownership=attributable")
            }
        }
        fixture.write_readings(&rows);
        assert_filing_refusal(fixture.run(), "FMINE-REF-202");
    }
}

#[test]
fn filing_geo_keeps_comparative_periods_out_and_never_backfills_a_missing_role() {
    let fixture = FilingFixture::new("synthetic", true);
    let original = fixture.run().to_json();
    let mut rows = filing_rows();
    let comparative = filing_rows().into_iter().map(|mut row| {
        row.col = "2031".into();
        row.period = "2031FY".into();
        row.token = "1".into();
        row
    });
    rows.extend(comparative);
    fixture.write_readings(&rows);
    assert_eq!(original, fixture.run().to_json());
    rows.retain(|row| row.period != "2032FY" || row.quantity != "geo_example_copper_produced");
    fixture.write_readings(&rows);
    assert_filing_refusal(fixture.run(), "FMINE-REF-201");
}

#[test]
fn filing_geo_requires_complete_usable_metals_prices_and_definitions() {
    let fixture = FilingFixture::new("synthetic", true);
    for kind in 0..6 {
        let mut rows = filing_rows();
        for row in &mut rows {
            match kind {
                0 if row.quantity == "geo_example_copper_produced" => row.unit = "kt".into(),
                1 if row.quantity == "geo_example_comparison_gold_price" => row.token = "0".into(),
                2 if row.quantity == "geo_example_copper_produced" => row.token = "-1".into(),
                3 => {
                    row.basis = row
                        .basis
                        .replace("metals=gold,copper", "metals=gold,copper,silver")
                }
                4 => row.basis = row.basis.replace("definition_page=2", "definition_page=4"),
                _ => {}
            }
        }
        if kind == 5 {
            rows.retain(|row| row.quantity != "geo_example_reference_copper_price");
        }
        fixture.write_readings(&rows);
        assert_filing_refusal(
            fixture.run(),
            match kind {
                0 => "FMINE-REF-107",
                1 | 2 => "FMINE-REF-109",
                _ => "FMINE-REF-201",
            },
        );
    }
}

#[test]
fn filing_geo_parser_refuses_ambiguous_modes_duplicates_and_invalid_selectors() {
    let fixture = FilingFixture::new("synthetic", true);
    for (flag, value) in [
        ("--issuer", "../synthetic"),
        ("--series", "not-a-series"),
        ("--period", "2032Q5"),
        ("--period", "1800FY"),
        ("--as-of", "2033-02-30"),
    ] {
        let mut command = fixture.command();
        let index = command.iter().position(|word| word == flag).unwrap();
        command[index + 1] = value.into();
        assert_eq!(invoke(&command, &fixture.root).0.exit_code, 2);
    }
    for extra in [
        vec!["--input", "worksheet.toml"],
        vec!["--issuer", "synthetic"],
        vec!["--document"],
        vec!["--unknown", "value"],
    ] {
        let mut command = fixture.command();
        command.extend(args(&extra));
        assert_eq!(invoke(&command, &fixture.root).0.exit_code, 2);
    }
}

#[test]
fn filing_geo_rounding_is_explicit_and_preserves_the_point_report_through_the_binary() {
    let fixture = FilingFixture::new("synthetic", true);
    let point = fixture.run();
    assert_eq!(point.exit_code, 0, "{}", point.to_json());
    assert!(!point.payload_json.contains("rounding_policy"));
    let point_report = point
        .payload_json
        .split_once(",\"report\":")
        .unwrap()
        .1
        .strip_suffix('}')
        .unwrap();
    let mut command = fixture.command();
    command.extend(args(&["--rounding", "closed-half-step"]));
    let output = invoke(&command, &fixture.root).0;
    assert_eq!(output.exit_code, 0, "{}", output.to_json());
    assert!(
        output
            .payload_json
            .contains("\"schema\":\"fmine.production-geo.filing.v2\"")
    );
    assert!(
        output
            .payload_json
            .contains("\"rounding_policy\":\"closed_half_step\"")
    );
    assert!(
        output
            .payload_json
            .contains(&format!("\"filing_report\":{point_report}"))
    );
    assert!(output.payload_json.contains(
        "\"difference_from_reference_oz\":{\"lo\":\"0\",\"hi\":\"0\",\"endpoints\":\"closed\"}"
    ));
    assert_ne!(
        string_field(&point.payload_json, "digest"),
        string_field(&output.payload_json, "digest")
    );
    let json = output.to_json();
    assert_eq!(json, invoke(&command, &fixture.root).0.to_json());
    for (format, expected) in [
        ("json", json),
        ("markdown", output.rendered_markdown.unwrap()),
    ] {
        let result = Command::new(binary())
            .args(&command)
            .args(["--format", format, "--workspace"])
            .arg(&fixture.root)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(0), "{:?}", result.stderr);
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!("{expected}\n")
        );
    }
    fs::write(fixture.root.join("docs").join(FILING), b"altered").unwrap();
    assert_filing_refusal(invoke(&command, &fixture.root).0, "FMINE-REF-505");
}

#[test]
fn filing_geo_rounding_reaches_the_exact_shared_quantity_known_answer() {
    let fixture = FilingFixture::new("synthetic", true);
    let mut rows = filing_rows();
    rows.retain(|row| row.quantity != "geo_example_gold_produced");
    for row in &mut rows {
        row.basis = row.basis.replace("metals=gold,copper", "metals=copper");
        let (token, unit) = match row.quantity.as_str() {
            "geo_example_copper_produced" => ("10", "lb"),
            "geo_example_reference_gold_price" => ("2", "USD/oz"),
            "geo_example_reference_copper_price" => ("1", "USD/lb"),
            "geo_example_comparison_gold_price" => ("4", "USD/oz"),
            "geo_example_comparison_copper_price" => ("3", "USD/lb"),
            _ => unreachable!(),
        };
        row.token = token.into();
        row.unit = unit.into();
    }
    fixture.write_readings(&rows);
    let mut command = fixture.command();
    command.extend(args(&["--rounding", "closed-half-step"]));
    let output = invoke(&command, &fixture.root).0;
    assert_eq!(output.exit_code, 0, "{}", output.to_json());
    for expected in [
        "\"total_geo_oz\":{\"lo\":\"19/10\",\"hi\":\"21/2\",\"endpoints\":\"closed\"}",
        "\"total_geo_oz\":{\"lo\":\"95/18\",\"hi\":\"21/2\",\"endpoints\":\"closed\"}",
        "\"difference_from_reference_oz\":{\"lo\":\"-14/3\",\"hi\":\"42/5\",\"endpoints\":\"closed\"}",
    ] {
        assert!(
            output.payload_json.contains(expected),
            "{expected}: {}",
            output.to_json()
        );
    }
}

#[test]
fn filing_geo_rounding_rejects_unknown_duplicate_and_worksheet_policies() {
    let fixture = FilingFixture::new("synthetic", true);
    for extra in [
        vec!["--rounding", "nearest"],
        vec!["--rounding"],
        vec![
            "--rounding",
            "closed-half-step",
            "--rounding",
            "closed-half-step",
        ],
    ] {
        let mut command = fixture.command();
        command.extend(args(&extra));
        assert_eq!(invoke(&command, &fixture.root).0.exit_code, 2);
    }
    let command = args(&[
        "metrics",
        "geo",
        "--input",
        "worksheet.toml",
        "--rounding",
        "closed-half-step",
    ]);
    assert_eq!(invoke(&command, &fixture.root).0.exit_code, 2);
}
