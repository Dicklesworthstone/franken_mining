#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::{
        CardVersion, InputRequirement, InputValue, OutputScale, RecoveryCorrection, RecoveryScope,
        RouteAssumption, TEST_WORK_METRIC, TestWorkCard,
    };
    use fmine_claim::{AdditivityClass, Confidentiality, Representation, SpatialSupport};
    use fmine_core::anchor::SourceAnchor;
    use fmine_core::hash::sha256;
    use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState};
    use fmine_time::ValidTime;

    fn q(s: &str) -> ExactQty {
        ExactQty::from_decimal_str(s).unwrap()
    }

    fn make_source<T>(metric: &str, value: T, tag: &str) -> Claim<T> {
        Claim::new(
            metric,
            value,
            tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::NonAdditive,
            EvidenceClass::Assumed,
            EpistemicStatus::KnownKnown,
            KnowledgeState::Known,
            Confidentiality::public(),
            vec![],
            vec![],
            vec![SourceAnchor::new(
                "crates/fmine-plant/src/cards/coverage.rs",
                sha256(b"geomet-coverage-test-anchor").0,
                "synthetic geomet coverage test",
            )],
        )
    }

    fn make_recovery_model(domain: &str) -> RecoveryModel {
        let scope = RecoveryScope {
            circuit: "cil-main".into(),
            material_domain: domain.into(),
            dry_basis: "matched-total-dry-matter/v1".into(),
            element: "Au".into(),
        };
        let card = TestWorkCard {
            version: CardVersion {
                id: "tw-1".into(),
                revision: "v1".into(),
            },
            scope,
            valid_time: ValidTime {
                start_ns: 0,
                end_ns: 1_000,
            },
            input_units: BTreeMap::from([(
                "Au".into(),
                InputRequirement {
                    measurand: "total-Au/dry".into(),
                    unit: InputUnit::GramsPerDryMetricTonne,
                    lower: q("0"),
                    upper: q("25"),
                    lower_inclusive: true,
                    upper_inclusive: true,
                },
            )]),
            formula: "0.80 + 0.005 * Au".into(),
            output_scale: OutputScale::Fraction,
        };
        let card_tag = card.canonical_tag();
        let card_claim = make_source(TEST_WORK_METRIC, card, &card_tag);
        let corr = RecoveryCorrection {
            version: CardVersion {
                id: "corr-1".into(),
                revision: "v1".into(),
            },
            test_work: card_claim.claim_id,
            additive_fraction: q("0"),
            upper_cap_fraction: None,
            fit_validity: None,
        };
        let corr_tag = corr.canonical_tag();
        let corr_claim = make_source(crate::cards::CORRECTION_METRIC, corr, &corr_tag);
        let route = RouteAssumption {
            version: CardVersion {
                id: "route-1".into(),
                revision: "v1".into(),
            },
            test_work: card_claim.claim_id,
            route: "CIL".into(),
        };
        let route_tag = route.canonical_tag();
        let route_claim = make_source(crate::cards::ROUTE_METRIC, route, &route_tag);
        RecoveryModel::compile(&card_claim, &[], &corr_claim, &route_claim).unwrap()
    }

    fn make_inputs(model: &RecoveryModel, grade: ExactQty) -> Claim<RecoveryInputs> {
        let inp = RecoveryInputs {
            scope: model.test_work().value.scope.clone(),
            interval: ValidTime {
                start_ns: 10,
                end_ns: 20,
            },
            values: BTreeMap::from([(
                "Au".into(),
                InputValue {
                    measurand: "total-Au/dry".into(),
                    unit: InputUnit::GramsPerDryMetricTonne,
                    value: grade,
                },
            )]),
        };
        let tag = inp.canonical_tag();
        make_source(crate::cards::INPUT_METRIC, inp, &tag)
    }

    fn synthetic_smu_20() -> Vec<SmuBlockDatum> {
        // 20 SMU blocks with head grades 1.0, 2.0, ..., 20.0 g/t (100 t each).
        (1..=20)
            .map(|i| {
                let g = ExactQty::from_integer(i);
                SmuBlockDatum {
                    block_id: format!("smu-{i:02}"),
                    variable_value: g,
                    dry_tonnes: ExactInterval::point(ExactQty::from_integer(100)),
                    grade_g_per_t: ExactInterval::point(g),
                }
            })
            .collect()
    }

    #[test]
    fn smu_coverage_switches_target_mode_at_ten_samples_and_renders_bands() {
        let blocks = synthetic_smu_20();
        let dom = DomainId::parse("oxide-north").unwrap();

        // Fewer than 10 tested samples -> FivePointCore [5, 25, 50, 75, 95] (E389).
        let five_samples = vec![
            TestedCoordinate {
                sample_id: "s05".into(),
                value: q("1"),
            },
            TestedCoordinate {
                sample_id: "s25".into(),
                value: q("5"),
            },
            TestedCoordinate {
                sample_id: "s50".into(),
                value: q("10"),
            },
            TestedCoordinate {
                sample_id: "s75".into(),
                value: q("15"),
            },
        ];
        let rep5 = CoverageReport::from_smu_distribution(
            "cov-e389-small",
            dom.clone(),
            "Au",
            InputUnit::GramsPerDryMetricTonne,
            1_000,
            &blocks,
            &five_samples,
            vec![],
        )
        .unwrap();
        let d5 = rep5.domain(&dom).unwrap();
        assert_eq!(d5.target_mode, CoverageTargetMode::FivePointCore);
        assert_eq!(d5.target_percentiles, FIVE_POINT_TARGETS);
        assert_eq!(d5.covered_target_percentiles, vec![5, 25, 50, 75]);
        assert_eq!(d5.missing_target_percentiles, vec![95]);
        assert!(!d5.meets_target_coverage());

        let md = rep5.render_markdown();
        assert!(md.contains("five_point_core"));
        assert!(md.contains("P00-P05"));
        assert!(md.contains("Uncovered (OutsideValidity)"));
        let json = rep5.render_json();
        assert!(json.contains("\"target_mode\":\"five_point_core\""));
        assert!(json.contains("\"missing_target_percentiles\":[95]"));

        // 10 distinct samples -> EveryFifthPercentile [5, 10, ..., 95].
        let ten_samples: Vec<_> = (1..=10)
            .map(|i| TestedCoordinate {
                sample_id: format!("s-{i:02}"),
                value: ExactQty::from_integer(i),
            })
            .collect();
        let rep10 = CoverageReport::from_smu_distribution(
            "cov-e389-full",
            dom.clone(),
            "Au",
            InputUnit::GramsPerDryMetricTonne,
            1_000,
            &blocks,
            &ten_samples,
            vec![],
        )
        .unwrap();
        let d10 = rep10.domain(&dom).unwrap();
        assert_eq!(d10.target_mode, CoverageTargetMode::EveryFifthPercentile);
        assert_eq!(d10.target_percentiles, EVERY_FIFTH_TARGETS);
        assert_eq!(
            d10.covered_target_percentiles,
            vec![5, 10, 15, 20, 25, 30, 35, 40, 45, 50]
        );
        assert_eq!(
            d10.missing_target_percentiles,
            vec![55, 60, 65, 70, 75, 80, 85, 90, 95]
        );
    }

    #[test]
    fn card_outside_covered_bands_renders_outside_validity_even_inside_card_box() {
        let blocks = synthetic_smu_20();
        let dom = DomainId::parse("oxide-north").unwrap();
        // Only test P00-P05 (grade 1) and P45-P50 (grade 10).
        let samples = vec![
            TestedCoordinate {
                sample_id: "s-low".into(),
                value: q("1"),
            },
            TestedCoordinate {
                sample_id: "s-mid".into(),
                value: q("10"),
            },
        ];
        let report = CoverageReport::from_smu_distribution(
            "cov-card-gate",
            dom.clone(),
            "Au",
            InputUnit::GramsPerDryMetricTonne,
            5_000,
            &blocks,
            &samples,
            vec![],
        )
        .unwrap();
        let model = make_recovery_model(dom.as_str());

        // Grade 10.0 g/t lies in covered band P45-P50 -> InsideCoveredBands with receipt.
        let in_inputs = make_inputs(&model, q("10"));
        let in_verdict = evaluate_card_against_coverage(&model, &in_inputs, &report, &dom).unwrap();
        match in_verdict {
            CardCoverageVerdict::InsideCoveredBands {
                matched_band_id,
                receipt,
                ..
            } => {
                assert_eq!(matched_band_id, "P45-P50");
                assert!((receipt.claim().value.recovery_fraction.value() - 0.85).abs() < 1e-12);
            }
            other => panic!("expected InsideCoveredBands, got {other:?}"),
        }

        // Grade 18.0 g/t is inside the card's [0, 25] validity box, BUT in uncovered band P85-P90
        // -> MUST render OutsideValidity!
        let out_inputs = make_inputs(&model, q("18"));
        assert!(model.evaluate(&out_inputs).is_ok());
        let out_verdict =
            evaluate_card_against_coverage(&model, &out_inputs, &report, &dom).unwrap();
        assert!(out_verdict.is_outside_validity());
        match out_verdict {
            CardCoverageVerdict::OutsideValidity {
                untested_band_id,
                query_value,
                ..
            } => {
                assert_eq!(untested_band_id.as_deref(), Some("P85-P90"));
                assert_eq!(query_value, q("18"));
            }
            other => panic!("expected OutsideValidity, got {other:?}"),
        }
    }

    #[test]
    fn band_missing_metal_refuses_naming_band() {
        let dom = DomainId::parse("sulfide-west").unwrap();
        let report = CoverageReport::from_domain_bands(
            "cov-missing-metal",
            1_000,
            vec![DomainCoverageSpec {
                domain_id: dom.clone(),
                variable_name: "Au".into(),
                unit: InputUnit::GramsPerDryMetricTonne,
                as_of_ns: 1_000,
                bands: vec![CoverageBand {
                    band_id: "B-MISSING".into(),
                    lower_percentile: 0,
                    upper_percentile: 100,
                    value_bounds: ExactInterval::new(q("0"), q("10")).unwrap(),
                    lower_inclusive: true,
                    upper_inclusive: true,
                    dry_tonnes: Some(ExactInterval::point(q("100"))),
                    grade_g_per_t: None,
                    contained_metal_grams: None,
                    tested_sample_ids: BTreeSet::new(),
                }],
                out_of_smu_range_sample_ids: BTreeSet::new(),
                declared_interactions: vec![],
            }],
        )
        .unwrap();
        let err = report.domain(&dom).unwrap().bands[0]
            .contained_metal()
            .unwrap_err();
        assert_eq!(err.code, RefusalCode::NotObservable202.spec().code);
        assert!(err.what.contains("B-MISSING"));
    }
}
