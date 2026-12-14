#![cfg(test)]

//! DESIGN (BD-070/BD-071/BD-335): the principal assurance command composes the actual document-table
//! evaluator with its workbook report. All source bytes/readings here are invented, not issuer proof.

#![allow(clippy::expect_used)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use fmine_cli::{Envelope, OutputFormat};
use fmine_core::hash::sha256;
use fmine_io::omf::json::{self, Json};

const ASSURE: [&str; 6] = [
    "assure",
    "public",
    "--issuer",
    "synthetic",
    "--definitions",
    "tables.toml",
];
const BASELINE: [&str; 4] = ["assure", "public", "--issuer", "synthetic"];
const READINGS: &str = "registries/transcriptions/synthetic.toml";
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn document(file: &str) -> Vec<u8> {
    format!("%PDF-1.7\nInvented assurance fixture {file}; not an issuer document").into_bytes()
}

fn definitions(net_sign: i8) -> String {
    let mut text = "schema = \"fmine.table-identities.v1\"\nissuer = \"synthetic\"\n".to_owned();
    for (id, doc, year) in [
        ("older", "Earlier.pdf", 2024),
        ("latest", "Filed.pdf", 2024),
        ("deck", "Deck.pdf", 2024),
        ("comparative", "Filed.pdf", 2023),
    ] {
        write!(
            text,
            "\n[[reserve_row]]\nid = \"{id}\"\ndoc = \"{doc}\"\n\
            quantity = \"reserve_amount\"\nsubject = \"Invented Mine\"\nitem = \"net_change\"\n\
            reserve_year = {year}\nperiod = \"{year}FY\"\nmetal = \"gold\"\nunit = \"moz\"\n\
            ownership = \"full\"\nsupport = \"contained\"\nconvention = \"closed\"\n\
            deck = \"quoted\"\ndeck_period = \"{year}FY\"\ndeck_basis = \"reserve_prices\"\n\
            gold_price_quantity = \"reserve_gold_price\"\n"
        )
        .expect("write reserve definition");
    }
    for (id, kind, total, period) in [
        ("balance", "roll_forward", "closing", "2025FY"),
        ("annual_sum", "sum", "three_year", "2023-2025"),
    ] {
        write!(text, "\n[[identity]]\nid = \"{id}\"\ndoc = \"Filed.pdf\"\nfamily = \"{id}\"\n\
            kind = \"{kind}\"\ntotal = \"{total}\"\ntotal_period = \"{period}\"\n\
            unit = \"koz\"\nbasis = \"100%\"\nconstruction = \"rounded_once\"\nconvention = \"closed\"\n")
            .expect("write table identity");
    }
    for (identity, quantity, period, sign, role) in [
        ("balance", "opening", "2024FY", 1, "opening"),
        ("balance", "depletion", "2025FY", 1, "move"),
        ("balance", "net_change", "2025FY", net_sign, "move"),
        ("annual_sum", "annual_change", "2023FY", 1, "member"),
        ("annual_sum", "annual_change", "2024FY", 1, "member"),
        ("annual_sum", "annual_change", "2025FY", 1, "member"),
    ] {
        write!(
            text,
            "\n[[term]]\nidentity = \"{identity}\"\nquantity = \"{quantity}\"\n\
            period = \"{period}\"\nsign = {sign}\nrole = \"{role}\"\n"
        )
        .expect("write term");
    }
    text.push_str("\n[[cutoff]]\nid = \"cutoff_example\"\ndoc = \"Technical.pdf\"\n\
        subject = \"Invented Mine\"\nperiod = \"effective_2026_01_01\"\nbasis = \"gold;dry;model\"\n\
        price_basis = \"evaluation_price\"\nunit = \"g_per_t\"\nrecovery = \"constant_percent\"\n");
    for role in ["published", "gold_price", "cost", "recovery"] {
        write!(
            text,
            "\n[[cutoff_input]]\ncutoff = \"cutoff_example\"\nrole = \"{role}\"\n\
            quantity = \"cutoff_{role}\"\n"
        )
        .expect("write cutoff input");
    }
    text
}

fn workspace(mode: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "fmine-assure-tables-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    ));
    fmine_public::synthetic::write_issuer_workspace(&root).expect("write workbook fixture");
    std::fs::create_dir_all(root.join("documents")).expect("document directory");
    std::fs::create_dir_all(root.join("registries/transcriptions")).expect("reading directory");
    let source = root.join("registries/sources/synthetic.toml");
    let mut registry = std::fs::read_to_string(&source).expect("source registry");
    registry.push_str("\n[[subject]]\nname = \"Invented Mine\"\n");
    for (file, kind, date) in [
        ("Earlier.pdf", "mda", "2026-02-01"),
        ("Filed.pdf", "aif", "2026-03-01"),
        ("Deck.pdf", "investor_deck", "2026-04-01"),
        ("Technical.pdf", "technical_report", "2026-03-01"),
    ] {
        let bytes = document(file);
        std::fs::write(root.join("documents").join(file), &bytes).expect("invented PDF bytes");
        write!(
            registry,
            "\n[[document]]\nfile = \"{file}\"\ndir = \"documents\"\nkind = \"{kind}\"\n\
            url = \"https://example.invalid/{file}\"\nurl_basis = \"W1 table\"\n\
            published_at = \"{date}\"\npublished_at_basis = \"FACT: invented fixture date\"\n\
            pages = 1\nbytes = {}\nsha256 = \"{}\"\n",
            bytes.len(),
            sha256(&bytes).to_hex()
        )
        .expect("document registration");
    }
    std::fs::write(source, registry).expect("save registered documents");
    let mut rows = vec![];
    for (file, period, amount, price) in [
        ("Earlier.pdf", "2024FY", "10.0", "1500"),
        ("Filed.pdf", "2024FY", "12.0", "1500"),
        ("Deck.pdf", "2024FY", "13.0", "1600"),
        ("Filed.pdf", "2023FY", "8.0", "1500"),
    ] {
        rows.push((
            file,
            "reserve_amount",
            amount,
            "moz",
            "gold;full;contained",
            period,
        ));
        rows.push((
            file,
            "reserve_gold_price",
            price,
            "usd_per_oz",
            "reserve_prices",
            period,
        ));
    }
    // Independent known answers: 100 - 20 + 5 = 85; 5 + 7 + 8 = 20, with one label across years.
    for (quantity, token, period) in [
        ("opening", "100.00", "2024FY"),
        ("depletion", "(20.00)", "2025FY"),
        ("net_change", "5.00", "2025FY"),
        ("closing", "85.00", "2025FY"),
        ("annual_change", "5.00", "2023FY"),
        ("annual_change", "7.00", "2024FY"),
        ("annual_change", "8.00", "2025FY"),
        ("three_year", "20.00", "2023-2025"),
    ] {
        rows.push(("Filed.pdf", quantity, token, "koz", "100%", period));
    }
    for (quantity, token, unit, basis) in [
        ("cutoff_published", "2.00", "g_per_t", "gold;dry;model"),
        (
            "cutoff_gold_price",
            "3110.34768",
            "usd_per_oz",
            "evaluation_price",
        ),
        ("cutoff_cost", "100.0", "usd_per_t", "gold;dry;model"),
        ("cutoff_recovery", "50.0", "percent", "gold;dry;model"),
    ] {
        rows.push((
            "Technical.pdf",
            quantity,
            token,
            unit,
            basis,
            "effective_2026_01_01",
        ));
    }
    let mut readings = "schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n".to_owned();
    for (file, quantity, token, unit, basis, period) in rows {
        for reader in ["reader_a", "reader_b"] {
            if reader == "reader_b"
                && ((mode == "pending_year" && quantity == "annual_change" && period == "2023FY")
                    || (mode == "pending_price" && quantity == "cutoff_gold_price"))
            {
                continue;
            }
            let token = if mode == "disagreement" && quantity == "opening" && reader == "reader_b" {
                "101.00"
            } else {
                token
            };
            write!(
                readings,
                "\n[[entry]]\ndoc = \"{file}\"\ndoc_sha256 = \"{}\"\npage = 1\n\
                table = \"Invented tables\"\nrow = \"{quantity}\"\ncol = \"{period}\"\n\
                token = \"{token}\"\nquantity = \"{quantity}\"\nunit = \"{unit}\"\n\
                basis = \"{basis}\"\nperiod = \"{period}\"\nreader = \"{reader}\"\n",
                sha256(&document(file)).to_hex()
            )
            .expect("source reading");
        }
    }
    std::fs::write(root.join(READINGS), readings).expect("save readings");
    std::fs::write(root.join("tables.toml"), definitions(1)).expect("save definitions");
    root
}

fn invoke(root: &Path, args: &[&str]) -> Envelope {
    let (envelope, format) = fmine_cli::invoke(
        &args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
        root,
    );
    assert_eq!(format, OutputFormat::Json);
    envelope
}

fn successful(root: &Path, args: &[&str]) -> Envelope {
    let report = invoke(root, args);
    assert_eq!(report.exit_code, 0, "{}", report.to_json());
    assert_eq!(report.status, "ok");
    assert!(report.refusal.is_none());
    report
}

fn value(report: &Envelope) -> Json {
    json::parse(report.payload_json.as_bytes()).expect("report payload JSON")
}

fn get<'a>(object: &'a Json, key: &str) -> &'a Json {
    object.get(key).expect(key)
}

fn array<'a>(object: &'a Json, key: &str) -> &'a [Json] {
    get(object, key).as_array().expect(key)
}

fn text<'a>(object: &'a Json, key: &str) -> &'a str {
    get(object, key).as_str().expect(key)
}

fn assessment(payload: &Json) -> &Json {
    get(get(payload, "declared_tables"), "assessment")
}

fn component<'a>(assessment: &'a Json, id: &str) -> &'a Json {
    array(get(assessment, "checks"), "components")
        .iter()
        .find(|component| {
            array(component, "identities")
                .iter()
                .any(|value| value.as_str() == Some(id))
        })
        .expect("identity has a checked component")
}

#[test]
fn main_assurance_retains_complete_source_checked_tables_and_separate_certificate_scope() {
    let root = workspace("agreed");
    let baseline = successful(&root, &BASELINE);
    let standalone = successful(
        &root,
        &[
            "check",
            "tables",
            "--issuer",
            "synthetic",
            "--definitions",
            "tables.toml",
        ],
    );
    let combined = successful(&root, &ASSURE);
    assert_eq!(combined.anchor_id, baseline.anchor_id);
    assert_eq!(combined.certificate, baseline.certificate);
    let payload = value(&combined);
    let appendix = get(&payload, "declared_tables");
    assert_eq!(text(appendix, "schema"), "fmine.assurance-tables.v1");
    assert_eq!(
        get(appendix, "identity_certificate_covers_appendix"),
        &Json::Bool(false)
    );
    assert_eq!(
        text(appendix, "assurance_payload_sha256"),
        sha256(baseline.payload_json.as_bytes()).to_hex()
    );
    assert_eq!(
        text(appendix, "identity_certificate"),
        baseline
            .certificate
            .as_deref()
            .expect("workbook certificate")
    );
    assert_eq!(text(appendix, "digest").len(), 64);
    let mut original = payload.clone();
    if let Json::Object(fields) = &mut original {
        fields.retain(|(key, _)| key != "declared_tables");
    }
    assert_eq!(original, value(&baseline));
    let assessed = assessment(&payload);
    assert_eq!(assessed, &value(&standalone));
    assert_eq!(get(assessed, "source_bytes_verified"), &Json::Bool(true));
    assert_eq!(array(assessed, "checked_documents").len(), 4);
    for id in ["balance", "annual_sum"] {
        let result = component(assessed, id);
        assert_eq!(text(result, "verdict"), "feasible");
        assert_eq!(get(result, "checked"), &Json::Bool(true));
    }
    let reserves = get(assessed, "issuer_reserves");
    assert_eq!(array(reserves, "rows").len(), 4);
    let selections = array(reserves, "selections");
    assert_eq!(selections.len(), 2);
    for (year, expected) in [(2023, "comparative"), (2024, "latest")] {
        let selected = selections
            .iter()
            .find(|row| get(get(row, "economic_key"), "reserve_year").u64() == Some(year))
            .expect("one selection per reserve year");
        assert_eq!(text(selected, "current_id"), expected);
        assert_eq!(text(selected, "status"), "current");
    }
    let cutoff = &array(get(get(assessed, "checks"), "cutoffs"), "rows")[0];
    assert_eq!(text(cutoff, "status"), "reproduced");
    let result = get(cutoff, "result");
    // 100 USD/t / (100 USD/g * 0.5) = 2 g/t; the independent printed-input bounds are exact.
    for (key, expected) in [
        ("computed", "2/1"),
        ("low", "1999/1001"),
        ("high", "667/333"), // 2001/999 reduced to lowest terms (gcd = 3)
    ] {
        assert_eq!(text(get(result, "exact"), key), expected);
    }
    assert_eq!(text(result, "computed"), "2.000000");
    assert_eq!(array(cutoff, "evidence").len(), 4);
    let markdown = combined
        .rendered_markdown
        .as_deref()
        .expect("combined Markdown");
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
                .expect("table Markdown")
        )
    );
    for file in ["Earlier.pdf", "Filed.pdf", "Deck.pdf", "Technical.pdf"] {
        assert!(markdown.contains(file));
        assert!(markdown.contains(&sha256(&document(file)).to_hex()));
    }
    for evidence in [
        "reader_a",
        "reader_b",
        "gold;full;contained",
        "reserve_prices",
        "2023FY",
        "2024FY",
        "2025FY",
    ] {
        assert!(
            combined.payload_json.contains(evidence),
            "missing {evidence}"
        );
    }
    assert_eq!(combined.to_json(), successful(&root, &ASSURE).to_json());
}

#[test]
fn definition_changes_preserve_workbook_certificate_and_bind_checked_conflicts() {
    let root = workspace("agreed");
    let before = successful(&root, &ASSURE);
    std::fs::write(root.join("tables.toml"), definitions(-1))
        .expect("change declared movement sign");
    let after = successful(&root, &ASSURE);
    assert_eq!(before.anchor_id, after.anchor_id);
    assert_eq!(before.certificate, after.certificate);
    let (old, new) = (value(&before), value(&after));
    assert_eq!(
        get(get(&old, "declared_tables"), "assurance_payload_sha256"),
        get(get(&new, "declared_tables"), "assurance_payload_sha256")
    );
    assert_ne!(
        get(get(&old, "declared_tables"), "digest"),
        get(get(&new, "declared_tables"), "digest")
    );
    assert_ne!(
        get(assessment(&old), "digest"),
        get(assessment(&new), "digest")
    );
    assert_eq!(
        text(assessment(&new), "definitions_sha256"),
        sha256(definitions(-1).as_bytes()).to_hex()
    );
    let result = component(assessment(&new), "balance");
    assert_eq!(text(result, "verdict"), "infeasible");
    assert_eq!(get(result, "checked"), &Json::Bool(true));
    assert_eq!(
        text(component(assessment(&new), "annual_sum"), "verdict"),
        "feasible"
    );
}

#[test]
fn pending_period_and_cutoff_readings_remain_explicit_without_borrowing_agreed_values() {
    for mode in ["pending_year", "pending_price"] {
        let root = workspace(mode);
        let report = successful(&root, &ASSURE);
        let payload = value(&report);
        let assessed = assessment(&payload);
        let pending = array(assessed, "pending_readings");
        assert_eq!(pending.len(), 1);
        assert_eq!(text(&pending[0], "reader"), "reader_a");
        assert_eq!(text(component(assessed, "balance"), "verdict"), "feasible");
        let cutoff = &array(get(get(assessed, "checks"), "cutoffs"), "rows")[0];
        std::fs::write(root.join("saved.json"), report.to_json()).expect("save pending appendix");
        let receipt = value(&successful(
            &root,
            &[
                "assure",
                "replay",
                "saved.json",
                "--issuer",
                "synthetic",
                "--definitions",
                "tables.toml",
            ],
        ));
        let scope = get(&receipt, "section_support");
        assert_eq!(get(scope, "gate_verdict"), &Json::Null);
        let cases = array(scope, "cutoffs");
        assert_eq!(cases.len(), 1);
        assert_eq!(text(&cases[0], "key"), "cutoff_example");
        assert_eq!(
            text(&cases[0], "evidence"),
            "$.payload.declared_tables.assessment.checks.cutoffs.rows[0]"
        );
        if mode == "pending_year" {
            assert_eq!(text(&cases[0], "status"), "synthetic");
            assert!(text(&pending[0], "locator").contains("2023FY"));
            assert!(
                array(get(assessed, "checks"), "refused")
                    .iter()
                    .any(|row| text(row, "identity") == "annual_sum")
            );
            assert_eq!(text(cutoff, "status"), "reproduced");
        } else {
            assert_eq!(text(&cases[0], "status"), "refused");
            assert_eq!(text(cutoff, "status"), "refused");
            assert_eq!(get(cutoff, "result"), &Json::Null);
            assert_ne!(get(cutoff, "refusal"), &Json::Null);
            assert_eq!(
                text(component(assessed, "annual_sum"), "verdict"),
                "feasible"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn issued_declared_cutoff_claims_are_recallable_and_pending_rows_remain_findings() {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    use fmine_io::reliance::Journal;

    for (mode, registered) in [
        ("agreed", false),
        ("pending_price", false),
        ("agreed", true),
    ] {
        let root = workspace(mode);
        let command: &[&str] = if registered {
            register_pdf_population(&root, 1);
            &BASELINE
        } else {
            &ASSURE
        };
        let preview = successful(&root, command);
        let mut key = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(root.join("release.key"))
            .expect("test-only local release capability");
        key.write_all(&[42; 32]).expect("release capability bytes");
        successful(
            &root,
            &[
                "reliance",
                "init",
                "--journal",
                "issuance.log",
                "--release-key",
                "release.key",
            ],
        );
        let head = Journal::open_read(&root.join("issuance.log"), None)
            .expect("current issuance journal")
            .head()
            .to_hex();
        let mut args = command.to_vec();
        args.extend([
            "--output",
            "issued.json",
            "--journal",
            "issuance.log",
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
        ]);
        successful(&root, &args);
        let bytes = std::fs::read(root.join("issued.json")).expect("issued artifact");
        assert_eq!(bytes, format!("{}\n", preview.to_json()).as_bytes());
        let journal = Journal::open_read(&root.join("issuance.log"), None).expect("issued journal");
        let issuances = journal.ledger().issuances();
        assert_eq!(issuances.len(), 1);
        let issuance = issuances[0];
        assert_eq!(issuance.output_digest, fmine_core::blake3_hash(&bytes));
        let payload = value(&preview);
        if registered {
            let ledger = get(get(&payload, "pdf_tables"), "ledger");
            assert_eq!(array(ledger, "instances").len(), 2);
            assert_eq!(
                Some(issuance.anchor.state_root.to_hex()),
                preview.certificate
            );
            continue;
        }
        let cutoff = &array(get(get(assessment(&payload), "checks"), "cutoffs"), "rows")[0];
        if mode == "pending_price" {
            assert_eq!(text(cutoff, "status"), "refused");
            assert_eq!(get(cutoff, "claims"), &Json::Null);
            continue;
        }
        assert_eq!(text(cutoff, "status"), "reproduced");
        let claims = get(cutoff, "claims");
        let inputs = array(claims, "inputs");
        assert_eq!(inputs.len(), 4);
        for expected in inputs
            .iter()
            .map(|claim| text(claim, "claim_id"))
            .chain(std::iter::once(text(get(claims, "derived"), "claim_id")))
        {
            let id = issuance
                .output_claims
                .iter()
                .find(|id| id.to_string() == expected)
                .expect("every emitted cutoff input and derived Claim is bound to issuance");
            assert_eq!(journal.ledger().recall_claim(*id).len(), 1);
        }
    }
}

fn assert_refusal(report: Envelope, code: &str) {
    assert_ne!(report.exit_code, 0, "{}", report.to_json());
    assert_eq!(report.status, "refused");
    assert!(report.to_json().contains(code), "{}", report.to_json());
    assert_eq!(report.payload_json, "null");
    assert!(report.anchor_id.is_none());
    assert!(report.certificate.is_none());
    assert!(report.rendered_markdown.is_none());
}

#[test]
fn absent_altered_and_disagreed_sources_refuse_the_combined_run_atomically() {
    for mode in ["altered", "missing", "disagreement", "no_definitions"] {
        let root = workspace(mode);
        let file = root.join("documents/Technical.pdf");
        let expected = match mode {
            "altered" => {
                std::fs::write(&file, b"changed invented source").expect("alter source bytes");
                "FMINE-REF-505"
            }
            "missing" => {
                std::fs::rename(&file, root.join("documents/Technical.held"))
                    .expect("retain missing source");
                "FMINE-REF-506"
            }
            "no_definitions" => {
                std::fs::rename(root.join("tables.toml"), root.join("tables.held"))
                    .expect("retain definitions");
                "FMINE-REF-506"
            }
            _ => "FMINE-REF-202",
        };
        assert_refusal(invoke(&root, &ASSURE), expected);
    }
}

#[test]
fn table_evidence_cut_is_explicit_and_does_not_silently_drop_declared_later_sources() {
    let root = workspace("agreed");
    let mut args = ASSURE.to_vec();
    args.extend(["--table-as-of", "2026-04-01"]);
    let report = successful(&root, &args);
    let payload = value(&report);
    assert_eq!(
        text(get(&payload, "declared_tables"), "table_as_of"),
        "2026-04-01"
    );
    assert_eq!(text(assessment(&payload), "as_of"), "2026-04-01");
    assert!(
        report.payload_json.contains("2030Q1"),
        "workbook assurance retains its later physical period"
    );
    assert!(
        text(get(&payload, "declared_tables"), "no_claim").contains("limits this appendix only")
    );
    *args.last_mut().expect("date argument") = "2026-03-31";
    assert_refusal(invoke(&root, &args), "FMINE-REF-202");
    *args.last_mut().expect("date argument") = "2026-02-30";
    let invalid = invoke(&root, &args);
    assert_eq!(invalid.exit_code, 2);
    assert!(
        invalid
            .to_json()
            .contains("--table-as-of requires YYYY-MM-DD")
    );
}

#[test]
fn citation_check_reproduces_explicit_table_selection_before_counting_workbook_values() {
    let root = workspace("agreed");
    let mut selection = ASSURE.to_vec();
    selection.extend(["--table-as-of", "2026-04-01"]);
    let report = successful(&root, &selection);
    let body = report.to_json();
    let save = |s: &str| std::fs::write(root.join("saved.json"), s).expect("saved report");
    save(&format!("  {body}\n"));
    let mut args = vec!["check", "citations", "saved.json"];
    args.extend_from_slice(&selection[2..]);
    let audit = |args: &[&str]| invoke(&root, args);
    let verified = value(&successful(&root, &args));
    assert_eq!(get(&verified, "valid"), &Json::Bool(true));
    let registered = get(&verified, "workbook_verification");
    assert!(
        get(registered, "matching_cell_values")
            .u64()
            .is_some_and(|n| n > 0)
    );
    assert_eq!(
        text(get(registered, "declared_tables"), "table_as_of"),
        "2026-04-01"
    );
    assert!(audit(&args[..5]).to_json().contains("FMINE-REF-508"));
    assert!(audit(&args[..7]).to_json().contains("FMINE-REF-508"));
    for invalid in [
        vec!["--definitions", "tables.toml"],
        vec!["--issuer", "synthetic", "--table-as-of", "2026-04-01"],
        vec![
            "--issuer",
            "synthetic",
            "--definitions",
            "tables.toml",
            "--ndjson",
        ],
        vec![
            "--issuer",
            "synthetic",
            "--definitions",
            "tables.toml",
            "--table-as-of",
            "2026-02-30",
        ],
    ] {
        let mut bad = args[..3].to_vec();
        bad.extend(invalid);
        assert_eq!(audit(&bad).exit_code, 2);
    }
    for (from, to) in [
        (
            r#""scope":"identity","identities":["balance"],"state":"i""#,
            r#""scope":"identity","identities":["balance"],"state":"iii""#,
        ),
        (
            r#""source_bytes_verified":true"#,
            r#""source_bytes_verified":false"#,
        ),
        (
            r#""execution_authorized":false"#,
            r#""execution_authorized":true"#,
        ),
    ] {
        let changed = body.replacen(from, to, 1);
        assert_ne!(body, changed, "{from}");
        save(&changed);
        let rejected = audit(&args);
        assert!(rejected.to_json().contains("FMINE-REF-508"));
        assert_eq!(get(&value(&rejected), "workbook_verification"), &Json::Null);
    }
    save(&body);
    std::fs::write(root.join("tables.toml"), definitions(-1)).expect("changed definitions");
    assert!(audit(&args).to_json().contains("FMINE-REF-508"));
}

#[test]
fn complete_combined_report_replays_only_with_matching_explicit_definitions() {
    let root = workspace("agreed");
    let report = successful(&root, &ASSURE);
    std::fs::write(root.join("saved.json"), report.to_json()).expect("retain combined report");
    let args = [
        "assure",
        "replay",
        "saved.json",
        "--issuer",
        "synthetic",
        "--definitions",
        "tables.toml",
    ];
    successful(&root, &args);
    let omitted = invoke(
        &root,
        &["assure", "replay", "saved.json", "--issuer", "synthetic"],
    );
    assert!(omitted.to_json().contains("FMINE-REF-505"));
    std::fs::write(root.join("tables.toml"), definitions(-1)).expect("change replay definitions");
    let changed = invoke(&root, &args);
    assert!(changed.to_json().contains("FMINE-REF-505"));
    assert!(changed.to_json().contains("declared_tables"));
}

#[test]
fn replay_binds_the_explicit_table_evidence_cut_even_when_both_cuts_admit_the_sources() {
    let root = workspace("agreed");
    let mut assure = ASSURE.to_vec();
    assure.extend(["--table-as-of", "2026-04-01"]);
    let report = successful(&root, &assure);
    std::fs::write(root.join("saved.json"), report.to_json()).expect("retain evidence-cut report");
    let mut replay = vec![
        "assure",
        "replay",
        "saved.json",
        "--issuer",
        "synthetic",
        "--definitions",
        "tables.toml",
        "--table-as-of",
        "2026-04-01",
    ];
    successful(&root, &replay);
    *replay.last_mut().expect("replay date") = "2026-04-02";
    let changed = invoke(&root, &replay);
    assert_ne!(changed.exit_code, 0);
    assert!(changed.to_json().contains("FMINE-REF-505"));
    assert!(changed.to_json().contains("declared_tables"));
}

const PDF_DEFINITIONS: &str = "registries/pdf_tables/synthetic.toml";

fn register_pdf_population(root: &Path, sign: i8) {
    std::fs::create_dir_all(root.join("registries/pdf_tables")).expect("PDF definitions directory");
    // The registered population uses the existing identity schema; cutoffs retain their own registry.
    let source = definitions(sign);
    let identities = source
        .split("\n[[cutoff]]")
        .next()
        .expect("identity definitions");
    std::fs::write(root.join(PDF_DEFINITIONS), identities).expect("register PDF identities");
}

#[test]
fn registered_pdf_population_binds_the_assurance_root_and_preserves_the_workbook_census() {
    let root = workspace("agreed");
    let workbook = successful(&root, &BASELINE);
    register_pdf_population(&root, 1);
    let combined = successful(&root, &BASELINE);
    let payload = value(&combined);
    let pdf = get(&payload, "pdf_tables");
    let ledger = get(pdf, "ledger");
    assert_ne!(combined.certificate, workbook.certificate);
    assert_ne!(combined.anchor_id, workbook.anchor_id);
    assert_eq!(
        text(pdf, "workbook_state_root"),
        workbook.certificate.as_deref().expect("workbook root")
    );
    assert_eq!(text(pdf, "schema"), "fmine.registered-pdf-ledger.v1");
    assert_eq!(get(ledger, "gate_eligible"), &Json::Bool(false));
    assert_eq!(get(get(ledger, "counts"), "i").u64(), Some(2));
    assert_eq!(get(get(ledger, "counts"), "ii").u64(), Some(0));
    assert_eq!(array(ledger, "instances").len(), 2);
    assert_eq!(array(ledger, "documents").len(), 3);
    assert_eq!(array(get(ledger, "issuer_reserves"), "rows").len(), 4);
    let baseline = value(&workbook);
    for key in ["extraction", "identity_ledger", "sources"] {
        assert_eq!(
            get(&payload, key),
            get(&baseline, key),
            "changed workbook {key}"
        );
    }
    for (key, path) in [
        ("definitions_sha256", PDF_DEFINITIONS),
        ("transcriptions_sha256", READINGS),
    ] {
        assert_eq!(
            text(pdf, key),
            sha256(&std::fs::read(root.join(path)).expect("registered input")).to_hex()
        );
    }
    assert!(fmine_public::citation::uncited(&combined.to_json()).is_empty());
    let markdown = combined.rendered_markdown.as_deref().expect("Markdown");
    assert!(markdown.contains("Registered PDF identity population"));
    assert!(markdown.contains("Workbook extraction counts exclude these identities"));
    assert!(markdown.contains("Filed.pdf"));
    assert!(markdown.contains(&sha256(&document("Filed.pdf")).to_hex()));
    assert_eq!(combined.to_json(), successful(&root, &BASELINE).to_json());

    let profile = fmine_public::sources::load_issuer_profile(&root, "synthetic").expect("profile");
    let mut typed = fmine_public::run_public_assurance(&profile, &root).expect("typed report");
    typed.ledger_anchor.state_root = typed
        .pdf_tables
        .as_ref()
        .expect("PDF ledger")
        .workbook_state_root();
    assert!(
        fmine_public::citation::report_findings(&typed)
            .iter()
            .any(|finding| {
                finding.path == "$.pdf_tables" && finding.kind == "projection_digest_mismatch"
            })
    );
}

#[test]
fn registered_definition_changes_are_findings_and_invalidate_saved_replay() {
    let root = workspace("agreed");
    register_pdf_population(&root, 1);
    let before = successful(&root, &BASELINE);
    std::fs::write(root.join("registered.json"), before.to_json()).expect("save registered report");
    let replay = [
        "assure",
        "replay",
        "registered.json",
        "--issuer",
        "synthetic",
    ];
    successful(&root, &replay);
    register_pdf_population(&root, -1);
    let after = successful(&root, &BASELINE);
    let old = value(&before);
    let new = value(&after);
    let (old_pdf, new_pdf) = (get(&old, "pdf_tables"), get(&new, "pdf_tables"));
    assert_ne!(before.certificate, after.certificate);
    assert_eq!(
        get(old_pdf, "workbook_state_root"),
        get(new_pdf, "workbook_state_root")
    );
    let ledger = get(new_pdf, "ledger");
    assert_eq!(get(get(ledger, "counts"), "i").u64(), Some(1));
    assert_eq!(get(get(ledger, "counts"), "iii").u64(), Some(1));
    let balance = array(ledger, "instances")
        .iter()
        .find(|row| text(row, "id") == "balance")
        .expect("balance identity");
    assert_eq!(text(balance, "state"), "iii");
    assert!(
        after
            .rendered_markdown
            .as_deref()
            .expect("Markdown")
            .contains("Conditional correction alternative")
    );
    let mismatch = invoke(&root, &replay);
    assert_ne!(mismatch.exit_code, 0);
    assert!(mismatch.to_json().contains("FMINE-REF-505"));
}

#[test]
fn pending_comparative_year_stays_in_the_pdf_population_and_its_raw_token_is_bound() {
    let root = workspace("pending_year");
    register_pdf_population(&root, 1);
    let before = successful(&root, &BASELINE);
    let payload = value(&before);
    let pdf = get(&payload, "pdf_tables");
    let ledger = get(pdf, "ledger");
    assert_eq!(array(ledger, "instances").len(), 2);
    assert_eq!(get(get(ledger, "counts"), "i").u64(), Some(1));
    assert_eq!(get(get(ledger, "counts"), "v").u64(), Some(1));
    assert_eq!(array(pdf, "pending_readings").len(), 1);
    let annual = array(ledger, "instances")
        .iter()
        .find(|row| text(row, "id") == "annual_sum")
        .expect("annual identity");
    assert!(text(annual, "reason").contains("2023FY"));
    assert_eq!(text(annual, "state"), "v");
    let input = std::fs::read_to_string(root.join(READINGS)).expect("readings");
    let needle = "row = \"annual_change\"\ncol = \"2023FY\"\ntoken = \"5.00\"";
    assert_eq!(input.matches(needle).count(), 1);
    std::fs::write(
        root.join(READINGS),
        input.replace(needle, &needle.replace("5.00", "6.00")),
    )
    .expect("change only the single-reader token");
    let after = successful(&root, &BASELINE);
    let new = value(&after);
    let changed = get(&new, "pdf_tables");
    assert_ne!(before.certificate, after.certificate);
    assert_ne!(
        get(pdf, "transcriptions_sha256"),
        get(changed, "transcriptions_sha256")
    );
    assert_eq!(get(pdf, "ledger"), get(changed, "ledger"));
    assert_eq!(
        get(pdf, "workbook_state_root"),
        get(changed, "workbook_state_root")
    );
}

#[test]
fn registered_population_refuses_bad_sources_and_same_period_competing_readings() {
    for mode in [
        "altered",
        "missing",
        "disagreement",
        "duplicate_reader",
        "pending_competitor",
        "missing_readings",
    ] {
        let root = workspace(mode);
        register_pdf_population(&root, 1);
        let code = match mode {
            "altered" => {
                std::fs::write(root.join("documents/Filed.pdf"), b"altered fixture")
                    .expect("alter source");
                "FMINE-REF-505"
            }
            "missing" => {
                std::fs::rename(
                    root.join("documents/Filed.pdf"),
                    root.join("documents/Filed.held"),
                )
                .expect("retain missing source");
                "FMINE-REF-506"
            }
            "missing_readings" => {
                std::fs::rename(root.join(READINGS), root.join("readings.held"))
                    .expect("retain readings");
                "FMINE-REF-506"
            }
            "duplicate_reader" | "pending_competitor" => {
                let mut readings = std::fs::read_to_string(root.join(READINGS)).expect("readings");
                let entry = readings
                    .split("\n[[entry]]")
                    .find(|row| {
                        row.contains("row = \"opening\"") && row.contains("reader = \"reader_a\"")
                    })
                    .expect("accepted opening reading")
                    .replace("row = \"opening\"", "row = \"competing opening\"");
                readings.push_str("\n[[entry]]");
                // DESIGN (bd-cpyu). A repeated reader fails registry validation before
                // the identity check can see a competing location from another reader.
                if mode == "duplicate_reader" {
                    readings.push_str(&entry);
                    std::fs::write(root.join(READINGS), readings).expect("repeat reader");
                    "FMINE-REF-506"
                } else {
                    readings.push_str(&entry.replace("reader_a", "reader_c"));
                    std::fs::write(root.join(READINGS), readings).expect("add pending competitor");
                    "FMINE-REF-202"
                }
            }
            _ => "FMINE-REF-202",
        };
        let report = invoke(&root, &BASELINE);
        let refusal = report.refusal.as_ref().expect("typed PDF refusal");
        assert_eq!(refusal.code, code, "{mode}");
        if mode == "pending_competitor" {
            assert!(refusal.what.contains("competing pending reading"));
        } else if mode == "duplicate_reader" {
            assert!(refusal.what.contains("enters quantity \"opening\" twice"));
        }
        assert_refusal(report, code);
    }
}

#[test]
fn historical_workbook_run_does_not_read_the_later_pdf_registry() {
    let root = workspace("agreed");
    let args = [
        "assure",
        "public",
        "--issuer",
        "synthetic",
        "--through",
        "2030Q1",
    ];
    let before = successful(&root, &args);
    register_pdf_population(&root, 1);
    std::fs::write(
        root.join(PDF_DEFINITIONS),
        "deliberately malformed later definitions",
    )
    .expect("replace later definitions");
    let after = successful(&root, &args);
    assert_eq!(before.to_json(), after.to_json());
    assert!(value(&after).get("pdf_tables").is_none());
}

// Same existing real-binary seam as public_table_checks: an isolated run names FMINE_TEST_BINARY.
fn binary() -> PathBuf {
    if let Some(path) = std::env::var_os("FMINE_TEST_BINARY") {
        return PathBuf::from(path);
    }
    let executable = std::env::current_exe().expect("current test executable");
    executable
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
fn actual_binary_renders_the_same_complete_json_and_markdown() {
    let root = workspace("agreed");
    let report = successful(&root, &ASSURE);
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
            .expect("run actual fmine binary");
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).expect("UTF-8 rendering"),
            format!("{expected}\n")
        );
    }
}
