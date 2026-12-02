#[cfg(test)]
mod tests {
    use super::*;
    use fmine_claim::Confidentiality;
    use fmine_core::{anchor::SourceAnchor, hash::sha256};
    use fmine_evidence::{EpistemicStatus, EvidenceClass};

    const DAY: i64 = 86_400_000_000_000;

    pub(super) fn qty(text: &str) -> ExactQty {
        ExactQty::from_decimal_str(text).unwrap()
    }

    fn lift(contained: i128, recovered: i128, lost: i128) -> HeapLift {
        HeapLift {
            irrigated_at_ns: 0,
            contained_kg: ExactQty::from_integer(contained),
            recovered_kg: ExactQty::from_integer(recovered),
            lost_kg: ExactQty::from_integer(lost),
            observation: None,
        }
    }

    fn scenario(north: &str, south: &str) -> HeapScenario {
        let curve = |fraction| LeachCurve {
            ultimate_fraction: qty(fraction),
            rate_per_day: qty("0.6931471805599453"),
        };
        HeapScenario {
            weight: 1,
            curves: BTreeMap::from([
                ("north".into(), curve(north)),
                ("south".into(), curve(south)),
            ]),
        }
    }

    pub(super) fn request() -> HeapInventoryInput {
        HeapInventoryInput {
            pad: "synthetic-pad".into(),
            element: "Au".into(),
            ownership: HeapOwnership::ProjectTotal,
            as_of_ns: 2 * DAY,
            lifts: BTreeMap::from([
                ("north".into(), lift(1000, 200, 10)),
                ("south".into(), lift(800, 100, 20)),
            ]),
            scenarios: BTreeMap::from([
                ("north-favorable".into(), scenario("0.7", "0.5")),
                ("south-favorable".into(), scenario("0.5", "0.6")),
            ]),
        }
    }

    fn source(value: HeapInventoryInput) -> Claim<HeapInventoryInput> {
        let tag = value.canonical_tag();
        Claim::new(
            INPUT_METRIC,
            value,
            &tag,
            Representation::Deterministic,
            SpatialSupport::PeriodAggregate,
            AdditivityClass::NonAdditive,
            EvidenceClass::Assumed,
            EpistemicStatus::KnownKnown,
            KnowledgeState::Known,
            Confidentiality::internal(),
            vec![],
            vec![],
            vec![SourceAnchor::new(
                "synthetic-heap",
                sha256(tag.as_bytes()).0,
                "submitted lifts",
            )],
        )
    }

    #[test]
    fn test_heap_joint_leach_update_recovers_independent_known_answer() {
        let mut request = request();
        let prior = estimate_heap_inventory(&source(request.clone())).unwrap();
        // Independent hand balances: 490 + 280 = 770 kg and 290 + 360 = 650 kg.
        assert_eq!(prior.value.mean_kg.value(), 710.0);
        assert_eq!(prior.value.p10_kg.value(), 650.0);
        assert_eq!(prior.value.p50_kg.value(), 650.0);
        assert_eq!(prior.value.p90_kg.value(), 770.0);
        assert_eq!(prior.value.observation_count, 0);
        request.lifts.get_mut("north").unwrap().observation = Some(LeachObservation {
            observed_at_ns: DAY,
            available_at_ns: 2 * DAY,
            cumulative_fraction: qty("0.35"),
            standard_deviation: qty("0.025"),
        });
        let input = source(request);
        let posterior = estimate_heap_inventory(&input).unwrap();
        let favorable = &posterior.value.members["north-favorable"];
        // At one day, the ln(2)/day curves predict 0.35 and 0.25.
        // The second model is four standard deviations away, so odds are 1 : exp(-8).
        let expected_weight = 1.0 / (1.0 + (-8.0_f64).exp());
        assert!((favorable.weight.value() - expected_weight).abs() < 1e-12);
        assert!(
            (posterior.value.mean_kg.value() - (650.0 + 120.0 * expected_weight)).abs() < 1e-10
        );
        assert_eq!(posterior.value.p10_kg.value(), 770.0);
        assert_eq!(posterior.value.p90_kg.value(), 770.0);
        assert_eq!(posterior.value.observation_count, 1);
        assert_eq!(
            favorable.remaining_by_lift_kg.as_ref().unwrap(),
            &BTreeMap::from([("north".into(), qty("490")), ("south".into(), qty("280"))])
        );
        assert_eq!(posterior.parents, [input.claim_id]);
        assert_eq!(posterior.anchors, input.anchors);
        assert_eq!(posterior.confidentiality(), input.confidentiality());
        assert_eq!(posterior.state, KnowledgeState::Estimated);
        assert_eq!(posterior.evidence, EvidenceClass::Assumed);
        assert_eq!(posterior, estimate_heap_inventory(&input).unwrap());
    }

    #[test]
    fn test_heap_common_likelihood_preserves_prior_odds_and_other_observations() {
        let mut request = request();
        let favorable = request.scenarios.get_mut("north-favorable").unwrap();
        favorable.weight = 3;
        let shared_south = favorable.curves["south"].clone();
        request
            .scenarios
            .get_mut("south-favorable")
            .unwrap()
            .curves
            .insert("south".into(), shared_south);
        let observation = |fraction, sigma| LeachObservation {
            observed_at_ns: DAY,
            available_at_ns: 2 * DAY,
            cumulative_fraction: qty(fraction),
            standard_deviation: qty(sigma),
        };
        request.lifts.get_mut("south").unwrap().observation = Some(observation("0.9", "1e-12"));
        let estimate = estimate_heap_inventory(&source(request.clone())).unwrap();
        let weight = |claim: &Claim<HeapInventoryEstimate>| {
            claim.value.members["north-favorable"].weight.value()
        };
        assert!((weight(&estimate) - 0.75).abs() < 1e-12);
        request.lifts.get_mut("north").unwrap().observation = Some(observation("0.35", "0.025"));
        let conditioned = estimate_heap_inventory(&source(request)).unwrap();
        assert!((weight(&conditioned) - 3.0 / (3.0 + (-8.0_f64).exp())).abs() < 1e-12);
    }

    #[test]
    fn test_heap_quantiles_include_exact_prior_weight_boundaries() {
        for scale in [1, 7, 1_000_000] {
            for tenths in [1, 5, 9] {
                let mut input = request();
                input.scenarios.get_mut("south-favorable").unwrap().weight = scale * tenths;
                input.scenarios.get_mut("north-favorable").unwrap().weight = scale * (10 - tenths);
                let estimate = estimate_heap_inventory(&source(input)).unwrap();
                let actual = match tenths {
                    1 => estimate.value.p10_kg.value(),
                    5 => estimate.value.p50_kg.value(),
                    _ => estimate.value.p90_kg.value(),
                };
                assert_eq!(actual, 650.0, "P{} at exact cumulative mass", tenths * 10);
            }
        }
    }

    #[test]
    fn test_heap_percentile_preserves_prior_when_predictions_swap() {
        let mut input = request();
        for lift in input.lifts.values_mut() {
            lift.observation = Some(LeachObservation {
                observed_at_ns: DAY,
                available_at_ns: 2 * DAY,
                cumulative_fraction: qty("0.35"),
                standard_deviation: qty("0.025"),
            });
        }
        // The models make the same two predictions in opposite order.
        // The lower-inventory group's prior weight lands exactly on each cutoff.
        for (tenths, weights) in [(1, [1, 1, 9, 9]), (5, [4, 6, 5, 5]), (9, [6, 21, 1, 2])] {
            input.scenarios = ["a-lower", "b-lower", "c-higher", "d-higher"]
                .into_iter()
                .zip(weights)
                .enumerate()
                .map(|(index, (id, weight))| {
                    let mut member = if index < 2 {
                        scenario("0.5", "0.7")
                    } else {
                        scenario("0.7", "0.5")
                    };
                    member.weight = weight;
                    (id.into(), member)
                })
                .collect();
            let estimate = estimate_heap_inventory(&source(input.clone())).unwrap();
            let actual = match tenths {
                1 => estimate.value.p10_kg.value(),
                5 => estimate.value.p50_kg.value(),
                _ => estimate.value.p90_kg.value(),
            };
            assert_eq!(actual, 730.0, "P{} at exact cumulative mass", tenths * 10);
        }
    }

    #[test]
    fn test_heap_impossible_scenarios_are_explicit_without_negative_inventory() {
        let mut request = request();
        request.lifts.get_mut("north").unwrap().recovered_kg = qty("600");
        let posterior = estimate_heap_inventory(&source(request.clone())).unwrap();
        let impossible = &posterior.value.members["south-favorable"];
        assert_eq!(impossible.weight.value(), 0.0);
        assert!(impossible.remaining_by_lift_kg.is_none());
        assert_eq!(posterior.value.p50_kg.value(), 370.0);
        request.lifts.get_mut("north").unwrap().recovered_kg = qty("800");
        assert_eq!(
            estimate_heap_inventory(&source(request.clone()))
                .unwrap_err()
                .code,
            "FMINE-REF-202"
        );
        request.lifts.get_mut("north").unwrap().recovered_kg = qty("991");
        assert_eq!(
            estimate_heap_inventory(&source(request)).unwrap_err().code,
            "FMINE-REF-101"
        );
    }

    #[test]
    fn test_heap_refuses_lookahead_wrong_lift_and_mutated_sources() {
        let mut request = request();
        request.lifts.get_mut("north").unwrap().observation = Some(LeachObservation {
            observed_at_ns: DAY,
            available_at_ns: 2 * DAY + 1,
            cumulative_fraction: qty("0.35"),
            standard_deviation: qty("0.025"),
        });
        assert_eq!(
            estimate_heap_inventory(&source(request.clone()))
                .unwrap_err()
                .code,
            "FMINE-REF-108"
        );
        request.lifts.get_mut("north").unwrap().observation = None;
        let mut changed = source(request.clone());
        changed.value.as_of_ns += 1;
        assert_eq!(
            estimate_heap_inventory(&changed).unwrap_err().code,
            "FMINE-REF-507"
        );
        let curves = &mut request.scenarios.get_mut("north-favorable").unwrap().curves;
        let wrong_lift = curves.remove("south").unwrap();
        curves.insert("elsewhere".into(), wrong_lift);
        assert_eq!(
            estimate_heap_inventory(&source(request)).unwrap_err().code,
            "FMINE-REF-109"
        );
    }
}
