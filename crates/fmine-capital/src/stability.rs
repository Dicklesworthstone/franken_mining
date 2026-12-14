//! DESIGN (BD-229): adapt assessed capital outcomes to the shared decision robustness engine.
//! Determinism: Exact (cash, ownership, debt and information policies are assessed only once).

use super::*;
pub use engine::{METHOD, NO_CLAIM, SelectionStabilityDesign, SelectionStabilitySummary};
use fmine_decide::card::stability::{
    self as engine, SelectionScope, SelectionStabilityProblem, StabilityAlternative,
    StabilityTailLimit, ordered_values as ordered,
};

pub(crate) fn check_work(inputs: &ProgramInputs, population: usize) -> Result<()> {
    if let Some(claim) = &inputs.selection_stability {
        claim.value.check_work(
            inputs.weights.value.states.len(),
            population,
            1 + inputs.entity_valuations.len(),
        )?;
    }
    Ok(())
}

fn missing() -> Refusal {
    bad(
        RefusalCode::NumericalCertificateFailed207,
        "stability requires complete assessed outcomes on the original support",
    )
}

// DESIGN (bd-cp01). Only immutable evaluated programs expose this decision
// boundary. Diagnostics remain readable even without a rankable choice.
fn qualify(summary: Option<&SelectionStabilitySummary>) -> Result<&SelectionStabilitySummary> {
    let unavailable = |reason| bad(RefusalCode::NoClaimInDomain201, reason);
    let s = summary.ok_or_else(|| unavailable(
        "selection frequency unavailable. Declare [[selection_stability]] with a weighted_multinomial method, seed, at least 200 replicates, draws per replicate and sampling basis on complete joint states",
    ))?;
    if s.no_feasible_replicates as usize == s.design.replicates {
        return Err(unavailable(
            "no resample has a feasible choice. Review structural and tail-loss constraints before using selection frequencies",
        ));
    }
    if s.nominal_winners.is_empty() {
        return Err(unavailable(
            "no feasible nominal choice. Review the original constraints before comparing resampled winners",
        ));
    }
    Ok(s)
}

impl EvaluatedProgram {
    /// Selection evidence for the nominal static choice only.
    pub fn decision_stability(&self) -> Result<&SelectionStabilitySummary> {
        qualify(self.summary().selection_stability.as_ref())
    }
}

impl recourse::EvaluatedRecourseProgram {
    /// Initial and realized policy choices. The static comparator qualifies separately.
    pub fn decision_stability(&self) -> Result<&SelectionStabilitySummary> {
        qualify(self.summary().selection_stability.as_ref())
    }
}

impl robustness::kpi::EvaluatedKpiProgram {
    /// A bootstrap of the unconstrained comparator cannot qualify a KPI choice.
    pub fn decision_stability(&self) -> Result<&SelectionStabilitySummary> {
        Err(bad(
            RefusalCode::NoClaimInDomain201,
            "selection frequency unavailable under KPI constraints. Use the threshold frontiers for sensitivity until resampling can reapply every KPI limit",
        ))
    }
}

/// `policies` accompanies the already assessed comparison rows before those rows move into the report.
pub(crate) fn assess(
    inputs: &ProgramInputs,
    choices: &[ProgramChoice],
    policies: Option<&[recourse::PolicyChoice]>,
    metadata: &Metadata,
    nominal_winners: &[String],
) -> Result<Option<SelectionStabilitySummary>> {
    let Some(design) = &inputs.selection_stability else {
        return Ok(None);
    };
    let states = &inputs.weights.value.states;
    let candidates: Vec<_> = inputs
        .candidates
        .iter()
        .map(|c| c.value.candidate_id.clone())
        .collect();
    let mask = |selected: &[String]| {
        selected.iter().try_fold(0_u16, |bits, id| {
            let i = candidates.binary_search(id).map_err(|_| missing())?;
            let bit = 1_u16 << i;
            (bits & bit == 0).then_some(bits | bit).ok_or_else(missing)
        })
    };
    if policies.is_some_and(|rows| rows.len() != choices.len()) {
        return Err(missing());
    }
    let mut scopes = vec![SelectionScope {
        scope: policies.map_or("static", |_| "initial").into(),
        state_id: None,
    }];
    if policies.is_some() {
        scopes.extend(states.iter().map(|(state, _)| SelectionScope {
            scope: "realized_state".into(),
            state_id: Some(state.clone()),
        }));
    }
    let mut alternatives = Vec::with_capacity(choices.len());
    for (index, choice) in choices.iter().enumerate() {
        let structurally_feasible = choice.structural_rejections.is_empty();
        let selections = if let Some(rows) = policies {
            let policy = rows.get(index).ok_or_else(missing)?;
            if policy.policy_id != choice.bundle_id || policy.states.len() != states.len() {
                return Err(missing());
            }
            let mut selections = vec![mask(&policy.initial_selected)?];
            for (row, (state, _)) in policy.states.iter().zip(states) {
                if &row.state_id != state {
                    return Err(missing());
                }
                selections.push(mask(&row.selected)?);
            }
            selections
        } else {
            vec![mask(&choice.selected)?]
        };
        let mut values = Vec::new();
        let mut tail_limits = Vec::new();
        if structurally_feasible {
            values = if inputs.equity.is_some() {
                let stats = choice.per_share_statistics.as_ref().ok_or_else(missing)?;
                ordered(
                    states,
                    stats
                        .states
                        .iter()
                        .map(|row| (row.state_id.as_str(), row.payoff.major)),
                )?
            } else {
                let stats = choice.statistics.as_ref().ok_or_else(missing)?;
                ordered(
                    states,
                    stats
                        .states
                        .iter()
                        .map(|row| (row.state_id.as_str(), row.payoff.major)),
                )?
            };
            for valuation in &choice.entity_valuations {
                if let Some(cap) = valuation.max_tail_loss_per_share {
                    let stats = valuation
                        .per_share_statistics
                        .as_ref()
                        .ok_or_else(missing)?;
                    tail_limits.push(StabilityTailLimit {
                        name: valuation.entity.clone(),
                        limit: cap.major,
                        values: ordered(
                            states,
                            stats
                                .states
                                .iter()
                                .map(|row| (row.state_id.as_str(), row.payoff.major)),
                        )?,
                    });
                }
            }
        }
        alternatives.push(StabilityAlternative {
            alternative_id: choice.bundle_id.clone(),
            structurally_feasible,
            values,
            tail_limits,
            selections,
        });
    }
    let problem = SelectionStabilityProblem {
        design: design.value.clone(),
        states: states.clone(),
        objective_unit: if inputs.equity.is_some() {
            "USD/share"
        } else {
            "USD"
        }
        .into(),
        tail_mass: inputs.policy.value.tail_mass,
        primary_tail_limit: match &inputs.equity {
            Some(equity) => equity.value.max_tail_loss_per_share,
            None => inputs.policy.value.max_tail_loss.map(amount).transpose()?,
        },
        candidate_ids: candidates,
        scopes,
        alternatives,
    };
    let tag = problem.canonical_tag();
    let claim = metadata.claim(
        "capital.selection-stability-problem/1",
        problem,
        &tag,
        AdditivityClass::NonAdditive,
        true,
    );
    let result = engine::evaluate(&claim)?.value;
    if result.nominal_winners != nominal_winners {
        return Err(bad(
            RefusalCode::NumericalCertificateFailed207,
            "stability changed the original model's nominal winners",
        ));
    }
    Ok(Some(result))
}
