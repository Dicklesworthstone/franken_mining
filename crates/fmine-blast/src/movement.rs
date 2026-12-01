//! Determinism: BitwisePortable
//! Blast-movement monitoring value (`GB-18`, plan §16.11) and BMM dig-polygon translation +
//! edge-mixing dilution separation (plan §16.3).

use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};

/// Exact statutory grams per troy ounce (`31.1034768` g/ozt).
pub const GRAMS_PER_TROY_OZ: f64 = 31.103_476_8;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn check_pos(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v <= 0.0 {
        return Err(domain_err(format!(
            "fmine-blast::movement: {field} ({v}) must be finite and strictly positive"
        )));
    }
    Ok(())
}

fn check_nonneg(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || v < 0.0 {
        return Err(domain_err(format!(
            "fmine-blast::movement: {field} ({v}) must be finite and non-negative"
        )));
    }
    Ok(())
}

fn check_unit(v: f64, field: &str) -> Result<(), Refusal> {
    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
        return Err(domain_err(format!(
            "fmine-blast::movement: {field} ({v}) must lie in [0, 1]"
        )));
    }
    Ok(())
}

/// Inputs for `GB-18` (plan §16.11): value of blast-movement monitoring on one ore blast.
#[derive(Debug, Clone, PartialEq)]
pub struct BlastMovementValueInput {
    pub blast_id: String,
    pub ore_width_m: f64,
    pub strike_length_m: f64,
    pub bench_height_m: f64,
    pub dry_density_t_per_m3: f64,
    pub horizontal_movement_m: f64,
    pub ore_grade_gpt: f64,
    pub waste_grade_gpt: f64,
    pub metallurgical_recovery: f64,
    pub metal_price_usd_per_oz: f64,
    pub processing_cost_usd_per_t: f64,
    /// Fraction of gross misallocation value recoverable by shifting dig lines (rest is mixing).
    pub shift_recoverable_fraction: f64,
    /// Cost of burying and reading blast-movement monitors (USD per blast).
    pub monitoring_cost_usd: f64,
}

/// Exact `GB-18` ore-loss, dilution, shift-recoverable value, and BMM net-VOI report.
#[derive(Debug, Clone, PartialEq)]
pub struct BlastMovementValueReport {
    pub blast_id: String,
    pub ore_zone_tonnes: f64,
    pub misallocated_tonnes_per_side: f64,
    pub movement_to_width_ratio: f64,
    pub lost_ore_contained_oz: f64,
    pub ore_loss_net_usd: f64,
    pub waste_dilution_net_usd: f64,
    pub total_unshifted_leak_usd: f64,
    pub shift_recoverable_value_usd: f64,
    pub irrecoverable_mixing_loss_usd: f64,
    pub net_bmm_value_usd: f64,
    pub bmm_roi_multiple: f64,
    pub digest_hex: String,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Evaluate `GB-18` ore loss, waste dilution, and shift-recoverable BMM value on one ore blast.
pub fn evaluate_gb18_blast_movement_value(
    input: &BlastMovementValueInput,
) -> Result<BlastMovementValueReport, Refusal> {
    if input.blast_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-blast::movement: blast_id must be non-empty",
        ));
    }
    check_pos(input.ore_width_m, "ore_width_m")?;
    check_pos(input.strike_length_m, "strike_length_m")?;
    check_pos(input.bench_height_m, "bench_height_m")?;
    check_pos(input.dry_density_t_per_m3, "dry_density_t_per_m3")?;
    check_nonneg(input.horizontal_movement_m, "horizontal_movement_m")?;
    if input.horizontal_movement_m > input.ore_width_m {
        return Err(domain_err(format!(
            "fmine-blast::movement: horizontal_movement_m ({}) exceeds ore_width_m ({})",
            input.horizontal_movement_m, input.ore_width_m
        )));
    }
    check_nonneg(input.ore_grade_gpt, "ore_grade_gpt")?;
    check_nonneg(input.waste_grade_gpt, "waste_grade_gpt")?;
    check_unit(input.metallurgical_recovery, "metallurgical_recovery")?;
    check_pos(input.metal_price_usd_per_oz, "metal_price_usd_per_oz")?;
    check_nonneg(input.processing_cost_usd_per_t, "processing_cost_usd_per_t")?;
    check_unit(
        input.shift_recoverable_fraction,
        "shift_recoverable_fraction",
    )?;
    check_pos(input.monitoring_cost_usd, "monitoring_cost_usd")?;

    let ore_zone_tonnes = input.ore_width_m
        * input.strike_length_m
        * input.bench_height_m
        * input.dry_density_t_per_m3;
    let misallocated_tonnes_per_side = input.horizontal_movement_m
        * input.strike_length_m
        * input.bench_height_m
        * input.dry_density_t_per_m3;
    let movement_to_width_ratio = input.horizontal_movement_m / input.ore_width_m;

    let lost_ore_contained_oz =
        (misallocated_tonnes_per_side * input.ore_grade_gpt) / GRAMS_PER_TROY_OZ;
    let lost_ore_rev =
        lost_ore_contained_oz * input.metallurgical_recovery * input.metal_price_usd_per_oz;
    let avoided_proc_cost = misallocated_tonnes_per_side * input.processing_cost_usd_per_t;
    let ore_loss_net_usd = (lost_ore_rev - avoided_proc_cost).max(0.0);

    let waste_contained_oz =
        (misallocated_tonnes_per_side * input.waste_grade_gpt) / GRAMS_PER_TROY_OZ;
    let waste_rev =
        waste_contained_oz * input.metallurgical_recovery * input.metal_price_usd_per_oz;
    let waste_proc_cost = misallocated_tonnes_per_side * input.processing_cost_usd_per_t;
    let waste_dilution_net_usd = (waste_proc_cost - waste_rev).max(0.0);

    let total_unshifted_leak_usd = ore_loss_net_usd + waste_dilution_net_usd;
    let shift_recoverable_value_usd = total_unshifted_leak_usd * input.shift_recoverable_fraction;
    let irrecoverable_mixing_loss_usd = total_unshifted_leak_usd - shift_recoverable_value_usd;
    let net_bmm_value_usd = shift_recoverable_value_usd - input.monitoring_cost_usd;
    let bmm_roi_multiple = shift_recoverable_value_usd / input.monitoring_cost_usd;

    let mut enc = Encoder::new_frame(*b"GB18", 1);
    enc.put_str(&input.blast_id);
    enc.put_u64(misallocated_tonnes_per_side.to_bits());
    enc.put_u64(total_unshifted_leak_usd.to_bits());
    enc.put_u64(shift_recoverable_value_usd.to_bits());
    enc.put_u64(net_bmm_value_usd.to_bits());
    let digest_hex = blake3_hash(enc.as_bytes()).to_hex();

    Ok(BlastMovementValueReport {
        blast_id: input.blast_id.clone(),
        ore_zone_tonnes,
        misallocated_tonnes_per_side,
        movement_to_width_ratio,
        lost_ore_contained_oz,
        ore_loss_net_usd,
        waste_dilution_net_usd,
        total_unshifted_leak_usd,
        shift_recoverable_value_usd,
        irrecoverable_mixing_loss_usd,
        net_bmm_value_usd,
        bmm_roi_multiple,
        digest_hex,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}

/// 2D horizontal bench vertex `(easting_m, northing_m)` in local mine coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex2D {
    pub easting_m: f64,
    pub northing_m: f64,
}

/// Request to shift a pre-blast dig polygon by a BMM-calibrated vector while reporting edge mixing.
#[derive(Debug, Clone, PartialEq)]
pub struct DigPolygonShiftInput {
    pub polygon_id: String,
    pub pre_blast_vertices: Vec<Vertex2D>,
    pub bmm_shift_easting_m: f64,
    pub bmm_shift_northing_m: f64,
    /// Characteristic half-width `sigma_mix` (m) of blast-induced edge mixing (never zeroed by shifting).
    pub mixing_kernel_half_width_m: f64,
    /// Characteristic minimum ore-polygon width (m) for edge-mixing dilution ratio.
    pub characteristic_width_m: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShiftedDigPolygonReport {
    pub polygon_id: String,
    pub post_blast_vertices: Vec<Vertex2D>,
    pub translation_magnitude_m: f64,
    /// Residual edge-mixing dilution fraction (`min(1, sigma_mix / width)`) unrecovered by translation.
    pub residual_mixing_dilution_fraction: f64,
    pub translation_recovers_mixing: bool,
    pub execution_authorized: bool,
    pub regulatory_compliance_claim: bool,
}

/// Translate dig-polygon vertices by BMM heave vector and explicitly separate residual edge mixing.
pub fn shift_dig_polygon(input: &DigPolygonShiftInput) -> Result<ShiftedDigPolygonReport, Refusal> {
    if input.polygon_id.trim().is_empty() {
        return Err(domain_err(
            "fmine-blast::movement: polygon_id must be non-empty",
        ));
    }
    if input.pre_blast_vertices.len() < 3 {
        return Err(domain_err(
            "fmine-blast::movement: dig polygon requires at least 3 vertices",
        ));
    }
    if !input.bmm_shift_easting_m.is_finite() || !input.bmm_shift_northing_m.is_finite() {
        return Err(domain_err(
            "fmine-blast::movement: BMM shift vector must be finite",
        ));
    }
    check_nonneg(
        input.mixing_kernel_half_width_m,
        "mixing_kernel_half_width_m",
    )?;
    check_pos(input.characteristic_width_m, "characteristic_width_m")?;

    let mut post_blast_vertices = Vec::with_capacity(input.pre_blast_vertices.len());
    for v in &input.pre_blast_vertices {
        if !v.easting_m.is_finite() || !v.northing_m.is_finite() {
            return Err(domain_err(
                "fmine-blast::movement: polygon vertex must be finite",
            ));
        }
        post_blast_vertices.push(Vertex2D {
            easting_m: v.easting_m + input.bmm_shift_easting_m,
            northing_m: v.northing_m + input.bmm_shift_northing_m,
        });
    }

    let translation_magnitude_m = fmine_core::det::sqrt(
        input.bmm_shift_easting_m * input.bmm_shift_easting_m
            + input.bmm_shift_northing_m * input.bmm_shift_northing_m,
    );
    let residual_mixing_dilution_fraction =
        (input.mixing_kernel_half_width_m / input.characteristic_width_m).min(1.0);

    Ok(ShiftedDigPolygonReport {
        polygon_id: input.polygon_id.clone(),
        post_blast_vertices,
        translation_magnitude_m,
        residual_mixing_dilution_fraction,
        translation_recovers_mixing: false,
        execution_authorized: false,
        regulatory_compliance_claim: false,
    })
}
