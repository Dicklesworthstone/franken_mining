//! Synthetic known answers and adversarial histories for BD-161; no field-data claim.
//! Determinism: DeterministicPerIsa

use super::*;
use crate::bias::{BiasTargetKind, MiningSourceKind, StandaloneNodePrior};
use fmine_claim::dag::{Availability, NodeKind, TemporalNode};
use fmine_claim::refclass::RefClassId;
use fmine_core::PrefixKind;
use fmine_time::{Anchor, RecordTime, TimeEvidence};

fn id(name: &str) -> ObjectId {
    ObjectId::from_canonical_bytes(PrefixKind::Evidence, name.as_bytes())
}

fn record(seq: u64, wall: i64) -> RecordTime {
    RecordTime::new("synthetic", seq, wall, TimeEvidence::OfflineUncertain)
}

fn source(name: &str, available: i64, seq: u64) -> TemporalNode {
    TemporalNode {
        id: id(name),
        kind: NodeKind::Observation,
        parents: vec![],
        availability: Availability::Source {
            available_at: Some(available),
        },
        recorded_at: Some(record(seq, available)),
    }
}

fn node(name: &str, mean: f64, sd: f64) -> NodeBiasSpec {
    NodeBiasSpec {
        node_id: name.into(),
        source: MiningSourceKind::Plant,
        target: BiasTargetKind::MillSampler,
        group_id: None,
        standalone_prior: Some(StandaloneNodePrior {
            mean: Qty::new(mean),
            std_dev: Qty::new(sd),
        }),
        refclass_id: None,
    }
}

fn model() -> HindcastModel {
    HindcastModel {
        root: id("model"),
        confidence_level: Qty::new(0.8),
        surprise_alarm_active: false,
        groups: vec![],
        nodes: vec![node("sampler", 0.0, 2.0)],
    }
}

fn observation(
    name: &str,
    physical: (i64, i64),
    available: i64,
    seq: u64,
    value: f64,
) -> DatedBiasObservation {
    DatedBiasObservation {
        root: id(name),
        stamp: QuadTemporalStamp::new(
            ValidTime::new(physical.0, physical.1).unwrap(),
            physical.1,
            available,
            record(seq, available),
        )
        .unwrap(),
        observation: BiasObservation {
            label: name.into(),
            period_index: seq as u32,
            terms: vec![("sampler".into(), Qty::new(1.0))],
            observed: Qty::new(value),
            obs_sd: Qty::new(1.0),
        },
    }
}

fn origin(name: &str, cut: i64, mark: u64) -> HindcastOrigin {
    HindcastOrigin {
        id: name.into(),
        cut: ConeCut {
            decision_ns: cut,
            anchor: Anchor::new([("synthetic", mark)]).unwrap(),
        },
        target: PredictionTarget {
            id: format!("target-{name}"),
            root: id("recipe"),
            physical_window: ValidTime::new(cut + 1, cut + 10).unwrap(),
            terms: vec![("sampler".into(), Qty::new(1.0))],
            observation_sd: Qty::new(0.5),
        },
    }
}

fn graph(rows: &[DatedBiasObservation]) -> TemporalGraph {
    TemporalGraph::new(
        [source("model", 0, 0), source("recipe", 0, 0)]
            .into_iter()
            .chain(rows.iter().map(|r| TemporalNode {
                id: r.root,
                kind: NodeKind::Observation,
                parents: vec![],
                availability: Availability::Source {
                    available_at: Some(r.stamp.availability_time()),
                },
                recorded_at: Some(r.stamp.record_time().clone()),
            })),
    )
    .unwrap()
}

fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-12 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

#[test]
fn rolling_origins_match_conjugate_answers_and_count_each_observation_once() {
    let rows = vec![
        observation("early", (0, 5), 8, 1, 2.0),
        observation("delayed", (6, 10), 15, 2, -1.0),
    ];
    let origins = vec![
        origin("third", 20, 2),
        origin("first", 9, 2),
        origin("second", 12, 2),
    ];
    let forecasts = freeze_rolling_origins(&model(), &rows, &origins, &graph(&rows)).unwrap();
    assert_eq!(
        forecasts
            .iter()
            .map(|f| f.origin_id.as_str())
            .collect::<Vec<_>>(),
        ["first", "second", "third"]
    );
    for f in &forecasts[..2] {
        near(f.mean.value(), 8.0 / 5.0);
        near(f.parameter_variance.value(), 4.0 / 5.0);
        near(
            f.standard_deviation.value() * f.standard_deviation.value(),
            21.0 / 20.0,
        );
        near(f.prior_mean.value(), 0.0);
        near(f.prior_parameter_variance.value(), 4.0);
        near(
            f.prior_standard_deviation.value() * f.prior_standard_deviation.value(),
            17.0 / 4.0,
        );
        assert_eq!(f.admitted_observations.len(), 1);
        assert_eq!(f.withheld_observations, 1);
        assert_eq!(f.admitted_observations[0].label, "early");
        assert_eq!(f.confidence_level.value(), 0.8);
    }
    near(forecasts[2].mean.value(), 4.0 / 9.0);
    near(forecasts[2].parameter_variance.value(), 4.0 / 9.0);
    near(
        forecasts[2].standard_deviation.value() * forecasts[2].standard_deviation.value(),
        25.0 / 36.0,
    );
    assert_eq!(forecasts[2].admitted_observations.len(), 2);
    let radius = det::norm_ppf(0.9) * forecasts[2].standard_deviation.value();
    near(forecasts[2].lower.value(), 4.0 / 9.0 - radius);
    near(forecasts[2].upper.value(), 4.0 / 9.0 + radius);
}

#[test]
fn appending_changing_or_deleting_later_evidence_preserves_earlier_forecast_digest() {
    let mut rows = vec![
        observation("early", (0, 5), 8, 1, 2.0),
        observation("delayed", (6, 10), 15, 2, -1.0),
    ];
    let origins = [origin("first", 12, 2), origin("second", 20, 2)];
    let original = freeze_rolling_origins(&model(), &rows, &origins, &graph(&rows)).unwrap();
    rows[1].observation.observed = Qty::new(99.0);
    let changed = freeze_rolling_origins(&model(), &rows, &origins, &graph(&rows)).unwrap();
    assert_eq!(original[0].digest, changed[0].digest);
    assert_eq!(original[0].posterior, changed[0].posterior);
    assert_ne!(original[1].digest, changed[1].digest);
    assert_ne!(original[1].mean, changed[1].mean);
    let only_early = &rows[..1];
    let trimmed =
        freeze_rolling_origins(&model(), only_early, &origins[..1], &graph(only_early)).unwrap();
    assert_eq!(original[0].digest, trimmed[0].digest);
    assert_ne!(
        original[0].withheld_observations,
        trimmed[0].withheld_observations
    );
    rows.push(observation("future", (40, 45), 50, 3, -1e9));
    let appended = freeze_rolling_origins(&model(), &rows, &origins[..1], &graph(&rows)).unwrap();
    assert_eq!(original[0].digest, appended[0].digest);
}

#[test]
fn purged_replay_detects_a_later_value_read_outside_declared_ancestry() {
    let model = model();
    let cut = origin("early", 10, 1);
    let rows = [
        observation("available", (0, 5), 8, 1, 2.0),
        observation("unreleased", (0, 5), 18, 2, -9.0),
    ];
    let graph = graph(&rows);
    let full = freeze_one(&model, rows.iter(), &cut, &graph).unwrap();
    verify_purged_replay(&model, &rows, &cut, &graph, &full).unwrap();

    // An undeclared full-store read supplies the later assay's value to the fit.
    // Its metadata still names only the early row and every declared cone passes.
    let mut leaked = rows.clone();
    leaked[0].observation.observed = rows[1].observation.observed;
    let contaminated = freeze_one(&model, leaked.iter(), &cut, &graph).unwrap();
    assert_eq!(
        full.admitted_observations,
        contaminated.admitted_observations
    );
    let err = verify_purged_replay(&model, &rows, &cut, &graph, &contaminated).unwrap_err();
    assert_eq!(err.to_refusal().code, "FMINE-REF-110");
    assert!(err.to_string().contains("origin early purged replay"));
}

#[test]
fn twelve_origins_match_an_independent_scalar_precision_sum() {
    let rows: Vec<_> = (0..12)
        .map(|i| {
            let mut row = observation(
                &format!("q{i:02}"),
                (10 * i, 10 * i + 5),
                10 * i + 8 + (i % 3) * 7,
                i as u64 + 1,
                f64::from((i % 5) as i32 - 2),
            );
            row.observation.obs_sd = Qty::new((i % 3 + 1) as f64);
            row
        })
        .collect();
    let origins: Vec<_> = (0..12)
        .map(|i| origin(&format!("o{i:02}"), 10 * i + 9, i as u64 + 1))
        .collect();
    let forecasts = freeze_rolling_origins(&model(), &rows, &origins, &graph(&rows)).unwrap();
    for (forecast, at) in forecasts.iter().zip(&origins) {
        let mut precision = 0.25;
        let mut rhs = 0.0;
        for row in &rows {
            if row.stamp.availability_time() <= at.cut.decision_ns
                && row.stamp.physical_valid_time().end_ns <= at.cut.decision_ns
                && row.stamp.record_time().seq() <= at.cut.anchor.mark("synthetic").unwrap()
            {
                let sd = row.observation.obs_sd.value();
                let weight = 1.0 / (sd * sd);
                precision += weight;
                rhs += weight * row.observation.observed.value();
            }
        }
        near(forecast.mean.value(), rhs / precision);
        near(forecast.parameter_variance.value(), 1.0 / precision);
    }
}

#[test]
fn signed_predictive_contrasts_keep_full_posterior_and_hierarchical_prior_covariance() {
    let mut m = model();
    m.groups = vec![HierarchicalGroupPrior {
        group_id: "plant".into(),
        source: MiningSourceKind::Plant,
        target: BiasTargetKind::MillSampler,
        hyper_mean: Qty::new(0.0),
        hyper_sd: Qty::new(1.0),
        between_node_sd: Qty::new(1.0),
        refclass_id: None,
    }];
    m.nodes = vec![node("a", 0.0, 1.0), node("b", 0.0, 1.0)];
    for n in &mut m.nodes {
        n.group_id = Some("plant".into());
        n.standalone_prior = None;
    }
    let mut row = observation("sum", (0, 5), 8, 1, 2.0);
    row.observation.terms = vec![("a".into(), Qty::new(1.0)), ("b".into(), Qty::new(1.0))];
    let mut difference = origin("difference", 10, 1);
    difference.target.terms = vec![("a".into(), Qty::new(1.0)), ("b".into(), Qty::new(-1.0))];
    let mut sum = origin("sum", 10, 1);
    sum.target.terms = row.observation.terms.clone();
    let forecasts = freeze_rolling_origins(
        &m,
        std::slice::from_ref(&row),
        &[sum.clone(), difference.clone()],
        &graph(std::slice::from_ref(&row)),
    )
    .unwrap();
    near(forecasts[0].mean.value(), 0.0);
    near(forecasts[0].parameter_variance.value(), 2.0);
    near(forecasts[0].prior_parameter_variance.value(), 2.0);
    near(forecasts[0].standard_deviation.value(), 1.5);
    near(forecasts[1].mean.value(), 12.0 / 7.0);
    near(forecasts[1].parameter_variance.value(), 6.0 / 7.0);
    near(forecasts[1].prior_parameter_variance.value(), 6.0);
    m.nodes.reverse();
    row.observation.terms.reverse();
    sum.target.terms.reverse();
    difference.target.terms.reverse();
    let shuffled = freeze_rolling_origins(
        &m,
        std::slice::from_ref(&row),
        &[difference, sum],
        &graph(std::slice::from_ref(&row)),
    )
    .unwrap();
    assert_eq!(forecasts, shuffled);
}

#[test]
fn prior_only_anchor_withholding_and_future_physical_windows_are_explicit() {
    let first = observation("uncommitted", (0, 5), 8, 2, 3.0);
    let pending = DatedBiasObservation {
        stamp: QuadTemporalStamp::new(ValidTime::new(1, 40).unwrap(), 5, 8, record(1, 8)).unwrap(),
        ..observation("partial-physical-window", (1, 5), 8, 1, 1e6)
    };
    let rows = [first, pending];
    let f = freeze_rolling_origins(&model(), &rows, &[origin("prior", 10, 1)], &graph(&rows))
        .unwrap()
        .remove(0);
    assert!(f.admitted_observations.is_empty());
    assert_eq!(f.withheld_observations, 2);
    near(f.mean.value(), f.prior_mean.value());
    near(
        f.standard_deviation.value(),
        f.prior_standard_deviation.value(),
    );
}

#[test]
fn late_ancestors_in_models_targets_and_admitted_observations_refuse() {
    let rows = [observation("early", (0, 5), 8, 1, 2.0)];
    for root in [id("model"), id("recipe"), rows[0].root] {
        let mut nodes: Vec<_> = graph(&rows).nodes().cloned().collect();
        let affected = nodes.iter_mut().find(|n| n.id == root).unwrap();
        affected.parents = vec![id("late-fit")];
        affected.availability = Availability::Derived {
            performed_at: Some(0),
            declared_available_at: None,
        };
        nodes.push(source("late-fit", 15, 1));
        let graph = TemporalGraph::new(nodes).unwrap();
        let err =
            freeze_rolling_origins(&model(), &rows, &[origin("cut", 10, 1)], &graph).unwrap_err();
        assert_eq!(err.to_refusal().code, "FMINE-REF-110");
        assert!(err.to_string().contains(&id("late-fit").to_string()));
    }
}

#[test]
fn inconsistent_stamp_record_or_availability_cannot_bypass_ancestry_admission() {
    let rows = [observation("early", (0, 5), 8, 1, 2.0)];
    for record_mismatch in [false, true] {
        let mut nodes: Vec<_> = graph(&rows).nodes().cloned().collect();
        let affected = nodes.iter_mut().find(|n| n.id == rows[0].root).unwrap();
        if record_mismatch {
            affected.recorded_at = Some(record(0, 8));
        } else {
            affected.availability = Availability::Source {
                available_at: Some(7),
            };
        }
        let err = freeze_rolling_origins(
            &model(),
            &rows,
            &[origin("cut", 10, 1)],
            &TemporalGraph::new(nodes).unwrap(),
        )
        .unwrap_err();
        assert_eq!(err.to_refusal().code, "FMINE-REF-110");
        assert!(err.to_string().contains("stamp contradicts"));
    }
}

#[test]
fn numerical_inputs_and_non_numerical_prior_metadata_bind_the_forecast() {
    let rows = [observation("early", (0, 5), 8, 1, 2.0)];
    let m = model();
    let at = origin("cut", 10, 1);
    let evidence = graph(&rows);
    let baseline = freeze_rolling_origins(&m, &rows, std::slice::from_ref(&at), &evidence)
        .unwrap()
        .remove(0);
    for variant in 0..7 {
        let mut changed_model = m.clone();
        let mut changed_rows = rows.clone();
        let mut changed_origin = at.clone();
        match variant {
            0 => {
                changed_model.nodes[0]
                    .standalone_prior
                    .as_mut()
                    .unwrap()
                    .std_dev = Qty::new(3.0)
            }
            1 => changed_model.nodes[0].source = MiningSourceKind::Underground,
            2 => {
                changed_model.nodes[0].refclass_id =
                    Some(RefClassId::parse("REFCLASS-SYNTHETIC").unwrap())
            }
            3 => changed_rows[0].observation.obs_sd = Qty::new(2.0),
            4 => changed_rows[0].observation.observed = Qty::new(3.0),
            5 => changed_origin.target.observation_sd = Qty::new(1.0),
            6 => changed_origin.target.terms[0].1 = Qty::new(2.0),
            _ => unreachable!(),
        }
        let changed =
            freeze_rolling_origins(&changed_model, &changed_rows, &[changed_origin], &evidence)
                .unwrap()
                .remove(0);
        assert_ne!(baseline.digest, changed.digest, "variant {variant}");
    }
    let mut changed_rows = rows.clone();
    changed_rows[0].stamp =
        QuadTemporalStamp::new(ValidTime::new(0, 5).unwrap(), 4, 8, record(1, 8)).unwrap();
    let changed = freeze_rolling_origins(&m, &changed_rows, &[at], &evidence)
        .unwrap()
        .remove(0);
    assert_eq!(baseline.mean, changed.mean);
    assert_ne!(baseline.digest, changed.digest);
}

#[test]
fn duplicate_evidence_nonfuture_targets_and_invalid_operators_refuse() {
    let row = observation("early", (0, 5), 8, 1, 2.0);
    let evidence = graph(std::slice::from_ref(&row));
    let at = origin("cut", 10, 1);
    let m = model();
    assert!(
        freeze_rolling_origins(
            &m,
            &[row.clone(), row.clone()],
            std::slice::from_ref(&at),
            &evidence
        )
        .is_err()
    );
    assert!(freeze_rolling_origins(&m, &[], &[], &evidence).is_err());
    assert!(
        freeze_rolling_origins(&m, &[], &vec![at.clone(); MAX_ORIGINS + 1], &evidence).is_err()
    );
    let mut changed = at.clone();
    changed.target.physical_window.start_ns = 10;
    assert_eq!(
        freeze_rolling_origins(&m, &[], &[changed], &evidence)
            .unwrap_err()
            .to_refusal()
            .code,
        "FMINE-REF-108"
    );
    for terms in [
        vec![],
        vec![("unknown".into(), Qty::new(1.0))],
        vec![("sampler".into(), Qty::new(f64::NAN))],
        vec![("sampler".into(), Qty::new(0.0))],
        vec![
            ("sampler".into(), Qty::new(1.0)),
            ("sampler".into(), Qty::new(1.0)),
        ],
        vec![("sampler".into(), Qty::new(f64::MAX))],
    ] {
        let mut changed = at.clone();
        changed.target.terms = terms;
        assert!(freeze_rolling_origins(&m, &[], &[changed], &evidence).is_err());
    }
    for noise in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e200, 1e-200] {
        let mut changed = at.clone();
        changed.target.observation_sd = Qty::new(noise);
        assert!(freeze_rolling_origins(&m, &[], &[changed], &evidence).is_err());
    }
}
