//! BD-330.S1: invented company figures through real XLSX extraction, Claims and filed quotations.
//! No fixture establishes authentic issuer data, a complete source population or human sign-off.

#![allow(clippy::expect_used)]

use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

use fmine_cli::packet;
use fmine_core::hash::sha256;
use fmine_io::omf::json;
use fmine_io::xlsx::{
    MinimalCell, MinimalSheet, MinimalStyles, Workbook, build_minimal_xlsx_styled,
};
use fmine_public::figures::{self, CompanyFigure, CompanyFigures, CompanyWorkbookState as State};
use fmine_public::key::{OwnershipBasis, StatusKind, SubjectStatus};
use fmine_public::sources::{
    DocumentRow, IssuerProfile, RegisteredSource, SourceKind, load_issuer_profile,
    transcriptions_path,
};
use fmine_public::transcribe::{CheckedDocument, TranscriptionReport};
use fmine_public::{Lane, LoadedSource, PublicAssuranceReport, synthetic};
use fmine_registry::transcriptions::{Accepted, Agreement, Locator, parse_token};

#[path = "../../fmine-cli/src/assure_report.rs"]
#[allow(dead_code)]
mod assure_report;

const PDF: &[u8] = b"%PDF-1.7 invented company workbook comparison fixture";
const SOLD: &str = "Gold sold (000s ozs attributable share)";
const AISC: &str = "company_gold_aisc_usd_per_oz";

#[derive(Clone)]
struct Spec {
    file: String,
    release: String,
    year: u16,
    cost: MinimalCell,
    format: String,
    sold: String,
    period: String,
    subject: String,
    edits: Vec<(String, MinimalCell)>,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            file: "CompanyStats.xlsx".into(),
            release: "2030Q4".into(),
            year: 2030,
            cost: MinimalCell::Styled {
                raw: "2117".into(),
                xf: 1,
            },
            format: "0".into(),
            sold: SOLD.into(),
            period: "For the twelve months ended December 31,".into(),
            subject: "Total Gold7".into(),
            edits: Vec::new(),
        }
    }
}

fn text(value: &str) -> MinimalCell {
    MinimalCell::Text(value.into())
}

fn workbook(spec: &Spec) -> (LoadedSource, RegisteredSource, Vec<u8>) {
    let mut cells = vec![
        ("A1".into(), text("Summary of Operations")),
        ("A3".into(), text(&spec.period)),
        ("B3".into(), MinimalCell::Number(f64::from(spec.year))),
        (
            "B4".into(),
            text("Gold produced (000s ozs attributable share)"),
        ),
        ("C4".into(), text(&spec.sold)),
        ("D4".into(), text("All-In sustaining costs ($/oz)1")),
        ("A5".into(), text(&spec.subject)),
        ("B5".into(), MinimalCell::Number(4100.0)),
        ("C5".into(), MinimalCell::Number(4200.0)),
        ("D5".into(), spec.cost.clone()),
    ];
    for (at, value) in &spec.edits {
        cells.retain(|(found, _)| found != at);
        cells.push((at.clone(), value.clone()));
    }
    let bytes = build_minimal_xlsx_styled(
        &[MinimalSheet {
            name: "YTD".into(),
            hidden: false,
            cells,
        }],
        Some(&MinimalStyles {
            num_fmts: vec![(164, spec.format.clone())],
            xfs: vec![0, 164],
        }),
    );
    let parsed = Workbook::from_bytes(&spec.file, &bytes).expect("invented annual workbook");
    let url = format!("https://example.invalid/{}", spec.file);
    let source = LoadedSource {
        file_name: spec.file.clone(),
        kind: SourceKind::MineStats,
        quarter: spec.release.clone(),
        url: url.clone(),
        url_basis: "W1 table".into(),
        bytes: bytes.len() as u64,
        census: parsed.cell_census(),
        workbook: parsed,
    };
    let registered = RegisteredSource {
        file_name: spec.file.clone(),
        kind: SourceKind::MineStats,
        quarter: spec.release.clone(),
        url,
        url_basis: source.url_basis.clone(),
        bytes: source.bytes,
        sha256_hex: sha256(&bytes).to_hex(),
        retrieved_utc: None,
        published_at: None,
        published_at_basis: None,
    };
    (source, registered, bytes)
}

fn fixture(specs: &[Spec]) -> (IssuerProfile, TranscriptionReport, Vec<LoadedSource>) {
    let mut profile = synthetic::synthetic_profile();
    profile.subjects = vec!["Total Gold".into()];
    profile.regions.clear();
    profile.reconstructions.clear();
    profile.missing_facts.clear();
    profile.sources.clear();
    let document = DocumentRow {
        file: "Company.pdf".into(),
        dir: "docs".into(),
        kind: "mda".into(),
        url: "https://example.invalid/Company.pdf".into(),
        url_basis: "W1 table".into(),
        published_at: "2032-02-01".into(),
        published_at_basis: "FACT: invented document".into(),
        pages: 8,
        bytes: PDF.len() as u64,
        sha256: sha256(PDF).to_hex(),
    };
    profile.documents = vec![document.clone()];
    let mut sources = Vec::new();
    for spec in specs {
        let (source, registered, _) = workbook(spec);
        sources.push(source);
        profile.sources.push(registered);
    }
    let mut report = TranscriptionReport {
        registry: "registries/transcriptions/synthetic.toml".into(),
        documents: vec![CheckedDocument {
            file: document.file,
            kind: document.kind,
            published_at: document.published_at,
            published_at_basis: document.published_at_basis,
            sha256: document.sha256,
        }],
        entries: 0,
        agreement: Agreement::default(),
        tie: None,
    };
    add_year(&mut report, 2030, "2117");
    (profile, report, sources)
}

fn add_year(report: &mut TranscriptionReport, year: u16, cost: &str) {
    for (quantity, row, token, unit, basis, denominator, currency) in [
        (
            AISC,
            "Gold all-in sustaining costs",
            cost,
            "USD_per_oz",
            "reported_non_gaap",
            "attributable_ounces_sold",
            "USD",
        ),
        (
            "company_gold_sold_koz",
            "Gold sold",
            "4200",
            "koz",
            "reported",
            "none",
            "none",
        ),
    ] {
        report.agreement.accepted.push(Accepted { locator: Locator { doc: "Company.pdf".into(), page: 4,
            table: format!("Company annual figures {year}"), row: row.into(), col: year.to_string() },
            doc_sha256: sha256(PDF).to_hex(), token: token.into(), value: parse_token(token).expect("printed fixture point"),
            quantity: quantity.into(), unit: unit.into(), period: format!("{year}FY"),
            basis: format!("window={year}-01-01/{year}-12-31;basis={basis};metal_coverage=gold;denominator={denominator};ownership_basis=attributable;currency={currency}"),
            readers: vec!["fixture_a".into(), "fixture_b".into()] });
        report.entries += 2;
    }
}

fn run(
    profile: &IssuerProfile,
    transcriptions: &TranscriptionReport,
    sources: Vec<LoadedSource>,
) -> Result<CompanyFigures, fmine_evidence::Refusal> {
    let report = fmine_public::assess(profile, Lane::Synthetic, sources);
    figures::assess_with_workbooks(
        profile,
        Some(transcriptions),
        &report.sources,
        &report.mine_stats,
        &report.mine_stats_claims.claims,
    )
    .map(|receipt| receipt.expect("company quotations"))
}

fn aisc(receipt: &CompanyFigures) -> &CompanyFigure {
    receipt
        .figures()
        .iter()
        .find(|f| f.id == AISC && f.label.period == "2030FY")
        .expect("annual AISC quote")
}

#[test]
fn original_company_claim_and_every_printed_label_are_retained() {
    let (profile, readings, sources) = fixture(&[Spec::default()]);
    let receipt = run(&profile, &readings, sources).expect("original company comparison");
    let check = aisc(&receipt).workbook_check.as_ref().expect("AISC check");
    assert_eq!(check.state, State::Equal);
    assert_eq!(check.claim.locator, "CompanyStats.xlsx:YTD!D5");
    assert_eq!(check.claim.key.ownership_basis, OwnershipBasis::Unprinted);
    assert_eq!(
        check
            .denominator_claim
            .as_ref()
            .expect("sold source")
            .locator,
        "CompanyStats.xlsx:YTD!C5"
    );
    assert_eq!(check.labels.len(), 5);
    for (role, at, printed) in [
        ("subject", "A5", "Total Gold7"),
        ("metric", "D4", "All-In sustaining costs ($/oz)1"),
        ("sold_metric", "C4", SOLD),
        ("period", "A3", "For the twelve months ended December 31,"),
        ("year", "B3", "2030"),
    ] {
        let found = check
            .labels
            .iter()
            .find(|l| l.role == role)
            .expect("complete source interpretation");
        assert_eq!(found.at, format!("CompanyStats.xlsx:YTD!{at}"));
        assert_eq!(found.text, printed);
        assert_eq!(found.sha256, profile.sources[0].sha256_hex);
    }
    let json = receipt.to_json();
    assert!(json.contains(&check.claim.claim.claim_id.to_string()));
    assert!(json.contains("\"ownership_key\":\"unprinted\""));
    assert!(fmine_public::citation::uncited(&json).is_empty(), "{json}");
}

#[test]
fn exact_display_rounding_keeps_equal_overlap_touching_and_different_distinct() {
    for (quote, stored, format, expected) in [
        ("2117", "2117.49", "0", State::Equal),
        ("2117", "2117.1", "0.0", State::RoundingOverlap),
        ("2117", "2118", "0", State::RoundingOverlap),
        ("2117", "2119", "0", State::Different),
        ("2117.0", "2118.0", "0.0", State::Different),
        ("0", "0", "0", State::Equal),
        ("-25", "-25", "0", State::Equal),
    ] {
        let spec = Spec {
            cost: MinimalCell::Styled {
                raw: stored.into(),
                xf: 1,
            },
            format: format.into(),
            ..Spec::default()
        };
        let (profile, mut readings, sources) = fixture(&[spec]);
        let row = readings
            .agreement
            .accepted
            .iter_mut()
            .find(|row| row.quantity == AISC)
            .expect("AISC row");
        row.token = quote.into();
        row.value = parse_token(quote).expect("signed exact point");
        let receipt = run(&profile, &readings, sources).expect("exact comparison");
        assert_eq!(
            aisc(&receipt)
                .workbook_check
                .as_ref()
                .expect("comparison")
                .state,
            expected,
            "{quote} / {stored} ({format})"
        );
    }
}

#[test]
fn later_matching_comparative_never_replaces_different_original() {
    let original = Spec {
        cost: MinimalCell::Number(2200.0),
        ..Spec::default()
    };
    let later = Spec {
        file: "Later.xlsx".into(),
        release: "2031Q1".into(),
        ..Spec::default()
    };
    let (profile, readings, sources) = fixture(&[original, later]);
    let mut report = fmine_public::assess(&profile, Lane::Synthetic, sources.clone());
    let receipt = run(&profile, &readings, sources).expect("both vintages remain visible");
    let figure = aisc(&receipt);
    assert_eq!(
        figure.workbook_check.as_ref().expect("original").state,
        State::Different
    );
    assert_eq!(figure.workbook_exclusions.len(), 1);
    assert_eq!(figure.workbook_exclusions[0].release, "2031Q1");
    assert_eq!(
        figure.workbook_exclusions[0].reason,
        "not_original_fy_release"
    );
    let text = receipt.to_json();
    assert!(text.contains("\"v\":2117"));
    assert!(text.contains("\"v\":2200"));
    assert!(fmine_public::citation::uncited(&text).is_empty());
    report.company_figures = Some(receipt);
    report.transcriptions = Some(readings);
    let markdown = assure_report::markdown(&report).expect("readable material disagreement");
    for fragment in [
        "| different | 2200 usd\\_per\\_oz | 2030Q4 |",
        "Other company vintages retained without substitution:",
        "not\\_original\\_fy\\_release",
        "Later.xlsx:YTD!D5",
    ] {
        assert!(
            markdown.contains(fragment),
            "missing {fragment}: {markdown}"
        );
    }
}

#[test]
fn absent_original_or_unrelated_year_stays_optional_with_exclusions_visible() {
    for spec in [
        Spec {
            release: "2031Q1".into(),
            ..Spec::default()
        },
        Spec {
            release: "2031Q4".into(),
            year: 2031,
            ..Spec::default()
        },
        Spec {
            subject: "Site G (60%)1".into(),
            ..Spec::default()
        },
        Spec {
            period: "For the period ended December 31,".into(),
            ..Spec::default()
        },
    ] {
        let (profile, readings, sources) = fixture(std::slice::from_ref(&spec));
        if spec.period == "For the period ended December 31," {
            let report = fmine_public::assess(&profile, Lane::Synthetic, sources.clone());
            assert!(!report.mine_stats[0].1.refusals.is_empty());
        }
        let receipt = run(&profile, &readings, sources).expect("partial corpus quotation");
        assert!(aisc(&receipt).workbook_check.is_none());
        assert_eq!(
            aisc(&receipt).workbook_exclusions.len(),
            usize::from(spec.release == "2031Q1")
        );
    }
}

#[test]
fn duplicate_original_counterparts_refuse_even_when_the_values_match() {
    let duplicate = Spec {
        file: "SecondOriginal.xlsx".into(),
        ..Spec::default()
    };
    let (profile, readings, sources) = fixture(&[Spec::default(), duplicate]);
    let error = run(&profile, &readings, sources).expect_err("ambiguous original population");
    assert!(error.what.contains("one original company"), "{error:?}");
}

#[test]
fn produced_unprinted_and_noncalendar_labels_cannot_pass_on_matching_values() {
    let invalid = [
        Spec {
            sold: "Gold sold (000s ozs)".into(),
            ..Spec::default()
        },
        Spec {
            sold: "Gold produced (000s ozs attributable share)".into(),
            ..Spec::default()
        },
        Spec {
            edits: vec![(
                "D4".into(),
                text("All-in sustaining costs ($/oz) per ounce produced"),
            )],
            ..Spec::default()
        },
        Spec {
            period: "For the twelve months ended June 30,".into(),
            ..Spec::default()
        },
        Spec {
            subject: "Total Gold (100%)".into(),
            ..Spec::default()
        },
        Spec {
            edits: vec![("C3".into(), text("2030"))],
            ..Spec::default()
        },
    ];
    for spec in invalid {
        let (profile, readings, sources) = fixture(&[spec]);
        assert!(run(&profile, &readings, sources).is_err());
    }
}

#[test]
fn placeholders_missing_display_and_status_qualified_amounts_are_not_numeric_matches() {
    for value in [
        text("—"),
        text("n/a"),
        MinimalCell::Styled {
            raw: "2117".into(),
            xf: 1,
        },
    ] {
        let spec = Spec {
            cost: value.clone(),
            format: if matches!(value, MinimalCell::Styled { .. }) {
                "unsupported".into()
            } else {
                "0".into()
            },
            ..Spec::default()
        };
        let (profile, readings, sources) = fixture(&[spec]);
        assert!(run(&profile, &readings, sources).is_err());
    }
    let (mut profile, readings, sources) = fixture(&[Spec::default()]);
    profile.subject_statuses.push(SubjectStatus {
        subject: "Total Gold".into(),
        kind: StatusKind::Withheld,
        first: (2030, 1),
        last: Some((2030, 12)),
        evidence: "synthetic withholding".into(),
    });
    assert!(run(&profile, &readings, sources).is_err());
}

#[test]
fn mutable_claim_read_and_registry_metadata_cannot_spoof_source_evidence() {
    let (profile, readings, sources) = fixture(&[Spec::default()]);
    let baseline = fmine_public::assess(&profile, Lane::Synthetic, sources);
    let check = |profile: &IssuerProfile, report: &PublicAssuranceReport| {
        figures::assess_with_workbooks(
            profile,
            Some(&readings),
            &report.sources,
            &report.mine_stats,
            &report.mine_stats_claims.claims,
        )
    };
    let mut report = baseline.clone();
    report
        .mine_stats_claims
        .claims
        .iter_mut()
        .find(|c| c.key.line.label == "summary:aisc_usd_per_oz")
        .expect("AISC Claim")
        .label_as_printed = Some("Invented header".into());
    assert!(check(&profile, &report).is_err());
    let mut report = baseline.clone();
    report.mine_stats[0].1.values[0].period_label = "Invented period".into();
    assert!(check(&profile, &report).is_err());
    let mut changed = profile.clone();
    changed.sources[0].sha256_hex = "a".repeat(64);
    assert!(check(&changed, &baseline).is_err());
}

#[test]
fn source_order_is_irrelevant_but_source_labels_change_receipt_digest() {
    let later = Spec {
        file: "Later.xlsx".into(),
        release: "2031Q1".into(),
        ..Spec::default()
    };
    let (mut profile, readings, mut sources) = fixture(&[Spec::default(), later]);
    let first = run(&profile, &readings, sources.clone()).expect("baseline");
    profile.sources.reverse();
    sources.reverse();
    assert_eq!(
        first.to_json(),
        run(&profile, &readings, sources)
            .expect("reordered")
            .to_json()
    );
    let (profile, readings, sources) = fixture(&[Spec {
        subject: "Total Gold8".into(),
        ..Spec::default()
    }]);
    let changed =
        run(&profile, &readings, sources).expect("same semantics, distinct printed source");
    let (profile, readings, sources) = fixture(&[Spec::default()]);
    let original = run(&profile, &readings, sources).expect("original source");
    assert_ne!(changed.digest(), original.digest());
}

#[test]
fn one_document_can_quote_multiple_years_without_collapsing_the_company_series() {
    let next = Spec {
        file: "NextYear.xlsx".into(),
        release: "2031Q4".into(),
        year: 2031,
        ..Spec::default()
    };
    let (profile, mut readings, sources) = fixture(&[Spec::default(), next]);
    add_year(&mut readings, 2031, "2117");
    let receipt = run(&profile, &readings, sources).expect("two company years");
    assert_eq!(receipt.figures().len(), 4);
    for figure in receipt.figures() {
        let check = figure.workbook_check.as_ref().expect("each original FY");
        assert_eq!(check.state, State::Equal);
        assert_eq!(check.claim.key.valid_period.code(), figure.label.period);
    }
}

#[test]
fn registered_source_loader_and_assurance_emit_the_attached_company_check() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "fmine-company-workbook-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root.join("corpus")).expect("fixture corpus");
    std::fs::create_dir_all(root.join("docs")).expect("fixture document directory");
    std::fs::create_dir_all(root.join("registries/sources")).expect("fixture registry");
    let spec = Spec::default();
    let (_, source, bytes) = workbook(&spec);
    std::fs::write(root.join("corpus").join(&source.file_name), bytes)
        .expect("fixture workbook bytes");
    std::fs::write(root.join("docs/Company.pdf"), PDF).expect("fixture document bytes");
    let registry = format!(
        "schema = \"fmine.sources.v1\"\nissuer = \"synthetic\"\ncorpus_dir = \"corpus\"\nretrieved_utc = \"synthetic\"\nurl_prefix = \"https://example.invalid/\"\n\n[[source]]\nfile = \"{}\"\nkind = \"mine_stats\"\nquarter = \"2030Q4\"\npath = \"{}\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\n\n[[subject]]\nname = \"Total Gold\"\nkind = \"site\"\n\n[[document]]\nfile = \"Company.pdf\"\ndir = \"docs\"\nkind = \"mda\"\nurl = \"https://example.invalid/Company.pdf\"\nurl_basis = \"W1 table\"\npublished_at = \"2032-02-01\"\npublished_at_basis = \"FACT: invented document\"\npages = 8\nbytes = {}\nsha256 = \"{}\"\n",
        source.file_name,
        source.file_name,
        source.bytes,
        source.sha256_hex,
        PDF.len(),
        sha256(PDF).to_hex()
    );
    std::fs::write(root.join("registries/sources/synthetic.toml"), registry)
        .expect("source registry");
    let (_, readings, _) = fixture(&[spec]);
    let mut text = String::from("schema = \"fmine.transcriptions.v1\"\nissuer = \"synthetic\"\n");
    for a in &readings.agreement.accepted {
        for reader in &a.readers {
            let _ = write!(
                text,
                "\n[[entry]]\ndoc = \"Company.pdf\"\ndoc_sha256 = \"{}\"\npage = 4\ntable = \"{}\"\nrow = \"{}\"\ncol = \"{}\"\ntoken = \"{}\"\nquantity = \"{}\"\nunit = \"{}\"\nbasis = \"{}\"\nperiod = \"{}\"\nreader = \"{reader}\"\n",
                a.doc_sha256,
                a.locator.table,
                a.locator.row,
                a.locator.col,
                a.token,
                a.quantity,
                a.unit,
                a.basis,
                a.period
            );
        }
    }
    let path = transcriptions_path(&root, "synthetic");
    std::fs::create_dir_all(path.parent().expect("transcription parent"))
        .expect("transcription directory");
    std::fs::write(path, text).expect("reader entries");
    let profile = load_issuer_profile(&root, "synthetic").expect("real source loader");
    let report = fmine_public::run_public_assurance(&profile, &root)
        .expect("assurance with company comparison");
    let receipt = report.company_figures.as_ref().expect("company receipt");
    assert_eq!(
        aisc(receipt)
            .workbook_check
            .as_ref()
            .expect("registered workbook check")
            .state,
        State::Equal
    );
    assert!(fmine_public::citation::uncited(&receipt.to_json()).is_empty());
    let json = report.to_json();
    let payload = json::parse(json.as_bytes()).expect("assurance JSON");
    assert_eq!(
        payload.get("company_figures"),
        Some(&json::parse(receipt.to_json().as_bytes()).expect("company receipt JSON"))
    );
    let markdown = assure_report::markdown(&report).expect("render registered company comparison");
    for fragment in [
        "Workbook comparison",
        "| equal | 2117 usd\\_per\\_oz | 2030Q4 |",
        "CompanyStats.xlsx:YTD!D5",
        "Attributable sold denominator evidence: Claim",
        "CompanyStats.xlsx:YTD!C5",
        "Label role",
        "Total Gold7",
        "All-In sustaining costs \\($/oz\\)1",
        "Gold sold \\(000s ozs attributable share\\)",
        "For the twelve months ended December 31,",
        "CompanyStats.xlsx:YTD!B3",
        "Source ownership keys stay unchanged",
        "outside the identity-ledger certificate",
    ] {
        assert!(
            markdown.contains(fragment),
            "missing {fragment}: {markdown}"
        );
    }
    let check = aisc(receipt)
        .workbook_check
        .as_ref()
        .expect("company check");
    assert!(markdown.contains(&check.claim.claim.claim_id.to_string().replace('_', "\\_")));
    assert!(markdown.contains(&check.claim.key.reporting_vintage.file_sha256));
    assert_eq!(report.to_json(), json, "rendering preserves the evidence");
}
