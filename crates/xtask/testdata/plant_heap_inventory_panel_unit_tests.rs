#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::heap_inventory::{
        LeachObservation,
        tests::{qty, request},
    };
    use fmine_claim::{Confidentiality, Representation, SpatialSupport};
    use fmine_core::{anchor::SourceAnchor, hash::sha256};
    use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState};

    const DAY: i64 = 86_400_000_000_000;

    fn fixture() -> PanelHeapInventoryInput {
        let panel = |lift: &str, contained| HeapPanel {
            lift: lift.into(),
            contained_kg: qty(contained),
            drainage_depth_m: qty("3"),
            application: vec![ApplicationPeriod {
                end_ns: 2 * DAY,
                litres_per_m2_hour: qty("125"),
            }],
            observation: None,
        };
        let mut north1 = panel("north", "600");
        north1.observation = Some(PanelSolutionObservation {
            start_ns: 0,
            end_ns: DAY,
            available_at_ns: 2 * DAY,
            pregnant_litres: qty("120000"),
            pregnant_mg_per_litre: qty("1000"),
            barren_litres: qty("15000"),
            barren_mg_per_litre: qty("1000"),
            standard_deviation_kg: qty("33.75"),
        });
        let panels = BTreeMap::from([
            ("north-1".into(), north1),
            ("north-2".into(), panel("north", "400")),
            ("south-1".into(), panel("south", "800")),
        ]);
        let hydraulic = |share| {
            panels
                .keys()
                .map(|id: &String| {
                    (
                        id.clone(),
                        PanelHydraulics {
                            mobile_water_fraction: qty("1"),
                            channelled_fraction: qty(share),
                        },
                    )
                })
                .collect()
        };
        let hydraulics = BTreeMap::from([
            ("north-favorable".into(), hydraulic("0.5")),
            ("south-favorable".into(), hydraulic("0.25")),
        ]);
        PanelHeapInventoryInput {
            heap: request(),
            panels,
            hydraulics,
        }
    }

    fn source(value: PanelHeapInventoryInput) -> Claim<PanelHeapInventoryInput> {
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
                "matched panel records",
            )],
        )
    }

    #[test]
    fn test_panel_solution_updates_odds_using_net_kg_and_drained_interval() {
        let mut fixture = fixture();
        let input = source(fixture.clone());
        let estimate = estimate_heap_inventory_from_panels(&input).unwrap();
        // Net measured = 120 − 15 = 105 kg. Flux = 3 m/day and slow-path lag = 1 day.
        // Day 1 collects only the fast share: 600 × 0.7 × 0.5 × 0.5 = 105 kg,
        // versus 600 × 0.5 × 0.5 × 0.25 = 37.5 kg, a two-SD difference.
        let weight = |estimate: &Claim<HeapInventoryEstimate>| {
            estimate.value.members["north-favorable"].weight.value()
        };
        assert!((weight(&estimate) - 1.0 / (1.0 + (-2.0_f64).exp())).abs() < 1e-12);
        assert_eq!(estimate.parents, [input.claim_id]);
        assert_eq!(estimate.confidentiality(), input.confidentiality());
        assert_eq!(estimate.state, KnowledgeState::Estimated);
        assert_eq!(estimate.value.observation_count, 1);
        assert_eq!(estimate.value.p50_kg.value(), 770.0);
        assert_eq!(
            estimate.value.members["north-favorable"]
                .remaining_by_lift_kg
                .as_ref()
                .unwrap()["north"],
            qty("490")
        );
        assert_eq!(
            estimate,
            estimate_heap_inventory_from_panels(&input).unwrap()
        );

        // On day 2 the fast increment is 1/4, and the slow increment is 1/2.
        // This gives 157.5 kg vs 131.25 kg, again two SDs apart at a different SD.
        let obs = fixture
            .panels
            .get_mut("north-1")
            .unwrap()
            .observation
            .as_mut()
            .unwrap();
        obs.start_ns = DAY;
        obs.end_ns = 2 * DAY;
        obs.pregnant_litres = qty("172500");
        obs.standard_deviation_kg = qty("13.125");
        let late = estimate_heap_inventory_from_panels(&source(fixture)).unwrap();
        assert!((weight(&late) - weight(&estimate)).abs() < 1e-12);
    }

    #[test]
    fn test_panel_solution_maps_slow_arrival_through_a_rate_change() {
        let mut fixture = fixture();
        let panel = fixture.panels.get_mut("north-1").unwrap();
        panel.application = vec![
            ApplicationPeriod {
                end_ns: DAY,
                litres_per_m2_hour: qty("125"),
            },
            ApplicationPeriod {
                end_ns: 2 * DAY,
                litres_per_m2_hour: qty("250"),
            },
        ];
        let obs = panel.observation.as_mut().unwrap();
        obs.start_ns = DAY;
        obs.end_ns = 2 * DAY;
        obs.pregnant_litres = qty("195000");
        obs.standard_deviation_kg = qty("20");
        let result = estimate_heap_inventory_from_panels(&source(fixture.clone())).unwrap();
        // The last 3 m of applied solution occupies half of day 2, not one
        // day. Slow arrivals through day 2 therefore cover source ages 0–1.5 days.
        let slow = 1.0 - 2.0_f64.powf(-1.5);
        let a = 420.0 * (0.5 * 0.25 + 0.5 * slow);
        let b = 300.0 * (0.25 * 0.25 + 0.75 * slow);
        let odds = (-0.5 * (((180.0 - b) / 20.0).powi(2) - ((180.0 - a) / 20.0).powi(2))).exp();
        let weight = result.value.members["north-favorable"].weight.value();
        assert!((weight - 1.0 / (1.0 + odds)).abs() < 1e-12);

        fixture.panels.get_mut("north-1").unwrap().application.pop();
        let err = estimate_heap_inventory_from_panels(&source(fixture)).unwrap_err();
        assert_eq!(err.code, "FMINE-REF-109");
    }

    #[test]
    fn test_panel_solution_refuses_late_overlapping_and_nonconserving_inputs() {
        let mut fixture = fixture();
        let obs = fixture
            .panels
            .get_mut("north-1")
            .unwrap()
            .observation
            .as_mut()
            .unwrap();
        obs.available_at_ns += 1;
        let code = |request| {
            estimate_heap_inventory_from_panels(&source(request))
                .unwrap_err()
                .code
        };
        assert_eq!(code(fixture.clone()), "FMINE-REF-108");
        fixture
            .panels
            .get_mut("north-1")
            .unwrap()
            .observation
            .as_mut()
            .unwrap()
            .available_at_ns = 2 * DAY;
        fixture.heap.lifts.get_mut("north").unwrap().observation = Some(LeachObservation {
            observed_at_ns: DAY,
            available_at_ns: DAY,
            cumulative_fraction: qty("0.2"),
            standard_deviation: qty("0.025"),
        });
        assert_eq!(code(fixture.clone()), "FMINE-REF-102");
        fixture.heap.lifts.get_mut("north").unwrap().observation = None;
        fixture.panels.get_mut("north-2").unwrap().contained_kg = qty("401");
        assert_eq!(code(fixture.clone()), "FMINE-REF-101");
        fixture.panels.get_mut("north-2").unwrap().contained_kg = qty("400");
        fixture
            .panels
            .get_mut("north-1")
            .unwrap()
            .observation
            .as_mut()
            .unwrap()
            .barren_litres = qty("120001");
        assert_eq!(code(fixture), "FMINE-REF-101");
    }
}
