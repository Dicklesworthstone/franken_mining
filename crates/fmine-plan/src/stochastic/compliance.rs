//! DESIGN (bd-uxg1, plan §15.8): observed period compliance over declared remaining block inventories.
//! Determinism: BitwisePortable
//! This module has no forecast, fitted trial count, calibration or operational authority.
//! Inputs use dry metric tonnes, contained grams of one element, and 100%-project ownership throughout.
//! Quantities are interpreted as their shortest round-trip decimal representation; checked exact
//! arithmetic preserves decimal conservation without a tolerance, plug, clamping or unit conversion.

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::anchor::SourceAnchor;
use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{EvidenceClass, Refusal, RefusalCode};
use fmine_units::{Contained, Dry, ExactQty, Mass, Qty, UnitsError};

use crate::Fraction;

pub const MAX_BLOCKS: usize = 10_000;
pub const MAX_MOVEMENTS: usize = 100_000;
pub const MAX_PREDECESSOR_EDGES: usize = 100_000;
pub const MAX_PRECEDENCE_CHECKS: usize = 1_000_000;

/// Disjoint obligations: an opening backlog is never also a new obligation in this period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockDue {
    Current,
    Backlog,
    Unscheduled,
}

impl BlockDue {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Backlog => "backlog",
            Self::Unscheduled => "unscheduled",
        }
    }
}

/// One remaining block inventory at period start, scheduled in full or left unscheduled.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedBlock {
    pub block_id: String,
    pub due: BlockDue,
    pub is_waste: bool,
    /// Fixed declared availability for this whole period; extraction from an unavailable face is a finding.
    pub face_available: bool,
    pub dry_tonnes: Qty<Mass, Dry>,
    pub planned_metal_grams: Qty<Mass, Dry, Contained>,
    /// Listed predecessors must finish strictly before extraction. Earlier completed blocks are omitted.
    pub predecessors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockMovement {
    pub movement_id: String,
    pub block_id: String,
    pub at_ns: i64,
    pub available_at_ns: i64,
    pub dry_tonnes: Qty<Mass, Dry>,
    pub contained_metal_grams: Qty<Mass, Dry, Contained>,
    pub source: SourceAnchor,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComplianceInput {
    pub schedule_id: String,
    pub site_id: String,
    pub pit_id: String,
    pub element: String,
    /// Half-open physical observation period.
    pub period_start_ns: i64,
    pub period_end_ns: i64,
    pub decision_cutoff_ns: i64,
    pub approved_at_ns: i64,
    pub schedule_available_at_ns: i64,
    /// Review cut, separate from the earlier schedule decision cut.
    pub observed_as_of_ns: i64,
    pub source: SourceAnchor,
    pub blocks: Vec<PlannedBlock>,
    pub movements: Vec<BlockMovement>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockCompliance {
    pub block_id: String,
    pub due: BlockDue,
    pub is_waste: bool,
    pub available_dry_tonnes: Qty<Mass, Dry>,
    pub extracted_dry_tonnes: Qty<Mass, Dry>,
    pub extracted_metal_grams: Qty<Mass, Dry, Contained>,
    pub remaining_dry_tonnes: Qty<Mass, Dry>,
    pub closing_debt_dry_tonnes: Qty<Mass, Dry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequenceViolation {
    pub movement_id: String,
    pub block_id: String,
    pub unfinished_predecessors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComplianceReport {
    /// All declarations and their source anchors, in canonical block / physical-time-and-ID order.
    pub input: ComplianceInput,
    pub planned_dry_tonnes: Qty<Mass, Dry>,
    pub planned_metal_grams: Qty<Mass, Dry, Contained>,
    pub extracted_dry_tonnes: Qty<Mass, Dry>,
    pub extracted_metal_grams: Qty<Mass, Dry, Contained>,
    pub scheduled_extracted_dry_tonnes: Qty<Mass, Dry>,
    pub backlog_extracted_dry_tonnes: Qty<Mass, Dry>,
    pub unscheduled_extracted_dry_tonnes: Qty<Mass, Dry>,
    pub opening_debt_dry_tonnes: Qty<Mass, Dry>,
    pub cleared_debt_dry_tonnes: Qty<Mass, Dry>,
    pub new_debt_dry_tonnes: Qty<Mass, Dry>,
    pub closing_debt_dry_tonnes: Qty<Mass, Dry>,
    pub closing_stripping_debt_dry_tonnes: Qty<Mass, Dry>,
    pub out_of_sequence_dry_tonnes: Qty<Mass, Dry>,
    pub unavailable_face_dry_tonnes: Qty<Mass, Dry>,
    pub spatial_compliance: Qty<Fraction>,
    /// All observed extraction, including backlog and unscheduled blocks, over the current plan.
    pub volume_compliance: Qty<Fraction>,
    /// Observed contained metal / current planned metal; absent when that denominator is zero.
    pub metal_compliance: Option<Qty<Fraction>>,
    /// In-sequence observed dry mass / all observed dry mass; absent when no work was observed.
    pub sequence_compliance: Option<Qty<Fraction>>,
    pub blocks: Vec<BlockCompliance>,
    pub sequence_violations: Vec<SequenceViolation>,
    pub unavailable_face_movement_ids: Vec<String>,
    pub digest_hex: String,
    pub evidence_class: EvidenceClass,
}

impl ComplianceReport {
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

const ZERO: ExactQty = ExactQty::from_integer(0);

fn domain(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

fn numerical(error: UnitsError) -> Refusal {
    Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        format!("compliance exact arithmetic: {error}"),
    )
}

fn label(value: &str, name: &str, max: usize) -> Result<(), Refusal> {
    if value.is_empty()
        || value.len() > max
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        return Err(domain(format!("compliance: invalid {name}")));
    }
    Ok(())
}

fn source(anchor: &SourceAnchor) -> Result<(), Refusal> {
    label(&anchor.artifact_path, "source artifact path", 4096)?;
    label(&anchor.locator, "source locator", 4096)?;
    if anchor.artifact_sha256 == [0; 32] {
        return Err(Refusal::new(
            RefusalCode::UncitedOutput508,
            "compliance source requires a nonzero SHA-256",
        ));
    }
    Ok(())
}

fn amount(value: f64, positive: bool) -> Result<ExactQty, Refusal> {
    if !value.is_finite() || value < 0.0 || (positive && value == 0.0) {
        return Err(domain(
            "compliance: masses must be finite and nonnegative; dry mass must be positive",
        ));
    }
    ExactQty::from_decimal_str(&value.to_string()).map_err(numerical)
}

fn add(total: &mut ExactQty, value: ExactQty) -> Result<(), Refusal> {
    *total = total.checked_add(value).map_err(numerical)?;
    Ok(())
}

fn ratio(numerator: ExactQty, denominator: ExactQty) -> Result<Option<Qty<Fraction>>, Refusal> {
    if denominator.signum() == 0 {
        return Ok(None);
    }
    Ok(Some(Qty::new(
        numerator
            .checked_div(denominator)
            .map_err(numerical)?
            .to_f64(),
    )))
}

// Physical quantities must preserve the checked decimal balance at the output boundary.
// Dimensionless compliance ratios are presentation approximations of the retained exact inputs.
fn reported_quantity<D, B, R>(value: ExactQty) -> Result<Qty<D, B, R>, Refusal> {
    let displayed = value.to_f64();
    if !displayed.is_finite()
        || ExactQty::from_decimal_str(&displayed.to_string()).map_err(numerical)? != value
    {
        return Err(Refusal::new(
            RefusalCode::NumericalCertificateFailed207,
            "compliance: a physical quantity cannot preserve its exact decimal value in the typed output",
        ));
    }
    Ok(Qty::new(displayed))
}

#[derive(Clone, Copy)]
struct Amounts {
    mass: ExactQty,
    metal: ExactQty,
}

impl Amounts {
    const EMPTY: Self = Self {
        mass: ZERO,
        metal: ZERO,
    };
    fn new(mass: f64, metal: f64) -> Result<Self, Refusal> {
        let value = Self {
            mass: amount(mass, true)?,
            metal: amount(metal, false)?,
        };
        let physical = value
            .mass
            .checked_mul(ExactQty::from_integer(1_000_000))
            .map_err(numerical)?;
        if value
            .metal
            .checked_sub(physical)
            .map_err(numerical)?
            .signum()
            > 0
        {
            return Err(domain(
                "compliance: contained metal cannot exceed total dry mass in grams",
            ));
        }
        Ok(value)
    }
    fn add(&mut self, value: Self) -> Result<(), Refusal> {
        add(&mut self.mass, value.mass)?;
        add(&mut self.metal, value.metal)
    }
}

fn validate_graph(blocks: &[PlannedBlock]) -> Result<(), Refusal> {
    let mut pending = BTreeMap::new();
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut edges = 0_usize;
    for block in blocks {
        if pending
            .insert(block.block_id.as_str(), block.predecessors.len())
            .is_some()
        {
            return Err(domain(format!(
                "compliance: duplicate block {}",
                block.block_id
            )));
        }
        edges = edges
            .checked_add(block.predecessors.len())
            .ok_or_else(|| domain("too many predecessors"))?;
        if edges > MAX_PREDECESSOR_EDGES {
            return Err(domain("compliance: too many predecessor edges"));
        }
        for predecessor in &block.predecessors {
            children
                .entry(predecessor)
                .or_default()
                .push(&block.block_id);
        }
        if block.predecessors.windows(2).any(|w| w[0] == w[1]) {
            return Err(domain(format!(
                "compliance: repeated predecessor for {}",
                block.block_id
            )));
        }
    }
    if children.keys().any(|id| !pending.contains_key(id)) {
        return Err(Refusal::new(
            RefusalCode::SupportMismatch102,
            "compliance: predecessor is not a listed remaining block",
        ));
    }
    let mut ready: BTreeSet<&str> = pending
        .iter()
        .filter_map(|(id, &n)| (n == 0).then_some(*id))
        .collect();
    let mut visited = 0;
    while let Some(id) = ready.pop_first() {
        visited += 1;
        for child in children.get(id).into_iter().flatten() {
            let count = pending
                .get_mut(child)
                .ok_or_else(|| domain("compliance: unknown child"))?;
            *count -= 1;
            if *count == 0 {
                ready.insert(child);
            }
        }
    }
    if visited != blocks.len() {
        return Err(domain("compliance: predecessor graph contains a cycle"));
    }
    Ok(())
}

/// Evaluate a complete physical period against the schedule known at its decision cutoff.
///
/// All sources remain declarations (Assumed); an anchor does not authenticate a measurement or approval.
/// Ratios above one remain above one. Negative remaining mass refuses, never becoming extra compliance.
pub fn evaluate_compliance(input: &ComplianceInput) -> Result<ComplianceReport, Refusal> {
    for (value, name) in [
        (&input.schedule_id, "schedule_id"),
        (&input.site_id, "site_id"),
        (&input.pit_id, "pit_id"),
    ] {
        label(value, name, 256)?;
    }
    if !matches!(input.element.as_str(), "Au" | "Cu" | "Ag" | "Sn") {
        return Err(domain(
            "compliance: supported elements are Au, Cu, Ag and Sn",
        ));
    }
    source(&input.source)?;
    if input.period_start_ns >= input.period_end_ns || input.observed_as_of_ns < input.period_end_ns
    {
        return Err(Refusal::new(
            RefusalCode::TemporalConeViolation110,
            "compliance requires a nonempty complete period at the observation cut",
        ));
    }
    if input.decision_cutoff_ns > input.period_start_ns
        || input.approved_at_ns > input.decision_cutoff_ns
        || input.schedule_available_at_ns > input.decision_cutoff_ns
    {
        return Err(Refusal::new(
            RefusalCode::AssayLookahead108,
            "compliance schedule approval and availability must precede the decision cut and period",
        ));
    }
    if input.blocks.is_empty()
        || input.blocks.len() > MAX_BLOCKS
        || input.movements.len() > MAX_MOVEMENTS
    {
        return Err(domain(
            "compliance: block or movement population outside supported bounds",
        ));
    }
    let mut edges = 0_usize;
    for block in &input.blocks {
        label(&block.block_id, "block_id", 256)?;
        edges = edges
            .checked_add(block.predecessors.len())
            .ok_or_else(|| domain("too many predecessors"))?;
        if edges > MAX_PREDECESSOR_EDGES {
            return Err(domain("compliance: too many predecessor edges"));
        }
        for id in &block.predecessors {
            label(id, "predecessor ID", 256)?;
        }
    }
    for movement in &input.movements {
        label(&movement.movement_id, "movement_id", 256)?;
        label(&movement.block_id, "movement block_id", 256)?;
        source(&movement.source)?;
    }
    let mut canonical = input.clone();
    canonical.blocks.sort_by(|a, b| a.block_id.cmp(&b.block_id));
    canonical
        .movements
        .sort_by(|a, b| (a.at_ns, &a.movement_id).cmp(&(b.at_ns, &b.movement_id)));
    for block in &mut canonical.blocks {
        block.predecessors.sort();
    }
    validate_graph(&canonical.blocks)?;
    let mut planned = Amounts::EMPTY;
    let mut capacities = BTreeMap::new();
    let mut opening = ZERO;
    for block in &canonical.blocks {
        let amounts = Amounts::new(block.dry_tonnes.value(), block.planned_metal_grams.value())?;
        capacities.insert(block.block_id.as_str(), amounts);
        match block.due {
            BlockDue::Current => planned.add(amounts)?,
            BlockDue::Backlog => add(&mut opening, amounts.mass)?,
            BlockDue::Unscheduled => {}
        }
    }
    if planned.mass.signum() == 0 {
        return Err(domain(
            "compliance: current scheduled dry mass denominator is zero",
        ));
    }
    let blocks: BTreeMap<&str, &PlannedBlock> = canonical
        .blocks
        .iter()
        .map(|b| (b.block_id.as_str(), b))
        .collect();
    let mut movement_ids = BTreeSet::new();
    let mut movement_sources = BTreeSet::new();
    let mut actual: BTreeMap<&str, Amounts> = BTreeMap::new();
    let mut progress: BTreeMap<&str, ExactQty> = BTreeMap::new();
    let mut out_of_sequence = ZERO;
    let mut unavailable = ZERO;
    let mut sequence_violations = Vec::new();
    let mut unavailable_face_movement_ids = Vec::new();
    let mut precedence_checks = 0_usize;
    let mut remaining = canonical.movements.as_slice();
    while let Some(first) = remaining.first() {
        let (group, rest) =
            remaining.split_at(remaining.partition_point(|m| m.at_ns == first.at_ns));
        // Progress is updated only after the whole instant: sorting IDs cannot create precedence.
        for movement in group {
            if !movement_ids.insert(&movement.movement_id)
                || !movement_sources
                    .insert((movement.source.artifact_sha256, &movement.source.locator))
            {
                return Err(domain(
                    "compliance: repeated movement identity or source record",
                ));
            }
            if movement.at_ns < canonical.period_start_ns
                || movement.at_ns >= canonical.period_end_ns
            {
                return Err(Refusal::new(
                    RefusalCode::SupportMismatch102,
                    "compliance movement is outside the physical period",
                ));
            }
            if movement.available_at_ns < movement.at_ns
                || movement.available_at_ns > canonical.observed_as_of_ns
            {
                return Err(Refusal::new(
                    RefusalCode::AssayLookahead108,
                    "compliance movement has impossible or unavailable observation timing",
                ));
            }
            let block = blocks.get(movement.block_id.as_str()).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::SupportMismatch102,
                    "compliance movement names an unlisted block",
                )
            })?;
            let amounts = Amounts::new(
                movement.dry_tonnes.value(),
                movement.contained_metal_grams.value(),
            )?;
            actual
                .entry(&movement.block_id)
                .or_insert(Amounts::EMPTY)
                .add(amounts)?;
            let mut unfinished = Vec::new();
            precedence_checks = precedence_checks
                .checked_add(block.predecessors.len())
                .filter(|&n| n <= MAX_PRECEDENCE_CHECKS)
                .ok_or_else(|| {
                    domain("compliance: predecessor-check budget exceeded; no partial report")
                })?;
            for predecessor in &block.predecessors {
                let capacity = capacities
                    .get(predecessor.as_str())
                    .ok_or_else(|| domain("compliance: missing predecessor inventory"))?;
                let completed = progress.get(predecessor.as_str()).copied().unwrap_or(ZERO);
                if capacity
                    .mass
                    .checked_sub(completed)
                    .map_err(numerical)?
                    .signum()
                    > 0
                {
                    unfinished.push(predecessor.clone());
                }
            }
            if !unfinished.is_empty() {
                add(&mut out_of_sequence, amounts.mass)?;
                sequence_violations.push(SequenceViolation {
                    movement_id: movement.movement_id.clone(),
                    block_id: movement.block_id.clone(),
                    unfinished_predecessors: unfinished,
                });
            }
            if !block.face_available {
                add(&mut unavailable, amounts.mass)?;
                unavailable_face_movement_ids.push(movement.movement_id.clone());
            }
        }
        for movement in group {
            add(
                progress.entry(&movement.block_id).or_insert(ZERO),
                amount(movement.dry_tonnes.value(), true)?,
            )?;
        }
        remaining = rest;
    }
    let mut extracted = Amounts::EMPTY;
    let mut scheduled = ZERO;
    let mut backlog = ZERO;
    let mut unscheduled = ZERO;
    let mut new_debt = ZERO;
    let mut closing_debt = ZERO;
    let mut stripping = ZERO;
    let mut rows = Vec::with_capacity(canonical.blocks.len());
    for block in &canonical.blocks {
        let capacity = capacities
            .get(block.block_id.as_str())
            .ok_or_else(|| domain("compliance: missing block inventory"))?;
        let observed = actual
            .get(block.block_id.as_str())
            .copied()
            .unwrap_or(Amounts::EMPTY);
        let left = capacity
            .mass
            .checked_sub(observed.mass)
            .map_err(numerical)?;
        if left.signum() < 0 {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "compliance: extraction exceeds the remaining inventory of block {}",
                    block.block_id
                ),
            ));
        }
        extracted.add(observed)?;
        let debt = match block.due {
            BlockDue::Current => {
                add(&mut scheduled, observed.mass)?;
                add(&mut new_debt, left)?;
                left
            }
            BlockDue::Backlog => {
                add(&mut backlog, observed.mass)?;
                left
            }
            BlockDue::Unscheduled => {
                add(&mut unscheduled, observed.mass)?;
                ZERO
            }
        };
        add(&mut closing_debt, debt)?;
        if block.is_waste {
            add(&mut stripping, debt)?;
        }
        rows.push(BlockCompliance {
            block_id: block.block_id.clone(),
            due: block.due,
            is_waste: block.is_waste,
            available_dry_tonnes: reported_quantity(capacity.mass)?,
            extracted_dry_tonnes: reported_quantity(observed.mass)?,
            extracted_metal_grams: reported_quantity(observed.metal)?,
            remaining_dry_tonnes: reported_quantity(left)?,
            closing_debt_dry_tonnes: reported_quantity(debt)?,
        });
    }
    let in_sequence = extracted
        .mass
        .checked_sub(out_of_sequence)
        .map_err(numerical)?;
    let mut enc = Encoder::new_frame(*b"SCOM", 1);
    encode_input(&mut enc, &canonical);
    for value in [
        planned.mass,
        planned.metal,
        extracted.mass,
        extracted.metal,
        scheduled,
        backlog,
        unscheduled,
        opening,
        new_debt,
        closing_debt,
        stripping,
        out_of_sequence,
        unavailable,
    ] {
        enc.put_fixed(&value.num().to_le_bytes());
        enc.put_fixed(&value.den().to_le_bytes());
    }
    Ok(ComplianceReport {
        planned_dry_tonnes: reported_quantity(planned.mass)?,
        planned_metal_grams: reported_quantity(planned.metal)?,
        extracted_dry_tonnes: reported_quantity(extracted.mass)?,
        extracted_metal_grams: reported_quantity(extracted.metal)?,
        scheduled_extracted_dry_tonnes: reported_quantity(scheduled)?,
        backlog_extracted_dry_tonnes: reported_quantity(backlog)?,
        unscheduled_extracted_dry_tonnes: reported_quantity(unscheduled)?,
        opening_debt_dry_tonnes: reported_quantity(opening)?,
        cleared_debt_dry_tonnes: reported_quantity(backlog)?,
        new_debt_dry_tonnes: reported_quantity(new_debt)?,
        closing_debt_dry_tonnes: reported_quantity(closing_debt)?,
        closing_stripping_debt_dry_tonnes: reported_quantity(stripping)?,
        out_of_sequence_dry_tonnes: reported_quantity(out_of_sequence)?,
        unavailable_face_dry_tonnes: reported_quantity(unavailable)?,
        spatial_compliance: ratio(scheduled, planned.mass)?
            .ok_or_else(|| domain("missing current denominator"))?,
        volume_compliance: ratio(extracted.mass, planned.mass)?
            .ok_or_else(|| domain("missing current denominator"))?,
        metal_compliance: ratio(extracted.metal, planned.metal)?,
        sequence_compliance: ratio(in_sequence, extracted.mass)?,
        blocks: rows,
        sequence_violations,
        unavailable_face_movement_ids,
        digest_hex: blake3_hash(&enc.finish()).to_hex(),
        input: canonical,
        evidence_class: EvidenceClass::Assumed,
    })
}

fn encode_source(enc: &mut Encoder, source: &SourceAnchor) {
    enc.put_str(&source.artifact_path);
    enc.put_fixed(&source.artifact_sha256);
    enc.put_str(&source.locator);
}

fn encode_input(enc: &mut Encoder, input: &ComplianceInput) {
    for value in [
        &input.schedule_id,
        &input.site_id,
        &input.pit_id,
        &input.element,
    ] {
        enc.put_str(value);
    }
    enc.put_str("dry_metric_tonne/contained_gram/100_percent_project");
    for value in [
        input.period_start_ns,
        input.period_end_ns,
        input.decision_cutoff_ns,
        input.approved_at_ns,
        input.schedule_available_at_ns,
        input.observed_as_of_ns,
    ] {
        enc.put_i64(value);
    }
    encode_source(enc, &input.source);
    let bits = |value: f64| if value == 0.0 { 0 } else { value.to_bits() };
    enc.put_u64(input.blocks.len() as u64);
    for block in &input.blocks {
        enc.put_str(&block.block_id);
        enc.put_str(block.due.as_str());
        enc.put_u8(u8::from(block.is_waste));
        enc.put_u8(u8::from(block.face_available));
        enc.put_u64(bits(block.dry_tonnes.value()));
        enc.put_u64(bits(block.planned_metal_grams.value()));
        enc.put_u64(block.predecessors.len() as u64);
        for id in &block.predecessors {
            enc.put_str(id);
        }
    }
    enc.put_u64(input.movements.len() as u64);
    for movement in &input.movements {
        enc.put_str(&movement.movement_id);
        enc.put_str(&movement.block_id);
        enc.put_i64(movement.at_ns);
        enc.put_i64(movement.available_at_ns);
        enc.put_u64(bits(movement.dry_tonnes.value()));
        enc.put_u64(bits(movement.contained_metal_grams.value()));
        encode_source(enc, &movement.source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(locator: &str) -> SourceAnchor {
        SourceAnchor::new("synthetic/compliance.json", [1; 32], locator)
    }

    fn block(id: &str, due: BlockDue, mass: f64, metal: f64) -> PlannedBlock {
        PlannedBlock {
            block_id: id.into(),
            due,
            is_waste: false,
            face_available: true,
            dry_tonnes: Qty::new(mass),
            planned_metal_grams: Qty::new(metal),
            predecessors: vec![],
        }
    }

    fn movement(id: &str, block_id: &str, at: i64, mass: f64, metal: f64) -> BlockMovement {
        BlockMovement {
            movement_id: id.into(),
            block_id: block_id.into(),
            at_ns: at,
            available_at_ns: at + 1,
            dry_tonnes: Qty::new(mass),
            contained_metal_grams: Qty::new(metal),
            source: anchor(id),
        }
    }

    fn example() -> ComplianceInput {
        ComplianceInput {
            schedule_id: "plan-1".into(),
            site_id: "synthetic-site".into(),
            pit_id: "pit-a".into(),
            element: "Au".into(),
            period_start_ns: 10,
            period_end_ns: 20,
            decision_cutoff_ns: 9,
            approved_at_ns: 8,
            schedule_available_at_ns: 9,
            observed_as_of_ns: 25,
            source: anchor("schedule"),
            blocks: vec![block("ore", BlockDue::Current, 100.0, 200.0)],
            movements: vec![movement("m1", "ore", 12, 100.0, 200.0)],
        }
    }

    #[test]
    fn exact_compliance_and_no_work_keep_distinct_denominators() {
        let mut input = example();
        let report = evaluate_compliance(&input).unwrap();
        assert_eq!(report.spatial_compliance.value(), 1.0);
        assert_eq!(report.volume_compliance.value(), 1.0);
        assert_eq!(report.metal_compliance.unwrap().value(), 1.0);
        assert_eq!(report.sequence_compliance.unwrap().value(), 1.0);
        assert_eq!(report.closing_debt_dry_tonnes.value(), 0.0);
        assert_eq!(report.evidence_class, EvidenceClass::Assumed);
        assert!(
            !report.execution_authorized()
                && !report.reserve_disclosure_claim()
                && !report.geotechnical_signoff()
                && !report.regulatory_compliance_claim()
        );
        input.movements.clear();
        let report = evaluate_compliance(&input).unwrap();
        assert_eq!(report.spatial_compliance.value(), 0.0);
        assert_eq!(report.metal_compliance.unwrap().value(), 0.0);
        assert_eq!(report.sequence_compliance, None);
        assert_eq!(report.closing_debt_dry_tonnes.value(), 100.0);
        input.blocks[0].planned_metal_grams = Qty::new(0.0);
        assert_eq!(evaluate_compliance(&input).unwrap().metal_compliance, None);
    }

    #[test]
    fn backlog_substitution_and_stripping_debt_do_not_double_count() {
        let mut input = example();
        let mut waste = block("waste", BlockDue::Backlog, 40.0, 0.0);
        waste.is_waste = true;
        input.blocks.extend([
            waste,
            block("substitute", BlockDue::Unscheduled, 50.0, 25.0),
        ]);
        input.movements = vec![
            movement("ore-part", "ore", 12, 60.0, 120.0),
            movement("old-waste", "waste", 13, 30.0, 0.0),
            movement("replacement", "substitute", 14, 50.0, 25.0),
        ];
        let r = evaluate_compliance(&input).unwrap();
        assert_eq!(r.spatial_compliance.value(), 0.6);
        assert_eq!(r.volume_compliance.value(), 1.4);
        assert_eq!(r.metal_compliance.unwrap().value(), 0.725);
        assert_eq!(r.opening_debt_dry_tonnes.value(), 40.0);
        assert_eq!(r.cleared_debt_dry_tonnes.value(), 30.0);
        assert_eq!(r.new_debt_dry_tonnes.value(), 40.0);
        assert_eq!(r.closing_debt_dry_tonnes.value(), 50.0);
        assert_eq!(r.closing_stripping_debt_dry_tonnes.value(), 10.0);
        assert_eq!(
            r.scheduled_extracted_dry_tonnes.value()
                + r.backlog_extracted_dry_tonnes.value()
                + r.unscheduled_extracted_dry_tonnes.value(),
            r.extracted_dry_tonnes.value()
        );
        assert_eq!(
            r.blocks
                .iter()
                .map(|b| b.extracted_metal_grams.value())
                .sum::<f64>(),
            145.0
        );
    }

    #[test]
    fn predecessors_finish_strictly_before_extraction_and_faces_remain_findings() {
        let mut input = example();
        input.blocks[0].predecessors = vec!["waste".into()];
        input.blocks[0].face_available = false;
        input
            .blocks
            .push(block("waste", BlockDue::Backlog, 20.0, 0.0));
        input
            .movements
            .push(movement("a-finishes-first-by-id", "waste", 12, 20.0, 0.0));
        let r = evaluate_compliance(&input).unwrap();
        assert_eq!(r.out_of_sequence_dry_tonnes.value(), 100.0);
        assert_eq!(r.sequence_violations[0].unfinished_predecessors, ["waste"]);
        assert_eq!(r.unavailable_face_dry_tonnes.value(), 100.0);
        assert_eq!(r.unavailable_face_movement_ids, ["m1"]);
        assert_eq!(r.spatial_compliance.value(), 1.0);
        input.movements[1].at_ns = 11;
        assert_eq!(
            evaluate_compliance(&input)
                .unwrap()
                .out_of_sequence_dry_tonnes
                .value(),
            0.0
        );
    }

    #[test]
    fn decimal_inventory_is_exact_and_over_extraction_refuses() {
        let mut input = example();
        input.blocks[0].dry_tonnes = Qty::new(0.3);
        input.blocks[0].planned_metal_grams = Qty::new(0.0);
        input.movements = vec![
            movement("one", "ore", 11, 0.1, 0.0),
            movement("two", "ore", 12, 0.2, 0.0),
        ];
        let r = evaluate_compliance(&input).unwrap();
        assert_eq!(r.spatial_compliance.value(), 1.0);
        assert_eq!(r.closing_debt_dry_tonnes.value(), 0.0);
        input.movements[1].dry_tonnes = Qty::new(0.200_000_000_000_000_04);
        assert_eq!(
            evaluate_compliance(&input).unwrap_err().code,
            "FMINE-REF-101"
        );
    }

    #[test]
    fn unrepresentable_physical_outputs_refuse_instead_of_losing_mass_or_metal() {
        let mut input = example();
        input.movements.clear();
        input.blocks = vec![
            block("big", BlockDue::Current, 1e16, 0.0),
            block("small", BlockDue::Current, 1.0, 0.0),
        ];
        // Both inputs are representable; their exact sum 10000000000000001 is not.
        assert_eq!(
            evaluate_compliance(&input).unwrap_err().code,
            "FMINE-REF-207"
        );
        input.blocks[1].dry_tonnes = Qty::new(2.0);
        assert_eq!(
            evaluate_compliance(&input)
                .unwrap()
                .planned_dry_tonnes
                .value(),
            10_000_000_000_000_002.0,
        );
        input.blocks = vec![
            block("big", BlockDue::Current, 1e12, 1e16),
            block("small", BlockDue::Current, 1.0, 1.0),
        ];
        assert_eq!(
            evaluate_compliance(&input).unwrap_err().code,
            "FMINE-REF-207"
        );
        input.blocks = vec![block("big", BlockDue::Current, 1e16, 0.0)];
        input.movements = vec![movement("one", "big", 12, 1.0, 0.0)];
        // The actual one tonne must not disappear from a rounded closing debt.
        assert_eq!(
            evaluate_compliance(&input).unwrap_err().code,
            "FMINE-REF-207"
        );
    }

    #[test]
    fn all_input_metadata_is_bound_and_permutations_preserve_the_report() {
        let mut input = example();
        input.blocks.extend([
            block("left", BlockDue::Backlog, 10.0, 0.0),
            block("right", BlockDue::Backlog, 10.0, 0.0),
        ]);
        input.blocks[0].predecessors = vec!["right".into(), "left".into()];
        input.movements.extend([
            movement("left-m", "left", 10, 10.0, 0.0),
            movement("right-m", "right", 11, 10.0, 0.0),
        ]);
        let r = evaluate_compliance(&input).unwrap();
        input.blocks.reverse();
        input.movements.reverse();
        for b in &mut input.blocks {
            b.predecessors.reverse();
        }
        assert_eq!(r, evaluate_compliance(&input).unwrap());
        let mut variants = Vec::new();
        let mut x = input.clone();
        x.source.artifact_sha256[0] = 2;
        variants.push(x);
        let mut x = input.clone();
        x.approved_at_ns = 7;
        variants.push(x);
        let mut x = input.clone();
        x.schedule_available_at_ns = 8;
        variants.push(x);
        let mut x = input.clone();
        x.element = "Ag".into();
        variants.push(x);
        let mut x = input.clone();
        x.blocks[0].due = BlockDue::Unscheduled;
        variants.push(x);
        let mut x = input.clone();
        x.blocks[0].is_waste = true;
        variants.push(x);
        let mut x = input.clone();
        x.blocks[0].face_available = false;
        variants.push(x);
        let mut x = input.clone();
        x.blocks[2].predecessors.clear();
        variants.push(x);
        let mut x = input.clone();
        x.movements[0].available_at_ns += 1;
        variants.push(x);
        let mut x = input.clone();
        x.movements[0].source.locator.push_str("-changed");
        variants.push(x);
        let mut x = input.clone();
        x.movements[0].source.artifact_sha256[0] = 2;
        variants.push(x);
        let mut x = input.clone();
        x.movements[0].contained_metal_grams = Qty::new(1.0);
        variants.push(x);
        for x in variants {
            assert_ne!(r.digest_hex, evaluate_compliance(&x).unwrap().digest_hex);
        }
    }

    #[test]
    fn duplicated_or_unknown_records_and_invalid_graphs_refuse() {
        let input = example();
        let mut x = input.clone();
        x.movements.push(x.movements[0].clone());
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-109");
        x.movements[1].movement_id = "different-id-same-source".into();
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-109");
        let mut x = input.clone();
        x.blocks.push(x.blocks[0].clone());
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-109");
        let mut x = input.clone();
        x.movements[0].block_id = "absent".into();
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-102");
        let mut x = input.clone();
        x.blocks[0].predecessors = vec!["absent".into()];
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-102");
        let mut x = input.clone();
        x.blocks[0].predecessors = vec!["ore".into()];
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-109");
        let mut x = input;
        x.blocks[0].due = BlockDue::Backlog;
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-109");
    }

    #[test]
    fn future_approval_unavailable_observations_and_wrong_period_refuse() {
        let input = example();
        for field in 0..4 {
            let mut x = input.clone();
            match field {
                0 => x.approved_at_ns = 10,
                1 => x.schedule_available_at_ns = 10,
                2 => x.movements[0].available_at_ns = 26,
                _ => x.movements[0].available_at_ns = 11,
            }
            assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-108");
        }
        let mut x = input.clone();
        x.observed_as_of_ns = 19;
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-110");
        let mut x = input;
        x.movements[0].at_ns = 20;
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-102");
    }

    #[test]
    fn physical_and_exact_arithmetic_domain_failures_refuse() {
        let input = example();
        for value in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            let mut x = input.clone();
            x.blocks[0].dry_tonnes = Qty::new(value);
            assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-109");
        }
        let mut x = input.clone();
        x.movements[0].contained_metal_grams = Qty::new(100_000_001.0);
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-109");
        let mut x = input.clone();
        x.element = "Xx".into();
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-109");
        let mut x = input.clone();
        x.blocks[0].predecessors = vec!["ore".into(); MAX_PREDECESSOR_EDGES + 1];
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-109");
        let mut x = input;
        x.blocks[0].dry_tonnes = Qty::new(f64::MAX);
        assert_eq!(evaluate_compliance(&x).unwrap_err().code, "FMINE-REF-207");
    }
}
