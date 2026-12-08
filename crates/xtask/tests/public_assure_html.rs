#![cfg(test)]

//! DESIGN (BD-059): the principal assurance report retains mapped HTML source Claims and exact
//! comparisons to the same workbook release. Every source in these scenarios is invented.

#![allow(clippy::expect_used)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, OutputFormat};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{self, Json};
use fmine_io::xlsx::{MinimalCell, MinimalSheet, MinimalStyles, build_minimal_xlsx_styled};

const ISSUER: &str = "assure_html";
const REGISTRY: &str = "registries/sources/assure_html.toml";
const MAPPING: &str = "html-claims.toml";
const BASELINE: [&str; 4] = ["assure", "public", "--issuer", ISSUER];
const ASSURE: [&str; 6] = [
    "assure",
    "public",
    "--issuer",
    ISSUER,
    "--html-definitions",
    MAPPING,
];
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn workbook() -> Vec<u8> {
    let text = |at: &str, value: &str| (at.into(), MinimalCell::Text(value.into()));
    let number = |at: &str, value: &str| {
        (
            at.into(),
            MinimalCell::Styled {
                raw: value.into(),
                xf: 1,
            },
        )
    };
    build_minimal_xlsx_styled(
        &[MinimalSheet {
            name: "QTD".into(),
            hidden: false,
            cells: vec![
                text("A1", "Summary of Operations"),
                text("A3", "For the three months ended March 31,"),
                number("B3", "2030"),
                text("B4", "Gold produced (000s ozs attributable share)"),
                text("C4", "Gold sold (000s ozs attributable share)"),
                text("D4", "All-In sustaining costs ($/oz)1"),
                text("A5", "Total Gold"),
                number("B5", "4100"),
                number("C5", "4200"),
                number("D5", "2117"),
            ],
        }],
        Some(&MinimalStyles {
            num_fmts: vec![(164, "0".into())],
            xfs: vec![0, 164],
        }),
    )
}

fn add_html(root: &Path, file: &str, release: &str, published: &str, cost: &str) {
    let html = format!(
        "<table>\n<tr><th>Total Gold</th><th colspan=\"2\">Attributable</th></tr>\n\
        <tr><th>Metric</th><th>2030Q1</th><th>Unit</th></tr>\n\
        <tr><th>AISC</th><td>{cost}</td><td>US$/oz sold</td></tr>\n\
        <tr><th>Gold sold</th><td>4200</td><td>koz</td></tr>\n</table>"
    );
    std::fs::write(root.join("corpus").join(file), &html).expect("invented HTML bytes");
    let source = root.join(REGISTRY);
    let mut registry = std::fs::read_to_string(&source).expect("source registry");
    write!(
        registry,
        "\n[[html]]\nfile = \"{file}\"\nrelease = \"{release}\"\n\
        url = \"https://example.invalid/{file}\"\nurl_basis = \"fetched and verified 2030-08-02\"\n\
        published_at = \"{published}\"\npublished_at_basis = \"FACT: invented fixture date\"\n\
        bytes = {}\nsha256 = \"{}\"\n",
        html.len(),
        sha256(html.as_bytes()).to_hex()
    )
    .expect("HTML registration");
    std::fs::write(source, registry).expect("save source registration");
    let mapping_path = root.join(MAPPING);
    let mut mapping = std::fs::read_to_string(&mapping_path).expect("mapping header");
    let prefix = file.strip_suffix(".html").expect("fixture HTML extension");
    for (id, row, metric, unit) in [
        ("aisc", 3, "AISC", "US$/oz sold"),
        ("sold", 4, "Gold sold", "koz"),
    ] {
        write!(
            mapping,
            "\n[[claim]]\nid = \"{prefix}_{id}\"\nfile = \"{file}\"\ntable = 1\ncell = \"B{row}\"\n\
            subject_cell = \"A1\"\nsubject_label = \"Total Gold\"\n\
            period_cell = \"B2\"\nperiod_label = \"2030Q1\"\n\
            metric_cell = \"A{row}\"\nmetric_label = \"{metric}\"\n\
            unit_cell = \"C{row}\"\nunit_label = \"{unit}\"\n\
            ownership_cell = \"B1\"\nownership_label = \"Attributable\"\n"
        )
        .expect("explicit label mapping");
    }
    std::fs::write(mapping_path, mapping).expect("save HTML mappings");
}

fn workspace(cost: &str, release: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "fmine-assure-html-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("corpus")).expect("source directory");
    std::fs::create_dir_all(root.join("registries/sources")).expect("registry directory");
    let bytes = workbook();
    std::fs::write(root.join("corpus/Stats.xlsx"), &bytes).expect("real generated XLSX");
    let registry = format!(
        "schema = \"fmine.sources.v1\"\nissuer = \"{ISSUER}\"\ncorpus_dir = \"corpus\"\n\
        retrieved_utc = \"invented fixture\"\nurl_prefix = \"https://example.invalid/\"\n\
        \n[[source]]\nfile = \"Stats.xlsx\"\nkind = \"mine_stats\"\nquarter = \"2030Q1\"\n\
        path = \"Stats.xlsx\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\n\
        \n[[subject]]\nname = \"Total Gold\"\n",
        bytes.len(),
        sha256(&bytes).to_hex()
    );
    std::fs::write(root.join(REGISTRY), registry).expect("register workbook");
    std::fs::write(
        root.join(MAPPING),
        format!("schema = \"fmine.html-claims.v1\"\nissuer = \"{ISSUER}\"\n"),
    )
    .expect("mapping header");
    add_html(&root, "Original.html", release, "2030-05-01", cost);
    root
}

fn add_tables(root: &Path) {
    let bytes = b"%PDF-1.7 invented table fixture, not an issuer filing";
    std::fs::write(root.join("corpus/Table.pdf"), bytes).expect("invented PDF");
    let path = root.join(REGISTRY);
    let mut registry = std::fs::read_to_string(&path).expect("source registry");
    write!(
        registry,
        "\n[[document]]\nfile = \"Table.pdf\"\ndir = \"corpus\"\nkind = \"mda\"\n\
        url = \"https://example.invalid/Table.pdf\"\nurl_basis = \"W1 table\"\n\
        published_at = \"2030-05-02\"\npublished_at_basis = \"FACT: invented fixture date\"\n\
        pages = 1\nbytes = {}\nsha256 = \"{}\"\n",
        bytes.len(),
        sha256(bytes).to_hex()
    )
    .expect("register table source");
    std::fs::write(path, registry).expect("save PDF registration");
    let mut definitions = format!(
        "schema = \"fmine.table-identities.v1\"\nissuer = \"{ISSUER}\"\n\
        \n[[identity]]\nid = \"addition\"\ndoc = \"Table.pdf\"\nfamily = \"reserves\"\n\
        kind = \"sum\"\ntotal = \"total\"\ntotal_period = \"2030Q1\"\n\
        unit = \"koz\"\nbasis = \"100%\"\nconstruction = \"rounded_once\"\nconvention = \"closed\"\n"
    );
    let mut readings = format!("schema = \"fmine.transcriptions.v1\"\nissuer = \"{ISSUER}\"\n");
    for (quantity, token) in [("first", "2.00"), ("second", "3.00"), ("total", "5.00")] {
        if quantity != "total" {
            write!(
                definitions,
                "\n[[term]]\nidentity = \"addition\"\nquantity = \"{quantity}\"\n\
                period = \"2030Q1\"\nsign = 1\nrole = \"member\"\n"
            )
            .expect("table member");
        }
        for reader in ["reader_a", "reader_b"] {
            write!(
                readings,
                "\n[[entry]]\ndoc = \"Table.pdf\"\ndoc_sha256 = \"{}\"\npage = 1\n\
                table = \"Invented table\"\nrow = \"{quantity}\"\ncol = \"2030Q1\"\n\
                token = \"{token}\"\nquantity = \"{quantity}\"\nunit = \"koz\"\n\
                basis = \"100%\"\nperiod = \"2030Q1\"\nreader = \"{reader}\"\n",
                sha256(bytes).to_hex()
            )
            .expect("independent table reading");
        }
    }
    std::fs::write(root.join("tables.toml"), definitions).expect("table definitions");
    std::fs::create_dir_all(root.join("registries/transcriptions")).expect("reading directory");
    std::fs::write(
        root.join("registries/transcriptions/assure_html.toml"),
        readings,
    )
    .expect("agreed table readings");
}

fn invoke(root: &Path, args: &[&str]) -> Envelope {
    let (report, format) = fmine_cli::invoke(
        &args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
        root,
    );
    assert_eq!(format, OutputFormat::Json);
    report
}

fn success(root: &Path, args: &[&str]) -> Envelope {
    let report = invoke(root, args);
    assert_eq!(report.exit_code, 0, "{}", report.to_json());
    assert_eq!(report.status, "ok");
    assert!(report.refusal.is_none());
    report
}

fn value(report: &Envelope) -> Json {
    json::parse(report.payload_json.as_bytes()).expect("complete JSON payload")
}

fn get<'a>(object: &'a Json, key: &str) -> &'a Json {
    object.get(key).expect(key)
}

fn text<'a>(object: &'a Json, key: &str) -> &'a str {
    get(object, key).as_str().expect(key)
}

fn array<'a>(object: &'a Json, key: &str) -> &'a [Json] {
    get(object, key).as_array().expect(key)
}

fn appendix(payload: &Json) -> &Json {
    get(payload, "declared_html")
}

fn comparisons(payload: &Json) -> &[Json] {
    array(get(appendix(payload), "comparisons"), "rows")
}

fn comparison<'a>(payload: &'a Json, metric: &str) -> &'a Json {
    comparisons(payload)
        .iter()
        .find(|row| text(row, "metric") == metric)
        .expect("one comparison for this HTML metric")
}

fn refused(report: Envelope, code: &str) {
    assert_ne!(report.exit_code, 0, "{}", report.to_json());
    assert_eq!(report.status, "refused");
    assert!(report.to_json().contains(code), "{}", report.to_json());
    assert_eq!(report.payload_json, "null");
    assert!(report.anchor_id.is_none());
    assert!(report.certificate.is_none());
    assert!(report.rendered_markdown.is_none());
}

#[test]
fn complete_html_claims_and_workbook_comparisons_preserve_the_identity_certificate_scope() {
    let root = workspace("2117", "2030Q1");
    let baseline = success(&root, &BASELINE);
    let standalone = success(
        &root,
        &[
            "html",
            "claims",
            "--issuer",
            ISSUER,
            "--definitions",
            MAPPING,
        ],
    );
    let combined = success(&root, &ASSURE);
    assert_eq!(combined.anchor_id, baseline.anchor_id);
    assert_eq!(combined.certificate, baseline.certificate);
    let payload = value(&combined);
    let html = appendix(&payload);
    assert_eq!(text(html, "schema"), "fmine.assurance-html.v1");
    assert_eq!(
        get(html, "identity_certificate_covers_appendix"),
        &Json::Bool(false)
    );
    assert_eq!(
        text(html, "identity_anchor_id"),
        baseline.anchor_id.as_deref().expect("anchor")
    );
    assert_eq!(
        text(html, "identity_certificate"),
        baseline.certificate.as_deref().expect("certificate")
    );
    assert_eq!(
        text(html, "assurance_payload_sha256"),
        sha256(baseline.payload_json.as_bytes()).to_hex()
    );
    assert_eq!(text(html, "digest").len(), 64);
    assert_eq!(get(html, "assessment"), &value(&standalone));
    let mut unchanged = payload.clone();
    if let Json::Object(fields) = &mut unchanged {
        fields.retain(|(name, _)| name != "declared_html");
    }
    assert_eq!(unchanged, value(&baseline));
    let assessed = get(html, "assessment");
    assert_eq!(array(assessed, "claims").len(), 2);
    assert_eq!(get(assessed, "gate_eligible"), &Json::Bool(false));
    for row in array(assessed, "claims") {
        let cell = get(get(row, "claim"), "value");
        assert_eq!(text(get(cell, "scope"), "kind"), "company");
        assert_eq!(text(cell, "subject"), "Total Gold");
        assert_eq!(text(cell, "period"), "2030Q1");
        assert_eq!(text(cell, "vintage"), "2030Q1");
        assert_eq!(array(row, "interpretations").len(), 6);
    }
    assert_eq!(
        text(get(html, "comparisons"), "schema"),
        "fmine.html-workbook-comparisons.v1"
    );
    assert_eq!(comparisons(&payload).len(), 2);
    let workbook_hash = sha256(&workbook()).to_hex();
    for row in comparisons(&payload) {
        assert_eq!(text(row, "state"), "equal");
        assert_eq!(text(row, "period"), "2030Q1");
        assert_eq!(text(row, "release"), "2030Q1");
        assert_eq!(array(row, "workbook_claims").len(), 1);
        let source = &array(row, "workbook_claims")[0];
        assert_eq!(text(source, "sha256"), workbook_hash);
        assert!(text(source, "at").starts_with("Stats.xlsx:QTD!"));
        assert!(!array(row, "labels").is_empty());
        for label in array(row, "labels") {
            assert_eq!(text(label, "sha256"), workbook_hash);
        }
    }
    let cost = comparison(&payload, "html:aisc_usd_per_oz_sold");
    assert_eq!(
        text(get(cost, "denominator_claim"), "at"),
        "Stats.xlsx:QTD!C5"
    );
    let markdown = combined
        .rendered_markdown
        .as_deref()
        .expect("HTML assurance Markdown");
    assert!(
        markdown.starts_with(
            baseline
                .rendered_markdown
                .as_deref()
                .expect("baseline Markdown")
        )
    );
    assert!(
        markdown.contains(
            standalone
                .rendered_markdown
                .as_deref()
                .expect("standalone HTML Markdown")
        )
    );
    for evidence in [
        "Original.html",
        "Stats.xlsx:QTD!D5",
        "Stats.xlsx:QTD!C5",
        &workbook_hash,
    ] {
        assert!(markdown.contains(evidence), "missing {evidence}");
    }
    assert_eq!(combined.to_json(), success(&root, &ASSURE).to_json());
}

#[test]
fn exact_printed_rounding_and_material_disagreements_remain_distinct_findings() {
    for (printed, state) in [("2117.4", "rounding_overlap"), ("2118.0", "different")] {
        let root = workspace(printed, "2030Q1");
        let report = success(&root, &ASSURE);
        let payload = value(&report);
        let row = comparison(&payload, "html:aisc_usd_per_oz_sold");
        // XLSX integer 2117 encloses [2116.5, 2117.5]; HTML tenths have half-step 0.05.
        assert_eq!(text(row, "state"), state);
        assert_eq!(text(row, "html_value"), printed);
        assert_eq!(
            text(comparison(&payload, "html:gold_sales_koz"), "state"),
            "equal"
        );
        assert!(
            report
                .rendered_markdown
                .as_deref()
                .expect("findings Markdown")
                .contains(printed)
        );
    }
}

#[test]
fn placeholders_and_other_release_claims_cannot_become_numeric_matches() {
    let root = workspace("—", "2030Q1");
    let payload = value(&success(&root, &ASSURE));
    assert_eq!(
        text(comparison(&payload, "html:aisc_usd_per_oz_sold"), "state"),
        "unavailable"
    );
    assert_eq!(
        text(comparison(&payload, "html:aisc_usd_per_oz_sold"), "reason"),
        "unusable_numeric_assertion"
    );
    let root = workspace("2117", "2030Q2");
    let payload = value(&success(&root, &ASSURE));
    assert_eq!(
        array(get(appendix(&payload), "assessment"), "claims").len(),
        2
    );
    for row in comparisons(&payload) {
        assert_eq!(text(row, "state"), "unavailable");
        assert_eq!(text(row, "reason"), "missing_workbook_counterpart");
        assert_eq!(text(row, "release"), "2030Q2");
        assert!(array(row, "workbook_claims").is_empty());
    }
}

#[test]
fn mapping_changes_bind_new_claims_without_changing_the_workbook_certificate() {
    let root = workspace("2117", "2030Q1");
    let before = success(&root, &ASSURE);
    let path = root.join(MAPPING);
    let mapping = std::fs::read_to_string(&path).expect("mapping bytes");
    let changed = mapping.replace("Original_aisc", "Renamed_aisc");
    std::fs::write(path, &changed).expect("change explicit mapping identity");
    let after = success(&root, &ASSURE);
    assert_eq!(before.anchor_id, after.anchor_id);
    assert_eq!(before.certificate, after.certificate);
    let (before, after) = (value(&before), value(&after));
    assert_eq!(
        get(appendix(&before), "assurance_payload_sha256"),
        get(appendix(&after), "assurance_payload_sha256")
    );
    assert_ne!(
        get(appendix(&before), "digest"),
        get(appendix(&after), "digest")
    );
    let assessment = get(appendix(&after), "assessment");
    assert_eq!(
        text(get(assessment, "definitions"), "sha256"),
        sha256(changed.as_bytes()).to_hex()
    );
    assert_ne!(
        get(get(appendix(&before), "assessment"), "claims_digest"),
        get(assessment, "claims_digest")
    );
    assert!(
        comparisons(&after)
            .iter()
            .all(|row| text(row, "state") == "equal")
    );
}

#[test]
fn absent_altered_and_mislabeled_html_refuse_the_combined_report_atomically() {
    for mode in ["missing", "altered", "missing_mapping", "wrong_label"] {
        let root = workspace("2117", "2030Q1");
        let code = match mode {
            "missing" => {
                std::fs::rename(
                    root.join("corpus/Original.html"),
                    root.join("corpus/Original.held"),
                )
                .expect("retain unavailable HTML");
                "FMINE-REF-506"
            }
            "altered" => {
                std::fs::write(root.join("corpus/Original.html"), b"altered source bytes")
                    .expect("tamper HTML bytes");
                "FMINE-REF-505"
            }
            "missing_mapping" => {
                std::fs::rename(root.join(MAPPING), root.join("mapping.held"))
                    .expect("retain unavailable mapping");
                "FMINE-REF-506"
            }
            _ => {
                let path = root.join(MAPPING);
                let mapping = std::fs::read_to_string(&path).expect("mapping bytes");
                std::fs::write(
                    path,
                    mapping.replace("metric_label = \"AISC\"", "metric_label = \"TCC\""),
                )
                .expect("mismatched label");
                "FMINE-REF-208"
            }
        };
        refused(invoke(&root, &ASSURE), code);
    }
}

#[test]
fn html_publication_cut_excludes_unopened_later_sources_and_leaves_workbooks_retrospective() {
    let root = workspace("2117", "2030Q1");
    add_html(&root, "Later.html", "2030Q2", "2030-08-01", "9999");
    std::fs::rename(
        root.join("corpus/Later.html"),
        root.join("corpus/Later.held"),
    )
    .expect("retain future source outside cut");
    let mut args = ASSURE.to_vec();
    args.extend(["--html-as-of", "2030-05-01"]);
    let report = success(&root, &args);
    let payload = value(&report);
    let html = appendix(&payload);
    assert_eq!(text(html, "html_as_of"), "2030-05-01");
    let assessed = get(html, "assessment");
    assert_eq!(text(assessed, "as_of"), "2030-05-01");
    assert_eq!(array(assessed, "claims").len(), 2);
    assert_eq!(array(assessed, "sources").len(), 1);
    assert_eq!(array(assessed, "excluded_sources").len(), 1);
    assert_eq!(
        text(&array(assessed, "excluded_sources")[0], "file"),
        "Later.html"
    );
    assert!(
        comparisons(&payload)
            .iter()
            .all(|row| text(row, "state") == "equal")
    );
    *args.last_mut().expect("HTML cut") = "2030-04-30";
    let excluded = success(&root, &args);
    let payload = value(&excluded);
    assert!(array(get(appendix(&payload), "assessment"), "claims").is_empty());
    assert_eq!(
        array(get(appendix(&payload), "assessment"), "excluded_sources").len(),
        2
    );
    assert!(comparisons(&payload).is_empty());
    assert_eq!(report.anchor_id, excluded.anchor_id);
    assert_eq!(report.certificate, excluded.certificate);
    assert!(excluded.payload_json.contains("Stats.xlsx:QTD!D5"));
    refused(invoke(&root, &ASSURE), "FMINE-REF-506");
}

#[test]
fn table_and_html_supplements_keep_complete_assessments_and_bind_in_declared_order() {
    let root = workspace("2117", "2030Q1");
    add_tables(&root);
    let mut tables = BASELINE.to_vec();
    tables.extend([
        "--definitions",
        "tables.toml",
        "--table-as-of",
        "2030-05-02",
    ]);
    let table_report = success(&root, &tables);
    let mut combined_args = tables.clone();
    combined_args.extend(["--html-definitions", MAPPING, "--html-as-of", "2030-05-01"]);
    let combined = success(&root, &combined_args);
    let payload = value(&combined);
    assert_eq!(
        get(&payload, "declared_tables"),
        get(&value(&table_report), "declared_tables")
    );
    assert_eq!(
        text(appendix(&payload), "assurance_payload_sha256"),
        sha256(table_report.payload_json.as_bytes()).to_hex()
    );
    assert_eq!(combined.certificate, table_report.certificate);
    assert_eq!(
        text(get(&payload, "declared_tables"), "table_as_of"),
        "2030-05-02"
    );
    assert_eq!(text(appendix(&payload), "html_as_of"), "2030-05-01");
    assert_eq!(comparisons(&payload).len(), 2);
    std::fs::write(root.join("both.json"), combined.to_json()).expect("save combined report");
    let replay = [
        "assure",
        "replay",
        "both.json",
        "--issuer",
        ISSUER,
        "--html-definitions",
        MAPPING,
        "--html-as-of",
        "2030-05-01",
        "--definitions",
        "tables.toml",
        "--table-as-of",
        "2030-05-02",
    ];
    success(&root, &replay);
    let missing_table = invoke(&root, &replay[..9]);
    assert_ne!(missing_table.exit_code, 0);
    assert!(missing_table.to_json().contains("FMINE-REF-505"));
}

#[test]
fn replay_requires_the_same_mapping_and_explicit_html_cut() {
    let root = workspace("2117", "2030Q1");
    let mut args = ASSURE.to_vec();
    args.extend(["--html-as-of", "2030-05-01"]);
    let report = success(&root, &args);
    std::fs::write(root.join("saved.json"), report.to_json()).expect("save complete report");
    let mut replay = vec![
        "assure",
        "replay",
        "saved.json",
        "--issuer",
        ISSUER,
        "--html-definitions",
        MAPPING,
        "--html-as-of",
        "2030-05-01",
    ];
    success(&root, &replay);
    let omitted = invoke(&root, &replay[..5]);
    assert_ne!(omitted.exit_code, 0);
    assert!(omitted.to_json().contains("FMINE-REF-505"));
    *replay.last_mut().expect("HTML cut") = "2030-05-02";
    let changed_cut = invoke(&root, &replay);
    assert_ne!(changed_cut.exit_code, 0);
    assert!(changed_cut.to_json().contains("FMINE-REF-505"));
    *replay.last_mut().expect("HTML cut") = "2030-05-01";
    let path = root.join(MAPPING);
    let mapping = std::fs::read_to_string(&path).expect("mapping bytes");
    std::fs::write(path, mapping.replace("Original_aisc", "Renamed_aisc"))
        .expect("change replay mapping");
    let changed_mapping = invoke(&root, &replay);
    assert_ne!(changed_mapping.exit_code, 0);
    assert!(changed_mapping.to_json().contains("FMINE-REF-505"));
}

#[test]
fn html_supplement_options_cannot_be_ignored_or_change_unrelated_selection_modes() {
    let root = workspace("2117", "2030Q1");
    for extra in [
        vec!["--through", "2030Q1"],
        vec!["--synthetic"],
        vec!["--html-definitions", MAPPING],
        vec!["--html-as-of", "2030-02-30"],
        vec!["--html-as-of", "2030-05-01", "--html-as-of", "2030-05-02"],
    ] {
        let mut args = ASSURE.to_vec();
        args.extend(extra);
        let report = invoke(&root, &args);
        assert_eq!(report.exit_code, 2, "{}", report.to_json());
    }
    let mut orphan = BASELINE.to_vec();
    orphan.extend(["--html-as-of", "2030-05-01"]);
    assert_eq!(invoke(&root, &orphan).exit_code, 2);
}

// The same real-binary seam as the existing HTML/table tests; never build or silently skip here.
fn binary() -> PathBuf {
    if let Some(path) = std::env::var_os("FMINE_TEST_BINARY") {
        return PathBuf::from(path);
    }
    std::env::current_exe()
        .expect("current test executable")
        .ancestors()
        .find(|path| {
            path.file_name()
                .is_some_and(|name| name == "deps" || name == "build")
        })
        .and_then(Path::parent)
        .expect("Cargo profile directory; set FMINE_TEST_BINARY otherwise")
        .join(format!("fmine{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn actual_binary_renders_the_same_html_assurance_json_and_markdown() {
    let root = workspace("2117", "2030Q1");
    let report = success(&root, &ASSURE);
    for (format, expected) in [
        ("json", report.to_json()),
        (
            "markdown",
            report.rendered_markdown.expect("combined Markdown"),
        ),
    ] {
        let output = Command::new(binary())
            .args(ASSURE)
            .args(["--format", format, "--workspace"])
            .arg(&root)
            .output()
            .expect("execute real fmine rendering");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).expect("UTF-8 output"),
            format!("{expected}\n")
        );
    }
}

#[cfg(unix)]
fn initialize_issuance(root: &Path) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut key = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(root.join("release.key"))
        .expect("test-only local release capability");
    key.write_all(&[29; 32]).expect("release capability bytes");
    success(
        root,
        &[
            "reliance",
            "init",
            "--journal",
            "reliance.log",
            "--release-key",
            "release.key",
        ],
    );
}

#[cfg(unix)]
fn issue_in_journal(
    root: &Path,
    journal: &str,
    selection: &[&str],
    output: &str,
    format: &str,
) -> Envelope {
    let head = fmine_io::reliance::Journal::open_read(&root.join(journal), None)
        .expect("read current test journal head")
        .head()
        .to_hex();
    let mut args: Vec<String> = selection.iter().map(|word| (*word).into()).collect();
    args.extend(
        [
            "--output",
            output,
            "--format",
            format,
            "--journal",
            journal,
            "--head",
            &head,
            "--release-key",
            "release.key",
            "--trust-host-clock",
            "--recipient-role",
            "sponsor",
            "--purpose",
            "review",
            "--code-revision",
            "1111111111111111111111111111111111111111",
        ]
        .map(str::to_string),
    );
    fmine_cli::invoke(&args, root).0
}

#[cfg(unix)]
fn issue_selected(root: &Path, selection: &[&str], output: &str, format: &str) -> Envelope {
    issue_in_journal(root, "reliance.log", selection, output, format)
}

#[cfg(unix)]
fn last_issuance_in(root: &Path, journal: &str) -> fmine_claim::reliance::IssuanceRecord {
    fmine_io::reliance::Journal::open_read(&root.join(journal), None)
        .expect("issued journal")
        .ledger()
        .issuances()
        .last()
        .copied()
        .expect("issuance")
        .clone()
}

#[cfg(unix)]
fn last_issuance(root: &Path) -> fmine_claim::reliance::IssuanceRecord {
    last_issuance_in(root, "reliance.log")
}

#[cfg(unix)]
#[test]
fn issued_html_and_table_artifacts_match_the_full_preview_and_recall_every_html_claim() {
    let root = workspace("2117", "2030Q1");
    add_tables(&root);
    initialize_issuance(&root);
    let mut selection = ASSURE.to_vec();
    selection.extend([
        "--html-as-of",
        "2030-05-01",
        "--definitions",
        "tables.toml",
        "--table-as-of",
        "2030-05-02",
    ]);
    let preview = success(&root, &selection);
    let html = fmine_public::html::run(&root, ISSUER, Path::new(MAPPING), Some("2030-05-01"))
        .expect("typed HTML source Claims");
    let mut manifest = None;
    for (format, rendering, output) in [
        ("json", OutputFormat::Json, "issued.json"),
        ("markdown", OutputFormat::Markdown, "issued.md"),
    ] {
        let receipt = issue_selected(&root, &selection, output, format);
        assert_eq!(receipt.exit_code, 0, "{}", receipt.to_json());
        let bytes = std::fs::read(root.join(output)).expect("issued artifact");
        let expected = match rendering {
            OutputFormat::Json => preview.to_json(),
            OutputFormat::Markdown => preview
                .rendered_markdown
                .clone()
                .expect("combined Markdown"),
        };
        assert_eq!(bytes, format!("{expected}\n").as_bytes());
        let record = last_issuance(&root);
        assert_eq!(record.output_digest, fmine_core::blake3_hash(&bytes));
        assert_eq!(record.lane, fmine_claim::reliance::IssuanceLane::Public);
        assert!(
            record
                .output_claims
                .windows(2)
                .all(|pair| pair[0] < pair[1])
        );
        if let Some(prior) = manifest {
            assert_eq!(
                record.input_manifest_root, prior,
                "format does not change selected inputs"
            );
        }
        manifest = Some(record.input_manifest_root);
        for claim in &html.claims {
            assert!(record.output_claims.contains(&claim.cell.claim.claim_id));
        }
        if rendering == OutputFormat::Json {
            let printed = String::from_utf8(bytes).expect("JSON artifact");
            for (at, _) in printed.match_indices("clm_") {
                let id = printed[at..at + 36]
                    .parse()
                    .expect("canonical printed Claim");
                assert!(
                    record.output_claims.contains(&id),
                    "unbound emitted Claim {id}"
                );
            }
        }
    }
    let journal = fmine_io::reliance::Journal::open_read(&root.join("reliance.log"), None)
        .expect("recall journal");
    for claim in &html.claims {
        assert_eq!(
            journal
                .ledger()
                .recall_claim(claim.cell.claim.claim_id)
                .len(),
            2
        );
    }
}

#[cfg(unix)]
#[test]
fn issuance_binds_appendix_bytes_and_each_cut_even_when_numeric_values_are_unchanged() {
    let root = workspace("2117", "2030Q1");
    add_tables(&root);
    initialize_issuance(&root);
    let mut selection = ASSURE.to_vec();
    selection.extend(["--definitions", "tables.toml"]);
    assert_eq!(
        issue_selected(&root, &selection, "initial.json", "json").exit_code,
        0
    );
    let mut prior = last_issuance(&root).input_manifest_root;
    for (index, path) in [MAPPING, "tables.toml"].into_iter().enumerate() {
        let mut bytes = std::fs::read(root.join(path)).expect("captured input");
        bytes.extend_from_slice(b"\n# Different bytes, identical declared values.\n");
        std::fs::write(root.join(path), bytes).expect("change selected input bytes");
        let receipt = issue_selected(&root, &selection, &format!("changed-{index}.json"), "json");
        assert_eq!(receipt.exit_code, 0, "{}", receipt.to_json());
        let changed = last_issuance(&root).input_manifest_root;
        assert_ne!(prior, changed, "{path} must affect the input root");
        prior = changed;
    }
    let prior_output_digest = last_issuance(&root).output_digest;
    let transcription_path = "registries/transcriptions/assure_html.toml";
    let mut bytes = std::fs::read(root.join(transcription_path)).expect("captured transcriptions");
    bytes.extend_from_slice(b"\n# Different bytes, identical declared values.\n");
    std::fs::write(root.join(transcription_path), bytes).expect("change transcription bytes");
    // A comment-only transcription change keeps rendered artifact bytes identical while shifting
    // `input_manifest_root`, so the same journal must refuse under the frozen-record invariant.
    let same_journal = issue_selected(&root, &selection, "changed-2-conflict.json", "json");
    assert_eq!(
        same_journal.refusal.as_ref().map(|r| r.code),
        Some("FMINE-REF-507"),
        "{}",
        same_journal.to_json()
    );
    success(
        &root,
        &[
            "reliance",
            "init",
            "--journal",
            "transcriptions.log",
            "--release-key",
            "release.key",
        ],
    );
    let fresh_receipt = issue_in_journal(
        &root,
        "transcriptions.log",
        &selection,
        "changed-2.json",
        "json",
    );
    assert_eq!(fresh_receipt.exit_code, 0, "{}", fresh_receipt.to_json());
    let fresh_record = last_issuance_in(&root, "transcriptions.log");
    assert_eq!(fresh_record.output_digest, prior_output_digest);
    assert_ne!(
        prior, fresh_record.input_manifest_root,
        "{transcription_path} must affect the input root"
    );
    prior = fresh_record.input_manifest_root;
    for (index, cut) in [
        ["--html-as-of", "2030-05-01"],
        ["--table-as-of", "2030-05-02"],
    ]
    .into_iter()
    .enumerate()
    {
        selection.extend(cut);
        let receipt = issue_selected(&root, &selection, &format!("cut-{index}.json"), "json");
        assert_eq!(receipt.exit_code, 0, "{}", receipt.to_json());
        let changed = last_issuance(&root).input_manifest_root;
        assert_ne!(
            prior, changed,
            "explicit appendix cut must affect the input root"
        );
        prior = changed;
    }
}

#[cfg(unix)]
#[test]
fn failed_appendix_export_writes_neither_artifact_nor_issuance() {
    let root = workspace("2117", "2030Q1");
    initialize_issuance(&root);
    let before = std::fs::read(root.join("reliance.log")).expect("journal before refusal");
    for (index, extra) in [
        vec!["--through", "2030Q1"],
        vec!["--table-as-of", "2030-05-02"],
        vec!["--html-as-of", "2030-02-30"],
    ]
    .into_iter()
    .enumerate()
    {
        let mut selection = ASSURE.to_vec();
        selection.extend(extra);
        let output = format!("invalid-{index}.json");
        assert_eq!(
            issue_selected(&root, &selection, &output, "json").exit_code,
            2
        );
        assert!(!root.join(output).exists());
    }
    std::fs::write(root.join("corpus/Original.html"), b"changed HTML bytes")
        .expect("source mutation");
    let failure = issue_selected(&root, &ASSURE, "changed-source.json", "json");
    assert!(
        failure.to_json().contains("FMINE-REF-505"),
        "{}",
        failure.to_json()
    );
    assert!(!root.join("changed-source.json").exists());
    assert_eq!(
        std::fs::read(root.join("reliance.log")).expect("unchanged journal"),
        before
    );
}
