use super::*;
use fmine_calib::record::Outcome;
use fmine_io::xlsx::{
    MinimalCell, MinimalSheet, MinimalStyles, Workbook, build_minimal_xlsx_styled,
};

const CUT: &str = "2030-10-03T00:00:00Z";

#[test]
fn source_specific_retrieval_controls_the_information_cut_without_retiming_history() {
    let (registry, sources) = fixture(|_, _| {});
    let registry = registry.replace("2030-10-02T10:00:00Z/10:01:00Z", "2030-08-01T00:00:00Z");
    let inject = |time: &str| {
        registry.replace(
            "file = \"Synthetic_Q3.xlsx\"",
            &format!("file = \"Synthetic_Q3.xlsx\"\nretrieved_utc = \"{time}\""),
        )
    };
    let report = run(&inject("2030-10-02T10:00:00Z/10:01:00Z"), sources.clone()).unwrap();
    assert_eq!(report.sources[0].retrieved_utc, "2030-08-01T00:00:00Z");
    assert_eq!(report.sources[1].retrieved_utc, "2030-08-01T00:00:00Z");
    assert_eq!(
        report.sources[2].retrieved_utc,
        "2030-10-02T10:00:00Z/10:01:00Z"
    );
    assert_eq!(report.sources[2].available_by_utc, "2030-10-02T10:01:00Z");
    for bad in ["2030-09-30T23:59:59Z", "2030-10-03T00:00:01Z"] {
        assert_eq!(
            run(&inject(bad), sources.clone()).unwrap_err().code,
            "FMINE-REF-108"
        );
    }
    let earlier = run(&inject("2030-10-02T10:00:00Z"), sources).unwrap();
    assert_eq!(earlier.candidate.csv, report.candidate.csv);
    assert_ne!(
        earlier.digest, report.digest,
        "timing evidence remains receipt-bound"
    );
}
const RULES: &str = r#"
rules_id = "synthetic-rules"
record_id = "synthetic-record"
issuer = "synthetic"
alpha = "0.2"
interval_score = "synthetic interval scoring rule"
quantile_estimator = "inverse_ecdf"
rho_low = "0"
rho_high = "0.5"
coverage_level = "0.95"
report = "all declared sites"
calibration_claim_min_n = 35
calibration_claim = "uncalibrated"
nowcast_from_utc = "2030-10-01T00:00:00Z"
proof_by_utc = "2030-12-31T23:59:59Z"
outcome_vintage = "original only"
excluded_rows = "no aggregate rows"

[[target]]
id = "production"
quantity = "100% gold production"
scored_quantity = "Q4 implied production"
field = "au_prod_100_koz"
outcome = "fy_minus_9m"
[[target]]
id = "unit_cost"
quantity = "AISC per attributable ounce sold"
scored_quantity = "printed Q4 AISC"
field = "aisc_usd_per_oz"
outcome = "q4_qtd"

[[basis_rule]]
id = "ownership_change"
rule = "no implicit conversion"

[[baseline]]
id = "run_rate_persistence"
target = "production"
rule = "consecutive positive quarterly ratios"
source = "invented workbooks"
pool_from = "2030Q1"
pool_through = "2030Q2"
point_quarter = "2030Q3"
[[baseline]]
id = "run_rate_persistence"
target = "unit_cost"
rule = "consecutive positive quarterly ratios"
source = "invented workbooks"
pool_from = "2030Q1"
pool_through = "2030Q2"
point_quarter = "2030Q3"

[[site]]
name = "Site A"
status = "live"
locator = "synthetic:QTD!A3"
[[site]]
name = "Site B"
status = "live"
locator = "synthetic:QTD!A4"
[[site]]
name = "Retired Site"
status = "not_published"
locator = "synthetic:QTD!A5"
reason = "invented closed site remains in the universe"
"#;

fn sheet(q: u8) -> MinimalSheet {
    let text = |s: &str| MinimalCell::Text(s.into());
    let (production, cost) = match q {
        1 => ([50.0, 100.0], [1000.0, 2000.0]),
        2 => ([100.0, 300.0], [1200.0, 2200.0]),
        _ => ([10.0, 40.0], [1300.0, 2300.0]),
    };
    MinimalSheet {
        name: "QTD".into(),
        hidden: false,
        cells: vec![
            ("A1".into(), text("For the three months ended")),
            ("B1".into(), MinimalCell::Number(2030.0)),
            ("B2".into(), text("Gold produced (000s oz, 100%)")),
            ("C2".into(), text("All-in sustaining costs ($/oz)")),
            ("A3".into(), text("Site A (50%)")),
            ("B3".into(), MinimalCell::Number(production[0])),
            ("C3".into(), MinimalCell::Number(cost[0])),
            ("A4".into(), text("Site B (75%)")),
            ("B4".into(), MinimalCell::Number(production[1])),
            ("C4".into(), MinimalCell::Number(cost[1])),
        ],
    }
}

fn fixture(edit: impl Fn(u8, &mut MinimalSheet)) -> (String, Vec<LoadedSource>) {
    fixture_quarters(
        ["2030Q1", "2030Q2", "2030Q3"],
        "2030-10-02T10:00:00Z/10:01:00Z",
        false,
        edit,
    )
}

fn fixture_quarters<const N: usize>(
    quarters: [&str; N],
    retrieval: &str,
    include_q1_ytd: bool,
    edit: impl Fn(u8, &mut MinimalSheet),
) -> (String, Vec<LoadedSource>) {
    let mut registry = format!(
        "schema = \"fmine.sources.v1\"\nissuer = \"synthetic\"\ncorpus_dir = \"invented\"\n\
         retrieved_utc = \"{retrieval}\"\nurl_prefix = \"https://example.invalid/\"\n",
    );
    let mut sources = Vec::new();
    for (index, quarter) in quarters.into_iter().enumerate() {
        let q = u8::try_from(index + 1).unwrap();
        let file_name = format!("Synthetic_Q{q}.xlsx");
        let quarter = quarter.to_string();
        let mut s = sheet(q);
        edit(q, &mut s);
        replace_cell(
            &mut s,
            "B1",
            MinimalCell::Number(f64::from(Quarter::parse(&quarter).unwrap().year)),
        );
        let mut sheets = vec![s];
        if include_q1_ytd && quarter.ends_with("Q1") {
            let mut ytd = sheets[0].clone();
            ytd.name = "YTD".into();
            replace_cell(&mut ytd, "B3", MinimalCell::Number(999.0));
            replace_cell(&mut ytd, "C3", MinimalCell::Number(888.0));
            sheets.push(ytd);
        }
        let bytes = build_minimal_xlsx_styled(
            &sheets,
            Some(&MinimalStyles {
                num_fmts: vec![],
                xfs: vec![0, 1, 2],
            }),
        );
        let workbook = Workbook::from_bytes(format!("invented/{file_name}"), &bytes).unwrap();
        registry.push_str(&format!(
            "\n[[source]]\nfile = \"{file_name}\"\nkind = \"mine_stats\"\nquarter = \"{quarter}\"\n\
             path = \"{file_name}\"\nurl_basis = \"fetched and verified 2030-10-02\"\nbytes = {}\nsha256 = \"{}\"\n",
            bytes.len(),
            sha256(&bytes)
        ));
        sources.push(LoadedSource {
            file_name,
            kind: SourceKind::MineStats,
            quarter,
            url: "https://example.invalid/synthetic".into(),
            url_basis: "fetched and verified 2030-10-02".into(),
            bytes: bytes.len() as u64,
            census: workbook.cell_census(),
            workbook,
        });
    }
    registry.push_str("\n[[subject]]\nname = \"Site A\"\n[[subject]]\nname = \"Site B\"\n");
    (registry, sources)
}

#[test]
fn seasonal_candidate_retains_off_season_original_sources_and_binds_their_changes() {
    let rules = RULES
        .replace("pool_from = \"2030Q1\"", "pool_from = \"2029Q1\"")
        .replace("pool_through = \"2030Q2\"", "pool_through = \"2029Q4\"");
    let fixture = |first_value| {
        fixture_quarters(
            ["2029Q1", "2029Q2", "2029Q3", "2029Q4", "2030Q3"],
            "2030-10-02T10:00:00Z/10:01:00Z",
            false,
            |q, sheet| {
                let production = match q {
                    1 => Some([first_value, 100.0]),
                    3 => Some([100.0, 200.0]),
                    4 => Some([125.0, 100.0]),
                    _ => None,
                };
                if let Some([a, b]) = production {
                    replace_cell(sheet, "B3", MinimalCell::Number(a));
                    replace_cell(sheet, "B4", MinimalCell::Number(b));
                }
            },
        )
    };
    let build = |registry: &str, sources, model| {
        let mut prepared = prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap();
        prepared.model = model;
        finish(prepared, sources, 2)
    };
    let (registry, sources) = fixture(50.0);
    let report = build(
        &registry,
        sources.clone(),
        CandidateModel::SeasonalQuarterlyRatio,
    )
    .unwrap();
    assert_eq!(
        report.candidate.model_id,
        "seasonal-quarterly-ratio-empirical-v1"
    );
    assert_eq!(report.sources.len(), 5);
    assert_eq!(report.observations.len(), 20);
    assert!(report.observations.iter().all(|row| row.claim.is_some()));
    let pool = &report.candidate.pools[0];
    assert_eq!(
        pool.changes,
        vec![Rat::new(5, 4).unwrap(), Rat::new(1, 2).unwrap()]
    );
    assert_eq!(pool.off_season_pairs.len(), 4);
    assert_eq!(pool.seasonal_destination_quarter, Some(4));
    assert_eq!(report.candidate.exact_rows[0].point, Rat::from_integer(5));
    assert_eq!(report.candidate.exact_rows[0].hi, Rat::new(25, 2).unwrap());
    let baseline = build(
        &registry,
        sources.clone(),
        CandidateModel::PooledQuarterlyRatio,
    )
    .unwrap();
    assert_eq!(report.sources, baseline.sources);
    assert_ne!(report.candidate.csv, baseline.candidate.csv);
    assert_ne!(report.digest, baseline.digest);
    let (changed_registry, changed_sources) = fixture(75.0);
    let changed = build(
        &changed_registry,
        changed_sources,
        CandidateModel::SeasonalQuarterlyRatio,
    )
    .unwrap();
    assert_eq!(changed.candidate.csv, report.candidate.csv);
    assert_ne!(
        changed.digest, report.digest,
        "off-season evidence stays receipt-bound"
    );
    assert_ne!(changed.sources[0].sha256, report.sources[0].sha256);
    let missing = sources.into_iter().skip(1).collect();
    assert!(build(&registry, missing, CandidateModel::SeasonalQuarterlyRatio).is_err());
}

#[test]
fn seasonal_model_identity_changes_receipt_even_when_the_numeric_forecast_is_identical() {
    let rules = RULES
        .replace("pool_from = \"2030Q1\"", "pool_from = \"2029Q3\"")
        .replace("pool_through = \"2030Q2\"", "pool_through = \"2029Q4\"");
    let (registry, sources) = fixture_quarters(
        ["2029Q3", "2029Q4", "2030Q3"],
        "2030-10-02T10:00:00Z/10:01:00Z",
        false,
        |_, _| {},
    );
    let default = finish(
        prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
        sources.clone(),
        2,
    )
    .unwrap();
    let mut prepared = prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap();
    prepared.model = CandidateModel::SeasonalQuarterlyRatio;
    let seasonal = finish(prepared, sources, 2).unwrap();
    assert_eq!(seasonal.candidate.csv, default.candidate.csv);
    assert_eq!(seasonal.sources, default.sources);
    assert_ne!(seasonal.digest, default.digest);
}

#[test]
fn quarterly_candidates_bind_following_q1_and_q2_to_original_sources_for_all_five_metrics() {
    for (quarters, retrieval, cut, outcome, end) in [
        (
            ["2030Q2", "2030Q3", "2030Q4"],
            "2031-01-02T00:00:00Z",
            "2031-01-03T00:00:00Z",
            "2031Q1",
            "2031-04-01T00:00:00Z",
        ),
        (
            ["2030Q3", "2030Q4", "2031Q1"],
            "2031-04-02T00:00:00Z",
            "2031-04-03T00:00:00Z",
            "2031Q2",
            "2031-07-01T00:00:00Z",
        ),
    ] {
        for copper in [false, true] {
            let legacy = if copper { copper_rules() } else { RULES.into() };
            let rules = legacy
                .replace("fy_minus_9m", "quarter_qtd")
                .replace("q4_qtd", "quarter_qtd")
                .replace(
                    "pool_from = \"2030Q1\"",
                    &format!("pool_from = \"{}\"", quarters[0]),
                )
                .replace(
                    "pool_through = \"2030Q2\"",
                    &format!("pool_through = \"{}\"", quarters[1]),
                )
                .replace(
                    "point_quarter = \"2030Q3\"",
                    &format!("point_quarter = \"{}\"", quarters[2]),
                );
            let (registry, sources) = fixture_quarters(quarters, retrieval, true, |q, s| {
                if copper {
                    copper_sheet(q, s);
                }
            });
            let report = finish(
                prepare(rules.as_bytes(), registry.as_bytes(), cut).unwrap(),
                sources,
                2,
            )
            .unwrap();
            assert_eq!(report.rules.outcome_quarter().unwrap().to_string(), outcome);
            assert_eq!(
                report
                    .sources
                    .iter()
                    .map(|s| s.release.as_str())
                    .collect::<Vec<_>>(),
                quarters
            );
            assert!(
                report
                    .candidate
                    .pools
                    .iter()
                    .all(|p| p.point_quarter.to_string() == quarters[2])
            );
            assert_eq!(
                report.candidate.exact_rows.len(),
                if copper { 6 } else { 4 }
            );
            for observation in &report.observations {
                assert!(
                    observation
                        .claim
                        .as_ref()
                        .unwrap()
                        .locator
                        .contains(":QTD!")
                );
                assert!(quarters.contains(&observation.quarter.to_string().as_str()));
            }
            assert_eq!(
                prepare(rules.as_bytes(), registry.as_bytes(), end)
                    .err()
                    .unwrap()
                    .code,
                "FMINE-REF-206"
            );
            let mixed = rules.replacen("outcome = \"quarter_qtd\"", "outcome = \"fy_minus_9m\"", 1);
            assert_eq!(
                prepare(mixed.as_bytes(), registry.as_bytes(), cut)
                    .err()
                    .unwrap()
                    .code,
                "FMINE-REF-107"
            );
            if quarters[2].ends_with("Q1") {
                let (registry, sources) = fixture_quarters(quarters, retrieval, false, |q, s| {
                    if copper {
                        copper_sheet(q, s);
                    }
                    if q == 3 {
                        s.name = "YTD".into();
                    }
                });
                assert!(
                    finish(
                        prepare(rules.as_bytes(), registry.as_bytes(), cut).unwrap(),
                        sources,
                        2
                    )
                    .is_err(),
                    "a Q1 YTD sheet cannot replace the declared QTD persistence point"
                );
            }
        }
    }
}

fn run(registry: &str, sources: Vec<LoadedSource>) -> Result<PublicCandidate> {
    finish(
        prepare(RULES.as_bytes(), registry.as_bytes(), CUT)?,
        sources,
        2,
    )
}

fn replace_cell(sheet: &mut MinimalSheet, cell: &str, value: MinimalCell) {
    sheet
        .cells
        .iter_mut()
        .find(|(name, _)| name == cell)
        .unwrap()
        .1 = value;
}

fn capex_rules() -> String {
    let mut rules = RULES.split("[[target]]").next().unwrap().to_string();
    for field in [
        "capex_usd_m",
        "capex_sustaining_usd_m",
        "capex_projects_usd_m",
    ] {
        rules.push_str(&format!(
            "\n[[target]]\nid = \"{field}\"\nquantity = \"printed capital scope\"\nscored_quantity = \"original quarterly USD millions\"\nfield = \"{field}\"\noutcome = \"quarter_qtd\"\n\
             [[baseline]]\nid = \"run_rate_persistence\"\ntarget = \"{field}\"\nrule = \"positive adjacent ratios\"\nsource = \"invented capital workbooks\"\npool_from = \"2030Q1\"\npool_through = \"2030Q2\"\npoint_quarter = \"2030Q3\"\n"
        ));
    }
    for site in ["Site A", "Site B"] {
        rules.push_str(&format!(
            "\n[[site]]\nname = \"{site}\"\nstatus = \"live\"\nlocator = \"synthetic:Minestats1\"\n"
        ));
    }
    rules
}

fn capex_sheet(q: u8, sheet: &mut MinimalSheet) {
    let text = |value: &str| MinimalCell::Text(value.into());
    let amount = |value: f64| {
        if value.fract() == 0.0 {
            MinimalCell::Number(value)
        } else {
            // Fractional public values require explicit displayed precision.
            MinimalCell::Styled {
                raw: value.to_string(),
                xf: 2,
            }
        }
    };
    let (sustaining, projects, total) = match q {
        1 => ([10.0, 20.0], [30.0, 40.0], [40.0, 60.0]),
        2 => ([20.0, 80.0], [90.0, 80.0], [110.0, 160.0]),
        _ => ([-1.25, 2.0], [0.0, 5.0], [-1.25, 7.0]),
    };
    sheet.name = "Minestats1".into();
    sheet.cells = vec![
        ("B1".into(), MinimalCell::Number(2030.0)),
        ("B2".into(), text("Site A (50%)")),
        ("C2".into(), text("Site B (75%)")),
        ("A3".into(), text("For the three months ended")),
        ("B3".into(), MinimalCell::Number(2030.0)),
        ("C3".into(), MinimalCell::Number(2030.0)),
        ("A4".into(), text("Capital expenditures ($ millions)")),
        ("A5".into(), text("Minesite sustaining")),
        ("B5".into(), amount(sustaining[0])),
        ("C5".into(), MinimalCell::Number(sustaining[1])),
        ("A6".into(), text("Projects")),
        ("B6".into(), MinimalCell::Number(projects[0])),
        ("C6".into(), MinimalCell::Number(projects[1])),
        ("A7".into(), text("Total capital expenditures ($ millions)")),
        ("B7".into(), amount(total[0])),
        ("C7".into(), MinimalCell::Number(total[1])),
    ];
}

#[test]
fn capex_candidates_bind_three_quarterly_scopes_with_signed_and_zero_points() {
    let rules = capex_rules();
    let (registry, sources) = fixture(capex_sheet);
    let report = finish(
        prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
        sources,
        2,
    )
    .unwrap();
    assert_eq!(report.candidate.exact_rows.len(), 6);
    for (target, lo, hi) in [
        (
            "capex_usd_m",
            Rat::new(-55, 16).unwrap(),
            Rat::new(-10, 3).unwrap(),
        ),
        (
            "capex_sustaining_usd_m",
            Rat::from_integer(-5),
            Rat::new(-5, 2).unwrap(),
        ),
        (
            "capex_projects_usd_m",
            Rat::from_integer(0),
            Rat::from_integer(0),
        ),
    ] {
        let row = report
            .candidate
            .exact_rows
            .iter()
            .find(|row| row.site == "Site A" && row.target == target)
            .unwrap();
        assert_eq!((row.lo, row.hi), (lo, hi));
        let metric = TargetMetric::from_target(
            report
                .rules
                .targets
                .iter()
                .find(|t| t.id == target)
                .unwrap(),
        )
        .unwrap();
        let observations = report
            .observations
            .iter()
            .filter(|row| row.target == target)
            .collect::<Vec<_>>();
        assert_eq!(observations.len(), 6);
        for observation in observations {
            let claim = observation.claim.as_ref().unwrap();
            assert_eq!(claim.key.line.label, metric.source_line());
            assert_eq!(claim.key.unit, "usd_m");
            assert_eq!(
                claim.key.reporting_vintage.release,
                observation.quarter.to_string()
            );
            assert_eq!(claim.key.reporting_vintage.file_sha256, observation.sha256);
            assert!(claim.locator.contains(":Minestats1!"));
        }
    }
    assert!(
        report
            .candidate
            .csv
            .contains("Site A,capex_usd_m,-3.33,-3.44,-3.33,true")
    );
    assert!(
        report
            .candidate
            .csv
            .contains("Site A,capex_projects_usd_m,0.00,0.00,0.00,true")
    );
    assert_eq!(
        record::parse_forecasts(report.candidate.csv.as_bytes(), &report.rules).unwrap(),
        report.candidate.serialized_rows
    );
    let (changed_registry, changed_sources) = fixture(|q, sheet| {
        capex_sheet(q, sheet);
        if q == 3 {
            replace_cell(sheet, "B7", MinimalCell::Number(-2.0));
        }
    });
    let changed = finish(
        prepare(rules.as_bytes(), changed_registry.as_bytes(), CUT).unwrap(),
        changed_sources,
        2,
    )
    .unwrap();
    assert_ne!(report.digest, changed.digest);
    assert_ne!(report.candidate.csv, changed.candidate.csv);
}

#[test]
fn capex_candidates_refuse_printed_ownership_drift_hidden_by_a_registry_correction() {
    let rules = capex_rules();
    for point_share in ["50%", "75%"] {
        let (mut registry, sources) = fixture(|q, sheet| {
            capex_sheet(q, sheet);
            if q == 3 {
                replace_cell(
                    sheet,
                    "B2",
                    MinimalCell::Text(format!("Site A ({point_share})")),
                );
            }
        });
        registry.push_str(
            "\n[[printed_share_correction]]\nsubject = \"Site A\"\nprinted = \"50\"\nnum = 3\nden = 4\nevidence = \"DESIGN: invented correction from 50% to 75%\"\n",
        );
        let candidate = finish(
            prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
            sources,
            2,
        );
        if point_share == "50%" {
            let candidate = candidate.unwrap();
            assert_eq!(candidate.candidate.exact_rows.len(), 6);
            assert!(
                candidate
                    .observations
                    .iter()
                    .filter(|row| row.site == "Site A")
                    .all(|row| {
                        let claim = row.claim.as_ref().unwrap();
                        SeriesOwnershipBasis::from(claim.key.ownership_basis)
                            != SeriesOwnershipBasis::from(claim.printed_basis)
                    })
            );
        } else {
            let refusal = candidate.unwrap_err();
            assert_eq!(refusal.code, RefusalCode::BasisMismatch105.as_str());
            assert!(
                refusal
                    .what
                    .contains("Site A capex_usd_m has changing ownership")
            );
        }
    }
}

#[test]
fn capex_candidates_refuse_wrong_scope_period_units_ownership_and_status_zeros() {
    let rules = capex_rules();
    for defect in 0..7 {
        let (registry, sources) = fixture(|q, sheet| {
            capex_sheet(q, sheet);
            if q != 3 {
                return;
            }
            match defect {
                0 => replace_cell(
                    sheet,
                    "A7",
                    MinimalCell::Text("Adjusted capital expenditures ($ millions)".into()),
                ),
                1 => replace_cell(
                    sheet,
                    "A3",
                    MinimalCell::Text("For the nine months ended".into()),
                ),
                2 => replace_cell(
                    sheet,
                    "A4",
                    MinimalCell::Text("Capital expenditures (CAD millions)".into()),
                ),
                3 => replace_cell(sheet, "B2", MinimalCell::Text("Site A".into())),
                4 => replace_cell(sheet, "B2", MinimalCell::Text("Site A (60%)".into())),
                5 => replace_cell(sheet, "B7", MinimalCell::Text("—".into())),
                _ => {
                    for cell in ["B5", "B6", "B7"] {
                        replace_cell(sheet, cell, MinimalCell::Number(0.0));
                    }
                }
            }
        });
        let mut prepared = prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap();
        if defect == 6 {
            prepared.profile.subject_statuses.push(key::SubjectStatus {
                subject: "Site A".into(),
                kind: key::StatusKind::Withheld,
                first: (2030, 7),
                last: Some((2030, 9)),
                evidence: "DESIGN: invented withheld quarter".into(),
            });
        }
        assert!(finish(prepared, sources, 2).is_err(), "defect {defect}");
    }
}

fn signed_capex_history(q: u8, sheet: &mut MinimalSheet) {
    capex_sheet(q, sheet);
    let (a, b) = match q {
        1 => (-10.0, 0.0),
        2 => (0.0, -20.0),
        _ => (0.0, -40.0),
    };
    // Total remains the sum of the two independently named capital scopes.
    for (row, scale) in [(5, 1.0), (6, 2.0), (7, 3.0)] {
        replace_cell(sheet, &format!("B{row}"), MinimalCell::Number(a * scale));
        replace_cell(sheet, &format!("C{row}"), MinimalCell::Number(b * scale));
    }
}

#[test]
fn additive_candidates_retain_signed_original_capex_histories_and_scope_specific_widths() {
    let rules = capex_rules();
    let (registry, sources) = fixture(signed_capex_history);
    let mut prepared = prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap();
    prepared.model = CandidateModel::PooledQuarterlyChange;
    let report = finish(prepared, sources.clone(), 2).unwrap();
    assert_eq!(
        report.candidate.model_id,
        "pooled-quarterly-change-empirical-v1"
    );
    assert_eq!(report.observations.len(), 18);
    assert!(report.observations.iter().all(|row| row.reason.is_none()));
    for (target, scale) in [
        ("capex_sustaining_usd_m", 1),
        ("capex_projects_usd_m", 2),
        ("capex_usd_m", 3),
    ] {
        let pool = report
            .candidate
            .pools
            .iter()
            .find(|p| p.target == target)
            .unwrap();
        assert_eq!(
            pool.kind,
            fmine_calib::record::candidate::ChangeKind::Additive
        );
        assert_eq!(
            pool.changes,
            [
                Rat::from_integer(10 * scale),
                Rat::from_integer(-20 * scale)
            ]
        );
        assert!(pool.excluded_pairs.is_empty());
        for (site, expected) in [("Site A", (-20, -20, 10)), ("Site B", (-60, -60, -30))] {
            let row = report
                .candidate
                .exact_rows
                .iter()
                .find(|r| r.site == site && r.target == target)
                .unwrap();
            assert_eq!(
                (row.lo, row.point, row.hi),
                (
                    Rat::from_integer(expected.0 * scale),
                    Rat::from_integer(expected.1 * scale),
                    Rat::from_integer(expected.2 * scale),
                )
            );
        }
        for observation in report
            .observations
            .iter()
            .filter(|row| row.target == target)
        {
            let claim = observation.claim.as_ref().unwrap();
            assert_eq!(claim.key.unit, "usd_m");
            assert_eq!(
                claim.key.reporting_vintage.release,
                observation.quarter.to_string()
            );
            assert_eq!(claim.key.reporting_vintage.file_sha256, observation.sha256);
            assert!(matches!(
                &claim.claim.value,
                PublicValue::Number {
                    under_status: None,
                    ..
                }
            ));
        }
    }
    assert_eq!(
        record::parse_forecasts(report.candidate.csv.as_bytes(), &report.rules).unwrap(),
        report.candidate.serialized_rows
    );
    assert!(
        finish(
            prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
            sources,
            2
        )
        .unwrap_err()
        .what
        .contains("no positive adjacent-quarter ratio")
    );
}

#[test]
fn additive_history_checks_ownership_and_status_on_previously_excluded_negative_and_zero_values() {
    let rules = capex_rules();
    for cell in ["B2", "C2"] {
        let (registry, sources) = fixture(|q, sheet| {
            signed_capex_history(q, sheet);
            if q == 1 {
                replace_cell(
                    sheet,
                    cell,
                    MinimalCell::Text(
                        if cell == "B2" {
                            "Site A (60%)"
                        } else {
                            "Site B (80%)"
                        }
                        .into(),
                    ),
                );
            }
        });
        let mut prepared = prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap();
        prepared.model = CandidateModel::PooledQuarterlyChange;
        let error = finish(prepared, sources, 2).unwrap_err();
        assert_eq!(error.code, RefusalCode::BasisMismatch105.as_str());
        assert!(error.what.contains("changing ownership"));
    }
    for kind in [
        key::StatusKind::Withheld,
        key::StatusKind::Disposed,
        key::StatusKind::CareAndMaintenance,
    ] {
        let (registry, sources) = fixture(signed_capex_history);
        let mut prepared = prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap();
        prepared.model = CandidateModel::PooledQuarterlyChange;
        prepared.profile.subject_statuses.push(key::SubjectStatus {
            subject: "Site B".into(),
            kind,
            first: (2030, 1),
            last: Some((2030, 3)),
            evidence: "DESIGN: invented unavailable historical quarter".into(),
        });
        let error = finish(prepared, sources, 2).unwrap_err();
        assert_eq!(error.code, RefusalCode::BasisMismatch105.as_str());
        assert!(error.what.contains("status"));
    }
}

#[test]
fn additive_zero_production_points_keep_original_numeric_claims_for_both_metals() {
    for (field, header, unit) in [
        ("au_prod_100_koz", "Gold produced (000s oz, 100%)", "koz"),
        ("cu_prod_100_kt", "Copper produced (kt 100%)", "kt"),
    ] {
        let rules = RULES.replace("au_prod_100_koz", field);
        let (registry, sources) = fixture(|q, sheet| {
            replace_cell(sheet, "B2", MinimalCell::Text(header.into()));
            if q == 3 {
                replace_cell(sheet, "B3", MinimalCell::Number(0.0));
                replace_cell(sheet, "B4", MinimalCell::Number(0.0));
            }
        });
        let mut prepared = prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap();
        prepared.model = CandidateModel::PooledQuarterlyChange;
        let report = finish(prepared, sources.clone(), 2).unwrap();
        for row in report
            .candidate
            .exact_rows
            .iter()
            .filter(|r| r.target == "production")
        {
            // The two original Q1->Q2 changes are 100-50 and 300-100, independent of the model.
            assert_eq!(
                (row.lo, row.point, row.hi),
                (
                    Rat::from_integer(50),
                    Rat::from_integer(50),
                    Rat::from_integer(200)
                )
            );
        }
        for row in report
            .observations
            .iter()
            .filter(|r| r.target == "production" && r.role == "point")
        {
            assert_eq!(row.value, Some(Rat::from_integer(0)));
            assert!(row.reason.is_none());
            let source = row.claim.as_ref().unwrap();
            assert_eq!(source.key.unit, unit);
            assert_eq!(source.key.ownership_basis, OwnershipBasis::Consolidated100);
            assert_eq!(source.key.reporting_vintage.file_sha256, row.sha256);
            assert!(matches!(
                source.claim.value,
                PublicValue::Number {
                    under_status: None,
                    ..
                }
            ));
        }
        let prepared = prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap();
        assert!(finish(prepared, sources, 2).is_err());
    }
}

#[test]
fn additive_zero_production_points_do_not_launder_statuses_placeholders_or_negative_values() {
    for kind in [
        key::StatusKind::Withheld,
        key::StatusKind::Disposed,
        key::StatusKind::CareAndMaintenance,
    ] {
        let (registry, sources) = fixture(|q, sheet| {
            if q == 3 {
                replace_cell(sheet, "B3", MinimalCell::Number(0.0));
            }
        });
        let mut prepared = prepare(RULES.as_bytes(), registry.as_bytes(), CUT).unwrap();
        prepared.model = CandidateModel::PooledQuarterlyChange;
        prepared.profile.subject_statuses.push(key::SubjectStatus {
            subject: "Site A".into(),
            kind,
            first: (2030, 7),
            last: Some((2030, 9)),
            evidence: "DESIGN: invented unavailable point-quarter production".into(),
        });
        let error = finish(prepared, sources, 2).unwrap_err();
        assert_eq!(error.code, RefusalCode::BasisMismatch105.as_str());
        assert!(error.what.contains("status"));
    }
    for cell in [
        MinimalCell::Text("—".into()),
        MinimalCell::Text("n/a".into()),
        MinimalCell::Number(-1.0),
    ] {
        let (registry, sources) = fixture(|q, sheet| {
            if q == 3 {
                replace_cell(sheet, "B3", cell.clone());
            }
        });
        let mut prepared = prepare(RULES.as_bytes(), registry.as_bytes(), CUT).unwrap();
        prepared.model = CandidateModel::PooledQuarterlyChange;
        assert!(finish(prepared, sources, 2).is_err());
    }
}

#[test]
fn additive_cost_candidates_keep_zero_and_signed_history_without_relabelling_it_excluded() {
    for (field, header, unit) in [
        (
            "aisc_usd_per_oz",
            "All-in sustaining costs ($/oz)",
            "usd_per_oz",
        ),
        ("tcc_usd_per_oz", "Total cash costs ($/oz)", "usd_per_oz"),
        ("c1_usd_per_lb", "C1 cash costs ($/lb)", "usd_per_lb"),
        (
            "aisc_usd_per_lb",
            "All-in sustaining costs ($/lb)",
            "usd_per_lb",
        ),
    ] {
        let rules = RULES.replace("aisc_usd_per_oz", field);
        let (registry, sources) = fixture(|q, sheet| {
            replace_cell(sheet, "C2", MinimalCell::Text(header.into()));
            let (a, b) = match q {
                1 => (-10.0, 0.0),
                2 => (0.0, -20.0),
                _ => (0.0, -40.0),
            };
            replace_cell(sheet, "C3", MinimalCell::Number(a));
            replace_cell(sheet, "C4", MinimalCell::Number(b));
        });
        let mut prepared = prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap();
        prepared.model = CandidateModel::PooledQuarterlyChange;
        let report = finish(prepared, sources, 2).unwrap();
        let row = report
            .candidate
            .exact_rows
            .iter()
            .find(|r| r.site == "Site A" && r.target == "unit_cost")
            .unwrap();
        assert_eq!(
            (row.lo, row.point, row.hi),
            (
                Rat::from_integer(-20),
                Rat::from_integer(-20),
                Rat::from_integer(10),
            )
        );
        for row in report
            .observations
            .iter()
            .filter(|r| r.target == "unit_cost")
        {
            assert!(row.reason.is_none());
            assert_eq!(row.claim.as_ref().unwrap().key.unit, unit);
        }
    }
}

fn copper_rules() -> String {
    let mut rules = RULES
        .replace("100% gold production", "100% copper production")
        .replace("au_prod_100_koz", "cu_prod_100_kt")
        .replace(
            "AISC per attributable ounce sold",
            "C1 per attributable pound sold",
        )
        .replace("printed Q4 AISC", "printed Q4 C1")
        .replace("aisc_usd_per_oz", "c1_usd_per_lb");
    rules.push_str(
        r#"
[[target]]
id = "copper_aisc"
quantity = "AISC per attributable copper pound sold"
scored_quantity = "printed Q4 copper AISC"
field = "aisc_usd_per_lb"
outcome = "q4_qtd"
[[baseline]]
id = "run_rate_persistence"
target = "copper_aisc"
rule = "consecutive positive quarterly ratios"
source = "invented copper workbooks"
pool_from = "2030Q1"
pool_through = "2030Q2"
point_quarter = "2030Q3"
"#,
    );
    rules
}

fn copper_sheet(q: u8, sheet: &mut MinimalSheet) {
    replace_cell(
        sheet,
        "B2",
        MinimalCell::Text("Copper produced (kt 100%)".into()),
    );
    replace_cell(
        sheet,
        "C2",
        MinimalCell::Text("C1 cash costs ($/lb)".into()),
    );
    let c1 = [2.0, 4.0, 3.0][usize::from(q - 1)];
    let aisc = [3.0, 6.0, 5.0][usize::from(q - 1)];
    for (row, scale) in [(3, 1.0), (4, 2.0)] {
        replace_cell(sheet, &format!("C{row}"), MinimalCell::Number(scale * c1));
        sheet
            .cells
            .push((format!("D{row}"), MinimalCell::Number(scale * aisc)));
    }
    sheet.cells.push((
        "D2".into(),
        MinimalCell::Text("All-in sustaining costs ($/lb)".into()),
    ));
}

#[test]
fn copper_candidates_keep_kt_and_both_per_pound_costs_in_separate_source_bound_pools() {
    let rules = copper_rules();
    let (registry, sources) = fixture(copper_sheet);
    let report = finish(
        prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
        sources.clone(),
        2,
    )
    .unwrap();
    let rows = &report.candidate.exact_rows;
    assert_eq!(rows.len(), 6);
    for (site, target, expected) in [
        ("Site A", "production", 20),
        ("Site B", "production", 80),
        ("Site A", "unit_cost", 6),
        ("Site B", "unit_cost", 12),
        ("Site A", "copper_aisc", 10),
        ("Site B", "copper_aisc", 20),
    ] {
        assert_eq!(
            rows.iter()
                .find(|r| r.site == site && r.target == target)
                .unwrap()
                .point,
            Rat::from_integer(expected)
        );
    }
    assert_eq!(
        record::parse_forecasts(report.candidate.csv.as_bytes(), &report.rules).unwrap(),
        report.candidate.serialized_rows
    );
    for row in &report.observations {
        let claim = row.claim.as_ref().unwrap();
        assert_eq!(
            claim.key.unit,
            if row.target == "production" {
                "kt"
            } else {
                "usd_per_lb"
            }
        );
        assert_eq!(
            claim.key.line.label,
            match row.target.as_str() {
                "production" => "summary:cu_prod_100_kt",
                "unit_cost" => "summary:c1_usd_per_lb",
                _ => "summary:aisc_usd_per_lb",
            }
        );
        assert_eq!(
            claim.key.ownership_basis == OwnershipBasis::Consolidated100,
            row.target == "production"
        );
    }
    let repeated = finish(
        prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
        sources,
        2,
    )
    .unwrap();
    assert_eq!(report.digest, repeated.digest);
    assert_eq!(report.candidate.csv, repeated.candidate.csv);
}

#[test]
fn gold_tcc_candidates_keep_a_distinct_pool_signed_points_and_original_source_claims() {
    let mut rules = RULES.to_string();
    rules.push_str(
        r#"
[[target]]
id = "cash_cost"
quantity = "total cash costs per attributable ounce sold"
scored_quantity = "printed Q4 total cash costs"
field = "tcc_usd_per_oz"
outcome = "q4_qtd"
[[baseline]]
id = "run_rate_persistence"
target = "cash_cost"
rule = "consecutive positive quarterly ratios"
source = "invented gold workbooks"
pool_from = "2030Q1"
pool_through = "2030Q2"
point_quarter = "2030Q3"
"#,
    );
    let tcc_sheet = |q: u8, sheet: &mut MinimalSheet| {
        sheet.cells.push((
            "D2".into(),
            MinimalCell::Text("Total cash costs ($/oz)".into()),
        ));
        let values = match q {
            1 => [100.0, 100.0],
            2 => [50.0, 200.0],
            _ => [-10.0, 0.0],
        };
        for (row, value) in [(3, values[0]), (4, values[1])] {
            sheet
                .cells
                .push((format!("D{row}"), MinimalCell::Number(value)));
        }
    };
    for quarterly in [false, true] {
        let rules = if quarterly {
            rules
                .replace("fy_minus_9m", "quarter_qtd")
                .replace("q4_qtd", "quarter_qtd")
        } else {
            rules.clone()
        };
        let (registry, sources) = fixture(tcc_sheet);
        let report = finish(
            prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
            sources.clone(),
            2,
        )
        .unwrap();
        assert_eq!(report.candidate.exact_rows.len(), 6);
        for (site, expected) in [("Site A", (-20, -5, -5)), ("Site B", (0, 0, 0))] {
            let row = report
                .candidate
                .exact_rows
                .iter()
                .find(|r| r.site == site && r.target == "cash_cost")
                .unwrap();
            // Independent TCC ratios are 1/2 and 2, distinct from the AISC ratios 11/10 and 6/5.
            assert_eq!(
                (row.lo, row.point, row.hi),
                (
                    Rat::from_integer(expected.0),
                    Rat::from_integer(expected.1),
                    Rat::from_integer(expected.2)
                )
            );
        }
        for observation in report
            .observations
            .iter()
            .filter(|o| o.target == "cash_cost")
        {
            let claim = observation.claim.as_ref().unwrap();
            assert_eq!(claim.key.line.label, "summary:tcc_usd_per_oz");
            assert_eq!(claim.key.unit, "usd_per_oz");
            assert!(claim.locator.contains(":QTD!D"));
            assert!(matches!(
                claim.key.ownership_basis,
                OwnershipBasis::Attributable { .. }
            ));
        }
        assert_eq!(
            record::parse_forecasts(report.candidate.csv.as_bytes(), &report.rules).unwrap(),
            report.candidate.serialized_rows
        );
        assert_eq!(
            finish(
                prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
                sources,
                2
            )
            .unwrap()
            .digest,
            report.digest
        );
        let (registry, sources) = fixture(|q, sheet| {
            if q < 3 {
                tcc_sheet(q, sheet);
            }
        });
        assert!(
            finish(
                prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
                sources,
                2
            )
            .is_err(),
            "a published AISC point cannot fill a missing TCC point"
        );
    }
}

#[test]
fn gold_tcc_points_preserve_ownership_status_and_placeholder_refusals() {
    let rules = RULES.replace("aisc_usd_per_oz", "tcc_usd_per_oz");
    for defect in ["ownership", "status", "placeholder"] {
        let (registry, sources) = fixture(|q, sheet| {
            replace_cell(
                sheet,
                "C2",
                MinimalCell::Text("Total cash costs ($/oz)".into()),
            );
            if q == 3 {
                replace_cell(sheet, "C3", MinimalCell::Number(0.0));
                if defect == "ownership" {
                    replace_cell(sheet, "A3", MinimalCell::Text("Site A (60%)".into()));
                } else if defect == "placeholder" {
                    replace_cell(sheet, "C3", MinimalCell::Text("—".into()));
                }
            }
        });
        let mut prepared = prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap();
        prepared.rules.targets.retain(|t| t.id == "unit_cost");
        prepared.rules.baselines.retain(|b| b.target == "unit_cost");
        if defect == "status" {
            prepared.profile.subject_statuses.push(key::SubjectStatus {
                subject: "Site A".into(),
                kind: key::StatusKind::Withheld,
                first: (2030, 7),
                last: Some((2030, 9)),
                evidence: "synthetic withheld TCC source".into(),
            });
        }
        let error = finish(prepared, sources, 2).unwrap_err();
        assert_eq!(
            error.code,
            if defect == "placeholder" {
                RefusalCode::SourceCellUnusable208.as_str()
            } else {
                RefusalCode::BasisMismatch105.as_str()
            }
        );
    }
}

#[test]
fn copper_candidate_refuses_unit_aliases_attributable_targets_and_ownership_changes() {
    let rules = copper_rules();
    let (registry, _) = fixture(copper_sheet);
    for bad in [
        rules.replace("cu_prod_100_kt", "cu_prod_attr_kt"),
        rules.replace("c1_usd_per_lb", "c1_usd_per_oz"),
    ] {
        assert_eq!(
            prepare(bad.as_bytes(), registry.as_bytes(), CUT)
                .err()
                .unwrap()
                .code,
            "FMINE-REF-107"
        );
    }
    let (registry, changed) = fixture(|q, sheet| {
        copper_sheet(q, sheet);
        if q == 3 {
            replace_cell(sheet, "A3", MinimalCell::Text("Site A (60%)".into()));
        }
    });
    assert_eq!(
        finish(
            prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
            changed,
            2
        )
        .unwrap_err()
        .code,
        "FMINE-REF-105"
    );
    let (registry, wrong_units) = fixture(|q, sheet| {
        copper_sheet(q, sheet);
        if q == 3 {
            replace_cell(
                sheet,
                "B2",
                MinimalCell::Text("Copper produced (millions of pounds 100%)".into()),
            );
        }
    });
    assert!(
        finish(
            prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
            wrong_units,
            2
        )
        .is_err()
    );
}

#[test]
fn exact_displayed_observations_produce_complete_source_bound_candidate() {
    let (registry, sources) = fixture(|q, sheet| {
        if q == 3 {
            replace_cell(
                sheet,
                "B3",
                MinimalCell::Styled {
                    raw: "10.4".into(),
                    xf: 1,
                },
            );
        }
    });
    let report = run(&registry, sources.clone()).unwrap();
    assert!(report.synthetic);
    assert_eq!(report.sources.len(), 3);
    assert_eq!(report.observations.len(), 12);
    assert_eq!(report.candidate.not_published_sites, ["Retired Site"]);
    assert_eq!(report.candidate.exact_rows.len(), 4);
    let p = report
        .candidate
        .exact_rows
        .iter()
        .find(|r| r.site == "Site A" && r.target == "production")
        .unwrap();
    assert_eq!(
        (p.point, p.lo, p.hi),
        (
            Rat::from_integer(20),
            Rat::from_integer(20),
            Rat::from_integer(30)
        )
    );
    let c = report
        .candidate
        .exact_rows
        .iter()
        .find(|r| r.site == "Site A" && r.target == "unit_cost")
        .unwrap();
    assert_eq!(
        (c.point, c.lo, c.hi),
        (
            Rat::from_integer(1430),
            Rat::from_integer(1430),
            Rat::from_integer(1560)
        )
    );
    let input = report
        .observations
        .iter()
        .find(|o| o.site == "Site A" && o.target == "production" && o.role == "point")
        .unwrap();
    assert_eq!(input.value, Some(Rat::from_integer(10)));
    assert_eq!(
        input.claim.as_ref().unwrap().claim.anchors[0].artifact_sha256,
        sources[2].workbook.sha256
    );
    assert_eq!(
        input.claim.as_ref().unwrap().locator,
        "Synthetic_Q3.xlsx:QTD!B3"
    );
    assert!(
        matches!(&input.claim.as_ref().unwrap().claim.value, PublicValue::Number { stored, displayed: Ok(displayed), .. } if stored == "10.4" && displayed == "10")
    );
    assert!(
        report
            .candidate
            .csv
            .contains("Site A,production,20.00,20.00,30.00,true")
    );
    assert_eq!(report.digest, run(&registry, sources).unwrap().digest);
}

#[test]
fn signed_and_zero_cost_points_keep_exact_displayed_sources_and_complete_rows() {
    let (registry, sources) = fixture(|q, sheet| {
        if q == 3 {
            replace_cell(
                sheet,
                "C3",
                MinimalCell::Styled {
                    raw: "-10.4".into(),
                    xf: 1,
                },
            );
            replace_cell(sheet, "C4", MinimalCell::Number(0.0));
        }
    });
    let report = run(&registry, sources.clone()).unwrap();
    assert!(report.synthetic);
    assert_eq!(report.candidate.exact_rows.len(), 4);
    assert_eq!(report.candidate.not_published_sites, ["Retired Site"]);
    let cost = |site| {
        report
            .candidate
            .exact_rows
            .iter()
            .find(|r| r.site == site && r.target == "unit_cost")
            .unwrap()
    };
    let a = cost("Site A");
    let b = cost("Site B");
    // Independent ratios are 1.2 and 1.1; multiplying by -10 reverses their order.
    assert_eq!(
        (a.lo, a.point, a.hi),
        (
            Rat::from_integer(-12),
            Rat::from_integer(-11),
            Rat::from_integer(-11)
        )
    );
    assert_eq!(
        (b.lo, b.point, b.hi),
        (
            Rat::from_integer(0),
            Rat::from_integer(0),
            Rat::from_integer(0)
        )
    );
    for row in report
        .observations
        .iter()
        .filter(|r| r.role == "point" && r.target == "unit_cost")
    {
        assert!(row.reason.is_none());
        let claim = row.claim.as_ref().unwrap();
        assert!(matches!(
            &claim.claim.value,
            PublicValue::Number {
                under_status: None,
                ..
            }
        ));
        assert_eq!(
            claim.claim.anchors[0].artifact_sha256,
            sources[2].workbook.sha256
        );
        if row.site == "Site A" {
            assert_eq!(row.value, Some(Rat::from_integer(-10)));
            assert!(
                matches!(&claim.claim.value, PublicValue::Number { stored, displayed: Ok(displayed), .. }
                if stored == "-10.4" && displayed == "-10")
            );
        } else {
            assert_eq!(row.value, Some(Rat::from_integer(0)));
        }
    }
    assert_eq!(
        record::parse_forecasts(report.candidate.csv.as_bytes(), &report.rules).unwrap(),
        report.candidate.serialized_rows
    );
    assert_eq!(report.digest, run(&registry, sources).unwrap().digest);

    let rules = copper_rules();
    let (registry, sources) = fixture(|q, sheet| {
        copper_sheet(q, sheet);
        if q == 2 {
            replace_cell(sheet, "C4", MinimalCell::Number(12.0));
            replace_cell(sheet, "D4", MinimalCell::Number(18.0));
        } else if q == 3 {
            replace_cell(sheet, "C3", MinimalCell::Number(-3.0));
            replace_cell(sheet, "C4", MinimalCell::Number(0.0));
            replace_cell(sheet, "D3", MinimalCell::Number(0.0));
            replace_cell(sheet, "D4", MinimalCell::Number(-10.0));
        }
    });
    let report = finish(
        prepare(rules.as_bytes(), registry.as_bytes(), CUT).unwrap(),
        sources,
        2,
    )
    .unwrap();
    for (site, target, lo, point, hi) in [
        ("Site A", "unit_cost", -9, -6, -6),
        ("Site B", "unit_cost", 0, 0, 0),
        ("Site A", "copper_aisc", 0, 0, 0),
        ("Site B", "copper_aisc", -30, -20, -20),
    ] {
        let row = report
            .candidate
            .exact_rows
            .iter()
            .find(|r| r.site == site && r.target == target)
            .unwrap();
        assert_eq!(
            (row.lo, row.point, row.hi),
            (
                Rat::from_integer(lo),
                Rat::from_integer(point),
                Rat::from_integer(hi)
            )
        );
    }
    assert_eq!(report.candidate.exact_rows.len(), 6);
    assert_eq!(
        record::parse_forecasts(report.candidate.csv.as_bytes(), &report.rules).unwrap(),
        report.candidate.serialized_rows
    );
}

#[test]
fn signed_cost_points_keep_ownership_and_status_refusals_and_never_fill_placeholders() {
    for value in [0.0, -1.0] {
        let (registry, sources) = fixture(|q, sheet| {
            if q == 3 {
                replace_cell(sheet, "A3", MinimalCell::Text("Site A (60%)".into()));
                replace_cell(sheet, "C3", MinimalCell::Number(value));
            }
        });
        let error = run(&registry, sources).unwrap_err();
        assert_eq!(error.code, RefusalCode::BasisMismatch105.as_str());
        assert!(error.what.contains("changing ownership"));
    }
    for kind in [
        key::StatusKind::Withheld,
        key::StatusKind::Disposed,
        key::StatusKind::CareAndMaintenance,
    ] {
        let (registry, sources) = fixture(|q, sheet| {
            if q >= 2 {
                replace_cell(sheet, "C3", MinimalCell::Number(0.0));
            }
        });
        let mut prepared = prepare(RULES.as_bytes(), registry.as_bytes(), CUT).unwrap();
        // Isolate the cost target: a positive production point must not mask this zero-status rejection.
        prepared
            .rules
            .targets
            .retain(|t| t.outcome == Outcome::Q4Qtd);
        prepared.rules.baselines.retain(|b| b.target == "unit_cost");
        prepared.profile.subject_statuses.push(key::SubjectStatus {
            subject: "Site A".into(),
            kind,
            first: (2030, 7),
            last: Some((2030, 9)),
            evidence: "synthetic status excludes the live point".into(),
        });
        let error = finish(prepared, sources, 2).unwrap_err();
        assert_eq!(error.code, RefusalCode::BasisMismatch105.as_str());
        assert!(error.what.contains("Synthetic_Q3.xlsx:QTD!C3") && error.what.contains("status"));
    }
    for token in ["—", "n/a"] {
        let (registry, sources) = fixture(|q, sheet| {
            if q == 3 {
                replace_cell(sheet, "C3", MinimalCell::Text(token.into()));
            }
        });
        assert!(run(&registry, sources).is_err());
    }
}

#[test]
fn missing_rows_placeholders_and_nonpositive_history_are_audited_without_imputation() {
    let (registry, sources) = fixture(|q, sheet| {
        if q == 1 {
            replace_cell(sheet, "B3", MinimalCell::Text("—".into()));
            replace_cell(sheet, "C3", MinimalCell::Number(0.0));
        }
    });
    let report = run(&registry, sources).unwrap();
    for pool in &report.candidate.pools {
        assert_eq!(pool.changes.len(), 1);
        assert_eq!(pool.excluded_pairs.len(), 1);
        assert_eq!(pool.excluded_pairs[0].site, "Site A");
    }
    let missing = report
        .observations
        .iter()
        .find(|o| o.site == "Site A" && o.target == "production" && o.quarter.q == 1)
        .unwrap();
    assert!(missing.value.is_none() && missing.claim.is_some());
    assert!(missing.reason.as_deref().unwrap().contains("nil"));
    let zero = report
        .observations
        .iter()
        .find(|o| o.site == "Site A" && o.target == "unit_cost" && o.quarter.q == 1)
        .unwrap();
    assert_eq!(zero.value, Some(Rat::from_integer(0)));
    assert_eq!(
        zero.reason.as_deref(),
        Some("non_positive_printed_number_excluded_by_model")
    );

    let (registry, sources) = fixture(|q, sheet| {
        if q == 1 {
            sheet
                .cells
                .retain(|(cell, _)| !["A3", "B3", "C3"].contains(&cell.as_str()));
            for (cell, _) in &mut sheet.cells {
                if cell.ends_with('4') {
                    *cell = cell.replace('4', "3");
                }
            }
        }
    });
    let report = run(&registry, sources).unwrap();
    let absent = report
        .observations
        .iter()
        .find(|o| o.site == "Site A" && o.quarter.q == 1)
        .unwrap();
    assert!(absent.claim.is_none());
    assert_eq!(
        absent.reason.as_deref(),
        Some("original_release_has_no_matching_row")
    );
    assert_eq!(absent.source, "Synthetic_Q1.xlsx");
    assert_eq!(absent.sha256.len(), 64);
}

#[test]
fn missing_original_and_ambiguous_registration_never_use_comparatives() {
    let (registry, _) = fixture(|_, _| {});
    let no_q1 = registry.replacen("quarter = \"2030Q1\"", "quarter = \"2029Q1\"", 1);
    let error = prepare(RULES.as_bytes(), no_q1.as_bytes(), CUT)
        .err()
        .unwrap();
    assert_eq!(error.code, RefusalCode::NoClaimInDomain201.as_str());
    assert!(error.what.contains("2030Q1"));
    let duplicate = registry.replace("quarter = \"2030Q2\"", "quarter = \"2030Q1\"");
    assert!(prepare(RULES.as_bytes(), duplicate.as_bytes(), CUT).is_err());
}

#[test]
fn availability_is_conservative_and_completed_quarters_cannot_look_ahead() {
    let (registry, _) = fixture(|_, _| {});
    assert!(
        prepare(
            RULES.as_bytes(),
            registry.as_bytes(),
            "2030-10-02T10:00:30Z"
        )
        .is_err()
    );
    let old = registry.replace("2030-10-02T10:00:00Z/10:01:00Z", "2030-09-30T23:59:59Z");
    assert!(prepare(RULES.as_bytes(), old.as_bytes(), CUT).is_err());
    let publication = registry.replace("\n[[subject]]\nname = \"Site A\"", "\npublished_at = \"2030-10-03\"\npublished_at_basis = \"FACT: synthetic date-only release\"\n[[subject]]\nname = \"Site A\"");
    assert!(
        prepare(
            RULES.as_bytes(),
            publication.as_bytes(),
            "2030-10-03T12:00:00Z"
        )
        .is_err()
    );
    let accepted = prepare(
        RULES.as_bytes(),
        publication.as_bytes(),
        "2030-10-04T00:00:00Z",
    )
    .unwrap();
    assert_eq!(accepted.sources[2].available_by_utc, "2030-10-03T23:59:59Z");
}

#[test]
fn original_historical_production_survives_source_proven_per_ounce_withholding() {
    let note = "1 As a result of temporary suspension of operations at Site A starting January 14, 2030, no per ounce data is provided";
    let (registry, sources) = fixture(|q, sheet| {
        if q == 1 {
            replace_cell(sheet, "B3", MinimalCell::Number(22.0));
            replace_cell(sheet, "C3", MinimalCell::Text("—".into()));
            sheet
                .cells
                .push(("A8".into(), MinimalCell::Text(note.into())));
        }
    });
    let mut prepared = prepare(RULES.as_bytes(), registry.as_bytes(), CUT).unwrap();
    prepared.profile.subject_statuses.push(key::SubjectStatus {
        subject: "Site A".into(),
        kind: key::StatusKind::Withheld,
        first: (2030, 1),
        last: Some((2030, 3)),
        evidence: "synthetic withholding".into(),
    });
    let report = finish(prepared, sources.clone(), 2).unwrap();
    let row = report
        .observations
        .iter()
        .find(|o| o.site == "Site A" && o.target == "production" && o.quarter.q == 1)
        .unwrap();
    assert_eq!(row.value, Some(Rat::from_integer(22)));
    assert_eq!(
        row.reason.as_deref(),
        Some("included_production_with_per_ounce_only_note:Synthetic_Q1.xlsx:QTD!A8")
    );
    let claim = row.claim.as_ref().unwrap();
    assert!(
        matches!(&claim.claim.value, PublicValue::Number { stored, displayed: Ok(displayed), under_status: Some(key::StatusKind::Withheld) }
        if stored == "22" && displayed == "22")
    );
    assert_eq!(
        claim.status_evidence.as_deref(),
        Some("synthetic withholding")
    );
    assert_eq!(
        claim.claim.anchors[0].artifact_sha256,
        sources[0].workbook.sha256
    );
    let production = report
        .candidate
        .exact_rows
        .iter()
        .find(|r| r.site == "Site A" && r.target == "production")
        .unwrap();
    assert_eq!(
        (production.lo, production.point, production.hi),
        (
            Rat::from_integer(30),
            Rat::from_integer(30),
            Rat::new(500, 11).unwrap()
        )
    );
    let cost = report
        .observations
        .iter()
        .find(|o| o.site == "Site A" && o.target == "unit_cost" && o.quarter.q == 1)
        .unwrap();
    assert!(cost.value.is_none());
    assert!(matches!(
        cost.claim.as_ref().unwrap().claim.value,
        PublicValue::Nil { .. }
    ));
}

#[test]
fn withholding_exception_never_supplies_missing_notes_costs_points_or_disposal_support() {
    for fault in [
        "missing",
        "subject",
        "broader",
        "middle_clause",
        "month",
        "date",
        "signed_day",
        "year",
        "duplicate",
        "cost",
        "point",
        "disposed",
        "care",
        "conflicting_status",
    ] {
        let quarter = if fault == "point" { 3 } else { 1 };
        let (registry, sources) = fixture(|q, sheet| {
            if q != quarter {
                return;
            }
            replace_cell(
                sheet,
                "C3",
                if fault == "cost" {
                    MinimalCell::Number(1000.0)
                } else {
                    MinimalCell::Text("—".into())
                },
            );
            let mut note = "1 As a result of temporary suspension of operations at Site A starting January 14, 2030, no per ounce data is provided".to_string();
            match fault {
                "subject" => note = note.replace("Site A", "Site B"),
                "broader" => note = note.replace("no per ounce", "no operating or per ounce"),
                "middle_clause" => {
                    note = note.replace("January 14", "January 14; no production is provided");
                }
                "month" => note = note.replace("January", "Notamonth"),
                "date" => note = note.replace("January 14", "February 30"),
                "signed_day" => note = note.replace("January 14", "January +14"),
                "year" => note = note.replace("2030", "2031"),
                _ => {}
            }
            if fault != "missing" {
                sheet
                    .cells
                    .push(("A8".into(), MinimalCell::Text(note.clone())));
            }
            if fault == "duplicate" {
                sheet.cells.push(("A9".into(), MinimalCell::Text(note)));
            }
        });
        let mut prepared = prepare(RULES.as_bytes(), registry.as_bytes(), CUT).unwrap();
        let status = key::SubjectStatus {
            subject: "Site A".into(),
            kind: match fault {
                "disposed" => key::StatusKind::Disposed,
                "care" => key::StatusKind::CareAndMaintenance,
                _ => key::StatusKind::Withheld,
            },
            first: (2030, 3 * quarter - 2),
            last: Some((2030, 3 * quarter)),
            evidence: "synthetic withholding".into(),
        };
        prepared.profile.subject_statuses.push(status.clone());
        if fault == "conflicting_status" {
            prepared.profile.subject_statuses.push(key::SubjectStatus {
                kind: key::StatusKind::CareAndMaintenance,
                ..status
            });
        }
        let error = finish(prepared, sources, 2).unwrap_err();
        assert_eq!(
            error.code,
            RefusalCode::BasisMismatch105.as_str(),
            "{fault}"
        );
        assert!(error.what.contains("status"), "{fault}: {error:?}");
    }
    for missing in [MinimalCell::Number(0.0), MinimalCell::Text("—".into())] {
        let (registry, sources) = fixture(|q, sheet| {
            if q == 1 {
                replace_cell(sheet, "B3", missing.clone());
                replace_cell(sheet, "C3", missing.clone());
            }
        });
        let mut prepared = prepare(RULES.as_bytes(), registry.as_bytes(), CUT).unwrap();
        prepared.profile.subject_statuses.push(key::SubjectStatus {
            subject: "Site A".into(),
            kind: key::StatusKind::Withheld,
            first: (2030, 1),
            last: Some((2030, 3)),
            evidence: "synthetic withholding".into(),
        });
        let report = finish(prepared, sources, 2).unwrap();
        assert!(
            report
                .candidate
                .pools
                .iter()
                .all(|p| p.changes.len() == 1 && p.excluded_pairs.len() == 1)
        );
        for row in report
            .observations
            .iter()
            .filter(|r| r.site == "Site A" && r.quarter.q == 1)
        {
            assert!(matches!(
                row.claim.as_ref().unwrap().claim.value,
                PublicValue::Nil { .. }
            ));
            assert!(!row.reason.as_deref().unwrap_or("").starts_with("included_"));
        }
    }
}

#[test]
#[ignore = "needs the registered original Barrick Mine Stats corpus"]
fn real_q3_candidate_preserves_partial_production_and_matches_independent_fraction_pools() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rules = std::fs::read(root.join("forecasts/fy2026/rules.toml")).unwrap();
    assert_eq!(
        sha256(&rules).to_hex(),
        "edfba6801621dd9091ddf3c392aa972a4254713bff2abc62863d4fd5331fee76"
    );
    let report = build(&root, &rules, "2026-11-10T06:15:38Z", 6).unwrap();
    assert_eq!(report.candidate.exact_rows.len(), 22);
    assert_eq!(report.candidate.not_published_sites, ["Hemlo", "Tongon"]);
    for (target, count, excluded, ratios) in [
        ("production", 96, 3, [(25, 32), (113, 112), (53, 39)]),
        ("unit_cost", 94, 5, [(1407, 1774), (1732, 1643), (995, 773)]),
    ] {
        let pool = report
            .candidate
            .pools
            .iter()
            .find(|p| p.target == target)
            .unwrap();
        assert_eq!(
            (pool.changes.len(), pool.excluded_pairs.len()),
            (count, excluded)
        );
        assert_eq!(
            [pool.lower_change, pool.median_change, pool.upper_change],
            ratios.map(|(n, d)| Rat::new(n, d).unwrap())
        );
    }
    let original = report
        .observations
        .iter()
        .find(|o| {
            o.site == "Loulo-Gounkoto"
                && o.target == "production"
                && o.quarter.to_string() == "2025Q1"
        })
        .unwrap();
    assert_eq!(original.value, Some(Rat::from_integer(22)));
    assert_eq!(
        original.sha256,
        "ec5158f8b4624643ee83d0099e4f3354dc550729ebb443a2dbfacfc29315998b"
    );
    assert_eq!(
        original.reason.as_deref(),
        Some(
            "included_production_with_per_ounce_only_note:Barrick_Q1_2025_Mine_Stats.xlsx:Minestats3!A35"
        )
    );
    assert!(matches!(
        original.claim.as_ref().unwrap().claim.value,
        PublicValue::Number {
            under_status: Some(key::StatusKind::Withheld),
            ..
        }
    ));
}

#[test]
fn incompatible_targets_ownership_changes_and_status_conflicts_refuse() {
    let (registry, sources) = fixture(|q, sheet| {
        if q == 2 {
            replace_cell(sheet, "A3", MinimalCell::Text("Site A (60%)".into()));
        }
    });
    assert!(
        run(&registry, sources)
            .unwrap_err()
            .what
            .contains("changing ownership")
    );
    let (registry, sources) = fixture(|_, _| {});
    let unsupported = RULES.replace(
        "field = \"au_prod_100_koz\"",
        "field = \"au_prod_attr_koz\"",
    );
    assert!(prepare(unsupported.as_bytes(), registry.as_bytes(), CUT).is_err());
    let wrong_quarter = RULES.replace("point_quarter = \"2030Q3\"", "point_quarter = \"2030Q4\"");
    assert!(prepare(wrong_quarter.as_bytes(), registry.as_bytes(), CUT).is_err());
    let mut prepared = prepare(RULES.as_bytes(), registry.as_bytes(), CUT).unwrap();
    prepared.profile.subject_statuses.push(key::SubjectStatus {
        subject: "Site A".into(),
        kind: key::StatusKind::Withheld,
        first: (2030, 1),
        last: Some((2030, 3)),
        evidence: "synthetic withholding".into(),
    });
    assert!(
        finish(prepared, sources, 2)
            .unwrap_err()
            .what
            .contains("status")
    );
}

#[test]
fn point_missing_or_nonpositive_and_corrupt_source_bindings_refuse() {
    for bad in [MinimalCell::Number(0.0), MinimalCell::Text("—".into())] {
        let (registry, sources) = fixture(|q, sheet| {
            if q == 3 {
                replace_cell(sheet, "B3", bad.clone());
            }
        });
        assert!(run(&registry, sources).is_err());
    }
    let (registry, mut sources) = fixture(|_, _| {});
    sources[0].workbook.sha256[0] ^= 1;
    assert!(run(&registry, sources).unwrap_err().what.contains("digest"));
}

#[test]
fn disposal_in_final_month_refuses_unflagged_partial_quarter_point() {
    let (registry, sources) = fixture(|_, _| {});
    let mut prepared = prepare(RULES.as_bytes(), registry.as_bytes(), CUT).unwrap();
    let disposal = key::SubjectStatus::from_date(
        "Site A",
        key::StatusKind::Disposed,
        (2030, 9, 15),
        "synthetic September disposal",
    );
    assert_eq!(disposal.first, (2030, 10));
    prepared.profile.subject_statuses.push(disposal);
    let error = finish(prepared, sources.clone(), 2).unwrap_err();
    assert_eq!(error.code, RefusalCode::BasisMismatch105.as_str());
    assert!(error.what.contains("Synthetic_Q3.xlsx:QTD!B3") && error.what.contains("status"));

    let mut prepared = prepare(RULES.as_bytes(), registry.as_bytes(), CUT).unwrap();
    prepared
        .profile
        .subject_statuses
        .push(key::SubjectStatus::from_date(
            "Site A",
            key::StatusKind::Disposed,
            (2030, 10, 15),
            "synthetic later disposal",
        ));
    assert!(finish(prepared, sources, 2).is_ok());
}

#[test]
fn receipt_binds_rules_registry_information_cut_and_source_values() {
    let (registry, sources) = fixture(|_, _| {});
    let base = run(&registry, sources.clone()).unwrap();
    let registry_edit = format!("{registry}\n# independent source registry version\n");
    let changed = run(&registry_edit, sources.clone()).unwrap();
    assert_eq!(base.candidate.csv, changed.candidate.csv);
    assert_ne!(base.digest, changed.digest);
    let rules_edit = format!("{RULES}\n# explicitly selected rules bytes\n");
    let changed = finish(
        prepare(rules_edit.as_bytes(), registry.as_bytes(), CUT).unwrap(),
        sources.clone(),
        2,
    )
    .unwrap();
    assert_ne!(base.digest, changed.digest);
    let changed = finish(
        prepare(
            RULES.as_bytes(),
            registry.as_bytes(),
            "2030-10-04T00:00:00Z",
        )
        .unwrap(),
        sources,
        2,
    )
    .unwrap();
    assert_ne!(base.digest, changed.digest);
    let (registry, sources) = fixture(|q, sheet| {
        if q == 3 {
            replace_cell(sheet, "B3", MinimalCell::Number(11.0));
        }
    });
    let changed = run(&registry, sources).unwrap();
    assert_ne!(base.candidate.csv, changed.candidate.csv);
    assert_ne!(base.digest, changed.digest);
}

#[test]
fn post_quarter_nowcast_candidates_keep_original_inputs_and_reject_known_publications() {
    let rules = RULES
        .replace("fy_minus_9m", "quarter_qtd_nowcast")
        .replace("q4_qtd", "quarter_qtd_nowcast")
        .replace("2030-10-01T00:00:00Z", "2031-01-01T00:00:00Z")
        .replace("2030-12-31T23:59:59Z", "2031-01-14T23:59:59Z")
        .replacen(
            "[[target]]",
            "earliest_outcome_release_utc = \"2031-01-15T00:00:00Z\"\noutcome_release_basis = \"Synthetic earliest preliminary production announcement\"\n\n[[target]]",
            1,
        );
    let (registry, sources) = fixture(|_, _| {});
    let cut = "2031-01-05T00:00:00Z";
    let report = finish(
        prepare(rules.as_bytes(), registry.as_bytes(), cut).unwrap(),
        sources.clone(),
        2,
    )
    .unwrap();
    assert!(report.rules.is_post_quarter_nowcast());
    assert_eq!(report.candidate.exact_rows.len(), 4);
    assert_eq!(report.sources.len(), 3);
    assert!(
        report.nowcast_publications.is_empty(),
        "unissued draft, no claim that a release is registered"
    );
    assert!(report.observations.iter().all(|row| row.quarter.q <= 3));
    for invalid_cut in ["2030-12-31T23:59:59Z", "2031-01-14T23:59:59Z"] {
        assert_eq!(
            prepare(rules.as_bytes(), registry.as_bytes(), invalid_cut)
                .err()
                .unwrap()
                .code,
            "FMINE-REF-206"
        );
    }
    let future = format!(
        "\n[[source]]\nfile = \"Future.xlsx\"\nkind = \"mine_stats\"\nquarter = \"2030Q4\"\npath = \"Future.xlsx\"\nurl_basis = \"W1 table\"\nbytes = 1\nsha256 = \"{}\"\npublished_at = \"2031-01-10\"\npublished_at_basis = \"FACT: invented original release day\"\n",
        "f".repeat(64)
    );
    let registered = format!("{registry}{future}");
    let bounded = finish(
        prepare(rules.as_bytes(), registered.as_bytes(), cut).unwrap(),
        sources,
        2,
    )
    .unwrap();
    assert_eq!(bounded.candidate.csv, report.candidate.csv);
    assert_ne!(
        bounded.digest, report.digest,
        "the full release registry remains receipt-bound"
    );
    assert_eq!(bounded.nowcast_publications[0].file, "Future.xlsx");
    assert_eq!(
        bounded.nowcast_publications[0].day_start_utc,
        record::parse_utc("2031-01-10T00:00:00Z").unwrap()
    );
    assert_eq!(
        prepare(
            rules.as_bytes(),
            registered.as_bytes(),
            "2031-01-10T00:00:00Z"
        )
        .err()
        .unwrap()
        .code,
        "FMINE-REF-108"
    );
    for invalid in [
        registered
            .replace("published_at = \"2031-01-10\"\n", "")
            .replace(
                "published_at_basis = \"FACT: invented original release day\"\n",
                "",
            ),
        registered.replace(
            "FACT: invented original release day",
            "INFERENCE: retrieval is not a publication bound",
        ),
    ] {
        assert_eq!(
            prepare(rules.as_bytes(), invalid.as_bytes(), cut)
                .err()
                .unwrap()
                .code,
            "FMINE-REF-108"
        );
    }
    let preliminary = format!(
        "{registered}\n[[html]]\nfile = \"preliminary.html\"\nrelease = \"2030Q4\"\nurl = \"https://example.invalid/preliminary.html\"\nurl_basis = \"W1 table\"\npublished_at = \"2031-01-04\"\npublished_at_basis = \"FACT: invented preliminary production announcement\"\nbytes = 1\nsha256 = \"{}\"\n",
        "e".repeat(64)
    );
    assert_eq!(
        prepare(rules.as_bytes(), preliminary.as_bytes(), cut)
            .err()
            .unwrap()
            .code,
        "FMINE-REF-108",
        "an earlier registered preliminary release takes precedence over the later workbook"
    );
}
