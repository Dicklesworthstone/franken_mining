//! BD-504e: independently specified cross-workbook answers through the actual XLSX readers.
//! Invented source bytes do not establish the real-issuer T18 census or a completed M0 gate.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use fmine_core::hash::sha256;
use fmine_io::xlsx::{
    MinimalCell, MinimalSheet, MinimalStyles, Workbook, build_minimal_xlsx_styled,
};
use fmine_numerics::exact_feas::Rat;
use fmine_public::consistency::workbooks::{WorkbookComparison, WorkbookState};
use fmine_public::key::{OwnershipBasis, ShareSource, StatusKind, SubjectStatus};
use fmine_public::sources::{
    DocumentRow, IssuerProfile, PrintedShareCorrection, RegisteredSource, SourceKind,
    transcriptions_path,
};
use fmine_public::{
    Lane, LoadedSource, PublicAssuranceReport, assess, run_public_assurance, synthetic,
};
use fmine_registry::sources::FiledReconciliation;

fn source(file: &str, kind: SourceKind, bytes: &[u8]) -> LoadedSource {
    let workbook = Workbook::from_bytes(file, bytes).expect("invented workbook");
    LoadedSource {
        file_name: file.into(),
        kind,
        quarter: "2030Q1".into(),
        url: "https://example.invalid/workbook.xlsx".into(),
        url_basis: "synthetic".into(),
        bytes: bytes.len() as u64,
        census: workbook.cell_census(),
        workbook,
    }
}

fn fixture(cost: &str, share: &str, withheld: bool) -> (IssuerProfile, Vec<LoadedSource>) {
    fixture_with_sold_header(
        cost,
        share,
        withheld,
        "Gold sold (000s ozs attributable share)",
        &[],
    )
}

fn fixture_with_sold_header(
    cost: &str,
    share: &str,
    withheld: bool,
    sold_header: &str,
    ownership_notes: &[&str],
) -> (IssuerProfile, Vec<LoadedSource>) {
    let (profile, aisc, stats) = fixture_bytes(cost, share, withheld, sold_header, ownership_notes);
    (
        profile,
        vec![
            source("aisc.xlsx", SourceKind::AiscReconciliation, &aisc),
            source("stats.xlsx", SourceKind::MineStats, &stats),
        ],
    )
}

fn fixture_bytes(
    cost: &str,
    share: &str,
    withheld: bool,
    sold_header: &str,
    ownership_notes: &[&str],
) -> (IssuerProfile, Vec<u8>, Vec<u8>) {
    let mut profile = synthetic::synthetic_profile();
    profile.subjects = vec!["Site H".into()];
    profile.regions.clear();
    profile.reconstructions.clear();
    profile.missing_facts.clear();
    if withheld {
        profile.subject_statuses.push(SubjectStatus {
            subject: "Site H".into(),
            kind: StatusKind::Withheld,
            first: (2030, 1),
            last: Some((2030, 3)),
            evidence: "synthetic withholding".into(),
        });
    }
    let mut cells = synthetic::synthetic_aisc_cells();
    for (at, value) in &mut cells {
        if at == "A1" {
            *value = MinimalCell::Text("Reconciliation of gold cost of sales to total cash costs and all-in sustaining costs".into());
        }
    }
    cells.extend(
        ownership_notes
            .iter()
            .enumerate()
            .map(|(index, &note)| (format!("A{}", 42 + index), MinimalCell::Text(note.into()))),
    );
    if withheld {
        for (at, value) in &mut cells {
            if at == "K14" {
                *value = MinimalCell::Number(0.0);
            }
        }
    }
    let aisc = build_minimal_xlsx_styled(
        &[MinimalSheet {
            name: "Q1 2030".into(),
            hidden: false,
            cells,
        }],
        Some(&synthetic::synthetic_aisc_styles()),
    );
    let text = |s: &str| MinimalCell::Text(s.into());
    let number = |s: &str| MinimalCell::Styled {
        raw: s.into(),
        xf: 1,
    };
    let stats = build_minimal_xlsx_styled(
        &[MinimalSheet {
            name: "QTD".into(),
            hidden: false,
            cells: vec![
                ("A1".into(), text("Summary of Operations")),
                ("A3".into(), text("For the three months ended March 31,")),
                ("B3".into(), MinimalCell::Number(2030.0)),
                ("B4".into(), text("Gold produced (000s ozs 100%)")),
                (
                    "C4".into(),
                    text("Gold produced (000s ozs attributable share)"),
                ),
                ("D4".into(), text(sold_header)),
                ("E4".into(), text("Cost of sales ($/oz)")),
                ("F4".into(), text("Total cash costs ($/oz)")),
                ("G4".into(), text("All-in sustaining costs ($/oz)")),
                (
                    "A5".into(),
                    if share.is_empty() {
                        text("Site H")
                    } else {
                        text(&format!("Site H ({share}%)"))
                    },
                ),
                ("B5".into(), number("100")),
                ("C5".into(), number("75")),
                ("D5".into(), number("150")),
                (
                    "E5".into(),
                    if withheld { text("— ") } else { number(cost) },
                ),
                ("F5".into(), number("1500")),
                ("G5".into(), number("1667")),
            ],
        }],
        Some(&MinimalStyles {
            num_fmts: vec![],
            xfs: vec![0, 1],
        }),
    );
    (profile, aisc, stats)
}

fn run(cost: &str) -> PublicAssuranceReport {
    let (profile, sources) = fixture(cost, "75", false);
    let report = assess(&profile, Lane::Synthetic, sources);
    fmine_public::citation::validate_report(&report).expect("authentic source Claims");
    assert!(report.mine_stats_claims.refusals.is_empty());
    report
}

fn cost(report: &PublicAssuranceReport) -> &WorkbookComparison {
    report
        .workbook_comparisons
        .rows
        .iter()
        .find(|r| r.subject == "Site H" && r.metric == "cos_usd_per_oz")
        .expect("cost comparison retained")
}

#[test]
fn filed_operating_share_qualifies_unprinted_same_release_workbooks() {
    let (mut profile, aisc, stats) = fixture_bytes(
        "2000",
        "",
        false,
        "Gold sold (000s ozs attributable share)",
        &[],
    );
    profile.shares.clear();
    let ws = std::env::temp_dir().join(format!("fmine-filed-ownership-{}", std::process::id()));
    let corpus = ws.join(&profile.corpus_dir);
    std::fs::create_dir_all(&corpus).unwrap();
    profile.sources = [
        ("aisc.xlsx", SourceKind::AiscReconciliation, aisc),
        ("stats.xlsx", SourceKind::MineStats, stats),
    ]
    .into_iter()
    .map(|(file, kind, bytes)| {
        std::fs::write(corpus.join(file), &bytes).unwrap();
        RegisteredSource {
            file_name: file.into(),
            kind,
            quarter: "2030Q1".into(),
            url: format!("https://example.invalid/{file}"),
            url_basis: "W1 table".into(),
            bytes: bytes.len() as u64,
            sha256_hex: sha256(&bytes).to_hex(),
            retrieved_utc: None,
            published_at: None,
            published_at_basis: None,
        }
    })
    .collect();
    let bytes = b"%PDF-1.7 synthetic ownership citation fixture";
    std::fs::write(corpus.join("Mda.pdf"), bytes).unwrap();
    let digest = sha256(bytes).to_hex();
    let url = "https://example.invalid/Mda.pdf";
    profile.workbook_filings.insert(
        "aisc.xlsx".into(),
        FiledReconciliation {
            pdf_url: url.into(),
            pdf_sha256: digest.clone(),
            page: 4,
            accession: None,
            operating_ownership_pdf_sha256: None,
        },
    );
    profile.documents = vec![DocumentRow {
        file: "Mda.pdf".into(),
        dir: profile.corpus_dir.clone(),
        kind: "mda".into(),
        url: url.into(),
        url_basis: "W1 table".into(),
        published_at: "2030-05-01".into(),
        published_at_basis: "FACT: synthetic fixture".into(),
        pages: 8,
        bytes: bytes.len() as u64,
        sha256: digest.clone(),
    }];
    let path = transcriptions_path(&ws, &profile.issuer);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let entry = |reader: &str| {
        format!(
            "\n[[entry]]\ndoc = \"Mda.pdf\"\ndoc_sha256 = \"{digest}\"\npage = 2\n\
             table = \"Operating Performance\"\nrow = \"Site H\"\ncol = \"Ownership\"\n\
             token = \"100%\"\nquantity = \"workbook_ownership_site_h_2030q1\"\nunit = \"percent\"\n\
             basis = \"operating_site_ownership\"\nperiod = \"2030Q1\"\nreader = \"{reader}\"\n"
        )
    };
    let rows = format!("{}{}", entry("alpha"), entry("beta"));
    let write_rows = |rows: &str| {
        std::fs::write(
            &path,
            format!(
                "schema = \"fmine.transcriptions.v1\"\nissuer = \"{}\"\n{rows}",
                profile.issuer
            ),
        )
        .unwrap();
    };
    write_rows(&rows);
    let report = run_public_assurance(&profile, &ws).unwrap();
    assert_eq!(
        report
            .transcriptions
            .as_ref()
            .unwrap()
            .agreement
            .accepted
            .len(),
        1
    );
    let row = cost(&report);
    assert_eq!(row.state, WorkbookState::Equal, "{:?}", row.reason);
    assert_eq!(row.confirmed_share, Some(Rat::from_integer(1)));
    assert_eq!(
        row.basis_citations[2].at,
        "Mda.pdf:p2:Operating Performance:Site H/Ownership"
    );
    assert_eq!(row.basis_citations[2].sha256, digest);
    assert_eq!(row.basis_citations[2].text, "100%");
    fmine_cli::packet::packets_from_report(&report).expect("CLI report accepts the filed percent");
    assert_eq!(
        row.reconciliation[0].key.ownership_basis,
        OwnershipBasis::Unprinted
    );
    assert_eq!(
        row.mine_stats[0].key.ownership_basis,
        OwnershipBasis::Unprinted
    );

    let mut unlinked = report.clone();
    unlinked.workbook_filings.clear();
    assert!(fmine_public::citation::validate_report(&unlinked).is_err());
    let mut tampered = report;
    let row = tampered
        .workbook_comparisons
        .rows
        .iter_mut()
        .find(|row| row.subject == "Site H" && row.metric == "cos_usd_per_oz")
        .unwrap();
    row.basis_citations[2].text = "95%".into();
    assert!(
        fmine_public::citation::report_findings(&tampered)
            .iter()
            .any(|finding| finding.kind == "workbook_basis_source_mismatch")
    );

    let mut foreign = profile.clone();
    foreign
        .workbook_filings
        .get_mut("aisc.xlsx")
        .unwrap()
        .pdf_sha256 = "f".repeat(64);
    let foreign = run_public_assurance(&foreign, &ws).unwrap();
    assert_eq!(cost(&foreign).reason, Some("ownership_unprinted"));

    let historical = profile.clone().through("2030Q1").unwrap();
    let historical = run_public_assurance(&historical, &ws).unwrap();
    assert_eq!(cost(&historical).reason, Some("ownership_unprinted"));

    for (from, to) in [
        ("period = \"2030Q1\"", "period = \"2029Q4\""),
        ("row = \"Site H\"", "row = \"Other Site\""),
        (
            "basis = \"operating_site_ownership\"",
            "basis = \"reserve_ownership\"",
        ),
        (
            "table = \"Operating Performance\"",
            "table = \"Gold Mineral Reserves\"",
        ),
        ("token = \"100%\"", "token = \"95%\""),
    ] {
        write_rows(&rows.replace(from, to));
        let other = run_public_assurance(&profile, &ws).unwrap();
        let row = cost(&other);
        assert_eq!(row.reason, Some("ownership_unprinted"), "{to}");
        assert!(row.basis_citations.is_empty(), "{to}");
    }

    write_rows(&entry("alpha"));
    let single = run_public_assurance(&profile, &ws).unwrap();
    assert_eq!(
        single.transcriptions.unwrap().agreement.single_reader.len(),
        1
    );
    assert_eq!(
        single
            .workbook_comparisons
            .rows
            .iter()
            .filter(|r| r.confirmed_share.is_some())
            .count(),
        0
    );

    let release_rows = rows.replace(
        "Operating Performance",
        "Production and Cost Summary - Gold (continued)",
    );
    write_rows(&release_rows);
    let mut results = profile.clone();
    results.documents[0].kind = "results_release".into();
    let filing = results.workbook_filings.get_mut("aisc.xlsx").unwrap();
    filing.pdf_sha256 = "f".repeat(64);
    let unlinked = run_public_assurance(&results, &ws).unwrap();
    assert_eq!(cost(&unlinked).reason, Some("ownership_unprinted"));

    results
        .workbook_filings
        .get_mut("aisc.xlsx")
        .unwrap()
        .operating_ownership_pdf_sha256 = Some(digest.clone());
    let linked = run_public_assurance(&results, &ws).unwrap();
    let row = cost(&linked);
    assert_eq!(row.state, WorkbookState::Equal, "{:?}", row.reason);
    assert_eq!(row.confirmed_share, Some(Rat::from_integer(1)));
    assert_eq!(
        row.basis_citations[2].at,
        "Mda.pdf:p2:Production and Cost Summary - Gold (continued):Site H/Ownership"
    );
    assert_eq!(row.basis_citations[2].sha256, digest);

    write_rows(&release_rows.replace(
        "Production and Cost Summary - Gold (continued)",
        "Gold Mineral Reserves",
    ));
    let wrong_panel = run_public_assurance(&results, &ws).unwrap();
    assert_eq!(cost(&wrong_panel).reason, Some("ownership_unprinted"));

    write_rows(&rows);
    std::fs::write(corpus.join("Mda.pdf"), b"%PDF-1.7 altered fixture").unwrap();
    let refused = run_public_assurance(&profile, &ws).unwrap_err();
    assert_eq!((refused.code, refused.exit_code), ("FMINE-REF-505", 8));
    assert!(refused.what.contains("Mda.pdf"));
}

#[test]
fn original_workbook_values_match_at_displayed_precision_with_both_sources() {
    let report = run("2000.4");
    let cost = cost(&report);
    assert_eq!(cost.state, WorkbookState::Equal);
    assert_eq!(
        cost.difference.as_ref().unwrap().point,
        Rat::from_integer(0)
    );
    assert_eq!(cost.reconciliation[0].locator, "aisc.xlsx:Q1 2030!K14");
    assert_eq!(cost.mine_stats[0].locator, "stats.xlsx:QTD!E5");
    assert_eq!(report.workbook_comparisons.rows.len(), 4);
    let sold = report
        .workbook_comparisons
        .rows
        .iter()
        .find(|r| r.metric == "au_sold_attr_koz")
        .unwrap();
    assert_eq!(sold.state, WorkbookState::Equal);
    for metric in ["tcc_usd_per_oz", "aisc_usd_per_oz"] {
        let rate = report
            .workbook_comparisons
            .rows
            .iter()
            .find(|r| r.metric == metric)
            .unwrap();
        assert_eq!(rate.state, WorkbookState::Equal);
        assert_eq!(rate.confirmed_share, Some(Rat::new(3, 4).unwrap()));
        assert_eq!(rate.basis_citations.len(), 3);
        assert_eq!(rate.basis_citations[0].at, "aisc.xlsx:Q1 2030!A1");
        assert_eq!(rate.basis_citations[1].at, "aisc.xlsx:Q1 2030!A13");
        assert_eq!(rate.basis_citations[2].at, "stats.xlsx:QTD!A5");
    }
    let json = report.to_json();
    for expected in [
        "\"workbook_comparisons\"",
        "2000.4",
        "\"point\":\"0/1\"",
        "aisc.xlsx:Q1 2030!K14",
        "stats.xlsx:QTD!E5",
    ] {
        assert!(json.contains(expected), "missing {expected}");
    }
}

#[test]
fn workbook_filenames_with_colons_keep_source_bindings_and_exact_comparisons() {
    let baseline = run("2000");
    for names in [
        ["aisc:2030.xlsx", "stats.xlsx"],
        ["aisc.xlsx", "stats:2030%Q1.xlsx"],
        ["aisc:2030.xlsx", "stats:2030%Q1.xlsx"],
    ] {
        let (profile, mut sources) = fixture("2000", "75", false);
        for (source, name) in sources.iter_mut().zip(names) {
            source.file_name = name.into();
            source.workbook.artifact_path = name.into();
        }
        let report = assess(&profile, Lane::Synthetic, sources);
        fmine_public::citation::validate_report(&report)
            .expect("the registered filename is part of the source identity");
        assert_eq!(report.workbook_comparisons.rows.len(), 4);
        for (actual, expected) in report
            .workbook_comparisons
            .rows
            .iter()
            .zip(&baseline.workbook_comparisons.rows)
        {
            assert_eq!(actual.metric, expected.metric);
            assert_eq!(actual.state, WorkbookState::Equal);
            assert_eq!(actual.difference, expected.difference);
            assert_eq!(actual.confirmed_share, expected.confirmed_share);
            assert_eq!(actual.basis_citations.len(), expected.basis_citations.len());
            for citation in &actual.basis_citations {
                assert!(
                    names
                        .iter()
                        .any(|name| citation.at.starts_with(&format!("{name}:")))
                );
            }
        }
        assert_eq!(
            cost(&report).reconciliation[0].locator,
            format!("{}:Q1 2030!K14", names[0])
        );
        assert_eq!(
            cost(&report).mine_stats[0].locator,
            format!("{}:QTD!E5", names[1])
        );
        let mut tampered = report;
        let row = tampered
            .workbook_comparisons
            .rows
            .iter_mut()
            .find(|row| row.metric == "tcc_usd_per_oz")
            .unwrap();
        row.basis_citations[0].at = "absent:2030.xlsx:Q1 2030!A1".into();
        let refusal = fmine_public::citation::validate_report(&tampered)
            .expect_err("a similar-looking filename cannot supply the basis");
        assert_eq!(refusal.code, "FMINE-REF-208");
        assert!(refusal.what.contains("basis_citations[0]"));
    }
}

#[test]
fn ambiguous_workbook_locator_never_selects_one_of_two_sources() {
    let (profile, mut sources) = fixture("2000", "75", false);
    sources[0].file_name = "aisc:2030.xlsx".into();
    sources[0].workbook.artifact_path = sources[0].file_name.clone();
    // An adversarial source names a sheet that collides with the other source's literal citation.
    let alias = build_minimal_xlsx_styled(
        &[MinimalSheet {
            name: "2030.xlsx:Q1 2030".into(),
            hidden: false,
            cells: synthetic::synthetic_aisc_cells(),
        }],
        Some(&synthetic::synthetic_aisc_styles()),
    );
    sources.push(source("aisc", SourceKind::AiscReconciliation, &alias));
    let report = assess(&profile, Lane::Synthetic, sources);
    assert!(
        fmine_public::citation::report_findings(&report)
            .iter()
            .any(|finding| finding.kind == "ambiguous_source_locator")
    );
    assert_eq!(
        fmine_public::citation::validate_report(&report)
            .expect_err("both complete source paths resolve the same citation")
            .code,
        "FMINE-REF-208"
    );
}

#[test]
fn changed_workbook_values_distinguish_rounding_overlap_and_disjoint_bounds() {
    let same = run("2000");
    let touch = run("2001");
    let different = run("2002");
    assert_eq!(cost(&touch).state, WorkbookState::RoundingOverlap);
    assert_eq!(
        cost(&touch).difference.as_ref().unwrap().upper,
        Rat::from_integer(0)
    );
    let row = cost(&different);
    assert_eq!(row.state, WorkbookState::Different);
    let difference = row.difference.as_ref().unwrap();
    assert_eq!(
        (&difference.point, &difference.lower, &difference.upper),
        (
            &Rat::from_integer(-2),
            &Rat::from_integer(-3),
            &Rat::from_integer(-1)
        )
    );
    assert_ne!(
        same.workbook_comparisons.digest(),
        different.workbook_comparisons.digest()
    );
    assert_ne!(
        same.ledger_anchor.state_root,
        different.ledger_anchor.state_root
    );
}

#[test]
fn missing_duplicate_and_incompatible_counterparts_cannot_supply_agreement() {
    let (profile, mut sources) = fixture("2000", "75", false);
    let missing = assess(&profile, Lane::Synthetic, sources[..1].to_vec());
    assert_eq!(
        cost(&missing).reason,
        Some("mine_stats_counterpart_missing")
    );
    assert_eq!(missing.workbook_comparisons.rows.len(), 4);
    let mut duplicate = sources[1].clone();
    duplicate.file_name = "another-stats.xlsx".into();
    duplicate.workbook.artifact_path = duplicate.file_name.clone();
    sources.push(duplicate);
    let ambiguous = assess(&profile, Lane::Synthetic, sources);
    assert_eq!(cost(&ambiguous).reason, Some("ambiguous_mine_stats"));
    assert_eq!(cost(&ambiguous).mine_stats.len(), 2);
    let (profile, sources) = fixture("2000", "50", false);
    let basis = assess(&profile, Lane::Synthetic, sources);
    assert_eq!(cost(&basis).reason, Some("ownership_unprinted"));
    assert!(cost(&basis).difference.is_none());
}

#[test]
fn regional_comparisons_need_a_current_map_and_both_attributable_denominators() {
    let regional = |header: &str, first: &str| {
        let (mut profile, sources) = fixture_with_sold_header("2000", "", false, header, &[]);
        profile.regions.push("Site H".into());
        profile.shares.clear();
        profile.region_members = vec![fmine_registry::sources::RegionMemberRow {
            region: "Site H".into(),
            member: "Site A".into(),
            first: first.into(),
            last: None,
        }];
        assess(&profile, Lane::Synthetic, sources)
    };
    let sold = "Gold sold (000s ozs attributable share)";
    let mut report = regional(sold, "2030Q1");
    fmine_public::citation::validate_report(&report).unwrap();
    let mut missing = report.clone();
    missing.workbook_comparisons.rows.pop();
    assert!(
        fmine_public::citation::report_findings(&missing)
            .iter()
            .any(|v| v.kind == "workbook_population_mismatch")
    );
    let rows = &mut report.workbook_comparisons.rows;
    assert_eq!(rows.len(), 4);
    for row in rows.iter() {
        assert_eq!(row.state, WorkbookState::Equal, "{row:?}");
        assert_eq!(row.confirmed_share, None);
        assert_eq!(
            row.reconciliation[0].key.ownership_basis,
            OwnershipBasis::Unprinted
        );
        assert_eq!(
            row.mine_stats[0].key.ownership_basis,
            OwnershipBasis::Unprinted
        );
        assert_eq!(row.basis_citations[1].at, "aisc.xlsx:Q1 2030!A13");
        assert_eq!(row.basis_citations[2].at, "stats.xlsx:QTD!D4");
        assert_eq!(row.basis_citations[2].text, sold);
        assert_eq!(
            row.basis_citations.len(),
            if row.metric == "cos_usd_per_oz" { 4 } else { 3 }
        );
    }
    // An authentic label from the same file and quarter is insufficient if it denotes production.
    let note = &mut rows[0].basis_citations[2];
    note.at = "stats.xlsx:QTD!C4".into();
    note.text = "Gold produced (000s ozs attributable share)".into();
    assert!(
        fmine_public::citation::validate_report(&report)
            .unwrap_err()
            .what
            .contains("basis_citations[2]")
    );
    for unavailable in [
        regional(sold, "2030Q2"),
        regional("Gold sold (000s ozs)", "2030Q1"),
    ] {
        fmine_public::citation::validate_report(&unavailable).unwrap();
        for row in &unavailable.workbook_comparisons.rows {
            assert_eq!(row.reason, Some("ownership_unprinted"));
            assert!(row.basis_citations.is_empty());
        }
    }
}

#[test]
fn rate_basis_requires_the_gold_title_attributable_denominator_and_matching_label() {
    for remove_denominator in [false, true] {
        let (profile, mut sources) = fixture("2000", "75", false);
        let mut cells = synthetic::synthetic_aisc_cells();
        if remove_denominator {
            for (at, value) in &mut cells {
                if at == "A1" {
                    *value = MinimalCell::Text("Reconciliation of gold cost of sales to total cash costs and all-in sustaining costs".into());
                } else if at == "A13" {
                    *value = MinimalCell::Text("Ounces sold (000s ounces)".into());
                }
            }
        }
        let bytes = build_minimal_xlsx_styled(
            &[MinimalSheet {
                name: "Q1 2030".into(),
                hidden: false,
                cells,
            }],
            Some(&synthetic::synthetic_aisc_styles()),
        );
        sources[0] = source("aisc.xlsx", SourceKind::AiscReconciliation, &bytes);
        let report = assess(&profile, Lane::Synthetic, sources);
        for metric in ["tcc_usd_per_oz", "aisc_usd_per_oz"] {
            let row = report
                .workbook_comparisons
                .rows
                .iter()
                .find(|r| r.metric == metric)
                .unwrap();
            assert_eq!(row.reason, Some("ownership_unprinted"));
            assert!(row.confirmed_share.is_none());
            assert!(row.basis_citations.is_empty());
            assert!(row.difference.is_none());
        }
    }
    let (profile, sources) = fixture("2000", "50", false);
    let mismatch = assess(&profile, Lane::Synthetic, sources);
    for row in &mismatch.workbook_comparisons.rows {
        assert_eq!(row.state, WorkbookState::Unavailable);
    }
}

#[test]
fn registered_stale_share_requires_exact_current_issuer_ownership_note() {
    let ownership = "Synthetic now holds a 75% ownership interest in the Site H joint venture.";
    let wrong_share = "Synthetic now holds a 74% ownership interest in the Site H joint venture.";
    for (notes, confirmed) in [
        (&[ownership][..], true),
        (&[][..], false),
        (&[wrong_share][..], false),
        (&[ownership, wrong_share][..], false),
        (&[ownership, ownership][..], false),
        (
            &["Synthetic now holds a 75% economic interest in the Site H joint venture."][..],
            false,
        ),
        (
            &["Synthetic now holds a 75% ownership interest in the Site I joint venture."][..],
            false,
        ),
        (
            &["Another issuer now holds a 75% ownership interest in the Site H joint venture."][..],
            false,
        ),
    ] {
        let (mut profile, sources) = fixture_with_sold_header(
            "2000",
            "47.5",
            false,
            "Gold sold (000s ozs attributable share)",
            notes,
        );
        profile.shares.clear();
        profile
            .printed_share_corrections
            .push(PrintedShareCorrection {
                subject: "Site H".into(),
                printed: "47.5".into(),
                num: 3,
                den: 4,
                evidence: "synthetic ownership evidence".into(),
            });
        let report = assess(&profile, Lane::Synthetic, sources);
        fmine_public::citation::validate_report(&report).expect("source-bound comparisons");
        assert_eq!(report.workbook_comparisons.rows.len(), 4);
        for row in &report.workbook_comparisons.rows {
            assert_eq!(
                row.mine_stats[0].printed_basis,
                OwnershipBasis::Attributable {
                    num: 19,
                    den: 40,
                    source: ShareSource::Printed,
                }
            );
            if confirmed {
                assert_eq!(row.state, WorkbookState::Equal);
                assert_eq!(row.confirmed_share, Some(Rat::new(3, 4).unwrap()));
                let note = &row.basis_citations[2];
                assert_eq!(note.at, "aisc.xlsx:Q1 2030!A42");
                assert_eq!(note.text, ownership);
                assert_eq!(
                    note.sha256,
                    row.reconciliation[0].key.reporting_vintage.file_sha256
                );
            } else {
                assert_eq!(row.reason, Some("ownership_unprinted"), "{notes:?}");
                assert!(row.confirmed_share.is_none());
                assert!(row.basis_citations.is_empty());
                assert!(row.difference.is_none());
            }
        }
    }
}

#[test]
fn unregistered_shares_use_only_explicit_sold_and_cost_basis_evidence() {
    for (sold_header, cos_footnote) in [
        ("Gold sold (000s ozs attributable share)", true),
        ("Gold sold (000s ozs attributable share)", false),
        ("Gold sold (000s ozs 100% basis)", true),
    ] {
        let (mut profile, mut sources) =
            fixture_with_sold_header("2000", "75", false, sold_header, &[]);
        profile.shares.clear();
        if !cos_footnote {
            let mut cells = synthetic::synthetic_aisc_cells();
            for (at, value) in &mut cells {
                match at.as_str() {
                    "A1" => *value = MinimalCell::Text("Reconciliation of gold cost of sales to total cash costs and all-in sustaining costs".into()),
                    "A30" => *value = MinimalCell::Text("No cost basis is stated.".into()),
                    _ => {}
                }
            }
            let bytes = build_minimal_xlsx_styled(
                &[MinimalSheet {
                    name: "Q1 2030".into(),
                    hidden: false,
                    cells,
                }],
                Some(&synthetic::synthetic_aisc_styles()),
            );
            sources[0] = source("aisc.xlsx", SourceKind::AiscReconciliation, &bytes);
        }
        let report = assess(&profile, Lane::Synthetic, sources);
        let sold = report
            .workbook_comparisons
            .rows
            .iter()
            .find(|row| row.metric == "au_sold_attr_koz")
            .expect("sold comparison");
        let cost = cost(&report);
        for (row, admitted, citation_count) in [
            (sold, sold_header.contains("attributable share"), 3),
            (cost, cos_footnote, 4),
        ] {
            assert_eq!(
                row.reconciliation[0].key.ownership_basis,
                fmine_public::key::OwnershipBasis::Unprinted
            );
            if admitted {
                assert_eq!(row.state, WorkbookState::Equal);
                assert_eq!(row.confirmed_share, Some(Rat::new(3, 4).unwrap()));
                assert_eq!(row.basis_citations.len(), citation_count);
                assert_eq!(row.basis_citations[2].at, "stats.xlsx:QTD!A5");
                if citation_count == 4 {
                    assert_eq!(row.basis_citations[3].at, "aisc.xlsx:Q1 2030!A30");
                }
            } else {
                assert_eq!(row.reason, Some("ownership_unprinted"));
                assert!(row.basis_citations.is_empty());
                assert!(row.difference.is_none());
            }
        }
    }
}

#[test]
fn withholding_zero_and_dash_remain_missing_observations() {
    let (profile, sources) = fixture("0", "75", true);
    let report = assess(&profile, Lane::Synthetic, sources);
    let row = cost(&report);
    assert_eq!(row.state, WorkbookState::NotPublished);
    assert!(row.difference.is_none());
    assert!(
        matches!(&row.reconciliation[0].claim.value, fmine_public::key::PublicValue::Nil { token, .. } if token == "0")
    );
    assert!(
        matches!(&row.mine_stats[0].claim.value, fmine_public::key::PublicValue::Nil { token, .. } if token == "— ")
    );
}

#[cfg(unix)]
#[test]
fn workbook_comparisons_and_citation_checks_accept_colons_in_registered_names() {
    let (mut profile, mut sources) = fixture("2000", "75", false);
    for (source, file) in sources
        .iter_mut()
        .zip(["aisc:rates.xlsx", "stats:quarter.xlsx"])
    {
        source.file_name = file.into();
        source.workbook.artifact_path = file.into();
    }
    let registered = assess(&profile, Lane::Synthetic, sources.clone());
    assert!(
        registered
            .instances
            .iter()
            .flat_map(|i| &i.operands)
            .any(|o| {
                o.role == fmine_public::aisc::OperandRole::LabelCheck
                    && o.file == "stats:quarter.xlsx"
                    && o.sheet == "QTD"
                    && o.cell == "A5"
            })
    );
    fmine_public::citation::validate_report(&registered).expect("verified registered share label");
    fmine_cli::packet::packets_from_report(&registered)
        .expect("verified challenge packet citations");

    profile.shares.clear();
    let report = assess(&profile, Lane::Synthetic, sources);
    let row = cost(&report);
    assert_eq!(row.state, WorkbookState::Equal, "{:?}", row.reason);
    assert_eq!(row.confirmed_share, Some(Rat::new(3, 4).unwrap()));
    assert_eq!(row.basis_citations[2].at, "stats:quarter.xlsx:QTD!A5");
    assert_eq!(row.basis_citations[3].at, "aisc:rates.xlsx:Q1 2030!A30");
    fmine_public::citation::validate_report(&report).expect("verified workbook citations");

    let digest = &row.reconciliation[0].key.reporting_vintage.file_sha256;
    let audit = format!(
        r#"{{"sources":[{{"file":"aisc:rates.xlsx","sha256":"{digest}"}}],"cost":{{"v":2000,"at":"aisc:rates.xlsx:Q1 2030!K14","sha256":"{digest}"}}}}"#
    );
    assert!(fmine_public::citation::uncited(&audit).is_empty());
}

#[test]
fn source_order_preserves_projection_and_comparatives_do_not_fill_missing_originals() {
    let (profile, mut sources) = fixture("2000", "75", false);
    let baseline = assess(&profile, Lane::Synthetic, sources.clone());
    sources.reverse();
    let reversed = assess(&profile, Lane::Synthetic, sources.clone());
    assert_eq!(
        baseline.workbook_comparisons.to_json(),
        reversed.workbook_comparisons.to_json()
    );
    sources[0].quarter = "2031Q1".into();
    let comparative = assess(&profile, Lane::Synthetic, sources);
    assert_eq!(
        cost(&comparative).reason,
        Some("mine_stats_counterpart_missing")
    );
}

#[test]
fn contradictory_duplicate_claims_have_a_permutation_stable_refusal() {
    let (profile, sources) = fixture("2000", "75", false);
    let report = assess(&profile, Lane::Synthetic, sources.clone());
    let row = cost(&report);
    let mut duplicate = row.mine_stats[0].clone();
    // Deliberately malformed competing assertion at the same locator: never choose either value.
    duplicate.claim = fmine_public::key::public_claim(
        &sources[1].workbook,
        "QTD",
        "E5",
        duplicate.key.clone(),
        fmine_public::key::PublicValue::Number {
            stored: "2002".into(),
            displayed: Ok("2002".into()),
            under_status: None,
        },
    )
    .claim;
    let mut claims = vec![row.mine_stats[0].clone(), duplicate];
    let first = fmine_public::consistency::workbooks::compare(
        &profile,
        &sources,
        &row.reconciliation,
        &claims,
    );
    claims.reverse();
    let second = fmine_public::consistency::workbooks::compare(
        &profile,
        &sources,
        &row.reconciliation,
        &claims,
    );
    assert_eq!(first.to_json(), second.to_json());
    assert_eq!(first.rows[0].reason, Some("ambiguous_mine_stats"));
    assert!(first.rows[0].difference.is_none());
}

#[test]
fn assurance_json_and_markdown_include_the_separate_workbook_projection() {
    let envelope = fmine_cli::execute_command(
        &fmine_cli::CliCommand::AssureSynthetic,
        std::path::Path::new("."),
    );
    assert_eq!(envelope.exit_code, 0, "{:?}", envelope.refusal);
    assert!(
        envelope
            .payload_json
            .contains("fmine.workbook-comparisons.v1")
    );
    let markdown = envelope.rendered_markdown.expect("human report");
    assert!(markdown.contains("Same-release workbook comparisons"));
    assert!(markdown.contains("Reconciliation minus Mine Stats"));
    assert!(markdown.contains("mine\\_stats\\_counterpart\\_missing"));
}

#[test]
fn assurance_refuses_corrupted_workbook_claims_differences_and_basis_citations() {
    let mut report = run("2000");
    let rows = &mut report.workbook_comparisons.rows;
    let index = |metric| {
        rows.iter()
            .position(|row| row.metric == metric)
            .expect("known comparison")
    };
    let sold = index("au_sold_attr_koz");
    let cos = index("cos_usd_per_oz");
    let aisc = index("aisc_usd_per_oz");
    let tcc = index("tcc_usd_per_oz");
    rows[sold].mine_stats[0].locator = "stats.xlsx:QTD!C5".into();
    rows[cos].difference.as_mut().expect("equal rates").point = Rat::from_integer(1);
    rows[aisc].basis_citations[0].text = "Edited after extraction".into();
    rows[tcc].confirmed_share = Some(Rat::new(4, 5).unwrap());
    let refusal =
        fmine_public::citation::validate_report(&report).expect_err("corrupted comparisons");
    assert_eq!(refusal.code, "FMINE-REF-208");
    for (index, field) in [
        (sold, "mine_stats[0]"),
        (cos, "difference"),
        (aisc, "basis_citations[0]"),
        (tcc, "confirmed_share"),
    ] {
        assert!(
            refusal
                .what
                .contains(&format!("$.workbook_comparisons.rows[{index}].{field}")),
            "missing {field}: {}",
            refusal.what
        );
    }
}
