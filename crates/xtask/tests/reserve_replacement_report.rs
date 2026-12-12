//! Command-level reserve replacement acceptance using invented documents, definitions and readings.
//! Reader roles below are synthetic test inputs, not a claim of human or blind review.

#![cfg(test)]
#![allow(clippy::expect_used, clippy::panic)]

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_cli::{Envelope, OutputFormat, invoke, run};
use fmine_core::hash::sha256;
use fmine_public::sources::{load_issuer_profile, registry_path, transcriptions_path};

const ISSUER: &str = "reserve_fixture";
const PDF: &[u8] =
    b"%PDF-1.7 Invented reserve statement; byte verification fixture, not parsed PDF text.";
const DOC: &str = "Reserve.pdf";
const BINDINGS: &str = "replacement.toml";
const GOLD_BASIS: &str = "attributable_gold_ex_ad";
const GEO_BASIS: &str = "attributable_geo_ex_ad";
static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
struct Row {
    quantity: String,
    row: String,
    col: String,
    token: &'static str,
    unit: &'static str,
    basis: &'static str,
    period: String,
    reader: &'static str,
}

fn readings() -> Vec<Row> {
    let mut rows = Vec::new();
    for (metal, label, basis, net, total, headline) in [
        (
            "gold",
            "Gold",
            GOLD_BASIS,
            ["6.0", "8.0", "10.0"],
            "24.0",
            "220",
        ),
        (
            "geo",
            "GEO",
            GEO_BASIS,
            ["12.0", "18.0", "24.0"],
            "53.9",
            "450",
        ),
    ] {
        for reader in ["synthetic_reader_a", "synthetic_reader_b"] {
            for (index, year) in (2030..=2032).enumerate() {
                for (role, col, token) in [
                    ("net", "net change", net[index]),
                    ("depletion", "depletion", ["(3.0)", "(3.0)", "(6.0)"][index]),
                ] {
                    rows.push(Row {
                        quantity: format!("{metal}_{role}_{year}"),
                        row: year.to_string(),
                        col: format!("{label} {col}"),
                        token,
                        unit: "Moz",
                        basis,
                        period: year.to_string(),
                        reader,
                    });
                }
            }
            for (role, col, token, unit) in [
                ("net_total", "net change", total, "Moz"),
                ("depletion_total", "depletion", "(12.0)", "Moz"),
                ("headline", "headline", headline, "percent"),
            ] {
                rows.push(Row {
                    quantity: format!("{metal}_{role}"),
                    row: "2030-2032 Total".into(),
                    col: format!("{label} {col}"),
                    token,
                    unit,
                    basis,
                    period: "2030-2032".into(),
                    reader,
                });
            }
        }
    }
    rows
}

fn year_binding(metal: &str, year: u16) -> String {
    format!(
        "\n[[year]]\nseries = \"{metal}\"\nyear = {year}\ndoc = \"{DOC}\"\n\
         net_change = \"{metal}_net_{year}\"\ndepletion = \"{metal}_depletion_{year}\"\n"
    )
}

fn bindings() -> String {
    let mut text = format!("schema = \"fmine.reserve-replacement.v1\"\nissuer = \"{ISSUER}\"\n");
    for (metal, basis, kind) in [
        ("gold", GOLD_BASIS, "approximate"),
        ("geo", GEO_BASIS, "rounded"),
    ] {
        write!(
            text,
            "\n[[series]]\nid = \"{metal}\"\ndefinition = \"replacement.{metal}@fixture\"\n\
             start_year = 2030\nend_year = 2032\nunit = \"Moz\"\nbasis = \"{basis}\"\n\
             depletion_sign = \"negative\"\n"
        )
        .expect("series text");
        for year in 2030..=2032 {
            text.push_str(&year_binding(metal, year));
        }
        write!(
            text,
            "\n[[aggregate]]\nseries = \"{metal}\"\ndoc = \"{DOC}\"\n\
             net_change = \"{metal}_net_total\"\ndepletion = \"{metal}_depletion_total\"\n\
             period = \"2030-2032\"\n\n[[headline]]\nseries = \"{metal}\"\ndoc = \"{DOC}\"\n\
             quantity = \"{metal}_headline\"\nperiod = \"2030-2032\"\nkind = \"{kind}\"\n"
        )
        .expect("aggregate and headline text");
    }
    text
}

fn rules() -> String {
    let mut text = String::from("schema = \"fmine.metrics.v1\"\n");
    for (id, family, unit) in [
        ("replacement.gold@fixture", "reserve_replacement", "percent"),
        ("replacement.geo@fixture", "reserve_replacement", "percent"),
        ("geo.deck@fixture", "geo", "oz"),
    ] {
        write!(
            text,
            "\n[[definition]]\nid = \"{id}\"\nfamily = \"{family}\"\nunit = \"{unit}\"\n\
             formula = \"Invented fixture calculation definition\"\n\
             source = \"Synthetic test definition, not an issuer document\"\nevidence = \"E0\"\n"
        )
        .expect("definition text");
    }
    for (id, metal, basis) in [
        ("gold", "gold", GOLD_BASIS),
        ("geo", "gold_equivalent", GEO_BASIS),
    ] {
        write!(
            text,
            "\n[[reserve_replacement]]\ndefinition = \"replacement.{id}@fixture\"\n\
             metal = \"{metal}\"\nwindow_years = 3\namount_unit = \"Moz\"\nbasis = \"{basis}\"\n\
             excludes_acquisitions_divestments = \"true\"\n"
        )
        .expect("rule text");
        if id == "geo" {
            text.push_str("geo_definition = \"geo.deck@fixture\"\n");
        }
    }
    for (year, gold, copper) in [
        (2030, "2000", "4.00"),
        (2031, "2100", "4.20"),
        (2032, "2200", "4.40"),
    ] {
        write!(
            text,
            "\n[[geo_deck]]\ndefinition = \"geo.deck@fixture\"\nyear = {year}\n\
             gold_usd_per_oz = \"{gold}\"\ncopper_usd_per_lb = \"{copper}\"\n"
        )
        .expect("deck text");
    }
    text
}

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(tag: &str, document_present: bool) -> Self {
        let root = std::env::temp_dir().join(format!(
            "fmine-replacement-{tag}-{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("new isolated fixture directory");
        for dir in ["docs", "registries/sources", "registries/transcriptions"] {
            fs::create_dir_all(root.join(dir)).expect("fixture directory");
        }
        if document_present {
            fs::write(root.join("docs").join(DOC), PDF).expect("invented document");
        }
        fs::write(registry_path(&root, ISSUER), format!(
            "schema = \"fmine.sources.v1\"\nissuer = \"{ISSUER}\"\ncorpus_dir = \"docs\"\n\
             retrieved_utc = \"2033-02-01T00:00:00Z\"\nurl_prefix = \"https://example.invalid/\"\n\
             [[subject]]\nname = \"Invented Reserve Issuer\"\n\
             [[document]]\nfile = \"{DOC}\"\nkind = \"mda\"\nurl = \"https://example.invalid/{DOC}\"\n\
             url_basis = \"W1 table\"\npublished_at = \"2033-02-01\"\n\
             published_at_basis = \"FACT: invented test publication only\"\n\
             pages = 4\nbytes = {}\nsha256 = \"{}\"\n", PDF.len(), sha256(PDF).to_hex()
        )).expect("document-only source profile");
        fs::write(root.join(BINDINGS), bindings()).expect("source selections");
        fs::write(root.join("registries/metrics.toml"), rules()).expect("invented metric rules");
        let fixture = Self { root };
        fixture.write_readings(&readings());
        fixture
    }

    fn write_readings(&self, rows: &[Row]) {
        let mut text = format!("schema = \"fmine.transcriptions.v1\"\nissuer = \"{ISSUER}\"\n");
        for row in rows {
            write!(
                text,
                "\n[[entry]]\ndoc = \"{DOC}\"\ndoc_sha256 = \"{}\"\npage = 2\n\
                 table = \"Invented reserve replacement\"\nrow = \"{}\"\ncol = \"{}\"\n\
                 token = \"{}\"\nquantity = \"{}\"\nunit = \"{}\"\nbasis = \"{}\"\n\
                 period = \"{}\"\nreader = \"{}\"\n",
                sha256(PDF).to_hex(),
                row.row,
                row.col,
                row.token,
                row.quantity,
                row.unit,
                row.basis,
                row.period,
                row.reader
            )
            .expect("synthetic reader entry");
        }
        fs::write(transcriptions_path(&self.root, ISSUER), text).expect("synthetic reader streams");
    }

    fn args(extra: &[&str]) -> Vec<String> {
        [
            "reserve",
            "replacement",
            "--issuer",
            ISSUER,
            "--bindings",
            BINDINGS,
        ]
        .into_iter()
        .chain(extra.iter().copied())
        .map(str::to_string)
        .collect()
    }

    fn invoke(&self, extra: &[&str]) -> Envelope {
        invoke(&Self::args(extra), &self.root).0
    }
}

fn repeat_quantity_labels(fixture: &Fixture, mut rows: Vec<Row>) -> Vec<Row> {
    let mut declared = bindings();
    for metal in ["gold", "geo"] {
        for role in ["net", "depletion"] {
            let label = format!("{metal}_{role}");
            for suffix in ["2030", "2031", "2032", "total"] {
                let original = format!("{label}_{suffix}");
                declared = declared.replace(&format!("\"{original}\""), &format!("\"{label}\""));
                for row in rows.iter_mut().filter(|row| row.quantity == original) {
                    row.quantity = label.clone();
                }
            }
        }
    }
    fs::write(fixture.root.join(BINDINGS), declared).expect("comparative-period selections");
    fixture.write_readings(&rows);
    rows
}

// These helpers select stable named fields in the command's controlled fixture output, not arbitrary JSON.
fn field<'a>(json: &'a str, name: &str) -> &'a str {
    json.split_once(&format!("\"{name}\":\""))
        .expect("named string field")
        .1
        .split('"')
        .next()
        .expect("string value")
}

fn series<'a>(json: &'a str, id: &str) -> &'a str {
    // Canonical Claims follow the check report and may contain other series' annual values.
    let json = json
        .split_once(",\"claims\":[")
        .map_or(json, |(checks, _)| checks);
    let at = json
        .find(&format!("\"selection\":{{\"id\":\"{id}\""))
        .expect("retained series");
    let tail = &json[at..];
    tail.split_once("},{\"state\":")
        .map_or(tail, |(selected, _)| selected)
}

fn ratio(point: (i128, i128), lo: (i128, i128), hi: (i128, i128)) -> String {
    let rat = |(num, den)| format!("{{\"num\":\"{num}\",\"den\":\"{den}\"}}");
    format!(
        "\"percent\":{{\"printed\":{},\"rounding\":{{\"lo\":{},\"hi\":{},\"closed\":true}}}}",
        rat(point),
        rat(lo),
        rat(hi)
    )
}

fn ok(envelope: &Envelope) {
    assert_eq!(
        (envelope.status, envelope.exit_code),
        ("ok", 0),
        "{}",
        envelope.to_json()
    );
    assert!(envelope.refusal.is_none());
    assert!(envelope.no_claim.is_some());
}

fn refused(envelope: &Envelope, code: &str, exit: u8) {
    assert_eq!(
        (envelope.status, envelope.exit_code),
        ("refused", exit),
        "{}",
        envelope.to_json()
    );
    assert_eq!(envelope.refusal.as_ref().expect("typed refusal").code, code);
}

#[test]
fn registered_audit_reconstructs_replacement_values_and_claims_for_each_record() {
    use fmine_public::citation::{audit_citations_ndjson_reader, audit_workbook_citations};
    use fmine_public::transcribe::reserve::BARRICK_BINDINGS;

    // Exercise the Barrick selector with the invented document and rules, never issuer bytes.
    let fixture = Fixture::new("registered-audit", true);
    let root = &fixture.root;
    let select = |s: String| {
        s.replace(ISSUER, "barrick")
            .replace("gold_headline", "rr_gold_headline")
            .replace("geo_headline", "rr_geo_headline")
    };
    for path in [
        registry_path(root, ISSUER),
        transcriptions_path(root, ISSUER),
    ] {
        let name = path.with_file_name("barrick.toml");
        fs::write(name, select(fs::read_to_string(path).unwrap())).unwrap();
    }
    fs::create_dir(root.join("registries/reserve_replacement")).unwrap();
    fs::write(root.join(BARRICK_BINDINGS), select(bindings())).unwrap();
    let profile = load_issuer_profile(root, "barrick").unwrap();
    let args = Fixture::args(&[])
        .into_iter()
        .map(|s| match s.as_str() {
            ISSUER => "barrick".to_owned(),
            BINDINGS => BARRICK_BINDINGS.to_owned(),
            _ => s,
        })
        .collect::<Vec<_>>();
    let report = invoke(&args, root).0;
    ok(&report);
    let original = format!(
        r#"{{"sources":[],"reserve_replacement":{}}}"#,
        report.payload_json
    );
    let audit = |s: &str| audit_workbook_citations(s, profile.clone(), root).unwrap();
    let verified = audit(&original);
    assert!(verified.findings.is_empty(), "{verified:?}");
    let mut stream = format!("{original}\n");
    for (before, after) in [
        (
            r#""annual":{"net_change":{"printed":{"num":"54""#,
            r#""annual":{"net_change":{"printed":{"num":"55""#,
        ),
        (r#""claim_id":"clm_"#, r#""claim_id":"clm_0"#),
        (r#""bindings_sha256":""#, r#""bindings_sha256":"0"#),
        (r#""sources":[]"#, r#""sources":[],"through":"2032Q4""#),
    ] {
        let changed = original.replacen(before, after, 1);
        assert_ne!(changed, original, "{before}");
        assert!(
            audit(&changed)
                .findings
                .iter()
                .any(|f| f.kind == "reserve_replacement_mismatch")
        );
        writeln!(stream, "{changed}").unwrap();
    }
    writeln!(stream, "{original}").unwrap();
    let result = audit_citations_ndjson_reader(stream.as_bytes(), Some((&profile, root))).unwrap();
    assert_eq!(result.records, 6);
    assert_eq!(
        result
            .findings
            .iter()
            .filter(|f| f.kind == "reserve_replacement_mismatch")
            .map(|f| f.path.clone())
            .collect::<Vec<_>>(),
        (2..=5)
            .map(|i| format!("line[{i}]:$.reserve_replacement"))
            .collect::<Vec<_>>()
    );
}

#[test]
fn document_only_command_computes_both_bases_and_preserves_separate_printed_totals() {
    let fixture = Fixture::new("positive", true);
    assert!(
        load_issuer_profile(&fixture.root, ISSUER)
            .expect("profile")
            .sources
            .is_empty()
    );
    let envelope = fixture.invoke(&["--as-of", "2033-02-01"]);
    ok(&envelope);
    assert_eq!(envelope.verb, "reserve replacement");
    let json = &envelope.payload_json;
    for fragment in [
        "\"schema\":\"fmine.reserve-replacement.report.v1\"",
        "\"lane\":\"public\"",
        "\"gate_eligible\":false",
        "\"as_of\":\"2033-02-01\"",
        "\"pending_readings\":[]",
    ] {
        assert!(json.contains(fragment), "{fragment}: {json}");
    }
    assert_eq!(json.matches("\"state\":\"computed\"").count(), 2);
    assert!(!json.contains("\"state\":\"refused\""));
    let gold = series(json, "gold");
    let geo = series(json, "geo");
    // Independently calculated: N_gold=24, N_geo=54; D=12, annual half widths=3/20.
    let gold_annual = gold
        .split_once("\"annual\":")
        .expect("annual")
        .1
        .split_once(",\"aggregate\":")
        .expect("aggregate")
        .0;
    let geo_annual = geo
        .split_once("\"annual\":")
        .expect("annual")
        .1
        .split_once(",\"aggregate\":")
        .expect("aggregate")
        .0;
    assert!(
        gold_annual.contains(&ratio((200, 1), (5300, 27), (16100, 79))),
        "{gold_annual}"
    );
    assert!(
        geo_annual.contains(&ratio((450, 1), (35900, 81), (36100, 79))),
        "{geo_annual}"
    );
    assert!(
        gold.contains(&ratio((200, 1), (47900, 241), (48100, 239))),
        "{gold}"
    );
    assert!(
        geo.contains(&ratio((2695, 6), (107700, 241), (107900, 239))),
        "{geo}"
    );
    assert!(geo.contains("\"token\":\"53.9\""));
    assert!(geo.contains("\"printed\":{\"num\":\"54\",\"den\":\"1\"}"));
    assert!(gold.contains("\"state\":\"approximate_unassessed\",\"comparison_interval\":null"));
    assert!(gold.contains("\"token\":\"220\""));
    assert!(geo.contains("\"state\":\"rounded_interval_compatible\""));
    for (year, gold_price) in [(2030, "2000"), (2031, "2100"), (2032, "2200")] {
        assert!(geo.contains(&format!(
            "\"year\":{year},\"gold_usd_per_oz\":\"{gold_price}\""
        )));
    }
    assert!(gold.contains("\"geo_definition\":null"));
    assert!(json.contains("\"token\":\"(3.0)\""));
    assert!(json.contains("\"readers\":[\"synthetic_reader_a\",\"synthetic_reader_b\"]"));
}

#[test]
fn json_and_markdown_are_deterministic_and_cite_the_verified_source() {
    let fixture = Fixture::new("rendering", true);
    let args = Fixture::args(&[]);
    let (envelope, format) = invoke(&args, &fixture.root);
    ok(&envelope);
    assert_eq!(format, OutputFormat::Json);
    assert_eq!(run(&args, &fixture.root), (envelope.to_json(), 0));
    assert_eq!(fixture.invoke(&[]), envelope);
    let sha = sha256(PDF).to_hex();
    let locator = "Reserve.pdf:p2:Invented reserve replacement:2030/Gold net change";
    assert!(envelope.payload_json.contains(locator));
    assert!(envelope.payload_json.contains(&sha));
    let markdown_args = Fixture::args(&["--format", "markdown"]);
    let (markdown_envelope, format) = invoke(&markdown_args, &fixture.root);
    assert_eq!(format, OutputFormat::Markdown);
    assert_eq!(markdown_envelope.payload_json, envelope.payload_json);
    let (markdown, exit) = run(&markdown_args, &fixture.root);
    assert_eq!(exit, 0);
    assert_eq!(run(&markdown_args, &fixture.root), (markdown.clone(), 0));
    for citation in [locator, sha.as_str()] {
        assert!(
            markdown.contains(citation),
            "missing {citation}: {markdown}"
        );
    }
    for flag in [
        "reserve_disclosure_claim",
        "execution_authorized",
        "geotechnical_signoff",
        "regulatory_compliance_claim",
    ] {
        assert!(envelope.to_json().contains(&format!("\"{flag}\":false")));
    }
    assert!(envelope.certificate.is_none() && envelope.anchor_id.is_none());
    let mut rows = readings();
    rows.reverse();
    fixture.write_readings(&rows);
    assert_eq!(fixture.invoke(&[]).payload_json, envelope.payload_json);
}

#[test]
fn comparative_filing_reuses_annual_and_total_labels_for_complete_gold_and_geo_windows() {
    let fixture = Fixture::new("comparative", true);
    let mut rows = repeat_quantity_labels(&fixture, readings());
    let envelope = fixture.invoke(&[]);
    ok(&envelope);
    for (id, expected) in [
        ("gold", ratio((200, 1), (5300, 27), (16100, 79))),
        ("geo", ratio((450, 1), (35900, 81), (36100, 79))),
    ] {
        let selected = series(&envelope.payload_json, id);
        assert!(selected.contains(&expected), "{selected}");
        for year in [2030, 2031, 2032] {
            assert!(selected.contains(&format!("\"year\":{year}")));
            assert!(selected.contains(&format!("\"period\":\"{year}\"")));
        }
        assert!(selected.contains("\"period\":\"2030-2032\""));
    }
    assert!(envelope.payload_json.contains("\"token\":\"53.9\""));
    assert!(envelope.payload_json.contains("\"token\":\"(6.0)\""));
    assert!(envelope.payload_json.contains("\"canonical_body\":"));
    for citation in [
        sha256(PDF).to_hex(),
        "Reserve.pdf:p2:Invented reserve replacement:2031/Gold net change".into(),
    ] {
        assert!(envelope.payload_json.contains(&citation));
        assert!(
            envelope
                .rendered_markdown
                .as_ref()
                .expect("Markdown")
                .contains(&citation)
        );
    }
    rows.reverse();
    fixture.write_readings(&rows);
    assert_eq!(fixture.invoke(&[]), envelope);
    assert_eq!(
        run(&Fixture::args(&[]), &fixture.root),
        (envelope.to_json(), 0)
    );
}

#[test]
fn an_unselected_period_does_not_change_the_selected_report_or_supply_a_missing_year() {
    let fixture = Fixture::new("outside-period", true);
    let mut rows = repeat_quantity_labels(&fixture, readings());
    let baseline = fixture.invoke(&[]);
    ok(&baseline);
    let mut other = rows[0].clone();
    other.row = "2029".into();
    other.period = "2029".into();
    other.token = "999.0";
    other.reader = "synthetic_reader_c";
    rows.push(other.clone());
    fixture.write_readings(&rows);
    assert_eq!(
        fixture.invoke(&[]),
        baseline,
        "unselected pending period is outside the population"
    );
    other.reader = "synthetic_reader_d";
    rows.push(other);
    fixture.write_readings(&rows);
    assert_eq!(
        fixture.invoke(&[]),
        baseline,
        "unselected agreed period is outside the population"
    );
    for pending in [false, true] {
        let selected: Vec<_> = rows
            .iter()
            .filter(|row| {
                !(row.quantity == "gold_net" && row.period == "2031")
                    || (pending && row.reader == "synthetic_reader_a")
            })
            .cloned()
            .collect();
        fixture.write_readings(&selected);
        let envelope = fixture.invoke(&[]);
        refused(&envelope, "FMINE-REF-202", 3);
        assert!(!series(&envelope.payload_json, "gold").contains("\"annual\":"));
        assert!(
            envelope
                .payload_json
                .contains("\"state\":\"refused\",\"selection\":{\"id\":\"gold\"")
        );
        assert!(
            envelope
                .payload_json
                .contains("\"state\":\"computed\",\"selection\":{\"id\":\"geo\"")
        );
        let claims = envelope
            .payload_json
            .split_once(",\"claims\":[")
            .expect("claims")
            .1;
        assert!(!claims.contains("\"series_id\":\"gold\""));
        assert!(claims.contains("\"series_id\":\"geo\""));
        assert_eq!(
            envelope.payload_json.contains("\"pending_readings\":[{"),
            pending
        );
        if pending {
            assert!(
                envelope
                    .payload_json
                    .contains("Reserve.pdf:p2:Invented reserve replacement:2031/Gold net change")
            );
        }
    }
}

#[test]
fn exact_binding_and_metric_rule_bytes_are_part_of_the_report_identity() {
    let fixture = Fixture::new("manifest", true);
    let initial = fixture.invoke(&[]);
    ok(&initial);
    assert_eq!(
        field(&initial.payload_json, "bindings_sha256"),
        sha256(bindings().as_bytes()).to_hex()
    );
    assert_eq!(
        field(&initial.payload_json, "rules_sha256"),
        sha256(rules().as_bytes()).to_hex()
    );
    fs::write(
        fixture.root.join(BINDINGS),
        format!("{}\n# explicit source-selection review\n", bindings()),
    )
    .expect("binding byte change");
    let changed_binding = fixture.invoke(&[]);
    ok(&changed_binding);
    assert_ne!(
        field(&initial.payload_json, "digest"),
        field(&changed_binding.payload_json, "digest")
    );
    assert_ne!(
        field(&initial.payload_json, "bindings_sha256"),
        field(&changed_binding.payload_json, "bindings_sha256")
    );
    fs::write(
        fixture.root.join("registries/metrics.toml"),
        format!("{}\n# fixture rule revision\n", rules()),
    )
    .expect("rule byte change");
    let changed_rule = fixture.invoke(&[]);
    ok(&changed_rule);
    assert_ne!(
        field(&changed_binding.payload_json, "digest"),
        field(&changed_rule.payload_json, "digest")
    );
    assert_ne!(
        field(&changed_binding.payload_json, "rules_sha256"),
        field(&changed_rule.payload_json, "rules_sha256")
    );
}

#[test]
fn reserve_report_exposes_exact_source_claims_and_the_same_ids_in_markdown() {
    let fixture = Fixture::new("canonical-claims", true);
    let envelope = fixture.invoke(&[]);
    ok(&envelope);
    let json = &envelope.payload_json;
    assert_eq!(
        json.matches("\"metric_key\":\"reserve_replacement.cumulative\"")
            .count(),
        2
    );
    assert_eq!(
        json.matches("\"metric_key\":\"reserve_replacement.source_input\"")
            .count(),
        18
    );
    let claims = json.split_once("\"claims\":[").unwrap().1;
    for expected in [
        "\"evidence\":\"issuer_assertion\"",
        "\"canonical_body\":",
        "\"parents\":[\"clm_",
        "\"role\":\"annual_depletion\"",
        "\"role\":\"aggregate_net_change\"",
        "\"role\":\"headline\"",
        "\"calibration_claim\":false",
        "\"artifact_sha256\":",
    ] {
        assert!(claims.contains(expected), "{expected}");
    }
    let markdown = envelope.rendered_markdown.as_ref().unwrap();
    for after in claims.split("\"claim_id\":\"").skip(1) {
        let id = after.split('"').next().unwrap();
        assert!(markdown.contains(id), "missing canonical Claim {id}");
    }
    assert_eq!(fixture.invoke(&[]).payload_json, *json);
}

#[test]
fn incompatible_rounded_headline_is_a_cited_finding_without_rewriting_values() {
    let fixture = Fixture::new("headline", true);
    let mut rows = readings();
    for row in &mut rows {
        if row.quantity == "geo_headline" {
            row.token = "900";
        }
    }
    fixture.write_readings(&rows);
    let envelope = fixture.invoke(&[]);
    ok(&envelope);
    let geo = series(&envelope.payload_json, "geo");
    assert!(geo.contains("\"state\":\"incompatible\""));
    assert!(geo.contains("\"token\":\"900\""));
    assert!(geo.contains(&ratio((450, 1), (35900, 81), (36100, 79))));
    assert!(geo.contains(&sha256(PDF).to_hex()));
}

#[test]
fn altered_document_bytes_refuse_before_any_numeric_report() {
    let fixture = Fixture::new("altered", true);
    let mut changed = PDF.to_vec();
    changed[PDF.len() - 1] ^= 1;
    fs::write(fixture.root.join("docs").join(DOC), changed).expect("same-size altered fixture");
    let envelope = fixture.invoke(&[]);
    refused(&envelope, "FMINE-REF-505", 8);
    assert_eq!(envelope.payload_json, "null");
    assert!(
        envelope
            .refusal
            .as_ref()
            .expect("refusal")
            .what
            .contains(DOC)
    );
}

#[test]
fn a_source_registry_cannot_route_another_issuers_readings_under_the_requested_name() {
    let fixture = Fixture::new("cross-issuer", true);
    ok(&fixture.invoke(&[]));
    let other = "other_fixture";
    let original_identity = format!("issuer = \"{ISSUER}\"");
    let other_identity = format!("issuer = \"{other}\"");
    let source_path = registry_path(&fixture.root, ISSUER);
    let sources = fs::read_to_string(&source_path).expect("source registry");
    fs::write(
        &source_path,
        sources.replacen(&original_identity, &other_identity, 1),
    )
    .expect("mismatched internal source issuer");
    // Supply the alternate issuer's complete, agreeing readings. An unchecked identity would
    // successfully compute using these inputs, rather than fail merely because a file is missing.
    let readings = fs::read_to_string(transcriptions_path(&fixture.root, ISSUER))
        .expect("complete original reader streams");
    fs::write(
        transcriptions_path(&fixture.root, other),
        readings.replacen(&original_identity, &other_identity, 1),
    )
    .expect("valid alternate issuer reader streams");
    let envelope = fixture.invoke(&[]);
    refused(&envelope, "FMINE-REF-506", 5);
    assert_eq!(envelope.payload_json, "null");
    assert!(
        envelope
            .refusal
            .as_ref()
            .expect("issuer identity refusal")
            .what
            .contains(&format!(
                "issuer \"{other}\" does not match the file name \"{ISSUER}\""
            ))
    );
}

#[test]
fn disagreement_cannot_be_filtered_out_by_changing_a_readers_quantity_key() {
    for changed_field in ["token", "quantity", "period"] {
        let fixture = Fixture::new("disagreement", true);
        let mut rows = readings();
        let row = rows
            .iter_mut()
            .find(|row| row.quantity == "gold_net_2030" && row.reader == "synthetic_reader_b")
            .expect("second reader");
        match changed_field {
            "quantity" => row.quantity = "unselected_quantity".into(),
            "period" => row.period = "2029".into(),
            _ => row.token = "7.0",
        }
        fixture.write_readings(&rows);
        let envelope = fixture.invoke(&[]);
        refused(&envelope, "FMINE-REF-202", 3);
        assert_eq!(envelope.payload_json, "null");
        let detail = &envelope.refusal.as_ref().expect("refusal").what;
        for expected in [
            "readers disagree",
            "Gold net change",
            "synthetic_reader_a",
            "synthetic_reader_b",
        ] {
            assert!(detail.contains(expected), "{detail}");
        }
    }
}

#[test]
fn missing_and_single_reader_operands_keep_the_whole_selected_series() {
    for single_reader in [false, true] {
        let fixture = Fixture::new("incomplete", true);
        let mut rows = readings();
        rows.retain(|row| {
            row.quantity != "gold_net_2031" || (single_reader && row.reader == "synthetic_reader_a")
        });
        fixture.write_readings(&rows);
        let envelope = fixture.invoke(&[]);
        refused(&envelope, "FMINE-REF-202", 3);
        let json = &envelope.payload_json;
        assert!(
            json.contains("\"state\":\"refused\",\"selection\":{\"id\":\"gold\""),
            "{json}"
        );
        assert!(
            json.contains("\"state\":\"computed\",\"selection\":{\"id\":\"geo\""),
            "{json}"
        );
        assert!(series(json, "gold").contains("no agreed reading for Reserve.pdf/gold_net_2031"));
        for year in [2030, 2031, 2032] {
            assert!(series(json, "gold").contains(&format!("\"year\":{year}")));
        }
        if single_reader {
            assert!(json.contains("\"pending_readings\":[{\"locator\":\"Reserve.pdf:p2:Invented reserve replacement:2031/Gold net change\",\"reader\":\"synthetic_reader_a\"}]"));
            let args = Fixture::args(&["--format", "markdown"]);
            let (markdown_envelope, format) = invoke(&args, &fixture.root);
            assert_eq!(format, OutputFormat::Markdown);
            refused(&markdown_envelope, "FMINE-REF-202", 3);
            assert_eq!(&markdown_envelope.payload_json, json);
            let (markdown, exit) = run(&args, &fixture.root);
            assert_eq!(exit, 3);
            for expected in [
                "Reserve.pdf:p2:Invented reserve replacement:2031/Gold net change",
                "synthetic\\_reader\\_a",
            ] {
                assert!(
                    markdown.contains(expected),
                    "missing {expected}: {markdown}"
                );
            }
        } else {
            assert!(json.contains("\"pending_readings\":[]"));
        }
    }
}

#[test]
fn an_agreed_quantity_with_a_pending_competing_locator_refuses_even_when_values_match() {
    for token in ["6.0", "7.0"] {
        let fixture = Fixture::new("pending-competitor", true);
        let mut rows = readings();
        let mut pending = rows
            .iter()
            .find(|row| row.quantity == "gold_net_2030")
            .expect("agreed annual quantity")
            .clone();
        pending.reader = "synthetic_reader_c";
        pending.row = "Alternate 2030 location".into();
        pending.token = token;
        rows.push(pending);
        fixture.write_readings(&rows);
        let envelope = fixture.invoke(&[]);
        refused(&envelope, "FMINE-REF-202", 3);
        assert_eq!(envelope.payload_json, "null");
    }
}

#[test]
fn pending_quantities_outside_the_selected_document_and_quantity_do_not_block() {
    for other_document in [false, true] {
        let fixture = Fixture::new("unrelated-pending", true);
        let baseline = fixture.invoke(&[]);
        ok(&baseline);
        if other_document {
            // The same quantity in another registered document is a separate selection. Its bytes
            // are deliberately absent: the current binding never asks to inspect that document.
            let other_bytes =
                b"%PDF-1.7 Distinct invented reserve statement in an unselected document.";
            let other_sha256 = sha256(other_bytes).to_hex();
            let source_path = registry_path(&fixture.root, ISSUER);
            let mut sources = fs::read_to_string(&source_path).expect("source registry");
            write!(sources,
                "\n[[document]]\nfile = \"Other.pdf\"\nkind = \"mda\"\n\
                 url = \"https://example.invalid/Other.pdf\"\nurl_basis = \"W1 table\"\n\
                 published_at = \"2033-02-01\"\npublished_at_basis = \"FACT: invented publication\"\n\
                 pages = 4\nbytes = {}\nsha256 = \"{}\"\n",
                other_bytes.len(), other_sha256
            ).expect("unselected document registration");
            fs::write(source_path, sources).expect("extended source registry");
            let path = transcriptions_path(&fixture.root, ISSUER);
            let mut entries = fs::read_to_string(&path).expect("reader registry");
            write!(entries,
                "\n[[entry]]\ndoc = \"Other.pdf\"\ndoc_sha256 = \"{}\"\npage = 2\n\
                 table = \"Invented reserve replacement\"\nrow = \"2030\"\ncol = \"Gold net change\"\n\
                 token = \"7.0\"\nquantity = \"gold_net_2030\"\nunit = \"Moz\"\n\
                 basis = \"{GOLD_BASIS}\"\nperiod = \"2030\"\nreader = \"synthetic_reader_c\"\n",
                other_sha256
            ).expect("unselected document reading");
            fs::write(path, entries).expect("extended reader registry");
        } else {
            let mut rows = readings();
            let mut pending = rows[0].clone();
            pending.reader = "synthetic_reader_c";
            pending.row = "Unrelated 2030 quantity".into();
            pending.quantity = "unselected_quantity".into();
            rows.push(pending);
            fixture.write_readings(&rows);
        }
        let envelope = fixture.invoke(&[]);
        ok(&envelope);
        assert_eq!(envelope.payload_json, baseline.payload_json);
    }
}

#[test]
fn agreed_but_wrong_unit_basis_or_period_remains_a_series_refusal() {
    for mismatch in ["unit", "basis", "period"] {
        let fixture = Fixture::new(mismatch, true);
        let mut rows = readings();
        for row in rows
            .iter_mut()
            .filter(|row| row.quantity == "gold_net_2031")
        {
            match mismatch {
                "unit" => row.unit = "koz",
                "basis" => row.basis = "100_percent_gold",
                _ => row.period = "2030".into(),
            }
        }
        fixture.write_readings(&rows);
        let envelope = fixture.invoke(&[]);
        refused(&envelope, "FMINE-REF-202", 3);
        let gold = series(&envelope.payload_json, "gold");
        let reason = if mismatch == "period" {
            "no agreed reading for Reserve.pdf/gold_net_2031"
        } else {
            "unit, metal/ownership basis or period differs"
        };
        assert!(gold.contains(reason), "{gold}");
        assert!(!gold.contains("\"annual\":"));
        let claims = envelope.payload_json.split_once(",\"claims\":[").unwrap().1;
        assert!(!claims.contains("\"series_id\":\"gold\""));
        assert!(claims.contains("\"series_id\":\"geo\""));
        assert!(
            envelope
                .payload_json
                .contains("\"state\":\"computed\",\"selection\":{\"id\":\"geo\"")
        );
    }
}

fn precise_lint_fixture(tag: &str) -> Fixture {
    let fixture = Fixture::new(tag, true);
    fixture.write_readings(&precise_readings());
    fixture
}

fn precise_readings() -> Vec<Row> {
    let mut rows = readings();
    for row in &mut rows {
        row.token = match row.token {
            "6.0" => "6.0000",
            "8.0" => "8.0000",
            "10.0" => "10.0000",
            "12.0" => "12.0000",
            "18.0" => "18.0000",
            "24.0" => "24.0000",
            // This invented aggregate is deliberately changed with its precision to equal its annual sum.
            "53.9" => "54.0000",
            "(3.0)" => "(3.0000)",
            "(6.0)" => "(6.0000)",
            "(12.0)" => "(12.0000)",
            other => other,
        };
    }
    rows
}

fn reserve_draft(metal: &str, definition: &str, deck: Option<&str>, amount: &str) -> String {
    let deck = deck.map_or_else(String::new, |d| format!(" using `{d}`"));
    format!(
        "Company attributable {metal} reserve replacement for 2030–2032 excluding acquisitions and \
         divestments under `{definition}`{deck} is {amount}.\n"
    )
}

fn invoke_reserve_lint(fixture: &Fixture, draft: &str, discover: bool) -> Envelope {
    fs::write(fixture.root.join("reserve-draft.md"), draft).expect("local draft");
    let mut args = vec![
        "lint",
        "reserve-draft.md",
        "--issuer",
        ISSUER,
        "--reserve-bindings",
        BINDINGS,
        "--as-of",
        "2033-02-01",
    ];
    if discover {
        args.push("--discover");
    }
    invoke(
        &args.into_iter().map(str::to_string).collect::<Vec<_>>(),
        &fixture.root,
    )
    .0
}

fn reserve_lint(json: &str) -> &str {
    json.split_once("\"reserve_replacement\":")
        .expect("supplemental reserve lint")
        .1
}

fn reserve_findings(json: &str) -> &str {
    reserve_lint(json)
        .split_once(",\"source_report\":")
        .expect("bound source report")
        .0
}

#[test]
fn reserve_lint_verifies_canonical_claims_from_comparative_period_columns() {
    let fixture = Fixture::new("comparative-lint", true);
    repeat_quantity_labels(&fixture, precise_readings());
    let draft = reserve_draft("gold", "replacement.gold@fixture", None, "200%");
    let discovered = invoke_reserve_lint(&fixture, &draft, true);
    ok(&discovered);
    let findings = reserve_findings(&discovered.payload_json);
    assert!(findings.contains("\"verdict\":\"verified\""), "{findings}");
    let claim = field(findings, "claim");
    let cited = invoke_reserve_lint(
        &fixture,
        &draft.replace("200%", &format!("[200%](fmine:{claim})")),
        false,
    );
    ok(&cited);
    assert!(reserve_findings(&cited.payload_json).contains("\"verdict\":\"verified\""));
    assert!(reserve_findings(&cited.payload_json).contains("\"mode\":\"cited\""));
}

#[test]
fn reserve_lint_discovers_both_metals_with_exact_rounding_and_complete_source_evidence() {
    let fixture = precise_lint_fixture("lint-positive");
    let draft = format!(
        "{}{}",
        reserve_draft("gold", "replacement.gold@fixture", None, "200%"),
        reserve_draft(
            "GEO",
            "replacement.geo@fixture",
            Some("geo.deck@fixture"),
            "450%"
        )
    );
    let report = invoke_reserve_lint(&fixture, &draft, true);
    ok(&report);
    let findings = reserve_findings(&report.payload_json);
    assert_eq!(
        findings.matches("\"verdict\":\"verified\"").count(),
        2,
        "{findings}"
    );
    assert_eq!(findings.matches("\"mode\":\"discovered\"").count(), 2);
    let bound = reserve_lint(&report.payload_json);
    assert!(bound.contains("\"num\":\"47999900\",\"den\":\"240001\""));
    assert!(bound.contains("\"num\":\"48000100\",\"den\":\"239999\""));
    for fragment in [
        "geo.deck@fixture",
        "Reserve.pdf:p2:Invented reserve replacement:2030/Gold net change",
        "\"role\":\"annual_depletion\"",
        "\"canonical_body\":",
        "\"calibration_claim\":false",
    ] {
        assert!(bound.contains(fragment), "{fragment}: {bound}");
    }
    assert!(bound.contains(&sha256(PDF).to_hex()));
    assert_eq!(
        invoke_reserve_lint(&fixture, &draft, true).payload_json,
        report.payload_json
    );
    assert!(report.certificate.is_none() && report.anchor_id.is_none());
    let markdown = report.rendered_markdown.as_ref().expect("readable lint");
    assert!(markdown.contains("**verified**") && markdown.contains(&sha256(PDF).to_hex()));
    // Only the amount spans and requested semantic evidence are rendered, never the complete draft.
    assert!(!report.to_json().contains(draft.trim_end()));
    for flag in [
        "reserve_disclosure_claim",
        "execution_authorized",
        "geotechnical_signoff",
        "regulatory_compliance_claim",
    ] {
        assert!(report.to_json().contains(&format!("\"{flag}\":false")));
    }
}

#[test]
fn reserve_lint_cited_mode_requires_the_actual_derived_claim_and_checks_its_named_basis() {
    let fixture = precise_lint_fixture("lint-cited");
    let draft = reserve_draft("gold", "replacement.gold@fixture", None, "200%");
    let uncited = invoke_reserve_lint(&fixture, &draft, false);
    ok(&uncited);
    assert!(reserve_findings(&uncited.payload_json).contains("\"verdict\":\"uncited\""));
    let id = field(reserve_findings(&uncited.payload_json), "claim").to_string();
    let linked = draft.replace("200%", &format!("[200%](fmine:{id})"));
    let cited = invoke_reserve_lint(&fixture, &linked, false);
    ok(&cited);
    assert!(reserve_findings(&cited.payload_json).contains("\"verdict\":\"verified\""));
    assert!(reserve_findings(&cited.payload_json).contains("\"mode\":\"cited\""));
    assert!(reserve_findings(&cited.payload_json).contains("\"raw\":\"200%\""));
    let wrong_period =
        invoke_reserve_lint(&fixture, &linked.replace("2030–2032", "2029–2031"), true);
    assert!(
        reserve_findings(&wrong_period.payload_json).contains("\"verdict\":\"period_mismatch\"")
    );
    let wrong_basis = linked
        .replace("gold reserve replacement", "GEO reserve replacement")
        .replace(" is [", " using `geo.deck@fixture` is [");
    let mismatch = invoke_reserve_lint(&fixture, &wrong_basis, true);
    assert!(reserve_findings(&mismatch.payload_json).contains("\"verdict\":\"basis_mismatch\""));
    let absent = linked.replace(&id, "clm_00000000000000000000000000000000");
    let absent = invoke_reserve_lint(&fixture, &absent, true);
    assert!(reserve_findings(&absent.payload_json).contains("\"verdict\":\"uncited\""));
    assert!(!reserve_findings(&absent.payload_json).contains("\"verdict\":\"verified\""));
}

#[test]
fn reserve_lint_retains_rounding_uncertainty_and_never_fills_missing_semantic_qualifiers() {
    let fixture = precise_lint_fixture("lint-predicate");
    let valid = reserve_draft("gold", "replacement.gold@fixture", None, "200%");
    for (draft, verdict) in [
        (valid.replace("200%", "201%"), "value_mismatch"),
        (
            valid.replace("200%", "200.0000%"),
            "rounding_not_established",
        ),
        (valid.replace("200%", "about 200%"), "unchecked"),
        (valid.replace("attributable ", ""), "unchecked"),
        (
            valid.replace("excluding acquisitions and divestments ", ""),
            "unchecked",
        ),
        (valid.replace("Company", "Other Company"), "unchecked"),
        (valid.replace(" is ", " is not "), "unchecked"),
        (
            reserve_draft("GEO", "replacement.geo@fixture", None, "450%"),
            "unchecked",
        ),
        (
            reserve_draft(
                "GEO",
                "replacement.geo@fixture",
                Some("another.deck"),
                "450%",
            ),
            "basis_mismatch",
        ),
    ] {
        let result = invoke_reserve_lint(&fixture, &draft, true);
        ok(&result);
        let findings = reserve_findings(&result.payload_json);
        assert!(
            findings.contains(&format!("\"verdict\":\"{verdict}\"")),
            "{draft}: {findings}"
        );
        assert!(
            !findings.contains("\"verdict\":\"verified\""),
            "{draft}: {findings}"
        );
    }
}

#[test]
fn reserve_lint_discovery_keeps_competing_bound_series_even_when_their_values_agree() {
    let fixture = precise_lint_fixture("lint-ambiguous");
    let original = bindings();
    let gold = original
        .split_once("\n[[series]]\nid = \"gold\"")
        .expect("gold series")
        .1
        .split_once("\n[[series]]\nid = \"geo\"")
        .expect("geo series")
        .0;
    let duplicate = format!(
        "{original}\n[[series]]\nid = \"gold_copy\"{}",
        gold.replace("series = \"gold\"", "series = \"gold_copy\"")
    );
    fs::write(fixture.root.join(BINDINGS), duplicate).expect("competing explicit series");
    let draft = reserve_draft("gold", "replacement.gold@fixture", None, "200%");
    let report = invoke_reserve_lint(&fixture, &draft, true);
    ok(&report);
    let findings = reserve_findings(&report.payload_json);
    assert!(findings.contains("\"verdict\":\"ambiguous\""), "{findings}");
    assert!(findings.contains("\"gold\"") && findings.contains("\"gold_copy\""));
    assert!(!findings.contains("\"verdict\":\"verified\""));

    // A refused alternative remains a semantic candidate; it cannot promote the complete survivor.
    let missing = format!(
        "{original}\n[[series]]\nid = \"gold_copy\"{}",
        gold.replace("series = \"gold\"", "series = \"gold_copy\"")
            .replace(
                "net_change = \"gold_net_2031\"",
                "net_change = \"gold_missing_2031\""
            )
    );
    fs::write(fixture.root.join(BINDINGS), missing).expect("incomplete competing series");
    let report = invoke_reserve_lint(&fixture, &draft, true);
    ok(&report);
    let findings = reserve_findings(&report.payload_json);
    assert!(findings.contains("\"verdict\":\"ambiguous\""), "{findings}");
    assert!(findings.contains("\"gold\"") && findings.contains("\"gold_copy\""));
    assert!(reserve_lint(&report.payload_json).contains("\"state\":\"refused\""));
    assert!(!findings.contains("\"verdict\":\"verified\""));
}

#[test]
fn reserve_lint_source_failures_preserve_refusals_and_cannot_become_verified() {
    let draft = reserve_draft("gold", "replacement.gold@fixture", None, "200%");
    let fixture = precise_lint_fixture("lint-tamper");
    let mut altered = PDF.to_vec();
    altered[PDF.len() - 1] ^= 1;
    fs::write(fixture.root.join("docs").join(DOC), altered).expect("altered source bytes");
    let refused_source = invoke_reserve_lint(&fixture, &draft, true);
    ok(&refused_source);
    assert!(reserve_lint(&refused_source.payload_json).contains("\"code\":\"FMINE-REF-505\""));
    assert!(reserve_findings(&refused_source.payload_json).contains("\"verdict\":\"refused\""));
    assert!(!reserve_findings(&refused_source.payload_json).contains("\"verdict\":\"verified\""));

    let pending = Fixture::new("lint-pending", true);
    let mut rows = readings();
    rows.retain(|r| !(r.quantity == "gold_net_2031" && r.reader == "synthetic_reader_b"));
    pending.write_readings(&rows);
    let report = invoke_reserve_lint(&pending, &draft, true);
    ok(&report);
    assert!(reserve_findings(&report.payload_json).contains("\"verdict\":\"refused\""));
    assert!(reserve_lint(&report.payload_json).contains("\"pending_readings\":[{"));
    assert!(reserve_lint(&report.payload_json).contains("\"series_id\":\"geo\""));

    let future = precise_lint_fixture("lint-future");
    let sources = fs::read_to_string(registry_path(&future.root, ISSUER)).expect("registry");
    fs::write(
        registry_path(&future.root, ISSUER),
        sources.replace(
            "published_at = \"2033-02-01\"",
            "published_at = \"2033-02-02\"",
        ),
    )
    .expect("future declared publication");
    let report = invoke_reserve_lint(&future, &draft, true);
    ok(&report);
    assert!(reserve_lint(&report.payload_json).contains("\"code\":\"FMINE-REF-110\""));
    assert!(reserve_findings(&report.payload_json).contains("\"verdict\":\"refused\""));
}

#[test]
fn reserve_lint_requires_explicit_source_and_date_options_and_rejects_issuer_rebinding() {
    let fixture = precise_lint_fixture("lint-options");
    for args in [
        vec![
            "lint",
            "draft",
            "--issuer",
            ISSUER,
            "--reserve-bindings",
            BINDINGS,
        ],
        vec![
            "lint",
            "draft",
            "--synthetic",
            "--reserve-bindings",
            BINDINGS,
            "--as-of",
            "2033-02-01",
        ],
        vec![
            "lint",
            "draft",
            "--issuer",
            ISSUER,
            "--reserve-bindings",
            BINDINGS,
            "--as-of",
            "2033-02-01",
            "--reserve-bindings",
            BINDINGS,
        ],
        vec![
            "lint",
            "draft",
            "--issuer",
            ISSUER,
            "--reserve-bindings",
            BINDINGS,
            "--as-of",
            "2033-02-01",
            "--html-definitions",
            "html.toml",
        ],
        vec!["doctor", "--reserve-bindings", BINDINGS],
    ] {
        let args = args.into_iter().map(str::to_string).collect::<Vec<_>>();
        let envelope = invoke(&args, &fixture.root).0;
        assert_eq!(
            (envelope.status, envelope.exit_code),
            ("usage_error", 2),
            "{}",
            envelope.to_json()
        );
    }
    let sources = fs::read_to_string(registry_path(&fixture.root, ISSUER)).expect("registry");
    fs::write(
        registry_path(&fixture.root, ISSUER),
        sources.replace(
            &format!("issuer = \"{ISSUER}\""),
            "issuer = \"other_fixture\"",
        ),
    )
    .expect("issuer rebinding");
    let draft = reserve_draft("gold", "replacement.gold@fixture", None, "200%");
    refused(
        &invoke_reserve_lint(&fixture, &draft, true),
        "FMINE-REF-506",
        5,
    );
}

#[test]
fn a_missing_year_binding_cannot_shrink_the_declared_denominator() {
    let fixture = Fixture::new("missing-year", true);
    fs::write(
        fixture.root.join(BINDINGS),
        bindings().replace(&year_binding("gold", 2031), ""),
    )
    .expect("incomplete declaration");
    let envelope = fixture.invoke(&[]);
    refused(&envelope, "FMINE-REF-202", 3);
    assert!(
        envelope
            .refusal
            .as_ref()
            .expect("refusal")
            .what
            .contains("every year")
    );
    assert!(!envelope.payload_json.contains("\"state\":\"computed\""));
}

#[test]
fn prepublication_cut_refuses_before_opening_an_unavailable_document() {
    let fixture = Fixture::new("future-document", false);
    let early = fixture.invoke(&["--as-of", "2033-01-31"]);
    refused(&early, "FMINE-REF-110", 3);
    assert!(
        early
            .refusal
            .as_ref()
            .expect("cut refusal")
            .what
            .contains("2033-02-01")
    );
    assert_eq!(early.payload_json, "null");
    let current = fixture.invoke(&["--as-of", "2033-02-01"]);
    refused(&current, "FMINE-REF-506", 5);
}

#[test]
fn command_rejects_ambiguous_or_unrelated_selectors_before_reading_sources() {
    let fixture = Fixture::new("grammar", false);
    for extras in [
        vec!["--synthetic"],
        vec!["--through", "2032Q4"],
        vec!["--bindings", "other.toml"],
        vec!["--as-of", "2033-02-30"],
        vec!["--issuer", "second_issuer"],
    ] {
        let envelope = fixture.invoke(&extras);
        assert_eq!(
            (envelope.status, envelope.exit_code),
            ("usage_error", 2),
            "{}",
            envelope.to_json()
        );
    }
    for args in [
        vec!["reserve", "replacement", "--issuer", ISSUER],
        vec!["reserve", "replacement", "--bindings", BINDINGS],
    ] {
        let args: Vec<_> = args.into_iter().map(str::to_string).collect();
        let envelope = invoke(&args, &fixture.root).0;
        assert_eq!(
            (envelope.status, envelope.exit_code),
            ("usage_error", 2),
            "{}",
            envelope.to_json()
        );
    }
}
