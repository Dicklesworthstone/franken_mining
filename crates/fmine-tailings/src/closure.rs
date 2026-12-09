//! Determinism: BitwisePortable
//! Three-measurand closure comparison (`RegulatorBond`, `IfrsProvisionIas37`,
//! `StochasticClosureEstimate`; Carlin `E188`, Pueblo Viejo `E271`), hazardous-inventory
//! completeness check (`G-FREE-11`, Veladero flasked Hg `E285`), and tailings capacity runway
//! (`BD-304`, plan §18.6).

use std::collections::BTreeSet;

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Neutral, Qty, Volume};

use crate::{DryDensity, MassRateMtPerYr, UsdMillions, VolumeRateMm3PerYr, Years};

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_nonneg_finite(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "closure: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

/// The three distinct closure measurands that are NEVER merged or averaged (§18.6, `E188`, `E271`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ClosureMeasurandKind {
    /// Statutory financial assurance / surety bond posted with the regulator.
    RegulatorBond,
    /// IAS 37 / IFRIC 1 accounting provision for current physical disturbance (undiscounted & discounted).
    IfrsProvisionIas37,
    /// Full LOM + perpetual post-closure water-treatment stochastic estimate.
    StochasticClosureEstimate,
}

/// One typed closure measurand figure in USD millions with explicit citation and ownership basis.
#[derive(Debug, Clone, PartialEq)]
pub struct ClosureMeasurandAmount {
    pub kind: ClosureMeasurandKind,
    pub undiscounted_usd_m: Qty<UsdMillions>,
    pub discounted_usd_m: Option<Qty<UsdMillions>>,
    pub ownership_basis: String,
    pub source_citation: String,
}

/// Kind of physical inventory node requiring an explicit closure/ARO activity line (`G-FREE-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HazardousInventoryKind {
    HazardousByproduct,
    EngineeredStructure,
}

/// Physical inventory node on site (e.g. Veladero stored flasked mercury, `E285`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosureInventoryItem {
    pub item_id: String,
    pub kind: HazardousInventoryKind,
    pub description: String,
    pub source_citation: String,
}

/// Registered ARO / closure activity line covering one inventory item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AroActivityLine {
    pub line_id: String,
    pub covered_item_id: String,
    pub activity: String,
}

/// Input bundle for a site's three-measurand closure and `G-FREE-11` completeness audit (`BD-304`).
#[derive(Debug, Clone, PartialEq)]
pub struct ClosureAuditInput {
    pub site_id: String,
    pub regulator_bond: Option<ClosureMeasurandAmount>,
    pub ifrs_provision: Option<ClosureMeasurandAmount>,
    pub stochastic_lom_estimate: Option<ClosureMeasurandAmount>,
    pub inventory_items: Vec<ClosureInventoryItem>,
    pub aro_lines: Vec<AroActivityLine>,
}

/// Side-by-side three-measurand closure report with explicit bond-to-operator ratio and
/// completeness receipt (`BD-304`, `E188`, `E271`, `E285`).
#[derive(Debug, Clone, PartialEq)]
pub struct ClosureAuditReport {
    pub site_id: String,
    pub regulator_bond: Option<ClosureMeasurandAmount>,
    pub ifrs_provision: Option<ClosureMeasurandAmount>,
    pub stochastic_lom_estimate: Option<ClosureMeasurandAmount>,
    /// `regulator_bond / stochastic_lom_estimate` when both are positive (e.g. Carlin `~2.7x`, `E188`).
    pub bond_to_operator_ratio: Option<Qty<Neutral>>,
    /// `regulator_bond / ifrs_provision_undiscounted` when both are positive.
    pub bond_to_ifrs_undiscounted_ratio: Option<Qty<Neutral>>,
    pub mapped_inventory_count: usize,
    pub regulatory_compliance_claim: bool,
    pub geotechnical_signoff: bool,
    pub digest_hex: String,
}

fn validate_measurand(
    m: &ClosureMeasurandAmount,
    expected: ClosureMeasurandKind,
) -> Result<(), Refusal> {
    if m.kind != expected {
        return Err(domain_err(format!(
            "closure measurand kind mismatch: expected {expected:?}, got {:?}",
            m.kind
        )));
    }
    check_nonneg_finite(m.undiscounted_usd_m.value(), "undiscounted_usd_m")?;
    if let Some(d) = m.discounted_usd_m {
        check_nonneg_finite(d.value(), "discounted_usd_m")?;
    }
    if m.ownership_basis.trim().is_empty() || m.source_citation.trim().is_empty() {
        return Err(domain_err(
            "closure measurand requires non-empty ownership_basis and source_citation",
        ));
    }
    Ok(())
}

/// Audit a site's closure measurands side by side and enforce `G-FREE-11`
/// (`UnmappedClosureInventory`, refusing with `FMINE-REF-201` if any `HazardousByproduct` or
/// `EngineeredStructure` has no mapped ARO activity line).
pub fn evaluate_closure_audit(input: &ClosureAuditInput) -> Result<ClosureAuditReport, Refusal> {
    if input.site_id.trim().is_empty() {
        return Err(domain_err("closure: site_id must be non-empty"));
    }
    if let Some(b) = &input.regulator_bond {
        validate_measurand(b, ClosureMeasurandKind::RegulatorBond)?;
    }
    if let Some(p) = &input.ifrs_provision {
        validate_measurand(p, ClosureMeasurandKind::IfrsProvisionIas37)?;
    }
    if let Some(s) = &input.stochastic_lom_estimate {
        validate_measurand(s, ClosureMeasurandKind::StochasticClosureEstimate)?;
    }

    let covered: BTreeSet<&str> = input
        .aro_lines
        .iter()
        .map(|l| l.covered_item_id.as_str())
        .collect();
    let mut unmapped: Vec<&ClosureInventoryItem> = input
        .inventory_items
        .iter()
        .filter(|it| !covered.contains(it.item_id.as_str()))
        .collect();
    unmapped.sort_by(|a, b| a.item_id.cmp(&b.item_id));
    if !unmapped.is_empty() {
        let names: Vec<String> = unmapped
            .iter()
            .map(|it| {
                format!(
                    "{} ({}, {})",
                    it.item_id, it.description, it.source_citation
                )
            })
            .collect();
        return Err(Refusal::new(
            RefusalCode::NoClaimInDomain201,
            format!(
                "G-FREE-11 UnmappedClosureInventory: site '{}' has {} unmapped inventory item(s): [{}]",
                input.site_id,
                unmapped.len(),
                names.join("; ")
            ),
        ));
    }

    let bond_to_operator_ratio = match (&input.regulator_bond, &input.stochastic_lom_estimate) {
        (Some(b), Some(s)) if s.undiscounted_usd_m.value() > 0.0 => {
            Some(b.undiscounted_usd_m.value() / s.undiscounted_usd_m.value())
        }
        _ => None,
    };
    let bond_to_ifrs_undiscounted_ratio = match (&input.regulator_bond, &input.ifrs_provision) {
        (Some(b), Some(p)) if p.undiscounted_usd_m.value() > 0.0 => {
            Some(b.undiscounted_usd_m.value() / p.undiscounted_usd_m.value())
        }
        _ => None,
    };

    let mut enc = Encoder::new_frame(*b"CLOS", 1);
    enc.put_str(&input.site_id);
    enc.put_u64(input.inventory_items.len() as u64);
    if let Some(r) = bond_to_operator_ratio {
        enc.put_u8(1);
        enc.put_u64(r.to_bits());
    } else {
        enc.put_u8(0);
    }
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(ClosureAuditReport {
        site_id: input.site_id.clone(),
        regulator_bond: input.regulator_bond.clone(),
        ifrs_provision: input.ifrs_provision.clone(),
        stochastic_lom_estimate: input.stochastic_lom_estimate.clone(),
        bond_to_operator_ratio: bond_to_operator_ratio.map(Qty::new),
        bond_to_ifrs_undiscounted_ratio: bond_to_ifrs_undiscounted_ratio.map(Qty::new),
        mapped_inventory_count: input.inventory_items.len(),
        regulatory_compliance_claim: false,
        geotechnical_signoff: false,
        digest_hex,
    })
}

/// Input for tailings storage facility volumetric capacity runway (`BD-304`).
#[derive(Debug, Clone, PartialEq)]
pub struct TailingsRunwayInput {
    pub facility_id: String,
    pub as_of_year: u16,
    /// Total permitted tailings storage capacity in million m³ (> 0).
    pub permitted_capacity_mm3: Qty<Volume>,
    /// Cumulative deposited tailings volume to date in million m³ (>= 0).
    pub deposited_to_date_mm3: Qty<Volume>,
    /// Dry tailings tonnage rate in Mt/yr (> 0).
    pub annual_dry_tonnes_mt: Qty<MassRateMtPerYr>,
    /// Settled in-situ tailings dry density in t/m³ (> 0, e.g. `1.35..1.55`).
    pub settled_dry_density_t_m3: Qty<DryDensity>,
    /// Required freeboard + storm pond reserve volume in million m³ (>= 0).
    pub reserved_water_and_freeboard_mm3: Qty<Volume>,
}

/// Volumetric tailings capacity runway output (`BD-304`).
#[derive(Debug, Clone, PartialEq)]
pub struct TailingsRunwayReport {
    pub facility_id: String,
    pub remaining_tailings_volume_mm3: Qty<Volume>,
    pub annual_tailings_volume_mm3: Qty<VolumeRateMm3PerYr>,
    pub runway_years: Qty<Years>,
    pub exhaustion_year_estimate: Qty<Years>,
    pub capacity_exhausted: bool,
    pub geotechnical_signoff: bool,
    pub digest_hex: String,
}

/// Compute remaining permitted tailings capacity runway (`BD-304`).
pub fn evaluate_tailings_runway(
    input: &TailingsRunwayInput,
) -> Result<TailingsRunwayReport, Refusal> {
    if input.facility_id.trim().is_empty() {
        return Err(domain_err("runway: facility_id must be non-empty"));
    }
    let permitted_capacity_mm3 = input.permitted_capacity_mm3.value();
    let deposited_to_date_mm3 = input.deposited_to_date_mm3.value();
    let annual_dry_tonnes_mt = input.annual_dry_tonnes_mt.value();
    let settled_dry_density_t_m3 = input.settled_dry_density_t_m3.value();
    let reserved_water_and_freeboard_mm3 = input.reserved_water_and_freeboard_mm3.value();

    if !permitted_capacity_mm3.is_finite() || permitted_capacity_mm3 <= 0.0 {
        return Err(domain_err("runway: permitted_capacity_mm3 must be > 0"));
    }
    check_nonneg_finite(deposited_to_date_mm3, "deposited_to_date_mm3")?;
    if !annual_dry_tonnes_mt.is_finite() || annual_dry_tonnes_mt <= 0.0 {
        return Err(domain_err("runway: annual_dry_tonnes_mt must be > 0"));
    }
    if !settled_dry_density_t_m3.is_finite() || settled_dry_density_t_m3 <= 0.0 {
        return Err(domain_err("runway: settled_dry_density_t_m3 must be > 0"));
    }
    check_nonneg_finite(
        reserved_water_and_freeboard_mm3,
        "reserved_water_and_freeboard_mm3",
    )?;
    if reserved_water_and_freeboard_mm3 > permitted_capacity_mm3 {
        return Err(domain_err(
            "runway: reserved_water_and_freeboard_mm3 cannot exceed permitted_capacity_mm3",
        ));
    }

    let usable = permitted_capacity_mm3 - reserved_water_and_freeboard_mm3;
    let remaining_tailings_volume_mm3 = usable - deposited_to_date_mm3;
    let annual_tailings_volume_mm3 = annual_dry_tonnes_mt / settled_dry_density_t_m3;
    let capacity_exhausted = remaining_tailings_volume_mm3 <= 0.0;
    let runway_years = if capacity_exhausted {
        0.0
    } else {
        remaining_tailings_volume_mm3 / annual_tailings_volume_mm3
    };
    let exhaustion_year_estimate = f64::from(input.as_of_year) + runway_years;

    let mut enc = Encoder::new_frame(*b"TRWY", 1);
    enc.put_str(&input.facility_id);
    enc.put_u64(remaining_tailings_volume_mm3.to_bits());
    enc.put_u64(runway_years.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(TailingsRunwayReport {
        facility_id: input.facility_id.clone(),
        remaining_tailings_volume_mm3: Qty::new(remaining_tailings_volume_mm3),
        annual_tailings_volume_mm3: Qty::new(annual_tailings_volume_mm3),
        runway_years: Qty::new(runway_years),
        exhaustion_year_estimate: Qty::new(exhaustion_year_estimate),
        capacity_exhausted,
        geotechnical_signoff: false,
        digest_hex,
    })
}
