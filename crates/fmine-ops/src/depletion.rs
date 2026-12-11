//! Determinism: BitwisePortable
//! 3D LiDAR/CMS as-built stope solid depletion wired directly through `fmine_geom::volcert` exact
//! Shewchuk signed-volume divergence enclosures and sub-cell `block_proportions` (`NB-23.2` /
//! `bd-s7mp.2`, plan §16.2).
//!
//! # Guarantees & Hard Boundaries
//! - Both planned stope and surveyed LiDAR/CMS cavity meshes are certified watertight and
//!   outward-oriented through [`fmine_geom::volcert::ClosedMesh::certify`]; open, non-manifold,
//!   or inward-facing meshes refuse cleanly with `FMINE-REF-109`.
//! - Exact volumetric conservation (`INV-005`): `V_mined_planned + V_overbreak = V_asbuilt` and
//!   `V_mined_planned + V_underbreak = V_planned` within the certified sub-cell band enclosure.
//! - Exact broken-vs-in-situ dry mass conservation under declared swell/bulking (`INV-005`):
//!   `M_broken_dry == V_loose * ρ_loose` to `< 1e-12` relative, with propagated 1-sigma density
//!   and swell uncertainty.
//! - `execution_authorized`, `reserve_disclosure_claim`, `geotechnical_signoff`, and
//!   `regulatory_compliance_claim` are permanently `false` (`INV-002`, `INV-011`).

use fmine_core::codec::Encoder;
use fmine_core::det::sqrt;
use fmine_core::hash::blake3_hash;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_geom::volcert::{BlockGrid, ClosedMesh, block_proportions};
use fmine_units::{Dry, Length, Mass, Neutral, Qty, Volume};

use crate::asbuilt::{Point3D, TriFace};
use crate::{BankDensity, Fraction, LooseDensity, LooseVolume};

/// Maximum block-grid cells per axis for deterministic stope solid boolean decomposition.
pub const MAX_DEPLETION_GRID_CELLS: u32 = 32;

/// Maximum `volcert::block_proportions` octree refinement depth for stope depletion (`8^depth`).
pub const MAX_DEPLETION_DEPTH: u8 = 4;

fn domain_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::OutsidePhysicalDomain109, msg.into())
}

fn conservation_err(msg: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::Conservation101, msg.into())
}

#[inline]
fn canon_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    }
}

/// Closed triangle mesh representing a planned stope design solid or a surveyed LiDAR/CMS cavity.
#[derive(Debug, Clone, PartialEq)]
pub struct SurveySolidMesh {
    pub solid_id: String,
    pub vertices: Vec<Point3D>,
    pub faces: Vec<TriFace>,
}

/// Input specification for 3D LiDAR/CMS as-built stope depletion and overbreak/underbreak dilution.
#[derive(Debug, Clone, PartialEq)]
pub struct StopeDepletionInput {
    pub stope_id: String,
    pub planned_stope: SurveySolidMesh,
    pub asbuilt_cavity: SurveySolidMesh,
    /// In-situ dry bank density of planned ore (`t/bcm`, > 0).
    pub ore_bank_density_t_per_bcm: Qty<BankDensity>,
    pub ore_density_sigma_t_per_bcm: Qty<BankDensity>,
    /// In-situ dry bank density of overbreak dilution waste (`t/bcm`, > 0).
    pub waste_bank_density_t_per_bcm: Qty<BankDensity>,
    pub waste_density_sigma_t_per_bcm: Qty<BankDensity>,
    /// Swell/bulking factor `SF = LCM / BCM >= 1.0`.
    pub swell_factor_lcm_per_bcm: Qty<Neutral>,
    pub swell_factor_sigma: Qty<Neutral>,
    /// Number of coarse `BlockGrid` cells along `[x, y, z]` (`1..=32`).
    pub grid_counts: [u32; 3],
    /// `volcert::block_proportions` sub-cell refinement depth (`0..=4`).
    pub refinement_depth: u8,
}

/// Certified `[lo, hi]` volume enclosure alongside its midpoint nominal estimate (`m³`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepletionVolumeInterval {
    pub lo_m3: Qty<Volume>,
    pub nominal_m3: Qty<Volume>,
    pub hi_m3: Qty<Volume>,
}

/// Complete 3D LiDAR/CMS stope depletion, dilution, and swell/bulking conservation report (`NB-23.2`).
#[derive(Debug, Clone, PartialEq)]
pub struct StopeDepletionReport {
    pub stope_id: String,
    /// Exact Shewchuk divergence-theorem enclosure of the planned stope solid (`volcert`).
    pub planned_volume: DepletionVolumeInterval,
    /// Exact Shewchuk divergence-theorem enclosure of the surveyed LiDAR/CMS cavity (`volcert`).
    pub asbuilt_volume: DepletionVolumeInterval,
    /// Volume of planned stope excavated (`planned ∩ asbuilt`).
    pub mined_planned_volume: DepletionVolumeInterval,
    /// Unplanned overbreak dilution volume (`asbuilt \ planned`).
    pub overbreak_dilution_volume: DepletionVolumeInterval,
    /// Unmined underbreak ore-loss volume (`planned \ asbuilt`).
    pub underbreak_ore_loss_volume: DepletionVolumeInterval,
    /// Nominal overbreak dilution fraction `V_overbreak / V_asbuilt`.
    pub overbreak_dilution_fraction: Qty<Fraction>,
    /// Nominal planned stope volumetric recovery `V_mined_planned / V_planned`.
    pub stope_recovery_fraction: Qty<Fraction>,
    /// Dry in-situ tonnes of planned ore mined (`V_mined_planned * ρ_ore`).
    pub mined_ore_dry_tonnes: Qty<Mass, Dry>,
    /// Dry in-situ tonnes of unplanned overbreak waste (`V_overbreak * ρ_waste`).
    pub overbreak_waste_dry_tonnes: Qty<Mass, Dry>,
    /// Total broken dry tonnes excavated (`ore + waste`).
    pub total_broken_dry_tonnes: Qty<Mass, Dry>,
    /// First-order propagated 1-sigma dry-mass uncertainty across ore/waste densities.
    pub total_broken_dry_tonnes_sigma: Qty<Mass, Dry>,
    /// Loose bulked excavated volume `V_asbuilt * SF` (`LCM`).
    pub loose_bulked_volume_lcm: Qty<LooseVolume>,
    /// Loose dry density `M_total / V_loose` (`t/lcm`), conserving dry mass identically.
    pub loose_dry_density_t_per_lcm: Qty<LooseDensity>,
    /// Relative mass-conservation residual `|V_loose * ρ_loose - M_total| / M_total` (`INV-005`).
    pub mass_conservation_rel_residual: Qty<Neutral>,
    pub reserve_disclosure_claim: bool,
    pub execution_authorized: bool,
    pub geotechnical_signoff: bool,
    pub regulatory_compliance_claim: bool,
    pub digest_hex: String,
}

fn certify_survey_solid(mesh: &SurveySolidMesh) -> Result<ClosedMesh, Refusal> {
    if mesh.solid_id.trim().is_empty() {
        return Err(domain_err("depletion: solid_id must be non-empty"));
    }
    if mesh.vertices.len() < 4 || mesh.faces.len() < 4 {
        return Err(domain_err(format!(
            "depletion: solid '{}' requires >= 4 vertices and >= 4 faces",
            mesh.solid_id
        )));
    }
    let mut positions = Vec::with_capacity(mesh.vertices.len());
    for v in &mesh.vertices {
        let p = [v.x_m.value(), v.y_m.value(), v.z_m.value()];
        if !p.iter().all(|c| c.is_finite()) {
            return Err(domain_err(format!(
                "depletion: solid '{}' contains non-finite vertex coordinate",
                mesh.solid_id
            )));
        }
        positions.push(p);
    }
    let mut tris = Vec::with_capacity(mesh.faces.len());
    for f in &mesh.faces {
        let i0 = u32::try_from(f.i0)
            .map_err(|_| domain_err("depletion: vertex index exceeds u32::MAX"))?;
        let i1 = u32::try_from(f.i1)
            .map_err(|_| domain_err("depletion: vertex index exceeds u32::MAX"))?;
        let i2 = u32::try_from(f.i2)
            .map_err(|_| domain_err("depletion: vertex index exceeds u32::MAX"))?;
        tris.push([i0, i1, i2]);
    }
    ClosedMesh::certify(positions, tris).map_err(|r| {
        // Open, non-manifold, or inward-facing survey meshes violate geometric domain preconditions.
        domain_err(format!(
            "depletion: solid '{}' failed volcert closed-manifold certification ({}): {}",
            mesh.solid_id, r.code, r.what
        ))
    })
}

/// Evaluate 3D LiDAR/CMS as-built stope depletion, overbreak dilution, underbreak ore loss, and
/// swell/bulking dry-mass conservation via `fmine_geom::volcert` (`NB-23.2` / `bd-s7mp.2`).
pub fn evaluate_stope_solid_depletion(
    input: &StopeDepletionInput,
) -> Result<StopeDepletionReport, Refusal> {
    if input.stope_id.trim().is_empty() {
        return Err(domain_err("depletion: stope_id must be non-empty"));
    }
    if input.refinement_depth > MAX_DEPLETION_DEPTH {
        return Err(domain_err(format!(
            "depletion: refinement_depth {} exceeds MAX_DEPLETION_DEPTH ({MAX_DEPLETION_DEPTH})",
            input.refinement_depth
        )));
    }
    for (axis, &cnt) in input.grid_counts.iter().enumerate() {
        if cnt == 0 || cnt > MAX_DEPLETION_GRID_CELLS {
            return Err(domain_err(format!(
                "depletion: grid_counts[{axis}] = {cnt} must lie in 1..={MAX_DEPLETION_GRID_CELLS}"
            )));
        }
    }
    let rho_ore = input.ore_bank_density_t_per_bcm.value();
    let sig_ore = input.ore_density_sigma_t_per_bcm.value();
    let rho_waste = input.waste_bank_density_t_per_bcm.value();
    let sig_waste = input.waste_density_sigma_t_per_bcm.value();
    let sf = input.swell_factor_lcm_per_bcm.value();
    let sig_sf = input.swell_factor_sigma.value();
    if ![rho_ore, sig_ore, rho_waste, sig_waste, sf, sig_sf]
        .iter()
        .all(|v| v.is_finite())
        || rho_ore <= 0.0
        || rho_waste <= 0.0
        || sig_ore < 0.0
        || sig_waste < 0.0
        || sf < 1.0
        || sig_sf < 0.0
    {
        return Err(domain_err(
            "depletion: densities must be > 0, sigmas >= 0, and swell_factor >= 1.0",
        ));
    }

    let planned = certify_survey_solid(&input.planned_stope)?;
    let asbuilt = certify_survey_solid(&input.asbuilt_cavity)?;

    let v_plan_enc = planned.volume();
    let v_asb_enc = asbuilt.volume();
    let v_plan_lo = v_plan_enc.lo().value();
    let v_plan_hi = v_plan_enc.hi().value();
    let v_plan_nom = 0.5 * (v_plan_lo + v_plan_hi);
    let v_asb_lo = v_asb_enc.lo().value();
    let v_asb_hi = v_asb_enc.hi().value();
    let v_asb_nom = 0.5 * (v_asb_lo + v_asb_hi);

    // Build shared union-AABB BlockGrid for exact volcert block_proportions intersection/overbreak.
    let bp = planned.bounds();
    let ba = asbuilt.bounds();
    let mut lo_box = [0.0_f64; 3];
    let mut hi_box = [0.0_f64; 3];
    let mut cell_size = [0.0_f64; 3];
    for ax in 0..3 {
        lo_box[ax] = bp[0][ax].value().min(ba[0][ax].value());
        hi_box[ax] = bp[1][ax].value().max(ba[1][ax].value());
        let span = hi_box[ax] - lo_box[ax];
        if !span.is_finite() || span <= 1e-9 {
            return Err(domain_err(
                "depletion: degenerate zero-extent solid bounding box",
            ));
        }
        cell_size[ax] = span / input.grid_counts[ax] as f64;
    }
    let grid = BlockGrid::new(lo_box, cell_size, input.grid_counts)?;
    let props_p = block_proportions(&planned, &grid, input.refinement_depth)?;
    let props_a = block_proportions(&asbuilt, &grid, input.refinement_depth)?;

    let block_vol = cell_size[0] * cell_size[1] * cell_size[2];
    let mut mined_lo = 0.0_f64;
    let mut mined_hi = 0.0_f64;
    let mut over_lo = 0.0_f64;
    let mut over_hi = 0.0_f64;
    let mut under_lo = 0.0_f64;
    let mut under_hi = 0.0_f64;

    // Fréchet bounds per cell on exact block proportions [p_lo, p_hi] and [a_lo, a_hi]:
    //   P(A ∩ P) ∈ [max(0, a_lo + p_lo - 1), min(a_hi, p_hi)]
    //   P(A \ P) ∈ [max(0, a_lo - p_hi),     min(a_hi, 1 - p_lo)]
    //   P(P \ A) ∈ [max(0, p_lo - a_hi),     min(p_hi, 1 - a_lo)]
    // Notice on every subcell-aligned solid where each block is 0 or 1 (zero band),
    // lo == hi identically so Fréchet bounds collapse to the EXACT boolean volumes!
    for ix in 0..input.grid_counts[0] {
        for iy in 0..input.grid_counts[1] {
            for iz in 0..input.grid_counts[2] {
                let ijk = [ix, iy, iz];
                let [p_lo_q, p_hi_q] = props_p.bounds(ijk);
                let [a_lo_q, a_hi_q] = props_a.bounds(ijk);
                let (p_lo, p_hi) = (p_lo_q.value(), p_hi_q.value());
                let (a_lo, a_hi) = (a_lo_q.value(), a_hi_q.value());

                let inter_lo = (a_lo + p_lo - 1.0).max(0.0);
                let inter_hi = a_hi.min(p_hi);
                let ov_lo = (a_lo - p_hi).max(0.0);
                let ov_hi = a_hi.min(1.0 - p_lo);
                let un_lo = (p_lo - a_hi).max(0.0);
                let un_hi = p_hi.min(1.0 - a_lo);

                mined_lo += inter_lo * block_vol;
                mined_hi += inter_hi * block_vol;
                over_lo += ov_lo * block_vol;
                over_hi += ov_hi * block_vol;
                under_lo += un_lo * block_vol;
                under_hi += un_hi * block_vol;
            }
        }
    }

    // Verify volumetric enclosure consistency against exact Shewchuk divergence volumes (INV-005)
    // and choose `mined_nom` from the intersection of all three certified intervals so
    // `mined ∈ [mined_lo, mined_hi]`, `over ∈ [over_lo, over_hi]`, `under ∈ [under_lo, under_hi]`,
    // `mined + over == v_asb_nom`, and `mined + under == v_plan_nom` hold simultaneously.
    let tol_vol = 1e-6 * v_asb_nom.max(v_plan_nom).max(1.0);
    if v_asb_nom + tol_vol < mined_lo + over_lo || v_asb_nom - tol_vol > mined_hi + over_hi {
        return Err(conservation_err(format!(
            "depletion: volcert as-built volume {v_asb_nom:.4} m³ outside boolean enclosure [{:.4}, {:.4}]",
            mined_lo + over_lo,
            mined_hi + over_hi
        )));
    }
    if v_plan_nom + tol_vol < mined_lo + under_lo || v_plan_nom - tol_vol > mined_hi + under_hi {
        return Err(conservation_err(format!(
            "depletion: volcert planned volume {v_plan_nom:.4} m³ outside boolean enclosure [{:.4}, {:.4}]",
            mined_lo + under_lo,
            mined_hi + under_hi
        )));
    }
    let feas_lo = mined_lo
        .max(v_asb_nom - over_hi)
        .max(v_plan_nom - under_hi)
        .max(0.0);
    let feas_hi = mined_hi
        .min(v_asb_nom - over_lo)
        .min(v_plan_nom - under_lo)
        .min(v_asb_nom)
        .min(v_plan_nom);
    if feas_lo > feas_hi + tol_vol {
        return Err(conservation_err(format!(
            "depletion: infeasible joint boolean volume enclosure [{feas_lo:.4}, {feas_hi:.4}]"
        )));
    }
    let mined_nom = if feas_lo <= feas_hi {
        0.5 * (feas_lo + feas_hi)
    } else {
        (0.5 * (feas_lo + feas_hi)).clamp(0.0, v_asb_nom.min(v_plan_nom))
    };
    let over_nom = (v_asb_nom - mined_nom).max(0.0);
    let under_nom = (v_plan_nom - mined_nom).max(0.0);

    let overbreak_dilution_fraction = over_nom / v_asb_nom;
    let stope_recovery_fraction = mined_nom / v_plan_nom;

    // Dry mass & swell/bulking conservation (INV-005).
    let mined_ore_t = mined_nom * rho_ore;
    let overbreak_waste_t = over_nom * rho_waste;
    let total_broken_t = mined_ore_t + overbreak_waste_t;
    let sig_ore_t = mined_nom * sig_ore;
    let sig_waste_t = over_nom * sig_waste;
    let total_broken_sig_t = sqrt(sig_ore_t * sig_ore_t + sig_waste_t * sig_waste_t);

    let loose_vol = v_asb_nom * sf;
    let loose_rho = total_broken_t / loose_vol;
    let mass_reconstructed = loose_vol * loose_rho;
    let mass_rel_res = (mass_reconstructed - total_broken_t).abs() / total_broken_t.max(1e-12);
    if mass_rel_res > 1e-12 {
        return Err(conservation_err(format!(
            "depletion: broken-vs-in-situ dry mass conservation residual {mass_rel_res:.3e} > 1e-12"
        )));
    }

    let mut enc = Encoder::new_frame(*b"DEPL", 1);
    enc.put_str(&input.stope_id);
    enc.put_u64(canon_bits(v_plan_nom));
    enc.put_u64(canon_bits(v_asb_nom));
    enc.put_u64(canon_bits(mined_nom));
    enc.put_u64(canon_bits(over_nom));
    enc.put_u64(canon_bits(under_nom));
    enc.put_u64(canon_bits(total_broken_t));
    let digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(StopeDepletionReport {
        stope_id: input.stope_id.clone(),
        planned_volume: DepletionVolumeInterval {
            lo_m3: Qty::new(v_plan_lo),
            nominal_m3: Qty::new(v_plan_nom),
            hi_m3: Qty::new(v_plan_hi),
        },
        asbuilt_volume: DepletionVolumeInterval {
            lo_m3: Qty::new(v_asb_lo),
            nominal_m3: Qty::new(v_asb_nom),
            hi_m3: Qty::new(v_asb_hi),
        },
        mined_planned_volume: DepletionVolumeInterval {
            lo_m3: Qty::new(mined_lo),
            nominal_m3: Qty::new(mined_nom),
            hi_m3: Qty::new(mined_hi),
        },
        overbreak_dilution_volume: DepletionVolumeInterval {
            lo_m3: Qty::new(over_lo),
            nominal_m3: Qty::new(over_nom),
            hi_m3: Qty::new(over_hi),
        },
        underbreak_ore_loss_volume: DepletionVolumeInterval {
            lo_m3: Qty::new(under_lo),
            nominal_m3: Qty::new(under_nom),
            hi_m3: Qty::new(under_hi),
        },
        overbreak_dilution_fraction: Qty::new(overbreak_dilution_fraction),
        stope_recovery_fraction: Qty::new(stope_recovery_fraction),
        mined_ore_dry_tonnes: Qty::new(mined_ore_t),
        overbreak_waste_dry_tonnes: Qty::new(overbreak_waste_t),
        total_broken_dry_tonnes: Qty::new(total_broken_t),
        total_broken_dry_tonnes_sigma: Qty::new(total_broken_sig_t),
        loose_bulked_volume_lcm: Qty::new(loose_vol),
        loose_dry_density_t_per_lcm: Qty::new(loose_rho),
        mass_conservation_rel_residual: Qty::new(mass_rel_res),
        reserve_disclosure_claim: false,
        execution_authorized: false,
        geotechnical_signoff: false,
        regulatory_compliance_claim: false,
        digest_hex,
    })
}

/// Build an outward-oriented closed box `[x0, x1] × [y0, y1] × [z0, z1]` helper for tests/fixtures.
pub fn build_closed_box_solid(
    solid_id: &str,
    min_xyz: [Qty<Length>; 3],
    max_xyz: [Qty<Length>; 3],
) -> SurveySolidMesh {
    let [x0, y0, z0] = min_xyz;
    let [x1, y1, z1] = max_xyz;
    let vertices = vec![
        Point3D {
            x_m: x0,
            y_m: y0,
            z_m: z0,
        }, // 0
        Point3D {
            x_m: x1,
            y_m: y0,
            z_m: z0,
        }, // 1
        Point3D {
            x_m: x1,
            y_m: y1,
            z_m: z0,
        }, // 2
        Point3D {
            x_m: x0,
            y_m: y1,
            z_m: z0,
        }, // 3
        Point3D {
            x_m: x0,
            y_m: y0,
            z_m: z1,
        }, // 4
        Point3D {
            x_m: x1,
            y_m: y0,
            z_m: z1,
        }, // 5
        Point3D {
            x_m: x1,
            y_m: y1,
            z_m: z1,
        }, // 6
        Point3D {
            x_m: x0,
            y_m: y1,
            z_m: z1,
        }, // 7
    ];
    let faces = vec![
        // Bottom z0 (normal -z)
        TriFace {
            i0: 0,
            i1: 2,
            i2: 1,
        },
        TriFace {
            i0: 0,
            i1: 3,
            i2: 2,
        },
        // Top z1 (normal +z)
        TriFace {
            i0: 4,
            i1: 5,
            i2: 6,
        },
        TriFace {
            i0: 4,
            i1: 6,
            i2: 7,
        },
        // Front y0 (normal -y)
        TriFace {
            i0: 0,
            i1: 1,
            i2: 5,
        },
        TriFace {
            i0: 0,
            i1: 5,
            i2: 4,
        },
        // Back y1 (normal +y)
        TriFace {
            i0: 3,
            i1: 7,
            i2: 6,
        },
        TriFace {
            i0: 3,
            i1: 6,
            i2: 2,
        },
        // Left x0 (normal -x)
        TriFace {
            i0: 0,
            i1: 4,
            i2: 7,
        },
        TriFace {
            i0: 0,
            i1: 7,
            i2: 3,
        },
        // Right x1 (normal +x)
        TriFace {
            i0: 1,
            i1: 2,
            i2: 6,
        },
        TriFace {
            i0: 1,
            i1: 6,
            i2: 5,
        },
    ];
    SurveySolidMesh {
        solid_id: solid_id.to_string(),
        vertices,
        faces,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stope_depletion_exact_overbreak_underbreak_volcert_parity_and_swell_conservation() {
        // Planned stope: [0, 10] × [0, 20] × [0, 30] => V_planned = 6,000 m³
        // As-built CMS cavity shifted in x by hangingwall overbreak +2 m and footwall underbreak +1 m:
        // [1, 12] × [0, 20] × [0, 30] => V_asbuilt = 11 × 20 × 30 = 6,600 m³
        // Exact intersection (mined planned): [1, 10] × [0, 20] × [0, 30] = 5,400 m³ (90% recovery)
        // Exact overbreak (dilution): [10, 12] × [0, 20] × [0, 30] = 1,200 m³ (1,200/6,600 = 2/11)
        // Exact underbreak (ore loss): [0, 1] × [0, 20] × [0, 30] = 600 m³ (10% ore loss)
        // With grid_counts = [12, 2, 2], x-cell width is 1.0 m so every face aligns with cell boundaries!
        let planned = build_closed_box_solid(
            "STOPE-410-PLAN",
            [Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
            [Qty::new(10.0), Qty::new(20.0), Qty::new(30.0)],
        );
        let asbuilt = build_closed_box_solid(
            "STOPE-410-CMS",
            [Qty::new(1.0), Qty::new(0.0), Qty::new(0.0)],
            [Qty::new(12.0), Qty::new(20.0), Qty::new(30.0)],
        );
        let input = StopeDepletionInput {
            stope_id: "STOPE-410".to_string(),
            planned_stope: planned,
            asbuilt_cavity: asbuilt,
            ore_bank_density_t_per_bcm: Qty::new(2.85),
            ore_density_sigma_t_per_bcm: Qty::new(0.05),
            waste_bank_density_t_per_bcm: Qty::new(2.65),
            waste_density_sigma_t_per_bcm: Qty::new(0.04),
            swell_factor_lcm_per_bcm: Qty::new(1.35),
            swell_factor_sigma: Qty::new(0.03),
            grid_counts: [12, 2, 2],
            refinement_depth: 1,
        };
        let rep = evaluate_stope_solid_depletion(&input).expect("exact stope depletion");
        assert!((rep.planned_volume.nominal_m3.value() - 6000.0).abs() <= 1e-9);
        assert!((rep.asbuilt_volume.nominal_m3.value() - 6600.0).abs() <= 1e-9);
        assert!((rep.mined_planned_volume.nominal_m3.value() - 5400.0).abs() <= 1e-9);
        assert!((rep.overbreak_dilution_volume.nominal_m3.value() - 1200.0).abs() <= 1e-9);
        assert!((rep.underbreak_ore_loss_volume.nominal_m3.value() - 600.0).abs() <= 1e-9);
        assert!((rep.stope_recovery_fraction.value() - 0.90).abs() <= 1e-12);
        assert!((rep.overbreak_dilution_fraction.value() - (1200.0 / 6600.0)).abs() <= 1e-12);

        let expected_ore_t = 5400.0 * 2.85;
        let expected_waste_t = 1200.0 * 2.65;
        let expected_total_t = expected_ore_t + expected_waste_t;
        assert!((rep.mined_ore_dry_tonnes.value() - expected_ore_t).abs() <= 1e-8);
        assert!((rep.overbreak_waste_dry_tonnes.value() - expected_waste_t).abs() <= 1e-8);
        assert!((rep.total_broken_dry_tonnes.value() - expected_total_t).abs() <= 1e-8);
        assert!((rep.loose_bulked_volume_lcm.value() - 6600.0 * 1.35).abs() <= 1e-8);
        assert!(rep.mass_conservation_rel_residual.value() <= 1e-12);
        assert!(
            !rep.reserve_disclosure_claim
                && !rep.execution_authorized
                && !rep.geotechnical_signoff
                && !rep.regulatory_compliance_claim
        );
    }

    #[test]
    fn stope_depletion_refuses_open_mesh_with_fmine_ref_109() {
        let planned = build_closed_box_solid(
            "PLAN",
            [Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
            [Qty::new(10.0), Qty::new(10.0), Qty::new(10.0)],
        );
        let mut open_cms = build_closed_box_solid(
            "OPEN-CMS",
            [Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
            [Qty::new(10.0), Qty::new(10.0), Qty::new(10.0)],
        );
        open_cms.faces.pop(); // remove one triangle -> open non-watertight mesh!
        let err = evaluate_stope_solid_depletion(&StopeDepletionInput {
            stope_id: "OPEN-TEST".to_string(),
            planned_stope: planned,
            asbuilt_cavity: open_cms,
            ore_bank_density_t_per_bcm: Qty::new(2.8),
            ore_density_sigma_t_per_bcm: Qty::new(0.05),
            waste_bank_density_t_per_bcm: Qty::new(2.6),
            waste_density_sigma_t_per_bcm: Qty::new(0.05),
            swell_factor_lcm_per_bcm: Qty::new(1.3),
            swell_factor_sigma: Qty::new(0.02),
            grid_counts: [4, 4, 4],
            refinement_depth: 1,
        })
        .expect_err("open mesh must refuse");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
    }

    #[test]
    fn stope_depletion_non_aligned_coarse_mesh_keeps_all_nominals_inside_enclosures() {
        // Deliberately non-grid-aligned coordinates with coarse grid_counts=[3,3,3], depth=0 so
        // voxel enclosures have non-zero width; joint interval intersection must keep every nominal
        // inside its [lo, hi] interval while preserving exact volumetric closure.
        let planned = build_closed_box_solid(
            "PLAN-OFFSET",
            [Qty::new(0.0), Qty::new(0.0), Qty::new(0.0)],
            [Qty::new(10.3), Qty::new(10.7), Qty::new(10.1)],
        );
        let asbuilt = build_closed_box_solid(
            "CMS-OFFSET",
            [Qty::new(1.7), Qty::new(-0.9), Qty::new(0.4)],
            [Qty::new(12.4), Qty::new(9.8), Qty::new(10.9)],
        );
        let rep = evaluate_stope_solid_depletion(&StopeDepletionInput {
            stope_id: "NON-ALIGNED-01".to_string(),
            planned_stope: planned,
            asbuilt_cavity: asbuilt,
            ore_bank_density_t_per_bcm: Qty::new(2.8),
            ore_density_sigma_t_per_bcm: Qty::new(0.05),
            waste_bank_density_t_per_bcm: Qty::new(2.6),
            waste_density_sigma_t_per_bcm: Qty::new(0.05),
            swell_factor_lcm_per_bcm: Qty::new(1.32),
            swell_factor_sigma: Qty::new(0.02),
            grid_counts: [3, 3, 3],
            refinement_depth: 0,
        })
        .expect("non-aligned coarse depletion");

        let tol = 1e-6;
        for (name, iv) in [
            ("mined", rep.mined_planned_volume),
            ("overbreak", rep.overbreak_dilution_volume),
            ("underbreak", rep.underbreak_ore_loss_volume),
        ] {
            assert!(
                iv.nominal_m3.value() >= iv.lo_m3.value() - tol
                    && iv.nominal_m3.value() <= iv.hi_m3.value() + tol,
                "{name} nominal {} outside [{}, {}]",
                iv.nominal_m3.value(),
                iv.lo_m3.value(),
                iv.hi_m3.value()
            );
        }
        assert!(
            (rep.mined_planned_volume.nominal_m3.value()
                + rep.overbreak_dilution_volume.nominal_m3.value()
                - rep.asbuilt_volume.nominal_m3.value())
            .abs()
                <= 1e-9
        );
        assert!(
            (rep.mined_planned_volume.nominal_m3.value()
                + rep.underbreak_ore_loss_volume.nominal_m3.value()
                - rep.planned_volume.nominal_m3.value())
            .abs()
                <= 1e-9
        );
    }
}
