//! Exact public protocol contracts for synthetic quarterly forecasts; no issuer or timestamp evidence.

use fmine_calib::record::candidate::{CandidateSeries, build_candidate};
use fmine_calib::record::{
    ATTESTATION, BaselineKind, Contact, Finding, Label, Outcome, ProofTimes, Quarter, Rat,
    RecordManifest, RecordRules, TargetMetric, parse_rules, parse_utc, pooled_ratios_with_lag,
    rules_digest, validate,
};

const ANNUAL: &str = include_str!("../../../forecasts/fy2026/rules.toml");

#[allow(clippy::unwrap_used, reason = "the synthetic rules fixture must parse")]
fn quarterly(point: &str) -> RecordRules {
    parse_rules(
        &ANNUAL
            .replace("fy_minus_9m", "quarter_qtd")
            .replace("q4_qtd", "quarter_qtd")
            .replace(
                "point_quarter = \"2026Q3\"",
                &format!("point_quarter = \"{point}\""),
            ),
    )
    .unwrap()
}

#[test]
fn quarterly_rules_bind_one_next_quarter_and_preserve_the_annual_contract() {
    let annual = parse_rules(ANNUAL).unwrap();
    assert_eq!(annual.outcome_quarter().unwrap().to_string(), "2026Q4");
    for (point, outcome, end) in [
        ("2026Q4", "2027Q1", "2027-04-01T00:00:00Z"),
        ("2027Q1", "2027Q2", "2027-07-01T00:00:00Z"),
        ("2027Q2", "2027Q3", "2027-10-01T00:00:00Z"),
        ("2027Q3", "2027Q4", "2028-01-01T00:00:00Z"),
    ] {
        let quarter = quarterly(point).outcome_quarter().unwrap();
        assert_eq!(quarter.to_string(), outcome);
        assert_eq!(quarter.end_utc(), parse_utc(end));
    }
    let base = quarterly("2026Q4");
    let mut rules = base.clone();
    rules.targets[1].outcome = Outcome::Q4Qtd;
    assert!(
        rules.outcome_quarter().is_err(),
        "annual and quarterly meanings cannot mix"
    );
    let index = base
        .baselines
        .iter()
        .position(|b| matches!(b.kind, BaselineKind::Persistence { .. }))
        .unwrap();
    for point in [
        Quarter { year: 2027, q: 1 },
        Quarter { year: 2030, q: 0 },
        Quarter { year: 0, q: 4 },
        Quarter {
            year: i32::MAX,
            q: 4,
        },
    ] {
        let mut rules = base.clone();
        if let BaselineKind::Persistence {
            point: ref mut value,
            ..
        } = rules.baselines[index].kind
        {
            *value = point;
        }
        assert!(
            rules.outcome_quarter().is_err(),
            "invalid or mismatched direct in-memory rules refuse"
        );
    }
    let mut rules = base.clone();
    rules.baselines.remove(index);
    assert!(
        rules.outcome_quarter().is_err(),
        "each target needs a point"
    );
    let mut rules = base.clone();
    rules.baselines.push(rules.baselines[index].clone());
    assert!(
        rules.outcome_quarter().is_err(),
        "duplicate pools cannot select a preferred point"
    );
    assert!(
        parse_rules(&ANNUAL.replace("2026Q3", "2026Q4"))
            .unwrap()
            .outcome_quarter()
            .is_err()
    );
    for invalid in [
        Quarter { year: 9999, q: 4 },
        Quarter {
            year: i32::MAX,
            q: 4,
        },
        Quarter { year: 2030, q: 0 },
    ] {
        assert_eq!(invalid.end_utc(), None);
    }
}

#[test]
fn quarterly_rules_parser_rejects_mixed_modes_and_conflicting_points() {
    let quarterly = ANNUAL
        .replace("fy_minus_9m", "quarter_qtd")
        .replace("q4_qtd", "quarter_qtd");
    assert!(parse_rules(&quarterly).is_ok());
    for rules in [
        quarterly.replacen("outcome = \"quarter_qtd\"", "outcome = \"fy_minus_9m\"", 1),
        quarterly.replacen(
            "point_quarter = \"2026Q3\"",
            "point_quarter = \"2026Q4\"",
            1,
        ),
    ] {
        assert!(
            parse_rules(&rules)
                .unwrap_err()
                .to_string()
                .contains("targets must share one persistence point and outcome mode")
        );
    }
}

#[test]
fn explicit_target_freezes_pre_start_proof_and_equal_horizon_ratios() {
    let text = ANNUAL
        .replace("fy_minus_9m", "quarter_qtd")
        .replace("q4_qtd", "quarter_qtd")
        .replace("2026-11-09T11:00:00Z", "2027-01-01T00:00:00Z")
        .replacen("[[target]]", "target_quarter = \"2027Q1\"\n[[target]]", 1);
    let rules = parse_rules(&text).unwrap();
    let start = parse_utc("2027-01-01T00:00:00Z").unwrap();
    assert_eq!(rules.outcome_quarter().unwrap().to_string(), "2027Q1");
    assert_eq!(rules.outcome_quarter().unwrap().start_utc(), Some(start));
    assert_eq!(rules.persistence_lag().unwrap(), 2);
    assert_eq!(rules.dates.proof_by, start - 1);
    let mut manifest = RecordManifest {
        record_id: rules.record_id.clone(),
        author_role: "test-forecaster".into(),
        attestation: ATTESTATION.into(),
        contact: Contact::PreContact,
        label: Label::Forecast,
        rules_sha256: rules_digest(text.as_bytes()).0,
        information_cutoff_utc: start - 10,
        inputs: vec![],
    };
    let timely = ProofTimes {
        lower_utc: start - 4,
        upper_utc: start - 1,
    };
    assert!(validate(&manifest, &[], Some(timely), rules.dates).is_empty());
    let crossing = ProofTimes {
        upper_utc: start,
        ..timely
    };
    assert!(
        validate(&manifest, &[], Some(crossing), rules.dates)
            .contains(&Finding::ProofAfterDeadline)
    );
    manifest.information_cutoff_utc = start;
    assert!(
        validate(&manifest, &[], None, rules.dates).contains(&Finding::CutoffNotBeforeDeadline)
    );

    for invalid in [
        text.replace("2026-12-31T23:59:59Z", "2027-01-01T00:00:00Z"),
        text.replace("2027-01-01T00:00:00Z", "2027-04-01T00:00:00Z"),
        text.replace("target_quarter = \"2027Q1\"", "target_quarter = \"2026Q3\""),
        text.replace("quarter_qtd", "q4_qtd"),
        text.replace("quarter_qtd", "quarter_qtd_nowcast"),
    ] {
        assert!(parse_rules(&invalid).is_err(), "{invalid}");
    }
    let value = |n| Some(Rat::from_integer(n));
    let series = vec![vec![value(100), None, value(120), value(130), value(150)]];
    assert_eq!(
        pooled_ratios_with_lag(&series, 2).unwrap(),
        (vec![Rat::new(5, 4).unwrap()], 2),
        "a missing intermediate quarter must not be bridged"
    );
}

#[test]
fn quarter_qtd_candidates_keep_exact_bounds_units_and_signed_cost_domains() {
    let mut rules = quarterly("2026Q4");
    rules.targets.truncate(1);
    rules.baselines.retain(|b| b.target == rules.targets[0].id);
    rules.sites.truncate(1);
    rules.sites[0].name = "Synthetic Mine".into();
    for baseline in &mut rules.baselines {
        if matches!(baseline.kind, BaselineKind::Persistence { .. }) {
            baseline.kind = BaselineKind::Persistence {
                pool_from: Quarter { year: 2026, q: 1 },
                pool_through: Quarter { year: 2026, q: 3 },
                point: Quarter { year: 2026, q: 4 },
            };
        }
    }
    let mut series = vec![CandidateSeries {
        site: "Synthetic Mine".into(),
        target: rules.targets[0].id.clone(),
        history: [100, 110, 132].map(|n| Some(Rat::from_integer(n))).to_vec(),
        point: Some(Rat::from_integer(200)),
    }];
    for (field, unit) in [
        ("au_prod_100_koz", "koz"),
        ("cu_prod_100_kt", "kt"),
        ("aisc_usd_per_oz", "usd_per_oz"),
        ("c1_usd_per_lb", "usd_per_lb"),
        ("aisc_usd_per_lb", "usd_per_lb"),
    ] {
        rules.targets[0].field = field.into();
        let metric = TargetMetric::from_target(&rules.targets[0]).unwrap();
        assert_eq!(metric.unit(), unit);
        series[0].point = Some(Rat::from_integer(200));
        let candidate = build_candidate(&rules, &series, 2).unwrap();
        let row = &candidate.exact_rows[0];
        assert_eq!(
            (row.lo, row.point, row.hi),
            (
                Rat::from_integer(220),
                Rat::from_integer(220),
                Rat::from_integer(240)
            )
        );
        series[0].point = Some(Rat::from_integer(-200));
        let signed = build_candidate(&rules, &series, 2);
        if metric.is_production() {
            assert!(signed.is_err());
        } else {
            let signed = signed.unwrap();
            assert_eq!(
                (signed.exact_rows[0].lo, signed.exact_rows[0].hi),
                (Rat::from_integer(-240), Rat::from_integer(-220))
            );
        }
    }
}

#[test]
fn post_quarter_nowcast_rules_freeze_timing_and_never_relabel_ordinary_forecasts() {
    let rules_text = ANNUAL
        .replace("fy_minus_9m", "quarter_qtd_nowcast")
        .replace("q4_qtd", "quarter_qtd_nowcast")
        .replace("2026-11-09T11:00:00Z", "2027-01-01T00:00:00Z")
        .replace("2026-12-31T23:59:59Z", "2027-01-14T23:59:59Z")
        .replacen(
            "[[target]]",
            "earliest_outcome_release_utc = \"2027-01-15T00:00:00Z\"\noutcome_release_basis = \"Synthetic earliest preliminary production announcement, not the later annual workbook\"\n\n[[target]]",
            1,
        );
    let rules = parse_rules(&rules_text).unwrap();
    assert!(rules.is_post_quarter_nowcast());
    assert_eq!(rules.outcome_quarter().unwrap().to_string(), "2026Q4");
    assert!(rules.targets.iter().all(|target| {
        target.outcome == Outcome::QuarterQtdNowcast && TargetMetric::from_target(target).is_some()
    }));
    assert_ne!(
        fmine_calib::record::rules_digest(rules_text.as_bytes()),
        fmine_calib::record::rules_digest(ANNUAL.as_bytes()),
        "the explicit mode and release policy are prospectively hashed"
    );
    for invalid in [
        rules_text.replacen(
            "outcome = \"quarter_qtd_nowcast\"",
            "outcome = \"quarter_qtd\"",
            1,
        ),
        rules_text.replace(
            "earliest_outcome_release_utc = \"2027-01-15T00:00:00Z\"\n",
            "",
        ),
        rules_text.replace("2027-01-15T00:00:00Z", "2027-01-14T23:59:59Z"),
        rules_text.replace("2027-01-01T00:00:00Z", "2026-12-31T23:59:59Z"),
        rules_text.replace("quarter_qtd_nowcast", "quarter_qtd"),
    ] {
        assert!(parse_rules(&invalid).is_err(), "{invalid}");
    }
    let annual = parse_rules(ANNUAL).unwrap();
    assert!(!annual.is_post_quarter_nowcast());
    assert!(annual.nowcast_availability.is_none());
    assert_eq!(annual.outcome_quarter().unwrap().to_string(), "2026Q4");
}
