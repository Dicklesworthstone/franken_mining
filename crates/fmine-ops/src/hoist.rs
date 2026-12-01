//! Determinism: BitwisePortable
//! Shaft hoisting capacity factor decomposition & upgrade dependencies (`E231–E232`), and
//! ventilation `adopted_standard` separate from jurisdiction (`E237–E238`) (`BD-307`, plan §16.4, §16.6).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};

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
    pub skip_payload_tonnes: f64,
    pub skip_cycle_time_seconds: f64,
    pub availability_fraction: f64,
    pub utilisation_fraction: f64,
    pub fill_factor: f64,
    pub calendar_hours_per_year: f64,
    /// Optional stated annual capacity (Mtpa) to back-calculate any unstated effective factor (`E231`).
    pub stated_annual_capacity_mtpa: Option<f64>,
    /// Scheduled underground ore demand (Mtpa) checked for hoist upgrade dependency (`E232`).
    pub scheduled_annual_demand_mtpa: f64,
    /// Optional registered hoist upgrade project ID when demand exceeds current capacity.
    pub registered_upgrade_project_id: Option<String>,
}

/// Evaluated shaft hoisting capacity, implied unstated factor, and upgrade dependency (`BD-307`).
#[derive(Debug, Clone, PartialEq)]
pub struct ShaftHoistCapacityReport {
    pub site_id: String,
    pub shaft_id: String,
    pub skips_per_hour_nameplate: f64,
    pub nameplate_annual_mtpa: f64,
    pub effective_annual_mtpa: f64,
    /// `stated_annual_capacity_mtpa / effective_annual_mtpa` (Kibali: `3.2 / 3.968 ≈ 0.806`, `E231`).
    pub implied_additional_factor: Option<f64>,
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
    check_pos_finite(input.skip_payload_tonnes, "skip_payload_tonnes")?;
    check_pos_finite(input.skip_cycle_time_seconds, "skip_cycle_time_seconds")?;
    check_unit_interval(input.availability_fraction, "availability_fraction")?;
    check_unit_interval(input.utilisation_fraction, "utilisation_fraction")?;
    check_unit_interval(input.fill_factor, "fill_factor")?;
    check_pos_finite(input.calendar_hours_per_year, "calendar_hours_per_year")?;
    if !input.scheduled_annual_demand_mtpa.is_finite() || input.scheduled_annual_demand_mtpa < 0.0 {
        return Err(domain_err(
            "hoist: scheduled_annual_demand_mtpa must be >= 0",
        ));
    }
    if let Some(st) = input.stated_annual_capacity_mtpa {
        check_pos_finite(st, "stated_annual_capacity_mtpa")?;
    }

    let skips_per_hour_nameplate = 3_600.0 / input.skip_cycle_time_seconds;
    let nameplate_annual_mtpa =
        (skips_per_hour_nameplate * input.skip_payload_tonnes * input.calendar_hours_per_year)
            / 1_000_000.0;
    let effective_annual_mtpa = nameplate_annual_mtpa
        * input.availability_fraction
        * input.utilisation_fraction
        * input.fill_factor;
    let implied_additional_factor = input
        .stated_annual_capacity_mtpa
        .map(|s| s / effective_annual_mtpa);
    let governing_capacity = input
        .stated_annual_capacity_mtpa
        .unwrap_or(effective_annual_mtpa);
    let requires_hoist_upgrade_dependency = input.scheduled_annual_demand_mtpa > governing_capacity;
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
        skips_per_hour_nameplate,
        nameplate_annual_mtpa,
        effective_annual_mtpa,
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
    pub diesel_dilution_rate: f64,
    pub active_diesel_fleet_kw: f64,
    pub installed_primary_airflow_m3_per_s: f64,
}

/// Underground ventilation capacity evidence (`INV-002`: evidence only, never compliance claim).
#[derive(Debug, Clone, PartialEq)]
pub struct VentilationEvidenceReport {
    pub site_id: String,
    pub jurisdiction: String,
    pub adopted_standard: String,
    pub required_diesel_airflow_m3_per_s: f64,
    pub airflow_margin_m3_per_s: f64,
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
    check_pos_finite(input.diesel_dilution_rate, "diesel_dilution_rate")?;
    if !input.active_diesel_fleet_kw.is_finite() || input.active_diesel_fleet_kw < 0.0 {
        return Err(domain_err(
            "ventilation: active_diesel_fleet_kw must be >= 0",
        ));
    }
    if !input.installed_primary_airflow_m3_per_s.is_finite()
        || input.installed_primary_airflow_m3_per_s < 0.0
    {
        return Err(domain_err(
            "ventilation: installed_primary_airflow_m3_per_s must be >= 0",
        ));
    }

    let required_diesel_airflow_m3_per_s =
        input.diesel_dilution_rate * input.active_diesel_fleet_kw;
    let airflow_margin_m3_per_s =
        input.installed_primary_airflow_m3_per_s - required_diesel_airflow_m3_per_s;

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
        required_diesel_airflow_m3_per_s,
        airflow_margin_m3_per_s,
        meets_adopted_standard_airflow: airflow_margin_m3_per_s >= 0.0,
        regulatory_compliance_claim: false,
        execution_authorized: false,
        digest_hex,
    })
}
