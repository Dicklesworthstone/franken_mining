//! DESIGN (BD-183, GB-20): finite joint leach scenarios for a pad at a declared cut.
//! Determinism: DeterministicPerIsa

use std::collections::BTreeMap;

use fmine_claim::{AdditivityClass, Claim, Representation, SpatialSupport};
use fmine_core::{codec::Encoder, det, hash::blake3_hash};
use fmine_evidence::{KnowledgeState, Refusal, RefusalCode};
use fmine_units::{ExactQty, Qty, UnitsError};

use super::{Result, put_exact};
use crate::{
    inventory,
    reconciliation::{Kilograms, Metadata},
};

pub const INPUT_METRIC: &str = "plant.heap.inventory_inputs/1";
pub const OUTPUT_METRIC: &str = "plant.heap.recoverable_inventory/1";
const MAX_LIFTS: usize = 64;
const MAX_SCENARIOS: usize = 256;
const NS_PER_DAY: f64 = 86_400_000_000_000.0;

pub mod book;
pub mod panel;

pub use book::BookOwnership as HeapOwnership;

/// Cumulative fraction mobilized since irrigation started. The declared
/// error is Gaussian on this fraction. Observations across lifts are assumed
/// conditionally independent within a scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeachObservation {
    pub observed_at_ns: i64,
    pub available_at_ns: i64,
    pub cumulative_fraction: ExactQty,
    pub standard_deviation: ExactQty,
}

/// Exact nominal metal kg on a single lift. Recovered and lost are disjoint,
/// cumulative debits through the pad's as-of cut. Neither is inferred.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeapLift {
    pub irrigated_at_ns: i64,
    pub contained_kg: ExactQty,
    pub recovered_kg: ExactQty,
    pub lost_kg: ExactQty,
    pub observation: Option<LeachObservation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeachCurve {
    pub ultimate_fraction: ExactQty,
    pub rate_per_day: ExactQty,
}

/// One simultaneous state of every lift. Relative prior weights are positive
/// integers. A member's curves travel together through the update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeapScenario {
    pub weight: u32,
    pub curves: BTreeMap<String, LeachCurve>,
}

/// One element and a declared complete lift population, through an as-of cut
/// in UTC nanoseconds. This is a closed-pad estimate over the submitted lifts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeapInventoryInput {
    pub pad: String,
    pub element: String,
    /// Ownership basis already applied to all lift amounts.
    pub ownership: HeapOwnership,
    pub as_of_ns: i64,
    pub lifts: BTreeMap<String, HeapLift>,
    pub scenarios: BTreeMap<String, HeapScenario>,
}

impl HeapInventoryInput {
    pub fn canonical_tag(&self) -> String {
        let mut enc = Encoder::new_frame(*b"HPIN", 2);
        enc.put_str(&self.pad);
        enc.put_str(&self.element);
        match self.ownership {
            HeapOwnership::ProjectTotal => enc.put_u8(1),
            HeapOwnership::Attributable { interest } => {
                enc.put_u8(2);
                put_exact(&mut enc, interest);
            }
        }
        enc.put_i64(self.as_of_ns);
        enc.put_u64(self.lifts.len() as u64);
        for (id, lift) in &self.lifts {
            enc.put_str(id);
            enc.put_i64(lift.irrigated_at_ns);
            put_exact(&mut enc, lift.contained_kg);
            put_exact(&mut enc, lift.recovered_kg);
            put_exact(&mut enc, lift.lost_kg);
            enc.put_u8(u8::from(lift.observation.is_some()));
            if let Some(observation) = &lift.observation {
                enc.put_i64(observation.observed_at_ns);
                enc.put_i64(observation.available_at_ns);
                put_exact(&mut enc, observation.cumulative_fraction);
                put_exact(&mut enc, observation.standard_deviation);
            }
        }
        enc.put_u64(self.scenarios.len() as u64);
        for (id, scenario) in &self.scenarios {
            enc.put_str(id);
            enc.put_u32(scenario.weight);
            enc.put_u64(scenario.curves.len() as u64);
            for (lift, curve) in &scenario.curves {
                enc.put_str(lift);
                put_exact(&mut enc, curve.ultimate_fraction);
                put_exact(&mut enc, curve.rate_per_day);
            }
        }
        blake3_hash(&enc.finish()).to_hex()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConditionalProbability;
pub type Probability = Qty<ConditionalProbability>;

#[derive(Debug, Clone, PartialEq)]
pub struct HeapPosteriorMember {
    pub weight: Probability,
    /// Absent if the scenario cannot cover the recorded metal debits.
    pub remaining_by_lift_kg: Option<BTreeMap<String, ExactQty>>,
}

/// Recoverable metal, conditional on the declared first-order model, source
/// population and error assumptions. Summaries are computed over joint pad
/// totals. No calibrated coverage, book valuation or execution authority.
#[derive(Debug, Clone, PartialEq)]
pub struct HeapInventoryEstimate {
    pub pad: String,
    pub element: String,
    pub ownership: HeapOwnership,
    pub as_of_ns: i64,
    pub observation_count: usize,
    pub members: BTreeMap<String, HeapPosteriorMember>,
    pub mean_kg: Kilograms,
    pub p10_kg: Kilograms,
    pub p50_kg: Kilograms,
    pub p90_kg: Kilograms,
}

fn invalid(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, detail)
}

fn arithmetic(error: UnitsError) -> Refusal {
    Refusal::new(
        RefusalCode::NumericalCertificateFailed207,
        error.to_string(),
    )
}

fn is_fraction(value: ExactQty) -> bool {
    (0..=value.den()).contains(&value.num())
}

fn named(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.trim() == id && !id.chars().any(char::is_control)
}

fn debits(id: &str, lift: &HeapLift, as_of_ns: i64) -> Result<ExactQty> {
    if !named(id)
        || lift.contained_kg.signum() <= 0
        || lift.recovered_kg.signum() < 0
        || lift.lost_kg.signum() < 0
        || lift.irrigated_at_ns > as_of_ns
    {
        return Err(invalid(format!("invalid heap lift {id:?}")));
    }
    let debit = lift
        .recovered_kg
        .checked_add(lift.lost_kg)
        .map_err(arithmetic)?;
    if lift
        .contained_kg
        .checked_cmp(debit)
        .map_err(arithmetic)?
        .is_lt()
        || (lift.irrigated_at_ns == as_of_ns && debit.signum() > 0)
    {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            format!("lift {id} has metal debits outside its available population"),
        ));
    }
    if let Some(obs) = &lift.observation {
        if obs.available_at_ns > as_of_ns {
            return Err(Refusal::new(
                RefusalCode::AssayLookahead108,
                format!("lift {id} leach observation is unavailable at the as-of cut"),
            ));
        }
        if obs.observed_at_ns <= lift.irrigated_at_ns
            || obs.observed_at_ns > obs.available_at_ns
            || !is_fraction(obs.cumulative_fraction)
            || obs.standard_deviation.signum() <= 0
        {
            return Err(invalid(format!("invalid leach observation for lift {id}")));
        }
    }
    Ok(debit)
}

#[derive(Clone, Copy)]
struct GaussianObservation {
    value: f64,
    sd: f64,
}

struct FeasibleScenario {
    balances: BTreeMap<String, ExactQty>,
    total: ExactQty,
    weight: u32,
    predictions: Vec<f64>,
}

fn log_likelihood_ratio(
    candidate: &FeasibleScenario,
    reference: &FeasibleScenario,
    evidence: &[GaussianObservation],
) -> f64 {
    // Compare Gaussian losses directly so a shared observation cancels
    // before its squared residual can drown out other observations.
    let (mut sum, mut correction) = (0.0_f64, 0.0);
    for ((&predicted, &baseline), obs) in candidate
        .predictions
        .iter()
        .zip(&reference.predictions)
        .zip(evidence)
    {
        let term = 0.5
            * ((predicted - baseline) / obs.sd)
            * (((obs.value - predicted) + (obs.value - baseline)) / obs.sd);
        let next = sum + term;
        correction += if sum.abs() >= term.abs() {
            (sum - next) + term
        } else {
            (term - next) + sum
        };
        sum = next;
    }
    sum + correction
}

/// Update a joint scenario population with leach observations, then deduct the
/// recorded metal debits from ultimate recoverable kg. Impossible scenarios
/// retain their identity with zero posterior mass. The input Claim binds all
/// observations, dispositions and model parameters.
pub fn estimate_heap_inventory(
    input: &Claim<HeapInventoryInput>,
) -> Result<Claim<HeapInventoryEstimate>> {
    let value = &input.value;
    validate_population(value)?;
    inventory::admit_source(
        input,
        INPUT_METRIC,
        &value.canonical_tag(),
        AdditivityClass::NonAdditive,
    )?;
    estimate_population(value, input, &[], |_, _, _| Ok(()))
}

fn validate_population(value: &HeapInventoryInput) -> Result<()> {
    if let HeapOwnership::Attributable { interest } = value.ownership
        && (!is_fraction(interest) || interest.signum() == 0)
    {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            "heap model requires a positive attributable interest of at most 100%",
        ));
    }
    if !named(&value.pad)
        || !named(&value.element)
        || !(1..=MAX_LIFTS).contains(&value.lifts.len())
        || !(1..=MAX_SCENARIOS).contains(&value.scenarios.len())
        || value
            .scenarios
            .values()
            .any(|scenario| scenario.curves.len() != value.lifts.len())
    {
        return Err(invalid(
            "heap inventory requires a named pad and element and a bounded complete joint lift population",
        ));
    }
    Ok(())
}

fn estimate_population<T>(
    value: &HeapInventoryInput,
    input: &Claim<T>,
    supplemental_evidence: &[GaussianObservation],
    append_predictions: impl Fn(&str, &HeapScenario, &mut Vec<f64>) -> Result<()>,
) -> Result<Claim<HeapInventoryEstimate>> {
    let mut metadata = Metadata::new();
    metadata.include(input)?;
    let debits = value
        .lifts
        .iter()
        .map(|(id, lift)| debits(id, lift, value.as_of_ns).map(|debit| (id, debit)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let evidence: Vec<_> = value
        .lifts
        .values()
        .filter_map(|lift| {
            lift.observation
                .as_ref()
                .map(|observation| GaussianObservation {
                    value: observation.cumulative_fraction.to_f64(),
                    sd: observation.standard_deviation.to_f64(),
                })
        })
        .chain(supplemental_evidence.iter().copied())
        .collect();

    let mut evaluated = Vec::with_capacity(value.scenarios.len());
    for (id, scenario) in &value.scenarios {
        if !named(id) || scenario.weight == 0 || !scenario.curves.keys().eq(value.lifts.keys()) {
            return Err(invalid(format!(
                "scenario {id:?} requires positive weight and exactly one curve per lift"
            )));
        }
        let mut predictions = Vec::with_capacity(evidence.len());
        let mut remaining = BTreeMap::new();
        for ((lift_id, lift), curve) in value.lifts.iter().zip(scenario.curves.values()) {
            if !is_fraction(curve.ultimate_fraction) || curve.rate_per_day.signum() <= 0 {
                return Err(invalid(format!(
                    "invalid scenario {id} curve for lift {lift_id}"
                )));
            }
            let balance = lift
                .contained_kg
                .checked_mul(curve.ultimate_fraction)
                .and_then(|ultimate| ultimate.checked_sub(debits[lift_id]))
                .map_err(arithmetic)?;
            remaining.insert(lift_id.clone(), balance);
            if let Some(obs) = &lift.observation {
                let days = (i128::from(obs.observed_at_ns) - i128::from(lift.irrigated_at_ns))
                    as f64
                    / NS_PER_DAY;
                let fraction = -curve.ultimate_fraction.to_f64()
                    * det::expm1(-curve.rate_per_day.to_f64() * days);
                predictions.push(fraction);
            }
        }
        let feasible = if remaining.values().all(|mass| mass.signum() >= 0) {
            let total = remaining
                .values()
                .try_fold(ExactQty::from_integer(0), |sum, &kg| sum.checked_add(kg))
                .map_err(arithmetic)?;
            append_predictions(id, scenario, &mut predictions)?;
            Some(FeasibleScenario {
                balances: remaining,
                total,
                weight: scenario.weight,
                predictions,
            })
        } else {
            None
        };
        evaluated.push((id, feasible));
    }
    let reference = evaluated
        .iter()
        .filter_map(|(_, balance)| balance.as_ref())
        .reduce(|current, candidate| {
            if log_likelihood_ratio(candidate, current, &evidence) > 0.0 {
                candidate
            } else {
                current
            }
        })
        .ok_or_else(|| {
            Refusal::new(
                RefusalCode::NotObservable202,
                "no heap scenario can cover the recorded metal debits",
            )
        })?;
    let scores: Vec<_> = evaluated
        .iter()
        .map(|(_, balance)| {
            balance.as_ref().map_or(f64::NEG_INFINITY, |candidate| {
                log_likelihood_ratio(candidate, reference, &evidence)
            })
        })
        .collect();
    let max_score = scores.iter().copied().fold(0.0_f64, f64::max);
    // Multiply the prior after exponentiation so tied likelihoods retain
    // their original integer weights at an exact cumulative boundary.
    let relative_weights: Vec<_> = evaluated
        .iter()
        .zip(scores)
        .map(|((_, balance), score)| {
            balance.as_ref().map_or(0.0, |candidate| {
                f64::from(candidate.weight) * det::exp(score - max_score)
            })
        })
        .collect();
    let normalizer: f64 = relative_weights.iter().sum();
    let mut totals = Vec::new();
    let mut members = BTreeMap::new();
    let mut enc = Encoder::new_frame(*b"HPRC", 5);
    inventory::put_source_envelope(&mut enc, input, 1);
    for ((id, balance), weight) in evaluated.into_iter().zip(relative_weights) {
        enc.put_str(id);
        enc.put_u8(u8::from(balance.is_some()));
        let (balances, probability) = if let Some(FeasibleScenario {
            balances, total, ..
        }) = balance
        {
            let probability = weight / normalizer;
            totals.push((total.to_f64(), weight));
            put_exact(&mut enc, total);
            (Some(balances), probability)
        } else {
            (None, 0.0)
        };
        enc.put_u64(probability.to_bits());
        members.insert(
            id.clone(),
            HeapPosteriorMember {
                weight: Probability::new(probability),
                remaining_by_lift_kg: balances,
            },
        );
    }
    totals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mean = totals
        .iter()
        .map(|(total, weight)| total * weight)
        .sum::<f64>()
        / normalizer;
    let quantile = |tenths| {
        let mut sum = 0.0;
        totals
            .iter()
            .find(|(_, weight)| {
                sum += *weight;
                10.0 * sum >= f64::from(tenths) * normalizer
            })
            .map(|(total, _)| *total)
            .ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "heap posterior has no normalized quantile",
                )
            })
    };
    let p10 = quantile(1)?;
    let p50 = quantile(5)?;
    let p90 = quantile(9)?;
    let summary = HeapInventoryEstimate {
        pad: value.pad.clone(),
        element: value.element.clone(),
        ownership: value.ownership,
        as_of_ns: value.as_of_ns,
        observation_count: evidence.len(),
        members,
        mean_kg: Kilograms::new(mean),
        p10_kg: Kilograms::new(p10),
        p50_kg: Kilograms::new(p50),
        p90_kg: Kilograms::new(p90),
    };
    Ok(Claim::new(
        OUTPUT_METRIC,
        summary,
        &blake3_hash(&enc.finish()).to_hex(),
        Representation::EnsembleSummary {
            n: totals.len() as u32,
            mean,
            p10,
            p50,
            p90,
        },
        SpatialSupport::PeriodAggregate,
        AdditivityClass::NonAdditive,
        metadata.evidence,
        metadata.epistemic,
        metadata.state.and(KnowledgeState::Estimated),
        metadata.confidentiality,
        metadata.uu.into_values().collect(),
        metadata.parents.into_iter().collect(),
        metadata.anchors.into_iter().collect(),
    ))
}

include!("../../../xtask/testdata/plant_heap_inventory_unit_tests.rs");
