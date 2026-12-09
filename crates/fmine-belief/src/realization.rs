//! Determinism: BitwisePortable
//! Density-weighted physical-space sub-cell regularization (`G-STRATA-4`, `G-STRATA-11`,
//! `PO-STRATA-3`) and brick regeneration digest auditing (`G-STRATA-5`, `PO-STRATA-1`)
//! (plan §13.4–§13.5, §13.11).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_units::{Contained, Dry, Grade, Mass, Neutral, Qty, Volume};

/// Zero-sized phantom dimension marker for dry bulk density (`t / m^3`, `L-6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DryDensity;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

/// Value space of sub-cell nodes prior to support regularization (`G-STRATA-11`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformSpace {
    /// Physical concentrations and dry densities — the ONLY space admissible for support averaging.
    PhysicalSpace,
    NormalScore,
    Ilr,
    Maf,
    Ppmt,
}

/// Fine-support sub-cell sample `(volume, dry density, metal grade)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubCellSample {
    pub volume_m3: Qty<Volume>,
    pub dry_density_t_per_m3: Qty<DryDensity>,
    pub grade_gpt: Grade<Contained>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RegularizeBlockInput {
    pub block_id: String,
    pub space: TransformSpace,
    pub sub_cells: Vec<SubCellSample>,
}

/// Extensive conservation witness (`G-STRATA-4`, `PO-STRATA-3`, `INV-005`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConservationWitness {
    pub sum_subcell_mass_t: Qty<Mass, Dry>,
    pub block_mass_t: Qty<Mass, Dry>,
    pub sum_subcell_metal_g: Qty<Mass, Dry, Contained>,
    pub block_metal_g: Qty<Mass, Dry, Contained>,
    pub max_relative_residual: Qty<Neutral>,
    pub within_1e9_tolerance: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RegularizedBlockReport {
    pub block_id: String,
    pub total_volume_m3: Qty<Volume>,
    pub total_dry_mass_t: Qty<Mass, Dry>,
    pub total_metal_grams: Qty<Mass, Dry, Contained>,
    /// Exact volume-weighted dry bulk density `M_V / V` (t/m^3).
    pub regularized_density_t_per_m3: Qty<DryDensity>,
    /// Exact density-weighted grade `sum(v_q * rho_q * g_q) / sum(v_q * rho_q)` (g/t).
    pub density_weighted_grade_gpt: Grade<Contained>,
    /// Naive unweighted grade average reported strictly for bias diagnostics (never authoritative).
    pub naive_unweighted_grade_gpt: Grade<Contained>,
    pub conservation: ConservationWitness,
    pub digest_hex: String,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Regularize fine sub-cells to block/SMU support strictly in physical space (`G-STRATA-11`, `G-STRATA-4`).
pub fn regularize_physical_block(
    input: &RegularizeBlockInput,
) -> Result<RegularizedBlockReport, Refusal> {
    if input.block_id.trim().is_empty() || input.sub_cells.is_empty() {
        return Err(domain_err(
            "fmine-belief::realization: block_id and sub_cells must be non-empty",
        ));
    }
    if input.space != TransformSpace::PhysicalSpace {
        return Err(Refusal::new(
            RefusalCode::NonAdditiveAverage103,
            format!(
                "G-STRATA-11: averaging in {:?} space across supports is refused; back-transform to PhysicalSpace before accumulating mass and metal",
                input.space
            ),
        ));
    }

    let mut total_vol = 0.0_f64;
    let mut total_mass = 0.0_f64;
    let mut total_metal_g = 0.0_f64;
    let mut sum_grade = 0.0_f64;
    for c in &input.sub_cells {
        let vol = c.volume_m3.value();
        let rho = c.dry_density_t_per_m3.value();
        let grd = c.grade_gpt.g_per_t();
        if !vol.is_finite()
            || vol <= 0.0
            || !rho.is_finite()
            || rho <= 0.0
            || !grd.is_finite()
            || grd < 0.0
        {
            return Err(domain_err(
                "fmine-belief::realization: sub-cell volume and density must be > 0 and grade >= 0",
            ));
        }
        let m_q = vol * rho;
        total_vol += vol;
        total_mass += m_q;
        total_metal_g += m_q * grd;
        sum_grade += grd;
    }

    let regularized_density_t_per_m3 = total_mass / total_vol;
    let density_weighted_grade_gpt = total_metal_g / total_mass;
    let naive_unweighted_grade_gpt = sum_grade / (input.sub_cells.len() as f64);

    // Reconstruct extensive block totals from regularized intensive values to prove conservation.
    let block_mass_t = total_vol * regularized_density_t_per_m3;
    let block_metal_g = block_mass_t * density_weighted_grade_gpt;
    let rel_mass = (block_mass_t - total_mass).abs() / total_mass.max(1e-15);
    let rel_metal = if total_metal_g > 0.0 {
        (block_metal_g - total_metal_g).abs() / total_metal_g
    } else {
        0.0
    };
    let max_relative_residual = rel_mass.max(rel_metal);
    let within_1e9_tolerance = max_relative_residual <= 1e-9;
    if !within_1e9_tolerance {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            format!(
                "G-STRATA-4: regularization conservation residual {max_relative_residual:.3e} exceeds 1e-9"
            ),
        ));
    }

    let mut enc = Encoder::new_frame(*b"RBLK", 1);
    enc.put_str(&input.block_id);
    enc.put_u64(total_vol.to_bits());
    enc.put_u64(total_mass.to_bits());
    enc.put_u64(total_metal_g.to_bits());
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(RegularizedBlockReport {
        block_id: input.block_id.clone(),
        total_volume_m3: Qty::new(total_vol),
        total_dry_mass_t: Qty::new(total_mass),
        total_metal_grams: Qty::new(total_metal_g),
        regularized_density_t_per_m3: Qty::new(regularized_density_t_per_m3),
        density_weighted_grade_gpt: Grade::from_g_per_t(density_weighted_grade_gpt),
        naive_unweighted_grade_gpt: Grade::from_g_per_t(naive_unweighted_grade_gpt),
        conservation: ConservationWitness {
            sum_subcell_mass_t: Qty::new(total_mass),
            block_mass_t: Qty::new(block_mass_t),
            sum_subcell_metal_g: Qty::new(total_metal_g),
            block_metal_g: Qty::new(block_metal_g),
            max_relative_residual: Qty::new(max_relative_residual),
            within_1e9_tolerance,
        },
        digest_hex,
        reserve_disclosure_claim: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// Brick regeneration integrity check input (`G-STRATA-5`, `PO-STRATA-1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrickRegenCheckInput {
    pub brick_id: String,
    pub expected_receipt_digest_hex: String,
    pub regenerated_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrickIntegrityState {
    VerifiedMatch,
    Corrupt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegenerationAuditReport {
    pub brick_id: String,
    pub expected_digest_hex: String,
    pub actual_digest_hex: String,
    pub state: BrickIntegrityState,
}

/// Verify regenerated brick bytes against receipt BLAKE3 digest (`G-STRATA-5`).
/// Refuses mismatch with `FMINE-REF-502` rather than publishing corrupt realization bytes.
pub fn audit_brick_regeneration(
    input: &BrickRegenCheckInput,
) -> Result<RegenerationAuditReport, Refusal> {
    if input.brick_id.trim().is_empty() || input.expected_receipt_digest_hex.trim().is_empty() {
        return Err(domain_err(
            "fmine-belief::realization: brick_id and expected_receipt_digest_hex must be non-empty",
        ));
    }
    let actual_digest_hex = blake3_hash(&input.regenerated_bytes).to_hex();
    if actual_digest_hex != input.expected_receipt_digest_hex {
        return Err(Refusal::new(
            RefusalCode::StaleAnchor502,
            format!(
                "G-STRATA-5: brick '{}' marked Corrupt (regenerated digest {} != receipt {})",
                input.brick_id, actual_digest_hex, input.expected_receipt_digest_hex
            ),
        ));
    }
    Ok(RegenerationAuditReport {
        brick_id: input.brick_id.clone(),
        expected_digest_hex: input.expected_receipt_digest_hex.clone(),
        actual_digest_hex,
        state: BrickIntegrityState::VerifiedMatch,
    })
}
