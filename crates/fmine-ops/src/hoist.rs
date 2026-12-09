//! Determinism: BitwisePortable
//! Shaft hoisting capacity factor decomposition & upgrade dependencies (`E231–E232`), and
//! ventilation `adopted_standard` separate from jurisdiction (`E237–E238`) (`BD-307`, plan §16.4, §16.6).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Dry, Mass, Neutral, Qty};

use crate::{
    AirflowM3PerSec, AirflowPerKw, Fraction, Hours, Kilowatts, MegatonnesPerYear, RatePerHour,
    Seconds,
};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos_finite(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "hoist: {field} ({v}) must be finite and > 0"
        )));
    }
    Ok(())
}

fn check_unit_interval(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || !(0.0..=1.0).contains(&v) || v == 0.0 {
        return Err(domain_err(format!(
            "hoist: {field} ({v}) must lie in (0, 1]"
        )));
    }
    Ok(())
}

/// Separate registered shaft hoisting factors (`BD-307`, `E231–E232`, plan §16.4):
/// `capacity_tph = (3600 / cycle_time_s) * skip_payload_t * availability * utilisation * fill_factor`.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaftHoistCapacityInput {
    pub site_id: String,
    pub shaft_id: String,
    pub skip_payload_tonnes: Qty<Mass, Dry>,
    pub skip_cycle_time_seconds: Qty<Seconds>,
    pub availability_fraction: Qty<Fraction>,
    pub utilisation_fraction: Qty<Fraction>,
    pub fill_factor: Qty<Fraction>,
    pub calendar_hours_per_year: Qty<Hours>,
    /// Optional stated annual capacity (Mtpa) to back-calculate any unstated effective factor (`E231`).
    pub stated_annual_capacity_mtpa: Option<Qty<MegatonnesPerYear>>,
    /// Scheduled underground ore demand (Mtpa) checked for hoist upgrade dependency (`E232`).
    pub scheduled_annual_demand_mtpa: Qty<MegatonnesPerYear>,
    /// Optional registered hoist upgrade project ID when demand exceeds current capacity.
    pub registered_upgrade_project_id: Option<String>,
}

/// Evaluated shaft hoisting capacity, implied unstated factor, and upgrade dependency (`BD-307`).
#[derive(Debug, Clone, PartialEq)]
pub struct ShaftHoistCapacityReport {
    pub site_id: String,
    pub shaft_id: String,
    pub skips_per_hour_nameplate: Qty<RatePerHour>,
    pub nameplate_annual_mtpa: Qty<MegatonnesPerYear>,
    pub effective_annual_mtpa: Qty<MegatonnesPerYear>,
    /// `stated_annual_capacity_mtpa / effective_annual_mtpa` (Kibali: `3.2 / 3.968 ≈ 0.806`, `E231`).
    pub implied_additional_factor: Option<Qty<Neutral>>,
    pub requires_hoist_upgrade_dependency: bool,
    pub upgrade_dependency_registered: bool,
    pub execution_authorized: bool,
    pub digest_hex: String,
}

/// Compute shaft hoist capacity from explicitly separated factors (`BD-307`, `E231–E232`).
pub fn evaluate_shaft_hoist_capacity(
    input: &ShaftHoistCapacityInput,
) -> Result<ShaftHoistCapacityReport, Refusal> {
    if input.site_id.trim().is_empty() || input.shaft_id.trim().is_empty() {
        return Err(domain_err("hoist: site_id and shaft_id must be non-empty"));
    }
    let skip_payload_tonnes = input.skip_payload_tonnes.value();
    let skip_cycle_time_seconds = input.skip_cycle_time_seconds.value();
    let availability_fraction = input.availability_fraction.value();
    let utilisation_fraction = input.utilisation_fraction.value();
    let fill_factor = input.fill_factor.value();
    let calendar_hours_per_year = input.calendar_hours_per_year.value();
    let scheduled_annual_demand_mtpa = input.scheduled_annual_demand_mtpa.value();
    let stated_annual_capacity_mtpa = input.stated_annual_capacity_mtpa.map(Qty::value);
    check_pos_finite(skip_payload_tonnes, "skip_payload_tonnes")?;
    check_pos_finite(skip_cycle_time_seconds, "skip_cycle_time_seconds")?;
    check_unit_interval(availability_fraction, "availability_fraction")?;
    check_unit_interval(utilisation_fraction, "utilisation_fraction")?;
    check_unit_interval(fill_factor, "fill_factor")?;
    check_pos_finite(calendar_hours_per_year, "calendar_hours_per_year")?;
    if !scheduled_annual_demand_mtpa.is_finite() || scheduled_annual_demand_mtpa < 0.0 {
        return Err(domain_err(
            "hoist: scheduled_annual_demand_mtpa must be >= 0",
        ));
    }
    if let Some(st) = stated_annual_capacity_mtpa {
        check_pos_finite(st, "stated_annual_capacity_mtpa")?;
    }

    let skips_per_hour_nameplate = 3_600.0 / skip_cycle_time_seconds;
    let nameplate_annual_mtpa =
        (skips_per_hour_nameplate * skip_payload_tonnes * calendar_hours_per_year) / 1_000_000.0;
    let effective_annual_mtpa =
        nameplate_annual_mtpa * availability_fraction * utilisation_fraction * fill_factor;
    let implied_additional_factor =
        stated_annual_capacity_mtpa.map(|s| Qty::new(s / effective_annual_mtpa));
    let governing_capacity = stated_annual_capacity_mtpa.unwrap_or(effective_annual_mtpa);
    let requires_hoist_upgrade_dependency = scheduled_annual_demand_mtpa > governing_capacity;
    let upgrade_dependency_registered = input
        .registered_upgrade_project_id
        .as_deref()
        .is_some_and(|id| !id.trim().is_empty());

    let mut enc = Encoder::new_frame(*b"HOIS", 1);
    enc.put_str(&input.site_id);
    enc.put_str(&input.shaft_id);
    enc.put_u64(effective_annual_mtpa.to_bits());
    enc.put_u8(u8::from(requires_hoist_upgrade_dependency));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(ShaftHoistCapacityReport {
        site_id: input.site_id.clone(),
        shaft_id: input.shaft_id.clone(),
        skips_per_hour_nameplate: Qty::new(skips_per_hour_nameplate),
        nameplate_annual_mtpa: Qty::new(nameplate_annual_mtpa),
        effective_annual_mtpa: Qty::new(effective_annual_mtpa),
        implied_additional_factor,
        requires_hoist_upgrade_dependency,
        upgrade_dependency_registered,
        execution_authorized: false,
        digest_hex,
    })
}

/// Underground ventilation policy carrying `adopted_standard` separately from `jurisdiction`
/// (e.g. Kibali in DRC adopting Western Australian regulations, `E237–E238`, `BD-307`).
#[derive(Debug, Clone, PartialEq)]
pub struct VentilationRequirementInput {
    pub site_id: String,
    pub jurisdiction: String,
    pub adopted_standard: String,
    /// Declared unit basis (must be `"m3_per_s_per_kw"`; empty refuses with `FMINE-REF-107`, `E238`).
    pub diesel_dilution_unit_basis: String,
    pub diesel_dilution_rate: Qty<AirflowPerKw>,
    pub active_diesel_fleet_kw: Qty<Kilowatts>,
    pub installed_primary_airflow_m3_per_s: Qty<AirflowM3PerSec>,
}

/// Underground ventilation capacity evidence (`INV-002`: evidence only, never compliance claim).
#[derive(Debug, Clone, PartialEq)]
pub struct VentilationEvidenceReport {
    pub site_id: String,
    pub jurisdiction: String,
    pub adopted_standard: String,
    pub required_diesel_airflow_m3_per_s: Qty<AirflowM3PerSec>,
    pub airflow_margin_m3_per_s: Qty<AirflowM3PerSec>,
    pub meets_adopted_standard_airflow: bool,
    pub regulatory_compliance_claim: bool,
    pub execution_authorized: bool,
    pub digest_hex: String,
}

/// Evaluate underground diesel-dilution airflow evidence under an explicitly declared
/// `adopted_standard` and unit basis (`BD-307`, `E237–E238`).
pub fn evaluate_ventilation_evidence(
    input: &VentilationRequirementInput,
) -> Result<VentilationEvidenceReport, Refusal> {
    if input.site_id.trim().is_empty()
        || input.jurisdiction.trim().is_empty()
        || input.adopted_standard.trim().is_empty()
    {
        return Err(domain_err(
            "ventilation: site_id, jurisdiction, and adopted_standard must be non-empty",
        ));
    }
    if input.diesel_dilution_unit_basis.trim() != "m3_per_s_per_kw" {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!(
                "ventilation (E238): diesel_dilution_unit_basis '{}' must explicitly declare \
                 'm3_per_s_per_kw'",
                input.diesel_dilution_unit_basis
            ),
        ));
    }
    let diesel_dilution_rate = input.diesel_dilution_rate.value();
    let active_diesel_fleet_kw = input.active_diesel_fleet_kw.value();
    let installed_primary_airflow_m3_per_s = input.installed_primary_airflow_m3_per_s.value();
    check_pos_finite(diesel_dilution_rate, "diesel_dilution_rate")?;
    if !active_diesel_fleet_kw.is_finite() || active_diesel_fleet_kw < 0.0 {
        return Err(domain_err(
            "ventilation: active_diesel_fleet_kw must be >= 0",
        ));
    }
    if !installed_primary_airflow_m3_per_s.is_finite() || installed_primary_airflow_m3_per_s < 0.0 {
        return Err(domain_err(
            "ventilation: installed_primary_airflow_m3_per_s must be >= 0",
        ));
    }

    let required_diesel_airflow_m3_per_s = diesel_dilution_rate * active_diesel_fleet_kw;
    let airflow_margin_m3_per_s =
        installed_primary_airflow_m3_per_s - required_diesel_airflow_m3_per_s;

    let mut enc = Encoder::new_frame(*b"VENT", 1);
    enc.put_str(&input.site_id);
    enc.put_str(&input.jurisdiction);
    enc.put_str(&input.adopted_standard);
    enc.put_u64(required_diesel_airflow_m3_per_s.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(VentilationEvidenceReport {
        site_id: input.site_id.clone(),
        jurisdiction: input.jurisdiction.clone(),
        adopted_standard: input.adopted_standard.clone(),
        required_diesel_airflow_m3_per_s: Qty::new(required_diesel_airflow_m3_per_s),
        airflow_margin_m3_per_s: Qty::new(airflow_margin_m3_per_s),
        meets_adopted_standard_airflow: airflow_margin_m3_per_s >= 0.0,
        regulatory_compliance_claim: false,
        execution_authorized: false,
        digest_hex,
    })
}
