//! Synthetic complete populations and literal arithmetic; no geological or testwork qualification.
//! Determinism: Exact (coverage), DeterministicPerIsa (guarded formula evaluation)

use super::*;
use crate::cards::{
    InputRequirement, InputValue, OutputScale, RecoveryCorrection, RecoveryInputs, RecoveryModel,
    RouteAssumption, TestWorkCard,
};
use fmine_claim::{Confidentiality, Representation};
use fmine_core::{anchor::SourceAnchor, hash::sha256};
use fmine_evidence::{EpistemicStatus, KnowledgeState};

fn q(text: &str) -> ExactQty {
    ExactQty::from_decimal_str(text).unwrap()
}
fn version(id: &str) -> CardVersion {
    CardVersion {
        id: id.into(),
        revision: "v1".into(),
    }
}
fn scope() -> RecoveryScope {
    RecoveryScope {
        circuit: "cil".into(),
        material_domain: "ore".into(),
        dry_basis: "total-dry".into(),
        element: "Au".into(),
    }
}
fn source<T>(metric: &str, value: T, tag: &str) -> Claim<T> {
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
            "crates/fmine-plant/src/cards/coverage/tests.rs",
            sha256(include_bytes!("tests.rs")).0,
            metric,
        )],
    )
}
fn input() -> CoverageInput {
    CoverageInput {
        population: version("finite-smus"),
        test_work: version("grade-card"),
        scope: scope(),
        route: "cil".into(),
        coordinate: "Au".into(),
        measurand: "total-Au/dry".into(),
        unit: InputUnit::GramsPerDryMetricTonne,
        smu_support: SpatialSupport::SmuBlock {
            dx_cm: 100,
            dy_cm: 100,
            dz_cm: 100,
        },
        population_available_ns: 1,
        as_of_ns: 10,
        valid_time: ValidTime {
            start_ns: 0,
            end_ns: 1000,
        },
        completeness_basis: "Complete invented population of 100 same-support blocks".into(),
        smus: (0..100)
            .map(|id| {
                let grade = if id < 80 { q("1") } else { q("3") };
                Smu {
                    id: format!("smu-{id:03}"),
                    primary: grade,
                    dry_tonnes: q("1"),
                    grade_g_per_t: grade,
                }
            })
            .collect(),
        samples: vec![TestworkSample {
            id: "reading-a".into(),
            origin_id: "physical-a".into(),
            primary: q("1"),
            recovery: Interval {
                lower: q("0.9"),
                upper: q("0.9"),
            },
            available_ns: 5,
            support: SpatialSupport::PointCore,
        }],
    }
}
fn claim(value: CoverageInput) -> Claim<CoverageInput> {
    let tag = value.canonical_tag();
    source(INPUT_METRIC, value, &tag)
}
fn run(value: CoverageInput) -> CoverageReceipt {
    evaluate(&claim(value)).unwrap()
}

#[test]
fn tonne_trap_retains_count_percentiles_and_exact_physical_metal() {
    let receipt = run(input());
    let report = receipt.report();
    assert_eq!(
        (
            report.total_smus,
            report.covered_smus,
            report.uncovered_smus
        ),
        (100, 80, 20)
    );
    assert_eq!(report.covered_dry_tonnes, q("80"));
    assert_eq!(report.uncovered_dry_tonnes, q("20"));
    assert_eq!(report.total_contained_grams, q("140"));
    assert_eq!(report.covered_contained_grams, q("80"));
    assert_eq!(report.uncovered_contained_grams, q("60"));
    assert_eq!(
        report
            .uncovered_contained_grams
            .checked_div(report.total_contained_grams)
            .unwrap(),
        ExactQty::new(3, 7).unwrap()
    );
    assert_eq!(report.bands.len(), 2);
    assert_eq!(
        report.bands[0].target_percentiles,
        (5_u8..=80).step_by(5).collect::<Vec<_>>()
    );
    assert_eq!(report.bands[1].target_percentiles, vec![85, 90, 95, 100]);
    assert_eq!(report.target_percentiles, vec![5, 25, 50, 75, 95]);
    // A heavier SMU changes physical quantities, never the equal-count percentile cuts.
    let mut heavier = input();
    heavier.smus[0].dry_tonnes = q("1000");
    let changed = run(heavier);
    assert_eq!(changed.report().covered_smus, 80);
    assert_eq!(
        changed.report().bands[0].target_percentiles,
        report.bands[0].target_percentiles
    );
}

#[test]
fn copies_preserve_coverage_hull_and_sparse_targets_without_erasing_provenance() {
    let base = run(input());
    let mut copied = input();
    for id in 0..12 {
        let mut row = copied.samples[0].clone();
        row.id = format!("copy-{id}");
        row.available_ns = 9;
        copied.samples.push(row);
    }
    let copy = run(copied);
    assert_eq!(copy.report(), base.report());
    assert_eq!(copy.report().unique_test_origins, 1);
    assert_ne!(
        copy.digest(),
        base.digest(),
        "every raw declaration stays bound"
    );
    let mut conflicted = input();
    let mut row = conflicted.samples[0].clone();
    row.id = "conflicting-copy".into();
    row.recovery.lower = q("0.8");
    conflicted.samples.push(row);
    assert_eq!(
        evaluate(&claim(conflicted)).unwrap_err().code,
        "FMINE-REF-105"
    );
}

#[test]
fn origin_threshold_and_recovery_hull_are_not_precision_estimates() {
    let mut value = input();
    for id in 1..10 {
        let mut row = value.samples[0].clone();
        row.id = format!("reading-{id}");
        row.origin_id = format!("physical-{id}");
        row.recovery = Interval {
            lower: q("0.7"),
            upper: q("0.95"),
        };
        value.samples.push(row);
    }
    let receipt = run(value);
    assert_eq!(receipt.report().unique_test_origins, 10);
    assert_eq!(
        receipt.report().target_percentiles,
        (5_u8..100).step_by(5).collect::<Vec<_>>()
    );
    assert_eq!(
        receipt.report().tested_recovery,
        Some(Interval {
            lower: q("0.7"),
            upper: q("0.95")
        })
    );
}

#[test]
fn ties_all_equal_and_unobserved_bands_keep_the_complete_population() {
    let mut tied = input();
    for smu in &mut tied.smus {
        smu.primary = q("1");
    }
    let receipt = run(tied.clone());
    assert_eq!(receipt.report().bands.len(), 1);
    assert_eq!(receipt.report().bands[0].lower, q("1"));
    assert_eq!(receipt.report().bands[0].upper, q("1"));
    assert_eq!(receipt.report().bands[0].target_percentiles.len(), 20);
    assert_eq!(receipt.report().covered_smus, 100);
    tied.samples.clear();
    let none = run(tied);
    assert_eq!(none.report().uncovered_smus, 100);
    assert_eq!(none.report().tested_recovery, None);
    let mut zero_grade = input();
    for smu in &mut zero_grade.smus {
        smu.grade_g_per_t = ZERO;
    }
    let zero = run(zero_grade);
    assert_eq!(zero.report().total_contained_grams, ZERO);
    assert_eq!(zero.report().total_smus, 100);
    assert_eq!(zero.report().total_dry_tonnes, q("100"));
}

#[test]
fn order_does_not_change_receipt_identity_and_source_mutation_cannot_keep_an_identity() {
    let original = input();
    let expected = run(original.clone());
    let mut reversed = original.clone();
    reversed.smus.reverse();
    reversed.samples.reverse();
    let reordered = run(reversed);
    assert_eq!(reordered.digest(), expected.digest());
    assert_eq!(reordered.report(), expected.report());
    assert_eq!(reordered.claim(), expected.claim());
    assert_ne!(
        reordered.inputs().value.smus,
        expected.inputs().value.smus,
        "original source row order remains retained"
    );
    let mut changed = claim(original);
    changed.value.smus[0].grade_g_per_t = q("2");
    assert_eq!(evaluate(&changed).unwrap_err().code, "FMINE-REF-507");
    assert_eq!(expected.claim().evidence, EvidenceClass::Assumed);
    assert_eq!(expected.claim().parents, vec![expected.inputs().claim_id]);
    assert_eq!(expected.claim().anchors, expected.inputs().anchors);
}

#[test]
fn source_support_availability_outside_population_and_capacity_refuse() {
    for primary in ["0.999", "3.001"] {
        let mut value = input();
        value.samples[0].primary = q(primary);
        assert_eq!(evaluate(&claim(value)).unwrap_err().code, "FMINE-REF-203");
    }
    let mut value = input();
    value.samples[0].available_ns = 11;
    assert_eq!(evaluate(&claim(value)).unwrap_err().code, "FMINE-REF-502");
    let mut value = input();
    value.population_available_ns = 11;
    assert_eq!(evaluate(&claim(value)).unwrap_err().code, "FMINE-REF-502");
    let mut value = input();
    value.smu_support = SpatialSupport::PointCore;
    assert_eq!(evaluate(&claim(value)).unwrap_err().code, "FMINE-REF-102");
    let mut value = input();
    value.samples[0].support = SpatialSupport::PlantLot;
    assert_eq!(evaluate(&claim(value)).unwrap_err().code, "FMINE-REF-102");
    let mut value = input();
    value.smus[0].grade_g_per_t = q("1000001");
    assert_eq!(evaluate(&claim(value)).unwrap_err().code, "FMINE-REF-109");
    let mut value = input();
    value.smus[0].dry_tonnes = ExactQty::from_integer(i128::MAX);
    assert_eq!(evaluate(&claim(value)).unwrap_err().code, "FMINE-REF-207");
}

fn model(extra: bool, revision: &str) -> RecoveryModel {
    let mut requirements = BTreeMap::from([(
        "Au".into(),
        InputRequirement {
            measurand: "total-Au/dry".into(),
            unit: InputUnit::GramsPerDryMetricTonne,
            lower: q("0"),
            upper: q("10"),
            lower_inclusive: true,
            upper_inclusive: true,
        },
    )]);
    if extra {
        requirements.insert("S".into(), requirements["Au"].clone());
    }
    let value = TestWorkCard {
        version: CardVersion {
            id: "grade-card".into(),
            revision: revision.into(),
        },
        scope: scope(),
        valid_time: ValidTime {
            start_ns: 0,
            end_ns: 1000,
        },
        input_units: requirements,
        formula: if extra {
            "0.8+0.01*Au+0*S".into()
        } else {
            "0.8+0.01*Au".into()
        },
        output_scale: OutputScale::Fraction,
    };
    let tag = value.canonical_tag();
    let test_work = source(crate::cards::TEST_WORK_METRIC, value, &tag);
    let value = RecoveryCorrection {
        version: version("correction"),
        test_work: test_work.claim_id,
        additive_fraction: ZERO,
        upper_cap_fraction: None,
        fit_validity: None,
    };
    let tag = value.canonical_tag();
    let correction = source(crate::cards::CORRECTION_METRIC, value, &tag);
    let value = RouteAssumption {
        version: version("route"),
        test_work: test_work.claim_id,
        route: "cil".into(),
    };
    let tag = value.canonical_tag();
    let route = source(crate::cards::ROUTE_METRIC, value, &tag);
    RecoveryModel::compile(&test_work, &[], &correction, &route).unwrap()
}
fn query(model: &RecoveryModel, primary: &str) -> Claim<RecoveryInputs> {
    let value = RecoveryInputs {
        scope: scope(),
        interval: ValidTime {
            start_ns: 20,
            end_ns: 30,
        },
        values: model
            .test_work()
            .value
            .input_units
            .iter()
            .map(|(name, requirement)| {
                (
                    name.clone(),
                    InputValue {
                        measurand: requirement.measurand.clone(),
                        unit: requirement.unit,
                        value: q(primary),
                    },
                )
            })
            .collect(),
    };
    let tag = value.canonical_tag();
    source(crate::cards::INPUT_METRIC, value, &tag)
}

#[test]
fn guarded_recovery_keeps_boundary_gaps_and_combined_source_claims() {
    let coverage = run(input());
    let model = model(false, "v1");
    let at = query(&model, "1");
    let original = model.evaluate(&at).unwrap();
    let covered = model.evaluate_with_coverage(&at, &coverage).unwrap();
    assert_eq!(covered.nominal(), &original);
    assert_eq!(covered.claim().value, original.claim().value);
    assert_eq!(covered.claim().evidence, EvidenceClass::Assumed);
    assert!(covered.claim().parents.contains(&coverage.claim().claim_id));
    assert!(covered.claim().parents.contains(&original.claim().claim_id));
    assert_eq!(covered.band_index(), 0);
    for value in ["1.000001", "3"] {
        let outside = query(&model, value);
        assert!(
            model.evaluate(&outside).is_ok(),
            "existing nominal box admits this coordinate"
        );
        assert_eq!(
            model
                .evaluate_with_coverage(&outside, &coverage)
                .unwrap_err()
                .code,
            "FMINE-REF-203"
        );
    }
}

#[test]
fn tested_endpoints_do_not_cover_interior_gaps() {
    let mut value = input();
    value.smus = (1..=20)
        .map(|id| Smu {
            id: format!("smu-{id:02}"),
            primary: ExactQty::from_integer(id),
            dry_tonnes: q("1"),
            grade_g_per_t: q("1"),
        })
        .collect();
    let mut upper = value.samples[0].clone();
    upper.id = "reading-upper".into();
    upper.origin_id = "physical-upper".into();
    upper.primary = q("20");
    value.samples.push(upper);
    let coverage = run(value);
    assert_eq!(coverage.report().bands.len(), 20);
    assert_eq!(coverage.report().covered_smus, 2);
    assert_eq!(coverage.report().uncovered_smus, 18);
    assert_eq!(coverage.report().covered_contained_grams, q("2"));
    assert_eq!(coverage.report().uncovered_contained_grams, q("18"));
    assert_eq!(
        coverage
            .report()
            .bands
            .iter()
            .filter(|band| band.covered)
            .map(|band| band.index)
            .collect::<Vec<_>>(),
        vec![0, 19]
    );
    let model = model(false, "v1");
    let middle = query(&model, "10");
    assert!(model.evaluate(&middle).is_ok());
    assert_eq!(
        model
            .evaluate_with_coverage(&middle, &coverage)
            .unwrap_err()
            .code,
        "FMINE-REF-203"
    );
}

#[test]
fn guard_rejects_multivariable_wrong_versions_scopes_units_and_temporal_support() {
    let coverage = run(input());
    let multiple = model(true, "v1");
    assert_eq!(
        multiple
            .evaluate_with_coverage(&query(&multiple, "1"), &coverage)
            .unwrap_err()
            .code,
        "FMINE-REF-203"
    );
    let changed = model(false, "v2");
    assert_eq!(
        changed
            .evaluate_with_coverage(&query(&changed, "1"), &coverage)
            .unwrap_err()
            .code,
        "FMINE-REF-502"
    );
    let model = model(false, "v1");
    let query = query(&model, "1");
    for (value, expected) in [
        (
            {
                let mut v = input();
                v.scope.material_domain = "other".into();
                v
            },
            "FMINE-REF-102",
        ),
        (
            {
                let mut v = input();
                v.unit = InputUnit::DryMassPercent;
                v
            },
            "FMINE-REF-107",
        ),
        (
            {
                let mut v = input();
                v.coordinate = "Other".into();
                v
            },
            "FMINE-REF-203",
        ),
        (
            {
                let mut v = input();
                v.route = "other".into();
                v
            },
            "FMINE-REF-105",
        ),
        (
            {
                let mut v = input();
                v.as_of_ns = 20;
                v
            },
            "FMINE-REF-203",
        ),
        (
            {
                let mut v = input();
                v.valid_time.end_ns = 25;
                v
            },
            "FMINE-REF-203",
        ),
    ] {
        assert_eq!(
            model
                .evaluate_with_coverage(&query, &run(value))
                .unwrap_err()
                .code,
            expected
        );
    }
}
