//! Determinism: BitwisePortable
//! `TailingsDisposalMethod` (incl. `Riverine` `E297`), solution-holding heap / valley-leach
//! facility (`Veladero` trigger limits `E280–E281`), and manual gate/valve position observations
//! with staleness bounds (`Veladero` 2015 open diversion-channel gate `E282`, `G-FREE-2`) (`BD-302`).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Neutral, Qty};

use crate::gistm::ConsequenceClass;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Embankment raise method for conventional impoundments (§18.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbankmentRaiseMethod {
    Upstream,
    Centreline,
    Downstream,
}

/// Complete physical tailings/solution disposal taxonomy (`BD-302`, §18.3, `E280`, `E297`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailingsDisposalMethod {
    Impoundment {
        raise: EmbankmentRaiseMethod,
    },
    FilteredDryStack,
    InPit,
    PasteBackfill,
    CoDisposalWithWaste,
    /// Riverine disposal (e.g. Porgera `E297`): no embankment failure modes; GISTM does not apply.
    Riverine,
    Submarine,
    /// Solution-holding heap or valley-fill leach facility (e.g. Veladero `E280`).
    SolutionHoldingHeapOrVlf,
}

impl TailingsDisposalMethod {
    /// Returns `false` for riverine disposal (`E297`) and solution-holding heaps/VLFs (`E280`),
    /// where permit-derived / downstream-monitoring requirement sets replace GISTM dam framing.
    #[must_use]
    pub const fn gistm_dam_framing_applies(self) -> bool {
        !matches!(self, Self::Riverine | Self::SolutionHoldingHeapOrVlf)
    }
}

/// Attested physical position of a manual gate or valve (`E282`, `G-FREE-2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateValvePosition {
    Closed,
    Open,
    PartiallyOpen,
    PositionUnknown,
}

/// One manual gate/valve observation with freshness bound (`Veladero` diversion gate `E282`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateValveObservation {
    pub device_id: String,
    pub circuit_role: String,
    pub required_containment_position: GateValvePosition,
    /// Observed position (`None` or stale past `max_staleness_seconds` -> `PositionUnknown`).
    pub observed_position: Option<GateValvePosition>,
    pub age_seconds: u64,
    pub max_staleness_seconds: u64,
}

/// One numeric permit trigger limit for a solution-holding VLF/heap (`Veladero` `E280–E281`).
#[derive(Debug, Clone, PartialEq)]
pub struct FacilityTriggerLimit {
    pub parameter_id: String,
    pub unit: String,
    pub max_permitted_value: Qty<Neutral>,
    pub observed_value: Option<Qty<Neutral>>,
    pub age_seconds: u64,
    pub max_staleness_seconds: u64,
    pub required_response_on_breach: String,
}

/// Input for evaluating a facility's containment gates, disposal framing, and trigger limits (`BD-302`).
#[derive(Debug, Clone, PartialEq)]
pub struct FacilityEvidenceInput {
    pub facility_id: String,
    pub disposal_method: TailingsDisposalMethod,
    /// Nullable consequence class (`None` stays explicitly NULL, never inferred).
    pub consequence_class: Option<ConsequenceClass>,
    pub gates_and_valves: Vec<GateValveObservation>,
    pub trigger_limits: Vec<FacilityTriggerLimit>,
}

/// Three-valued facility evidence posture (`G-FREE-1`, `G-FREE-2`, `BD-302`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacilityEvidenceState {
    WithinRegisteredLimits,
    LimitOrContainmentBreach,
    IndeterminateStaleOrUnknown,
}

/// Resolved gate/valve evidence status (`PositionUnknown` NEVER renders `"contained"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedGateStatus {
    pub device_id: String,
    pub effective_position: GateValvePosition,
    pub is_stale: bool,
    pub matches_containment_requirement: Option<bool>,
}

/// Facility evidence-state report (`BD-302`, `E280–E282`, `E297`, `INV-002`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacilityEvidenceReport {
    pub facility_id: String,
    pub gistm_dam_framing_applies: bool,
    pub consequence_class: Option<ConsequenceClass>,
    pub state: FacilityEvidenceState,
    pub escalates_notification: bool,
    pub refusal_code: Option<&'static str>,
    pub gates: Vec<ResolvedGateStatus>,
    pub breached_limits: Vec<String>,
    pub stale_or_unknown_items: Vec<String>,
    pub execution_authorized: bool,
    pub geotechnical_signoff: bool,
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

/// Evaluate facility disposal framing, manual gate/valve staleness (`E282`), and VLF/heap trigger
/// limits (`E280–E281`). Any stale or unknown gate/sensor evaluates to `PositionUnknown` /
/// `IndeterminateStaleOrUnknown` with `FMINE-REF-404` and escalates notification (`G-FREE-2`).
pub fn evaluate_facility_evidence(
    input: &FacilityEvidenceInput,
) -> Result<FacilityEvidenceReport, Refusal> {
    if input.facility_id.trim().is_empty() {
        return Err(domain_err("facility: facility_id must be non-empty"));
    }
    let mut gates = Vec::with_capacity(input.gates_and_valves.len());
    let mut breached_limits = Vec::new();
    let mut stale_or_unknown_items = Vec::new();

    for g in &input.gates_and_valves {
        if g.device_id.trim().is_empty() {
            return Err(domain_err("facility: gate device_id must be non-empty"));
        }
        let is_stale = g.age_seconds > g.max_staleness_seconds;
        let effective_position = if is_stale {
            GateValvePosition::PositionUnknown
        } else {
            g.observed_position
                .unwrap_or(GateValvePosition::PositionUnknown)
        };
        let matches = match effective_position {
            GateValvePosition::PositionUnknown => {
                stale_or_unknown_items.push(format!("gate '{}' position unknown", g.device_id));
                None
            }
            pos => {
                let ok = pos == g.required_containment_position;
                if !ok {
                    breached_limits.push(format!(
                        "gate '{}' observed {:?} != required {:?}",
                        g.device_id, pos, g.required_containment_position
                    ));
                }
                Some(ok)
            }
        };
        gates.push(ResolvedGateStatus {
            device_id: g.device_id.clone(),
            effective_position,
            is_stale,
            matches_containment_requirement: matches,
        });
    }

    for lim in &input.trigger_limits {
        let max_permitted = lim.max_permitted_value.value();
        if lim.parameter_id.trim().is_empty() || !max_permitted.is_finite() {
            return Err(domain_err("facility: invalid trigger limit specification"));
        }
        if lim.age_seconds > lim.max_staleness_seconds {
            stale_or_unknown_items.push(format!(
                "limit '{}' stale ({}s > {}s)",
                lim.parameter_id, lim.age_seconds, lim.max_staleness_seconds
            ));
            continue;
        }
        match lim.observed_value.map(Qty::value) {
            None => stale_or_unknown_items.push(format!("limit '{}' missing", lim.parameter_id)),
            Some(v) if !v.is_finite() => {
                return Err(domain_err(
                    "facility: observed trigger value must be finite",
                ));
            }
            Some(v) if v > max_permitted => {
                breached_limits.push(format!(
                    "{} {:.2} {} > limit {:.2} {} -> {}",
                    lim.parameter_id,
                    v,
                    lim.unit,
                    max_permitted,
                    lim.unit,
                    lim.required_response_on_breach
                ));
            }
            Some(_) => {}
        }
    }

    let (state, escalates_notification, refusal_code) = if !breached_limits.is_empty() {
        let rc = (!stale_or_unknown_items.is_empty())
            .then_some(RefusalCode::StaleTsfInstrumentation404.as_str());
        (FacilityEvidenceState::LimitOrContainmentBreach, true, rc)
    } else if !stale_or_unknown_items.is_empty() {
        (
            FacilityEvidenceState::IndeterminateStaleOrUnknown,
            true,
            Some(RefusalCode::StaleTsfInstrumentation404.as_str()),
        )
    } else {
        (FacilityEvidenceState::WithinRegisteredLimits, false, None)
    };

    let mut enc = Encoder::new_frame(*b"TFAC", 1);
    enc.put_str(&input.facility_id);
    enc.put_u8(match state {
        FacilityEvidenceState::WithinRegisteredLimits => 0,
        FacilityEvidenceState::LimitOrContainmentBreach => 1,
        FacilityEvidenceState::IndeterminateStaleOrUnknown => 2,
    });
    enc.put_u64(breached_limits.len() as u64);
    enc.put_u64(stale_or_unknown_items.len() as u64);
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(FacilityEvidenceReport {
        facility_id: input.facility_id.clone(),
        gistm_dam_framing_applies: input.disposal_method.gistm_dam_framing_applies(),
        consequence_class: input.consequence_class,
        state,
        escalates_notification,
        refusal_code,
        gates,
        breached_limits,
        stale_or_unknown_items,
        execution_authorized: false,
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}
