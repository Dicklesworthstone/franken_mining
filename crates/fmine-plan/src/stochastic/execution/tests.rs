//! Paired execution controls on synthetic declared plans (bd-uxg1).
//! Determinism: BitwisePortable

use super::*;

fn anchor(locator: &str) -> SourceAnchor {
    SourceAnchor::new("synthetic/execution.json", [1; 32], locator)
}
fn block(id: &str, tonnes: f64, metal: f64, value: f64) -> ExecutionBlock {
    ExecutionBlock {
        block: PlannedBlock {
            block_id: id.into(),
            due: BlockDue::Unscheduled,
            is_waste: false,
            face_available: true,
            dry_tonnes: Qty::new(tonnes),
            planned_metal_grams: Qty::new(metal),
            predecessors: vec![],
        },
        net_value_usd: Qty::new(value),
        crew_role: None,
        adjacent_substitutes: vec![],
    }
}
fn plan(id: &str, baseline: bool, order: &[&str]) -> ExecutionPlan {
    ExecutionPlan {
        plan_id: id.into(),
        is_baseline: baseline,
        approved_at_ns: 8,
        available_at_ns: 9,
        source: anchor(id),
        block_order: order.iter().map(|s| (*s).into()).collect(),
    }
}
fn input() -> ExecutionInput {
    let mut rich = block("rich", 100.0, 200.0, 2000.0);
    rich.crew_role = Some("specialist".into());
    rich.adjacent_substitutes = vec!["replacement".into()];
    ExecutionInput {
        study_id: "synthetic-study".into(),
        site_id: "site".into(),
        pit_id: "pit".into(),
        element: "Au".into(),
        decision_cutoff_ns: 10,
        period_start_ns: 20,
        period_end_ns: 100,
        source: anchor("$"),
        blocks: vec![
            rich,
            block("replacement", 100.0, 50.0, 500.0),
            block("steady", 100.0, 100.0, 1000.0),
        ],
        plans: vec![
            plan("ambitious", false, &["rich"]),
            plan("baseline", true, &["steady"]),
        ],
        scenarios: vec![ExecutionScenario {
            scenario_id: "crew-shortfall".into(),
            available_at_ns: 10,
            source: anchor("$.scenarios[0]"),
            attainable_fraction: Qty::new(1.0),
            unavailable_faces: vec![],
            unavailable_crew_roles: vec!["specialist".into()],
        }],
    }
}
fn case<'a>(report: &'a ExecutionReport, id: &str) -> &'a ExecutionCase {
    report.cases.iter().find(|c| c.plan_id == id).unwrap()
}

fn shift() -> (ExecutionInput, crew::Offer) {
    let mut i = input();
    i.scenarios[0].unavailable_crew_roles.clear();
    i.blocks[1].crew_role = Some("specialist".into());
    let offer = crew::Offer {
        role: "specialist".into(),
        available_at_ns: 10,
        source: anchor("$.crew_offer"),
        regular_hours: Qty::new(2.0),
        extra_hours: Qty::new(6.0),
        fee_usd: Qty::new(1000.0),
        block_hours: BTreeMap::from([
            ("rich".into(), Qty::new(8.0)),
            ("replacement".into(), Qty::new(4.0)),
        ]),
    };
    (i, offer)
}

#[test]
fn a_shared_shift_prices_the_next_best_plan_and_never_double_books_substitutes() {
    let (i, mut offer) = shift();
    for dollar in [-1, 0, 1] {
        offer.fee_usd = Qty::new(f64::from(1000 + dollar));
        let r = crew::compare(&i, &offer).unwrap();
        let old = case(&r.regular, "ambitious");
        let usage = old.crew_usage.as_ref().unwrap();
        assert_eq!(usage.used_hours.value(), 2.0);
        assert_eq!(
            usage.limited_blocks,
            BTreeSet::from(["rich".into(), "replacement".into()])
        );
        assert_eq!(old.executed_net_value_usd.value(), 500.0);
        assert_eq!(old.compliance.closing_debt_dry_tonnes.value(), 75.0);
        assert!(old.brittle);
        let new = case(&r.expanded, "ambitious");
        assert_eq!(new.crew_usage.as_ref().unwrap().used_hours.value(), 8.0);
        assert!(!new.brittle);
        let c = &r.comparisons[0];
        assert_eq!(c.best_regular_plan_id, "baseline");
        assert_eq!(c.same_plan_gain_usd.value(), 1500.0);
        assert_eq!(c.break_even_fee_usd.unwrap().value(), 1000.0);
        assert_eq!(c.margin_vs_best_regular_usd.value(), f64::from(-dollar));
        assert_eq!(r.comparisons[1].break_even_fee_usd.unwrap().value(), 0.0);
    }
}

#[test]
fn substitute_uses_its_own_hours_and_the_fixed_fee_survives_a_shutdown() {
    let (mut i, offer) = shift();
    i.scenarios[0].unavailable_faces.push("rich".into());
    i.scenarios.push(ExecutionScenario {
        scenario_id: "shutdown".into(),
        unavailable_crew_roles: vec!["specialist".into()],
        ..i.scenarios[0].clone()
    });
    let r = crew::compare(&i, &offer).unwrap();
    let old = case(&r.regular, "ambitious");
    assert_eq!(
        old.compliance.unscheduled_extracted_dry_tonnes.value(),
        50.0
    );
    assert_eq!(old.compliance.extracted_metal_grams.value(), 25.0);
    assert_eq!(old.compliance.closing_debt_dry_tonnes.value(), 100.0);
    assert_eq!(r.comparisons[0].break_even_fee_usd, None);
    assert_eq!(r.comparisons[2].scenario_id, "shutdown");
    assert_eq!(r.comparisons[2].after_fee_usd.value(), -1000.0);
    assert_eq!(
        r.expanded.cases[2]
            .crew_usage
            .as_ref()
            .unwrap()
            .used_hours
            .value(),
        0.0
    );
}

#[test]
fn scarce_hours_do_not_release_a_successor_before_stripping_finishes() {
    let (mut i, mut offer) = shift();
    i.blocks[1].block.is_waste = true;
    i.blocks[1].block.planned_metal_grams = Qty::new(0.0);
    i.blocks[1].net_value_usd = Qty::new(-200.0);
    i.blocks[0].block.predecessors = vec!["replacement".into()];
    i.blocks[0].adjacent_substitutes.clear();
    i.plans[0].block_order.insert(0, "replacement".into());
    offer.regular_hours = Qty::new(0.1);
    offer.extra_hours = Qty::new(0.3);
    offer
        .block_hours
        .insert("replacement".into(), Qty::new(0.2));
    offer.block_hours.insert("rich".into(), Qty::new(0.4));
    let r = crew::compare(&i, &offer).unwrap();
    let a = case(&r.regular, "ambitious");
    assert_eq!(a.executed_net_value_usd.value(), -100.0);
    assert_eq!(a.blockages[0].unfinished_predecessors, ["replacement"]);
    let b = case(&r.expanded, "ambitious");
    assert_eq!(b.executed_net_value_usd.value(), 800.0);
    assert_eq!(b.compliance.closing_debt_dry_tonnes.value(), 50.0);
    assert_eq!(b.crew_usage.as_ref().unwrap().used_hours.value(), 0.4);
    assert_eq!(r.comparisons[0].break_even_fee_usd, None);
}

#[test]
fn shift_terms_are_dated_source_bound_complete_and_exact() {
    let (mut i, mut o) = shift();
    let r = crew::compare(&i, &o).unwrap();
    i.plans.reverse();
    i.blocks.reverse();
    assert_eq!(crew::compare(&i, &o).unwrap(), r);
    o.fee_usd = Qty::new(1001.0);
    assert_ne!(crew::compare(&i, &o).unwrap().digest_hex, r.digest_hex);
    o.fee_usd = Qty::new(-1.0);
    assert_eq!(crew::compare(&i, &o).unwrap_err().code, "FMINE-REF-109");
    o.fee_usd = Qty::new(1000.0);
    o.available_at_ns = 11;
    assert_eq!(crew::compare(&i, &o).unwrap_err().code, "FMINE-REF-108");
    o.available_at_ns = 10;
    o.block_hours.insert("rich".into(), Qty::new(6.0));
    assert_eq!(crew::compare(&i, &o).unwrap_err().code, "FMINE-REF-207");
    o.block_hours.insert("rich".into(), Qty::new(0.0));
    assert_eq!(crew::compare(&i, &o).unwrap_err().code, "FMINE-REF-109");
    o.block_hours.remove("rich");
    assert_eq!(crew::compare(&i, &o).unwrap_err().code, "FMINE-REF-109");
    o.block_hours.insert("steady".into(), Qty::new(1.0));
    assert_eq!(crew::compare(&i, &o).unwrap_err().code, "FMINE-REF-109");
}

#[test]
fn unavailable_crew_and_adjacent_grade_reverse_the_nominal_winner() {
    let report = evaluate_execution(&input()).unwrap();
    let c = case(&report, "ambitious");
    assert_eq!(c.planned_net_value_usd.value(), 2000.0);
    assert_eq!(c.executed_net_value_usd.value(), 500.0);
    assert_eq!(c.planned_delta_to_baseline_usd.value(), 1000.0);
    assert_eq!(c.executed_delta_to_baseline_usd.value(), -500.0);
    assert!(c.brittle);
    assert_eq!(c.compliance.extracted_dry_tonnes.value(), 100.0);
    assert_eq!(c.compliance.extracted_metal_grams.value(), 50.0);
    assert_eq!(c.compliance.closing_debt_dry_tonnes.value(), 100.0);
    assert_eq!(c.compliance.unscheduled_extracted_dry_tonnes.value(), 100.0);
    assert_eq!(c.compliance.sequence_compliance.unwrap().value(), 1.0);
    assert_eq!(
        c.blockages[0].unavailable_crew_role.as_deref(),
        Some("specialist")
    );
    assert_eq!(
        case(&report, "baseline").executed_net_value_usd.value(),
        1000.0
    );
    assert_eq!(
        c.compliance.input.movements[0].source.artifact_sha256,
        [1; 32]
    );
    assert_eq!(report.evidence_class, EvidenceClass::Assumed);
    assert!(
        !report.execution_authorized()
            && !report.regulatory_compliance_claim()
            && !report.reserve_disclosure_claim()
            && !report.geotechnical_signoff()
    );
}

#[test]
fn fractional_execution_carries_backlog_stripping_and_strict_precedence() {
    let mut i = input();
    let mut old = block("old-strip", 10.0, 0.0, -10.0);
    old.block.due = BlockDue::Backlog;
    old.block.is_waste = true;
    let mut strip = block("new-strip", 20.0, 0.0, -20.0);
    strip.block.is_waste = true;
    let mut ore = block("ore", 100.0, 200.0, 2000.0);
    ore.block.predecessors = vec!["old-strip".into()];
    i.blocks = vec![old, strip, ore];
    i.plans = vec![plan("baseline", true, &["old-strip", "ore", "new-strip"])];
    i.scenarios[0].unavailable_crew_roles.clear();
    i.scenarios[0].attainable_fraction = Qty::new(0.5);
    let r = evaluate_execution(&i).unwrap();
    let c = &r.cases[0];
    let a = &c.compliance;
    assert_eq!(c.executed_net_value_usd.value(), -15.0);
    assert_eq!(a.extracted_dry_tonnes.value(), 15.0);
    assert_eq!(a.extracted_metal_grams.value(), 0.0);
    assert_eq!(a.opening_debt_dry_tonnes.value(), 10.0);
    assert_eq!(a.cleared_debt_dry_tonnes.value(), 5.0);
    assert_eq!(a.new_debt_dry_tonnes.value(), 110.0);
    assert_eq!(a.closing_debt_dry_tonnes.value(), 115.0);
    assert_eq!(a.closing_stripping_debt_dry_tonnes.value(), 15.0);
    assert_eq!(c.blockages[0].unfinished_predecessors, vec!["old-strip"]);
    assert!(a.sequence_violations.is_empty());
    i.scenarios[0].attainable_fraction = Qty::new(1.0);
    let full = evaluate_execution(&i).unwrap();
    assert_eq!(
        full.cases[0].compliance.closing_debt_dry_tonnes.value(),
        0.0
    );
    assert_eq!(full.cases[0].executed_net_value_usd.value(), 1970.0);
}

#[test]
fn shared_substitution_never_double_counts_inventory_or_later_obligations() {
    let mut i = input();
    i.blocks[2].adjacent_substitutes = vec!["replacement".into()];
    i.plans = vec![plan("baseline", true, &["rich", "steady", "replacement"])];
    i.scenarios[0].unavailable_faces = vec!["rich".into(), "steady".into()];
    let r = evaluate_execution(&i).unwrap();
    let a = &r.cases[0].compliance;
    assert_eq!(a.extracted_dry_tonnes.value(), 100.0);
    assert_eq!(a.extracted_metal_grams.value(), 50.0);
    assert_eq!(a.scheduled_extracted_dry_tonnes.value(), 100.0);
    assert_eq!(a.closing_debt_dry_tonnes.value(), 200.0);
    assert_eq!(a.input.movements.len(), 1);
    assert_eq!(r.cases[0].executed_net_value_usd.value(), 500.0);
    i.scenarios[0].attainable_fraction = Qty::new(0.0);
    let zero = evaluate_execution(&i).unwrap();
    assert_eq!(zero.cases[0].compliance.extracted_dry_tonnes.value(), 0.0);
    assert_eq!(zero.cases[0].compliance.sequence_compliance, None);
    assert_eq!(
        zero.cases[0].compliance.closing_debt_dry_tonnes.value(),
        300.0
    );
}

#[test]
fn paired_cases_reset_inventories_and_permutations_preserve_the_report() {
    let mut i = input();
    i.plans.push(plan("same-as-baseline", false, &["steady"]));
    let mut full = i.scenarios[0].clone();
    full.scenario_id = "fully-staffed".into();
    full.unavailable_crew_roles.clear();
    i.scenarios.push(full);
    let a = evaluate_execution(&i).unwrap();
    assert_eq!(a.cases.len(), 6);
    for c in a.cases.iter().filter(|c| c.plan_id == "same-as-baseline") {
        assert_eq!(c.executed_net_value_usd.value(), 1000.0);
        assert_eq!(c.executed_delta_to_baseline_usd.value(), 0.0);
        assert!(!c.brittle);
    }
    i.blocks.reverse();
    i.plans.reverse();
    i.scenarios.reverse();
    assert_eq!(a, evaluate_execution(&i).unwrap());
    i.scenarios[0].source.artifact_sha256 = [2; 32];
    assert_ne!(a.digest_hex, evaluate_execution(&i).unwrap().digest_hex);
    i = a.input.clone();
    i.blocks[0].net_value_usd = Qty::new(999.0);
    assert_ne!(a.digest_hex, evaluate_execution(&i).unwrap().digest_hex);
}

#[test]
fn invalid_support_time_sources_and_population_refuse_before_execution() {
    let base = input();
    let mut i = base.clone();
    i.scenarios[0].available_at_ns = 11;
    assert_eq!(evaluate_execution(&i).unwrap_err().code, "FMINE-REF-108");
    let mut i = base.clone();
    i.plans[0].approved_at_ns = 11;
    assert_eq!(evaluate_execution(&i).unwrap_err().code, "FMINE-REF-108");
    let mut i = base.clone();
    i.blocks[0].block.predecessors = vec!["missing".into()];
    assert_eq!(evaluate_execution(&i).unwrap_err().code, "FMINE-REF-102");
    let mut i = base.clone();
    i.blocks[0].adjacent_substitutes.push("replacement".into());
    assert_eq!(evaluate_execution(&i).unwrap_err().code, "FMINE-REF-109");
    let mut i = base.clone();
    i.scenarios[0].unavailable_crew_roles = vec!["unknown".into()];
    assert_eq!(evaluate_execution(&i).unwrap_err().code, "FMINE-REF-109");
    let mut i = base.clone();
    i.source.artifact_sha256 = [0; 32];
    assert_eq!(evaluate_execution(&i).unwrap_err().code, "FMINE-REF-508");
    let mut i = base.clone();
    i.plans[0].is_baseline = true;
    assert_eq!(evaluate_execution(&i).unwrap_err().code, "FMINE-REF-109");
    let mut i = base;
    i.scenarios = vec![i.scenarios[0].clone(); MAX_SCENARIOS + 1];
    assert_eq!(evaluate_execution(&i).unwrap_err().code, "FMINE-REF-109");
}

#[test]
fn exact_metal_and_money_cannot_disappear_at_the_output_boundary() {
    let mut i = input();
    i.blocks[0].net_value_usd = Qty::new(1.0e16);
    i.blocks[2].net_value_usd = Qty::new(1.0);
    i.plans = vec![plan("baseline", true, &["rich", "steady"])];
    assert_eq!(evaluate_execution(&i).unwrap_err().code, "FMINE-REF-207");
    let mut i = input();
    i.blocks[0].block.dry_tonnes = Qty::new(1.0);
    i.blocks[1].block.dry_tonnes = Qty::new(3.0);
    i.blocks[1].block.planned_metal_grams = Qty::new(1.0);
    assert_eq!(evaluate_execution(&i).unwrap_err().code, "FMINE-REF-207");
}

#[test]
fn repeated_long_sources_are_bounded_before_case_reports_are_built() {
    let mut i = input();
    let long_id = "rich".repeat(64);
    i.blocks[0].block.block_id = long_id.clone();
    i.plans = (0..MAX_PLANS)
        .map(|n| plan(&format!("plan-{n}"), n == 0, &[&long_id]))
        .collect();
    let source = SourceAnchor::new("a".repeat(3000), [1; 32], "s".repeat(3000));
    let original = i.scenarios[0].clone();
    i.scenarios = (0..MAX_SCENARIOS)
        .map(|n| ExecutionScenario {
            scenario_id: format!("scenario-{n}"),
            source: source.clone(),
            ..original.clone()
        })
        .collect();
    let refusal = evaluate_execution(&i).unwrap_err();
    assert_eq!(refusal.code, "FMINE-REF-109");
    assert!(refusal.what.contains("retained-text estimate"));
}
