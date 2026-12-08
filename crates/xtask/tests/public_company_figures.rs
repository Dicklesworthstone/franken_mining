//! BD-330.S1: invented company quotations through the real source registry and assurance adapter.
//! These tests establish source binding and label preservation, not authentic issuer reproduction.

#![cfg(test)]
#![allow(clippy::expect_used)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_cli::packet;
use fmine_core::hash::sha256;
use fmine_io::omf::json::{self, Json};
use fmine_io::xlsx::{CellValue, MinimalCell, MinimalSheet, Workbook, build_minimal_xlsx};
use fmine_public::figures::{self, CompanyFigures};
use fmine_public::sources::{
    DocumentRow, IssuerProfile, RegisteredSource, SourceKind, load_issuer_profile,
    transcriptions_path,
};
use fmine_public::transcribe::{CheckedDocument, TranscriptionReport};
use fmine_public::{Lane, LoadedSource, PublicAssuranceReport, run_public_assurance, synthetic};
use fmine_registry::transcriptions::{Accepted, Agreement, Locator, parse_token};

// Exercise the private CLI facade through the same seam as public_report.rs.
#[path = "../../fmine-cli/src/assure_report.rs"]
#[allow(dead_code)]
mod assure_report;

const STATEMENT: &[u8] = b"%PDF-1.7\ninvented company statement: not a real issuer document";
const SECOND: &[u8] = b"%PDF-1.7\ninvented second company statement: independent fixture bytes";
const AISC_BASIS: &str = "window=2030-01-01/2030-12-31;basis=reported_non_gaap;metal_coverage=gold;denominator=attributable_ounces_sold;ownership_basis=attributable;currency=USD";
const SOLD_BASIS: &str = "window=2030-01-01/2030-12-31;basis=reported;metal_coverage=gold;denominator=none;ownership_basis=attributable;currency=none";
const GOLD_REPLACEMENT_BASIS: &str = "window=2028-01-01/2030-12-31;basis=excluding_acquisitions_and_divestments;metal_coverage=gold;denominator=depletion;ownership_basis=attributable;currency=none;qualifier=close to";
const GEO_REPLACEMENT_BASIS: &str = "window=2028-01-01/2030-12-31;basis=excluding_acquisitions_and_divestments;metal_coverage=gold_equivalent;denominator=depletion;ownership_basis=attributable;currency=none;price_deck=declared test deck";

fn document(file: &str, bytes: &[u8]) -> DocumentRow {
    DocumentRow {
        file: file.into(),
        dir: "docs".into(),
        kind: "mda".into(),
        url: format!("https://example.invalid/{file}"),
        url_basis: "W1 table".into(),
        published_at: "2031-02-01".into(),
        published_at_basis: "FACT: invented fixture publication".into(),
        pages: 8,
        bytes: bytes.len() as u64,
        sha256: sha256(bytes).to_hex(),
    }
}

fn fixture() -> (IssuerProfile, TranscriptionReport) {
    let mut profile = synthetic::synthetic_profile();
    profile.documents = vec![document("Statement.pdf", STATEMENT)];
    let rows = [
        (
            "company_gold_aisc_usd_per_oz",
            "Gold all-in sustaining costs",
            "2117",
            "USD_per_oz",
            AISC_BASIS,
            "2030FY",
        ),
        (
            "company_gold_sold_koz",
            "Gold sold",
            "4200",
            "koz",
            SOLD_BASIS,
            "2030FY",
        ),
        (
            "company_gold_reserve_replacement_pct",
            "Gold reserve replacement",
            "175",
            "percent",
            GOLD_REPLACEMENT_BASIS,
            "2028-2030",
        ),
        (
            "company_geo_reserve_replacement_pct",
            "Gold-equivalent reserve replacement",
            "540",
            "percent",
            GEO_REPLACEMENT_BASIS,
            "2028-2030",
        ),
    ];
    let mut accepted: Vec<_> = rows
        .into_iter()
        .map(|(quantity, row, token, unit, basis, period)| Accepted {
            locator: Locator {
                doc: "Statement.pdf".into(),
                page: 4,
                table: "Company metrics".into(),
                row: row.into(),
                col: period.into(),
            },
            doc_sha256: sha256(STATEMENT).to_hex(),
            token: token.into(),
            value: parse_token(token).expect("invented exact printed value"),
            quantity: quantity.into(),
            unit: unit.into(),
            basis: basis.into(),
            period: period.into(),
            readers: vec!["reader_a".into(), "reader_b".into()],
        })
        .collect();
    accepted.sort_by(|a, b| a.locator.cmp(&b.locator));
    let report = TranscriptionReport {
        registry: "registries/transcriptions/synthetic.toml".into(),
        documents: checked(&profile),
        entries: 8,
        agreement: Agreement {
            accepted,
            ..Agreement::default()
        },
        tie: None,
    };
    (profile, report)
}

fn checked(profile: &IssuerProfile) -> Vec<CheckedDocument> {
    profile
        .documents
        .iter()
        .map(|d| CheckedDocument {
            file: d.file.clone(),
            kind: d.kind.clone(),
            published_at: d.published_at.clone(),
            published_at_basis: d.published_at_basis.clone(),
            sha256: d.sha256.clone(),
        })
        .collect()
}

fn assess(profile: &IssuerProfile, report: &TranscriptionReport) -> CompanyFigures {
    figures::assess(profile, Some(report))
        .expect("verified company quotations")
        .expect("company rows are present")
}

fn selected<'a>(report: &'a mut TranscriptionReport, quantity: &str) -> &'a mut Accepted {
    report
        .agreement
        .accepted
        .iter_mut()
        .find(|a| a.quantity == quantity)
        .expect("fixture quantity")
}

fn cross_cite(profile: &mut IssuerProfile, report: &mut TranscriptionReport) {
    profile.documents.push(document("Second.pdf", SECOND));
    report.documents = checked(profile);
    let mut other = selected(report, "company_gold_aisc_usd_per_oz").clone();
    other.locator.doc = "Second.pdf".into();
    other.doc_sha256 = sha256(SECOND).to_hex();
    report.agreement.accepted.push(other);
    report.entries += 2;
}

fn write_workspace(report: &TranscriptionReport) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "fmine-company-figures-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let source_path =
        synthetic::write_issuer_workspace(&root).expect("invented workbook workspace");
    std::fs::create_dir_all(root.join("docs")).expect("fixture document directory");
    std::fs::write(root.join("docs/Statement.pdf"), STATEMENT).expect("invented source bytes");
    let mut registry = std::fs::read_to_string(&source_path).expect("synthetic source registry");
    let _ = write!(
        registry,
        "\n[[document]]\nfile = \"Statement.pdf\"\ndir = \"docs\"\nkind = \"mda\"\n\
         url = \"https://example.invalid/Statement.pdf\"\nurl_basis = \"W1 table\"\n\
         published_at = \"2031-02-01\"\npublished_at_basis = \"FACT: invented fixture publication\"\n\
         pages = 8\nbytes = {}\nsha256 = \"{}\"\n",
        STATEMENT.len(),
        sha256(STATEMENT).to_hex()
    );
    std::fs::write(source_path, registry).expect("register invented statement");
    let mut readings =
        String::from("schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n");
    for a in &report.agreement.accepted {
        for reader in &a.readers {
            let _ = write!(
                readings,
                "\n[[entry]]\ndoc = \"{}\"\ndoc_sha256 = \"{}\"\npage = {}\ntable = \"{}\"\n\
                 row = \"{}\"\ncol = \"{}\"\ntoken = \"{}\"\nquantity = \"{}\"\nunit = \"{}\"\n\
                 basis = \"{}\"\nperiod = \"{}\"\nreader = \"{reader}\"\n",
                a.locator.doc,
                a.doc_sha256,
                a.locator.page,
                a.locator.table,
                a.locator.row,
                a.locator.col,
                a.token,
                a.quantity,
                a.unit,
                a.basis,
                a.period,
            );
        }
    }
    let path = transcriptions_path(&root, "synthetic");
    std::fs::create_dir_all(path.parent().expect("transcription parent"))
        .expect("transcription directory");
    std::fs::write(path, readings).expect("invented two-reader rows");
    root
}

#[test]
fn company_quotations_keep_exact_values_full_labels_and_every_source() {
    let (profile, report) = fixture();
    let out = assess(&profile, &report);
    assert_eq!(out.figures().len(), 4);
    let text = out.to_json();
    let parsed = json::parse(text.as_bytes()).expect("valid receipt JSON");
    assert_eq!(
        parsed
            .get("figures")
            .and_then(Json::as_array)
            .expect("figures")
            .len(),
        4
    );
    for fragment in [
        "\"evidence\":\"quoted\"",
        "\"v\":2117",
        "\"v\":4200",
        "\"v\":175",
        "\"v\":540",
        "\"window\":\"2028-01-01/2030-12-31\"",
        "\"denominator\":\"attributable_ounces_sold\"",
        "\"qualifier\":\"close to\"",
        "\"price_deck\":\"declared test deck\"",
    ] {
        assert!(text.contains(fragment), "missing {fragment}: {text}");
    }
    for row in &report.agreement.accepted {
        assert!(text.contains(&row.locator.to_string()));
        assert!(text.contains(&row.doc_sha256));
    }
    assert!(text.contains("https://example.invalid/Statement.pdf"));
    assert!(text.contains("2031-02-01"));
    assert!(fmine_public::citation::uncited(&text).is_empty());
}

#[test]
fn company_cross_cites_and_receipts_are_order_independent() {
    let (mut profile, mut report) = fixture();
    let single = assess(&profile, &report);
    cross_cite(&mut profile, &mut report);
    let out = assess(&profile, &report);
    assert_eq!(
        out.figures().len(),
        4,
        "a repeated filing is not another metric"
    );
    assert_ne!(
        out.digest(),
        single.digest(),
        "the additional source remains bound"
    );
    assert!(out.to_json().contains("Second.pdf"));
    assert!(out.to_json().contains("Statement.pdf"));
    profile.documents.reverse();
    report.documents.reverse();
    report.agreement.accepted.reverse();
    for a in &mut report.agreement.accepted {
        a.readers.reverse();
    }
    let reordered = assess(&profile, &report);
    assert_eq!(out.digest(), reordered.digest());
    assert_eq!(out.to_json(), reordered.to_json());
}

#[test]
fn conflicting_company_assertions_never_select_the_matching_value() {
    for token in ["2118", "2117.0"] {
        let (mut profile, mut report) = fixture();
        cross_cite(&mut profile, &mut report);
        let second = report
            .agreement
            .accepted
            .last_mut()
            .expect("second document");
        second.token = token.into();
        second.value = parse_token(token).expect("different printed assertion");
        assert!(figures::assess(&profile, Some(&report)).is_err(), "{token}");
    }
    let (mut profile, mut report) = fixture();
    cross_cite(&mut profile, &mut report);
    report
        .agreement
        .accepted
        .last_mut()
        .expect("second document")
        .basis
        .push_str(";qualifier=approximately");
    assert!(figures::assess(&profile, Some(&report)).is_err());
}

#[test]
fn company_metric_labels_cannot_relabel_production_or_an_incompatible_basis() {
    for (quantity, old, new) in [
        (
            "company_gold_aisc_usd_per_oz",
            "attributable_ounces_sold",
            "attributable_ounces_produced",
        ),
        (
            "company_gold_aisc_usd_per_oz",
            "currency=USD",
            "currency=CAD",
        ),
        (
            "company_gold_aisc_usd_per_oz",
            "metal_coverage=gold",
            "metal_coverage=copper",
        ),
        (
            "company_gold_sold_koz",
            "ownership_basis=attributable",
            "ownership_basis=100%",
        ),
        (
            "company_geo_reserve_replacement_pct",
            ";price_deck=declared test deck",
            "",
        ),
    ] {
        let (profile, mut report) = fixture();
        let row = selected(&mut report, quantity);
        row.basis = row.basis.replace(old, new);
        assert!(
            figures::assess(&profile, Some(&report)).is_err(),
            "{quantity}: {new}"
        );
    }
    let (profile, mut report) = fixture();
    selected(&mut report, "company_gold_sold_koz").locator.row = "Gold produced".into();
    assert!(figures::assess(&profile, Some(&report)).is_err());
    let (profile, mut report) = fixture();
    selected(&mut report, "company_gold_aisc_usd_per_oz")
        .locator
        .row = "Gold all-in sustaining costs per ounce produced".into();
    assert!(figures::assess(&profile, Some(&report)).is_err());
}

#[test]
fn company_windows_and_qualifiers_cannot_silently_change_the_statement() {
    for replacement in [
        AISC_BASIS.replace("2030-01-01", "2030-02-01"),
        AISC_BASIS.replace("2030-12-31", "2031-12-31"),
        format!("{AISC_BASIS};qualifier=close to 2117"),
        format!("{AISC_BASIS};currency=USD"),
        format!("{AISC_BASIS};unrecognized=anything"),
    ] {
        let (profile, mut report) = fixture();
        selected(&mut report, "company_gold_aisc_usd_per_oz").basis = replacement;
        assert!(figures::assess(&profile, Some(&report)).is_err());
    }
    let (profile, mut report) = fixture();
    selected(&mut report, "company_gold_reserve_replacement_pct").period = "2030FY".into();
    assert!(figures::assess(&profile, Some(&report)).is_err());
}

#[test]
fn company_projection_binds_label_qualifier_value_and_publication_metadata() {
    let (profile, report) = fixture();
    let expected = assess(&profile, &report).digest();
    let mut changed = report.clone();
    let row = selected(&mut changed, "company_gold_aisc_usd_per_oz");
    row.token = "2118".into();
    row.value = parse_token(&row.token).expect("changed number");
    assert_ne!(assess(&profile, &changed).digest(), expected);
    let mut changed = report.clone();
    selected(&mut changed, "company_gold_aisc_usd_per_oz")
        .basis
        .push_str(";qualifier=approximately");
    assert_ne!(assess(&profile, &changed).digest(), expected);
    let mut profile = profile.clone();
    profile.documents[0].published_at = "2031-02-02".into();
    let mut changed = report.clone();
    changed.documents = checked(&profile);
    assert_ne!(assess(&profile, &changed).digest(), expected);
}

#[test]
fn company_projection_rechecks_mutable_source_objects_and_two_distinct_readers() {
    let (profile, report) = fixture();
    let mut changed = report.clone();
    selected(&mut changed, "company_gold_aisc_usd_per_oz").value =
        parse_token("2118").expect("edited typed value");
    assert!(figures::assess(&profile, Some(&changed)).is_err());
    let mut changed = report.clone();
    selected(&mut changed, "company_gold_aisc_usd_per_oz").readers =
        vec!["reader_a".into(), "reader_a".into()];
    assert!(figures::assess(&profile, Some(&changed)).is_err());
    let mut changed = report.clone();
    selected(&mut changed, "company_gold_aisc_usd_per_oz").doc_sha256 = "1".repeat(64);
    assert!(figures::assess(&profile, Some(&changed)).is_err());
    let mut changed = report.clone();
    changed.documents[0].published_at = "2031-02-02".into();
    assert!(figures::assess(&profile, Some(&changed)).is_err());
}

#[test]
fn absent_company_evidence_is_optional_but_incomplete_company_readings_refuse() {
    let (profile, mut report) = fixture();
    assert!(
        figures::assess(&profile, None)
            .expect("optional evidence")
            .is_none()
    );
    let pending = selected(&mut report, "company_gold_aisc_usd_per_oz").clone();
    report.agreement.accepted.clear();
    assert!(
        figures::assess(&profile, Some(&report))
            .expect("no company rows")
            .is_none()
    );
    report
        .agreement
        .single_reader
        .push((pending.locator.clone(), "reader_a".into()));
    report
        .agreement
        .rejected_quantities
        .insert(pending.locator.clone(), BTreeSet::from([pending.quantity]));
    assert!(figures::assess(&profile, Some(&report)).is_err());
    report.agreement.rejected_quantities.clear();
    assert!(
        figures::assess(&profile, Some(&report)).is_err(),
        "unknown pending identity cannot be ignored"
    );
}

#[test]
fn unsupported_company_metrics_and_nonpoint_tokens_are_visible_refusals() {
    for token in ["2110 - 2120", "<= 2117", ">= 2117"] {
        let (profile, mut report) = fixture();
        let row = selected(&mut report, "company_gold_aisc_usd_per_oz");
        row.token = token.into();
        row.value = parse_token(token).expect("valid nonpoint token");
        assert!(figures::assess(&profile, Some(&report)).is_err());
    }
    let (profile, mut report) = fixture();
    selected(&mut report, "company_gold_aisc_usd_per_oz").quantity = "company_other_metric".into();
    assert!(figures::assess(&profile, Some(&report)).is_err());
}

#[test]
fn signed_company_costs_and_reserve_replacement_are_not_clamped() {
    for quantity in [
        "company_gold_aisc_usd_per_oz",
        "company_gold_reserve_replacement_pct",
    ] {
        let (profile, mut report) = fixture();
        let row = selected(&mut report, quantity);
        row.token = "(25)".into();
        row.value = parse_token(&row.token).expect("signed printed quantity");
        assert!(assess(&profile, &report).to_json().contains("\"v\":-25"));
    }
    let (profile, mut report) = fixture();
    let row = selected(&mut report, "company_gold_sold_koz");
    row.token = "(25)".into();
    row.value = parse_token(&row.token).expect("negative sold quantity");
    assert!(figures::assess(&profile, Some(&report)).is_err());
}

#[test]
fn registered_company_rows_reach_assurance_json_without_changing_ledger_root() {
    let (_, readings) = fixture();
    let root = write_workspace(&readings);
    let profile = load_issuer_profile(&root, "synthetic").expect("source registry");
    let report = run_public_assurance(&profile, &root).expect("source-backed assurance");
    let company = report
        .company_figures
        .as_ref()
        .expect("company figures wired into assurance");
    assert_eq!(company.figures().len(), 4);
    let rendered = report.to_json();
    let payload = json::parse(rendered.as_bytes()).expect("assurance JSON");
    assert_eq!(
        payload.get("company_figures"),
        Some(&json::parse(company.to_json().as_bytes()).expect("company JSON"))
    );
    let company_subtree = format!("{{\"company_figures\":{}}}", company.to_json());
    assert!(fmine_public::citation::uncited(&company_subtree).is_empty());
    let markdown = assure_report::markdown(&report).expect("readable company quotations");
    let company_markdown = markdown
        .split("### Company figures as quoted\n")
        .nth(1)
        .expect("company quotation section");
    for fragment in [
        "company\\_gold\\_aisc\\_usd\\_per\\_oz / 2030FY",
        "2117 USD\\_per\\_oz",
        "4200 koz",
        "close to 175 percent",
        "540 percent",
        "window: 2028-01-01/2030-12-31",
        "basis: reported\\_non\\_gaap",
        "basis: excluding\\_acquisitions\\_and\\_divestments",
        "metal coverage: gold\\_equivalent",
        "denominator: attributable\\_ounces\\_sold",
        "ownership: attributable",
        "currency: USD",
        "price deck: declared test deck",
        "https://example.invalid/Statement.pdf",
        "2031-02-01 \\(FACT: invented fixture publication\\)",
        "outside the identity-ledger certificate",
        "Reader agreement does not establish the issuer's correctness",
    ] {
        assert!(
            company_markdown.contains(fragment),
            "missing {fragment}: {company_markdown}"
        );
    }
    assert!(company_markdown.contains(&company.digest().to_hex()));
    for reading in &readings.agreement.accepted {
        assert!(company_markdown.contains(&reading.locator.to_string()));
        assert!(company_markdown.contains(&reading.doc_sha256));
    }
    assert_eq!(
        report.to_json(),
        rendered,
        "rendering must not change evidence"
    );
    let mut other_profile = profile.clone();
    other_profile.issuer = "another_synthetic_issuer".into();
    let mut crossed = report.clone();
    crossed.company_figures = figures::assess(&other_profile, report.transcriptions.as_ref())
        .expect("a separately labelled quotation receipt");
    assert!(fmine_public::citation::validate_report(&crossed).is_err());
    assert!(assure_report::markdown(&crossed).is_err());
    assert_eq!(
        run_public_assurance(&profile, &root)
            .expect("deterministic rerun")
            .to_json(),
        rendered
    );
    let path = transcriptions_path(&root, "synthetic");
    std::fs::rename(&path, path.with_extension("held"))
        .expect("withhold the optional transcription registry");
    let bare = run_public_assurance(&profile, &root).expect("workbook-only assurance");
    assert!(bare.company_figures.is_none());
    assert_eq!(
        bare.ledger_anchor.state_root,
        report.ledger_anchor.state_root
    );
}

#[test]
fn registered_company_document_changes_and_missing_bytes_refuse() {
    let (_, readings) = fixture();
    let root = write_workspace(&readings);
    let profile = load_issuer_profile(&root, "synthetic").expect("source registry");
    assert!(run_public_assurance(&profile, &root).is_ok());
    let source = root.join("docs/Statement.pdf");
    std::fs::write(&source, b"altered invented document").expect("change source bytes");
    let error = run_public_assurance(&profile, &root).expect_err("altered cited bytes");
    assert_eq!(error.code, "FMINE-REF-505");
    assert!(error.what.contains("Statement.pdf"));
    std::fs::rename(&source, source.with_extension("held")).expect("withhold source bytes");
    let error = run_public_assurance(&profile, &root).expect_err("missing cited bytes");
    assert_eq!(error.code, "FMINE-REF-506");
    assert!(error.what.contains("Statement.pdf"));
}

/// Changes one field of the invented AISC citation, leaving the source inventory untouched.
fn changed_aisc_citation(receipt: &str, from: &str, to: &str) -> String {
    let start = receipt.find("\"v\":2117").expect("invented AISC citation");
    let end = start + receipt[start..].find('}').expect("citation object end");
    let citation = &receipt[start..end];
    assert!(citation.contains(from), "field {from} in {citation}");
    format!(
        "{}{}{}",
        &receipt[..start],
        citation.replacen(from, to, 1),
        &receipt[end..]
    )
}

#[test]
fn company_citation_audit_rejects_changed_digest_and_out_of_document_pages() {
    let (profile, report) = fixture();
    let receipt = assess(&profile, &report).to_json();
    let digest_field = format!("\"sha256\":\"{}\"", sha256(STATEMENT).to_hex());
    let changed_digest = format!("\"sha256\":\"{}\"", "1".repeat(64));
    for (from, to, code) in [
        (
            digest_field.as_str(),
            changed_digest.as_str(),
            "source_digest_mismatch",
        ),
        (":p4:", ":p0:", "invalid_source_locator"),
        (":p4:", ":p9:", "invalid_source_locator"),
    ] {
        let changed = changed_aisc_citation(&receipt, from, to);
        let wrapped = format!("{{\"company_figures\":{changed}}}");
        let findings = fmine_public::citation::uncited(&wrapped);
        assert!(!findings.is_empty(), "changed {from} to {to} was accepted");
        assert!(format!("{findings:?}").contains(code), "{findings:?}");
    }
}

#[test]
fn company_document_sources_remain_resolvable_inside_report_objects() {
    let (profile, report) = fixture();
    let receipt = assess(&profile, &report).to_json();
    for rendered in [
        receipt.clone(),
        format!("{{\"company_figures\":{receipt}}}"),
        format!("{{\"payload\":{{\"company_figures\":{receipt}}}}}"),
    ] {
        let findings = fmine_public::citation::uncited(&rendered);
        assert!(findings.is_empty(), "{findings:?}");
    }
}

#[test]
fn company_workbook_receipts_cannot_cross_same_issuer_sources_or_changed_labels() {
    fn report(cost: f64) -> PublicAssuranceReport {
        let (mut profile, transcriptions) = fixture();
        let bytes = build_minimal_xlsx(&[MinimalSheet {
            name: "YTD".into(),
            hidden: false,
            cells: vec![
                (
                    "A1".into(),
                    MinimalCell::Text("Summary of Operations".into()),
                ),
                (
                    "A3".into(),
                    MinimalCell::Text("For the twelve months ended December 31,".into()),
                ),
                ("B3".into(), MinimalCell::Number(2030.0)),
                (
                    "B4".into(),
                    MinimalCell::Text("Gold sold (000s ozs attributable share)".into()),
                ),
                (
                    "C4".into(),
                    MinimalCell::Text("All-in sustaining costs ($/oz)".into()),
                ),
                ("A5".into(), MinimalCell::Text("Total Gold".into())),
                ("B5".into(), MinimalCell::Number(4200.0)),
                ("C5".into(), MinimalCell::Number(cost)),
            ],
        }]);
        let workbook =
            Workbook::from_bytes("Company.xlsx", &bytes).expect("invented company workbook");
        let source = LoadedSource {
            file_name: "Company.xlsx".into(),
            kind: SourceKind::MineStats,
            quarter: "2030Q4".into(),
            url: "https://example.invalid/Company.xlsx".into(),
            url_basis: "W1 table".into(),
            bytes: bytes.len() as u64,
            census: workbook.cell_census(),
            workbook,
        };
        profile.sources.push(RegisteredSource {
            file_name: source.file_name.clone(),
            kind: source.kind,
            quarter: source.quarter.clone(),
            url: source.url.clone(),
            url_basis: source.url_basis.clone(),
            bytes: source.bytes,
            sha256_hex: sha256(&bytes).to_hex(),
            retrieved_utc: None,
            published_at: None,
            published_at_basis: None,
        });
        let mut report = fmine_public::assess(&profile, Lane::Synthetic, vec![source]);
        report.company_figures = figures::assess_with_workbooks(
            &profile,
            Some(&transcriptions),
            &report.sources,
            &report.mine_stats,
            &report.mine_stats_claims.claims,
        )
        .expect("source-bound company receipt");
        report.transcriptions = Some(transcriptions);
        let company = report.company_figures.as_ref().expect("company figures");
        assert_eq!(
            company
                .figures()
                .iter()
                .filter(|f| f.workbook_check.is_some())
                .count(),
            2,
            "both company rates and sold quantities exercise source membership"
        );
        fmine_public::citation::validate_report(&report).expect("valid attached company receipt");
        report
    }

    let original = report(2117.0);
    let different = report(2118.0);
    assert_eq!(original.issuer, different.issuer);
    let mut crossed = original.clone();
    crossed.company_figures = different.company_figures;
    assert!(
        fmine_public::citation::report_findings(&crossed)
            .iter()
            .any(|finding| finding.kind == "noncanonical_company_workbook_claim")
    );
    assert!(fmine_public::citation::validate_report(&crossed).is_err());
    assert!(assure_report::markdown(&crossed).is_err());

    let mut relabelled = original;
    relabelled.sources[0].workbook.sheets[0]
        .cells_by_coord
        .get_mut(&(4, 2))
        .expect("sold header")
        .value = CellValue::Text("Gold produced (000s ozs attributable share)".into());
    assert!(
        fmine_public::citation::report_findings(&relabelled)
            .iter()
            .any(|finding| finding.kind == "company_workbook_label_mismatch")
    );
    assert!(assure_report::markdown(&relabelled).is_err());
}

#[test]
fn company_citation_preserves_escaped_document_names() {
    let (mut profile, mut report) = fixture();
    profile.documents[0].file = "Statement:amended.pdf".into();
    profile.documents[0].url = "https://example.invalid/Statement%3Aamended.pdf".into();
    report.documents = checked(&profile);
    for row in &mut report.agreement.accepted {
        row.locator.doc = "Statement:amended.pdf".into();
    }
    let receipt = assess(&profile, &report).to_json();
    assert!(receipt.contains("Statement%3Aamended.pdf:p4:"));
    assert!(receipt.contains("Statement:amended.pdf"));
    let wrapped = format!("{{\"company_figures\":{receipt}}}");
    let findings = fmine_public::citation::uncited(&wrapped);
    assert!(findings.is_empty(), "{findings:?}");
}
