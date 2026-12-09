//! Cumulative periods reuse the independent quarterly fixture's accounting amounts, multiplied by the
//! number of quarters. Thus the exact 1200 -> 1500 AISC and 1000 -> 1250 TCC answers remain unchanged.

use super::*;
use std::collections::BTreeMap;
use std::fmt::Write as _;

fn period(year: u16, quarter: u8) -> Period {
    Period {
        year,
        kind: match quarter {
            2 => PeriodKind::H1,
            3 => PeriodKind::NineMonths,
            4 => PeriodKind::FullYear,
            _ => panic!("cumulative fixture quarter"),
        },
    }
}

fn period_sheet(year: u16, quarter: u8) -> String {
    match quarter {
        2 | 3 => format!("YTD Q{quarter} {year}"),
        4 => format!("YTD Dec 31 {year}"),
        _ => panic!("cumulative fixture quarter"),
    }
}

fn add_cumulative_stats(sheets: &mut Vec<MinimalSheet>, year: u16, quarter: u8) {
    let end = ["March 31", "June 30", "September 30", "December 31"][usize::from(quarter - 1)];
    for sheet in sheets.iter_mut() {
        for (at, value) in &mut sheet.cells {
            if at == "A3" {
                *value = text(&format!("For the three months ended {end},"));
            }
        }
    }
    if year == 2031 {
        replace(sheets, "QTD", "D7", number(60));
        replace(sheets, "Minestats1", "G9", number(60));
        replace(sheets, "Minestats1", "I2", text("Basis Site (50%)"));
    }
    if quarter == 1 {
        return;
    }
    let months = ["", "", "six", "nine", "twelve"][usize::from(quarter)];
    let heading = format!("For the {months} months ended {end},");
    let mut summary = sheets.iter().find(|s| s.name == "QTD").unwrap().clone();
    summary.name = "YTD".into();
    for (at, value) in &mut summary.cells {
        let (row, column) = fmine_io::xlsx::parse_a1_ref(at).unwrap();
        if at == "A3" {
            *value = text(&heading);
        } else if at == "D4" {
            *value = text("Gold sold (000s oz attributable share)");
        } else if row >= 5
            && (2..=4).contains(&column)
            && let MinimalCell::Number(value) = value
        {
            *value *= f64::from(quarter);
        }
    }
    sheets.push(summary);
    let site = sheets.iter_mut().find(|s| s.name == "Minestats1").unwrap();
    let mut cumulative = site.cells.clone();
    cumulative.retain(|(at, _)| at != "A1");
    for (at, value) in &mut cumulative {
        let (row, column) = fmine_io::xlsx::parse_a1_ref(at).unwrap();
        if at == "A3" {
            *value = text(&heading);
        } else if column >= 2
            && [4, 8, 9].contains(&row)
            && let MinimalCell::Number(value) = value
        {
            *value *= f64::from(quarter);
        }
        *at = format!("{}{}", col_index_to_letters(column), row + 13);
    }
    site.cells.extend(cumulative);
}

fn fixture(
    last_quarter: u8,
    mut edit: impl FnMut(&str, &mut Vec<MinimalSheet>),
) -> (IssuerProfile, Vec<LoadedSource>, BTreeMap<String, Vec<u8>>) {
    let styles = MinimalStyles {
        num_fmts: vec![(164, "0;(0);\"—\"".into())],
        xfs: vec![0, 2, 9, 164],
    };
    let mut files = BTreeMap::new();
    let (profile, mut sources) = aggregate_fixture(|file, sheets| {
        let year = file[..4].parse::<u16>().unwrap();
        if file.ends_with("aisc.xlsx") {
            sheets[0].name = format!("Q{last_quarter} {year}");
            let mut cumulative = sheets[0].clone();
            cumulative.name = period_sheet(year, last_quarter);
            for (at, value) in &mut cumulative.cells {
                let (row, column) = fmine_io::xlsx::parse_a1_ref(at).unwrap();
                if (4..=9).contains(&row)
                    && column >= 2
                    && let MinimalCell::Number(value) = value
                {
                    *value *= f64::from(last_quarter);
                }
            }
            sheets.push(cumulative);
        } else {
            add_cumulative_stats(sheets, year, last_quarter);
        }
        edit(file, sheets);
        files.insert(
            file.to_string(),
            build_minimal_xlsx_styled(sheets, Some(&styles)),
        );
    });
    for source in &mut sources {
        source.quarter = format!("{}Q{last_quarter}", &source.file_name[..4]);
    }
    for year in [2030, 2031] {
        for quarter in 1..last_quarter {
            let file = format!("{year}_q{quarter}_stats.xlsx");
            let mut sheets = stats(year);
            add_cumulative_stats(&mut sheets, year, quarter);
            edit(&file, &mut sheets);
            let bytes = build_minimal_xlsx_styled(&sheets, Some(&styles));
            let workbook = Workbook::from_bytes(&file, &bytes).unwrap();
            sources.push(LoadedSource {
                file_name: file.clone(),
                kind: SourceKind::MineStats,
                quarter: format!("{year}Q{quarter}"),
                url: "synthetic".into(),
                url_basis: "synthetic".into(),
                bytes: bytes.len() as u64,
                census: workbook.cell_census(),
                workbook,
            });
            files.insert(file, bytes);
        }
    }
    (profile, sources, files)
}

fn selected(
    profile: &IssuerProfile,
    report: &PublicAssuranceReport,
    quarter: u8,
    metric: WaterfallMetric,
) -> WaterfallReport {
    pair_sites_between_for_metric(
        profile,
        &report.sources,
        &report.mine_stats,
        &report.public_claims,
        &report.instances,
        &report.mine_ledger,
        (period(2030, quarter), period(2031, quarter)),
        metric,
    )
    .unwrap()
}

#[test]
fn cumulative_originals_keep_lmdi_signed_fallback_gaps_and_source_perimeters() {
    for quarter in 2..=4 {
        let (profile, sources, _) = fixture(quarter, |_, _| {});
        let report = assess(&profile, Lane::Synthetic, sources.clone());
        let automatic = (report.waterfall.to_json(), report.waterfall.digest());
        assert!(report.waterfall.pairs.iter().all(|pair| {
            matches!(pair.from.kind, PeriodKind::Quarter(_))
                && matches!(pair.to.kind, PeriodKind::Quarter(_))
        }));
        for metric in [WaterfallMetric::Aisc, WaterfallMetric::TotalCashCost] {
            let picked = selected(&profile, &report, quarter, metric);
            let expected = if metric == WaterfallMetric::Aisc {
                300
            } else {
                250
            };
            assert_eq!(site(&picked, "Lmdi Site").kind(), "lmdi");
            for subject in ["Lmdi Site", "Heap Site", "Region A", "Total Gold"] {
                let pair = site(&picked, subject);
                let bridge = bridge(&picked, subject);
                assert_eq!(bridge.gap().total_delta, Rat::from_integer(expected));
                assert_eq!(bridge.gap().printed_rate_gap, Rat::from_integer(0));
                assert!(
                    (bridge
                        .bars()
                        .iter()
                        .map(|b| b.point.as_qty().value())
                        .sum::<f64>()
                        - expected as f64)
                        .abs()
                        < 1e-8
                );
                assert!(bridge.bars().iter().all(|bar| {
                    bar.enclosure[0].value() <= bar.point.as_qty().value()
                        && bar.point.as_qty().value() <= bar.enclosure[1].value()
                }));
                assert!(pair.inputs.iter().all(|input| {
                    input.key.valid_period == period(input.key.valid_period.year, quarter)
                        && input.key.reporting_vintage.release
                            == format!("{}Q{quarter}", input.key.valid_period.year)
                }));
                let share = if subject == "Heap Site" { "A6" } else { "A5" };
                assert!(
                    pair.context
                        .iter()
                        .any(|(at, _)| { at == &format!("2030_q1_stats.xlsx:QTD!{share}") })
                );
            }
            let heap = bridge(&picked, "Heap Site");
            assert_eq!(site(&picked, "Heap Site").kind(), "additive_fallback");
            if metric == WaterfallMetric::Aisc {
                assert_eq!(heap.gap().printed_rate_gap_0, Rat::from_integer(1));
                for (id, answer) in [
                    (
                        "line:total_cash_costs_aggregate",
                        Rat::new(1375, 3).unwrap(),
                    ),
                    ("line:minesite sustaining#0", Rat::new(275, 3).unwrap()),
                    ("volume", Rat::from_integer(-250)),
                ] {
                    assert_eq!(
                        heap.bars().iter().find(|bar| bar.id == id).unwrap().point,
                        BarPoint::Exact(answer)
                    );
                }
            } else {
                assert!(heap.bars().iter().any(|bar| {
                    bar.id.starts_with("line:") && bar.point.as_qty().value() < 0.0
                }));
            }
            let company = site(&picked, "Total Gold");
            assert_eq!(company.aggregate_perimeters.len(), 2);
            assert!(
                company
                    .aggregate_perimeters
                    .iter()
                    .all(|p| p.members.len() == 4)
            );
            assert!(
                company
                    .context
                    .iter()
                    .any(|(at, _)| at == "2030_stats.xlsx:YTD!A5")
            );
            let mut reversed = sources.clone();
            reversed.reverse();
            let reordered = assess(&profile, Lane::Synthetic, reversed);
            assert_eq!(
                picked.to_json(),
                selected(&profile, &reordered, quarter, metric).to_json()
            );
            assert_eq!(
                picked.digest(),
                selected(&profile, &reordered, quarter, metric).digest()
            );
        }
        assert_eq!(
            automatic,
            (report.waterfall.to_json(), report.waterfall.digest())
        );
    }
}

#[test]
fn cumulative_production_moves_balance_and_sales_timing_with_exact_rate_closure() {
    let (profile, sources, _) = fixture(4, |file, sheets| {
        if !file.starts_with("2031") || !file.ends_with("stats.xlsx") {
            return;
        }
        for sheet in sheets {
            for (at, value) in &mut sheet.cells {
                let (row, column) = fmine_io::xlsx::parse_a1_ref(at).unwrap();
                let production = if sheet.name == "Minestats1" {
                    column == 3 && [8, 21].contains(&row)
                } else {
                    row == 5 && [2, 3].contains(&column)
                };
                if production && let MinimalCell::Number(value) = value {
                    *value *= 1.2;
                }
            }
        }
    });
    let report = assess(&profile, Lane::Synthetic, sources);
    let picked = selected(&profile, &report, 4, WaterfallMetric::Aisc);
    let bridge = bridge(&picked, "Lmdi Site");
    let effect = 300.0 / (1500.0_f64.ln() - 1200.0_f64.ln()) * 1.2_f64.ln();
    for (id, expected) in [("balance", -effect), ("sales_timing", effect)] {
        let bar = bridge.bars().iter().find(|bar| bar.id == id).unwrap();
        assert!((bar.point.as_qty().value() - expected).abs() < 1e-8);
        assert!(
            bar.inputs
                .iter()
                .any(|at| at == "2031_stats.xlsx:Minestats1!C21")
        );
    }
    assert_eq!(bridge.gap().total_delta, Rat::from_integer(300));
    let (baseline_profile, baseline_sources, _) = fixture(4, |_, _| {});
    let baseline = assess(&baseline_profile, Lane::Synthetic, baseline_sources);
    assert_ne!(
        picked.digest(),
        selected(&baseline_profile, &baseline, 4, WaterfallMetric::Aisc).digest()
    );
}

#[test]
fn cumulative_selection_refuses_missing_originals_wrong_periods_and_within_year_basis_changes() {
    let mut comparative = None;
    let (profile, mut sources, _) = fixture(4, |file, sheets| {
        if file == "2030_aisc.xlsx" {
            comparative = Some(sheets[1].clone());
        } else if file == "2031_aisc.xlsx" {
            sheets.push(comparative.clone().unwrap());
        }
    });
    let complete = assess(&profile, Lane::Synthetic, sources.clone());
    assert_eq!(
        site(
            &selected(&profile, &complete, 4, WaterfallMetric::Aisc),
            "Lmdi Site"
        )
        .kind(),
        "lmdi"
    );
    let mut missing_share_sources = sources.clone();
    missing_share_sources.retain(|source| source.file_name != "2030_q1_stats.xlsx");
    let missing_share = assess(&profile, Lane::Synthetic, missing_share_sources);
    assert!(
        site(
            &selected(&profile, &missing_share, 4, WaterfallMetric::Aisc),
            "Lmdi Site"
        )
        .outcome
        .as_ref()
        .unwrap_err()
        .what
        .contains("cumulative ownership requires one original")
    );

    let mut partial_profile = profile.clone();
    partial_profile
        .subtotal_members
        .push(fmine_public::sources::SubtotalMemberRow {
            subtotal: "Lmdi Site".into(),
            member: "Heap Site".into(),
            period_from: "2030Q2".into(),
            period_to: None,
            evidence: "synthetic partial-period membership control".into(),
        });
    let partial = assess(&partial_profile, Lane::Synthetic, sources.clone());
    assert!(
        site(
            &selected(&partial_profile, &partial, 4, WaterfallMetric::Aisc),
            "Total Gold"
        )
        .outcome
        .as_ref()
        .unwrap_err()
        .what
        .contains("membership changes within")
    );

    sources.retain(|source| source.file_name != "2030_aisc.xlsx");
    let missing = assess(&profile, Lane::Synthetic, sources);
    assert!(
        site(
            &selected(&profile, &missing, 4, WaterfallMetric::Aisc),
            "Lmdi Site"
        )
        .outcome
        .as_ref()
        .unwrap_err()
        .what
        .contains("first_published_aisc_missing")
    );

    let mut tampered = complete;
    tampered
        .public_claims
        .cells
        .get_mut("2030_aisc.xlsx:YTD Dec 31 2030!B8")
        .unwrap()
        .key
        .valid_period = super::quarter("2030Q4");
    assert!(
        site(
            &selected(&profile, &tampered, 4, WaterfallMetric::Aisc),
            "Lmdi Site"
        )
        .outcome
        .as_ref()
        .unwrap_err()
        .what
        .contains("source_binding_mismatch")
    );

    for mutation in 0..3 {
        let (profile, sources, _) = fixture(4, |file, sheets| {
            if mutation == 0 && file == "2030_q1_stats.xlsx" {
                replace(sheets, "QTD", "A5", text("Lmdi Site (60%)"));
            } else if mutation == 1 && file == "2030_aisc.xlsx" {
                replace(sheets, &period_sheet(2030, 4), "B8", number(250));
            } else if mutation == 2 && file == "2030_stats.xlsx" {
                sheets
                    .iter_mut()
                    .find(|s| s.name == "Minestats1")
                    .unwrap()
                    .cells
                    .retain(|(at, _)| fmine_io::xlsx::parse_a1_ref(at).unwrap().0 < 15);
            }
        });
        let report = assess(&profile, Lane::Synthetic, sources);
        let picked = selected(&profile, &report, 4, WaterfallMetric::Aisc);
        let refusal = site(&picked, "Lmdi Site").outcome.as_ref().unwrap_err();
        match mutation {
            0 => assert_eq!(refusal.code, "FMINE-REF-105"),
            1 => assert!(refusal.what.contains("operand_state_iii"), "{refusal}"),
            _ => assert!(
                refusal.what.contains("same_release_site_sheet_missing"),
                "{refusal}"
            ),
        }
    }
}

#[test]
fn cumulative_waterfall_command_reads_registered_periods_and_authenticates_earlier_ownership_sources()
 {
    let (profile, sources, files) = fixture(4, |_, _| {});
    let root = std::env::temp_dir().join(format!(
        "fmine-cumulative-waterfall-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("corpus")).unwrap();
    std::fs::create_dir_all(root.join("registries/sources")).unwrap();
    for (file, bytes) in &files {
        std::fs::write(root.join("corpus").join(file), bytes).unwrap();
    }
    let mut registry = String::from(
        "schema = \"fmine.sources.v1\"\nissuer = \"synthetic\"\ncorpus_dir = \"corpus\"\nretrieved_utc = \"synthetic\"\nurl_prefix = \"https://example.invalid/\"\n",
    );
    for source in &sources {
        writeln!(registry, "\n[[source]]\nfile = \"{}\"\nkind = \"{}\"\nquarter = \"{}\"\npath = \"{}\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"",
            source.file_name, source.kind.as_str(), source.quarter, source.file_name, source.bytes, fmine_core::Digest32(source.workbook.sha256).to_hex()).unwrap();
    }
    for subject in &profile.subjects {
        writeln!(registry, "\n[[subject]]\nname = \"{subject}\"").unwrap();
        if profile.regions.contains(subject) {
            writeln!(registry, "kind = \"region\"").unwrap();
        }
    }
    for member in &profile.region_members {
        writeln!(
            registry,
            "\n[[region_member]]\nregion = \"{}\"\nmember = \"{}\"\nfirst = \"{}\"",
            member.region, member.member, member.first
        )
        .unwrap();
    }
    for share in &profile.shares {
        writeln!(
            registry,
            "\n[[share]]\nsubject = \"{}\"\nnum = {}\nden = {}\nevidence = \"{}\"",
            share.subject, share.num, share.den, share.evidence
        )
        .unwrap();
    }
    writeln!(registry, "\n[[source]]\nfile = \"unselected.xlsx\"\nkind = \"mine_stats\"\nquarter = \"2035Q1\"\npath = \"unselected.xlsx\"\nurl_basis = \"W1 table\"\nbytes = 1\nsha256 = \"{}\"", fmine_core::hash::sha256(b"x").to_hex()).unwrap();
    std::fs::write(root.join("registries/sources/synthetic.toml"), registry).unwrap();
    for metric in ["aisc", "tcc"] {
        let args = [
            "metrics",
            "waterfall",
            "--issuer",
            "synthetic",
            "--from",
            "2030FY",
            "--to",
            "2031FY",
            "--site",
            "Lmdi Site",
            "--metric",
            metric,
        ]
        .map(str::to_string);
        let (envelope, _) = fmine_cli::invoke(&args, &root);
        assert_eq!(envelope.exit_code, 0, "{}", envelope.to_json());
        assert!(
            envelope.payload_json.contains("\"kind\":\"lmdi\""),
            "{}",
            envelope.to_json()
        );
        assert!(envelope.payload_json.contains("YTD Dec 31 2030!B8") || metric == "tcc");
        assert!(envelope.payload_json.contains("2030_q1_stats.xlsx:QTD!A5"));
        assert!(
            envelope
                .rendered_markdown
                .as_ref()
                .unwrap()
                .starts_with("# Period ")
        );
        assert_eq!(
            envelope.to_json(),
            fmine_cli::invoke(&args, &root).0.to_json()
        );
    }
    std::fs::write(
        root.join("corpus/2030_q1_stats.xlsx"),
        b"changed ownership evidence",
    )
    .unwrap();
    let args = [
        "metrics",
        "waterfall",
        "--issuer",
        "synthetic",
        "--from",
        "2030FY",
        "--to",
        "2031FY",
    ]
    .map(str::to_string);
    let (refused, _) = fmine_cli::invoke(&args, &root);
    assert_eq!(refused.exit_code, 8, "{}", refused.to_json());
    assert_eq!(refused.refusal.unwrap().code, "FMINE-REF-505");
}
