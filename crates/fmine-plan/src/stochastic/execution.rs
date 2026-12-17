//! DESIGN (bd-uxg1, plan §15.8): paired conditional execution of declared candidate plans.
//! Determinism: BitwisePortable
//! Scenarios are assumptions, not probability draws or registered forecasts.
//! Homogeneous remaining inventories are shared by every candidate and reset for each scenario.
//! Hypothetical movements use successive nanoseconds solely to encode the declared execution order.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::{anchor::SourceAnchor, codec::Encoder, hash::blake3_hash};
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::{ExactQty, Qty, UnitsError};

use super::compliance::{
    BlockDue, BlockMovement, ComplianceInput, ComplianceReport, PlannedBlock, evaluate_compliance,
};
use crate::{Fraction, Usd};

pub mod crew;

pub const MAX_BLOCKS: usize = 2_048;
pub const MAX_PLANS: usize = 32;
pub const MAX_SCENARIOS: usize = 128;
pub const MAX_CASE_BLOCKS: usize = 262_144;
pub const MAX_WORK: usize = 1_000_000;
/// Conservative text/record estimate, not a promise about exact serialized byte length.
pub const MAX_RETAINED_TEXT_BYTES: usize = 64 * 1024 * 1024;
const ZERO: ExactQty = ExactQty::from_integer(0);

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionBlock {
    /// Only Backlog or Unscheduled here; each plan declares its current obligations by block_order.
    pub block: PlannedBlock,
    /// Declared net USD value of this whole inventory, proportional to extracted homogeneous mass.
    /// Negative waste values are retained. Fixed costs and discounting must not be hidden in this value.
    pub net_value_usd: Qty<Usd>,
    /// A role, never an individual. An unavailable role prevents this block's extraction.
    pub crew_role: Option<String>,
    /// Declared adjacent alternatives, in deterministic preference order. Adjacency is not verified spatially.
    pub adjacent_substitutes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionPlan {
    pub plan_id: String,
    pub is_baseline: bool,
    pub approved_at_ns: i64,
    pub available_at_ns: i64,
    pub source: SourceAnchor,
    /// Each block is attempted once. Earlier substitution may already have depleted a later target.
    pub block_order: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionScenario {
    pub scenario_id: String,
    pub available_at_ns: i64,
    pub source: SourceAnchor,
    /// Common cap on the extractable share of every original block inventory, including substitutes.
    pub attainable_fraction: Qty<Fraction>,
    pub unavailable_faces: Vec<String>,
    pub unavailable_crew_roles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionInput {
    pub study_id: String,
    pub site_id: String,
    pub pit_id: String,
    pub element: String,
    pub decision_cutoff_ns: i64,
    pub period_start_ns: i64,
    pub period_end_ns: i64,
    pub source: SourceAnchor,
    pub blocks: Vec<ExecutionBlock>,
    pub plans: Vec<ExecutionPlan>,
    pub scenarios: Vec<ExecutionScenario>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionBlockage {
    pub target_block_id: String,
    pub block_id: String,
    pub unavailable_face: bool,
    pub unavailable_crew_role: Option<String>,
    pub unfinished_predecessors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionCase {
    pub plan_id: String,
    pub scenario_id: String,
    pub planned_net_value_usd: Qty<Usd>,
    pub executed_net_value_usd: Qty<Usd>,
    pub planned_delta_to_baseline_usd: Qty<Usd>,
    pub executed_delta_to_baseline_usd: Qty<Usd>,
    /// Strict nominal gain and strict loss against the declared baseline in this same scenario.
    pub brittle: bool,
    /// Scenario accounting only: every movement and its observation cut are hypothetical.
    pub compliance: ComplianceReport,
    pub blockages: Vec<ExecutionBlockage>,
    pub crew_usage: Option<crew::Usage>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionReport {
    pub input: ExecutionInput,
    pub baseline_plan_id: String,
    pub cases: Vec<ExecutionCase>,
    pub digest_hex: String,
    pub evidence_class: EvidenceClass,
}

impl ExecutionReport {
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }
    pub const fn execution_authorized(&self) -> bool {
        false
    }
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

fn domain(what: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, what)
}
fn numerical(error: UnitsError) -> Refusal {
    Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        format!("execution arithmetic: {error}"),
    )
}
fn exact(value: f64) -> Result<ExactQty, Refusal> {
    if !value.is_finite() {
        return Err(domain("execution: non-finite declared quantity"));
    }
    ExactQty::from_decimal_str(&value.to_string()).map_err(numerical)
}
fn reported<D, B, R>(value: ExactQty) -> Result<Qty<D, B, R>, Refusal> {
    let out = value.to_f64();
    if !out.is_finite() || exact(out)? != value {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "execution: physical or monetary output cannot retain its exact decimal value",
        ));
    }
    Ok(Qty::new(out))
}
fn label(value: &str) -> Result<(), Refusal> {
    if value.is_empty()
        || value.len() > 256
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        return Err(domain("execution: invalid identifier or crew role"));
    }
    Ok(())
}
fn source(value: &SourceAnchor) -> Result<(), Refusal> {
    if value.artifact_sha256 == [0; 32]
        || [&value.artifact_path, &value.locator].iter().any(|s| {
            s.is_empty()
                || s.len() > 4096
                || s.trim() != s.as_str()
                || s.chars().any(char::is_control)
        })
    {
        return Err(Refusal::new(
            RefusalCode::UncitedOutput508,
            "execution: invalid source anchor",
        ));
    }
    Ok(())
}
fn unique<'a>(values: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = BTreeSet::new();
    values.into_iter().all(|value| seen.insert(value))
}
fn spend(work: &mut usize, amount: usize) -> Result<(), Refusal> {
    *work = work
        .checked_add(amount)
        .ok_or_else(|| domain("execution work limit"))?;
    if *work > MAX_WORK {
        return Err(domain("execution work limit; no partial report"));
    }
    Ok(())
}

fn period_input(input: &ExecutionInput, plan: &ExecutionPlan) -> ComplianceInput {
    let selected: BTreeSet<_> = plan.block_order.iter().collect();
    ComplianceInput {
        schedule_id: plan.plan_id.clone(),
        site_id: input.site_id.clone(),
        pit_id: input.pit_id.clone(),
        element: input.element.clone(),
        decision_cutoff_ns: input.decision_cutoff_ns,
        period_start_ns: input.period_start_ns,
        period_end_ns: input.period_end_ns,
        approved_at_ns: plan.approved_at_ns,
        schedule_available_at_ns: plan.available_at_ns,
        observed_as_of_ns: input.period_end_ns,
        source: plan.source.clone(),
        movements: Vec::new(),
        blocks: input
            .blocks
            .iter()
            .map(|row| {
                let mut b = row.block.clone();
                if b.due != BlockDue::Backlog && selected.contains(&b.block_id) {
                    b.due = BlockDue::Current;
                }
                b
            })
            .collect(),
    }
}

fn retained_text_budget(
    input: &ExecutionInput,
    indexes: &BTreeMap<&str, usize>,
    runs: usize,
) -> Result<(), Refusal> {
    // Six bytes per source byte bounds JSON escaping; fixed allowances cover keys, quantities and IDs.
    let escaped = |n: usize| n.saturating_mul(6);
    let common = input.blocks.iter().fold(4096_usize, |bytes, row| {
        let names = row
            .block
            .predecessors
            .iter()
            .fold(row.block.block_id.len().saturating_mul(2), |n, id| {
                n.saturating_add(id.len().saturating_add(4))
            });
        bytes.saturating_add(1024).saturating_add(escaped(names))
    });
    let source_width = input
        .scenarios
        .iter()
        .map(|s| {
            s.source
                .artifact_path
                .len()
                .saturating_add(s.source.locator.len())
        })
        .max()
        .unwrap_or(0);
    let count = input.plans.len().saturating_mul(input.scenarios.len());
    let mut estimate = common.saturating_mul(count.saturating_add(1));
    for plan in &input.plans {
        let names = plan
            .plan_id
            .len()
            .saturating_mul(4)
            .saturating_add(plan.source.artifact_path.len())
            .saturating_add(plan.source.locator.len());
        estimate = estimate.saturating_add(escaped(names).saturating_mul(input.scenarios.len()));
        for target in &plan.block_order {
            let row = &input.blocks[indexes[target.as_str()]];
            for actual in std::iter::once(target).chain(&row.adjacent_substitutes) {
                let block = &input.blocks[indexes[actual.as_str()]].block;
                let names = block.predecessors.iter().fold(
                    source_width
                        .saturating_add(256)
                        .saturating_add(plan.plan_id.len())
                        .saturating_add(target.len())
                        .saturating_add(actual.len().saturating_mul(2)),
                    |n, id| n.saturating_add(id.len().saturating_add(4)),
                );
                estimate = estimate.saturating_add(
                    1024_usize
                        .saturating_add(escaped(names))
                        .saturating_mul(input.scenarios.len()),
                );
            }
        }
        if estimate > MAX_RETAINED_TEXT_BYTES / runs {
            return Err(domain(
                "execution retained-text estimate exceeds 64 MiB; reduce the scenario/candidate population",
            ));
        }
    }
    Ok(())
}

fn run_case(
    input: &ExecutionInput,
    plan: &ExecutionPlan,
    scenario: &ExecutionScenario,
    indexes: &BTreeMap<&str, usize>,
    work: &mut usize,
    shift: Option<crew::Shift<'_>>,
) -> Result<ExecutionCase, Refusal> {
    let mut period = period_input(input, plan);
    let mut hours = shift.map(crew::Ledger::new);
    let mut used = vec![ZERO; input.blocks.len()];
    let masses = input
        .blocks
        .iter()
        .map(|b| exact(b.block.dry_tonnes.value()))
        .collect::<Result<Vec<_>, _>>()?;
    let fraction = exact(scenario.attainable_fraction.value())?;
    let caps = masses
        .iter()
        .map(|m| m.checked_mul(fraction).map_err(numerical))
        .collect::<Result<Vec<_>, _>>()?;
    let mut planned = ZERO;
    let mut executed = ZERO;
    let mut blockages = Vec::new();
    for target_id in &plan.block_order {
        let target = indexes[target_id.as_str()];
        planned = planned
            .checked_add(exact(input.blocks[target].net_value_usd.value())?)
            .map_err(numerical)?;
        let mut need = masses[target]
            .checked_sub(used[target])
            .map_err(numerical)?;
        for actual_id in
            std::iter::once(target_id).chain(&input.blocks[target].adjacent_substitutes)
        {
            if need.signum() == 0 {
                break;
            }
            let actual = indexes[actual_id.as_str()];
            let row = &input.blocks[actual];
            spend(work, 1 + row.block.predecessors.len())?;
            let unavailable_face = !row.block.face_available
                || scenario.unavailable_faces.binary_search(actual_id).is_ok();
            let unavailable_crew_role = row
                .crew_role
                .as_ref()
                .filter(|role| scenario.unavailable_crew_roles.binary_search(role).is_ok())
                .cloned();
            let unfinished_predecessors = row
                .block
                .predecessors
                .iter()
                .filter(|id| {
                    let i = indexes[id.as_str()];
                    used[i] != masses[i]
                })
                .cloned()
                .collect::<Vec<_>>();
            if unavailable_face
                || unavailable_crew_role.is_some()
                || !unfinished_predecessors.is_empty()
            {
                blockages.push(ExecutionBlockage {
                    target_block_id: target_id.clone(),
                    block_id: actual_id.clone(),
                    unavailable_face,
                    unavailable_crew_role,
                    unfinished_predecessors,
                });
                continue;
            }
            let left = caps[actual].checked_sub(used[actual]).map_err(numerical)?;
            let take = if left.checked_cmp(need).map_err(numerical)?.is_lt() {
                left
            } else {
                need
            };
            // A substitute draws from its own role's pool, never the missed target's.
            let take = match &mut hours {
                Some(ledger) => ledger.allocate(actual_id, take, masses[actual])?,
                None => take,
            };
            if take.signum() == 0 {
                continue;
            }
            let share = take.checked_div(masses[actual]).map_err(numerical)?;
            let metal = share
                .checked_mul(exact(row.block.planned_metal_grams.value())?)
                .map_err(numerical)?;
            executed = executed
                .checked_add(
                    share
                        .checked_mul(exact(row.net_value_usd.value())?)
                        .map_err(numerical)?,
                )
                .map_err(numerical)?;
            let at = input
                .period_start_ns
                .checked_add(period.movements.len() as i64)
                .filter(|at| *at < input.period_end_ns)
                .ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::TemporalConeViolation110,
                        "execution period lacks distinct hypothetical movement instants",
                    )
                })?;
            let mut anchor = scenario.source.clone();
            anchor.locator = format!(
                "{}; hypothetical {} movement {}",
                anchor.locator,
                plan.plan_id,
                period.movements.len()
            );
            period.movements.push(BlockMovement {
                movement_id: format!("hypothetical-{}", period.movements.len()),
                block_id: actual_id.clone(),
                at_ns: at,
                available_at_ns: input.period_end_ns,
                dry_tonnes: reported(take)?,
                contained_metal_grams: reported(metal)?,
                source: anchor,
            });
            used[actual] = used[actual].checked_add(take).map_err(numerical)?;
            need = need.checked_sub(take).map_err(numerical)?;
        }
    }
    Ok(ExecutionCase {
        plan_id: plan.plan_id.clone(),
        scenario_id: scenario.scenario_id.clone(),
        planned_net_value_usd: reported(planned)?,
        executed_net_value_usd: reported(executed)?,
        planned_delta_to_baseline_usd: Qty::new(0.0),
        executed_delta_to_baseline_usd: Qty::new(0.0),
        brittle: false,
        compliance: evaluate_compliance(&period)?,
        blockages,
        crew_usage: hours.map(crew::Ledger::finish).transpose()?,
    })
}

/// Evaluate every candidate against the same named conditions. No probability or mean winner is inferred.
/// Substitution uses the actual adjacent inventory's grade and net value, never the target's grade.
pub fn evaluate_execution(input: &ExecutionInput) -> Result<ExecutionReport, Refusal> {
    evaluate(input, None)
}

fn evaluate(
    input: &ExecutionInput,
    shift: Option<crew::Shift<'_>>,
) -> Result<ExecutionReport, Refusal> {
    let runs = if shift.is_some() { 2 } else { 1 };
    if input.blocks.is_empty()
        || input.blocks.len() > MAX_BLOCKS
        || input.plans.is_empty()
        || input.plans.len() > MAX_PLANS
        || input.scenarios.is_empty()
        || input.scenarios.len() > MAX_SCENARIOS
        || input
            .blocks
            .len()
            .saturating_mul(input.plans.len())
            .saturating_mul(input.scenarios.len())
            > MAX_CASE_BLOCKS / runs
    {
        return Err(domain("execution population or case-block limit"));
    }
    let mut declared_work = 0;
    for row in &input.blocks {
        spend(&mut declared_work, 1)?;
        spend(&mut declared_work, row.block.predecessors.len())?;
        spend(&mut declared_work, row.adjacent_substitutes.len())?;
        label(&row.block.block_id)?;
        for id in row
            .block
            .predecessors
            .iter()
            .chain(&row.adjacent_substitutes)
        {
            label(id)?;
        }
        if let Some(role) = &row.crew_role {
            label(role)?;
        }
    }
    for plan in &input.plans {
        spend(&mut declared_work, plan.block_order.len())?;
        label(&plan.plan_id)?;
        source(&plan.source)?;
        for id in &plan.block_order {
            label(id)?;
        }
    }
    for scenario in &input.scenarios {
        spend(&mut declared_work, scenario.unavailable_faces.len())?;
        spend(&mut declared_work, scenario.unavailable_crew_roles.len())?;
        label(&scenario.scenario_id)?;
        source(&scenario.source)?;
        for id in scenario
            .unavailable_faces
            .iter()
            .chain(&scenario.unavailable_crew_roles)
        {
            label(id)?;
        }
    }
    for id in [
        &input.study_id,
        &input.site_id,
        &input.pit_id,
        &input.element,
    ] {
        label(id)?;
    }
    source(&input.source)?;
    let graph_rows = input.blocks.iter().fold(input.blocks.len(), |n, row| {
        n.saturating_add(row.block.predecessors.len())
    });
    let retained_graph_rows = graph_rows
        .saturating_mul(input.plans.len())
        .saturating_mul(input.scenarios.len());
    if retained_graph_rows > MAX_WORK {
        return Err(domain(
            "execution retained inventory and predecessor row limit",
        ));
    }
    let mut canonical = input.clone();
    canonical
        .blocks
        .sort_by(|a, b| a.block.block_id.cmp(&b.block.block_id));
    canonical.plans.sort_by(|a, b| a.plan_id.cmp(&b.plan_id));
    canonical
        .scenarios
        .sort_by(|a, b| a.scenario_id.cmp(&b.scenario_id));
    for b in &mut canonical.blocks {
        b.block.predecessors.sort();
    }
    for s in &mut canonical.scenarios {
        s.unavailable_faces.sort();
        s.unavailable_crew_roles.sort();
    }
    let input = &canonical;
    if !unique(input.blocks.iter().map(|b| b.block.block_id.as_str()))
        || !unique(input.plans.iter().map(|p| p.plan_id.as_str()))
        || !unique(input.scenarios.iter().map(|s| s.scenario_id.as_str()))
        || input.plans.iter().filter(|p| p.is_baseline).count() != 1
    {
        return Err(domain(
            "execution requires unique block, plan and scenario identities and one baseline",
        ));
    }
    let indexes: BTreeMap<_, _> = input
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.block.block_id.as_str(), i))
        .collect();
    let roles: BTreeSet<_> = input
        .blocks
        .iter()
        .filter_map(|b| b.crew_role.as_deref())
        .collect();
    if let Some(shift) = shift {
        shift.validate(input)?;
    }
    for row in &input.blocks {
        exact(row.net_value_usd.value())?;
        if let Some(role) = &row.crew_role {
            label(role)?;
        }
        if row.block.due == BlockDue::Current
            || !unique(row.adjacent_substitutes.iter().map(String::as_str))
            || row
                .adjacent_substitutes
                .iter()
                .any(|id| id == &row.block.block_id || !indexes.contains_key(id.as_str()))
        {
            return Err(domain(
                "execution shared inventories must be backlog or unscheduled with distinct known adjacent alternatives",
            ));
        }
    }
    for plan in &input.plans {
        label(&plan.plan_id)?;
        if !unique(plan.block_order.iter().map(String::as_str))
            || plan
                .block_order
                .iter()
                .any(|id| !indexes.contains_key(id.as_str()))
        {
            return Err(domain(
                "execution plan order repeats or names an unknown block",
            ));
        }
        // Reuse the production inventory, source, temporal and graph validator before any simulation indexing.
        evaluate_compliance(&period_input(input, plan))?;
    }
    let mut allocation_work = 0;
    for plan in &input.plans {
        for id in &plan.block_order {
            let row = &input.blocks[indexes[id.as_str()]];
            for actual in std::iter::once(id).chain(&row.adjacent_substitutes) {
                let amount = 1 + input.blocks[indexes[actual.as_str()]]
                    .block
                    .predecessors
                    .len();
                spend(
                    &mut allocation_work,
                    amount.saturating_mul(input.scenarios.len()),
                )?;
            }
        }
    }
    if retained_graph_rows.saturating_add(allocation_work) > MAX_WORK / runs {
        return Err(domain(
            "execution combined retained rows and allocation work limit",
        ));
    }
    retained_text_budget(input, &indexes, runs)?;
    for scenario in &input.scenarios {
        label(&scenario.scenario_id)?;
        source(&scenario.source)?;
        let f = scenario.attainable_fraction.value();
        if !f.is_finite()
            || !(0.0..=1.0).contains(&f)
            || !unique(scenario.unavailable_faces.iter().map(String::as_str))
            || !unique(scenario.unavailable_crew_roles.iter().map(String::as_str))
            || scenario
                .unavailable_faces
                .iter()
                .any(|id| !indexes.contains_key(id.as_str()))
            || scenario
                .unavailable_crew_roles
                .iter()
                .any(|role| !roles.contains(role.as_str()))
        {
            return Err(domain(
                "execution scenario needs a share in [0,1] and distinct known faces and roles",
            ));
        }
        if scenario.available_at_ns > input.decision_cutoff_ns {
            return Err(Refusal::new(
                RefusalCode::AssayLookahead108,
                "execution scenario was unavailable at the decision cut",
            ));
        }
    }
    let baseline = input
        .plans
        .iter()
        .find(|p| p.is_baseline)
        .ok_or_else(|| domain("missing baseline"))?;
    let mut cases = Vec::new();
    let mut work = declared_work;
    for scenario in &input.scenarios {
        let first = cases.len();
        for plan in &input.plans {
            cases.push(run_case(input, plan, scenario, &indexes, &mut work, shift)?);
        }
        let base = cases[first..]
            .iter()
            .find(|c| c.plan_id == baseline.plan_id)
            .ok_or_else(|| domain("missing paired baseline"))?;
        let nominal = exact(base.planned_net_value_usd.value())?;
        let actual = exact(base.executed_net_value_usd.value())?;
        for case in &mut cases[first..] {
            let dp = exact(case.planned_net_value_usd.value())?
                .checked_sub(nominal)
                .map_err(numerical)?;
            let da = exact(case.executed_net_value_usd.value())?
                .checked_sub(actual)
                .map_err(numerical)?;
            case.planned_delta_to_baseline_usd = reported(dp)?;
            case.executed_delta_to_baseline_usd = reported(da)?;
            case.brittle = dp.signum() > 0 && da.signum() < 0;
        }
    }
    let mut enc = Encoder::new_frame(*b"SEXC", if shift.is_some() { 2 } else { 1 });
    encode_input(&mut enc, input);
    if let Some(shift) = shift {
        shift.encode(&mut enc)?;
    }
    for case in &cases {
        enc.put_str(&case.compliance.digest_hex);
    }
    Ok(ExecutionReport {
        baseline_plan_id: baseline.plan_id.clone(),
        digest_hex: blake3_hash(&enc.finish()).to_hex(),
        input: canonical,
        cases,
        evidence_class: EvidenceClass::Assumed,
    })
}

fn encode_source(enc: &mut Encoder, source: &SourceAnchor) {
    enc.put_str(&source.artifact_path);
    enc.put_fixed(&source.artifact_sha256);
    enc.put_str(&source.locator);
}
fn encode_strings(enc: &mut Encoder, values: &[String]) {
    enc.put_u64(values.len() as u64);
    for value in values {
        enc.put_str(value);
    }
}
fn encode_input(enc: &mut Encoder, input: &ExecutionInput) {
    for value in [
        &input.study_id,
        &input.site_id,
        &input.pit_id,
        &input.element,
    ] {
        enc.put_str(value);
    }
    enc.put_str(
        "dry_metric_tonne/contained_gram/100_percent_project/USD/homogeneous_remaining_inventory",
    );
    for value in [
        input.decision_cutoff_ns,
        input.period_start_ns,
        input.period_end_ns,
    ] {
        enc.put_i64(value);
    }
    encode_source(enc, &input.source);
    let bits = |v: f64| if v == 0.0 { 0 } else { v.to_bits() };
    enc.put_u64(input.blocks.len() as u64);
    for row in &input.blocks {
        let b = &row.block;
        enc.put_str(&b.block_id);
        enc.put_str(b.due.as_str());
        enc.put_u8(u8::from(b.is_waste));
        enc.put_u8(u8::from(b.face_available));
        for v in [
            b.dry_tonnes.value(),
            b.planned_metal_grams.value(),
            row.net_value_usd.value(),
        ] {
            enc.put_u64(bits(v));
        }
        encode_strings(enc, &b.predecessors);
        encode_strings(enc, &row.adjacent_substitutes);
        enc.put_u8(u8::from(row.crew_role.is_some()));
        if let Some(role) = &row.crew_role {
            enc.put_str(role);
        }
    }
    enc.put_u64(input.plans.len() as u64);
    for p in &input.plans {
        enc.put_str(&p.plan_id);
        enc.put_u8(u8::from(p.is_baseline));
        enc.put_i64(p.approved_at_ns);
        enc.put_i64(p.available_at_ns);
        encode_source(enc, &p.source);
        encode_strings(enc, &p.block_order);
    }
    enc.put_u64(input.scenarios.len() as u64);
    for s in &input.scenarios {
        enc.put_str(&s.scenario_id);
        enc.put_i64(s.available_at_ns);
        encode_source(enc, &s.source);
        enc.put_u64(bits(s.attainable_fraction.value()));
        encode_strings(enc, &s.unavailable_faces);
        encode_strings(enc, &s.unavailable_crew_roles);
    }
}

#[cfg(test)]
mod tests;
