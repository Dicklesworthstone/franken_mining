use super::*;
use fmine_calib::record::{Contact, Label};
use fmine_io::xlsx::{MinimalCell, MinimalSheet, Workbook, build_minimal_xlsx};
use fmine_public::key::{PublicValue, StatusKind, SubjectStatus};
use fmine_public::sources::RegisteredSource;
use fmine_registry::transcriptions::Locator;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn guidance_loader_distinguishes_unusable_optional_registry_from_absence() {
    let root = std::env::temp_dir().join(format!(
        "fmine-guidance-registry-path-{}",
        std::process::id()
    ));
    let profile = fmine_public::synthetic::synthetic_profile();
    let path = transcriptions_path(&root, &profile.issuer);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    assert!(Guidance::load(&root, &profile).unwrap().registry.is_none());

    std::fs::create_dir(&path).unwrap();
    let Err(error) = Guidance::load(&root, &profile) else {
        panic!("an unusable registry cannot remove the guidance comparator");
    };
    assert_eq!(error.code, "FMINE-REF-107");
    assert!(
        error
            .what
            .contains("registries/transcriptions/synthetic.toml")
    );
    let _ = std::fs::remove_dir_all(&root);
}

fn target(production: bool) -> Target {
    Target {
        id: if production {
            "production"
        } else {
            "unit_cost"
        }
        .into(),
        quantity: "invented public quantity".into(),
        scored_quantity: "invented frozen target".into(),
        field: if production {
            "au_prod_100_koz"
        } else {
            "aisc_usd_per_oz"
        }
        .into(),
        outcome: if production {
            Outcome::FyMinus9m
        } else {
            Outcome::Q4Qtd
        },
    }
}

fn observation(
    release: &str,
    period: Period,
    target: &Target,
    token: &str,
    disposed: bool,
) -> Observation {
    observation_on_sheet(release, period, target, token, disposed, None)
}

fn observation_on_sheet(
    release: &str,
    period: Period,
    target: &Target,
    token: &str,
    disposed: bool,
    sheet_override: Option<&str>,
) -> Observation {
    let (sheet, months, date) = match period.kind {
        PeriodKind::Quarter(1) => ("QTD", "three", "March 31"),
        PeriodKind::Quarter(2) => ("QTD", "three", "June 30"),
        PeriodKind::Quarter(3) => ("QTD", "three", "September 30"),
        PeriodKind::Quarter(_) => ("QTD", "three", "December 31"),
        PeriodKind::NineMonths => ("YTD", "nine", "September 30"),
        PeriodKind::FullYear => ("YTD", "twelve", "December 31"),
        PeriodKind::H1 => ("YTD", "six", "June 30"),
    };
    let sheet = sheet_override.unwrap_or(sheet);
    let file = format!("invented-{release}-{}-{}.xlsx", period.code(), target.id);
    let bytes = build_minimal_xlsx(&[MinimalSheet {
        name: sheet.into(),
        hidden: false,
        cells: vec![
            (
                "A3".into(),
                MinimalCell::Text(format!("For the {months} months ended {date},")),
            ),
            ("B3".into(), MinimalCell::Number(f64::from(period.year))),
            (
                "B4".into(),
                MinimalCell::Text(
                    match target.field.as_str() {
                        "au_prod_100_koz" => "Gold produced (000s oz 100%)",
                        "cu_prod_100_kt" => "Copper produced (kt 100%)",
                        "c1_usd_per_lb" => "C1 cash costs ($/lb)",
                        "aisc_usd_per_lb" => "All-in sustaining costs ($/lb)",
                        "tcc_usd_per_oz" => "Total cash costs ($/oz)",
                        _ => "All-in sustaining costs ($/oz)",
                    }
                    .into(),
                ),
            ),
            ("A5".into(), MinimalCell::Text("Site A (100%)".into())),
            (
                "B5".into(),
                token
                    .parse::<f64>()
                    .map_or_else(|_| MinimalCell::Text(token.into()), MinimalCell::Number),
            ),
        ],
    }]);
    let workbook = Workbook::from_bytes(&file, &bytes).expect("synthetic workbook");
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.sources.clear();
    if disposed {
        profile.subject_statuses.push(SubjectStatus {
            subject: "Site A".into(),
            kind: StatusKind::Disposed,
            first: (2029, 1),
            last: None,
            evidence: "synthetic disposal".into(),
        });
    }
    let raw = read_mine_stats(&workbook, release, None)
        .expect("read invented cells")
        .values
        .into_iter()
        .next()
        .expect("one observation");
    let keyed = key::from_mine_stats(&profile, &workbook, release, &raw).map_err(|e| e.to_string());
    assert!(keyed.is_ok(), "{keyed:?}");
    Observation {
        release: Quarter::parse(release).unwrap(),
        canonical_subject: canonical_raw_subject(&profile, &raw),
        raw,
        keyed,
        printed: Rat::from_decimal_str(token).map_err(|e| e.to_string()),
        file,
        hash: sha256(&bytes).to_hex(),
    }
}

fn inventory(observations: Vec<Observation>) -> Inventory {
    Inventory {
        releases: observations
            .iter()
            .map(|o| {
                (
                    o.release,
                    Release {
                        benchmark_reason: None,
                        outcome_reason: None,
                        unreadable: None,
                    },
                )
            })
            .collect(),
        observations,
        evidence: Evidence::default(),
    }
}

fn copper_target(field: &str) -> Target {
    let mut value = target(field == "cu_prod_100_kt");
    value.id = field.into();
    value.field = field.into();
    value
}

fn capex_target(field: &str) -> Target {
    let mut target = copper_target(field);
    target.outcome = Outcome::QuarterQtd;
    target
}

fn capital_observation(
    release: &str,
    period: Period,
    target: &Target,
    token: &str,
    ownership: &str,
    status: Option<StatusKind>,
) -> Observation {
    let months = match period.kind {
        PeriodKind::Quarter(_) => "three",
        PeriodKind::H1 => "six",
        PeriodKind::NineMonths => "nine",
        PeriodKind::FullYear => "twelve",
    };
    let label = match target.field.as_str() {
        "capex_usd_m" => "Total capital expenditures ($ millions)",
        "capex_sustaining_usd_m" => "Minesite sustaining",
        "capex_projects_usd_m" => "Projects",
        _ => panic!("capital fixture requires an explicit capital target"),
    };
    let site = if ownership.is_empty() {
        "Site A".to_string()
    } else {
        format!("Site A ({ownership})")
    };
    let file = format!("invented-{release}-{}-{}.xlsx", period.code(), target.id);
    let bytes = build_minimal_xlsx(&[MinimalSheet {
        name: "Minestats1".into(),
        hidden: false,
        cells: vec![
            ("B2".into(), MinimalCell::Text(site)),
            (
                "A3".into(),
                MinimalCell::Text(format!("For the {months} months ended")),
            ),
            ("B3".into(), MinimalCell::Number(f64::from(period.year))),
            (
                "A4".into(),
                MinimalCell::Text("Capital expenditures ($ millions)".into()),
            ),
            ("A5".into(), MinimalCell::Text(label.into())),
            (
                "B5".into(),
                token
                    .parse::<f64>()
                    .map_or_else(|_| MinimalCell::Text(token.into()), MinimalCell::Number),
            ),
        ],
    }]);
    let workbook = Workbook::from_bytes(&file, &bytes).unwrap();
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.sources.clear();
    profile.subject_statuses.clear();
    profile
        .printed_share_corrections
        .push(fmine_registry::sources::PrintedShareCorrection {
            subject: "Site A".into(),
            printed: "50".into(),
            num: 3,
            den: 4,
            evidence: "DESIGN: invented correction from 50% to 75%".into(),
        });
    if let Some(kind) = status {
        profile.subject_statuses.push(SubjectStatus {
            subject: "Site A".into(),
            kind,
            first: (2029, 1),
            last: None,
            evidence: "DESIGN: invented capital status".into(),
        });
    }
    let raw = read_mine_stats(&workbook, release, None)
        .unwrap()
        .values
        .into_iter()
        .next()
        .unwrap();
    let keyed = key::from_mine_stats(&profile, &workbook, release, &raw).map_err(|e| e.to_string());
    assert!(keyed.is_ok(), "{keyed:?}");
    Observation {
        release: Quarter::parse(release).unwrap(),
        canonical_subject: canonical_raw_subject(&profile, &raw),
        raw,
        keyed,
        printed: Rat::from_decimal_str(token).map_err(|e| e.to_string()),
        file,
        hash: sha256(&bytes).to_hex(),
    }
}

#[test]
fn capex_alias_competitor_is_counted_even_when_its_source_claim_is_refused() {
    let file = "invented-ambiguous-capex.xlsx";
    let release = "2030Q4";
    let bytes = build_minimal_xlsx(&[MinimalSheet {
        name: "Minestats1".into(),
        hidden: false,
        cells: vec![
            ("B2".into(), MinimalCell::Text("Site A (50%)".into())),
            ("C2".into(), MinimalCell::Text("Capex Alias (0%)".into())),
            (
                "A3".into(),
                MinimalCell::Text("For the three months ended".into()),
            ),
            ("B3".into(), MinimalCell::Number(2030.0)),
            ("C3".into(), MinimalCell::Number(2030.0)),
            (
                "A5".into(),
                MinimalCell::Text("Total capital expenditures ($ millions)".into()),
            ),
            ("B5".into(), MinimalCell::Number(12.0)),
            ("C5".into(), MinimalCell::Number(999.0)),
        ],
    }]);
    let workbook = Workbook::from_bytes(file, &bytes).unwrap();
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.sources.clear();
    profile.shares.push(fmine_public::sources::RegisteredShare {
        subject: "Site A".into(),
        label: "Capex Alias".into(),
        num: 1,
        den: 2,
        evidence: "DESIGN: invented alternate subject spelling".into(),
    });
    let read = read_mine_stats(&workbook, release, None).unwrap();
    assert!(read.refusals.is_empty());
    assert_eq!(read.values.len(), 2);
    let mut observations = read
        .values
        .into_iter()
        .map(|raw| {
            let display = workbook
                .sheet(&raw.sheet)
                .unwrap()
                .cells_by_coord
                .values()
                .find(|cell| cell.cell_ref == raw.cell)
                .unwrap()
                .displayed()
                .unwrap()
                .unwrap();
            Observation {
                release: Quarter::parse(release).unwrap(),
                canonical_subject: canonical_raw_subject(&profile, &raw),
                keyed: key::from_mine_stats(&profile, &workbook, release, &raw)
                    .map_err(|e| e.to_string()),
                printed: Rat::from_decimal_str(&display.text()).map_err(|e| e.to_string()),
                raw,
                file: file.into(),
                hash: sha256(&bytes).to_hex(),
            }
        })
        .collect::<Vec<_>>();
    let bad_index = observations
        .iter()
        .position(|o| o.raw.cell == "C5")
        .unwrap();
    let competitor = observations.remove(bad_index);
    assert!(
        competitor.keyed.is_err(),
        "zero printed ownership cannot form a Claim"
    );
    assert_eq!(competitor.canonical_subject, "Site A");
    assert_eq!(competitor.raw.site, "Capex Alias");
    assert_eq!(competitor.raw.site_raw, "Capex Alias (0%)");
    let bad_locator = competitor.locator();
    let target = capex_target("capex_usd_m");
    let quarter = Quarter { year: 2030, q: 4 };
    let mut sources = inventory(observations);
    let valid = infer_outcome(&mut sources, "Site A", &target, quarter).unwrap();
    assert_eq!(number(&valid.value), Some(Rat::from_integer(12)));
    sources.observations.push(competitor);
    let ambiguous = infer_outcome(&mut sources, "Site A", &target, quarter).unwrap();
    assert!(matches!(
        ambiguous.value,
        Availability::Unavailable(ref why) if why == "ambiguous original source cells"
    ));
    assert_eq!(ambiguous.locators.len(), 2);
    let evidence = &sources.evidence.cells[&bad_locator];
    assert!(evidence.contains("\"claim_id\":null"));
    assert!(!evidence.contains("\"unusable\":null"));
}

#[test]
fn capex_outcomes_keep_scopes_original_quarters_and_signed_source_values() {
    let quarter = Quarter { year: 2030, q: 4 };
    let period = Period {
        year: 2030,
        kind: PeriodKind::Quarter(4),
    };
    for field in [
        "capex_usd_m",
        "capex_sustaining_usd_m",
        "capex_projects_usd_m",
    ] {
        let target = capex_target(field);
        let other = capex_target(if field == "capex_usd_m" {
            "capex_sustaining_usd_m"
        } else {
            "capex_usd_m"
        });
        let mut sources = inventory(vec![
            capital_observation("2030Q4", period, &target, "-1.25", "50%", None),
            capital_observation("2030Q4", period, &other, "888", "50%", None),
            capital_observation(
                "2030Q4",
                Period {
                    year: 2030,
                    kind: PeriodKind::FullYear,
                },
                &target,
                "777",
                "50%",
                None,
            ),
            capital_observation("2031Q4", period, &target, "999", "50%", None),
        ]);
        let outcome = infer_outcome(&mut sources, "Site A", &target, quarter).unwrap();
        assert_eq!(number(&outcome.value), Some(Rat::new(-5, 4).unwrap()));
        assert_eq!(outcome.locators.len(), 1);
        sources.observations.remove(0);
        assert!(matches!(
            infer_outcome(&mut sources, "Site A", &target, quarter)
                .unwrap()
                .value,
            Availability::Unavailable(_)
        ));
        for (token, ownership, status, available) in [
            ("0", "50%", None, true),
            ("0", "50%", Some(StatusKind::Disposed), false),
            ("5", "50%", Some(StatusKind::Withheld), false),
            ("5", "", None, false),
            ("—", "50%", None, false),
        ] {
            let mut sources = inventory(vec![capital_observation(
                "2030Q4", period, &target, token, ownership, status,
            )]);
            let outcome = infer_outcome(&mut sources, "Site A", &target, quarter).unwrap();
            assert_eq!(number(&outcome.value).is_some(), available);
            if available {
                assert_eq!(number(&outcome.value), Some(Rat::from_integer(0)));
            }
        }
    }
}

#[test]
fn capex_persistence_orders_signed_bounds_and_refuses_gaps_and_ownership_drift() {
    let target = capex_target("capex_sustaining_usd_m");
    let mut rules =
        record::parse_rules(include_str!("../../../forecasts/fy2026/rules.toml")).unwrap();
    rules.sites = vec![record::RulesSite {
        name: "Site A".into(),
        status: SiteStatus::Live,
        locator: "synthetic:Minestats1!B5".into(),
        reason: None,
    }];
    let rule = BaselineRule {
        id: "run_rate_persistence".into(),
        target: target.id.clone(),
        kind: BaselineKind::Persistence {
            pool_from: Quarter { year: 2030, q: 1 },
            pool_through: Quarter { year: 2030, q: 3 },
            point: Quarter { year: 2031, q: 3 },
        },
        rule: "positive adjacent ratios with unchanged capital ownership".into(),
        source: "invented original capital releases".into(),
        line: 1,
    };
    let period = |year, q| Period {
        year,
        kind: PeriodKind::Quarter(q),
    };
    let mut sources = inventory(vec![
        capital_observation("2030Q1", period(2030, 1), &target, "100", "50%", None),
        capital_observation("2030Q2", period(2030, 2), &target, "50", "50%", None),
        capital_observation("2030Q3", period(2030, 3), &target, "100", "50%", None),
        capital_observation("2031Q3", period(2031, 3), &target, "-10", "50%", None),
        capital_observation(
            "2030Q2",
            period(2030, 2),
            &capex_target("capex_projects_usd_m"),
            "999999",
            "75%",
            None,
        ),
    ]);
    let signed = persistence(&mut sources, &rules, &target, &rule).unwrap();
    assert_eq!(
        signed["Site A"],
        Availability::Available(Bounds {
            lo: Rat::from_integer(-20),
            hi: Rat::from_integer(-5),
        })
    );
    sources.observations[3] =
        capital_observation("2031Q3", period(2031, 3), &target, "0", "50%", None);
    let zero = persistence(&mut sources, &rules, &target, &rule).unwrap();
    assert_eq!(
        zero["Site A"],
        Availability::Available(Bounds {
            lo: Rat::from_integer(0),
            hi: Rat::from_integer(0),
        })
    );
    sources.observations[1] =
        capital_observation("2030Q2", period(2030, 2), &target, "0", "50%", None);
    let gap = persistence(&mut sources, &rules, &target, &rule).unwrap();
    assert!(matches!(gap["Site A"], Availability::Unavailable(_)));
    assert!(
        sources
            .evidence
            .pools
            .last()
            .unwrap()
            .contains("\"ratios\":0,\"omitted_pairs\":2")
    );
    sources.observations[1] =
        capital_observation("2030Q2", period(2030, 2), &target, "50", "75%", None);
    let halfway = sources.observations[0].keyed.as_ref().unwrap();
    let three_quarters = sources.observations[1].keyed.as_ref().unwrap();
    assert_eq!(
        SeriesOwnershipBasis::from(halfway.key.ownership_basis),
        SeriesOwnershipBasis::from(three_quarters.key.ownership_basis)
    );
    assert_ne!(halfway.printed_basis, three_quarters.printed_basis);
    let drift = persistence(&mut sources, &rules, &target, &rule).unwrap();
    assert!(
        matches!(&drift["Site A"], Availability::Unavailable(why) if why.contains("ownership"))
    );
}

#[test]
fn capex_guidance_requires_quarter_scope_and_matching_ownership_without_scaling() {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "fmine-capex-guidance-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    let bytes = b"SYNTHETIC capital guidance, not issuer evidence";
    std::fs::write(root.join("capex.pdf"), bytes).unwrap();
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.documents = vec![DocumentRow {
        file: "capex.pdf".into(),
        dir: ".".into(),
        kind: "mda".into(),
        url: "https://example.invalid/capex.pdf".into(),
        url_basis: "invented".into(),
        published_at: "2030-10-01".into(),
        published_at_basis: "invented".into(),
        pages: 1,
        bytes: bytes.len() as u64,
        sha256: sha256(bytes).to_hex(),
    }];
    let target = capex_target("capex_usd_m");
    let mut guidance = Guidance {
        registry: Some(TranscriptionRegistry {
            issuer: profile.issuer.clone(),
            entries: ["one", "two"]
                .into_iter()
                .map(|reader| EntryRow {
                    locator: Locator {
                        doc: "capex.pdf".into(),
                        page: 1,
                        table: "Synthetic capital".into(),
                        row: "Site A".into(),
                        col: "capex_usd_m".into(),
                    },
                    doc_sha256: sha256(bytes).to_hex(),
                    token: "-2 - 1".into(),
                    value: parse_token("-2 - 1").unwrap(),
                    quantity: "guidance_site_a_capex_usd_m".into(),
                    unit: "usd_m".into(),
                    basis: "attributable:1/2;capex=issuer-reported-total".into(),
                    period: "2030Q4".into(),
                    reader: reader.into(),
                    reader_kind: None,
                    line: 1,
                })
                .collect(),
        }),
        checked: BTreeMap::new(),
    };
    let mut sources = inventory(vec![capital_observation(
        "2030Q3",
        Period {
            year: 2030,
            kind: PeriodKind::Quarter(3),
        },
        &target,
        "-1.25",
        "50%",
        None,
    )]);
    let frozen = manifest(vec![]);
    let quarter = Quarter { year: 2030, q: 4 };
    let actual = guidance
        .resolve(
            &root,
            &profile,
            &frozen,
            &mut sources,
            "Site A",
            &target,
            quarter,
        )
        .unwrap();
    assert_eq!(
        actual,
        Availability::Available(Bounds {
            lo: Rat::from_integer(-2),
            hi: Rat::from_integer(1),
        })
    );
    for (basis, period, unit) in [
        ("100%;capex=issuer-reported-total", "2030Q4", "usd_m"),
        (
            "attributable:3/4;capex=issuer-reported-total",
            "2030Q4",
            "usd_m",
        ),
        (
            "attributable:1/2;capex=issuer-reported-projects",
            "2030Q4",
            "usd_m",
        ),
        (
            "attributable:1/2;capex=issuer-reported-total",
            "2030FY",
            "usd_m",
        ),
        (
            "attributable:1/2;capex=issuer-reported-total",
            "2030Q4",
            "koz",
        ),
    ] {
        for entry in &mut guidance.registry.as_mut().unwrap().entries {
            entry.basis = basis.into();
            entry.period = period.into();
            entry.unit = unit.into();
        }
        assert!(matches!(
            guidance
                .resolve(
                    &root,
                    &profile,
                    &frozen,
                    &mut sources,
                    "Site A",
                    &target,
                    quarter,
                )
                .unwrap(),
            Availability::Unavailable(_)
        ));
    }
}

#[test]
fn quarterly_outcomes_select_only_the_scored_original_qtd_for_every_metric() {
    for quarter in [Quarter { year: 2031, q: 1 }, Quarter { year: 2031, q: 2 }] {
        for field in [
            "au_prod_100_koz",
            "cu_prod_100_kt",
            "aisc_usd_per_oz",
            "tcc_usd_per_oz",
            "c1_usd_per_lb",
            "aisc_usd_per_lb",
        ] {
            let mut target = match field {
                "au_prod_100_koz" => target(true),
                "aisc_usd_per_oz" => target(false),
                _ => copper_target(field),
            };
            target.outcome = Outcome::QuarterQtd;
            let period = Period {
                year: 2031,
                kind: PeriodKind::Quarter(quarter.q),
            };
            let release = quarter.to_string();
            let later = Quarter {
                year: quarter.year + 1,
                q: quarter.q,
            }
            .to_string();
            let comparative = observation(&later, period, &target, "999", false);
            assert_eq!(comparative.raw.period, period.code());
            let mut sources = inventory(vec![
                observation(&release, period, &target, "12.5", false),
                observation(
                    &release,
                    Period {
                        year: if quarter.q == 1 { 2030 } else { 2031 },
                        kind: if quarter.q == 1 {
                            PeriodKind::FullYear
                        } else {
                            PeriodKind::H1
                        },
                    },
                    &target,
                    "777",
                    false,
                ),
                comparative,
            ]);
            if quarter.q == 1 {
                sources.observations.push(observation_on_sheet(
                    &release,
                    period,
                    &target,
                    "888",
                    false,
                    Some("YTD"),
                ));
            }
            let resolved = infer_outcome(&mut sources, "Site A", &target, quarter).unwrap();
            assert_eq!(number(&resolved.value), Some(Rat::new(25, 2).unwrap()));
            assert_eq!(resolved.locators.len(), 1);
            assert!(resolved.locators[0].contains(&release));
            assert!(resolved.locators[0].contains(":QTD!"));
            sources
                .observations
                .retain(|o| !(o.release == quarter && o.raw.sheet == "QTD"));
            assert!(
                matches!(
                    infer_outcome(&mut sources, "Site A", &target, quarter)
                        .unwrap()
                        .value,
                    Availability::Unavailable(_)
                ),
                "neither a cumulative cell nor a later comparative substitutes for {release} {field}"
            );
        }
    }
}

#[test]
fn gold_tcc_outcomes_use_original_qtd_without_aisc_or_cumulative_substitution() {
    let cost = copper_target("tcc_usd_per_oz");
    let period = Period {
        year: 2030,
        kind: PeriodKind::Quarter(4),
    };
    let mut sources = inventory(vec![
        observation("2030Q4", period, &cost, "-7.25", false),
        observation("2030Q4", period, &target(false), "999", false),
        observation(
            "2030Q4",
            Period {
                year: 2030,
                kind: PeriodKind::FullYear,
            },
            &cost,
            "1200",
            false,
        ),
        observation(
            "2030Q3",
            Period {
                year: 2030,
                kind: PeriodKind::NineMonths,
            },
            &cost,
            "1000",
            false,
        ),
        observation("2031Q4", period, &cost, "500", false),
    ]);
    let quarter = Quarter { year: 2030, q: 4 };
    let observed = infer_outcome(&mut sources, "Site A", &cost, quarter).unwrap();
    assert_eq!(number(&observed.value), Some(Rat::new(-29, 4).unwrap()));
    assert_eq!(observed.locators.len(), 1);
    assert!(sources.evidence.cells.values().any(|cell| {
        cell.contains("summary:tcc_usd_per_oz") && cell.contains("\"unit\":\"usd_per_oz\"")
    }));
    sources.observations.remove(0);
    assert!(matches!(
        infer_outcome(&mut sources, "Site A", &cost, quarter)
            .unwrap()
            .value,
        Availability::Unavailable(_)
    ));
}

#[test]
fn copper_outcomes_select_original_cumulative_tonnes_and_printed_per_pound_rates() {
    let fy = Period {
        year: 2030,
        kind: PeriodKind::FullYear,
    };
    let nine = Period {
        year: 2030,
        kind: PeriodKind::NineMonths,
    };
    let q4 = Period {
        year: 2030,
        kind: PeriodKind::Quarter(4),
    };
    let production = copper_target("cu_prod_100_kt");
    let c1 = copper_target("c1_usd_per_lb");
    let aisc = copper_target("aisc_usd_per_lb");
    let mut sources = inventory(vec![
        observation("2030Q4", fy, &production, "100.25", false),
        observation("2030Q3", nine, &production, "70", false),
        observation("2030Q4", q4, &production, "30.75", false),
        observation("2031Q4", fy, &production, "999", false),
        observation("2030Q4", q4, &c1, "2.25", false),
        observation("2030Q4", fy, &c1, "1.75", false),
        observation("2030Q3", nine, &c1, "1.5", false),
        observation("2030Q4", q4, &aisc, "3", false),
        observation("2030Q4", fy, &aisc, "2.4", false),
        observation("2030Q3", nine, &aisc, "2.2", false),
    ]);
    for (target, expected) in [(&production, "30.25"), (&c1, "2.25"), (&aisc, "3")] {
        let result =
            infer_outcome(&mut sources, "Site A", target, Quarter { year: 2030, q: 4 }).unwrap();
        assert_eq!(
            number(&result.value),
            Some(Rat::from_decimal_str(expected).unwrap())
        );
        assert_eq!(
            result.locators.len(),
            if target.outcome == Outcome::FyMinus9m {
                2
            } else {
                1
            }
        );
    }
    sources.observations.retain(|o| {
        !(o.release.to_string() == "2030Q4"
            && o.raw.months == 12
            && o.raw.label == production.field)
    });
    assert!(
        matches!(
            infer_outcome(
                &mut sources,
                "Site A",
                &production,
                Quarter { year: 2030, q: 4 }
            )
            .unwrap()
            .value,
            Availability::Unavailable(_)
        ),
        "a later comparative and original QTD cannot replace the frozen FY-minus-9M outcome"
    );
    sources
        .observations
        .push(observation("2030Q4", fy, &production, "65", false));
    assert_eq!(
        number(
            &infer_outcome(
                &mut sources,
                "Site A",
                &production,
                Quarter { year: 2030, q: 4 }
            )
            .unwrap()
            .value
        ),
        Some(Rat::from_integer(-5))
    );
    assert!(
        sources
            .evidence
            .cells
            .values()
            .any(|s| s.contains("\"unit\":\"kt\""))
    );
    assert!(
        sources
            .evidence
            .cells
            .values()
            .any(|s| s.contains("\"unit\":\"usd_per_lb\""))
    );
}

#[test]
fn copper_guidance_uses_its_own_share_and_requires_each_sold_pound_definition() {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "fmine-copper-guidance-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    let bytes = b"SYNTHETIC copper guidance, not issuer evidence";
    std::fs::write(root.join("copper.pdf"), bytes).unwrap();
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.documents = vec![DocumentRow {
        file: "copper.pdf".into(),
        dir: ".".into(),
        kind: "mda".into(),
        url: "https://example.invalid/copper.pdf".into(),
        url_basis: "invented".into(),
        published_at: "2030-10-01".into(),
        published_at_basis: "invented".into(),
        pages: 1,
        bytes: bytes.len() as u64,
        sha256: sha256(bytes).to_hex(),
    }];
    let frozen = manifest(vec![]);
    for (field, metric, unit, token, basis, expected) in [
        (
            "cu_prod_100_kt",
            "production_kt",
            "kt",
            "90 - 105",
            "attributable:3/4",
            ("40", "60"),
        ),
        (
            "c1_usd_per_lb",
            "c1_usd_per_lb",
            "usd_per_lb",
            "2.1 - 2.3",
            "attributable:3/4;c1=issuer-reported-per-sold-lb",
            ("2.1", "2.3"),
        ),
        (
            "aisc_usd_per_lb",
            "aisc_usd_per_lb",
            "usd_per_lb",
            "3.1 - 3.3",
            "attributable:3/4;aisc=issuer-reported-per-sold-lb",
            ("3.1", "3.3"),
        ),
        (
            "tcc_usd_per_oz",
            "tcc_usd_per_oz",
            "usd_per_oz",
            "-20 - 10",
            "attributable:3/4;tcc=issuer-reported-per-sold-oz",
            ("-20", "10"),
        ),
    ] {
        let target = copper_target(field);
        let mut guidance = Guidance {
            registry: Some(TranscriptionRegistry {
                issuer: profile.issuer.clone(),
                entries: ["one", "two"]
                    .into_iter()
                    .map(|reader| EntryRow {
                        locator: Locator {
                            doc: "copper.pdf".into(),
                            page: 1,
                            table: "Synthetic copper".into(),
                            row: "Site A".into(),
                            col: metric.into(),
                        },
                        doc_sha256: sha256(bytes).to_hex(),
                        token: token.into(),
                        value: parse_token(token).unwrap(),
                        quantity: format!("guidance_site_a_{metric}"),
                        unit: unit.into(),
                        basis: basis.into(),
                        period: "2030FY".into(),
                        reader: reader.into(),
                        reader_kind: None,
                        line: 1,
                    })
                    .collect(),
            }),
            checked: BTreeMap::new(),
        };
        let mut sources = inventory(vec![observation(
            "2030Q3",
            Period {
                year: 2030,
                kind: PeriodKind::NineMonths,
            },
            &copper_target("cu_prod_100_kt"),
            "80",
            false,
        )]);
        let result = guidance
            .resolve(
                &root,
                &profile,
                &frozen,
                &mut sources,
                "Site A",
                &target,
                Quarter { year: 2030, q: 4 },
            )
            .unwrap();
        assert_eq!(
            result,
            Availability::Available(Bounds {
                lo: Rat::from_decimal_str(expected.0).unwrap(),
                hi: Rat::from_decimal_str(expected.1).unwrap()
            })
        );
        let mut quarterly = target.clone();
        quarterly.outcome = Outcome::QuarterQtd;
        let quarter = Quarter { year: 2031, q: 1 };
        let missing = guidance
            .resolve(
                &root,
                &profile,
                &frozen,
                &mut sources,
                "Site A",
                &quarterly,
                quarter,
            )
            .unwrap();
        assert!(
            matches!(missing, Availability::Unavailable(ref why) if why.contains("annual guidance is ineligible"))
        );
        for entry in &mut guidance.registry.as_mut().unwrap().entries {
            entry.period = "2031Q1".into();
        }
        let quarterly_range = guidance
            .resolve(
                &root,
                &profile,
                &frozen,
                &mut sources,
                "Site A",
                &quarterly,
                quarter,
            )
            .unwrap();
        let expected_quarter = if field == "cu_prod_100_kt" {
            ("120", "140")
        } else {
            expected
        };
        assert_eq!(
            quarterly_range,
            Availability::Available(Bounds {
                lo: Rat::from_decimal_str(expected_quarter.0).unwrap(),
                hi: Rat::from_decimal_str(expected_quarter.1).unwrap(),
            }),
            "quarterly production retains its complete 100% guidance range; rates retain their denominator"
        );
        for entry in &mut guidance.registry.as_mut().unwrap().entries {
            entry.period = "2030FY".into();
        }
        assert!(
            sources
                .evidence
                .cells
                .values()
                .all(|s| !s.contains("production_koz"))
        );
        for entry in &mut guidance.registry.as_mut().unwrap().entries {
            entry.unit = "koz".into();
        }
        assert!(matches!(
            guidance
                .resolve(
                    &root,
                    &profile,
                    &frozen,
                    &mut sources,
                    "Site A",
                    &target,
                    Quarter { year: 2030, q: 4 }
                )
                .unwrap(),
            Availability::Unavailable(_)
        ));
        if field != "cu_prod_100_kt" {
            for wrong in [
                "attributable:3/4;aisc=issuer-reported-per-sold-oz",
                "attributable:3/4;c1=issuer-reported-per-produced-lb",
                "attributable:3/4",
            ] {
                for entry in &mut guidance.registry.as_mut().unwrap().entries {
                    entry.unit = unit.into();
                    entry.basis = wrong.into();
                }
                assert!(matches!(
                    guidance
                        .resolve(
                            &root,
                            &profile,
                            &frozen,
                            &mut sources,
                            "Site A",
                            &target,
                            Quarter { year: 2030, q: 4 }
                        )
                        .unwrap(),
                    Availability::Unavailable(_)
                ));
            }
        }
    }
}

#[test]
fn original_release_selection_never_substitutes_comparatives_or_subtracts_rates() {
    let production = target(true);
    let cost = target(false);
    let fy = Period {
        year: 2030,
        kind: PeriodKind::FullYear,
    };
    let nine = Period {
        year: 2030,
        kind: PeriodKind::NineMonths,
    };
    let q4 = Period {
        year: 2030,
        kind: PeriodKind::Quarter(4),
    };
    let mut sources = inventory(vec![
        observation("2030Q4", fy, &production, "252", false),
        observation("2030Q3", nine, &production, "200", false),
        observation("2031Q4", fy, &production, "999", false),
        observation("2030Q4", q4, &cost, "120", false),
        observation("2030Q4", fy, &cost, "900", false),
        observation("2030Q3", nine, &cost, "800", false),
    ]);
    let outcome = infer_outcome(
        &mut sources,
        "Site A",
        &production,
        Quarter { year: 2030, q: 4 },
    )
    .unwrap();
    assert_eq!(number(&outcome.value), Some(Rat::from_integer(52)));
    assert_eq!(outcome.locators.len(), 2);
    assert_eq!(
        number(
            &infer_outcome(&mut sources, "Site A", &cost, Quarter { year: 2030, q: 4 })
                .unwrap()
                .value
        ),
        Some(Rat::from_integer(120))
    );
    sources
        .observations
        .retain(|o| !(o.release.to_string() == "2030Q4" && o.raw.label == production.field));
    assert!(matches!(
        infer_outcome(
            &mut sources,
            "Site A",
            &production,
            Quarter { year: 2030, q: 4 }
        )
        .unwrap()
        .value,
        Availability::Unavailable(_)
    ));
    sources
        .observations
        .push(observation("2030Q4", fy, &production, "190", false));
    let signed = infer_outcome(
        &mut sources,
        "Site A",
        &production,
        Quarter { year: 2030, q: 4 },
    )
    .unwrap();
    assert_eq!(number(&signed.value), Some(Rat::from_integer(-10)));
    assert_eq!(signed.locators.len(), 2);
    assert!(
        sources
            .evidence
            .bindings
            .iter()
            .any(|binding| binding.contains("signed_original_cumulative_residual"))
    );
    assert!(
        sources
            .evidence
            .notes
            .iter()
            .any(|note| note.contains("not negative physical production"))
    );
    for (annual, nine_months, expected) in [("-10", "200", -210), ("190", "-200", 390)] {
        sources.observations = vec![
            observation("2030Q4", fy, &production, annual, false),
            observation("2030Q3", nine, &production, nine_months, false),
        ];
        let signed = infer_outcome(
            &mut sources,
            "Site A",
            &production,
            Quarter { year: 2030, q: 4 },
        )
        .unwrap();
        assert_eq!(number(&signed.value), Some(Rat::from_integer(expected)));
        assert!(
            sources
                .evidence
                .bindings
                .iter()
                .any(|b| b.contains("reported_signed_production"))
        );
    }
}

#[test]
fn numeric_zero_survives_status_nil_while_dash_remains_unresolved() {
    let cost = target(false);
    let q4 = Period {
        year: 2030,
        kind: PeriodKind::Quarter(4),
    };
    let zero = observation("2030Q4", q4, &cost, "0", true);
    assert!(matches!(
        zero.keyed.as_ref().unwrap().claim.value,
        PublicValue::Nil { .. }
    ));
    let mut sources = inventory(vec![zero]);
    assert_eq!(
        number(
            &infer_outcome(&mut sources, "Site A", &cost, Quarter { year: 2030, q: 4 })
                .unwrap()
                .value
        ),
        Some(Rat::from_integer(0))
    );
    assert!(
        sources
            .evidence
            .cells
            .values()
            .any(|s| s.contains("\"raw_kind\":\"number\",\"raw\":\"0\""))
    );
    sources.observations = vec![observation("2030Q4", q4, &cost, "—", true)];
    assert!(matches!(
        infer_outcome(&mut sources, "Site A", &cost, Quarter { year: 2030, q: 4 })
            .unwrap()
            .value,
        Availability::Unavailable(_)
    ));
    sources.observations = vec![observation("2030Q4", q4, &cost, "-5", false)];
    assert_eq!(
        number(
            &infer_outcome(&mut sources, "Site A", &cost, Quarter { year: 2030, q: 4 })
                .unwrap()
                .value
        ),
        Some(Rat::from_integer(-5)),
        "cost credits remain signed"
    );
}

fn manifest(inputs: Vec<InputDoc>) -> RecordManifest {
    RecordManifest {
        record_id: "synthetic-record".into(),
        author_role: "synthetic-author".into(),
        information_cutoff_utc: parse_utc("2030-10-15T00:00:00Z").unwrap(),
        label: Label::Nowcast,
        contact: Contact::PreContact,
        attestation: record::ATTESTATION.into(),
        rules_sha256: [0; 32],
        inputs,
    }
}

fn input(file: &str, bytes: &[u8], published: &str) -> InputDoc {
    InputDoc {
        doc_id: file.into(),
        url: format!("https://example.invalid/{file}"),
        publication_day: parse_date(published).unwrap(),
        retrieved_utc: parse_utc(&format!("{published}T12:00:00Z")).unwrap(),
        bytes: bytes.len() as u64,
        sha256: sha256(bytes).0,
        line: 1,
    }
}

#[test]
fn manifest_checks_reject_unused_hash_mismatch_and_premature_quarter_actuals() {
    let bytes = b"synthetic registered source";
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.sources = vec![RegisteredSource {
        retrieved_utc: None,
        published_at: None,
        published_at_basis: None,
        file_name: "q3.xlsx".into(),
        kind: SourceKind::MineStats,
        quarter: "2030Q3".into(),
        url: "https://example.invalid/q3.xlsx".into(),
        url_basis: "invented".into(),
        bytes: bytes.len() as u64,
        sha256_hex: sha256(bytes).to_hex(),
    }];
    let mut rules =
        record::parse_rules(include_str!("../../../forecasts/fy2026/rules.toml")).unwrap();
    rules.issuer = "synthetic".into();
    rules.dates = record::RecordDates {
        nowcast_from: parse_utc("2030-10-01T00:00:00Z").unwrap(),
        proof_by: parse_utc("2030-12-31T23:59:59Z").unwrap(),
    };
    let mut frozen = manifest(vec![input("q3.xlsx", bytes, "2030-10-01")]);
    profile.retrieved_utc = "2031-02-01T00:00:00Z".into();
    assert!(fmine_public::forecast::manifest::bind(&profile, &rules, &frozen).is_ok());
    assert_eq!(
        frozen_reason(&frozen, "q3.xlsx"),
        None,
        "later registry retrieval does not overwrite frozen input availability"
    );
    let html = b"synthetic release";
    profile
        .html_sources
        .push(fmine_registry::sources::HtmlSourceRow {
            file: "release.html".into(),
            dir: "corpus".into(),
            release: "2030Q3".into(),
            url: "https://example.invalid/release.html".into(),
            url_basis: "invented".into(),
            published_at: "2030-10-01".into(),
            published_at_basis: "FACT: fixture".into(),
            bytes: html.len() as u64,
            sha256: sha256(html).to_hex(),
        });
    frozen
        .inputs
        .push(input("release.html", html, "2030-10-01"));
    let bound = fmine_public::forecast::manifest::bind(&profile, &rules, &frozen).unwrap();
    assert!(bound.iter().all(Option::is_some));
    let check_mismatch = |edited: &RecordManifest, field: &str| {
        let error = fmine_public::forecast::manifest::bind(&profile, &rules, edited).unwrap_err();
        assert_eq!(error.code, "FMINE-REF-505");
        assert!(
            error
                .to_string()
                .contains(&format!("release.html: {field} differs"))
        );
    };
    let mut edited = frozen.clone();
    edited.inputs[1].bytes += 1;
    check_mismatch(&edited, "byte count");
    let mut edited = frozen.clone();
    edited.inputs[1].url.push_str("?revision=2");
    check_mismatch(&edited, "URL");
    frozen.inputs[1].sha256[0] ^= 1;
    check_mismatch(&frozen, "sha256");
    frozen.inputs.pop().unwrap();
    frozen.inputs[0].sha256[0] ^= 1;
    assert_eq!(
        fmine_public::forecast::manifest::bind(&profile, &rules, &frozen)
            .unwrap_err()
            .code,
        "FMINE-REF-505"
    );
    frozen.inputs[0] = input("q3.xlsx", bytes, "2030-06-30");
    assert_eq!(
        fmine_public::forecast::manifest::bind(&profile, &rules, &frozen)
            .unwrap_err()
            .code,
        "FMINE-REF-108"
    );
    assert_eq!(
        retrieval_upper("2030-10-01T12:00:00Z/12:01:00Z").unwrap(),
        parse_utc("2030-10-01T12:01:00Z").unwrap()
    );
    assert!(retrieval_upper("2030-10-01T12:00:00Z/11:59:59Z").is_err());
}

#[test]
fn persistence_point_zero_and_signed_values_preserve_ordered_intervals() {
    for production in [false, true] {
        let cost = target(production);
        let mut rules =
            record::parse_rules(include_str!("../../../forecasts/fy2026/rules.toml")).unwrap();
        rules.sites = vec![record::RulesSite {
            name: "Site A".into(),
            status: SiteStatus::Live,
            locator: "synthetic:QTD!A5".into(),
            reason: None,
        }];
        let rule = BaselineRule {
            id: "run_rate_persistence".into(),
            target: cost.id.clone(),
            kind: BaselineKind::Persistence {
                pool_from: Quarter::parse("2030Q1").unwrap(),
                pool_through: Quarter::parse("2030Q3").unwrap(),
                point: Quarter::parse("2031Q3").unwrap(),
            },
            rule: "fixed positive training pairs; multiply by printed point".into(),
            source: "synthetic original releases".into(),
            line: 1,
        };
        let point_period = Period {
            year: 2031,
            kind: PeriodKind::Quarter(3),
        };
        let mut sources = inventory(vec![
            observation(
                "2030Q1",
                Period {
                    year: 2030,
                    kind: PeriodKind::Quarter(1),
                },
                &cost,
                "100",
                false,
            ),
            observation(
                "2030Q2",
                Period {
                    year: 2030,
                    kind: PeriodKind::Quarter(2),
                },
                &cost,
                "50",
                false,
            ),
            observation(
                "2030Q3",
                Period {
                    year: 2030,
                    kind: PeriodKind::Quarter(3),
                },
                &cost,
                "100",
                false,
            ),
            observation("2031Q3", point_period, &cost, "0", false),
        ]);
        let zero = persistence(&mut sources, &rules, &cost, &rule).unwrap();
        assert_eq!(
            zero["Site A"],
            Availability::Available(Bounds {
                lo: Rat::from_integer(0),
                hi: Rat::from_integer(0)
            })
        );
        sources.observations[3] = observation("2031Q3", point_period, &cost, "-10", false);
        let signed = persistence(&mut sources, &rules, &cost, &rule).unwrap();
        assert_eq!(
            signed["Site A"],
            Availability::Available(Bounds {
                lo: Rat::from_integer(-20),
                hi: Rat::from_integer(-5)
            })
        );
        sources.observations[3] = observation("2031Q3", point_period, &cost, "—", false);
        let missing = persistence(&mut sources, &rules, &cost, &rule).unwrap();
        assert!(matches!(missing["Site A"], Availability::Unavailable(_)));
        assert!(
            sources
                .evidence
                .pools
                .iter()
                .all(|pool| pool.contains("\"ratios\":2,\"omitted_pairs\":0"))
        );
        let middle = Period {
            year: 2030,
            kind: PeriodKind::Quarter(2),
        };
        sources.observations[1] = observation("2030Q2", middle, &cost, "-50", false);
        sources.observations[3] = observation("2031Q3", point_period, &cost, "-10", false);
        let no_pool = persistence(&mut sources, &rules, &cost, &rule).unwrap();
        assert!(matches!(no_pool["Site A"], Availability::Unavailable(_)));
        let pool = sources.evidence.pools.last().unwrap();
        assert!(pool.contains("\"ratios\":0,\"omitted_pairs\":2"));
        assert!(pool.contains("printed value is not positive"));
    }
}

#[test]
fn same_day_guidance_requires_strictly_earlier_matching_manifest_retrieval() {
    let bytes = b"SYNTHETIC guidance";
    let mut document = DocumentRow {
        file: "guidance.pdf".into(),
        dir: ".".into(),
        kind: "mda".into(),
        url: "https://example.invalid/guidance.pdf".into(),
        url_basis: "invented".into(),
        published_at: "2030-10-01".into(),
        published_at_basis: "FACT: synthetic publication".into(),
        pages: 1,
        bytes: bytes.len() as u64,
        sha256: sha256(bytes).to_hex(),
    };
    let mut frozen = manifest(Vec::new());
    frozen.information_cutoff_utc = parse_utc("2030-10-15T12:00:00Z").unwrap();
    assert_eq!(
        guidance_timing(&document, &frozen).unwrap(),
        "registered_publication_date_before_cutoff_day"
    );
    document.published_at = "2030-10-15".into();
    assert!(guidance_timing(&document, &frozen).is_err());
    frozen
        .inputs
        .push(input(&document.file, bytes, &document.published_at));
    assert!(
        guidance_timing(&document, &frozen).is_err(),
        "retrieval exactly at the cutoff is not before it"
    );
    frozen.inputs[0].retrieved_utc -= 1;
    assert_eq!(
        guidance_timing(&document, &frozen).unwrap(),
        "manifest_declared_retrieval_before_cutoff"
    );
    frozen.inputs[0].sha256[0] ^= 1;
    assert!(guidance_timing(&document, &frozen).is_err());
    frozen.inputs[0].sha256[0] ^= 1;
    frozen.inputs[0].publication_day -= 1;
    assert!(guidance_timing(&document, &frozen).is_err());
    document.published_at = "2030-10-16".into();
    assert!(guidance_timing(&document, &frozen).is_err());
}

#[test]
fn latest_guidance_requires_agreement_and_converts_its_own_share_before_subtracting() {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "fmine-record-guidance-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&root).unwrap();
    let bytes = b"SYNTHETIC invented guidance page, not issuer evidence";
    let mut profile = fmine_public::synthetic::synthetic_profile();
    profile.documents = [("older.pdf", "2030-01-01"), ("latest.pdf", "2030-10-01")]
        .into_iter()
        .map(|(file, published)| {
            std::fs::write(root.join(file), bytes).unwrap();
            DocumentRow {
                file: file.into(),
                dir: ".".into(),
                kind: "mda".into(),
                url: format!("https://example.invalid/{file}"),
                url_basis: "invented".into(),
                published_at: published.into(),
                published_at_basis: "invented".into(),
                pages: 1,
                bytes: bytes.len() as u64,
                sha256: sha256(bytes).to_hex(),
            }
        })
        .collect();
    // The latest earlier-day guidance is not required to be a forecast-generation input.
    let frozen = manifest(vec![input(
        "unrelated-input.txt",
        b"synthetic input",
        "2030-01-01",
    )]);
    let entry = |file: &str, reader: &str, token: &str| EntryRow {
        locator: Locator {
            doc: file.into(),
            page: 1,
            table: "Invented guidance".into(),
            row: "Site A".into(),
            col: "production".into(),
        },
        doc_sha256: sha256(bytes).to_hex(),
        token: token.into(),
        value: parse_token(token).unwrap(),
        quantity: "guidance_site_a_production_koz".into(),
        unit: "koz".into(),
        basis: "attributable:4/5".into(),
        period: "2030FY".into(),
        reader: reader.into(),
        reader_kind: None,
        line: 1,
    };
    let mut guidance = Guidance {
        registry: Some(TranscriptionRegistry {
            issuer: profile.issuer.clone(),
            entries: vec![
                entry("older.pdf", "one", "160 - 168"),
                entry("older.pdf", "two", "160 - 168"),
                entry("latest.pdf", "one", "200 - 208"),
            ],
        }),
        checked: BTreeMap::new(),
    };
    let production = target(true);
    let mut sources = inventory(vec![observation(
        "2030Q3",
        Period {
            year: 2030,
            kind: PeriodKind::NineMonths,
        },
        &production,
        "200",
        false,
    )]);
    assert!(
        matches!(
            guidance
                .resolve(
                    &root,
                    &profile,
                    &frozen,
                    &mut sources,
                    "Site A",
                    &production,
                    Quarter { year: 2030, q: 4 }
                )
                .unwrap(),
            Availability::Unavailable(_)
        ),
        "pending newest guidance cannot fall back to older complete guidance"
    );
    guidance
        .registry
        .as_mut()
        .unwrap()
        .entries
        .push(entry("latest.pdf", "two", "200 - 208"));
    let resolved = guidance
        .resolve(
            &root,
            &profile,
            &frozen,
            &mut sources,
            "Site A",
            &production,
            Quarter { year: 2030, q: 4 },
        )
        .unwrap();
    assert_eq!(
        resolved,
        Availability::Available(Bounds {
            lo: Rat::from_integer(50),
            hi: Rat::from_integer(60)
        })
    );
    assert!(sources.evidence.documents["latest.pdf"].contains("\"in_forecast_manifest\":false"));
    for (token, low, high) in [("80 - 88", -100, -90), ("-8 - 0", -210, -200)] {
        for row in guidance
            .registry
            .as_mut()
            .unwrap()
            .entries
            .iter_mut()
            .filter(|e| e.locator.doc == "latest.pdf")
        {
            row.token = token.into();
            row.value = parse_token(&row.token).unwrap();
        }
        assert_eq!(
            guidance
                .resolve(
                    &root,
                    &profile,
                    &frozen,
                    &mut sources,
                    "Site A",
                    &production,
                    Quarter { year: 2030, q: 4 }
                )
                .unwrap(),
            Availability::Available(Bounds {
                lo: Rat::from_integer(low),
                hi: Rat::from_integer(high)
            }),
            "signed annual guidance and implied Q4 baselines are retained, never clamped"
        );
    }
    std::fs::write(root.join("latest.pdf"), b"altered synthetic page").unwrap();
    guidance.checked.clear();
    assert_eq!(
        guidance
            .resolve(
                &root,
                &profile,
                &frozen,
                &mut sources,
                "Site A",
                &production,
                Quarter { year: 2030, q: 4 }
            )
            .unwrap_err()
            .code,
        "FMINE-REF-505"
    );
}

#[test]
fn advance_score_compares_printed_cost_and_capex_ownership_to_the_frozen_point() {
    let root = std::env::temp_dir().join(format!(
        "fmine-advance-basis-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("corpus")).unwrap();
    std::fs::create_dir_all(root.join("registries/sources")).unwrap();
    let mut registry = String::from(
        "schema = \"fmine.sources.v1\"\nissuer = \"synthetic\"\ncorpus_dir = \"corpus\"\nretrieved_utc = \"2031-05-01T00:00:00Z\"\nurl_prefix = \"https://example.invalid/\"\n",
    );
    let mut inputs = Vec::new();
    for (file, release, end, year, share, published) in [
        ("pool.xlsx", "2030Q2", "June 30", 2030, 75, "2030-07-02"),
        (
            "point.xlsx",
            "2030Q3",
            "September 30",
            2030,
            50,
            "2030-10-02",
        ),
        ("actual.xlsx", "2031Q1", "March 31", 2031, 50, "2031-04-02"),
    ] {
        let qtd = MinimalSheet {
            name: "QTD".into(),
            hidden: false,
            cells: vec![
                (
                    "A3".into(),
                    MinimalCell::Text(format!("For the three months ended {end},")),
                ),
                ("B3".into(), MinimalCell::Number(f64::from(year))),
                (
                    "B4".into(),
                    MinimalCell::Text("All-in sustaining costs ($/oz)".into()),
                ),
                ("A5".into(), MinimalCell::Text(format!("Site A ({share}%)"))),
                ("B5".into(), MinimalCell::Number(1200.0)),
            ],
        };
        let capital_share = if file == "actual.xlsx" { 25 } else { share };
        let capex = MinimalSheet {
            name: "Minestats1".into(),
            hidden: false,
            cells: vec![
                (
                    "B2".into(),
                    MinimalCell::Text(format!("Site A ({capital_share}%)")),
                ),
                (
                    "A3".into(),
                    MinimalCell::Text("For the three months ended".into()),
                ),
                ("B3".into(), MinimalCell::Number(f64::from(year))),
                (
                    "A4".into(),
                    MinimalCell::Text("Capital expenditures ($ millions)".into()),
                ),
                ("A5".into(), MinimalCell::Text("Minesite sustaining".into())),
                ("B5".into(), MinimalCell::Number(6.0)),
            ],
        };
        let bytes = build_minimal_xlsx(&[qtd, capex]);
        std::fs::write(root.join("corpus").join(file), &bytes).unwrap();
        let doc = input(file, &bytes, published);
        registry.push_str(&format!(
            "\n[[source]]\nfile = \"{file}\"\nkind = \"mine_stats\"\nquarter = \"{release}\"\npath = \"{file}\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\npublished_at = \"{published}\"\npublished_at_basis = \"FACT: synthetic original workbook\"\n",
            doc.bytes, sha256(&bytes).to_hex()
        ));
        if file != "actual.xlsx" {
            inputs.push(doc);
        }
    }
    registry.push_str("\n[[subject]]\nname = \"Site A\"\n\n[[printed_share_correction]]\nsubject = \"Site A\"\nprinted = \"50\"\nnum = 1\nden = 4\nevidence = \"synthetic basis correction\"\n");
    std::fs::write(root.join("registries/sources/synthetic.toml"), registry).unwrap();
    let mut rules =
        record::parse_rules(include_str!("../../../forecasts/fy2026/rules.toml")).unwrap();
    rules.issuer = "synthetic".into();
    let capex = capex_target("capex_sustaining_usd_m");
    rules.targets = vec![
        Target {
            outcome: Outcome::QuarterQtd,
            ..target(false)
        },
        capex.clone(),
    ];
    rules.sites.truncate(1);
    rules.sites[0].name = "Site A".into();
    rules
        .baselines
        .retain(|baseline| baseline.target == "unit_cost");
    for baseline in &mut rules.baselines {
        if let BaselineKind::Persistence {
            pool_from,
            pool_through,
            point,
        } = &mut baseline.kind
        {
            *pool_from = Quarter { year: 2030, q: 1 };
            *pool_through = Quarter { year: 2030, q: 2 };
            *point = Quarter { year: 2030, q: 3 };
        }
    }
    let capex_persistence = rules
        .baselines
        .iter()
        .find(|baseline| matches!(baseline.kind, BaselineKind::Persistence { .. }))
        .unwrap();
    rules.baselines.push(BaselineRule {
        target: capex.id,
        ..capex_persistence.clone()
    });
    rules.target_quarter = Some(Quarter { year: 2031, q: 1 });
    rules.dates = record::RecordDates {
        nowcast_from: parse_utc("2031-01-01T00:00:00Z").unwrap(),
        proof_by: parse_utc("2030-12-31T23:59:59Z").unwrap(),
    };
    let mut frozen = manifest(inputs);
    frozen.label = Label::Forecast;
    let as_of = parse_utc("2031-05-01T00:00:00Z").unwrap();
    let resolved = resolve(&root, &rules, &frozen, as_of).unwrap();
    assert_eq!(
        number(&resolved.outcomes[0].value),
        Some(Rat::from_integer(1200))
    );
    assert!(
        resolved
            .evidence_json
            .contains("\"basis\":\"attributable:1/4\",\"printed_basis\":\"attributable:1/2\"")
    );
    assert!(resolved.evidence_json.contains("\"basis_changed\":false,\"reference_basis\":\"attributable:1/2\",\"outcome_basis\":\"attributable:1/2\""));
    assert!(resolved.evidence_json.contains("\"basis_changed\":true,\"reference_basis\":\"attributable:1/2\",\"outcome_basis\":\"attributable:1/4\""));
    assert!(matches!(
        &resolved.outcomes[1].value,
        Availability::Unavailable(reason) if reason.contains("same printed ownership")
    ));
    assert!(
        resolved
            .evidence_markdown
            .contains("frozen persistence point attributable:1/2")
    );
    frozen.inputs.retain(|doc| doc.doc_id != "point.xlsx");
    let unbound = resolve(&root, &rules, &frozen, as_of).unwrap();
    assert_eq!(
        number(&unbound.outcomes[0].value),
        Some(Rat::from_integer(1200))
    );
    assert!(
        unbound
            .evidence_json
            .contains("\"basis_changed\":null,\"reference_basis\":null")
    );
}

#[test]
fn post_quarter_nowcast_source_scores_require_prepublication_proof_and_keep_missing_members() {
    let root = std::env::temp_dir().join(format!(
        "fmine-nowcast-source-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("corpus")).unwrap();
    std::fs::create_dir_all(root.join("registries/sources")).unwrap();
    let text = |value: &str| MinimalCell::Text(value.into());
    let bytes = build_minimal_xlsx(&[MinimalSheet {
        name: "QTD".into(),
        hidden: false,
        cells: vec![
            ("A3".into(), text("For the three months ended December 31,")),
            ("B3".into(), MinimalCell::Number(2030.0)),
            ("B4".into(), text("Gold produced (000s oz 100%)")),
            ("A5".into(), text("Site A (100%)")),
            ("B5".into(), MinimalCell::Number(53.0)),
            ("A6".into(), text("Site B (100%)")),
            ("B6".into(), text("—")),
        ],
    }]);
    std::fs::write(root.join("corpus/Original.xlsx"), &bytes).unwrap();
    let registry = format!(
        "schema = \"fmine.sources.v1\"\nissuer = \"synthetic\"\ncorpus_dir = \"corpus\"\nretrieved_utc = \"2031-02-01T00:00:00Z\"\nurl_prefix = \"https://example.invalid/\"\n\n[[source]]\nfile = \"Original.xlsx\"\nkind = \"mine_stats\"\nquarter = \"2030Q4\"\npath = \"Original.xlsx\"\nurl_basis = \"W1 table\"\nbytes = {}\nsha256 = \"{}\"\npublished_at = \"2031-01-10\"\npublished_at_basis = \"FACT: synthetic original release\"\n\n[[subject]]\nname = \"Site A\"\n[[subject]]\nname = \"Site B\"\n",
        bytes.len(),
        sha256(&bytes).to_hex()
    );
    let registry_path = root.join("registries/sources/synthetic.toml");
    std::fs::write(&registry_path, &registry).unwrap();
    let mut rules =
        record::parse_rules(include_str!("../../../forecasts/fy2026/rules.toml")).unwrap();
    rules.issuer = "synthetic".into();
    rules.targets.truncate(1);
    rules.targets[0].outcome = Outcome::QuarterQtdNowcast;
    rules
        .baselines
        .retain(|baseline| baseline.target == rules.targets[0].id);
    for baseline in &mut rules.baselines {
        if matches!(baseline.kind, BaselineKind::Persistence { .. }) {
            baseline.kind = BaselineKind::Persistence {
                pool_from: Quarter { year: 2030, q: 1 },
                pool_through: Quarter { year: 2030, q: 2 },
                point: Quarter { year: 2030, q: 3 },
            };
        }
    }
    rules.dates = record::RecordDates {
        nowcast_from: parse_utc("2031-01-01T00:00:00Z").unwrap(),
        proof_by: parse_utc("2031-01-19T23:59:59Z").unwrap(),
    };
    rules.nowcast_availability = Some(record::NowcastAvailability {
        earliest_release_utc: parse_utc("2031-01-20T00:00:00Z").unwrap(),
        basis: "Synthetic preliminary announcement deadline, prospectively declared".into(),
    });
    rules.sites = ["Site A", "Site B"]
        .into_iter()
        .map(|name| record::RulesSite {
            name: name.into(),
            status: SiteStatus::Live,
            locator: "synthetic source".into(),
            reason: None,
        })
        .collect();
    let mut frozen = manifest(vec![input(
        "prior.txt",
        b"synthetic prior information",
        "2030-01-01",
    )]);
    frozen.record_id = rules.record_id.clone();
    frozen.information_cutoff_utc = parse_utc("2031-01-05T00:00:00Z").unwrap();
    let proof = parse_utc("2031-01-06T00:00:00Z").unwrap();
    let as_of = parse_utc("2031-02-01T00:00:00Z").unwrap();
    let resolved = resolve_nowcast(&root, &rules, &frozen, as_of, proof).unwrap();
    assert_eq!(
        number(&resolved.outcomes[0].value),
        Some(Rat::from_integer(53))
    );
    assert!(matches!(
        resolved.outcomes[1].value,
        Availability::Unavailable(_)
    ));
    assert!(resolved.evidence_json.contains("Original.xlsx:QTD!B5"));
    assert!(resolved.evidence_json.contains(&sha256(&bytes).to_hex()));
    assert!(
        resolved
            .evidence_json
            .contains("\"role\":\"nowcast_publication_boundary\"")
    );
    assert!(
        resolved
            .evidence_json
            .contains("\"role\":\"declared_earliest_outcome_release\"")
    );
    let forecasts = ["Site A", "Site B"]
        .into_iter()
        .map(|site| record::ForecastRow {
            site: site.into(),
            target: rules.targets[0].id.clone(),
            point: Rat::from_integer(45),
            lo: Rat::from_integer(40),
            hi: Rat::from_integer(50),
        })
        .collect::<Vec<_>>();
    let scored = record::scoring::paired::assess(
        &rules,
        &forecasts,
        &resolved.outcomes,
        &resolved.baselines,
    )
    .unwrap();
    assert_eq!(scored.targets[0].n_live, 2);
    assert_eq!(scored.targets[0].n_resolved, 1);
    assert_eq!(scored.targets[0].n_unresolved, 1);
    assert_eq!(
        scored.members[0].forecast_score.unwrap().interval_score,
        Rat::from_integer(40)
    );
    assert!(scored.members[1].forecast_score.is_none());
    assert_eq!(
        resolve(&root, &rules, &frozen, as_of).err().unwrap().code,
        "FMINE-REF-206"
    );
    for upper in [
        frozen.information_cutoff_utc,
        parse_utc("2031-01-10T00:00:00Z").unwrap(),
        parse_utc("2031-01-20T00:00:00Z").unwrap(),
    ] {
        assert_eq!(
            resolve_nowcast(&root, &rules, &frozen, as_of, upper)
                .err()
                .unwrap()
                .code,
            "FMINE-REF-206"
        );
    }
    let mut mislabeled = frozen.clone();
    mislabeled.label = Label::Forecast;
    assert_eq!(
        resolve_nowcast(&root, &rules, &mislabeled, as_of, proof)
            .err()
            .unwrap()
            .code,
        "FMINE-REF-206"
    );
    for (edited, code) in [
        (
            registry
                .replace("published_at = \"2031-01-10\"\n", "")
                .replace(
                    "published_at_basis = \"FACT: synthetic original release\"\n",
                    "",
                ),
            "FMINE-REF-108",
        ),
        (
            registry.replace(
                "FACT: synthetic original release",
                "INFERENCE: later retrieval",
            ),
            "FMINE-REF-108",
        ),
        (
            registry.replace("quarter = \"2030Q4\"", "quarter = \"2031Q4\""),
            "FMINE-REF-208",
        ),
    ] {
        std::fs::write(&registry_path, edited).unwrap();
        assert_eq!(
            resolve_nowcast(&root, &rules, &frozen, as_of, proof)
                .err()
                .unwrap()
                .code,
            code
        );
    }
    let preliminary = format!(
        "{registry}\n[[html]]\nfile = \"preliminary.html\"\nrelease = \"2030Q4\"\nurl = \"https://example.invalid/preliminary.html\"\nurl_basis = \"W1 table\"\npublished_at = \"2031-01-06\"\npublished_at_basis = \"FACT: synthetic preliminary production announcement\"\nbytes = 1\nsha256 = \"{}\"\n",
        "e".repeat(64)
    );
    std::fs::write(&registry_path, preliminary).unwrap();
    assert_eq!(
        resolve_nowcast(&root, &rules, &frozen, as_of, proof)
            .err()
            .unwrap()
            .code,
        "FMINE-REF-206",
        "same-day publication is not an intraday nonpublication proof"
    );
    std::fs::write(
        &registry_path,
        registry.replace("corpus_dir = \"corpus\"", "corpus_dir = \"unavailable\""),
    )
    .unwrap();
    let missing = resolve_nowcast(&root, &rules, &frozen, as_of, proof).unwrap();
    let scored =
        record::scoring::paired::assess(&rules, &forecasts, &missing.outcomes, &missing.baselines)
            .unwrap();
    assert_eq!(scored.targets[0].n_live, 2);
    assert_eq!(scored.targets[0].n_resolved, 0);
    assert_eq!(scored.targets[0].n_unresolved, 2);
}
