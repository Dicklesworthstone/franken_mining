// Shared exact public-API controls; all issuers, documents and values are invented.

fn basis(metric: Metric) -> String {
    let base = format!(
        "metric={};scope=company;ownership=attributable;operations=all;metal={};denominator={}",
        metric.as_str(),
        metric.metal(),
        if metric.is_production() {
            "produced"
        } else if metric.is_capex() {
            "none"
        } else {
            "sold"
        }
    );
    let cost = if metric.is_capex() {
        ";timing=cash;leases=included;exploration=included;stripping=included;capitalized_interest=included;acquisitions=excluded;disposal_proceeds=excluded"
    } else if metric == Metric::GoldTcc {
        ";allocation=by_product;credits=separate_line;inventory=included;ga=excluded;sustaining_leases=excluded;minesite_exploration=excluded;reclamation=excluded;stripping=included;accounting=as_reported"
    } else if !metric.is_production() {
        ";allocation=by_product;credits=separate_line;inventory=included;ga=included;sustaining_leases=included;minesite_exploration=included;reclamation=operating_only;stripping=included;accounting=as_reported"
    } else {
        ""
    };
    let royalties = match metric {
        Metric::CopperC1 => ";royalties=excluded",
        Metric::GoldTcc | Metric::CopperAisc => ";royalties=included",
        _ => "",
    };
    format!(
        "{base}{cost}{royalties};definition_page=2;definition_table=Invented reconciliation;definition_row=Metric definition;definition_col=2030"
    )
}

fn document(issuer: &str) -> DocumentRow {
    DocumentRow {
        file: format!("{issuer}.pdf"),
        dir: "synthetic".into(),
        kind: "mda".into(),
        url: format!("https://example.invalid/{issuer}.pdf"),
        url_basis: "synthetic fixture".into(),
        published_at: "2031-02-01".into(),
        published_at_basis: "FACT: invented release date".into(),
        pages: 2,
        bytes: 100,
        sha256: "11".repeat(32),
    }
}

fn row(issuer: &str, metric: Metric, token: &str) -> Accepted {
    Accepted {
        locator: Locator {
            doc: format!("{issuer}.pdf"),
            page: 1,
            table: "Invented annual results".into(),
            row: metric.as_str().into(),
            col: "2030".into(),
        },
        doc_sha256: "11".repeat(32),
        token: token.into(),
        value: parse_token(token).unwrap(),
        quantity: "peer_actual".into(),
        unit: metric.unit().into(),
        basis: basis(metric),
        period: "2030FY".into(),
        readers: vec!["reader-a".into(), "reader-b".into()],
    }
}

fn supplied(issuer: &str, metric: Metric, token: &str) -> Claim<PeerReading> {
    source::bind(
        issuer,
        metric,
        2030,
        &document(issuer),
        &row(issuer, metric, token),
        EvidenceClass::Assumed,
    )
    .unwrap()
}

fn rebind(input: &Claim<PeerReading>, value: PeerReading) -> Claim<PeerReading> {
    let tag = value.canonical_tag();
    Claim::new(
        INPUT_METRIC,
        value,
        &tag,
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        input.additivity,
        input.evidence,
        EpistemicStatus::KnownKnown,
        KnowledgeState::Known,
        Confidentiality::public(),
        vec![],
        vec![],
        input.anchors.clone(),
    )
}

fn bounded(issuer: &str, lo: i128, hi: i128) -> Claim<PeerReading> {
    let input = supplied(issuer, Metric::Aisc, "1");
    let mut value = input.value.clone();
    value.interval = Interval {
        lo: Rat::from_integer(lo),
        hi: Rat::from_integer(hi),
        lo_strict: false,
        hi_strict: false,
    };
    rebind(&input, value)
}

fn request(inputs: &[Claim<PeerReading>]) -> Request {
    Request {
        metric: inputs[0].value.metric,
        year: 2030,
        as_of: "2031-03-01".into(),
        issuers: inputs.iter().map(|i| i.value.issuer.clone()).collect(),
        claim: None,
    }
}

fn rank(report: &Report, issuer: &str) -> PeerRank {
    report
        .claim
        .value
        .peers
        .iter()
        .find(|p| p.issuer == issuer)
        .unwrap()
        .clone()
}

#[test]
fn peer_bead_known_answer_and_three_verdicts() {
    let inputs = vec![
        bounded("a", 1600, 1700),
        bounded("b", 1550, 1620),
        bounded("c", 1580, 1690),
        bounded("d", 1720, 1760),
    ];
    let mut req = request(&inputs);
    let report = compare(&req, &inputs).unwrap();
    for issuer in ["a", "b", "c"] {
        assert_eq!(
            rank(&report, issuer).ascending,
            RankBounds { min: 1, max: 3 }
        );
    }
    assert_eq!(rank(&report, "d").ascending, RankBounds { min: 4, max: 4 });
    assert_eq!(
        report.claim.parents.len(),
        4,
        "every source remains a result parent"
    );
    assert_eq!(report.claim.evidence, EvidenceClass::Assumed);
    assert_eq!(report.claim.additivity, AdditivityClass::NonAdditive);
    report.claim.check_id().unwrap();
    for (issuer, order, expected) in [
        ("b", RankOrder::Lowest, Verdict::Indeterminate),
        ("d", RankOrder::Highest, Verdict::Supported),
        ("d", RankOrder::Lowest, Verdict::Unsupported),
    ] {
        req.claim = Some(RankClaim {
            issuer: issuer.into(),
            order,
            at_most: 1,
        });
        assert_eq!(
            compare(&req, &inputs).unwrap().claim.value.verdict,
            Some(expected)
        );
    }
}

#[test]
fn peer_point_ties_and_touching_endpoints_use_competition_ranks() {
    let inputs = vec![bounded("a", 5, 5), bounded("b", 5, 5), bounded("c", 9, 9)];
    let mut req = request(&inputs);
    req.claim = Some(RankClaim {
        issuer: "a".into(),
        order: RankOrder::Lowest,
        at_most: 1,
    });
    let report = compare(&req, &inputs).unwrap();
    assert_eq!(rank(&report, "a").ascending, RankBounds { min: 1, max: 1 });
    assert_eq!(rank(&report, "b").ascending, RankBounds { min: 1, max: 1 });
    assert_eq!(rank(&report, "c").ascending, RankBounds { min: 3, max: 3 });
    assert_eq!(rank(&report, "a").descending, RankBounds { min: 2, max: 2 });
    assert_eq!(
        report.claim.value.verdict,
        Some(Verdict::Supported),
        "lowest includes tied lowest"
    );
    let touching = vec![bounded("a", 1, 2), bounded("b", 2, 3)];
    let report = compare(&request(&touching), &touching).unwrap();
    assert_eq!(rank(&report, "a").ascending, RankBounds { min: 1, max: 1 });
    assert_eq!(rank(&report, "b").ascending, RankBounds { min: 1, max: 2 });
    assert_eq!(rank(&report, "a").descending, RankBounds { min: 1, max: 2 });
    assert_eq!(rank(&report, "b").descending, RankBounds { min: 1, max: 1 });
}

#[test]
fn peer_rank_extrema_match_exhaustive_small_closed_boxes() {
    let boxes = [(0, 0), (0, 1), (1, 1), (1, 2), (0, 2)];
    for a in boxes {
        for b in boxes {
            for c in boxes {
                let limits = [a, b, c];
                let inputs = vec![
                    bounded("a", a.0, a.1),
                    bounded("b", b.0, b.1),
                    bounded("c", c.0, c.1),
                ];
                let report = compare(&request(&inputs), &inputs).unwrap();
                for j in 0..3 {
                    let mut asc = RankBounds {
                        min: usize::MAX,
                        max: 0,
                    };
                    let mut desc = asc;
                    for mask in 0..8 {
                        let point = limits
                            .iter()
                            .enumerate()
                            .map(|(i, (lo, hi))| if mask & (1 << i) == 0 { *lo } else { *hi })
                            .collect::<Vec<_>>();
                        let up = 1 + point.iter().filter(|p| **p < point[j]).count();
                        let down = 1 + point.iter().filter(|p| **p > point[j]).count();
                        asc.min = asc.min.min(up);
                        asc.max = asc.max.max(up);
                        desc.min = desc.min.min(down);
                        desc.max = desc.max.max(down);
                    }
                    assert_eq!(
                        report.claim.value.peers[j].ascending, asc,
                        "ascending {limits:?}, peer {j}"
                    );
                    assert_eq!(
                        report.claim.value.peers[j].descending, desc,
                        "descending {limits:?}, peer {j}"
                    );
                }
            }
        }
    }
}

#[test]
fn peer_population_and_definition_never_shrink_or_restate_silently() {
    let inputs = vec![bounded("a", 1, 2), bounded("b", 3, 4), bounded("c", 5, 6)];
    let req = request(&inputs);
    assert!(
        compare(&req, &inputs[..2])
            .unwrap_err()
            .what
            .contains("missing=[c]")
    );
    let mut duplicate = inputs.clone();
    duplicate[2] = inputs[1].clone();
    assert!(compare(&req, &duplicate).is_err());
    let mut changed = inputs.clone();
    let mut value = changed[1].value.clone();
    value
        .definition
        .fields
        .insert("inventory".into(), "excluded".into());
    changed[1] = rebind(&changed[1], value);
    let refusal = compare(&req, &changed).unwrap_err();
    assert!(refusal.what.contains("definition mismatch inventory"));
    assert!(refusal.what.contains("a=included, b=excluded"));
    let mut value = changed[1].value.clone();
    value.definition.fields.remove("inventory");
    changed[1] = rebind(&changed[1], value);
    assert!(
        compare(&req, &changed)
            .unwrap_err()
            .what
            .contains("missing definition field inventory")
    );
}

#[test]
fn peer_sources_and_temporal_support_remain_bound() {
    let inputs = vec![
        supplied("a", Metric::Aisc, "1600.0"),
        supplied("b", Metric::Aisc, "1700"),
    ];
    assert_eq!(inputs[0].value.interval.lo, Rat::new(31999, 20).unwrap());
    assert_eq!(inputs[0].value.interval.hi, Rat::new(32001, 20).unwrap());
    let mut req = request(&inputs);
    let mut forged = inputs.clone();
    forged[0].value.interval.lo = Rat::from_integer(0);
    assert!(
        compare(&req, &forged)
            .unwrap_err()
            .what
            .contains("canonical interpretation")
    );
    req.as_of = "2031-01-01".into();
    assert!(
        compare(&req, &inputs)
            .unwrap_err()
            .what
            .contains("after the selected evidence cut")
    );
    req = request(&inputs);
    let mut changed = inputs.clone();
    let mut value = changed[0].value.clone();
    value.published_at = "2030-06-01".into();
    changed[0] = rebind(&changed[0], value);
    assert!(
        compare(&req, &changed)
            .unwrap_err()
            .what
            .contains("before the year ended")
    );
    req.claim = Some(RankClaim {
        issuer: "absent".into(),
        order: RankOrder::Lowest,
        at_most: 1,
    });
    assert!(compare(&req, &inputs).is_err());
}

#[test]
fn peer_transcription_binder_checks_readers_definition_units_and_document() {
    let original = row("a", Metric::Aisc, "1600");
    let doc = document("a");
    for changed in {
        let mut rows = Vec::new();
        let mut r = original.clone();
        r.readers.pop();
        rows.push(r);
        let mut r = original.clone();
        r.readers[1] = r.readers[0].clone();
        rows.push(r);
        let mut r = original.clone();
        r.doc_sha256 = "22".repeat(32);
        rows.push(r);
        let mut r = original.clone();
        r.unit = "USD/lb".into();
        rows.push(r);
        let mut r = original.clone();
        r.period = "2030H1".into();
        rows.push(r);
        let mut r = original.clone();
        r.basis = r.basis.replace("definition_page=2", "definition_page=3");
        rows.push(r);
        let mut r = original.clone();
        r.basis = r.basis.replace("denominator=sold", "denominator=unstated");
        rows.push(r);
        let mut r = original.clone();
        r.token = "1500 - 1600".into();
        r.value = parse_token(&r.token).unwrap();
        rows.push(r);
        let mut r = original.clone();
        r.basis.push_str(";bridge=transferred");
        rows.push(r);
        rows
    } {
        assert!(
            source::bind(
                "a",
                Metric::Aisc,
                2030,
                &doc,
                &changed,
                EvidenceClass::Assumed
            )
            .is_err()
        );
    }
}

#[test]
fn peer_gold_production_and_ordering_have_a_positive_path() {
    let inputs = vec![
        supplied("a", Metric::GoldProduction, "4000.0"),
        supplied("b", Metric::GoldProduction, "3000.0"),
    ];
    let mut req = request(&inputs);
    req.claim = Some(RankClaim {
        issuer: "a".into(),
        order: RankOrder::Highest,
        at_most: 1,
    });
    let report = compare(&req, &inputs).unwrap();
    assert_eq!(report.claim.value.verdict, Some(Verdict::Supported));
    assert_eq!(report.inputs.len(), 2);
    let mut reversed = inputs.clone();
    reversed.reverse();
    req.issuers.reverse();
    assert_eq!(
        compare(&req, &reversed).unwrap().claim.claim_id,
        report.claim.claim_id
    );
}

#[test]
fn capital_peer_ranks_preserve_scope_exact_signed_amounts_and_extensive_support() {
    let mut identities = std::collections::BTreeSet::new();
    for metric in [
        Metric::CapexTotal,
        Metric::CapexSustaining,
        Metric::CapexProject,
    ] {
        let inputs = vec![
            supplied("a", metric, "-1.25"),
            supplied("b", metric, "0.00"),
            supplied("c", metric, "2.50"),
        ];
        assert_eq!(metric.unit(), "USD_m");
        assert_eq!(inputs[0].additivity, AdditivityClass::ExtensiveAdditive);
        assert_eq!(inputs[0].value.interval.lo, Rat::new(-251, 200).unwrap());
        assert_eq!(inputs[1].value.interval.hi, Rat::new(1, 200).unwrap());
        let mut req = request(&inputs);
        req.claim = Some(RankClaim {
            issuer: "a".into(),
            order: RankOrder::Lowest,
            at_most: 1,
        });
        let report = compare(&req, &inputs).unwrap();
        assert_eq!(report.claim.value.verdict, Some(Verdict::Supported));
        for (i, issuer) in ["a", "b", "c"].into_iter().enumerate() {
            assert_eq!(
                rank(&report, issuer).ascending,
                RankBounds {
                    min: i + 1,
                    max: i + 1
                }
            );
        }
        assert_eq!(report.claim.parents.len(), 3);
        assert_eq!(report.claim.value.definition.fields["metal"], "all");
        assert_eq!(report.claim.value.definition.fields["denominator"], "none");
        assert!(
            !report
                .claim
                .value
                .definition
                .fields
                .contains_key("allocation")
        );
        identities.insert(report.claim.claim_id);
        let mut reversed = inputs.clone();
        reversed.reverse();
        req.issuers.reverse();
        assert_eq!(compare(&req, &reversed).unwrap(), report);
    }
    assert_eq!(
        identities.len(),
        3,
        "capital scopes have distinct Claim identities"
    );
}

#[test]
fn capital_peer_definitions_cannot_hide_missing_or_different_treatments() {
    let original = vec![
        supplied("a", Metric::CapexTotal, "100.0"),
        supplied("b", Metric::CapexTotal, "200.0"),
    ];
    let req = request(&original);
    for (field, other) in [
        ("timing", "accrual"),
        ("leases", "excluded"),
        ("exploration", "excluded"),
        ("stripping", "excluded"),
        ("capitalized_interest", "excluded"),
        ("acquisitions", "included"),
        ("disposal_proceeds", "included"),
        ("ownership", "full"),
        ("operations", "continuing"),
    ] {
        let mut inputs = original.clone();
        let mut value = inputs[1].value.clone();
        value.definition.fields.insert(field.into(), other.into());
        inputs[1] = rebind(&inputs[1], value.clone());
        assert!(
            compare(&req, &inputs)
                .unwrap_err()
                .what
                .contains(&format!("definition mismatch {field}"))
        );
        value.definition.fields.remove(field);
        inputs[1] = rebind(&inputs[1], value);
        assert!(
            compare(&req, &inputs)
                .unwrap_err()
                .what
                .contains(&format!("missing definition field {field}"))
        );
    }
    for (from, to) in [
        ("metal=all", "metal=gold"),
        ("denominator=none", "denominator=sold"),
        ("scope=company", "scope=site"),
        ("metric=capex-total", "metric=capex-project"),
        ("timing=cash", "timing=unstated"),
        ("leases=included", "leases=unstated"),
    ] {
        let mut reading = row("a", Metric::CapexTotal, "100");
        reading.basis = reading.basis.replace(from, to);
        assert!(
            source::bind(
                "a",
                Metric::CapexTotal,
                2030,
                &document("a"),
                &reading,
                EvidenceClass::Assumed
            )
            .is_err(),
            "{from} -> {to}"
        );
    }
    let mut reading = row("a", Metric::CapexTotal, "100");
    reading.unit = "USD".into();
    assert!(
        source::bind(
            "a",
            Metric::CapexTotal,
            2030,
            &document("a"),
            &reading,
            EvidenceClass::Assumed
        )
        .is_err()
    );
    let inputs = vec![
        original[0].clone(),
        supplied("b", Metric::CapexProject, "200.0"),
    ];
    assert!(
        compare(&req, &inputs).is_err(),
        "a project amount cannot stand in for the total"
    );
}

#[test]
fn copper_peer_ranks_preserve_signed_costs_zero_production_and_exact_precision() {
    for metric in [
        Metric::CopperProduction,
        Metric::CopperC1,
        Metric::CopperAisc,
    ] {
        let first = if metric.is_production() {
            "400.00"
        } else {
            "-0.50"
        };
        let inputs = vec![
            supplied("a", metric, first),
            supplied("b", metric, "0.00"),
            supplied("c", metric, "2.75"),
        ];
        let mut req = request(&inputs);
        req.claim = Some(RankClaim {
            issuer: "a".into(),
            order: if metric.is_production() {
                RankOrder::Highest
            } else {
                RankOrder::Lowest
            },
            at_most: 1,
        });
        let report = compare(&req, &inputs).unwrap();
        assert_eq!(report.claim.value.verdict, Some(Verdict::Supported));
        assert_eq!(report.claim.parents.len(), 3);
        assert_eq!(report.claim.value.definition.fields["metal"], "copper");
        assert_eq!(inputs[1].value.interval.lo, Rat::new(-1, 200).unwrap());
        assert_eq!(inputs[1].value.interval.hi, Rat::new(1, 200).unwrap());
        if !metric.is_production() {
            assert_eq!(inputs[0].value.interval.lo, Rat::new(-101, 200).unwrap());
            assert_eq!(inputs[0].value.interval.hi, Rat::new(-99, 200).unwrap());
        }
        let mut reversed = inputs.clone();
        reversed.reverse();
        req.issuers.reverse();
        assert_eq!(
            compare(&req, &reversed).unwrap().claim.claim_id,
            report.claim.claim_id
        );
        assert!(
            compare(&req, &inputs[..2])
                .unwrap_err()
                .what
                .contains("missing=[c]")
        );
        req.as_of = "2031-01-31".into();
        assert!(
            compare(&req, &inputs)
                .unwrap_err()
                .what
                .contains("after the selected evidence cut")
        );
    }
}

#[test]
fn produced_cost_peers_keep_printed_intervals_and_bind_the_denominator() {
    for metric in [
        Metric::Aisc,
        Metric::GoldTcc,
        Metric::CopperC1,
        Metric::CopperAisc,
    ] {
        let sold = vec![supplied("a", metric, "1.00"), supplied("b", metric, "2.00")];
        let produced = [("a", "1.00"), ("b", "2.00")]
            .into_iter()
            .map(|(issuer, token)| {
                let mut reading = row(issuer, metric, token);
                reading.basis = reading
                    .basis
                    .replace("denominator=sold", "denominator=produced");
                source::bind(
                    issuer,
                    metric,
                    2030,
                    &document(issuer),
                    &reading,
                    EvidenceClass::Assumed,
                )
                .unwrap()
            })
            .collect::<Vec<_>>();
        let req = request(&produced);
        let report = compare(&req, &produced).unwrap();
        assert_eq!(
            report.claim.value.definition.fields["denominator"],
            "produced"
        );
        assert_eq!(rank(&report, "a").ascending, RankBounds { min: 1, max: 1 });
        assert_eq!(rank(&report, "b").ascending, RankBounds { min: 2, max: 2 });
        assert_eq!(produced[0].value.interval.lo, Rat::new(199, 200).unwrap());
        assert_eq!(produced[0].value.interval.hi, Rat::new(201, 200).unwrap());
        for (before, after) in sold.iter().zip(&produced) {
            assert_eq!(before.value.interval, after.value.interval);
            assert_eq!(before.value.raw_token, after.value.raw_token);
            assert_eq!(before.value.source, after.value.source);
            assert_eq!(
                before.value.definition_source,
                after.value.definition_source
            );
            assert_ne!(before.claim_id, after.claim_id);
        }
        assert_ne!(
            report.claim.claim_id,
            compare(&req, &sold).unwrap().claim.claim_id
        );
        let mixed = vec![sold[0].clone(), produced[1].clone()];
        let refusal = compare(&req, &mixed).unwrap_err();
        assert_eq!(refusal.code, "FMINE-REF-105");
        assert!(
            refusal
                .what
                .contains("definition mismatch denominator: a=sold, b=produced")
        );
        let mut forged = produced;
        forged[0]
            .value
            .definition
            .fields
            .insert("denominator".into(), "sold".into());
        assert_eq!(compare(&req, &forged).unwrap_err().code, "FMINE-REF-507");
    }
}

#[test]
fn gold_tcc_ranks_signed_source_costs_without_borrowing_aisc_or_royalty_treatment() {
    let inputs = ["a", "b", "c", "d"]
        .into_iter()
        .zip(["-1.25", "0.00", "2.50", "3.75"])
        .map(|(issuer, token)| supplied(issuer, Metric::GoldTcc, token))
        .collect::<Vec<_>>();
    let mut req = request(&inputs);
    req.claim = Some(RankClaim {
        issuer: "a".into(),
        order: RankOrder::Lowest,
        at_most: 1,
    });
    let report = compare(&req, &inputs).unwrap();
    assert_eq!(report.claim.value.request.metric, Metric::GoldTcc);
    assert_eq!(report.claim.value.verdict, Some(Verdict::Supported));
    assert_eq!(
        report.claim.value.definition.fields["royalties"],
        "included"
    );
    assert_eq!(report.claim.value.definition.fields["ga"], "excluded");
    assert_eq!(inputs[0].value.interval.lo, Rat::new(-251, 200).unwrap());
    assert_eq!(inputs[0].value.interval.hi, Rat::new(-249, 200).unwrap());
    assert_eq!(inputs[1].value.interval.lo, Rat::new(-1, 200).unwrap());
    assert_eq!(inputs[1].value.interval.hi, Rat::new(1, 200).unwrap());
    for (i, issuer) in ["a", "b", "c", "d"].into_iter().enumerate() {
        assert_eq!(
            rank(&report, issuer).ascending,
            RankBounds {
                min: i + 1,
                max: i + 1
            }
        );
    }
    let mut reversed = inputs.clone();
    reversed.reverse();
    assert_eq!(
        compare(&req, &reversed).unwrap().claim.claim_id,
        report.claim.claim_id
    );
    let mut mixed = inputs.clone();
    mixed[3] = supplied("d", Metric::Aisc, "3.75");
    assert!(
        compare(&req, &mixed).is_err(),
        "AISC cannot become TCC because its unit matches"
    );

    for (replacement, reason) in [
        ("royalties=excluded", "definition mismatch royalties"),
        ("", "missing definition field royalties"),
    ] {
        let mut reading = row("d", Metric::GoldTcc, "3.75");
        reading.basis = reading.basis.replace("royalties=included", replacement);
        if replacement.is_empty() {
            reading.basis = reading.basis.replace(";;", ";");
            assert!(
                source::bind(
                    "d",
                    Metric::GoldTcc,
                    2030,
                    &document("d"),
                    &reading,
                    EvidenceClass::Assumed
                )
                .unwrap_err()
                .what
                .contains(reason)
            );
        } else {
            let mut peers = inputs.clone();
            peers[3] = source::bind(
                "d",
                Metric::GoldTcc,
                2030,
                &document("d"),
                &reading,
                EvidenceClass::Assumed,
            )
            .unwrap();
            assert!(compare(&req, &peers).unwrap_err().what.contains(reason));
        }
    }
}

#[test]
fn copper_peer_sources_never_infer_metal_units_denominator_or_c1_identity() {
    for metric in [
        Metric::CopperProduction,
        Metric::CopperC1,
        Metric::CopperAisc,
    ] {
        let original = row("a", metric, "2.50");
        let mut wrong_unit = original.clone();
        wrong_unit.unit = if metric.is_production() {
            "Mlb"
        } else {
            "USD/oz"
        }
        .into();
        let mut wrong_metal = original.clone();
        wrong_metal.basis = wrong_metal.basis.replace("metal=copper", "metal=gold");
        let mut wrong_denominator = original.clone();
        wrong_denominator.basis = if metric.is_production() {
            wrong_denominator
                .basis
                .replace("denominator=produced", "denominator=sold")
        } else {
            wrong_denominator
                .basis
                .replace("denominator=sold", "denominator=unstated")
        };
        for wrong in [wrong_unit, wrong_metal, wrong_denominator] {
            assert!(
                source::bind(
                    "a",
                    metric,
                    2030,
                    &document("a"),
                    &wrong,
                    EvidenceClass::Assumed
                )
                .is_err()
            );
        }
    }
    let c1 = supplied("a", Metric::CopperC1, "2.50");
    let aisc = supplied("b", Metric::CopperAisc, "2.50");
    assert!(compare(&request(&[c1.clone(), aisc.clone()]), &[c1.clone(), aisc]).is_err());
    let unprinted = row("a", Metric::CopperProduction, "-0.01");
    assert!(
        source::bind(
            "a",
            Metric::CopperProduction,
            2030,
            &document("a"),
            &unprinted,
            EvidenceClass::Assumed
        )
        .is_err()
    );
    let mut peers = vec![c1, supplied("b", Metric::CopperC1, "2.00")];
    let req = request(&peers);
    let mut value = peers[1].value.clone();
    value
        .definition
        .fields
        .insert("royalties".into(), "included".into());
    peers[1] = rebind(&peers[1], value);
    assert!(
        compare(&req, &peers)
            .unwrap_err()
            .what
            .contains("definition mismatch royalties")
    );
    let mut value = peers[1].value.clone();
    value.definition.fields.remove("royalties");
    peers[1] = rebind(&peers[1], value);
    assert!(
        compare(&req, &peers)
            .unwrap_err()
            .what
            .contains("missing definition field royalties")
    );
}

/// BD-355 acceptance criteria 1 & 3 (seeded Philox property test):
/// 1. Across randomized multi-peer closed rounding boxes and all 8 metrics, every sampled true
///    value vector inside the boxes yields competition ranks contained in each peer's rank bounds,
///    and every Supported/Unsupported verdict holds uniformly over all sampled interior vectors.
/// 2. Whenever any peer differs on any definition field with no registered bridge, comparison
///    always refuses (`FMINE-REF-105`), naming the differing field. Attempting to restate the
///    mismatched peer onto one basis in-place (`FMINE-REF-507`), injecting an unbridged bridge
///    tag (`FMINE-REF-104`), or dropping the mismatched peer (`FMINE-REF-202`) never turns a
///    refusal into a verdict.
#[test]
fn property_true_rank_containment_and_unbridged_definition_refusal_invariance() {
    use fmine_core::rand::{PhiloxStream, RngKey};

    let mut rng = PhiloxStream::new(RngKey {
        seed_root: 0x00BD_3551,
        partition: 0,
        domain: 0,
        var_group: 0,
        realization: 0,
        brick: 0,
    });
    let metrics = [
        Metric::Aisc,
        Metric::GoldProduction,
        Metric::CopperProduction,
        Metric::CopperC1,
        Metric::CopperAisc,
        Metric::CapexTotal,
        Metric::CapexSustaining,
        Metric::CapexProject,
    ];
    let alt_value = |field: &str, current: &str| -> &'static str {
        match field {
            "ownership" => {
                if current == "attributable" {
                    "full"
                } else {
                    "attributable"
                }
            }
            "operations" => {
                if current == "all" {
                    "continuing"
                } else {
                    "all"
                }
            }
            "allocation" => {
                if current == "by_product" {
                    "co_product"
                } else {
                    "by_product"
                }
            }
            "credits" => {
                if current == "separate_line" {
                    "excluded"
                } else {
                    "separate_line"
                }
            }
            "reclamation" => {
                if current == "operating_only" {
                    "all_sites"
                } else {
                    "operating_only"
                }
            }
            "accounting" => {
                if current == "as_reported" {
                    "historical_cost"
                } else {
                    "as_reported"
                }
            }
            "timing" => {
                if current == "cash" {
                    "accrual"
                } else {
                    "cash"
                }
            }
            _ => {
                if current == "included" {
                    "excluded"
                } else {
                    "included"
                }
            }
        }
    };

    for trial in 0..200_usize {
        let metric = metrics[trial % metrics.len()];
        let n = 2 + (rng.next_u64() as usize % 7); // 2..=8 peers
        let mut inputs = Vec::with_capacity(n);
        let mut boxes = Vec::with_capacity(n);
        for idx in 0..n {
            let issuer = format!("synth_{idx}");
            let base = if metric.is_production() {
                (rng.next_u64() % 5_000) as i128
            } else {
                (rng.next_u64() % 5_000) as i128 - 1_000
            };
            let width = (rng.next_u64() % 120) as i128; // half-width in tenths
            let lo = Rat::new(base * 10, 10).unwrap();
            let hi = Rat::new(base * 10 + width, 10).unwrap();
            let raw = supplied(&issuer, metric, "100");
            let mut val = raw.value.clone();
            val.interval = Interval {
                lo,
                hi,
                lo_strict: false,
                hi_strict: false,
            };
            inputs.push(rebind(&raw, val));
            boxes.push((base * 10, base * 10 + width));
        }

        let claim_idx = rng.next_u64() as usize % n;
        let claim_order = if rng.next_u64().is_multiple_of(2) {
            RankOrder::Lowest
        } else {
            RankOrder::Highest
        };
        let claim_at_most = 1 + (rng.next_u64() as usize % n);
        let mut req = request(&inputs);
        req.claim = Some(RankClaim {
            issuer: format!("synth_{claim_idx}"),
            order: claim_order,
            at_most: claim_at_most,
        });

        let report = compare(&req, &inputs).expect("matching definitions compare");
        report.claim.check_id().expect("valid derived Claim id");
        let verdict = report.claim.value.verdict.expect("claim verdict present");

        // Sample 16 true value vectors inside [lo_i, hi_i]: all-lo, all-hi, midpoints, and random interior points.
        for sample in 0..16_usize {
            let true_vals: Vec<i128> = boxes
                .iter()
                .map(|&(lo10, hi10)| match sample {
                    0 => lo10 * 2,
                    1 => hi10 * 2,
                    2 => lo10 + hi10,
                    _ => {
                        let span = (hi10 - lo10) * 2;
                        if span == 0 {
                            lo10 * 2
                        } else {
                            lo10 * 2 + (rng.next_u64() as i128 % (span + 1))
                        }
                    }
                })
                .collect();

            for j in 0..n {
                let true_asc = 1 + true_vals.iter().filter(|&&v| v < true_vals[j]).count();
                let true_desc = 1 + true_vals.iter().filter(|&&v| v > true_vals[j]).count();
                let peer = &report.claim.value.peers[j];
                assert!(
                    (peer.ascending.min..=peer.ascending.max).contains(&true_asc),
                    "trial {trial} sample {sample} peer {j}: true asc {true_asc} outside {:?}",
                    peer.ascending
                );
                assert!(
                    (peer.descending.min..=peer.descending.max).contains(&true_desc),
                    "trial {trial} sample {sample} peer {j}: true desc {true_desc} outside {:?}",
                    peer.descending
                );
                if j == claim_idx {
                    let true_rank = match claim_order {
                        RankOrder::Lowest => true_asc,
                        RankOrder::Highest => true_desc,
                    };
                    match verdict {
                        Verdict::Supported => assert!(
                            true_rank <= claim_at_most,
                            "trial {trial}: Supported violated by true rank {true_rank} > {claim_at_most}"
                        ),
                        Verdict::Unsupported => assert!(
                            true_rank > claim_at_most,
                            "trial {trial}: Unsupported violated by true rank {true_rank} <= {claim_at_most}"
                        ),
                        Verdict::Indeterminate => {}
                    }
                }
            }
        }

        // Property B: pick any variable definition field and introduce a mismatch on a non-zero peer.
        let mutable_fields: Vec<&str> = inputs[0]
            .value
            .definition
            .fields
            .keys()
            .map(String::as_str)
            .filter(|k| !matches!(*k, "metric" | "scope" | "metal" | "denominator"))
            .collect();
        let field = mutable_fields[rng.next_u64() as usize % mutable_fields.len()];
        let target_idx = 1 + (rng.next_u64() as usize % (n - 1));
        let mut mismatched = inputs.clone();
        let current_val = mismatched[target_idx].value.definition.fields[field].clone();
        let new_val = alt_value(field, &current_val);
        let mut altered_val = mismatched[target_idx].value.clone();
        altered_val
            .definition
            .fields
            .insert(field.into(), new_val.into());
        mismatched[target_idx] = rebind(&mismatched[target_idx], altered_val);

        let err = compare(&req, &mismatched).expect_err("definition mismatch must refuse");
        assert_eq!(err.code, "FMINE-REF-105", "trial {trial}: {err}");
        assert!(
            err.what.contains(&format!("definition mismatch {field}")),
            "trial {trial}: refusal must name field {field}, got {}",
            err.what
        );

        // Unbridged restatement attempt 1: silently overwriting PeerReading.definition without a
        // cited bridge/canonical source re-binding must refuse (FMINE-REF-507), never emit a verdict.
        let mut forged_restate = mismatched.clone();
        forged_restate[target_idx]
            .value
            .definition
            .fields
            .insert(field.into(), current_val);
        let forged_err =
            compare(&req, &forged_restate).expect_err("unbridged in-place restatement must refuse");
        assert_eq!(
            forged_err.code, "FMINE-REF-507",
            "trial {trial}: {forged_err}"
        );

        // Unbridged restatement attempt 2: injecting a bridge/restatement key into transcription basis
        // must refuse at source::bind (FMINE-REF-104).
        let mut bridged_row = row(&format!("synth_{target_idx}"), metric, "100");
        bridged_row.basis.push_str(";bridge=transferred");
        let bridge_err = source::bind(
            &format!("synth_{target_idx}"),
            metric,
            2030,
            &document(&format!("synth_{target_idx}")),
            &bridged_row,
            EvidenceClass::Assumed,
        )
        .expect_err("unbridged transferred bridge tag must refuse");
        assert_eq!(
            bridge_err.code, "FMINE-REF-104",
            "trial {trial}: {bridge_err}"
        );

        // Unbridged restatement attempt 3: dropping the incompatible peer to leave a uniform subset
        // against the declared request must refuse (FMINE-REF-202).
        let mut dropped = mismatched;
        dropped.remove(target_idx);
        let drop_err =
            compare(&req, &dropped).expect_err("dropping mismatched peer must refuse whole set");
        assert_eq!(drop_err.code, "FMINE-REF-202", "trial {trial}: {drop_err}");
    }
}
