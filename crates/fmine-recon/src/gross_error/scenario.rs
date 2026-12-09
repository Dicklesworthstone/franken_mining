//! Prospective detection power for a declared persistent measurement bias (BD-150, GATE-TOUCH-02).
//! Determinism: DeterministicPerIsa

use std::collections::BTreeMap;

use fmine_units::{Neutral, Qty};

use super::{BiasPowerAnalysis, BiasVectorSpec, GrossErrorPolicy, analyze_bias_power};
use crate::linear::{LinearReconResult, VariableKey};
use crate::{ExtensiveUnit, ReconError};

/// Signed shifts may use each variable's own units, or a percent of its signed observed reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftBasis {
    ChannelUnits,
    PercentOfObserved,
}

impl ShiftBasis {
    pub fn parse(value: &str) -> Result<Self, ReconError> {
        match value {
            "channel_units" => Ok(Self::ChannelUnits),
            "percent_of_observed" => Ok(Self::PercentOfObserved),
            _ => Err(ReconError::invalid(
                "bias_scenario.basis",
                "expected channel_units or percent_of_observed",
            )),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::ChannelUnits => "channel_units",
            Self::PercentOfObserved => "percent_of_observed",
        }
    }
}

#[derive(Debug)]
pub struct BiasScenario {
    pub basis: ShiftBasis,
    pub independent_periods: u32,
    pub shifts: Vec<(String, Qty<Neutral>)>,
}

#[derive(Debug)]
pub struct AppliedShift {
    pub variable: VariableKey,
    pub declared: Qty<Neutral>,
    pub observed: Qty<ExtensiveUnit>,
    pub channel_delta: Qty<ExtensiveUnit>,
}

#[derive(Debug)]
pub struct ScenarioPower {
    pub basis: ShiftBasis,
    pub independent_periods: u32,
    pub shifts: Vec<AppliedShift>,
    pub analysis: BiasPowerAnalysis,
}

impl BiasScenario {
    /// Apply every shift simultaneously to the same fitted balance and measurement covariance.
    pub fn evaluate(
        &self,
        variables: &BTreeMap<String, VariableKey>,
        fit: &LinearReconResult,
        policy: &GrossErrorPolicy,
    ) -> Result<ScenarioPower, ReconError> {
        if self.shifts.is_empty() {
            return Err(ReconError::invalid(
                "bias_scenario.shifts",
                "at least one named shift is required",
            ));
        }
        let mut applied = BTreeMap::new();
        for (id, declared) in &self.shifts {
            let variable = variables.get(id).ok_or_else(|| {
                ReconError::invalid("bias_scenario.shifts", format!("unknown variable '{id}'"))
            })?;
            let index = fit.index_of(variable).ok_or_else(|| {
                ReconError::invalid(
                    "bias_scenario.shifts",
                    format!("'{id}' is absent from the fitted balance"),
                )
            })?;
            let observed = fit.observed[index].value();
            let declared_v = declared.value();
            let channel_delta = match self.basis {
                ShiftBasis::ChannelUnits => declared_v,
                ShiftBasis::PercentOfObserved => {
                    if observed == 0.0 && declared_v != 0.0 {
                        return Err(ReconError::invalid(
                            "bias_scenario.shifts",
                            format!(
                                "percent shift for '{id}' has a zero observed basis; declare a channel-unit shift"
                            ),
                        ));
                    }
                    observed * (declared_v / 100.0)
                }
            };
            if !channel_delta.is_finite() || !declared_v.is_finite() {
                return Err(ReconError::invalid(
                    "bias_scenario.shifts",
                    format!("non-finite shift for '{id}'"),
                ));
            }
            let shift = AppliedShift {
                variable: variable.clone(),
                declared: *declared,
                observed: Qty::new(observed),
                channel_delta: Qty::new(channel_delta),
            };
            if applied.insert(variable, shift).is_some() {
                return Err(ReconError::invalid(
                    "bias_scenario.shifts",
                    format!("duplicate shift for '{id}'"),
                ));
            }
        }
        let shifts: Vec<_> = applied.into_values().collect();
        let analysis = analyze_bias_power(
            fit,
            policy,
            &BiasVectorSpec {
                periods: self.independent_periods as usize,
                biases: shifts
                    .iter()
                    .map(|s| (s.variable.clone(), s.channel_delta))
                    .collect(),
            },
        )?;
        Ok(ScenarioPower {
            basis: self.basis,
            independent_periods: self.independent_periods,
            shifts,
            analysis,
        })
    }
}
