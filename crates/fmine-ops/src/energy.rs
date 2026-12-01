//! Determinism: BitwisePortable
//! `EnergyEnvelope` piecewise-linear active/reactive (`MW / MVAr`) microgrid and curtailment
//! co-optimizer (`BD-320`, plan §16.8; Lumwana `E668` STATCOM/BESS/SAPP + Kibali `E669`
//! 3-hydro/solar/BESS/diesel).

use fmine_core::codec::Encoder;
use fmine_core::det::sqrt;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Generation or storage tier class in a mine-site `EnergyEnvelope` (§16.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerTierKind {
    RunOfRiverHydro,
    SolarPv,
    BessDischarge,
    GridOrPoolImport,
    EmergencyOrDieselPeaking,
}

impl PowerTierKind {
    /// True for zero-combustion renewable sources (hydro + solar).
    #[must_use]
    pub const fn is_renewable(self) -> bool {
        matches!(self, Self::RunOfRiverHydro | Self::SolarPv)
    }
}

/// One piecewise-linear tier in the site's power supply stack (`BD-320`, §16.8).
#[derive(Debug, Clone, PartialEq)]
pub struct PowerSupplyTier {
    pub tier_id: String,
    pub kind: PowerTierKind,
    /// Available active power capacity in this period (MW >= 0).
    pub available_mw: f64,
    /// Marginal operating cost in USD/MWh (>= 0).
    pub marginal_cost_usd_per_mwh: f64,
    /// Marginal emissions intensity in kg CO2e / MWh (>= 0).
    pub co2_kg_per_mwh: f64,
}

/// Period-level active/reactive power dispatch and curtailment request (`BD-320`, `E668–E669`).
#[derive(Debug, Clone, PartialEq)]
pub struct EnergyEnvelopeInput {
    pub site_id: String,
    pub period_label: String,
    pub period_hours: f64,
    /// Site active power demand (MW > 0: comminution, hoisting, electrified shovels, POX, dewatering).
    pub active_demand_mw: f64,
    /// Uncompensated site reactive power demand (MVAr >= 0).
    pub reactive_demand_mvar: f64,
    /// Installed STATCOM + switched capacitor bank reactive compensation (MVAr >= 0; Lumwana `E668`).
    pub statcom_compensation_mvar: f64,
    /// Transmission / weak-grid apparent-power ceiling (MVA > 0).
    pub apparent_power_ceiling_mva: f64,
    /// Baseline diesel spinning-reserve generator count without BESS (`Kibali`: `9`, `E669`).
    pub baseline_spinning_reserve_gens: u32,
    /// Spinning-reserve generator count achieved with BESS online (`Kibali`: `4`, `E669`).
    pub with_bess_spinning_reserve_gens: u32,
    pub supply_tiers: Vec<PowerSupplyTier>,
}

/// Dispatched active energy and cost for one merit-order tier.
#[derive(Debug, Clone, PartialEq)]
pub struct DispatchedTierRow {
    pub tier_id: String,
    pub kind: PowerTierKind,
    pub dispatched_mw: f64,
    pub energy_mwh: f64,
    pub cost_usd: f64,
    pub co2_tonnes: f64,
}

/// Evaluated `EnergyEnvelope` merit-order dispatch, reactive-power curtailment, and marginal
/// energy dual (`BD-320`, §16.8, `INV-002`, `INV-005`).
#[derive(Debug, Clone, PartialEq)]
pub struct EnergyEnvelopeReport {
    pub site_id: String,
    pub period_label: String,
    pub active_demand_mw: f64,
    pub net_reactive_mvar: f64,
    pub max_active_mw_under_mva_limit: f64,
    pub dispatched_active_mw: f64,
    pub curtailed_active_mw: f64,
    pub reactive_induced_curtailment_mw: f64,
    pub apparent_power_mva: f64,
    pub effective_power_factor: f64,
    pub renewable_energy_share: f64,
    pub marginal_tier_id: Option<String>,
    pub marginal_cost_usd_per_mwh: Option<f64>,
    pub total_cost_usd: f64,
    pub total_co2_tonnes: f64,
    pub spinning_reserve_gens_saved: u32,
    pub tiers: Vec<DispatchedTierRow>,
    pub execution_authorized: bool,
    pub digest_hex: String,
}

/// Solve period-level merit-order active/reactive power dispatch (`BD-320`, `E668–E669`).
/// Enforces active-power conservation `dispatched_active_mw + curtailed_active_mw == active_demand_mw`
/// and apparent-power stability `sqrt(P^2 + Q_net^2) <= S_max` (`INV-005`).
pub fn evaluate_energy_envelope(
    input: &EnergyEnvelopeInput,
) -> Result<EnergyEnvelopeReport, Refusal> {
    if input.site_id.trim().is_empty() || input.period_label.trim().is_empty() {
        return Err(domain_err(
            "energy: site_id and period_label must be non-empty",
        ));
    }
    if !input.period_hours.is_finite() || input.period_hours <= 0.0 {
        return Err(domain_err("energy: period_hours must be finite and > 0"));
    }
    if !input.active_demand_mw.is_finite() || input.active_demand_mw <= 0.0 {
        return Err(domain_err(
            "energy: active_demand_mw must be finite and > 0",
        ));
    }
    if !input.reactive_demand_mvar.is_finite() || input.reactive_demand_mvar < 0.0 {
        return Err(domain_err("energy: reactive_demand_mvar must be >= 0"));
    }
    if !input.statcom_compensation_mvar.is_finite() || input.statcom_compensation_mvar < 0.0 {
        return Err(domain_err("energy: statcom_compensation_mvar must be >= 0"));
    }
    if !input.apparent_power_ceiling_mva.is_finite() || input.apparent_power_ceiling_mva <= 0.0 {
        return Err(domain_err(
            "energy: apparent_power_ceiling_mva must be finite and > 0",
        ));
    }
    if input.supply_tiers.is_empty() {
        return Err(domain_err("energy: at least one supply tier required"));
    }

    let mut sorted = input.supply_tiers.clone();
    for t in &sorted {
        if t.tier_id.trim().is_empty()
            || !t.available_mw.is_finite()
            || t.available_mw < 0.0
            || !t.marginal_cost_usd_per_mwh.is_finite()
            || t.marginal_cost_usd_per_mwh < 0.0
            || !t.co2_kg_per_mwh.is_finite()
            || t.co2_kg_per_mwh < 0.0
        {
            return Err(domain_err(format!("energy: invalid tier '{}'", t.tier_id)));
        }
    }
    sorted.sort_by(|a, b| {
        a.marginal_cost_usd_per_mwh
            .total_cmp(&b.marginal_cost_usd_per_mwh)
            .then_with(|| a.tier_id.cmp(&b.tier_id))
    });

    // Net uncompensated reactive power constrains deliverable active MW under apparent-power ceiling:
    // P_max = sqrt(max(0, S_max^2 - Q_net^2)).
    let net_reactive_mvar = (input.reactive_demand_mvar - input.statcom_compensation_mvar).max(0.0);
    let s2 = input.apparent_power_ceiling_mva * input.apparent_power_ceiling_mva;
    let q2 = net_reactive_mvar * net_reactive_mvar;
    let max_active_mw_under_mva_limit = if s2 > q2 { sqrt(s2 - q2) } else { 0.0 };

    let total_supply_mw: f64 = sorted.iter().map(|t| t.available_mw).sum();
    let target_active_mw = input.active_demand_mw.min(max_active_mw_under_mva_limit);
    let reactive_induced_curtailment_mw = (input.active_demand_mw.min(total_supply_mw)
        - target_active_mw.min(total_supply_mw))
    .max(0.0);

    let mut remaining_mw = target_active_mw;
    let mut tiers = Vec::with_capacity(sorted.len());
    let mut dispatched_active_mw = 0.0_f64;
    let mut renewable_mw = 0.0_f64;
    let mut total_cost_usd = 0.0_f64;
    let mut total_co2_tonnes = 0.0_f64;
    let mut marginal_tier_id = None;
    let mut marginal_cost_usd_per_mwh = None;

    for t in &sorted {
        let take = remaining_mw.min(t.available_mw).max(0.0);
        remaining_mw = (remaining_mw - take).max(0.0);
        let energy_mwh = take * input.period_hours;
        let cost_usd = energy_mwh * t.marginal_cost_usd_per_mwh;
        let co2_tonnes = (energy_mwh * t.co2_kg_per_mwh) / 1_000.0;
        dispatched_active_mw += take;
        if t.kind.is_renewable() {
            renewable_mw += take;
        }
        total_cost_usd += cost_usd;
        total_co2_tonnes += co2_tonnes;
        if take > 0.0 {
            marginal_tier_id = Some(t.tier_id.clone());
            marginal_cost_usd_per_mwh = Some(t.marginal_cost_usd_per_mwh);
        }
        tiers.push(DispatchedTierRow {
            tier_id: t.tier_id.clone(),
            kind: t.kind,
            dispatched_mw: take,
            energy_mwh,
            cost_usd,
            co2_tonnes,
        });
    }

    let curtailed_active_mw = (input.active_demand_mw - dispatched_active_mw).max(0.0);
    let apparent_power_mva =
        sqrt(dispatched_active_mw * dispatched_active_mw + net_reactive_mvar * net_reactive_mvar);
    let effective_power_factor = if apparent_power_mva > 0.0 {
        dispatched_active_mw / apparent_power_mva
    } else {
        0.0
    };
    let renewable_energy_share = if dispatched_active_mw > 0.0 {
        renewable_mw / dispatched_active_mw
    } else {
        0.0
    };
    let spinning_reserve_gens_saved = input
        .baseline_spinning_reserve_gens
        .saturating_sub(input.with_bess_spinning_reserve_gens);

    let mut enc = Encoder::new_frame(*b"ENRG", 1);
    enc.put_str(&input.site_id);
    enc.put_str(&input.period_label);
    enc.put_u64(dispatched_active_mw.to_bits());
    enc.put_u64(curtailed_active_mw.to_bits());
    enc.put_u64(total_cost_usd.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(EnergyEnvelopeReport {
        site_id: input.site_id.clone(),
        period_label: input.period_label.clone(),
        active_demand_mw: input.active_demand_mw,
        net_reactive_mvar,
        max_active_mw_under_mva_limit,
        dispatched_active_mw,
        curtailed_active_mw,
        reactive_induced_curtailment_mw,
        apparent_power_mva,
        effective_power_factor,
        renewable_energy_share,
        marginal_tier_id,
        marginal_cost_usd_per_mwh,
        total_cost_usd,
        total_co2_tonnes,
        spinning_reserve_gens_saved,
        tiers,
        execution_authorized: false,
        digest_hex,
    })
}
