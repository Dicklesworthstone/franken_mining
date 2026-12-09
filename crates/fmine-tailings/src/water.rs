//! Determinism: BitwisePortable
//! Environmental lab-certificate reconciliation, chemical-basis limit conversion (`NO3-N` -> `NO3`
//! `× 62.0049/14.0067` `E322–E324`), certificate-to-table completeness (`E325–E328`), groundwater
//! TARP data gate (`E330–E333`), and greenfield abstraction water-balance nodes (`E312–E318`)
//! (`BD-303`, plan §18.4, `INV-005`).

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Neutral, Qty};

use crate::{CubicMetresPerDay, MgPerLitre};

/// Exact IUPAC molar-mass conversion factor from Nitrate-as-N (`NO3-N`) to Nitrate (`NO3`):
/// `M(NO3) / M(N) = 62.0049 / 14.0067` (`E322–E324`, plan §18.4).
pub const NO3_N_TO_NO3_FACTOR: f64 = 62.0049 / 14.0067;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Chemical reporting basis for environmental water quality (`E322–E324`, §25.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaterChemBasis {
    NitrateAsN,
    NitrateAsNo3,
    TotalDissolvedSolids,
    SulfateAsSo4,
}

/// Averaging window of a sample or statutory limit (§18.4: never compare mismatched windows!).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AveragingWindow {
    GrabSample,
    TwoWeekComposite,
    MonthlyMean,
    AnnualMean,
}

/// Input for comparing a lab water-quality measurement against a chemical-basis typed limit.
#[derive(Debug, Clone, PartialEq)]
pub struct ChemicalLimitCheckInput {
    pub sample_id: String,
    pub sample_basis: WaterChemBasis,
    pub sample_value_mg_l: Qty<MgPerLitre>,
    pub sample_window: AveragingWindow,
    pub limit_basis: WaterChemBasis,
    pub limit_value_mg_l: Qty<MgPerLitre>,
    pub limit_window: AveragingWindow,
    /// Must be `true` to perform stoichiometric conversion (e.g. `NO3-N -> NO3`); if `false` on
    /// differing bases, refuses with `FMINE-REF-105` (`BasisMismatch105`).
    pub allow_explicit_stoichiometric_conversion: bool,
}

/// Result of comparing a lab sample against a chemical-basis typed limit (`E322–E324`).
#[derive(Debug, Clone, PartialEq)]
pub struct ChemicalLimitCheckReport {
    pub sample_id: String,
    pub converted_value_mg_l: Qty<MgPerLitre>,
    pub conversion_factor_applied: Qty<Neutral>,
    pub limit_value_mg_l: Qty<MgPerLitre>,
    pub exceeds_limit: bool,
    pub regulatory_compliance_claim: bool,
}

/// Compare a lab sample against a limit typed by both chemical basis and averaging time (`E322–E324`).
pub fn check_chemical_basis_limit(
    input: &ChemicalLimitCheckInput,
) -> Result<ChemicalLimitCheckReport, Refusal> {
    if input.sample_id.trim().is_empty() {
        return Err(domain_err("water chem: sample_id must be non-empty"));
    }
    let sample_value_mg_l = input.sample_value_mg_l.value();
    let limit_value_mg_l = input.limit_value_mg_l.value();
    if !sample_value_mg_l.is_finite() || sample_value_mg_l < 0.0 {
        return Err(domain_err(
            "water chem: sample_value_mg_l must be finite and >= 0",
        ));
    }
    if !limit_value_mg_l.is_finite() || limit_value_mg_l <= 0.0 {
        return Err(domain_err(
            "water chem: limit_value_mg_l must be finite and > 0",
        ));
    }
    if input.sample_window != input.limit_window {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            format!(
                "averaging-window mismatch on '{}': sample window {:?} != limit window {:?} (§18.4)",
                input.sample_id, input.sample_window, input.limit_window
            ),
        ));
    }

    let factor = if input.sample_basis == input.limit_basis {
        1.0
    } else if input.allow_explicit_stoichiometric_conversion {
        match (input.sample_basis, input.limit_basis) {
            (WaterChemBasis::NitrateAsN, WaterChemBasis::NitrateAsNo3) => NO3_N_TO_NO3_FACTOR,
            (WaterChemBasis::NitrateAsNo3, WaterChemBasis::NitrateAsN) => 1.0 / NO3_N_TO_NO3_FACTOR,
            _ => {
                return Err(Refusal::new(
                    RefusalCode::BasisMismatch105,
                    format!(
                        "incompatible chemical bases {:?} vs {:?} on '{}'",
                        input.sample_basis, input.limit_basis, input.sample_id
                    ),
                ));
            }
        }
    } else {
        return Err(Refusal::new(
            RefusalCode::BasisMismatch105,
            format!(
                "chemical-basis mismatch on '{}': sample {:?} vs limit {:?} (E322-E324); \
                 enable explicit stoichiometric conversion before comparing",
                input.sample_id, input.sample_basis, input.limit_basis
            ),
        ));
    };

    let converted_value_mg_l = sample_value_mg_l * factor;
    Ok(ChemicalLimitCheckReport {
        sample_id: input.sample_id.clone(),
        converted_value_mg_l: Qty::new(converted_value_mg_l),
        conversion_factor_applied: Qty::new(factor),
        limit_value_mg_l: input.limit_value_mg_l,
        exceeds_limit: converted_value_mg_l > limit_value_mg_l,
        regulatory_compliance_claim: false,
    })
}

/// One sample row from a signed original laboratory certificate (`E325–E328`).
#[derive(Debug, Clone, PartialEq)]
pub struct LabCertificateSample {
    pub certificate_sample_id: String,
    pub sample_day_ordinal: i32,
    pub value_mg_l: Qty<MgPerLitre>,
    pub qualifier: Option<String>,
}

/// One row printed in an ESIA/monitoring summary report table.
#[derive(Debug, Clone, PartialEq)]
pub struct ReportedTableRow {
    pub table_sample_id: String,
    pub reported_value_mg_l: Qty<MgPerLitre>,
}

/// Discrepancy kind filed when reconciling lab certificates against reported tables (`E325–E328`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertificateDiscrepancyKind {
    OmittedFromReportTable,
    OutsideCampaignWindow,
    ValueMismatch,
    MissingAlias,
}

/// One filed discrepancy register entry (`BD-303`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateDiscrepancy {
    pub sample_id: String,
    pub kind: CertificateDiscrepancyKind,
    pub detail: String,
}

/// Input for reconciling signed lab certificate samples against a reported summary table (`BD-303`).
#[derive(Debug, Clone, PartialEq)]
pub struct CertificateReconciliationInput {
    pub certificate_id: String,
    pub campaign_start_day: i32,
    pub campaign_end_day: i32,
    pub tolerance_mg_l: Qty<MgPerLitre>,
    pub certificate_samples: Vec<LabCertificateSample>,
    pub reported_rows: Vec<ReportedTableRow>,
    /// Optional explicit alias map `certificate_sample_id -> table_sample_id`.
    pub sample_aliases: BTreeMap<String, String>,
}

/// Reconciliation report listing every omitted, out-of-window, or contradicted sample (`E325–E328`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateReconciliationReport {
    pub certificate_id: String,
    pub matched_samples: usize,
    pub discrepancies: Vec<CertificateDiscrepancy>,
    pub digest_hex: String,
}

/// Reconcile every sample on a signed lab certificate against a reported summary table (`BD-303`).
pub fn reconcile_lab_certificate_to_table(
    input: &CertificateReconciliationInput,
) -> Result<CertificateReconciliationReport, Refusal> {
    if input.certificate_id.trim().is_empty() {
        return Err(domain_err("cert recon: certificate_id must be non-empty"));
    }
    if input.campaign_start_day > input.campaign_end_day {
        return Err(domain_err(
            "cert recon: campaign_start_day > campaign_end_day",
        ));
    }
    let tolerance_mg_l = input.tolerance_mg_l.value();
    if !tolerance_mg_l.is_finite() || tolerance_mg_l < 0.0 {
        return Err(domain_err(
            "cert recon: tolerance_mg_l must be finite and >= 0",
        ));
    }

    let mut table_map: BTreeMap<&str, f64> = BTreeMap::new();
    for r in &input.reported_rows {
        let rep = r.reported_value_mg_l.value();
        if !rep.is_finite() {
            return Err(domain_err("cert recon: reported_value_mg_l must be finite"));
        }
        table_map.insert(r.table_sample_id.as_str(), rep);
    }

    let mut discrepancies = Vec::new();
    let mut matched = 0usize;
    let mut seen_cert = BTreeSet::new();

    for s in &input.certificate_samples {
        let val = s.value_mg_l.value();
        if !val.is_finite() || !seen_cert.insert(s.certificate_sample_id.as_str()) {
            return Err(domain_err(
                "cert recon: duplicate or non-finite certificate sample",
            ));
        }
        if s.sample_day_ordinal < input.campaign_start_day
            || s.sample_day_ordinal > input.campaign_end_day
        {
            discrepancies.push(CertificateDiscrepancy {
                sample_id: s.certificate_sample_id.clone(),
                kind: CertificateDiscrepancyKind::OutsideCampaignWindow,
                detail: format!(
                    "sample day {} outside campaign window [{}..={}]",
                    s.sample_day_ordinal, input.campaign_start_day, input.campaign_end_day
                ),
            });
        }
        let lookup_key = input
            .sample_aliases
            .get(&s.certificate_sample_id)
            .map(String::as_str)
            .unwrap_or(s.certificate_sample_id.as_str());
        match table_map.get(lookup_key) {
            None => {
                discrepancies.push(CertificateDiscrepancy {
                    sample_id: s.certificate_sample_id.clone(),
                    kind: CertificateDiscrepancyKind::OmittedFromReportTable,
                    detail: format!(
                        "certificate sample '{}' absent from reported table (E325-E328)",
                        s.certificate_sample_id
                    ),
                });
            }
            Some(&rep_val) => {
                if (rep_val - val).abs() > tolerance_mg_l {
                    discrepancies.push(CertificateDiscrepancy {
                        sample_id: s.certificate_sample_id.clone(),
                        kind: CertificateDiscrepancyKind::ValueMismatch,
                        detail: format!(
                            "reported {:.4} mg/L != certificate {:.4} mg/L (tol {:.4})",
                            rep_val, val, tolerance_mg_l
                        ),
                    });
                } else {
                    matched += 1;
                }
            }
        }
    }

    let mut enc = Encoder::new_frame(*b"LCRT", 1);
    enc.put_str(&input.certificate_id);
    enc.put_u64(matched as u64);
    enc.put_u64(discrepancies.len() as u64);
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(CertificateReconciliationReport {
        certificate_id: input.certificate_id.clone(),
        matched_samples: matched,
        discrepancies,
        digest_hex,
    })
}

/// Groundwater abstraction TARP data-gate input (`E330–E333`) and greenfield water-balance
/// node (`E312–E318`: permit vs installed capacity vs demand, RO product + RO reject, `INV-005`).
#[derive(Debug, Clone, PartialEq)]
pub struct AbstractionWaterNodeInput {
    pub borefield_id: String,
    pub permit_limit_m3_per_day: Qty<CubicMetresPerDay>,
    pub installed_capacity_m3_per_day: Qty<CubicMetresPerDay>,
    pub raw_abstraction_m3_per_day: Qty<CubicMetresPerDay>,
    pub ro_product_m3_per_day: Qty<CubicMetresPerDay>,
    pub ro_reject_m3_per_day: Qty<CubicMetresPerDay>,
    pub balance_tolerance_m3_per_day: Qty<CubicMetresPerDay>,
    pub active_piezometer_streams: usize,
    pub community_well_baselines_recorded: usize,
}

/// Evaluated groundwater TARP data-gate & abstraction water-balance node (`BD-303`).
#[derive(Debug, Clone, PartialEq)]
pub struct AbstractionWaterNodeReport {
    pub borefield_id: String,
    pub ro_balance_residual_m3_per_day: Qty<CubicMetresPerDay>,
    pub exceeds_permit: bool,
    pub exceeds_installed_capacity: bool,
    /// `true` when piezometers AND community-well baselines exist (`E330–E333`); `false` forces
    /// groundwater TARP state `Indeterminate` with escalation!
    pub groundwater_tarp_data_gate_ready: bool,
    pub escalates_indeterminate_tarp: bool,
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

/// Evaluate greenfield abstraction water-balance conservation (`INV-005`, `E312–E318`) and the
/// groundwater TARP data gate (`E330–E333`).
pub fn evaluate_abstraction_water_node(
    input: &AbstractionWaterNodeInput,
) -> Result<AbstractionWaterNodeReport, Refusal> {
    if input.borefield_id.trim().is_empty() {
        return Err(domain_err("water node: borefield_id must be non-empty"));
    }
    let permit_limit = input.permit_limit_m3_per_day.value();
    let installed_capacity = input.installed_capacity_m3_per_day.value();
    let raw_abstraction = input.raw_abstraction_m3_per_day.value();
    let ro_product = input.ro_product_m3_per_day.value();
    let ro_reject = input.ro_reject_m3_per_day.value();
    let balance_tolerance = input.balance_tolerance_m3_per_day.value();

    for (v, name) in [
        (permit_limit, "permit_limit_m3_per_day"),
        (installed_capacity, "installed_capacity_m3_per_day"),
        (raw_abstraction, "raw_abstraction_m3_per_day"),
        (ro_product, "ro_product_m3_per_day"),
        (ro_reject, "ro_reject_m3_per_day"),
        (balance_tolerance, "balance_tolerance_m3_per_day"),
    ] {
        if !v.is_finite() || v < 0.0 {
            return Err(domain_err(format!(
                "water node: {name} must be finite and >= 0"
            )));
        }
    }

    // INV-005 conservation: raw_abstraction = ro_product + ro_reject within tolerance.
    let residual = raw_abstraction - (ro_product + ro_reject);
    if residual.abs() > balance_tolerance {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            format!(
                "INV-005 / G-FREE-4 water balance failed on '{}': raw {:.2} != RO product {:.2} + \
                 RO reject {:.2} (residual {:.3} > tol {:.3} m³/d)",
                input.borefield_id,
                raw_abstraction,
                ro_product,
                ro_reject,
                residual,
                balance_tolerance
            ),
        ));
    }

    let groundwater_tarp_data_gate_ready =
        input.active_piezometer_streams > 0 && input.community_well_baselines_recorded > 0;
    let exceeds_permit = raw_abstraction > permit_limit;
    let exceeds_installed_capacity = raw_abstraction > installed_capacity;

    let mut enc = Encoder::new_frame(*b"WABS", 1);
    enc.put_str(&input.borefield_id);
    enc.put_u64(raw_abstraction.to_bits());
    enc.put_u8(u8::from(groundwater_tarp_data_gate_ready));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(AbstractionWaterNodeReport {
        borefield_id: input.borefield_id.clone(),
        ro_balance_residual_m3_per_day: Qty::new(residual),
        exceeds_permit,
        exceeds_installed_capacity,
        groundwater_tarp_data_gate_ready,
        escalates_indeterminate_tarp: !groundwater_tarp_data_gate_ready,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}
